//! PPTX TextBox layout engine: insets, wrapping, CJK+Latin line breaking, bullets (char,
//! auto-number, picture `buBlip`), explicit tab stops (`tabLst` + `<a:tab/>`), negative `spc`,
//! OMML math (`<m:oMath>` / `<m:oMathPara>`), WordArt text warp (`prstTxWarp`),
//! line/paragraph/character spacing, multi-column flow, vertical text, and AutoFit
//! (`noAutofit`, `spAutoFit`, `normAutofit`).

use crate::geometry::{affine_rotation_deg, emu_to_pt, is_pure_translation, rot_60k_to_deg};
use crate::model::{
    AutoFitMode, BodyProps, BulletSpec, EffectList, LaidOutChar, LaidOutTextLine, PptxFill,
    RunProps, SpacingValue, TabStopAlign, TabStopDef, TextAlign, TextAnchor, TextBody, TextVert,
    TextWrap, ThemeData,
};
use crate::theme::{
    InheritedShapeContext, merge_run_props, resolve_color, resolve_fill, resolve_line,
    resolve_para_props_chain, resolve_theme_font_for_char,
};
use oxpage_font::{FontManager, FontOutlineOp, is_cjk_char};
use oxpage_math::{MathBox, MathStyleLevel, layout_omml};
use oxpage_model::{
    Affine2D, FillStyle, PathOp, Rgba, SceneCmd, SceneEffect, SceneText, StrokeStyle,
    compute_path_bbox,
};
use std::collections::HashMap;
use std::f64::consts::PI;

/// Default OOXML DrawingML text body insets: 91440 EMU (7.2 pt) left/right, 45720 EMU (3.6 pt) top/bottom.
pub const DEFAULT_LR_INS_EMU: i64 = 91440;
pub const DEFAULT_TB_INS_EMU: i64 = 45720;
/// Default OOXML tab interval: 914400 EMU = 1 inch = 72 pt.
pub const DEFAULT_TAB_SZ_EMU: i64 = 914_400;

#[derive(Debug, Clone)]
pub struct LayoutTextResult {
    pub cmds: Vec<SceneCmd>,
    pub lines: Vec<LaidOutTextLine>,
    pub content_height_pt: f64,
    pub used_font_scale: f64,
    pub used_ln_spc_reduction: f64,
    pub adjusted_box_height_pt: f64,
}

#[derive(Debug, Clone)]
struct ResolvedChar {
    ch: char,
    font: String,
    size_pt: f64,
    color: Rgba,
    bold: bool,
    italic: bool,
    underline: bool,
    underline_style: Option<String>,
    underline_color: Option<Rgba>,
    strike_kind: u8, // 0 = none, 1 = single, 2 = double
    adv_pt: f64,
    glyph_adv_pt: f64,
    char_spc_pt: f64,
    kern_pt: f64,
    ascent_pt: f64,
    descent_pt: f64,
    single_line_h_pt: f64,
    baseline_shift_pt: f64,
    is_tab: bool,
    math_box: Option<MathBox>,
    /// Non-zero id grouping characters from a single rich WordArt run (`gradFill` / `ln` / `effectLst`).
    rich_run_id: u32,
    rich_fill: Option<FillStyle>,
    rich_outline: Option<StrokeStyle>,
    rich_effects: Vec<SceneEffect>,
}

fn build_run_scene_effects(
    effects: &EffectList,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> Vec<SceneEffect> {
    let mut out = Vec::new();
    if let Some(ref shdw) = effects.outer_shadow {
        out.push(SceneEffect::OuterShadow {
            blur_pt: emu_to_pt(shdw.blur_rad_emu).max(0.0),
            dist_pt: emu_to_pt(shdw.dist_emu).max(0.0),
            dir_deg: shdw.dir_60k as f64 / 60000.0,
            color: shdw
                .color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(0, 0, 0, 102)),
        });
    }
    if let Some(ref shdw) = effects.inner_shadow {
        out.push(SceneEffect::InnerShadow {
            blur_pt: emu_to_pt(shdw.blur_rad_emu).max(0.0),
            dist_pt: emu_to_pt(shdw.dist_emu).max(0.0),
            dir_deg: shdw.dir_60k as f64 / 60000.0,
            color: shdw
                .color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(0, 0, 0, 128)),
        });
    }
    if let Some(ref glow) = effects.glow {
        out.push(SceneEffect::Glow {
            rad_pt: emu_to_pt(glow.rad_emu).max(0.0),
            color: glow
                .color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(255, 192, 0, 128)),
        });
    }
    if let Some(se_emu) = effects.soft_edge_emu {
        out.push(SceneEffect::SoftEdge {
            rad_pt: emu_to_pt(se_emu).max(0.0),
        });
    }
    if let Some(ref refl) = effects.reflection {
        out.push(SceneEffect::Reflection {
            blur_pt: emu_to_pt(refl.blur_rad_emu).max(0.0),
            dist_pt: emu_to_pt(refl.dist_emu).max(0.0),
            start_alpha: refl.start_alpha,
            end_alpha: refl.end_alpha,
            fade_dir_deg: refl.fade_dir_60k as f64 / 60000.0,
        });
    }
    out
}

#[derive(Debug, Clone)]
struct WrappedLine {
    chars: Vec<ResolvedChar>,
    bullet_chars: Vec<ResolvedChar>,
    bullet_image: Option<(String, f64)>,
    bullet_x_pt: f64,
    text_x_pt: f64,
    align: TextAlign,
    is_last_in_para: bool,
    line_height_pt: f64,
    baseline_off_pt: f64,
    spc_bef_pt: f64,
    spc_aft_pt: f64,
    max_font_size_pt: f64,
    tab_stops: Vec<TabStopDef>,
    def_tab_sz_pt: f64,
}

fn format_auto_num(scheme: &str, n: usize) -> String {
    match scheme {
        "arabicPeriod" => format!("{n}."),
        "arabicParenR" => format!("{n})"),
        "arabicParenBoth" => format!("({n})"),
        "arabicPlain" => format!("{n}"),
        "alphaLcPeriod" => format!("{}.", index_to_alpha(n, false)),
        "alphaUcPeriod" => format!("{}.", index_to_alpha(n, true)),
        "alphaLcParenR" => format!("{})", index_to_alpha(n, false)),
        "alphaUcParenR" => format!("{})", index_to_alpha(n, true)),
        "romanLcPeriod" => format!("{}.", index_to_roman(n).to_ascii_lowercase()),
        "romanUcPeriod" => format!("{}.", index_to_roman(n)),
        "ea1ChsPeriod" | "ea1ChsPlain" => format!("{}、", index_to_cjk_num(n)),
        _ => format!("{n}."),
    }
}

fn index_to_alpha(n: usize, upper: bool) -> String {
    if n == 0 {
        return String::from("a");
    }
    let idx = ((n - 1) % 26) as u8;
    let base = if upper { b'A' } else { b'a' };
    ((base + idx) as char).to_string()
}

fn index_to_roman(mut n: usize) -> String {
    if n == 0 {
        return String::from("I");
    }
    let table = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(v, sym) in &table {
        while n >= v {
            out.push_str(sym);
            n -= v;
        }
    }
    out
}

fn index_to_cjk_num(n: usize) -> String {
    const DIGITS: [&str; 10] = ["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    if n < 10 {
        DIGITS[n].to_string()
    } else if n < 20 {
        if n == 10 {
            "十".to_string()
        } else {
            format!("十{}", DIGITS[n % 10])
        }
    } else {
        format!("{n}")
    }
}

fn is_kinsoku_no_start(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。'
            | '、'
            | '；'
            | '：'
            | '！'
            | '？'
            | '）'
            | '》'
            | '】'
            | '」'
            | '』'
            | '〉'
            | '〕'
            | '”'
            | '’'
            | '.'
            | ','
            | ';'
            | ':'
            | '!'
            | '?'
            | ')'
            | ']'
    )
}

fn resolve_char_font(rpr: &RunProps, ch: char, theme: &ThemeData) -> String {
    let is_zh_lang = rpr
        .lang
        .as_deref()
        .is_some_and(|l| l.len() >= 2 && l[..2].eq_ignore_ascii_case("zh"));
    let u = ch as u32;
    let is_zh_ea_symbol = is_zh_lang && matches!(u, 0x2010..=0x27FF);
    let raw = if is_cjk_char(ch) || is_zh_ea_symbol {
        rpr.ea_font
            .as_deref()
            .or(rpr.latin_font.as_deref())
            .unwrap_or("+mn-ea")
    } else {
        // ECMA-376 §21.1.2.3.7: Latin characters use `<a:latin>` (inheriting theme minor Latin
        // `+mn-lt` when omitted), never falling back to an East Asian `<a:ea>` typeface.
        rpr.latin_font.as_deref().unwrap_or("+mn-lt")
    };
    resolve_theme_font_for_char(raw, ch, rpr.lang.as_deref(), theme)
}

fn effective_run_size_pt(rpr: &RunProps, font_scale: f64) -> f64 {
    let base_size_pt = rpr
        .size_hundredths_pt
        .map(|s| f64::from(s) / 100.0)
        .unwrap_or(18.0)
        .max(1.0);
    // PresentationML quantizes scaled font sizes under normAutofit to integer points (round half away from zero).
    if (font_scale - 1.0).abs() > 1e-6 {
        (base_size_pt * font_scale).round().max(1.0)
    } else {
        base_size_pt.max(1.0)
    }
}

