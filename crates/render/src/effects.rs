//! Offscreen effect compositing pipeline and separable Gaussian blur on premultiplied RGBA `tiny_skia::Pixmap`.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use oxpage_model::{Rgba, SceneEffect};
use tiny_skia::{BlendMode, FilterQuality, IntSize, Mask, Pixmap, PixmapPaint, Transform};

/// Maximum blur sigma in pixels to prevent excessive CPU work on malformed inputs.
const MAX_SIGMA_PX: f32 = 256.0;

/// Compute 3 box sizes (each an odd positive integer) approximating a Gaussian of `sigma`.
/// Based on Peter Kovesi's `boxesForGauss(sigma, 3)`.
fn boxes_for_gauss_3(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let w_ideal = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    wl = wl.max(1);
    let wu = wl + 2;

    let wl_f = wl as f32;
    let m_ideal =
        (12.0 * sigma * sigma - n * wl_f * wl_f - 4.0 * n * wl_f - 3.0 * n) / (-4.0 * wl_f - 4.0);
    let m = m_ideal.round().clamp(0.0, n) as usize;

    [
        if 0 < m { wl } else { wu },
        if 1 < m { wl } else { wu },
        if 2 < m { wl } else { wu },
    ]
}

/// 1D horizontal box blur pass on 8.8 fixed-point RGBA (`u16` values in `0..=65280`).
fn box_blur_h_u16(src: &[u16], dst: &mut [u16], w: usize, h: usize, r: usize) {
    if r == 0 || w == 0 || h == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let denom = (2 * r + 1) as u64;
    let half = denom / 2;
    let w_max = (w - 1) as isize;
    let r_i = r as isize;

    for y in 0..h {
        let row_off = y * w * 4;
        let mut sr = 0u64;
        let mut sg = 0u64;
        let mut sb = 0u64;
        let mut sa = 0u64;

        for k in -r_i..=r_i {
            let sx = k.clamp(0, w_max) as usize;
            let idx = row_off + sx * 4;
            sr += u64::from(src[idx]);
            sg += u64::from(src[idx + 1]);
            sb += u64::from(src[idx + 2]);
            sa += u64::from(src[idx + 3]);
        }

        for x in 0..w {
            let out_idx = row_off + x * 4;
            let a = ((sa + half) / denom).min(65280) as u16;
            dst[out_idx] = (((sr + half) / denom) as u16).min(a);
            dst[out_idx + 1] = (((sg + half) / denom) as u16).min(a);
            dst[out_idx + 2] = (((sb + half) / denom) as u16).min(a);
            dst[out_idx + 3] = a;

            let rem_x = (x as isize - r_i).clamp(0, w_max) as usize;
            let add_x = (x as isize + r_i + 1).clamp(0, w_max) as usize;
            let rem_idx = row_off + rem_x * 4;
            let add_idx = row_off + add_x * 4;

            sr = sr + u64::from(src[add_idx]) - u64::from(src[rem_idx]);
            sg = sg + u64::from(src[add_idx + 1]) - u64::from(src[rem_idx + 1]);
            sb = sb + u64::from(src[add_idx + 2]) - u64::from(src[rem_idx + 2]);
            sa = sa + u64::from(src[add_idx + 3]) - u64::from(src[rem_idx + 3]);
        }
    }
}

