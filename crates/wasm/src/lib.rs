//! WebAssembly bindings exposing layout JSON and SVG rendering with zero external office suite dependency.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use oxdoc_docx::parse_docx_bytes;
use oxdoc_font::FontManager;
use oxdoc_pagination::paginate_document;
use oxdoc_pptx::{layout_presentation, parse_pptx_bytes};
use oxdoc_render::{render_page_svg, render_scene_svg};
use oxdoc_xlsx::{evaluate_workbook, layout_viewport, layout_workbook_print, parse_xlsx_bytes};
use wasm_bindgen::prelude::*;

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
    Ok(render_scene_svg(page))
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
    Ok(render_scene_svg(page))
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
