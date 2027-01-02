//! Full-color & real-image `SceneCmd` compilation helpers for DOCX `ScenePage` output.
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
use oxpage_table::LaidOutTableBorder;

/// Emit background shading, coalesced full-color `SceneCmd::DrawText`, and underline/strikethrough strokes
/// for a positioned line whose characters already have page-space `x_pt` and `y_baseline_pt`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_styled_line_scene(
    line: &LayoutLine,
    char_styles: &[CharStyleSpan],
    para_shading: Option<Rgba>,
    para_x_left: f64,
    para_width: f64,
    fonts: &mut FontManager,
    bg_cmds: &mut Vec<SceneCmd>,
    fg_cmds: &mut Vec<SceneCmd>,
) {
    if let Some(fill) = para_shading {
        let bbox = [
            para_x_left,
            line.y_top_pt,
            para_x_left + para_width,
            line.y_top_pt + line.box_height_pt,
        ];
        bg_cmds.push(SceneCmd::FillPath {
            ops: rect_path_ops(para_x_left, line.y_top_pt, para_width, line.box_height_pt),
            fill: FillStyle::Solid(fill),
            bbox_pt: bbox,
            tag: Some("para-shd".to_string()),
        });
    }

    if line.chars.is_empty() {
        return;
    }

    // 1. Run highlight / shading background rects (merge adjacent chars with same bg_fill)
    let mut i = 0usize;
    while i < line.chars.len() {
        let bg = char_styles.get(i).and_then(|s| s.bg_fill);
        if let Some(fill) = bg {
            let x0 = line.chars[i].x_pt;
            let mut x1 = x0 + line.chars[i].adv_pt;
            let mut j = i + 1;
            while j < line.chars.len()
                && char_styles.get(j).and_then(|s| s.bg_fill) == Some(fill)
                && (line.chars[j].x_pt - x1).abs() <= line.chars[j].size_pt * 1.2
            {
                x1 = line.chars[j].x_pt + line.chars[j].adv_pt;
                j += 1;
            }
            let h = line.box_height_pt.max(line.chars[i].size_pt * 1.15);
            let y0 = line.y_top_pt;
            bg_cmds.push(SceneCmd::FillPath {
                ops: rect_path_ops(x0, y0, (x1 - x0).max(0.5), h),
                fill: FillStyle::Solid(fill),
                bbox_pt: [x0, y0, x1, y0 + h],
                tag: Some("run-hl".to_string()),
            });
            i = j;
        } else {
            i += 1;
        }
    }

    // 2. Coalesce consecutive characters with matching style whose natural `draw_text_skia`
    //    advance tracks `LayoutChar::x_pt` within 0.05 pt (breaking runs across autospace,
    //    kerning, tracking, justification, or synthetic-bold advance adjustments).
    let mut idx = 0usize;
    while idx < line.chars.len() {
        let c0 = &line.chars[idx];
        let s0 = char_styles.get(idx).cloned().unwrap_or_default();
        let mut text = c0.text.clone();
        let mut width = c0.adv_pt;
        let mut natural_x = c0.x_pt
            + c0.text
                .chars()
                .map(|ch| {
                    fonts
                        .resolve_for_char(&c0.font, c0.bold, c0.italic, ch)
                        .glyph_advance_pt(ch, c0.size_pt)
                        .1
                })
                .sum::<f64>();
        let mut end = idx + 1;
        if (c0.scale_x - 1.0).abs() <= 1e-3 {
            while end < line.chars.len() {
                let cn = &line.chars[end];
                let sn = char_styles.get(end).cloned().unwrap_or_default();
                let same_style = cn.font == c0.font
                    && (cn.size_pt - c0.size_pt).abs() < 1e-3
                    && cn.bold == c0.bold
                    && cn.italic == c0.italic
                    && (cn.scale_x - 1.0).abs() <= 1e-3
                    && (cn.y_baseline_pt - c0.y_baseline_pt).abs() < 1e-2
                    && sn.color == s0.color
                    && sn.underline == s0.underline
                    && sn.double_underline == s0.double_underline
                    && sn.strike == s0.strike
                    && sn.dstrike == s0.dstrike
                    && (cn.x_pt - natural_x).abs() < 0.05;
                if !same_style {
                    break;
                }
                text.push_str(&cn.text);
                width = (cn.x_pt + cn.adv_pt) - c0.x_pt;
                natural_x += cn
                    .text
                    .chars()
                    .map(|ch| {
                        fonts
                            .resolve_for_char(&cn.font, cn.bold, cn.italic, ch)
                            .glyph_advance_pt(ch, cn.size_pt)
                            .1
                    })
                    .sum::<f64>();
                end += 1;
            }
        }

        let transform = if (c0.scale_x - 1.0).abs() > 1e-3 {
            Affine2D::translate(c0.x_pt, c0.y_baseline_pt)
                .multiply(Affine2D::scale(c0.scale_x, 1.0))
                .multiply(Affine2D::translate(-c0.x_pt, -c0.y_baseline_pt))
        } else {
            Affine2D::identity()
        };

        if !text.trim().is_empty() {
            fg_cmds.push(SceneCmd::DrawText(SceneText {
                text,
                font: c0.font.clone(),
                size_pt: c0.size_pt,
                color: s0.color,
                bold: c0.bold,
                italic: c0.italic,
                x_pt: c0.x_pt,
                y_baseline_pt: c0.y_baseline_pt,
                width_pt: width,
                transform,
            }));
        }

        // 3. Emit underline / double underline / strikethrough strokes
        let stroke_w = (c0.size_pt * 0.06).clamp(0.45, 1.5);
        if s0.underline || s0.double_underline {
            let uy = c0.y_baseline_pt + c0.size_pt * 0.14;
            fg_cmds.push(SceneCmd::StrokePath {
                ops: vec![
                    PathOp::MoveTo(c0.x_pt, uy),
                    PathOp::LineTo(c0.x_pt + width, uy),
                ],
                stroke: StrokeStyle {
                    color: s0.color,
                    width_pt: stroke_w,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("underline".to_string()),
            });
            if s0.double_underline {
                let uy2 = uy + stroke_w * 2.0;
                fg_cmds.push(SceneCmd::StrokePath {
                    ops: vec![
                        PathOp::MoveTo(c0.x_pt, uy2),
                        PathOp::LineTo(c0.x_pt + width, uy2),
                    ],
                    stroke: StrokeStyle {
                        color: s0.color,
                        width_pt: stroke_w,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("underline2".to_string()),
                });
            }
        }
        if s0.strike || s0.dstrike {
            let sy = c0.y_baseline_pt - c0.size_pt * 0.30;
            fg_cmds.push(SceneCmd::StrokePath {
                ops: vec![
                    PathOp::MoveTo(c0.x_pt, sy),
                    PathOp::LineTo(c0.x_pt + width, sy),
                ],
                stroke: StrokeStyle {
                    color: s0.color,
                    width_pt: stroke_w,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("strike".to_string()),
            });
            if s0.dstrike {
                let sy2 = sy + stroke_w * 2.0;
                fg_cmds.push(SceneCmd::StrokePath {
                    ops: vec![
                        PathOp::MoveTo(c0.x_pt, sy2),
                        PathOp::LineTo(c0.x_pt + width, sy2),
                    ],
                    stroke: StrokeStyle {
                        color: s0.color,
                        width_pt: stroke_w,
                        dash: Vec::new(),
                        round_cap: false,
                    },
                    tag: Some("dstrike".to_string()),
                });
            }
        }

        idx = end;
    }
}

/// Emit `SceneCmd::StrokePath` for a resolved table border (single, double, dashed, dotted, diagonal).
pub(crate) fn emit_table_border_scene(
    border: &LaidOutTableBorder,
    y_offset: f64,
    cmds: &mut Vec<SceneCmd>,
) {
    if border.style == BorderStyle::None || border.width_pt <= 0.0 {
        return;
    }
    let x0 = border.x0;
    let y0 = border.y0 + y_offset;
    let x1 = border.x1;
    let y1 = border.y1 + y_offset;
    let tag = Some(if border.is_diagonal {
        "tbl-diag-border".to_string()
    } else {
        "tbl-border".to_string()
    });

    if border.style == BorderStyle::Double {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let nx = -dy / len;
        let ny = dx / len;
        let sep = border.width_pt.max(0.6);
        let w = (border.width_pt * 0.65).max(0.35);
        for sign in [-1.0_f64, 1.0_f64] {
            let ox = nx * sep * 0.5 * sign;
            let oy = ny * sep * 0.5 * sign;
            cmds.push(SceneCmd::StrokePath {
                ops: vec![
                    PathOp::MoveTo(x0 + ox, y0 + oy),
                    PathOp::LineTo(x1 + ox, y1 + oy),
                ],
                stroke: StrokeStyle {
                    color: border.color,
                    width_pt: w,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: tag.clone(),
            });
        }
        return;
    }

    let dash = match border.style {
        BorderStyle::Dashed => vec![3.5, 2.0],
        BorderStyle::Dotted => vec![1.0, 1.5],
        _ => Vec::new(),
    };
    let width_pt = if border.style == BorderStyle::Thick {
        border.width_pt.max(1.5)
    } else {
        border.width_pt
    };
    cmds.push(SceneCmd::StrokePath {
        ops: vec![PathOp::MoveTo(x0, y0), PathOp::LineTo(x1, y1)],
        stroke: StrokeStyle {
            color: border.color,
            width_pt,
            dash,
            round_cap: false,
        },
        tag,
    });
}

fn round_rect_path_ops(x: f64, y: f64, w: f64, h: f64, r: f64) -> Vec<PathOp> {
    let r = r.min(w * 0.45).min(h * 0.45).max(0.0);
    if r <= 0.1 {
        return rect_path_ops(x, y, w, h);
    }
    vec![
        PathOp::MoveTo(x + r, y),
        PathOp::LineTo(x + w - r, y),
        PathOp::QuadTo(x + w, y, x + w, y + r),
        PathOp::LineTo(x + w, y + h - r),
        PathOp::QuadTo(x + w, y + h, x + w - r, y + h),
        PathOp::LineTo(x + r, y + h),
        PathOp::QuadTo(x, y + h, x, y + h - r),
        PathOp::LineTo(x, y + r),
        PathOp::QuadTo(x, y, x + r, y),
        PathOp::Close,
    ]
}

fn ellipse_path_ops(x: f64, y: f64, w: f64, h: f64) -> Vec<PathOp> {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    const K: f64 = 0.552_284_749_8;
    let kx = rx * K;
    let ky = ry * K;
    vec![
        PathOp::MoveTo(cx + rx, cy),
        PathOp::CubicTo(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        PathOp::CubicTo(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        PathOp::CubicTo(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        PathOp::CubicTo(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        PathOp::Close,
    ]
}

/// Emit `SceneCmd`s for a VML or DrawingML shape frame (fill, stroke, or image; textbox content is emitted separately).
pub(crate) fn emit_shape_frame_scene(
    shape: &DocxShape,
    bbox_pt: [f64; 4],
    cmds: &mut Vec<SceneCmd>,
) {
    let x = bbox_pt[0];
    let y = bbox_pt[1];
    let raw_w = bbox_pt[2] - bbox_pt[0];
    let raw_h = bbox_pt[3] - bbox_pt[1];
    // Skip degenerate sub-pixel (< 1 pt) tracking images (e.g. 0.75pt/0.05pt anti-crawl dots in headers/footers).
    if shape.rid.is_some() && raw_w < 1.0 && raw_h < 1.0 {
        return;
    }
    let w = raw_w.max(1.0);
    let h = raw_h.max(1.0);
    let tf = if shape.rot_deg.abs() > 1e-4 || shape.flip_h || shape.flip_v {
        Affine2D::around_center(
            x + w * 0.5,
            y + h * 0.5,
            shape.rot_deg,
            shape.flip_h,
            shape.flip_v,
        )
    } else {
        Affine2D::identity()
    };

    // Real embedded image inside VML v:imagedata or DrawingML blip
    if let Some(ref rid) = shape.rid {
        let alpha = shape.fill_opacity.unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        cmds.push(SceneCmd::DrawImage {
            bbox_pt,
            transform: tf,
            crop: shape.crop,
            alpha,
            grayscale: false,
            clip_ops: None,
            media_key: rid.clone(),
        });
    }

    // VML WordArt watermarks (`<v:textpath string="..."/>`) do not draw a bounding rectangle.
    if shape.watermark_text.is_some() {
        return;
    }

    let is_connector = shape.kind == ShapeKind::Line
        || shape
            .prst_geom
            .as_deref()
            .is_some_and(|p| p == "line" || p == "lineInv" || p.contains("Connector"));

    let ops: Vec<PathOp> = if let Some(ref prst) = shape.prst_geom {
        let local_ops = oxpage_drawing::build_preset_shape_ops(prst, &shape.av_guides, w, h);
        oxpage_drawing::place_shape_ops(
            &local_ops,
            x,
            y,
            w,
            h,
            shape.rot_deg,
            shape.flip_h,
            shape.flip_v,
        )
    } else {
        let raw_ops = match shape.kind {
            ShapeKind::Rect | ShapeKind::TextBox | ShapeKind::Custom => rect_path_ops(x, y, w, h),
            ShapeKind::RoundRect => round_rect_path_ops(x, y, w, h, w.min(h) * 0.16),
            ShapeKind::Oval => ellipse_path_ops(x, y, w, h),
            ShapeKind::Line => {
                if let (Some((fx, fy)), Some((tx, ty))) = (shape.line_from, shape.line_to) {
                    vec![
                        PathOp::MoveTo(x + fx, y + fy),
                        PathOp::LineTo(x + tx, y + ty),
                    ]
                } else {
                    vec![PathOp::MoveTo(x, y), PathOp::LineTo(x + w, y + h)]
                }
            }
            ShapeKind::Image => Vec::new(),
        };
        if tf == Affine2D::identity() {
            raw_ops
        } else {
            raw_ops.iter().map(|op| op.transform(tf)).collect()
        }
    };

    if ops.is_empty() {
        return;
    }

    if !is_connector && let Some(fill_col) = shape.fill_color.as_deref().and_then(parse_ooxml_color)
    {
        cmds.push(SceneCmd::FillPath {
            bbox_pt: compute_path_bbox(&ops),
            ops: ops.clone(),
            fill: FillStyle::Solid(fill_col),
            tag: Some("vml-shape-fill".to_string()),
        });
    }

    if let Some(stroke_col) = shape.stroke_color.as_deref().and_then(parse_ooxml_color)
        && shape.stroke_width_pt > 0.0
    {
        let dash = match shape.stroke_dash.as_deref() {
            Some("dash") | Some("shortDash") | Some("longDash") | Some("sysDash")
            | Some("lgDash") => vec![4.0, 2.5],
            Some("dot") | Some("shortDot") | Some("sysDot") => vec![1.0, 2.0],
            Some("dashDot") | Some("lgDashDot") => vec![4.0, 2.0, 1.0, 2.0],
            _ => Vec::new(),
        };
        let sw = shape.stroke_width_pt;
        cmds.push(SceneCmd::StrokePath {
            ops: ops.clone(),
            stroke: StrokeStyle {
                color: stroke_col,
                width_pt: sw,
                dash,
                round_cap: false,
            },
            tag: Some("vml-shape-stroke".to_string()),
        });

        if (shape.head_end.is_some() || shape.tail_end.is_some())
            && let Some(ep) = oxpage_drawing::path_endpoints(&ops)
        {
            if let Some(hk) = shape.head_end.as_deref()
                && let Some(hops) =
                    oxpage_drawing::build_arrow_head(ep.start, ep.next, sw, hk, "med", "med")
            {
                cmds.push(SceneCmd::FillPath {
                    bbox_pt: compute_path_bbox(&hops),
                    ops: hops,
                    fill: FillStyle::Solid(stroke_col),
                    tag: Some("vml-shape-arrow".to_string()),
                });
            }
            if let Some(tk) = shape.tail_end.as_deref()
                && let Some(tops) =
                    oxpage_drawing::build_arrow_head(ep.end, ep.prev, sw, tk, "med", "med")
            {
                cmds.push(SceneCmd::FillPath {
                    bbox_pt: compute_path_bbox(&tops),
                    ops: tops,
                    fill: FillStyle::Solid(stroke_col),
                    tag: Some("vml-shape-arrow".to_string()),
                });
            }
        }
    }
}

/// Emit a VML `<v:textpath string="..."/>` WordArt watermark (commonly stored in `word/header*.xml`
/// with diagonal rotation such as `315°` and translucent `opacity`).
pub(crate) fn emit_watermark_text_scene(
    shape: &DocxShape,
    bbox_pt: [f64; 4],
    fonts: &mut FontManager,
    cmds: &mut Vec<SceneCmd>,
) {
    let Some(ref text) = shape.watermark_text else {
        return;
    };
    if text.trim().is_empty() {
        return;
    }
    let w = bbox_pt[2] - bbox_pt[0];
    let h = bbox_pt[3] - bbox_pt[1];
    if w < 4.0 || h < 4.0 {
        return;
    }
    let cx = (bbox_pt[0] + bbox_pt[2]) * 0.5;
    let cy = (bbox_pt[1] + bbox_pt[3]) * 0.5;

    let has_cjk = text.chars().any(|c| (c as u32) >= 0x2E80);
    let font_name =
        shape
            .watermark_font
            .as_deref()
            .unwrap_or(if has_cjk { "SimSun" } else { "Calibri" });
    let prefer_cjk = has_cjk || oxpage_font::is_cjk_family_name(font_name);
    let loaded = fonts.resolve(font_name, false, false, prefer_cjk);
    let w100 = loaded.measure_text_pt(text, 100.0).max(1.0);
    let size_pt = (h * 0.82).min(w * 92.0 / w100).min(144.0);
    if size_pt < 2.0 {
        return;
    }
    let tw = loaded.measure_text_pt(text, size_pt);
    let x_pt = if bbox_pt[0] >= 0.0 {
        (cx - tw * 0.5).max(0.0)
    } else {
        cx - tw * 0.5
    };

    let base_col = shape
        .fill_color
        .as_deref()
        .and_then(parse_ooxml_color)
        .unwrap_or(Rgba::rgb(0xC0, 0xC0, 0xC0));
    let opacity = shape.fill_opacity.unwrap_or(0.5).clamp(0.05, 1.0);
    let alpha = ((f64::from(base_col.a) * opacity).round() as u8).max(1);
    let color = Rgba::new(base_col.r, base_col.g, base_col.b, alpha);

    let tf = if shape.rot_deg.abs() > 1e-4 {
        Affine2D::around_center(cx, cy, shape.rot_deg, false, false)
    } else {
        Affine2D::identity()
    };

    cmds.push(SceneCmd::DrawText(SceneText {
        text: text.clone(),
        font: font_name.to_string(),
        size_pt,
        color,
        bold: false,
        italic: false,
        x_pt,
        y_baseline_pt: cy + size_pt * 0.34,
        width_pt: tw,
        transform: tf,
    }));
}

fn is_vertical_upright_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x2FA1F
    )
}

/// Emit vertically oriented lines (`VerticalTbRl` East-Asian top-to-bottom right-to-left columns,
/// or `VerticalBtLr` bottom-to-top left-to-right rotated lines) inside a cell or textbox box.
pub(crate) fn emit_vertical_lines_scene(
    lines: &[(&LayoutLine, &[CharStyleSpan])],
    bbox_pt: [f64; 4],
    direction: TextDirection,
    fonts: &mut FontManager,
    fg_cmds: &mut Vec<SceneCmd>,
) {
    if lines.is_empty() {
        return;
    }
    let pad = 3.0_f64;
    let x0 = bbox_pt[0] + pad;
    let y0 = bbox_pt[1] + pad;
    let w = (bbox_pt[2] - bbox_pt[0] - 2.0 * pad).max(8.0);
    let h = (bbox_pt[3] - bbox_pt[1] - 2.0 * pad).max(8.0);

    match direction {
        TextDirection::VerticalTbRl => {
            let default_col_step = lines
                .first()
                .map(|(l, _)| l.box_height_pt.max(12.0))
                .unwrap_or(14.0);
            let mut col_cx = x0 + w - default_col_step * 0.5;
            for (line, styles) in lines {
                if line.chars.is_empty() {
                    col_cx -= line.box_height_pt.max(default_col_step);
                    continue;
                }
                let col_step = line.box_height_pt.max(12.0);
                let mut cur_y = y0;
                for (ci, ch) in line.chars.iter().enumerate() {
                    let st = styles.get(ci).cloned().unwrap_or_default();
                    let first_char = ch.text.chars().next().unwrap_or(' ');
                    let upright = is_vertical_upright_char(first_char);
                    let step = if upright {
                        ch.size_pt * 1.06
                    } else {
                        ch.adv_pt.max(ch.size_pt * 0.55)
                    };
                    if cur_y + step > y0 + h + 0.5 && cur_y > y0 + 0.5 {
                        col_cx -= col_step;
                        cur_y = y0;
                    }
                    let prefer_cjk = upright || oxpage_font::is_cjk_family_name(&ch.font);
                    let glyph_w = fonts
                        .resolve(&ch.font, ch.bold, ch.italic, prefer_cjk)
                        .measure_text_pt(&ch.text, ch.size_pt)
                        .max(ch.adv_pt);
                    if upright {
                        fg_cmds.push(SceneCmd::DrawText(SceneText {
                            text: ch.text.clone(),
                            font: ch.font.clone(),
                            size_pt: ch.size_pt,
                            color: st.color,
                            bold: ch.bold,
                            italic: ch.italic,
                            x_pt: col_cx - glyph_w * 0.5,
                            y_baseline_pt: cur_y + ch.size_pt * 0.85,
                            width_pt: glyph_w,
                            transform: Affine2D::identity(),
                        }));
                    } else {
                        let gx = col_cx - glyph_w * 0.5;
                        let gy = cur_y + step * 0.5 + ch.size_pt * 0.3;
                        let tf =
                            Affine2D::around_center(col_cx, cur_y + step * 0.5, 90.0, false, false);
                        fg_cmds.push(SceneCmd::DrawText(SceneText {
                            text: ch.text.clone(),
                            font: ch.font.clone(),
                            size_pt: ch.size_pt,
                            color: st.color,
                            bold: ch.bold,
                            italic: ch.italic,
                            x_pt: gx,
                            y_baseline_pt: gy,
                            width_pt: glyph_w,
                            transform: tf,
                        }));
                    }
                    cur_y += step;
                }
                col_cx -= col_step;
            }
        }
        TextDirection::VerticalBtLr => {
            let mut col_x = x0;
            for (line, styles) in lines {
                let col_step = line.box_height_pt.max(12.0);
                let base_x = col_x + col_step * 0.78;
                let base_y = y0 + h;
                let tf = Affine2D::around_center(base_x, base_y, -90.0, false, false);
                let mut dx = 0.0;
                for (ci, ch) in line.chars.iter().enumerate() {
                    let st = styles.get(ci).cloned().unwrap_or_default();
                    fg_cmds.push(SceneCmd::DrawText(SceneText {
                        text: ch.text.clone(),
                        font: ch.font.clone(),
                        size_pt: ch.size_pt,
                        color: st.color,
                        bold: ch.bold,
                        italic: ch.italic,
                        x_pt: base_x + dx,
                        y_baseline_pt: base_y,
                        width_pt: ch.adv_pt,
                        transform: tf,
                    }));
                    dx += ch.adv_pt;
                }
                col_x += col_step;
            }
        }
        TextDirection::Horizontal => {}
    }
}

/// Emit right-margin comment callout cards and dashed anchor leader lines when `show_comments` is enabled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_comment_cards_scene(
    anchors: &[(i32, f64, f64)], // (comment_id, anchor_x, anchor_y)
    page_width_pt: f64,
    page_height_pt: f64,
    margin_right_pt: f64,
    doc: &Document,
    sec: &SectionProps,
    fonts: &mut FontManager,
    cmds: &mut Vec<SceneCmd>,
) {
    if anchors.is_empty() {
        return;
    }
    let card_w = (margin_right_pt - 10.0).clamp(64.0, 140.0);
    let card_x = (page_width_pt - card_w - 4.0).max(page_width_pt - margin_right_pt + 4.0);
    let mut next_card_y = 24.0_f64;

    let mut seen = Vec::new();
    for &(cid, ax, ay) in anchors {
        if seen.contains(&cid) {
            continue;
        }
        seen.push(cid);
        let Some(comment) = doc.comments.get(&cid) else {
            continue;
        };

        let header_text = if comment.date.is_empty() {
            format!("[{}] {}", comment.id, comment.author)
        } else {
            let short_date = comment.date.get(..10).unwrap_or(&comment.date);
            format!("[{}] {} ({})", comment.id, comment.author, short_date)
        };

        // Lay out comment body lines
        let inner_w = (card_w - 8.0).max(30.0);
        let mut body_lines: Vec<String> = Vec::new();
        for p in &comment.paragraphs {
            let lp = layout_paragraph_with_options(
                doc,
                p,
                sec,
                0.0,
                inner_w,
                None,
                &[],
                0.0,
                fonts,
                LayoutOptions::default(),
            );
            for l in lp.lines {
                if !l.text.is_empty() {
                    body_lines.push(l.text);
                }
            }
        }
        let line_h = 10.5_f64;
        let card_h = 14.0 + (body_lines.len().max(1) as f64) * line_h + 6.0;
        let card_y = ay
            .max(next_card_y)
            .min((page_height_pt - card_h - 12.0).max(12.0));
        next_card_y = card_y + card_h + 6.0;

        // Dashed leader line from text anchor to callout card
        cmds.push(SceneCmd::StrokePath {
            ops: vec![PathOp::MoveTo(ax, ay), PathOp::LineTo(card_x, card_y + 8.0)],
            stroke: StrokeStyle {
                color: Rgba::rgb(0xF5, 0x7F, 0x17),
                width_pt: 0.6,
                dash: vec![2.5, 2.0],
                round_cap: false,
            },
            tag: Some("comment-leader".to_string()),
        });

        // Callout card background & border
        let card_ops = round_rect_path_ops(card_x, card_y, card_w, card_h, 3.0);
        cmds.push(SceneCmd::FillPath {
            ops: card_ops.clone(),
            fill: FillStyle::Solid(Rgba::rgb(0xFF, 0xFD, 0xE7)),
            bbox_pt: [card_x, card_y, card_x + card_w, card_y + card_h],
            tag: Some("comment-card-bg".to_string()),
        });
        cmds.push(SceneCmd::StrokePath {
            ops: card_ops,
            stroke: StrokeStyle {
                color: Rgba::rgb(0xF9, 0xA8, 0x25),
                width_pt: 0.75,
                dash: Vec::new(),
                round_cap: false,
            },
            tag: Some("comment-card-border".to_string()),
        });

        // Header text (author + date)
        cmds.push(SceneCmd::DrawText(SceneText {
            text: header_text,
            font: "Arial".to_string(),
            size_pt: 7.5,
            color: Rgba::rgb(0xE6, 0x51, 0x00),
            bold: true,
            italic: false,
            x_pt: card_x + 4.0,
            y_baseline_pt: card_y + 10.5,
            width_pt: inner_w,
            transform: Affine2D::identity(),
        }));

        // Body lines
        let mut ty = card_y + 21.0;
        for bl in body_lines {
            cmds.push(SceneCmd::DrawText(SceneText {
                text: bl,
                font: "Arial".to_string(),
                size_pt: 8.0,
                color: Rgba::rgb(0x33, 0x33, 0x33),
                bold: false,
                italic: false,
                x_pt: card_x + 4.0,
                y_baseline_pt: ty,
                width_pt: inner_w,
                transform: Affine2D::identity(),
            }));
            ty += line_h;
        }
    }
}

pub(crate) fn border_edge_total_width(edge: &BorderEdge) -> f64 {
    if !edge.is_visible() {
        return 0.0;
    }
    match edge.style {
        BorderStyle::None => 0.0,
        BorderStyle::Double => edge.width_pt * 3.0,
        BorderStyle::Thick => edge.width_pt.max(1.5),
        _ => edge.width_pt,
    }
}

fn border_edge_color(edge: &BorderEdge) -> Rgba {
    edge.color
        .as_deref()
        .and_then(parse_ooxml_color)
        .unwrap_or(Rgba::BLACK)
}

fn border_edge_dash(style: BorderStyle) -> Vec<f64> {
    match style {
        BorderStyle::Dashed => vec![3.5, 2.0],
        BorderStyle::Dotted => vec![1.0, 1.5],
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn push_stroke_and_gline(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    width_pt: f64,
    color: Rgba,
    dash: Vec<f64>,
    tag: &str,
    build_scene: bool,
    cmds: &mut Vec<SceneCmd>,
    graphic_lines: &mut Vec<LayoutGraphicLine>,
) {
    graphic_lines.push(LayoutGraphicLine {
        x0,
        y0,
        x1,
        y1,
        linewidth: width_pt,
    });
    if build_scene {
        cmds.push(SceneCmd::StrokePath {
            ops: vec![PathOp::MoveTo(x0, y0), PathOp::LineTo(x1, y1)],
            stroke: StrokeStyle {
                color,
                width_pt,
                dash,
                round_cap: false,
            },
            tag: Some(tag.to_string()),
        });
    }
}

/// Emit one horizontal or vertical border edge (`Single`, `Double`, `Dashed`, `Dotted`, `Thick`)
/// spanning `[span_outer_0, span_outer_1]` for its outer stroke and `[span_inner_0, span_inner_1]`
/// for the inner stroke of a `Double` border so all 4 frame corners miter cleanly.
#[allow(clippy::too_many_arguments)]
fn emit_box_border_edge(
    edge: &BorderEdge,
    horizontal: bool,
    outer_is_min: bool,
    band_min: f64,
    band_max: f64,
    span_outer_0: f64,
    span_outer_1: f64,
    span_inner_0: f64,
    span_inner_1: f64,
    tag: &str,
    build_scene: bool,
    cmds: &mut Vec<SceneCmd>,
    graphic_lines: &mut Vec<LayoutGraphicLine>,
) {
    if !edge.is_visible() {
        return;
    }
    let color = border_edge_color(edge);
    if edge.style == BorderStyle::Double {
        let w = edge.width_pt.max(0.25);
        let (outer_pos, inner_pos) = if outer_is_min {
            (band_min + 0.5 * w, band_max - 0.5 * w)
        } else {
            (band_max - 0.5 * w, band_min + 0.5 * w)
        };
        if horizontal {
            push_stroke_and_gline(
                span_outer_0,
                outer_pos,
                span_outer_1,
                outer_pos,
                w,
                color,
                Vec::new(),
                tag,
                build_scene,
                cmds,
                graphic_lines,
            );
            push_stroke_and_gline(
                span_inner_0,
                inner_pos,
                span_inner_1,
                inner_pos,
                w,
                color,
                Vec::new(),
                tag,
                build_scene,
                cmds,
                graphic_lines,
            );
        } else {
            push_stroke_and_gline(
                outer_pos,
                span_outer_0,
                outer_pos,
                span_outer_1,
                w,
                color,
                Vec::new(),
                tag,
                build_scene,
                cmds,
                graphic_lines,
            );
            push_stroke_and_gline(
                inner_pos,
                span_inner_0,
                inner_pos,
                span_inner_1,
                w,
                color,
                Vec::new(),
                tag,
                build_scene,
                cmds,
                graphic_lines,
            );
        }
        return;
    }

    let w = if edge.style == BorderStyle::Thick {
        edge.width_pt.max(1.5)
    } else {
        edge.width_pt
    };
    let pos = 0.5 * (band_min + band_max);
    let dash = border_edge_dash(edge.style);
    if horizontal {
        push_stroke_and_gline(
            span_outer_0,
            pos,
            span_outer_1,
            pos,
            w,
            color,
            dash,
            tag,
            build_scene,
            cmds,
            graphic_lines,
        );
    } else {
        push_stroke_and_gline(
            pos,
            span_outer_0,
            pos,
            span_outer_1,
            w,
            color,
            dash,
            tag,
            build_scene,
            cmds,
            graphic_lines,
        );
    }
}

/// Emit unified paragraph shading (`<w:shd>`) and paragraph borders (`<w:pBdr>`) for a
/// contiguous paragraph slice placed on the current page/column.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_paragraph_box_scene(
    borders: &ParaBorders,
    para_shading: Option<Rgba>,
    col_left: f64,
    col_right: f64,
    slice_top_y: f64,
    slice_bot_y: f64,
    is_first_slice: bool,
    is_last_slice: bool,
    build_scene: bool,
    bg_cmds: &mut Vec<SceneCmd>,
    mid_cmds: &mut Vec<SceneCmd>,
    graphic_lines: &mut Vec<LayoutGraphicLine>,
) {
    let top_b = if is_first_slice {
        borders.top.as_ref().filter(|e| e.is_visible())
    } else {
        None
    };
    let bot_b = if is_last_slice {
        borders.bottom.as_ref().filter(|e| e.is_visible())
    } else {
        None
    };
    let left_b = borders.left.as_ref().filter(|e| e.is_visible());
    let right_b = borders.right.as_ref().filter(|e| e.is_visible());

    if para_shading.is_none()
        && top_b.is_none()
        && bot_b.is_none()
        && left_b.is_none()
        && right_b.is_none()
    {
        return;
    }

    let pad_l = left_b.map(|e| e.space_pt).unwrap_or(0.0);
    let pad_r = right_b.map(|e| e.space_pt).unwrap_or(0.0);
    let pad_t = top_b.map(|e| e.space_pt).unwrap_or(0.0);
    let pad_b = bot_b.map(|e| e.space_pt).unwrap_or(0.0);

    let inner_x0 = col_left - pad_l;
    let inner_x1 = col_right + pad_r;
    let inner_y0 = slice_top_y - pad_t;
    let inner_y1 = slice_bot_y + pad_b;

    if build_scene && let Some(fill) = para_shading {
        let w = (inner_x1 - inner_x0).max(0.5);
        let h = (inner_y1 - inner_y0).max(0.5);
        bg_cmds.push(SceneCmd::FillPath {
            ops: rect_path_ops(inner_x0, inner_y0, w, h),
            fill: FillStyle::Solid(fill),
            bbox_pt: [inner_x0, inner_y0, inner_x1, inner_y1],
            tag: Some("para-shd".to_string()),
        });
    }

    let lw_l = left_b.map(border_edge_total_width).unwrap_or(0.0);
    let lw_r = right_b.map(border_edge_total_width).unwrap_or(0.0);
    let lw_t = top_b.map(border_edge_total_width).unwrap_or(0.0);
    let lw_b = bot_b.map(border_edge_total_width).unwrap_or(0.0);

    let outer_x0 = inner_x0 - lw_l;
    let outer_x1 = inner_x1 + lw_r;
    let outer_y0 = inner_y0 - lw_t;
    let outer_y1 = inner_y1 + lw_b;

    let inner_span_x0 = if left_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_x0 - left_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_x0
    };
    let inner_span_x1 = if right_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_x1 + right_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_x1
    };
    let inner_span_y0 = if top_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_y0 - top_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_y0
    };
    let inner_span_y1 = if bot_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_y1 + bot_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_y1
    };

    if let Some(e) = top_b {
        emit_box_border_edge(
            e,
            true,
            true,
            outer_y0,
            inner_y0,
            outer_x0,
            outer_x1,
            inner_span_x0,
            inner_span_x1,
            "para-border",
            build_scene,
            mid_cmds,
            graphic_lines,
        );
    }
    if let Some(e) = bot_b {
        emit_box_border_edge(
            e,
            true,
            false,
            inner_y1,
            outer_y1,
            outer_x0,
            outer_x1,
            inner_span_x0,
            inner_span_x1,
            "para-border",
            build_scene,
            mid_cmds,
            graphic_lines,
        );
    }
    if let Some(e) = left_b {
        emit_box_border_edge(
            e,
            false,
            true,
            outer_x0,
            inner_x0,
            outer_y0,
            outer_y1,
            inner_span_y0,
            inner_span_y1,
            "para-border",
            build_scene,
            mid_cmds,
            graphic_lines,
        );
    }
    if let Some(e) = right_b {
        emit_box_border_edge(
            e,
            false,
            false,
            inner_x1,
            outer_x1,
            outer_y0,
            outer_y1,
            inner_span_y0,
            inner_span_y1,
            "para-border",
            build_scene,
            mid_cmds,
            graphic_lines,
        );
    }
}

/// Emit section `<w:pgBorders>` strokes on a page, honoring `offsetFrom="page|text"`, `space`,
/// `sz`, `color`, and `double`/`single`/`dashed`/`dotted`/`thick` styles with mitered corners.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_page_borders_scene(
    pb: &PageBorders,
    page_w: f64,
    page_h: f64,
    margin_l: f64,
    margin_r: f64,
    margin_t: f64,
    margin_b: f64,
    build_scene: bool,
    cmds: &mut Vec<SceneCmd>,
    graphic_lines: &mut Vec<LayoutGraphicLine>,
) {
    if !pb.has_any() {
        return;
    }
    let top_b = pb.top.as_ref().filter(|e| e.is_visible());
    let bot_b = pb.bottom.as_ref().filter(|e| e.is_visible());
    let left_b = pb.left.as_ref().filter(|e| e.is_visible());
    let right_b = pb.right.as_ref().filter(|e| e.is_visible());

    let lw_t = top_b.map(border_edge_total_width).unwrap_or(0.0);
    let lw_b = bot_b.map(border_edge_total_width).unwrap_or(0.0);
    let lw_l = left_b.map(border_edge_total_width).unwrap_or(0.0);
    let lw_r = right_b.map(border_edge_total_width).unwrap_or(0.0);

    let (outer_x0, inner_x0, inner_x1, outer_x1, outer_y0, inner_y0, inner_y1, outer_y1) =
        match pb.offset_from {
            PageBorderOffsetFrom::Page => {
                let ox0 = left_b.map(|e| e.space_pt).unwrap_or(margin_l);
                let ix0 = ox0 + lw_l;
                let ox1 = page_w - right_b.map(|e| e.space_pt).unwrap_or(margin_r);
                let ix1 = ox1 - lw_r;
                let oy0 = top_b.map(|e| e.space_pt).unwrap_or(margin_t);
                let iy0 = oy0 + lw_t;
                let oy1 = page_h - bot_b.map(|e| e.space_pt).unwrap_or(margin_b);
                let iy1 = oy1 - lw_b;
                (ox0, ix0, ix1, ox1, oy0, iy0, iy1, oy1)
            }
            PageBorderOffsetFrom::Text => {
                let ix0 = (margin_l - left_b.map(|e| e.space_pt).unwrap_or(0.0)).max(lw_l);
                let ox0 = ix0 - lw_l;
                let ix1 = (page_w - margin_r + right_b.map(|e| e.space_pt).unwrap_or(0.0))
                    .min(page_w - lw_r);
                let ox1 = ix1 + lw_r;
                let iy0 = (margin_t - top_b.map(|e| e.space_pt).unwrap_or(0.0)).max(lw_t);
                let oy0 = iy0 - lw_t;
                let iy1 = (page_h - margin_b + bot_b.map(|e| e.space_pt).unwrap_or(0.0))
                    .min(page_h - lw_b);
                let oy1 = iy1 + lw_b;
                (ox0, ix0, ix1, ox1, oy0, iy0, iy1, oy1)
            }
        };

    let inner_span_x0 = if left_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_x0 - left_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_x0
    };
    let inner_span_x1 = if right_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_x1 + right_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_x1
    };
    let inner_span_y0 = if top_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_y0 - top_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_y0
    };
    let inner_span_y1 = if bot_b.is_some_and(|e| e.style == BorderStyle::Double) {
        inner_y1 + bot_b.map(|e| e.width_pt).unwrap_or(0.0)
    } else {
        outer_y1
    };

    if let Some(e) = top_b {
        emit_box_border_edge(
            e,
            true,
            true,
            outer_y0,
            inner_y0,
            outer_x0,
            outer_x1,
            inner_span_x0,
            inner_span_x1,
            "page-border",
            build_scene,
            cmds,
            graphic_lines,
        );
    }
    if let Some(e) = bot_b {
        emit_box_border_edge(
            e,
            true,
            false,
            inner_y1,
            outer_y1,
            outer_x0,
            outer_x1,
            inner_span_x0,
            inner_span_x1,
            "page-border",
            build_scene,
            cmds,
            graphic_lines,
        );
    }
    if let Some(e) = left_b {
        emit_box_border_edge(
            e,
            false,
            true,
            outer_x0,
            inner_x0,
            outer_y0,
            outer_y1,
            inner_span_y0,
            inner_span_y1,
            "page-border",
            build_scene,
            cmds,
            graphic_lines,
        );
    }
    if let Some(e) = right_b {
        emit_box_border_edge(
            e,
            false,
            false,
            inner_x1,
            outer_x1,
            outer_y0,
            outer_y1,
            inner_span_y0,
            inner_span_y1,
            "page-border",
            build_scene,
            cmds,
            graphic_lines,
        );
    }
}

