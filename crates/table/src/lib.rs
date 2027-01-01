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
    pub text_direction: TextDirection,
    pub cell_bbox_pt: Option<[f64; 4]>,
}

#[derive(Debug, Clone)]
pub struct LaidOutTableRow {
    pub is_header: bool,
    pub cant_split: bool,
    pub height_pt: f64,
    pub lines: Vec<LayoutLine>,                // y relative to row top = 0
    pub styled_lines: Vec<StyledTableLine>,    // full-color parallel metadata for ScenePage
    pub graphic_lines: Vec<LayoutGraphicLine>, // relative to row top = 0 (all rules + borders)
    pub inline_rules: Vec<LayoutGraphicLine>, // inline paragraph/OMML rules (fraction bars, radical vinculums)
    pub borders: Vec<LaidOutTableBorder>,     // resolved colored/styled/diagonal borders
    pub cell_fills: Vec<LaidOutCellRect>,     // cell shading rects relative to row top = 0
    pub images: Vec<LayoutImage>,             // inline images in cells relative to row top = 0
    pub shapes: Vec<(DocxShape, [f64; 4])>,   // inline shapes in cells relative to row top = 0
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
    let fallback_spec = if has_any_table_borders || fallback_pt <= 0.0 {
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

fn resolve_table_style(doc: &Document, tbl: &Table) -> (TableBorders, Option<String>) {
    let mut borders = TableBorders::default();
    let mut shading: Option<String> = None;
    if let Some(style_id) = tbl.style_id.as_deref() {
        let mut chain: Vec<&StyleDef> = Vec::new();
        let mut cur = Some(style_id);
        let mut depth = 0usize;
        while let Some(id) = cur {
            if depth >= 16 {
                break;
            }
            depth += 1;
            if let Some(def) = doc.styles.styles.get(id) {
                chain.push(def);
                cur = def.based_on.as_deref();
            } else {
                break;
            }
        }
        for def in chain.into_iter().rev() {
            borders.merge_from(&def.tbl_borders);
            if def.tbl_shading_fill.is_some() {
                shading = def.tbl_shading_fill.clone();
            }
        }
    }
    borders.merge_from(&tbl.borders);
    if tbl.shading_fill.is_some() {
        shading = tbl.shading_fill.clone();
    }
    (borders, shading)
}

struct CellLaidOut {
    c_start: usize,
    c_end: usize,
    cell_idx: usize,
    row_span: usize,
    valign: CellVAlign,
    text_direction: TextDirection,
    cell_x0: f64,
    cell_x1: f64,
    content_h: f64,
    lines: Vec<LayoutLine>,
    styled_lines: Vec<StyledTableLine>,
    graphic_lines: Vec<LayoutGraphicLine>,
    borders: Vec<LaidOutTableBorder>,
    cell_fills: Vec<LaidOutCellRect>,
    images: Vec<LayoutImage>,
    shapes: Vec<(DocxShape, [f64; 4])>,
    footnote_refs: Vec<i32>,
    endnote_refs: Vec<i32>,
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
    let grid_sum_pt: f64 = tbl.grid_cols_twips.iter().map(|&w| twips_to_pt(w)).sum();
    let target_w = match tbl.width {
        TableWidth::Dxa(d) if d > 0 => twips_to_pt(d),
        TableWidth::Pct(p) if p > 0 => avail_width_pt * (f64::from(p) / 5000.0),
        _ if grid_sum_pt > 0.0 => grid_sum_pt.min(avail_width_pt),
        _ => avail_width_pt,
    };

    let col_widths = solve_column_widths(doc, tbl, section, target_w, avail_width_pt, fonts);
    let ncols = col_widths.len();
    let total_w: f64 = col_widths.iter().sum();
    let start_x = table_left_pt
        + match tbl.align {
            Alignment::Center => (avail_width_pt - total_w).max(0.0) * 0.5,
            Alignment::Right => (avail_width_pt - total_w).max(0.0),
            _ => 0.0,
        };
    let mut col_xs = Vec::with_capacity(ncols + 1);
    let mut cx = start_x;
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
    let (resolved_borders, resolved_shading) = resolve_table_style(doc, tbl);
    let has_tbl_borders = table_has_explicit_borders(&resolved_borders);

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

    let num_rows = tbl.rows.len();
    let mut all_row_cells: Vec<Vec<CellLaidOut>> = Vec::with_capacity(num_rows);
    let mut row_heights: Vec<f64> = Vec::with_capacity(num_rows);

    // Pass 1: lay out every cell independently and compute natural single-row heights
    for (r_idx, row) in tbl.rows.iter().enumerate() {
        let mut cells_buf: Vec<CellLaidOut> = Vec::with_capacity(row.cells.len());
        let mut max_single_row_h: f64 = 0.0;
        let mut col_cursor = 0usize;

        let row_top_bw = if r_idx == 0 {
            resolved_borders
                .top
                .as_ref()
                .filter(|b| b.style != BorderStyle::None)
                .map(|b| b.width_pt)
                .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
        } else {
            resolved_borders
                .inside_h
                .as_ref()
                .filter(|b| b.style != BorderStyle::None)
                .map(|b| b.width_pt)
                .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
        };

        for (cell_idx, cell) in row.cells.iter().enumerate() {
            let span = cell.grid_span.max(1);
            let c_start = col_cursor.min(ncols.saturating_sub(1));
            let c_end = (col_cursor + span).min(ncols);
            let cell_x0 = col_xs.get(c_start).copied().unwrap_or(start_x);
            let cell_x1 = col_xs.get(c_end).copied().unwrap_or(cell_x0 + 50.0);

            // Compute vertical span for vMerge cells
            let mut row_span = 1usize;
            if cell.vmerge != VMerge::Continue {
                let mut nr = r_idx + 1;
                while nr < num_rows {
                    let cont = grid
                        .get(nr)
                        .and_then(|g| g.get(c_start))
                        .copied()
                        .flatten()
                        .and_then(|ci| tbl.rows[nr].cells.get(ci))
                        .is_some_and(|c| c.vmerge == VMerge::Continue);
                    if cont {
                        row_span += 1;
                        nr += 1;
                    } else {
                        break;
                    }
                }
            }

            let left_bw = if c_start == 0 {
                resolved_borders
                    .left
                    .as_ref()
                    .filter(|b| b.style != BorderStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
            } else {
                resolved_borders
                    .inside_v
                    .as_ref()
                    .filter(|b| b.style != BorderStyle::None)
                    .map(|b| b.width_pt)
                    .unwrap_or(if has_tbl_borders { 0.0 } else { bw })
            };
            let cell_content_x = cell_x0 + mar_l + left_bw * 0.5;
            let inner_w = (cell_x1 - cell_x0 - mar_l - mar_r - left_bw * 0.5).max(1.0);

            let mut c_lines: Vec<LayoutLine> = Vec::new();
            let mut c_styled: Vec<StyledTableLine> = Vec::new();
            let mut c_glines: Vec<LayoutGraphicLine> = Vec::new();
            let mut c_borders: Vec<LaidOutTableBorder> = Vec::new();
            let mut c_fills: Vec<LaidOutCellRect> = Vec::new();
            let mut c_images: Vec<LayoutImage> = Vec::new();
            let mut c_shapes: Vec<(DocxShape, [f64; 4])> = Vec::new();
            let mut c_fn_refs: Vec<i32> = Vec::new();
            let mut c_en_refs: Vec<i32> = Vec::new();

            let mut cy = mar_t + row_top_bw;
            let block_count = cell.blocks.len();
            if cell.vmerge != VMerge::Continue {
                for (b_idx, blk) in cell.blocks.iter().enumerate() {
                    match blk {
                        Block::Paragraph(p) => {
                            if b_idx + 1 == block_count
                                && b_idx > 0
                                && matches!(cell.blocks.get(b_idx - 1), Some(Block::Table(_)))
                                && p.items.is_empty()
                                && p.math_display.is_none()
                            {
                                continue;
                            }
                            let para_wrap_w = if cell.text_direction != TextDirection::Horizontal {
                                360.0_f64.max(inner_w)
                            } else {
                                inner_w
                            };
                            let lp = layout_paragraph_with_options(
                                doc,
                                p,
                                section,
                                cell_content_x,
                                para_wrap_w,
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
                                    c_glines.push(LayoutGraphicLine {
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
                                    c_images.push(copy);
                                }
                                for sh in &pl.inline_shapes {
                                    c_shapes.push((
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
                                    if !c_fn_refs.contains(&fid) {
                                        c_fn_refs.push(fid);
                                    }
                                }
                                for &eid in &pl.endnote_refs {
                                    if !c_en_refs.contains(&eid) {
                                        c_en_refs.push(eid);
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
                                    c_styled.push(StyledTableLine {
                                        line: ll.clone(),
                                        char_styles: pl.char_styles,
                                        text_direction: cell.text_direction,
                                        cell_bbox_pt: None,
                                    });
                                    c_lines.push(ll);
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
                                    c_lines.push(nl);
                                }
                                for mut sl in nr.styled_lines {
                                    sl.line.y_top_pt += cy;
                                    sl.line.y_baseline_pt += cy;
                                    for c in &mut sl.line.chars {
                                        c.y_baseline_pt += cy;
                                    }
                                    c_styled.push(sl);
                                }
                                for mut ng in nr.graphic_lines {
                                    ng.y0 += cy;
                                    ng.y1 += cy;
                                    c_glines.push(ng);
                                }
                                for mut nb in nr.borders {
                                    nb.y0 += cy;
                                    nb.y1 += cy;
                                    c_borders.push(nb);
                                }
                                for mut nf in nr.cell_fills {
                                    nf.y += cy;
                                    c_fills.push(nf);
                                }
                                for mut ni in nr.images {
                                    ni.bbox_pt[1] += cy;
                                    ni.bbox_pt[3] += cy;
                                    c_images.push(ni);
                                }
                                for (ns, mut bb) in nr.shapes {
                                    bb[1] += cy;
                                    bb[3] += cy;
                                    c_shapes.push((ns, bb));
                                }
                                cy += nr.height_pt;
                            }
                        }
                    }
                }
            }

            let mut cell_h = cy + mar_b;
            if cell.text_direction != TextDirection::Horizontal && !c_lines.is_empty() {
                let max_line_w = c_lines
                    .iter()
                    .map(|l| (l.x_end_pt - l.x_start_pt).max(0.0))
                    .fold(0.0_f64, f64::max);
                let char_stack_h = c_lines
                    .iter()
                    .map(|l| l.chars.iter().map(|c| c.size_pt * 1.08).sum::<f64>())
                    .fold(0.0_f64, f64::max);
                let needed_h = match cell.text_direction {
                    TextDirection::VerticalTbRl => char_stack_h.min(360.0),
                    TextDirection::VerticalBtLr => max_line_w.min(360.0),
                    TextDirection::Horizontal => 0.0,
                };
                cell_h = cell_h.max(needed_h + mar_t + mar_b + 8.0);
            }
            if cell.vmerge != VMerge::Continue && row_span == 1 {
                max_single_row_h = max_single_row_h.max(cell_h);
            }
            cells_buf.push(CellLaidOut {
                c_start,
                c_end,
                cell_idx,
                row_span,
                valign: cell.valign,
                text_direction: cell.text_direction,
                cell_x0,
                cell_x1,
                content_h: cell_h,
                lines: c_lines,
                styled_lines: c_styled,
                graphic_lines: c_glines,
                borders: c_borders,
                cell_fills: c_fills,
                images: c_images,
                shapes: c_shapes,
                footnote_refs: c_fn_refs,
                endnote_refs: c_en_refs,
            });
            col_cursor += span;
        }

        let row_h = match (row.height_twips, row.height_rule) {
            (Some(h), LineSpacingRule::Exact) => twips_to_pt(h),
            (Some(h), LineSpacingRule::AtLeast) => {
                max_single_row_h.max(twips_to_pt(h) + row_top_bw)
            }
            _ => max_single_row_h.max(12.0),
        };
        row_heights.push(row_h);
        all_row_cells.push(cells_buf);
    }

    // Pass 2: distribute multi-row vMerge cell height deficits across their spanned rows
    for r_idx in 0..num_rows {
        for cell in &all_row_cells[r_idx] {
            if cell.row_span > 1 {
                let end_r = (r_idx + cell.row_span).min(num_rows);
                let spanned_h: f64 = row_heights[r_idx..end_r].iter().sum();
                if cell.content_h > spanned_h + 0.01 {
                    let deficit = cell.content_h - spanned_h;
                    let flex_indices: Vec<usize> = (r_idx..end_r)
                        .filter(|&ri| tbl.rows[ri].height_rule != LineSpacingRule::Exact)
                        .collect();
                    if !flex_indices.is_empty() {
                        let per = deficit / (flex_indices.len() as f64);
                        for ri in flex_indices {
                            row_heights[ri] += per;
                        }
                    } else {
                        let per = deficit / ((end_r - r_idx).max(1) as f64);
                        for h in &mut row_heights[r_idx..end_r] {
                            *h += per;
                        }
                    }
                }
            }
        }
    }

    // Pass 3: apply cell vAlign shifts and emit borders + cell fills into LaidOutTableRow
    let mut out_rows = Vec::with_capacity(num_rows);
    for (r_idx, (row, cells_buf)) in tbl.rows.iter().zip(all_row_cells).enumerate() {
        let row_h = row_heights[r_idx];
        let mut row_lines: Vec<LayoutLine> = Vec::new();
        let mut row_styled: Vec<StyledTableLine> = Vec::new();
        let mut row_glines: Vec<LayoutGraphicLine> = Vec::new();
        let mut row_inline_rules: Vec<LayoutGraphicLine> = Vec::new();
        let mut row_borders: Vec<LaidOutTableBorder> = Vec::new();
        let mut row_fills: Vec<LaidOutCellRect> = Vec::new();
        let mut row_images: Vec<LayoutImage> = Vec::new();
        let mut row_shapes: Vec<(DocxShape, [f64; 4])> = Vec::new();
        let mut row_fn_refs: Vec<i32> = Vec::new();
        let mut row_en_refs: Vec<i32> = Vec::new();

        let mut cell_spans: Vec<(usize, usize, usize)> = Vec::with_capacity(cells_buf.len());
        for mut cb in cells_buf {
            cell_spans.push((cb.c_start, cb.c_end, cb.cell_idx));
            let end_r = (r_idx + cb.row_span).min(num_rows);
            let cell_box_h: f64 = row_heights[r_idx..end_r].iter().sum();
            if cb.text_direction != TextDirection::Horizontal {
                let bb = [cb.cell_x0, 0.0, cb.cell_x1, cell_box_h];
                for sl in &mut cb.styled_lines {
                    sl.text_direction = cb.text_direction;
                    sl.cell_bbox_pt = Some(bb);
                }
            }
            let dy = if cb.text_direction != TextDirection::Horizontal {
                0.0
            } else {
                match cb.valign {
                    CellVAlign::Top => 0.0,
                    CellVAlign::Center => ((cell_box_h - cb.content_h).max(0.0)) * 0.5,
                    CellVAlign::Bottom => (cell_box_h - cb.content_h).max(0.0),
                }
            };
            if dy > 0.01 {
                for l in &mut cb.lines {
                    l.y_top_pt += dy;
                    l.y_baseline_pt += dy;
                    for c in &mut l.chars {
                        c.y_baseline_pt += dy;
                    }
                }
                for sl in &mut cb.styled_lines {
                    sl.line.y_top_pt += dy;
                    sl.line.y_baseline_pt += dy;
                    for c in &mut sl.line.chars {
                        c.y_baseline_pt += dy;
                    }
                }
                for g in &mut cb.graphic_lines {
                    g.y0 += dy;
                    g.y1 += dy;
                }
                for b in &mut cb.borders {
                    b.y0 += dy;
                    b.y1 += dy;
                }
                for f in &mut cb.cell_fills {
                    f.y += dy;
                }
                for im in &mut cb.images {
                    im.bbox_pt[1] += dy;
                    im.bbox_pt[3] += dy;
                }
                for (_, bb) in &mut cb.shapes {
                    bb[1] += dy;
                    bb[3] += dy;
                }
            }
            row_lines.extend(cb.lines);
            row_styled.extend(cb.styled_lines);
            row_inline_rules.extend(cb.graphic_lines.iter().cloned());
            row_glines.extend(cb.graphic_lines);
            row_borders.extend(cb.borders);
            row_fills.extend(cb.cell_fills);
            row_images.extend(cb.images);
            row_shapes.extend(cb.shapes);
            for fid in cb.footnote_refs {
                if !row_fn_refs.contains(&fid) {
                    row_fn_refs.push(fid);
                }
            }
            for eid in cb.endnote_refs {
                if !row_en_refs.contains(&eid) {
                    row_en_refs.push(eid);
                }
            }
        }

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
                .or(resolved_shading.as_deref())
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
                    resolved_borders.top.as_ref()
                } else {
                    resolved_borders.inside_h.as_ref()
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
                    resolved_borders.bottom.as_ref()
                } else {
                    resolved_borders.inside_h.as_ref()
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
                resolved_borders.left.as_ref()
            } else {
                resolved_borders.inside_v.as_ref()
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
                resolved_borders.right.as_ref()
            } else {
                resolved_borders.inside_v.as_ref()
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
            inline_rules: row_inline_rules,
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
    avail_width_pt: f64,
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

    // Honor explicit <w:tblGrid><w:gridCol> widths when present for every column (matching Word/WPS layout,
    // especially critical for Chinese cover/form tables with empty underlined columns).
    if tbl.grid_cols_twips.len() == ncols && tbl.grid_cols_twips.iter().all(|&w| w > 0) {
        let grid_pts: Vec<f64> = tbl
            .grid_cols_twips
            .iter()
            .map(|&w| twips_to_pt(w))
            .collect();
        let grid_sum: f64 = grid_pts.iter().sum();
        if grid_sum > 0.0 {
            let desired = match tbl.width {
                TableWidth::Dxa(d) if d > 0 => twips_to_pt(d),
                TableWidth::Pct(p) if p > 0 => target_w,
                _ => grid_sum.min(avail_width_pt),
            };
            let scale = desired / grid_sum;
            let mut widths: Vec<f64> = grid_pts.into_iter().map(|w| w * scale).collect();
            if !tbl.fixed_layout {
                autofit_unbreakable_words(doc, tbl, section, &mut widths, fonts);
            }
            return widths;
        }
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

/// For non-fixed (`tblLayout != fixed`) tables with explicit `tblGrid`, gently borrow spare width
/// from spacious columns so single unbreakable ASCII words (e.g. `Medium`, `High`) stay on one line.
fn autofit_unbreakable_words(
    doc: &Document,
    tbl: &Table,
    section: &SectionProps,
    widths: &mut [f64],
    fonts: &mut FontManager,
) {
    let ncols = widths.len();
    if ncols < 2 {
        return;
    }
    let pad = twips_to_pt(tbl.cell_mar_left + tbl.cell_mar_right) + 1.0;
    let mut min_word_w = vec![0.0_f64; ncols];
    let mut max_line_w = vec![0.0_f64; ncols];

    for row in &tbl.rows {
        let mut c_idx = 0usize;
        for cell in &row.cells {
            let span = cell.grid_span.max(1);
            if span == 1 && c_idx < ncols {
                for blk in &cell.blocks {
                    if let Block::Paragraph(p) = blk {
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
                        for line in &lp.lines {
                            let lw = (line.x_end_pt - line.x_start_pt).max(0.0);
                            max_line_w[c_idx] = max_line_w[c_idx].max(lw + pad);
                            // Measure contiguous ASCII non-space words
                            let mut cur_w = 0.0_f64;
                            for ch in &line.chars {
                                let is_ascii_word = ch
                                    .text
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
                                if is_ascii_word && !ch.text.is_empty() {
                                    cur_w += ch.adv_pt;
                                    min_word_w[c_idx] = min_word_w[c_idx].max(cur_w + pad);
                                } else {
                                    cur_w = 0.0;
                                }
                            }
                        }
                    }
                }
            }
            c_idx += span;
        }
    }

    let mut deficits = vec![0.0_f64; ncols];
    let mut total_deficit = 0.0_f64;
    for c in 0..ncols {
        // Only borrow modest word-fit deficits (<= 45% of column width) so long URLs don't distort tables
        let desired = min_word_w[c].min(widths[c] * 1.45);
        if desired > widths[c] + 0.1 {
            let d = desired - widths[c];
            deficits[c] = d;
            total_deficit += d;
        }
    }
    if total_deficit <= 0.1 {
        return;
    }

    let mut slacks = vec![0.0_f64; ncols];
    let mut total_slack = 0.0_f64;
    for c in 0..ncols {
        if deficits[c] <= 0.0 {
            let floor_w = max_line_w[c].max(pad + 6.0);
            let s = (widths[c] - floor_w).max(0.0);
            slacks[c] = s;
            total_slack += s;
        }
    }
    if total_slack <= 0.1 {
        return;
    }

    let ratio = (total_deficit / total_slack).min(1.0);
    let actual_borrowed = total_slack * ratio;
    let grant_ratio = (actual_borrowed / total_deficit).min(1.0);
    for c in 0..ncols {
        if deficits[c] > 0.0 {
            widths[c] += deficits[c] * grant_ratio;
        } else if slacks[c] > 0.0 {
            widths[c] -= slacks[c] * ratio;
        }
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

    #[test]
    fn borderless_centered_table_vmerge_height_distribution_and_valign() {
        let mut fonts = FontManager::new_empty();
        let doc = Document::default();
        let sec = SectionProps::default();

        // 1. Borderless centered Chinese thesis cover table (border_pt = 0.0, selective bottom border only)
        let cover_tbl = Table {
            align: Alignment::Center,
            width: TableWidth::Auto,
            grid_cols_twips: vec![1800, 3600], // 90pt + 180pt = 270pt < 400pt avail
            border_pt: 0.0,
            rows: vec![TableRow {
                cells: vec![
                    TableCell {
                        grid_span: 1,
                        valign: CellVAlign::Center,
                        blocks: vec![Block::Paragraph(Paragraph {
                            items: vec![ParaItem::Run(Run {
                                rpr: RunProps::default(),
                                content: RunContent::Text("姓名：".to_string()),
                            })],
                            ..Paragraph::default()
                        })],
                        ..TableCell::default()
                    },
                    TableCell {
                        grid_span: 1,
                        valign: CellVAlign::Bottom,
                        borders: CellBorders {
                            bottom: Some(BorderSpec {
                                style: BorderStyle::Single,
                                width_pt: 0.75,
                                color: None,
                                explicit: true,
                            }),
                            ..CellBorders::default()
                        },
                        blocks: vec![Block::Paragraph(Paragraph::default())],
                        ..TableCell::default()
                    },
                ],
                ..TableRow::default()
            }],
            ..Table::default()
        };
        let laid = layout_table(&doc, &cover_tbl, &sec, 72.0, 400.0, &mut fonts);
        // Centered: start_x = 72 + (400 - 270) / 2 = 137
        assert!(
            (laid.col_xs[0] - 137.0).abs() < 0.5,
            "got {}",
            laid.col_xs[0]
        );
        assert!(
            (laid.col_xs[1] - 227.0).abs() < 0.5,
            "got {}",
            laid.col_xs[1]
        );
        assert!(
            (laid.col_xs[2] - 407.0).abs() < 0.5,
            "got {}",
            laid.col_xs[2]
        );
        // Only the single explicit bottom border on cell 1 should be emitted (zero phantom grid borders!)
        assert_eq!(laid.rows[0].borders.len(), 1);

        // 2. Multi-row vMerge cell distributes tall height across spanned rows instead of inflating Row 0
        let tall_cell_paras: Vec<Block> = (0..6)
            .map(|i| {
                Block::Paragraph(Paragraph {
                    items: vec![ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text(format!("TallLine {i}")),
                    })],
                    ..Paragraph::default()
                })
            })
            .collect();
        let vmerge_tbl = Table {
            fixed_layout: true,
            grid_cols_twips: vec![2000, 2000],
            border_pt: 0.5,
            rows: vec![
                TableRow {
                    height_twips: Some(400), // 20pt
                    height_rule: LineSpacingRule::AtLeast,
                    cells: vec![
                        TableCell {
                            grid_span: 1,
                            valign: CellVAlign::Center,
                            blocks: vec![Block::Paragraph(Paragraph {
                                items: vec![ParaItem::Run(Run {
                                    rpr: RunProps::default(),
                                    content: RunContent::Text("Row1".to_string()),
                                })],
                                ..Paragraph::default()
                            })],
                            ..TableCell::default()
                        },
                        TableCell {
                            grid_span: 1,
                            vmerge: VMerge::Restart,
                            valign: CellVAlign::Center,
                            blocks: tall_cell_paras,
                            ..TableCell::default()
                        },
                    ],
                    ..TableRow::default()
                },
                TableRow {
                    height_twips: Some(400),
                    height_rule: LineSpacingRule::AtLeast,
                    cells: vec![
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
                        TableCell {
                            grid_span: 1,
                            vmerge: VMerge::Continue,
                            blocks: vec![Block::Paragraph(Paragraph::default())],
                            ..TableCell::default()
                        },
                    ],
                    ..TableRow::default()
                },
                TableRow {
                    height_twips: Some(400),
                    height_rule: LineSpacingRule::AtLeast,
                    cells: vec![
                        TableCell {
                            grid_span: 1,
                            blocks: vec![Block::Paragraph(Paragraph {
                                items: vec![ParaItem::Run(Run {
                                    rpr: RunProps::default(),
                                    content: RunContent::Text("Row3".to_string()),
                                })],
                                ..Paragraph::default()
                            })],
                            ..TableCell::default()
                        },
                        TableCell {
                            grid_span: 1,
                            vmerge: VMerge::Continue,
                            blocks: vec![Block::Paragraph(Paragraph::default())],
                            ..TableCell::default()
                        },
                    ],
                    ..TableRow::default()
                },
            ],
            ..Table::default()
        };
        let laid_vm = layout_table(&doc, &vmerge_tbl, &sec, 72.0, 400.0, &mut fonts);
        // All 3 spanned rows should grow evenly (not dumping all 6 lines' height onto Row 0!)
        assert!(
            (laid_vm.rows[0].height_pt - laid_vm.rows[1].height_pt).abs() < 1.0,
            "vMerge height should be distributed across spanned rows: r0={} r1={}",
            laid_vm.rows[0].height_pt,
            laid_vm.rows[1].height_pt
        );
    }

    #[test]
    fn preserves_omml_inline_rules_and_autofit_prevents_midword_breaks() {
        let mut fonts = FontManager::new_empty();
        let doc = Document::default();
        let sec = SectionProps::default();

        // 1. OMML fraction inside table cell must populate row.inline_rules
        let eq_tbl = Table {
            grid_cols_twips: vec![4000, 1000],
            rows: vec![TableRow {
                cells: vec![
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(Paragraph {
                            items: vec![ParaItem::Math(OmmlNode::Frac {
                                num: Box::new(OmmlNode::Run("a".to_string())),
                                den: Box::new(OmmlNode::Run("b".to_string())),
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
                                content: RunContent::Text("(2.1)".to_string()),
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
        let laid_eq = layout_table(&doc, &eq_tbl, &sec, 72.0, 400.0, &mut fonts);
        assert!(
            !laid_eq.rows[0].inline_rules.is_empty(),
            "OMML fraction bar inside table cell must be preserved in inline_rules"
        );

        // 2. Non-fixed table with tight column for "Medium" / "High" borrows slack so words don't wrap mid-word
        let hdr_tbl = Table {
            fixed_layout: false,
            cell_mar_left: 108,
            cell_mar_right: 108,
            grid_cols_twips: vec![1200, 700, 560], // col 0 empty slack, col 1="Medium", col 2="High"
            rows: vec![TableRow {
                cells: vec![
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(Paragraph::default())],
                        ..TableCell::default()
                    },
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(Paragraph {
                            items: vec![ParaItem::Run(Run {
                                rpr: RunProps::default(),
                                content: RunContent::Text("Medium".to_string()),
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
                                content: RunContent::Text("High".to_string()),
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
        let laid_hdr = layout_table(&doc, &hdr_tbl, &sec, 72.0, 300.0, &mut fonts);
        let texts: Vec<&str> = laid_hdr.rows[0]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        assert!(
            texts.contains(&"Medium") && texts.contains(&"High"),
            "AutoFit should keep Medium and High unbroken on 1 line, got: {texts:?}"
        );
    }
}