/// 1D vertical box blur pass on 8.8 fixed-point RGBA (`u16` values in `0..=65280`).
fn box_blur_v_u16(src: &[u16], dst: &mut [u16], w: usize, h: usize, r: usize) {
    if r == 0 || w == 0 || h == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let denom = (2 * r + 1) as u64;
    let half = denom / 2;
    let h_max = (h - 1) as isize;
    let r_i = r as isize;
    let stride = w * 4;

    for x in 0..w {
        let col_off = x * 4;
        let mut sr = 0u64;
        let mut sg = 0u64;
        let mut sb = 0u64;
        let mut sa = 0u64;

        for k in -r_i..=r_i {
            let sy = k.clamp(0, h_max) as usize;
            let idx = sy * stride + col_off;
            sr += u64::from(src[idx]);
            sg += u64::from(src[idx + 1]);
            sb += u64::from(src[idx + 2]);
            sa += u64::from(src[idx + 3]);
        }

        for y in 0..h {
            let out_idx = y * stride + col_off;
            let a = ((sa + half) / denom).min(65280) as u16;
            dst[out_idx] = (((sr + half) / denom) as u16).min(a);
            dst[out_idx + 1] = (((sg + half) / denom) as u16).min(a);
            dst[out_idx + 2] = (((sb + half) / denom) as u16).min(a);
            dst[out_idx + 3] = a;

            let rem_y = (y as isize - r_i).clamp(0, h_max) as usize;
            let add_y = (y as isize + r_i + 1).clamp(0, h_max) as usize;
            let rem_idx = rem_y * stride + col_off;
            let add_idx = add_y * stride + col_off;

            sr = sr + u64::from(src[add_idx]) - u64::from(src[rem_idx]);
            sg = sg + u64::from(src[add_idx + 1]) - u64::from(src[rem_idx + 1]);
            sb = sb + u64::from(src[add_idx + 2]) - u64::from(src[rem_idx + 2]);
            sa = sa + u64::from(src[add_idx + 3]) - u64::from(src[rem_idx + 3]);
        }
    }
}

/// Exact small-kernel separable 1D Gaussian blur for sub-pixel sigmas (`0.05 < sigma < 1.0`).
fn small_gaussian_blur(src: &Pixmap, sigma: f32) -> Option<Pixmap> {
    let w = src.width() as usize;
    let h = src.height() as usize;
    let radius = (sigma * 3.0).ceil().clamp(1.0, 4.0) as isize;
    let klen = (2 * radius + 1) as usize;
    let mut kernel = Vec::with_capacity(klen);
    let inv_2s2 = 1.0 / (2.0 * f64::from(sigma) * f64::from(sigma));
    let mut sum = 0.0f64;
    for k in -radius..=radius {
        let kf = k as f64;
        let v = (-kf * kf * inv_2s2).exp();
        kernel.push(v);
        sum += v;
    }
    if sum <= 0.0 {
        return Some(src.clone());
    }
    for v in &mut kernel {
        *v /= sum;
    }

    let raw = src.data();
    let mut tmp = vec![0.0f32; raw.len()];
    let w_max = (w - 1) as isize;
    let h_max = (h - 1) as isize;

    // Horizontal pass
    for y in 0..h {
        let row_off = y * w * 4;
        for x in 0..w {
            let mut acc = [0.0f64; 4];
            for (ki, &kw) in kernel.iter().enumerate() {
                let sx = (x as isize + ki as isize - radius).clamp(0, w_max) as usize;
                let idx = row_off + sx * 4;
                acc[0] += f64::from(raw[idx]) * kw;
                acc[1] += f64::from(raw[idx + 1]) * kw;
                acc[2] += f64::from(raw[idx + 2]) * kw;
                acc[3] += f64::from(raw[idx + 3]) * kw;
            }
            let out = row_off + x * 4;
            tmp[out] = acc[0] as f32;
            tmp[out + 1] = acc[1] as f32;
            tmp[out + 2] = acc[2] as f32;
            tmp[out + 3] = acc[3] as f32;
        }
    }

    // Vertical pass
    let mut out_bytes = vec![0u8; raw.len()];
    let stride = w * 4;
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f64; 4];
            for (ki, &kw) in kernel.iter().enumerate() {
                let sy = (y as isize + ki as isize - radius).clamp(0, h_max) as usize;
                let idx = sy * stride + x * 4;
                acc[0] += f64::from(tmp[idx]) * kw;
                acc[1] += f64::from(tmp[idx + 1]) * kw;
                acc[2] += f64::from(tmp[idx + 2]) * kw;
                acc[3] += f64::from(tmp[idx + 3]) * kw;
            }
            let out = y * stride + x * 4;
            let a = acc[3].round().clamp(0.0, 255.0) as u8;
            out_bytes[out] = (acc[0].round().clamp(0.0, 255.0) as u8).min(a);
            out_bytes[out + 1] = (acc[1].round().clamp(0.0, 255.0) as u8).min(a);
            out_bytes[out + 2] = (acc[2].round().clamp(0.0, 255.0) as u8).min(a);
            out_bytes[out + 3] = a;
        }
    }

    let size = IntSize::from_wh(src.width(), src.height())?;
    Pixmap::from_vec(out_bytes, size)
}

