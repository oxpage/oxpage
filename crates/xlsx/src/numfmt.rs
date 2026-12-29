//! Independent Excel/OOXML Number Format Engine.
//!
//! Supports built-in format IDs `0..=49`, full 4-section custom format strings
//! (`positive;negative;zero;text`), conditional brackets (`[>100]`, `[<=0]`),
//! full named colors and `[Color1]`..`[Color56]` indexed palette tags,
//! Chinese numerals (`[DBNum1]`, `[DBNum2]`), localized Chinese & English date/time
//! tokens (`aaaa`, `aaa`, `dddd`, `mmmm`, `上午/下午`, `[$-804]`, `[$-zh-CN]`),
//! accounting repeating fill (`* `), width-adaptive `General` rounding,
//! thousands scaling, percentages, scientific notation, fractions, currency/accounting,
//! elapsed time (`[h]:mm:ss`, `[m]:ss`, `[s].000`), 1900 date system (including Lotus
//! 1900-02-29 leap bug at serial 60), and 1904 date system.

use crate::model::{CellRawValue, SharedStringItem};
use oxpage_model::Rgba;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct FormattedValue {
    pub text: String,
    pub color: Option<Rgba>,
    pub is_numeric: bool,
}

/// Standard Excel 56-color palette (`[Color1]`..`[Color56]`, OOXML indexed 8..=63).
const EXCEL_COLOR_PALETTE_56: [(u8, u8, u8); 56] = [
    (0x00, 0x00, 0x00), // Color1  - Black
    (0xFF, 0xFF, 0xFF), // Color2  - White
    (0xFF, 0x00, 0x00), // Color3  - Red
    (0x00, 0xFF, 0x00), // Color4  - Bright Green
    (0x00, 0x00, 0xFF), // Color5  - Blue
    (0xFF, 0xFF, 0x00), // Color6  - Yellow
    (0xFF, 0x00, 0xFF), // Color7  - Magenta
    (0x00, 0xFF, 0xFF), // Color8  - Cyan
    (0x80, 0x00, 0x00), // Color9  - Dark Red
    (0x00, 0x80, 0x00), // Color10 - Green
    (0x00, 0x00, 0x80), // Color11 - Dark Blue
    (0x80, 0x80, 0x00), // Color12 - Dark Yellow
    (0x80, 0x00, 0x80), // Color13 - Violet
    (0x00, 0x80, 0x80), // Color14 - Teal
    (0xC0, 0xC0, 0xC0), // Color15 - Gray 25%
    (0x80, 0x80, 0x80), // Color16 - Gray 50%
    (0x99, 0x99, 0xFF), // Color17 - Periwinkle
    (0x99, 0x33, 0x66), // Color18 - Plum
    (0xFF, 0xFF, 0xCC), // Color19 - Ivory
    (0xCC, 0xFF, 0xFF), // Color20 - Light Turquoise
    (0x66, 0x00, 0x66), // Color21 - Dark Purple
    (0xFF, 0x80, 0x80), // Color22 - Coral
    (0x00, 0x66, 0xCC), // Color23 - Ocean Blue
    (0xCC, 0xCC, 0xFF), // Color24 - Ice Blue
    (0x00, 0x00, 0x80), // Color25 - Dark Blue
    (0xFF, 0x00, 0xFF), // Color26 - Pink
    (0xFF, 0xFF, 0x00), // Color27 - Yellow
    (0x00, 0xFF, 0xFF), // Color28 - Turquoise
    (0x80, 0x00, 0x80), // Color29 - Violet
    (0x80, 0x00, 0x00), // Color30 - Dark Red
    (0x00, 0x80, 0x80), // Color31 - Teal
    (0x00, 0x00, 0xFF), // Color32 - Blue
    (0x00, 0xCC, 0xFF), // Color33 - Sky Blue
    (0xCC, 0xFF, 0xFF), // Color34 - Light Turquoise
    (0xCC, 0xFF, 0xCC), // Color35 - Light Green
    (0xFF, 0xFF, 0x99), // Color36 - Light Yellow
    (0x99, 0xCC, 0xFF), // Color37 - Pale Blue
    (0xFF, 0x99, 0xCC), // Color38 - Rose
    (0xCC, 0x99, 0xFF), // Color39 - Lavender
    (0xFF, 0xCC, 0x99), // Color40 - Tan
    (0x33, 0x66, 0xFF), // Color41 - Light Blue
    (0x33, 0xCC, 0xCC), // Color42 - Aqua
    (0x99, 0xCC, 0x00), // Color43 - Lime
    (0xFF, 0xCC, 0x00), // Color44 - Gold
    (0xFF, 0x99, 0x00), // Color45 - Light Orange
    (0xFF, 0x66, 0x00), // Color46 - Orange
    (0x66, 0x66, 0x99), // Color47 - Blue-Gray
    (0x96, 0x96, 0x96), // Color48 - Gray 40%
    (0x00, 0x33, 0x66), // Color49 - Dark Teal
    (0x33, 0x99, 0x66), // Color50 - Sea Green
    (0x00, 0x33, 0x00), // Color51 - Dark Green
    (0x33, 0x33, 0x00), // Color52 - Olive Green
    (0x99, 0x33, 0x00), // Color53 - Brown
    (0x99, 0x33, 0x66), // Color54 - Plum
    (0x33, 0x33, 0x99), // Color55 - Indigo
    (0x33, 0x33, 0x33), // Color56 - Gray 80%
];

/// Built-in SpreadsheetML number format codes `0..=49` (§18.8.30).
pub fn builtin_format_code(id: u32) -> Option<&'static str> {
    match id {
        0 => Some("General"),
        1 => Some("0"),
        2 => Some("0.00"),
        3 => Some("#,##0"),
        4 => Some("#,##0.00"),
        5 => Some("$#,##0;($#,##0)"),
        6 => Some("$#,##0;[Red]($#,##0)"),
        7 => Some("$#,##0.00;($#,##0.00)"),
        8 => Some("$#,##0.00;[Red]($#,##0.00)"),
        9 => Some("0%"),
        10 => Some("0.00%"),
        11 => Some("0.00E+00"),
        12 => Some("# ?/?"),
        13 => Some("# ??/??"),
        14 => Some("yyyy/m/d"),
        15 => Some("d-mmm-yy"),
        16 => Some("d-mmm"),
        17 => Some("mmm-yy"),
        18 => Some("h:mm AM/PM"),
        19 => Some("h:mm:ss AM/PM"),
        20 => Some("h:mm"),
        21 => Some("h:mm:ss"),
        22 => Some("yyyy/m/d h:mm"),
        27 => Some("yyyy\"年\"m\"月\""),
        28 => Some("m\"月\"d\"日\""),
        29 => Some("m\"月\"d\"日\""),
        30 => Some("m-d-yy"),
        31 => Some("yyyy\"年\"m\"月\"d\"日\""),
        32 => Some("h\"时\"mm\"分\""),
        33 => Some("h\"时\"mm\"分\"ss\"秒\""),
        34 => Some("yyyy\"年\"m\"月\""),
        35 => Some("m\"月\"d\"日\""),
        36 => Some("yyyy\"年\"m\"月\""),
        37 => Some("#,##0;(#,##0)"),
        38 => Some("#,##0;[Red](#,##0)"),
        39 => Some("#,##0.00;(#,##0.00)"),
        40 => Some("#,##0.00;[Red](#,##0.00)"),
        41 => Some("_ * #,##0_ ;_ * -#,##0_ ;_ * \"-\"_ ;_ @_ "),
        42 => Some("_ $* #,##0_ ;_ $* -#,##0_ ;_ $* \"-\"_ ;_ @_ "),
        43 => Some("_ * #,##0.00_ ;_ * -#,##0.00_ ;_ * \"-\"??_ ;_ @_ "),
        44 => Some("_ $* #,##0.00_ ;_ $* -#,##0.00_ ;_ $* \"-\"??_ ;_ @_ "),
        45 => Some("mm:ss"),
        46 => Some("[h]:mm:ss"),
        47 => Some("mmss.0"),
        48 => Some("##0.0E+0"),
        49 => Some("@"),
        _ => None,
    }
}

