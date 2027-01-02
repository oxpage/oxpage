//! Line breaking (UAX #14 + Chinese kinsoku + overflowPunct), alignment, indents, tabs,
//! vertical paragraph layout, rich character styles, revisions, comments, and inline shapes.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use oxpage_docx::{character_spacing_control, resolve_paragraph_props, resolve_run_props};
use oxpage_drawing::{
    ExclusionZone, constrain_line_for_floats, rotated_dims_pt, rotated_extent_pt,
};
use oxpage_font::FontManager;
use oxpage_math::{MathStyleLevel, layout_omml};
use oxpage_model::*;
use oxpage_shaping::{
    AtomKind, ShapedAtom, cjk_vertical_metrics, inject_cjk_autospace, shape_text_run,
};

const KINSOKU_NO_START: &[char] = &[
    '，', '。', '！', '？', '；', '：', '、', '）', '】', '》', '」', '』', '〕', '〉', '〗', '”',
    '’', '…', '—', '·', '.', ',', '!', '?', ';', ':', ')', ']', '}',
];

const KINSOKU_NO_END: &[char] = &[
    '（', '【', '《', '「', '『', '〔', '〈', '〖', '“', '‘', '(', '[', '{',
];

const OVERFLOW_HANG_PUNCT: &[char] = &['，', '。', '、', '；', '：', '！', '？'];

const COMPRESSIBLE_CLOSING_PUNCT: &[char] = &[
    '，', '。', '、', '；', '：', '！', '？', '）', '】', '》', '」', '』', '〕', '〉', '〗', '”',
    '’',
];

/// Maximum inter-word ASCII space compression ratio allowed under `jc="both"` (WordprocessingML LineServices).
const MAX_JUSTIFY_SPACE_COMPRESS: f64 = 0.06;

/// Layout visibility flags for tracked revisions and comment anchor highlights.
#[derive(Debug, Clone, Copy, Default)]
pub struct LayoutOptions {
    pub show_revisions: bool,
    pub show_comments: bool,
}

/// Rich per-glyph styling aligned 1-to-1 with `ParagraphLine::chars` for full-color `ScenePage` compilation.
#[derive(Debug, Clone)]
pub struct CharStyleSpan {
    pub color: Rgba,
    pub underline: bool,
    pub double_underline: bool,
    pub strike: bool,
    pub dstrike: bool,
    pub bg_fill: Option<Rgba>,
    pub comment_id: Option<i32>,
    pub hyperlink_rid: Option<String>,
}

impl Default for CharStyleSpan {
    fn default() -> Self {
        Self {
            color: Rgba::BLACK,
            underline: false,
            double_underline: false,
            strike: false,
            dstrike: false,
            bg_fill: None,
            comment_id: None,
            hyperlink_rid: None,
        }
    }
}

/// An inline VML/DrawingML shape or textbox placed on a paragraph line.
#[derive(Debug, Clone)]
pub struct InlinePlacedShape {
    pub shape: DocxShape,
    /// Bounding box relative to line baseline (`y_bottom = 0.0`, `y_top = -height_pt`).
    pub bbox_pt: [f64; 4],
}

#[derive(Debug, Clone)]
pub struct LaidOutParagraph {
    pub style_id: Option<String>,
    pub space_before_pt: f64,
    pub space_after_pt: f64,
    pub contextual_spacing: bool,
    pub widow_control: bool,
    pub keep_lines: bool,
    pub keep_next: bool,
    pub page_break_before: bool,
    pub lines: Vec<ParagraphLine>,
    pub floating_drawings: Vec<Drawing>,
    pub floating_shapes: Vec<DocxShape>,
    pub para_shading: Option<Rgba>,
}

#[derive(Debug, Clone)]
pub struct ParagraphLine {
    pub text: String,
    pub x_start_pt: f64,
    pub x_end_pt: f64,
    pub box_height_pt: f64,
    pub ink_height_pt: f64,
    pub baseline_from_top_pt: f64,
    pub chars: Vec<LayoutChar>, // y_baseline_pt is relative to line baseline (0 for regular glyphs, non-zero for super/sub)
    pub char_styles: Vec<CharStyleSpan>,
    pub graphic_lines: Vec<LayoutGraphicLine>, // relative to line baseline
    pub inline_images: Vec<LayoutImage>,       // bbox_pt y relative to line baseline (bottom = 0)
    pub inline_shapes: Vec<InlinePlacedShape>,
    pub break_after: Option<BreakKind>,
    pub footnote_refs: Vec<i32>,
    pub endnote_refs: Vec<i32>,
    pub para_shading: Option<Rgba>,
    pub comment_anchors: Vec<(i32, f64)>,
}

pub fn format_list_label(num_fmt: &str, lvl_text: &str, counter: i32) -> String {
    let val = format_num_value(num_fmt, counter);
    if lvl_text.contains("%1") {
        lvl_text.replace("%1", &val)
    } else if lvl_text.contains("%2") {
        lvl_text.replace("%2", &val)
    } else {
        val
    }
}

/// Format a multi-level OOXML list label replacing all `%1`..`%9` level placeholders,
/// respecting `<w:isLgl/>` (legal decimal formatting for ancestor levels) and Chinese/Roman numerals.
pub fn format_multilevel_list_label(
    levels: &std::collections::HashMap<i32, NumLevel>,
    ilvl: i32,
    counters: &std::collections::HashMap<(i32, i32), i32>,
    num_id: i32,
) -> String {
    let Some(cur_lvl) = levels.get(&ilvl) else {
        return String::new();
    };
    if cur_lvl.num_fmt == "bullet" {
        return if cur_lvl.lvl_text.is_empty() {
            "•".to_string()
        } else {
            cur_lvl.lvl_text.clone()
        };
    }
    if cur_lvl.num_fmt == "none" {
        return cur_lvl.lvl_text.clone();
    }
    let mut out = cur_lvl.lvl_text.clone();
    let mut replaced_any = false;
    for level_1based in 1..=9_i32 {
        let placeholder = format!("%{level_1based}");
        if !out.contains(&placeholder) {
            continue;
        }
        let target_ilvl = level_1based - 1;
        let target_def = levels.get(&target_ilvl);
        let cnt = counters
            .get(&(num_id, target_ilvl))
            .copied()
            .unwrap_or_else(|| target_def.map(|d| d.start).unwrap_or(1));
        let fmt = if cur_lvl.is_lgl && target_ilvl != ilvl {
            "decimal"
        } else {
            target_def.map(|d| d.num_fmt.as_str()).unwrap_or("decimal")
        };
        let rendered = format_num_value(fmt, cnt);
        out = out.replace(&placeholder, &rendered);
        replaced_any = true;
    }
    if !replaced_any {
        let cnt = counters
            .get(&(num_id, ilvl))
            .copied()
            .unwrap_or(cur_lvl.start);
        return format_num_value(&cur_lvl.num_fmt, cnt);
    }
    out
}

fn format_num_value(num_fmt: &str, counter: i32) -> String {
    match num_fmt {
        "lowerLetter" => {
            let idx = ((counter - 1).rem_euclid(26)) as u8;
            char::from(b'a' + idx).to_string()
        }
        "upperLetter" => {
            let idx = ((counter - 1).rem_euclid(26)) as u8;
            char::from(b'A' + idx).to_string()
        }
        "lowerRoman" => format_roman_list(counter, false),
        "upperRoman" => format_roman_list(counter, true),
        "decimalZero" => format!("{counter:02}"),
        "chineseCounting"
        | "chineseCountingThousand"
        | "ideographTraditional"
        | "chineseLegalSimplified" => format_chinese_counting(counter),
        "bullet" => "•".to_string(),
        "none" => String::new(),
        _ => counter.to_string(),
    }
}

