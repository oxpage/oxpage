//! Pure-Rust, zero-unsafe, bounds-checked EMF (MS-EMF) and WMF (MS-WMF) vector metafile decoder
//! converting GDI drawing records directly into unified [`SceneCmd`] commands.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use oxpage_model::{
    Affine2D, FillStyle, PathOp, Rgba, SceneCmd, SceneText, StrokeStyle, compute_path_bbox,
};
use std::collections::HashMap;

const MAX_METAFILE_RECORDS: usize = 100_000;
const MAX_POINTS_PER_RECORD: usize = 65_536;
const MAX_DC_STACK_DEPTH: usize = 64;
const MAX_OBJECTS: usize = 16_384;
const BEZIER_KAPPA: f64 = 0.552_284_749_830_793_6;

/// Check whether `bytes` starts with an Enhanced Metafile (EMF) header (`EMR_HEADER` + `" EMF"` signature).
pub fn is_emf(bytes: &[u8]) -> bool {
    if bytes.len() < 44 {
        return false;
    }
    let rec_type = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let rec_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let sig = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
    rec_type == 1 && sig == 0x464D_4520 && rec_size >= 44 && (rec_size as usize) <= bytes.len()
}

/// Check whether `bytes` starts with a Windows Metafile (WMF), either Aldus Placeable (`0x9AC6CDD7`)
/// or standard WMF header.
pub fn is_wmf(bytes: &[u8]) -> bool {
    if bytes.len() >= 40 {
        let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if magic == 0x9AC6_CDD7 {
            let wtype = u16::from_le_bytes([bytes[22], bytes[23]]);
            let hdr_words = u16::from_le_bytes([bytes[24], bytes[25]]);
            return (wtype == 1 || wtype == 2) && hdr_words == 9;
        }
    }
    if bytes.len() >= 18 {
        let wtype = u16::from_le_bytes([bytes[0], bytes[1]]);
        let hdr_words = u16::from_le_bytes([bytes[2], bytes[3]]);
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        let file_words = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
        return (wtype == 1 || wtype == 2)
            && hdr_words == 9
            && (version == 0x0100 || version == 0x0300)
            && file_words >= 9;
    }
    false
}

/// Decode an EMF or WMF metafile buffer into [`SceneCmd`] vector commands mapped to `bbox_pt`
/// and transformed by `transform`.
pub fn decode_metafile_to_scene(
    bytes: &[u8],
    bbox_pt: [f64; 4],
    transform: Affine2D,
) -> Option<Vec<SceneCmd>> {
    if is_emf(bytes) {
        decode_emf(bytes, bbox_pt, transform)
    } else if is_wmf(bytes) {
        decode_wmf(bytes, bbox_pt, transform)
    } else {
        None
    }
}

/// Extract the primary embedded raster DIB/JPEG/PNG bitmap from an Enhanced Metafile (EMF)
/// (`EMR_STRETCHDIBITS` = 81, `EMR_SETDIBITSTODEVICE` = 80, `EMR_BITBLT` = 76, `EMR_STRETCHBLT` = 77)
/// and encode it as PNG bytes so raster-wrapped EMFs render identically in SVG, PNG, and PDF.
pub fn extract_emf_bitmap_png(bytes: &[u8]) -> Option<Vec<u8>> {
    if !is_emf(bytes) {
        return None;
    }
    let s = LeSlice::new(bytes);
    let mut off = 0usize;
    let mut records = 0usize;

    while off + 8 <= bytes.len() && records < MAX_METAFILE_RECORDS {
        let rtype = s.u32_at(off)?;
        let rsize = s.u32_at(off + 4)? as usize;
        if rsize < 8 || off.checked_add(rsize)? > bytes.len() {
            break;
        }
        let rec = &bytes[off..off + rsize];
        let rs = LeSlice::new(rec);

        // Extract (off_bmi, cb_bmi, off_bits, cb_bits) per MS-EMF record layout
        let dib_offsets: Option<(usize, usize, usize, usize)> = match rtype {
            // EMR_SETDIBITSTODEVICE (80) / EMR_STRETCHDIBITS (81)
            80 | 81 if rsize >= 64 => Some((
                rs.u32_at(48)? as usize,
                rs.u32_at(52)? as usize,
                rs.u32_at(56)? as usize,
                rs.u32_at(60)? as usize,
            )),
            // EMR_BITBLT (76) / EMR_STRETCHBLT (77)
            76 | 77 if rsize >= 100 => Some((
                rs.u32_at(84)? as usize,
                rs.u32_at(88)? as usize,
                rs.u32_at(92)? as usize,
                rs.u32_at(96)? as usize,
            )),
            _ => None,
        };

        if let Some((off_bmi, cb_bmi, off_bits, cb_bits)) = dib_offsets
            && cb_bmi >= 40
            && cb_bits > 0
            && let Some(bmi) = rs.subslice(off_bmi, cb_bmi)
            && let Some(bits) = rs.subslice(off_bits, cb_bits)
            && let Some(png) = decode_dib_to_png(bmi, bits)
        {
            return Some(png);
        }

        off += rsize;
        records += 1;
        if rtype == 14 {
            break;
        }
    }
    None
}

