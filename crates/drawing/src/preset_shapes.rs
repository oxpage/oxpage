//! Complete ECMA-376 DrawingML Guide Formula Evaluator and all 187 standard `ST_ShapeType`
//! preset shape geometries (`a:prstGeom` + `a:avLst`) plus `a:custGeom` formula evaluation.

use oxpage_model::{PathOp, rect_path_ops};
use std::collections::HashMap;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

/// Cubic Bezier circular arc approximation constant: 4/3 * (sqrt(2) - 1).
const KAPPA: f64 = 0.5522847498307936;

/// All 187 standard ECMA-376 Part 1 §20.1.10.56 `ST_ShapeType` preset names.
pub const ALL_187_PRESET_SHAPES: &[&str] = &[
    // Lines & basic polygons (1..=25)
    "line",
    "lineInv",
    "triangle",
    "rtTriangle",
    "rect",
    "diamond",
    "parallelogram",
    "trapezoid",
    "nonIsoscelesTrapezoid",
    "pentagon",
    "hexagon",
    "heptagon",
    "octagon",
    "decagon",
    "dodecagon",
    "star4",
    "star5",
    "star6",
    "star7",
    "star8",
    "star10",
    "star12",
    "star16",
    "star24",
    "star32",
    // Rectangles & corners (26..=35)
    "roundRect",
    "round1Rect",
    "round2SameRect",
    "round2DiagRect",
    "snipRoundRect",
    "snip1Rect",
    "snip2SameRect",
    "snip2DiagRect",
    "plaque",
    "ellipse",
    // Basic geometric shapes (36..=43)
    "teardrop",
    "homePlate",
    "chevron",
    "pieWedge",
    "pie",
    "blockArc",
    "donut",
    "noSmoking",
    // Block arrows (44..=72)
    "rightArrow",
    "leftArrow",
    "upArrow",
    "downArrow",
    "stripedRightArrow",
    "notchedRightArrow",
    "bentUpArrow",
    "leftRightArrow",
    "upDownArrow",
    "leftUpArrow",
    "leftRightUpArrow",
    "quadArrow",
    "leftArrowCallout",
    "rightArrowCallout",
    "upArrowCallout",
    "downArrowCallout",
    "leftRightArrowCallout",
    "upDownArrowCallout",
    "quadArrowCallout",
    "bentArrow",
    "uturnArrow",
    "circularArrow",
    "leftCircularArrow",
    "leftRightCircularArrow",
    "curvedRightArrow",
    "curvedLeftArrow",
    "curvedUpArrow",
    "curvedDownArrow",
    "swooshArrow",
    // 3D, symbols, frames & arcs (73..=95)
    "cube",
    "can",
    "lightningBolt",
    "heart",
    "sun",
    "moon",
    "smileyFace",
    "irregularSeal1",
    "irregularSeal2",
    "foldedCorner",
    "bevel",
    "frame",
    "halfFrame",
    "corner",
    "diagStripe",
    "chord",
    "arc",
    "leftBracket",
    "rightBracket",
    "leftBrace",
    "rightBrace",
    "bracketPair",
    "bracePair",
    // Connectors (96..=104)
    "straightConnector1",
    "bentConnector2",
    "bentConnector3",
    "bentConnector4",
    "bentConnector5",
    "curvedConnector2",
    "curvedConnector3",
    "curvedConnector4",
    "curvedConnector5",
    // Callouts (105..=120)
    "callout1",
    "callout2",
    "callout3",
    "accentCallout1",
    "accentCallout2",
    "accentCallout3",
    "borderCallout1",
    "borderCallout2",
    "borderCallout3",
    "accentBorderCallout1",
    "accentBorderCallout2",
    "accentBorderCallout3",
    "wedgeRectCallout",
    "wedgeRoundRectCallout",
    "wedgeEllipseCallout",
    "cloudCallout",
    // Cloud, ribbons, scrolls, waves & plus (121..=131)
    "cloud",
    "ribbon",
    "ribbon2",
    "ellipseRibbon",
    "ellipseRibbon2",
    "leftRightRibbon",
    "verticalScroll",
    "horizontalScroll",
    "wave",
    "doubleWave",
    "plus",
    // Flowcharts (132..=160)
    "flowChartProcess",
    "flowChartDecision",
    "flowChartInputOutput",
    "flowChartPredefinedProcess",
    "flowChartInternalStorage",
    "flowChartDocument",
    "flowChartMultidocument",
    "flowChartTerminator",
    "flowChartPreparation",
    "flowChartManualInput",
    "flowChartManualOperation",
    "flowChartConnector",
    "flowChartPunchedCard",
    "flowChartPunchedTape",
    "flowChartSummingJunction",
    "flowChartOr",
    "flowChartCollate",
    "flowChartSort",
    "flowChartExtract",
    "flowChartMerge",
    "flowChartOfflineStorage",
    "flowChartOnlineStorage",
    "flowChartMagneticTape",
    "flowChartMagneticDisk",
    "flowChartMagneticDrum",
    "flowChartDisplay",
    "flowChartDelay",
    "flowChartAlternateProcess",
    "flowChartOffpageConnector",
    // Action buttons (161..=172)
    "actionButtonBlank",
    "actionButtonHome",
    "actionButtonHelp",
    "actionButtonInformation",
    "actionButtonForwardNext",
    "actionButtonBackPrevious",
    "actionButtonEnd",
    "actionButtonBeginning",
    "actionButtonReturn",
    "actionButtonDocument",
    "actionButtonSound",
    "actionButtonMovie",
    // Gears, funnel, math & misc tabs/charts (173..=187)
    "gear6",
    "gear9",
    "funnel",
    "mathPlus",
    "mathMinus",
    "mathMultiply",
    "mathDivide",
    "mathEqual",
    "mathNotEqual",
    "cornerTabs",
    "squareTabs",
    "plaqueTabs",
    "chartX",
    "chartStar",
    "chartPlus",
];

// ---------------------------------------------------------------------------
// DrawingML Guide Formula Evaluator (ECMA-376 Part 1 §20.1.9.11)
// ---------------------------------------------------------------------------

/// Evaluation environment for DrawingML geometry guide formulas (`a:avLst` + `a:gdLst`).
#[derive(Debug, Clone)]
pub struct GuideEnv {
    vars: HashMap<String, f64>,
}

impl GuideEnv {
    /// Initialize with all standard DrawingML built-in guides for a box of size `(w, h)`.
    pub fn new(w: f64, h: f64) -> Self {
        let mut vars = HashMap::with_capacity(48);
        let ls = w.max(h);
        let ss = w.min(h);
        vars.insert("w".to_string(), w);
        vars.insert("h".to_string(), h);
        vars.insert("l".to_string(), 0.0);
        vars.insert("t".to_string(), 0.0);
        vars.insert("r".to_string(), w);
        vars.insert("b".to_string(), h);
        vars.insert("hc".to_string(), w * 0.5);
        vars.insert("vc".to_string(), h * 0.5);
        vars.insert("wd2".to_string(), w / 2.0);
        vars.insert("hd2".to_string(), h / 2.0);
        vars.insert("wd3".to_string(), w / 3.0);
        vars.insert("hd3".to_string(), h / 3.0);
        vars.insert("wd4".to_string(), w / 4.0);
        vars.insert("hd4".to_string(), h / 4.0);
        vars.insert("wd5".to_string(), w / 5.0);
        vars.insert("hd5".to_string(), h / 5.0);
        vars.insert("wd6".to_string(), w / 6.0);
        vars.insert("hd6".to_string(), h / 6.0);
        vars.insert("wd8".to_string(), w / 8.0);
        vars.insert("hd8".to_string(), h / 8.0);
        vars.insert("wd10".to_string(), w / 10.0);
        vars.insert("hd10".to_string(), h / 10.0);
        vars.insert("wd12".to_string(), w / 12.0);
        vars.insert("hd12".to_string(), h / 12.0);
        vars.insert("wd32".to_string(), w / 32.0);
        vars.insert("hd32".to_string(), h / 32.0);
        vars.insert("ls".to_string(), ls);
        vars.insert("ss".to_string(), ss);
        vars.insert("ssd2".to_string(), ss / 2.0);
        vars.insert("ssd4".to_string(), ss / 4.0);
        vars.insert("ssd6".to_string(), ss / 6.0);
        vars.insert("ssd8".to_string(), ss / 8.0);
        vars.insert("ssd16".to_string(), ss / 16.0);
        vars.insert("ssd32".to_string(), ss / 32.0);
        // Angular built-in constants in 1/60000 degree units
        vars.insert("cd2".to_string(), 10_800_000.0);
        vars.insert("cd4".to_string(), 5_400_000.0);
        vars.insert("cd8".to_string(), 2_700_000.0);
        vars.insert("3cd4".to_string(), 16_200_000.0);
        vars.insert("3cd8".to_string(), 8_100_000.0);
        vars.insert("5cd8".to_string(), 13_500_000.0);
        vars.insert("7cd8".to_string(), 18_900_000.0);
        Self { vars }
    }

    pub fn set(&mut self, name: impl Into<String>, value: f64) {
        self.vars.insert(name.into(), value);
    }

    pub fn get(&self, name: &str) -> Option<f64> {
        self.vars.get(name).copied()
    }

    /// Resolve either a numeric literal or a guide variable reference.
    pub fn resolve(&self, token: &str) -> f64 {
        let t = token.trim();
        if let Some(&v) = self.vars.get(t) {
            return v;
        }
        t.parse::<f64>().unwrap_or(0.0)
    }

    /// Evaluate a DrawingML guide formula string (e.g. `"*/ w adj 100000"`) and store under `name`.
    pub fn eval_formula(&mut self, name: &str, fmla: &str) -> f64 {
        let mut parts = fmla.split_whitespace();
        let Some(op) = parts.next() else {
            self.vars.insert(name.to_string(), 0.0);
            return 0.0;
        };
        let a = parts.next().map(|s| self.resolve(s)).unwrap_or(0.0);
        let b = parts.next().map(|s| self.resolve(s)).unwrap_or(0.0);
        let c = parts.next().map(|s| self.resolve(s)).unwrap_or(0.0);

        let val = match op {
            "val" => a,
            "+-" => a + b - c,
            "*/" => {
                if c.abs() > 1e-12 {
                    (a * b) / c
                } else {
                    0.0
                }
            }
            "+/" => {
                if c.abs() > 1e-12 {
                    (a + b) / c
                } else {
                    0.0
                }
            }
            "?:" => {
                if a > 0.0 {
                    b
                } else {
                    c
                }
            }
            "abs" => a.abs(),
            "at2" => b.atan2(a).to_degrees() * 60000.0,
            "cat2" => a * c.atan2(b).cos(),
            "cos" => a * (b / 60000.0).to_radians().cos(),
            "max" => a.max(b),
            "min" => a.min(b),
            "mod" => (a * a + b * b + c * c).sqrt(),
            "pin" => {
                if b < a {
                    a
                } else if b > c {
                    c
                } else {
                    b
                }
            }
            "sat2" => a * c.atan2(b).sin(),
            "sin" => a * (b / 60000.0).to_radians().sin(),
            "sqrt" => a.max(0.0).sqrt(),
            "tan" => a * (b / 60000.0).to_radians().tan(),
            _ => a,
        };
        let clean = if val.is_finite() { val } else { 0.0 };
        self.vars.insert(name.to_string(), clean);
        clean
    }

    /// Evaluate a list of `(name, formula)` guides in order.
    pub fn eval_guides(&mut self, guides: &[(String, String)]) {
        for (name, fmla) in guides {
            self.eval_formula(name, fmla);
        }
    }
}

// ---------------------------------------------------------------------------
// Geometry Helper Primitives
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn append_elliptical_arc(
    ops: &mut Vec<PathOp>,
    cx: f64,
    cy: f64,
    rx: f64,
    ry: f64,
    st_rad: f64,
    sw_rad: f64,
    emit_move_to: bool,
) -> (f64, f64) {
    if sw_rad.abs() < 1e-9 || rx.abs() < 1e-9 || ry.abs() < 1e-9 {
        let ex = cx + rx * st_rad.cos();
        let ey = cy + ry * st_rad.sin();
        if emit_move_to {
            ops.push(PathOp::MoveTo(ex, ey));
        }
        return (ex, ey);
    }
    let segs = ((sw_rad.abs() / FRAC_PI_2).ceil() as usize).max(1);
    let step = sw_rad / (segs as f64);
    let alpha = (4.0 / 3.0) * (step * 0.25).tan();

    let mut cur_a = st_rad;
    let mut cur_x = cx + rx * cur_a.cos();
    let mut cur_y = cy + ry * cur_a.sin();
    if emit_move_to {
        ops.push(PathOp::MoveTo(cur_x, cur_y));
    }

    for _ in 0..segs {
        let next_a = cur_a + step;
        let (s0, c0) = cur_a.sin_cos();
        let (s1, c1) = next_a.sin_cos();
        let nx = cx + rx * c1;
        let ny = cy + ry * s1;
        let cp1x = cur_x - alpha * rx * s0;
        let cp1y = cur_y + alpha * ry * c0;
        let cp2x = nx + alpha * rx * s1;
        let cp2y = ny - alpha * ry * c1;
        ops.push(PathOp::CubicTo(cp1x, cp1y, cp2x, cp2y, nx, ny));
        cur_a = next_a;
        cur_x = nx;
        cur_y = ny;
    }

    (cur_x, cur_y)
}

