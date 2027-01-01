# Roadmap

## Completed (`v0.1.0` – `v0.5.0`)
- [x] **Pure-Rust RTF & OpenDocument (`.odt`/`.ods`/`.odp`) Frontends (`oxpage-legacy`)**: Native zero-LibreOffice parsing for RTF 1.5–1.9 and ODF 1.2/1.3 text, spreadsheet, and presentation containers feeding directly into the unified `ScenePage` pipeline
- [x] **Selectable SVG Text & Transparent Text Overlay (`oxpage-render`)**: Native browser copy/paste selection on SVG outputs + `render_scene_text_layer_svg` transparent 1:1 overlay for PNG/Canvas viewers
- [x] **Offline Password Unlock Playground (`oxpage.cc`)**: Browser-local WebAssembly password unlock dialog for encrypted Office files + one-click `3D Charts` showcase entry
- [x] **Complex RTL & Indic/SEA Shaping (`oxpage-shaping`)**: Script-aware OpenType features for Arabic, Hebrew, Indic (Devanagari/Tamil/Bengali/etc.), and Thai/Lao/Khmer/Myanmar + fontless-container deterministic test suite
- [x] **Extended SmartArt Auto-Layout (`oxpage-pptx`)**: 12 vector layout families including Radial (hub-and-spoke), Venn, Timeline, Funnel, Process, Chevron, List, Cycle, Hierarchy/OrgChart, Matrix, and Pyramid
- [x] **Legacy `.ppt` RC4 Decryption & OLE MathType/Chart Recovery (`oxpage-legacy`)**: Pure-Rust `CryptSession10Container` RC4/CryptoAPI decryption for `.ppt` + `Equation Native` MTEF & embedded OLE Chart/Workbook recovery for `.doc`/`.ppt`
- [x] **Encrypted Legacy Binary `.doc` / `.xls` Decryption (`oxpage-legacy`)**: Pure-Rust MS-OFFCRYPTO Standard MD5 RC4 & CryptoAPI SHA-1 RC4 decryption for password-protected WW8 `.doc` and BIFF8 `.xls` files
- [x] **3D Extruded Perspective Charts (`oxpage-chart`)**: `<c:view3D>` (`rotX`/`rotY`/`depthPercent`) + shaded 3D extruded column/bar/area/line geometry and tilted cylindrical 3D pie skirts (`bar3DChart`, `pie3DChart`, `area3DChart`, `line3DChart`)
- [x] **Incremental Font Sharding for WASM (`oxpage` / `oxpage.cc`)**: `createFontShardLoader()` staged & Unicode-range lazy loader + 579 KB GB2312 Level-1 CJK shard (`85.6%` smaller than full 4.03 MB CJK font)
- [x] **Public SSIM Visual Regression Suite (`oxpage-testing`)**: Pure-Rust 8×8 windowed SSIM evaluator + 7 deterministic golden PNG baselines enforced in GitHub Actions CI (`SSIM >= 0.995`)
- [x] **PDF TrueType Font Subsetting (`oxpage-render`)**: Automatically subsets embedded TrueType glyph tables (`FontFile2`) with compact glyph remapping + `/ToUnicode` preservation, shrinking exported PDFs by 10×–20×
- [x] **Web Worker Adapter (`oxpage` / `oxpage/worker`)**: Off-main-thread `createOxPageWorker()` RPC client with zero-copy `Transferable` buffers so large multi-hundred-page documents keep browsers at 60fps
- [x] **Pure-Rust WordprocessingML (`oxpage-docx`)**: Full style inheritance, `rustybuzz` shaping, CJK kinsoku & Chinese official/Founder (`方正`) font aliases, vertical table cells & textboxes (`tbRl`/`btLr`/`eaVert`), diagonal VML text & header/footer picture watermarks, cross-page tables, DrawingML/VML + `wpg:wgp` groups, OMML math, and dynamic fields
- [x] **Pure-Rust PresentationML (`oxpage-pptx`)**: Master/Layout/Slide inheritance, all 187 ECMA-376 preset geometries, gradient WordArt + text outlines + per-run effects, uncached SmartArt 6-family auto-layout, embedded video/audio poster badges, linear-RGB color transforms, themed tables, `a:normAutofit`, and DrawingML effects
- [x] **Pure-Rust SpreadsheetML (`oxpage-xlsx`)**: 1M-row columnar SoA grid, 140+ Excel & Excel 365 formula functions (`VSTACK`, `HSTACK`, `TAKE`, `DROP`, `TOCOL`, `XLOOKUP`, `FILTER`, `LET`, `XNPV`, `XIRR` + dynamic array spill), ChartEx `<cx:f>` live cell hydration, multi-level PivotTable styles, full print header/footer codes, conditional formatting, and print/viewport layout
- [x] **Shared DrawingML & ChartEx Engine (`oxpage-chart`)**: Classic `c:chartSpace` + Office 2016+ `cx:chartSpace` (Waterfall, Funnel, 2-level Treemap, Sunburst, Box & Whisker, Histogram/Pareto), trendlines (linear/exp/log/poly/power/movingAvg + Eq/`R²`), and X/Y error bars across DOCX, PPTX, and XLSX
- [x] **Unified Render Backends (`oxpage-render`)**: Standalone SVG (with true `<linearGradient>`/`<radialGradient>` `<defs>`), `tiny-skia` PNG, and pure-Rust vector PDF 1.7 exporter with EMF/WMF/SVG vector support
- [x] **Legacy & Encrypted Containers (`oxpage-legacy`)**: CFBF/OLE2 decoders (`.doc`/`.xls`/`.ppt`), WPS container routing (`.wps`/`.et`/`.dps`), CSV/TSV UTF-8/GBK auto-detection, and MS-OFFCRYPTO Standard/Agile AES decryption
- [x] **crates.io & npm Automated Releases**: All 16 publishable Rust crates (`oxpage`, `oxpage-cli`, and sub-crates) live on crates.io, `oxpage` WASM SDK live on npm, cross-platform CLI binaries on GitHub Releases, and zero-backend Playground at `https://oxpage.cc/`

## Next Milestones (`v0.6.x`)
- [ ] **Streaming Progressive Pagination**: Incremental page-by-page layout streaming for 500+ page documents with sub-50ms time-to-first-page
- [ ] **Extended Formula & Chart Coverage**: Additional Excel financial/statistical functions and 3D surface/bubble charts
