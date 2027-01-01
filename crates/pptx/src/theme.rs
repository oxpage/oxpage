//! Theme color resolution, DrawingML color transforms, theme font aliases,
//! and Slide -> SlideLayout -> SlideMaster -> Presentation inheritance chain.

use crate::model::{
    BodyProps, ColorSource, ColorSpec, ColorTransform, GeometrySpec, ParaProps, PlaceholderRef,
    PptxFill, PptxLine, PresentationDoc, RunProps, ShapeNode, ShapeStyleRef, SlideElement,
    SlideLayout, SlideMaster, TextStyleLevels, ThemeData, Transform2D,
};
use oxpage_model::{FillStyle, GradientStop, LinearRgba, Rgba, StrokeStyle};
use std::collections::HashMap;

/// Default OOXML color mapping (`p:clrMap`) when a master omits explicit mappings.
pub fn default_color_map_target(key: &str) -> &str {
    match key {
        "bg1" => "lt1",
        "tx1" => "dk1",
        "bg2" => "lt2",
        "tx2" => "dk2",
        "accent1" => "accent1",
        "accent2" => "accent2",
        "accent3" => "accent3",
        "accent4" => "accent4",
        "accent5" => "accent5",
        "accent6" => "accent6",
        "hlink" => "hlink",
        "folHlink" => "folHlink",
        "phClr" => "accent1",
        other => other,
    }
}

/// Resolve a DrawingML preset color name (`a:prstClr val="..."`).
fn preset_color(name: &str) -> Option<Rgba> {
    match name.to_ascii_lowercase().as_str() {
        "black" => Some(Rgba::rgb(0x00, 0x00, 0x00)),
        "white" => Some(Rgba::rgb(0xFF, 0xFF, 0xFF)),
        "red" => Some(Rgba::rgb(0xFF, 0x00, 0x00)),
        "green" => Some(Rgba::rgb(0x00, 0x80, 0x00)),
        "lime" => Some(Rgba::rgb(0x00, 0xFF, 0x00)),
        "blue" => Some(Rgba::rgb(0x00, 0x00, 0xFF)),
        "yellow" => Some(Rgba::rgb(0xFF, 0xFF, 0x00)),
        "cyan" | "aqua" => Some(Rgba::rgb(0x00, 0xFF, 0xFF)),
        "magenta" | "fuchsia" => Some(Rgba::rgb(0xFF, 0x00, 0xFF)),
        "gray" | "grey" => Some(Rgba::rgb(0x80, 0x80, 0x80)),
        "dkgray" | "darkgray" | "darkgrey" => Some(Rgba::rgb(0xA9, 0xA9, 0xA9)),
        "ltgray" | "lightgray" | "lightgrey" => Some(Rgba::rgb(0xD3, 0xD3, 0xD3)),
        "silver" => Some(Rgba::rgb(0xC0, 0xC0, 0xC0)),
        "orange" => Some(Rgba::rgb(0xFF, 0xA5, 0x00)),
        "purple" => Some(Rgba::rgb(0x80, 0x00, 0x80)),
        "navy" => Some(Rgba::rgb(0x00, 0x00, 0x80)),
        "teal" => Some(Rgba::rgb(0x00, 0x80, 0x80)),
        "maroon" => Some(Rgba::rgb(0x80, 0x00, 0x00)),
        "olive" => Some(Rgba::rgb(0x80, 0x80, 0x00)),
        "dkblue" | "darkblue" => Some(Rgba::rgb(0x00, 0x00, 0x8B)),
        "dkred" | "darkred" => Some(Rgba::rgb(0x8B, 0x00, 0x00)),
        "dkgreen" | "darkgreen" => Some(Rgba::rgb(0x00, 0x64, 0x00)),
        _ => None,
    }
}