/// Fast, zero-unsafe, zero-panic separable 3-pass box/Gaussian blur on a premultiplied RGBA `Pixmap`.
pub fn gaussian_blur_pixmap(src: &Pixmap, sigma_px: f32) -> Option<Pixmap> {
    let w = src.width() as usize;
    let h = src.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }
    if !sigma_px.is_finite() || sigma_px <= 0.05 {
        return Some(src.clone());
    }
    let sigma = sigma_px.min(MAX_SIGMA_PX);
    if sigma < 1.0 {
        return small_gaussian_blur(src, sigma);
    }

    let raw = src.data();
    let len = raw.len();
    let mut buf_a = Vec::new();
    buf_a.try_reserve_exact(len).ok()?;
    for &b in raw {
        buf_a.push(u16::from(b) << 8);
    }
    let mut buf_b = Vec::new();
    buf_b.try_reserve_exact(len).ok()?;
    buf_b.resize(len, 0u16);

    let boxes = boxes_for_gauss_3(sigma);
    for box_w in boxes {
        let r = (box_w - 1) / 2;
        box_blur_h_u16(&buf_a, &mut buf_b, w, h, r);
        box_blur_v_u16(&buf_b, &mut buf_a, w, h, r);
    }

    let mut out_bytes = Vec::new();
    out_bytes.try_reserve_exact(len).ok()?;
    for px in buf_a.as_chunks::<4>().0 {
        let a = ((u32::from(px[3]) + 128) >> 8).min(255) as u8;
        let r = (((u32::from(px[0]) + 128) >> 8).min(255) as u8).min(a);
        let g = (((u32::from(px[1]) + 128) >> 8).min(255) as u8).min(a);
        let b = (((u32::from(px[2]) + 128) >> 8).min(255) as u8).min(a);
        out_bytes.extend_from_slice(&[r, g, b, a]);
    }

    let size = IntSize::from_wh(src.width(), src.height())?;
    Pixmap::from_vec(out_bytes, size)
}

/// Extract the alpha channel of `layer` and tint it to `color` (producing a premultiplied RGBA `Pixmap`).
fn tint_alpha_pixmap(layer: &Pixmap, color: Rgba) -> Option<Pixmap> {
    let raw = layer.data();
    let mut out = Vec::with_capacity(raw.len());
    let ca = f32::from(color.a) / 255.0;
    let cr = f32::from(color.r);
    let cg = f32::from(color.g);
    let cb = f32::from(color.b);

    for px in raw.as_chunks::<4>().0 {
        let la = f32::from(px[3]) / 255.0;
        let ea = (la * ca).clamp(0.0, 1.0);
        let ab = (ea * 255.0).round().clamp(0.0, 255.0) as u8;
        let rb = ((cr * ea).round().clamp(0.0, 255.0) as u8).min(ab);
        let gb = ((cg * ea).round().clamp(0.0, 255.0) as u8).min(ab);
        let bb = ((cb * ea).round().clamp(0.0, 255.0) as u8).min(ab);
        out.extend_from_slice(&[rb, gb, bb, ab]);
    }

    let size = IntSize::from_wh(layer.width(), layer.height())?;
    Pixmap::from_vec(out, size)
}

