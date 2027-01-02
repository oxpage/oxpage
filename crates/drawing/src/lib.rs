//! DrawingML & VML inline/floating object geometry, rotation AABB, and `wrapTight` polygon scanline exclusions.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

pub mod preset_shapes;
pub use preset_shapes::{
    ALL_187_PRESET_SHAPES, GuideEnv, PathEndpoints, append_elliptical_arc, build_arrow_head,
    build_preset_shape_ops, path_endpoints, place_shape_ops,
};

use oxpage_model::*;

#[derive(Debug, Clone)]
pub struct ExclusionZone {
    pub wrap: WrapMode,
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    /// Optional `wp:wrapPolygon` vertices in page points (used when `wrap == WrapMode::Tight`).
    pub polygon_pt: Option<Vec<(f64, f64)>>,
    /// Horizontal wrap padding in points for `wrapTight` polygon scanline spans.
    pub dist_l: f64,
    pub dist_r: f64,
}

/// Positioned floating VML/DrawingML shape or textbox on a page.
#[derive(Debug, Clone)]
pub struct PlacedShape {
    pub shape: DocxShape,
    pub bbox_pt: [f64; 4],
}

/// Compute visual bounding box (width, height) in pt, accounting for rotation.
pub fn rotated_extent_pt(drw: &Drawing) -> (f64, f64) {
    let w = emu_to_pt(drw.cx_emu);
    let h = emu_to_pt(drw.cy_emu);
    rotated_dims_pt(w, h, drw.rot_deg)
}

/// Compute rotated AABB `(width, height)` in pt for arbitrary dimensions.
pub fn rotated_dims_pt(w: f64, h: f64, rot_deg: f64) -> (f64, f64) {
    if rot_deg.abs() < 1e-6 {
        return (w, h);
    }
    let rad = rot_deg.to_radians();
    let c = rad.cos().abs();
    let s = rad.sin().abs();
    (w * c + h * s, w * s + h * c)
}

/// Convert OOXML `wp:wrapPolygon` vertices in `0..=21600` normalized coordinates to page points.
pub fn polygon_from_wrap_coords(
    x0: f64,
    y0: f64,
    w: f64,
    h: f64,
    wrap_coords: &[(i64, i64)],
) -> Vec<(f64, f64)> {
    wrap_coords
        .iter()
        .map(|&(wx, wy)| {
            let px = x0 + (wx as f64 / 21600.0) * w;
            let py = y0 + (wy as f64 / 21600.0) * h;
            (px, py)
        })
        .collect()
}

/// Compute the horizontal scanline exclusion interval `[min_x, max_x]` of a closed polygon
/// intersecting the vertical line band `[y_top, y_bottom]`.
///
/// Returns `None` if the polygon does not intersect the vertical band at all.
pub fn scanline_polygon_span(poly: &[(f64, f64)], y_top: f64, y_bottom: f64) -> Option<(f64, f64)> {
    if poly.len() < 3 {
        return None;
    }
    let y_lo = y_top.min(y_bottom);
    let y_hi = y_top.max(y_bottom);
    let y_mid = 0.5 * (y_lo + y_hi);
    let sample_ys = [y_lo, y_mid, y_hi];

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut hit = false;

    let mut acc = |x: f64| {
        if x < min_x {
            min_x = x;
        }
        if x > max_x {
            max_x = x;
        }
        hit = true;
    };

    // Include any polygon vertices falling inside the line's vertical band
    for &(vx, vy) in poly {
        if vy >= y_lo - 1e-6 && vy <= y_hi + 1e-6 {
            acc(vx);
        }
    }

    // Intersect every polygon edge with y_lo, y_mid, and y_hi
    let n = poly.len();
    for i in 0..n {
        let (x0, y0) = poly[i];
        let (x1, y1) = poly[(i + 1) % n];
        let dy = y1 - y0;
        if dy.abs() < 1e-9 {
            if y0 >= y_lo - 1e-6 && y0 <= y_hi + 1e-6 {
                acc(x0);
                acc(x1);
            }
            continue;
        }
        let edge_min_y = y0.min(y1);
        let edge_max_y = y0.max(y1);
        for &sy in &sample_ys {
            if sy >= edge_min_y - 1e-6 && sy <= edge_max_y + 1e-6 {
                let t = ((sy - y0) / dy).clamp(0.0, 1.0);
                acc(x0 + t * (x1 - x0));
            }
        }
    }

    if hit && min_x.is_finite() && max_x.is_finite() {
        Some((min_x, max_x))
    } else {
        None
    }
}

