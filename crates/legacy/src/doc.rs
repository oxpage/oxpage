//! Pure-Rust `.doc` (WW8 / Word 97-2003) binary parser into `oxpage_model::Document`.
//!
//! Decodes CFBF/OLE2 containers, FIB offsets, `SttbFfn` font tables, `Clx` piece tables,
//! `PlcfbteChpx` character runs, `PlcfbtePapx` paragraph & TAPX table properties,
//! `Plcfsed` SEPX page/margin/column geometry, `Plcfhdd` headers/footers, and `Data` stream
//! `PICF` inline images (PNG/JPEG/BMP/GIF/EMF/WMF).

use crate::LegacyError;
use crate::cfbf::CfbfArchive;
use encoding_rs::WINDOWS_1252;
use oxpage_model::{
    Alignment, Block, BreakKind, Document, Drawing, LineSpacingRule, ParaItem, ParaProps,
    Paragraph, RelFrom, Run, RunContent, RunProps, Section, SectionProps, SecurityLimits, Table,
    TableCell, TableRow, TableWidth, VMerge, VertAlign, WrapMode,
};
use std::collections::HashMap;

const WW8_MAGIC: u16 = 0xA5EC;
const FIB_FLAG_ENCRYPTED: u16 = 0x0100;
const FIB_FLAG_WHICH_TBL_STM: u16 = 0x0200;

/// Parse a binary `.doc` (WW8 inside OLE2/CFBF) file into `oxpage_model::Document`.
pub fn parse_doc_bytes(bytes: &[u8]) -> Result<Document, LegacyError> {
    parse_doc_bytes_with_password(bytes, None)
}

/// Parse an optionally password-protected binary `.doc` (WW8 RC4 / CryptoAPI RC4) file.
pub fn parse_doc_bytes_with_password(
    bytes: &[u8],
    password: Option<&str>,
) -> Result<Document, LegacyError> {
    parse_doc_bytes_with_options(bytes, password, &SecurityLimits::default())
}

/// Parse a binary `.doc` file enforcing explicit `SecurityLimits`.
pub fn parse_doc_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Document, LegacyError> {
    parse_doc_bytes_with_options(bytes, None, limits)
}

fn parse_doc_bytes_with_options(
    bytes: &[u8],
    password: Option<&str>,
    limits: &SecurityLimits,
) -> Result<Document, LegacyError> {
    let archive = CfbfArchive::parse_with_limits(bytes, limits)?;
    let mut word_doc = archive.read_stream_ignore_case("WordDocument")?;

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
    let table_stream_name = if (flags & FIB_FLAG_WHICH_TBL_STM) != 0 {
        "1Table"
    } else {
        "0Table"
    };

    let mut table_stream_opt = archive.read_stream_ignore_case(table_stream_name).ok();
    let mut data_stream_opt = archive.read_stream_ignore_case("Data").ok();

    if (flags & FIB_FLAG_ENCRYPTED) != 0 {
        const FIB_FLAG_OBFUSCATION: u16 = 0x8000;
        if (flags & FIB_FLAG_OBFUSCATION) != 0 {
            return Err(LegacyError::Unsupported(
                "legacy XOR-obfuscated .doc files are not supported".into(),
            ));
        }
        let pwd = password.ok_or(LegacyError::PasswordRequired)?;
        let ts = table_stream_opt
            .as_mut()
            .ok_or_else(|| LegacyError::MissingStream(table_stream_name.into()))?;
        let (cipher, hdr_len) = crate::legacy_crypto::LegacyRc4Cipher::from_rc4_header(ts, pwd)?;
        // Per [MS-DOC] §2.2.6.1, WordDocument is decrypted from offset 0x44 in 512-byte RC4 blocks,
        // and the Table stream is decrypted from after the encryption header in 512-byte blocks.
        cipher.decrypt_blocked_in_place(&mut word_doc, 0x44, 512);
        cipher.decrypt_blocked_in_place(ts, hdr_len, 512);
        if let Some(ref mut ds) = data_stream_opt {
            cipher.decrypt_blocked_in_place(ds, 0, 512);
        }
    }

    let fib = read_fib_offsets(&word_doc);

    let font_names = if let Some(ref ts) = table_stream_opt
        && fib.lcb_sttbfffn >= 4
    {
        parse_font_table(ts, fib.fc_sttbfffn, fib.lcb_sttbfffn)
    } else {
        Vec::new()
    };

    let chpx_runs = if let Some(ref ts) = table_stream_opt
        && fib.lcb_chpx >= 8
    {
        parse_chpx_runs(&word_doc, ts, fib.fc_chpx, fib.lcb_chpx, &font_names)
    } else {
        Vec::new()
    };

    let papx_runs = if let Some(ref ts) = table_stream_opt
        && fib.lcb_papx >= 8
    {
        parse_papx_runs(&word_doc, ts, fib.fc_papx, fib.lcb_papx)
    } else {
        Vec::new()
    };

    let mut section_props = if let Some(ref ts) = table_stream_opt
        && fib.lcb_plcfsed >= 16
    {
        parse_section_props(&word_doc, ts, fib.fc_plcfsed, fib.lcb_plcfsed)
    } else {
        SectionProps::default()
    };

    let all_styled_chars: Vec<StyledChar> = if fib.lcb_clx > 0
        && let Some(ref table_stream) = table_stream_opt
        && let Some(chars) = extract_styled_chars_from_clx(
            &word_doc,
            table_stream,
            fib.fc_clx,
            fib.lcb_clx,
            &chpx_runs,
        ) {
        chars
    } else {
        fallback_extract_text(&word_doc)
            .chars()
            .map(|ch| StyledChar {
                ch,
                fc: 0,
                rpr: RunProps::default(),
                pic_location: None,
            })
            .collect()
    };

    let main_len = if fib.ccp_text > 0 {
        (fib.ccp_text as usize).min(all_styled_chars.len())
    } else {
        all_styled_chars.len()
    };

    let mut media: HashMap<String, Vec<u8>> = HashMap::new();
    let mut media_counter: usize = 0;

    let mut main_blocks = build_blocks_from_ww8_styled(
        &all_styled_chars[..main_len],
        &papx_runs,
        data_stream_opt.as_deref(),
        &mut media,
        &mut media_counter,
        section_props.width_twips - section_props.margin_left - section_props.margin_right,
    );

    let mut doc = Document {
        media,
        ..Document::default()
    };

    // Extract default header (story 7) and footer (story 8) from Plcfhdd when present.
    if fib.ccp_hdd > 0
        && let Some(ref ts) = table_stream_opt
        && fib.lcb_plcfhdd >= 8
    {
        let hdd_base = (fib.ccp_text as usize).saturating_add(fib.ccp_ftn as usize);
        let hdd_end = hdd_base
            .saturating_add(fib.ccp_hdd as usize)
            .min(all_styled_chars.len());
        if hdd_base < hdd_end {
            let hdd_chars = &all_styled_chars[hdd_base..hdd_end];
            let stories = parse_plcfhdd_stories(ts, fib.fc_plcfhdd, fib.lcb_plcfhdd);
            let usable_w = (section_props.width_twips
                - section_props.margin_left
                - section_props.margin_right)
                .max(1440);
            if let Some((s, e)) = stories.get(7).copied()
                && s < e
                && e <= hdd_chars.len()
            {
                let hblocks = build_blocks_from_ww8_styled(
                    &hdd_chars[s..e],
                    &papx_runs,
                    data_stream_opt.as_deref(),
                    &mut doc.media,
                    &mut media_counter,
                    usable_w,
                );
                if has_non_empty_block(&hblocks) {
                    let rid = "rIdDocHdrDef".to_string();
                    doc.headers.insert(rid.clone(), hblocks);
                    section_props.header_rid = Some(rid);
                }
            }
            if let Some((s, e)) = stories.get(8).copied()
                && s < e
                && e <= hdd_chars.len()
            {
                let fblocks = build_blocks_from_ww8_styled(
                    &hdd_chars[s..e],
                    &papx_runs,
                    data_stream_opt.as_deref(),
                    &mut doc.media,
                    &mut media_counter,
                    usable_w,
                );
                if has_non_empty_block(&fblocks) {
                    let rid = "rIdDocFtrDef".to_string();
                    doc.footers.insert(rid.clone(), fblocks);
                    section_props.footer_rid = Some(rid);
                }
            }
        }
    }

    // Recover embedded OLE MathType equations & legacy OLE charts from ObjectPool/* storages
    for obj in crate::ole_objects::extract_ole_objects_from_archive(&archive, true) {
        match obj {
            crate::ole_objects::EmbeddedOleObject::Equation { expression } => {
                main_blocks.push(Block::Paragraph(Paragraph {
                    ppr: ParaProps {
                        jc: Some(Alignment::Center),
                        space_before_twips: Some(80),
                        space_after_twips: Some(80),
                        ..ParaProps::default()
                    },
                    rpr_default: RunProps::default(),
                    items: vec![ParaItem::Run(Run {
                        rpr: RunProps {
                            ascii_font: Some("Cambria Math".to_string()),
                            hansi_font: Some("Cambria Math".to_string()),
                            italic: Some(true),
                            size_half_pt: Some(22),
                            ..RunProps::default()
                        },
                        content: RunContent::Text(expression),
                    })],
                    ..Paragraph::default()
                }));
            }
            crate::ole_objects::EmbeddedOleObject::Chart { title, rows } => {
                if let Some(t) = title {
                    main_blocks.push(Block::Paragraph(Paragraph {
                        ppr: ParaProps {
                            space_before_twips: Some(120),
                            space_after_twips: Some(60),
                            ..ParaProps::default()
                        },
                        rpr_default: RunProps::default(),
                        items: vec![ParaItem::Run(Run {
                            rpr: RunProps {
                                bold: Some(true),
                                size_half_pt: Some(22),
                                ..RunProps::default()
                            },
                            content: RunContent::Text(format!("[Chart] {t}")),
                        })],
                        ..Paragraph::default()
                    }));
                }
                if !rows.is_empty() {
                    let ncols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    let col_w = (9000 / ncols as i32).max(900);
                    let tbl_rows = rows
                        .into_iter()
                        .enumerate()
                        .map(|(ri, cells)| TableRow {
                            cells: cells
                                .into_iter()
                                .map(|text| TableCell {
                                    blocks: vec![Block::Paragraph(Paragraph {
                                        ppr: ParaProps::default(),
                                        rpr_default: RunProps::default(),
                                        items: vec![ParaItem::Run(Run {
                                            rpr: RunProps {
                                                bold: Some(ri == 0),
                                                size_half_pt: Some(18),
                                                ..RunProps::default()
                                            },
                                            content: RunContent::Text(text),
                                        })],
                                        ..Paragraph::default()
                                    })],
                                    width: TableWidth::Dxa(col_w),
                                    grid_span: 1,
                                    vmerge: VMerge::None,
                                    shading_fill: if ri == 0 {
                                        Some("F1F5F9".to_string())
                                    } else {
                                        None
                                    },
                                    ..TableCell::default()
                                })
                                .collect(),
                            is_header: ri == 0,
                            ..TableRow::default()
                        })
                        .collect();
                    main_blocks.push(Block::Table(Table {
                        grid_cols_twips: vec![col_w; ncols],
                        rows: tbl_rows,
                        ..Table::default()
                    }));
                }
            }
            crate::ole_objects::EmbeddedOleObject::PreviewImage { .. } => {}
        }
    }

    doc.sections.push(Section {
        props: section_props,
        blocks: main_blocks,
    });
    Ok(doc)
}