fn format_roman_list(counter: i32, upper: bool) -> String {
    if counter <= 0 || counter > 3999 {
        return counter.to_string();
    }
    const TABLE: &[(i32, &str)] = &[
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
    let mut n = counter;
    let mut out = String::new();
    for &(v, sym) in TABLE {
        while n >= v {
            out.push_str(sym);
            n -= v;
        }
    }
    if upper { out } else { out.to_ascii_lowercase() }
}

fn format_chinese_counting(counter: i32) -> String {
    const DIGITS: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    if counter <= 0 || counter >= 10_000 {
        return counter.to_string();
    }
    if counter < 10 {
        return DIGITS[counter as usize].to_string();
    }
    if counter < 20 {
        let ones = counter % 10;
        return if ones == 0 {
            "十".to_string()
        } else {
            format!("十{}", DIGITS[ones as usize])
        };
    }
    let units = [(1000, '千'), (100, '百'), (10, '十'), (1, '\0')];
    let mut rem = counter;
    let mut out = String::new();
    let mut need_zero = false;
    for (div, unit) in units {
        let d = (rem / div) as usize;
        rem %= div;
        if d > 0 {
            if need_zero && !out.is_empty() {
                out.push('零');
            }
            need_zero = false;
            out.push(DIGITS[d]);
            if unit != '\0' {
                out.push(unit);
            }
        } else if !out.is_empty() {
            need_zero = true;
        }
    }
    out
}

fn char_style_from_rpr(rpr: &RunProps, active_comment: Option<i32>) -> CharStyleSpan {
    let color = rpr
        .color
        .as_deref()
        .and_then(parse_ooxml_color)
        .unwrap_or(Rgba::BLACK);
    let underline = matches!(
        rpr.underline.as_deref(),
        Some(u) if !u.eq_ignore_ascii_case("none")
    );
    let double_underline = matches!(
        rpr.underline.as_deref(),
        Some(u) if u.eq_ignore_ascii_case("double")
    );
    let strike = rpr.strike.unwrap_or(false);
    let dstrike = rpr.dstrike.unwrap_or(false);
    let mut bg_fill = rpr
        .highlight
        .as_deref()
        .and_then(parse_ooxml_color)
        .or_else(|| rpr.shading_fill.as_deref().and_then(parse_ooxml_color));
    if bg_fill.is_none() && active_comment.is_some() {
        bg_fill = Some(Rgba::new(255, 245, 157, 160));
    }
    CharStyleSpan {
        color,
        underline,
        double_underline,
        strike,
        dstrike,
        bg_fill,
        comment_id: active_comment,
        hyperlink_rid: rpr.hyperlink_rid.clone(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn layout_paragraph(
    doc: &Document,
    para: &Paragraph,
    section: &SectionProps,
    col_left_pt: f64,
    col_width_pt: f64,
    list_label: Option<String>,
    floats: &[ExclusionZone],
    est_start_y: f64,
    fonts: &mut FontManager,
) -> LaidOutParagraph {
    layout_paragraph_with_options(
        doc,
        para,
        section,
        col_left_pt,
        col_width_pt,
        list_label,
        floats,
        est_start_y,
        fonts,
        LayoutOptions::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn layout_paragraph_with_options(
    doc: &Document,
    para: &Paragraph,
    section: &SectionProps,
    col_left_pt: f64,
    col_width_pt: f64,
    list_label: Option<String>,
    floats: &[ExclusionZone],
    est_start_y: f64,
    fonts: &mut FontManager,
    opts: LayoutOptions,
) -> LaidOutParagraph {
    let ppr = resolve_paragraph_props(doc, &para.ppr);
    let para_shading = ppr.shading_fill.as_deref().and_then(parse_ooxml_color);
    let doc_def_sz_pt = f64::from(doc.styles.doc_default_rpr.size_half_pt.unwrap_or(21)) / 2.0;

    // Document grid charSpace
    let extra_char_pitch_pt = section
        .doc_grid_char_space
        .map(|cs| f64::from(cs) / 4096.0)
        .unwrap_or(0.0);

    // Handle standalone display math paragraph (<m:oMathPara>)
    if let Some(ref math_node) = para.math_display {
        let base_rpr = resolve_run_props(doc, &para.ppr, &para.rpr_default, &RunProps::default());
        let base_sz = f64::from(base_rpr.size_half_pt.unwrap_or(21)) / 2.0;
        let base_style = char_style_from_rpr(&base_rpr, None);
        let mbox = layout_omml(math_node, base_sz, MathStyleLevel::Display, fonts);
        let x0 = col_left_pt + (col_width_pt - mbox.width_pt).max(0.0) * 0.5;
        let mut chars = mbox.chars;
        for c in &mut chars {
            c.x_pt += x0;
        }
        let char_styles = vec![base_style; chars.len()];
        let mut glines = mbox.rules;
        for g in &mut glines {
            g.x0 += x0;
            g.x1 += x0;
        }
        let text: String = chars.iter().map(|c| c.text.as_str()).collect();
        let line = ParagraphLine {
            text,
            x_start_pt: x0,
            x_end_pt: x0 + mbox.width_pt,
            box_height_pt: mbox.ascent_pt + mbox.descent_pt + 4.0,
            ink_height_pt: mbox.ascent_pt + mbox.descent_pt + 4.0,
            baseline_from_top_pt: mbox.ascent_pt + 2.0,
            chars,
            char_styles,
            graphic_lines: glines,
            inline_images: Vec::new(),
            inline_shapes: Vec::new(),
            break_after: None,
            footnote_refs: Vec::new(),
            endnote_refs: Vec::new(),
            para_shading,
            comment_anchors: Vec::new(),
        };
        return LaidOutParagraph {
            style_id: ppr.style_id.clone(),
            space_before_pt: resolve_before_pt(&ppr, section),
            space_after_pt: resolve_after_pt(&ppr, section),
            contextual_spacing: ppr.contextual_spacing.unwrap_or(false),
            widow_control: ppr.widow_control.unwrap_or(true),
            keep_lines: ppr.keep_lines.unwrap_or(false),
            keep_next: ppr.keep_next.unwrap_or(false),
            page_break_before: ppr.page_break_before.unwrap_or(false),
            lines: vec![line],
            floating_drawings: Vec::new(),
            floating_shapes: Vec::new(),
            para_shading,
        };
    }

    // Collect atoms, parallel styles, floating drawings, and floating shapes
    let mut atoms: Vec<ShapedAtom> = Vec::new();
    let mut atom_styles: Vec<CharStyleSpan> = Vec::new();
    let mut floating_drawings: Vec<Drawing> = Vec::new();
    let mut floating_shapes: Vec<DocxShape> = Vec::new();
    let mut inline_math_boxes: Vec<(usize, oxpage_math::MathBox)> = Vec::new();
    let mut inline_shape_map: Vec<(usize, DocxShape, f64, f64)> = Vec::new();
    let mut endnote_atom_map: Vec<(usize, i32)> = Vec::new();
    let mut active_comments: Vec<i32> = Vec::new();
    let mut comment_ref_map: Vec<(usize, i32)> = Vec::new();

    if let Some(lbl) = list_label {
        let lrpr = resolve_run_props(doc, &para.ppr, &para.rpr_default, &RunProps::default());
        let lstyle = char_style_from_rpr(&lrpr, None);
        let shaped = shape_text_run(&lbl, &lrpr, 0.0, fonts);
        atom_styles.resize(atom_styles.len() + shaped.len(), lstyle.clone());
        atoms.extend(shaped);
        let tab_fam = lrpr
            .ascii_font
            .as_deref()
            .or(lrpr.hansi_font.as_deref())
            .unwrap_or("Times New Roman");
        let dummy_font = fonts.resolve(tab_fam, false, false, false);
        let sz = f64::from(lrpr.size_half_pt.unwrap_or(21)) / 2.0;
        atoms.push(ShapedAtom {
            ch: '\t',
            vmetrics: dummy_font.vertical_metrics(sz),
            font: dummy_font,
            glyph_id: 0,
            effective_size_pt: sz,
            base_size_pt: sz,
            advance_pt: 0.0,
            baseline_shift_pt: 0.0,
            scale_x: 1.0,
            spacing_pt: 0.0,
            no_autospace_after: false,
            is_cjk: false,
            is_space: false,
            bold: false,
            italic: false,
            kind: AtomKind::Tab,
        });
        atom_styles.push(lstyle);
    }

    let mut first_run_size_pt: Option<f64> = None;

    for item in &para.items {
        match item {
            ParaItem::Run(run) => {
                let rpr = resolve_run_props(doc, &para.ppr, &para.rpr_default, &run.rpr);
                if rpr.vanish == Some(true)
                    && matches!(
                        &run.content,
                        RunContent::Text(_)
                            | RunContent::Field { .. }
                            | RunContent::Drawing(_)
                            | RunContent::Shape(_)
                            | RunContent::Tab
                    )
                {
                    continue;
                }
                let sz = f64::from(rpr.size_half_pt.unwrap_or(21)) / 2.0;
                if first_run_size_pt.is_none() {
                    first_run_size_pt = Some(sz);
                }
                let active_cid = if opts.show_comments {
                    active_comments.last().copied()
                } else {
                    None
                };
                let style = char_style_from_rpr(&rpr, active_cid);

                match &run.content {
                    RunContent::Text(txt) => {
                        let mut shaped = shape_text_run(txt, &rpr, extra_char_pitch_pt, fonts);
                        if run.rpr.style_id.as_deref() == Some("__footnote_ref_num__")
                            && let Some(last) = shaped.last_mut()
                        {
                            last.no_autospace_after = true;
                        }
                        atom_styles.resize(atom_styles.len() + shaped.len(), style);
                        atoms.extend(shaped);
                    }
                    RunContent::Field { cached_text, .. } => {
                        if !cached_text.is_empty() {
                            let shaped =
                                shape_text_run(cached_text, &rpr, extra_char_pitch_pt, fonts);
                            atom_styles.resize(atom_styles.len() + shaped.len(), style);
                            atoms.extend(shaped);
                        }
                    }
                    RunContent::Revision { kind, text, .. } => match kind {
                        RevisionKind::Insert => {
                            let mut st = style;
                            if opts.show_revisions {
                                st.color = Rgba::rgb(0x15, 0x65, 0xC0);
                                st.underline = true;
                            }
                            let shaped = shape_text_run(text, &rpr, extra_char_pitch_pt, fonts);
                            atom_styles.resize(atom_styles.len() + shaped.len(), st);
                            atoms.extend(shaped);
                        }
                        RevisionKind::Delete => {
                            if opts.show_revisions {
                                let mut st = style;
                                st.color = Rgba::rgb(0xC6, 0x28, 0x28);
                                st.strike = true;
                                let shaped = shape_text_run(text, &rpr, extra_char_pitch_pt, fonts);
                                atom_styles.resize(atom_styles.len() + shaped.len(), st);
                                atoms.extend(shaped);
                            }
                        }
                    },
                    RunContent::CommentRangeStart(id) => {
                        if !active_comments.contains(id) {
                            active_comments.push(*id);
                        }
                    }
                    RunContent::CommentRangeEnd(id) => {
                        if opts.show_comments {
                            let anchor_idx = atoms.len().saturating_sub(1);
                            comment_ref_map.push((anchor_idx, *id));
                        }
                        active_comments.retain(|c| c != id);
                    }
                    RunContent::CommentRef(id) => {
                        if opts.show_comments {
                            let anchor_idx = atoms.len().saturating_sub(1);
                            comment_ref_map.push((anchor_idx, *id));
                        }
                    }
                    RunContent::BookmarkStart(_) | RunContent::Empty => {}
                    RunContent::Tab => {
                        let tab_fam = rpr
                            .ascii_font
                            .as_deref()
                            .or(rpr.hansi_font.as_deref())
                            .unwrap_or("Times New Roman");
                        let f = fonts.resolve(tab_fam, false, false, false);
                        atoms.push(ShapedAtom {
                            ch: '\t',
                            vmetrics: f.vertical_metrics(sz),
                            font: f,
                            glyph_id: 0,
                            effective_size_pt: sz,
                            base_size_pt: sz,
                            advance_pt: 0.0,
                            baseline_shift_pt: 0.0,
                            scale_x: 1.0,
                            spacing_pt: 0.0,
                            no_autospace_after: false,
                            is_cjk: false,
                            is_space: false,
                            bold: false,
                            italic: false,
                            kind: AtomKind::Tab,
                        });
                        atom_styles.push(style);
                    }
                    RunContent::Break(bk) => {
                        let br_fam = rpr
                            .ascii_font
                            .as_deref()
                            .or(rpr.hansi_font.as_deref())
                            .unwrap_or("Times New Roman");
                        let f = fonts.resolve(br_fam, false, false, false);
                        atoms.push(ShapedAtom {
                            ch: '\n',
                            vmetrics: f.vertical_metrics(sz),
                            font: f,
                            glyph_id: 0,
                            effective_size_pt: sz,
                            base_size_pt: sz,
                            advance_pt: 0.0,
                            baseline_shift_pt: 0.0,
                            scale_x: 1.0,
                            spacing_pt: 0.0,
                            no_autospace_after: false,
                            is_cjk: false,
                            is_space: false,
                            bold: false,
                            italic: false,
                            kind: AtomKind::Break(*bk),
                        });
                        atom_styles.push(style);
                    }
                    RunContent::Drawing(drw) => {
                        if drw.inline {
                            let (w, h) = rotated_extent_pt(drw);
                            let f = fonts.resolve("SimSun", false, false, true);
                            let mut vm = f.vertical_metrics(sz);
                            vm.ascent_pt = vm.ascent_pt.max(h);
                            vm.single_line_h_pt = vm.ascent_pt + vm.descent_pt;
                            atoms.push(ShapedAtom {
                                ch: '\u{FFFC}',
                                vmetrics: vm,
                                font: f,
                                glyph_id: 0,
                                effective_size_pt: sz,
                                base_size_pt: sz,
                                advance_pt: w,
                                baseline_shift_pt: 0.0,
                                scale_x: 1.0,
                                spacing_pt: 0.0,
                                no_autospace_after: false,
                                is_cjk: false,
                                is_space: false,
                                bold: false,
                                italic: false,
                                kind: AtomKind::InlineDrawing {
                                    width_pt: w,
                                    height_pt: h,
                                    drawing: drw.clone(),
                                },
                            });
                            atom_styles.push(style);
                        } else {
                            floating_drawings.push(drw.clone());
                        }
                    }
                    RunContent::Shape(shape) => {
                        if shape.inline {
                            let (w, h) =
                                rotated_dims_pt(shape.width_pt, shape.height_pt, shape.rot_deg);
                            let w = w.max(1.0);
                            let h = h.max(1.0);
                            let f = fonts.resolve("SimSun", false, false, true);
                            let mut vm = f.vertical_metrics(sz);
                            vm.ascent_pt = vm.ascent_pt.max(h);
                            vm.single_line_h_pt = vm.ascent_pt + vm.descent_pt;
                            let idx = atoms.len();
                            atoms.push(ShapedAtom {
                                ch: '\u{FFFD}',
                                vmetrics: vm,
                                font: f,
                                glyph_id: 0,
                                effective_size_pt: sz,
                                base_size_pt: sz,
                                advance_pt: w,
                                baseline_shift_pt: 0.0,
                                scale_x: 1.0,
                                spacing_pt: 0.0,
                                no_autospace_after: false,
                                is_cjk: false,
                                is_space: false,
                                bold: false,
                                italic: false,
                                kind: AtomKind::Glyph,
                            });
                            atom_styles.push(style);
                            inline_shape_map.push((idx, (**shape).clone(), w, h));
                        } else {
                            floating_shapes.push((**shape).clone());
                        }
                    }
                    RunContent::FootnoteRef(fn_id) => {
                        let id_str = fn_id.to_string();
                        let mut fn_rpr = rpr.clone();
                        fn_rpr.vert_align = Some(VertAlign::Superscript);
                        let mut shaped = shape_text_run(&id_str, &fn_rpr, 0.0, fonts);
                        if let Some(first) = shaped.first_mut() {
                            first.kind = AtomKind::FootnoteRef(*fn_id);
                        }
                        atom_styles.resize(atom_styles.len() + shaped.len(), style);
                        atoms.extend(shaped);
                    }
                    RunContent::EndnoteRef(en_id) => {
                        let id_str = format!("[{en_id}]");
                        let mut en_rpr = rpr.clone();
                        en_rpr.vert_align = Some(VertAlign::Superscript);
                        let start_idx = atoms.len();
                        let shaped = shape_text_run(&id_str, &en_rpr, 0.0, fonts);
                        if !shaped.is_empty() {
                            endnote_atom_map.push((start_idx, *en_id));
                        }
                        atom_styles.resize(atom_styles.len() + shaped.len(), style);
                        atoms.extend(shaped);
                    }
                }
            }
            ParaItem::Math(mnode) => {
                let rpr =
                    resolve_run_props(doc, &para.ppr, &para.rpr_default, &RunProps::default());
                let sz = f64::from(rpr.size_half_pt.unwrap_or(21)) / 2.0;
                let style = char_style_from_rpr(&rpr, None);
                let mb = layout_omml(mnode, sz, MathStyleLevel::Text, fonts);
                let idx = atoms.len();
                let f = fonts.resolve("Cambria Math", false, false, false);
                let vm = oxpage_font::VerticalMetrics {
                    ascent_pt: mb.ascent_pt,
                    descent_pt: mb.descent_pt,
                    single_line_h_pt: mb.ascent_pt + mb.descent_pt,
                };
                atoms.push(ShapedAtom {
                    ch: '\u{FFFC}',
                    font: f,
                    glyph_id: 0,
                    effective_size_pt: sz,
                    base_size_pt: sz,
                    advance_pt: mb.width_pt,
                    baseline_shift_pt: 0.0,
                    scale_x: 1.0,
                    spacing_pt: 0.0,
                    no_autospace_after: false,
                    vmetrics: vm,
                    is_cjk: false,
                    is_space: false,
                    bold: false,
                    italic: false,
                    kind: AtomKind::Glyph,
                });
                atom_styles.push(style);
                inline_math_boxes.push((idx, mb));
            }
        }
    }

    let snap_to_chars =
        section.doc_grid_type.as_deref() == Some("snapToChars") && ppr.snap_to_grid.unwrap_or(true);
    let char_grid_pitch_pt = if snap_to_chars {
        Some((doc_def_sz_pt + extra_char_pitch_pt).max(1.0))
    } else {
        None
    };

    // Inject CJK <-> Latin/Digit auto-spacing (default ON in WordprocessingML; bypassed under snapToChars grid snapping)
    if !snap_to_chars {
        inject_cjk_autospace(
            &mut atoms,
            ppr.auto_space_de.unwrap_or(true),
            ppr.auto_space_dn.unwrap_or(true),
        );
    }

    // Resolve indents
    let para_sz = first_run_size_pt.unwrap_or(doc_def_sz_pt);
    let left_ind_pt = ppr
        .indent_left_chars
        .map(|c| (f64::from(c) / 100.0) * doc_def_sz_pt)
        .unwrap_or_else(|| twips_to_pt(ppr.indent_left_twips.unwrap_or(0)));
    let right_ind_pt = twips_to_pt(ppr.indent_right_twips.unwrap_or(0));
    let first_line_delta_pt = if let Some(flc) = ppr.indent_first_line_chars {
        (f64::from(flc) / 100.0) * para_sz
    } else if let Some(fl) = ppr.indent_first_line_twips {
        twips_to_pt(fl)
    } else if let Some(hg) = ppr.indent_hanging_twips {
        -twips_to_pt(hg)
    } else {
        0.0
    };

    // Empty paragraph case
    if atoms.is_empty() {
        let def_rpr = resolve_run_props(doc, &para.ppr, &para.rpr_default, &RunProps::default());
        let sz = f64::from(def_rpr.size_half_pt.unwrap_or(21)) / 2.0;
        let fname = def_rpr
            .ascii_font
            .clone()
            .unwrap_or_else(|| "Times New Roman".to_string());
        let f = fonts.resolve(&fname, false, false, false);
        let vm = cjk_vertical_metrics(&f, sz);
        let (box_h, base_off) = compute_line_box_height(
            vm.ascent_pt,
            vm.descent_pt,
            vm.single_line_h_pt,
            &ppr,
            section,
        );
        let ink_h = compute_ink_height(vm.single_line_h_pt, box_h, &ppr, section);
        let line = ParagraphLine {
            text: String::new(),
            x_start_pt: col_left_pt + left_ind_pt + first_line_delta_pt,
            x_end_pt: col_left_pt + left_ind_pt + first_line_delta_pt,
            box_height_pt: box_h,
            ink_height_pt: ink_h,
            baseline_from_top_pt: base_off,
            chars: Vec::new(),
            char_styles: Vec::new(),
            graphic_lines: Vec::new(),
            inline_images: Vec::new(),
            inline_shapes: Vec::new(),
            break_after: None,
            footnote_refs: Vec::new(),
            endnote_refs: Vec::new(),
            para_shading,
            comment_anchors: Vec::new(),
        };
        return LaidOutParagraph {
            style_id: ppr.style_id.clone(),
            space_before_pt: resolve_before_pt(&ppr, section),
            space_after_pt: resolve_after_pt(&ppr, section),
            contextual_spacing: ppr.contextual_spacing.unwrap_or(false),
            widow_control: ppr.widow_control.unwrap_or(true),
            keep_lines: ppr.keep_lines.unwrap_or(false),
            keep_next: ppr.keep_next.unwrap_or(false),
            page_break_before: ppr.page_break_before.unwrap_or(false),
            lines: vec![line],
            floating_drawings,
            floating_shapes,
            para_shading,
        };
    }

    // Line breaking loop
    let kinsoku = ppr.kinsoku.unwrap_or(true);
    let overflow_punct = ppr.overflow_punct.unwrap_or(true);
    let jc = ppr.jc.unwrap_or(Alignment::Left);
    let default_tab_pt = twips_to_pt(doc.settings.default_tab_stop_twips);
    let punct_compress_active = matches!(
        character_spacing_control(doc),
        Some("compressPunctuation") | Some("compressPunctuationAndJapaneseKana")
    ) && (jc == Alignment::Both || doc.settings.compat_mode <= 12);

    let mut lines: Vec<ParagraphLine> = Vec::new();
    let mut start = 0usize;
    let mut sim_y = est_start_y;

    while start < atoms.len() {
        let is_first = lines.is_empty();
        let base_left =
            col_left_pt + left_ind_pt + if is_first { first_line_delta_pt } else { 0.0 };
        let base_right = col_left_pt + col_width_pt - right_ind_pt;

        // Check float exclusion for estimated line box
        let est_h = atoms[start].vmetrics.single_line_h_pt;
        let (line_left, avail_w) =
            match constrain_line_for_floats(base_left, base_right, sim_y, sim_y + est_h, floats) {
                Ok((l, w)) => (l, w),
                Err(jump_y) => {
                    sim_y = jump_y;
                    (base_left, (base_right - base_left).max(1.0))
                }
            };

        // Greedy fit with break opportunities & tabs
        // Allow explicit custom tab stops positioned inside the right-indent gutter (e.g. TOC right-aligned page numbers)
        let mut line_avail_w = avail_w;
        let max_tab_avail_w = (col_left_pt + col_width_pt - line_left + 2.0).max(avail_w);
        let mut x = 0.0;
        let mut end = start;
        let mut last_break_opp: Option<usize> = None;
        let mut explicit_break: Option<BreakKind> = None;

        while end < atoms.len() {
            if let AtomKind::Break(bk) = atoms[end].kind {
                explicit_break = Some(bk);
                break;
            }
            let step = if matches!(atoms[end].kind, AtomKind::Tab) {
                let (adv, custom_tab_x) = next_tab_advance_for_segment(
                    &atoms,
                    end,
                    line_left + x,
                    col_left_pt,
                    &ppr.tabs,
                    default_tab_pt,
                );
                if let Some(tx) = custom_tab_x {
                    let rel_target = tx - line_left;
                    if rel_target > line_avail_w && rel_target <= max_tab_avail_w {
                        line_avail_w = rel_target;
                    }
                }
                adv
            } else {
                atoms[end].advance_pt
            };

            // Check overflow (trailing space does not force wrap!)
            if !atoms[end].is_space && x + step > line_avail_w + 0.001 && end > start {
                // Under jc="both", WordprocessingML allows mild inter-word ASCII space compression
                // so a word that only slightly overflows the right margin stays on the line.
                if jc == Alignment::Both
                    && !atoms[end].is_cjk
                    && !matches!(atoms[end].kind, AtomKind::Tab | AtomKind::Break(_))
                {
                    let mut word_end = end;
                    let mut word_w = x;
                    while word_end < atoms.len()
                        && !atoms[word_end].is_space
                        && !atoms[word_end].is_cjk
                        && !matches!(atoms[word_end].kind, AtomKind::Tab | AtomKind::Break(_))
                    {
                        word_w += atoms[word_end].advance_pt;
                        word_end += 1;
                        if word_end < atoms.len()
                            && can_break_between(&atoms[word_end - 1], &atoms[word_end])
                        {
                            break;
                        }
                    }
                    let space_w_sum: f64 = atoms[start..end]
                        .iter()
                        .filter(|a| a.is_space)
                        .map(|a| a.advance_pt)
                        .sum();
                    if space_w_sum > 0.0
                        && word_w <= avail_w + space_w_sum * MAX_JUSTIFY_SPACE_COMPRESS
                    {
                        // Consume trailing ASCII spaces so the line break lands on a valid
                        // break opportunity (after space) instead of backtracking before the word.
                        while word_end < atoms.len() && atoms[word_end].is_space {
                            word_end += 1;
                        }
                        end = word_end;
                    }
                }
                break;
            }
            x += step;
            end += 1;

            if end < atoms.len() && can_break_between(&atoms[end - 1], &atoms[end]) {
                last_break_opp = Some(end);
            }
        }

        let reached_end = end == atoms.len();
        let mut line_end = end;
        let mut next_start = if explicit_break.is_some() {
            end + 1
        } else {
            end
        };

        if !reached_end && explicit_break.is_none() {
            // Word boundary backtrack if we broke mid-Latin-word
            if !can_break_between(&atoms[end - 1], &atoms[end])
                && let Some(opp) = last_break_opp
                && opp > start
            {
                line_end = opp;
                next_start = opp;
            }
            // Kinsoku rules
            if kinsoku && line_end < atoms.len() && line_end > start {
                let next_ch = atoms[line_end].ch;
                if KINSOKU_NO_START.contains(&next_ch) {
                    let mut handled = false;
                    // Count how many consecutive NO_START punctuation chars follow at line_end
                    // (e.g. `”。`, `”，`, `）。`) so push-in/hang never strands a lone `。` on the next line!
                    let mut push_end = line_end;
                    while push_end < atoms.len() && KINSOKU_NO_START.contains(&atoms[push_end].ch) {
                        push_end += 1;
                    }
                    let consec_no_start = push_end - line_end;

                    // Q7: Push-in 50% compression on trailing full-width CJK punctuation when active
                    if punct_compress_active
                        && atoms[line_end..push_end]
                            .iter()
                            .all(|a| COMPRESSIBLE_CLOSING_PUNCT.contains(&a.ch))
                    {
                        let base_w: f64 = atoms[start..push_end].iter().map(|a| a.advance_pt).sum();
                        let mut overflow = base_w - line_avail_w;
                        let mut compress_indices = Vec::new();
                        let mut idx = push_end - 1;
                        loop {
                            if COMPRESSIBLE_CLOSING_PUNCT.contains(&atoms[idx].ch) {
                                compress_indices.push(idx);
                                overflow -= atoms[idx].advance_pt * 0.5;
                                if overflow <= 0.001 {
                                    break;
                                }
                            } else {
                                break;
                            }
                            if idx == start {
                                break;
                            }
                            idx -= 1;
                        }
                        if overflow <= 0.001 && !compress_indices.is_empty() {
                            for ci in compress_indices {
                                atoms[ci].advance_pt *= 0.5;
                            }
                            line_end = push_end;
                            next_start = line_end;
                            handled = true;
                        }
                    }
                    if !handled {
                        if overflow_punct
                            && jc == Alignment::Both
                            && consec_no_start == 1
                            && OVERFLOW_HANG_PUNCT.contains(&next_ch)
                        {
                            // Hang 1 punctuation char past right margin only when it does NOT strand another NO_START char
                            line_end += 1;
                            next_start = line_end;
                        } else {
                            // Backtrack past all consecutive NO_START / NO_END kinsoku violations
                            while line_end > start + 1
                                && (KINSOKU_NO_START.contains(&atoms[line_end].ch)
                                    || KINSOKU_NO_END.contains(&atoms[line_end - 1].ch))
                            {
                                line_end -= 1;
                            }
                            next_start = line_end;
                        }
                    }
                } else if KINSOKU_NO_END.contains(&atoms[line_end - 1].ch) && line_end - start > 1 {
                    while line_end > start + 1 && KINSOKU_NO_END.contains(&atoms[line_end - 1].ch) {
                        line_end -= 1;
                    }
                    next_start = line_end;
                }
            }
        }

        // Trim trailing undecorated spaces from visual line width (preserve underlined/struck/highlighted spaces for form fill lines)
        let mut vis_end = line_end;
        while vis_end > start
            && atoms[vis_end - 1].is_space
            && !atom_styles.get(vis_end - 1).is_some_and(|st| {
                st.underline
                    || st.double_underline
                    || st.strike
                    || st.dstrike
                    || st.bg_fill.is_some()
            })
        {
            vis_end -= 1;
        }

        let is_last_line = reached_end || (explicit_break.is_some() && next_start >= atoms.len());
        let expand_shift_return =
            explicit_break == Some(BreakKind::Line) && !doc.settings.do_not_expand_shift_return;
        let built = build_line_geometry(
            &atoms[start..vis_end],
            &atom_styles[start..vis_end],
            start,
            &inline_math_boxes,
            &inline_shape_map,
            &endnote_atom_map,
            &comment_ref_map,
            line_left,
            col_left_pt,
            line_avail_w,
            jc,
            is_last_line && !expand_shift_return,
            &ppr,
            section,
            char_grid_pitch_pt,
            default_tab_pt,
            explicit_break,
            para_shading,
            fonts,
        );
        sim_y += built.box_height_pt;
        lines.push(built);

        start = next_start;
        if explicit_break.is_some() && start >= atoms.len() {
            break;
        }
    }

    LaidOutParagraph {
        style_id: ppr.style_id.clone(),
        space_before_pt: resolve_before_pt(&ppr, section),
        space_after_pt: resolve_after_pt(&ppr, section),
        contextual_spacing: ppr.contextual_spacing.unwrap_or(false),
        widow_control: ppr.widow_control.unwrap_or(true),
        keep_lines: ppr.keep_lines.unwrap_or(false),
        keep_next: ppr.keep_next.unwrap_or(false),
        page_break_before: ppr.page_break_before.unwrap_or(false),
        lines,
        floating_drawings,
        floating_shapes,
        para_shading,
    }
}

fn can_break_between(a: &ShapedAtom, b: &ShapedAtom) -> bool {
    if a.is_space || matches!(a.kind, AtomKind::Tab) {
        return true;
    }
    if a.is_cjk || b.is_cjk {
        return true;
    }
    if a.ch == '-' {
        return true;
    }
    // WordprocessingML treats '/' inside paths/URLs as non-breaking.
    if a.ch == '/' {
        return false;
    }
    let mut pair = [0u8; 8];
    let s1 = a.ch.encode_utf8(&mut pair[..4]).len();
    let s2 = b.ch.encode_utf8(&mut pair[s1..]).len();
    if let Ok(s) = std::str::from_utf8(&pair[..s1 + s2]) {
        return unicode_linebreak::linebreaks(s).any(|(pos, _)| pos == s1);
    }
    false
}

fn next_tab_advance_for_segment(
    atoms: &[ShapedAtom],
    tab_idx: usize,
    cur_abs_x: f64,
    col_left: f64,
    custom_tabs: &[TabStop],
    default_step: f64,
) -> (f64, Option<f64>) {
    let rel_x = cur_abs_x - col_left;
    let next_custom = custom_tabs
        .iter()
        .filter(|t| t.kind != TabKind::Clear && twips_to_pt(t.pos_twips) > rel_x + 0.01)
        .min_by(|a, b| a.pos_twips.cmp(&b.pos_twips));

    if let Some(tab) = next_custom {
        let tab_x = col_left + twips_to_pt(tab.pos_twips);
        let seg_start = tab_idx + 1;
        let mut seg_end = seg_start;
        while seg_end < atoms.len()
            && !matches!(atoms[seg_end].kind, AtomKind::Tab | AtomKind::Break(_))
        {
            seg_end += 1;
        }
        let seg_w: f64 = atoms[seg_start..seg_end].iter().map(|a| a.advance_pt).sum();
        let target_x = match tab.kind {
            TabKind::Left | TabKind::Clear => tab_x,
            TabKind::Center => (tab_x - seg_w * 0.5).max(cur_abs_x),
            TabKind::Right => (tab_x - seg_w).max(cur_abs_x),
            TabKind::Decimal => {
                let pre_dot: f64 = atoms[seg_start..seg_end]
                    .iter()
                    .take_while(|a| a.ch != '.')
                    .map(|a| a.advance_pt)
                    .sum();
                (tab_x - pre_dot).max(cur_abs_x)
            }
        };
        return ((target_x - cur_abs_x).max(0.0), Some(tab_x));
    }

    let step = default_step.max(1.0);
    let target_rel = ((rel_x / step).floor() + 1.0) * step;
    ((target_rel - rel_x).max(0.0), None)
}

#[allow(clippy::too_many_arguments)]
fn build_line_geometry(
    slice: &[ShapedAtom],
    style_slice: &[CharStyleSpan],
    global_offset: usize,
    inline_math: &[(usize, oxpage_math::MathBox)],
    inline_shapes_in: &[(usize, DocxShape, f64, f64)],
    endnote_map: &[(usize, i32)],
    comment_map: &[(usize, i32)],
    line_left: f64,
    col_left: f64,
    avail_w: f64,
    jc: Alignment,
    is_last_line: bool,
    ppr: &ParaProps,
    section: &SectionProps,
    char_grid_pitch_pt: Option<f64>,
    default_tab_pt: f64,
    break_after: Option<BreakKind>,
    para_shading: Option<Rgba>,
    fonts: &mut FontManager,
) -> ParagraphLine {
    // First pass: position atoms left-to-right honoring snapToChars grid & custom tabs
    let mut xs: Vec<f64> = Vec::with_capacity(slice.len());
    let mut tab_leaders: Vec<(usize, f64, f64, TabLeader)> = Vec::new();
    let mut x = line_left;
    let has_tab = slice.iter().any(|a| matches!(a.kind, AtomKind::Tab));
    if let Some(grid_pitch) = char_grid_pitch_pt
        && !has_tab
    {
        // Q11 snapToChars: each CJK char snaps individually to ceil(w / grid_pitch) cells,
        // and each contiguous non-CJK span snaps as a group to ceil(W / grid_pitch) cells,
        // centered inside its allocated grid cells.
        let mut idx = 0;
        while idx < slice.len() {
            if slice[idx].is_cjk {
                let w = slice[idx].advance_pt;
                let cells = ((w / grid_pitch) - 1e-4).ceil().max(1.0);
                let slot_w = cells * grid_pitch;
                let pad = (slot_w - w).max(0.0) * 0.5;
                xs.push(x + pad);
                x += slot_w;
                idx += 1;
            } else {
                let span_start = idx;
                let mut span_w = 0.0;
                while idx < slice.len() && !slice[idx].is_cjk {
                    span_w += slice[idx].advance_pt;
                    idx += 1;
                }
                let cells = ((span_w / grid_pitch) - 1e-4).ceil().max(1.0);
                let slot_w = cells * grid_pitch;
                let pad = (slot_w - span_w).max(0.0) * 0.5;
                let mut cur = x + pad;
                for a in &slice[span_start..idx] {
                    xs.push(cur);
                    cur += a.advance_pt;
                }
                x += slot_w;
            }
        }
    } else {
        let mut i = 0;
        while i < slice.len() {
            if matches!(slice[i].kind, AtomKind::Tab) {
                xs.push(x);
                let rel_x = x - col_left;
                // Find next custom tab stop
                let next_custom = ppr
                    .tabs
                    .iter()
                    .filter(|t| t.kind != TabKind::Clear && twips_to_pt(t.pos_twips) > rel_x + 0.01)
                    .min_by(|a, b| a.pos_twips.cmp(&b.pos_twips));
                // Measure segment until next Tab
                let seg_start = i + 1;
                let mut seg_end = seg_start;
                while seg_end < slice.len() && !matches!(slice[seg_end].kind, AtomKind::Tab) {
                    seg_end += 1;
                }
                let seg_w: f64 = slice[seg_start..seg_end].iter().map(|a| a.advance_pt).sum();

                if let Some(tab) = next_custom {
                    let tab_start_x = x;
                    let tab_x = col_left + twips_to_pt(tab.pos_twips);
                    x = match tab.kind {
                        TabKind::Left | TabKind::Clear => tab_x,
                        TabKind::Center => (tab_x - seg_w * 0.5).max(x),
                        TabKind::Right => (tab_x - seg_w).max(x),
                        TabKind::Decimal => {
                            let pre_dot: f64 = slice[seg_start..seg_end]
                                .iter()
                                .take_while(|a| a.ch != '.')
                                .map(|a| a.advance_pt)
                                .sum();
                            (tab_x - pre_dot).max(x)
                        }
                    };
                    if tab.leader != TabLeader::None && x > tab_start_x + 4.0 {
                        tab_leaders.push((i, tab_start_x, x, tab.leader));
                    }
                } else {
                    let step = default_tab_pt.max(1.0);
                    let next_rel = ((rel_x / step).floor() + 1.0) * step;
                    x = col_left + next_rel;
                }
                i += 1;
                continue;
            }
            xs.push(x);
            x += slice[i].advance_pt;
            i += 1;
        }
    }

    let raw_w = (x - line_left).max(0.0);
    let slack = (avail_w - raw_w).max(0.0);

    // Apply alignment adjustments (including slight space compression when jc="both" fit a word via compression)
    if !has_tab && !slice.is_empty() {
        if raw_w > avail_w + 0.001 && jc == Alignment::Both && !is_last_line {
            let sp_gaps: Vec<usize> = slice
                .iter()
                .enumerate()
                .take(slice.len().saturating_sub(1))
                .filter(|(_, a)| a.is_space)
                .map(|(idx, _)| idx)
                .collect();
            if !sp_gaps.is_empty() {
                let per_gap = (avail_w - raw_w) / (sp_gaps.len() as f64);
                let mut acc = 0.0;
                for (idx, px) in xs.iter_mut().enumerate() {
                    *px += acc;
                    if sp_gaps.contains(&idx) {
                        acc += per_gap;
                    }
                }
            }
        } else if slack > 0.001 {
            match jc {
                Alignment::Left => {}
                Alignment::Center => {
                    let shift = slack * 0.5;
                    for px in &mut xs {
                        *px += shift;
                    }
                }
                Alignment::Right => {
                    for px in &mut xs {
                        *px += slack;
                    }
                }
                Alignment::Both if !is_last_line => {
                    let gaps = collect_justify_gaps(slice, false);
                    if !gaps.is_empty() {
                        let per_gap = slack / (gaps.len() as f64);
                        let mut acc = 0.0;
                        for (idx, px) in xs.iter_mut().enumerate() {
                            *px += acc;
                            if gaps.contains(&idx) {
                                acc += per_gap;
                            }
                        }
                    }
                }
                Alignment::Distribute => {
                    let gaps = collect_justify_gaps(slice, true);
                    if !gaps.is_empty() {
                        let per_gap = slack / (gaps.len() as f64);
                        let mut acc = 0.0;
                        for (idx, px) in xs.iter_mut().enumerate() {
                            *px += acc;
                            if gaps.contains(&idx) {
                                acc += per_gap;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Compute vertical metrics across line atoms (including raised w:position expansion per Phase 3 p3_12)
    let mut max_asc: f64 = 0.0;
    let mut max_desc: f64 = 0.0;
    let mut max_single_h: f64 = 0.0;
    for a in slice {
        let extra_raise =
            if (a.effective_size_pt - a.base_size_pt).abs() < 0.01 && a.baseline_shift_pt < 0.0 {
                -a.baseline_shift_pt
            } else {
                0.0
            };
        let extra_lower =
            if (a.effective_size_pt - a.base_size_pt).abs() < 0.01 && a.baseline_shift_pt > 0.0 {
                a.baseline_shift_pt
            } else {
                0.0
            };
        max_asc = max_asc.max(a.vmetrics.ascent_pt + extra_raise);
        max_desc = max_desc.max(a.vmetrics.descent_pt + extra_lower);
        max_single_h = max_single_h.max(a.vmetrics.single_line_h_pt + extra_raise + extra_lower);
    }
    let natural_h = max_single_h.max(max_asc + max_desc);
    let (box_h, base_off) = compute_line_box_height(max_asc, max_desc, natural_h, ppr, section);
    let ink_h = compute_ink_height(natural_h, box_h, ppr, section);

    // Emit LayoutChar / LayoutImage / InlinePlacedShape / inline Math glyphs
    let mut chars = Vec::new();
    let mut char_styles = Vec::new();
    let mut glines = Vec::new();
    let mut inline_imgs = Vec::new();
    let mut inline_shapes = Vec::new();
    let mut fn_refs = Vec::new();
    let mut en_refs = Vec::new();
    let mut comment_anchors = Vec::new();

    for (idx, a) in slice.iter().enumerate() {
        let gx = xs[idx];
        let gidx = global_offset + idx;
        let st = style_slice.get(idx).cloned().unwrap_or_default();

        for &(e_idx, en_id) in endnote_map {
            if e_idx == gidx && !en_refs.contains(&en_id) {
                en_refs.push(en_id);
            }
        }
        for &(c_idx, cid) in comment_map {
            if c_idx == gidx && !comment_anchors.iter().any(|&(id, _)| id == cid) {
                comment_anchors.push((cid, gx + a.advance_pt));
            }
        }

        match &a.kind {
            AtomKind::Tab => {
                if let Some(&(_, start_x, end_x, leader)) =
                    tab_leaders.iter().find(|&&(ti, _, _, _)| ti == idx)
                {
                    let leader_ch = match leader {
                        TabLeader::Dot => '.',
                        TabLeader::MiddleDot => '·',
                        TabLeader::Hyphen => '-',
                        TabLeader::Underscore => '_',
                        TabLeader::None => continue,
                    };
                    let prefer_cjk = leader_ch == '·';
                    let loaded = fonts.resolve(&a.font.family, false, false, prefer_cjk);
                    let (gid, adv) = loaded.glyph_advance_pt(leader_ch, a.effective_size_pt);
                    let step = match leader {
                        TabLeader::Dot | TabLeader::MiddleDot => {
                            adv.max(a.effective_size_pt * 0.36).max(3.0)
                        }
                        _ => adv.max(2.0),
                    };
                    let leader_style = CharStyleSpan {
                        color: Rgba::rgb(0x44, 0x44, 0x44),
                        ..CharStyleSpan::default()
                    };
                    let mut lx = start_x + 2.0;
                    while lx + adv <= end_x - 2.0 {
                        chars.push(LayoutChar {
                            text: leader_ch.to_string(),
                            font: loaded.family.clone(),
                            size_pt: a.effective_size_pt,
                            x_pt: lx,
                            y_baseline_pt: 0.0,
                            adv_pt: adv,
                            glyph_id: gid,
                            scale_x: 1.0,
                            bold: false,
                            italic: false,
                        });
                        char_styles.push(leader_style.clone());
                        lx += step;
                    }
                }
            }
            AtomKind::Break(_) => {}
            AtomKind::InlineDrawing {
                width_pt,
                height_pt,
                drawing,
            } => {
                inline_imgs.push(LayoutImage {
                    name: drawing
                        .rid
                        .clone()
                        .unwrap_or_else(|| "inline_img".to_string()),
                    bbox_pt: [gx, -height_pt, gx + width_pt, 0.0],
                    width_pt: *width_pt,
                    height_pt: *height_pt,
                    rid: drawing.rid.clone(),
                    behind_doc: false,
                    crop: drawing.crop_rect(),
                    rot_deg: drawing.rot_deg,
                    flip_h: drawing.flip_h,
                    flip_v: drawing.flip_v,
                });
            }
            AtomKind::FootnoteRef(id) => {
                fn_refs.push(*id);
                chars.push(LayoutChar {
                    text: a.ch.to_string(),
                    font: a.font.family.clone(),
                    size_pt: a.effective_size_pt,
                    x_pt: gx,
                    y_baseline_pt: a.baseline_shift_pt,
                    adv_pt: a.advance_pt,
                    glyph_id: a.glyph_id,
                    scale_x: a.scale_x,
                    bold: a.bold,
                    italic: a.italic,
                });
                char_styles.push(st);
            }
            AtomKind::Glyph => {
                if a.ch == '\u{FFFC}' {
                    if let Some((_, mb)) = inline_math.iter().find(|(k, _)| *k == gidx) {
                        for mc in &mb.chars {
                            let mut c = mc.clone();
                            c.x_pt += gx;
                            chars.push(c);
                            char_styles.push(st.clone());
                        }
                        for mr in &mb.rules {
                            let mut r = mr.clone();
                            r.x0 += gx;
                            r.x1 += gx;
                            glines.push(r);
                        }
                    }
                } else if a.ch == '\u{FFFD}'
                    && let Some((_, sh, w, h)) =
                        inline_shapes_in.iter().find(|(k, _, _, _)| *k == gidx)
                {
                    inline_shapes.push(InlinePlacedShape {
                        shape: sh.clone(),
                        bbox_pt: [gx, -h, gx + w, 0.0],
                    });
                } else if !a.is_space
                    || st.underline
                    || st.double_underline
                    || st.strike
                    || st.dstrike
                    || st.bg_fill.is_some()
                {
                    chars.push(LayoutChar {
                        text: a.ch.to_string(),
                        font: a.font.family.clone(),
                        size_pt: a.effective_size_pt,
                        x_pt: gx,
                        y_baseline_pt: a.baseline_shift_pt,
                        adv_pt: a.advance_pt,
                        glyph_id: a.glyph_id,
                        scale_x: a.scale_x,
                        bold: a.bold,
                        italic: a.italic,
                    });
                    char_styles.push(st);
                }
            }
        }
    }

    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    let x_start_pt = chars.first().map(|c| c.x_pt).unwrap_or(line_left);
    let x_end_pt = chars
        .last()
        .map(|c| c.x_pt + c.adv_pt)
        .unwrap_or(x_start_pt);

    ParagraphLine {
        text,
        x_start_pt,
        x_end_pt,
        box_height_pt: box_h,
        ink_height_pt: ink_h,
        baseline_from_top_pt: base_off,
        chars,
        char_styles,
        graphic_lines: glines,
        inline_images: inline_imgs,
        inline_shapes,
        break_after,
        footnote_refs: fn_refs,
        endnote_refs: en_refs,
        para_shading,
        comment_anchors,
    }
}

/// under jc="both", stretch ASCII spaces + CJK-to-anything boundaries (so CJK+space+Latin gets 2 slots,
/// Latin+space+CJK gets 1 slot, intra-Latin gets 0 slots, and single unbreakable Latin word stays unstretched).
fn collect_justify_gaps(slice: &[ShapedAtom], distribute_all: bool) -> Vec<usize> {
    if slice.len() < 2 {
        return Vec::new();
    }
    if distribute_all {
        return (0..slice.len() - 1).collect();
    }
    let mut gaps = Vec::new();
    for (i, atom) in slice.iter().enumerate().take(slice.len() - 1) {
        if atom.is_space || atom.is_cjk {
            gaps.push(i);
        }
    }
    gaps
}

fn doc_grid_vertical_active(section: &SectionProps) -> bool {
    match section.doc_grid_type.as_deref() {
        Some("default") | None => false,
        Some(_) => section.doc_grid_line_pitch.is_some_and(|p| p > 0),
    }
}

fn compute_ink_height(single_h: f64, box_h: f64, ppr: &ParaProps, section: &SectionProps) -> f64 {
    let rule = ppr.line_rule.unwrap_or(LineSpacingRule::Auto);
    if rule == LineSpacingRule::Auto && !doc_grid_vertical_active(section) {
        single_h.min(box_h)
    } else {
        box_h
    }
}

/// Phase 5 & vertical line-box & baseline model.
pub fn compute_line_box_height(
    max_asc: f64,
    _max_desc: f64,
    single_h: f64,
    ppr: &ParaProps,
    section: &SectionProps,
) -> (f64, f64) {
    let rule = ppr.line_rule.unwrap_or(LineSpacingRule::Auto);
    let line_twips = ppr.line_twips.unwrap_or(240);
    let snap = ppr.snap_to_grid.unwrap_or(true);

    match rule {
        LineSpacingRule::Exact => {
            let h = twips_to_pt(line_twips).max(1.0);
            (h, 0.80 * h)
        }
        LineSpacingRule::AtLeast => {
            let min_h = twips_to_pt(line_twips);
            let h = single_h.max(min_h);
            let extra = (h - single_h).max(0.0);
            (h, max_asc + extra)
        }
        LineSpacingRule::Auto => {
            let mult = f64::from(line_twips) / 240.0;
            if snap
                && doc_grid_vertical_active(section)
                && let Some(pitch_tw) = section.doc_grid_line_pitch
            {
                let pitch = twips_to_pt(pitch_tw);
                let h = if single_h <= pitch + 1e-4 {
                    pitch * mult
                } else {
                    let snapped = ((single_h / pitch) - 1e-4).ceil() * pitch;
                    snapped.max(pitch * mult)
                };
                // Phase 5 p5_02 & Office centers the text vertically within the full
                // grid line box `h` (including multiplier pitch*mult).
                let base_off = max_asc + (h - single_h).max(0.0) * 0.5;
                return (h, base_off);
            }
            let h = single_h * mult;
            (h, max_asc)
        }
    }
}

fn resolve_before_pt(ppr: &ParaProps, section: &SectionProps) -> f64 {
    if let Some(lines) = ppr.space_before_lines {
        let unit = section.doc_grid_line_pitch.map(twips_to_pt).unwrap_or(12.0);
        return (f64::from(lines) / 100.0) * unit;
    }
    twips_to_pt(ppr.space_before_twips.unwrap_or(0))
}

fn resolve_after_pt(ppr: &ParaProps, section: &SectionProps) -> f64 {
    if let Some(lines) = ppr.space_after_lines {
        let unit = section.doc_grid_line_pitch.map(twips_to_pt).unwrap_or(12.0);
        return (f64::from(lines) / 100.0) * unit;
    }
    twips_to_pt(ppr.space_after_twips.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_grid_centers_baseline_in_full_multiplied_box() {
        let ppr = ParaProps {
            line_rule: Some(LineSpacingRule::Auto),
            line_twips: Some(360), // 1.5x
            snap_to_grid: Some(true),
            ..ParaProps::default()
        };
        let sec = SectionProps {
            doc_grid_type: Some("lines".to_string()),
            doc_grid_line_pitch: Some(312), // 15.6 pt
            ..SectionProps::default()
        };
        let (box_h, base_off) = compute_line_box_height(10.6, 3.0, 13.6, &ppr, &sec);
        assert!((box_h - 23.4).abs() < 1e-4);
        // Baseline centered in full 23.4 pt box: 10.6 + (23.4 - 13.6) / 2 = 15.5
        assert!((base_off - 15.5).abs() < 1e-4);
    }

    #[test]
    fn kinsoku_backtracks_consecutive_no_start_punctuation() {
        let mut fonts = FontManager::new_empty();
        let doc = Document::default();
        let sec = SectionProps::default();
        let para = Paragraph {
            ppr: ParaProps {
                kinsoku: Some(true),
                overflow_punct: Some(false),
                jc: Some(Alignment::Left),
                ..ParaProps::default()
            },
            items: vec![ParaItem::Run(Run {
                rpr: RunProps {
                    size_half_pt: Some(24), // 12 pt -> 10 CJK chars = 120 pt
                    ..RunProps::default()
                },
                content: RunContent::Text("一二三四五六七八九，。后续".to_string()),
            })],
            ..Paragraph::default()
        };
        let laid = layout_paragraph(&doc, &para, &sec, 90.0, 120.0, None, &[], 72.0, &mut fonts);
        assert_eq!(laid.lines.len(), 2);
        assert_eq!(laid.lines[0].text, "一二三四五六七八");
        assert_eq!(laid.lines[1].text, "九，。后续");
    }

    #[test]
    fn snap_to_chars_snaps_cjk_and_latin_spans_to_grid_cells() {
        let mut fonts = FontManager::new_empty();
        let doc = Document::default(); // default size = 10.5 pt -> grid_pitch = 10.5 pt
        let sec = SectionProps {
            doc_grid_type: Some("snapToChars".to_string()),
            doc_grid_line_pitch: Some(312),
            ..SectionProps::default()
        };
        let para = Paragraph {
            items: vec![ParaItem::Run(Run {
                rpr: RunProps {
                    size_half_pt: Some(24), // 12 pt CJK -> 2 cells (21.0 pt) each
                    ..RunProps::default()
                },
                content: RunContent::Text("测试".to_string()),
            })],
            ..Paragraph::default()
        };
        let laid = layout_paragraph(&doc, &para, &sec, 90.0, 400.0, None, &[], 72.0, &mut fonts);
        assert_eq!(laid.lines.len(), 1);
        assert_eq!(laid.lines[0].chars.len(), 2);
        // Each 12 pt CJK char centered in 21.0 pt slot -> padding 4.5 pt -> x = 94.5, 115.5
        assert!((laid.lines[0].chars[0].x_pt - 94.5).abs() < 1e-4);
        assert!((laid.lines[0].chars[1].x_pt - 115.5).abs() < 1e-4);
    }

    #[test]
    fn kinsoku_protects_gb_t_9704_hexagonal_brackets() {
        let mut fonts = FontManager::new_empty();
        let doc = Document::default();
        let sec = SectionProps::default();
        let para = Paragraph {
            ppr: ParaProps {
                kinsoku: Some(true),
                overflow_punct: Some(false),
                jc: Some(Alignment::Left),
                ..ParaProps::default()
            },
            items: vec![ParaItem::Run(Run {
                rpr: RunProps {
                    size_half_pt: Some(24), // 12 pt -> 10 CJK chars = 120 pt
                    ..RunProps::default()
                },
                content: RunContent::Text("一二三四五六七八九〔发文〕。".to_string()),
            })],
            ..Paragraph::default()
        };
        let laid = layout_paragraph(&doc, &para, &sec, 90.0, 120.0, None, &[], 72.0, &mut fonts);
        assert_eq!(laid.lines.len(), 2);
        // Opening 〔 must NOT hang at EOL; it moves to line 2
        assert_eq!(laid.lines[0].text, "一二三四五六七八九");
        assert!(laid.lines[1].text.starts_with('〔'));

        let para2 = Paragraph {
            ppr: ParaProps {
                kinsoku: Some(true),
                overflow_punct: Some(false),
                jc: Some(Alignment::Left),
                ..ParaProps::default()
            },
            items: vec![ParaItem::Run(Run {
                rpr: RunProps {
                    size_half_pt: Some(24),
                    ..RunProps::default()
                },
                content: RunContent::Text("一二三四五六七八九十〕。后续".to_string()),
            })],
            ..Paragraph::default()
        };
        let laid2 = layout_paragraph(&doc, &para2, &sec, 90.0, 120.0, None, &[], 72.0, &mut fonts);
        assert_eq!(laid2.lines.len(), 2);
        // Closing 〕 must NOT start line 2; previous char pulls onto line 2 with 〕。
        assert!(!laid2.lines[1].text.starts_with('〕'));
        assert!(laid2.lines[1].text.starts_with("十〕。"));
    }

    #[test]
    fn multilevel_chinese_numbering_is_lgl_and_right_tab_dot_leader_in_gutter() {
        let mut levels = std::collections::HashMap::new();
        levels.insert(
            0,
            NumLevel {
                ilvl: 0,
                start: 1,
                num_fmt: "chineseCountingThousand".to_string(),
                lvl_text: "第%1章".to_string(),
                is_lgl: false,
                indent_left_twips: None,
                indent_hanging_twips: None,
            },
        );
        levels.insert(
            1,
            NumLevel {
                ilvl: 1,
                start: 1,
                num_fmt: "decimal".to_string(),
                lvl_text: "%1.%2".to_string(),
                is_lgl: true,
                indent_left_twips: None,
                indent_hanging_twips: None,
            },
        );
        let mut counters = std::collections::HashMap::new();
        counters.insert((1, 0), 2);
        counters.insert((1, 1), 3);
        assert_eq!(
            format_multilevel_list_label(&levels, 0, &counters, 1),
            "第二章"
        );
        assert_eq!(
            format_multilevel_list_label(&levels, 1, &counters, 1),
            "2.3"
        );

        // TOC right-tab positioned in right-indent gutter (pos=8948 twips > col_w - right_ind)
        // must stay on the same line and emit dot leader glyphs!
        let mut fonts = FontManager::new_empty();
        let doc = Document::default();
        let sec = SectionProps::default();
        let para = Paragraph {
            ppr: ParaProps {
                indent_left_twips: Some(960),
                indent_right_twips: Some(360),
                indent_hanging_twips: Some(960),
                tabs: vec![
                    TabStop {
                        kind: TabKind::Left,
                        pos_twips: 1560,
                        leader: TabLeader::None,
                    },
                    TabStop {
                        kind: TabKind::Right,
                        pos_twips: 8948,
                        leader: TabLeader::Dot,
                    },
                ],
                ..ParaProps::default()
            },
            items: vec![
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("图 1.2".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Tab,
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("测试标题".to_string()),
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Tab,
                }),
                ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Text("12".to_string()),
                }),
            ],
            ..Paragraph::default()
        };
        let laid = layout_paragraph(&doc, &para, &sec, 73.7, 447.9, None, &[], 72.0, &mut fonts);
        assert_eq!(
            laid.lines.len(),
            1,
            "TOC entry with right tab in right-indent gutter must stay on 1 line"
        );
        assert!(
            laid.lines[0].text.contains("..."),
            "dot leader glyphs must be emitted: {}",
            laid.lines[0].text
        );
        assert!(
            laid.lines[0].text.ends_with("12"),
            "page number must stay flush-right at end of line: {}",
            laid.lines[0].text
        );
    }

    #[test]
    fn kinsoku_never_strands_lone_period_after_closing_quote_under_both_justify() {
        let mut fonts = FontManager::new_empty();
        let doc = Document::default();
        let sec = SectionProps::default();
        // 10 chars * 12pt = 120pt -> `”` and `。` are chars 11 & 12 (consecutive NO_START)
        let para = Paragraph {
            ppr: ParaProps {
                kinsoku: Some(true),
                overflow_punct: Some(true),
                jc: Some(Alignment::Both),
                ..ParaProps::default()
            },
            items: vec![ParaItem::Run(Run {
                rpr: RunProps {
                    size_half_pt: Some(24),
                    ..RunProps::default()
                },
                content: RunContent::Text("一二三四五六七八九行”。".to_string()),
            })],
            ..Paragraph::default()
        };
        let laid = layout_paragraph(&doc, &para, &sec, 90.0, 120.0, None, &[], 72.0, &mut fonts);
        for line in &laid.lines {
            assert!(
                !line.text.starts_with('。') && !line.text.starts_with('”'),
                "NO_START punctuation must never start a line: {:?}",
                laid.lines.iter().map(|l| &l.text).collect::<Vec<_>>()
            );
        }
    }
}
