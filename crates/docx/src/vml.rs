//! VML (`<w:pict>`) and DrawingML shape/textbox/wrapPolygon parser for OOXML `.docx`.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use crate::{attr_i64, attr_str, local_name, parse_blocks_until};
use oxpage_model::*;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// Parse a CSS length token (`120pt`, `1.5in`, `160px`, `4cm`, `40mm`, `120`) into points.
pub(crate) fn parse_css_len_pt(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(v) = s.strip_suffix("pt") {
        v.trim().parse::<f64>().ok()
    } else if let Some(v) = s.strip_suffix("in") {
        v.trim().parse::<f64>().ok().map(|x| x * 72.0)
    } else if let Some(v) = s.strip_suffix("px") {
        v.trim().parse::<f64>().ok().map(|x| x * 0.75)
    } else if let Some(v) = s.strip_suffix("cm") {
        v.trim().parse::<f64>().ok().map(|x| x * 72.0 / 2.54)
    } else if let Some(v) = s.strip_suffix("mm") {
        v.trim().parse::<f64>().ok().map(|x| x * 72.0 / 25.4)
    } else if let Some(v) = s.strip_suffix("emu") {
        v.trim().parse::<f64>().ok().map(|x| x / EMU_PER_PT)
    } else {
        s.parse::<f64>().ok()
    }
}

fn parse_vml_point_pair(raw: &str) -> Option<(f64, f64)> {
    let mut parts = raw.split(',');
    let x = parse_css_len_pt(parts.next()?)?;
    let y = parse_css_len_pt(parts.next()?)?;
    Some((x, y))
}

fn parse_anchor_align(val: &str) -> Option<AnchorAlign> {
    match val.trim().to_ascii_lowercase().as_str() {
        "left" => Some(AnchorAlign::Left),
        "center" => Some(AnchorAlign::Center),
        "right" => Some(AnchorAlign::Right),
        "top" => Some(AnchorAlign::Top),
        "bottom" => Some(AnchorAlign::Bottom),
        "inside" => Some(AnchorAlign::Inside),
        "outside" => Some(AnchorAlign::Outside),
        _ => None,
    }
}

fn apply_vml_css_style(style: &str, shape: &mut DocxShape) -> bool {
    let mut hidden = false;
    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "visibility" => {
                if val.eq_ignore_ascii_case("hidden") {
                    hidden = true;
                }
            }
            "display" => {
                if val.eq_ignore_ascii_case("none") {
                    hidden = true;
                }
            }
            "position" => {
                if val.eq_ignore_ascii_case("absolute") {
                    shape.inline = false;
                }
            }
            "width" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.width_pt = pt.max(0.0);
                }
            }
            "height" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.height_pt = pt.max(0.0);
                }
            }
            "margin-left" | "left" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.x_pt = pt;
                }
            }
            "margin-top" | "top" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.y_pt = pt;
                }
            }
            "rotation" => {
                if let Ok(deg) = val.trim_end_matches("deg").trim().parse::<f64>() {
                    shape.rot_deg = deg;
                }
            }
            "z-index" => {
                if let Ok(z) = val.parse::<i64>()
                    && z < 0
                {
                    shape.behind_doc = true;
                }
            }
            "mso-position-horizontal" => {
                if let Some(al) = parse_anchor_align(val) {
                    shape.inline = false;
                    shape.h_align = Some(al);
                    if al == AnchorAlign::Center {
                        shape.h_align_center = true;
                    }
                }
            }
            "mso-position-vertical" => {
                if let Some(al) = parse_anchor_align(val) {
                    shape.inline = false;
                    shape.v_align = Some(al);
                    if al == AnchorAlign::Center {
                        shape.v_align_center = true;
                    }
                }
            }
            "layout-flow" => {
                if val.to_ascii_lowercase().contains("vertical") {
                    shape.text_direction = TextDirection::VerticalTbRl;
                }
            }
            "mso-position-horizontal-relative" => {
                shape.rel_h = parse_rel_from(Some(val));
            }
            "mso-position-vertical-relative" => {
                shape.rel_v = match val.trim().to_ascii_lowercase().as_str() {
                    "page" => RelFrom::Page,
                    "margin" => RelFrom::Margin,
                    "top-margin-area" | "topmargin" => RelFrom::TopMargin,
                    "bottom-margin-area" | "bottommargin" => RelFrom::BottomMargin,
                    "line" => RelFrom::Line,
                    _ => RelFrom::Paragraph,
                };
            }
            "mso-wrap-distance-top" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.dist_t_pt = pt;
                }
            }
            "mso-wrap-distance-bottom" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.dist_b_pt = pt;
                }
            }
            "mso-wrap-distance-left" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.dist_l_pt = pt;
                }
            }
            "mso-wrap-distance-right" => {
                if let Some(pt) = parse_css_len_pt(val) {
                    shape.dist_r_pt = pt;
                }
            }
            _ => {}
        }
    }
    hidden
}