/// Resolve a `ColorSpec` against the active theme and master `clrMap`, applying all
/// DrawingML transforms (`lumMod`, `lumOff`, `tint`, `shade`, `satMod`, `satOff`, `alpha`) in order.
pub fn resolve_color(
    spec: &ColorSpec,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> Rgba {
    let c = match &spec.source {
        ColorSource::Srgb(rgba) => *rgba,
        ColorSource::Scheme(name) => {
            let mapped = clr_map
                .get(name)
                .map(String::as_str)
                .unwrap_or_else(|| default_color_map_target(name));
            theme
                .color_scheme
                .get(mapped)
                .or_else(|| theme.color_scheme.get(name))
                .copied()
                .unwrap_or(Rgba::BLACK)
        }
        ColorSource::Sys { val, last_clr } => last_clr.unwrap_or_else(|| match val.as_str() {
            "window" => Rgba::WHITE,
            "windowText" => Rgba::BLACK,
            _ => Rgba::BLACK,
        }),
        ColorSource::Preset(name) => preset_color(name).unwrap_or(Rgba::BLACK),
    };

    if spec.transforms.is_empty() {
        return c;
    }

    // Unified Linear-RGB (`scRGB`) working pipeline: linear transforms operate directly in
    // `[0, 1]` Linear-RGB without intermediate u8 rounding, while HSL transforms (`hue`/`sat`/`lum`)
    // perform IEC 61966-2-1 Linear-RGB <-> sRGB round-trips around the HSL adjustment.
    let mut lin = LinearRgba::from_srgba(c);
    let mut idx = 0;
    while idx < spec.transforms.len() {
        match spec.transforms[idx] {
            ColorTransform::Tint(t) => lin.apply_tint(t),
            ColorTransform::Shade(s) => lin.apply_shade(s),
            ColorTransform::Inv => lin.apply_inv(),
            ColorTransform::Gray => lin.apply_gray(),
            ColorTransform::Red(v) => lin.r = v.clamp(0.0, 1.0),
            ColorTransform::RedMod(m) => lin.r = (lin.r * m).clamp(0.0, 1.0),
            ColorTransform::RedOff(o) => lin.r = (lin.r + o).clamp(0.0, 1.0),
            ColorTransform::Green(v) => lin.g = v.clamp(0.0, 1.0),
            ColorTransform::GreenMod(m) => lin.g = (lin.g * m).clamp(0.0, 1.0),
            ColorTransform::GreenOff(o) => lin.g = (lin.g + o).clamp(0.0, 1.0),
            ColorTransform::Blue(v) => lin.b = v.clamp(0.0, 1.0),
            ColorTransform::BlueMod(m) => lin.b = (lin.b * m).clamp(0.0, 1.0),
            ColorTransform::BlueOff(o) => lin.b = (lin.b + o).clamp(0.0, 1.0),
            ColorTransform::Alpha(a) => lin.a = a.clamp(0.0, 1.0),
            ColorTransform::AlphaMod(m) => lin.a = (lin.a * m).clamp(0.0, 1.0),
            ColorTransform::AlphaOff(o) => lin.a = (lin.a + o).clamp(0.0, 1.0),
            ColorTransform::Lum(_)
            | ColorTransform::LumMod(_)
            | ColorTransform::LumOff(_)
            | ColorTransform::Sat(_)
            | ColorTransform::SatMod(_)
            | ColorTransform::SatOff(_)
            | ColorTransform::Hue(_)
            | ColorTransform::HueMod(_)
            | ColorTransform::HueOff(_) => {
                // Batch consecutive HSL transforms in a single Linear-RGB <-> sRGB round-trip.
                let (mut h, mut s, mut l) = lin.to_srgb_hsl();
                while idx < spec.transforms.len() {
                    match spec.transforms[idx] {
                        ColorTransform::Lum(v) => l = v.clamp(0.0, 1.0),
                        ColorTransform::LumMod(lm) => l = (l * lm).clamp(0.0, 1.0),
                        ColorTransform::LumOff(lo) => l = (l + lo).clamp(0.0, 1.0),
                        ColorTransform::Sat(v) => s = v.clamp(0.0, 1.0),
                        ColorTransform::SatMod(sm) => s = (s * sm).clamp(0.0, 1.0),
                        ColorTransform::SatOff(so) => s = (s + so).clamp(0.0, 1.0),
                        ColorTransform::Hue(deg) => h = deg.rem_euclid(360.0),
                        ColorTransform::HueMod(hm) => h = (h * hm).rem_euclid(360.0),
                        ColorTransform::HueOff(ho) => h = (h + ho).rem_euclid(360.0),
                        _ => break,
                    }
                    idx += 1;
                }
                lin.set_from_srgb_hsl(h, s, l);
                continue;
            }
        }
        idx += 1;
    }

    lin.to_srgba()
}

/// Resolve theme font aliases (`+mj-lt`, `+mn-lt`, `+mj-ea`, `+mn-ea`, `+mj-cs`, `+mn-cs`).
pub fn resolve_theme_font(typeface: &str, theme: &ThemeData) -> String {
    match typeface {
        "+mj-lt" | "+mj-cs" => theme
            .major_latin
            .clone()
            .unwrap_or_else(|| "Calibri Light".to_string()),
        "+mn-lt" | "+mn-cs" => theme
            .minor_latin
            .clone()
            .unwrap_or_else(|| "Calibri".to_string()),
        "+mj-ea" => theme
            .major_ea
            .clone()
            .or_else(|| theme.major_latin.clone())
            .unwrap_or_else(|| "DengXian".to_string()),
        "+mn-ea" => theme
            .minor_ea
            .clone()
            .or_else(|| theme.minor_latin.clone())
            .unwrap_or_else(|| "DengXian".to_string()),
        other => other.to_string(),
    }
}

/// Resolve theme font aliases with ECMA-376 `<a:font script="..."/>` dispatch for a specific
/// character (`Jpan` for Hiragana/Katakana including `・` and Japanese-tagged CJK punctuation,
/// `Hang` for Hangul, `Hans` / explicit `<a:ea>` for Chinese ideographs and CJK punctuation).
pub fn resolve_theme_font_for_char(
    typeface: &str,
    ch: char,
    lang: Option<&str>,
    theme: &ThemeData,
) -> String {
    let u = ch as u32;
    let is_ja_lang = lang.is_some_and(|l| l.len() >= 2 && l[..2].eq_ignore_ascii_case("ja"));
    let is_cjk_punct = matches!(
        ch,
        '（' | '）'
            | '、'
            | '。'
            | '：'
            | '；'
            | '「'
            | '」'
            | '『'
            | '』'
            | '【'
            | '】'
            | '・'
            | '～'
            | '〜'
    );
    let script_key = if matches!(u, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF65..=0xFF9F)
        || (is_ja_lang && is_cjk_punct)
    {
        Some("Jpan")
    } else if matches!(u, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F) {
        Some("Hang")
    } else {
        None
    };

    match typeface {
        "+mj-ea" => {
            if let Some(sk) = script_key
                && let Some(sf) = theme.major_script_fonts.get(sk)
            {
                return sf.clone();
            }
            resolve_theme_font(typeface, theme)
        }
        "+mn-ea" => {
            if let Some(sk) = script_key
                && let Some(sf) = theme.minor_script_fonts.get(sk)
            {
                return sf.clone();
            }
            resolve_theme_font(typeface, theme)
        }
        other => resolve_theme_font(other, theme),
    }
}

/// Resolve a `PptxFill` into a backend-agnostic `FillStyle`.
pub fn resolve_fill(
    fill: &PptxFill,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> FillStyle {
    match fill {
        PptxFill::NoFill => FillStyle::None,
        PptxFill::Solid(spec) => FillStyle::Solid(resolve_color(spec, theme, clr_map)),
        PptxFill::LinearGradient {
            angle_deg, stops, ..
        } => FillStyle::LinearGradient {
            angle_deg: *angle_deg,
            stops: stops
                .iter()
                .map(|s| GradientStop {
                    pos: s.pos,
                    color: resolve_color(&s.color, theme, clr_map),
                })
                .collect(),
        },
        PptxFill::RadialGradient { cx, cy, r, stops } => FillStyle::RadialGradient {
            cx: *cx,
            cy: *cy,
            r: *r,
            stops: stops
                .iter()
                .map(|s| GradientStop {
                    pos: s.pos,
                    color: resolve_color(&s.color, theme, clr_map),
                })
                .collect(),
        },
        PptxFill::PathGradient {
            path,
            fill_to_rect,
            stops,
        } => FillStyle::PathGradient {
            path: *path,
            fill_to_rect: *fill_to_rect,
            stops: stops
                .iter()
                .map(|s| GradientStop {
                    pos: s.pos,
                    color: resolve_color(&s.color, theme, clr_map),
                })
                .collect(),
        },
        PptxFill::Pattern { preset, fg, bg } => FillStyle::Pattern {
            preset: preset.clone(),
            fg: resolve_color(fg, theme, clr_map),
            bg: resolve_color(bg, theme, clr_map),
        },
        PptxFill::Blip { .. } => FillStyle::None,
    }
}

/// Convert DrawingML preset dash name into point dash pattern (scaled by line width)
/// following ECMA-376 `ST_PresetLineDashVal` / PresentationML stroke dash ratios.
pub fn dash_pattern_pt(prst: &str, width_pt: f64) -> Vec<f64> {
    let w = width_pt.max(0.75);
    match prst {
        "solid" => Vec::new(),
        "sysDot" => vec![w, w],
        "dot" => vec![w, w * 3.0],
        "sysDash" => vec![w * 3.0, w],
        "dash" => vec![w * 4.0, w * 3.0],
        "lgDash" => vec![w * 8.0, w * 3.0],
        "sysDashDot" => vec![w * 3.0, w, w, w],
        "dashDot" => vec![w * 4.0, w * 3.0, w, w * 3.0],
        "lgDashDot" => vec![w * 8.0, w * 3.0, w, w * 3.0],
        "sysDashDotDot" => vec![w * 3.0, w, w, w, w, w],
        "lgDashDotDot" => vec![w * 8.0, w * 3.0, w, w * 3.0, w, w * 3.0],
        _ => Vec::new(),
    }
}

/// Resolve a `PptxLine` into a `StrokeStyle` (returns `None` for explicit `noFill`).
pub fn resolve_line(
    line: &PptxLine,
    style: Option<&ShapeStyleRef>,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> Option<StrokeStyle> {
    let theme_ln = style
        .and_then(|st| st.ln_ref_idx)
        .filter(|&idx| idx >= 1)
        .and_then(|idx| theme.ln_styles.get((idx - 1) as usize));

    let color = match &line.fill {
        Some(PptxFill::NoFill) => return None,
        Some(PptxFill::Solid(spec)) => resolve_color(spec, theme, clr_map),
        Some(
            PptxFill::LinearGradient { stops, .. }
            | PptxFill::RadialGradient { stops, .. }
            | PptxFill::PathGradient { stops, .. },
        ) => stops
            .first()
            .map(|s| resolve_color(&s.color, theme, clr_map))
            .unwrap_or(Rgba::BLACK),
        Some(PptxFill::Pattern { fg, .. }) => resolve_color(fg, theme, clr_map),
        Some(PptxFill::Blip { .. }) => Rgba::BLACK,
        None => {
            let st = style?;
            resolve_style_line_color(st, theme_ln, theme, clr_map)?
        }
    };

    let width_pt = line
        .width_emu
        .or_else(|| theme_ln.and_then(|tl| tl.width_emu))
        .map(|w| (w as f64) / 12700.0)
        .unwrap_or(0.75)
        .max(0.25);
    let dash = line
        .dash
        .as_deref()
        .or_else(|| theme_ln.and_then(|tl| tl.dash.as_deref()))
        .map(|d| dash_pattern_pt(d, width_pt))
        .unwrap_or_default();
    let round_cap = line
        .cap
        .as_deref()
        .or_else(|| theme_ln.and_then(|tl| tl.cap.as_deref()))
        == Some("rnd");

    Some(StrokeStyle {
        color,
        width_pt,
        dash,
        round_cap,
    })
}

fn resolve_style_line_color(
    st: &ShapeStyleRef,
    theme_ln: Option<&PptxLine>,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> Option<Rgba> {
    if st.ln_ref_idx.unwrap_or(0) == 0 {
        return None;
    }
    let ref_clr = st.ln_ref_color.as_ref()?;
    if let Some(tl) = theme_ln {
        match &tl.fill {
            Some(PptxFill::NoFill) => return None,
            Some(PptxFill::Solid(spec)) => {
                if matches!(&spec.source, ColorSource::Scheme(s) if s == "phClr") {
                    let mut combined = ref_clr.clone();
                    combined.transforms.extend_from_slice(&spec.transforms);
                    return Some(resolve_color(&combined, theme, clr_map));
                }
                return Some(resolve_color(spec, theme, clr_map));
            }
            _ => {}
        }
    }
    Some(resolve_color(ref_clr, theme, clr_map))
}

/// Resolve a shape's `<p:style><a:lnRef idx="N">` against `theme.ln_styles[N - 1]`.
pub fn resolve_style_line(
    style: &ShapeStyleRef,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> Option<StrokeStyle> {
    let idx = style.ln_ref_idx.unwrap_or(0);
    if idx == 0 {
        return None;
    }
    let theme_ln = theme.ln_styles.get((idx - 1) as usize);
    let color = resolve_style_line_color(style, theme_ln, theme, clr_map)?;
    let width_pt = theme_ln
        .and_then(|tl| tl.width_emu)
        .map(|w| (w as f64) / 12700.0)
        .unwrap_or(0.75)
        .max(0.25);
    let dash = theme_ln
        .and_then(|tl| tl.dash.as_deref())
        .map(|d| dash_pattern_pt(d, width_pt))
        .unwrap_or_default();
    let round_cap = theme_ln.and_then(|tl| tl.cap.as_deref()) == Some("rnd");
    Some(StrokeStyle {
        color,
        width_pt,
        dash,
        round_cap,
    })
}

/// Resolve effective shape fill: explicit `spPr` fill -> inherited placeholder fill -> `p:style` `fillRef`.
pub fn resolve_shape_fill(
    explicit_fill: Option<&PptxFill>,
    inherited_fill: Option<&PptxFill>,
    style: Option<&ShapeStyleRef>,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> FillStyle {
    if let Some(f) = explicit_fill {
        return resolve_fill(f, theme, clr_map);
    }
    if let Some(f) = inherited_fill {
        return resolve_fill(f, theme, clr_map);
    }
    if let Some(st) = style
        && st.fill_ref_idx.unwrap_or(0) > 0
        && let Some(ref c) = st.fill_ref_color
    {
        return FillStyle::Solid(resolve_color(c, theme, clr_map));
    }
    FillStyle::None
}

// ---------------------------------------------------------------------------
// Placeholder Inheritance Chain
// ---------------------------------------------------------------------------

fn ph_types_compatible(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => {
            if x == y {
                return true;
            }
            let is_title = |s: &str| matches!(s, "title" | "ctrTitle");
            let is_body = |s: &str| matches!(s, "body" | "obj" | "subTitle");
            (is_title(x) && is_title(y)) || (is_body(x) && is_body(y))
        }
        _ => false,
    }
}

/// Find a matching placeholder shape in a SlideMaster per ECMA-376 §19.3.1.36:
/// Master placeholders inherit by canonical placeholder type (`title`/`ctrTitle` -> `title`,
/// `dt` -> `dt`, `ftr` -> `ftr`, `sldNum` -> `sldNum`, and content placeholders including
/// untyped `<p:ph idx="N"/>` -> `body`), preventing content `idx=2` from colliding with
/// the master's `type="dt" idx="2"` date placeholder.
fn find_master_placeholder<'a>(
    elements: &'a [SlideElement],
    ph: &PlaceholderRef,
) -> Option<&'a ShapeNode> {
    let canonical = match ph.ph_type.as_deref() {
        Some("title" | "ctrTitle") => "title",
        Some("dt") => "dt",
        Some("ftr") => "ftr",
        Some("sldNum") => "sldNum",
        _ => "body",
    };
    for el in elements {
        if let SlideElement::Shape(sp) = el
            && let Some(ref cand) = sp.placeholder
        {
            let cand_ty = cand.ph_type.as_deref();
            if cand_ty == Some(canonical)
                || (canonical == "title" && cand_ty == Some("ctrTitle"))
                || (canonical == "body" && matches!(cand_ty, Some("body" | "obj")))
            {
                return Some(sp);
            }
        }
    }
    None
}

/// Find a matching placeholder shape inside a list of slide elements (layout or master).
pub fn find_matching_placeholder<'a>(
    elements: &'a [SlideElement],
    ph: &PlaceholderRef,
) -> Option<&'a ShapeNode> {
    // Pass 1: exact idx match (when idx is specified)
    if let Some(target_idx) = ph.idx {
        for el in elements {
            if let SlideElement::Shape(sp) = el
                && let Some(ref cand) = sp.placeholder
                && cand.idx == Some(target_idx)
            {
                return Some(sp);
            }
        }
    }
    // Pass 2: exact ph_type match
    if let Some(ref target_ty) = ph.ph_type {
        for el in elements {
            if let SlideElement::Shape(sp) = el
                && let Some(ref cand) = sp.placeholder
                && cand.ph_type.as_deref() == Some(target_ty.as_str())
            {
                return Some(sp);
            }
        }
    }
    // Pass 3: compatible ph_type match (e.g. ctrTitle <-> title, obj <-> body)
    if ph.ph_type.is_some() {
        for el in elements {
            if let SlideElement::Shape(sp) = el
                && let Some(ref cand) = sp.placeholder
                && ph_types_compatible(ph.ph_type.as_deref(), cand.ph_type.as_deref())
            {
                return Some(sp);
            }
        }
    }
    // Pass 4: if slide placeholder has only idx (e.g., idx=1 for body in python-pptx),
    // match a master "body" placeholder when searching the master.
    if ph.ph_type.is_none() && ph.idx.is_some() {
        for el in elements {
            if let SlideElement::Shape(sp) = el
                && let Some(ref cand) = sp.placeholder
                && matches!(cand.ph_type.as_deref(), Some("body" | "obj"))
            {
                return Some(sp);
            }
        }
    }
    None
}

/// Inherited context resolved for a slide shape from Layout -> Master -> Presentation.
#[derive(Debug, Clone, Default)]
pub struct InheritedShapeContext<'a> {
    pub xfrm: Transform2D,
    pub geometry: GeometrySpec,
    pub fill: Option<&'a PptxFill>,
    pub line: Option<&'a PptxLine>,
    pub style: Option<&'a ShapeStyleRef>,
    pub body_pr: BodyProps,
    pub is_placeholder: bool,
    pub layout_ph: Option<&'a ShapeNode>,
    pub master_ph: Option<&'a ShapeNode>,
    pub master_tx_style: Option<&'a TextStyleLevels>,
    pub default_text_style: Option<&'a TextStyleLevels>,
}

