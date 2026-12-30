//! Pure-Rust `.ppt` (PowerPoint 97-2003 binary record stream) parser into
//! `oxpage_pptx::PresentationDoc`.

use crate::LegacyError;
use crate::cfbf::CfbfArchive;
use encoding_rs::WINDOWS_1252;
use flate2::read::ZlibDecoder;
use oxpage_model::{Rgba, SecurityLimits};
use oxpage_pptx::{
    BodyProps, ColorSpec, GeometrySpec, ParaProps, PictureNode, PlaceholderRef, PptxFill, PptxLine,
    PresentationDoc, RunProps, ShapeNode, Slide, SlideElement, TextBody, TextParagraph, TextRun,
    TextStyleLevels, ThemeData, Transform2D,
};
use std::collections::HashMap;
use std::io::Read;

const DEFAULT_SLIDE_W_EMU: i64 = 9_144_000; // 720 pt (4:3)
const DEFAULT_SLIDE_H_EMU: i64 = 6_858_000; // 540 pt (4:3)
const MAX_CONTAINER_DEPTH: usize = 64;

const RT_DOCUMENT_ATOM: u16 = 0x03E9;
const RT_SLIDE_CONTAINER: u16 = 0x03EE;
const RT_SLIDE_PERSIST_ATOM: u16 = 0x03F3;
const RT_TEXT_HEADER_ATOM: u16 = 0x0F9F;
const RT_TEXT_CHARS_ATOM: u16 = 0x0FA0;
const RT_STYLE_TEXT_PROP_ATOM: u16 = 0x0FA1;
const RT_TEXT_BYTES_ATOM: u16 = 0x0FA8;
const RT_SLIDE_LIST_WITH_TEXT: u16 = 0x0FF0;

const ESCHER_BSTORE_CONTAINER: u16 = 0xF001;
const ESCHER_SPGR_CONTAINER: u16 = 0xF003;
const ESCHER_SP_CONTAINER: u16 = 0xF004;
const ESCHER_FBSE: u16 = 0xF007;
const ESCHER_SPGR: u16 = 0xF009;
const ESCHER_OPT: u16 = 0xF00B;
const ESCHER_CHILD_ANCHOR: u16 = 0xF00F;
const ESCHER_CLIENT_ANCHOR: u16 = 0xF010;

/// Parse a binary `.ppt` (PowerPoint 97-2003 inside OLE2/CFBF) file into
/// `oxpage_pptx::PresentationDoc`.
pub fn parse_ppt_bytes(bytes: &[u8]) -> Result<PresentationDoc, LegacyError> {
    parse_ppt_bytes_with_limits(bytes, &SecurityLimits::default())
}

/// Parse a binary `.ppt` file enforcing explicit `SecurityLimits`.
pub fn parse_ppt_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<PresentationDoc, LegacyError> {
    let archive = CfbfArchive::parse_with_limits(bytes, limits)?;
    let stream = archive.read_stream_ignore_case("PowerPoint Document")?;
    let pictures_stream = archive.read_stream_ignore_case("Pictures").ok();

    if stream.len() < 8 {
        return Err(LegacyError::InvalidFormat(
            "PowerPoint Document stream too small".into(),
        ));
    }

    let mut media: HashMap<String, Vec<u8>> = HashMap::new();
    let mut pib_to_media: HashMap<u32, String> = HashMap::new();
    if let Some(ref pic_bytes) = pictures_stream {
        extract_ppt_pictures(&stream, pic_bytes, &mut pib_to_media, &mut media);
    }

    let mut ctx = PptParseContext {
        slide_width_emu: DEFAULT_SLIDE_W_EMU,
        slide_height_emu: DEFAULT_SLIDE_H_EMU,
        slide_containers: Vec::new(),
        slwt_slides: Vec::new(),
        pib_to_media: &pib_to_media,
    };

    walk_top_level(&stream, &mut ctx, 0);

    let mut slides: Vec<Slide> = Vec::new();
    let slide_w = ctx.slide_width_emu;
    let slide_h = ctx.slide_height_emu;

    if !ctx.slide_containers.is_empty() {
        for (idx, mut parsed_slide) in ctx.slide_containers.into_iter().enumerate() {
            // If a SlideContainer had no inline text shapes, supplement from SlideListWithText if available.
            if parsed_slide.elements.is_empty()
                && let Some(slwt) = ctx.slwt_slides.get(idx)
            {
                parsed_slide.elements = build_shapes_from_text_blocks(
                    &slwt.texts,
                    slide_w,
                    slide_h,
                    (idx as u32) * 100 + 1,
                );
            }
            let slide_id = ctx
                .slwt_slides
                .get(idx)
                .map_or(256 + idx as u32, |s| s.slide_id);
            slides.push(Slide {
                index: idx,
                slide_id,
                path: format!("ppt/slides/slide{}.xml", idx + 1),
                elements: parsed_slide.elements,
                ..Slide::default()
            });
        }
    } else if !ctx.slwt_slides.is_empty() {
        for (idx, slwt) in ctx.slwt_slides.into_iter().enumerate() {
            let elements = build_shapes_from_text_blocks(
                &slwt.texts,
                slide_w,
                slide_h,
                (idx as u32) * 100 + 1,
            );
            slides.push(Slide {
                index: idx,
                slide_id: slwt.slide_id,
                path: format!("ppt/slides/slide{}.xml", idx + 1),
                elements,
                ..Slide::default()
            });
        }
    }

    Ok(PresentationDoc {
        slide_width_emu: slide_w,
        slide_height_emu: slide_h,
        theme: ThemeData::default(),
        slides,
        media,
        ..PresentationDoc::default()
    })
}

struct PptParseContext<'a> {
    slide_width_emu: i64,
    slide_height_emu: i64,
    slide_containers: Vec<ParsedSlideContainer>,
    slwt_slides: Vec<SlwtSlide>,
    pib_to_media: &'a HashMap<u32, String>,
}

struct ParsedSlideContainer {
    elements: Vec<SlideElement>,
}

struct SlwtSlide {
    slide_id: u32,
    texts: Vec<TextBlock>,
}

#[derive(Debug, Clone)]
struct TextBlock {
    text_type: u32,
    text: String,
}

#[derive(Debug, Clone, Copy)]
struct RecordHeader {
    rec_ver: u8,
    rec_instance: u16,
    rec_type: u16,
    rec_len: usize,
}