pub fn ellipse_ops(cx: f64, cy: f64, rx: f64, ry: f64, clockwise: bool) -> Vec<PathOp> {
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    if clockwise {
        vec![
            PathOp::MoveTo(cx, cy - ry),
            PathOp::CubicTo(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
            PathOp::CubicTo(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
            PathOp::CubicTo(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
            PathOp::CubicTo(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
            PathOp::Close,
        ]
    } else {
        vec![
            PathOp::MoveTo(cx, cy - ry),
            PathOp::CubicTo(cx - kx, cy - ry, cx - rx, cy - ky, cx - rx, cy),
            PathOp::CubicTo(cx - rx, cy + ky, cx - kx, cy + ry, cx, cy + ry),
            PathOp::CubicTo(cx + kx, cy + ry, cx + rx, cy + ky, cx + rx, cy),
            PathOp::CubicTo(cx + rx, cy - ky, cx + kx, cy - ry, cx, cy - ry),
            PathOp::Close,
        ]
    }
}

fn polygon_ops(pts: &[(f64, f64)]) -> Vec<PathOp> {
    if pts.is_empty() {
        return Vec::new();
    }
    let mut ops = Vec::with_capacity(pts.len() + 1);
    ops.push(PathOp::MoveTo(pts[0].0, pts[0].1));
    for &(x, y) in &pts[1..] {
        ops.push(PathOp::LineTo(x, y));
    }
    ops.push(PathOp::Close);
    ops
}

fn polyline_ops(pts: &[(f64, f64)]) -> Vec<PathOp> {
    if pts.is_empty() {
        return Vec::new();
    }
    let mut ops = Vec::with_capacity(pts.len());
    ops.push(PathOp::MoveTo(pts[0].0, pts[0].1));
    for &(x, y) in &pts[1..] {
        ops.push(PathOp::LineTo(x, y));
    }
    ops
}

fn regular_polygon_ops(w: f64, h: f64, sides: usize, start_rad: f64) -> Vec<PathOp> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    let n = sides.max(3);
    let mut pts = Vec::with_capacity(n);
    for k in 0..n {
        let a = start_rad + TAU * (k as f64 / n as f64);
        pts.push((cx + rx * a.cos(), cy + ry * a.sin()));
    }
    polygon_ops(&pts)
}

fn star_ops(w: f64, h: f64, points: usize, inner_ratio: f64) -> Vec<PathOp> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    let r_in = inner_ratio.clamp(0.05, 0.98);
    let total = points.max(3) * 2;
    let mut pts = Vec::with_capacity(total);
    for k in 0..total {
        let a = -FRAC_PI_2 + PI * (k as f64 / points as f64);
        let scale = if k % 2 == 0 { 1.0 } else { r_in };
        pts.push((cx + rx * scale * a.cos(), cy + ry * scale * a.sin()));
    }
    polygon_ops(&pts)
}

/// Exact ECMA-376 `presetShapeDefinitions.xml` `star5` geometry with `hf=105146/100000`,
/// `vf=110557/100000`, and `svc=hd2*vf` so all 5 outer tips touch the bounding box edges.
fn star5_ops(w: f64, h: f64, inner_ratio: f64) -> Vec<PathOp> {
    const HF: f64 = 1.05146;
    const VF: f64 = 1.10557;
    let cx = w * 0.5;
    let cy = h * 0.5 * VF;
    let rx = w * 0.5 * HF;
    let ry = h * 0.5 * VF;
    let r_in = inner_ratio.clamp(0.0, 1.0);
    let mut pts = Vec::with_capacity(10);
    for k in 0..10 {
        let a = -FRAC_PI_2 + PI * (k as f64 / 5.0);
        let scale = if k % 2 == 0 { 1.0 } else { r_in };
        pts.push((cx + rx * scale * a.cos(), cy + ry * scale * a.sin()));
    }
    polygon_ops(&pts)
}

#[derive(Clone, Copy)]
enum CornerStyle {
    Square,
    Round(f64),
    Snip(f64),
    Concave(f64),
}

/// Build rectangle with independent `[top_left, top_right, bottom_right, bottom_left]` corners.
fn styled_rect_ops(w: f64, h: f64, corners: [CornerStyle; 4]) -> Vec<PathOp> {
    let rad_of = |c: CornerStyle| -> f64 {
        match c {
            CornerStyle::Square => 0.0,
            CornerStyle::Round(r) | CornerStyle::Snip(r) | CornerStyle::Concave(r) => {
                r.clamp(0.0, w.min(h) * 0.5)
            }
        }
    };
    let r_tl = rad_of(corners[0]);
    let r_tr = rad_of(corners[1]);
    let r_br = rad_of(corners[2]);
    let r_bl = rad_of(corners[3]);

    let mut ops = Vec::with_capacity(16);
    ops.push(PathOp::MoveTo(r_tl, 0.0));
    ops.push(PathOp::LineTo(w - r_tr, 0.0));
    // Top-right corner
    match corners[1] {
        CornerStyle::Round(_) if r_tr > 1e-4 => {
            let k = r_tr * KAPPA;
            ops.push(PathOp::CubicTo(w - r_tr + k, 0.0, w, r_tr - k, w, r_tr));
        }
        CornerStyle::Snip(_) if r_tr > 1e-4 => ops.push(PathOp::LineTo(w, r_tr)),
        CornerStyle::Concave(_) if r_tr > 1e-4 => {
            append_elliptical_arc(&mut ops, w, 0.0, r_tr, r_tr, PI, -FRAC_PI_2, false);
        }
        _ => {}
    }
    ops.push(PathOp::LineTo(w, h - r_br));
    // Bottom-right corner
    match corners[2] {
        CornerStyle::Round(_) if r_br > 1e-4 => {
            let k = r_br * KAPPA;
            ops.push(PathOp::CubicTo(
                w,
                h - r_br + k,
                w - r_br + k,
                h,
                w - r_br,
                h,
            ));
        }
        CornerStyle::Snip(_) if r_br > 1e-4 => ops.push(PathOp::LineTo(w - r_br, h)),
        CornerStyle::Concave(_) if r_br > 1e-4 => {
            append_elliptical_arc(&mut ops, w, h, r_br, r_br, -FRAC_PI_2, -FRAC_PI_2, false);
        }
        _ => {}
    }
    ops.push(PathOp::LineTo(r_bl, h));
    // Bottom-left corner
    match corners[3] {
        CornerStyle::Round(_) if r_bl > 1e-4 => {
            let k = r_bl * KAPPA;
            ops.push(PathOp::CubicTo(
                r_bl - k,
                h,
                0.0,
                h - r_bl + k,
                0.0,
                h - r_bl,
            ));
        }
        CornerStyle::Snip(_) if r_bl > 1e-4 => ops.push(PathOp::LineTo(0.0, h - r_bl)),
        CornerStyle::Concave(_) if r_bl > 1e-4 => {
            append_elliptical_arc(&mut ops, 0.0, h, r_bl, r_bl, 0.0, -FRAC_PI_2, false);
        }
        _ => {}
    }
    ops.push(PathOp::LineTo(0.0, r_tl));
    // Top-left corner
    match corners[0] {
        CornerStyle::Round(_) if r_tl > 1e-4 => {
            let k = r_tl * KAPPA;
            ops.push(PathOp::CubicTo(0.0, r_tl - k, r_tl - k, 0.0, r_tl, 0.0));
        }
        CornerStyle::Snip(_) if r_tl > 1e-4 => ops.push(PathOp::LineTo(r_tl, 0.0)),
        CornerStyle::Concave(_) if r_tl > 1e-4 => {
            append_elliptical_arc(&mut ops, 0.0, 0.0, r_tl, r_tl, FRAC_PI_2, -FRAC_PI_2, false);
        }
        _ => {}
    }
    ops.push(PathOp::Close);
    ops
}

fn find_adj(guides: &[(String, i64)], name: &str, default_val: i64) -> i64 {
    guides
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| *v)
        .unwrap_or(default_val)
}

fn adj_frac(guides: &[(String, i64)], name: &str, default_val: i64, lo: f64, hi: f64) -> f64 {
    (find_adj(guides, name, default_val) as f64 / 100000.0).clamp(lo, hi)
}

fn adj_deg(guides: &[(String, i64)], name: &str, default_60k: i64) -> f64 {
    find_adj(guides, name, default_60k) as f64 / 60000.0
}

fn build_line_callout(
    w: f64,
    h: f64,
    guides: &[(String, i64)],
    segs: usize,
    has_accent: bool,
    has_border: bool,
) -> Vec<PathOp> {
    let mut ops = if has_border {
        rect_path_ops(0.0, 0.0, w, h)
    } else {
        Vec::new()
    };
    let y1 = h * adj_frac(guides, "adj1", 18750, -3.0, 4.0);
    let x1 = w * adj_frac(guides, "adj2", -8333, -3.0, 4.0);
    let y2 = h * adj_frac(guides, "adj3", 112500, -3.0, 4.0);
    let x2 = w * adj_frac(guides, "adj4", -38333, -3.0, 4.0);
    let y3 = h * adj_frac(guides, "adj5", 112500, -3.0, 4.0);
    let x3 = w * adj_frac(guides, "adj6", -60000, -3.0, 4.0);
    let y4 = h * adj_frac(guides, "adj7", 150000, -3.0, 4.0);
    let x4 = w * adj_frac(guides, "adj8", -70000, -3.0, 4.0);

    if has_accent {
        ops.push(PathOp::MoveTo(x1, 0.0));
        ops.push(PathOp::LineTo(x1, h));
    }
    ops.push(PathOp::MoveTo(x1, y1));
    ops.push(PathOp::LineTo(x2, y2));
    if segs >= 2 {
        ops.push(PathOp::LineTo(x3, y3));
    }
    if segs >= 3 {
        ops.push(PathOp::LineTo(x4, y4));
    }
    if ops.is_empty() {
        ops = rect_path_ops(0.0, 0.0, w, h);
    }
    ops
}

fn build_gear_ops(w: f64, h: f64, teeth: usize, guides: &[(String, i64)]) -> Vec<PathOp> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    let tooth_depth = adj_frac(guides, "adj1", 15000, 0.05, 0.35);
    let inner_r_scale = 1.0 - tooth_depth;
    let hole_scale = adj_frac(guides, "adj2", 35000, 0.10, 0.60);

    let mut pts = Vec::with_capacity(teeth * 4);
    let step = TAU / (teeth as f64);
    for k in 0..teeth {
        let a0 = -FRAC_PI_2 + (k as f64) * step;
        let a1 = a0 + step * 0.18;
        let a2 = a0 + step * 0.50;
        let a3 = a0 + step * 0.68;
        pts.push((
            cx + rx * inner_r_scale * a0.cos(),
            cy + ry * inner_r_scale * a0.sin(),
        ));
        pts.push((cx + rx * a1.cos(), cy + ry * a1.sin()));
        pts.push((cx + rx * a2.cos(), cy + ry * a2.sin()));
        pts.push((
            cx + rx * inner_r_scale * a3.cos(),
            cy + ry * inner_r_scale * a3.sin(),
        ));
    }
    let mut ops = polygon_ops(&pts);
    ops.extend(ellipse_ops(cx, cy, rx * hole_scale, ry * hole_scale, false));
    ops
}

fn build_circular_arrow(
    w: f64,
    h: f64,
    guides: &[(String, i64)],
    double_headed: bool,
    ccw: bool,
) -> Vec<PathOp> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    let thick = adj_frac(guides, "adj1", 12500, 0.04, 0.40);
    let st_deg = adj_deg(guides, "adj3", if ccw { 0 } else { 10_800_000 });
    let en_deg = adj_deg(guides, "adj4", if ccw { 16_200_000 } else { 0 });
    let mut sweep_deg = (en_deg - st_deg).rem_euclid(360.0);
    if sweep_deg < 20.0 {
        sweep_deg = 210.0;
    }
    let st = st_deg.to_radians();
    let sw = sweep_deg.to_radians();
    let head_sw = (sw * 0.22).min(0.45);
    let body_st = if double_headed { st + head_sw } else { st };
    let body_sw = (sw - head_sw * if double_headed { 2.0 } else { 1.0 }).max(0.2);
    let irx = (rx * (1.0 - thick * 2.0)).max(rx * 0.2);
    let iry = (ry * (1.0 - thick * 2.0)).max(ry * 0.2);
    let mrx = (rx + irx) * 0.5;
    let mry = (ry + iry) * 0.5;
    let end_a = body_st + body_sw;
    let tip_a = st + sw;

    let mut ops = Vec::new();
    append_elliptical_arc(&mut ops, cx, cy, rx, ry, body_st, body_sw, true);
    // Arrowhead at end
    let head_out_rx = (rx * 1.08).min(w * 0.5);
    let head_out_ry = (ry * 1.08).min(h * 0.5);
    let head_in_rx = (irx * 0.85).max(1.0);
    let head_in_ry = (iry * 0.85).max(1.0);
    ops.push(PathOp::LineTo(
        cx + head_out_rx * end_a.cos(),
        cy + head_out_ry * end_a.sin(),
    ));
    ops.push(PathOp::LineTo(
        cx + mrx * tip_a.cos(),
        cy + mry * tip_a.sin(),
    ));
    ops.push(PathOp::LineTo(
        cx + head_in_rx * end_a.cos(),
        cy + head_in_ry * end_a.sin(),
    ));
    ops.push(PathOp::LineTo(
        cx + irx * end_a.cos(),
        cy + iry * end_a.sin(),
    ));
    append_elliptical_arc(&mut ops, cx, cy, irx, iry, end_a, -body_sw, false);
    if double_headed {
        ops.push(PathOp::LineTo(
            cx + head_in_rx * body_st.cos(),
            cy + head_in_ry * body_st.sin(),
        ));
        ops.push(PathOp::LineTo(cx + mrx * st.cos(), cy + mry * st.sin()));
        ops.push(PathOp::LineTo(
            cx + head_out_rx * body_st.cos(),
            cy + head_out_ry * body_st.sin(),
        ));
    }
    ops.push(PathOp::Close);
    ops
}

fn build_curved_block_arrow(w: f64, h: f64, dir: &str, guides: &[(String, i64)]) -> Vec<PathOp> {
    let thick = adj_frac(guides, "adj1", 25000, 0.08, 0.45);
    let head = adj_frac(guides, "adj2", 50000, 0.15, 0.65);
    let (rx, ry) = (w * 0.5, h * 0.5);
    let mut ops = Vec::new();
    match dir {
        "right" => {
            let t = h * thick;
            let hh = h * head;
            ops.push(PathOp::MoveTo(0.0, 0.0));
            ops.push(PathOp::CubicTo(w * 0.75, 0.0, w, h * 0.15, w, h * 0.42));
            ops.push(PathOp::LineTo(w, h * 0.42 + t));
            ops.push(PathOp::CubicTo(
                w * 0.85,
                h * 0.72,
                w * 0.55,
                h - hh * 0.3,
                w * 0.45,
                h - hh * 0.25,
            ));
            ops.push(PathOp::LineTo(w * 0.45, h));
            ops.push(PathOp::LineTo(0.0, h - hh * 0.5));
            ops.push(PathOp::LineTo(w * 0.45, h - hh));
            ops.push(PathOp::LineTo(w * 0.45, h - hh * 0.75));
            ops.push(PathOp::CubicTo(w * 0.72, h * 0.65, w * 0.80, t, 0.0, t));
            ops.push(PathOp::Close);
        }
        "left" => {
            let t = h * thick;
            let hh = h * head;
            ops.push(PathOp::MoveTo(w, 0.0));
            ops.push(PathOp::CubicTo(w * 0.25, 0.0, 0.0, h * 0.15, 0.0, h * 0.42));
            ops.push(PathOp::LineTo(0.0, h * 0.42 + t));
            ops.push(PathOp::CubicTo(
                w * 0.15,
                h * 0.72,
                w * 0.45,
                h - hh * 0.3,
                w * 0.55,
                h - hh * 0.25,
            ));
            ops.push(PathOp::LineTo(w * 0.55, h));
            ops.push(PathOp::LineTo(w, h - hh * 0.5));
            ops.push(PathOp::LineTo(w * 0.55, h - hh));
            ops.push(PathOp::LineTo(w * 0.55, h - hh * 0.75));
            ops.push(PathOp::CubicTo(w * 0.28, h * 0.65, w * 0.20, t, w, t));
            ops.push(PathOp::Close);
        }
        "up" => {
            let t = w * thick;
            let hw = w * head;
            ops.push(PathOp::MoveTo(0.0, h));
            ops.push(PathOp::CubicTo(0.0, h * 0.25, w * 0.15, 0.0, w * 0.45, 0.0));
            ops.push(PathOp::LineTo(w * 0.45 + t, 0.0));
            ops.push(PathOp::CubicTo(
                w * 0.72,
                h * 0.15,
                w - hw * 0.3,
                h * 0.45,
                w - hw * 0.25,
                h * 0.55,
            ));
            ops.push(PathOp::LineTo(w, h * 0.55));
            ops.push(PathOp::LineTo(w - hw * 0.5, h));
            ops.push(PathOp::LineTo(w - hw, h * 0.55));
            ops.push(PathOp::LineTo(w - hw * 0.75, h * 0.55));
            ops.push(PathOp::CubicTo(w * 0.65, h * 0.28, t, h * 0.20, t, h));
            ops.push(PathOp::Close);
        }
        _ => {
            // curvedDownArrow
            let t = w * thick;
            let hw = w * head;
            ops.push(PathOp::MoveTo(0.0, 0.0));
            ops.push(PathOp::CubicTo(0.0, h * 0.75, w * 0.15, h, w * 0.45, h));
            ops.push(PathOp::LineTo(w * 0.45 + t, h));
            ops.push(PathOp::CubicTo(
                w * 0.72,
                h * 0.85,
                w - hw * 0.3,
                h * 0.55,
                w - hw * 0.25,
                h * 0.45,
            ));
            ops.push(PathOp::LineTo(w, h * 0.45));
            ops.push(PathOp::LineTo(w - hw * 0.5, 0.0));
            ops.push(PathOp::LineTo(w - hw, h * 0.45));
            ops.push(PathOp::LineTo(w - hw * 0.75, h * 0.45));
            ops.push(PathOp::CubicTo(rx * 1.3, ry * 1.4, t, h * 0.80, t, 0.0));
            ops.push(PathOp::Close);
        }
    }
    ops
}

