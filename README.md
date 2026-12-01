<div align="center">

<p>
  <img src="./assets/brand/tona_studio_tin_reel.svg" alt="Tona Studio Tin-Reel emblem" height="112" />
  &nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./assets/brand/tona_bongo_mascot.svg" alt="Tona Bongo Tuna mascot" height="112" />
</p>

<h1>Tona</h1>

<p>
  Modular audio engine, text-first music &amp; shader language, visual synth rack, and collaborative DAW in Rust.
</p>

<p>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-1B6B93.svg?style=flat-square" alt="License: MIT / Apache-2.0" /></a>
  <a href="./Cargo.toml"><img src="https://img.shields.io/badge/rust-1.97%2B-E8623C.svg?style=flat-square" alt="Rust 1.97+" /></a>
  <a href="./crates/tonband/README.md"><img src="https://img.shields.io/badge/DSP-no__std%20%2B%20158%20modules-142536.svg?style=flat-square" alt="no_std DSP with 158 modules" /></a>
  <a href="./crates/tonband-wasm/README.md"><img src="https://img.shields.io/badge/npm-tonband%20(WASM%20%2F%20Worklet)-F0B535.svg?style=flat-square" alt="npm tonband WebAssembly SDK" /></a>
</p>

<p>
  <a href="#quick-start">Quick Start</a> &middot;
  <a href="#visual-tour">Visual Tour</a> &middot;
  <a href="#the-tona-language--tona-render">Tona Language</a> &middot;
  <a href="#embedding-tonband--tonalang">Embedding</a> &middot;
  <a href="#workspace-structure">Workspace</a> &middot;
  <a href="./docs/README.md">Docs</a>
</p>

</div>

---

## Ecosystem

| Product           | Path                                              | Role                                                                                                                                                                                | Targets                                                             |
| :---------------- | :------------------------------------------------ | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------ |
| **TonaDAW**       | [`tona/`](./tona/README.md)                       | Collaborative DAW with bidirectional `.tona` source sync, timeline, piano roll, drum/Euclidean matrix, mixer, rack, sampler chop studio, video stage, and pluggable AI Co-Producer. | Web (`AudioWorklet` + WASM + OPFS), Linux, macOS, Windows, Android  |
| **TonaRack**      | [`crates/tonarack/`](./crates/tonarack/README.md) | Visual modular synthesizer rack (43 patches) and **VST3 / CLAP** plugin with out-of-process external plugin hosting.                                                                | Linux, macOS, Windows, WebGL2, VST3, CLAP                           |
| **Tona Language** | [`crates/tonalang/`](./crates/tonalang/README.md) | Plain-text `.tona` music &amp; WGSL shader language, compiler, `AudioRuntime`, `tona-render` CLI, `tona-fmt` formatter, `tona-measure`, and `tona-server`.                          | Rust (`cargo add tonalang`), CLI, HTTP/WS server, WASM              |
| **`tonband`**     | [`crates/tonband/`](./crates/tonband/README.md)   | Real-time, zero-allocation modular DSP audio graph with **158 built-in modules** and a C11/C++17 header.                                                                            | Rust, `#![no_std]` Cortex-M, Node.js, Browser `AudioWorklet`, C/C++ |
| **`vut`**         | [`crates/vut/`](./crates/vut/README.md)           | Cross-platform Bevy `0.20` and `#![no_std]` (`vut-core`) UI toolkit with Dual-Kawase glass, SDF contours, SVG/Lottie vectors, docking windows, and 3D HUD widgets.                  | Desktop, Mobile, Web, `#![no_std]` core                             |

---

## Quick Start

```bash
# 1. Render a .tona track to WAV with mastering analysis and a listening report
cargo run --release -p tonalang --bin tona-render -- examples/deep_house_sunset.tona -o /tmp/deep_house.wav --analyze --listen /tmp/listen_out

# 2. Launch TonaRack (visual modular synth) on desktop or in a WebGL2 browser
cargo run --release -p tonarack --bin tonarack_bin
just wasm-release

# 3. Launch tona-server and TonaDAW in Chrome
cargo run --release -p tonalang --features server --bin tona-server -- --port 3000
cd tona && flutter run -d chrome
```

