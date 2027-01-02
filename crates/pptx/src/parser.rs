//! OOXML PPTX ZIP archive & XML parser.
//! Parses presentation.xml, themes, slideMasters, slideLayouts, slides, tables, charts,
//! SmartArt fallback drawings, media assets, transitions, and animations.

use crate::model::{
    AnimationEffect, ArrowEnd, AutoFitMode, Bevel3DEffect, BodyProps, BulletSpec, ChartNode,
    ColorSource, ColorSpec, ColorTransform, ConnectorNode, CustomFormulaCmd, CustomFormulaPath,
    CustomPath, CustomPathCmd, EffectList, GeometrySpec, GlowEffect, GroupNode, MediaKind,
    ParaProps, PictureNode, PlaceholderRef, PptxError, PptxFill, PptxGradStop, PptxLine,
    PresentationDoc, ReflectionEffect, RunProps, ShadowEffect, ShapeNode, ShapeStyleRef, Slide,
    SlideAnimationModel, SlideBackground, SlideElement, SlideLayout, SlideMaster, SmartArtNode,
    SpacingValue, TabStopAlign, TabStopDef, TableCell, TableNode, TablePartStyle, TableRow,
    TableStyleDef, TextAlign, TextAnchor, TextBody, TextParagraph, TextRun, TextStyleLevels,
    TextVert, TextWrap, ThemeData, TileFillProps, Transform2D,
};
use oxpage_model::{
    MathColAlign, OmmlNode, Rgba, SecurityLimits, safe_read_bounded, validate_xml_depth,
    validate_zip_entry_budget,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::Cursor;
use zip::ZipArchive;

// ---------------------------------------------------------------------------
// Lightweight XML DOM Tree (Zero-panic, whitespace-preserving)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct XmlNode {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn attr_exact(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn attr(&self, local: &str) -> Option<&str> {
        if let Some(v) = self.attr_exact(local) {
            return Some(v);
        }
        let suffix = format!(":{local}");
        self.attrs
            .iter()
            .find(|(k, _)| k.ends_with(&suffix))
            .map(|(_, v)| v.as_str())
    }

    fn attr_rel(&self, local: &str) -> Option<&str> {
        let prefixed = format!("r:{local}");
        if let Some(v) = self.attr_exact(&prefixed) {
            return Some(v);
        }
        let suffix = format!(":{local}");
        self.attrs
            .iter()
            .find(|(k, _)| k.ends_with(&suffix))
            .map(|(_, v)| v.as_str())
            .or_else(|| self.attr_exact(local))
    }

    fn attr_i64(&self, local: &str) -> Option<i64> {
        self.attr(local)?.trim().parse::<i64>().ok()
    }

    fn attr_i32(&self, local: &str) -> Option<i32> {
        self.attr(local)?.trim().parse::<i32>().ok()
    }

    fn attr_u32(&self, local: &str) -> Option<u32> {
        self.attr(local)?.trim().parse::<u32>().ok()
    }

    fn attr_usize(&self, local: &str) -> Option<usize> {
        self.attr(local)?.trim().parse::<usize>().ok()
    }

    fn attr_bool(&self, local: &str) -> Option<bool> {
        match self.attr(local)?.trim() {
            "1" | "true" | "t" | "on" => Some(true),
            "0" | "false" | "f" | "off" => Some(false),
            _ => None,
        }
    }

    fn child(&self, tag: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.tag == tag)
    }

    fn children_by<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a XmlNode> {
        self.children.iter().filter(move |c| c.tag == tag)
    }

    fn find_descendant(&self, tag: &str) -> Option<&XmlNode> {
        if self.tag == tag {
            return Some(self);
        }
        for c in &self.children {
            if let Some(found) = c.find_descendant(tag) {
                return Some(found);
            }
        }
        None
    }
}

fn local_name(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    match s.rsplit_once(':') {
        Some((_, r)) => r.to_string(),
        None => s.into_owned(),
    }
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

fn parse_xml_tree(xml: &[u8], limits: &SecurityLimits) -> Result<XmlNode, PptxError> {
    let mut reader = Reader::from_reader(xml);
    // Preserve whitespace inside <a:t> runs!
    reader.config_mut().trim_text(false);

    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                let mut attrs = Vec::new();
                for a in e.attributes().flatten() {
                    let k = String::from_utf8_lossy(a.key.as_ref()).into_owned();
                    let raw = String::from_utf8_lossy(&a.value);
                    let v = match quick_xml::escape::unescape(&raw) {
                        Ok(c) => c.into_owned(),
                        Err(_) => raw.into_owned(),
                    };
                    attrs.push((k, v));
                }
                stack.push(XmlNode {
                    tag,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                });
                validate_xml_depth(stack.len(), limits)
                    .map_err(|e| PptxError::Xml(e.to_string()))?;
            }
            Ok(Event::Empty(e)) => {
                let tag = local_name(e.name().as_ref());
                let mut attrs = Vec::new();
                for a in e.attributes().flatten() {
                    let k = String::from_utf8_lossy(a.key.as_ref()).into_owned();
                    let raw = String::from_utf8_lossy(&a.value);
                    let v = match quick_xml::escape::unescape(&raw) {
                        Ok(c) => c.into_owned(),
                        Err(_) => raw.into_owned(),
                    };
                    attrs.push((k, v));
                }
                let node = XmlNode {
                    tag,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                };
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
            }
            Ok(Event::Text(e)) => {
                if let Some(cur) = stack.last_mut() {
                    let txt = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    cur.text.push_str(&txt);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&decode_general_ref(&e));
                }
            }
            Ok(Event::CData(e)) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&String::from_utf8_lossy(e.as_ref()));
                }
            }
            Ok(Event::End(_)) => {
                if let Some(node) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    } else {
                        root = Some(node);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(PptxError::Xml(e.to_string())),
            _ => {}
        }
        buf.clear();
    }

    root.ok_or_else(|| PptxError::Xml("empty XML document".to_string()))
}

// ---------------------------------------------------------------------------
// ZIP & Relationships Helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct RelEntry {
    target: String,
    rel_type: String,
}

fn normalize_zip_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in normalized.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn resolve_rel_target(base_part: &str, target: &str) -> String {
    if target.starts_with('/') {
        return normalize_zip_path(target);
    }
    let dir = match base_part.rsplit_once('/') {
        Some((d, _)) => d,
        None => "",
    };
    if dir.is_empty() {
        normalize_zip_path(target)
    } else {
        normalize_zip_path(&format!("{dir}/{target}"))
    }
}

fn rels_path_for(part_path: &str) -> String {
    match part_path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part_path}.rels"),
    }
}

fn parse_rels(
    files: &HashMap<String, Vec<u8>>,
    part_path: &str,
    limits: &SecurityLimits,
) -> HashMap<String, RelEntry> {
    let mut map = HashMap::new();
    let rp = rels_path_for(part_path);
    let Some(bytes) = files.get(&rp) else {
        return map;
    };
    let Ok(root) = parse_xml_tree(bytes, limits) else {
        return map;
    };
    for rel in root.children_by("Relationship") {
        if rel.attr("TargetMode") == Some("External") {
            continue;
        }
        if let (Some(id), Some(target)) = (rel.attr("Id"), rel.attr("Target")) {
            let resolved = resolve_rel_target(part_path, target);
            let rel_type = rel.attr("Type").unwrap_or("").to_string();
            map.insert(
                id.to_string(),
                RelEntry {
                    target: resolved,
                    rel_type,
                },
            );
        }
    }
    map
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Parse a PPTX binary archive into a complete `PresentationDoc`.
pub fn parse_pptx_bytes(bytes: &[u8]) -> Result<PresentationDoc, PptxError> {
    parse_pptx_bytes_with_limits(bytes, &SecurityLimits::default())
}

/// Parse a PPTX binary archive with explicit security/resource limits.
pub fn parse_pptx_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<PresentationDoc, PptxError> {
    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor).map_err(|e| PptxError::Zip(e.to_string()))?;

    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut media: HashMap<String, Vec<u8>> = HashMap::new();
    let mut total_uncompressed = 0u64;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| PptxError::Zip(e.to_string()))?;
        total_uncompressed = validate_zip_entry_budget(
            entry.name(),
            entry.compressed_size(),
            entry.size(),
            i + 1,
            total_uncompressed,
            limits,
        )
        .map_err(|e| PptxError::Zip(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let name = normalize_zip_path(entry.name());
        let data = safe_read_bounded(entry, limits.max_entry_uncompressed_bytes)
            .map_err(|e| PptxError::Zip(e.to_string()))?;
        if name.starts_with("ppt/media/") {
            media.insert(name.clone(), data.clone());
        }
        files.insert(name, data);
    }

    let pres_path = "ppt/presentation.xml";
    let pres_bytes = files
        .get(pres_path)
        .ok_or_else(|| PptxError::MissingPart(pres_path.to_string()))?;
    let pres_root = parse_xml_tree(pres_bytes, limits)?;
    let pres_rels = parse_rels(&files, pres_path, limits);

    let (slide_width_emu, slide_height_emu) = pres_root
        .child("sldSz")
        .map(|n| {
            (
                n.attr_i64("cx").unwrap_or(12_192_000),
                n.attr_i64("cy").unwrap_or(6_858_000),
            )
        })
        .unwrap_or((12_192_000, 6_858_000));

    let default_text_style = pres_root
        .child("defaultTextStyle")
        .map(|n| parse_text_style_levels(n, &pres_rels))
        .unwrap_or_default();

    // Parse ppt/tableStyles.xml (via relationship or standard path)
    let table_styles_path = pres_rels
        .values()
        .find(|e| e.rel_type.contains("/tableStyles"))
        .map(|e| e.target.clone())
        .unwrap_or_else(|| "ppt/tableStyles.xml".to_string());
    let table_styles = files
        .get(&table_styles_path)
        .and_then(|b| parse_xml_tree(b, limits).ok())
        .map(|root| parse_table_styles(&root, &pres_rels))
        .unwrap_or_default();

    // Parse all themes
    let mut themes: HashMap<String, ThemeData> = HashMap::new();
    let mut theme_paths: Vec<String> = files
        .keys()
        .filter(|k| k.starts_with("ppt/theme/") && k.ends_with(".xml"))
        .cloned()
        .collect();
    theme_paths.sort();
    for tp in &theme_paths {
        if let Some(tb) = files.get(tp) {
            let root = parse_xml_tree(tb, limits)?;
            themes.insert(tp.clone(), parse_theme(&root));
        }
    }
    let primary_theme = themes
        .get("ppt/theme/theme1.xml")
        .or_else(|| theme_paths.first().and_then(|k| themes.get(k)))
        .cloned()
        .unwrap_or_default();

    // Parse all slideMasters
    let mut masters: HashMap<String, SlideMaster> = HashMap::new();
    let mut master_paths: Vec<String> = files
        .keys()
        .filter(|k| k.starts_with("ppt/slideMasters/") && k.ends_with(".xml"))
        .cloned()
        .collect();
    master_paths.sort();
    for mp in &master_paths {
        if let Some(mb) = files.get(mp) {
            let root = parse_xml_tree(mb, limits)?;
            let mrels = parse_rels(&files, mp, limits);
            let master = parse_slide_master(mp, &root, &mrels, &files, limits);
            masters.insert(mp.clone(), master);
        }
    }

    // Parse all slideLayouts
    let mut layouts: HashMap<String, SlideLayout> = HashMap::new();
    let mut layout_paths: Vec<String> = files
        .keys()
        .filter(|k| k.starts_with("ppt/slideLayouts/") && k.ends_with(".xml"))
        .cloned()
        .collect();
    layout_paths.sort();
    for lp in &layout_paths {
        if let Some(lb) = files.get(lp) {
            let root = parse_xml_tree(lb, limits)?;
            let lrels = parse_rels(&files, lp, limits);
            let layout = parse_slide_layout(lp, &root, &lrels, &files, limits);
            layouts.insert(lp.clone(), layout);
        }
    }

    // Parse slides in presentation sldIdLst order
    let mut slide_refs: Vec<(u32, String)> = Vec::new();
    if let Some(sld_id_lst) = pres_root.child("sldIdLst") {
        for sld_id in sld_id_lst.children_by("sldId") {
            let sid = sld_id.attr_u32("id").unwrap_or(0);
            if let Some(rid) = sld_id.attr_rel("id")
                && let Some(entry) = pres_rels.get(rid)
            {
                slide_refs.push((sid, entry.target.clone()));
            }
        }
    }

    // Fallback if sldIdLst is absent: scan ppt/slides/slide*.xml sorted naturally
    if slide_refs.is_empty() {
        let mut spaths: Vec<String> = files
            .keys()
            .filter(|k| k.starts_with("ppt/slides/slide") && k.ends_with(".xml"))
            .cloned()
            .collect();
        spaths.sort();
        for (i, sp) in spaths.into_iter().enumerate() {
            slide_refs.push(((256 + i) as u32, sp));
        }
    }

    let mut slides: Vec<Slide> = Vec::with_capacity(slide_refs.len());
    for (idx, (sid, spath)) in slide_refs.into_iter().enumerate() {
        if let Some(sbytes) = files.get(&spath) {
            let sroot = parse_xml_tree(sbytes, limits)?;
            let srels = parse_rels(&files, &spath, limits);
            let slide = parse_slide(idx, sid, &spath, &sroot, &srels, &files, limits);
            slides.push(slide);
        }
    }

    Ok(PresentationDoc {
        slide_width_emu,
        slide_height_emu,
        theme: primary_theme,
        themes,
        default_text_style,
        table_styles,
        masters,
        layouts,
        slides,
        media,
    })
}