fn init_vml_shape_from_attrs(tag: &[u8], e: &BytesStart<'_>) -> (DocxShape, bool, bool) {
    let kind = match tag {
        b"rect" => ShapeKind::Rect,
        b"roundrect" => ShapeKind::RoundRect,
        b"oval" => ShapeKind::Oval,
        b"line" => ShapeKind::Line,
        _ => ShapeKind::Custom,
    };
    let mut shape = DocxShape {
        kind,
        inline: true,
        stroke_width_pt: 0.75,
        stroke_color: Some("000000".to_string()),
        ..DocxShape::default()
    };

    let mut hidden = false;
    let mut explicitly_unfilled = false;
    if let Some(style) = attr_str(e, b"style") {
        hidden = apply_vml_css_style(&style, &mut shape);
    }
    if let Some(fc) = attr_str(e, b"fillcolor") {
        let low = fc.trim().to_ascii_lowercase();
        if low == "none" {
            shape.fill_color = None;
            explicitly_unfilled = true;
        } else {
            shape.fill_color = Some(normalize_vml_color(&fc));
        }
    }
    if matches!(
        attr_str(e, b"filled").as_deref(),
        Some("f") | Some("false") | Some("0")
    ) {
        shape.fill_color = None;
        explicitly_unfilled = true;
    }
    if let Some(sc) = attr_str(e, b"strokecolor") {
        let low = sc.trim().to_ascii_lowercase();
        if low == "none" {
            shape.stroke_color = None;
        } else {
            shape.stroke_color = Some(normalize_vml_color(&sc));
        }
    }
    if matches!(
        attr_str(e, b"stroked").as_deref(),
        Some("f") | Some("false") | Some("0")
    ) {
        shape.stroke_color = None;
    }
    if let Some(sw) = attr_str(e, b"strokeweight")
        && let Some(pt) = parse_css_len_pt(&sw)
    {
        shape.stroke_width_pt = pt;
    }
    if let Some(from) = attr_str(e, b"from")
        && let Some(p0) = parse_vml_point_pair(&from)
    {
        shape.line_from = Some(p0);
    }
    if let Some(to) = attr_str(e, b"to")
        && let Some(p1) = parse_vml_point_pair(&to)
    {
        shape.line_to = Some(p1);
    }
    if shape.kind == ShapeKind::Line
        && let (Some((x0, y0)), Some((x1, y1))) = (shape.line_from, shape.line_to)
    {
        if shape.width_pt <= 0.0 {
            shape.width_pt = (x1 - x0).abs().max(1.0);
        }
        if shape.height_pt <= 0.0 {
            shape.height_pt = (y1 - y0).abs().max(1.0);
        }
    }
    if let Some(p) = attr_str(e, b"path") {
        shape.vml_path = Some(p);
    }

    (shape, hidden, explicitly_unfilled)
}

fn apply_vml_child_attrs(
    tag: &[u8],
    e: &BytesStart<'_>,
    shape: &mut DocxShape,
    explicitly_unfilled: &mut bool,
) {
    match tag {
        b"fill" => {
            if matches!(
                attr_str(e, b"on").as_deref(),
                Some("f") | Some("false") | Some("0")
            ) {
                shape.fill_color = None;
                *explicitly_unfilled = true;
            } else {
                if let Some(c) = attr_str(e, b"color") {
                    shape.fill_color = Some(normalize_vml_color(&c));
                    *explicitly_unfilled = false;
                }
                if let Some(op) = attr_str(e, b"opacity").and_then(|s| parse_vml_opacity(&s)) {
                    shape.fill_opacity = Some(op);
                }
            }
        }
        b"textpath" => {
            if let Some(txt) = attr_str(e, b"string")
                && !txt.trim().is_empty()
            {
                if *explicitly_unfilled && shape.stroke_color.is_none() {
                    // Explicit `filled="f" stroked="f"` WordArt is completely invisible in Word/WPS
                    return;
                }
                shape.watermark_text = Some(txt);
                shape.behind_doc = true;
                shape.inline = false;
                if shape.fill_color.is_none() {
                    shape.fill_color = Some("C0C0C0".to_string());
                }
                if shape.h_align.is_none() && shape.x_pt.abs() < 1e-4 {
                    shape.h_align = Some(AnchorAlign::Center);
                    shape.h_align_center = true;
                    shape.rel_h = RelFrom::Margin;
                }
                if shape.v_align.is_none() && shape.y_pt.abs() < 1e-4 {
                    shape.v_align = Some(AnchorAlign::Center);
                    shape.v_align_center = true;
                    shape.rel_v = RelFrom::Margin;
                }
            }
            if let Some(st) = attr_str(e, b"style") {
                for decl in st.split(';') {
                    if let Some((k, v)) = decl.split_once(':')
                        && k.trim().eq_ignore_ascii_case("font-family")
                    {
                        let fam = v.trim().trim_matches('"').trim_matches('\'').trim();
                        if !fam.is_empty() {
                            shape.watermark_font = Some(fam.to_string());
                        }
                    }
                }
            }
        }
        b"stroke" => {
            if matches!(
                attr_str(e, b"on").as_deref(),
                Some("f") | Some("false") | Some("0")
            ) {
                shape.stroke_color = None;
            } else {
                if let Some(c) = attr_str(e, b"color") {
                    shape.stroke_color = Some(c);
                }
                if let Some(w) = attr_str(e, b"weight")
                    && let Some(pt) = parse_css_len_pt(&w)
                {
                    shape.stroke_width_pt = pt;
                }
                if let Some(d) = attr_str(e, b"dashstyle") {
                    shape.stroke_dash = Some(d);
                }
            }
        }
        b"imagedata" => {
            if let Some(rid) = attr_str(e, b"id").or_else(|| attr_str(e, b"relid")) {
                shape.rid = Some(rid);
                if shape.kind == ShapeKind::Custom && shape.vml_path.is_none() {
                    shape.kind = ShapeKind::Image;
                }
            }
        }
        b"wrap" => {
            shape.wrap = match attr_str(e, b"type").as_deref() {
                Some("square") => WrapMode::Square,
                Some("tight") | Some("through") => WrapMode::Tight,
                Some("topAndBottom") => WrapMode::TopAndBottom,
                _ => WrapMode::None,
            };
        }
        _ => {}
    }
}

