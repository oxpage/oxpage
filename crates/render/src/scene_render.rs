//! Unified vector (SVG) + raster (tiny-skia PNG) renderer for ScenePage (PPTX, XLSX, Charts).
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use crate::effects::{build_outer_effect_pixmap, composite_effect_layer};
use crate::emf_wmf::{decode_metafile_to_scene, extract_emf_bitmap_png, is_emf, is_wmf};
use base64::Engine as _;
use oxpage_font::FontManager;
use oxpage_model::{
    Affine2D, FillStyle, GradientPathKind, GradientStop, PathOp, Rgba, SceneCmd, SceneEffect,
    ScenePage, SceneText, SecurityLimits, StrokeStyle, validate_canvas_dims,
};
use std::collections::HashMap;
use std::fmt::Write as _;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop as SkStop, IntSize, LineCap, LinearGradient, Mask,
    Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, Point, RadialGradient, SpreadMode,
    Stroke, StrokeDash, Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

const MAX_EFFECT_DEPTH: usize = 16;
const MAX_METAFILE_NEST_DEPTH: usize = 4;

struct SkiaOutline {
    pb: PathBuilder,
}

impl OutlineBuilder for SkiaOutline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

/// Detect whether raw image bytes appear to be an SVG document (`<svg` or `<?xml`).
pub(crate) fn is_svg_bytes(raw: &[u8]) -> bool {
    let trimmed = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    let trimmed = trimmed
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|i| &trimmed[i..])
        .unwrap_or(&[]);
    if trimmed.len() < 4 {
        return false;
    }
    let prefix_len = trimmed.len().min(512);
    let head = &trimmed[..prefix_len];
    if head.len() >= 4 && head[..4].eq_ignore_ascii_case(b"<svg") {
        return true;
    }
    if head.len() >= 5 && head[..5].eq_ignore_ascii_case(b"<?xml") {
        return head.windows(4).any(|w| w.eq_ignore_ascii_case(b"<svg"));
    }
    false
}

/// Rasterize SVG bytes directly into a premultiplied RGBA `tiny_skia::Pixmap` using `resvg`.
///
/// Security: disables `usvg`'s default string href filesystem resolver so untrusted SVGs embedded
/// inside Office documents can never read host files, and enforces a 16 MiB cap on inline `data:` images.
pub fn svg_to_pixmap(bytes: &[u8], target_w: u32, target_h: u32) -> Option<Pixmap> {
    const MAX_EMBEDDED_SVG_IMAGE_BYTES: usize = 16 * 1024 * 1024;
    let limits = SecurityLimits::default();
    if bytes.len() as u64 > limits.max_entry_uncompressed_bytes {
        return None;
    }
    let default_data_resolver = resvg::usvg::ImageHrefResolver::default_data_resolver();
    let opt = resvg::usvg::Options {
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(move |mime, data, opts| {
                if data.len() > MAX_EMBEDDED_SVG_IMAGE_BYTES {
                    return None;
                }
                default_data_resolver(mime, data, opts)
            }),
            resolve_string: Box::new(|_href: &str, _opts: &resvg::usvg::Options| None),
        },
        ..resvg::usvg::Options::default()
    };
    let tree = resvg::usvg::Tree::from_data(bytes, &opt).ok()?;
    let svg_size = tree.size();
    let sw = svg_size.width();
    let sh = svg_size.height();
    if !sw.is_finite() || !sh.is_finite() || sw <= 0.0 || sh <= 0.0 {
        return None;
    }

    let max_dim = limits.max_canvas_dim_px.min(4_096);
    let pw = target_w.clamp(1, max_dim);
    let ph = target_h.clamp(1, max_dim);
    if u64::from(pw).saturating_mul(u64::from(ph)) > limits.max_canvas_pixels {
        return None;
    }

    let mut rpix = resvg::tiny_skia::Pixmap::new(pw, ph)?;
    let sx = (pw as f32) / sw;
    let sy = (ph as f32) / sh;
    let tf = resvg::tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, tf, &mut rpix.as_mut());

    let size = IntSize::from_wh(pw, ph)?;
    Pixmap::from_vec(rpix.data().to_vec(), size)
}

