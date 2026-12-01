<div align="center">

<p>
  <img src="https://raw.githubusercontent.com/domenukk/vibevy/main/assets/brand/tona_studio_tin_reel.svg" alt="tonband emblem" height="84" />
</p>

<h1><code>tonband</code></h1>

<p>
  Real-time, zero-allocation, <code>#![no_std]</code>-compatible modular DSP audio engine in Rust (<code>MIT OR Apache-2.0</code>) with 158 built-in modules.
</p>

<p>
  <a href="#installation">Install</a> &middot;
  <a href="#capabilities">Capabilities</a> &middot;
  <a href="#cargo-feature-flags">Features</a> &middot;
  <a href="#quick-start-tonbandprelude--embeddedmodulargraph">Quick Start</a>
</p>

</div>

Targets desktop and mobile apps, games, VST3/CLAP plugins, bare-metal ARM Cortex-M microcontrollers, Node.js, and browser `AudioWorklet` hosts.

## Installation

```bash
cargo add tonband
```

For bare-metal `no_std` + `alloc` targets (such as ARM Cortex-M4F `thumbv7em-none-eabihf` and Cortex-M33 `thumbv8m.main-none-eabihf`):

```toml
[dependencies]
tonband = { version = "0.1", default-features = false, features = ["embedded-dsp"] }
```

For embedded `no_std` targets with the full pure-DSP module registry enabled:

```toml
[dependencies]
tonband = { version = "0.1", default-features = false, features = ["all_modules"] }
```

## Capabilities

- **Modular Audio, MIDI, & Control Graph**: Arbitrary port-to-port audio wiring, sample-accurate MIDI injection, control-rate modulation routes, off-thread topology compilation (`BackgroundPlanBuilder`), deadline-bounded parallel DAG execution (`AudioThreadPool`), feedback-edge one-block delay compensation, automatic plugin delay compensation (PDC), and bypassed pure-FX fast paths.
- **Zero Steady-State Allocations**: Pre-warmed bucketed buffer pools (`AudioBufferPool`), pre-allocated per-node scratch state, wait-free `TripleBuffer` telemetry, real-time budget monitoring (`ProcessWatchdog`), and dense O(1) parameter and automation dispatch (`resolve_param_index` / `set_node_parameter_fast`) avoid heap allocations during real-time callback rendering.
- **Hardware I/O, MIDI/MPE, Transport, & Disk Streaming**: Unified `HwDriver` backends (CPAL, optional ALSA and JACK) with full-duplex `RealtimeAudioDriver` and MTDM loopback latency measurement; MPE v1.1 per-note expression, `MidiClockSync`, and soft-takeover `MidiLearnState`; piecewise `TempoMap`, Read/Touch/Latch/Write `AutomationRecorder`, and quantized `SceneSwitch`; seekable `SharedDiskStreamPool` and single-pass multi-stem offline bounce; plus crash-isolated out-of-process plugin scanning (`scan_plugin_out_of_process`) and binary shared-memory v2 plugin host IPC.
- **158 Built-In DSP Modules**: Polyphonic, FM, wavetable, granular, vocal, and modal synthesizers; multi-zone samplers with WSOLA and STFT time-warp; ZDF, 4-pole transistor ladder, dual-OTA Sallen-Key, and coupled diode ladder filters with 12th-order HIIR oversampling; FDN and spring reverbs; magnetic tape modeling; delays; compressors, multiband dynamics, and limiters; modulation matrices; ITU-R BS.1770-4 loudness and 4x true-peak meters; and external signal sinks (`VideoOut`, `OscOut`, `DmxOut`, `ShmOut`, `NetDsp`).
- **Multi-Target Runtime**: Runs with `wide` SIMD and multi-core `AudioThreadPool` on desktop/mobile (MSRV `1.93.1` for default features; `1.95.0` with optional `bevy`; `1.97.0` with optional `jit`, `wasmtime`, or `daw`), compiles without `std` on Cortex-M microcontrollers, and ships as the unscoped `tonband` WebAssembly npm package for Node.js (`>= 20`) and browser `AudioWorkletProcessor` apps.

## Cargo Feature Flags