fn is_vml_shape_tag(ln: &[u8]) -> bool {
    matches!(ln, b"shape" | b"rect" | b"roundrect" | b"oval" | b"line")
}

/// Parse `<w:pict>...</w:pict>` containing one or more VML shapes, images, or textboxes.
pub(crate) fn parse_vml_pict(r: &mut Reader<&[u8]>) -> Vec<DocxShape> {
    let mut shapes = Vec::new();
    let mut cur: Option<(Vec<u8>, DocxShape, bool, bool)> = None;
    let mut buf = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if cur.is_none() && is_vml_shape_tag(ln) {
                    let (sh, hidden, unfilled) = init_vml_shape_from_attrs(ln, e);
                    cur = Some((ln.to_vec(), sh, hidden, unfilled));
                } else if let Some((_, ref mut sh, _, ref mut unfilled)) = cur {
                    if ln == b"txbxContent" {
                        sh.textbox_blocks = parse_blocks_until(r, b"txbxContent");
                        if sh.kind == ShapeKind::Custom && sh.vml_path.is_none() {
                            sh.kind = ShapeKind::TextBox;
                        }
                    } else {
                        apply_vml_child_attrs(ln, e, sh, unfilled);
                    }
                }
            }
            Event::Empty(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if cur.is_none() && is_vml_shape_tag(ln) {
                    let (sh, hidden, _) = init_vml_shape_from_attrs(ln, e);
                    if !hidden
                        && (sh.width_pt > 0.0 || sh.height_pt > 0.0 || sh.line_from.is_some())
                    {
                        shapes.push(sh);
                    }
                } else if let Some((_, ref mut sh, _, ref mut unfilled)) = cur {
                    apply_vml_child_attrs(ln, e, sh, unfilled);
                }
            }
            Event::End(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if let Some((ref tag, _, _, _)) = cur
                    && tag.as_slice() == ln
                {
                    if let Some((_, sh, hidden, _)) = cur.take()
                        && !hidden
                        && (sh.width_pt > 0.0
                            || sh.height_pt > 0.0
                            || sh.line_from.is_some()
                            || !sh.textbox_blocks.is_empty()
                            || sh.rid.is_some()
                            || sh.watermark_text.is_some())
                    {
                        shapes.push(sh);
                    }
                } else if ln == b"pict" {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    shapes
}

/// Result of parsing `<w:drawing>...</w:drawing>`: either a plain backward-compatible `Drawing`
/// or a rich `DocxShape` (DrawingML textbox, preset shape, or image with `wp:wrapPolygon`).
#[allow(clippy::large_enum_variant)]
pub(crate) enum ParsedDrawing {
    Simple(Drawing),
    Rich(DocxShape),
}

pub(crate) fn parse_drawing_element(r: &mut Reader<&[u8]>) -> Option<ParsedDrawing> {
    let mut drw = Drawing {
        inline: true,
        rel_h: RelFrom::Column,
        rel_v: RelFrom::Paragraph,
        wrap: WrapMode::None,
        ..Drawing::default()
    };

    let mut wrap_polygon: Vec<(i64, i64)> = Vec::new();
    let mut textbox_blocks: Vec<Block> = Vec::new();
    let mut is_wsp = false;
    let mut prst_geom: Option<String> = None;
    let mut av_guides: Vec<(String, i64)> = Vec::new();
    let mut fill_color: Option<String> = None;
    let mut no_fill = false;
    let mut stroke_color: Option<String> = None;
    let mut stroke_width_pt = 0.75;
    let mut stroke_dash: Option<String> = None;
    let mut head_end: Option<String> = None;
    let mut tail_end: Option<String> = None;
    let mut flip_h = false;
    let mut flip_v = false;
    let mut group_children: Vec<DocxShape> = Vec::new();
    let mut text_direction = TextDirection::Horizontal;
    let mut h_align_center = false;
    let mut v_align_center = false;
    let mut h_align: Option<AnchorAlign> = None;
    let mut v_align: Option<AnchorAlign> = None;
    let mut doc_pr_hidden = false;

    let mut buf = Vec::new();
    let mut in_pos_h = false;
    let mut in_pos_v = false;
    let mut in_offset = false;
    let mut in_align = false;
    let mut in_wrap_polygon = false;
    let mut in_sp_pr = false;
    let mut in_ln = false;
    let mut in_solid_fill = false;
    let mut in_av_lst = false;

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"inline" => drw.inline = true,
                b"anchor" => {
                    drw.inline = false;
                    drw.dist_t_emu = attr_i64(e, b"distT").unwrap_or(0);
                    drw.dist_b_emu = attr_i64(e, b"distB").unwrap_or(0);
                    drw.dist_l_emu = attr_i64(e, b"distL").unwrap_or(0);
                    drw.dist_r_emu = attr_i64(e, b"distR").unwrap_or(0);
                    drw.behind_doc = attr_str(e, b"behindDoc").as_deref() == Some("1");
                }
                b"positionH" => {
                    in_pos_h = true;
                    drw.rel_h = parse_rel_from(attr_str(e, b"relativeFrom").as_deref());
                }
                b"positionV" => {
                    in_pos_v = true;
                    drw.rel_v = parse_rel_from(attr_str(e, b"relativeFrom").as_deref());
                }
                b"docPr" | b"cNvPr" => {
                    if matches!(attr_str(e, b"hidden").as_deref(), Some("1") | Some("true")) {
                        doc_pr_hidden = true;
                    }
                }
                b"posOffset" => in_offset = true,
                b"align" if in_pos_h || in_pos_v => in_align = true,
                b"bodyPr" => {
                    if let Some(v) = attr_str(e, b"vert") {
                        text_direction = parse_body_pr_vert(&v);
                    }
                }
                b"wrapSquare" => drw.wrap = WrapMode::Square,
                b"wrapTopAndBottom" => drw.wrap = WrapMode::TopAndBottom,
                b"wrapTight" | b"wrapThrough" => drw.wrap = WrapMode::Tight,
                b"wrapNone" => drw.wrap = WrapMode::None,
                b"wrapPolygon" => in_wrap_polygon = true,
                b"wgp" => {
                    let target_w = emu_to_pt(drw.cx_emu).max(1.0);
                    let target_h = emu_to_pt(drw.cy_emu).max(1.0);
                    group_children = parse_wpg_group(r, target_w, target_h);
                }
                b"wsp" => is_wsp = true,
                b"spPr" => in_sp_pr = true,
                b"ln" if in_sp_pr => {
                    in_ln = true;
                    if let Some(w) = attr_i64(e, b"w") {
                        stroke_width_pt = emu_to_pt(w);
                    }
                }
                b"solidFill" if in_sp_pr => in_solid_fill = true,
                b"prstGeom" if in_sp_pr => {
                    prst_geom = attr_str(e, b"prst");
                }
                b"avLst" if in_sp_pr => in_av_lst = true,
                b"xfrm" => {
                    if let Some(rot) = attr_i64(e, b"rot") {
                        drw.rot_deg = (rot as f64) / 60000.0;
                    }
                    if attr_str(e, b"flipH").is_some_and(|v| v == "1" || v == "true") {
                        flip_h = true;
                        drw.flip_h = true;
                    }
                    if attr_str(e, b"flipV").is_some_and(|v| v == "1" || v == "true") {
                        flip_v = true;
                        drw.flip_v = true;
                    }
                }
                b"blip" => {
                    drw.rid = attr_str(e, b"embed").or_else(|| attr_str(e, b"link"));
                }
                b"chart" => {
                    if let Some(id) = attr_str(e, b"id") {
                        drw.rid = Some(id);
                    }
                }
                b"relIds" => {
                    if let Some(id) = attr_str(e, b"dm").or_else(|| attr_str(e, b"lo")) {
                        drw.rid = Some(id);
                    }
                }
                b"srcRect" => {
                    if let Some(l) = attr_i64(e, b"l") {
                        drw.crop_left = (l as f64) / 100000.0;
                    }
                    if let Some(t) = attr_i64(e, b"t") {
                        drw.crop_top = (t as f64) / 100000.0;
                    }
                    if let Some(r_val) = attr_i64(e, b"r") {
                        drw.crop_right = (r_val as f64) / 100000.0;
                    }
                    if let Some(b_val) = attr_i64(e, b"b") {
                        drw.crop_bottom = (b_val as f64) / 100000.0;
                    }
                }
                b"txbxContent" => {
                    textbox_blocks = parse_blocks_until(r, b"txbxContent");
                }
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"extent" => {
                    drw.cx_emu = attr_i64(e, b"cx").unwrap_or(drw.cx_emu);
                    drw.cy_emu = attr_i64(e, b"cy").unwrap_or(drw.cy_emu);
                }
                b"docPr" | b"cNvPr" => {
                    if matches!(attr_str(e, b"hidden").as_deref(), Some("1") | Some("true")) {
                        doc_pr_hidden = true;
                    }
                }
                b"ext" if drw.cx_emu == 0 && drw.cy_emu == 0 => {
                    drw.cx_emu = attr_i64(e, b"cx").unwrap_or(drw.cx_emu);
                    drw.cy_emu = attr_i64(e, b"cy").unwrap_or(drw.cy_emu);
                }
                b"blip" => {
                    drw.rid = attr_str(e, b"embed");
                }
                b"chart" => {
                    if let Some(id) = attr_str(e, b"id") {
                        drw.rid = Some(id);
                    }
                }
                b"relIds" => {
                    if let Some(id) = attr_str(e, b"dm").or_else(|| attr_str(e, b"lo")) {
                        drw.rid = Some(id);
                    }
                }
                b"srcRect" => {
                    if let Some(l) = attr_i64(e, b"l") {
                        drw.crop_left = (l as f64) / 100000.0;
                    }
                    if let Some(t) = attr_i64(e, b"t") {
                        drw.crop_top = (t as f64) / 100000.0;
                    }
                    if let Some(r_val) = attr_i64(e, b"r") {
                        drw.crop_right = (r_val as f64) / 100000.0;
                    }
                    if let Some(b_val) = attr_i64(e, b"b") {
                        drw.crop_bottom = (b_val as f64) / 100000.0;
                    }
                }
                b"wrapSquare" => drw.wrap = WrapMode::Square,
                b"wrapTopAndBottom" => drw.wrap = WrapMode::TopAndBottom,
                b"wrapTight" | b"wrapThrough" => drw.wrap = WrapMode::Tight,
                b"wrapNone" => drw.wrap = WrapMode::None,
                b"start" | b"lineTo" if in_wrap_polygon => {
                    if let (Some(x), Some(y)) = (attr_i64(e, b"x"), attr_i64(e, b"y")) {
                        wrap_polygon.push((x, y));
                    }
                }
                b"prstGeom" if in_sp_pr => {
                    prst_geom = attr_str(e, b"prst");
                }
                b"gd" if in_av_lst => {
                    if let (Some(name), Some(fmla)) = (attr_str(e, b"name"), attr_str(e, b"fmla"))
                        && let Some(val) = parse_guide_val(&fmla)
                    {
                        av_guides.push((name, val));
                    }
                }
                b"srgbClr" if in_solid_fill => {
                    if let Some(v) = attr_str(e, b"val") {
                        if in_ln {
                            stroke_color = Some(v);
                        } else {
                            fill_color = Some(v);
                        }
                    }
                }
                b"schemeClr" if in_solid_fill => {
                    if let Some(v) = attr_str(e, b"val")
                        && let Some(hex) = scheme_color_to_hex(&v)
                    {
                        if in_ln {
                            stroke_color = Some(hex.to_string());
                        } else {
                            fill_color = Some(hex.to_string());
                        }
                    }
                }
                b"headEnd" if in_ln => {
                    head_end = attr_str(e, b"type").filter(|t| t != "none");
                }
                b"tailEnd" if in_ln => {
                    tail_end = attr_str(e, b"type").filter(|t| t != "none");
                }
                b"noFill" if in_sp_pr => {
                    if in_ln {
                        stroke_color = None;
                    } else {
                        no_fill = true;
                        fill_color = None;
                    }
                }
                b"prstDash" if in_ln => {
                    stroke_dash = attr_str(e, b"val");
                }
                b"bodyPr" => {
                    if let Some(v) = attr_str(e, b"vert") {
                        text_direction = parse_body_pr_vert(&v);
                    }
                }
                _ => {}
            },
            Event::Text(ref t) if in_offset || in_align => {
                if let Ok(s) = t.xml_content() {
                    let trimmed = s.trim();
                    if in_align {
                        if let Some(al) = parse_anchor_align(trimmed) {
                            if in_pos_h {
                                h_align = Some(al);
                                if al == AnchorAlign::Center {
                                    h_align_center = true;
                                }
                            } else if in_pos_v {
                                v_align = Some(al);
                                if al == AnchorAlign::Center {
                                    v_align_center = true;
                                }
                            }
                        }
                    } else if let Ok(v) = trimmed.parse::<i64>() {
                        if in_pos_h {
                            drw.pos_h_emu = v;
                        } else if in_pos_v {
                            drw.pos_v_emu = v;
                        }
                    }
                }
            }
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"posOffset" => in_offset = false,
                b"align" => in_align = false,
                b"positionH" => in_pos_h = false,
                b"positionV" => in_pos_v = false,
                b"wrapPolygon" => in_wrap_polygon = false,
                b"solidFill" => in_solid_fill = false,
                b"avLst" => in_av_lst = false,
                b"ln" => in_ln = false,
                b"spPr" => {
                    in_sp_pr = false;
                    in_av_lst = false;
                }
                b"drawing" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if doc_pr_hidden
        || (drw.cx_emu <= 0
            && drw.cy_emu <= 0
            && textbox_blocks.is_empty()
            && group_children.is_empty())
    {
        return None;
    }

    let needs_rich = is_wsp
        || !group_children.is_empty()
        || !textbox_blocks.is_empty()
        || !wrap_polygon.is_empty()
        || prst_geom.is_some()
        || drw.rid.is_none()
        || h_align.is_some()
        || v_align.is_some()
        || !matches!(
            drw.rel_h,
            RelFrom::Column | RelFrom::Margin | RelFrom::Page | RelFrom::Paragraph
        )
        || !matches!(
            drw.rel_v,
            RelFrom::Column | RelFrom::Margin | RelFrom::Page | RelFrom::Paragraph
        );
    if !needs_rich {
        return Some(ParsedDrawing::Simple(drw));
    }

    let kind = if !group_children.is_empty() {
        ShapeKind::Custom
    } else if !textbox_blocks.is_empty() && prst_geom.is_none() {
        ShapeKind::TextBox
    } else if drw.rid.is_some() && !is_wsp && textbox_blocks.is_empty() {
        ShapeKind::Image
    } else {
        match prst_geom.as_deref() {
            Some("roundRect") => ShapeKind::RoundRect,
            Some("ellipse") => ShapeKind::Oval,
            Some("line") | Some("straightConnector1") => ShapeKind::Line,
            _ => {
                if !textbox_blocks.is_empty() {
                    ShapeKind::TextBox
                } else {
                    ShapeKind::Rect
                }
            }
        }
    };

    let crop = drw.crop_rect();
    Some(ParsedDrawing::Rich(DocxShape {
        kind,
        inline: drw.inline,
        width_pt: emu_to_pt(drw.cx_emu).max(1.0),
        height_pt: emu_to_pt(drw.cy_emu).max(1.0),
        x_pt: emu_to_pt(drw.pos_h_emu),
        y_pt: emu_to_pt(drw.pos_v_emu),
        rel_h: drw.rel_h,
        rel_v: drw.rel_v,
        wrap: drw.wrap,
        wrap_polygon,
        dist_t_pt: emu_to_pt(drw.dist_t_emu),
        dist_b_pt: emu_to_pt(drw.dist_b_emu),
        dist_l_pt: emu_to_pt(drw.dist_l_emu),
        dist_r_pt: emu_to_pt(drw.dist_r_emu),
        behind_doc: drw.behind_doc,
        rot_deg: drw.rot_deg,
        fill_color: if no_fill { None } else { fill_color },
        stroke_color,
        stroke_width_pt,
        stroke_dash,
        rid: drw.rid,
        textbox_blocks,
        line_from: None,
        line_to: None,
        vml_path: None,
        prst_geom,
        av_guides,
        head_end,
        tail_end,
        flip_h,
        flip_v,
        children: group_children,
        text_direction,
        watermark_text: None,
        watermark_font: None,
        fill_opacity: None,
        h_align_center,
        v_align_center,
        h_align,
        v_align,
        crop,
    }))
}

