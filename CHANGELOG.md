# Changelog

All notable changes to `oxpage` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.9.1] - 2027-01-02

### Added
- **GEO (Generative Engine Optimization) Site Infrastructure (`oxpage.cc`)**:
  - Published `llms.txt`, `llms-full.txt`, AI-crawler-friendly `robots.txt`, expanded `sitemap.xml`, and four zero-JS static crawlable landing/comparison pages (`/docs/`, `/compare/libreoffice-alternative/`, `/compare/onlyoffice-alternative/`, `/guides/frontend-office-preview/`).
  - Upgraded JSON-LD to `@graph` (`SoftwareApplication` + `SoftwareSourceCode` + `FAQPage`), enriched `<noscript>` fallbacks, expanded npm discovery keywords, and added bilingual FAQ sections to `README.md` / `README.zh-CN.md`.

### Fixed
- **Worker Client Node.js 22 Timeout Lifecycle (`oxpage`)**: Removed `.unref()` on active awaited RPC request timeout timers so Node 22 `node:test` never prematurely ends the event loop while waiting on worker initialization timeout, and marked failed init workers dead immediately so `dispose()` closes cleanly without extra wait.

## [0.9.0] - 2027-01-02

### Added
- **Official Frontend Framework SDKs (`oxpage` npm subpath exports)**:
  - `oxpage/react`: `<OxPageViewer />`, `useOxPage`, `useOxPageDocument` (React 18/19 StrictMode- & SSR-safe, stable `{ filename, data }` identity, built-in password unlock, pagination, sheet viewport & PDF/PNG export).
  - `oxpage/vue`: `<OxPageViewer />` (`v-model:page`, `v-model:zoom`), `useOxPage`, `useOxPageDocument` (`shallowRef` + `onScopeDispose`, reactive `engine` rebinding, Nuxt 3 SSR-safe).
  - `oxpage/svelte`: `createOxPageStore` (standard Svelte store contract) and `oxpageViewer` Svelte action (zero external runtime deps).
  - `oxpage/element`: `<oxpage-viewer>` Shadow DOM Custom Element (`defineOxPageElement`) for Angular, Solid, Astro, HTMX, and plain HTML.
  - Shared `OxPageSessionController` (`viewer-core.ts`) with atomic `close()`, stale-SVG/metadata purging on errors/password prompts, and sensitive buffer/password wipe on `dispose()`.

### Security & Hardening
- **Embedded SVG Local File Read Prevention (`oxpage-render`)**: Disabled `usvg` external filesystem resource loading (`resolve_string -> None`), bounded inline `data:` image size, and XML-escaped fallback SVG font attributes.
- **Parser Resource, Depth & Allocation Bounds (`oxpage-docx`, `oxpage-pptx`, `oxpage-xlsx`, `oxpage-chart`, `oxpage-legacy`)**:
  - Enforced `SecurityLimits` XML depth validation on DOCX/PPTX parts, upfront ZIP budget checks on ODF (`.odt`/`.ods`/`.odp`), bounded streaming ZIP reads (`BoundedRead`) for XLSX `sharedStrings`/worksheets, and workbook-wide `max_cells` enforcement.
  - Bounded chart `<c:pt idx="...">` allocation (cap 50,000), fixed bubble chart & SmartArt `f64::clamp` panics on tight bounds, rejected out-of-range OOXML coordinates (`> 1,048,576` rows / `> 16,384` cols), capped pathological merge-cell & formula-range expansions, and bounded print-sheet page generation.
  - Added formula parser/evaluator recursion depth limits (`MAX_FORMULA_DEPTH = 64`) and cyclic defined-name detection (`#REF!`).

### Fixed
- **DOCX Streaming Early-Stop & Layout Precision (`oxpage-docx`, `oxpage-layout`, `oxpage-pagination`)**:
  - Fixed infinite loop when `paginate_document_first_n` / `ControlFlow::Break(())` stops mid-paragraph, mid-textbox, or mid-table-row.
  - Deferred floating drawing/shape placement until after `pageBreakBefore`, `keepNext`, and `keepLines` decide the final page/column so floats never strand on the previous page.
  - Preserved full 4-side `<a:srcRect l/t/r/b>` crops and `flipH`/`flipV` transforms across inline images, floating drawings, and rich shapes.
  - Switched PDF `LinkAnnotation` emission to exact per-glyph-span tracking on each placed line and emitted `OutlineBookmark` / `NamedAnchor` onto the exact first page and Y coordinate.
