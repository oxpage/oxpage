//! ECMA-376 Chart Trendlines (`<c:trendline>`) and Error Bars (`<c:errBars>`).
//!
//! Pure Rust, zero AGPL, `#![forbid(unsafe_code)]`. Supports linear, exponential, logarithmic,
//! polynomial (degree 2..=6 via Gaussian elimination normal equations), power, and moving-average
//! trendlines (with optional forward/backward forecast, equation label `<c:dispEq/>`, and `R²`
//! `<c:dispRSqr/>`), plus fixed, percentage, standard-deviation, standard-error, and custom
//! error bars (`x` and `y` directions, `both`/`plus`/`minus`, optional end caps).

use crate::{
    AxisScale, ChartSeries, ErrorBarDirection, ErrorBarType, ErrorBarValType, ErrorBarsSpec,
    LabelPlacer, TrendlineKind, TrendlineSpec, emit_data_label, measure_label,
};
use oxpage_font::FontManager;
use oxpage_model::{PathOp, Rgba, SceneCmd, StrokeStyle};

/// Compute `(plus_delta, minus_delta)` in data units for every point index in `values`.
pub(crate) fn compute_error_deltas(spec: &ErrorBarsSpec, values: &[f64]) -> Vec<(f64, f64)> {
    let n = values.len();
    if n == 0 {
        return Vec::new();
    }
    let (plus_all, minus_all): (Vec<f64>, Vec<f64>) = match spec.val_type {
        ErrorBarValType::FixedVal => {
            let v = spec.val.unwrap_or(0.0).abs();
            (vec![v; n], vec![v; n])
        }
        ErrorBarValType::Percentage => {
            let pct = spec.val.unwrap_or(5.0).abs() / 100.0;
            let ds: Vec<f64> = values.iter().map(|v| v.abs() * pct).collect();
            (ds.clone(), ds)
        }
        ErrorBarValType::StdDev => {
            let mult = spec.val.unwrap_or(1.0).abs();
            let sd = sample_std_dev(values) * mult;
            (vec![sd; n], vec![sd; n])
        }
        ErrorBarValType::StdErr => {
            let se = if n > 1 {
                sample_std_dev(values) / (n as f64).sqrt()
            } else {
                0.0
            };
            (vec![se; n], vec![se; n])
        }
        ErrorBarValType::Custom => {
            let p: Vec<f64> = (0..n)
                .map(|i| spec.plus.get(i).copied().unwrap_or(0.0).abs())
                .collect();
            let m: Vec<f64> = (0..n)
                .map(|i| spec.minus.get(i).copied().unwrap_or(0.0).abs())
                .collect();
            (p, m)
        }
    };

    plus_all
        .into_iter()
        .zip(minus_all)
        .map(|(p, m)| match spec.bar_type {
            ErrorBarType::Both => (p, m),
            ErrorBarType::Plus => (p, 0.0),
            ErrorBarType::Minus => (0.0, m),
        })
        .collect()
}

fn sample_std_dev(vals: &[f64]) -> f64 {
    let n = vals.len();
    if n < 2 {
        return 0.0;
    }
    let mean = vals.iter().sum::<f64>() / (n as f64);
    let var = vals
        .iter()
        .map(|&v| {
            let d = v - mean;
            d * d
        })
        .sum::<f64>()
        / ((n - 1) as f64);
    var.max(0.0).sqrt()
}

