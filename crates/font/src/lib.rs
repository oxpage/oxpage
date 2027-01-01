//! Font discovery, OpenType metric extraction, metric-compatible fallback, ODTTF loading,
//! and Office/CJK-compatible vertical metrics model.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use fontdb::{Database, Family, Query, Style, Weight};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};
use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::{Face, GlyphId, OutlineBuilder, PlatformId, Tag};

/// Vector path operation extracted from an OpenType glyph outline in page-space points
/// (Y increasing downward).
#[derive(Debug, Clone, Copy)]
pub enum FontOutlineOp {
    MoveTo(f64, f64),
    LineTo(f64, f64),
    QuadTo(f64, f64, f64, f64),
    CubicTo(f64, f64, f64, f64, f64, f64),
    Close,
}

struct FontOutlineCollector {
    scale: f64,
    x_off: f64,
    y_base: f64,
    ops: Vec<FontOutlineOp>,
}

impl OutlineBuilder for FontOutlineCollector {
    fn move_to(&mut self, x: f32, y: f32) {
        self.ops.push(FontOutlineOp::MoveTo(
            self.x_off + f64::from(x) * self.scale,
            self.y_base - f64::from(y) * self.scale,
        ));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.ops.push(FontOutlineOp::LineTo(
            self.x_off + f64::from(x) * self.scale,
            self.y_base - f64::from(y) * self.scale,
        ));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.ops.push(FontOutlineOp::QuadTo(
            self.x_off + f64::from(x1) * self.scale,
            self.y_base - f64::from(y1) * self.scale,
            self.x_off + f64::from(x) * self.scale,
            self.y_base - f64::from(y) * self.scale,
        ));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.ops.push(FontOutlineOp::CubicTo(
            self.x_off + f64::from(x1) * self.scale,
            self.y_base - f64::from(y1) * self.scale,
            self.x_off + f64::from(x2) * self.scale,
            self.y_base - f64::from(y2) * self.scale,
            self.x_off + f64::from(x) * self.scale,
            self.y_base - f64::from(y) * self.scale,
        ));
    }
    fn close(&mut self) {
        self.ops.push(FontOutlineOp::Close);
    }
}