fn read_record_header(data: &[u8], pos: usize) -> Option<(RecordHeader, &[u8], usize)> {
    if pos + 8 > data.len() {
        return None;
    }
    let ver_inst = u16::from_le_bytes([data[pos], data[pos + 1]]);
    let rec_ver = (ver_inst & 0x000F) as u8;
    let rec_instance = (ver_inst >> 4) & 0x0FFF;
    let rec_type = u16::from_le_bytes([data[pos + 2], data[pos + 3]]);
    let rec_len =
        u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) as usize;
    let payload_start = pos + 8;
    let payload_end = payload_start.checked_add(rec_len)?;
    if payload_end > data.len() {
        return None;
    }
    Some((
        RecordHeader {
            rec_ver,
            rec_instance,
            rec_type,
            rec_len,
        },
        &data[payload_start..payload_end],
        payload_end,
    ))
}

fn walk_top_level(data: &[u8], ctx: &mut PptParseContext<'_>, depth: usize) {
    if depth > MAX_CONTAINER_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            RT_DOCUMENT_ATOM => {
                if payload.len() >= 8 {
                    let sx = i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                    let sy = i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                    if sx > 0 && sy > 0 {
                        ctx.slide_width_emu = master_units_to_emu(sx);
                        ctx.slide_height_emu = master_units_to_emu(sy);
                    }
                }
            }
            RT_SLIDE_LIST_WITH_TEXT => {
                // rec_instance == 0 corresponds to slides (1 = masters, 2 = notes)
                if hdr.rec_instance == 0 {
                    parse_slide_list_with_text(payload, &mut ctx.slwt_slides);
                }
            }
            RT_SLIDE_CONTAINER => {
                let mut elements = Vec::new();
                let mut shape_id = (ctx.slide_containers.len() as u32 + 1) * 1000;
                let mut loose_texts = Vec::new();
                let mut current_text_type = 1u32;
                walk_slide_container(
                    payload,
                    &mut elements,
                    &mut loose_texts,
                    &mut current_text_type,
                    &mut shape_id,
                    None,
                    ctx.pib_to_media,
                    0,
                );
                if !loose_texts.is_empty() {
                    let loose_shapes = build_shapes_from_text_blocks(
                        &loose_texts,
                        ctx.slide_width_emu,
                        ctx.slide_height_emu,
                        shape_id,
                    );
                    elements.extend(loose_shapes);
                }
                ctx.slide_containers.push(ParsedSlideContainer { elements });
            }
            _ => {
                if hdr.rec_ver == 0x0F && hdr.rec_len > 0 {
                    walk_top_level(payload, ctx, depth + 1);
                }
            }
        }
    }
}

