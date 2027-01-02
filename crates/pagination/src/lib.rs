//! Rollback-capable pagination state machine with two-pass OOXML field evaluation,
//! widow/orphan, keepLines, keepNext, columns, dynamic headers/footers, footnotes, endnotes,
//! tracked revisions, margin comment callouts, complex cross-page tables, VML/DrawingML shapes,
//! cross-page textboxes, `wrapTight` polygons, and unified full-color/real-image `ScenePage` compilation.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

mod fields;
mod scene_emit;

use fields::{
    FieldEvalContext, blocks_have_fields, collect_initial_context, doc_has_fields,
    extract_heading_level, extract_paragraph_plain_text, format_page_number, paragraph_style_keys,
    resolve_blocks_fields,
};
use oxpage_docx::resolve_paragraph_props;
use oxpage_drawing::{ExclusionZone, place_floating_drawing_with_polygon, place_floating_shape};
use oxpage_font::FontManager;
use oxpage_layout::{
    LaidOutParagraph, LayoutOptions, ParagraphLine, format_multilevel_list_label,
    layout_paragraph_with_options,
};
use oxpage_model::*;
use oxpage_table::{LaidOutTableRow, layout_table_with_options};
use scene_emit::{
    border_edge_total_width, emit_comment_cards_scene, emit_page_borders_scene,
    emit_paragraph_box_scene, emit_ruby_annotations_scene, emit_shape_frame_scene,
    emit_styled_line_scene, emit_table_border_scene, emit_vertical_lines_scene,
    emit_watermark_text_scene,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Pagination options controlling visibility of tracked revisions and comment callouts.
#[derive(Debug, Clone, Copy, Default)]
pub struct DocxPaginationOptions {
    pub show_revisions: bool,
    pub show_comments: bool,
}

struct HeaderFooterResult {
    lines: Vec<LayoutLine>,
    bg_cmds: Vec<SceneCmd>,
    fg_cmds: Vec<SceneCmd>,
    extent_pt: f64, // hdr_bottom_pt for header, total_h for footer
}

struct PageBuilder {
    width_pt: f64,
    height_pt: f64,
    margin_left_pt: f64,
    margin_right_pt: f64,
    eff_top_pt: f64,
    eff_bottom_pt: f64,
    col_idx: usize,
    cols_num: usize,
    col_width_pt: f64,
    col_space_pt: f64,
    cursor_y: f64,
    lines: Vec<LayoutLine>,
    graphic_lines: Vec<LayoutGraphicLine>,
    images: Vec<LayoutImage>,
    floats: Vec<ExclusionZone>,
    footnote_ids: Vec<i32>,
    footnote_height_pt: f64,
    prev_para_style: Option<String>,
    prev_para_after_pt: f64,
    col_has_content: bool,
    // Scene accumulation (only populated when build_scene == true)
    build_scene: bool,
    scene_behind: Vec<SceneCmd>,
    scene_bg: Vec<SceneCmd>,
    scene_mid: Vec<SceneCmd>,
    scene_fg: Vec<SceneCmd>,
    comment_anchors: Vec<(i32, f64, f64)>,
}

impl PageBuilder {
    fn new(
        sec: &SectionProps,
        hdr: &HeaderFooterResult,
        ftr: &HeaderFooterResult,
        build_scene: bool,
    ) -> Self {
        let pw = twips_to_pt(sec.width_twips);
        let ph = twips_to_pt(sec.height_twips);
        let ml = twips_to_pt(sec.margin_left);
        let mr = twips_to_pt(sec.margin_right);
        let mt = twips_to_pt(sec.margin_top);
        let mb = twips_to_pt(sec.margin_bottom);
        let cols_num = sec.cols_num.max(1);
        let col_space = twips_to_pt(sec.cols_space_twips);
        let content_w = (pw - ml - mr).max(1.0);
        let col_w =
            (content_w - (cols_num.saturating_sub(1) as f64) * col_space) / (cols_num as f64);

        // tall header dynamically pushes effective body top
        let eff_top = mt.max(hdr.extent_pt);
        let footer_margin_bot = twips_to_pt(sec.footer_twips);
        let eff_bottom = ph
            - mb.max(if ftr.lines.is_empty() {
                0.0
            } else {
                footer_margin_bot + ftr.extent_pt
            });

        let mut lines = Vec::new();
        lines.extend_from_slice(&hdr.lines);
        lines.extend_from_slice(&ftr.lines);

        let mut scene_bg = Vec::new();
        let mut scene_fg = Vec::new();
        if build_scene {
            scene_bg.extend_from_slice(&hdr.bg_cmds);
            scene_bg.extend_from_slice(&ftr.bg_cmds);
            scene_fg.extend_from_slice(&hdr.fg_cmds);
            scene_fg.extend_from_slice(&ftr.fg_cmds);
        }

        Self {
            width_pt: pw,
            height_pt: ph,
            margin_left_pt: ml,
            margin_right_pt: mr,
            eff_top_pt: eff_top,
            eff_bottom_pt: eff_bottom,
            col_idx: 0,
            cols_num,
            col_width_pt: col_w,
            col_space_pt: col_space,
            cursor_y: eff_top,
            lines,
            graphic_lines: Vec::new(),
            images: Vec::new(),
            floats: Vec::new(),
            footnote_ids: Vec::new(),
            footnote_height_pt: 0.0,
            prev_para_style: None,
            prev_para_after_pt: 0.0,
            col_has_content: false,
            build_scene,
            scene_behind: Vec::new(),
            scene_bg,
            scene_mid: Vec::new(),
            scene_fg,
            comment_anchors: Vec::new(),
        }
    }

    fn col_left_pt(&self) -> f64 {
        self.margin_left_pt + (self.col_idx as f64) * (self.col_width_pt + self.col_space_pt)
    }

    fn avail_bottom_pt(&self) -> f64 {
        self.eff_bottom_pt - self.footnote_height_pt
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_image_scene(
        &mut self,
        doc: &Document,
        im: &LayoutImage,
        crop: [f64; 4],
        rot_deg: f64,
        flip_h: bool,
        flip_v: bool,
        fonts: &mut FontManager,
    ) {
        if !self.build_scene {
            return;
        }
        let Some(ref rid) = im.rid else {
            return;
        };

        // 1. Embedded DrawingML Chart (`c:chartSpace`) or Office 2016+ ChartEx (`cx:chartSpace`)
        if let Some(chart_bytes) = doc.chart_xmls.get(rid)
            && let Ok(chart_model) = oxpage_chart::parse_chart_xml(chart_bytes)
        {
            let bounds = [
                im.bbox_pt[0],
                im.bbox_pt[1],
                (im.bbox_pt[2] - im.bbox_pt[0]).max(12.0),
                (im.bbox_pt[3] - im.bbox_pt[1]).max(12.0),
            ];
            let opts = oxpage_chart::ChartRenderOptions {
                draw_outer_border: false,
                ..oxpage_chart::ChartRenderOptions::default()
            };
            let chart_cmds = oxpage_chart::render_chart_to_scene_with_options(
                &chart_model,
                bounds,
                &opts,
                fonts,
            );
            if im.behind_doc {
                self.scene_behind.extend(chart_cmds);
            } else {
                self.scene_fg.extend(chart_cmds);
            }
            return;
        }

        // 2. Embedded SmartArt (`word/diagrams/drawing*.xml` cached shapes or `data*.xml` fallback)
        if let Some(sa_shapes) = doc.smartart_drawings.get(rid)
            && !sa_shapes.is_empty()
        {
            let sa_cmds = render_docx_smartart_to_scene(sa_shapes, im.bbox_pt, fonts);
            if im.behind_doc {
                self.scene_behind.extend(sa_cmds);
            } else {
                self.scene_fg.extend(sa_cmds);
            }
            return;
        }

        let cx = 0.5 * (im.bbox_pt[0] + im.bbox_pt[2]);
        let cy = 0.5 * (im.bbox_pt[1] + im.bbox_pt[3]);
        let transform = if rot_deg.abs() > 1e-4 || flip_h || flip_v {
            Affine2D::around_center(cx, cy, rot_deg, flip_h, flip_v)
        } else {
            Affine2D::identity()
        };
        let cmd = SceneCmd::DrawImage {
            bbox_pt: im.bbox_pt,
            transform,
            crop,
            alpha: 1.0,
            grayscale: false,
            clip_ops: None,
            media_key: rid.clone(),
        };
        if im.behind_doc {
            self.scene_behind.push(cmd);
        } else {
            self.scene_fg.push(cmd);
        }
    }

    fn push_paragraph_line(
        &mut self,
        doc: &Document,
        pl: &ParagraphLine,
        x_shift: f64,
        y_top: f64,
        emit_line_para_shading: bool,
        fonts: &mut FontManager,
    ) -> LayoutLine {
        let y_base = y_top + pl.baseline_from_top_pt;
        let mut chars = pl.chars.clone();
        for c in &mut chars {
            c.x_pt += x_shift;
            c.y_baseline_pt += y_base;
        }
        for g in &pl.graphic_lines {
            let gx0 = g.x0 + x_shift;
            let gy0 = g.y0 + y_base;
            let gx1 = g.x1 + x_shift;
            let gy1 = g.y1 + y_base;
            self.graphic_lines.push(LayoutGraphicLine {
                x0: gx0,
                y0: gy0,
                x1: gx1,
                y1: gy1,
                linewidth: g.linewidth,
            });
            if self.build_scene {
                self.scene_mid.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(gx0, gy0), PathOp::LineTo(gx1, gy1)],
                    stroke: StrokeStyle {
                        color: Rgba::BLACK,
                        width_pt: g.linewidth.max(0.4),
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("math-or-rule".to_string()),
                });
            }
        }
        for im in &pl.inline_images {
            let mut copy = im.clone();
            copy.bbox_pt = [
                im.bbox_pt[0] + x_shift,
                im.bbox_pt[1] + y_base,
                im.bbox_pt[2] + x_shift,
                im.bbox_pt[3] + y_base,
            ];
            self.emit_image_scene(
                doc,
                &copy,
                copy.crop,
                copy.rot_deg,
                copy.flip_h,
                copy.flip_v,
                fonts,
            );
            self.images.push(copy);
        }
        for &(cid, ax) in &pl.comment_anchors {
            self.comment_anchors.push((cid, ax + x_shift, y_base));
        }

        let ll = LayoutLine {
            line_index: 0,
            text: pl.text.clone(),
            x_start_pt: pl.x_start_pt + x_shift,
            x_end_pt: pl.x_end_pt + x_shift,
            y_baseline_pt: y_base,
            y_top_pt: y_top,
            box_height_pt: pl.box_height_pt,
            chars,
        };

        if self.build_scene {
            let col_l = self.col_left_pt();
            let col_w = self.col_width_pt;
            emit_styled_line_scene(
                &ll,
                &pl.char_styles,
                if emit_line_para_shading {
                    pl.para_shading
                } else {
                    None
                },
                col_l,
                col_w,
                fonts,
                &mut self.scene_bg,
                &mut self.scene_fg,
            );

            // Emit exact per-glyph-span hyperlink annotations directly on this line's page
            let n = ll.chars.len().min(pl.char_styles.len());
            let mut idx = 0usize;
            while idx < n {
                let Some(ref hrid) = pl.char_styles[idx].hyperlink_rid else {
                    idx += 1;
                    continue;
                };
                let mut end = idx + 1;
                while end < n && pl.char_styles[end].hyperlink_rid.as_deref() == Some(hrid.as_str())
                {
                    end += 1;
                }
                let resolved_uri = if hrid.starts_with('#') {
                    Some(hrid.clone())
                } else {
                    doc.hyperlinks.get(hrid).cloned()
                };
                if let Some(uri) = resolved_uri {
                    let x0 = ll.chars[idx].x_pt;
                    let last_c = &ll.chars[end - 1];
                    let x1 = (last_c.x_pt + last_c.adv_pt.max(2.0)).max(x0 + 4.0);
                    self.scene_fg.push(SceneCmd::LinkAnnotation {
                        bbox_pt: [x0, ll.y_top_pt, x1, ll.y_top_pt + ll.box_height_pt.max(8.0)],
                        uri,
                    });
                }
                idx = end;
            }
        }

        if !ll.chars.is_empty() {
            self.lines.push(ll.clone());
        }
        self.col_has_content = true;
        ll
    }

    fn finalize(
        mut self,
        page_index: usize,
        doc: &Document,
        doc_media: &Arc<HashMap<String, Vec<u8>>>,
        sec: &SectionProps,
        opts: DocxPaginationOptions,
        fonts: &mut FontManager,
    ) -> (LayoutPage, Option<ScenePage>) {
        let layout_opts = LayoutOptions {
            show_revisions: opts.show_revisions,
            show_comments: opts.show_comments,
        };

        // Lay out page footnotes at bottom of body area if any
        if !self.footnote_ids.is_empty() {
            // `footnote_height_pt` reserves 20.0 pt above the footnote lines for the separator
            // rule and top breathing gap, placing footnotes flush with
            // `eff_bottom_pt`.
            let mut fy = self.eff_bottom_pt - self.footnote_height_pt + 20.0;
            // Separator rule
            let sep_x0 = self.margin_left_pt;
            let sep_y = fy - 6.0;
            let sep_x1 = self.margin_left_pt + 144.0;
            self.graphic_lines.push(LayoutGraphicLine {
                x0: sep_x0,
                y0: sep_y,
                x1: sep_x1,
                y1: sep_y,
                linewidth: 0.5,
            });
            if self.build_scene {
                self.scene_mid.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(sep_x0, sep_y), PathOp::LineTo(sep_x1, sep_y)],
                    stroke: StrokeStyle {
                        color: Rgba::BLACK,
                        width_pt: 0.5,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("footnote-sep".to_string()),
                });
            }
            let fn_ids = self.footnote_ids.clone();
            for fid in fn_ids {
                if let Some(paras) = doc.footnotes.get(&fid) {
                    for (pi, fp) in paras.iter().enumerate() {
                        let lbl = if pi == 0 { Some(fid.to_string()) } else { None };
                        let mut p_copy = fp.clone();
                        if let Some(l) = lbl {
                            p_copy.items.insert(
                                0,
                                ParaItem::Run(Run {
                                    rpr: RunProps {
                                        style_id: Some("__footnote_ref_num__".to_string()),
                                        ..RunProps::default()
                                    },
                                    content: RunContent::Text(l),
                                }),
                            );
                        }
                        let lp = layout_paragraph_with_options(
                            doc,
                            &p_copy,
                            sec,
                            self.margin_left_pt,
                            self.col_width_pt,
                            None,
                            &[],
                            fy,
                            fonts,
                            layout_opts,
                        );
                        for pl in &lp.lines {
                            let _ = self.push_paragraph_line(doc, pl, 0.0, fy, true, fonts);
                            fy += pl.box_height_pt;
                        }
                    }
                }
            }
        }

        // Emit section page borders (<w:pgBorders>) on every page of this section.
        if let Some(ref pb) = sec.page_borders
            && pb.has_any()
        {
            emit_page_borders_scene(
                pb,
                self.width_pt,
                self.height_pt,
                self.margin_left_pt,
                self.margin_right_pt,
                twips_to_pt(sec.margin_top),
                twips_to_pt(sec.margin_bottom),
                self.build_scene,
                &mut self.scene_mid,
                &mut self.graphic_lines,
            );
        }

        // Sort lines top-to-bottom, left-to-right and assign line_index
        self.lines.sort_by(|a, b| {
            a.y_baseline_pt
                .partial_cmp(&b.y_baseline_pt)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    a.x_start_pt
                        .partial_cmp(&b.x_start_pt)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        let mut char_count = 0usize;
        for (i, l) in self.lines.iter_mut().enumerate() {
            l.line_index = i;
            char_count += l.chars.len();
        }

        let scene_page = if self.build_scene {
            let mut cmds = Vec::with_capacity(
                1 + self.scene_behind.len()
                    + self.scene_bg.len()
                    + self.scene_mid.len()
                    + self.scene_fg.len(),
            );
            cmds.push(SceneCmd::FillPath {
                ops: rect_path_ops(0.0, 0.0, self.width_pt, self.height_pt),
                fill: FillStyle::Solid(Rgba::WHITE),
                bbox_pt: [0.0, 0.0, self.width_pt, self.height_pt],
                tag: Some("page-bg".to_string()),
            });
            cmds.extend(self.scene_behind);
            cmds.extend(self.scene_bg);
            cmds.extend(self.scene_mid);
            cmds.extend(self.scene_fg);

            if opts.show_comments && !self.comment_anchors.is_empty() {
                emit_comment_cards_scene(
                    &self.comment_anchors,
                    self.width_pt,
                    self.height_pt,
                    self.margin_right_pt,
                    doc,
                    sec,
                    fonts,
                    &mut cmds,
                );
            }

            Some(ScenePage {
                page_index,
                name: format!("Page {}", page_index + 1),
                width_pt: self.width_pt,
                height_pt: self.height_pt,
                cmds,
            })
        } else {
            None
        };

        let layout_page = LayoutPage {
            page_index,
            width_pt: self.width_pt,
            height_pt: self.height_pt,
            line_count: self.lines.len(),
            char_count,
            lines: self.lines,
            graphic_lines: self.graphic_lines,
            images: self.images,
            scene: scene_page.clone(),
            media: Arc::clone(doc_media),
        };

        (layout_page, scene_page)
    }
}

/// Paginate a DOCX `Document` into `LayoutDocument` using default clean final view.
pub fn paginate_document(doc: &Document, fonts: &mut FontManager) -> LayoutDocument {
    paginate_document_with_options(doc, fonts, DocxPaginationOptions::default())
}

/// Paginate a DOCX `Document` into `LayoutDocument` with explicit revision/comment options.
pub fn paginate_document_with_options(
    doc: &Document,
    fonts: &mut FontManager,
    options: DocxPaginationOptions,
) -> LayoutDocument {
    paginate_core(doc, fonts, options, true).0
}

/// Paginate a DOCX `Document` directly into a unified full-color & real-image `SceneDocument`.
pub fn paginate_document_to_scene(doc: &Document, fonts: &mut FontManager) -> SceneDocument {
    paginate_document_to_scene_with_options(doc, fonts, DocxPaginationOptions::default())
}

/// Paginate a DOCX `Document` into a full-color `SceneDocument` with explicit revision/comment options.
pub fn paginate_document_to_scene_with_options(
    doc: &Document,
    fonts: &mut FontManager,
    options: DocxPaginationOptions,
) -> SceneDocument {
    let (_, scene) = paginate_core(doc, fonts, options, true);
    scene.unwrap_or_default()
}

/// Incrementally paginate a DOCX `Document`, invoking `on_page` as soon as each page finishes.
///
/// Returning [`std::ops::ControlFlow::Break`] from `on_page` immediately halts layout of remaining
/// paragraphs, tables, and sections, enabling sub-50 ms first-page preview on large documents.
/// Returns the number of pages emitted.
pub fn paginate_document_streaming<F>(
    doc: &Document,
    fonts: &mut FontManager,
    options: DocxPaginationOptions,
    mut on_page: F,
) -> usize
where
    F: FnMut(&LayoutPage) -> std::ops::ControlFlow<()>,
{
    let mut emitted = 0usize;
    let mut wrapper = |page: &LayoutPage| -> std::ops::ControlFlow<()> {
        emitted += 1;
        on_page(page)
    };
    let mut tracker = if doc_has_fields(doc) {
        Some(PassTracker {
            record_pass1: false,
            heading_cursor: 0,
            page_field_cursor: 0,
            ctx: collect_initial_context(doc),
        })
    } else {
        None
    };
    let _ = run_single_pass_streaming(
        doc,
        fonts,
        options,
        true,
        tracker.as_mut(),
        Some(&mut wrapper),
    );
    emitted
}