fn merge_body_pr(base: &mut BodyProps, overlay: &BodyProps) {
    if overlay.l_ins_emu.is_some() {
        base.l_ins_emu = overlay.l_ins_emu;
    }
    if overlay.t_ins_emu.is_some() {
        base.t_ins_emu = overlay.t_ins_emu;
    }
    if overlay.r_ins_emu.is_some() {
        base.r_ins_emu = overlay.r_ins_emu;
    }
    if overlay.b_ins_emu.is_some() {
        base.b_ins_emu = overlay.b_ins_emu;
    }
    if overlay.wrap.is_some() {
        base.wrap = overlay.wrap;
    }
    if overlay.anchor.is_some() {
        base.anchor = overlay.anchor;
    }
    if overlay.anchor_ctr.is_some() {
        base.anchor_ctr = overlay.anchor_ctr;
    }
    if overlay.num_col.is_some() {
        base.num_col = overlay.num_col;
    }
    if overlay.spc_col_emu.is_some() {
        base.spc_col_emu = overlay.spc_col_emu;
    }
    if overlay.vert.is_some() {
        base.vert = overlay.vert;
    }
    if overlay.rot_60k.is_some() {
        base.rot_60k = overlay.rot_60k;
    }
    if overlay.autofit.is_some() {
        base.autofit = overlay.autofit;
    }
    if overlay.prst_tx_warp.is_some() {
        base.prst_tx_warp = overlay.prst_tx_warp.clone();
        base.warp_av_lst = overlay.warp_av_lst.clone();
    }
}

