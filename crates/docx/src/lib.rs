//! OOXML (.docx) archive parser with full style inheritance, theme, fontTable, sections,
//! fields, bookmarks, core properties, tables (nested, diagonal borders, shading), DrawingML/VML,
//! endnotes, tracked revisions, comments, and OMML.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

mod smartart;
mod vml;

use oxpage_model::*;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use thiserror::Error;
use vml::{ParsedDrawing, parse_drawing_element, parse_vml_pict};
use zip::ZipArchive;

#[derive(Debug, Error)]
pub enum DocxError {
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("xml error: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("missing required part: {0}")]
    MissingPart(&'static str),
    #[error("security limit exceeded: {0}")]
    Limit(#[from] LimitError),
}

pub fn parse_docx_bytes(bytes: &[u8]) -> Result<Document, DocxError> {
    parse_docx_bytes_with_limits(bytes, &SecurityLimits::default())
}

pub fn parse_docx_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Document, DocxError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    let mut total_uncompressed = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        total_uncompressed = validate_zip_entry_budget(
            entry.name(),
            entry.compressed_size(),
            entry.size(),
            i + 1,
            total_uncompressed,
            limits,
        )?;
    }
    let mut doc = Document::default();

    // Parse relationships first
    let rels = read_optional_string(&mut zip, "word/_rels/document.xml.rels", limits)?
        .map(|s| parse_rels(&s))
        .unwrap_or_default();

    let has_styles_xml = if let Some(s) = read_optional_string(&mut zip, "word/styles.xml", limits)?
    {
        doc.styles = parse_styles(&s);
        true
    } else {
        // ECMA-376 / Office default Normal template when word/styles.xml is omitted.
        doc.styles.doc_default_rpr.ascii_font = Some("Calibri".to_string());
        doc.styles.doc_default_rpr.hansi_font = Some("Calibri".to_string());
        doc.styles.doc_default_rpr.east_asia_font = Some("SimSun".to_string());
        doc.styles.doc_default_ppr.jc = Some(Alignment::Both);
        false
    };
    let mut char_spacing_ctrl: Option<String> = None;
    if let Some(s) = read_optional_string(&mut zip, "word/settings.xml", limits)? {
        doc.settings = parse_settings(&s);
        char_spacing_ctrl = parse_character_spacing_control(&s);
    }
    if let Some(s) = read_optional_string(&mut zip, "word/theme/theme1.xml", limits)? {
        doc.theme = parse_theme(&s);
    }
    if let Some(s) = read_optional_string(&mut zip, "word/fontTable.xml", limits)? {
        doc.font_table = parse_font_table(&s);
    }
    if let Some(ctrl) = char_spacing_ctrl {
        doc.font_table
            .insert(CHAR_SPACING_CONTROL_KEY.to_string(), ctrl);
    }
    if let Some(s) = read_optional_string(&mut zip, "word/numbering.xml", limits)? {
        doc.numbering = parse_numbering(&s);
    }
    if let Some(s) = read_optional_string(&mut zip, "word/footnotes.xml", limits)? {
        doc.footnotes = parse_notes_part(&s, b"footnote");
    }
    if let Some(s) = read_optional_string(&mut zip, "word/endnotes.xml", limits)? {
        doc.endnotes = parse_notes_part(&s, b"endnote");
    }
    if let Some(s) = read_optional_string(&mut zip, "word/comments.xml", limits)? {
        doc.comments = parse_comments(&s);
    }
    if let Some(s) = read_optional_string(&mut zip, "docProps/core.xml", limits)? {
        doc.core_props = parse_core_props(&s);
    }

    for (rid, target) in &rels {
        let trimmed_target = target.trim();
        let lower_target = trimmed_target.to_ascii_lowercase();
        if lower_target.starts_with("http://")
            || lower_target.starts_with("https://")
            || lower_target.starts_with("mailto:")
        {
            doc.hyperlinks
                .insert(rid.clone(), trimmed_target.to_string());
            continue;
        }
        let norm = if target.starts_with("word/") {
            target.clone()
        } else {
            format!("word/{}", target.trim_start_matches('/'))
        };
        if target.contains("header") {
            if let Some(s) = read_optional_string(&mut zip, &norm, limits)? {
                let mut blocks = parse_blocks_fragment(&s);
                load_hf_part_media(&mut zip, &norm, rid, &mut blocks, &mut doc.media, limits)?;
                doc.headers.insert(rid.clone(), blocks);
            }
        } else if target.contains("footer") {
            if let Some(s) = read_optional_string(&mut zip, &norm, limits)? {
                let mut blocks = parse_blocks_fragment(&s);
                load_hf_part_media(&mut zip, &norm, rid, &mut blocks, &mut doc.media, limits)?;
                doc.footers.insert(rid.clone(), blocks);
            }
        } else if target.contains("media/")
            && let Some(raw) = read_optional_bytes(&mut zip, &norm, limits)?
        {
            doc.media.insert(rid.clone(), raw);
        } else if target.contains("charts/")
            && target.ends_with(".xml")
            && let Some(raw) = read_optional_bytes(&mut zip, &norm, limits)?
        {
            doc.chart_xmls.insert(rid.clone(), raw);
        } else if target.contains("diagrams/data")
            && target.ends_with(".xml")
            && let Some(data_xml) = read_optional_string(&mut zip, &norm, limits)?
        {
            // Resolve cached `word/diagrams/drawing*.xml` via `<dsp:dataModelExt relId="..."/>`
            // (checking both document rels and diagram-local rels) or fallback to any diagramDrawing rel.
            let mut drawing_xml: Option<String> = None;
            if let Some(drw_rid) = smartart::extract_diagram_drawing_rel_id(&data_xml) {
                if let Some(drw_target) = rels.get(&drw_rid) {
                    let drw_norm = if drw_target.starts_with("word/") {
                        drw_target.clone()
                    } else {
                        format!("word/{}", drw_target.trim_start_matches('/'))
                    };
                    drawing_xml = read_optional_string(&mut zip, &drw_norm, limits)?;
                }
                if drawing_xml.is_none() {
                    let data_name = norm.rsplit('/').next().unwrap_or("");
                    let local_rels_path = format!("word/diagrams/_rels/{data_name}.rels");
                    if let Some(lr_xml) = read_optional_string(&mut zip, &local_rels_path, limits)?
                    {
                        let lr_map = parse_rels(&lr_xml);
                        if let Some(drw_target) = lr_map.get(&drw_rid) {
                            let drw_norm = if drw_target.starts_with("word/") {
                                drw_target.clone()
                            } else if drw_target.starts_with("../") {
                                format!("word/{}", drw_target.trim_start_matches("../"))
                            } else {
                                format!("word/diagrams/{}", drw_target.trim_start_matches('/'))
                            };
                            drawing_xml = read_optional_string(&mut zip, &drw_norm, limits)?;
                        }
                    }
                }
            }
            if drawing_xml.is_none() {
                for other_target in rels.values() {
                    if other_target.contains("diagrams/drawing") && other_target.ends_with(".xml") {
                        let drw_norm = if other_target.starts_with("word/") {
                            other_target.clone()
                        } else {
                            format!("word/{}", other_target.trim_start_matches('/'))
                        };
                        if let Some(s) = read_optional_string(&mut zip, &drw_norm, limits)? {
                            drawing_xml = Some(s);
                            break;
                        }
                    }
                }
            }
            let shapes = drawing_xml
                .as_deref()
                .map(smartart::parse_diagram_drawing_xml)
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| smartart::synthesize_shapes_from_diagram_data(&data_xml));
            if !shapes.is_empty() {
                doc.smartart_drawings.insert(rid.clone(), shapes);
            }
        }
    }

    let doc_xml = read_optional_string(&mut zip, "word/document.xml", limits)?
        .ok_or(DocxError::MissingPart("word/document.xml"))?;
    doc.sections = parse_document_sections(&doc_xml);
    if !has_styles_xml {
        apply_east_asia_space_hint_sections(&mut doc.sections);
    }
    Ok(doc)
}

fn is_cjk_ideograph_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(u, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

/// When `word/styles.xml` is omitted and a run specifies only `w:eastAsia` (no `w:ascii`/`w:hAnsi`),
/// WordprocessingML East Asian locale hint routes ASCII spaces adjacent to CJK ideographs to the run's
/// `eastAsia` font slot (giving 0.5em CJK half-width spacing around mixed Latin/symbols).
fn apply_east_asia_space_hint_sections(sections: &mut [Section]) {
    for sec in sections {
        apply_east_asia_space_hint_blocks(&mut sec.blocks);
    }
}

fn apply_east_asia_space_hint_blocks(blocks: &mut [Block]) {
    for blk in blocks {
        match blk {
            Block::Paragraph(p) => apply_east_asia_space_hint_para(p),
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        apply_east_asia_space_hint_blocks(&mut cell.blocks);
                    }
                }
            }
        }
    }
}

fn apply_east_asia_space_hint_para(p: &mut Paragraph) {
    if !p.rubies.is_empty() {
        return;
    }
    let mut new_items: Vec<ParaItem> = Vec::with_capacity(p.items.len());
    for item in p.items.drain(..) {
        match item {
            ParaItem::Run(run)
                if run.rpr.east_asia_font.is_some()
                    && run.rpr.ascii_font.is_none()
                    && run.rpr.hansi_font.is_none() =>
            {
                if let RunContent::Text(ref txt) = run.content
                    && txt.contains(' ')
                {
                    let chars: Vec<char> = txt.chars().collect();
                    let has_ea_space = chars.iter().enumerate().any(|(i, &ch)| {
                        ch == ' '
                            && ((i > 0 && is_cjk_ideograph_char(chars[i - 1]))
                                || (i + 1 < chars.len() && is_cjk_ideograph_char(chars[i + 1])))
                    });
                    if has_ea_space {
                        let ea_font = run.rpr.east_asia_font.clone();
                        let mut seg = String::new();
                        let mut seg_is_ea_space = false;
                        for (i, &ch) in chars.iter().enumerate() {
                            let is_ea_sp = ch == ' '
                                && ((i > 0 && is_cjk_ideograph_char(chars[i - 1]))
                                    || (i + 1 < chars.len()
                                        && is_cjk_ideograph_char(chars[i + 1])));
                            if !seg.is_empty() && is_ea_sp != seg_is_ea_space {
                                let mut sub_rpr = run.rpr.clone();
                                if seg_is_ea_space {
                                    sub_rpr.ascii_font = ea_font.clone();
                                    sub_rpr.hansi_font = ea_font.clone();
                                }
                                new_items.push(ParaItem::Run(Run {
                                    rpr: sub_rpr,
                                    content: RunContent::Text(std::mem::take(&mut seg)),
                                }));
                            }
                            seg_is_ea_space = is_ea_sp;
                            seg.push(ch);
                        }
                        if !seg.is_empty() {
                            let mut sub_rpr = run.rpr.clone();
                            if seg_is_ea_space {
                                sub_rpr.ascii_font = ea_font;
                                sub_rpr.hansi_font = sub_rpr.ascii_font.clone();
                            }
                            new_items.push(ParaItem::Run(Run {
                                rpr: sub_rpr,
                                content: RunContent::Text(seg),
                            }));
                        }
                        continue;
                    }
                }
                new_items.push(ParaItem::Run(run));
            }
            other => new_items.push(other),
        }
    }
    p.items = new_items;
}

pub fn resolve_paragraph_props(doc: &Document, ppr: &ParaProps) -> ParaProps {
    let mut out = doc.styles.doc_default_ppr.clone();
    let style_id = ppr
        .style_id
        .as_deref()
        .or(doc.styles.default_para_style_id.as_deref());
    if let Some(sid) = style_id {
        for s in style_chain(&doc.styles, sid) {
            out.merge_from(&s.ppr);
        }
    }
    if let Some(num_id) = ppr.num_id.or(out.num_id) {
        let ilvl = ppr.ilvl.or(out.ilvl).unwrap_or(0);
        if let Some(&abs_id) = doc.numbering.num_to_abstract.get(&num_id)
            && let Some(lvl) = doc
                .numbering
                .abstract_nums
                .get(&abs_id)
                .and_then(|m| m.get(&ilvl))
        {
            if lvl.indent_left_twips.is_some() {
                out.indent_left_twips = lvl.indent_left_twips;
            }
            if lvl.indent_hanging_twips.is_some() {
                out.indent_hanging_twips = lvl.indent_hanging_twips;
            }
        }
    }
    out.merge_from(ppr);
    out
}

pub fn resolve_run_props(
    doc: &Document,
    ppr: &ParaProps,
    para_rpr: &RunProps,
    run_rpr: &RunProps,
) -> RunProps {
    let mut out = doc.styles.doc_default_rpr.clone();
    let p_style_id = ppr
        .style_id
        .as_deref()
        .or(doc.styles.default_para_style_id.as_deref());
    if let Some(sid) = p_style_id {
        for s in style_chain(&doc.styles, sid) {
            out.merge_from(&s.rpr);
        }
    }
    out.merge_from(para_rpr);
    if let Some(rsid) = run_rpr.style_id.as_deref() {
        for s in style_chain(&doc.styles, rsid) {
            out.merge_from(&s.rpr);
        }
    }
    out.merge_from(run_rpr);

    // Resolve theme references
    if let Some(ref th) = out.ascii_theme {
        let resolved = if th.starts_with("major") {
            doc.theme.major_latin.clone()
        } else {
            doc.theme.minor_latin.clone()
        };
        if let Some(f) = resolved {
            out.ascii_font = Some(f);
        }
    }
    if let Some(ref th) = out.hansi_theme {
        let resolved = if th.starts_with("major") {
            doc.theme.major_latin.clone()
        } else {
            doc.theme.minor_latin.clone()
        };
        if let Some(f) = resolved {
            out.hansi_font = Some(f);
        }
    }
    if let Some(ref th) = out.east_asia_theme {
        let resolved = if th.starts_with("major") {
            doc.theme.major_ea.clone()
        } else {
            doc.theme.minor_ea.clone()
        };
        if let Some(f) = resolved {
            out.east_asia_font = Some(f);
        }
    }

    // Apply fontTable altName substitution if present
    for slot in [
        &mut out.ascii_font,
        &mut out.hansi_font,
        &mut out.east_asia_font,
        &mut out.cs_font,
    ] {
        if let Some(name) = slot.as_ref()
            && let Some(alt) = doc.font_table.get(name)
        {
            *slot = Some(alt.clone());
        }
    }

    out
}

fn style_chain<'a>(sheet: &'a StyleSheet, start_id: &str) -> Vec<&'a StyleDef> {
    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    let mut cur = Some(start_id);
    while let Some(id) = cur {
        if !visited.insert(id.to_string()) || chain.len() >= 32 {
            break;
        }
        let found = sheet.styles.get(id).or_else(|| {
            sheet.styles.values().find(|s| {
                s.name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(id))
            })
        });
        if let Some(def) = found {
            chain.push(def);
            cur = def.based_on.as_deref();
        } else {
            break;
        }
    }
    chain.reverse();
    chain
}