/// Resolve a floating anchor drawing into page coordinates + optional exclusion zone.
pub fn place_floating_drawing(
    drw: &Drawing,
    col_left_pt: f64,
    margin_left_pt: f64,
    margin_top_pt: f64,
    para_top_y_pt: f64,
) -> (LayoutImage, Option<ExclusionZone>) {
    place_floating_drawing_with_polygon(
        drw,
        None,
        col_left_pt,
        margin_left_pt,
        margin_top_pt,
        para_top_y_pt,
    )
}

/// Resolve a floating anchor drawing with an optional `wp:wrapPolygon` (in `0..=21600` wrap units).
pub fn place_floating_drawing_with_polygon(
    drw: &Drawing,
    wrap_polygon: Option<&[(i64, i64)]>,
    col_left_pt: f64,
    margin_left_pt: f64,
    margin_top_pt: f64,
    para_top_y_pt: f64,
) -> (LayoutImage, Option<ExclusionZone>) {
    let (w, h) = rotated_extent_pt(drw);
    let base_x = match drw.rel_h {
        RelFrom::Page | RelFrom::LeftMargin => 0.0,
        RelFrom::Margin => margin_left_pt,
        _ => col_left_pt,
    };
    let base_y = match drw.rel_v {
        RelFrom::Page | RelFrom::TopMargin => 0.0,
        RelFrom::Margin => margin_top_pt,
        _ => para_top_y_pt,
    };
    let x0 = base_x + emu_to_pt(drw.pos_h_emu);
    let y0 = base_y + emu_to_pt(drw.pos_v_emu);
    let x1 = x0 + w;
    let y1 = y0 + h;

    let img = LayoutImage {
        name: drw.rid.clone().unwrap_or_else(|| "drawing".to_string()),
        bbox_pt: [x0, y0, x1, y1],
        width_pt: w,
        height_pt: h,
        rid: drw.rid.clone(),
        behind_doc: drw.behind_doc,
        crop: drw.crop_rect(),
        rot_deg: drw.rot_deg,
        flip_h: drw.flip_h,
        flip_v: drw.flip_v,
    };

    let dist_l = emu_to_pt(drw.dist_l_emu);
    let dist_r = emu_to_pt(drw.dist_r_emu);
    let poly_pt = wrap_polygon
        .filter(|pts| pts.len() >= 3)
        .map(|pts| polygon_from_wrap_coords(x0, y0, w, h, pts));

    let zone = match drw.wrap {
        WrapMode::None => None,
        WrapMode::Square | WrapMode::Tight | WrapMode::TopAndBottom => Some(ExclusionZone {
            wrap: drw.wrap,
            left: x0 - dist_l,
            top: y0 - emu_to_pt(drw.dist_t_emu),
            right: x1 + dist_r,
            bottom: y1 + emu_to_pt(drw.dist_b_emu),
            polygon_pt: poly_pt,
            dist_l,
            dist_r,
        }),
    };

    (img, zone)
}

/// Resolve a floating VML/DrawingML shape or textbox into page coordinates + optional exclusion zone.
pub fn place_floating_shape(
    shape: &DocxShape,
    col_left_pt: f64,
    margin_left_pt: f64,
    margin_top_pt: f64,
    para_top_y_pt: f64,
) -> (PlacedShape, Option<ExclusionZone>) {
    let (w, h) = rotated_dims_pt(shape.width_pt, shape.height_pt, shape.rot_deg);
    let base_x = match shape.rel_h {
        RelFrom::Page | RelFrom::LeftMargin => 0.0,
        RelFrom::Margin => margin_left_pt,
        _ => col_left_pt,
    };
    let base_y = match shape.rel_v {
        RelFrom::Page | RelFrom::TopMargin => 0.0,
        RelFrom::Margin => margin_top_pt,
        _ => para_top_y_pt,
    };
    let x0 = base_x + shape.x_pt;
    let y0 = base_y + shape.y_pt;
    let x1 = x0 + w;
    let y1 = y0 + h;

    let placed = PlacedShape {
        shape: shape.clone(),
        bbox_pt: [x0, y0, x1, y1],
    };

    let poly_pt = if shape.wrap_polygon.len() >= 3 {
        Some(polygon_from_wrap_coords(x0, y0, w, h, &shape.wrap_polygon))
    } else {
        None
    };

    let zone = match shape.wrap {
        WrapMode::None => None,
        WrapMode::Square | WrapMode::Tight | WrapMode::TopAndBottom => Some(ExclusionZone {
            wrap: shape.wrap,
            left: x0 - shape.dist_l_pt,
            top: y0 - shape.dist_t_pt,
            right: x1 + shape.dist_r_pt,
            bottom: y1 + shape.dist_b_pt,
            polygon_pt: poly_pt,
            dist_l: shape.dist_l_pt,
            dist_r: shape.dist_r_pt,
        }),
    };

    (placed, zone)
}

