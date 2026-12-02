<div align="center">

<p>
  <img src="https://raw.githubusercontent.com/domenukk/tona/main/assets/brand/tona_studio_tin_reel.svg" alt="Tona emblem" height="84" />
</p>

<h1>Tona Language (<code>tonalang</code>)</h1>

<p>
  Compiler, canonical formatter (<code>tona-fmt</code>), surgical AST lens, real-time &amp; offline <code>AudioRuntime</code>, CLI renderer (<code>tona-render</code>), and opt-in collaboration server (<code>tona-server</code>) for <code>.tona</code> music and GPU shaders (<code>MIT OR Apache-2.0</code>).
</p>

<p>
  <a href="#installation">Install</a> &middot;
  <a href="#overview">Overview</a> &middot;
  <a href="#cargo-feature-flags">Features</a> &middot;
  <a href="#rust-quick-start-offline-render-wavflac-export--live-reload">Quick Start</a> &middot;
  <a href="#cli-binaries">CLI Binaries</a> &middot;
  <a href="https://github.com/domenukk/tona/blob/main/crates/tonalang/SPEC.md">SPEC</a>
</p>

</div>

## Installation

```bash
# Strictly permissive default build (WAV, FLAC, OGG, PNG; zero LGPL/GPL or HTTP/async server crates)
cargo add tonalang

# Opt in to 320 kbps LAME MP3 export (LGPL-3.0-or-later; see THIRD_PARTY_NOTICES.md)
cargo add tonalang --features mp3

# Enable the axum-based HTTP + WebSocket collaboration server
cargo add tonalang --features server
```

## Overview

