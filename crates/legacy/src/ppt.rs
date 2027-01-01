//! Pure-Rust `.ppt` (PowerPoint 97-2003 binary record stream) parser into
//! `oxpage_pptx::PresentationDoc`.

use crate::LegacyError;
use crate::cfbf::CfbfArchive;
use encoding_rs::WINDOWS_1252;
use flate2::read::ZlibDecoder;
use oxpage_model::{Rgba, SecurityLimits};
use oxpage_pptx::{
    BodyProps, BulletSpec, ColorSpec, GeometrySpec, ParaProps, PictureNode, PlaceholderRef,
    PptxFill, PptxLine, PresentationDoc, RunProps, ShapeNode, Slide, SlideBackground, SlideElement,
    SpacingValue, TextAlign, TextBody, TextParagraph, TextRun, TextStyleLevels, ThemeData,
    Transform2D,
};
use std::collections::HashMap;
use std::io::Read;

const DEFAULT_SLIDE_W_EMU: i64 = 9_144_000; // 720 pt (4:3)
const DEFAULT_SLIDE_H_EMU: i64 = 6_858_000; // 540 pt (4:3)
const MAX_CONTAINER_DEPTH: usize = 64;

const RT_DOCUMENT_ATOM: u16 = 0x03E9;
const RT_SLIDE_CONTAINER: u16 = 0x03EE;
const RT_SLIDE_PERSIST_ATOM: u16 = 0x03F3;
const RT_MAIN_MASTER_CONTAINER: u16 = 0x03F8;
const RT_COLOR_SCHEME_ATOM: u16 = 0x07DC;
const RT_TEXT_HEADER_ATOM: u16 = 0x0F9F;
const RT_TEXT_CHARS_ATOM: u16 = 0x0FA0;
const RT_STYLE_TEXT_PROP_ATOM: u16 = 0x0FA1;
const RT_TEXT_BYTES_ATOM: u16 = 0x0FA8;
const RT_FONT_ENTITY_ATOM: u16 = 0x0FBA;
const RT_SLIDE_LIST_WITH_TEXT: u16 = 0x0FF0;
const RT_EX_OLE_OBJ_STG: u16 = 0x1011;

const ESCHER_BSTORE_CONTAINER: u16 = 0xF001;
const ESCHER_SPGR_CONTAINER: u16 = 0xF003;
const ESCHER_SP_CONTAINER: u16 = 0xF004;
const ESCHER_FBSE: u16 = 0xF007;
const ESCHER_SPGR: u16 = 0xF009;
const ESCHER_SP: u16 = 0xF00A;
const ESCHER_OPT: u16 = 0xF00B;
const ESCHER_CHILD_ANCHOR: u16 = 0xF00F;
const ESCHER_CLIENT_ANCHOR: u16 = 0xF010;

/// Parse a binary `.ppt` (PowerPoint 97-2003 inside OLE2/CFBF) file into
/// `oxpage_pptx::PresentationDoc`.
pub fn parse_ppt_bytes(bytes: &[u8]) -> Result<PresentationDoc, LegacyError> {
    parse_ppt_bytes_with_password(bytes, None)
}

/// Parse a binary `.ppt` file with an optional password for RC4 / CryptoAPI encrypted presentations.
pub fn parse_ppt_bytes_with_password(
    bytes: &[u8],
    password: Option<&str>,
) -> Result<PresentationDoc, LegacyError> {
    parse_ppt_bytes_with_limits_and_password(bytes, &SecurityLimits::default(), password)
}

/// Parse a binary `.ppt` file enforcing explicit `SecurityLimits`.
pub fn parse_ppt_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<PresentationDoc, LegacyError> {
    parse_ppt_bytes_with_limits_and_password(bytes, limits, None)
}

