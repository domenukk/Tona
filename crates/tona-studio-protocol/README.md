# `tona-studio-protocol`

Shared `no_std` + `alloc` wire protocol types (`Postcard` binary and optional `serde_json` JSON) for [`Tona`](https://github.com/domenukk/vibevy/blob/main/tona/README.md), [`tona-studio-core`](https://github.com/domenukk/vibevy/blob/main/crates/tona-studio-core/README.md), [`tona-studio-native`](https://github.com/domenukk/vibevy/blob/main/crates/tona-studio-native/README.md), [`tona-studio-wasm`](https://github.com/domenukk/vibevy/blob/main/crates/tona-studio-wasm/README.md), and `tona-server`.

## When to Use It

Add `tona-studio-protocol` when building custom clients, automation scripts, collaboration relays, or transport bridges that exchange typed studio intents, state snapshots, collaboration envelopes, or telemetry with a Tona studio worker or `tona-server`.

## Installation

```bash
# Default (std + JSON + Postcard)
cargo add tona-studio-protocol

# no_std + alloc (Postcard only)
cargo add tona-studio-protocol --no-default-features --features alloc
```

## Feature Flags & Public API

- **Features**: `default = ["std", "json"]`, `std`, `alloc`, `json`, `dev-tools` (enables the `gen_dart_protocol` repository codegen binary).
- **Modules & types**:
  - `ids`: Strongly-typed identifiers for tracks, clips, sections, projects, nodes, and peer sessions.
  - `intent`: `StudioIntent` variants covering timeline edits, piano roll notes, drum steps, mixer/FX controls, live scene launches, macros, sample warp/comping, and undo/redo.
  - `command` & `server`: `ClientEnvelope`, `ServerEnvelope`, transport/export requests, state slice deltas, rejection diagnostics, and 60 Hz telemetry frames.
  - `sync`: Span-level operational transformation (`SpanOp`), revision cursors, presence states, and role-lock wire payloads.
  - Serialization helpers: `serialize_postcard`, `deserialize_postcard`, `serialize_json`, and `deserialize_json`.
- **Codegen binary (`gen_dart_protocol`, `--features dev-tools`)**: Generates matching Dart classes and enums for `tona/` so Rust and Flutter share a single wire schema.

## Verification & Testing

```bash
# Check that committed Dart protocol bindings match Rust definitions
cargo run -p tona-studio-protocol --features dev-tools --bin gen_dart_protocol -- --check

# Run unit and doc tests
cargo test -p tona-studio-protocol -j 4 -- --test-threads=2
cargo test --doc -p tona-studio-protocol -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