fn build_action_button(w: f64, h: f64, kind: &str) -> Vec<PathOp> {
    let mut ops = rect_path_ops(0.0, 0.0, w, h);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let s = w.min(h) * 0.28;
    match kind {
        "actionButtonBlank" => {}
        "actionButtonHome" => {
            ops.extend(polygon_ops(&[
                (cx, cy - s),
                (cx + s, cy - s * 0.1),
                (cx + s * 0.7, cy - s * 0.1),
                (cx + s * 0.7, cy + s),
                (cx - s * 0.7, cy + s),
                (cx - s * 0.7, cy - s * 0.1),
                (cx - s, cy - s * 0.1),
            ]));
        }
        "actionButtonForwardNext" => {
            ops.extend(polygon_ops(&[
                (cx - s * 0.6, cy - s),
                (cx + s * 0.8, cy),
                (cx - s * 0.6, cy + s),
            ]));
        }
        "actionButtonBackPrevious" => {
            ops.extend(polygon_ops(&[
                (cx + s * 0.6, cy - s),
                (cx - s * 0.8, cy),
                (cx + s * 0.6, cy + s),
            ]));
        }
        "actionButtonEnd" => {
            ops.extend(polygon_ops(&[
                (cx - s * 0.8, cy - s),
                (cx + s * 0.35, cy),
                (cx - s * 0.8, cy + s),
            ]));
            ops.extend(rect_path_ops(cx + s * 0.45, cy - s, s * 0.35, s * 2.0));
        }
        "actionButtonBeginning" => {
            ops.extend(rect_path_ops(cx - s * 0.8, cy - s, s * 0.35, s * 2.0));
            ops.extend(polygon_ops(&[
                (cx + s * 0.8, cy - s),
                (cx - s * 0.35, cy),
                (cx + s * 0.8, cy + s),
            ]));
        }
        "actionButtonReturn" => {
            ops.extend(polygon_ops(&[
                (cx + s * 0.8, cy - s * 0.7),
                (cx + s * 0.8, cy + s * 0.5),
                (cx - s * 0.1, cy + s * 0.5),
                (cx - s * 0.1, cy + s * 0.9),
                (cx - s * 0.9, cy + s * 0.2),
                (cx - s * 0.1, cy - s * 0.5),
                (cx - s * 0.1, cy - s * 0.1),
                (cx + s * 0.4, cy - s * 0.1),
                (cx + s * 0.4, cy - s * 0.7),
            ]));
        }
        "actionButtonDocument" => {
            let fold = s * 0.45;
            ops.extend(polygon_ops(&[
                (cx - s * 0.7, cy - s),
                (cx + s * 0.7 - fold, cy - s),
                (cx + s * 0.7, cy - s + fold),
                (cx + s * 0.7, cy + s),
                (cx - s * 0.7, cy + s),
            ]));
        }
        "actionButtonSound" => {
            ops.extend(polygon_ops(&[
                (cx - s * 0.8, cy - s * 0.35),
                (cx - s * 0.3, cy - s * 0.35),
                (cx + s * 0.35, cy - s * 0.9),
                (cx + s * 0.35, cy + s * 0.9),
                (cx - s * 0.3, cy + s * 0.35),
                (cx - s * 0.8, cy + s * 0.35),
            ]));
        }
        "actionButtonMovie" => {
            ops.extend(rect_path_ops(cx - s, cy - s * 0.65, s * 2.0, s * 1.3));
        }
        "actionButtonInformation" => {
            ops.extend(ellipse_ops(cx, cy - s * 0.65, s * 0.22, s * 0.22, true));
            ops.extend(rect_path_ops(
                cx - s * 0.2,
                cy - s * 0.25,
                s * 0.4,
                s * 1.15,
            ));
        }
        "actionButtonHelp" => {
            append_elliptical_arc(
                &mut ops,
                cx,
                cy - s * 0.35,
                s * 0.48,
                s * 0.48,
                PI,
                PI * 1.5,
                true,
            );
            ops.push(PathOp::LineTo(cx, cy + s * 0.35));
            ops.extend(ellipse_ops(cx, cy + s * 0.78, s * 0.16, s * 0.16, true));
        }
        _ => {}
    }
    ops
}

// ---------------------------------------------------------------------------
// Complete 187 ECMA-376 Preset Shape Dispatcher
// ---------------------------------------------------------------------------

