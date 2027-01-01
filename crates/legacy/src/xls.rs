//! Pure-Rust `.xls` (BIFF8 / Excel 97-2003) parser into `oxpage_xlsx::Workbook`.

use crate::LegacyError;
use crate::cfbf::CfbfArchive;
use crate::csv_loader::ensure_default_styles;
use oxpage_model::{Rgba, SecurityLimits, validate_cell_count};
use oxpage_xlsx::{
    AlignmentDef, BorderDef, BorderSide, BorderStyleKind, CellCoord, CellRange, CellRawValue,
    CellRecord, CellXf, ColDef, ColorSpec, DrawingAnchor, DrawingObject, DrawingObjectKind,
    FillDef, FontDef, FormulaCell, FormulaKind, HorizontalAlign, PageBreak, PageOrientation,
    PaneState, RowMeta, SharedStringItem, SheetPane, SheetState, VerticalAlign, Workbook,
    Worksheet, format_general,
};

const REC_BOF: u16 = 0x0809;
const REC_EOF: u16 = 0x000A;
const REC_HEADER: u16 = 0x0014;
const REC_FOOTER: u16 = 0x0015;
const REC_VERTICALPAGEBREAKS: u16 = 0x001A;
const REC_HORIZONTALPAGEBREAKS: u16 = 0x001B;
const REC_CONTINUE: u16 = 0x003C;
const REC_DATEMODE: u16 = 0x0022;
const REC_LEFTMARGIN: u16 = 0x0026;
const REC_RIGHTMARGIN: u16 = 0x0027;
const REC_TOPMARGIN: u16 = 0x0028;
const REC_BOTTOMMARGIN: u16 = 0x0029;
const REC_PRINTHEADERS: u16 = 0x002A;
const REC_PRINTGRIDLINES: u16 = 0x002B;
const REC_PANE: u16 = 0x0041;
const REC_DEFCOLWIDTH: u16 = 0x0055;
const REC_WSBOOL: u16 = 0x0081;
const REC_HCENTER: u16 = 0x0083;
const REC_VCENTER: u16 = 0x0084;
const REC_BOUNDSHEET: u16 = 0x0085;
const REC_PALETTE: u16 = 0x0092;
const REC_SETUP: u16 = 0x00A1;
const REC_MULBLANK: u16 = 0x00BE;
const REC_MSODRAWINGGROUP: u16 = 0x00EB;
const REC_MSODRAWING: u16 = 0x00EC;
const REC_BLANK: u16 = 0x0201;
const REC_DEFAULTROWHEIGHT: u16 = 0x0225;
const REC_WINDOW2: u16 = 0x023E;
const REC_SST: u16 = 0x00FC;
const REC_FORMAT: u16 = 0x041E;
const REC_FONT: u16 = 0x0031;
const REC_XF: u16 = 0x00E0;
const REC_COLINFO: u16 = 0x007D;
const REC_ROW: u16 = 0x0208;
const REC_NUMBER: u16 = 0x0203;
const REC_RK: u16 = 0x027E;
const REC_MULRK: u16 = 0x00BD;
const REC_LABELSST: u16 = 0x00FD;
const REC_LABEL: u16 = 0x0204;
const REC_RSTRING: u16 = 0x00D6;
const REC_BOOLERR: u16 = 0x0205;
const REC_FORMULA: u16 = 0x0006;
const REC_STRING: u16 = 0x0207;
const REC_MERGECELLS: u16 = 0x00E5;
// Auxiliary records that can appear between FORMULA (0x0006) and its cached STRING (0x0207).
const REC_SHRFMLA: u16 = 0x04BC;
const REC_ARRAY: u16 = 0x0221;
const REC_TABLE: u16 = 0x0236;

/// Parse a binary `.xls` (BIFF8 inside OLE2/CFBF) file into `oxpage_xlsx::Workbook`.
pub fn parse_xls_bytes(bytes: &[u8]) -> Result<Workbook, LegacyError> {
    parse_xls_bytes_with_password(bytes, None)
}

/// Parse an optionally password-protected binary `.xls` (BIFF8 RC4 / CryptoAPI RC4) file.
pub fn parse_xls_bytes_with_password(
    bytes: &[u8],
    password: Option<&str>,
) -> Result<Workbook, LegacyError> {
    parse_xls_bytes_with_options(bytes, password, &SecurityLimits::default())
}

/// Parse a binary `.xls` file enforcing explicit `SecurityLimits`.
pub fn parse_xls_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Workbook, LegacyError> {
    parse_xls_bytes_with_options(bytes, None, limits)
}

fn parse_xls_bytes_with_options(
    bytes: &[u8],
    password: Option<&str>,
    limits: &SecurityLimits,
) -> Result<Workbook, LegacyError> {
    let archive = CfbfArchive::parse_with_limits(bytes, limits)?;
    let raw_stream = if archive.has_stream_ignore_case("Workbook") {
        archive.read_stream_ignore_case("Workbook")?
    } else if archive.has_stream_ignore_case("Book") {
        archive.read_stream_ignore_case("Book")?
    } else {
        return Err(LegacyError::MissingStream("Workbook".into()));
    };

    let decrypted = crate::legacy_crypto::maybe_decrypt_biff8_stream(&raw_stream, password)?;
    let stream = decrypted.as_deref().unwrap_or(&raw_stream);
    parse_biff8_stream(stream, limits)
}

#[derive(Debug, Clone)]
struct BoundSheetInfo {
    name: String,
    offset: usize,
    state: SheetState,
    sheet_type: u8,
}

fn parse_biff8_stream(stream: &[u8], limits: &SecurityLimits) -> Result<Workbook, LegacyError> {
    let mut wb = Workbook::default();
    let mut bound_sheets: Vec<BoundSheetInfo> = Vec::new();
    let mut escher_group_buf: Vec<u8> = Vec::new();
    let mut pos = 0usize;
    let mut seen_bof = false;

    while pos + 4 <= stream.len() {
        let rec_id = read_u16_le(stream, pos);
        let rec_len = read_u16_le(stream, pos + 2) as usize;
        let payload_start = pos + 4;
        let payload_end = payload_start
            .checked_add(rec_len)
            .ok_or_else(|| LegacyError::Corrupted("BIFF8 record length overflow".into()))?;
        if payload_end > stream.len() {
            break;
        }
        let payload = &stream[payload_start..payload_end];
        pos = payload_end;

        match rec_id {
            REC_BOF => {
                seen_bof = true;
            }
            REC_EOF => {
                if seen_bof {
                    break;
                }
            }
            REC_DATEMODE => {
                if payload.len() >= 2 {
                    wb.date1904 = read_u16_le(payload, 0) == 1;
                }
            }
            REC_BOUNDSHEET => {
                if let Some(bs) = parse_boundsheet(payload) {
                    bound_sheets.push(bs);
                }
            }
            REC_SST => {
                let mut segments = vec![payload];
                // Gather all immediately following CONTINUE (0x003C) records
                while pos + 4 <= stream.len() && read_u16_le(stream, pos) == REC_CONTINUE {
                    let cont_len = read_u16_le(stream, pos + 2) as usize;
                    let cont_start = pos + 4;
                    let Some(cont_end) = cont_start.checked_add(cont_len) else {
                        break;
                    };
                    if cont_end > stream.len() {
                        break;
                    }
                    segments.push(&stream[cont_start..cont_end]);
                    pos = cont_end;
                }
                parse_sst(&segments, &mut wb.shared_strings)?;
            }
            REC_FORMAT => {
                if payload.len() >= 5 {
                    let ifmt = u32::from(read_u16_le(payload, 0));
                    if let Some((fmt_str, _)) = parse_xl_unicode_string(&payload[2..]) {
                        wb.styles.num_fmts.insert(ifmt, fmt_str);
                    }
                }
            }
            REC_FONT => {
                if let Some(font) = parse_font(payload) {
                    // BIFF8 specification: font index 4 is reserved/skipped!
                    if wb.styles.fonts.len() == 4 {
                        wb.styles.fonts.push(FontDef::default());
                    }
                    wb.styles.fonts.push(font);
                }
            }
            REC_PALETTE => {
                if payload.len() >= 2 {
                    let count = usize::from(read_u16_le(payload, 0));
                    // Standard BIFF8 palette covers indices 8..(8 + count); preserve 0..8 EGA entries
                    let mut palette = default_biff8_ega_colors();
                    for idx in 0..count {
                        let off = 2 + idx * 4;
                        if off + 4 > payload.len() {
                            break;
                        }
                        palette.push(Rgba::rgb(payload[off], payload[off + 1], payload[off + 2]));
                    }
                    wb.styles.indexed_colors = palette;
                }
            }
            REC_XF => {
                if wb.styles.fills.is_empty() {
                    wb.styles.fills.push(FillDef::None);
                    wb.styles.fills.push(FillDef::Pattern {
                        pattern_type: "gray125".to_string(),
                        fg: None,
                        bg: None,
                    });
                }
                if wb.styles.borders.is_empty() {
                    wb.styles.borders.push(BorderDef::default());
                }
                if let Some((mut xf, border_opt, fill_opt)) = parse_xf(payload) {
                    if let Some(border) = border_opt {
                        xf.border_id = wb.styles.borders.len() as u32;
                        xf.apply_border = Some(true);
                        wb.styles.borders.push(border);
                    }
                    if let Some(fill) = fill_opt {
                        xf.fill_id = wb.styles.fills.len() as u32;
                        xf.apply_fill = Some(true);
                        wb.styles.fills.push(fill);
                    }
                    wb.styles.cell_xfs.push(xf);
                }
            }
            REC_MSODRAWINGGROUP => {
                escher_group_buf.extend_from_slice(payload);
                while pos + 4 <= stream.len() && read_u16_le(stream, pos) == REC_CONTINUE {
                    let cont_len = read_u16_le(stream, pos + 2) as usize;
                    let cont_start = pos + 4;
                    let Some(cont_end) = cont_start.checked_add(cont_len) else {
                        break;
                    };
                    if cont_end > stream.len() {
                        break;
                    }
                    escher_group_buf.extend_from_slice(&stream[cont_start..cont_end]);
                    pos = cont_end;
                }
            }
            _ => {}
        }
    }

    if !escher_group_buf.is_empty() {
        let blips = extract_escher_blips(&escher_group_buf);
        for (idx, bytes) in blips.into_iter().enumerate() {
            wb.media.insert(format!("xls_blip_{}", idx + 1), bytes);
        }
    }

    ensure_default_styles(&mut wb);

    let mut total_cells: usize = 0;
    let media_count = wb.media.len();
    for (sheet_idx, bs) in bound_sheets.into_iter().enumerate() {
        // sheet_type 0x00 = worksheet; skip macro/chart/VB module substreams
        if bs.sheet_type != 0x00 {
            continue;
        }
        let mut ws = Worksheet {
            name: bs.name,
            sheet_id: (sheet_idx as u32) + 1,
            state: bs.state,
            ..Worksheet::default()
        };
        if bs.offset < stream.len() {
            parse_worksheet_substream(
                &stream[bs.offset..],
                &mut ws,
                media_count,
                &mut total_cells,
                limits,
            )?;
        }
        ws.cells.finalize_compact();
        wb.sheets.push(ws);
    }

    Ok(wb)
}

