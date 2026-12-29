//! Security and malformed-document circuit breakers for OOXML parsing, layout, and rendering.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use std::io::{ErrorKind, Read};
#[cfg(target_arch = "wasm32")]
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

/// Minimum uncompressed entry size (1 MiB) before the ZIP-bomb compression ratio check applies.
pub const ZIP_BOMB_RATIO_THRESHOLD_BYTES: u64 = 1 << 20;

/// Configurable resource and security limits protecting against ZIP bombs,
/// deeply nested XML, path traversal, canvas OOM, and runaway layout/render loops.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SecurityLimits {
    pub max_archive_entries: usize,
    pub max_entry_uncompressed_bytes: u64,
    pub max_total_uncompressed_bytes: u64,
    pub max_compression_ratio: f64,
    pub max_xml_depth: usize,
    pub max_pages: usize,
    pub max_canvas_dim_px: u32,
    pub max_canvas_pixels: u64,
    pub max_cells: usize,
    pub timeout_ms: u64,
}

impl Default for SecurityLimits {
    fn default() -> Self {
        Self {
            max_archive_entries: 8_192,
            max_entry_uncompressed_bytes: 64 << 20,
            max_total_uncompressed_bytes: 256 << 20,
            max_compression_ratio: 100.0,
            max_xml_depth: 128,
            max_pages: 2_000,
            max_canvas_dim_px: 8_192,
            max_canvas_pixels: 33_554_432,
            max_cells: 5_000_000,
            timeout_ms: 30_000,
        }
    }
}

impl SecurityLimits {
    /// Stricter preset suitable for untrusted public uploads or low-memory sandboxes.
    pub fn strict() -> Self {
        Self {
            max_archive_entries: 2_048,
            max_entry_uncompressed_bytes: 16 << 20,
            max_total_uncompressed_bytes: 64 << 20,
            max_compression_ratio: 50.0,
            max_xml_depth: 64,
            max_pages: 500,
            max_canvas_dim_px: 4_096,
            max_canvas_pixels: 16_777_216,
            max_cells: 1_000_000,
            timeout_ms: 10_000,
        }
    }
}

/// Error returned when a document or render operation violates a [`SecurityLimits`] guard.
#[derive(Debug, Clone, PartialEq)]
pub enum LimitError {
    ZipBombRatio {
        name: String,
        compressed: u64,
        uncompressed: u64,
        ratio: f64,
        limit: f64,
    },
    ArchiveTooManyEntries {
        count: usize,
        limit: usize,
    },
    EntryTooLarge {
        name: String,
        size: u64,
        limit: u64,
    },
    ArchiveTooLarge {
        total: u64,
        limit: u64,
    },
    XmlDepthExceeded {
        depth: usize,
        limit: usize,
    },
    CanvasTooLarge {
        width: u32,
        height: u32,
        pixels: u64,
        max_dim: u32,
        max_pixels: u64,
    },
    TooManyPages {
        count: usize,
        limit: usize,
    },
    TooManyCells {
        count: usize,
        limit: usize,
    },
    TimeoutExceeded {
        elapsed_ms: u64,
        limit_ms: u64,
    },
    PathTraversal {
        name: String,
    },
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZipBombRatio {
                name,
                compressed,
                uncompressed,
                ratio,
                limit,
            } => write!(
                f,
                "archive entry '{name}' exceeds compression ratio limit ({uncompressed}/{compressed} = {ratio:.1}x > {limit:.1}x)"
            ),
            Self::ArchiveTooManyEntries { count, limit } => {
                write!(f, "archive entry count {count} exceeds limit {limit}")
            }
            Self::EntryTooLarge { name, size, limit } => {
                if name.is_empty() {
                    write!(f, "entry size {size} bytes exceeds limit {limit} bytes")
                } else {
                    write!(
                        f,
                        "archive entry '{name}' size {size} bytes exceeds limit {limit} bytes"
                    )
                }
            }
            Self::ArchiveTooLarge { total, limit } => write!(
                f,
                "archive total uncompressed size {total} bytes exceeds limit {limit} bytes"
            ),
            Self::XmlDepthExceeded { depth, limit } => {
                write!(f, "XML nesting depth {depth} exceeds limit {limit}")
            }
            Self::CanvasTooLarge {
                width,
                height,
                pixels,
                max_dim,
                max_pixels,
            } => write!(
                f,
                "canvas dimensions {width}x{height} ({pixels} px) exceed limits (max dim {max_dim} px, max pixels {max_pixels})"
            ),
            Self::TooManyPages { count, limit } => {
                write!(f, "page count {count} exceeds limit {limit}")
            }
            Self::TooManyCells { count, limit } => {
                write!(f, "cell count {count} exceeds limit {limit}")
            }
            Self::TimeoutExceeded {
                elapsed_ms,
                limit_ms,
            } => write!(
                f,
                "render/layout timeout exceeded ({elapsed_ms} ms >= {limit_ms} ms)"
            ),
            Self::PathTraversal { name } => {
                write!(f, "unsafe archive entry path rejected: '{name}'")
            }
        }
    }
}