- **XLSX & ODF Data Correctness (`oxpage-xlsx`, `oxpage-legacy`)**:
  - Evaluated compact SoA cells (`> 50,000` cells) via `get_val_fast` so large workbooks never silently evaluate to `0`.
  - Expanded defined names and tracked dynamic/volatile functions (`INDIRECT`, `OFFSET`, `RAND`, `NOW`, `TODAY`) in `DependencyGraph` / `recalculate_dirty`.
  - Tracked dynamic-array spill ownership (`Worksheet::spill_owners`) and unified spill writeback across `evaluate_workbook` and `recalculate_dirty` so shrinking/re-evaluated arrays clear stale cells and never self-collide with `#SPILL!`.
  - Preserved manual overrides and shifted relative A1 references (while protecting structured table names & `[@Col]` brackets) in `autofill_table_calculated_columns`, and decoded `Event::GeneralRef` XML entities in `<calculatedColumnFormula>` and ODF text/cells.
- **WASM, Worker & CI/Release Reliability (`oxpage`, `.github/workflows`)**:
  - Fixed `package.json` `"sideEffects": ["./dist/worker-entry.js"]` so bundlers never drop `import "oxpage/worker"`, kept static `new Worker(new URL("./worker-entry.js", import.meta.url), { type: "module" })`, added Worker dead-state/timeout/`messageerror` handling, reset `wasmInitPromise` on init failure, and fixed `App.tsx` async open ordering & worker termination.
  - Tracked `Cargo.lock`, unified `pnpm` v12 with `--frozen-lockfile` and `cargo --locked` across CI/Pages/Release, and added a preflight version/tag/quality gate to `release.yml`.

## [0.8.2] - 2027-01-01

### Fixed
- **VML Sub-Pixel Tracking Shapes, `filled="f"` WordArt & DrawingML `hidden="1"` (`oxpage-docx`, `oxpage-pagination`)**:
  - Honored explicit positive VML `width`/`height` in `resolve_hf_shape_bbox` instead of inflating sub-pixel tracking shapes (e.g., `0.75pt × 0.75pt` / `0.05pt × 0.05pt` header/footer dots) to `16pt × 16pt` or `72pt` watermarks.
  - Skipped explicitly invisible `filled="f" stroked="f"` VML `<v:textpath>` WordArt, sub-pixel `< 1pt` tracking images, sub-4pt micro-watermarks, and DrawingML `<wp:docPr hidden="1"/>` / `<a:cNvPr hidden="1"/>` elements.

## [0.8.1] - 2027-01-01

### Fixed
- **DOCX Floating Anchors, Hidden Runs & VML Watermark Placement (`oxpage-model`, `oxpage-docx`, `oxpage-drawing`, `oxpage-layout`, `oxpage-pagination`)**:
  - Preserved `<wp:align>` (`left` / `center` / `right` / `top` / `bottom` / `inside` / `outside`) and extended `relativeFrom` (`rightMargin` / `leftMargin` / `topMargin` / `bottomMargin` / `character` / `line`) for floating `<wp:anchor>` images and shapes so right-aligned header/margin graphics no longer drift onto body headings.
  - Filtered `<w:vanish/>` / `<w:webHidden/>` hidden runs and VML `visibility:hidden` / `display:none` shapes.
  - Ensured header VML `<v:textpath>` watermarks always float centered within page margins (even when `position:absolute` is omitted) and clamp font scaling cleanly without clipping off the left edge.
- **Playground UX (`oxpage.cc`)**: Added friendly bilingual guidance card for `.pdf` / `.ofd` input uploads (clarifying open-source PDF 1.7 export vs. Enterprise PDFium input preview), fixed local font guide dialog dismissal across all sync outcomes, and expanded localized Chinese/Linux OS font matching.

## [0.8.0] - 2027-01-01

