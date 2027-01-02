//! Print Pagination Engine, 4-Quadrant Freeze Pane Viewport Compiler, Drawing/Chart
//! Scene Compilation, and Quantitative 10-Metric Layout Summary Exporter.

use crate::layout::{
    ColumnWidthConfig, SheetGridLayout, border_stroke_spec, layout_cell_rich_text,
    layout_cell_text, resolve_shared_border,
};
use crate::model::{
    BorderStyleKind, CellCoord, CellRange, CellRawValue, DrawingAnchor, DrawingObjectKind,
    PageOrder, PageOrientation, PaneState, SheetState, SparklineAxisType, SparklineEmptyCells,
    SparklineGroup, SparklineKind, Workbook, Worksheet, col_to_letters, letters_to_col,
    parse_range_ref,
};
use crate::numfmt::{format_cell_value, format_cell_value_for_width, resolve_format_code};
use crate::style::{
    DataBarOverlay, IconBadgeOverlay, ResolvedBorderSide, ResolvedCellStyle,
    apply_conditional_formatting, resolve_cell_style, resolve_color,
};
use oxpage_chart::{ChartRenderOptions, render_chart_to_scene_with_options};
use oxpage_font::FontManager;
use oxpage_model::{
    Affine2D, FillStyle, GradientStop, PathOp, Rgba, SceneCmd, SceneDocument, ScenePage, SceneText,
    StrokeStyle, rect_path_ops,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

const GRIDLINE_COLOR: Rgba = Rgba::rgb(0xD9, 0xD9, 0xD9);
const PRINT_GRIDLINE_COLOR: Rgba = Rgba::rgb(0x88, 0x88, 0x88);
const FREEZE_LINE_COLOR: Rgba = Rgba::rgb(0x80, 0x80, 0x80);

/// Map OOXML `paperSize` code + `orientation` to `(width_pt, height_pt)`.
pub fn paper_size_pt(paper_size: u32, orientation: PageOrientation) -> (f64, f64) {
    let (w, h) = match paper_size {
        1 => (612.0, 792.0),     // Letter
        3 => (792.0, 1224.0),    // Tabloid
        5 => (612.0, 1008.0),    // Legal
        7 => (522.0, 756.0),     // Executive
        8 => (841.89, 1190.55),  // A3
        9 => (595.25, 841.85),   // A4
        11 => (419.53, 595.28),  // A5
        12 => (728.50, 1031.81), // B4
        13 => (515.91, 728.50),  // B5
        _ => (595.25, 841.85),   // Default A4
    };
    match orientation {
        PageOrientation::Portrait => (w, h),
        PageOrientation::Landscape => (h, w),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellLayoutInfo {
    pub row: u32,
    pub col: u32,
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
    pub display_text: String,
    pub formula: Option<String>,
    pub evaluated_text: Option<String>,
    pub border_top: BorderStyleKind,
    pub border_bottom: BorderStyleKind,
    pub border_left: BorderStyleKind,
    pub border_right: BorderStyleKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetLayoutSummary {
    pub name: String,
    pub sheet_index: usize,
    pub used_rows: u32,
    pub used_cols: u32,
    pub mdw_px: f64,
    pub col_widths_pt: Vec<f64>,
    pub row_heights_pt: Vec<f64>,
    pub cells: Vec<CellLayoutInfo>,
    pub merged_ranges: Vec<CellRange>,
    pub chart_bounds_pt: Vec<[f64; 4]>,
    pub row_page_breaks: Vec<u32>,
    pub col_page_breaks: Vec<u32>,
    pub page_count: usize,
    pub scale: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct XlsxLayoutResult {
    pub scene: SceneDocument,
    pub sheets_meta: Vec<SheetLayoutSummary>,
}

impl XlsxLayoutResult {
    /// Serialize the quantitative layout summary to JSON for automated benchmark comparison.
    pub fn sheets_meta_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.sheets_meta)
    }
}

/// Compile the entire workbook into paginated print `ScenePage`s plus quantitative metadata.
pub fn layout_workbook_print(wb: &Workbook, fonts: &mut FontManager) -> XlsxLayoutResult {
    layout_workbook_print_with_config(wb, &ColumnWidthConfig::print_mode(), fonts)
}

/// Compile the entire workbook in print mode using a custom `ColumnWidthConfig`.
pub fn layout_workbook_print_with_config(
    wb: &Workbook,
    cfg: &ColumnWidthConfig,
    fonts: &mut FontManager,
) -> XlsxLayoutResult {
    let mut scene = SceneDocument {
        format: "xlsx".to_string(),
        page_count: 0,
        pages: Vec::new(),
        media: wb.media.clone(),
    };
    let mut sheets_meta = Vec::new();

    let mut visible_grids: Vec<(usize, SheetGridLayout)> = Vec::new();
    for (sheet_idx, ws) in wb.sheets.iter().enumerate() {
        if ws.state != SheetState::Visible {
            continue;
        }
        visible_grids.push((sheet_idx, SheetGridLayout::build(wb, sheet_idx, cfg, fonts)));
    }

    // If any visible sheet uses `&N` (total pages) in header/footer on a multi-sheet workbook,
    // compute total printable pages across all visible sheets (matching Excel/SpreadsheetML workbook PDF export).
    let needs_wb_total_pages = visible_grids.len() > 1
        && visible_grids.iter().any(|(si, _)| {
            let hf = &wb.sheets[*si].header_footer;
            [
                hf.odd_header.as_deref(),
                hf.odd_footer.as_deref(),
                hf.even_header.as_deref(),
                hf.even_footer.as_deref(),
                hf.first_header.as_deref(),
                hf.first_footer.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(|s| s.contains("&N") || s.contains("&n"))
        });

    let mut per_sheet_results: Vec<(Vec<ScenePage>, SheetLayoutSummary)> =
        Vec::with_capacity(visible_grids.len());
    let mut running_offset = 0usize;
    for (sheet_idx, grid) in &visible_grids {
        let ws = &wb.sheets[*sheet_idx];
        let (sheet_pages, summary) =
            paginate_and_compile_sheet(wb, *sheet_idx, ws, grid, running_offset, None, fonts);
        running_offset += sheet_pages.len();
        per_sheet_results.push((sheet_pages, summary));
    }

    if needs_wb_total_pages && running_offset > 0 {
        let total_wb_pages = running_offset as u32;
        per_sheet_results.clear();
        let mut offset2 = 0usize;
        for (sheet_idx, grid) in &visible_grids {
            let ws = &wb.sheets[*sheet_idx];
            let (sheet_pages, summary) = paginate_and_compile_sheet(
                wb,
                *sheet_idx,
                ws,
                grid,
                offset2,
                Some(total_wb_pages),
                fonts,
            );
            offset2 += sheet_pages.len();
            per_sheet_results.push((sheet_pages, summary));
        }
    }

    for (sheet_pages, summary) in per_sheet_results {
        scene.pages.extend(sheet_pages);
        sheets_meta.push(summary);
    }

    scene.page_count = scene.pages.len();
    XlsxLayoutResult { scene, sheets_meta }
}

// ============================================================================
// PrintArea / PrintTitles Parsing & Page Break Computation
// ============================================================================

#[derive(Debug, Clone, Default)]
struct PrintTitlesSpec {
    repeat_rows: Option<(u32, u32)>,
    repeat_cols: Option<(u32, u32)>,
}

fn resolve_print_area(wb: &Workbook, sheet_idx: usize) -> Option<CellRange> {
    let dn = wb.defined_names.iter().find(|d| {
        d.local_sheet_id == Some(sheet_idx) && d.name.eq_ignore_ascii_case("_xlnm.Print_Area")
    })?;
    // Take first range if comma-separated
    let first = dn.expr.split(',').next()?.trim();
    parse_range_ref(first)
}

fn resolve_print_titles(wb: &Workbook, sheet_idx: usize) -> PrintTitlesSpec {
    let mut spec = PrintTitlesSpec::default();
    let Some(dn) = wb.defined_names.iter().find(|d| {
        d.local_sheet_id == Some(sheet_idx) && d.name.eq_ignore_ascii_case("_xlnm.Print_Titles")
    }) else {
        return spec;
    };

    for part in dn.expr.split(',') {
        let body = match part.trim().rsplit_once('!') {
            Some((_, r)) => r.trim(),
            None => part.trim(),
        };
        if let Some((lhs, rhs)) = body.split_once(':') {
            let l = lhs.trim().trim_start_matches('$');
            let r = rhs.trim().trim_start_matches('$');
            if let (Ok(r1), Ok(r2)) = (l.parse::<u32>(), r.parse::<u32>())
                && r1 >= 1
                && r2 >= 1
            {
                let a = r1 - 1;
                let b = r2 - 1;
                spec.repeat_rows = Some((a.min(b), a.max(b)));
                continue;
            }
            if let (Some(c1), Some(c2)) = (letters_to_col(l), letters_to_col(r)) {
                spec.repeat_cols = Some((c1.min(c2), c1.max(c2)));
            }
        }
    }
    spec
}

/// Partition inclusive range `[start..=end]` into contiguous page bands given `full_band_pt`
/// (in unscaled sheet pt), optional repeated header band (`repeat_band`, `repeat_size_pt` — reserved
/// ONLY on bands that start past `repeat_band.0`), and manual breaks (indices where a new page starts).
fn compute_axis_bands(
    start: u32,
    end: u32,
    dim: &crate::fenwick::DimensionIndex,
    full_band_pt: f64,
    repeat_band: Option<(u32, u32)>,
    repeat_size_pt: f64,
    manual_breaks: &BTreeSet<u32>,
) -> (Vec<(u32, u32)>, Vec<u32>) {
    if end < start {
        return (Vec::new(), Vec::new());
    }
    let band_limit = |band_start: u32| -> f64 {
        let reserve = if repeat_band.is_some_and(|(ra, _)| band_start > ra) {
            repeat_size_pt
        } else {
            0.0
        };
        (full_band_pt - reserve).max(24.0)
    };
    let mut bands: Vec<(u32, u32)> = Vec::new();
    let mut break_indices: Vec<u32> = Vec::new();

    let mut cur_start = start;
    let mut cur_limit = band_limit(cur_start);
    let mut acc = 0.0;

    for idx in start..=end {
        let sz = dim.size_of(idx as usize);
        let force_break = idx > cur_start && manual_breaks.contains(&idx);
        let auto_break = idx > cur_start && sz > 0.0 && (acc + sz > cur_limit + 1e-6);

        if force_break || auto_break {
            bands.push((cur_start, idx - 1));
            break_indices.push(idx);
            cur_start = idx;
            cur_limit = band_limit(cur_start);
            acc = sz;
        } else {
            acc += sz;
        }
    }
    bands.push((cur_start, end));
    (bands, break_indices)
}

/// Resolve the workbook's Normal font name & size (`styles.fonts[0]`) applying SpreadsheetML's
/// zh-CN theme minor Calibri -> `宋体` mapping.
fn workbook_normal_font(wb: &Workbook, fallback_name: &str, fallback_size: f64) -> (String, f64) {
    let Some(f) = wb.styles.fonts.first() else {
        return (fallback_name.to_string(), fallback_size);
    };
    let is_minor_theme_calibri =
        f.scheme.as_deref() == Some("minor") && f.name.eq_ignore_ascii_case("Calibri");
    let name = if is_minor_theme_calibri {
        "宋体".to_string()
    } else if f.name.is_empty() {
        fallback_name.to_string()
    } else {
        f.name.clone()
    };
    let size = if f.size_pt > 0.0 {
        f.size_pt
    } else {
        fallback_size
    };
    (name, size)
}

/// Compute SpreadsheetML's 600 DPI horizontal print scale factor relative to 144 DPI COM column widths:
/// Windows GDI computes 600 DPI printer font metrics via `lfHeight = -MulDiv(pt, 600, 72)`
/// followed by integer advance rounding (`round(lfHeight * mdw_ratio)` dots @ 600 DPI).
fn print_horizontal_scale_for_workbook(
    wb: &Workbook,
    grid: &SheetGridLayout,
    fonts: &mut FontManager,
) -> f64 {
    let (font_name, font_size) = workbook_normal_font(
        wb,
        &grid.config.fallback_font_name,
        grid.config.fallback_font_size_pt,
    );
    let prefer_cjk = oxpage_font::is_cjk_family_name(&font_name);
    let loaded = fonts.resolve(&font_name, false, false, prefer_cjk);
    let exact_mdw_pt = loaded.max_digit_width_pt(font_size);
    if !exact_mdw_pt.is_finite() || exact_mdw_pt <= 0.0 || font_size <= 0.0 {
        return 1.0;
    }
    let lf_height_600 = (font_size * 600.0 / 72.0).round().max(1.0);
    let mdw_ratio = exact_mdw_pt / font_size;
    let mdw_600_pt = (lf_height_600 * mdw_ratio).round().max(1.0) * (72.0 / 600.0);
    let mdw_144_pt = (grid.mdw_px * (72.0 / grid.config.dpi)).max(0.5);
    (mdw_600_pt / mdw_144_pt).clamp(0.90, 1.10)
}

/// Calibrated SpreadsheetML PDF vertical print scale factor for a font family & size.
fn font_vertical_print_scale(name: &str, size_pt: f64, scheme: Option<&str>) -> f64 {
    let is_minor_theme_calibri = scheme == Some("minor") && name.eq_ignore_ascii_case("Calibri");
    if is_minor_theme_calibri {
        return 0.9680;
    }
    let low = name.to_ascii_lowercase();
    if low == "calibri" {
        if size_pt >= 15.5 { 0.977 } else { 1.0 }
    } else if low.contains("simsun") || name.contains("宋体") {
        if size_pt >= 15.5 { 0.942 } else { 0.9680 }
    } else if low == "arial" {
        0.971
    } else if low.contains("yahei") || name.contains("雅黑") {
        if (size_pt - 11.0).abs() <= 0.25 {
            0.945
        } else if size_pt >= 17.5 {
            1.00
        } else {
            1.015
        }
    } else if low.contains("dengxian") || name.contains("等线") {
        if size_pt >= 17.5 { 0.865 } else { 0.892 }
    } else {
        1.0
    }
}

/// Calibrated SpreadsheetML PDF vertical print scale factor relative to COM screen row heights.
fn print_vertical_scale_for_workbook(wb: &Workbook) -> f64 {
    let Some(normal) = wb.styles.fonts.first() else {
        return 0.9680;
    };
    font_vertical_print_scale(&normal.name, normal.size_pt, normal.scheme.as_deref())
}

#[allow(clippy::too_many_arguments)]
fn compute_print_scale(
    ws: &Worksheet,
    grid: &SheetGridLayout,
    area: CellRange,
    titles: &PrintTitlesSpec,
    body_w_pt: f64,
    body_h_pt: f64,
    print_x_scale: f64,
    print_y_scale: f64,
) -> f64 {
    if !ws.page_setup.fit_to_page {
        return (f64::from(ws.page_setup.scale) / 100.0).clamp(0.10, 4.0);
    }

    let mut scale = 1.0_f64;
    let rep_w = titles
        .repeat_cols
        .map(|(c0, c1)| grid.col_index.range_size(c0 as usize, (c1 + 1) as usize))
        .unwrap_or(0.0)
        * print_x_scale;
    let rep_h = titles
        .repeat_rows
        .map(|(r0, r1)| grid.row_index.range_size(r0 as usize, (r1 + 1) as usize))
        .unwrap_or(0.0)
        * print_y_scale;

    if let Some(fw) = ws.page_setup.fit_to_width
        && fw > 0
    {
        let total_w = grid
            .col_index
            .range_size(area.start.col as usize, (area.end.col + 1) as usize)
            * print_x_scale;
        let avail_total_w = (f64::from(fw) * body_w_pt - f64::from(fw.saturating_sub(1)) * rep_w)
            .max(body_w_pt * 0.25);
        if total_w > avail_total_w && total_w > 0.0 {
            scale = scale.min(avail_total_w / total_w);
        }
    }
    if let Some(fh) = ws.page_setup.fit_to_height
        && fh > 0
    {
        let total_h = grid
            .row_index
            .range_size(area.start.row as usize, (area.end.row + 1) as usize)
            * print_y_scale;
        let avail_total_h = (f64::from(fh) * body_h_pt - f64::from(fh.saturating_sub(1)) * rep_h)
            .max(body_h_pt * 0.25);
        if total_h > avail_total_h && total_h > 0.0 {
            scale = scale.min(avail_total_h / total_h);
        }
    }
    // Excel / SpreadsheetML quantize fitToPage zoom to integer percentages (floor to guarantee fit)
    let quantized = (scale * 100.0).floor() / 100.0;
    quantized.clamp(0.10, 1.0)
}

/// Compute the printable character capacity of a column width `w_pt` using the grid's
/// calibrated MDW and cell padding (`((w_pt - pad_pt) / mdw_pt).floor().max(1)`).
fn col_char_capacity(w_pt: f64, grid: &SheetGridLayout) -> usize {
    let mdw_pt = (grid.mdw_px * (72.0 / grid.config.dpi)).max(1.0);
    let pad_pt = grid.config.padding_px * (72.0 / grid.config.dpi);
    ((w_pt - pad_pt) / mdw_pt).floor().max(1.0) as usize
}

/// Format a cell's display text taking into account column width (width-adaptive `General`
/// rounding, accounting repeating fill, and numeric `###` overflow for non-General formats).
fn format_cell_display_for_layout(
    wb: &Workbook,
    eff_val: &crate::model::CellRawValue,
    style: &ResolvedCellStyle,
    w_pt: f64,
    grid: &SheetGridLayout,
    fonts: &mut FontManager,
) -> crate::numfmt::FormattedValue {
    let col_chars = col_char_capacity(w_pt, grid);
    let mut fmt_res = format_cell_value_for_width(
        eff_val,
        style.num_fmt_id,
        &wb.styles.num_fmts,
        &wb.shared_strings,
        wb.date1904,
        Some(col_chars),
    );
    let code = resolve_format_code(style.num_fmt_id, &wb.styles.num_fmts);
    let is_general = code.eq_ignore_ascii_case("General") || code == "G/通用格式";
    if fmt_res.is_numeric
        && matches!(eff_val, crate::model::CellRawValue::Number(_))
        && !is_general
        && !style.alignment.wrap_text
        && !style.alignment.shrink_to_fit
        && style.alignment.text_rotation == 0
        && !fmt_res.text.is_empty()
        && !fmt_res.text.starts_with('#')
    {
        let prefer_cjk = oxpage_font::is_cjk_family_name(&style.font_name);
        let loaded = fonts.resolve(&style.font_name, style.bold, style.italic, prefer_cjk);
        let text_w = loaded.measure_text_pt(&fmt_res.text, style.font_size_pt.max(4.0));
        if text_w > w_pt - 2.0 {
            fmt_res.text = "#".repeat(col_chars);
        }
    }
    fmt_res
}

fn paginate_and_compile_sheet(
    wb: &Workbook,
    sheet_idx: usize,
    ws: &Worksheet,
    grid: &SheetGridLayout,
    page_index_offset: usize,
    total_workbook_pages: Option<u32>,
    fonts: &mut FontManager,
) -> (Vec<ScenePage>, SheetLayoutSummary) {
    let (page_w, page_h) = paper_size_pt(ws.page_setup.paper_size, ws.page_setup.orientation);
    let ml = ws.page_margins.left * 72.0;
    let mr = ws.page_margins.right * 72.0;
    let mt = ws.page_margins.top * 72.0;
    let mb = ws.page_margins.bottom * 72.0;
    let body_w = (page_w - ml - mr).max(36.0);
    let body_h = (page_h - mt - mb).max(36.0);

    let area = resolve_print_area(wb, sheet_idx).unwrap_or_else(|| {
        let mut end_row = grid.used_rows.saturating_sub(1);
        let mut end_col = grid.used_cols.saturating_sub(1);
        // Ensure ws.drawings physical bounds (`twoCellAnchor`/`oneCellAnchor`/`absoluteAnchor`)
        // are always included inside the printable range so charts/images are never clipped off.
        for d in &ws.drawings {
            let [dx, dy, dw, dh] = grid.resolve_drawing_bounds_pt(&d.anchor);
            let right_c = grid.col_index.index_at_offset((dx + dw - 0.5).max(0.0)) as u32;
            let bottom_r = grid.row_index.index_at_offset((dy + dh - 0.5).max(0.0)) as u32;
            end_col = end_col.max(right_c);
            end_row = end_row.max(bottom_r);
        }
        // Extend automatic printable column extent for unwrapped left-aligned text cells that
        // visibly overflow right across empty non-merged columns (matching Excel/SpreadsheetML print area).
        if ws.cells.len() <= 50_000 {
            ws.cells.for_each_all(|coord, view| {
                if grid.merged_slaves.contains(&coord)
                    || grid.merge_by_master.contains_key(&coord)
                    || grid.row_index.size_of(coord.row as usize) <= 0.0
                    || grid.col_index.size_of(coord.col as usize) <= 0.0
                {
                    return;
                }
                let eff_val = view.effective_value();
                if matches!(
                    eff_val,
                    crate::model::CellRawValue::Empty | crate::model::CellRawValue::Number(_)
                ) {
                    return;
                }
                let style = resolve_cell_style(wb, ws, coord, view.style_id());
                if style.alignment.wrap_text
                    || style.alignment.shrink_to_fit
                    || style.alignment.text_rotation != 0
                {
                    return;
                }
                let eff_halign = match style.alignment.horizontal {
                    crate::model::HorizontalAlign::General => crate::model::HorizontalAlign::Left,
                    other => other,
                };
                if eff_halign != crate::model::HorizontalAlign::Left {
                    return;
                }
                let text = view
                    .display_text_cached()
                    .filter(|s| !s.is_empty())
                    .map(std::borrow::Cow::Borrowed)
                    .unwrap_or_else(|| {
                        std::borrow::Cow::Owned(
                            format_cell_value(
                                eff_val,
                                style.num_fmt_id,
                                &wb.styles.num_fmts,
                                &wb.shared_strings,
                                wb.date1904,
                            )
                            .text,
                        )
                    });
                if text.is_empty() {
                    return;
                }
                let cell_w = grid.col_index.size_of(coord.col as usize);
                let indent_pt = f64::from(style.alignment.indent) * crate::layout::INDENT_STEP_PT;
                let avail_w = (cell_w - 4.0 - indent_pt).max(1.0);
                let prefer_cjk = oxpage_font::is_cjk_family_name(&style.font_name)
                    || text.chars().any(oxpage_font::is_cjk_char);
                let loaded = fonts.resolve(&style.font_name, style.bold, style.italic, prefer_cjk);
                let text_w = loaded.measure_text_pt(&text, style.font_size_pt.max(4.0));
                if text_w > avail_w + 1.0 {
                    let mut rem = text_w - avail_w;
                    let mut c = coord.col + 1;
                    while rem > 0.5 && (c as usize) < grid.col_index.len() {
                        let nc = CellCoord::new(coord.row, c);
                        if grid.is_cell_occupied_or_merged(ws, nc) {
                            break;
                        }
                        end_col = end_col.max(c);
                        rem -= grid.col_index.size_of(c as usize);
                        c += 1;
                    }
                }
            });
        }
        if grid.used_rows == 0
            && grid.used_cols == 0
            && ws.drawings.is_empty()
            && ws.sparkline_groups.is_empty()
        {
            CellRange::new(CellCoord::new(0, 0), CellCoord::new(0, 0))
        } else {
            CellRange::new(CellCoord::new(0, 0), CellCoord::new(end_row, end_col))
        }
    });
    let titles = resolve_print_titles(wb, sheet_idx);
    let print_x_scale = print_horizontal_scale_for_workbook(wb, grid, fonts);
    let print_y_scale = print_vertical_scale_for_workbook(wb);

    // Reserve print row/column headings (`A..Z` top bar + `1..N` left bar) when `printOptions/@headings="1"`
    let show_headings = ws.print_options.headings;
    let row_hdr_w_base = if show_headings { 22.4 } else { 0.0 };
    let col_hdr_h_base = if show_headings { 14.5 } else { 0.0 };
    let eff_body_w = (body_w - row_hdr_w_base).max(36.0);
    let eff_body_h = (body_h - col_hdr_h_base).max(36.0);

    let scale = compute_print_scale(
        ws,
        grid,
        area,
        &titles,
        eff_body_w,
        eff_body_h,
        print_x_scale,
        print_y_scale,
    );
    let scale_x = scale * print_x_scale;
    let scale_y = scale * print_y_scale;
    let row_hdr_w = row_hdr_w_base * scale;
    let col_hdr_h = col_hdr_h_base * scale;

    let rep_col_w = titles
        .repeat_cols
        .map(|(c0, c1)| grid.col_index.range_size(c0 as usize, (c1 + 1) as usize))
        .unwrap_or(0.0);
    let rep_row_h = titles
        .repeat_rows
        .map(|(r0, r1)| grid.row_index.range_size(r0 as usize, (r1 + 1) as usize))
        .unwrap_or(0.0);

    let unscaled_col_limit = ((body_w - row_hdr_w) / scale_x).max(24.0);
    let unscaled_row_limit = ((body_h - col_hdr_h) / scale_y).max(24.0);

    let manual_row_breaks: BTreeSet<u32> = ws.row_breaks.iter().map(|b| b.id).collect();
    let manual_col_breaks: BTreeSet<u32> = ws.col_breaks.iter().map(|b| b.id).collect();

    let (row_bands, row_page_breaks) = compute_axis_bands(
        area.start.row,
        area.end.row,
        &grid.row_index,
        unscaled_row_limit,
        titles.repeat_rows,
        rep_row_h,
        &manual_row_breaks,
    );
    let (col_bands, col_page_breaks) = compute_axis_bands(
        area.start.col,
        area.end.col,
        &grid.col_index,
        unscaled_col_limit,
        titles.repeat_cols,
        rep_col_w,
        &manual_col_breaks,
    );

    // Order pages by DownThenOver vs OverThenDown (bounded by SecurityLimits::max_pages)
    let max_sheet_pages = oxpage_model::SecurityLimits::default().max_pages.max(1);
    let raw_tiles = row_bands.len().saturating_mul(col_bands.len());
    let capped_tiles = raw_tiles.min(max_sheet_pages);
    let mut tile_order: Vec<(usize, usize)> = Vec::with_capacity(capped_tiles);
    match ws.page_setup.page_order {
        PageOrder::DownThenOver => {
            'outer_d: for ci in 0..col_bands.len() {
                for ri in 0..row_bands.len() {
                    if tile_order.len() >= capped_tiles {
                        break 'outer_d;
                    }
                    tile_order.push((ri, ci));
                }
            }
        }
        PageOrder::OverThenDown => {
            'outer_o: for ri in 0..row_bands.len() {
                for ci in 0..col_bands.len() {
                    if tile_order.len() >= capped_tiles {
                        break 'outer_o;
                    }
                    tile_order.push((ri, ci));
                }
            }
        }
    }

    let total_sheet_pages = tile_order.len();
    let mut pages = Vec::with_capacity(total_sheet_pages);

    for (local_pg, (ri, ci)) in tile_order.into_iter().enumerate() {
        let (r0, r1) = row_bands[ri];
        let (c0, c1) = col_bands[ci];

        // Clamp repeated print titles strictly before `(r0, c0)` so repeated header rows/cols
        // NEVER overlap with the main body band on any page!
        let use_rep_rows = titles.repeat_rows.and_then(|(ra, rb)| {
            if r0 > ra {
                Some((ra, rb.min(r0 - 1)))
            } else {
                None
            }
        });
        let use_rep_cols = titles.repeat_cols.and_then(|(ca, cb)| {
            if c0 > ca {
                Some((ca, cb.min(c0 - 1)))
            } else {
                None
            }
        });

        let quantize_600 = true;
        let scaled_span = |dim: &crate::fenwick::DimensionIndex, a: u32, b: u32, s: f64| -> f64 {
            if !quantize_600 {
                return dim.range_size(a as usize, (b + 1) as usize) * s;
            }
            const DOT_PT: f64 = 72.0 / 600.0;
            let mut acc = 0.0;
            for idx in a..=b {
                let sz = dim.size_of(idx as usize);
                if sz > 0.0 {
                    acc += (sz * s / DOT_PT).round().max(1.0) * DOT_PT;
                }
            }
            acc
        };

        let main_w_scaled = scaled_span(&grid.col_index, c0, c1, scale_x);
        let main_h_scaled = scaled_span(&grid.row_index, r0, r1, scale_y);
        let rep_x_off = use_rep_cols
            .map(|(a, b)| scaled_span(&grid.col_index, a, b, scale_x))
            .unwrap_or(0.0);
        let rep_y_off = use_rep_rows
            .map(|(a, b)| scaled_span(&grid.row_index, a, b, scale_y))
            .unwrap_or(0.0);

        let tile_w_scaled = row_hdr_w + main_w_scaled + rep_x_off;
        let tile_h_scaled = col_hdr_h + main_h_scaled + rep_y_off;

        // Under scaled print (`scale < 1.0`, e.g. fitToPage), SpreadsheetML insets the grid origin by
        // half a scaled border width (`+0.24 pt`) so outer borders remain strictly inside margins.
        let scaled_inset = if scale < 0.999 { 0.24 } else { 0.0 };
        let base_ox = ml
            + scaled_inset
            + if ws.print_options.horizontal_centered {
                ((body_w - tile_w_scaled) * 0.5).max(0.0)
            } else {
                0.0
            };
        let base_oy = mt
            + scaled_inset
            + if ws.print_options.vertical_centered {
                ((body_h - tile_h_scaled) * 0.5).max(0.0)
            } else {
                0.0
            };
        let ox = base_ox + row_hdr_w;
        let oy = base_oy + col_hdr_h;

        let mut cmds = Vec::new();
        // White page canvas
        cmds.push(SceneCmd::FillPath {
            ops: rect_path_ops(0.0, 0.0, page_w, page_h),
            fill: FillStyle::Solid(Rgba::WHITE),
            bbox_pt: [0.0, 0.0, page_w, page_h],
            tag: Some("page_bg".to_string()),
        });

        // Render print row/column headings (`A..Z`, `1..N`) when `printOptions/@headings="1"`
        if show_headings {
            emit_print_headings(
                wb,
                grid,
                base_ox,
                base_oy,
                row_hdr_w,
                col_hdr_h,
                use_rep_rows,
                use_rep_cols,
                (r0, r1),
                (c0, c1),
                scale_x,
                scale_y,
                scale,
                fonts,
                &mut cmds,
            );
        }

        // Render optional repeated corner, top title rows, left title cols, and main band,
        // each clipped to its non-overlapping rectangle so header rows never bleed onto body rows.
        let bpad = 1.25 * scale;
        if let (Some((rr0, rr1)), Some((rc0, rc1))) = (use_rep_rows, use_rep_cols) {
            cmds.push(SceneCmd::PushClipRect {
                x: ox - bpad,
                y: oy - bpad,
                w: rep_x_off + bpad * 2.0,
                h: rep_y_off + bpad * 2.0,
            });
            emit_region_cmds(
                wb,
                sheet_idx,
                ws,
                grid,
                CellRange::new(CellCoord::new(rr0, rc0), CellCoord::new(rr1, rc1)),
                ox,
                oy,
                scale_x,
                scale_y,
                scale,
                ws.print_options.grid_lines,
                true,
                false,
                fonts,
                &mut cmds,
            );
            cmds.push(SceneCmd::PopClip);
        }
        if let Some((rr0, rr1)) = use_rep_rows {
            cmds.push(SceneCmd::PushClipRect {
                x: ox + rep_x_off - bpad,
                y: oy - bpad,
                w: main_w_scaled + bpad * 2.0,
                h: rep_y_off + bpad * 2.0,
            });
            emit_region_cmds(
                wb,
                sheet_idx,
                ws,
                grid,
                CellRange::new(CellCoord::new(rr0, c0), CellCoord::new(rr1, c1)),
                ox + rep_x_off,
                oy,
                scale_x,
                scale_y,
                scale,
                ws.print_options.grid_lines,
                true,
                false,
                fonts,
                &mut cmds,
            );
            cmds.push(SceneCmd::PopClip);
        }
        if let Some((rc0, rc1)) = use_rep_cols {
            cmds.push(SceneCmd::PushClipRect {
                x: ox - bpad,
                y: oy + rep_y_off - bpad,
                w: rep_x_off + bpad * 2.0,
                h: main_h_scaled + bpad * 2.0,
            });
            emit_region_cmds(
                wb,
                sheet_idx,
                ws,
                grid,
                CellRange::new(CellCoord::new(r0, rc0), CellCoord::new(r1, rc1)),
                ox,
                oy + rep_y_off,
                scale_x,
                scale_y,
                scale,
                ws.print_options.grid_lines,
                true,
                false,
                fonts,
                &mut cmds,
            );
            cmds.push(SceneCmd::PopClip);
        }

        // Main tile body + intersecting drawings/charts. On the rightmost column band, extend
        // the right clip edge to the printable page margin so slanted rotated text or right-side
        // borders aren't clipped off prematurely.
        let main_clip_w = if ci + 1 < col_bands.len() {
            main_w_scaled + bpad * 2.0
        } else {
            (ml + body_w - (ox + rep_x_off)).max(main_w_scaled) + bpad * 2.0
        };
        cmds.push(SceneCmd::PushClipRect {
            x: ox + rep_x_off - bpad,
            y: oy + rep_y_off - bpad,
            w: main_clip_w,
            h: main_h_scaled + bpad * 2.0,
        });
        emit_region_cmds(
            wb,
            sheet_idx,
            ws,
            grid,
            CellRange::new(CellCoord::new(r0, c0), CellCoord::new(r1, c1)),
            ox + rep_x_off,
            oy + rep_y_off,
            scale_x,
            scale_y,
            scale,
            ws.print_options.grid_lines,
            true,
            true,
            fonts,
            &mut cmds,
        );
        cmds.push(SceneCmd::PopClip);

        // Header & footer
        let page_num = ws.page_setup.first_page_number.unwrap_or(1) + (local_pg as u32);
        let hf_total_pages = total_workbook_pages.unwrap_or(total_sheet_pages as u32);
        emit_header_footer(
            wb,
            ws,
            page_w,
            page_h,
            ml,
            mr,
            page_num,
            hf_total_pages,
            fonts,
            &mut cmds,
        );

        pages.push(ScenePage {
            page_index: page_index_offset + local_pg,
            name: format!("{} (Page {})", ws.name, local_pg + 1),
            width_pt: page_w,
            height_pt: page_h,
            cmds,
        });
    }

    // Build quantitative summary for 10-metric comparison
    let col_widths_pt: Vec<f64> = (0..grid.used_cols as usize)
        .map(|c| grid.col_index.size_of(c))
        .collect();
    let row_heights_pt: Vec<f64> = (0..grid.used_rows as usize)
        .map(|r| grid.row_index.size_of(r))
        .collect();

    let mut cells_meta = Vec::with_capacity(ws.cells.len().min(100_000));
    ws.cells.for_each_all(|coord, view| {
        let [x_pt, y_pt, w_pt, h_pt] = grid.cell_rect_pt(coord);
        let mut style = resolve_cell_style(wb, ws, coord, view.style_id());
        apply_conditional_formatting(wb, sheet_idx, coord, &mut style);
        let eff_val = view.effective_value();
        let fmt_res = format_cell_display_for_layout(wb, eff_val, &style, w_pt, grid, fonts);
        let display_text = if !fmt_res.text.is_empty() {
            fmt_res.text
        } else {
            view.display_text_cached().unwrap_or_default().to_string()
        };
        let evaluated_text = view.formula().and_then(|f| {
            f.evaluated_value.as_ref().map(|ev| {
                format_cell_value(
                    ev,
                    style.num_fmt_id,
                    &wb.styles.num_fmts,
                    &wb.shared_strings,
                    wb.date1904,
                )
                .text
            })
        });
        cells_meta.push(CellLayoutInfo {
            row: coord.row,
            col: coord.col,
            x_pt,
            y_pt,
            w_pt,
            h_pt,
            display_text,
            formula: view.formula().map(|f| f.expr.clone()),
            evaluated_text,
            border_top: style.border.top.style,
            border_bottom: style.border.bottom.style,
            border_left: style.border.left.style,
            border_right: style.border.right.style,
        });
    });

    let chart_bounds_pt: Vec<[f64; 4]> = ws
        .drawings
        .iter()
        .filter(|d| matches!(d.kind, DrawingObjectKind::Chart { .. }))
        .map(|d| grid.resolve_drawing_bounds_pt(&d.anchor))
        .collect();

    let summary = SheetLayoutSummary {
        name: ws.name.clone(),
        sheet_index: sheet_idx,
        used_rows: grid.used_rows,
        used_cols: grid.used_cols,
        mdw_px: grid.mdw_px,
        col_widths_pt,
        row_heights_pt,
        cells: cells_meta,
        merged_ranges: ws.merge_cells.clone(),
        chart_bounds_pt,
        row_page_breaks,
        col_page_breaks,
        page_count: pages.len(),
        scale,
    };

    (pages, summary)
}

// ============================================================================
// 4-Quadrant Freeze Pane Viewport Compiler
// ============================================================================

/// Compile a live screen viewport of size `(vw, vh)` scrolled by `(scroll_x, scroll_y)`
/// with full 4-quadrant Freeze Pane support and O(log N) Fenwick Tree culling!
pub fn layout_viewport(
    wb: &Workbook,
    sheet_idx: usize,
    scroll_x: f64,
    scroll_y: f64,
    vw: f64,
    vh: f64,
    fonts: &mut FontManager,
) -> ScenePage {
    layout_viewport_with_config(
        wb,
        sheet_idx,
        scroll_x,
        scroll_y,
        vw,
        vh,
        &ColumnWidthConfig::default(),
        fonts,
    )
}

/// Compile a live screen viewport using the worksheet's persistent `DimensionIndex` cache
/// (mutable convenience wrapper over `layout_viewport`).
pub fn layout_viewport_cached(
    wb: &mut Workbook,
    sheet_idx: usize,
    scroll_x: f64,
    scroll_y: f64,
    vw: f64,
    vh: f64,
    fonts: &mut FontManager,
) -> ScenePage {
    layout_viewport_with_config(
        wb,
        sheet_idx,
        scroll_x,
        scroll_y,
        vw,
        vh,
        &ColumnWidthConfig::default(),
        fonts,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn layout_viewport_with_config(
    wb: &Workbook,
    sheet_idx: usize,
    scroll_x: f64,
    scroll_y: f64,
    vw: f64,
    vh: f64,
    cfg: &ColumnWidthConfig,
    fonts: &mut FontManager,
) -> ScenePage {
    let Some(ws) = wb.sheets.get(sheet_idx) else {
        return ScenePage {
            page_index: 0,
            name: "Empty".to_string(),
            width_pt: vw,
            height_pt: vh,
            cmds: Vec::new(),
        };
    };

    // Reuse persistent cached Fenwick Tree `SheetGridLayout` so repeated scrolling and
    // random jumps across 1M-row sheets run in < 1 ms!
    let grid = SheetGridLayout::get_or_build(wb, sheet_idx, cfg, fonts);
    let scale = (f64::from(ws.view.zoom_scale) / 100.0).clamp(0.25, 4.0);
    let sx = scroll_x.max(0.0);
    let sy = scroll_y.max(0.0);

    let mut cmds = Vec::new();
    cmds.push(SceneCmd::FillPath {
        ops: rect_path_ops(0.0, 0.0, vw, vh),
        fill: FillStyle::Solid(Rgba::WHITE),
        bbox_pt: [0.0, 0.0, vw, vh],
        tag: Some("viewport_bg".to_string()),
    });

    // Determine frozen column/row counts
    let (freeze_cols, freeze_rows) = match ws.view.pane {
        Some(ref p) if matches!(p.state, PaneState::Frozen | PaneState::FrozenSplit) => (
            (p.x_split.max(0.0).round() as u32).min(grid.col_index.len() as u32),
            (p.y_split.max(0.0).round() as u32).min(grid.row_index.len() as u32),
        ),
        _ => (0, 0),
    };

    let freeze_w = grid.col_index.offset_of(freeze_cols as usize) * scale;
    let freeze_h = grid.row_index.offset_of(freeze_rows as usize) * scale;
    let show_grid = ws.view.show_grid_lines;

    let body_clip_x = freeze_w.min(vw);
    let body_clip_y = freeze_h.min(vh);
    let body_clip_w = (vw - body_clip_x).max(0.0);
    let body_clip_h = (vh - body_clip_y).max(0.0);

    // O(log N) Fenwick culling for scrollable body
    let scroll_start_x_sheet = grid.col_index.offset_of(freeze_cols as usize) + sx / scale;
    let scroll_end_x_sheet = scroll_start_x_sheet + body_clip_w / scale;
    let scroll_start_y_sheet = grid.row_index.offset_of(freeze_rows as usize) + sy / scale;
    let scroll_end_y_sheet = scroll_start_y_sheet + body_clip_h / scale;

    let (vis_c0, vis_c1) = grid
        .col_index
        .visible_range(scroll_start_x_sheet, scroll_end_x_sheet)
        .unwrap_or((freeze_cols as usize, freeze_cols as usize));
    let (vis_r0, vis_r1) = grid
        .row_index
        .visible_range(scroll_start_y_sheet, scroll_end_y_sheet)
        .unwrap_or((freeze_rows as usize, freeze_rows as usize));

    let body_c0 = (vis_c0 as u32).max(freeze_cols);
    let body_c1 = (vis_c1 as u32).max(body_c0);
    let body_r0 = (vis_r0 as u32).max(freeze_rows);
    let body_r1 = (vis_r1 as u32).max(body_r0);

    // Quadrant 1: Scrollable Body (bottom-right)
    if body_clip_w > 0.0 && body_clip_h > 0.0 {
        cmds.push(SceneCmd::PushClipRect {
            x: body_clip_x,
            y: body_clip_y,
            w: body_clip_w,
            h: body_clip_h,
        });
        let ox = body_clip_x
            + (grid.col_index.offset_of(body_c0 as usize) - scroll_start_x_sheet) * scale;
        let oy = body_clip_y
            + (grid.row_index.offset_of(body_r0 as usize) - scroll_start_y_sheet) * scale;
        emit_region_cmds(
            wb,
            sheet_idx,
            ws,
            &grid,
            CellRange::new(
                CellCoord::new(body_r0, body_c0),
                CellCoord::new(body_r1, body_c1),
            ),
            ox,
            oy,
            scale,
            scale,
            scale,
            show_grid,
            false,
            true,
            fonts,
            &mut cmds,
        );
        cmds.push(SceneCmd::PopClip);
    }

    // Quadrant 2: Frozen Top Header (top-right, scrolls horizontally)
    if freeze_rows > 0 && body_clip_w > 0.0 {
        cmds.push(SceneCmd::PushClipRect {
            x: body_clip_x,
            y: 0.0,
            w: body_clip_w,
            h: body_clip_y,
        });
        let ox = body_clip_x
            + (grid.col_index.offset_of(body_c0 as usize) - scroll_start_x_sheet) * scale;
        emit_region_cmds(
            wb,
            sheet_idx,
            ws,
            &grid,
            CellRange::new(
                CellCoord::new(0, body_c0),
                CellCoord::new(freeze_rows - 1, body_c1),
            ),
            ox,
            0.0,
            scale,
            scale,
            scale,
            show_grid,
            false,
            false,
            fonts,
            &mut cmds,
        );
        cmds.push(SceneCmd::PopClip);
    }

    // Quadrant 3: Frozen Left Header (bottom-left, scrolls vertically)
    if freeze_cols > 0 && body_clip_h > 0.0 {
        cmds.push(SceneCmd::PushClipRect {
            x: 0.0,
            y: body_clip_y,
            w: body_clip_x,
            h: body_clip_h,
        });
        let oy = body_clip_y
            + (grid.row_index.offset_of(body_r0 as usize) - scroll_start_y_sheet) * scale;
        emit_region_cmds(
            wb,
            sheet_idx,
            ws,
            &grid,
            CellRange::new(
                CellCoord::new(body_r0, 0),
                CellCoord::new(body_r1, freeze_cols - 1),
            ),
            0.0,
            oy,
            scale,
            scale,
            scale,
            show_grid,
            false,
            false,
            fonts,
            &mut cmds,
        );
        cmds.push(SceneCmd::PopClip);
    }

    // Quadrant 4: Frozen Top-Left Corner (fixed)
    if freeze_cols > 0 && freeze_rows > 0 {
        cmds.push(SceneCmd::PushClipRect {
            x: 0.0,
            y: 0.0,
            w: body_clip_x,
            h: body_clip_y,
        });
        emit_region_cmds(
            wb,
            sheet_idx,
            ws,
            &grid,
            CellRange::new(
                CellCoord::new(0, 0),
                CellCoord::new(freeze_rows - 1, freeze_cols - 1),
            ),
            0.0,
            0.0,
            scale,
            scale,
            scale,
            show_grid,
            false,
            false,
            fonts,
            &mut cmds,
        );
        cmds.push(SceneCmd::PopClip);
    }

    // Draw crisp freeze pane divider lines
    if freeze_cols > 0 && body_clip_x > 0.0 && body_clip_x < vw {
        cmds.push(SceneCmd::StrokePath {
            ops: vec![
                PathOp::MoveTo(body_clip_x, 0.0),
                PathOp::LineTo(body_clip_x, vh),
            ],
            stroke: StrokeStyle {
                color: FREEZE_LINE_COLOR,
                width_pt: 1.0,
                dash: Vec::new(),
                round_cap: false,
            },
            tag: Some("freeze_divider_v".to_string()),
        });
    }
    if freeze_rows > 0 && body_clip_y > 0.0 && body_clip_y < vh {
        cmds.push(SceneCmd::StrokePath {
            ops: vec![
                PathOp::MoveTo(0.0, body_clip_y),
                PathOp::LineTo(vw, body_clip_y),
            ],
            stroke: StrokeStyle {
                color: FREEZE_LINE_COLOR,
                width_pt: 1.0,
                dash: Vec::new(),
                round_cap: false,
            },
            tag: Some("freeze_divider_h".to_string()),
        });
    }

    ScenePage {
        page_index: sheet_idx,
        name: ws.name.clone(),
        width_pt: vw,
        height_pt: vh,
        cmds,
    }
}

// ============================================================================
// Region Scene Compiler (Fills -> Gridlines -> Borders -> Text -> Drawings)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn emit_region_cmds(
    wb: &Workbook,
    sheet_idx: usize,
    ws: &Worksheet,
    grid: &SheetGridLayout,
    region: CellRange,
    origin_x_pt: f64,
    origin_y_pt: f64,
    scale_x: f64,
    scale_y: f64,
    scale: f64,
    show_grid_lines: bool,
    is_print: bool,
    include_drawings: bool,
    fonts: &mut FontManager,
    cmds: &mut Vec<SceneCmd>,
) {
    let reg_x0 = grid.col_index.offset_of(region.start.col as usize);
    let reg_y0 = grid.row_index.offset_of(region.start.row as usize);
    let reg_w = grid
        .col_index
        .range_size(region.start.col as usize, (region.end.col + 1) as usize);
    let reg_h = grid
        .row_index
        .range_size(region.start.row as usize, (region.end.row + 1) as usize);

    // SpreadsheetML exports PDF at 600 DPI, quantizing each row height and column width to integer
    // printer dots (`0.12 pt`) across both 100% and scaled (fitToPage) prints.
    let quantize_600_dpi = is_print;
    let row_count = (region.end.row.saturating_sub(region.start.row) + 1) as usize;
    let col_count = (region.end.col.saturating_sub(region.start.col) + 1) as usize;
    let (row_y_edges, col_x_edges) = if quantize_600_dpi {
        const DOT_PT: f64 = 72.0 / 600.0;
        let mut ry = Vec::with_capacity(row_count + 1);
        let mut y_acc = origin_y_pt;
        ry.push(y_acc);
        for r in region.start.row..=region.end.row {
            let h = grid.row_index.size_of(r as usize);
            let qh = if h > 0.0 {
                (h * scale_y / DOT_PT).round().max(1.0) * DOT_PT
            } else {
                0.0
            };
            y_acc += qh;
            ry.push(y_acc);
        }
        let mut cx = Vec::with_capacity(col_count + 1);
        let mut x_acc = origin_x_pt;
        cx.push(x_acc);
        for c in region.start.col..=region.end.col {
            let w = grid.col_index.size_of(c as usize);
            let qw = if w > 0.0 {
                (w * scale_x / DOT_PT).round().max(1.0) * DOT_PT
            } else {
                0.0
            };
            x_acc += qw;
            cx.push(x_acc);
        }
        (Some(ry), Some(cx))
    } else {
        (None, None)
    };

    let eff_scale_x = if let Some(ref cx) = col_x_edges
        && reg_w > 0.0
    {
        (cx[col_count] - origin_x_pt) / reg_w
    } else {
        scale_x
    };
    let eff_scale_y = if let Some(ref ry) = row_y_edges
        && reg_h > 0.0
    {
        (ry[row_count] - origin_y_pt) / reg_h
    } else {
        scale_y
    };

    let row_edge_y = |r: u32| -> f64 {
        if let Some(ref ry) = row_y_edges
            && r >= region.start.row
            && (r - region.start.row) as usize <= row_count
        {
            ry[(r - region.start.row) as usize]
        } else {
            origin_y_pt + (grid.row_index.offset_of(r as usize) - reg_y0) * eff_scale_y
        }
    };
    let col_edge_x = |c: u32| -> f64 {
        if let Some(ref cx) = col_x_edges
            && c >= region.start.col
            && (c - region.start.col) as usize <= col_count
        {
            cx[(c - region.start.col) as usize]
        } else {
            origin_x_pt + (grid.col_index.offset_of(c as usize) - reg_x0) * eff_scale_x
        }
    };

    let to_page_x = |sheet_x: f64| origin_x_pt + (sheet_x - reg_x0) * eff_scale_x;
    let to_page_y = |sheet_y: f64| origin_y_pt + (sheet_y - reg_y0) * eff_scale_y;
    let reg_w_page = col_edge_x(region.end.col + 1) - origin_x_pt;
    let reg_h_page = row_edge_y(region.end.row + 1) - origin_y_pt;

    // Cache resolved styles for cells inside this region (plus 1-cell border ring if needed)
    let mut style_cache: HashMap<CellCoord, ResolvedCellStyle> = HashMap::new();
    for r in region.start.row..=region.end.row {
        if grid.row_index.size_of(r as usize) <= 0.0 {
            continue;
        }
        for c in region.start.col..=region.end.col {
            if grid.col_index.size_of(c as usize) <= 0.0 {
                continue;
            }
            let coord = CellCoord::new(r, c);
            let style_id = ws.cells.get_style_id(r, c);
            let mut st = resolve_cell_style(wb, ws, coord, style_id);
            apply_conditional_formatting(wb, sheet_idx, coord, &mut st);
            style_cache.insert(coord, st);
        }
    }

    // Pass 1: Gridlines (under fills/borders so filled cells cover gridlines cleanly;
    // deduplicate collapsed hidden-row/col offsets).
    if show_grid_lines && reg_w > 0.0 && reg_h > 0.0 {
        let mut grid_ops = Vec::new();
        let mut last_y = f64::NEG_INFINITY;
        for r in region.start.row..=region.end.row + 1 {
            let y = row_edge_y(r);
            if (y - last_y).abs() > 1e-4 {
                grid_ops.push(PathOp::MoveTo(origin_x_pt, y));
                grid_ops.push(PathOp::LineTo(origin_x_pt + reg_w_page, y));
                last_y = y;
            }
        }
        let mut last_x = f64::NEG_INFINITY;
        for c in region.start.col..=region.end.col + 1 {
            let x = col_edge_x(c);
            if (x - last_x).abs() > 1e-4 {
                grid_ops.push(PathOp::MoveTo(x, origin_y_pt));
                grid_ops.push(PathOp::LineTo(x, origin_y_pt + reg_h_page));
                last_x = x;
            }
        }
        let (gl_color, gl_width) = if is_print {
            if ws.print_options.headings {
                (Rgba::BLACK, 0.96 * scale)
            } else {
                (PRINT_GRIDLINE_COLOR, 0.96 * scale)
            }
        } else {
            (GRIDLINE_COLOR, 0.45 * scale)
        };
        cmds.push(SceneCmd::StrokePath {
            ops: grid_ops,
            stroke: StrokeStyle {
                color: gl_color,
                width_pt: gl_width,
                dash: Vec::new(),
                round_cap: false,
            },
            tag: Some("gridlines".to_string()),
        });
        // SpreadsheetML frames printed gridline regions with a crisp 1.0 pt black outer border.
        if is_print && !ws.print_options.headings {
            cmds.push(SceneCmd::StrokePath {
                ops: rect_path_ops(origin_x_pt, origin_y_pt, reg_w_page, reg_h_page),
                stroke: StrokeStyle {
                    color: Rgba::BLACK,
                    width_pt: 1.0 * scale,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("gridlines_outer_frame".to_string()),
            });
        }
    }

    // Pass 2: Cell Fills, Conditional Formatting DataBars & Vector IconSets
    for r in region.start.row..=region.end.row {
        if grid.row_index.size_of(r as usize) <= 0.0 {
            continue;
        }
        for c in region.start.col..=region.end.col {
            if grid.col_index.size_of(c as usize) <= 0.0 {
                continue;
            }
            let coord = CellCoord::new(r, c);
            if grid.merged_slaves.contains(&coord) {
                continue;
            }
            let Some(st) = style_cache.get(&coord) else {
                continue;
            };
            let [sx, sy, sw, sh] = grid.cell_rect_pt(coord);
            if sw <= 0.0 || sh <= 0.0 {
                continue;
            }
            let px = to_page_x(sx);
            let py = to_page_y(sy);
            let pw = sw * eff_scale_x;
            let ph = sh * eff_scale_y;

            // Merged cells clear underlying gridlines with white fill if no explicit fill
            if !matches!(st.fill, FillStyle::None) {
                cmds.push(SceneCmd::FillPath {
                    ops: rect_path_ops(px, py, pw, ph),
                    fill: st.fill.clone(),
                    bbox_pt: [px, py, px + pw, py + ph],
                    tag: Some("cell_fill".to_string()),
                });
            } else if grid.merge_by_master.contains_key(&coord) && show_grid_lines {
                cmds.push(SceneCmd::FillPath {
                    ops: rect_path_ops(
                        px + 0.3,
                        py + 0.3,
                        (pw - 0.6).max(0.0),
                        (ph - 0.6).max(0.0),
                    ),
                    fill: FillStyle::Solid(Rgba::WHITE),
                    bbox_pt: [px, py, px + pw, py + ph],
                    tag: Some("merge_mask".to_string()),
                });
            }

            if let Some(ref db) = st.data_bar {
                emit_cf_data_bar(cmds, px, py, pw, ph, db, scale);
            }

            if let Some(ref ic) = st.icon_badge {
                emit_cf_icon_badge(cmds, px, py, pw, ph, ic, scale);
            }
        }
    }

    // Pass 2.5: Excel Sparklines (`<x14:sparklineGroups>` inside target cells)
    if !ws.sparkline_groups.is_empty() {
        emit_sparklines_for_region(
            wb,
            sheet_idx,
            ws,
            grid,
            region,
            &to_page_x,
            &to_page_y,
            eff_scale_x,
            eff_scale_y,
            scale,
            cmds,
        );
    }

    // Pass 3: Conflict-Resolved Cell Borders (Horizontal, Vertical, Slanted Rotated, Diagonal)
    for r in region.start.row..=region.end.row {
        if grid.row_index.size_of(r as usize) <= 0.0 {
            continue;
        }
        let y_top = row_edge_y(r);
        let y_bot = row_edge_y(r + 1);
        let row_h_page = (y_bot - y_top).max(0.0);

        for c in region.start.col..=region.end.col {
            if grid.col_index.size_of(c as usize) <= 0.0 {
                continue;
            }
            let x_left = col_edge_x(c);
            let x_right = col_edge_x(c + 1);
            let coord = CellCoord::new(r, c);
            let cur_st = style_cache.get(&coord);
            let cur_b = cur_st.map(|s| s.border).unwrap_or_default();
            let cur_rot = cur_st.map(|s| s.alignment.text_rotation).unwrap_or(0);
            let is_slanted = cur_rot != 0 && cur_rot != 255 && cur_rot.abs() < 89;
            let slant_shift = if is_slanted && row_h_page > 0.5 {
                let dx =
                    (row_h_page / f64::from(cur_rot).abs().to_radians().tan()).min(300.0 * scale);
                if cur_rot > 0 { dx } else { -dx }
            } else {
                0.0
            };

            // Top edge (shared with row r - 1)
            let prev_bot = if r > region.start.row {
                style_cache
                    .get(&CellCoord::new(r - 1, c))
                    .map(|s| s.border.bottom)
                    .unwrap_or_default()
            } else {
                ResolvedBorderSide::default()
            };
            let top_win = resolve_shared_border(prev_bot, cur_b.top);
            if top_win.style != BorderStyleKind::None {
                let (tx0, tx1) = if is_slanted {
                    if slant_shift > 0.0 {
                        (x_left, x_right + slant_shift)
                    } else {
                        (x_left + slant_shift, x_right)
                    }
                } else {
                    (x_left, x_right)
                };
                emit_border_segment(cmds, tx0, y_top, tx1, y_top, top_win, scale, is_print);
            }

            // Bottom edge (only emit on last row of region so shared edges aren't double-drawn)
            if r == region.end.row && cur_b.bottom.style != BorderStyleKind::None {
                emit_border_segment(
                    cmds,
                    x_left,
                    y_bot,
                    x_right,
                    y_bot,
                    cur_b.bottom,
                    scale,
                    is_print,
                );
            }

            // Left edge (shared with col c - 1)
            let prev_right = if c > region.start.col {
                style_cache
                    .get(&CellCoord::new(r, c - 1))
                    .map(|s| s.border.right)
                    .unwrap_or_default()
            } else {
                ResolvedBorderSide::default()
            };
            let left_win = resolve_shared_border(prev_right, cur_b.left);
            if left_win.style != BorderStyleKind::None {
                if is_slanted {
                    emit_border_segment(
                        cmds,
                        x_left + slant_shift,
                        y_top,
                        x_left,
                        y_bot,
                        left_win,
                        scale,
                        is_print,
                    );
                } else {
                    emit_border_segment(
                        cmds, x_left, y_top, x_left, y_bot, left_win, scale, is_print,
                    );
                }
            }

            // Right edge (only emit on last col of region, or for slanted rotated cells)
            if (c == region.end.col || is_slanted) && cur_b.right.style != BorderStyleKind::None {
                if is_slanted {
                    emit_border_segment(
                        cmds,
                        x_right + slant_shift,
                        y_top,
                        x_right,
                        y_bot,
                        cur_b.right,
                        scale,
                        is_print,
                    );
                } else {
                    emit_border_segment(
                        cmds,
                        x_right,
                        y_top,
                        x_right,
                        y_bot,
                        cur_b.right,
                        scale,
                        is_print,
                    );
                }
            }

            // Diagonal borders
            if cur_b.diagonal.style != BorderStyleKind::None {
                if cur_b.diagonal_down {
                    emit_border_segment(
                        cmds,
                        x_left,
                        y_top,
                        x_right,
                        y_bot,
                        cur_b.diagonal,
                        scale,
                        is_print,
                    );
                }
                if cur_b.diagonal_up {
                    emit_border_segment(
                        cmds,
                        x_left,
                        y_bot,
                        x_right,
                        y_top,
                        cur_b.diagonal,
                        scale,
                        is_print,
                    );
                }
            }
        }
    }

    // Pass 4: Cell Text & Office DISPIMG (using unified compact+rich range slicing with lazy formatting)
    ws.cells.for_each_in_range(
        region.start.row,
        region.end.row,
        region.start.col,
        region.end.col,
        |coord, view| {
            if grid.row_index.size_of(coord.row as usize) <= 0.0
                || grid.col_index.size_of(coord.col as usize) <= 0.0
            {
                return;
            }
            if grid.merged_slaves.contains(&coord) {
                return;
            }
            let Some(st) = style_cache.get(&coord) else {
                return;
            };
            let cell_rect = grid.cell_rect_pt(coord);

            // Check Office DISPIMG("ID_...", ...) before text rendering
            let formula_expr = view.formula().map(|f| f.expr.as_str());
            let eff_val = view.effective_value();
            let col_chars = col_char_capacity(cell_rect[2], grid);
            let fmt_res = format_cell_value_for_width(
                eff_val,
                st.num_fmt_id,
                &wb.styles.num_fmts,
                &wb.shared_strings,
                wb.date1904,
                Some(col_chars),
            );
            let display = if !fmt_res.text.is_empty() {
                fmt_res.text
            } else {
                view.display_text_cached().unwrap_or_default().to_string()
            };

            if !wb.disp_images.is_empty()
                && let Some((img_id, disp_mode)) = extract_dispimg_call(formula_expr, &display)
                && let Some(media_key) = wb.disp_images.get(img_id)
            {
                let px = to_page_x(cell_rect[0]);
                let py = to_page_y(cell_rect[1]);
                let pw = cell_rect[2] * scale_x;
                let ph = cell_rect[3] * scale_y;
                let pad = (1.5 * scale).min(pw * 0.15).min(ph * 0.15);
                let mut bx0 = px + pad;
                let mut by0 = py + pad;
                let mut bx1 = (px + pw - pad).max(bx0 + 1.0);
                let mut by1 = (py + ph - pad).max(by0 + 1.0);
                // WPS DISPIMG mode 1 (default) preserves natural aspect ratio centered inside the cell;
                // mode 0 stretches to fill the cell rectangle.
                if disp_mode != 0
                    && let Some(raw_bytes) = wb.media.get(media_key)
                    && let Some((iw, ih)) = image_dimensions_from_bytes(raw_bytes)
                    && iw > 0
                    && ih > 0
                {
                    let avail_w = bx1 - bx0;
                    let avail_h = by1 - by0;
                    let img_ratio = f64::from(iw) / f64::from(ih);
                    let cell_ratio = avail_w / avail_h;
                    let (fit_w, fit_h) = if img_ratio > cell_ratio {
                        (avail_w, avail_w / img_ratio)
                    } else {
                        (avail_h * img_ratio, avail_h)
                    };
                    bx0 += (avail_w - fit_w) * 0.5;
                    by0 += (avail_h - fit_h) * 0.5;
                    bx1 = bx0 + fit_w;
                    by1 = by0 + fit_h;
                }
                cmds.push(SceneCmd::DrawImage {
                    bbox_pt: [bx0, by0, bx1, by1],
                    transform: Affine2D::identity(),
                    crop: [0.0, 0.0, 0.0, 0.0],
                    alpha: 1.0,
                    grayscale: false,
                    clip_ops: None,
                    media_key: media_key.clone(),
                });
                return;
            }

            if st.data_bar.as_ref().is_some_and(|d| !d.show_value)
                || st.icon_badge.as_ref().is_some_and(|ic| !ic.show_value)
            {
                return;
            }
            if display.is_empty() {
                return;
            }

            // Inset left edge when an IconSet glyph occupies the left side of the cell
            let mut text_rect = cell_rect;
            if st.icon_badge.is_some() {
                let icon_reserve =
                    ((cell_rect[3] - 4.0).clamp(5.0, 10.5) + 4.5).min(cell_rect[2] * 0.4);
                text_rect[0] += icon_reserve;
                text_rect[2] = (text_rect[2] - icon_reserve).max(1.0);
            }

            let text_color = fmt_res.color.unwrap_or(st.font_color);
            let rich_runs = match eff_val {
                CellRawValue::SharedString(idx) => {
                    wb.shared_strings.get(*idx).and_then(|s| s.rich.as_deref())
                }
                CellRawValue::RichText(runs) if !runs.is_empty() => Some(runs.as_slice()),
                _ => None,
            };
            let layout = if let Some(runs) = rich_runs
                && st.alignment.text_rotation == 0
                && !st.alignment.shrink_to_fit
            {
                layout_cell_rich_text(runs, wb, st, text_rect, fonts)
            } else {
                layout_cell_text(
                    &display,
                    eff_val,
                    fmt_res.is_numeric,
                    st,
                    coord,
                    text_rect,
                    grid,
                    ws,
                    fonts,
                )
            };

            let clip_x = to_page_x(layout.clip_x_pt);
            let clip_y = to_page_y(cell_rect[1]);
            let clip_w = layout.clip_w_pt * eff_scale_x;
            let clip_h = cell_rect[3] * eff_scale_y;

            // For multi-line wrapped cells rendered in print mode, each visual line advances by
            // that line's dominant font vertical print scale rather than the workbook Normal font's
            // vertical scale (so e.g. Calibri 11pt wraps at 14.5 pt inside a 宋体 sheet, and rich-text
            // mixed runs advance each line by its own font's natural print scale).
            let mut per_line_y_page: Vec<f64> = Vec::new();
            if is_print && st.alignment.wrap_text && st.alignment.text_rotation == 0 {
                let max_lidx = layout.lines.iter().map(|l| l.line_idx).max().unwrap_or(0);
                if max_lidx > 0 {
                    let mut line_base_sheet = vec![0.0_f64; max_lidx + 1];
                    let mut line_v_scale = vec![eff_scale_y; max_lidx + 1];
                    let mut line_max_sz = vec![0.0_f64; max_lidx + 1];
                    for l in &layout.lines {
                        let idx = l.line_idx;
                        line_base_sheet[idx] = l.y_baseline_pt;
                        if l.size_pt >= line_max_sz[idx] {
                            line_max_sz[idx] = l.size_pt;
                            let fn_ref = l.font_name.as_deref().unwrap_or(&st.font_name);
                            line_v_scale[idx] =
                                scale * font_vertical_print_scale(fn_ref, l.size_pt, None);
                        }
                    }
                    per_line_y_page.resize(max_lidx + 1, 0.0);
                    per_line_y_page[0] = to_page_y(line_base_sheet[0]);
                    for idx in 1..=max_lidx {
                        let dy_sheet = line_base_sheet[idx] - line_base_sheet[idx - 1];
                        per_line_y_page[idx] =
                            per_line_y_page[idx - 1] + dy_sheet * line_v_scale[idx];
                    }
                }
            }

            cmds.push(SceneCmd::PushClipRect {
                x: clip_x,
                y: clip_y,
                w: clip_w,
                h: clip_h,
            });
            for line in layout.lines {
                let px = to_page_x(line.x_pt);
                let py = if !per_line_y_page.is_empty() && line.line_idx < per_line_y_page.len() {
                    per_line_y_page[line.line_idx]
                } else {
                    to_page_y(line.y_baseline_pt)
                };
                let tf = if line.transform == Affine2D::identity() {
                    Affine2D::identity()
                } else {
                    // Transform rotation pivot from sheet space into page space using `(eff_scale_x, eff_scale_y)`
                    Affine2D::translate(
                        origin_x_pt - reg_x0 * eff_scale_x,
                        origin_y_pt - reg_y0 * eff_scale_y,
                    )
                    .multiply(Affine2D::scale(eff_scale_x, eff_scale_y))
                    .multiply(line.transform)
                    .multiply(Affine2D::scale(1.0 / eff_scale_x, 1.0 / eff_scale_y))
                    .multiply(Affine2D::translate(
                        -(origin_x_pt - reg_x0 * eff_scale_x),
                        -(origin_y_pt - reg_y0 * eff_scale_y),
                    ))
                };
                cmds.push(SceneCmd::DrawText(SceneText {
                    text: line.text,
                    font: line.font_name.unwrap_or_else(|| st.font_name.clone()),
                    size_pt: line.size_pt * scale,
                    color: line.color.unwrap_or(text_color),
                    bold: line.bold.unwrap_or(st.bold),
                    italic: line.italic.unwrap_or(st.italic),
                    x_pt: px,
                    y_baseline_pt: py,
                    width_pt: line.width_pt * scale,
                    transform: tf,
                }));
            }
            cmds.push(SceneCmd::PopClip);
        },
    );

    // Pass 4b: Cell Comment Indicator Triangles (4.5 pt standard red top-right corner triangle)
    if !ws.comments.is_empty() {
        for &(r, c) in ws.comments.keys() {
            if r < region.start.row
                || r > region.end.row
                || c < region.start.col
                || c > region.end.col
            {
                continue;
            }
            if grid.row_index.size_of(r as usize) <= 0.0
                || grid.col_index.size_of(c as usize) <= 0.0
            {
                continue;
            }
            let coord = CellCoord::new(r, c);
            if grid.merged_slaves.contains(&coord) {
                continue;
            }
            let [sx, sy, sw, sh] = grid.cell_rect_pt(coord);
            let px = to_page_x(sx);
            let py = to_page_y(sy);
            let pw = sw * eff_scale_x;
            let ph = sh * eff_scale_y;
            let tri = (4.5 * scale).min(pw * 0.5).min(ph * 0.5);
            if tri > 0.5 {
                let x_right = px + pw;
                cmds.push(SceneCmd::FillPath {
                    ops: vec![
                        PathOp::MoveTo(x_right - tri, py),
                        PathOp::LineTo(x_right, py),
                        PathOp::LineTo(x_right, py + tri),
                        PathOp::Close,
                    ],
                    fill: FillStyle::Solid(Rgba::rgb(0xFF, 0x00, 0x00)),
                    bbox_pt: [x_right - tri, py, x_right, py + tri],
                    tag: Some("comment_indicator".to_string()),
                });
            }
        }
    }

    // Pass 5: Drawings, Pictures, Charts & Shapes intersecting this region
    // Clipped cleanly to the region's page rectangle so wide charts slice cleanly across page boundaries!
    if include_drawings && !ws.drawings.is_empty() {
        let reg_x1 = reg_x0 + reg_w;
        let reg_y1 = reg_y0 + reg_h;

        let mut pushed_clip = false;
        for obj in &ws.drawings {
            let [dx, dy, dw, dh] = grid.resolve_drawing_bounds_pt(&obj.anchor);
            // Intersection check in sheet space
            if dx + dw < reg_x0 || dx > reg_x1 || dy + dh < reg_y0 || dy > reg_y1 {
                continue;
            }
            if !pushed_clip {
                cmds.push(SceneCmd::PushClipRect {
                    x: origin_x_pt,
                    y: origin_y_pt,
                    w: reg_w * scale_x,
                    h: reg_h * scale_y,
                });
                pushed_clip = true;
            }
            let px = to_page_x(dx);
            let py = to_page_y(dy);
            // In SpreadsheetML print output, `oneCellAnchor` pictures preserve exact physical extent
            // `(cx, cy) * scale`, whereas `twoCellAnchor` and `absoluteAnchor` follow grid print scale.
            let is_one_cell_pic = matches!(obj.anchor, DrawingAnchor::OneCell { .. })
                && matches!(obj.kind, DrawingObjectKind::Picture { .. });
            let pw = if is_one_cell_pic {
                dw * scale
            } else {
                dw * eff_scale_x
            };
            let ph = if is_one_cell_pic {
                dh * scale
            } else {
                dh * eff_scale_y
            };

            match &obj.kind {
                DrawingObjectKind::Picture { media_key, .. } => {
                    cmds.push(SceneCmd::DrawImage {
                        bbox_pt: [px, py, px + pw, py + ph],
                        transform: Affine2D::identity(),
                        crop: [0.0, 0.0, 0.0, 0.0],
                        alpha: 1.0,
                        grayscale: false,
                        clip_ops: None,
                        media_key: media_key.clone(),
                    });
                }
                DrawingObjectKind::Chart { chart, .. } => {
                    // OOXML ChartSpace has an opaque white background and subtle thin frame
                    // by default so overlapping charts occlude properly in DrawingML z-order.
                    // SpreadsheetML prints chart frames with a slight vertical print inset (~2.8 pt top+bottom).
                    let chart_h = if is_print && ph > 24.0 {
                        (ph - 5.6 * scale).max(12.0)
                    } else {
                        ph
                    };
                    let chart_ops = rect_path_ops(px, py, pw, chart_h);
                    cmds.push(SceneCmd::PushClipRect {
                        x: px,
                        y: py,
                        w: pw,
                        h: chart_h,
                    });
                    cmds.push(SceneCmd::FillPath {
                        ops: chart_ops.clone(),
                        fill: FillStyle::Solid(Rgba::WHITE),
                        bbox_pt: [px, py, px + pw, py + chart_h],
                        tag: Some("chart_bg".to_string()),
                    });
                    let theme_accents = if wb.theme.colors.len() >= 10 {
                        Some([
                            wb.theme.colors[4],
                            wb.theme.colors[5],
                            wb.theme.colors[6],
                            wb.theme.colors[7],
                            wb.theme.colors[8],
                            wb.theme.colors[9],
                        ])
                    } else {
                        None
                    };
                    let chart_opts = ChartRenderOptions {
                        theme_accents,
                        base_font_pt: 10.0 * scale,
                        title_font_pt: 18.0 * scale,
                        draw_outer_border: false,
                        transparent_bg: false,
                    };
                    let chart_cmds = render_chart_to_scene_with_options(
                        chart,
                        [px, py, pw, chart_h],
                        &chart_opts,
                        fonts,
                    );
                    cmds.extend(chart_cmds);
                    cmds.push(SceneCmd::StrokePath {
                        ops: chart_ops,
                        stroke: StrokeStyle {
                            color: Rgba::rgb(0xBF, 0xBF, 0xBF),
                            width_pt: 0.75 * scale,
                            dash: Vec::new(),
                            round_cap: false,
                        },
                        tag: Some("chart_frame".to_string()),
                    });
                    cmds.push(SceneCmd::PopClip);
                }
                DrawingObjectKind::Shape {
                    text,
                    fill,
                    stroke,
                    prst_geom,
                    av_guides,
                    stroke_width_pt,
                    head_end,
                    tail_end,
                    rot_deg,
                    flip_h,
                    flip_v,
                    ..
                } => {
                    let prst = prst_geom.as_deref().unwrap_or("rect");
                    let is_connector =
                        prst == "line" || prst == "lineInv" || prst.contains("Connector");
                    let local_ops = oxpage_drawing::build_preset_shape_ops(prst, av_guides, pw, ph);
                    let placed_ops = oxpage_drawing::place_shape_ops(
                        &local_ops, px, py, pw, ph, *rot_deg, *flip_h, *flip_v,
                    );
                    let bb = oxpage_model::compute_path_bbox(&placed_ops);

                    if !is_connector && let Some(fc) = fill {
                        cmds.push(SceneCmd::FillPath {
                            ops: placed_ops.clone(),
                            fill: FillStyle::Solid(*fc),
                            bbox_pt: bb,
                            tag: Some("drawing_shape".to_string()),
                        });
                    }
                    let sw = if *stroke_width_pt > 0.0 {
                        *stroke_width_pt * scale
                    } else {
                        0.75 * scale
                    };
                    if let Some(sc) = stroke {
                        cmds.push(SceneCmd::StrokePath {
                            ops: placed_ops.clone(),
                            stroke: StrokeStyle {
                                color: *sc,
                                width_pt: sw,
                                dash: Vec::new(),
                                round_cap: false,
                            },
                            tag: Some("drawing_shape_border".to_string()),
                        });
                        if (head_end.is_some() || tail_end.is_some())
                            && let Some(ep) = oxpage_drawing::path_endpoints(&placed_ops)
                        {
                            if let Some(hk) = head_end.as_deref()
                                && let Some(hops) = oxpage_drawing::build_arrow_head(
                                    ep.start, ep.next, sw, hk, "med", "med",
                                )
                            {
                                let hbb = oxpage_model::compute_path_bbox(&hops);
                                cmds.push(SceneCmd::FillPath {
                                    ops: hops,
                                    fill: FillStyle::Solid(*sc),
                                    bbox_pt: hbb,
                                    tag: Some("drawing_shape_arrow".to_string()),
                                });
                            }
                            if let Some(tk) = tail_end.as_deref()
                                && let Some(tops) = oxpage_drawing::build_arrow_head(
                                    ep.end, ep.prev, sw, tk, "med", "med",
                                )
                            {
                                let tbb = oxpage_model::compute_path_bbox(&tops);
                                cmds.push(SceneCmd::FillPath {
                                    ops: tops,
                                    fill: FillStyle::Solid(*sc),
                                    bbox_pt: tbb,
                                    tag: Some("drawing_shape_arrow".to_string()),
                                });
                            }
                        }
                    }
                    if let Some(txt) = text {
                        let fg = if let Some(bg) = fill {
                            let lum = 0.2126 * (bg.r as f64)
                                + 0.7152 * (bg.g as f64)
                                + 0.0722 * (bg.b as f64);
                            if lum < 145.0 {
                                Rgba::WHITE
                            } else {
                                Rgba::BLACK
                            }
                        } else {
                            Rgba::BLACK
                        };
                        cmds.push(SceneCmd::DrawText(SceneText {
                            text: txt.clone(),
                            font: "Calibri".to_string(),
                            size_pt: 10.0 * scale,
                            color: fg,
                            bold: false,
                            italic: false,
                            x_pt: px + 4.0 * scale,
                            y_baseline_pt: py + ph * 0.5 + 3.5 * scale,
                            width_pt: (pw - 8.0 * scale).max(1.0),
                            transform: Affine2D::identity(),
                        }));
                    }
                }
            }
        }
        if pushed_clip {
            cmds.push(SceneCmd::PopClip);
        }
    }
}

/// Extract image ID from WPS/Office `=DISPIMG("ID_...", 1)`, `=_xlfn.DISPIMG("ID_...", 1)`,
/// or WPS 2024+ `=@_xlfn.DISPIMG("ID_...", 1)` formula or text.
pub fn extract_dispimg_id<'a>(formula: Option<&'a str>, display_text: &'a str) -> Option<&'a str> {
    extract_dispimg_call(formula, display_text).map(|(id, _)| id)
}

/// Extract `(image_id, mode)` from WPS/Office `DISPIMG` formula or text.
/// `mode` defaults to `1` (preserve aspect ratio fit); `0` stretches to cell bounds.
fn extract_dispimg_call<'a>(
    formula: Option<&'a str>,
    display_text: &'a str,
) -> Option<(&'a str, u8)> {
    for src in formula.into_iter().chain(std::iter::once(display_text)) {
        let trimmed = src
            .trim()
            .trim_start_matches('=')
            .trim()
            .trim_start_matches('@')
            .trim();
        let upper_prefix = trimmed.get(..trimmed.len().min(20)).unwrap_or("");
        let up = upper_prefix.to_ascii_uppercase();
        let after_fn = if up.starts_with("_XLFN.DISPIMG") {
            &trimmed[13..]
        } else if up.starts_with("DISPIMG") {
            &trimmed[7..]
        } else {
            continue;
        };
        let rest = after_fn.trim_start();
        let Some(inside) = rest.strip_prefix('(') else {
            continue;
        };
        let inside = inside.trim_start();
        if let Some(quoted) = inside.strip_prefix('"')
            && let Some(end_q) = quoted.find('"')
        {
            let id = &quoted[..end_q];
            if !id.is_empty() {
                let tail = quoted[end_q + 1..].trim_start();
                let mode = tail
                    .strip_prefix(',')
                    .and_then(|s| s.trim_start().split(')').next())
                    .and_then(|s| s.trim().parse::<u8>().ok())
                    .unwrap_or(1);
                return Some((id, mode));
            }
        }
    }
    None
}

/// Lightweight zero-dependency image header parser for aspect-ratio fitting of PNG, JPEG, GIF, BMP, and WebP.
fn image_dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + IHDR chunk (width at 16..20, height at 20..24 BE)
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }
    // GIF: "GIF87a" / "GIF89a" (width at 6..8, height at 8..10 LE)
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return (w > 0 && h > 0).then_some((w, h));
    }
    // BMP: "BM" + DIB header (width at 18..22, height at 22..26 LE i32)
    if bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return (w > 0 && h > 0).then_some((w as u32, h));
    }
    // JPEG: scan SOF0..SOF3/SOF5..SOF7/SOF9..SOF11/SOF13..SOF15 markers
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 4 <= bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if matches!(marker, 0xD8 | 0xD9 | 0x01 | 0xD0..=0xD7) {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = usize::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            if matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            ) && seg_len >= 7
            {
                let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                return (w > 0 && h > 0).then_some((w, h));
            }
            i += seg_len;
        }
    }
    None
}

