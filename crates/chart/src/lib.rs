//! Shared OOXML DrawingML Chart (`c:chartSpace`) parser and vector `SceneCmd` layout engine.
//! Shared identically across DOCX, PPTX, and XLSX preview pipelines (Zero-AGPL, pure Rust).
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

mod analytics;
mod chartex;

use oxpage_font::FontManager;
use oxpage_model::{
    Affine2D, FillStyle, GradientStop, PathOp, Rgba, SceneCmd, SceneText, StrokeStyle,
    compute_path_bbox, rect_path_ops,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ChartError {
    #[error("XML parse error: {0}")]
    Xml(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChartKind {
    Column,
    ColumnStacked,
    ColumnPercentStacked,
    Bar,
    BarStacked,
    BarPercentStacked,
    Line,
    LineStacked,
    LinePercentStacked,
    Area,
    AreaStacked,
    AreaPercentStacked,
    Pie,
    Doughnut,
    Scatter,
    Bubble,
    Stock,
    Surface,
    Radar,
    Waterfall,
    Funnel,
    Treemap,
    Sunburst,
    BoxWhisker,
    Histogram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LegendPos {
    None,
    Top,
    Bottom,
    Left,
    Right,
    TopRight,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataLabelPos {
    #[default]
    BestFit,
    Center,
    InsideEnd,
    InsideBase,
    OutsideEnd,
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChartSeries {
    pub name: String,
    pub categories: Vec<String>,
    pub x_values: Vec<f64>,
    pub values: Vec<f64>,
    /// Bubble size values (`<c:bubbleSize>`) for `ChartKind::Bubble`.
    #[serde(default)]
    pub bubble_sizes: Vec<f64>,
    pub color: Option<Rgba>,
    pub plot_kind: Option<ChartKind>,
    pub secondary_axis: bool,
    #[serde(default)]
    pub show_markers: Option<bool>,
    #[serde(default)]
    pub smooth: Option<bool>,
    #[serde(default)]
    pub no_line: bool,
    #[serde(default)]
    pub explosion_pct: f64,
    #[serde(default)]
    pub point_colors: HashMap<usize, Rgba>,
    #[serde(default)]
    pub parent_categories: Vec<String>,
    #[serde(default)]
    pub subtotals: Vec<usize>,
    #[serde(default)]
    pub show_connector_lines: Option<bool>,
    #[serde(default)]
    pub show_mean_markers: Option<bool>,
    #[serde(default)]
    pub show_mean_line: Option<bool>,
    #[serde(default)]
    pub show_outlier_points: Option<bool>,
    #[serde(default)]
    pub quartile_inclusive: bool,
    /// ECMA-376 `<c:trendline>` regression / moving-average curves on this series.
    #[serde(default)]
    pub trendlines: Vec<TrendlineSpec>,
    /// ECMA-376 `<c:errBars>` vertical (`y`) and horizontal (`x`) error bars on this series.
    #[serde(default)]
    pub error_bars: Vec<ErrorBarsSpec>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrendlineKind {
    #[default]
    Linear,
    Exponential,
    Logarithmic,
    Polynomial,
    Power,
    MovingAvg,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendlineSpec {
    pub kind: TrendlineKind,
    /// Polynomial order (`2..=6`, default `2`).
    pub order: usize,
    /// Moving-average period (`>= 2`, default `2`).
    pub period: usize,
    pub forward: f64,
    pub backward: f64,
    pub disp_eq: bool,
    pub disp_r_sqr: bool,
    pub color: Option<Rgba>,
    pub width_pt: Option<f64>,
    pub dashed: bool,
}

impl Default for TrendlineSpec {
    fn default() -> Self {
        Self {
            kind: TrendlineKind::Linear,
            order: 2,
            period: 2,
            forward: 0.0,
            backward: 0.0,
            disp_eq: false,
            disp_r_sqr: false,
            color: None,
            width_pt: None,
            dashed: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorBarDirection {
    #[default]
    Y,
    X,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorBarType {
    #[default]
    Both,
    Plus,
    Minus,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorBarValType {
    #[default]
    FixedVal,
    Percentage,
    StdDev,
    StdErr,
    Custom,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ErrorBarsSpec {
    pub dir: ErrorBarDirection,
    pub bar_type: ErrorBarType,
    pub val_type: ErrorBarValType,
    pub val: Option<f64>,
    pub no_end_cap: bool,
    pub plus: Vec<f64>,
    pub minus: Vec<f64>,
    pub color: Option<Rgba>,
    pub width_pt: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChartAxis {
    pub id: String,
    pub is_value: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub major_unit: Option<f64>,
    #[serde(default)]
    pub minor_unit: Option<f64>,
    pub pos: String,
    #[serde(default)]
    pub num_fmt: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub has_major_gridlines: bool,
    #[serde(default)]
    pub has_minor_gridlines: bool,
    #[serde(default)]
    pub reversed: bool,
    #[serde(default)]
    pub log_base: Option<f64>,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartModel {
    pub title: Option<String>,
    pub primary_kind: ChartKind,
    pub plot_kinds: Vec<ChartKind>,
    pub series: Vec<ChartSeries>,
    pub legend_pos: LegendPos,
    pub show_data_labels: bool,
    #[serde(default)]
    pub show_val: bool,
    #[serde(default)]
    pub show_percent: bool,
    #[serde(default)]
    pub show_cat_name: bool,
    #[serde(default)]
    pub show_ser_name: bool,
    #[serde(default)]
    pub data_label_pos: DataLabelPos,
    #[serde(default)]
    pub data_label_num_fmt: Option<String>,
    pub axes: Vec<ChartAxis>,
    pub hole_size_pct: f64,
    #[serde(default = "default_gap_width_pct")]
    pub gap_width_pct: f64,
    #[serde(default)]
    pub default_font_size_pt: Option<f64>,
    #[serde(default)]
    pub has_chart_border: bool,
    #[serde(default)]
    pub radar_filled: bool,
    #[serde(default)]
    pub radar_markers: bool,
    #[serde(default)]
    pub scatter_lines: bool,
    #[serde(default = "default_true")]
    pub scatter_markers: bool,
    #[serde(default)]
    pub scatter_smooth: bool,
    #[serde(default = "default_true")]
    pub line_markers_default: bool,
    #[serde(default)]
    pub chart_style: Option<u32>,
    #[serde(default)]
    pub first_slice_ang_deg: f64,
    #[serde(default)]
    pub bg_image_rid: Option<String>,
    #[serde(default)]
    pub chart_border_color: Option<Rgba>,
    #[serde(default)]
    pub chart_border_width_pt: Option<f64>,
    /// Whether this chart uses a 3D OOXML plot (`bar3DChart`, `pie3DChart`, `area3DChart`, `line3DChart`).
    #[serde(default)]
    pub is_3d: bool,
    /// `<c:view3D><c:rotX val="..."/>` vertical viewing tilt in degrees (`-90..=90`).
    #[serde(default)]
    pub rot_x: Option<i32>,
    /// `<c:view3D><c:rotY val="..."/>` horizontal rotation in degrees (`0..=360`).
    #[serde(default)]
    pub rot_y: Option<i32>,
    /// `<c:view3D><c:depthPercent val="..."/>` 3D depth percentage (`20..=2000`, default `100`).
    #[serde(default)]
    pub depth_pct: Option<u32>,
    /// `<c:bubbleScale val="..."/>` bubble size scale percentage (`0..=300`, default `100`).
    #[serde(default)]
    pub bubble_scale_pct: Option<f64>,
}

fn default_gap_width_pct() -> f64 {
    150.0
}

fn default_true() -> bool {
    true
}

impl Default for ChartModel {
    fn default() -> Self {
        Self {
            title: None,
            primary_kind: ChartKind::Column,
            plot_kinds: Vec::new(),
            series: Vec::new(),
            legend_pos: LegendPos::None,
            show_data_labels: false,
            show_val: false,
            show_percent: false,
            show_cat_name: false,
            show_ser_name: false,
            data_label_pos: DataLabelPos::BestFit,
            data_label_num_fmt: None,
            axes: Vec::new(),
            hole_size_pct: 50.0,
            gap_width_pct: 150.0,
            default_font_size_pt: None,
            has_chart_border: false,
            radar_filled: false,
            radar_markers: false,
            scatter_lines: false,
            scatter_markers: true,
            scatter_smooth: false,
            line_markers_default: true,
            chart_style: None,
            first_slice_ang_deg: 0.0,
            bg_image_rid: None,
            chart_border_color: None,
            chart_border_width_pt: None,
            is_3d: false,
            rot_x: None,
            rot_y: None,
            depth_pct: None,
            bubble_scale_pct: None,
        }
    }
}

/// Optional host-supplied theme & typography settings for chart rendering.
#[derive(Debug, Clone)]
pub struct ChartRenderOptions {
    /// Theme `accent1..accent6` colors from the host presentation/workbook/document.
    pub theme_accents: Option<[Rgba; 6]>,
    /// Fallback base font size (pt) when chart XML omits `<c:txPr><a:defRPr sz="..."/>`.
    pub base_font_pt: f64,
    /// Fallback chart title font size (pt) when chart XML omits `<c:txPr>`.
    pub title_font_pt: f64,
    /// Force drawing a subtle outer border even when `<c:chartSpace><c:spPr><a:ln>` is absent.
    pub draw_outer_border: bool,
    /// Skip drawing an opaque white `chart_bg` rectangle (e.g. when the host drew a `<a:blipFill>` picture background).
    pub transparent_bg: bool,
}

impl Default for ChartRenderOptions {
    fn default() -> Self {
        Self {
            theme_accents: None,
            base_font_pt: 10.0,
            title_font_pt: 14.0,
            draw_outer_border: false,
            transparent_bg: false,
        }
    }
}

/// Default Office 2007+ accent palette (`accent1..accent6` + dark variants).
pub const DEFAULT_CHART_PALETTE: [Rgba; 8] = [
    Rgba::rgb(0x4F, 0x81, 0xBD), // Accent 1 (steel blue)
    Rgba::rgb(0xC0, 0x50, 0x4D), // Accent 2 (brick red)
    Rgba::rgb(0x9B, 0xBB, 0x59), // Accent 3 (olive green)
    Rgba::rgb(0x80, 0x64, 0xA2), // Accent 4 (purple)
    Rgba::rgb(0x4B, 0xAC, 0xC6), // Accent 5 (aqua)
    Rgba::rgb(0xF7, 0x96, 0x46), // Accent 6 (orange)
    Rgba::rgb(0x2C, 0x4D, 0x75),
    Rgba::rgb(0x77, 0x2C, 0x2A),
];

/// Alias for `render_chart_to_scene`.
pub use render_chart_to_scene as layout_chart;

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

fn attr_val(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    for a in e.attributes().flatten() {
        let k = local_name(a.key.as_ref());
        if k == key {
            let raw = String::from_utf8_lossy(a.value.as_ref());
            let decoded = match quick_xml::escape::unescape(&raw) {
                Ok(c) => c.into_owned(),
                Err(_) => raw.into_owned(),
            };
            return Some(decoded);
        }
    }
    None
}

fn bool_attr_default_true(e: &quick_xml::events::BytesStart<'_>) -> bool {
    !matches!(attr_val(e, "val").as_deref(), Some("0") | Some("false"))
}

fn parse_dlbl_pos(val: &str) -> DataLabelPos {
    match val {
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

/// Parse OOXML `xl/charts/chart*.xml` or `ppt/charts/chart*.xml` into a format-agnostic `ChartModel`.
pub fn parse_chart_xml(xml: &[u8]) -> Result<ChartModel, ChartError> {
    if chartex::is_chartex_xml(xml) {
        return chartex::parse_chartex_xml(xml);
    }
    let mut reader = Reader::from_reader(xml);
    // Preserve whitespace so adjacent Event::Text + Event::GeneralRef never drop spaces around `&amp;`.
    reader.config_mut().trim_text(false);

    let mut model = ChartModel::default();
    let mut stack: Vec<String> = Vec::new();

    let mut current_plot_kind: Option<ChartKind> = None;
    let mut current_bar_dir = String::from("col");
    let mut current_grouping = String::from("clustered");
    let mut plot_series_start: usize = 0;

    let mut cur_ser: Option<ChartSeries> = None;
    let mut cur_axis: Option<ChartAxis> = None;
    let mut in_title = false;
    let mut title_buf = String::new();
    let mut in_ax_title = false;
    let mut ax_title_buf = String::new();
    let mut in_legend = false;
    let mut in_dlbls = false;
    let mut in_ser_tx = false;
    let mut in_cat = false;
    let mut in_xval = false;
    let mut in_val = false;
    let mut in_bubble_size = false;
    let mut in_v = false;
    let mut v_buf = String::new();
    let mut in_marker = false;
    let mut in_top_txpr = false;
    let mut in_dpt = false;
    let mut cur_dpt_idx: Option<usize> = None;
    let mut cur_pt_idx: usize = 0;
    let mut cur_trendline: Option<TrendlineSpec> = None;
    let mut cur_err_bars: Option<ErrorBarsSpec> = None;
    let mut in_err_plus = false;
    let mut in_err_minus = false;

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                let parent_tag = stack.last().cloned().unwrap_or_default();
                stack.push(tag.clone());
                match tag.as_str() {
                    "title" => {
                        if cur_axis.is_some() {
                            in_ax_title = true;
                            ax_title_buf.clear();
                        } else if !stack.iter().any(|s| s == "valAx" || s == "catAx") {
                            in_title = true;
                            title_buf.clear();
                        }
                    }
                    "legend" => {
                        in_legend = true;
                        model.legend_pos = LegendPos::Bottom;
                    }
                    "dLbls" => {
                        in_dlbls = true;
                    }
                    "marker" => {
                        in_marker = true;
                    }
                    "txPr" if parent_tag == "chartSpace" => {
                        in_top_txpr = true;
                    }
                    "dPt" if cur_ser.is_some() => {
                        in_dpt = true;
                        cur_dpt_idx = None;
                    }
                    "trendline" if cur_ser.is_some() => {
                        cur_trendline = Some(TrendlineSpec::default());
                    }
                    "errBars" if cur_ser.is_some() => {
                        cur_err_bars = Some(ErrorBarsSpec::default());
                        in_err_plus = false;
                        in_err_minus = false;
                    }
                    "plus" if cur_err_bars.is_some() => in_err_plus = true,
                    "minus" if cur_err_bars.is_some() => in_err_minus = true,
                    "ln" if cur_trendline.is_some() => {
                        if let Some(ref mut tl) = cur_trendline
                            && let Some(w) = attr_val(&e, "w").and_then(|s| s.parse::<f64>().ok())
                        {
                            tl.width_pt = Some((w / 12700.0).max(0.4));
                        }
                    }
                    "ln" if cur_err_bars.is_some() => {
                        if let Some(ref mut eb) = cur_err_bars
                            && let Some(w) = attr_val(&e, "w").and_then(|s| s.parse::<f64>().ok())
                        {
                            eb.width_pt = Some((w / 12700.0).max(0.4));
                        }
                    }
                    "ln" if parent_tag == "spPr"
                        && stack.len() >= 3
                        && stack[stack.len() - 3] == "chartSpace" =>
                    {
                        model.has_chart_border = true;
                        if let Some(w_emu) = attr_val(&e, "w").and_then(|s| s.parse::<f64>().ok())
                            && w_emu > 0.0
                        {
                            model.chart_border_width_pt = Some((w_emu / 12700.0).clamp(0.5, 4.0));
                        }
                    }
                    "blip"
                        if parent_tag == "blipFill"
                            && stack.len() >= 4
                            && stack[stack.len() - 3] == "spPr"
                            && stack[stack.len() - 4] == "chartSpace" =>
                    {
                        if let Some(rid) = attr_val(&e, "embed") {
                            model.bg_image_rid = Some(rid);
                        }
                    }
                    "barChart" | "bar3DChart" => {
                        if tag == "bar3DChart" {
                            model.is_3d = true;
                        }
                        current_bar_dir = "col".to_string();
                        current_grouping = "clustered".to_string();
                        current_plot_kind = Some(ChartKind::Column);
                        plot_series_start = model.series.len();
                    }
                    "lineChart" | "line3DChart" => {
                        if tag == "line3DChart" {
                            model.is_3d = true;
                        }
                        current_grouping = "standard".to_string();
                        current_plot_kind = Some(ChartKind::Line);
                        plot_series_start = model.series.len();
                    }
                    "areaChart" | "area3DChart" => {
                        if tag == "area3DChart" {
                            model.is_3d = true;
                        }
                        current_grouping = "standard".to_string();
                        current_plot_kind = Some(ChartKind::Area);
                        plot_series_start = model.series.len();
                    }
                    "pieChart" | "pie3DChart" => {
                        if tag == "pie3DChart" {
                            model.is_3d = true;
                        }
                        current_plot_kind = Some(ChartKind::Pie);
                        plot_series_start = model.series.len();
                    }
                    "doughnutChart" => {
                        current_plot_kind = Some(ChartKind::Doughnut);
                        plot_series_start = model.series.len();
                    }
                    "scatterChart" => {
                        current_plot_kind = Some(ChartKind::Scatter);
                        plot_series_start = model.series.len();
                    }
                    "bubbleChart" => {
                        current_plot_kind = Some(ChartKind::Bubble);
                        plot_series_start = model.series.len();
                    }
                    "stockChart" => {
                        current_plot_kind = Some(ChartKind::Stock);
                        plot_series_start = model.series.len();
                    }
                    "surfaceChart" | "surface3DChart" => {
                        if tag == "surface3DChart" {
                            model.is_3d = true;
                        }
                        current_plot_kind = Some(ChartKind::Surface);
                        plot_series_start = model.series.len();
                    }
                    "radarChart" => {
                        current_plot_kind = Some(ChartKind::Radar);
                        plot_series_start = model.series.len();
                    }
                    "ser" => {
                        cur_ser = Some(ChartSeries {
                            plot_kind: current_plot_kind,
                            secondary_axis: !model.plot_kinds.is_empty(),
                            ..ChartSeries::default()
                        });
                    }
                    "tx" if cur_ser.is_some() => in_ser_tx = true,
                    "cat" => in_cat = true,
                    "xVal" => in_xval = true,
                    "val" | "yVal" => in_val = true,
                    "bubbleSize" => in_bubble_size = true,
                    "pt" => {
                        cur_pt_idx = attr_val(&e, "idx")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(usize::MAX);
                    }
                    "v" => {
                        in_v = true;
                        v_buf.clear();
                    }
                    "valAx" => {
                        cur_axis = Some(ChartAxis {
                            is_value: true,
                            ..ChartAxis::default()
                        });
                    }
                    "catAx" => {
                        cur_axis = Some(ChartAxis {
                            is_value: false,
                            ..ChartAxis::default()
                        });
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
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = local_name(e.name().as_ref());
                let parent_tag = stack.last().map(String::as_str).unwrap_or("");
                match tag.as_str() {
                    "legend" => {
                        model.legend_pos = LegendPos::Bottom;
                    }
                    "barDir" => {
                        if let Some(v) = attr_val(&e, "val") {
                            current_bar_dir = v;
                        }
                    }
                    "grouping" => {
                        if let Some(v) = attr_val(&e, "val") {
                            current_grouping = v;
                        }
                    }
                    "gapWidth" => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()) {
                            model.gap_width_pct = v.clamp(0.0, 500.0);
                        }
                    }
                    "holeSize" => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()) {
                            model.hole_size_pct = v.clamp(10.0, 90.0);
                        }
                    }
                    "firstSliceAng" => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()) {
                            model.first_slice_ang_deg = v.rem_euclid(360.0);
                        }
                    }
                    "rotX" if parent_tag == "view3D" => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<i32>().ok()) {
                            model.rot_x = Some(v.clamp(-90, 90));
                        }
                    }
                    "rotY" if parent_tag == "view3D" => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<i32>().ok()) {
                            model.rot_y = Some(v.clamp(0, 360));
                        }
                    }
                    "depthPercent" if parent_tag == "view3D" => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()) {
                            model.depth_pct = Some(v.clamp(20, 2000));
                        }
                    }
                    "bubbleScale" => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()) {
                            model.bubble_scale_pct = Some(v.clamp(0.0, 300.0));
                        }
                    }
                    "idx" if in_dpt => {
                        cur_dpt_idx = attr_val(&e, "val").and_then(|s| s.parse::<usize>().ok());
                    }
                    "blip"
                        if parent_tag == "blipFill"
                            && stack.len() >= 3
                            && stack[stack.len() - 2] == "spPr"
                            && stack[stack.len() - 3] == "chartSpace" =>
                    {
                        if let Some(rid) = attr_val(&e, "embed") {
                            model.bg_image_rid = Some(rid);
                        }
                    }
                    "radarStyle" => match attr_val(&e, "val").as_deref() {
                        Some("filled") => model.radar_filled = true,
                        Some("marker") => model.radar_markers = true,
                        _ => {}
                    },
                    "scatterStyle" => {
                        if let Some(v) = attr_val(&e, "val") {
                            match v.as_str() {
                                "line" => {
                                    model.scatter_lines = true;
                                    model.scatter_markers = false;
                                }
                                "lineMarker" => {
                                    model.scatter_lines = true;
                                    model.scatter_markers = true;
                                }
                                "smooth" => {
                                    model.scatter_lines = true;
                                    model.scatter_smooth = true;
                                    model.scatter_markers = false;
                                }
                                "smoothMarker" => {
                                    model.scatter_lines = true;
                                    model.scatter_smooth = true;
                                    model.scatter_markers = true;
                                }
                                _ => {
                                    model.scatter_lines = false;
                                    model.scatter_markers = true;
                                }
                            }
                        }
                    }
                    "marker" if cur_ser.is_none() => {
                        model.line_markers_default = bool_attr_default_true(&e);
                    }
                    "symbol" if in_marker => {
                        if let (Some(ser), Some(sym)) = (&mut cur_ser, attr_val(&e, "val")) {
                            ser.show_markers = Some(sym != "none");
                        }
                    }
                    "smooth" => {
                        let on = bool_attr_default_true(&e);
                        if let Some(ref mut ser) = cur_ser {
                            ser.smooth = Some(on);
                        }
                    }
                    "explosion" => {
                        if let (Some(ser), Some(v)) = (
                            &mut cur_ser,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            ser.explosion_pct = v.clamp(0.0, 100.0);
                        }
                    }
                    "legendPos" if in_legend => {
                        if let Some(v) = attr_val(&e, "val") {
                            model.legend_pos = match v.as_str() {
                                "t" => LegendPos::Top,
                                "b" => LegendPos::Bottom,
                                "l" => LegendPos::Left,
                                "r" => LegendPos::Right,
                                "tr" => LegendPos::TopRight,
                                _ => LegendPos::Bottom,
                            };
                        }
                    }
                    "showVal" => {
                        if bool_attr_default_true(&e) {
                            model.show_val = true;
                            model.show_data_labels = true;
                        }
                    }
                    "showPercent" => {
                        if bool_attr_default_true(&e) {
                            model.show_percent = true;
                            model.show_data_labels = true;
                        }
                    }
                    "showCatName" => {
                        if bool_attr_default_true(&e) {
                            model.show_cat_name = true;
                        }
                    }
                    "showSerName" => {
                        if bool_attr_default_true(&e) {
                            model.show_ser_name = true;
                        }
                    }
                    "dLblPos" => {
                        if let Some(v) = attr_val(&e, "val") {
                            model.data_label_pos = parse_dlbl_pos(&v);
                        }
                    }
                    "numFmt" => {
                        if let Some(code) = attr_val(&e, "formatCode").filter(|s| !s.is_empty()) {
                            if let Some(ref mut ax) = cur_axis {
                                ax.num_fmt = Some(code);
                            } else if in_dlbls {
                                model.data_label_num_fmt = Some(code);
                            }
                        }
                    }
                    "srgbClr" => {
                        if let Some(color) = attr_val(&e, "val").and_then(|h| Rgba::from_hex(&h)) {
                            if let Some(ref mut tl) = cur_trendline {
                                if tl.color.is_none() {
                                    tl.color = Some(color);
                                }
                            } else if let Some(ref mut eb) = cur_err_bars {
                                if eb.color.is_none() {
                                    eb.color = Some(color);
                                }
                            } else if in_dpt {
                                if let (Some(ser), Some(didx)) = (&mut cur_ser, cur_dpt_idx) {
                                    ser.point_colors.entry(didx).or_insert(color);
                                }
                            } else if let Some(ref mut ser) = cur_ser {
                                if ser.color.is_none() {
                                    ser.color = Some(color);
                                }
                            } else if stack.len() >= 4
                                && stack[stack.len() - 4] == "chartSpace"
                                && stack[stack.len() - 3] == "spPr"
                                && stack[stack.len() - 2] == "ln"
                            {
                                model.chart_border_color = Some(color);
                            }
                        }
                    }
                    "trendlineType" if cur_trendline.is_some() => {
                        if let (Some(tl), Some(v)) = (&mut cur_trendline, attr_val(&e, "val")) {
                            tl.kind = match v.as_str() {
                                "exp" => TrendlineKind::Exponential,
                                "log" => TrendlineKind::Logarithmic,
                                "poly" => TrendlineKind::Polynomial,
                                "power" => TrendlineKind::Power,
                                "movingAvg" => TrendlineKind::MovingAvg,
                                _ => TrendlineKind::Linear,
                            };
                        }
                    }
                    "order" if cur_trendline.is_some() => {
                        if let (Some(tl), Some(v)) = (
                            &mut cur_trendline,
                            attr_val(&e, "val").and_then(|s| s.parse::<usize>().ok()),
                        ) {
                            tl.order = v.clamp(2, 6);
                        }
                    }
                    "period" if cur_trendline.is_some() => {
                        if let (Some(tl), Some(v)) = (
                            &mut cur_trendline,
                            attr_val(&e, "val").and_then(|s| s.parse::<usize>().ok()),
                        ) {
                            tl.period = v.max(2);
                        }
                    }
                    "forward" if cur_trendline.is_some() => {
                        if let (Some(tl), Some(v)) = (
                            &mut cur_trendline,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            tl.forward = v.max(0.0);
                        }
                    }
                    "backward" if cur_trendline.is_some() => {
                        if let (Some(tl), Some(v)) = (
                            &mut cur_trendline,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            tl.backward = v.max(0.0);
                        }
                    }
                    "dispEq" if cur_trendline.is_some() => {
                        if let Some(ref mut tl) = cur_trendline {
                            tl.disp_eq = bool_attr_default_true(&e);
                        }
                    }
                    "dispRSqr" if cur_trendline.is_some() => {
                        if let Some(ref mut tl) = cur_trendline {
                            tl.disp_r_sqr = bool_attr_default_true(&e);
                        }
                    }
                    "prstDash" if cur_trendline.is_some() => {
                        if let (Some(tl), Some(v)) = (&mut cur_trendline, attr_val(&e, "val")) {
                            tl.dashed = v != "solid";
                        }
                    }
                    "errDir" if cur_err_bars.is_some() => {
                        if let (Some(eb), Some(v)) = (&mut cur_err_bars, attr_val(&e, "val")) {
                            eb.dir = if v == "x" {
                                ErrorBarDirection::X
                            } else {
                                ErrorBarDirection::Y
                            };
                        }
                    }
                    "errBarType" if cur_err_bars.is_some() => {
                        if let (Some(eb), Some(v)) = (&mut cur_err_bars, attr_val(&e, "val")) {
                            eb.bar_type = match v.as_str() {
                                "plus" => ErrorBarType::Plus,
                                "minus" => ErrorBarType::Minus,
                                _ => ErrorBarType::Both,
                            };
                        }
                    }
                    "errValType" if cur_err_bars.is_some() => {
                        if let (Some(eb), Some(v)) = (&mut cur_err_bars, attr_val(&e, "val")) {
                            eb.val_type = match v.as_str() {
                                "percentage" => ErrorBarValType::Percentage,
                                "stdDev" => ErrorBarValType::StdDev,
                                "stdErr" => ErrorBarValType::StdErr,
                                "cust" => ErrorBarValType::Custom,
                                _ => ErrorBarValType::FixedVal,
                            };
                        }
                    }
                    "val" if cur_err_bars.is_some() => {
                        if let (Some(eb), Some(v)) = (
                            &mut cur_err_bars,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            eb.val = Some(v);
                        }
                    }
                    "noEndCap" if cur_err_bars.is_some() => {
                        if let Some(ref mut eb) = cur_err_bars {
                            eb.no_end_cap = bool_attr_default_true(&e);
                        }
                    }
                    "axId" => {
                        if let (Some(ax), Some(v)) = (&mut cur_axis, attr_val(&e, "val")) {
                            ax.id = v;
                        }
                    }
                    "axPos" => {
                        if let (Some(ax), Some(v)) = (&mut cur_axis, attr_val(&e, "val")) {
                            ax.pos = v;
                        }
                    }
                    "min" => {
                        if let (Some(ax), Some(v)) = (
                            &mut cur_axis,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            ax.min = Some(v);
                        }
                    }
                    "max" => {
                        if let (Some(ax), Some(v)) = (
                            &mut cur_axis,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            ax.max = Some(v);
                        }
                    }
                    "majorUnit" => {
                        if let (Some(ax), Some(v)) = (
                            &mut cur_axis,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            ax.major_unit = Some(v);
                        }
                    }
                    "minorUnit" => {
                        if let (Some(ax), Some(v)) = (
                            &mut cur_axis,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            ax.minor_unit = Some(v);
                        }
                    }
                    "orientation" => {
                        if let Some(ref mut ax) = cur_axis
                            && attr_val(&e, "val").as_deref() == Some("maxMin")
                        {
                            ax.reversed = true;
                        }
                    }
                    "logBase" => {
                        if let (Some(ax), Some(v)) = (
                            &mut cur_axis,
                            attr_val(&e, "val").and_then(|s| s.parse::<f64>().ok()),
                        ) && v > 1.0
                        {
                            ax.log_base = Some(v);
                        }
                    }
                    "delete" => {
                        if let Some(ref mut ax) = cur_axis {
                            ax.deleted = bool_attr_default_true(&e);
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
                    "defRPr" if in_top_txpr => {
                        if let Some(sz) = attr_val(&e, "sz").and_then(|s| s.parse::<f64>().ok())
                            && sz >= 400.0
                        {
                            model.default_font_size_pt = Some((sz / 100.0).clamp(6.0, 48.0));
                        }
                    }
                    "style" if cur_ser.is_none() && cur_axis.is_none() => {
                        if model.chart_style.is_none()
                            && let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok())
                        {
                            model.chart_style = Some(v);
                        }
                    }
                    "noFill" => {
                        if parent_tag == "ln"
                            && stack.len() >= 3
                            && stack[stack.len() - 3] == "chartSpace"
                        {
                            model.has_chart_border = false;
                        } else if parent_tag == "ln"
                            && !in_marker
                            && let Some(ref mut ser) = cur_ser
                        {
                            ser.no_line = true;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                let txt = e.xml_content().map_or_else(
                    |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                    |c| c.into_owned(),
                );
                let top = stack.last().map(String::as_str).unwrap_or("");
                if in_ax_title && (top == "t" || top == "v") {
                    ax_title_buf.push_str(&txt);
                } else if in_title && (top == "t" || top == "v") {
                    title_buf.push_str(&txt);
                } else if in_v {
                    v_buf.push_str(&txt);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                let txt = decode_general_ref(&e);
                let top = stack.last().map(String::as_str).unwrap_or("");
                if in_ax_title && (top == "t" || top == "v") {
                    ax_title_buf.push_str(&txt);
                } else if in_title && (top == "t" || top == "v") {
                    title_buf.push_str(&txt);
                } else if in_v {
                    v_buf.push_str(&txt);
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                stack.pop();
                match tag.as_str() {
                    "title" if in_ax_title => {
                        in_ax_title = false;
                        if let Some(ref mut ax) = cur_axis
                            && !ax_title_buf.trim().is_empty()
                        {
                            ax.title = Some(ax_title_buf.trim().to_string());
                        }
                    }
                    "title" if in_title => {
                        in_title = false;
                        if !title_buf.trim().is_empty() {
                            model.title = Some(title_buf.trim().to_string());
                        }
                    }
                    "legend" => in_legend = false,
                    "dLbls" => in_dlbls = false,
                    "dPt" => {
                        in_dpt = false;
                        cur_dpt_idx = None;
                    }
                    "trendline" => {
                        if let (Some(ser), Some(tl)) = (&mut cur_ser, cur_trendline.take()) {
                            ser.trendlines.push(tl);
                        }
                    }
                    "plus" => in_err_plus = false,
                    "minus" => in_err_minus = false,
                    "errBars" => {
                        if let (Some(ser), Some(eb)) = (&mut cur_ser, cur_err_bars.take()) {
                            ser.error_bars.push(eb);
                        }
                        in_err_plus = false;
                        in_err_minus = false;
                    }
                    "marker" => in_marker = false,
                    "txPr" if in_top_txpr => in_top_txpr = false,
                    "tx" => in_ser_tx = false,
                    "cat" => in_cat = false,
                    "xVal" => in_xval = false,
                    "val" | "yVal" => in_val = false,
                    "bubbleSize" => in_bubble_size = false,
                    "v" => {
                        in_v = false;
                        let txt = v_buf.trim().to_string();
                        const MAX_CHART_PT_IDX: usize = 50_000;
                        if !txt.is_empty()
                            && let Some(ref mut eb) = cur_err_bars
                            && (in_err_plus || in_err_minus)
                            && let Ok(fv) = txt.parse::<f64>()
                            && cur_pt_idx < MAX_CHART_PT_IDX
                        {
                            let dst = if in_err_plus {
                                &mut eb.plus
                            } else {
                                &mut eb.minus
                            };
                            if let Some(needed) = cur_pt_idx.checked_add(1)
                                && dst.len() < needed
                            {
                                dst.resize(needed, 0.0);
                            }
                            if let Some(slot) = dst.get_mut(cur_pt_idx) {
                                *slot = fv;
                            }
                        } else if !txt.is_empty()
                            && let Some(ref mut ser) = cur_ser
                        {
                            if in_ser_tx {
                                if ser.name.is_empty() {
                                    ser.name = txt;
                                }
                            } else if in_cat && cur_pt_idx < MAX_CHART_PT_IDX {
                                if let Some(needed) = cur_pt_idx.checked_add(1)
                                    && ser.categories.len() < needed
                                {
                                    ser.categories.resize(needed, String::new());
                                }
                                if let Some(slot) = ser.categories.get_mut(cur_pt_idx) {
                                    *slot = txt;
                                }
                            } else if in_xval && cur_pt_idx < MAX_CHART_PT_IDX {
                                if let Ok(fv) = txt.parse::<f64>() {
                                    if let Some(needed) = cur_pt_idx.checked_add(1)
                                        && ser.x_values.len() < needed
                                    {
                                        ser.x_values.resize(needed, 0.0);
                                    }
                                    if let Some(slot) = ser.x_values.get_mut(cur_pt_idx) {
                                        *slot = fv;
                                    }
                                }
                            } else if in_val
                                && cur_pt_idx < MAX_CHART_PT_IDX
                                && let Ok(fv) = txt.parse::<f64>()
                            {
                                if let Some(needed) = cur_pt_idx.checked_add(1)
                                    && ser.values.len() < needed
                                {
                                    ser.values.resize(needed, 0.0);
                                }
                                if let Some(slot) = ser.values.get_mut(cur_pt_idx) {
                                    *slot = fv;
                                }
                            } else if in_bubble_size
                                && cur_pt_idx < MAX_CHART_PT_IDX
                                && let Ok(fv) = txt.parse::<f64>()
                            {
                                if let Some(needed) = cur_pt_idx.checked_add(1)
                                    && ser.bubble_sizes.len() < needed
                                {
                                    ser.bubble_sizes.resize(needed, 0.0);
                                }
                                if let Some(slot) = ser.bubble_sizes.get_mut(cur_pt_idx) {
                                    *slot = fv;
                                }
                            }
                        }
                        v_buf.clear();
                    }
                    "ser" => {
                        if let Some(s) = cur_ser.take() {
                            model.series.push(s);
                        }
                    }
                    "valAx" | "catAx" => {
                        if let Some(ax) = cur_axis.take() {
                            model.axes.push(ax);
                        }
                    }
                    "barChart" | "bar3DChart" => {
                        let resolved = match (current_bar_dir.as_str(), current_grouping.as_str()) {
                            ("bar", "percentStacked") => ChartKind::BarPercentStacked,
                            ("bar", "stacked") => ChartKind::BarStacked,
                            ("bar", _) => ChartKind::Bar,
                            (_, "percentStacked") => ChartKind::ColumnPercentStacked,
                            (_, "stacked") => ChartKind::ColumnStacked,
                            _ => ChartKind::Column,
                        };
                        for s in model.series.iter_mut().skip(plot_series_start) {
                            s.plot_kind = Some(resolved);
                        }
                        if model.plot_kinds.is_empty() {
                            model.primary_kind = resolved;
                        }
                        model.plot_kinds.push(resolved);
                        current_plot_kind = None;
                    }
                    "areaChart" | "area3DChart" => {
                        let resolved = match current_grouping.as_str() {
                            "percentStacked" => ChartKind::AreaPercentStacked,
                            "stacked" => ChartKind::AreaStacked,
                            _ => ChartKind::Area,
                        };
                        for s in model.series.iter_mut().skip(plot_series_start) {
                            s.plot_kind = Some(resolved);
                        }
                        if model.plot_kinds.is_empty() {
                            model.primary_kind = resolved;
                        }
                        model.plot_kinds.push(resolved);
                        current_plot_kind = None;
                    }
                    "lineChart" | "line3DChart" => {
                        let resolved = match current_grouping.as_str() {
                            "percentStacked" => ChartKind::LinePercentStacked,
                            "stacked" => ChartKind::LineStacked,
                            _ => ChartKind::Line,
                        };
                        for s in model.series.iter_mut().skip(plot_series_start) {
                            s.plot_kind = Some(resolved);
                        }
                        if model.plot_kinds.is_empty() {
                            model.primary_kind = resolved;
                        }
                        model.plot_kinds.push(resolved);
                        current_plot_kind = None;
                    }
                    "pieChart" | "pie3DChart" | "doughnutChart" | "scatterChart"
                    | "bubbleChart" | "stockChart" | "surfaceChart" | "surface3DChart"
                    | "radarChart" => {
                        if let Some(pk) = current_plot_kind.take() {
                            if model.plot_kinds.is_empty() {
                                model.primary_kind = pk;
                            }
                            model.plot_kinds.push(pk);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ChartError::Xml(e.to_string())),
            _ => {}
        }
        buf.clear();
    }

    Ok(model)
}

// ---------------------------------------------------------------------------
// OOXML Number Formatter (`c:numFmt formatCode="..."`)
// ---------------------------------------------------------------------------

fn format_with_thousands(int_str: &str) -> String {
    let bytes = int_str.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return int_str.to_string();
    }
    let mut out = String::with_capacity(len + len / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn format_general(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v.round())
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Format a numeric chart tick or data label according to an OOXML `c:numFmt formatCode`.
/// Supports percentages (`0%`, `0.0%`), literal quoted suffixes (`0.0"%"`), thousands separators
/// (`#,##0`), fixed decimals (`0.00`), currency symbols (`$#,##0`, `[$¥-804]#,##0`), and
/// multi-section (`pos;neg;zero`).
pub fn format_chart_number(val: f64, format_code: Option<&str>) -> String {
    let Some(raw_code) = format_code.map(str::trim).filter(|s| !s.is_empty()) else {
        return format_general(val);
    };
    if raw_code.eq_ignore_ascii_case("General") {
        return format_general(val);
    }

    // Split into pos;neg;zero sections
    let sections: Vec<&str> = raw_code.split(';').collect();
    let (section, neg_handled_by_section) = if val < -1e-12 && sections.len() >= 2 {
        (sections[1], true)
    } else if val.abs() <= 1e-12 && sections.len() >= 3 {
        (sections[2], false)
    } else {
        (sections[0], false)
    };

    // Strip bracketed directives (extracting currency from `[$¥-804]`), underscores, and quotes.
    // Track whether `%` appeared UNQUOTED (multiply by 100) vs QUOTED `"%"` (literal `%`, no scaling).
    let mut cleaned = String::with_capacity(section.len());
    let mut unquoted_percent = false;
    let chars: Vec<char> = section.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '[' => {
                let start = i + 1;
                while i < chars.len() && chars[i] != ']' {
                    i += 1;
                }
                let inner: String = chars[start..i.min(chars.len())].iter().collect();
                if let Some(rest) = inner.strip_prefix('$') {
                    let sym = rest.split('-').next().unwrap_or("");
                    cleaned.push_str(sym);
                }
            }
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    cleaned.push(chars[i]);
                    i += 1;
                }
            }
            '\\' => {
                if i + 1 < chars.len() {
                    i += 1;
                    cleaned.push(chars[i]);
                }
            }
            '_' | '*' => {
                if i + 1 < chars.len() {
                    i += 1;
                }
            }
            '%' => {
                unquoted_percent = true;
                cleaned.push('%');
            }
            ch => cleaned.push(ch),
        }
        i += 1;
    }

    let work_val = if unquoted_percent { val * 100.0 } else { val };
    let is_neg = work_val < -1e-12;
    let abs_val = work_val.abs();

    let is_num_char = |c: char| matches!(c, '0' | '#' | '?' | ',' | '.');
    let first_num = cleaned.find(is_num_char);
    let last_num = cleaned.rfind(is_num_char);

    let Some((f_idx, l_idx)) = first_num.zip(last_num) else {
        return format_general(val);
    };

    let prefix = &cleaned[..f_idx];
    let num_pat = &cleaned[f_idx..=l_idx];
    let suffix = &cleaned[l_idx + 1..];

    let has_thousands = num_pat.contains(',');
    let (decimals, trim_trailing_zeros) = match num_pat.split_once('.') {
        Some((_, frac)) => {
            let fixed = frac.chars().filter(|&c| c == '0').count();
            let opt = frac.chars().filter(|&c| c == '#' || c == '?').count();
            (fixed + opt, fixed == 0 && opt > 0)
        }
        None => (0, false),
    };

    let formatted = format!("{abs_val:.prec$}", prec = decimals);
    let (int_part, frac_part) = match formatted.split_once('.') {
        Some((ip, fp)) => (ip, Some(fp)),
        None => (formatted.as_str(), None),
    };
    let int_out = if has_thousands {
        format_with_thousands(int_part)
    } else {
        int_part.to_string()
    };

    let mut num_str = int_out;
    if let Some(fp) = frac_part {
        let fp_clean = if trim_trailing_zeros {
            fp.trim_end_matches('0')
        } else {
            fp
        };
        if !fp_clean.is_empty() {
            num_str.push('.');
            num_str.push_str(fp_clean);
        }
    }

    let sign = if is_neg && !neg_handled_by_section {
        "-"
    } else {
        ""
    };
    format!("{sign}{prefix}{num_str}{suffix}")
}

// ---------------------------------------------------------------------------
// Excel / PresentationML Nice Axis Scale Computation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct AxisScale {
    min: f64,
    max: f64,
    step: f64,
    ticks: Vec<f64>,
    reversed: bool,
}

impl AxisScale {
    fn span(&self) -> f64 {
        (self.max - self.min).abs().max(1e-9)
    }

    /// Map a data value to normalized fraction in `[0.0, 1.0]` along the axis.
    fn norm(&self, v: f64) -> f64 {
        let f = ((v - self.min) / self.span()).clamp(0.0, 1.0);
        if self.reversed { 1.0 - f } else { f }
    }
}

/// Step 1 of value-axis auto-scale (`estimateMaxMin`):
/// Computes initial `(est_min, est_max)` with the 1/6 zero-snap rule for same-sign data.
fn estimate_max_min(
    data_min: f64,
    data_max: f64,
    add_headroom: bool,
    tight_min: bool,
) -> (f64, f64) {
    let d = data_max - data_min;
    let p = if add_headroom { 0.05 } else { 0.0 };
    if d.abs() < 1e-12 && data_max.abs() < 1e-12 {
        return (0.0, 1.0);
    }
    if data_max > 0.0 && data_min >= 0.0 {
        let est_max = data_max + d * p;
        let est_min = if d <= 1e-12 || d > data_max / 6.0 {
            0.0
        } else {
            (data_min - d * if tight_min { p } else { 0.5 }).max(0.0)
        };
        (est_min, est_max)
    } else if data_max <= 0.0 && data_min < 0.0 {
        let est_min = data_min - d * p;
        let est_max = if d <= 1e-12 || d > data_min.abs() / 6.0 {
            0.0
        } else {
            (data_max + d * if tight_min { p } else { 0.5 }).min(0.0)
        };
        (est_min, est_max)
    } else {
        (data_min - d * p, data_max + d * p)
    }
}

/// Step 2 of value-axis (`roundMajorUnit`): snap normalized mantissa to `{1, 2, 5, 10} * 10^k`.
fn round_major_unit(raw_step: f64) -> f64 {
    if raw_step <= 0.0 || !raw_step.is_finite() {
        return 1.0;
    }
    let exp = raw_step.log10().floor();
    let mag = 10.0_f64.powf(exp);
    let m = raw_step / mag;
    let nice_m = if m <= 1.0 + 1e-9 {
        1.0
    } else if m <= 2.0 + 1e-9 {
        2.0
    } else if m <= 5.0 + 1e-9 {
        5.0
    } else {
        10.0
    };
    nice_m * mag
}

fn nice_step_for_span(raw_span: f64, max_intervals: usize) -> f64 {
    if raw_span <= 0.0 || !raw_span.is_finite() {
        return 1.0;
    }
    let raw_step = raw_span / (max_intervals.max(1) as f64);
    round_major_unit(raw_step)
}

/// Step 4 of value-axis (`roundToNextScale`): snap `val` up or down to the nearest multiple of
/// `major_unit` relative to `anchor` with epsilon tolerance `1e-7`.
fn round_to_next_scale(val: f64, major_unit: f64, anchor: f64, round_down: bool) -> f64 {
    if !val.is_finite() || !major_unit.is_finite() || major_unit <= 0.0 {
        return val;
    }
    let eps = 1e-7 * major_unit.max(1.0);
    let r = (val - anchor).abs() % major_unit;
    if r <= eps || (major_unit - r) <= eps {
        let steps = ((val - anchor) / major_unit).round();
        let clean = anchor + steps * major_unit;
        return if clean.abs() < 1e-12 { 0.0 } else { clean };
    }
    let res = if round_down {
        if val >= anchor {
            val - r
        } else {
            val + r - major_unit
        }
    } else if val >= anchor {
        val + major_unit - r
    } else {
        val + r
    };
    if res.abs() < 1e-12 { 0.0 } else { res }
}

/// Step 5 of value-axis: axis-length-adaptive anti-clipping headroom ratio
/// (`0.12 * (axisLen_in * 0.01)^0.7`, where `axisLen_in = axis_len_pt / 72.0` inches).
#[inline]
fn axis_headroom_ratio(axis_len_pt: f64) -> f64 {
    let axis_len_in = (axis_len_pt / 72.0).clamp(0.5, 40.0);
    (0.12 * (axis_len_in * 0.01).powf(0.7)).min(0.10)
}

fn build_axis_scale(raw_min: f64, raw_max: f64, ax: Option<&ChartAxis>, is_pct: bool) -> AxisScale {
    build_axis_scale_opts(raw_min, raw_max, ax, is_pct, 8, false, 0.0)
}

fn build_axis_scale_opts(
    raw_min: f64,
    raw_max: f64,
    ax: Option<&ChartAxis>,
    is_pct: bool,
    max_intervals: usize,
    headroom_on_exact_max: bool,
    axis_len_pt: f64,
) -> AxisScale {
    let reversed = ax.is_some_and(|a| a.reversed);
    let expl_minor = ax.and_then(|a| a.minor_unit).filter(|s| *s > 0.0);
    if is_pct {
        let min = ax.and_then(|a| a.min).unwrap_or(0.0);
        let max = ax.and_then(|a| a.max).unwrap_or(1.0);
        let mut step = ax.and_then(|a| a.major_unit).unwrap_or(0.10);
        if let Some(mu) = expl_minor
            && mu > step
        {
            step = mu;
        }
        let ticks = generate_ticks(min, max, step);
        return AxisScale {
            min,
            max,
            step,
            ticks,
            reversed,
        };
    }

    let eff_raw_min = if raw_min.is_finite() { raw_min } else { 0.0 };
    let eff_raw_max = if raw_max.is_finite() && raw_max >= eff_raw_min {
        raw_max
    } else {
        eff_raw_min + 10.0
    };

    let (est_min, est_max) = estimate_max_min(eff_raw_min, eff_raw_max, false, false);
    let expl_min = ax.and_then(|a| a.min);
    let expl_max = ax.and_then(|a| a.max);
    let expl_step = ax.and_then(|a| a.major_unit).filter(|s| *s > 0.0);

    let (min, max, mut step) = match (expl_min, expl_max, expl_step) {
        (Some(mn), Some(mx), Some(st)) => (mn, mx.max(mn + 1e-6), st),
        (Some(mn), Some(mx), None) => {
            let mx2 = mx.max(mn + 1e-6);
            let st = nice_step_for_span(mx2 - mn, max_intervals);
            (mn, mx2, st)
        }
        (mn_opt, mx_opt, Some(st)) => {
            let anchor = mn_opt.unwrap_or(0.0);
            let mn = mn_opt.unwrap_or_else(|| round_to_next_scale(est_min, st, 0.0, true));
            let mx = mx_opt.unwrap_or_else(|| {
                let m = round_to_next_scale(est_max, st, anchor, false);
                if m <= mn { mn + st * 5.0 } else { m }
            });
            (mn, mx, st)
        }
        (mn_opt, mx_opt, None) => {
            let span = (est_max - est_min).max(1e-6);
            let mut st = nice_step_for_span(span, max_intervals);
            if let Some(mu) = expl_minor
                && mu > st
            {
                st = mu;
            }
            let mut mn = mn_opt.unwrap_or_else(|| round_to_next_scale(est_min, st, 0.0, true));
            let mut mx = mx_opt.unwrap_or_else(|| round_to_next_scale(est_max, st, mn, false));
            if mx <= mn {
                mx = mn + st * 5.0;
            }
            let max_allowed = (max_intervals + 2) as f64;
            if mx_opt.is_none() && eff_raw_max > 0.0 {
                let need_exact = headroom_on_exact_max && (mx - eff_raw_max) <= st * 1e-4;
                let need_adaptive = axis_len_pt > 0.0
                    && ((mx - eff_raw_max) / (mx - mn).max(1e-6))
                        <= axis_headroom_ratio(axis_len_pt)
                    && (((mx + st) - mn) / st).round() <= max_allowed;
                if need_exact || need_adaptive {
                    mx += st;
                }
            }
            if mn_opt.is_none() && eff_raw_min < 0.0 && axis_len_pt > 0.0 {
                let need_adaptive = ((eff_raw_min - mn) / (mx - mn).max(1e-6))
                    <= axis_headroom_ratio(axis_len_pt)
                    && ((mx - (mn - st)) / st).round() <= max_allowed;
                if need_adaptive {
                    mn -= st;
                }
            }
            if ((mx - mn) / st).round() > max_allowed {
                st = nice_step_for_span(mx - mn, max_intervals.saturating_sub(1).max(4));
                if let Some(mu) = expl_minor
                    && mu > st
                {
                    st = mu;
                }
                if mn_opt.is_none() {
                    mn = round_to_next_scale(est_min, st, 0.0, true);
                }
                if mx_opt.is_none() {
                    mx = round_to_next_scale(est_max, st, mn, false);
                }
            }
            (mn, mx, st)
        }
    };

    // Step 3 constraint: explicit minorUnit > majorUnit promotes majorUnit.
    if let Some(mu) = expl_minor
        && mu > step
    {
        step = mu;
    }

    let ticks = generate_ticks(min, max, step);
    AxisScale {
        min,
        max,
        step,
        ticks,
        reversed,
    }
}

fn generate_ticks(min: f64, max: f64, step: f64) -> Vec<f64> {
    if !step.is_finite() || step <= 0.0 || max <= min {
        return vec![min, max];
    }
    let count = (((max - min) / step).round() as usize).clamp(1, 24);
    let mut ticks = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let v = min + (i as f64) * step;
        if v <= max + step * 1e-4 {
            // Avoid -0.0
            let clean = if v.abs() < 1e-12 { 0.0 } else { v };
            ticks.push(clean);
        }
    }
    if ticks.is_empty() {
        ticks.push(min);
        ticks.push(max);
    }
    ticks
}

// ---------------------------------------------------------------------------
// Greedy Bounding-Box Data Label Collision Avoidance
// ---------------------------------------------------------------------------

struct LabelPlacer {
    placed: Vec<[f64; 4]>,
    bounds: [f64; 4], // [min_x, min_y, max_x, max_y]
}

impl LabelPlacer {
    fn new(bx: f64, by: f64, bw: f64, bh: f64) -> Self {
        Self {
            placed: Vec::new(),
            bounds: [bx + 2.0, by + 2.0, bx + bw - 2.0, by + bh - 2.0],
        }
    }

    fn collides(&self, cand: [f64; 4]) -> bool {
        const PAD: f64 = 1.5;
        for p in &self.placed {
            if cand[0] < p[2] + PAD
                && cand[2] + PAD > p[0]
                && cand[1] < p[3] + PAD
                && cand[3] + PAD > p[1]
            {
                return true;
            }
        }
        false
    }

    fn try_place(&mut self, pref_x: f64, pref_y_base: f64, w: f64, h: f64) -> Option<(f64, f64)> {
        let shifts = [
            (0.0, 0.0),
            (0.0, -(h + 2.5)),
            (0.0, h + 2.5),
            (w * 0.6 + 3.0, 0.0),
            (-(w * 0.6 + 3.0), 0.0),
            (0.0, -(h * 2.0 + 5.0)),
            (0.0, h * 2.0 + 5.0),
        ];

        for (dx, dy) in shifts {
            let x = (pref_x + dx).clamp(self.bounds[0], (self.bounds[2] - w).max(self.bounds[0]));
            let y_lo = (self.bounds[1] + h).min(self.bounds[3]);
            let y_base = (pref_y_base + dy).clamp(y_lo, self.bounds[3]);
            let box_rect = [x, y_base - h, x + w, y_base];
            if !self.collides(box_rect) {
                self.placed.push(box_rect);
                return Some((x, y_base));
            }
        }
        None
    }
}

fn clamp_finite(val: f64, lo: f64, hi: f64) -> f64 {
    if !val.is_finite() {
        return lo.min(hi).max(0.0);
    }
    if hi <= lo {
        hi.max(0.0)
    } else {
        val.clamp(lo, hi)
    }
}

fn palette_color(idx: usize, theme_accents: Option<&[Rgba; 6]>) -> Rgba {
    if let Some(acc) = theme_accents
        && idx < 6
    {
        return acc[idx];
    }
    DEFAULT_CHART_PALETTE[idx % DEFAULT_CHART_PALETTE.len()]
}

fn series_color(ser: &ChartSeries, idx: usize, theme_accents: Option<&[Rgba; 6]>) -> Rgba {
    ser.color
        .unwrap_or_else(|| palette_color(idx, theme_accents))
}

fn lighten_rgba(c: Rgba, amount: f32) -> Rgba {
    let a = amount.clamp(0.0, 1.0);
    let mix = |v: u8| -> u8 {
        (f32::from(v) + (255.0 - f32::from(v)) * a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Rgba::new(mix(c.r), mix(c.g), mix(c.b), c.a)
}

/// Office Chart Style 17..24 / 117..124 vertical gradient fill color pair: boosts saturation
/// and luminance to match PresentationML's built-in gradient accent shader.
fn style18_gradient_colors(c: Rgba) -> (Rgba, Rgba) {
    let r = f64::from(c.r) / 255.0;
    let g = f64::from(c.g) / 255.0;
    let b = f64::from(c.b) / 255.0;
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let l = (max_c + min_c) * 0.5;
    let d = max_c - min_c;
    let (h, s) = if d < 1e-6 {
        (0.0, 0.0)
    } else {
        let s = if l > 0.5 {
            d / (2.0 - max_c - min_c)
        } else {
            d / (max_c + min_c)
        };
        let mut h = if (max_c - r).abs() < 1e-6 {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if (max_c - g).abs() < 1e-6 {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h /= 6.0;
        (h, s)
    };
    let hsl_to_rgba = |hue: f64, sat: f64, lig: f64| -> Rgba {
        let hue2rgb = |p: f64, q: f64, mut t: f64| -> f64 {
            if t < 0.0 {
                t += 1.0;
            }
            if t > 1.0 {
                t -= 1.0;
            }
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        let (rr, gg, bb) = if sat < 1e-6 {
            (lig, lig, lig)
        } else {
            let q = if lig < 0.5 {
                lig * (1.0 + sat)
            } else {
                lig + sat - lig * sat
            };
            let p = 2.0 * lig - q;
            (
                hue2rgb(p, q, hue + 1.0 / 3.0),
                hue2rgb(p, q, hue),
                hue2rgb(p, q, hue - 1.0 / 3.0),
            )
        };
        Rgba::new(
            (rr * 255.0).round().clamp(0.0, 255.0) as u8,
            (gg * 255.0).round().clamp(0.0, 255.0) as u8,
            (bb * 255.0).round().clamp(0.0, 255.0) as u8,
            c.a,
        )
    };
    let top = hsl_to_rgba(h, (s * 2.0).clamp(0.0, 1.0), 0.79);
    let bot = hsl_to_rgba(h, (s * 1.35).clamp(0.0, 1.0), (l + 0.04).clamp(0.0, 0.85));
    (top, bot)
}

fn push_rect_fill(
    cmds: &mut Vec<SceneCmd>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    color: Rgba,
    tag: Option<&str>,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let ops = rect_path_ops(x, y, w, h);
    let bbox_pt = [x, y, x + w, y + h];
    cmds.push(SceneCmd::FillPath {
        ops,
        fill: FillStyle::Solid(color),
        bbox_pt,
        tag: tag.map(String::from),
    });
}

fn push_diamond_fill(
    cmds: &mut Vec<SceneCmd>,
    cx: f64,
    cy: f64,
    r: f64,
    color: Rgba,
    tag: Option<&str>,
) {
    let ops = vec![
        PathOp::MoveTo(cx, cy - r),
        PathOp::LineTo(cx + r, cy),
        PathOp::LineTo(cx, cy + r),
        PathOp::LineTo(cx - r, cy),
        PathOp::Close,
    ];
    let bbox_pt = [cx - r, cy - r, cx + r, cy + r];
    cmds.push(SceneCmd::FillPath {
        ops,
        fill: FillStyle::Solid(color),
        bbox_pt,
        tag: tag.map(String::from),
    });
}

fn snap_axis_pt(v: f64, width_pt: f64) -> f64 {
    let px_w = (width_pt * 4.0 / 3.0).round() as i32;
    if px_w <= 0 {
        return v;
    }
    if px_w % 2 == 0 {
        (v * 4.0 / 3.0).round() * 0.75
    } else {
        ((v * 4.0 / 3.0 - 0.5).round() + 0.5) * 0.75
    }
}

fn push_line(
    cmds: &mut Vec<SceneCmd>,
    mut x0: f64,
    mut y0: f64,
    mut x1: f64,
    mut y1: f64,
    color: Rgba,
    width_pt: f64,
) {
    // Pixel-snap long horizontal/vertical axis & grid lines (matching PresentationML/GDI+ 96-DPI snapping),
    // leaving short tick marks untouched.
    if (y0 - y1).abs() < 1e-4 && (x1 - x0).abs() > 20.0 {
        let sy = snap_axis_pt(y0, width_pt);
        y0 = sy;
        y1 = sy;
    } else if (x0 - x1).abs() < 1e-4 && (y1 - y0).abs() > 20.0 {
        let sx = snap_axis_pt(x0, width_pt);
        x0 = sx;
        x1 = sx;
    }
    cmds.push(SceneCmd::StrokePath {
        ops: vec![PathOp::MoveTo(x0, y0), PathOp::LineTo(x1, y1)],
        stroke: StrokeStyle {
            color,
            width_pt,
            dash: Vec::new(),
            round_cap: false,
        },
        tag: Some("chart_line".to_string()),
    });
}

/// Build either straight polyline or Catmull-Rom smooth cubic Bezier path ops.
fn build_curve_ops(pts: &[(f64, f64)], smooth: bool) -> Vec<PathOp> {
    if pts.is_empty() {
        return Vec::new();
    }
    let mut ops = Vec::with_capacity(pts.len() + 1);
    ops.push(PathOp::MoveTo(pts[0].0, pts[0].1));
    if !smooth || pts.len() < 3 {
        for &(x, y) in pts.iter().skip(1) {
            ops.push(PathOp::LineTo(x, y));
        }
        return ops;
    }
    for i in 0..pts.len() - 1 {
        let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 < pts.len() {
            pts[i + 2]
        } else {
            pts[pts.len() - 1]
        };
        let cp1x = p1.0 + (p2.0 - p0.0) / 6.0;
        let cp1y = p1.1 + (p2.1 - p0.1) / 6.0;
        let cp2x = p2.0 - (p3.0 - p1.0) / 6.0;
        let cp2y = p2.1 - (p3.1 - p1.1) / 6.0;
        ops.push(PathOp::CubicTo(cp1x, cp1y, cp2x, cp2y, p2.0, p2.1));
    }
    ops
}

fn split_cjk_latin_runs(text: &str) -> Vec<(String, bool)> {
    let mut runs: Vec<(String, bool)> = Vec::new();
    for ch in text.chars() {
        let is_cjk = oxpage_font::is_cjk_char(ch);
        if let Some((last_s, last_cjk)) = runs.last_mut()
            && *last_cjk == is_cjk
        {
            last_s.push(ch);
        } else {
            runs.push((ch.to_string(), is_cjk));
        }
    }
    runs
}

fn measure_label(text: &str, size_pt: f64, bold: bool, fonts: &mut FontManager) -> f64 {
    let mut total = 0.0;
    for (seg, is_cjk) in split_cjk_latin_runs(text) {
        let fam = if is_cjk { "SimSun" } else { "Calibri" };
        let loaded = fonts.resolve(fam, bold, false, is_cjk);
        total += loaded.measure_text_pt(&seg, size_pt);
    }
    total
}

#[allow(clippy::too_many_arguments)]
fn push_label(
    cmds: &mut Vec<SceneCmd>,
    text: String,
    x_pt: f64,
    y_baseline_pt: f64,
    size_pt: f64,
    color: Rgba,
    bold: bool,
    fonts: &mut FontManager,
) {
    let mut cur_x = x_pt;
    for (seg, is_cjk) in split_cjk_latin_runs(&text) {
        let font = if is_cjk { "SimSun" } else { "Calibri" };
        let loaded = fonts.resolve(font, bold, false, is_cjk);
        let width_pt = loaded.measure_text_pt(&seg, size_pt);
        cmds.push(SceneCmd::DrawText(SceneText {
            text: seg,
            font: font.to_string(),
            size_pt,
            color,
            bold,
            italic: false,
            x_pt: cur_x,
            y_baseline_pt,
            width_pt,
            transform: Affine2D::identity(),
        }));
        cur_x += width_pt;
    }
}

#[allow(clippy::too_many_arguments)]
fn push_rotated_label(
    cmds: &mut Vec<SceneCmd>,
    text: String,
    cx_pt: f64,
    cy_pt: f64,
    rot_deg: f64,
    size_pt: f64,
    color: Rgba,
    bold: bool,
    fonts: &mut FontManager,
) {
    let total_w = measure_label(&text, size_pt, bold, fonts);
    let base_tf = Affine2D::translate(cx_pt, cy_pt)
        .multiply(Affine2D::rotate_deg(rot_deg))
        .multiply(Affine2D::translate(-total_w * 0.5, size_pt * 0.35));
    let mut cur_x = 0.0;
    for (seg, is_cjk) in split_cjk_latin_runs(&text) {
        let font = if is_cjk { "SimSun" } else { "Calibri" };
        let loaded = fonts.resolve(font, bold, false, is_cjk);
        let width_pt = loaded.measure_text_pt(&seg, size_pt);
        cmds.push(SceneCmd::DrawText(SceneText {
            text: seg,
            font: font.to_string(),
            size_pt,
            color,
            bold,
            italic: false,
            x_pt: cur_x,
            y_baseline_pt: 0.0,
            width_pt,
            transform: base_tf,
        }));
        cur_x += width_pt;
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_data_label(
    cmds: &mut Vec<SceneCmd>,
    placer: &mut LabelPlacer,
    text: String,
    pref_x: f64,
    pref_y_base: f64,
    size_pt: f64,
    color: Rgba,
    fonts: &mut FontManager,
) {
    let w = measure_label(&text, size_pt, false, fonts);
    if let Some((fx, fy)) = placer.try_place(pref_x, pref_y_base, w, size_pt) {
        push_label(cmds, text, fx, fy, size_pt, color, false, fonts);
    }
}

fn is_percent_stacked(kind: ChartKind) -> bool {
    matches!(
        kind,
        ChartKind::ColumnPercentStacked
            | ChartKind::BarPercentStacked
            | ChartKind::LinePercentStacked
            | ChartKind::AreaPercentStacked
    )
}

fn is_stacked(kind: ChartKind) -> bool {
    matches!(
        kind,
        ChartKind::ColumnStacked
            | ChartKind::ColumnPercentStacked
            | ChartKind::BarStacked
            | ChartKind::BarPercentStacked
            | ChartKind::LineStacked
            | ChartKind::LinePercentStacked
            | ChartKind::AreaStacked
            | ChartKind::AreaPercentStacked
    )
}

fn shade_rgba(col: Rgba, factor: f64) -> Rgba {
    let adjust = |c: u8| -> u8 {
        if factor >= 1.0 {
            let t = (factor - 1.0).clamp(0.0, 1.0);
            ((c as f64) + (255.0 - c as f64) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        } else {
            ((c as f64) * factor.clamp(0.0, 1.0))
                .round()
                .clamp(0.0, 255.0) as u8
        }
    };
    Rgba {
        r: adjust(col.r),
        g: adjust(col.g),
        b: adjust(col.b),
        a: col.a,
    }
}

fn push_circle_fill_stroke(
    cmds: &mut Vec<SceneCmd>,
    center: (f64, f64),
    r: f64,
    fill_col: Rgba,
    stroke_col: Rgba,
    stroke_w: f64,
    tag: Option<&str>,
) {
    let (cx, cy) = center;
    if r <= 0.05 {
        return;
    }
    const KAPPA: f64 = 0.552_284_749_830_793_6;
    let k = r * KAPPA;
    let ops = vec![
        PathOp::MoveTo(cx + r, cy),
        PathOp::CubicTo(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        PathOp::CubicTo(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        PathOp::CubicTo(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        PathOp::CubicTo(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        PathOp::Close,
    ];
    let bb = [cx - r, cy - r, cx + r, cy + r];
    cmds.push(SceneCmd::FillPath {
        ops: ops.clone(),
        fill: FillStyle::Solid(fill_col),
        bbox_pt: bb,
        tag: tag.map(str::to_string),
    });
    if stroke_w > 0.0 {
        cmds.push(SceneCmd::StrokePath {
            ops,
            stroke: StrokeStyle {
                color: stroke_col,
                width_pt: stroke_w,
                dash: Vec::new(),
                round_cap: true,
            },
            tag: tag.map(str::to_string),
        });
    }
}

fn push_polygon_fill(cmds: &mut Vec<SceneCmd>, pts: &[(f64, f64)], col: Rgba, tag: Option<&str>) {
    if pts.len() < 3 {
        return;
    }
    let mut ops = Vec::with_capacity(pts.len() + 1);
    ops.push(PathOp::MoveTo(pts[0].0, pts[0].1));
    for &(x, y) in &pts[1..] {
        ops.push(PathOp::LineTo(x, y));
    }
    ops.push(PathOp::Close);
    let bb = compute_path_bbox(&ops);
    cmds.push(SceneCmd::FillPath {
        ops,
        fill: FillStyle::Solid(col),
        bbox_pt: bb,
        tag: tag.map(str::to_string),
    });
}

/// Computes oblique 3D extrusion `(dx, dy)` in points (`dx > 0` right, `dy > 0` upward).
fn compute_3d_extrusion(model: &ChartModel, ref_dim: f64) -> (f64, f64) {
    let depth_scale = (model.depth_pct.unwrap_or(100) as f64 / 100.0).clamp(0.35, 2.2);
    let base = (ref_dim * 0.34 * depth_scale).clamp(4.0, 14.0);
    let rot_y_rad = (model.rot_y.unwrap_or(20) as f64)
        .abs()
        .clamp(8.0, 60.0)
        .to_radians();
    let rot_x_rad = (model.rot_x.unwrap_or(15) as f64)
        .abs()
        .clamp(8.0, 60.0)
        .to_radians();
    let dx = (base * (0.65 + 0.55 * rot_y_rad.sin())).clamp(3.5, 16.0);
    let dy = (base * (0.45 + 0.55 * rot_x_rad.sin())).clamp(2.5, 12.0);
    (dx, dy)
}

/// Draws a subtle 3D back-wall, left side-wall, and floor stage behind 3D plot geometry.
fn push_3d_stage(cmds: &mut Vec<SceneCmd>, px: f64, py: f64, pw: f64, ph: f64, dx: f64, dy: f64) {
    let wall_col = Rgba::rgb(0xF8, 0xFA, 0xFC);
    let side_wall_col = Rgba::rgb(0xF1, 0xF5, 0xF9);
    let floor_col = Rgba::rgb(0xE2, 0xE8, 0xF0);
    let edge_col = Rgba::rgb(0xCB, 0xD5, 0xE1);

    // Back wall shifted by (+dx, -dy)
    push_polygon_fill(
        cmds,
        &[
            (px + dx, py - dy),
            (px + pw + dx, py - dy),
            (px + pw + dx, py + ph - dy),
            (px + dx, py + ph - dy),
        ],
        wall_col,
        Some("chart_3d_wall"),
    );
    // Left wall connecting front spine to back wall
    push_polygon_fill(
        cmds,
        &[
            (px, py),
            (px + dx, py - dy),
            (px + dx, py + ph - dy),
            (px, py + ph),
        ],
        side_wall_col,
        Some("chart_3d_wall"),
    );
    // Bottom floor parallelogram
    push_polygon_fill(
        cmds,
        &[
            (px, py + ph),
            (px + dx, py + ph - dy),
            (px + pw + dx, py + ph - dy),
            (px + pw, py + ph),
        ],
        floor_col,
        Some("chart_3d_floor"),
    );
    push_line(
        cmds,
        px + dx,
        py - dy,
        px + dx,
        py + ph - dy,
        edge_col,
        0.75,
    );
    push_line(
        cmds,
        px + dx,
        py + ph - dy,
        px + pw + dx,
        py + ph - dy,
        edge_col,
        0.75,
    );
}

/// Emits top & right extruded 3D faces for a rectangular bar or column `[rx, ry, w, h]`.
#[allow(clippy::too_many_arguments)]
fn push_3d_box_extrusion(
    cmds: &mut Vec<SceneCmd>,
    rx: f64,
    ry: f64,
    w: f64,
    h: f64,
    dx: f64,
    dy: f64,
    col: Rgba,
) {
    if w <= 0.1 || h <= 0.1 {
        return;
    }
    // Lightened top parallelogram
    push_polygon_fill(
        cmds,
        &[
            (rx, ry),
            (rx + dx, ry - dy),
            (rx + w + dx, ry - dy),
            (rx + w, ry),
        ],
        shade_rgba(col, 1.22),
        Some("chart_3d_top"),
    );
    // Darkened right side parallelogram
    push_polygon_fill(
        cmds,
        &[
            (rx + w, ry),
            (rx + w + dx, ry - dy),
            (rx + w + dx, ry + h - dy),
            (rx + w, ry + h),
        ],
        shade_rgba(col, 0.72),
        Some("chart_3d_side"),
    );
}

/// Emits seamless cylindrical 3D side-skirt polygons for front-facing (`sin(a) > 0`) pie slice arcs.
#[allow(clippy::too_many_arguments)]
fn push_3d_pie_skirt(
    cmds: &mut Vec<SceneCmd>,
    scx: f64,
    scy: f64,
    rx: f64,
    ry: f64,
    extrude_h: f64,
    start_ang: f64,
    sweep: f64,
    col: Rgba,
) {
    let end_ang = start_ang + sweep;
    // Collect split points at multiples of PI inside (start_ang, end_ang)
    let mut splits = Vec::with_capacity(6);
    splits.push(start_ang);
    let k_start = (start_ang / std::f64::consts::PI).floor() as i64 + 1;
    let k_end = (end_ang / std::f64::consts::PI).ceil() as i64 - 1;
    for k in k_start..=k_end {
        let a = (k as f64) * std::f64::consts::PI;
        if a > start_ang + 1e-6 && a < end_ang - 1e-6 {
            splits.push(a);
        }
    }
    splits.push(end_ang);

    let skirt_col = shade_rgba(col, 0.68);
    for pair in splits.windows(2) {
        let a0 = pair[0];
        let a1 = pair[1];
        if a1 - a0 < 1e-4 {
            continue;
        }
        let mid = 0.5 * (a0 + a1);
        if mid.sin() <= 0.0 {
            continue;
        }
        let steps = (((a1 - a0) / 0.08).ceil() as usize).max(6);
        let mut ops = Vec::with_capacity(steps * 2 + 4);
        ops.push(PathOp::MoveTo(scx + rx * a0.cos(), scy + ry * a0.sin()));
        for s in 1..=steps {
            let a = a0 + (a1 - a0) * (s as f64 / steps as f64);
            ops.push(PathOp::LineTo(scx + rx * a.cos(), scy + ry * a.sin()));
        }
        for s in (0..=steps).rev() {
            let a = a0 + (a1 - a0) * (s as f64 / steps as f64);
            ops.push(PathOp::LineTo(
                scx + rx * a.cos(),
                scy + ry * a.sin() + extrude_h,
            ));
        }
        ops.push(PathOp::Close);
        let bb = compute_path_bbox(&ops);
        cmds.push(SceneCmd::FillPath {
            ops,
            fill: FillStyle::Solid(skirt_col),
            bbox_pt: bb,
            tag: Some("chart_3d_skirt".to_string()),
        });
    }
}

/// Compile a `ChartModel` inside `[x, y, width, height]` (in points) using default options.
pub fn render_chart_to_scene(
    model: &ChartModel,
    bounds: [f64; 4],
    fonts: &mut FontManager,
) -> Vec<SceneCmd> {
    render_chart_to_scene_with_options(model, bounds, &ChartRenderOptions::default(), fonts)
}

/// Compile a `ChartModel` inside `[x, y, width, height]` (in points) with theme accents and typography options.
pub fn render_chart_to_scene_with_options(
    model: &ChartModel,
    bounds: [f64; 4],
    opts: &ChartRenderOptions,
    fonts: &mut FontManager,
) -> Vec<SceneCmd> {
    let [bx, by, bw, bh] = bounds;
    let mut cmds = Vec::new();
    if bw <= 4.0 || bh <= 4.0 {
        return cmds;
    }

    let theme_acc = opts.theme_accents.as_ref();

    // Resolve chart typography (honoring `<c:chartSpace><c:txPr><a:defRPr sz="..."/>` when present)
    let scale_guard = (bh / 300.0).clamp(0.55, 1.0);
    let base_fs = model
        .default_font_size_pt
        .map(|sz| (sz * scale_guard).max(7.5))
        .unwrap_or(opts.base_font_pt);
    let title_fs = model
        .default_font_size_pt
        .map(|sz| (sz * 1.2 * scale_guard).max(9.0))
        .unwrap_or(opts.title_font_pt);
    let dlbl_fs = if model.default_font_size_pt.is_some() {
        base_fs
    } else {
        (base_fs * 0.75).max(7.5)
    };

    // Only draw outer chart border when explicitly requested by XML or host options
    if model.has_chart_border || opts.draw_outer_border {
        if !opts.transparent_bg {
            push_rect_fill(&mut cmds, bx, by, bw, bh, Rgba::WHITE, Some("chart_bg"));
        }
        cmds.push(SceneCmd::StrokePath {
            ops: rect_path_ops(bx, by, bw, bh),
            stroke: StrokeStyle {
                color: model
                    .chart_border_color
                    .unwrap_or_else(|| Rgba::rgb(0xD9, 0xD9, 0xD9)),
                width_pt: model.chart_border_width_pt.unwrap_or(0.75),
                dash: Vec::new(),
                round_cap: false,
            },
            tag: Some("chart_border".to_string()),
        });
    }

    let text_black = Rgba::BLACK;
    let grid_gray = Rgba::rgb(0x86, 0x86, 0x86);
    let minor_grid_gray = Rgba::rgb(0xB7, 0xB7, 0xB7);
    let grid_w = (base_fs / 12.0).clamp(0.75, 1.5);

    // Chart Title
    let mut top_pad = 14.0;
    if let Some(ref title) = model.title {
        let tw = measure_label(title, title_fs, true, fonts);
        push_label(
            &mut cmds,
            title.clone(),
            bx + (bw - tw).max(8.0) * 0.5,
            by + title_fs * 1.29,
            title_fs,
            text_black,
            true,
            fonts,
        );
        top_pad = match model.primary_kind {
            ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercentStacked => {
                (title_fs * 2.20).max(32.0)
            }
            ChartKind::Pie | ChartKind::Doughnut => (title_fs * 2.15).max(30.0),
            _ => (title_fs * 2.42).max(34.0),
        };
    }

    // Identify visible axes
    let val_axes: Vec<&ChartAxis> = model
        .axes
        .iter()
        .filter(|a| a.is_value && !a.deleted)
        .collect();
    let cat_axes: Vec<&ChartAxis> = model
        .axes
        .iter()
        .filter(|a| !a.is_value && !a.deleted)
        .collect();
    let prim_ax = val_axes.first().copied();
    let sec_ax = val_axes.get(1).copied();
    let cat_ax = cat_axes.first().copied();

    let has_sec = model.series.iter().any(|s| s.secondary_axis)
        && matches!(
            model.primary_kind,
            ChartKind::Column
                | ChartKind::ColumnStacked
                | ChartKind::ColumnPercentStacked
                | ChartKind::Line
                | ChartKind::LineStacked
                | ChartKind::LinePercentStacked
                | ChartKind::Area
                | ChartKind::AreaStacked
                | ChartKind::AreaPercentStacked
        );

    let prim_is_pct = is_percent_stacked(model.primary_kind);
    let prim_fmt = prim_ax
        .and_then(|a| a.num_fmt.as_deref())
        .or(if prim_is_pct { Some("0%") } else { None });
    let sec_fmt = sec_ax.and_then(|a| a.num_fmt.as_deref());

    let n_cats = model
        .series
        .iter()
        .map(|s| s.values.len().max(s.categories.len()))
        .max()
        .unwrap_or(1)
        .max(1);

    // Compute exact primary & secondary AxisScale
    let (prim_raw_min, prim_raw_max) = if prim_is_pct {
        (0.0, 1.0)
    } else if is_stacked(model.primary_kind) {
        let mut mx = 0.0_f64;
        let mut mn = 0.0_f64;
        for c in 0..n_cats {
            let pos_sum: f64 = model
                .series
                .iter()
                .filter(|s| !s.secondary_axis)
                .filter_map(|s| s.values.get(c).copied())
                .filter(|v| *v > 0.0)
                .sum();
            let neg_sum: f64 = model
                .series
                .iter()
                .filter(|s| !s.secondary_axis)
                .filter_map(|s| s.values.get(c).copied())
                .filter(|v| *v < 0.0)
                .sum();
            mx = mx.max(pos_sum);
            mn = mn.min(neg_sum);
        }
        (mn, mx)
    } else {
        let mut mx = f64::NEG_INFINITY;
        let mut mn = f64::INFINITY;
        for s in model.series.iter().filter(|s| !s.secondary_axis) {
            for &v in &s.values {
                if v.is_finite() {
                    mx = mx.max(v);
                    mn = mn.min(v);
                }
            }
        }
        if !mn.is_finite() || !mx.is_finite() {
            (0.0, 0.0)
        } else {
            (mn, mx)
        }
    };
    let prim_max_intervals = if model.primary_kind == ChartKind::Radar {
        5
    } else {
        8
    };
    let prim_axis_len = if model.primary_kind == ChartKind::Radar {
        0.0
    } else if matches!(
        model.primary_kind,
        ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercentStacked
    ) {
        bw
    } else {
        bh
    };
    let prim_scale = build_axis_scale_opts(
        prim_raw_min,
        prim_raw_max,
        prim_ax,
        prim_is_pct,
        prim_max_intervals,
        false,
        prim_axis_len,
    );

    let sec_scale = if has_sec {
        let mut mx = f64::NEG_INFINITY;
        let mut mn = f64::INFINITY;
        for s in model.series.iter().filter(|s| s.secondary_axis) {
            for &v in &s.values {
                if v.is_finite() {
                    mx = mx.max(v);
                    mn = mn.min(v);
                }
            }
        }
        if !mn.is_finite() || !mx.is_finite() {
            build_axis_scale(0.0, 0.0, sec_ax, false)
        } else {
            build_axis_scale_opts(mn, mx, sec_ax, false, 8, false, bh)
        }
    } else {
        prim_scale.clone()
    };

    // Scatter / Bubble X-axis scale (Office adds one major-unit headroom when auto-max lands exactly on a tick)
    let scatter_x_scale = if matches!(model.primary_kind, ChartKind::Scatter | ChartKind::Bubble) {
        let mut mx = f64::NEG_INFINITY;
        let mut mn = f64::INFINITY;
        for s in &model.series {
            for &v in &s.x_values {
                if v.is_finite() {
                    mx = mx.max(v);
                    mn = mn.min(v);
                }
            }
        }
        let (x_mn, x_mx) = if !mn.is_finite() || !mx.is_finite() {
            (0.0, 0.0)
        } else {
            (mn, mx)
        };
        let x_ax = model.axes.iter().find(|a| a.pos == "b" && !a.deleted);
        build_axis_scale_opts(x_mn, x_mx, x_ax, false, 8, true, bw)
    } else {
        prim_scale.clone()
    };

    // Axis title space
    let x_ax_title = match model.primary_kind {
        ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercentStacked => {
            prim_ax.and_then(|a| a.title.as_deref())
        }
        _ => cat_ax.and_then(|a| a.title.as_deref()),
    };
    let y_ax_title = match model.primary_kind {
        ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercentStacked => {
            cat_ax.and_then(|a| a.title.as_deref())
        }
        _ => prim_ax.and_then(|a| a.title.as_deref()),
    };

    // Legend items: (label, color, is_line, has_marker, marker_idx)
    let has_legend = model.legend_pos != LegendPos::None && !model.series.is_empty();
    let mut legend_items: Vec<(String, Rgba, bool, bool, usize)> = if has_legend {
        if let Some(cx_items) = chartex::build_chartex_legend_items(model, theme_acc) {
            cx_items
        } else if matches!(model.primary_kind, ChartKind::Pie | ChartKind::Doughnut) {
            model
                .series
                .first()
                .map(|s| {
                    s.categories
                        .iter()
                        .enumerate()
                        .map(|(i, c)| {
                            let col = s
                                .point_colors
                                .get(&i)
                                .copied()
                                .unwrap_or_else(|| palette_color(i, theme_acc));
                            (c.clone(), col, false, false, i)
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            model
                .series
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let name = if s.name.is_empty() {
                        format!("Series {}", i + 1)
                    } else {
                        s.name.clone()
                    };
                    let sk = s.plot_kind.unwrap_or(model.primary_kind);
                    let is_line = if s.no_line {
                        false
                    } else {
                        matches!(
                            sk,
                            ChartKind::Line
                                | ChartKind::LineStacked
                                | ChartKind::LinePercentStacked
                        ) || (sk == ChartKind::Scatter && model.scatter_lines)
                            || (sk == ChartKind::Radar && !model.radar_filled)
                    };
                    let has_marker = if matches!(
                        sk,
                        ChartKind::Line | ChartKind::LineStacked | ChartKind::LinePercentStacked
                    ) {
                        s.show_markers.unwrap_or(model.line_markers_default)
                    } else if sk == ChartKind::Scatter {
                        s.show_markers.unwrap_or(model.scatter_markers)
                    } else if sk == ChartKind::Radar && !model.radar_filled {
                        s.show_markers.unwrap_or(model.radar_markers)
                    } else {
                        false
                    };
                    let col = if sk == ChartKind::Radar
                        && model.radar_filled
                        && s.color.is_none()
                        && matches!(model.chart_style, Some(17..=24 | 117..=124))
                    {
                        lighten_rgba(series_color(s, i, theme_acc), 0.25)
                    } else {
                        series_color(s, i, theme_acc)
                    };
                    (name, col, is_line, has_marker, i)
                })
                .collect()
        }
    } else {
        Vec::new()
    };
    // Match PresentationML clustered horizontal bar and stacked area legend order (reversed series order)
    if matches!(
        model.primary_kind,
        ChartKind::Bar | ChartKind::AreaStacked | ChartKind::AreaPercentStacked
    ) && legend_items.len() > 1
    {
        legend_items.reverse();
    }

    let swatch_w = if legend_items.iter().any(|it| it.2) {
        (base_fs * 1.15).max(14.0)
    } else {
        (base_fs * 0.55).max(8.0)
    };

    let side_legend_w = if has_legend
        && matches!(
            model.legend_pos,
            LegendPos::Left | LegendPos::Right | LegendPos::TopRight
        ) {
        let max_lw = legend_items
            .iter()
            .map(|(lbl, _, _, _, _)| measure_label(lbl, base_fs, false, fonts) + swatch_w + 14.0)
            .fold(54.0_f64, f64::max);
        clamp_finite(max_lw, 58.0, bw * 0.30)
    } else {
        0.0
    };

    // Dynamic plot area padding calibrated to PresentationML geometry
    let mut bottom_pad = match model.primary_kind {
        ChartKind::Pie
        | ChartKind::Doughnut
        | ChartKind::Funnel
        | ChartKind::Treemap
        | ChartKind::Sunburst => 12.0,
        ChartKind::Radar => {
            if has_legend && model.legend_pos == LegendPos::Bottom {
                (base_fs * 1.1).max(12.0)
            } else {
                (base_fs * 1.6).max(20.0)
            }
        }
        _ => (base_fs * 2.4).max(26.0),
    };
    if x_ax_title.is_some() {
        bottom_pad += base_fs * 1.7;
    }

    let mut left_pad = match model.primary_kind {
        ChartKind::Pie
        | ChartKind::Doughnut
        | ChartKind::Radar
        | ChartKind::Funnel
        | ChartKind::Treemap
        | ChartKind::Sunburst => 11.0,
        ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercentStacked => {
            let max_cat_w = model
                .series
                .first()
                .map(|s| {
                    s.categories
                        .iter()
                        .map(|c| measure_label(c, base_fs, false, fonts))
                        .fold(0.0_f64, f64::max)
                })
                .unwrap_or(28.0);
            clamp_finite(max_cat_w + 21.5, 38.0, bw * 0.32)
        }
        _ => {
            let max_tick_w = prim_scale
                .ticks
                .iter()
                .map(|&v| {
                    let s = format_chart_number(v, prim_fmt);
                    measure_label(&s, base_fs, false, fonts)
                })
                .fold(10.0_f64, f64::max);
            clamp_finite(max_tick_w + 21.0, 28.0, bw * 0.25)
        }
    };
    if y_ax_title.is_some() {
        left_pad += base_fs * 1.70;
    }

    let sec_axis_w = if has_sec {
        let max_sec_w = sec_scale
            .ticks
            .iter()
            .map(|&v| {
                let s = format_chart_number(v, sec_fmt);
                measure_label(&s, base_fs, false, fonts)
            })
            .fold(16.0_f64, f64::max);
        clamp_finite(max_sec_w + 21.0, 34.0, bw * 0.22)
    } else {
        0.0
    };
    let mut right_pad = if has_sec {
        sec_axis_w
    } else if model.primary_kind == ChartKind::Histogram
        && model
            .series
            .iter()
            .skip(1)
            .any(|s| s.secondary_axis && s.plot_kind == Some(ChartKind::Line))
    {
        36.0
    } else if matches!(
        model.primary_kind,
        ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercentStacked
    ) {
        let last_tick = prim_scale
            .ticks
            .last()
            .map(|&v| format_chart_number(v, prim_fmt))
            .unwrap_or_default();
        let last_w = measure_label(&last_tick, base_fs, false, fonts);
        (last_w * 0.55 + 4.0).max(14.0)
    } else {
        11.0
    };

    if has_legend {
        match model.legend_pos {
            LegendPos::Bottom => bottom_pad += (base_fs * 2.2).max(24.0),
            LegendPos::Top => top_pad += (base_fs * 2.2).max(24.0),
            LegendPos::Right | LegendPos::TopRight => {
                right_pad += side_legend_w + 10.0;
                if matches!(
                    model.primary_kind,
                    ChartKind::Area | ChartKind::AreaStacked | ChartKind::AreaPercentStacked
                ) {
                    right_pad += 6.0;
                }
            }
            LegendPos::Left => left_pad += side_legend_w + 10.0,
            LegendPos::None => {}
        }
    }

    let px = bx + left_pad;
    let py = by + top_pad;
    let pw = (bw - left_pad - right_pad).max(20.0);
    let ph = (bh - top_pad - bottom_pad).max(20.0);

    let mut label_placer = LabelPlacer::new(bx, by, bw, bh);

    // Axis titles (Y left rotated -90 deg, X bottom centered)
    if let Some(yt) = y_ax_title {
        push_rotated_label(
            &mut cmds,
            yt.to_string(),
            bx + base_fs * 1.28,
            py + ph * 0.5,
            -90.0,
            base_fs,
            text_black,
            true,
            fonts,
        );
    }
    if let Some(xt) = x_ax_title {
        let xtw = measure_label(xt, base_fs, true, fonts);
        push_label(
            &mut cmds,
            xt.to_string(),
            px + (pw - xtw) * 0.5,
            py + ph + base_fs * 3.1,
            base_fs,
            text_black,
            true,
            fonts,
        );
    }

    let tick_len = 4.0;

    match model.primary_kind {
        ChartKind::Waterfall
        | ChartKind::Funnel
        | ChartKind::Treemap
        | ChartKind::Sunburst
        | ChartKind::BoxWhisker
        | ChartKind::Histogram => {
            chartex::render_chartex_plot(
                &mut cmds,
                &mut label_placer,
                model,
                px,
                py,
                pw,
                ph,
                bx,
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
            );
        }
        ChartKind::Pie | ChartKind::Doughnut => {
            if let Some(ser) = model.series.first() {
                let total: f64 = ser.values.iter().copied().filter(|v| *v > 0.0).sum();
                if total > 0.0 {
                    let cx = px + pw * 0.5;
                    let exp_frac = (ser.explosion_pct / 100.0).clamp(0.0, 0.35);
                    let (r, explode_d) = if exp_frac > 0.01 {
                        let base_r =
                            pw.min(ph) * if model.show_data_labels { 0.439 } else { 0.495 };
                        let r_exp = base_r / (1.0 + exp_frac);
                        (r_exp, r_exp * exp_frac)
                    } else {
                        let frac = if model.show_data_labels {
                            if model.primary_kind == ChartKind::Doughnut {
                                0.445
                            } else {
                                0.46
                            }
                        } else {
                            0.498
                        };
                        (pw.min(ph) * frac, 0.0)
                    };
                    let cy = py + ph * 0.5;
                    let is_3d_pie = model.is_3d && model.primary_kind == ChartKind::Pie;
                    let tilt_deg = model.rot_x.unwrap_or(30).abs().clamp(10, 75) as f64;
                    let ry_scale = if is_3d_pie {
                        (tilt_deg.to_radians().sin() * 1.15).clamp(0.52, 0.82)
                    } else {
                        1.0
                    };
                    let ry = r * ry_scale;
                    let extrude_h = if is_3d_pie {
                        let d_scale =
                            (model.depth_pct.unwrap_or(100) as f64 / 100.0).clamp(0.5, 1.8);
                        (r * 0.18 * d_scale).clamp(6.0, 26.0)
                    } else {
                        0.0
                    };
                    let cy_eff = cy - extrude_h * 0.35;
                    let inner_r = if model.primary_kind == ChartKind::Doughnut {
                        r * (model.hole_size_pct / 100.0)
                    } else {
                        0.0
                    };

                    // Pass 1 (3D Pie only): render cylindrical front-facing skirts behind the top slices
                    if is_3d_pie {
                        let mut skirt_angle = -FRAC_PI_2 + model.first_slice_ang_deg.to_radians();
                        for (i, &v) in ser.values.iter().enumerate() {
                            if v <= 0.0 {
                                continue;
                            }
                            let sweep = (v / total) * TAU;
                            let mid_a = skirt_angle + sweep * 0.5;
                            let scx = cx + explode_d * mid_a.cos();
                            let scy = cy_eff + explode_d * ry_scale * mid_a.sin();
                            let col = ser
                                .point_colors
                                .get(&i)
                                .copied()
                                .unwrap_or_else(|| palette_color(i, theme_acc));
                            push_3d_pie_skirt(
                                &mut cmds,
                                scx,
                                scy,
                                r,
                                ry,
                                extrude_h,
                                skirt_angle,
                                sweep,
                                col,
                            );
                            skirt_angle += sweep;
                        }
                    }

                    let mut angle = -FRAC_PI_2 + model.first_slice_ang_deg.to_radians();
                    for (i, &v) in ser.values.iter().enumerate() {
                        if v <= 0.0 {
                            continue;
                        }
                        let sweep = (v / total) * TAU;
                        let mid_a = angle + sweep * 0.5;
                        let scx = cx + explode_d * mid_a.cos();
                        let scy = cy_eff + explode_d * ry_scale * mid_a.sin();

                        let steps = ((sweep / 0.10).ceil() as usize).max(8);
                        let mut ops = Vec::with_capacity(steps * 2 + 4);
                        if inner_r <= 0.5 {
                            ops.push(PathOp::MoveTo(scx, scy));
                            for s in 0..=steps {
                                let a = angle + sweep * (s as f64 / steps as f64);
                                ops.push(PathOp::LineTo(scx + r * a.cos(), scy + ry * a.sin()));
                            }
                            ops.push(PathOp::Close);
                        } else {
                            let a0 = angle;
                            ops.push(PathOp::MoveTo(scx + r * a0.cos(), scy + ry * a0.sin()));
                            for s in 1..=steps {
                                let a = angle + sweep * (s as f64 / steps as f64);
                                ops.push(PathOp::LineTo(scx + r * a.cos(), scy + ry * a.sin()));
                            }
                            for s in (0..=steps).rev() {
                                let a = angle + sweep * (s as f64 / steps as f64);
                                ops.push(PathOp::LineTo(
                                    scx + inner_r * a.cos(),
                                    scy + inner_r * ry_scale * a.sin(),
                                ));
                            }
                            ops.push(PathOp::Close);
                        }
                        let col = ser
                            .point_colors
                            .get(&i)
                            .copied()
                            .unwrap_or_else(|| palette_color(i, theme_acc));
                        let bb = compute_path_bbox(&ops);
                        cmds.push(SceneCmd::FillPath {
                            ops,
                            fill: FillStyle::Solid(col),
                            bbox_pt: bb,
                            tag: Some("chart_slice".to_string()),
                        });

                        if model.show_data_labels {
                            let mut parts: Vec<String> = Vec::new();
                            if model.show_cat_name
                                && let Some(cat) = ser.categories.get(i).filter(|c| !c.is_empty())
                            {
                                parts.push(cat.clone());
                            }
                            if model.show_val || (!model.show_percent && !model.show_cat_name) {
                                parts.push(format_chart_number(
                                    v,
                                    model.data_label_num_fmt.as_deref(),
                                ));
                            }
                            if model.show_percent {
                                parts.push(format_chart_number(
                                    v / total,
                                    model.data_label_num_fmt.as_deref().or(Some("0%")),
                                ));
                            }
                            let lbl_r = match model.data_label_pos {
                                DataLabelPos::OutsideEnd => r * 1.15,
                                DataLabelPos::InsideEnd => r * 0.76,
                                DataLabelPos::Center => (r + inner_r) * 0.5,
                                _ => {
                                    if model.primary_kind == ChartKind::Doughnut {
                                        (r + inner_r) * 0.5
                                    } else if sweep < 0.9 {
                                        r * 1.12
                                    } else {
                                        (r + inner_r) * 0.62
                                    }
                                }
                            };
                            let lcx = scx + lbl_r * mid_a.cos();
                            let lcy = scy + lbl_r * ry_scale * mid_a.sin();
                            if model.primary_kind == ChartKind::Doughnut && parts.len() == 2 {
                                let line_h = dlbl_fs * 1.18;
                                let lw0 = measure_label(&parts[0], dlbl_fs, false, fonts);
                                let lw1 = measure_label(&parts[1], dlbl_fs, false, fonts);
                                emit_data_label(
                                    &mut cmds,
                                    &mut label_placer,
                                    parts[0].clone(),
                                    lcx - lw0 * 0.5,
                                    lcy - line_h * 0.15,
                                    dlbl_fs,
                                    text_black,
                                    fonts,
                                );
                                emit_data_label(
                                    &mut cmds,
                                    &mut label_placer,
                                    parts[1].clone(),
                                    lcx - lw1 * 0.5,
                                    lcy + line_h * 0.85,
                                    dlbl_fs,
                                    text_black,
                                    fonts,
                                );
                            } else {
                                let lbl_txt = parts.join(", ");
                                let lw = measure_label(&lbl_txt, dlbl_fs, false, fonts);
                                emit_data_label(
                                    &mut cmds,
                                    &mut label_placer,
                                    lbl_txt,
                                    lcx - lw * 0.5,
                                    lcy + dlbl_fs * 0.35,
                                    dlbl_fs,
                                    text_black,
                                    fonts,
                                );
                            }
                        }
                        angle += sweep;
                    }
                }
            }
        }
        ChartKind::Radar => {
            if n_cats >= 3 {
                let cx = px + pw * 0.5;
                let r = pw.min(ph) * 0.453;
                let cy = py + ph * 0.505;
                let n_rings = (prim_scale.ticks.len().saturating_sub(1)).max(4);

                let build_ring_ops = |rr: f64| -> Vec<PathOp> {
                    let mut ops = Vec::with_capacity(n_cats + 2);
                    for k in 0..n_cats {
                        let a = -FRAC_PI_2 + TAU * (k as f64 / n_cats as f64);
                        let pt = (cx + rr * a.cos(), cy + rr * a.sin());
                        if k == 0 {
                            ops.push(PathOp::MoveTo(pt.0, pt.1));
                        } else {
                            ops.push(PathOp::LineTo(pt.0, pt.1));
                        }
                    }
                    ops.push(PathOp::Close);
                    ops
                };

                // Polygon rings
                for ring in 1..=n_rings {
                    let rr = r * (ring as f64 / n_rings as f64);
                    cmds.push(SceneCmd::StrokePath {
                        ops: build_ring_ops(rr),
                        stroke: StrokeStyle {
                            color: grid_gray,
                            width_pt: grid_w,
                            dash: Vec::new(),
                            round_cap: false,
                        },
                        tag: Some("radar_grid".to_string()),
                    });
                }

                let use_soft_gradient = matches!(model.chart_style, Some(17..=24 | 117..=124));

                // Series polygons (filled or stroked)
                for (si, ser) in model.series.iter().enumerate() {
                    let mut ops = Vec::with_capacity(n_cats + 2);
                    let mut verts = Vec::with_capacity(n_cats);
                    for (k, &v) in ser.values.iter().enumerate() {
                        let a = -FRAC_PI_2 + TAU * (k as f64 / n_cats as f64);
                        let rr = r * prim_scale.norm(v);
                        let pt = (cx + rr * a.cos(), cy + rr * a.sin());
                        verts.push(pt);
                        if k == 0 {
                            ops.push(PathOp::MoveTo(pt.0, pt.1));
                        } else {
                            ops.push(PathOp::LineTo(pt.0, pt.1));
                        }
                    }
                    if !ops.is_empty() {
                        ops.push(PathOp::Close);
                        let col = series_color(ser, si, theme_acc);
                        if model.radar_filled {
                            let bb = compute_path_bbox(&ops);
                            let fill = if ser.color.is_none() && use_soft_gradient {
                                let (top_c, bot_c) = style18_gradient_colors(col);
                                FillStyle::LinearGradient {
                                    angle_deg: 90.0,
                                    stops: vec![
                                        GradientStop {
                                            pos: 0.0,
                                            color: top_c,
                                        },
                                        GradientStop {
                                            pos: 1.0,
                                            color: bot_c,
                                        },
                                    ],
                                }
                            } else {
                                FillStyle::Solid(col)
                            };
                            cmds.push(SceneCmd::FillPath {
                                ops,
                                fill,
                                bbox_pt: bb,
                                tag: Some("radar_fill".to_string()),
                            });
                        } else {
                            if !ser.no_line {
                                cmds.push(SceneCmd::StrokePath {
                                    ops,
                                    stroke: StrokeStyle {
                                        color: col,
                                        width_pt: 2.5,
                                        dash: Vec::new(),
                                        round_cap: true,
                                    },
                                    tag: Some("radar_series".to_string()),
                                });
                            }
                            if ser.show_markers.unwrap_or(model.radar_markers) {
                                for &(vx, vy) in &verts {
                                    if si % 2 == 0 {
                                        push_diamond_fill(
                                            &mut cmds,
                                            vx,
                                            vy,
                                            5.0,
                                            col,
                                            Some("radar_marker"),
                                        );
                                    } else {
                                        push_rect_fill(
                                            &mut cmds,
                                            vx - 4.25,
                                            vy - 4.25,
                                            8.5,
                                            8.5,
                                            col,
                                            Some("radar_marker"),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                // Keep outer radar frame crisp on top of filled polygons
                if model.radar_filled {
                    cmds.push(SceneCmd::StrokePath {
                        ops: build_ring_ops(r),
                        stroke: StrokeStyle {
                            color: grid_gray,
                            width_pt: grid_w,
                            dash: Vec::new(),
                            round_cap: false,
                        },
                        tag: Some("radar_outer_grid".to_string()),
                    });
                }

                // Radial spokes + outer category labels
                for k in 0..n_cats {
                    let a = -FRAC_PI_2 + TAU * (k as f64 / n_cats as f64);
                    push_line(
                        &mut cmds,
                        cx,
                        cy,
                        cx + r * a.cos(),
                        cy + r * a.sin(),
                        grid_gray,
                        grid_w,
                    );
                    if let Some(cat_lbl) = model
                        .series
                        .first()
                        .and_then(|s| s.categories.get(k))
                        .filter(|s| !s.is_empty())
                    {
                        let lw = measure_label(cat_lbl, base_fs, false, fonts);
                        let lx = cx + (r + base_fs * 0.55) * a.cos()
                            - if a.cos().abs() < 0.2 {
                                lw * 0.5
                            } else if a.cos() < 0.0 {
                                lw
                            } else {
                                0.0
                            };
                        let ly = cy
                            + (r + base_fs * 0.45) * a.sin()
                            + if a.sin() < -0.5 {
                                0.0
                            } else if a.sin() > 0.5 {
                                base_fs * 0.95
                            } else {
                                base_fs * 0.34
                            };
                        push_label(
                            &mut cmds,
                            cat_lbl.clone(),
                            lx,
                            ly,
                            base_fs,
                            text_black,
                            false,
                            fonts,
                        );
                    }
                }

                // Value tick labels along the top spoke
                for &tv in &prim_scale.ticks {
                    let frac = prim_scale.norm(tv);
                    let ty = cy - r * frac;
                    let ts = format_chart_number(tv, prim_fmt);
                    let tw = measure_label(&ts, base_fs, false, fonts);
                    push_label(
                        &mut cmds,
                        ts,
                        cx - tw - 11.5,
                        ty + base_fs * 0.32,
                        base_fs,
                        text_black,
                        false,
                        fonts,
                    );
                }
            }
        }
        ChartKind::Scatter => {
            // Horizontal gridlines + Y ticks
            for &tv in &prim_scale.ticks {
                let frac = prim_scale.norm(tv);
                let gy = py + ph * (1.0 - frac);
                push_line(&mut cmds, px, gy, px + pw, gy, grid_gray, grid_w);
                push_line(&mut cmds, px - tick_len, gy, px, gy, grid_gray, grid_w);
                let tick_str = format_chart_number(tv, prim_fmt);
                let tw = measure_label(&tick_str, base_fs, false, fonts);
                push_label(
                    &mut cmds,
                    tick_str,
                    (px - tw - 11.5).max(bx + 2.0),
                    gy + base_fs * 0.34,
                    base_fs,
                    text_black,
                    false,
                    fonts,
                );
            }
            // X ticks
            for &xv in &scatter_x_scale.ticks {
                let frac = scatter_x_scale.norm(xv);
                let gx = px + pw * frac;
                push_line(
                    &mut cmds,
                    gx,
                    py + ph,
                    gx,
                    py + ph + tick_len,
                    grid_gray,
                    grid_w,
                );
                let tick_str = format_chart_number(xv, None);
                let tw = measure_label(&tick_str, base_fs, false, fonts);
                push_label(
                    &mut cmds,
                    tick_str,
                    gx - tw * 0.5,
                    py + ph + base_fs * 1.45,
                    base_fs,
                    text_black,
                    false,
                    fonts,
                );
            }
            push_line(&mut cmds, px, py, px, py + ph, grid_gray, grid_w);
            push_line(&mut cmds, px, py + ph, px + pw, py + ph, grid_gray, grid_w);

            for (si, ser) in model.series.iter().enumerate() {
                let col = series_color(ser, si, theme_acc);
                let n = ser.values.len().min(ser.x_values.len());
                let mut pts = Vec::with_capacity(n);
                for k in 0..n {
                    let cx = px + scatter_x_scale.norm(ser.x_values[k]) * pw;
                    let cy = py + ph - prim_scale.norm(ser.values[k]) * ph;
                    pts.push((cx, cy));
                }
                if model.scatter_lines && !ser.no_line && pts.len() >= 2 {
                    let use_smooth = ser.smooth.unwrap_or(model.scatter_smooth);
                    let ops = build_curve_ops(&pts, use_smooth);
                    cmds.push(SceneCmd::StrokePath {
                        ops,
                        stroke: StrokeStyle {
                            color: col,
                            width_pt: 2.0,
                            dash: Vec::new(),
                            round_cap: true,
                        },
                        tag: Some("scatter_line".to_string()),
                    });
                }
                if ser.show_markers.unwrap_or(model.scatter_markers) {
                    for &(cx, cy) in &pts {
                        if si % 2 == 0 {
                            push_diamond_fill(&mut cmds, cx, cy, 4.0, col, Some("scatter_pt"));
                        } else {
                            push_rect_fill(
                                &mut cmds,
                                cx - 3.5,
                                cy - 3.5,
                                7.0,
                                7.0,
                                col,
                                Some("scatter_pt"),
                            );
                        }
                    }
                }
                if !ser.error_bars.is_empty() && n > 0 {
                    let anchor_xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
                    let anchor_ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
                    analytics::emit_vertical_error_bars(
                        &mut cmds,
                        ser,
                        &anchor_xs,
                        &ser.values[..n],
                        &prim_scale,
                        py,
                        ph,
                        col,
                    );
                    analytics::emit_horizontal_error_bars(
                        &mut cmds,
                        ser,
                        &anchor_ys,
                        &ser.x_values[..n],
                        &scatter_x_scale,
                        px,
                        pw,
                        col,
                        ErrorBarDirection::X,
                    );
                }
                if !ser.trendlines.is_empty() && n >= 2 {
                    analytics::emit_series_trendlines(
                        &mut cmds,
                        &mut label_placer,
                        ser,
                        &ser.x_values[..n],
                        &ser.values[..n],
                        |xv| px + scatter_x_scale.norm(xv) * pw,
                        &prim_scale,
                        px,
                        py,
                        pw,
                        ph,
                        col,
                        dlbl_fs,
                        fonts,
                    );
                }
            }
        }
        ChartKind::Bubble => {
            // Horizontal gridlines + Y ticks
            for &tv in &prim_scale.ticks {
                let frac = prim_scale.norm(tv);
                let gy = py + ph * (1.0 - frac);
                push_line(&mut cmds, px, gy, px + pw, gy, grid_gray, grid_w);
                push_line(&mut cmds, px - tick_len, gy, px, gy, grid_gray, grid_w);
                let tick_str = format_chart_number(tv, prim_fmt);
                let tw = measure_label(&tick_str, base_fs, false, fonts);
                push_label(
                    &mut cmds,
                    tick_str,
                    (px - tw - 11.5).max(bx + 2.0),
                    gy + base_fs * 0.34,
                    base_fs,
                    text_black,
                    false,
                    fonts,
                );
            }
            // Vertical gridlines + X ticks
            for &xv in &scatter_x_scale.ticks {
                let frac = scatter_x_scale.norm(xv);
                let gx = px + pw * frac;
                push_line(&mut cmds, gx, py, gx, py + ph, grid_gray, grid_w);
                push_line(
                    &mut cmds,
                    gx,
                    py + ph,
                    gx,
                    py + ph + tick_len,
                    grid_gray,
                    grid_w,
                );
                let tick_str = format_chart_number(xv, None);
                let tw = measure_label(&tick_str, base_fs, false, fonts);
                push_label(
                    &mut cmds,
                    tick_str,
                    gx - tw * 0.5,
                    py + ph + base_fs * 1.45,
                    base_fs,
                    text_black,
                    false,
                    fonts,
                );
            }
            push_line(&mut cmds, px, py, px, py + ph, grid_gray, grid_w);
            push_line(&mut cmds, px, py + ph, px + pw, py + ph, grid_gray, grid_w);

            // Global max bubble size across all series for area-proportional scaling
            let mut max_size = 0.0_f64;
            for ser in &model.series {
                for &sz in &ser.bubble_sizes {
                    if sz.is_finite() {
                        max_size = max_size.max(sz.abs());
                    }
                }
            }
            if max_size <= 1e-12 {
                max_size = 1.0;
            }
            let scale_factor = model.bubble_scale_pct.unwrap_or(100.0).clamp(10.0, 300.0) / 100.0;
            let upper_r = (pw.min(ph) * 0.28).max(2.0);
            let lower_r = 6.0_f64.min(upper_r);
            let max_r = (pw.min(ph) * 0.14 * scale_factor).clamp(lower_r, upper_r);

            for (si, ser) in model.series.iter().enumerate() {
                let col = series_color(ser, si, theme_acc);
                let n = ser.values.len().min(ser.x_values.len());
                let mut pts = Vec::with_capacity(n);
                for k in 0..n {
                    let cx = px + scatter_x_scale.norm(ser.x_values[k]) * pw;
                    let cy = py + ph - prim_scale.norm(ser.values[k]) * ph;
                    let sz = ser.bubble_sizes.get(k).copied().unwrap_or(1.0).abs();
                    let r = if sz <= 1e-12 {
                        3.5
                    } else {
                        (max_r * (sz / max_size).sqrt()).max(3.5)
                    };
                    let pt_col = ser.point_colors.get(&k).copied().unwrap_or(col);
                    let fill_col = Rgba::new(
                        pt_col.r,
                        pt_col.g,
                        pt_col.b,
                        ((f64::from(pt_col.a)) * 0.62).round().clamp(40.0, 220.0) as u8,
                    );
                    let stroke_col = shade_rgba(pt_col, 0.78);
                    push_circle_fill_stroke(
                        &mut cmds,
                        (cx, cy),
                        r,
                        fill_col,
                        stroke_col,
                        1.2,
                        Some("chart_bubble"),
                    );
                    pts.push((cx, cy));

                    if model.show_data_labels {
                        let lbl_val = ser.bubble_sizes.get(k).copied().unwrap_or(ser.values[k]);
                        let lbl = format_chart_number(lbl_val, model.data_label_num_fmt.as_deref());
                        let tw = measure_label(&lbl, dlbl_fs, false, fonts);
                        if let Some((lx, ly)) =
                            label_placer.try_place(cx - tw * 0.5, cy + dlbl_fs * 0.34, tw, dlbl_fs)
                        {
                            push_label(&mut cmds, lbl, lx, ly, dlbl_fs, text_black, false, fonts);
                        }
                    }
                }
                if !ser.error_bars.is_empty() && n > 0 {
                    let anchor_xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
                    let anchor_ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
                    analytics::emit_vertical_error_bars(
                        &mut cmds,
                        ser,
                        &anchor_xs,
                        &ser.values[..n],
                        &prim_scale,
                        py,
                        ph,
                        col,
                    );
                    analytics::emit_horizontal_error_bars(
                        &mut cmds,
                        ser,
                        &anchor_ys,
                        &ser.x_values[..n],
                        &scatter_x_scale,
                        px,
                        pw,
                        col,
                        ErrorBarDirection::X,
                    );
                }
                if !ser.trendlines.is_empty() && n >= 2 {
                    analytics::emit_series_trendlines(
                        &mut cmds,
                        &mut label_placer,
                        ser,
                        &ser.x_values[..n],
                        &ser.values[..n],
                        |xv| px + scatter_x_scale.norm(xv) * pw,
                        &prim_scale,
                        px,
                        py,
                        pw,
                        ph,
                        col,
                        dlbl_fs,
                        fonts,
                    );
                }
            }
        }
        ChartKind::Stock => {
            // Horizontal gridlines + Y ticks
            for &tv in &prim_scale.ticks {
                let frac = prim_scale.norm(tv);
                let gy = py + ph * (1.0 - frac);
                push_line(&mut cmds, px, gy, px + pw, gy, grid_gray, grid_w);
                push_line(&mut cmds, px - tick_len, gy, px, gy, grid_gray, grid_w);
                let tick_str = format_chart_number(tv, prim_fmt);
                let tw = measure_label(&tick_str, base_fs, false, fonts);
                push_label(
                    &mut cmds,
                    tick_str,
                    (px - tw - 11.5).max(bx + 2.0),
                    gy + base_fs * 0.34,
                    base_fs,
                    text_black,
                    false,
                    fonts,
                );
            }
            push_line(&mut cmds, px, py, px, py + ph, grid_gray, grid_w);
            push_line(&mut cmds, px, py + ph, px + pw, py + ph, grid_gray, grid_w);

            let cat_w = pw / (n_cats as f64);
            let body_w = (cat_w * 0.44).clamp(4.0, 22.0);
            let up_fill = Rgba::rgb(0x16, 0xA3, 0x4A);
            let down_fill = Rgba::rgb(0xDC, 0x26, 0x26);
            let stem_col = Rgba::rgb(0x33, 0x41, 0x55);

            // Standard OOXML stockChart series order:
            // 4+ series -> Open, High, Low, Close (OHLC candlestick)
            // 3 series  -> High, Low, Close (HLC high-low-close bar)
            let is_ohlc = model.series.len() >= 4;
            for c in 0..n_cats {
                let cx = px + (c as f64 + 0.5) * cat_w;
                if let Some(cat) = model.series.first().and_then(|s| s.categories.get(c)) {
                    let tw = measure_label(cat, base_fs, false, fonts);
                    push_label(
                        &mut cmds,
                        cat.clone(),
                        cx - tw * 0.5,
                        py + ph + base_fs * 1.45,
                        base_fs,
                        text_black,
                        false,
                        fonts,
                    );
                }

                let (open_opt, high, low, close) = if is_ohlc {
                    let o = model.series[0].values.get(c).copied().unwrap_or(0.0);
                    let h = model.series[1].values.get(c).copied().unwrap_or(o);
                    let l = model.series[2].values.get(c).copied().unwrap_or(o);
                    let cl = model.series[3].values.get(c).copied().unwrap_or(o);
                    (
                        Some(o),
                        h.max(l).max(o).max(cl),
                        l.min(h).min(o).min(cl),
                        cl,
                    )
                } else if model.series.len() >= 3 {
                    let h = model.series[0].values.get(c).copied().unwrap_or(0.0);
                    let l = model.series[1].values.get(c).copied().unwrap_or(h);
                    let cl = model.series[2].values.get(c).copied().unwrap_or(h);
                    (None, h.max(l), l.min(h), cl)
                } else {
                    continue;
                };

                let y_hi = py + ph - prim_scale.norm(high) * ph;
                let y_lo = py + ph - prim_scale.norm(low) * ph;
                cmds.push(SceneCmd::StrokePath {
                    ops: vec![PathOp::MoveTo(cx, y_hi), PathOp::LineTo(cx, y_lo)],
                    stroke: StrokeStyle {
                        color: stem_col,
                        width_pt: 1.4,
                        dash: Vec::new(),
                        round_cap: true,
                    },
                    tag: Some("chart_stock_stem".to_string()),
                });

                if let Some(open) = open_opt {
                    let y_open = py + ph - prim_scale.norm(open) * ph;
                    let y_close = py + ph - prim_scale.norm(close) * ph;
                    let top = y_open.min(y_close);
                    let h_rect = (y_open - y_close).abs().max(2.0);
                    let col = if close >= open { up_fill } else { down_fill };
                    push_rect_fill(
                        &mut cmds,
                        cx - body_w * 0.5,
                        top,
                        body_w,
                        h_rect,
                        col,
                        Some("chart_stock_body"),
                    );
                    cmds.push(SceneCmd::StrokePath {
                        ops: rect_path_ops(cx - body_w * 0.5, top, body_w, h_rect),
                        stroke: StrokeStyle {
                            color: shade_rgba(col, 0.72),
                            width_pt: 0.85,
                            dash: Vec::new(),
                            round_cap: false,
                        },
                        tag: Some("chart_stock_body".to_string()),
                    });
                } else {
                    let y_close = py + ph - prim_scale.norm(close) * ph;
                    cmds.push(SceneCmd::StrokePath {
                        ops: vec![
                            PathOp::MoveTo(cx, y_close),
                            PathOp::LineTo(cx + body_w * 0.55, y_close),
                        ],
                        stroke: StrokeStyle {
                            color: up_fill,
                            width_pt: 2.0,
                            dash: Vec::new(),
                            round_cap: true,
                        },
                        tag: Some("chart_stock_tick".to_string()),
                    });
                }
            }
        }
        ChartKind::Surface => {
            // Elevation color ramp (5 hypsometric bands from deep navy -> teal -> emerald -> amber -> crimson)
            let band_color = |t: f64| -> Rgba {
                let t = t.clamp(0.0, 1.0);
                const STOPS: [(f64, [u8; 3]); 5] = [
                    (0.00, [0x1D, 0x4E, 0xD8]),
                    (0.25, [0x0D, 0x94, 0x88]),
                    (0.50, [0x16, 0xA3, 0x4A]),
                    (0.75, [0xEA, 0xB3, 0x08]),
                    (1.00, [0xDC, 0x26, 0x26]),
                ];
                for w in STOPS.windows(2) {
                    let (t0, c0) = w[0];
                    let (t1, c1) = w[1];
                    if t <= t1 {
                        let u = ((t - t0) / (t1 - t0).max(1e-9)).clamp(0.0, 1.0);
                        let lerp = |a: u8, b: u8| -> u8 {
                            (f64::from(a) + (f64::from(b) - f64::from(a)) * u)
                                .round()
                                .clamp(0.0, 255.0) as u8
                        };
                        return Rgba::rgb(
                            lerp(c0[0], c1[0]),
                            lerp(c0[1], c1[1]),
                            lerp(c0[2], c1[2]),
                        );
                    }
                }
                Rgba::rgb(0xDC, 0x26, 0x26)
            };

            let n_rows = model.series.len();
            let n_cols = n_cats;
            if n_rows >= 2 && n_cols >= 2 {
                let z_at = |r: usize, c: usize| -> f64 {
                    model
                        .series
                        .get(r)
                        .and_then(|s| s.values.get(c))
                        .copied()
                        .unwrap_or(0.0)
                };

                if model.is_3d {
                    // Isometric 3D elevation mesh projected back-to-front
                    let proj = |r: usize, c: usize, z: f64| -> (f64, f64) {
                        let u = (c as f64) / ((n_cols - 1) as f64);
                        let v = (r as f64) / ((n_rows - 1) as f64);
                        let zn = prim_scale.norm(z);
                        let sx = px + pw * (0.04 + u * 0.68 + v * 0.24);
                        let sy = py + ph * (0.92 - v * 0.30 - zn * 0.54);
                        (sx, sy)
                    };
                    // Back-wall Y-axis ticks
                    for &tv in &prim_scale.ticks {
                        let zn = prim_scale.norm(tv);
                        let gy = py + ph * (0.92 - 0.30 - zn * 0.54);
                        push_line(
                            &mut cmds,
                            px + pw * 0.28,
                            gy,
                            px + pw * 0.96,
                            gy,
                            grid_gray,
                            grid_w,
                        );
                        let tick_str = format_chart_number(tv, prim_fmt);
                        let tw = measure_label(&tick_str, base_fs, false, fonts);
                        push_label(
                            &mut cmds,
                            tick_str,
                            (px - tw - 6.0).max(bx + 2.0),
                            gy + base_fs * 0.34,
                            base_fs,
                            text_black,
                            false,
                            fonts,
                        );
                    }
                    // Render mesh quads from back (high row) to front (low row)
                    for r in (0..n_rows - 1).rev() {
                        for c in 0..n_cols - 1 {
                            let z00 = z_at(r, c);
                            let z10 = z_at(r, c + 1);
                            let z11 = z_at(r + 1, c + 1);
                            let z01 = z_at(r + 1, c);
                            let avg_n = prim_scale.norm((z00 + z10 + z11 + z01) * 0.25);
                            let quad = [
                                proj(r, c, z00),
                                proj(r, c + 1, z10),
                                proj(r + 1, c + 1, z11),
                                proj(r + 1, c, z01),
                            ];
                            let fill = band_color(avg_n);
                            push_polygon_fill(&mut cmds, &quad, fill, Some("chart_surface_cell"));
                            let edge_ops = vec![
                                PathOp::MoveTo(quad[0].0, quad[0].1),
                                PathOp::LineTo(quad[1].0, quad[1].1),
                                PathOp::LineTo(quad[2].0, quad[2].1),
                                PathOp::LineTo(quad[3].0, quad[3].1),
                                PathOp::Close,
                            ];
                            cmds.push(SceneCmd::StrokePath {
                                ops: edge_ops,
                                stroke: StrokeStyle {
                                    color: shade_rgba(fill, 0.55),
                                    width_pt: 0.65,
                                    dash: Vec::new(),
                                    round_cap: false,
                                },
                                tag: Some("chart_surface_edge".to_string()),
                            });
                        }
                    }
                } else {
                    // 2D top-down contour elevation heatmap
                    let cell_w = pw / ((n_cols - 1) as f64);
                    let cell_h = ph / ((n_rows - 1) as f64);
                    for r in 0..n_rows - 1 {
                        for c in 0..n_cols - 1 {
                            let avg =
                                (z_at(r, c) + z_at(r, c + 1) + z_at(r + 1, c + 1) + z_at(r + 1, c))
                                    * 0.25;
                            let fill = band_color(prim_scale.norm(avg));
                            let cx = px + (c as f64) * cell_w;
                            let cy = py + ph - ((r + 1) as f64) * cell_h;
                            push_rect_fill(
                                &mut cmds,
                                cx,
                                cy,
                                cell_w,
                                cell_h,
                                fill,
                                Some("chart_surface_cell"),
                            );
                        }
                    }
                }
            }
        }
        ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercentStacked => {
            let pct_mode = model.primary_kind == ChartKind::BarPercentStacked;
            let stacked = is_stacked(model.primary_kind);
            let cat_reversed = cat_ax.is_some_and(|a| a.reversed);
            let cat_h = ph / (n_cats as f64);
            let n_ser = model.series.len().max(1);
            let gap = (model.gap_width_pct / 100.0).max(0.0);
            let (bar_h, group_h) = if stacked {
                let bh_s = cat_h / (1.0 + gap);
                (bh_s, bh_s)
            } else {
                let bh_c = cat_h / (n_ser as f64 + gap);
                (bh_c, bh_c * (n_ser as f64))
            };
            let (bar_dx, bar_dy) = if model.is_3d {
                let (dx, dy) = compute_3d_extrusion(model, bar_h);
                push_3d_stage(&mut cmds, px, py, pw, ph, dx, dy);
                (dx, dy)
            } else {
                (0.0, 0.0)
            };

            // Vertical major gridlines + bottom value ticks
            for &tv in &prim_scale.ticks {
                let frac = prim_scale.norm(tv);
                let gx = px + pw * frac;
                if model.is_3d {
                    push_line(
                        &mut cmds,
                        gx + bar_dx,
                        py - bar_dy,
                        gx + bar_dx,
                        py + ph - bar_dy,
                        grid_gray,
                        grid_w,
                    );
                    push_line(
                        &mut cmds,
                        gx,
                        py + ph,
                        gx + bar_dx,
                        py + ph - bar_dy,
                        grid_gray,
                        grid_w,
                    );
                } else {
                    push_line(&mut cmds, gx, py, gx, py + ph, grid_gray, grid_w);
                }
                push_line(
                    &mut cmds,
                    gx,
                    py + ph,
                    gx,
                    py + ph + tick_len,
                    grid_gray,
                    grid_w,
                );
                let tick_str = format_chart_number(tv, prim_fmt);
                let tw = measure_label(&tick_str, base_fs, false, fonts);
                push_label(
                    &mut cmds,
                    tick_str,
                    gx - tw * 0.5,
                    py + ph + base_fs * 1.45,
                    base_fs,
                    text_black,
                    false,
                    fonts,
                );
            }
            push_line(&mut cmds, px, py, px, py + ph, grid_gray, grid_w);
            push_line(&mut cmds, px, py + ph, px + pw, py + ph, grid_gray, grid_w);

            // Category divider ticks along Y-axis
            for k in 0..=n_cats {
                let ty = py + (k as f64) * cat_h;
                push_line(&mut cmds, px - tick_len, ty, px, ty, grid_gray, grid_w);
            }

            for c in 0..n_cats {
                // PresentationML / Excel orders horizontal bar categories BOTTOM-TO-TOP by default!
                let slot_idx = if cat_reversed { c } else { n_cats - 1 - c };
                let cat_y = py + (slot_idx as f64) * cat_h;
                if let Some(cat_lbl) = model
                    .series
                    .first()
                    .and_then(|s| s.categories.get(c))
                    .filter(|s| !s.is_empty())
                {
                    let lw = measure_label(cat_lbl, base_fs, false, fonts);
                    push_label(
                        &mut cmds,
                        cat_lbl.clone(),
                        (px - lw - 11.5).max(bx + 2.0),
                        cat_y + cat_h * 0.5 + base_fs * 0.34,
                        base_fs,
                        text_black,
                        false,
                        fonts,
                    );
                }

                let cat_total: f64 = if pct_mode {
                    model
                        .series
                        .iter()
                        .filter_map(|s| s.values.get(c).copied())
                        .filter(|v| *v > 0.0)
                        .sum()
                } else {
                    1.0
                };

                let mut stack_val = prim_scale.min.max(0.0);
                let group_top = cat_y + (cat_h - group_h) * 0.5;
                for (si, ser) in model.series.iter().enumerate() {
                    let raw_v = ser.values.get(c).copied().unwrap_or(0.0).max(0.0);
                    let norm_v = if pct_mode {
                        if cat_total > 0.0 {
                            raw_v / cat_total
                        } else {
                            0.0
                        }
                    } else {
                        raw_v
                    };
                    let col = series_color(ser, si, theme_acc);
                    let (rx, ry, w) = if stacked {
                        let x0 = px + prim_scale.norm(stack_val) * pw;
                        stack_val += norm_v;
                        let x1 = px + prim_scale.norm(stack_val) * pw;
                        (x0, cat_y + (cat_h - bar_h) * 0.5, (x1 - x0).max(0.0))
                    } else {
                        // Series 0 at bottom of cluster, series N-1 at top (matching PresentationML!)
                        let rev_si = n_ser - 1 - si;
                        let x0 = px + prim_scale.norm(prim_scale.min.max(0.0)) * pw;
                        let x1 = px + prim_scale.norm(norm_v) * pw;
                        (
                            x0.min(x1),
                            group_top + (rev_si as f64) * bar_h,
                            (x1 - x0).abs(),
                        )
                    };
                    if model.is_3d {
                        push_3d_box_extrusion(&mut cmds, rx, ry, w, bar_h, bar_dx, bar_dy, col);
                    }
                    push_rect_fill(&mut cmds, rx, ry, w, bar_h, col, Some("chart_bar"));

                    if model.show_data_labels {
                        let lbl_txt = if pct_mode || model.show_percent {
                            format_chart_number(
                                norm_v,
                                model.data_label_num_fmt.as_deref().or(Some("0%")),
                            )
                        } else {
                            format_chart_number(raw_v, model.data_label_num_fmt.as_deref())
                        };
                        let lw = measure_label(&lbl_txt, dlbl_fs, false, fonts);
                        let (lx, ly) = match model.data_label_pos {
                            DataLabelPos::Center => {
                                (rx + (w - lw) * 0.5, ry + bar_h * 0.5 + dlbl_fs * 0.34)
                            }
                            DataLabelPos::InsideEnd => (
                                (rx + w - lw - 4.0).max(rx + 2.0),
                                ry + bar_h * 0.5 + dlbl_fs * 0.34,
                            ),
                            DataLabelPos::InsideBase | DataLabelPos::Left => {
                                (rx + 4.0, ry + bar_h * 0.5 + dlbl_fs * 0.34)
                            }
                            DataLabelPos::Top => (rx + w * 0.5 - lw * 0.5, ry - 3.0),
                            DataLabelPos::Bottom => (rx + w * 0.5 - lw * 0.5, ry + bar_h + dlbl_fs),
                            _ => (rx + w + 5.0, ry + bar_h * 0.5 + dlbl_fs * 0.34),
                        };
                        emit_data_label(
                            &mut cmds,
                            &mut label_placer,
                            lbl_txt,
                            lx,
                            ly,
                            dlbl_fs,
                            text_black,
                            fonts,
                        );
                    }
                }
            }
        }
        ChartKind::Column
        | ChartKind::ColumnStacked
        | ChartKind::ColumnPercentStacked
        | ChartKind::Line
        | ChartKind::LineStacked
        | ChartKind::LinePercentStacked
        | ChartKind::Area
        | ChartKind::AreaStacked
        | ChartKind::AreaPercentStacked => {
            let (stage_dx, stage_dy) = if model.is_3d {
                let ref_d = (pw / (n_cats as f64)).min(36.0);
                let (dx, dy) = compute_3d_extrusion(model, ref_d);
                push_3d_stage(&mut cmds, px, py, pw, ph, dx, dy);
                (dx, dy)
            } else {
                (0.0, 0.0)
            };

            // Minor gridlines (if enabled on primary value axis)
            if let Some(ax) = prim_ax
                && ax.has_minor_gridlines
            {
                // Automatic minorUnit = majorUnit / 5.0 (`value-axis unit scaling`)
                let minor_step = ax
                    .minor_unit
                    .filter(|s| *s > 0.0)
                    .unwrap_or(prim_scale.step / 5.0);
                let mut mv = prim_scale.min + minor_step;
                let mut guard = 0;
                while mv < prim_scale.max - minor_step * 0.1 && guard < 100 {
                    let frac = prim_scale.norm(mv);
                    let gy = py + ph * (1.0 - frac);
                    if model.is_3d {
                        push_line(
                            &mut cmds,
                            px + stage_dx,
                            gy - stage_dy,
                            px + pw + stage_dx,
                            gy - stage_dy,
                            minor_grid_gray,
                            grid_w,
                        );
                    } else {
                        push_line(&mut cmds, px, gy, px + pw, gy, minor_grid_gray, grid_w);
                    }
                    mv += minor_step;
                    guard += 1;
                }
            }

            // Major horizontal gridlines + primary left Y ticks
            for &tv in &prim_scale.ticks {
                let frac = prim_scale.norm(tv);
                let gy = py + ph * (1.0 - frac);
                if model.is_3d {
                    push_line(
                        &mut cmds,
                        px,
                        gy,
                        px + stage_dx,
                        gy - stage_dy,
                        grid_gray,
                        grid_w,
                    );
                    push_line(
                        &mut cmds,
                        px + stage_dx,
                        gy - stage_dy,
                        px + pw + stage_dx,
                        gy - stage_dy,
                        grid_gray,
                        grid_w,
                    );
                } else {
                    push_line(&mut cmds, px, gy, px + pw, gy, grid_gray, grid_w);
                }
                push_line(&mut cmds, px - tick_len, gy, px, gy, grid_gray, grid_w);
                let prim_tick = format_chart_number(tv, prim_fmt);
                let ptw = measure_label(&prim_tick, base_fs, false, fonts);
                push_label(
                    &mut cmds,
                    prim_tick,
                    (px - ptw - 11.5).max(bx + 2.0),
                    gy + base_fs * 0.34,
                    base_fs,
                    text_black,
                    false,
                    fonts,
                );
            }

            // Secondary right Y-axis ticks
            if has_sec {
                for &stv in &sec_scale.ticks {
                    let frac = sec_scale.norm(stv);
                    let gy = py + ph * (1.0 - frac);
                    push_line(
                        &mut cmds,
                        px + pw,
                        gy,
                        px + pw + tick_len,
                        gy,
                        grid_gray,
                        grid_w,
                    );
                    let sec_tick = format_chart_number(stv, sec_fmt);
                    push_label(
                        &mut cmds,
                        sec_tick,
                        px + pw + 11.5,
                        gy + base_fs * 0.34,
                        base_fs,
                        text_black,
                        false,
                        fonts,
                    );
                }
            }

            // Axis spines: left Y spine, bottom X spine, optional right secondary Y spine
            push_line(&mut cmds, px, py, px, py + ph, grid_gray, grid_w);
            push_line(&mut cmds, px, py + ph, px + pw, py + ph, grid_gray, grid_w);
            if has_sec {
                push_line(&mut cmds, px + pw, py, px + pw, py + ph, grid_gray, grid_w);
            }

            let is_area_primary = matches!(
                model.primary_kind,
                ChartKind::Area | ChartKind::AreaStacked | ChartKind::AreaPercentStacked
            );
            let cat_w = pw / (n_cats as f64);

            // Category tick marks & labels
            if is_area_primary && n_cats >= 2 {
                for c in 0..n_cats {
                    let cx = px + (c as f64 / (n_cats - 1) as f64) * pw;
                    push_line(
                        &mut cmds,
                        cx,
                        py + ph,
                        cx,
                        py + ph + tick_len,
                        grid_gray,
                        grid_w,
                    );
                    if let Some(lbl) = model
                        .series
                        .first()
                        .and_then(|s| s.categories.get(c))
                        .filter(|s| !s.is_empty())
                    {
                        let lw = measure_label(lbl, base_fs, false, fonts);
                        push_label(
                            &mut cmds,
                            lbl.clone(),
                            cx - lw * 0.5,
                            py + ph + base_fs * 1.55,
                            base_fs,
                            text_black,
                            false,
                            fonts,
                        );
                    }
                }
            } else {
                for k in 0..=n_cats {
                    let tx = px + (k as f64) * cat_w;
                    push_line(
                        &mut cmds,
                        tx,
                        py + ph,
                        tx,
                        py + ph + tick_len,
                        grid_gray,
                        grid_w,
                    );
                }
                for c in 0..n_cats {
                    if let Some(lbl) = model
                        .series
                        .first()
                        .and_then(|s| s.categories.get(c))
                        .filter(|s| !s.is_empty())
                    {
                        let lw = measure_label(lbl, base_fs, false, fonts);
                        let cx = px + (c as f64 + 0.5) * cat_w;
                        push_label(
                            &mut cmds,
                            lbl.clone(),
                            cx - lw * 0.5,
                            py + ph + base_fs * 1.55,
                            base_fs,
                            text_black,
                            false,
                            fonts,
                        );
                    }
                }
            }

            // Column series (clustered, stacked, or 100% percentStacked)
            let col_indices: Vec<usize> = model
                .series
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    matches!(
                        s.plot_kind.unwrap_or(model.primary_kind),
                        ChartKind::Column
                            | ChartKind::ColumnStacked
                            | ChartKind::ColumnPercentStacked
                    )
                })
                .map(|(i, _)| i)
                .collect();

            if !col_indices.is_empty() {
                let col_kind = model.series[col_indices[0]]
                    .plot_kind
                    .unwrap_or(model.primary_kind);
                let col_stacked = is_stacked(col_kind);
                let col_pct = is_percent_stacked(col_kind);
                let gap = (model.gap_width_pct / 100.0).max(0.0);
                let (bar_w, group_w) = if col_stacked {
                    let bw_s = cat_w / (1.0 + gap);
                    (bw_s, bw_s)
                } else {
                    let bw_c = cat_w / (col_indices.len() as f64 + gap);
                    (bw_c, bw_c * (col_indices.len() as f64))
                };

                for c in 0..n_cats {
                    let cat_total: f64 = if col_pct {
                        col_indices
                            .iter()
                            .filter_map(|&si| model.series[si].values.get(c).copied())
                            .filter(|v| *v > 0.0)
                            .sum()
                    } else {
                        1.0
                    };
                    let mut stack_val = prim_scale.min.max(0.0);
                    let group_left = px + (c as f64) * cat_w + (cat_w - group_w) * 0.5;

                    for (ci, &si) in col_indices.iter().enumerate() {
                        let ser = &model.series[si];
                        let sc = if ser.secondary_axis {
                            &sec_scale
                        } else {
                            &prim_scale
                        };
                        let raw_v = ser.values.get(c).copied().unwrap_or(0.0);
                        let norm_v = if col_pct {
                            if cat_total > 0.0 {
                                raw_v.max(0.0) / cat_total
                            } else {
                                0.0
                            }
                        } else {
                            raw_v
                        };
                        let col = series_color(ser, si, theme_acc);
                        let (rx, ry, bh_bar) = if col_stacked {
                            let y_bot = py + ph * (1.0 - sc.norm(stack_val));
                            stack_val += norm_v.max(0.0);
                            let y_top = py + ph * (1.0 - sc.norm(stack_val));
                            (
                                px + (c as f64) * cat_w + (cat_w - bar_w) * 0.5,
                                y_top.min(y_bot),
                                (y_bot - y_top).abs(),
                            )
                        } else {
                            let base_val = if sc.min <= 0.0 && sc.max >= 0.0 {
                                0.0
                            } else {
                                sc.min
                            };
                            let y_base = py + ph * (1.0 - sc.norm(base_val));
                            let y_val = py + ph * (1.0 - sc.norm(norm_v));
                            (
                                group_left + (ci as f64) * bar_w,
                                y_val.min(y_base),
                                (y_base - y_val).abs(),
                            )
                        };
                        if model.is_3d {
                            push_3d_box_extrusion(
                                &mut cmds, rx, ry, bar_w, bh_bar, stage_dx, stage_dy, col,
                            );
                        }
                        push_rect_fill(&mut cmds, rx, ry, bar_w, bh_bar, col, Some("chart_col"));

                        if model.show_data_labels {
                            let lbl_txt = if col_pct || model.show_percent {
                                format_chart_number(
                                    norm_v,
                                    model.data_label_num_fmt.as_deref().or(Some("0%")),
                                )
                            } else {
                                format_chart_number(raw_v, model.data_label_num_fmt.as_deref())
                            };
                            let lw = measure_label(&lbl_txt, dlbl_fs, false, fonts);
                            let cx_lbl = rx + (bar_w - lw) * 0.5;
                            let (lx, ly) = match model.data_label_pos {
                                DataLabelPos::Center => {
                                    (cx_lbl, ry + bh_bar * 0.5 + dlbl_fs * 0.34)
                                }
                                DataLabelPos::InsideEnd => {
                                    (cx_lbl, (ry + dlbl_fs + 3.0).min(ry + bh_bar - 2.0))
                                }
                                DataLabelPos::InsideBase | DataLabelPos::Bottom => {
                                    (cx_lbl, (ry + bh_bar - 4.0).max(ry + dlbl_fs))
                                }
                                DataLabelPos::Left => {
                                    (rx - lw - 3.0, ry + bh_bar * 0.5 + dlbl_fs * 0.34)
                                }
                                DataLabelPos::Right => {
                                    (rx + bar_w + 3.0, ry + bh_bar * 0.5 + dlbl_fs * 0.34)
                                }
                                _ => (cx_lbl, (ry - 10.0).max(py + dlbl_fs)),
                            };
                            emit_data_label(
                                &mut cmds,
                                &mut label_placer,
                                lbl_txt,
                                lx,
                                ly,
                                dlbl_fs,
                                text_black,
                                fonts,
                            );
                        }
                    }
                }
                // Column series error bars & trendlines
                for (ci, &si) in col_indices.iter().enumerate() {
                    let ser = &model.series[si];
                    if ser.error_bars.is_empty() && ser.trendlines.is_empty() {
                        continue;
                    }
                    let sc = if ser.secondary_axis {
                        &sec_scale
                    } else {
                        &prim_scale
                    };
                    let col = series_color(ser, si, theme_acc);
                    let anchor_xs: Vec<f64> = (0..ser.values.len())
                        .map(|c| {
                            if col_stacked {
                                px + (c as f64 + 0.5) * cat_w
                            } else {
                                let gl = px + (c as f64) * cat_w + (cat_w - group_w) * 0.5;
                                gl + (ci as f64 + 0.5) * bar_w
                            }
                        })
                        .collect();
                    if !ser.error_bars.is_empty() {
                        analytics::emit_vertical_error_bars(
                            &mut cmds,
                            ser,
                            &anchor_xs,
                            &ser.values,
                            sc,
                            py,
                            ph,
                            col,
                        );
                    }
                    if !ser.trendlines.is_empty() && ser.values.len() >= 2 {
                        let cat_xs: Vec<f64> = (1..=ser.values.len()).map(|i| i as f64).collect();
                        let col_off = if col_stacked {
                            0.0
                        } else {
                            ((ci as f64 + 0.5) * bar_w) - group_w * 0.5
                        };
                        analytics::emit_series_trendlines(
                            &mut cmds,
                            &mut label_placer,
                            ser,
                            &cat_xs,
                            &ser.values,
                            |xv| px + (xv - 0.5) * cat_w + col_off,
                            sc,
                            px,
                            py,
                            pw,
                            ph,
                            col,
                            dlbl_fs,
                            fonts,
                        );
                    }
                }
            }

            // Area series (standard, stacked, or 100% percentStacked)
            let area_indices: Vec<usize> = model
                .series
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    matches!(
                        s.plot_kind.unwrap_or(model.primary_kind),
                        ChartKind::Area | ChartKind::AreaStacked | ChartKind::AreaPercentStacked
                    ) && !s.values.is_empty()
                })
                .map(|(i, _)| i)
                .collect();

            if !area_indices.is_empty() {
                let area_kind = model.series[area_indices[0]]
                    .plot_kind
                    .unwrap_or(model.primary_kind);
                let area_stacked = is_stacked(area_kind);
                let area_pct = is_percent_stacked(area_kind);

                let cat_totals: Vec<f64> = if area_pct {
                    (0..n_cats)
                        .map(|c| {
                            area_indices
                                .iter()
                                .filter_map(|&si| model.series[si].values.get(c).copied())
                                .filter(|v| *v > 0.0)
                                .sum()
                        })
                        .collect()
                } else {
                    vec![1.0; n_cats]
                };

                let mut prev_val: Vec<f64> = vec![0.0; n_cats];
                let mut prev_y: Vec<f64> = vec![py + ph; n_cats];
                for &si in &area_indices {
                    let ser = &model.series[si];
                    let sc = if ser.secondary_axis {
                        &sec_scale
                    } else {
                        &prim_scale
                    };
                    let col = series_color(ser, si, theme_acc);
                    let mut top_pts = Vec::with_capacity(ser.values.len());
                    let mut next_y = prev_y.clone();
                    for (c, &raw_v) in ser.values.iter().enumerate() {
                        let cx = if n_cats >= 2 {
                            px + (c as f64 / (n_cats - 1) as f64) * pw
                        } else {
                            px + pw * 0.5
                        };
                        let v_pos = raw_v.max(0.0);
                        let norm_v = if area_pct {
                            let tot = cat_totals.get(c).copied().unwrap_or(0.0);
                            if tot > 0.0 { v_pos / tot } else { 0.0 }
                        } else {
                            v_pos
                        };
                        let y_top = if area_stacked {
                            let new_v = prev_val[c] + norm_v;
                            prev_val[c] = new_v;
                            py + ph * (1.0 - sc.norm(new_v))
                        } else {
                            py + ph * (1.0 - sc.norm(norm_v))
                        };
                        top_pts.push((cx, y_top));
                        if c < next_y.len() {
                            next_y[c] = y_top;
                        }
                    }

                    if top_pts.len() >= 2 {
                        if model.is_3d {
                            // Top extruded ribbon along the upper ridge
                            let mut ribbon = Vec::with_capacity(top_pts.len() * 2);
                            for &(x, y) in &top_pts {
                                ribbon.push((x, y));
                            }
                            for &(x, y) in top_pts.iter().rev() {
                                ribbon.push((x + stage_dx, y - stage_dy));
                            }
                            push_polygon_fill(
                                &mut cmds,
                                &ribbon,
                                shade_rgba(col, 1.22),
                                Some("chart_3d_top"),
                            );
                            // Right end-cap face
                            let last_idx = top_pts.len() - 1;
                            let (lx, ly) = top_pts[last_idx];
                            let base_y = if area_stacked {
                                prev_y[last_idx]
                            } else {
                                py + ph
                            };
                            push_polygon_fill(
                                &mut cmds,
                                &[
                                    (lx, ly),
                                    (lx + stage_dx, ly - stage_dy),
                                    (lx + stage_dx, base_y - stage_dy),
                                    (lx, base_y),
                                ],
                                shade_rgba(col, 0.72),
                                Some("chart_3d_side"),
                            );
                        }
                        let mut ops = Vec::with_capacity(top_pts.len() * 2 + 2);
                        ops.push(PathOp::MoveTo(top_pts[0].0, prev_y[0]));
                        for &(x, y) in &top_pts {
                            ops.push(PathOp::LineTo(x, y));
                        }
                        for c in (0..top_pts.len()).rev() {
                            let base_y = if area_stacked { prev_y[c] } else { py + ph };
                            ops.push(PathOp::LineTo(top_pts[c].0, base_y));
                        }
                        ops.push(PathOp::Close);
                        let bb = compute_path_bbox(&ops);
                        cmds.push(SceneCmd::FillPath {
                            ops,
                            fill: FillStyle::Solid(col),
                            bbox_pt: bb,
                            tag: Some("chart_area".to_string()),
                        });
                    }
                    if area_stacked {
                        prev_y = next_y;
                    }
                }
            }

            // Line series (standard, stacked, 100% stacked, or Combo Column + Line with secondary axis!)
            let line_indices: Vec<usize> = model
                .series
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    matches!(
                        s.plot_kind.unwrap_or(model.primary_kind),
                        ChartKind::Line | ChartKind::LineStacked | ChartKind::LinePercentStacked
                    ) && !s.values.is_empty()
                })
                .map(|(i, _)| i)
                .collect();

            if !line_indices.is_empty() {
                let line_kind = model.series[line_indices[0]]
                    .plot_kind
                    .unwrap_or(model.primary_kind);
                let line_stacked = is_stacked(line_kind);
                let line_pct = is_percent_stacked(line_kind);
                let cat_totals: Vec<f64> = if line_pct {
                    (0..n_cats)
                        .map(|c| {
                            line_indices
                                .iter()
                                .filter_map(|&si| model.series[si].values.get(c).copied())
                                .filter(|v| *v > 0.0)
                                .sum()
                        })
                        .collect()
                } else {
                    vec![1.0; n_cats]
                };
                let mut prev_val: Vec<f64> = vec![0.0; n_cats];

                for &si in &line_indices {
                    let ser = &model.series[si];
                    let sc = if ser.secondary_axis {
                        &sec_scale
                    } else {
                        &prim_scale
                    };
                    let col = series_color(ser, si, theme_acc);
                    let mut pts = Vec::with_capacity(ser.values.len());
                    let mut vals = Vec::with_capacity(ser.values.len());
                    for (c, &raw_v) in ser.values.iter().enumerate() {
                        let cx = px + (c as f64 + 0.5) * cat_w;
                        let plot_v = if line_pct {
                            let tot = cat_totals.get(c).copied().unwrap_or(0.0);
                            let frac = if tot > 0.0 { raw_v.max(0.0) / tot } else { 0.0 };
                            prev_val[c] += frac;
                            prev_val[c]
                        } else if line_stacked {
                            prev_val[c] += raw_v;
                            prev_val[c]
                        } else {
                            raw_v
                        };
                        let cy = py + ph * (1.0 - sc.norm(plot_v));
                        pts.push((cx, cy));
                        vals.push(raw_v);
                    }
                    if !ser.no_line {
                        if model.is_3d && pts.len() >= 2 {
                            let rdx = stage_dx * 0.65;
                            let rdy = stage_dy * 0.65;
                            let mut ribbon = Vec::with_capacity(pts.len() * 2);
                            for &(x, y) in &pts {
                                ribbon.push((x, y));
                            }
                            for &(x, y) in pts.iter().rev() {
                                ribbon.push((x + rdx, y - rdy));
                            }
                            push_polygon_fill(
                                &mut cmds,
                                &ribbon,
                                shade_rgba(col, 1.15),
                                Some("chart_3d_top"),
                            );
                        }
                        let line_ops = build_curve_ops(&pts, ser.smooth.unwrap_or(true));
                        cmds.push(SceneCmd::StrokePath {
                            ops: line_ops,
                            stroke: StrokeStyle {
                                color: col,
                                width_pt: 2.25,
                                dash: Vec::new(),
                                round_cap: true,
                            },
                            tag: Some("chart_series_line".to_string()),
                        });
                    }
                    let draw_markers = ser.show_markers.unwrap_or(model.line_markers_default);
                    for (&(x, y), &v) in pts.iter().zip(&vals) {
                        if draw_markers {
                            push_rect_fill(
                                &mut cmds,
                                x - 3.0,
                                y - 3.0,
                                6.0,
                                6.0,
                                col,
                                Some("chart_marker"),
                            );
                        }
                        if model.show_data_labels {
                            let lbl_txt =
                                format_chart_number(v, model.data_label_num_fmt.as_deref());
                            let lw = measure_label(&lbl_txt, dlbl_fs, false, fonts);
                            let (lx, ly) = match model.data_label_pos {
                                DataLabelPos::Bottom => (x - lw * 0.5, y + dlbl_fs + 4.0),
                                DataLabelPos::Left => (x - lw - 6.0, y + dlbl_fs * 0.34),
                                DataLabelPos::Right => (x + 6.0, y + dlbl_fs * 0.34),
                                DataLabelPos::Center => (x - lw * 0.5, y + dlbl_fs * 0.34),
                                _ => (x - lw * 0.5, (y - 6.0).max(py + dlbl_fs)),
                            };
                            emit_data_label(
                                &mut cmds,
                                &mut label_placer,
                                lbl_txt,
                                lx,
                                ly,
                                dlbl_fs,
                                text_black,
                                fonts,
                            );
                        }
                    }
                    if !ser.error_bars.is_empty() {
                        let anchor_xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
                        analytics::emit_vertical_error_bars(
                            &mut cmds, ser, &anchor_xs, &vals, sc, py, ph, col,
                        );
                    }
                    if !ser.trendlines.is_empty() && vals.len() >= 2 {
                        let cat_xs: Vec<f64> = (1..=vals.len()).map(|i| i as f64).collect();
                        analytics::emit_series_trendlines(
                            &mut cmds,
                            &mut label_placer,
                            ser,
                            &cat_xs,
                            &vals,
                            |xv| px + (xv - 0.5) * cat_w,
                            sc,
                            px,
                            py,
                            pw,
                            ph,
                            col,
                            dlbl_fs,
                            fonts,
                        );
                    }
                }
            }
        }
    }

    // Calibrated Legend Placement
    if has_legend && !legend_items.is_empty() {
        let sw_box = (base_fs * 0.52).max(8.0);
        let draw_swatch = |cmds: &mut Vec<SceneCmd>,
                           lx: f64,
                           ly_base: f64,
                           col: Rgba,
                           is_line: bool,
                           has_marker: bool,
                           marker_idx: usize| {
            let cy = ly_base - base_fs * 0.34;
            if is_line {
                push_line(cmds, lx, cy, lx + swatch_w, cy, col, 2.0);
                if has_marker {
                    let mcx = lx + swatch_w * 0.5;
                    if marker_idx.is_multiple_of(2)
                        && matches!(model.primary_kind, ChartKind::Radar | ChartKind::Scatter)
                    {
                        push_diamond_fill(cmds, mcx, cy, 4.0, col, Some("legend_marker"));
                    } else {
                        push_rect_fill(
                            cmds,
                            mcx - 3.25,
                            cy - 3.25,
                            6.5,
                            6.5,
                            col,
                            Some("legend_marker"),
                        );
                    }
                }
            } else if has_marker {
                let mcx = lx + sw_box * 0.5;
                if marker_idx.is_multiple_of(2) {
                    push_diamond_fill(cmds, mcx, cy, 4.0, col, Some("legend_marker"));
                } else {
                    push_rect_fill(
                        cmds,
                        mcx - 3.25,
                        cy - 3.25,
                        6.5,
                        6.5,
                        col,
                        Some("legend_marker"),
                    );
                }
            } else {
                push_rect_fill(
                    cmds,
                    lx,
                    cy - sw_box * 0.5,
                    sw_box,
                    sw_box,
                    col,
                    Some("legend_swatch"),
                );
            }
        };

        match model.legend_pos {
            LegendPos::Bottom | LegendPos::Top => {
                let ly = if model.legend_pos == LegendPos::Bottom {
                    by + bh - (base_fs * 0.92).max(12.0)
                } else {
                    py - (base_fs * 1.15).max(14.0)
                };
                let gap_item = (base_fs * 0.7).max(10.0);
                let item_widths: Vec<f64> = legend_items
                    .iter()
                    .map(|(lbl, _, is_line, _, _)| {
                        let sw = if *is_line { swatch_w } else { sw_box };
                        sw + 5.0 + measure_label(lbl, base_fs, false, fonts) + gap_item
                    })
                    .collect();
                let total_w: f64 = item_widths.iter().sum::<f64>() - gap_item;
                let mut lx = bx + ((bw - total_w) * 0.5).max(12.0);
                for ((lbl, col, is_line, has_marker, marker_idx), iw) in
                    legend_items.into_iter().zip(item_widths)
                {
                    let sw = if is_line { swatch_w } else { sw_box };
                    draw_swatch(&mut cmds, lx, ly, col, is_line, has_marker, marker_idx);
                    push_label(
                        &mut cmds,
                        lbl,
                        lx + sw + 5.0,
                        ly,
                        base_fs,
                        text_black,
                        false,
                        fonts,
                    );
                    lx += iw;
                }
            }
            LegendPos::Right | LegendPos::Left | LegendPos::TopRight => {
                let lx = if model.legend_pos == LegendPos::Left {
                    bx + 10.0
                } else {
                    (px + pw + sec_axis_w + 16.0).min(bx + bw - side_legend_w + 10.0)
                };
                let row_step = (base_fs * 1.55).max(15.0);
                let mut ly = if model.legend_pos == LegendPos::TopRight {
                    py + base_fs
                } else {
                    // PresentationML vertically centers Right/Left legends within [py .. by + bh] (below title to chart bottom).
                    let cy_target = (py + by + bh) * 0.5;
                    let half_span =
                        ((legend_items.len().saturating_sub(1)) as f64) * 0.5 * row_step;
                    cy_target - half_span + base_fs * 0.34
                };
                for (lbl, col, is_line, has_marker, marker_idx) in legend_items {
                    let sw = if is_line { swatch_w } else { sw_box };
                    draw_swatch(&mut cmds, lx, ly, col, is_line, has_marker, marker_idx);
                    push_label(
                        &mut cmds,
                        lbl,
                        lx + sw + 6.0,
                        ly,
                        base_fs,
                        text_black,
                        false,
                        fonts,
                    );
                    ly += row_step;
                }
            }
            LegendPos::None => {}
        }
    }

    cmds
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_num_fmt_formatting() {
        assert_eq!(format_chart_number(0.25, Some("0%")), "25%");
        assert_eq!(format_chart_number(0.1234, Some("0.0%")), "12.3%");
        assert_eq!(format_chart_number(40.0, Some("0.0\"%\"")), "40.0%");
        assert_eq!(format_chart_number(1234567.89, Some("#,##0")), "1,234,568");
        assert_eq!(
            format_chart_number(12345.6, Some("$#,##0.00")),
            "$12,345.60"
        );
        assert_eq!(format_chart_number(8800.0, Some("[$¥-804]#,##0")), "¥8,800");
        assert_eq!(
            format_chart_number(-42.5, Some("#,##0.0;(#,##0.0)")),
            "(42.5)"
        );
        assert_eq!(format_chart_number(50.0, Some("General")), "50");
        assert_eq!(format_chart_number(12.5, None), "12.5");
    }

    #[test]
    fn test_general_ref_entities_in_chart_xml() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <c:chart>
    <c:title><c:tx><c:rich><a:p><a:r><a:t>R&amp;D &lt;2026&gt; &#x2022; Q1</a:t></a:r></a:p></c:rich></c:tx></c:title>
    <c:plotArea>
      <c:barChart>
        <c:barDir val="col"/><c:grouping val="clustered"/>
        <c:ser>
          <c:tx><c:v>A &amp; B</c:v></c:tx>
          <c:cat><c:strLit><c:pt idx="0"><c:v>Q1 &quot;North&quot;</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>63.8</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:barChart>
      <c:valAx><c:axId val="2"/><c:numFmt formatCode="0.0&quot;%&quot;"/></c:valAx>
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#;

        let model = parse_chart_xml(xml).expect("parse chart entities");
        assert_eq!(model.title.as_deref(), Some("R&D <2026> \u{2022} Q1"));
        assert_eq!(model.series[0].name, "A & B");
        assert_eq!(model.series[0].categories[0], "Q1 \"North\"");
        assert_eq!(model.axes[0].num_fmt.as_deref(), Some("0.0\"%\""));
        assert_eq!(model.legend_pos, LegendPos::None);

        let scale = build_axis_scale(0.0, 63.8, None, false);
        assert_eq!(scale.min, 0.0);
        assert_eq!(scale.max, 70.0);
        assert_eq!(scale.step, 10.0);
    }

    #[test]
    fn test_percent_stacked_column_bar_and_area() {
        let col_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
  <c:chart>
    <c:plotArea>
      <c:barChart>
        <c:barDir val="col"/><c:grouping val="percentStacked"/>
        <c:ser>
          <c:tx><c:v>S1</c:v></c:tx>
          <c:cat><c:strLit><c:pt idx="0"><c:v>Q1</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>30</c:v></c:pt></c:numLit></c:val>
        </c:ser>
        <c:ser>
          <c:tx><c:v>S2</c:v></c:tx>
          <c:cat><c:strLit><c:pt idx="0"><c:v>Q1</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>70</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:barChart>
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#;

        let model = parse_chart_xml(col_xml).expect("parse percentStacked col");
        assert_eq!(model.primary_kind, ChartKind::ColumnPercentStacked);

        let mut fonts = FontManager::new();
        let cmds = layout_chart(&model, [0.0, 0.0, 400.0, 260.0], &mut fonts);
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "0%"))
        );
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "100%"))
        );

        let bar_heights: Vec<f64> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::FillPath {
                    bbox_pt,
                    tag: Some(t),
                    ..
                } if t == "chart_col" => Some(bbox_pt[3] - bbox_pt[1]),
                _ => None,
            })
            .collect();
        assert_eq!(bar_heights.len(), 2);
        let ratio = bar_heights[0] / (bar_heights[0] + bar_heights[1]);
        assert!((ratio - 0.30).abs() < 1e-4, "expected 0.30, got {ratio}");

        let area_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
  <c:chart>
    <c:plotArea>
      <c:areaChart>
        <c:grouping val="percentStacked"/>
        <c:ser>
          <c:tx><c:v>A</c:v></c:tx>
          <c:val><c:numLit><c:pt idx="0"><c:v>25</c:v></c:pt><c:pt idx="1"><c:v>50</c:v></c:pt></c:numLit></c:val>
        </c:ser>
        <c:ser>
          <c:tx><c:v>B</c:v></c:tx>
          <c:val><c:numLit><c:pt idx="0"><c:v>75</c:v></c:pt><c:pt idx="1"><c:v>50</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:areaChart>
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#;
        let area_model = parse_chart_xml(area_xml).expect("parse percentStacked area");
        assert_eq!(area_model.primary_kind, ChartKind::AreaPercentStacked);
        let area_cmds = render_chart_to_scene(&area_model, [0.0, 0.0, 400.0, 260.0], &mut fonts);
        assert!(
            area_cmds
                .iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "100%"))
        );
    }

    #[test]
    fn test_dlbl_pos_collision_avoidance_and_dual_axis_legend() {
        let combo_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
  <c:chart>
    <c:plotArea>
      <c:barChart>
        <c:barDir val="col"/><c:grouping val="clustered"/>
        <c:dLbls>
          <c:numFmt formatCode="$#,##0"/>
          <c:dLblPos val="inEnd"/>
          <c:showVal val="1"/>
        </c:dLbls>
        <c:ser>
          <c:tx><c:v>Revenue</c:v></c:tx>
          <c:cat><c:strLit><c:pt idx="0"><c:v>Jan</c:v></c:pt><c:pt idx="1"><c:v>Feb</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>1000</c:v></c:pt><c:pt idx="1"><c:v>1000</c:v></c:pt></c:numLit></c:val>
        </c:ser>
        <c:ser>
          <c:tx><c:v>Cost</c:v></c:tx>
          <c:val><c:numLit><c:pt idx="0"><c:v>1000</c:v></c:pt><c:pt idx="1"><c:v>1000</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:barChart>
      <c:lineChart>
        <c:ser>
          <c:tx><c:v>Margin</c:v></c:tx>
          <c:val><c:numLit><c:pt idx="0"><c:v>0.25</c:v></c:pt><c:pt idx="1"><c:v>0.40</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:lineChart>
      <c:valAx><c:axId val="1"/><c:numFmt formatCode="$#,##0"/></c:valAx>
      <c:valAx><c:axId val="2"/><c:numFmt formatCode="0%"/></c:valAx>
    </c:plotArea>
    <c:legend><c:legendPos val="r"/></c:legend>
  </c:chart>
</c:chartSpace>"#;

        let model = parse_chart_xml(combo_xml).expect("parse combo");
        assert_eq!(model.data_label_pos, DataLabelPos::InsideEnd);
        assert_eq!(model.data_label_num_fmt.as_deref(), Some("$#,##0"));
        assert_eq!(model.legend_pos, LegendPos::Right);

        let mut fonts = FontManager::new();
        let cmds = render_chart_to_scene(&model, [0.0, 0.0, 420.0, 260.0], &mut fonts);

        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "$1,000"))
        );
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text.ends_with('%')))
        );

        let max_sec_tick_right = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::DrawText(t) if t.text.ends_with('%') && t.size_pt > 8.0 => {
                    Some(t.x_pt + t.width_pt)
                }
                _ => None,
            })
            .fold(0.0_f64, f64::max);
        let legend_x = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::DrawText(t) if t.text == "Revenue" => Some(t.x_pt),
                _ => None,
            })
            .next()
            .expect("legend Revenue");
        assert!(
            legend_x > max_sec_tick_right,
            "Right legend ({legend_x}) must not overlap secondary axis ticks ({max_sec_tick_right})"
        );

        let dlbl_boxes: Vec<[f64; 4]> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::DrawText(t) if (t.size_pt - 7.5).abs() < 1e-4 => Some([
                    t.x_pt,
                    t.y_baseline_pt - t.size_pt,
                    t.x_pt + t.width_pt,
                    t.y_baseline_pt,
                ]),
                _ => None,
            })
            .collect();
        assert!(!dlbl_boxes.is_empty());
        for i in 0..dlbl_boxes.len() {
            for j in (i + 1)..dlbl_boxes.len() {
                let a = dlbl_boxes[i];
                let b = dlbl_boxes[j];
                let overlaps = a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1];
                assert!(
                    !overlaps,
                    "data labels {i} ({a:?}) and {j} ({b:?}) overlapped!"
                );
            }
        }
    }

    #[test]
    fn test_scatter_no_line_radar_marker_override_and_smooth_default() {
        let scatter_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <c:chart>
    <c:plotArea>
      <c:scatterChart>
        <c:scatterStyle val="lineMarker"/>
        <c:ser>
          <c:tx><c:v>Pts</c:v></c:tx>
          <c:spPr><a:ln w="47625"><a:noFill/></a:ln></c:spPr>
          <c:xVal><c:numLit><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>7</c:v></c:pt></c:numLit></c:xVal>
          <c:yVal><c:numLit><c:pt idx="0"><c:v>2</c:v></c:pt><c:pt idx="1"><c:v>6</c:v></c:pt></c:numLit></c:yVal>
        </c:ser>
      </c:scatterChart>
      <c:valAx><c:axId val="1"/><c:axPos val="b"/></c:valAx>
      <c:valAx><c:axId val="2"/><c:axPos val="l"/></c:valAx>
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#;
        let sm = parse_chart_xml(scatter_xml).expect("parse scatter");
        assert!(sm.series[0].no_line);
        let mut fonts = FontManager::new();
        let scmds = render_chart_to_scene(&sm, [0.0, 0.0, 400.0, 260.0], &mut fonts);
        assert!(
            !scmds.iter().any(
                |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "scatter_line")
            ),
            "scatter series with <a:ln><a:noFill/></a:ln> must not stroke connecting lines"
        );
        assert!(
            scmds
                .iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "8")),
            "scatter X-axis hitting exact tick 7 should add headroom to 8"
        );

        let radar_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
  <c:chart>
    <c:plotArea>
      <c:radarChart>
        <c:radarStyle val="marker"/>
        <c:ser>
          <c:marker><c:symbol val="none"/></c:marker>
          <c:cat><c:strLit><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt><c:pt idx="2"><c:v>C</c:v></c:pt><c:pt idx="3"><c:v>D</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>40</c:v></c:pt><c:pt idx="1"><c:v>25</c:v></c:pt><c:pt idx="2"><c:v>20</c:v></c:pt><c:pt idx="3"><c:v>15</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:radarChart>
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#;
        let rm = parse_chart_xml(radar_xml).expect("parse radar");
        let rcmds = render_chart_to_scene(&rm, [0.0, 0.0, 400.0, 300.0], &mut fonts);
        assert!(
            !rcmds.iter().any(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "radar_marker")
            ),
            "radar series with <c:symbol val=\"none\"/> must suppress markers"
        );
        let ring_count = rcmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "radar_grid"))
            .count();
        assert_eq!(ring_count, 4, "max=40 radar should pick 4 rings (step 10)");
    }

    #[test]
    fn test_value_axis_estimate_zero_snap_minor_promotion_and_rounding() {
        // 1/6 zero-snap rule: spread > max/6 snaps min to 0.0; tightly clustered high values zoom in
        let (lo1, hi1) = estimate_max_min(20.0, 100.0, true, false);
        assert_eq!(lo1, 0.0);
        assert!((hi1 - 104.0).abs() < 1e-6);

        let (lo2, _hi2) = estimate_max_min(90.0, 100.0, false, false);
        assert!(
            (lo2 - 85.0).abs() < 1e-6,
            "tight positive cluster [90..100] should zoom min to 85, got {lo2}"
        );

        // Negative mirror
        let (_lo3, hi3) = estimate_max_min(-100.0, -90.0, false, false);
        assert!(
            (hi3 - (-85.0)).abs() < 1e-6,
            "tight negative cluster [-100..-90] should zoom max to -85, got {hi3}"
        );

        // roundMajorUnit snaps strictly to {1, 2, 5, 10} * 10^k
        assert_eq!(round_major_unit(1.0), 1.0);
        assert_eq!(round_major_unit(1.2), 2.0);
        assert_eq!(round_major_unit(3.4), 5.0);
        assert_eq!(round_major_unit(6.1), 10.0);
        assert_eq!(round_major_unit(0.15), 0.2);

        // roundToNextScale respects 1e-7 epsilon tolerance
        assert_eq!(round_to_next_scale(20.0 + 1e-9, 10.0, 0.0, false), 20.0);
        assert_eq!(round_to_next_scale(20.1, 10.0, 0.0, false), 30.0);
        assert_eq!(round_to_next_scale(29.9, 10.0, 0.0, true), 20.0);

        // Explicit minorUnit > majorUnit promotes majorUnit
        let ax = ChartAxis {
            id: "1".to_string(),
            is_value: true,
            min: None,
            max: None,
            major_unit: Some(5.0),
            minor_unit: Some(10.0),
            pos: "l".to_string(),
            num_fmt: None,
            title: None,
            has_major_gridlines: true,
            has_minor_gridlines: true,
            log_base: None,
            reversed: false,
            deleted: false,
        };
        let sc = build_axis_scale(0.0, 40.0, Some(&ax), false);
        assert_eq!(sc.step, 10.0);
    }

    #[test]
    fn test_chart_style18_gradient_and_gridline_pixel_snap() {
        // Office Chart Style 18 gradient boosts saturation/luminance relative to base accent
        let (top, bot) = style18_gradient_colors(Rgba::rgb(0xC0, 0x50, 0x4D));
        assert!(top.r > 240 && top.g > 130 && bot.r > 200);
        assert!(top.g > bot.g);

        // Even-pixel gridline width (1.5 pt = 2 px @ 96 DPI) snaps to integer 0.75 pt grid
        let s2 = snap_axis_pt(92.1, 1.5);
        assert!((s2 - 92.25).abs() < 1e-6, "got {s2}");
        // Odd-pixel gridline width (0.75 pt = 1 px @ 96 DPI) snaps to half-pixel (k+0.5)*0.75
        let s1 = snap_axis_pt(92.1, 0.75);
        assert!((s1 - 91.875).abs() < 1e-6, "got {s1}");
    }

    #[test]
    fn test_narrow_bar_chart_and_tiny_bounds_no_panic() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
  <c:chart>
    <c:plotArea>
      <c:barChart>
        <c:barDir val="bar"/><c:grouping val="clustered"/>
        <c:dLbls><c:showVal val="1"/></c:dLbls>
        <c:ser>
          <c:tx><c:v>Series A</c:v></c:tx>
          <c:cat><c:strLit><c:pt idx="0"><c:v>Category 1</c:v></c:pt><c:pt idx="1"><c:v>Category 2</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>42</c:v></c:pt><c:pt idx="1"><c:v>88</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:barChart>
      <c:valAx><c:axId val="1"/><c:axPos val="b"/></c:valAx>
      <c:valAx><c:axId val="2"/><c:axPos val="r"/></c:valAx>
    </c:plotArea>
    <c:legend><c:legendPos val="r"/></c:legend>
  </c:chart>