fn has_non_empty_block(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => !p.items.is_empty(),
        Block::Table(t) => !t.rows.is_empty(),
    })
}

#[derive(Debug, Clone, Default)]
struct FibOffsets {
    ccp_text: u32,
    ccp_ftn: u32,
    ccp_hdd: u32,
    fc_plcfsed: usize,
    lcb_plcfsed: usize,
    fc_plcfhdd: usize,
    lcb_plcfhdd: usize,
    fc_chpx: usize,
    lcb_chpx: usize,
    fc_papx: usize,
    lcb_papx: usize,
    fc_sttbfffn: usize,
    lcb_sttbfffn: usize,
    fc_clx: usize,
    lcb_clx: usize,
}

#[derive(Debug, Clone)]
struct StyledChar {
    ch: char,
    fc: u32,
    rpr: RunProps,
    pic_location: Option<u32>,
}

#[derive(Debug, Clone)]
struct ChpxRange {
    fc_start: u32,
    fc_end: u32,
    rpr: RunProps,
    pic_location: Option<u32>,
}

#[derive(Debug, Clone, Default)]
struct TapxProps {
    col_widths_twips: Vec<i32>,
    cell_vmerges: Vec<VMerge>,
    cell_shadings: Vec<Option<String>>,
    is_header: bool,
    cant_split: bool,
    row_height_twips: Option<i32>,
    table_align: Option<Alignment>,
}

#[derive(Debug, Clone, Default)]
struct PapxInfo {
    istd: u16,
    ppr: ParaProps,
    is_list: bool,
    tapx: Option<TapxProps>,
}

#[derive(Debug, Clone)]
struct PapxRange {
    fc_start: u32,
    fc_end: u32,
    info: PapxInfo,
}

fn read_fc_lcb(word_doc: &[u8], base: usize, idx: usize) -> (usize, usize) {
    let off = base.saturating_add(idx.saturating_mul(8));
    if off.saturating_add(8) <= word_doc.len() {
        (
            read_u32_le(word_doc, off) as usize,
            read_u32_le(word_doc, off + 4) as usize,
        )
    } else {
        (0, 0)
    }
}

fn read_fib_offsets(word_doc: &[u8]) -> FibOffsets {
    // Default WW8 offsets: fibRgLw @ 0x40, fibRgFcLcb @ 0x9A
    let mut fib_rg_lw_off = 0x40usize;
    let mut fib_rg_fc_off = 0x9Ausize;

    if word_doc.len() >= 34 {
        let csw = read_u16_le(word_doc, 32) as usize;
        let cslw_off = 34usize.saturating_add(csw.saturating_mul(2));
        if csw > 0 && cslw_off + 2 <= word_doc.len() {
            let cslw = read_u16_le(word_doc, cslw_off) as usize;
            if cslw > 0 {
                fib_rg_lw_off = cslw_off + 2;
                let cb_fc_off = fib_rg_lw_off.saturating_add(cslw.saturating_mul(4));
                if cb_fc_off + 2 <= word_doc.len() {
                    fib_rg_fc_off = cb_fc_off + 2;
                }
            }
        }
    }

    let ccp_text = if fib_rg_lw_off + 16 <= word_doc.len() {
        read_u32_le(word_doc, fib_rg_lw_off + 12)
    } else {
        0
    };
    let ccp_ftn = if fib_rg_lw_off + 20 <= word_doc.len() {
        read_u32_le(word_doc, fib_rg_lw_off + 16)
    } else {
        0
    };
    let ccp_hdd = if fib_rg_lw_off + 24 <= word_doc.len() {
        read_u32_le(word_doc, fib_rg_lw_off + 20)
    } else {
        0
    };

    let (fc_plcfsed, lcb_plcfsed) = read_fc_lcb(word_doc, fib_rg_fc_off, 6);
    let (fc_plcfhdd, lcb_plcfhdd) = read_fc_lcb(word_doc, fib_rg_fc_off, 11);
    let (fc_chpx, lcb_chpx) = read_fc_lcb(word_doc, fib_rg_fc_off, 12);
    let (fc_papx, lcb_papx) = read_fc_lcb(word_doc, fib_rg_fc_off, 13);
    let (fc_sttbfffn, lcb_sttbfffn) = read_fc_lcb(word_doc, fib_rg_fc_off, 15);
    let (fc_clx, lcb_clx) = read_fc_lcb(word_doc, fib_rg_fc_off, 33);

    FibOffsets {
        ccp_text,
        ccp_ftn,
        ccp_hdd,
        fc_plcfsed,
        lcb_plcfsed,
        fc_plcfhdd,
        lcb_plcfhdd,
        fc_chpx,
        lcb_chpx,
        fc_papx,
        lcb_papx,
        fc_sttbfffn,
        lcb_sttbfffn,
        fc_clx,
        lcb_clx,
    }
}

/// Decode `[MS-DOC] §2.9.273 SttbfFfn` font table (`ftc` index -> font family name).
fn parse_font_table(table_stream: &[u8], fc: usize, lcb: usize) -> Vec<String> {
    let Some(end) = fc.checked_add(lcb) else {
        return Vec::new();
    };
    let Some(slice) = table_stream.get(fc..end) else {
        return Vec::new();
    };
    if slice.len() < 4 {
        return Vec::new();
    }

    let mut pos = 0usize;
    if read_u16_le(slice, 0) == 0xFFFF && slice.len() >= 6 {
        pos = 2;
    }
    if pos + 4 > slice.len() {
        return Vec::new();
    }
    let c_data = usize::from(read_u16_le(slice, pos));
    pos += 4; // skip cData (2B) + cbExtra (2B)

    let mut fonts = Vec::with_capacity(c_data.min(256));
    for _ in 0..c_data {
        if pos >= slice.len() {
            break;
        }
        let cb_ffn_m1 = usize::from(slice[pos]);
        let entry_start = pos + 1;
        let Some(entry_end) = entry_start.checked_add(cb_ffn_m1) else {
            break;
        };
        if entry_end > slice.len() {
            break;
        }
        let entry = &slice[entry_start..entry_end];
        // FFN fixed header is 39 bytes (`prq/ff/wWeight/chs/ixchSzAlt/panose[10]/fs[24]`)
        // followed by null-terminated UTF-16LE font name `xszFfn`.
        let name = if entry.len() > 39 {
            decode_utf16le_z(&entry[39..])
        } else {
            String::new()
        };
        fonts.push(name);
        pos = entry_end;
    }
    fonts
}

fn decode_utf16le_z(bytes: &[u8]) -> String {
    let mut units = Vec::new();
    for pair in bytes.as_chunks::<2>().0 {
        let u = u16::from_le_bytes(*pair);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units).trim().to_string()
}