/// Build accurate local `[0..w, 0..h]` `PathOp`s for all 187 ECMA-376 `ST_ShapeType` presets.
pub fn build_preset_shape_ops(name: &str, guides: &[(String, i64)], w: f64, h: f64) -> Vec<PathOp> {
    let min_side = w.min(h);
    let mut env = GuideEnv::new(w, h);
    for (k, v) in guides {
        env.set(k.clone(), *v as f64);
    }

    match name {
        // --- Lines & Connectors ---
        "line" | "straightConnector1" => polyline_ops(&[(0.0, 0.0), (w, h)]),
        "lineInv" => polyline_ops(&[(0.0, h), (w, 0.0)]),
        "bentConnector2" => polyline_ops(&[(0.0, 0.0), (w, 0.0), (w, h)]),
        "bentConnector3" => {
            let mx = w * adj_frac(guides, "adj1", 50000, -2.0, 3.0);
            polyline_ops(&[(0.0, 0.0), (mx, 0.0), (mx, h), (w, h)])
        }
        "bentConnector4" => {
            let mx = w * adj_frac(guides, "adj1", 50000, -2.0, 3.0);
            let my = h * adj_frac(guides, "adj2", 50000, -2.0, 3.0);
            polyline_ops(&[(0.0, 0.0), (mx, 0.0), (mx, my), (w, my), (w, h)])
        }
        "bentConnector5" => {
            let x1 = w * adj_frac(guides, "adj1", 50000, -2.0, 3.0);
            let y2 = h * adj_frac(guides, "adj2", 50000, -2.0, 3.0);
            let x3 = w * adj_frac(guides, "adj3", 50000, -2.0, 3.0);
            polyline_ops(&[(0.0, 0.0), (x1, 0.0), (x1, y2), (x3, y2), (x3, h), (w, h)])
        }
        "curvedConnector2" => vec![
            PathOp::MoveTo(0.0, 0.0),
            PathOp::CubicTo(w * KAPPA, 0.0, w, h * (1.0 - KAPPA), w, h),
        ],
        "curvedConnector3" => {
            let mx = w * adj_frac(guides, "adj1", 50000, -1.0, 2.0);
            let hy = h * 0.5;
            vec![
                PathOp::MoveTo(0.0, 0.0),
                PathOp::CubicTo(mx * KAPPA, 0.0, mx, hy * (1.0 - KAPPA), mx, hy),
                PathOp::CubicTo(mx, hy + hy * KAPPA, w - (w - mx) * KAPPA, h, w, h),
            ]
        }
        "curvedConnector4" => {
            let x1 = w * adj_frac(guides, "adj1", 50000, -1.0, 2.0);
            let y2 = h * adj_frac(guides, "adj2", 50000, -1.0, 2.0);
            vec![
                PathOp::MoveTo(0.0, 0.0),
                PathOp::CubicTo(x1, 0.0, x1, y2, (x1 + w) * 0.5, y2),
                PathOp::QuadTo(w, y2, w, h),
            ]
        }
        "curvedConnector5" => {
            let x1 = w * adj_frac(guides, "adj1", 50000, -1.0, 2.0);
            let y2 = h * adj_frac(guides, "adj2", 50000, -1.0, 2.0);
            let x3 = w * adj_frac(guides, "adj3", 50000, -1.0, 2.0);
            vec![
                PathOp::MoveTo(0.0, 0.0),
                PathOp::CubicTo(x1, 0.0, x1, y2, (x1 + x3) * 0.5, y2),
                PathOp::CubicTo(x3, y2, x3, h, w, h),
            ]
        }

        // --- Rectangles & Corners ---
        "rect" | "flowChartProcess" => rect_path_ops(0.0, 0.0, w, h),
        "roundRect" => {
            let r = min_side * adj_frac(guides, "adj", 16667, 0.0, 0.5);
            styled_rect_ops(w, h, [CornerStyle::Round(r); 4])
        }
        "round1Rect" => {
            let r = min_side * adj_frac(guides, "adj", 16667, 0.0, 0.5);
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Square,
                    CornerStyle::Round(r),
                    CornerStyle::Square,
                    CornerStyle::Square,
                ],
            )
        }
        "round2SameRect" => {
            let r1 = min_side * adj_frac(guides, "adj1", 16667, 0.0, 0.5);
            let r2 = min_side * adj_frac(guides, "adj2", 0, 0.0, 0.5);
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Round(r1),
                    CornerStyle::Round(r1),
                    CornerStyle::Round(r2),
                    CornerStyle::Round(r2),
                ],
            )
        }
        "round2DiagRect" => {
            let r1 = min_side * adj_frac(guides, "adj1", 16667, 0.0, 0.5);
            let r2 = min_side * adj_frac(guides, "adj2", 0, 0.0, 0.5);
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Round(r1),
                    CornerStyle::Round(r2),
                    CornerStyle::Round(r1),
                    CornerStyle::Round(r2),
                ],
            )
        }
        "snip1Rect" => {
            let s = min_side * adj_frac(guides, "adj", 16667, 0.0, 0.5);
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Square,
                    CornerStyle::Snip(s),
                    CornerStyle::Square,
                    CornerStyle::Square,
                ],
            )
        }
        "snip2SameRect" => {
            let s1 = min_side * adj_frac(guides, "adj1", 16667, 0.0, 0.5);
            let s2 = min_side * adj_frac(guides, "adj2", 0, 0.0, 0.5);
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Snip(s1),
                    CornerStyle::Snip(s1),
                    CornerStyle::Snip(s2),
                    CornerStyle::Snip(s2),
                ],
            )
        }
        "snip2DiagRect" => {
            let s1 = min_side * adj_frac(guides, "adj1", 0, 0.0, 0.5);
            let s2 = min_side * adj_frac(guides, "adj2", 16667, 0.0, 0.5);
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Snip(s1),
                    CornerStyle::Snip(s2),
                    CornerStyle::Snip(s1),
                    CornerStyle::Snip(s2),
                ],
            )
        }
        "snipRoundRect" => {
            let r1 = min_side * adj_frac(guides, "adj1", 16667, 0.0, 0.5);
            let s2 = min_side * adj_frac(guides, "adj2", 16667, 0.0, 0.5);
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Round(r1),
                    CornerStyle::Snip(s2),
                    CornerStyle::Square,
                    CornerStyle::Square,
                ],
            )
        }
        "plaque" => {
            let r = min_side * adj_frac(guides, "adj", 16667, 0.0, 0.5);
            styled_rect_ops(w, h, [CornerStyle::Concave(r); 4])
        }

        // --- Basic Polygons & Stars ---
        "ellipse" | "flowChartConnector" => ellipse_ops(w * 0.5, h * 0.5, w * 0.5, h * 0.5, true),
        "triangle" | "flowChartExtract" => {
            let adj = adj_frac(guides, "adj", 50000, 0.0, 1.0);
            polygon_ops(&[(w * adj, 0.0), (w, h), (0.0, h)])
        }
        "rtTriangle" => polygon_ops(&[(0.0, 0.0), (w, h), (0.0, h)]),
        "diamond" | "flowChartDecision" => {
            polygon_ops(&[(w * 0.5, 0.0), (w, h * 0.5), (w * 0.5, h), (0.0, h * 0.5)])
        }
        "parallelogram" => {
            let dx = (min_side * adj_frac(guides, "adj", 25000, 0.0, 1.0)).min(w);
            polygon_ops(&[(dx, 0.0), (w, 0.0), (w - dx, h), (0.0, h)])
        }
        "trapezoid" => {
            let dx = (min_side * adj_frac(guides, "adj", 25000, 0.0, 0.5)).min(w * 0.5);
            polygon_ops(&[(dx, 0.0), (w - dx, 0.0), (w, h), (0.0, h)])
        }
        "nonIsoscelesTrapezoid" => {
            let dx1 = (min_side * adj_frac(guides, "adj1", 25000, 0.0, 0.5)).min(w * 0.5);
            let dx2 = (min_side * adj_frac(guides, "adj2", 25000, 0.0, 0.5)).min(w * 0.5);
            polygon_ops(&[(dx1, 0.0), (w - dx2, 0.0), (w, h), (0.0, h)])
        }
        "pentagon" => {
            // Exact ECMA-376 `presetShapeDefinitions.xml` `pentagon` (`hf=105146`, `vf=110557`)
            // so all 5 vertices touch the bounding box edges.
            polygon_ops(&[
                (w * 0.5, 0.0),
                (w, h * 0.381_966),
                (w * 0.809_017, h),
                (w * 0.190_983, h),
                (0.0, h * 0.381_966),
            ])
        }
        "hexagon" => {
            let dx = (min_side * adj_frac(guides, "adj", 25000, 0.0, 0.5)).min(w * 0.5);
            polygon_ops(&[
                (dx, 0.0),
                (w - dx, 0.0),
                (w, h * 0.5),
                (w - dx, h),
                (dx, h),
                (0.0, h * 0.5),
            ])
        }
        "heptagon" => regular_polygon_ops(w, h, 7, -FRAC_PI_2),
        "octagon" => {
            let d = min_side * adj_frac(guides, "adj", 29289, 0.0, 0.5);
            polygon_ops(&[
                (d, 0.0),
                (w - d, 0.0),
                (w, d),
                (w, h - d),
                (w - d, h),
                (d, h),
                (0.0, h - d),
                (0.0, d),
            ])
        }
        "decagon" => regular_polygon_ops(w, h, 10, -FRAC_PI_2),
        "dodecagon" => regular_polygon_ops(w, h, 12, -FRAC_PI_2),

        "star4" => star_ops(
            w,
            h,
            4,
            1.0 - adj_frac(guides, "adj", 37500, 0.0, 0.5) * 2.0,
        ),
        "star5" => star5_ops(w, h, adj_frac(guides, "adj", 19098, 0.0, 0.5) * 2.0),
        "star6" => star_ops(
            w,
            h,
            6,
            1.0 - adj_frac(guides, "adj", 28868, 0.0, 0.5) * 1.4,
        ),
        "star7" => star_ops(
            w,
            h,
            7,
            1.0 - adj_frac(guides, "adj", 34601, 0.0, 0.5) * 1.3,
        ),
        "star8" => star_ops(
            w,
            h,
            8,
            1.0 - adj_frac(guides, "adj", 37500, 0.0, 0.5) * 1.25,
        ),
        "star10" => star_ops(
            w,
            h,
            10,
            1.0 - adj_frac(guides, "adj", 42533, 0.0, 0.5) * 1.15,
        ),
        "star12" => star_ops(
            w,
            h,
            12,
            1.0 - adj_frac(guides, "adj", 37500, 0.0, 0.5) * 1.1,
        ),
        "star16" => star_ops(
            w,
            h,
            16,
            1.0 - adj_frac(guides, "adj", 37500, 0.0, 0.5) * 1.1,
        ),
        "star24" => star_ops(
            w,
            h,
            24,
            1.0 - adj_frac(guides, "adj", 37500, 0.0, 0.5) * 1.0,
        ),
        "star32" => star_ops(
            w,
            h,
            32,
            1.0 - adj_frac(guides, "adj", 37500, 0.0, 0.5) * 0.9,
        ),

        // --- Basic Shapes, Arcs & Rings ---
        "homePlate" => {
            let dx = (min_side * adj_frac(guides, "adj", 50000, 0.0, 1.0)).min(w);
            polygon_ops(&[
                (0.0, 0.0),
                (w - dx, 0.0),
                (w, h * 0.5),
                (w - dx, h),
                (0.0, h),
            ])
        }
        "chevron" => {
            let dx = (min_side * adj_frac(guides, "adj", 50000, 0.0, 1.0)).min(w * 0.5);
            polygon_ops(&[
                (0.0, 0.0),
                (w - dx, 0.0),
                (w, h * 0.5),
                (w - dx, h),
                (0.0, h),
                (dx, h * 0.5),
            ])
        }
        "teardrop" => {
            let rx = w * 0.5;
            let ry = h * 0.5;
            let k = KAPPA;
            vec![
                PathOp::MoveTo(w, 0.0),
                PathOp::LineTo(w, ry),
                PathOp::CubicTo(w, ry + ry * k, rx + rx * k, h, rx, h),
                PathOp::CubicTo(rx - rx * k, h, 0.0, ry + ry * k, 0.0, ry),
                PathOp::CubicTo(0.0, ry - ry * k, rx - rx * k, 0.0, rx, 0.0),
                PathOp::Close,
            ]
        }
        "pieWedge" => {
            let mut ops = vec![PathOp::MoveTo(0.0, h), PathOp::LineTo(0.0, 0.0)];
            append_elliptical_arc(&mut ops, 0.0, h, w, h, -FRAC_PI_2, FRAC_PI_2, false);
            ops.push(PathOp::Close);
            ops
        }
        "pie" => {
            let st_deg = adj_deg(guides, "adj1", 0);
            let en_deg = adj_deg(guides, "adj2", 16_200_000);
            let mut sw_deg = (en_deg - st_deg).rem_euclid(360.0);
            if sw_deg < 1e-3 {
                sw_deg = 270.0;
            }
            let cx = w * 0.5;
            let cy = h * 0.5;
            let st = st_deg.to_radians();
            let mut ops = vec![
                PathOp::MoveTo(cx, cy),
                PathOp::LineTo(cx + cx * st.cos(), cy + cy * st.sin()),
            ];
            append_elliptical_arc(&mut ops, cx, cy, cx, cy, st, sw_deg.to_radians(), false);
            ops.push(PathOp::Close);
            ops
        }
        "chord" => {
            let st_deg = adj_deg(guides, "adj1", 2_700_000);
            let en_deg = adj_deg(guides, "adj2", 16_200_000);
            let mut sw_deg = (en_deg - st_deg).rem_euclid(360.0);
            if sw_deg < 1e-3 {
                sw_deg = 225.0;
            }
            let mut ops = Vec::new();
            append_elliptical_arc(
                &mut ops,
                w * 0.5,
                h * 0.5,
                w * 0.5,
                h * 0.5,
                st_deg.to_radians(),
                sw_deg.to_radians(),
                true,
            );
            ops.push(PathOp::Close);
            ops
        }
        "arc" => {
            let st_deg = adj_deg(guides, "adj1", 16_200_000);
            let en_deg = adj_deg(guides, "adj2", 0);
            let mut sw_deg = (en_deg - st_deg).rem_euclid(360.0);
            if sw_deg.abs() < 1e-6 {
                sw_deg = 90.0;
            }
            let mut ops = Vec::new();
            append_elliptical_arc(
                &mut ops,
                w * 0.5,
                h * 0.5,
                w * 0.5,
                h * 0.5,
                st_deg.to_radians(),
                sw_deg.to_radians(),
                true,
            );
            ops
        }
        "blockArc" => {
            let st_deg = adj_deg(guides, "adj1", 10_800_000);
            let en_deg = adj_deg(guides, "adj2", 0);
            let dr = min_side * adj_frac(guides, "adj3", 25000, 0.02, 0.48);
            let mut sw_deg = (en_deg - st_deg).rem_euclid(360.0);
            if sw_deg < 1e-3 {
                sw_deg = 180.0;
            }
            let cx = w * 0.5;
            let cy = h * 0.5;
            let st = st_deg.to_radians();
            let sw = sw_deg.to_radians();
            let irx = (cx - dr).max(1.0);
            let iry = (cy - dr).max(1.0);
            let mut ops = Vec::new();
            append_elliptical_arc(&mut ops, cx, cy, cx, cy, st, sw, true);
            ops.push(PathOp::LineTo(
                cx + irx * (st + sw).cos(),
                cy + iry * (st + sw).sin(),
            ));
            append_elliptical_arc(&mut ops, cx, cy, irx, iry, st + sw, -sw, false);
            ops.push(PathOp::Close);
            ops
        }
        "donut" => {
            let dr = min_side * adj_frac(guides, "adj", 25000, 0.0, 0.5);
            let mut ops = ellipse_ops(w * 0.5, h * 0.5, w * 0.5, h * 0.5, true);
            let irx = (w * 0.5 - dr).max(0.0);
            let iry = (h * 0.5 - dr).max(0.0);
            if irx > 0.5 && iry > 0.5 {
                ops.extend(ellipse_ops(w * 0.5, h * 0.5, irx, iry, false));
            }
            ops
        }
        "noSmoking" => {
            let dr = min_side * adj_frac(guides, "adj", 18750, 0.05, 0.40);
            let cx = w * 0.5;
            let cy = h * 0.5;
            let mut ops = ellipse_ops(cx, cy, cx, cy, true);
            let irx = (cx - dr).max(1.0);
            let iry = (cy - dr).max(1.0);
            ops.extend(ellipse_ops(cx, cy, irx, iry, false));
            // Diagonal slash across ring
            let d = dr * 0.5;
            let r_s = irx.min(iry) * FRAC_1_SQRT_2;
            ops.extend(polygon_ops(&[
                (cx - r_s + d, cy - r_s - d),
                (cx + r_s + d, cy + r_s - d),
                (cx + r_s - d, cy + r_s + d),
                (cx - r_s - d, cy - r_s + d),
            ]));
            ops
        }
        "plus" => {
            let d = min_side * adj_frac(guides, "adj", 25000, 0.0, 0.5);
            polygon_ops(&[
                (d, 0.0),
                (w - d, 0.0),
                (w - d, d),
                (w, d),
                (w, h - d),
                (w - d, h - d),
                (w - d, h),
                (d, h),
                (d, h - d),
                (0.0, h - d),
                (0.0, d),
                (d, d),
            ])
        }
        "frame" => {
            let d = min_side * adj_frac(guides, "adj1", 12500, 0.02, 0.48);
            let mut ops = rect_path_ops(0.0, 0.0, w, h);
            if w > d * 2.0 && h > d * 2.0 {
                // Counter-clockwise inner hole
                ops.extend(polygon_ops(&[
                    (d, d),
                    (d, h - d),
                    (w - d, h - d),
                    (w - d, d),
                ]));
            }
            ops
        }
        "halfFrame" => {
            let d1 = (h * adj_frac(guides, "adj1", 33333, 0.05, 0.95)).min(h);
            let d2 = (w * adj_frac(guides, "adj2", 33333, 0.05, 0.95)).min(w);
            polygon_ops(&[
                (0.0, 0.0),
                (w, 0.0),
                (w - d2, d1),
                (d2, d1),
                (d2, h - d1),
                (0.0, h),
            ])
        }
        "corner" => {
            let d1 = (h * adj_frac(guides, "adj1", 50000, 0.05, 0.95)).min(h);
            let d2 = (w * adj_frac(guides, "adj2", 50000, 0.05, 0.95)).min(w);
            polygon_ops(&[
                (0.0, 0.0),
                (d2, 0.0),
                (d2, h - d1),
                (w, h - d1),
                (w, h),
                (0.0, h),
            ])
        }
        "diagStripe" => {
            let d = min_side * adj_frac(guides, "adj", 50000, 0.05, 0.95);
            polygon_ops(&[(d, 0.0), (w, 0.0), (0.0, h), (0.0, d)])
        }
        "bevel" => {
            let d = min_side * adj_frac(guides, "adj", 12500, 0.02, 0.45);
            let mut ops = rect_path_ops(0.0, 0.0, w, h);
            ops.extend(rect_path_ops(
                d,
                d,
                (w - 2.0 * d).max(1.0),
                (h - 2.0 * d).max(1.0),
            ));
            ops.push(PathOp::MoveTo(0.0, 0.0));
            ops.push(PathOp::LineTo(d, d));
            ops.push(PathOp::MoveTo(w, 0.0));
            ops.push(PathOp::LineTo(w - d, d));
            ops.push(PathOp::MoveTo(w, h));
            ops.push(PathOp::LineTo(w - d, h - d));
            ops.push(PathOp::MoveTo(0.0, h));
            ops.push(PathOp::LineTo(d, h - d));
            ops
        }
        "foldedCorner" => {
            let d = min_side * adj_frac(guides, "adj", 16667, 0.02, 0.5);
            let mut ops = polygon_ops(&[(0.0, 0.0), (w, 0.0), (w, h - d), (w - d, h), (0.0, h)]);
            ops.extend(polygon_ops(&[
                (w - d, h),
                (w - d * 0.8, h - d * 0.8),
                (w, h - d),
            ]));
            ops
        }
        "cube" => {
            let d = min_side * adj_frac(guides, "adj", 25000, 0.05, 0.6);
            let mut ops = polygon_ops(&[
                (0.0, d),
                (d, 0.0),
                (w, 0.0),
                (w, h - d),
                (w - d, h),
                (0.0, h),
            ]);
            ops.push(PathOp::MoveTo(0.0, d));
            ops.push(PathOp::LineTo(w - d, d));
            ops.push(PathOp::LineTo(w, 0.0));
            ops.push(PathOp::MoveTo(w - d, d));
            ops.push(PathOp::LineTo(w - d, h));
            ops
        }
        "can" => {
            let ry = (min_side * adj_frac(guides, "adj", 25000, 0.05, 0.5)) * 0.5;
            let cx = w * 0.5;
            let rx = w * 0.5;
            let mut ops = Vec::new();
            append_elliptical_arc(&mut ops, cx, ry, rx, ry, PI, PI, true);
            ops.push(PathOp::LineTo(w, h - ry));
            append_elliptical_arc(&mut ops, cx, h - ry, rx, ry, 0.0, PI, false);
            ops.push(PathOp::Close);
            append_elliptical_arc(&mut ops, cx, ry, rx, ry, 0.0, PI, true);
            ops
        }
        "funnel" => {
            let neck_w = w * 0.25;
            let neck_y = h * 0.65;
            let cx = w * 0.5;
            polygon_ops(&[
                (0.0, 0.0),
                (w, 0.0),
                (cx + neck_w * 0.5, neck_y),
                (cx + neck_w * 0.5, h),
                (cx - neck_w * 0.5, h),
                (cx - neck_w * 0.5, neck_y),
            ])
        }
        "smileyFace" => {
            let mut ops = ellipse_ops(w * 0.5, h * 0.5, w * 0.5, h * 0.5, true);
            ops.extend(ellipse_ops(w * 0.34, h * 0.38, w * 0.055, h * 0.055, true));
            ops.extend(ellipse_ops(w * 0.66, h * 0.38, w * 0.055, h * 0.055, true));
            let adj = adj_frac(guides, "adj", 4653, -0.15, 0.15);
            let dy = h * (0.14 + adj);
            ops.push(PathOp::MoveTo(w * 0.28, h * 0.66));
            ops.push(PathOp::QuadTo(w * 0.5, h * 0.66 + dy, w * 0.72, h * 0.66));
            ops
        }
        "heart" => {
            let cx = w * 0.5;
            vec![
                PathOp::MoveTo(cx, h),
                PathOp::CubicTo(w * 0.10, h * 0.68, 0.0, h * 0.38, 0.0, h * 0.28),
                PathOp::CubicTo(0.0, h * 0.06, w * 0.20, 0.0, w * 0.32, 0.0),
                PathOp::CubicTo(w * 0.42, 0.0, cx, h * 0.10, cx, h * 0.20),
                PathOp::CubicTo(cx, h * 0.10, w * 0.58, 0.0, w * 0.68, 0.0),
                PathOp::CubicTo(w * 0.80, 0.0, w, h * 0.06, w, h * 0.28),
                PathOp::CubicTo(w, h * 0.38, w * 0.90, h * 0.68, cx, h),
                PathOp::Close,
            ]
        }
        "lightningBolt" => polygon_ops(&[
            (w * 0.39, 0.0),
            (w * 0.78, 0.0),
            (w * 0.58, h * 0.34),
            (w * 0.82, h * 0.34),
            (w * 0.56, h * 0.62),
            (w, h * 0.62),
            (w * 0.24, h),
            (w * 0.44, h * 0.68),
            (w * 0.20, h * 0.68),
            (w * 0.42, h * 0.40),
            (0.0, h * 0.40),
        ]),
        "sun" => {
            let ray = adj_frac(guides, "adj", 25000, 0.10, 0.40);
            let cx = w * 0.5;
            let cy = h * 0.5;
            let rx = w * 0.5;
            let ry = h * 0.5;
            let ir = 1.0 - ray * 1.6;
            let mut ops = ellipse_ops(cx, cy, rx * ir, ry * ir, true);
            for k in 0..8 {
                let a = (k as f64) * (TAU / 8.0);
                let a_l = a - 0.16;
                let a_r = a + 0.16;
                let base_r = ir + 0.06;
                ops.extend(polygon_ops(&[
                    (cx + rx * a.cos(), cy + ry * a.sin()),
                    (cx + rx * base_r * a_l.cos(), cy + ry * base_r * a_l.sin()),
                    (cx + rx * base_r * a_r.cos(), cy + ry * base_r * a_r.sin()),
                ]));
            }
            ops
        }
        "moon" => {
            let adj = adj_frac(guides, "adj", 50000, 0.10, 0.85);
            let cx = w * 0.5;
            let cy = h * 0.5;
            let mut ops = Vec::new();
            append_elliptical_arc(&mut ops, cx, cy, w * 0.5, h * 0.5, -FRAC_PI_2, -PI, true);
            let inner_rx = w * (1.0 - adj) * 0.5;
            ops.push(PathOp::CubicTo(
                cx - inner_rx * 0.5,
                h * 0.78,
                cx - inner_rx * 0.5,
                h * 0.22,
                cx,
                0.0,
            ));
            ops.push(PathOp::Close);
            ops
        }
        "cloud" => vec![
            PathOp::MoveTo(w * 0.22, h * 0.78),
            PathOp::CubicTo(0.0, h * 0.78, 0.0, h * 0.45, w * 0.16, h * 0.40),
            PathOp::CubicTo(w * 0.14, h * 0.18, w * 0.34, h * 0.06, w * 0.48, h * 0.18),
            PathOp::CubicTo(w * 0.58, h * 0.02, w * 0.84, h * 0.08, w * 0.84, h * 0.32),
            PathOp::CubicTo(w * 1.02, h * 0.36, w * 1.02, h * 0.74, w * 0.82, h * 0.78),
            PathOp::CubicTo(w * 0.76, h * 0.96, w * 0.52, h * 0.96, w * 0.46, h * 0.84),
            PathOp::CubicTo(w * 0.36, h * 0.96, w * 0.22, h * 0.90, w * 0.22, h * 0.78),
            PathOp::Close,
        ],
        "irregularSeal1" => polygon_ops(&[
            (w * 0.50, h * 0.16),
            (w * 0.70, 0.0),
            (w * 0.68, h * 0.24),
            (w * 0.94, h * 0.14),
            (w * 0.82, h * 0.38),
            (w, h * 0.48),
            (w * 0.82, h * 0.62),
            (w * 0.96, h * 0.84),
            (w * 0.68, h * 0.76),
            (w * 0.62, h),
            (w * 0.44, h * 0.78),
            (w * 0.22, h * 0.94),
            (w * 0.28, h * 0.68),
            (0.0, h * 0.64),
            (w * 0.20, h * 0.44),
            (w * 0.04, h * 0.22),
            (w * 0.34, h * 0.28),
            (w * 0.38, h * 0.04),
        ]),
        "irregularSeal2" => star_ops(w, h, 14, 0.62),

        // --- Brackets & Braces ---
        "leftBracket" => {
            let r = (h * adj_frac(guides, "adj", 8333, 0.02, 0.45)).min(w);
            let mut ops = vec![PathOp::MoveTo(w, 0.0)];
            ops.push(PathOp::QuadTo(0.0, 0.0, 0.0, r));
            ops.push(PathOp::LineTo(0.0, h - r));
            ops.push(PathOp::QuadTo(0.0, h, w, h));
            ops
        }
        "rightBracket" => {
            let r = (h * adj_frac(guides, "adj", 8333, 0.02, 0.45)).min(w);
            let mut ops = vec![PathOp::MoveTo(0.0, 0.0)];
            ops.push(PathOp::QuadTo(w, 0.0, w, r));
            ops.push(PathOp::LineTo(w, h - r));
            ops.push(PathOp::QuadTo(w, h, 0.0, h));
            ops
        }
        "leftBrace" => {
            let y_mid = h * adj_frac(guides, "adj2", 50000, 0.15, 0.85);
            let r = (h * adj_frac(guides, "adj1", 8333, 0.02, 0.25)).min(w * 0.5);
            let mx = w * 0.5;
            vec![
                PathOp::MoveTo(w, 0.0),
                PathOp::QuadTo(mx, 0.0, mx, r),
                PathOp::LineTo(mx, (y_mid - r).max(r)),
                PathOp::QuadTo(mx, y_mid, 0.0, y_mid),
                PathOp::QuadTo(mx, y_mid, mx, (y_mid + r).min(h - r)),
                PathOp::LineTo(mx, h - r),
                PathOp::QuadTo(mx, h, w, h),
            ]
        }
        "rightBrace" => {
            let y_mid = h * adj_frac(guides, "adj2", 50000, 0.15, 0.85);
            let r = (h * adj_frac(guides, "adj1", 8333, 0.02, 0.25)).min(w * 0.5);
            let mx = w * 0.5;
            vec![
                PathOp::MoveTo(0.0, 0.0),
                PathOp::QuadTo(mx, 0.0, mx, r),
                PathOp::LineTo(mx, (y_mid - r).max(r)),
                PathOp::QuadTo(mx, y_mid, w, y_mid),
                PathOp::QuadTo(mx, y_mid, mx, (y_mid + r).min(h - r)),
                PathOp::LineTo(mx, h - r),
                PathOp::QuadTo(mx, h, 0.0, h),
            ]
        }
        "bracketPair" => {
            let r = min_side * adj_frac(guides, "adj", 16667, 0.04, 0.45);
            vec![
                PathOp::MoveTo(r, 0.0),
                PathOp::QuadTo(0.0, 0.0, 0.0, r),
                PathOp::LineTo(0.0, h - r),
                PathOp::QuadTo(0.0, h, r, h),
                PathOp::MoveTo(w - r, 0.0),
                PathOp::QuadTo(w, 0.0, w, r),
                PathOp::LineTo(w, h - r),
                PathOp::QuadTo(w, h, w - r, h),
            ]
        }
        "bracePair" => {
            let r = min_side * adj_frac(guides, "adj", 8333, 0.03, 0.25);
            let cy = h * 0.5;
            vec![
                PathOp::MoveTo(r * 2.0, 0.0),
                PathOp::QuadTo(r, 0.0, r, r),
                PathOp::LineTo(r, cy - r),
                PathOp::QuadTo(r, cy, 0.0, cy),
                PathOp::QuadTo(r, cy, r, cy + r),
                PathOp::LineTo(r, h - r),
                PathOp::QuadTo(r, h, r * 2.0, h),
                PathOp::MoveTo(w - r * 2.0, 0.0),
                PathOp::QuadTo(w - r, 0.0, w - r, r),
                PathOp::LineTo(w - r, cy - r),
                PathOp::QuadTo(w - r, cy, w, cy),
                PathOp::QuadTo(w - r, cy, w - r, cy + r),
                PathOp::LineTo(w - r, h - r),
                PathOp::QuadTo(w - r, h, w - r * 2.0, h),
            ]
        }

        // --- Block Arrows (all 29) ---
        "rightArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.0, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.0, 1.0);
            let head_w = (min_side * adj2).min(w);
            let shaft_h = h * adj1;
            let y1 = (h - shaft_h) * 0.5;
            let y2 = y1 + shaft_h;
            let xn = w - head_w;
            polygon_ops(&[
                (0.0, y1),
                (xn, y1),
                (xn, 0.0),
                (w, h * 0.5),
                (xn, h),
                (xn, y2),
                (0.0, y2),
            ])
        }
        "leftArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.0, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.0, 1.0);
            let head_w = (min_side * adj2).min(w);
            let shaft_h = h * adj1;
            let y1 = (h - shaft_h) * 0.5;
            let y2 = y1 + shaft_h;
            polygon_ops(&[
                (0.0, h * 0.5),
                (head_w, 0.0),
                (head_w, y1),
                (w, y1),
                (w, y2),
                (head_w, y2),
                (head_w, h),
            ])
        }
        "upArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.0, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.0, 1.0);
            let head_h = (min_side * adj2).min(h);
            let shaft_w = w * adj1;
            let x1 = (w - shaft_w) * 0.5;
            let x2 = x1 + shaft_w;
            polygon_ops(&[
                (w * 0.5, 0.0),
                (w, head_h),
                (x2, head_h),
                (x2, h),
                (x1, h),
                (x1, head_h),
                (0.0, head_h),
            ])
        }
        "downArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.0, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.0, 1.0);
            let head_h = (min_side * adj2).min(h);
            let shaft_w = w * adj1;
            let x1 = (w - shaft_w) * 0.5;
            let x2 = x1 + shaft_w;
            let yn = h - head_h;
            polygon_ops(&[
                (x1, 0.0),
                (x2, 0.0),
                (x2, yn),
                (w, yn),
                (w * 0.5, h),
                (0.0, yn),
                (x1, yn),
            ])
        }
        "leftRightArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.0, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.0, 0.5);
            let hw = (min_side * adj2).min(w * 0.5);
            let y1 = (h - h * adj1) * 0.5;
            let y2 = h - y1;
            polygon_ops(&[
                (0.0, h * 0.5),
                (hw, 0.0),
                (hw, y1),
                (w - hw, y1),
                (w - hw, 0.0),
                (w, h * 0.5),
                (w - hw, h),
                (w - hw, y2),
                (hw, y2),
                (hw, h),
            ])
        }
        "upDownArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.0, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.0, 0.5);
            let hh = (min_side * adj2).min(h * 0.5);
            let x1 = (w - w * adj1) * 0.5;
            let x2 = w - x1;
            polygon_ops(&[
                (w * 0.5, 0.0),
                (w, hh),
                (x2, hh),
                (x2, h - hh),
                (w, h - hh),
                (w * 0.5, h),
                (0.0, h - hh),
                (x1, h - hh),
                (x1, hh),
                (0.0, hh),
            ])
        }
        "quadArrow" => {
            let a1 = adj_frac(guides, "adj1", 22500, 0.05, 0.45);
            let a2 = adj_frac(guides, "adj2", 22500, 0.05, 0.45);
            let a3 = adj_frac(guides, "adj3", 22500, 0.05, 0.45);
            let sw = min_side * a1 * 0.5;
            let hw = min_side * a2;
            let hl = min_side * a3;
            let cx = w * 0.5;
            let cy = h * 0.5;
            polygon_ops(&[
                (cx, 0.0),
                (cx + hw, hl),
                (cx + sw, hl),
                (cx + sw, cy - sw),
                (w - hl, cy - sw),
                (w - hl, cy - hw),
                (w, cy),
                (w - hl, cy + hw),
                (w - hl, cy + sw),
                (cx + sw, cy + sw),
                (cx + sw, h - hl),
                (cx + hw, h - hl),
                (cx, h),
                (cx - hw, h - hl),
                (cx - sw, h - hl),
                (cx - sw, cy + sw),
                (hl, cy + sw),
                (hl, cy + hw),
                (0.0, cy),
                (hl, cy - hw),
                (hl, cy - sw),
                (cx - sw, cy - sw),
                (cx - sw, hl),
                (cx - hw, hl),
            ])
        }
        "leftRightUpArrow" => {
            let sw = min_side * adj_frac(guides, "adj1", 25000, 0.05, 0.45) * 0.5;
            let hw = min_side * adj_frac(guides, "adj2", 25000, 0.05, 0.45);
            let hl = min_side * adj_frac(guides, "adj3", 25000, 0.05, 0.45);
            let cx = w * 0.5;
            let cy = h - hw;
            polygon_ops(&[
                (cx, 0.0),
                (cx + hw, hl),
                (cx + sw, hl),
                (cx + sw, cy - sw),
                (w - hl, cy - sw),
                (w - hl, cy - hw),
                (w, cy),
                (w - hl, h),
                (w - hl, cy + sw),
                (hl, cy + sw),
                (hl, h),
                (0.0, cy),
                (hl, cy - hw),
                (hl, cy - sw),
                (cx - sw, cy - sw),
                (cx - sw, hl),
                (cx - hw, hl),
            ])
        }
        "leftUpArrow" => {
            let sw = min_side * adj_frac(guides, "adj1", 25000, 0.05, 0.45);
            let hw = min_side * adj_frac(guides, "adj2", 25000, 0.05, 0.45);
            let hl = min_side * adj_frac(guides, "adj3", 25000, 0.05, 0.45);
            let cx = w - hw;
            let cy = h - hw;
            polygon_ops(&[
                (cx, 0.0),
                (w, hl),
                (cx + sw * 0.5, hl),
                (cx + sw * 0.5, cy + sw * 0.5),
                (hl, cy + sw * 0.5),
                (hl, h),
                (0.0, cy),
                (hl, cy - hw),
                (hl, cy - sw * 0.5),
                (cx - sw * 0.5, cy - sw * 0.5),
                (cx - sw * 0.5, hl),
                (cx - hw, hl),
            ])
        }
        "bentUpArrow" => {
            let sw = min_side * adj_frac(guides, "adj1", 25000, 0.05, 0.45);
            let hw = min_side * adj_frac(guides, "adj2", 25000, 0.05, 0.45);
            let hl = min_side * adj_frac(guides, "adj3", 25000, 0.05, 0.45);
            let cx = w - hw;
            polygon_ops(&[
                (cx, 0.0),
                (w, hl),
                (cx + sw * 0.5, hl),
                (cx + sw * 0.5, h),
                (0.0, h),
                (0.0, h - sw),
                (cx - sw * 0.5, h - sw),
                (cx - sw * 0.5, hl),
                (cx - hw, hl),
            ])
        }
        "bentArrow" => {
            let sw = min_side * adj_frac(guides, "adj1", 25000, 0.05, 0.45);
            let hw = min_side * adj_frac(guides, "adj2", 25000, 0.05, 0.45);
            let hl = min_side * adj_frac(guides, "adj3", 25000, 0.05, 0.45);
            let cy = hw;
            polygon_ops(&[
                (0.0, h),
                (0.0, cy - sw * 0.5),
                (w - hl, cy - sw * 0.5),
                (w - hl, 0.0),
                (w, cy),
                (w - hl, cy + hw),
                (w - hl, cy + sw * 0.5),
                (sw, cy + sw * 0.5),
                (sw, h),
            ])
        }
        "uturnArrow" => {
            let sw = min_side * adj_frac(guides, "adj1", 25000, 0.05, 0.35);
            let hw = min_side * adj_frac(guides, "adj2", 25000, 0.05, 0.35);
            let hl = min_side * adj_frac(guides, "adj3", 25000, 0.05, 0.35);
            let cx = w - hw;
            let top_y = sw;
            let tip_y = h * 0.72;
            polygon_ops(&[
                (0.0, h),
                (0.0, 0.0),
                (cx + sw * 0.5, 0.0),
                (cx + sw * 0.5, tip_y - hl),
                (w, tip_y - hl),
                (cx, tip_y),
                (cx - hw, tip_y - hl),
                (cx - sw * 0.5, tip_y - hl),
                (cx - sw * 0.5, top_y),
                (sw, top_y),
                (sw, h),
            ])
        }
        "stripedRightArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.1, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.1, 0.8);
            let hw = (min_side * adj2).min(w * 0.6);
            let y1 = (h - h * adj1) * 0.5;
            let y2 = h - y1;
            let xn = w - hw;
            let s1 = w * 0.05;
            let s2 = w * 0.12;
            let s3 = w * 0.22;
            let mut ops = rect_path_ops(0.0, y1, s1, y2 - y1);
            ops.extend(rect_path_ops(s2, y1, s1 * 1.4, y2 - y1));
            ops.extend(polygon_ops(&[
                (s3, y1),
                (xn, y1),
                (xn, 0.0),
                (w, h * 0.5),
                (xn, h),
                (xn, y2),
                (s3, y2),
            ]));
            ops
        }
        "notchedRightArrow" => {
            let adj1 = adj_frac(guides, "adj1", 50000, 0.1, 1.0);
            let adj2 = adj_frac(guides, "adj2", 50000, 0.1, 0.9);
            let hw = (min_side * adj2).min(w);
            let y1 = (h - h * adj1) * 0.5;
            let y2 = h - y1;
            let xn = w - hw;
            let notch = (w - hw).min(h * 0.25);
            polygon_ops(&[
                (0.0, y1),
                (xn, y1),
                (xn, 0.0),
                (w, h * 0.5),
                (xn, h),
                (xn, y2),
                (0.0, y2),
                (notch, h * 0.5),
            ])
        }
        "rightArrowCallout" => {
            let bx = w * adj_frac(guides, "adj4", 65000, 0.2, 0.85);
            let sw = h * adj_frac(guides, "adj1", 25000, 0.08, 0.6);
            let hw = h * adj_frac(guides, "adj2", 25000, 0.10, 0.48);
            let hl = (w - bx) * 0.55;
            let cy = h * 0.5;
            polygon_ops(&[
                (0.0, 0.0),
                (bx, 0.0),
                (bx, cy - sw * 0.5),
                (w - hl, cy - sw * 0.5),
                (w - hl, cy - hw),
                (w, cy),
                (w - hl, cy + hw),
                (w - hl, cy + sw * 0.5),
                (bx, cy + sw * 0.5),
                (bx, h),
                (0.0, h),
            ])
        }
        "leftArrowCallout" => {
            let bx = w * (1.0 - adj_frac(guides, "adj4", 65000, 0.2, 0.85));
            let sw = h * adj_frac(guides, "adj1", 25000, 0.08, 0.6);
            let hw = h * adj_frac(guides, "adj2", 25000, 0.10, 0.48);
            let hl = bx * 0.55;
            let cy = h * 0.5;
            polygon_ops(&[
                (bx, 0.0),
                (w, 0.0),
                (w, h),
                (bx, h),
                (bx, cy + sw * 0.5),
                (hl, cy + sw * 0.5),
                (hl, cy + hw),
                (0.0, cy),
                (hl, cy - hw),
                (hl, cy - sw * 0.5),
                (bx, cy - sw * 0.5),
            ])
        }
        "upArrowCallout" => {
            let by = h * (1.0 - adj_frac(guides, "adj4", 65000, 0.2, 0.85));
            let sw = w * adj_frac(guides, "adj1", 25000, 0.08, 0.6);
            let hw = w * adj_frac(guides, "adj2", 25000, 0.10, 0.48);
            let hl = by * 0.55;
            let cx = w * 0.5;
            polygon_ops(&[
                (cx, 0.0),
                (cx + hw, hl),
                (cx + sw * 0.5, hl),
                (cx + sw * 0.5, by),
                (w, by),
                (w, h),
                (0.0, h),
                (0.0, by),
                (cx - sw * 0.5, by),
                (cx - sw * 0.5, hl),
                (cx - hw, hl),
            ])
        }
        "downArrowCallout" => {
            let by = h * adj_frac(guides, "adj4", 65000, 0.2, 0.85);
            let sw = w * adj_frac(guides, "adj1", 25000, 0.08, 0.6);
            let hw = w * adj_frac(guides, "adj2", 25000, 0.10, 0.48);
            let hl = (h - by) * 0.55;
            let cx = w * 0.5;
            polygon_ops(&[
                (0.0, 0.0),
                (w, 0.0),
                (w, by),
                (cx + sw * 0.5, by),
                (cx + sw * 0.5, h - hl),
                (cx + hw, h - hl),
                (cx, h),
                (cx - hw, h - hl),
                (cx - sw * 0.5, h - hl),
                (cx - sw * 0.5, by),
                (0.0, by),
            ])
        }
        "leftRightArrowCallout" => {
            let m = w * 0.22;
            let hl = m * 0.55;
            let sw = h * 0.24;
            let hw = h * 0.24;
            let cy = h * 0.5;
            polygon_ops(&[
                (m, 0.0),
                (w - m, 0.0),
                (w - m, cy - sw * 0.5),
                (w - hl, cy - sw * 0.5),
                (w - hl, cy - hw),
                (w, cy),
                (w - hl, cy + hw),
                (w - hl, cy + sw * 0.5),
                (w - m, cy + sw * 0.5),
                (w - m, h),
                (m, h),
                (m, cy + sw * 0.5),
                (hl, cy + sw * 0.5),
                (hl, cy + hw),
                (0.0, cy),
                (hl, cy - hw),
                (hl, cy - sw * 0.5),
                (m, cy - sw * 0.5),
            ])
        }
        "upDownArrowCallout" => {
            let m = h * 0.22;
            let hl = m * 0.55;
            let sw = w * 0.24;
            let hw = w * 0.24;
            let cx = w * 0.5;
            polygon_ops(&[
                (cx, 0.0),
                (cx + hw, hl),
                (cx + sw * 0.5, hl),
                (cx + sw * 0.5, m),
                (w, m),
                (w, h - m),
                (cx + sw * 0.5, h - m),
                (cx + sw * 0.5, h - hl),
                (cx + hw, h - hl),
                (cx, h),
                (cx - hw, h - hl),
                (cx - sw * 0.5, h - hl),
                (cx - sw * 0.5, h - m),
                (0.0, h - m),
                (0.0, m),
                (cx - sw * 0.5, m),
                (cx - sw * 0.5, hl),
                (cx - hw, hl),
            ])
        }
        "quadArrowCallout" => {
            let mx = w * 0.22;
            let my = h * 0.22;
            let hlx = mx * 0.55;
            let hly = my * 0.55;
            let swx = w * 0.12;
            let swy = h * 0.12;
            let hwx = w * 0.16;
            let hwy = h * 0.16;
            let cx = w * 0.5;
            let cy = h * 0.5;
            polygon_ops(&[
                (cx, 0.0),
                (cx + hwx, hly),
                (cx + swx, hly),
                (cx + swx, my),
                (w - mx, my),
                (w - mx, cy - swy),
                (w - hlx, cy - swy),
                (w - hlx, cy - hwy),
                (w, cy),
                (w - hlx, cy + hwy),
                (w - hlx, cy + swy),
                (w - mx, cy + swy),
                (w - mx, h - my),
                (cx + swx, h - my),
                (cx + swx, h - hly),
                (cx + hwx, h - hly),
                (cx, h),
                (cx - hwx, h - hly),
                (cx - swx, h - hly),
                (cx - swx, h - my),
                (mx, h - my),
                (mx, cy + swy),
                (hlx, cy + swy),
                (hlx, cy + hwy),
                (0.0, cy),
                (hlx, cy - hwy),
                (hlx, cy - swy),
                (mx, cy - swy),
                (mx, my),
                (cx - swx, my),
                (cx - swx, hly),
                (cx - hwx, hly),
            ])
        }
        "circularArrow" => build_circular_arrow(w, h, guides, false, false),
        "leftCircularArrow" => build_circular_arrow(w, h, guides, false, true),
        "leftRightCircularArrow" => build_circular_arrow(w, h, guides, true, false),
        "curvedRightArrow" => build_curved_block_arrow(w, h, "right", guides),
        "curvedLeftArrow" => build_curved_block_arrow(w, h, "left", guides),
        "curvedUpArrow" => build_curved_block_arrow(w, h, "up", guides),
        "curvedDownArrow" => build_curved_block_arrow(w, h, "down", guides),
        "swooshArrow" => vec![
            PathOp::MoveTo(0.0, h),
            PathOp::CubicTo(w * 0.12, h * 0.35, w * 0.42, h * 0.18, w * 0.72, h * 0.22),
            PathOp::LineTo(w * 0.68, 0.0),
            PathOp::LineTo(w, h * 0.30),
            PathOp::LineTo(w * 0.74, h * 0.62),
            PathOp::LineTo(w * 0.73, h * 0.42),
            PathOp::CubicTo(w * 0.45, h * 0.40, w * 0.22, h * 0.62, 0.0, h),
            PathOp::Close,
        ],

        // --- Callouts (16) ---
        "callout1" => build_line_callout(w, h, guides, 1, false, false),
        "callout2" => build_line_callout(w, h, guides, 2, false, false),
        "callout3" => build_line_callout(w, h, guides, 3, false, false),
        "accentCallout1" => build_line_callout(w, h, guides, 1, true, false),
        "accentCallout2" => build_line_callout(w, h, guides, 2, true, false),
        "accentCallout3" => build_line_callout(w, h, guides, 3, true, false),
        "borderCallout1" => build_line_callout(w, h, guides, 1, false, true),
        "borderCallout2" => build_line_callout(w, h, guides, 2, false, true),
        "borderCallout3" => build_line_callout(w, h, guides, 3, false, true),
        "accentBorderCallout1" => build_line_callout(w, h, guides, 1, true, true),
        "accentBorderCallout2" => build_line_callout(w, h, guides, 2, true, true),
        "accentBorderCallout3" => build_line_callout(w, h, guides, 3, true, true),
        "wedgeRectCallout" => build_wedge_callout(w, h, 0.0, guides),
        "wedgeRoundRectCallout" => {
            let r = min_side * adj_frac(guides, "adj3", 16667, 0.0, 0.35);
            build_wedge_callout(w, h, r, guides)
        }
        "wedgeEllipseCallout" => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let tx = cx + w * adj_frac(guides, "adj1", -20833, -2.0, 2.0);
            let ty = cy + h * adj_frac(guides, "adj2", 62500, -2.0, 2.0);
            let ang = (ty - cy).atan2(tx - cx);
            let half_gap = 0.22;
            let mut ops = Vec::new();
            append_elliptical_arc(
                &mut ops,
                cx,
                cy,
                cx,
                cy,
                ang + half_gap,
                TAU - 2.0 * half_gap,
                true,
            );
            ops.push(PathOp::LineTo(tx, ty));
            ops.push(PathOp::Close);
            ops
        }
        "cloudCallout" => {
            let mut ops = build_preset_shape_ops("cloud", guides, w, h);
            let cx = w * 0.5;
            let cy = h * 0.5;
            let tx = cx + w * adj_frac(guides, "adj1", -20833, -2.0, 2.0);
            let ty = cy + h * adj_frac(guides, "adj2", 62500, -2.0, 2.0);
            let r1 = min_side * 0.065;
            let r2 = min_side * 0.045;
            let r3 = min_side * 0.028;
            ops.extend(ellipse_ops(
                cx + (tx - cx) * 0.60,
                cy + (ty - cy) * 0.60,
                r1,
                r1,
                true,
            ));
            ops.extend(ellipse_ops(
                cx + (tx - cx) * 0.80,
                cy + (ty - cy) * 0.80,
                r2,
                r2,
                true,
            ));
            ops.extend(ellipse_ops(tx, ty, r3, r3, true));
            ops
        }

        // --- Ribbons, Scrolls & Waves ---
        "ribbon" => {
            let side_w = w * 0.16;
            let body_h = h * 0.72;
            let y_top = h - body_h;
            let mut ops = polygon_ops(&[
                (0.0, 0.0),
                (side_w * 1.4, 0.0),
                (side_w * 1.4, y_top),
                (w - side_w * 1.4, y_top),
                (w - side_w * 1.4, 0.0),
                (w, 0.0),
                (w - side_w * 0.6, body_h * 0.5),
                (w, body_h),
                (w - side_w, body_h),
                (w - side_w, h),
                (side_w, h),
                (side_w, body_h),
                (0.0, body_h),
                (side_w * 0.6, body_h * 0.5),
            ]);
            ops.push(PathOp::MoveTo(side_w, y_top));
            ops.push(PathOp::LineTo(side_w, h));
            ops.push(PathOp::MoveTo(w - side_w, y_top));
            ops.push(PathOp::LineTo(w - side_w, h));
            ops
        }
        "ribbon2" => {
            let side_w = w * 0.16;
            let body_h = h * 0.72;
            let y_bot = h - body_h;
            polygon_ops(&[
                (side_w, 0.0),
                (w - side_w, 0.0),
                (w - side_w, y_bot),
                (w, y_bot),
                (w - side_w * 0.6, y_bot + body_h * 0.5),
                (w, h),
                (w - side_w * 1.4, h),
                (w - side_w * 1.4, body_h),
                (side_w * 1.4, body_h),
                (side_w * 1.4, h),
                (0.0, h),
                (side_w * 0.6, y_bot + body_h * 0.5),
                (0.0, y_bot),
                (side_w, y_bot),
            ])
        }
        "ellipseRibbon" => vec![
            PathOp::MoveTo(0.0, h * 0.15),
            PathOp::QuadTo(w * 0.5, h * 0.40, w, h * 0.15),
            PathOp::LineTo(w * 0.90, h * 0.45),
            PathOp::LineTo(w, h * 0.75),
            PathOp::QuadTo(w * 0.5, h * 1.0, 0.0, h * 0.75),
            PathOp::LineTo(w * 0.10, h * 0.45),
            PathOp::Close,
        ],
        "ellipseRibbon2" => vec![
            PathOp::MoveTo(0.0, h * 0.30),
            PathOp::QuadTo(w * 0.5, 0.0, w, h * 0.30),
            PathOp::LineTo(w * 0.90, h * 0.60),
            PathOp::LineTo(w, h * 0.90),
            PathOp::QuadTo(w * 0.5, h * 0.60, 0.0, h * 0.90),
            PathOp::LineTo(w * 0.10, h * 0.60),
            PathOp::Close,
        ],
        "leftRightRibbon" => polygon_ops(&[
            (w * 0.12, h * 0.20),
            (w * 0.88, h * 0.20),
            (w * 0.88, 0.0),
            (w, h * 0.5),
            (w * 0.88, h),
            (w * 0.88, h * 0.80),
            (w * 0.12, h * 0.80),
            (w * 0.12, h),
            (0.0, h * 0.5),
            (w * 0.12, 0.0),
        ]),
        "verticalScroll" => {
            let r = min_side * adj_frac(guides, "adj", 12500, 0.05, 0.25);
            let mut ops = vec![
                PathOp::MoveTo(r, r),
                PathOp::QuadTo(r, 0.0, r * 2.0, 0.0),
                PathOp::LineTo(w - r, 0.0),
                PathOp::QuadTo(w, 0.0, w, r),
                PathOp::QuadTo(w, r * 2.0, w - r, r * 2.0),
                PathOp::LineTo(w - r, h - r),
                PathOp::QuadTo(w - r, h, w - r * 2.0, h),
                PathOp::LineTo(r, h),
                PathOp::QuadTo(0.0, h, 0.0, h - r),
                PathOp::QuadTo(0.0, h - r * 2.0, r, h - r * 2.0),
                PathOp::Close,
            ];
            ops.extend(ellipse_ops(w - r, r, r * 0.5, r * 0.5, true));
            ops
        }
        "horizontalScroll" => {
            let r = min_side * adj_frac(guides, "adj", 12500, 0.05, 0.25);
            vec![
                PathOp::MoveTo(0.0, r),
                PathOp::QuadTo(0.0, 0.0, r, 0.0),
                PathOp::QuadTo(r * 2.0, 0.0, r * 2.0, r),
                PathOp::LineTo(w - r, r),
                PathOp::LineTo(w - r, 0.0),
                PathOp::QuadTo(w, 0.0, w, r),
                PathOp::LineTo(w, h - r),
                PathOp::QuadTo(w, h, w - r, h),
                PathOp::QuadTo(w - r * 2.0, h, w - r * 2.0, h - r),
                PathOp::LineTo(r, h - r),
                PathOp::LineTo(r, h),
                PathOp::QuadTo(0.0, h, 0.0, h - r),
                PathOp::Close,
            ]
        }
        "wave" => {
            let amp = h * adj_frac(guides, "adj1", 12500, 0.0, 0.25);
            vec![
                PathOp::MoveTo(0.0, amp),
                PathOp::CubicTo(w * 0.33, -amp, w * 0.66, amp * 3.0, w, amp),
                PathOp::LineTo(w, h - amp),
                PathOp::CubicTo(w * 0.66, h + amp, w * 0.33, h - amp * 3.0, 0.0, h - amp),
                PathOp::Close,
            ]
        }
        "doubleWave" => {
            let amp = h * adj_frac(guides, "adj1", 6250, 0.0, 0.18);
            vec![
                PathOp::MoveTo(0.0, amp),
                PathOp::CubicTo(w * 0.16, -amp, w * 0.33, amp * 3.0, w * 0.5, amp),
                PathOp::CubicTo(w * 0.66, -amp, w * 0.83, amp * 3.0, w, amp),
                PathOp::LineTo(w, h - amp),
                PathOp::CubicTo(w * 0.83, h + amp, w * 0.66, h - amp * 3.0, w * 0.5, h - amp),
                PathOp::CubicTo(w * 0.33, h + amp, w * 0.16, h - amp * 3.0, 0.0, h - amp),
                PathOp::Close,
            ]
        }

        // --- Flowchart Shapes (29) ---
        "flowChartAlternateProcess" => {
            let r = min_side * 0.16667;
            styled_rect_ops(w, h, [CornerStyle::Round(r); 4])
        }
        "flowChartInputOutput" => {
            let dx = w * 0.20;
            polygon_ops(&[(dx, 0.0), (w, 0.0), (w - dx, h), (0.0, h)])
        }
        "flowChartPredefinedProcess" => {
            let d = w * 0.125;
            let mut ops = rect_path_ops(0.0, 0.0, w, h);
            ops.push(PathOp::MoveTo(d, 0.0));
            ops.push(PathOp::LineTo(d, h));
            ops.push(PathOp::MoveTo(w - d, 0.0));
            ops.push(PathOp::LineTo(w - d, h));
            ops
        }
        "flowChartInternalStorage" => {
            let dx = w * 0.125;
            let dy = h * 0.125;
            let mut ops = rect_path_ops(0.0, 0.0, w, h);
            ops.push(PathOp::MoveTo(dx, 0.0));
            ops.push(PathOp::LineTo(dx, h));
            ops.push(PathOp::MoveTo(0.0, dy));
            ops.push(PathOp::LineTo(w, dy));
            ops
        }
        "flowChartDocument" => vec![
            PathOp::MoveTo(0.0, 0.0),
            PathOp::LineTo(w, 0.0),
            PathOp::LineTo(w, h * 0.82),
            PathOp::CubicTo(w * 0.66, h * 0.68, w * 0.33, h * 1.12, 0.0, h * 0.88),
            PathOp::Close,
        ],
        "flowChartMultidocument" => {
            let ox = w * 0.08;
            let oy = h * 0.08;
            let mut ops = vec![
                PathOp::MoveTo(0.0, oy * 2.0),
                PathOp::LineTo(w - ox * 2.0, oy * 2.0),
                PathOp::LineTo(w - ox * 2.0, h * 0.86),
                PathOp::CubicTo(
                    (w - ox * 2.0) * 0.66,
                    h * 0.74,
                    (w - ox * 2.0) * 0.33,
                    h * 1.08,
                    0.0,
                    h * 0.90,
                ),
                PathOp::Close,
            ];
            ops.extend(polyline_ops(&[
                (ox, oy * 2.0),
                (ox, oy),
                (w - ox, oy),
                (w - ox, h * 0.78),
                (w - ox * 2.0, h * 0.78),
            ]));
            ops.extend(polyline_ops(&[
                (ox * 2.0, oy),
                (ox * 2.0, 0.0),
                (w, 0.0),
                (w, h * 0.70),
                (w - ox, h * 0.70),
            ]));
            ops
        }
        "flowChartTerminator" => {
            // Exact ECMA-376 `flowChartTerminator`: elliptical side caps with `rx = w * 3472/21600`, `ry = h/2`.
            let rx = (w * (3472.0 / 21600.0)).min(w * 0.5);
            let ry = h * 0.5;
            let kx = rx * KAPPA;
            let ky = ry * KAPPA;
            vec![
                PathOp::MoveTo(rx, 0.0),
                PathOp::LineTo(w - rx, 0.0),
                PathOp::CubicTo(w - rx + kx, 0.0, w, ry - ky, w, ry),
                PathOp::CubicTo(w, ry + ky, w - rx + kx, h, w - rx, h),
                PathOp::LineTo(rx, h),
                PathOp::CubicTo(rx - kx, h, 0.0, ry + ky, 0.0, ry),
                PathOp::CubicTo(0.0, ry - ky, rx - kx, 0.0, rx, 0.0),
                PathOp::Close,
            ]
        }
        "flowChartPreparation" => {
            let dx = w * 0.20;
            polygon_ops(&[
                (dx, 0.0),
                (w - dx, 0.0),
                (w, h * 0.5),
                (w - dx, h),
                (dx, h),
                (0.0, h * 0.5),
            ])
        }
        "flowChartManualInput" => polygon_ops(&[(0.0, h * 0.20), (w, 0.0), (w, h), (0.0, h)]),
        "flowChartManualOperation" => {
            let dx = w * 0.20;
            polygon_ops(&[(0.0, 0.0), (w, 0.0), (w - dx, h), (dx, h)])
        }
        "flowChartOffpageConnector" => polygon_ops(&[
            (0.0, 0.0),
            (w, 0.0),
            (w, h * 0.8),
            (w * 0.5, h),
            (0.0, h * 0.8),
        ]),
        "flowChartPunchedCard" => {
            let s = min_side * 0.20;
            styled_rect_ops(
                w,
                h,
                [
                    CornerStyle::Snip(s),
                    CornerStyle::Square,
                    CornerStyle::Square,
                    CornerStyle::Square,
                ],
            )
        }
        "flowChartPunchedTape" => {
            let amp = h * 0.12;
            vec![
                PathOp::MoveTo(0.0, amp),
                PathOp::CubicTo(w * 0.33, amp * 3.0, w * 0.66, -amp, w, amp),
                PathOp::LineTo(w, h - amp),
                PathOp::CubicTo(w * 0.66, h - amp * 3.0, w * 0.33, h + amp, 0.0, h - amp),
                PathOp::Close,
            ]
        }
        "flowChartSummingJunction" => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let dx = cx * FRAC_1_SQRT_2;
            let dy = cy * FRAC_1_SQRT_2;
            let mut ops = ellipse_ops(cx, cy, cx, cy, true);
            ops.push(PathOp::MoveTo(cx - dx, cy - dy));
            ops.push(PathOp::LineTo(cx + dx, cy + dy));
            ops.push(PathOp::MoveTo(cx + dx, cy - dy));
            ops.push(PathOp::LineTo(cx - dx, cy + dy));
            ops
        }
        "flowChartOr" => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let mut ops = ellipse_ops(cx, cy, cx, cy, true);
            ops.push(PathOp::MoveTo(cx, 0.0));
            ops.push(PathOp::LineTo(cx, h));
            ops.push(PathOp::MoveTo(0.0, cy));
            ops.push(PathOp::LineTo(w, cy));
            ops
        }
        "flowChartCollate" => polygon_ops(&[(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)]),
        "flowChartSort" => {
            let mut ops =
                polygon_ops(&[(w * 0.5, 0.0), (w, h * 0.5), (w * 0.5, h), (0.0, h * 0.5)]);
            ops.push(PathOp::MoveTo(0.0, h * 0.5));
            ops.push(PathOp::LineTo(w, h * 0.5));
            ops
        }
        "flowChartMerge" => polygon_ops(&[(0.0, 0.0), (w, 0.0), (w * 0.5, h)]),
        "flowChartOfflineStorage" => {
            let mut ops = polygon_ops(&[(0.0, 0.0), (w, 0.0), (w * 0.5, h)]);
            ops.push(PathOp::MoveTo(w * 0.1, h * 0.2));
            ops.push(PathOp::LineTo(w * 0.9, h * 0.2));
            ops
        }
        "flowChartOnlineStorage" => {
            let rx = w * 0.16;
            let mut ops = vec![PathOp::MoveTo(rx, 0.0), PathOp::LineTo(w, 0.0)];
            append_elliptical_arc(&mut ops, w, h * 0.5, rx, h * 0.5, -FRAC_PI_2, -PI, false);
            ops.push(PathOp::LineTo(rx, h));
            append_elliptical_arc(&mut ops, rx, h * 0.5, rx, h * 0.5, FRAC_PI_2, PI, false);
            ops.push(PathOp::Close);
            ops
        }
        "flowChartMagneticTape" => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let mut ops = ellipse_ops(cx, cy, cx, cy, true);
            ops.push(PathOp::MoveTo(cx, h));
            ops.push(PathOp::LineTo(w, h));
            ops
        }
        "flowChartMagneticDisk" => {
            let ry = h / 6.0;
            let cx = w * 0.5;
            let mut ops = Vec::new();
            append_elliptical_arc(&mut ops, cx, ry, cx, ry, PI, PI, true);
            ops.push(PathOp::LineTo(w, h - ry));
            append_elliptical_arc(&mut ops, cx, h - ry, cx, ry, 0.0, PI, false);
            ops.push(PathOp::Close);
            append_elliptical_arc(&mut ops, cx, ry, cx, ry, 0.0, PI, true);
            ops
        }
        "flowChartMagneticDrum" => {
            let rx = w * 0.16;
            let cy = h * 0.5;
            let mut ops = Vec::new();
            append_elliptical_arc(&mut ops, rx, cy, rx, cy, FRAC_PI_2, PI, true);
            ops.push(PathOp::LineTo(w - rx, 0.0));
            append_elliptical_arc(&mut ops, w - rx, cy, rx, cy, -FRAC_PI_2, PI, false);
            ops.push(PathOp::Close);
            append_elliptical_arc(&mut ops, w - rx, cy, rx, cy, -FRAC_PI_2, -PI, true);
            ops
        }
        "flowChartDisplay" => {
            let dx = w * 0.18;
            let mut ops = vec![PathOp::MoveTo(0.0, h * 0.5), PathOp::LineTo(dx, 0.0)];
            ops.push(PathOp::LineTo(w - dx, 0.0));
            append_elliptical_arc(
                &mut ops,
                w - dx,
                h * 0.5,
                dx,
                h * 0.5,
                -FRAC_PI_2,
                PI,
                false,
            );
            ops.push(PathOp::LineTo(dx, h));
            ops.push(PathOp::Close);
            ops
        }
        "flowChartDelay" => {
            let rx = w * 0.5;
            let mut ops = vec![PathOp::MoveTo(0.0, 0.0), PathOp::LineTo(rx, 0.0)];
            append_elliptical_arc(&mut ops, rx, h * 0.5, rx, h * 0.5, -FRAC_PI_2, PI, false);
            ops.push(PathOp::LineTo(0.0, h));
            ops.push(PathOp::Close);
            ops
        }

        // --- Action Buttons (12) ---
        "actionButtonBlank"
        | "actionButtonHome"
        | "actionButtonHelp"
        | "actionButtonInformation"
        | "actionButtonForwardNext"
        | "actionButtonBackPrevious"
        | "actionButtonEnd"
        | "actionButtonBeginning"
        | "actionButtonReturn"
        | "actionButtonDocument"
        | "actionButtonSound"
        | "actionButtonMovie" => build_action_button(w, h, name),

        // --- Gears (2) ---
        "gear6" => build_gear_ops(w, h, 6, guides),
        "gear9" => build_gear_ops(w, h, 9, guides),

        // --- Math / Equation Shapes (6) ---
        "mathPlus" => {
            let t = min_side * adj_frac(guides, "adj1", 23520, 0.05, 0.45) * 0.5;
            let m = min_side * 0.14;
            let cx = w * 0.5;
            let cy = h * 0.5;
            polygon_ops(&[
                (cx - t, m),
                (cx + t, m),
                (cx + t, cy - t),
                (w - m, cy - t),
                (w - m, cy + t),
                (cx + t, cy + t),
                (cx + t, h - m),
                (cx - t, h - m),
                (cx - t, cy + t),
                (m, cy + t),
                (m, cy - t),
                (cx - t, cy - t),
            ])
        }
        "mathMinus" => {
            let t = h * adj_frac(guides, "adj1", 23520, 0.05, 0.5);
            let m = w * 0.14;
            rect_path_ops(m, (h - t) * 0.5, (w - 2.0 * m).max(1.0), t)
        }
        "mathMultiply" => {
            let t = min_side * adj_frac(guides, "adj1", 23520, 0.05, 0.40) * 0.5;
            let d = min_side * 0.32;
            let cx = w * 0.5;
            let cy = h * 0.5;
            let s = t * FRAC_1_SQRT_2;
            polygon_ops(&[
                (cx - d + s, cy - d - s),
                (cx, cy - 2.0 * s),
                (cx + d - s, cy - d - s),
                (cx + d + s, cy - d + s),
                (cx + 2.0 * s, cy),
                (cx + d + s, cy + d - s),
                (cx + d - s, cy + d + s),
                (cx, cy + 2.0 * s),
                (cx - d + s, cy + d + s),
                (cx - d - s, cy + d - s),
                (cx - 2.0 * s, cy),
                (cx - d - s, cy - d + s),
            ])
        }
        "mathDivide" => {
            let t = h * adj_frac(guides, "adj1", 23520, 0.05, 0.35);
            let r = min_side * adj_frac(guides, "adj3", 23520, 0.05, 0.25) * 0.5;
            let m = w * 0.14;
            let mut ops = rect_path_ops(m, (h - t) * 0.5, (w - 2.0 * m).max(1.0), t);
            ops.extend(ellipse_ops(w * 0.5, h * 0.22, r, r, true));
            ops.extend(ellipse_ops(w * 0.5, h * 0.78, r, r, true));
            ops
        }
        "mathEqual" => {
            let t = h * adj_frac(guides, "adj1", 23520, 0.05, 0.35);
            let gap = h * adj_frac(guides, "adj2", 11760, 0.04, 0.30);
            let m = w * 0.14;
            let cy = h * 0.5;
            let mut ops = rect_path_ops(m, cy - gap * 0.5 - t, (w - 2.0 * m).max(1.0), t);
            ops.extend(rect_path_ops(m, cy + gap * 0.5, (w - 2.0 * m).max(1.0), t));
            ops
        }
        "mathNotEqual" => {
            let t = h * adj_frac(guides, "adj1", 23520, 0.05, 0.35);
            let gap = h * adj_frac(guides, "adj3", 11760, 0.04, 0.30);
            let m = w * 0.14;
            let cy = h * 0.5;
            let mut ops = rect_path_ops(m, cy - gap * 0.5 - t, (w - 2.0 * m).max(1.0), t);
            ops.extend(rect_path_ops(m, cy + gap * 0.5, (w - 2.0 * m).max(1.0), t));
            let s = t * 0.45;
            ops.extend(polygon_ops(&[
                (w * 0.64 - s, h * 0.10),
                (w * 0.64 + s, h * 0.10),
                (w * 0.36 + s, h * 0.90),
                (w * 0.36 - s, h * 0.90),
            ]));
            ops
        }

        // --- Tabs & Chart Aux Shapes (6) ---
        "cornerTabs" => {
            let d = min_side * 0.25;
            let mut ops = polygon_ops(&[(0.0, 0.0), (d, 0.0), (0.0, d)]);
            ops.extend(polygon_ops(&[(w - d, 0.0), (w, 0.0), (w, d)]));
            ops.extend(polygon_ops(&[(w, h - d), (w, h), (w - d, h)]));
            ops.extend(polygon_ops(&[(0.0, h - d), (d, h), (0.0, h)]));
            ops
        }
        "squareTabs" => {
            let d = min_side * 0.25;
            let mut ops = rect_path_ops(0.0, 0.0, d, d);
            ops.extend(rect_path_ops(w - d, 0.0, d, d));
            ops.extend(rect_path_ops(w - d, h - d, d, d));
            ops.extend(rect_path_ops(0.0, h - d, d, d));
            ops
        }
        "plaqueTabs" => {
            let d = min_side * 0.25;
            let mut ops = Vec::new();
            ops.push(PathOp::MoveTo(0.0, 0.0));
            ops.push(PathOp::LineTo(d, 0.0));
            append_elliptical_arc(&mut ops, 0.0, 0.0, d, d, 0.0, FRAC_PI_2, false);
            ops.push(PathOp::Close);
            ops.push(PathOp::MoveTo(w, 0.0));
            ops.push(PathOp::LineTo(w, d));
            append_elliptical_arc(&mut ops, w, 0.0, d, d, FRAC_PI_2, FRAC_PI_2, false);
            ops.push(PathOp::Close);
            ops.push(PathOp::MoveTo(w, h));
            ops.push(PathOp::LineTo(w - d, h));
            append_elliptical_arc(&mut ops, w, h, d, d, PI, FRAC_PI_2, false);
            ops.push(PathOp::Close);
            ops.push(PathOp::MoveTo(0.0, h));
            ops.push(PathOp::LineTo(0.0, h - d));
            append_elliptical_arc(&mut ops, 0.0, h, d, d, -FRAC_PI_2, FRAC_PI_2, false);
            ops.push(PathOp::Close);
            ops
        }
        "chartX" => {
            let mut ops = rect_path_ops(0.0, 0.0, w, h);
            ops.push(PathOp::MoveTo(0.0, 0.0));
            ops.push(PathOp::LineTo(w, h));
            ops.push(PathOp::MoveTo(w, 0.0));
            ops.push(PathOp::LineTo(0.0, h));
            ops
        }
        "chartStar" => {
            let mut ops = rect_path_ops(0.0, 0.0, w, h);
            ops.push(PathOp::MoveTo(0.0, 0.0));
            ops.push(PathOp::LineTo(w, h));
            ops.push(PathOp::MoveTo(w, 0.0));
            ops.push(PathOp::LineTo(0.0, h));
            ops.push(PathOp::MoveTo(w * 0.5, 0.0));
            ops.push(PathOp::LineTo(w * 0.5, h));
            ops
        }
        "chartPlus" => {
            let mut ops = rect_path_ops(0.0, 0.0, w, h);
            ops.push(PathOp::MoveTo(w * 0.5, 0.0));
            ops.push(PathOp::LineTo(w * 0.5, h));
            ops.push(PathOp::MoveTo(0.0, h * 0.5));
            ops.push(PathOp::LineTo(w, h * 0.5));
            ops
        }

        // Unknown custom/future preset fallback
        _ => rect_path_ops(0.0, 0.0, w, h),
    }
}