/// Parse a binary `.ppt` file enforcing explicit `SecurityLimits` and optional RC4 decryption password.
pub fn parse_ppt_bytes_with_limits_and_password(
    bytes: &[u8],
    limits: &SecurityLimits,
    password: Option<&str>,
) -> Result<PresentationDoc, LegacyError> {
    let archive = CfbfArchive::parse_with_limits(bytes, limits)?;
    let raw_stream = archive.read_stream_ignore_case("PowerPoint Document")?;
    let current_user = archive.read_stream_ignore_case("Current User").ok();
    let stream = match crate::legacy_crypto::decrypt_ppt_stream(
        &raw_stream,
        current_user.as_deref(),
        password,
    )? {
        Some(decrypted) => decrypted,
        None => raw_stream,
    };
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
        font_names: Vec::new(),
        master_scheme: Vec::new(),
        master_background: None,
        ole_objects: Vec::new(),
        limits,
    };

    // Pass 1: collect FontEntityAtom, MainMaster ColorScheme & background before slides
    collect_global_metadata(&stream, &mut ctx, 0);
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
                background: parsed_slide
                    .background
                    .or_else(|| ctx.master_background.clone()),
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
                background: ctx.master_background.clone(),
                elements,
                ..Slide::default()
            });
        }
    }

    // Attach recovered embedded OLE MathType equations / legacy OLE charts onto slides
    if !ctx.ole_objects.is_empty() {
        if slides.is_empty() {
            slides.push(Slide {
                index: 0,
                slide_id: 256,
                path: "ppt/slides/slide1.xml".to_string(),
                background: ctx.master_background.clone(),
                ..Slide::default()
            });
        }
        let last_idx = slides.len() - 1;
        let target_slide = &mut slides[last_idx];
        let mut ole_y = (slide_h as f64 * 0.68) as i64;
        for (oi, obj) in ctx.ole_objects.iter().enumerate() {
            let label = match obj {
                crate::ole_objects::EmbeddedOleObject::Equation { expression } => {
                    format!("Equation: {expression}")
                }
                crate::ole_objects::EmbeddedOleObject::Chart { title, rows } => {
                    let hdr = title.as_deref().unwrap_or("Embedded Chart");
                    let preview: String = rows
                        .iter()
                        .take(3)
                        .map(|r| r.join(" | "))
                        .collect::<Vec<_>>()
                        .join(" ; ");
                    if preview.is_empty() {
                        format!("[OLE Chart] {hdr}")
                    } else {
                        format!("[OLE Chart] {hdr}: {preview}")
                    }
                }
                crate::ole_objects::EmbeddedOleObject::PreviewImage { .. } => continue,
            };
            target_slide
                .elements
                .push(SlideElement::Shape(Box::new(ShapeNode {
                    id: (9000 + oi as u32).to_string(),
                    name: format!("Embedded OLE Object {}", oi + 1),
                    hidden: false,
                    placeholder: None,
                    xfrm: Transform2D {
                        off_x: slide_w / 12,
                        off_y: ole_y.min(slide_h - 650_000).max(100_000),
                        ext_cx: (slide_w * 5) / 6,
                        ext_cy: 520_000,
                        ..Transform2D::default()
                    },
                    geometry: Some(GeometrySpec::Preset {
                        name: "roundRect".to_string(),
                        guides: Vec::new(),
                    }),
                    fill: Some(PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(
                        0xF8, 0xFA, 0xFC,
                    )))),
                    line: Some(PptxLine {
                        width_emu: Some(12_700),
                        fill: Some(PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(
                            0xCB, 0xD5, 0xE1,
                        )))),
                        ..PptxLine::default()
                    }),
                    text_body: Some(TextBody {
                        body_pr: BodyProps::default(),
                        lst_style: TextStyleLevels::default(),
                        paragraphs: vec![TextParagraph {
                            ppr: ParaProps {
                                algn: Some(TextAlign::Left),
                                ..ParaProps::default()
                            },
                            runs: vec![TextRun {
                                text: label,
                                rpr: RunProps {
                                    size_hundredths_pt: Some(1400),
                                    italic: Some(matches!(
                                        obj,
                                        crate::ole_objects::EmbeddedOleObject::Equation { .. }
                                    )),
                                    latin_font: Some("Cambria Math".to_string()),
                                    fill: Some(PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(
                                        0x0F, 0x17, 0x2A,
                                    )))),
                                    ..RunProps::default()
                                },
                                ..TextRun::default()
                            }],
                            end_rpr: RunProps::default(),
                        }],
                    }),
                    style: None,
                    effects: Default::default(),
                })));
            ole_y += 580_000;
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
    font_names: Vec<String>,
    master_scheme: Vec<Rgba>,
    master_background: Option<SlideBackground>,
    ole_objects: Vec<crate::ole_objects::EmbeddedOleObject>,
    limits: &'a SecurityLimits,
}

struct ParsedSlideContainer {
    background: Option<SlideBackground>,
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

fn collect_global_metadata(data: &[u8], ctx: &mut PptParseContext<'_>, depth: usize) {
    if depth > MAX_CONTAINER_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            RT_FONT_ENTITY_ATOM => {
                // First 64 bytes are null-terminated UTF-16LE font face name
                let name_bytes = &payload[..payload.len().min(64)];
                let mut units = Vec::new();
                for pair in name_bytes.as_chunks::<2>().0 {
                    let u = u16::from_le_bytes(*pair);
                    if u == 0 {
                        break;
                    }
                    units.push(u);
                }
                ctx.font_names
                    .push(String::from_utf16_lossy(&units).trim().to_string());
            }
            RT_MAIN_MASTER_CONTAINER => {
                if let Some(scheme) = find_color_scheme(payload, 0) {
                    ctx.master_scheme = scheme;
                }
                if ctx.master_background.is_none()
                    && let Some(bg) = find_background_fill(payload, &ctx.master_scheme, 0)
                {
                    ctx.master_background = Some(bg);
                }
            }
            _ => {
                if hdr.rec_ver == 0x0F && hdr.rec_len > 0 {
                    collect_global_metadata(payload, ctx, depth + 1);
                }
            }
        }
    }
}

fn find_color_scheme(data: &[u8], depth: usize) -> Option<Vec<Rgba>> {
    if depth > MAX_CONTAINER_DEPTH {
        return None;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        if hdr.rec_type == RT_COLOR_SCHEME_ATOM && payload.len() >= 32 {
            let mut colors = Vec::with_capacity(8);
            for i in 0..8 {
                colors.push(Rgba::rgb(
                    payload[i * 4],
                    payload[i * 4 + 1],
                    payload[i * 4 + 2],
                ));
            }
            return Some(colors);
        } else if hdr.rec_ver == 0x0F
            && hdr.rec_len > 0
            && let Some(c) = find_color_scheme(payload, depth + 1)
        {
            return Some(c);
        }
    }
    None
}