fn parse_slide_list_with_text(data: &[u8], out: &mut Vec<SlwtSlide>) {
    let mut pos = 0usize;
    let mut current_text_type = 1u32;
    let mut next_auto_id = 256u32;

    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            RT_SLIDE_PERSIST_ATOM => {
                let slide_id = if payload.len() >= 16 {
                    u32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]])
                } else {
                    let id = next_auto_id;
                    next_auto_id += 1;
                    id
                };
                out.push(SlwtSlide {
                    slide_id,
                    texts: Vec::new(),
                });
                current_text_type = 1;
            }
            RT_TEXT_HEADER_ATOM => {
                if payload.len() >= 4 {
                    current_text_type =
                        u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                }
            }
            RT_TEXT_CHARS_ATOM => {
                let text = decode_utf16le(payload);
                if !text.is_empty() {
                    if out.is_empty() {
                        out.push(SlwtSlide {
                            slide_id: next_auto_id,
                            texts: Vec::new(),
                        });
                        next_auto_id += 1;
                    }
                    if let Some(last) = out.last_mut() {
                        last.texts.push(TextBlock {
                            text_type: current_text_type,
                            text,
                        });
                    }
                }
            }
            RT_TEXT_BYTES_ATOM => {
                let text = WINDOWS_1252.decode(payload).0.into_owned();
                if !text.is_empty() {
                    if out.is_empty() {
                        out.push(SlwtSlide {
                            slide_id: next_auto_id,
                            texts: Vec::new(),
                        });
                        next_auto_id += 1;
                    }
                    if let Some(last) = out.last_mut() {
                        last.texts.push(TextBlock {
                            text_type: current_text_type,
                            text,
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct GroupCoordTransform {
    /// Group local coordinate box `[left, top, right, bottom]` from `ESCHER_SPGR` (`0xF009`).
    ch_left: f64,
    ch_top: f64,
    ch_w: f64,
    ch_h: f64,
    /// Target EMU bounding box on slide `[off_x, off_y, ext_cx, ext_cy]`.
    off_x: f64,
    off_y: f64,
    ext_cx: f64,
    ext_cy: f64,
}

impl GroupCoordTransform {
    fn map_child_anchor(&self, left: i32, top: i32, right: i32, bottom: i32) -> Transform2D {
        let sx = if self.ch_w.abs() > 1e-6 {
            self.ext_cx / self.ch_w
        } else {
            12_700.0 / 8.0
        };
        let sy = if self.ch_h.abs() > 1e-6 {
            self.ext_cy / self.ch_h
        } else {
            12_700.0 / 8.0
        };
        let x0 = self.off_x + (f64::from(left) - self.ch_left) * sx;
        let y0 = self.off_y + (f64::from(top) - self.ch_top) * sy;
        let x1 = self.off_x + (f64::from(right) - self.ch_left) * sx;
        let y1 = self.off_y + (f64::from(bottom) - self.ch_top) * sy;
        Transform2D {
            off_x: x0.round() as i64,
            off_y: y0.round() as i64,
            ext_cx: (x1 - x0).round().max(0.0) as i64,
            ext_cy: (y1 - y0).round().max(0.0) as i64,
            has_off: true,
            has_ext: true,
            ..Transform2D::default()
        }
    }
}

#[derive(Debug, Clone, Default)]
struct EscherVisualProps {
    fill_color: Option<Rgba>,
    has_fill: Option<bool>,
    line_color: Option<Rgba>,
    line_width_emu: Option<i64>,
    has_line: Option<bool>,
    pib: Option<u32>,
}

#[derive(Debug, Clone, Default)]
struct PptCharStyle {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    size_pt: Option<u16>,
    color: Option<Rgba>,
}

#[allow(clippy::too_many_arguments)]
fn walk_slide_container(
    data: &[u8],
    elements: &mut Vec<SlideElement>,
    loose_texts: &mut Vec<TextBlock>,
    current_text_type: &mut u32,
    shape_id: &mut u32,
    group_tf: Option<GroupCoordTransform>,
    pib_to_media: &HashMap<u32, String>,
    depth: usize,
) {
    if depth > MAX_CONTAINER_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            ESCHER_SPGR_CONTAINER => {
                walk_spgr_container(
                    payload,
                    elements,
                    loose_texts,
                    current_text_type,
                    shape_id,
                    group_tf,
                    pib_to_media,
                    depth + 1,
                );
            }
            ESCHER_SP_CONTAINER => {
                if let Some(el) = parse_sp_container(payload, shape_id, group_tf, pib_to_media) {
                    elements.push(el);
                }
            }
            RT_TEXT_HEADER_ATOM => {
                if payload.len() >= 4 {
                    *current_text_type =
                        u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                }
            }
            RT_TEXT_CHARS_ATOM => {
                let text = decode_utf16le(payload);
                if !text.is_empty() {
                    loose_texts.push(TextBlock {
                        text_type: *current_text_type,
                        text,
                    });
                }
            }
            RT_TEXT_BYTES_ATOM => {
                let text = WINDOWS_1252.decode(payload).0.into_owned();
                if !text.is_empty() {
                    loose_texts.push(TextBlock {
                        text_type: *current_text_type,
                        text,
                    });
                }
            }
            _ => {
                if hdr.rec_ver == 0x0F && hdr.rec_len > 0 {
                    walk_slide_container(
                        payload,
                        elements,
                        loose_texts,
                        current_text_type,
                        shape_id,
                        group_tf,
                        pib_to_media,
                        depth + 1,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_spgr_container(
    data: &[u8],
    elements: &mut Vec<SlideElement>,
    loose_texts: &mut Vec<TextBlock>,
    current_text_type: &mut u32,
    shape_id: &mut u32,
    parent_tf: Option<GroupCoordTransform>,
    pib_to_media: &HashMap<u32, String>,
    depth: usize,
) {
    if depth > MAX_CONTAINER_DEPTH {
        return;
    }
    let mut pos = 0usize;
    let mut is_first_sp = true;
    let mut cur_group_tf = parent_tf;

    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            ESCHER_SP_CONTAINER => {
                if is_first_sp {
                    is_first_sp = false;
                    // First SpContainer inside SpgrContainer defines the group's coordinate space
                    // when it carries an ESCHER_SPGR (0xF009) record.
                    if has_escher_spgr(payload) {
                        if let Some(gtf) = parse_group_header_sp(payload, parent_tf) {
                            cur_group_tf = Some(gtf);
                        }
                        continue;
                    }
                }
                if let Some(el) = parse_sp_container(payload, shape_id, cur_group_tf, pib_to_media)
                {
                    elements.push(el);
                }
            }
            ESCHER_SPGR_CONTAINER => {
                walk_spgr_container(
                    payload,
                    elements,
                    loose_texts,
                    current_text_type,
                    shape_id,
                    cur_group_tf,
                    pib_to_media,
                    depth + 1,
                );
            }
            _ => {
                if hdr.rec_ver == 0x0F && hdr.rec_len > 0 {
                    walk_slide_container(
                        payload,
                        elements,
                        loose_texts,
                        current_text_type,
                        shape_id,
                        cur_group_tf,
                        pib_to_media,
                        depth + 1,
                    );
                }
            }
        }
    }
}

fn has_escher_spgr(data: &[u8]) -> bool {
    let mut pos = 0usize;
    while let Some((hdr, _, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        if hdr.rec_type == ESCHER_SPGR {
            return true;
        }
    }
    false
}

fn parse_group_header_sp(
    data: &[u8],
    parent_tf: Option<GroupCoordTransform>,
) -> Option<GroupCoordTransform> {
    let mut spgr_rect: Option<(i32, i32, i32, i32)> = None;
    let mut client_xfrm: Option<Transform2D> = None;
    let mut child_rect: Option<(i32, i32, i32, i32)> = None;

    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            ESCHER_SPGR if payload.len() >= 16 => {
                let l = i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let t = i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let r = i32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
                let b = i32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]);
                spgr_rect = Some((l, t, r, b));
            }
            ESCHER_CLIENT_ANCHOR => {
                client_xfrm = parse_client_anchor(payload);
            }
            ESCHER_CHILD_ANCHOR if payload.len() >= 16 => {
                let l = i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let t = i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let r = i32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
                let b = i32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]);
                child_rect = Some((l, t, r, b));
            }
            _ => {}
        }
    }

    let (gl, gt, gr, gb) = spgr_rect?;
    let gw = f64::from(gr.saturating_sub(gl));
    let gh = f64::from(gb.saturating_sub(gt));
    if gw <= 0.0 || gh <= 0.0 {
        return None;
    }

    let target_xfrm = if let Some(xf) = client_xfrm {
        xf
    } else if let Some((cl, ct, cr, cb)) = child_rect {
        if let Some(ptf) = parent_tf {
            ptf.map_child_anchor(cl, ct, cr, cb)
        } else {
            Transform2D {
                off_x: master_units_to_emu(cl),
                off_y: master_units_to_emu(ct),
                ext_cx: master_units_to_emu(cr.saturating_sub(cl)).max(0),
                ext_cy: master_units_to_emu(cb.saturating_sub(ct)).max(0),
                has_off: true,
                has_ext: true,
                ..Transform2D::default()
            }
        }
    } else {
        return None;
    };

    Some(GroupCoordTransform {
        ch_left: f64::from(gl),
        ch_top: f64::from(gt),
        ch_w: gw,
        ch_h: gh,
        off_x: target_xfrm.off_x as f64,
        off_y: target_xfrm.off_y as f64,
        ext_cx: target_xfrm.ext_cx as f64,
        ext_cy: target_xfrm.ext_cy as f64,
    })
}

fn parse_sp_container(
    data: &[u8],
    shape_id: &mut u32,
    group_tf: Option<GroupCoordTransform>,
    pib_to_media: &HashMap<u32, String>,
) -> Option<SlideElement> {
    let mut client_anchor: Option<Transform2D> = None;
    let mut child_anchor: Option<(i32, i32, i32, i32)> = None;
    let mut texts: Vec<TextBlock> = Vec::new();
    let mut style_runs: Vec<PptCharStyle> = Vec::new();
    let mut visual = EscherVisualProps::default();
    let mut current_text_type = 4u32; // Other

    walk_sp_children(
        data,
        &mut client_anchor,
        &mut child_anchor,
        &mut texts,
        &mut style_runs,
        &mut visual,
        &mut current_text_type,
        0,
    );

    let pic_media_key = visual.pib.and_then(|pib| pib_to_media.get(&pib)).cloned();
    let has_visible_fill = visual.has_fill == Some(true) && visual.fill_color.is_some();
    let has_visible_line = visual.has_line == Some(true) && visual.line_color.is_some();
    if texts.is_empty() && pic_media_key.is_none() && !has_visible_fill && !has_visible_line {
        return None;
    }

    let first_type = texts.first().map_or(4, |b| b.text_type);
    let is_title = matches!(first_type, 0 | 6);
    let xfrm = if let Some(ca) = client_anchor {
        ca
    } else if let Some((l, t, r, b)) = child_anchor {
        if let Some(gtf) = group_tf {
            gtf.map_child_anchor(l, t, r, b)
        } else {
            Transform2D {
                off_x: master_units_to_emu(l),
                off_y: master_units_to_emu(t),
                ext_cx: master_units_to_emu(r.saturating_sub(l)).max(0),
                ext_cy: master_units_to_emu(b.saturating_sub(t)).max(0),
                has_off: true,
                has_ext: true,
                ..Transform2D::default()
            }
        }
    } else {
        default_shape_transform(is_title, DEFAULT_SLIDE_W_EMU, DEFAULT_SLIDE_H_EMU, 0)
    };

    let id = *shape_id;
    *shape_id += 1;

    if let Some(media_key) = pic_media_key
        && texts.is_empty()
    {
        return Some(SlideElement::Picture(Box::new(PictureNode {
            id: id.to_string(),
            name: format!("LegacyPicture {id}"),
            xfrm,
            media_key,
            ..PictureNode::default()
        })));
    }

    let combined = texts
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join("\r");

    let mut node = build_shape_node_styled(id, first_type, &combined, xfrm, &style_runs);
    if has_visible_fill && let Some(c) = visual.fill_color {
        node.fill = Some(PptxFill::Solid(ColorSpec::srgb(c)));
    }
    if has_visible_line && let Some(c) = visual.line_color {
        node.line = Some(PptxLine {
            width_emu: Some(visual.line_width_emu.unwrap_or(9_525)),
            fill: Some(PptxFill::Solid(ColorSpec::srgb(c))),
            ..PptxLine::default()
        });
    } else if has_visible_fill {
        // Group table cells with explicit fills often carry clean white cell dividers when line is omitted
        node.line = Some(PptxLine {
            width_emu: Some(12_700),
            fill: Some(PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(255, 255, 255)))),
            ..PptxLine::default()
        });
    }
    Some(SlideElement::Shape(Box::new(node)))
}