/// Build `wedgeRectCallout` (`r == 0`) or `wedgeRoundRectCallout` (`r > 0`) per ECMA-376,
/// attaching the pointer tail to whichever of the 4 edges (`top`, `right`, `bottom`, `left`)
/// the callout target `(tx, ty)` lies outside of.
fn build_wedge_callout(w: f64, h: f64, raw_r: f64, guides: &[(String, i64)]) -> Vec<PathOp> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TailEdge {
        None,
        Top,
        Right,
        Bottom,
        Left,
    }

    let r = raw_r.clamp(0.0, w.min(h) * 0.5);
    let k = r * KAPPA;
    let tx = w * (0.5 + adj_frac(guides, "adj1", -20833, -2.0, 2.0));
    let ty = h * (0.5 + adj_frac(guides, "adj2", 62500, -2.0, 2.0));

    let edge = if tx >= 0.0 && tx <= w && ty >= 0.0 && ty <= h {
        TailEdge::None
    } else {
        let dx_n = (tx - w * 0.5) / w.max(1e-6);
        let dy_n = (ty - h * 0.5) / h.max(1e-6);
        if dy_n.abs() >= dx_n.abs() {
            if dy_n < 0.0 {
                TailEdge::Top
            } else {
                TailEdge::Bottom
            }
        } else if dx_n > 0.0 {
            TailEdge::Right
        } else {
            TailEdge::Left
        }
    };

    let span_h = (w - 2.0 * r).max(0.0);
    let base_w = (w * 0.20).min(span_h);
    let base_l = (tx - base_w * 0.5).clamp(r, r + (span_h - base_w).max(0.0));
    let base_r = base_l + base_w;

    let span_v = (h - 2.0 * r).max(0.0);
    let base_h = (h * 0.20).min(span_v);
    let base_t = (ty - base_h * 0.5).clamp(r, r + (span_v - base_h).max(0.0));
    let base_b = base_t + base_h;

    let mut ops = Vec::with_capacity(20);
    ops.push(PathOp::MoveTo(r, 0.0));

    // Top edge: left -> right
    if edge == TailEdge::Top && base_w > 1e-3 {
        ops.push(PathOp::LineTo(base_l, 0.0));
        ops.push(PathOp::LineTo(tx, ty));
        ops.push(PathOp::LineTo(base_r, 0.0));
    }
    ops.push(PathOp::LineTo(w - r, 0.0));
    if r > 1e-4 {
        ops.push(PathOp::CubicTo(w - r + k, 0.0, w, r - k, w, r));
    }

    // Right edge: top -> bottom
    if edge == TailEdge::Right && base_h > 1e-3 {
        ops.push(PathOp::LineTo(w, base_t));
        ops.push(PathOp::LineTo(tx, ty));
        ops.push(PathOp::LineTo(w, base_b));
    }
    ops.push(PathOp::LineTo(w, h - r));
    if r > 1e-4 {
        ops.push(PathOp::CubicTo(w, h - r + k, w - r + k, h, w - r, h));
    }

    // Bottom edge: right -> left
    if edge == TailEdge::Bottom && base_w > 1e-3 {
        ops.push(PathOp::LineTo(base_r, h));
        ops.push(PathOp::LineTo(tx, ty));
        ops.push(PathOp::LineTo(base_l, h));
    }
    ops.push(PathOp::LineTo(r, h));
    if r > 1e-4 {
        ops.push(PathOp::CubicTo(r - k, h, 0.0, h - r + k, 0.0, h - r));
    }

    // Left edge: bottom -> top
    if edge == TailEdge::Left && base_h > 1e-3 {
        ops.push(PathOp::LineTo(0.0, base_b));
        ops.push(PathOp::LineTo(tx, ty));
        ops.push(PathOp::LineTo(0.0, base_t));
    }
    ops.push(PathOp::LineTo(0.0, r));
    if r > 1e-4 {
        ops.push(PathOp::CubicTo(0.0, r - k, r - k, 0.0, r, 0.0));
    }

    ops.push(PathOp::Close);
    ops
}

