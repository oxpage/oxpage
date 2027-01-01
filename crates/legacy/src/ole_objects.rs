//! Pure-Rust embedded OLE object recovery for legacy `.doc` (`ObjectPool/*`) and `.ppt`
//! (`ExOleObjStg` `0x1011`): MathType / Equation Editor MTEF (`Equation Native`), embedded
//! Microsoft Graph / Excel OLE charts (`Workbook` / `Book`), and `CONTENTS` / `Ole10Native`
//! raster or vector preview images.

use crate::cfbf::CfbfArchive;
use flate2::read::ZlibDecoder;
use oxpage_model::SecurityLimits;
use std::collections::BTreeMap;
use std::io::Read;

/// Decoded embedded legacy OLE object extracted from a `.doc` or `.ppt` container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbeddedOleObject {
    /// MathType / Equation Editor MTEF expression decoded from `Equation Native`.
    Equation { expression: String },
    /// Embedded Microsoft Graph / Excel OLE chart or worksheet summary table.
    Chart {
        title: Option<String>,
        rows: Vec<Vec<String>>,
    },
    /// Embedded preview image (`png`, `jpg`, `bmp`, `wmf`, `emf`) from `CONTENTS` / `Ole10Native`.
    PreviewImage { bytes: Vec<u8>, ext: &'static str },
}

/// Extract embedded OLE equations, charts, and preview images from `ObjectPool/*` or nested
/// storages inside a parsed CFBF archive.
///
/// When `nested_only` is `true` (e.g. root `.doc` archive), only streams inside sub-storages
/// (`path.contains('/')`) are inspected so top-level document streams are ignored.
pub fn extract_ole_objects_from_archive(
    archive: &CfbfArchive<'_>,
    nested_only: bool,
) -> Vec<EmbeddedOleObject> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in archive.list_streams() {
        if nested_only && !path.contains('/') {
            continue;
        }
        let parent = match path.rsplit_once('/') {
            Some((dir, _)) => dir.to_string(),
            None => String::new(),
        };
        groups.entry(parent).or_default().push(path);
    }

    let mut out = Vec::new();
    for (_dir, paths) in groups {
        // 1. MathType / Equation Editor `Equation Native`
        if let Some(eq_path) = paths.iter().find(|p| {
            let leaf = p.rsplit('/').next().unwrap_or(p.as_str());
            leaf.eq_ignore_ascii_case("Equation Native")
        }) && let Ok(raw) = archive.read_stream(eq_path)
            && let Some(expr) = decode_equation_native_mtef(&raw)
        {
            out.push(EmbeddedOleObject::Equation { expression: expr });
            continue;
        }

        // 2. Embedded OLE Excel / Microsoft Graph Chart (`Workbook` / `Book`)
        if let Some(wb_path) = paths.iter().find(|p| {
            let leaf = p.rsplit('/').next().unwrap_or(p.as_str());
            leaf.eq_ignore_ascii_case("Workbook") || leaf.eq_ignore_ascii_case("Book")
        }) && let Ok(wb_stream) = archive.read_stream(wb_path)
            && let Some((title, rows)) = extract_biff8_chart_summary(&wb_stream)
        {
            out.push(EmbeddedOleObject::Chart { title, rows });
            continue;
        }

        // 3. Embedded preview raster / metafile inside `CONTENTS` or `Ole10Native`
        if let Some(img_path) = paths.iter().find(|p| {
            let leaf = p.rsplit('/').next().unwrap_or(p.as_str());
            leaf.eq_ignore_ascii_case("CONTENTS")
                || leaf.eq_ignore_ascii_case("\x01Ole10Native")
                || leaf.eq_ignore_ascii_case("Ole10Native")
        }) && let Ok(raw) = archive.read_stream(img_path)
            && let Some((bytes, ext)) = extract_embedded_image_bytes(&raw)
        {
            out.push(EmbeddedOleObject::PreviewImage { bytes, ext });
        }
    }
    out
}