#[allow(clippy::too_many_arguments)]
fn walk_sp_children(
    data: &[u8],
    client_anchor: &mut Option<Transform2D>,
    child_anchor: &mut Option<(i32, i32, i32, i32)>,
    texts: &mut Vec<TextBlock>,
    style_runs: &mut Vec<PptCharStyle>,
    visual: &mut EscherVisualProps,
    current_text_type: &mut u32,
    depth: usize,
) {
    if depth > MAX_CONTAINER_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            ESCHER_CLIENT_ANCHOR => {
                if let Some(xfrm) = parse_client_anchor(payload) {
                    *client_anchor = Some(xfrm);
                }
            }
            ESCHER_CHILD_ANCHOR if payload.len() >= 16 => {
                let l = i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let t = i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let r = i32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
                let b = i32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]);
                *child_anchor = Some((l, t, r, b));
            }
            ESCHER_OPT => {
                parse_escher_fopt(payload, usize::from(hdr.rec_instance), visual);
            }
            RT_TEXT_HEADER_ATOM => {
                if payload.len() >= 4 {
                    *current_text_type =
                        u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                }
            }
            RT_TEXT_CHARS_ATOM => {
                let text = decode_utf16le(payload);
                if !text.is_empty() {
                    texts.push(TextBlock {
                        text_type: *current_text_type,
                        text,
                    });
                }
            }
            RT_TEXT_BYTES_ATOM => {
                let text = WINDOWS_1252.decode(payload).0.into_owned();
                if !text.is_empty() {
                    texts.push(TextBlock {
                        text_type: *current_text_type,
                        text,
                    });
                }
            }
            RT_STYLE_TEXT_PROP_ATOM => {
                if let Some(last_txt) = texts.last() {
                    let char_len = last_txt.text.chars().count();
                    let parsed = parse_style_text_prop_atom(payload, char_len);
                    if !parsed.is_empty() {
                        *style_runs = parsed;
                    }
                }
            }
            _ => {
                if hdr.rec_ver == 0x0F && hdr.rec_len > 0 {
                    walk_sp_children(
                        payload,
                        client_anchor,
                        child_anchor,
                        texts,
                        style_runs,
                        visual,
                        current_text_type,
                        depth + 1,
                    );
                }
            }
        }
    }
}

fn decode_escher_color(val: u32) -> Option<Rgba> {
    let flag = (val >> 24) & 0xFF;
    // 0x00 or 0x02 or 0xFE = direct 0x00BBGGRR RGB color
    if matches!(flag, 0x00 | 0x02 | 0xFE) {
        let r = (val & 0xFF) as u8;
        let g = ((val >> 8) & 0xFF) as u8;
        let b = ((val >> 16) & 0xFF) as u8;
        Some(Rgba::rgb(r, g, b))
    } else if flag == 0x08 {
        // Basic Office scheme color fallback
        match val & 0xFF {
            0 => Some(Rgba::rgb(255, 255, 255)),
            1 => Some(Rgba::rgb(0, 0, 0)),
            4 => Some(Rgba::rgb(79, 129, 189)),
            5 => Some(Rgba::rgb(192, 80, 77)),
            _ => None,
        }
    } else {
        None
    }
}

fn parse_escher_fopt(payload: &[u8], prop_count: usize, visual: &mut EscherVisualProps) {
    for k in 0..prop_count {
        let off = k * 6;
        if off + 6 > payload.len() {
            break;
        }
        let pid = u16::from_le_bytes([payload[off], payload[off + 1]]) & 0x3FFF;
        let val = u32::from_le_bytes([
            payload[off + 2],
            payload[off + 3],
            payload[off + 4],
            payload[off + 5],
        ]);
        match pid {
            0x0104 => {
                // pib (1-based index into OfficeArtBStoreContainer)
                if val > 0 {
                    visual.pib = Some(val);
                }
            }
            0x0181 => {
                visual.fill_color = decode_escher_color(val);
            }
            0x01BF => {
                // Bit 20 = fUsefFilled, bit 4 = fFilled
                if (val & 0x0010_0000) != 0 {
                    visual.has_fill = Some((val & 0x0000_0010) != 0);
                }
            }
            0x01C0 => {
                visual.line_color = decode_escher_color(val);
            }
            0x01CB => {
                visual.line_width_emu = Some(i64::from(val));
            }
            0x01FF => {
                // Bit 19 = fUsefLine, bit 3 = fLine
                if (val & 0x0008_0000) != 0 {
                    visual.has_line = Some((val & 0x0000_0008) != 0);
                }
            }
            _ => {}
        }
    }
}