/// Look up a glyph ID in `face`, supporting both standard Unicode `cmap` subtables and
/// legacy Windows Symbol (`platform = Windows (3), encoding = 0`) subtables used by
/// Wingdings / Webdings / Symbol fonts (`U+F000..=U+F0FF`).
fn lookup_face_glyph_id(face: &Face<'_>, ch: char) -> Option<GlyphId> {
    if let Some(gid) = face.glyph_index(ch)
        && gid.0 != 0
    {
        return Some(gid);
    }
    let cp = ch as u32;
    if let Some(cmap) = face.tables().cmap {
        for subtable in cmap.subtables {
            if subtable.platform_id == PlatformId::Windows && subtable.encoding_id == 0 {
                if let Some(gid) = subtable.glyph_index(cp)
                    && gid.0 != 0
                {
                    return Some(gid);
                }
                if cp <= 0xFF
                    && let Some(gid) = subtable.glyph_index(0xF000 | cp)
                    && gid.0 != 0
                {
                    return Some(gid);
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct LoadedFont {
    pub family: String,
    pub data: Arc<Vec<u8>>,
    pub face_index: u32,
    pub units_per_em: u16,
    pub win_ascent: u16,
    pub win_descent: u16,
    pub hhea_ascent: i16,
    pub hhea_descent: i16,
    pub hhea_line_gap: i16,
    pub typo_ascent: i16,
    pub typo_descent: i16,
    pub typo_line_gap: i16,
    pub use_typo_metrics: bool,
    pub avg_char_width: i16,
    pub is_cjk_family: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct VerticalMetrics {
    pub ascent_pt: f64,
    pub descent_pt: f64,
    pub single_line_h_pt: f64,
}

impl LoadedFont {
    /// Compute Office/CJK-compatible single-line vertical metrics.
    pub fn vertical_metrics(&self, size_pt: f64) -> VerticalMetrics {
        let upm = f64::from(self.units_per_em).max(1.0);
        if self.use_typo_metrics && !self.is_cjk_family {
            let t_asc = (f64::from(self.typo_ascent) / upm) * size_pt;
            let t_desc = (f64::from(-self.typo_descent).max(0.0) / upm) * size_pt;
            let t_gap = (f64::from(self.typo_line_gap).max(0.0) / upm) * size_pt;
            let single_h = t_asc + t_desc + t_gap;
            // on Bahnschrift (0.000pt), Gabriola (0.007pt), Cambria Math (0.048pt):
            // full sTypoLineGap sits above the baseline (external leading).
            return VerticalMetrics {
                ascent_pt: t_asc + t_gap,
                descent_pt: t_desc,
                single_line_h_pt: single_h,
            };
        }
        let win_asc = (f64::from(self.win_ascent) / upm) * size_pt;
        let win_desc = (f64::from(self.win_descent) / upm) * size_pt;
        let hhea_total = (f64::from(self.hhea_ascent) - f64::from(self.hhea_descent)
            + f64::from(self.hhea_line_gap))
            / upm
            * size_pt;
        let raw_h = win_asc + win_desc;
        if self.is_cjk_family {
            // Empirically verified 1.30x East Asian single-line multiplier in standard East Asian office layouts
            let single_h = raw_h * 1.30;
            let half_lead = (single_h - raw_h) * 0.5;
            let asc = win_asc + half_lead;
            VerticalMetrics {
                ascent_pt: asc,
                descent_pt: single_h - asc,
                single_line_h_pt: single_h,
            }
        } else {
            let ext_lead = (hhea_total - raw_h).max(0.0);
            let single_h = raw_h + ext_lead;
            VerticalMetrics {
                ascent_pt: win_asc + ext_lead,
                descent_pt: win_desc,
                single_line_h_pt: single_h,
            }
        }
    }

    /// Average character width in pt (OS/2.xAvgCharWidth), used for Latin->CJK auto-spacing.
    pub fn avg_char_width_pt(&self, size_pt: f64) -> f64 {
        let upm = f64::from(self.units_per_em).max(1.0);
        if self.avg_char_width > 0 {
            (f64::from(self.avg_char_width) / upm) * size_pt
        } else {
            size_pt * 0.40
        }
    }

    /// Returns `true` if the loaded OpenType face defines a non-`.notdef` glyph for `ch`.
    pub fn has_glyph(&self, ch: char) -> bool {
        if self.data.is_empty() {
            return false;
        }
        Face::parse(&self.data, self.face_index)
            .ok()
            .and_then(|face| lookup_face_glyph_id(&face, ch))
            .is_some()
    }

    pub fn glyph_advance_pt(&self, ch: char, size_pt: f64) -> (u16, f64) {
        let u = ch as u32;
        let fallback_adv = if is_cjk_char(ch) {
            size_pt
        } else if matches!(u, 0x2190..=0x27FF) {
            // Arrows, Mathematical Operators (∀, ∈, ⊆, ≤, ≥, ≠), Technical & Geometric symbols
            // typically occupy ~0.85 em rather than narrow Latin 0.50 em; prevents overlap when
            // a symbol glyph is missing from the loaded fallback font set.
            size_pt * 0.85
        } else {
            size_pt * 0.5
        };
        let Ok(face) = Face::parse(&self.data, self.face_index) else {
            return (0, fallback_adv);
        };
        let Some(gid) = lookup_face_glyph_id(&face, ch) else {
            return (0, fallback_adv);
        };
        let adv_units = face.glyph_hor_advance(gid).unwrap_or(self.units_per_em / 2);
        let upm = f64::from(self.units_per_em).max(1.0);
        (gid.0, (f64::from(adv_units) / upm) * size_pt)
    }

    /// Glyph advance in points with metric-width compensation when this font substitutes
    /// for a missing requested Windows/CJK family.
    pub fn compensated_advance_pt(
        &self,
        requested_family: &str,
        ch: char,
        size_pt: f64,
    ) -> (u16, f64) {
        let (gid, adv) = self.glyph_advance_pt(ch, size_pt);
        let req = requested_family.trim().to_ascii_lowercase();
        let res = self.family.trim().to_ascii_lowercase();
        let same_group = matches!(
            (
                metric_equivalence_group(&req),
                metric_equivalence_group(&res)
            ),
            (Some(a), Some(b)) if a == b
        );
        if !req.is_empty() && req != res && !same_group {
            // Preserve authentic East Asian ASCII space advance when CJK fonts fall back
            // to narrow Latin fonts (e.g. SimSun/KaiTi/SimHei use exact 0.50 em half-width space).
            if ch == ' ' {
                if is_halfwidth_space_cjk_family(&req) {
                    return (gid, size_pt * 0.50);
                }
                if is_cjk_family_name(&req) {
                    return (gid, adv.max(size_pt * 0.333));
                }
            }
            // Proportional Japanese/CJK kana advance compensation when falling back to fixed
            // 1.00 em square-grid CJK fallback faces (e.g. Droid Sans Fallback in WASM sandbox).
            if matches!(ch as u32, 0x3040..=0x30FF) && res.contains("droid sans fallback") {
                let kana_scale = if is_proportional_jp_family(&req) {
                    0.86
                } else if is_cjk_family_name(&req) {
                    0.90
                } else {
                    1.0
                };
                return (gid, adv * kana_scale);
            }
        }
        let scale = metric_width_scale(requested_family, &self.family, is_cjk_char(ch));
        (gid, adv * scale)
    }

    /// Horizontal pair kerning adjustment in points between `prev_ch` and `ch` at `size_pt`.
    /// Prefers OpenType GPOS `kern` pair-positioning lookups (Format 1 & Format 2, matching
    /// DirectWrite/HarfBuzz on fonts such as Calibri, Arial, and Times New Roman), and
    /// falls back to the legacy TrueType `kern` table when no GPOS `kern` feature is present.
    pub fn kerning_pt(&self, prev_ch: char, ch: char, size_pt: f64) -> f64 {
        if self.data.is_empty() || size_pt <= 0.0 {
            return 0.0;
        }
        let Ok(face) = Face::parse(&self.data, self.face_index) else {
            return 0.0;
        };
        let (Some(g1), Some(g2)) = (
            lookup_face_glyph_id(&face, prev_ch),
            lookup_face_glyph_id(&face, ch),
        ) else {
            return 0.0;
        };
        let upm = f64::from(self.units_per_em).max(1.0);

        if let Some(gpos) = face.tables().gpos {
            let kern_tag = Tag::from_bytes(b"kern");
            let mut lookup_ids: Vec<u16> = Vec::new();
            let mut collect_feature = |fidx: u16| {
                if let Some(feat) = gpos.features.get(fidx)
                    && feat.tag == kern_tag
                {
                    for li in feat.lookup_indices {
                        if !lookup_ids.contains(&li) {
                            lookup_ids.push(li);
                        }
                    }
                }
            };

            // Select the default language system for `latn` (falling back to `DFLT`).
            let script = gpos
                .scripts
                .find(Tag::from_bytes(b"latn"))
                .or_else(|| gpos.scripts.find(Tag::from_bytes(b"DFLT")))
                .or_else(|| gpos.scripts.get(0));
            if let Some(sc) = script
                && let Some(lang) = sc.default_language
            {
                if let Some(req) = lang.required_feature {
                    collect_feature(req);
                }
                for fidx in lang.feature_indices {
                    collect_feature(fidx);
                }
            }
            if lookup_ids.is_empty()
                && let Some(feat) = gpos.features.find(kern_tag)
            {
                for li in feat.lookup_indices {
                    if !lookup_ids.contains(&li) {
                        lookup_ids.push(li);
                    }
                }
            }

            if !lookup_ids.is_empty() {
                let mut total_units: i32 = 0;
                for li in lookup_ids {
                    let Some(lookup) = gpos.lookups.get(li) else {
                        continue;
                    };
                    for si in 0..lookup.subtables.len() {
                        let Some(PositioningSubtable::Pair(pair)) =
                            lookup.subtables.get::<PositioningSubtable<'_>>(si)
                        else {
                            continue;
                        };
                        let matched = match pair {
                            PairAdjustment::Format1 { coverage, sets } => coverage
                                .get(g1)
                                .and_then(|idx| sets.get(idx))
                                .and_then(|ps| ps.get(g2))
                                .map(|(v1, _v2)| i32::from(v1.x_advance)),
                            PairAdjustment::Format2 {
                                coverage,
                                classes,
                                matrix,
                            } => coverage.get(g1).and_then(|_| {
                                let c1 = classes.0.get(g1);
                                let c2 = classes.1.get(g2);
                                matrix
                                    .get((c1, c2))
                                    .map(|(v1, _v2)| i32::from(v1.x_advance))
                            }),
                        };
                        if let Some(delta) = matched {
                            total_units += delta;
                            // Per OpenType GPOS spec, only the first matching subtable in a lookup applies.
                            break;
                        }
                    }
                }
                return (f64::from(total_units) / upm) * size_pt;
            }
        }

        if let Some(kern) = face.tables().kern {
            let mut total_units: i32 = 0;
            for subtable in kern.subtables {
                if subtable.horizontal
                    && !subtable.variable
                    && !subtable.has_cross_stream
                    && let Some(val) = subtable.glyphs_kerning(g1, g2)
                {
                    total_units += i32::from(val);
                }
            }
            return (f64::from(total_units) / upm) * size_pt;
        }

        0.0
    }

    /// Horizontal pair kerning adjustment in points with metric-width compensation when
    /// substituting for a missing requested family.
    pub fn compensated_kerning_pt(
        &self,
        requested_family: &str,
        prev_ch: char,
        ch: char,
        size_pt: f64,
    ) -> f64 {
        let kern = self.kerning_pt(prev_ch, ch, size_pt);
        if kern.abs() < 1e-9 {
            return 0.0;
        }
        let scale = metric_width_scale(
            requested_family,
            &self.family,
            is_cjk_char(prev_ch) || is_cjk_char(ch),
        );
        kern * scale
    }

    /// Maximum Digit Width (MDW) across ASCII digits '0'..='9' in points (OOXML SpreadsheetML §18.3.1.13).
    pub fn max_digit_width_pt(&self, size_pt: f64) -> f64 {
        let mut max_w: f64 = 0.0;
        for ch in '0'..='9' {
            let (_, w) = self.glyph_advance_pt(ch, size_pt);
            if w > max_w {
                max_w = w;
            }
        }
        if max_w > 0.0 { max_w } else { size_pt * 0.5 }
    }

    /// Measure a UTF-8 string width in points using glyph advances.
    pub fn measure_text_pt(&self, text: &str, size_pt: f64) -> f64 {
        let mut sum = 0.0;
        for ch in text.chars() {
            sum += self.glyph_advance_pt(ch, size_pt).1;
        }
        sum
    }

    /// Return the default cmap glyph ID for `ch` (`0` if unmapped).
    pub fn base_glyph_id(&self, ch: char) -> u16 {
        if self.data.is_empty() {
            return 0;
        }
        Face::parse(&self.data, self.face_index)
            .ok()
            .and_then(|face| lookup_face_glyph_id(&face, ch))
            .map(|g| g.0)
            .unwrap_or(0)
    }

    /// Extract vector outline operations for an explicit OpenType `glyph_id` (e.g. a stretchy
    /// `MATH.MathVariants` delimiter glyph) positioned at `(x_pt, y_baseline_pt)` in points.
    pub fn outline_glyph(
        &self,
        glyph_id: u16,
        size_pt: f64,
        x_pt: f64,
        y_baseline_pt: f64,
    ) -> Option<Vec<FontOutlineOp>> {
        if self.data.is_empty() || glyph_id == 0 {
            return None;
        }
        let face = Face::parse(&self.data, self.face_index).ok()?;
        let upm = f64::from(self.units_per_em).max(1.0);
        let mut col = FontOutlineCollector {
            scale: size_pt / upm,
            x_off: x_pt,
            y_base: y_baseline_pt,
            ops: Vec::new(),
        };
        face.outline_glyph(GlyphId(glyph_id), &mut col)?;
        if col.ops.is_empty() {
            None
        } else {
            Some(col.ops)
        }
    }

    /// Return the glyph's ink vertical bounds `(y_top_pt, y_bot_pt)` in downward-Y points
    /// relative to `y_baseline = 0` (`y_top_pt < 0` above baseline, `y_bot_pt > 0` below).
    pub fn glyph_vertical_bounds_pt(&self, glyph_id: u16, size_pt: f64) -> Option<(f64, f64)> {
        if self.data.is_empty() || glyph_id == 0 {
            return None;
        }
        let face = Face::parse(&self.data, self.face_index).ok()?;
        let bbox = face.glyph_bounding_box(GlyphId(glyph_id))?;
        let scale = size_pt / f64::from(self.units_per_em).max(1.0);
        Some((
            -f64::from(bbox.y_max) * scale,
            -f64::from(bbox.y_min) * scale,
        ))
    }

    pub fn math_constants(&self) -> (f64, f64, f64) {
        // Returns (axis_height_ratio, script_scale, script_script_scale)
        let Ok(face) = Face::parse(&self.data, self.face_index) else {
            return (0.29, 0.73, 0.60);
        };
        let upm = f64::from(self.units_per_em).max(1.0);
        if let Some(math) = face.tables().math
            && let Some(c) = math.constants
        {
            let axis = f64::from(c.axis_height().value) / upm;
            let s1 = f64::from(c.script_percent_scale_down()) / 100.0;
            let s2 = f64::from(c.script_script_percent_scale_down()) / 100.0;
            return (axis, s1, s2);
        }
        (0.29, 0.73, 0.60)
    }
}

pub fn is_cjk_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
    )
}

pub fn is_cjk_family_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "simsun",
        "nsimsun",
        "宋体",
        "新宋体",
        "simhei",
        "黑体",
        "kaiti",
        "楷体",
        "fangsong",
        "仿宋",
        "yahei",
        "微软雅黑",
        "dengxian",
        "等线",
        "noto serif cjk",
        "noto sans cjk",
        "noto serif sc",
        "noto sans sc",
        "noto serif jp",
        "noto sans jp",
        "source han",
        "pingfang",
        "songti",
        "heiti",
        "wenquanyi",
        "ar pl uming",
        "ar pl ukai",
        "ms gothic",
        "ms pgothic",
        "meiryo",
        "yu gothic",
        "ms mincho",
        "ms pmincho",
        "yu mincho",
        "hiragino",
        "ipagothic",
        "ipapgothic",
        "ipamincho",
        "ipapmincho",
        "malgun",
        "batang",
        "gulim",
        "mingliu",
        "ゴシック",
        "明朝",
        "メイリオ",
        "droid sans fallback",
    ]
    .iter()
    .any(|k| low.contains(k))
}

fn is_halfwidth_space_cjk_family(low: &str) -> bool {
    [
        "simsun",
        "nsimsun",
        "宋体",
        "新宋体",
        "simhei",
        "黑体",
        "kaiti",
        "stkaiti",
        "楷体",
        "fangsong",
        "stfangsong",
        "仿宋",
        "ms gothic",
        "ｍｓ ゴシック",
        "ms mincho",
        "ｍｓ 明朝",
        "ipagothic",
        "ipamincho",
    ]
    .iter()
    .any(|k| low.contains(k))
}

fn is_proportional_jp_family(low: &str) -> bool {
    [
        "ms pgothic",
        "ｍｓ ｐゴシック",
        "ms pmincho",
        "ｍｓ ｐ明朝",
        "meiryo",
        "メイリオ",
        "yu gothic",
        "游ゴシック",
        "yu mincho",
        "游明朝",
        "hiragino",
        "ipapgothic",
        "ipapmincho",
    ]
    .iter()
    .any(|k| low.contains(k))
}

/// Metric-compatible open-source font fallback aliases for Linux / Docker / WASM zero-drift rendering.
pub fn canonical_aliases(name: &str) -> Vec<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "calibri" => vec!["Calibri", "Carlito", "Liberation Sans", "DejaVu Sans"],
        "cambria" => vec!["Cambria", "Caladea", "Liberation Serif", "DejaVu Serif"],
        "cambria math" => vec!["Cambria Math", "STIX Two Math", "Cambria", "Caladea"],
        "times new roman" => vec!["Times New Roman", "Liberation Serif", "DejaVu Serif"],
        "arial" => vec!["Arial", "Liberation Sans", "DejaVu Sans"],
        "consolas" | "courier new" => {
            vec![
                "Consolas",
                "Courier New",
                "Liberation Mono",
                "DejaVu Sans Mono",
            ]
        }
        "宋体" | "simsun" => vec![
            "SimSun",
            "NSimSun",
            "Noto Serif CJK SC",
            "Source Han Serif SC",
            "AR PL UMing CN",
            "IPAPMincho",
            "IPAMincho",
        ],
        "新宋体" | "nsimsun" => vec![
            "NSimSun",
            "SimSun",
            "Noto Serif CJK SC",
            "Source Han Serif SC",
            "AR PL UMing CN",
            "IPAPMincho",
            "IPAMincho",
        ],
        "黑体" | "simhei" | "方正黑体简体" | "方正黑体_gbk" | "fzhtjw--gb1-0" | "华文黑体"
        | "stxihei" | "stheiti" | "思源黑体" => vec![
            "SimHei",
            "Noto Sans CJK SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
            "IPAPGothic",
        ],
        "微软雅黑" | "microsoft yahei" => vec![
            "Microsoft YaHei",
            "SimHei",
            "Noto Sans CJK SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
            "IPAPGothic",
        ],
        "等线" | "dengxian" => vec![
            "DengXian",
            "Microsoft YaHei",
            "Noto Sans CJK SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
            "IPAPGothic",
            "SimSun",
        ],
        "楷体" | "kaiti" | "楷体_gb2312" | "kaiti_gb2312" | "方正楷体简体" | "方正楷体_gbk"
        | "fzktjw--gb1-0" | "华文楷体" | "stkaiti" => vec![
            "KaiTi",
            "STKaiti",
            "AR PL UKai CN",
            "Noto Serif CJK SC",
            "SimSun",
            "IPAPMincho",
            "IPAMincho",
        ],
        "仿宋" | "fangsong" | "仿宋_gb2312" | "fangsong_gb2312" | "方正仿宋简体"
        | "方正仿宋_gbk" | "fzfsjw--gb1-0" | "华文仿宋" | "stfangsong" => {
            vec![
                "FangSong",
                "STFangsong",
                "Noto Serif CJK SC",
                "SimSun",
                "IPAPMincho",
                "IPAMincho",
            ]
        }
        "方正小标宋简体"
        | "方正小标宋_gbk"
        | "fzxbsjw--gb1-0"
        | "fzxbsk--gbk1-0"
        | "华文中宋"
        | "stzhongsong"
        | "华文宋体"
        | "stsong"
        | "思源宋体" => vec![
            "FZXiaoBiaoSong-B05S",
            "STZhongsong",
            "Noto Serif CJK SC",
            "Source Han Serif SC",
            "SimSun",
            "AR PL UMing CN",
            "IPAPMincho",
        ],
        "ms gothic" | "ｍｓ ゴシック" => vec![
            "MS Gothic",
            "Noto Sans CJK JP",
            "Source Han Sans JP",
            "IPAGothic",
            "IPAPGothic",
        ],
        "ms pgothic" | "ｍｓ ｐゴシック" => vec![
            "MS PGothic",
            "MS Gothic",
            "Noto Sans CJK JP",
            "Source Han Sans JP",
            "IPAPGothic",
            "IPAGothic",
        ],
        "meiryo" | "メイリオ" => vec![
            "Meiryo",
            "Noto Sans CJK JP",
            "Source Han Sans JP",
            "IPAPGothic",
            "IPAGothic",
        ],
        "yu gothic" | "游ゴシック" => vec![
            "Yu Gothic",
            "Noto Sans CJK JP",
            "Source Han Sans JP",
            "IPAPGothic",
            "IPAGothic",
        ],
        "yu gothic ui" => vec![
            "Yu Gothic UI",
            "Yu Gothic",
            "Noto Sans CJK JP",
            "Source Han Sans JP",
            "IPAPGothic",
            "IPAGothic",
        ],
        "ms mincho" | "ｍｓ 明朝" => vec![
            "MS Mincho",
            "Yu Gothic UI",
            "Yu Gothic",
            "Noto Serif CJK JP",
            "Source Han Serif JP",
            "IPAMincho",
            "IPAPMincho",
        ],
        "ms pmincho" | "ｍｓ ｐ明朝" => vec![
            "MS PMincho",
            "MS Mincho",
            "Yu Gothic UI",
            "Yu Gothic",
            "Noto Serif CJK JP",
            "Source Han Serif JP",
            "IPAPMincho",
            "IPAMincho",
        ],
        "yu mincho" | "游明朝" => vec![
            "Yu Mincho",
            "Yu Gothic UI",
            "Noto Serif CJK JP",
            "Source Han Serif JP",
            "IPAPMincho",
            "IPAMincho",
        ],
        "hiragino mincho pron" => vec![
            "Hiragino Mincho ProN",
            "Yu Gothic UI Light",
            "Yu Gothic Light",
            "Yu Gothic UI",
            "Noto Serif CJK JP",
            "Source Han Serif JP",
            "IPAPMincho",
            "IPAMincho",
        ],
        "wingdings" | "wingdings 2" | "wingdings 3" => {
            vec!["Wingdings", "Noto Sans Symbols 2", "DejaVu Sans"]
        }
        "webdings" => vec![
            "Webdings",
            "Wingdings",
            "Noto Sans Symbols 2",
            "DejaVu Sans",
        ],
        "symbol" => vec!["Wingdings", "Noto Sans Symbols 2", "DejaVu Sans"],
        _ => vec![],
    }
}