### Added
- **PDF 1.7 Internal `#bookmark` GoTo Links & Read-Only DOCX Form Controls (`oxpage-model`, `oxpage-docx`, `oxpage-pagination`, `oxpage-render`)**: Added `SceneCmd::NamedAnchor` from DOCX `<w:bookmarkStart/>` and internal `<w:hyperlink w:anchor="..."/>` GoTo PDF `/Dest [page /XYZ ...]` navigation, plus read-only rendering of Word SDT `<w14:checkbox>` and legacy `<w:ffData><w:checkBox>` form controls (`☑`/`☐`).
- **Excel Multi-Sheet Dependency Graph, Incremental Recalc & Table Formula Autofill (`oxpage-xlsx`)**: Added `DependencyGraph`, `build_dependency_graph`, `recalculate_dirty` (O(affected) cross-sheet transitive recalculation leaving unrelated formulas untouched), and `autofill_table_calculated_columns` parsing `<calculatedColumnFormula>` from `xl/tables/table*.xml`.

## [0.7.0] - 2027-01-01

### Added
- **Interactive PDF 1.7 Hyperlink Annotations & Outline Bookmarks (`oxpage-model`, `oxpage-docx`, `oxpage-pagination`, `oxpage-pptx`, `oxpage-render`)**: Added `SceneCmd::LinkAnnotation` and `SceneCmd::OutlineBookmark`; DOCX `<w:hyperlink r:id="..."/>` external URIs (`http://`, `https://`, `mailto:`) export as clickable PDF `/Subtype /Link` `/URI` annotations (stripping unsafe schemes like `javascript:`), while DOCX headings (`outlineLvl` / Heading 1–6) and PPTX slide titles export as navigable PDF `/Outlines` bookmark trees.
- **OHLC Stock & 3D/2D Surface Charts (`oxpage-chart`)**: Added `<c:stockChart>` (`ChartKind::Stock` supporting 3-series HLC and 4-series OHLC up/down candlesticks + wicks) and `<c:surfaceChart>` / `<c:surface3DChart>` (`ChartKind::Surface` 3D isometric hypsometric wireframe mesh + 2D contour band grid).
- **Playground Showcase Slide 4 & First-Page Latency Badge (`oxpage.cc`)**: Added Slide 4 (`Bubble Chart` + `OHLC Stock Chart` + `3D Surface Chart`) to `oxpage-modern-showcase.pptx` and explicit first-page streaming latency telemetry in the browser Playground toolbar.

## [0.6.1] - 2027-01-01

### Fixed
- **Deterministic Streaming Facade Test (`oxpage`)**: Uses `Engine::new_empty()` with repository-bundled `DejaVuSans.ttf` in `facade_stream_pages_stops_after_first_page` so CI runs deterministically regardless of host system font configuration.

## [0.6.0] - 2027-01-01

### Added
- **Streaming Progressive First-Page Pagination (`oxpage-pagination`, `oxpage`)**: Added `paginate_document_streaming`, `paginate_document_first_n`, and `Engine::stream_pages` / `oxpage::stream_pages` returning `StreamedPage` incrementally with `std::ops::ControlFlow::Break(())` early-stop support so 500+ page documents emit Page 1 immediately without waiting for remaining pages to lay out.
- **Bubble Chart (`oxpage-chart`)**: Added full OOXML `<c:bubbleChart>`, `<c:bubbleSize>`, and `<c:bubbleScale>` parsing and rendering (`ChartKind::Bubble`) with area-proportional translucent circles, crisp outlines, data labels, error bars, and trendlines across DOCX, PPTX, and XLSX.
- **Extended Financial & Statistical Excel Formulas (`oxpage-xlsx`)**: Added 19 high-value Excel financial & statistical functions (`MIRR`, `SYD`, `FVSCHEDULE`, `ISPMT`, `CUMIPMT`, `CUMPRINC`, `PEARSON`, `RSQ`, `STEYX`, `SKEW`, `SKEW.P`, `KURT`, `FISHER`, `FISHERINV`, `STANDARDIZE`, `NORM.S.INV`/`NORMSINV`, `NORM.INV`/`NORMINV`, `CONFIDENCE`/`CONFIDENCE.NORM`) backed by Acklam's inverse normal CDF approximation (`< 1.15e-9` error).

## [0.5.0] - 2027-01-01

