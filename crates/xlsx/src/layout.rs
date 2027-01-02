//! Calibrated Column Width & Row Height Engines, Cell Text Layout (overflow, `"####"`,
//! wrap, shrinkToFit, rotation, indent), and Strict Border Conflict Resolution.

use crate::fenwick::{DimensionIndex, MAX_EXCEL_COLS, MAX_EXCEL_ROWS};
use crate::model::{
    BorderStyleKind, COMPACT_KIND_SHARED_STRING, CellCoord, CellRange, CellRawValue, DrawingAnchor,
    HorizontalAlign, RichRun, SheetFormatPr, VerticalAlign, Workbook, Worksheet,
};
use crate::numfmt::format_cell_value;
use crate::style::{
    ResolvedBorderSide, ResolvedCellStyle, apply_conditional_formatting, resolve_cell_style,
    resolve_color,
};
use oxpage_font::{FontManager, is_cjk_char, is_cjk_family_name};
use oxpage_model::{Affine2D, Rgba, emu_to_pt};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// SpreadsheetML maximum row height cap in points (OOXML §18.3.1.73).
pub const MAX_ROW_HEIGHT_PT: f64 = 409.5;

/// Empirically calibrated Windows 150% DPI default matching SpreadsheetML fixtures.
pub const DEFAULT_DPI: f64 = 144.0;

/// Calibrated SpreadsheetML horizontal indent width per indent level (points).
pub const INDENT_STEP_PT: f64 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayoutMode {
    Screen { dpi: f64 },
    Print { dpi: f64 },
}

/// Calibratable column width & grid layout configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnWidthConfig {
    pub mode: LayoutMode,
    pub dpi: f64,
    pub padding_px: f64,
    pub scale_factor: f64,
    pub fallback_font_name: String,
    pub fallback_font_size_pt: f64,
}

impl Default for ColumnWidthConfig {
    fn default() -> Self {
        Self::screen_144()
    }
}

impl ColumnWidthConfig {
    /// 96 DPI (100% scale) screen mode.
    pub fn screen_96() -> Self {
        Self {
            mode: LayoutMode::Screen { dpi: 96.0 },
            dpi: 96.0,
            padding_px: 5.0,
            scale_factor: 1.0,
            fallback_font_name: "宋体".to_string(),
            fallback_font_size_pt: 11.0,
        }
    }

    /// 144 DPI (150% Windows host scale) screen mode.
    pub fn screen_144() -> Self {
        Self {
            mode: LayoutMode::Screen { dpi: DEFAULT_DPI },
            dpi: DEFAULT_DPI,
            padding_px: 5.0 * (DEFAULT_DPI / 96.0),
            scale_factor: 1.0,
            fallback_font_name: "宋体".to_string(),
            fallback_font_size_pt: 11.0,
        }
    }

    /// Print layout mode in points (using calibrated 144 DPI MDW quantization).
    pub fn print_mode() -> Self {
        Self {
            mode: LayoutMode::Print { dpi: DEFAULT_DPI },
            dpi: DEFAULT_DPI,
            padding_px: 5.0 * (DEFAULT_DPI / 96.0),
            scale_factor: 1.0,
            fallback_font_name: "宋体".to_string(),
            fallback_font_size_pt: 11.0,
        }
    }
}

/// Compute Maximum Digit Width in device pixels (empirically calibrated against 750 SpreadsheetML points):
/// `mdw_px = (loaded_font.max_digit_width_pt(size_pt) * dpi / 72.0).round().max(1.0)`
pub fn compute_mdw_px(font_name: &str, size_pt: f64, dpi: f64, fonts: &mut FontManager) -> f64 {
    let prefer_cjk = is_cjk_family_name(font_name);
    let loaded = fonts.resolve(font_name, false, false, prefer_cjk);
    (loaded.max_digit_width_pt(size_pt) * dpi / 72.0)
        .round()
        .max(1.0)
}

/// Convert OOXML `<col width="W">` (which already includes cell padding) to points:
/// `width_px = (xml_width * mdw_px).round()`, `width_pt = width_px * (72.0 / dpi)`.
pub fn xml_col_width_to_pt(xml_width: f64, mdw_px: f64, cfg: &ColumnWidthConfig) -> f64 {
    if !xml_width.is_finite() || xml_width <= 0.0 {
        return 0.0;
    }
    let width_px = (xml_width * mdw_px).round();
    width_px * (72.0 / cfg.dpi) * cfg.scale_factor
}

/// Convert a character-count column width (like `baseColWidth`) to points by adding cell padding.
pub fn char_count_col_width_to_pt(chars: f64, mdw_px: f64, cfg: &ColumnWidthConfig) -> f64 {
    if !chars.is_finite() || chars <= 0.0 {
        return 0.0;
    }
    let width_px = if chars < 1.0 {
        (chars * (mdw_px + cfg.padding_px)).round()
    } else {
        (chars * mdw_px).round() + cfg.padding_px.round()
    };
    width_px * (72.0 / cfg.dpi) * cfg.scale_factor
}

/// Compute calibrated single-line row height in points for a font family & size,
/// quantized to 0.5 pt (matching SpreadsheetML 144 DPI = 1 px = 0.5 pt).
fn calibrated_single_line_row_height_pt(
    font_name: &str,
    size_pt: f64,
    scheme: Option<&str>,
) -> f64 {
    let sz = size_pt.clamp(4.0, 72.0);
    // SpreadsheetML (zh-CN) resolves theme minor Calibri (`<scheme val="minor"/>`) to SimSun (14.0 pt at 11pt).
    let is_minor_theme_calibri =
        scheme == Some("minor") && font_name.eq_ignore_ascii_case("Calibri");
    let low_name = font_name.to_ascii_lowercase();
    let raw_pt = if is_minor_theme_calibri {
        sz * 1.285
    } else if low_name.contains("yahei") || font_name.contains("雅黑") {
        sz * 1.32 + 0.8
    } else if low_name == "calibri" {
        sz * 1.28 + 0.3
    } else if low_name == "arial" {
        sz * 1.25
    } else {
        sz * 1.285
    };
    let quantized = (raw_pt * 2.0).round() / 2.0;
    quantized.clamp(4.0, MAX_ROW_HEIGHT_PT)
}

/// Compute the default row height in points for a worksheet from the workbook's Normal font
/// (`styles.fonts[0]`):
/// - Respects explicit `custom_height = true` or explicit non-15.0 `defaultRowHeight` from XML.
/// - Quantizes to `0.5 pt` matching SpreadsheetML 144 DPI: `宋体`/`SimSun`/theme-minor-`Calibri` 11pt
///   -> `14.0 pt`, explicit `Calibri` 11pt -> `14.5 pt`, `Arial` 11pt -> `14.0 pt`.
pub fn compute_default_row_height_pt(wb: &Workbook, ws: &Worksheet) -> f64 {
    let xml_default = ws.format_pr.default_row_height;
    if ws.format_pr.custom_height && xml_default > 0.0 {
        return xml_default.clamp(0.0, MAX_ROW_HEIGHT_PT);
    }
    if xml_default > 0.0 && (xml_default - 15.0).abs() > 1e-6 {
        return xml_default.clamp(0.0, MAX_ROW_HEIGHT_PT);
    }
    let Some(normal_font) = wb.styles.fonts.first() else {
        return 14.0;
    };
    let font_size = if normal_font.size_pt > 0.0 {
        normal_font.size_pt
    } else {
        11.0
    };
    calibrated_single_line_row_height_pt(
        &normal_font.name,
        font_size,
        normal_font.scheme.as_deref(),
    )
}