/// Canonical metric-equivalence group key.
/// Families sharing the same key have 1:1 advance metrics (zero drift, scale = 1.0).
fn metric_equivalence_group(normalized: &str) -> Option<&'static str> {
    match normalized {
        "calibri" | "carlito" => Some("calibri"),
        "cambria" | "caladea" => Some("cambria"),
        "cambria math" | "stix two math" => Some("cambria_math"),
        "times new roman" | "liberation serif" => Some("times"),
        "arial" | "liberation sans" => Some("arial"),
        "courier new" | "liberation mono" => Some("courier"),
        "simsun"
        | "nsimsun"
        | "宋体"
        | "新宋体"
        | "方正小标宋简体"
        | "方正小标宋_gbk"
        | "fzxbsjw--gb1-0"
        | "fzxbsk--gbk1-0"
        | "华文中宋"
        | "stzhongsong"
        | "华文宋体"
        | "stsong"
        | "思源宋体" => Some("simsun"),
        "simhei" | "黑体" | "方正黑体简体" | "方正黑体_gbk" | "fzhtjw--gb1-0" | "华文黑体"
        | "stxihei" | "stheiti" | "思源黑体" => Some("simhei"),
        "microsoft yahei" | "微软雅黑" => Some("yahei"),
        "dengxian" | "等线" => Some("dengxian"),
        "kaiti" | "stkaiti" | "楷体" | "楷体_gb2312" | "kaiti_gb2312" | "方正楷体简体"
        | "方正楷体_gbk" | "fzktjw--gb1-0" | "华文楷体" => Some("kaiti"),
        "fangsong" | "stfangsong" | "仿宋" | "仿宋_gb2312" | "fangsong_gb2312" | "方正仿宋简体"
        | "方正仿宋_gbk" | "fzfsjw--gb1-0" | "华文仿宋" => Some("fangsong"),
        "ms gothic" | "ms pgothic" | "ｍｓ ゴシック" | "ｍｓ ｐゴシック" => {
            Some("msgothic")
        }
        "ms mincho" | "ms pmincho" | "ｍｓ 明朝" | "ｍｓ ｐ明朝" => Some("msmincho"),
        "yu gothic" | "yu gothic ui" | "游ゴシック" => Some("yugothic"),
        "yu mincho" | "游明朝" => Some("yumincho"),
        _ => None,
    }
}

