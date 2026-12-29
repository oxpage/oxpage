# oxdoc

> **Pure-Rust, zero-AGPL Office document layout and rendering engine.**
>
> High-fidelity parsing, OpenType text shaping, pagination, formula evaluation, charting, and vector/raster rendering for **DOCX, PPTX, XLSX, CSV/TSV, and legacy Office formats** — with **SVG, PNG, vector PDF**, and **WebAssembly** outputs. No LibreOffice, no headless browser, and no external office suite required.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust Edition 2024](https://img.shields.io/badge/rust-2024%20(1.88%2B)-orange.svg)](https://www.rust-lang.org)
[![Unsafe Forbidden](https://img.shields.io/badge/unsafe-forbid-brightgreen.svg)](#safety--security)

---

## Highlights / 核心特性

- **100% Pure Rust & Zero AGPL (`#![forbid(unsafe_code)]`)**: Runs anywhere — Linux containers, macOS, Windows, and browsers via WebAssembly — without installing LibreOffice, Microsoft Office, or any copyleft runtime.
- **Unified Multi-Format Architecture**:
  - **Word (`oxdoc-docx`, `oxdoc-layout`, `oxdoc-pagination`, `oxdoc-table`)**: Full OOXML WordprocessingML parsing, East Asian / CJK kinsoku line-breaking, auto-spacing, document grid, multi-column sections, headers/footers, footnotes/endnotes, nested cross-page tables, DrawingML + VML shapes, OMML math (`oxdoc-math`), and dynamic field evaluation.
  - **Presentations (`oxdoc-pptx`, `oxdoc-drawing`)**: Slide / Layout / Master inheritance, all 187 ECMA-376 preset geometries (`a:prstGeom`), linear-RGB DrawingML color transforms, gradients & pattern fills, themed tables (`tableStyles.xml`), `a:normAutofit`, EMF/WMF/SVG vector graphics, and shadow/glow/reflection effects.
  - **Spreadsheets (`oxdoc-xlsx`)**: Columnar SoA sparse grid engineered for 1M+ rows, 120+ Excel formula functions, rich number formatting (accounting, localized dates, CJK numerals, conditional colors), merged cells, conditional formatting (data bars, color scales, icon sets), PivotTable cache views, and print pagination.
  - **Shared Charts (`oxdoc-chart`)**: Shared DrawingML `c:chartSpace` vector layout engine across DOCX, PPTX, and XLSX.
  - **Legacy & Text Formats (`oxdoc-legacy`)**: Pure-Rust CFBF/OLE2 decoding (`.doc`, `.xls`, `.ppt`), container-sniffed Office variants, streaming UTF-8/GBK `.csv`/`.tsv`, and OOXML Standard/Agile decryption.
- **Unified Rendering Backends (`oxdoc-render`)**: Shared `LayoutPage` / `ScenePage` intermediate representation emitting **SVG**, **`tiny-skia` PNG**, and **vector PDF (`pdf-writer`)** with OpenType glyph shaping (`rustybuzz` + `unicode-bidi`).
- **Built-in Hardening**: Bounded ZIP decompression & expansion-ratio guards, XML nesting depth limits, canvas/grid OOM fuses, and strict `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` across every crate.

---

## Workspace Crates / 架构模块

| Crate | Responsibility |
| --- | --- |
| `oxdoc-model` | Shared geometry, color (`sRGB` / `LinearRgba`), `LayoutPage`, `ScenePage`, and security limits |
| `oxdoc-font` | `fontdb` + `ttf-parser` font discovery, metric-compatible fallback chains, ODTTF font loading |
| `oxdoc-shaping` | `rustybuzz` OpenType shaping, `unicode-bidi`, East Asian vertical metrics & CJK auto-spacing |
| `oxdoc-layout` | Line breaking (UAX #14 + CJK kinsoku), justification, inline & floating object layout |
| `oxdoc-table` | Cross-page table layout, autofit width calculation, border conflict resolution |
| `oxdoc-pagination` | Section breaks, headers/footers, footnotes, widow/orphan & `keepNext` pagination |
| `oxdoc-drawing` | DrawingML geometry helpers, text wrapping (`wrapSquare`, `wrapTight`), bounding boxes |
| `oxdoc-math` | OMML (`m:oMath`) parser & mathematical typesetting engine |
| `oxdoc-chart` | Shared OOXML DrawingML chart (`c:chartSpace`) layout engine |
| `oxdoc-docx` | OOXML WordprocessingML (`.docx`) parser & document compiler |
| `oxdoc-pptx` | OOXML PresentationML (`.pptx`) parser, 187 preset shapes & slide scene compiler |
| `oxdoc-xlsx` | OOXML SpreadsheetML (`.xlsx`) parser, formula evaluator, numFmt & 1M-row grid layout |
| `oxdoc-legacy` | OLE2/CFBF legacy binary formats, CSV/TSV auto-detection, OOXML encryption |
| `oxdoc-render` | Unified SVG, `tiny-skia` PNG, vector PDF, Gaussian effects & EMF/WMF/SVG rendering |
| `oxdoc-wasm` | `wasm-bindgen` browser bindings for client-side layout & SVG rendering |
| `oxdoc-cli` | Command-line tool (`oxdoc`) for converting documents to SVG, PNG, PDF, or layout JSON |
| `oxdoc-testing` | Synthetic document builders and automated regression harness |

---

## Quick Start / 快速上手

### Build & Test

```bash
cargo test --workspace
cargo build --release -p oxdoc-cli
```

### Render a Document with the CLI

```bash
# Render DOCX / PPTX / XLSX to PNG, SVG, or vector PDF
cargo run --release -p oxdoc-cli -- render-png input.docx ./out --dpi 150
cargo run --release -p oxdoc-cli -- render-svg input.docx ./out

# Run the minimal Rust embedding example
cargo run -p oxdoc-cli --example render_csv
```

### Browser & WebAssembly (`@oxdoc/wasm`)

```bash
# 1. Build the release WASM binary + TypeScript SDK
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build
pnpm --dir packages/wasm test

# 2. Launch the zero-backend interactive browser viewer
node examples/browser-viewer/server.mjs
# Open http://127.0.0.1:4173
```

```ts
import { createOxDoc } from "@oxdoc/wasm";

const oxdoc = await createOxDoc();
const doc = await oxdoc.openFile(file);

container.innerHTML = doc.renderPageSvg(0);
const pngBytes = doc.renderPagePng(0, 150);
const pdfBytes = doc.exportPdf();
doc.dispose();
```

---

## Safety & Security

- `#![forbid(unsafe_code)]` workspace-wide
- `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` in non-test code
- Zero AGPL / GPL dependencies
- Built-in decompression bomb and malformed XML protection (`oxdoc_model::limits`)

See [SECURITY.md](./SECURITY.md) for vulnerability reporting guidelines.

## Contributing

Contributions are welcome! Please read [CONTRIBUTING.md](./CONTRIBUTING.md) before opening a pull request.

## License

Dual-licensed under either of:

- **MIT License** ([LICENSE-MIT](./LICENSE-MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](./LICENSE-APACHE))

at your option.
