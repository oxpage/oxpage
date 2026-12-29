//! Table column constraint solver, row layout, vertical/horizontal merges, recursive nested tables,
//! cell shading, diagonal headers (`tl2br`/`tr2bl`), and OOXML border conflict resolution.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use oxpage_font::FontManager;
use oxpage_layout::{CharStyleSpan, LayoutOptions, layout_paragraph_with_options};
use oxpage_model::*;

#[derive(Debug, Clone)]
pub struct LaidOutCellRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub fill: Rgba,
}

#[derive(Debug, Clone)]
pub struct LaidOutTableBorder {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub style: BorderStyle,
    pub width_pt: f64,
    pub color: Rgba,
    pub is_diagonal: bool,
}

#[derive(Debug, Clone)]
pub struct StyledTableLine {
    pub line: LayoutLine,
    pub char_styles: Vec<CharStyleSpan>,
}

#[derive(Debug, Clone)]
pub struct LaidOutTableRow {
    pub is_header: bool,
    pub cant_split: bool,
    pub height_pt: f64,
    pub lines: Vec<LayoutLine>,                // y relative to row top = 0
    pub styled_lines: Vec<StyledTableLine>,    // full-color parallel metadata for ScenePage
    pub graphic_lines: Vec<LayoutGraphicLine>, // relative to row top = 0
    pub borders: Vec<LaidOutTableBorder>,      // resolved colored/styled/diagonal borders
    pub cell_fills: Vec<LaidOutCellRect>,      // cell shading rects relative to row top = 0
    pub images: Vec<LayoutImage>,              // inline images in cells relative to row top = 0
    pub shapes: Vec<(DocxShape, [f64; 4])>,    // inline shapes in cells relative to row top = 0
    pub footnote_refs: Vec<i32>,
    pub endnote_refs: Vec<i32>,
}

#[derive(Debug, Clone)]
pub struct LaidOutTable {
    pub col_xs: Vec<f64>,
    pub rows: Vec<LaidOutTableRow>,
}

fn border_style_rank(style: BorderStyle) -> u8 {
    match style {
        BorderStyle::None => 0,
        BorderStyle::Dotted => 1,
        BorderStyle::Dashed => 2,
        BorderStyle::Single => 3,
        BorderStyle::Thick => 4,
        BorderStyle::Double => 5,
    }
}

fn is_non_black_color(spec: &BorderSpec) -> bool {
    spec.color
        .as_deref()
        .and_then(parse_ooxml_color)
        .is_some_and(|c| c != Rgba::BLACK)
}

fn border_priority_key(spec: &BorderSpec) -> (u8, u8, i64, u8, u8) {
    let visible = u8::from(spec.style != BorderStyle::None && spec.width_pt > 0.0);
    let explicit = u8::from(spec.explicit);
    let width_scaled = (spec.width_pt * 1000.0).round() as i64;
    let rank = border_style_rank(spec.style);
    let colored = u8::from(is_non_black_color(spec));
    (explicit, visible, width_scaled, rank, colored)
}

/// Resolve an OOXML shared table border between two adjacent cells (`side_a`, `side_b`),
/// falling back to `table_default` (or a default single border if the table declares no borders).
///
/// Rules:
/// - Explicit cell border overrides inherited table border (including explicit `BorderStyle::None`
///   suppressing the table border unless the neighboring cell declares an explicit visible border).
/// - On a shared edge between two visible borders of equal explicitness:
///   wider wins over thinner; `Double` > `Thick` > `Single` > `Dashed` > `Dotted`;
///   non-black colored border wins over black/`auto`.
pub fn resolve_border_conflict(
    side_a: Option<&BorderSpec>,
    side_b: Option<&BorderSpec>,
    table_default: Option<&BorderSpec>,
    has_any_table_borders: bool,
    fallback_pt: f64,
) -> Option<BorderSpec> {
    let fallback_spec = if has_any_table_borders {
        None
    } else {
        Some(BorderSpec {
            style: BorderStyle::Single,
            width_pt: fallback_pt,
            color: None,
            explicit: false,
        })
    };
    let inherited = table_default.cloned().or(fallback_spec);

    let cand_a = side_a.cloned().or_else(|| inherited.clone());
    let cand_b = side_b.cloned().or(inherited);

    let winner = match (cand_a, cand_b) {
        (None, None) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (Some(a), Some(b)) => {
            if a.explicit && b.explicit {
                if a.style == BorderStyle::None && b.style != BorderStyle::None {
                    Some(b)
                } else if (b.style == BorderStyle::None && a.style != BorderStyle::None)
                    || border_priority_key(&a) > border_priority_key(&b)
                {
                    Some(a)
                } else {
                    Some(b)
                }
            } else if a.explicit && !b.explicit {
                Some(a)
            } else if b.explicit && !a.explicit {
                Some(b)
            } else if border_priority_key(&a) > border_priority_key(&b) {
                Some(a)
            } else {
                Some(b)
            }
        }
    };

    winner.filter(|b| b.style != BorderStyle::None && b.width_pt > 0.0)
}

