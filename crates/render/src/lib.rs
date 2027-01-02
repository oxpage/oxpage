//! Decoupled DisplayList compiler + SVG vector renderer + tiny-skia CPU PNG rasterizer + pure-Rust vector PDF exporter.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

pub mod effects;
pub mod emf_wmf;
pub mod pdf_export;
pub mod scene_render;
pub use effects::gaussian_blur_pixmap;
pub use emf_wmf::{decode_metafile_to_scene, extract_emf_bitmap_png, is_emf, is_wmf};
pub use pdf_export::{layout_page_to_scene, render_layout_pages_pdf, render_scene_pages_pdf};
pub use scene_render::{
    render_scene_png, render_scene_svg, render_scene_svg_with_media, render_scene_text_layer_svg,
    svg_to_pixmap,
};

use oxpage_font::FontManager;
use oxpage_model::*;
use std::fmt::Write as _;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

pub fn compile_display_list(page: &LayoutPage) -> Vec<DisplayCmd> {
    let mut cmds = Vec::new();
    cmds.push(DisplayCmd::Rect {
        x: 0.0,
        y: 0.0,
        w: page.width_pt,
        h: page.height_pt,
        fill_rgb: [255, 255, 255],
    });
    for im in &page.images {
        if im.behind_doc {
            cmds.push(DisplayCmd::Image {
                x: im.bbox_pt[0],
                y: im.bbox_pt[1],
                w: im.width_pt,
                h: im.height_pt,
                rid: im.rid.clone(),
            });
        }
    }
    for g in &page.graphic_lines {
        cmds.push(DisplayCmd::Line {
            x0: g.x0,
            y0: g.y0,
            x1: g.x1,
            y1: g.y1,
            width_pt: g.linewidth.max(0.5),
        });
    }
    for l in &page.lines {
        for c in &l.chars {
            cmds.push(DisplayCmd::Glyph {
                font: c.font.clone(),
                glyph_id: c.glyph_id,
                size_pt: c.size_pt,
                scale_x: c.scale_x,
                x_pt: c.x_pt,
                y_baseline_pt: c.y_baseline_pt,
                text: c.text.clone(),
            });
        }
    }
    for im in &page.images {
        if !im.behind_doc {
            cmds.push(DisplayCmd::Image {
                x: im.bbox_pt[0],
                y: im.bbox_pt[1],
                w: im.width_pt,
                h: im.height_pt,
                rid: im.rid.clone(),
            });
        }
    }
    cmds
}

pub fn render_page_svg(page: &LayoutPage) -> String {
    if let Some(ref scene) = page.scene {
        return render_scene_svg_with_media(scene, &page.media);
    }
    let cmds = compile_display_list(page);
    let mut svg = String::with_capacity(4096);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.2}pt" height="{:.2}pt" viewBox="0 0 {:.2} {:.2}">"#,
        page.width_pt, page.height_pt, page.width_pt, page.height_pt
    );
    for cmd in cmds {
        match cmd {
            DisplayCmd::Rect {
                x,
                y,
                w,
                h,
                fill_rgb,
            } => {
                let _ = writeln!(
                    svg,
                    r#"  <rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" fill="rgb({},{},{})"/>"#,
                    fill_rgb[0], fill_rgb[1], fill_rgb[2]
                );
            }
            DisplayCmd::Line {
                x0,
                y0,
                x1,
                y1,
                width_pt,
            } => {
                let _ = writeln!(
                    svg,
                    r##"  <line x1="{x0:.2}" y1="{y0:.2}" x2="{x1:.2}" y2="{y1:.2}" stroke="#000" stroke-width="{width_pt:.2}"/>"##
                );
            }
            DisplayCmd::Glyph {
                font,
                size_pt,
                x_pt,
                y_baseline_pt,
                text,
                ..
            } => {
                let esc = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let esc_font = font
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;")
                    .replace('\'', "&#39;");
                let _ = writeln!(
                    svg,
                    r##"  <text x="{x_pt:.2}" y="{y_baseline_pt:.2}" xml:space="preserve" font-family="{esc_font}" font-size="{size_pt:.2}" fill="#000">{esc}</text>"##
                );
            }
            DisplayCmd::Image { x, y, w, h, .. } => {
                let _ = writeln!(
                    svg,
                    r##"  <rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" fill="#4285F4" stroke="#000" stroke-width="0.5"/>"##
                );
            }
        }
    }
    svg.push_str("</svg>\n");
    svg
}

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