### Added
- **Pure-Rust RTF Frontend (`oxpage-legacy`)**: Decodes Rich Text Format (`.rtf`) `\fonttbl`, `\colortbl`, character/paragraph styles, Unicode `\uN` + codepage `\'hh` (Windows-1252 / GBK / Big5 / Shift-JIS / UTF-8), tables (`\trowd`/`\cellx`/`\cell`/`\row`), page setup, and embedded `\pict` (`\pngblip`/`\jpegblip`) directly into `oxpage_model::Document`.
- **Pure-Rust OpenDocument (`.odt`, `.ods`, `.odp`) Frontends (`oxpage-legacy`)**: Decodes ODF 1.2/1.3 `content.xml` + `styles.xml` + `Pictures/*` for Writer (`.odt` paragraphs, headings, lists, tables, inline images), Calc (`.ods` multi-sheet cells, repeated rows/cols, merged ranges, typed values), and Impress (`.odp` positioned slides, text frames, pictures) with automatic magic-byte & `mimetype` routing.
- **Selectable SVG Text & Transparent Overlay (`oxpage-render`)**: Enabled crisp native text selection (`user-select:text`) without obstructing `<path>`/`<image>` hits in `render_scene_svg_with_media`, and added `render_scene_text_layer_svg` to emit a 1:1 aligned transparent `<svg class="oxpage-text-layer">` for PNG/Canvas viewers.
- **Offline Password Unlock & 3D Showcase Entry (`oxpage.cc`)**: Added 100% client-side encrypted document password unlock modal for local `.docx`/`.xlsx`/`.pptx`/`.doc`/`.xls`/`.ppt` uploads, `.rtf`/`.odt`/`.ods`/`.odp` picker support, and a one-click `3D Charts` switcher in the Playground toolbar.

## [0.4.0] - 2027-01-01

### Added
- **Complex RTL & Indic/SEA OpenType Shaping (`oxpage-shaping`)**: Script-aware OpenType feature routing enabling contextual joining (`init`, `medi`, `fina`, `isol`, `rlig`, `calt`, `curs`) for Arabic, `rlig`/`calt` for Hebrew, conjunct/repha/matra features (`akhn`, `rphf`, `half`, `cjct`, `abvs`, `blws`, `psts`, `haln`) for Indic scripts (Devanagari/Bengali/Tamil/etc.), and `abvm`/`blwm`/`dist` for Thai/Lao/Myanmar/Khmer, while preserving Word's default Latin `liga=0`.
- **Extended Uncached SmartArt Families (`oxpage-pptx`)**: Added dedicated vector auto-layout synthesizers for **Radial (hub-and-spoke)**, **Venn (overlapping translucent ellipses)**, **Timeline (horizontal milestone spine + alternating callouts)**, and **Funnel (narrowing horizontal bands)** diagrams alongside existing Process, List, Cycle, Hierarchy, Matrix, and Pyramid families.
- **Legacy `.ppt` RC4 Decryption & Embedded OLE MathType/Chart Recovery (`oxpage-legacy`)**: Added pure-Rust `parse_ppt_bytes_with_password` (`CurrentUserAtom` `0xF3D1C4DF` + `CryptSession10Container` `0x2F14` RC4/CryptoAPI decryption) and `ole_objects` recovery decoding MathType/Equation Editor MTEF (`Equation Native`) expressions and embedded OLE Microsoft Graph / Excel charts (`ObjectPool/*` in `.doc` and `ExOleObjStg` `0x1011` in `.ppt`).
- **3D Chart & Timeline Showcase Slide (`examples/samples/oxpage-modern-showcase.pptx`)**: Added Slide 3 featuring 3D clustered column (`bar3DChart`), 3D pie (`pie3DChart`), and uncached Timeline SmartArt, verified by an 8th golden SSIM regression baseline (`modern_showcase_s2.png`).

### Fixed
- **Fontless Linux CI Determinism (`oxpage-shaping`, `.github/workflows/release.yml`)**: `shape_text_run_rustybuzz_kerning_and_advances` now loads the repository's bundled `DejaVuSans.ttf` so `cargo test --workspace` passes 100% deterministically on minimal fontless Linux containers; switched macOS CLI release runner to `macos-14`.

## [0.3.0] - 2027-01-01

### Added
- **Encrypted Legacy Binary `.doc` / `.xls` Decryption (`oxpage-legacy`)**: Pure-Rust, zero-unsafe implementation of MS-OFFCRYPTO Standard RC4 (MD5) and RC4 CryptoAPI (SHA-1) decryption for password-protected WW8 `.doc` (`FIB.fEncrypted` / `fObfuscation` + `1Table`/`0Table` encryption header + 512-byte block RC4 stream decryption) and BIFF8 `.xls` (`FILEPASS` 0x002F + 1024-byte block RC4 record payload decryption), seamlessly wired into `OxPageDocument::from_bytes_with_password(...)`.
- **3D Extruded Perspective Charts (`oxpage-chart`)**: Parses `<c:view3D>` (`rotX`, `rotY`, `depthPercent`) and renders true 3D oblique extruded geometry with shaded top/side faces, back-wall/floor stage, and seamless cylindrical front skirts across `<c:bar3DChart>` (column & horizontal bar), `<c:pie3DChart>`, `<c:area3DChart>`, and `<c:line3DChart>`.