/// Paginate at most the first `max_pages` pages of a DOCX `Document`, stopping immediately once
/// `max_pages` pages have been laid out.
pub fn paginate_document_first_n(
    doc: &Document,
    fonts: &mut FontManager,
    max_pages: usize,
) -> LayoutDocument {
    if max_pages == 0 {
        return LayoutDocument {
            page_count: 0,
            pages: Vec::new(),
        };
    }
    let mut pages = Vec::with_capacity(max_pages);
    paginate_document_streaming(doc, fonts, DocxPaginationOptions::default(), |page| {
        pages.push(page.clone());
        if pages.len() >= max_pages {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    });
    LayoutDocument {
        page_count: pages.len(),
        pages,
    }
}

struct PassTracker {
    record_pass1: bool,
    heading_cursor: usize,
    page_field_cursor: usize,
    ctx: FieldEvalContext,
}

fn paginate_core(
    doc: &Document,
    fonts: &mut FontManager,
    options: DocxPaginationOptions,
    build_scene: bool,
) -> (LayoutDocument, Option<SceneDocument>) {
    if !doc_has_fields(doc) {
        return run_single_pass(doc, fonts, options, build_scene, None);
    }

    // Two-pass pagination for accurate NUMPAGES, TOC, REF, PAGEREF, STYLEREF, PAGE
    let init_ctx = collect_initial_context(doc);
    let mut tracker = PassTracker {
        record_pass1: true,
        heading_cursor: 0,
        page_field_cursor: 0,
        ctx: init_ctx,
    };
    let (pass1_doc, _) = run_single_pass(doc, fonts, options, false, Some(&mut tracker));

    tracker.record_pass1 = false;
    tracker.ctx.num_pages = pass1_doc.page_count.max(1);
    tracker.ctx.seq_counters.clear();
    tracker.ctx.heading_epochs = [0; 9];
    tracker.ctx.seq_reset_epochs.clear();
    tracker.ctx.body_page_field_cursor = 0;

    run_single_pass(doc, fonts, options, build_scene, Some(&mut tracker))
}

type PageCallback<'b> = &'b mut dyn FnMut(&LayoutPage) -> std::ops::ControlFlow<()>;

struct PaginationEnv<'a, 'b> {
    doc: &'a Document,
    doc_media: Arc<HashMap<String, Vec<u8>>>,
    sec: &'a SectionProps,
    options: DocxPaginationOptions,
    build_scene: bool,
    finished_pages: Vec<LayoutPage>,
    finished_scenes: Vec<ScenePage>,
    section_start_page_idx: usize,
    section_first_display_page_num: i32,
    endnote_ids: Vec<i32>,
    hdr_dynamic: bool,
    ftr_dynamic: bool,
    first_hdr_dynamic: bool,
    first_ftr_dynamic: bool,
    even_hdr_dynamic: bool,
    even_ftr_dynamic: bool,
    static_hdr: HeaderFooterResult,
    static_ftr: HeaderFooterResult,
    static_first_hdr: HeaderFooterResult,
    static_first_ftr: HeaderFooterResult,
    static_even_hdr: HeaderFooterResult,
    static_even_ftr: HeaderFooterResult,
    on_page: Option<PageCallback<'b>>,
    stopped: bool,
}

impl<'a, 'b> PaginationEnv<'a, 'b> {
    fn layout_opts(&self) -> LayoutOptions {
        LayoutOptions {
            show_revisions: self.options.show_revisions,
            show_comments: self.options.show_comments,
        }
    }

    fn current_page_num_1based(&self) -> usize {
        self.finished_pages.len() + 1
    }

    fn current_display_page_num(&self) -> i32 {
        self.section_first_display_page_num
            + (self
                .finished_pages
                .len()
                .saturating_sub(self.section_start_page_idx) as i32)
    }

    fn new_page(&self, tracker: Option<&mut PassTracker>, fonts: &mut FontManager) -> PageBuilder {
        let p_num = self.current_page_num_1based();
        let disp_num = self.current_display_page_num();
        let is_first_in_sec = self.finished_pages.len() == self.section_start_page_idx;
        let use_first = self.sec.title_pg && is_first_in_sec;
        let use_even = !use_first && self.doc.settings.even_and_odd_headers && disp_num % 2 == 0;
        let (h_dyn, f_dyn, h_rid, f_rid, s_hdr, s_ftr) = if use_first {
            (
                self.first_hdr_dynamic,
                self.first_ftr_dynamic,
                self.sec.header_first_rid.as_deref(),
                self.sec.footer_first_rid.as_deref(),
                &self.static_first_hdr,
                &self.static_first_ftr,
            )
        } else if use_even {
            (
                self.even_hdr_dynamic,
                self.even_ftr_dynamic,
                self.sec.header_even_rid.as_deref(),
                self.sec.footer_even_rid.as_deref(),
                &self.static_even_hdr,
                &self.static_even_ftr,
            )
        } else {
            (
                self.hdr_dynamic,
                self.ftr_dynamic,
                self.sec.header_rid.as_deref(),
                self.sec.footer_rid.as_deref(),
                &self.static_hdr,
                &self.static_ftr,
            )
        };
        if let Some(tr) = tracker {
            let p_idx = p_num.saturating_sub(1);
            if tr.ctx.page_display_labels.len() <= p_idx {
                tr.ctx.page_display_labels.resize(p_idx + 1, String::new());
            }
            tr.ctx.page_display_labels[p_idx] =
                format_page_number(disp_num, self.sec.pg_num_fmt.as_deref());
            if h_dyn || f_dyn {
                tr.ctx.page_num = p_num;
                tr.ctx.display_page_num = disp_num;
                tr.ctx.page_num_fmt = self.sec.pg_num_fmt.clone();
                let hdr = if h_dyn {
                    layout_header_for_rid(
                        self.doc,
                        self.sec,
                        h_rid,
                        self.layout_opts(),
                        self.build_scene,
                        Some(&mut tr.ctx),
                        fonts,
                    )
                } else {
                    clone_hf(s_hdr)
                };
                let ftr = if f_dyn {
                    layout_footer_for_rid(
                        self.doc,
                        self.sec,
                        f_rid,
                        self.layout_opts(),
                        self.build_scene,
                        Some(&mut tr.ctx),
                        fonts,
                    )
                } else {
                    clone_hf(s_ftr)
                };
                return PageBuilder::new(self.sec, &hdr, &ftr, self.build_scene);
            }
        }
        PageBuilder::new(self.sec, s_hdr, s_ftr, self.build_scene)
    }

    fn finish_page(
        &mut self,
        page: &mut PageBuilder,
        tracker: Option<&mut PassTracker>,
        fonts: &mut FontManager,
    ) {
        if self.stopped {
            return;
        }
        let p_idx = self.finished_pages.len();
        let placeholder = PageBuilder::new(
            self.sec,
            &self.static_hdr,
            &self.static_ftr,
            self.build_scene,
        );
        let old = std::mem::replace(page, placeholder);
        let (lp, sp) = old.finalize(
            p_idx,
            self.doc,
            &self.doc_media,
            self.sec,
            self.options,
            fonts,
        );
        let should_stop = self
            .on_page
            .as_deref_mut()
            .is_some_and(|cb| cb(&lp).is_break());
        self.finished_pages.push(lp);
        if let Some(s) = sp {
            self.finished_scenes.push(s);
        }
        if should_stop {
            self.stopped = true;
        } else {
            *page = self.new_page(tracker, fonts);
        }
    }

    fn advance_column_or_page(
        &mut self,
        page: &mut PageBuilder,
        tracker: Option<&mut PassTracker>,
        fonts: &mut FontManager,
    ) {
        if self.stopped {
            return;
        }
        if page.col_idx + 1 < page.cols_num {
            page.col_idx += 1;
            page.cursor_y = page.eff_top_pt;
            page.col_has_content = false;
            page.prev_para_style = None;
            page.prev_para_after_pt = 0.0;
        } else {
            self.finish_page(page, tracker, fonts);
        }
    }

    fn record_endnote_refs(&mut self, refs: &[i32]) {
        for &eid in refs {
            if !self.endnote_ids.contains(&eid) {
                self.endnote_ids.push(eid);
            }
        }
    }
}

fn clone_hf(src: &HeaderFooterResult) -> HeaderFooterResult {
    HeaderFooterResult {
        lines: src.lines.clone(),
        bg_cmds: src.bg_cmds.clone(),
        fg_cmds: src.fg_cmds.clone(),
        extent_pt: src.extent_pt,
    }
}

fn can_continue_on_same_page(prev: &SectionProps, next: &SectionProps) -> bool {
    next.sect_type == SectionBreakType::Continuous
        && prev.width_twips == next.width_twips
        && prev.height_twips == next.height_twips
        && prev.margin_left == next.margin_left
        && prev.margin_right == next.margin_right
        && prev.margin_top == next.margin_top
        && prev.margin_bottom == next.margin_bottom
        && prev.cols_num.max(1) == 1
        && next.cols_num.max(1) == 1
}

fn run_single_pass(
    doc: &Document,
    fonts: &mut FontManager,
    options: DocxPaginationOptions,
    build_scene: bool,
    tracker: Option<&mut PassTracker>,
) -> (LayoutDocument, Option<SceneDocument>) {
    run_single_pass_streaming(doc, fonts, options, build_scene, tracker, None)
}

fn run_single_pass_streaming(
    doc: &Document,
    fonts: &mut FontManager,
    options: DocxPaginationOptions,
    build_scene: bool,
    mut tracker: Option<&mut PassTracker>,
    mut on_page: Option<PageCallback<'_>>,
) -> (LayoutDocument, Option<SceneDocument>) {
    let mut all_pages: Vec<LayoutPage> = Vec::new();
    let mut all_scenes: Vec<ScenePage> = Vec::new();
    let mut all_endnotes: Vec<i32> = Vec::new();
    let mut list_counters: HashMap<(i32, i32), i32> = HashMap::new();
    let layout_opts = LayoutOptions {
        show_revisions: options.show_revisions,
        show_comments: options.show_comments,
    };

    let section_count = doc.sections.len();
    let shared_media = Arc::new(if build_scene {
        doc.media.clone()
    } else {
        HashMap::new()
    });
    let mut next_display_page_num: i32 = 1;
    let mut carried_page: Option<PageBuilder> = None;

    for (sec_idx, sec) in doc.sections.iter().enumerate() {
        let hdr_dynamic = sec
            .props
            .header_rid
            .as_deref()
            .and_then(|rid| doc.headers.get(rid))
            .is_some_and(|b| blocks_have_fields(b));
        let ftr_dynamic = sec
            .props
            .footer_rid
            .as_deref()
            .and_then(|rid| doc.footers.get(rid))
            .is_some_and(|b| blocks_have_fields(b));
        let first_hdr_dynamic = sec.props.title_pg
            && sec
                .props
                .header_first_rid
                .as_deref()
                .and_then(|rid| doc.headers.get(rid))
                .is_some_and(|b| blocks_have_fields(b));
        let first_ftr_dynamic = sec.props.title_pg
            && sec
                .props
                .footer_first_rid
                .as_deref()
                .and_then(|rid| doc.footers.get(rid))
                .is_some_and(|b| blocks_have_fields(b));
        let even_hdr_dynamic = doc.settings.even_and_odd_headers
            && sec
                .props
                .header_even_rid
                .as_deref()
                .and_then(|rid| doc.headers.get(rid))
                .is_some_and(|b| blocks_have_fields(b));
        let even_ftr_dynamic = doc.settings.even_and_odd_headers
            && sec
                .props
                .footer_even_rid
                .as_deref()
                .and_then(|rid| doc.footers.get(rid))
                .is_some_and(|b| blocks_have_fields(b));

        let empty_hf = || HeaderFooterResult {
            lines: Vec::new(),
            bg_cmds: Vec::new(),
            fg_cmds: Vec::new(),
            extent_pt: 0.0,
        };
        let static_hdr = if hdr_dynamic {
            empty_hf()
        } else {
            layout_header_for_rid(
                doc,
                &sec.props,
                sec.props.header_rid.as_deref(),
                layout_opts,
                build_scene,
                None,
                fonts,
            )
        };
        let static_ftr = if ftr_dynamic {
            empty_hf()
        } else {
            layout_footer_for_rid(
                doc,
                &sec.props,
                sec.props.footer_rid.as_deref(),
                layout_opts,
                build_scene,
                None,
                fonts,
            )
        };
        let static_first_hdr = if !sec.props.title_pg || first_hdr_dynamic {
            empty_hf()
        } else {
            layout_header_for_rid(
                doc,
                &sec.props,
                sec.props.header_first_rid.as_deref(),
                layout_opts,
                build_scene,
                None,
                fonts,
            )
        };
        let static_first_ftr = if !sec.props.title_pg || first_ftr_dynamic {
            empty_hf()
        } else {
            layout_footer_for_rid(
                doc,
                &sec.props,
                sec.props.footer_first_rid.as_deref(),
                layout_opts,
                build_scene,
                None,
                fonts,
            )
        };
        let static_even_hdr = if !doc.settings.even_and_odd_headers || even_hdr_dynamic {
            empty_hf()
        } else {
            layout_header_for_rid(
                doc,
                &sec.props,
                sec.props.header_even_rid.as_deref(),
                layout_opts,
                build_scene,
                None,
                fonts,
            )
        };
        let static_even_ftr = if !doc.settings.even_and_odd_headers || even_ftr_dynamic {
            empty_hf()
        } else {
            layout_footer_for_rid(
                doc,
                &sec.props,
                sec.props.footer_even_rid.as_deref(),
                layout_opts,
                build_scene,
                None,
                fonts,
            )
        };

        let section_start_page_idx = all_pages.len();
        let section_first_display_page_num =
            sec.props.pg_num_start.unwrap_or(next_display_page_num);
        let mut env = PaginationEnv {
            doc,
            doc_media: Arc::clone(&shared_media),
            sec: &sec.props,
            options,
            build_scene,
            finished_pages: std::mem::take(&mut all_pages),
            finished_scenes: std::mem::take(&mut all_scenes),
            section_start_page_idx,
            section_first_display_page_num,
            endnote_ids: std::mem::take(&mut all_endnotes),
            hdr_dynamic,
            ftr_dynamic,
            first_hdr_dynamic,
            first_ftr_dynamic,
            even_hdr_dynamic,
            even_ftr_dynamic,
            static_hdr,
            static_ftr,
            static_first_hdr,
            static_first_ftr,
            static_even_hdr,
            static_even_ftr,
            on_page: on_page.take(),
            stopped: false,
        };

        let mut page = match carried_page.take() {
            Some(existing) => existing,
            None => env.new_page(tracker.as_deref_mut(), fonts),
        };

        // Resolve section body blocks if fields are present
        let col_w = page.col_width_pt;
        let resolved_blocks: Vec<Block>;
        let pf_counts: Vec<usize>;
        let blocks_ref: &[Block] = if let Some(tr) = tracker.as_deref_mut() {
            let (rb, pfc) =
                resolve_blocks_fields(doc, &sec.blocks, col_w, &mut tr.ctx, false, fonts);
            resolved_blocks = rb;
            pf_counts = pfc;
            &resolved_blocks
        } else {
            pf_counts = Vec::new();
            &sec.blocks
        };

        let mut idx = 0usize;
        while idx < blocks_ref.len() && !env.stopped {
            match &blocks_ref[idx] {
                Block::Paragraph(para) => {
                    let lbl = compute_list_label(doc, para, &mut list_counters);
                    let mut lp = layout_paragraph_with_options(
                        doc,
                        para,
                        &sec.props,
                        page.col_left_pt(),
                        page.col_width_pt,
                        lbl.clone(),
                        &page.floats,
                        page.cursor_y,
                        fonts,
                        layout_opts,
                    );

                    if lp.page_break_before && page.col_has_content {
                        env.finish_page(&mut page, tracker.as_deref_mut(), fonts);
                        if env.stopped {
                            break;
                        }
                        lp = layout_paragraph_with_options(
                            doc,
                            para,
                            &sec.props,
                            page.col_left_pt(),
                            page.col_width_pt,
                            lbl.clone(),
                            &page.floats,
                            page.cursor_y,
                            fonts,
                            layout_opts,
                        );
                    }

                    let gap_before = compute_para_gap(&page, &lp, env.finished_pages.is_empty());

                    // Check keepNext chain lookahead BEFORE committing anchored floats so they
                    // move with the paragraph to the continuation column/page instead of being stranded.
                    if lp.keep_next && page.col_has_content {
                        let chain_h = estimate_keep_next_chain_height(
                            doc,
                            &blocks_ref[idx..],
                            &sec.props,
                            page.col_width_pt,
                            layout_opts,
                            fonts,
                        );
                        let avail_h = page.avail_bottom_pt() - page.eff_top_pt;
                        if chain_h <= avail_h + 0.01
                            && page.cursor_y + gap_before + chain_h > page.avail_bottom_pt() + 0.01
                        {
                            env.advance_column_or_page(&mut page, tracker.as_deref_mut(), fonts);
                            if env.stopped {
                                break;
                            }
                            lp = layout_paragraph_with_options(
                                doc,
                                para,
                                &sec.props,
                                page.col_left_pt(),
                                page.col_width_pt,
                                lbl.clone(),
                                &page.floats,
                                page.cursor_y,
                                fonts,
                                layout_opts,
                            );
                        }
                    }

                    // Also honor keepLines before committing anchored floats so floats land on
                    // the same page/column as the kept-together paragraph.
                    if lp.keep_lines && page.col_has_content {
                        let kl_gap = compute_para_gap(&page, &lp, env.finished_pages.is_empty());
                        let total_para_h: f64 = lp.lines.iter().map(|l| l.box_height_pt).sum();
                        let avail_col_h = page.avail_bottom_pt() - page.eff_top_pt;
                        if total_para_h <= avail_col_h + 0.01
                            && page.cursor_y + kl_gap + total_para_h > page.avail_bottom_pt() + 0.01
                        {
                            env.advance_column_or_page(&mut page, tracker.as_deref_mut(), fonts);
                            if env.stopped {
                                break;
                            }
                            lp = layout_paragraph_with_options(
                                doc,
                                para,
                                &sec.props,
                                page.col_left_pt(),
                                page.col_width_pt,
                                lbl.clone(),
                                &page.floats,
                                page.cursor_y,
                                fonts,
                                layout_opts,
                            );
                        }
                    }

                    // Register floating drawings & shapes anchored to this paragraph on its final page
                    let mut deferred_textboxes: Vec<(DocxShape, [f64; 4])> = Vec::new();
                    if !lp.floating_drawings.is_empty() || !lp.floating_shapes.is_empty() {
                        let mut need_relayout = false;
                        let para_top = page.cursor_y;
                        for drw in &lp.floating_drawings {
                            let poly = drw
                                .rid
                                .as_deref()
                                .and_then(|rid| doc.wrap_polygons.get(rid))
                                .map(Vec::as_slice);
                            let (img, zone) = place_floating_drawing_with_polygon(
                                drw,
                                poly,
                                page.col_left_pt(),
                                page.margin_left_pt,
                                twips_to_pt(sec.props.margin_top),
                                para_top,
                            );
                            page.emit_image_scene(
                                doc,
                                &img,
                                drw.crop_rect(),
                                drw.rot_deg,
                                drw.flip_h,
                                drw.flip_v,
                                fonts,
                            );
                            page.images.push(img);
                            if let Some(z) = zone {
                                page.floats.push(z);
                                need_relayout = true;
                            }
                        }
                        for sh in &lp.floating_shapes {
                            let (mut placed, mut zone) = place_floating_shape(
                                sh,
                                page.col_left_pt(),
                                page.margin_left_pt,
                                twips_to_pt(sec.props.margin_top),
                                para_top,
                            );
                            if sh.h_align.is_some()
                                || sh.v_align.is_some()
                                || sh.h_align_center
                                || sh.v_align_center
                                || !matches!(
                                    sh.rel_h,
                                    RelFrom::Column
                                        | RelFrom::Margin
                                        | RelFrom::Page
                                        | RelFrom::Paragraph
                                )
                                || !matches!(
                                    sh.rel_v,
                                    RelFrom::Column
                                        | RelFrom::Margin
                                        | RelFrom::Page
                                        | RelFrom::Paragraph
                                )
                            {
                                let bb = resolve_hf_shape_bbox(
                                    sh,
                                    &sec.props,
                                    page.col_left_pt(),
                                    page.col_width_pt,
                                    para_top,
                                );
                                let dx = bb[0] - placed.bbox_pt[0];
                                let dy = bb[1] - placed.bbox_pt[1];
                                placed.bbox_pt = bb;
                                if let Some(ref mut z) = zone {
                                    z.left += dx;
                                    z.right += dx;
                                    z.top += dy;
                                    z.bottom += dy;
                                    if let Some(ref mut poly) = z.polygon_pt {
                                        for pt in poly {
                                            pt.0 += dx;
                                            pt.1 += dy;
                                        }
                                    }
                                }
                            }
                            if !placed.shape.textbox_blocks.is_empty() {
                                deferred_textboxes.push((placed.shape.clone(), placed.bbox_pt));
                            } else {
                                emit_non_textbox_shape(
                                    doc,
                                    &mut page,
                                    &placed.shape,
                                    placed.bbox_pt,
                                    fonts,
                                );
                            }
                            if let Some(z) = zone {
                                page.floats.push(z);
                                need_relayout = true;
                            }
                        }
                        if need_relayout {
                            lp = layout_paragraph_with_options(
                                doc,
                                para,
                                &sec.props,
                                page.col_left_pt(),
                                page.col_width_pt,
                                lbl.clone(),
                                &page.floats,
                                page.cursor_y,
                                fonts,
                                layout_opts,
                            );
                        }
                    }

                    // Place paragraph lines with keepLines & widowControl backtracking
                    let (first_placed_page, first_placed_y_pt) = place_paragraph_with_constraints(
                        &lp,
                        Some(para),
                        &mut env,
                        &mut page,
                        tracker.as_deref_mut(),
                        fonts,
                    );

                    // Emit PDF outline bookmark for headings & named anchors on the exact first page/Y
                    if page.build_scene {
                        let target_idx = first_placed_page.saturating_sub(1);
                        let push_to_first_page =
                            |cmd: SceneCmd,
                             env: &mut PaginationEnv<'_, '_>,
                             page: &mut PageBuilder| {
                                if target_idx < env.finished_pages.len() {
                                    if let Some(ref mut sp) = env.finished_pages[target_idx].scene {
                                        sp.cmds.push(cmd.clone());
                                    }
                                    if let Some(sp) = env.finished_scenes.get_mut(target_idx) {
                                        sp.cmds.push(cmd);
                                    }
                                } else {
                                    page.scene_fg.push(cmd);
                                }
                            };

                        if let Some(lvl) = extract_heading_level(doc, para) {
                            let title = extract_paragraph_plain_text(para, false);
                            let trimmed = title.trim();
                            if !trimmed.is_empty() {
                                let bm_cmd = SceneCmd::OutlineBookmark {
                                    title: trimmed.chars().take(120).collect(),
                                    level: lvl.clamp(1, 6),
                                    y_pt: first_placed_y_pt,
                                };
                                push_to_first_page(bm_cmd, &mut env, &mut page);
                            }
                        }

                        // Emit named PDF anchors for paragraph bookmarks (<w:bookmarkStart/>)
                        if !para.bookmarks.is_empty() {
                            for bm in &para.bookmarks {
                                let name = bm.trim();
                                if !name.is_empty() && !name.starts_with("_GoBack") {
                                    push_to_first_page(
                                        SceneCmd::NamedAnchor {
                                            name: name.to_string(),
                                            y_pt: first_placed_y_pt,
                                        },
                                        &mut env,
                                        &mut page,
                                    );
                                }
                            }
                        }
                    }

                    // Record Pass-1 page locations for headings, bookmarks, STYLEREF, and body PAGE fields
                    if let Some(tr) = tracker.as_deref_mut()
                        && tr.record_pass1
                    {
                        let p_num = first_placed_page;
                        let p_idx = p_num.saturating_sub(1);
                        while tr.ctx.style_texts_by_page.len() <= p_idx {
                            tr.ctx.style_texts_by_page.push(HashMap::new());
                        }
                        while tr.ctx.style_labels_by_page.len() <= p_idx {
                            tr.ctx.style_labels_by_page.push(HashMap::new());
                        }
                        let plain = extract_paragraph_plain_text(para, false);
                        let style_keys = paragraph_style_keys(doc, para);
                        if !plain.is_empty() {
                            for sk in &style_keys {
                                tr.ctx.style_texts_by_page[p_idx]
                                    .entry(sk.clone())
                                    .or_insert_with(|| plain.clone());
                            }
                        }
                        if let Some(ref list_lbl) = lbl
                            && !list_lbl.is_empty()
                        {
                            for sk in &style_keys {
                                tr.ctx.style_labels_by_page[p_idx]
                                    .entry(sk.clone())
                                    .or_insert_with(|| list_lbl.clone());
                            }
                        }
                        if extract_heading_level(doc, para).is_some()
                            && !plain.is_empty()
                            && tr.heading_cursor < tr.ctx.headings.len()
                        {
                            tr.ctx.headings[tr.heading_cursor].page_num = p_num;
                            tr.heading_cursor += 1;
                        }
                        for bm in &para.bookmarks {
                            if let Some(entry) = tr.ctx.bookmarks.get_mut(&bm.to_ascii_lowercase())
                            {
                                entry.page_num = p_num;
                            }
                        }
                        let pf_cnt = pf_counts.get(idx).copied().unwrap_or(0);
                        for _ in 0..pf_cnt {
                            tr.ctx
                                .body_page_field_pages
                                .insert(tr.page_field_cursor, p_num);
                            tr.page_field_cursor += 1;
                        }
                    }

                    // Render any floating textboxes anchored to this paragraph (splitting across pages if tall!)
                    for (tb_shape, tb_bbox) in deferred_textboxes {
                        if env.stopped {
                            break;
                        }
                        place_textbox_with_splitting(
                            &tb_shape,
                            tb_bbox,
                            &mut env,
                            &mut page,
                            tracker.as_deref_mut(),
                            fonts,
                        );
                    }

                    page.prev_para_style = lp.style_id.clone();
                    page.prev_para_after_pt = lp.space_after_pt;
                }
                Block::Table(tbl) => {
                    if page.col_has_content && page.prev_para_after_pt > 0.0 {
                        page.cursor_y += page.prev_para_after_pt;
                    }
                    let lt = layout_table_with_options(
                        doc,
                        tbl,
                        &sec.props,
                        page.col_left_pt(),
                        page.col_width_pt,
                        fonts,
                        layout_opts,
                    );
                    let headers: Vec<_> = lt
                        .rows
                        .iter()
                        .take_while(|r| r.is_header)
                        .cloned()
                        .collect();
                    let body_start = headers.len();
                    let mut r_idx = 0usize;
                    while r_idx < lt.rows.len() && !env.stopped {
                        let row = &lt.rows[r_idx];
                        env.record_endnote_refs(&row.endnote_refs);
                        let avail_fresh = page.avail_bottom_pt() - page.eff_top_pt;
                        let fits_here =
                            page.cursor_y + row.height_pt <= page.avail_bottom_pt() + 0.01;

                        if !fits_here
                            && page.col_has_content
                            && (row.cant_split || row.height_pt <= avail_fresh + 0.01)
                        {
                            env.advance_column_or_page(&mut page, tracker.as_deref_mut(), fonts);
                            if env.stopped {
                                break;
                            }
                            // Repeat tblHeader rows on continuation page
                            if r_idx >= body_start {
                                for hr in &headers {
                                    emit_table_row(doc, &mut page, hr, fonts);
                                }
                            }
                        }

                        // If !cantSplit and row is still taller than remaining space, split row gracefully
                        if !row.cant_split
                            && row.height_pt > (page.avail_bottom_pt() - page.cursor_y) + 0.01
                            && row.lines.len() >= 2
                        {
                            emit_split_table_row(
                                &mut env,
                                &mut page,
                                row,
                                &lt.col_xs,
                                if r_idx >= body_start { &headers } else { &[] },
                                tracker.as_deref_mut(),
                                fonts,
                            );
                        } else {
                            emit_table_row(doc, &mut page, row, fonts);
                        }
                        r_idx += 1;
                    }
                    page.prev_para_style = None;
                    page.prev_para_after_pt = 0.0;
                }
            }
            idx += 1;
        }

        if env.stopped {
            all_pages = env.finished_pages;
            all_scenes = env.finished_scenes;
            break;
        }

        // Render document endnotes cleanly at the end of the final section
        if sec_idx + 1 == section_count && !env.endnote_ids.is_empty() && !doc.endnotes.is_empty() {
            emit_document_endnotes(&mut env, &mut page, tracker.as_deref_mut(), fonts);
        }

        if env.stopped {
            all_pages = env.finished_pages;
            all_scenes = env.finished_scenes;
            break;
        }

        let carry_to_next = sec_idx + 1 < section_count
            && can_continue_on_same_page(&sec.props, &doc.sections[sec_idx + 1].props);
        if carry_to_next {
            next_display_page_num = env.current_display_page_num();
            carried_page = Some(page);
        } else {
            let skip_phantom_trailing_blank = !page.col_has_content
                && page.lines.is_empty()
                && page.images.is_empty()
                && page.floats.is_empty()
                && env.finished_pages.len() > env.section_start_page_idx;
            if !skip_phantom_trailing_blank {
                let p_idx = env.finished_pages.len();
                let (lp, sp) =
                    page.finalize(p_idx, doc, &env.doc_media, &sec.props, options, fonts);
                if let Some(cb) = env.on_page.as_deref_mut()
                    && cb(&lp).is_break()
                {
                    env.stopped = true;
                }
                env.finished_pages.push(lp);
                if let Some(s) = sp {
                    env.finished_scenes.push(s);
                }
            }
            next_display_page_num = env.current_display_page_num();
        }

        let was_stopped = env.stopped;
        on_page = env.on_page.take();
        all_pages = env.finished_pages;
        all_scenes = env.finished_scenes;
        all_endnotes = env.endnote_ids;
        if was_stopped {
            break;
        }
    }

    let layout_doc = LayoutDocument {
        page_count: all_pages.len(),
        pages: all_pages,
    };
    let scene_doc = if build_scene {
        Some(SceneDocument {
            format: "docx".to_string(),
            page_count: all_scenes.len(),
            pages: all_scenes,
            media: doc.media.clone(),
        })
    } else {
        None
    };

    (layout_doc, scene_doc)
}

fn emit_non_textbox_shape(
    doc: &Document,
    page: &mut PageBuilder,
    shape: &DocxShape,
    bbox_pt: [f64; 4],
    fonts: &mut FontManager,
) {
    // DrawingML Group Shape (`<wpg:wgp>`) -> recursively emit child shapes & child textboxes
    if !shape.children.is_empty() {
        let gw = (bbox_pt[2] - bbox_pt[0]).max(1.0);
        let gh = (bbox_pt[3] - bbox_pt[1]).max(1.0);
        let sx = if shape.width_pt > 0.5 {
            gw / shape.width_pt
        } else {
            1.0
        };
        let sy = if shape.height_pt > 0.5 {
            gh / shape.height_pt
        } else {
            1.0
        };
        for child in &shape.children {
            let cx0 = bbox_pt[0] + child.x_pt * sx;
            let cy0 = bbox_pt[1] + child.y_pt * sy;
            let cx1 = cx0 + child.width_pt * sx;
            let cy1 = cy0 + child.height_pt * sy;
            let cbb = [cx0, cy0, cx1, cy1];
            emit_non_textbox_shape(doc, page, child, cbb, fonts);

            if !child.textbox_blocks.is_empty() && page.build_scene {
                let mut text_lines = Vec::new();
                for blk in &child.textbox_blocks {
                    if let Block::Paragraph(p) = blk {
                        let s: String = p
                            .items
                            .iter()
                            .filter_map(|it| match it {
                                ParaItem::Run(r) => match &r.content {
                                    RunContent::Text(t) => Some(t.as_str()),
                                    _ => None,
                                },
                                ParaItem::Math(_) => None,
                            })
                            .collect();
                        let trimmed = s.trim();
                        if !trimmed.is_empty() {
                            text_lines.push(trimmed.to_string());
                        }
                    }
                }
                if !text_lines.is_empty() {
                    let cw = (cx1 - cx0).max(4.0);
                    let ch = (cy1 - cy0).max(4.0);
                    let fs = 10.0_f64.min((ch * 0.42).max(7.5));
                    let fill_rgba = child.fill_color.as_deref().and_then(Rgba::from_hex);
                    let fg = if let Some(bg) = fill_rgba {
                        let lum = 0.2126 * (bg.r as f64)
                            + 0.7152 * (bg.g as f64)
                            + 0.0722 * (bg.b as f64);
                        if lum < 145.0 {
                            Rgba::WHITE
                        } else {
                            Rgba::rgb(0x1E, 0x29, 0x3B)
                        }
                    } else {
                        Rgba::rgb(0x1E, 0x29, 0x3B)
                    };
                    let lh = fs * 1.25;
                    let start_y = cy0 + (ch - (text_lines.len() as f64) * lh) * 0.5 + fs * 0.85;
                    for (li, line) in text_lines.iter().enumerate() {
                        let lw: f64 = line
                            .chars()
                            .map(|c| {
                                let lf = fonts.resolve_for_char("Microsoft YaHei", false, false, c);
                                lf.glyph_advance_pt(c, fs).1
                            })
                            .sum();
                        let cmd = SceneCmd::DrawText(SceneText {
                            text: line.clone(),
                            font: "Microsoft YaHei".to_string(),
                            size_pt: fs,
                            color: fg,
                            bold: false,
                            italic: false,
                            x_pt: (cx0 + (cw - lw) * 0.5).max(cx0 + 2.0),
                            y_baseline_pt: start_y + (li as f64) * lh,
                            width_pt: lw,
                            transform: Affine2D::identity(),
                        });
                        if child.behind_doc {
                            page.scene_behind.push(cmd);
                        } else {
                            page.scene_fg.push(cmd);
                        }
                    }
                }
            }
        }
        return;
    }

    if let Some(ref rid) = shape.rid {
        let img = LayoutImage {
            name: rid.clone(),
            bbox_pt,
            width_pt: (bbox_pt[2] - bbox_pt[0]).max(0.0),
            height_pt: (bbox_pt[3] - bbox_pt[1]).max(0.0),
            rid: Some(rid.clone()),
            behind_doc: shape.behind_doc,
            crop: shape.crop,
            rot_deg: shape.rot_deg,
            flip_h: shape.flip_h,
            flip_v: shape.flip_v,
        };
        page.emit_image_scene(
            doc,
            &img,
            shape.crop,
            shape.rot_deg,
            shape.flip_h,
            shape.flip_v,
            fonts,
        );
        page.images.push(img);
        return;
    } else if shape.kind == ShapeKind::Line {
        let (x0, y0, x1, y1) =
            if let (Some((fx, fy)), Some((tx, ty))) = (shape.line_from, shape.line_to) {
                (
                    bbox_pt[0] + fx,
                    bbox_pt[1] + fy,
                    bbox_pt[0] + tx,
                    bbox_pt[1] + ty,
                )
            } else {
                (bbox_pt[0], bbox_pt[1], bbox_pt[2], bbox_pt[3])
            };
        page.graphic_lines.push(LayoutGraphicLine {
            x0,
            y0,
            x1,
            y1,
            linewidth: shape.stroke_width_pt.max(0.5),
        });
    } else if shape.stroke_color.is_some() {
        let [x0, y0, x1, y1] = bbox_pt;
        let lw = shape.stroke_width_pt.max(0.5);
        page.graphic_lines.push(LayoutGraphicLine {
            x0,
            y0,
            x1,
            y1: y0,
            linewidth: lw,
        });
        page.graphic_lines.push(LayoutGraphicLine {
            x0,
            y0: y1,
            x1,
            y1,
            linewidth: lw,
        });
        page.graphic_lines.push(LayoutGraphicLine {
            x0,
            y0,
            x1: x0,
            y1,
            linewidth: lw,
        });
        page.graphic_lines.push(LayoutGraphicLine {
            x0: x1,
            y0,
            x1,
            y1,
            linewidth: lw,
        });
    }

    if page.build_scene {
        let target = if shape.behind_doc {
            &mut page.scene_behind
        } else {
            &mut page.scene_mid
        };
        emit_shape_frame_scene(shape, bbox_pt, target);
        if shape.watermark_text.is_some() {
            emit_watermark_text_scene(shape, bbox_pt, fonts, target);
        }
    }
}

fn resolve_hf_shape_bbox(
    shape: &DocxShape,
    sec: &SectionProps,
    ml: f64,
    cw: f64,
    para_top: f64,
) -> [f64; 4] {
    let page_w = twips_to_pt(sec.width_twips).max(72.0);
    let page_h = twips_to_pt(sec.height_twips).max(72.0);
    let mt = twips_to_pt(sec.margin_top);
    let mb = twips_to_pt(sec.margin_bottom);
    let mr = twips_to_pt(sec.margin_right);
    let w = if shape.width_pt > 0.0 {
        shape.width_pt
    } else if shape.watermark_text.is_some() {
        (cw * 0.85).max(120.0)
    } else {
        16.0
    };
    let h = if shape.height_pt > 0.0 {
        shape.height_pt
    } else if shape.watermark_text.is_some() {
        72.0
    } else {
        16.0
    };

    let (h_area_x, h_area_w) = match shape.rel_h {
        RelFrom::Page => (0.0, page_w),
        RelFrom::LeftMargin => (0.0, ml.max(1.0)),
        RelFrom::RightMargin => ((page_w - mr).max(0.0), mr.max(1.0)),
        _ => (ml, cw),
    };
    let eff_h_align = shape
        .h_align
        .or_else(|| shape.h_align_center.then_some(AnchorAlign::Center));
    let x0 = match eff_h_align {
        Some(AnchorAlign::Center) => h_area_x + (h_area_w - w) * 0.5,
        Some(AnchorAlign::Right | AnchorAlign::Outside) => h_area_x + (h_area_w - w),
        Some(AnchorAlign::Left | AnchorAlign::Inside) => h_area_x,
        _ => h_area_x + shape.x_pt,
    };

    let (v_area_y, v_area_h) = match shape.rel_v {
        RelFrom::Page => (0.0, page_h),
        RelFrom::Margin => (mt, (page_h - mt - mb).max(1.0)),
        RelFrom::TopMargin => (0.0, mt.max(1.0)),
        RelFrom::BottomMargin => ((page_h - mb).max(0.0), mb.max(1.0)),
        _ => (para_top, (page_h - mt - mb).max(1.0)),
    };
    let eff_v_align = shape
        .v_align
        .or_else(|| shape.v_align_center.then_some(AnchorAlign::Center));
    let y0 = match eff_v_align {
        Some(AnchorAlign::Center) => match shape.rel_v {
            RelFrom::Page | RelFrom::Margin | RelFrom::TopMargin | RelFrom::BottomMargin => {
                v_area_y + (v_area_h - h) * 0.5
            }
            _ => (page_h - h) * 0.5,
        },
        Some(AnchorAlign::Bottom | AnchorAlign::Outside) => v_area_y + (v_area_h - h),
        Some(AnchorAlign::Top | AnchorAlign::Inside) => v_area_y,
        _ => v_area_y + shape.y_pt,
    };
    [x0, y0, x0 + w, y0 + h]
}

/// Lay out a textbox (`DocxShape` with `textbox_blocks`) and split it cleanly across pages
/// whenever its laid-out content exceeds the remaining page height.
fn place_textbox_with_splitting(
    shape: &DocxShape,
    bbox_pt: [f64; 4],
    env: &mut PaginationEnv<'_, '_>,
    page: &mut PageBuilder,
    mut tracker: Option<&mut PassTracker>,
    fonts: &mut FontManager,
) {
    let pad = 4.0_f64;
    let x0 = bbox_pt[0];
    let x1 = bbox_pt[2].max(x0 + 16.0);
    let inner_x = x0 + pad;
    let inner_w = if shape.text_direction != TextDirection::Horizontal {
        (bbox_pt[3] - bbox_pt[1] - 2.0 * pad).max(48.0)
    } else {
        (x1 - x0 - 2.0 * pad).max(12.0)
    };
    let layout_opts = env.layout_opts();

    // Flatten textbox paragraphs into positioned lines (y relative to textbox content top = 0)
    let mut tb_lines: Vec<ParagraphLine> = Vec::new();
    for blk in &shape.textbox_blocks {
        match blk {
            Block::Paragraph(p) => {
                let lp = layout_paragraph_with_options(
                    env.doc,
                    p,
                    env.sec,
                    inner_x,
                    inner_w,
                    None,
                    &[],
                    0.0,
                    fonts,
                    layout_opts,
                );
                tb_lines.extend(lp.lines);
            }
            Block::Table(t) => {
                let lt = layout_table_with_options(
                    env.doc,
                    t,
                    env.sec,
                    inner_x,
                    inner_w,
                    fonts,
                    layout_opts,
                );
                for r in lt.rows {
                    for sl in r.styled_lines {
                        tb_lines.push(ParagraphLine {
                            text: sl.line.text,
                            x_start_pt: sl.line.x_start_pt,
                            x_end_pt: sl.line.x_end_pt,
                            box_height_pt: sl.line.box_height_pt,
                            ink_height_pt: sl.line.box_height_pt,
                            baseline_from_top_pt: (sl.line.y_baseline_pt - sl.line.y_top_pt)
                                .max(0.0),
                            chars: sl
                                .line
                                .chars
                                .into_iter()
                                .map(|mut c| {
                                    c.y_baseline_pt -= sl.line.y_baseline_pt;
                                    c
                                })
                                .collect(),
                            char_styles: sl.char_styles,
                            graphic_lines: Vec::new(),
                            inline_images: Vec::new(),
                            inline_shapes: Vec::new(),
                            break_after: None,
                            footnote_refs: Vec::new(),
                            endnote_refs: Vec::new(),
                            para_shading: None,
                            comment_anchors: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    if tb_lines.is_empty() {
        emit_non_textbox_shape(env.doc, page, shape, bbox_pt, fonts);
        return;
    }

    if shape.text_direction != TextDirection::Horizontal {
        let frame_bbox = [
            x0,
            bbox_pt[1].max(page.eff_top_pt),
            x1,
            bbox_pt[1].max(page.eff_top_pt) + (bbox_pt[3] - bbox_pt[1]).max(24.0),
        ];
        emit_non_textbox_shape(env.doc, page, shape, frame_bbox, fonts);
        if page.build_scene {
            let owned: Vec<(LayoutLine, Vec<oxpage_layout::CharStyleSpan>)> = tb_lines
                .iter()
                .map(|pl| {
                    (
                        LayoutLine {
                            line_index: 0,
                            text: pl.text.clone(),
                            x_start_pt: pl.x_start_pt,
                            x_end_pt: pl.x_end_pt,
                            y_baseline_pt: pl.baseline_from_top_pt,
                            y_top_pt: 0.0,
                            box_height_pt: pl.box_height_pt,
                            chars: pl.chars.clone(),
                        },
                        pl.char_styles.clone(),
                    )
                })
                .collect();
            let refs: Vec<(&LayoutLine, &[oxpage_layout::CharStyleSpan])> =
                owned.iter().map(|(l, s)| (l, s.as_slice())).collect();
            emit_vertical_lines_scene(
                &refs,
                frame_bbox,
                shape.text_direction,
                fonts,
                &mut page.scene_fg,
            );
        }
        return;
    }

    let mut cur_idx = 0usize;
    let mut cur_y0 = bbox_pt[1].max(page.eff_top_pt);
    let declared_h = (bbox_pt[3] - bbox_pt[1]).max(16.0);

    while cur_idx < tb_lines.len() && !env.stopped {
        let avail_h = (page.avail_bottom_pt() - cur_y0 - 2.0 * pad).max(12.0);
        let mut take = 0usize;
        let mut used_h = 0.0_f64;
        for l in &tb_lines[cur_idx..] {
            if used_h + l.box_height_pt > avail_h + 0.01 && take > 0 {
                break;
            }
            used_h += l.box_height_pt;
            take += 1;
        }
        take = take.max(1);

        let is_single_slice = cur_idx == 0 && take == tb_lines.len();
        let frame_h = if is_single_slice {
            declared_h.max(used_h + 2.0 * pad)
        } else {
            used_h + 2.0 * pad
        };
        let slice_bbox = [x0, cur_y0, x1, cur_y0 + frame_h];

        emit_non_textbox_shape(env.doc, page, shape, slice_bbox, fonts);

        let mut ty = cur_y0 + pad;
        for pl in &tb_lines[cur_idx..cur_idx + take] {
            let _ = page.push_paragraph_line(env.doc, pl, 0.0, ty, true, fonts);
            ty += pl.box_height_pt;
        }

        cur_idx += take;
        if cur_idx < tb_lines.len() {
            env.finish_page(page, tracker.as_deref_mut(), fonts);
            if env.stopped {
                break;
            }
            cur_y0 = page.eff_top_pt;
        }
    }
}

fn emit_table_row(
    doc: &Document,
    page: &mut PageBuilder,
    row: &LaidOutTableRow,
    fonts: &mut FontManager,
) {
    let y0 = page.cursor_y;

    if page.build_scene {
        for cf in &row.cell_fills {
            let cy = cf.y + y0;
            page.scene_bg.push(SceneCmd::FillPath {
                ops: rect_path_ops(cf.x, cy, cf.w, cf.h),
                fill: FillStyle::Solid(cf.fill),
                bbox_pt: [cf.x, cy, cf.x + cf.w, cy + cf.h],
                tag: Some("tbl-cell-fill".to_string()),
            });
        }
        for b in &row.borders {
            emit_table_border_scene(b, y0, &mut page.scene_mid);
        }
        for r in &row.inline_rules {
            page.scene_mid.push(SceneCmd::StrokePath {
                ops: vec![
                    PathOp::MoveTo(r.x0, r.y0 + y0),
                    PathOp::LineTo(r.x1, r.y1 + y0),
                ],
                stroke: StrokeStyle {
                    color: Rgba::BLACK,
                    width_pt: r.linewidth.max(0.4),
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("math-rule".to_string()),
            });
        }
        let mut idx = 0usize;
        while idx < row.styled_lines.len() {
            let sl = &row.styled_lines[idx];
            if sl.text_direction != TextDirection::Horizontal
                && let Some(bb) = sl.cell_bbox_pt
            {
                let dir = sl.text_direction;
                let mut group: Vec<(&LayoutLine, &[oxpage_layout::CharStyleSpan])> = Vec::new();
                while idx < row.styled_lines.len()
                    && row.styled_lines[idx].text_direction == dir
                    && row.styled_lines[idx].cell_bbox_pt == Some(bb)
                {
                    let cur = &row.styled_lines[idx];
                    group.push((&cur.line, cur.char_styles.as_slice()));
                    idx += 1;
                }
                let abs_bb = [bb[0], bb[1] + y0, bb[2], bb[3] + y0];
                emit_vertical_lines_scene(&group, abs_bb, dir, fonts, &mut page.scene_fg);
            } else {
                let mut lc = sl.line.clone();
                lc.y_top_pt += y0;
                lc.y_baseline_pt += y0;
                for c in &mut lc.chars {
                    c.y_baseline_pt += y0;
                }
                emit_styled_line_scene(
                    &lc,
                    &sl.char_styles,
                    None,
                    lc.x_start_pt,
                    (lc.x_end_pt - lc.x_start_pt).max(1.0),
                    fonts,
                    &mut page.scene_bg,
                    &mut page.scene_fg,
                );
                idx += 1;
            }
        }
    }

    for l in &row.lines {
        let mut lc = l.clone();
        lc.y_top_pt += y0;
        lc.y_baseline_pt += y0;
        for c in &mut lc.chars {
            c.y_baseline_pt += y0;
        }
        page.lines.push(lc);
    }
    for g in &row.graphic_lines {
        page.graphic_lines.push(LayoutGraphicLine {
            x0: g.x0,
            y0: g.y0 + y0,
            x1: g.x1,
            y1: g.y1 + y0,
            linewidth: g.linewidth,
        });
    }
    for im in &row.images {
        let mut copy = im.clone();
        copy.bbox_pt[1] += y0;
        copy.bbox_pt[3] += y0;
        page.emit_image_scene(
            doc,
            &copy,
            copy.crop,
            copy.rot_deg,
            copy.flip_h,
            copy.flip_v,
            fonts,
        );
        page.images.push(copy);
    }
    for (sh, bb) in &row.shapes {
        let shifted = [bb[0], bb[1] + y0, bb[2], bb[3] + y0];
        emit_non_textbox_shape(doc, page, sh, shifted, fonts);
    }

    page.cursor_y += row.height_pt;
    page.col_has_content = true;
}

/// Split a tall table row (when `cant_split == false`) cleanly across continuation pages.
fn emit_split_table_row(
    env: &mut PaginationEnv<'_, '_>,
    page: &mut PageBuilder,
    row: &LaidOutTableRow,
    col_xs: &[f64],
    headers: &[LaidOutTableRow],
    mut tracker: Option<&mut PassTracker>,
    fonts: &mut FontManager,
) {
    let mut slice_start_y = 0.0_f64;
    while slice_start_y < row.height_pt - 0.01 && !env.stopped {
        let avail = (page.avail_bottom_pt() - page.cursor_y).max(16.0);
        let remaining = row.height_pt - slice_start_y;
        let slice_h = remaining.min(avail);
        let slice_end_y = slice_start_y + slice_h;
        let y0 = page.cursor_y;

        if page.build_scene {
            for cf in &row.cell_fills {
                page.scene_bg.push(SceneCmd::FillPath {
                    ops: rect_path_ops(cf.x, y0, cf.w, slice_h),
                    fill: FillStyle::Solid(cf.fill),
                    bbox_pt: [cf.x, y0, cf.x + cf.w, y0 + slice_h],
                    tag: Some("tbl-cell-fill".to_string()),
                });
            }
            for &cx in col_xs {
                page.scene_mid.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(cx, y0), PathOp::LineTo(cx, y0 + slice_h)],
                    stroke: StrokeStyle {
                        color: Rgba::BLACK,
                        width_pt: 0.5,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("tbl-border".to_string()),
                });
            }
            if let (Some(&fx), Some(&lx)) = (col_xs.first(), col_xs.last()) {
                if slice_start_y <= 0.01 {
                    page.scene_mid.push(SceneCmd::StrokePath {
                        ops: vec![PathOp::MoveTo(fx, y0), PathOp::LineTo(lx, y0)],
                        stroke: StrokeStyle::default(),
                        tag: Some("tbl-border".to_string()),
                    });
                }
                if slice_end_y >= row.height_pt - 0.01 {
                    page.scene_mid.push(SceneCmd::StrokePath {
                        ops: vec![
                            PathOp::MoveTo(fx, y0 + slice_h),
                            PathOp::LineTo(lx, y0 + slice_h),
                        ],
                        stroke: StrokeStyle::default(),
                        tag: Some("tbl-border".to_string()),
                    });
                }
            }
        }

        for &cx in col_xs {
            page.graphic_lines.push(LayoutGraphicLine {
                x0: cx,
                y0,
                x1: cx,
                y1: y0 + slice_h,
                linewidth: 0.5,
            });
        }

        if page.build_scene {
            let dy = y0 - slice_start_y;
            for r in &row.inline_rules {
                if r.y0 >= slice_start_y - 0.01 && r.y0 < slice_end_y - 0.01 {
                    page.scene_mid.push(SceneCmd::StrokePath {
                        ops: vec![
                            PathOp::MoveTo(r.x0, r.y0 + dy),
                            PathOp::LineTo(r.x1, r.y1 + dy),
                        ],
                        stroke: StrokeStyle {
                            color: Rgba::BLACK,
                            width_pt: r.linewidth.max(0.4),
                            dash: Vec::new(),
                            round_cap: false,
                        },
                        tag: Some("math-rule".to_string()),
                    });
                }
            }
        }

        for sl in &row.styled_lines {
            if sl.line.y_top_pt >= slice_start_y - 0.01 && sl.line.y_top_pt < slice_end_y - 0.01 {
                let dy = y0 - slice_start_y;
                let mut lc = sl.line.clone();
                lc.y_top_pt += dy;
                lc.y_baseline_pt += dy;
                for c in &mut lc.chars {
                    c.y_baseline_pt += dy;
                }
                if page.build_scene {
                    emit_styled_line_scene(
                        &lc,
                        &sl.char_styles,
                        None,
                        lc.x_start_pt,
                        (lc.x_end_pt - lc.x_start_pt).max(1.0),
                        fonts,
                        &mut page.scene_bg,
                        &mut page.scene_fg,
                    );
                }
                page.lines.push(lc);
            }
        }

        page.cursor_y += slice_h;
        page.col_has_content = true;
        slice_start_y = slice_end_y;

        if slice_start_y < row.height_pt - 0.01 {
            env.advance_column_or_page(page, tracker.as_deref_mut(), fonts);
            if env.stopped {
                break;
            }
            for hr in headers {
                emit_table_row(env.doc, page, hr, fonts);
            }
        }
    }
}

fn emit_document_endnotes(
    env: &mut PaginationEnv<'_, '_>,
    page: &mut PageBuilder,
    mut tracker: Option<&mut PassTracker>,
    fonts: &mut FontManager,
) {
    let ids = env.endnote_ids.clone();
    let mut emitted_sep = false;
    let layout_opts = env.layout_opts();

    for eid in ids {
        if env.stopped {
            break;
        }
        let Some(paras) = env.doc.endnotes.get(&eid) else {
            continue;
        };
        if !emitted_sep {
            emitted_sep = true;
            if page.cursor_y + 24.0 > page.avail_bottom_pt() {
                env.finish_page(page, tracker.as_deref_mut(), fonts);
                if env.stopped {
                    break;
                }
            }
            page.cursor_y += 12.0;
            let sep_x0 = page.margin_left_pt;
            let sep_x1 = page.margin_left_pt + 144.0;
            let sep_y = page.cursor_y;
            page.graphic_lines.push(LayoutGraphicLine {
                x0: sep_x0,
                y0: sep_y,
                x1: sep_x1,
                y1: sep_y,
                linewidth: 0.6,
            });
            if page.build_scene {
                page.scene_mid.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(sep_x0, sep_y), PathOp::LineTo(sep_x1, sep_y)],
                    stroke: StrokeStyle {
                        color: Rgba::BLACK,
                        width_pt: 0.6,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("endnote-sep".to_string()),
                });
            }
            page.cursor_y += 8.0;
        }

        for (pi, ep) in paras.iter().enumerate() {
            if env.stopped {
                break;
            }
            let mut p_copy = ep.clone();
            if pi == 0 {
                p_copy.items.insert(
                    0,
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text(format!("[{eid}] ")),
                    }),
                );
            }
            let lp = layout_paragraph_with_options(
                env.doc,
                &p_copy,
                env.sec,
                page.col_left_pt(),
                page.col_width_pt,
                None,
                &[],
                page.cursor_y,
                fonts,
                layout_opts,
            );
            place_paragraph_with_constraints(
                &lp,
                Some(&p_copy),
                env,
                page,
                tracker.as_deref_mut(),
                fonts,
            );
        }
    }
}

/// Place paragraph lines with `keepLines`, `widowControl`, footnotes, endnotes, paragraph
/// borders/shading (`<w:pBdr>`, `<w:shd>`), phonetic guides (`<w:ruby>`), and inline shapes.
/// Returns `(first_placed_page_1based, first_placed_y_pt)` where the first line was placed.
fn place_paragraph_with_constraints(
    lp: &LaidOutParagraph,
    para: Option<&Paragraph>,
    env: &mut PaginationEnv<'_, '_>,
    page: &mut PageBuilder,
    mut tracker: Option<&mut PassTracker>,
    fonts: &mut FontManager,
) -> (usize, f64) {
    let total_lines = lp.lines.len();
    if total_lines == 0 || env.stopped {
        return (env.current_page_num_1based(), page.cursor_y);
    }
    let gap_before = compute_para_gap(page, lp, env.finished_pages.is_empty());
    let total_para_h: f64 = lp.lines.iter().map(|l| l.box_height_pt).sum();
    let avail_col_h = page.avail_bottom_pt() - page.eff_top_pt;
    let layout_opts = env.layout_opts();

    // keepLines: if whole paragraph fits on a fresh column/page but not remaining space, move all
    if lp.keep_lines
        && page.col_has_content
        && total_para_h <= avail_col_h + 0.01
        && page.cursor_y + gap_before + total_para_h > page.avail_bottom_pt() + 0.01
    {
        env.advance_column_or_page(page, tracker.as_deref_mut(), fonts);
        if env.stopped {
            return (env.current_page_num_1based(), page.cursor_y);
        }
    }

    // Apply gap_before (suppressed at top of continuation column/page; kept on page 1 top!)
    let eff_gap = if page.col_has_content || env.finished_pages.is_empty() {
        compute_para_gap(page, lp, env.finished_pages.is_empty())
    } else {
        0.0
    };
    page.cursor_y += eff_gap;

    let resolved_ppr = para.map(|p| resolve_paragraph_props(env.doc, &p.ppr));
    let top_border_reserve = resolved_ppr
        .as_ref()
        .and_then(|pp| pp.borders.top.as_ref())
        .filter(|e| e.is_visible())
        .map(|e| e.space_pt + border_edge_total_width(e))
        .unwrap_or(0.0);
    let bottom_border_reserve = resolved_ppr
        .as_ref()
        .and_then(|pp| pp.borders.bottom.as_ref())
        .filter(|e| e.is_visible())
        .map(|e| e.space_pt + border_edge_total_width(e))
        .unwrap_or(0.0);
    let mut line_idx = 0usize;
    let mut char_offset_acc = 0usize;
    let mut first_placed: Option<(usize, f64)> = None;
    let orig_col_left = lp
        .lines
        .first()
        .map(|l| l.x_start_pt)
        .unwrap_or(page.col_left_pt());

    while line_idx < total_lines && !env.stopped {
        let mut fit_count = 0usize;
        let mut sim_y = page.cursor_y;
        let mut sim_fn_h = page.footnote_height_pt;

        for l in &lp.lines[line_idx..] {
            if let Err(jump_y) = oxpage_drawing::constrain_line_for_floats(
                page.col_left_pt(),
                page.col_left_pt() + page.col_width_pt,
                sim_y,
                sim_y + l.box_height_pt,
                &page.floats,
            ) {
                sim_y = jump_y;
            }
            let added_fn = estimate_footnotes_height(
                env.doc,
                &l.footnote_refs,
                &page.footnote_ids,
                env.sec,
                page.col_width_pt,
                layout_opts,
                fonts,
            );
            let avail_bot = page.eff_bottom_pt - (sim_fn_h + added_fn);
            // Q12 1-twip binary search verified: bottom line on page checks ink_height_pt
            if sim_y + l.ink_height_pt > avail_bot + 0.01 && (fit_count > 0 || page.col_has_content)
            {
                break;
            }
            sim_y += l.box_height_pt;
            sim_fn_h += added_fn;
            fit_count += 1;
            if matches!(
                l.break_after,
                Some(BreakKind::Page) | Some(BreakKind::Column)
            ) {
                break;
            }
        }

        let remaining_after = total_lines - (line_idx + fit_count);
        let mut actual_take = fit_count;

        // Widow / Orphan adjustment
        if lp.widow_control && total_lines >= 3 && remaining_after > 0 {
            if line_idx == 0 && fit_count == 1 && page.col_has_content {
                actual_take = 0;
            } else if remaining_after == 1 && fit_count >= 2 {
                actual_take = fit_count - 1;
            }
        }

        if actual_take == 0 {
            if !page.col_has_content {
                // Guarantee forward progress even if floats/widow rules leave 0 fit on a fresh column
                actual_take = 1;
            } else {
                env.advance_column_or_page(page, tracker.as_deref_mut(), fonts);
                if env.stopped {
                    break;
                }
                continue;
            }
        }

        let is_first_slice = line_idx == 0;
        let is_last_slice = line_idx + actual_take >= total_lines;
        if is_first_slice && top_border_reserve > 0.0 {
            page.cursor_y += top_border_reserve;
        }
        if first_placed.is_none() {
            first_placed = Some((env.current_page_num_1based(), page.cursor_y));
        }

        let col_stride = (page.col_width_pt + page.col_space_pt).max(1.0);
        let orig_col_idx = ((orig_col_left - page.margin_left_pt) / col_stride)
            .floor()
            .max(0.0);
        let orig_col_origin = page.margin_left_pt + orig_col_idx * col_stride;
        let x_shift = page.col_left_pt() - orig_col_origin;
        let mut hit_explicit: Option<BreakKind> = None;
        let mut slice_top_y: Option<f64> = None;
        let mut slice_bot_y: f64 = page.cursor_y;
        let slice_char_offset_start = char_offset_acc;
        let mut slice_placed_lines: Vec<LayoutLine> = Vec::with_capacity(actual_take);

        for k in 0..actual_take {
            let pl = &lp.lines[line_idx + k];
            if let Err(jump_y) = oxpage_drawing::constrain_line_for_floats(
                page.col_left_pt(),
                page.col_left_pt() + page.col_width_pt,
                page.cursor_y,
                page.cursor_y + pl.box_height_pt,
                &page.floats,
            ) {
                page.cursor_y = jump_y;
            }
            for &fid in &pl.footnote_refs {
                if !page.footnote_ids.contains(&fid) {
                    let add_h = estimate_footnotes_height(
                        env.doc,
                        &[fid],
                        &page.footnote_ids,
                        env.sec,
                        page.col_width_pt,
                        layout_opts,
                        fonts,
                    );
                    page.footnote_ids.push(fid);
                    page.footnote_height_pt += add_h;
                }
            }
            env.record_endnote_refs(&pl.endnote_refs);

            let cur_y = page.cursor_y;
            if slice_top_y.is_none() {
                slice_top_y = Some(cur_y);
            }
            let y_base = cur_y + pl.baseline_from_top_pt;
            let placed_ll = page.push_paragraph_line(
                env.doc,
                pl,
                x_shift,
                cur_y,
                resolved_ppr.is_none(),
                fonts,
            );
            char_offset_acc += placed_ll.chars.len();
            slice_placed_lines.push(placed_ll);

            // Emit inline VML/DrawingML shapes & inline textboxes on this line
            for ishp in &pl.inline_shapes {
                let abs_bbox = [
                    ishp.bbox_pt[0] + x_shift,
                    ishp.bbox_pt[1] + y_base,
                    ishp.bbox_pt[2] + x_shift,
                    ishp.bbox_pt[3] + y_base,
                ];
                if !ishp.shape.textbox_blocks.is_empty() {
                    place_textbox_with_splitting(
                        &ishp.shape,
                        abs_bbox,
                        env,
                        page,
                        tracker.as_deref_mut(),
                        fonts,
                    );
                } else {
                    emit_non_textbox_shape(env.doc, page, &ishp.shape, abs_bbox, fonts);
                }
            }

            page.cursor_y += pl.box_height_pt;
            slice_bot_y = page.cursor_y;
            if matches!(
                pl.break_after,
                Some(BreakKind::Page) | Some(BreakKind::Column)
            ) {
                hit_explicit = pl.break_after;
            }
        }

        // Emit unified paragraph shading (<w:shd>) and paragraph borders (<w:pBdr>) for this slice
        if let (Some(pp), Some(top_y)) = (resolved_ppr.as_ref(), slice_top_y) {
            let ind_l = twips_to_pt(pp.indent_left_twips.unwrap_or(0)).max(0.0);
            let ind_r = twips_to_pt(pp.indent_right_twips.unwrap_or(0)).max(0.0);
            let box_left = page.col_left_pt() + ind_l;
            let box_right = (page.col_left_pt() + page.col_width_pt - ind_r).max(box_left + 1.0);
            emit_paragraph_box_scene(
                &pp.borders,
                lp.para_shading,
                box_left,
                box_right,
                top_y,
                slice_bot_y,
                is_first_slice,
                is_last_slice,
                page.build_scene,
                &mut page.scene_bg,
                &mut page.scene_mid,
                &mut page.graphic_lines,
            );
        }
        if is_last_slice && bottom_border_reserve > 0.0 {
            page.cursor_y += bottom_border_reserve;
        }

        // Emit phonetic guide (<w:ruby>) annotations above their base runs
        if page.build_scene
            && let Some(p) = para
            && !p.rubies.is_empty()
        {
            emit_ruby_annotations_scene(
                p,
                &slice_placed_lines,
                slice_char_offset_start,
                fonts,
                &mut page.scene_fg,
            );
        }

        line_idx += actual_take;

        if env.stopped {
            break;
        }
        if let Some(BreakKind::Page) = hit_explicit {
            env.finish_page(page, tracker.as_deref_mut(), fonts);
        } else if let Some(BreakKind::Column) = hit_explicit {
            env.advance_column_or_page(page, tracker.as_deref_mut(), fonts);
        } else if line_idx < total_lines {
            env.advance_column_or_page(page, tracker.as_deref_mut(), fonts);
        }
    }

    first_placed.unwrap_or_else(|| (env.current_page_num_1based(), page.eff_top_pt))
}

fn compute_para_gap(page: &PageBuilder, lp: &LaidOutParagraph, is_first_page: bool) -> f64 {
    if page.col_has_content {
        if lp.contextual_spacing && lp.style_id.is_some() && lp.style_id == page.prev_para_style {
            0.0
        } else {
            page.prev_para_after_pt.max(lp.space_before_pt)
        }
    } else if is_first_page && page.col_idx == 0 {
        lp.space_before_pt
    } else {
        0.0
    }
}

fn estimate_keep_next_chain_height(
    doc: &Document,
    slice: &[Block],
    sec: &SectionProps,
    col_w: f64,
    opts: LayoutOptions,
    fonts: &mut FontManager,
) -> f64 {
    let mut h = 0.0;
    let mut prev_after: f64 = 0.0;
    for (i, blk) in slice.iter().enumerate() {
        let Block::Paragraph(p) = blk else { break };
        let lp =
            layout_paragraph_with_options(doc, p, sec, 0.0, col_w, None, &[], 0.0, fonts, opts);
        if i > 0 {
            h += prev_after.max(lp.space_before_pt);
        }
        if lp.keep_next {
            h += lp.lines.iter().map(|l| l.box_height_pt).sum::<f64>();
            prev_after = lp.space_after_pt;
        } else {
            let take = if lp.keep_lines {
                lp.lines.len()
            } else if lp.widow_control && lp.lines.len() >= 2 {
                2
            } else {
                1
            };
            h += lp
                .lines
                .iter()
                .take(take)
                .map(|l| l.box_height_pt)
                .sum::<f64>();
            break;
        }
    }
    h
}

fn estimate_footnotes_height(
    doc: &Document,
    new_ids: &[i32],
    existing: &[i32],
    sec: &SectionProps,
    col_w: f64,
    opts: LayoutOptions,
    fonts: &mut FontManager,
) -> f64 {
    let mut added = 0.0;
    let had_any = !existing.is_empty();
    let mut added_any = false;
    for &fid in new_ids {
        if existing.contains(&fid) {
            continue;
        }
        if let Some(paras) = doc.footnotes.get(&fid) {
            for p in paras {
                let lp = layout_paragraph_with_options(
                    doc,
                    p,
                    sec,
                    0.0,
                    col_w,
                    None,
                    &[],
                    0.0,
                    fonts,
                    opts,
                );
                added += lp.lines.iter().map(|l| l.box_height_pt).sum::<f64>();
                added_any = true;
            }
        }
    }
    if added_any && !had_any {
        added += 20.0; // separator + top breathing gap
    }
    added
}

fn compute_list_label(
    doc: &Document,
    para: &Paragraph,
    counters: &mut HashMap<(i32, i32), i32>,
) -> Option<String> {
    let ppr = resolve_paragraph_props(doc, &para.ppr);
    let num_id = ppr.num_id?;
    let ilvl = ppr.ilvl.unwrap_or(0);
    let abs_id = *doc.numbering.num_to_abstract.get(&num_id)?;
    let levels = doc.numbering.abstract_nums.get(&abs_id)?;
    let lvl = levels.get(&ilvl)?;
    {
        let entry = counters.entry((num_id, ilvl)).or_insert(lvl.start - 1);
        *entry += 1;
    }
    let to_reset: Vec<(i32, i32)> = counters
        .keys()
        .copied()
        .filter(|&(nid, lv)| nid == num_id && lv > ilvl)
        .collect();
    for k in to_reset {
        counters.remove(&k);
    }
    Some(format_multilevel_list_label(levels, ilvl, counters, num_id))
}

fn layout_header_for_rid(
    doc: &Document,
    sec: &SectionProps,
    rid_opt: Option<&str>,
    opts: LayoutOptions,
    build_scene: bool,
    ctx: Option<&mut FieldEvalContext>,
    fonts: &mut FontManager,
) -> HeaderFooterResult {
    let empty = HeaderFooterResult {
        lines: Vec::new(),
        bg_cmds: Vec::new(),
        fg_cmds: Vec::new(),
        extent_pt: 0.0,
    };
    let Some(rid) = rid_opt else {
        return empty;
    };
    let Some(raw_blocks) = doc.headers.get(rid) else {
        return empty;
    };
    let ml = twips_to_pt(sec.margin_left);
    let cw = (twips_to_pt(sec.width_twips - sec.margin_left - sec.margin_right)).max(1.0);
    let resolved;
    let blocks = if let Some(c) = ctx {
        resolved = resolve_blocks_fields(doc, raw_blocks, cw, c, true, fonts).0;
        &resolved
    } else {
        raw_blocks
    };

    let mut y = twips_to_pt(sec.header_twips);
    let mut out = Vec::new();
    let mut bg_cmds = Vec::new();
    let mut fg_cmds = Vec::new();
    let mut dummy_glines = Vec::new();
    for blk in blocks {
        if let Block::Paragraph(p) = blk {
            let p_top = y;
            let lp = layout_paragraph_with_options(doc, p, sec, ml, cw, None, &[], y, fonts, opts);
            let ppr = resolve_paragraph_props(doc, &p.ppr);
            for pl in lp.lines {
                let yb = y + pl.baseline_from_top_pt;
                let mut chars = pl.chars;
                for c in &mut chars {
                    c.y_baseline_pt += yb;
                }
                let ll = LayoutLine {
                    line_index: 0,
                    text: pl.text,
                    x_start_pt: pl.x_start_pt,
                    x_end_pt: pl.x_end_pt,
                    y_baseline_pt: yb,
                    y_top_pt: y,
                    box_height_pt: pl.box_height_pt,
                    chars,
                };
                if build_scene {
                    emit_styled_line_scene(
                        &ll,
                        &pl.char_styles,
                        pl.para_shading,
                        ml,
                        cw,
                        fonts,
                        &mut bg_cmds,
                        &mut fg_cmds,
                    );
                    for im in &pl.inline_images {
                        let bb = [
                            im.bbox_pt[0],
                            im.bbox_pt[1] + yb,
                            im.bbox_pt[2],
                            im.bbox_pt[3] + yb,
                        ];
                        if let Some(ref rid) = im.rid {
                            let target = if im.behind_doc {
                                &mut bg_cmds
                            } else {
                                &mut fg_cmds
                            };
                            target.push(SceneCmd::DrawImage {
                                bbox_pt: bb,
                                transform: Affine2D::identity(),
                                crop: [0.0; 4],
                                alpha: 1.0,
                                grayscale: false,
                                clip_ops: None,
                                media_key: rid.clone(),
                            });
                        }
                    }
                    for ishp in &pl.inline_shapes {
                        let bb = [
                            ishp.bbox_pt[0],
                            ishp.bbox_pt[1] + yb,
                            ishp.bbox_pt[2],
                            ishp.bbox_pt[3] + yb,
                        ];
                        let target = if ishp.shape.behind_doc || ishp.shape.watermark_text.is_some()
                        {
                            &mut bg_cmds
                        } else {
                            &mut fg_cmds
                        };
                        emit_shape_frame_scene(&ishp.shape, bb, target);
                        if ishp.shape.watermark_text.is_some() {
                            emit_watermark_text_scene(&ishp.shape, bb, fonts, target);
                        }
                    }
                }
                if !ll.chars.is_empty() {
                    out.push(ll);
                }
                y += pl.box_height_pt;
            }
            if build_scene {
                for drw in &lp.floating_drawings {
                    let (im, _) = place_floating_drawing_with_polygon(
                        drw,
                        None,
                        ml,
                        ml,
                        twips_to_pt(sec.margin_top),
                        p_top,
                    );
                    if let Some(ref rid) = im.rid {
                        let target = if drw.behind_doc {
                            &mut bg_cmds
                        } else {
                            &mut fg_cmds
                        };
                        let tf = if drw.rot_deg.abs() > 1e-4 || drw.flip_h || drw.flip_v {
                            let cx = (im.bbox_pt[0] + im.bbox_pt[2]) * 0.5;
                            let cy = (im.bbox_pt[1] + im.bbox_pt[3]) * 0.5;
                            Affine2D::around_center(cx, cy, drw.rot_deg, drw.flip_h, drw.flip_v)
                        } else {
                            Affine2D::identity()
                        };
                        target.push(SceneCmd::DrawImage {
                            bbox_pt: im.bbox_pt,
                            transform: tf,
                            crop: drw.crop_rect(),
                            alpha: 1.0,
                            grayscale: false,
                            clip_ops: None,
                            media_key: rid.clone(),
                        });
                    }
                }
                for sh in &lp.floating_shapes {
                    let bb = resolve_hf_shape_bbox(sh, sec, ml, cw, p_top);
                    let target = if sh.behind_doc || sh.watermark_text.is_some() {
                        &mut bg_cmds
                    } else {
                        &mut fg_cmds
                    };
                    emit_shape_frame_scene(sh, bb, target);
                    if sh.watermark_text.is_some() {
                        emit_watermark_text_scene(sh, bb, fonts, target);
                    }
                }
            }
            if build_scene && (ppr.borders.has_any() || lp.para_shading.is_some()) {
                let p_bot = y.max(p_top + 12.0);
                emit_paragraph_box_scene(
                    &ppr.borders,
                    lp.para_shading,
                    ml,
                    ml + cw,
                    p_top,
                    p_bot,
                    true,
                    true,
                    true,
                    &mut bg_cmds,
                    &mut fg_cmds,
                    &mut dummy_glines,
                );
            }
        }
    }
    HeaderFooterResult {
        lines: out,
        bg_cmds,
        fg_cmds,
        extent_pt: y,
    }
}

fn layout_footer_for_rid(
    doc: &Document,
    sec: &SectionProps,
    rid_opt: Option<&str>,
    opts: LayoutOptions,
    build_scene: bool,
    ctx: Option<&mut FieldEvalContext>,
    fonts: &mut FontManager,
) -> HeaderFooterResult {
    let empty = HeaderFooterResult {
        lines: Vec::new(),
        bg_cmds: Vec::new(),
        fg_cmds: Vec::new(),
        extent_pt: 0.0,
    };
    let Some(rid) = rid_opt else {
        return empty;
    };
    let Some(raw_blocks) = doc.footers.get(rid) else {
        return empty;
    };
    let ml = twips_to_pt(sec.margin_left);
    let cw = (twips_to_pt(sec.width_twips - sec.margin_left - sec.margin_right)).max(1.0);
    let resolved;
    let blocks = if let Some(c) = ctx {
        resolved = resolve_blocks_fields(doc, raw_blocks, cw, c, true, fonts).0;
        &resolved
    } else {
        raw_blocks
    };

    let mut laid_paras: Vec<(ParaBorders, Option<Rgba>, Vec<ParagraphLine>)> = Vec::new();
    let mut total_h = 0.0;
    for blk in blocks {
        if let Block::Paragraph(p) = blk {
            let lp =
                layout_paragraph_with_options(doc, p, sec, ml, cw, None, &[], 0.0, fonts, opts);
            let ppr = resolve_paragraph_props(doc, &p.ppr);
            let ph: f64 = lp.lines.iter().map(|l| l.box_height_pt).sum();
            total_h += ph;
            laid_paras.push((ppr.borders, lp.para_shading, lp.lines));
        }
    }
    let mut y = twips_to_pt(sec.height_twips) - twips_to_pt(sec.footer_twips) - total_h;
    let mut out = Vec::new();
    let mut bg_cmds = Vec::new();
    let mut fg_cmds = Vec::new();
    let mut dummy_glines = Vec::new();
    for (borders, para_shading, lines) in laid_paras {
        let p_top = y;
        for pl in lines {
            let yb = y + pl.baseline_from_top_pt;
            let mut chars = pl.chars;
            for c in &mut chars {
                c.y_baseline_pt += yb;
            }
            let ll = LayoutLine {
                line_index: 0,
                text: pl.text,
                x_start_pt: pl.x_start_pt,
                x_end_pt: pl.x_end_pt,
                y_baseline_pt: yb,
                y_top_pt: y,
                box_height_pt: pl.box_height_pt,
                chars,
            };
            if build_scene {
                emit_styled_line_scene(
                    &ll,
                    &pl.char_styles,
                    pl.para_shading,
                    ml,
                    cw,
                    fonts,
                    &mut bg_cmds,
                    &mut fg_cmds,
                );
            }
            if !ll.chars.is_empty() {
                out.push(ll);
            }
            y += pl.box_height_pt;
        }
        if build_scene && (borders.has_any() || para_shading.is_some()) {
            let p_bot = y.max(p_top + 12.0);
            emit_paragraph_box_scene(
                &borders,
                para_shading,
                ml,
                ml + cw,
                p_top,
                p_bot,
                true,
                true,
                true,
                &mut bg_cmds,
                &mut fg_cmds,
                &mut dummy_glines,
            );
        }
    }
    HeaderFooterResult {
        lines: out,
        bg_cmds,
        fg_cmds,
        extent_pt: total_h,
    }
}

/// Render flattened DOCX SmartArt shapes (`word/diagrams/drawing*.xml` or `data*.xml` fallback)
/// uniformly scaled inside the drawing's target bounding box `[x0, y0, x1, y1]`.
fn render_docx_smartart_to_scene(
    shapes: &[SmartArtShape],
    bbox_pt: [f64; 4],
    fonts: &mut FontManager,
) -> Vec<SceneCmd> {
    let mut cmds = Vec::new();
    let dst_w = (bbox_pt[2] - bbox_pt[0]).max(8.0);
    let dst_h = (bbox_pt[3] - bbox_pt[1]).max(8.0);
    if shapes.is_empty() {
        return cmds;
    }

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for sh in shapes {
        min_x = min_x.min(sh.x_pt);
        min_y = min_y.min(sh.y_pt);
        max_x = max_x.max(sh.x_pt + sh.w_pt);
        max_y = max_y.max(sh.y_pt + sh.h_pt);
    }
    let src_w = (max_x - min_x).max(1.0);
    let src_h = (max_y - min_y).max(1.0);
    let pad = 3.0;
    let avail_w = (dst_w - pad * 2.0).max(4.0);
    let avail_h = (dst_h - pad * 2.0).max(4.0);
    let scale = (avail_w / src_w).min(avail_h / src_h);
    let off_x = bbox_pt[0] + pad + (avail_w - src_w * scale) * 0.5;
    let off_y = bbox_pt[1] + pad + (avail_h - src_h * scale) * 0.5;

    for sh in shapes {
        let x = off_x + (sh.x_pt - min_x) * scale;
        let y = off_y + (sh.y_pt - min_y) * scale;
        let w = (sh.w_pt * scale).max(1.0);
        let h = (sh.h_pt * scale).max(1.0);

        let ops = build_smartart_geom_ops(&sh.prst, x, y, w, h);
        let bb = compute_path_bbox(&ops);
        let fill_rgba = sh.fill_hex.as_deref().and_then(Rgba::from_hex);
        if let Some(col) = fill_rgba {
            cmds.push(SceneCmd::FillPath {
                ops: ops.clone(),
                fill: FillStyle::Solid(col),
                bbox_pt: bb,
                tag: Some("docx_smartart_shape".to_string()),
            });
        }
        if let Some(scol) = sh.stroke_hex.as_deref().and_then(Rgba::from_hex)
            && sh.stroke_width_pt > 0.0
        {
            cmds.push(SceneCmd::StrokePath {
                ops,
                stroke: StrokeStyle {
                    color: scol,
                    width_pt: (sh.stroke_width_pt * scale).clamp(0.4, 3.0),
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("docx_smartart_stroke".to_string()),
            });
        }

        if !sh.text.is_empty() && w > 8.0 && h > 8.0 {
            let fs = (sh.font_size_pt * scale.clamp(0.55, 1.15)).clamp(7.0, 20.0);
            let fg = sh
                .text_color_hex
                .as_deref()
                .and_then(Rgba::from_hex)
                .unwrap_or_else(|| {
                    if let Some(bg) = fill_rgba {
                        let lum = 0.2126 * (bg.r as f64)
                            + 0.7152 * (bg.g as f64)
                            + 0.0722 * (bg.b as f64);
                        if lum < 145.0 {
                            Rgba::WHITE
                        } else {
                            Rgba::rgb(0x1E, 0x29, 0x3B)
                        }
                    } else {
                        Rgba::rgb(0x1E, 0x29, 0x3B)
                    }
                });
            let lines: Vec<&str> = sh.text.lines().filter(|l| !l.trim().is_empty()).collect();
            let line_h = fs * 1.25;
            let total_th = (lines.len() as f64) * line_h;
            let start_y = y + (h - total_th) * 0.5 + fs * 0.85;
            let font_name = "Microsoft YaHei";
            for (li, line) in lines.iter().enumerate() {
                let lw: f64 = line
                    .chars()
                    .map(|ch| {
                        let lf = fonts.resolve_for_char(font_name, sh.bold, false, ch);
                        lf.glyph_advance_pt(ch, fs).1
                    })
                    .sum();
                let lx = (x + (w - lw) * 0.5).max(x + 2.0);
                let ly = start_y + (li as f64) * line_h;
                cmds.push(SceneCmd::DrawText(SceneText {
                    text: (*line).to_string(),
                    font: font_name.to_string(),
                    size_pt: fs,
                    color: fg,
                    bold: sh.bold,
                    italic: false,
                    x_pt: lx,
                    y_baseline_pt: ly,
                    width_pt: lw,
                    transform: Affine2D::identity(),
                }));
            }
        }
    }

    cmds
}

fn build_smartart_geom_ops(prst: &str, x: f64, y: f64, w: f64, h: f64) -> Vec<PathOp> {
    match prst {
        "roundRect" => {
            let r = (w.min(h) * 0.16).min(10.0);
            let k = r * 0.552_284_75;
            vec![
                PathOp::MoveTo(x + r, y),
                PathOp::LineTo(x + w - r, y),
                PathOp::CubicTo(x + w - r + k, y, x + w, y + r - k, x + w, y + r),
                PathOp::LineTo(x + w, y + h - r),
                PathOp::CubicTo(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h),
                PathOp::LineTo(x + r, y + h),
                PathOp::CubicTo(x + r - k, y + h, x, y + h - r + k, x, y + h - r),
                PathOp::LineTo(x, y + r),
                PathOp::CubicTo(x, y + r - k, x + r - k, y, x + r, y),
                PathOp::Close,
            ]
        }
        "ellipse" | "oval" => {
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            let rx = w * 0.5;
            let ry = h * 0.5;
            let kx = rx * 0.552_284_75;
            let ky = ry * 0.552_284_75;
            vec![
                PathOp::MoveTo(cx, y),
                PathOp::CubicTo(cx + kx, y, x + w, cy - ky, x + w, cy),
                PathOp::CubicTo(x + w, cy + ky, cx + kx, y + h, cx, y + h),
                PathOp::CubicTo(cx - kx, y + h, x, cy + ky, x, cy),
                PathOp::CubicTo(x, cy - ky, cx - kx, y, cx, y),
                PathOp::Close,
            ]
        }
        "chevron" => {
            let tip = (w * 0.22).min(h * 0.5);
            vec![
                PathOp::MoveTo(x, y),
                PathOp::LineTo(x + w - tip, y),
                PathOp::LineTo(x + w, y + h * 0.5),
                PathOp::LineTo(x + w - tip, y + h),
                PathOp::LineTo(x, y + h),
                PathOp::LineTo(x + tip, y + h * 0.5),
                PathOp::Close,
            ]
        }
        "rightArrow" => {
            let head = (w * 0.42).min(h * 0.8);
            let shaft_t = y + h * 0.25;
            let shaft_b = y + h * 0.75;
            vec![
                PathOp::MoveTo(x, shaft_t),
                PathOp::LineTo(x + w - head, shaft_t),
                PathOp::LineTo(x + w - head, y),
                PathOp::LineTo(x + w, y + h * 0.5),
                PathOp::LineTo(x + w - head, y + h),
                PathOp::LineTo(x + w - head, shaft_b),
                PathOp::LineTo(x, shaft_b),
                PathOp::Close,
            ]
        }
        "downArrow" => {
            let head = (h * 0.42).min(w * 0.8);
            let shaft_l = x + w * 0.25;
            let shaft_r = x + w * 0.75;
            vec![
                PathOp::MoveTo(shaft_l, y),
                PathOp::LineTo(shaft_r, y),
                PathOp::LineTo(shaft_r, y + h - head),
                PathOp::LineTo(x + w, y + h - head),
                PathOp::LineTo(x + w * 0.5, y + h),
                PathOp::LineTo(x, y + h - head),
                PathOp::LineTo(shaft_l, y + h - head),
                PathOp::Close,
            ]
        }
        "diamond" => vec![
            PathOp::MoveTo(x + w * 0.5, y),
            PathOp::LineTo(x + w, y + h * 0.5),
            PathOp::LineTo(x + w * 0.5, y + h),
            PathOp::LineTo(x, y + h * 0.5),
            PathOp::Close,
        ],
        _ => rect_path_ops(x, y, w, h),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn text_para(text: &str) -> Paragraph {
        Paragraph {
            items: vec![ParaItem::Run(Run {
                rpr: RunProps::default(),
                content: RunContent::Text(text.to_string()),
            })],
            ..Paragraph::default()
        }
    }

    fn field_run(instr: &str, cached: &str) -> ParaItem {
        ParaItem::Run(Run {
            rpr: RunProps::default(),
            content: RunContent::Field {
                instruction: instr.to_string(),
                cached_text: cached.to_string(),
            },
        })
    }

    #[test]
    fn two_pass_fields_page_numpages_toc_ref_styleref_seq_date_and_core_props() {
        let mut doc = Document {
            core_props: CoreProperties {
                title: Some("Annual Plan".to_string()),
                creator: Some("Dr. Lin".to_string()),
                filename: Some("plan.docx".to_string()),
                ..CoreProperties::default()
            },
            ..Document::default()
        };
        doc.styles.styles.insert(
            "Heading1".to_string(),
            StyleDef {
                id: "Heading1".to_string(),
                name: Some("heading 1".to_string()),
                kind: StyleKind::Paragraph,
                ppr: ParaProps {
                    outline_lvl: Some(0),
                    ..ParaProps::default()
                },
                ..StyleDef::default()
            },
        );
        doc.styles.styles.insert(
            "Heading2".to_string(),
            StyleDef {
                id: "Heading2".to_string(),
                name: Some("heading 2".to_string()),
                kind: StyleKind::Paragraph,
                ppr: ParaProps {
                    outline_lvl: Some(1),
                    ..ParaProps::default()
                },
                ..StyleDef::default()
            },
        );

        // Header: STYLEREF "Heading 1"
        doc.headers.insert(
            "rIdH1".to_string(),
            vec![Block::Paragraph(Paragraph {
                items: vec![
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("HDR:".to_string()),
                    }),
                    field_run(r#"STYLEREF "Heading 1""#, ""),
                ],
                ..Paragraph::default()
            })],
        );
        // Footer: Page <PAGE> of <NUMPAGES>
        doc.footers.insert(
            "rIdF1".to_string(),
            vec![Block::Paragraph(Paragraph {
                items: vec![
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("P".to_string()),
                    }),
                    field_run("PAGE", ""),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("/".to_string()),
                    }),
                    field_run("NUMPAGES", ""),
                ],
                ..Paragraph::default()
            })],
        );

        let sec_props = SectionProps {
            header_rid: Some("rIdH1".to_string()),
            footer_rid: Some("rIdF1".to_string()),
            ..SectionProps::default()
        };

        let blocks = vec![
            // TOC field on Page 1
            Block::Paragraph(Paragraph {
                items: vec![field_run(r#"TOC \o "1-3""#, "")],
                ..Paragraph::default()
            }),
            // Heading 1 on Page 1
            Block::Paragraph(Paragraph {
                ppr: ParaProps {
                    style_id: Some("Heading1".to_string()),
                    ..ParaProps::default()
                },
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("ChapterOne".to_string()),
                })],
                ..Paragraph::default()
            }),
            // SEQ, DATE, AUTHOR, TITLE, FILENAME, REF, PAGEREF
            Block::Paragraph(Paragraph {
                items: vec![
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("Fig".to_string()),
                    }),
                    field_run("SEQ Figure", ""),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("-Fig".to_string()),
                    }),
                    field_run("SEQ Figure", ""),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("|".to_string()),
                    }),
                    field_run("AUTHOR", ""),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("|".to_string()),
                    }),
                    field_run("TITLE", ""),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("|".to_string()),
                    }),
                    field_run("FILENAME", ""),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("|".to_string()),
                    }),
                    field_run(r#"DATE \@ "yyyy-MM-dd""#, ""),
                ],
                ..Paragraph::default()
            }),
            Block::Paragraph(Paragraph {
                items: vec![
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("Ref:".to_string()),
                    }),
                    field_run("REF bm_target", ""),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("@p".to_string()),
                    }),
                    field_run("PAGEREF bm_target", ""),
                ],
                ..Paragraph::default()
            }),
            // Page break -> Page 2 with Heading 1 + Heading 2 + bookmark
            Block::Paragraph(Paragraph {
                ppr: ParaProps {
                    style_id: Some("Heading1".to_string()),
                    page_break_before: Some(true),
                    ..ParaProps::default()
                },
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("ChapterTwo".to_string()),
                })],
                ..Paragraph::default()
            }),
            Block::Paragraph(Paragraph {
                ppr: ParaProps {
                    style_id: Some("Heading2".to_string()),
                    ..ParaProps::default()
                },
                bookmarks: vec!["bm_target".to_string()],
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("TargetSection".to_string()),
                })],
                ..Paragraph::default()
            }),
        ];

        doc.sections.push(Section {
            props: sec_props,
            blocks,
        });

        let mut fonts = FontManager::new_empty();
        let layout = paginate_document(&doc, &mut fonts);
        assert_eq!(layout.page_count, 2);

        let p1_text: String = layout.pages[0]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let p2_text: String = layout.pages[1]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        // Header STYLEREF + Footer PAGE/NUMPAGES
        assert!(p1_text.contains("HDR:ChapterOne"), "p1:\n{p1_text}");
        assert!(p1_text.contains("P1/2"), "p1:\n{p1_text}");
        assert!(p2_text.contains("HDR:ChapterTwo"), "p2:\n{p2_text}");
        assert!(p2_text.contains("P2/2"), "p2:\n{p2_text}");

        // TOC contains dotted leaders and accurate page numbers (ChapterOne -> 1, ChapterTwo -> 2, TargetSection -> 2)
        assert!(p1_text.contains("ChapterOne...") && p1_text.contains("ChapterTwo..."));
        assert!(p1_text.contains("TargetSection..."));
        assert!(
            layout.pages[0]
                .lines
                .iter()
                .any(|l| l.text.contains("ChapterTwo...") && l.text.ends_with('2'))
        );

        // SEQ, AUTHOR, TITLE, FILENAME, REF, PAGEREF
        assert!(p1_text.contains("Fig1-Fig2"), "p1:\n{p1_text}");
        assert!(p1_text.contains("Dr.Lin|AnnualPlan|plan.docx|") || p1_text.contains("Annual"));
        assert!(p1_text.contains("Ref:TargetSection@p2"), "p1:\n{p1_text}");
    }

    #[test]
    fn nested_cross_page_table_repeats_tbl_header_and_emits_diagonal_borders_in_scene() {
        let mut rows = Vec::new();
        // Header row with diagonal tl2br/tr2bl borders and cell shading
        rows.push(TableRow {
            is_header: true,
            cant_split: true,
            height_twips: Some(600), // 30pt
            height_rule: LineSpacingRule::Exact,
            cells: vec![
                TableCell {
                    grid_span: 1,
                    shading_fill: Some("DDEBF7".to_string()),
                    borders: CellBorders {
                        tl2br: Some(BorderSpec {
                            style: BorderStyle::Single,
                            width_pt: 1.0,
                            color: Some("1F4E79".to_string()),
                            explicit: true,
                        }),
                        ..CellBorders::default()
                    },
                    blocks: vec![Block::Paragraph(text_para("HeaderDiag"))],
                    ..TableCell::default()
                },
                TableCell {
                    grid_span: 1,
                    blocks: vec![Block::Paragraph(text_para("ValueCol"))],
                    ..TableCell::default()
                },
            ],
        });

        // 25 body rows (each 40pt tall -> 1000pt > 1 page) with cantSplit
        for i in 1..=25 {
            rows.push(TableRow {
                is_header: false,
                cant_split: true,
                height_twips: Some(800), // 40pt
                height_rule: LineSpacingRule::Exact,
                cells: vec![
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(text_para(&format!("Row{i}")))],
                        ..TableCell::default()
                    },
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(text_para("Data"))],
                        ..TableCell::default()
                    },
                ],
            });
        }

        let mut doc = Document::default();
        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Table(Table {
                fixed_layout: true,
                grid_cols_twips: vec![3000, 3000],
                border_pt: 0.5,
                rows,
                ..Table::default()
            })],
        });

        let mut fonts = FontManager::new_empty();
        let scene = paginate_document_to_scene(&doc, &mut fonts);
        assert!(scene.page_count >= 2, "expected table to span >= 2 pages");

        // Header row repeated on page 2 with diagonal border and cell fill!
        for (p_idx, page) in scene.pages.iter().enumerate().take(2) {
            assert!(
                page.cmds.iter().any(|c| matches!(
                    c,
                    SceneCmd::DrawText(t) if t.text.contains("HeaderDiag")
                )),
                "page {p_idx} missing repeated tblHeader"
            );
            assert!(
                page.cmds.iter().any(|c| matches!(
                    c,
                    SceneCmd::StrokePath {
                        tag: Some(tag),
                        ..
                    } if tag == "tbl-diag-border"
                )),
                "page {p_idx} missing diagonal border"
            );
            assert!(
                page.cmds.iter().any(|c| matches!(
                    c,
                    SceneCmd::FillPath {
                        tag: Some(tag),
                        ..
                    } if tag == "tbl-cell-fill"
                )),
                "page {p_idx} missing cell shading fill"
            );
        }
    }

    #[test]
    fn wrap_tight_polygon_hugs_text_in_pagination() {
        // Floating 100x100pt diamond at column left (0, 0) with wrapTight polygon
        let diamond_shape = DocxShape {
            kind: ShapeKind::Image,
            inline: false,
            width_pt: 100.0,
            height_pt: 100.0,
            x_pt: 0.0,
            y_pt: 0.0,
            rel_h: RelFrom::Column,
            rel_v: RelFrom::Paragraph,
            wrap: WrapMode::Tight,
            wrap_polygon: vec![(10800, 0), (21600, 10800), (10800, 21600), (0, 10800)],
            rid: Some("rIdDiamond".to_string()),
            ..DocxShape::default()
        };
        let long_text = "word ".repeat(140);
        let mut doc = Document::default();
        doc.media.insert(
            "rIdDiamond".to_string(),
            b"\x89PNG\r\n\x1a\nDIAMOND".to_vec(),
        );
        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Paragraph(Paragraph {
                items: vec![
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Shape(Box::new(diamond_shape)),
                    }),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text(long_text),
                    }),
                ],
                ..Paragraph::default()
            })],
        });

        let mut fonts = FontManager::new_empty();
        let layout = paginate_document(&doc, &mut fonts);
        let lines = &layout.pages[0].lines;
        assert!(lines.len() >= 6, "expected >= 6 wrapped lines");
        // Line 0 (near top diamond tip) must start further left than a line near the diamond's equator (~50pt down)
        let first_x = lines[0].x_start_pt;
        let max_x = lines
            .iter()
            .take(8)
            .map(|l| l.x_start_pt)
            .fold(0.0_f64, f64::max);
        assert!(
            first_x + 15.0 < max_x,
            "expected tight wrap near top tip (x={first_x:.1}) to hug closer than equator (max_x={max_x:.1})"
        );
    }

    #[test]
    fn vml_shape_and_tall_cross_page_textbox_splits_gracefully() {
        let mut tb_blocks = Vec::new();
        for i in 1..=65 {
            tb_blocks.push(Block::Paragraph(text_para(&format!("BoxLine{i}"))));
        }
        let tall_tb = DocxShape {
            kind: ShapeKind::RoundRect,
            inline: false,
            width_pt: 220.0,
            height_pt: 900.0,
            x_pt: 20.0,
            y_pt: 0.0,
            fill_color: Some("#FFF9C4".to_string()),
            stroke_color: Some("#1565C0".to_string()),
            stroke_width_pt: 1.0,
            textbox_blocks: tb_blocks,
            ..DocxShape::default()
        };

        let mut doc = Document::default();
        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Paragraph(Paragraph {
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Shape(Box::new(tall_tb)),
                })],
                ..Paragraph::default()
            })],
        });

        let mut fonts = FontManager::new_empty();
        let scene = paginate_document_to_scene(&doc, &mut fonts);
        assert!(
            scene.page_count >= 2,
            "tall textbox must split across >= 2 pages, got {}",
            scene.page_count
        );
        assert!(scene.pages[0].cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawText(t) if t.text.contains("BoxLine1")
        )));
        assert!(scene.pages[1].cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawText(t) if t.text.contains("BoxLine65")
        )));
    }

    #[test]
    fn endnotes_revisions_comments_and_full_color_scene_with_real_image() {
        let mut doc = Document::default();
        // Embed fake PNG header bytes in doc.media
        let png_bytes = b"\x89PNG\r\n\x1a\nFAKEPNG".to_vec();
        doc.media.insert("rIdPhoto1".to_string(), png_bytes.clone());
        doc.endnotes
            .insert(1, vec![text_para("EndnoteDetailsHere")]);
        doc.comments.insert(
            5,
            Comment {
                id: 5,
                author: "Alice".to_string(),
                initials: "AL".to_string(),
                date: "2026-12-29T08:00:00Z".to_string(),
                paragraphs: vec![text_para("Check this clause.")],
            },
        );

        let colored_para = Paragraph {
            items: vec![
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::CommentRangeStart(5),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps {
                        color: Some("E53935".to_string()),
                        bold: Some(true),
                        italic: Some(true),
                        underline: Some("single".to_string()),
                        highlight: Some("yellow".to_string()),
                        ..RunProps::default()
                    },
                    content: RunContent::Text("RedBoldText ".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::CommentRangeEnd(5),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Revision {
                        kind: RevisionKind::Insert,
                        author: "Bob".to_string(),
                        date: "2026-12-29".to_string(),
                        text: "InsertedWord ".to_string(),
                    },
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Revision {
                        kind: RevisionKind::Delete,
                        author: "Bob".to_string(),
                        date: "2026-12-29".to_string(),
                        text: "DeletedWord".to_string(),
                    },
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::EndnoteRef(1),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Drawing(Drawing {
                        inline: true,
                        cx_emu: 1_270_000, // 100pt
                        cy_emu: 635_000,   // 50pt
                        rid: Some("rIdPhoto1".to_string()),
                        ..Drawing::default()
                    }),
                }),
            ],
            ..Paragraph::default()
        };

        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Paragraph(colored_para)],
        });

        let mut fonts = FontManager::new_empty();

        // 1. Default clean final view: InsertedWord kept, DeletedWord hidden, EndnoteDetailsHere emitted
        let clean = paginate_document(&doc, &mut fonts);
        let clean_txt: String = clean.pages[0]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(clean_txt.contains("InsertedWord"));
        assert!(!clean_txt.contains("DeletedWord"));
        assert!(clean_txt.contains("EndnoteDetailsHere"));

        // 2. Full-color ScenePage with show_revisions + show_comments
        let scene = paginate_document_to_scene_with_options(
            &doc,
            &mut fonts,
            DocxPaginationOptions {
                show_revisions: true,
                show_comments: true,
            },
        );
        assert_eq!(scene.media.get("rIdPhoto1"), Some(&png_bytes));
        let cmds = &scene.pages[0].cmds;

        // Real colored bold italic text
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawText(t)
                if t.text.contains("RedBoldText")
                    && t.color == Rgba::rgb(0xE5, 0x39, 0x35)
                    && t.bold
                    && t.italic
        )));
        // Highlight fill + underline stroke
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::FillPath { tag: Some(t), .. } if t == "run-hl"
        )));
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::StrokePath { tag: Some(t), .. } if t == "underline"
        )));
        // Deleted revision visible with strikethrough + red color
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawText(t)
                if t.text.contains("DeletedWord") && t.color == Rgba::rgb(0xC6, 0x28, 0x28)
        )));
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::StrokePath { tag: Some(t), .. } if t == "strike"
        )));
        // Real DrawImage command (NOT a blue placeholder rect)
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawImage { media_key, .. } if media_key == "rIdPhoto1"
        )));
        // Right-margin comment callout card + leader line
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::FillPath { tag: Some(t), .. } if t == "comment-card-bg"
        )));
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::StrokePath { tag: Some(t), .. } if t == "comment-leader"
        )));
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawText(t) if t.text.contains("Alice")
        )));
        // Endnote separator + text
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::StrokePath { tag: Some(t), .. } if t == "endnote-sep"
        )));
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawText(t) if t.text.contains("EndnoteDetailsHere")
        )));
    }

    #[test]
    fn paginate_paragraph_borders_shading_page_borders_and_ruby_annotations() {
        let mut doc = Document::default();

        // Paragraph 0: red header bottom border + hyperlink run
        let p0 = Paragraph {
            ppr: ParaProps {
                borders: ParaBorders {
                    bottom: Some(BorderEdge {
                        style: BorderStyle::Single,
                        width_pt: 3.0,
                        space_pt: 6.0,
                        color: Some("FF0000".to_string()),
                        explicit: true,
                    }),
                    ..ParaBorders::default()
                },
                ..ParaProps::default()
            },
            items: vec![ParaItem::Run(Run {
                rpr: RunProps {
                    color: Some("0563C1".to_string()),
                    underline: Some("single".to_string()),
                    size_half_pt: Some(24),
                    ..RunProps::default()
                },
                content: RunContent::Text("https://office.example.com".to_string()),
            })],
            ..Paragraph::default()
        };

        // Paragraph 1: callout box with 4-sided borders + light blue shading
        let p1 = Paragraph {
            ppr: ParaProps {
                shading_fill: Some("EAF2FA".to_string()),
                borders: ParaBorders {
                    top: Some(BorderEdge {
                        style: BorderStyle::Single,
                        width_pt: 1.0,
                        space_pt: 6.0,
                        color: Some("4F81BD".to_string()),
                        explicit: true,
                    }),
                    left: Some(BorderEdge {
                        style: BorderStyle::Single,
                        width_pt: 3.0,
                        space_pt: 8.0,
                        color: Some("4F81BD".to_string()),
                        explicit: true,
                    }),
                    bottom: Some(BorderEdge {
                        style: BorderStyle::Single,
                        width_pt: 1.0,
                        space_pt: 6.0,
                        color: Some("4F81BD".to_string()),
                        explicit: true,
                    }),
                    right: Some(BorderEdge {
                        style: BorderStyle::Single,
                        width_pt: 1.0,
                        space_pt: 6.0,
                        color: Some("4F81BD".to_string()),
                        explicit: true,
                    }),
                    between: None,
                },
                ..ParaProps::default()
            },
            items: vec![ParaItem::Run(Run {
                rpr: RunProps {
                    size_half_pt: Some(24),
                    ..RunProps::default()
                },
                content: RunContent::Text("Callout Body".to_string()),
            })],
            ..Paragraph::default()
        };

        // Paragraph 2: Ruby annotation ("he tong" above "合同")
        let p2 = Paragraph {
            items: vec![
                ParaItem::Run(Run {
                    rpr: RunProps {
                        size_half_pt: Some(24),
                        ..RunProps::default()
                    },
                    content: RunContent::Text("测试".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps {
                        size_half_pt: Some(24),
                        ..RunProps::default()
                    },
                    content: RunContent::Text("合同".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps {
                        size_half_pt: Some(24),
                        ..RunProps::default()
                    },
                    content: RunContent::Text("生效".to_string()),
                }),
            ],
            rubies: vec![RubyAnnotation {
                base_item_start: 1,
                base_item_end: 2,
                base_text: "合同".to_string(),
                ruby_text: "hé tóng".to_string(),
                rt_font: Some("Arial".to_string()),
                hps_half_pt: 12,
                hps_raise_half_pt: 22,
                hps_base_half_pt: Some(24),
                align: "distributeSpace".to_string(),
                rt_color: None,
            }],
            ..Paragraph::default()
        };

        let pg_edge = BorderEdge {
            style: BorderStyle::Double,
            width_pt: 1.5,
            space_pt: 24.0,
            color: Some("1F497D".to_string()),
            explicit: true,
        };
        let sec = SectionProps {
            page_borders: Some(PageBorders {
                offset_from: PageBorderOffsetFrom::Page,
                top: Some(pg_edge.clone()),
                bottom: Some(pg_edge.clone()),
                left: Some(pg_edge.clone()),
                right: Some(pg_edge),
            }),
            ..SectionProps::default()
        };

        doc.sections.push(Section {
            props: sec,
            blocks: vec![
                Block::Paragraph(p0),
                Block::Paragraph(p1),
                Block::Paragraph(p2),
            ],
        });

        let mut fonts = FontManager::new_empty();
        let layout = paginate_document(&doc, &mut fonts);
        assert_eq!(layout.page_count, 1);
        let scene = layout.pages[0]
            .scene
            .as_ref()
            .expect("LayoutPage should attach compiled ScenePage");
        let cmds = &scene.cmds;

        // 1. Red paragraph bottom border + 4 blue callout borders (total >= 5 para-border strokes)
        let para_borders: Vec<&StrokeStyle> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::StrokePath {
                    stroke,
                    tag: Some(t),
                    ..
                } if t == "para-border" => Some(stroke),
                _ => None,
            })
            .collect();
        assert_eq!(para_borders.len(), 5);
        assert!(
            para_borders
                .iter()
                .any(|s| s.color == Rgba::rgb(0xFF, 0x00, 0x00) && (s.width_pt - 3.0).abs() < 1e-6)
        );
        assert!(
            para_borders
                .iter()
                .any(|s| s.color == Rgba::rgb(0x4F, 0x81, 0xBD) && (s.width_pt - 3.0).abs() < 1e-6)
        );

        // 2. Callout shading fill expanded to border interior
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCmd::FillPath {
                fill: FillStyle::Solid(col),
                tag: Some(t),
                ..
            } if t == "para-shd" && *col == Rgba::rgb(0xEA, 0xF2, 0xFA)
        )));

        // 3. Double page borders emit 8 parallel strokes (2 per side) in #1F497D
        let pg_borders: Vec<&StrokeStyle> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::StrokePath {
                    stroke,
                    tag: Some(t),
                    ..
                } if t == "page-border" => Some(stroke),
                _ => None,
            })
            .collect();
        assert_eq!(pg_borders.len(), 8);
        assert!(
            pg_borders
                .iter()
                .all(|s| s.color == Rgba::rgb(0x1F, 0x49, 0x7D) && (s.width_pt - 1.5).abs() < 1e-6)
        );

        // 4. Ruby annotation ("hé tóng") emitted at 6pt raised above "合同" baseline
        let base_line = layout.pages[0]
            .lines
            .iter()
            .find(|l| l.text.contains("合同"))
            .expect("base ruby text line");
        let rt_cmd = cmds
            .iter()
            .find_map(|c| match c {
                SceneCmd::DrawText(t) if t.text == "hé tóng" => Some(t),
                _ => None,
            })
            .expect("expected ruby DrawText");
        assert!((rt_cmd.size_pt - 6.0).abs() < 1e-6);
        assert!(
            rt_cmd.y_baseline_pt < base_line.y_baseline_pt - 8.0,
            "expected ruby y={} raised above base y={}",
            rt_cmd.y_baseline_pt,
            base_line.y_baseline_pt
        );
    }

    #[test]
    fn title_pg_suppresses_first_page_header_header_pbdr_and_underlined_spaces() {
        let mut fonts = FontManager::new_empty();
        let mut doc = Document::default();
        doc.headers.insert(
            "rIdHdr".to_string(),
            vec![Block::Paragraph(Paragraph {
                ppr: ParaProps {
                    borders: ParaBorders {
                        bottom: Some(BorderEdge {
                            style: BorderStyle::Single,
                            width_pt: 0.75,
                            space_pt: 1.0,
                            color: None,
                            explicit: true,
                        }),
                        ..ParaBorders::default()
                    },
                    ..ParaProps::default()
                },
                ..Paragraph::default()
            })],
        );

        let underlined_rpr = RunProps {
            underline: Some("single".to_string()),
            ..RunProps::default()
        };
        let p1 = Paragraph {
            items: vec![
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("报告人：".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: underlined_rpr,
                    content: RunContent::Text("        ".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Break(BreakKind::Page),
                }),
            ],
            ..Paragraph::default()
        };
        let p2 = text_para("Page 2 Body");

        doc.sections.push(Section {
            props: SectionProps {
                header_rid: Some("rIdHdr".to_string()),
                title_pg: true,
                ..SectionProps::default()
            },
            blocks: vec![Block::Paragraph(p1), Block::Paragraph(p2)],
        });

        let scene = paginate_document_to_scene(&doc, &mut fonts);
        assert_eq!(scene.pages.len(), 2);

        // Page 1 has titlePg without header_first_rid -> NO header para-border on Page 1
        let p1_para_borders = scene.pages[0]
            .cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "para-border"),
            )
            .count();
        assert_eq!(
            p1_para_borders, 0,
            "titlePg should suppress default header on page 1"
        );

        // Page 1 underlined trailing spaces MUST emit an underline stroke!
        let p1_underlines = scene.pages[0]
            .cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "underline"))
            .count();
        assert!(
            p1_underlines >= 1,
            "underlined spaces must emit underline stroke"
        );

        // Page 2 uses default header -> empty header paragraph bottom border MUST emit!
        let p2_para_borders = scene.pages[1]
            .cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "para-border"),
            )
            .count();
        assert_eq!(
            p2_para_borders, 1,
            "default header bottom pBdr must emit on page 2"
        );
    }

    #[test]
    fn roman_restarted_page_numbers_even_odd_headers_and_continuous_section_carry_over() {
        let mut fonts = FontManager::new_empty();
        let mut doc = Document::default();
        doc.settings.even_and_odd_headers = true;

        doc.headers.insert(
            "rIdHOdd".to_string(),
            vec![Block::Paragraph(text_para("ODD-HDR"))],
        );
        doc.headers.insert(
            "rIdHEven".to_string(),
            vec![Block::Paragraph(text_para("EVEN-HDR"))],
        );
        doc.footers.insert(
            "rIdFtr".to_string(),
            vec![Block::Paragraph(Paragraph {
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Field {
                        instruction: "PAGE".to_string(),
                        cached_text: "?".to_string(),
                    },
                })],
                ..Paragraph::default()
            })],
        );

        // Section 0: Cover (page 1)
        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Paragraph(text_para("Cover"))],
        });
        // Section 1: Roman front-matter restarted at I, 2 pages (I = odd, II = even)
        doc.sections.push(Section {
            props: SectionProps {
                pg_num_fmt: Some("upperRoman".to_string()),
                pg_num_start: Some(1),
                header_rid: Some("rIdHOdd".to_string()),
                header_even_rid: Some("rIdHEven".to_string()),
                footer_rid: Some("rIdFtr".to_string()),
                footer_even_rid: Some("rIdFtr".to_string()),
                ..SectionProps::default()
            },
            blocks: vec![
                Block::Paragraph(Paragraph {
                    items: vec![
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Text("Abstract".to_string()),
                        }),
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Break(BreakKind::Page),
                        }),
                    ],
                    ..Paragraph::default()
                }),
                Block::Paragraph(text_para("TOC")),
            ],
        });
        // Section 2: Continuous section stays on the TOC page, then breaks to Chapter 1 = page 1!
        doc.sections.push(Section {
            props: SectionProps {
                sect_type: SectionBreakType::Continuous,
                pg_num_start: Some(0),
                header_rid: Some("rIdHOdd".to_string()),
                header_even_rid: Some("rIdHEven".to_string()),
                footer_rid: Some("rIdFtr".to_string()),
                footer_even_rid: Some("rIdFtr".to_string()),
                ..SectionProps::default()
            },
            blocks: vec![
                Block::Paragraph(Paragraph {
                    items: vec![
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Text("TOC Footer Note".to_string()),
                        }),
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Break(BreakKind::Page),
                        }),
                    ],
                    ..Paragraph::default()
                }),
                Block::Paragraph(text_para("Chapter 1")),
            ],
        });

        let layout = paginate_document(&doc, &mut fonts);
        // 4 pages total (Cover, Abstract [I], TOC + TOC Footer Note [II], Chapter 1 [1])
        assert_eq!(layout.page_count, 4);

        let p2_text: String = layout.pages[1]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("|");
        assert!(
            p2_text.contains("ODD-HDR"),
            "page I should use odd header: {p2_text}"
        );
        assert!(
            p2_text.contains("|I") || p2_text.ends_with("I"),
            "page I footer expected: {p2_text}"
        );

        let p3_text: String = layout.pages[2]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("|");
        assert!(
            p3_text.contains("EVEN-HDR"),
            "page II should use even header: {p3_text}"
        );
        assert!(
            p3_text.contains("Footer"),
            "continuous section must share TOC page: {p3_text}"
        );
        assert!(p3_text.contains("II"), "page II footer expected: {p3_text}");

        let p4_text: String = layout.pages[3]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("|");
        assert!(
            p4_text.contains("Chapter"),
            "chapter 1 on page 4: {p4_text}"
        );
        assert!(
            p4_text.contains("ODD-HDR"),
            "restarted page 1 should use odd header: {p4_text}"
        );
        assert!(
            p4_text.contains("|1") || p4_text.ends_with("1"),
            "restarted Arabic page 1 expected: {p4_text}"
        );
    }

    #[test]
    fn styleref_localized_heading_alias_and_n_switch_list_label() {
        let mut fonts = FontManager::new_empty();
        let mut doc = Document::default();
        doc.styles.styles.insert(
            "1".to_string(),
            StyleDef {
                id: "1".to_string(),
                name: Some("heading 1".to_string()),
                kind: StyleKind::Paragraph,
                ppr: ParaProps {
                    num_id: Some(1),
                    ilvl: Some(0),
                    ..ParaProps::default()
                },
                ..StyleDef::default()
            },
        );
        doc.numbering.num_to_abstract.insert(1, 0);
        let mut lvls = HashMap::new();
        lvls.insert(
            0,
            NumLevel {
                ilvl: 0,
                start: 1,
                num_fmt: "chineseCountingThousand".to_string(),
                lvl_text: "第%1章".to_string(),
                is_lgl: false,
                indent_left_twips: None,
                indent_hanging_twips: None,
            },
        );
        doc.numbering.abstract_nums.insert(0, lvls);
        doc.headers.insert(
            "rIdH".to_string(),
            vec![Block::Paragraph(Paragraph {
                items: vec![
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Field {
                            instruction: r#"STYLEREF "标题 1" \n \* MERGEFORMAT"#.to_string(),
                            cached_text: "STALE_NUM".to_string(),
                        },
                    }),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text(" ".to_string()),
                    }),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Field {
                            instruction: r#"STYLEREF "标题 1" \* MERGEFORMAT"#.to_string(),
                            cached_text: "STALE_TXT".to_string(),
                        },
                    }),
                ],
                ..Paragraph::default()
            })],
        );
        doc.sections.push(Section {
            props: SectionProps {
                header_rid: Some("rIdH".to_string()),
                ..SectionProps::default()
            },
            blocks: vec![Block::Paragraph(Paragraph {
                ppr: ParaProps {
                    style_id: Some("1".to_string()),
                    ..ParaProps::default()
                },
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("研究背景".to_string()),
                })],
                ..Paragraph::default()
            })],
        });

        let layout = paginate_document(&doc, &mut fonts);
        assert_eq!(layout.page_count, 1);
        let p1_text: String = layout.pages[0]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("|");
        assert!(
            p1_text.contains("第一章") && p1_text.contains("研究背景"),
            "STYLEREF should resolve localized 标题 1 label and text: {p1_text}"
        );
        assert!(
            !p1_text.contains("STALE"),
            "STYLEREF must not fall back to stale cached text: {p1_text}"
        );
    }

    #[test]
    fn para_props_merges_tabs_overrides_left_chars_and_preserves_negative_hanging_indent() {
        let mut fonts = FontManager::new_empty();
        let mut doc = Document::default();
        doc.styles.styles.insert(
            "TOC1".to_string(),
            StyleDef {
                id: "TOC1".to_string(),
                name: Some("toc 1".to_string()),
                kind: StyleKind::Paragraph,
                ppr: ParaProps {
                    indent_left_chars: Some(170),
                    indent_left_twips: Some(395),
                    tabs: vec![TabStop {
                        kind: TabKind::Right,
                        pos_twips: 8200,
                        leader: TabLeader::Dot,
                    }],
                    ..ParaProps::default()
                },
                ..StyleDef::default()
            },
        );
        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![
                // Direct left="948" must clear inherited leftChars="170", and direct left-tab must
                // merge with (not wipe out) TOC1's 8948 right dot-leader tab!
                Block::Paragraph(Paragraph {
                    ppr: ParaProps {
                        style_id: Some("TOC1".to_string()),
                        indent_left_twips: Some(948),
                        indent_hanging_twips: Some(540),
                        tabs: vec![TabStop {
                            kind: TabKind::Left,
                            pos_twips: 1560,
                            leader: TabLeader::None,
                        }],
                        ..ParaProps::default()
                    },
                    items: vec![
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Text("1.1".to_string()),
                        }),
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Tab,
                        }),
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Text("Title".to_string()),
                        }),
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Tab,
                        }),
                        ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Text("7".to_string()),
                        }),
                    ],
                    ..Paragraph::default()
                }),
                // Negative outdent (hanging > left) must NOT wrap off the right edge of the page!
                Block::Paragraph(Paragraph {
                    ppr: ParaProps {
                        indent_left_twips: Some(200),
                        indent_hanging_twips: Some(400),
                        ..ParaProps::default()
                    },
                    items: vec![ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("Outdent".to_string()),
                    })],
                    ..Paragraph::default()
                }),
            ],
        });

        let layout = paginate_document(&doc, &mut fonts);
        assert_eq!(layout.page_count, 1);
        assert_eq!(layout.pages[0].lines.len(), 2);
        let l0 = &layout.pages[0].lines[0];
        assert!(
            l0.text.contains("...") && l0.text.ends_with('7'),
            "inherited right dot-leader tab must be preserved: {}",
            l0.text
        );
        assert!(
            l0.x_start_pt < 150.0,
            "TOC line must stay near left margin, got {}",
            l0.x_start_pt
        );
        let l1 = &layout.pages[0].lines[1];
        assert!(
            l1.x_start_pt < 100.0,
            "outdented line must not wrap right by col_width, got {}",
            l1.x_start_pt
        );
    }

    #[test]
    fn emits_omml_math_rules_in_table_scene_and_resets_seq_on_heading_s_switch() {
        let mut fonts = FontManager::new_empty();
        let mut doc = Document::default();
        doc.styles.styles.insert(
            "Heading1".to_string(),
            StyleDef {
                id: "Heading1".to_string(),
                name: Some("heading 1".to_string()),
                kind: StyleKind::Paragraph,
                ppr: ParaProps {
                    outline_lvl: Some(0),
                    ..ParaProps::default()
                },
                ..StyleDef::default()
            },
        );
        let h1 = |title: &str| {
            Block::Paragraph(Paragraph {
                ppr: ParaProps {
                    style_id: Some("Heading1".to_string()),
                    ..ParaProps::default()
                },
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text(title.to_string()),
                })],
                ..Paragraph::default()
            })
        };
        let fig_seq = || {
            Block::Paragraph(Paragraph {
                items: vec![
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Text("FIG=".to_string()),
                    }),
                    ParaItem::Run(Run {
                        rpr: RunProps::default(),
                        content: RunContent::Field {
                            instruction: r#"SEQ 图 \* ARABIC \S 1"#.to_string(),
                            cached_text: "99".to_string(),
                        },
                    }),
                ],
                ..Paragraph::default()
            })
        };
        let eq_tbl = Block::Table(Table {
            grid_cols_twips: vec![4000, 1000],
            rows: vec![TableRow {
                cells: vec![
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(Paragraph {
                            items: vec![ParaItem::Math(OmmlNode::Frac {
                                num: Box::new(OmmlNode::Run("x".to_string())),
                                den: Box::new(OmmlNode::Run("2".to_string())),
                            })],
                            ..Paragraph::default()
                        })],
                        ..TableCell::default()
                    },
                    TableCell {
                        grid_span: 1,
                        blocks: vec![Block::Paragraph(text_para("(1.1)"))],
                        ..TableCell::default()
                    },
                ],
                ..TableRow::default()
            }],
            ..Table::default()
        });
        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![
                h1("Ch1"),
                fig_seq(),
                fig_seq(),
                h1("Ch2"),
                fig_seq(),
                eq_tbl,
            ],
        });

        let (layout, scene) =
            paginate_core(&doc, &mut fonts, DocxPaginationOptions::default(), true);
        let texts: Vec<&str> = layout.pages[0]
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        // Ch1 -> FIG=1, FIG=2; Ch2 -> resets to FIG=1!
        let figs: Vec<&str> = texts
            .iter()
            .copied()
            .filter(|t| t.starts_with("FIG="))
            .collect();
        assert_eq!(figs, vec!["FIG=1", "FIG=2", "FIG=1"]);

        let scene = scene.expect("scene");
        let math_rules = scene.pages[0]
            .cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "math-rule"))
            .count();
        assert!(
            math_rules >= 1,
            "OMML fraction bar inside table cell must emit math-rule StrokePath in ScenePage"
        );
    }

    #[test]
    fn renders_docx_embedded_chart_chartex_and_smartart_to_vector_scene() {
        let mut fonts = FontManager::new_empty();
        let mut doc = Document::default();

        // 1. Classic OOXML column chart
        doc.chart_xmls.insert(
            "rIdChart1".to_string(),
            br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
              <c:chart><c:plotArea><c:barChart><c:barDir val="col"/>
                <c:ser><c:idx val="0"/><c:order val="0"/>
                  <c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strLit></c:cat>
                  <c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>120</c:v></c:pt><c:pt idx="1"><c:v>260</c:v></c:pt></c:numLit></c:val>
                </c:ser>
              </c:barChart></c:plotArea></c:chart>
            </c:chartSpace>"#
                .to_vec(),
        );

        // 2. Office 2016+ ChartEx Waterfall
        doc.chart_xmls.insert(
            "rIdChartEx1".to_string(),
            br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
              <cx:chartData><cx:data id="0">
                <cx:strDim type="cat"><cx:lvl ptCount="3"><cx:pt idx="0">Base</cx:pt><cx:pt idx="1">Gain</cx:pt><cx:pt idx="2">Total</cx:pt></cx:lvl></cx:strDim>
                <cx:numDim type="val"><cx:lvl ptCount="3"><cx:pt idx="0">100</cx:pt><cx:pt idx="1">40</cx:pt><cx:pt idx="2">140</cx:pt></cx:lvl></cx:numDim>
              </cx:data></cx:chartData>
              <cx:chart><cx:plotArea><cx:plotAreaRegion>
                <cx:series layoutId="waterfall"><cx:dataId val="0"/><cx:layoutPr><cx:subtotals><cx:idx val="0"/><cx:idx val="2"/></cx:subtotals></cx:layoutPr></cx:series>
              </cx:plotAreaRegion></cx:plotArea></cx:chart>
            </cx:chartSpace>"#
                .to_vec(),
        );

        // 3. SmartArt shapes
        doc.smartart_drawings.insert(
            "rIdSmartArt1".to_string(),
            vec![
                SmartArtShape {
                    x_pt: 0.0,
                    y_pt: 0.0,
                    w_pt: 100.0,
                    h_pt: 50.0,
                    prst: "roundRect".to_string(),
                    fill_hex: Some("4472C4".to_string()),
                    stroke_hex: Some("FFFFFF".to_string()),
                    stroke_width_pt: 1.0,
                    text: "Design".to_string(),
                    text_color_hex: Some("FFFFFF".to_string()),
                    font_size_pt: 11.0,
                    bold: true,
                },
                SmartArtShape {
                    x_pt: 130.0,
                    y_pt: 0.0,
                    w_pt: 100.0,
                    h_pt: 50.0,
                    prst: "chevron".to_string(),
                    fill_hex: Some("10B981".to_string()),
                    stroke_hex: None,
                    stroke_width_pt: 0.0,
                    text: "Deploy".to_string(),
                    text_color_hex: Some("FFFFFF".to_string()),
                    font_size_pt: 11.0,
                    bold: true,
                },
            ],
        );

        let make_drw_para = |rid: &str| {
            Block::Paragraph(Paragraph {
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Drawing(Drawing {
                        inline: true,
                        cx_emu: 4_572_000, // 360 pt
                        cy_emu: 2_286_000, // 180 pt
                        rid: Some(rid.to_string()),
                        ..Drawing::default()
                    }),
                })],
                ..Paragraph::default()
            })
        };

        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![
                make_drw_para("rIdChart1"),
                make_drw_para("rIdChartEx1"),
                make_drw_para("rIdSmartArt1"),
            ],
        });

        let (_layout, scene) =
            paginate_core(&doc, &mut fonts, DocxPaginationOptions::default(), true);
        let scene = scene.expect("scene");
        let cmds = &scene.pages[0].cmds;

        let col_bars = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_col"))
            .count();
        let wf_bars = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_waterfall_bar"))
            .count();
        let sa_shapes = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "docx_smartart_shape"))
            .count();
        let sa_has_design = cmds
            .iter()
            .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "Design"));
        let raw_imgs = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::DrawImage { .. }))
            .count();

        assert_eq!(col_bars, 2, "DOCX classic column chart bars must render");
        assert_eq!(wf_bars, 3, "DOCX ChartEx waterfall bars must render");
        assert_eq!(sa_shapes, 2, "DOCX SmartArt shapes must render");
        assert!(sa_has_design, "DOCX SmartArt label text must render");
        assert_eq!(
            raw_imgs, 0,
            "Charts & SmartArt must render as vector SceneCmds, not broken DrawImage"
        );
    }

    #[test]
    fn renders_docx_wpg_group_187_preset_shapes_and_arrow_connectors() {
        let mut fonts = FontManager::new_empty();
        let mut doc = Document::default();

        // Grouped flowchart: Star5 node + Arrow connector + Decision diamond with textbox
        let group = DocxShape {
            kind: ShapeKind::Custom,
            inline: true,
            width_pt: 300.0,
            height_pt: 100.0,
            children: vec![
                DocxShape {
                    kind: ShapeKind::Rect,
                    x_pt: 0.0,
                    y_pt: 10.0,
                    width_pt: 80.0,
                    height_pt: 80.0,
                    prst_geom: Some("star5".to_string()),
                    fill_color: Some("4472C4".to_string()),
                    stroke_color: Some("1E293B".to_string()),
                    stroke_width_pt: 1.0,
                    textbox_blocks: vec![Block::Paragraph(text_para("Start"))],
                    ..DocxShape::default()
                },
                DocxShape {
                    kind: ShapeKind::Line,
                    x_pt: 85.0,
                    y_pt: 50.0,
                    width_pt: 70.0,
                    height_pt: 1.0,
                    prst_geom: Some("straightConnector1".to_string()),
                    stroke_color: Some("1E293B".to_string()),
                    stroke_width_pt: 1.5,
                    tail_end: Some("triangle".to_string()),
                    ..DocxShape::default()
                },
                DocxShape {
                    kind: ShapeKind::Rect,
                    x_pt: 160.0,
                    y_pt: 10.0,
                    width_pt: 110.0,
                    height_pt: 80.0,
                    prst_geom: Some("flowChartDecision".to_string()),
                    fill_color: Some("10B981".to_string()),
                    stroke_color: Some("064E3B".to_string()),
                    stroke_width_pt: 1.0,
                    textbox_blocks: vec![Block::Paragraph(text_para("Check"))],
                    ..DocxShape::default()
                },
            ],
            ..DocxShape::default()
        };

        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Paragraph(Paragraph {
                items: vec![ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Shape(Box::new(group)),
                })],
                ..Paragraph::default()
            })],
        });

        let (_layout, scene) =
            paginate_core(&doc, &mut fonts, DocxPaginationOptions::default(), true);
        let cmds = &scene.expect("scene").pages[0].cmds;

        let fills = cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "vml-shape-fill"),
            )
            .count();
        let strokes = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "vml-shape-stroke"))
            .count();
        let arrows = cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "vml-shape-arrow"),
            )
            .count();
        let has_start = cmds
            .iter()
            .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "Start"));
        let has_check = cmds
            .iter()
            .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "Check"));

        assert_eq!(fills, 2, "star5 + flowChartDecision must emit filled paths");
        assert_eq!(strokes, 3, "all 3 grouped shapes must emit strokes");
        assert_eq!(
            arrows, 1,
            "straightConnector1 tailEnd=triangle must emit arrow head"
        );
        assert!(
            has_start && has_check,
            "grouped shape textbox labels must render"
        );
    }

    #[test]
    fn renders_docx_header_vml_watermark_header_logo_and_vertical_table_and_textbox() {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            // Minimal 1x1 PNG header logo
            let tiny_png: &[u8] = &[
                0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
                0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
                0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
                0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
                0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
            ];

            zip.start_file("word/_rels/document.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdHdr" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("word/_rels/header1.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/logo.png"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("word/media/logo.png", opts).unwrap();
            zip.write_all(tiny_png).unwrap();

            // Header containing BOTH a diagonal VML WordArt watermark and a header logo image
            zip.start_file("word/header1.xml", opts).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:v="urn:schemas-microsoft-com:vml">
  <w:p>
    <w:r>
      <w:pict>
        <v:shape id="PowerPlusWaterMarkObject1"
                 style="position:absolute;width:420pt;height:110pt;rotation:315;z-index:-251654144;mso-position-horizontal:center;mso-position-horizontal-relative:margin;mso-position-vertical:center;mso-position-vertical-relative:margin"
                 fillcolor="silver" stroked="f">
          <v:fill opacity=".5"/>
          <v:textpath style="font-family:&quot;SimSun&quot;;font-size:1pt" string="内部机密"/>
        </v:shape>
      </w:pict>
    </w:r>
    <w:r>
      <w:pict>
        <v:shape id="Logo" style="position:absolute;width:40pt;height:20pt;margin-left:0pt;margin-top:0pt">
          <v:imagedata r:id="rId1"/>
        </v:shape>
      </w:pict>
    </w:r>
  </w:p>
</w:hdr>"#
                    .as_bytes(),
            )
            .unwrap();

            // Body with vertical table cells (tbRl CJK + btLr Latin) & eaVert vertical DrawingML textbox
            zip.start_file("word/document.xml", opts).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
  <w:body>
    <w:p><w:r><w:t>主体段落</w:t></w:r></w:p>
    <w:tbl>
      <w:tblGrid><w:gridCol w:w="1200"/><w:gridCol w:w="1200"/></w:tblGrid>
      <w:tr>
        <w:tc>
          <w:tcPr><w:textDirection w:val="tbRl"/></w:tcPr>
          <w:p><w:r><w:t>竖排公文</w:t></w:r></w:p>
        </w:tc>
        <w:tc>
          <w:tcPr><w:textDirection w:val="btLr"/></w:tcPr>
          <w:p><w:r><w:t>KPI</w:t></w:r></w:p>
        </w:tc>
      </w:tr>
    </w:tbl>
    <w:p>
      <w:r>
        <w:drawing>
          <wp:inline>
            <wp:extent cx="914400" cy="1828800"/>
            <a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
              <wps:wsp>
                <wps:spPr><a:prstGeom prst="rect"/></wps:spPr>
                <wps:txbx><w:txbxContent><w:p><w:r><w:t>侧栏</w:t></w:r></w:p></w:txbxContent></wps:txbx>
                <wps:bodyPr vert="eaVert"/>
              </wps:wsp>
            </a:graphicData></a:graphic>
          </wp:inline>
        </w:drawing>
      </w:r>
    </w:p>
    <w:sectPr><w:headerReference w:type="default" r:id="rIdHdr"/></w:sectPr>
  </w:body>
</w:document>"#
                    .as_bytes(),
            )
            .unwrap();
            zip.finish().unwrap();
        }

        let doc = oxpage_docx::parse_docx_bytes(&cursor.into_inner()).expect("parse docx");
        assert!(
            doc.media.contains_key("rIdHdr:rId1"),
            "header local .rels image must be namespaced into doc.media"
        );

        let mut fonts = FontManager::new();
        let (_layout, scene) =
            paginate_core(&doc, &mut fonts, DocxPaginationOptions::default(), true);
        let cmds = &scene.expect("scene").pages[0].cmds;

        // 1. Diagonal translucent watermark emitted BEFORE body text
        let wm_pos = cmds.iter().position(|c| {
            matches!(
                c,
                SceneCmd::DrawText(t)
                    if t.text == "内部机密"
                        && t.color.a < 200
                        && t.transform != Affine2D::identity()
            )
        });
        let body_pos = cmds
            .iter()
            .position(|c| matches!(c, SceneCmd::DrawText(t) if t.text.contains('主')));
        assert!(
            wm_pos.is_some() && body_pos.is_some() && wm_pos < body_pos,
            "watermark must render translucent & rotated behind body text"
        );

        // 2. Header logo DrawImage emitted with namespaced media key
        assert!(
            cmds.iter().any(|c| matches!(
                c,
                SceneCmd::DrawImage { media_key, .. } if media_key == "rIdHdr:rId1"
            )),
            "header logo image must render"
        );

        // 3. Vertical tbRl CJK cell characters stack vertically (increasing y_baseline_pt)
        let v_ys: Vec<f64> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::DrawText(t) if matches!(t.text.as_str(), "竖" | "排" | "公" | "文") => {
                    Some(t.y_baseline_pt)
                }
                _ => None,
            })
            .collect();
        assert_eq!(v_ys.len(), 4);
        assert!(
            v_ys[0] < v_ys[1] && v_ys[1] < v_ys[2] && v_ys[2] < v_ys[3],
            "tbRl vertical table cell characters must flow top-to-bottom: {v_ys:?}"
        );

        // 4. Vertical btLr rotated cell glyphs carry non-identity -90° affine transform
        let rotated_kpi = cmds.iter().any(|c| {
            matches!(
                c,
                SceneCmd::DrawText(t) if t.text == "K" && t.transform != Affine2D::identity()
            )
        });
        assert!(
            rotated_kpi,
            "btLr cell text must have -90° rotation transform"
        );

        // 5. eaVert textbox glyphs stack vertically
        let tb_ys: Vec<f64> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::DrawText(t) if matches!(t.text.as_str(), "侧" | "栏") => {
                    Some(t.y_baseline_pt)
                }
                _ => None,
            })
            .collect();
        assert_eq!(tb_ys.len(), 2);
        assert!(
            tb_ys[0] < tb_ys[1],
            "eaVert vertical textbox characters must flow top-to-bottom: {tb_ys:?}"
        );
    }

    #[test]
    fn test_streaming_pagination_early_stop_first_page() {
        let mut body = String::from(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
        );
        for i in 0..240 {
            body.push_str(&format!(
                "<w:p><w:r><w:t>Streaming paragraph #{i}: fast progressive layout verification line.</w:t></w:r></w:p>"
            ));
        }
        body.push_str("</w:body></w:document>");

        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            use std::io::Write;
            let mut z = zip::ZipWriter::new(&mut cursor);
            z.start_file(
                "word/document.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .expect("zip start");
            z.write_all(body.as_bytes()).expect("zip write");
            z.finish().expect("zip finish");
        }
        let doc = oxpage_docx::parse_docx_bytes(&cursor.into_inner()).expect("parse doc");
        let mut fonts = FontManager::new_empty();

        // Full pagination produces multiple pages
        let full = paginate_document(&doc, &mut fonts);
        assert!(
            full.page_count >= 4,
            "expected multi-page document, got {} pages",
            full.page_count
        );

        // Streaming early-stop after Page 1 emits exactly 1 page matching Page 1 of full layout
        let mut streamed_indices = Vec::new();
        let emitted = paginate_document_streaming(
            &doc,
            &mut fonts,
            DocxPaginationOptions::default(),
            |page| {
                streamed_indices.push(page.page_index);
                std::ops::ControlFlow::Break(())
            },
        );
        assert_eq!(emitted, 1);
        assert_eq!(streamed_indices, vec![0]);

        // paginate_document_first_n(2) stops at exactly 2 pages
        let first_two = paginate_document_first_n(&doc, &mut fonts, 2);
        assert_eq!(first_two.page_count, 2);
        assert_eq!(first_two.pages.len(), 2);
        assert_eq!(first_two.pages[0].line_count, full.pages[0].line_count);
    }

    #[test]
    fn renders_anchor_align_right_margin_vanish_and_hidden_vml_watermark_correctly() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"
            xmlns:v="urn:schemas-microsoft-com:vml">
  <w:body>
    <w:p>
      <w:r><w:t>Visible Title</w:t></w:r>
      <w:r><w:rPr><w:vanish/></w:rPr><w:t>SecretVanishText</w:t></w:r>
      <w:r>
        <w:drawing>
          <wp:anchor behindDoc="0" distT="0" distB="0" distL="0" distR="0">
            <wp:positionH relativeFrom="margin"><wp:align>right</wp:align></wp:positionH>
            <wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV>
            <wp:extent cx="914400" cy="457200"/>
            <wp:wrapNone/>
            <a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdImg1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic>
          </wp:anchor>
        </w:drawing>
      </w:r>
    </w:p>
    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>
      <w:headerReference w:type="default" r:id="rIdHdr1"/>
    </w:sectPr>
  </w:body>