impl Error for LimitError {}

/// Cooperative wall-clock timeout guard for long-running parse, layout, and render loops.
#[derive(Debug, Clone, Copy)]
pub struct RenderDeadline {
    #[cfg(not(target_arch = "wasm32"))]
    started: Instant,
    timeout: Duration,
}

impl RenderDeadline {
    /// Create a new deadline starting now using `limits.timeout_ms`.
    pub fn from_limits(limits: &SecurityLimits) -> Self {
        Self::from_timeout_ms(limits.timeout_ms)
    }

    /// Create a new deadline starting now with an explicit timeout in milliseconds.
    pub fn from_timeout_ms(timeout_ms: u64) -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            started: Instant::now(),
            timeout: Duration::from_millis(timeout_ms),
        }
    }

    /// Elapsed milliseconds since this deadline was created.
    pub fn elapsed_ms(&self) -> u64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = self.timeout;
            0
        }
    }

    /// Check whether the deadline has been exceeded.
    pub fn check(&self) -> Result<(), LimitError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let elapsed = self.started.elapsed();
            if elapsed >= self.timeout {
                let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
                let limit_ms = u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX);
                return Err(LimitError::TimeoutExceeded {
                    elapsed_ms,
                    limit_ms,
                });
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = self.timeout;
        }
        Ok(())
    }
}

/// Validate that a ZIP archive entry path cannot escape extraction boundaries.
/// Rejects null bytes, leading `/` or `\`, Windows drive prefixes (e.g. `C:`), and `..` segments.
pub fn validate_archive_entry_path(name: &str) -> Result<(), LimitError> {
    if name.contains('\0') {
        return Err(LimitError::PathTraversal {
            name: name.to_string(),
        });
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(LimitError::PathTraversal {
            name: name.to_string(),
        });
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(LimitError::PathTraversal {
            name: name.to_string(),
        });
    }
    for segment in name.split(['/', '\\']) {
        if segment == ".." {
            return Err(LimitError::PathTraversal {
                name: name.to_string(),
            });
        }
    }
    Ok(())
}

/// Validate a ZIP entry against path traversal, entry count, per-entry size,
/// cumulative archive size, and ZIP-bomb compression ratio budgets.
///
/// Returns the updated cumulative uncompressed byte count (`total_so_far + uncompressed`).
pub fn validate_zip_entry_budget(
    name: &str,
    compressed: u64,
    uncompressed: u64,
    entry_count: usize,
    total_so_far: u64,
    limits: &SecurityLimits,
) -> Result<u64, LimitError> {
    validate_archive_entry_path(name)?;

    if entry_count > limits.max_archive_entries {
        return Err(LimitError::ArchiveTooManyEntries {
            count: entry_count,
            limit: limits.max_archive_entries,
        });
    }

    if uncompressed > limits.max_entry_uncompressed_bytes {
        return Err(LimitError::EntryTooLarge {
            name: name.to_string(),
            size: uncompressed,
            limit: limits.max_entry_uncompressed_bytes,
        });
    }

    let new_total = total_so_far.saturating_add(uncompressed);
    if new_total > limits.max_total_uncompressed_bytes {
        return Err(LimitError::ArchiveTooLarge {
            total: new_total,
            limit: limits.max_total_uncompressed_bytes,
        });
    }

    if uncompressed > ZIP_BOMB_RATIO_THRESHOLD_BYTES {
        let ratio = if compressed == 0 {
            f64::INFINITY
        } else {
            (uncompressed as f64) / (compressed as f64)
        };
        if ratio > limits.max_compression_ratio {
            return Err(LimitError::ZipBombRatio {
                name: name.to_string(),
                compressed,
                uncompressed,
                ratio,
                limit: limits.max_compression_ratio,
            });
        }
    }

    Ok(new_total)
}