fn find_background_fill(data: &[u8], scheme: &[Rgba], depth: usize) -> Option<SlideBackground> {
    if depth > MAX_CONTAINER_DEPTH {
        return None;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        if hdr.rec_type == ESCHER_SP_CONTAINER {
            let mut is_bg = false;
            let mut visual = EscherVisualProps::default();
            let mut sp_pos = 0usize;
            while let Some((sh, spay, snext)) = read_record_header(payload, sp_pos) {
                sp_pos = snext;
                if sh.rec_type == ESCHER_SP && spay.len() >= 8 {
                    let flags = u32::from_le_bytes([spay[4], spay[5], spay[6], spay[7]]);
                    if (flags & 0x0400) != 0 {
                        is_bg = true;
                    }
                } else if sh.rec_type == ESCHER_OPT {
                    parse_escher_fopt(spay, usize::from(sh.rec_instance), &mut visual, scheme);
                }
            }
            if is_bg
                && visual.has_fill != Some(false)
                && let Some(c) = visual.fill_color
            {
                return Some(SlideBackground {
                    fill: Some(PptxFill::Solid(ColorSpec::srgb(c))),
                    bg_ref_color: None,
                });
            }
        } else if hdr.rec_ver == 0x0F
            && hdr.rec_len > 0
            && let Some(bg) = find_background_fill(payload, scheme, depth + 1)
        {
            return Some(bg);
        }
    }
    None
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
            RT_EX_OLE_OBJ_STG => {
                let mut objs = crate::ole_objects::extract_ole_objects_from_ppt_stg(
                    hdr.rec_instance,
                    payload,
                    ctx.limits,
                );
                ctx.ole_objects.append(&mut objs);
            }
            RT_SLIDE_CONTAINER => {
                let slide_scheme =
                    find_color_scheme(payload, 0).unwrap_or_else(|| ctx.master_scheme.clone());
                let slide_bg = find_background_fill(payload, &slide_scheme, 0);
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
                    &slide_scheme,
                    &ctx.font_names,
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
                ctx.slide_containers.push(ParsedSlideContainer {
                    background: slide_bg,
                    elements,
                });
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
    msospt: u16,
    is_background: bool,
    flip_h: bool,
    flip_v: bool,
    rot_deg: Option<f64>,
}

#[derive(Debug, Clone, Default)]
struct PptParaStyle {
    count: usize,
    indent_level: usize,
    align: Option<TextAlign>,
    has_bullet: Option<bool>,
    bullet_char: Option<char>,
    line_spacing: Option<SpacingValue>,
    space_before: Option<SpacingValue>,
    space_after: Option<SpacingValue>,
    left_margin_emu: Option<i64>,
    indent_emu: Option<i64>,
}

#[derive(Debug, Clone, Default)]
struct PptCharStyle {
    count: usize,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    size_pt: Option<u16>,
    color: Option<Rgba>,
    latin_font: Option<String>,
    ea_font: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct ParsedTextStyles {
    para_runs: Vec<PptParaStyle>,
    char_runs: Vec<PptCharStyle>,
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
    scheme: &[Rgba],
    font_names: &[String],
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
                    scheme,
                    font_names,
                    depth + 1,
                );
            }
            ESCHER_SP_CONTAINER => {
                if let Some(el) = parse_sp_container(
                    payload,
                    shape_id,
                    group_tf,
                    pib_to_media,
                    scheme,
                    font_names,
                ) {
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
                        scheme,
                        font_names,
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
    scheme: &[Rgba],
    font_names: &[String],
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
                    if has_escher_spgr(payload) {
                        if let Some(gtf) = parse_group_header_sp(payload, parent_tf) {
                            cur_group_tf = Some(gtf);
                        }
                        continue;
                    }
                }
                if let Some(el) = parse_sp_container(
                    payload,
                    shape_id,
                    cur_group_tf,
                    pib_to_media,
                    scheme,
                    font_names,
                ) {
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
                    scheme,
                    font_names,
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
                        scheme,
                        font_names,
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

fn msospt_to_prst_geom(msospt: u16) -> &'static str {
    match msospt {
        2 => "roundRect",
        3 => "ellipse",
        4 => "diamond",
        5 => "triangle",
        6 => "rtTriangle",
        7 => "parallelogram",
        8 => "trapezoid",
        9 => "hexagon",
        10 => "octagon",
        11 => "plus",
        12 => "star5",
        13 => "rightArrow",
        15 => "homePlate",
        16 => "cube",
        20 => "line",
        22 => "can",
        32 => "straightConnector1",
        33 => "bentConnector2",
        34 => "bentConnector3",
        55 => "chevron",
        56 => "pentagon",
        66 => "leftArrow",
        67 => "downArrow",
        68 => "upArrow",
        69 => "leftRightArrow",
        70 => "upDownArrow",
        74 => "heart",
        87 => "bevel",
        106 => "cloud",
        187 => "star4",
        _ => "rect",
    }
}

fn parse_sp_container(
    data: &[u8],
    shape_id: &mut u32,
    group_tf: Option<GroupCoordTransform>,
    pib_to_media: &HashMap<u32, String>,
    scheme: &[Rgba],
    font_names: &[String],
) -> Option<SlideElement> {
    let mut client_anchor: Option<Transform2D> = None;
    let mut child_anchor: Option<(i32, i32, i32, i32)> = None;
    let mut texts: Vec<TextBlock> = Vec::new();
    let mut parsed_styles = ParsedTextStyles::default();
    let mut visual = EscherVisualProps::default();
    let mut current_text_type = 4u32; // Other

    walk_sp_children(
        data,
        &mut client_anchor,
        &mut child_anchor,
        &mut texts,
        &mut parsed_styles,
        &mut visual,
        &mut current_text_type,
        scheme,
        font_names,
        0,
    );

    if visual.is_background {
        return None;
    }

    let pic_media_key = visual.pib.and_then(|pib| pib_to_media.get(&pib)).cloned();
    let has_visible_fill = visual.has_fill == Some(true) && visual.fill_color.is_some();
    let has_visible_line = visual.has_line == Some(true) && visual.line_color.is_some();
    if texts.is_empty() && pic_media_key.is_none() && !has_visible_fill && !has_visible_line {
        return None;
    }

    let first_type = texts.first().map_or(4, |b| b.text_type);
    let is_title = matches!(first_type, 0 | 6);
    let mut xfrm = if let Some(ca) = client_anchor {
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
    xfrm.flip_h = visual.flip_h;
    xfrm.flip_v = visual.flip_v;
    if let Some(rot) = visual.rot_deg {
        xfrm.rot_60k = (rot * 60_000.0).round() as i64;
    }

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

    let mut node = build_shape_node_styled(
        id,
        first_type,
        &combined,
        xfrm,
        &parsed_styles,
        msospt_to_prst_geom(visual.msospt),
    );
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
    parsed_styles: &mut ParsedTextStyles,
    visual: &mut EscherVisualProps,
    current_text_type: &mut u32,
    scheme: &[Rgba],
    font_names: &[String],
    depth: usize,
) {
    if depth > MAX_CONTAINER_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while let Some((hdr, payload, next_pos)) = read_record_header(data, pos) {
        pos = next_pos;
        match hdr.rec_type {
            ESCHER_SP if payload.len() >= 8 => {
                visual.msospt = hdr.rec_instance;
                let flags = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                visual.is_background = (flags & 0x0400) != 0;
                visual.flip_h = (flags & 0x0040) != 0;
                visual.flip_v = (flags & 0x0080) != 0;
            }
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
                parse_escher_fopt(payload, usize::from(hdr.rec_instance), visual, scheme);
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
                    let parsed = parse_style_text_prop_atom(payload, char_len, scheme, font_names);
                    if !parsed.para_runs.is_empty() || !parsed.char_runs.is_empty() {
                        *parsed_styles = parsed;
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
                        parsed_styles,
                        visual,
                        current_text_type,
                        scheme,
                        font_names,
                        depth + 1,
                    );
                }
            }
        }
    }
}

fn decode_escher_color(val: u32, scheme: &[Rgba]) -> Option<Rgba> {
    let flag = (val >> 24) & 0xFF;
    // 0x00 or 0x02 or 0xFE = direct 0x00BBGGRR RGB color
    if matches!(flag, 0x00 | 0x02 | 0xFE) {
        let r = (val & 0xFF) as u8;
        let g = ((val >> 8) & 0xFF) as u8;
        let b = ((val >> 16) & 0xFF) as u8;
        Some(Rgba::rgb(r, g, b))
    } else if flag == 0x08 {
        let idx = (val & 0xFF) as usize;
        if let Some(&c) = scheme.get(idx) {
            return Some(c);
        }
        // Standard Office scheme fallback when ColorSchemeAtom is absent
        match idx {
            0 => Some(Rgba::rgb(255, 255, 255)),
            1 => Some(Rgba::rgb(0, 0, 0)),
            2 => Some(Rgba::rgb(128, 128, 128)),
            3 => Some(Rgba::rgb(0, 0, 0)),
            4 => Some(Rgba::rgb(79, 129, 189)),
            5 => Some(Rgba::rgb(192, 80, 77)),
            6 => Some(Rgba::rgb(155, 187, 89)),
            7 => Some(Rgba::rgb(128, 100, 162)),
            _ => None,
        }
    } else {
        None
    }
}

fn parse_escher_fopt(
    payload: &[u8],
    prop_count: usize,
    visual: &mut EscherVisualProps,
    scheme: &[Rgba],
) {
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
            0x0004 => {
                // rotation: fixed-point 16.16 signed degrees
                visual.rot_deg = Some(f64::from(val as i32) / 65536.0);
            }
            0x0104 => {
                if val > 0 {
                    visual.pib = Some(val);
                }
            }
            0x0181 => {
                visual.fill_color = decode_escher_color(val, scheme);
            }
            0x01BF => {
                if (val & 0x0010_0000) != 0 {
                    visual.has_fill = Some((val & 0x0000_0010) != 0);
                }
            }
            0x01C0 => {
                visual.line_color = decode_escher_color(val, scheme);
            }
            0x01CB => {
                visual.line_width_emu = Some(i64::from(val));
            }
            0x01FF if (val & 0x0008_0000) != 0 => {
                visual.has_line = Some((val & 0x0000_0008) != 0);
            }
            _ => {}
        }
    }
}