fn ww8_ico_to_hex(ico: u8) -> Option<&'static str> {
    match ico {
        1 => Some("000000"),
        2 => Some("0000FF"),
        3 => Some("00FFFF"),
        4 => Some("00FF00"),
        5 => Some("FF00FF"),
        6 => Some("FF0000"),
        7 => Some("FFFF00"),
        8 => Some("FFFFFF"),
        9 => Some("000080"),
        10 => Some("008080"),
        11 => Some("008000"),
        12 => Some("800080"),
        13 => Some("800000"),
        14 => Some("808000"),
        15 => Some("808080"),
        16 => Some("C0C0C0"),
        _ => None,
    }
}

fn parse_chpx_runs(
    word_doc: &[u8],
    table_stream: &[u8],
    fc_chpx: usize,
    lcb_chpx: usize,
    font_names: &[String],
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
            let (rpr, pic_location) = decode_chpx_grpprl(grpprl, font_names);
            if pic_location.is_some()
                || rpr.size_half_pt.is_some()
                || rpr.bold.is_some()
                || rpr.italic.is_some()
                || rpr.color.is_some()
                || rpr.underline.is_some()
                || rpr.strike.is_some()
                || rpr.vert_align.is_some()
                || rpr.ascii_font.is_some()
                || rpr.east_asia_font.is_some()
            {
                ranges.push(ChpxRange {
                    fc_start,
                    fc_end,
                    rpr,
                    pic_location,
                });
            }
        }
    }
    ranges.sort_by_key(|r| r.fc_start);
    ranges
}

fn next_sprm<'a>(grpprl: &'a [u8], pos: &mut usize) -> Option<(u16, &'a [u8])> {
    if *pos + 2 > grpprl.len() {
        return None;
    }
    let sprm = read_u16_le(grpprl, *pos);
    *pos += 2;
    let spra = (sprm >> 13) & 0x07;
    let op_len = match spra {
        0 | 1 => 1usize,
        2 | 4 | 5 => 2usize,
        3 => 4usize,
        7 => 3usize,
        6 => {
            if sprm == 0xD608 || sprm == 0xC615 {
                // sprmTDefTable / sprmPChgTabs use a 2-byte length
                if *pos + 2 > grpprl.len() {
                    return None;
                }
                let cb_raw = usize::from(read_u16_le(grpprl, *pos));
                *pos += 2;
                let rem = grpprl.len().saturating_sub(*pos);
                let std_len = cb_raw.saturating_sub(1);
                if sprm == 0xD608 && *pos < grpprl.len() {
                    let itc_mac = usize::from(grpprl[*pos]);
                    let min_centers = 1 + (itc_mac + 1) * 2;
                    if std_len < min_centers && cb_raw <= rem {
                        cb_raw
                    } else {
                        std_len.min(rem)
                    }
                } else {
                    std_len.min(rem)
                }
            } else {
                if *pos >= grpprl.len() {
                    return None;
                }
                let l = usize::from(grpprl[*pos]);
                *pos += 1;
                l
            }
        }
        _ => return None,
    };
    if *pos + op_len > grpprl.len() {
        return None;
    }
    let op = &grpprl[*pos..*pos + op_len];
    *pos += op_len;
    Some((sprm, op))
}

fn decode_chpx_grpprl(grpprl: &[u8], font_names: &[String]) -> (RunProps, Option<u32>) {
    let mut rpr = RunProps::default();
    let mut pic_location: Option<u32> = None;
    let mut pos = 0usize;

    while let Some((sprm, op)) = next_sprm(grpprl, &mut pos) {
        match sprm {
            0x0835 if !op.is_empty() => {
                // sprmCFBold
                rpr.bold = Some((op[0] & 0x01) != 0);
            }
            0x0836 if !op.is_empty() => {
                // sprmCFItalic
                rpr.italic = Some((op[0] & 0x01) != 0);
            }
            0x0837 if !op.is_empty() => {
                // sprmCFStrike
                rpr.strike = Some((op[0] & 0x01) != 0);
            }
            0x2A3E if !op.is_empty() => {
                // sprmCKul (underline style)
                if op[0] != 0 {
                    rpr.underline = Some("single".to_string());
                }
            }
            0x2A42 if !op.is_empty() => {
                // sprmCIco (legacy 16-color palette index)
                if rpr.color.is_none()
                    && let Some(hex) = ww8_ico_to_hex(op[0])
                {
                    rpr.color = Some(hex.to_string());
                }
            }
            0x2A48 if !op.is_empty() => {
                // sprmCIss (superscript / subscript)
                match op[0] {
                    1 => rpr.vert_align = Some(VertAlign::Superscript),
                    2 => rpr.vert_align = Some(VertAlign::Subscript),
                    _ => {}
                }
            }
            0x4A43 if op.len() >= 2 => {
                // sprmCHps (font size in half-points)
                let hps = read_u16_le(op, 0);
                if hps > 0 {
                    rpr.size_half_pt = Some(i32::from(hps));
                }
            }
            0x4A4F if op.len() >= 2 => {
                // sprmCRgFtc0 (ASCII font index)
                let ftc = usize::from(read_u16_le(op, 0));
                if let Some(name) = font_names.get(ftc)
                    && !name.is_empty()
                {
                    rpr.ascii_font = Some(name.clone());
                    if rpr.hansi_font.is_none() {
                        rpr.hansi_font = Some(name.clone());
                    }
                }
            }
            0x4A50 if op.len() >= 2 => {
                // sprmCRgFtc1 (East Asian / FE font index)
                let ftc = usize::from(read_u16_le(op, 0));
                if let Some(name) = font_names.get(ftc)
                    && !name.is_empty()
                {
                    rpr.east_asia_font = Some(name.clone());
                }
            }
            0x4A51 if op.len() >= 2 => {
                // sprmCRgFtc2 (non-FE fallback font index)
                let ftc = usize::from(read_u16_le(op, 0));
                if let Some(name) = font_names.get(ftc)
                    && !name.is_empty()
                {
                    rpr.hansi_font = Some(name.clone());
                }
            }
            0x6870 if op.len() >= 4 => {
                // sprmCCv (4-byte RGB: R, G, B, 0x00)
                if op[3] == 0x00 {
                    rpr.color = Some(format!("{:02X}{:02X}{:02X}", op[0], op[1], op[2]));
                }
            }
            0x6A03 if op.len() >= 4 => {
                // sprmCPicLocation (offset in `Data` stream)
                pic_location = Some(read_u32_le(op, 0));
            }
            _ => {}
        }
    }
    (rpr, pic_location)
}

fn lookup_chpx(chpx_runs: &[ChpxRange], fc: u32) -> (RunProps, Option<u32>) {
    let idx = chpx_runs.partition_point(|r| r.fc_start <= fc);
    if idx > 0 {
        let cand = &chpx_runs[idx - 1];
        if fc >= cand.fc_start && fc < cand.fc_end {
            return (cand.rpr.clone(), cand.pic_location);
        }
    }
    (RunProps::default(), None)
}

fn parse_papx_runs(
    word_doc: &[u8],
    table_stream: &[u8],
    fc_papx: usize,
    lcb_papx: usize,
) -> Vec<PapxRange> {
    let Some(end) = fc_papx.checked_add(lcb_papx) else {
        return Vec::new();
    };
    let Some(plc) = table_stream.get(fc_papx..end) else {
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
        // PAPX FKP: (crun + 1)*4 bytes rgfc + crun*13 bytes rgbx (BxPap)
        if crun == 0 || (crun + 1) * 4 + crun * 13 > 511 {
            continue;
        }
        let rgbx_base = (crun + 1) * 4;
        for r in 0..crun {
            let fc_start = read_u32_le(fkp, r * 4);
            let fc_end = read_u32_le(fkp, (r + 1) * 4);
            let b_off = usize::from(fkp[rgbx_base + r * 13]);
            if b_off == 0 {
                continue;
            }
            let papx_off = b_off * 2;
            if papx_off >= 511 {
                continue;
            }
            let cb_byte = usize::from(fkp[papx_off]);
            let (grp_start, grp_len) = if cb_byte == 0 {
                if papx_off + 1 >= 511 {
                    continue;
                }
                let cb2 = usize::from(fkp[papx_off + 1]);
                (papx_off + 2, cb2 * 2)
            } else {
                (papx_off + 1, cb_byte * 2 - 1)
            };
            if grp_len < 2 || grp_start + grp_len > 511 {
                continue;
            }
            let istd = read_u16_le(fkp, grp_start);
            let grpprl = &fkp[grp_start + 2..grp_start + grp_len];
            let info = decode_papx_grpprl(istd, grpprl);
            ranges.push(PapxRange {
                fc_start,
                fc_end,
                info,
            });
        }
    }
    ranges.sort_by_key(|r| r.fc_start);
    ranges
}

