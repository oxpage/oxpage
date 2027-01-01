//! # oxpage
//!
//! Pure-Rust, zero-AGPL Office document layout and rendering engine.
//!
//! Parse, lay out, and render **DOCX, PPTX, XLSX, CSV/TSV, and legacy Office (`.doc`, `.xls`, `.ppt`)**
//! documents to **SVG**, **PNG (`tiny-skia`)**, and **vector PDF 1.7** with no LibreOffice or external runtime.
//!
//! ## Quick Start
//!
//! ```rust
//! let csv = b"Region,Q1,Q2\nEast,1200,1450\nWest,980,1120\n";
//! let mut doc = oxpage::from_bytes("sales.csv", csv)?;
//!
//! assert_eq!(doc.kind(), oxpage::DocumentKind::Xlsx);
//! assert!(doc.page_count() >= 1);
//!
//! let svg = doc.render_svg(0)?;
//! assert!(svg.contains("<svg"));
//!
//! let pdf = doc.to_pdf_bytes()?;
//! assert!(pdf.starts_with(b"%PDF-1.7"));
//! # Ok::<(), oxpage::OxPageError>(())
//! ```
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub use oxpage_docx as docx;
pub use oxpage_font as font;
pub use oxpage_legacy as legacy;
pub use oxpage_model as model;
pub use oxpage_pagination as pagination;
pub use oxpage_pptx as pptx;
pub use oxpage_render as render;
pub use oxpage_xlsx as xlsx;

use oxpage_font::SharedFontManager;
use oxpage_legacy::{LegacyError, UnifiedDocument, load_document};
use oxpage_model::{LayoutDocument, SceneDocument};
use oxpage_pagination::paginate_document;
use oxpage_pptx::{PptxLayoutOptions, layout_presentation_with_options};
use oxpage_render::{
    render_layout_pages_pdf, render_page_png, render_page_svg, render_scene_pages_pdf,
    render_scene_png, render_scene_svg_with_media,
};
use oxpage_xlsx::{Workbook, evaluate_workbook, layout_viewport, layout_workbook_print};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Unified error type for high-level `oxpage` operations.
#[derive(Debug, Error)]
pub enum OxPageError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("document decode error: {0}")]
    Decode(#[from] LegacyError),
    #[error("page index {index} out of range (total pages: {total})")]
    PageOutOfRange { index: usize, total: usize },
    #[error("unsupported operation for document kind: {0}")]
    UnsupportedOperation(String),
    #[error("render error: {0}")]
    Render(String),
}

/// High-level document family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentKind {
    Docx,
    Pptx,
    Xlsx,
}

impl DocumentKind {
    /// Lowercase identifier string (`"docx"`, `"pptx"`, or `"xlsx"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Pptx => "pptx",
            Self::Xlsx => "xlsx",
        }
    }
}

/// Per-page physical dimension summary in typographic points (`1 pt = 1/72 in`).
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub index: usize,
    pub width_pt: f64,
    pub height_pt: f64,
}

/// Structured metadata summary returned by [`Document::info`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentInfo {
    pub kind: DocumentKind,
    pub page_count: usize,
    pub pages: Vec<PageInfo>,
    pub sheet_names: Vec<String>,
}

/// Options controlling document opening and layout.
#[derive(Debug, Clone, Default)]
pub struct OpenOptions {
    /// Optional password for Standard/Agile encrypted OOXML documents.
    pub password: Option<String>,
    /// When `true`, include hidden slides (`show="0"`) when rendering PPTX decks.
    pub include_hidden_slides: bool,
    /// When `true`, force full formula recalculation even when cached formula values exist.
    pub force_recalc_formulas: bool,
}

/// Reusable engine holding loaded system and custom fonts across multiple documents.
pub struct Engine {
    fonts: SharedFontManager,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    /// Create a new engine initialized with discovered system fonts.
    pub fn new() -> Self {
        Self {
            fonts: SharedFontManager::system(),
        }
    }

    /// Create an engine with an empty font registry (useful for sandboxed or custom-font-only runs).
    pub fn new_empty() -> Self {
        Self {
            fonts: SharedFontManager::empty(),
        }
    }

