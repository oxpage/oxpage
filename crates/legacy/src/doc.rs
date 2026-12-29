//! Pure-Rust `.doc` (WW8 / Word 97-2003) binary parser into `oxpage_model::Document`.

use crate::LegacyError;
use crate::cfbf::CfbfArchive;
use encoding_rs::WINDOWS_1252;
use oxpage_model::{
    Block, BreakKind, Document, ParaItem, ParaProps, Paragraph, Run, RunContent, RunProps, Section,
    SectionProps, SecurityLimits, Table, TableCell, TableRow, TableWidth,
};

const WW8_MAGIC: u16 = 0xA5EC;
const FIB_FLAG_ENCRYPTED: u16 = 0x0100;
const FIB_FLAG_WHICH_TBL_STM: u16 = 0x0200;

/// Parse a binary `.doc` (WW8 inside OLE2/CFBF) file into `oxpage_model::Document`.
pub fn parse_doc_bytes(bytes: &[u8]) -> Result<Document, LegacyError> {
    parse_doc_bytes_with_limits(bytes, &SecurityLimits::default())
}

/// Parse a binary `.doc` file enforcing explicit `SecurityLimits`.
pub fn parse_doc_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Document, LegacyError> {
    let archive = CfbfArchive::parse_with_limits(bytes, limits)?;
    let word_doc = archive.read_stream_ignore_case("WordDocument")?;

    if word_doc.len() < 32 {
        return Err(LegacyError::InvalidFormat(
            "WordDocument stream too small for FibBase".into(),
        ));
    }

    let w_ident = read_u16_le(&word_doc, 0x00);
    if w_ident != WW8_MAGIC {
        return Err(LegacyError::InvalidFormat(format!(
            "invalid WW8 FibBase.wIdent: 0x{w_ident:04X} (expected 0xA5EC)"
        )));
    }

    let flags = read_u16_le(&word_doc, 0x0A);
    if (flags & FIB_FLAG_ENCRYPTED) != 0 {
        return Err(LegacyError::Unsupported(
            "encrypted binary .doc files are not supported".into(),
        ));
    }

    let table_stream_name = if (flags & FIB_FLAG_WHICH_TBL_STM) != 0 {
        "1Table"
    } else {
        "0Table"
    };

    // Locate FibRgLw.ccpText, FibRgFcLcb.fcClx/lcbClx, and fcPlcfbteChpx/lcbPlcfbteChpx
    let (ccp_text, fc_clx, lcb_clx, fc_chpx, lcb_chpx) = read_fib_offsets(&word_doc);

    let table_stream_opt = archive.read_stream_ignore_case(table_stream_name).ok();
    let chpx_runs = if let Some(ref ts) = table_stream_opt
        && lcb_chpx >= 8
    {
        parse_chpx_runs(&word_doc, ts, fc_chpx, lcb_chpx)
    } else {
        Vec::new()
    };

    let styled_chars: Vec<(char, RunProps)> = if lcb_clx > 0
        && let Some(ref table_stream) = table_stream_opt
        && let Some(chars) =
            extract_styled_chars_from_clx(&word_doc, table_stream, fc_clx, lcb_clx, &chpx_runs)
    {
        chars
    } else {
        fallback_extract_text(&word_doc)
            .chars()
            .map(|c| (c, RunProps::default()))
            .collect()
    };

    let main_chars: Vec<(char, RunProps)> = if ccp_text > 0 {
        styled_chars.into_iter().take(ccp_text as usize).collect()
    } else {
        styled_chars
    };

    Ok(build_document_from_ww8_styled(&main_chars))
}

#[derive(Debug, Clone)]
struct ChpxRange {
    fc_start: u32,
    fc_end: u32,
    rpr: RunProps,
}

