# `tona-studio-native`

Native C-ABI FFI bridge, background studio worker, and real-time CPAL audio engine host connecting [`tona-studio-core`](https://github.com/domenukk/vibevy/blob/main/crates/tona-studio-core/README.md), [`tona-project-store`](https://github.com/domenukk/vibevy/blob/main/crates/tona-project-store/README.md), [`tonalang`](https://github.com/domenukk/vibevy/blob/main/crates/tonalang/README.md), and [`tonband`](https://github.com/domenukk/vibevy/blob/main/crates/tonband/README.md) to desktop and mobile frontends such as [`Tona`](https://github.com/domenukk/vibevy/blob/main/tona/README.md).

## When to Use It

Use `tona-studio-native` as a Rust library (`rlib`) or dynamic library (`cdylib`) when embedding a full Tona studio runtime with native low-latency audio playback, recording, project persistence, and non-blocking callback push into Flutter (`dart:ffi`), Swift, Kotlin, or C/C++ host applications.

## Installation

```bash
cargo add tona-studio-native
```

To build the shared library (`libtona_studio_native.so` / `.dylib` / `tona_studio_native.dll`) directly from the workspace:

```bash
cargo build --release -p tona-studio-native
```

## Key Modules

- **`ffi`**: Panic-contained (`catch_unwind`) C-ABI entrypoints accepting [`tona-studio-protocol`](https://github.com/domenukk/vibevy/blob/main/crates/tona-studio-protocol/README.md) envelopes and delivering asynchronous state deltas, diagnostics, and 60 Hz audio telemetry to host listener callbacks (such as Dart `NativeCallable.listener`).
- **`worker`**: Dedicated background worker thread coordinating `StudioCore` intent reduction, sample-accurate CPAL sequence playback (including per-step parameter locks, MPE pitch bend, and transport clock), audio device preference switching, and recording.
- **`persistence`**: Durable project lifecycle, snapshot compaction, and UI session restoration backed by `FsProjectStore`.
- **`export`**: Background offline rendering for WAV, FLAC, stems, MIDI, and project bundle exports without blocking the UI or live audio callback.

## Testing

```bash
# Library and non-bundle integration tests (runs cleanly without prebuilt release/web artifacts)
cargo test -p tona-studio-native --lib -j 4 -- --test-threads=2
cargo test -p tona-studio-native --test native_push_test --test m37_1b_persistence_error_and_ui_session_test -j 4 -- --test-threads=2

# Full suite including whole-repository artifact freshness checks (see RELEASING.md §2)
cargo test -p tona-studio-native -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