    /// Load all TrueType/OpenType font files from a directory.
    pub fn load_font_dir(&mut self, dir: impl AsRef<Path>) -> &mut Self {
        self.fonts.load_font_dir(dir.as_ref());
        self
    }

    /// Register raw TTF/OTF/TTC font bytes directly in memory.
    pub fn load_font_bytes(&mut self, bytes: Vec<u8>) -> &mut Self {
        self.fonts.load_font_bytes(bytes);
        self
    }

    /// Number of font faces currently loaded in this engine.
    pub fn font_face_count(&self) -> usize {
        self.fonts.face_count()
    }

    /// Open a document from a filesystem path.
    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<Document, OxPageError> {
        self.open_with_options(path, &OpenOptions::default())
    }

    /// Open a document from a filesystem path with explicit [`OpenOptions`].
    pub fn open_with_options(
        &mut self,
        path: impl AsRef<Path>,
        options: &OpenOptions,
    ) -> Result<Document, OxPageError> {
        let p = path.as_ref();
        let bytes = fs::read(p)?;
        let filename = p.file_name().and_then(|n| n.to_str()).unwrap_or("document");
        self.from_bytes_with_options(filename, &bytes, options)
    }

    /// Parse and lay out an in-memory document buffer.
    pub fn from_bytes(&mut self, filename: &str, bytes: &[u8]) -> Result<Document, OxPageError> {
        self.from_bytes_with_options(filename, bytes, &OpenOptions::default())
    }

    /// Parse and lay out an in-memory document buffer with explicit [`OpenOptions`].
    pub fn from_bytes_with_options(
        &mut self,
        filename: &str,
        bytes: &[u8],
        options: &OpenOptions,
    ) -> Result<Document, OxPageError> {
        let unified = load_document(filename, bytes, options.password.as_deref())?;
        let state = self.fonts.with_write(|fm| match unified {
            UnifiedDocument::Docx(doc) => {
                let media = doc.media.clone();
                let layout = paginate_document(&doc, fm);
                DocumentState::Docx { layout, media }
            }
            UnifiedDocument::Pptx(pres) => {
                let res = layout_presentation_with_options(
                    &pres,
                    fm,
                    PptxLayoutOptions {
                        include_hidden_slides: options.include_hidden_slides,
                    },
                );
                DocumentState::Pptx { scene: res.scene }
            }
            UnifiedDocument::Xlsx(mut wb) => {
                evaluate_workbook(&mut wb, options.force_recalc_formulas);
                let sheet_names = wb.sheets.iter().map(|s| s.name.clone()).collect();
                let res = layout_workbook_print(&wb, fm);
                DocumentState::Xlsx {
                    workbook: Box::new(wb),
                    scene: res.scene,
                    sheet_names,
                }
            }
        });

        Ok(Document {
            state,
            fonts: self.fonts.clone(),
        })
    }
}

enum DocumentState {
    Docx {
        layout: LayoutDocument,
        media: HashMap<String, Vec<u8>>,
    },
    Pptx {
        scene: SceneDocument,
    },
    Xlsx {
        workbook: Box<Workbook>,
        scene: SceneDocument,
        sheet_names: Vec<String>,
    },
}

/// Parsed and laid-out document ready for SVG, PNG, viewport, or vector PDF rendering.
pub struct Document {
    state: DocumentState,
    fonts: SharedFontManager,
}

impl Document {
    /// Load an additional font directory used during PNG/PDF glyph rasterization.
    pub fn load_font_dir(&mut self, dir: impl AsRef<Path>) -> &mut Self {
        self.fonts.load_font_dir(dir.as_ref());
        self
    }

    /// Document family (`Docx`, `Pptx`, or `Xlsx`).
    pub fn kind(&self) -> DocumentKind {
        match &self.state {
            DocumentState::Docx { .. } => DocumentKind::Docx,
            DocumentState::Pptx { .. } => DocumentKind::Pptx,
            DocumentState::Xlsx { .. } => DocumentKind::Xlsx,
        }
    }

    /// Total paginated page or slide count.
    pub fn page_count(&self) -> usize {
        match &self.state {
            DocumentState::Docx { layout, .. } => layout.pages.len(),
            DocumentState::Pptx { scene } => scene.pages.len(),
            DocumentState::Xlsx { scene, .. } => scene.pages.len(),
        }
    }