/// Render Excel Sparklines (`<x14:sparklineGroups>`) inside target cell bounds for `region`.
#[allow(clippy::too_many_arguments)]
fn emit_sparklines_for_region(
    wb: &Workbook,
    sheet_idx: usize,
    ws: &Worksheet,
    grid: &SheetGridLayout,
    region: CellRange,
    to_page_x: &impl Fn(f64) -> f64,
    to_page_y: &impl Fn(f64) -> f64,
    eff_scale_x: f64,
    eff_scale_y: f64,
    scale: f64,
    cmds: &mut Vec<SceneCmd>,
) {
    for group in &ws.sparkline_groups {
        if group.sparklines.is_empty() {
            continue;
        }
        // Quick check whether any sparkline in this group falls inside `region`
        if !group
            .sparklines
            .iter()
            .any(|item| region.contains(item.target_cell))
        {
            continue;
        }

        // Resolve group-wide min/max only when `minAxisType` or `maxAxisType` is `Group`
        let need_group_bounds = group.min_axis_type == SparklineAxisType::Group
            || group.max_axis_type == SparklineAxisType::Group;
        let mut group_min = f64::INFINITY;
        let mut group_max = f64::NEG_INFINITY;
        if need_group_bounds {
            for item in &group.sparklines {
                for v in resolve_sparkline_values(wb, sheet_idx, group, &item.formula_range)
                    .into_iter()
                    .flatten()
                {
                    if v < group_min {
                        group_min = v;
                    }
                    if v > group_max {
                        group_max = v;
                    }
                }
            }
        }
        let group_bounds = if group_min.is_finite() && group_max.is_finite() {
            Some((group_min, group_max))
        } else {
            None
        };

        for item in &group.sparklines {
            let coord = item.target_cell;
            if !region.contains(coord) {
                continue;
            }
            if grid.row_index.size_of(coord.row as usize) <= 0.0
                || grid.col_index.size_of(coord.col as usize) <= 0.0
            {
                continue;
            }
            let [sx, sy, sw, sh] = grid.cell_rect_pt(coord);
            if sw <= 0.0 || sh <= 0.0 {
                continue;
            }
            let px = to_page_x(sx);
            let py = to_page_y(sy);
            let pw = sw * eff_scale_x;
            let ph = sh * eff_scale_y;
            let values = resolve_sparkline_values(wb, sheet_idx, group, &item.formula_range);
            emit_sparkline_in_cell(
                wb,
                group,
                &values,
                group_bounds,
                px,
                py,
                pw,
                ph,
                scale,
                cmds,
            );
        }
    }
}