fn parse_style_text_prop_atom(payload: &[u8], text_char_len: usize) -> Vec<PptCharStyle> {
    let target_len = text_char_len + 1;
    let mut pos = 0usize;
    let mut pf_covered = 0usize;

    // 1. Skip TextPFRuns covering `text_char_len + 1` characters
    while pf_covered < target_len && pos + 10 <= payload.len() {
        let count = u32::from_le_bytes([
            payload[pos],
            payload[pos + 1],
            payload[pos + 2],
            payload[pos + 3],
        ]) as usize;
        // indent_level: u16 at pos+4..pos+6
        let mask = u32::from_le_bytes([
            payload[pos + 6],
            payload[pos + 7],
            payload[pos + 8],
            payload[pos + 9],
        ]);
        pos += 10;
        if (mask & 0x000F) != 0 {
            pos += 2;
        }
        if (mask & 0x0080) != 0 {
            pos += 2;
        }
        if (mask & 0x0010) != 0 {
            pos += 2;
        }
        if (mask & 0x0040) != 0 {
            pos += 2;
        }
        if (mask & 0x0020) != 0 {
            pos += 4;
        }
        if (mask & 0x0800) != 0 {
            pos += 2;
        }
        if (mask & 0x1000) != 0 {
            pos += 2;
        }
        if (mask & 0x2000) != 0 {
            pos += 2;
        }
        if (mask & 0x4000) != 0 {
            pos += 2;
        }
        if (mask & 0x0100) != 0 {
            pos += 2;
        }
        if (mask & 0x0400) != 0 {
            pos += 2;
        }
        if (mask & 0x8000) != 0 {
            pos += 2;
        }
        if (mask & 0x0010_0000) != 0 {
            if pos + 2 > payload.len() {
                return Vec::new();
            }
            let tab_cnt = usize::from(u16::from_le_bytes([payload[pos], payload[pos + 1]]));
            pos += 2 + tab_cnt * 4;
        }
        if (mask & 0x0001_0000) != 0 {
            pos += 2;
        }
        if (mask & 0x000E_0000) != 0 {
            pos += 2;
        }
        if (mask & 0x0020_0000) != 0 {
            pos += 2;
        }
        if pos > payload.len() || count == 0 {
            return Vec::new();
        }
        pf_covered = pf_covered.saturating_add(count);
    }

    // 2. Parse TextCFRuns covering `text_char_len + 1` characters
    let mut out = Vec::new();
    let mut cf_covered = 0usize;
    while cf_covered < target_len && pos + 8 <= payload.len() {
        let count = u32::from_le_bytes([
            payload[pos],
            payload[pos + 1],
            payload[pos + 2],
            payload[pos + 3],
        ]) as usize;
        let mask = u32::from_le_bytes([
            payload[pos + 4],
            payload[pos + 5],
            payload[pos + 6],
            payload[pos + 7],
        ]);
        pos += 8;
        if count == 0 {
            break;
        }

        let mut st = PptCharStyle::default();
        if (mask & 0x0000_FFFF) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let flags = u16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            if (mask & 0x0001) != 0 {
                st.bold = Some((flags & 0x0001) != 0);
            }
            if (mask & 0x0002) != 0 {
                st.italic = Some((flags & 0x0002) != 0);
            }
            if (mask & 0x0004) != 0 {
                st.underline = Some((flags & 0x0004) != 0);
            }
        }
        if (mask & 0x0001_0000) != 0 {
            pos += 2; // typeface
        }
        if (mask & 0x0020_0000) != 0 {
            pos += 2; // oldEATypeface
        }
        if (mask & 0x0040_0000) != 0 {
            pos += 2; // ansiTypeface
        }
        if (mask & 0x0080_0000) != 0 {
            pos += 2; // symbolTypeface
        }
        if (mask & 0x0002_0000) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            st.size_pt = Some(u16::from_le_bytes([payload[pos], payload[pos + 1]]));
            pos += 2;
        }
        if (mask & 0x0004_0000) != 0 {
            if pos + 4 > payload.len() {
                break;
            }
            let cval = u32::from_le_bytes([
                payload[pos],
                payload[pos + 1],
                payload[pos + 2],
                payload[pos + 3],
            ]);
            pos += 4;
            st.color = decode_escher_color(cval);
        }
        if (mask & 0x0008_0000) != 0 {
            pos += 2; // position
        }
        if pos > payload.len() {
            break;
        }
        cf_covered = cf_covered.saturating_add(count);
        out.push(st);
    }

    out
}

fn parse_client_anchor(payload: &[u8]) -> Option<Transform2D> {
    // MS-PPT ClientAnchor:
    // 8 bytes (small): top: i16, left: i16, right: i16, bottom: i16 (master units)
    // 16 bytes (large): top: i32, left: i32, right: i32, bottom: i32 (master units)
    let (top, left, right, bottom) = if payload.len() == 8 {
        let top = i32::from(i16::from_le_bytes([payload[0], payload[1]]));
        let left = i32::from(i16::from_le_bytes([payload[2], payload[3]]));
        let right = i32::from(i16::from_le_bytes([payload[4], payload[5]]));
        let bottom = i32::from(i16::from_le_bytes([payload[6], payload[7]]));
        (top, left, right, bottom)
    } else if payload.len() >= 16 {
        let top = i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
        let left = i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
        let right = i32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
        let bottom = i32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]);
        (top, left, right, bottom)
    } else {
        return None;
    };

    let off_x = master_units_to_emu(left);
    let off_y = master_units_to_emu(top);
    let ext_cx = master_units_to_emu(right.saturating_sub(left)).max(0);
    let ext_cy = master_units_to_emu(bottom.saturating_sub(top)).max(0);

    Some(Transform2D {
        off_x,
        off_y,
        ext_cx,
        ext_cy,
        has_off: true,
        has_ext: true,
        ..Transform2D::default()
    })
}

fn build_shapes_from_text_blocks(
    blocks: &[TextBlock],
    slide_w: i64,
    slide_h: i64,
    start_id: u32,
) -> Vec<SlideElement> {
    let mut elements = Vec::with_capacity(blocks.len());
    for (i, blk) in blocks.iter().enumerate() {
        let is_title = matches!(blk.text_type, 0 | 6);
        let xfrm = default_shape_transform(is_title, slide_w, slide_h, i);
        let node = build_shape_node(start_id + i as u32, blk.text_type, &blk.text, xfrm);
        elements.push(SlideElement::Shape(Box::new(node)));
    }
    elements
}