fn measure_chars(
    text: &str,
    rpr: &RunProps,
    font_scale: f64,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
    fonts: &mut FontManager,
) -> Vec<ResolvedChar> {
    let base_size_pt = effective_run_size_pt(rpr, font_scale);
    let baseline_pct = rpr.baseline_pct.unwrap_or(0);
    let (size_pt, baseline_shift_pt) = if baseline_pct != 0 {
        let sub_sz = (base_size_pt * 0.66).max(1.0);
        // DrawingML `baseline` is in 1/1000 percent: positive = superscript (up = -y),
        // negative = subscript (down = +y).
        let shift_y = -(f64::from(baseline_pct) / 100_000.0) * base_size_pt;
        (sub_sz, shift_y)
    } else {
        (base_size_pt, 0.0)
    };
    let bold = rpr.bold.unwrap_or(false);
    let italic = rpr.italic.unwrap_or(false);
    let underline = rpr.underline.unwrap_or(false);
    let underline_style = rpr.underline_style.clone();
    let underline_color = rpr
        .underline_color
        .as_ref()
        .map(|c| resolve_color(c, theme, clr_map));
    let strike_kind = match rpr.strike.as_deref() {
        Some("dblStrike") => 2,
        Some("sngStrike") => 1,
        _ => 0,
    };
    let char_spc_pt = rpr
        .spc_hundredths_pt
        .map(|s| f64::from(s) / 100.0)
        .unwrap_or(0.0);
    let color = rpr
        .color
        .as_ref()
        .map(|c| resolve_color(c, theme, clr_map))
        .unwrap_or(Rgba::BLACK);

    // PDF-to-PPTX converters frequently emit whitespace-only padding runs with strongly
    // negative `spc` (e.g. `spc="-1185"` on `'  \u{3000}\u{3000}\u{3000}      '` at 36pt) to
    // collapse excess padding whitespace down to zero width.
    let collapse_neg_ws_run = char_spc_pt <= -5.0
        && -char_spc_pt >= size_pt * 0.25
        && !text.is_empty()
        && text.chars().all(|c| c == ' ' || c == '\u{3000}');

    let sz_hundredths = (size_pt * 100.0).round() as i32;
    let kerning_enabled = match rpr.kern_hundredths_pt {
        Some(0) => false,
        Some(min_k) => sz_hundredths >= min_k,
        None => true,
    };

    let upper_buf;
    let text = if rpr.cap.as_deref() == Some("all") {
        upper_buf = text.to_uppercase();
        upper_buf.as_str()
    } else {
        text
    };

    let rich_fill = rpr.fill.as_ref().and_then(|f| match f {
        PptxFill::LinearGradient { .. }
        | PptxFill::RadialGradient { .. }
        | PptxFill::PathGradient { .. }
        | PptxFill::Pattern { .. } => {
            let resolved = resolve_fill(f, theme, clr_map);
            if matches!(resolved, FillStyle::None) {
                None
            } else {
                Some(resolved)
            }
        }
        _ => None,
    });
    let rich_outline = rpr
        .outline
        .as_ref()
        .and_then(|ln| resolve_line(ln, None, theme, clr_map));
    let rich_effects = rpr
        .effects
        .as_ref()
        .map(|el| build_run_scene_effects(el, theme, clr_map))
        .unwrap_or_default();

    let mut out: Vec<ResolvedChar> = Vec::with_capacity(text.chars().count());
    let mut prev_font_family: Option<String> = None;
    for ch in text.chars() {
        let is_tab = ch == '\t';
        let font_name = resolve_char_font(rpr, ch, theme);
        let lookup_ch = if is_tab { ' ' } else { ch };
        let prefer_cjk = is_cjk_char(lookup_ch) || oxpage_font::is_cjk_family_name(&font_name);
        // Line-height metrics come from the run's PRIMARY font so symbol fallbacks (e.g.
        // Segoe UI Symbol 1.33x or Cambria Math) never inflate paragraph line spacing.
        let primary_font = fonts.resolve(&font_name, bold, italic, prefer_cjk);
        let loaded = fonts.resolve_for_char(&font_name, bold, italic, lookup_ch);
        let (_, adv) = loaded.compensated_advance_pt(&font_name, lookup_ch, size_pt);
        // When `baseline != 0`, DrawingML scales the glyph to `size_pt` (0.66x); use that
        // effective visual size for vertical metrics so a superscript/subscript run or
        // `sz="5250" baseline="5000"` run does not inflate line height to the unscaled `base_size_pt`.
        let metric_sz_pt = size_pt;
        let vm = primary_font.vertical_metrics(metric_sz_pt);
        // PresentationML Presentation uses 1.20x em-square single-line height for CJK fonts (verified
        // SimSun/SimHei/YaHei 12pt->14.4pt, 16pt->19.2pt, 24pt->28.8pt; do NOT multiply YaHei's
        // 1.32x winAscent+winDescent by 1.20 again).
        let (ascent_pt, single_line_h_pt) = if primary_font.is_cjk_family {
            let upm = f64::from(primary_font.units_per_em).max(1.0);
            let raw_asc = (f64::from(primary_font.win_ascent) / upm) * metric_sz_pt;
            let raw_desc = (f64::from(primary_font.win_descent) / upm) * metric_sz_pt;
            let raw_h = (raw_asc + raw_desc).max(1e-3);
            let sh = metric_sz_pt * 1.20;
            let asc = if raw_h <= metric_sz_pt * 1.05 {
                raw_asc + (sh - raw_h) * 0.45
            } else {
                (raw_asc / raw_h) * sh
            };
            (asc, sh)
        } else if !primary_font.use_typo_metrics && vm.single_line_h_pt > metric_sz_pt * 1.20 {
            // PresentationML Presentation uses 1.20x single-line height for standard Office Latin fonts
            // (e.g. Calibri whose OS/2 winAscent+winDescent is 1.2207x vs 1.20x in PresentationML).
            let sh = metric_sz_pt * 1.20;
            let asc = (vm.ascent_pt / vm.single_line_h_pt.max(1e-6)) * sh;
            (asc, sh)
        } else {
            (vm.ascent_pt, vm.single_line_h_pt)
        };
        let eff_adv = if is_tab {
            adv.max(4.0)
        } else if collapse_neg_ws_run {
            0.0
        } else {
            (adv + char_spc_pt).max(0.0)
        };
        let glyph_adv = if ch.is_whitespace() { eff_adv } else { adv };

        // Apply OpenType GPOS / kern pair kerning to the previous character when both
        // characters resolve to the same loaded font family.
        if kerning_enabled
            && !collapse_neg_ws_run
            && !is_tab
            && let Some(prev) = out.last_mut()
            && !prev.is_tab
            && prev_font_family.as_deref() == Some(loaded.family.as_str())
        {
            let k = loaded.compensated_kerning_pt(&font_name, prev.ch, ch, size_pt);
            if k.abs() > 1e-4 {
                prev.adv_pt = (prev.adv_pt + k).max(0.0);
                prev.kern_pt = k;
            }
        }
        prev_font_family = if is_tab {
            None
        } else {
            Some(loaded.family.clone())
        };

        out.push(ResolvedChar {
            ch,
            font: font_name,
            size_pt,
            color,
            bold,
            italic,
            underline,
            underline_style: underline_style.clone(),
            underline_color,
            strike_kind,
            adv_pt: eff_adv,
            glyph_adv_pt: glyph_adv,
            char_spc_pt,
            kern_pt: 0.0,
            ascent_pt,
            descent_pt: (single_line_h_pt - ascent_pt).max(0.0),
            single_line_h_pt,
            baseline_shift_pt,
            is_tab,
            math_box: None,
            rich_run_id: 0,
            rich_fill: rich_fill.clone(),
            rich_outline: rich_outline.clone(),
            rich_effects: rich_effects.clone(),
        });
    }
    out
}

/// Compute the advance width for a tab character at `cur_x_pt` (relative to column left),
/// considering explicit `<a:tabLst>` stops (`Left`, `Center`, `Right`, `Decimal`) or `def_tab_sz_pt`.
fn compute_tab_advance(
    cur_x_pt: f64,
    following_chars: &[ResolvedChar],
    tab_stops: &[TabStopDef],
    def_tab_sz_pt: f64,
) -> f64 {
    let next_explicit = tab_stops
        .iter()
        .map(|ts| (emu_to_pt(ts.pos_emu), ts.align))
        .find(|&(pos, _)| pos > cur_x_pt + 0.01);

    let (target_pos, align) = match next_explicit {
        Some(pair) => pair,
        None => {
            let step = def_tab_sz_pt.max(8.0);
            let next_pos = ((cur_x_pt / step).floor() + 1.0) * step;
            (next_pos, TabStopAlign::Left)
        }
    };

    // Measure text segment following this tab up to the next tab (for Center/Right/Decimal alignment)
    let seg_end = following_chars
        .iter()
        .position(|c| c.is_tab)
        .unwrap_or(following_chars.len());
    let seg = &following_chars[..seg_end];

    let target_start_x = match align {
        TabStopAlign::Left => target_pos,
        TabStopAlign::Right => {
            let seg_w: f64 = seg.iter().map(|c| c.adv_pt).sum();
            (target_pos - seg_w).max(cur_x_pt)
        }
        TabStopAlign::Center => {
            let seg_w: f64 = seg.iter().map(|c| c.adv_pt).sum();
            (target_pos - seg_w * 0.5).max(cur_x_pt)
        }
        TabStopAlign::Decimal => {
            let dec_idx = seg
                .iter()
                .position(|c| c.ch == '.' || c.ch == '。')
                .unwrap_or(seg.len());
            let pre_w: f64 = seg[..dec_idx].iter().map(|c| c.adv_pt).sum();
            (target_pos - pre_w).max(cur_x_pt)
        }
    };

    (target_start_x - cur_x_pt).max(0.0)
}

/// Resolve tab advance widths across all tabs in a wrapped line in-place.
fn resolve_line_tabs(
    chars: &mut [ResolvedChar],
    line_start_x_pt: f64,
    tab_stops: &[TabStopDef],
    def_tab_sz_pt: f64,
) {
    let mut cur_x = line_start_x_pt;
    for i in 0..chars.len() {
        if chars[i].is_tab {
            let adv = compute_tab_advance(cur_x, &chars[i + 1..], tab_stops, def_tab_sz_pt);
            chars[i].adv_pt = adv;
            chars[i].glyph_adv_pt = adv;
            cur_x += adv;
        } else {
            cur_x += chars[i].adv_pt;
        }
    }
}