`tona-server` binds to `127.0.0.1` by default and requires `--auth-token <TOKEN>` (or `TONA_SERVER_AUTH_TOKEN`) when bound to a non-loopback `--host`.

---

## Visual Tour

### TonaDAW (`tona/`)

|                  Arrangement, Live `.tona` Code &amp; Scale-Aware Piano Roll                   |            Multi-Stage Synth &amp; FX Hardware Device Rack             |
| :--------------------------------------------------------------------------------------------: | :--------------------------------------------------------------------: |
| ![TonaDAW Arrangement, Code, and Piano Roll](./docs/media/tonadaw_arrange_code_piano_roll.png) | ![TonaDAW Hardware Device Rack](./docs/media/tonadaw_devices_rack.png) |

|                           Drum &amp; Euclidean Step Matrix                           |         Mix Console, LUFS Metering &amp; DSP Library         |
| :----------------------------------------------------------------------------------: | :----------------------------------------------------------: |
| ![TonaDAW Drum and Euclidean Matrix](./docs/media/tonadaw_drum_euclidean_matrix.png) | ![TonaDAW Mix Console](./docs/media/tonadaw_mix_console.png) |

More views (Live Scene Launcher, Sampler Chop Studio, GPU Video Stage, Mobile 16-Pad MPC): [`tona/README.md`](./tona/README.md).

### TonaRack (`crates/tonarack/`)

|                 Light Aluminum Rack, Spectrum &amp; Virtual Keyboard / Pads                 |      Dark Obsidian Finish &amp; Signal-Reactive Patch Cables       |
| :-----------------------------------------------------------------------------------------: | :----------------------------------------------------------------: |
| ![TonaRack Light Aluminum with Virtual Keyboard](./docs/media/tonarack_active_keyboard.png) | ![TonaRack Dark Obsidian](./docs/media/tonarack_dark_obsidian.png) |

Desktop, WebGL2, and VST3 / CLAP packaging guide: [`crates/tonarack/README.md`](./crates/tonarack/README.md).

### VUT (`crates/vut/`)

|                     3D Scene Glass HUD, `RadialMenu` &amp; `TelemetryHud`                     |                             60 FPS Zero-Layout-Churn 3D Game HUD Suite                             |
| :-------------------------------------------------------------------------------------------: | :------------------------------------------------------------------------------------------------: |
| [![VUT 3D Overlay](./docs/vut/media/preview_02_touch_3d_overlay.gif)](./crates/vut/README.md) | [![VUT 60 FPS Game HUD](./docs/vut/media/preview_05_hud_combat_60fps.gif)](./crates/vut/README.md) |

All animated previews, 16 screenshots, and API docs: [`crates/vut/README.md`](./crates/vut/README.md) &middot; [`docs/vut/index.html`](./docs/vut/index.html).

---

## The `.tona` Language &amp; `tona-render`

`.tona` files define instruments, inline FX chains, external `.vst3` / `.clap` plugins, sidechain ducking, macros, mix routing, patterns, lyrics, and GPU shaders in plain text. See [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md) for the full specification and [`examples/README.md`](./examples/README.md) for 70+ complete tracks.

