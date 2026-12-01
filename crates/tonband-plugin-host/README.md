# `tonband-plugin-host`

Out-of-process VST3 plugin host daemon for [`tonband`](../tonband/README.md) and [`tonarack`](../tonarack/README.md). Runs as a standalone Cargo workspace (`publish = false`) and uses permissive crates.io `vst3 = "0.3"` COM bindings (`MIT OR Apache-2.0`, zero GPL dependencies).

## Overview

- **Process isolation & metadata scanning**: Loads third-party `.vst3` binaries via `libloading` in an isolated child process for both real-time processing (`--ipc-v2 --format vst3 --shm <id> --plugin <path> ...`) and crash-isolated plugin discovery (`--scan --format vst3 <plugin_path>`).
- **Binary shared-memory v2 transport**: Exchanges multi-channel audio blocks, sample-offset MIDI events, audio-rate parameter modulation (`IParameterChanges`), and plugin state snapshots through bounds-checked shared memory ([`tonband-daemon-common`](../tonband-daemon-common/README.md)) synchronized with OS kernel event pairs on Unix and Windows.

## Building & Testing

Spawned automatically by `tonband` and TonaRack when scanning or hosting VST3 plugins. Build and verify directly with `--manifest-path` (or `just check-hosts`):

```bash
cargo build --release --manifest-path crates/tonband-plugin-host/Cargo.toml
cargo clippy --manifest-path crates/tonband-plugin-host/Cargo.toml --all-targets -j 4 -- -D warnings
cargo test --manifest-path crates/tonband-plugin-host/Cargo.toml -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