</c:chartSpace>"#;
        let model = parse_chart_xml(xml).expect("parse narrow bar chart");
        let mut fonts = FontManager::new();
        // Narrow bounds where bw * 0.30 < 58.0 and bw * 0.32 < 38.0 previously panicked in f64::clamp
        for bounds in [
            [0.0, 0.0, 60.0, 40.0],
            [0.0, 0.0, 100.0, 18.0],
            [0.0, 0.0, 12.0, 12.0],
        ] {
            let cmds = render_chart_to_scene(&model, bounds, &mut fonts);
            assert!(
                !cmds.is_empty(),
                "narrow chart bounds {bounds:?} should render without panicking"
            );
        }
    }

    #[test]
    fn test_pie_dpt_colors_first_slice_ang_and_chart_space_blip_fill() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
              xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <c:chart>
    <c:plotArea>
      <c:pieChart>
        <c:varyColors val="1"/>
        <c:firstSliceAng val="90"/>
        <c:ser>
          <c:dPt><c:idx val="0"/><c:spPr><a:solidFill><a:srgbClr val="333399"/></a:solidFill></c:spPr></c:dPt>
          <c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:srgbClr val="CC9933"/></a:solidFill></c:spPr></c:dPt>
          <c:cat><c:strLit><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>60</c:v></c:pt><c:pt idx="1"><c:v>40</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:pieChart>
    </c:plotArea>
  </c:chart>
  <c:spPr>
    <a:blipFill><a:blip r:embed="rIdBgPic"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>
    <a:ln w="25400"><a:solidFill><a:srgbClr val="1F4E79"/></a:solidFill></a:ln>
  </c:spPr>