fn decode_papx_grpprl(istd: u16, grpprl: &[u8]) -> PapxInfo {
    let mut info = PapxInfo {
        istd,
        ..PapxInfo::default()
    };
    if (1..=9).contains(&istd) {
        info.ppr.outline_lvl = Some(i32::from(istd - 1));
    }
    let mut tapx = TapxProps::default();
    let mut has_tapx = false;

    let mut pos = 0usize;
    while let Some((sprm, op)) = next_sprm(grpprl, &mut pos) {
        match sprm {
            0x2403 | 0x2461 if !op.is_empty() => {
                // sprmPJc80 / sprmPJc
                info.ppr.jc = match op[0] {
                    0 => Some(Alignment::Left),
                    1 => Some(Alignment::Center),
                    2 => Some(Alignment::Right),
                    3 => Some(Alignment::Both),
                    4 => Some(Alignment::Distribute),
                    _ => None,
                };
            }
            0x2405 if !op.is_empty() => {
                info.ppr.keep_lines = Some(op[0] != 0);
            }
            0x2406 if !op.is_empty() => {
                info.ppr.keep_next = Some(op[0] != 0);
            }
            0x2407 if !op.is_empty() => {
                info.ppr.page_break_before = Some(op[0] != 0);
            }
            0x2640 if !op.is_empty() => {
                // sprmPOutLvl
                if op[0] < 9 {
                    info.ppr.outline_lvl = Some(i32::from(op[0]));
                }
            }
            0x460B if op.len() >= 2 => {
                // sprmPIlfo
                let ilfo = read_u16_le(op, 0);
                if ilfo > 0 {
                    info.is_list = true;
                }
            }
            0x260A if !op.is_empty() => {
                // sprmPIlvl
                info.ppr.ilvl = Some(i32::from(op[0]));
            }
            0x840E | 0x845D if op.len() >= 2 => {
                // sprmPDxaRight80 / sprmPDxaRight
                info.ppr.indent_right_twips = Some(i32::from(read_i16_le(op, 0)));
            }
            0x840F | 0x845E if op.len() >= 2 => {
                // sprmPDxaLeft80 / sprmPDxaLeft
                info.ppr.indent_left_twips = Some(i32::from(read_i16_le(op, 0)));
            }
            0x8411 | 0x8460 if op.len() >= 2 => {
                // sprmPDxaLeft180 / sprmPDxaLeft1
                let val = i32::from(read_i16_le(op, 0));
                if val >= 0 {
                    info.ppr.indent_first_line_twips = Some(val);
                    info.ppr.indent_hanging_twips = None;
                } else {
                    info.ppr.indent_hanging_twips = Some(-val);
                    info.ppr.indent_first_line_twips = None;
                }
            }
            0xA413 if op.len() >= 2 => {
                // sprmPDyaBefore
                info.ppr.space_before_twips = Some(i32::from(read_u16_le(op, 0)));
            }
            0xA414 if op.len() >= 2 => {
                // sprmPDyaAfter
                info.ppr.space_after_twips = Some(i32::from(read_u16_le(op, 0)));
            }
            0x6412 if op.len() >= 4 => {
                // sprmPDyaLine (LSPD: dyaLine i16, fMultLinespace u16)
                let dya = i32::from(read_i16_le(op, 0));
                let mult = read_u16_le(op, 2);
                if mult == 1 {
                    info.ppr.line_rule = Some(LineSpacingRule::Auto);
                    info.ppr.line_twips = Some(dya.abs().max(120));
                } else if dya < 0 {
                    info.ppr.line_rule = Some(LineSpacingRule::Exact);
                    info.ppr.line_twips = Some(-dya);
                } else if dya > 0 {
                    info.ppr.line_rule = Some(LineSpacingRule::AtLeast);
                    info.ppr.line_twips = Some(dya);
                }
            }
            0xC64D if op.len() >= 8 => {
                // sprmPShd (SHD: cvFore 4B, cvBack 4B, ipat 2B)
                if op[7] == 0x00 && !(op[4] == 0xFF && op[5] == 0xFF && op[6] == 0xFF) {
                    info.ppr.shading_fill =
                        Some(format!("{:02X}{:02X}{:02X}", op[4], op[5], op[6]));
                }
            }
            // ---- TAPX Table SPRMs ----
            0xD608 if !op.is_empty() => {
                // sprmTDefTable: itcMac (u8), rgdxaCenter ((itcMac+1) * i16), rgTc80 (itcMac * 20B)
                let itc_mac = usize::from(op[0]);
                let centers_bytes = (itc_mac + 1) * 2;
                if itc_mac > 0 && op.len() > centers_bytes {
                    let mut widths = Vec::with_capacity(itc_mac);
                    for c in 0..itc_mac {
                        let x0 = i32::from(read_i16_le(op, 1 + c * 2));
                        let x1 = i32::from(read_i16_le(op, 1 + (c + 1) * 2));
                        widths.push((x1 - x0).max(240));
                    }
                    tapx.col_widths_twips = widths;

                    let tc_base = 1 + centers_bytes;
                    let mut vmerges = Vec::with_capacity(itc_mac);
                    for c in 0..itc_mac {
                        let off = tc_base + c * 20;
                        if off + 2 <= op.len() {
                            let grf = read_u16_le(op, off);
                            // bit 5 (0x0020) = fVertMerge, bit 6 (0x0040) = fVertRestart
                            let vm = if (grf & 0x0040) != 0 {
                                VMerge::Restart
                            } else if (grf & 0x0020) != 0 {
                                VMerge::Continue
                            } else {
                                VMerge::None
                            };
                            vmerges.push(vm);
                        } else {
                            vmerges.push(VMerge::None);
                        }
                    }
                    tapx.cell_vmerges = vmerges;
                    has_tapx = true;
                }
            }
            0x3404 if !op.is_empty() => {
                tapx.is_header = op[0] != 0;
                has_tapx = true;
            }
            0x3403 if !op.is_empty() => {
                tapx.cant_split = op[0] != 0;
                has_tapx = true;
            }
            0x9407 if op.len() >= 2 => {
                let h = i32::from(read_i16_le(op, 0)).abs();
                if h > 0 {
                    tapx.row_height_twips = Some(h);
                    has_tapx = true;
                }
            }
            0x5400 | 0x548A if op.len() >= 2 => {
                let jc = read_u16_le(op, 0);
                tapx.table_align = match jc {
                    0 => Some(Alignment::Left),
                    1 => Some(Alignment::Center),
                    2 => Some(Alignment::Right),
                    _ => None,
                };
                has_tapx = true;
            }
            0xD612 if op.len() >= 10 => {
                // sprmTDefTableShd (array of 10-byte SHD structures)
                let count = op.len() / 10;
                let mut shds = Vec::with_capacity(count);
                for c in 0..count {
                    let s = &op[c * 10..c * 10 + 10];
                    if s[7] == 0x00 && !(s[4] == 0xFF && s[5] == 0xFF && s[6] == 0xFF) {
                        shds.push(Some(format!("{:02X}{:02X}{:02X}", s[4], s[5], s[6])));
                    } else {
                        shds.push(None);
                    }
                }
                tapx.cell_shadings = shds;
                has_tapx = true;
            }
            _ => {}
        }
    }

    if has_tapx {
        info.tapx = Some(tapx);
    }
    info
}

fn lookup_papx(papx_runs: &[PapxRange], fc: u32) -> Option<&PapxInfo> {
    let idx = papx_runs.partition_point(|r| r.fc_start <= fc);
    if idx > 0 {
        let cand = &papx_runs[idx - 1];
        if fc >= cand.fc_start && fc < cand.fc_end {
            return Some(&cand.info);
        }
    }
    None
}

/// Decode `[MS-DOC]` `Plcfsed` + `SEPX` for page dimensions, orientation, margins, and columns.
fn parse_section_props(
    word_doc: &[u8],
    table_stream: &[u8],
    fc_plcfsed: usize,
    lcb_plcfsed: usize,
) -> SectionProps {
    let mut props = SectionProps::default();
    let Some(end) = fc_plcfsed.checked_add(lcb_plcfsed) else {
        return props;
    };
    let Some(plc) = table_stream.get(fc_plcfsed..end) else {
        return props;
    };
    // Plcfsed: (n+1)*4 bytes CP + n*12 bytes Sed => len = 16*n + 4
    if plc.len() < 20 || (plc.len() - 4) % 16 != 0 {
        return props;
    }
    let n = (plc.len() - 4) / 16;
    let sed_base = (n + 1) * 4;
    if sed_base + 12 > plc.len() {
        return props;
    }
    // Use first section descriptor's SEPX offset (i32 at Sed + 2)
    let fc_sepx = i32::from_le_bytes([
        plc[sed_base + 2],
        plc[sed_base + 3],
        plc[sed_base + 4],
        plc[sed_base + 5],
    ]);
    if fc_sepx <= 0 {
        return props;
    }
    let sepx_off = fc_sepx as usize;
    if sepx_off + 2 > word_doc.len() {
        return props;
    }
    let cb = usize::from(read_u16_le(word_doc, sepx_off));
    let Some(grpprl) = word_doc.get(sepx_off + 2..sepx_off + 2 + cb) else {
        return props;
    };

    let mut landscape = false;
    let mut pos = 0usize;
    while let Some((sprm, op)) = next_sprm(grpprl, &mut pos) {
        match sprm {
            0xB01F if op.len() >= 2 => {
                // sprmSXaPage
                let w = i32::from(read_u16_le(op, 0));
                if w >= 1440 {
                    props.width_twips = w;
                }
            }
            0xB020 if op.len() >= 2 => {
                // sprmSYaPage
                let h = i32::from(read_u16_le(op, 0));
                if h >= 1440 {
                    props.height_twips = h;
                }
            }
            0x301D if !op.is_empty() => {
                // sprmSBOrientation (2 = landscape)
                landscape = op[0] == 2;
            }
            0xB021 if op.len() >= 2 => {
                props.margin_left = i32::from(read_u16_le(op, 0));
            }
            0xB022 if op.len() >= 2 => {
                props.margin_right = i32::from(read_u16_le(op, 0));
            }
            0x9023 if op.len() >= 2 => {
                props.margin_top = i32::from(read_i16_le(op, 0)).abs();
            }
            0x9024 if op.len() >= 2 => {
                props.margin_bottom = i32::from(read_i16_le(op, 0)).abs();
            }
            0xB017 if op.len() >= 2 => {
                props.header_twips = i32::from(read_u16_le(op, 0));
            }
            0xB018 if op.len() >= 2 => {
                props.footer_twips = i32::from(read_u16_le(op, 0));
            }
            0x500B if op.len() >= 2 => {
                let cols = usize::from(read_u16_le(op, 0)) + 1;
                props.cols_num = cols.clamp(1, 8);
            }
            0x900C if op.len() >= 2 => {
                props.cols_space_twips = i32::from(read_i16_le(op, 0)).abs();
            }
            _ => {}
        }
    }
    if landscape && props.width_twips < props.height_twips {
        std::mem::swap(&mut props.width_twips, &mut props.height_twips);
    }
    props
}

