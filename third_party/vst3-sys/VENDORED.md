# vst3-sys (vendored)

Copy of https://github.com/robbert-vdh/vst3-sys at branch `fix/drop-box-from-raw`
(commit `b3ff4d775940f5b476b9d1cca02a90e07e1922a2`), the branch nih-plug uses.

It replaces the git dependency through `[patch."https://github.com/robbert-vdh/vst3-sys.git"]`
in the root `Cargo.toml` and in `crates/tonband-plugin-host/Cargo.toml`.

Local changes:

- `com/src/lib.rs`: the `vtable!` macro no longer ends its expression with `;`.
  The old form trips `semicolon_in_expressions_from_macros`, which rustc is turning
  into a hard error (rust-lang/rust#79813). Every `nih_export_vst3!` user hit it.
- `src/base/ipersistant.rs`, `src/vst/ivstmidicontroller.rs`: removed. Both held only a
  `todo` comment, so their glob re-exports raised `unused_imports` warnings.
- `Cargo.toml`: dropped the nested `[workspace]`, the examples and their
  dev-dependencies. They are not part of the library.

Remove this copy once upstream ships the macro fix on the branch nih-plug uses.