fn table_has_explicit_borders(b: &TableBorders) -> bool {
    b.top.is_some()
        || b.bottom.is_some()
        || b.left.is_some()
        || b.right.is_some()
        || b.inside_h.is_some()
        || b.inside_v.is_some()
}

pub fn layout_table(
    doc: &Document,
    tbl: &Table,
    section: &SectionProps,
    table_left_pt: f64,
    avail_width_pt: f64,
    fonts: &mut FontManager,
) -> LaidOutTable {
    layout_table_with_options(
        doc,
        tbl,
        section,
        table_left_pt,
        avail_width_pt,
        fonts,
        LayoutOptions::default(),
    )
}

pub fn layout_table_with_options(
    doc: &Document,
    tbl: &Table,
    section: &SectionProps,
    table_left_pt: f64,
    avail_width_pt: f64,
    fonts: &mut FontManager,
    opts: LayoutOptions,
) -> LaidOutTable {
    let target_w = match tbl.width {
        TableWidth::Dxa(d) if d > 0 => twips_to_pt(d),
        TableWidth::Pct(p) if p > 0 => avail_width_pt * (f64::from(p) / 5000.0),
        _ => avail_width_pt,
    };

    let col_widths = solve_column_widths(doc, tbl, section, target_w, fonts);
    let ncols = col_widths.len();
    let mut col_xs = Vec::with_capacity(ncols + 1);
    let mut cx = table_left_pt;
    col_xs.push(cx);
    for w in &col_widths {
        cx += w;
        col_xs.push(cx);
    }

    let mar_l = twips_to_pt(tbl.cell_mar_left);
    let mar_r = twips_to_pt(tbl.cell_mar_right);
    let mar_t = twips_to_pt(tbl.cell_mar_top);
    let mar_b = twips_to_pt(tbl.cell_mar_bottom);
    let bw = tbl.border_pt;
    let has_tbl_borders = table_has_explicit_borders(&tbl.borders);

    // Precompute grid cell index map: grid[row_idx][col_idx] = Some(cell_idx_in_row)
    let mut grid: Vec<Vec<Option<usize>>> = Vec::with_capacity(tbl.rows.len());
    for row in &tbl.rows {
        let mut rmap = vec![None; ncols];
        let mut c = 0usize;
        for (ci, cell) in row.cells.iter().enumerate() {
            let span = cell.grid_span.max(1);
            for slot in rmap.iter_mut().skip(c).take(span) {
                *slot = Some(ci);
            }
            c += span;
        }
        grid.push(rmap);
    }

    let mut out_rows = Vec::with_capacity(tbl.rows.len());
    let num_rows = tbl.rows.len();

    for (r_idx, row) in tbl.rows.iter().enumerate() {
        let mut row_lines: Vec<LayoutLine> = Vec::new();
        let mut row_styled: Vec<StyledTableLine> = Vec::new();
        let mut row_glines: Vec<LayoutGraphicLine> = Vec::new();
        let mut row_borders: Vec<LaidOutTableBorder> = Vec::new();
        let mut row_fills: Vec<LaidOutCellRect> = Vec::new();
        let mut row_images: Vec<LayoutImage> = Vec::new();
        let mut row_shapes: Vec<(DocxShape, [f64; 4])> = Vec::new();
        let mut row_fn_refs: Vec<i32> = Vec::new();
        let mut row_en_refs: Vec<i32> = Vec::new();
        let mut max_content_h: f64 = 0.0;
        let mut col_cursor = 0usize;
        let mut cell_spans: Vec<(usize, usize, usize)> = Vec::new(); // (c_start, c_end, cell_idx)

        for (cell_idx, cell) in row.cells.iter().enumerate() {
            let span = cell.grid_span.max(1);
            let c_start = col_cursor.min(ncols.saturating_sub(1));
            let c_end = (col_cursor + span).min(ncols);
            let cell_x0 = col_xs.get(c_start).copied().unwrap_or(table_left_pt);
            let cell_x1 = col_xs.get(c_end).copied().unwrap_or(cell_x0 + 50.0);
            // Left border half-width shifts inner content start right to match Office PDF border centering
            let left_bw = if c_start == 0 {
                tbl.borders
                    .left
                    .as_ref()
                    .filter(|b| b.style != BorderStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
            } else {
                tbl.borders
                    .inside_v
                    .as_ref()
                    .filter(|b| b.style != BorderStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
            };
            let cell_content_x = cell_x0 + mar_l + left_bw * 0.5;
            let inner_w = (cell_x1 - cell_x0 - mar_l - mar_r - left_bw * 0.5).max(1.0);
            cell_spans.push((c_start, c_end, cell_idx));

            // Top border thickness offsets cell content below the top/insideH stroke
            let row_top_bw = if r_idx == 0 {
                tbl.borders
                    .top
                    .as_ref()
                    .filter(|b| b.style != BorderStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
            } else {
                tbl.borders
                    .inside_h
                    .as_ref()
                    .filter(|b| b.style != BorderStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
            };
            let mut cy = mar_t + row_top_bw;
            let block_count = cell.blocks.len();
            for (b_idx, blk) in cell.blocks.iter().enumerate() {
                match blk {
                    Block::Paragraph(p) => {
                        // OOXML §17.4.66 requires a trailing <w:p/> after a nested <w:tbl> inside <w:tc>;
                        // WordprocessingML collapses that mandatory empty trailing paragraph to zero height.
                        if b_idx + 1 == block_count
                            && b_idx > 0
                            && matches!(cell.blocks.get(b_idx - 1), Some(Block::Table(_)))
                            && p.items.is_empty()
                            && p.math_display.is_none()
                        {
                            continue;
                        }
                        let lp = layout_paragraph_with_options(
                            doc,
                            p,
                            section,
                            cell_content_x,
                            inner_w,
                            None,
                            &[],
                            0.0,
                            fonts,
                            opts,
                        );
                        for pl in lp.lines {
                            let y_base = cy + pl.baseline_from_top_pt;
                            let mut chars = pl.chars;
                            for c in &mut chars {
                                c.y_baseline_pt += y_base;
                            }
                            for g in &pl.graphic_lines {
                                row_glines.push(LayoutGraphicLine {
                                    x0: g.x0,
                                    y0: g.y0 + y_base,
                                    x1: g.x1,
                                    y1: g.y1 + y_base,
                                    linewidth: g.linewidth,
                                });
                            }
                            for im in &pl.inline_images {
                                let mut copy = im.clone();
                                copy.bbox_pt = [
                                    im.bbox_pt[0],
                                    im.bbox_pt[1] + y_base,
                                    im.bbox_pt[2],
                                    im.bbox_pt[3] + y_base,
                                ];
                                row_images.push(copy);
                            }
                            for sh in &pl.inline_shapes {
                                row_shapes.push((
                                    sh.shape.clone(),
                                    [
                                        sh.bbox_pt[0],
                                        sh.bbox_pt[1] + y_base,
                                        sh.bbox_pt[2],
                                        sh.bbox_pt[3] + y_base,
                                    ],
                                ));
                            }
                            for &fid in &pl.footnote_refs {
                                if !row_fn_refs.contains(&fid) {
                                    row_fn_refs.push(fid);
                                }
                            }
                            for &eid in &pl.endnote_refs {
                                if !row_en_refs.contains(&eid) {
                                    row_en_refs.push(eid);
                                }
                            }
                            if !chars.is_empty() {
                                let ll = LayoutLine {
                                    line_index: 0,
                                    text: pl.text,
                                    x_start_pt: pl.x_start_pt,
                                    x_end_pt: pl.x_end_pt,
                                    y_baseline_pt: y_base,
                                    y_top_pt: cy,
                                    box_height_pt: pl.box_height_pt,
                                    chars,
                                };
                                row_styled.push(StyledTableLine {
                                    line: ll.clone(),
                                    char_styles: pl.char_styles,
                                });
                                row_lines.push(ll);
                            }
                            cy += pl.box_height_pt;
                        }
                    }
                    Block::Table(nested) => {
                        let nt = layout_table_with_options(
                            doc,
                            nested,
                            section,
                            cell_content_x,
                            inner_w,
                            fonts,
                            opts,
                        );
                        for nr in nt.rows {
                            for mut nl in nr.lines {
                                nl.y_top_pt += cy;
                                nl.y_baseline_pt += cy;
                                for c in &mut nl.chars {
                                    c.y_baseline_pt += cy;
                                }
                                row_lines.push(nl);
                            }
                            for mut sl in nr.styled_lines {
                                sl.line.y_top_pt += cy;
                                sl.line.y_baseline_pt += cy;
                                for c in &mut sl.line.chars {
                                    c.y_baseline_pt += cy;
                                }
                                row_styled.push(sl);
                            }
                            for mut ng in nr.graphic_lines {
                                ng.y0 += cy;
                                ng.y1 += cy;
                                row_glines.push(ng);
                            }
                            for mut nb in nr.borders {
                                nb.y0 += cy;
                                nb.y1 += cy;
                                row_borders.push(nb);
                            }
                            for mut nf in nr.cell_fills {
                                nf.y += cy;
                                row_fills.push(nf);
                            }
                            for mut ni in nr.images {
                                ni.bbox_pt[1] += cy;
                                ni.bbox_pt[3] += cy;
                                row_images.push(ni);
                            }
                            for (ns, mut bb) in nr.shapes {
                                bb[1] += cy;
                                bb[3] += cy;
                                row_shapes.push((ns, bb));
                            }
                            cy += nr.height_pt;
                        }
                    }
                }
            }
            let cell_h = cy + mar_b;
            if cell.vmerge != VMerge::Continue {
                max_content_h = max_content_h.max(cell_h);
            }
            col_cursor += span;
        }

        let row_border_h = if r_idx == 0 {
            tbl.borders
                .top
                .as_ref()
                .filter(|b| b.style != BorderStyle::None)
                .map(|b| b.width_pt)
                .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
        } else {
            tbl.borders
                .inside_h
                .as_ref()
                .filter(|b| b.style != BorderStyle::None)
                .map(|b| b.width_pt)
                .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
        };
        let row_h = match (row.height_twips, row.height_rule) {
            (Some(h), LineSpacingRule::Exact) => twips_to_pt(h),
            (Some(h), LineSpacingRule::AtLeast) => max_content_h.max(twips_to_pt(h) + row_border_h),
            _ => max_content_h.max(12.0),
        };

        // Emit cell background fills and conflict-resolved borders (including diagonal headers!)
        let mut push_border =
            |x0: f64, y0: f64, x1: f64, y1: f64, spec: &BorderSpec, diag: bool| {
                let color = spec
                    .color
                    .as_deref()
                    .and_then(parse_ooxml_color)
                    .unwrap_or(Rgba::BLACK);
                row_glines.push(LayoutGraphicLine {
                    x0,
                    y0,
                    x1,
                    y1,
                    linewidth: spec.width_pt,
                });
                row_borders.push(LaidOutTableBorder {
                    x0,
                    y0,
                    x1,
                    y1,
                    style: spec.style,
                    width_pt: spec.width_pt,
                    color,
                    is_diagonal: diag,
                });
            };

        for &(c_start, c_end, cell_idx) in &cell_spans {
            let cell = &row.cells[cell_idx];
            let x0 = col_xs[c_start];
            let x1 = col_xs[c_end];

            // Cell shading (cell overrides table shading)
            if let Some(fill) = cell
                .shading_fill
                .as_deref()
                .or(tbl.shading_fill.as_deref())
                .and_then(parse_ooxml_color)
            {
                row_fills.push(LaidOutCellRect {
                    x: x0,
                    y: 0.0,
                    w: (x1 - x0).max(0.0),
                    h: row_h,
                    fill,
                });
            }

            // Top border: suppressed on vMerge::Continue (unless r_idx == 0)
            if r_idx == 0 || cell.vmerge != VMerge::Continue {
                let above_bottom = if r_idx > 0 {
                    grid.get(r_idx - 1)
                        .and_then(|g| g.get(c_start))
                        .copied()
                        .flatten()
                        .and_then(|ci| tbl.rows[r_idx - 1].cells.get(ci))
                        .and_then(|c| c.borders.bottom.as_ref())
                } else {
                    None
                };
                let tbl_def = if r_idx == 0 {
                    tbl.borders.top.as_ref()
                } else {
                    tbl.borders.inside_h.as_ref()
                };
                if let Some(spec) = resolve_border_conflict(
                    above_bottom,
                    cell.borders.top.as_ref(),
                    tbl_def,
                    has_tbl_borders,
                    bw,
                ) {
                    push_border(x0, 0.0, x1, 0.0, &spec, false);
                }
            }

            // Bottom border: suppressed if the cell directly below is a vMerge::Continue
            let below_continues = if r_idx + 1 < num_rows {
                grid.get(r_idx + 1)
                    .and_then(|g| g.get(c_start))
                    .copied()
                    .flatten()
                    .and_then(|ci| tbl.rows[r_idx + 1].cells.get(ci))
                    .is_some_and(|c| c.vmerge == VMerge::Continue)
            } else {
                false
            };
            if !below_continues {
                let below_top = if r_idx + 1 < num_rows {
                    grid.get(r_idx + 1)
                        .and_then(|g| g.get(c_start))
                        .copied()
                        .flatten()
                        .and_then(|ci| tbl.rows[r_idx + 1].cells.get(ci))
                        .and_then(|c| c.borders.top.as_ref())
                } else {
                    None
                };
                let tbl_def = if r_idx + 1 == num_rows {
                    tbl.borders.bottom.as_ref()
                } else {
                    tbl.borders.inside_h.as_ref()
                };
                if let Some(spec) = resolve_border_conflict(
                    cell.borders.bottom.as_ref(),
                    below_top,
                    tbl_def,
                    has_tbl_borders,
                    bw,
                ) {
                    push_border(x0, row_h, x1, row_h, &spec, false);
                }
            }

            // Left border
            let left_neighbor_right = if c_start > 0 {
                grid.get(r_idx)
                    .and_then(|g| g.get(c_start - 1))
                    .copied()
                    .flatten()
                    .and_then(|ci| row.cells.get(ci))
                    .and_then(|c| c.borders.right.as_ref())
            } else {
                None
            };
            let left_def = if c_start == 0 {
                tbl.borders.left.as_ref()
            } else {
                tbl.borders.inside_v.as_ref()
            };
            if let Some(spec) = resolve_border_conflict(
                left_neighbor_right,
                cell.borders.left.as_ref(),
                left_def,
                has_tbl_borders,
                bw,
            ) {
                push_border(x0, 0.0, x0, row_h, &spec, false);
            }

            // Right border
            let right_neighbor_left = if c_end < ncols {
                grid.get(r_idx)
                    .and_then(|g| g.get(c_end))
                    .copied()
                    .flatten()
                    .and_then(|ci| row.cells.get(ci))
                    .and_then(|c| c.borders.left.as_ref())
            } else {
                None
            };
            let right_def = if c_end >= ncols {
                tbl.borders.right.as_ref()
            } else {
                tbl.borders.inside_v.as_ref()
            };
            if let Some(spec) = resolve_border_conflict(
                cell.borders.right.as_ref(),
                right_neighbor_left,
                right_def,
                has_tbl_borders,
                bw,
            ) {
                push_border(x1, 0.0, x1, row_h, &spec, false);
            }

            // Diagonal cell borders (Chinese official diagonal table headers 斜线表头)
            if let Some(ref tl2br) = cell.borders.tl2br
                && tl2br.style != BorderStyle::None
                && tl2br.width_pt > 0.0
            {
                push_border(x0, 0.0, x1, row_h, tl2br, true);
            }
            if let Some(ref tr2bl) = cell.borders.tr2bl
                && tr2bl.style != BorderStyle::None
                && tr2bl.width_pt > 0.0
            {
                push_border(x1, 0.0, x0, row_h, tr2bl, true);
            }
        }

        out_rows.push(LaidOutTableRow {
            is_header: row.is_header,
            cant_split: row.cant_split,
            height_pt: row_h,
            lines: row_lines,
            styled_lines: row_styled,
            graphic_lines: row_glines,
            borders: row_borders,
            cell_fills: row_fills,
            images: row_images,
            shapes: row_shapes,
            footnote_refs: row_fn_refs,
            endnote_refs: row_en_refs,
        });
    }

    LaidOutTable {
        col_xs,
        rows: out_rows,
    }
}

fn solve_column_widths(
    doc: &Document,
    tbl: &Table,
    section: &SectionProps,
    target_w: f64,
    fonts: &mut FontManager,
) -> Vec<f64> {
    let ncols = tbl.grid_cols_twips.len().max(
        tbl.rows
            .iter()
            .map(|r| r.cells.iter().map(|c| c.grid_span.max(1)).sum::<usize>())
            .max()
            .unwrap_or(1),
    );
    if ncols == 0 {
        return Vec::new();
    }

    // Percentage cell widths on first row
    if let Some(first_row) = tbl.rows.first() {
        let all_pct = !first_row.cells.is_empty()
            && first_row
                .cells
                .iter()
                .all(|c| matches!(c.width, TableWidth::Pct(p) if p > 0));
        if all_pct && first_row.cells.len() == ncols {
            let sum_pct: f64 = first_row
                .cells
                .iter()
                .map(|c| match c.width {
                    TableWidth::Pct(p) => f64::from(p),
                    _ => 0.0,
                })
                .sum();
            if sum_pct > 0.0 {
                return first_row
                    .cells
                    .iter()
                    .map(|c| match c.width {
                        TableWidth::Pct(p) => target_w * (f64::from(p) / sum_pct),
                        _ => target_w / (ncols as f64),
                    })
                    .collect();
            }
        }
    }

    if tbl.fixed_layout && tbl.grid_cols_twips.len() == ncols {
        return tbl
            .grid_cols_twips
            .iter()
            .map(|&w| twips_to_pt(w))
            .collect();
    }

    // Autofit: compute min and max content widths per column
    let pad = twips_to_pt(tbl.cell_mar_left + tbl.cell_mar_right);
    let mut min_w = vec![pad + 10.5; ncols];
    let mut max_w = vec![pad + 10.5; ncols];

    for row in &tbl.rows {
        let mut c_idx = 0usize;
        for cell in &row.cells {
            if cell.grid_span == 1 && c_idx < ncols {
                for blk in &cell.blocks {
                    match blk {
                        Block::Paragraph(p) => {
                            // Measure unwrapped width using a wide virtual column
                            let lp = layout_paragraph_with_options(
                                doc,
                                p,
                                section,
                                0.0,
                                10000.0,
                                None,
                                &[],
                                0.0,
                                fonts,
                                LayoutOptions::default(),
                            );
                            let line_w = lp
                                .lines
                                .iter()
                                .map(|l| l.x_end_pt - l.x_start_pt)
                                .fold(0.0_f64, f64::max);
                            max_w[c_idx] = max_w[c_idx].max(line_w + pad);
                            let first_char_w = lp
                                .lines
                                .first()
                                .and_then(|l| l.chars.first())
                                .map(|c| c.adv_pt)
                                .unwrap_or(10.5);
                            min_w[c_idx] = min_w[c_idx].max(first_char_w + pad);
                        }
                        Block::Table(nested) => {
                            let nested_w = match nested.width {
                                TableWidth::Dxa(d) if d > 0 => twips_to_pt(d),
                                _ => nested
                                    .grid_cols_twips
                                    .iter()
                                    .map(|&w| twips_to_pt(w))
                                    .sum::<f64>()
                                    .max(60.0),
                            };
                            max_w[c_idx] = max_w[c_idx].max(nested_w + pad);
                            min_w[c_idx] = min_w[c_idx].max((nested_w * 0.5).max(30.0) + pad);
                        }
                    }
                }
            }
            c_idx += cell.grid_span.max(1);
        }
    }

    let sum_min: f64 = min_w.iter().sum();
    let sum_max: f64 = max_w.iter().sum();
    if sum_max <= target_w + 0.01 {
        let extra = (target_w - sum_max).max(0.0);
        let denom = sum_max.max(1.0);
        max_w.iter().map(|&w| w + extra * (w / denom)).collect()
    } else if sum_min >= target_w {
        let denom = sum_min.max(1.0);
        min_w.iter().map(|&w| target_w * (w / denom)).collect()
    } else {
        let avail_extra = target_w - sum_min;
        let want_extra: f64 = max_w
            .iter()
            .zip(min_w.iter())
            .map(|(mx, mn)| (mx - mn).max(0.0))
            .sum();
        let denom = want_extra.max(1.0);
        min_w
            .iter()
            .zip(max_w.iter())
            .map(|(&mn, &mx)| mn + avail_extra * ((mx - mn).max(0.0) / denom))
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn border_conflict_resolution_honors_ooxml_precedence() {
        let thin_black = BorderSpec {
            style: BorderStyle::Single,
            width_pt: 0.5,
            color: None,
            explicit: true,
        };
        let wide_black = BorderSpec {
            style: BorderStyle::Single,
            width_pt: 2.0,
            color: None,
            explicit: true,
        };
        let double_same = BorderSpec {
            style: BorderStyle::Double,
            width_pt: 0.5,
            color: None,
            explicit: true,
        };
        let thin_red = BorderSpec {
            style: BorderStyle::Single,
            width_pt: 0.5,
            color: Some("FF0000".to_string()),
            explicit: true,
        };
        let table_default = BorderSpec {
            style: BorderStyle::Single,
            width_pt: 1.5,
            color: Some("0000FF".to_string()),
            explicit: false,
        };

        // 1. Explicit cell border overrides table border even if table border is wider
        let r1 = resolve_border_conflict(Some(&thin_black), None, Some(&table_default), true, 0.5)
            .expect("winner");
        assert!((r1.width_pt - 0.5).abs() < 1e-6);

        // 2. Wider wins over thinner on shared edge
        let r2 = resolve_border_conflict(Some(&thin_black), Some(&wide_black), None, true, 0.5)
            .expect("winner");
        assert!((r2.width_pt - 2.0).abs() < 1e-6);

        // 3. Double wins over Single at equal width
        let r3 = resolve_border_conflict(Some(&thin_black), Some(&double_same), None, true, 0.5)
            .expect("winner");
        assert_eq!(r3.style, BorderStyle::Double);

        // 4. Non-black color wins over black/auto at equal width and style
        let r4 = resolve_border_conflict(Some(&thin_black), Some(&thin_red), None, true, 0.5)
            .expect("winner");
        assert_eq!(r4.color.as_deref(), Some("FF0000"));
    }

    #[test]
    fn diagonal_header_nested_table_and_vmerge_border_suppression() {
        let mut fonts = FontManager::new_empty();
        let doc = Document::default();
        let sec = SectionProps::default();

        let nested = Table {
            fixed_layout: true,
            grid_cols_twips: vec![1200, 1200],
            border_pt: 0.5,
            rows: vec![TableRow {
                cells: vec![
                    TableCell {
                        grid_span: 1,
                        shading_fill: Some("E3F2FD".to_string()),
                        blocks: vec![Block::Paragraph(Paragraph {
                            items: vec![ParaItem::Run(Run {
                                rpr: RunProps::default(),
                                content: RunContent::Text("SubA".to_string()),
                            })],
                            ..Paragraph::default()
                        })],
                        ..TableCell::default()
                    },
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(Paragraph {
                            items: vec![ParaItem::Run(Run {
                                rpr: RunProps::default(),
                                content: RunContent::Text("SubB".to_string()),
                            })],
                            ..Paragraph::default()
                        })],
                        ..TableCell::default()
                    },
                ],
                ..TableRow::default()
            }],
            ..Table::default()
        };

        let outer = Table {
            fixed_layout: true,
            grid_cols_twips: vec![2400, 3600],
            border_pt: 0.5,
            rows: vec![
                TableRow {
                    is_header: true,
                    cant_split: true,
                    cells: vec![
                        TableCell {
                            grid_span: 1,
                            vmerge: VMerge::Restart,
                            shading_fill: Some("DDEBF7".to_string()),
                            borders: CellBorders {
                                tl2br: Some(BorderSpec {
                                    style: BorderStyle::Single,
                                    width_pt: 1.0,
                                    color: Some("1F4E79".to_string()),
                                    explicit: true,
                                }),
                                tr2bl: Some(BorderSpec {
                                    style: BorderStyle::Dashed,
                                    width_pt: 0.75,
                                    color: Some("C00000".to_string()),
                                    explicit: true,
                                }),
                                ..CellBorders::default()
                            },
                            blocks: vec![Block::Paragraph(Paragraph {
                                items: vec![ParaItem::Run(Run {
                                    rpr: RunProps::default(),
                                    content: RunContent::Text("项目/时间".to_string()),
                                })],
                                ..Paragraph::default()
                            })],
                            ..TableCell::default()
                        },
                        TableCell {
                            grid_span: 1,
                            blocks: vec![Block::Table(nested)],
                            ..TableCell::default()
                        },
                    ],
                    ..TableRow::default()
                },
                TableRow {
                    cells: vec![
                        TableCell {
                            grid_span: 1,
                            vmerge: VMerge::Continue,
                            blocks: vec![Block::Paragraph(Paragraph::default())],
                            ..TableCell::default()
                        },
                        TableCell {
                            grid_span: 1,
                            blocks: vec![Block::Paragraph(Paragraph {
                                items: vec![ParaItem::Run(Run {
                                    rpr: RunProps::default(),
                                    content: RunContent::Text("Row2".to_string()),
                                })],
                                ..Paragraph::default()
                            })],
                            ..TableCell::default()
                        },
                    ],
                    ..TableRow::default()
                },
            ],
            ..Table::default()
        };

        let laid = layout_table(&doc, &outer, &sec, 72.0, 400.0, &mut fonts);
        assert_eq!(laid.rows.len(), 2);

        // Diagonal borders emitted on header cell 0
        let diag_count = laid.rows[0]
            .borders
            .iter()
            .filter(|b| b.is_diagonal)
            .count();
        assert_eq!(
            diag_count, 2,
            "expected both tl2br and tr2bl diagonal borders"
        );

        // Nested table text + nested cell fill propagated into outer row 0
        assert!(laid.rows[0].lines.iter().any(|l| l.text.contains("SubA")));
        assert!(laid.rows[0].lines.iter().any(|l| l.text.contains("SubB")));
        assert!(
            laid.rows[0].cell_fills.len() >= 2,
            "expected outer + nested cell shading rects"
        );

        // vMerge continuation suppresses top border on row 1 col 0 and bottom border on row 0 col 0
        let col0_x0 = laid.col_xs[0];
        let col0_x1 = laid.col_xs[1];
        let row1_col0_top = laid.rows[1].borders.iter().any(|b| {
            !b.is_diagonal
                && (b.y0 - 0.0).abs() < 1e-4
                && (b.y1 - 0.0).abs() < 1e-4
                && (b.x0 - col0_x0).abs() < 1e-4
                && (b.x1 - col0_x1).abs() < 1e-4
        });
        assert!(
            !row1_col0_top,
            "vMerge continuation must suppress top inner horizontal border"
        );
    }
}