## [0.2.2] - 2027-01-01

### Fixed
- **CI Golden PNG Baselines (`oxpage-testing`)**: Un-ignored `crates/testing/golden/*.png` in `.gitignore` and committed all 7 deterministic SSIM visual regression baselines so `cargo test --workspace` passes out-of-the-box in headless CI.

## [0.2.1] - 2027-01-01

### Added
- **Incremental CJK Font Sharding (`oxpage`, `oxpage.cc`)**: Added `createFontShardLoader()` / `FontShardLoader` in `oxpage` SDK for staged & Unicode-range on-demand font loading, plus pure-Rust GB2312 Level-1 CJK shard generator (`shard_cjk_font`) producing `DroidSansCJK-Common.ttf` (3,961 glyphs, **579 KB vs 4.03 MB — 85.6% smaller**, saving 3.45 MB on initial `oxpage.cc` visits).
- **Public SSIM Visual Regression Suite (`oxpage-testing`)**: Added pure-Rust 8×8 windowed luminance SSIM engine (`crates/testing/src/ssim.rs`) and 7 deterministic bundled-font golden PNG baselines (`crates/testing/golden/*.png`) verified automatically in CI (`SSIM >= 0.995` and bit-identical reproducibility).

## [0.2.0] - 2027-01-01

### Added
- **PDF TrueType Font Subsetting (`oxpage-render`)**: Subsets embedded TrueType fonts (`FontFile2`) with compact glyph-ID remapping (`subsetter`) and bulletproof `/CIDToGIDMap` fallback, shrinking pure-text/table exported PDFs by **10×–20×** (e.g. a 757 KB TrueType font drops to `< 25 KB` inside the exported PDF while preserving full `/ToUnicode` text search & copy).
- **Web Worker Off-Main-Thread SDK (`oxpage` / `oxpage/worker`)**: Added `createOxPageWorker()`, `OxPageWorker`, `OxPageWorkerHandle`, and `attachOxPageWorker()` with zero-copy `Transferable` `ArrayBuffer` transfers so large multi-hundred-page DOCX/PPTX/XLSX renders and PDF exports keep browser UIs at 60fps.
- **Legacy Office End-to-End Golden Suite (`oxpage`)**: Added end-to-end SVG, PNG, and vector PDF 1.7 golden tests covering binary `.doc` (WW8), `.xls` (BIFF8), and `.ppt` (PPT97–2003) containers alongside OOXML `.docx`/`.pptx`/`.xlsx`.

## [0.1.17] - 2027-01-01

### Added
- **WW8 `.doc` High-Fidelity Binary Upgrade (`oxpage-legacy`)**: Decodes `SttbFfn` font tables (`ftc` -> font family), `PlcfbtePapx` paragraph formatting (alignment, indents, spacing, line rules, outline levels/headings, bullet lists, paragraph shading), `TAPX` table column widths/header rows/row heights/vertical merges/cell fills, `Plcfsed` + `SEPX` page size/orientation/margins/columns, `Plcfhdd` headers & footers, and `Data` stream `PICF` inline images (PNG/JPEG/GIF/Escher Blips).
- **BIFF8 `.xls` High-Fidelity Binary Upgrade (`oxpage-legacy`)**: Decodes `HEADER`/`FOOTER` print strings, `PRINTGRIDLINES`/`PRINTHEADERS`/`HCENTER`/`VCENTER`/`WSBOOL` fit-to-page, `WINDOW2` + `PANE` frozen panes, manual row/column page breaks, `BLANK`/`MULBLANK` styled empty cells, and `MSODRAWINGGROUP`/`MSODRAWING` Escher embedded images (`BStoreContainer` + `ClientAnchor`).
- **PPT97–2003 `.ppt` High-Fidelity Binary Upgrade (`oxpage-legacy`)**: Decodes `FontEntityAtom` font tables, `MainMasterContainer` + `ColorSchemeAtom` theme color resolution and inherited slide backgrounds, 30+ Escher `msospt` preset shapes (roundRect, ellipse, arrows, stars, connectors, callouts, etc.) with flip/rotation, and full `StyleTextPropAtom` paragraph alignment/bullets/margins + multi-run character formatting.