fn default_shape_transform(is_title: bool, slide_w: i64, slide_h: i64, idx: usize) -> Transform2D {
    let margin_x = slide_w / 15;
    let width = (slide_w - margin_x * 2).max(1);
    if is_title {
        Transform2D {
            off_x: margin_x,
            off_y: slide_h / 12,
            ext_cx: width,
            ext_cy: slide_h / 6,
            has_off: true,
            has_ext: true,
            ..Transform2D::default()
        }
    } else {
        let top = slide_h / 4 + ((idx.saturating_sub(1)) as i64) * (slide_h / 6);
        let height = (slide_h * 2 / 3).min((slide_h - top).max(slide_h / 6));
        Transform2D {
            off_x: margin_x,
            off_y: top.min(slide_h.saturating_sub(height)),
            ext_cx: width,
            ext_cy: height,
            has_off: true,
            has_ext: true,
            ..Transform2D::default()
        }
    }
}

fn build_shape_node(id: u32, text_type: u32, text: &str, xfrm: Transform2D) -> ShapeNode {
    build_shape_node_styled(id, text_type, text, xfrm, &[])
}

fn build_shape_node_styled(
    id: u32,
    text_type: u32,
    text: &str,
    xfrm: Transform2D,
    style_runs: &[PptCharStyle],
) -> ShapeNode {
    let is_title = matches!(text_type, 0 | 6);
    let default_font_size = if is_title { 3600 } else { 1800 };
    let ph_type = if is_title {
        Some("title".to_string())
    } else if matches!(text_type, 1 | 7 | 8) {
        Some("body".to_string())
    } else {
        None
    };

    let first_style = style_runs.first();
    let font_size = first_style
        .and_then(|s| s.size_pt)
        .filter(|&sz| sz > 0)
        .map_or(default_font_size, |sz| i32::from(sz) * 100);
    let bold = first_style
        .and_then(|s| s.bold)
        .or(if is_title { Some(true) } else { None });
    let italic = first_style.and_then(|s| s.italic);
    let underline = first_style.and_then(|s| s.underline);
    let color = first_style.and_then(|s| s.color).map(ColorSpec::srgb);

    let paragraphs: Vec<TextParagraph> = text
        .split(['\r', '\n'])
        .map(|line| {
            let clean = line.replace('\x0B', "\n");
            TextParagraph {
                ppr: ParaProps::default(),
                runs: vec![TextRun {
                    text: clean,
                    rpr: RunProps {
                        size_hundredths_pt: Some(font_size),
                        bold,
                        italic,
                        underline,
                        color: color.clone(),
                        ..RunProps::default()
                    },
                    is_break: false,
                    is_tab: false,
                    field_type: None,
                    math: None,
                }],
                end_rpr: RunProps::default(),
            }
        })
        .collect();

    ShapeNode {
        id: id.to_string(),
        name: if is_title {
            format!("Title {id}")
        } else {
            format!("TextBox {id}")
        },
        placeholder: ph_type.map(|t| PlaceholderRef {
            ph_type: Some(t),
            idx: None,
        }),
        xfrm,
        geometry: Some(GeometrySpec::default()),
        text_body: if text.is_empty() {
            None
        } else {
            Some(TextBody {
                body_pr: BodyProps::default(),
                lst_style: TextStyleLevels::default(),
                paragraphs,
            })
        },
        ..ShapeNode::default()
    }
}

fn extract_ppt_pictures(
    doc_stream: &[u8],
    pictures_stream: &[u8],
    pib_to_media: &mut HashMap<u32, String>,
    media: &mut HashMap<String, Vec<u8>>,
) {
    let mut delays: Vec<Option<usize>> = Vec::new();
    collect_bstore_delays(doc_stream, &mut delays, 0);

    if !delays.is_empty() {
        for (idx, delay_opt) in delays.into_iter().enumerate() {
            let pib = (idx as u32) + 1;
            if let Some(off) = delay_opt
                && let Some((ext, bytes)) = decode_escher_blip_at(pictures_stream, off)
            {
                let key = format!("ppt/media/legacy_pic_{pib}.{ext}");
                media.insert(key.clone(), bytes);
                pib_to_media.insert(pib, key);
            }
        }
        return;
    }

    // Fallback when BStoreContainer is absent: scan sequential OfficeArtBlip records in Pictures stream
    let mut pos = 0usize;
    let mut pib = 1u32;
    while pos + 8 <= pictures_stream.len() && pib <= 1024 {
        let Some((hdr, _, next_pos)) = read_record_header(pictures_stream, pos) else {
            break;
        };
        if let Some((ext, bytes)) = decode_escher_blip_at(pictures_stream, pos) {
            let key = format!("ppt/media/legacy_pic_{pib}.{ext}");
            media.insert(key.clone(), bytes);
            pib_to_media.insert(pib, key);
            pib += 1;
        }
        if next_pos <= pos || hdr.rec_len > pictures_stream.len() {
            break;
        }
        pos = next_pos;
    }
}

fn collect_bstore_delays(data: &[u8], delays: &mut Vec<Option<usize>>, depth: usize) {
    if depth > MAX_CONTAINER_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            ESCHER_BSTORE_CONTAINER => {
                let mut bp = 0usize;
                while let Some((bhdr, bpay, bnext)) = read_record_header(payload, bp) {
                    bp = bnext;
                    if bhdr.rec_type == ESCHER_FBSE && bpay.len() >= 36 {
                        let fo_delay = u32::from_le_bytes([bpay[28], bpay[29], bpay[30], bpay[31]]);
                        let c_ref = u32::from_le_bytes([bpay[24], bpay[25], bpay[26], bpay[27]]);
                        if c_ref > 0 && fo_delay != u32::MAX {
                            delays.push(Some(fo_delay as usize));
                        } else {
                            delays.push(None);
                        }
                    }
                }
            }
            _ => {
                if hdr.rec_ver == 0x0F && hdr.rec_len > 0 {
                    collect_bstore_delays(payload, delays, depth + 1);
                }
            }
        }
    }
}