fn parse_worksheet_substream(
    substream: &[u8],
    ws: &mut Worksheet,
    media_count: usize,
    total_cells: &mut usize,
    limits: &SecurityLimits,
) -> Result<(), LegacyError> {
    let mut pos = 0usize;
    let mut depth = 0usize;
    let mut pending_formula_str: Option<(u32, u32, u32)> = None;
    let mut has_cells = false;
    let mut max_row = 0u32;
    let mut max_col = 0u32;
    let mut is_frozen_pane = false;
    let mut sheet_escher_buf: Vec<u8> = Vec::new();

    let mut track_cell = |r: u32, c: u32, total: &mut usize| -> Result<(), LegacyError> {
        *total = total.saturating_add(1);
        validate_cell_count(*total, limits)?;
        has_cells = true;
        if r > max_row {
            max_row = r;
        }
        if c > max_col {
            max_col = c;
        }
        Ok(())
    };

    while pos + 4 <= substream.len() {
        let rec_id = read_u16_le(substream, pos);
        let rec_len = read_u16_le(substream, pos + 2) as usize;
        let payload_start = pos + 4;
        let Some(payload_end) = payload_start.checked_add(rec_len) else {
            break;
        };
        if payload_end > substream.len() {
            break;
        }
        let payload = &substream[payload_start..payload_end];
        pos = payload_end;

        // Clear pending formula string if an unrelated record arrives
        if pending_formula_str.is_some()
            && !matches!(
                rec_id,
                REC_STRING | REC_SHRFMLA | REC_ARRAY | REC_TABLE | REC_CONTINUE
            )
        {
            pending_formula_str = None;
        }

        match rec_id {
            REC_BOF => {
                depth += 1;
            }
            REC_EOF => {
                if depth <= 1 {
                    break;
                }
                depth -= 1;
            }
            _ if depth > 1 => {
                // Skip embedded chart/object sub-BOF blocks inside worksheet
            }
            REC_LEFTMARGIN if payload.len() >= 8 => {
                ws.page_margins.left = f64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]);
            }
            REC_RIGHTMARGIN if payload.len() >= 8 => {
                ws.page_margins.right = f64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]);
            }
            REC_TOPMARGIN if payload.len() >= 8 => {
                ws.page_margins.top = f64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]);
            }
            REC_BOTTOMMARGIN if payload.len() >= 8 => {
                ws.page_margins.bottom = f64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]);
            }
            REC_SETUP if payload.len() >= 32 => {
                let paper = u32::from(read_u16_le(payload, 0));
                let scale = u32::from(read_u16_le(payload, 2));
                let fit_w = u32::from(read_u16_le(payload, 6));
                let fit_h = u32::from(read_u16_le(payload, 8));
                let opts = read_u16_le(payload, 10);
                // Bit 2 (0x0004) = fNoPls: paper/scale/orientation fields are invalid when set
                if (opts & 0x0004) == 0 {
                    if paper > 0 {
                        ws.page_setup.paper_size = paper;
                    }
                    if scale > 0 {
                        ws.page_setup.scale = scale;
                    }
                    ws.page_setup.orientation = if (opts & 0x0002) != 0 {
                        PageOrientation::Portrait
                    } else {
                        PageOrientation::Landscape
                    };
                }
                if fit_w > 0 {
                    ws.page_setup.fit_to_width = Some(fit_w);
                }
                if fit_h > 0 {
                    ws.page_setup.fit_to_height = Some(fit_h);
                }
                ws.page_margins.header = f64::from_le_bytes([
                    payload[16],
                    payload[17],
                    payload[18],
                    payload[19],
                    payload[20],
                    payload[21],
                    payload[22],
                    payload[23],
                ]);
                ws.page_margins.footer = f64::from_le_bytes([
                    payload[24],
                    payload[25],
                    payload[26],
                    payload[27],
                    payload[28],
                    payload[29],
                    payload[30],
                    payload[31],
                ]);
            }
            REC_DEFCOLWIDTH if payload.len() >= 2 => {
                let chars = read_u16_le(payload, 0);
                if chars > 0 {
                    ws.format_pr.base_col_width = u32::from(chars);
                }
            }
            REC_DEFAULTROWHEIGHT if payload.len() >= 4 => {
                let miy_rw = read_u16_le(payload, 2);
                if miy_rw > 0 {
                    ws.format_pr.default_row_height = f64::from(miy_rw) / 20.0;
                }
            }
            REC_COLINFO => {
                if payload.len() >= 10 {
                    let col_first = u32::from(read_u16_le(payload, 0));
                    let col_last = u32::from(read_u16_le(payload, 2));
                    let coldx = read_u16_le(payload, 4);
                    let ixfe = u32::from(read_u16_le(payload, 6));
                    let grbit = read_u16_le(payload, 8);
                    let hidden = (grbit & 0x0001) != 0;
                    ws.cols.push(ColDef {
                        min: col_first,
                        max: col_last,
                        width: Some(f64::from(coldx) / 256.0),
                        hidden,
                        custom_width: true,
                        style: Some(ixfe),
                    });
                }
            }
            REC_ROW => {
                if payload.len() >= 14 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let miy_rw = read_u16_le(payload, 6);
                    let grbit = read_u16_le(payload, 12);
                    let default_flag = (miy_rw & 0x8000) != 0;
                    let height_twips = miy_rw & 0x7FFF;
                    let hidden = (grbit & 0x0020) != 0;
                    let custom_height = (grbit & 0x0040) != 0;
                    let height_pt = if default_flag {
                        None
                    } else {
                        Some(f64::from(height_twips) / 20.0)
                    };
                    ws.row_meta.insert(
                        rw,
                        RowMeta {
                            height_pt,
                            custom_height,
                            hidden,
                            style: None,
                        },
                    );
                }
            }
            REC_NUMBER => {
                if payload.len() >= 14 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let col = u32::from(read_u16_le(payload, 2));
                    let ixfe = u32::from(read_u16_le(payload, 4));
                    let num = f64::from_le_bytes([
                        payload[6],
                        payload[7],
                        payload[8],
                        payload[9],
                        payload[10],
                        payload[11],
                        payload[12],
                        payload[13],
                    ]);
                    track_cell(rw, col, total_cells)?;
                    ws.cells
                        .insert_compact(rw, col, ixfe, CellRawValue::Number(num));
                }
            }
            REC_RK => {
                if payload.len() >= 10 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let col = u32::from(read_u16_le(payload, 2));
                    let ixfe = u32::from(read_u16_le(payload, 4));
                    let rk = read_u32_le(payload, 6);
                    track_cell(rw, col, total_cells)?;
                    ws.cells
                        .insert_compact(rw, col, ixfe, CellRawValue::Number(decode_rk(rk)));
                }
            }
            REC_MULRK => {
                if payload.len() >= 12 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let col_first = u32::from(read_u16_le(payload, 2));
                    let col_last = u32::from(read_u16_le(payload, payload.len() - 2));
                    if col_last >= col_first {
                        let count = (col_last - col_first + 1) as usize;
                        let rk_area = &payload[4..payload.len() - 2];
                        let available = rk_area.len() / 6;
                        for idx in 0..count.min(available) {
                            let off = idx * 6;
                            let ixfe = u32::from(read_u16_le(rk_area, off));
                            let rk = read_u32_le(rk_area, off + 2);
                            let col = col_first + (idx as u32);
                            track_cell(rw, col, total_cells)?;
                            ws.cells.insert_compact(
                                rw,
                                col,
                                ixfe,
                                CellRawValue::Number(decode_rk(rk)),
                            );
                        }
                    }
                }
            }
            REC_LABELSST => {
                if payload.len() >= 10 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let col = u32::from(read_u16_le(payload, 2));
                    let ixfe = u32::from(read_u16_le(payload, 4));
                    let isst = read_u32_le(payload, 6) as usize;
                    track_cell(rw, col, total_cells)?;
                    ws.cells
                        .insert_compact(rw, col, ixfe, CellRawValue::SharedString(isst));
                }
            }
            REC_LABEL | REC_RSTRING => {
                if payload.len() >= 9 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let col = u32::from(read_u16_le(payload, 2));
                    let ixfe = u32::from(read_u16_le(payload, 4));
                    if let Some((text, _)) = parse_xl_unicode_string(&payload[6..]) {
                        track_cell(rw, col, total_cells)?;
                        ws.cells
                            .insert_compact(rw, col, ixfe, CellRawValue::InlineString(text));
                    }
                }
            }
            REC_BOOLERR => {
                if payload.len() >= 8 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let col = u32::from(read_u16_le(payload, 2));
                    let ixfe = u32::from(read_u16_le(payload, 4));
                    let val_byte = payload[6];
                    let is_err = payload[7] != 0;
                    let raw = if is_err {
                        CellRawValue::Error(biff8_error_string(val_byte).to_string())
                    } else {
                        CellRawValue::Bool(val_byte != 0)
                    };
                    track_cell(rw, col, total_cells)?;
                    ws.cells.insert_compact(rw, col, ixfe, raw);
                }
            }
            REC_FORMULA => {
                if payload.len() >= 14 {
                    let rw = u32::from(read_u16_le(payload, 0));
                    let col = u32::from(read_u16_le(payload, 2));
                    let ixfe = u32::from(read_u16_le(payload, 4));
                    let val_bytes: [u8; 8] = [
                        payload[6],
                        payload[7],
                        payload[8],
                        payload[9],
                        payload[10],
                        payload[11],
                        payload[12],
                        payload[13],
                    ];
                    track_cell(rw, col, total_cells)?;

                    if val_bytes[6] == 0xFF && val_bytes[7] == 0xFF {
                        match val_bytes[0] {
                            0x00 => {
                                // Cached string result follows in a STRING (0x0207) record.
                                pending_formula_str = Some((rw, col, ixfe));
                                ws.cells.insert(
                                    rw,
                                    col,
                                    CellRecord {
                                        style_id: ixfe,
                                        raw_value: CellRawValue::Empty,
                                        formula: Some(FormulaCell {
                                            expr: String::new(),
                                            kind: FormulaKind::Normal,
                                            cached_value: None,
                                            evaluated_value: None,
                                        }),
                                        display_text: String::new(),
                                    },
                                );
                            }
                            0x01 => {
                                let b = val_bytes[2] != 0;
                                let cached = CellRawValue::Bool(b);
                                ws.cells.insert(
                                    rw,
                                    col,
                                    CellRecord {
                                        style_id: ixfe,
                                        raw_value: cached.clone(),
                                        formula: Some(FormulaCell {
                                            expr: String::new(),
                                            kind: FormulaKind::Normal,
                                            cached_value: Some(cached),
                                            evaluated_value: None,
                                        }),
                                        display_text: if b { "TRUE" } else { "FALSE" }.to_string(),
                                    },
                                );
                            }
                            0x02 => {
                                let err_str = biff8_error_string(val_bytes[2]).to_string();
                                let cached = CellRawValue::Error(err_str.clone());
                                ws.cells.insert(
                                    rw,
                                    col,
                                    CellRecord {
                                        style_id: ixfe,
                                        raw_value: cached.clone(),
                                        formula: Some(FormulaCell {
                                            expr: String::new(),
                                            kind: FormulaKind::Normal,
                                            cached_value: Some(cached),
                                            evaluated_value: None,
                                        }),
                                        display_text: err_str,
                                    },
                                );
                            }
                            0x03 => {
                                let cached = CellRawValue::InlineString(String::new());
                                ws.cells.insert(
                                    rw,
                                    col,
                                    CellRecord {
                                        style_id: ixfe,
                                        raw_value: cached.clone(),
                                        formula: Some(FormulaCell {
                                            expr: String::new(),
                                            kind: FormulaKind::Normal,
                                            cached_value: Some(cached),
                                            evaluated_value: None,
                                        }),
                                        display_text: String::new(),
                                    },
                                );
                            }
                            _ => {}
                        }
                    } else {
                        let num = f64::from_le_bytes(val_bytes);
                        let cached = CellRawValue::Number(num);
                        ws.cells.insert(
                            rw,
                            col,
                            CellRecord {
                                style_id: ixfe,
                                raw_value: cached.clone(),
                                formula: Some(FormulaCell {
                                    expr: String::new(),
                                    kind: FormulaKind::Normal,
                                    cached_value: Some(cached),
                                    evaluated_value: None,
                                }),
                                display_text: format_general(num),
                            },
                        );
                    }
                }
            }
            REC_STRING => {
                if let Some((rw, col, ixfe)) = pending_formula_str.take()
                    && let Some((s, _)) = parse_xl_unicode_string(payload)
                {
                    let cached = CellRawValue::InlineString(s.clone());
                    ws.cells.insert(
                        rw,
                        col,
                        CellRecord {
                            style_id: ixfe,
                            raw_value: cached.clone(),
                            formula: Some(FormulaCell {
                                expr: String::new(),
                                kind: FormulaKind::Normal,
                                cached_value: Some(cached),
                                evaluated_value: None,
                            }),
                            display_text: s,
                        },
                    );
                }
            }
            REC_HEADER if !payload.is_empty() => {
                if let Some((s, _)) = parse_xl_unicode_string(payload)
                    && !s.is_empty()
                {
                    ws.header_footer.odd_header = Some(s);
                }
            }
            REC_FOOTER if !payload.is_empty() => {
                if let Some((s, _)) = parse_xl_unicode_string(payload)
                    && !s.is_empty()
                {
                    ws.header_footer.odd_footer = Some(s);
                }
            }
            REC_PRINTGRIDLINES if payload.len() >= 2 => {
                ws.print_options.grid_lines = read_u16_le(payload, 0) != 0;
            }
            REC_PRINTHEADERS if payload.len() >= 2 => {
                ws.print_options.headings = read_u16_le(payload, 0) != 0;
            }
            REC_HCENTER if payload.len() >= 2 => {
                ws.print_options.horizontal_centered = read_u16_le(payload, 0) != 0;
            }
            REC_VCENTER if payload.len() >= 2 => {
                ws.print_options.vertical_centered = read_u16_le(payload, 0) != 0;
            }
            REC_WSBOOL if payload.len() >= 2 => {
                let flags = read_u16_le(payload, 0);
                ws.page_setup.fit_to_page = (flags & 0x0100) != 0;
            }
            REC_WINDOW2 if payload.len() >= 2 => {
                let opts = read_u16_le(payload, 0);
                ws.view.show_grid_lines = (opts & 0x0002) != 0;
                ws.view.show_row_col_headers = (opts & 0x0004) != 0;
                is_frozen_pane = (opts & 0x0008) != 0;
            }
            REC_PANE if payload.len() >= 10 => {
                let x_split = f64::from(read_u16_le(payload, 0));
                let y_split = f64::from(read_u16_le(payload, 2));
                let rw_top = u32::from(read_u16_le(payload, 4));
                let col_left = u32::from(read_u16_le(payload, 6));
                if x_split > 0.0 || y_split > 0.0 {
                    ws.view.pane = Some(SheetPane {
                        x_split,
                        y_split,
                        top_left_cell: Some(CellCoord::new(rw_top, col_left)),
                        active_pane: None,
                        state: if is_frozen_pane {
                            PaneState::Frozen
                        } else {
                            PaneState::Split
                        },
                    });
                }
            }
            REC_HORIZONTALPAGEBREAKS if payload.len() >= 2 => {
                let count = usize::from(read_u16_le(payload, 0));
                for idx in 0..count {
                    let off = 2 + idx * 6;
                    if off + 6 > payload.len() {
                        break;
                    }
                    ws.row_breaks.push(PageBreak {
                        id: u32::from(read_u16_le(payload, off)),
                        min: u32::from(read_u16_le(payload, off + 2)),
                        max: u32::from(read_u16_le(payload, off + 4)),
                        manual: true,
                    });
                }
            }
            REC_VERTICALPAGEBREAKS if payload.len() >= 2 => {
                let count = usize::from(read_u16_le(payload, 0));
                for idx in 0..count {
                    let off = 2 + idx * 6;
                    if off + 6 > payload.len() {
                        break;
                    }
                    ws.col_breaks.push(PageBreak {
                        id: u32::from(read_u16_le(payload, off)),
                        min: u32::from(read_u16_le(payload, off + 2)),
                        max: u32::from(read_u16_le(payload, off + 4)),
                        manual: true,
                    });
                }
            }
            REC_BLANK if payload.len() >= 6 => {
                let rw = u32::from(read_u16_le(payload, 0));
                let col = u32::from(read_u16_le(payload, 2));
                let ixfe = u32::from(read_u16_le(payload, 4));
                if ixfe > 0 {
                    track_cell(rw, col, total_cells)?;
                    ws.cells.insert_compact(rw, col, ixfe, CellRawValue::Empty);
                }
            }
            REC_MULBLANK if payload.len() >= 8 => {
                let rw = u32::from(read_u16_le(payload, 0));
                let col_first = u32::from(read_u16_le(payload, 2));
                let col_last = u32::from(read_u16_le(payload, payload.len() - 2));
                if col_last >= col_first {
                    let count = (col_last - col_first + 1) as usize;
                    let xf_area = &payload[4..payload.len() - 2];
                    let avail = xf_area.len() / 2;
                    for idx in 0..count.min(avail) {
                        let ixfe = u32::from(read_u16_le(xf_area, idx * 2));
                        if ixfe > 0 {
                            let col = col_first + (idx as u32);
                            track_cell(rw, col, total_cells)?;
                            ws.cells.insert_compact(rw, col, ixfe, CellRawValue::Empty);
                        }
                    }
                }
            }
            REC_MSODRAWING => {
                sheet_escher_buf.extend_from_slice(payload);
                while pos + 4 <= substream.len() && read_u16_le(substream, pos) == REC_CONTINUE {
                    let cont_len = read_u16_le(substream, pos + 2) as usize;
                    let cont_start = pos + 4;
                    let Some(cont_end) = cont_start.checked_add(cont_len) else {
                        break;
                    };
                    if cont_end > substream.len() {
                        break;
                    }
                    sheet_escher_buf.extend_from_slice(&substream[cont_start..cont_end]);
                    pos = cont_end;
                }
            }
            REC_MERGECELLS if payload.len() >= 2 => {
                let count = read_u16_le(payload, 0) as usize;
                let mut off = 2usize;
                for _ in 0..count {
                    if off + 8 > payload.len() {
                        break;
                    }
                    let rw_first = u32::from(read_u16_le(payload, off));
                    let rw_last = u32::from(read_u16_le(payload, off + 2));
                    let col_first = u32::from(read_u16_le(payload, off + 4));
                    let col_last = u32::from(read_u16_le(payload, off + 6));
                    ws.merge_cells.push(CellRange::new(
                        CellCoord::new(rw_first, col_first),
                        CellCoord::new(rw_last, col_last),
                    ));
                    off += 8;
                }
            }
            _ => {}
        }
    }

    if !sheet_escher_buf.is_empty() && media_count > 0 {
        parse_xls_escher_pictures(&sheet_escher_buf, media_count, &mut ws.drawings);
    }

    if has_cells {
        ws.dimension = Some(CellRange::new(
            CellCoord::new(0, 0),
            CellCoord::new(max_row, max_col),
        ));
    }
    Ok(())
}