fn decode_dib_to_png(bmi: &[u8], bits: &[u8]) -> Option<Vec<u8>> {
    const MAX_DIM: u32 = 8192;
    const MAX_PIXELS: u64 = 33_554_432;

    if bmi.len() < 40 || bits.is_empty() {
        return None;
    }
    let bs = LeSlice::new(bmi);
    let bi_width = bs.i32_at(4)?;
    let bi_height = bs.i32_at(8)?;
    let bi_bit_count = bs.u16_at(14)?;
    let bi_comp = bs.u32_at(16)?;

    // BI_JPEG (4) or BI_PNG (5): payload is already JPEG or PNG
    if bi_comp == 5 && bits.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(bits.to_vec());
    }
    if bi_comp == 4 || bi_comp == 5 {
        let img = image::load_from_memory(bits).ok()?;
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).ok()?;
        return Some(out.into_inner());
    }

    let w = u32::try_from(bi_width).ok()?;
    let h = bi_height.unsigned_abs();
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }

    // Fast path for Windows GDI 32bpp BI_RGB (BGRA / BGRX where alpha byte is commonly all 0x00)
    if bi_comp == 0 && bi_bit_count == 32 {
        let row_bytes = (w as usize).checked_mul(4)?;
        let expected = row_bytes.checked_mul(h as usize)?;
        if bits.len() >= expected {
            let bottom_up = bi_height > 0;
            let all_alpha_zero = bits[..expected]
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[3] == 0);
            let mut rgba = Vec::with_capacity(expected);
            for y in 0..h as usize {
                let src_y = if bottom_up { (h as usize) - 1 - y } else { y };
                let row = &bits[src_y * row_bytes..(src_y + 1) * row_bytes];
                for px in row.as_chunks::<4>().0 {
                    rgba.push(px[2]);
                    rgba.push(px[1]);
                    rgba.push(px[0]);
                    rgba.push(if all_alpha_zero { 255 } else { px[3] });
                }
            }
            let img = image::RgbaImage::from_raw(w, h, rgba)?;
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut out, image::ImageFormat::Png)
                .ok()?;
            return Some(out.into_inner());
        }
    }

    // General DIB path (1/4/8/16/24/32bpp, RLE4/RLE8, BI_BITFIELDS): prepend 14-byte BM header
    let total_len = 14usize.checked_add(bmi.len())?.checked_add(bits.len())?;
    let bf_size = u32::try_from(total_len).ok()?;
    let bf_off_bits = u32::try_from(14usize.checked_add(bmi.len())?).ok()?;
    let mut bmp = Vec::with_capacity(total_len);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&bf_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&bf_off_bits.to_le_bytes());
    bmp.extend_from_slice(bmi);
    bmp.extend_from_slice(bits);

    let img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?;
    let mut rgba = img.to_rgba8();
    if bi_bit_count == 32 && rgba.pixels().all(|p| p.0[3] == 0) {
        for p in rgba.pixels_mut() {
            p.0[3] = 255;
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

#[derive(Clone, Copy)]
struct LeSlice<'a> {
    data: &'a [u8],
}

impl<'a> LeSlice<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    fn u8_at(&self, off: usize) -> Option<u8> {
        self.data.get(off).copied()
    }

    fn i16_at(&self, off: usize) -> Option<i16> {
        let b = self.data.get(off..off.checked_add(2)?)?;
        Some(i16::from_le_bytes([b[0], b[1]]))
    }

    fn u16_at(&self, off: usize) -> Option<u16> {
        let b = self.data.get(off..off.checked_add(2)?)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn i32_at(&self, off: usize) -> Option<i32> {
        let b = self.data.get(off..off.checked_add(4)?)?;
        Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u32_at(&self, off: usize) -> Option<u32> {
        let b = self.data.get(off..off.checked_add(4)?)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32_at(&self, off: usize) -> Option<f32> {
        let bits = self.u32_at(off)?;
        let v = f32::from_bits(bits);
        if v.is_finite() { Some(v) } else { None }
    }

    fn colorref_at(&self, off: usize) -> Option<Rgba> {
        let b = self.data.get(off..off.checked_add(4)?)?;
        Some(Rgba::rgb(b[0], b[1], b[2]))
    }

    fn subslice(&self, off: usize, len: usize) -> Option<&'a [u8]> {
        self.data.get(off..off.checked_add(len)?)
    }
}

#[derive(Debug, Clone)]
struct GdiPen {
    null: bool,
    color: Rgba,
    width: f64,
    dash: Vec<f64>,
}

impl Default for GdiPen {
    fn default() -> Self {
        Self {
            null: false,
            color: Rgba::BLACK,
            width: 1.0,
            dash: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct GdiBrush {
    null: bool,
    color: Rgba,
    hatch_preset: Option<&'static str>,
}

impl Default for GdiBrush {
    fn default() -> Self {
        Self {
            null: false,
            color: Rgba::WHITE,
            hatch_preset: None,
        }
    }
}

#[derive(Debug, Clone)]
struct GdiFont {
    family: String,
    height_logical: f64,
    bold: bool,
    italic: bool,
    charset: u8,
}

impl Default for GdiFont {
    fn default() -> Self {
        Self {
            family: "DejaVu Sans".to_string(),
            height_logical: 12.0,
            bold: false,
            italic: false,
            charset: 1, // DEFAULT_CHARSET
        }
    }
}

#[derive(Debug, Clone)]
enum GdiObject {
    Pen(GdiPen),
    Brush(GdiBrush),
    Font(GdiFont),
}

fn pen_dash_for_style(style: u32) -> Vec<f64> {
    match style & 0x0000_000F {
        1 => vec![6.0, 3.0],                     // PS_DASH
        2 => vec![1.5, 2.0],                     // PS_DOT
        3 => vec![6.0, 2.5, 1.5, 2.5],           // PS_DASHDOT
        4 => vec![6.0, 2.0, 1.5, 2.0, 1.5, 2.0], // PS_DASHDOTDOT
        _ => Vec::new(),
    }
}

fn hatch_preset_for_id(hatch: u32) -> &'static str {
    match hatch {
        0 => "ltHorz",    // HS_HORIZONTAL
        1 => "ltVert",    // HS_VERTICAL
        2 => "ltDnDiag",  // HS_FDIAGONAL
        3 => "ltUpDiag",  // HS_BDIAGONAL
        4 => "smGrid",    // HS_CROSS
        5 => "diagCross", // HS_DIAGCROSS
        _ => "pct25",
    }
}

fn stock_object(idx: u32) -> Option<GdiObject> {
    match idx {
        0x8000_0000 => Some(GdiObject::Brush(GdiBrush {
            null: false,
            color: Rgba::WHITE,
            hatch_preset: None,
        })),
        0x8000_0001 => Some(GdiObject::Brush(GdiBrush {
            null: false,
            color: Rgba::rgb(192, 192, 192),
            hatch_preset: None,
        })),
        0x8000_0002 => Some(GdiObject::Brush(GdiBrush {
            null: false,
            color: Rgba::rgb(128, 128, 128),
            hatch_preset: None,
        })),
        0x8000_0003 => Some(GdiObject::Brush(GdiBrush {
            null: false,
            color: Rgba::rgb(64, 64, 64),
            hatch_preset: None,
        })),
        0x8000_0004 => Some(GdiObject::Brush(GdiBrush {
            null: false,
            color: Rgba::BLACK,
            hatch_preset: None,
        })),
        0x8000_0005 => Some(GdiObject::Brush(GdiBrush {
            null: true,
            color: Rgba::TRANSPARENT,
            hatch_preset: None,
        })),
        0x8000_0006 => Some(GdiObject::Pen(GdiPen {
            null: false,
            color: Rgba::WHITE,
            width: 1.0,
            dash: Vec::new(),
        })),
        0x8000_0007 => Some(GdiObject::Pen(GdiPen {
            null: false,
            color: Rgba::BLACK,
            width: 1.0,
            dash: Vec::new(),
        })),
        0x8000_0008 => Some(GdiObject::Pen(GdiPen {
            null: true,
            color: Rgba::TRANSPARENT,
            width: 0.0,
            dash: Vec::new(),
        })),
        0x8000_000A..=0x8000_0011 => Some(GdiObject::Font(GdiFont::default())),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct DcState {
    world: Affine2D,
    win_org: (f64, f64),
    win_ext: (f64, f64),
    vp_org: (f64, f64),
    vp_ext: (f64, f64),
    pen: GdiPen,
    brush: GdiBrush,
    font: GdiFont,
    text_color: Rgba,
    text_align: u32,
    cur_pos: (f64, f64),
}

impl Default for DcState {
    fn default() -> Self {
        Self {
            world: Affine2D::identity(),
            win_org: (0.0, 0.0),
            win_ext: (1.0, 1.0),
            vp_org: (0.0, 0.0),
            vp_ext: (1.0, 1.0),
            pen: GdiPen::default(),
            brush: GdiBrush::default(),
            font: GdiFont::default(),
            text_color: Rgba::BLACK,
            text_align: 0,
            cur_pos: (0.0, 0.0),
        }
    }
}

impl DcState {
    fn logical_to_device(&self, lx: f64, ly: f64) -> (f64, f64) {
        let (px, py) = self.world.transform_point(lx, ly);
        let wx = if self.win_ext.0.abs() > 1e-9 {
            self.win_ext.0
        } else {
            1.0
        };
        let wy = if self.win_ext.1.abs() > 1e-9 {
            self.win_ext.1
        } else {
            1.0
        };
        let dx = (px - self.win_org.0) * (self.vp_ext.0 / wx) + self.vp_org.0;
        let dy = (py - self.win_org.1) * (self.vp_ext.1 / wy) + self.vp_org.1;
        (dx, dy)
    }

    fn logical_scale_y(&self) -> f64 {
        let wy = if self.win_ext.1.abs() > 1e-9 {
            self.win_ext.1
        } else {
            1.0
        };
        let world_sy = (self.world.c.hypot(self.world.d)).max(1e-6);
        (world_sy * (self.vp_ext.1 / wy)).abs()
    }

    fn logical_scale_avg(&self) -> f64 {
        let wx = if self.win_ext.0.abs() > 1e-9 {
            self.win_ext.0
        } else {
            1.0
        };
        let wy = if self.win_ext.1.abs() > 1e-9 {
            self.win_ext.1
        } else {
            1.0
        };
        let sx = (self.world.a.hypot(self.world.b) * (self.vp_ext.0 / wx)).abs();
        let sy = (self.world.c.hypot(self.world.d) * (self.vp_ext.1 / wy)).abs();
        (sx + sy) * 0.5
    }
}

struct MetafileMapper {
    src_bounds: [f64; 4],
    dst_bbox: [f64; 4],
    transform: Affine2D,
}

impl MetafileMapper {
    fn map_device(&self, dx: f64, dy: f64) -> (f64, f64) {
        let sw = (self.src_bounds[2] - self.src_bounds[0]).max(1e-6);
        let sh = (self.src_bounds[3] - self.src_bounds[1]).max(1e-6);
        let dw = (self.dst_bbox[2] - self.dst_bbox[0]).max(1e-6);
        let dh = (self.dst_bbox[3] - self.dst_bbox[1]).max(1e-6);
        let px = self.dst_bbox[0] + (dx - self.src_bounds[0]) * (dw / sw);
        let py = self.dst_bbox[1] + (dy - self.src_bounds[1]) * (dh / sh);
        self.transform.transform_point(px, py)
    }

    fn map_logical(&self, dc: &DcState, lx: f64, ly: f64) -> (f64, f64) {
        let (dx, dy) = dc.logical_to_device(lx, ly);
        self.map_device(dx, dy)
    }

    fn device_scale_avg(&self) -> f64 {
        let sw = (self.src_bounds[2] - self.src_bounds[0]).abs().max(1e-6);
        let sh = (self.src_bounds[3] - self.src_bounds[1]).abs().max(1e-6);
        let dw = (self.dst_bbox[2] - self.dst_bbox[0]).abs().max(1e-6);
        let dh = (self.dst_bbox[3] - self.dst_bbox[1]).abs().max(1e-6);
        let tf_s = (self.transform.a.hypot(self.transform.b)
            + self.transform.c.hypot(self.transform.d))
            * 0.5;
        ((dw / sw) + (dh / sh)) * 0.5 * tf_s
    }
}

fn emit_fill_and_stroke(
    cmds: &mut Vec<SceneCmd>,
    ops: Vec<PathOp>,
    dc: &DcState,
    mapper: &MetafileMapper,
    do_fill: bool,
    do_stroke: bool,
) {
    if ops.is_empty() {
        return;
    }
    if do_fill && !dc.brush.null {
        let fill = if let Some(preset) = dc.brush.hatch_preset {
            FillStyle::Pattern {
                preset: preset.to_string(),
                fg: dc.brush.color,
                bg: Rgba::TRANSPARENT,
            }
        } else {
            FillStyle::Solid(dc.brush.color)
        };
        let bbox = compute_path_bbox(&ops);
        cmds.push(SceneCmd::FillPath {
            ops: ops.clone(),
            fill,
            bbox_pt: bbox,
            tag: Some("metafile-fill".to_string()),
        });
    }
    if do_stroke && !dc.pen.null {
        let scale = dc.logical_scale_avg() * mapper.device_scale_avg();
        let width_pt = if dc.pen.width <= 0.0 {
            0.75
        } else {
            (dc.pen.width * scale).clamp(0.5, 64.0)
        };
        cmds.push(SceneCmd::StrokePath {
            ops,
            stroke: StrokeStyle {
                color: dc.pen.color,
                width_pt,
                dash: dc.pen.dash.clone(),
                round_cap: false,
            },
            tag: Some("metafile-stroke".to_string()),
        });
    }
}

fn build_rect_ops(
    dc: &DcState,
    mapper: &MetafileMapper,
    l: f64,
    t: f64,
    r: f64,
    b: f64,
) -> Vec<PathOp> {
    let p0 = mapper.map_logical(dc, l, t);
    let p1 = mapper.map_logical(dc, r, t);
    let p2 = mapper.map_logical(dc, r, b);
    let p3 = mapper.map_logical(dc, l, b);
    vec![
        PathOp::MoveTo(p0.0, p0.1),
        PathOp::LineTo(p1.0, p1.1),
        PathOp::LineTo(p2.0, p2.1),
        PathOp::LineTo(p3.0, p3.1),
        PathOp::Close,
    ]
}

fn build_ellipse_ops(
    dc: &DcState,
    mapper: &MetafileMapper,
    l: f64,
    t: f64,
    r: f64,
    b: f64,
) -> Vec<PathOp> {
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let rx = (r - l) * 0.5;
    let ry = (b - t) * 0.5;
    let kx = rx * BEZIER_KAPPA;
    let ky = ry * BEZIER_KAPPA;

    let pt = |x: f64, y: f64| mapper.map_logical(dc, x, y);
    let top = pt(cx, cy - ry);
    let right = pt(cx + rx, cy);
    let bottom = pt(cx, cy + ry);
    let left = pt(cx - rx, cy);

    let c1 = pt(cx + kx, cy - ry);
    let c2 = pt(cx + rx, cy - ky);
    let c3 = pt(cx + rx, cy + ky);
    let c4 = pt(cx + kx, cy + ry);
    let c5 = pt(cx - kx, cy + ry);
    let c6 = pt(cx - rx, cy + ky);
    let c7 = pt(cx - rx, cy - ky);
    let c8 = pt(cx - kx, cy - ry);

    vec![
        PathOp::MoveTo(top.0, top.1),
        PathOp::CubicTo(c1.0, c1.1, c2.0, c2.1, right.0, right.1),
        PathOp::CubicTo(c3.0, c3.1, c4.0, c4.1, bottom.0, bottom.1),
        PathOp::CubicTo(c5.0, c5.1, c6.0, c6.1, left.0, left.1),
        PathOp::CubicTo(c7.0, c7.1, c8.0, c8.1, top.0, top.1),
        PathOp::Close,
    ]
}

#[allow(clippy::too_many_arguments)]
fn build_round_rect_ops(
    dc: &DcState,
    mapper: &MetafileMapper,
    l: f64,
    t: f64,
    r: f64,
    b: f64,
    corner_w: f64,
    corner_h: f64,
) -> Vec<PathOp> {
    let x0 = l.min(r);
    let x1 = l.max(r);
    let y0 = t.min(b);
    let y1 = t.max(b);
    let rx = (corner_w.abs() * 0.5).min((x1 - x0) * 0.5);
    let ry = (corner_h.abs() * 0.5).min((y1 - y0) * 0.5);
    if rx <= 1e-4 || ry <= 1e-4 {
        return build_rect_ops(dc, mapper, x0, y0, x1, y1);
    }
    let kx = rx * BEZIER_KAPPA;
    let ky = ry * BEZIER_KAPPA;
    let pt = |x: f64, y: f64| mapper.map_logical(dc, x, y);

    let p0 = pt(x0 + rx, y0);
    let p1 = pt(x1 - rx, y0);
    let tr1 = pt(x1 - rx + kx, y0);
    let tr2 = pt(x1, y0 + ry - ky);
    let p2 = pt(x1, y0 + ry);
    let p3 = pt(x1, y1 - ry);
    let br1 = pt(x1, y1 - ry + ky);
    let br2 = pt(x1 - rx + kx, y1);
    let p4 = pt(x1 - rx, y1);
    let p5 = pt(x0 + rx, y1);
    let bl1 = pt(x0 + rx - kx, y1);
    let bl2 = pt(x0, y1 - ry + ky);
    let p6 = pt(x0, y1 - ry);
    let p7 = pt(x0, y0 + ry);
    let tl1 = pt(x0, y0 + ry - ky);
    let tl2 = pt(x0 + rx - kx, y0);

    vec![
        PathOp::MoveTo(p0.0, p0.1),
        PathOp::LineTo(p1.0, p1.1),
        PathOp::CubicTo(tr1.0, tr1.1, tr2.0, tr2.1, p2.0, p2.1),
        PathOp::LineTo(p3.0, p3.1),
        PathOp::CubicTo(br1.0, br1.1, br2.0, br2.1, p4.0, p4.1),
        PathOp::LineTo(p5.0, p5.1),
        PathOp::CubicTo(bl1.0, bl1.1, bl2.0, bl2.1, p6.0, p6.1),
        PathOp::LineTo(p7.0, p7.1),
        PathOp::CubicTo(tl1.0, tl1.1, tl2.0, tl2.1, p0.0, p0.1),
        PathOp::Close,
    ]
}

fn emit_metafile_text(
    cmds: &mut Vec<SceneCmd>,
    dc: &DcState,
    mapper: &MetafileMapper,
    lx: f64,
    ly: f64,
    text: String,
) {
    if text.is_empty() {
        return;
    }
    let (dx, dy) = dc.logical_to_device(lx, ly);
    let sw = (mapper.src_bounds[2] - mapper.src_bounds[0]).max(1e-6);
    let sh = (mapper.src_bounds[3] - mapper.src_bounds[1]).max(1e-6);
    let dw = (mapper.dst_bbox[2] - mapper.dst_bbox[0]).max(1e-6);
    let dh = (mapper.dst_bbox[3] - mapper.dst_bbox[1]).max(1e-6);
    let px = mapper.dst_bbox[0] + (dx - mapper.src_bounds[0]) * (dw / sw);
    let py = mapper.dst_bbox[1] + (dy - mapper.src_bounds[1]) * (dh / sh);
    let size_pt =
        (dc.font.height_logical.abs() * dc.logical_scale_y() * (dh / sh)).clamp(4.0, 256.0);
    // TA_BASELINE = 0x18 (24), TA_BOTTOM = 0x08
    let v_align = dc.text_align & 0x18;
    let y_baseline = if v_align == 0x18 {
        py
    } else if v_align == 0x08 {
        py - size_pt * 0.2
    } else {
        py + size_pt * 0.8
    };
    let approx_w = (text.chars().count() as f64) * size_pt * 0.6;
    cmds.push(SceneCmd::DrawText(SceneText {
        text,
        font: dc.font.family.clone(),
        size_pt,
        color: dc.text_color,
        bold: dc.font.bold,
        italic: dc.font.italic,
        x_pt: px,
        y_baseline_pt: y_baseline,
        width_pt: approx_w,
        transform: mapper.transform,
    }));
}

// ---------------------------------------------------------------------------
// EMF Decoder (MS-EMF)
// ---------------------------------------------------------------------------

const EMR_HEADER: u32 = 1;
const EMR_POLYBEZIER: u32 = 2;
const EMR_POLYGON: u32 = 3;
const EMR_POLYLINE: u32 = 4;
const EMR_POLYBEZIERTO: u32 = 5;
const EMR_POLYPOLYGON: u32 = 8;
const EMR_SETWINDOWEXTEX: u32 = 9;
const EMR_SETWINDOWORGEX: u32 = 10;
const EMR_SETVIEWPORTEXTEX: u32 = 11;
const EMR_SETVIEWPORTORGEX: u32 = 12;
const EMR_EOF: u32 = 14;
const EMR_SETTEXTALIGN: u32 = 22;
const EMR_SETTEXTCOLOR: u32 = 24;
const EMR_MOVETOEX: u32 = 27;
const EMR_SAVEDC: u32 = 33;
const EMR_RESTOREDC: u32 = 34;
const EMR_SETWORLDTRANSFORM: u32 = 35;
const EMR_MODIFYWORLDTRANSFORM: u32 = 36;
const EMR_SELECTOBJECT: u32 = 37;
const EMR_CREATEPEN: u32 = 38;
const EMR_CREATEBRUSHINDIRECT: u32 = 39;
const EMR_DELETEOBJECT: u32 = 40;
const EMR_ELLIPSE: u32 = 42;
const EMR_RECTANGLE: u32 = 43;
const EMR_ROUNDRECT: u32 = 44;
const EMR_LINETO: u32 = 54;
const EMR_BEGINPATH: u32 = 59;
const EMR_ENDPATH: u32 = 60;
const EMR_CLOSEFIGURE: u32 = 61;
const EMR_FILLPATH: u32 = 62;
const EMR_STROKEANDFILLPATH: u32 = 63;
const EMR_STROKEPATH: u32 = 64;
const EMR_EXTCREATEFONTINDIRECTW: u32 = 82;
const EMR_EXTTEXTOUTA: u32 = 83;
const EMR_EXTTEXTOUTW: u32 = 84;
const EMR_POLYBEZIER16: u32 = 85;
const EMR_POLYGON16: u32 = 86;
const EMR_POLYLINE16: u32 = 87;
const EMR_POLYBEZIERTO16: u32 = 88;
const EMR_POLYPOLYGON16: u32 = 91;
const EMR_EXTCREATEPEN: u32 = 95;

fn read_points_32(rec: LeSlice<'_>, off: usize, count: usize) -> Option<Vec<(f64, f64)>> {
    if count > MAX_POINTS_PER_RECORD {
        return None;
    }
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let base = off.checked_add(i.checked_mul(8)?)?;
        let x = f64::from(rec.i32_at(base)?);
        let y = f64::from(rec.i32_at(base + 4)?);
        pts.push((x, y));
    }
    Some(pts)
}

fn read_points_16(rec: LeSlice<'_>, off: usize, count: usize) -> Option<Vec<(f64, f64)>> {
    if count > MAX_POINTS_PER_RECORD {
        return None;
    }
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let base = off.checked_add(i.checked_mul(4)?)?;
        let x = f64::from(rec.i16_at(base)?);
        let y = f64::from(rec.i16_at(base + 2)?);
        pts.push((x, y));
    }
    Some(pts)
}

fn decode_emf(bytes: &[u8], bbox_pt: [f64; 4], transform: Affine2D) -> Option<Vec<SceneCmd>> {
    let all = LeSlice::new(bytes);
    let hdr_type = all.u32_at(0)?;
    let hdr_size = all.u32_at(4)? as usize;
    if hdr_type != EMR_HEADER || hdr_size < 44 || hdr_size > bytes.len() {
        return None;
    }

    let bl = f64::from(all.i32_at(8)?);
    let bt = f64::from(all.i32_at(12)?);
    let br = f64::from(all.i32_at(16)?);
    let bb = f64::from(all.i32_at(20)?);

    let fl = f64::from(all.i32_at(24)?);
    let ft = f64::from(all.i32_at(28)?);
    let fr = f64::from(all.i32_at(32)?);
    let fb = f64::from(all.i32_at(36)?);

    let src_bounds = if br > bl && bb > bt {
        [bl, bt, br, bb]
    } else if fr > fl && fb > ft {
        [fl, ft, fr, fb]
    } else {
        [0.0, 0.0, 1000.0, 1000.0]
    };

    let mapper = MetafileMapper {
        src_bounds,
        dst_bbox: bbox_pt,
        transform,
    };

    let mut dc = DcState::default();
    let mut dc_stack: Vec<DcState> = Vec::new();
    let mut objects: HashMap<u32, GdiObject> = HashMap::new();
    let mut in_path = false;
    let mut active_path: Vec<PathOp> = Vec::new();
    let mut cmds: Vec<SceneCmd> = Vec::new();

    let mut pos = hdr_size;
    let mut rec_count = 0usize;

    while pos + 8 <= bytes.len() && rec_count < MAX_METAFILE_RECORDS {
        rec_count += 1;
        let rec_type = all.u32_at(pos)?;
        let rec_size = all.u32_at(pos + 4)? as usize;
        if rec_size < 8 || pos.checked_add(rec_size)? > bytes.len() {
            break;
        }
        let rec = LeSlice::new(&bytes[pos..pos + rec_size]);
        pos += rec_size;

        match rec_type {
            EMR_EOF => break,
            EMR_SETWINDOWEXTEX => {
                if let (Some(cx), Some(cy)) = (rec.i32_at(8), rec.i32_at(12)) {
                    dc.win_ext = (f64::from(cx), f64::from(cy));
                }
            }
            EMR_SETWINDOWORGEX => {
                if let (Some(x), Some(y)) = (rec.i32_at(8), rec.i32_at(12)) {
                    dc.win_org = (f64::from(x), f64::from(y));
                }
            }
            EMR_SETVIEWPORTEXTEX => {
                if let (Some(cx), Some(cy)) = (rec.i32_at(8), rec.i32_at(12)) {
                    dc.vp_ext = (f64::from(cx), f64::from(cy));
                }
            }
            EMR_SETVIEWPORTORGEX => {
                if let (Some(x), Some(y)) = (rec.i32_at(8), rec.i32_at(12)) {
                    dc.vp_org = (f64::from(x), f64::from(y));
                }
            }
            EMR_SETWORLDTRANSFORM => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(tx), Some(ty)) = (
                    rec.f32_at(8),
                    rec.f32_at(12),
                    rec.f32_at(16),
                    rec.f32_at(20),
                    rec.f32_at(24),
                    rec.f32_at(28),
                ) {
                    dc.world = Affine2D {
                        a: f64::from(a),
                        b: f64::from(b),
                        c: f64::from(c),
                        d: f64::from(d),
                        tx: f64::from(tx),
                        ty: f64::from(ty),
                    };
                }
            }
            EMR_MODIFYWORLDTRANSFORM => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(tx), Some(ty), Some(mode)) = (
                    rec.f32_at(8),
                    rec.f32_at(12),
                    rec.f32_at(16),
                    rec.f32_at(20),
                    rec.f32_at(24),
                    rec.f32_at(28),
                    rec.u32_at(32),
                ) {
                    let xf = Affine2D {
                        a: f64::from(a),
                        b: f64::from(b),
                        c: f64::from(c),
                        d: f64::from(d),
                        tx: f64::from(tx),
                        ty: f64::from(ty),
                    };
                    match mode {
                        1 => dc.world = Affine2D::identity(),
                        2 => dc.world = dc.world.multiply(xf),
                        3 => dc.world = xf.multiply(dc.world),
                        4 => dc.world = xf,
                        _ => {}
                    }
                }
            }
            EMR_SAVEDC => {
                if dc_stack.len() < MAX_DC_STACK_DEPTH {
                    dc_stack.push(dc.clone());
                }
            }
            EMR_RESTOREDC => {
                if let Some(rel) = rec.i32_at(8) {
                    if rel < 0 {
                        let pops = rel.unsigned_abs() as usize;
                        for _ in 0..pops {
                            if let Some(saved) = dc_stack.pop() {
                                dc = saved;
                            }
                        }
                    } else if rel > 0 {
                        let target = (rel as usize).saturating_sub(1);
                        if target < dc_stack.len() {
                            dc = dc_stack[target].clone();
                            dc_stack.truncate(target);
                        }
                    }
                }
            }
            EMR_CREATEPEN => {
                if let (Some(ih), Some(style), Some(wx), Some(color)) = (
                    rec.u32_at(8),
                    rec.u32_at(12),
                    rec.i32_at(16),
                    rec.colorref_at(24),
                ) && objects.len() < MAX_OBJECTS
                {
                    objects.insert(
                        ih,
                        GdiObject::Pen(GdiPen {
                            null: (style & 0x0F) == 5,
                            color,
                            width: f64::from(wx.abs()),
                            dash: pen_dash_for_style(style),
                        }),
                    );
                }
            }
            EMR_EXTCREATEPEN => {
                if let (Some(ih), Some(style), Some(width), Some(color)) = (
                    rec.u32_at(8),
                    rec.u32_at(28),
                    rec.u32_at(32),
                    rec.colorref_at(40),
                ) && objects.len() < MAX_OBJECTS
                {
                    objects.insert(
                        ih,
                        GdiObject::Pen(GdiPen {
                            null: (style & 0x0F) == 5,
                            color,
                            width: f64::from(width),
                            dash: pen_dash_for_style(style),
                        }),
                    );
                }
            }
            EMR_CREATEBRUSHINDIRECT => {
                if let (Some(ih), Some(style), Some(color), Some(hatch)) = (
                    rec.u32_at(8),
                    rec.u32_at(12),
                    rec.colorref_at(16),
                    rec.u32_at(20),
                ) && objects.len() < MAX_OBJECTS
                {
                    objects.insert(
                        ih,
                        GdiObject::Brush(GdiBrush {
                            null: style == 1,
                            color,
                            hatch_preset: if style == 2 {
                                Some(hatch_preset_for_id(hatch))
                            } else {
                                None
                            },
                        }),
                    );
                }
            }
            EMR_EXTCREATEFONTINDIRECTW => {
                if let (Some(ih), Some(height), Some(weight), Some(italic)) =
                    (rec.u32_at(8), rec.i32_at(12), rec.i32_at(28), rec.u8_at(32))
                    && objects.len() < MAX_OBJECTS
                {
                    let charset = rec.u8_at(35).unwrap_or(1);
                    let mut utf16 = Vec::new();
                    for i in 0..32 {
                        let Some(cu) = rec.u16_at(40 + i * 2) else {
                            break;
                        };
                        if cu == 0 {
                            break;
                        }
                        utf16.push(cu);
                    }
                    let family = String::from_utf16_lossy(&utf16);
                    objects.insert(
                        ih,
                        GdiObject::Font(GdiFont {
                            family: if family.is_empty() {
                                "DejaVu Sans".to_string()
                            } else {
                                family
                            },
                            height_logical: f64::from(if height == 0 { 12 } else { height.abs() }),
                            bold: weight >= 600,
                            italic: italic != 0,
                            charset,
                        }),
                    );
                }
            }
            EMR_SELECTOBJECT => {
                if let Some(ih) = rec.u32_at(8) {
                    let obj = if ih >= 0x8000_0000 {
                        stock_object(ih)
                    } else {
                        objects.get(&ih).cloned()
                    };
                    if let Some(o) = obj {
                        match o {
                            GdiObject::Pen(p) => dc.pen = p,
                            GdiObject::Brush(b) => dc.brush = b,
                            GdiObject::Font(f) => dc.font = f,
                        }
                    }
                }
            }
            EMR_DELETEOBJECT => {
                if let Some(ih) = rec.u32_at(8) {
                    objects.remove(&ih);
                }
            }
            EMR_SETTEXTCOLOR => {
                if let Some(c) = rec.colorref_at(8) {
                    dc.text_color = c;
                }
            }
            EMR_SETTEXTALIGN => {
                if let Some(a) = rec.u32_at(8) {
                    dc.text_align = a;
                }
            }
            EMR_MOVETOEX => {
                if let (Some(x), Some(y)) = (rec.i32_at(8), rec.i32_at(12)) {
                    dc.cur_pos = (f64::from(x), f64::from(y));
                    if in_path {
                        let p = mapper.map_logical(&dc, dc.cur_pos.0, dc.cur_pos.1);
                        active_path.push(PathOp::MoveTo(p.0, p.1));
                    }
                }
            }
            EMR_LINETO => {
                if let (Some(x), Some(y)) = (rec.i32_at(8), rec.i32_at(12)) {
                    let next = (f64::from(x), f64::from(y));
                    let p0 = mapper.map_logical(&dc, dc.cur_pos.0, dc.cur_pos.1);
                    let p1 = mapper.map_logical(&dc, next.0, next.1);
                    dc.cur_pos = next;
                    if in_path {
                        if active_path.is_empty() {
                            active_path.push(PathOp::MoveTo(p0.0, p0.1));
                        }
                        active_path.push(PathOp::LineTo(p1.0, p1.1));
                    } else {
                        let ops = vec![PathOp::MoveTo(p0.0, p0.1), PathOp::LineTo(p1.0, p1.1)];
                        emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, false, true);
                    }
                }
            }
            EMR_RECTANGLE => {
                if let (Some(l), Some(t), Some(r), Some(b)) = (
                    rec.i32_at(8),
                    rec.i32_at(12),
                    rec.i32_at(16),
                    rec.i32_at(20),
                ) {
                    let ops = build_rect_ops(
                        &dc,
                        &mapper,
                        f64::from(l),
                        f64::from(t),
                        f64::from(r),
                        f64::from(b),
                    );
                    if in_path {
                        active_path.extend(ops);
                    } else {
                        emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                    }
                }
            }
            EMR_ELLIPSE => {
                if let (Some(l), Some(t), Some(r), Some(b)) = (
                    rec.i32_at(8),
                    rec.i32_at(12),
                    rec.i32_at(16),
                    rec.i32_at(20),
                ) {
                    let ops = build_ellipse_ops(
                        &dc,
                        &mapper,
                        f64::from(l),
                        f64::from(t),
                        f64::from(r),
                        f64::from(b),
                    );
                    if in_path {
                        active_path.extend(ops);
                    } else {
                        emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                    }
                }
            }
            EMR_ROUNDRECT => {
                if let (Some(l), Some(t), Some(r), Some(b), Some(cw), Some(ch)) = (
                    rec.i32_at(8),
                    rec.i32_at(12),
                    rec.i32_at(16),
                    rec.i32_at(20),
                    rec.i32_at(24),
                    rec.i32_at(28),
                ) {
                    let ops = build_round_rect_ops(
                        &dc,
                        &mapper,
                        f64::from(l),
                        f64::from(t),
                        f64::from(r),
                        f64::from(b),
                        f64::from(cw),
                        f64::from(ch),
                    );
                    if in_path {
                        active_path.extend(ops);
                    } else {
                        emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                    }
                }
            }
            EMR_POLYGON | EMR_POLYGON16 | EMR_POLYLINE | EMR_POLYLINE16 => {
                let is_16 = rec_type == EMR_POLYGON16 || rec_type == EMR_POLYLINE16;
                let closed = rec_type == EMR_POLYGON || rec_type == EMR_POLYGON16;
                if let Some(cnt) = rec.u32_at(24) {
                    let pts_opt = if is_16 {
                        read_points_16(rec, 28, cnt as usize)
                    } else {
                        read_points_32(rec, 28, cnt as usize)
                    };
                    if let Some(pts) = pts_opt
                        && pts.len() >= 2
                    {
                        let mut ops = Vec::with_capacity(pts.len() + usize::from(closed));
                        let p0 = mapper.map_logical(&dc, pts[0].0, pts[0].1);
                        ops.push(PathOp::MoveTo(p0.0, p0.1));
                        for &(x, y) in &pts[1..] {
                            let p = mapper.map_logical(&dc, x, y);
                            ops.push(PathOp::LineTo(p.0, p.1));
                        }
                        if closed {
                            ops.push(PathOp::Close);
                        }
                        if in_path {
                            active_path.extend(ops);
                        } else {
                            emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, closed, true);
                        }
                    }
                }
            }
            EMR_POLYPOLYGON | EMR_POLYPOLYGON16 => {
                let is_16 = rec_type == EMR_POLYPOLYGON16;
                if let (Some(n_polys), Some(total_pts)) = (rec.u32_at(24), rec.u32_at(28)) {
                    let np = n_polys as usize;
                    let tp = total_pts as usize;
                    if np <= MAX_POINTS_PER_RECORD && tp <= MAX_POINTS_PER_RECORD {
                        let mut counts = Vec::with_capacity(np);
                        let mut ok = true;
                        for i in 0..np {
                            if let Some(c) = rec.u32_at(32 + i * 4) {
                                counts.push(c as usize);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        let pts_off = 32 + np * 4;
                        let pts_opt = if ok {
                            if is_16 {
                                read_points_16(rec, pts_off, tp)
                            } else {
                                read_points_32(rec, pts_off, tp)
                            }
                        } else {
                            None
                        };
                        if let Some(pts) = pts_opt {
                            let mut ops = Vec::with_capacity(tp + np);
                            let mut cursor = 0usize;
                            for c in counts {
                                if cursor + c > pts.len() {
                                    break;
                                }
                                if c >= 2 {
                                    let p0 = mapper.map_logical(&dc, pts[cursor].0, pts[cursor].1);
                                    ops.push(PathOp::MoveTo(p0.0, p0.1));
                                    for &(x, y) in &pts[cursor + 1..cursor + c] {
                                        let p = mapper.map_logical(&dc, x, y);
                                        ops.push(PathOp::LineTo(p.0, p.1));
                                    }
                                    ops.push(PathOp::Close);
                                }
                                cursor += c;
                            }
                            if in_path {
                                active_path.extend(ops);
                            } else {
                                emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                            }
                        }
                    }
                }
            }
            EMR_POLYBEZIER | EMR_POLYBEZIER16 => {
                let is_16 = rec_type == EMR_POLYBEZIER16;
                if let Some(cnt) = rec.u32_at(24) {
                    let pts_opt = if is_16 {
                        read_points_16(rec, 28, cnt as usize)
                    } else {
                        read_points_32(rec, 28, cnt as usize)
                    };
                    if let Some(pts) = pts_opt
                        && pts.len() >= 4
                    {
                        let mut ops = Vec::new();
                        let p0 = mapper.map_logical(&dc, pts[0].0, pts[0].1);
                        ops.push(PathOp::MoveTo(p0.0, p0.1));
                        for chunk in pts[1..].as_chunks::<3>().0 {
                            let c1 = mapper.map_logical(&dc, chunk[0].0, chunk[0].1);
                            let c2 = mapper.map_logical(&dc, chunk[1].0, chunk[1].1);
                            let end = mapper.map_logical(&dc, chunk[2].0, chunk[2].1);
                            ops.push(PathOp::CubicTo(c1.0, c1.1, c2.0, c2.1, end.0, end.1));
                        }
                        if in_path {
                            active_path.extend(ops);
                        } else {
                            emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, false, true);
                        }
                    }
                }
            }
            EMR_POLYBEZIERTO | EMR_POLYBEZIERTO16 => {
                let is_16 = rec_type == EMR_POLYBEZIERTO16;
                if let Some(cnt) = rec.u32_at(24) {
                    let pts_opt = if is_16 {
                        read_points_16(rec, 28, cnt as usize)
                    } else {
                        read_points_32(rec, 28, cnt as usize)
                    };
                    if let Some(pts) = pts_opt
                        && pts.len() >= 3
                    {
                        let mut ops = Vec::new();
                        let start = mapper.map_logical(&dc, dc.cur_pos.0, dc.cur_pos.1);
                        if !in_path || active_path.is_empty() {
                            ops.push(PathOp::MoveTo(start.0, start.1));
                        }
                        for chunk in pts.as_chunks::<3>().0 {
                            let c1 = mapper.map_logical(&dc, chunk[0].0, chunk[0].1);
                            let c2 = mapper.map_logical(&dc, chunk[1].0, chunk[1].1);
                            let end = mapper.map_logical(&dc, chunk[2].0, chunk[2].1);
                            ops.push(PathOp::CubicTo(c1.0, c1.1, c2.0, c2.1, end.0, end.1));
                            dc.cur_pos = chunk[2];
                        }
                        if in_path {
                            active_path.extend(ops);
                        } else {
                            emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, false, true);
                        }
                    }
                }
            }
            EMR_BEGINPATH => {
                in_path = true;
                active_path.clear();
            }
            EMR_ENDPATH => {
                in_path = false;
            }
            EMR_CLOSEFIGURE => {
                if in_path {
                    active_path.push(PathOp::Close);
                }
            }
            EMR_FILLPATH => {
                let ops = std::mem::take(&mut active_path);
                emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, false);
            }
            EMR_STROKEPATH => {
                let ops = std::mem::take(&mut active_path);
                emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, false, true);
            }
            EMR_STROKEANDFILLPATH => {
                let ops = std::mem::take(&mut active_path);
                emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
            }
            EMR_EXTTEXTOUTA => {
                if let (Some(rx), Some(ry), Some(n_chars), Some(off_str)) = (
                    rec.i32_at(36),
                    rec.i32_at(40),
                    rec.u32_at(44),
                    rec.u32_at(48),
                ) {
                    let count = (n_chars as usize).min(MAX_POINTS_PER_RECORD);
                    let off = off_str as usize;
                    if let Some(raw_str) = rec.subslice(off, count) {
                        let text = decode_gdi_ansi_text(raw_str, dc.font.charset);
                        emit_metafile_text(
                            &mut cmds,
                            &dc,
                            &mapper,
                            f64::from(rx),
                            f64::from(ry),
                            text,
                        );
                    }
                }
            }
            EMR_EXTTEXTOUTW => {
                if let (Some(rx), Some(ry), Some(n_chars), Some(off_str)) = (
                    rec.i32_at(36),
                    rec.i32_at(40),
                    rec.u32_at(44),
                    rec.u32_at(48),
                ) {
                    let count = (n_chars as usize).min(MAX_POINTS_PER_RECORD);
                    let off = off_str as usize;
                    if let Some(raw_str) = rec.subslice(off, count.saturating_mul(2)) {
                        let units: Vec<u16> = raw_str
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .collect();
                        let text = String::from_utf16_lossy(&units);
                        emit_metafile_text(
                            &mut cmds,
                            &dc,
                            &mapper,
                            f64::from(rx),
                            f64::from(ry),
                            text,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    Some(cmds)
}

// ---------------------------------------------------------------------------
// WMF Decoder (MS-WMF)
// ---------------------------------------------------------------------------

const META_EOF: u16 = 0x0000;
const META_SAVEDC: u16 = 0x001E;
const META_RESTOREDC: u16 = 0x0127;
const META_SELECTOBJECT: u16 = 0x012D;
const META_SETTEXTALIGN: u16 = 0x012E;
const META_DELETEOBJECT: u16 = 0x01F0;
const META_SETTEXTCOLOR: u16 = 0x0209;
const META_SETWINDOWORG: u16 = 0x020B;
const META_SETWINDOWEXT: u16 = 0x020C;
const META_LINETO: u16 = 0x0213;
const META_MOVETO: u16 = 0x0214;
const META_CREATEPENINDIRECT: u16 = 0x02FA;
const META_CREATEFONTINDIRECT: u16 = 0x02FB;
const META_CREATEBRUSHINDIRECT: u16 = 0x02FC;
const META_POLYGON: u16 = 0x0324;
const META_POLYLINE: u16 = 0x0325;
const META_ELLIPSE: u16 = 0x0418;
const META_RECTANGLE: u16 = 0x041B;
const META_TEXTOUT: u16 = 0x0521;
const META_POLYPOLYGON: u16 = 0x0538;
const META_ROUNDRECT: u16 = 0x061C;
const META_EXTTEXTOUT: u16 = 0x0A32;

fn wmf_alloc_object(table: &mut Vec<Option<GdiObject>>, obj: GdiObject) {
    for slot in table.iter_mut() {
        if slot.is_none() {
            *slot = Some(obj);
            return;
        }
    }
    if table.len() < MAX_OBJECTS {
        table.push(Some(obj));
    }
}

fn decode_latin1(raw: &[u8]) -> String {
    raw.iter()
        .take_while(|&&b| b != 0)
        .map(|&b| char::from(b))
        .collect()
}

/// Windows GDI `LogFont.lfCharSet` values used by WMF/EMF text records.
const GDI_SYMBOL_CHARSET: u8 = 2;
const GDI_SHIFTJIS_CHARSET: u8 = 128;
const GDI_HANGEUL_CHARSET: u8 = 129;
const GDI_GB2312_CHARSET: u8 = 134;
const GDI_CHINESEBIG5_CHARSET: u8 = 136;

/// Decode a Windows GDI ANSI/MBCS byte slice from WMF (`META_TEXTOUT` / `META_EXTTEXTOUT` /
/// `META_CREATEFONTINDIRECT`) or EMF (`EMR_EXTTEXTOUTA`), honoring `lfCharSet` (including
/// `GB2312_CHARSET = 134` for CP936/GBK) and falling back to strict valid-GBK detection with a
/// safe Latin-1 fallback when `DEFAULT_CHARSET` / `ANSI_CHARSET` carries Chinese labels.
fn decode_gdi_ansi_text(raw: &[u8], charset: u8) -> String {
    let trimmed = match raw.iter().position(|&b| b == 0) {
        Some(pos) => &raw[..pos],
        None => raw,
    };
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.is_ascii() {
        return trimmed.iter().map(|&b| char::from(b)).collect();
    }

    match charset {
        // Preserve raw 0x00..=0xFF code points for Symbol / MT Extra / Wingdings fonts.
        GDI_SYMBOL_CHARSET => return trimmed.iter().map(|&b| char::from(b)).collect(),
        GDI_GB2312_CHARSET => {
            let (cow, _) = encoding_rs::GBK.decode_without_bom_handling(trimmed);
            return cow.into_owned();
        }
        GDI_CHINESEBIG5_CHARSET => {
            let (cow, _) = encoding_rs::BIG5.decode_without_bom_handling(trimmed);
            return cow.into_owned();
        }
        GDI_SHIFTJIS_CHARSET => {
            let (cow, _) = encoding_rs::SHIFT_JIS.decode_without_bom_handling(trimmed);
            return cow.into_owned();
        }
        GDI_HANGEUL_CHARSET => {
            let (cow, _) = encoding_rs::EUC_KR.decode_without_bom_handling(trimmed);
            return cow.into_owned();
        }
        _ => {}
    }

    // For ANSI_CHARSET (0) / DEFAULT_CHARSET (1) / unspecified: detect valid GBK multi-byte
    // Chinese/fullwidth/math-symbol text without misdecoding single-byte Latin-1 accents.
    if looks_like_valid_gbk(trimmed)
        && let Some(decoded) =
            encoding_rs::GBK.decode_without_bom_handling_and_without_replacement(trimmed)
    {
        let has_expected_gbk_char = decoded.chars().filter(|c| !c.is_ascii()).all(|c| {
            let u = c as u32;
            matches!(
                u,
                0x00B0..=0x00F7 // ° ± × ÷ etc. encoded in GB2312
                    | 0x0391..=0x03C9 // Greek letters (α β γ π Δ etc.) in GB2312
                    | 0x2010..=0x26FF // CJK punctuation, arrows, math/geometry symbols (∠ ⊥ ∥ △)
                    | 0x3000..=0x30FF // CJK symbols/punctuation & kana
                    | 0x4E00..=0x9FFF // CJK Unified Ideographs
                    | 0xFF00..=0xFFEF // Fullwidth ASCII & punctuation
            )
        });
        if has_expected_gbk_char {
            return decoded.into_owned();
        }
    }

    decode_latin1(trimmed)
}

/// Returns `true` when `bytes` contains at least one valid 2-byte GBK sequence and every
/// non-ASCII byte cleanly pairs as `[0x81..=0xFE][0x40..=0x7E | 0x80..=0xFE]`.
fn looks_like_valid_gbk(bytes: &[u8]) -> bool {
    let mut i = 0usize;
    let mut pairs = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            i += 1;
        } else if (0x81..=0xFE).contains(&b) {
            let Some(&trail) = bytes.get(i + 1) else {
                return false;
            };
            if (0x40..=0x7E).contains(&trail) || (0x80..=0xFE).contains(&trail) {
                pairs += 1;
                i += 2;
            } else {
                return false;
            }
        } else {
            return false;
        }
    }
    pairs > 0
}

fn decode_wmf(bytes: &[u8], bbox_pt: [f64; 4], transform: Affine2D) -> Option<Vec<SceneCmd>> {
    let all = LeSlice::new(bytes);
    let mut header_off = 0usize;
    let mut aldus_bounds: Option<[f64; 4]> = None;

    if bytes.len() >= 40 && all.u32_at(0)? == 0x9AC6_CDD7 {
        let l = f64::from(all.i16_at(6)?);
        let t = f64::from(all.i16_at(8)?);
        let r = f64::from(all.i16_at(10)?);
        let b = f64::from(all.i16_at(12)?);
        if r > l && b > t {
            aldus_bounds = Some([l, t, r, b]);
        }
        header_off = 22;
    }

    let hdr_words = all.u16_at(header_off + 2)? as usize;
    if hdr_words < 9 {
        return None;
    }
    let mut pos = header_off.checked_add(hdr_words.checked_mul(2)?)?;
    if pos > bytes.len() {
        return None;
    }

    // WMF coordinate system: we normalize logical space into [0, 1] x [0, 1] via DcState
    // (`win_org` / `win_ext` mapped into `vp_ext = (1, 1)`), so `MetafileMapper` maps [0,1] -> bbox_pt!
    let mut dc = DcState::default();
    if let Some(ab) = aldus_bounds {
        dc.win_org = (ab[0], ab[1]);
        dc.win_ext = ((ab[2] - ab[0]).max(1.0), (ab[3] - ab[1]).max(1.0));
    } else {
        dc.win_org = (0.0, 0.0);
        dc.win_ext = (1000.0, 1000.0);
    }
    dc.vp_org = (0.0, 0.0);
    dc.vp_ext = (1.0, 1.0);

    let mapper = MetafileMapper {
        src_bounds: [0.0, 0.0, 1.0, 1.0],
        dst_bbox: bbox_pt,
        transform,
    };

    let mut dc_stack: Vec<DcState> = Vec::new();
    let mut objects: Vec<Option<GdiObject>> = Vec::new();
    let mut cmds: Vec<SceneCmd> = Vec::new();
    let mut rec_count = 0usize;

    while pos + 6 <= bytes.len() && rec_count < MAX_METAFILE_RECORDS {
        rec_count += 1;
        let rec_words = all.u32_at(pos)? as usize;
        let rec_fn = all.u16_at(pos + 4)?;
        if rec_words < 3 {
            break;
        }
        let rec_bytes = rec_words.checked_mul(2)?;
        if pos.checked_add(rec_bytes)? > bytes.len() {
            break;
        }
        let rec = LeSlice::new(&bytes[pos..pos + rec_bytes]);
        pos += rec_bytes;

        match rec_fn {
            META_EOF => break,
            META_SETWINDOWORG => {
                // WMF order: y, x
                if let (Some(y), Some(x)) = (rec.i16_at(6), rec.i16_at(8)) {
                    dc.win_org = (f64::from(x), f64::from(y));
                }
            }
            META_SETWINDOWEXT => {
                // WMF order: y (height), x (width)
                if let (Some(cy), Some(cx)) = (rec.i16_at(6), rec.i16_at(8)) {
                    dc.win_ext = (f64::from(cx), f64::from(cy));
                }
            }
            META_SAVEDC => {
                if dc_stack.len() < MAX_DC_STACK_DEPTH {
                    dc_stack.push(dc.clone());
                }
            }
            META_RESTOREDC => {
                let rel = rec.i16_at(6).unwrap_or(-1);
                if rel < 0 {
                    let pops = rel.unsigned_abs() as usize;
                    for _ in 0..pops {
                        if let Some(saved) = dc_stack.pop() {
                            dc = saved;
                        }
                    }
                } else if rel > 0 {
                    let target = (rel as usize).saturating_sub(1);
                    if target < dc_stack.len() {
                        dc = dc_stack[target].clone();
                        dc_stack.truncate(target);
                    }
                }
            }
            META_CREATEPENINDIRECT => {
                if let (Some(style), Some(wx), Some(color)) =
                    (rec.u16_at(6), rec.i16_at(8), rec.colorref_at(12))
                {
                    wmf_alloc_object(
                        &mut objects,
                        GdiObject::Pen(GdiPen {
                            null: (style & 0x0F) == 5,
                            color,
                            width: f64::from(wx.abs()),
                            dash: pen_dash_for_style(u32::from(style)),
                        }),
                    );
                }
            }
            META_CREATEBRUSHINDIRECT => {
                if let (Some(style), Some(color), Some(hatch)) =
                    (rec.u16_at(6), rec.colorref_at(8), rec.u16_at(12))
                {
                    wmf_alloc_object(
                        &mut objects,
                        GdiObject::Brush(GdiBrush {
                            null: style == 1,
                            color,
                            hatch_preset: if style == 2 {
                                Some(hatch_preset_for_id(u32::from(hatch)))
                            } else {
                                None
                            },
                        }),
                    );
                }
            }
            META_CREATEFONTINDIRECT => {
                if let (Some(height), Some(weight), Some(italic)) =
                    (rec.i16_at(6), rec.i16_at(14), rec.u8_at(16))
                {
                    let charset = rec.u8_at(19).unwrap_or(1);
                    let face_raw = rec.data.get(24..).unwrap_or(&[]);
                    let family = decode_gdi_ansi_text(face_raw, charset);
                    wmf_alloc_object(
                        &mut objects,
                        GdiObject::Font(GdiFont {
                            family: if family.is_empty() {
                                "DejaVu Sans".to_string()
                            } else {
                                family
                            },
                            height_logical: f64::from(if height == 0 { 12 } else { height.abs() }),
                            bold: weight >= 600,
                            italic: italic != 0,
                            charset,
                        }),
                    );
                }
            }
            META_SELECTOBJECT => {
                if let Some(idx) = rec.u16_at(6)
                    && let Some(Some(obj)) = objects.get(idx as usize)
                {
                    match obj.clone() {
                        GdiObject::Pen(p) => dc.pen = p,
                        GdiObject::Brush(b) => dc.brush = b,
                        GdiObject::Font(f) => dc.font = f,
                    }
                }
            }
            META_DELETEOBJECT => {
                if let Some(idx) = rec.u16_at(6)
                    && let Some(slot) = objects.get_mut(idx as usize)
                {
                    *slot = None;
                }
            }
            META_SETTEXTCOLOR => {
                if let Some(c) = rec.colorref_at(6) {
                    dc.text_color = c;
                }
            }
            META_SETTEXTALIGN => {
                if let Some(a) = rec.u16_at(6) {
                    dc.text_align = u32::from(a);
                }
            }
            META_MOVETO => {
                // WMF order: y, x
                if let (Some(y), Some(x)) = (rec.i16_at(6), rec.i16_at(8)) {
                    dc.cur_pos = (f64::from(x), f64::from(y));
                }
            }
            META_LINETO => {
                // WMF order: y, x
                if let (Some(y), Some(x)) = (rec.i16_at(6), rec.i16_at(8)) {
                    let next = (f64::from(x), f64::from(y));
                    let p0 = mapper.map_logical(&dc, dc.cur_pos.0, dc.cur_pos.1);
                    let p1 = mapper.map_logical(&dc, next.0, next.1);
                    dc.cur_pos = next;
                    let ops = vec![PathOp::MoveTo(p0.0, p0.1), PathOp::LineTo(p1.0, p1.1)];
                    emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, false, true);
                }
            }
            META_RECTANGLE => {
                // WMF order: bottom, right, top, left
                if let (Some(b), Some(r), Some(t), Some(l)) =
                    (rec.i16_at(6), rec.i16_at(8), rec.i16_at(10), rec.i16_at(12))
                {
                    let ops = build_rect_ops(
                        &dc,
                        &mapper,
                        f64::from(l),
                        f64::from(t),
                        f64::from(r),
                        f64::from(b),
                    );
                    emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                }
            }
            META_ELLIPSE => {
                // WMF order: bottom, right, top, left
                if let (Some(b), Some(r), Some(t), Some(l)) =
                    (rec.i16_at(6), rec.i16_at(8), rec.i16_at(10), rec.i16_at(12))
                {
                    let ops = build_ellipse_ops(
                        &dc,
                        &mapper,
                        f64::from(l),
                        f64::from(t),
                        f64::from(r),
                        f64::from(b),
                    );
                    emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                }
            }
            META_ROUNDRECT => {
                // WMF order: height, width, bottom, right, top, left
                if let (Some(ch), Some(cw), Some(b), Some(r), Some(t), Some(l)) = (
                    rec.i16_at(6),
                    rec.i16_at(8),
                    rec.i16_at(10),
                    rec.i16_at(12),
                    rec.i16_at(14),
                    rec.i16_at(16),
                ) {
                    let ops = build_round_rect_ops(
                        &dc,
                        &mapper,
                        f64::from(l),
                        f64::from(t),
                        f64::from(r),
                        f64::from(b),
                        f64::from(cw),
                        f64::from(ch),
                    );
                    emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                }
            }
            META_POLYGON | META_POLYLINE => {
                let closed = rec_fn == META_POLYGON;
                if let Some(cnt) = rec.i16_at(6)
                    && cnt >= 2
                    && let Some(pts) = read_points_16(rec, 8, cnt as usize)
                {
                    let mut ops = Vec::with_capacity(pts.len() + usize::from(closed));
                    let p0 = mapper.map_logical(&dc, pts[0].0, pts[0].1);
                    ops.push(PathOp::MoveTo(p0.0, p0.1));
                    for &(x, y) in &pts[1..] {
                        let p = mapper.map_logical(&dc, x, y);
                        ops.push(PathOp::LineTo(p.0, p.1));
                    }
                    if closed {
                        ops.push(PathOp::Close);
                    }
                    emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, closed, true);
                }
            }
            META_POLYPOLYGON => {
                if let Some(n_polys) = rec.u16_at(6) {
                    let np = n_polys as usize;
                    if np <= MAX_POINTS_PER_RECORD {
                        let mut counts = Vec::with_capacity(np);
                        let mut total = 0usize;
                        let mut ok = true;
                        for i in 0..np {
                            if let Some(c) = rec.u16_at(8 + i * 2) {
                                counts.push(c as usize);
                                total = total.saturating_add(c as usize);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        let pts_off = 8 + np * 2;
                        if ok && let Some(pts) = read_points_16(rec, pts_off, total) {
                            let mut ops = Vec::with_capacity(total + np);
                            let mut cursor = 0usize;
                            for c in counts {
                                if cursor + c > pts.len() {
                                    break;
                                }
                                if c >= 2 {
                                    let p0 = mapper.map_logical(&dc, pts[cursor].0, pts[cursor].1);
                                    ops.push(PathOp::MoveTo(p0.0, p0.1));
                                    for &(x, y) in &pts[cursor + 1..cursor + c] {
                                        let p = mapper.map_logical(&dc, x, y);
                                        ops.push(PathOp::LineTo(p.0, p.1));
                                    }
                                    ops.push(PathOp::Close);
                                }
                                cursor += c;
                            }
                            emit_fill_and_stroke(&mut cmds, ops, &dc, &mapper, true, true);
                        }
                    }
                }
            }
            META_TEXTOUT => {
                // WMF order: string_len (i16), string bytes (padded to even), y (i16), x (i16)
                if let Some(len) = rec.i16_at(6)
                    && len > 0
                {
                    let slen = len as usize;
                    let padded = slen + (slen % 2);
                    if let (Some(raw_str), Some(y), Some(x)) = (
                        rec.subslice(8, slen),
                        rec.i16_at(8 + padded),
                        rec.i16_at(10 + padded),
                    ) {
                        let text = decode_gdi_ansi_text(raw_str, dc.font.charset);
                        emit_metafile_text(
                            &mut cmds,
                            &dc,
                            &mapper,
                            f64::from(x),
                            f64::from(y),
                            text,
                        );
                    }
                }
            }
            META_EXTTEXTOUT => {
                // WMF order: y (i16), x (i16), string_len (i16), fw_opts (u16), [rect 8B], string
                if let (Some(y), Some(x), Some(len), Some(opts)) =
                    (rec.i16_at(6), rec.i16_at(8), rec.i16_at(10), rec.u16_at(12))
                    && len > 0
                {
                    let str_off = if (opts & 0x0006) != 0 { 22 } else { 14 };
                    if let Some(raw_str) = rec.subslice(str_off, len as usize) {
                        let text = decode_gdi_ansi_text(raw_str, dc.font.charset);
                        emit_metafile_text(
                            &mut cmds,
                            &dc,
                            &mapper,
                            f64::from(x),
                            f64::from(y),
                            text,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    Some(cmds)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn push_wmf_rec(buf: &mut Vec<u8>, func: u16, payload: &[u8]) {
        let mut padded = payload.to_vec();
        if !padded.len().is_multiple_of(2) {
            padded.push(0);
        }
        let words = (3 + padded.len() / 2) as u32;
        buf.extend_from_slice(&words.to_le_bytes());
        buf.extend_from_slice(&func.to_le_bytes());
        buf.extend_from_slice(&padded);
    }

    fn build_wmf_font_payload(height: i16, charset: u8, face_bytes: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&height.to_le_bytes()); // 0..2 height
        p.extend_from_slice(&0i16.to_le_bytes()); // 2..4 width
        p.extend_from_slice(&0i16.to_le_bytes()); // 4..6 escapement
        p.extend_from_slice(&0i16.to_le_bytes()); // 6..8 orientation
        p.extend_from_slice(&400i16.to_le_bytes()); // 8..10 weight
        p.push(0); // 10 italic
        p.push(0); // 11 underline
        p.push(0); // 12 strikeout
        p.push(charset); // 13 charset (rec offset 19)
        p.extend_from_slice(&[0, 0, 0, 0]); // 14..18 precision/quality/pitch
        p.extend_from_slice(face_bytes);
        p.push(0);
        p
    }

    fn build_wmf_header(records_payload: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        // Aldus placeable header (22 bytes)
        buf.extend_from_slice(&0x9AC6_CDD7u32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0i16.to_le_bytes());
        buf.extend_from_slice(&0i16.to_le_bytes());
        buf.extend_from_slice(&400i16.to_le_bytes());
        buf.extend_from_slice(&200i16.to_le_bytes());
        buf.extend_from_slice(&1440u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        // Standard WMF header (18 bytes)
        let total_words = (9 + records_payload.len() / 2) as u32;
        buf.extend_from_slice(&1u16.to_le_bytes()); // type = memory
        buf.extend_from_slice(&9u16.to_le_bytes()); // header size in words
        buf.extend_from_slice(&0x0300u16.to_le_bytes()); // version
        buf.extend_from_slice(&total_words.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes()); // num objects
        buf.extend_from_slice(&64u32.to_le_bytes()); // max record
        buf.extend_from_slice(&0u16.to_le_bytes()); // no params
        buf.extend_from_slice(records_payload);
        buf
    }

    #[test]
    fn wmf_gbk_text_and_font_name_decoding() {
        let (gbk_font, _, _) = encoding_rs::GBK.encode("宋体");
        let (gbk_text1, _, _) = encoding_rs::GBK.encode("三角形ABC");
        let (gbk_text2, _, _) = encoding_rs::GBK.encode("物理公式：解");
        let (gbk_default_text, _, _) = encoding_rs::GBK.encode("勾股定理");

        let mut recs = Vec::new();
        // Window org/ext (0,0)-(400,200)
        push_wmf_rec(&mut recs, META_SETWINDOWORG, &[0, 0, 0, 0]);
        let mut ext = Vec::new();
        ext.extend_from_slice(&200i16.to_le_bytes());
        ext.extend_from_slice(&400i16.to_le_bytes());
        push_wmf_rec(&mut recs, META_SETWINDOWEXT, &ext);

        // Slot 0: GB2312_CHARSET (134) font named "宋体"
        let font0 = build_wmf_font_payload(-24, GDI_GB2312_CHARSET, &gbk_font);
        push_wmf_rec(&mut recs, META_CREATEFONTINDIRECT, &font0);
        push_wmf_rec(&mut recs, META_SELECTOBJECT, &0u16.to_le_bytes());

        // META_TEXTOUT "三角形ABC"
        let mut to = Vec::new();
        to.extend_from_slice(&(gbk_text1.len() as i16).to_le_bytes());
        to.extend_from_slice(&gbk_text1);
        if gbk_text1.len() % 2 != 0 {
            to.push(0);
        }
        to.extend_from_slice(&50i16.to_le_bytes()); // y
        to.extend_from_slice(&20i16.to_le_bytes()); // x
        push_wmf_rec(&mut recs, META_TEXTOUT, &to);

        // META_EXTTEXTOUT "物理公式：解"
        let mut eto = Vec::new();
        eto.extend_from_slice(&100i16.to_le_bytes()); // y
        eto.extend_from_slice(&20i16.to_le_bytes()); // x
        eto.extend_from_slice(&(gbk_text2.len() as i16).to_le_bytes());
        eto.extend_from_slice(&0u16.to_le_bytes()); // fw_opts = 0 (no rect)
        eto.extend_from_slice(&gbk_text2);
        push_wmf_rec(&mut recs, META_EXTTEXTOUT, &eto);

        // Slot 1: DEFAULT_CHARSET (1) font carrying valid GBK "勾股定理"
        let font1 = build_wmf_font_payload(-20, 1, b"SimHei");
        push_wmf_rec(&mut recs, META_CREATEFONTINDIRECT, &font1);
        push_wmf_rec(&mut recs, META_SELECTOBJECT, &1u16.to_le_bytes());
        let mut to2 = Vec::new();
        to2.extend_from_slice(&(gbk_default_text.len() as i16).to_le_bytes());
        to2.extend_from_slice(&gbk_default_text);
        if gbk_default_text.len() % 2 != 0 {
            to2.push(0);
        }
        to2.extend_from_slice(&140i16.to_le_bytes());
        to2.extend_from_slice(&20i16.to_le_bytes());
        push_wmf_rec(&mut recs, META_TEXTOUT, &to2);

        // Slot 2: ANSI_CHARSET (0) font with single-byte Latin-1 "caf\xE9 \xB1 5"
        let font2 = build_wmf_font_payload(-18, 0, b"Arial");
        push_wmf_rec(&mut recs, META_CREATEFONTINDIRECT, &font2);
        push_wmf_rec(&mut recs, META_SELECTOBJECT, &2u16.to_le_bytes());
        let latin1_bytes = b"caf\xE9 \xB1 5";
        let mut to3 = Vec::new();
        to3.extend_from_slice(&(latin1_bytes.len() as i16).to_le_bytes());
        to3.extend_from_slice(latin1_bytes);
        if !latin1_bytes.len().is_multiple_of(2) {
            to3.push(0);
        }
        to3.extend_from_slice(&170i16.to_le_bytes());
        to3.extend_from_slice(&20i16.to_le_bytes());
        push_wmf_rec(&mut recs, META_TEXTOUT, &to3);

        // Slot 3: SYMBOL_CHARSET (2) preserves raw bytes for MathType Symbol/MT Extra
        let font3 = build_wmf_font_payload(-18, GDI_SYMBOL_CHARSET, b"Symbol");
        push_wmf_rec(&mut recs, META_CREATEFONTINDIRECT, &font3);
        push_wmf_rec(&mut recs, META_SELECTOBJECT, &3u16.to_le_bytes());
        let sym_bytes = [0xD6u8, 0xD0u8]; // would look like GBK "中" if charset weren't respected
        let mut to4 = Vec::new();
        to4.extend_from_slice(&(sym_bytes.len() as i16).to_le_bytes());
        to4.extend_from_slice(&sym_bytes);
        to4.extend_from_slice(&190i16.to_le_bytes());
        to4.extend_from_slice(&20i16.to_le_bytes());
        push_wmf_rec(&mut recs, META_TEXTOUT, &to4);

        push_wmf_rec(&mut recs, META_EOF, &[]);
        let wmf = build_wmf_header(&recs);

        let cmds = decode_metafile_to_scene(&wmf, [0.0, 0.0, 400.0, 200.0], Affine2D::identity())
            .expect("decode gbk wmf");
        let texts: Vec<(&str, &str)> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCmd::DrawText(t) => Some((t.font.as_str(), t.text.as_str())),
                _ => None,
            })
            .collect();

        assert_eq!(texts.len(), 5);
        assert_eq!(texts[0], ("宋体", "三角形ABC"));
        assert_eq!(texts[1], ("宋体", "物理公式：解"));
        assert_eq!(texts[2], ("SimHei", "勾股定理"));
        assert_eq!(texts[3], ("Arial", "café ± 5"));
        assert_eq!(texts[4], ("Symbol", "\u{00D6}\u{00D0}"));
    }

    #[test]
    fn emf_exttextouta_gbk_decoding() {
        fn push_emf_rec(buf: &mut Vec<u8>, rtype: u32, payload: &[u8]) {
            let mut padded = payload.to_vec();
            while !padded.len().is_multiple_of(4) {
                padded.push(0);
            }
            let rsize = (8 + padded.len()) as u32;
            buf.extend_from_slice(&rtype.to_le_bytes());
            buf.extend_from_slice(&rsize.to_le_bytes());
            buf.extend_from_slice(&padded);
        }

        let mut emf = Vec::new();
        // EMR_HEADER (88 bytes)
        let mut hdr = vec![0u8; 80];
        // Bounds: (0, 0, 300, 100)
        hdr[8..12].copy_from_slice(&300i32.to_le_bytes());
        hdr[12..16].copy_from_slice(&100i32.to_le_bytes());
        // Signature " EMF" at record offset 40 -> payload offset 32
        hdr[32..36].copy_from_slice(&0x464D_4520u32.to_le_bytes());
        push_emf_rec(&mut emf, EMR_HEADER, &hdr);

        // EMR_EXTCREATEFONTINDIRECTW (ih=1, lfCharSet=134 at rec offset 35 -> payload offset 27)
        let mut fpay = vec![0u8; 104];
        fpay[0..4].copy_from_slice(&1u32.to_le_bytes()); // ihFont = 1
        fpay[4..8].copy_from_slice(&(-24i32).to_le_bytes()); // lfHeight
        fpay[20..24].copy_from_slice(&400i32.to_le_bytes()); // lfWeight
        fpay[27] = GDI_GB2312_CHARSET; // lfCharSet
        let face_u16: Vec<u16> = "SimSun".encode_utf16().collect();
        for (i, cu) in face_u16.iter().enumerate() {
            fpay[32 + i * 2..34 + i * 2].copy_from_slice(&cu.to_le_bytes());
        }
        push_emf_rec(&mut emf, EMR_EXTCREATEFONTINDIRECTW, &fpay);
        push_emf_rec(&mut emf, EMR_SELECTOBJECT, &1u32.to_le_bytes());

        // EMR_EXTTEXTOUTA with GBK "化学方程式"
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode("化学方程式");
        let mut eto = vec![0u8; 68]; // record header 8 + 68 = 76 -> offString = 76
        eto[28..32].copy_from_slice(&10i32.to_le_bytes()); // rx at rec offset 36
        eto[32..36].copy_from_slice(&40i32.to_le_bytes()); // ry at rec offset 40
        eto[36..40].copy_from_slice(&(gbk_bytes.len() as u32).to_le_bytes()); // nChars at rec offset 44
        eto[40..44].copy_from_slice(&76u32.to_le_bytes()); // offString at rec offset 48
        eto.extend_from_slice(&gbk_bytes);
        push_emf_rec(&mut emf, EMR_EXTTEXTOUTA, &eto);

        push_emf_rec(&mut emf, EMR_EOF, &[0u8; 12]);

        let cmds = decode_metafile_to_scene(&emf, [0.0, 0.0, 300.0, 100.0], Affine2D::identity())
            .expect("decode gbk emf");
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "化学方程式" && t.font == "SimSun")),
            "expected decoded GBK EMF text '化学方程式', got: {cmds:?}"
        );
    }
}