/// Rasterize SVG bytes into an un-premultiplied RGBA image using `resvg`.
pub(crate) fn rasterize_svg_to_rgba(
    raw: &[u8],
    target_w: u32,
    target_h: u32,
) -> Option<image::RgbaImage> {
    let pix = svg_to_pixmap(raw, target_w, target_h)?;
    let pw = pix.width();
    let ph = pix.height();
    let data = pix.data();
    let mut out = Vec::with_capacity(data.len());
    for px in data.as_chunks::<4>().0 {
        let a = px[3];
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(px);
        } else {
            let af = f32::from(a) / 255.0;
            let r = (f32::from(px[0]) / af).round().clamp(0.0, 255.0) as u8;
            let g = (f32::from(px[1]) / af).round().clamp(0.0, 255.0) as u8;
            let b = (f32::from(px[2]) / af).round().clamp(0.0, 255.0) as u8;
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    image::RgbaImage::from_raw(pw, ph, out)
}

/// Compute effective destination rectangle and positive source crop fractions from `bbox_pt` and `crop`.
/// Negative `crop` edges (`a:srcRect` negative l/t/r/b) inset the destination rectangle inside `bbox_pt`
/// by `(-crop_edge) * dst_span`, matching PresentationML padding behavior.
pub(crate) fn compute_image_crop_and_dst(
    bbox_pt: [f64; 4],
    crop: [f64; 4],
) -> ([f64; 4], [f64; 4]) {
    let span_x = (bbox_pt[2] - bbox_pt[0]).max(0.0);
    let span_y = (bbox_pt[3] - bbox_pt[1]).max(0.0);

    let pad_l = (-crop[0]).max(0.0);
    let pad_t = (-crop[1]).max(0.0);
    let pad_r = (-crop[2]).max(0.0);
    let pad_b = (-crop[3]).max(0.0);

    let (eff_l, eff_r) = if pad_l + pad_r >= 0.98 {
        let denom = 1.0 + pad_l + pad_r;
        (pad_l / denom, pad_r / denom)
    } else {
        (pad_l, pad_r)
    };
    let (eff_t, eff_b) = if pad_t + pad_b >= 0.98 {
        let denom = 1.0 + pad_t + pad_b;
        (pad_t / denom, pad_b / denom)
    } else {
        (pad_t, pad_b)
    };

    let dst_x0 = bbox_pt[0] + eff_l * span_x;
    let dst_y0 = bbox_pt[1] + eff_t * span_y;
    let dst_x1 = (bbox_pt[2] - eff_r * span_x).max(dst_x0 + 0.1);
    let dst_y1 = (bbox_pt[3] - eff_b * span_y).max(dst_y0 + 0.1);

    let src_crop = [
        crop[0].clamp(0.0, 0.95),
        crop[1].clamp(0.0, 0.95),
        crop[2].clamp(0.0, 0.95),
        crop[3].clamp(0.0, 0.95),
    ];

    ([dst_x0, dst_y0, dst_x1, dst_y1], src_crop)
}

/// Convert an RGBA image to grayscale in-place using ITU-R BT.709 luminance weights
/// (`Y = 0.2126*R + 0.7152*G + 0.0722*B`) while preserving the original alpha channel.
pub(crate) fn apply_grayscale_rgba(rgba: &mut image::RgbaImage) {
    let (wr, wg, wb) = Rgba::BT709_GRAY_WEIGHTS;
    for px in rgba.pixels_mut() {
        let y = (wr * f64::from(px[0]) + wg * f64::from(px[1]) + wb * f64::from(px[2]))
            .round()
            .clamp(0.0, 255.0) as u8;
        px[0] = y;
        px[1] = y;
        px[2] = y;
    }
}

/// Apply `alpha` and `grayscale` adjustments to decoded metafile vector commands.
pub(crate) fn apply_color_modifiers_to_cmds(cmds: &mut [SceneCmd], alpha: f32, grayscale: bool) {
    let alpha_clamped = alpha.clamp(0.0, 1.0);
    if !grayscale && (alpha_clamped - 1.0).abs() < 1e-4 {
        return;
    }
    let mod_color = |c: Rgba| -> Rgba {
        let c = if grayscale { c.to_grayscale() } else { c };
        let a = (f32::from(c.a) * alpha_clamped).round().clamp(0.0, 255.0) as u8;
        Rgba::new(c.r, c.g, c.b, a)
    };
    for cmd in cmds.iter_mut() {
        match cmd {
            SceneCmd::FillPath { fill, .. } => match fill {
                FillStyle::None => {}
                FillStyle::Solid(c) => *c = mod_color(*c),
                FillStyle::LinearGradient { stops, .. }
                | FillStyle::RadialGradient { stops, .. }
                | FillStyle::PathGradient { stops, .. } => {
                    for s in stops.iter_mut() {
                        s.color = mod_color(s.color);
                    }
                }
                FillStyle::Pattern { fg, bg, .. } => {
                    *fg = mod_color(*fg);
                    *bg = mod_color(*bg);
                }
            },
            SceneCmd::StrokePath { stroke, .. } => {
                stroke.color = mod_color(stroke.color);
            }
            SceneCmd::DrawText(t) => {
                t.color = mod_color(t.color);
            }
            _ => {}
        }
    }
}

fn bitmask_8x8_for_preset(preset: &str) -> [u8; 8] {
    match preset {
        // Percentage stipples (exact Office / GDI+ / PresentationML 8x8 bitmasks)
        "pct5" => [0x80, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00],
        "pct10" => [0x80, 0x00, 0x08, 0x00, 0x80, 0x00, 0x08, 0x00],
        "pct20" => [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00],
        "pct25" => [0x88, 0x22, 0x88, 0x22, 0x88, 0x22, 0x88, 0x22],
        "pct30" => [0xAA, 0x22, 0xAA, 0x88, 0xAA, 0x22, 0xAA, 0x88],
        "pct40" => [0xAA, 0x44, 0xAA, 0x11, 0xAA, 0x44, 0xAA, 0x11],
        "pct50" => [0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55],
        "pct60" => [0x55, 0xBB, 0x55, 0xEE, 0x55, 0xBB, 0x55, 0xEE],
        "pct70" => [0x55, 0xDD, 0x55, 0x77, 0x55, 0xDD, 0x55, 0x77],
        "pct75" => [0x77, 0xDD, 0x77, 0xDD, 0x77, 0xDD, 0x77, 0xDD],
        "pct80" => [0x77, 0xFF, 0xDD, 0xFF, 0x77, 0xFF, 0xDD, 0xFF],
        "pct90" => [0x7F, 0xFF, 0xF7, 0xFF, 0x7F, 0xFF, 0xF7, 0xFF],

        // Horizontal lines
        "ltHorz" | "horz" => [0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00],
        "dkHorz" => [0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00],
        "narHorz" => [0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00],
        "wdHorz" => [0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00],
        "dashHorz" => [0xF0, 0x00, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x00],

        // Vertical lines
        "ltVert" | "vert" => [0x88; 8],
        "dkVert" => [0xCC; 8],
        "narVert" => [0xAA; 8],
        "wdVert" => [0xF0; 8],
        "dashVert" => [0x80, 0x80, 0x80, 0x80, 0x08, 0x08, 0x08, 0x08],

        // Downward diagonals (\)
        "ltDnDiag" | "dnDiag" => [0x88, 0x44, 0x22, 0x11, 0x88, 0x44, 0x22, 0x11],
        "dkDnDiag" => [0xCC, 0x66, 0x33, 0x99, 0xCC, 0x66, 0x33, 0x99],
        "wdDnDiag" => [0xE0, 0x70, 0x38, 0x1C, 0x0E, 0x07, 0x83, 0xC1],
        "dashDnDiag" => [0x80, 0x40, 0x20, 0x10, 0x00, 0x00, 0x00, 0x00],

        // Upward diagonals (/)
        "ltUpDiag" | "upDiag" => [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88],
        "dkUpDiag" => [0x33, 0x66, 0xCC, 0x99, 0x33, 0x66, 0xCC, 0x99],
        "wdUpDiag" => [0x07, 0x0E, 0x1C, 0x38, 0x70, 0xE0, 0xC1, 0x83],
        "dashUpDiag" => [0x00, 0x00, 0x00, 0x00, 0x10, 0x20, 0x40, 0x80],

        // Grids, checks, crosses
        "smGrid" => [0xFF, 0x88, 0x88, 0x88, 0xFF, 0x88, 0x88, 0x88],
        "lgGrid" | "ltGrid" | "dkGrid" => [0xFF, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80],
        "dotGrid" => [0xAA, 0x00, 0x80, 0x00, 0x80, 0x00, 0x80, 0x00],
        "smCheck" => [0x99, 0x66, 0x66, 0x99, 0x99, 0x66, 0x66, 0x99],
        "lgCheck" => [0xF0, 0xF0, 0xF0, 0xF0, 0x0F, 0x0F, 0x0F, 0x0F],
        "diagCross" => [0x81, 0x42, 0x24, 0x18, 0x18, 0x24, 0x42, 0x81],
        "cross" => [0x40, 0xE0, 0x40, 0x00, 0x04, 0x0E, 0x04, 0x00],

        // Bricks & textures
        "horzBrick" => [0xFF, 0x80, 0x80, 0x80, 0xFF, 0x08, 0x08, 0x08],
        "diagBrick" => [0x80, 0x40, 0x20, 0x10, 0x08, 0x14, 0x22, 0x41],
        "weave" => [0x88, 0x54, 0x22, 0x15, 0x88, 0x50, 0x22, 0x05],
        "plaid" => [0xAA, 0x55, 0xAA, 0x55, 0xF0, 0xF0, 0xF0, 0xF0],
        "trellis" => [0xFF, 0x66, 0xFF, 0x99, 0xFF, 0x66, 0xFF, 0x99],
        "zigZag" => [0x81, 0x42, 0x24, 0x18, 0x81, 0x42, 0x24, 0x18],
        "wave" => [0x00, 0x60, 0x90, 0x09, 0x06, 0x00, 0x60, 0x90],
        "sphere" => [0x3C, 0x62, 0x41, 0x81, 0x81, 0x81, 0x42, 0x3C],
        "divot" => [0x00, 0x40, 0x20, 0x40, 0x00, 0x04, 0x02, 0x04],
        "shingle" => [0x84, 0x48, 0x30, 0x10, 0x10, 0x18, 0x24, 0x42],
        "openDmnd" => [0x10, 0x28, 0x44, 0x82, 0x44, 0x28, 0x10, 0x00],
        "solidDmnd" => [0x10, 0x38, 0x7C, 0xFE, 0x7C, 0x38, 0x10, 0x00],
        "dotDmnd" => [0x10, 0x00, 0x44, 0x00, 0x82, 0x00, 0x44, 0x00],
        "smConfetti" => [0x04, 0x40, 0x01, 0x10, 0x02, 0x80, 0x08, 0x20],
        "lgConfetti" => [0x06, 0x06, 0x60, 0x60, 0x03, 0x03, 0x30, 0x30],

        // Clean fallback (50% checkerboard)
        _ => [0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55],
    }
}

fn premul_rgba(c: Rgba) -> [u8; 4] {
    let a = f32::from(c.a) / 255.0;
    let r = (f32::from(c.r) * a).round().clamp(0.0, 255.0) as u8;
    let g = (f32::from(c.g) * a).round().clamp(0.0, 255.0) as u8;
    let b = (f32::from(c.b) * a).round().clamp(0.0, 255.0) as u8;
    [r.min(c.a), g.min(c.a), b.min(c.a), c.a]
}

/// Build an 8×8 premultiplied RGBA pattern tile for an OOXML `a:pattFill` preset.
pub(crate) fn build_pattern_tile(preset: &str, fg: Rgba, bg: Rgba) -> Option<Pixmap> {
    let rows = bitmask_8x8_for_preset(preset);
    let fg_px = premul_rgba(fg);
    let bg_px = premul_rgba(bg);
    let mut data = Vec::with_capacity(8 * 8 * 4);
    for &row in &rows {
        for x in 0..8 {
            let is_fg = (row & (0x80 >> x)) != 0;
            data.extend_from_slice(if is_fg { &fg_px } else { &bg_px });
        }
    }
    let size = IntSize::from_wh(8, 8)?;
    Pixmap::from_vec(data, size)
}

fn ops_to_svg_d(ops: &[PathOp]) -> String {
    let mut d = String::with_capacity(ops.len() * 16);
    for op in ops {
        match *op {
            PathOp::MoveTo(x, y) => {
                let _ = write!(d, "M{x:.2} {y:.2} ");
            }
            PathOp::LineTo(x, y) => {
                let _ = write!(d, "L{x:.2} {y:.2} ");
            }
            PathOp::QuadTo(x1, y1, x, y) => {
                let _ = write!(d, "Q{x1:.2} {y1:.2} {x:.2} {y:.2} ");
            }
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                let _ = write!(d, "C{x1:.2} {y1:.2} {x2:.2} {y2:.2} {x:.2} {y:.2} ");
            }
            PathOp::Close => d.push_str("Z "),
        }
    }
    d
}

fn ops_to_skia_path(ops: &[PathOp], scale: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for op in ops {
        match *op {
            PathOp::MoveTo(x, y) => pb.move_to(x as f32 * scale, y as f32 * scale),
            PathOp::LineTo(x, y) => pb.line_to(x as f32 * scale, y as f32 * scale),
            PathOp::QuadTo(x1, y1, x, y) => pb.quad_to(
                x1 as f32 * scale,
                y1 as f32 * scale,
                x as f32 * scale,
                y as f32 * scale,
            ),
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => pb.cubic_to(
                x1 as f32 * scale,
                y1 as f32 * scale,
                x2 as f32 * scale,
                y2 as f32 * scale,
                x as f32 * scale,
                y as f32 * scale,
            ),
            PathOp::Close => pb.close(),
        }
    }
    pb.finish()
}

