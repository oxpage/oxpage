# @oxpage/wasm

Pure-Rust, zero-AGPL Office document layout & rendering engine compiled to **WebAssembly** — render **DOCX, PPTX, XLSX, CSV/TSV, and legacy Office** files directly inside the browser or Node.js to **SVG, PNG, and vector PDF** with zero backend server.

- Live Playground & Docs: https://oxpage.github.io/oxpage/
- Source Repository: https://github.com/oxpage/oxpage
- License: `MIT OR Apache-2.0` (Zero AGPL)

## Install

```bash
npm install @oxpage/wasm
# or
pnpm add @oxpage/wasm
```

## Quick Start

```ts
import { createOxPage } from "@oxpage/wasm";

const oxpage = await createOxPage({
  // Optional: preload any TTF/OTF fonts for exact CJK/Latin typography
  fonts: ["/fonts/NotoSansSC-Regular.ttf"],
});

const doc = await oxpage.openFile(selectedFile);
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

## Build Locally from Source

```bash
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build
pnpm --dir packages/wasm test
```