    /// Worksheet names (non-empty for spreadsheet / CSV documents).
    pub fn sheet_names(&self) -> &[String] {
        match &self.state {
            DocumentState::Xlsx { sheet_names, .. } => sheet_names,
            _ => &[],
        }
    }

    /// Return structured page & sheet metadata.
    pub fn info(&self) -> DocumentInfo {
        let pages = match &self.state {
            DocumentState::Docx { layout, .. } => layout
                .pages
                .iter()
                .enumerate()
                .map(|(index, p)| PageInfo {
                    index,
                    width_pt: p.width_pt,
                    height_pt: p.height_pt,
                })
                .collect(),
            DocumentState::Pptx { scene } | DocumentState::Xlsx { scene, .. } => scene
                .pages
                .iter()
                .enumerate()
                .map(|(index, p)| PageInfo {
                    index,
                    width_pt: p.width_pt,
                    height_pt: p.height_pt,
                })
                .collect(),
        };

        DocumentInfo {
            kind: self.kind(),
            page_count: self.page_count(),
            pages,
            sheet_names: self.sheet_names().to_vec(),
        }
    }

    /// Render a 0-indexed page or slide to a standalone SVG string (with embedded images).
    pub fn render_svg(&self, page_index: usize) -> Result<String, OxPageError> {
        let total = self.page_count();
        match &self.state {
            DocumentState::Docx { layout, .. } => {
                let page = layout
                    .pages
                    .get(page_index)
                    .ok_or(OxPageError::PageOutOfRange {
                        index: page_index,
                        total,
                    })?;
                Ok(render_page_svg(page))
            }
            DocumentState::Pptx { scene } | DocumentState::Xlsx { scene, .. } => {
                let page = scene
                    .pages
                    .get(page_index)
                    .ok_or(OxPageError::PageOutOfRange {
                        index: page_index,
                        total,
                    })?;
                Ok(render_scene_svg_with_media(page, &scene.media))
            }
        }
    }

    /// Render a 0-indexed page or slide to PNG bytes at `dpi` (clamped to `36..=300`).
    pub fn render_png(&mut self, page_index: usize, dpi: f64) -> Result<Vec<u8>, OxPageError> {
        let total = self.page_count();
        let clamped_dpi = dpi.clamp(36.0, 300.0);
        self.fonts.with_write(|fm| match &self.state {
            DocumentState::Docx { layout, .. } => {
                let page = layout
                    .pages
                    .get(page_index)
                    .ok_or(OxPageError::PageOutOfRange {
                        index: page_index,
                        total,
                    })?;
                render_page_png(page, clamped_dpi, fm)
                    .ok_or_else(|| OxPageError::Render("PNG rasterization failed".into()))
            }
            DocumentState::Pptx { scene } | DocumentState::Xlsx { scene, .. } => {
                let page = scene
                    .pages
                    .get(page_index)
                    .ok_or(OxPageError::PageOutOfRange {
                        index: page_index,
                        total,
                    })?;
                render_scene_png(page, &scene.media, clamped_dpi, fm)
                    .ok_or_else(|| OxPageError::Render("PNG rasterization failed".into()))
            }
        })
    }

    /// Render a virtual-scrolled viewport of a spreadsheet sheet to SVG.
    pub fn render_sheet_viewport_svg(
        &mut self,
        sheet_index: usize,
        scroll_x: f64,
        scroll_y: f64,
        width_pt: f64,
        height_pt: f64,
    ) -> Result<String, OxPageError> {
        self.fonts.with_write(|fm| match &self.state {
            DocumentState::Xlsx {
                workbook, scene, ..
            } => {
                let page = layout_viewport(
                    workbook,
                    sheet_index,
                    scroll_x,
                    scroll_y,
                    width_pt,
                    height_pt,
                    fm,
                );
                Ok(render_scene_svg_with_media(&page, &scene.media))
            }
            _ => Err(OxPageError::UnsupportedOperation(
                "render_sheet_viewport_svg is only supported for spreadsheet documents".into(),
            )),
        })
    }