/// Read all bytes from `reader` up to `max_bytes`, failing immediately with
/// [`LimitError::EntryTooLarge`] if the stream produces more than `max_bytes`.
pub fn safe_read_bounded<R: Read>(mut reader: R, max_bytes: u64) -> Result<Vec<u8>, LimitError> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8_192];
    let mut total: u64 = 0;

    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let next = total.saturating_add(n as u64);
                if next > max_bytes {
                    return Err(LimitError::EntryTooLarge {
                        name: String::new(),
                        size: next,
                        limit: max_bytes,
                    });
                }
                out.extend_from_slice(&buf[..n]);
                total = next;
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => {
                return Err(LimitError::EntryTooLarge {
                    name: format!("io-error: {err}"),
                    size: total,
                    limit: max_bytes,
                });
            }
        }
    }

    Ok(out)
}

/// Validate that XML element nesting depth does not exceed `limits.max_xml_depth`.
pub fn validate_xml_depth(depth: usize, limits: &SecurityLimits) -> Result<(), LimitError> {
    if depth > limits.max_xml_depth {
        return Err(LimitError::XmlDepthExceeded {
            depth,
            limit: limits.max_xml_depth,
        });
    }
    Ok(())
}

/// Validate page count against `limits.max_pages`.
pub fn validate_page_count(count: usize, limits: &SecurityLimits) -> Result<(), LimitError> {
    if count > limits.max_pages {
        return Err(LimitError::TooManyPages {
            count,
            limit: limits.max_pages,
        });
    }
    Ok(())
}

/// Validate spreadsheet cell count against `limits.max_cells`.
pub fn validate_cell_count(count: usize, limits: &SecurityLimits) -> Result<(), LimitError> {
    if count > limits.max_cells {
        return Err(LimitError::TooManyCells {
            count,
            limit: limits.max_cells,
        });
    }
    Ok(())
}