/// Walk Escher `DggContainer` / `BStoreContainer` (`0xF001`) from `MSODRAWINGGROUP` to extract
/// embedded image bytes (PNG, JPEG, DIB, EMF, WMF) in 1-based blip order.
fn extract_escher_blips(data: &[u8]) -> Vec<Vec<u8>> {
    let mut blips = Vec::new();
    walk_escher_for_blips(data, &mut blips, 0);
    blips
}

fn walk_escher_for_blips(data: &[u8], out: &mut Vec<Vec<u8>>, depth: usize) {
    if depth > 12 {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let ver_inst = read_u16_le(data, pos);
        let ver = ver_inst & 0x000F;
        let inst = ver_inst >> 4;
        let rec_type = read_u16_le(data, pos + 2);
        let rec_len = read_u32_le(data, pos + 4) as usize;
        let body_start = pos + 8;
        let Some(body_end) = body_start.checked_add(rec_len) else {
            break;
        };
        if body_end > data.len() {
            break;
        }
        let body = &data[body_start..body_end];
        pos = body_end;

        if rec_type == 0xF007 {
            // OfficeArtFBSE (36-byte fixed header + optional name + embedded Blip record)
            if body.len() > 36 {
                let name_len = usize::from(body[33]) * 2;
                let blip_off = 36usize.saturating_add(name_len);
                if blip_off < body.len() {
                    walk_escher_for_blips(&body[blip_off..], out, depth + 1);
                }
            }
        } else if (0xF01A..=0xF029).contains(&rec_type) {
            // Direct Blip atom (0xF01D JPEG, 0xF01E PNG, 0xF01F DIB, 0xF01A EMF, 0xF01B WMF)
            let extra_uid = matches!(inst, 0x46B | 0x6E1 | 0x6E3 | 0x7A9 | 0x3D5 | 0x217);
            let skip = if matches!(rec_type, 0xF01A..=0xF01C) {
                if extra_uid { 66 } else { 50 }
            } else if extra_uid {
                33
            } else {
                17
            };
            if body.len() > skip {
                out.push(body[skip..].to_vec());
            }
        } else if ver == 0x0F {
            // Container record (`DggContainer` 0xF000, `BStoreContainer` 0xF001, etc.)
            walk_escher_for_blips(body, out, depth + 1);
        }
    }
}