    /// Export all pages or slides to a pure-Rust vector PDF 1.7 byte buffer.
    pub fn to_pdf_bytes(&mut self) -> Result<Vec<u8>, OxPageError> {
        self.fonts.with_write(|fm| match &self.state {
            DocumentState::Docx { layout, media } => {
                render_layout_pages_pdf(&layout.pages, media, fm).map_err(OxPageError::Render)
            }
            DocumentState::Pptx { scene } | DocumentState::Xlsx { scene, .. } => {
                render_scene_pages_pdf(&scene.pages, &scene.media, fm).map_err(OxPageError::Render)
            }
        })
    }

    /// Export the document directly to a `.pdf` file on disk.
    pub fn export_pdf(&mut self, output_path: impl AsRef<Path>) -> Result<(), OxPageError> {
        let p = output_path.as_ref();
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let pdf = self.to_pdf_bytes()?;
        fs::write(p, pdf)?;
        Ok(())
    }

    /// Render all pages/slides as numbered PNG files (`page_001.png`, ...) inside `out_dir`.
    pub fn export_pngs(
        &mut self,
        out_dir: impl AsRef<Path>,
        dpi: f64,
    ) -> Result<Vec<PathBuf>, OxPageError> {
        let dir = out_dir.as_ref();
        fs::create_dir_all(dir)?;
        let count = self.page_count();
        let mut written = Vec::with_capacity(count);
        for idx in 0..count {
            let png = self.render_png(idx, dpi)?;
            let target = dir.join(format!("page_{:03}.png", idx + 1));
            fs::write(&target, png)?;
            written.push(target);
        }
        Ok(written)
    }

    /// Render all pages/slides as numbered SVG files (`page_001.svg`, ...) inside `out_dir`.
    pub fn export_svgs(&self, out_dir: impl AsRef<Path>) -> Result<Vec<PathBuf>, OxPageError> {
        let dir = out_dir.as_ref();
        fs::create_dir_all(dir)?;
        let count = self.page_count();
        let mut written = Vec::with_capacity(count);
        for idx in 0..count {
            let svg = self.render_svg(idx)?;
            let target = dir.join(format!("page_{:03}.svg", idx + 1));
            fs::write(&target, svg)?;
            written.push(target);
        }
        Ok(written)
    }
}

/// Convenience function: open and lay out any supported Office document from a file path.
pub fn open(path: impl AsRef<Path>) -> Result<Document, OxPageError> {
    Engine::new().open(path)
}

/// Convenience function: parse and lay out an in-memory document buffer.
pub fn from_bytes(filename: &str, bytes: &[u8]) -> Result<Document, OxPageError> {
    Engine::new().from_bytes(filename, bytes)
}

