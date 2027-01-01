# oxpage Architecture

`oxpage` is structured as a modular, zero-AGPL Rust workspace where every document format compiles into a **shared, format-agnostic vector scene IR** (`LayoutPage` / `ScenePage`) before emitting SVG, raster PNG, or vector PDF.

## End-to-End Pipeline

```mermaid
flowchart LR
    subgraph Input["Document Inputs"]
        DOCX[".docx"]
        PPTX[".pptx"]
        XLSX[".xlsx / .csv"]
        LEGACY[".doc / .xls / .ppt"]
    end

    subgraph Security["Hardening Layer (oxpage-model::limits)"]
        SEC["Bounded ZIP / XML Depth / Path Traversal / OOM Fuses"]
    end

    subgraph Parsers["Format Parsers & Solvers"]
        PDOCX["oxpage-docx + oxpage-math"]
        PPPTX["oxpage-pptx (187 prstGeom + WordArt + SmartArt)"]
        PXLSX["oxpage-xlsx (140+ Excel 365 Formulas / SoA Grid)"]
        PCHART["oxpage-chart (c:chartSpace + cx:chartSpace ChartEx)"]
    end

    subgraph Layout["Shared Typography & Layout"]
        FONT["oxpage-font (fontdb + ttf-parser + ODTTF)"]
        SHAPE["oxpage-shaping (rustybuzz + unicode-bidi)"]
        PAG["oxpage-layout + oxpage-table + oxpage-pagination + oxpage-drawing"]
    end

    subgraph IR["Unified Scene IR"]
        SCENE["ScenePage / SceneCmd (Paths, Glyphs, Images, Effects)"]
    end

    subgraph Backends["Render Backends (oxpage-render)"]
        SVG["Standalone SVG"]
        PNG["tiny-skia CPU PNG"]
        PDF["pdf-writer Vector PDF 1.7"]
        WASM["oxpage-wasm / oxpage"]
    end

    DOCX & PPTX & XLSX & LEGACY --> SEC
    SEC --> PDOCX & PPPTX & PXLSX
    PDOCX & PPPTX & PXLSX --> PCHART
    PDOCX --> PAG
    FONT --> SHAPE --> PAG
    FONT --> PPPTX & PXLSX
    PAG & PPPTX & PXLSX & PCHART --> SCENE
    SCENE --> SVG & PNG & PDF & WASM
```

## Design Principles

1. **Single Layout Tree for All Outputs**: SVG, `tiny-skia` PNG, and `pdf-writer` PDF consume the exact same `ScenePage` / `SceneCmd` stream so pagination, line breaks, and coordinates never drift between preview and PDF export.
2. **Memory-Safe & Sandbox-Friendly**: `#![forbid(unsafe_code)]` and `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` apply across all library crates, ensuring malformed untrusted files produce structured `Result` errors instead of crashes.
3. **Thread-Safe Font Reuse**: `SharedFontManager` loads system or custom TTF/OTF/ODTTF fonts once and shares metrics across concurrent renders without re-scanning disk.
4. **First-Class WebAssembly**: Every core crate avoids platform-specific C libraries and panicking `std::time` calls on `wasm32-unknown-unknown`, compiling into a single ~2.5 MB gzipped WASM binary.
