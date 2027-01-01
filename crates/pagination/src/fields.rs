//! OOXML Word field evaluation (`PAGE`, `NUMPAGES`, `TOC`, `REF`, `PAGEREF`, `STYLEREF`,
//! `SEQ`, `DATE`, `TIME`, `AUTHOR`, `TITLE`, `FILENAME`) with two-pass resolution.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use chrono::Local;
use oxpage_docx::resolve_paragraph_props;
use oxpage_font::FontManager;
use oxpage_model::*;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub(crate) struct HeadingEntry {
    pub level: u8, // 1..=3
    pub text: String,
    pub page_num: usize, // 1-based
}

#[derive(Debug, Clone)]
pub(crate) struct BookmarkTarget {
    pub text: String,
    pub page_num: usize, // 1-based
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FieldEvalContext {
    pub page_num: usize,
    pub display_page_num: i32,
    pub page_num_fmt: Option<String>,
    pub page_display_labels: Vec<String>,
    pub num_pages: usize,
    pub headings: Vec<HeadingEntry>,
    pub bookmarks: HashMap<String, BookmarkTarget>,
    /// Per 0-based page index: normalized style key -> first paragraph text on that page.
    pub style_texts_by_page: Vec<HashMap<String, String>>,
    /// Per 0-based page index: normalized style key -> first paragraph list label (`STYLEREF \n`) on that page.
    pub style_labels_by_page: Vec<HashMap<String, String>>,
    /// Running sequence counters keyed by lowercase sequence identifier.
    pub seq_counters: HashMap<String, i32>,
    /// Heading encounter epochs per 0-based level (0..9) for `SEQ <id> \s <level>` resets.
    pub heading_epochs: [u32; 9],
    /// Last heading epoch observed per `(seq_id, reset_level)` pair.
    pub seq_reset_epochs: HashMap<(String, u8), u32>,
    pub core_props: CoreProperties,
    /// Optional resolved page numbers for body `PAGE` fields keyed by occurrence index.
    pub body_page_field_pages: HashMap<usize, usize>,
    pub body_page_field_cursor: usize,
}

impl FieldEvalContext {
    pub(crate) fn on_heading(&mut self, level_1based: u8) {
        if (1..=9).contains(&level_1based) {
            let idx = (level_1based - 1) as usize;
            self.heading_epochs[idx] = self.heading_epochs[idx].saturating_add(1);
            for slot in &mut self.heading_epochs[(idx + 1)..] {
                *slot = slot.saturating_add(1);
            }
        }
    }

    pub(crate) fn display_label_for_physical_page(&self, physical_page_1based: usize) -> String {
        let idx = physical_page_1based.saturating_sub(1);
        if let Some(lbl) = self.page_display_labels.get(idx)
            && !lbl.is_empty()
        {
            return lbl.clone();
        }
        physical_page_1based.max(1).to_string()
    }

    pub(crate) fn lookup_styleref(
        &self,
        target_style: &str,
        page_num_1based: usize,
    ) -> Option<String> {
        let key = normalize_style_key(target_style);
        if key.is_empty() || self.style_texts_by_page.is_empty() {
            return None;
        }
        let max_idx = page_num_1based
            .saturating_sub(1)
            .min(self.style_texts_by_page.len().saturating_sub(1));
        for p_idx in (0..=max_idx).rev() {
            if let Some(txt) = self.style_texts_by_page[p_idx].get(&key)
                && !txt.is_empty()
            {
                return Some(txt.clone());
            }
        }
        None
    }

    pub(crate) fn lookup_styleref_label(
        &self,
        target_style: &str,
        page_num_1based: usize,
    ) -> Option<String> {
        let key = normalize_style_key(target_style);
        if key.is_empty() || self.style_labels_by_page.is_empty() {
            return None;
        }
        let max_idx = page_num_1based
            .saturating_sub(1)
            .min(self.style_labels_by_page.len().saturating_sub(1));
        for p_idx in (0..=max_idx).rev() {
            if let Some(lbl) = self.style_labels_by_page[p_idx].get(&key)
                && !lbl.is_empty()
            {
                return Some(lbl.clone());
            }
        }
        None
    }
}

pub(crate) fn normalize_style_key(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .trim_matches('\'')
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Returns `true` if any body paragraph, table cell, header, or footer contains a `RunContent::Field`.
pub(crate) fn doc_has_fields(doc: &Document) -> bool {
    let blocks_have = |blocks: &[Block]| blocks.iter().any(block_has_fields);
    if doc.sections.iter().any(|s| blocks_have(&s.blocks)) {
        return true;
    }
    if doc.headers.values().any(|b| blocks_have(b)) {
        return true;
    }
    if doc.footers.values().any(|b| blocks_have(b)) {
        return true;
    }
    false
}

pub(crate) fn blocks_have_fields(blocks: &[Block]) -> bool {
    blocks.iter().any(block_has_fields)
}

fn block_has_fields(blk: &Block) -> bool {
    match blk {
        Block::Paragraph(p) => p.items.iter().any(|item| match item {
            ParaItem::Run(r) => match &r.content {
                RunContent::Field { .. } => true,
                RunContent::Shape(sh) => sh.textbox_blocks.iter().any(block_has_fields),
                _ => false,
            },
            ParaItem::Math(_) => false,
        }),
        Block::Table(t) => t.rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|c| c.blocks.iter().any(block_has_fields))
        }),
    }
}

