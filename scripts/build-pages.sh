#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

OUT_DIR="${1:-_site}"

if [ ! -f packages/wasm/pkg/oxpage_wasm_bg.wasm ] || [ ! -f packages/wasm/dist/index.js ]; then
  echo "==> Building oxpage..."
  pnpm --dir packages/wasm install --no-frozen-lockfile
  pnpm --dir packages/wasm build
fi

echo "==> Building React + shadcn/ui Playground, Showcase & Docs..."
pnpm --dir examples/browser-viewer install --no-frozen-lockfile
pnpm --dir examples/browser-viewer build

rm -rf "$OUT_DIR"
cp -r examples/browser-viewer/dist "$OUT_DIR"
printf 'oxpage.cc\n' > "$OUT_DIR/CNAME"

# Embed official GitHub Actions Pages deploy workflow so oxpage/oxpage.github.io
# always deploys via actions/deploy-pages@v4 instead of legacy branch-based builds.
mkdir -p "$OUT_DIR/.github/workflows"
cat > "$OUT_DIR/.github/workflows/deploy.yml" <<'YAML'
name: Deploy static site to GitHub Pages

on:
  push:
    branches: [main]
  workflow_dispatch:

permissions:
  contents: read
  pages: write
  id-token: write

concurrency:
  group: pages
  cancel-in-progress: true

jobs:
  deploy:
    environment:
      name: github-pages
      url: ${{ steps.deployment.outputs.page_url }}
    runs-on: ubuntu-latest
    steps:
      - name: Checkout
        uses: actions/checkout@v4
      - name: Setup Pages
        uses: actions/configure-pages@v5
      - name: Upload artifact
        uses: actions/upload-pages-artifact@v3
        with:
          path: "."
      - name: Deploy to GitHub Pages
        id: deployment
        uses: actions/deploy-pages@v4
YAML

echo "==> Built GitHub Pages static site in $OUT_DIR"
ls -lh "$OUT_DIR" "$OUT_DIR/samples"
du -sh "$OUT_DIR"