```tona
bpm: 124
root: C3
scale: #minor
swing: 0.06

macro energy = 0.65 {
    pad.cutoff: 3.4khz..8.2khz
    arp.cutoff: 5.2khz..11khz
}

kick  = Drum(#kick, punch: 0.85, decay: 210ms, gain: 0.7)
snare = Drum(#snare, snap: 0.72, decay: 180ms, gain: 0.78).reverb(mode: #plate, decay: 0.9s, mix: 0.22)
hat   = Drum(#hat_closed, brightness: 10.5khz, decay: 65ms, gain: 0.68).lpf(15.8khz)
sub   = PolySynth(waveform: #saw, cutoff: 170hz, res: 0.14, attack: 10ms, release: 95ms, gain: 0.54)
pad   = PolySynth(voices: 6, waveform: #saw, unison: 0.75, cutoff: 3.8khz, release: 420ms, gain: 0.66)
    .hpf(260hz).chorus(mode: #ensemble, mix: 0.45).reverb(mode: #hall, decay: 1.8s, mix: 0.28)
arp   = PolySynth(waveform: #saw, cutoff: 5.4khz, res: 0.18, release: 140ms, gain: 0.68)
    .hpf(360hz).ping_pong(time: 3/16, feedback: 0.34, mix: 0.32)

kick.duck(sub, amount: 0.58, attack: 6ms, release: 95ms)
kick.duck(pad, amount: 0.40, attack: 8ms, release: 120ms)

mix {
    kick   0db
    snare  0db     pan: -0.06
    hat    0db     pan:  0.32
    sub    0db
    pad   -1.5db
    arp   -0.5db   pan: -0.18
}

#intro 4bars {
    pad    [Cm9:1bar Abmaj7:1bar Fm9:1bar G7b9:1bar]
    hat    [x(5, 8)]
    energy 0.4 -> 0.85 over 4bars
}

#drop 4bars {
    kick   [X _ _ _  X _ _ _  X _ _ _  X _ x@0.6 _]
    snare  [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat    [_ _ x _  _ _ x _  _ _ x _  _ _ x x*2]
    sub    [C2 _ C2 _  _ _ C2 _  C2 _ _ _  C2 _ G1 _]
    pad    [Cm9:1bar Abmaj7:1bar Fm9:1bar G7b9:1bar]
    arp    [C4:1/8 Eb4:1/8 G4:1/8 Bb4:1/8  D5:1/8 Bb4:1/8 G4:1/8 Eb4:1/8]
}

song { #intro  #drop }
```

```bash
# Export WAV / FLAC / OGG (add --features mp3 for LAME MP3), LUFS analysis, and section listening report
cargo run --release -p tonalang --bin tona-render -- examples/deep_house_sunset.tona -o /tmp/deep_house.wav --analyze --listen /tmp/listen_out

# Render an audio-reactive GPU shader track to 60 FPS MP4
cargo run --release -p tonalang --bin tona-render -- examples/visuals/18_user_codable_tona_shader.tona --video /tmp/shader18.mp4

# Canonicalize .tona formatting in place
cargo run -p tonalang --bin tona-fmt -- examples/deep_house_sunset.tona
```

Full CLI flag reference: [`docs/tona_render.md`](./docs/tona_render.md).

<details>
<summary><strong>Example: Audio-reactive 2D &amp; 3D raymarched WGSL shaders in <code>.tona</code></strong></summary>

User-defined `fn` shaders transpile directly to WebGPU/Vulkan WGSL with stem-level bindings (`kick.rms`, `bass`, `high`, `centroid`, `morph`, `spectrum(f)`):

```tona
bpm: 120
root: F2
scale: #minor

fn aurora_sky(p, t) {
    let warped = domain_warp(p * 1.4, t * 0.3, 0.4 + morph * 0.3)
    let neb = fbm(warped * 2.1)
    let ring = glow(sd_ring(p.kaleido(6), 0.78 + bass * 0.16, 0.015), 0.02, 1.4 + kick.rms * 0.9)
    palette(0.55 + neb * 0.4, #cyberpunk) * (0.3 * pow(neb, 2)) + palette(0.15 + centroid * 0.3, #ultraviolet) * ring
}

fn crystal_sdf(pos, t) {
    let q = pos.rot_y(t * 0.6).rot_x(t * 0.35).twist3(0.3 + morph)
    let core = sd_octahedron(q, 0.65 + bass * 0.22 + kick.rms * 0.15)
    let ring = sd_torus(q.fold_radial3(6), 1.18 + bass * 0.12, 0.08 + high * 0.04)
    vec4(smin(core, ring, 0.2), 0.5 + length(q) * 0.4 + morph * 0.3, 0, 0)
}

kick  = Drum(#kick, punch: 0.8, decay: 220ms, gain: 0.7)
pad   = PolySynth(voices: 6, waveform: #saw, cutoff: 3.6khz, release: 400ms, gain: 0.65).hpf(260hz)
scene = VideoOut(fps: 60, width: 1280, height: 720, shader: aurora_sky, sdf: crystal_sdf, bloom: 0.82)

mix {
    kick  0db
    pad  -1db
}

#main 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ X _]
    pad  [Fm9:1bar Dbmaj7:1bar Abmaj7:1bar Ebmaj7:1bar]
    scene.morph 0 -> 1 over 4bars
}

song { #main }
```

