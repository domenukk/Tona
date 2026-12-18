<div align="center">

<p>
  <img src="./assets/brand/tona_studio_tin_reel.svg" alt="Tona Studio Tin-Reel emblem" height="96" />
  &nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./assets/brand/tona_bongo_mascot.svg" alt="Tona Bongo Tuna mascot" height="96" />
</p>

<h1>Tona</h1>

<p>
  A modular audio engine, plain-text music &amp; shader language, visual modular synthesizer, and collaborative DAW in Rust.
</p>

<p>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-1B6B93.svg?style=flat-square" alt="License: MIT / Apache-2.0" /></a>
  <a href="https://crates.io/crates/tonband"><img src="https://img.shields.io/crates/v/tonband.svg?style=flat-square&amp;label=crates.io%20tonband&amp;color=E8623C" alt="tonband on crates.io" /></a>
  <a href="https://docs.rs/tonband"><img src="https://img.shields.io/docsrs/tonband?style=flat-square&amp;label=docs.rs" alt="tonband on docs.rs" /></a>
  <a href="./crates/tonband/README.md"><img src="https://img.shields.io/badge/DSP-no__std%20%2B%20160%20modules-142536.svg?style=flat-square" alt="no_std DSP with 160 modules" /></a>
  <a href="./crates/tonband-wasm/README.md"><img src="https://img.shields.io/badge/WASM%20%2F%20Node-tonband-F0B535.svg?style=flat-square" alt="WASM and Node SDK tonband" /></a>
</p>

<p>
  <strong>Try in Browser:</strong>
  <a href="https://domenukk.github.io/tona/">Tondaw (DAW)</a> &middot;
  <a href="https://domenukk.github.io/tona/modular_synth.html">TonaRack (Modular Synth)</a>
  &nbsp;&nbsp;|&nbsp;&nbsp;
  <a href="https://crates.io/crates/tonband">crates.io</a> &middot;
  <a href="https://docs.rs/tonband">docs.rs</a> &middot;
  <a href="https://github.com/domenukk/tona/releases">Releases</a> &middot;
  <a href="./crates/tonalang/SPEC.md"><code>.tona</code> SPEC</a> &middot;
  <a href="./docs/README.md">Docs</a>
</p>

<p>
  <a href="https://domenukk.github.io/tona/"><img src="./docs/media/tondaw_arrange_code_piano_roll.png" alt="Tondaw arrangement, live .tona code editor, and piano roll" width="88%" /></a>
</p>

</div>

## Architecture

<p align="center">
  <img src="./docs/media/svg/tona_ecosystem_architecture.svg" alt="Tona Ecosystem Architecture" width="100%" />
</p>

