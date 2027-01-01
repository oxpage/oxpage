//! Script slot routing, UAX #9 BiDi visual reordering, character-level font fallback,
//! OpenType shaping (`rustybuzz` with `kern`, `liga`, `ccmp`, `locl`), super/sub,
//! metric-width compensation, and CJK auto-spacing.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use oxpage_font::{FontManager, LoadedFont, VerticalMetrics, is_cjk_char, metric_width_scale};
use oxpage_model::*;
use rustybuzz::ttf_parser::Tag;
use rustybuzz::{Direction, Face as RbFace, Feature, UnicodeBuffer};
use std::sync::Arc;
use unicode_bidi::BidiInfo;
use unicode_segmentation::UnicodeSegmentation;

/// Check if a paragraph string contains RTL characters via UAX #9 BiDi analysis.
pub fn has_rtl_runs(text: &str) -> bool {
    let bidi = BidiInfo::new(text, None);
    bidi.has_rtl()
}

/// Reorder a string into visual left-to-right runs per UAX #9 (Unicode Bidirectional Algorithm).
///
/// Each tuple is `(byte_start, byte_end, is_rtl)` in visual left-to-right display order.
pub fn reorder_bidi_visual(text: &str) -> Vec<(usize, usize, bool)> {
    if text.is_empty() {
        return Vec::new();
    }
    let bidi = BidiInfo::new(text, None);
    let mut out = Vec::new();
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for run in runs {
            if run.start < run.end {
                let is_rtl = levels.get(run.start).is_some_and(|l| l.is_rtl());
                out.push((run.start, run.end, is_rtl));
            }
        }
    }
    out
}

/// Count Unicode grapheme clusters for accurate cluster boundaries.
pub fn grapheme_count(text: &str) -> usize {
    text.graphemes(true).count()
}

#[derive(Debug, Clone)]
pub struct ShapedAtom {
    pub ch: char,
    pub font: Arc<LoadedFont>,
    pub glyph_id: u16,
    pub effective_size_pt: f64,
    pub base_size_pt: f64,
    pub advance_pt: f64,
    pub baseline_shift_pt: f64, // positive = down, negative = up
    pub scale_x: f64,
    pub spacing_pt: f64,
    pub no_autospace_after: bool,
    pub vmetrics: VerticalMetrics,
    pub is_cjk: bool,
    pub is_space: bool,
    pub bold: bool,
    pub italic: bool,
    pub kind: AtomKind,
}