fn decode_ppt_spacing(raw: i16) -> SpacingValue {
    if raw >= 0 {
        SpacingValue::Pct(f64::from(raw) / 100.0)
    } else {
        SpacingValue::Pts(f64::from(-raw) / 8.0)
    }
}

fn parse_style_text_prop_atom(
    payload: &[u8],
    text_char_len: usize,
    scheme: &[Rgba],
    font_names: &[String],
) -> ParsedTextStyles {
    let target_len = text_char_len + 1;
    let mut pos = 0usize;
    let mut pf_covered = 0usize;
    let mut para_runs = Vec::new();

    // 1. Parse TextPFRuns covering `text_char_len + 1` characters
    while pf_covered < target_len && pos + 10 <= payload.len() {
        let count = u32::from_le_bytes([
            payload[pos],
            payload[pos + 1],
            payload[pos + 2],
            payload[pos + 3],
        ]) as usize;
        let indent_level = usize::from(u16::from_le_bytes([payload[pos + 4], payload[pos + 5]]));
        let mask = u32::from_le_bytes([
            payload[pos + 6],
            payload[pos + 7],
            payload[pos + 8],
            payload[pos + 9],
        ]);
        pos += 10;
        if count == 0 {
            break;
        }
        let mut ps = PptParaStyle {
            count,
            indent_level,
            ..PptParaStyle::default()
        };
        if (mask & 0x000F) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let bflags = u16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            if (mask & 0x0001) != 0 {
                ps.has_bullet = Some((bflags & 0x0001) != 0);
            }
        }
        if (mask & 0x0080) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let ch_u16 = u16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            ps.bullet_char = char::from_u32(u32::from(ch_u16));
        }
        if (mask & 0x0010) != 0 {
            pos += 2; // bulletFontRef
        }
        if (mask & 0x0040) != 0 {
            pos += 2; // bulletSize
        }
        if (mask & 0x0020) != 0 {
            pos += 4; // bulletColor
        }
        if (mask & 0x0800) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let algn = u16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            ps.align = match algn {
                0 => Some(TextAlign::Left),
                1 => Some(TextAlign::Center),
                2 => Some(TextAlign::Right),
                3 => Some(TextAlign::Justify),
                4 => Some(TextAlign::Dist),
                _ => None,
            };
        }
        if (mask & 0x1000) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let v = i16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            ps.line_spacing = Some(decode_ppt_spacing(v));
        }
        if (mask & 0x2000) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let v = i16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            ps.space_before = Some(decode_ppt_spacing(v));
        }
        if (mask & 0x4000) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let v = i16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            ps.space_after = Some(decode_ppt_spacing(v));
        }
        if (mask & 0x0100) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let v = i16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            ps.left_margin_emu = Some(master_units_to_emu(i32::from(v)));
        }
        if (mask & 0x0400) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let v = i16::from_le_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            ps.indent_emu = Some(master_units_to_emu(i32::from(v)));
        }
        if (mask & 0x8000) != 0 {
            pos += 2; // defaultTabSize
        }
        if (mask & 0x0010_0000) != 0 {
            if pos + 2 > payload.len() {
                return ParsedTextStyles {
                    para_runs,
                    char_runs: Vec::new(),
                };
            }
            let tab_cnt = usize::from(u16::from_le_bytes([payload[pos], payload[pos + 1]]));
            pos += 2 + tab_cnt * 4;
        }
        if (mask & 0x0001_0000) != 0 {
            pos += 2; // fontAlign
        }
        if (mask & 0x000E_0000) != 0 {
            pos += 2; // wrapFlags
        }
        if (mask & 0x0020_0000) != 0 {
            pos += 2; // textDirection
        }
        if pos > payload.len() {
            return ParsedTextStyles {
                para_runs,
                char_runs: Vec::new(),
            };
        }
        pf_covered = pf_covered.saturating_add(count);
        para_runs.push(ps);
    }

    // 2. Parse TextCFRuns covering `text_char_len + 1` characters
    let mut char_runs = Vec::new();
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

        let mut st = PptCharStyle {
            count,
            ..PptCharStyle::default()
        };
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
            if pos + 2 > payload.len() {
                break;
            }
            let idx = usize::from(u16::from_le_bytes([payload[pos], payload[pos + 1]]));
            pos += 2;
            if let Some(name) = font_names.get(idx)
                && !name.is_empty()
            {
                st.latin_font = Some(name.clone());
            }
        }
        if (mask & 0x0020_0000) != 0 {
            if pos + 2 > payload.len() {
                break;
            }
            let idx = usize::from(u16::from_le_bytes([payload[pos], payload[pos + 1]]));
            pos += 2;
            if let Some(name) = font_names.get(idx)
                && !name.is_empty()
            {
                st.ea_font = Some(name.clone());
            }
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
            st.color = decode_escher_color(cval, scheme);
        }
        if (mask & 0x0008_0000) != 0 {
            pos += 2; // position
        }
        if pos > payload.len() {
            break;
        }
        cf_covered = cf_covered.saturating_add(count);
        char_runs.push(st);
    }

    ParsedTextStyles {
        para_runs,
        char_runs,
    }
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
    build_shape_node_styled(
        id,
        text_type,
        text,
        xfrm,
        &ParsedTextStyles::default(),
        "rect",
    )
}