/// Lay out paragraphs into wrapped lines for a given column width, font scale, and line-spacing reduction.
#[allow(clippy::too_many_arguments)]
fn layout_paragraphs_pass(
    tb: &TextBody,
    ctx: &InheritedShapeContext<'_>,
    col_width_pt: f64,
    wrap_mode: TextWrap,
    font_scale: f64,
    ln_spc_reduction: f64,
    slide_num: usize,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
    fonts: &mut FontManager,
) -> (Vec<WrappedLine>, f64) {
    let mut lines: Vec<WrappedLine> = Vec::new();
    let mut autonum_counters: HashMap<usize, usize> = HashMap::new();
    let mut next_rich_run_id: u32 = 1;

    for (p_idx, para) in tb.paragraphs.iter().enumerate() {
        let lvl = para.ppr.lvl.unwrap_or(0);
        let eff_ppr = resolve_para_props_chain(ctx, &tb.lst_style, &para.ppr, lvl);
        let align = eff_ppr.algn.unwrap_or(TextAlign::Left);

        let mar_l = eff_ppr.mar_l_emu.map(emu_to_pt).unwrap_or(0.0).max(0.0);
        let mar_r = eff_ppr.mar_r_emu.map(emu_to_pt).unwrap_or(0.0).max(0.0);
        let indent = eff_ppr.indent_emu.map(emu_to_pt).unwrap_or(0.0);
        let first_x = (mar_l + indent).max(0.0);
        let cont_x = mar_l;
        let def_tab_sz_pt =
            emu_to_pt(eff_ppr.def_tab_sz_emu.unwrap_or(DEFAULT_TAB_SZ_EMU)).max(8.0);

        // Build bullet prefix (char, auto-number, or picture blip)
        let has_content = para
            .runs
            .iter()
            .any(|r| !r.text.is_empty() || r.is_break || r.is_tab || r.math.is_some());
        let mut bullet_image: Option<(String, f64)> = None;
        let bullet_text: Option<String> = match &eff_ppr.bullet {
            Some(BulletSpec::Char(ch)) if has_content && !ch.is_empty() => Some(ch.clone()),
            Some(BulletSpec::AutoNum { scheme, start_at }) if has_content => {
                let cnt = autonum_counters
                    .entry(lvl)
                    .and_modify(|v| *v += 1)
                    .or_insert((*start_at).max(1));
                Some(format_auto_num(scheme, *cnt))
            }
            Some(BulletSpec::Blip { media_key }) if has_content && !media_key.is_empty() => {
                let mut rpr_sz = eff_ppr.def_rpr.clone();
                if let Some(first_run) = para.runs.first() {
                    merge_run_props(&mut rpr_sz, &first_run.rpr);
                }
                let sz = (effective_run_size_pt(&rpr_sz, font_scale) * 0.85).max(4.0);
                bullet_image = Some((media_key.clone(), sz));
                None
            }
            _ => {
                autonum_counters.remove(&lvl);
                None
            }
        };

        let mut bullet_rpr = eff_ppr.def_rpr.clone();
        if let Some(first_run) = para.runs.first() {
            merge_run_props(&mut bullet_rpr, &first_run.rpr);
        }
        if let Some(ref bf) = eff_ppr.bullet_font {
            bullet_rpr.latin_font = Some(bf.clone());
            bullet_rpr.ea_font = Some(bf.clone());
        }
        if let Some(ref bc) = eff_ppr.bullet_color {
            bullet_rpr.color = Some(bc.clone());
        }
        let bullet_chars = bullet_text
            .as_deref()
            .map(|bt| measure_chars(bt, &bullet_rpr, font_scale, theme, clr_map, fonts))
            .unwrap_or_default();

        // Split paragraph runs into explicit-break segments
        let mut segments: Vec<Vec<ResolvedChar>> = vec![Vec::new()];
        for run in &para.runs {
            if run.is_break {
                segments.push(Vec::new());
                continue;
            }
            let mut rpr = eff_ppr.def_rpr.clone();
            merge_run_props(&mut rpr, &run.rpr);

            if let Some(ref omml) = run.math {
                if rpr.size_hundredths_pt.is_none() {
                    rpr.size_hundredths_pt = para.end_rpr.size_hundredths_pt;
                }
                if rpr.color.is_none() {
                    rpr.color = para.end_rpr.color.clone();
                }
                let sz = effective_run_size_pt(&rpr, font_scale);
                let color = rpr
                    .color
                    .as_ref()
                    .map(|c| resolve_color(c, theme, clr_map))
                    .unwrap_or(Rgba::BLACK);
                let style_lvl = MathStyleLevel::Text;
                let mbox = layout_omml(omml, sz, style_lvl, fonts);
                // Inline OMML boxes carry Cambria Math's standard 1.20x single-line height
                // factor on top of the tight formula ink box, matching PresentationML's line height
                // when percentage `lnSpc` scales lines containing stacked fractions.
                let single_h = ((mbox.ascent_pt + mbox.descent_pt) * 1.20).max(sz * 1.20);
                let math_rc = ResolvedChar {
                    ch: '\u{FFFC}',
                    font: "Cambria Math".to_string(),
                    size_pt: sz,
                    color,
                    bold: rpr.bold.unwrap_or(false),
                    italic: rpr.italic.unwrap_or(false),
                    underline: false,
                    underline_style: None,
                    underline_color: None,
                    strike_kind: 0,
                    adv_pt: mbox.width_pt,
                    glyph_adv_pt: mbox.width_pt,
                    char_spc_pt: 0.0,
                    kern_pt: 0.0,
                    ascent_pt: mbox.ascent_pt.max(sz * 0.8),
                    descent_pt: mbox.descent_pt,
                    single_line_h_pt: single_h,
                    baseline_shift_pt: 0.0,
                    is_tab: false,
                    math_box: Some(mbox),
                    rich_run_id: 0,
                    rich_fill: None,
                    rich_outline: None,
                    rich_effects: Vec::new(),
                };
                if let Some(seg) = segments.last_mut() {
                    seg.push(math_rc);
                }
                continue;
            }

            let slide_num_buf;
            let text_str = if run.field_type.as_deref() == Some("slidenum") {
                slide_num_buf = slide_num.to_string();
                slide_num_buf.as_str()
            } else if run.is_tab && run.text.is_empty() {
                "\t"
            } else {
                run.text.as_str()
            };
            let mut measured = measure_chars(text_str, &rpr, font_scale, theme, clr_map, fonts);
            if measured.first().is_some_and(|c| {
                c.rich_fill.is_some() || c.rich_outline.is_some() || !c.rich_effects.is_empty()
            }) {
                let rid = next_rich_run_id;
                next_rich_run_id = next_rich_run_id.saturating_add(1).max(1);
                for mc in &mut measured {
                    mc.rich_run_id = rid;
                }
            }
            if let Some(seg) = segments.last_mut() {
                seg.extend(measured);
            }
        }

        // Default metrics for empty paragraph (PresentationML 1.20x CJK single-line height)
        let mut empty_rpr = eff_ppr.def_rpr.clone();
        merge_run_props(&mut empty_rpr, &para.end_rpr);
        let raw_default_size_pt = effective_run_size_pt(&empty_rpr, font_scale);
        let default_size_pt = if empty_rpr.baseline_pct.unwrap_or(0) != 0 {
            (raw_default_size_pt * 0.66).max(1.0)
        } else {
            raw_default_size_pt
        };
        let def_font_name = resolve_char_font(&empty_rpr, 'A', theme);
        let def_prefer_cjk = oxpage_font::is_cjk_family_name(&def_font_name);
        let def_loaded = fonts.resolve(&def_font_name, false, false, def_prefer_cjk);
        let def_vm = def_loaded.vertical_metrics(default_size_pt.max(1.0));
        let (def_ascent_pt, def_single_h_pt) = if def_loaded.is_cjk_family {
            let sz = default_size_pt.max(1.0);
            let upm = f64::from(def_loaded.units_per_em).max(1.0);
            let raw_asc = (f64::from(def_loaded.win_ascent) / upm) * sz;
            let raw_desc = (f64::from(def_loaded.win_descent) / upm) * sz;
            let raw_h = (raw_asc + raw_desc).max(1e-3);
            let sh = sz * 1.20;
            let asc = if raw_h <= sz * 1.05 {
                raw_asc + (sh - raw_h) * 0.45
            } else {
                (raw_asc / raw_h) * sh
            };
            (asc, sh)
        } else if !def_loaded.use_typo_metrics
            && def_vm.single_line_h_pt > default_size_pt.max(1.0) * 1.20
        {
            let sh = default_size_pt.max(1.0) * 1.20;
            let asc = (def_vm.ascent_pt / def_vm.single_line_h_pt.max(1e-6)) * sh;
            (asc, sh)
        } else {
            (def_vm.ascent_pt, def_vm.single_line_h_pt)
        };

        let bullet_reserved_w = if !bullet_chars.is_empty() {
            bullet_chars.iter().map(|c| c.adv_pt).sum::<f64>() + 4.0
        } else if let Some((_, bsz)) = bullet_image {
            bsz + 4.0
        } else {
            0.0
        };

        let mut para_lines: Vec<(Vec<ResolvedChar>, bool)> = Vec::new();
        let mut is_first_line_of_para = true;

        for (seg_idx, seg) in segments.iter().enumerate() {
            let is_last_seg = seg_idx + 1 == segments.len();
            if seg.is_empty() {
                para_lines.push((Vec::new(), is_last_seg));
                is_first_line_of_para = false;
                continue;
            }

            let compute_start_x = |first: bool| -> f64 {
                if first {
                    if bullet_reserved_w > 0.0 {
                        cont_x.max(first_x + bullet_reserved_w)
                    } else {
                        first_x
                    }
                } else {
                    cont_x
                }
            };

            if wrap_mode == TextWrap::None {
                let mut slice = seg.clone();
                let sx = compute_start_x(is_first_line_of_para);
                resolve_line_tabs(&mut slice, sx, &eff_ppr.tab_stops, def_tab_sz_pt);
                para_lines.push((slice, is_last_seg));
                is_first_line_of_para = false;
                continue;
            }

            let mut idx = 0;
            while idx < seg.len() {
                let start_x = compute_start_x(is_first_line_of_para);
                let avail_w = (col_width_pt - start_x - mar_r).max(8.0);

                let mut cur_w = 0.0;
                let mut end = idx;
                let mut last_break: Option<usize> = None;

                while end < seg.len() {
                    let ch = seg[end].ch;
                    let w = if seg[end].is_tab {
                        compute_tab_advance(
                            start_x + cur_w,
                            &seg[end + 1..],
                            &eff_ppr.tab_stops,
                            def_tab_sz_pt,
                        )
                    } else {
                        seg[end].adv_pt
                    };
                    let ink_w = if seg[end].is_tab {
                        w
                    } else {
                        w.max(seg[end].glyph_adv_pt)
                    };

                    let hang_allow = match ch {
                        ' ' => ink_w,
                        '。' | '，' | '、' | '；' | '：' | '！' | '？' | '」' | '』' | '）'
                        | '】' | '》' | '.' | ',' | ';' | ':' => ink_w,
                        _ => 0.0,
                    };
                    if end > idx && cur_w + ink_w - hang_allow > avail_w + 0.01 {
                        break;
                    }
                    cur_w += w;
                    end += 1;

                    // Record legal break opportunities after this char
                    if ch.is_whitespace() || ch == '-' || ch == '/' {
                        last_break = Some(end);
                    } else if is_cjk_char(ch) {
                        if end < seg.len() && !is_kinsoku_no_start(seg[end].ch) {
                            last_break = Some(end);
                        }
                    } else if end < seg.len()
                        && is_cjk_char(seg[end].ch)
                        && !is_kinsoku_no_start(seg[end].ch)
                    {
                        last_break = Some(end);
                    }
                }

                // Ensure forward progress
                if end == idx {
                    end = (idx + 1).min(seg.len());
                } else if end < seg.len()
                    && let Some(brk) = last_break
                    && brk > idx
                {
                    end = brk;
                }

                let mut slice = seg[idx..end].to_vec();
                let is_last_line_of_seg = end >= seg.len();
                if !is_last_line_of_seg {
                    while slice.last().is_some_and(|c| c.ch == ' ') {
                        slice.pop();
                    }
                    // Consume any contiguous break spaces so they never leak as leading indentation
                    // onto the start of the wrapped continuation line.
                    while end < seg.len() && seg[end].ch == ' ' {
                        end += 1;
                    }
                }
                resolve_line_tabs(&mut slice, start_x, &eff_ppr.tab_stops, def_tab_sz_pt);
                para_lines.push((slice, is_last_seg && is_last_line_of_seg));
                is_first_line_of_para = false;
                idx = end;
            }
        }

        let para_line_count = para_lines.len();
        for (li, (lchars, is_last)) in para_lines.into_iter().enumerate() {
            let max_single_h = lchars
                .iter()
                .map(|c| c.single_line_h_pt)
                .fold(0.0_f64, f64::max);
            let max_text_single_h = lchars
                .iter()
                .filter(|c| c.math_box.is_none())
                .map(|c| c.single_line_h_pt)
                .fold(0.0_f64, f64::max);
            let max_ascent = lchars.iter().map(|c| c.ascent_pt).fold(0.0_f64, f64::max);
            let max_text_ascent = lchars
                .iter()
                .filter(|c| c.math_box.is_none())
                .map(|c| c.ascent_pt)
                .fold(0.0_f64, f64::max);
            let max_math_single_h = lchars
                .iter()
                .filter(|c| c.math_box.is_some())
                .map(|c| c.single_line_h_pt)
                .fold(0.0_f64, f64::max);
            let max_math_descent = lchars
                .iter()
                .filter(|c| c.math_box.is_some())
                .map(|c| c.descent_pt)
                .fold(0.0_f64, f64::max);
            let max_sz = lchars.iter().map(|c| c.size_pt).fold(0.0_f64, f64::max);

            let base_single_h = if max_single_h > 0.0 {
                max_single_h
            } else {
                def_single_h_pt
            };
            let ln_spc_base = if max_text_single_h > 0.0 {
                max_text_single_h
            } else {
                base_single_h
            };
            let base_ascent = if max_ascent > 0.0 {
                max_ascent
            } else {
                def_ascent_pt
            };
            let text_ascent = if max_text_ascent > 0.0 {
                max_text_ascent
            } else {
                base_ascent
            };
            let eff_max_sz = if max_sz > 0.0 {
                max_sz
            } else {
                default_size_pt
            };

            let raw_line_height_pt = match eff_ppr.ln_spc {
                Some(SpacingValue::Pts(pts)) => {
                    (pts * (1.0 - ln_spc_reduction)).max(eff_max_sz * 0.8)
                }
                Some(SpacingValue::Pct(pct)) => {
                    let eff_pct = (pct - ln_spc_reduction).max(0.6);
                    if max_math_single_h > 0.0 {
                        // In PresentationML, percentage line spacing scales the full line
                        // height including inline OMML boxes (`base_single_h`), keeping
                        // stacked-fraction lines aligned with surrounding slide objects.
                        base_single_h * eff_pct
                    } else {
                        ln_spc_base * eff_pct
                    }
                }
                None => (ln_spc_base * (1.0 - ln_spc_reduction).max(0.6)).max(max_math_single_h),
            };
            // PresentationML distributes explicit `lnSpc` (`spcPct`/`spcPts`) expansion/compression 5/6
            // above the baseline and 1/6 below, while `normAutofit` `lnSpcReduction` pulls the
            // full reduction above the baseline.
            let baseline_off_pt = if max_math_single_h > 0.0 {
                let extra_above = (raw_line_height_pt - base_single_h).max(0.0) * (5.0 / 6.0);
                (base_ascent + extra_above).max(text_ascent)
            } else if ln_spc_reduction > 1e-6 {
                let raw_extra_lead = raw_line_height_pt - ln_spc_base;
                (text_ascent + raw_extra_lead).max(0.0)
            } else {
                let raw_extra_lead = raw_line_height_pt - ln_spc_base;
                (text_ascent + raw_extra_lead * (5.0 / 6.0)).max(0.0)
            };
            let line_height_pt = if max_math_descent > 0.0 {
                raw_line_height_pt.max(baseline_off_pt + max_math_descent)
            } else {
                raw_line_height_pt
            };

            let spc_bef_pt = if li == 0 && p_idx > 0 {
                match eff_ppr.spc_bef {
                    Some(SpacingValue::Pts(pts)) => pts * font_scale,
                    Some(SpacingValue::Pct(pct)) => base_single_h * pct,
                    None => 0.0,
                }
            } else {
                0.0
            };

            let spc_aft_pt = if li + 1 == para_line_count && p_idx + 1 < tb.paragraphs.len() {
                match eff_ppr.spc_aft {
                    Some(SpacingValue::Pts(pts)) => pts * font_scale,
                    Some(SpacingValue::Pct(pct)) => base_single_h * pct,
                    None => 0.0,
                }
            } else {
                0.0
            };

            let line_bullets = if li == 0 {
                bullet_chars.clone()
            } else {
                Vec::new()
            };
            let line_bullet_img = if li == 0 { bullet_image.clone() } else { None };
            let text_x_pt = if li == 0 {
                if bullet_reserved_w > 0.0 {
                    cont_x.max(first_x + bullet_reserved_w)
                } else {
                    first_x
                }
            } else {
                cont_x
            };

            lines.push(WrappedLine {
                chars: lchars,
                bullet_chars: line_bullets,
                bullet_image: line_bullet_img,
                bullet_x_pt: first_x,
                text_x_pt,
                align,
                is_last_in_para: is_last,
                line_height_pt,
                baseline_off_pt,
                spc_bef_pt,
                spc_aft_pt,
                max_font_size_pt: eff_max_sz,
                tab_stops: eff_ppr.tab_stops.clone(),
                def_tab_sz_pt,
            });
        }
    }

    let total_h: f64 = lines
        .iter()
        .map(|l| l.spc_bef_pt + l.line_height_pt + l.spc_aft_pt)
        .sum();
    (lines, total_h)
}