pub fn merge_run_props(base: &mut RunProps, overlay: &RunProps) {
    if overlay.size_hundredths_pt.is_some() {
        base.size_hundredths_pt = overlay.size_hundredths_pt;
    }
    if overlay.bold.is_some() {
        base.bold = overlay.bold;
    }
    if overlay.italic.is_some() {
        base.italic = overlay.italic;
    }
    if overlay.underline.is_some() {
        base.underline = overlay.underline;
    }
    if overlay.underline_style.is_some() {
        base.underline_style = overlay.underline_style.clone();
    }
    if overlay.underline_color.is_some() {
        base.underline_color = overlay.underline_color.clone();
    }
    if overlay.strike.is_some() {
        base.strike = overlay.strike.clone();
    }
    if overlay.cap.is_some() {
        base.cap = overlay.cap.clone();
    }
    if overlay.spc_hundredths_pt.is_some() {
        base.spc_hundredths_pt = overlay.spc_hundredths_pt;
    }
    if overlay.kern_hundredths_pt.is_some() {
        base.kern_hundredths_pt = overlay.kern_hundredths_pt;
    }
    if overlay.baseline_pct.is_some() {
        base.baseline_pct = overlay.baseline_pct;
    }
    if let Some(ref lf) = overlay.latin_font {
        base.latin_font = Some(lf.clone());
        // Office / PowerPoint CJK-in-<a:latin> rule: when a run or defRPr explicitly sets a CJK
        // family in <a:latin> without an explicit <a:ea>, propagate it to ea_font so it overrides
        // inherited "+mn-ea" / "+mj-ea" theme defaults.
        if overlay.ea_font.is_none() && oxpage_font::is_cjk_family_name(lf) {
            base.ea_font = Some(lf.clone());
        }
    }
    if overlay.ea_font.is_some() {
        base.ea_font = overlay.ea_font.clone();
    }
    if overlay.cs_font.is_some() {
        base.cs_font = overlay.cs_font.clone();
    }
    if overlay.color.is_some() {
        base.color = overlay.color.clone();
    }
    if overlay.fill.is_some() {
        base.fill = overlay.fill.clone();
    }
    if overlay.outline.is_some() {
        base.outline = overlay.outline.clone();
    }
    if overlay.effects.is_some() {
        base.effects = overlay.effects.clone();
    }
    if overlay.lang.is_some() {
        base.lang = overlay.lang.clone();
    }
}

