//! Office 2016+ Extended Chart (`cx:chartSpace`, MS-ODRAWXML ChartEx) parser and vector renderers.
//!
//! Supports Waterfall, Funnel, Treemap (flat & hierarchical squarified), Sunburst (multi-ring
//! radial partition), Box & Whisker (exclusive/inclusive quartiles, whiskers, mean marker/line,
//! outliers), and Histogram / Pareto charts — 100% pure Rust, zero AGPL, `#![forbid(unsafe_code)]`.

use crate::{
    ChartAxis, ChartError, ChartKind, ChartModel, ChartSeries, DataLabelPos, LabelPlacer,
    LegendPos, build_axis_scale_opts, decode_general_ref, emit_data_label, format_chart_number,
    lighten_rgba, local_name, measure_label, palette_color, push_label, push_line, push_rect_fill,
    series_color,
};
use oxpage_font::FontManager;
use oxpage_model::{FillStyle, PathOp, Rgba, SceneCmd, StrokeStyle, compute_path_bbox};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

/// Returns `true` when the raw XML payload represents an Office 2016+ ChartEx (`cx:chartSpace`)
/// document rather than a classic DrawingML `c:chartSpace`.
pub(crate) fn is_chartex_xml(xml: &[u8]) -> bool {
    let head_len = xml.len().min(4096);
    let head = String::from_utf8_lossy(&xml[..head_len]);
    head.contains("schemas.microsoft.com/office/drawing/2014/chartex")
        || head.contains("<cx:chartSpace")
        || head.contains("<cx:chartData")
        || head.contains("layoutId=\"waterfall\"")
        || head.contains("layoutId=\"funnel\"")
        || head.contains("layoutId=\"treemap\"")
        || head.contains("layoutId=\"sunburst\"")
        || head.contains("layoutId=\"boxWhisker\"")
}

#[derive(Debug, Default)]
struct ChartExDataBlock {
    /// Category levels in document order (`lvls[0]` = leaf level, `lvls[1]` = parent branch level).
    str_levels: Vec<Vec<(usize, String)>>,
    num_points: Vec<(usize, f64)>,
    num_fmt: Option<String>,
}

impl ChartExDataBlock {
    fn materialize(&self) -> (Vec<String>, Vec<String>, Vec<f64>) {
        let max_num = self
            .num_points
            .iter()
            .map(|(i, _)| i + 1)
            .max()
            .unwrap_or(0);
        let max_str = self
            .str_levels
            .first()
            .and_then(|lvl| lvl.iter().map(|(i, _)| i + 1).max())
            .unwrap_or(0);
        let n = max_num.max(max_str);
        if n == 0 {
            return (Vec::new(), Vec::new(), Vec::new());
        }

        let mut values = vec![0.0; n];
        for &(idx, v) in &self.num_points {
            if idx < n {
                values[idx] = v;
            }
        }

        let mut cats = vec![String::new(); n];
        if let Some(leaf_lvl) = self.str_levels.first() {
            for (idx, text) in leaf_lvl {
                if *idx < n {
                    cats[*idx] = text.clone();
                }
            }
            // Carry forward sparse leaf labels if a writer omitted repeated names
            let mut last = String::new();
            for c in &mut cats {
                if c.is_empty() && !last.is_empty() {
                    *c = last.clone();
                } else if !c.is_empty() {
                    last = c.clone();
                }
            }
        }

        // Parent hierarchy level (Excel writes sparse start-index entries in lvl[1..], e.g.
        // idx=0 "Branch A", idx=3 "Branch B" -> carry forward across indices 0..3 and 3..n).
        let mut parents = Vec::new();
        if let Some(parent_lvl) = self.str_levels.get(1)
            && !parent_lvl.is_empty()
        {
            let mut p_vec = vec![String::new(); n];
            for (idx, text) in parent_lvl {
                if *idx < n {
                    p_vec[*idx] = text.clone();
                }
            }
            let mut last = String::new();
            for p in &mut p_vec {
                if p.is_empty() && !last.is_empty() {
                    *p = last.clone();
                } else if !p.is_empty() {
                    last = p.clone();
                }
            }
            if p_vec.iter().any(|s| !s.is_empty()) {
                parents = p_vec;
            }
        }

        (cats, parents, values)
    }
}

fn attr_str(e: &quick_xml::events::BytesStart<'_>, wanted: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let key = local_name(attr.key.as_ref());
        if key == wanted
            && let Ok(val) = attr.unescape_value()
        {
            return Some(val.into_owned());
        }
    }
    None
}