fn parse_plcfhdd_stories(table_stream: &[u8], fc: usize, lcb: usize) -> Vec<(usize, usize)> {
    let Some(end) = fc.checked_add(lcb) else {
        return Vec::new();
    };
    let Some(plc) = table_stream.get(fc..end) else {
        return Vec::new();
    };
    if plc.len() < 8 || plc.len() % 4 != 0 {
        return Vec::new();
    }
    let count = plc.len() / 4;
    let mut stories = Vec::with_capacity(count.saturating_sub(1));
    for i in 0..count.saturating_sub(1) {
        let s = read_u32_le(plc, i * 4) as usize;
        let e = read_u32_le(plc, (i + 1) * 4) as usize;
        stories.push((s, e));
    }
    stories
}

/// Extract an inline image from the `Data` stream at a WW8 `PICF` offset.
fn extract_picf_image(data_stream: &[u8], pic_off: u32) -> Option<(Vec<u8>, i64, i64)> {
    let off = pic_off as usize;
    if off + 68 > data_stream.len() {
        return None;
    }
    let lcb = read_u32_le(data_stream, off) as usize;
    let cb_header = usize::from(read_u16_le(data_stream, off + 4));
    if cb_header < 44 || lcb <= cb_header {
        return None;
    }
    let payload_start = off.checked_add(cb_header)?;
    let payload_end = off.checked_add(lcb)?.min(data_stream.len());
    if payload_start >= payload_end {
        return None;
    }
    let dxa_goal = i32::from(read_i16_le(data_stream, off + 28)).max(0);
    let dya_goal = i32::from(read_i16_le(data_stream, off + 30)).max(0);
    let mx = i32::from(read_u16_le(data_stream, off + 32));
    let my = i32::from(read_u16_le(data_stream, off + 34));
    let scale_x = if mx > 0 { mx } else { 1000 };
    let scale_y = if my > 0 { my } else { 1000 };

    let payload = &data_stream[payload_start..payload_end];
    let img_bytes = extract_image_bytes_from_picf_payload(payload)?;

    // Twips -> EMU (1 twip = 635 EMU); fallback to 240x160 pt if goal is 0
    let cx_emu = if dxa_goal > 0 {
        i64::from(dxa_goal) * i64::from(scale_x) * 635 / 1000
    } else {
        240 * 12_700
    };
    let cy_emu = if dya_goal > 0 {
        i64::from(dya_goal) * i64::from(scale_y) * 635 / 1000
    } else {
        160 * 12_700
    };
    Some((img_bytes, cx_emu.max(12_700), cy_emu.max(12_700)))
}