/// Extract embedded OLE objects from a PPT `ExOleObjStg` (`0x1011`) record payload.
///
/// Per `[MS-PPT]` §2.10.34, `recInstance == 0` is an uncompressed CFBF storage while
/// `recInstance == 1` starts with a 4-byte `u32` uncompressed length followed by a zlib stream.
pub fn extract_ole_objects_from_ppt_stg(
    rec_instance: u16,
    payload: &[u8],
    limits: &SecurityLimits,
) -> Vec<EmbeddedOleObject> {
    let cfbf_bytes: Vec<u8> = if rec_instance == 1 {
        if payload.len() < 6 {
            return Vec::new();
        }
        let expected_len =
            u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as u64;
        if expected_len > limits.max_entry_uncompressed_bytes {
            return Vec::new();
        }
        let mut decoder = ZlibDecoder::new(&payload[4..]);
        let mut buf = Vec::new();
        let cap = (limits.max_entry_uncompressed_bytes as usize).min(16 * 1024 * 1024);
        let mut limited = decoder.by_ref().take(cap as u64);
        if limited.read_to_end(&mut buf).is_err() {
            return Vec::new();
        }
        buf
    } else {
        payload.to_vec()
    };

    if !CfbfArchive::is_cfbf(&cfbf_bytes) {
        return Vec::new();
    }
    match CfbfArchive::parse_with_limits(&cfbf_bytes, limits) {
        Ok(sub) => extract_ole_objects_from_archive(&sub, false),
        Err(_) => Vec::new(),
    }
}