/// Parse an Office 2016+ ChartEx (`<cx:chartSpace>`) XML payload into a unified `ChartModel`.
pub(crate) fn parse_chartex_xml(xml: &[u8]) -> Result<ChartModel, ChartError> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);

    let mut model = ChartModel {
        primary_kind: ChartKind::Waterfall,
        legend_pos: LegendPos::None,
        ..ChartModel::default()
    };

    let mut data_blocks: HashMap<String, ChartExDataBlock> = HashMap::new();
    let mut cur_data_id: Option<String> = None;
    let mut cur_data = ChartExDataBlock::default();
    let mut in_str_dim = false;
    let mut in_num_dim = false;
    let mut cur_str_lvl: Vec<(usize, String)> = Vec::new();
    let mut cur_pt_idx: Option<usize> = None;
    let mut cur_text = String::new();

    // Series state
    let mut cur_series: Option<ChartSeries> = None;
    let mut cur_series_data_id: Option<String> = None;
    let mut cur_series_layout: Option<String> = None;
    let mut cur_series_has_binning = false;
    let mut cur_dpt_idx: Option<usize> = None;
    let mut series_data_bindings: Vec<(usize, String)> = Vec::new();

    // Title & axis state
    let mut in_chart_title = false;
    let mut chart_title_buf = String::new();
    let mut cur_axis: Option<ChartAxis> = None;
    let mut in_axis_title = false;
    let mut axis_title_buf = String::new();
    let mut in_series_tx = false;
    let mut series_tx_buf = String::new();
    let mut in_sp_pr = false;
    let mut in_ln = false;
    let mut in_solid_fill = false;

    let mut stack: Vec<String> = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = local_name(e.name().as_ref());
                let parent = stack.last().map(String::as_str).unwrap_or("");
                match tag.as_str() {
                    "data" if parent == "chartData" => {
                        cur_data_id = attr_str(e, "id");
                        cur_data = ChartExDataBlock::default();
                    }
                    "strDim" if cur_data_id.is_some() => {
                        let dim_type = attr_str(e, "type").unwrap_or_default();
                        in_str_dim = dim_type.is_empty() || dim_type == "cat";
                    }
                    "numDim" if cur_data_id.is_some() => {
                        let dim_type = attr_str(e, "type").unwrap_or_default();
                        in_num_dim = dim_type.is_empty() || dim_type == "val" || dim_type == "size";
                    }
                    "lvl" if in_str_dim => {
                        cur_str_lvl.clear();
                    }
                    "lvl" if in_num_dim => {
                        if let Some(fc) = attr_str(e, "formatCode")
                            && !fc.is_empty()
                        {
                            cur_data.num_fmt = Some(fc);
                        }
                    }
                    "pt" if in_str_dim || in_num_dim => {
                        cur_pt_idx = attr_str(e, "idx").and_then(|s| s.parse::<usize>().ok());
                        cur_text.clear();
                    }
                    "title" if parent == "chart" => {
                        in_chart_title = true;
                        chart_title_buf.clear();
                    }
                    "title" if cur_axis.is_some() => {
                        in_axis_title = true;
                        axis_title_buf.clear();
                    }
                    "series" => {
                        let layout_id = attr_str(e, "layoutId").unwrap_or_default();
                        cur_series_layout = Some(layout_id.clone());
                        cur_series_data_id = None;
                        cur_series_has_binning = false;
                        cur_dpt_idx = None;
                        let mut ser = ChartSeries::default();
                        let kind = map_layout_id(&layout_id);
                        ser.plot_kind = Some(kind);
                        if layout_id.eq_ignore_ascii_case("paretoLine") {
                            ser.secondary_axis = true;
                        }
                        cur_series = Some(ser);
                    }
                    "tx" if cur_series.is_some() && !in_chart_title && !in_axis_title => {
                        in_series_tx = true;
                        series_tx_buf.clear();
                    }
                    "dataPt" if cur_series.is_some() => {
                        cur_dpt_idx = attr_str(e, "idx").and_then(|s| s.parse::<usize>().ok());
                    }
                    "binning" if cur_series.is_some() => {
                        cur_series_has_binning = true;
                    }
                    "dataLabels" if cur_series.is_some() => {
                        model.show_data_labels = true;
                        if let Some(pos) = attr_str(e, "pos") {
                            model.data_label_pos = parse_cx_dlbl_pos(&pos);
                        }
                    }
                    "axis" => {
                        let id = attr_str(e, "id").unwrap_or_default();
                        let hidden = attr_str(e, "hidden").is_some_and(|v| v == "1" || v == "true");
                        cur_axis = Some(ChartAxis {
                            id,
                            deleted: hidden,
                            ..ChartAxis::default()
                        });
                    }
                    "valScaling" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.is_value = true;
                            if let Some(mn) = attr_str(e, "min").and_then(|s| s.parse::<f64>().ok())
                            {
                                ax.min = Some(mn);
                            }
                            if let Some(mx) = attr_str(e, "max").and_then(|s| s.parse::<f64>().ok())
                            {
                                ax.max = Some(mx);
                            }
                        }
                    }
                    "catScaling" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.is_value = false;
                        }
                    }
                    "majorGridlines" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.has_major_gridlines = true;
                        }
                    }
                    "minorGridlines" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.has_minor_gridlines = true;
                        }
                    }
                    "legend" => {
                        model.legend_pos = match attr_str(e, "pos").as_deref() {
                            Some("t") => LegendPos::Top,
                            Some("b") => LegendPos::Bottom,
                            Some("l") => LegendPos::Left,
                            Some("r") => LegendPos::Right,
                            Some("tr") => LegendPos::TopRight,
                            _ => LegendPos::Top,
                        };
                    }
                    "spPr" => {
                        in_sp_pr = true;
                        in_ln = false;
                        in_solid_fill = false;
                    }
                    "ln" if in_sp_pr => {
                        in_ln = true;
                        if stack.len() >= 2
                            && stack[stack.len() - 2] == "chartSpace"
                            && let Some(w) = attr_str(e, "w").and_then(|s| s.parse::<f64>().ok())
                        {
                            model.has_chart_border = true;
                            model.chart_border_width_pt = Some((w / 12700.0).clamp(0.25, 4.0));
                        }
                    }
                    "solidFill" if in_sp_pr => {
                        in_solid_fill = true;
                    }
                    "defRPr" => {
                        if stack.iter().any(|s| s == "txPr")
                            && stack.len() >= 2
                            && stack[0] == "chartSpace"
                            && let Some(sz) = attr_str(e, "sz").and_then(|s| s.parse::<f64>().ok())
                        {
                            model.default_font_size_pt = Some((sz / 100.0).clamp(6.0, 36.0));
                        }
                    }
                    _ => {}
                }
                stack.push(tag);
            }
            Ok(Event::Empty(ref e)) => {
                let tag = local_name(e.name().as_ref());
                let parent = stack.last().map(String::as_str).unwrap_or("");
                match tag.as_str() {
                    "dataId" if cur_series.is_some() => {
                        cur_series_data_id = attr_str(e, "val");
                    }
                    "idx" if parent == "subtotals" => {
                        if let (Some(ser), Some(idx)) = (
                            cur_series.as_mut(),
                            attr_str(e, "val").and_then(|s| s.parse::<usize>().ok()),
                        ) {
                            ser.subtotals.push(idx);
                        }
                    }
                    "visibility" if parent == "layoutPr" => {
                        if let Some(ser) = cur_series.as_mut() {
                            if let Some(v) = attr_str(e, "connectorLines") {
                                ser.show_connector_lines = Some(v != "0" && v != "false");
                            }
                            if let Some(v) = attr_str(e, "meanLine") {
                                ser.show_mean_line = Some(v != "0" && v != "false");
                            }
                            if let Some(v) = attr_str(e, "meanMarker") {
                                ser.show_mean_markers = Some(v != "0" && v != "false");
                            }
                            if let Some(v) = attr_str(e, "outliers") {
                                ser.show_outlier_points = Some(v != "0" && v != "false");
                            }
                        }
                    }
                    "visibility" if parent == "dataLabels" => {
                        if let Some(v) = attr_str(e, "value") {
                            model.show_val = v != "0" && v != "false";
                        }
                        if let Some(v) = attr_str(e, "categoryName") {
                            model.show_cat_name = v != "0" && v != "false";
                        }
                        if let Some(v) = attr_str(e, "seriesName") {
                            model.show_ser_name = v != "0" && v != "false";
                        }
                    }
                    "statistics" if parent == "layoutPr" => {
                        if let Some(ser) = cur_series.as_mut()
                            && attr_str(e, "quartileMethod")
                                .is_some_and(|m| m.eq_ignore_ascii_case("inclusive"))
                        {
                            ser.quartile_inclusive = true;
                        }
                    }
                    "binning" if cur_series.is_some() => {
                        cur_series_has_binning = true;
                    }
                    "dataLabels" if cur_series.is_some() => {
                        model.show_data_labels = true;
                        model.show_val = true;
                        if let Some(pos) = attr_str(e, "pos") {
                            model.data_label_pos = parse_cx_dlbl_pos(&pos);
                        }
                    }
                    "valScaling" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.is_value = true;
                            if let Some(mn) = attr_str(e, "min").and_then(|s| s.parse::<f64>().ok())
                            {
                                ax.min = Some(mn);
                            }
                            if let Some(mx) = attr_str(e, "max").and_then(|s| s.parse::<f64>().ok())
                            {
                                ax.max = Some(mx);
                            }
                        }
                    }
                    "catScaling" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.is_value = false;
                        }
                    }
                    "majorGridlines" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.has_major_gridlines = true;
                        }
                    }
                    "minorGridlines" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.has_minor_gridlines = true;
                        }
                    }
                    "numFmt" => {
                        if let Some(fc) = attr_str(e, "formatCode")
                            && !fc.is_empty()
                        {
                            if let Some(ref mut ax) = cur_axis {
                                ax.num_fmt = Some(fc);
                            } else if stack.iter().any(|s| s == "dataLabels") {
                                model.data_label_num_fmt = Some(fc);
                            }
                        }
                    }
                    "legend" => {
                        model.legend_pos = match attr_str(e, "pos").as_deref() {
                            Some("t") => LegendPos::Top,
                            Some("b") => LegendPos::Bottom,
                            Some("l") => LegendPos::Left,
                            Some("r") => LegendPos::Right,
                            Some("tr") => LegendPos::TopRight,
                            _ => LegendPos::Top,
                        };
                    }
                    "srgbClr" if in_sp_pr && in_solid_fill => {
                        if let Some(hex) = attr_str(e, "val")
                            && let Some(col) = Rgba::from_hex(&hex)
                        {
                            if in_ln && stack.first().is_some_and(|s| s == "chartSpace") {
                                model.has_chart_border = true;
                                model.chart_border_color = Some(col);
                            } else if let Some(ser) = cur_series.as_mut() {
                                if let Some(pt_idx) = cur_dpt_idx {
                                    ser.point_colors.insert(pt_idx, col);
                                } else if !in_ln {
                                    ser.color = Some(col);
                                }
                            }
                        }
                    }
                    "defRPr" => {
                        if stack.iter().any(|s| s == "txPr")
                            && stack.first().is_some_and(|s| s == "chartSpace")
                            && let Some(sz) = attr_str(e, "sz").and_then(|s| s.parse::<f64>().ok())
                        {
                            model.default_font_size_pt = Some((sz / 100.0).clamp(6.0, 36.0));
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref e)) => {
                let txt = e.xml_content().map_or_else(
                    |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                    |c| c.into_owned(),
                );
                let top = stack.last().map(String::as_str).unwrap_or("");
                if (in_str_dim || in_num_dim) && top == "pt" {
                    cur_text.push_str(&txt);
                } else if in_chart_title && (top == "t" || top == "v") {
                    chart_title_buf.push_str(&txt);
                } else if in_axis_title && (top == "t" || top == "v") {
                    axis_title_buf.push_str(&txt);
                } else if in_series_tx && (top == "t" || top == "v") {
                    series_tx_buf.push_str(&txt);
                }
            }
            Ok(Event::GeneralRef(ref e)) => {
                let decoded = decode_general_ref(e);
                let top = stack.last().map(String::as_str).unwrap_or("");
                if (in_str_dim || in_num_dim) && top == "pt" {
                    cur_text.push_str(&decoded);
                } else if in_chart_title && (top == "t" || top == "v") {
                    chart_title_buf.push_str(&decoded);
                } else if in_axis_title && (top == "t" || top == "v") {
                    axis_title_buf.push_str(&decoded);
                } else if in_series_tx && (top == "t" || top == "v") {
                    series_tx_buf.push_str(&decoded);
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "pt" if in_str_dim => {
                        let idx = cur_pt_idx.unwrap_or(cur_str_lvl.len());
                        cur_str_lvl.push((idx, cur_text.trim().to_string()));
                        cur_pt_idx = None;
                        cur_text.clear();
                    }
                    "pt" if in_num_dim => {
                        let idx = cur_pt_idx.unwrap_or(cur_data.num_points.len());
                        if let Ok(v) = cur_text.trim().parse::<f64>()
                            && v.is_finite()
                        {
                            cur_data.num_points.push((idx, v));
                        }
                        cur_pt_idx = None;
                        cur_text.clear();
                    }
                    "lvl" if in_str_dim => {
                        cur_data.str_levels.push(std::mem::take(&mut cur_str_lvl));
                    }
                    "strDim" => in_str_dim = false,
                    "numDim" => in_num_dim = false,
                    "data" => {
                        if let Some(id) = cur_data_id.take() {
                            data_blocks.insert(id, std::mem::take(&mut cur_data));
                        }
                    }
                    "title" if in_chart_title => {
                        in_chart_title = false;
                        let trimmed = chart_title_buf.trim().to_string();
                        if !trimmed.is_empty() {
                            model.title = Some(trimmed);
                        }
                    }
                    "title" if in_axis_title => {
                        in_axis_title = false;
                        let trimmed = axis_title_buf.trim().to_string();
                        if !trimmed.is_empty()
                            && let Some(ref mut ax) = cur_axis
                        {
                            ax.title = Some(trimmed);
                        }
                    }
                    "tx" if in_series_tx => {
                        in_series_tx = false;
                        let trimmed = series_tx_buf.trim().to_string();
                        if !trimmed.is_empty()
                            && let Some(ref mut ser) = cur_series
                        {
                            ser.name = trimmed;
                        }
                    }
                    "dataPt" => cur_dpt_idx = None,
                    "series" => {
                        if let Some(mut ser) = cur_series.take() {
                            if cur_series_has_binning
                                || cur_series_layout
                                    .as_deref()
                                    .is_some_and(|l| l.eq_ignore_ascii_case("clusteredColumn"))
                            {
                                ser.plot_kind = Some(ChartKind::Histogram);
                            }
                            let ser_idx = model.series.len();
                            if let Some(did) = cur_series_data_id.take() {
                                series_data_bindings.push((ser_idx, did));
                            }
                            model.series.push(ser);
                        }
                        cur_series_layout = None;
                        cur_series_has_binning = false;
                    }
                    "axis" => {
                        if let Some(ax) = cur_axis.take() {
                            model.axes.push(ax);
                        }
                    }
                    "solidFill" => in_solid_fill = false,
                    "ln" => in_ln = false,
                    "spPr" => {
                        in_sp_pr = false;
                        in_ln = false;
                        in_solid_fill = false;
                    }
                    _ => {}
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ChartError::Xml(e.to_string())),
            _ => {}
        }
        buf.clear();
    }

    // Bind materialized `<cx:data>` arrays to their corresponding `<cx:series>`
    for (ser_idx, data_id) in series_data_bindings {
        if let (Some(ser), Some(block)) = (model.series.get_mut(ser_idx), data_blocks.get(&data_id))
        {
            let (cats, parents, vals) = block.materialize();
            ser.categories = cats;
            ser.parent_categories = parents;
            ser.values = vals;
            if let Some(ref fmt) = block.num_fmt
                && model.axes.iter().all(|a| a.num_fmt.is_none())
                && let Some(val_ax) = model.axes.iter_mut().find(|a| a.is_value)
            {
                val_ax.num_fmt = Some(fmt.clone());
            }
        }
    }

    // Determine primary kind and populate plot_kinds
    if let Some(first) = model.series.first() {
        model.primary_kind = first.plot_kind.unwrap_or(ChartKind::Waterfall);
    }
    for s in &model.series {
        if let Some(k) = s.plot_kind
            && !model.plot_kinds.contains(&k)
        {
            model.plot_kinds.push(k);
        }
    }

    // Ensure a value axis exists for Waterfall / BoxWhisker / Histogram so gridlines render cleanly
    if matches!(
        model.primary_kind,
        ChartKind::Waterfall | ChartKind::BoxWhisker | ChartKind::Histogram
    ) && !model.axes.iter().any(|a| a.is_value && !a.deleted)
    {
        model.axes.push(ChartAxis {
            id: "cx-val".to_string(),
            is_value: true,
            pos: "l".to_string(),
            has_major_gridlines: true,
            ..ChartAxis::default()
        });
    }

    Ok(model)
}