fn rgba_to_skia(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn affine_to_skia(m: Affine2D, scale: f32) -> Transform {
    Transform::from_row(
        m.a as f32,
        m.b as f32,
        m.c as f32,
        m.d as f32,
        m.tx as f32 * scale,
        m.ty as f32 * scale,
    )
}

struct SvgEmitState {
    clip_id: usize,
    filter_id: usize,
    open_clips: usize,
    open_effects: usize,
}

fn escape_xml_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn svg_font_family_stack(font: &str) -> String {
    let trimmed = font.trim();
    if trimmed.is_empty() {
        return "sans-serif".to_string();
    }
    if trimmed.contains(',') {
        return escape_xml_attr(trimmed);
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(low.as_str(), "sans-serif" | "serif" | "monospace") {
        return escape_xml_attr(trimmed);
    }
    let generic = if low.contains("mono")
        || low.contains("courier")
        || low.contains("consolas")
        || low.contains("menlo")
        || low.contains("code")
    {
        "monospace"
    } else if low.contains("serif")
        || low.contains("times")
        || low.contains("cambria")
        || low.contains("georgia")
        || low.contains("garamond")
        || low.contains("simsun")
        || low.contains("mincho")
        || low.contains("kaiti")
        || low.contains("fangsong")
        || low.contains("songti")
        || trimmed.contains('宋')
        || trimmed.contains('楷')
        || trimmed.contains('明')
    {
        "serif"
    } else {
        "sans-serif"
    };
    let safe_name = escape_xml_attr(&trimmed.replace('\'', ""));
    format!("'{safe_name}', 'OxPage Sans', 'OxPage CJK', {generic}")
}

/// Guard `textLength` emission so measured multi-character text runs align tightly across
/// browser font substitutions while skipping single-glyph runs and container-width placeholders.
fn should_emit_svg_text_length(text: &str, size_pt: f64, width_pt: f64) -> bool {
    if !size_pt.is_finite() || size_pt <= 0.0 || !width_pt.is_finite() || width_pt <= 0.5 {
        return false;
    }
    if text.chars().count() < 2 || text.trim().is_empty() {
        return false;
    }
    let est_units: f64 = text
        .chars()
        .map(|c| {
            if oxpage_font::is_cjk_char(c) {
                1.0
            } else if c == ' ' {
                0.28
            } else if matches!(
                c,
                'i' | 'l'
                    | 'I'
                    | '1'
                    | '.'
                    | ','
                    | ':'
                    | ';'
                    | '!'
                    | '\''
                    | '|'
                    | 't'
                    | 'f'
                    | 'j'
                    | 'r'
            ) {
                0.30
            } else if matches!(c, 'W' | 'M' | '@') {
                0.82
            } else {
                0.52
            }
        })
        .sum();
    let est_w = (est_units * size_pt).max(size_pt * 0.5);
    let ratio = width_pt / est_w;
    (0.55..=1.55).contains(&ratio)
}

fn emit_svg_cmds(
    svg: &mut String,
    cmds: &[SceneCmd],
    media: &HashMap<String, Vec<u8>>,
    st: &mut SvgEmitState,
    nest_depth: usize,
) {
    for cmd in cmds {
        match cmd {
            SceneCmd::PushClipRect { x, y, w, h } => {
                st.clip_id += 1;
                st.open_clips += 1;
                let id = st.clip_id;
                let _ = writeln!(
                    svg,
                    r#"  <defs><clipPath id="c{id}"><rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}"/></clipPath></defs><g clip-path="url(#c{id})">"#
                );
            }
            SceneCmd::PopClip => {
                if st.open_clips > 0 {
                    st.open_clips -= 1;
                    svg.push_str("  </g>\n");
                }
            }
            SceneCmd::PushEffectLayer { effect, .. } => {
                st.filter_id += 1;
                st.open_effects += 1;
                let id = st.filter_id;
                match effect {
                    SceneEffect::OuterShadow {
                        blur_pt,
                        dist_pt,
                        dir_deg,
                        color,
                    } => {
                        let rad = dir_deg.to_radians();
                        let dx = dist_pt * rad.cos();
                        let dy = dist_pt * rad.sin();
                        let std_dev = (blur_pt * 0.5).max(0.0);
                        let op = f64::from(color.a) / 255.0;
                        let _ = writeln!(
                            svg,
                            r#"  <defs><filter id="ef{id}" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="{dx:.2}" dy="{dy:.2}" stdDeviation="{std_dev:.2}" flood-color="rgb({},{},{})" flood-opacity="{op:.3}"/></filter></defs><g filter="url(#ef{id})">"#,
                            color.r, color.g, color.b
                        );
                    }
                    SceneEffect::InnerShadow {
                        blur_pt,
                        dist_pt,
                        dir_deg,
                        color,
                    } => {
                        let rad = dir_deg.to_radians();
                        let dx = dist_pt * rad.cos();
                        let dy = dist_pt * rad.sin();
                        let std_dev = (blur_pt * 0.5).max(0.0);
                        let op = f64::from(color.a) / 255.0;
                        let _ = writeln!(
                            svg,
                            r#"  <defs><filter id="ef{id}" x="-50%" y="-50%" width="200%" height="200%"><feOffset dx="{dx:.2}" dy="{dy:.2}"/><feGaussianBlur stdDeviation="{std_dev:.2}" result="offblur"/><feComposite operator="out" in="SourceGraphic" in2="offblur" result="inv"/><feFlood flood-color="rgb({},{},{})" flood-opacity="{op:.3}" result="col"/><feComposite operator="in" in="col" in2="inv" result="sh"/><feComposite operator="over" in="sh" in2="SourceGraphic"/></filter></defs><g filter="url(#ef{id})">"#,
                            color.r, color.g, color.b
                        );
                    }
                    SceneEffect::Glow { rad_pt, color } => {
                        let std_dev = (rad_pt * 0.5).max(0.0);
                        let op = f64::from(color.a) / 255.0;
                        let _ = writeln!(
                            svg,
                            r#"  <defs><filter id="ef{id}" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur in="SourceAlpha" stdDeviation="{std_dev:.2}" result="blur"/><feFlood flood-color="rgb({},{},{})" flood-opacity="{op:.3}" result="col"/><feComposite in="col" in2="blur" operator="in" result="glow"/><feMerge><feMergeNode in="glow"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><g filter="url(#ef{id})">"#,
                            color.r, color.g, color.b
                        );
                    }
                    SceneEffect::SoftEdge { rad_pt } => {
                        let std_dev = (rad_pt * 0.5).max(0.0);
                        let _ = writeln!(
                            svg,
                            r#"  <defs><filter id="ef{id}" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur in="SourceAlpha" stdDeviation="{std_dev:.2}" result="blur"/><feComposite in="SourceGraphic" in2="blur" operator="in"/></filter></defs><g filter="url(#ef{id})">"#
                        );
                    }
                    SceneEffect::Reflection { blur_pt, .. } => {
                        let std_dev = (blur_pt * 0.5).max(0.0);
                        let _ = writeln!(
                            svg,
                            r#"  <defs><filter id="ef{id}" x="-20%" y="-20%" width="140%" height="240%"><feGaussianBlur in="SourceGraphic" stdDeviation="{std_dev:.2}" result="refl"/><feMerge><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><g data-effect="reflection" filter="url(#ef{id})">"#
                        );
                    }
                    SceneEffect::Bevel3D {
                        width_pt,
                        height_pt,
                        ..
                    } => {
                        let std_dev = (width_pt.max(*height_pt) * 0.25).clamp(0.5, 8.0);
                        let _ = writeln!(
                            svg,
                            r#"  <defs><filter id="ef{id}" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur in="SourceAlpha" stdDeviation="{std_dev:.2}" result="blur"/><feMerge><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><g data-effect="bevel3d" filter="url(#ef{id})">"#
                        );
                    }
                }
            }
            SceneCmd::PopEffectLayer => {
                if st.open_effects > 0 {
                    st.open_effects -= 1;
                    svg.push_str("  </g>\n");
                }
            }
            SceneCmd::LinkAnnotation { .. }
            | SceneCmd::OutlineBookmark { .. }
            | SceneCmd::NamedAnchor { .. } => {}
            SceneCmd::FillPath { ops, fill, .. } => {
                let d = ops_to_svg_d(ops);
                match fill {
                    FillStyle::None => {}
                    FillStyle::Solid(c) => {
                        let op = f64::from(c.a) / 255.0;
                        let _ = writeln!(
                            svg,
                            r#"  <path d="{d}" fill="rgb({},{},{})" fill-opacity="{op:.3}"/>"#,
                            c.r, c.g, c.b
                        );
                    }
                    FillStyle::LinearGradient { angle_deg, stops } => {
                        if stops.is_empty() {
                            continue;
                        }
                        st.filter_id += 1;
                        let gid = st.filter_id;
                        let rad = angle_deg.to_radians();
                        let dx = rad.cos() * 0.5;
                        let dy = rad.sin() * 0.5;
                        let x1 = (0.5 - dx) * 100.0;
                        let y1 = (0.5 - dy) * 100.0;
                        let x2 = (0.5 + dx) * 100.0;
                        let y2 = (0.5 + dy) * 100.0;
                        let _ = write!(
                            svg,
                            r#"  <defs><linearGradient id="lg{gid}" x1="{x1:.1}%" y1="{y1:.1}%" x2="{x2:.1}%" y2="{y2:.1}%">"#
                        );
                        for s in stops {
                            let pct = (s.pos * 100.0).clamp(0.0, 100.0);
                            let op = f64::from(s.color.a) / 255.0;
                            let _ = write!(
                                svg,
                                r#"<stop offset="{pct:.1}%" stop-color="rgb({},{},{})" stop-opacity="{op:.3}"/>"#,
                                s.color.r, s.color.g, s.color.b
                            );
                        }
                        let _ = writeln!(
                            svg,
                            r#"</linearGradient></defs><path d="{d}" fill="url(#lg{gid})"/>"#
                        );
                    }
                    FillStyle::RadialGradient { cx, cy, r, stops } => {
                        if stops.is_empty() {
                            continue;
                        }
                        st.filter_id += 1;
                        let gid = st.filter_id;
                        let cxp = (cx * 100.0).clamp(0.0, 100.0);
                        let cyp = (cy * 100.0).clamp(0.0, 100.0);
                        let rp = (r * 100.0).clamp(1.0, 200.0);
                        let _ = write!(
                            svg,
                            r#"  <defs><radialGradient id="rg{gid}" cx="{cxp:.1}%" cy="{cyp:.1}%" r="{rp:.1}%">"#
                        );
                        for s in stops {
                            let pct = (s.pos * 100.0).clamp(0.0, 100.0);
                            let op = f64::from(s.color.a) / 255.0;
                            let _ = write!(
                                svg,
                                r#"<stop offset="{pct:.1}%" stop-color="rgb({},{},{})" stop-opacity="{op:.3}"/>"#,
                                s.color.r, s.color.g, s.color.b
                            );
                        }
                        let _ = writeln!(
                            svg,
                            r#"</radialGradient></defs><path d="{d}" fill="url(#rg{gid})"/>"#
                        );
                    }
                    FillStyle::PathGradient { stops, .. } => {
                        if stops.is_empty() {
                            continue;
                        }
                        st.filter_id += 1;
                        let gid = st.filter_id;
                        let _ = write!(
                            svg,
                            r#"  <defs><radialGradient id="rg{gid}" cx="50%" cy="50%" r="70%">"#
                        );
                        for s in stops {
                            let pct = (s.pos * 100.0).clamp(0.0, 100.0);
                            let op = f64::from(s.color.a) / 255.0;
                            let _ = write!(
                                svg,
                                r#"<stop offset="{pct:.1}%" stop-color="rgb({},{},{})" stop-opacity="{op:.3}"/>"#,
                                s.color.r, s.color.g, s.color.b
                            );
                        }
                        let _ = writeln!(
                            svg,
                            r#"</radialGradient></defs><path d="{d}" fill="url(#rg{gid})"/>"#
                        );
                    }
                    FillStyle::Pattern { fg, .. } => {
                        let _ = writeln!(
                            svg,
                            r#"  <path d="{d}" fill="rgb({},{},{})" fill-opacity="0.35"/>"#,
                            fg.r, fg.g, fg.b
                        );
                    }
                }
            }
            SceneCmd::StrokePath { ops, stroke, .. } => {
                let d = ops_to_svg_d(ops);
                let op = f64::from(stroke.color.a) / 255.0;
                let dash_attr = if stroke.dash.is_empty() {
                    String::new()
                } else {
                    let s: Vec<String> = stroke.dash.iter().map(|v| format!("{v:.2}")).collect();
                    format!(r#" stroke-dasharray="{}""#, s.join(","))
                };
                let _ = writeln!(
                    svg,
                    r#"  <path d="{d}" fill="none" stroke="rgb({},{},{})" stroke-opacity="{op:.3}" stroke-width="{:.2}"{dash_attr}/>"#,
                    stroke.color.r, stroke.color.g, stroke.color.b, stroke.width_pt
                );
            }
            SceneCmd::DrawText(t) => {
                let esc = t
                    .text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let font_family = svg_font_family_stack(&t.font);
                let tf_attr = if t.transform == Affine2D::identity() {
                    String::new()
                } else {
                    format!(
                        r#" transform="matrix({:.4} {:.4} {:.4} {:.4} {:.2} {:.2})""#,
                        t.transform.a,
                        t.transform.b,
                        t.transform.c,
                        t.transform.d,
                        t.transform.tx,
                        t.transform.ty
                    )
                };
                let weight = if t.bold { r#" font-weight="bold""# } else { "" };
                let style = if t.italic {
                    r#" font-style="italic""#
                } else {
                    ""
                };
                let text_len_attr = if should_emit_svg_text_length(&t.text, t.size_pt, t.width_pt) {
                    format!(
                        r#" textLength="{:.2}" lengthAdjust="spacingAndGlyphs""#,
                        t.width_pt
                    )
                } else {
                    String::new()
                };
                let _ = writeln!(
                    svg,
                    r#"  <text x="{:.2}" y="{:.2}" xml:space="preserve" font-family="{font_family}" font-size="{:.2}" fill="rgb({},{},{})"{weight}{style}{text_len_attr}{tf_attr}>{esc}</text>"#,
                    t.x_pt, t.y_baseline_pt, t.size_pt, t.color.r, t.color.g, t.color.b
                );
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
                let (dst_bbox, src_crop) = compute_image_crop_and_dst(*bbox_pt, *crop);
                let Some(raw) = media.get(media_key) else {
                    continue;
                };
                if nest_depth < MAX_METAFILE_NEST_DEPTH
                    && (is_emf(raw) || is_wmf(raw))
                    && let Some(mut sub_cmds) = decode_metafile_to_scene(raw, dst_bbox, *transform)
                    && !sub_cmds.is_empty()
                {
                    apply_color_modifiers_to_cmds(&mut sub_cmds, *alpha, *grayscale);
                    svg.push_str("  <g data-metafile=\"vector\">\n");
                    emit_svg_cmds(svg, &sub_cmds, media, st, nest_depth + 1);
                    svg.push_str("  </g>\n");
                    continue;
                }
                let emf_bitmap = if is_emf(raw) {
                    extract_emf_bitmap_png(raw)
                } else {
                    None
                };
                let raw: &[u8] = emf_bitmap.as_deref().unwrap_or(raw.as_slice());

                let has_crop = src_crop.iter().any(|&v| v > 1e-4);
                let direct_mime = if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
                    Some("image/png")
                } else if raw.starts_with(b"\xFF\xD8\xFF") {
                    Some("image/jpeg")
                } else if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
                    Some("image/gif")
                } else if raw.len() >= 12 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WEBP" {
                    Some("image/webp")
                } else if is_svg_bytes(raw) {
                    Some("image/svg+xml")
                } else {
                    None
                };

                let (mime, payload): (&str, std::borrow::Cow<'_, [u8]>) = if !has_crop
                    && !*grayscale
                    && let Some(m) = direct_mime
                {
                    (m, std::borrow::Cow::Borrowed(raw))
                } else {
                    let decoded = if is_svg_bytes(raw) {
                        let tw = ((dst_bbox[2] - dst_bbox[0]).max(1.0) * 2.0).ceil() as u32;
                        let th = ((dst_bbox[3] - dst_bbox[1]).max(1.0) * 2.0).ceil() as u32;
                        rasterize_svg_to_rgba(raw, tw.min(2048), th.min(2048))
                    } else {
                        image::load_from_memory(raw).ok().map(|img| img.to_rgba8())
                    };
                    let Some(mut rgba) = decoded else {
                        continue;
                    };
                    if *grayscale {
                        apply_grayscale_rgba(&mut rgba);
                    }
                    let iw = rgba.width();
                    let ih = rgba.height();
                    if iw == 0 || ih == 0 {
                        continue;
                    }
                    let final_img = if has_crop {
                        let cx0 = (src_crop[0] * f64::from(iw)).round() as u32;
                        let cy0 = (src_crop[1] * f64::from(ih)).round() as u32;
                        let cx1 = (((1.0 - src_crop[2]) * f64::from(iw)).round() as u32)
                            .max(cx0 + 1)
                            .min(iw);
                        let cy1 = (((1.0 - src_crop[3]) * f64::from(ih)).round() as u32)
                            .max(cy0 + 1)
                            .min(ih);
                        image::imageops::crop_imm(&rgba, cx0, cy0, cx1 - cx0, cy1 - cy0).to_image()
                    } else {
                        rgba
                    };
                    let mut buf = std::io::Cursor::new(Vec::new());
                    if image::DynamicImage::ImageRgba8(final_img)
                        .write_to(&mut buf, image::ImageFormat::Png)
                        .is_err()
                    {
                        continue;
                    }
                    ("image/png", std::borrow::Cow::Owned(buf.into_inner()))
                };

                let b64 = base64::engine::general_purpose::STANDARD.encode(payload.as_ref());
                let x = dst_bbox[0];
                let y = dst_bbox[1];
                let w = (dst_bbox[2] - dst_bbox[0]).max(1.0);
                let h = (dst_bbox[3] - dst_bbox[1]).max(1.0);
                let tf_attr = if *transform == Affine2D::identity() {
                    String::new()
                } else {
                    format!(
                        r#" transform="matrix({:.4} {:.4} {:.4} {:.4} {:.2} {:.2})""#,
                        transform.a,
                        transform.b,
                        transform.c,
                        transform.d,
                        transform.tx,
                        transform.ty
                    )
                };
                let opacity_attr = if *alpha < 0.999 {
                    format!(r#" opacity="{:.3}""#, alpha.clamp(0.0, 1.0))
                } else {
                    String::new()
                };

                let mut closed_clip_group = false;
                if let Some(cops) = clip_ops
                    && !cops.is_empty()
                {
                    st.clip_id += 1;
                    let cid = format!("imgc{}", st.clip_id);
                    let cd = ops_to_svg_d(cops);
                    let _ = writeln!(
                        svg,
                        r#"  <defs><clipPath id="{cid}"><path d="{cd}"/></clipPath></defs>"#
                    );
                    let _ = writeln!(svg, r#"  <g clip-path="url(#{cid})">"#);
                    closed_clip_group = true;
                }

                let _ = writeln!(
                    svg,
                    r#"  <image x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" preserveAspectRatio="none" href="data:{mime};base64,{b64}"{opacity_attr}{tf_attr}/>"#
                );
                if closed_clip_group {
                    svg.push_str("  </g>\n");
                }
            }
        }
    }
}

/// Render a `ScenePage` to SVG vector markup (backward-compatible entrypoint without media table).
pub fn render_scene_svg(page: &ScenePage) -> String {
    render_scene_svg_with_media(page, &HashMap::new())
}

/// Render a `ScenePage` to SVG vector markup, expanding any embedded EMF/WMF metafiles in `media`
/// into native vector SVG paths and text, with native browser text selection enabled.
pub fn render_scene_svg_with_media(page: &ScenePage, media: &HashMap<String, Vec<u8>>) -> String {
    let mut svg = String::with_capacity(8192);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.2}pt" height="{:.2}pt" viewBox="0 0 {:.2} {:.2}">"#,
        page.width_pt, page.height_pt, page.width_pt, page.height_pt
    );
    svg.push_str("  <style>path,image{pointer-events:none;user-select:none;-webkit-user-select:none;}text{user-select:text;-webkit-user-select:text;cursor:text;}</style>\n");
    let mut st = SvgEmitState {
        clip_id: 0,
        filter_id: 0,
        open_clips: 0,
        open_effects: 0,
    };
    emit_svg_cmds(&mut svg, &page.cmds, media, &mut st, 0);
    while st.open_effects > 0 {
        st.open_effects -= 1;
        svg.push_str("  </g>\n");
    }
    while st.open_clips > 0 {
        st.open_clips -= 1;
        svg.push_str("  </g>\n");
    }
    svg.push_str("</svg>\n");
    svg
}

/// Render a lightweight transparent selectable text-overlay SVG (`class="oxpage-text-layer"`)
/// aligned 1:1 with `page`'s coordinate space (`viewBox="0 0 width_pt height_pt"`).
///
/// Designed for overlaying on top of PNG rasterized pages or `<canvas>` viewers so users can
/// highlight, search, and copy exact text without duplicating visible vector glyphs.
pub fn render_scene_text_layer_svg(page: &ScenePage) -> String {
    let mut svg = String::with_capacity(2048);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" class="oxpage-text-layer" width="{:.2}pt" height="{:.2}pt" viewBox="0 0 {:.2} {:.2}">"#,
        page.width_pt, page.height_pt, page.width_pt, page.height_pt
    );
    svg.push_str("  <style>text{fill:transparent;fill-opacity:0;user-select:text;-webkit-user-select:text;cursor:text;}</style>\n");
    svg.push_str("  <g class=\"oxpage-text-layer\">\n");
    for cmd in &page.cmds {
        if let SceneCmd::DrawText(t) = cmd {
            if t.text.is_empty() {
                continue;
            }
            let esc = t
                .text
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            let font_family = svg_font_family_stack(&t.font);
            let tf_attr = if t.transform == Affine2D::identity() {
                String::new()
            } else {
                format!(
                    r#" transform="matrix({:.4} {:.4} {:.4} {:.4} {:.2} {:.2})""#,
                    t.transform.a,
                    t.transform.b,
                    t.transform.c,
                    t.transform.d,
                    t.transform.tx,
                    t.transform.ty
                )
            };
            let text_len_attr = if should_emit_svg_text_length(&t.text, t.size_pt, t.width_pt) {
                format!(
                    r#" textLength="{:.2}" lengthAdjust="spacingAndGlyphs""#,
                    t.width_pt
                )
            } else {
                String::new()
            };
            let _ = writeln!(
                svg,
                r#"    <text x="{:.2}" y="{:.2}" xml:space="preserve" font-family="{font_family}" font-size="{:.2}" fill="transparent" fill-opacity="0"{text_len_attr}{tf_attr}>{esc}</text>"#,
                t.x_pt, t.y_baseline_pt, t.size_pt
            );
        }
    }
    svg.push_str("  </g>\n</svg>\n");
    svg
}

fn make_clip_mask(pw: u32, ph: u32, rects: &[[f64; 4]], scale: f32) -> Option<Mask> {
    if rects.is_empty() {
        return None;
    }
    let mut x0 = 0.0f64;
    let mut y0 = 0.0f64;
    let mut x1 = f64::from(pw);
    let mut y1 = f64::from(ph);
    for r in rects {
        x0 = x0.max(r[0] * f64::from(scale));
        y0 = y0.max(r[1] * f64::from(scale));
        x1 = x1.min((r[0] + r[2]) * f64::from(scale));
        y1 = y1.min((r[1] + r[3]) * f64::from(scale));
    }
    let mut mask = Mask::new(pw, ph)?;
    if x1 > x0 && y1 > y0 {
        let mut pb = PathBuilder::new();
        pb.move_to(x0 as f32, y0 as f32);
        pb.line_to(x1 as f32, y0 as f32);
        pb.line_to(x1 as f32, y1 as f32);
        pb.line_to(x0 as f32, y1 as f32);
        pb.close();
        if let Some(p) = pb.finish() {
            mask.fill_path(&p, FillRule::Winding, false, Transform::identity());
        }
    }
    Some(mask)
}

/// Align an axis-aligned filled rectangle (4 orthogonal corners) to integer pixel boundaries
/// (`FillLayer::alignFillPathToPixel`), eliminating sub-pixel anti-aliasing seams between
/// adjacent table cells and solid background blocks.
fn align_axis_aligned_rect_to_pixel(ops: &[PathOp], scale: f32) -> Option<Path> {
    if ops.len() != 5 {
        return None;
    }
    let (x0, y0) = match ops[0] {
        PathOp::MoveTo(x, y) => (x, y),
        _ => return None,
    };
    let (x1, y1) = match ops[1] {
        PathOp::LineTo(x, y) => (x, y),
        _ => return None,
    };
    let (x2, y2) = match ops[2] {
        PathOp::LineTo(x, y) => (x, y),
        _ => return None,
    };
    let (x3, y3) = match ops[3] {
        PathOp::LineTo(x, y) => (x, y),
        _ => return None,
    };
    if !matches!(ops[4], PathOp::Close) {
        return None;
    }
    let eps = 1e-4;
    let is_rect_h_first = (y0 - y1).abs() < eps
        && (x1 - x2).abs() < eps
        && (y2 - y3).abs() < eps
        && (x3 - x0).abs() < eps;
    let is_rect_v_first = (x0 - x1).abs() < eps
        && (y1 - y2).abs() < eps
        && (x2 - x3).abs() < eps
        && (y3 - y0).abs() < eps;
    if !is_rect_h_first && !is_rect_v_first {
        return None;
    }
    let min_x = (x0.min(x1).min(x2).min(x3) as f32 * scale).round();
    let min_y = (y0.min(y1).min(y2).min(y3) as f32 * scale).round();
    let max_x = (x0.max(x1).max(x2).max(x3) as f32 * scale).round();
    let max_y = (y0.max(y1).max(y2).max(y3) as f32 * scale).round();
    if max_x <= min_x || max_y <= min_y {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(min_x, min_y);
    pb.line_to(max_x, min_y);
    pb.line_to(max_x, max_y);
    pb.line_to(min_x, max_y);
    pb.close();
    pb.finish()
}

fn draw_text_skia(
    pixmap: &mut Pixmap,
    t: &SceneText,
    scale: f32,
    origin_px: (f32, f32),
    fonts: &mut FontManager,
    clip_mask: Option<&Mask>,
) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(rgba_to_skia(t.color));

    let extra_tf = affine_to_skia(t.transform, scale);
    let shift_tf = Transform::from_translate(-origin_px.0, -origin_px.1);
    let mut cursor_x = t.x_pt;
    for ch in t.text.chars() {
        let loaded = fonts.resolve_for_char(&t.font, t.bold, t.italic, ch);
        let (gid, adv) = loaded.glyph_advance_pt(ch, t.size_pt);
        if !loaded.data.is_empty()
            && gid != 0
            && let Ok(face) = Face::parse(&loaded.data, loaded.face_index)
        {
            let mut ob = SkiaOutline {
                pb: PathBuilder::new(),
            };
            if face.outline_glyph(GlyphId(gid), &mut ob).is_some()
                && let Some(path) = ob.pb.finish()
            {
                let upm = f32::from(loaded.units_per_em).max(1.0);
                let fs = (t.size_pt as f32) * scale / upm;
                let need_faux_italic = t.italic && !(face.is_italic() || face.is_oblique());
                let skew_x = if need_faux_italic { 0.21 * fs } else { 0.0 };
                let glyph_tf = Transform::from_row(
                    fs,
                    0.0,
                    skew_x,
                    -fs,
                    (cursor_x as f32) * scale,
                    (t.y_baseline_pt as f32) * scale,
                );
                let final_tf = glyph_tf.post_concat(extra_tf).post_concat(shift_tf);
                pixmap.fill_path(&path, &paint, FillRule::Winding, final_tf, clip_mask);

                if t.bold && !face.is_bold() {
                    // Windows GDI / DirectWrite synthetic bold: horizontal stem emboldening
                    // preserves crisp horizontal hairlines & sharp serifs (e.g., SimSun) without
                    // turning thin strokes into rounded blobs.
                    let shift_x = ((t.size_pt as f32) * scale * 0.028).max(0.65);
                    let bold_tf = glyph_tf
                        .post_concat(Transform::from_translate(shift_x, 0.0))
                        .post_concat(extra_tf)
                        .post_concat(shift_tf);
                    pixmap.fill_path(&path, &paint, FillRule::Winding, bold_tf, clip_mask);
                }
            }
        }
        cursor_x += adv;
    }
}

fn eval_sorted_stops_premul(stops: &[(f32, Rgba)], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let Some(&(first_pos, first_col)) = stops.first() else {
        return [0, 0, 0, 0];
    };
    if stops.len() == 1 || t <= first_pos {
        return premul_rgba(first_col);
    }
    let Some(&(last_pos, last_col)) = stops.last() else {
        return premul_rgba(first_col);
    };
    if t >= last_pos {
        return premul_rgba(last_col);
    }
    for win in stops.windows(2) {
        let (p0, c0) = win[0];
        let (p1, c1) = win[1];
        if t <= p1 {
            let span = p1 - p0;
            let f = if span <= 1e-6 {
                1.0
            } else {
                ((t - p0) / span).clamp(0.0, 1.0)
            };
            let lerp_u8 = |a: u8, b: u8| -> u8 {
                (f32::from(a) + (f32::from(b) - f32::from(a)) * f)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            let c = Rgba::new(
                lerp_u8(c0.r, c1.r),
                lerp_u8(c0.g, c1.g),
                lerp_u8(c0.b, c1.b),
                lerp_u8(c0.a, c1.a),
            );
            return premul_rgba(c);
        }
    }
    premul_rgba(last_col)
}

/// Rasterize an OOXML DrawingML `<a:path path="circle|rect|shape"><a:fillToRect l t r b/></a:path>`
/// gradient into a premultiplied RGBA `Pixmap` suitable for `tiny_skia::Pattern` shader sampling.
///
/// - `Rect` / `Shape`: L-infinity (Chebyshev) normalized distance from the `fillToRect` focal box
///   to the shape bounding-box edges: `g = max(tx, ty)` in `[0, 1]`.
/// - `Circle`: Two-point focal radial gradient whose stop-0 focal point sits inside `fillToRect`
///   and whose stop-1 outer circle circumscribes the bounding box (`center = (w/2, h/2)`,
///   `R = hypot(w/2, h/2)`), matching PresentationML corner-focal and centered radial fills.
/// - Stop parameter `t = g^1.82` matches Office / GDI+ path-gradient falloff.
pub(crate) fn build_path_gradient_pixmap(
    path: GradientPathKind,
    fill_to_rect: [f64; 4],
    stops: &[GradientStop],
    w_px: f32,
    h_px: f32,
) -> Option<Pixmap> {
    if stops.is_empty() || !w_px.is_finite() || !h_px.is_finite() || w_px <= 0.0 || h_px <= 0.0 {
        return None;
    }

    let mut sorted: Vec<(f32, Rgba)> = stops
        .iter()
        .map(|s| (s.pos.clamp(0.0, 1.0) as f32, s.color))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    let max_dim = 512.0_f32;
    let scale_down = (max_dim / w_px.max(h_px)).min(1.0);
    let tw = (w_px * scale_down).round().clamp(2.0, max_dim) as u32;
    let th = (h_px * scale_down).round().clamp(2.0, max_dim) as u32;

    let l = fill_to_rect[0].clamp(0.0, 1.0) as f32;
    let t_in = fill_to_rect[1].clamp(0.0, 1.0) as f32;
    let r_in = fill_to_rect[2].clamp(0.0, 1.0) as f32;
    let b_in = fill_to_rect[3].clamp(0.0, 1.0) as f32;

    let mut fx0 = l;
    let mut fx1 = 1.0 - r_in;
    if fx0 > fx1 {
        let m = 0.5 * (fx0 + fx1);
        fx0 = m;
        fx1 = m;
    }
    let mut fy0 = t_in;
    let mut fy1 = 1.0 - b_in;
    if fy0 > fy1 {
        let m = 0.5 * (fy0 + fy1);
        fy0 = m;
        fy1 = m;
    }

    let inv_tw = 1.0 / (tw as f32);
    let inv_th = 1.0 / (th as f32);
    let cx_px = 0.5 * w_px;
    let cy_px = 0.5 * h_px;
    let r2 = cx_px * cx_px + cy_px * cy_px;

    let mut data = Vec::with_capacity((tw as usize) * (th as usize) * 4);
    for iy in 0..th {
        let v = (iy as f32 + 0.5) * inv_th;
        let y = v * h_px;
        for ix in 0..tw {
            let u = (ix as f32 + 0.5) * inv_tw;
            let g = match path {
                GradientPathKind::Rect | GradientPathKind::Shape => {
                    let tx = if u < fx0 {
                        (fx0 - u) / fx0.max(1e-6)
                    } else if u > fx1 {
                        (u - fx1) / (1.0 - fx1).max(1e-6)
                    } else {
                        0.0
                    };
                    let ty = if v < fy0 {
                        (fy0 - v) / fy0.max(1e-6)
                    } else if v > fy1 {
                        (v - fy1) / (1.0 - fy1).max(1e-6)
                    } else {
                        0.0
                    };
                    tx.max(ty).clamp(0.0, 1.0)
                }
                GradientPathKind::Circle => {
                    let x = u * w_px;
                    let fx = u.clamp(fx0, fx1) * w_px;
                    let fy = v.clamp(fy0, fy1) * h_px;
                    let px = x - fx;
                    let py = y - fy;
                    let p2 = px * px + py * py;
                    if p2 <= 1e-9 {
                        0.0
                    } else {
                        let dx = cx_px - fx;
                        let dy = cy_px - fy;
                        let a = (r2 - (dx * dx + dy * dy)).max(0.0);
                        let b = px * dx + py * dy;
                        let denom = b + (b * b + a * p2).max(0.0).sqrt();
                        if denom <= 1e-9 {
                            1.0
                        } else {
                            (p2 / denom).clamp(0.0, 1.0)
                        }
                    }
                }
            };
            let t = g.powf(1.82);
            data.extend_from_slice(&eval_sorted_stops_premul(&sorted, t));
        }
    }

    let size = IntSize::from_wh(tw, th)?;
    Pixmap::from_vec(data, size)
}

fn fill_paint_for<'a>(
    fill: &FillStyle,
    bbox_pt: [f64; 4],
    scale: f32,
    pattern_tile: &'a mut Option<Pixmap>,
) -> Option<Paint<'a>> {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    match fill {
        FillStyle::None => return None,
        FillStyle::Solid(c) => {
            paint.set_color(rgba_to_skia(*c));
        }
        FillStyle::LinearGradient { angle_deg, stops } => {
            let x0 = bbox_pt[0] as f32 * scale;
            let y0 = bbox_pt[1] as f32 * scale;
            let x1 = bbox_pt[2] as f32 * scale;
            let y1 = bbox_pt[3] as f32 * scale;
            let cx = (x0 + x1) * 0.5;
            let cy = (y0 + y1) * 0.5;
            let rad = (*angle_deg as f32).to_radians();
            let dx = rad.cos();
            let dy = rad.sin();
            let half = ((x1 - x0).abs() * dx.abs() + (y1 - y0).abs() * dy.abs()) * 0.5;
            let start = Point::from_xy(cx - dx * half, cy - dy * half);
            let end = Point::from_xy(cx + dx * half, cy + dy * half);
            let sk_stops: Vec<SkStop> = stops
                .iter()
                .map(|s| SkStop::new(s.pos.clamp(0.0, 1.0) as f32, rgba_to_skia(s.color)))
                .collect();
            if let Some(sh) =
                LinearGradient::new(start, end, sk_stops, SpreadMode::Pad, Transform::identity())
            {
                paint.shader = sh;
            } else if let Some(s) = stops.first() {
                paint.set_color(rgba_to_skia(s.color));
            }
        }
        FillStyle::RadialGradient { cx, cy, r, stops } => {
            let x0 = bbox_pt[0] as f32 * scale;
            let y0 = bbox_pt[1] as f32 * scale;
            let w = (bbox_pt[2] - bbox_pt[0]).max(1.0) as f32 * scale;
            let h = (bbox_pt[3] - bbox_pt[1]).max(1.0) as f32 * scale;
            let fx = (*cx as f32).clamp(0.0, 1.0);
            let fy = (*cy as f32).clamp(0.0, 1.0);
            let focal = Point::from_xy(x0 + w * fx, y0 + h * fy);
            let max_dx = fx.max(1.0 - fx) * w;
            let max_dy = fy.max(1.0 - fy) * h;
            let farthest_corner = max_dx.hypot(max_dy);
            let rad = (w.max(h) * (*r as f32)).max(farthest_corner).max(1.0);
            let sk_stops: Vec<SkStop> = stops
                .iter()
                .map(|s| SkStop::new(s.pos.clamp(0.0, 1.0) as f32, rgba_to_skia(s.color)))
                .collect();
            if let Some(sh) = RadialGradient::new(
                focal,
                focal,
                rad,
                sk_stops,
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                paint.shader = sh;
            } else if let Some(s) = stops.first() {
                paint.set_color(rgba_to_skia(s.color));
            }
        }
        FillStyle::PathGradient {
            path,
            fill_to_rect,
            stops,
        } => {
            let x0 = bbox_pt[0] as f32 * scale;
            let y0 = bbox_pt[1] as f32 * scale;
            let w = (bbox_pt[2] - bbox_pt[0]).max(1.0) as f32 * scale;
            let h = (bbox_pt[3] - bbox_pt[1]).max(1.0) as f32 * scale;
            if let Some(tile) = build_path_gradient_pixmap(*path, *fill_to_rect, stops, w, h) {
                let tw = tile.width() as f32;
                let th = tile.height() as f32;
                *pattern_tile = Some(tile);
                if let Some(ref stored) = *pattern_tile {
                    paint.shader = Pattern::new(
                        stored.as_ref(),
                        SpreadMode::Pad,
                        FilterQuality::Bilinear,
                        1.0,
                        Transform::from_row(w / tw, 0.0, 0.0, h / th, x0, y0),
                    );
                }
            } else if let Some(s) = stops.first() {
                paint.set_color(rgba_to_skia(s.color));
            }
        }
        FillStyle::Pattern { preset, fg, bg } => {
            if let Some(tile) = build_pattern_tile(preset, *fg, *bg) {
                *pattern_tile = Some(tile);
                if let Some(ref stored) = *pattern_tile {
                    // OOXML 8x8 pattern tiles are authored at 96 DPI (0.75 pt per bit),
                    // so at scale = dpi/72.0 the pixel scale is dpi/96.0 = scale * 0.75.
                    let tile_scale = (scale * 0.75).max(0.5);
                    paint.shader = Pattern::new(
                        stored.as_ref(),
                        SpreadMode::Repeat,
                        FilterQuality::Nearest,
                        1.0,
                        Transform::from_scale(tile_scale, tile_scale),
                    );
                }
            } else {
                paint.set_color(rgba_to_skia(*fg));
            }
        }
    }
    Some(paint)
}