fn read_fib_offsets(word_doc: &[u8]) -> (u32, usize, usize, usize, usize) {
    // Default standard WW8 offsets:
    // FibBase (32B) + csw (2B) + fibRgW (14*2=28B) + cslw (2B) => fibRgLw @ 0x40 => ccpText @ 0x4C
    // + fibRgLw (22*4=88B) + cbRgFcLcb (2B) => fibRgFcLcb @ 0x9A
    // => fcPlcfbteChpx (idx 12) @ 0xFA, fcClx (idx 33) @ 0x1A2
    let mut ccp_text = if word_doc.len() >= 0x50 {
        read_u32_le(word_doc, 0x4C)
    } else {
        0
    };
    let mut fc_chpx = if word_doc.len() >= 0x0102 {
        read_u32_le(word_doc, 0x00FA) as usize
    } else {
        0
    };
    let mut lcb_chpx = if word_doc.len() >= 0x0102 {
        read_u32_le(word_doc, 0x00FE) as usize
    } else {
        0
    };
    let mut fc_clx = if word_doc.len() >= 0x01AA {
        read_u32_le(word_doc, 0x01A2) as usize
    } else {
        0
    };
    let mut lcb_clx = if word_doc.len() >= 0x01AA {
        read_u32_le(word_doc, 0x01A6) as usize
    } else {
        0
    };

    // If csw/cslw are populated with non-default counts, compute dynamic offsets too.
    if word_doc.len() >= 34 {
        let csw = read_u16_le(word_doc, 32) as usize;
        let cslw_off = 34usize.saturating_add(csw.saturating_mul(2));
        if csw > 0 && cslw_off + 2 <= word_doc.len() {
            let cslw = read_u16_le(word_doc, cslw_off) as usize;
            let fib_rg_lw_off = cslw_off + 2;
            if cslw >= 4 && fib_rg_lw_off + 16 <= word_doc.len() {
                ccp_text = read_u32_le(word_doc, fib_rg_lw_off + 12);
            }
            let cb_fc_off = fib_rg_lw_off.saturating_add(cslw.saturating_mul(4));
            let fib_rg_fc_off = cb_fc_off + 2;
            let chpx_off = fib_rg_fc_off + 12 * 8;
            if cslw > 0 && chpx_off + 8 <= word_doc.len() {
                fc_chpx = read_u32_le(word_doc, chpx_off) as usize;
                lcb_chpx = read_u32_le(word_doc, chpx_off + 4) as usize;
            }
            let clx_off = fib_rg_fc_off + 33 * 8;
            if cslw > 0 && clx_off + 8 <= word_doc.len() {
                fc_clx = read_u32_le(word_doc, clx_off) as usize;
                lcb_clx = read_u32_le(word_doc, clx_off + 4) as usize;
            }
        }
    }

    (ccp_text, fc_clx, lcb_clx, fc_chpx, lcb_chpx)
}

fn parse_chpx_runs(
    word_doc: &[u8],
    table_stream: &[u8],
    fc_chpx: usize,
    lcb_chpx: usize,
) -> Vec<ChpxRange> {
    let Some(end) = fc_chpx.checked_add(lcb_chpx) else {
        return Vec::new();
    };
    let Some(plc) = table_stream.get(fc_chpx..end) else {
        return Vec::new();
    };
    if plc.len() < 12 || (plc.len() - 4) % 8 != 0 {
        return Vec::new();
    }
    let n = (plc.len() - 4) / 8;
    let pn_base = (n + 1) * 4;
    let mut ranges = Vec::new();

    for i in 0..n {
        let pn = read_u32_le(plc, pn_base + i * 4) as usize;
        let fkp_start = pn.saturating_mul(512);
        let Some(fkp) = word_doc.get(fkp_start..fkp_start.saturating_add(512)) else {
            continue;
        };
        let crun = usize::from(fkp[511]);
        if crun == 0 || (crun + 1) * 4 + crun > 511 {
            continue;
        }
        let rgb_base = (crun + 1) * 4;
        for r in 0..crun {
            let fc_start = read_u32_le(fkp, r * 4);
            let fc_end = read_u32_le(fkp, (r + 1) * 4);
            let b_off = usize::from(fkp[rgb_base + r]);
            if b_off == 0 {
                continue;
            }
            let chpx_off = b_off * 2;
            if chpx_off >= 511 {
                continue;
            }
            let cb = usize::from(fkp[chpx_off]);
            if chpx_off + 1 + cb > 511 {
                continue;
            }
            let grpprl = &fkp[chpx_off + 1..chpx_off + 1 + cb];
            let rpr = decode_chpx_grpprl(grpprl);
            if rpr.size_half_pt.is_some()
                || rpr.bold.is_some()
                || rpr.italic.is_some()
                || rpr.color.is_some()
            {
                ranges.push(ChpxRange {
                    fc_start,
                    fc_end,
                    rpr,
                });
            }
        }
    }
    ranges.sort_by_key(|r| r.fc_start);
    ranges
}