/// Resolve a format ID to its format pattern string using custom formats first, then built-ins.
pub fn resolve_format_code(num_fmt_id: u32, custom_fmts: &HashMap<u32, String>) -> &str {
    if let Some(code) = custom_fmts.get(&num_fmt_id) {
        return code.as_str();
    }
    builtin_format_code(num_fmt_id).unwrap_or("General")
}

/// Format any `CellRawValue` using the resolved number format code.
pub fn format_cell_value(
    val: &CellRawValue,
    num_fmt_id: u32,
    custom_fmts: &HashMap<u32, String>,
    shared_strings: &[SharedStringItem],
    date1904: bool,
) -> FormattedValue {
    format_cell_value_for_width(val, num_fmt_id, custom_fmts, shared_strings, date1904, None)
}

/// Format any `CellRawValue` using the resolved number format code and optional column
/// character capacity (`col_chars`) for width-adaptive `General` rounding and accounting fill.
pub fn format_cell_value_for_width(
    val: &CellRawValue,
    num_fmt_id: u32,
    custom_fmts: &HashMap<u32, String>,
    shared_strings: &[SharedStringItem],
    date1904: bool,
    col_chars: Option<usize>,
) -> FormattedValue {
    let code = resolve_format_code(num_fmt_id, custom_fmts);
    match val {
        CellRawValue::Empty => FormattedValue {
            text: String::new(),
            color: None,
            is_numeric: false,
        },
        CellRawValue::Number(n) => format_number_for_width(*n, code, date1904, col_chars),
        CellRawValue::SharedString(idx) => {
            let s = shared_strings
                .get(*idx)
                .map(|item| item.plain.as_str())
                .unwrap_or("");
            format_text_section(s, code)
        }
        CellRawValue::InlineString(s) => format_text_section(s, code),
        CellRawValue::RichText(runs) => {
            let s: String = runs.iter().map(|r| r.text.as_str()).collect();
            format_text_section(&s, code)
        }
        CellRawValue::Bool(b) => FormattedValue {
            text: if *b {
                "TRUE".to_string()
            } else {
                "FALSE".to_string()
            },
            color: None,
            is_numeric: false,
        },
        CellRawValue::Error(e) => FormattedValue {
            text: e.clone(),
            color: None,
            is_numeric: false,
        },
    }
}

#[derive(Debug, Clone, Copy)]
enum CondOp {
    Gt(f64),
    Ge(f64),
    Lt(f64),
    Le(f64),
    Eq(f64),
    Ne(f64),
}

impl CondOp {
    fn matches(self, v: f64) -> bool {
        match self {
            Self::Gt(t) => v > t,
            Self::Ge(t) => v >= t,
            Self::Lt(t) => v < t,
            Self::Le(t) => v <= t,
            Self::Eq(t) => (v - t).abs() <= 1e-12,
            Self::Ne(t) => (v - t).abs() > 1e-12,
        }
    }
}

#[derive(Debug, Clone)]
struct ParsedSection {
    raw: String,
    cond: Option<CondOp>,
    color: Option<Rgba>,
    db_num: Option<u8>,
    is_zh_locale: bool,
    body: String,
}

fn split_sections(fmt: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut in_bracket = false;

    for ch in fmt.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_quotes {
            cur.push(ch);
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
            continue;
        }
        if !in_quotes {
            if ch == '[' {
                in_bracket = true;
            } else if ch == ']' {
                in_bracket = false;
            } else if ch == ';' && !in_bracket {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
        }
        cur.push(ch);
    }
    parts.push(cur);
    parts
}

