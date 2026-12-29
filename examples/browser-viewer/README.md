# oxpage Browser Playground, Showcase & Docs

Zero-backend, 100% client-side Office document Playground, Bilingual Showcase, and Developer Documentation built with **React 19 + Vite + TypeScript + Tailwind CSS v4 + shadcn/ui (Radix UI)** and powered by `@oxpage/wasm` — ready for local development and automatic GitHub Pages deployment.

## Run Locally

```bash
# 1. Build the WASM binary & TypeScript wrapper
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build

# 2. Install & launch the React + shadcn/ui viewer
pnpm --dir examples/browser-viewer install
pnpm --dir examples/browser-viewer dev
# Open http://127.0.0.1:4173
```

## Build & Deploy for GitHub Pages

```bash
bash scripts/build-pages.sh _site
```

GitHub Actions (`.github/workflows/pages.yml`) compiles `@oxpage/wasm`, verifies all sample templates, builds the React + shadcn/ui static site (`base: "./"` with `.nojekyll` and `404.html`), and publishes `_site/` to GitHub Pages on every push to `main`. In your repository settings, enable **Settings → Pages → Source: GitHub Actions**.

## Views Included

- **Playground (`#playground`)**: Interactive zero-backend WASM viewer with `Live Preview | Integration Code` tabs, left page thumbnail rail (`ScrollArea`), floating zoom/page dock, XLSX sheet/viewport tabs, dynamic TTF/OTF font loader, PNG & Vector PDF export, and a 1-click switcher across all 7 generated bilingual templates.
- **Showcase (`#showcase`)**: Filterable gallery (by format and by EN/中文 edition) of all 7 generated DOCX / PPTX / XLSX / CSV templates + Slide 3 native chart highlight, with real rendered thumbnails, direct source download, and 1-click online preview.
- **Docs (`#docs/quick-start`)**: 3-column bilingual (`EN / 中文`) developer documentation covering Quick Start, Browser WASM SDK, CLI Reference, and Architecture & GitHub Pages deployment.
