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

fn apply_vml_css_style(style: &str, shape: &mut DocxShape) {
    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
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
            "mso-position-horizontal-relative" => {
                shape.rel_h = match val {
                    "page" => RelFrom::Page,
                    "margin" => RelFrom::Margin,
                    _ => RelFrom::Column,
                };
            }
            "mso-position-vertical-relative" => {
                shape.rel_v = match val {
                    "page" => RelFrom::Page,
                    "margin" => RelFrom::Margin,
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
}

fn init_vml_shape_from_attrs(tag: &[u8], e: &BytesStart<'_>) -> DocxShape {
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

    if let Some(style) = attr_str(e, b"style") {
        apply_vml_css_style(&style, &mut shape);
    }
    if let Some(fc) = attr_str(e, b"fillcolor") {
        let low = fc.trim().to_ascii_lowercase();
        if low == "none" {
            shape.fill_color = None;
        } else {
            shape.fill_color = Some(fc);
        }
    }
    if matches!(
        attr_str(e, b"filled").as_deref(),
        Some("f") | Some("false") | Some("0")
    ) {
        shape.fill_color = None;
    }
    if let Some(sc) = attr_str(e, b"strokecolor") {
        let low = sc.trim().to_ascii_lowercase();
        if low == "none" {
            shape.stroke_color = None;
        } else {
            shape.stroke_color = Some(sc);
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

    shape
}

fn apply_vml_child_attrs(tag: &[u8], e: &BytesStart<'_>, shape: &mut DocxShape) {
    match tag {
        b"fill" => {
            if matches!(
                attr_str(e, b"on").as_deref(),
                Some("f") | Some("false") | Some("0")
            ) {
                shape.fill_color = None;
            } else if let Some(c) = attr_str(e, b"color") {
                shape.fill_color = Some(c);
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
    let mut cur: Option<(Vec<u8>, DocxShape)> = None;
    let mut buf = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if cur.is_none() && is_vml_shape_tag(ln) {
                    cur = Some((ln.to_vec(), init_vml_shape_from_attrs(ln, e)));
                } else if let Some((_, ref mut sh)) = cur {
                    if ln == b"txbxContent" {
                        sh.textbox_blocks = parse_blocks_until(r, b"txbxContent");
                        if sh.kind == ShapeKind::Custom && sh.vml_path.is_none() {
                            sh.kind = ShapeKind::TextBox;
                        }
                    } else {
                        apply_vml_child_attrs(ln, e, sh);
                    }
                }
            }
            Event::Empty(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if cur.is_none() && is_vml_shape_tag(ln) {
                    let sh = init_vml_shape_from_attrs(ln, e);
                    if sh.width_pt > 0.0 || sh.height_pt > 0.0 || sh.line_from.is_some() {
                        shapes.push(sh);
                    }
                } else if let Some((_, ref mut sh)) = cur {
                    apply_vml_child_attrs(ln, e, sh);
                }
            }
            Event::End(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if let Some((ref tag, _)) = cur
                    && tag.as_slice() == ln
                {
                    if let Some((_, sh)) = cur.take()
                        && (sh.width_pt > 0.0
                            || sh.height_pt > 0.0
                            || sh.line_from.is_some()
                            || !sh.textbox_blocks.is_empty()
                            || sh.rid.is_some())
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
pub(crate) enum ParsedDrawing {
    Simple(Drawing),
    Rich(DocxShape),
}

pub(crate) fn parse_drawing_element(r: &mut Reader<&[u8]>) -> Option<ParsedDrawing> {
    let mut drw = Drawing {
        inline: true,
        cx_emu: 0,
        cy_emu: 0,
        rot_deg: 0.0,
        crop_left: 0.0,
        rid: None,
        pos_h_emu: 0,
        pos_v_emu: 0,
        rel_h: RelFrom::Column,
        rel_v: RelFrom::Paragraph,
        dist_t_emu: 0,
        dist_b_emu: 0,
        dist_l_emu: 0,
        dist_r_emu: 0,
        wrap: WrapMode::None,
        behind_doc: false,
    };

    let mut wrap_polygon: Vec<(i64, i64)> = Vec::new();
    let mut textbox_blocks: Vec<Block> = Vec::new();
    let mut is_wsp = false;
    let mut prst_geom: Option<String> = None;
    let mut fill_color: Option<String> = None;
    let mut no_fill = false;
    let mut stroke_color: Option<String> = None;
    let mut stroke_width_pt = 0.75;
    let mut stroke_dash: Option<String> = None;

    let mut buf = Vec::new();
    let mut in_pos_h = false;
    let mut in_pos_v = false;
    let mut in_offset = false;
    let mut in_wrap_polygon = false;
    let mut in_sp_pr = false;
    let mut in_ln = false;
    let mut in_solid_fill = false;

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
                b"posOffset" => in_offset = true,
                b"wrapSquare" => drw.wrap = WrapMode::Square,
                b"wrapTopAndBottom" => drw.wrap = WrapMode::TopAndBottom,
                b"wrapTight" | b"wrapThrough" => drw.wrap = WrapMode::Tight,
                b"wrapNone" => drw.wrap = WrapMode::None,
                b"wrapPolygon" => in_wrap_polygon = true,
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
                b"xfrm" => {
                    if let Some(rot) = attr_i64(e, b"rot") {
                        drw.rot_deg = (rot as f64) / 60000.0;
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
                b"srgbClr" if in_solid_fill => {
                    if let Some(v) = attr_str(e, b"val") {
                        if in_ln {
                            stroke_color = Some(v);
                        } else {
                            fill_color = Some(v);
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
                b"prstDash" if in_ln => {
                    stroke_dash = attr_str(e, b"val");
                }
                _ => {}
            },
            Event::Text(ref t) if in_offset => {
                if let Ok(s) = t.xml_content()
                    && let Ok(v) = s.trim().parse::<i64>()
                {
                    if in_pos_h {
                        drw.pos_h_emu = v;
                    } else if in_pos_v {
                        drw.pos_v_emu = v;
                    }
                }
            }
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"posOffset" => in_offset = false,
                b"positionH" => in_pos_h = false,
                b"positionV" => in_pos_v = false,
                b"wrapPolygon" => in_wrap_polygon = false,
                b"solidFill" => in_solid_fill = false,
                b"ln" => in_ln = false,
                b"spPr" => in_sp_pr = false,
                b"drawing" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if drw.cx_emu <= 0 && drw.cy_emu <= 0 && textbox_blocks.is_empty() {
        return None;
    }

    let needs_rich =
        is_wsp || !textbox_blocks.is_empty() || !wrap_polygon.is_empty() || drw.rid.is_none();
    if !needs_rich {
        return Some(ParsedDrawing::Simple(drw));
    }

    let kind = if !textbox_blocks.is_empty() && prst_geom.is_none() {
        ShapeKind::TextBox
    } else if drw.rid.is_some() && !is_wsp && textbox_blocks.is_empty() {
        ShapeKind::Image
    } else {
        match prst_geom.as_deref() {
            Some("roundRect") => ShapeKind::RoundRect,
            Some("ellipse") => ShapeKind::Oval,
            Some("line") => ShapeKind::Line,
            _ => {
                if !textbox_blocks.is_empty() {
                    ShapeKind::TextBox
                } else {
                    ShapeKind::Rect
                }
            }
        }
    };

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
    }))
}

fn parse_rel_from(s: Option<&str>) -> RelFrom {
    match s {
        Some("page") => RelFrom::Page,
        Some("margin") => RelFrom::Margin,
        Some("paragraph") => RelFrom::Paragraph,
        _ => RelFrom::Column,
    }
}