| Component                                                             | Focus                                                                                                                                                                             |
| :-------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **[Tondaw](./tona/README.md)** (`tona/`)                              | Collaborative DAW with two-way UI &#x2194; `.tona` sync across Web, Desktop, and Mobile ([open in browser](https://domenukk.github.io/tona/)).                                    |
| **[TonaRack](./crates/tonarack/README.md)** (`crates/tonarack/`)      | Visual modular synth (43 patches), VST3 / CLAP plugin, and SHM plugin host ([open in browser](https://domenukk.github.io/tona/modular_synth.html)).                               |
| **[Tona Language](./crates/tonalang/README.md)** (`crates/tonalang/`) | `.tona` music & WGSL shader compiler, `tona-render`, `tona-fmt`, and `tona-server` ([crates.io](https://crates.io/crates/tonalang) &middot; [docs.rs](https://docs.rs/tonalang)). |
| **[`tonband`](./crates/tonband/README.md)** (`crates/tonband/`)       | Zero-allocation `#![no_std]` DSP graph (160 modules), WASM/Node SDK, and C11 header ([crates.io](https://crates.io/crates/tonband) &middot; [docs.rs](https://docs.rs/tonband)).  |
| **[`vut`](./crates/vut/README.md)** (`crates/vut/`)                   | Bevy `0.20` + `#![no_std]` UI toolkit (`vut-core`, `vut-audio`) ([crates.io](https://crates.io/crates/vut) &middot; [docs.rs](https://docs.rs/vut)).                              |

## Quick Start

Open **[Tondaw](https://domenukk.github.io/tona/)** or **[TonaRack](https://domenukk.github.io/tona/modular_synth.html)** directly in your browser without installing anything, or build and run locally:

```bash
# Render a .tona song to WAV with loudness and listening analysis (add --features mp3 for MP3)
cargo run --release -p tonalang --bin tona-render -- examples/sunlit_boulevard_nudisco.tona -o /tmp/sunlit.wav --analyze

# Format a .tona file
cargo run --release -p tonalang --bin tona-fmt -- examples/deep_house_sunset.tona

# Build the WebAssembly studio packages once, then launch Tondaw (server on 127.0.0.1:3000 + Flutter web)
npm ci && npm run build:wasm && npm run build
cargo run --release -p tonalang --features server --bin tona-server -- --port 3000
# In a second terminal:
cd tona && flutter run -d chrome

# Launch TonaRack (native desktop, or build and serve WebGL2 WASM)
cargo run --release -p tonarack --bin tonarack_bin
just wasm-release
```

`tona-server` binds to `127.0.0.1` by default and requires `--auth-token <TOKEN>` (or `TONA_SERVER_AUTH_TOKEN`) on non-loopback hosts.

## Example (`.tona`)

```tona
bpm: 124
root: C3
scale: #minor

kick = Drum(#kick, punch: 0.85, decay: 210ms, gain: 0.72)
hat  = Drum(#hat_closed, brightness: 10.5khz, decay: 65ms, gain: 0.68)
pad = PolySynth(voices: 6, waveform: #saw, cutoff: 3.8khz, release: 420ms, gain: 0.66)
    .hpf(260hz).reverb(mode: #hall, decay: 1.8s, mix: 0.26)

kick.duck(pad, amount: 0.52, attack: 6ms, release: 100ms)

#main 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ x@0.6 _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x x*2]
    pad  [Cm9:1bar  Abmaj7:1bar  Fm9:1bar  G7b9:1bar]
}

song {
    #main
}
```

See [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md) for the full language specification and [`examples/README.md`](./examples/README.md) for complete songs and audio-reactive WGSL shader demos.

## Embedding

- **Rust DSP (`cargo add tonband`)**: Zero-allocation `EmbeddedModularGraph` for audio callbacks ([crates.io](https://crates.io/crates/tonband) &middot; [docs.rs](https://docs.rs/tonband) &middot; [`crates/tonband/README.md`](./crates/tonband/README.md)).
- **Rust `.tona` runtime (`cargo add tonalang`)**: `render_script` and hot-reloading `AudioRuntime` ([crates.io](https://crates.io/crates/tonalang) &middot; [docs.rs](https://docs.rs/tonalang) &middot; [`crates/tonalang/README.md`](./crates/tonalang/README.md)).
- **JavaScript / `AudioWorklet` (`tonband` WASM SDK)**: Browser `AudioWorklet` and Node.js bindings; see [`crates/tonband-wasm/README.md`](./crates/tonband-wasm/README.md), [`docs/web_embedding.md`](./docs/web_embedding.md), and [`examples/web_embedding/`](./examples/web_embedding/README.md).
- **C11 / C++17 & `no_std` MCUs**: [`crates/tonband/include/tonband.h`](./crates/tonband/include/tonband.h) and `thumbv7em-none-eabihf` / `thumbv8m.main-none-eabihf` targets (`--no-default-features --features embedded-dsp`).

## Documentation & License

Start with [`docs/getting_started_tune.md`](./docs/getting_started_tune.md), [`docs/README.md`](./docs/README.md), [`docs/tona_render.md`](./docs/tona_render.md), and [`RELEASING.md`](./RELEASING.md).

Dual-licensed under [Apache-2.0](./LICENSE-APACHE) or [MIT](./LICENSE-MIT), with zero GPL/LGPL dependencies. See [LICENSE](./LICENSE) and [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md).
