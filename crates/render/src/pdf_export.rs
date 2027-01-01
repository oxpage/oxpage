//! Pure-Rust vector PDF 1.7 exporter for unified `ScenePage` and DOCX `LayoutPage` pipelines.
//! Supports Type0 `/Identity-H` CIDFontType2 TrueType embedding with `/ToUnicode` CMap,
//! automatic outline-path fallback for `.ttc` collections / non-glyf fonts, vector paths,
//! linear/radial shadings, alpha ExtGStates, clip rects, and JPEG/PNG/SVG image XObjects.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use crate::emf_wmf::{decode_metafile_to_scene, extract_emf_bitmap_png, is_emf, is_wmf};
use crate::scene_render::{
    apply_color_modifiers_to_cmds, compute_image_crop_and_dst, is_svg_bytes,
    rasterize_effect_sublayer_rgba, rasterize_svg_to_rgba,
};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use oxpage_font::{FontManager, LoadedFont};
use oxpage_model::{
    Affine2D, FillStyle, GradientStop, LayoutPage, PathOp, Rgba, SceneCmd, SceneEffect, ScenePage,
    SceneText, SecurityLimits, StrokeStyle, rect_path_ops, validate_page_count,
};
use pdf_writer::types::{
    ActionType, AnnotationType, CidFontType, FontFlags, FunctionShadingType, LineCapStyle,
    SystemInfo, TextRenderingMode, UnicodeCmap,
};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::sync::Arc;
use subsetter::GlyphRemapper;
use ttf_parser::{Face, GlyphId, OutlineBuilder};

/// Convert a DOCX [`LayoutPage`] into a unified [`ScenePage`] so DOCX, PPTX, XLSX, and Charts
/// share a single vector PDF / SVG / PNG rendering pipeline.
pub fn layout_page_to_scene(page: &LayoutPage) -> ScenePage {
    if let Some(ref scene) = page.scene {
        return scene.clone();
    }
    let mut cmds = Vec::new();
    let bg_bbox = [0.0, 0.0, page.width_pt, page.height_pt];
    cmds.push(SceneCmd::FillPath {
        ops: rect_path_ops(0.0, 0.0, page.width_pt, page.height_pt),
        fill: FillStyle::Solid(Rgba::WHITE),
        bbox_pt: bg_bbox,
        tag: Some("page-bg".to_string()),
    });

    let push_image = |cmds: &mut Vec<SceneCmd>, im: &oxpage_model::LayoutImage| {
        let x0 = im.bbox_pt[0];
        let y0 = im.bbox_pt[1];
        let x1 = x0 + im.width_pt.max(0.0);
        let y1 = y0 + im.height_pt.max(0.0);
        if let Some(ref rid) = im.rid {
            cmds.push(SceneCmd::DrawImage {
                bbox_pt: [x0, y0, x1, y1],
                transform: Affine2D::identity(),
                crop: [0.0; 4],
                alpha: 1.0,
                grayscale: false,
                clip_ops: None,
                media_key: rid.clone(),
            });
        } else {
            let ops = rect_path_ops(x0, y0, im.width_pt.max(1.0), im.height_pt.max(1.0));
            cmds.push(SceneCmd::FillPath {
                ops: ops.clone(),
                fill: FillStyle::Solid(Rgba::rgb(66, 133, 244)),
                bbox_pt: [x0, y0, x1, y1],
                tag: Some("image-placeholder".to_string()),
            });
            cmds.push(SceneCmd::StrokePath {
                ops,
                stroke: StrokeStyle {
                    color: Rgba::BLACK,
                    width_pt: 0.5,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: None,
            });
        }
    };

    for im in &page.images {
        if im.behind_doc {
            push_image(&mut cmds, im);
        }
    }

    for g in &page.graphic_lines {
        cmds.push(SceneCmd::StrokePath {
            ops: vec![PathOp::MoveTo(g.x0, g.y0), PathOp::LineTo(g.x1, g.y1)],
            stroke: StrokeStyle {
                color: Rgba::BLACK,
                width_pt: g.linewidth.max(0.5),
                dash: Vec::new(),
                round_cap: false,
            },
            tag: None,
        });
    }

    // Coalesce contiguous characters sharing style and natural baseline/advance into SceneText runs.
    for line in &page.lines {
        let mut idx = 0usize;
        while idx < line.chars.len() {
            let first = &line.chars[idx];
            let mut text = first.text.clone();
            let mut end_x = first.x_pt + first.adv_pt;
            let mut next = idx + 1;

            if (first.scale_x - 1.0).abs() <= 1e-3 {
                while next < line.chars.len() {
                    let c = &line.chars[next];
                    let same_style = c.font == first.font
                        && (c.size_pt - first.size_pt).abs() <= 1e-3
                        && c.bold == first.bold
                        && c.italic == first.italic
                        && (c.scale_x - 1.0).abs() <= 1e-3
                        && (c.y_baseline_pt - first.y_baseline_pt).abs() <= 0.1
                        && (c.x_pt - end_x).abs() <= 0.25;
                    if !same_style {
                        break;
                    }
                    text.push_str(&c.text);
                    end_x = c.x_pt + c.adv_pt;
                    next += 1;
                }
            }

            let transform = if (first.scale_x - 1.0).abs() > 1e-3 {
                Affine2D::translate(first.x_pt, first.y_baseline_pt)
                    .multiply(Affine2D::scale(first.scale_x, 1.0))
                    .multiply(Affine2D::translate(-first.x_pt, -first.y_baseline_pt))
            } else {
                Affine2D::identity()
            };

            cmds.push(SceneCmd::DrawText(SceneText {
                text,
                font: first.font.clone(),
                size_pt: first.size_pt,
                color: Rgba::BLACK,
                bold: first.bold,
                italic: first.italic,
                x_pt: first.x_pt,
                y_baseline_pt: first.y_baseline_pt,
                width_pt: (end_x - first.x_pt).max(0.0),
                transform,
            }));

            idx = next;
        }
    }

    for im in &page.images {
        if !im.behind_doc {
            push_image(&mut cmds, im);
        }
    }

    ScenePage {
        page_index: page.page_index,
        name: format!("Page {}", page.page_index + 1),
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        cmds,
    }
}

/// Export DOCX [`LayoutPage`]s to a pure-Rust vector PDF 1.7 document.
pub fn render_layout_pages_pdf(
    pages: &[LayoutPage],
    media: &HashMap<String, Vec<u8>>,
    fonts: &mut FontManager,
) -> Result<Vec<u8>, String> {
    let scene_pages: Vec<ScenePage> = pages.iter().map(layout_page_to_scene).collect();
    render_scene_pages_pdf(&scene_pages, media, fonts)
}

struct RefAlloc {
    next_id: i32,
}

impl RefAlloc {
    fn new() -> Self {
        Self { next_id: 1 }
    }

    fn alloc(&mut self) -> Ref {
        let id = self.next_id;
        self.next_id += 1;
        Ref::new(id)
    }
}

#[inline]
fn pdf_y(y: f64, page_h: f64) -> f32 {
    (page_h - y) as f32
}

#[inline]
fn rgb_f32(c: Rgba) -> [f32; 3] {
    [
        f32::from(c.r) / 255.0,
        f32::from(c.g) / 255.0,
        f32::from(c.b) / 255.0,
    ]
}

fn affine_to_pdf(m: Affine2D, page_h: f64) -> [f32; 6] {
    [
        m.a as f32,
        (-m.b) as f32,
        (-m.c) as f32,
        m.d as f32,
        (m.tx + m.c * page_h) as f32,
        (page_h - m.d * page_h - m.ty) as f32,
    ]
}

fn flate_compress(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data)
        .map_err(|e| format!("zlib write failed: {e}"))?;
    enc.finish().map_err(|e| format!("zlib finish failed: {e}"))
}

fn emit_path_ops(content: &mut Content, ops: &[PathOp], page_h: f64) -> bool {
    let mut has_ops = false;
    let mut cur = (0.0f64, 0.0f64);
    let mut start = (0.0f64, 0.0f64);

    for op in ops {
        match *op {
            PathOp::MoveTo(x, y) => {
                content.move_to(x as f32, pdf_y(y, page_h));
                cur = (x, y);
                start = (x, y);
                has_ops = true;
            }
            PathOp::LineTo(x, y) => {
                content.line_to(x as f32, pdf_y(y, page_h));
                cur = (x, y);
                has_ops = true;
            }
            PathOp::QuadTo(x1, y1, x, y) => {
                // Exact quadratic -> cubic Bezier elevation:
                // C1 = P0 + 2/3 (P1 - P0), C2 = P2 + 2/3 (P1 - P2)
                let c1x = cur.0 + (2.0 / 3.0) * (x1 - cur.0);
                let c1y = cur.1 + (2.0 / 3.0) * (y1 - cur.1);
                let c2x = x + (2.0 / 3.0) * (x1 - x);
                let c2y = y + (2.0 / 3.0) * (y1 - y);
                content.cubic_to(
                    c1x as f32,
                    pdf_y(c1y, page_h),
                    c2x as f32,
                    pdf_y(c2y, page_h),
                    x as f32,
                    pdf_y(y, page_h),
                );
                cur = (x, y);
                has_ops = true;
            }
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                content.cubic_to(
                    x1 as f32,
                    pdf_y(y1, page_h),
                    x2 as f32,
                    pdf_y(y2, page_h),
                    x as f32,
                    pdf_y(y, page_h),
                );
                cur = (x, y);
                has_ops = true;
            }
            PathOp::Close => {
                content.close_path();
                cur = start;
            }
        }
    }
    has_ops
}

struct PdfOutlineEmitter<'a> {
    content: &'a mut Content,
    fs: f32,
    skew_x: f32,
    ox: f32,
    oy: f32,
    cur: (f32, f32),
    start: (f32, f32),
    has_ops: bool,
}

impl PdfOutlineEmitter<'_> {
    #[inline]
    fn map(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.ox + self.fs * x + self.skew_x * y,
            self.oy + self.fs * y,
        )
    }
}

