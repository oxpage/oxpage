//! Style inheritance resolver (`cellStyleXfs -> cellXfs -> row/col -> cell`),
//! theme color + tint & indexed color palette, and Conditional Formatting evaluator.

use crate::formula::{FormulaValue, eval_expression, shift_formula_refs};
use crate::model::{
    AlignmentDef, BorderDef, BorderSide, BorderStyleKind, CellCoord, CellRange, CellRawValue,
    CfRuleType, CfvoSpec, ColorSpec, DxfRecord, FillDef, FontDef, ThemePalette, Workbook,
    Worksheet,
};
use crate::numfmt::{format_cell_value, resolve_format_code};
use oxpage_model::{FillStyle, GradientStop, Rgba};

/// Standard 64-entry Excel indexed color palette (§18.8.27).
pub const EXCEL_INDEXED_COLORS: [Rgba; 64] = [
    Rgba::rgb(0x00, 0x00, 0x00), // 0
    Rgba::rgb(0xFF, 0xFF, 0xFF), // 1
    Rgba::rgb(0xFF, 0x00, 0x00), // 2
    Rgba::rgb(0x00, 0xFF, 0x00), // 3
    Rgba::rgb(0x00, 0x00, 0xFF), // 4
    Rgba::rgb(0xFF, 0xFF, 0x00), // 5
    Rgba::rgb(0xFF, 0x00, 0xFF), // 6
    Rgba::rgb(0x00, 0xFF, 0xFF), // 7
    Rgba::rgb(0x00, 0x00, 0x00), // 8
    Rgba::rgb(0xFF, 0xFF, 0xFF), // 9
    Rgba::rgb(0xFF, 0x00, 0x00), // 10
    Rgba::rgb(0x00, 0xFF, 0x00), // 11
    Rgba::rgb(0x00, 0x00, 0xFF), // 12
    Rgba::rgb(0xFF, 0xFF, 0x00), // 13
    Rgba::rgb(0xFF, 0x00, 0xFF), // 14
    Rgba::rgb(0x00, 0xFF, 0xFF), // 15
    Rgba::rgb(0x80, 0x00, 0x00), // 16
    Rgba::rgb(0x00, 0x80, 0x00), // 17
    Rgba::rgb(0x00, 0x00, 0x80), // 18
    Rgba::rgb(0x80, 0x80, 0x00), // 19
    Rgba::rgb(0x80, 0x00, 0x80), // 20
    Rgba::rgb(0x00, 0x80, 0x80), // 21
    Rgba::rgb(0xC0, 0xC0, 0xC0), // 22
    Rgba::rgb(0x80, 0x80, 0x80), // 23
    Rgba::rgb(0x99, 0x99, 0xFF), // 24
    Rgba::rgb(0x99, 0x33, 0x66), // 25
    Rgba::rgb(0xFF, 0xFF, 0xCC), // 26
    Rgba::rgb(0xCC, 0xFF, 0xFF), // 27
    Rgba::rgb(0x66, 0x00, 0x66), // 28
    Rgba::rgb(0xFF, 0x80, 0x80), // 29
    Rgba::rgb(0x00, 0x66, 0xCC), // 30
    Rgba::rgb(0xCC, 0xCC, 0xFF), // 31
    Rgba::rgb(0x00, 0x00, 0x80), // 32
    Rgba::rgb(0xFF, 0x00, 0xFF), // 33
    Rgba::rgb(0xFF, 0xFF, 0x00), // 34
    Rgba::rgb(0x00, 0xFF, 0xFF), // 35
    Rgba::rgb(0x80, 0x00, 0x80), // 36
    Rgba::rgb(0x80, 0x00, 0x00), // 37
    Rgba::rgb(0x00, 0x80, 0x80), // 38
    Rgba::rgb(0x00, 0x00, 0xFF), // 39
    Rgba::rgb(0x00, 0xCC, 0xFF), // 40
    Rgba::rgb(0xCC, 0xFF, 0xFF), // 41
    Rgba::rgb(0xCC, 0xFF, 0xCC), // 42
    Rgba::rgb(0xFF, 0xFF, 0x99), // 43
    Rgba::rgb(0x99, 0xCC, 0xFF), // 44
    Rgba::rgb(0xFF, 0x99, 0xCC), // 45
    Rgba::rgb(0xCC, 0x99, 0xFF), // 46
    Rgba::rgb(0xFF, 0xCC, 0x99), // 47
    Rgba::rgb(0x33, 0x66, 0xFF), // 48
    Rgba::rgb(0x33, 0xCC, 0xCC), // 49
    Rgba::rgb(0x99, 0xCC, 0x00), // 50
    Rgba::rgb(0xFF, 0xCC, 0x00), // 51
    Rgba::rgb(0xFF, 0x99, 0x00), // 52
    Rgba::rgb(0xFF, 0x66, 0x00), // 53
    Rgba::rgb(0x66, 0x66, 0x99), // 54
    Rgba::rgb(0x96, 0x96, 0x96), // 55
    Rgba::rgb(0x00, 0x33, 0x66), // 56
    Rgba::rgb(0x33, 0x99, 0x66), // 57
    Rgba::rgb(0x00, 0x33, 0x00), // 58
    Rgba::rgb(0x33, 0x33, 0x00), // 59
    Rgba::rgb(0x99, 0x33, 0x00), // 60
    Rgba::rgb(0x99, 0x33, 0x66), // 61
    Rgba::rgb(0x33, 0x33, 0x99), // 62
    Rgba::rgb(0x33, 0x33, 0x33), // 63
];

