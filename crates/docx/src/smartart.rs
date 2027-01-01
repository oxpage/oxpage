//! DOCX SmartArt (`word/diagrams/drawing*.xml` cached shape tree + `data*.xml` fallback) parser.
//!
//! Resolves `<dsp:dataModelExt relId="..."/>` from `word/diagrams/data*.xml`, extracts flattened
//! vector `SmartArtShape` boxes (with Office theme accent color mapping, geometry presets, strokes,
//! and text runs) from `word/diagrams/drawing*.xml`, and falls back to clean auto-laid-out flow
//! cards from `<dgm:pt type="node">` when a third-party writer omits the cached drawing XML.

use oxpage_model::{SmartArtShape, emu_to_pt};
use quick_xml::Reader;
use quick_xml::events::Event;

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

fn attr_i64(e: &quick_xml::events::BytesStart<'_>, wanted: &[u8]) -> Option<i64> {
    attr_str(e, wanted).and_then(|s| s.trim().parse::<i64>().ok())
}

fn scheme_color_hex(val: &str) -> Option<&'static str> {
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

/// Extract `<dsp:dataModelExt relId="rId..."/>` from `word/diagrams/data*.xml` if present.
pub(crate) fn extract_diagram_drawing_rel_id(data_xml: &str) -> Option<String> {
    let mut r = Reader::from_str(data_xml);
    r.config_mut().trim_text(true);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                if local_name(e.name().as_ref()) == b"dataModelExt"
                    && let Some(rid) = attr_str(e, b"relId")
                {
                    return Some(rid);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

/// Parse cached `word/diagrams/drawing*.xml` (`<dsp:spTree>`) into flattened `SmartArtShape`s.
pub(crate) fn parse_diagram_drawing_xml(xml: &str) -> Vec<SmartArtShape> {
    let mut r = Reader::from_str(xml);
    r.config_mut().trim_text(false);

    let mut shapes = Vec::new();
    let mut cur: Option<SmartArtShape> = None;
    let mut in_sp_pr = false;
    let mut in_ln = false;
    let mut in_solid_fill = false;
    let mut in_tx_body = false;
    let mut in_rpr = false;
    let mut in_t = false;
    let mut first_para = true;
    let mut buf = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                match ln {
                    b"sp" => {
                        cur = Some(SmartArtShape {
                            prst: "rect".to_string(),
                            stroke_width_pt: 0.75,
                            font_size_pt: 11.0,
                            ..SmartArtShape::default()
                        });
                        in_sp_pr = false;
                        in_ln = false;
                        in_solid_fill = false;
                        in_tx_body = false;
                        in_rpr = false;
                        in_t = false;
                        first_para = true;
                    }
                    b"spPr" if cur.is_some() => in_sp_pr = true,
                    b"ln" if in_sp_pr => {
                        in_ln = true;
                        if let (Some(sh), Some(w)) = (cur.as_mut(), attr_i64(e, b"w")) {
                            sh.stroke_width_pt = emu_to_pt(w).clamp(0.25, 6.0);
                        }
                    }
                    b"solidFill" if in_sp_pr || in_rpr => in_solid_fill = true,
                    b"prstGeom" if in_sp_pr => {
                        if let (Some(sh), Some(p)) = (cur.as_mut(), attr_str(e, b"prst")) {
                            sh.prst = p;
                        }
                    }
                    b"txXfrm" | b"xfrm" if cur.is_some() => {}
                    b"txBody" if cur.is_some() => {
                        in_tx_body = true;
                        first_para = true;
                    }
                    b"p" if in_tx_body => {
                        if !first_para
                            && let Some(sh) = cur.as_mut()
                            && !sh.text.is_empty()
                        {
                            sh.text.push('\n');
                        }
                        first_para = false;
                    }
                    b"rPr" if in_tx_body => {
                        in_rpr = true;
                        if let Some(sh) = cur.as_mut() {
                            if let Some(sz) = attr_i64(e, b"sz") {
                                sh.font_size_pt = ((sz as f64) / 100.0).clamp(6.0, 48.0);
                            }
                            if attr_str(e, b"b").is_some_and(|v| v == "1" || v == "true") {
                                sh.bold = true;
                            }
                        }
                    }
                    b"t" if in_tx_body => in_t = true,
                    _ => {}
                }
            }
            Event::Empty(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                match ln {
                    b"off" if in_sp_pr => {
                        if let Some(sh) = cur.as_mut() {
                            sh.x_pt = emu_to_pt(attr_i64(e, b"x").unwrap_or(0));
                            sh.y_pt = emu_to_pt(attr_i64(e, b"y").unwrap_or(0));
                        }
                    }
                    b"ext" if in_sp_pr => {
                        if let Some(sh) = cur.as_mut() {
                            sh.w_pt = emu_to_pt(attr_i64(e, b"cx").unwrap_or(0)).max(0.0);
                            sh.h_pt = emu_to_pt(attr_i64(e, b"cy").unwrap_or(0)).max(0.0);
                        }
                    }
                    b"prstGeom" if in_sp_pr => {
                        if let (Some(sh), Some(p)) = (cur.as_mut(), attr_str(e, b"prst")) {
                            sh.prst = p;
                        }
                    }
                    b"srgbClr" if in_solid_fill => {
                        if let (Some(sh), Some(val)) = (cur.as_mut(), attr_str(e, b"val")) {
                            if in_rpr {
                                sh.text_color_hex = Some(val);
                            } else if in_ln {
                                sh.stroke_hex = Some(val);
                            } else if in_sp_pr {
                                sh.fill_hex = Some(val);
                            }
                        }
                    }
                    b"schemeClr" if in_solid_fill => {
                        if let (Some(sh), Some(val)) = (cur.as_mut(), attr_str(e, b"val"))
                            && let Some(hex) = scheme_color_hex(&val)
                        {
                            if in_rpr {
                                sh.text_color_hex = Some(hex.to_string());
                            } else if in_ln {
                                sh.stroke_hex = Some(hex.to_string());
                            } else if in_sp_pr {
                                sh.fill_hex = Some(hex.to_string());
                            }
                        }
                    }
                    b"noFill" if in_sp_pr => {
                        if let Some(sh) = cur.as_mut() {
                            if in_ln {
                                sh.stroke_hex = None;
                            } else {
                                sh.fill_hex = None;
                            }
                        }
                    }
                    b"rPr" if in_tx_body => {
                        if let Some(sh) = cur.as_mut() {
                            if let Some(sz) = attr_i64(e, b"sz") {
                                sh.font_size_pt = ((sz as f64) / 100.0).clamp(6.0, 48.0);
                            }
                            if attr_str(e, b"b").is_some_and(|v| v == "1" || v == "true") {
                                sh.bold = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(ref e) if in_t => {
                if let (Some(sh), Ok(txt)) = (cur.as_mut(), e.xml_content()) {
                    sh.text.push_str(&txt);
                }
            }
            Event::End(ref e) => {
                let qn = e.name();
                let ln = local_name(qn.as_ref());
                match ln {
                    b"t" => in_t = false,
                    b"rPr" => {
                        in_rpr = false;
                        in_solid_fill = false;
                    }
                    b"txBody" => {
                        in_tx_body = false;
                        in_rpr = false;
                        in_t = false;
                    }
                    b"solidFill" => in_solid_fill = false,
                    b"ln" => in_ln = false,
                    b"spPr" => {
                        in_sp_pr = false;
                        in_ln = false;
                        in_solid_fill = false;
                    }
                    b"sp" => {
                        if let Some(mut sh) = cur.take() {
                            sh.text = sh.text.trim().to_string();
                            if sh.w_pt > 0.5 && sh.h_pt > 0.5 {
                                shapes.push(sh);
                            }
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

    shapes
}

/// Fallback SmartArt synthesis when `word/diagrams/drawing*.xml` is missing: extracts non-empty
/// `<dgm:pt type="node">` labels from `word/diagrams/data*.xml` and lays them out as clean
/// connected rounded process boxes.
pub(crate) fn synthesize_shapes_from_diagram_data(data_xml: &str) -> Vec<SmartArtShape> {
    let mut r = Reader::from_str(data_xml);
    r.config_mut().trim_text(false);

    let mut nodes: Vec<String> = Vec::new();
    let mut in_node_pt = false;
    let mut in_t = false;
    let mut cur_txt = String::new();
    let mut buf = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local_name(e.name().as_ref()) {
                b"pt" => {
                    let pt_type = attr_str(e, b"type").unwrap_or_default();
                    in_node_pt = pt_type.is_empty() || pt_type == "node" || pt_type == "asst";
                    cur_txt.clear();
                }
                b"t" if in_node_pt => in_t = true,
                _ => {}
            },
            Event::Text(ref e) if in_t => {
                if let Ok(txt) = e.xml_content() {
                    cur_txt.push_str(&txt);
                }
            }
            Event::End(ref e) => match local_name(e.name().as_ref()) {
                b"t" => in_t = false,
                b"pt" if in_node_pt => {
                    let trimmed = cur_txt.trim().to_string();
                    if !trimmed.is_empty() {
                        nodes.push(trimmed);
                    }
                    in_node_pt = false;
                    in_t = false;
                    cur_txt.clear();
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if nodes.is_empty() {
        return Vec::new();
    }

    const PALETTE: [&str; 6] = ["4472C4", "2E75B6", "0EA5E9", "10B981", "6366F1", "ED7D31"];
    let n = nodes.len();
    let box_w = 110.0;
    let box_h = 56.0;
    let arrow_w = 22.0;
    let gap = 6.0;
    let mut out = Vec::with_capacity(n * 2);

    for (i, label) in nodes.into_iter().enumerate() {
        let x = (i as f64) * (box_w + arrow_w + gap * 2.0);
        out.push(SmartArtShape {
            x_pt: x,
            y_pt: 0.0,
            w_pt: box_w,
            h_pt: box_h,
            prst: "roundRect".to_string(),
            fill_hex: Some(PALETTE[i % PALETTE.len()].to_string()),
            stroke_hex: Some("FFFFFF".to_string()),
            stroke_width_pt: 1.0,
            text: label,
            text_color_hex: Some("FFFFFF".to_string()),
            font_size_pt: 11.0,
            bold: true,
        });
        if i + 1 < n {
            out.push(SmartArtShape {
                x_pt: x + box_w + gap,
                y_pt: box_h * 0.32,
                w_pt: arrow_w,
                h_pt: box_h * 0.36,
                prst: "rightArrow".to_string(),
                fill_hex: Some("94A3B8".to_string()),
                stroke_hex: None,
                stroke_width_pt: 0.0,
                text: String::new(),
                text_color_hex: None,
                font_size_pt: 10.0,
                bold: false,
            });
        }
    }
    out
}
