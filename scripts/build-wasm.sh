#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Building oxdoc-wasm (wasm32-unknown-unknown, release)..."
cargo build -p oxdoc-wasm --target wasm32-unknown-unknown --release

echo "==> Generating WebAssembly ESM bindings into packages/wasm/pkg/..."
rm -rf packages/wasm/pkg
wasm-bindgen \
  --target web \
  --out-dir packages/wasm/pkg \
  target/wasm32-unknown-unknown/release/oxdoc_wasm.wasm

if command -v wasm-opt >/dev/null 2>&1; then
  echo "==> Optimizing WASM binary with wasm-opt -Oz..."
  wasm-opt -Oz packages/wasm/pkg/oxdoc_wasm_bg.wasm -o packages/wasm/pkg/oxdoc_wasm_bg.wasm
fi

ls -lh packages/wasm/pkg/