fn decode_chpx_grpprl(grpprl: &[u8]) -> RunProps {
    let mut rpr = RunProps::default();
    let mut pos = 0usize;
    while pos + 2 <= grpprl.len() {
        let sprm = read_u16_le(grpprl, pos);
        pos += 2;
        let spra = (sprm >> 13) & 0x07;
        let op_len = match spra {
            0 | 1 => 1usize,
            2 | 4 | 5 => 2usize,
            3 => 4usize,
            7 => 3usize,
            6 => {
                if pos >= grpprl.len() {
                    break;
                }
                let l = usize::from(grpprl[pos]);
                pos += 1;
                l
            }
            _ => break,
        };
        if pos + op_len > grpprl.len() {
            break;
        }
        let op = &grpprl[pos..pos + op_len];
        pos += op_len;

        match sprm {
            0x0835 if !op.is_empty() => {
                // sprmCFBold
                rpr.bold = Some((op[0] & 0x01) != 0);
            }
            0x0836 if !op.is_empty() => {
                // sprmCFItalic
                rpr.italic = Some((op[0] & 0x01) != 0);
            }
            0x4A43 if op.len() >= 2 => {
                // sprmCHps (font size in half-points)
                let hps = read_u16_le(op, 0);
                if hps > 0 {
                    rpr.size_half_pt = Some(i32::from(hps));
                }
            }
            0x6870 if op.len() >= 4 => {
                // sprmCCv (4-byte RGB: R, G, B, 0x00)
                if op[3] == 0x00 {
                    rpr.color = Some(format!("{:02X}{:02X}{:02X}", op[0], op[1], op[2]));
                }
            }
            _ => {}
        }
    }
    rpr
}

fn lookup_chpx(chpx_runs: &[ChpxRange], fc: u32) -> RunProps {
    let idx = chpx_runs.partition_point(|r| r.fc_start <= fc);
    if idx > 0 {
        let cand = &chpx_runs[idx - 1];
        if fc >= cand.fc_start && fc < cand.fc_end {
            return cand.rpr.clone();
        }
    }
    RunProps::default()
}

fn extract_styled_chars_from_clx(
    word_doc: &[u8],
    table_stream: &[u8],
    fc_clx: usize,
    lcb_clx: usize,
    chpx_runs: &[ChpxRange],
) -> Option<Vec<(char, RunProps)>> {
    let clx_end = fc_clx.checked_add(lcb_clx)?;
    let clx = table_stream.get(fc_clx..clx_end)?;

    let mut pos = 0usize;
    let mut plc_pcd: Option<&[u8]> = None;

    while pos < clx.len() {
        match clx[pos] {
            0x01 => {
                // Prc (Grpprl): 1-byte tag + 2-byte cbGrpprl + cbGrpprl bytes
                if pos + 3 > clx.len() {
                    break;
                }
                let cb = read_u16_le(clx, pos + 1) as usize;
                pos = pos.checked_add(3)?.checked_add(cb)?;
            }
            0x02 => {
                // Pcdt: 1-byte tag + 4-byte lcb + PlcPcd
                if pos + 5 > clx.len() {
                    break;
                }
                let lcb = read_u32_le(clx, pos + 1) as usize;
                let start = pos + 5;
                let end = start.checked_add(lcb)?;
                plc_pcd = clx.get(start..end);
                break;
            }
            _ => break,
        }
    }

    let plc = plc_pcd?;
    // PlcPcd layout: (n + 1) * 4 bytes of CPs + n * 8 bytes of Pcd => len = 12*n + 4
    if plc.len() < 16 || (plc.len() - 4) % 12 != 0 {
        return None;
    }
    let n = (plc.len() - 4) / 12;
    let pcd_base = (n + 1) * 4;

    let mut out = Vec::new();
    for i in 0..n {
        let cp_start = read_u32_le(plc, i * 4);
        let cp_end = read_u32_le(plc, (i + 1) * 4);
        let char_count = cp_end.saturating_sub(cp_start) as usize;
        if char_count == 0 {
            continue;
        }
        let pcd_off = pcd_base + i * 8;
        let fc_compressed = read_u32_le(plc, pcd_off + 2);
        let is_compressed = (fc_compressed & 0x4000_0000) != 0;
        let fc_raw = (fc_compressed & 0x3FFF_FFFF) as usize;

        if is_compressed {
            let byte_off = fc_raw / 2;
            let Some(end) = byte_off.checked_add(char_count) else {
                continue;
            };
            if let Some(slice) = word_doc.get(byte_off..end) {
                for (ci, &b) in slice.iter().enumerate() {
                    let single = [b];
                    let (decoded, _, _) = WINDOWS_1252.decode(&single);
                    let fc = (byte_off + ci) as u32;
                    let rpr = lookup_chpx(chpx_runs, fc);
                    for ch in decoded.chars() {
                        out.push((ch, rpr.clone()));
                    }
                }
            }
        } else {
            let byte_off = fc_raw;
            let Some(byte_len) = char_count.checked_mul(2) else {
                continue;
            };
            let Some(end) = byte_off.checked_add(byte_len) else {
                continue;
            };
            if let Some(slice) = word_doc.get(byte_off..end) {
                let units: Vec<u16> = slice
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                for (ci, decoded) in std::char::decode_utf16(units).enumerate() {
                    let ch = decoded.unwrap_or('\u{FFFD}');
                    let fc = (byte_off + ci * 2) as u32;
                    let rpr = lookup_chpx(chpx_runs, fc);
                    out.push((ch, rpr));
                }
            }
        }
    }

    Some(out)
}