/// Compute per-character WordArt warp affine transform around `(char_cx, y_base)`.
/// `u` is normalized horizontal position in `[-1.0, 1.0]`.
fn wordart_char_affine(
    preset: &str,
    u: f64,
    line_w: f64,
    font_sz: f64,
    char_cx: f64,
    y_base: f64,
) -> Affine2D {
    let amp = (line_w * 0.14).clamp(font_sz * 0.35, font_sz * 2.2);
    let mut dx = 0.0;
    let mut dy = 0.0;
    let mut rot_deg = 0.0;
    let mut sx = 1.0;
    let mut sy = 1.0;
    let mut shear_y = 0.0;

    match preset {
        "textArchUp" | "textArchUpPour" | "textCurveUp" | "textCanUp" => {
            dy = -amp * (1.0 - u * u);
            let slope = 2.0 * amp * u / (line_w * 0.5).max(1.0);
            rot_deg = slope.atan().to_degrees();
        }
        "textArchDown" | "textArchDownPour" | "textCurveDown" | "textCanDown" => {
            dy = amp * (1.0 - u * u);
            let slope = -2.0 * amp * u / (line_w * 0.5).max(1.0);
            rot_deg = slope.atan().to_degrees();
        }
        "textCircle" | "textCirclePour" | "textButton" | "textButtonPour" => {
            let r = (line_w * 0.32).max(font_sz * 1.4);
            let theta = u * PI * 0.75;
            let cx = char_cx - u * line_w * 0.5;
            let nx = cx + r * theta.sin();
            dx = nx - char_cx;
            dy = r * (1.0 - theta.cos()) - r * 0.4;
            rot_deg = theta.to_degrees();
        }
        "textWave1" | "textWave2" | "textWave4" => {
            let phase = if preset == "textWave2" {
                -u * PI
            } else {
                u * PI
            };
            dy = (amp * 0.45) * phase.sin();
            let ddy_dx = (amp * 0.45)
                * (PI / (line_w * 0.5).max(1.0))
                * phase.cos()
                * if preset == "textWave2" { -1.0 } else { 1.0 };
            rot_deg = ddy_dx.atan().to_degrees();
        }
        "textDoubleWave1" | "textDoubleWave2" => {
            let phase = u * PI * 2.0;
            dy = (amp * 0.35) * phase.sin();
            let ddy_dx = (amp * 0.35) * (2.0 * PI / (line_w * 0.5).max(1.0)) * phase.cos();
            rot_deg = ddy_dx.atan().to_degrees();
        }
        "textInflate" | "textInflateBottom" | "textInflateTop" => {
            let bulge = 1.0 - u * u;
            sy = 1.0 + 0.38 * bulge;
            dy = match preset {
                "textInflateTop" => -font_sz * 0.12 * bulge,
                "textInflateBottom" => font_sz * 0.12 * bulge,
                _ => 0.0,
            };
        }
        "textDeflate" | "textDeflateBottom" | "textDeflateTop" | "textDeflateInflate" => {
            let pinch = 1.0 - u * u;
            sy = (1.0 - 0.32 * pinch).max(0.5);
        }
        "textSlantUp" | "textFadeUp" | "textCascadeUp" => {
            let slope = 0.22;
            dy = -slope * u * (line_w * 0.35);
            shear_y = -slope;
            if preset == "textFadeUp" {
                sy = 0.75 + 0.25 * (u + 1.0) * 0.5;
            }
        }
        "textSlantDown" | "textFadeDown" | "textCascadeDown" => {
            let slope = 0.22;
            dy = slope * u * (line_w * 0.35);
            shear_y = slope;
            if preset == "textFadeDown" {
                sy = 1.0 - 0.25 * (u + 1.0) * 0.5;
            }
        }
        "textTriangle" | "textChevron" => {
            let peak = 1.0 - u.abs();
            sy = 0.8 + 0.45 * peak;
            dy = -font_sz * 0.15 * peak;
        }
        "textTriangleInverted" | "textChevronInverted" => {
            let valley = 1.0 - u.abs();
            sy = 0.8 + 0.45 * valley;
            dy = font_sz * 0.15 * valley;
        }
        _ => {
            // Subtle arch fallback for any other prstTxWarp preset
            dy = -(amp * 0.5) * (1.0 - u * u);
            sx = 1.0;
        }
    }

    let linear = Affine2D {
        a: sx,
        b: shear_y,
        c: 0.0,
        d: sy,
        tx: 0.0,
        ty: 0.0,
    };
    let rot = if rot_deg.abs() > 1e-4 {
        Affine2D::rotate_deg(rot_deg)
    } else {
        Affine2D::identity()
    };

    Affine2D::translate(char_cx + dx, y_base + dy)
        .multiply(rot)
        .multiply(linear)
        .multiply(Affine2D::translate(-char_cx, -y_base))
}

/// Edit-time iterative `a:normAutofit` state machine:
/// - `min_font_scale = 0.25`, `step_quantum = 0.025`, `ln_spc_threshold = 0.85`,
///   `ln_spc_reduction` steps `[0.10, 0.20]`.
/// - When `font_scale > 0.85`: first tries compressing line spacing `0% -> 10% -> 20%`;
///   if still overflowing, resets `ln_spc_reduction` back to `0%` and shrinks `font_scale`
///   by an area-ratio adaptive step quantized to `0.025` multiples (`>= 0.025`).
/// - When `font_scale <= 0.85`: shrinks `font_scale` directly down to `0.25` without
///   re-alternating line spacing compression.
#[allow(clippy::too_many_arguments)]
pub fn compute_norm_autofit_scale(
    tb: &TextBody,
    body_pr: &BodyProps,
    ctx: &InheritedShapeContext<'_>,
    box_w_pt: f64,
    box_h_pt: f64,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
    fonts: &mut FontManager,
) -> (f64, f64) {
    const MIN_SCALE_PERMILLE: i32 = 250; // 0.25
    const STEP_QUANTUM_PERMILLE: i32 = 25; // 0.025
    const LN_SPC_THRESHOLD_PERMILLE: i32 = 850; // 0.85

    let l_ins = emu_to_pt(body_pr.l_ins_emu.unwrap_or(DEFAULT_LR_INS_EMU)).max(0.0);
    let r_ins = emu_to_pt(body_pr.r_ins_emu.unwrap_or(DEFAULT_LR_INS_EMU)).max(0.0);
    let t_ins = emu_to_pt(body_pr.t_ins_emu.unwrap_or(DEFAULT_TB_INS_EMU)).max(0.0);
    let b_ins = emu_to_pt(body_pr.b_ins_emu.unwrap_or(DEFAULT_TB_INS_EMU)).max(0.0);
    let wrap_mode = body_pr.wrap.unwrap_or(TextWrap::Square);
    let num_col = body_pr.num_col.unwrap_or(1).max(1);
    let spc_col = emu_to_pt(body_pr.spc_col_emu.unwrap_or(0)).max(0.0);
    let vert = body_pr.vert.unwrap_or(TextVert::Horz);

    let (frame_w, frame_h, eff_l, eff_r, eff_t, eff_b) = match vert {
        TextVert::Horz => (box_w_pt, box_h_pt, l_ins, r_ins, t_ins, b_ins),
        TextVert::Vert | TextVert::EaVert | TextVert::Vert270 | TextVert::WordArtVert => {
            (box_h_pt, box_w_pt, t_ins, b_ins, l_ins, r_ins)
        }
    };
    let inner_w = (frame_w - eff_l - eff_r).max(8.0);
    let inner_h = (frame_h - eff_t - eff_b).max(8.0);
    let col_w = ((inner_w - spc_col * ((num_col - 1) as f64)) / (num_col as f64)).max(8.0);
    let capacity_h = inner_h * (num_col as f64);

    let (init_lines, init_h) = layout_paragraphs_pass(
        tb, ctx, col_w, wrap_mode, 1.0, 0.0, 1, theme, clr_map, fonts,
    );
    if init_h <= capacity_h + 0.5 {
        return (1.0, 0.0);
    }

    // Character-count-weighted average base font size (floored, >= 1.0 pt) for adaptive stepping.
    let (sum_sz, sum_cnt) = init_lines
        .iter()
        .flat_map(|l| l.chars.iter())
        .fold((0.0_f64, 0usize), |(s, n), c| (s + c.size_pt, n + 1));
    let avg_s = if sum_cnt > 0 {
        (sum_sz / sum_cnt as f64).floor().max(1.0)
    } else {
        18.0
    };
    let area_box = (col_w * capacity_h).max(1.0);

    let mut permille = 1000i32;
    let mut cur_h = init_h;
    for _ in 0..48 {
        let fs = f64::from(permille) / 1000.0;
        if permille < 1000 {
            let (_, ch) = layout_paragraphs_pass(
                tb, ctx, col_w, wrap_mode, fs, 0.0, 1, theme, clr_map, fonts,
            );
            cur_h = ch;
            if cur_h <= capacity_h + 0.5 {
                return (fs, 0.0);
            }
        }

        // Above 85% font scale, first try compressing line spacing (10% -> 20%);
        // if still overflowing, reset line spacing reduction back to 0% before shrinking font.
        if permille > LN_SPC_THRESHOLD_PERMILLE {
            for lsr in [0.10, 0.20] {
                let (_, ch) = layout_paragraphs_pass(
                    tb, ctx, col_w, wrap_mode, fs, lsr, 1, theme, clr_map, fonts,
                );
                if ch <= capacity_h + 0.5 {
                    return (fs, lsr);
                }
            }
        }

        if permille <= MIN_SCALE_PERMILLE {
            break;
        }

        // Area-ratio adaptive step quantized downward to 0.025 (25 permille) multiples, >= 25.
        let area_render = (col_w * cur_h).max(1.0);
        let cur_avg_s = (avg_s * fs).max(1.0);
        let s_target = cur_avg_s * (area_box / area_render).sqrt();
        let hi = cur_avg_s.max(s_target);
        let lo = cur_avg_s.min(s_target);
        let rel_delta = ((hi - lo) / hi.max(1e-6)).clamp(0.0, 0.75);
        let step_units = ((rel_delta / 0.025).floor() as i32).max(1);
        let step_permille = step_units * STEP_QUANTUM_PERMILLE;
        // Clamp step so we never overshoot below the 0.85 threshold without testing it cleanly
        // when crossing from > 0.85, and never drop below 0.25.
        let next_permille = (permille - step_permille).max(MIN_SCALE_PERMILLE);
        permille =
            if permille > LN_SPC_THRESHOLD_PERMILLE && next_permille < LN_SPC_THRESHOLD_PERMILLE {
                LN_SPC_THRESHOLD_PERMILLE
            } else {
                next_permille
            };
    }

    (f64::from(MIN_SCALE_PERMILLE) / 1000.0, 0.0)
}