/// Compute the default column width in points for a worksheet.
pub fn default_col_width_pt(
    format_pr: &SheetFormatPr,
    mdw_px: f64,
    cfg: &ColumnWidthConfig,
) -> f64 {
    if let Some(w) = format_pr.default_col_width {
        xml_col_width_to_pt(w, mdw_px, cfg)
    } else {
        // OOXML §18.3.1.81: default SpreadsheetML standard width for `baseColWidth=8`
        // (`8 * 7 + 8 = 64 px` @ 96 DPI, `8 * 11 + 11 = 99 px = 49.5 pt` @ 144 DPI for 宋体 11pt).
        let base_chars = f64::from(format_pr.base_col_width.max(1));
        let pad_px = (cfg.padding_px * 1.5).round();
        let width_px = (base_chars * mdw_px).round() + pad_px;
        width_px * (72.0 / cfg.dpi) * cfg.scale_factor
    }
}

// ============================================================================
// Border Conflict Resolution Engine
// ============================================================================

/// Resolve a shared edge between two adjacent cells:
/// - `first`: top cell's bottom border (or left cell's right border)
/// - `second`: bottom cell's top border (or right cell's left border)
///
/// Priority: `none < hair < dotted < dashDotDot < dashDot < dashed < thin <
/// mediumDashDotDot < slantDashDot < mediumDashDot < mediumDashed < medium < thick < double`.
/// Higher priority wins; on equal non-None priority, `second` (bottom/right cell) wins.
pub fn resolve_shared_border(
    first: ResolvedBorderSide,
    second: ResolvedBorderSide,
) -> ResolvedBorderSide {
    let p1 = first.style.priority();
    let p2 = second.style.priority();
    if p1 == 0 && p2 == 0 {
        return ResolvedBorderSide::default();
    }
    if p2 >= p1 { second } else { first }
}

/// Map a `BorderStyleKind` to `(stroke_width_pt, dash_pattern_pt, is_double)`.
/// Calibrated to SpreadsheetML 600 DPI PDF vector border weights (`Thin` = 8 dots = `0.96 pt`).
pub fn border_stroke_spec(style: BorderStyleKind) -> (f64, Vec<f64>, bool) {
    match style {
        BorderStyleKind::None => (0.0, Vec::new(), false),
        BorderStyleKind::Hair => (0.48, vec![0.9, 0.9], false),
        BorderStyleKind::Dotted => (0.72, vec![1.0, 1.5], false),
        BorderStyleKind::DashDotDot => (0.84, vec![4.0, 1.5, 1.0, 1.5, 1.0, 1.5], false),
        BorderStyleKind::DashDot => (0.84, vec![4.0, 1.5, 1.0, 1.5], false),
        BorderStyleKind::Dashed => (0.84, vec![3.5, 2.0], false),
        BorderStyleKind::Thin => (0.96, Vec::new(), false),
        BorderStyleKind::MediumDashDotDot => (1.44, vec![5.0, 2.0, 1.2, 2.0, 1.2, 2.0], false),
        BorderStyleKind::SlantDashDot => (1.44, vec![5.0, 1.5, 1.5, 1.5], false),
        BorderStyleKind::MediumDashDot => (1.44, vec![5.0, 2.0, 1.2, 2.0], false),
        BorderStyleKind::MediumDashed => (1.44, vec![4.5, 2.2], false),
        BorderStyleKind::Medium => (1.44, Vec::new(), false),
        BorderStyleKind::Thick => (2.16, Vec::new(), false),
        BorderStyleKind::Double => (0.72, Vec::new(), true),
    }
}

// ============================================================================
// AutoFit Row Height & Cell Text Layout
// ============================================================================

/// Wrap a single paragraph into visual lines that fit within `max_width_pt`.
pub fn wrap_paragraph_lines(
    paragraph: &str,
    font_name: &str,
    size_pt: f64,
    bold: bool,
    italic: bool,
    max_width_pt: f64,
    fonts: &mut FontManager,
) -> Vec<(String, f64)> {
    if paragraph.is_empty() {
        return vec![(String::new(), 0.0)];
    }
    let prefer_cjk = is_cjk_family_name(font_name) || paragraph.chars().any(is_cjk_char);
    let loaded = fonts.resolve(font_name, bold, italic, prefer_cjk);
    let limit = max_width_pt.max(size_pt);

    let mut lines: Vec<(String, f64)> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0;

    // Greedy word/CJK break: break on spaces or CJK character boundaries
    let chars: Vec<char> = paragraph.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        // Collect a token: either a single CJK char, a single space, or a run of Latin/digit chars
        let start = i;
        if is_cjk_char(chars[i]) || chars[i].is_whitespace() {
            i += 1;
        } else {
            while i < chars.len() && !is_cjk_char(chars[i]) && !chars[i].is_whitespace() {
                i += 1;
            }
        }
        let token: String = chars[start..i].iter().collect();
        let tok_w = loaded.measure_text_pt(&token, size_pt);

        if cur.is_empty() {
            if tok_w <= limit {
                cur.push_str(&token);
                cur_w = tok_w;
            } else {
                // Hard-break long unbreakable word character-by-character
                for ch in token.chars() {
                    let cw = loaded.glyph_advance_pt(ch, size_pt).1;
                    if !cur.is_empty() && cur_w + cw > limit {
                        lines.push((std::mem::take(&mut cur), cur_w));
                        cur_w = 0.0;
                    }
                    cur.push(ch);
                    cur_w += cw;
                }
            }
        } else if cur_w + tok_w <= limit {
            cur.push_str(&token);
            cur_w += tok_w;
        } else {
            lines.push((cur.trim_end().to_string(), cur_w));
            cur.clear();
            cur_w = 0.0;
            if token.trim().is_empty() {
                continue;
            }
            if tok_w <= limit {
                cur.push_str(&token);
                cur_w = tok_w;
            } else {
                for ch in token.chars() {
                    let cw = loaded.glyph_advance_pt(ch, size_pt).1;
                    if !cur.is_empty() && cur_w + cw > limit {
                        lines.push((std::mem::take(&mut cur), cur_w));
                        cur_w = 0.0;
                    }
                    cur.push(ch);
                    cur_w += cw;
                }
            }
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push((cur, cur_w));
    }
    lines
}

