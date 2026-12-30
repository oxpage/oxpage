//! Coordinate conversion (EMU -> pt), 2D affine group/shape transform stack,
//! DrawingML preset geometries (`a:prstGeom` + `a:avLst`), custom paths (`a:custGeom`),
//! and connector arrowheads.

use crate::model::{CustomPathCmd, GeometrySpec, Transform2D};
use crate::preset_shapes::{
    append_elliptical_arc, build_preset_shape_ops, ellipse_ops, evaluate_custom_formula_paths,
};
use oxpage_model::{Affine2D, PathOp};

pub const EMU_PER_PT: f64 = 12700.0;

#[inline]
pub fn emu_to_pt(emu: i64) -> f64 {
    (emu as f64) / EMU_PER_PT
}

#[inline]
pub fn rot_60k_to_deg(rot_60k: i64) -> f64 {
    (rot_60k as f64) / 60000.0
}

/// Compute the child-coordinate-space to slide-space affine transform for a `p:grpSp`.
///
/// Exact DrawingML mapping:
///   scale_x = grp_ext.cx / ch_ext.cx
///   scale_y = grp_ext.cy / ch_ext.cy
///   child_x' = grp_off.x + (child_x - ch_off.x) * scale_x
///   child_y' = grp_off.y + (child_y - ch_off.y) * scale_y
/// Followed by the group's rotation & flip around the group's center `(grp_off + grp_ext / 2)`,
/// composed recursively with `parent_tf`.
pub fn group_child_transform(parent_tf: Affine2D, grp: &Transform2D) -> Affine2D {
    let gx = emu_to_pt(grp.off_x);
    let gy = emu_to_pt(grp.off_y);
    let gw = emu_to_pt(grp.ext_cx);
    let gh = emu_to_pt(grp.ext_cy);

    let chx = emu_to_pt(grp.ch_off_x.unwrap_or(grp.off_x));
    let chy = emu_to_pt(grp.ch_off_y.unwrap_or(grp.off_y));
    let chw = emu_to_pt(grp.ch_ext_cx.unwrap_or(grp.ext_cx));
    let chh = emu_to_pt(grp.ch_ext_cy.unwrap_or(grp.ext_cy));

    let sx = if chw.abs() > 1e-6 { gw / chw } else { 1.0 };
    let sy = if chh.abs() > 1e-6 { gh / chh } else { 1.0 };

    let c_map = Affine2D::translate(gx, gy)
        .multiply(Affine2D::scale(sx, sy))
        .multiply(Affine2D::translate(-chx, -chy));

    let rot_deg = rot_60k_to_deg(grp.rot_60k);
    let r_grp = Affine2D::around_center(
        gx + gw * 0.5,
        gy + gh * 0.5,
        rot_deg,
        grp.flip_h,
        grp.flip_v,
    );

    parent_tf.multiply(r_grp).multiply(c_map)
}

/// Compute `(total_tf, width_pt, height_pt)` mapping a shape's local `[0..w, 0..h]` coordinates
/// into slide coordinates (including shape offset, rotation, flip, and ancestor group transforms).
pub fn shape_local_to_slide(parent_tf: Affine2D, xfrm: &Transform2D) -> (Affine2D, f64, f64) {
    let x = emu_to_pt(xfrm.off_x);
    let y = emu_to_pt(xfrm.off_y);
    let w = emu_to_pt(xfrm.ext_cx).max(0.0);
    let h = emu_to_pt(xfrm.ext_cy).max(0.0);
    let rot_deg = rot_60k_to_deg(xfrm.rot_60k);

    let local =
        Affine2D::around_center(x + w * 0.5, y + h * 0.5, rot_deg, xfrm.flip_h, xfrm.flip_v)
            .multiply(Affine2D::translate(x, y));
    (parent_tf.multiply(local), w, h)
}

/// Same as `shape_local_to_slide`, but omits the shape's own `flipH`/`flipV` so text stays readable.
pub fn shape_text_to_slide(parent_tf: Affine2D, xfrm: &Transform2D) -> Affine2D {
    let x = emu_to_pt(xfrm.off_x);
    let y = emu_to_pt(xfrm.off_y);
    let w = emu_to_pt(xfrm.ext_cx).max(0.0);
    let h = emu_to_pt(xfrm.ext_cy).max(0.0);
    let rot_deg = rot_60k_to_deg(xfrm.rot_60k);

    let local = Affine2D::around_center(x + w * 0.5, y + h * 0.5, rot_deg, false, false)
        .multiply(Affine2D::translate(x, y));
    let combined = parent_tf.multiply(local);

    // Per ECMA-376 / PowerPoint, `flipH`/`flipV` on a parent group flips shape geometry but
    // never mirrors text glyphs backwards. When the combined transform has a negative determinant
    // (an odd number of reflections inherited from ancestor groups), un-mirror the text frame
    // around its center so glyphs remain upright and readable inside the exact same bounds.
    let det = combined.a * combined.d - combined.b * combined.c;
    if det < 0.0 {
        let unflip_x = combined.a.abs() >= combined.b.abs() && combined.a < 0.0;
        let cancel = if unflip_x {
            Affine2D::around_center(w * 0.5, h * 0.5, 0.0, true, false)
        } else {
            Affine2D::around_center(w * 0.5, h * 0.5, 0.0, false, true)
        };
        combined.multiply(cancel)
    } else {
        combined
    }
}

