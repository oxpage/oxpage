//! Streaming `.csv` / `.tsv` loader into `oxpage_xlsx::Workbook` with automatic
//! encoding detection (UTF-8/UTF-16 BOM, GBK/GB18030, Shift-JIS, Windows-1252)
//! and delimiter scoring.

use crate::LegacyError;
use chardetng::EncodingDetector;
use encoding_rs::{Encoding, GB18030, UTF_8, UTF_16BE, UTF_16LE};
use oxpage_model::{SecurityLimits, validate_cell_count};
use oxpage_xlsx::{
    BorderDef, CellCoord, CellRange, CellRawValue, CellXf, ColDef, FillDef, FontDef, Workbook,
    Worksheet,
};
use std::borrow::Cow;

/// Configuration options for CSV/TSV parsing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CsvOptions {
    /// Explicit single-byte field delimiter override (e.g. `Some(b'\t')` for TSV).
    /// When `None`, the delimiter is auto-detected from `,`, `\t`, `;`, `|`.
    pub delimiter: Option<u8>,
    /// Optional worksheet name override (defaults to `"Sheet1"`).
    pub sheet_name: Option<String>,
}

/// Parse CSV/TSV bytes into an `oxpage_xlsx::Workbook` using automatic encoding and
/// delimiter detection.
pub fn parse_csv_bytes(bytes: &[u8]) -> Result<Workbook, LegacyError> {
    parse_csv_bytes_with_options(bytes, &CsvOptions::default())
}

/// Parse CSV/TSV bytes into an `oxpage_xlsx::Workbook` with explicit options.
pub fn parse_csv_bytes_with_options(
    bytes: &[u8],
    options: &CsvOptions,
) -> Result<Workbook, LegacyError> {
    parse_csv_bytes_with_limits(bytes, options, &SecurityLimits::default())
}

/// Parse CSV/TSV bytes enforcing explicit `SecurityLimits`.
pub fn parse_csv_bytes_with_limits(
    bytes: &[u8],
    options: &CsvOptions,
    limits: &SecurityLimits,
) -> Result<Workbook, LegacyError> {
    let decoded = decode_text_bytes(bytes);
    let delimiter = options
        .delimiter
        .unwrap_or_else(|| detect_delimiter(&decoded));

    let mut wb = Workbook::default();
    ensure_default_styles(&mut wb);

    let sheet_name = options
        .sheet_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("Sheet1")
        .to_string();

    let mut ws = Worksheet {
        name: sheet_name,
        sheet_id: 1,
        ..Worksheet::default()
    };

    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .delimiter(delimiter)
        .flexible(true)
        .from_reader(decoded.as_bytes());

    let mut col_max_widths: Vec<usize> = Vec::new();
    let mut cell_count: usize = 0;
    let mut has_cells = false;
    let mut max_row: u32 = 0;
    let mut max_col: u32 = 0;

    let mut record = csv::StringRecord::new();
    let mut row_idx: u32 = 0;

    loop {
        match rdr.read_record(&mut record) {
            Ok(true) => {
                for (c_idx, field) in record.iter().enumerate() {
                    if field.is_empty() {
                        continue;
                    }
                    let Ok(col_idx) = u32::try_from(c_idx) else {
                        break;
                    };

                    cell_count = cell_count.saturating_add(1);
                    validate_cell_count(cell_count, limits)?;

                    let raw = if let Some(num) = parse_csv_number(field) {
                        CellRawValue::Number(num)
                    } else {
                        CellRawValue::InlineString(field.to_string())
                    };
                    ws.cells.insert_compact(row_idx, col_idx, 0, raw);

                    has_cells = true;
                    if row_idx > max_row {
                        max_row = row_idx;
                    }
                    if col_idx > max_col {
                        max_col = col_idx;
                    }

                    let display_w = estimate_display_width(field);
                    if c_idx >= col_max_widths.len() {
                        col_max_widths.resize(c_idx + 1, 0);
                    }
                    if display_w > col_max_widths[c_idx] {
                        col_max_widths[c_idx] = display_w;
                    }
                }
                row_idx = row_idx.saturating_add(1);
            }
            Ok(false) => break,
            Err(err) => return Err(LegacyError::Csv(err.to_string())),
        }
    }

    for (idx, char_w) in col_max_widths.into_iter().enumerate() {
        if char_w == 0 {
            continue;
        }
        if let Ok(col) = u32::try_from(idx) {
            let width = ((char_w as f64) + 2.0).clamp(8.43, 50.0);
            ws.cols.push(ColDef {
                min: col,
                max: col,
                width: Some(width),
                hidden: false,
                custom_width: true,
                style: None,
            });
        }
    }

    if has_cells {
        ws.dimension = Some(CellRange::new(
            CellCoord::new(0, 0),
            CellCoord::new(max_row, max_col),
        ));
    }

    ws.cells.finalize_compact();
    wb.sheets.push(ws);
    Ok(wb)
}

