#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Building release CLI (oxpage)..."
cargo build --release -p oxpage-cli

BIN="$ROOT_DIR/target/release/oxpage"
TMP_OUT="$(mktemp -d)"
trap 'rm -rf "$TMP_OUT"' EXIT

echo ""
echo "==> Running reproducible single-document benchmarks (150 DPI PNG + Vector PDF)..."
for file in \
  examples/samples/oxpage-whitepaper-en.docx \
  examples/samples/oxpage-launch-deck-en.pptx \
  examples/samples/oxpage-benchmark-en.xlsx \
  examples/samples/revenue-summary.csv
do
  echo "--- $file (PNG @ 150 DPI) ---"
  "$BIN" render "$file" -o "$TMP_OUT/$(basename "$file")-png" --format png --dpi 150
  echo "--- $file (Vector PDF) ---"
  "$BIN" render "$file" -o "$TMP_OUT/$(basename "$file").pdf" --format pdf
done