/// Transform every `PathOp` by `m`.
pub fn transform_ops(ops: &[PathOp], m: Affine2D) -> Vec<PathOp> {
    ops.iter().map(|op| op.transform(m)).collect()
}

/// Extract the rotation angle (degrees) encoded in the linear part of an `Affine2D`.
pub fn affine_rotation_deg(m: Affine2D) -> f64 {
    m.b.atan2(m.a).to_degrees()
}

/// Return true if `m` is purely a translation (no rotation, scale, or shear).
pub fn is_pure_translation(m: Affine2D) -> bool {
    (m.a - 1.0).abs() < 1e-6 && m.b.abs() < 1e-6 && m.c.abs() < 1e-6 && (m.d - 1.0).abs() < 1e-6
}

/// Compute axis-aligned bounding box of a rectangle `[0..w, 0..h]` transformed by `m`.
pub fn transformed_rect_bbox(m: Affine2D, w: f64, h: f64) -> [f64; 4] {
    let corners = [
        m.transform_point(0.0, 0.0),
        m.transform_point(w, 0.0),
        m.transform_point(w, h),
        m.transform_point(0.0, h),
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (cx, cy) in corners {
        min_x = min_x.min(cx);
        min_y = min_y.min(cy);
        max_x = max_x.max(cx);
        max_y = max_y.max(cy);
    }
    [min_x, min_y, max_x, max_y]
}

/// Generate local-coordinate `[0..w, 0..h]` `PathOp`s for any DrawingML `GeometrySpec`.
pub fn build_geometry_ops(geom: &GeometrySpec, w: f64, h: f64) -> Vec<PathOp> {
    if w <= 0.0 && h <= 0.0 {
        return Vec::new();
    }
    match geom {
        GeometrySpec::Preset { name, guides } => build_preset_shape_ops(name, guides, w, h),
        GeometrySpec::Custom { paths } => build_custom_ops(paths, w, h),
        GeometrySpec::CustomFormula {
            av_lst,
            gd_lst,
            paths,
        } => evaluate_custom_formula_paths(av_lst, gd_lst, paths, w, h),
    }
}

fn build_custom_ops(paths: &[crate::model::CustomPath], w: f64, h: f64) -> Vec<PathOp> {
    let mut out = Vec::new();
    for p in paths {
        let sx = match p.w {
            Some(pw) if pw > 0 => w / (pw as f64),
            _ => 1.0 / EMU_PER_PT,
        };
        let sy = match p.h {
            Some(ph) if ph > 0 => h / (ph as f64),
            _ => 1.0 / EMU_PER_PT,
        };
        let mut cur_x = 0.0;
        let mut cur_y = 0.0;
        for cmd in &p.cmds {
            match *cmd {
                CustomPathCmd::MoveTo(x, y) => {
                    cur_x = x * sx;
                    cur_y = y * sy;
                    out.push(PathOp::MoveTo(cur_x, cur_y));
                }
                CustomPathCmd::LnTo(x, y) => {
                    cur_x = x * sx;
                    cur_y = y * sy;
                    out.push(PathOp::LineTo(cur_x, cur_y));
                }
                CustomPathCmd::QuadBezTo((x1, y1), (x, y)) => {
                    cur_x = x * sx;
                    cur_y = y * sy;
                    out.push(PathOp::QuadTo(x1 * sx, y1 * sy, cur_x, cur_y));
                }
                CustomPathCmd::CubicBezTo((x1, y1), (x2, y2), (x, y)) => {
                    cur_x = x * sx;
                    cur_y = y * sy;
                    out.push(PathOp::CubicTo(
                        x1 * sx,
                        y1 * sy,
                        x2 * sx,
                        y2 * sy,
                        cur_x,
                        cur_y,
                    ));
                }
                CustomPathCmd::ArcTo {
                    w_r,
                    h_r,
                    st_ang_deg,
                    sw_ang_deg,
                } => {
                    let rx = w_r * sx;
                    let ry = h_r * sy;
                    let st = st_ang_deg.to_radians();
                    let sw = sw_ang_deg.to_radians();
                    let cx = cur_x - rx * st.cos();
                    let cy = cur_y - ry * st.sin();
                    let (nx, ny) = append_elliptical_arc(&mut out, cx, cy, rx, ry, st, sw, false);
                    cur_x = nx;
                    cur_y = ny;
                }
                CustomPathCmd::Close => {
                    out.push(PathOp::Close);
                }
            }
        }
    }
    out
}

/// Build a filled triangular/stealth/diamond arrowhead at `tip` pointing along `(tip - prev)`.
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

/// Start and end tangent point pairs extracted from a connector path.
#[derive(Debug, Clone, Copy)]
pub struct PathEndpoints {
    pub start: (f64, f64),
    pub next: (f64, f64),
    pub prev: (f64, f64),
    pub end: (f64, f64),
}

/// Extract start and end tangent pairs from a path for connector arrows.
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
