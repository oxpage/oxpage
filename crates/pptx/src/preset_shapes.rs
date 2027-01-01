//! Re-exports all 187 ECMA-376 DrawingML preset shapes & guide evaluator from `oxpage-drawing`
//! and provides PresentationML-specific `a:custGeom` formula path evaluation.

use crate::model::{CustomFormulaCmd, CustomFormulaPath};
pub use oxpage_drawing::preset_shapes::{
    ALL_187_PRESET_SHAPES, GuideEnv, append_elliptical_arc, build_preset_shape_ops, ellipse_ops,
};
use oxpage_model::PathOp;

/// Evaluate `a:custGeom` paths containing `a:avLst`, `a:gdLst`, and symbolic coordinate expressions.
pub fn evaluate_custom_formula_paths(
    av_lst: &[(String, String)],
    gd_lst: &[(String, String)],
    paths: &[CustomFormulaPath],
    w_pt: f64,
    h_pt: f64,
) -> Vec<PathOp> {
    let mut out = Vec::new();
    for p in paths {
        let coord_w = p.w.filter(|&v| v > 0).map(|v| v as f64).unwrap_or(w_pt);
        let coord_h = p.h.filter(|&v| v > 0).map(|v| v as f64).unwrap_or(h_pt);
        let sx = if coord_w.abs() > 1e-9 {
            w_pt / coord_w
        } else {
            1.0
        };
        let sy = if coord_h.abs() > 1e-9 {
            h_pt / coord_h
        } else {
            1.0
        };

        let mut env = GuideEnv::new(coord_w, coord_h);
        env.eval_guides(av_lst);
        env.eval_guides(gd_lst);

        let mut cur_x = 0.0;
        let mut cur_y = 0.0;
        for cmd in &p.cmds {
            match cmd {
                CustomFormulaCmd::MoveTo(xs, ys) => {
                    cur_x = env.resolve(xs) * sx;
                    cur_y = env.resolve(ys) * sy;
                    out.push(PathOp::MoveTo(cur_x, cur_y));
                }
                CustomFormulaCmd::LnTo(xs, ys) => {
                    cur_x = env.resolve(xs) * sx;
                    cur_y = env.resolve(ys) * sy;
                    out.push(PathOp::LineTo(cur_x, cur_y));
                }
                CustomFormulaCmd::QuadBezTo((x1s, y1s), (xs, ys)) => {
                    let x1 = env.resolve(x1s) * sx;
                    let y1 = env.resolve(y1s) * sy;
                    cur_x = env.resolve(xs) * sx;
                    cur_y = env.resolve(ys) * sy;
                    out.push(PathOp::QuadTo(x1, y1, cur_x, cur_y));
                }
                CustomFormulaCmd::CubicBezTo((x1s, y1s), (x2s, y2s), (xs, ys)) => {
                    let x1 = env.resolve(x1s) * sx;
                    let y1 = env.resolve(y1s) * sy;
                    let x2 = env.resolve(x2s) * sx;
                    let y2 = env.resolve(y2s) * sy;
                    cur_x = env.resolve(xs) * sx;
                    cur_y = env.resolve(ys) * sy;
                    out.push(PathOp::CubicTo(x1, y1, x2, y2, cur_x, cur_y));
                }
                CustomFormulaCmd::ArcTo {
                    w_r,
                    h_r,
                    st_ang,
                    sw_ang,
                } => {
                    let rx = env.resolve(w_r) * sx;
                    let ry = env.resolve(h_r) * sy;
                    let st = (env.resolve(st_ang) / 60000.0).to_radians();
                    let sw = (env.resolve(sw_ang) / 60000.0).to_radians();
                    let cx = cur_x - rx * st.cos();
                    let cy = cur_y - ry * st.sin();
                    let (nx, ny) = append_elliptical_arc(&mut out, cx, cy, rx, ry, st, sw, false);
                    cur_x = nx;
                    cur_y = ny;
                }
                CustomFormulaCmd::Close => {
                    out.push(PathOp::Close);
                }
            }
        }
    }
    out
}