/// Auto-detect text encoding (BOMs, valid UTF-8, GBK/GB18030, Shift-JIS, Windows-1252)
/// and decode into UTF-8.
pub(crate) fn decode_text_bytes(bytes: &[u8]) -> Cow<'_, str> {
    // 1. Check explicit BOMs first
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return match std::str::from_utf8(rest) {
            Ok(s) => Cow::Borrowed(s),
            Err(_) => UTF_8.decode(rest).0,
        };
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (decoded, _) = UTF_16LE.decode_without_bom_handling(rest);
        return decoded;
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (decoded, _) = UTF_16BE.decode_without_bom_handling(rest);
        return decoded;
    }

    // 2. Valid UTF-8 (including pure ASCII) without BOM
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Cow::Borrowed(s);
    }

    // 3. Statistical detection via chardetng (handles GBK/GB18030, Shift-JIS, Windows-1252, etc.)
    let sample_len = bytes.len().min(65_536);
    let mut detector = EncodingDetector::new();
    detector.feed(&bytes[..sample_len], sample_len == bytes.len());
    let guessed: &'static Encoding = detector.guess(None, true);

    // Promote GBK to GB18030 (strict superset) for full CJK compatibility.
    let encoding = if guessed == encoding_rs::GBK {
        GB18030
    } else {
        guessed
    };
    let (decoded, _, _) = encoding.decode(bytes);
    decoded
}

/// Auto-detect field delimiter among `,`, `\t`, `;`, `|` by scoring column-count
/// consistency across up to the first 20 non-empty lines.
pub(crate) fn detect_delimiter(text: &str) -> u8 {
    const CANDIDATES: [u8; 4] = *b",\t;|";

    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty())
        .take(20)
        .collect();

    if lines.is_empty() {
        return b',';
    }

    let mut best_delim = b',';
    let mut best_score = 0.0f64;

    for &delim in &CANDIDATES {
        let counts: Vec<usize> = lines
            .iter()
            .map(|line| count_csv_fields(line, delim))
            .collect();

        let max_cols = counts.iter().copied().max().unwrap_or(0);
        if max_cols <= 1 {
            continue;
        }

        // Find mode among column counts >= 2
        let mut freq: Vec<(usize, usize)> = Vec::new();
        for &c in &counts {
            if c < 2 {
                continue;
            }
            if let Some(slot) = freq.iter_mut().find(|(k, _)| *k == c) {
                slot.1 += 1;
            } else {
                freq.push((c, 1));
            }
        }

        let (mode_cols, mode_hits) = freq
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
            .unwrap_or((1, 0));

        if mode_hits == 0 {
            continue;
        }

        let total_lines = lines.len() as f64;
        let consistency = (mode_hits as f64) / total_lines;
        let mean_dev: f64 = counts
            .iter()
            .map(|&c| (c as f64 - mode_cols as f64).abs())
            .sum::<f64>()
            / total_lines;

        // Favor high consistency across lines, low deviation, and at least 2 columns.
        let score = consistency * 100.0 + (mode_cols.min(32) as f64) * 2.0 - mean_dev * 15.0;
        if score > best_score {
            best_score = score;
            best_delim = delim;
        }
    }

    best_delim
}

/// Count CSV fields in a single line respecting double-quoted sections.
fn count_csv_fields(line: &str, delimiter: u8) -> usize {
    let bytes = line.as_bytes();
    let mut fields = 1usize;
    let mut in_quotes = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            if in_quotes && bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            in_quotes = !in_quotes;
        } else if b == delimiter && !in_quotes {
            fields += 1;
        }
        i += 1;
    }
    fields
}

/// Parse a CSV cell string as a finite `f64` while preserving leading-zero identifiers
/// (such as `"00123"` or `"007"`) as text strings.
fn parse_csv_number(field: &str) -> Option<f64> {
    let s = field.trim();
    if s.is_empty() {
        return None;
    }
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    if unsigned.starts_with('0') && unsigned.len() > 1 {
        let next = unsigned.as_bytes().get(1).copied().unwrap_or(0);
        if next != b'.' && next != b'e' && next != b'E' {
            return None;
        }
    }
    let val = s.parse::<f64>().ok()?;
    if val.is_finite() { Some(val) } else { None }
}