/// Convenience function: parse and lay out an encrypted or password-protected document buffer.
pub fn from_bytes_with_password(
    filename: &str,
    bytes: &[u8],
    password: &str,
) -> Result<Document, OxPageError> {
    Engine::new().from_bytes_with_options(
        filename,
        bytes,
        &OpenOptions {
            password: Some(password.to_string()),
            ..OpenOptions::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facade_opens_csv_and_exports_svg_png_and_pdf() {
        let csv = b"Quarter,Revenue,Margin\nQ1,120000,32%\nQ2,145000,35%\n";
        let mut doc = from_bytes("summary.csv", csv).expect("open csv");
        let info = doc.info();
        assert_eq!(info.kind, DocumentKind::Xlsx);
        assert!(info.page_count >= 1);
        assert_eq!(info.sheet_names.len(), 1);

        let svg = doc.render_svg(0).expect("svg");
        assert!(svg.contains("<svg") && svg.contains("Quarter"));

        let png = doc.render_png(0, 96.0).expect("png");
        assert!(png.starts_with(b"\x89PNG"));

        let pdf = doc.to_pdf_bytes().expect("pdf");
        assert!(pdf.starts_with(b"%PDF-1.7"));
    }

    fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            for (path, data) in files {
                zip.start_file(*path, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn golden_suite_end_to_end_docx_pptx_xlsx_svg_png_pdf() {
        // 1. DOCX golden: diagonal VML watermark + vertical tbRl table cell + embedded ChartEx
        let docx_bytes = build_zip(&[
            (
                "word/_rels/document.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                  <Relationship Id="rIdHdr" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
                  <Relationship Id="rIdCh" Type="http://schemas.microsoft.com/office/2014/relationships/chartEx" Target="charts/chartEx1.xml"/>
                </Relationships>"#,
            ),
            (
                "word/header1.xml",
                r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml">
                  <w:p><w:r><w:pict>
                    <v:shape style="position:absolute;width:400pt;height:100pt;rotation:315;z-index:-100;mso-position-horizontal:center;mso-position-vertical:center" fillcolor="silver" stroked="f">
                      <v:fill opacity=".4"/>
                      <v:textpath style="font-family:SimSun;font-size:1pt" string="OXPAGE GOLDEN"/>
                    </v:shape>
                  </w:pict></w:r></w:p>
                </w:hdr>"#
                    .as_bytes(),
            ),
            (
                "word/charts/chartEx1.xml",
                br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
                  <cx:chartData><cx:data id="0">
                    <cx:strDim type="cat"><cx:lvl ptCount="3"><cx:pt idx="0">Start</cx:pt><cx:pt idx="1">Gain</cx:pt><cx:pt idx="2">Total</cx:pt></cx:lvl></cx:strDim>
                    <cx:numDim type="val"><cx:lvl ptCount="3"><cx:pt idx="0">50</cx:pt><cx:pt idx="1">30</cx:pt><cx:pt idx="2">80</cx:pt></cx:lvl></cx:numDim>
                  </cx:data></cx:chartData>
                  <cx:chart><cx:plotArea><cx:plotAreaRegion><cx:series layoutId="waterfall"><cx:dataId val="0"/></cx:series></cx:plotAreaRegion></cx:plotArea></cx:chart>
                </cx:chartSpace>"#,
            ),
            (
                "word/document.xml",
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                              xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                              xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                              xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
                  <w:body>
                    <w:p><w:r><w:t>Golden Report</w:t></w:r></w:p>
                    <w:tbl><w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="2880"/></w:tblGrid>
                      <w:tr>
                        <w:tc><w:tcPr><w:textDirection w:val="tbRl"/></w:tcPr><w:p><w:r><w:t>审批意见</w:t></w:r></w:p></w:tc>
                        <w:tc><w:p><w:r><w:t>Approved</w:t></w:r></w:p></w:tc>
                      </w:tr>
                    </w:tbl>
                    <w:p><w:r><w:drawing><wp:inline><wp:extent cx="3657600" cy="1828800"/>
                      <a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2014/chartex"><cx:chart r:id="rIdCh"/></a:graphicData></a:graphic>
                    </wp:inline></w:drawing></w:r></w:p>
                    <w:sectPr><w:headerReference w:type="default" r:id="rIdHdr"/></w:sectPr>
                  </w:body>
                </w:document>"#
                    .as_bytes(),
            ),
        ]);
        let mut docx = from_bytes("golden.docx", &docx_bytes).expect("open golden docx");
        let docx_svg = docx.render_svg(0).expect("docx svg");
        assert!(docx_svg.contains("<svg") && docx_svg.contains("OXPAGE GOLDEN"));
        assert!(
            docx.render_png(0, 72.0)
                .expect("docx png")
                .starts_with(b"\x89PNG")
        );
        assert!(
            docx.to_pdf_bytes()
                .expect("docx pdf")
                .starts_with(b"%PDF-1.7")
        );

        // 2. PPTX golden: gradient WordArt + outline + shadow/glow + ChartEx Funnel
        let pptx_bytes = build_zip(&[
            (
                "ppt/presentation.xml",
                br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdCh" Type="http://schemas.microsoft.com/office/2014/relationships/chartEx" Target="../charts/chartEx1.xml"/></Relationships>"#,
            ),
            (
                "ppt/charts/chartEx1.xml",
                br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
                  <cx:chartData><cx:data id="0">
                    <cx:strDim type="cat"><cx:lvl ptCount="3"><cx:pt idx="0">Visits</cx:pt><cx:pt idx="1">Trials</cx:pt><cx:pt idx="2">Paid</cx:pt></cx:lvl></cx:strDim>
                    <cx:numDim type="val"><cx:lvl ptCount="3"><cx:pt idx="0">1000</cx:pt><cx:pt idx="1">350</cx:pt><cx:pt idx="2">90</cx:pt></cx:lvl></cx:numDim>
                  </cx:data></cx:chartData>
                  <cx:chart><cx:plotArea><cx:plotAreaRegion><cx:series layoutId="funnel"><cx:dataId val="0"/></cx:series></cx:plotAreaRegion></cx:plotArea></cx:chart>
                </cx:chartSpace>"#,
            ),
            (
                "ppt/slides/slide1.xml",
                br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
                  <p:cSld>
                    <p:bg><p:bgPr><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="F8FAFC"/></a:gs><a:gs pos="100000"><a:srgbClr val="EFF6FF"/></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill><a:effectLst/></p:bgPr></p:bg>
                    <p:spTree>
                    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
                    <p:sp>
                      <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
                      <p:spPr><a:xfrm><a:off x="457200" y="228600"/><a:ext cx="8229600" cy="914400"/></a:xfrm><a:prstGeom prst="rect"/></p:spPr>
                      <p:txBody><a:bodyPr/><a:p><a:r>
                        <a:rPr sz="3600" b="1">
                          <a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="1D4ED8"/></a:gs><a:gs pos="100000"><a:srgbClr val="059669"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill>
                          <a:ln w="9525"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:ln>
                          <a:effectLst><a:outerShdw blurRad="25400" dist="19050" dir="2700000"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst>
                        </a:rPr>
                        <a:t>Q4 Growth</a:t>
                      </a:r></a:p></p:txBody>
                    </p:sp>
                    <p:graphicFrame>
                      <p:nvGraphicFramePr><p:cNvPr id="3" name="Funnel"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
                      <p:xfrm><a:off x="914400" y="1371600"/><a:ext cx="7315200" cy="3200400"/></p:xfrm>
                      <a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2014/chartex"><cx:chart r:id="rIdCh"/></a:graphicData></a:graphic>
                    </p:graphicFrame>
                  </p:spTree></p:cSld>
                </p:sld>"#,
            ),
        ]);
        let mut pptx = from_bytes("golden.pptx", &pptx_bytes).expect("open golden pptx");
        let pptx_svg = pptx.render_svg(0).expect("pptx svg");
        assert!(pptx_svg.contains("<svg") && pptx_svg.contains("linearGradient"));
        assert!(
            pptx.render_png(0, 72.0)
                .expect("pptx png")
                .starts_with(b"\x89PNG")
        );
        assert!(
            pptx.to_pdf_bytes()
                .expect("pptx pdf")
                .starts_with(b"%PDF-1.7")
        );

        // 3. XLSX golden: Excel 365 formulas + uncached ChartEx + rich header/footer
        let xlsx_bytes = build_zip(&[
            (
                "xl/workbook.xml",
                br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="KPI" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                  <sheetData>
                    <row r="1"><c r="A1"><v>10</v></c><c r="B1"><v>20</v></c></row>
                    <row r="2"><c r="A2"><v>30</v></c><c r="B2"><v>40</v></c></row>
                    <row r="3"><c r="A3"><f>_xlfn.PERCENTOF(A1:B1, A1:B2)</f></c><c r="B3"><f>ARRAYTOTEXT(TAKE(A1:B2, 1), 0)</f></c></row>
                  </sheetData>
                  <headerFooter><oddHeader>&amp;L&amp;B&amp;A&amp;RPage &amp;P / &amp;N</oddHeader></headerFooter>
                </worksheet>"#,
            ),
        ]);
        let mut xlsx = from_bytes("golden.xlsx", &xlsx_bytes).expect("open golden xlsx");
        let xlsx_svg = xlsx.render_svg(0).expect("xlsx svg");
        assert!(
            xlsx_svg.contains("<svg") && xlsx_svg.contains("0.3") && xlsx_svg.contains("10, 20")
        );
        assert!(
            xlsx.render_png(0, 72.0)
                .expect("xlsx png")
                .starts_with(b"\x89PNG")
        );
        assert!(
            xlsx.to_pdf_bytes()
                .expect("xlsx pdf")
                .starts_with(b"%PDF-1.7")
        );
    }
}