fn validate_xml_part_depth(xml: &str, limits: &SecurityLimits) -> Result<(), DocxError> {
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(_) => {
                depth += 1;
                validate_xml_depth(depth, limits)?;
            }
            Event::Empty(_) => {
                validate_xml_depth(depth + 1, limits)?;
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(())
}

fn read_optional_bytes(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limits: &SecurityLimits,
) -> Result<Option<Vec<u8>>, DocxError> {
    match zip.by_name(name) {
        Ok(f) => Ok(Some(safe_read_bounded(
            f,
            limits.max_entry_uncompressed_bytes,
        )?)),
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(DocxError::Zip(e)),
    }
}

fn read_optional_string(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limits: &SecurityLimits,
) -> Result<Option<String>, DocxError> {
    let Some(bytes) = read_optional_bytes(zip, name, limits)? else {
        return Ok(None);
    };
    let s = String::from_utf8_lossy(&bytes).into_owned();
    if name.ends_with(".xml") || name.ends_with(".rels") {
        validate_xml_part_depth(&s, limits)?;
    }
    Ok(Some(s))
}

pub(crate) fn local_name(bytes: &[u8]) -> &[u8] {
    match bytes.iter().rposition(|&b| b == b':') {
        Some(pos) => &bytes[pos + 1..],
        None => bytes,
    }
}

pub(crate) fn attr_str(e: &BytesStart<'_>, target: &[u8]) -> Option<String> {
    for a in e.attributes().flatten() {
        if local_name(a.key.as_ref()) == target {
            let raw = String::from_utf8_lossy(a.value.as_ref());
            return Some(
                quick_xml::escape::unescape(&raw)
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| raw.into_owned()),
            );
        }
    }
    None
}

fn attr_i32(e: &BytesStart<'_>, target: &[u8]) -> Option<i32> {
    attr_str(e, target).and_then(|s| s.parse::<i32>().ok())
}

pub(crate) fn attr_i64(e: &BytesStart<'_>, target: &[u8]) -> Option<i64> {
    attr_str(e, target).and_then(|s| s.parse::<i64>().ok())
}

fn attr_bool_val(e: &BytesStart<'_>) -> bool {
    !matches!(
        attr_str(e, b"val").as_deref(),
        Some("0") | Some("false") | Some("off")
    )
}

fn parse_rels(xml: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e)
                if local_name(e.name().as_ref()) == b"Relationship" =>
            {
                if let (Some(id), Some(target)) = (attr_str(e, b"Id"), attr_str(e, b"Target")) {
                    out.insert(id, target);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// Load `word/_rels/header*.xml.rels` or `word/_rels/footer*.xml.rels` image media into
/// `doc.media` under a namespaced key `"{hf_rid}:{local_rid}"` (preventing collisions with
/// `document.xml`'s `rId1`) and rewrite any `Drawing` / `DocxShape` `rid` references inside `blocks`.
fn load_hf_part_media(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    part_path: &str,
    hf_rid: &str,
    blocks: &mut [Block],
    media_out: &mut HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
) -> Result<(), DocxError> {
    let part_name = part_path.rsplit('/').next().unwrap_or(part_path);
    let rels_path = format!("word/_rels/{part_name}.rels");
    let Some(rels_xml) = read_optional_string(zip, &rels_path, limits)? else {
        return Ok(());
    };
    let local_rels = parse_rels(&rels_xml);
    let mut remap: HashMap<String, String> = HashMap::new();
    for (local_rid, target) in local_rels {
        if target.contains("media/") {
            let norm = if target.starts_with("word/") {
                target
            } else if let Some(rest) = target.strip_prefix("../") {
                format!("word/{rest}")
            } else {
                format!("word/{}", target.trim_start_matches('/'))
            };
            if let Some(raw) = read_optional_bytes(zip, &norm, limits)? {
                let ns_key = format!("{hf_rid}:{local_rid}");
                media_out.insert(ns_key.clone(), raw);
                remap.insert(local_rid, ns_key);
            }
        }
    }
    if !remap.is_empty() {
        rewrite_blocks_media_rids(blocks, &remap);
    }
    Ok(())
}

fn rewrite_shape_media_rids(shape: &mut DocxShape, remap: &HashMap<String, String>) {
    if let Some(ref mut rid) = shape.rid
        && let Some(new_key) = remap.get(rid.as_str())
    {
        *rid = new_key.clone();
    }
    rewrite_blocks_media_rids(&mut shape.textbox_blocks, remap);
    for child in &mut shape.children {
        rewrite_shape_media_rids(child, remap);
    }
}

fn rewrite_blocks_media_rids(blocks: &mut [Block], remap: &HashMap<String, String>) {
    for blk in blocks {
        match blk {
            Block::Paragraph(p) => {
                for item in &mut p.items {
                    if let ParaItem::Run(r) = item {
                        match r.content {
                            RunContent::Drawing(ref mut drw) => {
                                if let Some(ref mut rid) = drw.rid
                                    && let Some(new_key) = remap.get(rid.as_str())
                                {
                                    *rid = new_key.clone();
                                }
                            }
                            RunContent::Shape(ref mut sh) => rewrite_shape_media_rids(sh, remap),
                            _ => {}
                        }
                    }
                }
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        rewrite_blocks_media_rids(&mut cell.blocks, remap);
                    }
                }
            }
        }
    }
}

const CHAR_SPACING_CONTROL_KEY: &str = "__ooxml_char_spacing_control__";

/// Retrieve parsed `word/settings.xml` `<w:characterSpacingControl w:val="..."/>` value if present.
pub fn character_spacing_control(doc: &Document) -> Option<&str> {
    doc.font_table
        .get(CHAR_SPACING_CONTROL_KEY)
        .map(String::as_str)
}

fn parse_character_spacing_control(xml: &str) -> Option<String> {
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e)
                if local_name(e.name().as_ref()) == b"characterSpacingControl" =>
            {
                return attr_str(e, b"val");
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

fn parse_settings(xml: &str) -> DocSettings {
    let mut s = DocSettings::default();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"defaultTabStop" => {
                    if let Some(v) = attr_i32(e, b"val") {
                        s.default_tab_stop_twips = v;
                    }
                }
                b"compatSetting" => {
                    if attr_str(e, b"name").as_deref() == Some("compatibilityMode")
                        && let Some(v) = attr_i32(e, b"val")
                    {
                        s.compat_mode = v;
                    }
                }
                b"doNotExpandShiftReturn" => {
                    s.do_not_expand_shift_return = attr_bool_val(e);
                }
                b"evenAndOddHeaders" => {
                    s.even_and_odd_headers = attr_bool_val(e);
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    s
}

fn parse_theme(xml: &str) -> ThemeFonts {
    let mut t = ThemeFonts::default();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut in_major = false;
    let mut in_minor = false;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"majorFont" => in_major = true,
                b"minorFont" => in_minor = true,
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"majorFont" => in_major = false,
                b"minorFont" => in_minor = false,
                _ => {}
            },
            Event::Empty(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                let tf = attr_str(e, b"typeface").filter(|s| !s.is_empty());
                if in_major {
                    if ln == b"latin" && tf.is_some() {
                        t.major_latin = tf;
                    } else if (ln == b"ea"
                        || (ln == b"font" && attr_str(e, b"script").as_deref() == Some("Hans")))
                        && tf.is_some()
                    {
                        t.major_ea = tf;
                    }
                } else if in_minor {
                    if ln == b"latin" && tf.is_some() {
                        t.minor_latin = tf;
                    } else if (ln == b"ea"
                        || (ln == b"font" && attr_str(e, b"script").as_deref() == Some("Hans")))
                        && tf.is_some()
                    {
                        t.minor_ea = tf;
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    t
}

fn parse_font_table(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut cur_font: Option<String> = None;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"font" => {
                cur_font = attr_str(e, b"name");
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"font" => {
                cur_font = None;
            }
            Event::Empty(ref e) if local_name(e.name().as_ref()) == b"altName" => {
                if let (Some(f), Some(alt)) = (cur_font.clone(), attr_str(e, b"val")) {
                    map.insert(f, alt);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    map
}

fn parse_numbering(xml: &str) -> NumberingDefinitions {
    let mut nd = NumberingDefinitions::default();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut cur_abs: Option<i32> = None;
    let mut cur_lvl: Option<NumLevel> = None;
    let mut cur_num: Option<i32> = None;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"abstractNum" => cur_abs = attr_i32(e, b"abstractNumId"),
                b"lvl" => {
                    cur_lvl = Some(NumLevel {
                        ilvl: attr_i32(e, b"ilvl").unwrap_or(0),
                        start: 1,
                        ..NumLevel::default()
                    });
                }
                b"num" => cur_num = attr_i32(e, b"numId"),
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"start" => {
                    if let Some(ref mut l) = cur_lvl {
                        l.start = attr_i32(e, b"val").unwrap_or(1);
                    }
                }
                b"numFmt" => {
                    if let Some(ref mut l) = cur_lvl {
                        l.num_fmt = attr_str(e, b"val").unwrap_or_default();
                    }
                }
                b"lvlText" => {
                    if let Some(ref mut l) = cur_lvl {
                        l.lvl_text = attr_str(e, b"val").unwrap_or_default();
                    }
                }
                b"isLgl" => {
                    if let Some(ref mut l) = cur_lvl {
                        l.is_lgl = attr_bool_val(e);
                    }
                }
                b"ind" => {
                    if let Some(ref mut l) = cur_lvl {
                        l.indent_left_twips = attr_i32(e, b"left");
                        l.indent_hanging_twips = attr_i32(e, b"hanging");
                    }
                }
                b"abstractNumId" => {
                    if let (Some(nid), Some(aid)) = (cur_num, attr_i32(e, b"val")) {
                        nd.num_to_abstract.insert(nid, aid);
                    }
                }
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"lvl" => {
                    if let (Some(aid), Some(l)) = (cur_abs, cur_lvl.take()) {
                        nd.abstract_nums.entry(aid).or_default().insert(l.ilvl, l);
                    }
                }
                b"abstractNum" => cur_abs = None,
                b"num" => cur_num = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    nd
}

fn parse_styles(xml: &str) -> StyleSheet {
    let mut sheet = StyleSheet::default();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"docDefaults" => parse_doc_defaults(&mut r, &mut sheet),
                b"style" => {
                    let is_def = attr_str(e, b"default").as_deref() == Some("1");
                    let id = attr_str(e, b"styleId").unwrap_or_default();
                    let kind = match attr_str(e, b"type").as_deref() {
                        Some("character") => StyleKind::Character,
                        Some("table") => StyleKind::Table,
                        Some("numbering") => StyleKind::Numbering,
                        _ => StyleKind::Paragraph,
                    };
                    if is_def && kind == StyleKind::Paragraph {
                        sheet.default_para_style_id = Some(id.clone());
                    }
                    let def = parse_single_style(&mut r, id, kind);
                    sheet.styles.insert(def.id.clone(), def);
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    sheet
}

fn parse_doc_defaults(r: &mut Reader<&[u8]>, sheet: &mut StyleSheet) {
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"rPr" => sheet.doc_default_rpr = parse_rpr(r),
                b"pPr" => {
                    let (ppr, _, _) = parse_ppr(r);
                    sheet.doc_default_ppr = ppr;
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"docDefaults" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
}

fn parse_single_style(r: &mut Reader<&[u8]>, id: String, kind: StyleKind) -> StyleDef {
    let mut def = StyleDef {
        id,
        kind,
        ..StyleDef::default()
    };
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"basedOn" => def.based_on = attr_str(e, b"val"),
                b"name" => def.name = attr_str(e, b"val"),
                _ => {}
            },
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"pPr" => {
                    let (ppr, rpr, _) = parse_ppr(r);
                    def.ppr = ppr;
                    def.rpr.merge_from(&rpr);
                }
                b"rPr" => {
                    let rpr = parse_rpr(r);
                    def.rpr.merge_from(&rpr);
                }
                b"tblPr" => {
                    let (borders, cell_mar, shading) = parse_style_tbl_pr(r);
                    def.tbl_borders.merge_from(&borders);
                    if cell_mar.is_some() {
                        def.tbl_cell_mar = cell_mar;
                    }
                    if shading.is_some() {
                        def.tbl_shading_fill = shading;
                    }
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"style" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    def
}

fn parse_style_tbl_pr(r: &mut Reader<&[u8]>) -> (TableBorders, Option<[i32; 4]>, Option<String>) {
    let mut borders = TableBorders::default();
    let mut mar = [0, 0, 108, 108];
    let mut has_mar = false;
    let mut shading: Option<String> = None;
    let mut in_borders = false;
    let mut in_mar = false;
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"tblBorders" => in_borders = true,
                b"tblCellMar" => {
                    in_mar = true;
                    has_mar = true;
                }
                b"top" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.top = Some(b);
                }
                b"bottom" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.bottom = Some(b);
                }
                b"left" | b"start" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.left = Some(b);
                }
                b"right" | b"end" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.right = Some(b);
                }
                b"insideH" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.inside_h = Some(b);
                }
                b"insideV" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.inside_v = Some(b);
                }
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"top" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.top = Some(b);
                }
                b"bottom" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.bottom = Some(b);
                }
                b"left" | b"start" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.left = Some(b);
                }
                b"right" | b"end" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.right = Some(b);
                }
                b"insideH" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.inside_h = Some(b);
                }
                b"insideV" if in_borders => {
                    let mut b = parse_border_spec(e);
                    b.explicit = false;
                    borders.inside_v = Some(b);
                }
                b"top" if in_mar => mar[0] = attr_i32(e, b"w").unwrap_or(0),
                b"bottom" if in_mar => mar[1] = attr_i32(e, b"w").unwrap_or(0),
                b"left" | b"start" if in_mar => mar[2] = attr_i32(e, b"w").unwrap_or(108),
                b"right" | b"end" if in_mar => mar[3] = attr_i32(e, b"w").unwrap_or(108),
                b"shd" if !in_borders && !in_mar => {
                    if let Some(fill) = attr_str(e, b"fill")
                        && !fill.eq_ignore_ascii_case("auto")
                    {
                        shading = Some(fill);
                    }
                }
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"tblBorders" => in_borders = false,
                b"tblCellMar" => in_mar = false,
                b"tblPr" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (borders, has_mar.then_some(mar), shading)
}