fn stroke_for(st: &StrokeStyle, scale: f32) -> Stroke {
    let mut stroke = Stroke {
        width: (st.width_pt as f32 * scale).max(0.75),
        line_cap: if st.round_cap {
            LineCap::Round
        } else {
            LineCap::Butt
        },
        ..Stroke::default()
    };
    if !st.dash.is_empty() {
        let intervals: Vec<f32> = st
            .dash
            .iter()
            .map(|v| (*v as f32 * scale).max(1.0))
            .collect();
        if let Some(sd) = StrokeDash::new(intervals, 0.0) {
            stroke.dash = Some(sd);
        }
    }
    stroke
}

struct EffectLayer {
    effect: SceneEffect,
    bbox_pt: [f64; 4],
    pixmap: Pixmap,
}

#[allow(clippy::too_many_arguments)]
fn render_cmds_to_pixmap(
    root_pixmap: &mut Pixmap,
    cmds: &[SceneCmd],
    media: &HashMap<String, Vec<u8>>,
    scale: f32,
    origin_px: (f32, f32),
    fonts: &mut FontManager,
    clip_stack: &mut Vec<[f64; 4]>,
    clip_mask: &mut Option<Mask>,
    layer_stack: &mut Vec<EffectLayer>,
    nest_depth: usize,
) {
    let pw = root_pixmap.width();
    let ph = root_pixmap.height();
    let shift_tf = Transform::from_translate(-origin_px.0, -origin_px.1);

    for cmd in cmds {
        match cmd {
            SceneCmd::PushClipRect { x, y, w, h } => {
                let adj_x = *x - f64::from(origin_px.0) / f64::from(scale);
                let adj_y = *y - f64::from(origin_px.1) / f64::from(scale);
                clip_stack.push([adj_x, adj_y, *w, *h]);
                *clip_mask = make_clip_mask(pw, ph, clip_stack, scale);
            }
            SceneCmd::PopClip => {
                clip_stack.pop();
                *clip_mask = make_clip_mask(pw, ph, clip_stack, scale);
            }
            SceneCmd::PushEffectLayer { effect, bbox_pt } => {
                if layer_stack.len() < MAX_EFFECT_DEPTH
                    && let Some(layer_pix) = Pixmap::new(pw, ph)
                {
                    let shifted_bbox = [
                        bbox_pt[0] - f64::from(origin_px.0) / f64::from(scale),
                        bbox_pt[1] - f64::from(origin_px.1) / f64::from(scale),
                        bbox_pt[2] - f64::from(origin_px.0) / f64::from(scale),
                        bbox_pt[3] - f64::from(origin_px.1) / f64::from(scale),
                    ];
                    layer_stack.push(EffectLayer {
                        effect: effect.clone(),
                        bbox_pt: shifted_bbox,
                        pixmap: layer_pix,
                    });
                }
            }
            SceneCmd::PopEffectLayer => {
                if let Some(layer) = layer_stack.pop() {
                    let parent = layer_stack
                        .last_mut()
                        .map(|l| &mut l.pixmap)
                        .unwrap_or(root_pixmap);
                    composite_effect_layer(
                        parent,
                        &layer.pixmap,
                        &layer.effect,
                        layer.bbox_pt,
                        scale,
                        clip_mask.as_ref(),
                    );
                }
            }
            SceneCmd::LinkAnnotation { .. }
            | SceneCmd::OutlineBookmark { .. }
            | SceneCmd::NamedAnchor { .. } => {}
            SceneCmd::FillPath {
                ops, fill, bbox_pt, ..
            } => {
                let target = layer_stack
                    .last_mut()
                    .map(|l| &mut l.pixmap)
                    .unwrap_or(root_pixmap);
                let mut pattern_tile: Option<Pixmap> = None;
                let path_opt = align_axis_aligned_rect_to_pixel(ops, scale)
                    .or_else(|| ops_to_skia_path(ops, scale));
                if let (Some(path), Some(paint)) = (
                    path_opt,
                    fill_paint_for(fill, *bbox_pt, scale, &mut pattern_tile),
                ) {
                    target.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        shift_tf,
                        clip_mask.as_ref(),
                    );
                }
            }
            SceneCmd::StrokePath { ops, stroke, .. } => {
                let target = layer_stack
                    .last_mut()
                    .map(|l| &mut l.pixmap)
                    .unwrap_or(root_pixmap);
                if let Some(path) = ops_to_skia_path(ops, scale) {
                    let mut paint = Paint {
                        anti_alias: true,
                        ..Paint::default()
                    };
                    paint.set_color(rgba_to_skia(stroke.color));
                    let sk_stroke = stroke_for(stroke, scale);
                    target.stroke_path(&path, &paint, &sk_stroke, shift_tf, clip_mask.as_ref());
                }
            }
            SceneCmd::DrawText(t) => {
                let target = layer_stack
                    .last_mut()
                    .map(|l| &mut l.pixmap)
                    .unwrap_or(root_pixmap);
                draw_text_skia(target, t, scale, origin_px, fonts, clip_mask.as_ref());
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

                // Vector EMF/WMF metafile fast-path
                if nest_depth < MAX_METAFILE_NEST_DEPTH
                    && (is_emf(raw) || is_wmf(raw))
                    && let Some(mut sub_cmds) = decode_metafile_to_scene(raw, dst_bbox, *transform)
                    && !sub_cmds.is_empty()
                {
                    apply_color_modifiers_to_cmds(&mut sub_cmds, *alpha, *grayscale);
                    let pushed_clip = clip_ops.is_none() && *transform == Affine2D::identity();
                    if pushed_clip {
                        let adj_x = dst_bbox[0] - f64::from(origin_px.0) / f64::from(scale);
                        let adj_y = dst_bbox[1] - f64::from(origin_px.1) / f64::from(scale);
                        clip_stack.push([
                            adj_x,
                            adj_y,
                            (dst_bbox[2] - dst_bbox[0]).max(0.0),
                            (dst_bbox[3] - dst_bbox[1]).max(0.0),
                        ]);
                        *clip_mask = make_clip_mask(pw, ph, clip_stack, scale);
                    }
                    render_cmds_to_pixmap(
                        root_pixmap,
                        &sub_cmds,
                        media,
                        scale,
                        origin_px,
                        fonts,
                        clip_stack,
                        clip_mask,
                        layer_stack,
                        nest_depth + 1,
                    );
                    if pushed_clip {
                        clip_stack.pop();
                        *clip_mask = make_clip_mask(pw, ph, clip_stack, scale);
                    }
                    continue;
                }
                let emf_bitmap = if is_emf(raw) {
                    extract_emf_bitmap_png(raw)
                } else {
                    None
                };
                let raw: &[u8] = emf_bitmap.as_deref().unwrap_or(raw.as_slice());

                let dst_x = dst_bbox[0] as f32 * scale;
                let dst_y = dst_bbox[1] as f32 * scale;
                let dst_w = ((dst_bbox[2] - dst_bbox[0]).max(1.0) as f32) * scale;
                let dst_h = ((dst_bbox[3] - dst_bbox[1]).max(1.0) as f32) * scale;

                let decoded_rgba = if is_svg_bytes(raw) {
                    let target_w = (dst_w.ceil() as u32).max(1);
                    let target_h = (dst_h.ceil() as u32).max(1);
                    let Some(mut svg_rgba) = rasterize_svg_to_rgba(raw, target_w, target_h) else {
                        continue;
                    };
                    if *grayscale {
                        apply_grayscale_rgba(&mut svg_rgba);
                    }
                    svg_rgba
                } else {
                    let Ok(dyn_img) = image::load_from_memory(raw) else {
                        continue;
                    };
                    let mut rgba = dyn_img.to_rgba8();
                    if *grayscale {
                        apply_grayscale_rgba(&mut rgba);
                    }
                    rgba
                };
                let rgba_img = decoded_rgba;
                let iw = rgba_img.width();
                let ih = rgba_img.height();
                if iw == 0 || ih == 0 {
                    continue;
                }
                let cx0 = (src_crop[0] * f64::from(iw)).round() as u32;
                let cy0 = (src_crop[1] * f64::from(ih)).round() as u32;
                let cx1 = (((1.0 - src_crop[2]) * f64::from(iw)).round() as u32)
                    .max(cx0 + 1)
                    .min(iw);
                let cy1 = (((1.0 - src_crop[3]) * f64::from(ih)).round() as u32)
                    .max(cy0 + 1)
                    .min(ih);
                let cw = cx1 - cx0;
                let ch = cy1 - cy0;
                let mut premul = Vec::with_capacity((cw * ch * 4) as usize);
                for py in cy0..cy1 {
                    for px in cx0..cx1 {
                        let p = rgba_img.get_pixel(px, py);
                        let a = (f32::from(p[3]) / 255.0) * alpha.clamp(0.0, 1.0);
                        let r = (f32::from(p[0]) * a).round().clamp(0.0, 255.0) as u8;
                        let g = (f32::from(p[1]) * a).round().clamp(0.0, 255.0) as u8;
                        let b = (f32::from(p[2]) * a).round().clamp(0.0, 255.0) as u8;
                        let ab = (a * 255.0).round().clamp(0.0, 255.0) as u8;
                        premul.extend_from_slice(&[r.min(ab), g.min(ab), b.min(ab), ab]);
                    }
                }
                let Some(src_size) = IntSize::from_wh(cw, ch) else {
                    continue;
                };
                let Some(src_pix) = Pixmap::from_vec(premul, src_size) else {
                    continue;
                };
                let img_tf = Transform::from_row(
                    dst_w / (cw as f32),
                    0.0,
                    0.0,
                    dst_h / (ch as f32),
                    dst_x,
                    dst_y,
                )
                .post_concat(affine_to_skia(*transform, scale))
                .post_concat(shift_tf);

                let mut custom_mask: Option<Mask> = None;
                if let Some(cops) = clip_ops
                    && let Some(cpath) = ops_to_skia_path(cops, scale)
                    && let Some(mut m) = Mask::new(pw, ph)
                {
                    m.fill_path(&cpath, FillRule::Winding, true, shift_tf);
                    custom_mask = Some(m);
                }
                let active_mask = custom_mask.as_ref().or(clip_mask.as_ref());
                let pp = PixmapPaint {
                    opacity: 1.0,
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                };
                let target = layer_stack
                    .last_mut()
                    .map(|l| &mut l.pixmap)
                    .unwrap_or(root_pixmap);
                target.draw_pixmap(0, 0, src_pix.as_ref(), &pp, img_tf, active_mask);
            }
        }
    }
}