/// Compute AutoFit row height in points for a cell's text, mixed rich-text sizes,
/// line wrapping, newlines, and text rotation (`h * cos + w * sin`), capped at `409.5 pt`.
pub fn compute_autofit_row_height_pt(
    text: &str,
    rich_runs: Option<&[RichRun]>,
    style: &ResolvedCellStyle,
    cell_w_pt: f64,
    fonts: &mut FontManager,
) -> f64 {
    let max_font_pt = rich_runs
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r.font_size_pt)
                .fold(style.font_size_pt, f64::max)
        })
        .unwrap_or(style.font_size_pt)
        .max(4.0);

    let prefer_cjk = is_cjk_family_name(&style.font_name) || text.chars().any(is_cjk_char);
    let loaded = fonts.resolve(&style.font_name, style.bold, style.italic, prefer_cjk);
    let line_h = calibrated_single_line_row_height_pt(&style.font_name, max_font_pt, None);

    if text.is_empty() {
        return line_h.min(MAX_ROW_HEIGHT_PT);
    }

    let indent_pt = f64::from(style.alignment.indent) * INDENT_STEP_PT;
    let avail_w = (cell_w_pt - 4.0 - indent_pt).max(max_font_pt);

    // Vertical stacked text (`textRotation == 255`)
    if style.alignment.text_rotation == 255 {
        let char_cnt = text
            .chars()
            .filter(|c| *c != '\r' && *c != '\n')
            .count()
            .max(1);
        return ((char_cnt as f64) * line_h + 2.0).min(MAX_ROW_HEIGHT_PT);
    }

    // Rotated text (`-90..=90`, non-zero)
    if style.alignment.text_rotation != 0 {
        let rad = f64::from(style.alignment.text_rotation).abs().to_radians();
        let mut max_line_w = 0.0_f64;
        let mut num_lines = 0usize;
        for para in text.split('\n') {
            let p = para.trim_end_matches('\r');
            let w = loaded.measure_text_pt(p, max_font_pt);
            max_line_w = max_line_w.max(w);
            num_lines += 1;
        }
        let block_h = (num_lines.max(1) as f64) * line_h;
        let rot_h = block_h * rad.cos() + max_line_w * rad.sin() + 2.0;
        return ((rot_h * 2.0).round() / 2.0).min(MAX_ROW_HEIGHT_PT);
    }

    // Non-wrapped cells do NOT expand vertically for embedded `\n` in SpreadsheetML / Excel
    if !style.alignment.wrap_text {
        return line_h.min(MAX_ROW_HEIGHT_PT);
    }

    // Per-run rich-text wrapping: measure each run with its own font/size so a single large run
    // only inflates the line(s) it occupies rather than every wrapped line in the cell!
    if let Some(runs) = rich_runs
        && !runs.is_empty()
    {
        let mut total_h = 0.0_f64;
        let mut cur_w = 0.0_f64;
        let mut cur_line_h = 0.0_f64;
        let limit = avail_w.max(8.0);

        for run in runs {
            let r_font = run.font_name.as_deref().unwrap_or(&style.font_name);
            let r_size = run.font_size_pt.unwrap_or(style.font_size_pt).max(4.0);
            let r_bold = run.bold.unwrap_or(style.bold);
            let r_italic = run.italic.unwrap_or(style.italic);
            let r_prefer_cjk = is_cjk_family_name(r_font) || run.text.chars().any(is_cjk_char);
            let r_loaded = fonts.resolve(r_font, r_bold, r_italic, r_prefer_cjk);
            let r_line_h = calibrated_single_line_row_height_pt(r_font, r_size, None);

            let chars: Vec<char> = run.text.chars().collect();
            let mut i = 0usize;
            while i < chars.len() {
                if chars[i] == '\r' {
                    i += 1;
                    continue;
                }
                if chars[i] == '\n' {
                    total_h += if cur_line_h > 0.0 {
                        cur_line_h
                    } else {
                        r_line_h
                    };
                    cur_w = 0.0;
                    cur_line_h = 0.0;
                    i += 1;
                    continue;
                }
                let start = i;
                if is_cjk_char(chars[i]) || chars[i].is_whitespace() {
                    i += 1;
                } else {
                    while i < chars.len()
                        && !is_cjk_char(chars[i])
                        && !chars[i].is_whitespace()
                        && chars[i] != '\n'
                        && chars[i] != '\r'
                    {
                        i += 1;
                    }
                }
                let tok: String = chars[start..i].iter().collect();
                let tok_w = r_loaded.measure_text_pt(&tok, r_size);
                if cur_w > 0.0 && cur_w + tok_w > limit {
                    total_h += cur_line_h.max(r_line_h);
                    cur_w = 0.0;
                    cur_line_h = 0.0;
                    if tok.trim().is_empty() {
                        continue;
                    }
                }
                cur_w += tok_w;
                cur_line_h = cur_line_h.max(r_line_h);
            }
        }
        if cur_line_h > 0.0 || total_h == 0.0 {
            total_h += cur_line_h.max(calibrated_single_line_row_height_pt(
                &style.font_name,
                style.font_size_pt.max(4.0),
                None,
            ));
        }
        return ((total_h * 2.0).round() / 2.0).min(MAX_ROW_HEIGHT_PT);
    }

    let mut total_lines = 0usize;
    for para in text.split('\n') {
        let p = para.trim_end_matches('\r');
        let wrapped = wrap_paragraph_lines(
            p,
            &style.font_name,
            max_font_pt,
            style.bold,
            style.italic,
            avail_w,
            fonts,
        );
        total_lines += wrapped.len();
    }

    let total_h = (total_lines.max(1) as f64) * line_h;
    ((total_h * 2.0).round() / 2.0).min(MAX_ROW_HEIGHT_PT)
}

#[derive(Debug, Clone)]
pub struct PlacedTextLine {
    pub text: String,
    pub x_pt: f64,
    pub y_baseline_pt: f64,
    pub width_pt: f64,
    pub size_pt: f64,
    pub transform: Affine2D,
    /// Optional per-run overrides for rich-text cells (`None` inherits cell style).
    pub font_name: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub color: Option<Rgba>,
    /// Visual line index within the cell (`0`-based), used for per-font vertical spacing.
    pub line_idx: usize,
}

