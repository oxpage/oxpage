//! Pure-Rust OpenDocument Format (ODF 1.2 / 1.3) frontends for `.odt` (Writer),
//! `.ods` (Calc), and `.odp` (Impress) feeding directly into the unified `oxpage` pipeline.

use crate::LegacyError;
use crate::csv_loader::ensure_default_styles;
use oxpage_model::{
    Alignment, Block, BreakKind, Document, Drawing, LimitError, ParaItem, ParaProps, Paragraph,
    Rgba, Run, RunContent, RunProps, Section, SectionProps, SecurityLimits, Table, TableCell,
    TableRow, TableWidth, VMerge, validate_cell_count,
};
use oxpage_pptx::{
    BodyProps, ColorSpec, GeometrySpec, ParaProps as PptParaProps, PictureNode, PptxFill,
    PresentationDoc, RunProps as PptRunProps, ShapeNode, Slide, SlideElement, TextAlign, TextBody,
    TextParagraph, TextRun, TextStyleLevels, ThemeData, Transform2D,
};
use oxpage_xlsx::{
    CellCoord, CellRange, CellRawValue, CellRecord, Workbook, Worksheet, format_general,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use zip::ZipArchive;

/// Detected OpenDocument family from a ZIP container's `mimetype` or `content.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OdfKind {
    Odt,
    Ods,
    Odp,
}

/// Detect whether `bytes` is an OpenDocument ZIP archive (`.odt`, `.ods`, `.odp`).
pub fn detect_odf_kind(bytes: &[u8]) -> Option<OdfKind> {
    if !bytes.starts_with(b"PK\x03\x04") {
        return None;
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    if let Ok(mut mf) = zip.by_name("mimetype") {
        let mut s = String::new();
        let _ = mf.by_ref().take(256).read_to_string(&mut s);
        let t = s.trim();
        if t.contains("opendocument.text") {
            return Some(OdfKind::Odt);
        }
        if t.contains("opendocument.spreadsheet") {
            return Some(OdfKind::Ods);
        }
        if t.contains("opendocument.presentation") {
            return Some(OdfKind::Odp);
        }
    }
    if let Ok(mut cf) = zip.by_name("content.xml") {
        let mut head = String::new();
        let _ = cf.by_ref().take(4096).read_to_string(&mut head);
        if head.contains("<office:text") {
            return Some(OdfKind::Odt);
        }
        if head.contains("<office:spreadsheet") {
            return Some(OdfKind::Ods);
        }
        if head.contains("<office:presentation") {
            return Some(OdfKind::Odp);
        }
    }
    None
}

fn validate_odf_zip_budget(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    limits: &SecurityLimits,
) -> Result<(), LegacyError> {
    let mut total_uncompressed = 0u64;
    for i in 0..zip.len() {
        let entry = zip
            .by_index(i)
            .map_err(|e| LegacyError::Corrupted(format!("ODF zip entry {i}: {e}")))?;
        total_uncompressed = oxpage_model::validate_zip_entry_budget(
            entry.name(),
            entry.compressed_size(),
            entry.size(),
            i + 1,
            total_uncompressed,
            limits,
        )?;
    }
    Ok(())
}

fn decode_odf_general_ref(g: &quick_xml::events::BytesRef<'_>) -> String {
    let name = String::from_utf8_lossy(g.as_ref());
    if let Ok(Some(ch)) = g.resolve_char_ref() {
        return ch.to_string();
    }
    match name.as_ref() {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        "nbsp" => "\u{00A0}".to_string(),
        _ => format!("&{name};"),
    }
}

fn read_zip_entry_limited(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limits: &SecurityLimits,
) -> Result<Option<Vec<u8>>, LegacyError> {
    let Ok(mut entry) = zip.by_name(name) else {
        return Ok(None);
    };
    if entry.size() > limits.max_entry_uncompressed_bytes {
        return Err(LegacyError::Limit(LimitError::EntryTooLarge {
            name: name.to_string(),
            size: entry.size(),
            limit: limits.max_entry_uncompressed_bytes,
        }));
    }
    let cap = (limits.max_entry_uncompressed_bytes as usize).min(64 * 1024 * 1024);
    let mut buf = Vec::new();
    entry
        .by_ref()
        .take(cap as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| LegacyError::Corrupted(format!("ODF zip read {name}: {e}")))?;
    if buf.len() > cap {
        return Err(LegacyError::Limit(LimitError::EntryTooLarge {
            name: name.to_string(),
            size: buf.len() as u64,
            limit: limits.max_entry_uncompressed_bytes,
        }));
    }
    Ok(Some(buf))
}

fn local_name(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|&b| b == b':') {
        Some(pos) => &raw[pos + 1..],
        None => raw,
    }
}

fn attr_str(e: &quick_xml::events::BytesStart<'_>, wanted: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == wanted {
            return Some(String::from_utf8_lossy(attr.value.as_ref()).into_owned());
        }
    }
    None
}

/// Parse an ODF CSS-like length (`"21cm"`, `"8.5in"`, `"12pt"`, `"210mm"`) into typographic points.
fn parse_length_pt(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if let Some(v) = s.strip_suffix("pt") {
        v.trim().parse::<f64>().ok()
    } else if let Some(v) = s.strip_suffix("in") {
        v.trim().parse::<f64>().ok().map(|x| x * 72.0)
    } else if let Some(v) = s.strip_suffix("cm") {
        v.trim().parse::<f64>().ok().map(|x| x * 72.0 / 2.54)
    } else if let Some(v) = s.strip_suffix("mm") {
        v.trim().parse::<f64>().ok().map(|x| x * 72.0 / 25.4)
    } else if let Some(v) = s.strip_suffix("px") {
        v.trim().parse::<f64>().ok().map(|x| x * 0.75)
    } else {
        s.parse::<f64>().ok()
    }
}