- **Embedding & Offline Rendering (`tonalang::prelude::*`, `render_script`)**: Compiles and renders `.tona` source strings to stereo PCM (`RenderedAudio`), 16-bit RIFF/WAVE (`to_wav16_bytes` / `render_script_wav16`), lossless FLAC (`to_flac16_bytes` / `render_script_flac16`), and Ogg out of the box with zero copyleft C encoders (`.mp3` export is opt-in via `--features mp3`).
- **Compiler & Diagnostics (`tonalang::compile`)**: Lexes, parses, and evaluates `.tona` files (including `use` imports, the embedded `stdlib/` instrument/drum/FX library, performance `macro` declarations, `mix` routing, and custom WGSL shaders) into a `CompiledGraph` with line/column diagnostics (`DiagnosticCode`).
- **Canonical Formatter (`format_script`, `tona_fmt_fix`, `tona-fmt`)**: Idempotent source formatter matching [`SPEC.md`](https://github.com/domenukk/tona/blob/main/crates/tonalang/SPEC.md) plus automated migration of deprecated spellings (`--fix`).
- **Surgical AST Lens (`tonalang::lens`)**: Byte-exact span projection, context-aware autocomplete (`get_touch_completions`), and formatting-preserving literal/tag edits (`apply_value_scrub_checked`, `apply_tag_selection`) used by live-coding editors and [`Tona`](https://github.com/domenukk/tona/blob/main/tona/README.md).
- **Real-Time Audio Runtime (`tonalang::AudioRuntime`)**: Starts directly from source via `AudioRuntime::from_script`, renders interleaved or planar callback blocks (`render_interleaved_into`, `render_planar_into`), hot-reloads scripts at bar boundaries without interrupting playback on syntax errors (`hot_reload_script`), and supports smooth section morphing, warm seek (`seek_to_beat_warm`), and live parameter/macro control (`update_parameter_live`).

## Cargo Feature Flags

| Feature         | Default | License Note               | Description                                                                                                                                                         |
| :-------------- | :-----: | :------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `default`       |   Yes   | Permissive                 | Enables `std`, `all_modules`, and `native-codecs` (`mp3`, `server`, and `flm` stay disabled)                                                                        |
| `std`           |   Yes   | Permissive                 | Standard library I/O, JSON protocol support, and native [`tona-video`](https://github.com/domenukk/tona/blob/main/crates/tona-video/README.md) GPU shader rendering |
| `all_modules`   |   Yes   | Permissive                 | Enables the complete `tonband` synthesizer, sampler, filter, and effect catalog                                                                                     |
| `native-codecs` |   Yes   | Permissive                 | Enables pure-Rust Ogg-FLAC output and PNG listening charts alongside built-in WAV and FLAC export                                                                   |
| `mp3`           |   No    | Opt-in `LGPL-3.0-or-later` | Opt-in 320 kbps LAME MP3 export via `tonband/mp3-lame` (see [`THIRD_PARTY_NOTICES.md`](https://github.com/domenukk/tona/blob/main/THIRD_PARTY_NOTICES.md))          |
| `server`        |   No    | Permissive                 | Opt-in single-port `axum` / `hyper` / `tokio` HTTP + WebSocket studio server (`tona-server`), Span-OT sync, and AI Co-Producer tools                                |
| `flm`           |   No    | Permissive                 | Opt-in neural lyric/speech vocal synthesis backend (`tonband/flm`)                                                                                                  |
| `wasm`          |   No    | Permissive                 | Direct `wasm-bindgen` bindings for `wasm32-unknown-unknown` builds                                                                                                  |

## Rust Quick Start: Offline Render, WAV/FLAC Export, & Live Reload

```rust
use tonalang::prelude::*;

let raw = r#"
bpm: 124
root: C3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.30)
#loop 2bars {
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]
}
song {
    #loop
}
"#;

let formatted = format_script(raw);
assert_eq!(formatted, format_script(&formatted));

// One-call offline render + pure-Rust PCM16 WAV and lossless FLAC16 export:
let audio = render_script(&formatted, 48_000.0, Some(0.5))?;
assert_eq!(audio.frames(), 24_000);
assert!(audio.peak_amplitude() > 1.0e-3);
assert_eq!(&audio.to_wav16_bytes()?[..4], b"RIFF");
assert_eq!(&audio.to_flac16_bytes()?[..4], b"fLaC");

// Real-time game / live-coding playback with bar-quantized hot-reload:
let mut runtime = AudioRuntime::from_script(&formatted, 48_000.0)?;
runtime.update_parameter_live("lead", "cutoff", 2_600.0);

let mut callback = [0.0_f32; 512];
assert_eq!(runtime.render_interleaved_into(&mut callback), 256);

let warnings = runtime.hot_reload_script(&formatted)?;
assert!(warnings.is_empty());
# Ok::<(), ScriptError>(())
```

Run the standalone Cargo API and adaptive game-music examples:

```bash
cargo run --release -p tonalang --example game_adaptive_music
cargo run --release -p tonalang --example render_track
cargo run --release -p tonalang --example render_jazz
cargo run --release -p tonalang --example render_lofi
```

## Custom DSP Modules, External Plugins, & Pluggable `ferrisLM` AI Runtime

- **Zero-Boilerplate Module Pickup & Runtime Registration**: `tonalang` derives constructors, inline `.fx(...)` chain methods, parameter bounds/units/enums, and autocomplete directly from `tonband`'s `ModuleRegistry`. External Rust embedders can also register custom `#[audio_node]` processors at runtime via `tonalang::register_custom_module(ModuleDescriptor { ... })` (`tonalang::prelude::*`) and immediately use them in `.tona` scripts (`lead = Saw().my_custom_fx(drive: 2.4)`).
- **External Binary Plugins (`Vst3`, `Clap`, `AudioUnit`)**: Plugins work both as instrument generators (`serum = Vst3("Serum.vst3")`, `diva = Clap("Diva.clap")`) and as inline FX chain stages (`lead = Saw().vst3("Pro-Q3.vst3").clap_plugin("Space.clap")`), supporting parameter automation (`lead.vst3.p7 = 0.42`, `serum.param(12) = 0.85`), modulation (`lfo * 0.4 -> serum.param(12)`), multi-out routing (`vst.aux(1) -> fx1`), and graceful headless pass-through (`W011`) when a binary is absent.
- **Pluggable `ferrisLM` / `agy-bridge` Co-Producer (`--features server`)**: Supports both out-of-the-box HTTP `/v1/chat/completions` multi-turn `#[llm_tool]` execution against `flm serve` (`http://127.0.0.1:8080/v1`) and in-process `agy_bridge::agent::Runtime` injection via `tonalang::agent_tools::install_coproducer_agy_bridge(flm_agy_bridge::flm_bridge())` (or `install_coproducer_agy_runtime`).

## CLI Binaries

| Binary         | Required Features      | Purpose & Example                                                                                                                                                                                                                                                                                                               |
| :------------- | :--------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `tona-render`  | `std`, `native-codecs` | Offline `.wav`/`.flac`/`.ogg` (plus `.mp3` with `--features mp3`) and `--video` exporter, `--target-lufs` normalizer, `--stems`/`--solo`/`--export-instruments`/`--export-melody`, `--analyze`, and `--listen`. Full flag reference in [`docs/tona_render.md`](https://github.com/domenukk/tona/blob/main/docs/tona_render.md). |
| `tona-fmt`     | `std`                  | Canonical `.tona` formatter (`tona-fmt song.tona`, `tona-fmt --check examples/*.tona`, `tona-fmt --fix legacy.tona`).                                                                                                                                                                                                           |
| `tona-measure` | `std`, `native-codecs` | Multi-threaded per-track and stem loudness/spectral analyzer (`tona-measure song.tona -d 16 -s 48000`) and non-trivia lexer token counter (`tona-measure --tokens song.tona`).                                                                                                                                                  |
| `tona-server`  | `server`               | Collaborative HTTP + WebSocket studio server (`cargo run --release -p tonalang --features server --bin tona-server -- --port 3000`). Defaults to `127.0.0.1`; requires `--auth-token` or `TONA_SERVER_AUTH_TOKEN` on non-loopback `--host`.                                                                                     |
| `tona_test`    | `std`, `dev-tools`     | Opt-in declarative `.tona` test suite runner supporting `--filter <PATTERN>`, `--fail-fast`, `--json`, and `-v` (`cargo run -p tonalang --features dev-tools --bin tona_test`).                                                                                                                                                 |

Additional opt-in repository developer utilities (`--features dev-tools`): `module-tester` (per-module DSP probe) and `gen_reference_docs` (regenerates or `--check`s `docs/reference/modules.md` via `cargo run -p tonalang --features server,dev-tools --bin gen_reference_docs -- --check`). Default `cargo install tonalang` installs only user-facing binaries (`tona-render`, `tona-fmt`, `tona-measure`, and `tona-server` when `--features server` is passed).

## Testing

```bash
cargo test -p tonalang -j 4 -- --test-threads=2
cargo test --doc -p tonalang -j 4 -- --test-threads=2
```

## Specifications, Embedding, & Examples

- Language specification & formal grammar: [`SPEC.md`](https://github.com/domenukk/tona/blob/main/crates/tonalang/SPEC.md) & [`GRAMMAR.md`](https://github.com/domenukk/tona/blob/main/crates/tonalang/GRAMMAR.md)
- `tona-render` CLI guide: [`docs/tona_render.md`](https://github.com/domenukk/tona/blob/main/docs/tona_render.md)
- Examples gallery (`.tona` songs, multi-file suites, GPU shaders, Rust/Node/Web): [`examples/README.md`](https://github.com/domenukk/tona/blob/main/examples/README.md)
- Node.js & Browser `AudioWorklet` SDK (`tonband` on npm, [`crates/tonband-wasm`](https://github.com/domenukk/tona/blob/main/crates/tonband-wasm/README.md)): [`docs/web_embedding.md`](https://github.com/domenukk/tona/blob/main/docs/web_embedding.md), [`examples/node_embedding/README.md`](https://github.com/domenukk/tona/blob/main/examples/node_embedding/README.md), and [`examples/web_embedding/README.md`](https://github.com/domenukk/tona/blob/main/examples/web_embedding/README.md)

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
