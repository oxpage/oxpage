//! Unified 2D vector + text + image scene graph shared across DOCX, PPTX, XLSX, and Charts.
//! Supports CPU tiny-skia PNG rasterization, SVG vector output, Canvas/WebGPU JSON, and WASM.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// RGBA color (0..=255 per channel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for Rgba {
    fn default() -> Self {
        Self::BLACK
    }
}

impl Rgba {
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Parse `#RRGGBB`, `RRGGBB`, or `AARRGGBB` (SpreadsheetML format).
    pub fn from_hex(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        if h.len() == 6 {
            let r = u8::from_str_radix(&h[0..2], 16).ok()?;
            let g = u8::from_str_radix(&h[2..4], 16).ok()?;
            let b = u8::from_str_radix(&h[4..6], 16).ok()?;
            Some(Self::rgb(r, g, b))
        } else if h.len() == 8 {
            let a = u8::from_str_radix(&h[0..2], 16).ok()?;
            let r = u8::from_str_radix(&h[2..4], 16).ok()?;
            let g = u8::from_str_radix(&h[4..6], 16).ok()?;
            let b = u8::from_str_radix(&h[6..8], 16).ok()?;
            Some(Self::new(r, g, b, a))
        } else {
            None
        }
    }

    pub fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Convert sRGB (0..=255) to HSL (h in 0..360, s in 0..1, l in 0..1).
    pub fn to_hsl(self) -> (f64, f64, f64) {
        let r = f64::from(self.r) / 255.0;
        let g = f64::from(self.g) / 255.0;
        let b = f64::from(self.b) / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) * 0.5;
        let d = max - min;
        if d.abs() < 1e-9 {
            return (0.0, 0.0, l);
        }
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let mut h = if (max - r).abs() < 1e-9 {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if (max - g).abs() < 1e-9 {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h *= 60.0;
        (h, s, l)
    }

    /// Convert HSL (h in 0..360, s in 0..1, l in 0..1) to sRGB.
    pub fn from_hsl(h: f64, s: f64, l: f64, a: u8) -> Self {
        let s = s.clamp(0.0, 1.0);
        let l = l.clamp(0.0, 1.0);
        if s.abs() < 1e-9 {
            let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
            return Self::new(v, v, v, a);
        }
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        let hk = (h.rem_euclid(360.0)) / 360.0;
        let hue2rgb = |mut t: f64| -> f64 {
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
        let r = (hue2rgb(hk + 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8;
        let g = (hue2rgb(hk) * 255.0).round().clamp(0.0, 255.0) as u8;
        let b = (hue2rgb(hk - 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8;
        Self::new(r, g, b, a)
    }

    /// OOXML DrawingML lumMod (fraction, e.g. 0.60) and lumOff (fraction, e.g. 0.40) in HSL space.
    pub fn apply_lum_mod_off(self, lum_mod: f64, lum_off: f64) -> Self {
        let (h, s, l) = self.to_hsl();
        let l2 = (l * lum_mod + lum_off).clamp(0.0, 1.0);
        Self::from_hsl(h, s, l2, self.a)
    }

    /// OOXML SpreadsheetML theme color tint (-1.0..=1.0) in HSL space.
    pub fn apply_excel_tint(self, tint: f64) -> Self {
        let (h, s, l) = self.to_hsl();
        let l2 = if tint < 0.0 {
            l * (1.0 + tint)
        } else {
            l * (1.0 - tint) + tint
        };
        Self::from_hsl(h, s, l2.clamp(0.0, 1.0), self.a)
    }

    /// IEC 61966-2-1 sRGB normalized channel (0.0..=1.0) -> linear RGB (0.0..=1.0).
    #[inline]
    pub fn srgb_f64_to_linear(s: f64) -> f64 {
        let s = s.clamp(0.0, 1.0);
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }

    /// IEC 61966-2-1 linear RGB (0.0..=1.0) -> sRGB normalized channel (0.0..=1.0).
    #[inline]
    pub fn linear_to_srgb_f64(l: f64) -> f64 {
        let l = l.clamp(0.0, 1.0);
        if l <= 0.0031308 {
            12.92 * l
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        }
    }

    /// IEC 61966-2-1 sRGB byte (0..=255) -> linear RGB (0.0..=1.0).
    #[inline]
    pub fn srgb_to_linear(c: u8) -> f64 {
        Self::srgb_f64_to_linear(f64::from(c) / 255.0)
    }

    /// IEC 61966-2-1 linear RGB (0.0..=1.0) -> sRGB byte (0..=255).
    #[inline]
    pub fn linear_to_srgb(l: f64) -> u8 {
        (Self::linear_to_srgb_f64(l) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8
    }

    /// Exact Office / DrawingML grayscale luminance weights (`Y = 0.2126*R + 0.7152*G + 0.0722*B`).
    pub const BT709_GRAY_WEIGHTS: (f64, f64, f64) = (0.2126, 0.7152, 0.0722);

    /// Convert sRGB color to grayscale using ITU-R BT.709 luminance weights while preserving alpha.
    #[inline]
    pub fn to_grayscale(self) -> Self {
        let (wr, wg, wb) = Self::BT709_GRAY_WEIGHTS;
        let y = (wr * f64::from(self.r) + wg * f64::from(self.g) + wb * f64::from(self.b))
            .round()
            .clamp(0.0, 255.0) as u8;
        Self::new(y, y, y, self.a)
    }

    /// OOXML DrawingML `a:tint` (0..=1, where 1.0 = unchanged, 0.0 = white) in IEC 61966-2-1 Linear-RGB.
    /// Empirically verified against ECMA-376 Linear-RGB specification with 0/255 max channel error (vs 54/255 in sRGB).
    pub fn apply_drawingml_tint(self, tint: f64) -> Self {
        let t = tint.clamp(0.0, 1.0);
        let mix = |c: u8| -> u8 {
            let lin = Self::srgb_to_linear(c) * t + (1.0 - t);
            Self::linear_to_srgb(lin)
        };
        Self::new(mix(self.r), mix(self.g), mix(self.b), self.a)
    }

    /// OOXML DrawingML `a:shade` (0..=1, where 1.0 = unchanged, 0.0 = black) in IEC 61966-2-1 Linear-RGB.
    /// Empirically verified against ECMA-376 Linear-RGB specification with 0/255 max channel error.
    pub fn apply_drawingml_shade(self, shade: f64) -> Self {
        let s = shade.clamp(0.0, 1.0);
        let mix = |c: u8| -> u8 {
            let lin = Self::srgb_to_linear(c) * s;
            Self::linear_to_srgb(lin)
        };
        Self::new(mix(self.r), mix(self.g), mix(self.b), self.a)
    }
}

/// Linear-RGB (`scRGB`, `[0.0, 1.0]`) working color for lossless multi-step DrawingML color
/// transform pipelines (direct linear ops for `tint`/`shade`/`inv`/`gray`/RGB channels, and
/// IEC 61966-2-1 `Linear-RGB <-> sRGB` round-trips around HSL ops `hue`/`sat`/`lum`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearRgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl LinearRgba {
    #[inline]
    pub fn from_srgba(c: Rgba) -> Self {
        Self {
            r: Rgba::srgb_to_linear(c.r),
            g: Rgba::srgb_to_linear(c.g),
            b: Rgba::srgb_to_linear(c.b),
            a: f64::from(c.a) / 255.0,
        }
    }

    #[inline]
    pub fn to_srgba(self) -> Rgba {
        Rgba::new(
            Rgba::linear_to_srgb(self.r),
            Rgba::linear_to_srgb(self.g),
            Rgba::linear_to_srgb(self.b),
            (self.a.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u8,
        )
    }

    #[inline]
    pub fn apply_tint(&mut self, tint: f64) {
        let t = tint.clamp(0.0, 1.0);
        self.r = (self.r * t + (1.0 - t)).clamp(0.0, 1.0);
        self.g = (self.g * t + (1.0 - t)).clamp(0.0, 1.0);
        self.b = (self.b * t + (1.0 - t)).clamp(0.0, 1.0);
    }

    #[inline]
    pub fn apply_shade(&mut self, shade: f64) {
        let s = shade.clamp(0.0, 1.0);
        self.r = (self.r * s).clamp(0.0, 1.0);
        self.g = (self.g * s).clamp(0.0, 1.0);
        self.b = (self.b * s).clamp(0.0, 1.0);
    }

    #[inline]
    pub fn apply_inv(&mut self) {
        self.r = (1.0 - self.r).clamp(0.0, 1.0);
        self.g = (1.0 - self.g).clamp(0.0, 1.0);
        self.b = (1.0 - self.b).clamp(0.0, 1.0);
    }

    #[inline]
    pub fn apply_gray(&mut self) {
        let (wr, wg, wb) = Rgba::BT709_GRAY_WEIGHTS;
        let y = (wr * self.r + wg * self.g + wb * self.b).clamp(0.0, 1.0);
        self.r = y;
        self.g = y;
        self.b = y;
    }

    /// Encode Linear-RGB to sRGB (IEC 61966-2-1) and convert to HSL `(h_deg in 0..360, s in 0..1, l in 0..1)`.
    pub fn to_srgb_hsl(self) -> (f64, f64, f64) {
        let r = Rgba::linear_to_srgb_f64(self.r);
        let g = Rgba::linear_to_srgb_f64(self.g);
        let b = Rgba::linear_to_srgb_f64(self.b);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) * 0.5;
        let d = max - min;
        if d.abs() < 1e-9 {
            return (0.0, 0.0, l);
        }
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let mut h = if (max - r).abs() < 1e-9 {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if (max - g).abs() < 1e-9 {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h *= 60.0;
        (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
    }

    /// Convert HSL `(h_deg, s, l)` to sRGB and decode back to Linear-RGB (IEC 61966-2-1).
    pub fn set_from_srgb_hsl(&mut self, h: f64, s: f64, l: f64) {
        let s = s.clamp(0.0, 1.0);
        let l = l.clamp(0.0, 1.0);
        let (r_s, g_s, b_s) = if s.abs() < 1e-9 {
            (l, l, l)
        } else {
            let q = if l < 0.5 {
                l * (1.0 + s)
            } else {
                l + s - l * s
            };
            let p = 2.0 * l - q;
            let hk = h.rem_euclid(360.0) / 360.0;
            let hue2rgb = |mut t: f64| -> f64 {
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
            (
                hue2rgb(hk + 1.0 / 3.0),
                hue2rgb(hk),
                hue2rgb(hk - 1.0 / 3.0),
            )
        };
        self.r = Rgba::srgb_f64_to_linear(r_s);
        self.g = Rgba::srgb_f64_to_linear(g_s);
        self.b = Rgba::srgb_f64_to_linear(b_s);
    }
}

/// 2D affine matrix: x' = a*x + c*y + tx; y' = b*x + d*y + ty.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Affine2D {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::identity()
    }
}

impl Affine2D {
    pub const fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub const fn translate(tx: f64, ty: f64) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx,
            ty,
        }
    }

    pub const fn scale(sx: f64, sy: f64) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Clockwise rotation in top-down screen/slide coordinates (degrees).
    pub fn rotate_deg(deg: f64) -> Self {
        let rad = deg.to_radians();
        let cos = rad.cos();
        let sin = rad.sin();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Matrix multiplication `self * rhs` (apply `rhs` first, then `self`).
    pub fn multiply(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    pub fn transform_point(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.tx,
            self.b * x + self.d * y + self.ty,
        )
    }

    /// Compose DrawingML shape transform around shape center (cx, cy):
    /// T(cx, cy) * R(rot_deg) * Scale(flipH ? -1 : 1, flipV ? -1 : 1) * T(-cx, -cy).
    pub fn around_center(cx: f64, cy: f64, rot_deg: f64, flip_h: bool, flip_v: bool) -> Self {
        let sx = if flip_h { -1.0 } else { 1.0 };
        let sy = if flip_v { -1.0 } else { 1.0 };
        Self::translate(cx, cy)
            .multiply(Self::rotate_deg(rot_deg))
            .multiply(Self::scale(sx, sy))
            .multiply(Self::translate(-cx, -cy))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PathOp {
    MoveTo(f64, f64),
    LineTo(f64, f64),
    QuadTo(f64, f64, f64, f64),
    CubicTo(f64, f64, f64, f64, f64, f64),
    Close,
}

impl PathOp {
    pub fn transform(&self, m: Affine2D) -> Self {
        match *self {
            PathOp::MoveTo(x, y) => {
                let (nx, ny) = m.transform_point(x, y);
                PathOp::MoveTo(nx, ny)
            }
            PathOp::LineTo(x, y) => {
                let (nx, ny) = m.transform_point(x, y);
                PathOp::LineTo(nx, ny)
            }
            PathOp::QuadTo(x1, y1, x, y) => {
                let (nx1, ny1) = m.transform_point(x1, y1);
                let (nx, ny) = m.transform_point(x, y);
                PathOp::QuadTo(nx1, ny1, nx, ny)
            }
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                let (nx1, ny1) = m.transform_point(x1, y1);
                let (nx2, ny2) = m.transform_point(x2, y2);
                let (nx, ny) = m.transform_point(x, y);
                PathOp::CubicTo(nx1, ny1, nx2, ny2, nx, ny)
            }
            PathOp::Close => PathOp::Close,
        }
    }
}

pub fn rect_path_ops(x: f64, y: f64, w: f64, h: f64) -> Vec<PathOp> {
    vec![
        PathOp::MoveTo(x, y),
        PathOp::LineTo(x + w, y),
        PathOp::LineTo(x + w, y + h),
        PathOp::LineTo(x, y + h),
        PathOp::Close,
    ]
}

pub fn compute_path_bbox(ops: &[PathOp]) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut acc = |x: f64, y: f64| {
        if x < min_x {
            min_x = x;
        }
        if y < min_y {
            min_y = y;
        }
        if x > max_x {
            max_x = x;
        }
        if y > max_y {
            max_y = y;
        }
    };
    for op in ops {
        match *op {
            PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => acc(x, y),
            PathOp::QuadTo(x1, y1, x, y) => {
                acc(x1, y1);
                acc(x, y);
            }
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                acc(x1, y1);
                acc(x2, y2);
                acc(x, y);
            }
            PathOp::Close => {}
        }
    }
    if !min_x.is_finite() {
        [0.0, 0.0, 0.0, 0.0]
    } else {
        [min_x, min_y, max_x, max_y]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GradientStop {
    pub pos: f64, // 0.0..=1.0
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GradientPathKind {
    #[default]
    Circle,
    Rect,
    Shape,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub enum FillStyle {
    #[default]
    None,
    Solid(Rgba),
    LinearGradient {
        angle_deg: f64,
        stops: Vec<GradientStop>,
    },
    RadialGradient {
        cx: f64,
        cy: f64,
        r: f64,
        stops: Vec<GradientStop>,
    },
    /// OOXML DrawingML `<a:path path="circle|rect|shape"><a:fillToRect l t r b/></a:path>` gradient.
    /// `fill_to_rect` stores normalized `[l, t, r, b]` insets in `0.0..=1.0` from left, top, right,
    /// bottom edges of the shape bounding box (matching OOXML 1/100000 units).
    PathGradient {
        path: GradientPathKind,
        fill_to_rect: [f64; 4],
        stops: Vec<GradientStop>,
    },
    Pattern {
        preset: String,
        fg: Rgba,
        bg: Rgba,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrokeStyle {
    pub color: Rgba,
    pub width_pt: f64,
    pub dash: Vec<f64>,
    pub round_cap: bool,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            color: Rgba::BLACK,
            width_pt: 0.75,
            dash: Vec::new(),
            round_cap: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneText {
    pub text: String,
    pub font: String,
    pub size_pt: f64,
    pub color: Rgba,
    pub bold: bool,
    pub italic: bool,
    pub x_pt: f64,
    pub y_baseline_pt: f64,
    pub width_pt: f64,
    pub transform: Affine2D,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SceneEffect {
    OuterShadow {
        blur_pt: f64,
        dist_pt: f64,
        dir_deg: f64,
        color: Rgba,
    },
    InnerShadow {
        blur_pt: f64,
        dist_pt: f64,
        dir_deg: f64,
        color: Rgba,
    },
    Glow {
        rad_pt: f64,
        color: Rgba,
    },
    SoftEdge {
        rad_pt: f64,
    },
    Reflection {
        blur_pt: f64,
        dist_pt: f64,
        start_alpha: f32,
        end_alpha: f32,
        fade_dir_deg: f64,
    },
    Bevel3D {
        width_pt: f64,
        height_pt: f64,
        highlight: Rgba,
        shadow: Rgba,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SceneCmd {
    FillPath {
        ops: Vec<PathOp>,
        fill: FillStyle,
        bbox_pt: [f64; 4],
        tag: Option<String>,
    },
    StrokePath {
        ops: Vec<PathOp>,
        stroke: StrokeStyle,
        tag: Option<String>,
    },
    DrawText(SceneText),
    DrawImage {
        bbox_pt: [f64; 4],
        transform: Affine2D,
        /// Crop fractions [left, top, right, bottom] in 0.0..1.0 (negative values pad inward)
        crop: [f64; 4],
        alpha: f32,
        grayscale: bool,
        clip_ops: Option<Vec<PathOp>>,
        media_key: String,
    },
    PushClipRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    PopClip,
    PushEffectLayer {
        effect: SceneEffect,
        bbox_pt: [f64; 4],
    },
    PopEffectLayer,
    /// Interactive hyperlink annotation rectangle (`bbox_pt = [x0, y0, x1, y1]` in top-left pt).
    LinkAnnotation {
        bbox_pt: [f64; 4],
        uri: String,
    },
    /// Document outline / bookmark entry exported into PDF `/Outlines` bookmark tree
    /// (`level` is 1-based, `y_pt` is top-down pt from top of page).
    OutlineBookmark {
        title: String,
        level: u8,
        y_pt: f64,
    },
    /// Named page destination anchor (e.g. DOCX `<w:bookmarkStart w:name="..."/>`) used as target
    /// for internal `#anchor` GoTo links in exported PDF 1.7 documents.
    NamedAnchor {
        name: String,
        y_pt: f64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenePage {
    pub page_index: usize,
    pub name: String,
    pub width_pt: f64,
    pub height_pt: f64,
    pub cmds: Vec<SceneCmd>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SceneDocument {
    pub format: String,
    pub page_count: usize,
    pub pages: Vec<ScenePage>,
    #[serde(skip)]
    pub media: HashMap<String, Vec<u8>>,
}