</details>

---

## Embedding `tonband` &amp; `tonalang`

### Rust (`cargo add tonband` / `cargo add tonalang`)

Drive a zero-allocation modular DSP graph directly in an audio callback:

```rust
use tonband::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut graph = EmbeddedModularGraph::new(48_000.0);
    graph.chain(&[
        (1, "PolySynth"),
        (2, "LadderFilter"),
        (3, "Reverb"),
        (4, "MasterBus"),
    ])?;

    if let Some(cutoff) = graph.param_index(2, "cutoff") {
        graph.set_node_parameter_fast(2, cutoff, 2_200.0);
    }
    graph.note_on(1, 0, 60, 0.85, 0);

    let mut callback = [0.0_f32; 512]; // 256 stereo frames, 0 heap allocations
    graph.render_interleaved_into(&mut callback);
    Ok(())
}
```

Or compile, render, and hot-reload `.tona` scripts with `AudioRuntime`:

```rust
use tonalang::prelude::*;

fn main() -> Result<(), ScriptError> {
    let script = "bpm: 124\nlead = PolySynth(waveform: #saw)\n#loop 2bars { lead [C4 Eb4 G4 Bb4] }\nsong { #loop }\n";

    let audio = render_script(script, 48_000.0, None)?;
    let _wav = audio.to_wav16_bytes()?;
    let _flac = audio.to_flac16_bytes()?;

    let mut runtime = AudioRuntime::from_script(script, 48_000.0)?;
    runtime.update_parameter_live("lead", "cutoff", 2_800.0);
    let mut callback = [0.0_f32; 512];
    runtime.render_interleaved_into(&mut callback);
    runtime.hot_reload_script(script)?;
    Ok(())
}
```

```bash
# Runnable Rust examples
cargo run --release -p tonband --example embedded_modular_synth
cargo run --release -p tonband --example game_audio_callback
cargo run --release -p tonalang --example game_adaptive_music
cargo run --release -p tonalang --example render_track
```

<details>
<summary><strong>Node.js &amp; Electron (<code>npm install tonband</code>)</strong></summary>

```js
import { writeFileSync } from "node:fs";
import init, {
  WasmAudioRuntime,
  WasmModularGraph,
  render_tona_script_offline_flac_wasm,
} from "tonband";
import { PlanarRenderView, encodeWavPcm16 } from "tonband/worklet";

const wasm = await init();
const sampleRate = 48_000;

const graph = new WasmModularGraph(sampleRate);
graph.spawn_node(1, "PolySynth");
graph.spawn_node(2, "ZdfFilter");
graph.connect_nodes(1, "out", 2, "in");
graph.set_master_output(2);
graph.note_on(1, 0, 60, 0.85, 0);
writeFileSync(
  "synth.wav",
  encodeWavPcm16(graph.render_interleaved_block(sampleRate), sampleRate),
);
graph.free();

const runtime = new WasmAudioRuntime(sampleRate);
runtime.load_script_quantized(gameScoreSource, 0);
runtime.set_macro_value("energy", 0.85);
runtime.morph_to_section("combat", 1.0);

const view = new PlanarRenderView(runtime, wasm.memory);
const interleaved = new Float32Array(sampleRate * 2 * 2);
view.renderInterleavedInto(interleaved);
writeFileSync("cue.wav", encodeWavPcm16(interleaved, sampleRate));
writeFileSync(
  "cue.flac",
  render_tona_script_offline_flac_wasm(gameScoreSource, 2.0, sampleRate),
);
runtime.free();
```