fn lookup_para_style(para_runs: &[PptParaStyle], char_offset: usize) -> Option<&PptParaStyle> {
    let mut acc = 0usize;
    for pr in para_runs {
        acc = acc.saturating_add(pr.count);
        if char_offset < acc {
            return Some(pr);
        }
    }
    para_runs.last()
}

fn build_char_runs_for_range(
    line_chars: &[char],
    line_start_offset: usize,
    char_runs: &[PptCharStyle],
    default_font_size: i32,
    is_title: bool,
) -> Vec<TextRun> {
    if char_runs.is_empty() || line_chars.is_empty() {
        let first = char_runs.first();
        let font_size = first
            .and_then(|s| s.size_pt)
            .filter(|&sz| sz > 0)
            .map_or(default_font_size, |sz| i32::from(sz) * 100);
        let clean: String = line_chars
            .iter()
            .map(|&c| if c == '\x0B' { '\n' } else { c })
            .collect();
        return vec![TextRun {
            text: clean,
            rpr: RunProps {
                size_hundredths_pt: Some(font_size),
                bold: first
                    .and_then(|s| s.bold)
                    .or(if is_title { Some(true) } else { None }),
                italic: first.and_then(|s| s.italic),
                underline: first.and_then(|s| s.underline),
                color: first.and_then(|s| s.color).map(ColorSpec::srgb),
                latin_font: first.and_then(|s| s.latin_font.clone()),
                ea_font: first.and_then(|s| s.ea_font.clone()),
                ..RunProps::default()
            },
            is_break: false,
            is_tab: false,
            field_type: None,
            math: None,
        }];
    }

    let line_end = line_start_offset + line_chars.len();
    let mut runs = Vec::new();
    let mut run_start = 0usize;
    let mut covered_to = line_start_offset;

    for cf in char_runs {
        let run_end = run_start.saturating_add(cf.count);
        let seg_start = run_start.max(line_start_offset);
        let seg_end = run_end.min(line_end);
        if seg_start < seg_end {
            let text_slice: String = line_chars
                [seg_start - line_start_offset..seg_end - line_start_offset]
                .iter()
                .map(|&c| if c == '\x0B' { '\n' } else { c })
                .collect();
            let font_size = cf
                .size_pt
                .filter(|&sz| sz > 0)
                .map_or(default_font_size, |sz| i32::from(sz) * 100);
            runs.push(TextRun {
                text: text_slice,
                rpr: RunProps {
                    size_hundredths_pt: Some(font_size),
                    bold: cf.bold.or(if is_title { Some(true) } else { None }),
                    italic: cf.italic,
                    underline: cf.underline,
                    color: cf.color.map(ColorSpec::srgb),
                    latin_font: cf.latin_font.clone(),
                    ea_font: cf.ea_font.clone(),
                    ..RunProps::default()
                },
                is_break: false,
                is_tab: false,
                field_type: None,
                math: None,
            });
            covered_to = seg_end;
        }
        run_start = run_end;
        if run_start >= line_end {
            break;
        }
    }

    if covered_to < line_end {
        let rest: String = line_chars[covered_to - line_start_offset..]
            .iter()
            .map(|&c| if c == '\x0B' { '\n' } else { c })
            .collect();
        runs.push(TextRun {
            text: rest,
            rpr: RunProps {
                size_hundredths_pt: Some(default_font_size),
                bold: if is_title { Some(true) } else { None },
                ..RunProps::default()
            },
            is_break: false,
            is_tab: false,
            field_type: None,
            math: None,
        });
    }
    runs
}