/// Walk worksheet `MSODRAWING` Escher records to extract positioned picture anchors (`0xF004`).
fn parse_xls_escher_pictures(data: &[u8], media_count: usize, out: &mut Vec<DrawingObject>) {
    walk_xls_escher_shapes(data, media_count, out, 0);
}

fn walk_xls_escher_shapes(
    data: &[u8],
    media_count: usize,
    out: &mut Vec<DrawingObject>,
    depth: usize,
) {
    if depth > 12 {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let ver_inst = read_u16_le(data, pos);
        let ver = ver_inst & 0x000F;
        let rec_type = read_u16_le(data, pos + 2);
        let rec_len = read_u32_le(data, pos + 4) as usize;
        let body_start = pos + 8;
        let Some(body_end) = body_start.checked_add(rec_len) else {
            break;
        };
        if body_end > data.len() {
            break;
        }
        let body = &data[body_start..body_end];
        pos = body_end;

        if rec_type == 0xF004 {
            // SpContainer: look for OPT (0xF00B) pib (prop 0x0104) + ClientAnchor (0xF010)
            let mut pib: Option<usize> = None;
            let mut anchor: Option<DrawingAnchor> = None;
            let mut sp_pos = 0usize;
            while sp_pos + 8 <= body.len() {
                let s_vi = read_u16_le(body, sp_pos);
                let s_inst = s_vi >> 4;
                let s_type = read_u16_le(body, sp_pos + 2);
                let s_len = read_u32_le(body, sp_pos + 4) as usize;
                let s_start = sp_pos + 8;
                let Some(s_end) = s_start.checked_add(s_len) else {
                    break;
                };
                if s_end > body.len() {
                    break;
                }
                let s_body = &body[s_start..s_end];
                sp_pos = s_end;

                if s_type == 0xF00B {
                    let count = usize::from(s_inst);
                    for p in 0..count {
                        let off = p * 6;
                        if off + 6 > s_body.len() {
                            break;
                        }
                        let pid = read_u16_le(s_body, off) & 0x3FFF;
                        if pid == 0x0104 {
                            let val = read_u32_le(s_body, off + 2) as usize;
                            if val >= 1 && val <= media_count {
                                pib = Some(val);
                            }
                        }
                    }
                } else if s_type == 0xF010 && s_body.len() >= 18 {
                    // BIFF8 ClientAnchor (18B): flag(2), col1(2), dx1(2), row1(2), dy1(2), col2(2), dx2(2), row2(2), dy2(2)
                    let col1 = u32::from(read_u16_le(s_body, 2));
                    let dx1 = i64::from(read_u16_le(s_body, 4));
                    let row1 = u32::from(read_u16_le(s_body, 6));
                    let dy1 = i64::from(read_u16_le(s_body, 8));
                    let col2 = u32::from(read_u16_le(s_body, 10));
                    let dx2 = i64::from(read_u16_le(s_body, 12));
                    let row2 = u32::from(read_u16_le(s_body, 14));
                    let dy2 = i64::from(read_u16_le(s_body, 16));
                    // dx is 1/1024 of col width (~64pt * 12700 EMU), dy is 1/256 of row height (~15pt * 12700 EMU)
                    anchor = Some(DrawingAnchor::TwoCell {
                        from_col: col1,
                        from_col_off_emu: dx1 * 794,
                        from_row: row1,
                        from_row_off_emu: dy1 * 744,
                        to_col: col2,
                        to_col_off_emu: dx2 * 794,
                        to_row: row2,
                        to_row_off_emu: dy2 * 744,
                    });
                }
            }
            if let (Some(blip_idx), Some(anc)) = (pib, anchor) {
                out.push(DrawingObject {
                    anchor: anc,
                    kind: DrawingObjectKind::Picture {
                        media_key: format!("xls_blip_{blip_idx}"),
                        name: format!("Picture {blip_idx}"),
                    },
                });
            }
        } else if ver == 0x0F {
            walk_xls_escher_shapes(body, media_count, out, depth + 1);
        }
    }
}

/// Decode a 32-bit BIFF8 `RK` number (IEEE-754 30-bit float or 30-bit signed integer + `/100`).
pub(crate) fn decode_rk(rk: u32) -> f64 {
    let div100 = (rk & 0x01) != 0;
    let is_int = (rk & 0x02) != 0;
    let mut val = if is_int {
        f64::from((rk as i32) >> 2)
    } else {
        let bits = u64::from(rk & 0xFFFF_FFFC) << 32;
        f64::from_bits(bits)
    };
    if div100 {
        val /= 100.0;
    }
    val
}

fn biff8_error_string(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2A => "#N/A",
        _ => "#VALUE!",
    }
}

fn parse_boundsheet(payload: &[u8]) -> Option<BoundSheetInfo> {
    if payload.len() < 8 {
        return None;
    }
    let offset = read_u32_le(payload, 0) as usize;
    let state = match payload[4] & 0x03 {
        1 => SheetState::Hidden,
        2 => SheetState::VeryHidden,
        _ => SheetState::Visible,
    };
    let sheet_type = payload[5];
    let (name, _) = parse_short_xl_unicode_string(&payload[6..])?;
    Some(BoundSheetInfo {
        name,
        offset,
        state,
        sheet_type,
    })
}

fn parse_font(payload: &[u8]) -> Option<FontDef> {
    if payload.len() < 16 {
        return None;
    }
    let dy_height = read_u16_le(payload, 0);
    let grbit = read_u16_le(payload, 2);
    let icv = read_u16_le(payload, 4);
    let bls = read_u16_le(payload, 6);
    let uls = payload[10];
    let (name, _) = parse_short_xl_unicode_string(&payload[14..])?;

    Some(FontDef {
        name,
        size_pt: f64::from(dy_height) / 20.0,
        bold: bls >= 700,
        italic: (grbit & 0x0002) != 0,
        underline: uls != 0,
        strike: (grbit & 0x0008) != 0,
        color: Some(ColorSpec {
            indexed: Some(u32::from(icv)),
            ..ColorSpec::default()
        }),
        scheme: None,
        vert_align: None,
    })
}