/// Validate and compute raster canvas pixel dimensions `(width_px, height_px)` from
/// page dimensions in points and target DPI, preventing OOM on huge or malformed canvases.
pub fn validate_canvas_dims(
    width_pt: f64,
    height_pt: f64,
    dpi: f64,
    limits: &SecurityLimits,
) -> Result<(u32, u32), LimitError> {
    if !width_pt.is_finite()
        || !height_pt.is_finite()
        || !dpi.is_finite()
        || width_pt < 0.0
        || height_pt < 0.0
        || dpi <= 0.0
    {
        return Err(LimitError::CanvasTooLarge {
            width: 0,
            height: 0,
            pixels: 0,
            max_dim: limits.max_canvas_dim_px,
            max_pixels: limits.max_canvas_pixels,
        });
    }

    let raw_w = (width_pt * dpi / 72.0).round();
    let raw_h = (height_pt * dpi / 72.0).round();

    if !raw_w.is_finite()
        || !raw_h.is_finite()
        || raw_w > f64::from(limits.max_canvas_dim_px)
        || raw_h > f64::from(limits.max_canvas_dim_px)
    {
        let clamped_w = raw_w.clamp(0.0, f64::from(u32::MAX)) as u32;
        let clamped_h = raw_h.clamp(0.0, f64::from(u32::MAX)) as u32;
        let pixels = u64::from(clamped_w).saturating_mul(u64::from(clamped_h));
        return Err(LimitError::CanvasTooLarge {
            width: clamped_w,
            height: clamped_h,
            pixels,
            max_dim: limits.max_canvas_dim_px,
            max_pixels: limits.max_canvas_pixels,
        });
    }

    let pw = (raw_w as u32).max(1);
    let ph = (raw_h as u32).max(1);
    let pixels = u64::from(pw).saturating_mul(u64::from(ph));

    if pw > limits.max_canvas_dim_px
        || ph > limits.max_canvas_dim_px
        || pixels > limits.max_canvas_pixels
    {
        return Err(LimitError::CanvasTooLarge {
            width: pw,
            height: ph,
            pixels,
            max_dim: limits.max_canvas_dim_px,
            max_pixels: limits.max_canvas_pixels,
        });
    }

    Ok((pw, ph))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn default_and_strict_presets_have_expected_values() {
        let def = SecurityLimits::default();
        assert_eq!(def.max_archive_entries, 8_192);
        assert_eq!(def.max_entry_uncompressed_bytes, 64 << 20);
        assert_eq!(def.max_total_uncompressed_bytes, 256 << 20);
        assert_eq!(def.max_compression_ratio, 100.0);
        assert_eq!(def.max_xml_depth, 128);
        assert_eq!(def.max_pages, 2_000);
        assert_eq!(def.max_canvas_dim_px, 8_192);
        assert_eq!(def.max_canvas_pixels, 33_554_432);
        assert_eq!(def.max_cells, 5_000_000);
        assert_eq!(def.timeout_ms, 30_000);

        let strict = SecurityLimits::strict();
        assert!(strict.max_archive_entries < def.max_archive_entries);
        assert!(strict.max_entry_uncompressed_bytes < def.max_entry_uncompressed_bytes);
        assert!(strict.max_total_uncompressed_bytes < def.max_total_uncompressed_bytes);
        assert!(strict.max_compression_ratio < def.max_compression_ratio);
        assert!(strict.max_xml_depth < def.max_xml_depth);
        assert!(strict.max_pages < def.max_pages);
        assert!(strict.max_canvas_dim_px < def.max_canvas_dim_px);
        assert!(strict.max_canvas_pixels < def.max_canvas_pixels);
        assert!(strict.max_cells < def.max_cells);
        assert!(strict.timeout_ms < def.timeout_ms);
    }

    #[test]
    fn path_traversal_rejects_malicious_names() {
        assert!(validate_archive_entry_path("word/document.xml").is_ok());
        assert!(validate_archive_entry_path("xl/worksheets/sheet1.xml").is_ok());
        assert!(validate_archive_entry_path("ppt/media/image..1.png").is_ok());

        for bad in [
            "../etc/passwd",
            "word/../../secret.txt",
            "word\\..\\secret.txt",
            "/etc/passwd",
            "\\Windows\\System32",
            "C:evil.xml",
            "d:/evil.xml",
            "word/doc\0.xml",
        ] {
            let err = validate_archive_entry_path(bad).unwrap_err();
            assert!(matches!(err, LimitError::PathTraversal { .. }), "{bad}");
            assert!(!err.to_string().is_empty());
        }
    }

    #[test]
    fn zip_bomb_ratio_and_size_and_entry_count_guards() {
        let limits = SecurityLimits::default();

        // Small entry (< 1 MiB) with high ratio is allowed
        let total = validate_zip_entry_budget("word/styles.xml", 100, 500_000, 1, 0, &limits)
            .expect("small high-ratio xml should be allowed");
        assert_eq!(total, 500_000);

        // Large entry (> 1 MiB) with 200x ratio is rejected as ZIP bomb
        let err = validate_zip_entry_budget("word/bomb.xml", 10_000, 2_000_000, 2, total, &limits)
            .unwrap_err();
        assert!(matches!(err, LimitError::ZipBombRatio { .. }));

        // Zero compressed bytes on > 1 MiB entry is also rejected as ZIP bomb
        let err = validate_zip_entry_budget("word/zero.xml", 0, 2_000_000, 2, total, &limits)
            .unwrap_err();
        assert!(matches!(err, LimitError::ZipBombRatio { .. }));

        // Too many entries
        let err = validate_zip_entry_budget(
            "word/a.xml",
            100,
            100,
            limits.max_archive_entries + 1,
            0,
            &limits,
        )
        .unwrap_err();
        assert!(matches!(err, LimitError::ArchiveTooManyEntries { .. }));

        // Single entry too large
        let err = validate_zip_entry_budget(
            "word/media/huge.bin",
            limits.max_entry_uncompressed_bytes,
            limits.max_entry_uncompressed_bytes + 1,
            1,
            0,
            &limits,
        )
        .unwrap_err();
        assert!(matches!(err, LimitError::EntryTooLarge { .. }));

        // Cumulative total too large
        let err = validate_zip_entry_budget(
            "word/media/part5.bin",
            10 << 20,
            20 << 20,
            5,
            limits.max_total_uncompressed_bytes - (10 << 20),
            &limits,
        )
        .unwrap_err();
        assert!(matches!(err, LimitError::ArchiveTooLarge { .. }));
    }

    #[test]
    fn safe_read_bounded_enforces_byte_limit() {
        let data = vec![b'a'; 1024];
        let ok = safe_read_bounded(Cursor::new(&data), 1024).expect("exact limit should succeed");
        assert_eq!(ok.len(), 1024);

        let err = safe_read_bounded(Cursor::new(&data), 512).unwrap_err();
        assert!(matches!(err, LimitError::EntryTooLarge { .. }));
    }

    #[test]
    fn xml_depth_page_and_cell_guards() {
        let limits = SecurityLimits::default();
        assert!(validate_xml_depth(128, &limits).is_ok());
        assert!(matches!(
            validate_xml_depth(129, &limits),
            Err(LimitError::XmlDepthExceeded {
                depth: 129,
                limit: 128
            })
        ));

        assert!(validate_page_count(2_000, &limits).is_ok());
        assert!(matches!(
            validate_page_count(2_001, &limits),
            Err(LimitError::TooManyPages {
                count: 2_001,
                limit: 2_000
            })
        ));

        assert!(validate_cell_count(5_000_000, &limits).is_ok());
        assert!(matches!(
            validate_cell_count(5_000_001, &limits),
            Err(LimitError::TooManyCells { .. })
        ));
    }

    #[test]
    fn canvas_dims_guard_prevents_oom() {
        let limits = SecurityLimits::default();

        // Standard A4 @ 150 DPI -> ~1240 x 1754 px (well within 8192 & 33.5M px)
        let (w, h) = validate_canvas_dims(595.28, 841.89, 150.0, &limits).expect("A4 valid");
        assert_eq!((w, h), (1240, 1754));

        // Dimension exceeds 8192 px
        let err = validate_canvas_dims(50_000.0, 100.0, 144.0, &limits).unwrap_err();
        assert!(matches!(err, LimitError::CanvasTooLarge { .. }));

        // Both dims <= 8192 px, but total pixels 7000*7000 = 49M > 33.5M px
        let err = validate_canvas_dims(7_000.0, 7_000.0, 72.0, &limits).unwrap_err();
        assert!(matches!(err, LimitError::CanvasTooLarge { .. }));

        // Non-finite or invalid DPI
        assert!(matches!(
            validate_canvas_dims(f64::NAN, 100.0, 72.0, &limits),
            Err(LimitError::CanvasTooLarge { .. })
        ));
        assert!(matches!(
            validate_canvas_dims(100.0, 100.0, 0.0, &limits),
            Err(LimitError::CanvasTooLarge { .. })
        ));
    }

    #[test]
    fn render_deadline_checks_timeout() {
        let immediate = RenderDeadline::from_timeout_ms(0);
        assert!(matches!(
            immediate.check(),
            Err(LimitError::TimeoutExceeded { .. })
        ));

        let generous = RenderDeadline::from_limits(&SecurityLimits::default());
        assert!(generous.check().is_ok());
    }
}