fn parse_rpr(r: &mut Reader<&[u8]>) -> RunProps {
    let mut rp = RunProps::default();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"rStyle" => rp.style_id = attr_str(e, b"val"),
                b"rFonts" => {
                    if let Some(v) = attr_str(e, b"ascii") {
                        rp.ascii_font = Some(v);
                    }
                    if let Some(v) = attr_str(e, b"eastAsia") {
                        rp.east_asia_font = Some(v);
                    }
                    if let Some(v) = attr_str(e, b"hAnsi") {
                        rp.hansi_font = Some(v);
                    }
                    if let Some(v) = attr_str(e, b"cs") {
                        rp.cs_font = Some(v);
                    }
                    if let Some(v) = attr_str(e, b"asciiTheme") {
                        rp.ascii_theme = Some(v);
                    }
                    if let Some(v) = attr_str(e, b"eastAsiaTheme") {
                        rp.east_asia_theme = Some(v);
                    }
                    if let Some(v) = attr_str(e, b"hAnsiTheme") {
                        rp.hansi_theme = Some(v);
                    }
                    if let Some(v) = attr_str(e, b"hint") {
                        rp.hint = Some(v);
                    }
                }
                b"sz" => rp.size_half_pt = attr_i32(e, b"val"),
                b"b" => rp.bold = Some(attr_bool_val(e)),
                b"i" => rp.italic = Some(attr_bool_val(e)),
                b"vanish" | b"webHidden" => rp.vanish = Some(attr_bool_val(e)),
                b"spacing" => rp.spacing_twips = attr_i32(e, b"val"),
                b"w" => rp.char_scale_pct = attr_i32(e, b"val"),
                b"kern" => rp.kern_half_pt = attr_i32(e, b"val"),
                b"position" => rp.position_half_pt = attr_i32(e, b"val"),
                b"color" => rp.color = attr_str(e, b"val"),
                b"u" => {
                    rp.underline =
                        Some(attr_str(e, b"val").unwrap_or_else(|| "single".to_string()));
                }
                b"strike" => rp.strike = Some(attr_bool_val(e)),
                b"dstrike" => rp.dstrike = Some(attr_bool_val(e)),
                b"highlight" => rp.highlight = attr_str(e, b"val"),
                b"shd" => {
                    if let Some(fill) = attr_str(e, b"fill")
                        && !fill.eq_ignore_ascii_case("auto")
                    {
                        rp.shading_fill = Some(fill);
                    }
                }
                b"vertAlign" => {
                    rp.vert_align = match attr_str(e, b"val").as_deref() {
                        Some("superscript") => Some(VertAlign::Superscript),
                        Some("subscript") => Some(VertAlign::Subscript),
                        _ => Some(VertAlign::Baseline),
                    };
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"rPr" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    rp
}

fn parse_para_borders(r: &mut Reader<&[u8]>) -> ParaBorders {
    let mut pb = ParaBorders::default();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"top" => pb.top = Some(parse_border_edge(e)),
                b"bottom" => pb.bottom = Some(parse_border_edge(e)),
                b"left" | b"start" => pb.left = Some(parse_border_edge(e)),
                b"right" | b"end" => pb.right = Some(parse_border_edge(e)),
                b"between" => pb.between = Some(parse_border_edge(e)),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"pBdr" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    pb
}

fn parse_ppr(r: &mut Reader<&[u8]>) -> (ParaProps, RunProps, Option<SectionProps>) {
    let mut pp = ParaProps::default();
    let mut rp = RunProps::default();
    let mut sect: Option<SectionProps> = None;
    let mut buf = Vec::new();
    let mut in_num_pr = false;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"rPr" => rp = parse_rpr(r),
                b"sectPr" => sect = Some(parse_sect_pr(r)),
                b"pBdr" => pp.borders = parse_para_borders(r),
                b"numPr" => in_num_pr = true,
                _ => apply_ppr_leaf(e, &mut pp, in_num_pr),
            },
            Event::Empty(ref e) => apply_ppr_leaf(e, &mut pp, in_num_pr),
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"numPr" => in_num_pr = false,
                b"pPr" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (pp, rp, sect)
}

fn apply_ppr_leaf(e: &BytesStart<'_>, pp: &mut ParaProps, in_num_pr: bool) {
    match local_name(e.name().as_ref()) {
        b"pStyle" => pp.style_id = attr_str(e, b"val"),
        b"jc" => {
            pp.jc = match attr_str(e, b"val").as_deref() {
                Some("center") => Some(Alignment::Center),
                Some("right") => Some(Alignment::Right),
                Some("both") => Some(Alignment::Both),
                Some("distribute") => Some(Alignment::Distribute),
                _ => Some(Alignment::Left),
            };
        }
        b"spacing" => {
            if let Some(v) = attr_i32(e, b"before") {
                pp.space_before_twips = Some(v);
            }
            if let Some(v) = attr_i32(e, b"after") {
                pp.space_after_twips = Some(v);
            }
            if let Some(v) = attr_i32(e, b"beforeLines") {
                pp.space_before_lines = Some(v);
            }
            if let Some(v) = attr_i32(e, b"afterLines") {
                pp.space_after_lines = Some(v);
            }
            if let Some(v) = attr_i32(e, b"line") {
                pp.line_twips = Some(v);
            }
            if let Some(lr) = attr_str(e, b"lineRule") {
                pp.line_rule = Some(match lr.as_str() {
                    "exact" => LineSpacingRule::Exact,
                    "atLeast" => LineSpacingRule::AtLeast,
                    _ => LineSpacingRule::Auto,
                });
            }
        }
        b"contextualSpacing" => pp.contextual_spacing = Some(attr_bool_val(e)),
        b"ind" => {
            if let Some(v) = attr_i32(e, b"left") {
                pp.indent_left_twips = Some(v);
            }
            if let Some(v) = attr_i32(e, b"right") {
                pp.indent_right_twips = Some(v);
            }
            if let Some(v) = attr_i32(e, b"firstLine") {
                pp.indent_first_line_twips = Some(v);
            }
            if let Some(v) = attr_i32(e, b"hanging") {
                pp.indent_hanging_twips = Some(v);
            }
            if let Some(v) = attr_i32(e, b"firstLineChars") {
                pp.indent_first_line_chars = Some(v);
            }
            if let Some(v) = attr_i32(e, b"leftChars") {
                pp.indent_left_chars = Some(v);
            }
        }
        b"kinsoku" => pp.kinsoku = Some(attr_bool_val(e)),
        b"overflowPunct" => pp.overflow_punct = Some(attr_bool_val(e)),
        b"autoSpaceDE" => pp.auto_space_de = Some(attr_bool_val(e)),
        b"autoSpaceDN" => pp.auto_space_dn = Some(attr_bool_val(e)),
        b"snapToGrid" => pp.snap_to_grid = Some(attr_bool_val(e)),
        b"widowControl" => pp.widow_control = Some(attr_bool_val(e)),
        b"keepLines" => pp.keep_lines = Some(attr_bool_val(e)),
        b"keepNext" => pp.keep_next = Some(attr_bool_val(e)),
        b"pageBreakBefore" => pp.page_break_before = Some(attr_bool_val(e)),
        b"tab" => {
            let kind = match attr_str(e, b"val").as_deref() {
                Some("center") => TabKind::Center,
                Some("right") => TabKind::Right,
                Some("decimal") => TabKind::Decimal,
                Some("clear") => TabKind::Clear,
                _ => TabKind::Left,
            };
            let leader = match attr_str(e, b"leader").as_deref() {
                Some("dot") => TabLeader::Dot,
                Some("hyphen") => TabLeader::Hyphen,
                Some("underscore") | Some("heavy") => TabLeader::Underscore,
                Some("middleDot") => TabLeader::MiddleDot,
                _ => TabLeader::None,
            };
            if let Some(pos) = attr_i32(e, b"pos") {
                pp.tabs.push(TabStop {
                    kind,
                    pos_twips: pos,
                    leader,
                });
            }
        }
        b"numId" if in_num_pr => pp.num_id = attr_i32(e, b"val"),
        b"ilvl" if in_num_pr => pp.ilvl = attr_i32(e, b"val"),
        b"outlineLvl" => pp.outline_lvl = attr_i32(e, b"val"),
        b"shd" => {
            let val = attr_str(e, b"val");
            if !matches!(val.as_deref(), Some("nil") | Some("none"))
                && let Some(fill) = attr_str(e, b"fill")
                && !fill.eq_ignore_ascii_case("auto")
                && !fill.eq_ignore_ascii_case("none")
                && !fill.is_empty()
            {
                pp.shading_fill = Some(fill);
            }
        }
        _ => {}
    }
}

fn parse_page_borders(r: &mut Reader<&[u8]>, start_e: &BytesStart<'_>) -> PageBorders {
    let offset_from = match attr_str(start_e, b"offsetFrom").as_deref() {
        Some("page") => PageBorderOffsetFrom::Page,
        _ => PageBorderOffsetFrom::Text,
    };
    let mut pb = PageBorders {
        offset_from,
        ..PageBorders::default()
    };
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"top" => pb.top = Some(parse_border_edge(e)),
                b"bottom" => pb.bottom = Some(parse_border_edge(e)),
                b"left" | b"start" => pb.left = Some(parse_border_edge(e)),
                b"right" | b"end" => pb.right = Some(parse_border_edge(e)),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"pgBorders" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    pb
}

fn parse_sect_pr(r: &mut Reader<&[u8]>) -> SectionProps {
    let mut sp = SectionProps::default();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"pgBorders" => {
                sp.page_borders = Some(parse_page_borders(r, e));
            }
            Event::Empty(ref e) | Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"pgSz" => {
                    if let Some(w) = attr_i32(e, b"w") {
                        sp.width_twips = w;
                    }
                    if let Some(h) = attr_i32(e, b"h") {
                        sp.height_twips = h;
                    }
                }
                b"pgMar" => {
                    if let Some(v) = attr_i32(e, b"top") {
                        sp.margin_top = v;
                    }
                    if let Some(v) = attr_i32(e, b"bottom") {
                        sp.margin_bottom = v;
                    }
                    if let Some(v) = attr_i32(e, b"left") {
                        sp.margin_left = v;
                    }
                    if let Some(v) = attr_i32(e, b"right") {
                        sp.margin_right = v;
                    }
                    if let Some(v) = attr_i32(e, b"header") {
                        sp.header_twips = v;
                    }
                    if let Some(v) = attr_i32(e, b"footer") {
                        sp.footer_twips = v;
                    }
                }
                b"cols" => {
                    if let Some(n) = attr_i32(e, b"num") {
                        sp.cols_num = n.max(1) as usize;
                    }
                    if let Some(s) = attr_i32(e, b"space") {
                        sp.cols_space_twips = s;
                    }
                }
                b"docGrid" => {
                    sp.doc_grid_type = attr_str(e, b"type");
                    sp.doc_grid_line_pitch = attr_i32(e, b"linePitch");
                    sp.doc_grid_char_space = attr_i32(e, b"charSpace");
                }
                b"type" => {
                    sp.sect_type = match attr_str(e, b"val").as_deref() {
                        Some("continuous") => SectionBreakType::Continuous,
                        Some("evenPage") => SectionBreakType::EvenPage,
                        Some("oddPage") => SectionBreakType::OddPage,
                        _ => SectionBreakType::NextPage,
                    };
                }
                b"headerReference" => match attr_str(e, b"type").as_deref().unwrap_or("default") {
                    "default" => sp.header_rid = attr_str(e, b"id"),
                    "first" => sp.header_first_rid = attr_str(e, b"id"),
                    "even" => sp.header_even_rid = attr_str(e, b"id"),
                    _ => {}
                },
                b"footerReference" => match attr_str(e, b"type").as_deref().unwrap_or("default") {
                    "default" => sp.footer_rid = attr_str(e, b"id"),
                    "first" => sp.footer_first_rid = attr_str(e, b"id"),
                    "even" => sp.footer_even_rid = attr_str(e, b"id"),
                    _ => {}
                },
                b"titlePg" => {
                    sp.title_pg = attr_bool_val(e);
                }
                b"pgNumType" => {
                    sp.pg_num_fmt = attr_str(e, b"fmt");
                    sp.pg_num_start = attr_i32(e, b"start");
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"sectPr" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    sp
}

fn parse_document_sections(xml: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut cur_blocks = Vec::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut final_sect = SectionProps::default();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"p" => {
                    let (para, opt_sect) = parse_paragraph(&mut r);
                    cur_blocks.push(Block::Paragraph(para));
                    if let Some(sp) = opt_sect {
                        sections.push(Section {
                            props: sp,
                            blocks: std::mem::take(&mut cur_blocks),
                        });
                    }
                }
                b"tbl" => cur_blocks.push(Block::Table(parse_table(&mut r))),
                b"sectPr" => final_sect = parse_sect_pr(&mut r),
                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                    let tag = local_name(e.name().as_ref()).to_vec();
                    skip_element(&mut r, &tag);
                }
                _ => {}
            },
            Event::Empty(ref e) if local_name(e.name().as_ref()) == b"p" => {
                cur_blocks.push(Block::Paragraph(Paragraph::default()));
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    sections.push(Section {
        props: final_sect,
        blocks: cur_blocks,
    });
    // OOXML §17.10.5 "Link to Previous": when a subsequent section omits a header/footer
    // reference of a given type (default/first/even), inherit the previous section's reference.
    for i in 1..sections.len() {
        let prev = sections[i - 1].props.clone();
        let cur = &mut sections[i].props;
        if cur.header_rid.is_none() {
            cur.header_rid = prev.header_rid;
        }
        if cur.header_first_rid.is_none() {
            cur.header_first_rid = prev.header_first_rid;
        }
        if cur.header_even_rid.is_none() {
            cur.header_even_rid = prev.header_even_rid;
        }
        if cur.footer_rid.is_none() {
            cur.footer_rid = prev.footer_rid;
        }
        if cur.footer_first_rid.is_none() {
            cur.footer_first_rid = prev.footer_first_rid;
        }
        if cur.footer_even_rid.is_none() {
            cur.footer_even_rid = prev.footer_even_rid;
        }
    }
    sections
}

pub(crate) fn parse_blocks_until(r: &mut Reader<&[u8]>, end_tag: &[u8]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"p" => blocks.push(Block::Paragraph(parse_paragraph(r).0)),
                b"tbl" => blocks.push(Block::Table(parse_table(r))),
                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                    let tag = local_name(e.name().as_ref()).to_vec();
                    skip_element(r, &tag);
                }
                _ => {}
            },
            Event::Empty(ref e) if local_name(e.name().as_ref()) == b"p" => {
                blocks.push(Block::Paragraph(Paragraph::default()));
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == end_tag => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    blocks
}

fn parse_blocks_fragment(xml: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"p" => blocks.push(Block::Paragraph(parse_paragraph(&mut r).0)),
                b"tbl" => blocks.push(Block::Table(parse_table(&mut r))),
                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                    let tag = local_name(e.name().as_ref()).to_vec();
                    skip_element(&mut r, &tag);
                }
                _ => {}
            },
            Event::Empty(ref e) if local_name(e.name().as_ref()) == b"p" => {
                blocks.push(Block::Paragraph(Paragraph::default()));
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    blocks
}