fn parse_body_pr_vert(val: &str) -> TextDirection {
    match val {
        "vert" | "eaVert" | "wordArtVert" | "wordArtVertRtl" | "mongolianVert" => {
            TextDirection::VerticalTbRl
        }
        "vert270" => TextDirection::VerticalBtLr,
        _ => TextDirection::Horizontal,
    }
}

fn parse_vml_opacity(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if let Some(f) = s.strip_suffix('f').or_else(|| s.strip_suffix('F')) {
        f.trim()
            .parse::<f64>()
            .ok()
            .map(|v| (v / 65536.0).clamp(0.0, 1.0))
    } else if let Some(p) = s.strip_suffix('%') {
        p.trim()
            .parse::<f64>()
            .ok()
            .map(|v| (v / 100.0).clamp(0.0, 1.0))
    } else {
        s.parse::<f64>().ok().map(|v| v.clamp(0.0, 1.0))
    }
}

fn normalize_vml_color(raw: &str) -> String {
    let first = raw.split_whitespace().next().unwrap_or(raw).trim();
    match first.to_ascii_lowercase().as_str() {
        "silver" => "C0C0C0".to_string(),
        "gray" | "grey" => "808080".to_string(),
        "black" => "000000".to_string(),
        "white" => "FFFFFF".to_string(),
        "red" => "FF0000".to_string(),
        "blue" => "0000FF".to_string(),
        "navy" => "000080".to_string(),
        "green" => "008000".to_string(),
        "maroon" => "800000".to_string(),
        _ => first.to_string(),
    }
}

