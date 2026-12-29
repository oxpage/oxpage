# Contributing to oxpage

Thank you for your interest in contributing to **oxpage**!

## Engineering Guardrails

1. **Zero AGPL / GPL**: Never introduce AGPL or GPL dependencies. All crates must remain compatible with `MIT OR Apache-2.0`.
2. **Clean-Room & Standards-Based**: Implement features strictly from public specifications (ECMA-376 OOXML, MS-CFB/BIFF8/WW8/PPT, OpenType, Unicode UAX #14, ITU-R BT.709 / IEC 61966-2-1) and independent black-box interoperability tests. Never submit proprietary binaries, commercial fonts, or decompiled code.
3. **Memory & Panic Safety**:
   - `#![forbid(unsafe_code)]` is enabled workspace-wide.
   - Non-test code must not use `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, or `unimplemented!()`.
4. **Quality Gates**: Before opening a PR, ensure all checks pass:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Licensing of Contributions

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in `oxpage` shall be dual-licensed under `MIT OR Apache-2.0`, without any additional terms or conditions.
