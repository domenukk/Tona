# Design Document: GPU-Accelerated Video Rendering (`gpu-compute` / `wgsl-tmpl`), Audio-Reactive Visualizers & External Signal I/O

**Status:** Proposed & Ready for Implementation (`Track Group R`)
**Target Crates:** `crates/tonband`, `crates/tona-video` (or `audio_engine::video`), `crates/tonalang`
**Related Docs:** [`docs/design/distributed_audio_sync_and_warm_preroll.md`](./distributed_audio_sync_and_warm_preroll.md), [`SPEC.md`](../../crates/tonalang/SPEC.md), [`GRAMMAR.md`](../../crates/tonalang/GRAMMAR.md)

---

## 1. Executive Summary & Core Objectives

Tona and `tonband` execute sample-accurate, real-time and offline-rendered DSP graphs (`Audio`, `Control`, `Midi`, `Pattern`, `Array`, and `Signal` streams) with strict zero-allocation guarantees on the audio thread. Extending the engine to support **synchronized video/visualizer rendering** and **external signal output** (OSC, Art-Net/sACN DMX512, Hardware/Web MIDI Out, DC-coupled CV/Gate, and POSIX shared-memory IPC) requires an architecture that satisfies four non-negotiable invariants:

1. **Zero-Cost Skipping on Audio-Only Renders (`RenderSubsystemMask` & Dead-Branch Pruning):**
   - When rendering audio-only output (`tona-render track.vibe -o out.wav`) or running with video/external I/O disabled, **100% of visual sinks, external signal sinks, and any upstream modulator/analysis subgraphs that exclusively feed them** must be pruned out of the active execution schedule (`active_nodes[dense_id] = false`).
   - Inline visual/telemetry/external tap nodes (`kick > vis > out`) must degrade to an $O(1)$ zero-copy buffer pass-through when their subsystem bit is disabled or when `.bypass()` / `.mute()` is toggled at runtime.
2. **100% Real-Time Safe Audio Hot Path (Zero Allocations, Zero Syscalls, Zero GPU Waits):**
   - The real-time audio callback (`AudioThreadState::process_node_sequential` and the parallel wavefront scheduler) must never allocate heap memory, lock mutexes, invoke network syscalls (`sendto`/`recvfrom`), or wait on GPU command buffers.
   - Feature extraction and signal decimation on the audio thread write fixed-size `#[repr(C)]` POD packets into pre-allocated, lock-free `rtrb` SPSC ring buffers (`VisualFrameUniforms`, `ExternalSignalEvent`).
3. **GPU-Offloaded Rendering via `gpu-compute`, `gpu-compute-derive`, and `wgsl-tmpl`:**
   - All pixel synthesis, FFT waterfall/ribbon rasterization, signed-distance-field (SDF) raymarching, vectorscope persistence, bloom, ACES/AgX tonemapping, and TPDF dithering run on the GPU via `gpu-compute` (`ComputeDevice`, `CommandStream`) and parameterized `wgsl-tmpl` (`.tmpl.wgsl`) compute shaders.
   - Works identically on hardware Vulkan/Metal/WebGPU GPUs and headless CI via Mesa Lavapipe (`libvulkan_lvp.so` with cached `OnceLock<ash::Entry>`).
   - Pure-Rust container encoding (`y4m`, `mp4`, `gif`, `png`) muxes GPU-rendered frames with sample-accurate master audio in `tona-render` without external `ffmpeg` subprocess dependencies.
4. **Unified First-Class Graph & DSL Ergonomics:**
   - Every visual and external-signal sink is a standard `#[audio_node]` implementing `GraphNode` and wired with standard Tona `>` (pipe), `>>` (bus route), and `~>` (modulation) operators.

---

## 2. Subsystem Gating, Dead-Branch Pruning & Runtime Enable/Disable

### 2.1 Current Execution & Pruning Behaviour

In `crates/tonband/src/engine/execution/node.rs`, `AudioThreadState::process_node_sequential` already checks `self.active_nodes: Option<Vec<bool>>` in $O(1)$ before collecting inputs or allocating scratch buffers:

```rust
if let Some(active) = &self.active_nodes
    && !active.get(dense_id.0).copied().unwrap_or(false)
{
    return;
}
```