See [`examples/node_embedding/`](./examples/node_embedding/README.md) (`npm run build:wasm:embed`).

</details>

<details>
<summary><strong>Browser Web Audio (<code>AudioWorklet</code> via <code>tonband/worklet</code>)</strong></summary>

```ts
// main.ts
import { installWorkletPolyfills } from "tonband/worklet";

export async function startAudio(
  ctx: AudioContext,
  script: string,
): Promise<AudioWorkletNode> {
  await installWorkletPolyfills(ctx);
  await ctx.audioWorklet.addModule(
    new URL("./synth.worklet.js", import.meta.url),
  );
  const wasmUrl = import.meta.resolve("tonband/tonband_wasm_bg.wasm");
  const wasmBytes = await (await fetch(wasmUrl)).arrayBuffer();

  const node = new AudioWorkletNode(ctx, "tona-synth", {
    numberOfInputs: 0,
    numberOfOutputs: 1,
    outputChannelCount: [2],
    processorOptions: { wasmBytes, script },
  });
  node.connect(ctx.destination);
  await ctx.resume();
  return node;
}
```

```js
// synth.worklet.js
import init, { WasmAudioRuntime } from "tonband";
import { PlanarRenderView } from "tonband/worklet";

class TonaSynthProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super(options);
    this.view = null;
    const { wasmBytes, script } = options.processorOptions;
    init({ module_or_path: wasmBytes }).then((wasm) => {
      const rt = new WasmAudioRuntime(sampleRate);
      if (script) rt.load_script_quantized(script, 0);
      this.view = new PlanarRenderView(rt, wasm.memory);
    });
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    if (!out || !out[0]) return true;
    const left = out[0];
    const right = out[1] ?? left;
    if (!this.view) {
      left.fill(0);
      right.fill(0);
      return true;
    }
    this.view.renderInto(left, right);
    return true;
  }
}

registerProcessor("tona-synth", TonaSynthProcessor);
```

Full browser guide and demos: [`docs/web_embedding.md`](./docs/web_embedding.md) &middot; [`examples/web_embedding/`](./examples/web_embedding/README.md).

</details>

- **C11 / C++17 FFI**: Include [`crates/tonband/include/tonband.h`](./crates/tonband/include/tonband.h) against `libtonband`.
- **AOT Native / C99 Compilation**: [`crates/tona-compiler/`](./crates/tona-compiler/README.md) lowers DSP graphs to Cranelift object files or standalone C99.
- **Bare-Metal `no_std` MCUs**: Build `tonband` for `thumbv7em-none-eabihf` (Cortex-M4F) or `thumbv8m.main-none-eabihf` (Cortex-M33) with `default-features = false, features = ["embedded-dsp"]`.

---

## Workspace Structure

Each folder contains its own `README.md` with build flags, architecture notes, and test commands:

| Path                                                                    | Description                                                                                                                                                                                                                                                                                                                                            |
| :---------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`tona/`](./tona/README.md)                                             | **TonaDAW** — Collaborative Flutter DAW for Web (`AudioWorklet` + Web Worker + OPFS) and native desktop/mobile (`dart:ffi` + CPAL).                                                                                                                                                                                                                    |
| [`crates/tonarack/`](./crates/tonarack/README.md)                       | **TonaRack** — Visual modular synthesizer &amp; VST3/CLAP plugin built on Bevy, `tonband`, and `vut` (43 presets).                                                                                                                                                                                                                                     |
| [`crates/tonband/`](./crates/tonband/README.md)                         | **`tonband`** — Real-time &amp; `#![no_std]` modular DSP engine, 158 modules, `EmbeddedModularGraph`, and C header (`include/tonband.h`).                                                                                                                                                                                                              |
| [`crates/tonband-macros/`](./crates/tonband-macros/README.md)           | **`tonband-macros`** — `#[audio_node]` and `#[derive(ParamEnum)]` proc-macros for custom DSP nodes.                                                                                                                                                                                                                                                    |
| [`crates/tonband-wasm/`](./crates/tonband-wasm/README.md)               | **`tonband-wasm`** — WebAssembly &amp; TypeScript SDK published to npm as `tonband`, `tonband/worklet`, and `tonband/wasm` ([`examples/web_embedding/pkg/`](./examples/web_embedding/pkg/README.md)).                                                                                                                                                  |
| [`crates/tonalang/`](./crates/tonalang/README.md)                       | **`tonalang`** — `.tona` compiler, `AudioRuntime`, `tona-render`, `tona-fmt`, `tona-measure`, `tona_test`, `tona-server`, [`SPEC.md`](./crates/tonalang/SPEC.md), and [`GRAMMAR.md`](./crates/tonalang/GRAMMAR.md).                                                                                                                                    |
| [`crates/tona-video/`](./crates/tona-video/README.md)                   | **`tona-video`** — WebGPU/Vulkan compute shader renderer exporting `.mp4`, `.y4m`, `.gif`, and `.png`.                                                                                                                                                                                                                                                 |
| [`crates/tona-compiler/`](./crates/tona-compiler/README.md)             | **`tona-compiler`** — Ahead-of-time Cranelift object and C99 DSP graph compiler.                                                                                                                                                                                                                                                                       |
| [`crates/vut/`](./crates/vut/README.md)                                 | **`vut`** — Cross-platform Bevy `0.20` UI toolkit ([`vut-core`](./crates/vut-core/README.md), [`vut-derive`](./crates/vut-derive/README.md), [`vut-audio`](./crates/vut-audio/README.md), [`tonarack-common`](./crates/tonarack-common/README.md), [`tonarack-vut`](./crates/tonarack-vut/README.md), [`docs/vut/index.html`](./docs/vut/index.html)). |
| [`crates/tonband-plugin-host/`](./crates/tonband-plugin-host/README.md) | Out-of-process shared-memory plugin host daemons for VST3, CLAP ([`tonband-clap-host`](./crates/tonband-clap-host/README.md)), and macOS AudioUnit ([`tonband-au-host`](./crates/tonband-au-host/README.md)), built on [`tonband-daemon-common`](./crates/tonband-daemon-common/README.md).                                                            |
| [`crates/tona-studio-core/`](./crates/tona-studio-core/README.md)       | Studio state &amp; persistence stack ([`tona-studio-protocol`](./crates/tona-studio-protocol/README.md), [`tona-project-store`](./crates/tona-project-store/README.md), [`tona-studio-native`](./crates/tona-studio-native/README.md), [`tona-studio-wasm`](./crates/tona-studio-wasm/README.md)).                                                     |
| [`examples/`](./examples/README.md)                                     | 70+ `.tona` songs, 11-movement suite, 22 GPU shader demos, Rust examples, [`node_embedding/`](./examples/node_embedding/README.md), and [`web_embedding/`](./examples/web_embedding/README.md).                                                                                                                                                        |
| [`docs/`](./docs/README.md)                                             | Architecture ([`engine_architecture.md`](./engine_architecture.md), [`docs/architecture.md`](./docs/architecture.md)), [`web_embedding.md`](./docs/web_embedding.md), [`web_bundles.md`](./docs/web_bundles.md), and [`tona_render.md`](./docs/tona_render.md).                                                                                        |
| [`skills/`](./skills/README.md)                                         | Guides for `.tona` composition ([`skills/tona/SKILL.md`](./skills/tona/SKILL.md)), sound design, drum programming, mixing, mastering, audio QA, and DSP module authoring.                                                                                                                                                                              |
| [`e2e/`](./e2e/README.md) &amp; [`RELEASING.md`](./RELEASING.md)        | Playwright E2E suites, release gates, `crates.io` &amp; `npm` packaging, [`CHANGELOG.md`](./CHANGELOG.md), [`SECURITY.md`](./SECURITY.md), and [`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md).                                                                                                                                                   |

---

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](./LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](./LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option. See [LICENSE](./LICENSE) and [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) for opt-in copyleft feature boundaries (`mp3-lame`, `usb-hid`, `link`, `tonarack/nih-plug`), MPL-2.0 crates, and bundled font and sample attributions.