/// Resolve a SpreadsheetML `ColorSpec` to an `Rgba` using theme palette, tint, and indexed colors.
pub fn resolve_color(
    spec: &ColorSpec,
    theme: &ThemePalette,
    indexed_override: &[Rgba],
) -> Option<Rgba> {
    let base = if let Some(rgb) = spec.rgb {
        Some(rgb)
    } else if let Some(t_idx) = spec.theme {
        theme.colors.get(t_idx as usize).copied()
    } else if let Some(i_idx) = spec.indexed {
        let idx = i_idx as usize;
        if idx == 64 {
            Some(Rgba::BLACK)
        } else if idx == 65 {
            Some(Rgba::WHITE)
        } else if let Some(&c) = indexed_override.get(idx) {
            Some(c)
        } else {
            EXCEL_INDEXED_COLORS.get(idx).copied()
        }
    } else {
        None
    }?;

    if spec.tint.abs() > 1e-6 {
        Some(base.apply_excel_tint(spec.tint))
    } else {
        Some(base)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResolvedBorderSide {
    pub style: BorderStyleKind,
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResolvedBorder {
    pub left: ResolvedBorderSide,
    pub right: ResolvedBorderSide,
    pub top: ResolvedBorderSide,
    pub bottom: ResolvedBorderSide,
    pub diagonal: ResolvedBorderSide,
    pub diagonal_up: bool,
    pub diagonal_down: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DataBarOverlay {
    pub fraction: f64, // 0.0..=1.0
    pub color: Rgba,
    pub show_value: bool,
    /// Horizontal axis position in `0.0..=1.0` (`0.0` when all values >= 0; `(-min)/(max-min)` when mixed sign).
    pub axis_pos: f64,
    /// True when the cell value is negative relative to a mixed-sign axis.
    pub is_negative: bool,
    /// Fill/border color used for negative bars.
    pub negative_color: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IconBadgeOverlay {
    pub icon_set: String,
    pub index: usize, // 0 = lowest .. n-1 = highest
    pub show_value: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedCellStyle {
    pub font_name: String,
    pub font_size_pt: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub font_color: Rgba,
    pub fill: FillStyle,
    pub border: ResolvedBorder,
    pub alignment: AlignmentDef,
    pub num_fmt_id: u32,
    pub num_fmt_code: String,
    pub data_bar: Option<DataBarOverlay>,
    pub icon_badge: Option<IconBadgeOverlay>,
}

impl Default for ResolvedCellStyle {
    fn default() -> Self {
        Self {
            font_name: "Calibri".to_string(),
            font_size_pt: 11.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            font_color: Rgba::BLACK,
            fill: FillStyle::None,
            border: ResolvedBorder::default(),
            alignment: AlignmentDef::default(),
            num_fmt_id: 0,
            num_fmt_code: "General".to_string(),
            data_bar: None,
            icon_badge: None,
        }
    }
}

fn map_spreadsheetml_pattern_preset(pattern_type: &str) -> &str {
    match pattern_type {
        "gray125" => "pct10",
        "gray0625" => "pct5",
        "darkGray" => "pct75",
        "mediumGray" => "pct50",
        "lightGray" => "pct25",
        "darkHorizontal" => "dkHorz",
        "darkVertical" => "dkVert",
        "darkDown" => "dkDnDiag",
        "darkUp" => "dkUpDiag",
        "darkGrid" => "smGrid",
        "darkTrellis" => "trellis",
        "lightHorizontal" => "ltHorz",
        "lightVertical" => "ltVert",
        "lightDown" => "ltDnDiag",
        "lightUp" => "ltUpDiag",
        "lightGrid" => "smGrid",
        "lightTrellis" => "diagCross",
        other => other,
    }
}

fn resolve_fill(fill: &FillDef, theme: &ThemePalette, indexed: &[Rgba]) -> FillStyle {
    match fill {
        FillDef::None => FillStyle::None,
        FillDef::Pattern {
            pattern_type,
            fg,
            bg,
        } => {
            if pattern_type.is_empty() || pattern_type == "none" {
                FillStyle::None
            } else if pattern_type == "solid" {
                let col = fg
                    .as_ref()
                    .and_then(|c| resolve_color(c, theme, indexed))
                    .or_else(|| bg.as_ref().and_then(|c| resolve_color(c, theme, indexed)));
                match col {
                    Some(c) => FillStyle::Solid(c),
                    None => FillStyle::None,
                }
            } else {
                let fg_c = fg
                    .as_ref()
                    .and_then(|c| resolve_color(c, theme, indexed))
                    .unwrap_or(Rgba::BLACK);
                let bg_c = bg
                    .as_ref()
                    .and_then(|c| resolve_color(c, theme, indexed))
                    .unwrap_or(Rgba::WHITE);
                FillStyle::Pattern {
                    preset: map_spreadsheetml_pattern_preset(pattern_type).to_string(),
                    fg: fg_c,
                    bg: bg_c,
                }
            }
        }
        FillDef::Gradient {
            degree,
            kind,
            stops,
        } => {
            let resolved_stops: Vec<GradientStop> = stops
                .iter()
                .map(|(pos, c)| GradientStop {
                    pos: pos.clamp(0.0, 1.0),
                    color: resolve_color(c, theme, indexed).unwrap_or(Rgba::WHITE),
                })
                .collect();
            if resolved_stops.is_empty() {
                FillStyle::None
            } else if kind == "path" {
                FillStyle::RadialGradient {
                    cx: 0.5,
                    cy: 0.5,
                    r: 0.5,
                    stops: resolved_stops,
                }
            } else {
                FillStyle::LinearGradient {
                    angle_deg: *degree,
                    stops: resolved_stops,
                }
            }
        }
    }
}

fn resolve_border_side(
    side: &BorderSide,
    theme: &ThemePalette,
    indexed: &[Rgba],
) -> ResolvedBorderSide {
    if side.style == BorderStyleKind::None {
        return ResolvedBorderSide::default();
    }
    let color = side
        .color
        .as_ref()
        .and_then(|c| resolve_color(c, theme, indexed))
        .unwrap_or(Rgba::BLACK);
    ResolvedBorderSide {
        style: side.style,
        color,
    }
}

fn resolve_border(b: &BorderDef, theme: &ThemePalette, indexed: &[Rgba]) -> ResolvedBorder {
    ResolvedBorder {
        left: resolve_border_side(&b.left, theme, indexed),
        right: resolve_border_side(&b.right, theme, indexed),
        top: resolve_border_side(&b.top, theme, indexed),
        bottom: resolve_border_side(&b.bottom, theme, indexed),
        diagonal: resolve_border_side(&b.diagonal, theme, indexed),
        diagonal_up: b.diagonal_up,
        diagonal_down: b.diagonal_down,
    }
}

fn resolve_font_name(font: &FontDef, theme: &ThemePalette) -> String {
    if let Some(ref scheme) = font.scheme {
        if scheme == "major" {
            if let Some(ref maj) = theme.major_latin {
                return maj.clone();
            }
        } else if scheme == "minor" {
            // SpreadsheetML (zh-CN) resolves the default theme minor Calibri font to SimSun (`宋体`).
            if font.name.eq_ignore_ascii_case("Calibri")
                && theme
                    .minor_latin
                    .as_deref()
                    .is_none_or(|m| m.eq_ignore_ascii_case("Calibri"))
            {
                return "宋体".to_string();
            }
            if let Some(ref min) = theme.minor_latin {
                return min.clone();
            }
        }
    }
    if font.name.is_empty() {
        theme
            .minor_latin
            .clone()
            .unwrap_or_else(|| "Calibri".to_string())
    } else {
        font.name.clone()
    }
}

/// Resolve base style for cell `coord` following `cellStyleXfs -> cellXfs -> row/col -> cell`.
pub fn resolve_cell_style(
    wb: &Workbook,
    ws: &Worksheet,
    coord: CellCoord,
    cell_style_id: u32,
) -> ResolvedCellStyle {
    let mut eff_style_id = cell_style_id;
    if eff_style_id == 0
        && let Some(rm) = ws.row_meta.get(&coord.row)
        && let Some(rs) = rm.style
    {
        eff_style_id = rs;
    }
    if eff_style_id == 0 {
        for col_def in &ws.cols {
            if coord.col >= col_def.min
                && coord.col <= col_def.max
                && let Some(cs) = col_def.style
            {
                eff_style_id = cs;
                break;
            }
        }
    }

    let ss = &wb.styles;
    let xf = ss.cell_xfs.get(eff_style_id as usize);
    let base_xf = xf
        .and_then(|x| x.xf_id)
        .and_then(|id| ss.cell_style_xfs.get(id as usize));

    let num_fmt_id = match (xf, base_xf) {
        (Some(x), Some(b)) if x.apply_number_format == Some(false) => b.num_fmt_id,
        (Some(x), _) => x.num_fmt_id,
        (None, Some(b)) => b.num_fmt_id,
        (None, None) => 0,
    };
    let font_id = match (xf, base_xf) {
        (Some(x), Some(b)) if x.apply_font == Some(false) => b.font_id,
        (Some(x), _) => x.font_id,
        (None, Some(b)) => b.font_id,
        (None, None) => 0,
    };
    let fill_id = match (xf, base_xf) {
        (Some(x), Some(b)) if x.apply_fill == Some(false) => b.fill_id,
        (Some(x), _) => x.fill_id,
        (None, Some(b)) => b.fill_id,
        (None, None) => 0,
    };
    let border_id = match (xf, base_xf) {
        (Some(x), Some(b)) if x.apply_border == Some(false) => b.border_id,
        (Some(x), _) => x.border_id,
        (None, Some(b)) => b.border_id,
        (None, None) => 0,
    };
    let alignment = match (xf, base_xf) {
        (Some(x), Some(b)) if x.apply_alignment == Some(false) => b.alignment.unwrap_or_default(),
        (Some(x), Some(b)) => x.alignment.or(b.alignment).unwrap_or_default(),
        (Some(x), None) => x.alignment.unwrap_or_default(),
        (None, Some(b)) => b.alignment.unwrap_or_default(),
        (None, None) => AlignmentDef::default(),
    };

    let font_def = ss.fonts.get(font_id as usize).cloned().unwrap_or_default();
    let font_name = resolve_font_name(&font_def, &wb.theme);
    let font_color = font_def
        .color
        .as_ref()
        .and_then(|c| resolve_color(c, &wb.theme, &ss.indexed_colors))
        .unwrap_or(Rgba::BLACK);

    let fill = ss
        .fills
        .get(fill_id as usize)
        .map(|f| resolve_fill(f, &wb.theme, &ss.indexed_colors))
        .unwrap_or(FillStyle::None);

    let border = ss
        .borders
        .get(border_id as usize)
        .map(|b| resolve_border(b, &wb.theme, &ss.indexed_colors))
        .unwrap_or_default();

    let num_fmt_code = resolve_format_code(num_fmt_id, &ss.num_fmts).to_string();

    let mut resolved = ResolvedCellStyle {
        font_name,
        font_size_pt: font_def.size_pt,
        bold: font_def.bold,
        italic: font_def.italic,
        underline: font_def.underline,
        strike: font_def.strike,
        font_color,
        fill,
        border,
        alignment,
        num_fmt_id,
        num_fmt_code,
        data_bar: None,
        icon_badge: None,
    };
    apply_table_and_pivot_styling(wb, ws, coord, &mut resolved);
    resolved
}

/// Apply structured Excel Table (`xl/tables/table*.xml`) and cached PivotTable
/// (`xl/pivotTables/pivotTable*.xml`) visual defaults without overwriting explicit cell fills/borders.
fn apply_table_and_pivot_styling(
    wb: &Workbook,
    ws: &Worksheet,
    coord: CellCoord,
    style: &mut ResolvedCellStyle,
) {
    let accent = wb
        .theme
        .colors
        .get(4)
        .copied()
        .unwrap_or(Rgba::rgb(0x44, 0x72, 0xC4));
    let header_tint = lerp_rgba(Rgba::WHITE, accent, 0.22);
    let stripe_tint = lerp_rgba(Rgba::WHITE, accent, 0.08);
    let subtotal_tint = lerp_rgba(Rgba::WHITE, accent, 0.14);
    let accent_border = lerp_rgba(Rgba::WHITE, accent, 0.55);

    for tbl in &ws.tables {
        if !tbl.range.contains(coord) {
            continue;
        }
        let rel_r = coord.row.saturating_sub(tbl.range.start.row);
        let rel_c = coord.col.saturating_sub(tbl.range.start.col);
        let is_header = tbl.header_row_count > 0 && rel_r < tbl.header_row_count;
        let is_totals = tbl.totals_row_count > 0
            && coord.row > tbl.range.end.row.saturating_sub(tbl.totals_row_count);

        if is_header {
            style.bold = true;
            if matches!(style.fill, FillStyle::None) {
                style.fill = FillStyle::Solid(header_tint);
            }
            if style.border.bottom.style == BorderStyleKind::None {
                style.border.bottom = ResolvedBorderSide {
                    style: BorderStyleKind::Thin,
                    color: accent_border,
                };
            }
        } else if is_totals {
            style.bold = true;
            if matches!(style.fill, FillStyle::None) {
                style.fill = FillStyle::Solid(subtotal_tint);
            }
            if style.border.top.style == BorderStyleKind::None {
                style.border.top = ResolvedBorderSide {
                    style: BorderStyleKind::Thin,
                    color: accent_border,
                };
            }
            if style.border.bottom.style == BorderStyleKind::None {
                style.border.bottom = ResolvedBorderSide {
                    style: BorderStyleKind::Double,
                    color: accent_border,
                };
            }
        } else if let Some(ref info) = tbl.style_info {
            let data_r = rel_r.saturating_sub(tbl.header_row_count);
            if info.show_first_column && coord.col == tbl.range.start.col {
                style.bold = true;
            }
            if info.show_last_column && coord.col == tbl.range.end.col {
                style.bold = true;
            }
            if matches!(style.fill, FillStyle::None)
                && ((info.show_row_stripes && data_r % 2 == 1)
                    || (info.show_column_stripes && rel_c % 2 == 1))
            {
                style.fill = FillStyle::Solid(stripe_tint);
            }
        }
    }

    for pt in &ws.pivot_tables {
        if !pt.location.contains(coord) {
            continue;
        }
        let rel_r = coord.row.saturating_sub(pt.location.start.row);
        let rel_c = coord.col.saturating_sub(pt.location.start.col);
        let data_row_start = pt.first_data_row.max(1);
        let data_col_start = pt.first_data_col.max(1);

        let style_lower = pt.style_name.to_ascii_lowercase();
        let is_dark_style = style_lower.contains("dark");
        let is_medium_style = style_lower.contains("medium");
        let pt_header_fill = if is_dark_style {
            lerp_rgba(Rgba::BLACK, accent, 0.72)
        } else if is_medium_style {
            accent
        } else {
            header_tint
        };
        let pt_grand_fill = if is_dark_style {
            lerp_rgba(Rgba::WHITE, accent, 0.42)
        } else if is_medium_style {
            lerp_rgba(Rgba::WHITE, accent, 0.28)
        } else {
            subtotal_tint
        };
        let pt_subtotal_fill = lerp_rgba(Rgba::WHITE, accent, 0.14);

        let is_col_header = pt.show_col_headers && rel_r < data_row_start;
        let data_r = rel_r.saturating_sub(data_row_start);
        let data_c = rel_c.saturating_sub(data_col_start);
        let is_grand_total_row = rel_r >= data_row_start
            && (if pt.grand_total_row_offsets.is_empty() {
                coord.row == pt.location.end.row && pt.location.height_rows() > data_row_start
            } else {
                pt.grand_total_row_offsets.contains(&data_r)
            });
        let is_subtotal_row = rel_r >= data_row_start && pt.subtotal_row_offsets.contains(&data_r);
        let is_grand_total_col = rel_c >= data_col_start
            && (pt.grand_total_col_offsets.contains(&data_c)
                || (pt.show_last_column && coord.col == pt.location.end.col));
        let is_subtotal_col = rel_c >= data_col_start && pt.subtotal_col_offsets.contains(&data_c);

        if is_col_header {
            style.bold = true;
            if matches!(style.fill, FillStyle::None) {
                style.fill = FillStyle::Solid(pt_header_fill);
                if (is_dark_style || is_medium_style) && style.font_color == Rgba::BLACK {
                    style.font_color = Rgba::WHITE;
                }
            }
            if style.border.bottom.style == BorderStyleKind::None {
                style.border.bottom = ResolvedBorderSide {
                    style: BorderStyleKind::Thin,
                    color: accent_border,
                };
            }
        } else if is_grand_total_row {
            style.bold = true;
            if matches!(style.fill, FillStyle::None) {
                style.fill = FillStyle::Solid(pt_grand_fill);
            }
            if style.border.top.style == BorderStyleKind::None {
                style.border.top = ResolvedBorderSide {
                    style: BorderStyleKind::Thin,
                    color: accent_border,
                };
            }
            if style.border.bottom.style == BorderStyleKind::None {
                style.border.bottom = ResolvedBorderSide {
                    style: BorderStyleKind::Double,
                    color: accent_border,
                };
            }
        } else if is_subtotal_row {
            style.bold = true;
            if matches!(style.fill, FillStyle::None) {
                style.fill = FillStyle::Solid(pt_subtotal_fill);
            }
            if style.border.top.style == BorderStyleKind::None {
                style.border.top = ResolvedBorderSide {
                    style: BorderStyleKind::Thin,
                    color: accent_border,
                };
            }
        } else {
            if is_grand_total_col || is_subtotal_col {
                style.bold = true;
                if matches!(style.fill, FillStyle::None) {
                    style.fill = FillStyle::Solid(if is_grand_total_col {
                        pt_grand_fill
                    } else {
                        pt_subtotal_fill
                    });
                }
            }
            if pt.show_row_headers
                && rel_c < data_col_start
                && ws
                    .cells
                    .get_val_fast(coord.row, coord.col)
                    .is_some_and(|v| !v.is_effectively_empty())
                && style.border.right.style == BorderStyleKind::None
            {
                style.border.right = ResolvedBorderSide {
                    style: BorderStyleKind::Hair,
                    color: Rgba::rgb(0xD0, 0xD7, 0xE5),
                };
            }
            if matches!(style.fill, FillStyle::None)
                && ((pt.show_row_stripes && data_r % 2 == 1)
                    || (pt.show_col_stripes && rel_c % 2 == 1))
            {
                style.fill = FillStyle::Solid(stripe_tint);
            }
        }
    }
}

/// Resolve a `<dxf>` (Conditional Formatting / Table Style differential) fill per ECMA-376 §18.8.14.
/// In Excel & WPS `<dxf>` solid fills, the fill color is routinely stored in `<bgColor>` while
/// `<fgColor>` is either omitted or set to system-default (`indexed="64"` / `auto="1"`), and
/// `patternType` may be `"solid"` or omitted.
fn resolve_dxf_fill(fill: &FillDef, theme: &ThemePalette, indexed: &[Rgba]) -> FillStyle {
    match fill {
        FillDef::Pattern {
            pattern_type,
            fg,
            bg,
        } if pattern_type.is_empty() || pattern_type == "solid" => {
            let fg_is_system_default = fg.as_ref().is_none_or(|c| {
                c.auto || (c.rgb.is_none() && c.theme.is_none() && c.indexed == Some(64))
            });
            let col = if fg_is_system_default {
                bg.as_ref()
                    .and_then(|c| resolve_color(c, theme, indexed))
                    .or_else(|| fg.as_ref().and_then(|c| resolve_color(c, theme, indexed)))
            } else {
                fg.as_ref()
                    .and_then(|c| resolve_color(c, theme, indexed))
                    .or_else(|| bg.as_ref().and_then(|c| resolve_color(c, theme, indexed)))
            };
            match col {
                Some(c) => FillStyle::Solid(c),
                None => FillStyle::None,
            }
        }
        _ => resolve_fill(fill, theme, indexed),
    }
}

fn apply_dxf(dxf: &DxfRecord, target: &mut ResolvedCellStyle, wb: &Workbook) {
    if let Some(ref f) = dxf.font {
        if !f.name.is_empty() {
            target.font_name = f.name.clone();
        }
        if f.size_pt > 0.0 {
            target.font_size_pt = f.size_pt;
        }
        if f.bold {
            target.bold = true;
        }
        if f.italic {
            target.italic = true;
        }
        if f.underline {
            target.underline = true;
        }
        if f.strike {
            target.strike = true;
        }
        if let Some(ref c) = f.color
            && let Some(rgba) = resolve_color(c, &wb.theme, &wb.styles.indexed_colors)
        {
            target.font_color = rgba;
        }
    }
    if let Some(ref fl) = dxf.fill {
        let resolved = resolve_dxf_fill(fl, &wb.theme, &wb.styles.indexed_colors);
        if !matches!(resolved, FillStyle::None) {
            target.fill = resolved;
        }
    }
    if let Some(ref bd) = dxf.border {
        let rb = resolve_border(bd, &wb.theme, &wb.styles.indexed_colors);
        if rb.left.style != BorderStyleKind::None {
            target.border.left = rb.left;
        }
        if rb.right.style != BorderStyleKind::None {
            target.border.right = rb.right;
        }
        if rb.top.style != BorderStyleKind::None {
            target.border.top = rb.top;
        }
        if rb.bottom.style != BorderStyleKind::None {
            target.border.bottom = rb.bottom;
        }
    }
    if let Some((id, ref code)) = dxf.num_fmt {
        target.num_fmt_id = id;
        target.num_fmt_code = code.clone();
    }
    if let Some(al) = dxf.alignment {
        target.alignment = al;
    }
}

fn cell_numeric_value(ws: &Worksheet, coord: CellCoord) -> Option<f64> {
    let view = ws.cells.get_val_fast(coord.row, coord.col)?;
    match view.effective_value() {
        CellRawValue::Number(n) => Some(*n),
        _ => None,
    }
}

fn cell_display_text_lazy(wb: &Workbook, ws: &Worksheet, coord: CellCoord) -> String {
    let Some(view) = ws.cells.get_val_fast(coord.row, coord.col) else {
        return String::new();
    };
    if let Some(cached) = view.display_text_cached() {
        return cached.to_string();
    }
    let num_fmt_id = wb
        .styles
        .cell_xfs
        .get(view.style_id() as usize)
        .map(|xf| xf.num_fmt_id)
        .unwrap_or(0);
    format_cell_value(
        view.effective_value(),
        num_fmt_id,
        &wb.styles.num_fmts,
        &wb.shared_strings,
        wb.date1904,
    )
    .text
}

fn cell_text_key(wb: &Workbook, ws: &Worksheet, coord: CellCoord) -> Option<String> {
    let view = ws.cells.get_val_fast(coord.row, coord.col)?;
    match view.effective_value() {
        CellRawValue::Empty => None,
        CellRawValue::Number(n) => Some(format!("N:{n:.10}")),
        CellRawValue::SharedString(idx) => wb
            .shared_strings
            .get(*idx)
            .map(|s| format!("S:{}", s.plain.to_ascii_lowercase())),
        CellRawValue::InlineString(s) => Some(format!("S:{}", s.to_ascii_lowercase())),
        CellRawValue::RichText(runs) => {
            let t: String = runs.iter().map(|r| r.text.as_str()).collect();
            Some(format!("S:{}", t.to_ascii_lowercase()))
        }
        CellRawValue::Bool(b) => Some(format!("B:{b}")),
        CellRawValue::Error(e) => Some(format!("E:{e}")),
    }
}

fn collect_sqref_numbers(ws: &Worksheet, sqref: &[CellRange]) -> Vec<f64> {
    let mut vals = Vec::new();
    for range in sqref {
        ws.cells.for_each_in_range(
            range.start.row,
            range.end.row,
            range.start.col,
            range.end.col,
            |_, view| {
                if let CellRawValue::Number(n) = view.effective_value() {
                    vals.push(*n);
                }
            },
        );
    }
    vals
}

fn resolve_cfvo(spec: &CfvoSpec, sorted_nums: &[f64], is_max_default: bool) -> f64 {
    if sorted_nums.is_empty() {
        return spec
            .val
            .as_deref()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
    }
    let min_v = sorted_nums[0];
    let max_v = sorted_nums[sorted_nums.len() - 1];
    match spec.kind.as_str() {
        "min" => min_v,
        "max" => max_v,
        "num" => spec
            .val
            .as_deref()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(if is_max_default { max_v } else { min_v }),
        "percent" => {
            let p = spec
                .val
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(50.0)
                .clamp(0.0, 100.0)
                / 100.0;
            min_v + (max_v - min_v) * p
        }
        "percentile" => {
            let p = spec
                .val
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(50.0)
                .clamp(0.0, 100.0)
                / 100.0;
            let idx = ((sorted_nums.len() - 1) as f64 * p).round() as usize;
            sorted_nums[idx.min(sorted_nums.len() - 1)]
        }
        _ => {
            if is_max_default {
                max_v
            } else {
                min_v
            }
        }
    }
}

fn lerp_rgba(a: Rgba, b: Rgba, t: f64) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        (f64::from(x) * (1.0 - t) + f64::from(y) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Rgba::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a))
}

/// Evaluate all applicable conditional formatting rules on `(sheet_idx, coord)` in priority order,
/// respecting `stop_if_true`, and mutate `style` in place.
pub fn apply_conditional_formatting(
    wb: &Workbook,
    sheet_idx: usize,
    coord: CellCoord,
    style: &mut ResolvedCellStyle,
) {
    let Some(ws) = wb.sheets.get(sheet_idx) else {
        return;
    };
    if ws.conditional_formatting.is_empty() {
        return;
    }

    // Collect (priority, cf_idx, rule_idx) for all rules covering `coord`
    let mut applicable: Vec<(i32, usize, usize)> = Vec::new();
    for (cf_idx, cf) in ws.conditional_formatting.iter().enumerate() {
        if cf.sqref.iter().any(|r| r.contains(coord)) {
            for (r_idx, rule) in cf.rules.iter().enumerate() {
                applicable.push((rule.priority, cf_idx, r_idx));
            }
        }
    }
    if applicable.is_empty() {
        return;
    }
    applicable.sort_by_key(|&(prio, cf_idx, r_idx)| (prio, cf_idx, r_idx));

    for (_, cf_idx, r_idx) in applicable {
        let cf = &ws.conditional_formatting[cf_idx];
        let rule = &cf.rules[r_idx];
        let origin = cf
            .sqref
            .first()
            .map(|r| r.start)
            .unwrap_or(CellCoord::new(0, 0));

        let matched = match &rule.rule_type {
            CfRuleType::CellIs { operator, formulas } => {
                if let Some(v) = cell_numeric_value(ws, coord) {
                    let f1 = formulas.first().and_then(|expr| {
                        let shifted = shift_formula_refs(
                            expr,
                            i64::from(coord.row) - i64::from(origin.row),
                            i64::from(coord.col) - i64::from(origin.col),
                        );
                        eval_expression(wb, sheet_idx, coord, &shifted)
                            .scalar()
                            .as_number()
                            .ok()
                    });
                    let f2 = formulas.get(1).and_then(|expr| {
                        let shifted = shift_formula_refs(
                            expr,
                            i64::from(coord.row) - i64::from(origin.row),
                            i64::from(coord.col) - i64::from(origin.col),
                        );
                        eval_expression(wb, sheet_idx, coord, &shifted)
                            .scalar()
                            .as_number()
                            .ok()
                    });
                    match (operator.as_str(), f1, f2) {
                        ("greaterThan", Some(a), _) => v > a,
                        ("greaterThanOrEqual", Some(a), _) => v >= a,
                        ("lessThan", Some(a), _) => v < a,
                        ("lessThanOrEqual", Some(a), _) => v <= a,
                        ("equal", Some(a), _) => (v - a).abs() <= 1e-12,
                        ("notEqual", Some(a), _) => (v - a).abs() > 1e-12,
                        ("between", Some(a), Some(b)) => v >= a.min(b) && v <= a.max(b),
                        ("notBetween", Some(a), Some(b)) => v < a.min(b) || v > a.max(b),
                        _ => false,
                    }
                } else {
                    false
                }
            }
            CfRuleType::DuplicateValues | CfRuleType::UniqueValues => {
                if let Some(my_key) = cell_text_key(wb, ws, coord) {
                    let mut count = 0usize;
                    for range in &cf.sqref {
                        ws.cells.for_each_in_range(
                            range.start.row,
                            range.end.row,
                            range.start.col,
                            range.end.col,
                            |c, _| {
                                if cell_text_key(wb, ws, c).as_deref() == Some(my_key.as_str()) {
                                    count += 1;
                                }
                            },
                        );
                    }
                    if matches!(rule.rule_type, CfRuleType::DuplicateValues) {
                        count > 1
                    } else {
                        count == 1
                    }
                } else {
                    false
                }
            }
            CfRuleType::Top10 {
                rank,
                percent,
                bottom,
            } => {
                if let Some(v) = cell_numeric_value(ws, coord) {
                    let mut nums = collect_sqref_numbers(ws, &cf.sqref);
                    if nums.is_empty() {
                        false
                    } else {
                        nums.sort_by(f64::total_cmp);
                        let k = if *percent {
                            (((nums.len() as f64) * f64::from(*rank) / 100.0).ceil() as usize)
                                .max(1)
                                .min(nums.len())
                        } else {
                            (*rank as usize).max(1).min(nums.len())
                        };
                        if *bottom {
                            let thresh = nums[k - 1];
                            v <= thresh
                        } else {
                            let thresh = nums[nums.len() - k];
                            v >= thresh
                        }
                    }
                } else {
                    false
                }
            }
            CfRuleType::AboveAverage {
                above,
                equal_average,
                std_dev,
            } => {
                if let Some(v) = cell_numeric_value(ws, coord) {
                    let nums = collect_sqref_numbers(ws, &cf.sqref);
                    if nums.is_empty() {
                        false
                    } else {
                        let mean = nums.iter().sum::<f64>() / (nums.len() as f64);
                        let sd = if std_dev.is_some() && nums.len() > 1 {
                            let var = nums.iter().map(|x| (x - mean).powi(2)).sum::<f64>()
                                / ((nums.len() - 1) as f64);
                            var.sqrt()
                        } else {
                            0.0
                        };
                        let k = f64::from(std_dev.unwrap_or(0));
                        let threshold = if *above { mean + k * sd } else { mean - k * sd };
                        match (*above, *equal_average) {
                            (true, true) => v >= threshold,
                            (true, false) => v > threshold,
                            (false, true) => v <= threshold,
                            (false, false) => v < threshold,
                        }
                    }
                } else {
                    false
                }
            }
            CfRuleType::DataBar {
                color,
                points,
                show_value,
            } => {
                if let Some(v) = cell_numeric_value(ws, coord) {
                    let mut nums = collect_sqref_numbers(ws, &cf.sqref);
                    nums.sort_by(f64::total_cmp);
                    let min_v = points
                        .first()
                        .map(|p| resolve_cfvo(p, &nums, false))
                        .unwrap_or_else(|| nums.first().copied().unwrap_or(0.0));
                    let max_v = points
                        .get(1)
                        .map(|p| resolve_cfvo(p, &nums, true))
                        .unwrap_or_else(|| nums.last().copied().unwrap_or(1.0));
                    let span = max_v - min_v;
                    let (axis_pos, is_negative, frac) = if span.abs() <= 1e-12 {
                        (0.0, false, 1.0)
                    } else if min_v < 0.0 && max_v > 0.0 {
                        let axis = (-min_v / span).clamp(0.0, 1.0);
                        if v < 0.0 {
                            (axis, true, ((-v) / span).clamp(0.0, axis))
                        } else {
                            (axis, false, (v / span).clamp(0.0, 1.0 - axis))
                        }
                    } else {
                        (0.0, false, ((v - min_v) / span).clamp(0.0, 1.0))
                    };
                    let bar_color = color
                        .as_ref()
                        .and_then(|c| resolve_color(c, &wb.theme, &wb.styles.indexed_colors))
                        .unwrap_or(Rgba::rgb(0x63, 0x8E, 0xC6));
                    style.data_bar = Some(DataBarOverlay {
                        fraction: frac,
                        color: bar_color,
                        show_value: *show_value,
                        axis_pos,
                        is_negative,
                        negative_color: Rgba::rgb(0xFF, 0x55, 0x5A),
                    });
                    true
                } else {
                    false
                }
            }
            CfRuleType::ColorScale { points, colors } => {
                if let Some(v) = cell_numeric_value(ws, coord) {
                    let mut nums = collect_sqref_numbers(ws, &cf.sqref);
                    nums.sort_by(f64::total_cmp);
                    let resolved_cols: Vec<Rgba> = colors
                        .iter()
                        .map(|c| {
                            resolve_color(c, &wb.theme, &wb.styles.indexed_colors)
                                .unwrap_or(Rgba::WHITE)
                        })
                        .collect();
                    if resolved_cols.len() >= 3 && points.len() >= 3 {
                        let p0 = resolve_cfvo(&points[0], &nums, false);
                        let p1 = resolve_cfvo(&points[1], &nums, false);
                        let p2 = resolve_cfvo(&points[2], &nums, true);
                        let col = if v <= p1 {
                            let t = if (p1 - p0).abs() <= 1e-12 {
                                0.0
                            } else {
                                (v - p0) / (p1 - p0)
                            };
                            lerp_rgba(resolved_cols[0], resolved_cols[1], t)
                        } else {
                            let t = if (p2 - p1).abs() <= 1e-12 {
                                1.0
                            } else {
                                (v - p1) / (p2 - p1)
                            };
                            lerp_rgba(resolved_cols[1], resolved_cols[2], t)
                        };
                        style.fill = FillStyle::Solid(col);
                        true
                    } else if resolved_cols.len() >= 2 && points.len() >= 2 {
                        let p0 = resolve_cfvo(&points[0], &nums, false);
                        let p1 = resolve_cfvo(&points[1], &nums, true);
                        let t = if (p1 - p0).abs() <= 1e-12 {
                            0.5
                        } else {
                            (v - p0) / (p1 - p0)
                        };
                        style.fill =
                            FillStyle::Solid(lerp_rgba(resolved_cols[0], resolved_cols[1], t));
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            CfRuleType::IconSet {
                icon_set,
                show_value,
                reverse,
                points,
            } => {
                if let Some(v) = cell_numeric_value(ws, coord) {
                    let mut nums = collect_sqref_numbers(ws, &cf.sqref);
                    nums.sort_by(f64::total_cmp);
                    let thresholds: Vec<f64> = points
                        .iter()
                        .map(|p| resolve_cfvo(p, &nums, false))
                        .collect();
                    let buckets = thresholds.len().max(3);
                    let mut idx = 0usize;
                    for (i, &th) in thresholds.iter().enumerate() {
                        if v >= th {
                            idx = i;
                        }
                    }
                    if *reverse {
                        idx = buckets.saturating_sub(1).saturating_sub(idx);
                    }
                    style.icon_badge = Some(IconBadgeOverlay {
                        icon_set: icon_set.clone(),
                        index: idx,
                        show_value: *show_value,
                    });
                    true
                } else {
                    false
                }
            }
            CfRuleType::Expression { formula } => {
                let shifted = shift_formula_refs(
                    formula,
                    i64::from(coord.row) - i64::from(origin.row),
                    i64::from(coord.col) - i64::from(origin.col),
                );
                let res = eval_expression(wb, sheet_idx, coord, &shifted).scalar();
                matches!(res, FormulaValue::Bool(true))
                    || matches!(res, FormulaValue::Number(n) if n.abs() > 1e-12)
            }
            CfRuleType::ContainsText { text } => {
                let disp = cell_display_text_lazy(wb, ws, coord);
                !disp.is_empty()
                    && disp
                        .to_ascii_lowercase()
                        .contains(&text.to_ascii_lowercase())
            }
            CfRuleType::ContainsBlanks => cell_display_text_lazy(wb, ws, coord).trim().is_empty(),
            CfRuleType::NotContainsBlanks => {
                !cell_display_text_lazy(wb, ws, coord).trim().is_empty()
            }
        };

        if matched {
            if let Some(dxf_id) = rule.dxf_id
                && let Some(dxf) = wb.styles.dxfs.get(dxf_id)
            {
                apply_dxf(dxf, style, wb);
            }
            if rule.stop_if_true {
                break;
            }
        }
    }
}