/// Documented average Latin advance width (as a fraction of `units_per_em`) for common Windows,
/// CJK, and Linux open-source font families. Used to compute horizontal advance compensation
/// when a non-metric-identical fallback substitutes for a missing family.
///
/// Sources: OpenType `OS/2.xAvgCharWidth / unitsPerEm` and empirical English prose averages:
/// - `Calibri` / `Carlito`: 0.465 em
/// - `Cambria` / `Caladea`: 0.483 em
/// - `Times New Roman` / `Liberation Serif`: 0.440 em
/// - `Arial` / `Liberation Sans`: 0.518 em
/// - `DejaVu Sans`: 0.580 em (~12% wider than Arial, ~25% wider than Calibri)
/// - `DejaVu Serif`: 0.560 em (~27% wider than Times New Roman, ~16% wider than Cambria)
/// - `Consolas`: 0.550 em (narrow monospace)
/// - `Courier New` / `Liberation Mono` / `DejaVu Sans Mono`: 0.600 em (standard 600-unit monospace)
/// - CJK Latin half-width (`SimSun`, `SimHei`, `MS Gothic`, `MS Mincho`, `IPAGothic`, `IPAMincho`): 0.500 em
/// - CJK proportional Latin (`DengXian` 0.480, `Microsoft YaHei` 0.500, `Noto Serif CJK` 0.500,
///   `Noto Sans CJK` / `Source Han Sans` 0.520, `WenQuanYi Micro Hei` 0.540)
fn documented_avg_latin_advance_em(normalized: &str) -> Option<f64> {
    if let Some(group) = metric_equivalence_group(normalized) {
        return Some(match group {
            "calibri" => 0.465,
            "cambria" | "cambria_math" => 0.483,
            "times" => 0.440,
            "arial" => 0.518,
            "courier" => 0.600,
            "dengxian" => 0.480,
            "yugothic" | "yumincho" => 0.510,
            // simsun, simhei, yahei, kaiti, fangsong, msgothic, msmincho
            _ => 0.500,
        });
    }
    match normalized {
        "consolas" => Some(0.550),
        "dejavu sans" => Some(0.580),
        "dejavu serif" => Some(0.560),
        "dejavu sans mono" => Some(0.600),
        "meiryo" | "メイリオ" | "hiragino mincho pron" => Some(0.510),
        s if s.contains("noto sans cjk")
            || s.contains("source han sans")
            || s == "noto sans sc" =>
        {
            Some(0.520)
        }
        s if s.contains("noto serif cjk")
            || s.contains("source han serif")
            || s == "noto serif sc" =>
        {
            Some(0.500)
        }
        s if s.contains("wenquanyi") => Some(0.540),
        s if s.contains("ar pl uming")
            || s.contains("ar pl ukai")
            || s.contains("ipagothic")
            || s.contains("ipamincho") =>
        {
            Some(0.500)
        }
        s if s.contains("droid sans") => Some(0.520),
        s if s.contains("ubuntu sans") || s == "ubuntu" => Some(0.525),
        s if s.contains("noto sans") => Some(0.525),
        s if s.contains("noto serif") => Some(0.510),
        _ => None,
    }
}

/// Compute horizontal advance-width compensation scale when `resolved_family` substitutes
/// for `requested_family`.
///
/// Returns `1.0` when:
/// - `requested_family` and `resolved_family` match (case-insensitive),
/// - both belong to the same exact metric-equivalent group (`Calibri`/`Carlito`,
///   `Cambria`/`Caladea`, `Times New Roman`/`Liberation Serif`, `Arial`/`Liberation Sans`,
///   `Courier New`/`Liberation Mono`, `Cambria Math`/`STIX Two Math`, etc.),
/// - `is_cjk` is `true` and both families are full-width CJK square-em families, or
/// - either family has no documented reference metric.
///
/// Otherwise returns `requested_avg / resolved_avg`, clamped to `[0.75, 1.25]`.
pub fn metric_width_scale(requested_family: &str, resolved_family: &str, is_cjk: bool) -> f64 {
    let req = requested_family.trim().to_ascii_lowercase();
    let res = resolved_family.trim().to_ascii_lowercase();
    if req.is_empty() || res.is_empty() || req == res {
        return 1.0;
    }
    if let (Some(g_req), Some(g_res)) = (
        metric_equivalence_group(&req),
        metric_equivalence_group(&res),
    ) && g_req == g_res
    {
        return 1.0;
    }
    if req == "wingdings 2" && res == "wingdings" {
        // Wingdings 2 arrows/symbols average ~0.89 em vs Wingdings ~1.06 em.
        return 0.84;
    }
    if is_cjk {
        // Standard CJK ideographs occupy a uniform 1.0 em square across CJK families
        // (SimSun, SimHei, YaHei, DengXian, Noto CJK, Source Han, WenQuanYi, IPA, etc.).
        if is_cjk_family_name(&res) {
            return 1.0;
        }
    }
    match (
        documented_avg_latin_advance_em(&req),
        documented_avg_latin_advance_em(&res),
    ) {
        (Some(req_avg), Some(res_avg)) if res_avg > 0.0 => (req_avg / res_avg).clamp(0.75, 1.25),
        _ => 1.0,
    }
}

