# Changelog

All notable changes to `oxpage` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-30

### Added
- Initial open-source release of the 18-crate pure-Rust, zero-AGPL `oxpage` workspace (`MIT OR Apache-2.0`).
- Top-level `oxpage` facade crate (`oxpage::open`, `oxpage::from_bytes`, `Engine`, `Document`) with `SharedFontManager` font reuse.
- Modern `oxpage` CLI (`oxpage render`, `oxpage info`, `--help`, `--version`).
- Full DOCX, PPTX (187 ECMA-376 preset shapes + effects + EMF/WMF/SVG), XLSX (120+ formulas + 1M-row SoA grid), shared DrawingML charts, CSV/TSV, and legacy OLE2/CFBF decoders.
- Unified SVG, `tiny-skia` PNG, and pure-Rust vector PDF 1.7 rendering backends.
- `@oxpage/wasm` TypeScript SDK with compact `wasm-release` build profile (~`2.5 MB` gzipped) and zero-backend multi-format Browser Playground (`examples/browser-viewer`).
