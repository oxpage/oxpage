//! Pure-Rust windowed Structural Similarity Index (SSIM) evaluator for visual regression testing.

use image::GenericImageView;

#[derive(Debug, Clone, Copy)]
pub struct SsimReport {
    pub ssim: f64,
    pub width: u32,
    pub height: u32,
    pub mean_abs_diff: f64,
    pub max_abs_diff: u8,
    pub non_white_ratio: f64,
}

/// Compute luminance-channel windowed SSIM (8x8 blocks) between two PNG images.
pub fn compute_png_ssim(png_a: &[u8], png_b: &[u8]) -> Result<SsimReport, String> {
    let img_a = image::load_from_memory(png_a).map_err(|e| format!("decode png_a: {e}"))?;
    let img_b = image::load_from_memory(png_b).map_err(|e| format!("decode png_b: {e}"))?;

    let (wa, ha) = img_a.dimensions();
    let (wb, hb) = img_b.dimensions();
    if wa != wb || ha != hb {
        return Err(format!("dimension mismatch: {wa}x{ha} vs {wb}x{hb}"));
    }
    if wa == 0 || ha == 0 {
        return Err("empty image".to_string());
    }

    let la = img_a.to_luma8();
    let lb = img_b.to_luma8();
    let buf_a = la.as_raw();
    let buf_b = lb.as_raw();

    let mut abs_sum = 0u64;
    let mut max_diff = 0u8;
    let mut non_white = 0u64;
    for (&pa, &pb) in buf_a.iter().zip(buf_b.iter()) {
        let d = pa.abs_diff(pb);
        abs_sum += u64::from(d);
        if d > max_diff {
            max_diff = d;
        }
        if pa < 250 {
            non_white += 1;
        }
    }
    let total_px = (wa as usize) * (ha as usize);
    let mean_abs_diff = (abs_sum as f64) / (total_px as f64);
    let non_white_ratio = (non_white as f64) / (total_px as f64);

    // 8x8 block SSIM per Wang et al. (2004): C1 = (0.01*255)^2, C2 = (0.03*255)^2
    const C1: f64 = 6.5025;
    const C2: f64 = 58.5225;
    let w = wa as usize;
    let h = ha as usize;
    let block = 8usize;

    let mut ssim_sum = 0.0f64;
    let mut block_count = 0usize;

    let mut by = 0usize;
    while by < h {
        let y_end = (by + block).min(h);
        let mut bx = 0usize;
        while bx < w {
            let x_end = (bx + block).min(w);
            let mut sum_a = 0.0f64;
            let mut sum_b = 0.0f64;
            let mut n = 0.0f64;
            for y in by..y_end {
                let row = y * w;
                for x in bx..x_end {
                    sum_a += f64::from(buf_a[row + x]);
                    sum_b += f64::from(buf_b[row + x]);
                    n += 1.0;
                }
            }
            let mu_a = sum_a / n;
            let mu_b = sum_b / n;

            let mut var_a = 0.0f64;
            let mut var_b = 0.0f64;
            let mut cov = 0.0f64;
            for y in by..y_end {
                let row = y * w;
                for x in bx..x_end {
                    let da = f64::from(buf_a[row + x]) - mu_a;
                    let db = f64::from(buf_b[row + x]) - mu_b;
                    var_a += da * da;
                    var_b += db * db;
                    cov += da * db;
                }
            }
            var_a /= n;
            var_b /= n;
            cov /= n;

            let num = (2.0 * mu_a * mu_b + C1) * (2.0 * cov + C2);
            let den = (mu_a * mu_a + mu_b * mu_b + C1) * (var_a + var_b + C2);
            ssim_sum += if den > 0.0 { num / den } else { 1.0 };
            block_count += 1;

            bx += block;
        }
        by += block;
    }

    let ssim = if block_count > 0 {
        ssim_sum / (block_count as f64)
    } else {
        1.0
    };

    Ok(SsimReport {
        ssim,
        width: wa,
        height: ha,
        mean_abs_diff,
        max_abs_diff: max_diff,
        non_white_ratio,
    })
}