/// De-obfuscate an OOXML embedded `.odttf` font payload per ECMA-376 Part 2 §14.2.1.
///
/// Parses the 16-byte GUID hex string (ignoring `{`, `}`, `-`, and ASCII whitespace),
/// reverses the 16-byte key, and XORs the first 32 bytes of `data` with the reversed
/// key repeated twice. Returns `None` if `guid` does not contain exactly 32 hex digits
/// or if `data.len() < 32`.
pub fn deobfuscate_odttf(guid: &str, data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 32 {
        return None;
    }
    let mut hex_nibbles = [0u8; 32];
    let mut count = 0usize;
    for b in guid.bytes() {
        match b {
            b'{' | b'}' | b'-' | b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'0'..=b'9' => {
                if count >= 32 {
                    return None;
                }
                hex_nibbles[count] = b - b'0';
                count += 1;
            }
            b'a'..=b'f' => {
                if count >= 32 {
                    return None;
                }
                hex_nibbles[count] = b - b'a' + 10;
                count += 1;
            }
            b'A'..=b'F' => {
                if count >= 32 {
                    return None;
                }
                hex_nibbles[count] = b - b'A' + 10;
                count += 1;
            }
            _ => return None,
        }
    }
    if count != 32 {
        return None;
    }

    let mut key = [0u8; 16];
    for i in 0..16 {
        key[i] = (hex_nibbles[i * 2] << 4) | hex_nibbles[i * 2 + 1];
    }
    key.reverse();

    let mut out = data.to_vec();
    for (i, byte) in out.iter_mut().take(32).enumerate() {
        *byte ^= key[i % 16];
    }
    Some(out)
}

fn script_fallback_candidates(ch: char) -> &'static [&'static str] {
    let u = ch as u32;
    if matches!(u, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF65..=0xFF9F) {
        // Japanese Hiragana / Katakana (including middle dot U+30FB)
        &[
            "MS PGothic",
            "MS Gothic",
            "Yu Gothic",
            "Meiryo",
            "Noto Sans CJK JP",
            "Noto Serif CJK JP",
            "IPAPGothic",
            "IPAGothic",
            "IPAMincho",
            "SimSun",
            "Noto Sans CJK SC",
            "Droid Sans Fallback",
        ]
    } else if matches!(u, 0xF000..=0xF0FF) {
        // Legacy Windows Symbol / Wingdings PUA bullets & arrows
        &[
            "Wingdings",
            "Symbol",
            "Webdings",
            "Noto Sans Symbols 2",
            "DejaVu Sans",
        ]
    } else if matches!(u, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F) {
        // Korean Hangul
        &[
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "Noto Serif CJK KR",
            "Batang",
            "Gulim",
            "Droid Sans Fallback",
        ]
    } else if is_cjk_char(ch) {
        // CJK Unified Ideographs & Fullwidth Punctuation
        &[
            "SimSun",
            "NSimSun",
            "Microsoft YaHei",
            "SimHei",
            "DengXian",
            "Noto Serif CJK SC",
            "Noto Sans CJK SC",
            "Noto Serif SC",
            "Noto Sans SC",
            "Source Han Serif SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
            "AR PL UMing CN",
            "Droid Sans Fallback",
            "DejaVu Sans",
        ]
    } else if matches!(
        u,
        0x0590..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
    ) {
        // Hebrew & Arabic
        &[
            "Arial",
            "Times New Roman",
            "Tahoma",
            "Segoe UI",
            "Noto Sans Arabic",
            "Noto Naskh Arabic",
            "Noto Sans Hebrew",
            "DejaVu Sans",
            "Liberation Sans",
        ]
    } else if matches!(u, 0x0900..=0x0E7F) {
        // Indic & Thai
        &[
            "Nirmala UI",
            "Leelawadee UI",
            "Noto Sans Devanagari",
            "Noto Sans Thai",
            "DejaVu Sans",
            "Droid Sans Fallback",
        ]
    } else if matches!(u, 0x2190..=0x2BFF | 0x1D400..=0x1D7FF | 0x1F000..=0x1FAFF) {
        // Math operators, geometric symbols, dingbats, emoji
        &[
            "Cambria Math",
            "STIX Two Math",
            "Segoe UI Symbol",
            "Noto Sans Symbols 2",
            "Noto Sans Symbols",
            "Noto Sans Math",
            "Wingdings",
            "DejaVu Sans",
            "Liberation Sans",
        ]
    } else {
        // Latin, Greek, Cyrillic, general Unicode
        &[
            "Times New Roman",
            "Arial",
            "Calibri",
            "Carlito",
            "Caladea",
            "Liberation Serif",
            "Liberation Sans",
            "DejaVu Serif",
            "DejaVu Sans",
            "Noto Sans",
            "Droid Sans Fallback",
        ]
    }
}

pub struct FontManager {
    db: Database,
    cache: HashMap<(String, bool, bool, bool), Arc<LoadedFont>>,
    char_cache: HashMap<(String, bool, bool, char), Arc<LoadedFont>>,
    face_cache: HashMap<fontdb::ID, Arc<LoadedFont>>,
}

impl FontManager {
    pub fn new() -> Self {
        let mut db = Database::new();
        db.load_system_fonts();
        Self {
            db,
            cache: HashMap::new(),
            char_cache: HashMap::new(),
            face_cache: HashMap::new(),
        }
    }

    /// Create an empty `FontManager` with zero system font scanning (for WASM or on-demand loading).
    pub fn new_empty() -> Self {
        Self {
            db: Database::new(),
            cache: HashMap::new(),
            char_cache: HashMap::new(),
            face_cache: HashMap::new(),
        }
    }

    /// Number of loaded font faces in the internal font database.
    pub fn face_count(&self) -> usize {
        self.db.len()
    }

    fn invalidate_caches(&mut self) {
        self.cache.clear();
        self.char_cache.clear();
        self.face_cache.clear();
    }

    pub fn load_font_dir(&mut self, dir: &Path) {
        if dir.exists() {
            self.db.load_fonts_dir(dir);
            self.invalidate_caches();
        }
    }

    pub fn load_font_bytes(&mut self, bytes: Vec<u8>) {
        self.db.load_font_data(bytes);
        self.invalidate_caches();
    }

    /// De-obfuscate an OOXML embedded `.odttf` payload and load it into the in-memory font database.
    /// Returns `true` if de-obfuscation succeeded and the bytes parsed as a valid OpenType/TrueType face.
    pub fn load_embedded_odttf(&mut self, guid: &str, data: &[u8]) -> bool {
        let Some(deobf) = deobfuscate_odttf(guid, data) else {
            return false;
        };
        if Face::parse(&deobf, 0).is_err() {
            return false;
        }
        self.load_font_bytes(deobf);
        true
    }

    /// Load additional custom fonts from the `CUSTOM_FONTS_DIR` environment variable if set.
    /// Supports a single directory/file path or OS-delimited multiple paths.
    pub fn load_custom_fonts_from_env(&mut self) {
        let Some(raw) = std::env::var_os("CUSTOM_FONTS_DIR") else {
            return;
        };
        if raw.is_empty() {
            return;
        }
        let mut loaded_any = false;
        for path in std::env::split_paths(&raw) {
            if path.is_dir() {
                self.db.load_fonts_dir(&path);
                loaded_any = true;
            } else if path.is_file()
                && let Ok(bytes) = std::fs::read(&path)
            {
                self.db.load_font_data(bytes);
                loaded_any = true;
            }
        }
        if loaded_any {
            self.invalidate_caches();
        }
    }

