//! Minimal Rust embedding example: load a CSV/Office document via `oxpage-legacy`
//! and export both SVG and pure-Rust vector PDF bytes.
#![allow(clippy::print_stdout)]

use oxpage_font::FontManager;
use oxpage_legacy::{UnifiedDocument, load_document};
use oxpage_render::{render_scene_pages_pdf, render_scene_svg_with_media};
use oxpage_xlsx::{evaluate_workbook, layout_workbook_print};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sample_csv = b"Region,Q1,Q2,Q3\nEast,1200,1380,1540\nWest,980,1100,1260\n";
    let doc = load_document("revenue.csv", sample_csv, None)?;

    let mut fonts = FontManager::new();
    if let UnifiedDocument::Xlsx(mut wb) = doc {
        evaluate_workbook(&mut wb, false);
        let laid_out = layout_workbook_print(&wb, &mut fonts);
        if let Some(first) = laid_out.scene.pages.first() {
            let svg = render_scene_svg_with_media(first, &laid_out.scene.media);
            println!("Rendered SVG: {} bytes", svg.len());
        }
        let pdf = render_scene_pages_pdf(&laid_out.scene.pages, &laid_out.scene.media, &mut fonts)?;
        println!(
            "Exported vector PDF: {} bytes ({} pages)",
            pdf.len(),
            laid_out.scene.pages.len()
        );
    }
    Ok(())
}
