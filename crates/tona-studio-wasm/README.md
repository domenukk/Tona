# `tona-studio-wasm`

Web Worker WebAssembly bindings and Origin Private File System (OPFS) persistence bridge for browser [`Tona`](../../tona/README.md) builds (`publish = false`; compiled into `tona/web/pkg/` by `npm run build:wasm`).

_(To embed `tonband` or `Tona` in your own web app, game, or Node.js script, use [`tonband-wasm`](../tonband-wasm/README.md) — published to npm as `tonband` — and see [`docs/web_embedding.md`](../../docs/web_embedding.md).)_

## Overview

- Hosts [`tona-studio-core`](../tona-studio-core/README.md) inside a dedicated browser Web Worker (`src/worker/tona_studio_worker.ts`) via `tona_studio_wasm_init_for_project`, `tona_studio_wasm_handle_envelope`, and `tona_studio_wasm_execute_bridge_command_json`.
- Routes [`tona-studio-protocol`](../tona-studio-protocol/README.md) Postcard and JSON envelopes between the Flutter Web UI, the `AudioWorklet` runtime (`tona_studio_wasm_ingest_audio_telemetry_f32`, `tona_studio_wasm_drain_audio_messages_json`), and `#<hash>` WebSocket collaboration sessions.
- Persists local snapshots and recorded audio take manifests through OPFS (`tona_studio_wasm_attach_opfs_sync_handle`, `tona_studio_wasm_save_snapshot`, `tona_studio_wasm_register_recorded_take_pcm`).

## Building & Testing

```bash
# Build stripped browser WASM bundle into tona/web/pkg/
npm run build:wasm

# Run host-side Rust unit and parity tests
cargo test -p tona-studio-wasm -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