/// Emit phonetic guide (`<w:ruby>`) `<w:rt>` annotations centered above their `<w:rubyBase>`
/// characters on the positioned `LayoutLine`s of a paragraph slice.
pub(crate) fn emit_ruby_annotations_scene(
    para: &Paragraph,
    placed_lines: &[LayoutLine],
    line_char_offset_start: usize,
    fonts: &mut FontManager,
    fg_cmds: &mut Vec<SceneCmd>,
) {
    if para.rubies.is_empty() || placed_lines.is_empty() {
        return;
    }

    // Flatten positioned chars on this slice with their absolute page coordinates.
    let flat_chars: Vec<&LayoutChar> = placed_lines.iter().flat_map(|l| l.chars.iter()).collect();
    if flat_chars.is_empty() {
        return;
    }
    let slice_chars: Vec<char> = flat_chars
        .iter()
        .filter_map(|c| c.text.chars().next())
        .collect();

    for ruby in &para.rubies {
        let base_chars: Vec<char> = ruby.base_text.chars().collect();
        if base_chars.is_empty() || ruby.ruby_text.is_empty() {
            continue;
        }

        // Compute expected char offset before `ruby.base_item_start` in paragraph text.
        let mut expected_abs = 0usize;
        for item in para.items.iter().take(ruby.base_item_start) {
            if let ParaItem::Run(run) = item {
                match &run.content {
                    RunContent::Text(t) => expected_abs += t.chars().count(),
                    RunContent::Field { cached_text, .. } => {
                        expected_abs += cached_text.chars().count();
                    }
                    RunContent::Revision {
                        kind: RevisionKind::Insert,
                        text,
                        ..
                    } => expected_abs += text.chars().count(),
                    _ => {}
                }
            }
        }

        let target_in_slice = expected_abs.saturating_sub(line_char_offset_start);
        if base_chars.len() > slice_chars.len() {
            continue;
        }

        // Locate the base char span nearest `target_in_slice`.
        let mut best_pos: Option<usize> = None;
        let mut best_dist = usize::MAX;
        let max_start = slice_chars.len() - base_chars.len();
        for pos in 0..=max_start {
            if slice_chars[pos..pos + base_chars.len()] == base_chars[..] {
                let dist = pos.abs_diff(target_in_slice);
                if dist < best_dist {
                    best_dist = dist;
                    best_pos = Some(pos);
                }
            }
        }
        let Some(pos) = best_pos else {
            continue;
        };

        let first = flat_chars[pos];
        let last = flat_chars[pos + base_chars.len() - 1];
        let base_x0 = first.x_pt;
        let base_x1 = if (last.y_baseline_pt - first.y_baseline_pt).abs() < 1.0 {
            last.x_pt + last.adv_pt
        } else {
            first.x_pt + first.adv_pt
        };
        let base_w = (base_x1 - base_x0).max(1.0);
        let rt_size_pt = (f64::from(ruby.hps_half_pt.max(2)) / 2.0).max(3.0);
        let raise_pt = (f64::from(ruby.hps_raise_half_pt.max(0)) / 2.0).max(first.size_pt * 0.8);
        let rt_font = ruby.rt_font.clone().unwrap_or_else(|| "Arial".to_string());
        let rt_color = ruby
            .rt_color
            .as_deref()
            .and_then(parse_ooxml_color)
            .unwrap_or(Rgba::BLACK);

        let mut rt_w = 0.0_f64;
        for ch in ruby.ruby_text.chars() {
            let loaded = fonts.resolve_for_char(&rt_font, false, false, ch);
            rt_w += loaded.glyph_advance_pt(ch, rt_size_pt).1;
        }
        let rt_x = match ruby.align.as_str() {
            "left" => base_x0,
            "right" => base_x1 - rt_w,
            _ => base_x0 + (base_w - rt_w) * 0.5,
        };
        let rt_y_baseline = first.y_baseline_pt - raise_pt;

        fg_cmds.push(SceneCmd::DrawText(SceneText {
            text: ruby.ruby_text.clone(),
            font: rt_font,
            size_pt: rt_size_pt,
            color: rt_color,
            bold: false,
            italic: false,
            x_pt: rt_x,
            y_baseline_pt: rt_y_baseline,
            width_pt: rt_w,
            transform: Affine2D::identity(),
        }));
    }
}