impl OutlineBuilder for PdfOutlineEmitter<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.map(x, y);
        self.content.move_to(px, py);
        self.cur = (px, py);
        self.start = (px, py);
        self.has_ops = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.map(x, y);
        self.content.line_to(px, py);
        self.cur = (px, py);
        self.has_ops = true;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (q1x, q1y) = self.map(x1, y1);
        let (qx, qy) = self.map(x, y);
        let c1x = self.cur.0 + (2.0 / 3.0) * (q1x - self.cur.0);
        let c1y = self.cur.1 + (2.0 / 3.0) * (q1y - self.cur.1);
        let c2x = qx + (2.0 / 3.0) * (q1x - qx);
        let c2y = qy + (2.0 / 3.0) * (q1y - qy);
        self.content.cubic_to(c1x, c1y, c2x, c2y, qx, qy);
        self.cur = (qx, qy);
        self.has_ops = true;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (p1x, p1y) = self.map(x1, y1);
        let (p2x, p2y) = self.map(x2, y2);
        let (px, py) = self.map(x, y);
        self.content.cubic_to(p1x, p1y, p2x, p2y, px, py);
        self.cur = (px, py);
        self.has_ops = true;
    }

    fn close(&mut self) {
        self.content.close_path();
        self.cur = self.start;
    }
}

struct EmbeddedFontEntry {
    pdf_name: String,
    ps_name: String,
    type0_ref: Ref,
    cid_ref: Ref,
    desc_ref: Ref,
    font_file_ref: Ref,
    to_unicode_ref: Ref,
    cid_to_gid_ref: Ref,
    loaded: Arc<LoadedFont>,
    /// Compact glyph-ID remapper for TrueType font subsetting (`old_gid -> compact new_gid`).
    remapper: GlyphRemapper,
    /// Used glyphs keyed by remapped `new_gid`: `new_gid -> (Unicode char, width in 1000-em units)`
    used_glyphs: BTreeMap<u16, (char, f32)>,
}

enum EmbeddedImageKind {
    Jpeg {
        raw: Vec<u8>,
        width: u32,
        height: u32,
        gray: bool,
    },
    FlateRgb {
        rgb_zlib: Vec<u8>,
        smask_zlib: Option<Vec<u8>>,
        smask_ref: Option<Ref>,
        width: u32,
        height: u32,
    },
}

struct EmbeddedImageEntry {
    pdf_name: String,
    xobj_ref: Ref,
    kind: EmbeddedImageKind,
}

enum ShadingSpec {
    Axial {
        coords: [f32; 4],
        stops: Vec<(f32, [f32; 3])>,
    },
    Radial {
        coords: [f32; 6],
        stops: Vec<(f32, [f32; 3])>,
    },
}

struct EmbeddedShadingEntry {
    shading_ref: Ref,
    spec: ShadingSpec,
}

struct PdfBuildState {
    alloc: RefAlloc,
    /// (fill_alpha_u8, stroke_alpha_u8) -> (name, ref)
    ext_gstates: HashMap<(u8, u8), (String, Ref)>,
    ext_gstate_list: Vec<((u8, u8), String, Ref)>,
    /// (Arc::as_ptr(data), face_index) -> index in `fonts`
    font_map: HashMap<(usize, u32), usize>,
    fonts: Vec<EmbeddedFontEntry>,
    /// Built-in PDF Standard 14 Type1 fallback fonts (used when FontManager has no TTF bytes)
    std_type1_map: HashMap<&'static str, (String, Ref)>,
    std_type1_list: Vec<(&'static str, String, Ref)>,
    /// Built-in PDF Type0 CJK fallback font (STSong-Light / UniGB-UTF16-H) for zero-font environments
    std_cjk: Option<(String, Ref, Ref, Ref)>,
    /// Deduplicated image cache key -> index in `images`
    image_map: HashMap<String, usize>,
    images: Vec<EmbeddedImageEntry>,
    shadings: Vec<EmbeddedShadingEntry>,
}

impl PdfBuildState {
    fn new(alloc: RefAlloc) -> Self {
        Self {
            alloc,
            ext_gstates: HashMap::new(),
            ext_gstate_list: Vec::new(),
            font_map: HashMap::new(),
            fonts: Vec::new(),
            std_type1_map: HashMap::new(),
            std_type1_list: Vec::new(),
            std_cjk: None,
            image_map: HashMap::new(),
            images: Vec::new(),
            shadings: Vec::new(),
        }
    }

    fn get_or_add_std_type1(
        &mut self,
        bold: bool,
        italic: bool,
        page_fonts: &mut BTreeMap<String, Ref>,
    ) -> String {
        let base_name: &'static str = match (bold, italic) {
            (true, true) => "Helvetica-BoldOblique",
            (true, false) => "Helvetica-Bold",
            (false, true) => "Helvetica-Oblique",
            (false, false) => "Helvetica",
        };
        if let Some((name, r)) = self.std_type1_map.get(base_name) {
            page_fonts.insert(name.clone(), *r);
            return name.clone();
        }
        let idx = self.std_type1_list.len() + 1;
        let name = format!("FS{idx}");
        let r = self.alloc.alloc();
        self.std_type1_map.insert(base_name, (name.clone(), r));
        self.std_type1_list.push((base_name, name.clone(), r));
        page_fonts.insert(name.clone(), r);
        name
    }

    fn get_or_add_std_cjk(&mut self, page_fonts: &mut BTreeMap<String, Ref>) -> String {
        if let Some((name, type0_ref, _, _)) = &self.std_cjk {
            page_fonts.insert(name.clone(), *type0_ref);
            return name.clone();
        }
        let name = "FCJK".to_string();
        let type0_ref = self.alloc.alloc();
        let cid_ref = self.alloc.alloc();
        let desc_ref = self.alloc.alloc();
        self.std_cjk = Some((name.clone(), type0_ref, cid_ref, desc_ref));
        page_fonts.insert(name.clone(), type0_ref);
        name
    }

    fn get_or_add_gs(
        &mut self,
        fill_a: u8,
        stroke_a: u8,
        page_gs: &mut BTreeMap<String, Ref>,
    ) -> String {
        if let Some((name, r)) = self.ext_gstates.get(&(fill_a, stroke_a)) {
            page_gs.insert(name.clone(), *r);
            return name.clone();
        }
        let idx = self.ext_gstate_list.len() + 1;
        let name = format!("GS{idx}");
        let r = self.alloc.alloc();
        self.ext_gstates
            .insert((fill_a, stroke_a), (name.clone(), r));
        self.ext_gstate_list
            .push(((fill_a, stroke_a), name.clone(), r));
        page_gs.insert(name.clone(), r);
        name
    }

    fn add_shading(
        &mut self,
        spec: ShadingSpec,
        page_shadings: &mut BTreeMap<String, Ref>,
    ) -> String {
        let idx = self.shadings.len() + 1;
        let name = format!("Sh{idx}");
        let r = self.alloc.alloc();
        self.shadings.push(EmbeddedShadingEntry {
            shading_ref: r,
            spec,
        });
        page_shadings.insert(name.clone(), r);
        name
    }

    fn get_or_add_truetype_font(
        &mut self,
        loaded: &Arc<LoadedFont>,
        page_fonts: &mut BTreeMap<String, Ref>,
    ) -> Option<usize> {
        if !can_embed_truetype_cid(loaded) {
            return None;
        }
        let key = (Arc::as_ptr(&loaded.data) as usize, loaded.face_index);
        if let Some(&idx) = self.font_map.get(&key) {
            let f = &self.fonts[idx];
            page_fonts.insert(f.pdf_name.clone(), f.type0_ref);
            return Some(idx);
        }

        let idx = self.fonts.len();
        let pdf_name = format!("F{}", idx + 1);
        let ps_name = sanitize_ps_font_name(&loaded.family, idx + 1);
        let type0_ref = self.alloc.alloc();
        let cid_ref = self.alloc.alloc();
        let desc_ref = self.alloc.alloc();
        let font_file_ref = self.alloc.alloc();
        let to_unicode_ref = self.alloc.alloc();
        let cid_to_gid_ref = self.alloc.alloc();

        self.fonts.push(EmbeddedFontEntry {
            pdf_name: pdf_name.clone(),
            ps_name,
            type0_ref,
            cid_ref,
            desc_ref,
            font_file_ref,
            to_unicode_ref,
            cid_to_gid_ref,
            loaded: Arc::clone(loaded),
            remapper: GlyphRemapper::new(),
            used_glyphs: BTreeMap::new(),
        });
        self.font_map.insert(key, idx);
        page_fonts.insert(pdf_name, type0_ref);
        Some(idx)
    }

    fn add_rgba_image_xobject(
        &mut self,
        rgba_img: &image::RgbaImage,
        page_xobjects: &mut BTreeMap<String, Ref>,
    ) -> Option<String> {
        let cw = rgba_img.width();
        let ch = rgba_img.height();
        if cw == 0 || ch == 0 {
            return None;
        }
        let pixel_count = (cw as usize).saturating_mul(ch as usize);
        let mut rgb_bytes = Vec::with_capacity(pixel_count.saturating_mul(3));
        let mut alpha_bytes = Vec::with_capacity(pixel_count);
        let mut has_alpha = false;
        let mut any_visible = false;

        for p in rgba_img.pixels() {
            rgb_bytes.push(p[0]);
            rgb_bytes.push(p[1]);
            rgb_bytes.push(p[2]);
            alpha_bytes.push(p[3]);
            if p[3] < 255 {
                has_alpha = true;
            }
            if p[3] > 0 {
                any_visible = true;
            }
        }
        if !any_visible {
            return None;
        }

        let rgb_zlib = flate_compress(&rgb_bytes).ok()?;
        let (smask_zlib, smask_ref) = if has_alpha {
            let z = flate_compress(&alpha_bytes).ok()?;
            (Some(z), Some(self.alloc.alloc()))
        } else {
            (None, None)
        };

        let idx = self.images.len();
        let pdf_name = format!("Im{}", idx + 1);
        let xobj_ref = self.alloc.alloc();
        self.images.push(EmbeddedImageEntry {
            pdf_name: pdf_name.clone(),
            xobj_ref,
            kind: EmbeddedImageKind::FlateRgb {
                rgb_zlib,
                smask_zlib,
                smask_ref,
                width: cw,
                height: ch,
            },
        });
        page_xobjects.insert(pdf_name.clone(), xobj_ref);
        Some(pdf_name)
    }

