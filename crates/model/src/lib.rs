//! Core document model, resolved styles, page layout tree, and backend-agnostic display list.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

pub mod limits;
pub mod scene;
pub use limits::*;
pub use scene::*;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

pub const TWIPS_PER_PT: f64 = 20.0;
pub const EMU_PER_PT: f64 = 12700.0;

#[inline]
pub fn twips_to_pt(twips: i32) -> f64 {
    f64::from(twips) / TWIPS_PER_PT
}

#[inline]
pub fn emu_to_pt(emu: i64) -> f64 {
    (emu as f64) / EMU_PER_PT
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Document {
    pub sections: Vec<Section>,
    pub styles: StyleSheet,
    pub settings: DocSettings,
    pub theme: ThemeFonts,
    pub font_table: HashMap<String, String>, // font_name -> alt_name
    pub numbering: NumberingDefinitions,
    pub headers: HashMap<String, Vec<Block>>,
    pub footers: HashMap<String, Vec<Block>>,
    pub footnotes: HashMap<i32, Vec<Paragraph>>,
    pub media: HashMap<String, Vec<u8>>, // rId -> raw bytes
    #[serde(default)]
    pub endnotes: HashMap<i32, Vec<Paragraph>>,
    #[serde(default)]
    pub comments: HashMap<i32, Comment>,
    #[serde(default)]
    pub core_props: CoreProperties,
    /// Optional `wp:wrapPolygon` vertices in OOXML wrap units (`0..=21600`) keyed by drawing `rid`.
    #[serde(default)]
    pub wrap_polygons: HashMap<String, Vec<(i64, i64)>>,
    /// Embedded DrawingML Chart (`c:chartSpace`) and Office 2016+ ChartEx (`cx:chartSpace`) XML bytes keyed by `rId`.
    #[serde(default)]
    pub chart_xmls: HashMap<String, Vec<u8>>,
    /// Embedded SmartArt (`word/diagrams/drawing*.xml` cached shapes or `data*.xml` fallback nodes) keyed by `r:dm` `rId`.
    #[serde(default)]
    pub smartart_drawings: HashMap<String, Vec<SmartArtShape>>,
    /// External hyperlink URIs (`http://`, `https://`, `mailto:`) from `word/_rels/document.xml.rels`, keyed by `rId`.
    #[serde(default)]
    pub hyperlinks: HashMap<String, String>,
}

/// Flattened vector shape extracted from DOCX SmartArt (`word/diagrams/drawing*.xml` or `data*.xml`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmartArtShape {
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
    pub prst: String,
    pub fill_hex: Option<String>,
    pub stroke_hex: Option<String>,
    pub stroke_width_pt: f64,
    pub text: String,
    pub text_color_hex: Option<String>,
    pub font_size_pt: f64,
    pub bold: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CoreProperties {
    pub title: Option<String>,
    pub creator: Option<String>,
    pub subject: Option<String>,
    pub filename: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Comment {
    pub id: i32,
    pub author: String,
    pub initials: String,
    pub date: String,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocSettings {
    pub default_tab_stop_twips: i32,
    pub compat_mode: i32,
    pub do_not_expand_shift_return: bool,
    #[serde(default)]
    pub even_and_odd_headers: bool,
}

impl Default for DocSettings {
    fn default() -> Self {
        Self {
            default_tab_stop_twips: 420,
            compat_mode: 15,
            do_not_expand_shift_return: false,
            even_and_odd_headers: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThemeFonts {
    pub major_latin: Option<String>,
    pub major_ea: Option<String>,
    pub minor_latin: Option<String>,
    pub minor_ea: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StyleSheet {
    pub doc_default_rpr: RunProps,
    pub doc_default_ppr: ParaProps,
    pub styles: HashMap<String, StyleDef>,
    pub default_para_style_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StyleDef {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub kind: StyleKind,
    pub based_on: Option<String>,
    pub ppr: ParaProps,
    pub rpr: RunProps,
    #[serde(default)]
    pub tbl_borders: TableBorders,
    #[serde(default)]
    pub tbl_cell_mar: Option<[i32; 4]>,
    #[serde(default)]
    pub tbl_shading_fill: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StyleKind {
    #[default]
    Paragraph,
    Character,
    Table,
    Numbering,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NumberingDefinitions {
    pub num_to_abstract: HashMap<i32, i32>,
    pub abstract_nums: HashMap<i32, HashMap<i32, NumLevel>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NumLevel {
    pub ilvl: i32,
    pub start: i32,
    pub num_fmt: String,
    pub lvl_text: String,
    #[serde(default)]
    pub is_lgl: bool,
    pub indent_left_twips: Option<i32>,
    pub indent_hanging_twips: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Section {
    pub props: SectionProps,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectionProps {
    pub width_twips: i32,
    pub height_twips: i32,
    pub margin_top: i32,
    pub margin_bottom: i32,
    pub margin_left: i32,
    pub margin_right: i32,
    pub header_twips: i32,
    pub footer_twips: i32,
    pub cols_num: usize,
    pub cols_space_twips: i32,
    pub doc_grid_type: Option<String>,
    pub doc_grid_line_pitch: Option<i32>,
    pub doc_grid_char_space: Option<i32>,
    pub sect_type: SectionBreakType,
    pub header_rid: Option<String>,
    pub footer_rid: Option<String>,
    #[serde(default)]
    pub title_pg: bool,
    #[serde(default)]
    pub header_first_rid: Option<String>,
    #[serde(default)]
    pub footer_first_rid: Option<String>,
    #[serde(default)]
    pub header_even_rid: Option<String>,
    #[serde(default)]
    pub footer_even_rid: Option<String>,
    #[serde(default)]
    pub pg_num_fmt: Option<String>,
    #[serde(default)]
    pub pg_num_start: Option<i32>,
    #[serde(default)]
    pub page_borders: Option<PageBorders>,
}

impl Default for SectionProps {
    fn default() -> Self {
        Self {
            width_twips: 11906,
            height_twips: 16838,
            margin_top: 1440,
            margin_bottom: 1440,
            margin_left: 1800,
            margin_right: 1800,
            header_twips: 851,
            footer_twips: 992,
            cols_num: 1,
            cols_space_twips: 425,
            doc_grid_type: None,
            doc_grid_line_pitch: None,
            doc_grid_char_space: None,
            sect_type: SectionBreakType::NextPage,
            header_rid: None,
            footer_rid: None,
            title_pg: false,
            header_first_rid: None,
            footer_first_rid: None,
            header_even_rid: None,
            footer_even_rid: None,
            pg_num_fmt: None,
            pg_num_start: None,
            page_borders: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectionBreakType {
    #[default]
    NextPage,
    Continuous,
    EvenPage,
    OddPage,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Paragraph {
    pub ppr: ParaProps,
    pub rpr_default: RunProps,
    pub items: Vec<ParaItem>,
    pub math_display: Option<OmmlNode>,
    #[serde(default)]
    pub bookmarks: Vec<String>,
    #[serde(default)]
    pub rubies: Vec<RubyAnnotation>,
}

/// Phonetic guide / Ruby annotation (`<w:ruby>`) linked to its base runs in `Paragraph::items`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RubyAnnotation {
    /// Start index in `Paragraph::items` (inclusive) of `<w:rubyBase>` runs.
    pub base_item_start: usize,
    /// End index in `Paragraph::items` (exclusive) of `<w:rubyBase>` runs.
    pub base_item_end: usize,
    /// Concatenated plain text from `<w:rubyBase>`.
    pub base_text: String,
    /// Phonetic guide annotation text from `<w:rt>`.
    pub ruby_text: String,
    /// Optional font family from `<w:rt>` run properties.
    pub rt_font: Option<String>,
    /// Ruby annotation size in half-points (`<w:hps>` or `<w:rt>` `<w:sz>`).
    pub hps_half_pt: i32,
    /// Vertical raise above base baseline in half-points (`<w:hpsRaise>`).
    pub hps_raise_half_pt: i32,
    /// Base text size in half-points (`<w:hpsBaseText>`).
    pub hps_base_half_pt: Option<i32>,
    /// Ruby alignment (`center`, `distributeSpace`, `left`, `right`, `distributeLetter`).
    pub align: String,
    /// Optional hex color from `<w:rt>` run properties.
    pub rt_color: Option<String>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ParaItem {
    Run(Run),
    Math(OmmlNode),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParaProps {
    pub style_id: Option<String>,
    pub jc: Option<Alignment>,
    pub line_twips: Option<i32>,
    pub line_rule: Option<LineSpacingRule>,
    pub space_before_twips: Option<i32>,
    pub space_after_twips: Option<i32>,
    pub space_before_lines: Option<i32>,
    pub space_after_lines: Option<i32>,
    pub contextual_spacing: Option<bool>,
    pub indent_left_twips: Option<i32>,
    pub indent_right_twips: Option<i32>,
    pub indent_first_line_twips: Option<i32>,
    pub indent_hanging_twips: Option<i32>,
    pub indent_first_line_chars: Option<i32>,
    pub indent_left_chars: Option<i32>,
    pub kinsoku: Option<bool>,
    pub overflow_punct: Option<bool>,
    pub auto_space_de: Option<bool>,
    pub auto_space_dn: Option<bool>,
    pub snap_to_grid: Option<bool>,
    pub widow_control: Option<bool>,
    pub keep_lines: Option<bool>,
    pub keep_next: Option<bool>,
    pub page_break_before: Option<bool>,
    pub tabs: Vec<TabStop>,
    pub num_id: Option<i32>,
    pub ilvl: Option<i32>,
    #[serde(default)]
    pub outline_lvl: Option<i32>,
    #[serde(default)]
    pub shading_fill: Option<String>,
    #[serde(default)]
    pub borders: ParaBorders,
}

impl ParaProps {
    pub fn merge_from(&mut self, other: &ParaProps) {
        macro_rules! ov {
            ($f:ident) => {
                if other.$f.is_some() {
                    self.$f = other.$f.clone();
                }
            };
        }
        ov!(style_id);
        ov!(jc);
        ov!(line_twips);
        ov!(line_rule);
        ov!(space_before_twips);
        ov!(space_after_twips);
        ov!(space_before_lines);
        ov!(space_after_lines);
        ov!(contextual_spacing);
        ov!(indent_right_twips);
        if other.indent_left_chars.is_some() {
            self.indent_left_chars = other.indent_left_chars;
            if other.indent_left_twips.is_some() {
                self.indent_left_twips = other.indent_left_twips;
            }
        } else if other.indent_left_twips.is_some() {
            self.indent_left_twips = other.indent_left_twips;
            self.indent_left_chars = None;
        }
        if other.indent_first_line_chars.is_some() {
            self.indent_first_line_chars = other.indent_first_line_chars;
            self.indent_first_line_twips = other.indent_first_line_twips;
            self.indent_hanging_twips = other.indent_hanging_twips;
        } else if other.indent_first_line_twips.is_some() || other.indent_hanging_twips.is_some() {
            self.indent_first_line_chars = None;
            self.indent_first_line_twips = other.indent_first_line_twips;
            self.indent_hanging_twips = other.indent_hanging_twips;
        }
        ov!(kinsoku);
        ov!(overflow_punct);
        ov!(auto_space_de);
        ov!(auto_space_dn);
        ov!(snap_to_grid);
        ov!(widow_control);
        ov!(keep_lines);
        ov!(keep_next);
        ov!(page_break_before);
        ov!(num_id);
        ov!(ilvl);
        ov!(outline_lvl);
        ov!(shading_fill);
        self.borders.merge_from(&other.borders);
        // OOXML §17.3.1.38: paragraph tab stops merge additively by position; `clear` removes an inherited stop.
        for t in &other.tabs {
            self.tabs
                .retain(|existing| existing.pos_twips != t.pos_twips);
            if t.kind != TabKind::Clear {
                self.tabs.push(t.clone());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
    Both,
    Distribute,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineSpacingRule {
    #[default]
    Auto,
    Exact,
    AtLeast,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabStop {
    pub kind: TabKind,
    pub pos_twips: i32,
    #[serde(default)]
    pub leader: TabLeader,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabLeader {
    #[default]
    None,
    Dot,
    Hyphen,
    Underscore,
    MiddleDot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabKind {
    Left,
    Center,
    Right,
    Decimal,
    Clear,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Run {
    pub rpr: RunProps,
    pub content: RunContent,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub enum RunContent {
    #[default]
    Empty,
    Text(String),
    Tab,
    Break(BreakKind),
    Drawing(Drawing),
    FootnoteRef(i32),
    EndnoteRef(i32),
    Field {
        instruction: String,
        cached_text: String,
    },
    Revision {
        kind: RevisionKind,
        author: String,
        date: String,
        text: String,
    },
    CommentRangeStart(i32),
    CommentRangeEnd(i32),
    CommentRef(i32),
    BookmarkStart(String),
    Shape(Box<DocxShape>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevisionKind {
    Insert,
    Delete,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    #[default]
    Rect,
    RoundRect,
    Oval,
    Line,
    Custom,
    TextBox,
    Image,
}

/// Text flow orientation for DOCX table cells (`<w:textDirection>`) and DrawingML/VML textboxes (`<a:bodyPr vert="...">`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextDirection {
    #[default]
    Horizontal,
    /// East-Asian vertical top-to-bottom, right-to-left (`tbRl`, `tbRlV`, `eaVert`, `vert`, `wordArtVert`).
    VerticalTbRl,
    /// Rotated vertical bottom-to-top, left-to-right (`btLr`, `vert270`).
    VerticalBtLr,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocxShape {
    pub kind: ShapeKind,
    pub inline: bool,
    pub width_pt: f64,
    pub height_pt: f64,
    pub x_pt: f64,
    pub y_pt: f64,
    pub rel_h: RelFrom,
    pub rel_v: RelFrom,
    pub wrap: WrapMode,
    /// Optional OOXML `wp:wrapPolygon` vertices in `0..=21600` normalized coordinates.
    pub wrap_polygon: Vec<(i64, i64)>,
    pub dist_t_pt: f64,
    pub dist_b_pt: f64,
    pub dist_l_pt: f64,
    pub dist_r_pt: f64,
    pub behind_doc: bool,
    pub rot_deg: f64,
    pub fill_color: Option<String>,
    pub stroke_color: Option<String>,
    pub stroke_width_pt: f64,
    pub stroke_dash: Option<String>,
    pub rid: Option<String>,
    pub textbox_blocks: Vec<Block>,
    pub line_from: Option<(f64, f64)>,
    pub line_to: Option<(f64, f64)>,
    pub vml_path: Option<String>,
    /// Exact ECMA-376 `a:prstGeom` preset name (all 187 standard shapes, e.g. `rightArrow`, `star5`, `flowChartDecision`).
    #[serde(default)]
    pub prst_geom: Option<String>,
    /// DrawingML `a:avLst` adjustment guide values (`name`, value in 1/100000 units).
    #[serde(default)]
    pub av_guides: Vec<(String, i64)>,
    /// Optional line start arrow head (`triangle`, `stealth`, `diamond`, `oval`, `arrow`).
    #[serde(default)]
    pub head_end: Option<String>,
    /// Optional line end arrow head (`triangle`, `stealth`, `diamond`, `oval`, `arrow`).
    #[serde(default)]
    pub tail_end: Option<String>,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    /// Child shapes for `<wpg:wgp>` DrawingML group shapes (coordinates in points relative to group origin).
    #[serde(default)]
    pub children: Vec<DocxShape>,
    /// Textbox text direction (`<a:bodyPr vert="...">` or VML `layout-flow:vertical-ideographic`).
    #[serde(default)]
    pub text_direction: TextDirection,
    /// VML `<v:textpath string="..."/>` WordArt watermark text (used by Word/WPS header watermarks).
    #[serde(default)]
    pub watermark_text: Option<String>,
    /// VML `<v:textpath style="font-family:..."/>` font family name.
    #[serde(default)]
    pub watermark_font: Option<String>,
    /// Optional fill opacity `0.0..=1.0` from `<v:fill opacity="..."/>`.
    #[serde(default)]
    pub fill_opacity: Option<f64>,
    /// Center horizontally relative to `rel_h` (`mso-position-horizontal:center` or `<wp:align>center</wp:align>`).
    #[serde(default)]
    pub h_align_center: bool,
    /// Center vertically relative to `rel_v` (`mso-position-vertical:center` or `<wp:align>center</wp:align>`).
    #[serde(default)]
    pub v_align_center: bool,
    /// Full horizontal anchor alignment (`left`, `center`, `right`, `inside`, `outside`).
    #[serde(default)]
    pub h_align: Option<AnchorAlign>,
    /// Full vertical anchor alignment (`top`, `center`, `bottom`, `inside`, `outside`).
    #[serde(default)]
    pub v_align: Option<AnchorAlign>,
    /// 4-side normalized image crop `[left, top, right, bottom]` from `<a:srcRect>`.
    #[serde(default)]
    pub crop: [f64; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BreakKind {
    Line,
    Page,
    Column,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunProps {
    pub style_id: Option<String>,
    pub ascii_font: Option<String>,
    pub east_asia_font: Option<String>,
    pub hansi_font: Option<String>,
    pub cs_font: Option<String>,
    pub ascii_theme: Option<String>,
    pub east_asia_theme: Option<String>,
    pub hansi_theme: Option<String>,
    pub hint: Option<String>,
    pub size_half_pt: Option<i32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub spacing_twips: Option<i32>,
    pub char_scale_pct: Option<i32>,
    pub kern_half_pt: Option<i32>,
    pub position_half_pt: Option<i32>,
    pub vert_align: Option<VertAlign>,
    pub color: Option<String>,
    #[serde(default)]
    pub underline: Option<String>,
    #[serde(default)]
    pub strike: Option<bool>,
    #[serde(default)]
    pub dstrike: Option<bool>,
    #[serde(default)]
    pub highlight: Option<String>,
    #[serde(default)]
    pub shading_fill: Option<String>,
    /// Optional relationship ID from enclosing `<w:hyperlink r:id="..."/>`.
    #[serde(default)]
    pub hyperlink_rid: Option<String>,
    /// Hidden / vanished text (`<w:vanish/>` or `<w:webHidden/>`) omitted from visual rendering.
    #[serde(default)]
    pub vanish: Option<bool>,
}

impl RunProps {
    pub fn merge_from(&mut self, other: &RunProps) {
        macro_rules! ov {
            ($f:ident) => {
                if other.$f.is_some() {
                    self.$f = other.$f.clone();
                }
            };
        }
        ov!(style_id);
        ov!(ascii_font);
        ov!(east_asia_font);
        ov!(hansi_font);
        ov!(cs_font);
        ov!(ascii_theme);
        ov!(east_asia_theme);
        ov!(hansi_theme);
        ov!(hint);
        ov!(size_half_pt);
        ov!(bold);
        ov!(italic);
        ov!(spacing_twips);
        ov!(char_scale_pct);
        ov!(kern_half_pt);
        ov!(position_half_pt);
        ov!(vert_align);
        ov!(color);
        ov!(underline);
        ov!(strike);
        ov!(dstrike);
        ov!(highlight);
        ov!(shading_fill);
        ov!(hyperlink_rid);
        ov!(vanish);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VertAlign {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

// ---------- Tables ----------
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BorderStyle {
    #[default]
    None,
    Single,
    Double,
    Dashed,
    Dotted,
    Thick,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BorderSpec {
    pub style: BorderStyle,
    pub width_pt: f64,
    pub color: Option<String>,
    pub explicit: bool,
}

/// Border edge with OOXML `w:space` offset (in pt), used by `<w:pBdr>` and `<w:pgBorders>`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BorderEdge {
    pub style: BorderStyle,
    pub width_pt: f64,
    pub space_pt: f64,
    pub color: Option<String>,
    pub explicit: bool,
}

impl BorderEdge {
    pub fn is_visible(&self) -> bool {
        self.style != BorderStyle::None && self.width_pt > 0.0
    }
}

/// Paragraph borders (`<w:pBdr>`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParaBorders {
    pub top: Option<BorderEdge>,
    pub bottom: Option<BorderEdge>,
    pub left: Option<BorderEdge>,
    pub right: Option<BorderEdge>,
    pub between: Option<BorderEdge>,
}

impl ParaBorders {
    pub fn has_any(&self) -> bool {
        self.top.as_ref().is_some_and(BorderEdge::is_visible)
            || self.bottom.as_ref().is_some_and(BorderEdge::is_visible)
            || self.left.as_ref().is_some_and(BorderEdge::is_visible)
            || self.right.as_ref().is_some_and(BorderEdge::is_visible)
            || self.between.as_ref().is_some_and(BorderEdge::is_visible)
    }

    pub fn merge_from(&mut self, other: &ParaBorders) {
        if other.top.is_some() {
            self.top = other.top.clone();
        }
        if other.bottom.is_some() {
            self.bottom = other.bottom.clone();
        }
        if other.left.is_some() {
            self.left = other.left.clone();
        }
        if other.right.is_some() {
            self.right = other.right.clone();
        }
        if other.between.is_some() {
            self.between = other.between.clone();
        }
    }
}

/// Reference frame for section `<w:pgBorders w:offsetFrom="page|text">`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageBorderOffsetFrom {
    #[default]
    Text,
    Page,
}

/// Section page borders (`<w:pgBorders>`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PageBorders {
    pub offset_from: PageBorderOffsetFrom,
    pub top: Option<BorderEdge>,
    pub bottom: Option<BorderEdge>,
    pub left: Option<BorderEdge>,
    pub right: Option<BorderEdge>,
}

impl PageBorders {
    pub fn has_any(&self) -> bool {
        self.top.as_ref().is_some_and(BorderEdge::is_visible)
            || self.bottom.as_ref().is_some_and(BorderEdge::is_visible)
            || self.left.as_ref().is_some_and(BorderEdge::is_visible)
            || self.right.as_ref().is_some_and(BorderEdge::is_visible)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableBorders {
    pub top: Option<BorderSpec>,
    pub bottom: Option<BorderSpec>,
    pub left: Option<BorderSpec>,
    pub right: Option<BorderSpec>,
    pub inside_h: Option<BorderSpec>,
    pub inside_v: Option<BorderSpec>,
}

impl TableBorders {
    pub fn merge_from(&mut self, other: &TableBorders) {
        if other.top.is_some() {
            self.top = other.top.clone();
        }
        if other.bottom.is_some() {
            self.bottom = other.bottom.clone();
        }
        if other.left.is_some() {
            self.left = other.left.clone();
        }
        if other.right.is_some() {
            self.right = other.right.clone();
        }
        if other.inside_h.is_some() {
            self.inside_h = other.inside_h.clone();
        }
        if other.inside_v.is_some() {
            self.inside_v = other.inside_v.clone();
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellVAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CellBorders {
    pub top: Option<BorderSpec>,
    pub bottom: Option<BorderSpec>,
    pub left: Option<BorderSpec>,
    pub right: Option<BorderSpec>,
    pub tl2br: Option<BorderSpec>,
    pub tr2bl: Option<BorderSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Table {
    #[serde(default)]
    pub style_id: Option<String>,
    #[serde(default)]
    pub align: Alignment,
    pub width: TableWidth,
    pub fixed_layout: bool,
    pub grid_cols_twips: Vec<i32>,
    pub cell_mar_top: i32,
    pub cell_mar_bottom: i32,
    pub cell_mar_left: i32,
    pub cell_mar_right: i32,
    pub border_pt: f64,
    pub rows: Vec<TableRow>,
    #[serde(default)]
    pub borders: TableBorders,
    #[serde(default)]
    pub shading_fill: Option<String>,
    /// Optional relationship ID from enclosing `<w:hyperlink r:id="..."/>`.
    #[serde(default)]
    pub hyperlink_rid: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub enum TableWidth {
    #[default]
    Auto,
    Dxa(i32),
    Pct(i32), // 5000 = 100%
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableRow {
    pub height_twips: Option<i32>,
    pub height_rule: LineSpacingRule,
    pub cant_split: bool,
    pub is_header: bool,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableCell {
    pub width: TableWidth,
    pub grid_span: usize,
    pub vmerge: VMerge,
    #[serde(default)]
    pub valign: CellVAlign,
    #[serde(default)]
    pub text_direction: TextDirection,
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub shading_fill: Option<String>,
    #[serde(default)]
    pub borders: CellBorders,
}

/// Parse OOXML hex (`RRGGBB`, `#RRGGBB`), 3-digit CSS hex (`#RGB`), Word highlight names,
/// or common VML/CSS named colors into `Rgba`. Returns `None` for `"auto"` / `"none"` / `"clear"`.
pub fn parse_ooxml_color(raw: &str) -> Option<Rgba> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(low.as_str(), "auto" | "none" | "clear" | "transparent") {
        return None;
    }
    if let Some(c) = Rgba::from_hex(trimmed) {
        return Some(c);
    }
    let stripped = trimmed.trim_start_matches('#');
    if stripped.len() == 3 {
        let mut chars = stripped.chars();
        let r = chars.next()?.to_digit(16)? as u8;
        let g = chars.next()?.to_digit(16)? as u8;
        let b = chars.next()?.to_digit(16)? as u8;
        return Some(Rgba::rgb(r * 17, g * 17, b * 17));
    }
    let c = match low.as_str() {
        "black" => Rgba::rgb(0, 0, 0),
        "white" => Rgba::rgb(255, 255, 255),
        "red" => Rgba::rgb(255, 0, 0),
        "green" => Rgba::rgb(0, 255, 0),
        "blue" => Rgba::rgb(0, 0, 255),
        "yellow" => Rgba::rgb(255, 255, 0),
        "cyan" | "aqua" => Rgba::rgb(0, 255, 255),
        "magenta" | "fuchsia" => Rgba::rgb(255, 0, 255),
        "darkblue" | "navy" => Rgba::rgb(0, 0, 128),
        "darkcyan" | "teal" => Rgba::rgb(0, 128, 128),
        "darkgreen" => Rgba::rgb(0, 128, 0),
        "darkmagenta" | "purple" => Rgba::rgb(128, 0, 128),
        "darkred" | "maroon" => Rgba::rgb(128, 0, 0),
        "darkyellow" | "olive" => Rgba::rgb(128, 128, 0),
        "darkgray" | "darkgrey" | "gray" | "grey" => Rgba::rgb(128, 128, 128),
        "lightgray" | "lightgrey" | "silver" => Rgba::rgb(192, 192, 192),
        "orange" => Rgba::rgb(255, 165, 0),
        _ => return None,
    };
    Some(c)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VMerge {
    #[default]
    None,
    Restart,
    Continue,
}

// ---------- Drawings ----------
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Drawing {
    pub inline: bool,
    pub cx_emu: i64,
    pub cy_emu: i64,
    pub rot_deg: f64,
    pub crop_left: f64,
    #[serde(default)]
    pub crop_top: f64,
    #[serde(default)]
    pub crop_right: f64,
    #[serde(default)]
    pub crop_bottom: f64,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    pub rid: Option<String>,
    pub pos_h_emu: i64,
    pub pos_v_emu: i64,
    pub rel_h: RelFrom,
    pub rel_v: RelFrom,
    pub dist_t_emu: i64,
    pub dist_b_emu: i64,
    pub dist_l_emu: i64,
    pub dist_r_emu: i64,
    pub wrap: WrapMode,
    pub behind_doc: bool,
}

impl Drawing {
    /// Returns normalized 4-side crop `[left, top, right, bottom]` from `<a:srcRect>`.
    pub fn crop_rect(&self) -> [f64; 4] {
        [
            self.crop_left,
            self.crop_top,
            self.crop_right,
            self.crop_bottom,
        ]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelFrom {
    #[default]
    Column,
    Margin,
    Page,
    Paragraph,
    RightMargin,
    LeftMargin,
    TopMargin,
    BottomMargin,
    Character,
    Line,
}

/// Alignment keyword for floating `<wp:align>` or VML `mso-position-horizontal/vertical`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorAlign {
    Left,
    Center,
    Right,
    Top,
    Bottom,
    Inside,
    Outside,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WrapMode {
    #[default]
    None,
    Square,
    TopAndBottom,
    Tight,
}

// ---------- OMML Math ----------
/// Column horizontal justification for OOXML `<m:m>` matrices (`<m:mcJc m:val="..."/>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MathColAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OmmlNode {
    Row(Vec<OmmlNode>),
    Run(String),
    Frac {
        num: Box<OmmlNode>,
        den: Box<OmmlNode>,
    },
    Rad {
        deg: Option<Box<OmmlNode>>,
        base: Box<OmmlNode>,
    },
    Sup {
        base: Box<OmmlNode>,
        sup: Box<OmmlNode>,
    },
    Sub {
        base: Box<OmmlNode>,
        sub: Box<OmmlNode>,
    },
    Nary {
        op: String,
        sub: Option<Box<OmmlNode>>,
        sup: Option<Box<OmmlNode>>,
        base: Box<OmmlNode>,
    },
    Delim {
        beg: String,
        end: String,
        inner: Box<OmmlNode>,
    },
    Matrix {
        rows: Vec<Vec<OmmlNode>>,
        #[serde(default)]
        col_aligns: Vec<MathColAlign>,
    },
    Acc {
        chr: String,
        base: Box<OmmlNode>,
    },
    Bar {
        top: bool,
        base: Box<OmmlNode>,
    },
    Func {
        name: Box<OmmlNode>,
        arg: Box<OmmlNode>,
    },
    Lim {
        is_upper: bool,
        base: Box<OmmlNode>,
        lim: Box<OmmlNode>,
    },
    PreSubSup {
        sub: Option<Box<OmmlNode>>,
        sup: Option<Box<OmmlNode>>,
        base: Box<OmmlNode>,
    },
    GroupChr {
        chr: String,
        pos_top: bool,
        base: Box<OmmlNode>,
    },
    BorderBox {
        base: Box<OmmlNode>,
        #[serde(default)]
        hide_top: bool,
        #[serde(default)]
        hide_bot: bool,
        #[serde(default)]
        hide_left: bool,
        #[serde(default)]
        hide_right: bool,
    },
}

// ---------- Unified Page Layout Tree & Display List ----------
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutDocument {
    pub page_count: usize,
    pub pages: Vec<LayoutPage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutPage {
    pub page_index: usize,
    pub width_pt: f64,
    pub height_pt: f64,
    pub line_count: usize,
    pub char_count: usize,
    pub lines: Vec<LayoutLine>,
    pub graphic_lines: Vec<LayoutGraphicLine>,
    pub images: Vec<LayoutImage>,
    /// Optional compiled full-color scene for rich PNG/SVG/PDF rendering (omitted in compact layout JSON).
    #[serde(default, skip_serializing)]
    pub scene: Option<ScenePage>,
    /// Shared document media map for embedded images during direct `LayoutPage` rendering.
    #[serde(skip)]
    pub media: Arc<HashMap<String, Vec<u8>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutLine {
    pub line_index: usize,
    pub text: String,
    pub x_start_pt: f64,
    pub x_end_pt: f64,
    pub y_baseline_pt: f64,
    pub y_top_pt: f64,
    pub box_height_pt: f64,
    pub chars: Vec<LayoutChar>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutChar {
    pub text: String,
    pub font: String,
    pub size_pt: f64,
    pub x_pt: f64,
    pub y_baseline_pt: f64,
    pub adv_pt: f64,
    pub glyph_id: u16,
    pub scale_x: f64,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutGraphicLine {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub linewidth: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LayoutImage {
    pub name: String,
    pub bbox_pt: [f64; 4],
    pub width_pt: f64,
    pub height_pt: f64,
    pub rid: Option<String>,
    pub behind_doc: bool,
    #[serde(default)]
    pub crop: [f64; 4],
    #[serde(default)]
    pub rot_deg: f64,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DisplayCmd {
    Glyph {
        font: String,
        glyph_id: u16,
        size_pt: f64,
        scale_x: f64,
        x_pt: f64,
        y_baseline_pt: f64,
        text: String,
    },
    Line {
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        width_pt: f64,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        fill_rgb: [u8; 3],
    },
    Image {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        rid: Option<String>,
    },
}