/// Split an optional sheet prefix (`Sheet1!B2:E2` or `'My Sheet'!$B$2:$E$2`) from a range ref.
fn split_sheet_and_range(formula_range: &str) -> (Option<String>, &str) {
    let trimmed = formula_range.trim().trim_start_matches('=').trim();
    if let Some(rest) = trimmed.strip_prefix('\'') {
        let bytes = rest.as_bytes();
        let mut i = 0usize;
        let mut sheet_name = String::new();
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    sheet_name.push('\'');
                    i += 2;
                    continue;
                }
                let after_quote = &rest[i + 1..];
                if let Some(range_part) = after_quote.strip_prefix('!') {
                    return (Some(sheet_name), range_part.trim());
                }
                break;
            }
            if let Some(ch) = rest[i..].chars().next() {
                sheet_name.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    if let Some((sheet_part, range_part)) = trimmed.split_once('!') {
        return (
            Some(sheet_part.trim().trim_matches('\'').to_string()),
            range_part.trim(),
        );
    }
    (None, trimmed)
}

/// Resolve numeric data points for a sparkline formula range (e.g. `财务趋势表!B2:E2` or `B2:E2`).
fn resolve_sparkline_values(
    wb: &Workbook,
    default_sheet_idx: usize,
    group: &SparklineGroup,
    formula_range: &str,
) -> Vec<Option<f64>> {
    const MAX_SPARKLINE_POINTS: usize = 4096;

    let (sheet_name_opt, range_str) = split_sheet_and_range(formula_range);
    let target_sheet_idx = match sheet_name_opt {
        Some(ref name) if !name.is_empty() => {
            wb.sheet_index_by_name(name).unwrap_or(default_sheet_idx)
        }
        _ => default_sheet_idx,
    };
    let Some(ws) = wb.sheets.get(target_sheet_idx) else {
        return Vec::new();
    };
    let Some(range) = parse_range_ref(range_str) else {
        return Vec::new();
    };

    let mut values = Vec::new();
    'outer: for r in range.start.row..=range.end.row {
        if !group.display_hidden && ws.row_meta.get(&r).is_some_and(|m| m.hidden) {
            continue;
        }
        for c in range.start.col..=range.end.col {
            if values.len() >= MAX_SPARKLINE_POINTS {
                break 'outer;
            }
            if !group.display_hidden
                && ws
                    .cols
                    .iter()
                    .any(|cd| cd.hidden && c >= cd.min && c <= cd.max)
            {
                continue;
            }
            let val = match ws.cells.get_val_fast(r, c) {
                Some(view) => match view.effective_value() {
                    CellRawValue::Number(n) if n.is_finite() => Some(*n),
                    CellRawValue::Empty => match group.display_empty_cells_as {
                        SparklineEmptyCells::Zero => Some(0.0),
                        SparklineEmptyCells::Gap | SparklineEmptyCells::Span => None,
                    },
                    _ => None,
                },
                None => match group.display_empty_cells_as {
                    SparklineEmptyCells::Zero => Some(0.0),
                    SparklineEmptyCells::Gap | SparklineEmptyCells::Span => None,
                },
            };
            values.push(val);
        }
    }

    if group.right_to_left {
        values.reverse();
    }
    values
}