## [0.1.16] - 2027-01-01

### Fixed
- **Headless CI Test Determinism (`oxpage-pagination`)**: Eliminated overlapping CJK glyph matching between body text and vertical table cell text in `renders_docx_header_vml_watermark_header_logo_and_vertical_table_and_textbox` on CJK-fontless Linux runners so all 16 crates publish cleanly to `crates.io`.

## [0.1.15] - 2027-01-01

### Fixed
- **Headless CI / Fontless Test Portability (`oxpage-pagination`, `oxpage-pptx`, `oxpage`)**: Made DOCX vertical/watermark, PPTX gradient WordArt, and end-to-end golden suite tests 100% deterministic on minimal Linux containers without CJK/system fonts so `crates.io` automated publishing succeeds cleanly across all 16 crates.

## [0.1.14] - 2027-01-01

### Added
- **Shared Chart Trendlines & Error Bars (`oxpage-chart`)**: Full ECMA-376 `<c:trendline>` (linear, exponential, logarithmic, polynomial order 2..6, power, moving average, forward/backward forecast, equation label `<c:dispEq/>`, and `R²` `<c:dispRSqr/>`) and `<c:errBars>` (fixed, percentage, stdDev, stdErr, custom `+`/`-`, `x` & `y` directions, optional end caps) across Scatter, Column, Bar, and Line charts.
- **PPTX Embedded Video/Audio Poster Badges & Placeholders (`oxpage-pptx`)**: Detects `<a:videoFile>`, `<a:audioFile>`, `<a:wavAudioFile>`, and `<p14:media>` on `<p:pic>`, overlays centered vector play badges on video poster frames, and renders clean media placeholders when poster frames are omitted.
- **Chinese Official / Founder (`方正`) Font Aliases & Metrics (`oxpage-font`)**: Added metric equivalence and fallback chains for `方正小标宋简体` / `方正仿宋_GBK` / `方正楷体_GBK` / `方正黑体_GBK` / `华文中宋` / `华文仿宋` / `华文楷体` / `思源宋体` / `思源黑体`.

## [0.1.13] - 2027-01-01

### Added
- **DOCX Vertical Text & Header Watermarks (`oxpage-docx`, `oxpage-table`, `oxpage-pagination`)**: East Asian vertical table cells (`<w:textDirection w:val="tbRl|btLr"/>`), vertical DrawingML/VML textboxes (`<a:bodyPr vert="eaVert|vert270"/>`), diagonal translucent VML `<v:textpath>` header watermarks rendered behind body text, and namespaced `word/_rels/header*.xml.rels` / `footer*.xml.rels` media loading for header logos & image watermarks.
- **PPTX Gradient WordArt, Text Outlines & Per-Run Effects (`oxpage-pptx`)**: Renders `<a:rPr><a:gradFill>`, `<a:rPr><a:ln>` vector glyph outlines, and per-run `<a:effectLst>` shadows/glows/reflections.
- **True SVG Gradients (`oxpage-render`)**: Upgraded SVG export from flat single-stop fallback to real `<defs><linearGradient>` and `<radialGradient>` definitions.
- **XLSX Multi-Level PivotTable Styles & Full Print Header/Footer Codes (`oxpage-xlsx`)**: Parses `<rowItems>`/`<colItems>` subtotals & grand totals with `PivotStyleLight/Medium/Dark` palettes, plus `&P+N`, `&N`, `&A`, `&D`, `&T`, `&"Font,Bold Italic"`, `&12`, `&B/&I`, `&KRRGGBB`, and multi-line headers/footers.
- **Multi-Format Golden Suite & Modern Capability Showcase**: Added end-to-end DOCX/PPTX/XLSX SVG+PNG+PDF golden tests and `examples/samples/oxpage-modern-showcase.pptx`.

## [0.1.12] - 2027-01-01

