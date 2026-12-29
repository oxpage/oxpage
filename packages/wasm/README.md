# @oxdoc/wasm

Pure-Rust, zero-AGPL Office document layout & rendering engine compiled to **WebAssembly** — render **DOCX, PPTX, XLSX, CSV/TSV, and legacy Office** files directly inside the browser or Node.js to **SVG, PNG, and vector PDF** with zero backend server.

## Install / Build Locally

```bash
# Build Rust -> WASM bindings and TypeScript dist/
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build
```

## Quick Start

```ts
import { createOxDoc } from "@oxdoc/wasm";

const oxdoc = await createOxDoc({
  // Optional: preload any TTF/OTF fonts for exact CJK/Latin typography
  fonts: ["/fonts/NotoSansSC-Regular.ttf"],
});

const doc = await oxdoc.openFile(selectedFile);
console.log(doc.kind, doc.pageCount, doc.metadata);

// Render page 0 to crisp SVG with embedded images
container.innerHTML = doc.renderPageSvg(0);

// Or render to PNG bytes at 150 DPI
const pngBytes = doc.renderPagePng(0, 150);

// Or export the entire document to a pure-Rust vector PDF
const pdfBytes = doc.exportPdf();

// Free WASM memory when done
doc.dispose();
```