/// Emit `SceneCmd` vector primitives for a single sparkline inside `(px, py, pw, ph)`.
#[allow(clippy::too_many_arguments)]
fn emit_sparkline_in_cell(
    wb: &Workbook,
    group: &SparklineGroup,
    values: &[Option<f64>],
    group_bounds: Option<(f64, f64)>,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    scale: f64,
    cmds: &mut Vec<SceneCmd>,
) {
    if values.is_empty() {
        return;
    }

    let mut first_idx: Option<usize> = None;
    let mut last_idx: Option<usize> = None;
    let mut data_min = f64::INFINITY;
    let mut data_max = f64::NEG_INFINITY;
    for (idx, opt_v) in values.iter().enumerate() {
        if let Some(v) = *opt_v
            && v.is_finite()
        {
            if first_idx.is_none() {
                first_idx = Some(idx);
            }
            last_idx = Some(idx);
            if v < data_min {
                data_min = v;
            }
            if v > data_max {
                data_max = v;
            }
        }
    }
    if !data_min.is_finite() || !data_max.is_finite() {
        return;
    }

    let pad_x = (2.5 * scale).min(pw * 0.15);
    let pad_y = (2.5 * scale).min(ph * 0.18);
    let bx = px + pad_x;
    let by = py + pad_y;
    let bw = pw - 2.0 * pad_x;
    let bh = ph - 2.0 * pad_y;
    if bw <= 1.0 || bh <= 1.0 {
        return;
    }

    let default_accent = wb
        .theme
        .colors
        .get(4)
        .copied()
        .unwrap_or(Rgba::rgb(0x37, 0x60, 0x92));
    let resolve_opt = |spec: &Option<crate::model::ColorSpec>, fallback: Rgba| -> Rgba {
        spec.as_ref()
            .and_then(|c| resolve_color(c, &wb.theme, &wb.styles.indexed_colors))
            .unwrap_or(fallback)
    };
    let series_color = resolve_opt(&group.color_series, default_accent);
    let negative_color = resolve_opt(&group.color_negative, Rgba::rgb(0xD0, 0x00, 0x00));
    let axis_color = resolve_opt(&group.color_axis, Rgba::BLACK);
    let markers_color = resolve_opt(&group.color_markers, series_color);
    let first_color = resolve_opt(&group.color_first, series_color);
    let last_color = resolve_opt(&group.color_last, series_color);
    let high_color = resolve_opt(&group.color_high, series_color);
    let low_color = resolve_opt(&group.color_low, series_color);

    let clip_inset = 0.5 * scale;
    cmds.push(SceneCmd::PushClipRect {
        x: px + clip_inset,
        y: py + clip_inset,
        w: (pw - 2.0 * clip_inset).max(0.5),
        h: (ph - 2.0 * clip_inset).max(0.5),
    });

    let n = values.len();

    match group.kind {
        SparklineKind::Line => {
            let mut y_min = match group.min_axis_type {
                SparklineAxisType::Group => group_bounds.map_or(data_min, |(mn, _)| mn),
                SparklineAxisType::Custom => group.manual_min.unwrap_or(data_min),
                SparklineAxisType::Individual => data_min,
            };
            let mut y_max = match group.max_axis_type {
                SparklineAxisType::Group => group_bounds.map_or(data_max, |(_, mx)| mx),
                SparklineAxisType::Custom => group.manual_max.unwrap_or(data_max),
                SparklineAxisType::Individual => data_max,
            };
            if (y_max - y_min).abs() < 1e-12 {
                y_min -= 1.0;
                y_max += 1.0;
            }
            if y_max < y_min {
                std::mem::swap(&mut y_min, &mut y_max);
            }

            let mr = ((group.line_weight_pt * 1.15).clamp(1.3, 2.5) * scale).min(bh * 0.22);
            let has_any_marker = group.markers
                || group.high_point
                || group.low_point
                || group.first_point
                || group.last_point
                || group.negative_points;
            let line_pad = if has_any_marker {
                mr.min(bw * 0.15).min(bh * 0.2)
            } else {
                (group.line_weight_pt * 0.5 * scale)
                    .min(bw * 0.1)
                    .min(bh * 0.15)
            };
            let lx0 = bx + line_pad;
            let ly0 = by + line_pad;
            let lw = (bw - 2.0 * line_pad).max(1.0);
            let lh = (bh - 2.0 * line_pad).max(1.0);

            let map_x = |idx: usize| -> f64 {
                if n <= 1 {
                    lx0 + lw * 0.5
                } else {
                    lx0 + (idx as f64 / (n - 1) as f64) * lw
                }
            };
            let map_y = |v: f64| -> f64 { ly0 + lh * (1.0 - (v - y_min) / (y_max - y_min)) };

            if group.display_x_axis && y_min <= 0.0 && y_max >= 0.0 {
                let y0 = map_y(0.0);
                cmds.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(bx, y0), PathOp::LineTo(bx + bw, y0)],
                    stroke: StrokeStyle {
                        color: axis_color,
                        width_pt: 0.5 * scale,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("sparkline_axis".to_string()),
                });
            }

            let mut line_ops: Vec<PathOp> = Vec::with_capacity(n);
            let mut seg_len = 0usize;
            let mut last_pt: Option<(f64, f64)> = None;
            let mut isolated_pts: Vec<(f64, f64)> = Vec::new();
            for (idx, opt_v) in values.iter().enumerate() {
                if let Some(v) = *opt_v
                    && v.is_finite()
                {
                    let pt = (map_x(idx), map_y(v));
                    if seg_len == 0 {
                        line_ops.push(PathOp::MoveTo(pt.0, pt.1));
                    } else {
                        line_ops.push(PathOp::LineTo(pt.0, pt.1));
                    }
                    seg_len += 1;
                    last_pt = Some(pt);
                } else if group.display_empty_cells_as != SparklineEmptyCells::Span {
                    if seg_len == 1
                        && let Some(pt) = last_pt
                    {
                        isolated_pts.push(pt);
                    }
                    seg_len = 0;
                    last_pt = None;
                }
            }
            if seg_len == 1
                && let Some(pt) = last_pt
            {
                isolated_pts.push(pt);
            }

            if line_ops.len() >= 2 {
                cmds.push(SceneCmd::StrokePath {
                    ops: line_ops,
                    stroke: StrokeStyle {
                        color: series_color,
                        width_pt: group.line_weight_pt.max(0.5) * scale,
                        dash: Vec::new(),
                        round_cap: true,
                    },
                    tag: Some("sparkline_line".to_string()),
                });
            }

            // Draw isolated single-point dots when markers are not already covering them
            if !group.markers {
                for (ix, iy) in isolated_pts {
                    cmds.push(SceneCmd::FillPath {
                        ops: rect_path_ops(ix - mr, iy - mr, mr * 2.0, mr * 2.0),
                        fill: FillStyle::Solid(series_color),
                        bbox_pt: [ix - mr, iy - mr, ix + mr, iy + mr],
                        tag: Some("sparkline_marker".to_string()),
                    });
                }
            }

            // Draw markers / highlighted points
            for (idx, opt_v) in values.iter().enumerate() {
                let Some(v) = *opt_v else {
                    continue;
                };
                if !v.is_finite() {
                    continue;
                }
                let mc = if group.high_point && (v - data_max).abs() <= 1e-12 {
                    Some(high_color)
                } else if group.low_point && (v - data_min).abs() <= 1e-12 {
                    Some(low_color)
                } else if group.first_point && Some(idx) == first_idx {
                    Some(first_color)
                } else if group.last_point && Some(idx) == last_idx {
                    Some(last_color)
                } else if group.negative_points && v < 0.0 {
                    Some(negative_color)
                } else if group.markers {
                    Some(markers_color)
                } else {
                    None
                };
                if let Some(color) = mc {
                    let mx = map_x(idx);
                    let my = map_y(v);
                    cmds.push(SceneCmd::FillPath {
                        ops: rect_path_ops(mx - mr, my - mr, mr * 2.0, mr * 2.0),
                        fill: FillStyle::Solid(color),
                        bbox_pt: [mx - mr, my - mr, mx + mr, my + mr],
                        tag: Some("sparkline_marker".to_string()),
                    });
                }
            }
        }
        SparklineKind::Column => {
            let base_min = match group.min_axis_type {
                SparklineAxisType::Group => group_bounds.map_or(data_min, |(mn, _)| mn),
                SparklineAxisType::Custom => group.manual_min.unwrap_or(data_min),
                SparklineAxisType::Individual => data_min,
            };
            let base_max = match group.max_axis_type {
                SparklineAxisType::Group => group_bounds.map_or(data_max, |(_, mx)| mx),
                SparklineAxisType::Custom => group.manual_max.unwrap_or(data_max),
                SparklineAxisType::Individual => data_max,
            };
            // Column baseline sits at 0 (unless custom axis explicitly excludes 0)
            let mut y_min = if group.min_axis_type == SparklineAxisType::Custom {
                base_min
            } else {
                base_min.min(0.0)
            };
            let mut y_max = if group.max_axis_type == SparklineAxisType::Custom {
                base_max
            } else {
                base_max.max(0.0)
            };
            if (y_max - y_min).abs() < 1e-12 {
                y_max = y_min + 1.0;
            }
            if y_max < y_min {
                std::mem::swap(&mut y_min, &mut y_max);
            }

            let map_y = |v: f64| -> f64 {
                (by + bh * (1.0 - (v - y_min) / (y_max - y_min))).clamp(by, by + bh)
            };
            let y_zero = map_y(0.0);

            let slot_w = bw / (n as f64);
            let gap = (slot_w * 0.25)
                .clamp(0.8 * scale, 3.0 * scale)
                .min(slot_w * 0.45);
            let bar_w = (slot_w - gap).max(0.8 * scale);

            if group.display_x_axis {
                cmds.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(bx, y_zero), PathOp::LineTo(bx + bw, y_zero)],
                    stroke: StrokeStyle {
                        color: axis_color,
                        width_pt: 0.5 * scale,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("sparkline_axis".to_string()),
                });
            }

            for (idx, opt_v) in values.iter().enumerate() {
                let Some(v) = *opt_v else {
                    continue;
                };
                if !v.is_finite() || v.abs() <= 1e-12 {
                    continue;
                }
                let y_val = map_y(v);
                let top = y_val.min(y_zero);
                let bot = y_val.max(y_zero);
                let bar_h = (bot - top).max(0.75 * scale);
                let bar_x = bx + (idx as f64) * slot_w + (slot_w - bar_w) * 0.5;
                let bar_top = if v >= 0.0 {
                    (y_zero - bar_h).max(by)
                } else {
                    y_zero
                };
                let bar_h = bar_h.min(by + bh - bar_top).max(0.0);
                if bar_h <= 0.0 {
                    continue;
                }
                let color = if group.high_point && (v - data_max).abs() <= 1e-12 {
                    high_color
                } else if group.low_point && (v - data_min).abs() <= 1e-12 {
                    low_color
                } else if group.first_point && Some(idx) == first_idx {
                    first_color
                } else if group.last_point && Some(idx) == last_idx {
                    last_color
                } else if group.negative_points && v < 0.0 {
                    negative_color
                } else {
                    series_color
                };
                cmds.push(SceneCmd::FillPath {
                    ops: rect_path_ops(bar_x, bar_top, bar_w, bar_h),
                    fill: FillStyle::Solid(color),
                    bbox_pt: [bar_x, bar_top, bar_x + bar_w, bar_top + bar_h],
                    tag: Some("sparkline_column".to_string()),
                });
            }
        }
        SparklineKind::Stacked => {
            let y_mid = by + bh * 0.5;
            let half_h = (bh * 0.45).max(1.0 * scale);
            let slot_w = bw / (n as f64);
            let gap = (slot_w * 0.25)
                .clamp(0.8 * scale, 3.0 * scale)
                .min(slot_w * 0.45);
            let bar_w = (slot_w - gap).max(0.8 * scale);

            if group.display_x_axis {
                cmds.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(bx, y_mid), PathOp::LineTo(bx + bw, y_mid)],
                    stroke: StrokeStyle {
                        color: axis_color,
                        width_pt: 0.5 * scale,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("sparkline_axis".to_string()),
                });
            }

            let use_neg_color = group.negative_points || group.color_negative.is_some();
            for (idx, opt_v) in values.iter().enumerate() {
                let Some(v) = *opt_v else {
                    continue;
                };
                if !v.is_finite() || v.abs() <= 1e-12 {
                    continue;
                }
                let bar_x = bx + (idx as f64) * slot_w + (slot_w - bar_w) * 0.5;
                let bar_top = if v > 0.0 { y_mid - half_h } else { y_mid };
                let color = if group.high_point && (v - data_max).abs() <= 1e-12 {
                    high_color
                } else if group.low_point && (v - data_min).abs() <= 1e-12 {
                    low_color
                } else if group.first_point && Some(idx) == first_idx {
                    first_color
                } else if group.last_point && Some(idx) == last_idx {
                    last_color
                } else if v < 0.0 && use_neg_color {
                    negative_color
                } else {
                    series_color
                };
                cmds.push(SceneCmd::FillPath {
                    ops: rect_path_ops(bar_x, bar_top, bar_w, half_h),
                    fill: FillStyle::Solid(color),
                    bbox_pt: [bar_x, bar_top, bar_x + bar_w, bar_top + half_h],
                    tag: Some("sparkline_stacked".to_string()),
                });
            }
        }
    }

    cmds.push(SceneCmd::PopClip);
}