However, in `crates/tonband/src/offline_renderer.rs`, `OfflineRenderMode::Normal` currently assigns `self.state.active_nodes = None`, causing **every node in the graph** to execute even if its output never reaches `master_output_node` or an enabled sink. Furthermore, `ProcessContext` (`crates/tonband/src/graph/context.rs`) only exposes a boolean `VisualizerConfig { enabled: bool }` that gates the internal FFT inside `VisualizerNode::process`, still paying for upstream modulator chains (e.g., an `EnvelopeFollower` + `SpectrumAnalyzer` branch wired solely into a visualizer or OSC sink).

### 2.2 `RenderSubsystemMask` & `NodeSubsystemRole`

We introduce strongly-typed subsystem flags in `crates/tonband/src/graph/context.rs` and node role classification in `crates/tonband/src/graph/node.rs`:

```rust
bitflags::bitflags! {
    /// Controls which output subsystems are active during graph compilation and execution.
    #[repr(transparent)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct RenderSubsystemMask: u8 {
        /// Master audio bus (`out`) and hardware audio channel routes (`out_ch`).
        const AUDIO_OUT           = 1 << 0;
        /// Offline/live GPU video rendering (`VideoOutNode`, `VisualSceneNode`).
        const VIDEO_OUT           = 1 << 1;
        /// External hardware/network signal sinks (`OscOutNode`, `DmxOutNode`, `MidiOutputNode`, `CvGateNode`, `ShmSinkNode`).
        const EXTERNAL_SIGNAL_OUT = 1 << 2;
        /// Interactive UI / TUI / WebSocket telemetry taps (`VisualizerNode`, `BroadcasterNode`, `AudioMeterNode`).
        const UI_TELEMETRY        = 1 << 3;

        /// Default for offline WAV/FLAC rendering (`tona-render` without `--video` or `--enable-external-io`):
        /// skips 100% of video, external I/O, and UI telemetry work.
        const HEADLESS_AUDIO_ONLY = Self::AUDIO_OUT.bits();
        /// Default for offline video + audio rendering (`tona-render --video out.mp4`).
        const OFFLINE_AUDIO_VIDEO = Self::AUDIO_OUT.bits() | Self::VIDEO_OUT.bits();
        /// Default for interactive live engine playback (`vibe play` / studio UI).
        const LIVE_ALL            = Self::AUDIO_OUT.bits()
                                  | Self::VIDEO_OUT.bits()
                                  | Self::EXTERNAL_SIGNAL_OUT.bits()
                                  | Self::UI_TELEMETRY.bits();
    }
}

/// Declares how a `GraphNode` participates in output sink reachability analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeSubsystemRole {
    /// Pure generator, processor, or modulator. Only active if reachable backward from an active sink.
    PureProcessor,
    /// Terminal or inline audio output sink (active when `RenderSubsystemMask::AUDIO_OUT` is set).
    AudioSink,
    /// GPU video or shader scene sink (active when `RenderSubsystemMask::VIDEO_OUT` is set and node is not bypassed/muted).
    VideoSink,
    /// External protocol sink: OSC, DMX/Art-Net, MIDI Out, CV/Gate, SHM (active when `EXTERNAL_SIGNAL_OUT` is set and not bypassed/muted).
    ExternalSignalSink,
    /// Interactive UI/TUI telemetry tap (active when `UI_TELEMETRY` is set and not bypassed/muted).
    UiTelemetrySink,
}
```

Every `GraphNode` defaults to `fn subsystem_role(&self) -> NodeSubsystemRole { NodeSubsystemRole::PureProcessor }`, while sink nodes override `subsystem_role()`.

### 2.3 Backward Transitive Closure Pruning (`compute_active_nodes_for_subsystems`)

During topology rebuild (`AudioThreadState::rebuild_topology_if_needed` and `OfflineRenderContext::setup_render_target`), the engine computes `active_nodes: Vec<bool>` of length `dense_nodes.len()` by seeding a reverse BFS queue with all **root sink nodes** whose `NodeSubsystemRole` matches the active `RenderSubsystemMask` and whose runtime `.bypass()` / `.mute()` flags are false:

```mermaid
flowchart RL
    subgraph AudioPath["Audio Path (Always Active under AUDIO_OUT)"]
        Out["MasterBusNode (AudioSink)"] --> Lim["Limiter"]
        Lim --> Mix["Stem Bus"]
        Mix --> Kick["KickSynth"]
        Mix --> Bass["BassSynth"]
    end

    subgraph PrunedVideoBranch["Video-Only Analysis Branch (100% Skipped when VIDEO_OUT = 0)"]
        Vid["VideoOutNode (VideoSink)"] -.->|"Pruned"| Spec["SpectrumAnalyzer (64-bin)"]
        Vid -.->|"Pruned"| Env["EnvelopeFollower"]
        Spec -.->|"Pruned"| Bass
        Env -.->|"Pruned"| Kick
    end

    subgraph PrunedOscBranch["External Signal Branch (100% Skipped when EXTERNAL_SIGNAL_OUT = 0)"]
        Osc["OscOutNode (ExternalSignalSink)"] -.->|"Pruned"| Lfo["Dedicated DMX LFO"]
    end
```

1. **Dangling Sink & Dedicated Upstream Branch Elimination:**
   If `kick > env_follower > OscOut(...)` and `bass > spectrum_64 > VideoOut(...)` are present in the script, and the user renders audio-only (`RenderSubsystemMask::HEADLESS_AUDIO_ONLY`), neither `OscOut` nor `VideoOut` seeds the backward walk. Consequently:
   - `OscOutNode`, `VideoOutNode`, `env_follower`, and `spectrum_64` all receive `active_nodes[dense_id] = false`.
   - `KickSynth` and `BassSynth` remain `active_nodes[dense_id] = true` because they are reachable from `MasterBusNode`.
   - **Zero CPU cycles** are spent on `env_follower`, `spectrum_64`, `OscOutNode`, or `VideoOutNode`.
2. **Inline Tap Zero-Copy Fast-Path:**
   If a user wires a visualizer or external sink _inline_ (`kick > Visualizer() > out` or `lfo > OscOut(...) > synth.cutoff`), the node _is_ in the backward closure of `MasterBusNode`. When its subsystem bit (`UI_TELEMETRY` or `EXTERNAL_SIGNAL_OUT`) is disabled in `ProcessContext::subsystem_mask` or when the node's `.bypass()` is set:
   - `run_node_processing` (`crates/tonband/src/engine/execution/node.rs`) immediately executes `output_batch.clone_from(input_batch)` (Ref-counted/slice copy elision) without invoking FFT, ring-buffer pushes, or value formatting.
3. **Dynamic Runtime Enable/Disable (`EngineCommand` & Live Control):**
   - `EngineCommand::SetSubsystemMask(RenderSubsystemMask)` and `EngineCommand::SetNodeEnabled { node_id: NodeId, enabled: bool }` update the mask or per-node state on the audio thread and set `topology_dirty = true` (recomputing the bitmask in $< 5\ \mu\text{s}$ using pre-allocated scratch vectors on `AudioThreadState`).
   - In Tona, any visual or external node supports `.bypass(1)` / `.mute(1)` and pattern-driven gating (`vis.bypass("[0 1]*4")`).

---

## 3. GPU-Accelerated Video & Visualizer Pipeline (`gpu-compute` + `wgsl-tmpl`)

### 3.1 Architecture Overview

To render high-resolution (`1080p` / `4K` at `60`–`120 fps`) audio-reactive visualizations without stalling DSP execution or falling back to slow CPU rasterization, video rendering is split into two strictly decoupled stages:

1. **Stage A — Real-Time Audio Feature & Stem Tap (`VideoOutNode` / `VisualTapNode` in `crates/tonband`):**
   Runs on the audio thread (only when `RenderSubsystemMask::VIDEO_OUT` is active). Accumulates sample-accurate per-stem and master audio features over each video frame interval ($\Delta N = \text{round}(f_s / \text{fps})$ samples, tracked with fractional Bresenham phase accumulator so non-integer ratios like $44100 / 60 = 735.0$ or $48000 / 59.94$ never drift over multi-hour renders) and pushes a single `#[repr(C)] VisualFramePacket` per frame into an `rtrb::Producer<VisualFramePacket>`.
2. **Stage B — GPU Compute Shader Pipeline (`crates/tona-video` using `gpu-compute` + `wgsl-tmpl`):**
   Runs on a dedicated GPU worker thread (or lock-step frame consumer in `tona-render`). Consumes `VisualFramePacket`s, uploads uniforms and waveform/FFT slices to GPU storage buffers via `gpu-compute::CommandStream`, dispatches precompiled `.tmpl.wgsl` compute shaders, reads back RGBA8/YUV420p frames via double-buffered staging buffers, and streams them to the pure-Rust container muxer (`y4m`, `mp4`, `gif`, `png`) or live UI texture.