// ---------------------------------------------------------------------------
// Table Styles (`ppt/tableStyles.xml`) Parser
// ---------------------------------------------------------------------------

fn parse_table_styles(
    root: &XmlNode,
    rels: &HashMap<String, RelEntry>,
) -> HashMap<String, TableStyleDef> {
    let mut out = HashMap::new();
    for st in root.children_by("tblStyle") {
        let Some(style_id) = st.attr("styleId") else {
            continue;
        };
        let style_name = st.attr("styleName").unwrap_or("").to_string();
        let def = TableStyleDef {
            style_id: style_id.to_string(),
            style_name,
            whole_tbl: st
                .child("wholeTbl")
                .map(|n| parse_table_part_style(n, rels)),
            band1_h: st.child("band1H").map(|n| parse_table_part_style(n, rels)),
            band2_h: st.child("band2H").map(|n| parse_table_part_style(n, rels)),
            band1_v: st.child("band1V").map(|n| parse_table_part_style(n, rels)),
            band2_v: st.child("band2V").map(|n| parse_table_part_style(n, rels)),
            first_col: st
                .child("firstCol")
                .map(|n| parse_table_part_style(n, rels)),
            last_col: st.child("lastCol").map(|n| parse_table_part_style(n, rels)),
            first_row: st
                .child("firstRow")
                .map(|n| parse_table_part_style(n, rels)),
            last_row: st.child("lastRow").map(|n| parse_table_part_style(n, rels)),
            nw_cell: st.child("nwCell").map(|n| parse_table_part_style(n, rels)),
            ne_cell: st.child("neCell").map(|n| parse_table_part_style(n, rels)),
            sw_cell: st.child("swCell").map(|n| parse_table_part_style(n, rels)),
            se_cell: st.child("seCell").map(|n| parse_table_part_style(n, rels)),
        };
        out.insert(style_id.trim().to_ascii_uppercase(), def);
    }
    out
}

fn parse_table_border_edge(edge: &XmlNode, rels: &HashMap<String, RelEntry>) -> Option<PptxLine> {
    if let Some(ln) = edge.child("ln") {
        return Some(parse_line(ln, rels));
    }
    if let Some(ln_ref) = edge.child("lnRef") {
        let idx = ln_ref.attr_u32("idx").unwrap_or(0);
        if idx == 0 {
            return Some(PptxLine {
                fill: Some(PptxFill::NoFill),
                ..PptxLine::default()
            });
        }
        let color = parse_color_in_node(ln_ref)?;
        return Some(PptxLine {
            width_emu: Some(12700),
            fill: Some(PptxFill::Solid(color)),
            ..PptxLine::default()
        });
    }
    None
}

fn parse_table_part_style(node: &XmlNode, rels: &HashMap<String, RelEntry>) -> TablePartStyle {
    let mut part = TablePartStyle::default();
    if let Some(tx) = node.child("tcTxStyle") {
        part.bold = tx.attr_bool("b");
        part.italic = tx.attr_bool("i");
        part.text_color = parse_color_in_node(tx);
    }
    if let Some(tc_style) = node.child("tcStyle") {
        if let Some(fill_node) = tc_style.child("fill") {
            part.fill = parse_fill_in_node(fill_node, rels);
        } else if let Some(fill_ref) = tc_style.child("fillRef") {
            let idx = fill_ref.attr_u32("idx").unwrap_or(0);
            if idx == 0 {
                part.fill = Some(PptxFill::NoFill);
            } else if let Some(c) = parse_color_in_node(fill_ref) {
                part.fill = Some(PptxFill::Solid(c));
            }
        }
        if let Some(bdr) = tc_style.child("tcBdr") {
            part.tc_bdr_l = bdr
                .child("left")
                .and_then(|e| parse_table_border_edge(e, rels));
            part.tc_bdr_r = bdr
                .child("right")
                .and_then(|e| parse_table_border_edge(e, rels));
            part.tc_bdr_t = bdr
                .child("top")
                .and_then(|e| parse_table_border_edge(e, rels));
            part.tc_bdr_b = bdr
                .child("bottom")
                .and_then(|e| parse_table_border_edge(e, rels));
            part.tc_bdr_inside_h = bdr
                .child("insideH")
                .and_then(|e| parse_table_border_edge(e, rels));
            part.tc_bdr_inside_v = bdr
                .child("insideV")
                .and_then(|e| parse_table_border_edge(e, rels));
            part.tc_bdr_tl2br = bdr
                .child("tl2br")
                .and_then(|e| parse_table_border_edge(e, rels));
            part.tc_bdr_bl2tr = bdr
                .child("bl2tr")
                .and_then(|e| parse_table_border_edge(e, rels));
        }
    }
    part
}

// ---------------------------------------------------------------------------
// Theme, Master, Layout, Slide Parsers
// ---------------------------------------------------------------------------

fn parse_theme(root: &XmlNode) -> ThemeData {
    let mut theme = ThemeData::default();
    if let Some(name) = root.attr("name") {
        theme.name = name.to_string();
    }
    let Some(elems) = root.child("themeElements") else {
        return theme;
    };
    if let Some(clr_scheme) = elems.child("clrScheme") {
        for slot in &clr_scheme.children {
            if let Some(c) = slot
                .child("srgbClr")
                .and_then(|n| n.attr("val"))
                .and_then(Rgba::from_hex)
            {
                theme.color_scheme.insert(slot.tag.clone(), c);
            } else if let Some(sys) = slot.child("sysClr") {
                if let Some(c) = sys.attr("lastClr").and_then(Rgba::from_hex) {
                    theme.color_scheme.insert(slot.tag.clone(), c);
                } else if sys.attr("val") == Some("window") {
                    theme.color_scheme.insert(slot.tag.clone(), Rgba::WHITE);
                } else if sys.attr("val") == Some("windowText") {
                    theme.color_scheme.insert(slot.tag.clone(), Rgba::BLACK);
                }
            }
        }
    }
    if let Some(font_scheme) = elems.child("fontScheme") {
        if let Some(maj) = font_scheme.child("majorFont") {
            if let Some(tf) = maj
                .child("latin")
                .and_then(|n| n.attr("typeface"))
                .filter(|s| !s.is_empty())
            {
                theme.major_latin = Some(tf.to_string());
            }
            for f in maj.children_by("font") {
                if let (Some(script), Some(tf)) = (
                    f.attr("script").filter(|s| !s.is_empty()),
                    f.attr("typeface").filter(|s| !s.is_empty()),
                ) {
                    theme
                        .major_script_fonts
                        .insert(script.to_string(), tf.to_string());
                }
            }
            if let Some(tf) = maj
                .child("ea")
                .and_then(|n| n.attr("typeface"))
                .filter(|s| !s.is_empty())
            {
                theme.major_ea = Some(tf.to_string());
            } else if let Some(tf) = theme.major_script_fonts.get("Hans").cloned() {
                theme.major_ea = Some(tf);
            }
        }
        if let Some(min) = font_scheme.child("minorFont") {
            if let Some(tf) = min
                .child("latin")
                .and_then(|n| n.attr("typeface"))
                .filter(|s| !s.is_empty())
            {
                theme.minor_latin = Some(tf.to_string());
            }
            for f in min.children_by("font") {
                if let (Some(script), Some(tf)) = (
                    f.attr("script").filter(|s| !s.is_empty()),
                    f.attr("typeface").filter(|s| !s.is_empty()),
                ) {
                    theme
                        .minor_script_fonts
                        .insert(script.to_string(), tf.to_string());
                }
            }
            if let Some(tf) = min
                .child("ea")
                .and_then(|n| n.attr("typeface"))
                .filter(|s| !s.is_empty())
            {
                theme.minor_ea = Some(tf.to_string());
            } else if let Some(tf) = theme.minor_script_fonts.get("Hans").cloned() {
                theme.minor_ea = Some(tf);
            }
        }
    }
    if let Some(fmt_scheme) = elems.child("fmtScheme") {
        if let Some(ln_lst) = fmt_scheme.child("lnStyleLst") {
            let empty_rels = HashMap::new();
            for ln in ln_lst.children_by("ln") {
                theme.ln_styles.push(parse_line(ln, &empty_rels));
            }
        }
        if let Some(eff_lst) = fmt_scheme.child("effectStyleLst") {
            for eff_style in eff_lst.children_by("effectStyle") {
                theme.effect_styles.push(parse_effects(eff_style));
            }
        }
    }
    theme
}

fn parse_slide_master(
    path: &str,
    root: &XmlNode,
    rels: &HashMap<String, RelEntry>,
    files: &HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
) -> SlideMaster {
    let mut master = SlideMaster {
        path: path.to_string(),
        ..SlideMaster::default()
    };

    for entry in rels.values() {
        if entry.rel_type.contains("/theme") {
            master.theme_path = Some(entry.target.clone());
            break;
        }
    }

    if let Some(cm) = root.child("clrMap") {
        for (k, v) in &cm.attrs {
            let local = k.rsplit_once(':').map(|(_, r)| r).unwrap_or(k.as_str());
            master.color_map.insert(local.to_string(), v.clone());
        }
    }

    if let Some(c_sld) = root.child("cSld") {
        master.background = c_sld.child("bg").map(|b| parse_background(b, rels));
        if let Some(sp_tree) = c_sld.child("spTree") {
            master.shapes = parse_sp_tree(sp_tree, rels, files, limits);
        }
    }

    if let Some(tx_styles) = root.child("txStyles") {
        if let Some(ts) = tx_styles.child("titleStyle") {
            master.title_style = parse_text_style_levels(ts, rels);
        }
        if let Some(bs) = tx_styles.child("bodyStyle") {
            master.body_style = parse_text_style_levels(bs, rels);
        }
        if let Some(os) = tx_styles.child("otherStyle") {
            master.other_style = parse_text_style_levels(os, rels);
        }
    }

    master
}

fn parse_slide_layout(
    path: &str,
    root: &XmlNode,
    rels: &HashMap<String, RelEntry>,
    files: &HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
) -> SlideLayout {
    let mut layout = SlideLayout {
        path: path.to_string(),
        show_master_sp: root.attr_bool("showMasterSp").unwrap_or(true),
        ..SlideLayout::default()
    };

    for entry in rels.values() {
        if entry.rel_type.contains("/slideMaster") {
            layout.master_path = Some(entry.target.clone());
            break;
        }
    }

    if let Some(c_sld) = root.child("cSld") {
        if let Some(n) = c_sld.attr("name") {
            layout.name = n.to_string();
        }
        layout.background = c_sld.child("bg").map(|b| parse_background(b, rels));
        if let Some(sp_tree) = c_sld.child("spTree") {
            layout.shapes = parse_sp_tree(sp_tree, rels, files, limits);
        }
    }

    layout
}