/// Build an offset inverted-alpha shadow map tinted to `color` for `InnerShadow`.
fn shifted_inverted_alpha_pixmap(
    layer: &Pixmap,
    dx_px: f32,
    dy_px: f32,
    color: Rgba,
) -> Option<Pixmap> {
    let w = layer.width() as usize;
    let h = layer.height() as usize;
    let raw = layer.data();
    let mut out = Vec::with_capacity(raw.len());

    let ox = dx_px.round() as isize;
    let oy = dy_px.round() as isize;
    let ca = f32::from(color.a) / 255.0;
    let cr = f32::from(color.r);
    let cg = f32::from(color.g);
    let cb = f32::from(color.b);

    for y in 0..h {
        let sy = y as isize - oy;
        for x in 0..w {
            let sx = x as isize - ox;
            let src_a = if sx >= 0 && sx < w as isize && sy >= 0 && sy < h as isize {
                raw[(sy as usize * w + sx as usize) * 4 + 3]
            } else {
                0
            };
            let inv_a = f32::from(255 - src_a) / 255.0;
            let ea = (inv_a * ca).clamp(0.0, 1.0);
            let ab = (ea * 255.0).round().clamp(0.0, 255.0) as u8;
            let rb = ((cr * ea).round().clamp(0.0, 255.0) as u8).min(ab);
            let gb = ((cg * ea).round().clamp(0.0, 255.0) as u8).min(ab);
            let bb = ((cb * ea).round().clamp(0.0, 255.0) as u8).min(ab);
            out.extend_from_slice(&[rb, gb, bb, ab]);
        }
    }

    let size = IntSize::from_wh(layer.width(), layer.height())?;
    Pixmap::from_vec(out, size)
}

/// Mask `src` premultiplied RGBA pixels by `mask_layer`'s alpha channel.
fn mask_by_layer_alpha(src: &Pixmap, mask_layer: &Pixmap) -> Option<Pixmap> {
    let sdata = src.data();
    let mdata = mask_layer.data();
    if sdata.len() != mdata.len() {
        return None;
    }
    let mut out = Vec::with_capacity(sdata.len());
    for (spx, mpx) in sdata
        .as_chunks::<4>()
        .0
        .iter()
        .zip(mdata.as_chunks::<4>().0.iter())
    {
        let ma = f32::from(mpx[3]) / 255.0;
        let a = (f32::from(spx[3]) * ma).round().clamp(0.0, 255.0) as u8;
        let r = ((f32::from(spx[0]) * ma).round().clamp(0.0, 255.0) as u8).min(a);
        let g = ((f32::from(spx[1]) * ma).round().clamp(0.0, 255.0) as u8).min(a);
        let b = ((f32::from(spx[2]) * ma).round().clamp(0.0, 255.0) as u8).min(a);
        out.extend_from_slice(&[r, g, b, a]);
    }
    let size = IntSize::from_wh(src.width(), src.height())?;
    Pixmap::from_vec(out, size)
}

/// Find tight vertical non-transparent pixel bounds `[min_y, max_y_excl]` of `layer`.
fn find_layer_y_bounds(layer: &Pixmap) -> Option<(usize, usize)> {
    let w = layer.width() as usize;
    let h = layer.height() as usize;
    let data = layer.data();
    let mut min_y = h;
    let mut max_y = 0usize;
    for y in 0..h {
        let row = &data[y * w * 4..(y + 1) * w * 4];
        if row.as_chunks::<4>().0.iter().any(|px| px[3] > 0) {
            min_y = min_y.min(y);
            max_y = max_y.max(y + 1);
        }
    }
    if min_y < max_y {
        Some((min_y, max_y))
    } else {
        None
    }
}

/// DrawingML outer-shadow Gaussian blur scaling factor (1.0 per ECMA-376 blurRad).
pub(crate) const OUTER_SHADOW_BLUR_FACTOR: f32 = 1.0;

