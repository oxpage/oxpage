# Roadmap

## Completed (`v0.1.0`)
- [x] Pure-Rust OOXML WordprocessingML (`oxpage-docx`), pagination, cross-page tables, DrawingML/VML, OMML math, and dynamic fields
- [x] Pure-Rust OOXML PresentationML (`oxpage-pptx`), all 187 ECMA-376 preset geometries, linear-RGB color transforms, themed tables, `a:normAutofit`, and DrawingML effects
- [x] Pure-Rust OOXML SpreadsheetML (`oxpage-xlsx`), 1M-row columnar SoA grid, 120+ Excel formula functions, rich number formatting, conditional formatting, and print/viewport layout
- [x] Shared DrawingML chart engine (`oxpage-chart`) across DOCX, PPTX, and XLSX
- [x] Unified SVG, `tiny-skia` PNG, and pure-Rust vector PDF 1.7 exporter (`oxpage-render`) with EMF/WMF/SVG vector support
- [x] Legacy Office CFBF/OLE2 decoders (`.doc`/`.xls`/`.ppt`), CSV/TSV auto-detection, and OOXML Standard/Agile decryption (`oxpage-legacy`)
- [x] Ergonomic top-level `oxpage` facade crate, modern `oxpage` CLI, `@oxpage/wasm` TypeScript SDK, and zero-backend browser Playground

## Next Milestones (`v0.2.x`)
- [ ] **Web Worker Adapter for `@oxpage/wasm`**: Off-main-thread rendering helper so multi-hundred-page documents stay 60fps responsive in browsers
- [ ] **Incremental Font Sharding for WASM**: Built-in on-demand CJK/Latin open-source metric-compatible font subset loader
- [ ] **PDF Font Subsetting**: Reduce exported vector PDF file size by subsetting embedded TrueType/OpenType glyph outlines
- [ ] **Expanded Chart & SmartArt Fidelity**: Waterfall/sunburst/box-and-whisker charts and native SmartArt diagram layout fallback enhancements
- [ ] **Public Visual Regression Suite**: Open synthetic corpus with automated SSIM & layout-coordinate CI tracking
- [ ] **crates.io & npm First Release**: Publish `oxpage` v0.2.0 to crates.io and `@oxpage/wasm` to npm