    pub fn resolve(
        &mut self,
        requested: &str,
        bold: bool,
        italic: bool,
        prefer_cjk: bool,
    ) -> Arc<LoadedFont> {
        let key = (requested.to_string(), bold, italic, prefer_cjk);
        if let Some(hit) = self.cache.get(&key) {
            return Arc::clone(hit);
        }

        let mut candidates: Vec<String> = vec![requested.to_string()];
        for a in canonical_aliases(requested) {
            candidates.push(a.to_string());
        }
        if prefer_cjk {
            candidates.extend(
                [
                    "SimSun",
                    "Microsoft YaHei",
                    "Noto Serif CJK SC",
                    "Noto Sans CJK SC",
                    "Source Han Serif SC",
                    "WenQuanYi Micro Hei",
                    "DejaVu Sans",
                ]
                .into_iter()
                .map(String::from),
            );
        } else {
            candidates.extend(
                [
                    "Times New Roman",
                    "Calibri",
                    "Carlito",
                    "Caladea",
                    "Arial",
                    "Liberation Serif",
                    "Liberation Sans",
                    "DejaVu Sans",
                ]
                .into_iter()
                .map(String::from),
            );
        }

        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let style = if italic { Style::Italic } else { Style::Normal };

        for cand in &candidates {
            let query = Query {
                families: &[Family::Name(cand)],
                weight,
                style,
                ..Query::default()
            };
            if let Some(id) = self.db.query(&query)
                && let Some(arc) = self.get_or_load_by_id(id, cand)
            {
                self.cache.insert(key, Arc::clone(&arc));
                return arc;
            }
        }

        // Last resort: first available face in DB, or synthetic fallback metrics
        let first_id = self.db.faces().next().map(|face_info| face_info.id);
        if let Some(id) = first_id
            && let Some(arc) = self.get_or_load_by_id(id, requested)
        {
            self.cache.insert(key, Arc::clone(&arc));
            return arc;
        }

        let synth = Arc::new(LoadedFont {
            family: requested.to_string(),
            data: Arc::new(Vec::new()),
            face_index: 0,
            units_per_em: 256,
            win_ascent: 220,
            win_descent: 36,
            hhea_ascent: 220,
            hhea_descent: -36,
            hhea_line_gap: 36,
            typo_ascent: 220,
            typo_descent: -36,
            typo_line_gap: 36,
            use_typo_metrics: false,
            avg_char_width: 102,
            is_cjk_family: prefer_cjk || is_cjk_family_name(requested),
        });
        self.cache.insert(key, Arc::clone(&synth));
        synth
    }

    /// Resolve a font covering `ch`, implementing character-level glyph coverage fallback.
    ///
    /// Tries the requested family, its metric-compatible aliases, a script-specific fallback
    /// chain, and finally any loaded face in the font database until a face defines a
    /// non-`.notdef` glyph for `ch`. Falls back to the primary resolved font if no loaded face
    /// covers `ch`.
    pub fn resolve_for_char(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        ch: char,
    ) -> Arc<LoadedFont> {
        let prefer_cjk = is_cjk_char(ch) || is_cjk_family_name(family);
        let primary = self.resolve(family, bold, italic, prefer_cjk);
        if ch.is_control() || primary.has_glyph(ch) {
            return primary;
        }

        let char_key = (family.to_string(), bold, italic, ch);
        if let Some(hit) = self.char_cache.get(&char_key) {
            return Arc::clone(hit);
        }

        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let style = if italic { Style::Italic } else { Style::Normal };

        let mut seen_ids: HashSet<fontdb::ID> = HashSet::new();
        let mut candidates: Vec<&str> = Vec::new();
        candidates.push(family);
        candidates.extend(canonical_aliases(family));
        candidates.extend(script_fallback_candidates(ch));

        // Phase 1: named candidates (requested -> canonical aliases -> script fallbacks)
        for cand in candidates {
            for (w, s) in [(weight, style), (Weight::NORMAL, Style::Normal)] {
                let query = Query {
                    families: &[Family::Name(cand)],
                    weight: w,
                    style: s,
                    ..Query::default()
                };
                if let Some(id) = self.db.query(&query) {
                    if !seen_ids.insert(id) {
                        continue;
                    }
                    if self.face_covers_char(id, ch)
                        && let Some(arc) = self.get_or_load_by_id(id, cand)
                    {
                        self.char_cache.insert(char_key, Arc::clone(&arc));
                        return arc;
                    }
                }
            }
        }

        // Phase 2: scan all loaded faces (matching weight/style first, then any face)
        // Checking glyph coverage inside `with_face_data` avoids copying bytes for non-matching faces.
        let mut styled_ids: Vec<fontdb::ID> = Vec::new();
        let mut other_ids: Vec<fontdb::ID> = Vec::new();
        for face_info in self.db.faces() {
            if seen_ids.contains(&face_info.id) {
                continue;
            }
            if face_info.weight == weight && face_info.style == style {
                styled_ids.push(face_info.id);
            } else {
                other_ids.push(face_info.id);
            }
        }

        for id in styled_ids.into_iter().chain(other_ids) {
            if self.face_covers_char(id, ch)
                && let Some(arc) = self.get_or_load_by_id(id, family)
            {
                self.char_cache.insert(char_key, Arc::clone(&arc));
                return arc;
            }
        }

        self.char_cache.insert(char_key, Arc::clone(&primary));
        primary
    }

    fn face_covers_char(&self, id: fontdb::ID, ch: char) -> bool {
        if let Some(cached) = self.face_cache.get(&id) {
            return cached.has_glyph(ch);
        }
        let mut covered = false;
        self.db.with_face_data(id, |data, face_index| {
            if let Ok(face) = Face::parse(data, face_index) {
                covered = lookup_face_glyph_id(&face, ch).is_some();
            }
        });
        covered
    }

    fn get_or_load_by_id(&mut self, id: fontdb::ID, matched_name: &str) -> Option<Arc<LoadedFont>> {
        if let Some(hit) = self.face_cache.get(&id) {
            return Some(Arc::clone(hit));
        }
        let loaded = self.load_by_id(id, matched_name)?;
        let arc = Arc::new(loaded);
        self.face_cache.insert(id, Arc::clone(&arc));
        Some(arc)
    }

    fn load_by_id(&self, id: fontdb::ID, matched_name: &str) -> Option<LoadedFont> {
        let mut out: Option<LoadedFont> = None;
        self.db.with_face_data(id, |data, face_index| {
            if let Ok(face) = Face::parse(data, face_index) {
                let upm = face.units_per_em();
                // Read OpenType OS/2 raw fields per ISO/IEC 14496-22:
                // offset 2..4 = xAvgCharWidth (int16 BE), offset 62..64 = fsSelection (uint16 BE, bit 7 = USE_TYPO_METRICS)
                let (raw_use_typo, raw_x_avg) = face
                    .raw_face()
                    .table(ttf_parser::Tag::from_bytes(b"OS/2"))
                    .map(|b| {
                        let x_avg = if b.len() >= 4 {
                            i16::from_be_bytes([b[2], b[3]])
                        } else {
                            (upm as i16) / 2
                        };
                        let fs_sel = if b.len() >= 64 {
                            u16::from_be_bytes([b[62], b[63]])
                        } else {
                            0
                        };
                        ((fs_sel & 0x0080) != 0, x_avg)
                    })
                    .unwrap_or((false, (upm as i16) / 2));

                let (win_asc, win_desc, typo_asc, typo_desc, typo_gap, use_typo, x_avg) = face
                    .tables()
                    .os2
                    .map(|o| {
                        (
                            o.windows_ascender().max(0) as u16,
                            (-o.windows_descender()).max(0) as u16,
                            o.typographic_ascender(),
                            o.typographic_descender(),
                            o.typographic_line_gap(),
                            raw_use_typo,
                            raw_x_avg,
                        )
                    })
                    .unwrap_or((
                        face.ascender().max(0) as u16,
                        (-face.descender()).max(0) as u16,
                        face.ascender(),
                        face.descender(),
                        face.line_gap(),
                        false,
                        (upm as i16) / 2,
                    ));
                let fam = self
                    .db
                    .face(id)
                    .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
                    .unwrap_or_else(|| matched_name.to_string());
                out = Some(LoadedFont {
                    is_cjk_family: is_cjk_family_name(&fam) || is_cjk_family_name(matched_name),
                    family: fam,
                    data: Arc::new(data.to_vec()),
                    face_index,
                    units_per_em: upm,
                    win_ascent: win_asc,
                    win_descent: win_desc,
                    hhea_ascent: face.ascender(),
                    hhea_descent: face.descender(),
                    hhea_line_gap: face.line_gap(),
                    typo_ascent: typo_asc,
                    typo_descent: typo_desc,
                    typo_line_gap: typo_gap,
                    use_typo_metrics: use_typo,
                    avg_char_width: x_avg,
                });
            }
        });
        out
    }
}