/// Emit Y-direction error bars for Column/Line/Area/Scatter series points at `anchor_xs[i]`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_vertical_error_bars(
    cmds: &mut Vec<SceneCmd>,
    ser: &ChartSeries,
    anchor_xs: &[f64],
    plot_ys_values: &[f64],
    y_scale: &AxisScale,
    py: f64,
    ph: f64,
    default_color: Rgba,
) {
    for eb in &ser.error_bars {
        if eb.dir != ErrorBarDirection::Y {
            continue;
        }
        let deltas = compute_error_deltas(eb, plot_ys_values);
        let col = eb.color.unwrap_or(default_color);
        let lw = eb.width_pt.unwrap_or(0.9).clamp(0.4, 4.0);
        let cap_half = if eb.no_end_cap { 0.0 } else { 3.2 };
        let y_min_px = py;
        let y_max_px = py + ph;

        for ((&cx, &val), (dp, dm)) in anchor_xs.iter().zip(plot_ys_values).zip(deltas) {
            if dp <= 0.0 && dm <= 0.0 {
                continue;
            }
            let y_hi = (py + ph * (1.0 - y_scale.norm(val + dp))).clamp(y_min_px, y_max_px);
            let y_lo = (py + ph * (1.0 - y_scale.norm(val - dm))).clamp(y_min_px, y_max_px);
            if (y_lo - y_hi).abs() < 0.25 {
                continue;
            }
            emit_tagged_line(cmds, cx, y_hi, cx, y_lo, col, lw, "chart_error_bar");
            if cap_half > 0.0 {
                if dp > 0.0 {
                    emit_tagged_line(
                        cmds,
                        cx - cap_half,
                        y_hi,
                        cx + cap_half,
                        y_hi,
                        col,
                        lw,
                        "chart_error_bar_cap",
                    );
                }
                if dm > 0.0 {
                    emit_tagged_line(
                        cmds,
                        cx - cap_half,
                        y_lo,
                        cx + cap_half,
                        y_lo,
                        col,
                        lw,
                        "chart_error_bar_cap",
                    );
                }
            }
        }
    }
}