    fn get_or_add_image(
        &mut self,
        media_key: &str,
        raw: &[u8],
        bbox_pt: [f64; 4],
        crop: [f64; 4],
        grayscale: bool,
        page_xobjects: &mut BTreeMap<String, Ref>,
    ) -> Option<String> {
        let has_crop = crop.iter().any(|&v| v > 1e-4);
        let is_svg = is_svg_bytes(raw);
        let target_w = ((bbox_pt[2] - bbox_pt[0]).max(1.0) * 2.0).ceil() as u32;
        let target_h = ((bbox_pt[3] - bbox_pt[1]).max(1.0) * 2.0).ceil() as u32;

        let cache_key = if is_svg {
            format!(
                "{media_key}|svg|{target_w}x{target_h}|{grayscale}|{:.4},{:.4},{:.4},{:.4}",
                crop[0], crop[1], crop[2], crop[3]
            )
        } else {
            format!(
                "{media_key}|ras|{grayscale}|{:.4},{:.4},{:.4},{:.4}",
                crop[0], crop[1], crop[2], crop[3]
            )
        };

        if let Some(&idx) = self.image_map.get(&cache_key) {
            let im = &self.images[idx];
            page_xobjects.insert(im.pdf_name.clone(), im.xobj_ref);
            return Some(im.pdf_name.clone());
        }

        // Fast-path: direct JPEG passthrough (DCTDecode) when uncropped, color, RGB/Gray SOF
        if !is_svg
            && !has_crop
            && !grayscale
            && raw.starts_with(&[0xFF, 0xD8, 0xFF])
            && let Some((jw, jh, comps)) = probe_jpeg_sof(raw)
            && (comps == 1 || comps == 3)
            && jw > 0
            && jh > 0
        {
            let idx = self.images.len();
            let pdf_name = format!("Im{}", idx + 1);
            let xobj_ref = self.alloc.alloc();
            self.images.push(EmbeddedImageEntry {
                pdf_name: pdf_name.clone(),
                xobj_ref,
                kind: EmbeddedImageKind::Jpeg {
                    raw: raw.to_vec(),
                    width: jw,
                    height: jh,
                    gray: comps == 1,
                },
            });
            self.image_map.insert(cache_key, idx);
            page_xobjects.insert(pdf_name.clone(), xobj_ref);
            return Some(pdf_name);
        }

        let rgba_img = if is_svg {
            let mut svg_rgba =
                rasterize_svg_to_rgba(raw, target_w.clamp(1, 2048), target_h.clamp(1, 2048))?;
            if grayscale {
                crate::scene_render::apply_grayscale_rgba(&mut svg_rgba);
            }
            svg_rgba
        } else {
            let dyn_img = image::load_from_memory(raw).ok()?;
            let mut rgba = dyn_img.to_rgba8();
            if grayscale {
                crate::scene_render::apply_grayscale_rgba(&mut rgba);
            }
            rgba
        };

        let iw = rgba_img.width();
        let ih = rgba_img.height();
        if iw == 0 || ih == 0 {
            return None;
        }

        let cx0 = ((crop[0].clamp(0.0, 0.95)) * f64::from(iw)).round() as u32;
        let cy0 = ((crop[1].clamp(0.0, 0.95)) * f64::from(ih)).round() as u32;
        let cx1 = (((1.0 - crop[2].clamp(0.0, 0.95)) * f64::from(iw)).round() as u32)
            .max(cx0 + 1)
            .min(iw);
        let cy1 = (((1.0 - crop[3].clamp(0.0, 0.95)) * f64::from(ih)).round() as u32)
            .max(cy0 + 1)
            .min(ih);
        let cw = cx1 - cx0;
        let ch = cy1 - cy0;

        let pixel_count = (cw as usize).saturating_mul(ch as usize);
        let mut rgb_bytes = Vec::with_capacity(pixel_count.saturating_mul(3));
        let mut alpha_bytes = Vec::with_capacity(pixel_count);
        let mut has_alpha = false;

        for py in cy0..cy1 {
            for px in cx0..cx1 {
                let p = rgba_img.get_pixel(px, py);
                rgb_bytes.push(p[0]);
                rgb_bytes.push(p[1]);
                rgb_bytes.push(p[2]);
                alpha_bytes.push(p[3]);
                if p[3] < 255 {
                    has_alpha = true;
                }
            }
        }

        let rgb_zlib = flate_compress(&rgb_bytes).ok()?;
        let (smask_zlib, smask_ref) = if has_alpha {
            let z = flate_compress(&alpha_bytes).ok()?;
            (Some(z), Some(self.alloc.alloc()))
        } else {
            (None, None)
        };

        let idx = self.images.len();
        let pdf_name = format!("Im{}", idx + 1);
        let xobj_ref = self.alloc.alloc();
        self.images.push(EmbeddedImageEntry {
            pdf_name: pdf_name.clone(),
            xobj_ref,
            kind: EmbeddedImageKind::FlateRgb {
                rgb_zlib,
                smask_zlib,
                smask_ref,
                width: cw,
                height: ch,
            },
        });
        self.image_map.insert(cache_key, idx);
        page_xobjects.insert(pdf_name.clone(), xobj_ref);
        Some(pdf_name)
    }
}

/// Check if a `LoadedFont` is a standalone TrueType font suitable for `CIDFontType2` + `FontFile2`.
/// TrueType Collections (`.ttc`, `face_index > 0`, or `ttcf` magic) and CFF/OTF (`OTTO`) fonts
/// gracefully fall back to vector outline path emission.
fn can_embed_truetype_cid(loaded: &LoadedFont) -> bool {
    if loaded.data.is_empty() || loaded.face_index != 0 {
        return false;
    }
    if loaded.data.starts_with(b"ttcf") || loaded.data.starts_with(b"OTTO") {
        return false;
    }
    let Ok(face) = Face::parse(&loaded.data, 0) else {
        return false;
    };
    face.tables().glyf.is_some()
}

fn sanitize_ps_font_name(family: &str, idx: usize) -> String {
    let mut clean: String = family
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if clean.is_empty() {
        clean.push_str("Font");
    }
    format!("OO{idx:04}+{clean}")
}

/// Parse JPEG Start-of-Frame (SOF0/SOF1/SOF2) header to extract `(width, height, num_components)`
/// without full pixel decoding.
fn probe_jpeg_sof(data: &[u8]) -> Option<(u32, u32, u8)> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < data.len() {
        while i < data.len() && data[i] != 0xFF {
            i += 1;
        }
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            break;
        }
        let marker = data[i];
        i += 1;
        // Standalone markers (SOI, EOI, RST0..7, TEM)
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 2 > data.len() {
            break;
        }
        let seg_len = usize::from(u16::from_be_bytes([data[i], data[i + 1]]));
        if seg_len < 2 || i + seg_len > data.len() {
            break;
        }
        // SOF0 (Baseline), SOF1 (Extended), SOF2 (Progressive)
        if matches!(marker, 0xC0..=0xC2) && seg_len >= 8 {
            let h = u32::from(u16::from_be_bytes([data[i + 3], data[i + 4]]));
            let w = u32::from(u16::from_be_bytes([data[i + 5], data[i + 6]]));
            let comps = data[i + 7];
            return Some((w, h, comps));
        }
        i += seg_len;
    }
    None
}

fn normalize_gradient_stops(stops: &[GradientStop]) -> Vec<(f32, [f32; 3])> {
    if stops.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<(f32, [f32; 3])> = stops
        .iter()
        .map(|s| (s.pos.clamp(0.0, 1.0) as f32, rgb_f32(s.color)))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut out: Vec<(f32, [f32; 3])> = Vec::with_capacity(sorted.len() + 2);
    if let Some(&first) = sorted.first()
        && first.0 > 0.001
    {
        out.push((0.0, first.1));
    }
    for (pos, rgb) in sorted {
        if let Some(last) = out.last_mut()
            && (pos - last.0).abs() <= 1e-4
        {
            *last = (last.0, rgb);
            continue;
        }
        out.push((pos, rgb));
    }
    if let Some(&last) = out.last()
        && last.0 < 0.999
    {
        out.push((1.0, last.1));
    }
    out
}