fn parse_guide_val(fmla: &str) -> Option<i64> {
    let trimmed = fmla.trim();
    trimmed
        .strip_prefix("val ")
        .unwrap_or(trimmed)
        .trim()
        .parse::<i64>()
        .ok()
}

fn scheme_color_to_hex(val: &str) -> Option<&'static str> {
    match val {
        "accent1" => Some("4472C4"),
        "accent2" => Some("ED7D31"),
        "accent3" => Some("A5A5A5"),
        "accent4" => Some("FFC000"),
        "accent5" => Some("5B9BD5"),
        "accent6" => Some("70AD47"),
        "dk1" | "tx1" => Some("1E293B"),
        "lt1" | "bg1" => Some("FFFFFF"),
        "dk2" | "tx2" => Some("334155"),
        "lt2" | "bg2" => Some("F1F5F9"),
        _ => None,
    }
}

/// Recursively parse a `<wpg:wgp>` WordprocessingML DrawingML group shape, projecting child
/// `<wps:wsp>` and nested `<wpg:wgp>` bounds from `(chOff, chExt)` into `(0..target_w, 0..target_h)`.
fn parse_wpg_group(r: &mut Reader<&[u8]>, target_w_pt: f64, target_h_pt: f64) -> Vec<DocxShape> {
    let mut ch_off_x: i64 = 0;
    let mut ch_off_y: i64 = 0;
    let mut ch_ext_cx: i64 = 0;
    let mut ch_ext_cy: i64 = 0;
    let mut in_grp_sp_pr = false;
    let mut raw_children: Vec<(i64, i64, i64, i64, DocxShape)> = Vec::new();
    let mut buf = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"grpSpPr" => in_grp_sp_pr = true,
                b"wsp" => {
                    if let Some((ox, oy, cx, cy, sh)) = parse_grouped_wsp(r) {
                        raw_children.push((ox, oy, cx, cy, sh));
                    }
                }
                b"wgp" => {
                    // Nested group: parse with own chExt then scale below
                    let nested = parse_wpg_group(r, target_w_pt, target_h_pt);
                    for nsh in nested {
                        raw_children.push((
                            (nsh.x_pt * 12700.0) as i64,
                            (nsh.y_pt * 12700.0) as i64,
                            (nsh.width_pt * 12700.0) as i64,
                            (nsh.height_pt * 12700.0) as i64,
                            nsh,
                        ));
                    }
                }
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"chOff" if in_grp_sp_pr => {
                    ch_off_x = attr_i64(e, b"x").unwrap_or(0);
                    ch_off_y = attr_i64(e, b"y").unwrap_or(0);
                }
                b"chExt" if in_grp_sp_pr => {
                    ch_ext_cx = attr_i64(e, b"cx").unwrap_or(0);
                    ch_ext_cy = attr_i64(e, b"cy").unwrap_or(0);
                }
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"grpSpPr" => in_grp_sp_pr = false,
                b"wgp" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    let sx = if ch_ext_cx > 0 {
        target_w_pt / (ch_ext_cx as f64)
    } else {
        1.0 / 12700.0
    };
    let sy = if ch_ext_cy > 0 {
        target_h_pt / (ch_ext_cy as f64)
    } else {
        1.0 / 12700.0
    };

    raw_children
        .into_iter()
        .map(|(ox, oy, cx, cy, mut sh)| {
            sh.x_pt = ((ox - ch_off_x) as f64) * sx;
            sh.y_pt = ((oy - ch_off_y) as f64) * sy;
            sh.width_pt = ((cx as f64) * sx).max(1.0);
            sh.height_pt = ((cy as f64) * sy).max(1.0);
            sh
        })
        .collect()
}

