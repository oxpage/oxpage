//! OMML math layout using OpenType MATH constants, `MATH.MathVariants` stretchy delimiters,
//! multi-part `GlyphAssembly`, vector stroke fallbacks, and recursive TeX box-glue model.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use oxpage_font::{FontManager, LoadedFont};
use oxpage_model::*;
use ttf_parser::{Face, GlyphId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathStyleLevel {
    Display,
    Text,
    Script,
    ScriptScript,
}

#[derive(Debug, Clone)]
pub struct MathBox {
    pub width_pt: f64,
    pub ascent_pt: f64,
    pub descent_pt: f64,
    pub chars: Vec<LayoutChar>, // relative to (0, baseline=0)
    pub rules: Vec<LayoutGraphicLine>,
}

/// Raw OpenType `GlyphPart` descriptor in font design units (used for both `ttf-parser` and tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssemblyPartSpec {
    pub glyph_id: u16,
    pub start_connector_length: u16,
    pub end_connector_length: u16,
    pub full_advance: u16,
    pub is_extender: bool,
}

/// Positioned glyph piece inside an assembled stretchy delimiter (in points).
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledGlyphPart {
    pub glyph_id: u16,
    /// Offset along the stretch axis from the start (bottom for vertical, left for horizontal) in pt.
    pub offset_pt: f64,
    pub full_advance_pt: f64,
    pub is_extender: bool,
}

/// Result of resolving a stretchy math glyph via OpenType `MATH.MathVariants`.
#[derive(Debug, Clone, PartialEq)]
pub enum StretchyGlyphResult {
    /// Closest pre-sized variant glyph from `MathGlyphConstruction.variants`.
    Variant {
        glyph_id: u16,
        advance_pt: f64,
        hor_advance_pt: f64,
    },
    /// Multi-part assembly (bottom/top/middle + repeated extenders) from `GlyphAssembly`.
    Assembly {
        parts: Vec<AssembledGlyphPart>,
        total_advance_pt: f64,
        hor_advance_pt: f64,
    },
    /// Scaled vector stroke fallback when no `MATH` table or construction covers the glyph.
    VectorFallback { width_pt: f64, height_pt: f64 },
}

/// Pure OpenType `MATH.MathVariants` selection & multi-part assembly planner (design units).
///
/// 1. Picks the smallest pre-sized variant whose `advance_measurement >= target_units * 0.96`.
/// 2. If `target_units` exceeds all pre-sized variants and `assembly_parts` is non-empty,
///    repeats extender parts as needed and computes connector overlaps honoring `min_overlap`
///    and each part's `start_connector_length` / `end_connector_length`.
/// 3. Falls back to the largest pre-sized variant if no assembly is provided.
pub fn plan_stretchy_construction(
    variants: &[(u16, u16)],
    assembly_parts: &[AssemblyPartSpec],
    min_overlap: u16,
    target_units: f64,
    upm: f64,
    size_pt: f64,
) -> Option<StretchyGlyphResult> {
    let scale = size_pt / upm.max(1.0);
    let threshold = target_units * 0.96;

    // Step 1: Pick closest pre-sized variant >= target_units (preferring smallest sufficient one)
    let mut best_fit: Option<(u16, u16)> = None;
    let mut largest: Option<(u16, u16)> = None;
    for &(gid, adv) in variants {
        if f64::from(adv) >= threshold {
            match best_fit {
                None => best_fit = Some((gid, adv)),
                Some((_, best_adv)) if adv < best_adv => best_fit = Some((gid, adv)),
                _ => {}
            }
        }
        match largest {
            None => largest = Some((gid, adv)),
            Some((_, lg_adv)) if adv > lg_adv => largest = Some((gid, adv)),
            _ => {}
        }
    }

    if let Some((gid, adv)) = best_fit {
        return Some(StretchyGlyphResult::Variant {
            glyph_id: gid,
            advance_pt: f64::from(adv) * scale,
            hor_advance_pt: size_pt * 0.45,
        });
    }

    // Step 2: Assemble multi-part glyph from GlyphAssembly when taller/wider than all variants
    if !assembly_parts.is_empty() {
        let has_extender = assembly_parts.iter().any(|p| p.is_extender);
        let max_repeats: usize = if has_extender { 64 } else { 0 };
        let mut chosen_seq: Vec<AssemblyPartSpec> = Vec::new();
        let mut chosen_max_span = 0.0_f64;

        for repeat_count in 0..=max_repeats {
            let mut seq: Vec<AssemblyPartSpec> = Vec::new();
            for &part in assembly_parts {
                if part.is_extender {
                    for _ in 0..repeat_count {
                        seq.push(part);
                    }
                } else {
                    seq.push(part);
                }
            }
            if seq.is_empty() {
                continue;
            }
            let span = compute_assembly_span(&seq, min_overlap, false);
            chosen_seq = seq;
            chosen_max_span = span;
            if span >= target_units {
                break;
            }
        }

        if !chosen_seq.is_empty() {
            // Compute per-joint overlap: at least min_overlap, at most min(end_i, start_{i+1})
            let joints = chosen_seq.len().saturating_sub(1);
            let mut min_ov = Vec::with_capacity(joints);
            let mut max_ov = Vec::with_capacity(joints);
            for i in 0..joints {
                let cap = chosen_seq[i]
                    .end_connector_length
                    .min(chosen_seq[i + 1].start_connector_length);
                let lo = min_overlap.min(cap);
                min_ov.push(f64::from(lo));
                max_ov.push(f64::from(cap));
            }

            let excess = (chosen_max_span - target_units).max(0.0);
            let total_slack: f64 = min_ov
                .iter()
                .zip(max_ov.iter())
                .map(|(lo, hi)| (hi - lo).max(0.0))
                .sum();
            let compress_ratio = if total_slack > 1e-6 && excess > 0.0 {
                (excess / total_slack).clamp(0.0, 1.0)
            } else {
                0.0
            };

            let mut parts = Vec::with_capacity(chosen_seq.len());
            let mut cursor_units = 0.0_f64;
            for (idx, p) in chosen_seq.iter().enumerate() {
                if idx > 0 {
                    let ov = min_ov[idx - 1]
                        + (max_ov[idx - 1] - min_ov[idx - 1]).max(0.0) * compress_ratio;
                    cursor_units = (cursor_units - ov).max(0.0);
                }
                parts.push(AssembledGlyphPart {
                    glyph_id: p.glyph_id,
                    offset_pt: cursor_units * scale,
                    full_advance_pt: f64::from(p.full_advance) * scale,
                    is_extender: p.is_extender,
                });
                cursor_units += f64::from(p.full_advance);
            }

            return Some(StretchyGlyphResult::Assembly {
                parts,
                total_advance_pt: cursor_units * scale,
                hor_advance_pt: size_pt * 0.50,
            });
        }
    }

    // Step 3: Largest variant if no assembly exists
    if let Some((gid, adv)) = largest {
        return Some(StretchyGlyphResult::Variant {
            glyph_id: gid,
            advance_pt: f64::from(adv) * scale,
            hor_advance_pt: size_pt * 0.45,
        });
    }

    None
}

fn compute_assembly_span(seq: &[AssemblyPartSpec], min_overlap: u16, use_max_overlap: bool) -> f64 {
    let mut total = 0.0_f64;
    for (idx, p) in seq.iter().enumerate() {
        if idx > 0 {
            let cap = seq[idx - 1]
                .end_connector_length
                .min(p.start_connector_length);
            let ov = if use_max_overlap {
                cap
            } else {
                min_overlap.min(cap)
            };
            total -= f64::from(ov);
        }
        total += f64::from(p.full_advance);
    }
    total.max(0.0)
}

/// Resolve a vertically stretchy glyph (e.g. `(`, `)`, `[`, `]`, `{`, `}`, `√`, `∫`)
/// using OpenType `MATH.MathVariants.vertical_constructions`.
pub fn resolve_vertical_stretchy(
    font: &LoadedFont,
    ch: char,
    size_pt: f64,
    target_height_pt: f64,
) -> StretchyGlyphResult {
    resolve_stretchy_axis(font, ch, size_pt, target_height_pt, true)
}

/// Resolve a horizontally stretchy glyph (e.g. overbrace/underbrace/arrow)
/// using OpenType `MATH.MathVariants.horizontal_constructions`.
pub fn resolve_horizontal_stretchy(
    font: &LoadedFont,
    ch: char,
    size_pt: f64,
    target_width_pt: f64,
) -> StretchyGlyphResult {
    resolve_stretchy_axis(font, ch, size_pt, target_width_pt, false)
}

fn resolve_stretchy_axis(
    font: &LoadedFont,
    ch: char,
    size_pt: f64,
    target_pt: f64,
    vertical: bool,
) -> StretchyGlyphResult {
    let fallback = StretchyGlyphResult::VectorFallback {
        width_pt: if vertical {
            (size_pt * 0.42).max(4.0)
        } else {
            target_pt.max(size_pt * 0.5)
        },
        height_pt: if vertical {
            target_pt.max(size_pt)
        } else {
            (size_pt * 0.4).max(3.0)
        },
    };

    if font.data.is_empty() || size_pt <= 0.0 {
        return fallback;
    }
    let Ok(face) = Face::parse(&font.data, font.face_index) else {
        return fallback;
    };
    let Some(base_gid) = face.glyph_index(ch) else {
        return fallback;
    };
    let Some(math_tbl) = face.tables().math else {
        return fallback;
    };
    let Some(variants_tbl) = math_tbl.variants else {
        return fallback;
    };
    let construction = if vertical {
        variants_tbl.vertical_constructions.get(base_gid)
    } else {
        variants_tbl.horizontal_constructions.get(base_gid)
    };
    let Some(construction) = construction else {
        return fallback;
    };

    let upm = f64::from(font.units_per_em).max(1.0);
    let target_units = (target_pt / size_pt) * upm;

    let variant_list: Vec<(u16, u16)> = construction
        .variants
        .into_iter()
        .map(|v| (v.variant_glyph.0, v.advance_measurement))
        .collect();

    let assembly_list: Vec<AssemblyPartSpec> = construction
        .assembly
        .map(|asm| {
            asm.parts
                .into_iter()
                .map(|p| AssemblyPartSpec {
                    glyph_id: p.glyph_id.0,
                    start_connector_length: p.start_connector_length,
                    end_connector_length: p.end_connector_length,
                    full_advance: p.full_advance,
                    is_extender: p.part_flags.extender(),
                })
                .collect()
        })
        .unwrap_or_default();

    let Some(mut planned) = plan_stretchy_construction(
        &variant_list,
        &assembly_list,
        variants_tbl.min_connector_overlap,
        target_units,
        upm,
        size_pt,
    ) else {
        return fallback;
    };

    // Refine horizontal advance width from actual font glyph metrics
    match &mut planned {
        StretchyGlyphResult::Variant {
            glyph_id,
            hor_advance_pt,
            ..
        } => {
            if let Some(adv) = face.glyph_hor_advance(GlyphId(*glyph_id)) {
                *hor_advance_pt = (f64::from(adv) / upm) * size_pt;
            }
        }
        StretchyGlyphResult::Assembly {
            parts,
            hor_advance_pt,
            ..
        } => {
            let max_hor = parts
                .iter()
                .filter_map(|p| face.glyph_hor_advance(GlyphId(p.glyph_id)))
                .map(|a| (f64::from(a) / upm) * size_pt)
                .fold(0.0_f64, f64::max);
            if max_hor > 0.0 {
                *hor_advance_pt = max_hor;
            }
        }
        StretchyGlyphResult::VectorFallback { .. } => {}
    }

    planned
}

