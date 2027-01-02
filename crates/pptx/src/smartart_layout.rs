//! Automatic vector layout synthesizer for uncached SmartArt (`ppt/diagrams/data*.xml` +
//! optional `ppt/diagrams/layout*.xml`) when `ppt/diagrams/drawing*.xml` is omitted.
//!
//! Supports all 6 core Office SmartArt layout families:
//! - **Process** (horizontal rounded cards / chevrons + connecting arrows, auto-wrapping > 5 nodes)
//! - **List** (vertical stacked cards with left accent bars, or horizontal columns for `hList`)
//! - **Cycle** (circular ring of themed nodes with tangential connecting arrows)
//! - **Hierarchy / OrgChart** (multi-level tree using `<dgm:cxnLst type="parOf">` + orthogonal rails)
//! - **Matrix** (2×2 / N-column balanced grid of themed tiles)
//! - **Pyramid** (centered widening horizontal bands from apex to base)

use crate::model::{
    AutoFitMode, BodyProps, ColorSpec, EffectList, GeometrySpec, ParaProps, PptxFill, PptxLine,
    RunProps, ShapeNode, SlideElement, TextAlign, TextAnchor, TextBody, TextParagraph, TextRun,
    TextStyleLevels, TextWrap, Transform2D,
};
use oxpage_model::Rgba;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SmartArtFamily {
    Process,
    ChevronProcess,
    VerticalList,
    HorizontalList,
    Cycle,
    Radial,
    Venn,
    Timeline,
    Funnel,
    Hierarchy,
    Matrix,
    Pyramid,
}

