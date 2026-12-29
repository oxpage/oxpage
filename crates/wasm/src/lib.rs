//! WebAssembly bindings exposing stateful multi-format document parsing, layout JSON,
//! media-embedded SVG rendering, `tiny-skia` PNG rasterization, and pure-Rust vector PDF export.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use oxpage_docx::parse_docx_bytes;
use oxpage_font::FontManager;
use oxpage_legacy::{UnifiedDocument, load_document};
use oxpage_model::{LayoutDocument, SceneDocument};
use oxpage_pagination::paginate_document;
use oxpage_pptx::{layout_presentation, parse_pptx_bytes};
use oxpage_render::{
    render_layout_pages_pdf, render_page_png, render_page_svg, render_scene_pages_pdf,
    render_scene_png, render_scene_svg, render_scene_svg_with_media,
};
use oxpage_xlsx::{
    Workbook, evaluate_workbook, layout_viewport, layout_workbook_print, parse_xlsx_bytes,
};
use serde::Serialize;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSummary {
    pub index: usize,
    pub width_pt: f64,
    pub height_pt: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentMetadata {
    pub kind: String,
    pub page_count: usize,
    pub pages: Vec<PageSummary>,
    pub sheet_names: Vec<String>,
}

enum LoadedState {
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

/// Reusable WASM document engine holding loaded TrueType/OpenType font bytes across documents.
#[wasm_bindgen]
pub struct OxPageEngine {
    fonts: FontManager,
}

#[wasm_bindgen]
impl OxPageEngine {
    /// Create a new engine instance. In browser WASM builds, starts with an empty font registry;
    /// call [`load_font_bytes`](Self::load_font_bytes) to register TTF/OTF fonts on demand.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        #[cfg(target_arch = "wasm32")]
        let fonts = FontManager::new_empty();
        #[cfg(not(target_arch = "wasm32"))]
        let fonts = FontManager::new();
        Self { fonts }
    }

    /// Register raw TTF/OTF/TTC font bytes into the engine and return the total loaded face count.
    #[wasm_bindgen(js_name = loadFontBytes)]
    pub fn load_font_bytes(&mut self, bytes: &[u8]) -> usize {
        self.fonts.load_font_bytes(bytes.to_vec());
        self.fonts.face_count()
    }

    /// Number of loaded font faces currently registered in this engine.
    #[wasm_bindgen(js_name = fontFaceCount)]
    pub fn font_face_count(&self) -> usize {
        self.fonts.face_count()
    }

    /// Parse and lay out any supported document (`.docx`, `.pptx`, `.xlsx`, `.csv`, `.tsv`,
    /// `.doc`, `.xls`, `.ppt`, and password-protected OOXML) once, returning a stateful
    /// [`OxPageDocument`] handle for instant paging, viewport scrolling, PNG, and PDF export.
    #[wasm_bindgen(js_name = openDocument)]
    pub fn open_document(
        &mut self,
        filename: &str,
        bytes: &[u8],
        password: Option<String>,
    ) -> Result<OxPageDocument, JsValue> {
        self.open_document_inner(filename, bytes, password.as_deref())
            .map_err(|e| JsValue::from_str(&e))
    }
}

impl Default for OxPageEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl OxPageEngine {
    /// Native Rust entry point (also used by unit tests without JS runtime).
    pub fn open_document_inner(
        &mut self,
        filename: &str,
        bytes: &[u8],
        password: Option<&str>,
    ) -> Result<OxPageDocument, String> {
        let unified = load_document(filename, bytes, password).map_err(|e| e.to_string())?;
        let state = match unified {
            UnifiedDocument::Docx(doc) => {
                let media = doc.media.clone();
                let layout = paginate_document(&doc, &mut self.fonts);
                LoadedState::Docx { layout, media }
            }
            UnifiedDocument::Pptx(pres) => {
                let res = layout_presentation(&pres, &mut self.fonts);
                LoadedState::Pptx { scene: res.scene }
            }
            UnifiedDocument::Xlsx(mut wb) => {
                evaluate_workbook(&mut wb, false);
                let sheet_names = wb.sheets.iter().map(|s| s.name.clone()).collect();
                let res = layout_workbook_print(&wb, &mut self.fonts);
                LoadedState::Xlsx {
                    workbook: Box::new(wb),
                    scene: res.scene,
                    sheet_names,
                }
            }
        };

        Ok(OxPageDocument { state })
    }
}

/// Stateful parsed & laid-out document handle created by [`OxPageEngine::open_document`].
#[wasm_bindgen]
pub struct OxPageDocument {
    state: LoadedState,
}

#[wasm_bindgen]
impl OxPageDocument {
    /// Document kind: `"docx"`, `"pptx"`, or `"xlsx"`.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        match &self.state {
            LoadedState::Docx { .. } => "docx".to_string(),
            LoadedState::Pptx { .. } => "pptx".to_string(),
            LoadedState::Xlsx { .. } => "xlsx".to_string(),
        }
    }

    /// Total number of paginated pages or slides.
    #[wasm_bindgen(getter, js_name = pageCount)]
    pub fn page_count(&self) -> usize {
        match &self.state {
            LoadedState::Docx { layout, .. } => layout.pages.len(),
            LoadedState::Pptx { scene } => scene.pages.len(),
            LoadedState::Xlsx { scene, .. } => scene.pages.len(),
        }
    }

    /// JSON metadata describing page count, per-page dimensions (in pt), and worksheet names.
    #[wasm_bindgen(js_name = metadataJson)]
    pub fn metadata_json(&self) -> Result<String, JsValue> {
        let meta = self.metadata();
        serde_json::to_string(&meta).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Render a single page or slide to a standalone SVG string (with embedded images/media).
    #[wasm_bindgen(js_name = renderPageSvg)]
    pub fn render_page_svg_js(&self, page_index: usize) -> Result<String, JsValue> {
        self.render_page_svg_inner(page_index)
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Render a single page or slide to PNG bytes at the specified DPI (e.g., `150.0`).
    #[wasm_bindgen(js_name = renderPagePng)]
    pub fn render_page_png_js(
        &self,
        engine: &mut OxPageEngine,
        page_index: usize,
        dpi: f64,
    ) -> Result<Vec<u8>, JsValue> {
        self.render_page_png_inner(engine, page_index, dpi)
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Render a virtual-scrolled viewport of a spreadsheet worksheet to SVG.
    #[wasm_bindgen(js_name = renderSheetViewportSvg)]
    pub fn render_sheet_viewport_svg_js(
        &self,
        engine: &mut OxPageEngine,
        sheet_index: usize,
        scroll_x: f64,
        scroll_y: f64,
        width_pt: f64,
        height_pt: f64,
    ) -> Result<String, JsValue> {
        self.render_sheet_viewport_svg_inner(
            engine,
            sheet_index,
            scroll_x,
            scroll_y,
            width_pt,
            height_pt,
        )
        .map_err(|e| JsValue::from_str(&e))
    }

    /// Export all pages/slides of the document as a pure-Rust vector PDF 1.7 byte buffer.
    #[wasm_bindgen(js_name = exportPdf)]
    pub fn export_pdf_js(&self, engine: &mut OxPageEngine) -> Result<Vec<u8>, JsValue> {
        self.export_pdf_inner(engine)
            .map_err(|e| JsValue::from_str(&e))
    }
}

impl OxPageDocument {
    pub fn metadata(&self) -> DocumentMetadata {
        match &self.state {
            LoadedState::Docx { layout, .. } => DocumentMetadata {
                kind: "docx".to_string(),
                page_count: layout.pages.len(),
                pages: layout
                    .pages
                    .iter()
                    .enumerate()
                    .map(|(index, p)| PageSummary {
                        index,
                        width_pt: p.width_pt,
                        height_pt: p.height_pt,
                    })
                    .collect(),
                sheet_names: Vec::new(),
            },
            LoadedState::Pptx { scene } => DocumentMetadata {
                kind: "pptx".to_string(),
                page_count: scene.pages.len(),
                pages: scene
                    .pages
                    .iter()
                    .enumerate()
                    .map(|(index, p)| PageSummary {
                        index,
                        width_pt: p.width_pt,
                        height_pt: p.height_pt,
                    })
                    .collect(),
                sheet_names: Vec::new(),
            },
            LoadedState::Xlsx {
                scene, sheet_names, ..
            } => DocumentMetadata {
                kind: "xlsx".to_string(),
                page_count: scene.pages.len(),
                pages: scene
                    .pages
                    .iter()
                    .enumerate()
                    .map(|(index, p)| PageSummary {
                        index,
                        width_pt: p.width_pt,
                        height_pt: p.height_pt,
                    })
                    .collect(),
                sheet_names: sheet_names.clone(),
            },
        }
    }

    pub fn render_page_svg_inner(&self, page_index: usize) -> Result<String, String> {
        match &self.state {
            LoadedState::Docx { layout, .. } => {
                let page = layout
                    .pages
                    .get(page_index)
                    .ok_or_else(|| format!("page index {page_index} out of range"))?;
                Ok(render_page_svg(page))
            }
            LoadedState::Pptx { scene } | LoadedState::Xlsx { scene, .. } => {
                let page = scene
                    .pages
                    .get(page_index)
                    .ok_or_else(|| format!("page index {page_index} out of range"))?;
                Ok(render_scene_svg_with_media(page, &scene.media))
            }
        }
    }

    pub fn render_page_png_inner(
        &self,
        engine: &mut OxPageEngine,
        page_index: usize,
        dpi: f64,
    ) -> Result<Vec<u8>, String> {
        let clamped_dpi = dpi.clamp(36.0, 300.0);
        match &self.state {
            LoadedState::Docx { layout, .. } => {
                let page = layout
                    .pages
                    .get(page_index)
                    .ok_or_else(|| format!("page index {page_index} out of range"))?;
                render_page_png(page, clamped_dpi, &mut engine.fonts)
                    .ok_or_else(|| "PNG rasterization failed".to_string())
            }
            LoadedState::Pptx { scene } | LoadedState::Xlsx { scene, .. } => {
                let page = scene
                    .pages
                    .get(page_index)
                    .ok_or_else(|| format!("page index {page_index} out of range"))?;
                render_scene_png(page, &scene.media, clamped_dpi, &mut engine.fonts)
                    .ok_or_else(|| "PNG rasterization failed".to_string())
            }
        }
    }

    pub fn render_sheet_viewport_svg_inner(
        &self,
        engine: &mut OxPageEngine,
        sheet_index: usize,
        scroll_x: f64,
        scroll_y: f64,
        width_pt: f64,
        height_pt: f64,
    ) -> Result<String, String> {
        match &self.state {
            LoadedState::Xlsx {
                workbook, scene, ..
            } => {
                let page = layout_viewport(
                    workbook,
                    sheet_index,
                    scroll_x,
                    scroll_y,
                    width_pt,
                    height_pt,
                    &mut engine.fonts,
                );
                Ok(render_scene_svg_with_media(&page, &scene.media))
            }
            _ => Err("renderSheetViewportSvg is only available for spreadsheet documents".into()),
        }
    }

    pub fn export_pdf_inner(&self, engine: &mut OxPageEngine) -> Result<Vec<u8>, String> {
        match &self.state {
            LoadedState::Docx { layout, media } => {
                render_layout_pages_pdf(&layout.pages, media, &mut engine.fonts)
            }
            LoadedState::Pptx { scene } | LoadedState::Xlsx { scene, .. } => {
                render_scene_pages_pdf(&scene.pages, &scene.media, &mut engine.fonts)
            }
        }
    }
}

/* ==================== Stateless One-Shot Helpers ==================== */

#[wasm_bindgen]
pub fn layout_docx_to_json(docx_bytes: &[u8]) -> Result<String, JsValue> {
    let doc = parse_docx_bytes(docx_bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut fonts = FontManager::new();
    let layout = paginate_document(&doc, &mut fonts);
    serde_json::to_string(&layout).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn render_docx_first_page_svg(docx_bytes: &[u8]) -> Result<String, JsValue> {
    let doc = parse_docx_bytes(docx_bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut fonts = FontManager::new();
    let layout = paginate_document(&doc, &mut fonts);
    let Some(first) = layout.pages.first() else {
        return Ok(String::new());
    };
    Ok(render_page_svg(first))
}

#[wasm_bindgen]
pub fn layout_pptx_to_json(pptx_bytes: &[u8]) -> Result<String, JsValue> {
    let pres = parse_pptx_bytes(pptx_bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut fonts = FontManager::new();
    let res = layout_presentation(&pres, &mut fonts);
    serde_json::to_string(&res.slides_meta).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn render_pptx_slide_svg(pptx_bytes: &[u8], slide_index: usize) -> Result<String, JsValue> {
    let pres = parse_pptx_bytes(pptx_bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut fonts = FontManager::new();
    let res = layout_presentation(&pres, &mut fonts);
    let Some(page) = res.scene.pages.get(slide_index) else {
        return Ok(String::new());
    };
    Ok(render_scene_svg_with_media(page, &res.scene.media))
}

#[wasm_bindgen]
pub fn layout_xlsx_to_json(xlsx_bytes: &[u8]) -> Result<String, JsValue> {
    let mut wb = parse_xlsx_bytes(xlsx_bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    evaluate_workbook(&mut wb, false);
    let mut fonts = FontManager::new();
    let res = layout_workbook_print(&wb, &mut fonts);
    serde_json::to_string(&res.sheets_meta).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn render_xlsx_page_svg(xlsx_bytes: &[u8], page_index: usize) -> Result<String, JsValue> {
    let mut wb = parse_xlsx_bytes(xlsx_bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    evaluate_workbook(&mut wb, false);
    let mut fonts = FontManager::new();
    let res = layout_workbook_print(&wb, &mut fonts);
    let Some(page) = res.scene.pages.get(page_index) else {
        return Ok(String::new());
    };
    Ok(render_scene_svg_with_media(page, &res.scene.media))
}

#[wasm_bindgen]
pub fn render_xlsx_viewport_svg(
    xlsx_bytes: &[u8],
    sheet_index: usize,
    scroll_x: f64,
    scroll_y: f64,
    width_pt: f64,
    height_pt: f64,
) -> Result<String, JsValue> {
    let mut wb = parse_xlsx_bytes(xlsx_bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    evaluate_workbook(&mut wb, false);
    let mut fonts = FontManager::new();
    let page = layout_viewport(
        &wb,
        sheet_index,
        scroll_x,
        scroll_y,
        width_pt,
        height_pt,
        &mut fonts,
    );
    Ok(render_scene_svg(&page))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stateful_engine_opens_csv_and_renders_svg_png_pdf_and_viewport() {
        let mut engine = OxPageEngine::new();
        let csv = b"Region,Q1,Q2,Total\nNorth,1200,1450,2650\nSouth,980,1120,2100\n";
        let doc = engine
            .open_document_inner("sales.csv", csv, None)
            .expect("open csv");
        let meta = doc.metadata();
        assert_eq!(meta.kind, "xlsx");
        assert!(meta.page_count >= 1);
        assert_eq!(meta.sheet_names.len(), 1);

        let svg = doc.render_page_svg_inner(0).expect("render page svg");
        assert!(svg.contains("<svg"));

        let vp = doc
            .render_sheet_viewport_svg_inner(&mut engine, 0, 0.0, 0.0, 640.0, 360.0)
            .expect("render viewport svg");
        assert!(vp.contains("<svg"));

        let png = doc
            .render_page_png_inner(&mut engine, 0, 96.0)
            .expect("render png");
        assert!(png.starts_with(b"\x89PNG"));

        let pdf = doc.export_pdf_inner(&mut engine).expect("export pdf");
        assert!(pdf.starts_with(b"%PDF-1.7"));
    }
}