/// Lay out a single vertical delimiter (`(`, `)`, `[`, `]`, `{`, `}`, `|`, `‖`, etc.)
/// stretched to cover `[top_y, bot_y]` (where `top_y < 0` above baseline and `bot_y > 0` below).
fn layout_vertical_delimiter(
    delim: &str,
    sz: f64,
    top_y: f64,
    bot_y: f64,
    axis: f64,
    font: &LoadedFont,
) -> MathBox {
    let target_h = (bot_y - top_y).max(sz);
    let Some(ch) = delim.chars().next() else {
        return MathBox {
            width_pt: 0.0,
            ascent_pt: (-top_y).max(0.0),
            descent_pt: bot_y.max(0.0),
            chars: Vec::new(),
            rules: Vec::new(),
        };
    };

    // For normal single-line height, emit ordinary glyph directly
    if target_h <= sz * 1.18 {
        let (gid, adv) = font.glyph_advance_pt(ch, sz);
        let vm = font.vertical_metrics(sz);
        return MathBox {
            width_pt: adv,
            ascent_pt: vm.ascent_pt,
            descent_pt: vm.descent_pt,
            chars: vec![LayoutChar {
                text: ch.to_string(),
                font: font.family.clone(),
                size_pt: sz,
                x_pt: 0.0,
                y_baseline_pt: 0.0,
                adv_pt: adv,
                glyph_id: gid,
                scale_x: 1.0,
                bold: false,
                italic: false,
            }],
            rules: Vec::new(),
        };
    }

    let center_y = -axis;
    match resolve_vertical_stretchy(font, ch, sz, target_h) {
        StretchyGlyphResult::Variant {
            glyph_id,
            advance_pt,
            hor_advance_pt,
        } => {
            let (baseline_y, half_h) =
                if let Some((g_top, g_bot)) = font.glyph_vertical_bounds_pt(glyph_id, sz) {
                    let g_mid = (g_top + g_bot) * 0.5;
                    let half = ((g_bot - g_top) * 0.5).max(advance_pt * 0.5);
                    (center_y - g_mid, half)
                } else {
                    let half = advance_pt * 0.5;
                    (center_y + half * 0.65, half)
                };
            MathBox {
                width_pt: hor_advance_pt.max(sz * 0.35),
                ascent_pt: (-center_y + half_h).max(-top_y),
                descent_pt: (center_y + half_h).max(bot_y).max(0.0),
                chars: vec![LayoutChar {
                    text: ch.to_string(),
                    font: font.family.clone(),
                    size_pt: sz,
                    x_pt: 0.0,
                    y_baseline_pt: baseline_y,
                    adv_pt: hor_advance_pt.max(sz * 0.35),
                    glyph_id,
                    scale_x: 1.0,
                    bold: false,
                    italic: false,
                }],
                rules: Vec::new(),
            }
        }
        StretchyGlyphResult::Assembly {
            parts,
            total_advance_pt,
            hor_advance_pt,
        } => {
            let w = hor_advance_pt.max(sz * 0.40);
            // Measure combined vertical ink span of all assembled pieces relative to origin 0
            // so the assembly centers accurately on `center_y = -axis` regardless of font origin
            // convention (e.g. Cambria Math vs STIX Two Math).
            let mut ink_top = f64::INFINITY;
            let mut ink_bot = f64::NEG_INFINITY;
            for part in &parts {
                let y_rel = -part.offset_pt;
                if let Some((g_top, g_bot)) = font.glyph_vertical_bounds_pt(part.glyph_id, sz) {
                    ink_top = ink_top.min(y_rel + g_top);
                    ink_bot = ink_bot.max(y_rel + g_bot);
                }
            }
            let (shift_y, half_h) = if ink_top.is_finite() && ink_bot.is_finite() {
                let ink_mid = (ink_top + ink_bot) * 0.5;
                let half = ((ink_bot - ink_top) * 0.5).max(total_advance_pt * 0.5);
                (center_y - ink_mid, half)
            } else {
                let half = total_advance_pt * 0.5;
                (center_y + half, half)
            };
            let mut chars = Vec::with_capacity(parts.len());
            for part in parts {
                // Parts are ordered bottom-to-top; convert offset_pt from bottom to downward Y
                let y_base = shift_y - part.offset_pt;
                chars.push(LayoutChar {
                    text: ch.to_string(),
                    font: font.family.clone(),
                    size_pt: sz,
                    x_pt: 0.0,
                    y_baseline_pt: y_base,
                    adv_pt: w,
                    glyph_id: part.glyph_id,
                    scale_x: 1.0,
                    bold: false,
                    italic: false,
                });
            }
            MathBox {
                width_pt: w,
                ascent_pt: (-center_y + half_h).max(-top_y),
                descent_pt: (center_y + half_h).max(bot_y).max(0.0),
                chars,
                rules: Vec::new(),
            }
        }
        StretchyGlyphResult::VectorFallback {
            width_pt,
            height_pt,
        } => {
            let half = height_pt * 0.5;
            let y_top = center_y - half;
            let y_bot = center_y + half;
            let lw = (sz * 0.055).clamp(0.45, 1.2);
            let rules = build_vector_delimiter_strokes(ch, width_pt, y_top, y_bot, lw);
            MathBox {
                width_pt,
                ascent_pt: (-y_top).max(0.0),
                descent_pt: y_bot.max(0.0),
                chars: Vec::new(),
                rules,
            }
        }
    }
}

/// Build scaled vector stroke approximation for delimiters when no OpenType `MATH` table is loaded.
fn build_vector_delimiter_strokes(
    ch: char,
    w: f64,
    y_top: f64,
    y_bot: f64,
    lw: f64,
) -> Vec<LayoutGraphicLine> {
    let mid_y = (y_top + y_bot) * 0.5;
    let h = (y_bot - y_top).max(2.0);
    let cap = (w * 0.55).min(h * 0.20).max(1.5);
    let mut r = Vec::new();
    let mut seg = |x0: f64, y0: f64, x1: f64, y1: f64| {
        r.push(LayoutGraphicLine {
            x0,
            y0,
            x1,
            y1,
            linewidth: lw,
        });
    };

    match ch {
        '[' | '⌈' | '⌊' => {
            let x = w * 0.30;
            seg(x, y_top, x, y_bot);
            if ch != '⌊' {
                seg(x, y_top, x + cap, y_top);
            }
            if ch != '⌈' {
                seg(x, y_bot, x + cap, y_bot);
            }
        }
        ']' | '⌉' | '⌋' => {
            let x = w * 0.70;
            seg(x, y_top, x, y_bot);
            if ch != '⌋' {
                seg(x - cap, y_top, x, y_top);
            }
            if ch != '⌉' {
                seg(x - cap, y_bot, x, y_bot);
            }
        }
        '(' => {
            let x_out = w * 0.78;
            let x_in = w * 0.28;
            seg(x_out, y_top, x_in, y_top + cap);
            seg(x_in, y_top + cap, x_in, y_bot - cap);
            seg(x_in, y_bot - cap, x_out, y_bot);
        }
        ')' => {
            let x_in = w * 0.22;
            let x_out = w * 0.72;
            seg(x_in, y_top, x_out, y_top + cap);
            seg(x_out, y_top + cap, x_out, y_bot - cap);
            seg(x_out, y_bot - cap, x_in, y_bot);
        }
        '{' => {
            let x_r = w * 0.80;
            let x_m = w * 0.48;
            let x_l = w * 0.16;
            let notch = (cap * 0.7).min(h * 0.12);
            seg(x_r, y_top, x_m, y_top + notch);
            seg(x_m, y_top + notch, x_m, mid_y - notch);
            seg(x_m, mid_y - notch, x_l, mid_y);
            seg(x_l, mid_y, x_m, mid_y + notch);
            seg(x_m, mid_y + notch, x_m, y_bot - notch);
            seg(x_m, y_bot - notch, x_r, y_bot);
        }
        '}' => {
            let x_l = w * 0.20;
            let x_m = w * 0.52;
            let x_r = w * 0.84;
            let notch = (cap * 0.7).min(h * 0.12);
            seg(x_l, y_top, x_m, y_top + notch);
            seg(x_m, y_top + notch, x_m, mid_y - notch);
            seg(x_m, mid_y - notch, x_r, mid_y);
            seg(x_r, mid_y, x_m, mid_y + notch);
            seg(x_m, mid_y + notch, x_m, y_bot - notch);
            seg(x_m, y_bot - notch, x_l, y_bot);
        }
        '‖' => {
            seg(w * 0.35, y_top, w * 0.35, y_bot);
            seg(w * 0.65, y_top, w * 0.65, y_bot);
        }
        '⟨' | '<' => {
            seg(w * 0.75, y_top, w * 0.25, mid_y);
            seg(w * 0.25, mid_y, w * 0.75, y_bot);
        }
        '⟩' | '>' => {
            seg(w * 0.25, y_top, w * 0.75, mid_y);
            seg(w * 0.75, mid_y, w * 0.25, y_bot);
        }
        _ => {
            // Vertical bar / generic fallback
            seg(w * 0.5, y_top, w * 0.5, y_bot);
        }
    }
    r
}