/// Render a refined Conditional Formatting DataBar with proportional gradient fill,
/// crisp thin border, and optional vertical zero-axis line for mixed-sign ranges.
fn emit_cf_data_bar(
    cmds: &mut Vec<SceneCmd>,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    db: &DataBarOverlay,
    scale: f64,
) {
    let pad = 1.2 * scale;
    let avail_w = (pw - pad * 2.0).max(0.0);
    let bar_h = (ph - pad * 2.0).max(0.0);
    if avail_w <= 0.5 || bar_h <= 0.5 {
        return;
    }
    let bar_y = py + pad;
    let axis_x = px + pad + avail_w * db.axis_pos.clamp(0.0, 1.0);
    let bar_w = avail_w * db.fraction.clamp(0.0, 1.0);

    let (bar_x, base_color) = if db.is_negative {
        ((axis_x - bar_w).max(px + pad), db.negative_color)
    } else {
        (axis_x, db.color)
    };

    if bar_w > 0.5 {
        let ops = rect_path_ops(bar_x, bar_y, bar_w, bar_h);
        let grad = FillStyle::LinearGradient {
            angle_deg: if db.is_negative { 180.0 } else { 0.0 },
            stops: vec![
                GradientStop {
                    pos: 0.0,
                    color: base_color.with_alpha(215),
                },
                GradientStop {
                    pos: 1.0,
                    color: base_color.with_alpha(125),
                },
            ],
        };
        cmds.push(SceneCmd::FillPath {
            ops: ops.clone(),
            fill: grad,
            bbox_pt: [bar_x, bar_y, bar_x + bar_w, bar_y + bar_h],
            tag: Some("cf_databar".to_string()),
        });
        cmds.push(SceneCmd::StrokePath {
            ops,
            stroke: StrokeStyle {
                color: base_color,
                width_pt: 0.55 * scale,
                dash: Vec::new(),
                round_cap: false,
            },
            tag: Some("cf_databar_border".to_string()),
        });
    }

    // Draw dashed vertical zero-axis line when the DataBar range spans negative and positive values
    if db.axis_pos > 0.01 && db.axis_pos < 0.99 {
        cmds.push(SceneCmd::StrokePath {
            ops: vec![
                PathOp::MoveTo(axis_x, py + 0.5 * scale),
                PathOp::LineTo(axis_x, py + ph - 0.5 * scale),
            ],
            stroke: StrokeStyle {
                color: Rgba::rgb(0x40, 0x40, 0x40),
                width_pt: 0.6 * scale,
                dash: vec![1.5 * scale, 1.2 * scale],
                round_cap: false,
            },
            tag: Some("cf_databar_axis".to_string()),
        });
    }
}