/// Detect Heading 1..=3 level for TOC generation.
pub(crate) fn extract_heading_level(doc: &Document, para: &Paragraph) -> Option<u8> {
    let ppr = resolve_paragraph_props(doc, &para.ppr);
    if let Some(ol) = ppr.outline_lvl
        && (0..=2).contains(&ol)
    {
        return Some((ol + 1) as u8);
    }
    let sid = ppr.style_id.as_deref()?;
    if let Some(lvl) = heading_level_from_name(sid) {
        return Some(lvl);
    }
    if let Some(def) = doc.styles.styles.get(sid)
        && let Some(ref name) = def.name
        && let Some(lvl) = heading_level_from_name(name)
    {
        return Some(lvl);
    }
    None
}

fn heading_level_from_name(s: &str) -> Option<u8> {
    let norm = normalize_style_key(s);
    match norm.as_str() {
        "heading1" | "标题1" | "1" => Some(1),
        "heading2" | "标题2" | "2" => Some(2),
        "heading3" | "标题3" | "3" => Some(3),
        _ => None,
    }
}

/// Collect all normalized style keys matching a paragraph (both `styleId`, `StyleDef::name`,
/// and canonical English/Chinese built-in Heading aliases like `heading1` <-> `标题1`).
pub(crate) fn paragraph_style_keys(doc: &Document, para: &Paragraph) -> Vec<String> {
    let ppr = resolve_paragraph_props(doc, &para.ppr);
    let mut keys = Vec::new();
    let push_key = |keys: &mut Vec<String>, k: String| {
        if !k.is_empty() && !keys.contains(&k) {
            keys.push(k);
        }
    };
    if let Some(ref sid) = ppr.style_id {
        push_key(&mut keys, normalize_style_key(sid));
        if let Some(def) = doc.styles.styles.get(sid)
            && let Some(ref name) = def.name
        {
            push_key(&mut keys, normalize_style_key(name));
        }
    }
    let mut aliases = Vec::new();
    for k in &keys {
        if let Some(rest) = k.strip_prefix("heading")
            && rest.len() == 1
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            aliases.push(format!("标题{rest}"));
        } else if let Some(rest) = k.strip_prefix("标题")
            && rest.len() == 1
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            aliases.push(format!("heading{rest}"));
        }
    }
    for a in aliases {
        push_key(&mut keys, a);
    }
    keys
}

/// Extract plain visible text of a paragraph (for TOC headings, bookmarks, STYLEREF).
pub(crate) fn extract_paragraph_plain_text(para: &Paragraph, include_deleted: bool) -> String {
    let mut out = String::new();
    for item in &para.items {
        if let ParaItem::Run(r) = item {
            match &r.content {
                RunContent::Text(t) => out.push_str(t),
                RunContent::Field { cached_text, .. } => out.push_str(cached_text),
                RunContent::Revision { kind, text, .. } => {
                    if *kind == RevisionKind::Insert || include_deleted {
                        out.push_str(text);
                    }
                }
                RunContent::Tab => out.push(' '),
                _ => {}
            }
        }
    }
    out.trim().to_string()
}

/// Collect initial headings & bookmarks before Pass 1 (all initialized to page 1).
pub(crate) fn collect_initial_context(doc: &Document) -> FieldEvalContext {
    let mut ctx = FieldEvalContext {
        page_num: 1,
        display_page_num: 1,
        num_pages: 1,
        core_props: doc.core_props.clone(),
        ..FieldEvalContext::default()
    };
    for sec in &doc.sections {
        collect_blocks_meta(doc, &sec.blocks, &mut ctx);
    }
    ctx
}