pub fn merge_para_props(base: &mut ParaProps, overlay: &ParaProps) {
    if overlay.lvl.is_some() {
        base.lvl = overlay.lvl;
    }
    if overlay.algn.is_some() {
        base.algn = overlay.algn;
    }
    if overlay.mar_l_emu.is_some() {
        base.mar_l_emu = overlay.mar_l_emu;
    }
    if overlay.mar_r_emu.is_some() {
        base.mar_r_emu = overlay.mar_r_emu;
    }
    if overlay.indent_emu.is_some() {
        base.indent_emu = overlay.indent_emu;
    }
    if overlay.ln_spc.is_some() {
        base.ln_spc = overlay.ln_spc;
    }
    if overlay.spc_bef.is_some() {
        base.spc_bef = overlay.spc_bef;
    }
    if overlay.spc_aft.is_some() {
        base.spc_aft = overlay.spc_aft;
    }
    if overlay.bullet.is_some() {
        base.bullet = overlay.bullet.clone();
    }
    if overlay.bullet_font.is_some() {
        base.bullet_font = overlay.bullet_font.clone();
    }
    if overlay.bullet_color.is_some() {
        base.bullet_color = overlay.bullet_color.clone();
    }
    if !overlay.tab_stops.is_empty() {
        base.tab_stops = overlay.tab_stops.clone();
    }
    if overlay.def_tab_sz_emu.is_some() {
        base.def_tab_sz_emu = overlay.def_tab_sz_emu;
    }
    merge_run_props(&mut base.def_rpr, &overlay.def_rpr);
}