fn default_biff8_ega_colors() -> Vec<Rgba> {
    vec![
        Rgba::rgb(0x00, 0x00, 0x00), // 0: black
        Rgba::rgb(0xFF, 0xFF, 0xFF), // 1: white
        Rgba::rgb(0xFF, 0x00, 0x00), // 2: red
        Rgba::rgb(0x00, 0xFF, 0x00), // 3: green
        Rgba::rgb(0x00, 0x00, 0xFF), // 4: blue
        Rgba::rgb(0xFF, 0xFF, 0x00), // 5: yellow
        Rgba::rgb(0xFF, 0x00, 0xFF), // 6: magenta
        Rgba::rgb(0x00, 0xFF, 0xFF), // 7: cyan
    ]
}

fn biff8_border_style(code: u32) -> BorderStyleKind {
    match code {
        1 => BorderStyleKind::Thin,
        2 => BorderStyleKind::Medium,
        3 => BorderStyleKind::Dashed,
        4 => BorderStyleKind::Dotted,
        5 => BorderStyleKind::Thick,
        6 => BorderStyleKind::Double,
        7 => BorderStyleKind::Hair,
        8 => BorderStyleKind::MediumDashed,
        9 => BorderStyleKind::DashDot,
        10 => BorderStyleKind::MediumDashDot,
        11 => BorderStyleKind::DashDotDot,
        12 => BorderStyleKind::MediumDashDotDot,
        13 => BorderStyleKind::SlantDashDot,
        _ => BorderStyleKind::None,
    }
}

fn biff8_indexed_color(icv: u32) -> Option<ColorSpec> {
    // 64 = System Foreground (automatic black), 65 = System Background (automatic white)
    if icv == 64 || icv == 65 || icv == 0x7F {
        None
    } else {
        Some(ColorSpec {
            indexed: Some(icv),
            ..ColorSpec::default()
        })
    }
}

fn biff8_fill_pattern(fls: u32) -> Option<&'static str> {
    match fls {
        0 => None,
        1 => Some("solid"),
        2 => Some("mediumGray"),
        3 => Some("darkGray"),
        4 => Some("lightGray"),
        5 => Some("darkHorizontal"),
        6 => Some("darkVertical"),
        7 => Some("darkDown"),
        8 => Some("darkUp"),
        9 => Some("darkGrid"),
        10 => Some("darkTrellis"),
        11 => Some("lightHorizontal"),
        12 => Some("lightVertical"),
        13 => Some("lightDown"),
        14 => Some("lightUp"),
        15 => Some("lightGrid"),
        16 => Some("lightTrellis"),
        17 => Some("gray125"),
        18 => Some("gray0625"),
        _ => None,
    }
}

fn parse_xf(payload: &[u8]) -> Option<(CellXf, Option<BorderDef>, Option<FillDef>)> {
    if payload.len() < 10 {
        return None;
    }
    let font_id = u32::from(read_u16_le(payload, 0));
    let num_fmt_id = u32::from(read_u16_le(payload, 2));
    let align_byte = payload[6];
    let rot_byte = payload[7];
    let indent_byte = payload[8];

    let horizontal = match align_byte & 0x07 {
        1 => HorizontalAlign::Left,
        2 => HorizontalAlign::Center,
        3 => HorizontalAlign::Right,
        4 => HorizontalAlign::Fill,
        5 => HorizontalAlign::Justify,
        6 => HorizontalAlign::CenterContinuous,
        7 => HorizontalAlign::Distributed,
        _ => HorizontalAlign::General,
    };
    let wrap_text = (align_byte & 0x08) != 0;
    let vertical = match (align_byte >> 4) & 0x07 {
        0 => VerticalAlign::Top,
        1 => VerticalAlign::Center,
        3 => VerticalAlign::Justify,
        4 => VerticalAlign::Distributed,
        _ => VerticalAlign::Bottom,
    };
    let text_rotation = i16::from(rot_byte);
    let indent = u32::from(indent_byte & 0x0F);
    let shrink_to_fit = (indent_byte & 0x10) != 0;

    let mut border_opt = None;
    let mut fill_opt = None;
    if payload.len() >= 20 {
        let b_word0 = read_u32_le(payload, 10);
        let b_word1 = read_u32_le(payload, 14);
        let f_word = read_u16_le(payload, 18);

        let left_style = biff8_border_style(b_word0 & 0x0F);
        let right_style = biff8_border_style((b_word0 >> 4) & 0x0F);
        let top_style = biff8_border_style((b_word0 >> 8) & 0x0F);
        let bottom_style = biff8_border_style((b_word0 >> 12) & 0x0F);
        let left_icv = (b_word0 >> 16) & 0x7F;
        let right_icv = (b_word0 >> 23) & 0x7F;
        let diag_down = ((b_word0 >> 30) & 0x01) != 0;
        let diag_up = ((b_word0 >> 31) & 0x01) != 0;

        let top_icv = b_word1 & 0x7F;
        let bottom_icv = (b_word1 >> 7) & 0x7F;
        let diag_icv = (b_word1 >> 14) & 0x7F;
        let diag_style = biff8_border_style((b_word1 >> 21) & 0x0F);

        if left_style != BorderStyleKind::None
            || right_style != BorderStyleKind::None
            || top_style != BorderStyleKind::None
            || bottom_style != BorderStyleKind::None
            || ((diag_down || diag_up) && diag_style != BorderStyleKind::None)
        {
            border_opt = Some(BorderDef {
                left: BorderSide {
                    style: left_style,
                    color: biff8_indexed_color(left_icv),
                },
                right: BorderSide {
                    style: right_style,
                    color: biff8_indexed_color(right_icv),
                },
                top: BorderSide {
                    style: top_style,
                    color: biff8_indexed_color(top_icv),
                },
                bottom: BorderSide {
                    style: bottom_style,
                    color: biff8_indexed_color(bottom_icv),
                },
                diagonal: BorderSide {
                    style: diag_style,
                    color: biff8_indexed_color(diag_icv),
                },
                diagonal_up: diag_up,
                diagonal_down: diag_down,
            });
        }

        let fls = (b_word1 >> 26) & 0x3F;
        if let Some(pat) = biff8_fill_pattern(fls) {
            let fg_icv = u32::from(f_word & 0x7F);
            let bg_icv = u32::from((f_word >> 7) & 0x7F);
            fill_opt = Some(FillDef::Pattern {
                pattern_type: pat.to_string(),
                fg: biff8_indexed_color(fg_icv),
                bg: biff8_indexed_color(bg_icv),
            });
        }
    }

    Some((
        CellXf {
            num_fmt_id,
            font_id,
            fill_id: 0,
            border_id: 0,
            xf_id: None,
            alignment: Some(AlignmentDef {
                horizontal,
                vertical,
                wrap_text,
                shrink_to_fit,
                indent,
                text_rotation,
            }),
            apply_number_format: Some(true),
            apply_font: Some(true),
            apply_fill: None,
            apply_border: None,
            apply_alignment: Some(true),
        },
        border_opt,
        fill_opt,
    ))
}

/// Multi-segment reader for `SST` (`0x00FC`) + chained `CONTINUE` (`0x003C`) records.
struct SstReader<'a> {
    segments: &'a [&'a [u8]],
    seg_idx: usize,
    offset: usize,
}

impl<'a> SstReader<'a> {
    fn new(segments: &'a [&'a [u8]]) -> Self {
        Self {
            segments,
            seg_idx: 0,
            offset: 0,
        }
    }

    fn current_rem(&self) -> usize {
        self.segments
            .get(self.seg_idx)
            .map_or(0, |s| s.len().saturating_sub(self.offset))
    }

    fn advance_if_exhausted(&mut self) -> bool {
        while self.seg_idx < self.segments.len() && self.offset >= self.segments[self.seg_idx].len()
        {
            self.seg_idx += 1;
            self.offset = 0;
        }
        self.seg_idx < self.segments.len()
    }

    fn read_u8(&mut self) -> Option<u8> {
        if !self.advance_if_exhausted() {
            return None;
        }
        let b = self.segments[self.seg_idx][self.offset];
        self.offset += 1;
        Some(b)
    }

    fn read_u16(&mut self) -> Option<u16> {
        let lo = self.read_u8()?;
        let hi = self.read_u8()?;
        Some(u16::from_le_bytes([lo, hi]))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let b0 = self.read_u8()?;
        let b1 = self.read_u8()?;
        let b2 = self.read_u8()?;
        let b3 = self.read_u8()?;
        Some(u32::from_le_bytes([b0, b1, b2, b3]))
    }

    fn skip_raw_bytes(&mut self, mut count: usize) -> Option<()> {
        while count > 0 {
            if !self.advance_if_exhausted() {
                return None;
            }
            let avail = self.current_rem();
            let take = avail.min(count);
            self.offset += take;
            count -= take;
        }
        Some(())
    }

    /// Read `cch` characters of an SST string, honoring the BIFF8 rule that when a string's
    /// character data spans a `CONTINUE` record boundary, byte 0 of the new `CONTINUE` record
    /// is an option flags byte whose bit 0 specifies compressed vs UTF-16LE for that chunk.
    fn read_sst_chars(
        &mut self,
        mut remaining_chars: usize,
        mut high_byte: bool,
    ) -> Option<String> {
        let mut utf16_units: Vec<u16> = Vec::with_capacity(remaining_chars);

        while remaining_chars > 0 {
            if self.current_rem() == 0 {
                // Crossing into a CONTINUE record mid-string: byte 0 is the continuation grbit!
                self.seg_idx += 1;
                self.offset = 0;
                if self.seg_idx >= self.segments.len() || self.segments[self.seg_idx].is_empty() {
                    return None;
                }
                let cont_flags = self.segments[self.seg_idx][0];
                self.offset = 1;
                high_byte = (cont_flags & 0x01) != 0;
            }

            let seg = self.segments[self.seg_idx];
            let avail = seg.len().saturating_sub(self.offset);
            if high_byte {
                let chars_here = (avail / 2).min(remaining_chars);
                if chars_here == 0 {
                    // Edge case: odd trailing byte; step into next segment
                    self.offset = seg.len();
                    continue;
                }
                for _ in 0..chars_here {
                    let u = u16::from_le_bytes([seg[self.offset], seg[self.offset + 1]]);
                    utf16_units.push(u);
                    self.offset += 2;
                }
                remaining_chars -= chars_here;
            } else {
                let chars_here = avail.min(remaining_chars);
                for &b in &seg[self.offset..self.offset + chars_here] {
                    utf16_units.push(u16::from(b));
                }
                self.offset += chars_here;
                remaining_chars -= chars_here;
            }
        }

        Some(String::from_utf16_lossy(&utf16_units))
    }
}