/// Lay out a PPTX shape's `TextBody` inside local `[0..box_w_pt, 0..box_h_pt]`,
/// producing slide-space `SceneCmd::DrawText` commands and structured `LaidOutTextLine` metadata.
#[allow(clippy::too_many_arguments)]
pub fn layout_text_body(
    shape_id: &str,
    tb: &TextBody,
    body_pr: &BodyProps,
    ctx: &InheritedShapeContext<'_>,
    box_w_pt: f64,
    box_h_pt: f64,
    base_text_tf: Affine2D,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
    fonts: &mut FontManager,
) -> LayoutTextResult {
    layout_text_body_with_slide_num(
        shape_id,
        tb,
        body_pr,
        ctx,
        box_w_pt,
        box_h_pt,
        base_text_tf,
        1,
        theme,
        clr_map,
        fonts,
    )
}

/// Lay out a PPTX shape's `TextBody` with a 1-based `slide_num` for `<a:fld type="slidenum">`.
#[allow(clippy::too_many_arguments)]
pub fn layout_text_body_with_slide_num(
    shape_id: &str,
    tb: &TextBody,
    body_pr: &BodyProps,
    ctx: &InheritedShapeContext<'_>,
    box_w_pt: f64,
    box_h_pt: f64,
    base_text_tf: Affine2D,
    slide_num: usize,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
    fonts: &mut FontManager,
) -> LayoutTextResult {
    let l_ins = emu_to_pt(body_pr.l_ins_emu.unwrap_or(DEFAULT_LR_INS_EMU)).max(0.0);
    let r_ins = emu_to_pt(body_pr.r_ins_emu.unwrap_or(DEFAULT_LR_INS_EMU)).max(0.0);
    let t_ins = emu_to_pt(body_pr.t_ins_emu.unwrap_or(DEFAULT_TB_INS_EMU)).max(0.0);
    let b_ins = emu_to_pt(body_pr.b_ins_emu.unwrap_or(DEFAULT_TB_INS_EMU)).max(0.0);

    let wrap_mode = body_pr.wrap.unwrap_or(TextWrap::Square);
    let anchor = body_pr.anchor.unwrap_or(TextAnchor::Top);
    let num_col = body_pr.num_col.unwrap_or(1).max(1);
    let spc_col = emu_to_pt(body_pr.spc_col_emu.unwrap_or(0)).max(0.0);
    let vert = body_pr.vert.unwrap_or(TextVert::Horz);
    let body_rot_deg = body_pr.rot_60k.map(rot_60k_to_deg).unwrap_or(0.0);
    let autofit = body_pr.autofit.unwrap_or(AutoFitMode::NoAutofit);
    let active_warp: Option<&str> = body_pr
        .prst_tx_warp
        .as_deref()
        .filter(|p| !p.is_empty() && *p != "textNoShape" && *p != "textPlain");

    // Handle `wordArtVert`: upright stacked characters flowing top-to-bottom in vertical columns
    // arranged left-to-right (honoring `anchor` horizontally and `algn` vertically).
    if vert == TextVert::WordArtVert {
        return layout_word_art_vert_body(
            shape_id,
            tb,
            ctx,
            box_w_pt,
            box_h_pt,
            l_ins,
            r_ins,
            t_ins,
            b_ins,
            anchor,
            wrap_mode,
            base_text_tf,
            slide_num,
            theme,
            clr_map,
            fonts,
        );
    }

    // Handle vertical text orientation by swapping layout frame dimensions and rotating around center.
    let (frame_w, frame_h, extra_vert_rot) = match vert {
        TextVert::Horz | TextVert::WordArtVert => (box_w_pt, box_h_pt, 0.0),
        TextVert::Vert | TextVert::EaVert => (box_h_pt, box_w_pt, 90.0),
        TextVert::Vert270 => (box_h_pt, box_w_pt, 270.0),
    };

    let (mut eff_l_ins, mut eff_r_ins, mut eff_t_ins, mut eff_b_ins) = match vert {
        TextVert::Horz | TextVert::WordArtVert => (l_ins, r_ins, t_ins, b_ins),
        TextVert::Vert | TextVert::EaVert | TextVert::Vert270 => (t_ins, b_ins, l_ins, r_ins),
    };
    // Clamp insets proportionally when lIns+rIns > frame_w or tIns+bIns > frame_h (matching PresentationML).
    if eff_l_ins + eff_r_ins > frame_w && eff_l_ins + eff_r_ins > 1e-6 {
        let s = frame_w / (eff_l_ins + eff_r_ins);
        eff_l_ins *= s;
        eff_r_ins *= s;
    }
    if eff_t_ins + eff_b_ins > frame_h && eff_t_ins + eff_b_ins > 1e-6 {
        let s = frame_h / (eff_t_ins + eff_b_ins);
        eff_t_ins *= s;
        eff_b_ins *= s;
    }

    let inner_w = (frame_w - eff_l_ins - eff_r_ins).max(8.0);
    let inner_h = (frame_h - eff_t_ins - eff_b_ins).max(8.0);
    let col_w = ((inner_w - spc_col * ((num_col - 1) as f64)) / (num_col as f64)).max(8.0);
    let anchor_ctr = body_pr.anchor_ctr.unwrap_or(false);

    // Determine font_scale & ln_spc_reduction per AutoFitMode.
    let (used_font_scale, used_ln_spc_reduction, wrapped_lines, content_h) = match autofit {
        AutoFitMode::NoAutofit | AutoFitMode::SpAutoFit => {
            let (ls, ch) = layout_paragraphs_pass(
                tb, ctx, col_w, wrap_mode, 1.0, 0.0, slide_num, theme, clr_map, fonts,
            );
            (1.0, 0.0, ls, ch)
        }
        AutoFitMode::NormAutofit {
            font_scale: explicit_fs,
            ln_spc_reduction: explicit_lsr,
        } => {
            let fs = explicit_fs.unwrap_or(1.0).clamp(0.1, 2.0);
            let lsr = explicit_lsr.unwrap_or(0.0).clamp(0.0, 0.5);
            let (ls, ch) = layout_paragraphs_pass(
                tb, ctx, col_w, wrap_mode, fs, lsr, slide_num, theme, clr_map, fonts,
            );
            (fs, lsr, ls, ch)
        }
    };

    let adjusted_box_height_pt = match autofit {
        AutoFitMode::SpAutoFit if vert == TextVert::Horz => {
            let per_col_h = if num_col > 1 {
                content_h / (num_col as f64)
            } else {
                content_h
            };
            (per_col_h + t_ins + b_ins).max(box_h_pt)
        }
        _ => box_h_pt,
    };

    // Static-open layout anchors text against the original shape height (`inner_h`), while
    // `adjusted_box_height_pt` is preserved on `LayoutTextResult` for edit-time reflow.
    let final_inner_h = inner_h;

    // Distribute lines sequentially across columns (with even split fallback when spAutoFit + multi-col)
    let mut columns: Vec<Vec<&WrappedLine>> = vec![Vec::new(); num_col];
    if num_col == 1 {
        columns[0] = wrapped_lines.iter().collect();
    } else {
        let col_limit = if matches!(autofit, AutoFitMode::SpAutoFit) {
            (content_h / (num_col as f64)).max(1.0)
        } else {
            final_inner_h
        };
        let mut col_idx = 0usize;
        let mut col_y = 0.0;
        for line in &wrapped_lines {
            let spc_b = if columns[col_idx].is_empty() && col_idx > 0 {
                0.0
            } else {
                line.spc_bef_pt
            };
            let lh = spc_b + line.line_height_pt + line.spc_aft_pt;
            if col_y > 0.0 && col_y + lh > col_limit + 0.5 && col_idx + 1 < num_col {
                col_idx += 1;
                col_y = 0.0;
            }
            columns[col_idx].push(line);
            col_y += lh;
        }
    }

    // Compose text transform
    let total_rot = extra_vert_rot + body_rot_deg;
    let local_to_box = if total_rot.abs() < 1e-6 {
        Affine2D::identity()
    } else {
        Affine2D::translate(box_w_pt * 0.5, box_h_pt * 0.5)
            .multiply(Affine2D::rotate_deg(total_rot))
            .multiply(Affine2D::translate(-frame_w * 0.5, -frame_h * 0.5))
    };
    let final_tf = base_text_tf.multiply(local_to_box);
    let pure_trans = is_pure_translation(final_tf);
    let line_rot_deg = affine_rotation_deg(final_tf);

    let mut cmds: Vec<SceneCmd> = Vec::new();
    let mut out_lines: Vec<LaidOutTextLine> = Vec::new();

    for (ci, col_lines) in columns.iter().enumerate() {
        if col_lines.is_empty() {
            continue;
        }
        let col_x_origin = eff_l_ins + (ci as f64) * (col_w + spc_col);
        let col_total_h: f64 = col_lines
            .iter()
            .enumerate()
            .map(|(li, l)| {
                let sb = if li == 0 && ci > 0 { 0.0 } else { l.spc_bef_pt };
                sb + l.line_height_pt + l.spc_aft_pt
            })
            .sum();

        let y_start = match anchor {
            TextAnchor::Top => eff_t_ins,
            TextAnchor::Middle => eff_t_ins + (final_inner_h - col_total_h) * 0.5,
            TextAnchor::Bottom => eff_t_ins + (final_inner_h - col_total_h),
        };

        let anchor_ctr_dx = if anchor_ctr {
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            for line in col_lines {
                let text_w: f64 = line.chars.iter().map(|c| c.adv_pt).sum();
                let avail_w = (col_w - line.text_x_pt).max(0.0);
                let align_dx = match line.align {
                    TextAlign::Left | TextAlign::Justify => 0.0,
                    TextAlign::Center => (avail_w - text_w) * 0.5,
                    TextAlign::Right => avail_w - text_w,
                    TextAlign::Dist => {
                        if line.chars.len() == 1 && avail_w > text_w {
                            (avail_w - text_w) * 0.5
                        } else {
                            0.0
                        }
                    }
                };
                let lx0 = line.text_x_pt + align_dx;
                let lx1 = lx0 + text_w;
                if lx0 < min_x {
                    min_x = lx0;
                }
                if lx1 > max_x {
                    max_x = lx1;
                }
            }
            if min_x.is_finite() && max_x.is_finite() && max_x > min_x {
                col_w * 0.5 - (min_x + max_x) * 0.5
            } else {
                0.0
            }
        } else {
            0.0
        };

        let mut cursor_y = y_start;
        for (li_in_col, line) in col_lines.iter().enumerate() {
            let _ = (&line.tab_stops, line.def_tab_sz_pt);
            if !(li_in_col == 0 && ci > 0) {
                cursor_y += line.spc_bef_pt;
            }
            let y_base_local = cursor_y + line.baseline_off_pt;

            let text_w: f64 = line.chars.iter().map(|c| c.adv_pt).sum();
            let avail_w = (col_w - line.text_x_pt).max(0.0);

            let align_dx = anchor_ctr_dx
                + match line.align {
                    TextAlign::Left | TextAlign::Justify => 0.0,
                    TextAlign::Center => (avail_w - text_w) * 0.5,
                    TextAlign::Right => avail_w - text_w,
                    TextAlign::Dist => {
                        if line.chars.len() == 1 && avail_w > text_w {
                            (avail_w - text_w) * 0.5
                        } else {
                            0.0
                        }
                    }
                };

            let space_count = if line.align == TextAlign::Justify && !line.is_last_in_para {
                line.chars.iter().filter(|c| c.ch == ' ').count()
            } else {
                0
            };
            let justify_extra_per_space = if space_count > 0 && avail_w > text_w {
                (avail_w - text_w) / (space_count as f64)
            } else {
                0.0
            };
            let dist_extra_per_gap =
                if line.align == TextAlign::Dist && line.chars.len() > 1 && avail_w > text_w {
                    (avail_w - text_w) / ((line.chars.len() - 1) as f64)
                } else {
                    0.0
                };

            let mut line_chars_meta: Vec<LaidOutChar> = Vec::new();
            let mut line_text_buf = String::new();

            // Emit picture bullet (`a:buBlip`) if present
            if let Some((ref media_key, bsz)) = line.bullet_image {
                let bx = col_x_origin + line.bullet_x_pt;
                let by = y_base_local - bsz * 0.85;
                let (img_bbox, img_tf) = if pure_trans {
                    let (sx0, sy0) = final_tf.transform_point(bx, by);
                    ([sx0, sy0, sx0 + bsz, sy0 + bsz], Affine2D::identity())
                } else {
                    ([bx, by, bx + bsz, by + bsz], final_tf)
                };
                cmds.push(SceneCmd::DrawImage {
                    bbox_pt: img_bbox,
                    transform: img_tf,
                    crop: [0.0; 4],
                    alpha: 1.0,
                    grayscale: false,
                    clip_ops: None,
                    media_key: media_key.clone(),
                });
            }

            let line_text_start_x = col_x_origin + line.text_x_pt + align_dx;

            // Helper to emit a slice of ResolvedChar into SceneCmd runs + LaidOutChar metadata
            let emit_chars = |chars: &[ResolvedChar],
                              start_x_local: f64,
                              extra_space: f64,
                              extra_char_gap: f64,
                              apply_warp: Option<&str>,
                              warp_line_w: f64,
                              cmds: &mut Vec<SceneCmd>,
                              meta: &mut Vec<LaidOutChar>,
                              text_buf: &mut String,
                              fonts: &mut FontManager| {
                if chars.is_empty() {
                    return;
                }
                let mut cx = start_x_local;
                let mut run_start_x = cx;
                let mut run_text = String::new();
                let mut run_w = 0.0;
                let mut cur_style: Option<(String, u32, Rgba, bool, bool, i32)> = None;

                let flush_run = |run_text: &mut String,
                                 run_start_x: f64,
                                 run_w: f64,
                                 style: &Option<(String, u32, Rgba, bool, bool, i32)>,
                                 cmds: &mut Vec<SceneCmd>| {
                    if run_text.is_empty() {
                        return;
                    }
                    if let Some((font, sz_bits, color, bold, italic, shift_bits)) = style {
                        let size_pt = f64::from(*sz_bits) / 100.0;
                        let eff_y_local = y_base_local + f64::from(*shift_bits) / 100.0;
                        let (x_pt, y_baseline_pt, tf) = if pure_trans {
                            let (sx, sy) = final_tf.transform_point(run_start_x, eff_y_local);
                            (sx, sy, Affine2D::identity())
                        } else {
                            (run_start_x, eff_y_local, final_tf)
                        };
                        cmds.push(SceneCmd::DrawText(SceneText {
                            text: std::mem::take(run_text),
                            font: font.clone(),
                            size_pt,
                            color: *color,
                            bold: *bold,
                            italic: *italic,
                            x_pt,
                            y_baseline_pt,
                            width_pt: run_w,
                            transform: tf,
                        }));
                    }
                };

                let mut skip_until = 0usize;
                for (char_idx, ch) in chars.iter().enumerate() {
                    if char_idx < skip_until {
                        continue;
                    }
                    // 1. OMML Math inline/display box
                    if let Some(ref mbox) = ch.math_box {
                        flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
                        run_w = 0.0;
                        cur_style = None;

                        for mc in &mbox.chars {
                            let mx = cx + mc.x_pt;
                            let my = y_base_local + mc.y_baseline_pt;
                            let (gx, gy) = final_tf.transform_point(mx, my);

                            // If `mc.glyph_id` addresses an OpenType `MATH.MathVariants` stretchy
                            // glyph (different from the default cmap glyph for `mc.text`), outline
                            // it directly into a vector FillPath so tall braces/delimiters render
                            // identically in PNG, SVG, and PDF.
                            let mut emitted_glyph_path = false;
                            if mc.glyph_id != 0
                                && let Some(ch0) = mc.text.chars().next()
                                && mc.text.chars().count() == 1
                            {
                                let loaded = fonts.resolve(&mc.font, mc.bold, mc.italic, false);
                                if loaded.base_glyph_id(ch0) != mc.glyph_id
                                    && let Some(raw_ops) =
                                        loaded.outline_glyph(mc.glyph_id, mc.size_pt, mx, my)
                                {
                                    let ops: Vec<PathOp> = raw_ops
                                        .into_iter()
                                        .map(|op| match op {
                                            FontOutlineOp::MoveTo(x, y) => {
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                PathOp::MoveTo(tx, ty)
                                            }
                                            FontOutlineOp::LineTo(x, y) => {
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                PathOp::LineTo(tx, ty)
                                            }
                                            FontOutlineOp::QuadTo(x1, y1, x, y) => {
                                                let (tx1, ty1) = final_tf.transform_point(x1, y1);
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                PathOp::QuadTo(tx1, ty1, tx, ty)
                                            }
                                            FontOutlineOp::CubicTo(x1, y1, x2, y2, x, y) => {
                                                let (tx1, ty1) = final_tf.transform_point(x1, y1);
                                                let (tx2, ty2) = final_tf.transform_point(x2, y2);
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                PathOp::CubicTo(tx1, ty1, tx2, ty2, tx, ty)
                                            }
                                            FontOutlineOp::Close => PathOp::Close,
                                        })
                                        .collect();
                                    let bb = compute_path_bbox(&ops);
                                    cmds.push(SceneCmd::FillPath {
                                        ops,
                                        fill: FillStyle::Solid(ch.color),
                                        bbox_pt: bb,
                                        tag: Some("omml_glyph".to_string()),
                                    });
                                    emitted_glyph_path = true;
                                }
                            }

                            if !emitted_glyph_path {
                                let (dx_pt, dy_pt, tf) = if pure_trans {
                                    (gx, gy, Affine2D::identity())
                                } else {
                                    (mx, my, final_tf)
                                };
                                cmds.push(SceneCmd::DrawText(SceneText {
                                    text: mc.text.clone(),
                                    font: mc.font.clone(),
                                    size_pt: mc.size_pt,
                                    color: ch.color,
                                    bold: mc.bold,
                                    italic: mc.italic,
                                    x_pt: dx_pt,
                                    y_baseline_pt: dy_pt,
                                    width_pt: mc.adv_pt,
                                    transform: tf,
                                }));
                            }
                            meta.push(LaidOutChar {
                                text: mc.text.clone(),
                                font: mc.font.clone(),
                                size_pt: mc.size_pt,
                                x_pt: gx,
                                y_baseline_pt: gy,
                                adv_pt: mc.adv_pt,
                                rot_deg: line_rot_deg,
                                color_rgb: [ch.color.r, ch.color.g, ch.color.b],
                            });
                            text_buf.push_str(&mc.text);
                        }
                        for mr in &mbox.rules {
                            let p0 = final_tf.transform_point(cx + mr.x0, y_base_local + mr.y0);
                            let p1 = final_tf.transform_point(cx + mr.x1, y_base_local + mr.y1);
                            cmds.push(SceneCmd::StrokePath {
                                ops: vec![PathOp::MoveTo(p0.0, p0.1), PathOp::LineTo(p1.0, p1.1)],
                                stroke: StrokeStyle {
                                    color: ch.color,
                                    width_pt: mr.linewidth.max(0.45),
                                    dash: Vec::new(),
                                    round_cap: false,
                                },
                                tag: Some("omml_rule".to_string()),
                            });
                        }
                        cx += mbox.width_pt;
                        continue;
                    }

                    let dist_gap = if char_idx + 1 < chars.len() {
                        extra_char_gap
                    } else {
                        0.0
                    };
                    let adv = ch.adv_pt + if ch.ch == ' ' { extra_space } else { 0.0 } + dist_gap;

                    let emit_decorations =
                        |ch: &ResolvedChar,
                         x0: f64,
                         span_w: f64,
                         y_local: f64,
                         cmds: &mut Vec<SceneCmd>| {
                            if (!ch.underline && ch.strike_kind == 0) || span_w <= 0.01 {
                                return;
                            }
                            let base_w = (ch.size_pt * 0.045).max(0.75);
                            let emit_stroke =
                                |y_off: f64,
                                 width_pt: f64,
                                 color: Rgba,
                                 dash: Vec<f64>,
                                 cmds: &mut Vec<SceneCmd>| {
                                    let p0 = final_tf.transform_point(x0, y_local + y_off);
                                    let p1 = final_tf.transform_point(x0 + span_w, y_local + y_off);
                                    cmds.push(SceneCmd::StrokePath {
                                        ops: vec![
                                            PathOp::MoveTo(p0.0, p0.1),
                                            PathOp::LineTo(p1.0, p1.1),
                                        ],
                                        stroke: StrokeStyle {
                                            color,
                                            width_pt,
                                            dash,
                                            round_cap: false,
                                        },
                                        tag: None,
                                    });
                                };
                            if ch.underline {
                                let u_color = ch.underline_color.unwrap_or(ch.color);
                                match ch.underline_style.as_deref() {
                                    Some("heavy") => {
                                        emit_stroke(
                                            ch.size_pt * 0.13,
                                            base_w * 2.0,
                                            u_color,
                                            Vec::new(),
                                            cmds,
                                        );
                                    }
                                    Some("dbl") => {
                                        emit_stroke(
                                            ch.size_pt * 0.09,
                                            base_w * 0.85,
                                            u_color,
                                            Vec::new(),
                                            cmds,
                                        );
                                        emit_stroke(
                                            ch.size_pt * 0.18,
                                            base_w * 0.85,
                                            u_color,
                                            Vec::new(),
                                            cmds,
                                        );
                                    }
                                    Some("dotted") | Some("dottedHeavy") => {
                                        let w = if ch.underline_style.as_deref()
                                            == Some("dottedHeavy")
                                        {
                                            base_w * 2.0
                                        } else {
                                            base_w
                                        };
                                        emit_stroke(
                                            ch.size_pt * 0.12,
                                            w,
                                            u_color,
                                            vec![w, w * 1.5],
                                            cmds,
                                        );
                                    }
                                    Some("dash")
                                    | Some("dashHeavy")
                                    | Some("dashLong")
                                    | Some("dashLongHeavy") => {
                                        let w = if ch
                                            .underline_style
                                            .as_deref()
                                            .is_some_and(|s| s.ends_with("Heavy"))
                                        {
                                            base_w * 2.0
                                        } else {
                                            base_w
                                        };
                                        emit_stroke(
                                            ch.size_pt * 0.12,
                                            w,
                                            u_color,
                                            vec![w * 3.5, w * 2.0],
                                            cmds,
                                        );
                                    }
                                    _ => {
                                        emit_stroke(
                                            ch.size_pt * 0.12,
                                            base_w,
                                            u_color,
                                            Vec::new(),
                                            cmds,
                                        );
                                    }
                                }
                            }
                            if ch.strike_kind == 1 {
                                emit_stroke(-ch.size_pt * 0.30, base_w, ch.color, Vec::new(), cmds);
                            } else if ch.strike_kind == 2 {
                                emit_stroke(-ch.size_pt * 0.35, base_w, ch.color, Vec::new(), cmds);
                                emit_stroke(-ch.size_pt * 0.23, base_w, ch.color, Vec::new(), cmds);
                            }
                        };

                    // 2. Tab character: advance cursor without emitting a missing-glyph box,
                    // while still rendering run underline/strikethrough across the tab advance span.
                    if ch.is_tab {
                        flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
                        run_w = 0.0;
                        cur_style = None;
                        let eff_y_local = y_base_local + ch.baseline_shift_pt;
                        emit_decorations(ch, cx, adv, eff_y_local, cmds);
                        let (gx, gy) = final_tf.transform_point(cx, eff_y_local);
                        meta.push(LaidOutChar {
                            text: "\t".to_string(),
                            font: ch.font.clone(),
                            size_pt: ch.size_pt,
                            x_pt: gx,
                            y_baseline_pt: gy,
                            adv_pt: adv,
                            rot_deg: line_rot_deg,
                            color_rgb: [ch.color.r, ch.color.g, ch.color.b],
                        });
                        text_buf.push('\t');
                        cx += adv;
                        continue;
                    }

                    // 3. WordArt text warp (`prstTxWarp`): per-character affine curve/slant/scale
                    if let Some(preset) = apply_warp {
                        flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
                        run_w = 0.0;
                        cur_style = None;
                        let char_cx = cx + adv * 0.5;
                        let u = if warp_line_w > 1e-3 {
                            (((char_cx - start_x_local) / warp_line_w) * 2.0 - 1.0).clamp(-1.0, 1.0)
                        } else {
                            0.0
                        };
                        let warp_tf = wordart_char_affine(
                            preset,
                            u,
                            warp_line_w.max(1.0),
                            ch.size_pt,
                            char_cx,
                            y_base_local,
                        );
                        let char_tf = final_tf.multiply(warp_tf);
                        let (gx, gy) = char_tf.transform_point(cx, y_base_local);
                        cmds.push(SceneCmd::DrawText(SceneText {
                            text: ch.ch.to_string(),
                            font: ch.font.clone(),
                            size_pt: ch.size_pt,
                            color: ch.color,
                            bold: ch.bold,
                            italic: ch.italic,
                            x_pt: cx,
                            y_baseline_pt: y_base_local,
                            width_pt: adv,
                            transform: char_tf,
                        }));
                        meta.push(LaidOutChar {
                            text: ch.ch.to_string(),
                            font: ch.font.clone(),
                            size_pt: ch.size_pt,
                            x_pt: gx,
                            y_baseline_pt: gy,
                            adv_pt: adv,
                            rot_deg: affine_rotation_deg(char_tf),
                            color_rgb: [ch.color.r, ch.color.g, ch.color.b],
                        });
                        text_buf.push(ch.ch);
                        cx += adv;
                        continue;
                    }

                    // 3b. East Asian vertical (`vert="eaVert"`): CJK ideographs, kana, and
                    // fullwidth punctuation stay upright (0 deg) centered in the vertical column
                    // while Latin/ASCII characters rotate 90 deg clockwise with `final_tf`.
                    if vert == TextVert::EaVert && is_cjk_char(ch.ch) && !ch.ch.is_whitespace() {
                        flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
                        run_w = 0.0;
                        cur_style = None;
                        let box_x_ctr = box_w_pt - (cursor_y + line.line_height_pt * 0.5);
                        let box_y_ctr = cx + adv * 0.5;
                        let up_x = box_x_ctr - adv * 0.5;
                        let up_y = box_y_ctr + (ch.ascent_pt - ch.single_line_h_pt * 0.5);
                        let (gx, gy) = base_text_tf.transform_point(up_x, up_y);
                        let base_pure = is_pure_translation(base_text_tf);
                        let (dx_pt, dy_pt, tf) = if base_pure {
                            (gx, gy, Affine2D::identity())
                        } else {
                            (up_x, up_y, base_text_tf)
                        };
                        cmds.push(SceneCmd::DrawText(SceneText {
                            text: ch.ch.to_string(),
                            font: ch.font.clone(),
                            size_pt: ch.size_pt,
                            color: ch.color,
                            bold: ch.bold,
                            italic: ch.italic,
                            x_pt: dx_pt,
                            y_baseline_pt: dy_pt,
                            width_pt: adv,
                            transform: tf,
                        }));
                        meta.push(LaidOutChar {
                            text: ch.ch.to_string(),
                            font: ch.font.clone(),
                            size_pt: ch.size_pt,
                            x_pt: gx,
                            y_baseline_pt: gy,
                            adv_pt: adv,
                            rot_deg: affine_rotation_deg(base_text_tf),
                            color_rgb: [ch.color.r, ch.color.g, ch.color.b],
                        });
                        text_buf.push(ch.ch);
                        cx += adv;
                        continue;
                    }

                    // 3c. Rich WordArt runs (`<a:gradFill>`, `<a:ln>` outline, or `<a:effectLst>` shadow/glow)
                    if ch.rich_run_id != 0 {
                        flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
                        run_w = 0.0;
                        cur_style = None;

                        let rid = ch.rich_run_id;
                        let mut end_idx = char_idx + 1;
                        while end_idx < chars.len()
                            && chars[end_idx].rich_run_id == rid
                            && !chars[end_idx].is_tab
                            && chars[end_idx].math_box.is_none()
                        {
                            end_idx += 1;
                        }

                        let has_vector_style = ch.rich_fill.is_some() || ch.rich_outline.is_some();
                        let mut span_ops: Vec<PathOp> = Vec::new();
                        let mut span_text = String::new();
                        let span_start_x = cx;
                        let mut span_w = 0.0_f64;
                        let mut max_asc = ch.ascent_pt;
                        let mut max_desc = ch.descent_pt;

                        for (rel_i, rc) in chars[char_idx..end_idx].iter().enumerate() {
                            let abs_i = char_idx + rel_i;
                            let rc_dist_gap = if abs_i + 1 < chars.len() {
                                extra_char_gap
                            } else {
                                0.0
                            };
                            let rc_adv = rc.adv_pt
                                + if rc.ch == ' ' { extra_space } else { 0.0 }
                                + rc_dist_gap;
                            let eff_y_local = y_base_local + rc.baseline_shift_pt;
                            let (gx, gy) = final_tf.transform_point(cx, eff_y_local);
                            meta.push(LaidOutChar {
                                text: rc.ch.to_string(),
                                font: rc.font.clone(),
                                size_pt: rc.size_pt,
                                x_pt: gx,
                                y_baseline_pt: gy,
                                adv_pt: rc_adv,
                                rot_deg: line_rot_deg,
                                color_rgb: [rc.color.r, rc.color.g, rc.color.b],
                            });
                            text_buf.push(rc.ch);
                            span_text.push(rc.ch);
                            max_asc = max_asc.max(rc.ascent_pt);
                            max_desc = max_desc.max(rc.descent_pt);

                            if has_vector_style && !rc.ch.is_whitespace() {
                                let loaded =
                                    fonts.resolve_for_char(&rc.font, rc.bold, rc.italic, rc.ch);
                                let gid = loaded.base_glyph_id(rc.ch);
                                if gid != 0
                                    && let Some(raw_ops) =
                                        loaded.outline_glyph(gid, rc.size_pt, cx, eff_y_local)
                                {
                                    for op in raw_ops {
                                        match op {
                                            FontOutlineOp::MoveTo(x, y) => {
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                span_ops.push(PathOp::MoveTo(tx, ty));
                                            }
                                            FontOutlineOp::LineTo(x, y) => {
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                span_ops.push(PathOp::LineTo(tx, ty));
                                            }
                                            FontOutlineOp::QuadTo(x1, y1, x, y) => {
                                                let (tx1, ty1) = final_tf.transform_point(x1, y1);
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                span_ops.push(PathOp::QuadTo(tx1, ty1, tx, ty));
                                            }
                                            FontOutlineOp::CubicTo(x1, y1, x2, y2, x, y) => {
                                                let (tx1, ty1) = final_tf.transform_point(x1, y1);
                                                let (tx2, ty2) = final_tf.transform_point(x2, y2);
                                                let (tx, ty) = final_tf.transform_point(x, y);
                                                span_ops.push(PathOp::CubicTo(
                                                    tx1, ty1, tx2, ty2, tx, ty,
                                                ));
                                            }
                                            FontOutlineOp::Close => span_ops.push(PathOp::Close),
                                        }
                                    }
                                }
                            }

                            emit_decorations(rc, cx, rc_adv, eff_y_local, cmds);
                            span_w += rc_adv;
                            cx += rc_adv;
                        }

                        if has_vector_style && !span_ops.is_empty() {
                            let bb = compute_path_bbox(&span_ops);
                            for eff in &ch.rich_effects {
                                cmds.push(SceneCmd::PushEffectLayer {
                                    effect: eff.clone(),
                                    bbox_pt: bb,
                                });
                            }
                            let fill = ch.rich_fill.clone().unwrap_or(FillStyle::Solid(ch.color));
                            cmds.push(SceneCmd::FillPath {
                                ops: span_ops.clone(),
                                fill,
                                bbox_pt: bb,
                                tag: Some("wordart_text_fill".to_string()),
                            });
                            if let Some(ref stroke) = ch.rich_outline {
                                cmds.push(SceneCmd::StrokePath {
                                    ops: span_ops,
                                    stroke: stroke.clone(),
                                    tag: Some("wordart_text_outline".to_string()),
                                });
                            }
                            for _ in &ch.rich_effects {
                                cmds.push(SceneCmd::PopEffectLayer);
                            }
                        } else if !span_text.is_empty() {
                            let eff_y_local = y_base_local + ch.baseline_shift_pt;
                            let p0 = final_tf.transform_point(span_start_x, eff_y_local - max_asc);
                            let p1 = final_tf
                                .transform_point(span_start_x + span_w, eff_y_local + max_desc);
                            let bb = [
                                p0.0.min(p1.0),
                                p0.1.min(p1.1),
                                p0.0.max(p1.0),
                                p0.1.max(p1.1),
                            ];
                            for eff in &ch.rich_effects {
                                cmds.push(SceneCmd::PushEffectLayer {
                                    effect: eff.clone(),
                                    bbox_pt: bb,
                                });
                            }
                            let (x_pt, y_baseline_pt, tf) = if pure_trans {
                                let (sx, sy) = final_tf.transform_point(span_start_x, eff_y_local);
                                (sx, sy, Affine2D::identity())
                            } else {
                                (span_start_x, eff_y_local, final_tf)
                            };
                            cmds.push(SceneCmd::DrawText(SceneText {
                                text: span_text,
                                font: ch.font.clone(),
                                size_pt: ch.size_pt,
                                color: ch.color,
                                bold: ch.bold,
                                italic: ch.italic,
                                x_pt,
                                y_baseline_pt,
                                width_pt: span_w,
                                transform: tf,
                            }));
                            for _ in &ch.rich_effects {
                                cmds.push(SceneCmd::PopEffectLayer);
                            }
                        }

                        skip_until = end_idx;
                        continue;
                    }

                    // 4. Standard character run batching
                    let eff_y_local = y_base_local + ch.baseline_shift_pt;
                    let (gx, gy) = final_tf.transform_point(cx, eff_y_local);
                    meta.push(LaidOutChar {
                        text: ch.ch.to_string(),
                        font: ch.font.clone(),
                        size_pt: ch.size_pt,
                        x_pt: gx,
                        y_baseline_pt: gy,
                        adv_pt: adv,
                        rot_deg: line_rot_deg,
                        color_rgb: [ch.color.r, ch.color.g, ch.color.b],
                    });
                    text_buf.push(ch.ch);

                    let sz_key = (ch.size_pt * 100.0).round() as u32;
                    let shift_key = (ch.baseline_shift_pt * 100.0).round() as i32;
                    let key = (
                        ch.font.clone(),
                        sz_key,
                        ch.color,
                        ch.bold,
                        ch.italic,
                        shift_key,
                    );
                    let must_split = ch.char_spc_pt.abs() > 1e-4
                        || (ch.ch == ' ' && extra_space.abs() > 1e-4)
                        || cur_style.as_ref() != Some(&key);

                    if must_split && !run_text.is_empty() {
                        flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
                        run_start_x = cx;
                        run_w = 0.0;
                    }
                    if run_text.is_empty() {
                        run_start_x = cx;
                        cur_style = Some(key);
                    }
                    run_text.push(ch.ch);
                    run_w += adv;

                    if ch.char_spc_pt.abs() > 1e-4
                        || ch.kern_pt.abs() > 1e-4
                        || dist_gap.abs() > 1e-4
                        || (ch.ch == ' ' && extra_space.abs() > 1e-4)
                    {
                        flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
                        run_w = 0.0;
                        cur_style = None;
                    }

                    // 5. Underline & single/double strikethrough decorations
                    emit_decorations(ch, cx, adv, eff_y_local, cmds);

                    cx += adv;
                }
                flush_run(&mut run_text, run_start_x, run_w, &cur_style, cmds);
            };

            if !line.bullet_chars.is_empty() {
                emit_chars(
                    &line.bullet_chars,
                    col_x_origin + line.bullet_x_pt,
                    0.0,
                    0.0,
                    None,
                    0.0,
                    &mut cmds,
                    &mut line_chars_meta,
                    &mut line_text_buf,
                    fonts,
                );
            }

            emit_chars(
                &line.chars,
                line_text_start_x,
                justify_extra_per_space,
                dist_extra_per_gap,
                active_warp,
                text_w,
                &mut cmds,
                &mut line_chars_meta,
                &mut line_text_buf,
                fonts,
            );

            if !line_chars_meta.is_empty() {
                let x_start_pt = line_chars_meta[0].x_pt;
                let x_end_pt = line_chars_meta
                    .iter()
                    .map(|c| c.x_pt + c.adv_pt)
                    .fold(x_start_pt, f64::max);
                let y_base_slide = line_chars_meta[0].y_baseline_pt;
                out_lines.push(LaidOutTextLine {
                    shape_id: shape_id.to_string(),
                    text: line_text_buf,
                    x_start_pt,
                    x_end_pt,
                    y_baseline_pt: y_base_slide,
                    max_font_size_pt: line.max_font_size_pt,
                    rot_deg: line_rot_deg,
                    font_scale: used_font_scale,
                    chars: line_chars_meta,
                });
            }

            cursor_y += line.line_height_pt + line.spc_aft_pt;
        }
    }

    LayoutTextResult {
        cmds,
        lines: out_lines,
        content_height_pt: content_h,
        used_font_scale,
        used_ln_spc_reduction,
        adjusted_box_height_pt,
    }
}