/// Lay out a rich-text cell (`RichRun`s) with per-run font, size, bold, italic, color,
/// and word/CJK wrapping aligned on a shared per-line baseline.
#[allow(clippy::too_many_arguments)]
pub fn layout_cell_rich_text(
    runs: &[RichRun],
    wb: &Workbook,
    style: &ResolvedCellStyle,
    cell_rect: [f64; 4],
    fonts: &mut FontManager,
) -> CellTextLayout {
    let [cx, cy, cw, ch] = cell_rect;
    if runs.is_empty() || cw <= 0.5 || ch <= 0.5 {
        return CellTextLayout {
            lines: Vec::new(),
            clip_x_pt: cx,
            clip_w_pt: cw,
            overflowed_hash: false,
        };
    }

    let indent_pt = f64::from(style.alignment.indent) * INDENT_STEP_PT;
    let pad_x = (0.45 + style.font_size_pt.max(4.0) * 0.14).max(1.5);
    let avail_w = (cw - pad_x * 2.0 - indent_pt).max(8.0);
    let eff_halign = match style.alignment.horizontal {
        HorizontalAlign::General => HorizontalAlign::Left,
        other => other,
    };

    #[derive(Clone)]
    struct RichSpan {
        text: String,
        font_name: String,
        size_pt: f64,
        bold: bool,
        italic: bool,
        color: Rgba,
        width_pt: f64,
        asc_pt: f64,
        desc_pt: f64,
        line_h_pt: f64,
    }

    let mut visual_lines: Vec<Vec<RichSpan>> = Vec::new();
    let mut cur_line: Vec<RichSpan> = Vec::new();
    let mut cur_w = 0.0_f64;

    let push_span = |line: &mut Vec<RichSpan>, span: RichSpan| {
        if let Some(last) = line.last_mut()
            && last.font_name == span.font_name
            && (last.size_pt - span.size_pt).abs() < 1e-4
            && last.bold == span.bold
            && last.italic == span.italic
            && last.color == span.color
        {
            last.text.push_str(&span.text);
            last.width_pt += span.width_pt;
        } else {
            line.push(span);
        }
    };

    for run in runs {
        let r_font = run
            .font_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&style.font_name)
            .to_string();
        let r_size = run.font_size_pt.unwrap_or(style.font_size_pt).max(4.0);
        let r_bold = run.bold.unwrap_or(style.bold);
        let r_italic = run.italic.unwrap_or(style.italic);
        let r_color = run
            .color
            .as_ref()
            .and_then(|c| resolve_color(c, &wb.theme, &wb.styles.indexed_colors))
            .unwrap_or(style.font_color);
        let r_prefer_cjk = is_cjk_family_name(&r_font) || run.text.chars().any(is_cjk_char);
        let loaded = fonts.resolve(&r_font, r_bold, r_italic, r_prefer_cjk);
        let upm = f64::from(loaded.units_per_em).max(1.0);
        let asc_pt = (f64::from(loaded.win_ascent) / upm) * r_size;
        let desc_pt = (f64::from(loaded.win_descent) / upm) * r_size;
        let low_r = r_font.to_ascii_lowercase();
        let line_h_pt = if (low_r.contains("yahei") || r_font.contains("雅黑")) && r_size >= 14.0
        {
            (r_size * 1.40 + 0.6).max(asc_pt + desc_pt)
        } else {
            calibrated_single_line_row_height_pt(&r_font, r_size, None).max(asc_pt + desc_pt)
        };

        let chars: Vec<char> = run.text.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            if chars[i] == '\r' {
                i += 1;
                continue;
            }
            if chars[i] == '\n' {
                visual_lines.push(std::mem::take(&mut cur_line));
                cur_w = 0.0;
                i += 1;
                continue;
            }
            let start = i;
            if is_cjk_char(chars[i]) || chars[i].is_whitespace() {
                i += 1;
            } else {
                while i < chars.len()
                    && !is_cjk_char(chars[i])
                    && !chars[i].is_whitespace()
                    && chars[i] != '\n'
                    && chars[i] != '\r'
                {
                    i += 1;
                }
            }
            let tok: String = chars[start..i].iter().collect();
            let tok_w = loaded.measure_text_pt(&tok, r_size);

            if style.alignment.wrap_text && cur_w > 0.0 && cur_w + tok_w > avail_w {
                visual_lines.push(std::mem::take(&mut cur_line));
                cur_w = 0.0;
                if tok.trim().is_empty() {
                    continue;
                }
            }
            if style.alignment.wrap_text && cur_w == 0.0 && tok_w > avail_w {
                for ch in tok.chars() {
                    let ch_s = ch.to_string();
                    let cw_ch = loaded.glyph_advance_pt(ch, r_size).1;
                    if cur_w > 0.0 && cur_w + cw_ch > avail_w {
                        visual_lines.push(std::mem::take(&mut cur_line));
                        cur_w = 0.0;
                    }
                    push_span(
                        &mut cur_line,
                        RichSpan {
                            text: ch_s,
                            font_name: r_font.clone(),
                            size_pt: r_size,
                            bold: r_bold,
                            italic: r_italic,
                            color: r_color,
                            width_pt: cw_ch,
                            asc_pt,
                            desc_pt,
                            line_h_pt,
                        },
                    );
                    cur_w += cw_ch;
                }
                continue;
            }
            push_span(
                &mut cur_line,
                RichSpan {
                    text: tok,
                    font_name: r_font.clone(),
                    size_pt: r_size,
                    bold: r_bold,
                    italic: r_italic,
                    color: r_color,
                    width_pt: tok_w,
                    asc_pt,
                    desc_pt,
                    line_h_pt,
                },
            );
            cur_w += tok_w;
        }
    }
    if !cur_line.is_empty() || visual_lines.is_empty() {
        visual_lines.push(cur_line);
    }

    let default_line_h =
        calibrated_single_line_row_height_pt(&style.font_name, style.font_size_pt.max(4.0), None);
    let line_metrics: Vec<(f64, f64, f64)> = visual_lines
        .iter()
        .map(|spans| {
            if spans.is_empty() {
                (0.0, default_line_h, default_line_h * 0.8)
            } else {
                let lw: f64 = spans.iter().map(|s| s.width_pt).sum();
                let lh = spans
                    .iter()
                    .map(|s| s.line_h_pt)
                    .fold(0.0_f64, f64::max)
                    .max(4.0);
                let max_desc = spans.iter().map(|s| s.desc_pt).fold(0.0_f64, f64::max);
                let max_asc = spans.iter().map(|s| s.asc_pt).fold(0.0_f64, f64::max);
                let base_in = (lh - (max_desc + 0.45)).max(max_asc);
                (lw, lh, base_in)
            }
        })
        .collect();

    let total_h: f64 = line_metrics.iter().map(|m| m.1).sum();
    let mut y_cur = compute_vertical_start(cy, ch, total_h, style.alignment.vertical);
    let mut placed = Vec::new();

    for (line_idx, (spans, &(lw, lh, base_in))) in visual_lines
        .into_iter()
        .zip(line_metrics.iter())
        .enumerate()
    {
        let mut x_cur = match eff_halign {
            HorizontalAlign::Right => cx + cw - pad_x - indent_pt - lw,
            HorizontalAlign::Center | HorizontalAlign::CenterContinuous => cx + (cw - lw) * 0.5,
            _ => cx + pad_x + indent_pt,
        };
        let y_base = y_cur + base_in;
        for sp in spans {
            placed.push(PlacedTextLine {
                text: sp.text,
                x_pt: x_cur,
                y_baseline_pt: y_base,
                width_pt: sp.width_pt,
                size_pt: sp.size_pt,
                transform: Affine2D::identity(),
                font_name: Some(sp.font_name),
                bold: Some(sp.bold),
                italic: Some(sp.italic),
                color: Some(sp.color),
                line_idx,
            });
            x_cur += sp.width_pt;
        }
        y_cur += lh;
    }

    CellTextLayout {
        lines: placed,
        clip_x_pt: cx,
        clip_w_pt: cw,
        overflowed_hash: false,
    }
}

#[derive(Debug, Clone)]
pub struct CellTextLayout {
    pub lines: Vec<PlacedTextLine>,
    pub clip_x_pt: f64,
    pub clip_w_pt: f64,
    pub overflowed_hash: bool,
}