fn extract_image_bytes_from_picf_payload(payload: &[u8]) -> Option<Vec<u8>> {
    // 1. Direct magic scan for PNG / JPEG / GIF (covers both raw PICF and OfficeArt Escher Blip)
    if let Some(pos) = find_subslice(payload, b"\x89PNG\r\n\x1a\n") {
        // Trim at PNG IEND chunk if present
        let rest = &payload[pos..];
        if let Some(iend) = find_subslice(rest, b"IEND")
            && iend + 8 <= rest.len()
        {
            return Some(rest[..iend + 8].to_vec());
        }
        return Some(rest.to_vec());
    }
    if let Some(pos) = find_subslice(payload, b"\xFF\xD8\xFF") {
        let rest = &payload[pos..];
        if let Some(eoi) = find_subslice(rest, b"\xFF\xD9") {
            return Some(rest[..eoi + 2].to_vec());
        }
        return Some(rest.to_vec());
    }
    if let Some(pos) =
        find_subslice(payload, b"GIF89a").or_else(|| find_subslice(payload, b"GIF87a"))
    {
        return Some(payload[pos..].to_vec());
    }
    // 2. OfficeArt Escher Blip record scan (0xF01D JPEG, 0xF01E PNG, 0xF01F DIB)
    let mut i = 0usize;
    while i + 8 <= payload.len() {
        let ver_inst = read_u16_le(payload, i);
        let rec_type = read_u16_le(payload, i + 2);
        let rec_len = read_u32_le(payload, i + 4) as usize;
        if matches!(rec_type, 0xF01D..=0xF01F) && i + 8 + rec_len <= payload.len() {
            let inst = ver_inst >> 4;
            let extra_uid = matches!(inst, 0x46B | 0x6E1 | 0x6E3 | 0x7A9);
            let skip = if extra_uid { 33 } else { 17 };
            if rec_len > skip {
                return Some(payload[i + 8 + skip..i + 8 + rec_len].to_vec());
            }
        }
        i += 1;
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_styled_chars_from_clx(
    word_doc: &[u8],
    table_stream: &[u8],
    fc_clx: usize,
    lcb_clx: usize,
    chpx_runs: &[ChpxRange],
) -> Option<Vec<StyledChar>> {
    let clx_end = fc_clx.checked_add(lcb_clx)?;
    let clx = table_stream.get(fc_clx..clx_end)?;

    let mut pos = 0usize;
    let mut plc_pcd: Option<&[u8]> = None;

    while pos < clx.len() {
        match clx[pos] {
            0x01 => {
                if pos + 3 > clx.len() {
                    break;
                }
                let cb = read_u16_le(clx, pos + 1) as usize;
                pos = pos.checked_add(3)?.checked_add(cb)?;
            }
            0x02 => {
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
                    let (rpr, pic_location) = lookup_chpx(chpx_runs, fc);
                    for ch in decoded.chars() {
                        out.push(StyledChar {
                            ch,
                            fc,
                            rpr: rpr.clone(),
                            pic_location,
                        });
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
                    let (rpr, pic_location) = lookup_chpx(chpx_runs, fc);
                    out.push(StyledChar {
                        ch,
                        fc,
                        rpr,
                        pic_location,
                    });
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
fn strip_word_fields_styled(raw: &[StyledChar]) -> Vec<StyledChar> {
    let mut out = Vec::with_capacity(raw.len());
    let mut field_code_depth: usize = 0;
    let mut field_stack: Vec<bool> = Vec::new();

    for sc in raw {
        match sc.ch {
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
                    out.push(sc.clone());
                }
            }
        }
    }
    out
}

fn build_blocks_from_ww8_styled(
    raw: &[StyledChar],
    papx_runs: &[PapxRange],
    data_stream: Option<&[u8]>,
    media: &mut HashMap<String, Vec<u8>>,
    media_counter: &mut usize,
    usable_twips: i32,
) -> Vec<Block> {
    let cleaned = strip_word_fields_styled(raw);
    let mut blocks: Vec<Block> = Vec::new();
    let mut current_table_rows: Vec<(TableRow, Option<TapxProps>)> = Vec::new();
    let mut current_row_cells: Vec<TableCell> = Vec::new();
    let mut pending_cell_paras: Vec<Block> = Vec::new();
    let mut cur_buf: Vec<StyledChar> = Vec::new();

    let flush_table = |rows_with_tapx: &mut Vec<(TableRow, Option<TapxProps>)>,
                       out_blocks: &mut Vec<Block>| {
        if rows_with_tapx.is_empty() {
            return;
        }
        let max_cols = rows_with_tapx
            .iter()
            .map(|(r, _)| r.cells.len())
            .max()
            .unwrap_or(1)
            .max(1);
        let fallback_w = usable_twips.max(2880);
        let default_col_w = fallback_w / (max_cols as i32);

        // Pick first TAPX with explicit column widths matching max_cols, or fallback uniform
        let grid_cols_twips = rows_with_tapx
            .iter()
            .find_map(|(_, t)| {
                t.as_ref()
                    .filter(|tp| tp.col_widths_twips.len() == max_cols)
                    .map(|tp| tp.col_widths_twips.clone())
            })
            .unwrap_or_else(|| vec![default_col_w; max_cols]);
        let table_align = rows_with_tapx
            .iter()
            .find_map(|(_, t)| t.as_ref().and_then(|tp| tp.table_align))
            .unwrap_or(Alignment::Left);
        let total_w: i32 = grid_cols_twips.iter().sum();

        let mut rows = Vec::with_capacity(rows_with_tapx.len());
        for (mut row, tapx_opt) in std::mem::take(rows_with_tapx) {
            if let Some(ref tp) = tapx_opt {
                row.is_header = tp.is_header;
                row.cant_split = tp.cant_split;
                row.height_twips = tp.row_height_twips;
            }
            for (ci, cell) in row.cells.iter_mut().enumerate() {
                let w = tapx_opt
                    .as_ref()
                    .and_then(|tp| tp.col_widths_twips.get(ci).copied())
                    .or_else(|| grid_cols_twips.get(ci).copied())
                    .unwrap_or(default_col_w);
                cell.width = TableWidth::Dxa(w);
                if let Some(vm) = tapx_opt
                    .as_ref()
                    .and_then(|tp| tp.cell_vmerges.get(ci).copied())
                {
                    cell.vmerge = vm;
                }
                if let Some(Some(fill)) = tapx_opt.as_ref().and_then(|tp| tp.cell_shadings.get(ci))
                {
                    cell.shading_fill = Some(fill.clone());
                }
            }
            rows.push(row);
        }

        out_blocks.push(Block::Table(Table {
            align: table_align,
            width: TableWidth::Dxa(total_w.max(240)),
            fixed_layout: true,
            grid_cols_twips,
            cell_mar_top: 60,
            cell_mar_bottom: 60,
            cell_mar_left: 108,
            cell_mar_right: 108,
            border_pt: 0.5,
            rows,
            ..Table::default()
        }));
    };

    let mut i = 0usize;
    while i < cleaned.len() {
        let sc = &cleaned[i];
        let term_fc = sc.fc;
        i += 1;
        match sc.ch {
            '\x07' => {
                if cur_buf.is_empty()
                    && pending_cell_paras.is_empty()
                    && !current_row_cells.is_empty()
                {
                    let tapx = lookup_papx(papx_runs, term_fc).and_then(|p| p.tapx.clone());
                    current_table_rows.push((
                        TableRow {
                            cells: std::mem::take(&mut current_row_cells),
                            ..TableRow::default()
                        },
                        tapx,
                    ));
                } else {
                    if !cur_buf.is_empty() || pending_cell_paras.is_empty() {
                        let papx = lookup_papx(papx_runs, term_fc);
                        pending_cell_paras.push(Block::Paragraph(make_paragraph_styled(
                            &cur_buf,
                            papx,
                            data_stream,
                            media,
                            media_counter,
                        )));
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
                if i < cleaned.len() && cleaned[i].ch == '\n' {
                    i += 1;
                }
                let papx = lookup_papx(papx_runs, term_fc);
                let para = make_paragraph_styled(&cur_buf, papx, data_stream, media, media_counter);
                cur_buf.clear();
                if !current_row_cells.is_empty() {
                    pending_cell_paras.push(Block::Paragraph(para));
                } else {
                    flush_table(&mut current_table_rows, &mut blocks);
                    blocks.push(Block::Paragraph(para));
                }
            }
            '\n' => {
                let papx = lookup_papx(papx_runs, term_fc);
                let para = make_paragraph_styled(&cur_buf, papx, data_stream, media, media_counter);
                cur_buf.clear();
                if !current_row_cells.is_empty() {
                    pending_cell_paras.push(Block::Paragraph(para));
                } else {
                    flush_table(&mut current_table_rows, &mut blocks);
                    blocks.push(Block::Paragraph(para));
                }
            }
            _ => cur_buf.push(sc.clone()),
        }
    }

    if !cur_buf.is_empty() {
        let last_fc = cur_buf.last().map_or(0, |s| s.fc);
        let papx = lookup_papx(papx_runs, last_fc);
        let para = make_paragraph_styled(&cur_buf, papx, data_stream, media, media_counter);
        if !current_row_cells.is_empty() {
            pending_cell_paras.push(Block::Paragraph(para));
            current_row_cells.push(TableCell {
                width: TableWidth::Auto,
                grid_span: 1,
                blocks: std::mem::take(&mut pending_cell_paras),
                ..TableCell::default()
            });
        } else {
            flush_table(&mut current_table_rows, &mut blocks);
            blocks.push(Block::Paragraph(para));
        }
    }
    if !current_row_cells.is_empty() {
        current_table_rows.push((
            TableRow {
                cells: std::mem::take(&mut current_row_cells),
                ..TableRow::default()
            },
            None,
        ));
    }
    flush_table(&mut current_table_rows, &mut blocks);
    blocks
}

fn rpr_same_style(a: &RunProps, b: &RunProps) -> bool {
    a.size_half_pt == b.size_half_pt
        && a.bold == b.bold
        && a.italic == b.italic
        && a.color == b.color
        && a.underline == b.underline
        && a.strike == b.strike
        && a.vert_align == b.vert_align
        && a.ascii_font == b.ascii_font
        && a.east_asia_font == b.east_asia_font
}

fn heading_default_rpr(istd: u16) -> RunProps {
    let size = match istd {
        1 => Some(32), // 16pt
        2 => Some(28), // 14pt
        3 => Some(24), // 12pt
        4 => Some(22), // 11pt
        _ => None,
    };
    if let Some(sz) = size {
        RunProps {
            size_half_pt: Some(sz),
            bold: Some(true),
            ..RunProps::default()
        }
    } else {
        RunProps::default()
    }
}

fn make_paragraph_styled(
    raw_para: &[StyledChar],
    papx: Option<&PapxInfo>,
    data_stream: Option<&[u8]>,
    media: &mut HashMap<String, Vec<u8>>,
    media_counter: &mut usize,
) -> Paragraph {
    let mut items: Vec<ParaItem> = Vec::new();
    let mut text_run = String::new();
    let mut cur_rpr = RunProps::default();

    let mut ppr = papx.map(|p| p.ppr.clone()).unwrap_or_default();
    let rpr_default = papx
        .map(|p| heading_default_rpr(p.istd))
        .unwrap_or_default();

    if let Some(p) = papx
        && p.is_list
        && !raw_para.is_empty()
    {
        let lvl = p.ppr.ilvl.unwrap_or(0).clamp(0, 6);
        if ppr.indent_left_twips.is_none() {
            ppr.indent_left_twips = Some(360 * (lvl + 1));
        }
        items.push(ParaItem::Run(Run {
            rpr: rpr_default.clone(),
            content: RunContent::Text("• ".to_string()),
        }));
    }

    let flush_text = |buf: &mut String, rpr: &RunProps, items: &mut Vec<ParaItem>| {
        if !buf.is_empty() {
            items.push(ParaItem::Run(Run {
                rpr: rpr.clone(),
                content: RunContent::Text(std::mem::take(buf)),
            }));
        }
    };

    for sc in raw_para {
        match sc.ch {
            '\x01' => {
                if let Some(pic_off) = sc.pic_location
                    && let Some(ds) = data_stream
                    && let Some((img_bytes, cx_emu, cy_emu)) = extract_picf_image(ds, pic_off)
                {
                    flush_text(&mut text_run, &cur_rpr, &mut items);
                    *media_counter += 1;
                    let rid = format!("rIdDocImg{}", *media_counter);
                    media.insert(rid.clone(), img_bytes);
                    items.push(ParaItem::Run(Run {
                        rpr: sc.rpr.clone(),
                        content: RunContent::Drawing(Drawing {
                            inline: true,
                            cx_emu,
                            cy_emu,
                            rot_deg: 0.0,
                            crop_left: 0.0,
                            rid: Some(rid),
                            pos_h_emu: 0,
                            pos_v_emu: 0,
                            rel_h: RelFrom::Column,
                            rel_v: RelFrom::Paragraph,
                            dist_t_emu: 0,
                            dist_b_emu: 0,
                            dist_l_emu: 0,
                            dist_r_emu: 0,
                            wrap: WrapMode::None,
                            behind_doc: false,
                        }),
                    }));
                }
            }
            '\x0C' => {
                flush_text(&mut text_run, &cur_rpr, &mut items);
                items.push(ParaItem::Run(Run {
                    rpr: sc.rpr.clone(),
                    content: RunContent::Break(BreakKind::Page),
                }));
            }
            '\x0B' => {
                flush_text(&mut text_run, &cur_rpr, &mut items);
                items.push(ParaItem::Run(Run {
                    rpr: sc.rpr.clone(),
                    content: RunContent::Break(BreakKind::Line),
                }));
            }
            '\t' => {
                flush_text(&mut text_run, &cur_rpr, &mut items);
                items.push(ParaItem::Run(Run {
                    rpr: sc.rpr.clone(),
                    content: RunContent::Tab,
                }));
            }
            c if c < ' ' => {}
            c => {
                if text_run.is_empty() {
                    cur_rpr = sc.rpr.clone();
                } else if !rpr_same_style(&cur_rpr, &sc.rpr) {
                    flush_text(&mut text_run, &cur_rpr, &mut items);
                    cur_rpr = sc.rpr.clone();
                }
                text_run.push(c);
            }
        }
    }
    flush_text(&mut text_run, &cur_rpr, &mut items);

    Paragraph {
        ppr,
        rpr_default,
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
fn read_i16_le(buf: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([buf[off], buf[off + 1]])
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
        let piece0_str = "Title Line\rCol1\x07Col2\x07\x07";
        let piece1_str = "第二页\x0C中文内容\r";
        let cp0 = 0u32;
        let cp1 = piece0_str.chars().count() as u32;
        let cp2 = cp1 + (piece1_str.chars().count() as u32);

        let mut word_doc = vec![0u8; 0x0200];
        word_doc[0x00..0x02].copy_from_slice(&WW8_MAGIC.to_le_bytes());
        word_doc[0x02..0x04].copy_from_slice(&0x00C1u16.to_le_bytes());
        word_doc[0x0A..0x0C].copy_from_slice(&FIB_FLAG_WHICH_TBL_STM.to_le_bytes());
        word_doc[0x20..0x22].copy_from_slice(&14u16.to_le_bytes());
        word_doc[0x3E..0x40].copy_from_slice(&22u16.to_le_bytes());
        word_doc[0x4C..0x50].copy_from_slice(&cp2.to_le_bytes());

        let piece0_off = word_doc.len() as u32;
        word_doc.extend_from_slice(piece0_str.as_bytes());
        if !word_doc.len().is_multiple_of(2) {
            word_doc.push(0);
        }
        let piece1_off = word_doc.len() as u32;
        for u in piece1_str.encode_utf16() {
            word_doc.extend_from_slice(&u.to_le_bytes());
        }

        let mut table_stream = Vec::new();
        table_stream.push(0x01);
        table_stream.extend_from_slice(&2u16.to_le_bytes());
        table_stream.extend_from_slice(&[0xAA, 0xBB]);

        let mut plc_pcd = Vec::new();
        plc_pcd.extend_from_slice(&cp0.to_le_bytes());
        plc_pcd.extend_from_slice(&cp1.to_le_bytes());
        plc_pcd.extend_from_slice(&cp2.to_le_bytes());

        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        let fc0 = (piece0_off * 2) | 0x4000_0000;
        plc_pcd.extend_from_slice(&fc0.to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());

        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        plc_pcd.extend_from_slice(&piece1_off.to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());

        table_stream.push(0x02);
        table_stream.extend_from_slice(&(plc_pcd.len() as u32).to_le_bytes());
        table_stream.extend_from_slice(&plc_pcd);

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
    fn parses_ww8_fonts_papx_tapx_sepx_and_inline_picf_image() {
        // Text: "Heading\r\x01\rA\x07B\x07\x07"
        let text = "Heading\r\x01\rA\x07B\x07\x07";
        let cp_total = text.len() as u32;

        // Allocate WordDocument: 0x0200 FIB + text + FKP page 2 (0x0400 CHPX) + FKP page 3 (0x0600 PAPX) + SEPX @ 0x0800
        let mut word_doc = vec![0u8; 0x0900];
        word_doc[0x00..0x02].copy_from_slice(&WW8_MAGIC.to_le_bytes());
        word_doc[0x02..0x04].copy_from_slice(&0x00C1u16.to_le_bytes());
        word_doc[0x0A..0x0C].copy_from_slice(&FIB_FLAG_WHICH_TBL_STM.to_le_bytes());
        word_doc[0x20..0x22].copy_from_slice(&14u16.to_le_bytes());
        word_doc[0x3E..0x40].copy_from_slice(&22u16.to_le_bytes());
        word_doc[0x4C..0x50].copy_from_slice(&cp_total.to_le_bytes());

        let text_off = 0x0200u32;
        word_doc[text_off as usize..text_off as usize + text.len()]
            .copy_from_slice(text.as_bytes());

        // --- CHPX FKP at page 2 (0x0400): run 0 = [0x200..0x208) font ftc0=0 ("Calibri") + bold,
        //                                  run 1 = [0x208..0x209) pic_location=0 ---
        let chpx_page = 0x0400usize;
        let fkp = &mut word_doc[chpx_page..chpx_page + 512];
        fkp[511] = 2; // crun = 2
        fkp[0..4].copy_from_slice(&text_off.to_le_bytes());
        fkp[4..8].copy_from_slice(&(text_off + 8).to_le_bytes());
        fkp[8..12].copy_from_slice(&(text_off + 9).to_le_bytes());
        // rgb at offset 12: b_off0 = 64 (byte 128), b_off1 = 96 (byte 192)
        fkp[12] = 64;
        fkp[13] = 96;
        // CHPX 0 @ 128: sprmCFBold=1 (3B), sprmCRgFtc0=0 (4B), sprmCKul=1 (3B) => 10 bytes
        let chpx0 = [0x35, 0x08, 0x01, 0x4F, 0x4A, 0x00, 0x00, 0x3E, 0x2A, 0x01];
        fkp[128] = chpx0.len() as u8;
        fkp[129..129 + chpx0.len()].copy_from_slice(&chpx0);
        // CHPX 1 @ 192: sprmCPicLocation=0 (6B)
        let chpx1 = [0x03, 0x6A, 0x00, 0x00, 0x00, 0x00];
        fkp[192] = chpx1.len() as u8;
        fkp[193..193 + chpx1.len()].copy_from_slice(&chpx1);

        // --- PAPX FKP at page 3 (0x0600):
        //     run 0 = [0x200..0x208) istd=1 (Heading 1), jc=Center, indentLeft=720
        //     run 1 = [0x208..0x20F) table row end @ 0x20E with sprmTDefTable (2 cols: 2400, 4800) + is_header ---
        let papx_page = 0x0600usize;
        let pfkp = &mut word_doc[papx_page..papx_page + 512];
        pfkp[511] = 2; // crun = 2
        pfkp[0..4].copy_from_slice(&text_off.to_le_bytes());
        pfkp[4..8].copy_from_slice(&(text_off + 8).to_le_bytes());
        pfkp[8..12].copy_from_slice(&(text_off + cp_total).to_le_bytes());
        // rgbx starts at (2+1)*4 = 12, each entry is 13 bytes
        pfkp[12] = 64; // papx0 @ 128
        pfkp[12 + 13] = 96; // papx1 @ 192
        // papx0 @ 128: cb=0, cb2=6 (12 bytes): istd=1 (2B) + sprmPJc=Center (3B) + sprmPDxaLeft=720 (4B) + pad(3B)
        let mut grp0 = Vec::new();
        grp0.extend_from_slice(&1u16.to_le_bytes()); // istd = Heading 1
        grp0.extend_from_slice(&0x2461u16.to_le_bytes());
        grp0.push(1); // Center
        grp0.extend_from_slice(&0x845Eu16.to_le_bytes());
        grp0.extend_from_slice(&720i16.to_le_bytes());
        while grp0.len() % 2 != 0 {
            grp0.push(0);
        }
        pfkp[128] = 0;
        pfkp[129] = (grp0.len() / 2) as u8;
        pfkp[130..130 + grp0.len()].copy_from_slice(&grp0);

        // papx1 @ 192: istd=0 + sprmTTableHeader=1 + sprmTDefTable (2 cols: 0..2400, 2400..7200)
        let mut grp1 = Vec::new();
        grp1.extend_from_slice(&0u16.to_le_bytes()); // istd = 0
        grp1.extend_from_slice(&0x3404u16.to_le_bytes());
        grp1.push(1); // is_header = true
        grp1.extend_from_slice(&0xD608u16.to_le_bytes()); // sprmTDefTable
        let mut tdef = Vec::new();
        tdef.push(2); // 2 cols
        tdef.extend_from_slice(&0i16.to_le_bytes());
        tdef.extend_from_slice(&2400i16.to_le_bytes());
        tdef.extend_from_slice(&7200i16.to_le_bytes());
        grp1.extend_from_slice(&((tdef.len() + 1) as u16).to_le_bytes());
        grp1.extend_from_slice(&tdef);
        if grp1.len() % 2 != 0 {
            grp1.push(0);
        }
        pfkp[192] = 0;
        pfkp[193] = (grp1.len() / 2) as u8;
        pfkp[194..194 + grp1.len()].copy_from_slice(&grp1);

        // --- SEPX at 0x0800: Landscape A4 (16838 x 11906), left/right margin 1080 ---
        let sepx_off = 0x0800usize;
        let mut sepx_grp = Vec::new();
        sepx_grp.extend_from_slice(&0xB01Fu16.to_le_bytes());
        sepx_grp.extend_from_slice(&16838u16.to_le_bytes());
        sepx_grp.extend_from_slice(&0xB020u16.to_le_bytes());
        sepx_grp.extend_from_slice(&11906u16.to_le_bytes());
        sepx_grp.extend_from_slice(&0xB021u16.to_le_bytes());
        sepx_grp.extend_from_slice(&1080u16.to_le_bytes());
        sepx_grp.extend_from_slice(&0xB022u16.to_le_bytes());
        sepx_grp.extend_from_slice(&1080u16.to_le_bytes());
        word_doc[sepx_off..sepx_off + 2].copy_from_slice(&(sepx_grp.len() as u16).to_le_bytes());
        word_doc[sepx_off + 2..sepx_off + 2 + sepx_grp.len()].copy_from_slice(&sepx_grp);

        // --- Build 1Table: Clx + PlcfbteChpx + PlcfbtePapx + SttbFfn + Plcfsed ---
        let mut ts = Vec::new();
        // 1. Clx
        let fc_clx = ts.len() as u32;
        let mut plc_pcd = Vec::new();
        plc_pcd.extend_from_slice(&0u32.to_le_bytes());
        plc_pcd.extend_from_slice(&cp_total.to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        plc_pcd.extend_from_slice(&((text_off * 2) | 0x4000_0000).to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        ts.push(0x02);
        ts.extend_from_slice(&(plc_pcd.len() as u32).to_le_bytes());
        ts.extend_from_slice(&plc_pcd);
        let lcb_clx = (ts.len() as u32) - fc_clx;

        // 2. PlcfbteChpx (1 page: pn=2)
        let fc_chpx = ts.len() as u32;
        ts.extend_from_slice(&text_off.to_le_bytes());
        ts.extend_from_slice(&(text_off + cp_total).to_le_bytes());
        ts.extend_from_slice(&2u32.to_le_bytes());
        let lcb_chpx = (ts.len() as u32) - fc_chpx;

        // 3. PlcfbtePapx (1 page: pn=3)
        let fc_papx = ts.len() as u32;
        ts.extend_from_slice(&text_off.to_le_bytes());
        ts.extend_from_slice(&(text_off + cp_total).to_le_bytes());
        ts.extend_from_slice(&3u32.to_le_bytes());
        let lcb_papx = (ts.len() as u32) - fc_papx;

        // 4. SttbFfn: 1 font = "Calibri"
        let fc_ffn = ts.len() as u32;
        ts.extend_from_slice(&1u16.to_le_bytes()); // cData = 1
        ts.extend_from_slice(&0u16.to_le_bytes()); // cbExtra = 0
        let mut ffn_body = vec![0u8; 39];
        for u in "Calibri\0".encode_utf16() {
            ffn_body.extend_from_slice(&u.to_le_bytes());
        }
        ts.push(ffn_body.len() as u8); // cbFfnM1
        ts.extend_from_slice(&ffn_body);
        let lcb_ffn = (ts.len() as u32) - fc_ffn;

        // 5. Plcfsed (1 section pointing to sepx_off = 0x0800)
        let fc_sed = ts.len() as u32;
        ts.extend_from_slice(&0u32.to_le_bytes());
        ts.extend_from_slice(&cp_total.to_le_bytes());
        let mut sed = [0u8; 12];
        sed[2..6].copy_from_slice(&(sepx_off as i32).to_le_bytes());
        ts.extend_from_slice(&sed);
        let lcb_sed = (ts.len() as u32) - fc_sed;

        // Write FibRgFcLcb pairs (base 0x9A)
        let write_pair = |wd: &mut [u8], idx: usize, fc: u32, lcb: u32| {
            let off = 0x9A + idx * 8;
            wd[off..off + 4].copy_from_slice(&fc.to_le_bytes());
            wd[off + 4..off + 8].copy_from_slice(&lcb.to_le_bytes());
        };
        write_pair(&mut word_doc, 6, fc_sed, lcb_sed);
        write_pair(&mut word_doc, 12, fc_chpx, lcb_chpx);
        write_pair(&mut word_doc, 13, fc_papx, lcb_papx);
        write_pair(&mut word_doc, 15, fc_ffn, lcb_ffn);
        write_pair(&mut word_doc, 33, fc_clx, lcb_clx);

        // --- Data stream: 68B PICF + minimal valid PNG bytes ---
        let mut png_bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        png_bytes.extend_from_slice(b"IEND\xAE\x42\x60\x82");
        let mut data_stream = vec![0u8; 68];
        let total_pic = (68 + png_bytes.len()) as u32;
        data_stream[0..4].copy_from_slice(&total_pic.to_le_bytes());
        data_stream[4..6].copy_from_slice(&68u16.to_le_bytes());
        data_stream[28..30].copy_from_slice(&2880i16.to_le_bytes()); // 2 inch wide
        data_stream[30..32].copy_from_slice(&1440i16.to_le_bytes()); // 1 inch tall
        data_stream[32..34].copy_from_slice(&1000u16.to_le_bytes());
        data_stream[34..36].copy_from_slice(&1000u16.to_le_bytes());
        data_stream.extend_from_slice(&png_bytes);

        let bytes = build_cfbf_v3(&[
            ("WordDocument", &word_doc),
            ("1Table", &ts),
            ("Data", &data_stream),
        ]);
        let doc = parse_doc_bytes(&bytes).unwrap();
        let sec = &doc.sections[0];

        // SEPX verified
        assert_eq!(sec.props.width_twips, 16838);
        assert_eq!(sec.props.height_twips, 11906);
        assert_eq!(sec.props.margin_left, 1080);

        // Block 0: Centered Heading 1 with Calibri + bold + underline + left indent 720
        match &sec.blocks[0] {
            Block::Paragraph(p) => {
                assert_eq!(p.ppr.jc, Some(Alignment::Center));
                assert_eq!(p.ppr.indent_left_twips, Some(720));
                assert_eq!(p.ppr.outline_lvl, Some(0));
                assert_eq!(p.rpr_default.size_half_pt, Some(32));
                match &p.items[0] {
                    ParaItem::Run(r) => {
                        assert_eq!(r.rpr.ascii_font.as_deref(), Some("Calibri"));
                        assert_eq!(r.rpr.bold, Some(true));
                        assert_eq!(r.rpr.underline.as_deref(), Some("single"));
                    }
                    _ => panic!("expected run"),
                }
            }
            _ => panic!("expected heading paragraph"),
        }

        // Block 1: Inline PICF image extracted from Data stream
        assert_eq!(doc.media.len(), 1);
        match &sec.blocks[1] {
            Block::Paragraph(p) => {
                assert!(matches!(
                    &p.items[0],
                    ParaItem::Run(Run { content: RunContent::Drawing(d), .. })
                        if d.inline && d.cx_emu == 2880 * 635 && d.cy_emu == 1440 * 635
                ));
            }
            _ => panic!("expected inline drawing paragraph"),
        }

        // Block 2: TAPX table with explicit column widths (2400, 4800) and header row
        match &sec.blocks[2] {
            Block::Table(t) => {
                assert_eq!(t.grid_cols_twips, vec![2400, 4800]);
                assert!(t.rows[0].is_header);
            }
            _ => panic!("expected tapx table"),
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

    #[test]
    fn decrypts_rc4_encrypted_ww8_doc_with_password() {
        let text = "Secret WW8 Contract\r";
        let cp_total = text.len() as u32;
        let mut word_doc = vec![0u8; 0x0200];
        word_doc[0x00..0x02].copy_from_slice(&WW8_MAGIC.to_le_bytes());
        word_doc[0x02..0x04].copy_from_slice(&0x00C1u16.to_le_bytes());
        // Encrypted + 1Table
        word_doc[0x0A..0x0C]
            .copy_from_slice(&(FIB_FLAG_ENCRYPTED | FIB_FLAG_WHICH_TBL_STM).to_le_bytes());
        word_doc[0x20..0x22].copy_from_slice(&14u16.to_le_bytes());
        word_doc[0x3E..0x40].copy_from_slice(&22u16.to_le_bytes());
        word_doc[0x4C..0x50].copy_from_slice(&cp_total.to_le_bytes());

        let text_off = word_doc.len() as u32;
        word_doc.extend_from_slice(text.as_bytes());

        // Build 1Table: 52-byte RC4 header + Clx starting at offset 52
        let (rc4_hdr, cipher) =
            crate::legacy_crypto::tests::make_standard_rc4_header("docpass", [0x19; 16]);
        let mut ts = rc4_hdr;
        let fc_clx = ts.len() as u32;
        let mut plc_pcd = Vec::new();
        plc_pcd.extend_from_slice(&0u32.to_le_bytes());
        plc_pcd.extend_from_slice(&cp_total.to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        plc_pcd.extend_from_slice(&((text_off * 2) | 0x4000_0000).to_le_bytes());
        plc_pcd.extend_from_slice(&0u16.to_le_bytes());
        ts.push(0x02);
        ts.extend_from_slice(&(plc_pcd.len() as u32).to_le_bytes());
        ts.extend_from_slice(&plc_pcd);
        let lcb_clx = (ts.len() as u32) - fc_clx;

        word_doc[0x01A2..0x01A6].copy_from_slice(&fc_clx.to_le_bytes());
        word_doc[0x01A6..0x01AA].copy_from_slice(&lcb_clx.to_le_bytes());

        // Encrypt WordDocument from 0x44 and 1Table from 52 in 512-byte RC4 blocks
        cipher.decrypt_blocked_in_place(&mut word_doc, 0x44, 512);
        cipher.decrypt_blocked_in_place(&mut ts, 52, 512);

        let cfbf = build_cfbf_v3(&[("WordDocument", &word_doc), ("1Table", &ts)]);

        assert!(matches!(
            parse_doc_bytes(&cfbf),
            Err(LegacyError::PasswordRequired)
        ));
        assert!(matches!(
            parse_doc_bytes_with_password(&cfbf, Some("wrong")),
            Err(LegacyError::InvalidPassword)
        ));
        let doc = parse_doc_bytes_with_password(&cfbf, Some("docpass")).expect("decrypt .doc");
        assert!(matches!(
            &doc.sections[0].blocks[0],
            Block::Paragraph(p)
                if matches!(&p.items[0], ParaItem::Run(Run { content: RunContent::Text(t), .. }) if t == "Secret WW8 Contract")
        ));
    }
}