fn collect_blocks_meta(doc: &Document, blocks: &[Block], ctx: &mut FieldEvalContext) {
    for blk in blocks {
        match blk {
            Block::Paragraph(p) => {
                let text = extract_paragraph_plain_text(p, false);
                if let Some(lvl) = extract_heading_level(doc, p)
                    && !text.is_empty()
                {
                    ctx.headings.push(HeadingEntry {
                        level: lvl,
                        text: text.clone(),
                        page_num: 1,
                    });
                }
                for bm in &p.bookmarks {
                    ctx.bookmarks.insert(
                        bm.to_ascii_lowercase(),
                        BookmarkTarget {
                            text: text.clone(),
                            page_num: 1,
                        },
                    );
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        collect_blocks_meta(doc, &cell.blocks, ctx);
                    }
                }
            }
        }
    }
}

/// Split a Word field instruction into `(field_code_upper, tokens)` respecting quoted arguments.
fn tokenize_field_instr(instr: &str) -> (String, Vec<String>) {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in instr.trim().chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    let code = tokens
        .first()
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_default();
    (code, tokens)
}

fn find_switch_value<'a>(tokens: &'a [String], switch: &str) -> Option<&'a str> {
    for i in 1..tokens.len() {
        if tokens[i].eq_ignore_ascii_case(switch) {
            return tokens.get(i + 1).map(String::as_str);
        }
    }
    None
}

fn has_switch(tokens: &[String], switch: &str) -> bool {
    tokens
        .iter()
        .skip(1)
        .any(|t| t.eq_ignore_ascii_case(switch))
}

fn first_positional_arg(tokens: &[String]) -> Option<&str> {
    let mut i = 1usize;
    while i < tokens.len() {
        if tokens[i].starts_with('\\') {
            // Switch possibly taking a value
            if matches!(
                tokens[i].to_ascii_lowercase().as_str(),
                "\\@" | "\\#" | "\\o" | "\\r" | "\\*" | "\\d" | "\\t" | "\\s"
            ) {
                i += 2;
            } else {
                i += 1;
            }
        } else {
            return Some(tokens[i].as_str());
        }
    }
    None
}