/// Decode a MathType / Microsoft Equation Editor `Equation Native` stream (28-byte
/// `EQNOLEFILEHDR` + MTEF v3/v5 binary records) into a clean readable mathematical expression.
pub fn decode_equation_native_mtef(raw: &[u8]) -> Option<String> {
    if raw.len() < 34 {
        return None;
    }
    let hdr_size = u16::from_le_bytes([raw[0], raw[1]]) as usize;
    let mtef_start = if hdr_size >= 28 && hdr_size < raw.len() {
        hdr_size
    } else {
        28
    };
    let mtef = &raw[mtef_start..];
    if mtef.len() < 6 {
        return None;
    }
    let version = mtef[0];
    if !(2..=5).contains(&version) {
        return None;
    }

    // MTEF header: [version, platform, product, prod_ver, prod_subver]
    // For MTEF v5, an optional NUL-terminated application key string follows byte 5.
    let mut pos = 5usize;
    if version >= 5 {
        while pos < mtef.len() && mtef[pos] != 0 {
            pos += 1;
        }
        if pos < mtef.len() {
            pos += 1; // skip NUL
        }
        // Optional equation options byte
        if pos < mtef.len() && mtef[pos] <= 2 {
            pos += 1;
        }
    }

    // MTEF record tags (low nibble for v3, full byte masked with 0x7F for v5):
    // 0=END, 1=LINE, 2=CHAR, 3=TMPL, 4=PILE, 5=MATRIX, 6=EMBELL, 7=RULER, 8=FONT_STYLE_DEF,
    // 9=SIZE, 10..14=FULL/SUB/SUB2/SYM/SUBSYM, 15=COLOR, 16=COLOR_DEF, 17=FONT_DEF, 18=EQN_PREFS
    const TAG_END: u8 = 0;
    const TAG_LINE: u8 = 1;
    const TAG_CHAR: u8 = 2;
    const TAG_TMPL: u8 = 3;
    const TAG_PILE: u8 = 4;
    const TAG_EMBELL: u8 = 6;
    const TAG_SIZE: u8 = 9;
    const TAG_FONT_DEF: u8 = 17;

    let mut out = String::new();
    let mut tmpl_stack: Vec<u8> = Vec::new();
    let mut steps = 0usize;

    while pos < mtef.len() && steps < 4096 {
        steps += 1;
        let tag_byte = mtef[pos];
        pos += 1;
        let tag = tag_byte & 0x7F;
        let future = (tag_byte & 0x80) != 0;
        if future {
            // Skip future record marker conservatively
            continue;
        }

        match tag {
            TAG_END => {
                if let Some(sel) = tmpl_stack.pop() {
                    match sel {
                        // Parentheses / brackets / absolute value closing delimiter
                        0 => out.push(')'),
                        1 => out.push(']'),
                        2 => out.push('}'),
                        3 => out.push('|'),
                        _ => {}
                    }
                }
            }
            TAG_LINE => {
                // LINE options byte (0x01=nudge, 0x02=line_break, 0x04=ruler)
                if pos < mtef.len() {
                    let opts = mtef[pos];
                    pos += 1;
                    if (opts & 0x01) != 0 && pos + 2 <= mtef.len() {
                        pos += 2;
                    }
                }
                if !out.is_empty() && !out.ends_with([' ', '(', '[', '{', '^', '_', '/', '√']) {
                    // Check if inside a fraction template to emit '/' between numerator and denominator
                    if tmpl_stack.last().copied() == Some(11) {
                        out.push('/');
                        if let Some(last) = tmpl_stack.last_mut() {
                            *last = 255;
                        }
                    }
                }
            }
            TAG_CHAR => {
                if pos >= mtef.len() {
                    break;
                }
                let opts = mtef[pos];
                pos += 1;
                if (opts & 0x01) != 0 && pos + 2 <= mtef.len() {
                    pos += 2; // nudge
                }
                // Typeface byte (high bit = signed/encoded)
                if pos >= mtef.len() {
                    break;
                }
                let _typeface = mtef[pos];
                pos += 1;
                // Character code: MTEF v5 uses 16-bit MTCode (LE) unless opt 0x08 (8-bit) or 0x10 (no mtcode)
                let ch = if version >= 5 {
                    if pos + 2 > mtef.len() {
                        break;
                    }
                    let code = u16::from_le_bytes([mtef[pos], mtef[pos + 1]]);
                    pos += 2;
                    // Optional 8-bit font position if (opts & 0x04) == 0 && (opts & 0x08) != 0
                    if (opts & 0x08) != 0 && pos < mtef.len() {
                        pos += 1;
                    }
                    char::from_u32(u32::from(code))
                } else {
                    if pos + 2 > mtef.len() {
                        break;
                    }
                    let code = u16::from_le_bytes([mtef[pos], mtef[pos + 1]]);
                    pos += 2;
                    char::from_u32(u32::from(code))
                };
                if let Some(c) = ch
                    && !c.is_control()
                {
                    out.push(c);
                }
            }
            TAG_TMPL => {
                if pos + 3 > mtef.len() {
                    break;
                }
                let opts = mtef[pos];
                pos += 1;
                if (opts & 0x01) != 0 && pos + 2 <= mtef.len() {
                    pos += 2;
                }
                if pos + 2 > mtef.len() {
                    break;
                }
                let selector = mtef[pos];
                let variation = mtef[pos + 1];
                pos += 2;
                // Optional template-specific options byte
                if pos < mtef.len() {
                    pos += 1;
                }
                match selector {
                    0 => {
                        out.push('(');
                        tmpl_stack.push(0);
                    }
                    1 => {
                        out.push('[');
                        tmpl_stack.push(1);
                    }
                    2 => {
                        out.push('{');
                        tmpl_stack.push(2);
                    }
                    3 => {
                        out.push('|');
                        tmpl_stack.push(3);
                    }
                    10 => {
                        out.push('√');
                        tmpl_stack.push(255);
                    }
                    11 => {
                        // Fraction: emit '/' when next LINE starts
                        tmpl_stack.push(11);
                    }
                    27 => {
                        out.push('^');
                        tmpl_stack.push(255);
                    }
                    28 => {
                        out.push('_');
                        tmpl_stack.push(255);
                    }
                    29 => {
                        out.push(if variation == 0 { '_' } else { '^' });
                        tmpl_stack.push(255);
                    }
                    16..=18 => {
                        out.push('∫');
                        tmpl_stack.push(255);
                    }
                    19 => {
                        out.push('∑');
                        tmpl_stack.push(255);
                    }
                    20 => {
                        out.push('∏');
                        tmpl_stack.push(255);
                    }
                    _ => {
                        tmpl_stack.push(255);
                    }
                }
            }
            TAG_PILE => {
                if pos + 3 <= mtef.len() {
                    pos += 3;
                }
            }
            TAG_EMBELL => {
                if pos + 2 <= mtef.len() {
                    pos += 2;
                }
            }
            TAG_SIZE => {
                if pos + 2 <= mtef.len() {
                    pos += 2;
                }
            }
            TAG_FONT_DEF => {
                if pos < mtef.len() {
                    pos += 1; // enc_def_index
                }
                while pos < mtef.len() && mtef[pos] != 0 {
                    pos += 1;
                }
                if pos < mtef.len() {
                    pos += 1;
                }
            }
            _ => {}
        }
    }

    let cleaned = out.trim().to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// Extract a compact `(title, rows)` summary from an embedded OLE Microsoft Graph / Excel
/// BIFF8 `Workbook` stream (e.g. a legacy chart datasheet embedded inside `.doc` or `.ppt`).
fn extract_biff8_chart_summary(stream: &[u8]) -> Option<(Option<String>, Vec<Vec<String>>)> {
    // Wrap the raw Workbook stream in a lightweight BIFF8 scan for LABEL (0x0204),
    // LABELSST (0x00FD), SST (0x00FC), NUMBER (0x0203), RK (0x027E), and CHART TITLE TEXT.
    let mut sst: Vec<String> = Vec::new();
    let mut cells: BTreeMap<(u16, u16), String> = BTreeMap::new();
    let mut title: Option<String> = None;

    let mut pos = 0usize;
    while pos + 4 <= stream.len() {
        let rid = u16::from_le_bytes([stream[pos], stream[pos + 1]]);
        let rlen = u16::from_le_bytes([stream[pos + 2], stream[pos + 3]]) as usize;
        let pstart = pos + 4;
        let Some(pend) = pstart.checked_add(rlen) else {
            break;
        };
        if pend > stream.len() {
            break;
        }
        let pay = &stream[pstart..pend];

        match rid {
            // SST (0x00FC)
            0x00FC if pay.len() >= 8 => {
                let unique = u32::from_le_bytes([pay[4], pay[5], pay[6], pay[7]]) as usize;
                let mut sp = 8usize;
                for _ in 0..unique.min(512) {
                    if sp + 3 > pay.len() {
                        break;
                    }
                    let cch = u16::from_le_bytes([pay[sp], pay[sp + 1]]) as usize;
                    let flags = pay[sp + 2];
                    sp += 3;
                    let high_byte = (flags & 0x01) != 0;
                    let ext_rst = (flags & 0x04) != 0;
                    let rich = (flags & 0x08) != 0;
                    let rt_runs = if rich && sp + 2 <= pay.len() {
                        let v = u16::from_le_bytes([pay[sp], pay[sp + 1]]) as usize;
                        sp += 2;
                        v
                    } else {
                        0
                    };
                    let ext_len = if ext_rst && sp + 4 <= pay.len() {
                        let v = u32::from_le_bytes([pay[sp], pay[sp + 1], pay[sp + 2], pay[sp + 3]])
                            as usize;
                        sp += 4;
                        v
                    } else {
                        0
                    };
                    let byte_len = if high_byte { cch * 2 } else { cch };
                    if sp + byte_len > pay.len() {
                        break;
                    }
                    let s = if high_byte {
                        let u16s: Vec<u16> = pay[sp..sp + byte_len]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| u16::from_le_bytes(*b))
                            .collect();
                        String::from_utf16_lossy(&u16s)
                    } else {
                        pay[sp..sp + byte_len].iter().map(|&b| b as char).collect()
                    };
                    sst.push(s);
                    sp = sp
                        .saturating_add(byte_len)
                        .saturating_add(rt_runs * 4)
                        .saturating_add(ext_len);
                }
            }
            // SERIES TEXT (0x100D) inside BIFF8 Chart substream -> chart/series title
            0x100D if pay.len() >= 4 && title.is_none() => {
                let cch = pay[2] as usize;
                let flags = pay[3];
                let high = (flags & 0x01) != 0;
                let blen = if high { cch * 2 } else { cch };
                if 4 + blen <= pay.len() {
                    let s = if high {
                        let u16s: Vec<u16> = pay[4..4 + blen]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| u16::from_le_bytes(*b))
                            .collect();
                        String::from_utf16_lossy(&u16s)
                    } else {
                        pay[4..4 + blen].iter().map(|&b| b as char).collect()
                    };
                    let trimmed = s.trim().to_string();
                    if !trimmed.is_empty() {
                        title = Some(trimmed);
                    }
                }
            }
            // LABEL (0x0204)
            0x0204 if pay.len() >= 9 => {
                let r = u16::from_le_bytes([pay[0], pay[1]]);
                let c = u16::from_le_bytes([pay[2], pay[3]]);
                let cch = u16::from_le_bytes([pay[6], pay[7]]) as usize;
                let high = (pay[8] & 0x01) != 0;
                let blen = if high { cch * 2 } else { cch };
                if 9 + blen <= pay.len() {
                    let s = if high {
                        let u16s: Vec<u16> = pay[9..9 + blen]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| u16::from_le_bytes(*b))
                            .collect();
                        String::from_utf16_lossy(&u16s)
                    } else {
                        pay[9..9 + blen].iter().map(|&b| b as char).collect()
                    };
                    cells.insert((r, c), s);
                }
            }
            // LABELSST (0x00FD)
            0x00FD if pay.len() >= 10 => {
                let r = u16::from_le_bytes([pay[0], pay[1]]);
                let c = u16::from_le_bytes([pay[2], pay[3]]);
                let idx = u32::from_le_bytes([pay[6], pay[7], pay[8], pay[9]]) as usize;
                if let Some(s) = sst.get(idx) {
                    cells.insert((r, c), s.clone());
                }
            }
            // NUMBER (0x0203)
            0x0203 if pay.len() >= 14 => {
                let r = u16::from_le_bytes([pay[0], pay[1]]);
                let c = u16::from_le_bytes([pay[2], pay[3]]);
                let val = f64::from_le_bytes([
                    pay[6], pay[7], pay[8], pay[9], pay[10], pay[11], pay[12], pay[13],
                ]);
                if val.is_finite() {
                    let s = if (val - val.round()).abs() < 1e-9 {
                        format!("{}", val.round() as i64)
                    } else {
                        format!("{val:.2}")
                    };
                    cells.insert((r, c), s);
                }
            }
            _ => {}
        }
        pos = pend;
    }

    if title.is_none() && cells.is_empty() {
        return None;
    }
    let max_row = cells.keys().map(|&(r, _)| r).max().unwrap_or(0).min(15);
    let max_col = cells.keys().map(|&(_, c)| c).max().unwrap_or(0).min(8);
    let mut rows = Vec::new();
    if !cells.is_empty() {
        for r in 0..=max_row {
            let mut row = Vec::new();
            let mut any = false;
            for c in 0..=max_col {
                if let Some(v) = cells.get(&(r, c)) {
                    row.push(v.clone());
                    any = true;
                } else {
                    row.push(String::new());
                }
            }
            if any {
                rows.push(row);
            }
        }
    }
    Some((title, rows))
}