/// Lay out a cell's formatted text inside `rect = [x, y, w, h]`, supporting:
/// - Horizontal/Vertical alignments (`General`, `Left`, `Center`, `Right`, `Justify`, `Distributed`, `CenterContinuous`)
/// - `wrapText`, `shrinkToFit`, `indent`, `textRotation` (`-90..=90` and `255` vertical)
/// - Numeric overflow -> `"####..."` when formatted number exceeds cell width
/// - Text overflow across adjacent empty non-merged cells (stopping at non-empty or merged cells)
#[allow(clippy::too_many_arguments)]
pub fn layout_cell_text(
    text: &str,
    raw_val: &CellRawValue,
    is_numeric_fmt: bool,
    style: &ResolvedCellStyle,
    coord: CellCoord,
    cell_rect: [f64; 4],
    grid: &SheetGridLayout,
    ws: &Worksheet,
    fonts: &mut FontManager,
) -> CellTextLayout {
    let [cx, cy, cw, ch] = cell_rect;
    if text.is_empty() || cw <= 0.5 || ch <= 0.5 {
        return CellTextLayout {
            lines: Vec::new(),
            clip_x_pt: cx,
            clip_w_pt: cw,
            overflowed_hash: false,
        };
    }

    let eff_halign = match style.alignment.horizontal {
        HorizontalAlign::General => match raw_val {
            CellRawValue::Number(_) => HorizontalAlign::Right,
            CellRawValue::Bool(_) | CellRawValue::Error(_) => HorizontalAlign::Center,
            _ => HorizontalAlign::Left,
        },
        other => other,
    };

    let mut font_size = style.font_size_pt.max(4.0);
    let prefer_cjk = is_cjk_family_name(&style.font_name) || text.chars().any(is_cjk_char);
    let loaded = fonts.resolve(&style.font_name, style.bold, style.italic, prefer_cjk);
    let indent_pt = f64::from(style.alignment.indent) * INDENT_STEP_PT;
    let pad_x = (0.45 + font_size * 0.14).max(1.5);
    let avail_w = (cw - pad_x * 2.0 - indent_pt).max(1.0);

    // Handle `shrinkToFit` (when not wrapped)
    if style.alignment.shrink_to_fit && !style.alignment.wrap_text {
        let single_w = loaded.measure_text_pt(text, font_size);
        if single_w > avail_w && single_w > 0.0 {
            font_size = (font_size * (avail_w / single_w)).clamp(4.0, font_size);
        }
    }

    // Handle numeric overflow -> "####..." when unwrapped, unshrunk, and unrotated
    if is_numeric_fmt
        && matches!(raw_val, CellRawValue::Number(_))
        && !style.alignment.wrap_text
        && !style.alignment.shrink_to_fit
        && style.alignment.text_rotation == 0
    {
        let single_w = loaded.measure_text_pt(text, font_size);
        if single_w > cw - 2.0 {
            let hash_w = loaded.glyph_advance_pt('#', font_size).1.max(3.0);
            let count = ((cw - 2.0) / hash_w).floor().max(1.0) as usize;
            let hashes = "#".repeat(count);
            let hw = loaded.measure_text_pt(&hashes, font_size);
            let upm = f64::from(loaded.units_per_em).max(1.0);
            let win_asc_pt = (f64::from(loaded.win_ascent) / upm) * font_size;
            let win_desc_pt = (f64::from(loaded.win_descent) / upm) * font_size;
            let hash_line_h =
                calibrated_single_line_row_height_pt(&style.font_name, font_size, None)
                    .max(win_asc_pt + win_desc_pt);
            let baseline_in_line = (hash_line_h - (win_desc_pt + 0.45)).max(win_asc_pt);
            let y_base = compute_vertical_start(cy, ch, hash_line_h, style.alignment.vertical)
                + baseline_in_line;
            return CellTextLayout {
                lines: vec![PlacedTextLine {
                    text: hashes,
                    x_pt: cx + 1.0,
                    y_baseline_pt: y_base,
                    width_pt: hw,
                    size_pt: font_size,
                    transform: Affine2D::identity(),
                    font_name: None,
                    bold: None,
                    italic: None,
                    color: None,
                    line_idx: 0,
                }],
                clip_x_pt: cx,
                clip_w_pt: cw,
                overflowed_hash: true,
            };
        }
    }

    // Compute horizontal clip box accounting for overflow across adjacent empty non-merged cells
    let mut clip_left = cx;
    let mut clip_right = cx + cw;
    let is_merged = grid.merge_by_master.contains_key(&coord);
    let can_overflow = !style.alignment.wrap_text
        && !style.alignment.shrink_to_fit
        && style.alignment.text_rotation == 0
        && !is_merged;

    if can_overflow && eff_halign == HorizontalAlign::CenterContinuous {
        // CenterContinuous spans right across empty cells that also have CenterContinuous or empty
        let mut c = coord.col + 1;
        while c < grid.used_cols.saturating_add(16) && (c as usize) < grid.col_index.len() {
            let next_c = CellCoord::new(coord.row, c);
            if grid.is_cell_occupied_or_merged(ws, next_c) {
                break;
            }
            clip_right += grid.col_index.size_of(c as usize);
            c += 1;
        }
    } else if can_overflow {
        let raw_w = loaded.measure_text_pt(text, font_size);
        if raw_w > avail_w {
            let extra_needed = raw_w - avail_w;
            match eff_halign {
                HorizontalAlign::Left => {
                    let mut rem = extra_needed;
                    let mut c = coord.col + 1;
                    while rem > 0.0 && (c as usize) < grid.col_index.len() {
                        let nc = CellCoord::new(coord.row, c);
                        if grid.is_cell_occupied_or_merged(ws, nc) {
                            break;
                        }
                        let w = grid.col_index.size_of(c as usize);
                        clip_right += w;
                        rem -= w;
                        c += 1;
                    }
                }
                HorizontalAlign::Right => {
                    let mut rem = extra_needed;
                    let mut c = coord.col;
                    while rem > 0.0 && c > 0 {
                        c -= 1;
                        let nc = CellCoord::new(coord.row, c);
                        if grid.is_cell_occupied_or_merged(ws, nc) {
                            break;
                        }
                        let w = grid.col_index.size_of(c as usize);
                        clip_left -= w;
                        rem -= w;
                    }
                }
                HorizontalAlign::Center => {
                    let half = extra_needed * 0.5;
                    let mut rem_r = half;
                    let mut cr = coord.col + 1;
                    while rem_r > 0.0 && (cr as usize) < grid.col_index.len() {
                        let nc = CellCoord::new(coord.row, cr);
                        if grid.is_cell_occupied_or_merged(ws, nc) {
                            break;
                        }
                        let w = grid.col_index.size_of(cr as usize);
                        clip_right += w;
                        rem_r -= w;
                        cr += 1;
                    }
                    let mut rem_l = half;
                    let mut cl = coord.col;
                    while rem_l > 0.0 && cl > 0 {
                        cl -= 1;
                        let nc = CellCoord::new(coord.row, cl);
                        if grid.is_cell_occupied_or_merged(ws, nc) {
                            break;
                        }
                        let w = grid.col_index.size_of(cl as usize);
                        clip_left -= w;
                        rem_l -= w;
                    }
                }
                _ => {}
            }
        }
    }

    let upm = f64::from(loaded.units_per_em).max(1.0);
    let win_asc_pt = (f64::from(loaded.win_ascent) / upm) * font_size;
    let win_desc_pt = (f64::from(loaded.win_descent) / upm) * font_size;
    let line_h = calibrated_single_line_row_height_pt(&style.font_name, font_size, None)
        .max(win_asc_pt + win_desc_pt);
    let baseline_in_line = (line_h - (win_desc_pt + 0.45)).max(win_asc_pt);

    // Vertical stacked text (`textRotation == 255`)
    if style.alignment.text_rotation == 255 {
        let chars: Vec<char> = text.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        let total_h = (chars.len() as f64) * line_h;
        let y0 = compute_vertical_start(cy, ch, total_h, style.alignment.vertical);
        let mut lines = Vec::with_capacity(chars.len());
        for (i, ch_val) in chars.into_iter().enumerate() {
            let s = ch_val.to_string();
            let w = loaded.glyph_advance_pt(ch_val, font_size).1;
            let x = cx + (cw - w) * 0.5;
            lines.push(PlacedTextLine {
                text: s,
                x_pt: x,
                y_baseline_pt: y0 + (i as f64) * line_h + baseline_in_line,
                width_pt: w,
                size_pt: font_size,
                transform: Affine2D::identity(),
                font_name: None,
                bold: None,
                italic: None,
                color: None,
                line_idx: i,
            });
        }
        return CellTextLayout {
            lines,
            clip_x_pt: cx,
            clip_w_pt: cw,
            overflowed_hash: false,
        };
    }

    // Build visual lines
    let mut raw_lines: Vec<(String, f64)> = Vec::new();
    for para in text.split('\n') {
        let p = para.trim_end_matches('\r');
        if style.alignment.wrap_text {
            raw_lines.extend(wrap_paragraph_lines(
                p,
                &style.font_name,
                font_size,
                style.bold,
                style.italic,
                avail_w,
                fonts,
            ));
        } else {
            let w = loaded.measure_text_pt(p, font_size);
            raw_lines.push((p.to_string(), w));
        }
    }

    let line_count = raw_lines.len();
    let total_h = (line_count as f64) * line_h;
    let y0 = compute_vertical_start(cy, ch, total_h, style.alignment.vertical);
    let distributed_step = if matches!(
        style.alignment.vertical,
        VerticalAlign::Justify | VerticalAlign::Distributed
    ) && line_count > 1
        && ch > total_h
    {
        let first_base = cy + 0.8 + baseline_in_line;
        let last_base = cy + ch - (line_h - baseline_in_line);
        Some((
            first_base,
            (last_base - first_base) / ((line_count - 1) as f64),
        ))
    } else {
        None
    };
    let span_x = if eff_halign == HorizontalAlign::CenterContinuous {
        clip_left
    } else {
        cx
    };
    let span_w = if eff_halign == HorizontalAlign::CenterContinuous {
        clip_right - clip_left
    } else {
        cw
    };

    // Rotated text (`-90..=90`, non-zero): anchor inside the slanted cell parallelogram so
    // the full rotated string runs cleanly parallel to the slanted edges without clipping.
    if style.alignment.text_rotation != 0 {
        let deg = f64::from(style.alignment.text_rotation);
        let rad = deg.abs().to_radians();
        let max_w = raw_lines.iter().map(|(_, w)| *w).fold(0.0_f64, f64::max);
        let slant_dx = if deg.abs() < 89.0 {
            (ch / rad.tan()).min(300.0)
        } else {
            0.0
        };
        let (pivot_x, pivot_y) = if deg >= 89.0 {
            (cx + cw - pad_x - win_desc_pt, cy + ch - pad_x)
        } else if deg <= -89.0 {
            (cx + pad_x + win_asc_pt, cy + pad_x)
        } else if deg > 0.0 {
            // Bottom-left inside the up-right slanted parallelogram
            let px = cx + pad_x + (win_asc_pt * 0.95 / rad.tan()).min(cw * 0.55);
            let py = cy + ch - (line_h - baseline_in_line);
            (px, py)
        } else {
            // Top-left running parallel to the right down-slanted edge `(cx+cw-slant_dx, cy) -> (cx+cw, cy+ch)`
            let px = cx + cw - slant_dx - win_asc_pt * 0.25 / rad.sin().max(0.25);
            let py = cy + baseline_in_line * rad.cos() + 0.6;
            (px, py)
        };
        let rot_transform = Affine2D::around_center(pivot_x, pivot_y, -deg, false, false);
        let mut placed = Vec::with_capacity(line_count);
        for (i, (line_str, line_w)) in raw_lines.into_iter().enumerate() {
            placed.push(PlacedTextLine {
                text: line_str,
                x_pt: pivot_x,
                y_baseline_pt: pivot_y + (i as f64) * line_h,
                width_pt: line_w,
                size_pt: font_size,
                transform: rot_transform,
                font_name: None,
                bold: None,
                italic: None,
                color: None,
                line_idx: i,
            });
        }
        // Allow slanted rotated text to extend horizontally along the slanted parallelogram
        let clip_x = if deg < 0.0 && deg > -89.0 {
            (cx - slant_dx - 16.0).max(0.0)
        } else {
            cx
        };
        let ext_right = if deg > 0.0 && deg < 89.0 {
            (max_w * rad.cos() + slant_dx).min(max_w + cw * 2.5)
        } else {
            0.0
        };
        let clip_w = (cx + cw + ext_right - clip_x).max(cw);
        return CellTextLayout {
            lines: placed,
            clip_x_pt: clip_x,
            clip_w_pt: clip_w,
            overflowed_hash: false,
        };
    }

    let mut placed = Vec::with_capacity(line_count);
    for (i, (line_str, line_w)) in raw_lines.into_iter().enumerate() {
        let x = match eff_halign {
            HorizontalAlign::Right => span_x + span_w - pad_x - indent_pt - line_w,
            HorizontalAlign::Center | HorizontalAlign::CenterContinuous => {
                span_x + (span_w - line_w) * 0.5
            }
            HorizontalAlign::Left
            | HorizontalAlign::General
            | HorizontalAlign::Justify
            | HorizontalAlign::Distributed
            | HorizontalAlign::Fill => span_x + pad_x + indent_pt,
        };
        let y_baseline = if let Some((first_base, step)) = distributed_step {
            first_base + (i as f64) * step
        } else {
            y0 + (i as f64) * line_h + baseline_in_line
        };
        placed.push(PlacedTextLine {
            text: line_str,
            x_pt: x,
            y_baseline_pt: y_baseline,
            width_pt: line_w,
            size_pt: font_size,
            transform: Affine2D::identity(),
            font_name: None,
            bold: None,
            italic: None,
            color: None,
            line_idx: i,
        });
    }

    CellTextLayout {
        lines: placed,
        clip_x_pt: clip_left,
        clip_w_pt: (clip_right - clip_left).max(0.0),
        overflowed_hash: false,
    }
}