fn parse_slide(
    index: usize,
    slide_id: u32,
    path: &str,
    root: &XmlNode,
    rels: &HashMap<String, RelEntry>,
    files: &HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
) -> Slide {
    let hidden = root.attr_bool("show") == Some(false);
    let show_master_sp = root.attr_bool("showMasterSp").unwrap_or(true);

    let mut layout_path = None;
    for entry in rels.values() {
        if entry.rel_type.contains("/slideLayout") {
            layout_path = Some(entry.target.clone());
            break;
        }
    }

    let mut background = None;
    let mut elements = Vec::new();
    if let Some(c_sld) = root.child("cSld") {
        background = c_sld.child("bg").map(|b| parse_background(b, rels));
        if let Some(sp_tree) = c_sld.child("spTree") {
            elements = parse_sp_tree(sp_tree, rels, files, limits);
        }
    }

    let animation = parse_slide_animation(root);

    Slide {
        index,
        slide_id,
        path: path.to_string(),
        layout_path,
        hidden,
        show_master_sp,
        background,
        elements,
        animation,
    }
}

fn parse_background(bg: &XmlNode, rels: &HashMap<String, RelEntry>) -> SlideBackground {
    let fill = bg.child("bgPr").and_then(|pr| parse_fill_in_node(pr, rels));
    let bg_ref_color = bg.child("bgRef").and_then(parse_color_in_node);
    SlideBackground { fill, bg_ref_color }
}

// ---------------------------------------------------------------------------
// Shape Tree & Element Parsers
// ---------------------------------------------------------------------------

fn parse_sp_tree(
    sp_tree: &XmlNode,
    rels: &HashMap<String, RelEntry>,
    files: &HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
) -> Vec<SlideElement> {
    let mut out = Vec::new();
    for child in &sp_tree.children {
        parse_tree_child(child, rels, files, limits, &mut out);
    }
    out
}

fn parse_tree_child(
    node: &XmlNode,
    rels: &HashMap<String, RelEntry>,
    files: &HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
    out: &mut Vec<SlideElement>,
) {
    match node.tag.as_str() {
        "sp" => out.push(SlideElement::Shape(Box::new(parse_shape_node(node, rels)))),
        "cxnSp" => out.push(SlideElement::Connector(Box::new(parse_connector_node(
            node, rels,
        )))),
        "pic" => {
            if let Some(pic) = parse_picture_node(node, rels) {
                out.push(SlideElement::Picture(Box::new(pic)));
            }
        }
        "grpSp" => out.push(SlideElement::Group(Box::new(parse_group_node(
            node, rels, files, limits,
        )))),
        "graphicFrame" => {
            if let Some(el) = parse_graphic_frame(node, rels, files, limits) {
                out.push(el);
            }
        }
        "AlternateContent" => {
            // Try matching mc:Choice branches only when their `Requires` prefixes are not
            // known-unsupported (e.g. legacy VML `v`); always fall back to mc:Fallback whenever
            // Choice yields zero supported elements.
            let before = out.len();
            for choice in node.children_by("Choice") {
                if is_mc_choice_supported(choice.attr("Requires")) {
                    for c in &choice.children {
                        parse_tree_child(c, rels, files, limits, out);
                    }
                    if out.len() > before {
                        break;
                    }
                }
            }
            if out.len() == before
                && let Some(fallback) = node.child("Fallback")
            {
                for c in &fallback.children {
                    parse_tree_child(c, rels, files, limits, out);
                }
            }
        }
        _ => {}
    }
}

/// Returns `false` when an `mc:Choice` `Requires` attribute explicitly depends on a namespace
/// that cannot be rendered directly in the PPTX shape tree (such as VML `v`), forcing fallback
/// to `mc:Fallback` when available.
fn is_mc_choice_supported(requires: Option<&str>) -> bool {
    let Some(req) = requires else {
        return true;
    };
    !req.split_whitespace()
        .any(|prefix| prefix.eq_ignore_ascii_case("v"))
}

fn parse_nv_common(nv: Option<&XmlNode>) -> (String, String, Option<PlaceholderRef>, bool) {
    let Some(nv) = nv else {
        return (String::new(), String::new(), None, false);
    };
    let c_nv = nv.child("cNvPr");
    let id = c_nv.and_then(|n| n.attr("id")).unwrap_or("").to_string();
    let name = c_nv.and_then(|n| n.attr("name")).unwrap_or("").to_string();
    let hidden = c_nv.and_then(|n| n.attr_bool("hidden")).unwrap_or(false);
    let ph = nv
        .child("nvPr")
        .and_then(|p| p.child("ph"))
        .map(|ph_node| PlaceholderRef {
            ph_type: ph_node.attr("type").map(String::from),
            idx: ph_node.attr_u32("idx"),
        });
    (id, name, ph, hidden)
}

fn parse_shape_node(node: &XmlNode, rels: &HashMap<String, RelEntry>) -> ShapeNode {
    let (id, name, placeholder, hidden) = parse_nv_common(node.child("nvSpPr"));
    let sp_pr = node.child("spPr");

    let xfrm = sp_pr
        .and_then(|p| p.child("xfrm"))
        .map(parse_xfrm)
        .unwrap_or_default();
    let geometry = sp_pr.and_then(parse_geometry);
    let fill = sp_pr.and_then(|p| parse_fill_in_node(p, rels));
    let line = sp_pr
        .and_then(|p| p.child("ln"))
        .map(|ln| parse_line(ln, rels));
    let effects = sp_pr.map(parse_effects).unwrap_or_default();
    let style = node.child("style").map(parse_shape_style);
    let text_body = node.child("txBody").map(|tb| parse_text_body(tb, rels));

    ShapeNode {
        id,
        name,
        hidden,
        placeholder,
        xfrm,
        geometry,
        fill,
        line,
        effects,
        style,
        text_body,
    }
}

fn parse_connector_node(node: &XmlNode, rels: &HashMap<String, RelEntry>) -> ConnectorNode {
    let (id, name, _, hidden) = parse_nv_common(node.child("nvCxnSpPr"));
    let sp_pr = node.child("spPr");

    let xfrm = sp_pr
        .and_then(|p| p.child("xfrm"))
        .map(parse_xfrm)
        .unwrap_or_default();
    let geometry = sp_pr
        .and_then(parse_geometry)
        .unwrap_or_else(|| GeometrySpec::Preset {
            name: "straightConnector1".to_string(),
            guides: Vec::new(),
        });
    let line = sp_pr
        .and_then(|p| p.child("ln"))
        .map(|ln| parse_line(ln, rels));
    let style = node.child("style").map(parse_shape_style);

    ConnectorNode {
        id,
        name,
        hidden,
        xfrm,
        geometry,
        line,
        style,
    }
}

struct ParsedBlipEffects {
    alpha: f32,
    grayscale: bool,
    bilevel_thresh: Option<f32>,
    lum_bright: f32,
    lum_contrast: f32,
    clr_change: Option<(ColorSpec, ColorSpec)>,
    duotone: Option<(ColorSpec, ColorSpec)>,
    clr_repl: Option<ColorSpec>,
    alpha_bilevel_thresh: Option<f32>,
}

impl Default for ParsedBlipEffects {
    fn default() -> Self {
        Self {
            alpha: 1.0,
            grayscale: false,
            bilevel_thresh: None,
            lum_bright: 0.0,
            lum_contrast: 0.0,
            clr_change: None,
            duotone: None,
            clr_repl: None,
            alpha_bilevel_thresh: None,
        }
    }
}

fn parse_blip_effects(blip: &XmlNode) -> ParsedBlipEffects {
    let mut alpha: f32 = 1.0;
    if let Some(amf) = blip.child("alphaModFix")
        && let Some(amt) = amf.attr_i64("amt")
    {
        alpha = (amt as f64 / 100000.0).clamp(0.0, 1.0) as f32;
    }
    let grayscale = blip.child("grayscl").is_some();
    let bilevel_thresh = blip.child("biLevel").map(|bl| {
        (bl.attr_i64("thresh").unwrap_or(50000) as f64 / 100000.0).clamp(0.0, 1.0) as f32
    });
    let (lum_bright, lum_contrast) = if let Some(lum) = blip.child("lum") {
        (
            (lum.attr_i64("bright").unwrap_or(0) as f64 / 100000.0).clamp(-1.0, 1.0) as f32,
            (lum.attr_i64("contrast").unwrap_or(0) as f64 / 100000.0).clamp(-1.0, 1.0) as f32,
        )
    } else {
        (0.0, 0.0)
    };
    let clr_change = blip.child("clrChange").and_then(|cc| {
        let from = cc.child("clrFrom").and_then(parse_color_in_node)?;
        let to = cc.child("clrTo").and_then(parse_color_in_node)?;
        Some((from, to))
    });
    let duotone = blip.child("duotone").and_then(|dt| {
        let mut cols = parse_colors_in_node(dt);
        if cols.len() >= 2 {
            let c1 = cols.remove(1);
            let c0 = cols.remove(0);
            Some((c0, c1))
        } else {
            None
        }
    });
    let clr_repl = blip.child("clrRepl").and_then(parse_color_in_node);
    let alpha_bilevel_thresh = blip.child("alphaBiLevel").map(|ab| {
        (ab.attr_i64("thresh").unwrap_or(50000) as f64 / 100000.0).clamp(0.0, 1.0) as f32
    });
    ParsedBlipEffects {
        alpha,
        grayscale,
        bilevel_thresh,
        lum_bright,
        lum_contrast,
        clr_change,
        duotone,
        clr_repl,
        alpha_bilevel_thresh,
    }
}

fn parse_tile_props(blip_fill: &XmlNode) -> Option<TileFillProps> {
    let t = blip_fill.child("tile")?;
    let tx_emu = t.attr_i64("tx").unwrap_or(0);
    let ty_emu = t.attr_i64("ty").unwrap_or(0);
    let sx = (t.attr_i64("sx").unwrap_or(100000) as f64 / 100000.0).clamp(0.01, 100.0);
    let sy = (t.attr_i64("sy").unwrap_or(100000) as f64 / 100000.0).clamp(0.01, 100.0);
    let flip = t.attr("flip").unwrap_or("none").to_string();
    let algn = t.attr("algn").unwrap_or("tl").to_string();
    Some(TileFillProps {
        tx_emu,
        ty_emu,
        sx,
        sy,
        flip,
        algn,
    })
}

fn detect_pic_media_kind(nv_pic_pr: Option<&XmlNode>) -> Option<MediaKind> {
    let nv_pr = nv_pic_pr?.child("nvPr")?;
    if nv_pr.child("videoFile").is_some() || nv_pr.child("quickTimeFile").is_some() {
        return Some(MediaKind::Video);
    }
    if nv_pr.child("audioFile").is_some()
        || nv_pr.child("wavAudioFile").is_some()
        || nv_pr.child("audioCd").is_some()
    {
        return Some(MediaKind::Audio);
    }
    if let Some(ext_lst) = nv_pr.child("extLst") {
        for ext in ext_lst.children_by("ext") {
            if ext.child("media").is_some() {
                return Some(MediaKind::Video);
            }
        }
    }
    None
}