fn emit_text_pdf(
    content: &mut Content,
    t: &SceneText,
    page_h: f64,
    fonts: &mut FontManager,
    state: &mut PdfBuildState,
    page_fonts: &mut BTreeMap<String, Ref>,
    page_gs: &mut BTreeMap<String, Ref>,
) {
    if t.text.is_empty() || t.color.a == 0 || t.size_pt <= 0.0 {
        return;
    }

    let [r, g, b] = rgb_f32(t.color);
    let chars: Vec<char> = t.text.chars().collect();
    let mut cursor_x = t.x_pt;
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        let loaded = fonts.resolve_for_char(&t.font, t.bold, t.italic, ch);
        let (gid, adv) = loaded.glyph_advance_pt(ch, t.size_pt);

        if gid == 0 || loaded.data.is_empty() {
            // Zero-font fallback (e.g. WASM sandbox before TTF fonts are loaded):
            // emit printable ASCII via built-in PDF Standard 14 Helvetica, and CJK / Unicode
            // via built-in PDF Type0 STSong-Light (/UniGB-UTF16-H) so text is never silently dropped.
            if ch.is_ascii() && (0x20..=0x7E).contains(&(ch as u32)) {
                let run_start_x = cursor_x;
                let mut ascii_bytes: Vec<u8> = Vec::new();
                while i < chars.len() {
                    let c = chars[i];
                    if !(c.is_ascii() && (0x20..=0x7E).contains(&(c as u32))) {
                        break;
                    }
                    let nl = fonts.resolve_for_char(&t.font, t.bold, t.italic, c);
                    let (ngid, nadv) = nl.glyph_advance_pt(c, t.size_pt);
                    if ngid != 0 && !nl.data.is_empty() {
                        break;
                    }
                    ascii_bytes.push(c as u8);
                    cursor_x += nadv;
                    i += 1;
                }
                if !ascii_bytes.is_empty() {
                    let pdf_font_name = state.get_or_add_std_type1(t.bold, t.italic, page_fonts);
                    content.save_state();
                    if t.transform != Affine2D::identity() {
                        content.transform(affine_to_pdf(t.transform, page_h));
                    }
                    if t.color.a < 255 {
                        let gs = state.get_or_add_gs(t.color.a, t.color.a, page_gs);
                        content.set_parameters(Name(gs.as_bytes()));
                    }
                    content.set_fill_rgb(r, g, b);
                    content.begin_text();
                    content.set_font(Name(pdf_font_name.as_bytes()), t.size_pt as f32);
                    content.set_text_matrix([
                        1.0,
                        0.0,
                        0.0,
                        1.0,
                        run_start_x as f32,
                        pdf_y(t.y_baseline_pt, page_h),
                    ]);
                    content.show(Str(&ascii_bytes));
                    content.end_text();
                    content.restore_state();
                }
                continue;
            }

            if !ch.is_control() {
                let run_start_x = cursor_x;
                let mut utf16_bytes: Vec<u8> = Vec::new();
                let mut u16_buf = [0u16; 2];
                while i < chars.len() {
                    let c = chars[i];
                    if c.is_control() || (c.is_ascii() && (0x20..=0x7E).contains(&(c as u32))) {
                        break;
                    }
                    let nl = fonts.resolve_for_char(&t.font, t.bold, t.italic, c);
                    let (ngid, nadv) = nl.glyph_advance_pt(c, t.size_pt);
                    if ngid != 0 && !nl.data.is_empty() {
                        break;
                    }
                    for &unit in c.encode_utf16(&mut u16_buf).iter() {
                        utf16_bytes.extend_from_slice(&unit.to_be_bytes());
                    }
                    cursor_x += nadv;
                    i += 1;
                }
                if !utf16_bytes.is_empty() {
                    let pdf_font_name = state.get_or_add_std_cjk(page_fonts);
                    content.save_state();
                    if t.transform != Affine2D::identity() {
                        content.transform(affine_to_pdf(t.transform, page_h));
                    }
                    if t.color.a < 255 {
                        let gs = state.get_or_add_gs(t.color.a, t.color.a, page_gs);
                        content.set_parameters(Name(gs.as_bytes()));
                    }
                    content.set_fill_rgb(r, g, b);
                    if t.bold {
                        content.set_stroke_rgb(r, g, b);
                        content.set_line_width(((t.size_pt * 0.03) as f32).max(0.15));
                        content.set_text_rendering_mode(TextRenderingMode::FillStroke);
                    }
                    content.begin_text();
                    content.set_font(Name(pdf_font_name.as_bytes()), t.size_pt as f32);
                    let skew = if t.italic { 0.21f32 } else { 0.0f32 };
                    content.set_text_matrix([
                        1.0,
                        0.0,
                        skew,
                        1.0,
                        run_start_x as f32,
                        pdf_y(t.y_baseline_pt, page_h),
                    ]);
                    content.show(Str(&utf16_bytes));
                    content.end_text();
                    content.restore_state();
                }
                continue;
            }

            cursor_x += adv;
            i += 1;
            continue;
        }

        if let Some(font_idx) = state.get_or_add_truetype_font(&loaded, page_fonts) {
            // Check style flags on this face for faux-italic / faux-bold
            let (face_is_bold, face_is_italic) = Face::parse(&loaded.data, loaded.face_index)
                .map(|f| (f.is_bold(), f.is_italic() || f.is_oblique()))
                .unwrap_or((false, false));
            let faux_italic = t.italic && !face_is_italic;
            let faux_bold = t.bold && !face_is_bold;
            let upm = f32::from(loaded.units_per_em).max(1.0);

            let run_start_x = cursor_x;
            let mut gid_bytes: Vec<u8> = Vec::new();
            let font_ptr = Arc::as_ptr(&loaded.data) as usize;
            let font_face_idx = loaded.face_index;

            // Collect contiguous glyphs belonging to the exact same embedded font face
            while i < chars.len() {
                let c = chars[i];
                let next_loaded = fonts.resolve_for_char(&t.font, t.bold, t.italic, c);
                if (Arc::as_ptr(&next_loaded.data) as usize) != font_ptr
                    || next_loaded.face_index != font_face_idx
                {
                    break;
                }
                let (cgid, cadv) = next_loaded.glyph_advance_pt(c, t.size_pt);
                if cgid == 0 {
                    break;
                }
                let w_1000 =
                    if let Ok(face) = Face::parse(&next_loaded.data, next_loaded.face_index) {
                        let adv_u = face
                            .glyph_hor_advance(GlyphId(cgid))
                            .unwrap_or(next_loaded.units_per_em / 2);
                        (f32::from(adv_u) / upm) * 1000.0
                    } else {
                        ((cadv / t.size_pt) * 1000.0) as f32
                    };
                let new_gid = state.fonts[font_idx].remapper.remap(cgid);
                state.fonts[font_idx]
                    .used_glyphs
                    .entry(new_gid)
                    .or_insert((c, w_1000));
                gid_bytes.extend_from_slice(&new_gid.to_be_bytes());
                cursor_x += cadv;
                i += 1;
            }

            if !gid_bytes.is_empty() {
                let pdf_font_name = state.fonts[font_idx].pdf_name.clone();
                content.save_state();
                if t.transform != Affine2D::identity() {
                    content.transform(affine_to_pdf(t.transform, page_h));
                }
                if t.color.a < 255 {
                    let gs = state.get_or_add_gs(t.color.a, t.color.a, page_gs);
                    content.set_parameters(Name(gs.as_bytes()));
                }
                content.set_fill_rgb(r, g, b);
                if faux_bold {
                    content.set_stroke_rgb(r, g, b);
                    content.set_line_width(((t.size_pt * 0.03) as f32).max(0.15));
                    content.set_text_rendering_mode(TextRenderingMode::FillStroke);
                }
                content.begin_text();
                content.set_font(Name(pdf_font_name.as_bytes()), t.size_pt as f32);
                let skew = if faux_italic { 0.21f32 } else { 0.0f32 };
                content.set_text_matrix([
                    1.0,
                    0.0,
                    skew,
                    1.0,
                    run_start_x as f32,
                    pdf_y(t.y_baseline_pt, page_h),
                ]);
                content.show(Str(&gid_bytes));
                content.end_text();
                content.restore_state();
            }
        } else {
            // Outline path fallback for .ttc collections (e.g. simsun.ttc) or CFF OTF faces
            if let Ok(face) = Face::parse(&loaded.data, loaded.face_index) {
                let upm = f32::from(loaded.units_per_em).max(1.0);
                let fs = (t.size_pt as f32) / upm;
                let faux_italic = t.italic && !(face.is_italic() || face.is_oblique());
                let faux_bold = t.bold && !face.is_bold();
                let skew_x = if faux_italic { 0.21 * fs } else { 0.0 };

                content.save_state();
                if t.transform != Affine2D::identity() {
                    content.transform(affine_to_pdf(t.transform, page_h));
                }
                if t.color.a < 255 {
                    let gs = state.get_or_add_gs(t.color.a, t.color.a, page_gs);
                    content.set_parameters(Name(gs.as_bytes()));
                }
                content.set_fill_rgb(r, g, b);
                if faux_bold {
                    content.set_stroke_rgb(r, g, b);
                    content.set_line_width(((t.size_pt * 0.035) as f32).max(0.15));
                    content.set_line_cap(LineCapStyle::RoundCap);
                }
                let mut emitter = PdfOutlineEmitter {
                    content,
                    fs,
                    skew_x,
                    ox: cursor_x as f32,
                    oy: pdf_y(t.y_baseline_pt, page_h),
                    cur: (0.0, 0.0),
                    start: (0.0, 0.0),
                    has_ops: false,
                };
                if face.outline_glyph(GlyphId(gid), &mut emitter).is_some() && emitter.has_ops {
                    if faux_bold {
                        content.fill_nonzero_and_stroke();
                    } else {
                        content.fill_nonzero();
                    }
                }
                content.restore_state();
            }
            cursor_x += adv;
            i += 1;
        }
    }
}

fn write_gradient_function(pdf: &mut Pdf, alloc: &mut RefAlloc, stops: &[(f32, [f32; 3])]) -> Ref {
    if stops.len() <= 2 {
        let func_ref = alloc.alloc();
        let c0 = stops.first().map(|s| s.1).unwrap_or([0.0, 0.0, 0.0]);
        let c1 = stops.last().map(|s| s.1).unwrap_or(c0);
        pdf.exponential_function(func_ref)
            .domain([0.0, 1.0])
            .c0(c0)
            .c1(c1)
            .n(1.0);
        return func_ref;
    }

    let mut seg_refs = Vec::with_capacity(stops.len() - 1);
    let mut bounds = Vec::with_capacity(stops.len() - 2);
    let mut encode = Vec::with_capacity((stops.len() - 1) * 2);

    for pair in stops.windows(2) {
        let seg_ref = alloc.alloc();
        pdf.exponential_function(seg_ref)
            .domain([0.0, 1.0])
            .c0(pair[0].1)
            .c1(pair[1].1)
            .n(1.0);
        seg_refs.push(seg_ref);
        encode.push(0.0);
        encode.push(1.0);
    }
    for s in &stops[1..stops.len() - 1] {
        bounds.push(s.0);
    }

    let stitch_ref = alloc.alloc();
    pdf.stitching_function(stitch_ref)
        .domain([0.0, 1.0])
        .functions(seg_refs)
        .bounds(bounds)
        .encode(encode);
    stitch_ref
}

const MAX_PDF_NEST_DEPTH: usize = 4;

fn emit_xobject_at_bbox(content: &mut Content, img_name: &str, bbox_pt: [f64; 4], page_h: f64) {
    let x = bbox_pt[0] as f32;
    let y_bottom = pdf_y(bbox_pt[3], page_h);
    let w = ((bbox_pt[2] - bbox_pt[0]).max(0.1)) as f32;
    let h = ((bbox_pt[3] - bbox_pt[1]).max(0.1)) as f32;
    content.save_state();
    content.transform([w, 0.0, 0.0, h, x, y_bottom]);
    content.x_object(Name(img_name.as_bytes()));
    content.restore_state();
}