fn parse_notes_part(xml: &str, item_tag: &[u8]) -> HashMap<i32, Vec<Paragraph>> {
    let mut out = HashMap::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut cur_id: Option<i32> = None;
    let mut paras: Vec<Paragraph> = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if ln == item_tag {
                    let id = attr_i32(e, b"id").unwrap_or(-1);
                    cur_id = if id > 0 { Some(id) } else { None };
                    paras.clear();
                } else if ln == b"p" && cur_id.is_some() {
                    paras.push(parse_paragraph(&mut r).0);
                }
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == item_tag => {
                if let Some(id) = cur_id.take() {
                    out.insert(id, std::mem::take(&mut paras));
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_comments(xml: &str) -> HashMap<i32, Comment> {
    let mut out = HashMap::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut cur: Option<Comment> = None;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"comment" => {
                    let id = attr_i32(e, b"id").unwrap_or(0);
                    cur = Some(Comment {
                        id,
                        author: attr_str(e, b"author").unwrap_or_default(),
                        initials: attr_str(e, b"initials").unwrap_or_default(),
                        date: attr_str(e, b"date").unwrap_or_default(),
                        paragraphs: Vec::new(),
                    });
                }
                b"p" => {
                    if let Some(ref mut c) = cur {
                        c.paragraphs.push(parse_paragraph(&mut r).0);
                    }
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"comment" => {
                if let Some(c) = cur.take() {
                    out.insert(c.id, c);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn decode_general_ref(e: &quick_xml::events::BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = e.resolve_char_ref() {
        return ch.to_string();
    }
    let name = e
        .decode()
        .unwrap_or_else(|_| String::from_utf8_lossy(e.as_ref()));
    if let Some(resolved) = quick_xml::escape::resolve_xml_entity(&name) {
        return resolved.to_string();
    }
    match name.as_ref() {
        "nbsp" => "\u{00A0}".to_string(),
        _ => format!("&{name};"),
    }
}

fn parse_core_props(xml: &str) -> CoreProperties {
    let mut cp = CoreProperties::default();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut active: Option<Vec<u8>> = None;
    let mut acc = String::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if matches!(
                    ln,
                    b"title" | b"creator" | b"subject" | b"created" | b"modified"
                ) {
                    active = Some(ln.to_vec());
                    acc.clear();
                }
            }
            Event::Text(ref t) if active.is_some() => {
                if let Ok(s) = t.xml_content() {
                    acc.push_str(&s);
                }
            }
            Event::GeneralRef(ref g) if active.is_some() => {
                acc.push_str(&decode_general_ref(g));
            }
            Event::End(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if let Some(ref cur) = active
                    && cur.as_slice() == ln
                {
                    let val = std::mem::take(&mut acc).trim().to_string();
                    if !val.is_empty() {
                        match ln {
                            b"title" => cp.title = Some(val),
                            b"creator" => cp.creator = Some(val),
                            b"subject" => cp.subject = Some(val),
                            b"created" => cp.created = Some(val),
                            b"modified" => cp.modified = Some(val),
                            _ => {}
                        }
                    }
                    active = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    cp
}

struct ActiveField {
    instr: String,
    cached: String,
    in_result: bool,
    rpr: Option<RunProps>,
}

enum RunToken {
    Run(Run),
    FldBegin(RunProps),
    FldInstr(String),
    FldSeparate,
    FldEnd,
}

fn push_run_tokens(
    tokens: Vec<RunToken>,
    field_stack: &mut Vec<ActiveField>,
    items: &mut Vec<ParaItem>,
) {
    for tok in tokens {
        match tok {
            RunToken::FldBegin(rpr) => {
                field_stack.push(ActiveField {
                    instr: String::new(),
                    cached: String::new(),
                    in_result: false,
                    rpr: Some(rpr),
                });
            }
            RunToken::FldInstr(s) => {
                if let Some(top) = field_stack.last_mut()
                    && !top.in_result
                {
                    top.instr.push_str(&s);
                }
            }
            RunToken::FldSeparate => {
                if let Some(top) = field_stack.last_mut() {
                    top.in_result = true;
                }
            }
            RunToken::FldEnd => {
                if let Some(done) = field_stack.pop() {
                    let instr = done.instr.trim().to_string();
                    if let Some(parent) = field_stack.last_mut() {
                        if !parent.in_result {
                            parent.instr.push_str(&done.cached);
                        } else {
                            parent.cached.push_str(&done.cached);
                        }
                    } else if !instr.is_empty() {
                        items.push(ParaItem::Run(Run {
                            rpr: done.rpr.unwrap_or_default(),
                            content: RunContent::Field {
                                instruction: instr,
                                cached_text: done.cached,
                            },
                        }));
                    } else if !done.cached.is_empty() {
                        items.push(ParaItem::Run(Run {
                            rpr: done.rpr.unwrap_or_default(),
                            content: RunContent::Text(done.cached),
                        }));
                    }
                }
            }
            RunToken::Run(run) => {
                if let Some(top) = field_stack.last_mut() {
                    if top.in_result
                        && let RunContent::Text(ref t) = run.content
                    {
                        if top.cached.is_empty() {
                            top.rpr = Some(run.rpr.clone());
                        }
                        top.cached.push_str(t);
                    }
                } else {
                    items.push(ParaItem::Run(run));
                }
            }
        }
    }
}

fn parse_fld_simple(r: &mut Reader<&[u8]>, instr: String) -> Run {
    let mut cached = String::new();
    let mut first_rpr: Option<RunProps> = None;
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"r" => {
                    for tok in parse_run_tokens(r) {
                        if let RunToken::Run(run) = tok {
                            if first_rpr.is_none() {
                                first_rpr = Some(run.rpr);
                            }
                            if let RunContent::Text(t) = run.content {
                                cached.push_str(&t);
                            }
                        }
                    }
                }
                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                    let tag = local_name(e.name().as_ref()).to_vec();
                    skip_element(r, &tag);
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"fldSimple" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Run {
        rpr: first_rpr.unwrap_or_default(),
        content: RunContent::Field {
            instruction: instr.trim().to_string(),
            cached_text: cached,
        },
    }
}

fn parse_revision_element(
    r: &mut Reader<&[u8]>,
    end_tag: &[u8],
    kind: RevisionKind,
    author: String,
    date: String,
) -> Vec<Run> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"r" => {
                    for tok in parse_run_tokens(r) {
                        if let RunToken::Run(run) = tok {
                            match run.content {
                                RunContent::Text(t) if !t.is_empty() => {
                                    out.push(Run {
                                        rpr: run.rpr,
                                        content: RunContent::Revision {
                                            kind,
                                            author: author.clone(),
                                            date: date.clone(),
                                            text: t,
                                        },
                                    });
                                }
                                other => {
                                    if kind == RevisionKind::Insert {
                                        out.push(Run {
                                            rpr: run.rpr,
                                            content: other,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                    let tag = local_name(e.name().as_ref()).to_vec();
                    skip_element(r, &tag);
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == end_tag => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_ruby(r: &mut Reader<&[u8]>, field_stack: &mut Vec<ActiveField>, p: &mut Paragraph) {
    let mut hps_half_pt: Option<i32> = None;
    let mut hps_raise_half_pt: Option<i32> = None;
    let mut hps_base_half_pt: Option<i32> = None;
    let mut align = String::from("center");
    let mut ruby_text = String::new();
    let mut rt_font: Option<String> = None;
    let mut rt_size_half_pt: Option<i32> = None;
    let mut rt_color: Option<String> = None;
    let mut base_item_start = p.items.len();
    let mut base_item_end = p.items.len();
    let mut base_text = String::new();

    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"rubyPr" => {
                    let mut pbuf = Vec::new();
                    while let Ok(pev) = r.read_event_into(&mut pbuf) {
                        match pev {
                            Event::Empty(ref pe) | Event::Start(ref pe) => {
                                match local_name(pe.name().as_ref()) {
                                    b"rubyAlign" => {
                                        if let Some(v) = attr_str(pe, b"val") {
                                            align = v;
                                        }
                                    }
                                    b"hps" => hps_half_pt = attr_i32(pe, b"val"),
                                    b"hpsRaise" => hps_raise_half_pt = attr_i32(pe, b"val"),
                                    b"hpsBaseText" => hps_base_half_pt = attr_i32(pe, b"val"),
                                    _ => {}
                                }
                            }
                            Event::End(ref pe) if local_name(pe.name().as_ref()) == b"rubyPr" => {
                                break;
                            }
                            Event::Eof => break,
                            _ => {}
                        }
                        pbuf.clear();
                    }
                }
                b"rt" => {
                    let mut rbuf = Vec::new();
                    while let Ok(rev) = r.read_event_into(&mut rbuf) {
                        match rev {
                            Event::Start(ref re) => match local_name(re.name().as_ref()) {
                                b"r" => {
                                    for tok in parse_run_tokens(r) {
                                        if let RunToken::Run(run) = tok {
                                            if rt_font.is_none() {
                                                rt_font = run
                                                    .rpr
                                                    .ascii_font
                                                    .clone()
                                                    .or_else(|| run.rpr.east_asia_font.clone())
                                                    .or_else(|| run.rpr.hansi_font.clone());
                                            }
                                            if rt_size_half_pt.is_none() {
                                                rt_size_half_pt = run.rpr.size_half_pt;
                                            }
                                            if rt_color.is_none() {
                                                rt_color = run.rpr.color.clone();
                                            }
                                            if let RunContent::Text(t) = run.content {
                                                ruby_text.push_str(&t);
                                            }
                                        }
                                    }
                                }
                                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                                    let tag = local_name(re.name().as_ref()).to_vec();
                                    skip_element(r, &tag);
                                }
                                _ => {}
                            },
                            Event::End(ref re) if local_name(re.name().as_ref()) == b"rt" => break,
                            Event::Eof => break,
                            _ => {}
                        }
                        rbuf.clear();
                    }
                }
                b"rubyBase" => {
                    base_item_start = p.items.len();
                    let mut bbuf = Vec::new();
                    while let Ok(bev) = r.read_event_into(&mut bbuf) {
                        match bev {
                            Event::Start(ref be) => match local_name(be.name().as_ref()) {
                                b"r" => {
                                    let tokens = parse_run_tokens(r);
                                    for tok in &tokens {
                                        if let RunToken::Run(Run {
                                            content: RunContent::Text(t),
                                            ..
                                        }) = tok
                                        {
                                            base_text.push_str(t);
                                        }
                                    }
                                    push_run_tokens(tokens, field_stack, &mut p.items);
                                }
                                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                                    let tag = local_name(be.name().as_ref()).to_vec();
                                    skip_element(r, &tag);
                                }
                                _ => {}
                            },
                            Event::End(ref be) if local_name(be.name().as_ref()) == b"rubyBase" => {
                                break;
                            }
                            Event::Eof => break,
                            _ => {}
                        }
                        bbuf.clear();
                    }
                    base_item_end = p.items.len();
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"ruby" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if !ruby_text.is_empty() && base_item_end > base_item_start {
        let hps = hps_half_pt.or(rt_size_half_pt).unwrap_or(12);
        let raise = hps_raise_half_pt.or(hps_base_half_pt).unwrap_or(20);
        p.rubies.push(RubyAnnotation {
            base_item_start,
            base_item_end,
            base_text,
            ruby_text,
            rt_font,
            hps_half_pt: hps,
            hps_raise_half_pt: raise,
            hps_base_half_pt,
            align,
            rt_color,
        });
    }
}

fn skip_element(r: &mut Reader<&[u8]>, end_tag: &[u8]) {
    let mut depth = 1usize;
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) if local_name(e.name().as_ref()) == end_tag => depth += 1,
            Event::End(ref e) if local_name(e.name().as_ref()) == end_tag => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
}

fn parse_paragraph(r: &mut Reader<&[u8]>) -> (Paragraph, Option<SectionProps>) {
    let mut p = Paragraph::default();
    let mut sect: Option<SectionProps> = None;
    let mut field_stack: Vec<ActiveField> = Vec::new();
    let mut active_hyperlink_rid: Option<String> = None;
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"pPr" => {
                    let (pp, rp, sp) = parse_ppr(r);
                    p.ppr = pp;
                    p.rpr_default = rp;
                    if sp.is_some() {
                        sect = sp;
                    }
                }
                b"r" => {
                    let prev_len = p.items.len();
                    let tokens = parse_run_tokens(r);
                    push_run_tokens(tokens, &mut field_stack, &mut p.items);
                    if let Some(ref hrid) = active_hyperlink_rid {
                        for item in &mut p.items[prev_len..] {
                            if let ParaItem::Run(run) = item
                                && run.rpr.hyperlink_rid.is_none()
                            {
                                run.rpr.hyperlink_rid = Some(hrid.clone());
                            }
                        }
                    }
                }
                b"fldSimple" => {
                    let instr = attr_str(e, b"instr").unwrap_or_default();
                    let run = parse_fld_simple(r, instr);
                    p.items.push(ParaItem::Run(run));
                }
                b"ins" => {
                    let author = attr_str(e, b"author").unwrap_or_default();
                    let date = attr_str(e, b"date").unwrap_or_default();
                    for run in parse_revision_element(r, b"ins", RevisionKind::Insert, author, date)
                    {
                        p.items.push(ParaItem::Run(run));
                    }
                }
                b"del" => {
                    let author = attr_str(e, b"author").unwrap_or_default();
                    let date = attr_str(e, b"date").unwrap_or_default();
                    for run in parse_revision_element(r, b"del", RevisionKind::Delete, author, date)
                    {
                        p.items.push(ParaItem::Run(run));
                    }
                }
                b"bookmarkStart" => {
                    if let Some(name) = attr_str(e, b"name")
                        && !name.is_empty()
                    {
                        p.bookmarks.push(name.clone());
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::BookmarkStart(name),
                        }));
                    }
                }
                b"commentRangeStart" => {
                    if let Some(id) = attr_i32(e, b"id") {
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::CommentRangeStart(id),
                        }));
                    }
                }
                b"commentRangeEnd" => {
                    if let Some(id) = attr_i32(e, b"id") {
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::CommentRangeEnd(id),
                        }));
                    }
                }
                b"oMathPara" => {
                    if let Some(node) = parse_omath_container(r, b"oMathPara") {
                        p.math_display = Some(node);
                    }
                }
                b"oMath" => {
                    let node = parse_omml_children(r, b"oMath");
                    p.items.push(ParaItem::Math(node));
                }
                b"ruby" => {
                    parse_ruby(r, &mut field_stack, &mut p);
                }
                b"hyperlink" => {
                    active_hyperlink_rid = attr_str(e, b"id").or_else(|| {
                        attr_str(e, b"anchor")
                            .filter(|a| !a.trim().is_empty())
                            .map(|a| format!("#{}", a.trim()))
                    });
                }
                b"sdtPr" => {
                    if let Some(checked) = parse_sdt_pr_checkbox(r) {
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Text(
                                if checked { "☑ " } else { "☐ " }.to_string(),
                            ),
                        }));
                    }
                }
                b"sdt" | b"sdtContent" | b"smartTag" => {
                    // Traverse inline container children transparently into the paragraph.
                }
                b"sdtEndPr" | b"smartTagPr" => {
                    let tag = local_name(e.name().as_ref()).to_vec();
                    skip_element(r, &tag);
                }
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"fldSimple" => {
                    if let Some(instr) = attr_str(e, b"instr") {
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::Field {
                                instruction: instr.trim().to_string(),
                                cached_text: String::new(),
                            },
                        }));
                    }
                }
                b"bookmarkStart" => {
                    if let Some(name) = attr_str(e, b"name")
                        && !name.is_empty()
                    {
                        p.bookmarks.push(name.clone());
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::BookmarkStart(name),
                        }));
                    }
                }
                b"commentRangeStart" => {
                    if let Some(id) = attr_i32(e, b"id") {
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::CommentRangeStart(id),
                        }));
                    }
                }
                b"commentRangeEnd" => {
                    if let Some(id) = attr_i32(e, b"id") {
                        p.items.push(ParaItem::Run(Run {
                            rpr: RunProps::default(),
                            content: RunContent::CommentRangeEnd(id),
                        }));
                    }
                }
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"hyperlink" => {
                active_hyperlink_rid = None;
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"p" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (p, sect)
}

fn parse_sdt_pr_checkbox(r: &mut Reader<&[u8]>) -> Option<bool> {
    let mut buf = Vec::new();
    let mut depth = 1usize;
    let mut in_checkbox = false;
    let mut checked: Option<bool> = None;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                depth += 1;
                if local_name(e.name().as_ref()) == b"checkbox" {
                    in_checkbox = true;
                    checked.get_or_insert(false);
                } else if in_checkbox && local_name(e.name().as_ref()) == b"checked" {
                    checked = Some(attr_bool_val(e));
                }
            }
            Event::Empty(ref e) => {
                if local_name(e.name().as_ref()) == b"checkbox" {
                    checked.get_or_insert(false);
                } else if in_checkbox && local_name(e.name().as_ref()) == b"checked" {
                    checked = Some(attr_bool_val(e));
                }
            }
            Event::End(ref e) => {
                if local_name(e.name().as_ref()) == b"checkbox" {
                    in_checkbox = false;
                }
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    checked
}