/// Estimate visual character width for Excel column auto-sizing (CJK/wide = 2, others = 1).
fn estimate_display_width(s: &str) -> usize {
    s.chars()
        .map(|ch| {
            if ch.is_ascii() {
                1
            } else if is_wide_char(ch) {
                2
            } else {
                1
            }
        })
        .sum()
}

fn is_wide_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
    )
}

pub(crate) fn ensure_default_styles(wb: &mut Workbook) {
    if wb.styles.fonts.is_empty() {
        wb.styles.fonts.push(FontDef::default());
    }
    if wb.styles.fills.is_empty() {
        wb.styles.fills.push(FillDef::None);
    }
    if wb.styles.borders.is_empty() {
        wb.styles.borders.push(BorderDef::default());
    }
    if wb.styles.cell_xfs.is_empty() {
        wb.styles.cell_xfs.push(CellXf::default());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn parses_utf8_csv_with_bom_and_numbers() {
        let mut data = vec![0xEF, 0xBB, 0xBF];
        data.extend_from_slice(
            "Name,Amount,Code,Note\nAlice,123.45,007,\"Hello, World\"\nBob,-42,0,OK\n".as_bytes(),
        );

        let wb = parse_csv_bytes(&data).unwrap();
        assert_eq!(wb.sheets.len(), 1);
        let ws = &wb.sheets[0];
        assert_eq!(ws.name, "Sheet1");

        assert_eq!(
            ws.cells.get_val_fast(0, 0).unwrap().effective_value(),
            &CellRawValue::InlineString("Name".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 1).unwrap().effective_value(),
            &CellRawValue::Number(123.45)
        );
        // Leading-zero code preserved as text
        assert_eq!(
            ws.cells.get_val_fast(1, 2).unwrap().effective_value(),
            &CellRawValue::InlineString("007".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 3).unwrap().effective_value(),
            &CellRawValue::InlineString("Hello, World".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(2, 1).unwrap().effective_value(),
            &CellRawValue::Number(-42.0)
        );
        assert_eq!(
            ws.cells.get_val_fast(2, 2).unwrap().effective_value(),
            &CellRawValue::Number(0.0)
        );
        assert!(!ws.cols.is_empty());
        assert_eq!(
            ws.dimension,
            Some(CellRange::new(CellCoord::new(0, 0), CellCoord::new(2, 3)))
        );
    }

    #[test]
    fn parses_gbk_chinese_csv_and_tsv() {
        let chinese_csv = "姓名\t部门\t薪资\n张三\t研发部\t18500.5\n李四\t产品部\t16200\n";
        let (gbk_bytes, _, had_errors) = encoding_rs::GBK.encode(chinese_csv);
        assert!(!had_errors);

        let wb = parse_csv_bytes(&gbk_bytes).unwrap();
        let ws = &wb.sheets[0];
        assert_eq!(
            ws.cells.get_val_fast(0, 0).unwrap().effective_value(),
            &CellRawValue::InlineString("姓名".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 0).unwrap().effective_value(),
            &CellRawValue::InlineString("张三".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 1).unwrap().effective_value(),
            &CellRawValue::InlineString("研发部".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 2).unwrap().effective_value(),
            &CellRawValue::Number(18500.5)
        );
    }

    #[test]
    fn parses_semicolon_and_utf16le_bom_csv() {
        let text = "A;B;C\n1;2;3\n4;5;6\n";
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }

        let wb = parse_csv_bytes_with_options(
            &utf16,
            &CsvOptions {
                delimiter: None,
                sheet_name: Some("Export".into()),
            },
        )
        .unwrap();
        assert_eq!(wb.sheets[0].name, "Export");
        assert_eq!(
            wb.sheets[0]
                .cells
                .get_val_fast(2, 2)
                .unwrap()
                .effective_value(),
            &CellRawValue::Number(6.0)
        );
    }

    #[test]
    fn detects_pipe_delimiter_and_windows1252_encoding() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"City|Temp\nM");
        raw.push(0xFC); // 'ü' in Windows-1252
        raw.extend_from_slice(b"nchen|14.5\nZ");
        raw.push(0xFC);
        raw.extend_from_slice(b"rich|12\n");

        let wb = parse_csv_bytes(&raw).unwrap();
        let ws = &wb.sheets[0];
        assert_eq!(
            ws.cells.get_val_fast(1, 0).unwrap().effective_value(),
            &CellRawValue::InlineString("München".into())
        );
        assert_eq!(
            ws.cells.get_val_fast(1, 1).unwrap().effective_value(),
            &CellRawValue::Number(14.5)
        );
    }
}