</w:document>"#;

        let hdr_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:v="urn:schemas-microsoft-com:vml">
  <w:p>
    <w:r>
      <w:pict>
        <v:shape id="HiddenNoise" style="position:absolute;visibility:hidden;width:120pt;height:40pt">
          <v:textpath string="HIDDEN_SHOULD_NOT_APPEAR"/>
        </v:shape>
        <v:shape id="SubpixelTrackingImg" style="position:absolute;margin-left:351pt;margin-top:8pt;width:0.75pt;height:0.75pt" filled="f" stroked="f">
          <v:imagedata r:id="rIdImg1"/>
        </v:shape>
        <v:shape id="UnfilledMicroWordArt" style="width:0.89pt;height:0.85pt" filled="f" stroked="f">
          <v:textpath string="UNFILLED_MICRO_WM"/>
        </v:shape>
        <v:shape id="TinyMicroWordArt" style="position:absolute;width:2.85pt;height:2.85pt;rotation:315" filled="t" stroked="f">
          <v:fill opacity="0.5"/>
          <v:textpath string="TINY_MICRO_WM"/>
        </v:shape>
        <v:shape id="CenteredWatermark" style="width:300pt;height:60pt;rotation:315">
          <v:fill opacity=".35"/>
          <v:textpath string="CENTERED_WM"/>
        </v:shape>
      </w:pict>
    </w:r>
  </w:p>