impl Default for FontManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Thread-safe shared wrapper around [`FontManager`] for zero-duplication multi-threaded
/// server usage (e.g., `doc-engine`). Uses a read-lock fast path for cache hits.
#[derive(Clone)]
pub struct SharedFontManager {
    inner: Arc<RwLock<FontManager>>,
}

impl SharedFontManager {
    pub fn new(manager: FontManager) -> Self {
        Self {
            inner: Arc::new(RwLock::new(manager)),
        }
    }

    pub fn system() -> Self {
        let mut manager = FontManager::new();
        manager.load_custom_fonts_from_env();
        Self::new(manager)
    }

    pub fn empty() -> Self {
        Self::new(FontManager::new_empty())
    }

    pub fn with_read<R>(&self, f: impl FnOnce(&FontManager) -> R) -> R {
        let guard = match self.inner.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&guard)
    }

    pub fn with_write<R>(&self, f: impl FnOnce(&mut FontManager) -> R) -> R {
        let mut guard = match self.inner.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&mut guard)
    }

    pub fn load_font_dir(&self, dir: &Path) {
        self.with_write(|fm| fm.load_font_dir(dir));
    }

    pub fn load_font_bytes(&self, bytes: Vec<u8>) {
        self.with_write(|fm| fm.load_font_bytes(bytes));
    }

    pub fn load_embedded_odttf(&self, guid: &str, data: &[u8]) -> bool {
        self.with_write(|fm| fm.load_embedded_odttf(guid, data))
    }

    pub fn load_custom_fonts_from_env(&self) {
        self.with_write(FontManager::load_custom_fonts_from_env);
    }

    pub fn face_count(&self) -> usize {
        self.with_read(FontManager::face_count)
    }

    pub fn resolve(
        &self,
        requested: &str,
        bold: bool,
        italic: bool,
        prefer_cjk: bool,
    ) -> Arc<LoadedFont> {
        let key = (requested.to_string(), bold, italic, prefer_cjk);
        if let Some(hit) = self.with_read(|fm| fm.cache.get(&key).cloned()) {
            return hit;
        }
        self.with_write(|fm| fm.resolve(requested, bold, italic, prefer_cjk))
    }

    pub fn resolve_for_char(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
        ch: char,
    ) -> Arc<LoadedFont> {
        let prefer_cjk = is_cjk_char(ch) || is_cjk_family_name(family);
        let primary_key = (family.to_string(), bold, italic, prefer_cjk);
        let char_key = (family.to_string(), bold, italic, ch);
        if let Some(hit) = self.with_read(|fm| {
            if let Some(primary) = fm.cache.get(&primary_key)
                && (ch.is_control() || primary.has_glyph(ch))
            {
                return Some(Arc::clone(primary));
            }
            fm.char_cache.get(&char_key).cloned()
        }) {
            return hit;
        }
        self.with_write(|fm| fm.resolve_for_char(family, bold, italic, ch))
    }
}