fn parse_fld_char_ffdata_checkbox(r: &mut Reader<&[u8]>) -> Option<bool> {
    let mut buf = Vec::new();
    let mut depth = 1usize;
    let mut in_checkbox = false;
    let mut checked: Option<bool> = None;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                depth += 1;
                match local_name(e.name().as_ref()) {
                    b"checkBox" => {
                        in_checkbox = true;
                        checked.get_or_insert(false);
                    }
                    b"checked" | b"default" if in_checkbox && attr_bool_val(e) => {
                        checked = Some(true);
                    }
                    _ => {}
                }
            }
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"checkBox" => {
                    checked.get_or_insert(false);
                }
                b"checked" | b"default" if in_checkbox && attr_bool_val(e) => {
                    checked = Some(true);
                }
                _ => {}
            },
            Event::End(ref e) => {
                if local_name(e.name().as_ref()) == b"checkBox" {
                    in_checkbox = false;
                }
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    checked
}

fn parse_run_tokens(r: &mut Reader<&[u8]>) -> Vec<RunToken> {
    let mut rpr = RunProps::default();
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut in_text = false;
    let mut preserve_space = false;
    let mut in_instr = false;
    let mut text_acc = String::new();
    let mut alt_choice_produced = false;

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"rPr" => rpr = parse_rpr(r),
                b"t" | b"delText" => {
                    in_text = true;
                    preserve_space = attr_str(e, b"space").as_deref() == Some("preserve");
                    text_acc.clear();
                }
                b"instrText" => {
                    in_instr = true;
                    text_acc.clear();
                }
                b"fldChar" => {
                    let ftype = attr_str(e, b"fldCharType");
                    match ftype.as_deref() {
                        Some("begin") => {
                            out.push(RunToken::FldBegin(rpr.clone()));
                            if let Some(checked) = parse_fld_char_ffdata_checkbox(r) {
                                out.push(RunToken::Run(Run {
                                    rpr: rpr.clone(),
                                    content: RunContent::Text(
                                        if checked { "☑ " } else { "☐ " }.to_string(),
                                    ),
                                }));
                            }
                        }
                        Some("separate") => out.push(RunToken::FldSeparate),
                        Some("end") => out.push(RunToken::FldEnd),
                        _ => {}
                    }
                }
                b"AlternateContent" => {
                    alt_choice_produced = false;
                }
                b"Fallback" if alt_choice_produced => {
                    skip_element(r, b"Fallback");
                }
                b"drawing" => {
                    if let Some(parsed) = parse_drawing_element(r) {
                        alt_choice_produced = true;
                        let content = match parsed {
                            ParsedDrawing::Simple(d) => RunContent::Drawing(d),
                            ParsedDrawing::Rich(s) => RunContent::Shape(Box::new(s)),
                        };
                        out.push(RunToken::Run(Run {
                            rpr: rpr.clone(),
                            content,
                        }));
                    }
                }
                b"pict" => {
                    let shapes = parse_vml_pict(r);
                    if !shapes.is_empty() {
                        alt_choice_produced = true;
                    }
                    for sh in shapes {
                        out.push(RunToken::Run(Run {
                            rpr: rpr.clone(),
                            content: RunContent::Shape(Box::new(sh)),
                        }));
                    }
                }
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"tab" => out.push(RunToken::Run(Run {
                    rpr: rpr.clone(),
                    content: RunContent::Tab,
                })),
                b"br" => {
                    let kind = match attr_str(e, b"type").as_deref() {
                        Some("page") => BreakKind::Page,
                        Some("column") => BreakKind::Column,
                        _ => BreakKind::Line,
                    };
                    out.push(RunToken::Run(Run {
                        rpr: rpr.clone(),
                        content: RunContent::Break(kind),
                    }));
                }
                b"footnoteReference" => {
                    if let Some(id) = attr_i32(e, b"id") {
                        out.push(RunToken::Run(Run {
                            rpr: rpr.clone(),
                            content: RunContent::FootnoteRef(id),
                        }));
                    }
                }
                b"endnoteReference" => {
                    if let Some(id) = attr_i32(e, b"id") {
                        out.push(RunToken::Run(Run {
                            rpr: rpr.clone(),
                            content: RunContent::EndnoteRef(id),
                        }));
                    }
                }
                b"commentReference" => {
                    if let Some(id) = attr_i32(e, b"id") {
                        out.push(RunToken::Run(Run {
                            rpr: rpr.clone(),
                            content: RunContent::CommentRef(id),
                        }));
                    }
                }
                b"fldChar" => match attr_str(e, b"fldCharType").as_deref() {
                    Some("begin") => out.push(RunToken::FldBegin(rpr.clone())),
                    Some("separate") => out.push(RunToken::FldSeparate),
                    Some("end") => out.push(RunToken::FldEnd),
                    _ => {}
                },
                b"sym" => {
                    if let Some(ch) = decode_ooxml_sym(
                        attr_str(e, b"font").as_deref(),
                        attr_str(e, b"char").as_deref(),
                    ) {
                        let mut sym_rpr = rpr.clone();
                        // Clear proprietary symbol font names so Unicode fallback renders the mapped glyph cleanly
                        sym_rpr.ascii_font = None;
                        sym_rpr.hansi_font = None;
                        sym_rpr.east_asia_font = None;
                        sym_rpr.cs_font = None;
                        out.push(RunToken::Run(Run {
                            rpr: sym_rpr,
                            content: RunContent::Text(ch.to_string()),
                        }));
                    }
                }
                _ => {}
            },
            Event::Text(ref t) if in_text || in_instr => {
                if let Ok(s) = t.xml_content() {
                    text_acc.push_str(&s);
                }
            }
            Event::GeneralRef(ref g) if in_text || in_instr => {
                text_acc.push_str(&decode_general_ref(g));
            }
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"t" | b"delText" => {
                    in_text = false;
                    let raw = std::mem::take(&mut text_acc);
                    // ECMA-376 §17.3.3.31: trim leading/trailing XML whitespace unless xml:space="preserve".
                    let text = if preserve_space {
                        raw
                    } else {
                        raw.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'))
                            .to_string()
                    };
                    preserve_space = false;
                    if !text.is_empty() {
                        out.push(RunToken::Run(Run {
                            rpr: rpr.clone(),
                            content: RunContent::Text(text),
                        }));
                    }
                }
                b"instrText" => {
                    in_instr = false;
                    out.push(RunToken::FldInstr(std::mem::take(&mut text_acc)));
                }
                b"AlternateContent" => {
                    alt_choice_produced = false;
                }
                b"r" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_border_edge(e: &BytesStart<'_>) -> BorderEdge {
    let spec = parse_border_spec(e);
    let space_pt = attr_i32(e, b"space")
        .map(|s| f64::from(s.max(0)))
        .unwrap_or(0.0);
    BorderEdge {
        style: spec.style,
        width_pt: spec.width_pt,
        space_pt,
        color: spec.color,
        explicit: spec.explicit,
    }
}

fn parse_border_spec(e: &BytesStart<'_>) -> BorderSpec {
    let val = attr_str(e, b"val").unwrap_or_else(|| "single".to_string());
    let style = match val.as_str() {
        "none" | "nil" => BorderStyle::None,
        "double" | "triple" | "thinThickSmallGap" | "thickThinSmallGap" => BorderStyle::Double,
        "dashed" | "dashSmallGap" | "dotDash" | "dotDotDash" | "dashDotStroked" => {
            BorderStyle::Dashed
        }
        "dotted" => BorderStyle::Dotted,
        "thick" => BorderStyle::Thick,
        _ => BorderStyle::Single,
    };
    let width_pt = if style == BorderStyle::None {
        0.0
    } else {
        attr_i32(e, b"sz")
            .map(|sz| (f64::from(sz) / 8.0).max(0.25))
            .unwrap_or(0.5)
    };
    let color = attr_str(e, b"color").filter(|c| !c.eq_ignore_ascii_case("auto"));
    BorderSpec {
        style,
        width_pt,
        color,
        explicit: true,
    }
}

fn parse_table_width(e: &BytesStart<'_>) -> TableWidth {
    let w = attr_i32(e, b"w").unwrap_or(0);
    match attr_str(e, b"type").as_deref() {
        Some("dxa") => TableWidth::Dxa(w),
        Some("pct") => TableWidth::Pct(w),
        _ => TableWidth::Auto,
    }
}

fn parse_table(r: &mut Reader<&[u8]>) -> Table {
    let mut tbl = Table {
        cell_mar_left: 108,
        cell_mar_right: 108,
        border_pt: 0.0,
        ..Table::default()
    };
    let mut buf = Vec::new();
    let mut in_tbl_pr = false;
    let mut in_cell_mar = false;
    let mut in_tbl_borders = false;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"tblPr" => in_tbl_pr = true,
                b"tblCellMar" => in_cell_mar = true,
                b"tblBorders" => in_tbl_borders = true,
                b"tr" => tbl.rows.push(parse_table_row(r)),
                b"top" if in_tbl_borders => tbl.borders.top = Some(parse_border_spec(e)),
                b"bottom" if in_tbl_borders => tbl.borders.bottom = Some(parse_border_spec(e)),
                b"left" | b"start" if in_tbl_borders => {
                    tbl.borders.left = Some(parse_border_spec(e));
                }
                b"right" | b"end" if in_tbl_borders => {
                    tbl.borders.right = Some(parse_border_spec(e));
                }
                b"insideH" if in_tbl_borders => tbl.borders.inside_h = Some(parse_border_spec(e)),
                b"insideV" if in_tbl_borders => tbl.borders.inside_v = Some(parse_border_spec(e)),
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"tblStyle" if in_tbl_pr => tbl.style_id = attr_str(e, b"val"),
                b"jc" if in_tbl_pr => {
                    tbl.align = match attr_str(e, b"val").as_deref() {
                        Some("center") => Alignment::Center,
                        Some("right") | Some("end") => Alignment::Right,
                        _ => Alignment::Left,
                    };
                }
                b"tblW" => tbl.width = parse_table_width(e),
                b"tblLayout" => tbl.fixed_layout = attr_str(e, b"type").as_deref() == Some("fixed"),
                b"gridCol" => {
                    if let Some(w) = attr_i32(e, b"w") {
                        tbl.grid_cols_twips.push(w);
                    }
                }
                b"shd" if !in_cell_mar && !in_tbl_borders => {
                    if let Some(fill) = attr_str(e, b"fill")
                        && !fill.eq_ignore_ascii_case("auto")
                    {
                        tbl.shading_fill = Some(fill);
                    }
                }
                b"top" if in_cell_mar => tbl.cell_mar_top = attr_i32(e, b"w").unwrap_or(0),
                b"bottom" if in_cell_mar => tbl.cell_mar_bottom = attr_i32(e, b"w").unwrap_or(0),
                b"left" if in_cell_mar => tbl.cell_mar_left = attr_i32(e, b"w").unwrap_or(108),
                b"right" if in_cell_mar => tbl.cell_mar_right = attr_i32(e, b"w").unwrap_or(108),
                b"top" if in_tbl_borders => tbl.borders.top = Some(parse_border_spec(e)),
                b"bottom" if in_tbl_borders => tbl.borders.bottom = Some(parse_border_spec(e)),
                b"left" | b"start" if in_tbl_borders => {
                    tbl.borders.left = Some(parse_border_spec(e));
                }
                b"right" | b"end" if in_tbl_borders => {
                    tbl.borders.right = Some(parse_border_spec(e));
                }
                b"insideH" if in_tbl_borders => tbl.borders.inside_h = Some(parse_border_spec(e)),
                b"insideV" if in_tbl_borders => tbl.borders.inside_v = Some(parse_border_spec(e)),
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"tblPr" => in_tbl_pr = false,
                b"tblCellMar" => in_cell_mar = false,
                b"tblBorders" => in_tbl_borders = false,
                b"tbl" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    tbl
}

fn parse_table_row(r: &mut Reader<&[u8]>) -> TableRow {
    let mut row = TableRow::default();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"tc" => {
                row.cells.push(parse_table_cell(r));
            }
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"trHeight" => {
                    row.height_twips = attr_i32(e, b"val");
                    row.height_rule = match attr_str(e, b"hRule").as_deref() {
                        Some("exact") => LineSpacingRule::Exact,
                        Some("atLeast") => LineSpacingRule::AtLeast,
                        Some("auto") => LineSpacingRule::Auto,
                        _ if row.height_twips.is_some_and(|v| v > 0) => LineSpacingRule::AtLeast,
                        _ => LineSpacingRule::Auto,
                    };
                }
                b"cantSplit" => row.cant_split = true,
                b"tblHeader" => row.is_header = true,
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"tr" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    row
}

fn parse_table_cell(r: &mut Reader<&[u8]>) -> TableCell {
    let mut cell = TableCell {
        grid_span: 1,
        ..TableCell::default()
    };
    let mut buf = Vec::new();
    let mut in_tc_borders = false;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"tcBorders" => in_tc_borders = true,
                b"p" => cell.blocks.push(Block::Paragraph(parse_paragraph(r).0)),
                b"tbl" => cell.blocks.push(Block::Table(parse_table(r))),
                b"sdtPr" | b"sdtEndPr" | b"smartTagPr" => {
                    let tag = local_name(e.name().as_ref()).to_vec();
                    skip_element(r, &tag);
                }
                b"top" if in_tc_borders => cell.borders.top = Some(parse_border_spec(e)),
                b"bottom" if in_tc_borders => cell.borders.bottom = Some(parse_border_spec(e)),
                b"left" | b"start" if in_tc_borders => {
                    cell.borders.left = Some(parse_border_spec(e));
                }
                b"right" | b"end" if in_tc_borders => {
                    cell.borders.right = Some(parse_border_spec(e));
                }
                b"tl2br" if in_tc_borders => cell.borders.tl2br = Some(parse_border_spec(e)),
                b"tr2bl" if in_tc_borders => cell.borders.tr2bl = Some(parse_border_spec(e)),
                _ => {}
            },
            Event::Empty(ref e) => match local_name(e.name().as_ref()) {
                b"p" => cell.blocks.push(Block::Paragraph(Paragraph::default())),
                b"tcW" => cell.width = parse_table_width(e),
                b"gridSpan" => cell.grid_span = attr_i32(e, b"val").unwrap_or(1).max(1) as usize,
                b"vMerge" => {
                    cell.vmerge = match attr_str(e, b"val").as_deref() {
                        Some("restart") => VMerge::Restart,
                        _ => VMerge::Continue,
                    };
                }
                b"vAlign" => {
                    cell.valign = match attr_str(e, b"val").as_deref() {
                        Some("center") => CellVAlign::Center,
                        Some("bottom") => CellVAlign::Bottom,
                        _ => CellVAlign::Top,
                    };
                }
                b"textDirection" => {
                    cell.text_direction = match attr_str(e, b"val").as_deref() {
                        Some("tbRl") | Some("tbRlV") | Some("lrV") => TextDirection::VerticalTbRl,
                        Some("btLr") | Some("lrTbV") => TextDirection::VerticalBtLr,
                        _ => TextDirection::Horizontal,
                    };
                }
                b"shd" if !in_tc_borders => {
                    if let Some(fill) = attr_str(e, b"fill")
                        && !fill.eq_ignore_ascii_case("auto")
                    {
                        cell.shading_fill = Some(fill);
                    }
                }
                b"top" if in_tc_borders => cell.borders.top = Some(parse_border_spec(e)),
                b"bottom" if in_tc_borders => cell.borders.bottom = Some(parse_border_spec(e)),
                b"left" | b"start" if in_tc_borders => {
                    cell.borders.left = Some(parse_border_spec(e));
                }
                b"right" | b"end" if in_tc_borders => {
                    cell.borders.right = Some(parse_border_spec(e));
                }
                b"tl2br" if in_tc_borders => cell.borders.tl2br = Some(parse_border_spec(e)),
                b"tr2bl" if in_tc_borders => cell.borders.tr2bl = Some(parse_border_spec(e)),
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"tcBorders" => in_tc_borders = false,
                b"tc" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    cell
}