fn map_layout_id(layout_id: &str) -> ChartKind {
    match layout_id {
        "waterfall" => ChartKind::Waterfall,
        "funnel" => ChartKind::Funnel,
        "treemap" => ChartKind::Treemap,
        "sunburst" => ChartKind::Sunburst,
        "boxWhisker" => ChartKind::BoxWhisker,
        "clusteredColumn" | "histogram" => ChartKind::Histogram,
        "paretoLine" => ChartKind::Line,
        "regionMap" => ChartKind::Bar,
        _ => ChartKind::Column,
    }
}

fn parse_cx_dlbl_pos(pos: &str) -> DataLabelPos {
    match pos {
        "ctr" => DataLabelPos::Center,
        "inEnd" => DataLabelPos::InsideEnd,
        "inBase" => DataLabelPos::InsideBase,
        "outEnd" => DataLabelPos::OutsideEnd,
        "t" => DataLabelPos::Top,
        "b" => DataLabelPos::Bottom,
        "l" => DataLabelPos::Left,
        "r" => DataLabelPos::Right,
        _ => DataLabelPos::BestFit,
    }
}

pub(crate) type ChartExLegendItem = (String, Rgba, bool, bool, usize);

pub(crate) fn build_chartex_legend_items(
    model: &ChartModel,
    theme_acc: Option<&[Rgba; 6]>,
) -> Option<Vec<ChartExLegendItem>> {
    match model.primary_kind {
        ChartKind::Waterfall => {
            let has_cjk = model.title.as_deref().is_some_and(contains_cjk)
                || model
                    .series
                    .first()
                    .is_some_and(|s| s.categories.iter().any(|c| contains_cjk(c)));
            let (inc_lbl, dec_lbl, tot_lbl) = if has_cjk {
                ("增加", "减少", "汇总")
            } else {
                ("Increase", "Decrease", "Total")
            };
            let inc_c = palette_color(0, theme_acc);
            let dec_c = palette_color(1, theme_acc);
            let tot_c = Rgba::rgb(0x7F, 0x7F, 0x7F);
            Some(vec![
                (inc_lbl.to_string(), inc_c, false, false, 0),
                (dec_lbl.to_string(), dec_c, false, false, 1),
                (tot_lbl.to_string(), tot_c, false, false, 2),
            ])
        }
        ChartKind::Treemap | ChartKind::Sunburst => {
            let ser = model.series.first()?;
            let mut groups: Vec<String> = Vec::new();
            let source = if !ser.parent_categories.is_empty() {
                &ser.parent_categories
            } else {
                &ser.categories
            };
            for lbl in source {
                if !lbl.is_empty() && !groups.contains(lbl) {
                    groups.push(lbl.clone());
                }
            }
            if groups.is_empty() {
                return Some(Vec::new());
            }
            Some(
                groups
                    .into_iter()
                    .enumerate()
                    .map(|(i, g)| (g, palette_color(i, theme_acc), false, false, i))
                    .collect(),
            )
        }
        _ => None,
    }
}

fn contains_cjk(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3000..=0x303F))
}