/// Format current local date/time using Word's `\@ "..."` format pattern (e.g. `yyyy-MM-dd`, `HH:mm:ss`).
pub(crate) fn format_word_datetime(pattern: &str, now: chrono::DateTime<Local>) -> String {
    let bytes = pattern.as_bytes();
    let mut out = String::new();
    let mut i = 0usize;
    let mut in_single_quote = false;
    while i < bytes.len() {
        let rest = &pattern[i..];
        if rest.starts_with('\'') {
            in_single_quote = !in_single_quote;
            i += 1;
            continue;
        }
        if in_single_quote {
            if let Some(ch) = rest.chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if rest.starts_with("yyyy") || rest.starts_with("YYYY") {
            out.push_str(&now.format("%Y").to_string());
            i += 4;
        } else if rest.starts_with("yy") || rest.starts_with("YY") {
            out.push_str(&now.format("%y").to_string());
            i += 2;
        } else if rest.starts_with("MMMM") {
            out.push_str(&now.format("%B").to_string());
            i += 4;
        } else if rest.starts_with("MMM") {
            out.push_str(&now.format("%b").to_string());
            i += 3;
        } else if rest.starts_with("MM") {
            out.push_str(&now.format("%m").to_string());
            i += 2;
        } else if rest.starts_with('M') {
            out.push_str(&now.format("%-m").to_string());
            i += 1;
        } else if rest.starts_with("dddd") {
            out.push_str(&now.format("%A").to_string());
            i += 4;
        } else if rest.starts_with("ddd") {
            out.push_str(&now.format("%a").to_string());
            i += 3;
        } else if rest.starts_with("dd") || rest.starts_with("DD") {
            out.push_str(&now.format("%d").to_string());
            i += 2;
        } else if rest.starts_with('d') || rest.starts_with('D') {
            out.push_str(&now.format("%-d").to_string());
            i += 1;
        } else if rest.starts_with("HH") {
            out.push_str(&now.format("%H").to_string());
            i += 2;
        } else if rest.starts_with('H') {
            out.push_str(&now.format("%-H").to_string());
            i += 1;
        } else if rest.starts_with("hh") {
            out.push_str(&now.format("%I").to_string());
            i += 2;
        } else if rest.starts_with('h') {
            out.push_str(&now.format("%-I").to_string());
            i += 1;
        } else if rest.starts_with("mm") {
            out.push_str(&now.format("%M").to_string());
            i += 2;
        } else if rest.starts_with('m') {
            out.push_str(&now.format("%-M").to_string());
            i += 1;
        } else if rest.starts_with("ss") {
            out.push_str(&now.format("%S").to_string());
            i += 2;
        } else if rest.starts_with('s') {
            out.push_str(&now.format("%-S").to_string());
            i += 1;
        } else if rest.starts_with("AM/PM") || rest.starts_with("am/pm") {
            out.push_str(&now.format("%p").to_string());
            i += 5;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Format a page number according to OOXML `<w:pgNumType w:fmt="..."/>` or `PAGE \* ...` switches.
pub(crate) fn format_page_number(num: i32, fmt: Option<&str>) -> String {
    let Some(f) = fmt else {
        return num.to_string();
    };
    if num <= 0 {
        return num.to_string();
    }
    match f {
        "upperRoman" | "ROMAN" => to_roman(num as u32, true),
        "lowerRoman" | "roman" => to_roman(num as u32, false),
        "upperLetter" | "ALPHABETIC" => to_word_letter(num as u32, b'A'),
        "lowerLetter" | "alphabetic" => to_word_letter(num as u32, b'a'),
        _ => num.to_string(),
    }
}

fn to_roman(mut n: u32, upper: bool) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    const TABLE: &[(u32, &str)] = &[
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
    for &(val, sym) in TABLE {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
    }
    if upper { out } else { out.to_ascii_lowercase() }
}

fn to_word_letter(n: u32, base: u8) -> String {
    let idx = (n - 1) % 26;
    let rep = ((n - 1) / 26 + 1) as usize;
    let ch = (base + idx as u8) as char;
    std::iter::repeat_n(ch, rep).collect()
}

fn find_page_format_switch(tokens: &[String]) -> Option<&str> {
    for i in 1..tokens.len() {
        if tokens[i].eq_ignore_ascii_case("\\*")
            && let Some(val) = tokens.get(i + 1)
            && matches!(
                val.as_str(),
                "ROMAN" | "roman" | "ALPHABETIC" | "alphabetic" | "Arabic" | "ARABIC" | "arabic"
            )
        {
            return Some(val.as_str());
        }
    }
    None
}

/// Evaluate a single scalar Word field instruction into its display string.
pub(crate) fn evaluate_scalar_field(
    instruction: &str,
    cached_text: &str,
    ctx: &mut FieldEvalContext,
    is_header_or_footer: bool,
) -> String {
    let (code, tokens) = tokenize_field_instr(instruction);
    match code.as_str() {
        "PAGE" => {
            let sw_fmt = find_page_format_switch(&tokens);
            if is_header_or_footer {
                let fmt = sw_fmt.or(ctx.page_num_fmt.as_deref());
                format_page_number(ctx.display_page_num, fmt)
            } else {
                let occ = ctx.body_page_field_cursor;
                ctx.body_page_field_cursor += 1;
                let phys = ctx
                    .body_page_field_pages
                    .get(&occ)
                    .copied()
                    .unwrap_or(ctx.page_num.max(1));
                if let Some(f) = sw_fmt {
                    format_page_number(phys as i32, Some(f))
                } else {
                    ctx.display_label_for_physical_page(phys)
                }
            }
        }
        "NUMPAGES" => ctx.num_pages.max(1).to_string(),
        "PAGEREF" => {
            if let Some(bm) = first_positional_arg(&tokens)
                && let Some(target) = ctx.bookmarks.get(&bm.to_ascii_lowercase())
            {
                return ctx.display_label_for_physical_page(target.page_num);
            }
            if !cached_text.is_empty() {
                cached_text.to_string()
            } else {
                "1".to_string()
            }
        }
        "REF" => {
            if let Some(bm) = first_positional_arg(&tokens)
                && let Some(target) = ctx.bookmarks.get(&bm.to_ascii_lowercase())
            {
                if has_switch(&tokens, "\\p") {
                    return target.page_num.max(1).to_string();
                }
                return target.text.clone();
            }
            cached_text.to_string()
        }
        "STYLEREF" => {
            if let Some(style_arg) = first_positional_arg(&tokens) {
                let want_num = has_switch(&tokens, "\\n")
                    || has_switch(&tokens, "\\r")
                    || has_switch(&tokens, "\\w");
                let found = if want_num {
                    ctx.lookup_styleref_label(style_arg, ctx.page_num.max(1))
                } else {
                    ctx.lookup_styleref(style_arg, ctx.page_num.max(1))
                };
                if let Some(f) = found {
                    return f;
                }
            }
            cached_text.to_string()
        }
        "SEQ" => {
            let seq_id = first_positional_arg(&tokens)
                .unwrap_or("default")
                .to_ascii_lowercase();
            if let Some(s_str) = find_switch_value(&tokens, "\\s")
                && let Ok(lvl) = s_str.parse::<u8>()
                && (1..=9).contains(&lvl)
            {
                let cur_epoch = ctx.heading_epochs[(lvl - 1) as usize];
                let key = (seq_id.clone(), lvl);
                if ctx.seq_reset_epochs.get(&key).copied() != Some(cur_epoch) {
                    ctx.seq_reset_epochs.insert(key, cur_epoch);
                    ctx.seq_counters.insert(seq_id.clone(), 0);
                }
            }
            if let Some(reset_str) = find_switch_value(&tokens, "\\r")
                && let Ok(val) = reset_str.parse::<i32>()
            {
                ctx.seq_counters.insert(seq_id, val);
                return val.to_string();
            }
            if has_switch(&tokens, "\\c") {
                let cur = ctx.seq_counters.get(&seq_id).copied().unwrap_or(1);
                return cur.to_string();
            }
            let entry = ctx.seq_counters.entry(seq_id).or_insert(0);
            *entry += 1;
            entry.to_string()
        }
        "DATE" => {
            let fmt = find_switch_value(&tokens, "\\@").unwrap_or("yyyy-MM-dd");
            format_word_datetime(fmt, Local::now())
        }
        "TIME" => {
            let fmt = find_switch_value(&tokens, "\\@").unwrap_or("HH:mm:ss");
            format_word_datetime(fmt, Local::now())
        }
        "AUTHOR" => ctx
            .core_props
            .creator
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cached_text.to_string()),
        "TITLE" => ctx
            .core_props
            .title
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cached_text.to_string()),
        "FILENAME" => ctx
            .core_props
            .filename
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cached_text.to_string()),
        _ => cached_text.to_string(),
    }
}

fn parse_toc_level_range(tokens: &[String]) -> (u8, u8) {
    if let Some(range_str) = find_switch_value(tokens, "\\o")
        && let Some((lo, hi)) = range_str.split_once('-')
        && let (Ok(a), Ok(b)) = (lo.trim().parse::<u8>(), hi.trim().parse::<u8>())
    {
        return (a.clamp(1, 3), b.clamp(1, 3));
    }
    (1, 3)
}

fn is_toc_field(instruction: &str) -> Option<(u8, u8)> {
    let (code, tokens) = tokenize_field_instr(instruction);
    if code == "TOC" {
        Some(parse_toc_level_range(&tokens))
    } else {
        None
    }
}

/// Build auto-generated Table of Contents paragraphs with dotted leaders and right-aligned page numbers.
fn build_toc_paragraphs(
    base_para: &Paragraph,
    base_rpr: &RunProps,
    min_lvl: u8,
    max_lvl: u8,
    col_width_pt: f64,
    ctx: &FieldEvalContext,
    fonts: &mut FontManager,
) -> Vec<Paragraph> {
    let mut out = Vec::new();
    let sz_pt = f64::from(base_rpr.size_half_pt.unwrap_or(21)) / 2.0;
    let fam = base_rpr.ascii_font.as_deref().unwrap_or("Times New Roman");
    let loaded = fonts.resolve(fam, false, false, false);
    let dot_w = loaded.measure_text_pt(".", sz_pt).max(2.2);

    for h in &ctx.headings {
        if h.level < min_lvl || h.level > max_lvl {
            continue;
        }
        let indent_twips = i32::from(h.level.saturating_sub(1)) * 240; // 12pt per level
        let indent_pt = twips_to_pt(indent_twips);
        let page_str = ctx.display_label_for_physical_page(h.page_num);
        let title_w = loaded.measure_text_pt(&h.text, sz_pt);
        let num_w = loaded.measure_text_pt(&page_str, sz_pt);
        let avail_dots = (col_width_pt - indent_pt - title_w - num_w - 8.0).max(dot_w * 3.0);
        let dot_count = ((avail_dots / dot_w).floor() as usize).clamp(3, 120);
        let dots = ".".repeat(dot_count);

        let mut ppr = base_para.ppr.clone();
        ppr.indent_left_twips = Some(indent_twips);
        ppr.tabs.push(TabStop {
            kind: TabKind::Right,
            pos_twips: (col_width_pt * TWIPS_PER_PT).round() as i32,
            leader: TabLeader::None,
        });

        out.push(Paragraph {
            ppr,
            rpr_default: base_para.rpr_default.clone(),
            items: vec![
                ParaItem::Run(Run {
                    rpr: base_rpr.clone(),
                    content: RunContent::Text(format!("{} {dots} ", h.text)),
                }),
                ParaItem::Run(Run {
                    rpr: base_rpr.clone(),
                    content: RunContent::Tab,
                }),
                ParaItem::Run(Run {
                    rpr: base_rpr.clone(),
                    content: RunContent::Text(page_str),
                }),
            ],
            math_display: None,
            bookmarks: Vec::new(),
            rubies: Vec::new(),
        });
    }

    if out.is_empty() {
        out.push(base_para.clone());
    }
    out
}

/// Resolve all fields in a slice of `Block`s (`TOC` expands into multiple paragraphs; scalar fields
/// become `RunContent::Text`). Returns `(resolved_blocks, page_field_counts_per_block)`.
pub(crate) fn resolve_blocks_fields(
    doc: &Document,
    blocks: &[Block],
    col_width_pt: f64,
    ctx: &mut FieldEvalContext,
    is_header_or_footer: bool,
    fonts: &mut FontManager,
) -> (Vec<Block>, Vec<usize>) {
    let mut out = Vec::with_capacity(blocks.len());
    let mut pf_counts = Vec::with_capacity(blocks.len());
    for blk in blocks {
        match blk {
            Block::Paragraph(p) => {
                if !is_header_or_footer && let Some(hlvl) = extract_heading_level(doc, p) {
                    ctx.on_heading(hlvl);
                }
                // Check if paragraph contains a TOC field -> expand into multiple TOC lines
                let toc_match = p.items.iter().find_map(|item| {
                    if let ParaItem::Run(r) = item
                        && let RunContent::Field { instruction, .. } = &r.content
                        && let Some(range) = is_toc_field(instruction)
                    {
                        return Some((range, r.rpr.clone()));
                    }
                    None
                });
                if let Some(((min_l, max_l), rpr)) = toc_match {
                    let toc_paras =
                        build_toc_paragraphs(p, &rpr, min_l, max_l, col_width_pt, ctx, fonts);
                    for tp in toc_paras {
                        out.push(Block::Paragraph(tp));
                        pf_counts.push(0);
                    }
                    continue;
                }

                let pf_cnt = count_page_fields_in_para(p);
                let mut p_copy = p.clone();
                for item in &mut p_copy.items {
                    if let ParaItem::Run(r) = item {
                        match &mut r.content {
                            RunContent::Field {
                                instruction,
                                cached_text,
                            } => {
                                let val = evaluate_scalar_field(
                                    instruction,
                                    cached_text,
                                    ctx,
                                    is_header_or_footer,
                                );
                                r.content = RunContent::Text(val);
                            }
                            RunContent::Shape(sh) if !sh.textbox_blocks.is_empty() => {
                                sh.textbox_blocks = resolve_blocks_fields(
                                    doc,
                                    &sh.textbox_blocks,
                                    sh.width_pt.max(20.0),
                                    ctx,
                                    is_header_or_footer,
                                    fonts,
                                )
                                .0;
                            }
                            _ => {}
                        }
                    }
                }
                out.push(Block::Paragraph(p_copy));
                pf_counts.push(pf_cnt);
            }
            Block::Table(t) => {
                let mut t_copy = t.clone();
                for row in &mut t_copy.rows {
                    for cell in &mut row.cells {
                        cell.blocks = resolve_blocks_fields(
                            doc,
                            &cell.blocks,
                            col_width_pt,
                            ctx,
                            is_header_or_footer,
                            fonts,
                        )
                        .0;
                    }
                }
                out.push(Block::Table(t_copy));
                pf_counts.push(0);
            }
        }
    }
    (out, pf_counts)
}

/// Count how many `PAGE` fields appear directly in a paragraph (used in Pass 1 to record their page).
pub(crate) fn count_page_fields_in_para(p: &Paragraph) -> usize {
    p.items
        .iter()
        .filter(|item| {
            if let ParaItem::Run(r) = item
                && let RunContent::Field { instruction, .. } = &r.content
            {
                let (code, _) = tokenize_field_instr(instruction);
                return code == "PAGE";
            }
            false
        })
        .count()
}
