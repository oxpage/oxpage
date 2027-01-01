//! Data models for OOXML PPTX parsing and layout metadata output.

use oxpage_chart::ChartModel;
use oxpage_model::{GradientPathKind, OmmlNode, Rgba, SceneDocument};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use thiserror::Error;

/// Options controlling PPTX presentation layout & scene compilation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PptxLayoutOptions {
    /// When `true`, hidden slides (`show="0"`) are included in `scene.pages` (e.g. edit-mode slide inspection).
    /// Defaults to `false` (matching slideshow / PDF export).
    pub include_hidden_slides: bool,
}

impl From<bool> for PptxLayoutOptions {
    fn from(include_hidden_slides: bool) -> Self {
        Self {
            include_hidden_slides,
        }
    }
}

#[derive(Debug, Error)]
pub enum PptxError {
    #[error("ZIP archive error: {0}")]
    Zip(String),
    #[error("XML parse error: {0}")]
    Xml(String),
    #[error("Missing required PPTX part: {0}")]
    MissingPart(String),
    #[error("Chart parse error: {0}")]
    Chart(String),
}

/// Top-level parsed PPTX presentation document.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PresentationDoc {
    pub slide_width_emu: i64,
    pub slide_height_emu: i64,
    pub theme: ThemeData,
    pub themes: HashMap<String, ThemeData>,
    pub default_text_style: TextStyleLevels,
    #[serde(default)]
    pub table_styles: HashMap<String, TableStyleDef>,
    pub masters: HashMap<String, SlideMaster>,
    pub layouts: HashMap<String, SlideLayout>,
    pub slides: Vec<Slide>,
    #[serde(skip)]
    pub media: HashMap<String, Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeData {
    pub name: String,
    pub color_scheme: HashMap<String, Rgba>,
    pub major_latin: Option<String>,
    pub major_ea: Option<String>,
    pub minor_latin: Option<String>,
    pub minor_ea: Option<String>,
    #[serde(default)]
    pub major_script_fonts: HashMap<String, String>,
    #[serde(default)]
    pub minor_script_fonts: HashMap<String, String>,
    #[serde(default)]
    pub ln_styles: Vec<PptxLine>,
    #[serde(default)]
    pub effect_styles: Vec<EffectList>,
}

