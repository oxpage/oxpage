#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Building oxpage-wasm (wasm32-unknown-unknown, profile=wasm-release)..."
cargo build --locked -p oxpage-wasm --target wasm32-unknown-unknown --profile wasm-release

echo "==> Generating WebAssembly ESM bindings into packages/wasm/pkg/..."
rm -rf packages/wasm/pkg
wasm-bindgen \
  --target web \
  --out-dir packages/wasm/pkg \
  target/wasm32-unknown-unknown/wasm-release/oxpage_wasm.wasm

if command -v wasm-opt >/dev/null 2>&1; then
  echo "==> Optimizing WASM binary with wasm-opt -Oz..."
  wasm-opt -Oz packages/wasm/pkg/oxpage_wasm_bg.wasm -o packages/wasm/pkg/oxpage_wasm_bg.wasm
fi

ls -lh packages/wasm/pkg/
if command -v gzip >/dev/null 2>&1; then
  GZIP_BYTES=$(gzip -9 -c packages/wasm/pkg/oxpage_wasm_bg.wasm | wc -c)
  echo "==> Gzipped WASM size: $((GZIP_BYTES / 1024)) KiB ($GZIP_BYTES bytes)"
fi