/// Build a closed circle path approximated with 4 cubic Bezier curves.
fn circle_path_ops(cx: f64, cy: f64, r: f64) -> Vec<PathOp> {
    let k = r * 0.552_284_749_8;
    vec![
        PathOp::MoveTo(cx + r, cy),
        PathOp::CubicTo(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        PathOp::CubicTo(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        PathOp::CubicTo(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        PathOp::CubicTo(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        PathOp::Close,
    ]
}

/// Render crisp vector Conditional Formatting `IconSet` glyphs (`PathOp`) inside the left edge of a cell.
fn emit_cf_icon_badge(
    cmds: &mut Vec<SceneCmd>,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    ic: &IconBadgeOverlay,
    scale: f64,
) {
    let sz = (ph - 4.0 * scale)
        .clamp(5.0 * scale, 10.5 * scale)
        .min((pw - 3.0 * scale).max(0.0));
    if sz < 2.5 {
        return;
    }
    let ix = px + 2.5 * scale;
    let iy = py + (ph - sz) * 0.5;
    let cx = ix + sz * 0.5;
    let cy = iy + sz * 0.5;
    let r = sz * 0.46;

    let red = Rgba::rgb(0xE5, 0x39, 0x35);
    let yellow = Rgba::rgb(0xFB, 0xBC, 0x04);
    let green = Rgba::rgb(0x43, 0xA0, 0x47);
    let blue = Rgba::rgb(0x44, 0x72, 0xC4);
    let gray = Rgba::rgb(0xD0, 0xD5, 0xDD);
    let dark = Rgba::rgb(0x33, 0x33, 0x33);

    match ic.icon_set.as_str() {
        "3Arrows" | "3ArrowsGray" | "4Arrows" | "5Arrows" => {
            let is_gray = ic.icon_set == "3ArrowsGray";
            let (angle_deg, color) = match ic.index {
                0 => (
                    180.0_f64,
                    if is_gray {
                        Rgba::rgb(0x75, 0x75, 0x75)
                    } else {
                        red
                    },
                ),
                1 => (
                    90.0_f64,
                    if is_gray {
                        Rgba::rgb(0x9E, 0x9E, 0x9E)
                    } else {
                        yellow
                    },
                ),
                _ => (
                    0.0_f64,
                    if is_gray {
                        Rgba::rgb(0x61, 0x61, 0x61)
                    } else {
                        green
                    },
                ),
            };
            // Base up-pointing arrow centered at (cx, cy)
            let raw_pts = [
                (cx, iy),
                (ix + sz, cy),
                (cx + sz * 0.22, cy),
                (cx + sz * 0.22, iy + sz),
                (cx - sz * 0.22, iy + sz),
                (cx - sz * 0.22, cy),
                (ix, cy),
            ];
            let m = Affine2D::around_center(cx, cy, angle_deg, false, false);
            let mut ops = Vec::with_capacity(8);
            for (i, &(x, y)) in raw_pts.iter().enumerate() {
                let (tx, ty) = m.transform_point(x, y);
                if i == 0 {
                    ops.push(PathOp::MoveTo(tx, ty));
                } else {
                    ops.push(PathOp::LineTo(tx, ty));
                }
            }
            ops.push(PathOp::Close);
            cmds.push(SceneCmd::FillPath {
                ops,
                fill: FillStyle::Solid(color),
                bbox_pt: [ix, iy, ix + sz, iy + sz],
                tag: Some("cf_iconset".to_string()),
            });
        }
        "3TrafficLights1" | "3TrafficLights2" | "4TrafficLights" => {
            let color = match ic.index {
                0 if ic.icon_set == "4TrafficLights" => dark,
                0 => red,
                1 if ic.icon_set == "4TrafficLights" => red,
                1 => yellow,
                2 if ic.icon_set == "4TrafficLights" => yellow,
                _ => green,
            };
            let ops = circle_path_ops(cx, cy, r);
            cmds.push(SceneCmd::FillPath {
                ops: ops.clone(),
                fill: FillStyle::Solid(color),
                bbox_pt: [ix, iy, ix + sz, iy + sz],
                tag: Some("cf_iconset".to_string()),
            });
            cmds.push(SceneCmd::StrokePath {
                ops,
                stroke: StrokeStyle {
                    color: dark.with_alpha(90),
                    width_pt: 0.45 * scale,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("cf_iconset".to_string()),
            });
        }
        "3Flags" => {
            let color = match ic.index {
                0 => red,
                1 => yellow,
                _ => green,
            };
            let pole_x = ix + sz * 0.22;
            cmds.push(SceneCmd::StrokePath {
                ops: vec![
                    PathOp::MoveTo(pole_x, iy + sz * 0.08),
                    PathOp::LineTo(pole_x, iy + sz * 0.95),
                ],
                stroke: StrokeStyle {
                    color: dark,
                    width_pt: 0.8 * scale,
                    dash: Vec::new(),
                    round_cap: true,
                },
                tag: Some("cf_iconset".to_string()),
            });
            cmds.push(SceneCmd::FillPath {
                ops: vec![
                    PathOp::MoveTo(pole_x, iy + sz * 0.1),
                    PathOp::LineTo(ix + sz * 0.92, iy + sz * 0.34),
                    PathOp::LineTo(pole_x, iy + sz * 0.58),
                    PathOp::Close,
                ],
                fill: FillStyle::Solid(color),
                bbox_pt: [ix, iy, ix + sz, iy + sz],
                tag: Some("cf_iconset".to_string()),
            });
        }
        "3Symbols" | "3Symbols2" => {
            let color = match ic.index {
                0 => red,
                1 => yellow,
                _ => green,
            };
            cmds.push(SceneCmd::FillPath {
                ops: circle_path_ops(cx, cy, r),
                fill: FillStyle::Solid(color),
                bbox_pt: [ix, iy, ix + sz, iy + sz],
                tag: Some("cf_iconset".to_string()),
            });
            let glyph_ops = match ic.index {
                0 => vec![
                    PathOp::MoveTo(cx - r * 0.45, cy - r * 0.45),
                    PathOp::LineTo(cx + r * 0.45, cy + r * 0.45),
                    PathOp::MoveTo(cx + r * 0.45, cy - r * 0.45),
                    PathOp::LineTo(cx - r * 0.45, cy + r * 0.45),
                ],
                1 => vec![
                    PathOp::MoveTo(cx, cy - r * 0.5),
                    PathOp::LineTo(cx, cy + r * 0.12),
                    PathOp::MoveTo(cx, cy + r * 0.36),
                    PathOp::LineTo(cx, cy + r * 0.52),
                ],
                _ => vec![
                    PathOp::MoveTo(cx - r * 0.5, cy),
                    PathOp::LineTo(cx - r * 0.12, cy + r * 0.42),
                    PathOp::LineTo(cx + r * 0.52, cy - r * 0.38),
                ],
            };
            cmds.push(SceneCmd::StrokePath {
                ops: glyph_ops,
                stroke: StrokeStyle {
                    color: Rgba::WHITE,
                    width_pt: (sz * 0.14).max(0.75 * scale),
                    dash: Vec::new(),
                    round_cap: true,
                },
                tag: Some("cf_iconset".to_string()),
            });
        }
        "4Rating" | "5Rating" => {
            let bars: usize = if ic.icon_set == "5Rating" { 5 } else { 4 };
            let gap = sz * 0.08;
            let bw = ((sz - gap * ((bars - 1) as f64)) / (bars as f64)).max(0.8);
            for b in 0..bars {
                let frac = ((b + 1) as f64) / (bars as f64);
                let bh = (sz * frac).max(1.2);
                let bx = ix + (b as f64) * (bw + gap);
                let by = iy + sz - bh;
                let fill_col = if b <= ic.index { blue } else { gray };
                cmds.push(SceneCmd::FillPath {
                    ops: rect_path_ops(bx, by, bw, bh),
                    fill: FillStyle::Solid(fill_col),
                    bbox_pt: [bx, by, bx + bw, by + bh],
                    tag: Some("cf_iconset".to_string()),
                });
            }
        }
        "5Quarters" => {
            // Outer ring background
            let bg_ops = circle_path_ops(cx, cy, r);
            cmds.push(SceneCmd::FillPath {
                ops: bg_ops.clone(),
                fill: FillStyle::Solid(Rgba::WHITE),
                bbox_pt: [ix, iy, ix + sz, iy + sz],
                tag: Some("cf_iconset".to_string()),
            });
            let quarters = ic.index.min(4);
            if quarters == 4 {
                cmds.push(SceneCmd::FillPath {
                    ops: bg_ops.clone(),
                    fill: FillStyle::Solid(dark),
                    bbox_pt: [ix, iy, ix + sz, iy + sz],
                    tag: Some("cf_iconset".to_string()),
                });
            } else if quarters > 0 {
                // Polygonal pie wedge clockwise from 12 o'clock (-90 deg)
                let steps = quarters * 6;
                let mut ops = Vec::with_capacity(steps + 3);
                ops.push(PathOp::MoveTo(cx, cy));
                for s in 0..=steps {
                    let frac = (s as f64) / (steps as f64);
                    let ang = -std::f64::consts::FRAC_PI_2
                        + frac * (quarters as f64) * std::f64::consts::FRAC_PI_2;
                    ops.push(PathOp::LineTo(cx + r * ang.cos(), cy + r * ang.sin()));
                }
                ops.push(PathOp::Close);
                cmds.push(SceneCmd::FillPath {
                    ops,
                    fill: FillStyle::Solid(dark),
                    bbox_pt: [ix, iy, ix + sz, iy + sz],
                    tag: Some("cf_iconset".to_string()),
                });
            }
            cmds.push(SceneCmd::StrokePath {
                ops: bg_ops,
                stroke: StrokeStyle {
                    color: dark,
                    width_pt: 0.65 * scale,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("cf_iconset".to_string()),
            });
        }
        _ => {
            let color = match ic.index {
                0 => red,
                1 => yellow,
                _ => green,
            };
            cmds.push(SceneCmd::FillPath {
                ops: circle_path_ops(cx, cy, r),
                fill: FillStyle::Solid(color),
                bbox_pt: [ix, iy, ix + sz, iy + sz],
                tag: Some("cf_iconset".to_string()),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_border_segment(
    cmds: &mut Vec<SceneCmd>,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    side: ResolvedBorderSide,
    scale: f64,
    is_print: bool,
) {
    let (base_w, dash, is_double) = border_stroke_spec(side.style);
    if base_w <= 0.0 {
        return;
    }
    let is_solid_std = dash.is_empty() && !is_double && side.style != BorderStyleKind::Hair;
    let scaled_w = if is_solid_std {
        if is_print {
            if scale < 0.999 {
                (base_w * scale + 0.48).max(0.96)
            } else {
                base_w * scale + 0.36
            }
        } else {
            (base_w * scale).max(0.68)
        }
    } else {
        (base_w * scale).max(0.35)
    };
    let is_horiz = (y1 - y0).abs() <= 1e-4;
    let is_vert = (x1 - x0).abs() <= 1e-4;
    // Match SpreadsheetML PDF / PDFium inclusive pixel coverage on axis-aligned solid print borders
    let (ax0, ay0, ax1, ay1) = if is_print && is_solid_std && scale >= 0.999 {
        if is_horiz {
            (x0, y0 + 0.18, x1, y1 + 0.18)
        } else if is_vert {
            (x0 + 0.18, y0, x1 + 0.18, y1)
        } else {
            (x0, y0, x1, y1)
        }
    } else {
        (x0, y0, x1, y1)
    };
    let scaled_dash: Vec<f64> = dash.into_iter().map(|d| d * scale).collect();
    let stroke = StrokeStyle {
        color: side.color,
        width_pt: scaled_w,
        dash: scaled_dash,
        round_cap: false,
    };

    if is_double {
        let off = 0.85 * scale;
        let is_h = (ay1 - ay0).abs() <= (ax1 - ax0).abs();
        let (dx, dy) = if is_h { (0.0, off) } else { (off, 0.0) };
        cmds.push(SceneCmd::StrokePath {
            ops: vec![
                PathOp::MoveTo(ax0 - dx, ay0 - dy),
                PathOp::LineTo(ax1 - dx, ay1 - dy),
                PathOp::MoveTo(ax0 + dx, ay0 + dy),
                PathOp::LineTo(ax1 + dx, ay1 + dy),
            ],
            stroke,
            tag: Some("cell_border_double".to_string()),
        });
    } else {
        cmds.push(SceneCmd::StrokePath {
            ops: vec![PathOp::MoveTo(ax0, ay0), PathOp::LineTo(ax1, ay1)],
            stroke,
            tag: Some("cell_border".to_string()),
        });
    }
}

/// Render Excel/SpreadsheetML print row & column headings (`A, B, C...` top bar + `1, 2, 3...` left bar)
/// when `printOptions/@headings="1"`.
#[allow(clippy::too_many_arguments)]
fn emit_print_headings(
    wb: &Workbook,
    grid: &SheetGridLayout,
    base_ox: f64,
    base_oy: f64,
    row_hdr_w: f64,
    col_hdr_h: f64,
    rep_rows: Option<(u32, u32)>,
    rep_cols: Option<(u32, u32)>,
    main_rows: (u32, u32),
    main_cols: (u32, u32),
    scale_x: f64,
    scale_y: f64,
    scale: f64,
    fonts: &mut FontManager,
    cmds: &mut Vec<SceneCmd>,
) {
    let (font_name, base_sz) = workbook_normal_font(wb, "宋体", 11.0);
    let sz = (base_sz * scale).max(4.0);
    let prefer_cjk = oxpage_font::is_cjk_family_name(&font_name);
    let loaded = fonts.resolve(&font_name, false, false, prefer_cjk);
    let upm = f64::from(loaded.units_per_em).max(1.0);
    let win_desc_pt = (f64::from(loaded.win_descent) / upm) * sz;

    let mut col_ranges: Vec<(u32, u32)> = Vec::new();
    if let Some(rc) = rep_cols {
        col_ranges.push(rc);
    }
    col_ranges.push(main_cols);

    let mut row_ranges: Vec<(u32, u32)> = Vec::new();
    if let Some(rr) = rep_rows {
        row_ranges.push(rr);
    }
    row_ranges.push(main_rows);

    let mut total_w = row_hdr_w;
    for &(c0, c1) in &col_ranges {
        total_w += grid.col_index.range_size(c0 as usize, (c1 + 1) as usize) * scale_x;
    }
    let mut total_h = col_hdr_h;
    for &(r0, r1) in &row_ranges {
        total_h += grid.row_index.range_size(r0 as usize, (r1 + 1) as usize) * scale_y;
    }

    let stroke = StrokeStyle {
        color: Rgba::BLACK,
        width_pt: 0.75 * scale,
        dash: Vec::new(),
        round_cap: false,
    };

    // Outer header frame and top-left corner cell
    let mut box_ops = rect_path_ops(base_ox, base_oy, total_w, col_hdr_h);
    box_ops.extend(rect_path_ops(base_ox, base_oy, row_hdr_w, total_h));

    // Column heading cells & centered letters (`A`, `B`, `C`, ...)
    let mut cur_x = base_ox + row_hdr_w;
    for &(c0, c1) in &col_ranges {
        for c in c0..=c1 {
            let cw = grid.col_index.size_of(c as usize) * scale_x;
            if cw <= 0.0 {
                continue;
            }
            box_ops.push(PathOp::MoveTo(cur_x + cw, base_oy));
            box_ops.push(PathOp::LineTo(cur_x + cw, base_oy + col_hdr_h));
            let label = col_to_letters(c);
            let tw = loaded.measure_text_pt(&label, sz);
            let tx = cur_x + (cw - tw) * 0.5;
            let ty = base_oy + col_hdr_h - win_desc_pt - 0.6 * scale;
            cmds.push(SceneCmd::DrawText(SceneText {
                text: label,
                font: font_name.clone(),
                size_pt: sz,
                color: Rgba::BLACK,
                bold: false,
                italic: false,
                x_pt: tx,
                y_baseline_pt: ty,
                width_pt: tw,
                transform: Affine2D::identity(),
            }));
            cur_x += cw;
        }
    }

    // Row heading cells & centered 1-based row numbers (`1`, `2`, ...)
    let mut cur_y = base_oy + col_hdr_h;
    for &(r0, r1) in &row_ranges {
        for r in r0..=r1 {
            let rh = grid.row_index.size_of(r as usize) * scale_y;
            if rh <= 0.0 {
                continue;
            }
            box_ops.push(PathOp::MoveTo(base_ox, cur_y + rh));
            box_ops.push(PathOp::LineTo(base_ox + row_hdr_w, cur_y + rh));
            let label = (r + 1).to_string();
            let tw = loaded.measure_text_pt(&label, sz);
            let tx = base_ox + (row_hdr_w - tw) * 0.5;
            let ty = cur_y + rh - win_desc_pt - 0.45 * scale;
            cmds.push(SceneCmd::DrawText(SceneText {
                text: label,
                font: font_name.clone(),
                size_pt: sz,
                color: Rgba::BLACK,
                bold: false,
                italic: false,
                x_pt: tx,
                y_baseline_pt: ty,
                width_pt: tw,
                transform: Affine2D::identity(),
            }));
            cur_y += rh;
        }
    }

    cmds.push(SceneCmd::StrokePath {
        ops: box_ops,
        stroke,
        tag: Some("print_headings".to_string()),
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_header_footer(
    wb: &Workbook,
    ws: &Worksheet,
    page_w: f64,
    page_h: f64,
    ml: f64,
    mr: f64,
    page_num: u32,
    total_pages: u32,
    fonts: &mut FontManager,
    cmds: &mut Vec<SceneCmd>,
) {
    let hdr_raw = if ws.header_footer.different_first && page_num == 1 {
        ws.header_footer.first_header.as_deref()
    } else if ws.header_footer.different_odd_even && page_num.is_multiple_of(2) {
        ws.header_footer.even_header.as_deref()
    } else {
        ws.header_footer.odd_header.as_deref()
    };

    let ftr_raw = if ws.header_footer.different_first && page_num == 1 {
        ws.header_footer.first_footer.as_deref()
    } else if ws.header_footer.different_odd_even && page_num.is_multiple_of(2) {
        ws.header_footer.even_footer.as_deref()
    } else {
        ws.header_footer.odd_footer.as_deref()
    };

    let (hf_font, hf_sz) = workbook_normal_font(wb, "宋体", 11.0);

    if let Some(h) = hdr_raw {
        let y = (ws.page_margins.header * 72.0 + hf_sz + 1.5).max(14.0);
        emit_hf_line(
            h,
            y,
            page_w,
            ml,
            mr,
            &ws.name,
            &hf_font,
            hf_sz,
            page_num,
            total_pages,
            fonts,
            cmds,
        );
    }
    if let Some(f) = ftr_raw {
        let y = (page_h - ws.page_margins.footer * 72.0 - 2.8).min(page_h - 10.0);
        emit_hf_line(
            f,
            y,
            page_w,
            ml,
            mr,
            &ws.name,
            &hf_font,
            hf_sz,
            page_num,
            total_pages,
            fonts,
            cmds,
        );
    }
}

#[derive(Debug, Clone)]
struct HfSlotState {
    text: String,
    font: String,
    size_pt: f64,
    bold: bool,
    italic: bool,
    color: Rgba,
}

impl HfSlotState {
    fn new(font: &str, size_pt: f64) -> Self {
        Self {
            text: String::new(),
            font: font.to_string(),
            size_pt,
            bold: false,
            italic: false,
            color: Rgba::BLACK,
        }
    }
}

fn current_utc_date_time_strings() -> (String, String) {
    #[cfg(not(target_arch = "wasm32"))]
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    #[cfg(target_arch = "wasm32")]
    let secs: u64 = 1_767_225_600;
    let days_since_1970 = (secs / 86_400) as f64;
    let epoch_serial = crate::numfmt::ymd_to_excel_serial(1970, 1, 1, false);
    let (y, m, d, _) = crate::numfmt::excel_serial_to_ymd(epoch_serial + days_since_1970, false);
    let tod = secs % 86_400;
    let hh = tod / 3600;
    let mm = (tod % 3600) / 60;
    (format!("{y:04}-{m:02}-{d:02}"), format!("{hh:02}:{mm:02}"))
}

#[allow(clippy::too_many_arguments)]
fn emit_hf_line(
    raw: &str,
    y_pt: f64,
    page_w: f64,
    ml: f64,
    mr: f64,
    sheet_name: &str,
    font_name: &str,
    sz: f64,
    page_num: u32,
    total_pages: u32,
    fonts: &mut FontManager,
    cmds: &mut Vec<SceneCmd>,
) {
    let mut slots = [
        HfSlotState::new(font_name, sz),
        HfSlotState::new(font_name, sz),
        HfSlotState::new(font_name, sz),
    ];
    let mut target: usize = 1; // 0=L, 1=C, 2=R
    let (cur_date, cur_time) = current_utc_date_time_strings();

    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '&' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                'L' | 'l' => {
                    target = 0;
                    i += 2;
                    continue;
                }
                'C' | 'c' => {
                    target = 1;
                    i += 2;
                    continue;
                }
                'R' | 'r' => {
                    target = 2;
                    i += 2;
                    continue;
                }
                'P' | 'p' => {
                    i += 2;
                    let mut p = i64::from(page_num);
                    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                        let sign = if chars[i] == '-' { -1i64 } else { 1i64 };
                        let mut j = i + 1;
                        let mut acc: i64 = 0;
                        let mut has_digit = false;
                        while j < chars.len() && chars[j].is_ascii_digit() {
                            has_digit = true;
                            acc = acc.saturating_mul(10) + i64::from(chars[j] as u32 - '0' as u32);
                            j += 1;
                        }
                        if has_digit {
                            p = (p + sign * acc).max(1);
                            i = j;
                        }
                    }
                    slots[target].text.push_str(&p.to_string());
                    continue;
                }
                'N' | 'n' => {
                    slots[target].text.push_str(&total_pages.to_string());
                    i += 2;
                    continue;
                }
                'A' | 'a' | 'F' | 'f' => {
                    slots[target].text.push_str(sheet_name);
                    i += 2;
                    continue;
                }
                'D' | 'd' => {
                    slots[target].text.push_str(&cur_date);
                    i += 2;
                    continue;
                }
                'T' | 't' => {
                    slots[target].text.push_str(&cur_time);
                    i += 2;
                    continue;
                }
                'Z' | 'z' | 'G' | 'g' => {
                    // File path / picture placeholder omitted safely
                    i += 2;
                    continue;
                }
                'B' | 'b' => {
                    slots[target].bold = !slots[target].bold;
                    i += 2;
                    continue;
                }
                'I' | 'i' => {
                    slots[target].italic = !slots[target].italic;
                    i += 2;
                    continue;
                }
                'U' | 'u' | 'E' | 'e' | 'S' | 's' | 'X' | 'x' | 'Y' | 'y' => {
                    i += 2;
                    continue;
                }
                'K' | 'k' => {
                    // &KRRGGBB hex color code
                    if i + 8 <= chars.len() {
                        let hex: String = chars[i + 2..i + 8].iter().collect();
                        if hex.chars().all(|c| c.is_ascii_hexdigit())
                            && let (Ok(r), Ok(g), Ok(b)) = (
                                u8::from_str_radix(&hex[0..2], 16),
                                u8::from_str_radix(&hex[2..4], 16),
                                u8::from_str_radix(&hex[4..6], 16),
                            )
                        {
                            slots[target].color = Rgba::rgb(r, g, b);
                            i += 8;
                            continue;
                        }
                    }
                    i += 2;
                    continue;
                }
                '"' => {
                    // &"FontName,Bold Italic"
                    let mut j = i + 2;
                    while j < chars.len() && chars[j] != '"' {
                        j += 1;
                    }
                    let spec: String = chars[i + 2..j].iter().collect();
                    let mut parts = spec.split(',');
                    if let Some(fam) = parts.next().map(str::trim)
                        && !fam.is_empty()
                        && fam != "-"
                    {
                        slots[target].font = fam.to_string();
                    }
                    if let Some(st) = parts.next().map(|s| s.to_ascii_lowercase()) {
                        slots[target].bold = st.contains("bold");
                        slots[target].italic = st.contains("italic") || st.contains("oblique");
                    }
                    i = if j < chars.len() { j + 1 } else { j };
                    continue;
                }
                c if c.is_ascii_digit() => {
                    // &12 font size in points (1..=3 digits)
                    let mut j = i + 1;
                    let mut num: u32 = 0;
                    while j < chars.len() && chars[j].is_ascii_digit() && j < i + 4 {
                        num = num * 10 + (chars[j] as u32 - '0' as u32);
                        j += 1;
                    }
                    if (4..=72).contains(&num) {
                        slots[target].size_pt = f64::from(num);
                    }
                    i = j;
                    continue;
                }
                '&' => {
                    slots[target].text.push('&');
                    i += 2;
                    continue;
                }
                _ => {
                    i += 2;
                    continue;
                }
            }
        }
        slots[target].text.push(chars[i]);
        i += 1;
    }

    for (slot_idx, slot) in slots.into_iter().enumerate() {
        if slot.text.trim().is_empty() {
            continue;
        }
        let prefer_cjk = oxpage_font::is_cjk_family_name(&slot.font)
            || slot.text.chars().any(|c| (c as u32) >= 0x2E80);
        let loaded = fonts.resolve(&slot.font, slot.bold, slot.italic, prefer_cjk);
        let line_step = (slot.size_pt * 1.18).max(8.0);
        for (line_i, line_txt) in slot.text.split('\n').enumerate() {
            let trimmed = line_txt.trim_end_matches('\r');
            if trimmed.trim().is_empty() {
                continue;
            }
            let w = loaded.measure_text_pt(trimmed, slot.size_pt);
            let x = match slot_idx {
                0 => ml + 2.0,
                1 => ml + ((page_w - ml - mr) - w) * 0.5,
                _ => page_w - mr - w - 2.0,
            };
            cmds.push(SceneCmd::DrawText(SceneText {
                text: trimmed.to_string(),
                font: slot.font.clone(),
                size_pt: slot.size_pt,
                color: slot.color,
                bold: slot.bold,
                italic: slot.italic,
                x_pt: x,
                y_baseline_pt: y_pt + (line_i as f64) * line_step,
                width_pt: w,
                transform: Affine2D::identity(),
            }));
        }
    }
}