fn decode_escher_blip_at(pictures_stream: &[u8], off: usize) -> Option<(&'static str, Vec<u8>)> {
    let (hdr, payload, _) = read_record_header(pictures_stream, off)?;
    let inst = hdr.rec_instance;

    // MS-ODRAW §2.2.23 OfficeArtBlip record types
    match hdr.rec_type {
        // Bitmap BLIPs: 16B UID (+ 16B optional UID2) + 1B tag (0xFF) + raw image bytes
        0xF01D | 0xF02A => {
            // JPEG (RGB / CMYK)
            let has_uid2 = inst == 0x46B || inst == 0x6E3;
            let skip = if has_uid2 { 33 } else { 17 };
            let raw = payload.get(skip..)?;
            if raw.len() >= 4 {
                Some(("jpg", raw.to_vec()))
            } else {
                None
            }
        }
        0xF01E => {
            // PNG
            let has_uid2 = inst == 0x6E1;
            let skip = if has_uid2 { 33 } else { 17 };
            let raw = payload.get(skip..)?;
            if raw.len() >= 8 {
                Some(("png", raw.to_vec()))
            } else {
                None
            }
        }
        0xF01F => {
            // DIB (BITMAPINFOHEADER + bits -> prepend 14-byte BM file header)
            let has_uid2 = inst == 0x7A9;
            let skip = if has_uid2 { 33 } else { 17 };
            let dib = payload.get(skip..)?;
            if dib.len() < 40 {
                return None;
            }
            let hdr_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
            let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
            let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]) as usize;
            let palette_entries = if clr_used > 0 {
                clr_used
            } else if bit_count <= 8 {
                1usize << bit_count
            } else {
                0
            };
            let off_bits = 14usize
                .checked_add(hdr_size)?
                .checked_add(palette_entries.saturating_mul(4))?;
            let total_size = 14usize.checked_add(dib.len())?;
            let mut bmp = Vec::with_capacity(total_size);
            bmp.extend_from_slice(b"BM");
            bmp.extend_from_slice(&(u32::try_from(total_size).ok()?).to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&(u32::try_from(off_bits).ok()?).to_le_bytes());
            bmp.extend_from_slice(dib);
            Some(("bmp", bmp))
        }
        0xF029 => {
            // TIFF
            let has_uid2 = inst == 0x6E5;
            let skip = if has_uid2 { 33 } else { 17 };
            let raw = payload.get(skip..)?;
            if raw.len() >= 8 {
                Some(("tif", raw.to_vec()))
            } else {
                None
            }
        }
        0xF01A | 0xF01B => {
            // Metafile BLIPs: EMF (0xF01A) / WMF (0xF01B)
            // Layout: 16B UID (+ 16B optional UID2) + 34B MetafileHeader (compression byte at +32) + data
            let has_uid2 = (hdr.rec_type == 0xF01A && inst == 0x3D5)
                || (hdr.rec_type == 0xF01B && inst == 0x217);
            let uid_len = if has_uid2 { 32 } else { 16 };
            let meta_hdr = payload.get(uid_len..uid_len + 34)?;
            let compression = meta_hdr[32];
            let body = payload.get(uid_len + 34..)?;
            let ext = if hdr.rec_type == 0xF01A { "emf" } else { "wmf" };
            if compression == 0x00 {
                let dec = ZlibDecoder::new(body);
                let mut out = Vec::new();
                // Cap decompressed metafile to 32 MiB to prevent zip-bomb OOM
                dec.take(32 * 1024 * 1024).read_to_end(&mut out).ok()?;
                (!out.is_empty()).then_some((ext, out))
            } else {
                (!body.is_empty()).then_some((ext, body.to_vec()))
            }
        }
        _ => None,
    }
}