/// Lay out `vert="wordArtVert"` text: upright characters stacked top-to-bottom inside vertical
/// columns flowing left-to-right, honoring `anchor` horizontally and paragraph `algn` vertically.
#[allow(clippy::too_many_arguments)]
fn layout_word_art_vert_body(
    shape_id: &str,
    tb: &TextBody,
    ctx: &InheritedShapeContext<'_>,
    box_w_pt: f64,
    box_h_pt: f64,
    l_ins: f64,
    r_ins: f64,
    t_ins: f64,
    b_ins: f64,
    anchor: TextAnchor,
    wrap_mode: TextWrap,
    base_text_tf: Affine2D,
    slide_num: usize,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
    fonts: &mut FontManager,
) -> LayoutTextResult {
    let inner_w = (box_w_pt - l_ins - r_ins).max(8.0);
    let inner_h = (box_h_pt - t_ins - b_ins).max(8.0);
    let pure_trans = is_pure_translation(base_text_tf);
    let line_rot_deg = affine_rotation_deg(base_text_tf);

    struct VertCol {
        chars: Vec<ResolvedChar>,
        align: TextAlign,
        col_w: f64,
        col_h: f64,
        max_sz: f64,
    }

    let mut cols: Vec<VertCol> = Vec::new();
    for para in &tb.paragraphs {
        let lvl = para.ppr.lvl.unwrap_or(0);
        let eff_ppr = resolve_para_props_chain(ctx, &tb.lst_style, &para.ppr, lvl);
        let align = eff_ppr.algn.unwrap_or(TextAlign::Left);

        let mut segments: Vec<Vec<ResolvedChar>> = vec![Vec::new()];
        for run in &para.runs {
            if run.is_break {
                segments.push(Vec::new());
                continue;
            }
            let mut rpr = eff_ppr.def_rpr.clone();
            merge_run_props(&mut rpr, &run.rpr);
            let slide_num_buf;
            let text_str = if run.field_type.as_deref() == Some("slidenum") {
                slide_num_buf = slide_num.to_string();
                slide_num_buf.as_str()
            } else {
                run.text.as_str()
            };
            let measured = measure_chars(text_str, &rpr, 1.0, theme, clr_map, fonts);
            if let Some(seg) = segments.last_mut() {
                seg.extend(measured);
            }
        }

        for seg in segments {
            if seg.is_empty() {
                continue;
            }
            if wrap_mode == TextWrap::None {
                let col_w = seg
                    .iter()
                    .map(|c| c.single_line_h_pt)
                    .fold(12.0_f64, f64::max);
                let col_h: f64 = seg.iter().map(|c| c.single_line_h_pt).sum();
                let max_sz = seg.iter().map(|c| c.size_pt).fold(0.0_f64, f64::max);
                cols.push(VertCol {
                    chars: seg,
                    align,
                    col_w,
                    col_h,
                    max_sz,
                });
                continue;
            }
            let mut idx = 0;
            while idx < seg.len() {
                let mut cur_h = 0.0;
                let mut end = idx;
                let mut last_break: Option<usize> = None;
                while end < seg.len() {
                    let step_h = seg[end].single_line_h_pt;
                    if end > idx && cur_h + step_h > inner_h + 0.01 {
                        break;
                    }
                    cur_h += step_h;
                    end += 1;
                    let ch = seg[end - 1].ch;
                    if ch.is_whitespace() || is_cjk_char(ch) {
                        last_break = Some(end);
                    }
                }
                if end == idx {
                    end = (idx + 1).min(seg.len());
                } else if end < seg.len()
                    && let Some(brk) = last_break
                    && brk > idx
                {
                    end = brk;
                }
                let mut slice = seg[idx..end].to_vec();
                if end < seg.len() {
                    while slice.last().is_some_and(|c| c.ch == ' ') {
                        slice.pop();
                    }
                    while end < seg.len() && seg[end].ch == ' ' {
                        end += 1;
                    }
                }
                let col_w = slice
                    .iter()
                    .map(|c| c.single_line_h_pt)
                    .fold(12.0_f64, f64::max);
                let col_h: f64 = slice.iter().map(|c| c.single_line_h_pt).sum();
                let max_sz = slice.iter().map(|c| c.size_pt).fold(0.0_f64, f64::max);
                cols.push(VertCol {
                    chars: slice,
                    align,
                    col_w,
                    col_h,
                    max_sz,
                });
                idx = end;
            }
        }
    }

    let total_cols_w: f64 = cols.iter().map(|c| c.col_w).sum();
    let x_start = match anchor {
        TextAnchor::Top => l_ins,
        TextAnchor::Middle => l_ins + (inner_w - total_cols_w) * 0.5,
        TextAnchor::Bottom => l_ins + (inner_w - total_cols_w),
    };

    let mut cmds: Vec<SceneCmd> = Vec::new();
    let mut out_lines: Vec<LaidOutTextLine> = Vec::new();
    let mut cur_x = x_start;

    for col in cols {
        let col_cx = cur_x + col.col_w * 0.5;
        let y_start = match col.align {
            TextAlign::Center => t_ins + (inner_h - col.col_h) * 0.5,
            TextAlign::Right => t_ins + (inner_h - col.col_h),
            _ => t_ins,
        };
        let mut cur_y = y_start;
        let mut line_chars_meta: Vec<LaidOutChar> = Vec::new();
        let mut text_buf = String::new();

        for ch in &col.chars {
            let x_local = col_cx - ch.adv_pt * 0.5;
            let y_base_local = cur_y + ch.ascent_pt;
            let (gx, gy) = base_text_tf.transform_point(x_local, y_base_local);
            if !ch.ch.is_whitespace() {
                let (dx_pt, dy_pt, tf) = if pure_trans {
                    (gx, gy, Affine2D::identity())
                } else {
                    (x_local, y_base_local, base_text_tf)
                };
                cmds.push(SceneCmd::DrawText(SceneText {
                    text: ch.ch.to_string(),
                    font: ch.font.clone(),
                    size_pt: ch.size_pt,
                    color: ch.color,
                    bold: ch.bold,
                    italic: ch.italic,
                    x_pt: dx_pt,
                    y_baseline_pt: dy_pt,
                    width_pt: ch.adv_pt,
                    transform: tf,
                }));
            }
            line_chars_meta.push(LaidOutChar {
                text: ch.ch.to_string(),
                font: ch.font.clone(),
                size_pt: ch.size_pt,
                x_pt: gx,
                y_baseline_pt: gy,
                adv_pt: ch.adv_pt,
                rot_deg: line_rot_deg,
                color_rgb: [ch.color.r, ch.color.g, ch.color.b],
            });
            text_buf.push(ch.ch);
            cur_y += ch.single_line_h_pt;
        }

        if !line_chars_meta.is_empty() {
            let x_start_pt = line_chars_meta[0].x_pt;
            let x_end_pt = line_chars_meta
                .iter()
                .map(|c| c.x_pt + c.adv_pt)
                .fold(x_start_pt, f64::max);
            out_lines.push(LaidOutTextLine {
                shape_id: shape_id.to_string(),
                text: text_buf,
                x_start_pt,
                x_end_pt,
                y_baseline_pt: line_chars_meta[0].y_baseline_pt,
                max_font_size_pt: col.max_sz,
                rot_deg: line_rot_deg,
                font_scale: 1.0,
                chars: line_chars_meta,
            });
        }
        cur_x += col.col_w;
    }

    LayoutTextResult {
        cmds,
        lines: out_lines,
        content_height_pt: inner_h,
        used_font_scale: 1.0,
        used_ln_spc_reduction: 0.0,
        adjusted_box_height_pt: box_h_pt,
    }
}