| Feature         |    Default    | License Note                              | Description                                                                                                                                                                                          |
| :-------------- | :-----------: | :---------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `default`       |      Yes      | Permissive                                | Enables `all_modules`, `fundsp-drums`, `super-nodes`, `time-stretch`, and `realtime-cpal` (implies `std`)                                                                                            |
| `std`           | Via `default` | Permissive (+ `MPL-2.0` `symphonia`)      | Standard library support, threads, `typetag` serialization, `rhai` scripting, shared-memory IPC, `simd`, `symphonia`, `ogg`, and `flacenc`                                                           |
| `all_modules`   |      Yes      | Permissive                                | Registers the full built-in synthesizer, filter, effect, and utility module catalog (enables `fundsp-drums`)                                                                                         |
| `realtime-cpal` |      Yes      | Permissive                                | Cross-platform real-time audio I/O via `cpal` (ALSA, `CoreAudio`, WASAPI, Web Audio; enables `std`)                                                                                                  |
| `hw-alsa`       |      No       | Permissive                                | Direct Linux ALSA hardware driver backend (enables `std`)                                                                                                                                            |
| `hw-jack`       |      No       | Permissive                                | Unix JACK real-time client backend (enables `std`)                                                                                                                                                   |
| `vst3`          |      No       | Permissive (`MIT OR Apache-2.0`)          | In-process VST3 plugin hosting using crates.io `vst3 = "0.3"` COM bindings and `libloading` (zero GPL dependencies)                                                                                  |
| `flacenc`       |   Via `std`   | Permissive                                | Pure-Rust lossless FLAC audio export (`flacenc`)                                                                                                                                                     |
| `ogg`           |   Via `std`   | Permissive                                | Ogg container encoding support                                                                                                                                                                       |
| `opus`          |      No       | Permissive                                | Opus audio stream decoding (enables `ogg` and `std`)                                                                                                                                                 |
| `mp3-lame`      |      No       | Opt-in `LGPL-3.0`                         | MP3 encoding via `mp3lame-encoder` `0.3.0` / `mp3lame-sys` `0.2.0` (LAME); disabled by default (see [`THIRD_PARTY_NOTICES.md`](https://github.com/domenukk/vibevy/blob/main/THIRD_PARTY_NOTICES.md)) |
| `link`          |      No       | Opt-in `GPL-2.0-or-later`                 | Network tempo sync via `rusty_link`; disabled by default (see [`THIRD_PARTY_NOTICES.md`](https://github.com/domenukk/vibevy/blob/main/THIRD_PARTY_NOTICES.md))                                       |
| `jit`           |      No       | Permissive                                | Cranelift JIT fusion for linear DSP chains (enables `std`)                                                                                                                                           |
| `embedded-dsp`  |      No       | Permissive                                | Disables heavy oversampling and high-memory paths for bare-metal `no_std` microcontrollers                                                                                                           |
| `aot-exports`   |      No       | Permissive                                | Exports unmangled C-ABI wrappers for ahead-of-time compiled patches (`tona-compiler`)                                                                                                                |
| `super-nodes`   |      Yes      | Permissive                                | Includes high-footprint modules (`FlexSampler`, `MasterBus`); omit on RAM-constrained MCUs                                                                                                           |
| `time-stretch`  |      Yes      | Permissive                                | Phase-vocoder and WSOLA time-stretching / pitch-shifting processors                                                                                                                                  |
| `simd`          |   Via `std`   | Permissive                                | Vectorized multi-lane `f32` block processing                                                                                                                                                         |
| `f64_mixing`    |      No       | Permissive                                | Double-precision `f64` mix-bus accumulation                                                                                                                                                          |
| `bevy`          |      No       | Permissive                                | Derives `bevy_ecs` and `bevy_reflect` integration for Bevy applications                                                                                                                              |
| `flm`           |      No       | Permissive                                | Optional in-process RVQ neural vocal synthesis backend (enables `std`)                                                                                                                               |
| `usb-hid`       |      No       | Opt-in `LGPL-2.1-or-later` (`libusb-1.0`) | Optional USB HID DJ deck controller transport via `rusb` / `libusb1-sys`; disabled by default (see [`THIRD_PARTY_NOTICES.md`](https://github.com/domenukk/vibevy/blob/main/THIRD_PARTY_NOTICES.md))  |
| `daw`           |      No       | Opt-in `LGPL-3.0`                         | Full desktop host bundle (`cxx`, `vst3`, `tract-onnx`, `jit`, `lv2-sys`, and opt-in `mp3-lame`)                                                                                                      |
| `dev-tools`     |      No       | Permissive                                | Enables repository profiling, inspection, and fuzzing helper binaries (`sampler_profile`, `inspect_frame`, `polyphony_profile`, `spatial_orbit_demo`, `fuzz_parser`)                                 |
| `logging`       |      No       | Permissive                                | Emits internal diagnostics through the `log` crate facade                                                                                                                                            |

## Quick Start: `tonband::prelude::*` & `EmbeddedModularGraph`

`EmbeddedModularGraph` builds and drives a modular graph using module names from `ModuleRegistry` (`EmbeddedModularGraph::available_modules()` / `find_module_descriptor()`), single-call linear routing (`chain`), O(1) resolved parameter indices (`param_index` / `set_node_parameter_fast`), sample-accurate MIDI injection, and zero-allocation interleaved or planar callback rendering (`render_interleaved_into` / `render_planar_block`):

```rust
use tonband::prelude::*;

let mut graph = EmbeddedModularGraph::new(48_000.0);
graph.chain(&[
    (1, "PolySynth"),
    (2, "LadderFilter"),
    (3, "Reverb"),
    (4, "Limiter"),
])?;

let cutoff_idx = graph.param_index(2, "cutoff").expect("resolve cutoff index");
assert!(graph.set_node_parameter_fast(2, cutoff_idx, 2_200.0));
assert!(graph.note_on(1, 0, 60, 0.85, 0));

// Zero heap allocations in cpal / SDL2 / game-engine callbacks of any frame size.
let mut interleaved = [0.0_f32; 512];
for _ in 0..8 {
    let frames = graph.render_interleaved_into(&mut interleaved);
    assert_eq!(frames, 256);
}
assert!(graph.peak_left() > 0.0);

let desc = EmbeddedModularGraph::find_module_descriptor("PolySynth")
    .expect("PolySynth descriptor");
assert!(desc.is_generator);
# Ok::<(), EmbeddedGraphError>(())
```

## Low-Level Graph API: `OfflineRenderContext`

To wire concrete `GraphNode` implementations directly without string lookup:

```rust
use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::{GraphNode, NodeId},
    modules::{poly_synth::PolySynthNode, reverb::ReverbNode},
    offline_renderer::OfflineRenderContext,
    persistence::{SerializedWire, compile_topology},
};

let mut ctx = OfflineRenderContext::new(48_000.0, 2);
let tx = ctx.command_sender();

let synth_id = NodeId::new();
let reverb_id = NodeId::new();
let synth = Box::new(PolySynthNode::new(16));
let reverb = Box::new(ReverbNode::default());
let defs = vec![(synth_id, synth.definition()), (reverb_id, reverb.definition())];

tx.send(AudioCommand::SpawnNode(synth_id, synth)).expect("spawn synth");
tx.send(AudioCommand::SpawnNode(reverb_id, reverb)).expect("spawn reverb");

let wires = vec![SerializedWire {
    source_node: synth_id,
    source_port: String::from("out"),
    target_node: reverb_id,
    target_port: String::from("in"),
}];
let (compiled_wires, execution_order) =
    compile_topology(&[synth_id, reverb_id], &wires, &defs).expect("compile topology");

tx.send(AudioCommand::UpdateTopology {
    wires: compiled_wires,
    execution_order,
    definitions: defs,
    modulations: Vec::new(),
})
.expect("update topology");
tx.send(AudioCommand::SetMasterOutput(Some(reverb_id))).expect("set master");
tx.send(AudioCommand::InjectMidi(
    synth_id,
    vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.85,
        },
    }],
))
.expect("note on");

let pcm_interleaved = ctx.render(0.1, |_| {});
assert!(!pcm_interleaved.is_empty());
```

Author custom DSP modules with `#[audio_node]` and `#[derive(ParamEnum)]` (re-exported in `tonband::prelude::*` from the companion [`tonband-macros`](https://github.com/domenukk/vibevy/blob/main/crates/tonband-macros/README.md) crate).

## Node.js & Browser `AudioWorklet` SDK (`npm install tonband`)

`EmbeddedModularGraph` is published to npm as `WasmModularGraph` in the unscoped `tonband` package (built from [`crates/tonband-wasm`](https://github.com/domenukk/vibevy/blob/main/crates/tonband-wasm/README.md)), paired with zero-allocation worklet helpers (`installWorkletPolyfills`, `PlanarRenderView`, `encodeWavPcm16`, `encodeWavFloat32`) in `"tonband/worklet"`:

- Web & Node.js embedding guide: [`docs/web_embedding.md`](https://github.com/domenukk/vibevy/blob/main/docs/web_embedding.md)
- Node.js examples: [`examples/node_embedding/README.md`](https://github.com/domenukk/vibevy/blob/main/examples/node_embedding/README.md)
- Browser `AudioWorklet` examples: [`examples/web_embedding/README.md`](https://github.com/domenukk/vibevy/blob/main/examples/web_embedding/README.md)

## Examples & Verification

```bash
# Standalone synth patch rendering 16-bit WAV
cargo run --release -p tonband --example embedded_modular_synth

# Simulated 60 FPS game loop driving polyphonic SFX, pads, pitch bend, and filter sweeps
cargo run --release -p tonband --example game_audio_callback

# Unit, integration, and doc tests
cargo test -p tonband -j 4 -- --test-threads=2
cargo test --doc -p tonband -j 4 -- --test-threads=2

# Minimal no_std pure-DSP tests and Cortex-M4F / Cortex-M33 / WASM cross-checks
cargo test -p tonband --no-default-features --lib -j 4 -- --test-threads=2
cargo check -p tonband --lib --target thumbv7em-none-eabihf --no-default-features
cargo check -p tonband --lib --target thumbv8m.main-none-eabihf --no-default-features
cargo check -p tonband --lib --target wasm32-unknown-unknown --no-default-features
# Note: when enabling `std` on `wasm32-unknown-unknown`, pass RUSTFLAGS='--cfg getrandom_backend="wasm_js"'.
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