```mermaid
sequenceDiagram
    participant AT as Audio Thread (RT Safe)
    participant RB as rtrb<VisualFramePacket> (Lock-Free)
    participant GPU as GPU Worker (gpu-compute + wgsl-tmpl)
    participant MUX as Pure-Rust Muxer (y4m / mp4 / gif / png)

    Note over AT: RenderSubsystemMask::VIDEO_OUT == true
    AT->>AT: Process 128-sample block (RMS, Peak, 64-bin microfft, XY Scope)
    AT->>RB: At frame boundary (e.g. 735 samples): push(VisualFramePacket)
    RB->>GPU: pop(VisualFramePacket)
    GPU->>GPU: Upload Uniforms + Stem Waveforms/Bins to StorageBuffer
    GPU->>GPU: Dispatch WGSL Kernels (Scene -> Ribbon/FFT -> Bloom/ACES Tonemap)
    GPU->>GPU: Async Readback (Double-Buffered Staging Slot N-1)
    GPU->>MUX: Encode Frame (Y4M / MP4 / GIF / PNG)
```

### 3.2 `#[repr(C)]` GPU Frame Packet (`VisualFrameUniforms`)

All data crossing from `tonband` to `gpu-compute` uses `bytemuck::{Pod, Zeroable}` `#[repr(C, align(16))]` structs with std140/std430-compatible layout so they can be uploaded directly into `@group(0) @binding(0) var<uniform> frame: VisualFrameUniforms`:

```rust
pub const MAX_VISUAL_STEMS: usize = 8;
pub const VISUAL_FFT_BINS: usize = 64;
pub const VISUAL_SCOPE_SAMPLES: usize = 256;

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct StemVisualFeatures {
    /// RMS energy (linear, 0.0..1.0+).
    pub rms: f32,
    /// True peak amplitude in current frame window.
    pub peak: f32,
    /// Fast-attack, exponential-release envelope follower output.
    pub envelope: f32,
    /// Spectral flux / transient onset strength.
    pub transient_flux: f32,
    /// Spectral centroid (normalized 0.0..1.0).
    pub spectral_centroid: f32,
    /// Sub-bass band energy (20..120 Hz).
    pub band_sub: f32,
    /// Midrange band energy (250..2500 Hz).
    pub band_mid: f32,
    /// High-frequency brilliance energy (2.5..16 kHz).
    pub band_high: f32,
    /// 64 log-spaced magnitude bins (dBFS normalized to 0.0..1.0).
    pub fft_bins: [f32; VISUAL_FFT_BINS],
    /// Downsampled stereo/mono waveform slice for oscilloscope / Lissajous XY rendering.
    pub scope_left: [f32; VISUAL_SCOPE_SAMPLES],
    pub scope_right: [f32; VISUAL_SCOPE_SAMPLES],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct VisualFrameUniforms {
    /// Frame dimensions in pixels (`[width, height, inv_width, inv_height]`).
    pub resolution: [f32; 4],
    /// Timing state (`[time_sec, beat_phase, bar_phase, bpm]`).
    pub timing: [f32; 4],
    /// Frame index and active stem count (`[frame_index, stem_count, preset_id, flags]`).
    pub meta: [u32; 4],
    /// Up to 8 user-modulated shader parameters (`shader_param_0` .. `shader_param_7` via `~>`).
    pub custom_params: [f32; 8],
    /// Master bus visual features + per-stem features (`stems[0]` = Master, `stems[1..8]` = Stems).
    pub stems: [StemVisualFeatures; MAX_VISUAL_STEMS],
}
```

### 3.3 `gpu-compute` & `wgsl-tmpl` Shader Pipeline

Following the workspace's `gpu-compute`, `gpu-compute-derive`, and `wgsl-tmpl` conventions:

- **Precompiled Parameterized `.tmpl.wgsl` Shaders:**
  All shaders live in `crates/tona-video/shaders/*.tmpl.wgsl` and are compiled and validated at build time via `wgsl-tmpl` (`#[wgsl_template]`). Template parameters specialize workgroup dimensions, stem counts, color space conversion (`RGBA8_SRGB` vs `YUV420P_BT709`), and anti-aliasing sample counts without runtime string concatenation.
