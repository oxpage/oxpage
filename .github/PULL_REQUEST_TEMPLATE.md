## Summary

- What does this PR change and why?
- Link related issues (e.g. `Closes #123`).

## Compliance & Safety Checklist

- [ ] Zero AGPL / GPL dependencies introduced (`MIT OR Apache-2.0` compatible)
- [ ] Clean-room & standards-based implementation (no proprietary binaries, fonts, or decompiled code)
- [ ] No `unsafe` code, and no `.unwrap()` / `.expect()` / `panic!()` in non-test code
- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace` passes
- [ ] If WASM or TS changed: `pnpm --dir packages/wasm run build && pnpm --dir packages/wasm test` passes