#[derive(Debug, Clone)]
pub enum AtomKind {
    Glyph,
    Tab,
    Break(BreakKind),
    InlineDrawing {
        width_pt: f64,
        height_pt: f64,
        drawing: Drawing,
    },
    FootnoteRef(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptSlot {
    Ascii,
    HAnsi,
    EastAsia,
    Cs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComplexScriptKind {
    Default,
    Arabic,
    Hebrew,
    Indic,
    SoutheastAsian,
}

fn detect_complex_script(text: &str) -> ComplexScriptKind {
    for ch in text.chars() {
        let u = ch as u32;
        if matches!(
            u,
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
        ) {
            return ComplexScriptKind::Arabic;
        }
        if matches!(u, 0x0590..=0x05FF | 0xFB1D..=0xFB4F) {
            return ComplexScriptKind::Hebrew;
        }
        // Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam, Sinhala
        if matches!(u, 0x0900..=0x0DFF) {
            return ComplexScriptKind::Indic;
        }
        // Thai, Lao, Myanmar, Khmer
        if matches!(u, 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF) {
            return ComplexScriptKind::SoutheastAsian;
        }
    }
    ComplexScriptKind::Default
}

fn build_script_features(script: ComplexScriptKind, kern_enabled: bool) -> Vec<Feature> {
    let mut feats = Vec::with_capacity(22);
    feats.push(Feature::new(
        Tag::from_bytes(b"kern"),
        if kern_enabled { 1 } else { 0 },
        ..,
    ));
    feats.push(Feature::new(Tag::from_bytes(b"ccmp"), 1, ..));
    feats.push(Feature::new(Tag::from_bytes(b"locl"), 1, ..));
    feats.push(Feature::new(Tag::from_bytes(b"mark"), 1, ..));
    feats.push(Feature::new(Tag::from_bytes(b"mkmk"), 1, ..));

    match script {
        ComplexScriptKind::Default => {
            // Word / WordprocessingML defaults w14:ligatures to `none` for Latin unless requested.
            feats.push(Feature::new(Tag::from_bytes(b"liga"), 0, ..));
        }
        ComplexScriptKind::Arabic => {
            for tag in [
                b"init", b"medi", b"fina", b"isol", b"rlig", b"calt", b"liga", b"curs",
            ] {
                feats.push(Feature::new(Tag::from_bytes(tag), 1, ..));
            }
        }
        ComplexScriptKind::Hebrew => {
            for tag in [b"rlig", b"calt"] {
                feats.push(Feature::new(Tag::from_bytes(tag), 1, ..));
            }
        }
        ComplexScriptKind::Indic => {
            for tag in [
                b"nukt", b"akhn", b"rphf", b"rkrf", b"pref", b"blwf", b"abvf", b"half", b"pstf",
                b"vatu", b"cjct", b"pres", b"abvs", b"blws", b"psts", b"haln", b"abvm", b"blwm",
                b"dist", b"calt",
            ] {
                feats.push(Feature::new(Tag::from_bytes(tag), 1, ..));
            }
        }
        ComplexScriptKind::SoutheastAsian => {
            for tag in [b"abvm", b"blwm", b"dist", b"calt"] {
                feats.push(Feature::new(Tag::from_bytes(tag), 1, ..));
            }
        }
    }
    feats
}

fn classify_slot(ch: char, hint_east_asia: bool) -> ScriptSlot {
    let u = ch as u32;
    if u <= 0x007F {
        return ScriptSlot::Ascii;
    }
    if is_cjk_char(ch) {
        return ScriptSlot::EastAsia;
    }
    // Ambiguous punctuation & symbols
    let ambiguous = matches!(ch, '“' | '”' | '‘' | '’' | '—' | '…' | '±' | '×' | '÷')
        || matches!(u, 0x0370..=0x03FF);
    if ambiguous {
        return if hint_east_asia {
            ScriptSlot::EastAsia
        } else {
            ScriptSlot::HAnsi
        };
    }
    if matches!(
        u,
        0x0590..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0x0900..=0x109F
            | 0x1780..=0x17FF
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFF
    ) {
        return ScriptSlot::Cs;
    }
    ScriptSlot::HAnsi
}

fn pick_font_name(rpr: &RunProps, slot: ScriptSlot) -> (String, bool) {
    match slot {
        ScriptSlot::EastAsia => (
            rpr.east_asia_font
                .clone()
                .or_else(|| rpr.ascii_font.clone())
                .unwrap_or_else(|| "SimSun".to_string()),
            true,
        ),
        ScriptSlot::Ascii => (
            rpr.ascii_font
                .clone()
                .or_else(|| rpr.hansi_font.clone())
                .unwrap_or_else(|| "Times New Roman".to_string()),
            false,
        ),
        ScriptSlot::HAnsi => (
            rpr.hansi_font
                .clone()
                .or_else(|| rpr.ascii_font.clone())
                .unwrap_or_else(|| "Times New Roman".to_string()),
            false,
        ),
        ScriptSlot::Cs => (
            rpr.cs_font
                .clone()
                .or_else(|| rpr.ascii_font.clone())
                .unwrap_or_else(|| "Times New Roman".to_string()),
            false,
        ),
    }
}

struct ShapingSegment {
    slot: ScriptSlot,
    requested_family: String,
    font: Arc<LoadedFont>,
    text: String,
}

fn segment_visual_run(
    run_slice: &str,
    rpr: &RunProps,
    bold: bool,
    italic: bool,
    hint_ea: bool,
    is_rtl: bool,
    fonts: &mut FontManager,
) -> Vec<ShapingSegment> {
    let mut segments: Vec<ShapingSegment> = Vec::new();
    for ch in run_slice.chars() {
        let slot = classify_slot(ch, hint_ea);
        let (requested_family, _prefer_cjk) = pick_font_name(rpr, slot);
        // Half-width Katakana (U+FF61..=U+FF9F): when the requested font lacks the glyph
        // (e.g. DengXian, SimSun, SimHei, KaiTi, FangSong), Windows/CJK links to MS PGothic
        // rather than a taller CJK fallback like Microsoft YaHei.
        let font = if matches!(ch as u32, 0xFF61..=0xFF9F) {
            let primary = fonts.resolve(&requested_family, bold, italic, true);
            if primary.has_glyph(ch) {
                primary
            } else {
                fonts.resolve_for_char("MS PGothic", bold, italic, ch)
            }
        } else {
            fonts.resolve_for_char(&requested_family, bold, italic, ch)
        };
        if let Some(last) = segments.last_mut()
            && last.slot == slot
            && last.requested_family == requested_family
            && Arc::ptr_eq(&last.font, &font)
        {
            last.text.push(ch);
            continue;
        }
        segments.push(ShapingSegment {
            slot,
            requested_family,
            font,
            text: ch.to_string(),
        });
    }
    // Within a single RTL visual run, logical segments flow right-to-left, so reverse segment
    // order for left-to-right visual emission (rustybuzz reverses glyphs inside each segment).
    if is_rtl && segments.len() > 1 {
        segments.reverse();
    }
    segments
}

/// Compute Office/CJK-compatible vertical metrics using integer design-unit CJK external leading
/// (`floor((winAscent + winDescent) * 0.30)` -> e.g. `332/256 = 1.296875` for 256-UPM SimSun/SimHei/KaiTi/FangSong,
/// matching Q12 13.62 pt @ 10.5 pt and eliminating multi-line cumulative Y drift on dense CJK pages).
pub fn cjk_vertical_metrics(font: &LoadedFont, size_pt: f64) -> VerticalMetrics {
    if font.is_cjk_family && !font.use_typo_metrics {
        let upm = f64::from(font.units_per_em).max(1.0);
        let raw_u = u32::from(font.win_ascent) + u32::from(font.win_descent);
        let ext_lead_u = (raw_u * 3) / 10;
        let single_h = (f64::from(raw_u + ext_lead_u) / upm) * size_pt;
        let asc = (f64::from(u32::from(font.win_ascent) + ext_lead_u / 2) / upm) * size_pt;
        return VerticalMetrics {
            ascent_pt: asc,
            descent_pt: (single_h - asc).max(0.0),
            single_line_h_pt: single_h,
        };
    }
    font.vertical_metrics(size_pt)
}

pub fn shape_text_run(
    text: &str,
    rpr: &RunProps,
    extra_char_pitch_pt: f64,
    fonts: &mut FontManager,
) -> Vec<ShapedAtom> {
    if text.is_empty() {
        return Vec::new();
    }

    let base_size_pt = f64::from(rpr.size_half_pt.unwrap_or(21)) / 2.0;
    let bold = rpr.bold.unwrap_or(false);
    let italic = rpr.italic.unwrap_or(false);
    let scale_x = f64::from(rpr.char_scale_pct.unwrap_or(100)) / 100.0;
    let spacing_pt = twips_to_pt(rpr.spacing_twips.unwrap_or(0));
    let pos_shift_pt = -f64::from(rpr.position_half_pt.unwrap_or(0)) / 2.0;
    let vert_align = rpr.vert_align.unwrap_or(VertAlign::Baseline);
    let hint_ea = rpr.hint.as_deref() == Some("eastAsia");
    let kern_enabled = match rpr.kern_half_pt {
        Some(k) if k > 0 => base_size_pt >= (f64::from(k) / 2.0),
        _ => false,
    };

    let visual_runs: Vec<(usize, usize, bool)> = if has_rtl_runs(text) {
        reorder_bidi_visual(text)
    } else {
        vec![(0, text.len(), false)]
    };

    let default_features = build_script_features(ComplexScriptKind::Default, kern_enabled);

    let mut atoms: Vec<ShapedAtom> = Vec::new();
    for (run_start, run_end, is_rtl) in visual_runs {
        let Some(run_slice) = text.get(run_start..run_end) else {
            continue;
        };
        let segments = segment_visual_run(run_slice, rpr, bold, italic, hint_ea, is_rtl, fonts);

        for seg in segments {
            let script_kind = detect_complex_script(&seg.text);
            let seg_features = if script_kind == ComplexScriptKind::Default {
                None
            } else {
                Some(build_script_features(script_kind, kern_enabled))
            };
            let features = seg_features.as_deref().unwrap_or(&default_features);
            let is_cjk_slot = seg.slot == ScriptSlot::EastAsia;
            // Apply empirically verified CJK vs Latin vertAlign scale & shift
            let (eff_size, va_shift) = match vert_align {
                VertAlign::Baseline => (base_size_pt, 0.0),
                VertAlign::Superscript => {
                    if is_cjk_slot {
                        (base_size_pt * 0.50, -base_size_pt * 0.505)
                    } else {
                        (base_size_pt * 0.65, -base_size_pt * 0.330)
                    }
                }
                VertAlign::Subscript => {
                    if is_cjk_slot {
                        (base_size_pt * 0.50, base_size_pt * 0.140)
                    } else {
                        (base_size_pt * 0.65, base_size_pt * 0.080)
                    }
                }
            };

            let vmetrics = cjk_vertical_metrics(&seg.font, base_size_pt);
            let upm = f64::from(seg.font.units_per_em).max(1.0);
            let seg_atoms_start = atoms.len();

            if !seg.font.data.is_empty()
                && let Some(rb_face) = RbFace::from_slice(&seg.font.data, seg.font.face_index)
            {
                // Windows GDI synthetic emboldening widens glyphs by ~1/256 em when bold is
                // requested on a CJK font that ships no dedicated bold face.
                let synth_bold_extra_pt = if bold && is_cjk_slot && !rb_face.is_bold() {
                    eff_size / 256.0
                } else {
                    0.0
                };
                let mut ubuf = UnicodeBuffer::new();
                ubuf.push_str(&seg.text);
                ubuf.set_direction(if is_rtl {
                    Direction::RightToLeft
                } else {
                    Direction::LeftToRight
                });
                ubuf.guess_segment_properties();

                let glyph_buf = rustybuzz::shape(&rb_face, features, ubuf);
                let infos = glyph_buf.glyph_infos();
                let positions = glyph_buf.glyph_positions();

                // Guard against rustybuzz 0.20's `kerning.rs` early-continue bug when
                // `kern=0` skips the paired RTL buffer un-reverse on fonts with a `kern` table:
                // in visual left-to-right order, an RTL segment's byte clusters are descending.
                let needs_visual_reverse = is_rtl
                    && infos
                        .first()
                        .zip(infos.last())
                        .is_some_and(|(first, last)| first.cluster < last.cluster);

                let glyph_pairs: Vec<_> = if needs_visual_reverse {
                    infos.iter().zip(positions.iter()).rev().collect()
                } else {
                    infos.iter().zip(positions.iter()).collect()
                };

                for (info, pos) in glyph_pairs {
                    let ch = seg
                        .text
                        .get(info.cluster as usize..)
                        .and_then(|s| s.chars().next())
                        .unwrap_or('\u{FFFD}');
                    let comp_scale = metric_width_scale(
                        &seg.requested_family,
                        &seg.font.family,
                        is_cjk_char(ch),
                    );
                    let raw_adv = ((f64::from(pos.x_advance) / upm) * eff_size) * comp_scale;
                    let x_off_pt = ((f64::from(pos.x_offset) / upm) * eff_size) * comp_scale;
                    // OpenType GPOS y_offset > 0 moves glyph UP; baseline_shift_pt > 0 moves DOWN.
                    let gpos_y_shift_pt = -(f64::from(pos.y_offset) / upm) * eff_size;

                    let adv = if pos.x_advance == 0 {
                        // Zero-width combining mark: do not inflate line advance with tracking/pitch.
                        0.0
                    } else {
                        let mut base_adv = (raw_adv + synth_bold_extra_pt) * scale_x;
                        if x_off_pt != 0.0 {
                            let scaled_x_off = x_off_pt * scale_x;
                            if atoms.len() > seg_atoms_start && base_adv - scaled_x_off >= 0.0 {
                                if let Some(prev) = atoms.last_mut() {
                                    prev.advance_pt += scaled_x_off;
                                }
                                base_adv -= scaled_x_off;
                            } else if base_adv + scaled_x_off >= 0.0 {
                                base_adv += scaled_x_off;
                            }
                        }
                        base_adv + spacing_pt + extra_char_pitch_pt
                    };

                    atoms.push(ShapedAtom {
                        ch,
                        font: Arc::clone(&seg.font),
                        glyph_id: info.glyph_id as u16,
                        effective_size_pt: eff_size,
                        base_size_pt,
                        advance_pt: adv,
                        baseline_shift_pt: pos_shift_pt + va_shift + gpos_y_shift_pt,
                        scale_x,
                        spacing_pt,
                        no_autospace_after: false,
                        vmetrics,
                        is_cjk: is_cjk_slot && is_cjk_char(ch),
                        is_space: ch == ' ',
                        bold,
                        italic,
                        kind: AtomKind::Glyph,
                    });
                }
                continue;
            }

            // Fallback path when font bytes are absent (e.g. empty WASM FontManager) or unparseable.
            let visual_chars: Vec<char> = if is_rtl {
                seg.text.chars().rev().collect()
            } else {
                seg.text.chars().collect()
            };
            for ch in visual_chars {
                let (gid, raw_adv) = if !seg.font.data.is_empty() {
                    seg.font
                        .compensated_advance_pt(&seg.requested_family, ch, eff_size)
                } else {
                    (
                        0,
                        if is_cjk_char(ch) {
                            eff_size
                        } else {
                            eff_size * 0.5
                        },
                    )
                };
                let adv = raw_adv * scale_x + spacing_pt + extra_char_pitch_pt;
                atoms.push(ShapedAtom {
                    ch,
                    font: Arc::clone(&seg.font),
                    glyph_id: gid,
                    effective_size_pt: eff_size,
                    base_size_pt,
                    advance_pt: adv,
                    baseline_shift_pt: pos_shift_pt + va_shift,
                    scale_x,
                    spacing_pt,
                    no_autospace_after: false,
                    vmetrics,
                    is_cjk: is_cjk_slot && is_cjk_char(ch),
                    is_space: ch == ' ',
                    bold,
                    italic,
                    kind: AtomKind::Glyph,
                });
            }
        }
    }

    atoms
}

/// Inject empirically verified East Asian auto-spacing:
/// Both CJK -> Latin/Digit and Latin/Digit -> CJK use:
/// `0.50 * left_font.OS/2.xAvgCharWidth(left_size) * scale_x + 0.50 * spacing_pt`
/// (For SimSun/SimHei/KaiTi/FangSong, xAvgCharWidth = 0.50*em, so 0.50*xAvg == 0.25*em;
///  for DengXian xAvgCharWidth = 916/2048, yielding 2.46pt at 11pt vs Office 2.44pt.)
pub fn inject_cjk_autospace(atoms: &mut [ShapedAtom], auto_space_de: bool, auto_space_dn: bool) {
    if atoms.len() < 2 || (!auto_space_de && !auto_space_dn) {
        return;
    }
    for i in 0..atoms.len() - 1 {
        if atoms[i].no_autospace_after
            || !matches!(atoms[i].kind, AtomKind::Glyph)
            || !matches!(atoms[i + 1].kind, AtomKind::Glyph)
        {
            continue;
        }
        let a = atoms[i].ch;
        let b = atoms[i + 1].ch;
        let a_cjk = is_cjk_ideograph(a);
        let b_cjk = is_cjk_ideograph(b);
        let a_lat = a.is_ascii_alphabetic();
        let b_lat = b.is_ascii_alphabetic();
        let a_dig = a.is_ascii_digit();
        let b_dig = b.is_ascii_digit();

        let triggers = (a_cjk && ((b_lat && auto_space_de) || (b_dig && auto_space_dn)))
            || (((a_lat && auto_space_de) || (a_dig && auto_space_dn)) && b_cjk);
        if triggers {
            let base_gap = 0.50
                * atoms[i].font.avg_char_width_pt(atoms[i].effective_size_pt)
                * atoms[i].scale_x
                + 0.50 * atoms[i].spacing_pt;
            atoms[i].advance_pt += base_gap;
        }
    }
}

fn is_cjk_ideograph(ch: char) -> bool {
    let u = ch as u32;
    matches!(u, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_run_props(font: &str, size_half_pt: i32) -> RunProps {
        RunProps {
            ascii_font: Some(font.to_string()),
            hansi_font: Some(font.to_string()),
            east_asia_font: Some(font.to_string()),
            cs_font: Some(font.to_string()),
            size_half_pt: Some(size_half_pt),
            ..RunProps::default()
        }
    }

    #[test]
    fn bidi_visual_reordering_ltr_rtl_and_mixed() {
        // Pure LTR
        assert_eq!(reorder_bidi_visual("Hello World"), vec![(0, 11, false)]);
        assert!(!has_rtl_runs("Hello World"));

        // Pure Hebrew RTL
        let hebrew = "שלום";
        assert!(has_rtl_runs(hebrew));
        assert_eq!(reorder_bidi_visual(hebrew), vec![(0, hebrew.len(), true)]);

        // Pure Arabic RTL
        let arabic = "مرحبا";
        assert!(has_rtl_runs(arabic));
        assert_eq!(reorder_bidi_visual(arabic), vec![(0, arabic.len(), true)]);

        // Mixed LTR-base paragraph: "Hello שלום World"
        let mixed_ltr = "Hello שלום World";
        let runs_ltr = reorder_bidi_visual(mixed_ltr);
        let slices_ltr: Vec<(&str, bool)> = runs_ltr
            .iter()
            .filter_map(|&(s, e, rtl)| mixed_ltr.get(s..e).map(|sub| (sub, rtl)))
            .collect();
        assert_eq!(
            slices_ltr,
            vec![("Hello ", false), ("שלום", true), (" World", false)]
        );

        // Mixed RTL-base paragraph: "שלום Hello עולם" -> visual L2R order puts "עולם" before "Hello" before "שלום"
        let mixed_rtl = "שלום Hello עולם";
        let runs_rtl = reorder_bidi_visual(mixed_rtl);
        let slices_rtl: Vec<&str> = runs_rtl
            .iter()
            .filter_map(|&(s, e, _)| mixed_rtl.get(s..e))
            .collect();
        let pos_olam = slices_rtl.iter().position(|s| s.contains("עולם"));
        let pos_hello = slices_rtl.iter().position(|s| s.contains("Hello"));
        let pos_shalom = slices_rtl.iter().position(|s| s.contains("שלום"));
        assert!(pos_olam < pos_hello && pos_hello < pos_shalom);
    }

    #[test]
    fn shape_text_run_rtl_reverses_glyphs_to_visual_order() {
        let hebrew = "שלום";
        let expected_visual: Vec<char> = hebrew.chars().rev().collect();

        // Synthetic / empty FontManager fallback must also emit RTL in visual order
        let mut empty_fonts = FontManager::new_empty();
        let rpr = default_run_props("Arial", 24);
        let synth_atoms = shape_text_run(hebrew, &rpr, 0.0, &mut empty_fonts);
        let synth_chars: Vec<char> = synth_atoms.iter().map(|a| a.ch).collect();
        assert_eq!(synth_chars, expected_visual);

        // System FontManager shaping via rustybuzz with Direction::RightToLeft
        // Verify both kerning-off (kern=0) and kerning-on (kern=1) emit exact visual L2R order
        let mut sys_fonts = FontManager::new();
        let sys_atoms = shape_text_run(hebrew, &rpr, 0.0, &mut sys_fonts);
        let sys_chars: Vec<char> = sys_atoms.iter().map(|a| a.ch).collect();
        assert_eq!(sys_chars, expected_visual);
        assert!(sys_atoms.iter().all(|a| a.advance_pt > 0.0));

        let mut rpr_kern = rpr;
        rpr_kern.kern_half_pt = Some(2);
        let sys_atoms_kern = shape_text_run(hebrew, &rpr_kern, 0.0, &mut sys_fonts);
        let sys_chars_kern: Vec<char> = sys_atoms_kern.iter().map(|a| a.ch).collect();
        assert_eq!(sys_chars_kern, expected_visual);
        assert!(sys_atoms_kern.iter().all(|a| a.advance_pt > 0.0));
    }

    #[test]
    fn shape_text_run_character_fallback_avoids_notdef() {
        let mut fonts = FontManager::new();
        // Force a Latin-only requested font on all slots so CJK '中' triggers resolve_for_char fallback
        let rpr = default_run_props("DejaVu Sans", 24);
        let atoms = shape_text_run("A中B", &rpr, 0.0, &mut fonts);
        assert_eq!(atoms.len(), 3);
        assert_eq!(atoms[0].ch, 'A');
        assert_eq!(atoms[1].ch, '中');
        assert_eq!(atoms[2].ch, 'B');

        // If any system font covers '中', the shaped atom for '中' must have a non-zero glyph ID
        let latin_font = fonts.resolve("DejaVu Sans", false, false, false);
        let cjk_font = fonts.resolve_for_char("DejaVu Sans", false, false, '中');
        if !latin_font.has_glyph('中') && cjk_font.has_glyph('中') {
            assert_ne!(atoms[1].glyph_id, 0);
            assert!(!Arc::ptr_eq(&atoms[0].font, &atoms[1].font));
        }
    }

    #[test]
    fn shape_text_run_rustybuzz_kerning_and_advances() {
        // Load bundled DejaVuSans.ttf first so this test is 100% deterministic even in
        // fontless minimal Linux containers, then fall back to system fonts.
        let mut fonts = FontManager::new();
        let bundled = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fonts/DejaVuSans.ttf");
        if let Ok(bytes) = std::fs::read(&bundled) {
            fonts.load_font_bytes(bytes);
        }
        // Try common fonts that ship GPOS/kern tables ("AV" / "To" / "Wa")
        let mut verified_kerning = false;
        for fam in [
            "DejaVu Sans",
            "Calibri",
            "Times New Roman",
            "Arial",
            "DejaVu Serif",
        ] {
            let mut rpr_off = default_run_props(fam, 48); // 24 pt
            rpr_off.kern_half_pt = Some(0);
            let mut rpr_on = default_run_props(fam, 48);
            rpr_on.kern_half_pt = Some(2); // enable kerning >= 1 pt

            let text = "AVAWTo";
            let atoms_off = shape_text_run(text, &rpr_off, 0.0, &mut fonts);
            let atoms_on = shape_text_run(text, &rpr_on, 0.0, &mut fonts);
            assert_eq!(atoms_off.len(), text.len());
            assert_eq!(atoms_on.len(), text.len());
            if !atoms_on
                .iter()
                .all(|a| a.glyph_id != 0 && a.advance_pt > 0.0)
            {
                continue;
            }

            let width_off: f64 = atoms_off.iter().map(|a| a.advance_pt).sum();
            let width_on: f64 = atoms_on.iter().map(|a| a.advance_pt).sum();
            if width_on < width_off - 1e-4 {
                verified_kerning = true;
                break;
            }
        }
        assert!(
            verified_kerning,
            "expected bundled DejaVuSans or an installed font to produce tighter rustybuzz kerning for AVAWTo"
        );
    }

    #[test]
    fn shape_text_run_arabic_indic_and_thai_complex_scripts() {
        assert_eq!(detect_complex_script("مرحبا"), ComplexScriptKind::Arabic);
        assert_eq!(detect_complex_script("שלום"), ComplexScriptKind::Hebrew);
        assert_eq!(detect_complex_script("नमस्ते"), ComplexScriptKind::Indic);
        assert_eq!(
            detect_complex_script("สวัสดี"),
            ComplexScriptKind::SoutheastAsian
        );
        assert_eq!(detect_complex_script("Hello"), ComplexScriptKind::Default);

        // Verify Arabic OpenType contextual features are enabled while Latin keeps liga=0
        let ar_feats = build_script_features(ComplexScriptKind::Arabic, false);
        assert!(
            ar_feats
                .iter()
                .any(|f| f.tag == Tag::from_bytes(b"init") && f.value == 1)
        );
        assert!(
            ar_feats
                .iter()
                .any(|f| f.tag == Tag::from_bytes(b"medi") && f.value == 1)
        );
        assert!(
            ar_feats
                .iter()
                .any(|f| f.tag == Tag::from_bytes(b"fina") && f.value == 1)
        );
        assert!(
            ar_feats
                .iter()
                .any(|f| f.tag == Tag::from_bytes(b"rlig") && f.value == 1)
        );

        let indic_feats = build_script_features(ComplexScriptKind::Indic, false);
        assert!(
            indic_feats
                .iter()
                .any(|f| f.tag == Tag::from_bytes(b"akhn") && f.value == 1)
        );
        assert!(
            indic_feats
                .iter()
                .any(|f| f.tag == Tag::from_bytes(b"rphf") && f.value == 1)
        );
        assert!(
            indic_feats
                .iter()
                .any(|f| f.tag == Tag::from_bytes(b"haln") && f.value == 1)
        );

        // Load bundled DejaVuSans.ttf (which contains Arabic glyphs + contextual GSUB)
        let mut fonts = FontManager::new_empty();
        let bundled = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fonts/DejaVuSans.ttf");
        if let Ok(bytes) = std::fs::read(&bundled) {
            fonts.load_font_bytes(bytes);
        }
        let rpr = default_run_props("DejaVu Sans", 24);

        // Arabic RTL contextual shaping
        let ar_atoms = shape_text_run("مرحبا بالعالم", &rpr, 0.0, &mut fonts);
        assert!(!ar_atoms.is_empty());
        let total_w: f64 = ar_atoms.iter().map(|a| a.advance_pt).sum();
        assert!(
            total_w > 10.0,
            "Arabic shaped run must have positive total advance"
        );

        // Indic (Devanagari) & Thai runs shape cleanly without panic or negative advances
        let dev_atoms = shape_text_run("नमस्ते भारत", &rpr, 0.0, &mut fonts);
        assert!(!dev_atoms.is_empty());
        assert!(dev_atoms.iter().all(|a| a.advance_pt >= 0.0));

        let thai_atoms = shape_text_run("สวัสดีครับ", &rpr, 0.0, &mut fonts);
        assert!(!thai_atoms.is_empty());
        assert!(thai_atoms.iter().all(|a| a.advance_pt >= 0.0));
    }

    #[test]
    fn shape_text_run_metric_width_compensation_when_substituted() {
        // Load only DejaVu Sans into an empty manager, then request Calibri -> triggers compensation
        let mut sys = FontManager::new();
        let dejavu = sys.resolve("DejaVu Sans", false, false, false);
        if dejavu.data.is_empty() || !dejavu.family.eq_ignore_ascii_case("DejaVu Sans") {
            return;
        }
        let mut isolated = FontManager::new_empty();
        isolated.load_font_bytes((*dejavu.data).clone());

        let rpr_exact = default_run_props("DejaVu Sans", 24);
        let rpr_calibri = default_run_props("Calibri", 24);
        let atoms_exact = shape_text_run("Hello", &rpr_exact, 0.0, &mut isolated);
        let atoms_calibri = shape_text_run("Hello", &rpr_calibri, 0.0, &mut isolated);

        let w_exact: f64 = atoms_exact.iter().map(|a| a.advance_pt).sum();
        let w_calibri: f64 = atoms_calibri.iter().map(|a| a.advance_pt).sum();
        let expected_scale = metric_width_scale("Calibri", "DejaVu Sans", false);
        assert!((w_calibri - w_exact * expected_scale).abs() < 1e-6);
    }
}