- **Built-in Composable GPU Compute Stages (`@compute @workgroup_size(16, 16, 1)`):**
  1. `background_sdf_scene.tmpl.wgsl`: Audio-reactive SDF raymarching / synthwave grid / harmonic mandala driven by `timing.beat_phase`, `stems[0].band_sub`, and `custom_params`.
  2. `waterfall_spectrogram.tmpl.wgsl`: Persistent 2D history ring texture updated per frame with the 64 log-frequency bins across up to 8 color-coded stems, rendered with bicubic Hermite interpolation.
  3. `oscilloscope_lissajous.tmpl.wgsl`: Distance-field anti-aliased multi-stem oscilloscope ribbon and stereo XY vectorscope with configurable phosphor persistence decay (`temporal_feedback_decay`).
  4. `post_bloom_tonemap_encode.tmpl.wgsl`: Separable HDR dual-Kawase bloom, ACES / AgX filmic tonemapping, TPDF dithering, and optional direct planar **BT.709 YUV420p conversion on the GPU** so `y4m` / `mp4` encoders receive ready-to-mux planes without CPU RGB-to-YUV loops.
- **Zero-Allocation Persistent Command Stream & Double-Buffered Readback:**
  - `GpuVideoRenderer` initializes `ComputeDevice` once (caching `ash::Entry` in a process-wide `OnceLock<ash::Entry>` for Mesa Lavapipe compatibility) and allocates persistent GPU storage buffers (`uniform_buf`, `temporal_accum_buf_a`, `temporal_accum_buf_b`, `rgba_out_buf`, `yuv_out_buf`) plus two host-visible readback staging buffers (`staging_buf[0]`, `staging_buf[1]`).
  - Frame $N$ dispatches compute kernels into `CommandStream` (reusing the persistent command buffer via reset) while the CPU reads back and encodes Frame $N-1$ from the opposite staging buffer.

### 3.4 Pure-Rust Container Export in `tona-render`

- **Y4M Uncompressed Video Stream (`y4m` crate):** `tona-render script.vibe -o track.wav --video track.y4m --fps 60 --resolution 1920x1080` streams planar `YUV420p` directly from the GPU's `yuv_out_buf` staging buffer.
- **Animated GIF / PNG Sequence (`gif` / `png` crates):** Direct album-art loops and frame-accurate visual regression snapshots.
- **MP4 Container (`mp4` crate):** Muxes synchronized AAC/PCM audio tracks and video sample tables in pure Rust.

---

## 4. First-Class External Signal Sinks (`EXTERNAL_SIGNAL_OUT`)

### 4.1 Unified Non-RT External I/O Worker (`ExternalIoWorker`)

Currently, `NetworkDspNode` (`crates/tonband/src/modules/net_dsp.rs`) invokes `UdpSocket::send_to` and `recv_from` directly inside `GraphNode::process` on the audio thread—a real-time safety violation if the kernel socket buffer contends. Meanwhile, `OscSender` (`crates/tonband/src/io/osc/sender.rs`) and `ShmRingBuffer` (`crates/tonband/src/shm.rs`) exist as standalone helpers not exposed as composable Tona nodes.

We unify all external signal transmission behind a single **lock-free SPSC event queue** (`rtrb::Producer<ExternalSignalEvent>` on `ProcessContext`, with capacity `4096` pre-allocated events) drained by a dedicated non-real-time `ExternalIoWorker` thread:

```rust
#[derive(Clone, Copy, Debug)]
pub enum ExternalSignalEvent {
    /// Open Sound Control message with up to 4 inline float/int arguments (zero heap allocation).
    OscFloat {
        endpoint_id: u16,
        address_id: u16,
        arg_count: u8,
        args: [f32; 4],
    },
    /// Art-Net (`OpOutput` 0x5000) / sACN DMX512 universe slot update.
    DmxSlots {
        endpoint_id: u16,
        universe: u16,
        start_channel: u16, // 1..=512
        count: u8,
        values: [u8; 16],
    },
    /// Hardware / ALSA / CoreMIDI / WebMIDI output message.
    MidiMessage {
        port_id: u16,
        status: u8,
        data1: u8,
        data2: u8,
    },
    /// Named telemetry broadcast event for WebSocket / UDP subscribers.
    TelemetryScalar {
        topic_id: u16,
        value: f32,
        beat_phase: f32,
    },
}
```

Endpoint sockets (`UdpSocket` for OSC and Art-Net/sACN), OSC address strings (`/dmx/strobe`, `/shader/bloom`), and MIDI port handles are registered in an immutable lookup table (`ExternalEndpointRegistry`) during graph compilation and indexed by compact `u16` IDs (`endpoint_id`, `address_id`, `port_id`). This guarantees **zero string formatting and zero heap allocation** on the audio thread.