/// Clean fallback when `Clx` is absent: scan text region between `fcMin` (`0x18`) and `fcMac` (`0x1C`).
fn fallback_extract_text(word_doc: &[u8]) -> String {
    let fc_min = read_u32_le(word_doc, 0x18) as usize;
    let fc_mac = read_u32_le(word_doc, 0x1C) as usize;
    let slice = if fc_min >= 32 && fc_mac > fc_min && fc_mac <= word_doc.len() {
        &word_doc[fc_min..fc_mac]
    } else if word_doc.len() > 0x0200 {
        &word_doc[0x0200..]
    } else {
        return String::new();
    };

    // Heuristic: if every second byte is predominantly 0x00, treat as UTF-16LE; else CP1252.
    let sample_pairs = (slice.len() / 2).min(64);
    let zero_hi = slice
        .as_chunks::<2>()
        .0
        .iter()
        .take(sample_pairs)
        .filter(|c| c[1] == 0 && (0x09..=0x7E).contains(&c[0]))
        .count();
    if sample_pairs > 0 && zero_hi * 2 >= sample_pairs {
        let units: Vec<u16> = slice
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        WINDOWS_1252.decode(slice).0.into_owned()
    }
}

/// Strip Word field codes (`\x13 ... \x14` code, keeping `\x14 ... \x15` display result).
fn strip_word_fields_styled(raw: &[(char, RunProps)]) -> Vec<(char, RunProps)> {
    let mut out = Vec::with_capacity(raw.len());
    let mut field_code_depth: usize = 0;
    let mut field_stack: Vec<bool> = Vec::new();

    for (ch, rpr) in raw {
        match *ch {
            '\u{0013}' => {
                field_stack.push(true);
                field_code_depth += 1;
            }
            '\u{0014}' => {
                if let Some(in_code) = field_stack.last_mut()
                    && *in_code
                {
                    *in_code = false;
                    field_code_depth = field_code_depth.saturating_sub(1);
                }
            }
            '\u{0015}' => {
                if let Some(was_in_code) = field_stack.pop()
                    && was_in_code
                {
                    field_code_depth = field_code_depth.saturating_sub(1);
                }
            }
            _ => {
                if field_code_depth == 0 {
                    out.push((*ch, rpr.clone()));
                }
            }
        }
    }
    out
}