fn parse_picture_node(node: &XmlNode, rels: &HashMap<String, RelEntry>) -> Option<PictureNode> {
    let nv_pic_pr = node.child("nvPicPr");
    let (id, name, placeholder, hidden) = parse_nv_common(nv_pic_pr);
    let media_kind = detect_pic_media_kind(nv_pic_pr);
    let blip_fill = node.child("blipFill");
    let blip = blip_fill.and_then(|bf| bf.child("blip"));
    let rid = blip.and_then(|b| b.attr_rel("embed").or_else(|| b.attr_rel("link")));
    if rid.is_none() && media_kind.is_none() {
        return None;
    }
    let media_key = rid
        .map(|r| {
            rels.get(r)
                .map(|e| e.target.clone())
                .unwrap_or_else(|| r.to_string())
        })
        .unwrap_or_default();

    let eff = blip.map(parse_blip_effects).unwrap_or_default();
    let tile = blip_fill.and_then(parse_tile_props);

    let mut src_rect = [0.0_f64; 4];
    if let Some(sr) = blip_fill.and_then(|bf| bf.child("srcRect")) {
        src_rect[0] = sr.attr_i64("l").unwrap_or(0) as f64 / 100000.0;
        src_rect[1] = sr.attr_i64("t").unwrap_or(0) as f64 / 100000.0;
        src_rect[2] = sr.attr_i64("r").unwrap_or(0) as f64 / 100000.0;
        src_rect[3] = sr.attr_i64("b").unwrap_or(0) as f64 / 100000.0;
    }

    let sp_pr = node.child("spPr");
    let xfrm = sp_pr
        .and_then(|p| p.child("xfrm"))
        .map(parse_xfrm)
        .unwrap_or_default();
    let geometry = sp_pr.and_then(parse_geometry);
    let line = sp_pr
        .and_then(|p| p.child("ln"))
        .map(|ln| parse_line(ln, rels));
    let effects = sp_pr.map(parse_effects).unwrap_or_default();

    Some(PictureNode {
        id,
        name,
        hidden,
        placeholder,
        xfrm,
        geometry,
        media_key,
        src_rect,
        alpha: eff.alpha,
        grayscale: eff.grayscale,
        bilevel_thresh: eff.bilevel_thresh,
        lum_bright: eff.lum_bright,
        lum_contrast: eff.lum_contrast,
        clr_change: eff.clr_change,
        duotone: eff.duotone,
        clr_repl: eff.clr_repl,
        alpha_bilevel_thresh: eff.alpha_bilevel_thresh,
        tile,
        line,
        effects,
        media_kind,
    })
}

fn parse_group_node(
    node: &XmlNode,
    rels: &HashMap<String, RelEntry>,
    files: &HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
) -> GroupNode {
    let (id, name, _, hidden) = parse_nv_common(node.child("nvGrpSpPr"));
    let xfrm = node
        .child("grpSpPr")
        .and_then(|p| p.child("xfrm"))
        .map(parse_xfrm)
        .unwrap_or_default();

    let mut children = Vec::new();
    for c in &node.children {
        if c.tag != "nvGrpSpPr" && c.tag != "grpSpPr" {
            parse_tree_child(c, rels, files, limits, &mut children);
        }
    }

    GroupNode {
        id,
        name,
        hidden,
        xfrm,
        children,
    }
}

fn parse_graphic_frame(
    node: &XmlNode,
    rels: &HashMap<String, RelEntry>,
    files: &HashMap<String, Vec<u8>>,
    limits: &SecurityLimits,
) -> Option<SlideElement> {
    let (id, name, _, hidden) = parse_nv_common(node.child("nvGraphicFramePr"));
    let xfrm = node.child("xfrm").map(parse_xfrm).unwrap_or_default();
    let graphic_data = node.child("graphic")?.child("graphicData")?;

    // 1. Table (`a:tbl`)
    if let Some(tbl) = graphic_data.child("tbl") {
        return Some(SlideElement::Table(Box::new(parse_table_node(
            id, name, hidden, xfrm, tbl, rels,
        ))));
    }

    // 2. Chart (`c:chart`)
    if let Some(chart_el) = graphic_data.child("chart")
        && let Some(rid) = chart_el.attr_rel("id")
        && let Some(entry) = rels.get(rid)
        && let Some(chart_xml) = files.get(&entry.target)
        && let Ok(model) = oxpage_chart::parse_chart_xml(chart_xml)
    {
        let bg_image_path = model.bg_image_rid.as_deref().and_then(|bg_rid| {
            let chart_rels = parse_rels(files, &entry.target, limits);
            chart_rels.get(bg_rid).map(|r| r.target.clone())
        });
        return Some(SlideElement::Chart(Box::new(ChartNode {
            id,
            name,
            hidden,
            xfrm,
            chart_path: entry.target.clone(),
            bg_image_path,
            model,
        })));
    }

    // 3. SmartArt (`dgm:relIds`) -> resolve cached `ppt/diagrams/drawing*.xml`, or auto-synthesize
    //    native vector shapes (Process / List / Cycle / Hierarchy / Matrix / Pyramid) from
    //    `ppt/diagrams/data*.xml` + `layout*.xml` when the cached drawing part is omitted.
    if let Some(rel_ids) = graphic_data.child("relIds") {
        let mut drawing_path: Option<String> = None;
        let dm_bytes: Option<&Vec<u8>> = rel_ids
            .attr_rel("dm")
            .and_then(|rid| rels.get(rid))
            .and_then(|e| files.get(&e.target));
        let dm_target: Option<&str> = rel_ids
            .attr_rel("dm")
            .and_then(|rid| rels.get(rid))
            .map(|e| e.target.as_str());
        let lo_bytes: Option<&Vec<u8>> = rel_ids
            .attr_rel("lo")
            .and_then(|rid| rels.get(rid))
            .and_then(|e| files.get(&e.target));

        // First try resolving via dataModel (`r:dm` -> data*.xml -> `<dsp:dataModelExt relId="..."/>`)
        if let (Some(dm_b), Some(dm_tgt)) = (dm_bytes, dm_target)
            && let Ok(dm_root) = parse_xml_tree(dm_b, limits)
            && let Some(ext) = dm_root.find_descendant("dataModelExt")
            && let Some(drw_rid) = ext.attr("relId")
        {
            if let Some(drw_entry) = rels.get(drw_rid) {
                drawing_path = Some(drw_entry.target.clone());
            } else {
                let dm_rels = parse_rels(files, dm_tgt, limits);
                if let Some(drw_entry) = dm_rels.get(drw_rid) {
                    drawing_path = Some(drw_entry.target.clone());
                }
            }
        }

        // Fallback: look for any `diagramDrawing` rel on this slide
        if drawing_path.is_none() {
            for entry in rels.values() {
                if entry.rel_type.contains("diagramDrawing")
                    || entry.target.contains("diagrams/drawing")
                {
                    drawing_path = Some(entry.target.clone());
                    break;
                }
            }
        }

        let mut fallback_elements = Vec::new();
        if let Some(ref dp) = drawing_path
            && let Some(dbytes) = files.get(dp)
            && let Ok(droot) = parse_xml_tree(dbytes, limits)
        {
            let drels = parse_rels(files, dp, limits);
            if let Some(sp_tree) = droot.find_descendant("spTree") {
                fallback_elements = parse_sp_tree(sp_tree, &drels, files, limits);
            }
        }

        // If no cached `drawing*.xml` shapes exist, auto-synthesize layout from `data*.xml` + `layout*.xml`
        if fallback_elements.is_empty()
            && let Some(dm_b) = dm_bytes
        {
            fallback_elements = crate::smartart_layout::synthesize_pptx_smartart(
                dm_b,
                lo_bytes.map(Vec::as_slice),
                xfrm.ext_cx,
                xfrm.ext_cy,
            );
        }

        return Some(SlideElement::SmartArt(Box::new(SmartArtNode {
            id,
            name,
            hidden,
            xfrm,
            drawing_path,
            fallback_elements,
        })));
    }

    // 4. OLE Object (`p:oleObj`, optionally wrapped in `mc:AlternateContent`) -> extract
    //    embedded `<p:pic>` fallback preview image (MathType, ChemDraw, embedded Excel, etc.)
    //    and position it within the graphic frame's `xfrm` bounds.
    if let Some(mut pic) = extract_ole_preview_picture(graphic_data, rels) {
        if xfrm.has_ext && xfrm.ext_cx > 0 && xfrm.ext_cy > 0 {
            pic.xfrm = xfrm;
        }
        if pic.id.is_empty() || pic.id == "0" {
            pic.id = id;
        }
        if pic.name.is_empty() {
            pic.name = name;
        }
        pic.hidden = hidden || pic.hidden;
        return Some(SlideElement::Picture(Box::new(pic)));
    }

    None
}