// ---------------------------------------------------------------------------
// Shared Arrow Head, Endpoint Extraction, and Path Transform Utilities
// ---------------------------------------------------------------------------

/// Build a filled triangular/stealth/diamond/oval arrowhead at `tip` pointing along `(tip - prev)`.
pub fn build_arrow_head(
    tip: (f64, f64),
    prev: (f64, f64),
    stroke_w_pt: f64,
    kind: &str,
    w_size: &str,
    len_size: &str,
) -> Option<Vec<PathOp>> {
    if kind.is_empty() || kind == "none" {
        return None;
    }
    let dx = tip.0 - prev.0;
    let dy = tip.1 - prev.1;
    let dist = dx.hypot(dy);
    if dist < 1e-6 {
        return None;
    }
    let ux = dx / dist;
    let uy = dy / dist;
    let px = -uy;
    let py = ux;

    let base_w = stroke_w_pt.max(1.0);
    let w_mul = match w_size {
        "sm" => 2.0,
        "lg" => 5.0,
        _ => 3.0,
    };
    let l_mul = match len_size {
        "sm" => 2.5,
        "lg" => 6.0,
        _ => 4.0,
    };
    let half_w = base_w * w_mul * 0.5;
    let len = base_w * l_mul;

    let bx = tip.0 - ux * len;
    let by = tip.1 - uy * len;

    match kind {
        "triangle" | "arrow" => Some(vec![
            PathOp::MoveTo(tip.0, tip.1),
            PathOp::LineTo(bx + px * half_w, by + py * half_w),
            PathOp::LineTo(bx - px * half_w, by - py * half_w),
            PathOp::Close,
        ]),
        "stealth" => {
            let mid_x = tip.0 - ux * len * 0.7;
            let mid_y = tip.1 - uy * len * 0.7;
            Some(vec![
                PathOp::MoveTo(tip.0, tip.1),
                PathOp::LineTo(bx + px * half_w, by + py * half_w),
                PathOp::LineTo(mid_x, mid_y),
                PathOp::LineTo(bx - px * half_w, by - py * half_w),
                PathOp::Close,
            ])
        }
        "diamond" => {
            let cx = tip.0 - ux * len * 0.5;
            let cy = tip.1 - uy * len * 0.5;
            Some(vec![
                PathOp::MoveTo(tip.0, tip.1),
                PathOp::LineTo(cx + px * half_w, cy + py * half_w),
                PathOp::LineTo(bx, by),
                PathOp::LineTo(cx - px * half_w, cy - py * half_w),
                PathOp::Close,
            ])
        }
        "oval" => Some(ellipse_ops(
            tip.0 - ux * half_w,
            tip.1 - uy * half_w,
            half_w,
            half_w,
            true,
        )),
        _ => None,
    }
}