fn extract_embedded_image_bytes(raw: &[u8]) -> Option<(Vec<u8>, &'static str)> {
    const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    const JPEG_SIG: &[u8] = b"\xFF\xD8\xFF";
    const WMF_PLACEABLE: &[u8] = &[0xD7, 0xCD, 0xC6, 0x9A];

    if let Some(pos) = find_subslice(raw, PNG_SIG) {
        return Some((raw[pos..].to_vec(), "png"));
    }
    if let Some(pos) = find_subslice(raw, JPEG_SIG) {
        return Some((raw[pos..].to_vec(), "jpg"));
    }
    if let Some(pos) = find_subslice(raw, WMF_PLACEABLE) {
        return Some((raw[pos..].to_vec(), "wmf"));
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub(crate) mod tests {
    use super::*;
    use crate::cfbf::test_writer::build_cfbf_v3;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    /// Build a synthetic MathType MTEF v5 `Equation Native` stream representing `E=mc^2`.
    pub(crate) fn build_sample_mtef_equation() -> Vec<u8> {
        let mut raw = vec![0u8; 28];
        raw[0..2].copy_from_slice(&28u16.to_le_bytes()); // cbHdr = 28
        // MTEF v5 header: ver=5, platform=1, product=0, prod_ver=5, prod_subver=0, app_key="", opt=0
        raw.extend_from_slice(&[5, 1, 0, 5, 0, 0, 0]);
        // LINE (opts=0)
        raw.extend_from_slice(&[1, 0]);
        for ch in ['E', '=', 'm', 'c'] {
            // CHAR (opts=0, typeface=1, mtcode u16 LE)
            raw.extend_from_slice(&[2, 0, 1]);
            raw.extend_from_slice(&(ch as u16).to_le_bytes());
        }
        // TMPL superscript (selector=27, variation=0, opts=0) + CHAR '2' + END
        raw.extend_from_slice(&[3, 0, 27, 0, 0]);
        raw.extend_from_slice(&[2, 0, 1]);
        raw.extend_from_slice(&('2' as u16).to_le_bytes());
        raw.push(0); // END tmpl
        raw.push(0); // END line
        raw
    }

    /// Build a synthetic embedded BIFF8 Chart/Datasheet `Workbook` stream.
    pub(crate) fn build_sample_ole_chart_workbook() -> Vec<u8> {
        let mut wb = Vec::new();
        let push = |out: &mut Vec<u8>, rid: u16, pay: &[u8]| {
            out.extend_from_slice(&rid.to_le_bytes());
            out.extend_from_slice(&(pay.len() as u16).to_le_bytes());
            out.extend_from_slice(pay);
        };
        // SERIES TEXT (0x100D): "Q4 Revenue"
        let mut st = vec![0, 0, 10, 0];
        st.extend_from_slice(b"Q4 Revenue");
        push(&mut wb, 0x100D, &st);
        // LABEL (0,0) = "Region"
        let mut l0 = vec![0, 0, 0, 0, 0, 0, 6, 0, 0];
        l0.extend_from_slice(b"Region");
        push(&mut wb, 0x0204, &l0);
        // NUMBER (0,1) = 420.0
        let mut n0 = vec![0, 0, 1, 0, 0, 0];
        n0.extend_from_slice(&420.0f64.to_le_bytes());
        push(&mut wb, 0x0203, &n0);
        wb
    }

    #[test]
    fn decodes_mtef_equation_and_ole_chart_from_compressed_ppt_storage() {
        let mtef = build_sample_mtef_equation();
        assert_eq!(
            decode_equation_native_mtef(&mtef).as_deref(),
            Some("E=mc^2")
        );

        let eq_cfbf = build_cfbf_v3(&[("Equation Native", &mtef)]);
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&eq_cfbf).unwrap();
        let zbytes = enc.finish().unwrap();
        let mut stg = (eq_cfbf.len() as u32).to_le_bytes().to_vec();
        stg.extend_from_slice(&zbytes);

        let objs = extract_ole_objects_from_ppt_stg(1, &stg, &SecurityLimits::default());
        assert_eq!(
            objs,
            vec![EmbeddedOleObject::Equation {
                expression: "E=mc^2".into()
            }]
        );

        let chart_wb = build_sample_ole_chart_workbook();
        let chart_cfbf = build_cfbf_v3(&[("Workbook", &chart_wb)]);
        let chart_objs =
            extract_ole_objects_from_ppt_stg(0, &chart_cfbf, &SecurityLimits::default());
        assert_eq!(
            chart_objs,
            vec![EmbeddedOleObject::Chart {
                title: Some("Q4 Revenue".into()),
                rows: vec![vec!["Region".into(), "420".into()]],
            }]
        );
    }
}