</w:hdr>"#;

        let rels_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdHdr1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
  <Relationship Id="rIdImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/barcode.png"/>
</Relationships>"#;

        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            use std::io::Write;
            let mut z = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("word/document.xml", opts).expect("doc");
            z.write_all(doc_xml.as_bytes()).expect("write doc");
            z.start_file("word/header1.xml", opts).expect("hdr");
            z.write_all(hdr_xml.as_bytes()).expect("write hdr");
            z.start_file("word/_rels/document.xml.rels", opts)
                .expect("rels");
            z.write_all(rels_xml.as_bytes()).expect("write rels");
            z.start_file("word/media/barcode.png", opts).expect("img");
            z.write_all(&[0x89, b'P', b'N', b'G']).expect("write img");
            z.finish().expect("finish");
        }

        let doc = oxpage_docx::parse_docx_bytes(&cursor.into_inner()).expect("parse docx");
        let mut fonts = FontManager::new_empty();
        let scene_doc = paginate_document_to_scene(&doc, &mut fonts);
        let scene = &scene_doc.pages[0];

        let all_texts: Vec<(&str, f64)> = scene
            .cmds
            .iter()
            .filter_map(|cmd| match cmd {
                SceneCmd::DrawText(t) => Some((t.text.as_str(), t.x_pt)),
                _ => None,
            })
            .collect();

        // 1. Visible title rendered; <w:vanish/> run and visibility:hidden VML watermark omitted
        let joined_text: String = all_texts.iter().map(|(t, _)| *t).collect();
        assert!(
            joined_text.contains("Visible") && joined_text.contains("Title"),
            "expected visible title in scene texts, got: {all_texts:?}"
        );
        assert!(
            !joined_text.contains("SecretVanishText"),
            "<w:vanish/> text must be omitted: {all_texts:?}"
        );
        assert!(
            !joined_text.contains("HIDDEN_SHOULD_NOT_APPEAR"),
            "visibility:hidden VML shape must be omitted: {all_texts:?}"
        );
        assert!(
            !joined_text.contains("UNFILLED_MICRO_WM"),
            "filled=f stroked=f VML WordArt must be omitted: {all_texts:?}"
        );
        assert!(
            !joined_text.contains("TINY_MICRO_WM"),
            "sub-4pt micro WordArt must not be inflated: {all_texts:?}"
        );
        let emitted_img_count = scene
            .cmds
            .iter()
            .filter(|cmd| matches!(cmd, SceneCmd::DrawImage { .. }))
            .count();
        assert_eq!(
            emitted_img_count, 1,
            "sub-pixel 0.75pt tracking image must be omitted; only right-aligned anchor image should emit"
        );

        // 2. Watermark without position:absolute still floats centered on page (x_pt > 100pt, never clipped left)
        let wm = all_texts
            .iter()
            .find(|(t, _)| t.contains("CENTERED_WM"))
            .expect("centered watermark present");
        assert!(
            wm.1 > 100.0,
            "watermark should center inside margins, not clip left: x_pt={}",
            wm.1
        );

        // 3. <wp:anchor><wp:positionH relativeFrom="margin"><wp:align>right</wp:align>
        //    Page width = 595.3pt, ml = 72pt, mr = 72pt, cw = 451.3pt, img w = 72pt => x0 ≈ 451.3pt
        let img_bbox = scene
            .cmds
            .iter()
            .find_map(|cmd| match cmd {
                SceneCmd::DrawImage {
                    media_key, bbox_pt, ..
                } if media_key == "rIdImg1" => Some(*bbox_pt),
                _ => None,
            })
            .expect("right-aligned anchor image emitted");
        assert!(
            img_bbox[0] > 420.0 && img_bbox[2] <= 525.0,
            "right-aligned floating image must align to right margin, got bbox={img_bbox:?}"
        );
    }

    #[test]
    fn regression_streaming_early_stop_single_long_paragraph_no_hang() {
        let mut items = Vec::with_capacity(400);
        for i in 0..200 {
            items.push(ParaItem::Run(Run {
                rpr: RunProps::default(),
                content: RunContent::Text(format!("Line {i}")),
            }));
            items.push(ParaItem::Run(Run {
                rpr: RunProps::default(),
                content: RunContent::Break(BreakKind::Line),
            }));
        }
        let mut doc = Document::default();
        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Paragraph(Paragraph {
                items,
                ..Paragraph::default()
            })],
        });
        let mut fonts = FontManager::new_empty();
        let layout = paginate_document_first_n(&doc, &mut fonts, 1);
        assert_eq!(layout.page_count, 1);
        assert!(!layout.pages[0].lines.is_empty());
    }

    #[test]
    fn regression_page_break_before_moves_float_and_preserves_4side_crop_flip_and_links() {
        let mut doc = Document::default();
        doc.hyperlinks
            .insert("rIdLink1".to_string(), "https://oxpage.cc".to_string());
        doc.media.insert(
            "rIdImgCrop".to_string(),
            vec![
                0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
                0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
                0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
                0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
                0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
            ],
        );

        let p1 = Paragraph {
            items: vec![
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("Visit ".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps {
                        hyperlink_rid: Some("rIdLink1".to_string()),
                        ..RunProps::default()
                    },
                    content: RunContent::Text("oxpage".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text(" and oxpage again.".to_string()),
                }),
            ],
            ..Paragraph::default()
        };

        let p2 = Paragraph {
            ppr: ParaProps {
                page_break_before: Some(true),
                ..ParaProps::default()
            },
            bookmarks: vec!["SecTwoAnchor".to_string()],
            items: vec![
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Drawing(Drawing {
                        inline: false,
                        cx_emu: 914_400,
                        cy_emu: 914_400,
                        crop_left: 0.1,
                        crop_top: 0.2,
                        crop_right: 0.15,
                        crop_bottom: 0.25,
                        flip_h: true,
                        flip_v: false,
                        rid: Some("rIdImgCrop".to_string()),
                        rel_h: RelFrom::Margin,
                        rel_v: RelFrom::Paragraph,
                        wrap: WrapMode::Square,
                        ..Drawing::default()
                    }),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("Second page text".to_string()),
                }),
            ],
            ..Paragraph::default()
        };

        doc.sections.push(Section {
            props: SectionProps::default(),
            blocks: vec![Block::Paragraph(p1), Block::Paragraph(p2)],
        });

        let mut fonts = FontManager::new_empty();
        let scene_doc = paginate_document_to_scene(&doc, &mut fonts);
        assert_eq!(scene_doc.pages.len(), 2);

        // Page 1 must NOT have the page-2 floating image, and must have exactly one LinkAnnotation
        assert!(
            !scene_doc.pages[0]
                .cmds
                .iter()
                .any(|c| matches!(c, SceneCmd::DrawImage { .. })),
            "float anchored to pageBreakBefore paragraph must not strand on page 1"
        );
        let p1_links: Vec<_> = scene_doc.pages[0]
            .cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::LinkAnnotation { uri, .. } => Some(uri.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(p1_links, vec!["https://oxpage.cc"]);

        // Page 2 must have the floating image with full 4-side crop & horizontal flip transform, plus NamedAnchor
        let p2_img = scene_doc.pages[1]
            .cmds
            .iter()
            .find_map(|c| match c {
                SceneCmd::DrawImage {
                    crop, transform, ..
                } => Some((*crop, *transform)),
                _ => None,
            })
            .expect("floating image moved onto page 2");
        assert!((p2_img.0[0] - 0.1).abs() < 1e-6);
        assert!((p2_img.0[1] - 0.2).abs() < 1e-6);
        assert!((p2_img.0[2] - 0.15).abs() < 1e-6);
        assert!((p2_img.0[3] - 0.25).abs() < 1e-6);
        assert!(
            p2_img.1.a < 0.0,
            "flip_h must invert horizontal matrix component"
        );
        assert!(
            scene_doc.pages[1]
                .cmds
                .iter()
                .any(|c| matches!(c, SceneCmd::NamedAnchor { name, .. } if name == "SecTwoAnchor")),
            "NamedAnchor must land on page 2"
        );
    }
}