fn compute_vertical_start(cy: f64, ch: f64, content_h: f64, align: VerticalAlign) -> f64 {
    match align {
        VerticalAlign::Top | VerticalAlign::Justify => cy + 0.8,
        VerticalAlign::Center | VerticalAlign::Distributed => cy + (ch - content_h) * 0.5,
        VerticalAlign::Bottom => cy + ch - content_h,
    }
}

// ============================================================================
// Sheet Grid Layout (Fenwick Tree Cols & Rows + Merges + AutoFit)
// ============================================================================

#[derive(Debug, Clone)]
pub struct SheetGridLayout {
    pub col_index: DimensionIndex,
    pub row_index: DimensionIndex,
    pub merge_by_master: HashMap<CellCoord, CellRange>,
    pub merged_slaves: HashSet<CellCoord>,
    pub used_rows: u32,
    pub used_cols: u32,
    pub mdw_px: f64,
    pub config: ColumnWidthConfig,
}

impl SheetGridLayout {
    /// Return a cached `SheetGridLayout` for `(sheet_idx, cfg)` if already built on `ws.cached_grid`,
    /// otherwise build it once and store it in `ws.cached_grid` for `< 1 ms` subsequent lookups.
    pub fn get_or_build(
        wb: &Workbook,
        sheet_idx: usize,
        cfg: &ColumnWidthConfig,
        fonts: &mut FontManager,
    ) -> Arc<Self> {
        if let Some(ws) = wb.sheets.get(sheet_idx) {
            if let Some(cached) = ws.cached_grid.get()
                && cached.config == *cfg
            {
                return cached;
            }
            let built = Arc::new(Self::build(wb, sheet_idx, cfg, fonts));
            ws.cached_grid.set(Arc::clone(&built));
            return built;
        }
        Arc::new(Self::build(wb, sheet_idx, cfg, fonts))
    }

