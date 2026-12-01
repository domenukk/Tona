# `tona-studio-core`

Deterministic `no_std` + `alloc` state machine, AST code-lens synchronizer, operational transformation engine, and per-user undo stack powering [`Tona`](https://github.com/domenukk/vibevy/blob/main/tona/README.md) across both native (`tona-studio-native`) and browser Web Worker (`tona-studio-wasm`) runtimes.

## When to Use It

Add `tona-studio-core` when building a custom DAW frontend, collaborative `.tona` editor, or headless project automation tool that needs bidirectional synchronization between structured UI intents ([`tona-studio-protocol`](https://github.com/domenukk/vibevy/blob/main/crates/tona-studio-protocol/README.md)) and canonical [`tonalang`](https://github.com/domenukk/vibevy/blob/main/crates/tonalang/README.md) source text with automatic rollback on invalid edits.

## Installation

```bash
cargo add tona-studio-core
```

_(Feature `tonalang` is enabled by default for full AST code-lens lowering and validation; `--no-default-features` compiles the pure protocol/state reducer without the compiler.)_

## Key Public Types & Functions

- **`state` & `slices`**: Canonical studio document model and granular UI slice projections (transport, arrangement timeline, mixer channels/returns, device racks, piano roll, drum racks, macros, and live clip matrix).
- **`intents`**: `reduce_intent`, `StateDelta`, `DomainKind`, `Reject`, `sync_state_from_code_lens`, `sync_state_with_document_lens`, and `validate_ui_intent_candidate_source` (pre-validates every candidate `.tona` rewrite and rolls back atomically on syntax/domain errors).
- **`sync_engine`**: `SyncStudioCore` and `StudioCoreSyncExt` for multi-peer Span-OT rebasing, revision tracking, and `// role_lock:` enforcement.
- **`user_undo` & `agent_threads`**: Per-actor scoped undo/redo stacks and structured co-producer conversation/diff journals.
- **Helpers**: `extract_document_lens_json(code)` and `extract_module_catalog_json()`.

## Testing

```bash
cargo test -p tona-studio-core -j 4 -- --test-threads=2
cargo test --doc -p tona-studio-core -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