#[allow(clippy::too_many_arguments)]
fn emit_scene_cmds_pdf(
    content: &mut Content,
    cmds: &[SceneCmd],
    media: &HashMap<String, Vec<u8>>,
    page_w: f64,
    page_h: f64,
    fonts: &mut FontManager,
    state: &mut PdfBuildState,
    page_fonts: &mut BTreeMap<String, Ref>,
    page_xobjects: &mut BTreeMap<String, Ref>,
    page_gs: &mut BTreeMap<String, Ref>,
    page_shadings: &mut BTreeMap<String, Ref>,
    open_clips: &mut usize,
    nest_depth: usize,
) {
    let mut idx = 0usize;
    while idx < cmds.len() {
        let cmd = &cmds[idx];
        idx += 1;

        match cmd {
            SceneCmd::PushClipRect { x, y, w, h } => {
                content.save_state();
                content.rect(*x as f32, pdf_y(*y + *h, page_h), *w as f32, *h as f32);
                content.clip_nonzero();
                content.end_path();
                *open_clips += 1;
            }
            SceneCmd::PopClip => {
                if *open_clips > 0 {
                    content.restore_state();
                    *open_clips -= 1;
                }
            }
            SceneCmd::PushEffectLayer { effect, bbox_pt } => {
                // Find the matching PopEffectLayer respecting nested PushEffectLayer commands.
                let start = idx;
                let mut depth = 1usize;
                let mut end = cmds.len();
                let mut has_nested_effect = false;
                while idx < cmds.len() {
                    match &cmds[idx] {
                        SceneCmd::PushEffectLayer { .. } => {
                            depth += 1;
                            has_nested_effect = true;
                        }
                        SceneCmd::PopEffectLayer => {
                            depth -= 1;
                            if depth == 0 {
                                end = idx;
                                idx += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    idx += 1;
                }
                let children = &cmds[start..end];

                match effect {
                    SceneEffect::OuterShadow { .. } | SceneEffect::Glow { .. }
                        if !has_nested_effect =>
                    {
                        if let Some((reg_bbox, rgba)) = rasterize_effect_sublayer_rgba(
                            effect, *bbox_pt, children, media, page_w, page_h, 150.0, true, fonts,
                        ) && let Some(name) = state.add_rgba_image_xobject(&rgba, page_xobjects)
                        {
                            emit_xobject_at_bbox(content, &name, reg_bbox, page_h);
                        }
                        emit_scene_cmds_pdf(
                            content,
                            children,
                            media,
                            page_w,
                            page_h,
                            fonts,
                            state,
                            page_fonts,
                            page_xobjects,
                            page_gs,
                            page_shadings,
                            open_clips,
                            nest_depth + 1,
                        );
                    }
                    SceneEffect::Reflection { .. } if !has_nested_effect => {
                        emit_scene_cmds_pdf(
                            content,
                            children,
                            media,
                            page_w,
                            page_h,
                            fonts,
                            state,
                            page_fonts,
                            page_xobjects,
                            page_gs,
                            page_shadings,
                            open_clips,
                            nest_depth + 1,
                        );
                        if let Some((reg_bbox, rgba)) = rasterize_effect_sublayer_rgba(
                            effect, *bbox_pt, children, media, page_w, page_h, 150.0, true, fonts,
                        ) && let Some(name) = state.add_rgba_image_xobject(&rgba, page_xobjects)
                        {
                            emit_xobject_at_bbox(content, &name, reg_bbox, page_h);
                        }
                    }
                    _ => {
                        if let Some((reg_bbox, rgba)) = rasterize_effect_sublayer_rgba(
                            effect, *bbox_pt, children, media, page_w, page_h, 150.0, false, fonts,
                        ) && let Some(name) = state.add_rgba_image_xobject(&rgba, page_xobjects)
                        {
                            emit_xobject_at_bbox(content, &name, reg_bbox, page_h);
                        } else {
                            // Never drop effect-wrapped shapes if rasterization fails.
                            emit_scene_cmds_pdf(
                                content,
                                children,
                                media,
                                page_w,
                                page_h,
                                fonts,
                                state,
                                page_fonts,
                                page_xobjects,
                                page_gs,
                                page_shadings,
                                open_clips,
                                nest_depth + 1,
                            );
                        }
                    }
                }
            }
            SceneCmd::PopEffectLayer => {}
            SceneCmd::LinkAnnotation { .. }
            | SceneCmd::OutlineBookmark { .. }
            | SceneCmd::NamedAnchor { .. } => {}
            SceneCmd::FillPath {
                ops, fill, bbox_pt, ..
            } => match fill {
                FillStyle::None => {}
                FillStyle::Solid(c) => {
                    if c.a == 0 {
                        continue;
                    }
                    let [r, g, b] = rgb_f32(*c);
                    content.save_state();
                    if c.a < 255 {
                        let gs = state.get_or_add_gs(c.a, 255, page_gs);
                        content.set_parameters(Name(gs.as_bytes()));
                    }
                    content.set_fill_rgb(r, g, b);
                    if emit_path_ops(content, ops, page_h) {
                        content.fill_nonzero();
                    }
                    content.restore_state();
                }
                FillStyle::LinearGradient { angle_deg, stops } => {
                    let norm = normalize_gradient_stops(stops);
                    if norm.is_empty() {
                        continue;
                    }
                    let alpha = stops.first().map(|s| s.color.a).unwrap_or(255);
                    if norm.len() >= 2 {
                        let x0 = bbox_pt[0];
                        let y0 = bbox_pt[1];
                        let x1 = bbox_pt[2];
                        let y1 = bbox_pt[3];
                        let cx = (x0 + x1) * 0.5;
                        let cy = (y0 + y1) * 0.5;
                        let rad = angle_deg.to_radians();
                        let dx = rad.cos();
                        let dy = rad.sin();
                        let half = ((x1 - x0).abs() * dx.abs() + (y1 - y0).abs() * dy.abs()) * 0.5;
                        let sx = (cx - dx * half) as f32;
                        let sy = pdf_y(cy - dy * half, page_h);
                        let ex = (cx + dx * half) as f32;
                        let ey = pdf_y(cy + dy * half, page_h);
                        if (ex - sx).hypot(ey - sy) > 1e-3 {
                            let sh_name = state.add_shading(
                                ShadingSpec::Axial {
                                    coords: [sx, sy, ex, ey],
                                    stops: norm,
                                },
                                page_shadings,
                            );
                            content.save_state();
                            if alpha < 255 {
                                let gs = state.get_or_add_gs(alpha, 255, page_gs);
                                content.set_parameters(Name(gs.as_bytes()));
                            }
                            if emit_path_ops(content, ops, page_h) {
                                content.clip_nonzero();
                                content.end_path();
                                content.shading(Name(sh_name.as_bytes()));
                            }
                            content.restore_state();
                            continue;
                        }
                    }
                    let [r, g, b] = norm[0].1;
                    content.save_state();
                    if alpha < 255 {
                        let gs = state.get_or_add_gs(alpha, 255, page_gs);
                        content.set_parameters(Name(gs.as_bytes()));
                    }
                    content.set_fill_rgb(r, g, b);
                    if emit_path_ops(content, ops, page_h) {
                        content.fill_nonzero();
                    }
                    content.restore_state();
                }
                FillStyle::RadialGradient { cx, cy, r, stops } => {
                    let norm = normalize_gradient_stops(stops);
                    if norm.is_empty() {
                        continue;
                    }
                    let alpha = stops.first().map(|s| s.color.a).unwrap_or(255);
                    let w = (bbox_pt[2] - bbox_pt[0]).max(1.0);
                    let h = (bbox_pt[3] - bbox_pt[1]).max(1.0);
                    let center_x = (bbox_pt[0] + w * cx) as f32;
                    let center_y = pdf_y(bbox_pt[1] + h * cy, page_h);
                    let radius = (w.max(h) * (*r)).max(1.0) as f32;
                    if norm.len() >= 2 {
                        let sh_name = state.add_shading(
                            ShadingSpec::Radial {
                                coords: [center_x, center_y, 0.0, center_x, center_y, radius],
                                stops: norm,
                            },
                            page_shadings,
                        );
                        content.save_state();
                        if alpha < 255 {
                            let gs = state.get_or_add_gs(alpha, 255, page_gs);
                            content.set_parameters(Name(gs.as_bytes()));
                        }
                        if emit_path_ops(content, ops, page_h) {
                            content.clip_nonzero();
                            content.end_path();
                            content.shading(Name(sh_name.as_bytes()));
                        }
                        content.restore_state();
                    } else {
                        let [cr, cg, cb] = norm[0].1;
                        content.save_state();
                        content.set_fill_rgb(cr, cg, cb);
                        if emit_path_ops(content, ops, page_h) {
                            content.fill_nonzero();
                        }
                        content.restore_state();
                    }
                }
                FillStyle::PathGradient {
                    fill_to_rect,
                    stops,
                    ..
                } => {
                    let norm = normalize_gradient_stops(stops);
                    if norm.is_empty() {
                        continue;
                    }
                    let alpha = stops.first().map(|s| s.color.a).unwrap_or(255);
                    let w = (bbox_pt[2] - bbox_pt[0]).max(1.0);
                    let h = (bbox_pt[3] - bbox_pt[1]).max(1.0);
                    let [fl, ft, fr, fb] = *fill_to_rect;
                    let fx = (fl + (1.0 - fr)) * 0.5;
                    let fy = (ft + (1.0 - fb)) * 0.5;
                    let center_x = (bbox_pt[0] + w * fx) as f32;
                    let center_y = pdf_y(bbox_pt[1] + h * fy, page_h);
                    let max_dx = (fx * w).max((1.0 - fx) * w);
                    let max_dy = (fy * h).max((1.0 - fy) * h);
                    let radius = max_dx.hypot(max_dy).max(1.0) as f32;
                    if norm.len() >= 2 {
                        let sh_name = state.add_shading(
                            ShadingSpec::Radial {
                                coords: [center_x, center_y, 0.0, center_x, center_y, radius],
                                stops: norm,
                            },
                            page_shadings,
                        );
                        content.save_state();
                        if alpha < 255 {
                            let gs = state.get_or_add_gs(alpha, 255, page_gs);
                            content.set_parameters(Name(gs.as_bytes()));
                        }
                        if emit_path_ops(content, ops, page_h) {
                            content.clip_nonzero();
                            content.end_path();
                            content.shading(Name(sh_name.as_bytes()));
                        }
                        content.restore_state();
                    } else {
                        let [cr, cg, cb] = norm[0].1;
                        content.save_state();
                        content.set_fill_rgb(cr, cg, cb);
                        if emit_path_ops(content, ops, page_h) {
                            content.fill_nonzero();
                        }
                        content.restore_state();
                    }
                }
                FillStyle::Pattern { fg, bg, .. } => {
                    if bg.a > 0 {
                        let [r, g, b] = rgb_f32(*bg);
                        content.save_state();
                        if bg.a < 255 {
                            let gs = state.get_or_add_gs(bg.a, 255, page_gs);
                            content.set_parameters(Name(gs.as_bytes()));
                        }
                        content.set_fill_rgb(r, g, b);
                        if emit_path_ops(content, ops, page_h) {
                            content.fill_nonzero();
                        }
                        content.restore_state();
                    }
                    if fg.a > 0 {
                        let [r, g, b] = rgb_f32(*fg);
                        let overlay_a = ((f32::from(fg.a) * 0.35).round() as u8).max(1);
                        content.save_state();
                        let gs = state.get_or_add_gs(overlay_a, 255, page_gs);
                        content.set_parameters(Name(gs.as_bytes()));
                        content.set_fill_rgb(r, g, b);
                        if emit_path_ops(content, ops, page_h) {
                            content.fill_nonzero();
                        }
                        content.restore_state();
                    }
                }
            },
            SceneCmd::StrokePath { ops, stroke, .. } => {
                if stroke.color.a == 0 || stroke.width_pt <= 0.0 {
                    continue;
                }
                let [r, g, b] = rgb_f32(stroke.color);
                content.save_state();
                if stroke.color.a < 255 {
                    let gs = state.get_or_add_gs(255, stroke.color.a, page_gs);
                    content.set_parameters(Name(gs.as_bytes()));
                }
                content.set_stroke_rgb(r, g, b);
                content.set_line_width((stroke.width_pt as f32).max(0.1));
                content.set_line_cap(if stroke.round_cap {
                    LineCapStyle::RoundCap
                } else {
                    LineCapStyle::ButtCap
                });
                if !stroke.dash.is_empty() {
                    content
                        .set_dash_pattern(stroke.dash.iter().map(|&v| (v as f32).max(0.25)), 0.0);
                }
                if emit_path_ops(content, ops, page_h) {
                    content.stroke();
                }
                content.restore_state();
            }
            SceneCmd::DrawText(t) => {
                emit_text_pdf(content, t, page_h, fonts, state, page_fonts, page_gs);
            }
            SceneCmd::DrawImage {
                bbox_pt,
                transform,
                crop,
                alpha,
                grayscale,
                clip_ops,
                media_key,
            } => {
                let Some(raw) = media.get(media_key) else {
                    continue;
                };
                let (dst_bbox, src_crop) = compute_image_crop_and_dst(*bbox_pt, *crop);

                if nest_depth < MAX_PDF_NEST_DEPTH
                    && (is_emf(raw) || is_wmf(raw))
                    && let Some(mut sub_cmds) = decode_metafile_to_scene(raw, dst_bbox, *transform)
                    && !sub_cmds.is_empty()
                {
                    apply_color_modifiers_to_cmds(&mut sub_cmds, *alpha, *grayscale);
                    content.save_state();
                    if let Some(cops) = clip_ops
                        && emit_path_ops(content, cops, page_h)
                    {
                        content.clip_nonzero();
                        content.end_path();
                    }
                    let mut local_clips = 0usize;
                    emit_scene_cmds_pdf(
                        content,
                        &sub_cmds,
                        media,
                        page_w,
                        page_h,
                        fonts,
                        state,
                        page_fonts,
                        page_xobjects,
                        page_gs,
                        page_shadings,
                        &mut local_clips,
                        nest_depth + 1,
                    );
                    while local_clips > 0 {
                        content.restore_state();
                        local_clips -= 1;
                    }
                    content.restore_state();
                    continue;
                }
                let emf_bitmap = if is_emf(raw) {
                    extract_emf_bitmap_png(raw)
                } else {
                    None
                };
                let raw: &[u8] = emf_bitmap.as_deref().unwrap_or(raw.as_slice());

                let Some(img_name) = state.get_or_add_image(
                    media_key,
                    raw,
                    dst_bbox,
                    src_crop,
                    *grayscale,
                    page_xobjects,
                ) else {
                    continue;
                };

                let x = dst_bbox[0] as f32;
                let y_bottom = pdf_y(dst_bbox[3], page_h);
                let w = ((dst_bbox[2] - dst_bbox[0]).max(0.1)) as f32;
                let h = ((dst_bbox[3] - dst_bbox[1]).max(0.1)) as f32;

                content.save_state();
                if let Some(cops) = clip_ops
                    && emit_path_ops(content, cops, page_h)
                {
                    content.clip_nonzero();
                    content.end_path();
                }
                if *transform != Affine2D::identity() {
                    content.transform(affine_to_pdf(*transform, page_h));
                }
                let a_u8 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                if a_u8 < 255 {
                    let gs = state.get_or_add_gs(a_u8, 255, page_gs);
                    content.set_parameters(Name(gs.as_bytes()));
                }
                content.transform([w, 0.0, 0.0, h, x, y_bottom]);
                content.x_object(Name(img_name.as_bytes()));
                content.restore_state();
            }
        }
    }
}

/// Export unified [`ScenePage`]s (DOCX/PPTX/XLSX/Charts) to a pure-Rust vector PDF 1.7 document.
pub fn render_scene_pages_pdf(
    pages: &[ScenePage],
    media: &HashMap<String, Vec<u8>>,
    fonts: &mut FontManager,
) -> Result<Vec<u8>, String> {
    let limits = SecurityLimits::default();
    validate_page_count(pages.len(), &limits).map_err(|e| e.to_string())?;

    let mut alloc = RefAlloc::new();
    let catalog_ref = alloc.alloc();
    let pages_ref = alloc.alloc();

    let mut page_refs = Vec::with_capacity(pages.len());
    let mut content_refs = Vec::with_capacity(pages.len());
    for _ in pages {
        page_refs.push(alloc.alloc());
        content_refs.push(alloc.alloc());
    }

    let mut state = PdfBuildState::new(alloc);

    #[derive(Clone)]
    enum PdfLinkTarget {
        ExternalUri(String),
        InternalAnchor(String),
    }

    struct BuiltPage {
        width_pt: f32,
        height_pt: f32,
        compressed_stream: Vec<u8>,
        fonts: BTreeMap<String, Ref>,
        xobjects: BTreeMap<String, Ref>,
        ext_gstates: BTreeMap<String, Ref>,
        shadings: BTreeMap<String, Ref>,
        links: Vec<([f64; 4], PdfLinkTarget)>,
    }

    let mut built_pages = Vec::with_capacity(pages.len());
    let mut bookmarks: Vec<(usize, u8, f64, String)> = Vec::new();
    let mut anchors: HashMap<String, (usize, f64)> = HashMap::new();

    for (page_idx, page) in pages.iter().enumerate() {
        if !page.width_pt.is_finite()
            || !page.height_pt.is_finite()
            || page.width_pt <= 0.0
            || page.height_pt <= 0.0
        {
            return Err(format!(
                "invalid page dimensions ({}x{}) on page {}",
                page.width_pt, page.height_pt, page.page_index
            ));
        }

        let mut page_links: Vec<([f64; 4], PdfLinkTarget)> = Vec::new();
        for cmd in &page.cmds {
            match cmd {
                SceneCmd::LinkAnnotation { bbox_pt, uri } => {
                    let trimmed = uri.trim();
                    let lower = trimmed.to_ascii_lowercase();
                    if bbox_pt[2] > bbox_pt[0] && bbox_pt[3] > bbox_pt[1] {
                        if let Some(anchor) = trimmed.strip_prefix('#')
                            && !anchor.trim().is_empty()
                        {
                            page_links.push((
                                *bbox_pt,
                                PdfLinkTarget::InternalAnchor(anchor.trim().to_ascii_lowercase()),
                            ));
                        } else if lower.starts_with("http://")
                            || lower.starts_with("https://")
                            || lower.starts_with("mailto:")
                        {
                            page_links
                                .push((*bbox_pt, PdfLinkTarget::ExternalUri(trimmed.to_string())));
                        }
                    }
                }
                SceneCmd::OutlineBookmark { title, level, y_pt } => {
                    let t = title.trim();
                    if !t.is_empty() {
                        bookmarks.push((page_idx, (*level).clamp(1, 6), *y_pt, t.to_string()));
                    }
                }
                SceneCmd::NamedAnchor { name, y_pt } => {
                    let key = name.trim().to_ascii_lowercase();
                    if !key.is_empty() {
                        anchors.entry(key).or_insert((page_idx, *y_pt));
                    }
                }
                _ => {}
            }
        }

        let page_w = page.width_pt;
        let page_h = page.height_pt;
        let mut content = Content::new();
        let mut page_fonts = BTreeMap::new();
        let mut page_xobjects = BTreeMap::new();
        let mut page_gs = BTreeMap::new();
        let mut page_shadings = BTreeMap::new();
        let mut open_clips = 0usize;

        emit_scene_cmds_pdf(
            &mut content,
            &page.cmds,
            media,
            page_w,
            page_h,
            fonts,
            &mut state,
            &mut page_fonts,
            &mut page_xobjects,
            &mut page_gs,
            &mut page_shadings,
            &mut open_clips,
            0,
        );

        while open_clips > 0 {
            content.restore_state();
            open_clips -= 1;
        }

        let raw_stream = content.finish();
        let compressed_stream = flate_compress(raw_stream.as_slice())?;

        built_pages.push(BuiltPage {
            width_pt: page.width_pt as f32,
            height_pt: page.height_pt as f32,
            compressed_stream,
            fonts: page_fonts,
            xobjects: page_xobjects,
            ext_gstates: page_gs,
            shadings: page_shadings,
            links: page_links,
        });
    }

    // Resolve internal #anchor links against collected NamedAnchors, keeping only valid link annotations
    for bp in &mut built_pages {
        bp.links.retain(|(_, target)| match target {
            PdfLinkTarget::ExternalUri(_) => true,
            PdfLinkTarget::InternalAnchor(key) => anchors.contains_key(key),
        });
    }

    let mut alloc = state.alloc;
    let outlines_ref = if bookmarks.is_empty() {
        None
    } else {
        Some(alloc.alloc())
    };
    let bookmark_refs: Vec<Ref> = bookmarks.iter().map(|_| alloc.alloc()).collect();
    let page_annot_refs: Vec<Vec<Ref>> = built_pages
        .iter()
        .map(|bp| bp.links.iter().map(|_| alloc.alloc()).collect())
        .collect();

    let mut pdf = Pdf::new();
    {
        let mut cat = pdf.catalog(catalog_ref);
        cat.pages(pages_ref);
        if let Some(oref) = outlines_ref {
            cat.outlines(oref);
        }
        cat.finish();
    }
    pdf.pages(pages_ref)
        .kids(page_refs.iter().copied())
        .count(page_refs.len() as i32);

    // Write ExtGState resources
    for ((fill_a, stroke_a), _, gs_ref) in &state.ext_gstate_list {
        let mut gs = pdf.ext_graphics(*gs_ref);
        gs.non_stroking_alpha(f32::from(*fill_a) / 255.0);
        gs.stroking_alpha(f32::from(*stroke_a) / 255.0);
        gs.finish();
    }

    // Write Shading resources + functions
    for sh in &state.shadings {
        match &sh.spec {
            ShadingSpec::Axial { coords, stops } => {
                let func_ref = write_gradient_function(&mut pdf, &mut alloc, stops);
                let mut fsh = pdf.function_shading(sh.shading_ref);
                fsh.shading_type(FunctionShadingType::Axial);
                fsh.color_space().device_rgb();
                fsh.coords(*coords);
                fsh.extend([true, true]);
                fsh.function(func_ref);
                fsh.finish();
            }
            ShadingSpec::Radial { coords, stops } => {
                let func_ref = write_gradient_function(&mut pdf, &mut alloc, stops);
                let mut fsh = pdf.function_shading(sh.shading_ref);
                fsh.shading_type(FunctionShadingType::Radial);
                fsh.color_space().device_rgb();
                fsh.coords(*coords);
                fsh.extend([true, true]);
                fsh.function(func_ref);
                fsh.finish();
            }
        }
    }

    // Write Image XObjects (+ SMask streams)
    for img in &state.images {
        match &img.kind {
            EmbeddedImageKind::Jpeg {
                raw,
                width,
                height,
                gray,
            } => {
                let mut xobj = pdf.image_xobject(img.xobj_ref, raw);
                xobj.filter(Filter::DctDecode);
                xobj.width(*width as i32);
                xobj.height(*height as i32);
                if *gray {
                    xobj.color_space().device_gray();
                } else {
                    xobj.color_space().device_rgb();
                }
                xobj.bits_per_component(8);
                xobj.finish();
            }
            EmbeddedImageKind::FlateRgb {
                rgb_zlib,
                smask_zlib,
                smask_ref,
                width,
                height,
            } => {
                if let (Some(mask_data), Some(mask_id)) = (smask_zlib, smask_ref) {
                    let mut smask = pdf.image_xobject(*mask_id, mask_data);
                    smask.filter(Filter::FlateDecode);
                    smask.width(*width as i32);
                    smask.height(*height as i32);
                    smask.color_space().device_gray();
                    smask.bits_per_component(8);
                    smask.finish();
                }
                let mut xobj = pdf.image_xobject(img.xobj_ref, rgb_zlib);
                xobj.filter(Filter::FlateDecode);
                xobj.width(*width as i32);
                xobj.height(*height as i32);
                xobj.color_space().device_rgb();
                xobj.bits_per_component(8);
                if let Some(mask_id) = smask_ref {
                    xobj.s_mask(*mask_id);
                }
                xobj.finish();
            }
        }
    }

    // Write Standard 14 Type1 fallback fonts (zero-font environments)
    for &(base_name, _, font_ref) in &state.std_type1_list {
        let mut f = pdf.type1_font(font_ref);
        f.base_font(Name(base_name.as_bytes()));
        f.encoding_predefined(Name(b"WinAnsiEncoding"));
        f.finish();
    }

    // Write built-in Type0 CJK fallback font (STSong-Light / UniGB-UTF16-H)
    if let Some((_, type0_ref, cid_ref, desc_ref)) = &state.std_cjk {
        let cjk_sys = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"GB1"),
            supplement: 4,
        };
        let mut fd = pdf.font_descriptor(*desc_ref);
        fd.name(Name(b"STSong-Light"));
        fd.flags(FontFlags::SERIF | FontFlags::SYMBOLIC);
        fd.bbox(Rect::new(-250.0, -250.0, 1000.0, 1000.0));
        fd.italic_angle(0.0);
        fd.ascent(880.0);
        fd.descent(-120.0);
        fd.cap_height(700.0);
        fd.stem_v(80.0);
        fd.finish();

        let mut cid = pdf.cid_font(*cid_ref);
        cid.subtype(CidFontType::Type0);
        cid.base_font(Name(b"STSong-Light"));
        cid.system_info(cjk_sys);
        cid.font_descriptor(*desc_ref);
        cid.default_width(1000.0);
        cid.finish();

        let mut t0 = pdf.type0_font(*type0_ref);
        t0.base_font(Name(b"STSong-Light"));
        t0.encoding_predefined(Name(b"UniGB-UTF16-H"));
        t0.descendant_font(*cid_ref);
        t0.finish();
    }

    // Write Type0 /Identity-H CIDFontType2 embedded TrueType fonts
    let sys_info = SystemInfo {
        registry: Str(b"Adobe"),
        ordering: Str(b"Identity"),
        supplement: 0,
    };
    for font in &state.fonts {
        let subset_res =
            subsetter::subset(&font.loaded.data, font.loaded.face_index, &font.remapper);
        let (ttf_bytes, used_identity_map): (&[u8], bool) = match &subset_res {
            Ok(subset_ttf) => (subset_ttf.as_slice(), true),
            Err(_) => (font.loaded.data.as_slice(), false),
        };
        let compressed_ttf = flate_compress(ttf_bytes)?;
        pdf.stream(font.font_file_ref, &compressed_ttf)
            .filter(Filter::FlateDecode)
            .pair(Name(b"Length1"), ttf_bytes.len() as i32);

        if !used_identity_map {
            // Fallback CIDToGIDMap stream mapping remapped CIDs -> original TrueType GIDs
            let mut map_bytes = Vec::with_capacity(usize::from(font.remapper.num_gids()) * 2);
            for old_gid in font.remapper.remapped_gids() {
                map_bytes.extend_from_slice(&old_gid.to_be_bytes());
            }
            let map_zlib = flate_compress(&map_bytes)?;
            pdf.stream(font.cid_to_gid_ref, &map_zlib)
                .filter(Filter::FlateDecode);
        }

        let upm = f32::from(font.loaded.units_per_em).max(1.0);
        let scale_1000 = 1000.0 / upm;
        let (bbox, italic_angle, ascent, descent, cap_height, flags) =
            if let Ok(face) = Face::parse(&font.loaded.data, font.loaded.face_index) {
                let bb = face.global_bounding_box();
                let rect = Rect::new(
                    f32::from(bb.x_min) * scale_1000,
                    f32::from(bb.y_min) * scale_1000,
                    f32::from(bb.x_max) * scale_1000,
                    f32::from(bb.y_max) * scale_1000,
                );
                let asc = f32::from(face.ascender()) * scale_1000;
                let desc = f32::from(face.descender()) * scale_1000;
                let cap = face
                    .capital_height()
                    .map(|c| f32::from(c) * scale_1000)
                    .unwrap_or(asc * 0.75);
                let mut fl = FontFlags::SYMBOLIC;
                if face.is_italic() || face.is_oblique() {
                    fl |= FontFlags::ITALIC;
                }
                if face.is_monospaced() {
                    fl |= FontFlags::FIXED_PITCH;
                }
                (rect, face.italic_angle(), asc, desc, cap, fl)
            } else {
                (
                    Rect::new(0.0, -250.0, 1000.0, 1000.0),
                    0.0,
                    800.0,
                    -200.0,
                    700.0,
                    FontFlags::SYMBOLIC,
                )
            };

        let mut fd = pdf.font_descriptor(font.desc_ref);
        fd.name(Name(font.ps_name.as_bytes()));
        fd.flags(flags);
        fd.bbox(bbox);
        fd.italic_angle(italic_angle);
        fd.ascent(ascent);
        fd.descent(descent);
        fd.cap_height(cap_height);
        fd.stem_v(80.0);
        fd.font_file2(font.font_file_ref);
        fd.finish();

        // Build /ToUnicode CMap mapping every used GlyphId to UTF-16BE
        let mut cmap = UnicodeCmap::<u16>::new(Name(b"Adobe-Identity-UCS"), sys_info);
        for (&gid, &(ch, _)) in &font.used_glyphs {
            cmap.pair(gid, ch);
        }
        let cmap_buf = cmap.finish();
        let cmap_zlib = flate_compress(cmap_buf.as_slice())?;
        pdf.stream(font.to_unicode_ref, &cmap_zlib)
            .filter(Filter::FlateDecode);

        // Write CIDFontType2 dictionary with /W widths for consecutive glyph ranges
        let mut cid = pdf.cid_font(font.cid_ref);
        cid.subtype(CidFontType::Type2);
        cid.base_font(Name(font.ps_name.as_bytes()));
        cid.system_info(sys_info);
        cid.font_descriptor(font.desc_ref);
        cid.default_width(1000.0);
        if used_identity_map {
            cid.cid_to_gid_map_predefined(Name(b"Identity"));
        } else {
            cid.cid_to_gid_map_stream(font.cid_to_gid_ref);
        }
        if !font.used_glyphs.is_empty() {
            let mut widths_w = cid.widths();
            let mut run_start: Option<u16> = None;
            let mut run_last: u16 = 0;
            let mut run_vals: Vec<f32> = Vec::new();
            for (&gid, &(_, w)) in &font.used_glyphs {
                if let Some(st) = run_start {
                    if gid == run_last.saturating_add(1) {
                        run_vals.push(w);
                        run_last = gid;
                    } else {
                        widths_w.consecutive(st, run_vals.iter().copied());
                        run_start = Some(gid);
                        run_last = gid;
                        run_vals.clear();
                        run_vals.push(w);
                    }
                } else {
                    run_start = Some(gid);
                    run_last = gid;
                    run_vals.push(w);
                }
            }
            if let Some(st) = run_start {
                widths_w.consecutive(st, run_vals.iter().copied());
            }
            widths_w.finish();
        }
        cid.finish();

        // Write Type0 composite font
        let mut t0 = pdf.type0_font(font.type0_ref);
        t0.base_font(Name(font.ps_name.as_bytes()));
        t0.encoding_predefined(Name(b"Identity-H"));
        t0.descendant_font(font.cid_ref);
        t0.to_unicode(font.to_unicode_ref);
        t0.finish();
    }

    // Write document outline bookmark tree (/Outlines) when headings/slides are present
    if let Some(oref) = outlines_ref
        && let (Some(&first_ref), Some(&last_ref)) = (bookmark_refs.first(), bookmark_refs.last())
    {
        pdf.outline(oref)
            .first(first_ref)
            .last(last_ref)
            .count(bookmarks.len() as i32);
        for (bi, (pidx, _level, y_pt, title)) in bookmarks.iter().enumerate() {
            let mut item = pdf.outline_item(bookmark_refs[bi]);
            item.parent(oref);
            item.title(TextStr(title));
            if bi > 0 {
                item.prev(bookmark_refs[bi - 1]);
            }
            if bi + 1 < bookmark_refs.len() {
                item.next(bookmark_refs[bi + 1]);
            }
            let page_h = f64::from(built_pages[*pidx].height_pt);
            let y_pdf = pdf_y((*y_pt).clamp(0.0, page_h), page_h);
            item.dest().page(page_refs[*pidx]).xyz(0.0, y_pdf, None);
            item.finish();
        }
    }

    // Write each page stream, link annotations & page dictionary
    for (i, bp) in built_pages.iter().enumerate() {
        pdf.stream(content_refs[i], &bp.compressed_stream)
            .filter(Filter::FlateDecode);

        let page_h = f64::from(bp.height_pt);
        for (li, (bbox_pt, target)) in bp.links.iter().enumerate() {
            let mut annot = pdf.annotation(page_annot_refs[i][li]);
            annot.subtype(AnnotationType::Link);
            annot.rect(Rect::new(
                bbox_pt[0] as f32,
                pdf_y(bbox_pt[3], page_h),
                bbox_pt[2] as f32,
                pdf_y(bbox_pt[1], page_h),
            ));
            annot.border(0.0, 0.0, 0.0, None);
            match target {
                PdfLinkTarget::ExternalUri(uri) => {
                    annot
                        .action()
                        .action_type(ActionType::Uri)
                        .uri(Str(uri.as_bytes()));
                }
                PdfLinkTarget::InternalAnchor(key) => {
                    if let Some(&(target_page, target_y)) = anchors.get(key) {
                        let target_h = f64::from(built_pages[target_page].height_pt);
                        let y_pdf = pdf_y(target_y.clamp(0.0, target_h), target_h);
                        annot
                            .action()
                            .action_type(ActionType::GoTo)
                            .destination()
                            .page(page_refs[target_page])
                            .xyz(0.0, y_pdf, None);
                    }
                }
            }
            annot.finish();
        }

        let mut page_w = pdf.page(page_refs[i]);
        page_w.parent(pages_ref);
        page_w.media_box(Rect::new(0.0, 0.0, bp.width_pt, bp.height_pt));
        page_w.contents(content_refs[i]);
        if !page_annot_refs[i].is_empty() {
            page_w.annotations(page_annot_refs[i].iter().copied());
        }
        {
            let mut res = page_w.resources();
            if !bp.fonts.is_empty() {
                let mut fdict = res.fonts();
                for (name, r) in &bp.fonts {
                    fdict.pair(Name(name.as_bytes()), *r);
                }
                fdict.finish();
            }
            if !bp.xobjects.is_empty() {
                let mut xdict = res.x_objects();
                for (name, r) in &bp.xobjects {
                    xdict.pair(Name(name.as_bytes()), *r);
                }
                xdict.finish();
            }
            if !bp.ext_gstates.is_empty() {
                let mut gdict = res.ext_g_states();
                for (name, r) in &bp.ext_gstates {
                    gdict.pair(Name(name.as_bytes()), *r);
                }
                gdict.finish();
            }
            if !bp.shadings.is_empty() {
                let mut sdict = res.shadings();
                for (name, r) in &bp.shadings {
                    sdict.pair(Name(name.as_bytes()), *r);
                }
                sdict.finish();
            }
            res.finish();
        }
        page_w.finish();
    }

    Ok(pdf.finish())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn zero_font_pdf_export_emits_builtin_latin_and_cjk_fallback_fonts() {
        let page = ScenePage {
            page_index: 0,
            name: "Slide 1".to_string(),
            width_pt: 400.0,
            height_pt: 200.0,
            cmds: vec![SceneCmd::DrawText(SceneText {
                text: "oxpage 纯 Rust 引擎".to_string(),
                font: "Microsoft YaHei".to_string(),
                size_pt: 18.0,
                color: Rgba::BLACK,
                bold: true,
                italic: false,
                x_pt: 24.0,
                y_baseline_pt: 60.0,
                width_pt: 200.0,
                transform: Affine2D::identity(),
            })],
        };
        let media = HashMap::new();
        let mut empty_fonts = FontManager::new_empty();
        let pdf = render_scene_pages_pdf(&[page], &media, &mut empty_fonts).expect("pdf bytes");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        let raw = String::from_utf8_lossy(&pdf);
        assert!(
            raw.contains("/Helvetica-Bold"),
            "missing Helvetica fallback"
        );
        assert!(raw.contains("/STSong-Light"), "missing CJK fallback");
        assert!(raw.contains("/UniGB-UTF16-H"), "missing CJK encoding");
    }

    #[test]
    fn subsetted_pdf_shrinks_embedded_truetype_font_dramatically() {
        let font_path = std::path::Path::new("../../assets/fonts/DejaVuSans.ttf");
        let Ok(ttf_bytes) = std::fs::read(font_path) else {
            return;
        };
        let mut fonts = FontManager::new_empty();
        fonts.load_font_bytes(ttf_bytes.clone());

        let page = ScenePage {
            page_index: 0,
            name: "Subset Test".to_string(),
            width_pt: 400.0,
            height_pt: 200.0,
            cmds: vec![SceneCmd::DrawText(SceneText {
                text: "Hello oxpage v0.2!".to_string(),
                font: "DejaVu Sans".to_string(),
                size_pt: 18.0,
                color: Rgba::BLACK,
                bold: false,
                italic: false,
                x_pt: 24.0,
                y_baseline_pt: 60.0,
                width_pt: 200.0,
                transform: Affine2D::identity(),
            })],
        };
        let media = HashMap::new();
        let pdf = render_scene_pages_pdf(&[page], &media, &mut fonts).expect("subsetted pdf");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        // Full compressed DejaVuSans.ttf is ~380 KB; subsetted PDF for 18 chars should be < 25 KB!
        assert!(
            pdf.len() < 25_000,
            "expected subsetted PDF < 25 KB (original TTF is {} bytes), got {} bytes",
            ttf_bytes.len(),
            pdf.len()
        );
    }

    #[test]
    fn pdf_export_emits_clickable_hyperlink_annotations_and_outline_bookmarks() {
        let page1 = ScenePage {
            page_index: 0,
            name: "Page 1".to_string(),
            width_pt: 595.0,
            height_pt: 842.0,
            cmds: vec![
                SceneCmd::OutlineBookmark {
                    title: "Executive Summary".to_string(),
                    level: 1,
                    y_pt: 72.0,
                },
                SceneCmd::DrawText(SceneText {
                    text: "Visit oxpage.cc".to_string(),
                    font: "Helvetica".to_string(),
                    size_pt: 12.0,
                    color: Rgba::rgb(0x25, 0x63, 0xEB),
                    bold: false,
                    italic: false,
                    x_pt: 72.0,
                    y_baseline_pt: 110.0,
                    width_pt: 96.0,
                    transform: Affine2D::identity(),
                }),
                SceneCmd::LinkAnnotation {
                    bbox_pt: [72.0, 96.0, 168.0, 114.0],
                    uri: "https://oxpage.cc/".to_string(),
                },
                // Unsafe URI must be stripped silently
                SceneCmd::LinkAnnotation {
                    bbox_pt: [72.0, 120.0, 168.0, 134.0],
                    uri: "javascript:alert(1)".to_string(),
                },
            ],
        };
        let page2 = ScenePage {
            page_index: 1,
            name: "Page 2".to_string(),
            width_pt: 595.0,
            height_pt: 842.0,
            cmds: vec![SceneCmd::OutlineBookmark {
                title: "Financial Appendix".to_string(),
                level: 1,
                y_pt: 72.0,
            }],
        };

        let media = HashMap::new();
        let mut fonts = FontManager::new_empty();
        let pdf = render_scene_pages_pdf(&[page1, page2], &media, &mut fonts)
            .expect("pdf with links and outlines");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        let raw = String::from_utf8_lossy(&pdf);
        assert!(raw.contains("/Subtype /Link"), "missing Link annotation");
        assert!(
            raw.contains("/URI (https://oxpage.cc/)"),
            "missing safe external URI action"
        );
        assert!(
            !raw.contains("javascript:alert"),
            "unsafe javascript URI must be stripped"
        );
        assert!(
            raw.contains("/Outlines"),
            "missing PDF /Outlines catalog entry"
        );
        assert!(
            raw.contains("Executive Summary") && raw.contains("Financial Appendix"),
            "missing outline bookmark titles"
        );
    }

    #[test]
    fn pdf_export_emits_internal_anchor_goto_links() {
        let page1 = ScenePage {
            page_index: 0,
            name: "Page 1".to_string(),
            width_pt: 595.0,
            height_pt: 842.0,
            cmds: vec![SceneCmd::LinkAnnotation {
                bbox_pt: [72.0, 100.0, 190.0, 116.0],
                uri: "#appendix_a".to_string(),
            }],
        };
        let page2 = ScenePage {
            page_index: 1,
            name: "Page 2".to_string(),
            width_pt: 595.0,
            height_pt: 842.0,
            cmds: vec![SceneCmd::NamedAnchor {
                name: "Appendix_A".to_string(),
                y_pt: 90.0,
            }],
        };
        let media = HashMap::new();
        let mut fonts = FontManager::new_empty();
        let pdf = render_scene_pages_pdf(&[page1, page2], &media, &mut fonts)
            .expect("pdf with internal goto link");
        let raw = String::from_utf8_lossy(&pdf);
        assert!(raw.contains("/Subtype /Link"));
        assert!(
            raw.contains("/S /GoTo") && raw.contains("/XYZ"),
            "internal #anchor link must emit /S /GoTo /D [... /XYZ ...] destination"
        );
    }
}
