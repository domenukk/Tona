# `tonband-au-host`

Out-of-process AudioUnit (`.component`) plugin host daemon for [`tonband`](../tonband/README.md) and [`tonarack`](../tonarack/README.md) on macOS (`publish = false`, standalone Cargo workspace).

## Overview

- **AudioUnit FFI (`target_os = "macos"`)**: Loads and drives macOS AudioUnit v2 plugins through CoreAudio (`coreaudio-sys`) for both real-time hosting (`--ipc-v2 --format au --shm <id> --plugin <path> ...`) and crash-isolated metadata scanning (`--scan --format au <plugin_path>`). Non-macOS hosts compile the IPC framing and test harness cleanly with a safe stub backend.
- **Binary shared-memory v2 transport**: Shares zero-copy audio buffers, MIDI events, parameter updates, and state payloads via [`tonband-daemon-common`](../tonband-daemon-common/README.md).

## Building & Testing

Spawned automatically by `tonband` and TonaRack on macOS when loading an AudioUnit plugin. Build and verify directly with `--manifest-path` (or `just check-hosts`):

```bash
cargo build --release --manifest-path crates/tonband-au-host/Cargo.toml
cargo clippy --manifest-path crates/tonband-au-host/Cargo.toml --all-targets -j 4 -- -D warnings
cargo test --manifest-path crates/tonband-au-host/Cargo.toml -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