fn parse_named_color(tag: &str) -> Option<Rgba> {
    match tag.trim().to_ascii_lowercase().as_str() {
        "black" => Some(Rgba::rgb(0x00, 0x00, 0x00)),
        "white" => Some(Rgba::rgb(0xFF, 0xFF, 0xFF)),
        "red" => Some(Rgba::rgb(0xFF, 0x00, 0x00)),
        "green" => Some(Rgba::rgb(0x00, 0x80, 0x00)),
        "blue" => Some(Rgba::rgb(0x00, 0x00, 0xFF)),
        "yellow" => Some(Rgba::rgb(0xFF, 0xFF, 0x00)),
        "magenta" => Some(Rgba::rgb(0xFF, 0x00, 0xFF)),
        "cyan" => Some(Rgba::rgb(0x00, 0xFF, 0xFF)),
        s if s.starts_with("color") => {
            let idx = s[5..].trim().parse::<usize>().ok()?;
            if (1..=56).contains(&idx) {
                let (r, g, b) = EXCEL_COLOR_PALETTE_56[idx - 1];
                Some(Rgba::rgb(r, g, b))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_condition(tag: &str) -> Option<CondOp> {
    let t = tag.trim();
    if let Some(rest) = t.strip_prefix(">=") {
        return rest.trim().parse::<f64>().ok().map(CondOp::Ge);
    }
    if let Some(rest) = t.strip_prefix("<=") {
        return rest.trim().parse::<f64>().ok().map(CondOp::Le);
    }
    if let Some(rest) = t.strip_prefix("<>") {
        return rest.trim().parse::<f64>().ok().map(CondOp::Ne);
    }
    if let Some(rest) = t.strip_prefix('>') {
        return rest.trim().parse::<f64>().ok().map(CondOp::Gt);
    }
    if let Some(rest) = t.strip_prefix('<') {
        return rest.trim().parse::<f64>().ok().map(CondOp::Lt);
    }
    if let Some(rest) = t.strip_prefix('=') {
        return rest.trim().parse::<f64>().ok().map(CondOp::Eq);
    }
    None
}

fn is_zh_locale_tag(locale: &str) -> bool {
    let low = locale.trim().to_ascii_lowercase();
    low.ends_with("804")
        || low.ends_with("404")
        || low.ends_with("c04")
        || low.ends_with("1004")
        || low.contains("zh")
}

fn parse_section(raw: &str) -> ParsedSection {
    let mut cond = None;
    let mut color = None;
    let mut db_num = None;
    let mut is_zh_locale = false;
    let mut body = String::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;
    let mut in_quotes = false;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && !in_quotes && i + 1 < chars.len() {
            body.push(ch);
            body.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            body.push(ch);
            i += 1;
            continue;
        }
        if ch == '['
            && !in_quotes
            && let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let tag: String = chars[i + 1..i + 1 + end_rel].iter().collect();
            let low = tag.trim().to_ascii_lowercase();
            if let Some(c) = parse_named_color(&tag) {
                color = Some(c);
                i += end_rel + 2;
                continue;
            }
            if let Some(op) = parse_condition(&tag) {
                cond = Some(op);
                i += end_rel + 2;
                continue;
            }
            if low == "dbnum1" || low.starts_with("dbnum1") {
                db_num = Some(1);
                i += end_rel + 2;
                continue;
            }
            if low == "dbnum2" || low.starts_with("dbnum2") {
                db_num = Some(2);
                i += end_rel + 2;
                continue;
            }
            if let Some(stripped) = tag.strip_prefix('$') {
                // Currency/locale tag like [$¥-804], [$$-409], [$-804], [$-zh-CN]
                let mut parts = stripped.splitn(2, '-');
                let curr = parts.next().unwrap_or("");
                if let Some(loc) = parts.next()
                    && is_zh_locale_tag(loc)
                {
                    is_zh_locale = true;
                }
                if !curr.is_empty() {
                    body.push('"');
                    body.push_str(curr);
                    body.push('"');
                }
                i += end_rel + 2;
                continue;
            }
            if low == "h" || low == "hh" || low == "m" || low == "mm" || low == "s" || low == "ss" {
                // Elapsed time token: preserve in body!
                body.push('[');
                body.push_str(&tag);
                body.push(']');
                i += end_rel + 2;
                continue;
            }
            // Unknown bracket tag (e.g. [NatNum1]) -> strip
            i += end_rel + 2;
            continue;
        }
        body.push(ch);
        i += 1;
    }

    ParsedSection {
        raw: raw.to_string(),
        cond,
        color,
        db_num,
        is_zh_locale,
        body,
    }
}

fn format_text_section(text: &str, fmt: &str) -> FormattedValue {
    let sections: Vec<ParsedSection> = split_sections(fmt)
        .into_iter()
        .map(|s| parse_section(&s))
        .collect();
    if sections.len() >= 4 {
        let sec = &sections[3];
        return FormattedValue {
            text: apply_text_pattern(text, &sec.body, None),
            color: sec.color,
            is_numeric: false,
        };
    }
    if sections.len() == 1 && sections[0].body.contains('@') {
        let sec = &sections[0];
        return FormattedValue {
            text: apply_text_pattern(text, &sec.body, None),
            color: sec.color,
            is_numeric: false,
        };
    }
    FormattedValue {
        text: text.to_string(),
        color: None,
        is_numeric: false,
    }
}

fn apply_text_pattern(text: &str, pattern: &str, col_chars: Option<usize>) -> String {
    let mut before = String::new();
    let mut after = String::new();
    let mut fill_char: Option<char> = None;
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0usize;
    let mut in_quotes = false;

    while i < chars.len() {
        let ch = chars[i];
        let target = if fill_char.is_some() {
            &mut after
        } else {
            &mut before
        };
        if ch == '"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if in_quotes {
            target.push(ch);
            i += 1;
            continue;
        }
        match ch {
            '\\' => {
                if i + 1 < chars.len() {
                    target.push(chars[i + 1]);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '_' => {
                target.push(' ');
                i += 2;
            }
            '*' => {
                if i + 1 < chars.len() {
                    if fill_char.is_none() {
                        fill_char = Some(chars[i + 1]);
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '@' => {
                target.push_str(text);
                i += 1;
            }
            _ => {
                target.push(ch);
                i += 1;
            }
        }
    }

    if let Some(fc) = fill_char {
        if let Some(width) = col_chars {
            let used = before.chars().count() + after.chars().count();
            let pad = width.saturating_sub(used);
            let mut out = String::with_capacity(before.len() + after.len() + pad * fc.len_utf8());
            out.push_str(&before);
            for _ in 0..pad {
                out.push(fc);
            }
            out.push_str(&after);
            return out;
        }
        return format!("{before}{after}");
    }
    before
}

fn is_general_body(body: &str) -> bool {
    body.eq_ignore_ascii_case("General") || body == "G/通用格式"
}

/// Format a floating-point number with an Excel number format pattern.
pub fn format_number(val: f64, fmt: &str, date1904: bool) -> FormattedValue {
    format_number_for_width(val, fmt, date1904, None)
}

/// Format a floating-point number with an Excel number format pattern and optional column
/// character width (`col_chars`) for accounting repeating fill (`*c`) and width-adaptive
/// `General` rounding.
pub fn format_number_for_width(
    val: f64,
    code: &str,
    date1904: bool,
    col_chars: Option<usize>,
) -> FormattedValue {
    if !val.is_finite() {
        return FormattedValue {
            text: "#NUM!".to_string(),
            color: None,
            is_numeric: false,
        };
    }
    let clean_val = if val == 0.0 { 0.0 } else { val };

    let sections: Vec<ParsedSection> = split_sections(code)
        .into_iter()
        .map(|s| parse_section(&s))
        .collect();

    if sections.is_empty() {
        let text = match col_chars {
            Some(w) => format_general_for_width(clean_val, w),
            None => format_general(clean_val),
        };
        return FormattedValue {
            text,
            color: None,
            is_numeric: true,
        };
    }

    // Check explicit conditional sections first (e.g. `[>100]0.0;[<=0]"Low";0`)
    let has_cond = sections.iter().any(|s| s.cond.is_some());
    let (chosen, implicit_sign) = if has_cond {
        let mut matched: Option<&ParsedSection> = None;
        for sec in &sections {
            if let Some(op) = sec.cond
                && op.matches(clean_val)
            {
                matched = Some(sec);
                break;
            }
        }
        let sec = matched.unwrap_or_else(|| {
            sections
                .iter()
                .find(|s| s.cond.is_none())
                .unwrap_or(&sections[0])
        });
        (sec, clean_val < 0.0 && sec.cond.is_none())
    } else if clean_val > 0.0 {
        (&sections[0], false)
    } else if clean_val < 0.0 {
        if sections.len() >= 2 && !sections[1].raw.is_empty() {
            (&sections[1], false)
        } else {
            (&sections[0], true)
        }
    } else if sections.len() >= 3 {
        (&sections[2], false)
    } else {
        (&sections[0], false)
    };

    let body = chosen.body.trim();
    if body.is_empty() {
        return FormattedValue {
            text: String::new(),
            color: chosen.color,
            is_numeric: true,
        };
    }
    if is_general_body(body) {
        let effective_val = if implicit_sign {
            clean_val
        } else if clean_val < 0.0 && sections.len() >= 2 {
            clean_val.abs()
        } else {
            clean_val
        };
        if let Some(db) = chosen.db_num {
            let text = format_chinese_general(effective_val, db == 2);
            return FormattedValue {
                text,
                color: chosen.color,
                is_numeric: true,
            };
        }
        let mut t = match col_chars {
            Some(w) => format_general_for_width(effective_val, w),
            None => format_general(effective_val),
        };
        if implicit_sign && !t.starts_with('-') && !t.starts_with('#') && clean_val < 0.0 {
            t.insert(0, '-');
        }
        return FormattedValue {
            text: t,
            color: chosen.color,
            is_numeric: true,
        };
    }

    if is_date_time_format(&chosen.body) {
        let text = format_date_time(
            clean_val,
            &chosen.body,
            date1904,
            chosen.db_num,
            chosen.is_zh_locale,
        );
        return FormattedValue {
            text,
            color: chosen.color,
            is_numeric: true,
        };
    }

    let abs_val = clean_val.abs();
    let formatted =
        format_numeric_pattern_with_width(abs_val, &chosen.body, chosen.db_num, col_chars);
    let text = if implicit_sign && clean_val < 0.0 && !formatted.starts_with('-') {
        if chosen.db_num.is_some() {
            format!("负{formatted}")
        } else {
            format!("-{formatted}")
        }
    } else {
        formatted
    };

    FormattedValue {
        text,
        color: chosen.color,
        is_numeric: true,
    }
}

/// SpreadsheetML `General` number format (up to 15 significant digits; scientific for >= 1e11 or < 1e-5).
pub fn format_general(val: f64) -> String {
    if !val.is_finite() {
        return "#NUM!".to_string();
    }
    if val == 0.0 {
        return "0".to_string();
    }
    let abs = val.abs();
    if abs >= 1e11 || abs < 1e-5 {
        return format_general_scientific(val, 5);
    }
    // Round to 15 significant digits (Excel IEEE-754 display rule)
    let log10 = abs.log10().floor() as i32;
    let dec_places = (14 - log10).clamp(0, 14) as usize;
    let factor = 10.0_f64.powi(dec_places as i32);
    let rounded = (val * factor).round() / factor;
    let s = format!("{:.*}", dec_places, rounded);
    trim_decimal_string(&s)
}

/// Width-adaptive Excel `General` number format.
///
/// When the default `General` representation exceeds `max_chars`, progressively rounds
/// decimal places or switches to compact scientific notation so the value fits within
/// `max_chars`; if even the shortest scientific representation overflows, returns `#`s.
pub fn format_general_for_width(val: f64, max_chars: usize) -> String {
    if !val.is_finite() {
        return "#NUM!".to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    if val == 0.0 {
        return "0".to_string();
    }
    let full = format_general(val);
    if full.chars().count() <= max_chars {
        return full;
    }

    let abs = val.abs();
    let sign_len = usize::from(val < 0.0);

    // If not already scientific, try rounding decimals to fit inside max_chars
    if (1e-5..1e11).contains(&abs) {
        let int_part = abs.trunc();
        let int_digits = if int_part == 0.0 {
            1
        } else {
            (int_part.log10().floor() as usize) + 1
        };
        if sign_len + int_digits <= max_chars {
            // Available characters for ".ddd"
            let max_dec = max_chars.saturating_sub(sign_len + int_digits + 1);
            for d in (0..=max_dec).rev() {
                let factor = 10.0_f64.powi(d as i32);
                let rounded = (val * factor).round() / factor;
                let cand = trim_decimal_string(&format!("{:.*}", d, rounded));
                if cand.chars().count() <= max_chars {
                    return cand;
                }
            }
            // Rounding carried an extra integer digit (e.g. 99.9 -> 100); try integer round
            let rounded_int = trim_decimal_string(&format!("{:.0}", val.round()));
            if rounded_int.chars().count() <= max_chars {
                return rounded_int;
            }
        }
    }

    // Try scientific notation with decreasing decimal precision (5 down to 0)
    for dec in (0..=5).rev() {
        let cand = format_general_scientific(val, dec);
        if cand.chars().count() <= max_chars {
            return cand;
        }
    }

    // Cannot fit even shortest scientific notation -> Excel hash overflow
    "#".repeat(max_chars)
}

fn format_general_scientific(val: f64, decimals: usize) -> String {
    let s = format!("{:.*E}", decimals, val);
    if let Some((mant, exp)) = s.split_once('E') {
        let trimmed_mant = if mant.contains('.') {
            mant.trim_end_matches('0').trim_end_matches('.')
        } else {
            mant
        };
        let exp_val = exp.parse::<i32>().unwrap_or(0);
        let sign = if exp_val >= 0 { '+' } else { '-' };
        return format!("{trimmed_mant}E{sign}{:02}", exp_val.abs());
    }
    s
}

fn trim_decimal_string(s: &str) -> String {
    if s.contains('.') {
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    } else if s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

// ============================================================================
// Chinese Numerals ([DBNum1] / [DBNum2])
// ============================================================================

const ZH_DIGITS_LOWER: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const ZH_DIGITS_YEAR_LOWER: [char; 10] =
    ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const ZH_DIGITS_UPPER: [char; 10] = ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'];
const ZH_SMALL_LOWER: [&str; 4] = ["", "十", "百", "千"];
const ZH_SMALL_UPPER: [&str; 4] = ["", "拾", "佰", "仟"];
const ZH_BIG_UNITS: [&str; 5] = ["", "万", "亿", "兆", "京"];

fn uint_to_chinese(n: u64, uppercase: bool) -> String {
    let digits = if uppercase {
        &ZH_DIGITS_UPPER
    } else {
        &ZH_DIGITS_LOWER
    };
    let small = if uppercase {
        &ZH_SMALL_UPPER
    } else {
        &ZH_SMALL_LOWER
    };

    if n == 0 {
        return digits[0].to_string();
    }

    // Split into 4-digit groups from least significant to most significant
    let mut groups: Vec<u64> = Vec::new();
    let mut rem = n;
    while rem > 0 {
        groups.push(rem % 10_000);
        rem /= 10_000;
    }

    let mut out = String::new();
    let mut need_zero = false;
    let highest_idx = groups.len() - 1;

    for idx in (0..groups.len()).rev() {
        let g = groups[idx];
        if g == 0 {
            if !out.is_empty() {
                need_zero = true;
            }
            continue;
        }
        if need_zero || (!out.is_empty() && g < 1000) {
            out.push(digits[0]);
        }
        need_zero = false;

        let d3 = (g / 1000) as usize;
        let d2 = ((g / 100) % 10) as usize;
        let d1 = ((g / 10) % 10) as usize;
        let d0 = (g % 10) as usize;
        let parts = [d0, d1, d2, d3];

        let mut inner_zero = false;
        let mut emitted_in_group = false;
        for pos in (0..4).rev() {
            let d = parts[pos];
            if d == 0 {
                if emitted_in_group {
                    inner_zero = true;
                }
            } else {
                if inner_zero {
                    out.push(digits[0]);
                    inner_zero = false;
                }
                // In [DBNum1] lowercase, 10..19 in the highest group omits leading '一' (e.g. 15 -> 十五)
                let omit_one =
                    !uppercase && idx == highest_idx && pos == 1 && d == 1 && !emitted_in_group;
                if !omit_one {
                    out.push(digits[d]);
                }
                out.push_str(small[pos]);
                emitted_in_group = true;
            }
        }
        if let Some(unit) = ZH_BIG_UNITS.get(idx) {
            out.push_str(unit);
        }
    }

    out
}

fn decimal_digits_to_chinese(dec_digits: &str, uppercase: bool) -> String {
    let digits = if uppercase {
        &ZH_DIGITS_UPPER
    } else {
        &ZH_DIGITS_LOWER
    };
    let mut out = String::with_capacity(dec_digits.len() * 3);
    for ch in dec_digits.chars() {
        if let Some(d) = ch.to_digit(10) {
            out.push(digits[d as usize]);
        }
    }
    out
}

fn year_to_chinese(year: i32, digits_count: usize, uppercase: bool) -> String {
    let table = if uppercase {
        &ZH_DIGITS_UPPER
    } else {
        &ZH_DIGITS_YEAR_LOWER
    };
    let s = if digits_count <= 2 {
        format!("{:02}", year.rem_euclid(100))
    } else {
        format!("{:04}", year)
    };
    let mut out = String::with_capacity(s.len() * 3);
    for ch in s.chars() {
        if let Some(d) = ch.to_digit(10) {
            out.push(table[d as usize]);
        }
    }
    out
}

fn format_chinese_general(val: f64, uppercase: bool) -> String {
    if val < 0.0 {
        return format!("负{}", format_chinese_general(val.abs(), uppercase));
    }
    let general_str = format_general(val);
    if general_str.contains('E') || general_str.contains('e') {
        return general_str;
    }
    let (int_s, dec_s) = match general_str.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (general_str.as_str(), None),
    };
    let int_val = int_s.parse::<u64>().unwrap_or(0);
    let mut out = uint_to_chinese(int_val, uppercase);
    if let Some(ds) = dec_s
        && !ds.is_empty()
    {
        out.push('点');
        out.push_str(&decimal_digits_to_chinese(ds, uppercase));
    }
    out
}

fn format_chinese_numeric_core(int_digits: &str, dec_digits: &str, uppercase: bool) -> String {
    let int_val = int_digits.parse::<u64>().unwrap_or(0);
    let mut out = uint_to_chinese(int_val, uppercase);
    if !dec_digits.is_empty() {
        out.push('点');
        out.push_str(&decimal_digits_to_chinese(dec_digits, uppercase));
    }
    out
}

/// Detect whether a format body (outside quotes/escapes) represents a date or time format.
pub fn is_date_time_format(body: &str) -> bool {
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0usize;
    let mut in_quotes = false;
    let mut has_dt_token = false;
    let mut has_num_placeholder = false;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && !in_quotes {
            i += 2;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if !in_quotes {
            if ch == '['
                && let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == ']')
            {
                let tag: String = chars[i + 1..i + 1 + end_rel].iter().collect();
                let low = tag.to_ascii_lowercase();
                if matches!(low.as_str(), "h" | "hh" | "m" | "mm" | "s" | "ss") {
                    return true;
                }
                i += end_rel + 2;
                continue;
            }
            // Chinese AM/PM indicator `上午/下午`
            if ch == '上' && i + 4 < chars.len() {
                let slice: String = chars[i..i + 5].iter().collect();
                if slice == "上午/下午" {
                    has_dt_token = true;
                    i += 5;
                    continue;
                }
            }
            // `aaa` / `aaaa` Chinese weekday tokens
            if ch.eq_ignore_ascii_case(&'a') {
                let start = i;
                while i < chars.len() && chars[i].eq_ignore_ascii_case(&'a') {
                    i += 1;
                }
                if i - start >= 3 {
                    has_dt_token = true;
                }
                continue;
            }
            match ch.to_ascii_lowercase() {
                'y' | 'm' | 'd' | 'h' | 's' => has_dt_token = true,
                '#' | '?' => has_num_placeholder = true,
                _ => {}
            }
        }
        i += 1;
    }
    has_dt_token && !has_num_placeholder
}

/// Convert Excel serial date number to `(year, month, day, weekday_0_sun)` honoring
/// 1900 date system (with Lotus 1900-02-29 leap bug at serial 60) and 1904 date system.
pub fn excel_serial_to_ymd(serial: f64, date1904: bool) -> (i32, u32, u32, u32) {
    let day_num = serial.floor() as i64;
    if date1904 {
        // Serial 0 = 1904-01-01 (Friday = 5)
        let days_since_epoch = day_num + days_from_civil(1904, 1, 1);
        let (y, m, d) = civil_from_days(days_since_epoch);
        let wd = ((days_since_epoch + 4).rem_euclid(7)) as u32; // 1970-01-01 was Thu(4)
        return (y, m, d, wd);
    }

    // 1900 date system:
    // Serial 0 = 1900-01-00 (displayed as 1900-01-00 or 1899-12-31)
    // Serial 1..=59 = 1900-01-01 .. 1900-02-28
    // Serial 60 = 1900-02-29 (Lotus 1-2-3 bug!)
    // Serial 61 = 1900-03-01
    if day_num == 60 {
        return (1900, 2, 29, 3); // Wednesday
    }
    if day_num <= 0 {
        return (1900, 1, 0, 6);
    }
    let adjusted = if day_num < 60 { day_num } else { day_num - 1 };
    // adjusted == 1 -> 1900-01-01
    let days_since_epoch = days_from_civil(1900, 1, 1) + (adjusted - 1);
    let (y, m, d) = civil_from_days(days_since_epoch);
    let wd = ((days_since_epoch + 4).rem_euclid(7)) as u32;
    (y, m, d, wd)
}

/// Convert civil date `(year, month, day)` to Excel serial number.
pub fn ymd_to_excel_serial(year: i32, month: i32, day: i32, date1904: bool) -> f64 {
    // Normalize month/day overflow/underflow just like Excel's DATE(y, m, d)
    let norm_year = if (0..1900).contains(&year) {
        year + 1900
    } else {
        year
    };
    let total_months = norm_year * 12 + (month - 1);
    let y = total_months.div_euclid(12);
    let m = (total_months.rem_euclid(12) + 1) as u32;
    let base_days = days_from_civil(y, m, 1) + i64::from(day - 1);

    if date1904 {
        (base_days - days_from_civil(1904, 1, 1)) as f64
    } else {
        let diff = base_days - days_from_civil(1900, 1, 1) + 1;
        // Dates on or after 1900-03-01 are shifted +1 for the Lotus 1900-02-29 bug
        if diff >= 60 {
            (diff + 1) as f64
        } else {
            diff as f64
        }
    }
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 {
        u64::from(m - 3)
    } else {
        u64::from(m + 9)
    };
    let doy = (153 * mp + 2) / 5 + u64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

#[derive(Debug, Clone)]
enum DtTok {
    Literal(String),
    Year(usize),
    MonthOrMin(usize),
    Day(usize),
    Hour(usize),
    Second(usize),
    SubSec(usize),
    ElapsedHour(usize),
    ElapsedMin(usize),
    ElapsedSec(usize),
    AmPm(bool), // true = AM/PM, false = A/P
    ZhAmPm,
    ZhWeekdayLong,
    ZhWeekdayShort,
}

const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTH_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTH_ZH_SHORT: [&str; 12] = [
    "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
];
const MONTH_ZH_LONG: [&str; 12] = [
    "一月",
    "二月",
    "三月",
    "四月",
    "五月",
    "六月",
    "七月",
    "八月",
    "九月",
    "十月",
    "十一月",
    "十二月",
];
const DAY_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const DAY_LONG: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const ZH_DAY_SHORT: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];
const ZH_DAY_ZHOU: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
const ZH_DAY_LONG: [&str; 7] = [
    "星期日",
    "星期一",
    "星期二",
    "星期三",
    "星期四",
    "星期五",
    "星期六",
];

fn format_date_time(
    serial: f64,
    body: &str,
    date1904: bool,
    db_num: Option<u8>,
    is_zh_locale: bool,
) -> String {
    if serial < 0.0 {
        return "######".to_string();
    }
    let mut tokens = Vec::new();
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0usize;
    let mut has_ampm = false;
    let mut subsec_digits = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            i += 1;
            let mut lit = String::new();
            while i < chars.len() && chars[i] != '"' {
                lit.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            tokens.push(DtTok::Literal(lit));
            continue;
        }
        if ch == '\\' {
            if i + 1 < chars.len() {
                tokens.push(DtTok::Literal(chars[i + 1].to_string()));
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if ch == '_' {
            tokens.push(DtTok::Literal(" ".to_string()));
            i += 2;
            continue;
        }
        if ch == '*' {
            i += 2;
            continue;
        }
        if ch == '['
            && let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let tag: String = chars[i + 1..i + 1 + end_rel].iter().collect();
            let low = tag.to_ascii_lowercase();
            let count = low.len();
            let mut is_elapsed_sec = false;
            if low.chars().all(|c| c == 'h') && count > 0 {
                tokens.push(DtTok::ElapsedHour(count));
            } else if low.chars().all(|c| c == 'm') && count > 0 {
                tokens.push(DtTok::ElapsedMin(count));
            } else if low.chars().all(|c| c == 's') && count > 0 {
                tokens.push(DtTok::ElapsedSec(count));
                is_elapsed_sec = true;
            }
            i += end_rel + 2;
            if is_elapsed_sec && i + 1 < chars.len() && chars[i] == '.' && chars[i + 1] == '0' {
                i += 1;
                let z_start = i;
                while i < chars.len() && chars[i] == '0' {
                    i += 1;
                }
                let zc = (i - z_start).min(6);
                subsec_digits = subsec_digits.max(zc);
                tokens.push(DtTok::SubSec(zc));
            }
            continue;
        }

        // Chinese AM/PM token `上午/下午`
        if ch == '上' && i + 4 < chars.len() {
            let slice: String = chars[i..i + 5].iter().collect();
            if slice == "上午/下午" {
                has_ampm = true;
                tokens.push(DtTok::ZhAmPm);
                i += 5;
                continue;
            }
        }

        let rest_upper: String = chars[i..]
            .iter()
            .take(5)
            .collect::<String>()
            .to_ascii_uppercase();
        if rest_upper.starts_with("AM/PM") {
            has_ampm = true;
            tokens.push(DtTok::AmPm(true));
            i += 5;
            continue;
        }
        if rest_upper.starts_with("A/P") {
            has_ampm = true;
            tokens.push(DtTok::AmPm(false));
            i += 3;
            continue;
        }

        let low = ch.to_ascii_lowercase();
        if low == 'a' {
            let start = i;
            while i < chars.len() && chars[i].eq_ignore_ascii_case(&'a') {
                i += 1;
            }
            let cnt = i - start;
            if cnt >= 4 {
                tokens.push(DtTok::ZhWeekdayLong);
            } else if cnt == 3 {
                tokens.push(DtTok::ZhWeekdayShort);
            } else {
                let lit: String = chars[start..i].iter().collect();
                tokens.push(DtTok::Literal(lit));
            }
            continue;
        }
        if matches!(low, 'y' | 'm' | 'd' | 'h' | 's') {
            let start = i;
            while i < chars.len() && chars[i].to_ascii_lowercase() == low {
                i += 1;
            }
            let cnt = i - start;
            match low {
                'y' => tokens.push(DtTok::Year(cnt)),
                'm' => tokens.push(DtTok::MonthOrMin(cnt)),
                'd' => tokens.push(DtTok::Day(cnt)),
                'h' => tokens.push(DtTok::Hour(cnt)),
                's' => {
                    tokens.push(DtTok::Second(cnt));
                    if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1] == '0' {
                        i += 1;
                        let z_start = i;
                        while i < chars.len() && chars[i] == '0' {
                            i += 1;
                        }
                        let zc = (i - z_start).min(6);
                        subsec_digits = subsec_digits.max(zc);
                        tokens.push(DtTok::SubSec(zc));
                    }
                }
                _ => {}
            }
            continue;
        }
        tokens.push(DtTok::Literal(ch.to_string()));
        i += 1;
    }

    // Integer-tick rounding eliminates floating-point boundary drift (e.g. 59.99999 -> 60)
    let ticks_per_sec = 10u64.pow(subsec_digits as u32);
    let total_ticks = (serial * 86_400.0 * (ticks_per_sec as f64)).round() as u64;
    let total_secs_int = total_ticks / ticks_per_sec;
    let sub_ticks = total_ticks % ticks_per_sec;
    let total_days = (total_secs_int / 86_400) as f64;
    let day_secs = total_secs_int % 86_400;

    let (year, month, day, weekday) = excel_serial_to_ymd(total_days, date1904);
    let hours_24 = (day_secs / 3600) as u32;
    let mins = ((day_secs % 3600) / 60) as u32;
    let secs = (day_secs % 60) as u32;

    let elapsed_hours = total_secs_int / 3600;
    let elapsed_mins = total_secs_int / 60;
    let elapsed_secs = total_secs_int;

    // Disambiguate Month vs Minute: 'm' is minute if preceded by Hour/ElapsedHour
    // OR followed by Second/ElapsedSec.
    let mut is_minute = vec![false; tokens.len()];
    let mut prev_dt: Option<usize> = None;
    for (idx, tok) in tokens.iter().enumerate() {
        match tok {
            DtTok::MonthOrMin(_) => {
                if let Some(p) = prev_dt
                    && matches!(tokens[p], DtTok::Hour(_) | DtTok::ElapsedHour(_))
                {
                    is_minute[idx] = true;
                }
                for next_tok in &tokens[idx + 1..] {
                    match next_tok {
                        DtTok::Literal(_) => continue,
                        DtTok::Second(_) | DtTok::ElapsedSec(_) => {
                            is_minute[idx] = true;
                            break;
                        }
                        _ => break,
                    }
                }
                prev_dt = Some(idx);
            }
            DtTok::Literal(_) => {}
            _ => prev_dt = Some(idx),
        }
    }

    let mut out = String::new();
    for (idx, tok) in tokens.iter().enumerate() {
        match *tok {
            DtTok::Literal(ref s) => out.push_str(s),
            DtTok::Year(n) => {
                if let Some(db) = db_num {
                    out.push_str(&year_to_chinese(year, n, db == 2));
                } else if n <= 2 {
                    out.push_str(&format!("{:02}", year.rem_euclid(100)));
                } else {
                    out.push_str(&format!("{:04}", year));
                }
            }
            DtTok::MonthOrMin(n) => {
                if is_minute[idx] {
                    if let Some(db) = db_num {
                        out.push_str(&uint_to_chinese(u64::from(mins), db == 2));
                    } else if n >= 2 {
                        out.push_str(&format!("{:02}", mins));
                    } else {
                        out.push_str(&mins.to_string());
                    }
                } else {
                    let m_idx = (month.saturating_sub(1) as usize).min(11);
                    match n {
                        1 => {
                            if let Some(db) = db_num {
                                out.push_str(&uint_to_chinese(u64::from(month), db == 2));
                            } else {
                                out.push_str(&month.to_string());
                            }
                        }
                        2 => {
                            if let Some(db) = db_num {
                                out.push_str(&uint_to_chinese(u64::from(month), db == 2));
                            } else {
                                out.push_str(&format!("{:02}", month));
                            }
                        }
                        3 => out.push_str(if is_zh_locale {
                            MONTH_ZH_SHORT[m_idx]
                        } else {
                            MONTH_SHORT[m_idx]
                        }),
                        4 => out.push_str(if is_zh_locale {
                            MONTH_ZH_LONG[m_idx]
                        } else {
                            MONTH_LONG[m_idx]
                        }),
                        _ => out.push_str(&MONTH_SHORT[m_idx][..1]),
                    }
                }
            }
            DtTok::Day(n) => {
                let wd_idx = (weekday as usize).min(6);
                match n {
                    1 => {
                        if let Some(db) = db_num {
                            out.push_str(&uint_to_chinese(u64::from(day), db == 2));
                        } else {
                            out.push_str(&day.to_string());
                        }
                    }
                    2 => {
                        if let Some(db) = db_num {
                            out.push_str(&uint_to_chinese(u64::from(day), db == 2));
                        } else {
                            out.push_str(&format!("{:02}", day));
                        }
                    }
                    3 => out.push_str(if is_zh_locale {
                        ZH_DAY_ZHOU[wd_idx]
                    } else {
                        DAY_SHORT[wd_idx]
                    }),
                    _ => out.push_str(if is_zh_locale {
                        ZH_DAY_LONG[wd_idx]
                    } else {
                        DAY_LONG[wd_idx]
                    }),
                }
            }
            DtTok::Hour(n) => {
                let h = if has_ampm {
                    let h12 = hours_24 % 12;
                    if h12 == 0 { 12 } else { h12 }
                } else {
                    hours_24
                };
                if let Some(db) = db_num {
                    out.push_str(&uint_to_chinese(u64::from(h), db == 2));
                } else if n >= 2 {
                    out.push_str(&format!("{:02}", h));
                } else {
                    out.push_str(&h.to_string());
                }
            }
            DtTok::Second(n) => {
                if let Some(db) = db_num {
                    out.push_str(&uint_to_chinese(u64::from(secs), db == 2));
                } else if n >= 2 {
                    out.push_str(&format!("{:02}", secs));
                } else {
                    out.push_str(&secs.to_string());
                }
            }
            DtTok::SubSec(n) => {
                let div = 10u64.pow(subsec_digits.saturating_sub(n) as u32);
                let sub = sub_ticks / div;
                out.push('.');
                out.push_str(&format!("{:0width$}", sub, width = n));
            }
            DtTok::ElapsedHour(n) => {
                out.push_str(&format!("{:0width$}", elapsed_hours, width = n));
            }
            DtTok::ElapsedMin(n) => {
                out.push_str(&format!("{:0width$}", elapsed_mins, width = n));
            }
            DtTok::ElapsedSec(n) => {
                out.push_str(&format!("{:0width$}", elapsed_secs, width = n));
            }
            DtTok::AmPm(full) => {
                let pm = hours_24 >= 12;
                out.push_str(match (full, pm) {
                    (true, false) => "AM",
                    (true, true) => "PM",
                    (false, false) => "A",
                    (false, true) => "P",
                });
            }
            DtTok::ZhAmPm => {
                out.push_str(if hours_24 < 12 { "上午" } else { "下午" });
            }
            DtTok::ZhWeekdayLong => {
                let wd_idx = (weekday as usize).min(6);
                out.push_str(ZH_DAY_LONG[wd_idx]);
            }
            DtTok::ZhWeekdayShort => {
                let wd_idx = (weekday as usize).min(6);
                out.push_str(ZH_DAY_SHORT[wd_idx]);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
enum FillPlacement {
    Prefix { split_byte: usize, ch: char },
    Suffix { split_byte: usize, ch: char },
}

fn format_numeric_pattern_with_width(
    abs_val: f64,
    body: &str,
    db_num: Option<u8>,
    col_chars: Option<usize>,
) -> String {
    // Strip quotes/escapes into prefix, numeric core, suffix, while tracking `*c` fill marker
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut core = String::new();
    let mut seen_core = false;
    let mut trailing_literals = String::new();
    let mut fill_info: Option<FillPlacement> = None;

    let chars: Vec<char> = body.chars().collect();
    let mut i = 0usize;
    let mut in_quotes = false;
    let mut pct_count = 0u32;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if in_quotes {
            if seen_core {
                trailing_literals.push(ch);
            } else {
                prefix.push(ch);
            }
            i += 1;
            continue;
        }
        match ch {
            '\\' => {
                if i + 1 < chars.len() {
                    let lit = chars[i + 1];
                    if seen_core {
                        trailing_literals.push(lit);
                    } else {
                        prefix.push(lit);
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '_' => {
                if seen_core {
                    trailing_literals.push(' ');
                } else {
                    prefix.push(' ');
                }
                i += 2;
            }
            '*' => {
                if i + 1 < chars.len() {
                    let repeat_ch = chars[i + 1];
                    if fill_info.is_none() {
                        if seen_core {
                            let split_byte = suffix.len() + trailing_literals.len();
                            fill_info = Some(FillPlacement::Suffix {
                                split_byte,
                                ch: repeat_ch,
                            });
                        } else {
                            fill_info = Some(FillPlacement::Prefix {
                                split_byte: prefix.len(),
                                ch: repeat_ch,
                            });
                        }
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '0' | '#' | '?' | '.' | ',' | '/' | 'E' | 'e' => {
                if !trailing_literals.is_empty() {
                    if ch == '/' || ch == '?' || ch == '0' || ch == '#' {
                        core.push_str(&trailing_literals);
                        trailing_literals.clear();
                    } else {
                        suffix.push_str(&trailing_literals);
                        trailing_literals.clear();
                    }
                }
                seen_core = true;
                core.push(ch);
                // Preserve sign right after E/e
                if (ch == 'E' || ch == 'e')
                    && i + 1 < chars.len()
                    && (chars[i + 1] == '+' || chars[i + 1] == '-')
                {
                    core.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                i += 1;
            }
            '%' => {
                pct_count += 1;
                if seen_core {
                    trailing_literals.push('%');
                } else {
                    prefix.push('%');
                }
                i += 1;
            }
            // Fixed fraction denominator digits (e.g. `# ?/8`, `# ?/16`, `?/100`)
            '1'..='9' if seen_core && core.contains('/') && trailing_literals.is_empty() => {
                core.push(ch);
                i += 1;
            }
            _ => {
                if seen_core {
                    trailing_literals.push(ch);
                } else {
                    prefix.push(ch);
                }
                i += 1;
            }
        }
    }
    suffix.push_str(&trailing_literals);

    let core_str = if !seen_core {
        String::new()
    } else {
        format_numeric_core(abs_val, &core, pct_count, db_num)
    };

    assemble_with_fill(&prefix, &core_str, &suffix, fill_info, col_chars)
}

fn assemble_with_fill(
    prefix: &str,
    core_str: &str,
    suffix: &str,
    fill_info: Option<FillPlacement>,
    col_chars: Option<usize>,
) -> String {
    let Some(placement) = fill_info else {
        return format!("{prefix}{core_str}{suffix}");
    };

    let (before, after, fc) = match placement {
        FillPlacement::Prefix { split_byte, ch } => {
            let idx = split_byte.min(prefix.len());
            (
                prefix[..idx].to_string(),
                format!("{}{core_str}{suffix}", &prefix[idx..]),
                ch,
            )
        }
        FillPlacement::Suffix { split_byte, ch } => {
            let idx = split_byte.min(suffix.len());
            (
                format!("{prefix}{core_str}{}", &suffix[..idx]),
                suffix[idx..].to_string(),
                ch,
            )
        }
    };

    let pad_count = match col_chars {
        Some(width) => {
            let used = before.chars().count() + after.chars().count();
            width.saturating_sub(used)
        }
        None => {
            // Default un-measured width: insert a single space for `* ` when separating visible tokens
            if fc == ' '
                && !before.trim().is_empty()
                && !after.trim().is_empty()
                && !before.ends_with(' ')
                && !after.starts_with(' ')
            {
                1
            } else {
                0
            }
        }
    };

    let mut out = String::with_capacity(before.len() + after.len() + pad_count * fc.len_utf8());
    out.push_str(&before);
    for _ in 0..pad_count {
        out.push(fc);
    }
    out.push_str(&after);
    out
}

fn format_numeric_core(abs_val: f64, core: &str, pct_count: u32, db_num: Option<u8>) -> String {
    let mut v = abs_val * 100.0_f64.powi(pct_count as i32);

    // Alignment-only `?` placeholders in zero sections (e.g. `_("¥"* "-"??_)` on 0):
    // when there are no `0`, `#`, `.`, `/`, or `E`/`e` placeholders and value is 0,
    // emit alignment spaces rather than `"0"`.
    if v == 0.0 && core.contains('?') && !core.contains(['0', '#', '.', '/', 'E', 'e']) {
        return " ".repeat(core.chars().filter(|&c| c == '?').count());
    }

    // Check scientific notation
    if let Some(e_pos) = core.find(['E', 'e']) {
        let mant_pat = &core[..e_pos];
        let exp_part = &core[e_pos + 1..];
        let show_plus = exp_part.starts_with('+');
        let exp_digits_pat = exp_part.trim_start_matches(['+', '-']);
        let exp_min_digits = exp_digits_pat.chars().filter(|&c| c == '0').count().max(1);

        let dec_digits = mant_pat
            .split_once('.')
            .map(|(_, frac)| {
                frac.chars()
                    .filter(|&c| matches!(c, '0' | '#' | '?'))
                    .count()
            })
            .unwrap_or(0);
        // SpreadsheetML displays built-in `##0.0E+0` and standard scientific patterns with a 1-digit mantissa
        // (e.g. `123456.78` -> `1.2E+5`).
        let (mant, exp) = if v == 0.0 {
            (0.0, 0i32)
        } else {
            let raw_exp = v.log10().floor() as i32;
            (v / 10.0_f64.powi(raw_exp), raw_exp)
        };

        let mant_str = format!("{:.*}", dec_digits, mant);
        let sign = if exp < 0 {
            "-"
        } else if show_plus {
            "+"
        } else {
            ""
        };
        let e_char = if core.as_bytes()[e_pos] == b'e' {
            'e'
        } else {
            'E'
        };
        return format!(
            "{mant_str}{e_char}{sign}{:0width$}",
            exp.abs(),
            width = exp_min_digits
        );
    }

    // Check fraction pattern (e.g. `# ?/?`, `# ??/??`, `?/?`)
    if core.contains('/') {
        return format_fraction(v, core);
    }

    // Check trailing thousands-scaling commas on core (e.g. `#,##0,` or `#,##0.0,"K"` or `0.00,,`)
    let mut trimmed_core = core.to_string();
    let mut scale_commas = 0u32;
    while trimmed_core.ends_with(',') {
        trimmed_core.pop();
        scale_commas += 1;
    }
    let (int_pat_raw, frac_pat) = match trimmed_core.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (trimmed_core.as_str(), None),
    };

    let mut int_pat = int_pat_raw.to_string();
    while int_pat.ends_with(',') {
        int_pat.pop();
        scale_commas += 1;
    }
    if scale_commas > 0 {
        v /= 1000.0_f64.powi(scale_commas as i32);
    }
    let use_grouping = int_pat.contains(',');

    let min_int_digits = int_pat.chars().filter(|&c| c == '0').count();
    let (req_dec, opt_dec) = if let Some(fp) = frac_pat {
        let req = fp.chars().filter(|&c| c == '0').count();
        let total = fp.chars().filter(|&c| matches!(c, '0' | '#' | '?')).count();
        (req, total.saturating_sub(req))
    } else {
        (0, 0)
    };
    let max_dec = req_dec + opt_dec;

    let factor = 10.0_f64.powi(max_dec as i32);
    let rounded = (v * factor).round() / factor;
    let formatted_raw = format!("{:.*}", max_dec, rounded);
    let (int_digits_raw, dec_digits_raw) = match formatted_raw.split_once('.') {
        Some((a, b)) => (a, b),
        None => (formatted_raw.as_str(), ""),
    };

    let mut dec_str = dec_digits_raw.to_string();
    while dec_str.len() > req_dec && dec_str.ends_with('0') {
        dec_str.pop();
    }

    if let Some(db) = db_num {
        return format_chinese_numeric_core(int_digits_raw, &dec_str, db == 2);
    }

    let mut int_str = if int_digits_raw == "0" && min_int_digits == 0 && max_dec > 0 {
        String::new()
    } else if int_digits_raw.len() < min_int_digits {
        format!(
            "{}{}",
            "0".repeat(min_int_digits - int_digits_raw.len()),
            int_digits_raw
        )
    } else {
        int_digits_raw.to_string()
    };

    if use_grouping && int_str.len() > 3 {
        int_str = insert_thousands_commas(&int_str);
    }

    if dec_str.is_empty() {
        if int_str.is_empty() && min_int_digits == 0 {
            "0".to_string()
        } else {
            int_str
        }
    } else {
        format!("{int_str}.{dec_str}")
    }
}

fn insert_thousands_commas(digits: &str) -> String {
    let bytes = digits.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn format_fraction(val: f64, core: &str) -> String {
    let has_whole = core.contains(' ');
    let denom_part = core.split('/').nth(1).unwrap_or("?").trim();
    let whole = if has_whole { val.floor() as u64 } else { 0 };
    let frac = if has_whole { val - (whole as f64) } else { val };

    // Fixed denominator (e.g. `# ?/8`, `# ?/16`, `?/100`) vs best rational approximation
    let (best_num, best_den) = if !denom_part.is_empty()
        && denom_part.chars().all(|c| c.is_ascii_digit())
        && let Ok(fixed_den) = denom_part.parse::<u32>()
        && fixed_den >= 1
    {
        let n = (frac * f64::from(fixed_den)).round() as u64;
        (n, fixed_den)
    } else {
        let denom_slots = denom_part
            .chars()
            .filter(|&c| matches!(c, '?' | '#' | '0'))
            .count()
            .clamp(1, 4);
        let max_denom: u32 = 10u32.pow(denom_slots as u32) - 1;

        let mut best_num = 0u64;
        let mut best_den = 1u32;
        let mut best_err = f64::INFINITY;
        for d in 1..=max_denom {
            let n = (frac * f64::from(d)).round() as u64;
            let err = (frac - (n as f64) / f64::from(d)).abs();
            if err + 1e-12 < best_err {
                best_err = err;
                best_num = n;
                best_den = d;
                if err < 1e-9 {
                    break;
                }
            }
        }
        (best_num, best_den)
    };

    if has_whole {
        if best_num == 0 {
            whole.to_string()
        } else if best_num == u64::from(best_den) {
            (whole + 1).to_string()
        } else if whole == 0 {
            format!("{best_num}/{best_den}")
        } else {
            format!("{whole} {best_num}/{best_den}")
        }
    } else {
        format!("{best_num}/{best_den}")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod m3_tests {
    use super::*;

    #[test]
    fn test_dbnum1_and_dbnum2_numbers_and_dates() {
        // [DBNum1] lowercase Chinese numerals
        assert_eq!(
            format_number(123.0, "[DBNum1]General", false).text,
            "一百二十三"
        );
        assert_eq!(format_number(10.0, "[DBNum1]0", false).text, "十");
        assert_eq!(format_number(1005.0, "[DBNum1]0", false).text, "一千零五");
        assert_eq!(
            format_number(12345.0, "[DBNum1]#,##0", false).text,
            "一万二千三百四十五"
        );
        assert_eq!(
            format_number(100_000_000.0, "[DBNum1]General", false).text,
            "一亿"
        );
        assert_eq!(format_number(12.5, "[DBNum1]0.0", false).text, "十二点五");

        // [DBNum2] uppercase Chinese financial numerals
        assert_eq!(
            format_number(123.0, "[DBNum2]G/通用格式", false).text,
            "壹佰贰拾叁"
        );
        assert_eq!(format_number(10.0, "[DBNum2]0", false).text, "壹拾");
        assert_eq!(
            format_number(1005.0, "[DBNum2]#,##0\"元\"", false).text,
            "壹仟零伍元"
        );

        // [DBNum1] date formatting: 2026-03-15 -> 二〇二六年三月十五日
        let serial = ymd_to_excel_serial(2026, 3, 15, false);
        assert_eq!(
            format_number(serial, "[DBNum1]yyyy\"年\"m\"月\"d\"日\"", false).text,
            "二〇二六年三月十五日"
        );
        assert_eq!(
            format_number(serial, "[DBNum2]yyyy\"年\"m\"月\"d\"日\"", false).text,
            "贰零贰陆年叁月壹拾伍日"
        );
    }

    #[test]
    fn test_chinese_and_english_date_time_tokens() {
        // 2026-03-15 is a Sunday (weekday 0)
        let sun = ymd_to_excel_serial(2026, 3, 15, false);
        assert_eq!(format_number(sun, "aaaa", false).text, "星期日");
        assert_eq!(format_number(sun, "aaa", false).text, "日");
        assert_eq!(format_number(sun, "dddd", false).text, "Sunday");
        assert_eq!(format_number(sun, "ddd", false).text, "Sun");
        assert_eq!(format_number(sun, "mmmm", false).text, "March");
        assert_eq!(format_number(sun, "mmm", false).text, "Mar");

        // Locale prefix [$-804] & [$-zh-CN]
        assert_eq!(format_number(sun, "[$-804]dddd", false).text, "星期日");
        assert_eq!(format_number(sun, "[$-zh-CN]mmmm", false).text, "三月");
        assert_eq!(
            format_number(sun + 1.0, "yyyy-mm-dd aaaa", false).text,
            "2026-03-16 星期一"
        );

        // AM/PM and 上午/下午
        let afternoon = sun + 14.5 / 24.0; // 14:30:00
        assert_eq!(
            format_number(afternoon, "h:mm AM/PM", false).text,
            "2:30 PM"
        );
        assert_eq!(
            format_number(afternoon, "上午/下午 h:mm", false).text,
            "下午 2:30"
        );
        let morning = sun + 9.25 / 24.0; // 09:15:00
        assert_eq!(
            format_number(morning, "上午/下午 h:mm", false).text,
            "上午 9:15"
        );

        // Elapsed time and fractional seconds
        let t = (3661.256) / 86_400.0; // 1:01:01.256
        assert_eq!(format_number(t, "[h]:mm:ss.000", false).text, "1:01:01.256");
        assert_eq!(format_number(t, "[m]:ss.00", false).text, "61:01.26");
        assert_eq!(format_number(t, "[s].0", false).text, "3661.3");
    }

    #[test]
    fn test_all_color_tags_and_conditions() {
        let named = [
            ("[Black]0", Rgba::rgb(0x00, 0x00, 0x00)),
            ("[Blue]0", Rgba::rgb(0x00, 0x00, 0xFF)),
            ("[Cyan]0", Rgba::rgb(0x00, 0xFF, 0xFF)),
            ("[Green]0", Rgba::rgb(0x00, 0x80, 0x00)),
            ("[Magenta]0", Rgba::rgb(0xFF, 0x00, 0xFF)),
            ("[Red]0", Rgba::rgb(0xFF, 0x00, 0x00)),
            ("[White]0", Rgba::rgb(0xFF, 0xFF, 0xFF)),
            ("[Yellow]0", Rgba::rgb(0xFF, 0xFF, 0x00)),
        ];
        for (pat, expected) in named {
            assert_eq!(format_number(1.0, pat, false).color, Some(expected));
        }

        // Verify all 56 indexed colors resolve cleanly
        for idx in 1..=56 {
            let pat = format!("[Color{idx}]0");
            let res = format_number(42.0, &pat, false);
            let (r, g, b) = EXCEL_COLOR_PALETTE_56[idx - 1];
            assert_eq!(res.color, Some(Rgba::rgb(r, g, b)));
            assert_eq!(res.text, "42");
        }

        // Conditional comparisons
        let fmt = "[Color10][>100]0;[Color3][=0]\"Zero\";[Color46][<>0]0.0";
        let hi = format_number(120.0, fmt, false);
        assert_eq!(hi.text, "120");
        assert_eq!(hi.color, Some(Rgba::rgb(0x00, 0x80, 0x00)));
        let z = format_number(0.0, fmt, false);
        assert_eq!(z.text, "Zero");
        assert_eq!(z.color, Some(Rgba::rgb(0xFF, 0x00, 0x00)));
        let other = format_number(50.0, fmt, false);
        assert_eq!(other.text, "50.0");
        assert_eq!(other.color, Some(Rgba::rgb(0xFF, 0x66, 0x00)));
    }

    #[test]
    fn test_accounting_repeating_fill_and_width_adaptive_general() {
        // Built-in 44 accounting format: `_ $* #,##0.00_ `
        let padded = format_number_for_width(1234.5, "_ $* #,##0.00_ ", false, Some(15));
        assert_eq!(padded.text.chars().count(), 15);
        assert!(padded.text.starts_with(" $"));
        assert!(padded.text.ends_with("1,234.50 "));
        assert!(padded.text.contains("   "));

        // Default unmeasured accounting separates currency and number
        let default_acc = format_number(1234.5, "_ $* #,##0.00_ ", false);
        assert_eq!(default_acc.text, " $ 1,234.50 ");

        // Width-adaptive General rounding
        assert_eq!(format_general_for_width(12.3456789, 6), "12.346");
        assert_eq!(format_general_for_width(12.3456789, 4), "12.3");
        assert_eq!(format_general_for_width(123_456_789.0, 7), "1.2E+08");
        assert_eq!(format_general_for_width(123_456_789.0, 3), "###");

        // Through format_number_for_width with General
        let g = format_number_for_width(std::f64::consts::PI, "General", false, Some(5));
        assert_eq!(g.text, "3.142");
    }
}