/// Compute tight visual ascent & descent for an OMML box so accents, overbars, limits, and
/// group braces sit closely against single-line text without floating above `winAscent`.
fn tight_box_vertical_extents(b: &MathBox, sz: f64, font: &LoadedFont) -> (f64, f64) {
    let vm = font.vertical_metrics(sz);
    let asc = if b.rules.is_empty() && b.ascent_pt <= vm.ascent_pt + 0.5 {
        let mut min_top = 0.0_f64;
        let mut any = false;
        for c in &b.chars {
            if let Some((g_top, _)) = font.glyph_vertical_bounds_pt(c.glyph_id, c.size_pt) {
                min_top = min_top.min(c.y_baseline_pt + g_top);
                any = true;
            }
        }
        if any {
            (-min_top).clamp(sz * 0.48, b.ascent_pt.max(sz * 0.48))
        } else {
            (sz * 0.74).min(b.ascent_pt.max(sz * 0.55))
        }
    } else {
        b.ascent_pt
    };
    let desc = if b.rules.is_empty() && b.descent_pt <= vm.descent_pt + 0.5 {
        let mut max_bot = 0.0_f64;
        let mut any = false;
        for c in &b.chars {
            if let Some((_, g_bot)) = font.glyph_vertical_bounds_pt(c.glyph_id, c.size_pt) {
                max_bot = max_bot.max(c.y_baseline_pt + g_bot);
                any = true;
            }
        }
        if any {
            max_bot.max(0.0)
        } else {
            b.descent_pt.min(sz * 0.22)
        }
    } else {
        b.descent_pt
    };
    (asc, desc)
}

/// Build crisp horizontal vector strokes for `m:groupChr` (overbrace, underbrace, brackets, arrows).
fn build_horizontal_group_strokes(
    ch: char,
    pos_top: bool,
    x0: f64,
    x1: f64,
    y_edge: f64,
    band_h: f64,
    lw: f64,
) -> Vec<LayoutGraphicLine> {
    let w = (x1 - x0).max(2.0);
    let mid_x = (x0 + x1) * 0.5;
    let mut r = Vec::new();
    let mut seg = |ax: f64, ay: f64, bx: f64, by: f64| {
        r.push(LayoutGraphicLine {
            x0: ax,
            y0: ay,
            x1: bx,
            y1: by,
            linewidth: lw,
        });
    };

    match ch {
        '\u{23DE}' | '{' => {
            // Overbrace: tips point down toward base (y_near), cusp points up (y_far).
            let y_near = y_edge;
            let y_mid = y_edge - band_h * 0.50;
            let y_far = y_edge - band_h;
            let notch = (band_h * 0.65).min(w * 0.16);
            seg(x0, y_near, x0 + notch, y_mid);
            seg(x0 + notch, y_mid, mid_x - notch, y_mid);
            seg(mid_x - notch, y_mid, mid_x, y_far);
            seg(mid_x, y_far, mid_x + notch, y_mid);
            seg(mid_x + notch, y_mid, x1 - notch, y_mid);
            seg(x1 - notch, y_mid, x1, y_near);
        }
        '\u{23DF}' | '}' => {
            // Underbrace: tips point up toward base (y_near), cusp points down (y_far).
            let y_near = y_edge;
            let y_mid = y_edge + band_h * 0.50;
            let y_far = y_edge + band_h;
            let notch = (band_h * 0.65).min(w * 0.16);
            seg(x0, y_near, x0 + notch, y_mid);
            seg(x0 + notch, y_mid, mid_x - notch, y_mid);
            seg(mid_x - notch, y_mid, mid_x, y_far);
            seg(mid_x, y_far, mid_x + notch, y_mid);
            seg(mid_x + notch, y_mid, x1 - notch, y_mid);
            seg(x1 - notch, y_mid, x1, y_near);
        }
        '→' | '⇀' | '\u{20D7}' => {
            let y = if pos_top {
                y_edge - band_h * 0.5
            } else {
                y_edge + band_h * 0.5
            };
            let head = (band_h * 0.65).min(w * 0.30).max(1.5);
            let barb = (band_h * 0.45).max(1.2);
            seg(x0, y, x1, y);
            seg(x1 - head, y - barb, x1, y);
            seg(x1 - head, y + barb, x1, y);
        }
        '←' | '↽' | '\u{20D6}' => {
            let y = if pos_top {
                y_edge - band_h * 0.5
            } else {
                y_edge + band_h * 0.5
            };
            let head = (band_h * 0.65).min(w * 0.30).max(1.5);
            let barb = (band_h * 0.45).max(1.2);
            seg(x0, y, x1, y);
            seg(x0 + head, y - barb, x0, y);
            seg(x0 + head, y + barb, x0, y);
        }
        '↔' | '\u{20E1}' => {
            let y = if pos_top {
                y_edge - band_h * 0.5
            } else {
                y_edge + band_h * 0.5
            };
            let head = (band_h * 0.65).min(w * 0.25).max(1.5);
            let barb = (band_h * 0.45).max(1.2);
            seg(x0, y, x1, y);
            seg(x0 + head, y - barb, x0, y);
            seg(x0 + head, y + barb, x0, y);
            seg(x1 - head, y - barb, x1, y);
            seg(x1 - head, y + barb, x1, y);
        }
        '[' | ']' | '\u{23B4}' | '\u{23B5}' => {
            let y_far = if pos_top {
                y_edge - band_h * 0.75
            } else {
                y_edge + band_h * 0.75
            };
            seg(x0, y_edge, x0, y_far);
            seg(x0, y_far, x1, y_far);
            seg(x1, y_far, x1, y_edge);
        }
        _ => {
            let y = if pos_top {
                y_edge - band_h * 0.5
            } else {
                y_edge + band_h * 0.5
            };
            seg(x0, y, x1, y);
        }
    }
    r
}

/// TeX / OOXML math atom classification for automatic operator spacing (mu spacing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MathAtomClass {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Space,
}

fn raw_math_char_class(ch: char) -> MathAtomClass {
    if ch.is_whitespace() {
        return MathAtomClass::Space;
    }
    match ch {
        '+' | '-' | '−' | '±' | '∓' | '×' | '÷' | '·' | '⋅' | '∗' | '∩' | '∪' | '∧' | '∨' | '⊕'
        | '⊗' => MathAtomClass::Bin,
        '=' | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '≡' | '∼' | '≃' | '≅' | '∝' | '∈' | '∉' | '⊂'
        | '⊃' | '⊆' | '⊇' | '→' | '←' | '↔' | '⇒' | '⇐' | '⇔' | '↦' | '⊥' | '∥' => {
            MathAtomClass::Rel
        }
        '(' | '[' | '{' | '⟨' | '⌈' | '⌊' => MathAtomClass::Open,
        ')' | ']' | '}' | '⟩' | '⌉' | '⌋' => MathAtomClass::Close,
        ',' | ';' => MathAtomClass::Punct,
        _ => MathAtomClass::Ord,
    }
}

/// Resolve TeX contextual unary/binary rule: a `Bin` operator at the beginning of a formula or
/// immediately after `Open`, `Bin`, `Rel`, `Op`, or `Punct` is unary (`Ord`), not binary.
fn resolve_math_atom_class(prev: Option<MathAtomClass>, raw: MathAtomClass) -> MathAtomClass {
    if raw == MathAtomClass::Bin {
        match prev {
            None
            | Some(
                MathAtomClass::Open
                | MathAtomClass::Bin
                | MathAtomClass::Rel
                | MathAtomClass::Op
                | MathAtomClass::Punct,
            ) => MathAtomClass::Ord,
            _ => MathAtomClass::Bin,
        }
    } else {
        raw
    }
}

/// Compute inter-atom math spacing (in points) per TeXBook Ch. 18 / Office Math rules.
/// Suppressed in `Script` / `ScriptScript` levels and whenever adjacent to explicit whitespace.
fn math_inter_atom_space_pt(
    prev: Option<MathAtomClass>,
    next: MathAtomClass,
    sz: f64,
    level: MathStyleLevel,
) -> f64 {
    if matches!(level, MathStyleLevel::Script | MathStyleLevel::ScriptScript) {
        return 0.0;
    }
    let Some(p) = prev else {
        return 0.0;
    };
    if p == MathAtomClass::Space || next == MathAtomClass::Space {
        return 0.0;
    }
    let mu = sz / 18.0;
    match (p, next) {
        (MathAtomClass::Ord | MathAtomClass::Close | MathAtomClass::Op, MathAtomClass::Bin)
        | (MathAtomClass::Bin, MathAtomClass::Ord | MathAtomClass::Open | MathAtomClass::Op) => {
            4.0 * mu
        }
        (MathAtomClass::Ord | MathAtomClass::Close | MathAtomClass::Op, MathAtomClass::Rel)
        | (MathAtomClass::Rel, MathAtomClass::Ord | MathAtomClass::Open | MathAtomClass::Op) => {
            5.0 * mu
        }
        (MathAtomClass::Punct, MathAtomClass::Ord | MathAtomClass::Open | MathAtomClass::Op) => {
            1.5 * mu
        }
        _ => 0.0,
    }
}

/// Lay out a math run with contextual operator spacing starting after `prev_class`,
/// returning `(leading_gap_pt, box, trailing_class)`.
fn layout_math_run_with_prev(
    text: &str,
    mut prev: Option<MathAtomClass>,
    sz: f64,
    level: MathStyleLevel,
    font: &LoadedFont,
) -> (f64, MathBox, Option<MathAtomClass>) {
    let mut leading_gap = 0.0;
    let mut x = 0.0;
    let mut chars = Vec::new();
    let mut is_first = true;
    for ch in text.chars() {
        let cls = resolve_math_atom_class(prev, raw_math_char_class(ch));
        let gap = math_inter_atom_space_pt(prev, cls, sz, level);
        if is_first {
            leading_gap = gap;
            is_first = false;
        } else {
            x += gap;
        }
        let (gid, adv) = font.glyph_advance_pt(ch, sz);
        chars.push(LayoutChar {
            text: ch.to_string(),
            font: font.family.clone(),
            size_pt: sz,
            x_pt: x,
            y_baseline_pt: 0.0,
            adv_pt: adv,
            glyph_id: gid,
            scale_x: 1.0,
            bold: false,
            italic: false,
        });
        x += adv;
        prev = Some(cls);
    }
    let vm = font.vertical_metrics(sz);
    (
        leading_gap,
        MathBox {
            width_pt: x,
            ascent_pt: vm.ascent_pt,
            descent_pt: vm.descent_pt,
            chars,
            rules: Vec::new(),
        },
        prev,
    )
}