/// Rasterize a LayoutPage to RGBA PNG bytes using tiny-skia + ttf-parser glyph outlines.
pub fn render_page_png(page: &LayoutPage, dpi: f64, fonts: &mut FontManager) -> Option<Vec<u8>> {
    if let Some(ref scene) = page.scene {
        return render_scene_png(scene, &page.media, dpi, fonts);
    }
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

    let mut black = Paint::default();
    black.set_color(Color::BLACK);
    black.anti_alias = true;

    let mut blue = Paint::default();
    blue.set_color_rgba8(66, 133, 244, 255);
    blue.anti_alias = true;

    for im in &page.images {
        if im.behind_doc
            && let Some(rect) = tiny_skia::Rect::from_xywh(
                im.bbox_pt[0] as f32 * scale,
                im.bbox_pt[1] as f32 * scale,
                (im.width_pt as f32 * scale).max(1.0),
                (im.height_pt as f32 * scale).max(1.0),
            )
        {
            pixmap.fill_rect(rect, &blue, Transform::identity(), None);
        }
    }
    for g in &page.graphic_lines {
        let mut pb = PathBuilder::new();
        pb.move_to(g.x0 as f32 * scale, g.y0 as f32 * scale);
        pb.line_to(g.x1 as f32 * scale, g.y1 as f32 * scale);
        if let Some(path) = pb.finish() {
            let stroke = Stroke {
                width: (g.linewidth.max(0.5) as f32 * scale).max(1.0),
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &black, &stroke, Transform::identity(), None);
        }
    }
    for l in &page.lines {
        for c in &l.chars {
            let loaded = fonts.resolve(
                &c.font,
                c.bold,
                c.italic,
                oxpage_font::is_cjk_family_name(&c.font),
            );
            if loaded.data.is_empty() {
                continue;
            }
            if let Ok(face) = Face::parse(&loaded.data, loaded.face_index) {
                let mut ob = SkiaOutline {
                    pb: PathBuilder::new(),
                };
                if face.outline_glyph(GlyphId(c.glyph_id), &mut ob).is_some()
                    && let Some(path) = ob.pb.finish()
                {
                    let upm = f32::from(loaded.units_per_em).max(1.0);
                    let fs = (c.size_pt as f32) * scale / upm;
                    let tf = Transform::from_row(
                        fs * (c.scale_x as f32),
                        0.0,
                        0.0,
                        -fs,
                        (c.x_pt as f32) * scale,
                        (c.y_baseline_pt as f32) * scale,
                    );
                    pixmap.fill_path(&path, &black, FillRule::Winding, tf, None);
                }
            }
        }
    }
    for im in &page.images {
        if !im.behind_doc
            && let Some(rect) = tiny_skia::Rect::from_xywh(
                im.bbox_pt[0] as f32 * scale,
                im.bbox_pt[1] as f32 * scale,
                (im.width_pt as f32 * scale).max(1.0),
                (im.height_pt as f32 * scale).max(1.0),
            )
        {
            pixmap.fill_rect(rect, &blue, Transform::identity(), None);
        }
    }

    pixmap.encode_png().ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Cursor;

    fn make_test_png_with_alpha() -> Vec<u8> {
        let mut img = image::RgbaImage::new(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                let a = if (x + y) % 2 == 0 { 255 } else { 128 };
                img.put_pixel(x, y, image::Rgba([220, 40, 40, a]));
            }
        }
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .expect("encode png");
        buf.into_inner()
    }

    fn make_test_jpeg() -> Vec<u8> {
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([30, 120, 220]));
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut buf, image::ImageFormat::Jpeg)
            .expect("encode jpeg");
        buf.into_inner()
    }

    fn make_test_svg() -> Vec<u8> {
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100">
  <rect x="0" y="0" width="100" height="100" fill="#E53935"/>
  <circle cx="50" cy="50" r="30" fill="#1E88E5"/>
</svg>"##
            .to_vec()
    }

    #[test]
    fn render_scene_pages_pdf_multipage_vector_images_and_text() {
        let mut media = HashMap::new();
        media.insert("png1".to_string(), make_test_png_with_alpha());
        media.insert("jpg1".to_string(), make_test_jpeg());
        media.insert("svg1".to_string(), make_test_svg());

        let page1 = ScenePage {
            page_index: 0,
            name: "Slide 1".to_string(),
            width_pt: 595.28,
            height_pt: 841.89,
            cmds: vec![
                // Solid fill with alpha
                SceneCmd::FillPath {
                    ops: rect_path_ops(20.0, 20.0, 200.0, 80.0),
                    fill: FillStyle::Solid(Rgba::new(66, 133, 244, 180)),
                    bbox_pt: [20.0, 20.0, 220.0, 100.0],
                    tag: None,
                },
                // Linear gradient with 3 stops
                SceneCmd::FillPath {
                    ops: vec![
                        PathOp::MoveTo(240.0, 20.0),
                        PathOp::LineTo(440.0, 20.0),
                        PathOp::QuadTo(460.0, 60.0, 440.0, 100.0),
                        PathOp::CubicTo(380.0, 120.0, 300.0, 120.0, 240.0, 100.0),
                        PathOp::Close,
                    ],
                    fill: FillStyle::LinearGradient {
                        angle_deg: 45.0,
                        stops: vec![
                            GradientStop {
                                pos: 0.0,
                                color: Rgba::rgb(255, 0, 0),
                            },
                            GradientStop {
                                pos: 0.5,
                                color: Rgba::rgb(0, 255, 0),
                            },
                            GradientStop {
                                pos: 1.0,
                                color: Rgba::rgb(0, 0, 255),
                            },
                        ],
                    },
                    bbox_pt: [240.0, 20.0, 460.0, 120.0],
                    tag: None,
                },
                // Dashed round-cap stroke inside clip rect
                SceneCmd::PushClipRect {
                    x: 10.0,
                    y: 120.0,
                    w: 300.0,
                    h: 100.0,
                },
                SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(20.0, 150.0), PathOp::LineTo(280.0, 180.0)],
                    stroke: StrokeStyle {
                        color: Rgba::new(20, 20, 20, 220),
                        width_pt: 2.5,
                        dash: vec![6.0, 3.0],
                        round_cap: true,
                    },
                    tag: None,
                },
                SceneCmd::PopClip,
                // PNG (with SMask), JPEG (DCTDecode), and SVG images
                SceneCmd::DrawImage {
                    bbox_pt: [20.0, 240.0, 100.0, 320.0],
                    transform: Affine2D::identity(),
                    crop: [0.0; 4],
                    alpha: 1.0,
                    grayscale: false,
                    clip_ops: None,
                    media_key: "png1".to_string(),
                },
                SceneCmd::DrawImage {
                    bbox_pt: [120.0, 240.0, 200.0, 320.0],
                    transform: Affine2D::identity(),
                    crop: [0.0; 4],
                    alpha: 1.0,
                    grayscale: false,
                    clip_ops: None,
                    media_key: "jpg1".to_string(),
                },
                SceneCmd::DrawImage {
                    bbox_pt: [220.0, 240.0, 300.0, 320.0],
                    transform: Affine2D::identity(),
                    crop: [0.0; 4],
                    alpha: 0.9,
                    grayscale: false,
                    clip_ops: None,
                    media_key: "svg1".to_string(),
                },
                // Latin + CJK text (bold & italic)
                SceneCmd::DrawText(SceneText {
                    text: "Hello Vector PDF 你好世界".to_string(),
                    font: "DejaVu Sans".to_string(),
                    size_pt: 14.0,
                    color: Rgba::rgb(10, 20, 30),
                    bold: true,
                    italic: true,
                    x_pt: 20.0,
                    y_baseline_pt: 380.0,
                    width_pt: 240.0,
                    transform: Affine2D::identity(),
                }),
            ],
        };

        let page2 = ScenePage {
            page_index: 1,
            name: "Slide 2".to_string(),
            width_pt: 720.0,
            height_pt: 405.0,
            cmds: vec![SceneCmd::FillPath {
                ops: rect_path_ops(0.0, 0.0, 720.0, 405.0),
                fill: FillStyle::RadialGradient {
                    cx: 0.5,
                    cy: 0.5,
                    r: 0.5,
                    stops: vec![
                        GradientStop {
                            pos: 0.0,
                            color: Rgba::rgb(255, 255, 200),
                        },
                        GradientStop {
                            pos: 1.0,
                            color: Rgba::rgb(200, 220, 255),
                        },
                    ],
                },
                bbox_pt: [0.0, 0.0, 720.0, 405.0],
                tag: None,
            }],
        };

        let mut fonts = FontManager::new();
        let pdf_bytes =
            render_scene_pages_pdf(&[page1, page2], &media, &mut fonts).expect("pdf export ok");

        assert!(pdf_bytes.starts_with(b"%PDF-1.7"));
        let tail = &pdf_bytes[pdf_bytes.len().saturating_sub(32)..];
        assert!(
            tail.windows(5).any(|w| w == b"%%EOF"),
            "missing %%EOF trailer"
        );
        let pdf_ascii = String::from_utf8_lossy(&pdf_bytes);
        assert!(pdf_ascii.contains("/FlateDecode"), "expected Flate streams");
        assert!(pdf_ascii.contains("/DCTDecode"), "expected direct JPEG DCT");
        assert!(pdf_ascii.contains("/SMask"), "expected PNG alpha SMask");
        assert!(pdf_ascii.contains("/ExtGState"), "expected alpha ExtGState");
        assert!(pdf_ascii.contains("/Shading"), "expected gradient shading");
        assert!(pdf_ascii.contains("/Count 2"), "expected 2 pages");
        // Either embedded TrueType ToUnicode CMap or outline path fallback if system has no TTF
        let has_tounicode_or_vectors =
            pdf_ascii.contains("/ToUnicode") || pdf_ascii.contains("/Contents");
        assert!(has_tounicode_or_vectors);
    }

    #[test]
    fn render_scene_pages_pdf_enforces_page_limit() {
        let max = SecurityLimits::default().max_pages;
        let pages: Vec<ScenePage> = (0..=max)
            .map(|i| ScenePage {
                page_index: i,
                name: String::new(),
                width_pt: 100.0,
                height_pt: 100.0,
                cmds: Vec::new(),
            })
            .collect();
        let mut fonts = FontManager::new();
        let err = render_scene_pages_pdf(&pages, &HashMap::new(), &mut fonts).unwrap_err();
        assert!(err.contains("page count"));
    }

    #[test]
    fn render_layout_pages_pdf_converts_and_exports_docx_page() {
        let layout_page = LayoutPage {
            page_index: 0,
            width_pt: 595.28,
            height_pt: 841.89,
            line_count: 1,
            char_count: 2,
            lines: vec![LayoutLine {
                line_index: 0,
                text: "Hi".to_string(),
                x_start_pt: 72.0,
                x_end_pt: 90.0,
                y_baseline_pt: 100.0,
                y_top_pt: 86.0,
                box_height_pt: 16.0,
                chars: vec![
                    LayoutChar {
                        text: "H".to_string(),
                        font: "DejaVu Sans".to_string(),
                        size_pt: 12.0,
                        x_pt: 72.0,
                        y_baseline_pt: 100.0,
                        adv_pt: 9.0,
                        glyph_id: 43,
                        scale_x: 1.0,
                        bold: false,
                        italic: false,
                    },
                    LayoutChar {
                        text: "i".to_string(),
                        font: "DejaVu Sans".to_string(),
                        size_pt: 12.0,
                        x_pt: 81.0,
                        y_baseline_pt: 100.0,
                        adv_pt: 4.0,
                        glyph_id: 76,
                        scale_x: 1.0,
                        bold: false,
                        italic: false,
                    },
                ],
            }],
            graphic_lines: vec![LayoutGraphicLine {
                x0: 72.0,
                y0: 120.0,
                x1: 520.0,
                y1: 120.0,
                linewidth: 1.0,
            }],
            images: vec![LayoutImage {
                name: "img1".to_string(),
                bbox_pt: [72.0, 140.0, 172.0, 240.0],
                width_pt: 100.0,
                height_pt: 100.0,
                rid: Some("rId1".to_string()),
                behind_doc: false,
                ..LayoutImage::default()
            }],
            scene: None,
            media: std::sync::Arc::new(HashMap::new()),
        };

        let scene = layout_page_to_scene(&layout_page);
        assert_eq!(scene.page_index, 0);
        // Contiguous "H" + "i" coalesced into a single DrawText run
        let text_runs: Vec<&SceneText> = scene
            .cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::DrawText(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(text_runs.len(), 1);
        assert_eq!(text_runs[0].text, "Hi");

        let mut media = HashMap::new();
        media.insert("rId1".to_string(), make_test_png_with_alpha());
        let mut fonts = FontManager::new();
        let pdf =
            render_layout_pages_pdf(&[layout_page], &media, &mut fonts).expect("layout pdf ok");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        assert!(pdf.ends_with(b"%%EOF"));
    }

    #[test]
    fn render_scene_png_rasterizes_embedded_svg() {
        let mut media = HashMap::new();
        media.insert("icon.svg".to_string(), make_test_svg());

        let page = ScenePage {
            page_index: 0,
            name: "SVG Test".to_string(),
            width_pt: 100.0,
            height_pt: 100.0,
            cmds: vec![SceneCmd::DrawImage {
                bbox_pt: [10.0, 10.0, 90.0, 90.0],
                transform: Affine2D::identity(),
                crop: [0.0; 4],
                alpha: 1.0,
                grayscale: false,
                clip_ops: None,
                media_key: "icon.svg".to_string(),
            }],
        };

        let mut fonts = FontManager::new();
        let png = render_scene_png(&page, &media, 72.0, &mut fonts).expect("png ok");
        let decoded = image::load_from_memory(&png)
            .expect("decode png")
            .to_rgba8();
        assert_eq!(decoded.width(), 100);
        assert_eq!(decoded.height(), 100);
        // Corner outside SVG box should remain white
        assert_eq!(decoded.get_pixel(2, 2), &image::Rgba([255, 255, 255, 255]));
        // Inside red background of SVG (away from blue circle) should be reddish
        let p_red = decoded.get_pixel(15, 15);
        assert!(
            p_red[0] > 200 && p_red[1] < 80,
            "expected red pixel, got {p_red:?}"
        );
        // Center inside blue circle should be bluish
        let p_blue = decoded.get_pixel(50, 50);
        assert!(
            p_blue[2] > 200 && p_blue[0] < 80,
            "expected blue pixel, got {p_blue:?}"
        );
    }

    #[test]
    fn png_renderers_reject_oversized_canvas_oom() {
        let mut fonts = FontManager::new();
        let huge_scene = ScenePage {
            page_index: 0,
            name: "Huge".to_string(),
            width_pt: 50_000.0,
            height_pt: 50_000.0,
            cmds: Vec::new(),
        };
        assert!(render_scene_png(&huge_scene, &HashMap::new(), 144.0, &mut fonts).is_none());

        let huge_layout = LayoutPage {
            page_index: 0,
            width_pt: 50_000.0,
            height_pt: 50_000.0,
            line_count: 0,
            char_count: 0,
            lines: Vec::new(),
            graphic_lines: Vec::new(),
            images: Vec::new(),
            scene: None,
            media: std::sync::Arc::new(HashMap::new()),
        };
        assert!(render_page_png(&huge_layout, 144.0, &mut fonts).is_none());
    }

    #[test]
    fn gaussian_blur_conserves_energy_and_spreads_nonzero() {
        let mut src = Pixmap::new(64, 64).expect("pixmap");
        let mut paint = Paint::default();
        paint.set_color_rgba8(200, 100, 50, 255);
        let rect = tiny_skia::Rect::from_xywh(26.0, 26.0, 12.0, 12.0).expect("rect");
        src.fill_rect(rect, &paint, Transform::identity(), None);

        let sum_channels = |p: &Pixmap| -> [u64; 4] {
            let mut sums = [0u64; 4];
            for px in p.data().as_chunks::<4>().0 {
                sums[0] += u64::from(px[0]);
                sums[1] += u64::from(px[1]);
                sums[2] += u64::from(px[2]);
                sums[3] += u64::from(px[3]);
            }
            sums
        };
        let src_sums = sum_channels(&src);

        // Test both multi-pass box blur (sigma >= 1.0) and small Gaussian kernel (sigma < 1.0)
        for sigma in [0.6f32, 3.0f32] {
            let blurred = gaussian_blur_pixmap(&src, sigma).expect("blur ok");
            let dst_sums = sum_channels(&blurred);
            for ch in 0..4 {
                let diff = src_sums[ch].abs_diff(dst_sums[ch]);
                let tol = (src_sums[ch] / 50).max(64); // <= 2% integer quantization tolerance
                assert!(
                    diff <= tol,
                    "sigma={sigma} ch={ch} mass not conserved: src={} dst={} diff={diff}",
                    src_sums[ch],
                    dst_sums[ch]
                );
            }
            // Check non-zero spatial spread 1 pixel outside the original [26..38) square
            let outside_idx = (32 * 64 + 25) * 4;
            assert!(
                blurred.data()[outside_idx + 3] > 0,
                "sigma={sigma} expected non-zero spread outside source square"
            );
        }

        // Uniform pixmap should preserve exact color everywhere
        let mut uniform = Pixmap::new(16, 16).expect("uniform");
        uniform.fill(Color::from_rgba8(80, 120, 160, 255));
        let u_blur = gaussian_blur_pixmap(&uniform, 2.5).expect("uniform blur");
        assert_eq!(u_blur.data()[0..4], [80, 120, 160, 255]);
    }

    #[test]
    fn scene_effects_all_six_render_png_svg_and_pdf() {
        let base_rect = [30.0, 30.0, 90.0, 90.0];
        let base_cmd = SceneCmd::FillPath {
            ops: rect_path_ops(30.0, 30.0, 60.0, 60.0),
            fill: FillStyle::Solid(Rgba::rgb(60, 120, 200)),
            bbox_pt: base_rect,
            tag: None,
        };

        let effects = vec![
            (
                "outer_shadow",
                SceneEffect::OuterShadow {
                    blur_pt: 6.0,
                    dist_pt: 10.0,
                    dir_deg: 45.0,
                    color: Rgba::new(0, 0, 0, 200),
                },
            ),
            (
                "inner_shadow",
                SceneEffect::InnerShadow {
                    blur_pt: 4.0,
                    dist_pt: 6.0,
                    dir_deg: 45.0,
                    color: Rgba::new(0, 0, 0, 220),
                },
            ),
            (
                "glow",
                SceneEffect::Glow {
                    rad_pt: 10.0,
                    color: Rgba::new(255, 40, 40, 240),
                },
            ),
            ("soft_edge", SceneEffect::SoftEdge { rad_pt: 10.0 }),
            (
                "reflection",
                SceneEffect::Reflection {
                    blur_pt: 2.0,
                    dist_pt: 4.0,
                    start_alpha: 0.85,
                    end_alpha: 0.0,
                    fade_dir_deg: 90.0,
                },
            ),
            (
                "bevel3d",
                SceneEffect::Bevel3D {
                    width_pt: 8.0,
                    height_pt: 8.0,
                    highlight: Rgba::new(255, 255, 255, 230),
                    shadow: Rgba::new(0, 0, 0, 230),
                },
            ),
        ];

        let mut fonts = FontManager::new();
        let media = HashMap::new();

        for (label, eff) in effects {
            let page = ScenePage {
                page_index: 0,
                name: label.to_string(),
                width_pt: 160.0,
                height_pt: 200.0,
                cmds: vec![
                    SceneCmd::PushEffectLayer {
                        effect: eff.clone(),
                        bbox_pt: base_rect,
                    },
                    base_cmd.clone(),
                    SceneCmd::PopEffectLayer,
                ],
            };

            let png = render_scene_png(&page, &media, 72.0, &mut fonts).expect("png ok");
            let img = image::load_from_memory(&png).expect("decode").to_rgba8();

            match label {
                "outer_shadow" => {
                    // Shadow cast down-right around (95, 95) should darken white background
                    let sh = img.get_pixel(95, 95);
                    assert!(
                        sh[0] < 245 && sh[1] < 245 && sh[2] < 245,
                        "outer shadow missing at (95,95): {sh:?}"
                    );
                    assert_eq!(img.get_pixel(5, 5), &image::Rgba([255, 255, 255, 255]));
                }
                "inner_shadow" => {
                    // Outside stays white; top-left inside edge (32, 32) is darker than center (75, 75)
                    assert_eq!(img.get_pixel(25, 25), &image::Rgba([255, 255, 255, 255]));
                    let edge = img.get_pixel(32, 32);
                    let center = img.get_pixel(75, 75);
                    assert!(
                        edge[2] < center[2],
                        "inner shadow should darken top-left edge {edge:?} vs center {center:?}"
                    );
                }
                "glow" => {
                    // Red glow visible outside all four edges
                    for &(gx, gy) in &[(26, 60), (94, 60), (60, 26), (60, 94)] {
                        let gp = img.get_pixel(gx, gy);
                        assert!(
                            gp[0] > gp[1] + 5 && gp[1] < 250,
                            "expected red glow at ({gx},{gy}), got {gp:?}"
                        );
                    }
                }
                "soft_edge" => {
                    // Boundary pixel (30, 60) should be softer/lighter than opaque center (60, 60)
                    let edge = img.get_pixel(30, 60);
                    let center = img.get_pixel(60, 60);
                    assert!(
                        edge[0] > center[0] + 20,
                        "soft edge should fade boundary {edge:?} toward white vs center {center:?}"
                    );
                    assert_eq!(img.get_pixel(24, 60), &image::Rgba([255, 255, 255, 255]));
                }
                "reflection" => {
                    // Reflection visible below bbox bottom (90 + 4 = 94) and fades downward
                    let near = img.get_pixel(60, 98);
                    let far = img.get_pixel(60, 148);
                    assert!(
                        near[0] < 240,
                        "expected visible reflection near bottom at (60,98), got {near:?}"
                    );
                    assert!(
                        far[0] > near[0],
                        "reflection should fade downward: near={near:?} far={far:?}"
                    );
                }
                "bevel3d" => {
                    // Top-left rim highlighted, bottom-right rim shaded vs center
                    let tl = img.get_pixel(32, 32);
                    let center = img.get_pixel(60, 60);
                    let br = img.get_pixel(87, 87);
                    assert!(
                        tl[0] > center[0] && br[2] < center[2],
                        "bevel3d expected bright TL {tl:?}, mid center {center:?}, dark BR {br:?}"
                    );
                }
                _ => {}
            }

            // SVG output includes <filter and closes all groups cleanly
            let svg = render_scene_svg(&page);
            assert!(svg.contains("<filter"), "{label}: SVG missing <filter");
            assert!(svg.contains("</svg>"), "{label}: SVG missing closing tag");

            // PDF export succeeds and includes /SMask for the composited effect XObject
            let pdf = render_scene_pages_pdf(&[page], &media, &mut fonts).expect("pdf ok");
            assert!(pdf.starts_with(b"%PDF-1.7"));
            assert!(pdf.ends_with(b"%%EOF"));
            let pdf_str = String::from_utf8_lossy(&pdf);
            assert!(
                pdf_str.contains("/SMask"),
                "{label}: expected /SMask in PDF for effect layer"
            );
        }
    }

    #[test]
    fn pattern_fill_presets_produce_distinct_tiles_and_render() {
        let fg = Rgba::rgb(20, 40, 180);
        let bg = Rgba::rgb(245, 245, 245);
        let presets = [
            "pct5",
            "pct10",
            "pct20",
            "pct25",
            "pct30",
            "pct40",
            "pct50",
            "pct60",
            "pct70",
            "pct75",
            "pct80",
            "pct90",
            "ltHorz",
            "dkHorz",
            "narHorz",
            "wdHorz",
            "dashHorz",
            "ltVert",
            "dkVert",
            "narVert",
            "wdVert",
            "dashVert",
            "ltDnDiag",
            "dkDnDiag",
            "wdDnDiag",
            "dashDnDiag",
            "ltUpDiag",
            "dkUpDiag",
            "wdUpDiag",
            "dashUpDiag",
            "smGrid",
            "lgGrid",
            "dotGrid",
            "smCheck",
            "lgCheck",
            "diagCross",
            "cross",
            "horzBrick",
            "diagBrick",
            "weave",
            "plaid",
            "trellis",
            "zigZag",
            "wave",
            "sphere",
            "divot",
            "shingle",
            "openDmnd",
            "solidDmnd",
            "dotDmnd",
            "smConfetti",
            "lgConfetti",
        ];

        let mut seen = std::collections::HashSet::new();
        for p in presets {
            let tile = scene_render::build_pattern_tile(p, fg, bg).expect("tile ok");
            assert_eq!((tile.width(), tile.height()), (8, 8));
            assert!(
                seen.insert(tile.data().to_vec()),
                "preset '{p}' produced a duplicate tile pattern"
            );
        }

        // Verify pct densities increase monotonically
        let count_fg = |name: &str| -> usize {
            let t = scene_render::build_pattern_tile(name, fg, bg).expect("tile");
            t.data()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[2] == fg.b)
                .count()
        };
        assert!(count_fg("pct5") < count_fg("pct25"));
        assert_eq!(count_fg("pct25"), 16);
        assert_eq!(count_fg("pct50"), 32);
        assert_eq!(count_fg("pct75"), 48);
        assert!(count_fg("pct75") < count_fg("pct90"));

        // Verify rendered PNG contains both fg and bg pixels for horzBrick
        let page = ScenePage {
            page_index: 0,
            name: "Pattern".to_string(),
            width_pt: 64.0,
            height_pt: 64.0,
            cmds: vec![SceneCmd::FillPath {
                ops: rect_path_ops(8.0, 8.0, 48.0, 48.0),
                fill: FillStyle::Pattern {
                    preset: "horzBrick".to_string(),
                    fg,
                    bg,
                },
                bbox_pt: [8.0, 8.0, 56.0, 56.0],
                tag: None,
            }],
        };
        let mut fonts = FontManager::new();
        let png = render_scene_png(&page, &HashMap::new(), 72.0, &mut fonts).expect("png");
        let img = image::load_from_memory(&png).expect("decode").to_rgba8();
        let mut has_fg = false;
        let mut has_bg = false;
        for y in 10..50 {
            for x in 10..50 {
                let p = img.get_pixel(x, y);
                if p[2] == fg.b && p[0] == fg.r {
                    has_fg = true;
                }
                if p[0] == bg.r && p[1] == bg.g && p[2] == bg.b {
                    has_bg = true;
                }
            }
        }
        assert!(
            has_fg && has_bg,
            "pattern fill should draw both fg and bg pixels"
        );
    }

    #[test]
    fn negative_src_rect_crop_insets_destination_in_png_and_pdf() {
        let mut media = HashMap::new();
        media.insert("blue.jpg".to_string(), make_test_jpeg());

        let page = ScenePage {
            page_index: 0,
            name: "NegCrop".to_string(),
            width_pt: 100.0,
            height_pt: 100.0,
            cmds: vec![SceneCmd::DrawImage {
                bbox_pt: [0.0, 0.0, 100.0, 100.0],
                transform: Affine2D::identity(),
                crop: [-0.2, -0.2, -0.2, -0.2],
                alpha: 1.0,
                grayscale: false,
                clip_ops: None,
                media_key: "blue.jpg".to_string(),
            }],
        };

        let mut fonts = FontManager::new();
        let png = render_scene_png(&page, &media, 72.0, &mut fonts).expect("png ok");
        let img = image::load_from_memory(&png).expect("decode").to_rgba8();

        // Outer 20% inset margin must remain pure white
        assert_eq!(img.get_pixel(5, 5), &image::Rgba([255, 255, 255, 255]));
        assert_eq!(img.get_pixel(95, 95), &image::Rgba([255, 255, 255, 255]));
        // Center [20..80, 20..80] must contain the blue image
        let center = img.get_pixel(50, 50);
        assert!(
            center[2] > 180 && center[0] < 80,
            "expected blue center inside inset rect, got {center:?}"
        );

        let pdf = render_scene_pages_pdf(&[page], &media, &mut fonts).expect("pdf ok");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        assert!(String::from_utf8_lossy(&pdf).contains("/DCTDecode"));
    }

    fn push_emf_record(buf: &mut Vec<u8>, rec_type: u32, payload: &[u8]) {
        let pad = (4 - (payload.len() % 4)) % 4;
        let size = (8 + payload.len() + pad) as u32;
        buf.extend_from_slice(&rec_type.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(payload);
        buf.resize(buf.len() + pad, 0);
    }

    fn make_synthetic_emf() -> Vec<u8> {
        let mut buf = Vec::new();

        // 1. EMR_HEADER (88 bytes total = 8 header + 80 payload)
        let mut hdr = vec![0u8; 80];
        // rclBounds [0, 0, 200, 200] at payload offset 0..16
        hdr[0..4].copy_from_slice(&0i32.to_le_bytes());
        hdr[4..8].copy_from_slice(&0i32.to_le_bytes());
        hdr[8..12].copy_from_slice(&200i32.to_le_bytes());
        hdr[12..16].copy_from_slice(&200i32.to_le_bytes());
        // rclFrame [0, 0, 7055, 7055] at payload offset 16..32
        hdr[24..28].copy_from_slice(&7055i32.to_le_bytes());
        hdr[28..32].copy_from_slice(&7055i32.to_le_bytes());
        // Signature " EMF" (0x464D4520) at record offset 40 -> payload offset 32
        hdr[32..36].copy_from_slice(&0x464D_4520u32.to_le_bytes());
        push_emf_record(&mut buf, 1, &hdr);

        // 2. EMR_CREATEBRUSHINDIRECT (handle 1, solid red rgb(220, 40, 40))
        let mut br1 = Vec::new();
        br1.extend_from_slice(&1u32.to_le_bytes());
        br1.extend_from_slice(&0u32.to_le_bytes()); // BS_SOLID
        br1.extend_from_slice(&[220, 40, 40, 0]);
        br1.extend_from_slice(&0u32.to_le_bytes());
        push_emf_record(&mut buf, 39, &br1);

        // 3. EMR_CREATEPEN (handle 2, solid blue, width 4)
        let mut pen = Vec::new();
        pen.extend_from_slice(&2u32.to_le_bytes());
        pen.extend_from_slice(&0u32.to_le_bytes()); // PS_SOLID
        pen.extend_from_slice(&4i32.to_le_bytes());
        pen.extend_from_slice(&0i32.to_le_bytes());
        pen.extend_from_slice(&[20, 40, 200, 0]);
        push_emf_record(&mut buf, 38, &pen);

        // 4. Select brush 1 and pen 2
        push_emf_record(&mut buf, 37, &1u32.to_le_bytes());
        push_emf_record(&mut buf, 37, &2u32.to_le_bytes());

        // 5. EMR_RECTANGLE [20, 20, 100, 100]
        let mut rect = Vec::new();
        for v in [20i32, 20, 100, 100] {
            rect.extend_from_slice(&v.to_le_bytes());
        }
        push_emf_record(&mut buf, 43, &rect);

        // 6. EMR_CREATEBRUSHINDIRECT (handle 3, solid green rgb(30, 180, 50)) + select
        let mut br2 = Vec::new();
        br2.extend_from_slice(&3u32.to_le_bytes());
        br2.extend_from_slice(&0u32.to_le_bytes());
        br2.extend_from_slice(&[30, 180, 50, 0]);
        br2.extend_from_slice(&0u32.to_le_bytes());
        push_emf_record(&mut buf, 39, &br2);
        push_emf_record(&mut buf, 37, &3u32.to_le_bytes());

        // 7. EMR_POLYGON16 triangle (120,20)-(180,100)-(120,100)
        let mut poly16 = vec![0u8; 16]; // rclBounds
        poly16.extend_from_slice(&3u32.to_le_bytes());
        for (x, y) in [(120i16, 20i16), (180, 100), (120, 100)] {
            poly16.extend_from_slice(&x.to_le_bytes());
            poly16.extend_from_slice(&y.to_le_bytes());
        }
        push_emf_record(&mut buf, 86, &poly16);

        // 8. EMR_EXTCREATEFONTINDIRECTW (handle 4, height 20, "DejaVu Sans")
        let mut font = vec![0u8; 96];
        font[0..4].copy_from_slice(&4u32.to_le_bytes()); // ihFont
        font[4..8].copy_from_slice(&(-20i32).to_le_bytes()); // lfHeight
        font[20..24].copy_from_slice(&700i32.to_le_bytes()); // lfWeight (bold)
        for (i, cu) in "DejaVu Sans".encode_utf16().enumerate() {
            font[32 + i * 2..34 + i * 2].copy_from_slice(&cu.to_le_bytes());
        }
        push_emf_record(&mut buf, 82, &font);
        push_emf_record(&mut buf, 37, &4u32.to_le_bytes());
        push_emf_record(&mut buf, 24, &[10, 10, 10, 0]); // EMR_SETTEXTCOLOR

        // 9. EMR_EXTTEXTOUTW "EMF OK" at (20, 140)
        let text_u16: Vec<u16> = "EMF OK".encode_utf16().collect();
        let mut eto = vec![0u8; 68]; // record offset 8..76
        // Reference (x, y) at record offset 36..44 -> payload offset 28..36
        eto[28..32].copy_from_slice(&20i32.to_le_bytes());
        eto[32..36].copy_from_slice(&140i32.to_le_bytes());
        // nChars at payload offset 36..40
        eto[36..40].copy_from_slice(&(text_u16.len() as u32).to_le_bytes());
        // offString = 76 (from record start) at payload offset 40..44
        eto[40..44].copy_from_slice(&76u32.to_le_bytes());
        for cu in text_u16 {
            eto.extend_from_slice(&cu.to_le_bytes());
        }
        push_emf_record(&mut buf, 84, &eto);

        // 10. EMR_EOF
        let mut eof = Vec::new();
        eof.extend_from_slice(&0u32.to_le_bytes());
        eof.extend_from_slice(&16u32.to_le_bytes());
        eof.extend_from_slice(&20u32.to_le_bytes());
        push_emf_record(&mut buf, 14, &eof);

        buf
    }

    #[test]
    fn emf_decoder_and_pipeline_render_png_svg_pdf() {
        let emf = make_synthetic_emf();
        assert!(is_emf(&emf));
        assert!(!is_wmf(&emf));

        let cmds = decode_metafile_to_scene(&emf, [0.0, 0.0, 200.0, 200.0], Affine2D::identity())
            .expect("decode emf");
        assert!(cmds.iter().any(|c| matches!(c, SceneCmd::FillPath { .. })));
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::StrokePath { .. }))
        );
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "EMF OK"))
        );

        let mut media = HashMap::new();
        media.insert("graphic.emf".to_string(), emf);
        let page = ScenePage {
            page_index: 0,
            name: "EMF Slide".to_string(),
            width_pt: 200.0,
            height_pt: 200.0,
            cmds: vec![SceneCmd::DrawImage {
                bbox_pt: [0.0, 0.0, 200.0, 200.0],
                transform: Affine2D::identity(),
                crop: [0.0; 4],
                alpha: 1.0,
                grayscale: false,
                clip_ops: None,
                media_key: "graphic.emf".to_string(),
            }],
        };

        let mut fonts = FontManager::new();
        let png = render_scene_png(&page, &media, 72.0, &mut fonts).expect("png ok");
        let img = image::load_from_memory(&png).expect("decode").to_rgba8();
        // Inside red rectangle (60, 60)
        let red_px = img.get_pixel(60, 60);
        assert!(
            red_px[0] > 180 && red_px[1] < 80,
            "expected red rect pixel, got {red_px:?}"
        );
        // Inside green polygon16 triangle (140, 85)
        let green_px = img.get_pixel(140, 85);
        assert!(
            green_px[1] > 140 && green_px[0] < 80,
            "expected green triangle pixel, got {green_px:?}"
        );
        // White background outside shapes
        assert_eq!(img.get_pixel(5, 5), &image::Rgba([255, 255, 255, 255]));

        // SVG with media expands EMF vectors inline
        let svg = render_scene_svg_with_media(&page, &media);
        assert!(svg.contains("data-metafile=\"vector\""));
        assert!(svg.contains("<path"));
        assert!(svg.contains("EMF OK"));

        // PDF exports decoded EMF vectors cleanly
        let pdf = render_scene_pages_pdf(&[page], &media, &mut fonts).expect("pdf ok");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        assert!(pdf.ends_with(b"%%EOF"));
    }

    fn push_wmf_record(buf: &mut Vec<u8>, func: u16, params: &[u8]) {
        let pad = params.len() % 2;
        let total_bytes = 6 + params.len() + pad;
        let words = (total_bytes / 2) as u32;
        buf.extend_from_slice(&words.to_le_bytes());
        buf.extend_from_slice(&func.to_le_bytes());
        buf.extend_from_slice(params);
        if pad == 1 {
            buf.push(0);
        }
    }

    fn make_synthetic_wmf() -> Vec<u8> {
        let mut buf = Vec::new();

        // 1. Aldus Placeable WMF header (22 bytes)
        buf.extend_from_slice(&0x9AC6_CDD7u32.to_le_bytes()); // Key
        buf.extend_from_slice(&0u16.to_le_bytes()); // HWmf
        buf.extend_from_slice(&0i16.to_le_bytes()); // Left
        buf.extend_from_slice(&0i16.to_le_bytes()); // Top
        buf.extend_from_slice(&200i16.to_le_bytes()); // Right
        buf.extend_from_slice(&200i16.to_le_bytes()); // Bottom
        buf.extend_from_slice(&72u16.to_le_bytes()); // Inch
        buf.extend_from_slice(&0u32.to_le_bytes()); // Reserved
        buf.extend_from_slice(&0u16.to_le_bytes()); // Checksum

        // 2. Standard WMF header (18 bytes)
        buf.extend_from_slice(&1u16.to_le_bytes()); // Type = MEMORYMETAFILE
        buf.extend_from_slice(&9u16.to_le_bytes()); // HeaderSize = 9 words
        buf.extend_from_slice(&0x0300u16.to_le_bytes()); // Version 3.0
        buf.extend_from_slice(&64u32.to_le_bytes()); // Size in words
        buf.extend_from_slice(&4u16.to_le_bytes()); // NumObjects
        buf.extend_from_slice(&32u32.to_le_bytes()); // MaxRecord
        buf.extend_from_slice(&0u16.to_le_bytes()); // NumParams

        // 3. META_SETWINDOWORG (0, 0) & META_SETWINDOWEXT (200, 200)
        push_wmf_record(&mut buf, 0x020B, &[0, 0, 0, 0]);
        let mut ext = Vec::new();
        ext.extend_from_slice(&200i16.to_le_bytes());
        ext.extend_from_slice(&200i16.to_le_bytes());
        push_wmf_record(&mut buf, 0x020C, &ext);

        // 4. META_CREATEBRUSHINDIRECT (slot 0, solid orange rgb(240, 140, 20)) + select 0
        let mut br = Vec::new();
        br.extend_from_slice(&0u16.to_le_bytes()); // BS_SOLID
        br.extend_from_slice(&[240, 140, 20, 0]);
        br.extend_from_slice(&0u16.to_le_bytes());
        push_wmf_record(&mut buf, 0x02FC, &br);
        push_wmf_record(&mut buf, 0x012D, &0u16.to_le_bytes());

        // 5. META_ELLIPSE [left=20, top=20, right=120, bottom=120] (WMF order: b, r, t, l)
        let mut ell = Vec::new();
        for v in [120i16, 120, 20, 20] {
            ell.extend_from_slice(&v.to_le_bytes());
        }
        push_wmf_record(&mut buf, 0x0418, &ell);

        // 6. META_CREATEPENINDIRECT (slot 1, solid purple, width 4) + select 1
        let mut pen = Vec::new();
        pen.extend_from_slice(&0u16.to_le_bytes());
        pen.extend_from_slice(&4i16.to_le_bytes());
        pen.extend_from_slice(&0i16.to_le_bytes());
        pen.extend_from_slice(&[120, 20, 180, 0]);
        push_wmf_record(&mut buf, 0x02FA, &pen);
        push_wmf_record(&mut buf, 0x012D, &1u16.to_le_bytes());

        // 7. META_POLYLINE (20,150)-(100,180)-(180,150)
        let mut pl = Vec::new();
        pl.extend_from_slice(&3i16.to_le_bytes());
        for (x, y) in [(20i16, 150i16), (100, 180), (180, 150)] {
            pl.extend_from_slice(&x.to_le_bytes());
            pl.extend_from_slice(&y.to_le_bytes());
        }
        push_wmf_record(&mut buf, 0x0325, &pl);

        // 8. META_SETTEXTCOLOR + META_TEXTOUT "WMF OK" at (20, 160)
        push_wmf_record(&mut buf, 0x0209, &[15, 15, 15, 0]);
        let txt = b"WMF OK";
        let mut to = Vec::new();
        to.extend_from_slice(&(txt.len() as i16).to_le_bytes());
        to.extend_from_slice(txt);
        to.extend_from_slice(&160i16.to_le_bytes()); // y
        to.extend_from_slice(&20i16.to_le_bytes()); // x
        push_wmf_record(&mut buf, 0x0521, &to);

        // 9. META_EOF
        push_wmf_record(&mut buf, 0x0000, &[]);

        buf
    }

    #[test]
    fn wmf_decoder_and_pipeline_render_png_svg_pdf() {
        let wmf = make_synthetic_wmf();
        assert!(is_wmf(&wmf));
        assert!(!is_emf(&wmf));

        let cmds = decode_metafile_to_scene(&wmf, [0.0, 0.0, 200.0, 200.0], Affine2D::identity())
            .expect("decode wmf");
        assert!(cmds.iter().any(|c| matches!(c, SceneCmd::FillPath { .. })));
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::StrokePath { .. }))
        );
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "WMF OK"))
        );

        let mut media = HashMap::new();
        media.insert("clip.wmf".to_string(), wmf);
        let page = ScenePage {
            page_index: 0,
            name: "WMF Slide".to_string(),
            width_pt: 200.0,
            height_pt: 200.0,
            cmds: vec![SceneCmd::DrawImage {
                bbox_pt: [0.0, 0.0, 200.0, 200.0],
                transform: Affine2D::identity(),
                crop: [0.0; 4],
                alpha: 1.0,
                grayscale: false,
                clip_ops: None,
                media_key: "clip.wmf".to_string(),
            }],
        };

        let mut fonts = FontManager::new();
        let png = render_scene_png(&page, &media, 72.0, &mut fonts).expect("png ok");
        let img = image::load_from_memory(&png).expect("decode").to_rgba8();
        // Center of orange ellipse at (70, 70)
        let center = img.get_pixel(70, 70);
        assert!(
            center[0] > 200 && center[1] > 100 && center[2] < 60,
            "expected orange ellipse center, got {center:?}"
        );
        // Outside ellipse stays white
        assert_eq!(img.get_pixel(5, 5), &image::Rgba([255, 255, 255, 255]));

        // SVG with media expands WMF vectors inline
        let svg = render_scene_svg_with_media(&page, &media);
        assert!(svg.contains("data-metafile=\"vector\""));
        assert!(svg.contains("<path"));
        assert!(svg.contains("WMF OK"));

        // PDF exports decoded WMF vectors cleanly
        let pdf = render_scene_pages_pdf(&[page], &media, &mut fonts).expect("pdf ok");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        assert!(pdf.ends_with(b"%%EOF"));
    }

    #[test]
    fn svg_to_pixmap_helper_rasterizes_directly() {
        let svg = make_test_svg();
        let pix = svg_to_pixmap(&svg, 64, 64).expect("svg pixmap ok");
        assert_eq!((pix.width(), pix.height()), (64, 64));
        // Center of 64x64 is inside the blue circle
        let c_off = (32 * 64 + 32) * 4;
        assert!(pix.data()[c_off + 2] > 180 && pix.data()[c_off + 3] == 255);
    }

    #[test]
    fn render_scene_svg_embeds_raster_images_as_base64_data_uri() {
        let mut img = image::RgbaImage::new(4, 4);
        for p in img.pixels_mut() {
            *p = image::Rgba([220, 40, 40, 255]);
        }
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png_bytes, image::ImageFormat::Png)
            .expect("encode test png");

        let mut media = HashMap::new();
        media.insert("ppt/media/logo.png".to_string(), png_bytes.into_inner());
        let page = ScenePage {
            page_index: 0,
            name: "Slide 1".to_string(),
            width_pt: 200.0,
            height_pt: 100.0,
            cmds: vec![SceneCmd::DrawImage {
                bbox_pt: [10.0, 10.0, 90.0, 60.0],
                transform: Affine2D::identity(),
                crop: [0.0; 4],
                alpha: 0.85,
                grayscale: false,
                clip_ops: None,
                media_key: "ppt/media/logo.png".to_string(),
            }],
        };

        let svg = render_scene_svg_with_media(&page, &media);
        assert!(
            svg.contains(r#"href="data:image/png;base64,"#),
            "expected embedded base64 PNG <image> in SVG"
        );
        assert!(svg.contains(r#"opacity="0.850""#));
        assert!(
            !svg.contains("#DDEBF7"),
            "must not emit blue placeholder rect for available raster media"
        );
    }

    #[test]
    fn render_scene_svg_preserves_spaces_and_aligns_measured_text_runs() {
        let page = ScenePage {
            page_index: 0,
            name: "Slide 6".to_string(),
            width_pt: 720.0,
            height_pt: 405.0,
            cmds: vec![
                // Consecutive spaces in title must be preserved via xml:space="preserve"
                SceneCmd::DrawText(SceneText {
                    text: "新课：     授受动词".to_string(),
                    font: "SimSun".to_string(),
                    size_pt: 32.0,
                    color: Rgba::BLACK,
                    bold: false,
                    italic: false,
                    x_pt: 20.0,
                    y_baseline_pt: 50.0,
                    width_pt: 270.0,
                    transform: Affine2D::identity(),
                }),
                // Split multi-run Japanese word: first run gets textLength, single-char second run does not
                SceneCmd::DrawText(SceneText {
                    text: "てくれ".to_string(),
                    font: "Microsoft YaHei".to_string(),
                    size_pt: 32.0,
                    color: Rgba::BLACK,
                    bold: true,
                    italic: false,
                    x_pt: 400.0,
                    y_baseline_pt: 140.0,
                    width_pt: 96.0,
                    transform: Affine2D::identity(),
                }),
                SceneCmd::DrawText(SceneText {
                    text: "る".to_string(),
                    font: "MS PGothic".to_string(),
                    size_pt: 32.0,
                    color: Rgba::BLACK,
                    bold: true,
                    italic: false,
                    x_pt: 496.0,
                    y_baseline_pt: 140.0,
                    width_pt: 32.0,
                    transform: Affine2D::identity(),
                }),
                // Container-width placeholder run must NOT stretch short text across 500pt
                SceneCmd::DrawText(SceneText {
                    text: "Page 1".to_string(),
                    font: "Calibri".to_string(),
                    size_pt: 10.0,
                    color: Rgba::BLACK,
                    bold: false,
                    italic: false,
                    x_pt: 20.0,
                    y_baseline_pt: 390.0,
                    width_pt: 500.0,
                    transform: Affine2D::identity(),
                }),
            ],
        };

        let svg = render_scene_svg(&page);
        assert!(svg.contains(r#"xml:space="preserve""#));
        assert!(svg.contains(r#"textLength="96.00" lengthAdjust="spacingAndGlyphs""#));
        assert!(svg.contains(r#"font-family="'SimSun', 'OxPage Sans', 'OxPage CJK', serif""#));
        assert!(svg.contains(
            r#"font-family="'Microsoft YaHei', 'OxPage Sans', 'OxPage CJK', sans-serif""#
        ));
        assert!(!svg.contains(r#"textLength="32.00""#));
        assert!(!svg.contains(r#"textLength="500.00""#));
    }

    #[test]
    fn emf_stretchdibits_32bpp_bgrx_decodes_to_opaque_png_svg_and_pdf() {
        let mut emf = Vec::new();
        // 1. EMR_HEADER
        let mut hdr = vec![0u8; 80];
        hdr[8..12].copy_from_slice(&4i32.to_le_bytes());
        hdr[12..16].copy_from_slice(&4i32.to_le_bytes());
        hdr[24..28].copy_from_slice(&1000i32.to_le_bytes());
        hdr[28..32].copy_from_slice(&1000i32.to_le_bytes());
        hdr[32..36].copy_from_slice(&0x464D_4520u32.to_le_bytes());
        push_emf_record(&mut emf, 1, &hdr);

        // 2. EMR_STRETCHDIBITS (type 81): 80-byte record header = 8 + 72 payload before BMI + bits
        let mut payload = vec![0u8; 72];
        let off_bmi: u32 = 80;
        let cb_bmi: u32 = 40;
        let off_bits: u32 = 120;
        let cb_bits: u32 = 4 * 4 * 4;
        // Record offsets 48..64 correspond to payload offsets 40..56
        payload[40..44].copy_from_slice(&off_bmi.to_le_bytes());
        payload[44..48].copy_from_slice(&cb_bmi.to_le_bytes());
        payload[48..52].copy_from_slice(&off_bits.to_le_bytes());
        payload[52..56].copy_from_slice(&cb_bits.to_le_bytes());

        // BITMAPINFOHEADER (40 bytes): 4x4 bottom-up, 32bpp BI_RGB
        let mut bmi = vec![0u8; 40];
        bmi[0..4].copy_from_slice(&40u32.to_le_bytes());
        bmi[4..8].copy_from_slice(&4i32.to_le_bytes());
        bmi[8..12].copy_from_slice(&4i32.to_le_bytes());
        bmi[12..14].copy_from_slice(&1u16.to_le_bytes());
        bmi[14..16].copy_from_slice(&32u16.to_le_bytes());
        bmi[16..20].copy_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&bmi);

        // 4x4 BGRX pixels (B=30, G=160, R=240, X=0 -> Windows GDI opaque orange-red)
        for _ in 0..16 {
            payload.extend_from_slice(&[30, 160, 240, 0]);
        }
        push_emf_record(&mut emf, 81, &payload);
        push_emf_record(&mut emf, 14, &[0u8; 12]); // EMR_EOF

        assert!(is_emf(&emf));
        let extracted = extract_emf_bitmap_png(&emf).expect("extract embedded DIB");
        let img = image::load_from_memory(&extracted)
            .expect("decode extracted png")
            .to_rgba8();
        assert_eq!((img.width(), img.height()), (4, 4));
        assert_eq!(img.get_pixel(0, 0).0, [240, 160, 30, 255]);

        // Verify full render pipeline (PNG, SVG with media, PDF) falls through empty vector EMF to raster bitmap
        let mut media = HashMap::new();
        media.insert("photo.emf".to_string(), emf);
        let page = ScenePage {
            page_index: 0,
            name: "EMF Raster".to_string(),
            width_pt: 100.0,
            height_pt: 100.0,
            cmds: vec![SceneCmd::DrawImage {
                bbox_pt: [10.0, 10.0, 90.0, 90.0],
                transform: Affine2D::identity(),
                crop: [0.0; 4],
                alpha: 1.0,
                grayscale: false,
                clip_ops: None,
                media_key: "photo.emf".to_string(),
            }],
        };

        let svg = render_scene_svg_with_media(&page, &media);
        assert!(
            svg.contains("data:image/png;base64,"),
            "raster EMF must emit embedded PNG data URI in SVG"
        );

        let mut fonts = FontManager::new();
        let png = render_scene_png(&page, &media, 72.0, &mut fonts).expect("png ok");
        let rendered = image::load_from_memory(&png)
            .expect("decode png")
            .to_rgba8();
        let center = rendered.get_pixel(50, 50);
        assert!(
            center[0] > 220 && center[1] > 140 && center[2] < 60,
            "expected opaque orange-red raster EMF in PNG, got {center:?}"
        );

        let pdf = render_scene_pages_pdf(&[page], &media, &mut fonts).expect("pdf ok");
        assert!(pdf.starts_with(b"%PDF-1.7"));
        assert!(String::from_utf8_lossy(&pdf).contains("/XObject"));
    }

    #[test]
    fn render_scene_svg_enables_selection_and_text_layer_overlay_is_transparent() {
        let page = ScenePage {
            page_index: 0,
            name: "TextLayer".to_string(),
            width_pt: 400.0,
            height_pt: 200.0,
            cmds: vec![SceneCmd::DrawText(SceneText {
                text: "Copyable Vector Text".to_string(),
                font: "DejaVu Sans".to_string(),
                size_pt: 12.0,
                color: Rgba::rgb(15, 23, 42),
                bold: false,
                italic: false,
                x_pt: 24.0,
                y_baseline_pt: 48.0,
                width_pt: 140.0,
                transform: Affine2D::identity(),
            })],
        };
        let svg = render_scene_svg(&page);
        assert!(svg.contains("user-select:text"));
        assert_eq!(svg.matches("Copyable Vector Text").count(), 1);

        let overlay = render_scene_text_layer_svg(&page);
        assert!(overlay.contains(r#"class="oxpage-text-layer""#));
        assert!(overlay.contains(r#"fill="transparent""#));
        assert!(overlay.contains("Copyable Vector Text"));
    }
}
