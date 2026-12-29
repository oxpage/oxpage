#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

OUT_DIR="${1:-_site}"

if [ ! -f packages/wasm/pkg/oxpage_wasm_bg.wasm ] || [ ! -f packages/wasm/dist/index.js ]; then
  echo "==> Building @oxpage/wasm..."
  pnpm --dir packages/wasm install --no-frozen-lockfile
  pnpm --dir packages/wasm build
fi

echo "==> Building React + shadcn/ui Playground, Showcase & Docs..."
pnpm --dir examples/browser-viewer install --no-frozen-lockfile
pnpm --dir examples/browser-viewer build

rm -rf "$OUT_DIR"
cp -r examples/browser-viewer/dist "$OUT_DIR"

echo "==> Built GitHub Pages static site in $OUT_DIR"
ls -lh "$OUT_DIR" "$OUT_DIR/samples"
du -sh "$OUT_DIR"