impl Default for SharedFontManager {
    fn default() -> Self {
        Self::system()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn canonical_aliases_cover_all_windows_and_cjk_families() {
        assert_eq!(
            canonical_aliases("Calibri"),
            vec!["Calibri", "Carlito", "Liberation Sans", "DejaVu Sans"]
        );
        assert_eq!(
            canonical_aliases("Cambria"),
            vec!["Cambria", "Caladea", "Liberation Serif", "DejaVu Serif"]
        );
        assert_eq!(
            canonical_aliases("Cambria Math"),
            vec!["Cambria Math", "STIX Two Math", "Cambria", "Caladea"]
        );
        assert_eq!(
            canonical_aliases("Times New Roman"),
            vec!["Times New Roman", "Liberation Serif", "DejaVu Serif"]
        );
        assert_eq!(
            canonical_aliases("Arial"),
            vec!["Arial", "Liberation Sans", "DejaVu Sans"]
        );
        assert_eq!(
            canonical_aliases("Consolas"),
            vec![
                "Consolas",
                "Courier New",
                "Liberation Mono",
                "DejaVu Sans Mono"
            ]
        );
        assert_eq!(
            canonical_aliases("Courier New"),
            vec![
                "Consolas",
                "Courier New",
                "Liberation Mono",
                "DejaVu Sans Mono"
            ]
        );

        for name in ["SimSun", "宋体", "NSimSun", "新宋体"] {
            let a = canonical_aliases(name);
            assert!(a.contains(&"Noto Serif CJK SC"), "{name}: {a:?}");
            assert!(a.contains(&"Source Han Serif SC"), "{name}: {a:?}");
            assert!(a.contains(&"AR PL UMing CN"), "{name}: {a:?}");
        }

        for name in [
            "SimHei",
            "黑体",
            "Microsoft YaHei",
            "微软雅黑",
            "DengXian",
            "等线",
        ] {
            let a = canonical_aliases(name);
            assert!(a.contains(&"Noto Sans CJK SC"), "{name}: {a:?}");
            assert!(a.contains(&"Source Han Sans SC"), "{name}: {a:?}");
            assert!(a.contains(&"WenQuanYi Micro Hei"), "{name}: {a:?}");
        }

        for name in [
            "MS Gothic",
            "MS PGothic",
            "Meiryo",
            "Yu Gothic",
            "Yu Gothic UI",
        ] {
            let a = canonical_aliases(name);
            assert!(a.contains(&"Noto Sans CJK JP"), "{name}: {a:?}");
            assert!(a.contains(&"IPAGothic"), "{name}: {a:?}");
        }

        for name in [
            "MS Mincho",
            "MS PMincho",
            "Yu Mincho",
            "Hiragino Mincho ProN",
        ] {
            let a = canonical_aliases(name);
            assert!(a.contains(&"Noto Serif CJK JP"), "{name}: {a:?}");
            assert!(a.contains(&"IPAMincho"), "{name}: {a:?}");
        }

        for name in ["Wingdings", "Wingdings 2", "Wingdings 3", "Symbol"] {
            assert_eq!(
                canonical_aliases(name),
                vec!["Wingdings", "Noto Sans Symbols 2", "DejaVu Sans"]
            );
        }
    }

    #[test]
    fn metric_width_scale_exact_equivalents_and_compensation() {
        // Exact matches & metric-equivalent pairs return 1.0
        assert!((metric_width_scale("Calibri", "Calibri", false) - 1.0).abs() < 1e-9);
        assert!((metric_width_scale("Calibri", "Carlito", false) - 1.0).abs() < 1e-9);
        assert!((metric_width_scale("Cambria", "Caladea", false) - 1.0).abs() < 1e-9);
        assert!(
            (metric_width_scale("Times New Roman", "Liberation Serif", false) - 1.0).abs() < 1e-9
        );
        assert!((metric_width_scale("Arial", "Liberation Sans", false) - 1.0).abs() < 1e-9);
        assert!((metric_width_scale("Cambria Math", "STIX Two Math", false) - 1.0).abs() < 1e-9);
        assert!((metric_width_scale("SimSun", "Noto Serif CJK SC", true) - 1.0).abs() < 1e-9);

        // Non-equivalent wider fallback (DejaVu Sans) shrinks advances for Calibri/Arial
        let calibri_to_dejavu = metric_width_scale("Calibri", "DejaVu Sans", false);
        assert!((0.75..0.90).contains(&calibri_to_dejavu));
        let arial_to_dejavu = metric_width_scale("Arial", "DejaVu Sans", false);
        assert!(arial_to_dejavu < 0.95 && arial_to_dejavu > calibri_to_dejavu);

        // Consolas (0.55) substituted by DejaVu Sans Mono (0.60) shrinks by ~0.9167
        let consolas_to_dejavu = metric_width_scale("Consolas", "DejaVu Sans Mono", false);
        assert!((consolas_to_dejavu - (0.55 / 0.60)).abs() < 1e-6);

        // Unknown font returns 1.0
        assert!((metric_width_scale("CustomMysteryFont", "DejaVu Sans", false) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn compensated_advance_applies_scale() {
        let mut fm = FontManager::new();
        let font = fm.resolve("DejaVu Sans", false, false, false);
        let (gid_raw, adv_raw) = font.glyph_advance_pt('a', 12.0);
        let (gid_comp, adv_comp) = font.compensated_advance_pt("Calibri", 'a', 12.0);
        assert_eq!(gid_raw, gid_comp);
        let expected_scale = metric_width_scale("Calibri", &font.family, false);
        assert!((adv_comp - adv_raw * expected_scale).abs() < 1e-9);
    }

    #[test]
    fn odttf_deobfuscate_round_trip_and_spec_vector() {
        let guid = "{12345678-9ABC-DEF0-1234-56789ABCDEF0}";
        let mut original = vec![0u8; 48];
        for (i, b) in original.iter_mut().enumerate() {
            *b = i as u8;
        }

        let obfuscated_opt = deobfuscate_odttf(guid, &original);
        assert!(obfuscated_opt.is_some());
        if let Some(obfuscated) = obfuscated_opt {
            // First byte of reversed key is 0xF0; byte 0 XOR 0xF0 = 0xF0
            assert_eq!(obfuscated[0], 0xF0);
            // Byte 15 of reversed key is 0x12; byte 15 XOR 0x12 = 0x0F ^ 0x12
            assert_eq!(obfuscated[15], 15 ^ 0x12);
            // Byte 16 uses key[0] = 0xF0 again
            assert_eq!(obfuscated[16], 16 ^ 0xF0);
            // Bytes >= 32 remain untouched
            assert_eq!(&obfuscated[32..], &original[32..]);

            // Round-trip: XOR is involutive
            let restored_opt =
                deobfuscate_odttf("12345678-9abc-def0-1234-56789abcdef0", &obfuscated);
            assert_eq!(restored_opt.as_deref(), Some(original.as_slice()));
        }

        // Invalid inputs return None
        assert!(deobfuscate_odttf("not-a-guid", &original).is_none());
        assert!(deobfuscate_odttf(guid, &[0u8; 31]).is_none());
    }

    #[test]
    fn new_empty_and_in_memory_font_and_odttf_loading() {
        let mut empty_fm = FontManager::new_empty();
        assert_eq!(empty_fm.face_count(), 0);
        let synth = empty_fm.resolve("Calibri", false, false, false);
        assert!(synth.data.is_empty());

        // Borrow raw bytes from a system font to test in-memory and ODTTF loading
        let mut sys = FontManager::new();
        let sys_font = sys.resolve("DejaVu Sans", false, false, false);
        if !sys_font.data.is_empty() {
            let raw_bytes = (*sys_font.data).clone();
            empty_fm.load_font_bytes(raw_bytes.clone());
            assert!(empty_fm.face_count() > 0);
            let loaded = empty_fm.resolve(&sys_font.family, false, false, false);
            assert!(!loaded.data.is_empty());
            assert!(loaded.has_glyph('A'));

            // Test load_embedded_odttf round-trip on a fresh empty manager
            let guid = "{A1B2C3D4-E5F6-0123-4567-89ABCDEF0123}";
            if let Some(obfuscated) = deobfuscate_odttf(guid, &raw_bytes) {
                let mut odttf_fm = FontManager::new_empty();
                assert!(odttf_fm.load_embedded_odttf(guid, &obfuscated));
                assert!(odttf_fm.face_count() > 0);
                let embedded = odttf_fm.resolve(&sys_font.family, false, false, false);
                assert!(embedded.has_glyph('A'));
            }
        }

        // Invalid ODTTF bytes fail cleanly
        let mut bad_fm = FontManager::new_empty();
        assert!(!bad_fm.load_embedded_odttf("{A1B2C3D4-E5F6-0123-4567-89ABCDEF0123}", &[0xAA; 64]));
    }

    #[test]
    fn resolve_for_char_falls_back_to_covering_font() {
        let mut fm = FontManager::new();
        // Ask for a Latin font ('DejaVu Sans' / 'Arial') to render a CJK character '中'
        let latin = fm.resolve("DejaVu Sans", false, false, false);
        let cjk_resolved = fm.resolve_for_char("DejaVu Sans", false, false, '中');
        if !latin.has_glyph('中') && fm.face_count() > 1 {
            // If any system font covers '中', resolve_for_char must switch to one that covers it
            let any_covers = fm.db.faces().any(|f| fm.face_covers_char(f.id, '中'));
            if any_covers {
                assert!(
                    cjk_resolved.has_glyph('中'),
                    "expected fallback font covering '中', got {}",
                    cjk_resolved.family
                );
            }
        }
        // ASCII should still stay on the requested Latin font
        let ascii_resolved = fm.resolve_for_char("DejaVu Sans", false, false, 'A');
        if latin.has_glyph('A') {
            assert!(Arc::ptr_eq(&latin, &ascii_resolved));
        }
    }

    #[test]
    fn shared_font_manager_multithreaded_reads_and_writes() {
        let shared = SharedFontManager::system();
        let mut handles = Vec::new();
        for i in 0..4 {
            let mgr = shared.clone();
            handles.push(thread::spawn(move || {
                let fam = if i % 2 == 0 {
                    "Calibri"
                } else {
                    "Times New Roman"
                };
                let f = mgr.resolve(fam, false, false, false);
                let fc = mgr.resolve_for_char(fam, false, false, 'A');
                (f.units_per_em, fc.units_per_em)
            }));
        }
        for h in handles {
            let joined = h.join();
            assert!(joined.is_ok());
            if let Ok((upm1, upm2)) = joined {
                assert!(upm1 > 0);
                assert!(upm2 > 0);
            }
        }
    }

    #[test]
    fn kerning_pt_handles_empty_and_system_latin_pairs() {
        let mut empty_fm = FontManager::new_empty();
        let synthetic = empty_fm.resolve("Arial", false, false, false);
        assert_eq!(synthetic.kerning_pt('A', 'V', 24.0), 0.0);

        let mut fm = FontManager::new();
        let win_fonts = Path::new("/mnt/c/Windows/Fonts");
        if win_fonts.exists() {
            fm.load_font_dir(win_fonts);
            for family in ["Arial", "Calibri", "Times New Roman"] {
                let font = fm.resolve(family, false, false, false);
                if font.family.eq_ignore_ascii_case(family) {
                    let av = font.kerning_pt('A', 'V', 24.0);
                    let ta = font.kerning_pt('T', 'A', 24.0);
                    assert!(
                        av < -0.5,
                        "expected negative AV kerning for {family} at 24pt, got {av}"
                    );
                    assert!(
                        ta < -0.5,
                        "expected negative TA kerning for {family} at 24pt, got {ta}"
                    );
                }
            }
        }
    }

    #[test]
    fn cjk_space_math_fallback_and_kana_compensation() {
        assert!(is_cjk_family_name("Droid Sans Fallback"));

        let mut empty_fm = FontManager::new_empty();
        let synthetic = empty_fm.resolve("DejaVu Sans", false, false, false);
        // Missing mathematical symbols (∈, ⊆, ∀) must reserve ~0.85 em to avoid overlapping next glyphs
        let (_, elem_adv) = synthetic.glyph_advance_pt('∈', 20.0);
        let (_, subset_adv) = synthetic.glyph_advance_pt('⊆', 20.0);
        assert!((elem_adv - 17.0).abs() < 1e-6);
        assert!((subset_adv - 17.0).abs() < 1e-6);

        // Half-width CJK families (SimSun, KaiTi) keep exact 0.50 em ASCII space even on Latin fallback
        let (_, simsun_sp) = synthetic.compensated_advance_pt("SimSun", ' ', 24.0);
        let (_, kaiti_sp) = synthetic.compensated_advance_pt("楷体", ' ', 24.0);
        assert!((simsun_sp - 12.0).abs() < 1e-6);
        assert!((kaiti_sp - 12.0).abs() < 1e-6);

        // Proportional CJK families (Microsoft YaHei) keep at least 0.333 em space
        let (_, yahei_sp) = synthetic.compensated_advance_pt("Microsoft YaHei", ' ', 24.0);
        assert!(yahei_sp >= 24.0 * 0.333 - 1e-6);

        // Proportional Japanese kana falling back to Droid Sans Fallback scales to ~0.86 em
        let mut droid_face = (*synthetic).clone();
        droid_face.family = "Droid Sans Fallback".to_string();
        droid_face.is_cjk_family = true;
        let (_, kana_adv) = droid_face.compensated_advance_pt("MS PGothic", 'て', 30.0);
        assert!((kana_adv - 30.0 * 0.86).abs() < 1e-6);
    }
}