    /// Build a Fenwick-Tree-backed grid layout for worksheet `sheet_idx`.
    pub fn build(
        wb: &Workbook,
        sheet_idx: usize,
        cfg: &ColumnWidthConfig,
        fonts: &mut FontManager,
    ) -> Self {
        let Some(ws) = wb.sheets.get(sheet_idx) else {
            return Self {
                col_index: DimensionIndex::new(1, 48.0),
                row_index: DimensionIndex::new(1, 15.0),
                merge_by_master: HashMap::new(),
                merged_slaves: HashSet::new(),
                used_rows: 0,
                used_cols: 0,
                mdw_px: 7.0,
                config: cfg.clone(),
            };
        };

        // Determine workbook default font (styles.fonts[0] -> fallback)
        let (std_font_name, std_font_size) = wb
            .styles
            .fonts
            .first()
            .map(|f| {
                let n = if f.name.is_empty() {
                    cfg.fallback_font_name.clone()
                } else {
                    f.name.clone()
                };
                let sz = if f.size_pt > 0.0 {
                    f.size_pt
                } else {
                    cfg.fallback_font_size_pt
                };
                (n, sz)
            })
            .unwrap_or_else(|| (cfg.fallback_font_name.clone(), cfg.fallback_font_size_pt));

        let mdw_px = compute_mdw_px(&std_font_name, std_font_size, cfg.dpi, fonts);
        let def_col_pt = default_col_width_pt(&ws.format_pr, mdw_px, cfg);
        let def_row_pt = compute_default_row_height_pt(wb, ws);

        // Determine used grid extent from cells, merges, explicit rows, dimension, and drawings
        let mut max_r: u32 = ws.cells.max_row();
        let mut max_c: u32 = ws.cells.max_col();
        if let Some(dim) = ws.dimension {
            max_r = max_r.max(dim.end.row);
            max_c = max_c.max(dim.end.col);
        }
        for m in &ws.merge_cells {
            max_r = max_r.max(m.end.row);
            max_c = max_c.max(m.end.col);
        }
        for &r in ws.row_meta.keys() {
            max_r = max_r.max(r);
        }
        let est_col_w = def_col_pt.max(12.0);
        let est_row_h = def_row_pt.max(6.0);
        for d in &ws.drawings {
            match d.anchor {
                DrawingAnchor::TwoCell {
                    to_col,
                    to_col_off_emu,
                    to_row,
                    to_row_off_emu,
                    ..
                } => {
                    let end_c = if to_col_off_emu > 0 {
                        to_col
                    } else {
                        to_col.saturating_sub(1)
                    };
                    let end_r = if to_row_off_emu > 0 {
                        to_row
                    } else {
                        to_row.saturating_sub(1)
                    };
                    max_r = max_r.max(end_r);
                    max_c = max_c.max(end_c);
                }
                DrawingAnchor::OneCell {
                    from_col,
                    from_col_off_emu,
                    from_row,
                    from_row_off_emu,
                    cx_emu,
                    cy_emu,
                } => {
                    let extra_c = ((emu_to_pt(from_col_off_emu) + emu_to_pt(cx_emu)) / est_col_w)
                        .ceil()
                        .max(0.0) as u32;
                    let extra_r = ((emu_to_pt(from_row_off_emu) + emu_to_pt(cy_emu)) / est_row_h)
                        .ceil()
                        .max(0.0) as u32;
                    max_r = max_r.max(from_row.saturating_add(extra_r));
                    max_c = max_c.max(from_col.saturating_add(extra_c));
                }
                DrawingAnchor::Absolute {
                    x_emu,
                    y_emu,
                    cx_emu,
                    cy_emu,
                } => {
                    let end_c = ((emu_to_pt(x_emu) + emu_to_pt(cx_emu)) / est_col_w)
                        .ceil()
                        .max(0.0) as u32;
                    let end_r = ((emu_to_pt(y_emu) + emu_to_pt(cy_emu)) / est_row_h)
                        .ceil()
                        .max(0.0) as u32;
                    max_r = max_r.max(end_r);
                    max_c = max_c.max(end_c);
                }
            }
        }

        for group in &ws.sparkline_groups {
            for item in &group.sparklines {
                max_r = max_r.max(item.target_cell.row);
                max_c = max_c.max(item.target_cell.col);
            }
        }

        let has_any_content = !ws.cells.is_empty()
            || !ws.merge_cells.is_empty()
            || !ws.drawings.is_empty()
            || ws.sparkline_groups.iter().any(|g| !g.sparklines.is_empty());
        let mut used_rows = if !has_any_content { 0 } else { max_r + 1 };
        let mut used_cols = if !has_any_content { 0 } else { max_c + 1 };

        // Allocate Fenwick trees covering used range (+ small margin for viewport overflow & anchors)
        let col_cap = ((used_cols as usize) + 32).clamp(64, MAX_EXCEL_COLS);
        let row_cap = ((used_rows as usize) + 64).clamp(128, MAX_EXCEL_ROWS);
        let mut col_index = DimensionIndex::new(col_cap, def_col_pt);
        let mut row_index = DimensionIndex::new(row_cap, def_row_pt);

        // Apply column widths & hidden columns
        for cd in &ws.cols {
            let start = (cd.min as usize).min(col_cap);
            let end = (cd.max as usize).min(col_cap.saturating_sub(1));
            if start > end {
                continue;
            }
            let w_pt = if cd.hidden {
                0.0
            } else if let Some(w) = cd.width {
                xml_col_width_to_pt(w, mdw_px, cfg)
            } else {
                def_col_pt
            };
            for c in start..=end {
                col_index.set_size(c, w_pt);
            }
        }

        // Index merged cells (clamped to active grid bounds and capped against pathological merges)
        const MAX_MERGE_SLAVES_TOTAL: usize = 200_000;
        let mut merge_by_master: HashMap<CellCoord, CellRange> = HashMap::new();
        let mut merged_slaves: HashSet<CellCoord> = HashSet::new();
        let max_r_bound = (row_cap.saturating_sub(1)) as u32;
        let max_c_bound = (col_cap.saturating_sub(1)) as u32;
        for &m in &ws.merge_cells {
            if m.start.row > max_r_bound || m.start.col > max_c_bound {
                continue;
            }
            let end_r = m.end.row.min(max_r_bound);
            let end_c = m.end.col.min(max_c_bound);
            let area = u64::from(end_r - m.start.row + 1)
                .saturating_mul(u64::from(end_c - m.start.col + 1));
            if area > 100_000
                || merged_slaves.len().saturating_add(area as usize) > MAX_MERGE_SLAVES_TOTAL
            {
                continue;
            }
            let clamped = CellRange::new(m.start, CellCoord::new(end_r, end_c));
            merge_by_master.insert(clamped.start, clamped);
            for r in clamped.start.row..=clamped.end.row {
                for c in clamped.start.col..=clamped.end.col {
                    let cc = CellCoord::new(r, c);
                    if cc != clamped.start {
                        merged_slaves.insert(cc);
                    }
                }
            }
        }

        // Apply explicit row heights and hidden rows
        for (&r, rm) in &ws.row_meta {
            if (r as usize) >= row_cap {
                continue;
            }
            if rm.hidden {
                row_index.set_size(r as usize, 0.0);
            } else if let Some(h) = rm.height_pt {
                row_index.set_size(r as usize, h.clamp(0.0, MAX_ROW_HEIGHT_PT));
            }
        }

        // Precompute which style_ids can trigger AutoFit (wrap_text, larger font, or rotation)
        // so 5M plain compact cells skip AutoFit in O(1) without style resolution or formatting.
        let style_needs_autofit: Vec<bool> = wb
            .styles
            .cell_xfs
            .iter()
            .map(|xf| {
                let base_xf = xf
                    .xf_id
                    .and_then(|id| wb.styles.cell_style_xfs.get(id as usize));
                let font_id = match (xf.apply_font, base_xf) {
                    (Some(false), Some(b)) => b.font_id,
                    _ => xf.font_id,
                };
                let font_def = wb.styles.fonts.get(font_id as usize);
                let font_sz = font_def.map(|f| f.size_pt).unwrap_or(std_font_size);
                let diff_font = font_def.is_some_and(|f| {
                    !f.name.is_empty() && !f.name.eq_ignore_ascii_case(&std_font_name)
                });
                let align = match (xf.apply_alignment, base_xf) {
                    (Some(false), Some(b)) => b.alignment.unwrap_or_default(),
                    (_, Some(b)) => xf.alignment.or(b.alignment).unwrap_or_default(),
                    (_, None) => xf.alignment.unwrap_or_default(),
                };
                align.wrap_text
                    || align.text_rotation != 0
                    || font_sz > std_font_size + 0.5
                    || (diff_font && font_sz >= std_font_size - 0.1)
            })
            .collect();
        let has_cf = !ws.conditional_formatting.is_empty();

        // AutoFit pass for compact SoA cells (ultra-fast filter for 1M-row sheets)
        if !ws.cells.compact_chunks().is_empty() {
            let sst_multiline_or_rich: Vec<bool> = wb
                .shared_strings
                .iter()
                .map(|s| s.rich.is_some() || s.plain.contains('\n'))
                .collect();
            for chunk in ws.cells.compact_chunks() {
                for i in 0..chunk.len() {
                    let r = chunk.rows[i];
                    if (r as usize) >= row_cap {
                        continue;
                    }
                    let sid = chunk.style_ids[i] as usize;
                    let kind = chunk.kinds[i];
                    let sst_needs = kind == COMPACT_KIND_SHARED_STRING
                        && sst_multiline_or_rich
                            .get(chunk.payloads[i] as usize)
                            .copied()
                            .unwrap_or(false);
                    let style_needs = style_needs_autofit.get(sid).copied().unwrap_or(false);
                    if !style_needs && !sst_needs && !has_cf {
                        continue;
                    }
                    let meta = ws.row_meta.get(&r);
                    if meta.is_some_and(|m| m.hidden || m.custom_height) {
                        continue;
                    }
                    let c = u32::from(chunk.cols[i]);
                    let coord = CellCoord::new(r, c);
                    // Excel / SpreadsheetML AutoFit row height skips all merged cells (horizontal, vertical, or 2D).
                    if merged_slaves.contains(&coord) || merge_by_master.contains_key(&coord) {
                        continue;
                    }
                    let span_w = col_index.size_of(c as usize);
                    if span_w <= 0.0 {
                        continue;
                    }
                    let mut style = resolve_cell_style(wb, ws, coord, chunk.style_ids[i]);
                    if has_cf {
                        apply_conditional_formatting(wb, sheet_idx, coord, &mut style);
                    }
                    let raw = chunk.raw_value_at(i, ws.cells.compact_inline_arena());
                    let rich_runs = match raw {
                        CellRawValue::SharedString(idx) => {
                            wb.shared_strings.get(idx).and_then(|s| s.rich.as_deref())
                        }
                        _ => None,
                    };
                    let display = format_cell_value(
                        &raw,
                        style.num_fmt_id,
                        &wb.styles.num_fmts,
                        &wb.shared_strings,
                        wb.date1904,
                    )
                    .text;
                    let needs_autofit = style.alignment.wrap_text
                        || style.font_size_pt > std_font_size + 0.5
                        || (!style.font_name.eq_ignore_ascii_case(&std_font_name)
                            && style.font_size_pt >= std_font_size - 0.1)
                        || style.alignment.text_rotation != 0
                        || rich_runs.is_some();
                    if needs_autofit {
                        let h = compute_autofit_row_height_pt(
                            &display, rich_runs, &style, span_w, fonts,
                        );
                        if h > row_index.size_of(r as usize) {
                            row_index.set_size(r as usize, h.min(MAX_ROW_HEIGHT_PT));
                        }
                    }
                }
            }
        }

        // AutoFit row height for rich/side-table rows without explicit `custom_height` and not hidden
        for (&r, row_map) in ws.cells.rows_iter() {
            if (r as usize) >= row_cap {
                continue;
            }
            let meta = ws.row_meta.get(&r);
            if meta.is_some_and(|m| m.hidden || m.custom_height) {
                continue;
            }
            let mut max_h = row_index.size_of(r as usize);
            for (&c, rec) in row_map {
                let coord = CellCoord::new(r, c);
                // Excel / SpreadsheetML AutoFit row height skips all merged cells (horizontal, vertical, or 2D).
                if merged_slaves.contains(&coord) || merge_by_master.contains_key(&coord) {
                    continue;
                }
                let span_w = col_index.size_of(c as usize);
                if span_w <= 0.0 {
                    continue;
                }
                let mut style = resolve_cell_style(wb, ws, coord, rec.style_id);
                if has_cf {
                    apply_conditional_formatting(wb, sheet_idx, coord, &mut style);
                }
                let eff = rec.effective_value();
                let rich_runs = match eff {
                    CellRawValue::SharedString(idx) => {
                        wb.shared_strings.get(*idx).and_then(|s| s.rich.as_deref())
                    }
                    CellRawValue::RichText(runs) => Some(runs.as_slice()),
                    _ => None,
                };
                let lazy_display;
                let text_ref = if !rec.display_text.is_empty() {
                    rec.display_text.as_str()
                } else {
                    lazy_display = format_cell_value(
                        eff,
                        style.num_fmt_id,
                        &wb.styles.num_fmts,
                        &wb.shared_strings,
                        wb.date1904,
                    )
                    .text;
                    lazy_display.as_str()
                };
                let needs_autofit = style.alignment.wrap_text
                    || style.font_size_pt > std_font_size + 0.5
                    || (!style.font_name.eq_ignore_ascii_case(&std_font_name)
                        && style.font_size_pt >= std_font_size - 0.1)
                    || style.alignment.text_rotation != 0
                    || rich_runs.is_some();
                if needs_autofit {
                    let h =
                        compute_autofit_row_height_pt(text_ref, rich_runs, &style, span_w, fonts);
                    if h > max_h {
                        max_h = h;
                    }
                }
            }
            if max_h > row_index.size_of(r as usize) {
                row_index.set_size(r as usize, max_h.min(MAX_ROW_HEIGHT_PT));
            }
        }

        let mut grid = Self {
            col_index,
            row_index,
            merge_by_master,
            merged_slaves,
            used_rows,
            used_cols,
            mdw_px,
            config: cfg.clone(),
        };

        // Refine used_rows / used_cols from exact resolved physical bounds of all drawings/charts
        for d in &ws.drawings {
            let [dx, dy, dw, dh] = grid.resolve_drawing_bounds_pt(&d.anchor);
            let right_x = (dx + dw - 0.5).max(0.0);
            let bottom_y = (dy + dh - 0.5).max(0.0);
            let end_c = (grid.col_index.index_at_offset(right_x) as u32) + 1;
            let end_r = (grid.row_index.index_at_offset(bottom_y) as u32) + 1;
            used_cols = used_cols.max(end_c);
            used_rows = used_rows.max(end_r);
        }
        grid.used_cols = used_cols;
        grid.used_rows = used_rows;
        grid
    }