fn build_document_from_ww8_styled(raw: &[(char, RunProps)]) -> Document {
    let cleaned = strip_word_fields_styled(raw);
    let mut blocks: Vec<Block> = Vec::new();
    let mut current_table_rows: Vec<TableRow> = Vec::new();
    let mut current_row_cells: Vec<TableCell> = Vec::new();
    let mut pending_cell_paras: Vec<Block> = Vec::new();
    let mut cur_buf: Vec<(char, RunProps)> = Vec::new();

    let flush_table = |rows: &mut Vec<TableRow>, out_blocks: &mut Vec<Block>| {
        if rows.is_empty() {
            return;
        }
        let max_cols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(1).max(1);
        let usable_twips = 11906 - 3600;
        let col_w = usable_twips / (max_cols as i32);
        let grid_cols_twips = vec![col_w; max_cols];
        for row in rows.iter_mut() {
            for cell in &mut row.cells {
                cell.width = TableWidth::Dxa(col_w);
            }
        }
        out_blocks.push(Block::Table(Table {
            width: TableWidth::Dxa(usable_twips),
            fixed_layout: false,
            grid_cols_twips,
            cell_mar_top: 60,
            cell_mar_bottom: 60,
            cell_mar_left: 108,
            cell_mar_right: 108,
            border_pt: 0.5,
            rows: std::mem::take(rows),
            ..Table::default()
        }));
    };

    let mut i = 0usize;
    while i < cleaned.len() {
        let (ch, ref rpr) = cleaned[i];
        i += 1;
        match ch {
            '\x07' => {
                if cur_buf.is_empty()
                    && pending_cell_paras.is_empty()
                    && !current_row_cells.is_empty()
                {
                    current_table_rows.push(TableRow {
                        cells: std::mem::take(&mut current_row_cells),
                        ..TableRow::default()
                    });
                } else {
                    if !cur_buf.is_empty() || pending_cell_paras.is_empty() {
                        pending_cell_paras.push(Block::Paragraph(make_paragraph_styled(&cur_buf)));
                        cur_buf.clear();
                    }
                    current_row_cells.push(TableCell {
                        width: TableWidth::Auto,
                        grid_span: 1,
                        blocks: std::mem::take(&mut pending_cell_paras),
                        ..TableCell::default()
                    });
                }
            }
            '\r' => {
                if i < cleaned.len() && cleaned[i].0 == '\n' {
                    i += 1;
                }
                if !current_row_cells.is_empty() {
                    pending_cell_paras.push(Block::Paragraph(make_paragraph_styled(&cur_buf)));
                    cur_buf.clear();
                } else {
                    flush_table(&mut current_table_rows, &mut blocks);
                    blocks.push(Block::Paragraph(make_paragraph_styled(&cur_buf)));
                    cur_buf.clear();
                }
            }
            '\n' => {
                if !current_row_cells.is_empty() {
                    pending_cell_paras.push(Block::Paragraph(make_paragraph_styled(&cur_buf)));
                    cur_buf.clear();
                } else {
                    flush_table(&mut current_table_rows, &mut blocks);
                    blocks.push(Block::Paragraph(make_paragraph_styled(&cur_buf)));
                    cur_buf.clear();
                }
            }
            _ => cur_buf.push((ch, rpr.clone())),
        }
    }

    if !cur_buf.is_empty() {
        if !current_row_cells.is_empty() {
            pending_cell_paras.push(Block::Paragraph(make_paragraph_styled(&cur_buf)));
            current_row_cells.push(TableCell {
                width: TableWidth::Auto,
                grid_span: 1,
                blocks: std::mem::take(&mut pending_cell_paras),
                ..TableCell::default()
            });
        } else {
            flush_table(&mut current_table_rows, &mut blocks);
            blocks.push(Block::Paragraph(make_paragraph_styled(&cur_buf)));
        }
    }
    if !current_row_cells.is_empty() {
        current_table_rows.push(TableRow {
            cells: std::mem::take(&mut current_row_cells),
            ..TableRow::default()
        });
    }
    flush_table(&mut current_table_rows, &mut blocks);

    let mut doc = Document::default();
    doc.sections.push(Section {
        props: SectionProps::default(),
        blocks,
    });
    doc
}

fn rpr_same_style(a: &RunProps, b: &RunProps) -> bool {
    a.size_half_pt == b.size_half_pt
        && a.bold == b.bold
        && a.italic == b.italic
        && a.color == b.color
}