fn parse_grouped_wsp(r: &mut Reader<&[u8]>) -> Option<(i64, i64, i64, i64, DocxShape)> {
    let mut ox: i64 = 0;
    let mut oy: i64 = 0;
    let mut cx: i64 = 0;
    let mut cy: i64 = 0;
    let mut rot_deg = 0.0;
    let mut flip_h = false;
    let mut flip_v = false;
    let mut prst_geom: Option<String> = None;
    let mut av_guides: Vec<(String, i64)> = Vec::new();
    let mut fill_color: Option<String> = None;
    let mut no_fill = false;
    let mut stroke_color: Option<String> = None;
    let mut stroke_width_pt = 0.75;
    let mut stroke_dash: Option<String> = None;
    let mut head_end: Option<String> = None;
    let mut tail_end: Option<String> = None;
    let mut textbox_blocks: Vec<Block> = Vec::new();

    let mut in_sp_pr = false;
    let mut in_ln = false;
    let mut in_solid_fill = false;
    let mut in_av_lst = false;
    let mut buf = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"spPr" => in_sp_pr = true,
                b"ln" if in_sp_pr => {
                    in_ln = true;
                    if let Some(w) = attr_i64(e, b"w") {
                        stroke_width_pt = emu_to_pt(w);
                    }
                }
                b"solidFill" if in_sp_pr => in_solid_fill = true,
                b"prstGeom" if in_sp_pr => prst_geom = attr_str(e, b"prst"),
                b"avLst" if in_sp_pr => in_av_lst = true,
                b"xfrm" if in_sp_pr => {
                    if let Some(rot) = attr_i64(e, b"rot") {
                        rot_deg = (rot as f64) / 60000.0;
                    }
                    flip_h = attr_str(e, b"flipH").is_some_and(|v| v == "1" || v == "true");
                    flip_v = attr_str(e, b"flipV").is_some_and(|v| v == "1" || v == "true");
                }
                b"txbxContent" => textbox_blocks = parse_blocks_until(r, b"txbxContent"),
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"off" if in_sp_pr => {
                    ox = attr_i64(e, b"x").unwrap_or(0);
                    oy = attr_i64(e, b"y").unwrap_or(0);
                }
                b"ext" if in_sp_pr => {
                    cx = attr_i64(e, b"cx").unwrap_or(0);
                    cy = attr_i64(e, b"cy").unwrap_or(0);
                }
                b"prstGeom" if in_sp_pr => prst_geom = attr_str(e, b"prst"),
                b"gd" if in_av_lst => {
                    if let (Some(name), Some(fmla)) = (attr_str(e, b"name"), attr_str(e, b"fmla"))
                        && let Some(val) = parse_guide_val(&fmla)
                    {
                        av_guides.push((name, val));
                    }
                }
                b"srgbClr" if in_solid_fill => {
                    if let Some(v) = attr_str(e, b"val") {
                        if in_ln {
                            stroke_color = Some(v);
                        } else {
                            fill_color = Some(v);
                        }
                    }
                }
                b"schemeClr" if in_solid_fill => {
                    if let Some(v) = attr_str(e, b"val")
                        && let Some(hex) = scheme_color_to_hex(&v)
                    {
                        if in_ln {
                            stroke_color = Some(hex.to_string());
                        } else {
                            fill_color = Some(hex.to_string());
                        }
                    }
                }
                b"noFill" if in_sp_pr => {
                    if in_ln {
                        stroke_color = None;
                    } else {
                        no_fill = true;
                        fill_color = None;
                    }
                }
                b"prstDash" if in_ln => stroke_dash = attr_str(e, b"val"),
                b"headEnd" if in_ln => head_end = attr_str(e, b"type").filter(|t| t != "none"),
                b"tailEnd" if in_ln => tail_end = attr_str(e, b"type").filter(|t| t != "none"),
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"solidFill" => in_solid_fill = false,
                b"avLst" => in_av_lst = false,
                b"ln" => in_ln = false,
                b"spPr" => {
                    in_sp_pr = false;
                    in_av_lst = false;
                }
                b"wsp" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if cx <= 0 && cy <= 0 && textbox_blocks.is_empty() {
        return None;
    }

    let kind = match prst_geom.as_deref() {
        Some("roundRect") => ShapeKind::RoundRect,
        Some("ellipse") => ShapeKind::Oval,
        Some("line") | Some("straightConnector1") => ShapeKind::Line,
        _ if !textbox_blocks.is_empty() && prst_geom.is_none() => ShapeKind::TextBox,
        _ => ShapeKind::Rect,
    };

    Some((
        ox,
        oy,
        cx,
        cy,
        DocxShape {
            kind,
            inline: false,
            width_pt: emu_to_pt(cx).max(1.0),
            height_pt: emu_to_pt(cy).max(1.0),
            x_pt: emu_to_pt(ox),
            y_pt: emu_to_pt(oy),
            rot_deg,
            fill_color: if no_fill { None } else { fill_color },
            stroke_color,
            stroke_width_pt,
            stroke_dash,
            textbox_blocks,
            prst_geom,
            av_guides,
            head_end,
            tail_end,
            flip_h,
            flip_v,
            ..DocxShape::default()
        },
    ))
}

fn parse_rel_from(s: Option<&str>) -> RelFrom {
    match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("page") => RelFrom::Page,
        Some("margin") => RelFrom::Margin,
        Some("paragraph") => RelFrom::Paragraph,
        Some("rightmargin") | Some("right-margin-area") => RelFrom::RightMargin,
        Some("leftmargin") | Some("left-margin-area") => RelFrom::LeftMargin,
        Some("topmargin") | Some("top-margin-area") => RelFrom::TopMargin,
        Some("bottommargin") | Some("bottom-margin-area") => RelFrom::BottomMargin,
        Some("character") | Some("char") => RelFrom::Character,
        Some("line") => RelFrom::Line,
        _ => RelFrom::Column,
    }
}