fn contrast_text_color(bg: Rgba) -> Rgba {
    let lum = 0.2126 * (bg.r as f64) + 0.7152 * (bg.g as f64) + 0.0722 * (bg.b as f64);
    if lum < 145.0 {
        Rgba::WHITE
    } else {
        Rgba::rgb(0x1E, 0x29, 0x3B)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_chartex_plot(
    cmds: &mut Vec<SceneCmd>,
    label_placer: &mut LabelPlacer,
    model: &ChartModel,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    bx: f64,
    base_fs: f64,
    dlbl_fs: f64,
    grid_gray: Rgba,
    grid_w: f64,
    tick_len: f64,
    text_black: Rgba,
    prim_ax: Option<&ChartAxis>,
    prim_fmt: Option<&str>,
    theme_acc: Option<&[Rgba; 6]>,
    fonts: &mut FontManager,
) {
    if pw <= 4.0 || ph <= 4.0 {
        return;
    }
    match model.primary_kind {
        ChartKind::Waterfall => render_waterfall(
            cmds,
            label_placer,
            model,
            px,
            py,
            pw,
            ph,
            base_fs,
            dlbl_fs,
            grid_gray,
            grid_w,
            tick_len,
            text_black,
            prim_ax,
            prim_fmt,
            theme_acc,
            fonts,
        ),
        ChartKind::Funnel => render_funnel(
            cmds,
            label_placer,
            model,
            px,
            py,
            pw,
            ph,
            bx,
            base_fs,
            dlbl_fs,
            text_black,
            prim_fmt,
            theme_acc,
            fonts,
        ),
        ChartKind::Treemap => render_treemap(
            cmds, model, px, py, pw, ph, base_fs, dlbl_fs, prim_fmt, theme_acc, fonts,
        ),
        ChartKind::Sunburst => render_sunburst(
            cmds, model, px, py, pw, ph, base_fs, dlbl_fs, theme_acc, fonts,
        ),
        ChartKind::BoxWhisker => render_box_whisker(
            cmds, model, px, py, pw, ph, base_fs, grid_gray, grid_w, tick_len, text_black, prim_ax,
            prim_fmt, theme_acc, fonts,
        ),
        ChartKind::Histogram => render_histogram_pareto(
            cmds,
            label_placer,
            model,
            px,
            py,
            pw,
            ph,
            base_fs,
            dlbl_fs,
            grid_gray,
            grid_w,
            tick_len,
            text_black,
            prim_ax,
            prim_fmt,
            theme_acc,
            fonts,
        ),
        _ => {}
    }
}

/* ============================================================================
 * 1. Waterfall Chart
 * ========================================================================== */

#[allow(clippy::too_many_arguments)]
fn render_waterfall(
    cmds: &mut Vec<SceneCmd>,
    label_placer: &mut LabelPlacer,
    model: &ChartModel,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    base_fs: f64,
    dlbl_fs: f64,
    grid_gray: Rgba,
    grid_w: f64,
    tick_len: f64,
    text_black: Rgba,
    prim_ax: Option<&ChartAxis>,
    prim_fmt: Option<&str>,
    theme_acc: Option<&[Rgba; 6]>,
    fonts: &mut FontManager,
) {
    let Some(ser) = model.series.first() else {
        return;
    };
    let n = ser.values.len().max(ser.categories.len());
    if n == 0 {
        return;
    }

    // Compute cumulative bar spans: (start_val, end_val, raw_display_val, is_total)
    let mut spans: Vec<(f64, f64, f64, bool)> = Vec::with_capacity(n);
    let mut running = 0.0_f64;
    let mut min_v = 0.0_f64;
    let mut max_v = 0.0_f64;

    for i in 0..n {
        let v = ser.values.get(i).copied().unwrap_or(0.0);
        let is_sub = ser.subtotals.contains(&i);
        let (y0, y1, disp) = if is_sub {
            let target = if v.abs() > 1e-12 || i == 0 {
                v
            } else {
                running
            };
            running = target;
            (0.0, target, target)
        } else {
            let prev = running;
            running += v;
            (prev, running, v)
        };
        min_v = min_v.min(y0).min(y1);
        max_v = max_v.max(y0).max(y1);
        spans.push((y0, y1, disp, is_sub));
    }

    let scale = build_axis_scale_opts(min_v, max_v, prim_ax, false, 8, false, ph);

    // Horizontal gridlines + Y ticks
    for &tv in &scale.ticks {
        let gy = py + ph * (1.0 - scale.norm(tv));
        push_line(cmds, px, gy, px + pw, gy, grid_gray, grid_w);
        push_line(cmds, px - tick_len, gy, px, gy, grid_gray, grid_w);
        let lbl = format_chart_number(tv, prim_fmt);
        let lw = measure_label(&lbl, base_fs, false, fonts);
        push_label(
            cmds,
            lbl,
            (px - lw - 7.0).max(2.0),
            gy + base_fs * 0.34,
            base_fs,
            text_black,
            false,
            fonts,
        );
    }
    push_line(cmds, px, py, px, py + ph, grid_gray, grid_w);
    let zero_y = py + ph * (1.0 - scale.norm(0.0_f64.clamp(scale.min, scale.max)));
    push_line(cmds, px, zero_y, px + pw, zero_y, grid_gray, grid_w * 1.15);

    let cat_w = pw / (n as f64);
    let bar_w = (cat_w * 0.58).max(4.0);
    let inc_col = ser.color.unwrap_or_else(|| palette_color(0, theme_acc));
    let dec_col = palette_color(1, theme_acc);
    let tot_col = Rgba::rgb(0x7F, 0x7F, 0x7F);
    let show_conn = ser.show_connector_lines.unwrap_or(true);

    let mut prev_end: Option<(f64, f64)> = None;
    for (i, &(y0, y1, disp, is_sub)) in spans.iter().enumerate() {
        let cx = px + (i as f64 + 0.5) * cat_w;
        let rx = cx - bar_w * 0.5;
        let py0 = py + ph * (1.0 - scale.norm(y0));
        let py1 = py + ph * (1.0 - scale.norm(y1));
        let ry = py0.min(py1);
        let bh = (py0 - py1).abs().max(1.0);

        let col = ser.point_colors.get(&i).copied().unwrap_or(if is_sub {
            tot_col
        } else if disp >= 0.0 {
            inc_col
        } else {
            dec_col
        });

        push_rect_fill(cmds, rx, ry, bar_w, bh, col, Some("chartex_waterfall_bar"));

        // Horizontal dashed connector line from previous bar end level to current bar start level
        if show_conn && let Some((prev_right, prev_y)) = prev_end {
            cmds.push(SceneCmd::StrokePath {
                ops: vec![
                    PathOp::MoveTo(prev_right, prev_y),
                    PathOp::LineTo(rx, prev_y),
                ],
                stroke: StrokeStyle {
                    color: Rgba::rgb(0x94, 0xA3, 0xB8),
                    width_pt: 0.75,
                    dash: vec![2.5, 2.0],
                    round_cap: false,
                },
                tag: Some("chartex_waterfall_conn".to_string()),
            });
        }
        prev_end = Some((rx + bar_w, py1));

        // Category label along bottom
        if let Some(cat_lbl) = ser.categories.get(i).filter(|s| !s.is_empty()) {
            let lw = measure_label(cat_lbl, base_fs, false, fonts);
            push_label(
                cmds,
                cat_lbl.clone(),
                cx - lw * 0.5,
                py + ph + base_fs * 1.45,
                base_fs,
                text_black,
                false,
                fonts,
            );
        }

        if model.show_data_labels {
            let txt = format_chart_number(disp, model.data_label_num_fmt.as_deref().or(prim_fmt));
            let lw = measure_label(&txt, dlbl_fs, false, fonts);
            let ly = if disp >= 0.0 || is_sub {
                (ry - 4.0).max(py + dlbl_fs)
            } else {
                (ry + bh + dlbl_fs + 2.0).min(py + ph - 2.0)
            };
            emit_data_label(
                cmds,
                label_placer,
                txt,
                cx - lw * 0.5,
                ly,
                dlbl_fs,
                text_black,
                fonts,
            );
        }
    }
}

/* ============================================================================
 * 2. Funnel Chart
 * ========================================================================== */

#[allow(clippy::too_many_arguments)]
fn render_funnel(
    cmds: &mut Vec<SceneCmd>,
    label_placer: &mut LabelPlacer,
    model: &ChartModel,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    bx: f64,
    base_fs: f64,
    dlbl_fs: f64,
    text_black: Rgba,
    prim_fmt: Option<&str>,
    theme_acc: Option<&[Rgba; 6]>,
    fonts: &mut FontManager,
) {
    let Some(ser) = model.series.first() else {
        return;
    };
    let n = ser.values.len().max(ser.categories.len());
    if n == 0 {
        return;
    }

    let max_val = ser
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max);
    if max_val <= 0.0 {
        return;
    }

    // Reserve left space for stage labels
    let max_lbl_w = ser
        .categories
        .iter()
        .map(|c| measure_label(c, base_fs, false, fonts))
        .fold(0.0_f64, f64::max)
        .min(pw * 0.34);
    let funnel_x = (px + max_lbl_w + 10.0).min(px + pw * 0.42);
    let funnel_w = (px + pw - funnel_x - 10.0).max(40.0);
    let center_x = funnel_x + funnel_w * 0.5;

    let row_h = ph / (n as f64);
    let bar_h = (row_h * 0.72).max(6.0);
    let base_col = ser.color.unwrap_or_else(|| palette_color(0, theme_acc));

    let mut rects: Vec<(f64, f64, f64, f64, Rgba)> = Vec::with_capacity(n);
    for i in 0..n {
        let v = ser.values.get(i).copied().unwrap_or(0.0).max(0.0);
        let frac = (v / max_val).clamp(0.04, 1.0);
        let w = funnel_w * frac;
        let rx = center_x - w * 0.5;
        let ry = py + (i as f64) * row_h + (row_h - bar_h) * 0.5;
        let col = ser
            .point_colors
            .get(&i)
            .copied()
            .unwrap_or_else(|| lighten_rgba(base_col, ((i as f32) * 0.08).min(0.65)));
        rects.push((rx, ry, w, bar_h, col));
    }

    // Subtle trapezoidal connecting bands between stages
    for i in 0..rects.len().saturating_sub(1) {
        let (x0, y0, w0, h0, c0) = rects[i];
        let (x1, y1, w1, _, _) = rects[i + 1];
        let ops = vec![
            PathOp::MoveTo(x0, y0 + h0),
            PathOp::LineTo(x0 + w0, y0 + h0),
            PathOp::LineTo(x1 + w1, y1),
            PathOp::LineTo(x1, y1),
            PathOp::Close,
        ];
        let bb = compute_path_bbox(&ops);
        cmds.push(SceneCmd::FillPath {
            ops,
            fill: FillStyle::Solid(Rgba::new(c0.r, c0.g, c0.b, 48)),
            bbox_pt: bb,
            tag: Some("chartex_funnel_band".to_string()),
        });
    }

    for (i, &(rx, ry, w, h, col)) in rects.iter().enumerate() {
        push_rect_fill(cmds, rx, ry, w, h, col, Some("chartex_funnel_bar"));

        // Stage name on left
        if let Some(cat_lbl) = ser.categories.get(i).filter(|s| !s.is_empty()) {
            let lw = measure_label(cat_lbl, base_fs, false, fonts);
            push_label(
                cmds,
                cat_lbl.clone(),
                (funnel_x - lw - 8.0).max(bx + 2.0),
                ry + h * 0.5 + base_fs * 0.34,
                base_fs,
                text_black,
                false,
                fonts,
            );
        }

        // Value label inside (or beside if bar is narrow)
        let v = ser.values.get(i).copied().unwrap_or(0.0);
        let txt = format_chart_number(v, model.data_label_num_fmt.as_deref().or(prim_fmt));
        let lw = measure_label(&txt, dlbl_fs, false, fonts);
        if lw + 8.0 <= w {
            push_label(
                cmds,
                txt,
                rx + (w - lw) * 0.5,
                ry + h * 0.5 + dlbl_fs * 0.34,
                dlbl_fs,
                contrast_text_color(col),
                true,
                fonts,
            );
        } else {
            emit_data_label(
                cmds,
                label_placer,
                txt,
                rx + w + 5.0,
                ry + h * 0.5 + dlbl_fs * 0.34,
                dlbl_fs,
                text_black,
                fonts,
            );
        }
    }
}

/* ============================================================================
 * 3. Squarified Treemap Chart (flat & 2-level hierarchical)
 * ========================================================================== */

#[derive(Clone, Copy)]
struct RectF {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Bruls–Huizing–van Wijk squarified treemap layout returning `(orig_index, RectF)` pairs.
fn squarify(items: &[(usize, f64)], bounds: RectF) -> Vec<(usize, RectF)> {
    let mut sorted: Vec<(usize, f64)> = items
        .iter()
        .copied()
        .filter(|(_, v)| v.is_finite() && *v > 0.0)
        .collect();
    sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total: f64 = sorted.iter().map(|(_, v)| *v).sum();
    if total <= 0.0 || bounds.w <= 0.0 || bounds.h <= 0.0 {
        return Vec::new();
    }

    let area_scale = (bounds.w * bounds.h) / total;
    let scaled: Vec<(usize, f64)> = sorted
        .into_iter()
        .map(|(idx, v)| (idx, v * area_scale))
        .collect();

    let mut out = Vec::with_capacity(scaled.len());
    let mut rem = bounds;
    let mut row: Vec<(usize, f64)> = Vec::new();

    for item in scaled {
        let short_side = rem.w.min(rem.h).max(1e-6);
        if row.is_empty() {
            row.push(item);
            continue;
        }
        let cur_worst = worst_aspect(&row, short_side);
        let mut candidate = row.clone();
        candidate.push(item);
        let next_worst = worst_aspect(&candidate, short_side);
        if next_worst <= cur_worst {
            row.push(item);
        } else {
            layout_treemap_row(&row, &mut rem, &mut out);
            row.clear();
            row.push(item);
        }
    }
    if !row.is_empty() {
        layout_treemap_row(&row, &mut rem, &mut out);
    }
    out
}

fn worst_aspect(row: &[(usize, f64)], short_side: f64) -> f64 {
    let sum: f64 = row.iter().map(|(_, a)| *a).sum();
    if sum <= 0.0 || short_side <= 0.0 {
        return f64::INFINITY;
    }
    let s2 = sum * sum;
    let w2 = short_side * short_side;
    let mut mx = 0.0_f64;
    let mut mn = f64::INFINITY;
    for &(_, a) in row {
        mx = mx.max(a);
        mn = mn.min(a);
    }
    if mn <= 0.0 {
        return f64::INFINITY;
    }
    ((w2 * mx) / s2).max(s2 / (w2 * mn))
}

fn layout_treemap_row(row: &[(usize, f64)], rem: &mut RectF, out: &mut Vec<(usize, RectF)>) {
    let sum: f64 = row.iter().map(|(_, a)| *a).sum();
    if sum <= 0.0 || rem.w <= 0.0 || rem.h <= 0.0 {
        return;
    }
    if rem.w >= rem.h {
        let strip_w = (sum / rem.h).min(rem.w);
        let mut cy = rem.y;
        for &(idx, a) in row {
            let th = if strip_w > 0.0 { a / strip_w } else { 0.0 };
            out.push((
                idx,
                RectF {
                    x: rem.x,
                    y: cy,
                    w: strip_w,
                    h: th.min((rem.y + rem.h - cy).max(0.0)),
                },
            ));
            cy += th;
        }
        rem.x += strip_w;
        rem.w = (rem.w - strip_w).max(0.0);
    } else {
        let strip_h = (sum / rem.w).min(rem.h);
        let mut cx = rem.x;
        for &(idx, a) in row {
            let tw = if strip_h > 0.0 { a / strip_h } else { 0.0 };
            out.push((
                idx,
                RectF {
                    x: cx,
                    y: rem.y,
                    w: tw.min((rem.x + rem.w - cx).max(0.0)),
                    h: strip_h,
                },
            ));
            cx += tw;
        }
        rem.y += strip_h;
        rem.h = (rem.h - strip_h).max(0.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_treemap(
    cmds: &mut Vec<SceneCmd>,
    model: &ChartModel,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    base_fs: f64,
    dlbl_fs: f64,
    prim_fmt: Option<&str>,
    theme_acc: Option<&[Rgba; 6]>,
    fonts: &mut FontManager,
) {
    let Some(ser) = model.series.first() else {
        return;
    };
    let n = ser.values.len();
    if n == 0 {
        return;
    }

    let plot_rect = RectF {
        x: px,
        y: py,
        w: pw,
        h: ph,
    };

    let has_parents =
        ser.parent_categories.len() == n && ser.parent_categories.iter().any(|p| !p.is_empty());

    if has_parents {
        // Group leaf indices by branch name (preserving first-seen order)
        let mut branch_order: Vec<String> = Vec::new();
        let mut branch_leaves: HashMap<String, Vec<usize>> = HashMap::new();
        for i in 0..n {
            if ser.values[i] <= 0.0 || !ser.values[i].is_finite() {
                continue;
            }
            let b = ser.parent_categories[i].clone();
            if !branch_leaves.contains_key(&b) {
                branch_order.push(b.clone());
            }
            branch_leaves.entry(b).or_default().push(i);
        }
        let branch_totals: Vec<(usize, f64)> = branch_order
            .iter()
            .enumerate()
            .map(|(bi, bname)| {
                let sum: f64 = branch_leaves
                    .get(bname)
                    .map(|idxs| idxs.iter().map(|&i| ser.values[i]).sum())
                    .unwrap_or(0.0);
                (bi, sum)
            })
            .collect();

        let branch_rects = squarify(&branch_totals, plot_rect);
        for (bi, brect) in branch_rects {
            let bname = &branch_order[bi];
            let base_col = palette_color(bi, theme_acc);
            let pad = 1.5;
            let inner_x = brect.x + pad;
            let inner_y = brect.y + pad;
            let inner_w = (brect.w - pad * 2.0).max(0.0);
            let inner_h = (brect.h - pad * 2.0).max(0.0);
            if inner_w <= 2.0 || inner_h <= 2.0 {
                continue;
            }

            // Branch container background + optional top header banner
            push_rect_fill(
                cmds,
                inner_x,
                inner_y,
                inner_w,
                inner_h,
                base_col,
                Some("chartex_treemap_branch"),
            );
            let header_h = if inner_h > base_fs * 3.0 && inner_w > 34.0 && !bname.is_empty() {
                let h = (base_fs * 1.45).min(inner_h * 0.28);
                let bw = measure_label(bname, base_fs * 0.9, true, fonts);
                if bw + 6.0 <= inner_w {
                    push_label(
                        cmds,
                        bname.clone(),
                        inner_x + 4.0,
                        inner_y + h * 0.72,
                        base_fs * 0.9,
                        contrast_text_color(base_col),
                        true,
                        fonts,
                    );
                }
                h
            } else {
                0.0
            };

            let leaves_rect = RectF {
                x: inner_x + 1.0,
                y: inner_y + header_h + 1.0,
                w: (inner_w - 2.0).max(0.0),
                h: (inner_h - header_h - 2.0).max(0.0),
            };
            if let Some(leaf_idxs) = branch_leaves.get(bname) {
                let leaf_items: Vec<(usize, f64)> =
                    leaf_idxs.iter().map(|&i| (i, ser.values[i])).collect();
                let leaf_rects = squarify(&leaf_items, leaves_rect);
                for (li, (orig_i, lrect)) in leaf_rects.into_iter().enumerate() {
                    let tile_col = ser.point_colors.get(&orig_i).copied().unwrap_or_else(|| {
                        lighten_rgba(base_col, (0.08 + (li as f32) * 0.06).min(0.65))
                    });
                    draw_treemap_tile(
                        cmds,
                        lrect,
                        tile_col,
                        ser.categories.get(orig_i).map(String::as_str).unwrap_or(""),
                        ser.values[orig_i],
                        model.show_val || model.show_data_labels,
                        model.data_label_num_fmt.as_deref().or(prim_fmt),
                        dlbl_fs,
                        fonts,
                    );
                }
            }
        }
    } else {
        let items: Vec<(usize, f64)> = (0..n).map(|i| (i, ser.values[i])).collect();
        let tiles = squarify(&items, plot_rect);
        for (rank, (orig_i, lrect)) in tiles.into_iter().enumerate() {
            let tile_col = ser
                .point_colors
                .get(&orig_i)
                .copied()
                .unwrap_or_else(|| palette_color(rank, theme_acc));
            draw_treemap_tile(
                cmds,
                lrect,
                tile_col,
                ser.categories.get(orig_i).map(String::as_str).unwrap_or(""),
                ser.values[orig_i],
                model.show_val || model.show_data_labels,
                model.data_label_num_fmt.as_deref().or(prim_fmt),
                dlbl_fs,
                fonts,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_treemap_tile(
    cmds: &mut Vec<SceneCmd>,
    r: RectF,
    col: Rgba,
    label: &str,
    val: f64,
    show_val: bool,
    num_fmt: Option<&str>,
    fs: f64,
    fonts: &mut FontManager,
) {
    let inset = 0.75;
    let x = r.x + inset;
    let y = r.y + inset;
    let w = (r.w - inset * 2.0).max(0.0);
    let h = (r.h - inset * 2.0).max(0.0);
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    push_rect_fill(cmds, x, y, w, h, col, Some("chartex_treemap_tile"));
    cmds.push(SceneCmd::StrokePath {
        ops: oxpage_model::rect_path_ops(x, y, w, h),
        stroke: StrokeStyle {
            color: Rgba::WHITE,
            width_pt: 1.0,
            dash: Vec::new(),
            round_cap: false,
        },
        tag: Some("chartex_treemap_border".to_string()),
    });

    let fg = contrast_text_color(col);
    if !label.is_empty() && h >= fs * 1.45 && w >= 20.0 {
        let lw = measure_label(label, fs, false, fonts);
        if lw + 6.0 <= w {
            push_label(
                cmds,
                label.to_string(),
                x + 4.0,
                y + fs + 2.0,
                fs,
                fg,
                false,
                fonts,
            );
        }
    }
    if show_val && h >= fs * 2.7 && w >= 24.0 {
        let vtxt = format_chart_number(val, num_fmt);
        let vw = measure_label(&vtxt, fs * 0.9, false, fonts);
        if vw + 6.0 <= w {
            push_label(
                cmds,
                vtxt,
                x + 4.0,
                y + fs * 2.2 + 2.0,
                fs * 0.9,
                fg,
                false,
                fonts,
            );
        }
    }
}

/* ============================================================================
 * 4. Sunburst Multi-Ring Radial Partition Chart
 * ========================================================================== */

fn build_annular_sector_ops(
    cx: f64,
    cy: f64,
    r_inner: f64,
    r_outer: f64,
    a0: f64,
    a1: f64,
) -> Vec<PathOp> {
    let sweep = (a1 - a0).abs();
    let steps = ((sweep / (TAU / 48.0)).ceil() as usize).clamp(4, 64);
    let mut ops = Vec::with_capacity(steps * 2 + 4);
    for s in 0..=steps {
        let t = (s as f64) / (steps as f64);
        let a = a0 + (a1 - a0) * t;
        let x = cx + r_outer * a.cos();
        let y = cy + r_outer * a.sin();
        if s == 0 {
            ops.push(PathOp::MoveTo(x, y));
        } else {
            ops.push(PathOp::LineTo(x, y));
        }
    }
    for s in (0..=steps).rev() {
        let t = (s as f64) / (steps as f64);
        let a = a0 + (a1 - a0) * t;
        let x = cx + r_inner * a.cos();
        let y = cy + r_inner * a.sin();
        ops.push(PathOp::LineTo(x, y));
    }
    ops.push(PathOp::Close);
    ops
}

#[allow(clippy::too_many_arguments)]
fn render_sunburst(
    cmds: &mut Vec<SceneCmd>,
    model: &ChartModel,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    base_fs: f64,
    dlbl_fs: f64,
    theme_acc: Option<&[Rgba; 6]>,
    fonts: &mut FontManager,
) {
    let Some(ser) = model.series.first() else {
        return;
    };
    let n = ser.values.len();
    let total: f64 = ser
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .sum();
    if n == 0 || total <= 0.0 {
        return;
    }

    let cx = px + pw * 0.5;
    let cy = py + ph * 0.5;
    let outer_r = (pw.min(ph) * 0.46).max(16.0);
    let hole_r = outer_r * 0.22;

    let has_parents =
        ser.parent_categories.len() == n && ser.parent_categories.iter().any(|p| !p.is_empty());

    let white_stroke = StrokeStyle {
        color: Rgba::WHITE,
        width_pt: 1.2,
        dash: Vec::new(),
        round_cap: false,
    };

    if has_parents {
        let mid_r = hole_r + (outer_r - hole_r) * 0.46;
        let mut branch_order: Vec<String> = Vec::new();
        let mut branch_leaves: HashMap<String, Vec<usize>> = HashMap::new();
        for i in 0..n {
            if ser.values[i] <= 0.0 || !ser.values[i].is_finite() {
                continue;
            }
            let b = ser.parent_categories[i].clone();
            if !branch_leaves.contains_key(&b) {
                branch_order.push(b.clone());
            }
            branch_leaves.entry(b).or_default().push(i);
        }

        let mut ang = -FRAC_PI_2;
        for (bi, bname) in branch_order.iter().enumerate() {
            let Some(idxs) = branch_leaves.get(bname) else {
                continue;
            };
            let bsum: f64 = idxs.iter().map(|&i| ser.values[i]).sum();
            let bsweep = TAU * (bsum / total);
            let bcol = palette_color(bi, theme_acc);

            // Inner ring branch wedge
            let bops = build_annular_sector_ops(cx, cy, hole_r, mid_r, ang, ang + bsweep);
            let bb = compute_path_bbox(&bops);
            cmds.push(SceneCmd::FillPath {
                ops: bops.clone(),
                fill: FillStyle::Solid(bcol),
                bbox_pt: bb,
                tag: Some("chartex_sunburst_branch".to_string()),
            });
            cmds.push(SceneCmd::StrokePath {
                ops: bops,
                stroke: white_stroke.clone(),
                tag: Some("chartex_sunburst_border".to_string()),
            });

            // Inner branch label when arc is wide enough
            let mid_ang = ang + bsweep * 0.5;
            let r_lbl = (hole_r + mid_r) * 0.5;
            let arc_len = r_lbl * bsweep;
            let lw = measure_label(bname, base_fs * 0.85, true, fonts);
            if !bname.is_empty() && arc_len > lw + 4.0 && (mid_r - hole_r) > base_fs {
                push_label(
                    cmds,
                    bname.clone(),
                    cx + r_lbl * mid_ang.cos() - lw * 0.5,
                    cy + r_lbl * mid_ang.sin() + base_fs * 0.3,
                    base_fs * 0.85,
                    contrast_text_color(bcol),
                    true,
                    fonts,
                );
            }

            // Outer ring leaf wedges
            let mut lang = ang;
            for (li, &orig_i) in idxs.iter().enumerate() {
                let lsweep = TAU * (ser.values[orig_i] / total);
                let lcol =
                    ser.point_colors.get(&orig_i).copied().unwrap_or_else(|| {
                        lighten_rgba(bcol, (0.14 + (li as f32) * 0.08).min(0.68))
                    });
                let lops = build_annular_sector_ops(cx, cy, mid_r, outer_r, lang, lang + lsweep);
                let lbb = compute_path_bbox(&lops);
                cmds.push(SceneCmd::FillPath {
                    ops: lops.clone(),
                    fill: FillStyle::Solid(lcol),
                    bbox_pt: lbb,
                    tag: Some("chartex_sunburst_leaf".to_string()),
                });
                cmds.push(SceneCmd::StrokePath {
                    ops: lops,
                    stroke: white_stroke.clone(),
                    tag: Some("chartex_sunburst_border".to_string()),
                });

                if let Some(lname) = ser.categories.get(orig_i).filter(|s| !s.is_empty()) {
                    let lmid = lang + lsweep * 0.5;
                    let lr = (mid_r + outer_r) * 0.5;
                    let larc = lr * lsweep;
                    let llw = measure_label(lname, dlbl_fs * 0.9, false, fonts);
                    if larc > llw + 4.0 && (outer_r - mid_r) > dlbl_fs {
                        push_label(
                            cmds,
                            lname.clone(),
                            cx + lr * lmid.cos() - llw * 0.5,
                            cy + lr * lmid.sin() + dlbl_fs * 0.3,
                            dlbl_fs * 0.9,
                            contrast_text_color(lcol),
                            false,
                            fonts,
                        );
                    }
                }
                lang += lsweep;
            }
            ang += bsweep;
        }
    } else {
        let mut ang = -FRAC_PI_2;
        for i in 0..n {
            let v = ser.values[i];
            if !v.is_finite() || v <= 0.0 {
                continue;
            }
            let sweep = TAU * (v / total);
            let col = ser
                .point_colors
                .get(&i)
                .copied()
                .unwrap_or_else(|| palette_color(i, theme_acc));
            let ops = build_annular_sector_ops(cx, cy, hole_r, outer_r, ang, ang + sweep);
            let bb = compute_path_bbox(&ops);
            cmds.push(SceneCmd::FillPath {
                ops: ops.clone(),
                fill: FillStyle::Solid(col),
                bbox_pt: bb,
                tag: Some("chartex_sunburst_leaf".to_string()),
            });
            cmds.push(SceneCmd::StrokePath {
                ops,
                stroke: white_stroke.clone(),
                tag: Some("chartex_sunburst_border".to_string()),
            });
            if let Some(lname) = ser.categories.get(i).filter(|s| !s.is_empty()) {
                let mid = ang + sweep * 0.5;
                let lr = (hole_r + outer_r) * 0.5;
                let lw = measure_label(lname, dlbl_fs, false, fonts);
                if lr * sweep > lw + 4.0 {
                    push_label(
                        cmds,
                        lname.clone(),
                        cx + lr * mid.cos() - lw * 0.5,
                        cy + lr * mid.sin() + dlbl_fs * 0.3,
                        dlbl_fs,
                        contrast_text_color(col),
                        false,
                        fonts,
                    );
                }
            }
            ang += sweep;
        }
    }
}

/* ============================================================================
 * 5. Box & Whisker Statistical Chart
 * ========================================================================== */

struct BoxStats {
    whisker_low: f64,
    q1: f64,
    median: f64,
    q3: f64,
    whisker_high: f64,
    mean: f64,
    outliers: Vec<f64>,
}

fn percentile_sorted(sorted: &[f64], p: f64, inclusive: bool) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return sorted[0];
    }
    let pos = if inclusive {
        p * ((n - 1) as f64)
    } else {
        (p * ((n + 1) as f64) - 1.0).clamp(0.0, (n - 1) as f64)
    };
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

fn compute_box_stats(samples: &[f64], inclusive: bool) -> Option<BoxStats> {
    let mut sorted: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let q1 = percentile_sorted(&sorted, 0.25, inclusive);
    let median = percentile_sorted(&sorted, 0.50, inclusive);
    let q3 = percentile_sorted(&sorted, 0.75, inclusive);
    let iqr = (q3 - q1).max(0.0);
    let low_fence = q1 - 1.5 * iqr;
    let high_fence = q3 + 1.5 * iqr;

    let mut whisker_low = q1;
    let mut whisker_high = q3;
    let mut outliers = Vec::new();
    for &v in &sorted {
        if v < low_fence || v > high_fence {
            outliers.push(v);
        } else {
            whisker_low = whisker_low.min(v);
            whisker_high = whisker_high.max(v);
        }
    }
    let mean = sorted.iter().sum::<f64>() / (sorted.len() as f64);
    Some(BoxStats {
        whisker_low,
        q1,
        median,
        q3,
        whisker_high,
        mean,
        outliers,
    })
}

#[allow(clippy::too_many_arguments)]
fn render_box_whisker(
    cmds: &mut Vec<SceneCmd>,
    model: &ChartModel,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    base_fs: f64,
    grid_gray: Rgba,
    grid_w: f64,
    tick_len: f64,
    text_black: Rgba,
    prim_ax: Option<&ChartAxis>,
    prim_fmt: Option<&str>,
    theme_acc: Option<&[Rgba; 6]>,
    fonts: &mut FontManager,
) {
    if model.series.is_empty() {
        return;
    }

    // Collect unique category names across all series (preserving first-seen order)
    let mut unique_cats: Vec<String> = Vec::new();
    for ser in &model.series {
        if ser.categories.is_empty() {
            let fallback = if ser.name.is_empty() {
                "1".to_string()
            } else {
                ser.name.clone()
            };
            if !unique_cats.contains(&fallback) {
                unique_cats.push(fallback);
            }
        } else {
            for c in &ser.categories {
                if !unique_cats.contains(c) {
                    unique_cats.push(c.clone());
                }
            }
        }
    }
    if unique_cats.is_empty() {
        return;
    }

    // Compute stats matrix [series][category]
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut all_stats: Vec<Vec<Option<BoxStats>>> = Vec::with_capacity(model.series.len());

    for ser in &model.series {
        let mut per_cat: Vec<Option<BoxStats>> = Vec::with_capacity(unique_cats.len());
        for cat in &unique_cats {
            let samples: Vec<f64> = if ser.categories.is_empty() {
                ser.values.clone()
            } else {
                ser.values
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| ser.categories.get(*i).is_some_and(|c| c == cat))
                    .map(|(_, &v)| v)
                    .collect()
            };
            let st = compute_box_stats(&samples, ser.quartile_inclusive);
            if let Some(ref s) = st {
                min_v = min_v.min(s.whisker_low);
                max_v = max_v.max(s.whisker_high);
                for &o in &s.outliers {
                    min_v = min_v.min(o);
                    max_v = max_v.max(o);
                }
            }
            per_cat.push(st);
        }
        all_stats.push(per_cat);
    }
    if !min_v.is_finite() || !max_v.is_finite() {
        return;
    }

    let scale = build_axis_scale_opts(min_v, max_v, prim_ax, false, 8, false, ph);

    // Gridlines + Y-axis ticks
    for &tv in &scale.ticks {
        let gy = py + ph * (1.0 - scale.norm(tv));
        push_line(cmds, px, gy, px + pw, gy, grid_gray, grid_w);
        push_line(cmds, px - tick_len, gy, px, gy, grid_gray, grid_w);
        let lbl = format_chart_number(tv, prim_fmt);
        let lw = measure_label(&lbl, base_fs, false, fonts);
        push_label(
            cmds,
            lbl,
            (px - lw - 7.0).max(2.0),
            gy + base_fs * 0.34,
            base_fs,
            text_black,
            false,
            fonts,
        );
    }
    push_line(cmds, px, py, px, py + ph, grid_gray, grid_w);
    push_line(cmds, px, py + ph, px + pw, py + ph, grid_gray, grid_w);

    let n_cats = unique_cats.len();
    let n_ser = model.series.len().max(1);
    let cat_w = pw / (n_cats as f64);
    let slot_w = (cat_w * 0.68) / (n_ser as f64);
    let box_w = (slot_w * 0.72).clamp(6.0, 46.0);

    for (ci, cat_lbl) in unique_cats.iter().enumerate() {
        let cx = px + (ci as f64 + 0.5) * cat_w;
        let lw = measure_label(cat_lbl, base_fs, false, fonts);
        push_label(
            cmds,
            cat_lbl.clone(),
            cx - lw * 0.5,
            py + ph + base_fs * 1.45,
            base_fs,
            text_black,
            false,
            fonts,
        );
    }

    for (si, ser) in model.series.iter().enumerate() {
        let col = series_color(ser, si, theme_acc);
        let fill_col = lighten_rgba(col, 0.35);
        let show_mean_m = ser.show_mean_markers.unwrap_or(true);
        let show_mean_l = ser.show_mean_line.unwrap_or(false);
        let show_outliers = ser.show_outlier_points.unwrap_or(true);
        let mut mean_pts: Vec<(f64, f64)> = Vec::new();

        for (ci, st_opt) in all_stats[si].iter().enumerate() {
            let Some(st) = st_opt else {
                continue;
            };
            let group_left = px + (ci as f64 + 0.5) * cat_w - (slot_w * (n_ser as f64)) * 0.5;
            let cx = group_left + (si as f64 + 0.5) * slot_w;

            let y_q1 = py + ph * (1.0 - scale.norm(st.q1));
            let y_q3 = py + ph * (1.0 - scale.norm(st.q3));
            let y_med = py + ph * (1.0 - scale.norm(st.median));
            let y_lo = py + ph * (1.0 - scale.norm(st.whisker_low));
            let y_hi = py + ph * (1.0 - scale.norm(st.whisker_high));
            let y_mean = py + ph * (1.0 - scale.norm(st.mean));
            mean_pts.push((cx, y_mean));

            // Whisker stems & caps
            let cap_half = box_w * 0.32;
            push_line(cmds, cx, y_hi, cx, y_q3, col, 1.25);
            push_line(cmds, cx - cap_half, y_hi, cx + cap_half, y_hi, col, 1.25);
            push_line(cmds, cx, y_q1, cx, y_lo, col, 1.25);
            push_line(cmds, cx - cap_half, y_lo, cx + cap_half, y_lo, col, 1.25);

            // IQR box fill + outline
            let rx = cx - box_w * 0.5;
            let ry = y_q3.min(y_q1);
            let bh = (y_q1 - y_q3).abs().max(2.0);
            push_rect_fill(cmds, rx, ry, box_w, bh, fill_col, Some("chartex_box_iqr"));
            cmds.push(SceneCmd::StrokePath {
                ops: oxpage_model::rect_path_ops(rx, ry, box_w, bh),
                stroke: StrokeStyle {
                    color: col,
                    width_pt: 1.4,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("chartex_box_outline".to_string()),
            });

            // Median line
            push_line(cmds, rx, y_med, rx + box_w, y_med, col, 2.0);

            // Mean × marker
            if show_mean_m {
                let d = 3.2;
                push_line(cmds, cx - d, y_mean - d, cx + d, y_mean + d, col, 1.3);
                push_line(cmds, cx - d, y_mean + d, cx + d, y_mean - d, col, 1.3);
            }

            // Outlier points
            if show_outliers {
                for &ov in &st.outliers {
                    let yo = py + ph * (1.0 - scale.norm(ov));
                    push_rect_fill(
                        cmds,
                        cx - 2.5,
                        yo - 2.5,
                        5.0,
                        5.0,
                        col,
                        Some("chartex_box_outlier"),
                    );
                }
            }
        }

        if show_mean_l && mean_pts.len() >= 2 {
            let mut ops = Vec::with_capacity(mean_pts.len());
            for (k, &(mx, my)) in mean_pts.iter().enumerate() {
                if k == 0 {
                    ops.push(PathOp::MoveTo(mx, my));
                } else {
                    ops.push(PathOp::LineTo(mx, my));
                }
            }
            cmds.push(SceneCmd::StrokePath {
                ops,
                stroke: StrokeStyle {
                    color: col,
                    width_pt: 1.4,
                    dash: Vec::new(),
                    round_cap: true,
                },
                tag: Some("chartex_box_mean_line".to_string()),
            });
        }
    }
}

/* ============================================================================
 * 6. Histogram & Pareto Chart
 * ========================================================================== */

#[allow(clippy::too_many_arguments)]
fn render_histogram_pareto(
    cmds: &mut Vec<SceneCmd>,
    label_placer: &mut LabelPlacer,
    model: &ChartModel,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    base_fs: f64,
    dlbl_fs: f64,
    grid_gray: Rgba,
    grid_w: f64,
    tick_len: f64,
    text_black: Rgba,
    prim_ax: Option<&ChartAxis>,
    prim_fmt: Option<&str>,
    theme_acc: Option<&[Rgba; 6]>,
    fonts: &mut FontManager,
) {
    let Some(ser) = model.series.first() else {
        return;
    };
    if ser.values.is_empty() {
        return;
    }

    let is_pareto = model
        .series
        .iter()
        .skip(1)
        .any(|s| s.secondary_axis && s.plot_kind == Some(ChartKind::Line));

    // Either use explicit category bins or auto-bin raw observations with Sturges' rule
    let (mut bin_labels, mut bin_counts): (Vec<String>, Vec<f64>) =
        if !ser.categories.is_empty() && ser.categories.iter().any(|c| !c.is_empty()) {
            let n = ser.values.len().min(ser.categories.len());
            (ser.categories[..n].to_vec(), ser.values[..n].to_vec())
        } else {
            auto_bin_histogram(&ser.values)
        };

    if is_pareto {
        // Pareto sorts bars descending by frequency/value
        let mut pairs: Vec<(String, f64)> = bin_labels.into_iter().zip(bin_counts).collect();
        pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
        bin_labels = pairs.iter().map(|(l, _)| l.clone()).collect();
        bin_counts = pairs.iter().map(|(_, v)| *v).collect();
    }

    let n = bin_counts.len();
    if n == 0 {
        return;
    }
    let max_v = bin_counts
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(0.0_f64, f64::max);
    let scale = build_axis_scale_opts(0.0, max_v, prim_ax, false, 8, false, ph);

    // Primary Y-axis gridlines & labels
    for &tv in &scale.ticks {
        let gy = py + ph * (1.0 - scale.norm(tv));
        push_line(cmds, px, gy, px + pw, gy, grid_gray, grid_w);
        push_line(cmds, px - tick_len, gy, px, gy, grid_gray, grid_w);
        let lbl = format_chart_number(tv, prim_fmt);
        let lw = measure_label(&lbl, base_fs, false, fonts);
        push_label(
            cmds,
            lbl,
            (px - lw - 7.0).max(2.0),
            gy + base_fs * 0.34,
            base_fs,
            text_black,
            false,
            fonts,
        );
    }
    push_line(cmds, px, py, px, py + ph, grid_gray, grid_w);
    push_line(cmds, px, py + ph, px + pw, py + ph, grid_gray, grid_w);

    let bin_w = pw / (n as f64);
    let bar_w = if is_pareto { bin_w * 0.72 } else { bin_w };
    let bar_col = series_color(ser, 0, theme_acc);

    for i in 0..n {
        let v = bin_counts[i].max(0.0);
        let cx = px + (i as f64 + 0.5) * bin_w;
        let rx = cx - bar_w * 0.5;
        let y_top = py + ph * (1.0 - scale.norm(v));
        let bh = (py + ph - y_top).max(0.0);
        push_rect_fill(
            cmds,
            rx,
            y_top,
            bar_w,
            bh,
            bar_col,
            Some("chartex_hist_bar"),
        );
        cmds.push(SceneCmd::StrokePath {
            ops: oxpage_model::rect_path_ops(rx, y_top, bar_w, bh),
            stroke: StrokeStyle {
                color: Rgba::WHITE,
                width_pt: 0.75,
                dash: Vec::new(),
                round_cap: false,
            },
            tag: Some("chartex_hist_border".to_string()),
        });

        let lbl = &bin_labels[i];
        let lw = measure_label(lbl, base_fs * 0.9, false, fonts);
        push_label(
            cmds,
            lbl.clone(),
            cx - lw * 0.5,
            py + ph + base_fs * 1.45,
            base_fs * 0.9,
            text_black,
            false,
            fonts,
        );

        if model.show_data_labels {
            let txt = format_chart_number(v, model.data_label_num_fmt.as_deref().or(prim_fmt));
            let dlw = measure_label(&txt, dlbl_fs, false, fonts);
            emit_data_label(
                cmds,
                label_placer,
                txt,
                cx - dlw * 0.5,
                (y_top - 4.0).max(py + dlbl_fs),
                dlbl_fs,
                text_black,
                fonts,
            );
        }
    }

    // Pareto cumulative percentage polyline on right 0%..100% axis
    if is_pareto {
        let total: f64 = bin_counts.iter().copied().filter(|v| *v > 0.0).sum();
        if total > 0.0 {
            push_line(cmds, px + pw, py, px + pw, py + ph, grid_gray, grid_w);
            for step in 0..=4 {
                let pct = (step as f64) * 0.25;
                let gy = py + ph * (1.0 - pct);
                push_line(cmds, px + pw, gy, px + pw + tick_len, gy, grid_gray, grid_w);
                push_label(
                    cmds,
                    format!("{}%", step * 25),
                    px + pw + tick_len + 4.0,
                    gy + base_fs * 0.34,
                    base_fs * 0.9,
                    text_black,
                    false,
                    fonts,
                );
            }
            let line_col = model
                .series
                .get(1)
                .map(|s| series_color(s, 1, theme_acc))
                .unwrap_or_else(|| palette_color(1, theme_acc));
            let mut cum = 0.0_f64;
            let mut ops = Vec::with_capacity(n);
            for (i, &v) in bin_counts.iter().enumerate() {
                cum += v.max(0.0);
                let frac = (cum / total).clamp(0.0, 1.0);
                let cx = px + (i as f64 + 0.5) * bin_w;
                let cy = py + ph * (1.0 - frac);
                if i == 0 {
                    ops.push(PathOp::MoveTo(cx, cy));
                } else {
                    ops.push(PathOp::LineTo(cx, cy));
                }
            }
            cmds.push(SceneCmd::StrokePath {
                ops,
                stroke: StrokeStyle {
                    color: line_col,
                    width_pt: 2.0,
                    dash: Vec::new(),
                    round_cap: true,
                },
                tag: Some("chartex_pareto_line".to_string()),
            });
        }
    }
}

fn auto_bin_histogram(values: &[f64]) -> (Vec<String>, Vec<f64>) {
    let valid: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if valid.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let min_v = valid.iter().copied().fold(f64::INFINITY, f64::min);
    let max_v = valid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if (max_v - min_v).abs() <= 1e-12 {
        return (vec![format!("[{min_v:.0}]")], vec![valid.len() as f64]);
    }
    let k = ((valid.len() as f64).log2().ceil() as usize + 1).clamp(3, 10);
    let step = (max_v - min_v) / (k as f64);
    let mut counts = vec![0.0_f64; k];
    for &v in &valid {
        let idx = (((v - min_v) / step).floor() as usize).min(k - 1);
        counts[idx] += 1.0;
    }
    let labels = (0..k)
        .map(|i| {
            let lo = min_v + (i as f64) * step;
            let hi = lo + step;
            if i == 0 {
                format!("[{lo:.1}, {hi:.1}]")
            } else {
                format!("({lo:.1}, {hi:.1}]")
            }
        })
        .collect();
    (labels, counts)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::{parse_chart_xml, render_chart_to_scene};

    #[test]
    fn chartex_waterfall_parses_subtotals_connectors_and_renders() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex"
               xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <cx:chartData>
    <cx:data id="0">
      <cx:strDim type="cat"><cx:lvl ptCount="5">
        <cx:pt idx="0">Q1 收入</cx:pt>
        <cx:pt idx="1">产品增长</cx:pt>
        <cx:pt idx="2">成本支出</cx:pt>
        <cx:pt idx="3">研发投入</cx:pt>
        <cx:pt idx="4">Q1 净利</cx:pt>
      </cx:lvl></cx:strDim>
      <cx:numDim type="val"><cx:lvl ptCount="5">
        <cx:pt idx="0">500</cx:pt>
        <cx:pt idx="1">240</cx:pt>
        <cx:pt idx="2">-180</cx:pt>
        <cx:pt idx="3">-90</cx:pt>
        <cx:pt idx="4">470</cx:pt>
      </cx:lvl></cx:numDim>
    </cx:data>
  </cx:chartData>
  <cx:chart>
    <cx:title><cx:tx><cx:txData><cx:v>季度利润瀑布图</cx:v></cx:txData></cx:tx></cx:title>
    <cx:plotArea><cx:plotAreaRegion>
      <cx:series layoutId="waterfall">
        <cx:dataId val="0"/>
        <cx:layoutPr>
          <cx:subtotals><cx:idx val="0"/><cx:idx val="4"/></cx:subtotals>
          <cx:visibility connectorLines="1"/>
        </cx:layoutPr>
        <cx:dataLabels pos="outEnd"><cx:visibility value="1"/></cx:dataLabels>
      </cx:series>
    </cx:plotAreaRegion></cx:plotArea>
    <cx:legend pos="t"/>
  </cx:chart>
</cx:chartSpace>"#
            .as_bytes();

        let model = parse_chart_xml(xml).expect("parse waterfall");
        assert_eq!(model.primary_kind, ChartKind::Waterfall);
        assert_eq!(model.title.as_deref(), Some("季度利润瀑布图"));
        assert_eq!(model.series.len(), 1);
        assert_eq!(model.series[0].subtotals, vec![0, 4]);
        assert_eq!(
            model.series[0].values,
            vec![500.0, 240.0, -180.0, -90.0, 470.0]
        );

        let mut fonts = FontManager::new();
        let cmds = render_chart_to_scene(&model, [0.0, 0.0, 480.0, 320.0], &mut fonts);
        let bars = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_waterfall_bar"))
            .count();
        let conns = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "chartex_waterfall_conn"))
            .count();
        assert_eq!(bars, 5);
        assert_eq!(conns, 4);
    }

    #[test]
    fn chartex_funnel_treemap_sunburst_boxwhisker_and_pareto_render() {
        let mut fonts = FontManager::new();

        // 1. Funnel
        let funnel_xml = br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
          <cx:chartData><cx:data id="0">
            <cx:strDim type="cat"><cx:lvl ptCount="4"><cx:pt idx="0">Visits</cx:pt><cx:pt idx="1">Leads</cx:pt><cx:pt idx="2">Demos</cx:pt><cx:pt idx="3">Closed</cx:pt></cx:lvl></cx:strDim>
            <cx:numDim type="val"><cx:lvl ptCount="4"><cx:pt idx="0">1000</cx:pt><cx:pt idx="1">420</cx:pt><cx:pt idx="2">180</cx:pt><cx:pt idx="3">65</cx:pt></cx:lvl></cx:numDim>
          </cx:data></cx:chartData>
          <cx:chart><cx:plotArea><cx:plotAreaRegion>
            <cx:series layoutId="funnel"><cx:dataId val="0"/></cx:series>
          </cx:plotAreaRegion></cx:plotArea></cx:chart>
        </cx:chartSpace>"#;
        let m_fun = parse_chart_xml(funnel_xml).expect("parse funnel");
        assert_eq!(m_fun.primary_kind, ChartKind::Funnel);
        let c_fun = render_chart_to_scene(&m_fun, [0.0, 0.0, 420.0, 280.0], &mut fonts);
        assert_eq!(
            c_fun
                .iter()
                .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_funnel_bar"))
                .count(),
            4
        );

        // 2. Hierarchical Treemap (2-level categories with sparse parent carry-forward)
        let treemap_xml = br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
          <cx:chartData><cx:data id="0">
            <cx:strDim type="cat">
              <cx:lvl ptCount="4"><cx:pt idx="0">LeafA1</cx:pt><cx:pt idx="1">LeafA2</cx:pt><cx:pt idx="2">LeafB1</cx:pt><cx:pt idx="3">LeafB2</cx:pt></cx:lvl>
              <cx:lvl ptCount="4"><cx:pt idx="0">BranchA</cx:pt><cx:pt idx="2">BranchB</cx:pt></cx:lvl>
            </cx:strDim>
            <cx:numDim type="val"><cx:lvl ptCount="4"><cx:pt idx="0">40</cx:pt><cx:pt idx="1">25</cx:pt><cx:pt idx="2">20</cx:pt><cx:pt idx="3">15</cx:pt></cx:lvl></cx:numDim>
          </cx:data></cx:chartData>
          <cx:chart><cx:plotArea><cx:plotAreaRegion>
            <cx:series layoutId="treemap"><cx:dataId val="0"/></cx:series>
          </cx:plotAreaRegion></cx:plotArea><cx:legend pos="t"/></cx:chart>
        </cx:chartSpace>"#;
        let m_tm = parse_chart_xml(treemap_xml).expect("parse treemap");
        assert_eq!(m_tm.primary_kind, ChartKind::Treemap);
        assert_eq!(
            m_tm.series[0].parent_categories,
            vec!["BranchA", "BranchA", "BranchB", "BranchB"]
        );
        let c_tm = render_chart_to_scene(&m_tm, [0.0, 0.0, 480.0, 320.0], &mut fonts);
        assert_eq!(
            c_tm.iter()
                .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_treemap_tile"))
                .count(),
            4
        );

        // 3. Sunburst (2-ring)
        let sunburst_str = String::from_utf8_lossy(treemap_xml).replace("treemap", "sunburst");
        let m_sb = parse_chart_xml(sunburst_str.as_bytes()).expect("parse sunburst");
        assert_eq!(m_sb.primary_kind, ChartKind::Sunburst);
        let c_sb = render_chart_to_scene(&m_sb, [0.0, 0.0, 480.0, 320.0], &mut fonts);
        assert_eq!(
            c_sb.iter()
                .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_sunburst_branch"))
                .count(),
            2
        );
        assert_eq!(
            c_sb.iter()
                .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_sunburst_leaf"))
                .count(),
            4
        );

        // 4. Box & Whisker with outlier
        let box_xml = br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
          <cx:chartData><cx:data id="0">
            <cx:strDim type="cat"><cx:lvl ptCount="7">
              <cx:pt idx="0">ClassA</cx:pt><cx:pt idx="1">ClassA</cx:pt><cx:pt idx="2">ClassA</cx:pt>
              <cx:pt idx="3">ClassA</cx:pt><cx:pt idx="4">ClassA</cx:pt><cx:pt idx="5">ClassA</cx:pt>
              <cx:pt idx="6">ClassA</cx:pt>
            </cx:lvl></cx:strDim>
            <cx:numDim type="val"><cx:lvl ptCount="7">
              <cx:pt idx="0">70</cx:pt><cx:pt idx="1">72</cx:pt><cx:pt idx="2">75</cx:pt>
              <cx:pt idx="3">76</cx:pt><cx:pt idx="4">78</cx:pt><cx:pt idx="5">80</cx:pt>
              <cx:pt idx="6">120</cx:pt>
            </cx:lvl></cx:numDim>
          </cx:data></cx:chartData>
          <cx:chart><cx:plotArea><cx:plotAreaRegion>
            <cx:series layoutId="boxWhisker">
              <cx:dataId val="0"/>
              <cx:layoutPr>
                <cx:visibility meanMarker="1" meanLine="0" outliers="1"/>
                <cx:statistics quartileMethod="inclusive"/>
              </cx:layoutPr>
            </cx:series>
          </cx:plotAreaRegion></cx:plotArea></cx:chart>
        </cx:chartSpace>"#;
        let m_box = parse_chart_xml(box_xml).expect("parse boxWhisker");
        assert_eq!(m_box.primary_kind, ChartKind::BoxWhisker);
        let c_box = render_chart_to_scene(&m_box, [0.0, 0.0, 420.0, 300.0], &mut fonts);
        assert_eq!(
            c_box
                .iter()
                .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_box_iqr"))
                .count(),
            1
        );
        assert_eq!(
            c_box
                .iter()
                .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_box_outlier"))
                .count(),
            1
        );

        // 5. Histogram + Pareto line combo
        let pareto_xml = br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
          <cx:chartData><cx:data id="0">
            <cx:strDim type="cat"><cx:lvl ptCount="3"><cx:pt idx="0">BugA</cx:pt><cx:pt idx="1">BugB</cx:pt><cx:pt idx="2">BugC</cx:pt></cx:lvl></cx:strDim>
            <cx:numDim type="val"><cx:lvl ptCount="3"><cx:pt idx="0">15</cx:pt><cx:pt idx="1">50</cx:pt><cx:pt idx="2">35</cx:pt></cx:lvl></cx:numDim>
          </cx:data></cx:chartData>
          <cx:chart><cx:plotArea><cx:plotAreaRegion>
            <cx:series layoutId="clusteredColumn"><cx:dataId val="0"/><cx:layoutPr><cx:binning/></cx:layoutPr></cx:series>
            <cx:series layoutId="paretoLine"><cx:dataId val="0"/></cx:series>
          </cx:plotAreaRegion></cx:plotArea></cx:chart>
        </cx:chartSpace>"#;
        let m_par = parse_chart_xml(pareto_xml).expect("parse pareto");
        assert_eq!(m_par.primary_kind, ChartKind::Histogram);
        let c_par = render_chart_to_scene(&m_par, [0.0, 0.0, 460.0, 300.0], &mut fonts);
        assert_eq!(
            c_par
                .iter()
                .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_hist_bar"))
                .count(),
            3
        );
        assert_eq!(
            c_par
                .iter()
                .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "chartex_pareto_line"))
                .count(),
            1
        );
    }
}