/// Decode `<w:sym w:font="..." w:char="..."/>` symbol runs (Wingdings / Wingdings 2 / Webdings / Symbol)
/// into standard Unicode glyphs so checkboxes (`☐`, `☑`, `☒`), ticks (`✓`, `✗`), and bullets render
/// identically without proprietary Windows symbol fonts.
fn decode_ooxml_sym(font: Option<&str>, char_hex: Option<&str>) -> Option<char> {
    let raw = char_hex?.trim();
    let code = u32::from_str_radix(raw, 16).ok()?;
    let low = (code & 0xFF) as u8;
    let font_low = font.unwrap_or("").to_ascii_lowercase();
    if font_low.contains("wingdings 2") {
        let mapped = match low {
            0x50 => '✓',
            0x51 => '✗',
            0x52 => '☑',
            0x53 => '☒',
            0xA3 => '☐',
            0x97 => '●',
            0x98 => '○',
            _ => return char::from_u32(code).filter(|c| !(0xF000..=0xF0FF).contains(&(*c as u32))),
        };
        return Some(mapped);
    }
    if font_low.contains("wingdings") {
        let mapped = match low {
            0x6C => '●',
            0x6D => '○',
            0x6E => '■',
            0x6F | 0x70 | 0xA8 => '☐',
            0x71 => '❏',
            0x72 => '❐',
            0x75 | 0x76 => '❖',
            0x77 => '◆',
            0xA7 => '▪',
            0xD8 => '➢',
            0xE0 | 0xE8 => '➔',
            0xFB => '✗',
            0xFC => '✓',
            0xFD => '☒',
            0xFE => '☑',
            0xFF => '☑',
            _ => return char::from_u32(code).filter(|c| !(0xF000..=0xF0FF).contains(&(*c as u32))),
        };
        return Some(mapped);
    }
    if font_low.contains("symbol") {
        let mapped = match low {
            0xB7 => '•',
            0xAE => '→',
            0xAC => '←',
            0xB1 => '±',
            0xB4 => '×',
            0xB8 => '÷',
            0xA3 => '≤',
            0xB3 => '≥',
            0xB9 => '≠',
            0xBB => '≈',
            0x61 => 'α',
            0x62 => 'β',
            0x67 => 'γ',
            0x64 => 'δ',
            0x70 => 'π',
            0x53 => 'Σ',
            0x57 => 'Ω',
            _ => return char::from_u32(code).filter(|c| !(0xF000..=0xF0FF).contains(&(*c as u32))),
        };
        return Some(mapped);
    }
    char::from_u32(code)
}