fn apply_style_level(base: &mut ParaProps, levels: &TextStyleLevels, lvl: usize) {
    if let Some(ref def) = levels.def_ppr {
        merge_para_props(base, def);
    }
    if let Some(lvl_ppr) = levels.levels.get(&lvl) {
        merge_para_props(base, lvl_ppr);
    }
}

/// Resolve the full inheritance chain for a `ShapeNode`:
/// `Slide Shape -> SlideLayout Placeholder -> SlideMaster Placeholder / txStyles -> Presentation defaultTextStyle`.
pub fn resolve_shape_inheritance<'a>(
    shape: &'a ShapeNode,
    layout: Option<&'a SlideLayout>,
    master: Option<&'a SlideMaster>,
    doc: &'a PresentationDoc,
) -> InheritedShapeContext<'a> {
    let layout_ph = shape
        .placeholder
        .as_ref()
        .and_then(|ph| layout.and_then(|l| find_matching_placeholder(&l.shapes, ph)));

    // Effective placeholder ref (layout may carry the ph_type when slide only sets idx)
    let eff_ph: Option<PlaceholderRef> = shape.placeholder.as_ref().map(|sph| PlaceholderRef {
        ph_type: sph
            .ph_type
            .clone()
            .or_else(|| layout_ph.and_then(|lp| lp.placeholder.as_ref()?.ph_type.clone())),
        idx: sph
            .idx
            .or_else(|| layout_ph.and_then(|lp| lp.placeholder.as_ref()?.idx)),
    });

    let master_ph = eff_ph
        .as_ref()
        .and_then(|ph| master.and_then(|m| find_master_placeholder(&m.shapes, ph)));

    let master_tx_style =
        master.map(
            |m| match eff_ph.as_ref().and_then(|p| p.ph_type.as_deref()) {
                Some("title" | "ctrTitle") => &m.title_style,
                Some("body" | "subTitle" | "obj") => &m.body_style,
                None if shape.placeholder.is_some() => &m.body_style,
                _ => &m.other_style,
            },
        );

    // Transform inheritance: slide -> layout placeholder -> master placeholder
    let xfrm = if shape.xfrm.has_off && shape.xfrm.has_ext {
        shape.xfrm.clone()
    } else if let Some(lp) = layout_ph.filter(|p| p.xfrm.has_off && p.xfrm.has_ext) {
        let mut x = lp.xfrm.clone();
        if shape.xfrm.has_off {
            x.off_x = shape.xfrm.off_x;
            x.off_y = shape.xfrm.off_y;
            x.has_off = true;
        }
        if shape.xfrm.has_ext {
            x.ext_cx = shape.xfrm.ext_cx;
            x.ext_cy = shape.xfrm.ext_cy;
            x.has_ext = true;
        }
        if shape.xfrm.rot_60k != 0 {
            x.rot_60k = shape.xfrm.rot_60k;
        }
        if shape.xfrm.flip_h {
            x.flip_h = true;
        }
        if shape.xfrm.flip_v {
            x.flip_v = true;
        }
        x
    } else if let Some(mp) = master_ph.filter(|p| p.xfrm.has_off && p.xfrm.has_ext) {
        mp.xfrm.clone()
    } else {
        shape.xfrm.clone()
    };

    let geometry = shape
        .geometry
        .clone()
        .or_else(|| layout_ph.and_then(|p| p.geometry.clone()))
        .or_else(|| master_ph.and_then(|p| p.geometry.clone()))
        .unwrap_or_default();

    let fill = shape
        .fill
        .as_ref()
        .or_else(|| layout_ph.and_then(|p| p.fill.as_ref()))
        .or_else(|| master_ph.and_then(|p| p.fill.as_ref()));

    let line = shape
        .line
        .as_ref()
        .or_else(|| layout_ph.and_then(|p| p.line.as_ref()))
        .or_else(|| master_ph.and_then(|p| p.line.as_ref()));

    let style = shape
        .style
        .as_ref()
        .or_else(|| layout_ph.and_then(|p| p.style.as_ref()))
        .or_else(|| master_ph.and_then(|p| p.style.as_ref()));

    let mut body_pr = BodyProps::default();
    if let Some(mp) = master_ph
        && let Some(ref tb) = mp.text_body
    {
        merge_body_pr(&mut body_pr, &tb.body_pr);
    }
    if let Some(lp) = layout_ph
        && let Some(ref tb) = lp.text_body
    {
        merge_body_pr(&mut body_pr, &tb.body_pr);
    }
    if let Some(ref tb) = shape.text_body {
        merge_body_pr(&mut body_pr, &tb.body_pr);
    }

    InheritedShapeContext {
        xfrm,
        geometry,
        fill,
        line,
        style,
        body_pr,
        is_placeholder: shape.placeholder.is_some(),
        layout_ph,
        master_ph,
        master_tx_style,
        default_text_style: Some(&doc.default_text_style),
    }
}

