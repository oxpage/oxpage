# oxdoc Browser Viewer Example

Zero-backend, 100% client-side Office document viewer powered by `@oxdoc/wasm`.

## Run Locally

```bash
# 1. Build the WASM binary & TypeScript wrapper
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build

# 2. Start the static demo server
node examples/browser-viewer/server.mjs
# Open http://127.0.0.1:4173
```

Features demonstrated:
- Drag-and-drop preview for `.docx`, `.pptx`, `.xlsx`, `.csv`, `.tsv`, `.doc`, `.xls`, `.ppt`
- Dynamic browser-side TTF/OTF font registration into WebAssembly
- Instant multi-page SVG rendering, zoom controls, PNG export (`tiny-skia`), and pure-Rust vector PDF export