/// Given column bounds and floating exclusions, return usable horizontal segment `(x_start, avail_width)`
/// or an optional Y jump target for `WrapMode::TopAndBottom`.
///
/// For `WrapMode::Tight` with a `polygon_pt`, computes exact per-line scanline intersection
/// `[min_x, max_x]` so text hugs the polygon contour instead of a coarse bounding rectangle.
pub fn constrain_line_for_floats(
    col_left: f64,
    col_right: f64,
    line_top: f64,
    line_bottom: f64,
    zones: &[ExclusionZone],
) -> Result<(f64, f64), f64> {
    let mut left = col_left;
    let mut right = col_right;
    for z in zones {
        if line_bottom <= z.top + 0.01 || line_top >= z.bottom - 0.01 {
            continue;
        }
        if z.wrap == WrapMode::TopAndBottom {
            return Err(z.bottom);
        }
        let (ex_left, ex_right) = if z.wrap == WrapMode::Tight
            && let Some(ref poly) = z.polygon_pt
        {
            match scanline_polygon_span(poly, line_top, line_bottom) {
                Some((min_x, max_x)) => (min_x - z.dist_l, max_x + z.dist_r),
                None => continue,
            }
        } else {
            (z.left, z.right)
        };

        // Square / Tight: pick wider remaining horizontal side
        let left_avail = (ex_left - left).max(0.0);
        let right_avail = (right - ex_right).max(0.0);
        if right_avail >= left_avail {
            left = left.max(ex_right);
        } else {
            right = right.min(ex_left);
        }
    }
    Ok((left, (right - left).max(1.0)))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn wrap_tight_diamond_polygon_scanline_hugs_contour() {
        // Diamond polygon inside a 100x100pt box at (0, 0):
        // top=(10800,0), right=(21600,10800), bottom=(10800,21600), left=(0,10800)
        let diamond_wrap = vec![(10800, 0), (21600, 10800), (10800, 21600), (0, 10800)];
        let poly = polygon_from_wrap_coords(0.0, 0.0, 100.0, 100.0, &diamond_wrap);
        let zone = ExclusionZone {
            wrap: WrapMode::Tight,
            left: 0.0,
            top: 0.0,
            right: 100.0,
            bottom: 100.0,
            polygon_pt: Some(poly),
            dist_l: 0.0,
            dist_r: 0.0,
        };

        // Near top tip (y=5..10): diamond is narrow (x in 40..60), NOT 0..100!
        let (x_top, w_top) =
            constrain_line_for_floats(0.0, 400.0, 5.0, 10.0, std::slice::from_ref(&zone))
                .expect("top line ok");
        assert!(
            (x_top - 60.0).abs() < 0.5,
            "expected tight contour x≈60 near tip, got {x_top}"
        );
        assert!((w_top - 340.0).abs() < 0.5);

        // Near widest middle (y=48..52): diamond reaches x=100
        let (x_mid, w_mid) =
            constrain_line_for_floats(0.0, 400.0, 48.0, 52.0, std::slice::from_ref(&zone))
                .expect("mid line ok");
        assert!(
            (x_mid - 100.0).abs() < 0.5,
            "expected full contour x≈100 at equator, got {x_mid}"
        );
        assert!((w_mid - 300.0).abs() < 0.5);

        // Near bottom tip (y=90..95): narrows back to x≈60
        let (x_bot, _) =
            constrain_line_for_floats(0.0, 400.0, 90.0, 95.0, std::slice::from_ref(&zone))
                .expect("bot line ok");
        assert!(
            (x_bot - 60.0).abs() < 0.5,
            "expected tight contour x≈60 near bottom, got {x_bot}"
        );
        assert!(x_top < x_mid && x_bot < x_mid);
    }

    #[test]
    fn wrap_tight_triangle_skips_non_intersecting_band() {
        // Polygon only occupies y in [20, 80] inside a [0, 100] bounding box
        let poly = vec![(50.0, 20.0), (90.0, 80.0), (10.0, 80.0)];
        assert!(scanline_polygon_span(&poly, 0.0, 15.0).is_none());
        let (mn, mx) = scanline_polygon_span(&poly, 45.0, 55.0).expect("mid intersects");
        assert!(mn > 20.0 && mx < 80.0, "got ({mn}, {mx})");
    }
}