/// Start and end tangent point pairs extracted from an open connector/line path.
#[derive(Debug, Clone, Copy)]
pub struct PathEndpoints {
    pub start: (f64, f64),
    pub next: (f64, f64),
    pub prev: (f64, f64),
    pub end: (f64, f64),
}

/// Extract start and end tangent pairs from a path for connector arrow placement.
pub fn path_endpoints(ops: &[PathOp]) -> Option<PathEndpoints> {
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for op in ops {
        match *op {
            PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => pts.push((x, y)),
            PathOp::QuadTo(x1, y1, x, y) => {
                pts.push((x1, y1));
                pts.push((x, y));
            }
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                pts.push((x1, y1));
                pts.push((x2, y2));
                pts.push((x, y));
            }
            PathOp::Close => {}
        }
    }
    if pts.len() < 2 {
        return None;
    }
    Some(PathEndpoints {
        start: pts[0],
        next: pts[1],
        prev: pts[pts.len() - 2],
        end: pts[pts.len() - 1],
    })
}

/// Transform local shape path ops (`0..w`, `0..h`) into page space `[x0, y0, x0 + w, y0 + h]`
/// with optional flip and clockwise rotation around center.
#[allow(clippy::too_many_arguments)]
pub fn place_shape_ops(
    local_ops: &[PathOp],
    x0: f64,
    y0: f64,
    w: f64,
    h: f64,
    rot_deg: f64,
    flip_h: bool,
    flip_v: bool,
) -> Vec<PathOp> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rad = rot_deg.to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();
    let map_pt = |px: f64, py: f64| -> (f64, f64) {
        let mut lx = px - cx;
        let mut ly = py - cy;
        if flip_h {
            lx = -lx;
        }
        if flip_v {
            ly = -ly;
        }
        let rx = lx * cos_r - ly * sin_r;
        let ry = lx * sin_r + ly * cos_r;
        (x0 + cx + rx, y0 + cy + ry)
    };
    local_ops
        .iter()
        .map(|op| match *op {
            PathOp::MoveTo(x, y) => {
                let (nx, ny) = map_pt(x, y);
                PathOp::MoveTo(nx, ny)
            }
            PathOp::LineTo(x, y) => {
                let (nx, ny) = map_pt(x, y);
                PathOp::LineTo(nx, ny)
            }
            PathOp::QuadTo(x1, y1, x, y) => {
                let (nx1, ny1) = map_pt(x1, y1);
                let (nx, ny) = map_pt(x, y);
                PathOp::QuadTo(nx1, ny1, nx, ny)
            }
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                let (nx1, ny1) = map_pt(x1, y1);
                let (nx2, ny2) = map_pt(x2, y2);
                let (nx, ny) = map_pt(x, y);
                PathOp::CubicTo(nx1, ny1, nx2, ny2, nx, ny)
            }
            PathOp::Close => PathOp::Close,
        })
        .collect()
}