### Added
- **18 Modern Excel 365 & Financial Functions (`oxpage-xlsx`)**: `VSTACK`, `HSTACK`, `TOCOL`, `TOROW`, `TAKE`, `DROP`, `CHOOSEROWS`, `CHOOSECOLS`, `WRAPROWS`, `WRAPCOLS`, `EXPAND`, `TRIMRANGE`, `FREQUENCY`, `PERCENTOF`, `VALUETOTEXT`, `ARRAYTOTEXT`, `XNPV`, and `XIRR` (including `_xlfn.` prefixed forms).
- **ChartEx Uncached `<cx:f>` Live Formula Hydration (`oxpage-xlsx`)**: Resolves live worksheet values and 2-column sparse hierarchical category ranges (`parent_categories` + `categories`) for uncached ChartEx charts, evaluating missing formula caches beforehand.

## [0.1.11] - 2027-01-01

### Added
- **Shared 187 ECMA-376 Preset Shapes, Arrows & `<wpg:wgp>` Groups (`oxpage-drawing`, `oxpage-docx`, `oxpage-xlsx`, `oxpage-pptx`)**: Extracted all 187 OOXML preset geometries, guide evaluator, and arrow-head builders into `oxpage-drawing` so DOCX (`<wpg:wgp>` group recursion + DrawingML shapes/arrows) and XLSX (`<xdr:sp>` / `<xdr:cxnSp>` preset shapes & arrow connectors) share the exact same geometry engine as PPTX.

## [0.1.10] - 2027-01-01

### Added
- **Uncached SmartArt 6-Family Auto-Layout (`oxpage-pptx`, `oxpage-docx`)**: Automatically synthesizes vector shapes and connectors directly from `diagrams/data*.xml` + `layout*.xml` when cached `diagrams/drawing*.xml` is missing (Process/Chevron, List, Cycle, Hierarchy/OrgChart via `cxnLst parOf`, Matrix, and Pyramid).

## [0.1.9] - 2027-01-01

### Added
- **DOCX Embedded Charts, ChartEx & SmartArt Rendering (`oxpage-docx`, `oxpage-pagination`)**: Parses and renders `<c:chart>`, `<cx:chart>`, and `<dgm:relIds>` SmartArt diagrams embedded inside WordprocessingML documents directly to the unified vector scene.

## [0.1.8] - 2027-01-01

### Added
- **Office 2016+ ChartEx (`<cx:chartSpace>`) Vector Engine (`oxpage-chart`, `oxpage-pptx`, `oxpage-xlsx`)**: Full pure-Rust parser and vector renderers for Waterfall (subtotals & connectors), Funnel, flat & 2-level hierarchical Squarified Treemap, 2-ring Sunburst, Box & Whisker (exclusive/inclusive quartiles, mean & outliers), and Histogram/Pareto, plus `<mc:AlternateContent>` skipping `<mc:Fallback>` when ChartEx succeeds.

## [0.1.7] - 2027-01-01

### Added
- **K12 STEM OMML Math, MathType OLE & WMF/EMF GBK (`oxpage-math`, `oxpage-pptx`, `oxpage-render`)**: Extended OMML node coverage (`m:sSubSup`, `m:acc`, `m:bar`, `m:func`, `m:limLow`, `m:limUpp`, `m:sPre`, `m:groupChr`, `m:borderBox`), PPTX `<mc:AlternateContent>` & MathType OLE `<p:pic>` extraction, and GBK text decoding inside WMF/EMF metafiles.

## [0.1.6] - 2027-01-01

### Added
- **WPS Showcase Templates**: Added `wps-academic-thesis.docx`, `wps-gov-redhead.docx`, and `wps-financial-charts.xlsx` with live Browser Playground previews.

## [0.1.0] - 2026-12-30

### Added
- Initial open-source release of the 18-crate pure-Rust, zero-AGPL `oxpage` workspace (`MIT OR Apache-2.0`).
- Top-level `oxpage` facade crate (`oxpage::open`, `oxpage::from_bytes`, `Engine`, `Document`) with `SharedFontManager` font reuse.
- Modern `oxpage` CLI (`oxpage render`, `oxpage info`, `--help`, `--version`).
- Full DOCX, PPTX (187 ECMA-376 preset shapes + effects + EMF/WMF/SVG), XLSX (120+ formulas + 1M-row SoA grid), shared DrawingML charts, CSV/TSV, and legacy OLE2/CFBF decoders.
- Unified SVG, `tiny-skia` PNG, and pure-Rust vector PDF 1.7 rendering backends.
- `oxpage` TypeScript SDK with compact `wasm-release` build profile (~`2.5 MB` gzipped) and zero-backend multi-format Browser Playground (`examples/browser-viewer`).