/// Build the standalone blurred shadow / glow / reflection overlay (without the crisp layer itself).
/// Useful for both PNG compositing and hybrid vector+effect PDF export.
pub(crate) fn build_outer_effect_pixmap(
    layer: &Pixmap,
    effect: &SceneEffect,
    bbox_pt: [f64; 4],
    scale: f32,
) -> Option<(Pixmap, Transform)> {
    match *effect {
        SceneEffect::OuterShadow {
            blur_pt,
            dist_pt,
            dir_deg,
            color,
        } => {
            let tinted = tint_alpha_pixmap(layer, color)?;
            let eff_blur_px = (blur_pt as f32 * scale * OUTER_SHADOW_BLUR_FACTOR).max(0.0);
            let sigma = eff_blur_px * 0.5;
            let blurred = gaussian_blur_pixmap(&tinted, sigma)?;
            let rad = (dir_deg as f32).to_radians();
            let dx = dist_pt as f32 * scale * rad.cos();
            let dy = dist_pt as f32 * scale * rad.sin();
            Some((blurred, Transform::from_translate(dx, dy)))
        }
        SceneEffect::Glow { rad_pt, color } => {
            let tinted = tint_alpha_pixmap(layer, color)?;
            // Glow boundary expansion factor is 1.0 (matching standard Gaussian blur radius).
            let sigma = (rad_pt as f32 * scale * 0.5).max(0.0);
            let blurred = gaussian_blur_pixmap(&tinted, sigma)?;
            Some((blurred, Transform::identity()))
        }
        SceneEffect::Reflection {
            blur_pt,
            dist_pt,
            start_alpha,
            end_alpha,
            fade_dir_deg,
        } => {
            let w = layer.width() as usize;
            let h = layer.height() as usize;
            let (top_px, bot_px) = if bbox_pt[3] > bbox_pt[1] {
                (bbox_pt[1] as f32 * scale, bbox_pt[3] as f32 * scale)
            } else if let Some((y0, y1)) = find_layer_y_bounds(layer) {
                (y0 as f32, y1 as f32)
            } else {
                return None;
            };
            let span_h = (bot_px - top_px).max(1.0);
            let dist_px = dist_pt as f32 * scale;
            let refl_top = bot_px + dist_px;
            let invert_fade = fade_dir_deg.rem_euclid(360.0) > 180.0;

            let src_data = layer.data();
            let mut refl_bytes = vec![0u8; src_data.len()];
            let stride = w * 4;

            for dst_y in 0..h {
                let dy = dst_y as f32 - refl_top;
                if dy < 0.0 || dy > span_h {
                    continue;
                }
                // Mirror source row around `bot_px`: dy=0 maps to `bot_px - 1`, dy=span_h maps to `top_px`.
                let src_yf = (bot_px - 1.0 - dy).round();
                if src_yf < 0.0 || src_yf >= h as f32 {
                    continue;
                }
                let src_y = src_yf as usize;
                let mut t = (dy / span_h).clamp(0.0, 1.0);
                if invert_fade {
                    t = 1.0 - t;
                }
                let fade = (start_alpha + (end_alpha - start_alpha) * t).clamp(0.0, 1.0);
                if fade <= 0.001 {
                    continue;
                }

                let src_row = &src_data[src_y * stride..(src_y + 1) * stride];
                let dst_row = &mut refl_bytes[dst_y * stride..(dst_y + 1) * stride];
                for (spx, dpx) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
                {
                    if spx[3] == 0 {
                        continue;
                    }
                    let a = (f32::from(spx[3]) * fade).round().clamp(0.0, 255.0) as u8;
                    dpx[0] = ((f32::from(spx[0]) * fade).round().clamp(0.0, 255.0) as u8).min(a);
                    dpx[1] = ((f32::from(spx[1]) * fade).round().clamp(0.0, 255.0) as u8).min(a);
                    dpx[2] = ((f32::from(spx[2]) * fade).round().clamp(0.0, 255.0) as u8).min(a);
                    dpx[3] = a;
                }
            }

            let size = IntSize::from_wh(layer.width(), layer.height())?;
            let refl_pix = Pixmap::from_vec(refl_bytes, size)?;
            let sigma = (blur_pt as f32 * scale * 0.5).max(0.0);
            let final_refl = if sigma > 0.05 {
                gaussian_blur_pixmap(&refl_pix, sigma)?
            } else {
                refl_pix
            };
            Some((final_refl, Transform::identity()))
        }
        _ => None,
    }
}