### 4.2 External Signal Node Catalog (`crates/tonband/src/modules/`)

| Node Struct                       | Tona Constructor                                                                     | Inputs (`DataValue`)                | Subsystem Role                     | Key Behavior & Optimizations                                                                                                                                                                                                                                                         |
| :-------------------------------- | :----------------------------------------------------------------------------------- | :---------------------------------- | :--------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **`OscOutNode`**                  | `OscOut(target: "127.0.0.1:9000", addr: "/synth/env", rate: 120.hz, epsilon: 0.001)` | `Audio`, `Control`, `Array`, `Midi` | `ExternalSignalSink`               | Decimates audio/control signals at `rate` Hz (default `120 Hz`) and suppresses redundant packets when $\|\Delta x\| < \epsilon$. Supports pass-through output so it can be used either as a terminal sink or inline tap.                                                             |
| **`DmxOutNode`**                  | `DmxOut(universe: 1, channel: 1, host: "127.0.0.1:6454", rate: 44.hz)`               | `Audio`, `Control`, `Array`         | `ExternalSignalSink`               | Clamps `[0.0, 1.0]` signals to `u8` (`0..=255`), packs up to 16 contiguous DMX channels per node into a universe buffer on `ExternalIoWorker`, and transmits standard Art-Net `ArtDmx` (`0x5000`) UDP packets at up to `44 Hz`.                                                      |
| **`MidiOutNode`**                 | `MidiOut(port: "Prophet-6", channel: 1, cc: 74, rate: 200.hz)`                       | `Midi`, `Control`, `Audio`          | `ExternalSignalSink`               | Extends `MidiOutputNode` (`crates/tonband/src/modules/midi_output.rs`): forwards `DataValue::Midi` (`NoteOn`, `NoteOff`, `CC`, `PitchBend`, `Clock`) directly AND quantizes `Control`/`Audio` inputs into 7-bit CC or 14-bit PitchBend with hysteresis.                              |
| **`CvOutNode`**                   | `CvOut(channel: 3, mode: "unipolar" \| "bipolar" \| "v_oct")`                        | `Audio`, `Control`, `Midi`          | `AudioSink` + `ExternalSignalSink` | Combines `CvGateNode` (`1V/oct` pitch + Gate) with direct routing to hardware output channel `channel` (`hardware_routing`), **bypassing the master bus high-pass DC-blocker** so DC-coupled interfaces (Expert Sleepers ES-8/ES-9, MOTU Ultralite) output accurate static voltages. |
| **`ShmSinkNode`**                 | `ShmOut(name: "/tona_vis_0", channels: 2)`                                           | `Audio`, `Control`                  | `ExternalSignalSink`               | Writes sample-accurate audio blocks and frame metadata directly into POSIX shared memory via `ShmRingBuffer` (`crates/tonband/src/shm.rs`) using atomic release ordering for sub-millisecond local IPC to TouchDesigner, Blender, or external Rust/C++ visualizers.                  |
| **`NetworkDspNode` (Refactored)** | `NetDsp(target: "127.0.0.1:9100")`                                                   | `Audio`                             | `ExternalSignalSink`               | Refactored in `crates/tonband/src/modules/net_dsp.rs` to replace synchronous `UdpSocket::send_to`/`recv_from` on the audio thread with lock-free `rtrb` SPSC TX/RX rings serviced by `ExternalIoWorker`.                                                                             |

---

## 5. Tona Language, Compiler & CLI Integration (`crates/tonalang`)

### 5.1 Composable DSL Syntax

Visualizers, GPU video scenes, and external signal outputs integrate naturally into Tona (`SPEC.md` and `GRAMMAR.md`) without special statement keywords:

```vibe
bpm(128)

// 1. Audio synthesis stems
kick = Kick808(freq: 48.hz, decay: 320.ms) * Pattern("x . x .")
bass = Saw(freq: Pattern("c2 . eb2 g2")) > MoogLadder(cutoff: 420.hz, res: 0.6)

// 2. Audio-reactive envelope follower shared across GPU video & external DMX/OSC
kick_env = kick > EnvelopeFollower(attack: 2.ms, release: 90.ms)

// 3. External Signal Outputs (100% skipped in headless audio-only renders!)
kick_env > OscOut(target: "127.0.0.1:9000", addr: "/lights/kick_pulse", rate: 120.hz)
kick_env > DmxOut(universe: 1, channel: 1, host: "127.0.0.1:6454")
bass > ShmOut(name: "/tona_bass_stem")

// 4. GPU-Offloaded Video Scene (100% skipped unless VIDEO_OUT is enabled!)
scene = VideoOut(
    preset: "cyber_oscilloscope",
    width: 1920,
    height: 1080,
    fps: 60,
    bloom: 0.35
)
kick >> scene.stem(1)
bass >> scene.stem(2)
kick_env ~> scene.bloom_intensity

// 5. Master Audio Output
(kick + bass) > Limiter(ceiling: -0.3.db) > out
```

### 5.2 CLI & Runtime Controls (`tona-render` & `LiveControl`)

- **`tona-render` Flags (`crates/tonalang/src/bin/tona_render.rs`):**
  - Default (`tona-render song.vibe -o song.wav`): sets `RenderSubsystemMask::HEADLESS_AUDIO_ONLY`. `VideoOut`, `OscOut`, `DmxOut`, `ShmOut`, `Visualizer`, and `kick_env` (since `kick_env` only feeds `OscOut`, `DmxOut`, and `scene`) are **completely pruned** from `active_nodes`.
  - `--video <PATH>` (`.y4m`, `.mp4`, `.gif`, or directory of `.png` frames): sets `RenderSubsystemMask::OFFLINE_AUDIO_VIDEO`, initializes `GpuVideoRenderer` via `gpu-compute`, and renders video frames in deterministic lock-step with offline audio blocks.
  - `--video-resolution <WxH>` (default `1920x1080`), `--video-fps <FPS>` (default `60`), `--video-preset <NAME>`.
  - `--enable-external-io`: sets `RenderSubsystemMask::EXTERNAL_SIGNAL_OUT` during offline/realtime render (e.g., to record or stream OSC/DMX/MIDI cues).
- **`LiveControl` & Engine Commands (`crates/tonalang/src/runtime/live_control.rs`):**
  - `set_subsystem_enabled(subsystem: RenderSubsystemMask, enabled: bool)` toggles `VIDEO_OUT`, `EXTERNAL_SIGNAL_OUT`, or `UI_TELEMETRY` on the fly without audio dropouts.

---

## 6. Verification, Testing & Benchmark Matrix

1. **Dead-Branch Pruning & Zero-Overhead Audio-Only Test (`test_subsystem_mask_prunes_video_and_external_branches`):**
   - Construct a graph with `Kick -> MasterBus` plus a heavy auxiliary branch `Kick ->EnvFollower -> SpectrumAnalyzer -> [VideoOut, OscOut, DmxOut]`.
   - Under `RenderSubsystemMask::HEADLESS_AUDIO_ONLY`, assert `active_nodes` marks `EnvFollower`, `SpectrumAnalyzer`, `VideoOut`, `OscOut`, and `DmxOut` as `false` and their `process()` methods are invoked `0` times across `1,000` audio blocks.
2. **Real-Time Zero-Allocation Audit (`test_video_and_external_sinks_zero_heap_alloc`):**
   - Execute `VideoOutNode`, `OscOutNode`, `DmxOutNode`, `MidiOutNode`, `CvOutNode`, and `ShmSinkNode` under the workspace's `TrackingAllocator` (`assert_zero_allocs`) with `RenderSubsystemMask::LIVE_ALL` enabled and verify `0` heap allocations on the audio thread.
3. **Deterministic Headless GPU Compute Render Test (`test_gpu_video_renderer_lavapipe_y4m_deterministic`):**
   - Run `GpuVideoRenderer` on `gpu-compute` (using hardware Vulkan or Mesa Lavapipe) for `60` frames driven by a synthetic sine + impulse stem, verify non-black audio-reactive pixel energy differentiation between silent and peak frames, and validate the emitted `.y4m` / `.gif` container header and frame count.
4. **Loopback External Signal Protocol Tests (`test_osc_and_dmx_loopback_worker`):**
   - Bind ephemeral local UDP sockets (`127.0.0.1:0`), feed a ramp `Control` signal into `OscOutNode` and `DmxOutNode`, and assert that `ExternalIoWorker` delivers valid OSC binary packets (`rosc::decoder::decode_udp`) and Art-Net `OpOutput` (`0x5000`) DMX512 frames with hysteresis decimation.