fn make_paragraph_styled(raw_para: &[(char, RunProps)]) -> Paragraph {
    let mut items: Vec<ParaItem> = Vec::new();
    let mut text_run = String::new();
    let mut cur_rpr = RunProps::default();

    let flush_text = |buf: &mut String, rpr: &RunProps, items: &mut Vec<ParaItem>| {
        if !buf.is_empty() {
            items.push(ParaItem::Run(Run {
                rpr: rpr.clone(),
                content: RunContent::Text(std::mem::take(buf)),
            }));
        }
    };

    for (ch, rpr) in raw_para {
        match *ch {
            '\x0C' => {
                flush_text(&mut text_run, &cur_rpr, &mut items);
                items.push(ParaItem::Run(Run {
                    rpr: rpr.clone(),
                    content: RunContent::Break(BreakKind::Page),
                }));
            }
            '\x0B' => {
                flush_text(&mut text_run, &cur_rpr, &mut items);
                items.push(ParaItem::Run(Run {
                    rpr: rpr.clone(),
                    content: RunContent::Break(BreakKind::Line),
                }));
            }
            '\t' => {
                flush_text(&mut text_run, &cur_rpr, &mut items);
                items.push(ParaItem::Run(Run {
                    rpr: rpr.clone(),
                    content: RunContent::Tab,
                }));
            }
            c if c < ' ' => {}
            c => {
                if text_run.is_empty() {
                    cur_rpr = rpr.clone();
                } else if !rpr_same_style(&cur_rpr, rpr) {
                    flush_text(&mut text_run, &cur_rpr, &mut items);
                    cur_rpr = rpr.clone();
                }
                text_run.push(c);
            }
        }
    }
    flush_text(&mut text_run, &cur_rpr, &mut items);

    Paragraph {
        ppr: ParaProps::default(),
        rpr_default: RunProps::default(),
        items,
        math_display: None,
        ..Paragraph::default()
    }
}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub(crate) mod tests {
    use super::*;
    use crate::cfbf::test_writer::build_cfbf_v3;

    pub(crate) fn build_synthetic_doc() -> Vec<u8> {
        // Piece 0 (compressed CP1252): "Title Line\rCol1\x07Col2\x07\x07"
        // Piece 1 (UTF-16LE): "第二页\x0C中文内容\r"
        let piece0_str = "Title Line\rCol1\x07Col2\x07\x07";
        let piece1_str = "第二页\x0C中文内容\r";
        let cp0 = 0u32;
        let cp1 = piece0_str.chars().count() as u32;
        let cp2 = cp1 + (piece1_str.chars().count() as u32);

        let mut word_doc = vec![0u8; 0x0200];
        // FibBase
        word_doc[0x00..0x02].copy_from_slice(&WW8_MAGIC.to_le_bytes());
        word_doc[0x02..0x04].copy_from_slice(&0x00C1u16.to_le_bytes());
        // fWhichTblStm = 1 -> "1Table"
        word_doc[0x0A..0x0C].copy_from_slice(&FIB_FLAG_WHICH_TBL_STM.to_le_bytes());
        // csw = 14, cslw = 22
        word_doc[0x20..0x22].copy_from_slice(&14u16.to_le_bytes());
        word_doc[0x3E..0x40].copy_from_slice(&22u16.to_le_bytes());
        // FibRgLw.ccpText at 0x4C
        word_doc[0x4C..0x50].copy_from_slice(&cp2.to_le_bytes());

        // Append piece0 at offset 0x0200 (compressed CP1252 => fc = (0x0200 * 2) | 0x4000_0000)
        let piece0_off = word_doc.len() as u32;
        word_doc.extend_from_slice(piece0_str.as_bytes());
        // Align piece1 to even offset
        if !word_doc.len().is_multiple_of(2) {
            word_doc.push(0);
        }
        let piece1_off = word_doc.len() as u32;
        for u in piece1_str.encode_utf16() {
            word_doc.extend_from_slice(&u.to_le_bytes());
        }

        // Build Clx in 1Table: one dummy Grpprl (0x01) + Pcdt (0x02) with 2 pieces
        let mut table_stream = Vec::new();
        table_stream.push(0x01); // Grpprl tag
        table_stream.extend_from_slice(&2u16.to_le_bytes());
        table_stream.extend_from_slice(&[0xAA, 0xBB]);

        let mut plc_pcd = Vec::new();
        plc_pcd.extend_from_slice(&cp0.to_le_bytes());
        plc_pcd.extend_from_slice(&cp1.to_le_bytes());
        plc_pcd.extend_from_slice(&cp2.to_le_bytes());

        // Pcd 0 (compressed)
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        let fc0 = (piece0_off * 2) | 0x4000_0000;
        plc_pcd.extend_from_slice(&fc0.to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());

        // Pcd 1 (UTF-16LE)
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        plc_pcd.extend_from_slice(&piece1_off.to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());

        table_stream.push(0x02); // Pcdt tag
        table_stream.extend_from_slice(&(plc_pcd.len() as u32).to_le_bytes());
        table_stream.extend_from_slice(&plc_pcd);

        // Write fcClx = 0, lcbClx = table_stream.len() at 0x01A2 / 0x01A6
        word_doc[0x01A2..0x01A6].copy_from_slice(&0u32.to_le_bytes());
        word_doc[0x01A6..0x01AA].copy_from_slice(&(table_stream.len() as u32).to_le_bytes());

        build_cfbf_v3(&[("WordDocument", &word_doc), ("1Table", &table_stream)])
    }

    #[test]
    fn parses_synthetic_ww8_doc_piece_table_and_table_cells() {
        let bytes = build_synthetic_doc();
        let doc = parse_doc_bytes(&bytes).unwrap();
        assert_eq!(doc.sections.len(), 1);
        let blocks = &doc.sections[0].blocks;
        assert_eq!(blocks.len(), 3);

        // Block 0: Paragraph "Title Line"
        match &blocks[0] {
            Block::Paragraph(p) => {
                assert_eq!(p.items.len(), 1);
                assert!(matches!(
                    &p.items[0],
                    ParaItem::Run(Run { content: RunContent::Text(t), .. }) if t == "Title Line"
                ));
            }
            _ => panic!("expected paragraph"),
        }

        // Block 1: Table with 1 row, 2 cells ("Col1", "Col2")
        match &blocks[1] {
            Block::Table(tbl) => {
                assert_eq!(tbl.rows.len(), 1);
                assert_eq!(tbl.rows[0].cells.len(), 2);
                assert!(matches!(
                    &tbl.rows[0].cells[0].blocks[0],
                    Block::Paragraph(p)
                        if matches!(&p.items[0], ParaItem::Run(Run { content: RunContent::Text(t), .. }) if t == "Col1")
                ));
                assert!(matches!(
                    &tbl.rows[0].cells[1].blocks[0],
                    Block::Paragraph(p)
                        if matches!(&p.items[0], ParaItem::Run(Run { content: RunContent::Text(t), .. }) if t == "Col2")
                ));
            }
            _ => panic!("expected table"),
        }

        // Block 2: UTF-16LE paragraph with page break "第二页" + PageBreak + "中文内容"
        match &blocks[2] {
            Block::Paragraph(p) => {
                assert_eq!(p.items.len(), 3);
                assert!(matches!(
                    &p.items[0],
                    ParaItem::Run(Run { content: RunContent::Text(t), .. }) if t == "第二页"
                ));
                assert!(matches!(
                    &p.items[1],
                    ParaItem::Run(Run {
                        content: RunContent::Break(BreakKind::Page),
                        ..
                    })
                ));
                assert!(matches!(
                    &p.items[2],
                    ParaItem::Run(Run { content: RunContent::Text(t), .. }) if t == "中文内容"
                ));
            }
            _ => panic!("expected paragraph"),
        }
    }

    #[test]
    fn doc_fallback_works_when_clx_is_absent() {
        let mut word_doc = vec![0u8; 0x0200];
        word_doc[0x00..0x02].copy_from_slice(&WW8_MAGIC.to_le_bytes());
        let text = b"Fallback Paragraph\rSecond Line\r";
        let fc_min = word_doc.len() as u32;
        word_doc.extend_from_slice(text);
        let fc_mac = word_doc.len() as u32;
        word_doc[0x18..0x1C].copy_from_slice(&fc_min.to_le_bytes());
        word_doc[0x1C..0x20].copy_from_slice(&fc_mac.to_le_bytes());

        let bytes = build_cfbf_v3(&[("WordDocument", &word_doc)]);
        let doc = parse_doc_bytes(&bytes).unwrap();
        assert_eq!(doc.sections[0].blocks.len(), 2);
        assert!(matches!(
            &doc.sections[0].blocks[0],
            Block::Paragraph(p)
                if matches!(&p.items[0], ParaItem::Run(Run { content: RunContent::Text(t), .. }) if t == "Fallback Paragraph")
        ));
    }
}