fn build_shape_node_styled(
    id: u32,
    text_type: u32,
    text: &str,
    xfrm: Transform2D,
    styles: &ParsedTextStyles,
    prst_geom: &str,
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

    let mut paragraphs = Vec::new();
    let mut char_cursor = 0usize;
    for line in text.split(['\r', '\n']) {
        let line_chars: Vec<char> = line.chars().collect();
        let mut ppr = ParaProps::default();
        if let Some(ps) = lookup_para_style(&styles.para_runs, char_cursor) {
            ppr.lvl = Some(ps.indent_level);
            ppr.algn = ps.align;
            ppr.ln_spc = ps.line_spacing;
            ppr.spc_bef = ps.space_before;
            ppr.spc_aft = ps.space_after;
            ppr.mar_l_emu = ps.left_margin_emu;
            ppr.indent_emu = ps.indent_emu;
            if ps.has_bullet == Some(true) {
                let ch = ps.bullet_char.unwrap_or('•');
                ppr.bullet = Some(BulletSpec::Char(ch.to_string()));
            } else if ps.has_bullet == Some(false) {
                ppr.bullet = Some(BulletSpec::None);
            }
        }
        let runs = build_char_runs_for_range(
            &line_chars,
            char_cursor,
            &styles.char_runs,
            default_font_size,
            is_title,
        );
        paragraphs.push(TextParagraph {
            ppr,
            runs,
            end_rpr: RunProps::default(),
        });
        char_cursor = char_cursor
            .saturating_add(line_chars.len())
            .saturating_add(1);
    }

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
        geometry: Some(GeometrySpec::Preset {
            name: prst_geom.to_string(),
            guides: Vec::new(),
        }),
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

    #[test]
    fn parses_master_bg_color_scheme_msospt_and_para_multi_runs() {
        // 1. FontEntityAtom: "Calibri"
        let mut font_pay = vec![0u8; 68];
        for (i, u) in "Calibri\0".encode_utf16().enumerate() {
            font_pay[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        let font_rec = make_record(0, 0, RT_FONT_ENTITY_ATOM, &font_pay);

        // 2. MainMasterContainer with ColorSchemeAtom (slot 0=#0F172A, slot 4=#2563EB) + bg shape
        let mut scheme_pay = vec![0u8; 32];
        scheme_pay[0..4].copy_from_slice(&[0x0F, 0x17, 0x2A, 0x00]); // bg
        scheme_pay[16..20].copy_from_slice(&[0x25, 0x63, 0xEB, 0x00]); // accent slot 4
        let scheme_rec = make_record(0, 1, RT_COLOR_SCHEME_ATOM, &scheme_pay);

        let mut bg_sp_pay = vec![0u8; 8];
        bg_sp_pay[4..8].copy_from_slice(&0x0400u32.to_le_bytes()); // fBackground
        let bg_sp = make_record(2, 1, ESCHER_SP, &bg_sp_pay);
        let mut bg_opt_pay = Vec::new();
        bg_opt_pay.extend_from_slice(&0x0181u16.to_le_bytes());
        bg_opt_pay.extend_from_slice(&0x0800_0000u32.to_le_bytes()); // scheme[0] = #0F172A
        let bg_opt = make_record(3, 1, ESCHER_OPT, &bg_opt_pay);
        let bg_sp_cont = make_record(0x0F, 0, ESCHER_SP_CONTAINER, &[bg_sp, bg_opt].concat());
        let master = make_record(
            0x0F,
            0,
            RT_MAIN_MASTER_CONTAINER,
            &[scheme_rec, bg_sp_cont].concat(),
        );

        // 3. SlideContainer with msospt=13 ("rightArrow"), scheme[4] fill, centered bullet & 2 CF runs
        let sp_atom = make_record(2, 13, ESCHER_SP, &[1, 0, 0, 0, 0, 0, 0, 0]);
        let mut opt_pay = Vec::new();
        opt_pay.extend_from_slice(&0x0181u16.to_le_bytes());
        opt_pay.extend_from_slice(&0x0800_0004u32.to_le_bytes()); // scheme[4] = #2563EB
        opt_pay.extend_from_slice(&0x01BFu16.to_le_bytes());
        opt_pay.extend_from_slice(&0x0010_0010u32.to_le_bytes()); // fUsefFilled + fFilled
        let opt_rec = make_record(3, 2, ESCHER_OPT, &opt_pay);

        let text = b"Hello World";
        // StyleTextPropAtom:
        // PF run (count=12): mask = 0x0001 (hasBullet) | 0x0080 (bulletChar) | 0x0800 (align) = 0x0881
        let mut stp = Vec::new();
        stp.extend_from_slice(&12u32.to_le_bytes());
        stp.extend_from_slice(&1u16.to_le_bytes()); // indent level 1
        stp.extend_from_slice(&0x0000_0881u32.to_le_bytes());
        stp.extend_from_slice(&0x0001u16.to_le_bytes()); // hasBullet=1
        stp.extend_from_slice(&0x25AAu16.to_le_bytes()); // '▪'
        stp.extend_from_slice(&1u16.to_le_bytes()); // Center
        // CF run 0 (count=6, "Hello "): mask = 0x0001 (bold) | 0x0001_0000 (typeface) | 0x0004_0000 (color)
        stp.extend_from_slice(&6u32.to_le_bytes());
        stp.extend_from_slice(&0x0005_0001u32.to_le_bytes());
        stp.extend_from_slice(&0x0001u16.to_le_bytes()); // bold=true
        stp.extend_from_slice(&0u16.to_le_bytes()); // font 0 = Calibri
        stp.extend_from_slice(&0x0800_0004u32.to_le_bytes()); // scheme[4] = #2563EB
        // CF run 1 (count=6, "World" + sentinel): mask = 0x0002 (italic)
        stp.extend_from_slice(&6u32.to_le_bytes());
        stp.extend_from_slice(&0x0000_0002u32.to_le_bytes());
        stp.extend_from_slice(&0x0002u16.to_le_bytes()); // italic=true

        let tb_inner = [
            make_record(0, 0, RT_TEXT_HEADER_ATOM, &1u32.to_le_bytes()),
            make_record(0, 0, RT_TEXT_BYTES_ATOM, text),
            make_record(0, 0, RT_STYLE_TEXT_PROP_ATOM, &stp),
        ]
        .concat();
        let tb = make_record(0x0F, 0, 0xF00D, &tb_inner);
        let sp = make_record(
            0x0F,
            0,
            ESCHER_SP_CONTAINER,
            &[sp_atom, opt_rec, tb].concat(),
        );
        let slide = make_record(0x0F, 0, RT_SLIDE_CONTAINER, &sp);

        let stream = [font_rec, master, slide].concat();
        let cfbf = build_cfbf_v3(&[("PowerPoint Document", &stream)]);
        let pres = parse_ppt_bytes(&cfbf).expect("parse master+scheme+para ppt");

        let s0 = &pres.slides[0];
        // Master background inherited as solid #0F172A
        assert!(matches!(
            s0.background.as_ref().and_then(|b| b.fill.as_ref()),
            Some(PptxFill::Solid(c)) if c.source == oxpage_pptx::ColorSource::Srgb(Rgba::rgb(0x0F, 0x17, 0x2A))
        ));

        match &s0.elements[0] {
            SlideElement::Shape(sh) => {
                assert!(matches!(
                    &sh.geometry,
                    Some(GeometrySpec::Preset { name, .. }) if name == "rightArrow"
                ));
                assert!(matches!(
                    &sh.fill,
                    Some(PptxFill::Solid(c)) if c.source == oxpage_pptx::ColorSource::Srgb(Rgba::rgb(0x25, 0x63, 0xEB))
                ));
                let p0 = &sh.text_body.as_ref().unwrap().paragraphs[0];
                assert_eq!(p0.ppr.algn, Some(TextAlign::Center));
                assert_eq!(p0.ppr.lvl, Some(1));
                assert_eq!(p0.ppr.bullet, Some(BulletSpec::Char("▪".to_string())));
                assert_eq!(p0.runs.len(), 2);
                assert_eq!(p0.runs[0].text, "Hello ");
                assert_eq!(p0.runs[0].rpr.bold, Some(true));
                assert_eq!(p0.runs[0].rpr.latin_font.as_deref(), Some("Calibri"));
                assert_eq!(p0.runs[1].text, "World");
                assert_eq!(p0.runs[1].rpr.italic, Some(true));
            }
            other => panic!("expected Shape, got {other:?}"),
        }
    }

    #[test]
    fn decrypts_rc4_encrypted_ppt_and_recovers_ole_equation_and_chart() {
        let (rc4_hdr, cipher) =
            crate::legacy_crypto::tests::make_standard_rc4_header("pptpass", [0x5A; 16]);

        // Plain slide payload
        let tb_inner = [
            make_record(0, 0, RT_TEXT_HEADER_ATOM, &0u32.to_le_bytes()),
            make_record(0, 0, RT_TEXT_BYTES_ATOM, b"Confidential Deck"),
        ]
        .concat();
        let tb = make_record(0x0F, 0, 0xF00D, &tb_inner);
        let sp = make_record(0x0F, 0, ESCHER_SP_CONTAINER, &tb);
        let mut slide_payload = sp;

        // Encrypt slide payload with RC4 block 0
        let mut rc4 = cipher.cipher_for_block(0);
        rc4.apply_keystream(&mut slide_payload);
        let slide_rec = make_record(0x0F, 0, RT_SLIDE_CONTAINER, &slide_payload);

        // Embedded OLE MathType equation storage (encrypted payload too)
        let eq_cfbf = build_cfbf_v3(&[(
            "Equation Native",
            &crate::ole_objects::tests::build_sample_mtef_equation(),
        )]);
        let mut eq_pay = eq_cfbf;
        let mut rc4_eq = cipher.cipher_for_block(0);
        rc4_eq.apply_keystream(&mut eq_pay);
        let ole_rec = make_record(0, 0, RT_EX_OLE_OBJ_STG, &eq_pay);

        // CryptSession10Container (0x2F14)
        let crypt_rec = make_record(0x0F, 0, 0x2F14, &rc4_hdr);

        // Current User stream with encrypted headerToken = 0xF3D1C4DF
        let mut cu_pay = vec![0u8; 20];
        cu_pay[0..4].copy_from_slice(&20u32.to_le_bytes());
        cu_pay[4..8].copy_from_slice(&0xF3D1_C4DFu32.to_le_bytes());
        let cu_rec = make_record(0, 0, 0x0FF6, &cu_pay);

        let stream = [slide_rec, ole_rec, crypt_rec].concat();
        let cfbf = build_cfbf_v3(&[("PowerPoint Document", &stream), ("Current User", &cu_rec)]);

        assert!(matches!(
            parse_ppt_bytes(&cfbf),
            Err(LegacyError::PasswordRequired)
        ));
        assert!(matches!(
            parse_ppt_bytes_with_password(&cfbf, Some("wrong")),
            Err(LegacyError::InvalidPassword)
        ));
        let pres = parse_ppt_bytes_with_password(&cfbf, Some("pptpass")).expect("decrypt .ppt");
        assert_eq!(pres.slides.len(), 1);
        let texts: Vec<String> = pres.slides[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                SlideElement::Shape(s) => s.text_body.as_ref().map(|tb| {
                    tb.paragraphs
                        .iter()
                        .flat_map(|p| p.runs.iter().map(|r| r.text.as_str()))
                        .collect::<String>()
                }),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t.contains("Confidential Deck")));
        assert!(texts.iter().any(|t| t.contains("E=mc^2")));
    }
}