fn parse_sst(
    segments: &[&[u8]],
    shared_strings: &mut Vec<SharedStringItem>,
) -> Result<(), LegacyError> {
    let mut rdr = SstReader::new(segments);
    let _cst_total = rdr
        .read_u32()
        .ok_or_else(|| LegacyError::Corrupted("truncated SST header".into()))?;
    let cst_unique = rdr
        .read_u32()
        .ok_or_else(|| LegacyError::Corrupted("truncated SST unique count".into()))?
        as usize;

    shared_strings.reserve(cst_unique.min(65_536));
    for _ in 0..cst_unique {
        let Some(cch) = rdr.read_u16() else {
            break;
        };
        let Some(flags) = rdr.read_u8() else {
            break;
        };
        let high_byte = (flags & 0x01) != 0;
        let has_ext = (flags & 0x04) != 0;
        let has_rich = (flags & 0x08) != 0;

        let c_run = if has_rich {
            match rdr.read_u16() {
                Some(v) => v as usize,
                None => break,
            }
        } else {
            0
        };
        let cb_ext = if has_ext {
            match rdr.read_u32() {
                Some(v) => v as usize,
                None => break,
            }
        } else {
            0
        };

        let Some(plain) = rdr.read_sst_chars(cch as usize, high_byte) else {
            break;
        };
        if c_run > 0 && rdr.skip_raw_bytes(c_run.saturating_mul(4)).is_none() {
            shared_strings.push(SharedStringItem { plain, rich: None });
            break;
        }
        if cb_ext > 0 && rdr.skip_raw_bytes(cb_ext).is_none() {
            shared_strings.push(SharedStringItem { plain, rich: None });
            break;
        }
        shared_strings.push(SharedStringItem { plain, rich: None });
    }
    Ok(())
}

/// Parse BIFF8 `ShortXLUnicodeString` (`cch: u8`, `grbit: u8`, chars).
fn parse_short_xl_unicode_string(buf: &[u8]) -> Option<(String, usize)> {
    if buf.len() < 2 {
        return None;
    }
    let cch = buf[0] as usize;
    let flags = buf[1];
    let high_byte = (flags & 0x01) != 0;
    decode_biff8_chars(&buf[2..], cch, high_byte).map(|(s, consumed)| (s, 2 + consumed))
}

/// Parse BIFF8 `XLUnicodeString` (`cch: u16`, `grbit: u8`, optional rich/ext headers, chars).
fn parse_xl_unicode_string(buf: &[u8]) -> Option<(String, usize)> {
    if buf.len() < 3 {
        return None;
    }
    let cch = read_u16_le(buf, 0) as usize;
    let flags = buf[2];
    let high_byte = (flags & 0x01) != 0;
    let has_ext = (flags & 0x04) != 0;
    let has_rich = (flags & 0x08) != 0;

    let mut off = 3usize;
    let c_run = if has_rich {
        if off + 2 > buf.len() {
            return None;
        }
        let v = read_u16_le(buf, off) as usize;
        off += 2;
        v
    } else {
        0
    };
    let cb_ext = if has_ext {
        if off + 4 > buf.len() {
            return None;
        }
        let v = read_u32_le(buf, off) as usize;
        off += 4;
        v
    } else {
        0
    };

    let (text, consumed) = decode_biff8_chars(&buf[off..], cch, high_byte)?;
    let total = off + consumed + c_run.saturating_mul(4) + cb_ext;
    Some((text, total.min(buf.len())))
}