    pub fn is_cell_occupied_or_merged(&self, ws: &Worksheet, coord: CellCoord) -> bool {
        if self.merge_by_master.contains_key(&coord) || self.merged_slaves.contains(&coord) {
            return true;
        }
        match ws.cells.get_val_fast(coord.row, coord.col) {
            Some(crate::model::CellView::Record(r)) => {
                !r.display_text.is_empty() || !r.is_effectively_empty()
            }
            Some(crate::model::CellView::Compact { raw_value, .. }) => {
                !matches!(raw_value, CellRawValue::Empty)
            }
            None => false,
        }
    }

    /// Return `[x_pt, y_pt, w_pt, h_pt]` for a cell (or its full merged range if master).
    pub fn cell_rect_pt(&self, coord: CellCoord) -> [f64; 4] {
        if let Some(m) = self.merge_by_master.get(&coord) {
            let x = self.col_index.offset_of(m.start.col as usize);
            let y = self.row_index.offset_of(m.start.row as usize);
            let w = self
                .col_index
                .range_size(m.start.col as usize, (m.end.col + 1) as usize);
            let h = self
                .row_index
                .range_size(m.start.row as usize, (m.end.row + 1) as usize);
            [x, y, w, h]
        } else {
            let x = self.col_index.offset_of(coord.col as usize);
            let y = self.row_index.offset_of(coord.row as usize);
            let w = self.col_index.size_of(coord.col as usize);
            let h = self.row_index.size_of(coord.row as usize);
            [x, y, w, h]
        }
    }

    /// Resolve an OOXML drawing anchor (`TwoCell`, `OneCell`, `Absolute`) to `[x, y, w, h]` in points.
    pub fn resolve_drawing_bounds_pt(&self, anchor: &DrawingAnchor) -> [f64; 4] {
        match *anchor {
            DrawingAnchor::TwoCell {
                from_col,
                from_col_off_emu,
                from_row,
                from_row_off_emu,
                to_col,
                to_col_off_emu,
                to_row,
                to_row_off_emu,
            } => {
                let x0 = self.col_index.offset_of(from_col as usize) + emu_to_pt(from_col_off_emu);
                let y0 = self.row_index.offset_of(from_row as usize) + emu_to_pt(from_row_off_emu);
                let x1 = self.col_index.offset_of(to_col as usize) + emu_to_pt(to_col_off_emu);
                let y1 = self.row_index.offset_of(to_row as usize) + emu_to_pt(to_row_off_emu);
                [x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)]
            }
            DrawingAnchor::OneCell {
                from_col,
                from_col_off_emu,
                from_row,
                from_row_off_emu,
                cx_emu,
                cy_emu,
            } => {
                let x0 = self.col_index.offset_of(from_col as usize) + emu_to_pt(from_col_off_emu);
                let y0 = self.row_index.offset_of(from_row as usize) + emu_to_pt(from_row_off_emu);
                [
                    x0,
                    y0,
                    emu_to_pt(cx_emu).max(1.0),
                    emu_to_pt(cy_emu).max(1.0),
                ]
            }
            DrawingAnchor::Absolute {
                x_emu,
                y_emu,
                cx_emu,
                cy_emu,
            } => [
                emu_to_pt(x_emu),
                emu_to_pt(y_emu),
                emu_to_pt(cx_emu).max(1.0),
                emu_to_pt(cy_emu).max(1.0),
            ],
        }
    }
}