fn pt_to_twips(pt: f64) -> i32 {
    (pt * 20.0).round() as i32
}

fn pt_to_emu(pt: f64) -> i64 {
    (pt * 12_700.0).round() as i64
}

#[derive(Debug, Clone, Default)]
struct OdfStyle {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    size_pt: Option<f64>,
    color_hex: Option<String>,
    font_name: Option<String>,
    align: Option<Alignment>,
    space_before_twips: Option<i32>,
    space_after_twips: Option<i32>,
    indent_left_twips: Option<i32>,
}

fn parse_odf_styles(xml: &[u8], styles: &mut HashMap<String, OdfStyle>, sec: &mut SectionProps) {
    let mut r = Reader::from_reader(xml);
    r.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_style = OdfStyle::default();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let qn = e.name();
                let is_empty = matches!(ev, Event::Empty(_));
                match local_name(qn.as_ref()) {
                    b"style" => {
                        cur_name = attr_str(e, b"name");
                        cur_style = OdfStyle::default();
                        if is_empty && let Some(name) = cur_name.take() {
                            styles.insert(name, cur_style.clone());
                        }
                    }
                    b"text-properties" => {
                        if let Some(w) = attr_str(e, b"font-weight") {
                            cur_style.bold = Some(w == "bold" || w == "700" || w == "800");
                        }
                        if let Some(st) = attr_str(e, b"font-style") {
                            cur_style.italic = Some(st == "italic" || st == "oblique");
                        }
                        if let Some(ul) = attr_str(e, b"text-underline-style") {
                            cur_style.underline = Some(ul != "none");
                        }
                        if let Some(sz) =
                            attr_str(e, b"font-size").and_then(|s| parse_length_pt(&s))
                        {
                            cur_style.size_pt = Some(sz);
                        }
                        if let Some(col) = attr_str(e, b"color") {
                            let hex = col.trim().trim_start_matches('#').to_ascii_uppercase();
                            if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                                cur_style.color_hex = Some(hex);
                            }
                        }
                        if let Some(fnm) =
                            attr_str(e, b"font-name").or_else(|| attr_str(e, b"font-family"))
                        {
                            cur_style.font_name = Some(fnm.trim_matches(['\'', '"']).to_string());
                        }
                    }
                    b"paragraph-properties" => {
                        if let Some(al) = attr_str(e, b"text-align") {
                            cur_style.align = match al.as_str() {
                                "center" => Some(Alignment::Center),
                                "end" | "right" => Some(Alignment::Right),
                                "justify" => Some(Alignment::Both),
                                "start" | "left" => Some(Alignment::Left),
                                _ => None,
                            };
                        }
                        if let Some(mt) =
                            attr_str(e, b"margin-top").and_then(|s| parse_length_pt(&s))
                        {
                            cur_style.space_before_twips = Some(pt_to_twips(mt).max(0));
                        }
                        if let Some(mb) =
                            attr_str(e, b"margin-bottom").and_then(|s| parse_length_pt(&s))
                        {
                            cur_style.space_after_twips = Some(pt_to_twips(mb).max(0));
                        }
                        if let Some(ml) =
                            attr_str(e, b"margin-left").and_then(|s| parse_length_pt(&s))
                        {
                            cur_style.indent_left_twips = Some(pt_to_twips(ml));
                        }
                    }
                    b"page-layout-properties" => {
                        if let Some(w) =
                            attr_str(e, b"page-width").and_then(|s| parse_length_pt(&s))
                        {
                            sec.width_twips = pt_to_twips(w).max(1440);
                        }
                        if let Some(h) =
                            attr_str(e, b"page-height").and_then(|s| parse_length_pt(&s))
                        {
                            sec.height_twips = pt_to_twips(h).max(1440);
                        }
                        if let Some(ml) =
                            attr_str(e, b"margin-left").and_then(|s| parse_length_pt(&s))
                        {
                            sec.margin_left = pt_to_twips(ml).max(0);
                        }
                        if let Some(mr) =
                            attr_str(e, b"margin-right").and_then(|s| parse_length_pt(&s))
                        {
                            sec.margin_right = pt_to_twips(mr).max(0);
                        }
                        if let Some(mt) =
                            attr_str(e, b"margin-top").and_then(|s| parse_length_pt(&s))
                        {
                            sec.margin_top = pt_to_twips(mt).max(0);
                        }
                        if let Some(mb) =
                            attr_str(e, b"margin-bottom").and_then(|s| parse_length_pt(&s))
                        {
                            sec.margin_bottom = pt_to_twips(mb).max(0);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(ref e) => {
                if local_name(e.name().as_ref()) == b"style"
                    && let Some(name) = cur_name.take()
                {
                    styles.insert(name, cur_style.clone());
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
}

fn style_to_rpr(s: &OdfStyle, base: &RunProps) -> RunProps {
    let mut r = base.clone();
    if let Some(b) = s.bold {
        r.bold = Some(b);
    }
    if let Some(i) = s.italic {
        r.italic = Some(i);
    }
    if let Some(u) = s.underline {
        r.underline = if u { Some("single".into()) } else { None };
    }
    if let Some(sz) = s.size_pt {
        r.size_half_pt = Some((sz * 2.0).round().clamp(4.0, 288.0) as i32);
    }
    if let Some(ref c) = s.color_hex {
        r.color = Some(c.clone());
    }
    if let Some(ref f) = s.font_name {
        r.ascii_font = Some(f.clone());
        r.hansi_font = Some(f.clone());
        r.east_asia_font = Some(f.clone());
    }
    r
}

/// Parse an OpenDocument Text (`.odt`) archive into `oxpage_model::Document`.
pub fn parse_odt_bytes(bytes: &[u8]) -> Result<Document, LegacyError> {
    parse_odt_bytes_with_limits(bytes, &SecurityLimits::default())
}

pub fn parse_odt_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Document, LegacyError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| LegacyError::InvalidFormat(format!("invalid .odt ZIP: {e}")))?;
    validate_odf_zip_budget(&mut zip, limits)?;
    let content = read_zip_entry_limited(&mut zip, "content.xml", limits)?
        .ok_or_else(|| LegacyError::MissingStream("content.xml".into()))?;
    let styles_xml = read_zip_entry_limited(&mut zip, "styles.xml", limits)?;

    let mut styles: HashMap<String, OdfStyle> = HashMap::new();
    let mut sec = SectionProps::default();
    if let Some(ref sx) = styles_xml {
        parse_odf_styles(sx, &mut styles, &mut sec);
    }
    parse_odf_styles(&content, &mut styles, &mut sec);

    let mut doc = Document::default();
    let mut blocks: Vec<Block> = Vec::new();
    let mut r = Reader::from_reader(content.as_slice());
    r.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut in_body = false;
    let mut in_list_item = false;
    let mut list_item_prefixed = false;
    let mut cur_para: Option<(ParaProps, RunProps, Vec<ParaItem>)> = None;
    let mut span_stack: Vec<RunProps> = Vec::new();
    let mut frame_size_emu: (i64, i64) = (2_743_200, 1_828_800);

    // Table state
    let mut in_table = false;
    let mut table_rows: Vec<TableRow> = Vec::new();
    let mut cur_row: Vec<TableCell> = Vec::new();
    let mut cur_cell: Option<(usize, Vec<Block>)> = None;

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"text" => in_body = true,
                    b"list-item" if in_body => {
                        in_list_item = true;
                        list_item_prefixed = false;
                    }
                    b"table" if in_body => {
                        in_table = true;
                        table_rows.clear();
                    }
                    b"table-row" if in_table => {
                        cur_row.clear();
                    }
                    b"table-cell" if in_table => {
                        let span = attr_str(e, b"number-columns-spanned")
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(1)
                            .max(1);
                        cur_cell = Some((span, Vec::new()));
                    }
                    b"p" | b"h" if in_body => {
                        let is_h = local_name(qn.as_ref()) == b"h";
                        let mut ppr = ParaProps::default();
                        let mut rpr = RunProps {
                            size_half_pt: Some(22),
                            ..RunProps::default()
                        };
                        if is_h {
                            let lvl = attr_str(e, b"outline-level")
                                .and_then(|s| s.parse::<u8>().ok())
                                .unwrap_or(1)
                                .clamp(1, 6);
                            ppr.outline_lvl = Some(i32::from(lvl - 1));
                            ppr.space_before_twips = Some(160);
                            ppr.space_after_twips = Some(80);
                            rpr.bold = Some(true);
                            rpr.size_half_pt = Some(match lvl {
                                1 => 36,
                                2 => 30,
                                3 => 26,
                                _ => 24,
                            });
                        }
                        if let Some(sn) = attr_str(e, b"style-name")
                            && let Some(st) = styles.get(&sn)
                        {
                            if let Some(al) = st.align {
                                ppr.jc = Some(al);
                            }
                            if let Some(sb) = st.space_before_twips {
                                ppr.space_before_twips = Some(sb);
                            }
                            if let Some(sa) = st.space_after_twips {
                                ppr.space_after_twips = Some(sa);
                            }
                            if let Some(li) = st.indent_left_twips {
                                ppr.indent_left_twips = Some(li);
                            }
                            rpr = style_to_rpr(st, &rpr);
                        }
                        let mut items = Vec::new();
                        if in_list_item && !list_item_prefixed {
                            list_item_prefixed = true;
                            ppr.indent_left_twips = Some(ppr.indent_left_twips.unwrap_or(360));
                            items.push(ParaItem::Run(Run {
                                rpr: rpr.clone(),
                                content: RunContent::Text("• ".into()),
                            }));
                        }
                        cur_para = Some((ppr, rpr, items));
                        span_stack.clear();
                    }
                    b"span" if cur_para.is_some() => {
                        let base = span_stack
                            .last()
                            .or_else(|| cur_para.as_ref().map(|(_, r, _)| r))
                            .cloned()
                            .unwrap_or_default();
                        let next = attr_str(e, b"style-name")
                            .and_then(|sn| styles.get(&sn))
                            .map(|st| style_to_rpr(st, &base))
                            .unwrap_or(base);
                        span_stack.push(next);
                    }
                    b"frame" if in_body => {
                        let w = attr_str(e, b"width")
                            .and_then(|s| parse_length_pt(&s))
                            .map(pt_to_emu)
                            .unwrap_or(2_743_200);
                        let h = attr_str(e, b"height")
                            .and_then(|s| parse_length_pt(&s))
                            .map(pt_to_emu)
                            .unwrap_or(1_828_800);
                        frame_size_emu = (w.max(100_000), h.max(100_000));
                    }
                    b"image" if cur_para.is_some() => {
                        if let Some(href) = attr_str(e, b"href") {
                            if !doc.media.contains_key(&href)
                                && let Some(img_bytes) =
                                    read_zip_entry_limited(&mut zip, &href, limits)?
                                && !img_bytes.is_empty()
                            {
                                doc.media.insert(href.clone(), img_bytes);
                            }
                            if doc.media.contains_key(&href)
                                && let Some((_, _, ref mut items)) = cur_para
                            {
                                items.push(ParaItem::Run(Run {
                                    rpr: RunProps::default(),
                                    content: RunContent::Drawing(Drawing {
                                        inline: true,
                                        cx_emu: frame_size_emu.0,
                                        cy_emu: frame_size_emu.1,
                                        rid: Some(href),
                                        ..Drawing::default()
                                    }),
                                }));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"s" if cur_para.is_some() => {
                        let count = attr_str(e, b"c")
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(1)
                            .min(64);
                        if let Some((_, ref base_rpr, ref mut items)) = cur_para {
                            let rpr = span_stack.last().unwrap_or(base_rpr).clone();
                            items.push(ParaItem::Run(Run {
                                rpr,
                                content: RunContent::Text(" ".repeat(count)),
                            }));
                        }
                    }
                    b"tab" if cur_para.is_some() => {
                        if let Some((_, ref base_rpr, ref mut items)) = cur_para {
                            let rpr = span_stack.last().unwrap_or(base_rpr).clone();
                            items.push(ParaItem::Run(Run {
                                rpr,
                                content: RunContent::Tab,
                            }));
                        }
                    }
                    b"line-break" if cur_para.is_some() => {
                        if let Some((_, _, ref mut items)) = cur_para {
                            items.push(ParaItem::Run(Run {
                                rpr: RunProps::default(),
                                content: RunContent::Break(BreakKind::Line),
                            }));
                        }
                    }
                    b"image" if cur_para.is_some() => {
                        if let Some(href) = attr_str(e, b"href") {
                            if !doc.media.contains_key(&href)
                                && let Some(img_bytes) =
                                    read_zip_entry_limited(&mut zip, &href, limits)?
                                && !img_bytes.is_empty()
                            {
                                doc.media.insert(href.clone(), img_bytes);
                            }
                            if doc.media.contains_key(&href)
                                && let Some((_, _, ref mut items)) = cur_para
                            {
                                items.push(ParaItem::Run(Run {
                                    rpr: RunProps::default(),
                                    content: RunContent::Drawing(Drawing {
                                        inline: true,
                                        cx_emu: frame_size_emu.0,
                                        cy_emu: frame_size_emu.1,
                                        rid: Some(href),
                                        ..Drawing::default()
                                    }),
                                }));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(ref e) if cur_para.is_some() => {
                if let Ok(txt) = e.xml_content()
                    && !txt.is_empty()
                    && let Some((_, ref base_rpr, ref mut items)) = cur_para
                {
                    let rpr = span_stack.last().unwrap_or(base_rpr).clone();
                    items.push(ParaItem::Run(Run {
                        rpr,
                        content: RunContent::Text(txt.into_owned()),
                    }));
                }
            }
            Event::GeneralRef(ref g) if cur_para.is_some() => {
                let decoded = decode_odf_general_ref(g);
                if !decoded.is_empty()
                    && let Some((_, ref base_rpr, ref mut items)) = cur_para
                {
                    let rpr = span_stack.last().unwrap_or(base_rpr).clone();
                    items.push(ParaItem::Run(Run {
                        rpr,
                        content: RunContent::Text(decoded),
                    }));
                }
            }
            Event::End(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"text" => in_body = false,
                    b"list-item" => in_list_item = false,
                    b"span" => {
                        span_stack.pop();
                    }
                    b"p" | b"h" => {
                        if let Some((ppr, rpr_default, items)) = cur_para.take() {
                            let para = Block::Paragraph(Paragraph {
                                ppr,
                                rpr_default,
                                items,
                                ..Paragraph::default()
                            });
                            if let Some((_, ref mut cell_blocks)) = cur_cell {
                                cell_blocks.push(para);
                            } else {
                                blocks.push(para);
                            }
                        }
                    }
                    b"table-cell" if in_table => {
                        if let Some((span, cell_blocks)) = cur_cell.take() {
                            cur_row.push(TableCell {
                                blocks: cell_blocks,
                                grid_span: span,
                                vmerge: VMerge::None,
                                ..TableCell::default()
                            });
                        }
                    }
                    b"table-row" if in_table => {
                        if !cur_row.is_empty() {
                            table_rows.push(TableRow {
                                cells: std::mem::take(&mut cur_row),
                                ..TableRow::default()
                            });
                        }
                    }
                    b"table" if in_table => {
                        in_table = false;
                        if !table_rows.is_empty() {
                            let ncols = table_rows
                                .iter()
                                .map(|row| row.cells.iter().map(|c| c.grid_span.max(1)).sum())
                                .max()
                                .unwrap_or(1)
                                .max(1);
                            let col_w = (9000 / ncols as i32).max(900);
                            for row in &mut table_rows {
                                for cell in &mut row.cells {
                                    cell.width =
                                        TableWidth::Dxa(col_w * (cell.grid_span.max(1) as i32));
                                }
                            }
                            blocks.push(Block::Table(Table {
                                grid_cols_twips: vec![col_w; ncols],
                                rows: std::mem::take(&mut table_rows),
                                ..Table::default()
                            }));
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    doc.sections.push(Section { props: sec, blocks });
    Ok(doc)
}

/// Parse an OpenDocument Spreadsheet (`.ods`) archive into `oxpage_xlsx::Workbook`.
pub fn parse_ods_bytes(bytes: &[u8]) -> Result<Workbook, LegacyError> {
    parse_ods_bytes_with_limits(bytes, &SecurityLimits::default())
}

pub fn parse_ods_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Workbook, LegacyError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| LegacyError::InvalidFormat(format!("invalid .ods ZIP: {e}")))?;
    validate_odf_zip_budget(&mut zip, limits)?;
    let content = read_zip_entry_limited(&mut zip, "content.xml", limits)?
        .ok_or_else(|| LegacyError::MissingStream("content.xml".into()))?;

    let mut wb = Workbook::default();
    ensure_default_styles(&mut wb);

    let mut r = Reader::from_reader(content.as_slice());
    r.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut cur_ws: Option<Worksheet> = None;
    let mut row_idx: u32 = 0;
    let mut row_repeat: u32 = 1;
    let mut col_idx: u32 = 0;
    let mut in_row = false;

    // Active cell state
    let mut in_cell = false;
    let mut cell_repeat: u32 = 1;
    let mut cell_col_span: u32 = 1;
    let mut cell_row_span: u32 = 1;
    let mut cell_val_type: Option<String> = None;
    let mut cell_num_val: Option<f64> = None;
    let mut cell_bool_val: Option<bool> = None;
    let mut cell_date_val: Option<String> = None;
    let mut cell_text = String::new();
    let mut in_cell_p = false;
    let mut total_cells: usize = 0;

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"table" => {
                        let name = attr_str(e, b"name")
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("Sheet{}", wb.sheets.len() + 1));
                        let mut ws = Worksheet {
                            name,
                            ..Worksheet::default()
                        };
                        ws.sheet_id = (wb.sheets.len() + 1) as u32;
                        cur_ws = Some(ws);
                        row_idx = 0;
                    }
                    b"table-row" if cur_ws.is_some() => {
                        in_row = true;
                        col_idx = 0;
                        row_repeat = attr_str(e, b"number-rows-repeated")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(1)
                            .clamp(1, 1024);
                    }
                    b"table-cell" | b"covered-table-cell" if in_row => {
                        let is_covered = local_name(qn.as_ref()) == b"covered-table-cell";
                        let rep = attr_str(e, b"number-columns-repeated")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(1)
                            .clamp(1, 256);
                        if is_covered {
                            col_idx = col_idx.saturating_add(rep);
                        } else {
                            in_cell = true;
                            cell_repeat = rep;
                            cell_col_span = attr_str(e, b"number-columns-spanned")
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or(1)
                                .max(1);
                            cell_row_span = attr_str(e, b"number-rows-spanned")
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or(1)
                                .max(1);
                            cell_val_type = attr_str(e, b"value-type");
                            cell_num_val =
                                attr_str(e, b"value").and_then(|s| s.parse::<f64>().ok());
                            cell_bool_val = attr_str(e, b"boolean-value").map(|s| s == "true");
                            cell_date_val = attr_str(e, b"date-value");
                            cell_text.clear();
                        }
                    }
                    b"p" if in_cell => {
                        if !cell_text.is_empty() {
                            cell_text.push('\n');
                        }
                        in_cell_p = true;
                    }
                    _ => {}
                }
            }
            Event::Empty(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"table-cell" | b"covered-table-cell" if in_row => {
                        let is_covered = local_name(qn.as_ref()) == b"covered-table-cell";
                        let rep = attr_str(e, b"number-columns-repeated")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(1)
                            .max(1);
                        if is_covered {
                            col_idx = col_idx.saturating_add(rep);
                        } else {
                            let val_type = attr_str(e, b"value-type");
                            let num_val = attr_str(e, b"value").and_then(|s| s.parse::<f64>().ok());
                            let bool_val = attr_str(e, b"boolean-value").map(|s| s == "true");
                            let date_val = attr_str(e, b"date-value");
                            let col_span = attr_str(e, b"number-columns-spanned")
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or(1)
                                .max(1);
                            let row_span = attr_str(e, b"number-rows-spanned")
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or(1)
                                .max(1);
                            let val_opt: Option<CellRawValue> = match val_type.as_deref() {
                                Some("float" | "currency" | "percentage") => {
                                    num_val.map(CellRawValue::Number)
                                }
                                Some("boolean") => bool_val.map(CellRawValue::Bool),
                                Some("date") => date_val.map(CellRawValue::InlineString),
                                _ => None,
                            };
                            if let (Some(ws), Some(raw_val)) = (cur_ws.as_mut(), val_opt) {
                                for dr in 0..row_repeat {
                                    for dc in 0..rep {
                                        let rr = row_idx.saturating_add(dr);
                                        let cc = col_idx.saturating_add(dc);
                                        total_cells = total_cells.saturating_add(1);
                                        validate_cell_count(total_cells, limits)?;
                                        let rec = CellRecord {
                                            raw_value: raw_val.clone(),
                                            style_id: 0,
                                            formula: None,
                                            display_text: match &raw_val {
                                                CellRawValue::Number(v) => format_general(*v),
                                                CellRawValue::InlineString(s) => s.clone(),
                                                CellRawValue::Bool(b) => {
                                                    if *b { "TRUE" } else { "FALSE" }.into()
                                                }
                                                _ => String::new(),
                                            },
                                        };
                                        ws.cells.insert(rr, cc, rec);
                                        if col_span > 1 || row_span > 1 {
                                            ws.merge_cells.push(CellRange {
                                                start: CellCoord::new(rr, cc),
                                                end: CellCoord::new(
                                                    rr.saturating_add(row_span - 1),
                                                    cc.saturating_add(col_span - 1),
                                                ),
                                            });
                                        }
                                    }
                                }
                            }
                            col_idx = col_idx.saturating_add(rep);
                        }
                    }
                    b"table-row" if cur_ws.is_some() => {
                        let rep = attr_str(e, b"number-rows-repeated")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(1)
                            .min(1024);
                        row_idx = row_idx.saturating_add(rep);
                    }
                    _ => {}
                }
            }
            Event::Text(ref e) if in_cell_p => {
                if let Ok(t) = e.xml_content() {
                    cell_text.push_str(&t);
                }
            }
            Event::GeneralRef(ref g) if in_cell_p => {
                cell_text.push_str(&decode_odf_general_ref(g));
            }
            Event::End(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"p" => in_cell_p = false,
                    b"table-cell" if in_cell => {
                        in_cell = false;
                        let val_opt: Option<CellRawValue> = match cell_val_type.as_deref() {
                            Some("float" | "currency" | "percentage") => {
                                cell_num_val.map(CellRawValue::Number)
                            }
                            Some("boolean") => cell_bool_val.map(CellRawValue::Bool),
                            Some("date") => {
                                if !cell_text.trim().is_empty() {
                                    Some(CellRawValue::InlineString(cell_text.trim().to_string()))
                                } else {
                                    cell_date_val.clone().map(CellRawValue::InlineString)
                                }
                            }
                            _ => {
                                let t = cell_text.trim();
                                if t.is_empty() {
                                    None
                                } else {
                                    Some(CellRawValue::InlineString(t.to_string()))
                                }
                            }
                        };

                        if let (Some(ws), Some(raw_val)) = (cur_ws.as_mut(), val_opt) {
                            for dr in 0..row_repeat {
                                for dc in 0..cell_repeat {
                                    let rr = row_idx.saturating_add(dr);
                                    let cc = col_idx.saturating_add(dc);
                                    total_cells = total_cells.saturating_add(1);
                                    validate_cell_count(total_cells, limits)?;
                                    let rec = CellRecord {
                                        raw_value: raw_val.clone(),
                                        style_id: 0,
                                        formula: None,
                                        display_text: match &raw_val {
                                            CellRawValue::Number(v) => format_general(*v),
                                            CellRawValue::InlineString(s) => s.clone(),
                                            CellRawValue::Bool(b) => {
                                                if *b { "TRUE" } else { "FALSE" }.into()
                                            }
                                            _ => String::new(),
                                        },
                                    };
                                    ws.cells.insert(rr, cc, rec);
                                    if cell_col_span > 1 || cell_row_span > 1 {
                                        ws.merge_cells.push(CellRange {
                                            start: CellCoord::new(rr, cc),
                                            end: CellCoord::new(
                                                rr.saturating_add(cell_row_span - 1),
                                                cc.saturating_add(cell_col_span - 1),
                                            ),
                                        });
                                    }
                                }
                            }
                        }
                        col_idx = col_idx.saturating_add(cell_repeat);
                    }
                    b"table-row" if in_row => {
                        in_row = false;
                        row_idx = row_idx.saturating_add(row_repeat);
                    }
                    b"table" => {
                        if let Some(mut ws) = cur_ws.take() {
                            ws.cells.finalize_compact();
                            wb.sheets.push(ws);
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if wb.sheets.is_empty() {
        wb.sheets.push(Worksheet {
            name: "Sheet1".into(),
            sheet_id: 1,
            ..Worksheet::default()
        });
    }
    Ok(wb)
}

/// Parse an OpenDocument Presentation (`.odp`) archive into `oxpage_pptx::PresentationDoc`.
pub fn parse_odp_bytes(bytes: &[u8]) -> Result<PresentationDoc, LegacyError> {
    parse_odp_bytes_with_limits(bytes, &SecurityLimits::default())
}

pub fn parse_odp_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<PresentationDoc, LegacyError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| LegacyError::InvalidFormat(format!("invalid .odp ZIP: {e}")))?;
    validate_odf_zip_budget(&mut zip, limits)?;
    let content = read_zip_entry_limited(&mut zip, "content.xml", limits)?
        .ok_or_else(|| LegacyError::MissingStream("content.xml".into()))?;
    let styles_xml = read_zip_entry_limited(&mut zip, "styles.xml", limits)?;

    let mut styles: HashMap<String, OdfStyle> = HashMap::new();
    let mut page_sec = SectionProps {
        width_twips: 14_400,  // 720 pt (10 in) default
        height_twips: 10_800, // 540 pt (7.5 in) default
        ..SectionProps::default()
    };
    if let Some(ref sx) = styles_xml {
        parse_odf_styles(sx, &mut styles, &mut page_sec);
    }
    parse_odf_styles(&content, &mut styles, &mut page_sec);

    let slide_w_emu = i64::from(page_sec.width_twips).saturating_mul(635);
    let slide_h_emu = i64::from(page_sec.height_twips).saturating_mul(635);

    let mut slides: Vec<Slide> = Vec::new();
    let mut media: HashMap<String, Vec<u8>> = HashMap::new();

    let mut r = Reader::from_reader(content.as_slice());
    r.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut cur_slide_elems: Option<Vec<SlideElement>> = None;
    let mut cur_xfrm: Option<Transform2D> = None;
    let mut cur_paras: Vec<TextParagraph> = Vec::new();
    let mut cur_runs: Vec<TextRun> = Vec::new();
    let mut cur_para_style: Option<OdfStyle> = None;
    let mut cur_span_style: Option<OdfStyle> = None;
    let mut in_p = false;
    let mut elem_seq: u32 = 1;

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"page" => {
                        cur_slide_elems = Some(Vec::new());
                    }
                    b"frame" | b"custom-shape" if cur_slide_elems.is_some() => {
                        let x = attr_str(e, b"x")
                            .and_then(|s| parse_length_pt(&s))
                            .map(pt_to_emu)
                            .unwrap_or(457_200);
                        let y = attr_str(e, b"y")
                            .and_then(|s| parse_length_pt(&s))
                            .map(pt_to_emu)
                            .unwrap_or(457_200);
                        let w = attr_str(e, b"width")
                            .and_then(|s| parse_length_pt(&s))
                            .map(pt_to_emu)
                            .unwrap_or(slide_w_emu * 4 / 5);
                        let h = attr_str(e, b"height")
                            .and_then(|s| parse_length_pt(&s))
                            .map(pt_to_emu)
                            .unwrap_or(1_200_000);
                        cur_xfrm = Some(Transform2D {
                            off_x: x,
                            off_y: y,
                            ext_cx: w.max(100_000),
                            ext_cy: h.max(100_000),
                            ..Transform2D::default()
                        });
                        cur_paras.clear();
                    }
                    b"p" if cur_xfrm.is_some() => {
                        in_p = true;
                        cur_runs.clear();
                        cur_para_style =
                            attr_str(e, b"style-name").and_then(|sn| styles.get(&sn).cloned());
                    }
                    b"span" if in_p => {
                        cur_span_style =
                            attr_str(e, b"style-name").and_then(|sn| styles.get(&sn).cloned());
                    }
                    b"image" if cur_xfrm.is_some() => {
                        if let Some(href) = attr_str(e, b"href") {
                            if !media.contains_key(&href)
                                && let Some(img_bytes) =
                                    read_zip_entry_limited(&mut zip, &href, limits)?
                                && !img_bytes.is_empty()
                            {
                                media.insert(href.clone(), img_bytes);
                            }
                            if media.contains_key(&href)
                                && let (Some(elems), Some(xfrm)) =
                                    (cur_slide_elems.as_mut(), cur_xfrm.clone())
                            {
                                elems.push(SlideElement::Picture(Box::new(PictureNode {
                                    id: elem_seq.to_string(),
                                    name: format!("ODP Picture {elem_seq}"),
                                    hidden: false,
                                    placeholder: None,
                                    xfrm,
                                    geometry: None,
                                    media_key: href,
                                    src_rect: [0.0; 4],
                                    alpha: 1.0,
                                    grayscale: false,
                                    ..PictureNode::default()
                                })));
                                elem_seq += 1;
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(ref e) => {
                if local_name(e.name().as_ref()) == b"image"
                    && cur_xfrm.is_some()
                    && let Some(href) = attr_str(e, b"href")
                {
                    if !media.contains_key(&href)
                        && let Some(img_bytes) = read_zip_entry_limited(&mut zip, &href, limits)?
                        && !img_bytes.is_empty()
                    {
                        media.insert(href.clone(), img_bytes);
                    }
                    if media.contains_key(&href)
                        && let (Some(elems), Some(xfrm)) =
                            (cur_slide_elems.as_mut(), cur_xfrm.clone())
                    {
                        elems.push(SlideElement::Picture(Box::new(PictureNode {
                            id: elem_seq.to_string(),
                            name: format!("ODP Picture {elem_seq}"),
                            hidden: false,
                            placeholder: None,
                            xfrm,
                            geometry: None,
                            media_key: href,
                            src_rect: [0.0; 4],
                            alpha: 1.0,
                            grayscale: false,
                            ..PictureNode::default()
                        })));
                        elem_seq += 1;
                    }
                }
            }
            Event::GeneralRef(ref g) if in_p => {
                let decoded = decode_odf_general_ref(g);
                if !decoded.is_empty() {
                    let st = cur_span_style.as_ref().or(cur_para_style.as_ref());
                    let sz_hundredths = st
                        .and_then(|s| s.size_pt)
                        .map(|pt| (pt * 100.0).round() as i32)
                        .unwrap_or(1800);
                    let fill = st
                        .and_then(|s| s.color_hex.as_deref())
                        .and_then(Rgba::from_hex)
                        .map(|c| PptxFill::Solid(ColorSpec::srgb(c)))
                        .or_else(|| {
                            Some(PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(
                                0x0F, 0x17, 0x2A,
                            ))))
                        });
                    cur_runs.push(TextRun {
                        text: decoded,
                        rpr: PptRunProps {
                            size_hundredths_pt: Some(sz_hundredths),
                            bold: st.and_then(|s| s.bold),
                            italic: st.and_then(|s| s.italic),
                            latin_font: st.and_then(|s| s.font_name.clone()),
                            fill,
                            ..PptRunProps::default()
                        },
                        ..TextRun::default()
                    });
                }
            }
            Event::Text(ref e) if in_p => {
                if let Ok(t) = e.xml_content()
                    && !t.is_empty()
                {
                    let st = cur_span_style.as_ref().or(cur_para_style.as_ref());
                    let sz_hundredths = st
                        .and_then(|s| s.size_pt)
                        .map(|pt| (pt * 100.0).round() as i32)
                        .unwrap_or(1800);
                    let fill = st
                        .and_then(|s| s.color_hex.as_deref())
                        .and_then(Rgba::from_hex)
                        .map(|c| PptxFill::Solid(ColorSpec::srgb(c)))
                        .or_else(|| {
                            Some(PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(
                                0x0F, 0x17, 0x2A,
                            ))))
                        });
                    cur_runs.push(TextRun {
                        text: t.into_owned(),
                        rpr: PptRunProps {
                            size_hundredths_pt: Some(sz_hundredths),
                            bold: st.and_then(|s| s.bold),
                            italic: st.and_then(|s| s.italic),
                            latin_font: st.and_then(|s| s.font_name.clone()),
                            fill,
                            ..PptRunProps::default()
                        },
                        ..TextRun::default()
                    });
                }
            }
            Event::End(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"span" => cur_span_style = None,
                    b"p" if in_p => {
                        in_p = false;
                        let algn = cur_para_style
                            .as_ref()
                            .and_then(|s| s.align)
                            .map(|a| match a {
                                Alignment::Center => TextAlign::Center,
                                Alignment::Right => TextAlign::Right,
                                Alignment::Both => TextAlign::Justify,
                                _ => TextAlign::Left,
                            });
                        cur_paras.push(TextParagraph {
                            ppr: PptParaProps {
                                algn,
                                ..PptParaProps::default()
                            },
                            runs: std::mem::take(&mut cur_runs),
                            end_rpr: PptRunProps::default(),
                        });
                        cur_para_style = None;
                    }
                    b"frame" | b"custom-shape" => {
                        if let (Some(elems), Some(xfrm)) =
                            (cur_slide_elems.as_mut(), cur_xfrm.take())
                            && !cur_paras.is_empty()
                        {
                            elems.push(SlideElement::Shape(Box::new(ShapeNode {
                                id: elem_seq.to_string(),
                                name: format!("ODP Frame {elem_seq}"),
                                hidden: false,
                                placeholder: None,
                                xfrm,
                                geometry: Some(GeometrySpec::Preset {
                                    name: "rect".to_string(),
                                    guides: Vec::new(),
                                }),
                                fill: None,
                                line: None,
                                text_body: Some(TextBody {
                                    body_pr: BodyProps::default(),
                                    lst_style: TextStyleLevels::default(),
                                    paragraphs: std::mem::take(&mut cur_paras),
                                }),
                                style: None,
                                effects: Default::default(),
                            })));
                            elem_seq += 1;
                        }
                    }
                    b"page" => {
                        if let Some(elements) = cur_slide_elems.take() {
                            let idx = slides.len();
                            slides.push(Slide {
                                index: idx,
                                slide_id: 256 + idx as u32,
                                path: format!("ppt/slides/slide{}.xml", idx + 1),
                                elements,
                                ..Slide::default()
                            });
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    Ok(PresentationDoc {
        slide_width_emu: slide_w_emu,
        slide_height_emu: slide_h_emu,
        theme: ThemeData::default(),
        slides,
        media,
        ..PresentationDoc::default()
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for &(name, data) in files {
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn parses_odt_ods_and_odp_archives_cleanly() {
        // 1. ODT
        let odt_xml = br##"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
  xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
  xmlns:xlink="http://www.w3.org/1999/xlink">
  <office:automatic-styles>
    <style:style style:name="P1" style:family="paragraph">
      <style:paragraph-properties fo:text-align="center"/>
      <style:text-properties fo:font-weight="bold" fo:color="#2563EB" fo:font-size="14pt"/>
    </style:style>
  </office:automatic-styles>
  <office:body><office:text>
    <text:p text:style-name="P1">OpenDocument Heading</text:p>
    <table:table>
      <table:table-row>
        <table:table-cell><text:p>Key</text:p></table:table-cell>
        <table:table-cell><text:p>Val</text:p></table:table-cell>
      </table:table-row>
    </table:table>
    <text:p><draw:frame svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/logo.png"/></draw:frame></text:p>
  </office:text></office:body>
</office:document-content>"##;
        let odt = make_zip(&[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", odt_xml),
            ("Pictures/logo.png", b"\x89PNG\r\n\x1a\n"),
        ]);
        assert_eq!(detect_odf_kind(&odt), Some(OdfKind::Odt));
        let doc = parse_odt_bytes(&odt).expect("parse odt");
        assert_eq!(doc.sections[0].blocks.len(), 3);
        assert!(doc.media.contains_key("Pictures/logo.png"));

        // 2. ODS
        let ods_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Budget">
      <table:table-row>
        <table:table-cell office:value-type="string" table:number-columns-spanned="2"><text:p>Q1 Total</text:p></table:table-cell>
        <table:covered-table-cell/>
        <table:table-cell office:value-type="float" office:value="1250.5"><text:p>1250.5</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#;
        let ods = make_zip(&[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet",
            ),
            ("content.xml", ods_xml),
        ]);
        assert_eq!(detect_odf_kind(&ods), Some(OdfKind::Ods));
        let wb = parse_ods_bytes(&ods).expect("parse ods");
        assert_eq!(wb.sheets[0].name, "Budget");
        assert_eq!(wb.sheets[0].merge_cells.len(), 1);
        assert_eq!(
            wb.sheets[0]
                .cells
                .get_val_fast(0, 2)
                .unwrap()
                .effective_value(),
            &CellRawValue::Number(1250.5)
        );

        // 3. ODP
        let odp_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
  xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0">
  <office:body><office:presentation>
    <draw:page draw:name="Slide 1">
      <draw:frame svg:x="1in" svg:y="1in" svg:width="6in" svg:height="1.5in">
        <draw:text-box><text:p>Hello ODP Deck</text:p></draw:text-box>
      </draw:frame>
    </draw:page>
  </office:presentation></office:body>
</office:document-content>"#;
        let odp = make_zip(&[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.presentation",
            ),
            ("content.xml", odp_xml),
        ]);
        assert_eq!(detect_odf_kind(&odp), Some(OdfKind::Odp));
        let pres = parse_odp_bytes(&odp).expect("parse odp");
        assert_eq!(pres.slides.len(), 1);
        assert_eq!(pres.slides[0].elements.len(), 1);
    }
}