/// Emit X-direction error bars (horizontal Bar charts and Scatter X error bars).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_horizontal_error_bars(
    cmds: &mut Vec<SceneCmd>,
    ser: &ChartSeries,
    anchor_ys: &[f64],
    plot_xs_values: &[f64],
    x_scale: &AxisScale,
    px: f64,
    pw: f64,
    default_color: Rgba,
    match_dir: ErrorBarDirection,
) {
    for eb in &ser.error_bars {
        if eb.dir != match_dir {
            continue;
        }
        let deltas = compute_error_deltas(eb, plot_xs_values);
        let col = eb.color.unwrap_or(default_color);
        let lw = eb.width_pt.unwrap_or(0.9).clamp(0.4, 4.0);
        let cap_half = if eb.no_end_cap { 0.0 } else { 3.2 };
        let x_min_px = px;
        let x_max_px = px + pw;

        for ((&cy, &val), (dp, dm)) in anchor_ys.iter().zip(plot_xs_values).zip(deltas) {
            if dp <= 0.0 && dm <= 0.0 {
                continue;
            }
            let x_hi = (px + x_scale.norm(val + dp) * pw).clamp(x_min_px, x_max_px);
            let x_lo = (px + x_scale.norm(val - dm) * pw).clamp(x_min_px, x_max_px);
            if (x_hi - x_lo).abs() < 0.25 {
                continue;
            }
            emit_tagged_line(cmds, x_lo, cy, x_hi, cy, col, lw, "chart_error_bar");
            if cap_half > 0.0 {
                if dp > 0.0 {
                    emit_tagged_line(
                        cmds,
                        x_hi,
                        cy - cap_half,
                        x_hi,
                        cy + cap_half,
                        col,
                        lw,
                        "chart_error_bar_cap",
                    );
                }
                if dm > 0.0 {
                    emit_tagged_line(
                        cmds,
                        x_lo,
                        cy - cap_half,
                        x_lo,
                        cy + cap_half,
                        col,
                        lw,
                        "chart_error_bar_cap",
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_tagged_line(
    cmds: &mut Vec<SceneCmd>,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    color: Rgba,
    width_pt: f64,
    tag: &str,
) {
    cmds.push(SceneCmd::StrokePath {
        ops: vec![PathOp::MoveTo(x0, y0), PathOp::LineTo(x1, y1)],
        stroke: StrokeStyle {
            color,
            width_pt,
            dash: Vec::new(),
            round_cap: false,
        },
        tag: Some(tag.to_string()),
    });
}

enum FittedModel {
    Linear { a: f64, b: f64 },
    Exponential { a: f64, b: f64 },
    Logarithmic { a: f64, b: f64 },
    Power { a: f64, b: f64 },
    Polynomial { coeffs: Vec<f64> },
}

impl FittedModel {
    fn eval(&self, x: f64) -> Option<f64> {
        let y = match self {
            Self::Linear { a, b } => a * x + b,
            Self::Exponential { a, b } => a * (b * x).exp(),
            Self::Logarithmic { a, b } => {
                if x <= 0.0 {
                    return None;
                }
                a * x.ln() + b
            }
            Self::Power { a, b } => {
                if x <= 0.0 {
                    return None;
                }
                a * x.powf(*b)
            }
            Self::Polynomial { coeffs } => {
                let mut acc = 0.0;
                let mut xp = 1.0;
                for &c in coeffs {
                    acc += c * xp;
                    xp *= x;
                }
                acc
            }
        };
        if y.is_finite() { Some(y) } else { None }
    }

    fn equation_text(&self) -> String {
        match self {
            Self::Linear { a, b } => {
                if *b >= 0.0 {
                    format!("y = {a:.2}x + {b:.2}")
                } else {
                    format!("y = {a:.2}x - {:.2}", b.abs())
                }
            }
            Self::Exponential { a, b } => format!("y = {a:.2}e^({b:.3}x)"),
            Self::Logarithmic { a, b } => {
                if *b >= 0.0 {
                    format!("y = {a:.2}ln(x) + {b:.2}")
                } else {
                    format!("y = {a:.2}ln(x) - {:.2}", b.abs())
                }
            }
            Self::Power { a, b } => format!("y = {a:.2}x^{b:.2}"),
            Self::Polynomial { coeffs } => {
                let mut terms = Vec::new();
                for (deg, &c) in coeffs.iter().enumerate().rev() {
                    if deg == 0 {
                        terms.push(format!("{c:.2}"));
                    } else if deg == 1 {
                        terms.push(format!("{c:.2}x"));
                    } else {
                        terms.push(format!("{c:.2}x^{deg}"));
                    }
                }
                format!("y = {}", terms.join(" + "))
            }
        }
    }
}

fn fit_ols_line(xs: &[f64], ys: &[f64]) -> Option<(f64, f64)> {
    let n = xs.len().min(ys.len());
    if n < 2 {
        return None;
    }
    let nf = n as f64;
    let mx = xs.iter().take(n).sum::<f64>() / nf;
    let my = ys.iter().take(n).sum::<f64>() / nf;
    let mut num = 0.0;
    let mut den = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()).take(n) {
        let dx = x - mx;
        num += dx * (y - my);
        den += dx * dx;
    }
    if den.abs() < 1e-15 {
        return None;
    }
    let a = num / den;
    let b = my - a * mx;
    if a.is_finite() && b.is_finite() {
        Some((a, b))
    } else {
        None
    }
}

fn solve_linear_system(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    if n == 0 || a.len() != n {
        return None;
    }
    for col in 0..n {
        let mut pivot = col;
        let mut best = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            if row[col].abs() > best {
                best = row[col].abs();
                pivot = r;
            }
        }
        if best < 1e-14 {
            return None;
        }
        if pivot != col {
            a.swap(col, pivot);
            b.swap(col, pivot);
        }
        let diag = a[col][col];
        for r in (col + 1)..n {
            let factor = a[r][col] / diag;
            a[r][col] = 0.0;
            for c in (col + 1)..n {
                a[r][c] -= factor * a[col][c];
            }
            b[r] -= factor * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum -= a[i][j] * x[j];
        }
        let xi = sum / a[i][i];
        if !xi.is_finite() {
            return None;
        }
        x[i] = xi;
    }
    Some(x)
}

fn fit_trendline_model(spec: &TrendlineSpec, xs: &[f64], ys: &[f64]) -> Option<(FittedModel, f64)> {
    let n = xs.len().min(ys.len());
    if n < 2 {
        return None;
    }
    let model = match spec.kind {
        TrendlineKind::Linear => {
            let (a, b) = fit_ols_line(xs, ys)?;
            FittedModel::Linear { a, b }
        }
        TrendlineKind::Exponential => {
            let mut fx = Vec::with_capacity(n);
            let mut ly = Vec::with_capacity(n);
            for (&x, &y) in xs.iter().zip(ys.iter()).take(n) {
                if y > 0.0 {
                    fx.push(x);
                    ly.push(y.ln());
                }
            }
            let (b, ln_a) = fit_ols_line(&fx, &ly)?;
            FittedModel::Exponential { a: ln_a.exp(), b }
        }
        TrendlineKind::Logarithmic => {
            let mut lx = Vec::with_capacity(n);
            let mut fy = Vec::with_capacity(n);
            for (&x, &y) in xs.iter().zip(ys.iter()).take(n) {
                if x > 0.0 {
                    lx.push(x.ln());
                    fy.push(y);
                }
            }
            let (a, b) = fit_ols_line(&lx, &fy)?;
            FittedModel::Logarithmic { a, b }
        }
        TrendlineKind::Power => {
            let mut lx = Vec::with_capacity(n);
            let mut ly = Vec::with_capacity(n);
            for (&x, &y) in xs.iter().zip(ys.iter()).take(n) {
                if x > 0.0 && y > 0.0 {
                    lx.push(x.ln());
                    ly.push(y.ln());
                }
            }
            let (b, ln_a) = fit_ols_line(&lx, &ly)?;
            FittedModel::Power { a: ln_a.exp(), b }
        }
        TrendlineKind::Polynomial => {
            let deg = spec.order.clamp(2, 6).min(n.saturating_sub(1));
            let m = deg + 1;
            let mut mat = vec![vec![0.0; m]; m];
            let mut rhs = vec![0.0; m];
            for (&x, &y) in xs.iter().zip(ys.iter()).take(n) {
                let mut pows = vec![1.0; 2 * m];
                for k in 1..(2 * m) {
                    pows[k] = pows[k - 1] * x;
                }
                for r in 0..m {
                    for c in 0..m {
                        mat[r][c] += pows[r + c];
                    }
                    rhs[r] += pows[r] * y;
                }
            }
            let coeffs = solve_linear_system(mat, rhs)?;
            FittedModel::Polynomial { coeffs }
        }
        TrendlineKind::MovingAvg => return None,
    };

    // Compute R² on original `(xs, ys)`
    let my = ys.iter().take(n).sum::<f64>() / (n as f64);
    let mut ss_tot = 0.0;
    let mut ss_res = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()).take(n) {
        let Some(yp) = model.eval(x) else {
            continue;
        };
        let dt = y - my;
        let dr = y - yp;
        ss_tot += dt * dt;
        ss_res += dr * dr;
    }
    let r2 = if ss_tot > 1e-15 {
        (1.0 - ss_res / ss_tot).clamp(0.0, 1.0)
    } else {
        1.0
    };
    Some((model, r2))
}

/// Emit all `<c:trendline>` curves (plus optional equation & `R²` labels) for a series plotted on
/// a Cartesian `(x_to_px, y_scale)` canvas (works for Column, Line, Area, and Scatter charts).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_series_trendlines<F>(
    cmds: &mut Vec<SceneCmd>,
    label_placer: &mut LabelPlacer,
    ser: &ChartSeries,
    data_xs: &[f64],
    data_ys: &[f64],
    x_to_px: F,
    y_scale: &AxisScale,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    default_color: Rgba,
    label_fs: f64,
    fonts: &mut FontManager,
) where
    F: Fn(f64) -> f64,
{
    let n = data_xs.len().min(data_ys.len());
    if n < 2 || ser.trendlines.is_empty() {
        return;
    }

    for tl in &ser.trendlines {
        let col = tl.color.unwrap_or(default_color);
        let lw = tl.width_pt.unwrap_or(1.5).clamp(0.5, 5.0);
        let dash = if tl.dashed {
            vec![4.0, 3.0]
        } else {
            Vec::new()
        };

        if tl.kind == TrendlineKind::MovingAvg {
            let period = tl.period.clamp(2, n);
            let mut ops = Vec::new();
            let mut started = false;
            for i in (period - 1)..n {
                let avg: f64 = data_ys[(i + 1 - period)..=i].iter().sum::<f64>() / (period as f64);
                let sx = x_to_px(data_xs[i]).clamp(px, px + pw);
                let sy = (py + ph * (1.0 - y_scale.norm(avg))).clamp(py, py + ph);
                if !started {
                    ops.push(PathOp::MoveTo(sx, sy));
                    started = true;
                } else {
                    ops.push(PathOp::LineTo(sx, sy));
                }
            }
            if ops.len() >= 2 {
                cmds.push(SceneCmd::StrokePath {
                    ops,
                    stroke: StrokeStyle {
                        color: col,
                        width_pt: lw,
                        dash,
                        round_cap: true,
                    },
                    tag: Some("chart_trendline".to_string()),
                });
            }
            continue;
        }

        let Some((fitted, r2)) = fit_trendline_model(tl, data_xs, data_ys) else {
            continue;
        };
        let min_x = data_xs.iter().copied().fold(f64::INFINITY, f64::min);
        let max_x = data_xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let start_x = min_x - tl.backward.max(0.0);
        let end_x = max_x + tl.forward.max(0.0);
        if !start_x.is_finite() || !end_x.is_finite() || end_x <= start_x {
            continue;
        }

        let samples: usize = match tl.kind {
            TrendlineKind::Linear => 2,
            _ => 48,
        };
        let mut ops = Vec::with_capacity(samples + 1);
        let mut last_pt: Option<(f64, f64)> = None;
        for step in 0..=samples {
            let t = (step as f64) / (samples as f64);
            let xv = start_x + t * (end_x - start_x);
            let Some(yv) = fitted.eval(xv) else {
                continue;
            };
            let sx = x_to_px(xv).clamp(px, px + pw);
            let sy = (py + ph * (1.0 - y_scale.norm(yv))).clamp(py, py + ph);
            if ops.is_empty() {
                ops.push(PathOp::MoveTo(sx, sy));
            } else {
                ops.push(PathOp::LineTo(sx, sy));
            }
            last_pt = Some((sx, sy));
        }

        if ops.len() >= 2 {
            cmds.push(SceneCmd::StrokePath {
                ops,
                stroke: StrokeStyle {
                    color: col,
                    width_pt: lw,
                    dash,
                    round_cap: true,
                },
                tag: Some("chart_trendline".to_string()),
            });

            if (tl.disp_eq || tl.disp_r_sqr)
                && let Some((lx_end, ly_end)) = last_pt
            {
                let mut parts = Vec::new();
                if tl.disp_eq {
                    parts.push(fitted.equation_text());
                }
                if tl.disp_r_sqr {
                    parts.push(format!("R² = {r2:.4}"));
                }
                let lbl = parts.join("  ");
                let fs = (label_fs * 0.92).max(7.5);
                let lw_pt = measure_label(&lbl, fs, false, fonts);
                let lx = (lx_end - lw_pt - 4.0).clamp(px + 2.0, (px + pw - lw_pt - 2.0).max(px));
                let ly = (ly_end - 6.0).clamp(py + fs + 2.0, py + ph - 4.0);
                emit_data_label(cmds, label_placer, lbl, lx, ly, fs, col, fonts);
            }
        }
    }
}