</c:chartSpace>"#;
        let model = parse_chart_xml(xml).expect("parse pie + blipFill");
        assert!((model.first_slice_ang_deg - 90.0).abs() < 1e-6);
        assert_eq!(model.bg_image_rid.as_deref(), Some("rIdBgPic"));
        assert_eq!(model.chart_border_color, Some(Rgba::rgb(0x1F, 0x4E, 0x79)));
        assert_eq!(
            model.series[0].point_colors.get(&0),
            Some(&Rgba::rgb(0x33, 0x33, 0x99))
        );
        assert_eq!(
            model.series[0].point_colors.get(&1),
            Some(&Rgba::rgb(0xCC, 0x99, 0x33))
        );

        let mut fonts = FontManager::new();
        let opts = ChartRenderOptions {
            transparent_bg: true,
            ..ChartRenderOptions::default()
        };
        let cmds =
            render_chart_to_scene_with_options(&model, [0.0, 0.0, 300.0, 200.0], &opts, &mut fonts);
        // transparent_bg skips opaque white chart_bg while keeping chart_border
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_bg"))
        );
        assert!(cmds.iter().any(
            |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "chart_border")
        ));
        // Pie slices must use exact dPt colors
        assert!(cmds.iter().any(|c| matches!(c, SceneCmd::FillPath { fill: FillStyle::Solid(col), tag: Some(t), .. } if t == "chart_slice" && *col == Rgba::rgb(0x33, 0x33, 0x99))));
        assert!(cmds.iter().any(|c| matches!(c, SceneCmd::FillPath { fill: FillStyle::Solid(col), tag: Some(t), .. } if t == "chart_slice" && *col == Rgba::rgb(0xCC, 0x99, 0x33))));
    }

    #[test]
    fn test_trendlines_and_error_bars_parse_and_render() {
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <c:chart>
            <c:plotArea>
              <c:scatterChart>
                <c:ser>
                  <c:tx><c:v>Lab</c:v></c:tx>
                  <c:xVal><c:numLit>
                    <c:pt idx="0"><c:v>1</c:v></c:pt>
                    <c:pt idx="1"><c:v>2</c:v></c:pt>
                    <c:pt idx="2"><c:v>3</c:v></c:pt>
                    <c:pt idx="3"><c:v>4</c:v></c:pt>
                  </c:numLit></c:xVal>
                  <c:yVal><c:numLit>
                    <c:pt idx="0"><c:v>3</c:v></c:pt>
                    <c:pt idx="1"><c:v>5</c:v></c:pt>
                    <c:pt idx="2"><c:v>7</c:v></c:pt>
                    <c:pt idx="3"><c:v>9</c:v></c:pt>
                  </c:numLit></c:yVal>
                  <c:trendline>
                    <c:trendlineType val="linear"/>
                    <c:dispEq val="1"/>
                    <c:dispRSqr val="1"/>
                    <c:spPr><a:ln w="19050"><a:solidFill><a:srgbClr val="DC2626"/></a:solidFill></a:ln></c:spPr>
                  </c:trendline>
                  <c:trendline>
                    <c:trendlineType val="poly"/>
                    <c:order val="2"/>
                  </c:trendline>
                  <c:errBars>
                    <c:errDir val="y"/>
                    <c:errBarType val="both"/>
                    <c:errValType val="cust"/>
                    <c:plus><c:numLit><c:pt idx="0"><c:v>0.5</c:v></c:pt><c:pt idx="1"><c:v>0.8</c:v></c:pt><c:pt idx="2"><c:v>0.6</c:v></c:pt><c:pt idx="3"><c:v>0.7</c:v></c:pt></c:numLit></c:plus>
                    <c:minus><c:numLit><c:pt idx="0"><c:v>0.4</c:v></c:pt><c:pt idx="1"><c:v>0.5</c:v></c:pt><c:pt idx="2"><c:v>0.5</c:v></c:pt><c:pt idx="3"><c:v>0.6</c:v></c:pt></c:numLit></c:minus>
                  </c:errBars>
                  <c:errBars>
                    <c:errDir val="x"/>
                    <c:errBarType val="both"/>
                    <c:errValType val="fixedVal"/>
                    <c:val val="0.25"/>
                  </c:errBars>
                </c:ser>
              </c:scatterChart>
              <c:valAx><c:axId val="1"/><c:axPos val="b"/></c:valAx>
              <c:valAx><c:axId val="2"/><c:axPos val="l"/></c:valAx>
            </c:plotArea>
          </c:chart>
        </c:chartSpace>"#;

        let model = parse_chart_xml(xml).expect("parse trendline & errBars");
        assert_eq!(model.series[0].trendlines.len(), 2);
        assert_eq!(model.series[0].trendlines[0].kind, TrendlineKind::Linear);
        assert!(model.series[0].trendlines[0].disp_eq && model.series[0].trendlines[0].disp_r_sqr);
        assert_eq!(
            model.series[0].trendlines[1].kind,
            TrendlineKind::Polynomial
        );
        assert_eq!(model.series[0].error_bars.len(), 2);
        assert_eq!(model.series[0].error_bars[0].plus, vec![0.5, 0.8, 0.6, 0.7]);

        let mut fonts = FontManager::new();
        let cmds = render_chart_to_scene(&model, [0.0, 0.0, 400.0, 260.0], &mut fonts);
        let trend_strokes = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "chart_trendline"))
            .count();
        let err_strokes = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "chart_error_bar"))
            .count();
        let has_eq_label = cmds.iter().any(|c| {
            matches!(c, SceneCmd::DrawText(t) if t.text.contains("y = 2.00x + 1.00") && t.text.contains("R² = 1.0000"))
        });
        assert_eq!(trend_strokes, 2, "linear + poly trendlines must render");
        assert_eq!(
            err_strokes, 8,
            "4 Y error bars + 4 X error bars must render"
        );
        assert!(
            has_eq_label,
            "exact linear equation & R²=1.0000 label must render"
        );
    }

    #[test]
    fn test_3d_bar_pie_area_charts_parse_and_render() {
        // 1. 3D Clustered Column (`bar3DChart` + `view3D`)
        let bar3d_xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart>
            <c:view3D>
              <c:rotX val="20"/>
              <c:rotY val="25"/>
              <c:depthPercent val="120"/>
            </c:view3D>
            <c:plotArea>
              <c:bar3DChart>
                <c:barDir val="col"/>
                <c:grouping val="clustered"/>
                <c:ser>
                  <c:tx><c:v>Q1</c:v></c:tx>
                  <c:cat><c:strLit><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strLit></c:cat>
                  <c:val><c:numLit><c:pt idx="0"><c:v>40</c:v></c:pt><c:pt idx="1"><c:v>75</c:v></c:pt></c:numLit></c:val>
                </c:ser>
              </c:bar3DChart>
            </c:plotArea>
          </c:chart>
        </c:chartSpace>"#;
        let bar_model = parse_chart_xml(bar3d_xml).expect("parse bar3DChart");
        assert!(bar_model.is_3d);
        assert_eq!(bar_model.rot_x, Some(20));
        assert_eq!(bar_model.rot_y, Some(25));
        assert_eq!(bar_model.depth_pct, Some(120));
        let mut fonts = FontManager::new();
        let bar_cmds = render_chart_to_scene(&bar_model, [0.0, 0.0, 360.0, 240.0], &mut fonts);
        assert!(
            bar_cmds.iter().any(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_3d_wall")
            )
        );
        assert!(bar_cmds.iter().any(
            |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_3d_floor")
        ));
        let top_faces = bar_cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_3d_top"))
            .count();
        let side_faces = bar_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_3d_side"),
            )
            .count();
        assert_eq!(top_faces, 2, "each 3D column must emit a top face");
        assert_eq!(side_faces, 2, "each 3D column must emit a side face");

        // 2. 3D Pie (`pie3DChart`)
        let pie3d_xml =
            br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart>
            <c:view3D><c:rotX val="30"/></c:view3D>
            <c:plotArea>
              <c:pie3DChart>
                <c:ser>
                  <c:val><c:numLit>
                    <c:pt idx="0"><c:v>30</c:v></c:pt>
                    <c:pt idx="1"><c:v>45</c:v></c:pt>
                    <c:pt idx="2"><c:v>25</c:v></c:pt>
                  </c:numLit></c:val>
                </c:ser>
              </c:pie3DChart>
            </c:plotArea>
          </c:chart>
        </c:chartSpace>"#;
        let pie_model = parse_chart_xml(pie3d_xml).expect("parse pie3DChart");
        assert!(pie_model.is_3d);
        assert_eq!(pie_model.rot_x, Some(30));
        let pie_cmds = render_chart_to_scene(&pie_model, [0.0, 0.0, 320.0, 220.0], &mut fonts);
        let skirts = pie_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_3d_skirt"),
            )
            .count();
        assert!(
            skirts >= 1,
            "3D pie must emit front-facing cylindrical skirt"
        );

        // 3. 3D Area (`area3DChart`)
        let area3d_xml =
            br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart>
            <c:plotArea>
              <c:area3DChart>
                <c:ser>
                  <c:val><c:numLit>
                    <c:pt idx="0"><c:v>10</c:v></c:pt>
                    <c:pt idx="1"><c:v>35</c:v></c:pt>
                    <c:pt idx="2"><c:v>25</c:v></c:pt>
                  </c:numLit></c:val>
                </c:ser>
              </c:area3DChart>
            </c:plotArea>
          </c:chart>
        </c:chartSpace>"#;
        let area_model = parse_chart_xml(area3d_xml).expect("parse area3DChart");
        assert!(area_model.is_3d);
        let area_cmds = render_chart_to_scene(&area_model, [0.0, 0.0, 360.0, 220.0], &mut fonts);
        assert!(
            area_cmds.iter().any(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_3d_top")
            )
        );
        assert!(
            area_cmds.iter().any(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_3d_side")
            )
        );
    }

    #[test]
    fn test_bubble_chart_parse_and_render() {
        let mut fonts = FontManager::new_empty();
        let bubble_xml =
            br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart>
            <c:plotArea>
              <c:bubbleChart>
                <c:bubbleScale val="120"/>
                <c:ser>
                  <c:idx val="0"/>
                  <c:tx><c:v>Portfolio</c:v></c:tx>
                  <c:xVal><c:numLit>
                    <c:pt idx="0"><c:v>10</c:v></c:pt>
                    <c:pt idx="1"><c:v>25</c:v></c:pt>
                    <c:pt idx="2"><c:v>40</c:v></c:pt>
                  </c:numLit></c:xVal>
                  <c:yVal><c:numLit>
                    <c:pt idx="0"><c:v>15</c:v></c:pt>
                    <c:pt idx="1"><c:v>35</c:v></c:pt>
                    <c:pt idx="2"><c:v>20</c:v></c:pt>
                  </c:numLit></c:yVal>
                  <c:bubbleSize><c:numLit>
                    <c:pt idx="0"><c:v>10</c:v></c:pt>
                    <c:pt idx="1"><c:v>40</c:v></c:pt>
                    <c:pt idx="2"><c:v>90</c:v></c:pt>
                  </c:numLit></c:bubbleSize>
                </c:ser>
              </c:bubbleChart>
            </c:plotArea>
          </c:chart>
        </c:chartSpace>"#;
        let model = parse_chart_xml(bubble_xml).expect("parse bubbleChart");
        assert_eq!(model.primary_kind, ChartKind::Bubble);
        assert_eq!(model.bubble_scale_pct, Some(120.0));
        assert_eq!(model.series.len(), 1);
        assert_eq!(model.series[0].bubble_sizes, vec![10.0, 40.0, 90.0]);

        let cmds = render_chart_to_scene(&model, [0.0, 0.0, 360.0, 240.0], &mut fonts);
        let bubble_radii: Vec<f64> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::FillPath {
                    bbox_pt,
                    tag: Some(t),
                    ..
                } if t == "chart_bubble" => Some((bbox_pt[2] - bbox_pt[0]) * 0.5),
                _ => None,
            })
            .collect();
        assert_eq!(bubble_radii.len(), 3, "must render 3 bubbles");
        // Area-proportional scaling: sizes 10, 40, 90 -> radii ratio 1 : 2 : 3
        assert!(
            bubble_radii[0] < bubble_radii[1] && bubble_radii[1] < bubble_radii[2],
            "bubble radii must increase monotonically with size: {bubble_radii:?}"
        );
        let ratio_2_0 = bubble_radii[2] / bubble_radii[0];
        assert!(
            (ratio_2_0 - 3.0).abs() < 0.05,
            "sqrt(90/10) = 3.0 area-proportional radius ratio, got {ratio_2_0}"
        );
    }

    #[test]
    fn test_stock_and_surface_charts_parse_and_render() {
        let mut fonts = FontManager::new_empty();

        // 1. OHLC Stock Chart (`stockChart` with 4 series: Open, High, Low, Close)
        let stock_xml =
            br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart>
            <c:plotArea>
              <c:stockChart>
                <c:ser><c:tx><c:v>Open</c:v></c:tx><c:cat><c:strLit><c:pt idx="0"><c:v>Mon</c:v></c:pt><c:pt idx="1"><c:v>Tue</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:pt idx="0"><c:v>100</c:v></c:pt><c:pt idx="1"><c:v>112</c:v></c:pt></c:numLit></c:val></c:ser>
                <c:ser><c:tx><c:v>High</c:v></c:tx><c:val><c:numLit><c:pt idx="0"><c:v>118</c:v></c:pt><c:pt idx="1"><c:v>115</c:v></c:pt></c:numLit></c:val></c:ser>
                <c:ser><c:tx><c:v>Low</c:v></c:tx><c:val><c:numLit><c:pt idx="0"><c:v>95</c:v></c:pt><c:pt idx="1"><c:v>102</c:v></c:pt></c:numLit></c:val></c:ser>
                <c:ser><c:tx><c:v>Close</c:v></c:tx><c:val><c:numLit><c:pt idx="0"><c:v>112</c:v></c:pt><c:pt idx="1"><c:v>105</c:v></c:pt></c:numLit></c:val></c:ser>
              </c:stockChart>
            </c:plotArea>
          </c:chart>
        </c:chartSpace>"#;
        let stock_model = parse_chart_xml(stock_xml).expect("parse stockChart");
        assert_eq!(stock_model.primary_kind, ChartKind::Stock);
        let stock_cmds = render_chart_to_scene(&stock_model, [0.0, 0.0, 360.0, 220.0], &mut fonts);
        let stems = stock_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "chart_stock_stem"),
            )
            .count();
        let bodies = stock_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_stock_body"),
            )
            .count();
        assert_eq!(stems, 2, "must emit 2 High-Low stems");
        assert_eq!(bodies, 2, "must emit 2 OHLC candlestick bodies");

        // 2. 3D Surface Chart (`surface3DChart`)
        let surface_xml =
            br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart>
            <c:plotArea>
              <c:surface3DChart>
                <c:ser><c:tx><c:v>R1</c:v></c:tx><c:val><c:numLit><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>25</c:v></c:pt><c:pt idx="2"><c:v>15</c:v></c:pt></c:numLit></c:val></c:ser>
                <c:ser><c:tx><c:v>R2</c:v></c:tx><c:val><c:numLit><c:pt idx="0"><c:v>20</c:v></c:pt><c:pt idx="1"><c:v>50</c:v></c:pt><c:pt idx="2"><c:v>30</c:v></c:pt></c:numLit></c:val></c:ser>
                <c:ser><c:tx><c:v>R3</c:v></c:tx><c:val><c:numLit><c:pt idx="0"><c:v>12</c:v></c:pt><c:pt idx="1"><c:v>28</c:v></c:pt><c:pt idx="2"><c:v>18</c:v></c:pt></c:numLit></c:val></c:ser>
              </c:surface3DChart>
            </c:plotArea>
          </c:chart>
        </c:chartSpace>"#;
        let surface_model = parse_chart_xml(surface_xml).expect("parse surface3DChart");
        assert_eq!(surface_model.primary_kind, ChartKind::Surface);
        assert!(surface_model.is_3d);
        let surface_cmds =
            render_chart_to_scene(&surface_model, [0.0, 0.0, 360.0, 240.0], &mut fonts);
        let cells = surface_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chart_surface_cell"),
            )
            .count();
        assert_eq!(
            cells, 4,
            "3x3 elevation grid must emit 2x2=4 surface mesh quads"
        );
    }

    #[test]
    fn regression_codex_p0_tiny_bubble_no_panic_and_huge_pt_idx_bounded() {
        let bubble_xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart><c:plotArea><c:bubbleChart><c:ser>
            <c:xVal><c:numLit><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="99999999"><c:v>2</c:v></c:pt></c:numLit></c:xVal>
            <c:yVal><c:numLit><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:yVal>
            <c:bubbleSize><c:numLit><c:pt idx="0"><c:v>10</c:v></c:pt></c:numLit></c:bubbleSize>
          </c:ser></c:bubbleChart></c:plotArea></c:chart>
        </c:chartSpace>"#;
        let model = parse_chart_xml(bubble_xml).expect("parse bounded bubble chart");
        assert!(
            model.series[0].x_values.len() <= 1,
            "pt idx exceeding 50,000 cap must be ignored without huge allocation"
        );
        let mut fonts = oxpage_font::FontManager::new_empty();
        // Tiny bounds (20x20pt) must never panic in f64::clamp!
        let _cmds = render_chart_to_scene(&model, [0.0, 0.0, 20.0, 20.0], &mut fonts);
    }
}