impl Default for ThemeData {
    fn default() -> Self {
        let mut color_scheme = HashMap::new();
        color_scheme.insert("dk1".to_string(), Rgba::rgb(0x00, 0x00, 0x00));
        color_scheme.insert("lt1".to_string(), Rgba::rgb(0xFF, 0xFF, 0xFF));
        color_scheme.insert("dk2".to_string(), Rgba::rgb(0x44, 0x54, 0x6A));
        color_scheme.insert("lt2".to_string(), Rgba::rgb(0xE7, 0xE6, 0xE6));
        color_scheme.insert("accent1".to_string(), Rgba::rgb(0x44, 0x72, 0xC4));
        color_scheme.insert("accent2".to_string(), Rgba::rgb(0xED, 0x7D, 0x31));
        color_scheme.insert("accent3".to_string(), Rgba::rgb(0xA5, 0xA5, 0xA5));
        color_scheme.insert("accent4".to_string(), Rgba::rgb(0xFF, 0xC0, 0x00));
        color_scheme.insert("accent5".to_string(), Rgba::rgb(0x5B, 0x9B, 0xD5));
        color_scheme.insert("accent6".to_string(), Rgba::rgb(0x70, 0xAD, 0x47));
        color_scheme.insert("hlink".to_string(), Rgba::rgb(0x05, 0x63, 0xC1));
        color_scheme.insert("folHlink".to_string(), Rgba::rgb(0x95, 0x4F, 0x72));
        Self {
            name: "Office".to_string(),
            color_scheme,
            major_latin: Some("Calibri Light".to_string()),
            major_ea: Some("DengXian".to_string()),
            minor_latin: Some("Calibri".to_string()),
            minor_ea: Some("DengXian".to_string()),
            major_script_fonts: HashMap::new(),
            minor_script_fonts: HashMap::new(),
            ln_styles: Vec::new(),
            effect_styles: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SlideMaster {
    pub path: String,
    pub theme_path: Option<String>,
    pub color_map: HashMap<String, String>,
    pub background: Option<SlideBackground>,
    pub shapes: Vec<SlideElement>,
    pub title_style: TextStyleLevels,
    pub body_style: TextStyleLevels,
    pub other_style: TextStyleLevels,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideLayout {
    pub path: String,
    pub name: String,
    pub master_path: Option<String>,
    pub show_master_sp: bool,
    pub background: Option<SlideBackground>,
    pub shapes: Vec<SlideElement>,
}

impl Default for SlideLayout {
    fn default() -> Self {
        Self {
            path: String::new(),
            name: String::new(),
            master_path: None,
            show_master_sp: true,
            background: None,
            shapes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Slide {
    pub index: usize,
    pub slide_id: u32,
    pub path: String,
    pub layout_path: Option<String>,
    pub hidden: bool,
    pub show_master_sp: bool,
    pub background: Option<SlideBackground>,
    pub elements: Vec<SlideElement>,
    pub animation: SlideAnimationModel,
}

impl Default for Slide {
    fn default() -> Self {
        Self {
            index: 0,
            slide_id: 0,
            path: String::new(),
            layout_path: None,
            hidden: false,
            show_master_sp: true,
            background: None,
            elements: Vec::new(),
            animation: SlideAnimationModel::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SlideBackground {
    pub fill: Option<PptxFill>,
    pub bg_ref_color: Option<ColorSpec>,
}

// ---------------------------------------------------------------------------
// Colors, Fills, Strokes & Effects
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ColorSource {
    Srgb(Rgba),
    Scheme(String),
    Sys { val: String, last_clr: Option<Rgba> },
    Preset(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ColorTransform {
    /// Multiplier in 0.0..=1.0+ (e.g., 60000 -> 0.60)
    LumMod(f64),
    /// Offset in -1.0..=1.0 (e.g., 40000 -> 0.40)
    LumOff(f64),
    /// Absolute HSL luminance in 0.0..=1.0
    Lum(f64),
    /// DrawingML tint in 0.0..=1.0 (1.0 = unchanged, 0.0 = white)
    Tint(f64),
    /// DrawingML shade in 0.0..=1.0 (1.0 = unchanged, 0.0 = black)
    Shade(f64),
    /// Invert Linear-RGB channels (`1.0 - c`)
    Inv,
    /// Grayscale via ITU-R BT.709 luminance weights (`0.2126*R + 0.7152*G + 0.0722*B`)
    Gray,
    /// Alpha absolute / mod / off in 0.0..=1.0
    Alpha(f64),
    AlphaMod(f64),
    AlphaOff(f64),
    /// Saturation absolute / multiplier / offset
    Sat(f64),
    SatMod(f64),
    SatOff(f64),
    /// Hue absolute (degrees) / multiplier / offset (degrees)
    Hue(f64),
    HueMod(f64),
    HueOff(f64),
    /// Linear-RGB channel direct ops (`red`/`green`/`blue`, `*Mod`, `*Off`)
    Red(f64),
    RedMod(f64),
    RedOff(f64),
    Green(f64),
    GreenMod(f64),
    GreenOff(f64),
    Blue(f64),
    BlueMod(f64),
    BlueOff(f64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorSpec {
    pub source: ColorSource,
    pub transforms: Vec<ColorTransform>,
}

impl ColorSpec {
    pub fn srgb(c: Rgba) -> Self {
        Self {
            source: ColorSource::Srgb(c),
            transforms: Vec::new(),
        }
    }

    pub fn scheme(name: impl Into<String>) -> Self {
        Self {
            source: ColorSource::Scheme(name.into()),
            transforms: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PptxGradStop {
    pub pos: f64, // 0.0..=1.0
    pub color: ColorSpec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileFillProps {
    /// Horizontal offset in EMU (default 0).
    #[serde(default)]
    pub tx_emu: i64,
    /// Vertical offset in EMU (default 0).
    #[serde(default)]
    pub ty_emu: i64,
    /// Horizontal scale factor (`100000` -> `1.0`).
    #[serde(default = "default_tile_scale")]
    pub sx: f64,
    /// Vertical scale factor (`100000` -> `1.0`).
    #[serde(default = "default_tile_scale")]
    pub sy: f64,
    /// Flip mode: `"none"`, `"x"`, `"y"`, `"xy"`.
    #[serde(default = "default_tile_flip")]
    pub flip: String,
    /// Alignment: `"tl"`, `"t"`, `"tr"`, `"l"`, `"ctr"`, `"r"`, `"bl"`, `"b"`, `"br"`.
    #[serde(default = "default_tile_algn")]
    pub algn: String,
}

fn default_tile_scale() -> f64 {
    1.0
}

fn default_tile_flip() -> String {
    "none".to_string()
}

fn default_tile_algn() -> String {
    "tl".to_string()
}

impl Default for TileFillProps {
    fn default() -> Self {
        Self {
            tx_emu: 0,
            ty_emu: 0,
            sx: 1.0,
            sy: 1.0,
            flip: default_tile_flip(),
            algn: default_tile_algn(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PptxFill {
    NoFill,
    Solid(ColorSpec),
    LinearGradient {
        angle_deg: f64,
        #[serde(default)]
        scaled: bool,
        stops: Vec<PptxGradStop>,
    },
    RadialGradient {
        cx: f64,
        cy: f64,
        r: f64,
        stops: Vec<PptxGradStop>,
    },
    PathGradient {
        path: GradientPathKind,
        fill_to_rect: [f64; 4],
        stops: Vec<PptxGradStop>,
    },
    Pattern {
        preset: String,
        fg: ColorSpec,
        bg: ColorSpec,
    },
    Blip {
        media_key: String,
        #[serde(default)]
        crop: [f64; 4],
        #[serde(default = "default_blip_alpha")]
        alpha: f32,
        #[serde(default)]
        grayscale: bool,
        #[serde(default)]
        bilevel_thresh: Option<f32>,
        #[serde(default)]
        lum_bright: f32,
        #[serde(default)]
        lum_contrast: f32,
        #[serde(default)]
        clr_change: Option<Box<(ColorSpec, ColorSpec)>>,
        #[serde(default)]
        duotone: Option<Box<(ColorSpec, ColorSpec)>>,
        #[serde(default)]
        clr_repl: Option<Box<ColorSpec>>,
        #[serde(default)]
        alpha_bilevel_thresh: Option<f32>,
        #[serde(default)]
        tile: Option<Box<TileFillProps>>,
    },
}

fn default_blip_alpha() -> f32 {
    1.0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArrowEnd {
    pub kind: String,
    pub width: String,
    pub len: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PptxLine {
    pub width_emu: Option<i64>,
    pub fill: Option<PptxFill>,
    pub dash: Option<String>,
    pub cap: Option<String>,
    #[serde(default)]
    pub cmpd: Option<String>,
    #[serde(default)]
    pub align: Option<String>,
    pub head_end: Option<ArrowEnd>,
    pub tail_end: Option<ArrowEnd>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowEffect {
    pub blur_rad_emu: i64,
    pub dist_emu: i64,
    pub dir_60k: i64,
    pub color: Option<ColorSpec>,
    #[serde(default = "default_rot_with_shape")]
    pub rot_with_shape: bool,
}

fn default_rot_with_shape() -> bool {
    true
}

impl Default for ShadowEffect {
    fn default() -> Self {
        Self {
            blur_rad_emu: 0,
            dist_emu: 0,
            dir_60k: 0,
            color: None,
            rot_with_shape: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GlowEffect {
    pub rad_emu: i64,
    pub color: Option<ColorSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReflectionEffect {
    pub blur_rad_emu: i64,
    pub dist_emu: i64,
    /// Start opacity in 0.0..=1.0 (from `stA`, default 0.5)
    pub start_alpha: f32,
    /// End opacity in 0.0..=1.0 (from `endA`, default 0.0)
    pub end_alpha: f32,
    /// Fade direction in 1/60000 degrees (default 5400000 = 90 deg)
    pub fade_dir_60k: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Bevel3DEffect {
    pub width_emu: i64,
    pub height_emu: i64,
    pub highlight_color: Option<ColorSpec>,
    pub shadow_color: Option<ColorSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EffectList {
    pub outer_shadow: Option<ShadowEffect>,
    pub inner_shadow: Option<ShadowEffect>,
    pub glow: Option<GlowEffect>,
    pub soft_edge_emu: Option<i64>,
    pub has_reflection: bool,
    pub has_bevel_3d: bool,
    #[serde(default)]
    pub reflection: Option<ReflectionEffect>,
    #[serde(default)]
    pub bevel_3d: Option<Bevel3DEffect>,
    #[serde(default)]
    pub has_explicit_effect_lst: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShapeStyleRef {
    pub ln_ref_idx: Option<u32>,
    pub ln_ref_color: Option<ColorSpec>,
    pub fill_ref_idx: Option<u32>,
    pub fill_ref_color: Option<ColorSpec>,
    #[serde(default)]
    pub effect_ref_idx: Option<u32>,
    pub font_ref_idx: Option<String>,
    pub font_ref_color: Option<ColorSpec>,
}

// ---------------------------------------------------------------------------
// Transforms & Geometry
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Transform2D {
    pub off_x: i64,
    pub off_y: i64,
    pub ext_cx: i64,
    pub ext_cy: i64,
    pub ch_off_x: Option<i64>,
    pub ch_off_y: Option<i64>,
    pub ch_ext_cx: Option<i64>,
    pub ch_ext_cy: Option<i64>,
    /// Clockwise rotation in 1/60000 degree units.
    pub rot_60k: i64,
    pub flip_h: bool,
    pub flip_v: bool,
    pub has_off: bool,
    pub has_ext: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaceholderRef {
    pub ph_type: Option<String>,
    pub idx: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CustomPathCmd {
    MoveTo(f64, f64),
    LnTo(f64, f64),
    CubicBezTo((f64, f64), (f64, f64), (f64, f64)),
    QuadBezTo((f64, f64), (f64, f64)),
    ArcTo {
        w_r: f64,
        h_r: f64,
        st_ang_deg: f64,
        sw_ang_deg: f64,
    },
    Close,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CustomPath {
    pub w: Option<i64>,
    pub h: Option<i64>,
    pub fill_none: bool,
    pub stroke: bool,
    pub cmds: Vec<CustomPathCmd>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CustomFormulaCmd {
    MoveTo(String, String),
    LnTo(String, String),
    CubicBezTo((String, String), (String, String), (String, String)),
    QuadBezTo((String, String), (String, String)),
    ArcTo {
        w_r: String,
        h_r: String,
        st_ang: String,
        sw_ang: String,
    },
    Close,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CustomFormulaPath {
    pub w: Option<i64>,
    pub h: Option<i64>,
    pub fill_none: bool,
    pub stroke: bool,
    pub cmds: Vec<CustomFormulaCmd>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GeometrySpec {
    Preset {
        name: String,
        guides: Vec<(String, i64)>,
    },
    Custom {
        paths: Vec<CustomPath>,
    },
    CustomFormula {
        av_lst: Vec<(String, String)>,
        gd_lst: Vec<(String, String)>,
        paths: Vec<CustomFormulaPath>,
    },
}

impl Default for GeometrySpec {
    fn default() -> Self {
        Self::Preset {
            name: "rect".to_string(),
            guides: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Text Model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextWrap {
    #[default]
    Square,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAnchor {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextVert {
    #[default]
    Horz,
    Vert,
    EaVert,
    Vert270,
    WordArtVert,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum AutoFitMode {
    #[default]
    NoAutofit,
    SpAutoFit,
    NormAutofit {
        /// Explicit fontScale fraction (e.g., 75000 -> 0.75). None means compute dynamically.
        font_scale: Option<f64>,
        /// Explicit lnSpcReduction fraction (e.g., 20000 -> 0.20).
        ln_spc_reduction: Option<f64>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BodyProps {
    pub l_ins_emu: Option<i64>,
    pub t_ins_emu: Option<i64>,
    pub r_ins_emu: Option<i64>,
    pub b_ins_emu: Option<i64>,
    pub wrap: Option<TextWrap>,
    pub anchor: Option<TextAnchor>,
    #[serde(default)]
    pub anchor_ctr: Option<bool>,
    pub num_col: Option<usize>,
    pub spc_col_emu: Option<i64>,
    pub vert: Option<TextVert>,
    pub rot_60k: Option<i64>,
    pub autofit: Option<AutoFitMode>,
    #[serde(default)]
    pub prst_tx_warp: Option<String>,
    #[serde(default)]
    pub warp_av_lst: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
    Dist,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SpacingValue {
    /// Percentage in fraction form (e.g., 100000 -> 1.0, 150000 -> 1.5)
    Pct(f64),
    /// Explicit points (e.g., 1200 -> 12.0 pt)
    Pts(f64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BulletSpec {
    None,
    Char(String),
    AutoNum { scheme: String, start_at: usize },
    Blip { media_key: String },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabStopAlign {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabStopDef {
    pub pos_emu: i64,
    pub align: TabStopAlign,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunProps {
    pub size_hundredths_pt: Option<i32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    #[serde(default)]
    pub underline_style: Option<String>,
    #[serde(default)]
    pub underline_color: Option<ColorSpec>,
    #[serde(default)]
    pub strike: Option<String>,
    /// Capitalization mode (`"all"` = ALL CAPS, `"small"` = Small Caps, `"none"`).
    #[serde(default)]
    pub cap: Option<String>,
    /// Character spacing in 1/100 pt (e.g. 300 = 3.0 pt)
    pub spc_hundredths_pt: Option<i32>,
    /// Minimum font size for pair kerning in 1/100 pt (`0` disables kerning; e.g. `1200` = 12 pt).
    #[serde(default)]
    pub kern_hundredths_pt: Option<i32>,
    pub baseline_pct: Option<i32>,
    pub latin_font: Option<String>,
    pub ea_font: Option<String>,
    pub cs_font: Option<String>,
    pub color: Option<ColorSpec>,
    /// Optional rich text fill (`<a:gradFill>` / `<a:pattFill>`) for WordArt & gradient headings.
    #[serde(default)]
    pub fill: Option<PptxFill>,
    /// Optional text glyph outline (`<a:rPr><a:ln>`) for WordArt stroked headings.
    #[serde(default)]
    pub outline: Option<PptxLine>,
    /// Optional per-run text effects (`<a:rPr><a:effectLst>`: outerShdw, innerShdw, glow, softEdge, reflection).
    #[serde(default)]
    pub effects: Option<EffectList>,
    pub lang: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParaProps {
    pub lvl: Option<usize>,
    pub algn: Option<TextAlign>,
    pub mar_l_emu: Option<i64>,
    pub mar_r_emu: Option<i64>,
    pub indent_emu: Option<i64>,
    pub ln_spc: Option<SpacingValue>,
    pub spc_bef: Option<SpacingValue>,
    pub spc_aft: Option<SpacingValue>,
    pub bullet: Option<BulletSpec>,
    pub bullet_font: Option<String>,
    pub bullet_color: Option<ColorSpec>,
    #[serde(default)]
    pub tab_stops: Vec<TabStopDef>,
    #[serde(default)]
    pub def_tab_sz_emu: Option<i64>,
    pub def_rpr: RunProps,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TextStyleLevels {
    pub def_ppr: Option<ParaProps>,
    /// 0-indexed levels (`lvl1pPr` -> index 0 .. `lvl9pPr` -> index 8).
    pub levels: HashMap<usize, ParaProps>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TextRun {
    pub text: String,
    pub rpr: RunProps,
    pub is_break: bool,
    #[serde(default)]
    pub is_tab: bool,
    #[serde(default)]
    pub field_type: Option<String>,
    #[serde(default)]
    pub math: Option<OmmlNode>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TextParagraph {
    pub ppr: ParaProps,
    pub runs: Vec<TextRun>,
    pub end_rpr: RunProps,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TextBody {
    pub body_pr: BodyProps,
    pub lst_style: TextStyleLevels,
    pub paragraphs: Vec<TextParagraph>,
}

// ---------------------------------------------------------------------------
// Slide Elements
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShapeNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    pub placeholder: Option<PlaceholderRef>,
    pub xfrm: Transform2D,
    pub geometry: Option<GeometrySpec>,
    pub fill: Option<PptxFill>,
    pub line: Option<PptxLine>,
    pub effects: EffectList,
    pub style: Option<ShapeStyleRef>,
    pub text_body: Option<TextBody>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConnectorNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    pub xfrm: Transform2D,
    pub geometry: GeometrySpec,
    pub line: Option<PptxLine>,
    pub style: Option<ShapeStyleRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Audio,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PictureNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    pub placeholder: Option<PlaceholderRef>,
    pub xfrm: Transform2D,
    pub geometry: Option<GeometrySpec>,
    pub media_key: String,
    /// `[left, top, right, bottom]` crop fractions (negative values preserved for inward padding)
    pub src_rect: [f64; 4],
    /// Opacity in 0.0..=1.0 (from `a:alphaModFix amt`)
    pub alpha: f32,
    pub grayscale: bool,
    /// Optional `<a:biLevel thresh="..."/>` luminance threshold in `0.0..=1.0`.
    #[serde(default)]
    pub bilevel_thresh: Option<f32>,
    /// `<a:lum bright="..." contrast="..."/>` adjustments in `-1.0..=1.0`.
    #[serde(default)]
    pub lum_bright: f32,
    #[serde(default)]
    pub lum_contrast: f32,
    /// Optional `<a:clrChange><a:clrFrom/><a:clrTo/></a:clrChange>` ("Set Transparent Color").
    #[serde(default)]
    pub clr_change: Option<(ColorSpec, ColorSpec)>,
    /// Optional `<a:duotone>` (shadows color, highlights color).
    #[serde(default)]
    pub duotone: Option<(ColorSpec, ColorSpec)>,
    /// Optional `<a:clrRepl>` solid color replacement target.
    #[serde(default)]
    pub clr_repl: Option<ColorSpec>,
    /// Optional `<a:alphaBiLevel thresh="..."/>` alpha threshold in `0.0..=1.0`.
    #[serde(default)]
    pub alpha_bilevel_thresh: Option<f32>,
    /// Optional `<a:tile>` tiled image fill properties.
    #[serde(default)]
    pub tile: Option<TileFillProps>,
    pub line: Option<PptxLine>,
    pub effects: EffectList,
    /// Optional embedded media indicator (`<a:videoFile>`, `<a:audioFile>`, `<p14:media>`).
    #[serde(default)]
    pub media_kind: Option<MediaKind>,
}

impl Default for PictureNode {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            hidden: false,
            placeholder: None,
            xfrm: Transform2D::default(),
            geometry: None,
            media_key: String::new(),
            src_rect: [0.0; 4],
            alpha: 1.0,
            grayscale: false,
            bilevel_thresh: None,
            lum_bright: 0.0,
            lum_contrast: 0.0,
            clr_change: None,
            duotone: None,
            clr_repl: None,
            alpha_bilevel_thresh: None,
            tile: None,
            line: None,
            effects: EffectList::default(),
            media_kind: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    pub xfrm: Transform2D,
    pub children: Vec<SlideElement>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableCell {
    pub grid_span: usize,
    pub row_span: usize,
    pub h_merge: bool,
    pub v_merge: bool,
    pub text_body: TextBody,
    pub fill: Option<PptxFill>,
    pub mar_l_emu: Option<i64>,
    pub mar_r_emu: Option<i64>,
    pub mar_t_emu: Option<i64>,
    pub mar_b_emu: Option<i64>,
    pub anchor: Option<TextAnchor>,
    pub ln_l: Option<PptxLine>,
    pub ln_r: Option<PptxLine>,
    pub ln_t: Option<PptxLine>,
    pub ln_b: Option<PptxLine>,
    #[serde(default)]
    pub ln_tl_to_br: Option<PptxLine>,
    #[serde(default)]
    pub ln_bl_to_tr: Option<PptxLine>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableRow {
    pub height_emu: i64,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TablePartStyle {
    pub fill: Option<PptxFill>,
    pub tc_bdr_l: Option<PptxLine>,
    pub tc_bdr_r: Option<PptxLine>,
    pub tc_bdr_t: Option<PptxLine>,
    pub tc_bdr_b: Option<PptxLine>,
    pub tc_bdr_inside_h: Option<PptxLine>,
    pub tc_bdr_inside_v: Option<PptxLine>,
    #[serde(default)]
    pub tc_bdr_tl2br: Option<PptxLine>,
    #[serde(default)]
    pub tc_bdr_bl2tr: Option<PptxLine>,
    pub text_color: Option<ColorSpec>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableStyleDef {
    pub style_id: String,
    pub style_name: String,
    pub whole_tbl: Option<TablePartStyle>,
    pub band1_h: Option<TablePartStyle>,
    pub band2_h: Option<TablePartStyle>,
    pub band1_v: Option<TablePartStyle>,
    pub band2_v: Option<TablePartStyle>,
    pub first_col: Option<TablePartStyle>,
    pub last_col: Option<TablePartStyle>,
    pub first_row: Option<TablePartStyle>,
    pub last_row: Option<TablePartStyle>,
    #[serde(default)]
    pub nw_cell: Option<TablePartStyle>,
    #[serde(default)]
    pub ne_cell: Option<TablePartStyle>,
    #[serde(default)]
    pub sw_cell: Option<TablePartStyle>,
    #[serde(default)]
    pub se_cell: Option<TablePartStyle>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    pub xfrm: Transform2D,
    pub grid_cols_emu: Vec<i64>,
    pub rows: Vec<TableRow>,
    pub first_row: bool,
    pub band_row: bool,
    #[serde(default)]
    pub style_id: Option<String>,
    #[serde(default)]
    pub last_row: bool,
    #[serde(default)]
    pub first_col: bool,
    #[serde(default)]
    pub last_col: bool,
    #[serde(default)]
    pub band_col: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChartNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    pub xfrm: Transform2D,
    pub chart_path: String,
    #[serde(default)]
    pub bg_image_path: Option<String>,
    pub model: ChartModel,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmartArtNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    pub xfrm: Transform2D,
    pub drawing_path: Option<String>,
    pub fallback_elements: Vec<SlideElement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SlideElement {
    Shape(Box<ShapeNode>),
    Picture(Box<PictureNode>),
    Group(Box<GroupNode>),
    Connector(Box<ConnectorNode>),
    Table(Box<TableNode>),
    Chart(Box<ChartNode>),
    SmartArt(Box<SmartArtNode>),
}

// ---------------------------------------------------------------------------
// Animations & Slide Transitions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationEffect {
    pub preset_class: Option<String>,
    pub preset_id: Option<u32>,
    pub preset_subtype: Option<u32>,
    pub node_type: Option<String>,
    pub filter: Option<String>,
    pub transition: Option<String>,
    pub dur_ms: Option<u32>,
    pub delay_ms: Option<u32>,
    pub target_spid: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlideAnimationModel {
    pub transition_kind: Option<String>,
    pub transition_speed: Option<String>,
    pub transition_dur_ms: Option<u32>,
    pub advance_on_click: Option<bool>,
    pub advance_after_ms: Option<u32>,
    pub effects: Vec<AnimationEffect>,
}

// ---------------------------------------------------------------------------
// Layout Output & Quantitative Diff Metadata
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaidOutChar {
    pub text: String,
    pub font: String,
    pub size_pt: f64,
    pub x_pt: f64,
    pub y_baseline_pt: f64,
    pub adv_pt: f64,
    pub rot_deg: f64,
    pub color_rgb: [u8; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaidOutTextLine {
    pub shape_id: String,
    pub text: String,
    pub x_start_pt: f64,
    pub x_end_pt: f64,
    pub y_baseline_pt: f64,
    pub max_font_size_pt: f64,
    pub rot_deg: f64,
    pub font_scale: f64,
    pub chars: Vec<LaidOutChar>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaidOutShapeSummary {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub bbox_pt: [f64; 4],
    pub width_pt: f64,
    pub height_pt: f64,
    pub fill_rgb: Option<[u8; 3]>,
    pub fill_alpha: Option<u8>,
    pub stroke_rgb: Option<[u8; 3]>,
    pub stroke_width_pt: Option<f64>,
    pub path_ops_count: usize,
    pub font_scale: Option<f64>,
    pub ln_spc_reduction: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaidOutImageSummary {
    pub id: String,
    pub name: String,
    pub media_key: String,
    pub bbox_pt: [f64; 4],
    pub width_pt: f64,
    pub height_pt: f64,
    pub crop: [f64; 4],
    pub alpha: f32,
    pub grayscale: bool,
    pub has_clip_mask: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaidOutTableSummary {
    pub id: String,
    pub name: String,
    pub bbox_pt: [f64; 4],
    pub row_count: usize,
    pub col_count: usize,
    pub col_widths_pt: Vec<f64>,
    pub row_heights_pt: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaidOutChartSummary {
    pub id: String,
    pub name: String,
    pub bbox_pt: [f64; 4],
    pub title: Option<String>,
    pub primary_kind: String,
    pub series_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideLayoutSummary {
    pub slide_index: usize,
    pub slide_id: u32,
    pub scene_page_index: Option<usize>,
    pub name: String,
    pub hidden: bool,
    pub width_pt: f64,
    pub height_pt: f64,
    pub background_rgb: Option<[u8; 3]>,
    pub shape_count: usize,
    pub line_count: usize,
    pub char_count: usize,
    pub image_count: usize,
    pub shapes: Vec<LaidOutShapeSummary>,
    pub lines: Vec<LaidOutTextLine>,
    pub images: Vec<LaidOutImageSummary>,
    pub tables: Vec<LaidOutTableSummary>,
    pub charts: Vec<LaidOutChartSummary>,
    pub animation: SlideAnimationModel,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PptxLayoutResult {
    pub scene: SceneDocument,
    pub slides_meta: Vec<SlideLayoutSummary>,
}