fn decode_biff8_chars(buf: &[u8], cch: usize, high_byte: bool) -> Option<(String, usize)> {
    if high_byte {
        let byte_len = cch.checked_mul(2)?;
        if byte_len > buf.len() {
            return None;
        }
        let units: Vec<u16> = buf[..byte_len]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some((String::from_utf16_lossy(&units), byte_len))
    } else {
        if cch > buf.len() {
            return None;
        }
        let s: String = buf[..cch].iter().map(|&b| char::from(b)).collect();
        Some((s, cch))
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

    fn push_rec(out: &mut Vec<u8>, rec_id: u16, payload: &[u8]) {
        out.extend_from_slice(&rec_id.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        out.extend_from_slice(payload);
    }

    pub(crate) fn build_synthetic_xls() -> Vec<u8> {
        let mut globals = Vec::new();
        // BOF (Workbook Globals)
        push_rec(&mut globals, REC_BOF, &[0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0]);
        // DATEMODE = 1904
        push_rec(&mut globals, REC_DATEMODE, &1u16.to_le_bytes());
        // FORMAT 164 = "0.00"
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&164u16.to_le_bytes());
        fmt.extend_from_slice(&4u16.to_le_bytes());
        fmt.push(0x00);
        fmt.extend_from_slice(b"0.00");
        push_rec(&mut globals, REC_FORMAT, &fmt);
        // FONT (Arial 12pt bold)
        let mut font = vec![0u8; 14];
        font[0..2].copy_from_slice(&240u16.to_le_bytes()); // 12pt
        font[6..8].copy_from_slice(&700u16.to_le_bytes()); // bold
        font.push(5); // len
        font.push(0); // compressed
        font.extend_from_slice(b"Arial");
        push_rec(&mut globals, REC_FONT, &font);
        // XF
        let mut xf = vec![0u8; 20];
        xf[0..2].copy_from_slice(&0u16.to_le_bytes());
        xf[2..4].copy_from_slice(&164u16.to_le_bytes());
        push_rec(&mut globals, REC_XF, &xf);

        // SST split across CONTINUE:
        // String 0: "Hello" + CONTINUE("世界") (compressed -> UTF-16LE mid-string!)
        // String 1: "Item" (rich with 1 run)
        let mut sst = Vec::new();
        sst.extend_from_slice(&2u32.to_le_bytes()); // total
        sst.extend_from_slice(&2u32.to_le_bytes()); // unique
        // String 0 header: cch = 7 ("Hello世界"), flags = 0x00 (compressed initially)
        sst.extend_from_slice(&7u16.to_le_bytes());
        sst.push(0x00);
        sst.extend_from_slice(b"Hello");
        push_rec(&mut globals, REC_SST, &sst);

        let mut cont = Vec::new();
        cont.push(0x01); // continuation switches to UTF-16LE for remaining 2 chars!
        for u in "世界".encode_utf16() {
            cont.extend_from_slice(&u.to_le_bytes());
        }
        // String 1 inside CONTINUE: cch = 4, flags = 0x08 (rich, compressed), cRun = 1
        cont.extend_from_slice(&4u16.to_le_bytes());
        cont.push(0x08);
        cont.extend_from_slice(&1u16.to_le_bytes());
        cont.extend_from_slice(b"Item");
        cont.extend_from_slice(&[0, 0, 0, 0]); // 1 rich run (4 bytes)
        push_rec(&mut globals, REC_CONTINUE, &cont);

        // Placeholder BOUNDSHEET (we patch lbPlyPos once globals size is known)
        let bs_record_pos = globals.len();
        let mut bs = Vec::new();
        bs.extend_from_slice(&0u32.to_le_bytes()); // offset patched below
        bs.push(0); // visible
        bs.push(0); // worksheet
        bs.push(6); // len("Sales1")
        bs.push(0); // compressed
        bs.extend_from_slice(b"Sales1");
        push_rec(&mut globals, REC_BOUNDSHEET, &bs);
        push_rec(&mut globals, REC_EOF, &[]);

        let sheet_offset = globals.len() as u32;
        globals[bs_record_pos + 4..bs_record_pos + 8].copy_from_slice(&sheet_offset.to_le_bytes());

        // Worksheet substream
        let mut sheet = Vec::new();
        push_rec(&mut sheet, REC_BOF, &[0x00, 0x06, 0x10, 0x00, 0, 0, 0, 0]);

        // COLINFO col 0..=2, width = 12.0 (12 * 256 = 3072)
        let mut ci = Vec::new();
        ci.extend_from_slice(&0u16.to_le_bytes());
        ci.extend_from_slice(&2u16.to_le_bytes());
        ci.extend_from_slice(&3072u16.to_le_bytes());
        ci.extend_from_slice(&0u16.to_le_bytes());
        ci.extend_from_slice(&0u16.to_le_bytes());
        push_rec(&mut sheet, REC_COLINFO, &ci);

        // ROW 0, height = 24pt (480 twips)
        let mut row0 = vec![0u8; 16];
        row0[0..2].copy_from_slice(&0u16.to_le_bytes());
        row0[6..8].copy_from_slice(&480u16.to_le_bytes());
        row0[12..14].copy_from_slice(&0x0040u16.to_le_bytes());
        push_rec(&mut sheet, REC_ROW, &row0);

        // A1: LABELSST (sst index 0 -> "Hello世界")
        let mut lsst = Vec::new();
        lsst.extend_from_slice(&0u16.to_le_bytes());
        lsst.extend_from_slice(&0u16.to_le_bytes());
        lsst.extend_from_slice(&0u16.to_le_bytes());
        lsst.extend_from_slice(&0u32.to_le_bytes());
        push_rec(&mut sheet, REC_LABELSST, &lsst);

        // B1: NUMBER 12.75
        let mut num = Vec::new();
        num.extend_from_slice(&0u16.to_le_bytes());
        num.extend_from_slice(&1u16.to_le_bytes());
        num.extend_from_slice(&0u16.to_le_bytes());
        num.extend_from_slice(&12.75f64.to_le_bytes());
        push_rec(&mut sheet, REC_NUMBER, &num);

        // C1: RK integer 12345 / 100 = 123.45 -> (12345 << 2) | 0x03
        let rk_int_div100 = ((12345i32 << 2) as u32) | 0x03;
        let mut rk = Vec::new();
        rk.extend_from_slice(&0u16.to_le_bytes());
        rk.extend_from_slice(&2u16.to_le_bytes());
        rk.extend_from_slice(&0u16.to_le_bytes());
        rk.extend_from_slice(&rk_int_div100.to_le_bytes());
        push_rec(&mut sheet, REC_RK, &rk);

        // Row 1, Cols 0..=1: MULRK (float RK 2.5, negative int RK -7)
        let f25_bits = (2.5f64.to_bits() >> 32) as u32 & 0xFFFF_FFFC;
        let neg7_rk = ((-7i32 << 2) as u32) | 0x02;
        let mut mulrk = Vec::new();
        mulrk.extend_from_slice(&1u16.to_le_bytes()); // row 1
        mulrk.extend_from_slice(&0u16.to_le_bytes()); // colFirst 0
        mulrk.extend_from_slice(&0u16.to_le_bytes());
        mulrk.extend_from_slice(&f25_bits.to_le_bytes());
        mulrk.extend_from_slice(&0u16.to_le_bytes());
        mulrk.extend_from_slice(&neg7_rk.to_le_bytes());
        mulrk.extend_from_slice(&1u16.to_le_bytes()); // colLast 1
        push_rec(&mut sheet, REC_MULRK, &mulrk);

        // C2 (row 1, col 2): FORMULA with cached string -> followed by STRING "Computed"
        let mut fml = vec![0u8; 20];
        fml[0..2].copy_from_slice(&1u16.to_le_bytes());
        fml[2..4].copy_from_slice(&2u16.to_le_bytes());
        fml[6] = 0x00; // string result
        fml[12] = 0xFF;
        fml[13] = 0xFF;
        push_rec(&mut sheet, REC_FORMULA, &fml);

        let mut fstr = Vec::new();
        fstr.extend_from_slice(&8u16.to_le_bytes());
        fstr.push(0x00);
        fstr.extend_from_slice(b"Computed");
        push_rec(&mut sheet, REC_STRING, &fstr);

        // A3 (row 2, col 0): FORMULA with cached float 99.5
        let mut fml_num = vec![0u8; 20];
        fml_num[0..2].copy_from_slice(&2u16.to_le_bytes());
        fml_num[2..4].copy_from_slice(&0u16.to_le_bytes());
        fml_num[6..14].copy_from_slice(&99.5f64.to_le_bytes());
        push_rec(&mut sheet, REC_FORMULA, &fml_num);

        // B3 (row 2, col 1): BOOLERR (#DIV/0!)
        push_rec(&mut sheet, REC_BOOLERR, &[2, 0, 1, 0, 0, 0, 0x07, 1]);

        // C3 (row 2, col 2): BOOLERR (TRUE)
        push_rec(&mut sheet, REC_BOOLERR, &[2, 0, 2, 0, 0, 0, 1, 0]);

        // D3 (row 2, col 3): LABEL ("Direct")
        let mut lbl = Vec::new();
        lbl.extend_from_slice(&2u16.to_le_bytes());
        lbl.extend_from_slice(&3u16.to_le_bytes());
        lbl.extend_from_slice(&0u16.to_le_bytes());
        lbl.extend_from_slice(&6u16.to_le_bytes());
        lbl.push(0x00);
        lbl.extend_from_slice(b"Direct");
        push_rec(&mut sheet, REC_LABEL, &lbl);

        // MERGECELLS: A1:C1
        let mut mc = Vec::new();
        mc.extend_from_slice(&1u16.to_le_bytes());
        mc.extend_from_slice(&0u16.to_le_bytes());
        mc.extend_from_slice(&0u16.to_le_bytes());
        mc.extend_from_slice(&0u16.to_le_bytes());
        mc.extend_from_slice(&2u16.to_le_bytes());
        push_rec(&mut sheet, REC_MERGECELLS, &mc);

        push_rec(&mut sheet, REC_EOF, &[]);

        let mut wb_stream = globals;
        wb_stream.extend_from_slice(&sheet);
        build_cfbf_v3(&[("Workbook", &wb_stream)])
    }

    #[test]
    fn parses_synthetic_biff8_xls_workbook() {
        let bytes = build_synthetic_xls();
        let wb = parse_xls_bytes(&bytes).unwrap();

        assert!(wb.date1904);
        assert_eq!(wb.shared_strings.len(), 2);
        assert_eq!(wb.shared_strings[0].plain, "Hello世界");
        assert_eq!(wb.shared_strings[1].plain, "Item");
        assert_eq!(
            wb.styles.num_fmts.get(&164).map(String::as_str),
            Some("0.00")
        );
        assert_eq!(wb.styles.fonts[0].name, "Arial");
        assert!(wb.styles.fonts[0].bold);

        assert_eq!(wb.sheets.len(), 1);
        let ws = &wb.sheets[0];
        assert_eq!(ws.name, "Sales1");
        assert_eq!(ws.cols.len(), 1);
        assert!((ws.cols[0].width.unwrap() - 12.0).abs() < 1e-6);
        assert!((ws.row_meta.get(&0).unwrap().height_pt.unwrap() - 24.0).abs() < 1e-6);

        assert_eq!(
            ws.cells.get_val_fast(0, 0).unwrap().effective_value(),
            &CellRawValue::SharedString(0)
        );
        assert_eq!(
            ws.cells.get_val_fast(0, 1).unwrap().effective_value(),
            &CellRawValue::Number(12.75)
        );
        assert_eq!(
            ws.cells.get_val_fast(0, 2).unwrap().effective_value(),
            &CellRawValue::Number(123.45)
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 0).unwrap().effective_value(),
            &CellRawValue::Number(2.5)
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 1).unwrap().effective_value(),
            &CellRawValue::Number(-7.0)
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 2).unwrap().effective_value(),
            &CellRawValue::InlineString("Computed".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(2, 0).unwrap().effective_value(),
            &CellRawValue::Number(99.5)
        );
        assert_eq!(
            ws.cells.get_val_fast(2, 1).unwrap().effective_value(),
            &CellRawValue::Error("#DIV/0!".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(2, 2).unwrap().effective_value(),
            &CellRawValue::Bool(true)
        );
        assert_eq!(
            ws.cells.get_val_fast(2, 3).unwrap().effective_value(),
            &CellRawValue::InlineString("Direct".into())
        );
        assert_eq!(
            ws.merge_cells,
            vec![CellRange::new(CellCoord::new(0, 0), CellCoord::new(0, 2))]
        );
    }

    #[test]
    fn parses_biff8_headers_panes_blanks_breaks_and_escher_images() {
        let mut globals = Vec::new();
        push_rec(&mut globals, REC_BOF, &[0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0]);
        // Two XFs so ixfe=1 is styled
        push_rec(&mut globals, REC_XF, &[0u8; 20]);
        push_rec(&mut globals, REC_XF, &[0u8; 20]);

        // MSODRAWINGGROUP: DggContainer (0xF000) -> BStoreContainer (0xF001) -> FBSE (0xF007) -> PNG Blip (0xF01E)
        let png_bytes = b"\x89PNG\r\n\x1a\nIEND\xAE\x42\x60\x82";
        let mut blip_body = vec![0u8; 17]; // 16B UID + 1B marker
        blip_body.extend_from_slice(png_bytes);
        let mut blip = Vec::new();
        blip.extend_from_slice(&(0x6E0u16 << 4).to_le_bytes()); // inst=0x6E0, ver=0
        blip.extend_from_slice(&0xF01Eu16.to_le_bytes());
        blip.extend_from_slice(&(blip_body.len() as u32).to_le_bytes());
        blip.extend_from_slice(&blip_body);

        let mut fbse_body = vec![0u8; 36];
        fbse_body.extend_from_slice(&blip);
        let mut fbse = Vec::new();
        fbse.extend_from_slice(&0x0062u16.to_le_bytes());
        fbse.extend_from_slice(&0xF007u16.to_le_bytes());
        fbse.extend_from_slice(&(fbse_body.len() as u32).to_le_bytes());
        fbse.extend_from_slice(&fbse_body);

        let mut bstore = Vec::new();
        bstore.extend_from_slice(&0x001Fu16.to_le_bytes()); // ver=0xF container
        bstore.extend_from_slice(&0xF001u16.to_le_bytes());
        bstore.extend_from_slice(&(fbse.len() as u32).to_le_bytes());
        bstore.extend_from_slice(&fbse);

        let mut dgg = Vec::new();
        dgg.extend_from_slice(&0x000Fu16.to_le_bytes());
        dgg.extend_from_slice(&0xF000u16.to_le_bytes());
        dgg.extend_from_slice(&(bstore.len() as u32).to_le_bytes());
        dgg.extend_from_slice(&bstore);
        push_rec(&mut globals, REC_MSODRAWINGGROUP, &dgg);

        let bs_pos = globals.len();
        let mut bs = Vec::new();
        bs.extend_from_slice(&0u32.to_le_bytes());
        bs.push(0);
        bs.push(0);
        bs.push(6);
        bs.push(0);
        bs.extend_from_slice(b"Report");
        push_rec(&mut globals, REC_BOUNDSHEET, &bs);
        push_rec(&mut globals, REC_EOF, &[]);

        let sheet_off = globals.len() as u32;
        globals[bs_pos + 4..bs_pos + 8].copy_from_slice(&sheet_off.to_le_bytes());

        let mut sheet = Vec::new();
        push_rec(&mut sheet, REC_BOF, &[0x00, 0x06, 0x10, 0x00, 0, 0, 0, 0]);
        // HEADER: "&CConfidential &P/&N"
        let mut hdr = Vec::new();
        let hdr_txt = b"&CConfidential &P/&N";
        hdr.extend_from_slice(&(hdr_txt.len() as u16).to_le_bytes());
        hdr.push(0);
        hdr.extend_from_slice(hdr_txt);
        push_rec(&mut sheet, REC_HEADER, &hdr);
        // FOOTER: "&RPage &P"
        let mut ftr = Vec::new();
        let ftr_txt = b"&RPage &P";
        ftr.extend_from_slice(&(ftr_txt.len() as u16).to_le_bytes());
        ftr.push(0);
        ftr.extend_from_slice(ftr_txt);
        push_rec(&mut sheet, REC_FOOTER, &ftr);

        push_rec(&mut sheet, REC_PRINTGRIDLINES, &1u16.to_le_bytes());
        push_rec(&mut sheet, REC_HCENTER, &1u16.to_le_bytes());
        push_rec(&mut sheet, REC_WSBOOL, &0x0100u16.to_le_bytes());
        // WINDOW2: showGrid=0, showHeaders=1, frozen=1 (0x0004 | 0x0008 = 0x000C)
        push_rec(&mut sheet, REC_WINDOW2, &0x000Cu16.to_le_bytes());
        // PANE: x=1, y=2, rwTop=2, colLeft=1, active=0
        let mut pane = Vec::new();
        pane.extend_from_slice(&1u16.to_le_bytes());
        pane.extend_from_slice(&2u16.to_le_bytes());
        pane.extend_from_slice(&2u16.to_le_bytes());
        pane.extend_from_slice(&1u16.to_le_bytes());
        pane.extend_from_slice(&0u16.to_le_bytes());
        push_rec(&mut sheet, REC_PANE, &pane);

        // HORIZONTALPAGEBREAKS: 1 break at row 20
        let mut hbrk = Vec::new();
        hbrk.extend_from_slice(&1u16.to_le_bytes());
        hbrk.extend_from_slice(&20u16.to_le_bytes());
        hbrk.extend_from_slice(&0u16.to_le_bytes());
        hbrk.extend_from_slice(&10u16.to_le_bytes());
        push_rec(&mut sheet, REC_HORIZONTALPAGEBREAKS, &hbrk);

        // MULBLANK row 0, cols 0..=2 with ixfe=1
        let mut mb = Vec::new();
        mb.extend_from_slice(&0u16.to_le_bytes());
        mb.extend_from_slice(&0u16.to_le_bytes());
        mb.extend_from_slice(&1u16.to_le_bytes());
        mb.extend_from_slice(&1u16.to_le_bytes());
        mb.extend_from_slice(&1u16.to_le_bytes());
        mb.extend_from_slice(&2u16.to_le_bytes());
        push_rec(&mut sheet, REC_MULBLANK, &mb);

        // MSODRAWING: SpContainer (0xF004) with OPT (pib=1) + ClientAnchor (B2:E8)
        let mut opt = Vec::new();
        opt.extend_from_slice(&((1u16 << 4) | 3).to_le_bytes()); // 1 prop
        opt.extend_from_slice(&0xF00Bu16.to_le_bytes());
        opt.extend_from_slice(&6u32.to_le_bytes());
        opt.extend_from_slice(&0x0104u16.to_le_bytes()); // pib
        opt.extend_from_slice(&1u32.to_le_bytes()); // blip 1

        let mut anc = Vec::new();
        anc.extend_from_slice(&0u16.to_le_bytes());
        anc.extend_from_slice(&0xF010u16.to_le_bytes());
        anc.extend_from_slice(&18u32.to_le_bytes());
        for v in [0u16, 1, 0, 1, 0, 4, 0, 7, 0] {
            anc.extend_from_slice(&v.to_le_bytes());
        }

        let mut sp_body = opt;
        sp_body.extend_from_slice(&anc);
        let mut sp = Vec::new();
        sp.extend_from_slice(&0x000Fu16.to_le_bytes());
        sp.extend_from_slice(&0xF004u16.to_le_bytes());
        sp.extend_from_slice(&(sp_body.len() as u32).to_le_bytes());
        sp.extend_from_slice(&sp_body);
        push_rec(&mut sheet, REC_MSODRAWING, &sp);
        push_rec(&mut sheet, REC_EOF, &[]);

        let mut wb_stream = globals;
        wb_stream.extend_from_slice(&sheet);
        let bytes = build_cfbf_v3(&[("Workbook", &wb_stream)]);
        let wb = parse_xls_bytes(&bytes).unwrap();

        assert_eq!(
            wb.media.get("xls_blip_1").map(Vec::as_slice),
            Some(png_bytes.as_slice())
        );
        let ws = &wb.sheets[0];
        assert_eq!(
            ws.header_footer.odd_header.as_deref(),
            Some("&CConfidential &P/&N")
        );
        assert_eq!(ws.header_footer.odd_footer.as_deref(), Some("&RPage &P"));
        assert!(ws.print_options.grid_lines);
        assert!(ws.print_options.horizontal_centered);
        assert!(ws.page_setup.fit_to_page);
        assert!(!ws.view.show_grid_lines);
        let p = ws.view.pane.as_ref().expect("frozen pane");
        assert_eq!(p.state, PaneState::Frozen);
        assert!((p.x_split - 1.0).abs() < 1e-6 && (p.y_split - 2.0).abs() < 1e-6);
        assert_eq!(ws.row_breaks.len(), 1);
        assert_eq!(ws.row_breaks[0].id, 20);
        // MULBLANK preserved styled empty cells
        assert_eq!(ws.cells.get_val_fast(0, 2).unwrap().style_id(), 1);
        // Escher picture anchored at B2:E8 (col 1..4, row 1..7)
        assert_eq!(ws.drawings.len(), 1);
        assert!(matches!(
            &ws.drawings[0].kind,
            DrawingObjectKind::Picture { media_key, .. } if media_key == "xls_blip_1"
        ));
    }

    #[test]
    fn decrypts_rc4_encrypted_biff8_xls_with_password() {
        let (rc4_hdr, cipher) =
            crate::legacy_crypto::tests::make_standard_rc4_header("xlspass", [0x7B; 16]);
        let mut fp_pay = Vec::new();
        fp_pay.extend_from_slice(&1u16.to_le_bytes()); // wEncryptionType = RC4
        fp_pay.extend_from_slice(&rc4_hdr);

        let mut stream = Vec::new();
        push_rec(&mut stream, REC_BOF, &[0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0]);
        push_rec(&mut stream, 0x002F, &fp_pay); // FILEPASS
        let enc_start = stream.len();

        let bs_pos = stream.len();
        let mut bs = Vec::new();
        bs.extend_from_slice(&0u32.to_le_bytes());
        bs.push(0);
        bs.push(0);
        bs.push(6);
        bs.push(0);
        bs.extend_from_slice(b"Secret");
        push_rec(&mut stream, REC_BOUNDSHEET, &bs);
        push_rec(&mut stream, REC_EOF, &[]);

        let sheet_off = stream.len() as u32;
        stream[bs_pos + 4..bs_pos + 8].copy_from_slice(&sheet_off.to_le_bytes());

        push_rec(&mut stream, REC_BOF, &[0x00, 0x06, 0x10, 0x00, 0, 0, 0, 0]);
        let mut lbl = vec![0, 0, 0, 0, 0, 0, 12, 0, 0];
        lbl.extend_from_slice(b"TopSecret123");
        push_rec(&mut stream, REC_LABEL, &lbl);
        push_rec(&mut stream, REC_EOF, &[]);

        // Encrypt BIFF8 record payloads after FILEPASS per [MS-XLS] §2.2.10
        let mut pos = enc_start;
        while pos + 4 <= stream.len() {
            let rid = read_u16_le(&stream, pos);
            let rlen = read_u16_le(&stream, pos + 2) as usize;
            let pstart = pos + 4;
            let pend = pstart + rlen;
            if rid != REC_BOF && rlen > 0 {
                let dstart = if rid == REC_BOUNDSHEET {
                    pstart + 4
                } else {
                    pstart
                };
                cipher.decrypt_blocked_in_place(&mut stream[..pend], dstart, 1024);
            }
            pos = pend;
        }

        let cfbf = build_cfbf_v3(&[("Workbook", &stream)]);
        assert!(matches!(
            parse_xls_bytes(&cfbf),
            Err(LegacyError::PasswordRequired)
        ));
        assert!(matches!(
            parse_xls_bytes_with_password(&cfbf, Some("bad")),
            Err(LegacyError::InvalidPassword)
        ));
        let wb = parse_xls_bytes_with_password(&cfbf, Some("xlspass")).expect("decrypt .xls");
        assert_eq!(wb.sheets.len(), 1);
        assert_eq!(wb.sheets[0].name, "Secret");
        assert_eq!(
            wb.sheets[0]
                .cells
                .get_val_fast(0, 0)
                .unwrap()
                .effective_value(),
            &CellRawValue::InlineString("TopSecret123".into())
        );
    }
}