/// Convert PowerPoint master units (576 units/inch = 8 units/pt) into EMU (914400 EMU/inch).
#[inline]
fn master_units_to_emu(mu: i32) -> i64 {
    (i64::from(mu) * 12_700) / 8
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub(crate) mod tests {
    use super::*;
    use crate::cfbf::test_writer::build_cfbf_v3;

    fn make_record(ver: u8, instance: u16, rec_type: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        let ver_inst = (u16::from(ver) & 0x0F) | ((instance & 0x0FFF) << 4);
        out.extend_from_slice(&ver_inst.to_le_bytes());
        out.extend_from_slice(&rec_type.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    pub(crate) fn build_synthetic_ppt() -> Vec<u8> {
        // DocumentAtom: 10in x 7.5in = 5760 x 4320 master units
        let mut doc_atom = vec![0u8; 40];
        doc_atom[0..4].copy_from_slice(&5760i32.to_le_bytes());
        doc_atom[4..8].copy_from_slice(&4320i32.to_le_bytes());
        let doc_atom_rec = make_record(1, 0, RT_DOCUMENT_ATOM, &doc_atom);

        // SlideListWithText (instance 0) with 2 slides
        let mut slwt_payload = Vec::new();
        let mut spa1 = vec![0u8; 20];
        spa1[12..16].copy_from_slice(&256u32.to_le_bytes());
        slwt_payload.extend_from_slice(&make_record(0, 0, RT_SLIDE_PERSIST_ATOM, &spa1));

        let mut spa2 = vec![0u8; 20];
        spa2[12..16].copy_from_slice(&257u32.to_le_bytes());
        slwt_payload.extend_from_slice(&make_record(0, 0, RT_SLIDE_PERSIST_ATOM, &spa2));
        slwt_payload.extend_from_slice(&make_record(
            0,
            0,
            RT_TEXT_HEADER_ATOM,
            &0u32.to_le_bytes(),
        ));
        slwt_payload.extend_from_slice(&make_record(
            0,
            0,
            RT_TEXT_BYTES_ATOM,
            b"Second Slide Title",
        ));

        let slwt_rec = make_record(0x0F, 0, RT_SLIDE_LIST_WITH_TEXT, &slwt_payload);
        let doc_container = make_record(0x0F, 0, 0x03E8, &[doc_atom_rec, slwt_rec].concat());

        // Slide 1: SlideContainer with Escher SpContainer (ClientAnchor + UTF-16LE Title) + TextBytesAtom body
        let mut anchor = Vec::new();
        anchor.extend_from_slice(&400i16.to_le_bytes()); // top = 50pt
        anchor.extend_from_slice(&480i16.to_le_bytes()); // left = 60pt
        anchor.extend_from_slice(&5280i16.to_le_bytes()); // right = 660pt (width 600pt)
        anchor.extend_from_slice(&1200i16.to_le_bytes()); // bottom = 150pt (height 100pt)
        let anchor_rec = make_record(0, 0, ESCHER_CLIENT_ANCHOR, &anchor);

        let mut title_utf16 = Vec::new();
        for u in "季度报告 Q4".encode_utf16() {
            title_utf16.extend_from_slice(&u.to_le_bytes());
        }
        let textbox_inner = [
            make_record(0, 0, RT_TEXT_HEADER_ATOM, &0u32.to_le_bytes()),
            make_record(0, 0, RT_TEXT_CHARS_ATOM, &title_utf16),
        ]
        .concat();
        let client_textbox = make_record(0x0F, 0, 0xF00D, &textbox_inner);
        let sp_title = make_record(
            0x0F,
            0,
            ESCHER_SP_CONTAINER,
            &[anchor_rec, client_textbox].concat(),
        );

        let body_inner = [
            make_record(0, 0, RT_TEXT_HEADER_ATOM, &1u32.to_le_bytes()),
            make_record(0, 0, RT_TEXT_BYTES_ATOM, b"Line 1\rLine 2"),
        ]
        .concat();
        let sp_body = make_record(
            0x0F,
            0,
            ESCHER_SP_CONTAINER,
            &make_record(0x0F, 0, 0xF00D, &body_inner),
        );

        let spgr = make_record(0x0F, 0, 0xF003, &[sp_title, sp_body].concat());
        let dg = make_record(0x0F, 0, 0xF002, &spgr);
        let pp_drawing = make_record(0x0F, 0, 0x040C, &dg);
        let slide1 = make_record(0x0F, 0, RT_SLIDE_CONTAINER, &pp_drawing);

        // Slide 2: empty SlideContainer (will pull text from SlideListWithText!)
        let slide2 = make_record(0x0F, 0, RT_SLIDE_CONTAINER, &[]);

        let mut stream = Vec::new();
        stream.extend_from_slice(&doc_container);
        stream.extend_from_slice(&slide1);
        stream.extend_from_slice(&slide2);

        build_cfbf_v3(&[("PowerPoint Document", &stream)])
    }

    #[test]
    fn parses_synthetic_ppt_slides_anchors_and_text() {
        let bytes = build_synthetic_ppt();
        let pres = parse_ppt_bytes(&bytes).unwrap();

        assert_eq!(pres.slide_width_emu, 9_144_000);
        assert_eq!(pres.slide_height_emu, 6_858_000);
        assert_eq!(pres.slides.len(), 2);

        // Slide 1: 2 shapes (Title with ClientAnchor, Body with 2 paragraphs)
        let s0 = &pres.slides[0];
        assert_eq!(s0.slide_id, 256);
        assert_eq!(s0.elements.len(), 2);

        match &s0.elements[0] {
            SlideElement::Shape(sh) => {
                // left=60pt -> 762_000 EMU, top=50pt -> 635_000 EMU, width=600pt -> 7_620_000 EMU
                assert_eq!(sh.xfrm.off_x, 762_000);
                assert_eq!(sh.xfrm.off_y, 635_000);
                assert_eq!(sh.xfrm.ext_cx, 7_620_000);
                assert_eq!(sh.xfrm.ext_cy, 1_270_000);
                let tb = sh.text_body.as_ref().unwrap();
                assert_eq!(tb.paragraphs[0].runs[0].text, "季度报告 Q4");
                assert_eq!(tb.paragraphs[0].runs[0].rpr.size_hundredths_pt, Some(3600));
            }
            _ => panic!("expected shape"),
        }

        match &s0.elements[1] {
            SlideElement::Shape(sh) => {
                let tb = sh.text_body.as_ref().unwrap();
                assert_eq!(tb.paragraphs.len(), 2);
                assert_eq!(tb.paragraphs[0].runs[0].text, "Line 1");
                assert_eq!(tb.paragraphs[1].runs[0].text, "Line 2");
            }
            _ => panic!("expected shape"),
        }

        // Slide 2 pulled text from SlideListWithText
        let s1 = &pres.slides[1];
        assert_eq!(s1.slide_id, 257);
        assert_eq!(s1.elements.len(), 1);
        match &s1.elements[0] {
            SlideElement::Shape(sh) => {
                let tb = sh.text_body.as_ref().unwrap();
                assert_eq!(tb.paragraphs[0].runs[0].text, "Second Slide Title");
            }
            _ => panic!("expected shape"),
        }
    }

    #[test]
    fn parse_legacy_ppt_pictures_stream_and_pib_picture_node() {
        // Build a synthetic Pictures stream containing a 1-UID PNG OfficeArtBlip (0xF01E, inst 0x6E0)
        let mut png_bytes = vec![0u8; 24];
        png_bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png_bytes[8..12].copy_from_slice(&13u32.to_be_bytes());
        png_bytes[12..16].copy_from_slice(b"IHDR");
        png_bytes[16..20].copy_from_slice(&16u32.to_be_bytes());
        png_bytes[20..24].copy_from_slice(&16u32.to_be_bytes());

        let mut blip_payload = vec![0u8; 17];
        blip_payload[16] = 0xFF;
        blip_payload.extend_from_slice(&png_bytes);
        let pictures_stream = make_record(0, 0x6E0, 0xF01E, &blip_payload);

        // OfficeArtFBSE (0xF007): 36-byte header with cRef=1 at [24..28] and foDelay=0 at [28..32]
        let mut fbse_pay = vec![0u8; 36];
        fbse_pay[0] = 6; // msoblipPNG
        fbse_pay[24..28].copy_from_slice(&1u32.to_le_bytes());
        fbse_pay[28..32].copy_from_slice(&0u32.to_le_bytes());
        let fbse = make_record(2, 6, ESCHER_FBSE, &fbse_pay);
        let bstore = make_record(0x0F, 1, ESCHER_BSTORE_CONTAINER, &fbse);

        // Slide SpContainer with ClientAnchor + FOPT pib=1 (0x0104)
        let mut anchor = Vec::new();
        for v in [100i16, 120, 600, 900] {
            anchor.extend_from_slice(&v.to_le_bytes());
        }
        let client_anchor = make_record(0, 0, ESCHER_CLIENT_ANCHOR, &anchor);
        let mut opt_pay = Vec::new();
        opt_pay.extend_from_slice(&0x0104u16.to_le_bytes());
        opt_pay.extend_from_slice(&1u32.to_le_bytes());
        let fopt = make_record(3, 1, ESCHER_OPT, &opt_pay);
        let mut sp_pay = Vec::new();
        sp_pay.extend_from_slice(&client_anchor);
        sp_pay.extend_from_slice(&fopt);
        let sp = make_record(0x0F, 0, ESCHER_SP_CONTAINER, &sp_pay);
        let slide = make_record(0x0F, 0, RT_SLIDE_CONTAINER, &sp);

        let mut doc_stream = Vec::new();
        doc_stream.extend_from_slice(&bstore);
        doc_stream.extend_from_slice(&slide);

        let cfbf = build_cfbf_v3(&[
            ("PowerPoint Document", &doc_stream),
            ("Pictures", &pictures_stream),
        ]);
        let pres = parse_ppt_bytes(&cfbf).expect("parse legacy ppt with picture");
        assert_eq!(pres.slides.len(), 1);
        assert_eq!(pres.media.len(), 1);
        match &pres.slides[0].elements[0] {
            SlideElement::Picture(pic) => {
                assert_eq!(pic.media_key, "ppt/media/legacy_pic_1.png");
                assert_eq!(pres.media.get(&pic.media_key).unwrap(), &png_bytes);
            }
            other => panic!("expected Picture element, got {other:?}"),
        }
    }
}