fn parse_omath_container(r: &mut Reader<&[u8]>, end_tag: &[u8]) -> Option<OmmlNode> {
    let mut out = None;
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"oMath" => {
                out = Some(parse_omml_children(r, b"oMath"));
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == end_tag => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_omml_children(r: &mut Reader<&[u8]>, end_tag: &[u8]) -> OmmlNode {
    let mut nodes = Vec::new();
    let mut buf = Vec::new();
    let mut in_mt = false;
    let mut acc = String::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"t" => {
                    in_mt = true;
                    acc.clear();
                }
                b"f" => nodes.push(parse_omml_frac(r)),
                b"rad" => nodes.push(parse_omml_rad(r)),
                b"sSup" => nodes.push(parse_omml_sup(r)),
                b"sSub" => nodes.push(parse_omml_sub(r)),
                b"sSubSup" => nodes.push(parse_omml_sub_sup(r)),
                b"nary" => nodes.push(parse_omml_nary(r)),
                b"d" => nodes.push(parse_omml_delim(r)),
                b"m" => nodes.push(parse_omml_matrix(r)),
                b"eqArr" => nodes.push(parse_omml_eq_arr(r)),
                b"acc" => nodes.push(parse_omml_acc(r)),
                b"bar" => nodes.push(parse_omml_bar(r)),
                b"func" => nodes.push(parse_omml_func(r)),
                b"limLow" => nodes.push(parse_omml_lim(r, b"limLow", false)),
                b"limUpp" => nodes.push(parse_omml_lim(r, b"limUpp", true)),
                b"sPre" => nodes.push(parse_omml_pre(r)),
                b"groupChr" => nodes.push(parse_omml_group_chr(r)),
                b"borderBox" => nodes.push(parse_omml_border_box(r)),
                _ => {}
            },
            Event::Text(ref t) if in_mt => {
                if let Ok(s) = t.xml_content() {
                    acc.push_str(&s);
                }
            }
            Event::GeneralRef(ref g) if in_mt => {
                acc.push_str(&decode_general_ref(g));
            }
            Event::End(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                if ln == b"t" {
                    in_mt = false;
                    if !acc.is_empty() {
                        nodes.push(OmmlNode::Run(std::mem::take(&mut acc)));
                    }
                } else if ln == end_tag {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if nodes.len() == 1 {
        nodes.remove(0)
    } else {
        OmmlNode::Row(nodes)
    }
}

fn parse_omml_frac(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut num = OmmlNode::Row(Vec::new());
    let mut den = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"num" => num = parse_omml_children(r, b"num"),
                b"den" => den = parse_omml_children(r, b"den"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"f" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Frac {
        num: Box::new(num),
        den: Box::new(den),
    }
}

fn parse_omml_rad(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut deg = None;
    let mut base = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"deg" => deg = Some(Box::new(parse_omml_children(r, b"deg"))),
                b"e" => base = parse_omml_children(r, b"e"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"rad" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Rad {
        deg,
        base: Box::new(base),
    }
}

fn parse_omml_sup(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut base = OmmlNode::Row(Vec::new());
    let mut sup = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"e" => base = parse_omml_children(r, b"e"),
                b"sup" => sup = parse_omml_children(r, b"sup"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"sSup" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Sup {
        base: Box::new(base),
        sup: Box::new(sup),
    }
}

fn parse_omml_sub(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut base = OmmlNode::Row(Vec::new());
    let mut sub = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"e" => base = parse_omml_children(r, b"e"),
                b"sub" => sub = parse_omml_children(r, b"sub"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"sSub" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Sub {
        base: Box::new(base),
        sub: Box::new(sub),
    }
}

fn parse_omml_nary(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut op = "∫".to_string();
    let mut sub = None;
    let mut sup = None;
    let mut base = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) if local_name(e.name().as_ref()) == b"chr" => {
                if let Some(v) = attr_str(e, b"val") {
                    op = v;
                }
            }
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"sub" => sub = Some(Box::new(parse_omml_children(r, b"sub"))),
                b"sup" => sup = Some(Box::new(parse_omml_children(r, b"sup"))),
                b"e" => base = parse_omml_children(r, b"e"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"nary" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Nary {
        op,
        sub,
        sup,
        base: Box::new(base),
    }
}

fn parse_omml_delim(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut beg = "(".to_string();
    let mut end = ")".to_string();
    let mut sep = "|".to_string();
    let mut items = Vec::new();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e)
                if matches!(
                    local_name(e.name().as_ref()),
                    b"begChr" | b"endChr" | b"sepChr"
                ) =>
            {
                match local_name(e.name().as_ref()) {
                    b"begChr" => beg = attr_str(e, b"val").unwrap_or_else(|| "(".to_string()),
                    b"endChr" => end = attr_str(e, b"val").unwrap_or_else(|| ")".to_string()),
                    b"sepChr" => sep = attr_str(e, b"val").unwrap_or_else(|| "|".to_string()),
                    _ => {}
                }
            }
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"e" => {
                if !items.is_empty() && !sep.is_empty() {
                    items.push(OmmlNode::Run(sep.clone()));
                }
                items.push(parse_omml_children(r, b"e"));
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"d" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    let inner = if items.len() == 1 {
        items.remove(0)
    } else {
        OmmlNode::Row(items)
    };
    OmmlNode::Delim {
        beg,
        end,
        inner: Box::new(inner),
    }
}

fn parse_omml_sub_sup(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut base = OmmlNode::Row(Vec::new());
    let mut sub = OmmlNode::Row(Vec::new());
    let mut sup = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"e" => base = parse_omml_children(r, b"e"),
                b"sub" => sub = parse_omml_children(r, b"sub"),
                b"sup" => sup = parse_omml_children(r, b"sup"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"sSubSup" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Sup {
        base: Box::new(OmmlNode::Sub {
            base: Box::new(base),
            sub: Box::new(sub),
        }),
        sup: Box::new(sup),
    }
}

fn parse_omml_acc(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut chr = "\u{0302}".to_string();
    let mut base = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e)
                if local_name(e.name().as_ref()) == b"chr" =>
            {
                if let Some(v) = attr_str(e, b"val")
                    && !v.is_empty()
                {
                    chr = v;
                }
            }
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"e" => {
                base = parse_omml_children(r, b"e");
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"acc" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Acc {
        chr,
        base: Box::new(base),
    }
}

fn parse_omml_bar(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut top = true;
    let mut base = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e)
                if local_name(e.name().as_ref()) == b"pos" =>
            {
                if let Some(v) = attr_str(e, b"val") {
                    top = !v.eq_ignore_ascii_case("bot");
                }
            }
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"e" => {
                base = parse_omml_children(r, b"e");
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"bar" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Bar {
        top,
        base: Box::new(base),
    }
}

fn parse_omml_func(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut name = OmmlNode::Row(Vec::new());
    let mut arg = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"fName" => name = parse_omml_children(r, b"fName"),
                b"e" => arg = parse_omml_children(r, b"e"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"func" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Func {
        name: Box::new(name),
        arg: Box::new(arg),
    }
}

fn parse_omml_lim(r: &mut Reader<&[u8]>, end_tag: &[u8], is_upper: bool) -> OmmlNode {
    let mut base = OmmlNode::Row(Vec::new());
    let mut lim = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"e" => base = parse_omml_children(r, b"e"),
                b"lim" => lim = parse_omml_children(r, b"lim"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == end_tag => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Lim {
        is_upper,
        base: Box::new(base),
        lim: Box::new(lim),
    }
}

fn parse_omml_pre(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut sub = None;
    let mut sup = None;
    let mut base = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"sub" => {
                    let node = parse_omml_children(r, b"sub");
                    if !matches!(node, OmmlNode::Row(ref v) if v.is_empty()) {
                        sub = Some(Box::new(node));
                    }
                }
                b"sup" => {
                    let node = parse_omml_children(r, b"sup");
                    if !matches!(node, OmmlNode::Row(ref v) if v.is_empty()) {
                        sup = Some(Box::new(node));
                    }
                }
                b"e" => base = parse_omml_children(r, b"e"),
                _ => {}
            },
            Event::End(ref e) if local_name(e.name().as_ref()) == b"sPre" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::PreSubSup {
        sub,
        sup,
        base: Box::new(base),
    }
}

fn parse_omml_group_chr(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut chr: Option<String> = None;
    let mut pos_top = false;
    let mut base = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e)
                if matches!(local_name(e.name().as_ref()), b"chr" | b"pos") =>
            {
                match local_name(e.name().as_ref()) {
                    b"chr" => {
                        if let Some(v) = attr_str(e, b"val")
                            && !v.is_empty()
                        {
                            chr = Some(v);
                        }
                    }
                    b"pos" => {
                        if let Some(v) = attr_str(e, b"val") {
                            pos_top = v.eq_ignore_ascii_case("top");
                        }
                    }
                    _ => {}
                }
            }
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"e" => {
                base = parse_omml_children(r, b"e");
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"groupChr" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    let resolved_chr = chr.unwrap_or_else(|| {
        if pos_top {
            "\u{23DE}".to_string()
        } else {
            "\u{23DF}".to_string()
        }
    });
    OmmlNode::GroupChr {
        chr: resolved_chr,
        pos_top,
        base: Box::new(base),
    }
}

fn parse_omml_border_box(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut hide_top = false;
    let mut hide_bot = false;
    let mut hide_left = false;
    let mut hide_right = false;
    let mut base = OmmlNode::Row(Vec::new());
    let mut buf = Vec::new();
    let is_truthy = |v: Option<String>| -> bool {
        v.is_none_or(|s| !matches!(s.to_ascii_lowercase().as_str(), "0" | "false" | "off"))
    };
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(ref e) | Event::Start(ref e)
                if matches!(
                    local_name(e.name().as_ref()),
                    b"hideTop" | b"hideBot" | b"hideLeft" | b"hideRight"
                ) =>
            {
                let v = is_truthy(attr_str(e, b"val"));
                match local_name(e.name().as_ref()) {
                    b"hideTop" => hide_top = v,
                    b"hideBot" => hide_bot = v,
                    b"hideLeft" => hide_left = v,
                    b"hideRight" => hide_right = v,
                    _ => {}
                }
            }
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"e" => {
                base = parse_omml_children(r, b"e");
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"borderBox" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::BorderBox {
        base: Box::new(base),
        hide_top,
        hide_bot,
        hide_left,
        hide_right,
    }
}

fn parse_math_col_align(val: &str) -> MathColAlign {
    match val {
        "left" => MathColAlign::Left,
        "right" => MathColAlign::Right,
        _ => MathColAlign::Center,
    }
}

fn parse_omml_matrix(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut rows = Vec::new();
    let mut cur_row = Vec::new();
    let mut col_aligns = Vec::new();
    let mut in_mc_pr = false;
    let mut cur_mc_count: usize = 1;
    let mut cur_mc_align = MathColAlign::Center;
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"mcPr" => {
                    in_mc_pr = true;
                    cur_mc_count = 1;
                    cur_mc_align = MathColAlign::Center;
                }
                b"count" if in_mc_pr => {
                    if let Some(v) = attr_str(e, b"val").and_then(|s| s.parse::<usize>().ok()) {
                        cur_mc_count = v.clamp(1, 64);
                    }
                }
                b"mcJc" if in_mc_pr => {
                    if let Some(v) = attr_str(e, b"val") {
                        cur_mc_align = parse_math_col_align(&v);
                    }
                }
                b"mr" => cur_row.clear(),
                b"e" => cur_row.push(parse_omml_children(r, b"e")),
                _ => {}
            },
            Event::Empty(ref e) if in_mc_pr => match local_name(e.name().as_ref()) {
                b"count" => {
                    if let Some(v) = attr_str(e, b"val").and_then(|s| s.parse::<usize>().ok()) {
                        cur_mc_count = v.clamp(1, 64);
                    }
                }
                b"mcJc" => {
                    if let Some(v) = attr_str(e, b"val") {
                        cur_mc_align = parse_math_col_align(&v);
                    }
                }
                _ => {}
            },
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"mcPr" => {
                    in_mc_pr = false;
                    for _ in 0..cur_mc_count {
                        col_aligns.push(cur_mc_align);
                    }
                }
                b"mr" => rows.push(std::mem::take(&mut cur_row)),
                b"m" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Matrix { rows, col_aligns }
}

fn parse_omml_eq_arr(r: &mut Reader<&[u8]>) -> OmmlNode {
    let mut rows = Vec::new();
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) if local_name(e.name().as_ref()) == b"e" => {
                rows.push(vec![parse_omml_children(r, b"e")]);
            }
            Event::End(ref e) if local_name(e.name().as_ref()) == b"eqArr" => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    OmmlNode::Matrix {
        rows,
        col_aligns: vec![MathColAlign::Left],
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn build_docx_zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in parts {
                zw.start_file(*name, opts).expect("start file");
                zw.write_all(data).expect("write data");
            }
            zw.finish().expect("finish zip");
        }
        cursor.into_inner()
    }

    #[test]
    fn parse_fields_bookmarks_and_core_props() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:bookmarkStart w:id="0" w:name="sec_intro"/>
      <w:r><w:t>Introduction</w:t></w:r>
      <w:bookmarkEnd w:id="0"/>
    </w:p>
    <w:p>
      <w:fldSimple w:instr=" TITLE "><w:r><w:t>CachedTitle</w:t></w:r></w:fldSimple>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText> SEQ Figure </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>1</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;

        let core_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
                   xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:title>Quarterly Report</dc:title>
  <dc:creator>Alice Zhang</dc:creator>
</cp:coreProperties>"#;

        let bytes = build_docx_zip(&[
            ("word/document.xml", doc_xml.as_bytes()),
            ("docProps/core.xml", core_xml.as_bytes()),
        ]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx");
        assert_eq!(doc.core_props.title.as_deref(), Some("Quarterly Report"));
        assert_eq!(doc.core_props.creator.as_deref(), Some("Alice Zhang"));

        let blocks = &doc.sections[0].blocks;
        assert_eq!(blocks.len(), 2);
        let Block::Paragraph(p0) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(p0.bookmarks, vec!["sec_intro".to_string()]);

        let Block::Paragraph(p1) = &blocks[1] else {
            panic!("expected paragraph");
        };
        let fields: Vec<(&str, &str)> = p1
            .items
            .iter()
            .filter_map(|it| match it {
                ParaItem::Run(Run {
                    content:
                        RunContent::Field {
                            instruction,
                            cached_text,
                        },
                    ..
                }) => Some((instruction.as_str(), cached_text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(fields, vec![("TITLE", "CachedTitle"), ("SEQ Figure", "1")]);
    }

    #[test]
    fn parse_vml_pict_drawingml_textbox_and_wrap_tight_polygon() {
        let doc_xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:v="urn:schemas-microsoft-com:vml"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"
            xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
  <w:body>
    <w:p>
      <w:r>
        <w:pict>
          <v:roundrect style="position:absolute;margin-left:10pt;margin-top:20pt;width:120pt;height:60pt"
                       fillcolor="#FFEB3B" strokecolor="#1565C0" strokeweight="1.5pt">
            <v:textbox>
              <w:txbxContent>
                <w:p><w:r><w:t>VML TextBox</w:t></w:r></w:p>
              </w:txbxContent>
            </v:textbox>
          </v:roundrect>
        </w:pict>
      </w:r>
      <w:r>
        <w:drawing>
          <wp:anchor distT="0" distB="0" distL="0" distR="0" behindDoc="0">
            <wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH>
            <wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV>
            <wp:extent cx="1270000" cy="1270000"/>
            <wp:wrapTight wrapText="bothSides">
              <wp:wrapPolygon edited="0">
                <wp:start x="10800" y="0"/>
                <wp:lineTo x="21600" y="10800"/>
                <wp:lineTo x="10800" y="21600"/>
                <wp:lineTo x="0" y="10800"/>
              </wp:wrapPolygon>
            </wp:wrapTight>
            <a:graphic><a:graphicData>
              <pic:pic><pic:blipFill><a:blip r:embed="rIdImg1"/></pic:blipFill></pic:pic>
            </a:graphicData></a:graphic>
          </wp:anchor>
        </w:drawing>
      </w:r>
      <w:r>
        <w:drawing>
          <wp:inline>
            <wp:extent cx="1905000" cy="635000"/>
            <a:graphic><a:graphicData>
              <wps:wsp>
                <wps:spPr>
                  <a:prstGeom prst="rect"/>
                  <a:solidFill><a:srgbClr val="E8F5E9"/></a:solidFill>
                  <a:ln w="12700"><a:solidFill><a:srgbClr val="2E7D32"/></a:solidFill></a:ln>
                </wps:spPr>
                <wps:txbx><w:txbxContent><w:p><w:r><w:t>DML Box</w:t></w:r></w:p></w:txbxContent></wps:txbx>
              </wps:wsp>
            </a:graphicData></a:graphic>
          </wp:inline>
        </w:drawing>
      </w:r>
    </w:p>
  </w:body>
</w:document>"##;

        let bytes = build_docx_zip(&[("word/document.xml", doc_xml.as_bytes())]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx");
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!("expected para");
        };
        let shapes: Vec<&DocxShape> = p
            .items
            .iter()
            .filter_map(|it| match it {
                ParaItem::Run(Run {
                    content: RunContent::Shape(s),
                    ..
                }) => Some(s.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(shapes.len(), 3);

        // 1. VML roundrect + textbox
        assert_eq!(shapes[0].kind, ShapeKind::RoundRect);
        assert!(!shapes[0].inline);
        assert!((shapes[0].width_pt - 120.0).abs() < 0.01);
        assert!((shapes[0].height_pt - 60.0).abs() < 0.01);
        assert_eq!(shapes[0].fill_color.as_deref(), Some("#FFEB3B"));
        assert_eq!(shapes[0].textbox_blocks.len(), 1);

        // 2. DrawingML image with wrapTight polygon
        assert_eq!(shapes[1].wrap, WrapMode::Tight);
        assert_eq!(shapes[1].wrap_polygon.len(), 4);
        assert_eq!(shapes[1].rid.as_deref(), Some("rIdImg1"));

        // 3. DrawingML inline textbox
        assert!(shapes[2].inline);
        assert_eq!(shapes[2].fill_color.as_deref(), Some("E8F5E9"));
        assert_eq!(shapes[2].stroke_color.as_deref(), Some("2E7D32"));
        assert_eq!(shapes[2].textbox_blocks.len(), 1);
    }

    #[test]
    fn parse_nested_table_diagonal_borders_endnotes_revisions_comments() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:tbl>
      <w:tblPr>
        <w:tblBorders>
          <w:top w:val="single" w:sz="4" w:color="000000"/>
          <w:insideH w:val="dashed" w:sz="6" w:color="336699"/>
        </w:tblBorders>
      </w:tblPr>
      <w:tr>
        <w:trPr><w:tblHeader/><w:cantSplit/></w:trPr>
        <w:tc>
          <w:tcPr>
            <w:shd w:val="clear" w:fill="FFF2CC"/>
            <w:tcBorders>
              <w:tl2br w:val="single" w:sz="8" w:color="C00000"/>
              <w:tr2bl w:val="double" w:sz="6" w:color="1F4E79"/>
            </w:tcBorders>
          </w:tcPr>
          <w:p><w:r><w:t>DiagHeader</w:t></w:r></w:p>
          <w:tbl>
            <w:tr><w:tc><w:p><w:r><w:t>InnerCell</w:t></w:r></w:p></w:tc></w:tr>
          </w:tbl>
        </w:tc>
      </w:tr>
    </w:tbl>
    <w:p>
      <w:commentRangeStart w:id="7"/>
      <w:r><w:t>Base </w:t></w:r>
      <w:ins w:author="Bob" w:date="2026-01-02"><w:r><w:t>Added</w:t></w:r></w:ins>
      <w:del w:author="Bob" w:date="2026-01-02"><w:r><w:delText>Removed</w:delText></w:r></w:del>
      <w:commentRangeEnd w:id="7"/>
      <w:r><w:endnoteReference w:id="1"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;

        let endnotes_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:endnote w:id="1"><w:p><w:r><w:t>Endnote reference body.</w:t></w:r></w:p></w:endnote>
</w:endnotes>"#;

        let comments_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:comment w:id="7" w:author="Reviewer" w:initials="RV" w:date="2026-01-03T10:00:00Z">
    <w:p><w:r><w:t>Please verify numbers.</w:t></w:r></w:p>
  </w:comment>
</w:comments>"#;

        let bytes = build_docx_zip(&[
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/endnotes.xml", endnotes_xml.as_bytes()),
            ("word/comments.xml", comments_xml.as_bytes()),
        ]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx");
        assert!(doc.endnotes.contains_key(&1));
        assert_eq!(doc.comments[&7].author, "Reviewer");

        let Block::Table(tbl) = &doc.sections[0].blocks[0] else {
            panic!("expected table");
        };
        assert!(tbl.rows[0].is_header);
        assert!(tbl.rows[0].cant_split);
        let c0 = &tbl.rows[0].cells[0];
        assert_eq!(c0.shading_fill.as_deref(), Some("FFF2CC"));
        assert!(c0.borders.tl2br.is_some());
        assert!(c0.borders.tr2bl.is_some());
        assert!(matches!(c0.blocks[1], Block::Table(_)));

        let Block::Paragraph(p1) = &doc.sections[0].blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(p1.items.iter().any(|i| matches!(
            i,
            ParaItem::Run(Run {
                content: RunContent::Revision {
                    kind: RevisionKind::Insert,
                    text,
                    ..
                },
                ..
            }) if text == "Added"
        )));
        assert!(p1.items.iter().any(|i| matches!(
            i,
            ParaItem::Run(Run {
                content: RunContent::Revision {
                    kind: RevisionKind::Delete,
                    text,
                    ..
                },
                ..
            }) if text == "Removed"
        )));
        assert!(p1.items.iter().any(|i| matches!(
            i,
            ParaItem::Run(Run {
                content: RunContent::EndnoteRef(1),
                ..
            })
        )));
    }

    #[test]
    fn parse_general_ref_entities_in_docx_text_and_core_props() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>R&amp;D &lt;2026&gt; &quot;OK&quot; &apos;s &#x2022; &#169;</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
        let core_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
                   xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:title>Q1 &amp; Q2 Report</dc:title>
</cp:coreProperties>"#;
        let bytes = build_docx_zip(&[
            ("word/document.xml", doc_xml.as_bytes()),
            ("docProps/core.xml", core_xml.as_bytes()),
        ]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx entities");
        assert_eq!(doc.core_props.title.as_deref(), Some("Q1 & Q2 Report"));
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!("expected paragraph");
        };
        let txt: String = p
            .items
            .iter()
            .filter_map(|it| match it {
                ParaItem::Run(Run {
                    content: RunContent::Text(s),
                    ..
                }) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(txt, "R&D <2026> \"OK\" 's \u{2022} \u{00A9}");
    }

    #[test]
    fn parse_character_spacing_control_and_xml_space_trimming() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:t> Trimmed </w:t></w:r>
      <w:r><w:t xml:space="preserve"> Kept </w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        let settings_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:characterSpacingControl w:val="compressPunctuation"/>
</w:settings>"#;
        let bytes = build_docx_zip(&[
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/settings.xml", settings_xml.as_bytes()),
        ]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx settings");
        assert_eq!(character_spacing_control(&doc), Some("compressPunctuation"));
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!("expected paragraph");
        };
        let parts: Vec<&str> = p
            .items
            .iter()
            .filter_map(|it| match it {
                ParaItem::Run(Run {
                    content: RunContent::Text(s),
                    ..
                }) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(parts, vec!["Trimmed", " Kept "]);
    }

    #[test]
    fn parse_hyperlink_sdt_smarttag_pbdr_shd_pgborders_and_ruby() {
        let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="CalloutBox">
    <w:pPr>
      <w:pBdr>
        <w:left w:val="single" w:sz="24" w:space="8" w:color="4F81BD"/>
      </w:pBdr>
      <w:shd w:val="clear" w:color="auto" w:fill="EAF2FA"/>
    </w:pPr>
  </w:style>
</w:styles>"#;

        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p>
      <w:pPr>
        <w:pStyle w:val="CalloutBox"/>
        <w:pBdr>
          <w:bottom w:val="single" w:sz="24" w:space="6" w:color="FF0000"/>
        </w:pBdr>
      </w:pPr>
      <w:r><w:t xml:space="preserve">Visit </w:t></w:r>
      <w:hyperlink r:id="rId1">
        <w:r>
          <w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr>
          <w:t>https://example.com</w:t>
        </w:r>
      </w:hyperlink>
      <w:sdt>
        <w:sdtPr><w:alias w:val="FieldAlias"/><w:rPr><w:b/></w:rPr></w:sdtPr>
        <w:sdtContent>
          <w:r><w:t xml:space="preserve"> SDTText</w:t></w:r>
        </w:sdtContent>
      </w:sdt>
      <w:smartTag w:element="date">
        <w:smartTagPr><w:attr w:name="k" w:val="v"/></w:smartTagPr>
        <w:r><w:t xml:space="preserve"> 2026</w:t></w:r>
      </w:smartTag>
    </w:p>
    <w:sdt>
      <w:sdtPr><w:alias w:val="BlockControl"/></w:sdtPr>
      <w:sdtContent>
        <w:p>
          <w:r><w:t>前缀</w:t></w:r>
          <w:ruby>
            <w:rubyPr>
              <w:rubyAlign w:val="distributeSpace"/>
              <w:hps w:val="12"/>
              <w:hpsRaise w:val="22"/>
              <w:hpsBaseText w:val="24"/>
            </w:rubyPr>
            <w:rt><w:r><w:rPr><w:rFonts w:ascii="Arial"/><w:sz w:val="12"/></w:rPr><w:t>hé tóng</w:t></w:r></w:rt>
            <w:rubyBase><w:r><w:rPr><w:rFonts w:eastAsia="宋体"/><w:sz w:val="24"/></w:rPr><w:t>合同</w:t></w:r></w:rubyBase>
          </w:ruby>
          <w:r><w:t>后缀</w:t></w:r>
        </w:p>
      </w:sdtContent>
    </w:sdt>
    <w:tbl>
      <w:tr>
        <w:trPr><w:trHeight w:val="720"/></w:trPr>
        <w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgBorders w:offsetFrom="page">
        <w:top w:val="double" w:sz="12" w:space="24" w:color="1F497D"/>
        <w:left w:val="double" w:sz="12" w:space="24" w:color="1F497D"/>
        <w:bottom w:val="double" w:sz="12" w:space="24" w:color="1F497D"/>
        <w:right w:val="double" w:sz="12" w:space="24" w:color="1F497D"/>
      </w:pgBorders>
    </w:sectPr>
  </w:body>
</w:document>"#;

        let bytes = build_docx_zip(&[
            ("word/styles.xml", styles_xml.as_bytes()),
            ("word/document.xml", doc_xml.as_bytes()),
        ]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx");
        let sec = &doc.sections[0];

        // 1. Page borders parsed with offsetFrom="page", double style, space=24, sz=12 (1.5pt)
        let pg_bdr = sec
            .props
            .page_borders
            .as_ref()
            .expect("expected page_borders");
        assert_eq!(pg_bdr.offset_from, PageBorderOffsetFrom::Page);
        let top = pg_bdr.top.as_ref().expect("top page border");
        assert_eq!(top.style, BorderStyle::Double);
        assert!((top.width_pt - 1.5).abs() < 1e-6);
        assert!((top.space_pt - 24.0).abs() < 1e-6);
        assert_eq!(top.color.as_deref(), Some("1F497D"));

        // 2. Paragraph 0: hyperlink + sdt + smartTag runs preserved, style-inherited pBdr + shd merged
        let Block::Paragraph(p0) = &sec.blocks[0] else {
            panic!("expected paragraph 0");
        };
        let resolved_p0 = resolve_paragraph_props(&doc, &p0.ppr);
        assert_eq!(resolved_p0.shading_fill.as_deref(), Some("EAF2FA"));
        let left_b = resolved_p0.borders.left.as_ref().expect("inherited left");
        assert!((left_b.width_pt - 3.0).abs() < 1e-6);
        assert!((left_b.space_pt - 8.0).abs() < 1e-6);
        assert_eq!(left_b.color.as_deref(), Some("4F81BD"));
        let bot_b = resolved_p0.borders.bottom.as_ref().expect("direct bottom");
        assert!((bot_b.width_pt - 3.0).abs() < 1e-6);
        assert!((bot_b.space_pt - 6.0).abs() < 1e-6);
        assert_eq!(bot_b.color.as_deref(), Some("FF0000"));

        let texts0: Vec<&str> = p0
            .items
            .iter()
            .filter_map(|it| match it {
                ParaItem::Run(Run {
                    content: RunContent::Text(s),
                    ..
                }) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts0,
            vec!["Visit ", "https://example.com", " SDTText", " 2026"]
        );
        // Hyperlink run preserved its color & underline
        let ParaItem::Run(link_run) = &p0.items[1] else {
            panic!("expected hyperlink run");
        };
        assert_eq!(link_run.rpr.color.as_deref(), Some("0563C1"));
        assert_eq!(link_run.rpr.underline.as_deref(), Some("single"));

        // 3. Block-level SDT paragraph + Ruby annotation (base in flow, rt in rubies)
        let Block::Paragraph(p1) = &sec.blocks[1] else {
            panic!("expected paragraph 1 inside block SDT");
        };
        let texts1: String = p1
            .items
            .iter()
            .filter_map(|it| match it {
                ParaItem::Run(Run {
                    content: RunContent::Text(s),
                    ..
                }) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts1, "前缀合同后缀");
        assert_eq!(p1.rubies.len(), 1);
        assert_eq!(p1.rubies[0].base_text, "合同");
        assert_eq!(p1.rubies[0].ruby_text, "hé tóng");
        assert_eq!(p1.rubies[0].hps_half_pt, 12);
        assert_eq!(p1.rubies[0].hps_raise_half_pt, 22);
        assert_eq!(p1.rubies[0].rt_font.as_deref(), Some("Arial"));

        // 4. trHeight without hRule defaults to AtLeast when val > 0
        let Block::Table(tbl) = &sec.blocks[2] else {
            panic!("expected table");
        };
        assert_eq!(tbl.rows[0].height_twips, Some(720));
        assert_eq!(tbl.rows[0].height_rule, LineSpacingRule::AtLeast);
    }

    #[test]
    fn parse_non_empty_blip_with_extlst_and_src_rect() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
  <w:body>
    <w:p>
      <w:r>
        <w:drawing>
          <wp:inline>
            <wp:extent cx="3810000" cy="2540000"/>
            <a:graphic><a:graphicData>
              <pic:pic>
                <pic:blipFill>
                  <a:blip r:embed="rIdAerial">
                    <a:extLst><a:ext uri="{28A0092B-C50C-407E-A947-70E740481C1C}"/></a:extLst>
                  </a:blip>
                  <a:srcRect l="10000"></a:srcRect>
                </pic:blipFill>
              </pic:pic>
            </a:graphicData></a:graphic>
          </wp:inline>
        </w:drawing>
      </w:r>
    </w:p>
  </w:body>
</w:document>"#;
        let bytes = build_docx_zip(&[("word/document.xml", doc_xml.as_bytes())]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx");
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!("expected paragraph");
        };
        let drawing = p
            .items
            .iter()
            .find_map(|it| match it {
                ParaItem::Run(Run {
                    content: RunContent::Drawing(d),
                    ..
                }) => Some(d),
                _ => None,
            })
            .expect("expected simple drawing with embedded blip");
        assert_eq!(drawing.rid.as_deref(), Some("rIdAerial"));
        assert!((drawing.crop_left - 0.1).abs() < 1e-6);
    }

    #[test]
    fn parses_wingdings_sym_title_pg_table_style_jc_valign_and_localized_header_name() {
        let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="a3">
    <w:name w:val="header"/>
    <w:pPr>
      <w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>
    </w:pPr>
  </w:style>
  <w:style w:type="table" w:styleId="TableGridCustom">
    <w:name w:val="Table Grid"/>
    <w:tblPr>
      <w:tblBorders>
        <w:top w:val="single" w:sz="4" w:color="333333"/>
        <w:bottom w:val="single" w:sz="4" w:color="333333"/>
      </w:tblBorders>
    </w:tblPr>
  </w:style>
</w:styles>"#;
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Header"/></w:pPr>
      <w:r><w:sym w:font="Wingdings" w:char="F06F"/></w:r>
      <w:r><w:t> 学术学位 </w:t></w:r>
      <w:r><w:sym w:font="Wingdings" w:char="F0FE"/></w:r>
      <w:r><w:t> 专业学位</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tblPr>
        <w:tblStyle w:val="TableGridCustom"/>
        <w:jc w:val="center"/>
      </w:tblPr>
      <w:tblGrid><w:gridCol w:w="1800"/><w:gridCol w:w="3600"/></w:tblGrid>
      <w:tr>
        <w:tc><w:tcPr><w:vAlign w:val="center"/></w:tcPr><w:p><w:r><w:t>姓名</w:t></w:r></w:p></w:tc>
        <w:tc><w:tcPr><w:vAlign w:val="bottom"/></w:tcPr><w:p><w:r><w:t>张三</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
    <w:sectPr>
      <w:headerReference w:type="default" r:id="rIdHdrDef"/>
      <w:headerReference w:type="first" r:id="rIdHdrFirst"/>
      <w:footerReference w:type="default" r:id="rIdFtrDef"/>
      <w:titlePg/>
    </w:sectPr>
  </w:body>
</w:document>"#;
        let bytes = build_docx_zip(&[
            ("word/styles.xml", styles_xml.as_bytes()),
            ("word/document.xml", doc_xml.as_bytes()),
        ]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx");

        // 1. Wingdings <w:sym> decoded to Unicode ☐ / ☑
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!("expected paragraph");
        };
        let joined: String = p
            .items
            .iter()
            .filter_map(|it| match it {
                ParaItem::Run(Run {
                    content: RunContent::Text(t),
                    ..
                }) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert!(joined.contains('☐'), "expected ☐ in {joined}");
        assert!(joined.contains('☑'), "expected ☑ in {joined}");

        // 2. Style name fallback: <w:pStyle w:val="Header"/> matches styleId="a3" (name="header")
        let resolved_ppr = resolve_paragraph_props(&doc, &p.ppr);
        assert!(
            resolved_ppr
                .borders
                .bottom
                .as_ref()
                .is_some_and(BorderEdge::is_visible)
        );

        // 3. Table style, alignment, border_pt == 0.0, and cell vAlign
        let Block::Table(tbl) = &doc.sections[0].blocks[1] else {
            panic!("expected table");
        };
        assert_eq!(tbl.style_id.as_deref(), Some("TableGridCustom"));
        assert_eq!(tbl.align, Alignment::Center);
        assert!((tbl.border_pt - 0.0).abs() < 1e-6);
        assert_eq!(tbl.rows[0].cells[0].valign, CellVAlign::Center);
        assert_eq!(tbl.rows[0].cells[1].valign, CellVAlign::Bottom);
        let style_def = doc
            .styles
            .styles
            .get("TableGridCustom")
            .expect("table style");
        assert!(style_def.tbl_borders.top.is_some());

        // 4. Section titlePg & first header reference
        let sp = &doc.sections[0].props;
        assert!(sp.title_pg);
        assert_eq!(sp.header_rid.as_deref(), Some("rIdHdrDef"));
        assert_eq!(sp.header_first_rid.as_deref(), Some("rIdHdrFirst"));
        assert_eq!(sp.footer_rid.as_deref(), Some("rIdFtrDef"));
    }

    #[test]
    fn parses_pg_num_type_even_odd_headers_and_link_to_previous_inheritance() {
        let settings_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:evenAndOddHeaders/>
</w:settings>"#;
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p>
      <w:pPr>
        <w:sectPr>
          <w:headerReference w:type="default" r:id="rIdHDef1"/>
          <w:headerReference w:type="even" r:id="rIdHEven1"/>
          <w:footerReference w:type="default" r:id="rIdFDef1"/>
          <w:pgNumType w:fmt="upperRoman" w:start="1"/>
        </w:sectPr>
      </w:pPr>
      <w:r><w:t>Section 1</w:t></w:r>
    </w:p>
    <w:p><w:r><w:t>Section 2</w:t></w:r></w:p>
    <w:sectPr>
      <w:type w:val="continuous"/>
      <w:pgNumType w:start="1"/>
    </w:sectPr>
  </w:body>
</w:document>"#;
        let bytes = build_docx_zip(&[
            ("word/settings.xml", settings_xml.as_bytes()),
            ("word/document.xml", doc_xml.as_bytes()),
        ]);
        let doc = parse_docx_bytes(&bytes).expect("parse docx");
        assert!(doc.settings.even_and_odd_headers);
        assert_eq!(doc.sections.len(), 2);

        let s0 = &doc.sections[0].props;
        assert_eq!(s0.pg_num_fmt.as_deref(), Some("upperRoman"));
        assert_eq!(s0.pg_num_start, Some(1));
        assert_eq!(s0.header_rid.as_deref(), Some("rIdHDef1"));
        assert_eq!(s0.header_even_rid.as_deref(), Some("rIdHEven1"));
        assert_eq!(s0.footer_rid.as_deref(), Some("rIdFDef1"));

        // Section 2 omits header/footer refs -> inherits from Section 1 (Link to Previous)
        let s1 = &doc.sections[1].props;
        assert_eq!(s1.sect_type, SectionBreakType::Continuous);
        assert_eq!(s1.pg_num_fmt, None);
        assert_eq!(s1.pg_num_start, Some(1));
        assert_eq!(s1.header_rid.as_deref(), Some("rIdHDef1"));
        assert_eq!(s1.header_even_rid.as_deref(), Some("rIdHEven1"));
        assert_eq!(s1.footer_rid.as_deref(), Some("rIdFDef1"));
    }

    #[test]
    fn parses_embedded_charts_chartex_and_smartart_cached_or_fallback() {
        let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdC1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/>
  <Relationship Id="rIdCx1" Type="http://schemas.microsoft.com/office/2014/relationships/chartEx" Target="charts/chartEx1.xml"/>
  <Relationship Id="rIdD1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="diagrams/data1.xml"/>
  <Relationship Id="rIdDrw1" Type="http://schemas.microsoft.com/office/2007/relationships/diagramDrawing" Target="diagrams/drawing1.xml"/>
  <Relationship Id="rIdD2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="diagrams/data2.xml"/>
</Relationships>"#;

        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
            xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex"
            xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p><w:r><w:drawing><wp:inline><wp:extent cx="4572000" cy="2286000"/>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
        <c:chart r:id="rIdC1"/>
      </a:graphicData></a:graphic>
    </wp:inline></w:drawing></w:r></w:p>
    <w:p><w:r><mc:AlternateContent><mc:Choice Requires="cx1"><w:drawing><wp:inline><wp:extent cx="4572000" cy="2286000"/>
      <a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2014/chartex">
        <cx:chart r:id="rIdCx1"/>
      </a:graphicData></a:graphic>
    </wp:inline></w:drawing></mc:Choice><mc:Fallback><w:t>FallbackSkipped</w:t></mc:Fallback></mc:AlternateContent></w:r></w:p>
    <w:p><w:r><w:drawing><wp:inline><wp:extent cx="4572000" cy="1828800"/>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram">
        <dgm:relIds r:dm="rIdD1"/>
      </a:graphicData></a:graphic>
    </wp:inline></w:drawing></w:r></w:p>
    <w:p><w:r><w:drawing><wp:inline><wp:extent cx="4572000" cy="1828800"/>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram">
        <dgm:relIds r:dm="rIdD2"/>
      </a:graphicData></a:graphic>
    </wp:inline></w:drawing></w:r></w:p>
  </w:body>
</w:document>"#;

        let chart1 =
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"/>"#;
        let chartex1 = r#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex"/>"#;
        let data1 = r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram"><dgm:extLst><dgm:ext><dsp:dataModelExt relId="rIdDrw1"/></dgm:ext></dgm:extLst></dgm:dataModel>"#;
        let drawing1 = r#"<dsp:drawing xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <dsp:spTree>
            <dsp:sp>
              <dsp:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="635000"/></a:xfrm><a:prstGeom prst="roundRect"/><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></dsp:spPr>
              <dsp:txBody><a:p><a:r><a:t>CachedStep</a:t></a:r></a:p></dsp:txBody>
            </dsp:sp>
          </dsp:spTree>
        </dsp:drawing>"#;
        let data2 = r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <dgm:ptLst>
            <dgm:pt modelId="1" type="node"><dgm:t><a:p><a:r><a:t>StepOne</a:t></a:r></a:p></dgm:t></dgm:pt>
            <dgm:pt modelId="2" type="node"><dgm:t><a:p><a:r><a:t>StepTwo</a:t></a:r></a:p></dgm:t></dgm:pt>
          </dgm:ptLst>
        </dgm:dataModel>"#;

        let bytes = build_docx_zip(&[
            ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/charts/chart1.xml", chart1.as_bytes()),
            ("word/charts/chartEx1.xml", chartex1.as_bytes()),
            ("word/diagrams/data1.xml", data1.as_bytes()),
            ("word/diagrams/drawing1.xml", drawing1.as_bytes()),
            ("word/diagrams/data2.xml", data2.as_bytes()),
        ]);

        let doc = parse_docx_bytes(&bytes).expect("parse docx with charts & smartart");
        assert!(doc.chart_xmls.contains_key("rIdC1"));
        assert!(doc.chart_xmls.contains_key("rIdCx1"));
        assert_eq!(doc.smartart_drawings["rIdD1"].len(), 1);
        assert_eq!(doc.smartart_drawings["rIdD1"][0].text, "CachedStep");
        assert_eq!(doc.smartart_drawings["rIdD1"][0].prst, "roundRect");
        // data2 has no cached drawing -> falls back cleanly (either via rels or data2 synthesis)
        assert!(!doc.smartart_drawings["rIdD2"].is_empty());
    }
}