fn apply_shape_style_font_ref(out: &mut ParaProps, style: Option<&ShapeStyleRef>) {
    let Some(st) = style else {
        return;
    };
    if let Some(ref fc) = st.font_ref_color {
        out.def_rpr.color = Some(fc.clone());
    }
    match st.font_ref_idx.as_deref() {
        Some("major") => {
            out.def_rpr.latin_font = Some("+mj-lt".to_string());
            out.def_rpr.ea_font = Some("+mj-ea".to_string());
            out.def_rpr.cs_font = Some("+mj-cs".to_string());
        }
        Some("minor") => {
            out.def_rpr.latin_font = Some("+mn-lt".to_string());
            out.def_rpr.ea_font = Some("+mn-ea".to_string());
            out.def_rpr.cs_font = Some("+mn-cs".to_string());
        }
        _ => {}
    }
}

/// Resolve effective paragraph + default run properties for a paragraph at `lvl` inside a shape.
pub fn resolve_para_props_chain(
    ctx: &InheritedShapeContext<'_>,
    shape_lst_style: &TextStyleLevels,
    para_ppr: &ParaProps,
    lvl: usize,
) -> ParaProps {
    let mut out = ParaProps::default();
    // 1. Presentation defaultTextStyle
    if let Some(dts) = ctx.default_text_style {
        apply_style_level(&mut out, dts, lvl);
    }
    if ctx.is_placeholder {
        // Placeholders: p:style fontRef is overridden by master txStyles (titleStyle/bodyStyle)
        // and placeholder lstStyle on master/layout.
        apply_shape_style_font_ref(&mut out, ctx.style);
        if let Some(mts) = ctx.master_tx_style {
            apply_style_level(&mut out, mts, lvl);
        }
        if let Some(mp) = ctx.master_ph
            && let Some(ref tb) = mp.text_body
        {
            apply_style_level(&mut out, &tb.lst_style, lvl);
        }
        if let Some(lp) = ctx.layout_ph
            && let Some(ref tb) = lp.text_body
        {
            apply_style_level(&mut out, &tb.lst_style, lvl);
        }
    } else {
        // Non-placeholder shapes: master otherStyle acts as fallback, and the shape's own
        // <p:style><a:fontRef> overrides defaultTextStyle/otherStyle (while still overridden by
        // shape lstStyle, paragraph pPr/defRPr, and explicit run rPr).
        if let Some(mts) = ctx.master_tx_style {
            apply_style_level(&mut out, mts, lvl);
        }
        apply_shape_style_font_ref(&mut out, ctx.style);
    }
    // Shape txBody lstStyle
    apply_style_level(&mut out, shape_lst_style, lvl);
    // Explicit paragraph pPr
    merge_para_props(&mut out, para_ppr);
    out
}