pub fn layout_omml(
    node: &OmmlNode,
    base_size_pt: f64,
    level: MathStyleLevel,
    fonts: &mut FontManager,
) -> MathBox {
    let font = fonts.resolve("Cambria Math", false, false, false);
    let (axis_ratio, s1, s2) = font.math_constants();
    let scale = match level {
        MathStyleLevel::Display | MathStyleLevel::Text => 1.0,
        MathStyleLevel::Script => s1,
        MathStyleLevel::ScriptScript => s2,
    };
    let sz = base_size_pt * scale;
    let axis = axis_ratio * base_size_pt;

    match node {
        OmmlNode::Run(text) => {
            let (_, mb, _) = layout_math_run_with_prev(text, None, sz, level, &font);
            mb
        }
        OmmlNode::Row(items) => {
            let mut x = 0.0;
            let mut asc: f64 = 0.0;
            let mut desc: f64 = 0.0;
            let mut chars = Vec::new();
            let mut rules = Vec::new();
            let mut prev_cls: Option<MathAtomClass> = None;
            for item in items {
                let (lead_gap, b, next_prev) = match item {
                    OmmlNode::Run(text) => {
                        if text.is_empty() {
                            continue;
                        }
                        layout_math_run_with_prev(text, prev_cls, sz, level, &font)
                    }
                    _ => {
                        let item_cls = match item {
                            OmmlNode::Nary { .. } => MathAtomClass::Op,
                            _ => MathAtomClass::Ord,
                        };
                        let gap = math_inter_atom_space_pt(prev_cls, item_cls, sz, level);
                        let mb = layout_omml(item, base_size_pt, level, fonts);
                        (gap, mb, Some(item_cls))
                    }
                };
                x += lead_gap;
                for mut c in b.chars {
                    c.x_pt += x;
                    chars.push(c);
                }
                for mut r in b.rules {
                    r.x0 += x;
                    r.x1 += x;
                    rules.push(r);
                }
                x += b.width_pt;
                asc = asc.max(b.ascent_pt);
                desc = desc.max(b.descent_pt);
                prev_cls = next_prev;
            }
            MathBox {
                width_pt: x,
                ascent_pt: asc,
                descent_pt: desc,
                chars,
                rules,
            }
        }
        OmmlNode::Frac { num, den } => {
            let child_lvl = if level == MathStyleLevel::Display {
                MathStyleLevel::Text
            } else {
                MathStyleLevel::Script
            };
            let child_scale = match child_lvl {
                MathStyleLevel::Display | MathStyleLevel::Text => 1.0,
                MathStyleLevel::Script => s1,
                MathStyleLevel::ScriptScript => s2,
            };
            let child_sz = base_size_pt * child_scale;
            let nb = layout_omml(num, base_size_pt, child_lvl, fonts);
            let db = layout_omml(den, base_size_pt, child_lvl, fonts);
            let w = nb.width_pt.max(db.width_pt) + 1.5;
            let rule_y = -axis;
            let gap = if level == MathStyleLevel::Display {
                1.6
            } else {
                (base_size_pt * 0.055).clamp(1.0, 1.8)
            };
            // Tight ink-aware placement for inline fractions (avoid inflating gap with
            // Cambria Math's generous winAscent/winDescent when num/den are plain text runs).
            let num_ink_desc = if nb.rules.is_empty() {
                let mut max_bot = 0.0_f64;
                let mut any = false;
                for c in &nb.chars {
                    if let Some((_, g_bot)) = font.glyph_vertical_bounds_pt(c.glyph_id, c.size_pt) {
                        max_bot = max_bot.max(c.y_baseline_pt + g_bot);
                        any = true;
                    }
                }
                if any {
                    max_bot.max(0.0)
                } else {
                    nb.descent_pt.min(child_sz * 0.22)
                }
            } else {
                nb.descent_pt
            };
            let num_ink_asc = if nb.rules.is_empty() {
                let mut min_top = 0.0_f64;
                let mut any = false;
                for c in &nb.chars {
                    if let Some((g_top, _)) = font.glyph_vertical_bounds_pt(c.glyph_id, c.size_pt) {
                        min_top = min_top.min(c.y_baseline_pt + g_top);
                        any = true;
                    }
                }
                if any {
                    (-min_top).max(child_sz * 0.55)
                } else {
                    nb.ascent_pt
                }
            } else {
                nb.ascent_pt
            };
            let den_ink_asc = if db.rules.is_empty() {
                let mut min_top = 0.0_f64;
                let mut any = false;
                for c in &db.chars {
                    if let Some((g_top, _)) = font.glyph_vertical_bounds_pt(c.glyph_id, c.size_pt) {
                        min_top = min_top.min(c.y_baseline_pt + g_top);
                        any = true;
                    }
                }
                if any {
                    (-min_top).max(child_sz * 0.45)
                } else {
                    db.ascent_pt.min(child_sz * 0.72)
                }
            } else {
                db.ascent_pt
            };
            let den_ink_desc = if db.rules.is_empty() {
                let mut max_bot = 0.0_f64;
                let mut any = false;
                for c in &db.chars {
                    if let Some((_, g_bot)) = font.glyph_vertical_bounds_pt(c.glyph_id, c.size_pt) {
                        max_bot = max_bot.max(c.y_baseline_pt + g_bot);
                        any = true;
                    }
                }
                if any { max_bot.max(0.0) } else { db.descent_pt }
            } else {
                db.descent_pt
            };

            let num_dy = rule_y - gap - num_ink_desc;
            let den_dy = rule_y + gap + den_ink_asc;
            let num_dx = (w - nb.width_pt) * 0.5;
            let den_dx = (w - db.width_pt) * 0.5;

            let mut chars = Vec::new();
            let mut rules = vec![LayoutGraphicLine {
                x0: 0.0,
                y0: rule_y,
                x1: w,
                y1: rule_y,
                linewidth: (0.05 * base_size_pt).max(0.45),
            }];
            for mut c in nb.chars {
                c.x_pt += num_dx;
                c.y_baseline_pt += num_dy;
                chars.push(c);
            }
            for mut r in nb.rules {
                r.x0 += num_dx;
                r.x1 += num_dx;
                r.y0 += num_dy;
                r.y1 += num_dy;
                rules.push(r);
            }
            for mut c in db.chars {
                c.x_pt += den_dx;
                c.y_baseline_pt += den_dy;
                chars.push(c);
            }
            for mut r in db.rules {
                r.x0 += den_dx;
                r.x1 += den_dx;
                r.y0 += den_dy;
                r.y1 += den_dy;
                rules.push(r);
            }
            MathBox {
                width_pt: w,
                ascent_pt: (-num_dy + num_ink_asc).max(axis + 2.0),
                descent_pt: (den_dy + den_ink_desc).max(2.0),
                chars,
                rules,
            }
        }
        OmmlNode::Sup { base, sup } => {
            let b = layout_omml(base, base_size_pt, level, fonts);
            let s = layout_omml(sup, base_size_pt, MathStyleLevel::Script, fonts);
            let dy = -0.38 * sz;
            let mut chars = b.chars;
            for mut c in s.chars {
                c.x_pt += b.width_pt;
                c.y_baseline_pt += dy;
                chars.push(c);
            }
            let mut rules = b.rules;
            for mut r in s.rules {
                r.x0 += b.width_pt;
                r.x1 += b.width_pt;
                r.y0 += dy;
                r.y1 += dy;
                rules.push(r);
            }
            MathBox {
                width_pt: b.width_pt + s.width_pt,
                ascent_pt: b.ascent_pt.max(-dy + s.ascent_pt),
                descent_pt: b.descent_pt,
                chars,
                rules,
            }
        }
        OmmlNode::Sub { base, sub } => {
            let b = layout_omml(base, base_size_pt, level, fonts);
            let s = layout_omml(sub, base_size_pt, MathStyleLevel::Script, fonts);
            let dy = 0.22 * sz;
            let mut chars = b.chars;
            for mut c in s.chars {
                c.x_pt += b.width_pt;
                c.y_baseline_pt += dy;
                chars.push(c);
            }
            let mut rules = b.rules;
            for mut r in s.rules {
                r.x0 += b.width_pt;
                r.x1 += b.width_pt;
                r.y0 += dy;
                r.y1 += dy;
                rules.push(r);
            }
            MathBox {
                width_pt: b.width_pt + s.width_pt,
                ascent_pt: b.ascent_pt,
                descent_pt: b.descent_pt.max(dy + s.descent_pt),
                chars,
                rules,
            }
        }
        OmmlNode::Rad { deg, base } => {
            let b = layout_omml(base, base_size_pt, level, fonts);
            let deg_b = deg
                .as_ref()
                .map(|d| layout_omml(d, base_size_pt, MathStyleLevel::ScriptScript, fonts));
            let deg_w = deg_b.as_ref().map(|d| d.width_pt).unwrap_or(0.0);
            let vm = font.vertical_metrics(sz);
            // For single-line text bases (e.g. √2), cap the vinculum just above digit/letter cap
            // height rather than floating above Cambria Math's generous winAscent; for tall bases
            // (e.g. √(x/y)), clear the full base ascent.
            let visual_ascent = if b.ascent_pt <= vm.ascent_pt + 0.5 {
                (sz * 0.80).min(b.ascent_pt)
            } else {
                b.ascent_pt
            };
            let top_y = -(visual_ascent + 1.2);
            let bot_y = b.descent_pt;
            let target_h = (bot_y - top_y).max(sz);
            let lw = (0.05 * base_size_pt).max(0.5);

            let mut chars = Vec::new();
            let mut rules = Vec::new();
            if let Some(db) = deg_b {
                for mut c in db.chars {
                    c.y_baseline_pt -= visual_ascent * 0.55;
                    chars.push(c);
                }
            }

            let mut bar_y = top_y;
            let rad_sym_w = match resolve_vertical_stretchy(&font, '√', sz, target_h) {
                StretchyGlyphResult::Variant {
                    glyph_id,
                    hor_advance_pt,
                    ..
                } => {
                    let w = hor_advance_pt.max(sz * 0.6);
                    let y_base = if let Some((g_top, _g_bot)) =
                        font.glyph_vertical_bounds_pt(glyph_id, sz)
                    {
                        bar_y = top_y + lw * 0.5;
                        top_y - g_top
                    } else {
                        bot_y * 0.35
                    };
                    chars.push(LayoutChar {
                        text: "√".to_string(),
                        font: font.family.clone(),
                        size_pt: sz,
                        x_pt: deg_w,
                        y_baseline_pt: y_base,
                        adv_pt: w,
                        glyph_id,
                        scale_x: 1.0,
                        bold: false,
                        italic: false,
                    });
                    w
                }
                StretchyGlyphResult::Assembly {
                    parts,
                    hor_advance_pt,
                    ..
                } => {
                    let w = hor_advance_pt.max(sz * 0.6);
                    let mut ink_top = f64::INFINITY;
                    for part in &parts {
                        if let Some((g_top, _)) = font.glyph_vertical_bounds_pt(part.glyph_id, sz) {
                            ink_top = ink_top.min(-part.offset_pt + g_top);
                        }
                    }
                    let shift_y = if ink_top.is_finite() {
                        bar_y = top_y + lw * 0.5;
                        top_y - ink_top
                    } else {
                        bot_y
                    };
                    for part in parts {
                        chars.push(LayoutChar {
                            text: "√".to_string(),
                            font: font.family.clone(),
                            size_pt: sz,
                            x_pt: deg_w,
                            y_baseline_pt: shift_y - part.offset_pt,
                            adv_pt: w,
                            glyph_id: part.glyph_id,
                            scale_x: 1.0,
                            bold: false,
                            italic: false,
                        });
                    }
                    w
                }
                StretchyGlyphResult::VectorFallback { .. } => {
                    let w = (sz * 0.65).max(6.0);
                    let x0 = deg_w;
                    let mid_y = (top_y + bot_y) * 0.5;
                    // Draw crisp radical checkmark connecting up to vinculum at (x0 + w, top_y)
                    rules.push(LayoutGraphicLine {
                        x0: x0 + w * 0.05,
                        y0: mid_y + (bot_y - mid_y) * 0.2,
                        x1: x0 + w * 0.25,
                        y1: mid_y,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x0 + w * 0.25,
                        y0: mid_y,
                        x1: x0 + w * 0.52,
                        y1: bot_y,
                        linewidth: lw * 1.3,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x0 + w * 0.52,
                        y0: bot_y,
                        x1: x0 + w,
                        y1: top_y,
                        linewidth: lw,
                    });
                    w
                }
            };

            let rad_w = deg_w + rad_sym_w;
            for mut c in b.chars {
                c.x_pt += rad_w;
                chars.push(c);
            }
            for mut r in b.rules {
                r.x0 += rad_w;
                r.x1 += rad_w;
                rules.push(r);
            }
            // Horizontal vinculum bar joined seamlessly to the top-right tip of `√`
            rules.push(LayoutGraphicLine {
                x0: (rad_w - lw * 0.75).max(deg_w),
                y0: bar_y,
                x1: rad_w + b.width_pt + 0.8,
                y1: bar_y,
                linewidth: lw,
            });
            MathBox {
                width_pt: rad_w + b.width_pt + 0.8,
                ascent_pt: (-top_y + lw).max(b.ascent_pt),
                descent_pt: b.descent_pt,
                chars,
                rules,
            }
        }
        OmmlNode::Nary { op, sub, sup, base } => {
            let base_b = layout_omml(base, base_size_pt, level, fonts);
            let target_h = if level == MathStyleLevel::Display {
                (base_b.ascent_pt + base_b.descent_pt).max(sz * 1.8)
            } else {
                sz * 1.35
            };
            let op_b = if let Some(ch) = op.chars().next() {
                match resolve_vertical_stretchy(&font, ch, sz, target_h) {
                    StretchyGlyphResult::Variant {
                        glyph_id,
                        advance_pt,
                        hor_advance_pt,
                    } => {
                        let half = advance_pt * 0.5;
                        let w = hor_advance_pt.max(sz * 0.7);
                        MathBox {
                            width_pt: w,
                            ascent_pt: (axis + half).max(sz),
                            descent_pt: (half - axis).max(0.0),
                            chars: vec![LayoutChar {
                                text: ch.to_string(),
                                font: font.family.clone(),
                                size_pt: sz,
                                x_pt: 0.0,
                                y_baseline_pt: -axis + half * 0.6,
                                adv_pt: w,
                                glyph_id,
                                scale_x: 1.0,
                                bold: false,
                                italic: false,
                            }],
                            rules: Vec::new(),
                        }
                    }
                    StretchyGlyphResult::Assembly {
                        parts,
                        total_advance_pt,
                        hor_advance_pt,
                    } => {
                        let half = total_advance_pt * 0.5;
                        let bot_y = -axis + half;
                        let w = hor_advance_pt.max(sz * 0.7);
                        let chars = parts
                            .into_iter()
                            .map(|p| LayoutChar {
                                text: ch.to_string(),
                                font: font.family.clone(),
                                size_pt: sz,
                                x_pt: 0.0,
                                y_baseline_pt: bot_y - p.offset_pt,
                                adv_pt: w,
                                glyph_id: p.glyph_id,
                                scale_x: 1.0,
                                bold: false,
                                italic: false,
                            })
                            .collect();
                        MathBox {
                            width_pt: w,
                            ascent_pt: (axis + half).max(sz),
                            descent_pt: bot_y.max(0.0),
                            chars,
                            rules: Vec::new(),
                        }
                    }
                    StretchyGlyphResult::VectorFallback { .. } => layout_omml(
                        &OmmlNode::Run(op.clone()),
                        sz * 1.4,
                        MathStyleLevel::Text,
                        fonts,
                    ),
                }
            } else {
                layout_omml(
                    &OmmlNode::Run(op.clone()),
                    sz * 1.4,
                    MathStyleLevel::Text,
                    fonts,
                )
            };

            let mut chars = op_b.chars;
            let mut rules = op_b.rules;
            let mut asc = op_b.ascent_pt.max(base_b.ascent_pt);
            let mut desc = op_b.descent_pt.max(base_b.descent_pt);
            let mut limit_w = op_b.width_pt;
            if let Some(sb) = sup {
                let b = layout_omml(sb, base_size_pt, MathStyleLevel::Script, fonts);
                let dy = -(op_b.ascent_pt + 1.0);
                for mut c in b.chars {
                    c.y_baseline_pt += dy;
                    chars.push(c);
                }
                limit_w = limit_w.max(b.width_pt);
                asc = asc.max(-dy + b.ascent_pt);
            }
            if let Some(sb) = sub {
                let b = layout_omml(sb, base_size_pt, MathStyleLevel::Script, fonts);
                let dy = op_b.descent_pt + b.ascent_pt;
                for mut c in b.chars {
                    c.y_baseline_pt += dy;
                    chars.push(c);
                }
                limit_w = limit_w.max(b.width_pt);
                desc = desc.max(dy + b.descent_pt);
            }
            let x_off = limit_w + 2.0;
            for mut c in base_b.chars {
                c.x_pt += x_off;
                chars.push(c);
            }
            for mut r in base_b.rules {
                r.x0 += x_off;
                r.x1 += x_off;
                rules.push(r);
            }
            MathBox {
                width_pt: x_off + base_b.width_pt,
                ascent_pt: asc,
                descent_pt: desc,
                chars,
                rules,
            }
        }
        OmmlNode::Delim { beg, end, inner } => {
            let ib = layout_omml(inner, base_size_pt, level, fonts);
            let top_y = -ib.ascent_pt;
            let bot_y = ib.descent_pt;
            let b1 = layout_vertical_delimiter(beg, sz, top_y, bot_y, axis, &font);
            let b2 = layout_vertical_delimiter(end, sz, top_y, bot_y, axis, &font);

            let mut chars = b1.chars;
            let mut rules = b1.rules;
            for mut c in ib.chars {
                c.x_pt += b1.width_pt;
                chars.push(c);
            }
            for mut r in ib.rules {
                r.x0 += b1.width_pt;
                r.x1 += b1.width_pt;
                rules.push(r);
            }
            let right_x = b1.width_pt + ib.width_pt;
            for mut c in b2.chars {
                c.x_pt += right_x;
                chars.push(c);
            }
            for mut r in b2.rules {
                r.x0 += right_x;
                r.x1 += right_x;
                rules.push(r);
            }
            MathBox {
                width_pt: right_x + b2.width_pt,
                ascent_pt: ib.ascent_pt.max(b1.ascent_pt).max(b2.ascent_pt),
                descent_pt: ib.descent_pt.max(b1.descent_pt).max(b2.descent_pt),
                chars,
                rules,
            }
        }
        OmmlNode::Matrix { rows, col_aligns } => {
            let vm = font.vertical_metrics(sz);
            let base_row_asc = sz * 0.76;
            let base_row_desc = sz * 0.30;
            let col_gap = sz * 0.6;

            // Two-pass layout: measure each column's max width and each row's actual ascent/descent
            // (preserving compact 1.06x pitch for ordinary text rows while expanding rows that
            // contain tall fractions/radicals so adjacent rows never collide).
            let mut laid_rows: Vec<Vec<MathBox>> = Vec::with_capacity(rows.len());
            let mut col_widths: Vec<f64> = Vec::new();
            let mut row_ascs: Vec<f64> = Vec::with_capacity(rows.len());
            let mut row_descs: Vec<f64> = Vec::with_capacity(rows.len());
            for row in rows {
                let mut laid_row = Vec::with_capacity(row.len());
                let mut max_cell_asc = 0.0_f64;
                let mut max_cell_desc = 0.0_f64;
                for (c_idx, cell) in row.iter().enumerate() {
                    let cb = layout_omml(cell, base_size_pt, level, fonts);
                    if c_idx >= col_widths.len() {
                        col_widths.push(cb.width_pt);
                    } else {
                        col_widths[c_idx] = col_widths[c_idx].max(cb.width_pt);
                    }
                    max_cell_asc = max_cell_asc.max(cb.ascent_pt);
                    max_cell_desc = max_cell_desc.max(cb.descent_pt);
                    laid_row.push(cb);
                }
                let extra_asc = (max_cell_asc - vm.ascent_pt).max(0.0);
                let extra_desc = (max_cell_desc - vm.descent_pt).max(0.0);
                row_ascs.push(base_row_asc + extra_asc);
                row_descs.push(base_row_desc + extra_desc);
                laid_rows.push(laid_row);
            }

            let total_h: f64 = row_ascs
                .iter()
                .zip(row_descs.iter())
                .map(|(a, d)| a + d)
                .sum::<f64>()
                .max(base_row_asc + base_row_desc);

            let mut col_x: Vec<f64> = Vec::with_capacity(col_widths.len());
            let mut total_w = 0.0;
            for (c_idx, &cw) in col_widths.iter().enumerate() {
                if c_idx > 0 {
                    total_w += col_gap;
                }
                col_x.push(total_w);
                total_w += cw;
            }

            let mut chars = Vec::new();
            let mut rules = Vec::new();
            let mut cur_y = -axis - total_h * 0.5;
            for (r_idx, row) in laid_rows.into_iter().enumerate() {
                let r_asc = row_ascs.get(r_idx).copied().unwrap_or(base_row_asc);
                let r_desc = row_descs.get(r_idx).copied().unwrap_or(base_row_desc);
                let y = cur_y + r_asc;
                cur_y += r_asc + r_desc;
                for (c_idx, cb) in row.into_iter().enumerate() {
                    let cw = col_widths.get(c_idx).copied().unwrap_or(cb.width_pt);
                    let align = col_aligns
                        .get(c_idx)
                        .copied()
                        .unwrap_or(MathColAlign::Center);
                    let align_dx = match align {
                        MathColAlign::Left => 0.0,
                        MathColAlign::Center => (cw - cb.width_pt) * 0.5,
                        MathColAlign::Right => cw - cb.width_pt,
                    };
                    let cx = col_x.get(c_idx).copied().unwrap_or(0.0) + align_dx;
                    for mut c in cb.chars {
                        c.x_pt += cx;
                        c.y_baseline_pt += y;
                        chars.push(c);
                    }
                    for mut r in cb.rules {
                        r.x0 += cx;
                        r.x1 += cx;
                        r.y0 += y;
                        r.y1 += y;
                        rules.push(r);
                    }
                }
            }
            MathBox {
                width_pt: total_w,
                ascent_pt: total_h * 0.5 + axis,
                descent_pt: (total_h * 0.5 - axis).max(0.0),
                chars,
                rules,
            }
        }
        OmmlNode::Acc { chr, base } => {
            let b = layout_omml(base, base_size_pt, level, fonts);
            let (vis_asc, _) = tight_box_vertical_extents(&b, sz, &font);
            let gap = (sz * 0.12).clamp(1.0, 2.5);
            let lw = (0.05 * base_size_pt).clamp(0.45, 1.4);
            let w = b.width_pt.max(sz * 0.45);
            let base_dx = (w - b.width_pt) * 0.5;
            let mut chars = b.chars;
            for c in &mut chars {
                c.x_pt += base_dx;
            }
            let mut rules = b.rules;
            for r in &mut rules {
                r.x0 += base_dx;
                r.x1 += base_dx;
            }

            let acc_ch = chr.chars().next().unwrap_or('\u{0302}');
            let acc_h = (sz * 0.24).clamp(2.0, 5.0);
            let y_bot = -(vis_asc + gap);
            let y_top = y_bot - acc_h;
            let y_mid = (y_top + y_bot) * 0.5;
            let pad_x = (w * 0.04).min(1.0);
            let x0 = pad_x;
            let x1 = (w - pad_x).max(x0 + 2.0);
            let cx = (x0 + x1) * 0.5;

            let mut final_asc = b.ascent_pt.max(-y_top + lw);
            match acc_ch {
                '\u{20D7}' | '→' | '⇀' => {
                    let head = (acc_h * 0.95).min((x1 - x0) * 0.40).max(1.6);
                    let barb = (acc_h * 0.55).max(1.2);
                    rules.push(LayoutGraphicLine {
                        x0,
                        y0: y_mid,
                        x1,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x1 - head,
                        y0: y_mid - barb,
                        x1,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x1 - head,
                        y0: y_mid + barb,
                        x1,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    final_asc = final_asc.max(-(y_mid - barb) + lw);
                }
                '\u{20D6}' | '←' | '↽' => {
                    let head = (acc_h * 0.95).min((x1 - x0) * 0.40).max(1.6);
                    let barb = (acc_h * 0.55).max(1.2);
                    rules.push(LayoutGraphicLine {
                        x0,
                        y0: y_mid,
                        x1,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x0 + head,
                        y0: y_mid - barb,
                        x1: x0,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x0 + head,
                        y0: y_mid + barb,
                        x1: x0,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    final_asc = final_asc.max(-(y_mid - barb) + lw);
                }
                '\u{20E1}' | '↔' => {
                    let head = (acc_h * 0.90).min((x1 - x0) * 0.30).max(1.4);
                    let barb = (acc_h * 0.55).max(1.2);
                    rules.push(LayoutGraphicLine {
                        x0,
                        y0: y_mid,
                        x1,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x0 + head,
                        y0: y_mid - barb,
                        x1: x0,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x0 + head,
                        y0: y_mid + barb,
                        x1: x0,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x1 - head,
                        y0: y_mid - barb,
                        x1,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: x1 - head,
                        y0: y_mid + barb,
                        x1,
                        y1: y_mid,
                        linewidth: lw,
                    });
                    final_asc = final_asc.max(-(y_mid - barb) + lw);
                }
                '\u{0304}' | '\u{0305}' | '¯' | '‾' => {
                    rules.push(LayoutGraphicLine {
                        x0,
                        y0: y_bot,
                        x1,
                        y1: y_bot,
                        linewidth: lw,
                    });
                    final_asc = b.ascent_pt.max(-y_bot + lw);
                }
                '\u{0302}' | '^' => {
                    rules.push(LayoutGraphicLine {
                        x0,
                        y0: y_bot,
                        x1: cx,
                        y1: y_top,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: cx,
                        y0: y_top,
                        x1,
                        y1: y_bot,
                        linewidth: lw,
                    });
                }
                '\u{030C}' | 'ˇ' => {
                    rules.push(LayoutGraphicLine {
                        x0,
                        y0: y_top,
                        x1: cx,
                        y1: y_bot,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: cx,
                        y0: y_bot,
                        x1,
                        y1: y_top,
                        linewidth: lw,
                    });
                }
                '\u{0303}' | '~' => {
                    let span = x1 - x0;
                    let p1x = x0 + span * 0.33;
                    let p2x = x0 + span * 0.67;
                    rules.push(LayoutGraphicLine {
                        x0,
                        y0: y_bot,
                        x1: p1x,
                        y1: y_top,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: p1x,
                        y0: y_top,
                        x1: p2x,
                        y1: y_bot,
                        linewidth: lw,
                    });
                    rules.push(LayoutGraphicLine {
                        x0: p2x,
                        y0: y_bot,
                        x1,
                        y1: y_top,
                        linewidth: lw,
                    });
                }
                other => {
                    let display_ch = match other {
                        '\u{0307}' => '˙',
                        '\u{0308}' => '¨',
                        '\u{0301}' => '´',
                        '\u{0300}' => '`',
                        '\u{030A}' => '˚',
                        c => c,
                    };
                    let (gid, adv) = font.glyph_advance_pt(display_ch, sz * 0.85);
                    chars.push(LayoutChar {
                        text: display_ch.to_string(),
                        font: font.family.clone(),
                        size_pt: sz * 0.85,
                        x_pt: (w - adv) * 0.5,
                        y_baseline_pt: y_bot,
                        adv_pt: adv,
                        glyph_id: gid,
                        scale_x: 1.0,
                        bold: false,
                        italic: false,
                    });
                    final_asc = b.ascent_pt.max(-y_bot + sz * 0.35);
                }
            }

            MathBox {
                width_pt: w,
                ascent_pt: final_asc,
                descent_pt: b.descent_pt,
                chars,
                rules,
            }
        }
        OmmlNode::Bar { top, base } => {
            let b = layout_omml(base, base_size_pt, level, fonts);
            let (vis_asc, vis_desc) = tight_box_vertical_extents(&b, sz, &font);
            let gap = (sz * 0.14).clamp(1.2, 2.8);
            let lw = (0.055 * base_size_pt).clamp(0.5, 1.5);
            let w = b.width_pt.max(sz * 0.3);
            let mut rules = b.rules;
            let (asc, desc) = if *top {
                let y = -(vis_asc + gap);
                rules.push(LayoutGraphicLine {
                    x0: 0.0,
                    y0: y,
                    x1: w,
                    y1: y,
                    linewidth: lw,
                });
                (b.ascent_pt.max(-y + lw), b.descent_pt)
            } else {
                let y = vis_desc + gap;
                rules.push(LayoutGraphicLine {
                    x0: 0.0,
                    y0: y,
                    x1: w,
                    y1: y,
                    linewidth: lw,
                });
                (b.ascent_pt, b.descent_pt.max(y + lw))
            };
            MathBox {
                width_pt: w,
                ascent_pt: asc,
                descent_pt: desc,
                chars: b.chars,
                rules,
            }
        }
        OmmlNode::Func { name, arg } => {
            let nb = layout_omml(name, base_size_pt, level, fonts);
            let ab = layout_omml(arg, base_size_pt, level, fonts);
            let thin_gap = if nb.width_pt > 0.0 && ab.width_pt > 0.0 {
                if matches!(level, MathStyleLevel::Script | MathStyleLevel::ScriptScript) {
                    0.0
                } else {
                    (sz / 6.0).max(1.2) // 3mu thin operator space
                }
            } else {
                0.0
            };
            let arg_x = nb.width_pt + thin_gap;
            let mut chars = nb.chars;
            let mut rules = nb.rules;
            for mut c in ab.chars {
                c.x_pt += arg_x;
                chars.push(c);
            }
            for mut r in ab.rules {
                r.x0 += arg_x;
                r.x1 += arg_x;
                rules.push(r);
            }
            MathBox {
                width_pt: arg_x + ab.width_pt,
                ascent_pt: nb.ascent_pt.max(ab.ascent_pt),
                descent_pt: nb.descent_pt.max(ab.descent_pt),
                chars,
                rules,
            }
        }
        OmmlNode::Lim {
            is_upper,
            base,
            lim,
        } => {
            let bb = layout_omml(base, base_size_pt, level, fonts);
            let lb = layout_omml(lim, base_size_pt, MathStyleLevel::Script, fonts);
            let lim_sz = base_size_pt * s1;
            let (base_asc, base_desc) = tight_box_vertical_extents(&bb, sz, &font);
            let (lim_asc, lim_desc) = tight_box_vertical_extents(&lb, lim_sz, &font);
            let gap = (sz * 0.14).clamp(1.2, 2.8);
            let w = bb.width_pt.max(lb.width_pt);
            let base_dx = (w - bb.width_pt) * 0.5;
            let lim_dx = (w - lb.width_pt) * 0.5;

            let mut chars = Vec::with_capacity(bb.chars.len() + lb.chars.len());
            let mut rules = Vec::with_capacity(bb.rules.len() + lb.rules.len());
            for mut c in bb.chars {
                c.x_pt += base_dx;
                chars.push(c);
            }
            for mut r in bb.rules {
                r.x0 += base_dx;
                r.x1 += base_dx;
                rules.push(r);
            }

            let (dy, asc, desc) = if *is_upper {
                let dy = -(base_asc + gap + lim_desc);
                (dy, bb.ascent_pt.max(-dy + lim_asc), bb.descent_pt)
            } else {
                let dy = base_desc + gap + lim_asc;
                (dy, bb.ascent_pt, bb.descent_pt.max(dy + lim_desc))
            };
            for mut c in lb.chars {
                c.x_pt += lim_dx;
                c.y_baseline_pt += dy;
                chars.push(c);
            }
            for mut r in lb.rules {
                r.x0 += lim_dx;
                r.x1 += lim_dx;
                r.y0 += dy;
                r.y1 += dy;
                rules.push(r);
            }
            MathBox {
                width_pt: w,
                ascent_pt: asc,
                descent_pt: desc,
                chars,
                rules,
            }
        }
        OmmlNode::PreSubSup { sub, sup, base } => {
            let bb = layout_omml(base, base_size_pt, level, fonts);
            let sub_b = sub
                .as_ref()
                .map(|s| layout_omml(s, base_size_pt, MathStyleLevel::Script, fonts));
            let sup_b = sup
                .as_ref()
                .map(|s| layout_omml(s, base_size_pt, MathStyleLevel::Script, fonts));

            let sub_w = sub_b.as_ref().map_or(0.0, |b| b.width_pt);
            let sup_w = sup_b.as_ref().map_or(0.0, |b| b.width_pt);
            let script_w = sub_w.max(sup_w);
            let gap = if script_w > 0.0 {
                (sz * 0.04).clamp(0.4, 1.2)
            } else {
                0.0
            };

            let mut chars = Vec::new();
            let mut rules = Vec::new();
            let mut asc = bb.ascent_pt;
            let mut desc = bb.descent_pt;

            if let Some(sb) = sup_b {
                let dx = script_w - sb.width_pt; // Right-aligned flush against base (e.g. ^{14}_{6}C)
                let dy = -0.38 * sz;
                for mut c in sb.chars {
                    c.x_pt += dx;
                    c.y_baseline_pt += dy;
                    chars.push(c);
                }
                for mut r in sb.rules {
                    r.x0 += dx;
                    r.x1 += dx;
                    r.y0 += dy;
                    r.y1 += dy;
                    rules.push(r);
                }
                asc = asc.max(-dy + sb.ascent_pt);
            }
            if let Some(sb) = sub_b {
                let dx = script_w - sb.width_pt;
                let dy = 0.22 * sz;
                for mut c in sb.chars {
                    c.x_pt += dx;
                    c.y_baseline_pt += dy;
                    chars.push(c);
                }
                for mut r in sb.rules {
                    r.x0 += dx;
                    r.x1 += dx;
                    r.y0 += dy;
                    r.y1 += dy;
                    rules.push(r);
                }
                desc = desc.max(dy + sb.descent_pt);
            }

            let base_x = script_w + gap;
            for mut c in bb.chars {
                c.x_pt += base_x;
                chars.push(c);
            }
            for mut r in bb.rules {
                r.x0 += base_x;
                r.x1 += base_x;
                rules.push(r);
            }

            MathBox {
                width_pt: base_x + bb.width_pt,
                ascent_pt: asc,
                descent_pt: desc,
                chars,
                rules,
            }
        }
        OmmlNode::GroupChr { chr, pos_top, base } => {
            let b = layout_omml(base, base_size_pt, level, fonts);
            let (vis_asc, vis_desc) = tight_box_vertical_extents(&b, sz, &font);
            let gap = (sz * 0.12).clamp(1.0, 2.5);
            let band_h = (sz * 0.34).clamp(3.0, 8.0);
            let lw = (0.05 * base_size_pt).clamp(0.45, 1.4);
            let w = b.width_pt.max(sz * 0.8);
            let base_dx = (w - b.width_pt) * 0.5;
            let mut chars = b.chars;
            for c in &mut chars {
                c.x_pt += base_dx;
            }
            let mut rules = b.rules;
            for r in &mut rules {
                r.x0 += base_dx;
                r.x1 += base_dx;
            }

            let default_ch = if *pos_top { '\u{23DE}' } else { '\u{23DF}' };
            let ch = chr.chars().next().unwrap_or(default_ch);
            let y_edge = if *pos_top {
                -(vis_asc + gap)
            } else {
                vis_desc + gap
            };
            rules.extend(build_horizontal_group_strokes(
                ch, *pos_top, 0.0, w, y_edge, band_h, lw,
            ));

            let (asc, desc) = if *pos_top {
                (b.ascent_pt.max(-y_edge + band_h + lw), b.descent_pt)
            } else {
                (b.ascent_pt, b.descent_pt.max(y_edge + band_h + lw))
            };
            MathBox {
                width_pt: w,
                ascent_pt: asc,
                descent_pt: desc,
                chars,
                rules,
            }
        }
        OmmlNode::BorderBox {
            base,
            hide_top,
            hide_bot,
            hide_left,
            hide_right,
        } => {
            let b = layout_omml(base, base_size_pt, level, fonts);
            let (vis_asc, vis_desc) = tight_box_vertical_extents(&b, sz, &font);
            let pad_x = (sz * 0.18).clamp(1.5, 4.0);
            let pad_y = (sz * 0.16).clamp(1.5, 4.0);
            let lw = (0.055 * base_size_pt).clamp(0.5, 1.5);
            let total_w = b.width_pt + 2.0 * pad_x;
            let y_top = -(vis_asc.max(b.ascent_pt) + pad_y);
            let y_bot = vis_desc.max(b.descent_pt) + pad_y;

            let mut chars = b.chars;
            for c in &mut chars {
                c.x_pt += pad_x;
            }
            let mut rules = b.rules;
            for r in &mut rules {
                r.x0 += pad_x;
                r.x1 += pad_x;
            }
            if !*hide_top {
                rules.push(LayoutGraphicLine {
                    x0: 0.0,
                    y0: y_top,
                    x1: total_w,
                    y1: y_top,
                    linewidth: lw,
                });
            }
            if !*hide_bot {
                rules.push(LayoutGraphicLine {
                    x0: 0.0,
                    y0: y_bot,
                    x1: total_w,
                    y1: y_bot,
                    linewidth: lw,
                });
            }
            if !*hide_left {
                rules.push(LayoutGraphicLine {
                    x0: 0.0,
                    y0: y_top,
                    x1: 0.0,
                    y1: y_bot,
                    linewidth: lw,
                });
            }
            if !*hide_right {
                rules.push(LayoutGraphicLine {
                    x0: total_w,
                    y0: y_top,
                    x1: total_w,
                    y1: y_bot,
                    linewidth: lw,
                });
            }
            MathBox {
                width_pt: total_w,
                ascent_pt: -y_top + lw * 0.5,
                descent_pt: y_bot + lw * 0.5,
                chars,
                rules,
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn math_variants_selects_closest_presized_variant_and_assembles_when_taller() {
        let variants = [(100, 1200), (101, 1800), (102, 2400)];
        let assembly = [
            AssemblyPartSpec {
                glyph_id: 200, // bottom hook
                start_connector_length: 0,
                end_connector_length: 250,
                full_advance: 900,
                is_extender: false,
            },
            AssemblyPartSpec {
                glyph_id: 201, // extender bar
                start_connector_length: 250,
                end_connector_length: 250,
                full_advance: 700,
                is_extender: true,
            },
            AssemblyPartSpec {
                glyph_id: 202, // middle cusp (e.g. curly brace)
                start_connector_length: 250,
                end_connector_length: 250,
                full_advance: 800,
                is_extender: false,
            },
            AssemblyPartSpec {
                glyph_id: 201, // extender bar
                start_connector_length: 250,
                end_connector_length: 250,
                full_advance: 700,
                is_extender: true,
            },
            AssemblyPartSpec {
                glyph_id: 203, // top hook
                start_connector_length: 250,
                end_connector_length: 0,
                full_advance: 900,
                is_extender: false,
            },
        ];

        // Target 1700 units -> picks variant 101 (1800 units), not 102 (2400)
        let res_var = plan_stretchy_construction(&variants, &assembly, 100, 1700.0, 1000.0, 12.0);
        assert!(matches!(
            res_var,
            Some(StretchyGlyphResult::Variant { glyph_id: 101, .. })
        ));

        // Target 4200 units (> largest variant 2400) -> assembles multi-part stretchy glyph with extenders
        let res_asm = plan_stretchy_construction(&variants, &assembly, 100, 4200.0, 1000.0, 12.0);
        match res_asm {
            Some(StretchyGlyphResult::Assembly {
                parts,
                total_advance_pt,
                ..
            }) => {
                // Must include bottom (200), middle (202), top (203), and repeated extenders (201)
                assert!(parts.iter().any(|p| p.glyph_id == 200 && !p.is_extender));
                assert!(parts.iter().any(|p| p.glyph_id == 202 && !p.is_extender));
                assert!(parts.iter().any(|p| p.glyph_id == 203 && !p.is_extender));
                let ext_count = parts.iter().filter(|p| p.is_extender).count();
                assert!(
                    ext_count >= 2,
                    "expected >= 2 extender glyphs, got {ext_count}"
                );
                // 4200 units @ 12pt / 1000upm = 50.4pt
                assert!(total_advance_pt >= 49.0, "got {total_advance_pt}");
                // Offsets must be strictly increasing from bottom to top
                for w in parts.windows(2) {
                    assert!(w[1].offset_pt > w[0].offset_pt);
                }
            }
            other => panic!("expected Assembly, got {other:?}"),
        }
    }

    #[test]
    fn delim_over_tall_matrix_stretches_via_math_table_or_vector_fallback() {
        let mut fonts = FontManager::new_empty();
        // 3x2 matrix wrapped in curly braces { ... } -> tall enough to trigger stretchy delimiters
        let mat = OmmlNode::Delim {
            beg: "{".to_string(),
            end: "}".to_string(),
            inner: Box::new(OmmlNode::Matrix {
                rows: vec![
                    vec![OmmlNode::Run("a".into()), OmmlNode::Run("b".into())],
                    vec![OmmlNode::Run("c".into()), OmmlNode::Run("d".into())],
                    vec![OmmlNode::Run("e".into()), OmmlNode::Run("f".into())],
                ],
                col_aligns: Vec::new(),
            }),
        };
        let mb = layout_omml(&mat, 12.0, MathStyleLevel::Display, &mut fonts);
        // With empty FontManager (no MATH table), vector fallback emits brace stroke rules!
        assert!(
            mb.rules.len() >= 12,
            "expected vector fallback brace strokes for left+right curly braces, got {}",
            mb.rules.len()
        );
        assert!(mb.ascent_pt + mb.descent_pt > 36.0);
    }

    #[test]
    fn rad_emits_radical_hook_and_vinculum_on_fallback() {
        let mut fonts = FontManager::new_empty();
        let rad = OmmlNode::Rad {
            deg: Some(Box::new(OmmlNode::Run("3".into()))),
            base: Box::new(OmmlNode::Frac {
                num: Box::new(OmmlNode::Run("x".into())),
                den: Box::new(OmmlNode::Run("y".into())),
            }),
        };
        let mb = layout_omml(&rad, 12.0, MathStyleLevel::Display, &mut fonts);
        // Fraction bar + 3 radical hook strokes + 1 vinculum = 5 rules
        assert!(mb.rules.len() >= 5, "got {} rules", mb.rules.len());
    }

    #[test]
    fn matrix_honors_explicit_left_center_right_column_alignments() {
        let mut fonts = FontManager::new_empty();
        let mut make = |align: MathColAlign| {
            layout_omml(
                &OmmlNode::Matrix {
                    rows: vec![
                        vec![OmmlNode::Run("abcdef".into())],
                        vec![OmmlNode::Run("x".into())],
                    ],
                    col_aligns: vec![align],
                },
                12.0,
                MathStyleLevel::Display,
                &mut fonts,
            )
        };
        let left_x = make(MathColAlign::Left)
            .chars
            .iter()
            .find(|c| c.text == "x")
            .expect("x char")
            .x_pt;
        let center_x = make(MathColAlign::Center)
            .chars
            .iter()
            .find(|c| c.text == "x")
            .expect("x char")
            .x_pt;
        let right_x = make(MathColAlign::Right)
            .chars
            .iter()
            .find(|c| c.text == "x")
            .expect("x char")
            .x_pt;

        assert!(left_x.abs() < 1e-6, "left align expected x=0, got {left_x}");
        assert!(
            center_x > left_x + 1.0 && right_x > center_x + 1.0,
            "expected left ({left_x}) < center ({center_x}) < right ({right_x})"
        );
    }

    #[test]
    fn math_operator_spacing_distinguishes_unary_binary_relation_and_script() {
        let mut fonts = FontManager::new_empty();
        // Leading unary minus should stay tight against x; binary '+' gets medium space on both sides
        let row = OmmlNode::Row(vec![
            OmmlNode::Run("−".into()),
            OmmlNode::Run("x".into()),
            OmmlNode::Run("+3".into()),
        ]);
        let disp = layout_omml(&row, 18.0, MathStyleLevel::Display, &mut fonts);
        assert_eq!(disp.chars.len(), 4);
        let gap_unary = disp.chars[1].x_pt - (disp.chars[0].x_pt + disp.chars[0].adv_pt);
        let gap_before_plus = disp.chars[2].x_pt - (disp.chars[1].x_pt + disp.chars[1].adv_pt);
        let gap_after_plus = disp.chars[3].x_pt - (disp.chars[2].x_pt + disp.chars[2].adv_pt);
        assert!(
            gap_unary.abs() < 1e-6,
            "unary minus must have 0 extra gap, got {gap_unary}"
        );
        assert!(
            (gap_before_plus - 4.0).abs() < 1e-6 && (gap_after_plus - 4.0).abs() < 1e-6,
            "binary + at 18pt should add 4pt (4mu) on both sides, got ({gap_before_plus}, {gap_after_plus})"
        );

        // Relation operator '<' gets thick space (5mu = 5pt at 18pt), suppressed in Script level
        let rel = OmmlNode::Row(vec![OmmlNode::Run("0<".into()), OmmlNode::Run("x".into())]);
        let rel_disp = layout_omml(&rel, 18.0, MathStyleLevel::Display, &mut fonts);
        let gap_before_lt =
            rel_disp.chars[1].x_pt - (rel_disp.chars[0].x_pt + rel_disp.chars[0].adv_pt);
        let gap_after_lt =
            rel_disp.chars[2].x_pt - (rel_disp.chars[1].x_pt + rel_disp.chars[1].adv_pt);
        assert!(
            (gap_before_lt - 5.0).abs() < 1e-6 && (gap_after_lt - 5.0).abs() < 1e-6,
            "relation < at 18pt should add 5pt (5mu) on both sides, got ({gap_before_lt}, {gap_after_lt})"
        );

        let rel_script = layout_omml(&rel, 18.0, MathStyleLevel::Script, &mut fonts);
        let script_gap =
            rel_script.chars[1].x_pt - (rel_script.chars[0].x_pt + rel_script.chars[0].adv_pt);
        assert!(
            script_gap.abs() < 1e-6,
            "Script level must suppress operator spacing, got {script_gap}"
        );
    }

    #[test]
    fn matrix_row_with_fraction_expands_vertically_without_colliding_next_row() {
        let mut fonts = FontManager::new_empty();
        let plain = layout_omml(
            &OmmlNode::Matrix {
                rows: vec![
                    vec![OmmlNode::Run("a".into())],
                    vec![OmmlNode::Run("b".into())],
                ],
                col_aligns: Vec::new(),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        let with_frac = layout_omml(
            &OmmlNode::Matrix {
                rows: vec![
                    vec![OmmlNode::Frac {
                        num: Box::new(OmmlNode::Run("2".into())),
                        den: Box::new(OmmlNode::Run("x".into())),
                    }],
                    vec![OmmlNode::Run("b".into())],
                ],
                col_aligns: Vec::new(),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        assert!(
            with_frac.ascent_pt + with_frac.descent_pt > plain.ascent_pt + plain.descent_pt + 4.0,
            "matrix row containing fraction should expand total height"
        );
        let den_y = with_frac
            .chars
            .iter()
            .find(|c| c.text == "x")
            .expect("den x")
            .y_baseline_pt;
        let row2_y = with_frac
            .chars
            .iter()
            .find(|c| c.text == "b")
            .expect("row2 b")
            .y_baseline_pt;
        assert!(
            row2_y - den_y >= 10.0,
            "row 2 baseline ({row2_y}) should sit cleanly below row 1 denominator ({den_y})"
        );
    }

    #[test]
    fn k12_stem_omml_nodes_layout_vectors_bars_limits_isotopes_braces_and_borderbox() {
        let mut fonts = FontManager::new_empty();

        // 1. m:acc vector arrow emits 3 strokes above base
        let vec_a = OmmlNode::Acc {
            chr: "\u{20D7}".to_string(),
            base: Box::new(OmmlNode::Run("AB".into())),
        };
        let vb = layout_omml(&vec_a, 18.0, MathStyleLevel::Display, &mut fonts);
        assert_eq!(
            vb.rules.len(),
            3,
            "vector arrow should emit shaft + 2 barbs"
        );
        assert!(vb.rules.iter().all(|r| r.y0 < 0.0 && r.y1 < 0.0));

        // 2. m:bar top vs bottom
        let over_ab = layout_omml(
            &OmmlNode::Bar {
                top: true,
                base: Box::new(OmmlNode::Run("AB".into())),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        assert_eq!(over_ab.rules.len(), 1);
        assert!(over_ab.rules[0].y0 < 0.0);
        let under_ab = layout_omml(
            &OmmlNode::Bar {
                top: false,
                base: Box::new(OmmlNode::Run("AB".into())),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        assert_eq!(under_ab.rules.len(), 1);
        assert!(under_ab.rules[0].y0 > 0.0);

        // 3. m:func + m:limLow / m:limUpp
        let lim_func = OmmlNode::Func {
            name: Box::new(OmmlNode::Lim {
                is_upper: false,
                base: Box::new(OmmlNode::Run("lim".into())),
                lim: Box::new(OmmlNode::Run("x→0".into())),
            }),
            arg: Box::new(OmmlNode::Run("x".into())),
        };
        let lf = layout_omml(&lim_func, 18.0, MathStyleLevel::Display, &mut fonts);
        let lim_l = lf.chars.iter().find(|c| c.text == "l").expect("l");
        let arrow = lf.chars.iter().find(|c| c.text == "→").expect("arrow");
        let arg_x = lf.chars.last().expect("arg x");
        assert!(arrow.y_baseline_pt > lim_l.y_baseline_pt + 4.0);
        assert!(arg_x.x_pt > lim_l.x_pt + 10.0);

        let lim_upp = layout_omml(
            &OmmlNode::Lim {
                is_upper: true,
                base: Box::new(OmmlNode::Run("=".into())),
                lim: Box::new(OmmlNode::Run("def".into())),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        let eq_c = lim_upp.chars.iter().find(|c| c.text == "=").expect("=");
        let d_c = lim_upp.chars.iter().find(|c| c.text == "d").expect("d");
        assert!(d_c.y_baseline_pt < eq_c.y_baseline_pt - 4.0);

        // 4. m:sPre chemistry isotope ^{14}_{6}C: scripts sit left of C, sup above, sub below
        let iso = layout_omml(
            &OmmlNode::PreSubSup {
                sub: Some(Box::new(OmmlNode::Run("6".into()))),
                sup: Some(Box::new(OmmlNode::Run("14".into()))),
                base: Box::new(OmmlNode::Run("C".into())),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        let c_char = iso.chars.iter().find(|c| c.text == "C").expect("C");
        let sup_1 = iso.chars.iter().find(|c| c.text == "1").expect("1");
        let sub_6 = iso.chars.iter().find(|c| c.text == "6").expect("6");
        assert!(sup_1.x_pt < c_char.x_pt && sub_6.x_pt < c_char.x_pt);
        assert!(sup_1.y_baseline_pt < 0.0 && sub_6.y_baseline_pt > 0.0);

        // 5. m:groupChr overbrace & underbrace each emit 6 brace segments
        let ob = layout_omml(
            &OmmlNode::GroupChr {
                chr: "\u{23DE}".to_string(),
                pos_top: true,
                base: Box::new(OmmlNode::Run("x+y".into())),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        assert_eq!(ob.rules.len(), 6);
        assert!(ob.rules.iter().all(|r| r.y0 < 0.0 && r.y1 < 0.0));

        let ub = layout_omml(
            &OmmlNode::GroupChr {
                chr: "\u{23DF}".to_string(),
                pos_top: false,
                base: Box::new(OmmlNode::Run("a+b+c".into())),
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        assert_eq!(ub.rules.len(), 6);
        assert!(ub.rules.iter().all(|r| r.y0 > 0.0 && r.y1 > 0.0));

        // 6. m:borderBox emits 4 sides by default and respects hide flags
        let full_box = layout_omml(
            &OmmlNode::BorderBox {
                base: Box::new(OmmlNode::Run("F=ma".into())),
                hide_top: false,
                hide_bot: false,
                hide_left: false,
                hide_right: false,
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        assert_eq!(full_box.rules.len(), 4);

        let partial_box = layout_omml(
            &OmmlNode::BorderBox {
                base: Box::new(OmmlNode::Run("F=ma".into())),
                hide_top: true,
                hide_bot: false,
                hide_left: false,
                hide_right: true,
            },
            18.0,
            MathStyleLevel::Display,
            &mut fonts,
        );
        assert_eq!(partial_box.rules.len(), 2);
    }
}
