#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

OUT_DIR="${1:-_site}"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/wasm" "$OUT_DIR/samples"

cp examples/browser-viewer/index.html examples/browser-viewer/app.js "$OUT_DIR/"
cp -r examples/samples/* "$OUT_DIR/samples/"
cp -r packages/wasm/dist "$OUT_DIR/wasm/dist"
cp -r packages/wasm/pkg "$OUT_DIR/wasm/pkg"

echo "==> Built static Playground site in $OUT_DIR"
du -sh "$OUT_DIR"