#[derive(Debug, Clone)]
struct DiagramNode {
    model_id: String,
    text: String,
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

fn extract_layout_hint(lo_bytes: Option<&[u8]>) -> String {
    let Some(bytes) = lo_bytes else {
        return String::new();
    };
    let mut r = Reader::from_reader(bytes);
    r.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut hint = String::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == b"layoutDef" {
                    if let Some(u) = attr_str(e, b"uniqueId") {
                        hint.push_str(&u);
                        hint.push(' ');
                    }
                    if let Some(n) = attr_str(e, b"name") {
                        hint.push_str(&n);
                        hint.push(' ');
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    hint
}

fn classify_family(hint_raw: &str, has_multilevel_tree: bool) -> SmartArtFamily {
    let h = hint_raw.to_ascii_lowercase();
    if h.contains("venn") || h.contains("overlap") {
        return SmartArtFamily::Venn;
    }
    if h.contains("radial") || h.contains("hub") || h.contains("spoke") || h.contains("orbit") {
        return SmartArtFamily::Radial;
    }
    if h.contains("timeline") || h.contains("milestone") || h.contains("roadmap") {
        return SmartArtFamily::Timeline;
    }
    if h.contains("funnel") || h.contains("invertedpyramid") {
        return SmartArtFamily::Funnel;
    }
    if h.contains("cycle") || h.contains("gear") || h.contains("target") {
        return SmartArtFamily::Cycle;
    }
    if h.contains("hierarchy") || h.contains("orgchart") || h.contains("org") || h.contains("tree")
    {
        return SmartArtFamily::Hierarchy;
    }
    if h.contains("matrix") || h.contains("grid") || h.contains("quad") {
        return SmartArtFamily::Matrix;
    }
    if h.contains("pyramid") {
        return SmartArtFamily::Pyramid;
    }
    if h.contains("chevron") {
        return SmartArtFamily::ChevronProcess;
    }
    if h.contains("hlist") || h.contains("horizontallist") || h.contains("picturestrips") {
        return SmartArtFamily::HorizontalList;
    }
    if h.contains("list") || h.contains("bullet") || h.contains("box") || h.contains("accent") {
        return SmartArtFamily::VerticalList;
    }
    if h.contains("process") || h.contains("arrow") || h.contains("step") {
        return SmartArtFamily::Process;
    }
    if has_multilevel_tree {
        SmartArtFamily::Hierarchy
    } else {
        SmartArtFamily::Process
    }
}

/// Parse `ppt/diagrams/data*.xml` (+ optional `layout*.xml`) and synthesize native PPTX
/// `SlideElement::Shape` elements positioned cleanly inside `(0..w_emu, 0..h_emu)`.
pub(crate) fn synthesize_pptx_smartart(
    dm_bytes: &[u8],
    lo_bytes: Option<&[u8]>,
    w_emu: i64,
    h_emu: i64,
) -> Vec<SlideElement> {
    let mut r = Reader::from_reader(dm_bytes);
    r.config_mut().trim_text(false);

    let mut nodes: Vec<DiagramNode> = Vec::new();
    let mut par_edges: Vec<(String, String)> = Vec::new();
    let mut data_hint = extract_layout_hint(lo_bytes);

    let mut cur_id: Option<String> = None;
    let mut cur_is_node = false;
    let mut cur_txt = String::new();
    let mut in_t = false;
    let mut first_para = true;
    let mut buf = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"pt" => {
                        let pt_type = attr_str(e, b"type").unwrap_or_default();
                        cur_id = attr_str(e, b"modelId");
                        cur_is_node = pt_type.is_empty() || pt_type == "node" || pt_type == "asst";
                        cur_txt.clear();
                        first_para = true;
                    }
                    b"prSet" => {
                        if let Some(lo) = attr_str(e, b"loTypeId") {
                            data_hint.push_str(&lo);
                            data_hint.push(' ');
                        }
                        if let Some(cat) = attr_str(e, b"loCatId") {
                            data_hint.push_str(&cat);
                            data_hint.push(' ');
                        }
                    }
                    b"p" if cur_is_node => {
                        if !first_para && !cur_txt.is_empty() {
                            cur_txt.push('\n');
                        }
                        first_para = false;
                    }
                    b"t" if cur_is_node => in_t = true,
                    b"cxn" => {
                        let ctype = attr_str(e, b"type").unwrap_or_default();
                        if (ctype.is_empty() || ctype == "parOf")
                            && let (Some(src), Some(dst)) =
                                (attr_str(e, b"srcId"), attr_str(e, b"destId"))
                        {
                            par_edges.push((src, dst));
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"prSet" => {
                        if let Some(lo) = attr_str(e, b"loTypeId") {
                            data_hint.push_str(&lo);
                            data_hint.push(' ');
                        }
                        if let Some(cat) = attr_str(e, b"loCatId") {
                            data_hint.push_str(&cat);
                            data_hint.push(' ');
                        }
                    }
                    b"cxn" => {
                        let ctype = attr_str(e, b"type").unwrap_or_default();
                        if (ctype.is_empty() || ctype == "parOf")
                            && let (Some(src), Some(dst)) =
                                (attr_str(e, b"srcId"), attr_str(e, b"destId"))
                        {
                            par_edges.push((src, dst));
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(ref e) if in_t => {
                if let Ok(txt) = e.xml_content() {
                    cur_txt.push_str(&txt);
                }
            }
            Event::End(ref e) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"t" => in_t = false,
                    b"pt" => {
                        if cur_is_node {
                            let trimmed = cur_txt.trim().to_string();
                            if !trimmed.is_empty() {
                                nodes.push(DiagramNode {
                                    model_id: cur_id
                                        .take()
                                        .unwrap_or_else(|| format!("n{}", nodes.len())),
                                    text: trimmed,
                                });
                            }
                        }
                        cur_id = None;
                        cur_is_node = false;
                        in_t = false;
                        cur_txt.clear();
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if nodes.is_empty() {
        return Vec::new();
    }

    let fw = w_emu.max(1_270_000);
    let fh = h_emu.max(635_000);

    // Check whether `<dgm:cxnLst>` links semantic nodes into a >=2-level hierarchy
    let node_ids: HashSet<&str> = nodes.iter().map(|n| n.model_id.as_str()).collect();
    let valid_edges: Vec<(&str, &str)> = par_edges
        .iter()
        .filter(|(s, d)| node_ids.contains(s.as_str()) && node_ids.contains(d.as_str()) && s != d)
        .map(|(s, d)| (s.as_str(), d.as_str()))
        .collect();
    let has_multilevel_tree = !valid_edges.is_empty();

    let family = classify_family(&data_hint, has_multilevel_tree);

    match family {
        SmartArtFamily::Process => layout_process(&nodes, fw, fh, "roundRect"),
        SmartArtFamily::ChevronProcess => layout_process(&nodes, fw, fh, "chevron"),
        SmartArtFamily::VerticalList => layout_vertical_list(&nodes, fw, fh),
        SmartArtFamily::HorizontalList => layout_horizontal_list(&nodes, fw, fh),
        SmartArtFamily::Cycle => layout_cycle(&nodes, fw, fh),
        SmartArtFamily::Radial => layout_radial(&nodes, fw, fh),
        SmartArtFamily::Venn => layout_venn(&nodes, fw, fh),
        SmartArtFamily::Timeline => layout_timeline(&nodes, fw, fh),
        SmartArtFamily::Funnel => layout_funnel(&nodes, fw, fh),
        SmartArtFamily::Hierarchy => layout_hierarchy(&nodes, &valid_edges, fw, fh),
        SmartArtFamily::Matrix => layout_matrix(&nodes, fw, fh),
        SmartArtFamily::Pyramid => layout_pyramid(&nodes, fw, fh),
    }
}

const ACCENTS: [&str; 6] = [
    "accent1", "accent2", "accent5", "accent6", "accent4", "accent3",
];

#[allow(clippy::too_many_arguments)]
fn make_box_shape(
    id: usize,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    prst: &str,
    fill: PptxFill,
    stroke_col: Option<ColorSpec>,
    text: &str,
    text_col: ColorSpec,
    font_hundredths: i32,
    bold: bool,
    align: TextAlign,
    rot_60k: i64,
) -> SlideElement {
    let text_body = if text.is_empty() {
        None
    } else {
        let paragraphs: Vec<TextParagraph> = text
            .lines()
            .map(|line| TextParagraph {
                ppr: ParaProps {
                    algn: Some(align),
                    ..ParaProps::default()
                },
                runs: vec![TextRun {
                    text: line.to_string(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(font_hundredths),
                        bold: Some(bold),
                        color: Some(text_col.clone()),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                end_rpr: RunProps::default(),
            })
            .collect();
        Some(TextBody {
            body_pr: BodyProps {
                l_ins_emu: Some(63_500),
                r_ins_emu: Some(63_500),
                t_ins_emu: Some(38_100),
                b_ins_emu: Some(38_100),
                wrap: Some(TextWrap::Square),
                anchor: Some(TextAnchor::Middle),
                autofit: Some(AutoFitMode::NormAutofit {
                    font_scale: None,
                    ln_spc_reduction: None,
                }),
                ..BodyProps::default()
            },
            lst_style: TextStyleLevels::default(),
            paragraphs,
        })
    };

    SlideElement::Shape(Box::new(ShapeNode {
        id: format!("sa_auto_{id}"),
        name: format!("SmartArtShape {id}"),
        hidden: false,
        placeholder: None,
        xfrm: Transform2D {
            off_x: x,
            off_y: y,
            ext_cx: w.max(12_700),
            ext_cy: h.max(12_700),
            rot_60k,
            has_off: true,
            has_ext: true,
            ..Transform2D::default()
        },
        geometry: Some(GeometrySpec::Preset {
            name: prst.to_string(),
            guides: Vec::new(),
        }),
        fill: Some(fill),
        line: stroke_col.map(|c| PptxLine {
            width_emu: Some(12_700),
            fill: Some(PptxFill::Solid(c)),
            ..PptxLine::default()
        }),
        effects: EffectList::default(),
        style: None,
        text_body,
    }))
}

fn layout_process(nodes: &[DiagramNode], fw: i64, fh: i64, prst: &str) -> Vec<SlideElement> {
    let n = nodes.len();
    let max_per_row = if n <= 5 { n } else { n.div_ceil(2) };
    let rows = n.div_ceil(max_per_row);
    let pad_x = fw / 30;
    let pad_y = fh / 16;
    let usable_w = (fw - pad_x * 2).max(100_000);
    let usable_h = (fh - pad_y * 2).max(100_000);
    let row_gap = if rows > 1 { usable_h / 10 } else { 0 };
    let row_h = (usable_h - row_gap * ((rows as i64) - 1)) / (rows as i64);
    let card_h = ((row_h as f64) * 0.72) as i64;
    let font_sz = if n <= 4 { 1400 } else { 1150 };

    let mut out = Vec::new();
    let mut seq = 1usize;

    for r_idx in 0..rows {
        let start = r_idx * max_per_row;
        let end = (start + max_per_row).min(n);
        let cnt = (end - start) as i64;
        let arrow_w = if cnt > 1 && prst != "chevron" {
            (usable_w / (cnt * 5)).clamp(120_000, 320_000)
        } else {
            0
        };
        let gap = (usable_w / (cnt * 18)).clamp(40_000, 140_000);
        let total_arrows = (cnt - 1).max(0) * (arrow_w + gap * 2);
        let card_w = ((usable_w - total_arrows) / cnt).max(120_000);
        let cy_top = pad_y + (r_idx as i64) * (row_h + row_gap) + (row_h - card_h) / 2;

        for (local_i, node) in nodes[start..end].iter().enumerate() {
            let global_i = start + local_i;
            let x = pad_x + (local_i as i64) * (card_w + arrow_w + gap * 2);
            out.push(make_box_shape(
                seq,
                x,
                cy_top,
                card_w,
                card_h,
                prst,
                PptxFill::Solid(ColorSpec::scheme(ACCENTS[global_i % ACCENTS.len()])),
                Some(ColorSpec::scheme("lt1")),
                &node.text,
                ColorSpec::scheme("lt1"),
                font_sz,
                true,
                TextAlign::Center,
                0,
            ));
            seq += 1;

            if (local_i as i64) + 1 < cnt && arrow_w > 0 {
                let ah = (card_h / 3).clamp(90_000, 260_000);
                out.push(make_box_shape(
                    seq,
                    x + card_w + gap,
                    cy_top + (card_h - ah) / 2,
                    arrow_w,
                    ah,
                    "rightArrow",
                    PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(0x94, 0xA3, 0xB8))),
                    None,
                    "",
                    ColorSpec::scheme("lt1"),
                    1000,
                    false,
                    TextAlign::Center,
                    0,
                ));
                seq += 1;
            }
        }
    }
    out
}

fn layout_vertical_list(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len() as i64;
    let pad_x = fw / 24;
    let pad_y = fh / 20;
    let usable_w = (fw - pad_x * 2).max(100_000);
    let usable_h = (fh - pad_y * 2).max(100_000);
    let gap = (usable_h / (n * 6).max(1)).clamp(45_000, 150_000);
    let item_h = ((usable_h - gap * (n - 1).max(0)) / n).max(90_000);
    let badge_w = (usable_w / 14).clamp(90_000, 260_000);
    let font_sz = if n <= 4 { 1350 } else { 1100 };

    let mut out = Vec::new();
    let mut seq = 1usize;
    for (i, node) in nodes.iter().enumerate() {
        let y = pad_y + (i as i64) * (item_h + gap);
        // Light tinted card body
        out.push(make_box_shape(
            seq,
            pad_x + badge_w / 2,
            y,
            usable_w - badge_w / 2,
            item_h,
            "roundRect",
            PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(0xF8, 0xFA, 0xFC))),
            Some(ColorSpec::srgb(Rgba::rgb(0xCB, 0xD5, 0xE1))),
            &node.text,
            ColorSpec::srgb(Rgba::rgb(0x0F, 0x17, 0x2A)),
            font_sz,
            false,
            TextAlign::Left,
            0,
        ));
        seq += 1;
        // Left numbered accent pill
        out.push(make_box_shape(
            seq,
            pad_x,
            y,
            badge_w,
            item_h,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[i % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &format!("{}", i + 1),
            ColorSpec::scheme("lt1"),
            font_sz,
            true,
            TextAlign::Center,
            0,
        ));
        seq += 1;
    }
    out
}

fn layout_horizontal_list(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len() as i64;
    let pad_x = fw / 28;
    let pad_y = fh / 16;
    let usable_w = (fw - pad_x * 2).max(100_000);
    let usable_h = (fh - pad_y * 2).max(100_000);
    let gap = (usable_w / (n * 8).max(1)).clamp(50_000, 160_000);
    let col_w = ((usable_w - gap * (n - 1).max(0)) / n).max(100_000);
    let font_sz = if n <= 4 { 1350 } else { 1100 };

    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let x = pad_x + (i as i64) * (col_w + gap);
        out.push(make_box_shape(
            i + 1,
            x,
            pad_y,
            col_w,
            usable_h,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[i % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            font_sz,
            true,
            TextAlign::Center,
            0,
        ));
    }
    out
}

fn layout_cycle(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len();
    let cx = (fw as f64) * 0.5;
    let cy = (fh as f64) * 0.5;
    let max_nw = ((fw as f64) * 0.34).max(1.0);
    let max_nh = ((fh as f64) * 0.28).max(1.0);
    let node_w = ((fw as f64) / ((n as f64).sqrt() * 2.2)).clamp(650_000.0_f64.min(max_nw), max_nw);
    let node_h = ((fh as f64) / ((n as f64).sqrt() * 2.3)).clamp(420_000.0_f64.min(max_nh), max_nh);
    let rx = ((fw as f64) * 0.5 - node_w * 0.58).max(100_000.0);
    let ry = ((fh as f64) * 0.5 - node_h * 0.58).max(100_000.0);
    let font_sz = if n <= 5 { 1250 } else { 1050 };

    let mut out = Vec::new();
    let mut seq = 1usize;

    // Subtle circular orbit ring behind nodes
    let ring_rx = rx as i64;
    let ring_ry = ry as i64;
    out.push(make_box_shape(
        seq,
        (cx as i64) - ring_rx,
        (cy as i64) - ring_ry,
        ring_rx * 2,
        ring_ry * 2,
        "ellipse",
        PptxFill::NoFill,
        Some(ColorSpec::srgb(Rgba::rgb(0xCB, 0xD5, 0xE1))),
        "",
        ColorSpec::scheme("dk1"),
        1000,
        false,
        TextAlign::Center,
        0,
    ));
    seq += 1;

    for (i, node) in nodes.iter().enumerate() {
        let ang = -FRAC_PI_2 + TAU * (i as f64) / (n as f64);
        let nx = cx + rx * ang.cos() - node_w * 0.5;
        let ny = cy + ry * ang.sin() - node_h * 0.5;
        out.push(make_box_shape(
            seq,
            nx as i64,
            ny as i64,
            node_w as i64,
            node_h as i64,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[i % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            font_sz,
            true,
            TextAlign::Center,
            0,
        ));
        seq += 1;

        // Small tangential arrow midpoint between node i and node i+1
        if n >= 2 {
            let mid_ang = -FRAC_PI_2 + TAU * ((i as f64) + 0.5) / (n as f64);
            let ax = cx + rx * mid_ang.cos();
            let ay = cy + ry * mid_ang.sin();
            let tang_deg = (mid_ang + FRAC_PI_2).to_degrees();
            let aw = (node_w * 0.24).clamp(130_000.0, 260_000.0);
            let ah = aw * 0.65;
            out.push(make_box_shape(
                seq,
                (ax - aw * 0.5) as i64,
                (ay - ah * 0.5) as i64,
                aw as i64,
                ah as i64,
                "rightArrow",
                PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(0x64, 0x74, 0x8B))),
                None,
                "",
                ColorSpec::scheme("lt1"),
                1000,
                false,
                TextAlign::Center,
                (tang_deg * 60_000.0) as i64,
            ));
            seq += 1;
        }
    }
    out
}

fn layout_hierarchy(
    nodes: &[DiagramNode],
    edges: &[(&str, &str)],
    fw: i64,
    fh: i64,
) -> Vec<SlideElement> {
    let idx_by_id: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.model_id.as_str(), i))
        .collect();
    let mut children_map: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut has_parent = vec![false; nodes.len()];
    for &(s, d) in edges {
        if let (Some(&si), Some(&di)) = (idx_by_id.get(s), idx_by_id.get(d))
            && !has_parent[di]
        {
            children_map.entry(si).or_default().push(di);
            has_parent[di] = true;
        }
    }

    let mut roots: Vec<usize> = (0..nodes.len()).filter(|&i| !has_parent[i]).collect();
    if roots.is_empty() {
        roots.push(0);
    }

    // BFS into tree levels
    let mut levels: Vec<Vec<usize>> = Vec::new();
    let mut visited = vec![false; nodes.len()];
    let mut frontier = roots;
    while !frontier.is_empty() {
        let mut next = Vec::new();
        let mut cur_lvl = Vec::new();
        for u in frontier {
            if !visited[u] {
                visited[u] = true;
                cur_lvl.push(u);
                if let Some(chs) = children_map.get(&u) {
                    for &v in chs {
                        if !visited[v] {
                            next.push(v);
                        }
                    }
                }
            }
        }
        if !cur_lvl.is_empty() {
            levels.push(cur_lvl);
        }
        frontier = next;
    }
    for (i, &v) in visited.iter().enumerate() {
        if !v {
            if let Some(last) = levels.last_mut() {
                last.push(i);
            } else {
                levels.push(vec![i]);
            }
        }
    }

    let n_lvls = levels.len().max(1) as i64;
    let pad_x = fw / 28;
    let pad_y = fh / 20;
    let usable_w = (fw - pad_x * 2).max(100_000);
    let usable_h = (fh - pad_y * 2).max(100_000);
    let row_gap = if n_lvls > 1 {
        usable_h / (n_lvls * 3)
    } else {
        0
    };
    let box_h = ((usable_h - row_gap * (n_lvls - 1).max(0)) / n_lvls).clamp(180_000, 760_000);

    // Compute (x, y, w, h) per node index
    let mut rects: HashMap<usize, (i64, i64, i64, i64, usize)> = HashMap::new();
    for (li, lvl) in levels.iter().enumerate() {
        let cnt = lvl.len() as i64;
        let gap_x = (usable_w / (cnt * 10).max(1)).clamp(50_000, 180_000);
        let max_box_w = ((usable_w - gap_x * (cnt - 1).max(0)) / cnt).min(usable_w / 2);
        let box_w = max_box_w.max(120_000);
        let total_w = box_w * cnt + gap_x * (cnt - 1).max(0);
        let start_x = pad_x + (usable_w - total_w) / 2;
        let y = pad_y + (li as i64) * (box_h + row_gap);
        for (pos, &node_i) in lvl.iter().enumerate() {
            let x = start_x + (pos as i64) * (box_w + gap_x);
            rects.insert(node_i, (x, y, box_w, box_h, li));
        }
    }

    let mut out = Vec::new();
    let mut seq = 1usize;
    let rail_col = PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(0x94, 0xA3, 0xB8)));
    let rail_thk = 19_050_i64; // 1.5 pt

    // Orthogonal connector rails behind node boxes
    for (&parent_i, chs) in &children_map {
        let Some(&(px, py, pw, ph, _)) = rects.get(&parent_i) else {
            continue;
        };
        let pcx = px + pw / 2;
        let pbot = py + ph;
        let mut child_xs = Vec::new();
        let mut child_top = pbot + row_gap;
        for &ci in chs {
            if let Some(&(cx, cy, cw, _, _)) = rects.get(&ci) {
                child_xs.push(cx + cw / 2);
                child_top = cy;
            }
        }
        if child_xs.is_empty() {
            continue;
        }
        let mid_y = (pbot + child_top) / 2;
        // Stem down from parent
        out.push(make_box_shape(
            seq,
            pcx - rail_thk / 2,
            pbot,
            rail_thk,
            (mid_y - pbot).max(rail_thk),
            "rect",
            rail_col.clone(),
            None,
            "",
            ColorSpec::scheme("dk1"),
            1000,
            false,
            TextAlign::Center,
            0,
        ));
        seq += 1;
        // Horizontal rail
        let min_cx = child_xs.iter().copied().fold(pcx, i64::min);
        let max_cx = child_xs.iter().copied().fold(pcx, i64::max);
        out.push(make_box_shape(
            seq,
            min_cx,
            mid_y - rail_thk / 2,
            (max_cx - min_cx).max(rail_thk),
            rail_thk,
            "rect",
            rail_col.clone(),
            None,
            "",
            ColorSpec::scheme("dk1"),
            1000,
            false,
            TextAlign::Center,
            0,
        ));
        seq += 1;
        // Drops into each child
        for cx in child_xs {
            out.push(make_box_shape(
                seq,
                cx - rail_thk / 2,
                mid_y,
                rail_thk,
                (child_top - mid_y).max(rail_thk),
                "rect",
                rail_col.clone(),
                None,
                "",
                ColorSpec::scheme("dk1"),
                1000,
                false,
                TextAlign::Center,
                0,
            ));
            seq += 1;
        }
    }

    // Node boxes on top of connectors
    for (i, node) in nodes.iter().enumerate() {
        let Some(&(x, y, w, h, lvl)) = rects.get(&i) else {
            continue;
        };
        out.push(make_box_shape(
            seq,
            x,
            y,
            w,
            h,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[lvl % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            if lvl == 0 { 1350 } else { 1150 },
            lvl == 0,
            TextAlign::Center,
            0,
        ));
        seq += 1;
    }
    out
}

fn layout_matrix(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len();
    let cols = ((n as f64).sqrt().ceil() as usize).max(2).min(n.max(1));
    let rows = n.div_ceil(cols);
    let pad_x = fw / 24;
    let pad_y = fh / 20;
    let usable_w = (fw - pad_x * 2).max(100_000);
    let usable_h = (fh - pad_y * 2).max(100_000);
    let gap_x = (usable_w / 24).clamp(60_000, 180_000);
    let gap_y = (usable_h / 20).clamp(60_000, 180_000);
    let cell_w = ((usable_w - gap_x * ((cols as i64) - 1).max(0)) / (cols as i64)).max(100_000);
    let cell_h = ((usable_h - gap_y * ((rows as i64) - 1).max(0)) / (rows as i64)).max(100_000);
    let font_sz = if n <= 4 { 1400 } else { 1150 };

    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let r = (i / cols) as i64;
        let c = (i % cols) as i64;
        let x = pad_x + c * (cell_w + gap_x);
        let y = pad_y + r * (cell_h + gap_y);
        out.push(make_box_shape(
            i + 1,
            x,
            y,
            cell_w,
            cell_h,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[i % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            font_sz,
            true,
            TextAlign::Center,
            0,
        ));
    }
    out
}

fn layout_pyramid(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len() as i64;
    let pad_x = fw / 20;
    let pad_y = fh / 20;
    let usable_w = (fw - pad_x * 2).max(100_000);
    let usable_h = (fh - pad_y * 2).max(100_000);
    let gap_y = (usable_h / (n * 8).max(1)).clamp(35_000, 120_000);
    let band_h = ((usable_h - gap_y * (n - 1).max(0)) / n).max(90_000);
    let font_sz = if n <= 4 { 1350 } else { 1100 };

    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let frac = if n <= 1 {
            0.9
        } else {
            0.34 + 0.62 * ((i as f64) / ((n - 1) as f64))
        };
        let w = ((usable_w as f64) * frac) as i64;
        let x = pad_x + (usable_w - w) / 2;
        let y = pad_y + (i as i64) * (band_h + gap_y);
        out.push(make_box_shape(
            i + 1,
            x,
            y,
            w,
            band_h,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[i % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            font_sz,
            true,
            TextAlign::Center,
            0,
        ));
    }
    out
}

/// Hub-and-spoke radial diagram: first node is the central hub ellipse, remaining nodes orbit
/// around it connected by angled spoke connectors.
fn layout_radial(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let cx = (fw as f64) * 0.5;
    let cy = (fh as f64) * 0.5;
    let min_dim = (fw.min(fh) as f64).max(400_000.0);
    let hub_d = (min_dim * 0.30).clamp(320_000.0, 1_400_000.0);
    let sat_count = nodes.len().saturating_sub(1);
    let mut out = Vec::new();
    let mut seq = 1usize;

    let sat_w = (min_dim * 0.30).clamp(360_000.0, 1_450_000.0);
    let sat_h = (sat_w * 0.48).clamp(220_000.0, 620_000.0);
    let rx = ((fw as f64) * 0.5 - sat_w * 0.56).max(hub_d * 0.72);
    let ry = ((fh as f64) * 0.5 - sat_h * 0.58).max(hub_d * 0.65);

    // Draw spoke lines behind hub and satellite nodes
    let spoke_col = PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(0x94, 0xA3, 0xB8)));
    let spoke_thk = 22_000.0_f64;
    for i in 0..sat_count {
        let ang = -FRAC_PI_2 + TAU * (i as f64) / (sat_count as f64);
        let sx = cx + rx * ang.cos();
        let sy = cy + ry * ang.sin();
        let dx = sx - cx;
        let dy = sy - cy;
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let mx = (cx + sx) * 0.5;
        let my = (cy + sy) * 0.5;
        let deg = dy.atan2(dx).to_degrees();
        out.push(make_box_shape(
            seq,
            (mx - len * 0.5) as i64,
            (my - spoke_thk * 0.5) as i64,
            len as i64,
            spoke_thk as i64,
            "rect",
            spoke_col.clone(),
            None,
            "",
            ColorSpec::scheme("dk1"),
            1000,
            false,
            TextAlign::Center,
            (deg * 60_000.0) as i64,
        ));
        seq += 1;
    }

    // Central hub ellipse (node 0)
    if let Some(hub) = nodes.first() {
        out.push(make_box_shape(
            seq,
            (cx - hub_d * 0.5) as i64,
            (cy - hub_d * 0.5) as i64,
            hub_d as i64,
            hub_d as i64,
            "ellipse",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[0])),
            Some(ColorSpec::scheme("lt1")),
            &hub.text,
            ColorSpec::scheme("lt1"),
            1350,
            true,
            TextAlign::Center,
            0,
        ));
        seq += 1;
    }

