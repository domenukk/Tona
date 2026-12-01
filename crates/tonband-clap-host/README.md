# `tonband-clap-host`

Out-of-process CLAP plugin host daemon for [`tonband`](../tonband/README.md) and [`tonarack`](../tonarack/README.md). Runs as a standalone Cargo workspace (`publish = false`) built on `clap-sys` (`MIT`).

## Overview

- **Process isolation & metadata scanning**: Loads external `.clap` plugins via `libloading` in a separate child process for both live DSP execution (`--ipc-v2 --format clap --shm <id> --plugin <path> ...`) and isolated parameter/port probing (`--scan --format clap <plugin_path>`).
- **Binary shared-memory v2 transport**: Exchanges audio buffers, chronologically merged note and parameter events (`ClapInEvents`), latency/tail queries, and plugin state streams over bounds-checked shared memory ([`tonband-daemon-common`](../tonband-daemon-common/README.md)) with OS event pairs on Unix and Windows.

## Building & Testing

Spawned automatically by `tonband` and TonaRack when scanning or hosting sandboxed CLAP plugins. Build and verify directly with `--manifest-path` (or `just check-hosts`):

```bash
cargo build --release --manifest-path crates/tonband-clap-host/Cargo.toml
cargo clippy --manifest-path crates/tonband-clap-host/Cargo.toml --all-targets -j 4 -- -D warnings
cargo test --manifest-path crates/tonband-clap-host/Cargo.toml -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