/// Extract a `<p:pic>` preview image from an OLE graphicData subtree, handling both direct
/// `<p:oleObj><p:pic>...</p:pic></p:oleObj>` and `<mc:AlternateContent>` wrappers where the
/// preview `<p:pic>` typically lives inside `<mc:Fallback><p:oleObj><p:pic>` (or `<mc:Fallback><p:pic>`).
fn extract_ole_preview_picture(
    graphic_data: &XmlNode,
    rels: &HashMap<String, RelEntry>,
) -> Option<PictureNode> {
    fn find_pic_in_ole_container(
        node: &XmlNode,
        rels: &HashMap<String, RelEntry>,
    ) -> Option<PictureNode> {
        match node.tag.as_str() {
            "pic" => parse_picture_node(node, rels),
            "oleObj" => {
                for ch in &node.children {
                    if let Some(pic) = find_pic_in_ole_container(ch, rels) {
                        return Some(pic);
                    }
                }
                None
            }
            "AlternateContent" => {
                // Check supported Choice branches first, then always fall back to Fallback
                // (standard PowerPoint/WPS MathType emits `<mc:Choice Requires="v">` with VML
                // `spid` and puts the raster/EMF/WMF `<p:pic>` preview inside `<mc:Fallback>`).
                for choice in node.children_by("Choice") {
                    if is_mc_choice_supported(choice.attr("Requires")) {
                        for ch in &choice.children {
                            if let Some(pic) = find_pic_in_ole_container(ch, rels) {
                                return Some(pic);
                            }
                        }
                    }
                }
                if let Some(fallback) = node.child("Fallback") {
                    for ch in &fallback.children {
                        if let Some(pic) = find_pic_in_ole_container(ch, rels) {
                            return Some(pic);
                        }
                    }
                }
                // Last resort: check any Choice branch regardless of Requires in case a
                // non-standard producer placed `<p:pic>` inside Choice only.
                for choice in node.children_by("Choice") {
                    for ch in &choice.children {
                        if let Some(pic) = find_pic_in_ole_container(ch, rels) {
                            return Some(pic);
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    for ch in &graphic_data.children {
        if let Some(pic) = find_pic_in_ole_container(ch, rels) {
            return Some(pic);
        }
    }
    None
}

fn parse_table_node(
    id: String,
    name: String,
    hidden: bool,
    xfrm: Transform2D,
    tbl: &XmlNode,
    rels: &HashMap<String, RelEntry>,
) -> TableNode {
    let tbl_pr = tbl.child("tblPr");
    let style_id = tbl_pr
        .and_then(|p| p.child("tableStyleId"))
        .map(|n| n.text.trim().to_string())
        .filter(|s| !s.is_empty());
    let default_header_band = style_id.is_none();
    let first_row = tbl_pr
        .and_then(|p| p.attr_bool("firstRow"))
        .unwrap_or(default_header_band);
    let band_row = tbl_pr
        .and_then(|p| p.attr_bool("bandRow"))
        .unwrap_or(default_header_band);
    let last_row = tbl_pr.and_then(|p| p.attr_bool("lastRow")).unwrap_or(false);
    let first_col = tbl_pr
        .and_then(|p| p.attr_bool("firstCol"))
        .unwrap_or(false);
    let last_col = tbl_pr.and_then(|p| p.attr_bool("lastCol")).unwrap_or(false);
    let band_col = tbl_pr.and_then(|p| p.attr_bool("bandCol")).unwrap_or(false);

    let mut grid_cols_emu = Vec::new();
    if let Some(grid) = tbl.child("tblGrid") {
        for gc in grid.children_by("gridCol") {
            grid_cols_emu.push(gc.attr_i64("w").unwrap_or(914_400));
        }
    }

    let mut rows = Vec::new();
    for tr in tbl.children_by("tr") {
        let height_emu = tr.attr_i64("h").unwrap_or(370_840);
        let mut cells = Vec::new();
        for tc in tr.children_by("tc") {
            let grid_span = tc.attr_usize("gridSpan").unwrap_or(1).max(1);
            let row_span = tc.attr_usize("rowSpan").unwrap_or(1).max(1);
            let h_merge = tc.attr_bool("hMerge").unwrap_or(false);
            let v_merge = tc.attr_bool("vMerge").unwrap_or(false);
            let text_body = tc
                .child("txBody")
                .map(|tb| parse_text_body(tb, rels))
                .unwrap_or_default();

            let tc_pr = tc.child("tcPr");
            let fill = tc_pr.and_then(|p| parse_fill_in_node(p, rels));
            let mar_l_emu = tc_pr.and_then(|p| p.attr_i64("marL"));
            let mar_r_emu = tc_pr.and_then(|p| p.attr_i64("marR"));
            let mar_t_emu = tc_pr.and_then(|p| p.attr_i64("marT"));
            let mar_b_emu = tc_pr.and_then(|p| p.attr_i64("marB"));
            let anchor = tc_pr.and_then(|p| p.attr("anchor")).map(parse_anchor);
            let ln_l = tc_pr
                .and_then(|p| p.child("lnL"))
                .map(|ln| parse_line(ln, rels));
            let ln_r = tc_pr
                .and_then(|p| p.child("lnR"))
                .map(|ln| parse_line(ln, rels));
            let ln_t = tc_pr
                .and_then(|p| p.child("lnT"))
                .map(|ln| parse_line(ln, rels));
            let ln_b = tc_pr
                .and_then(|p| p.child("lnB"))
                .map(|ln| parse_line(ln, rels));
            let ln_tl_to_br = tc_pr
                .and_then(|p| p.child("lnTlToBr"))
                .map(|ln| parse_line(ln, rels));
            let ln_bl_to_tr = tc_pr
                .and_then(|p| p.child("lnBlToTr"))
                .map(|ln| parse_line(ln, rels));

            cells.push(TableCell {
                grid_span,
                row_span,
                h_merge,
                v_merge,
                text_body,
                fill,
                mar_l_emu,
                mar_r_emu,
                mar_t_emu,
                mar_b_emu,
                anchor,
                ln_l,
                ln_r,
                ln_t,
                ln_b,
                ln_tl_to_br,
                ln_bl_to_tr,
            });
        }
        rows.push(TableRow { height_emu, cells });
    }

    TableNode {
        id,
        name,
        hidden,
        xfrm,
        grid_cols_emu,
        rows,
        first_row,
        band_row,
        style_id,
        last_row,
        first_col,
        last_col,
        band_col,
    }
}

// ---------------------------------------------------------------------------
// Transform, Geometry, Color, Fill, Line, Style & Effect Parsers
// ---------------------------------------------------------------------------

fn parse_xfrm(xfrm: &XmlNode) -> Transform2D {
    let mut t = Transform2D {
        rot_60k: xfrm.attr_i64("rot").unwrap_or(0),
        flip_h: xfrm.attr_bool("flipH").unwrap_or(false),
        flip_v: xfrm.attr_bool("flipV").unwrap_or(false),
        ..Transform2D::default()
    };
    if let Some(off) = xfrm.child("off") {
        t.off_x = off.attr_i64("x").unwrap_or(0);
        t.off_y = off.attr_i64("y").unwrap_or(0);
        t.has_off = true;
    }
    if let Some(ext) = xfrm.child("ext") {
        t.ext_cx = ext.attr_i64("cx").unwrap_or(0);
        t.ext_cy = ext.attr_i64("cy").unwrap_or(0);
        t.has_ext = true;
    }
    if let Some(ch_off) = xfrm.child("chOff") {
        t.ch_off_x = ch_off.attr_i64("x");
        t.ch_off_y = ch_off.attr_i64("y");
    }
    if let Some(ch_ext) = xfrm.child("chExt") {
        t.ch_ext_cx = ch_ext.attr_i64("cx");
        t.ch_ext_cy = ch_ext.attr_i64("cy");
    }
    t
}

fn parse_geometry(sp_pr: &XmlNode) -> Option<GeometrySpec> {
    if let Some(prst) = sp_pr.child("prstGeom") {
        let name = prst.attr("prst").unwrap_or("rect").to_string();
        let mut guides = Vec::new();
        if let Some(av_lst) = prst.child("avLst") {
            for gd in av_lst.children_by("gd") {
                if let (Some(gname), Some(fmla)) = (gd.attr("name"), gd.attr("fmla")) {
                    // Format is typically "val 35000"
                    let raw = fmla.trim().strip_prefix("val").unwrap_or(fmla).trim();
                    if let Ok(v) = raw.parse::<i64>() {
                        guides.push((gname.to_string(), v));
                    }
                }
            }
        }
        return Some(GeometrySpec::Preset { name, guides });
    }
    if let Some(cust) = sp_pr.child("custGeom") {
        let mut av_lst = Vec::new();
        if let Some(av) = cust.child("avLst") {
            for gd in av.children_by("gd") {
                if let (Some(gname), Some(fmla)) = (gd.attr("name"), gd.attr("fmla")) {
                    av_lst.push((gname.to_string(), fmla.to_string()));
                }
            }
        }
        let mut gd_lst = Vec::new();
        if let Some(gl) = cust.child("gdLst") {
            for gd in gl.children_by("gd") {
                if let (Some(gname), Some(fmla)) = (gd.attr("name"), gd.attr("fmla")) {
                    gd_lst.push((gname.to_string(), fmla.to_string()));
                }
            }
        }

        let mut has_symbolic = !av_lst.is_empty() || !gd_lst.is_empty();
        let mut formula_paths = Vec::new();
        let mut numeric_paths = Vec::new();
        let is_plain_num = |s: &str| s.trim().parse::<i64>().is_ok();

        if let Some(path_lst) = cust.child("pathLst") {
            for pnode in path_lst.children_by("path") {
                let mut fcp = CustomFormulaPath {
                    w: pnode.attr_i64("w"),
                    h: pnode.attr_i64("h"),
                    fill_none: pnode.attr("fill") == Some("none"),
                    stroke: pnode.attr_bool("stroke").unwrap_or(true),
                    cmds: Vec::new(),
                };
                let mut cp = CustomPath {
                    w: pnode.attr_i64("w"),
                    h: pnode.attr_i64("h"),
                    fill_none: pnode.attr("fill") == Some("none"),
                    stroke: pnode.attr_bool("stroke").unwrap_or(true),
                    cmds: Vec::new(),
                };
                for cmd in &pnode.children {
                    match cmd.tag.as_str() {
                        "moveTo" => {
                            if let Some(pt) = cmd.child("pt") {
                                let xs = pt.attr("x").unwrap_or("0");
                                let ys = pt.attr("y").unwrap_or("0");
                                if !is_plain_num(xs) || !is_plain_num(ys) {
                                    has_symbolic = true;
                                }
                                fcp.cmds
                                    .push(CustomFormulaCmd::MoveTo(xs.to_string(), ys.to_string()));
                                cp.cmds.push(CustomPathCmd::MoveTo(
                                    xs.parse::<f64>().unwrap_or(0.0),
                                    ys.parse::<f64>().unwrap_or(0.0),
                                ));
                            }
                        }
                        "lnTo" => {
                            if let Some(pt) = cmd.child("pt") {
                                let xs = pt.attr("x").unwrap_or("0");
                                let ys = pt.attr("y").unwrap_or("0");
                                if !is_plain_num(xs) || !is_plain_num(ys) {
                                    has_symbolic = true;
                                }
                                fcp.cmds
                                    .push(CustomFormulaCmd::LnTo(xs.to_string(), ys.to_string()));
                                cp.cmds.push(CustomPathCmd::LnTo(
                                    xs.parse::<f64>().unwrap_or(0.0),
                                    ys.parse::<f64>().unwrap_or(0.0),
                                ));
                            }
                        }
                        "quadBezTo" => {
                            let pts_s: Vec<(String, String)> = cmd
                                .children_by("pt")
                                .map(|pt| {
                                    let xs = pt.attr("x").unwrap_or("0");
                                    let ys = pt.attr("y").unwrap_or("0");
                                    if !is_plain_num(xs) || !is_plain_num(ys) {
                                        has_symbolic = true;
                                    }
                                    (xs.to_string(), ys.to_string())
                                })
                                .collect();
                            if pts_s.len() >= 2 {
                                fcp.cmds.push(CustomFormulaCmd::QuadBezTo(
                                    pts_s[0].clone(),
                                    pts_s[1].clone(),
                                ));
                                cp.cmds.push(CustomPathCmd::QuadBezTo(
                                    (
                                        pts_s[0].0.parse::<f64>().unwrap_or(0.0),
                                        pts_s[0].1.parse::<f64>().unwrap_or(0.0),
                                    ),
                                    (
                                        pts_s[1].0.parse::<f64>().unwrap_or(0.0),
                                        pts_s[1].1.parse::<f64>().unwrap_or(0.0),
                                    ),
                                ));
                            }
                        }
                        "cubicBezTo" => {
                            let pts_s: Vec<(String, String)> = cmd
                                .children_by("pt")
                                .map(|pt| {
                                    let xs = pt.attr("x").unwrap_or("0");
                                    let ys = pt.attr("y").unwrap_or("0");
                                    if !is_plain_num(xs) || !is_plain_num(ys) {
                                        has_symbolic = true;
                                    }
                                    (xs.to_string(), ys.to_string())
                                })
                                .collect();
                            if pts_s.len() >= 3 {
                                fcp.cmds.push(CustomFormulaCmd::CubicBezTo(
                                    pts_s[0].clone(),
                                    pts_s[1].clone(),
                                    pts_s[2].clone(),
                                ));
                                cp.cmds.push(CustomPathCmd::CubicBezTo(
                                    (
                                        pts_s[0].0.parse::<f64>().unwrap_or(0.0),
                                        pts_s[0].1.parse::<f64>().unwrap_or(0.0),
                                    ),
                                    (
                                        pts_s[1].0.parse::<f64>().unwrap_or(0.0),
                                        pts_s[1].1.parse::<f64>().unwrap_or(0.0),
                                    ),
                                    (
                                        pts_s[2].0.parse::<f64>().unwrap_or(0.0),
                                        pts_s[2].1.parse::<f64>().unwrap_or(0.0),
                                    ),
                                ));
                            }
                        }
                        "arcTo" => {
                            let wr_s = cmd.attr("wR").unwrap_or("0");
                            let hr_s = cmd.attr("hR").unwrap_or("0");
                            let st_s = cmd.attr("stAng").unwrap_or("0");
                            let sw_s = cmd.attr("swAng").unwrap_or("0");
                            if !is_plain_num(wr_s)
                                || !is_plain_num(hr_s)
                                || !is_plain_num(st_s)
                                || !is_plain_num(sw_s)
                            {
                                has_symbolic = true;
                            }
                            fcp.cmds.push(CustomFormulaCmd::ArcTo {
                                w_r: wr_s.to_string(),
                                h_r: hr_s.to_string(),
                                st_ang: st_s.to_string(),
                                sw_ang: sw_s.to_string(),
                            });
                            cp.cmds.push(CustomPathCmd::ArcTo {
                                w_r: wr_s.parse::<f64>().unwrap_or(0.0),
                                h_r: hr_s.parse::<f64>().unwrap_or(0.0),
                                st_ang_deg: st_s.parse::<f64>().unwrap_or(0.0) / 60000.0,
                                sw_ang_deg: sw_s.parse::<f64>().unwrap_or(0.0) / 60000.0,
                            });
                        }
                        "close" => {
                            fcp.cmds.push(CustomFormulaCmd::Close);
                            cp.cmds.push(CustomPathCmd::Close);
                        }
                        _ => {}
                    }
                }
                formula_paths.push(fcp);
                numeric_paths.push(cp);
            }
        }
        if has_symbolic {
            return Some(GeometrySpec::CustomFormula {
                av_lst,
                gd_lst,
                paths: formula_paths,
            });
        }
        return Some(GeometrySpec::Custom {
            paths: numeric_paths,
        });
    }
    None
}

fn parse_color_node(cnode: &XmlNode) -> Option<ColorSpec> {
    let source = match cnode.tag.as_str() {
        "srgbClr" => ColorSource::Srgb(Rgba::from_hex(cnode.attr("val")?)?),
        "schemeClr" => ColorSource::Scheme(cnode.attr("val")?.to_string()),
        "sysClr" => ColorSource::Sys {
            val: cnode.attr("val").unwrap_or("windowText").to_string(),
            last_clr: cnode.attr("lastClr").and_then(Rgba::from_hex),
        },
        "prstClr" => ColorSource::Preset(cnode.attr("val")?.to_string()),
        _ => return None,
    };

    let mut transforms = Vec::new();
    for ch in &cnode.children {
        match ch.tag.as_str() {
            "inv" => {
                transforms.push(ColorTransform::Inv);
                continue;
            }
            "gray" => {
                transforms.push(ColorTransform::Gray);
                continue;
            }
            _ => {}
        }
        let Some(val) = ch.attr_i64("val") else {
            continue;
        };
        let frac = val as f64 / 100000.0;
        let deg = val as f64 / 60000.0;
        match ch.tag.as_str() {
            "lum" => transforms.push(ColorTransform::Lum(frac)),
            "lumMod" => transforms.push(ColorTransform::LumMod(frac)),
            "lumOff" => transforms.push(ColorTransform::LumOff(frac)),
            "tint" => transforms.push(ColorTransform::Tint(frac)),
            "shade" => transforms.push(ColorTransform::Shade(frac)),
            "alpha" => transforms.push(ColorTransform::Alpha(frac)),
            "alphaMod" => transforms.push(ColorTransform::AlphaMod(frac)),
            "alphaOff" => transforms.push(ColorTransform::AlphaOff(frac)),
            "sat" => transforms.push(ColorTransform::Sat(frac)),
            "satMod" => transforms.push(ColorTransform::SatMod(frac)),
            "satOff" => transforms.push(ColorTransform::SatOff(frac)),
            "hue" => transforms.push(ColorTransform::Hue(deg)),
            "hueMod" => transforms.push(ColorTransform::HueMod(frac)),
            "hueOff" => transforms.push(ColorTransform::HueOff(deg)),
            "red" => transforms.push(ColorTransform::Red(frac)),
            "redMod" => transforms.push(ColorTransform::RedMod(frac)),
            "redOff" => transforms.push(ColorTransform::RedOff(frac)),
            "green" => transforms.push(ColorTransform::Green(frac)),
            "greenMod" => transforms.push(ColorTransform::GreenMod(frac)),
            "greenOff" => transforms.push(ColorTransform::GreenOff(frac)),
            "blue" => transforms.push(ColorTransform::Blue(frac)),
            "blueMod" => transforms.push(ColorTransform::BlueMod(frac)),
            "blueOff" => transforms.push(ColorTransform::BlueOff(frac)),
            _ => {}
        }
    }

    Some(ColorSpec { source, transforms })
}

fn parse_colors_in_node(parent: &XmlNode) -> Vec<ColorSpec> {
    let mut out = Vec::new();
    for ch in &parent.children {
        if matches!(
            ch.tag.as_str(),
            "srgbClr" | "schemeClr" | "sysClr" | "prstClr"
        ) && let Some(c) = parse_color_node(ch)
        {
            out.push(c);
        }
    }
    out
}

fn parse_color_in_node(parent: &XmlNode) -> Option<ColorSpec> {
    for ch in &parent.children {
        if matches!(
            ch.tag.as_str(),
            "srgbClr" | "schemeClr" | "sysClr" | "prstClr"
        ) && let Some(c) = parse_color_node(ch)
        {
            return Some(c);
        }
    }
    None
}

fn parse_fill_in_node(parent: &XmlNode, rels: &HashMap<String, RelEntry>) -> Option<PptxFill> {
    for ch in &parent.children {
        match ch.tag.as_str() {
            "noFill" => return Some(PptxFill::NoFill),
            "solidFill" => {
                if let Some(c) = parse_color_in_node(ch) {
                    return Some(PptxFill::Solid(c));
                }
            }
            "gradFill" => {
                let mut stops = Vec::new();
                if let Some(gs_lst) = ch.child("gsLst") {
                    for gs in gs_lst.children_by("gs") {
                        let pos =
                            (gs.attr_i64("pos").unwrap_or(0) as f64 / 100000.0).clamp(0.0, 1.0);
                        if let Some(color) = parse_color_in_node(gs) {
                            stops.push(PptxGradStop { pos, color });
                        }
                    }
                }
                stops.sort_by(|a, b| a.pos.total_cmp(&b.pos));
                if let Some(path_node) = ch.child("path") {
                    let path = match path_node.attr("path") {
                        Some("rect") => oxpage_model::GradientPathKind::Rect,
                        Some("shape") => oxpage_model::GradientPathKind::Shape,
                        _ => oxpage_model::GradientPathKind::Circle,
                    };
                    let fill_to_rect = path_node
                        .child("fillToRect")
                        .map(|r| {
                            let l =
                                (r.attr_i64("l").unwrap_or(0) as f64 / 100_000.0).clamp(0.0, 1.0);
                            let t =
                                (r.attr_i64("t").unwrap_or(0) as f64 / 100_000.0).clamp(0.0, 1.0);
                            let right =
                                (r.attr_i64("r").unwrap_or(0) as f64 / 100_000.0).clamp(0.0, 1.0);
                            let b =
                                (r.attr_i64("b").unwrap_or(0) as f64 / 100_000.0).clamp(0.0, 1.0);
                            [l, t, right, b]
                        })
                        .unwrap_or([0.5, 0.5, 0.5, 0.5]);
                    return Some(PptxFill::PathGradient {
                        path,
                        fill_to_rect,
                        stops,
                    });
                }
                let angle_deg = ch
                    .child("lin")
                    .and_then(|l| l.attr_i64("ang"))
                    .map(|a| a as f64 / 60000.0)
                    .unwrap_or(0.0);
                let scaled = ch
                    .child("lin")
                    .and_then(|l| l.attr_bool("scaled"))
                    .unwrap_or(false);
                return Some(PptxFill::LinearGradient {
                    angle_deg,
                    scaled,
                    stops,
                });
            }
            "pattFill" => {
                let preset = ch.attr("prst").unwrap_or("pct25").to_string();
                let fg = ch
                    .child("fgClr")
                    .and_then(parse_color_in_node)
                    .unwrap_or_else(|| ColorSpec::srgb(Rgba::BLACK));
                let bg = ch
                    .child("bgClr")
                    .and_then(parse_color_in_node)
                    .unwrap_or_else(|| ColorSpec::srgb(Rgba::WHITE));
                return Some(PptxFill::Pattern { preset, fg, bg });
            }
            "blipFill" => {
                if let Some(blip) = ch.child("blip")
                    && let Some(rid) = blip.attr_rel("embed").or_else(|| blip.attr_rel("link"))
                {
                    let media_key = rels
                        .get(rid)
                        .map(|e| e.target.clone())
                        .unwrap_or_else(|| rid.to_string());
                    let eff = parse_blip_effects(blip);
                    let tile = parse_tile_props(ch);
                    let mut crop = [0.0_f64; 4];
                    if let Some(sr) = ch.child("srcRect") {
                        crop[0] = sr.attr_i64("l").unwrap_or(0) as f64 / 100000.0;
                        crop[1] = sr.attr_i64("t").unwrap_or(0) as f64 / 100000.0;
                        crop[2] = sr.attr_i64("r").unwrap_or(0) as f64 / 100000.0;
                        crop[3] = sr.attr_i64("b").unwrap_or(0) as f64 / 100000.0;
                    }
                    return Some(PptxFill::Blip {
                        media_key,
                        crop,
                        alpha: eff.alpha,
                        grayscale: eff.grayscale,
                        bilevel_thresh: eff.bilevel_thresh,
                        lum_bright: eff.lum_bright,
                        lum_contrast: eff.lum_contrast,
                        clr_change: eff.clr_change.map(Box::new),
                        duotone: eff.duotone.map(Box::new),
                        clr_repl: eff.clr_repl.map(Box::new),
                        alpha_bilevel_thresh: eff.alpha_bilevel_thresh,
                        tile: tile.map(Box::new),
                    });
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_arrow_end(node: &XmlNode) -> Option<ArrowEnd> {
    let kind = node.attr("type").unwrap_or("none");
    if kind == "none" {
        return None;
    }
    Some(ArrowEnd {
        kind: kind.to_string(),
        width: node.attr("w").unwrap_or("med").to_string(),
        len: node.attr("len").unwrap_or("med").to_string(),
    })
}

fn parse_line(ln: &XmlNode, rels: &HashMap<String, RelEntry>) -> PptxLine {
    PptxLine {
        width_emu: ln.attr_i64("w"),
        fill: parse_fill_in_node(ln, rels),
        dash: ln
            .child("prstDash")
            .and_then(|d| d.attr("val"))
            .map(String::from),
        cap: ln.attr("cap").map(String::from),
        cmpd: ln.attr("cmpd").map(String::from),
        align: ln.attr("algn").map(String::from),
        head_end: ln.child("headEnd").and_then(parse_arrow_end),
        tail_end: ln.child("tailEnd").and_then(parse_arrow_end),
    }
}

fn parse_effects(sp_pr: &XmlNode) -> EffectList {
    let mut out = EffectList::default();
    if let Some(sp3d) = sp_pr.child("sp3d")
        && let Some(bev) = sp3d.child("bevelT").or_else(|| sp3d.child("bevelB"))
    {
        out.has_bevel_3d = true;
        out.bevel_3d = Some(Bevel3DEffect {
            width_emu: bev.attr_i64("w").unwrap_or(76200),
            height_emu: bev.attr_i64("h").unwrap_or(76200),
            highlight_color: sp3d.child("contourClr").and_then(parse_color_in_node),
            shadow_color: sp3d.child("extrusionClr").and_then(parse_color_in_node),
        });
    }
    if let Some(el) = sp_pr.child("effectLst") {
        out.has_explicit_effect_lst = true;
        if let Some(sh) = el.child("outerShdw") {
            out.outer_shadow = Some(ShadowEffect {
                blur_rad_emu: sh.attr_i64("blurRad").unwrap_or(0),
                dist_emu: sh.attr_i64("dist").unwrap_or(0),
                dir_60k: sh.attr_i64("dir").unwrap_or(0),
                color: parse_color_in_node(sh),
                rot_with_shape: sh.attr_bool("rotWithShape").unwrap_or(true),
            });
        }
        if let Some(sh) = el.child("innerShdw") {
            out.inner_shadow = Some(ShadowEffect {
                blur_rad_emu: sh.attr_i64("blurRad").unwrap_or(0),
                dist_emu: sh.attr_i64("dist").unwrap_or(0),
                dir_60k: sh.attr_i64("dir").unwrap_or(0),
                color: parse_color_in_node(sh),
                rot_with_shape: sh.attr_bool("rotWithShape").unwrap_or(true),
            });
        }
        if let Some(gl) = el.child("glow") {
            out.glow = Some(GlowEffect {
                rad_emu: gl.attr_i64("rad").unwrap_or(0),
                color: parse_color_in_node(gl),
            });
        }
        if let Some(se) = el.child("softEdge") {
            out.soft_edge_emu = se.attr_i64("rad");
        }
        if let Some(rf) = el.child("reflection") {
            out.has_reflection = true;
            out.reflection = Some(ReflectionEffect {
                blur_rad_emu: rf.attr_i64("blurRad").unwrap_or(0),
                dist_emu: rf.attr_i64("dist").unwrap_or(0),
                start_alpha: (rf.attr_i64("stA").unwrap_or(50000) as f64 / 100000.0).clamp(0.0, 1.0)
                    as f32,
                end_alpha: (rf.attr_i64("endA").unwrap_or(0) as f64 / 100000.0).clamp(0.0, 1.0)
                    as f32,
                fade_dir_60k: rf.attr_i64("fadeDir").unwrap_or(5_400_000),
            });
        }
    }
    out
}

fn parse_shape_style(st: &XmlNode) -> ShapeStyleRef {
    let mut out = ShapeStyleRef::default();
    if let Some(ln) = st.child("lnRef") {
        out.ln_ref_idx = ln.attr_u32("idx");
        out.ln_ref_color = parse_color_in_node(ln);
    }
    if let Some(fl) = st.child("fillRef") {
        out.fill_ref_idx = fl.attr_u32("idx");
        out.fill_ref_color = parse_color_in_node(fl);
    }
    if let Some(ef) = st.child("effectRef") {
        out.effect_ref_idx = ef.attr_u32("idx");
    }
    if let Some(fnr) = st.child("fontRef") {
        out.font_ref_idx = fnr.attr("idx").map(String::from);
        out.font_ref_color = parse_color_in_node(fnr);
    }
    out
}

// ---------------------------------------------------------------------------
// Text Body, Paragraph, Run & Style Level Parsers
// ---------------------------------------------------------------------------

fn parse_anchor(val: &str) -> TextAnchor {
    match val {
        "ctr" => TextAnchor::Middle,
        "b" => TextAnchor::Bottom,
        _ => TextAnchor::Top,
    }
}

fn parse_body_pr(bp: &XmlNode) -> BodyProps {
    let wrap = bp.attr("wrap").map(|w| match w {
        "none" => TextWrap::None,
        _ => TextWrap::Square,
    });
    let anchor = bp.attr("anchor").map(parse_anchor);
    let vert = bp.attr("vert").map(|v| match v {
        "vert" => TextVert::Vert,
        "eaVert" => TextVert::EaVert,
        "vert270" => TextVert::Vert270,
        "wordArtVert" | "wordArtVertRtl" => TextVert::WordArtVert,
        _ => TextVert::Horz,
    });

    let autofit = if bp.child("noAutofit").is_some() {
        Some(AutoFitMode::NoAutofit)
    } else if bp.child("spAutoFit").is_some() {
        Some(AutoFitMode::SpAutoFit)
    } else if let Some(na) = bp.child("normAutofit") {
        let font_scale = na.attr_i64("fontScale").map(|v| v as f64 / 100000.0);
        let ln_spc_reduction = na.attr_i64("lnSpcReduction").map(|v| v as f64 / 100000.0);
        Some(AutoFitMode::NormAutofit {
            font_scale,
            ln_spc_reduction,
        })
    } else {
        None
    };

    let mut prst_tx_warp = None;
    let mut warp_av_lst = Vec::new();
    if let Some(warp) = bp.child("prstTxWarp")
        && let Some(prst) = warp.attr("prst").filter(|s| !s.is_empty())
    {
        prst_tx_warp = Some(prst.to_string());
        if let Some(av_lst) = warp.child("avLst") {
            for gd in av_lst.children_by("gd") {
                if let (Some(gname), Some(fmla)) = (gd.attr("name"), gd.attr("fmla")) {
                    let raw = fmla.trim().strip_prefix("val").unwrap_or(fmla).trim();
                    if let Ok(v) = raw.parse::<i64>() {
                        warp_av_lst.push((gname.to_string(), v));
                    }
                }
            }
        }
    }

    BodyProps {
        l_ins_emu: bp.attr_i64("lIns"),
        t_ins_emu: bp.attr_i64("tIns"),
        r_ins_emu: bp.attr_i64("rIns"),
        b_ins_emu: bp.attr_i64("bIns"),
        wrap,
        anchor,
        anchor_ctr: bp.attr_bool("anchorCtr"),
        num_col: bp.attr_usize("numCol"),
        spc_col_emu: bp.attr_i64("spcCol"),
        vert,
        rot_60k: bp.attr_i64("rot"),
        autofit,
        prst_tx_warp,
        warp_av_lst,
    }
}

fn parse_spacing_value(node: &XmlNode) -> Option<SpacingValue> {
    if let Some(pct) = node.child("spcPct").and_then(|n| n.attr_i64("val")) {
        return Some(SpacingValue::Pct(pct as f64 / 100000.0));
    }
    if let Some(pts) = node.child("spcPts").and_then(|n| n.attr_i64("val")) {
        return Some(SpacingValue::Pts(pts as f64 / 100.0));
    }
    None
}

fn parse_run_props(rpr: &XmlNode) -> RunProps {
    let color = rpr
        .child("solidFill")
        .and_then(parse_color_in_node)
        .or_else(|| {
            rpr.child("gradFill")
                .and_then(|g| g.child("gsLst"))
                .and_then(|gl| gl.child("gs"))
                .and_then(parse_color_in_node)
        });
    let latin_font = rpr
        .child("latin")
        .and_then(|n| n.attr("typeface"))
        .filter(|s| !s.is_empty())
        .map(String::from);
    let ea_font = rpr
        .child("ea")
        .and_then(|n| n.attr("typeface"))
        .filter(|s| !s.is_empty())
        .map(String::from);
    let cs_font = rpr
        .child("cs")
        .and_then(|n| n.attr("typeface"))
        .filter(|s| !s.is_empty())
        .map(String::from);

    let underline_style = rpr.attr("u").map(String::from);
    let underline_color = rpr.child("uFill").and_then(|uf| {
        uf.child("solidFill")
            .and_then(parse_color_in_node)
            .or_else(|| parse_color_in_node(uf))
    });

    let empty_rels: HashMap<String, RelEntry> = HashMap::new();
    let fill = if rpr.child("gradFill").is_some() || rpr.child("pattFill").is_some() {
        parse_fill_in_node(rpr, &empty_rels)
    } else {
        None
    };
    let outline = rpr.child("ln").map(|ln| parse_line(ln, &empty_rels));
    let effects = if rpr.child("effectLst").is_some() {
        Some(parse_effects(rpr))
    } else {
        None
    };

    RunProps {
        size_hundredths_pt: rpr.attr_i32("sz"),
        bold: rpr.attr_bool("b"),
        italic: rpr.attr_bool("i"),
        underline: underline_style.as_deref().map(|u| u != "none"),
        underline_style,
        underline_color,
        strike: rpr.attr("strike").map(String::from),
        cap: rpr.attr("cap").map(String::from),
        spc_hundredths_pt: rpr.attr_i32("spc"),
        kern_hundredths_pt: rpr.attr_i32("kern"),
        baseline_pct: rpr.attr_i32("baseline"),
        latin_font,
        ea_font,
        cs_font,
        color,
        fill,
        outline,
        effects,
        lang: rpr.attr("lang").map(String::from),
    }
}

fn parse_para_props(ppr: &XmlNode, rels: &HashMap<String, RelEntry>) -> ParaProps {
    let algn = ppr.attr("algn").map(|a| match a {
        "ctr" => TextAlign::Center,
        "r" => TextAlign::Right,
        "just" | "justLow" => TextAlign::Justify,
        "dist" => TextAlign::Dist,
        _ => TextAlign::Left,
    });

    let bullet = if ppr.child("buNone").is_some() {
        Some(BulletSpec::None)
    } else if let Some(bu_blip) = ppr.child("buBlip")
        && let Some(blip) = bu_blip.child("blip")
        && let Some(rid) = blip.attr_rel("embed").or_else(|| blip.attr_rel("link"))
    {
        let media_key = rels
            .get(rid)
            .map(|e| e.target.clone())
            .unwrap_or_else(|| rid.to_string());
        Some(BulletSpec::Blip { media_key })
    } else if let Some(bc) = ppr.child("buChar") {
        Some(BulletSpec::Char(bc.attr("char").unwrap_or("•").to_string()))
    } else {
        ppr.child("buAutoNum").map(|ba| BulletSpec::AutoNum {
            scheme: ba.attr("type").unwrap_or("arabicPeriod").to_string(),
            start_at: ba.attr_usize("startAt").unwrap_or(1),
        })
    };

    let bullet_font = ppr
        .child("buFont")
        .and_then(|n| n.attr("typeface"))
        .filter(|s| !s.is_empty())
        .map(String::from);
    let bullet_color = ppr.child("buClr").and_then(parse_color_in_node);

    let mut tab_stops = Vec::new();
    if let Some(tab_lst) = ppr.child("tabLst") {
        for tab in tab_lst.children_by("tab") {
            if let Some(pos_emu) = tab.attr_i64("pos") {
                let align = match tab.attr("algn").unwrap_or("l") {
                    "ctr" => TabStopAlign::Center,
                    "r" => TabStopAlign::Right,
                    "dec" => TabStopAlign::Decimal,
                    _ => TabStopAlign::Left,
                };
                tab_stops.push(TabStopDef { pos_emu, align });
            }
        }
        tab_stops.sort_by_key(|t| t.pos_emu);
    }

    let def_rpr = ppr.child("defRPr").map(parse_run_props).unwrap_or_default();

    ParaProps {
        lvl: ppr.attr_usize("lvl"),
        algn,
        mar_l_emu: ppr.attr_i64("marL"),
        mar_r_emu: ppr.attr_i64("marR"),
        indent_emu: ppr.attr_i64("indent"),
        ln_spc: ppr.child("lnSpc").and_then(parse_spacing_value),
        spc_bef: ppr.child("spcBef").and_then(parse_spacing_value),
        spc_aft: ppr.child("spcAft").and_then(parse_spacing_value),
        bullet,
        bullet_font,
        bullet_color,
        tab_stops,
        def_tab_sz_emu: ppr.attr_i64("defTabSz"),
        def_rpr,
    }
}

fn parse_text_style_levels(node: &XmlNode, rels: &HashMap<String, RelEntry>) -> TextStyleLevels {
    let mut levels = TextStyleLevels::default();
    if let Some(dp) = node.child("defPPr") {
        levels.def_ppr = Some(parse_para_props(dp, rels));
    }
    for lvl_idx in 1..=9usize {
        let tag = format!("lvl{lvl_idx}pPr");
        if let Some(lp) = node.child(&tag) {
            levels
                .levels
                .insert(lvl_idx - 1, parse_para_props(lp, rels));
        }
    }
    levels
}

fn parse_omml_children(node: &XmlNode) -> OmmlNode {
    let mut items = Vec::new();
    for ch in &node.children {
        if let Some(parsed) = parse_omml_node(ch) {
            items.push(parsed);
        }
    }
    if items.len() == 1 {
        items.remove(0)
    } else {
        OmmlNode::Row(items)
    }
}

fn parse_omml_node(node: &XmlNode) -> Option<OmmlNode> {
    match node.tag.as_str() {
        "oMathPara" => {
            let mut items = Vec::new();
            for ch in node.children_by("oMath") {
                if let Some(om) = parse_omml_node(ch) {
                    items.push(om);
                }
            }
            if items.is_empty() {
                None
            } else if items.len() == 1 {
                Some(items.remove(0))
            } else {
                Some(OmmlNode::Row(items))
            }
        }
        "oMath" | "e" | "num" | "den" | "sub" | "sup" | "deg" => Some(parse_omml_children(node)),
        "r" => {
            let mut text = String::new();
            for t in node.children_by("t") {
                text.push_str(&t.text);
            }
            if text.is_empty() {
                None
            } else {
                Some(OmmlNode::Run(text))
            }
        }
        "f" => {
            let num = node
                .child("num")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            let den = node
                .child("den")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Frac {
                num: Box::new(num),
                den: Box::new(den),
            })
        }
        "rad" => {
            let deg_hide = node
                .child("radPr")
                .and_then(|p| p.child("degHide"))
                .and_then(|d| d.attr_bool("val"))
                .unwrap_or(false);
            let deg = if deg_hide {
                None
            } else {
                node.child("deg")
                    .map(parse_omml_children)
                    .filter(|d| !matches!(d, OmmlNode::Row(v) if v.is_empty()))
                    .map(Box::new)
            };
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Rad {
                deg,
                base: Box::new(base),
            })
        }
        "sSup" => {
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            let sup = node
                .child("sup")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Sup {
                base: Box::new(base),
                sup: Box::new(sup),
            })
        }
        "sSub" => {
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            let sub = node
                .child("sub")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Sub {
                base: Box::new(base),
                sub: Box::new(sub),
            })
        }
        "sSubSup" => {
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            let sub = node
                .child("sub")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            let sup = node
                .child("sup")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Sup {
                base: Box::new(OmmlNode::Sub {
                    base: Box::new(base),
                    sub: Box::new(sub),
                }),
                sup: Box::new(sup),
            })
        }
        "nary" => {
            let op = node
                .child("naryPr")
                .and_then(|p| p.child("chr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("∫")
                .to_string();
            let sub = node
                .child("sub")
                .map(parse_omml_children)
                .filter(|s| !matches!(s, OmmlNode::Row(v) if v.is_empty()))
                .map(Box::new);
            let sup = node
                .child("sup")
                .map(parse_omml_children)
                .filter(|s| !matches!(s, OmmlNode::Row(v) if v.is_empty()))
                .map(Box::new);
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Nary {
                op,
                sub,
                sup,
                base: Box::new(base),
            })
        }
        "d" => {
            let pr = node.child("dPr");
            let beg = pr
                .and_then(|p| p.child("begChr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("(")
                .to_string();
            let end = pr
                .and_then(|p| p.child("endChr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or(")")
                .to_string();
            // ECMA-376 §22.1.2.95: default `sepChr` when omitted is "|".
            let sep = pr
                .and_then(|p| p.child("sepChr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("|");
            let mut inner_items = Vec::new();
            for (idx, e) in node.children_by("e").enumerate() {
                if idx > 0 && !sep.is_empty() {
                    inner_items.push(OmmlNode::Run(sep.to_string()));
                }
                inner_items.push(parse_omml_children(e));
            }
            let inner = if inner_items.len() == 1 {
                inner_items.remove(0)
            } else {
                OmmlNode::Row(inner_items)
            };
            Some(OmmlNode::Delim {
                beg,
                end,
                inner: Box::new(inner),
            })
        }
        "acc" => {
            // ECMA-376 §22.1.2.1: default accent character is combining circumflex (U+0302).
            let chr = node
                .child("accPr")
                .and_then(|p| p.child("chr"))
                .and_then(|c| c.attr("val"))
                .filter(|s| !s.is_empty())
                .unwrap_or("\u{0302}")
                .to_string();
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Acc {
                chr,
                base: Box::new(base),
            })
        }
        "bar" => {
            // ECMA-376 §22.1.2.7: default `barPr/pos` is `"top"`.
            let pos = node
                .child("barPr")
                .and_then(|p| p.child("pos"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("top");
            let top = !pos.eq_ignore_ascii_case("bot");
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Bar {
                top,
                base: Box::new(base),
            })
        }
        "func" => {
            let name = node
                .child("fName")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            let arg = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Func {
                name: Box::new(name),
                arg: Box::new(arg),
            })
        }
        "limLow" | "limUpp" => {
            let is_upper = node.tag == "limUpp";
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            let lim = node
                .child("lim")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::Lim {
                is_upper,
                base: Box::new(base),
                lim: Box::new(lim),
            })
        }
        "sPre" => {
            let sub = node
                .child("sub")
                .map(parse_omml_children)
                .filter(|s| !matches!(s, OmmlNode::Row(v) if v.is_empty()))
                .map(Box::new);
            let sup = node
                .child("sup")
                .map(parse_omml_children)
                .filter(|s| !matches!(s, OmmlNode::Row(v) if v.is_empty()))
                .map(Box::new);
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::PreSubSup {
                sub,
                sup,
                base: Box::new(base),
            })
        }
        "groupChr" => {
            let pr = node.child("groupChrPr");
            let pos_top = pr
                .and_then(|p| p.child("pos"))
                .and_then(|c| c.attr("val"))
                .is_some_and(|v| v.eq_ignore_ascii_case("top"));
            let default_chr = if pos_top { "\u{23DE}" } else { "\u{23DF}" };
            let chr = pr
                .and_then(|p| p.child("chr"))
                .and_then(|c| c.attr("val"))
                .filter(|s| !s.is_empty())
                .unwrap_or(default_chr)
                .to_string();
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::GroupChr {
                chr,
                pos_top,
                base: Box::new(base),
            })
        }
        "borderBox" => {
            let pr = node.child("borderBoxPr");
            let parse_hide = |tag: &str| -> bool {
                pr.and_then(|p| p.child(tag))
                    .and_then(|c| c.attr_bool("val").or(Some(true)))
                    .unwrap_or(false)
            };
            let base = node
                .child("e")
                .map(parse_omml_children)
                .unwrap_or_else(|| OmmlNode::Row(Vec::new()));
            Some(OmmlNode::BorderBox {
                base: Box::new(base),
                hide_top: parse_hide("hideTop"),
                hide_bot: parse_hide("hideBot"),
                hide_left: parse_hide("hideLeft"),
                hide_right: parse_hide("hideRight"),
            })
        }
        "box" | "phant" => node.child("e").map(parse_omml_children),
        "m" => {
            let mut col_aligns = Vec::new();
            if let Some(mcs) = node.child("mPr").and_then(|p| p.child("mcs")) {
                for mc in mcs.children_by("mc") {
                    if let Some(mc_pr) = mc.child("mcPr") {
                        let count = mc_pr
                            .child("count")
                            .and_then(|c| c.attr("val"))
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 64);
                        let align = match mc_pr.child("mcJc").and_then(|j| j.attr("val")) {
                            Some("left") => MathColAlign::Left,
                            Some("right") => MathColAlign::Right,
                            _ => MathColAlign::Center,
                        };
                        for _ in 0..count {
                            col_aligns.push(align);
                        }
                    }
                }
            }
            let mut rows = Vec::new();
            for mr in node.children_by("mr") {
                let mut cells = Vec::new();
                for e in mr.children_by("e") {
                    cells.push(parse_omml_children(e));
                }
                rows.push(cells);
            }
            if rows.is_empty() {
                None
            } else {
                Some(OmmlNode::Matrix { rows, col_aligns })
            }
        }
        "eqArr" => {
            let rows: Vec<Vec<OmmlNode>> = node
                .children_by("e")
                .map(|e| vec![parse_omml_children(e)])
                .collect();
            if rows.is_empty() {
                None
            } else {
                Some(OmmlNode::Matrix {
                    rows,
                    col_aligns: vec![MathColAlign::Left],
                })
            }
        }
        _ => None,
    }
}

/// Find the first DrawingML `<a:rPr>` carrying font size or color inside an OMML math subtree
/// (e.g. `<a14:m><m:oMath>...<a:rPr sz="2800">...</a:rPr>`) so PPTX inline equations inherit
/// the authored font size and color instead of falling back to 18pt black.
fn find_first_omml_rpr(node: &XmlNode) -> Option<RunProps> {
    for ch in &node.children {
        if ch.tag == "rPr" {
            let rpr = parse_run_props(ch);
            if rpr.size_hundredths_pt.is_some() || rpr.color.is_some() {
                return Some(rpr);
            }
        }
        if let Some(found) = find_first_omml_rpr(ch) {
            return Some(found);
        }
    }
    None
}

fn parse_para_child_runs(ch: &XmlNode, runs: &mut Vec<TextRun>) {
    match ch.tag.as_str() {
        "r" | "fld" => {
            let rpr = ch.child("rPr").map(parse_run_props).unwrap_or_default();
            let text = ch.child("t").map(|t| t.text.clone()).unwrap_or_default();
            let field_type = if ch.tag == "fld" {
                ch.attr("type").map(String::from)
            } else {
                None
            };
            runs.push(TextRun {
                text,
                rpr,
                is_break: false,
                is_tab: false,
                field_type,
                math: None,
            });
        }
        "br" => {
            let rpr = ch.child("rPr").map(parse_run_props).unwrap_or_default();
            runs.push(TextRun {
                text: String::new(),
                rpr,
                is_break: true,
                is_tab: false,
                field_type: None,
                math: None,
            });
        }
        "tab" => {
            let rpr = ch.child("rPr").map(parse_run_props).unwrap_or_default();
            runs.push(TextRun {
                text: "\t".to_string(),
                rpr,
                is_break: false,
                is_tab: true,
                field_type: None,
                math: None,
            });
        }
        "oMath" | "oMathPara" => {
            if let Some(omml) = parse_omml_node(ch) {
                runs.push(TextRun {
                    text: String::new(),
                    rpr: find_first_omml_rpr(ch).unwrap_or_default(),
                    is_break: false,
                    is_tab: false,
                    field_type: None,
                    math: Some(omml),
                });
            }
        }
        "m" => {
            // `<a14:m>` math wrapper inside PPTX paragraph
            for mc in &ch.children {
                if (mc.tag == "oMath" || mc.tag == "oMathPara")
                    && let Some(omml) = parse_omml_node(mc)
                {
                    runs.push(TextRun {
                        text: String::new(),
                        rpr: find_first_omml_rpr(mc).unwrap_or_default(),
                        is_break: false,
                        is_tab: false,
                        field_type: None,
                        math: Some(omml),
                    });
                }
            }
        }
        "AlternateContent" => {
            let before = runs.len();
            for choice in ch.children_by("Choice") {
                if is_mc_choice_supported(choice.attr("Requires")) {
                    for bc in &choice.children {
                        parse_para_child_runs(bc, runs);
                    }
                    if runs.len() > before {
                        break;
                    }
                }
            }
            if runs.len() == before
                && let Some(fallback) = ch.child("Fallback")
            {
                for bc in &fallback.children {
                    parse_para_child_runs(bc, runs);
                }
            }
        }
        _ => {}
    }
}

fn parse_text_body(tb: &XmlNode, rels: &HashMap<String, RelEntry>) -> TextBody {
    let body_pr = tb.child("bodyPr").map(parse_body_pr).unwrap_or_default();
    let lst_style = tb
        .child("lstStyle")
        .map(|n| parse_text_style_levels(n, rels))
        .unwrap_or_default();

    let mut paragraphs = Vec::new();
    for pnode in tb.children_by("p") {
        let ppr = pnode
            .child("pPr")
            .map(|p| parse_para_props(p, rels))
            .unwrap_or_default();
        let end_rpr = pnode
            .child("endParaRPr")
            .map(parse_run_props)
            .unwrap_or_default();

        let mut runs = Vec::new();
        for ch in &pnode.children {
            parse_para_child_runs(ch, &mut runs);
        }
        paragraphs.push(TextParagraph { ppr, runs, end_rpr });
    }

    TextBody {
        body_pr,
        lst_style,
        paragraphs,
    }
}

// ---------------------------------------------------------------------------
// Slide Transitions (`p:transition`) & Animations (`p:timing`)
// ---------------------------------------------------------------------------

fn parse_slide_animation(slide_root: &XmlNode) -> SlideAnimationModel {
    let mut model = SlideAnimationModel::default();

    if let Some(tr) = slide_root.child("transition") {
        model.transition_speed = tr.attr("spd").map(String::from);
        model.transition_dur_ms = tr.attr_u32("dur");
        model.advance_on_click = tr.attr_bool("advClick");
        model.advance_after_ms = tr.attr_u32("advTm");

        for ch in &tr.children {
            if ch.tag != "extLst" && ch.tag != "sndAc" {
                model.transition_kind = Some(ch.tag.clone());
                break;
            }
        }
    }

    if let Some(timing) = slide_root.child("timing") {
        collect_timing_effects(timing, &mut model.effects);
    }

    model
}

fn collect_timing_effects(node: &XmlNode, out: &mut Vec<AnimationEffect>) {
    // Detect preset effect wrapper `<p:par><p:cTn presetClass="..." presetID="..." ...>`
    if node.tag == "par"
        && let Some(ctn) = node.child("cTn")
        && (ctn.attr("presetClass").is_some() || ctn.attr("presetID").is_some())
    {
        let mut eff = AnimationEffect {
            preset_class: ctn.attr("presetClass").map(String::from),
            preset_id: ctn.attr_u32("presetID"),
            preset_subtype: ctn.attr_u32("presetSubtype"),
            node_type: ctn.attr("nodeType").map(String::from),
            delay_ms: ctn
                .child("stCondLst")
                .and_then(|l| l.child("cond"))
                .and_then(|c| c.attr_u32("delay")),
            dur_ms: ctn.attr_u32("dur"),
            ..AnimationEffect::default()
        };

        // Extract behavior details from descendants (`animEffect`, `cBhvr`, `spTgt`)
        extract_behavior_details(ctn, &mut eff);
        out.push(eff);
        return;
    }

    for ch in &node.children {
        collect_timing_effects(ch, out);
    }
}

fn extract_behavior_details(node: &XmlNode, eff: &mut AnimationEffect) {
    if node.tag == "animEffect" {
        if eff.filter.is_none() {
            eff.filter = node.attr("filter").map(String::from);
        }
        if eff.transition.is_none() {
            eff.transition = node.attr("transition").map(String::from);
        }
    }
    if node.tag == "cBhvr" {
        if eff.dur_ms.is_none() {
            eff.dur_ms = node.child("cTn").and_then(|c| c.attr_u32("dur"));
        }
        if eff.target_spid.is_none() {
            eff.target_spid = node
                .child("tgtEl")
                .and_then(|t| t.child("spTgt"))
                .and_then(|s| s.attr("spid"))
                .map(String::from);
        }
    }
    for ch in &node.children {
        extract_behavior_details(ch, eff);
    }
}