/// Apply `effect` to `layer` and composite the result onto `parent`.
pub fn composite_effect_layer(
    parent: &mut Pixmap,
    layer: &Pixmap,
    effect: &SceneEffect,
    bbox_pt: [f64; 4],
    scale: f32,
    clip_mask: Option<&Mask>,
) {
    let paint_over = PixmapPaint {
        opacity: 1.0,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Bilinear,
    };

    match *effect {
        SceneEffect::OuterShadow { .. } | SceneEffect::Glow { .. } => {
            if let Some((under, tf)) = build_outer_effect_pixmap(layer, effect, bbox_pt, scale) {
                parent.draw_pixmap(0, 0, under.as_ref(), &paint_over, tf, clip_mask);
            }
            parent.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &paint_over,
                Transform::identity(),
                clip_mask,
            );
        }
        SceneEffect::InnerShadow {
            blur_pt,
            dist_pt,
            dir_deg,
            color,
        } => {
            let mut combined = layer.clone();
            let rad = (dir_deg as f32).to_radians();
            let dx = dist_pt as f32 * scale * rad.cos();
            let dy = dist_pt as f32 * scale * rad.sin();
            if let Some(inv) = shifted_inverted_alpha_pixmap(layer, dx, dy, color) {
                let sigma = (blur_pt as f32 * scale * 0.5).max(0.0);
                if let Some(blurred) = gaussian_blur_pixmap(&inv, sigma)
                    && let Some(masked) = mask_by_layer_alpha(&blurred, layer)
                {
                    combined.draw_pixmap(
                        0,
                        0,
                        masked.as_ref(),
                        &paint_over,
                        Transform::identity(),
                        None,
                    );
                }
            }
            parent.draw_pixmap(
                0,
                0,
                combined.as_ref(),
                &paint_over,
                Transform::identity(),
                clip_mask,
            );
        }
        SceneEffect::SoftEdge { rad_pt } => {
            let sigma = (rad_pt as f32 * scale * 0.5).max(0.0);
            if sigma > 0.05
                && let Some(blurred) = gaussian_blur_pixmap(layer, sigma)
                && let Some(size) = IntSize::from_wh(layer.width(), layer.height())
            {
                let sdata = layer.data();
                let bdata = blurred.data();
                let mut out = Vec::with_capacity(sdata.len());
                for (spx, bpx) in sdata
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(bdata.as_chunks::<4>().0.iter())
                {
                    if spx[3] == 0 {
                        out.extend_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let ba = f32::from(bpx[3]) / 255.0;
                    // Smoothly erode alpha near boundaries: 0.5 at edge -> 0.0, 1.0 deep inside -> 1.0.
                    let factor = ((ba - 0.5) * 2.0).clamp(0.0, 1.0);
                    let a = (f32::from(spx[3]) * factor).round().clamp(0.0, 255.0) as u8;
                    let r = ((f32::from(spx[0]) * factor).round().clamp(0.0, 255.0) as u8).min(a);
                    let g = ((f32::from(spx[1]) * factor).round().clamp(0.0, 255.0) as u8).min(a);
                    let b = ((f32::from(spx[2]) * factor).round().clamp(0.0, 255.0) as u8).min(a);
                    out.extend_from_slice(&[r, g, b, a]);
                }
                if let Some(soft) = Pixmap::from_vec(out, size) {
                    parent.draw_pixmap(
                        0,
                        0,
                        soft.as_ref(),
                        &paint_over,
                        Transform::identity(),
                        clip_mask,
                    );
                    return;
                }
            }
            parent.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &paint_over,
                Transform::identity(),
                clip_mask,
            );
        }
        SceneEffect::Reflection { .. } => {
            parent.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &paint_over,
                Transform::identity(),
                clip_mask,
            );
            if let Some((refl, tf)) = build_outer_effect_pixmap(layer, effect, bbox_pt, scale) {
                parent.draw_pixmap(0, 0, refl.as_ref(), &paint_over, tf, clip_mask);
            }
        }
        SceneEffect::Bevel3D {
            width_pt,
            height_pt,
            highlight,
            shadow,
        } => {
            let mut combined = layer.clone();
            let bevel_sigma = ((width_pt.max(height_pt) as f32) * scale * 0.35).clamp(0.75, 24.0);
            if let Some(heightmap) = gaussian_blur_pixmap(layer, bevel_sigma)
                && let Some(size) = IntSize::from_wh(layer.width(), layer.height())
            {
                let w = layer.width() as usize;
                let h = layer.height() as usize;
                let sdata = layer.data();
                let hdata = heightmap.data();
                let mut rim = vec![0u8; sdata.len()];
                let gain = 3.0 * ((height_pt / width_pt.max(1.0)).clamp(0.5, 2.5) as f32);
                let hi_a = f32::from(highlight.a) / 255.0;
                let sh_a = f32::from(shadow.a) / 255.0;

                for y in 0..h {
                    let ym = y.saturating_sub(1);
                    let yp = (y + 1).min(h - 1);
                    for x in 0..w {
                        let idx = (y * w + x) * 4;
                        let orig_a = sdata[idx + 3];
                        if orig_a == 0 {
                            continue;
                        }
                        let xm = x.saturating_sub(1);
                        let xp = (x + 1).min(w - 1);

                        let h_l = f32::from(hdata[(y * w + xm) * 4 + 3]) / 255.0;
                        let h_r = f32::from(hdata[(y * w + xp) * 4 + 3]) / 255.0;
                        let h_u = f32::from(hdata[(ym * w + x) * 4 + 3]) / 255.0;
                        let h_d = f32::from(hdata[(yp * w + x) * 4 + 3]) / 255.0;

                        let gx = (h_r - h_l) * 0.5;
                        let gy = (h_d - h_u) * 0.5;
                        // Top-left directional light: positive on top-left slope, negative on bottom-right slope.
                        let dot = (gx + gy) * core::f32::consts::FRAC_1_SQRT_2 * gain;
                        let mask_a = f32::from(orig_a) / 255.0;

                        if dot > 0.01 {
                            let ea = (dot.clamp(0.0, 1.0) * hi_a * mask_a).clamp(0.0, 1.0);
                            let ab = (ea * 255.0).round().clamp(0.0, 255.0) as u8;
                            rim[idx] = ((f32::from(highlight.r) * ea).round() as u8).min(ab);
                            rim[idx + 1] = ((f32::from(highlight.g) * ea).round() as u8).min(ab);
                            rim[idx + 2] = ((f32::from(highlight.b) * ea).round() as u8).min(ab);
                            rim[idx + 3] = ab;
                        } else if dot < -0.01 {
                            let ea = ((-dot).clamp(0.0, 1.0) * sh_a * mask_a).clamp(0.0, 1.0);
                            let ab = (ea * 255.0).round().clamp(0.0, 255.0) as u8;
                            rim[idx] = ((f32::from(shadow.r) * ea).round() as u8).min(ab);
                            rim[idx + 1] = ((f32::from(shadow.g) * ea).round() as u8).min(ab);
                            rim[idx + 2] = ((f32::from(shadow.b) * ea).round() as u8).min(ab);
                            rim[idx + 3] = ab;
                        }
                    }
                }
                if let Some(rim_pix) = Pixmap::from_vec(rim, size) {
                    combined.draw_pixmap(
                        0,
                        0,
                        rim_pix.as_ref(),
                        &paint_over,
                        Transform::identity(),
                        None,
                    );
                }
            }
            parent.draw_pixmap(
                0,
                0,
                combined.as_ref(),
                &paint_over,
                Transform::identity(),
                clip_mask,
            );
        }
    }
}