    // Orbiting satellite nodes
    let sat_fs = if sat_count <= 5 { 1150 } else { 1000 };
    for (i, node) in nodes.iter().skip(1).enumerate() {
        let ang = -FRAC_PI_2 + TAU * (i as f64) / (sat_count.max(1) as f64);
        let sx = cx + rx * ang.cos() - sat_w * 0.5;
        let sy = cy + ry * ang.sin() - sat_h * 0.5;
        out.push(make_box_shape(
            seq,
            sx as i64,
            sy as i64,
            sat_w as i64,
            sat_h as i64,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[(i + 1) % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            sat_fs,
            true,
            TextAlign::Center,
            0,
        ));
        seq += 1;
    }
    out
}

/// Overlapping translucent circular Venn diagram (2-circle horizontal, 3-circle triangle, or ring).
fn layout_venn(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len().max(1);
    let cx = (fw as f64) * 0.5;
    let cy = (fh as f64) * 0.5;
    let min_dim = (fw.min(fh) as f64).max(400_000.0);
    let diam = (min_dim * if n <= 2 { 0.62 } else { 0.54 }).clamp(360_000.0, 2_200_000.0);
    let spread = diam * if n == 2 { 0.34 } else { 0.28 };
    let venn_palette: [Rgba; 6] = [
        Rgba::new(0x25, 0x63, 0xEB, 0xB8),
        Rgba::new(0x10, 0xB9, 0x81, 0xB8),
        Rgba::new(0xF5, 0x9E, 0x0B, 0xB8),
        Rgba::new(0x8B, 0x5C, 0xF6, 0xB8),
        Rgba::new(0xEF, 0x44, 0x44, 0xB8),
        Rgba::new(0x06, 0xB6, 0xD4, 0xB8),
    ];

    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let (ox, oy) = if n == 1 {
            (0.0, 0.0)
        } else if n == 2 {
            (if i == 0 { -spread } else { spread }, 0.0)
        } else {
            let ang = -FRAC_PI_2 + TAU * (i as f64) / (n as f64);
            (spread * ang.cos(), spread * ang.sin())
        };
        out.push(make_box_shape(
            i + 1,
            (cx + ox - diam * 0.5) as i64,
            (cy + oy - diam * 0.5) as i64,
            diam as i64,
            diam as i64,
            "ellipse",
            PptxFill::Solid(ColorSpec::srgb(venn_palette[i % venn_palette.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            if n <= 3 { 1300 } else { 1100 },
            true,
            TextAlign::Center,
            0,
        ));
    }
    out
}

/// Horizontal roadmap timeline: central spine arrow, circular milestone markers, and alternating
/// top/bottom callout cards with vertical stem connectors.
fn layout_timeline(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len().max(1);
    let pad_x = fw / 18;
    let usable_w = (fw - pad_x * 2).max(200_000);
    let spine_y = fh / 2;
    let spine_h = 38_100_i64; // 3 pt
    let mut out = Vec::new();
    let mut seq = 1usize;

    // Horizontal spine arrow
    out.push(make_box_shape(
        seq,
        pad_x,
        spine_y - spine_h / 2,
        usable_w,
        spine_h,
        "rightArrow",
        PptxFill::Solid(ColorSpec::srgb(Rgba::rgb(0x64, 0x74, 0x8B))),
        None,
        "",
        ColorSpec::scheme("lt1"),
        1000,
        false,
        TextAlign::Center,
        0,
    ));
    seq += 1;

    let step_x = usable_w / (n as i64);
    let max_card_w = ((fw as f64) * 0.28).max(1.0);
    let card_w = ((step_x as f64) * 0.86).clamp(240_000.0_f64.min(max_card_w), max_card_w) as i64;
    let card_h = ((fh as f64) * 0.28).clamp(200_000.0, 820_000.0) as i64;
    let dot_d = 152_400_i64; // 12 pt
    let stem_w = 19_050_i64; // 1.5 pt
    let stem_h = ((fh as f64) * 0.12).clamp(80_000.0, 320_000.0) as i64;
    let font_sz = if n <= 4 { 1200 } else { 1050 };

    for (i, node) in nodes.iter().enumerate() {
        let mx = pad_x + (i as i64) * step_x + step_x / 2;
        let above = i % 2 == 0;
        let accent = ACCENTS[i % ACCENTS.len()];

        // Vertical stem connecting spine to callout card
        let stem_y = if above { spine_y - stem_h } else { spine_y };
        out.push(make_box_shape(
            seq,
            mx - stem_w / 2,
            stem_y,
            stem_w,
            stem_h,
            "rect",
            PptxFill::Solid(ColorSpec::scheme(accent)),
            None,
            "",
            ColorSpec::scheme("lt1"),
            1000,
            false,
            TextAlign::Center,
            0,
        ));
        seq += 1;

        // Milestone circular marker on spine
        out.push(make_box_shape(
            seq,
            mx - dot_d / 2,
            spine_y - dot_d / 2,
            dot_d,
            dot_d,
            "ellipse",
            PptxFill::Solid(ColorSpec::scheme(accent)),
            Some(ColorSpec::scheme("lt1")),
            "",
            ColorSpec::scheme("lt1"),
            1000,
            false,
            TextAlign::Center,
            0,
        ));
        seq += 1;

        // Alternating top/bottom card
        let card_y = if above {
            (spine_y - stem_h - card_h).max(fh / 24)
        } else {
            (spine_y + stem_h).min(fh - card_h - fh / 24)
        };
        let min_cx = pad_x / 2;
        let max_cx = (fw - card_w - pad_x / 2).max(min_cx);
        let card_x = (mx - card_w / 2).clamp(min_cx, max_cx);
        out.push(make_box_shape(
            seq,
            card_x,
            card_y,
            card_w,
            card_h,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(accent)),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            font_sz,
            true,
            TextAlign::Center,
            0,
        ));
        seq += 1;
    }
    out
}

/// Inverted narrowing funnel diagram: wide top entry band tapering cleanly to a focused bottom band.
fn layout_funnel(nodes: &[DiagramNode], fw: i64, fh: i64) -> Vec<SlideElement> {
    let n = nodes.len() as i64;
    let pad_x = fw / 20;
    let pad_y = fh / 20;
    let usable_w = (fw - pad_x * 2).max(100_000);
    let usable_h = (fh - pad_y * 2).max(100_000);
    let gap_y = (usable_h / (n * 8).max(1)).clamp(35_000, 120_000);
    let band_h = ((usable_h - gap_y * (n - 1).max(0)) / n).max(90_000);
    let font_sz = if n <= 4 { 1350 } else { 1100 };

    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let frac = if n <= 1 {
            0.9
        } else {
            0.96 - 0.62 * ((i as f64) / ((n - 1) as f64))
        };
        let w = ((usable_w as f64) * frac) as i64;
        let x = pad_x + (usable_w - w) / 2;
        let y = pad_y + (i as i64) * (band_h + gap_y);
        out.push(make_box_shape(
            i + 1,
            x,
            y,
            w,
            band_h,
            "roundRect",
            PptxFill::Solid(ColorSpec::scheme(ACCENTS[i % ACCENTS.len()])),
            Some(ColorSpec::scheme("lt1")),
            &node.text,
            ColorSpec::scheme("lt1"),
            font_sz,
            true,
            TextAlign::Center,
            0,
        ));
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn sample_data_xml(lo_type: &str, labels: &[&str]) -> Vec<u8> {
        let mut xml = String::from(
            r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><dgm:ptLst>"#,
        );
        xml.push_str(&format!(
            r#"<dgm:pt modelId="doc" type="doc"><dgm:prSet loTypeId="{lo_type}"/></dgm:pt>"#
        ));
        for (i, lbl) in labels.iter().enumerate() {
            xml.push_str(&format!(
                r#"<dgm:pt modelId="n{i}" type="node"><dgm:t><a:p><a:r><a:t>{lbl}</a:t></a:r></a:p></dgm:t></dgm:pt>"#
            ));
        }
        xml.push_str("</dgm:ptLst><dgm:cxnLst/></dgm:dataModel>");
        xml.into_bytes()
    }

    #[test]
    fn extended_smartart_radial_venn_timeline_and_funnel_synthesize_distinct_geometry() {
        let fw = 6_000_000;
        let fh = 3_600_000;

        // Radial: 1 hub ellipse + 3 satellite cards + 3 spoke connectors = 7 shapes
        let radial = synthesize_pptx_smartart(
            &sample_data_xml(
                "urn:microsoft.com/office/officeart/2005/8/layout/radial1",
                &["Core", "API", "WASM", "CLI"],
            ),
            None,
            fw,
            fh,
        );
        assert_eq!(radial.len(), 7);
        assert!(radial.iter().any(|e| matches!(e, SlideElement::Shape(s) if matches!(&s.geometry, Some(GeometrySpec::Preset { name, .. }) if name == "ellipse"))));

        // Venn: 3 overlapping translucent ellipses
        let venn = synthesize_pptx_smartart(
            &sample_data_xml(
                "urn:microsoft.com/office/officeart/2005/8/layout/venn1",
                &["Speed", "Safety", "Fidelity"],
            ),
            None,
            fw,
            fh,
        );
        assert_eq!(venn.len(), 3);
        assert!(venn.iter().all(|e| matches!(e, SlideElement::Shape(s) if matches!(&s.geometry, Some(GeometrySpec::Preset { name, .. }) if name == "ellipse"))));

        // Timeline: 1 spine rightArrow + 3 * (stem + milestone dot + card) = 10 shapes
        let timeline = synthesize_pptx_smartart(
            &sample_data_xml(
                "urn:microsoft.com/office/officeart/2005/8/layout/timeline1",
                &["v0.1", "v0.3", "v0.4"],
            ),
            None,
            fw,
            fh,
        );
        assert_eq!(timeline.len(), 10);
        assert!(timeline.iter().any(|e| matches!(e, SlideElement::Shape(s) if matches!(&s.geometry, Some(GeometrySpec::Preset { name, .. }) if name == "rightArrow"))));

        // Funnel: 3 narrowing bands (top widest, bottom narrowest)
        let funnel = synthesize_pptx_smartart(
            &sample_data_xml(
                "urn:microsoft.com/office/officeart/2005/8/layout/funnel1",
                &["Visits", "Trials", "Paid"],
            ),
            None,
            fw,
            fh,
        );
        assert_eq!(funnel.len(), 3);
        let widths: Vec<i64> = funnel
            .iter()
            .filter_map(|e| match e {
                SlideElement::Shape(s) => Some(s.xfrm.ext_cx),
                _ => None,
            })
            .collect();
        assert!(widths[0] > widths[1] && widths[1] > widths[2]);
    }
}