/// Rasterize an effect-wrapped command slice into an un-premultiplied RGBA image over a padded
/// region (`[x0_pt, y0_pt, x1_pt, y1_pt]`), for PDF XObject embedding.
/// When `underlay_only` is true (for `OuterShadow`/`Glow`), only the shadow/glow underlay is returned
/// so crisp vector children can still be emitted on top in PDF.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rasterize_effect_sublayer_rgba(
    effect: &SceneEffect,
    bbox_pt: [f64; 4],
    child_cmds: &[SceneCmd],
    media: &HashMap<String, Vec<u8>>,
    page_w_pt: f64,
    page_h_pt: f64,
    dpi: f64,
    underlay_only: bool,
    fonts: &mut FontManager,
) -> Option<([f64; 4], image::RgbaImage)> {
    let pad_pt = match *effect {
        SceneEffect::OuterShadow {
            blur_pt, dist_pt, ..
        } => (blur_pt * 1.5 + dist_pt + 8.0).clamp(8.0, 128.0),
        SceneEffect::Glow { rad_pt, .. } => (rad_pt * 1.5 + 8.0).clamp(8.0, 128.0),
        SceneEffect::Reflection {
            blur_pt, dist_pt, ..
        } => {
            let h = (bbox_pt[3] - bbox_pt[1]).max(1.0);
            (h + dist_pt + blur_pt * 1.5 + 8.0).clamp(8.0, 512.0)
        }
        _ => 12.0,
    };

    let rx0 = (bbox_pt[0] - pad_pt).clamp(0.0, page_w_pt);
    let ry0 = (bbox_pt[1] - pad_pt).clamp(0.0, page_h_pt);
    let rx1 = (bbox_pt[2] + pad_pt).clamp(0.0, page_w_pt);
    let ry1 = (bbox_pt[3] + pad_pt).clamp(0.0, page_h_pt);
    if rx1 <= rx0 + 0.5 || ry1 <= ry0 + 0.5 {
        return None;
    }

    let limits = SecurityLimits::default();
    let (pw, ph) = validate_canvas_dims(rx1 - rx0, ry1 - ry0, dpi, &limits).ok()?;
    let scale = (dpi / 72.0) as f32;
    let origin_px = (rx0 as f32 * scale, ry0 as f32 * scale);

    let mut layer_pix = Pixmap::new(pw, ph)?;
    let mut clip_stack = Vec::new();
    let mut clip_mask = None;
    let mut nested_layers = Vec::new();
    render_cmds_to_pixmap(
        &mut layer_pix,
        child_cmds,
        media,
        scale,
        origin_px,
        fonts,
        &mut clip_stack,
        &mut clip_mask,
        &mut nested_layers,
        0,
    );
    while let Some(layer) = nested_layers.pop() {
        let parent = nested_layers
            .last_mut()
            .map(|l| &mut l.pixmap)
            .unwrap_or(&mut layer_pix);
        composite_effect_layer(
            parent,
            &layer.pixmap,
            &layer.effect,
            layer.bbox_pt,
            scale,
            clip_mask.as_ref(),
        );
    }

    let shifted_bbox = [
        bbox_pt[0] - rx0,
        bbox_pt[1] - ry0,
        bbox_pt[2] - rx0,
        bbox_pt[3] - ry0,
    ];

    let mut out_pix = Pixmap::new(pw, ph)?;
    if underlay_only {
        if let Some((under, tf)) =
            build_outer_effect_pixmap(&layer_pix, effect, shifted_bbox, scale)
        {
            let pp = PixmapPaint {
                opacity: 1.0,
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            out_pix.draw_pixmap(0, 0, under.as_ref(), &pp, tf, None);
        }
    } else {
        composite_effect_layer(&mut out_pix, &layer_pix, effect, shifted_bbox, scale, None);
    }

    // Un-premultiply to RgbaImage
    let data = out_pix.data();
    let mut rgba = Vec::with_capacity(data.len());
    for px in data.as_chunks::<4>().0 {
        let a = px[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(px);
        } else {
            let af = f32::from(a) / 255.0;
            let r = (f32::from(px[0]) / af).round().clamp(0.0, 255.0) as u8;
            let g = (f32::from(px[1]) / af).round().clamp(0.0, 255.0) as u8;
            let b = (f32::from(px[2]) / af).round().clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    let img = image::RgbaImage::from_raw(pw, ph, rgba)?;
    Some(([rx0, ry0, rx1, ry1], img))
}

/// Rasterize any `ScenePage` (PPTX slide, XLSX print page / viewport, or standalone chart) to PNG.
pub fn render_scene_png(
    page: &ScenePage,
    media: &HashMap<String, Vec<u8>>,
    dpi: f64,
    fonts: &mut FontManager,
) -> Option<Vec<u8>> {
    let (pw, ph) = validate_canvas_dims(
        page.width_pt,
        page.height_pt,
        dpi,
        &SecurityLimits::default(),
    )
    .ok()?;
    let scale = (dpi / 72.0) as f32;
    let mut pixmap = Pixmap::new(pw, ph)?;
    pixmap.fill(Color::WHITE);

    let mut clip_stack: Vec<[f64; 4]> = Vec::new();
    let mut clip_mask: Option<Mask> = None;
    let mut layer_stack: Vec<EffectLayer> = Vec::new();

    render_cmds_to_pixmap(
        &mut pixmap,
        &page.cmds,
        media,
        scale,
        (0.0, 0.0),
        fonts,
        &mut clip_stack,
        &mut clip_mask,
        &mut layer_stack,
        0,
    );

    // Flush any unclosed effect layers so child shapes are never silently lost.
    while let Some(layer) = layer_stack.pop() {
        let parent = layer_stack
            .last_mut()
            .map(|l| &mut l.pixmap)
            .unwrap_or(&mut pixmap);
        composite_effect_layer(
            parent,
            &layer.pixmap,
            &layer.effect,
            layer.bbox_pt,
            scale,
            clip_mask.as_ref(),
        );
    }

    pixmap.encode_png().ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_path_gradient_rect_and_circle_focal_points() {
        let stops = vec![
            GradientStop {
                pos: 0.0,
                color: Rgba::WHITE,
            },
            GradientStop {
                pos: 1.0,
                color: Rgba::rgb(0x2F, 0x55, 0x97),
            },
        ];

        // Centered rect gradient: center is white, edges are dark blue
        let pix_rect = build_path_gradient_pixmap(
            GradientPathKind::Rect,
            [0.5, 0.5, 0.5, 0.5],
            &stops,
            200.0,
            100.0,
        )
        .expect("rect gradient pixmap");
        let mid = pix_rect.pixel(100, 50).expect("mid pixel");
        let edge_top = pix_rect.pixel(100, 0).expect("top edge pixel");
        let edge_left = pix_rect.pixel(0, 50).expect("left edge pixel");
        assert!(mid.red() > 250, "center should be near white: {mid:?}");
        assert!(
            edge_top.red() < 60 && edge_left.red() < 60,
            "rect gradient edges should reach stop-1 blue: top={edge_top:?} left={edge_left:?}"
        );

        // Top-left corner circle gradient: TL corner is white, BR corner is dark blue,
        // center (0.5, 0.5) is smoothly blended (~27% toward blue, NOT clamped to solid blue!)
        let pix_ctl = build_path_gradient_pixmap(
            GradientPathKind::Circle,
            [0.0, 0.0, 1.0, 1.0],
            &stops,
            300.0,
            180.0,
        )
        .expect("circle TL pixmap");
        let tl = pix_ctl.pixel(0, 0).expect("tl pixel");
        let ctr = pix_ctl.pixel(150, 90).expect("ctr pixel");
        let br = pix_ctl.pixel(299, 179).expect("br pixel");
        assert!(tl.red() > 250, "TL focal should be white: {tl:?}");
        assert!(
            ctr.red() > 170 && ctr.red() < 220,
            "center should smoothly blend (~198): {ctr:?}"
        );
        assert!(br.red() < 60, "BR corner should reach stop-1 blue: {br:?}");

        // Shape path matches Rect path on rectangular bbox
        let pix_shape = build_path_gradient_pixmap(
            GradientPathKind::Shape,
            [0.5, 0.5, 0.5, 0.5],
            &stops,
            200.0,
            100.0,
        )
        .expect("shape gradient pixmap");
        assert_eq!(pix_rect.data(), pix_shape.data());
    }

    #[test]
    fn regression_codex_p0_usvg_blocks_local_file_href() {
        let evil_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">
            <rect width="64" height="64" fill="#ffffff"/>
            <image href="/etc/passwd" width="64" height="64"/>
            <image href="file:///etc/hosts" width="64" height="64"/>
        </svg>"##;
        let pix = svg_to_pixmap(evil_svg, 64, 64).expect("safe rasterization");
        assert_eq!(pix.width(), 64);
        assert_eq!(pix.height(), 64);
    }
}
