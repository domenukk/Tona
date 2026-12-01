# Audio Engine Architecture and UI Integration

This document specifies how `crates/tonband` and `crates/tonband-macros` handle parameters, sample-accurate events, lock-free UI communication, procedural node codegen, and parallel scheduling across desktop, WebAssembly (`AudioWorklet`), and embedded `no_std` targets (such as Cortex-M4F and Cortex-M33 / RP2350).

For the higher-level system overview and Bevy ECS frontend integration, see [`docs/architecture.md`](./docs/architecture.md).

## 1. Design Basis from CLAP and VST3

- **Parameter domain**: VST3 normalizes all wire parameters to `[0.0, 1.0]`, whereas CLAP transmits plain physical values (for example `20.0..=20_000.0` Hz) and marks boolean/enum parameters as stepped metadata. `tonband` adopts plain `f32` values so DSP nodes operate directly in physical units without redundant range conversions.
- **Sample-accurate events**: CLAP merges notes, MIDI, and parameter changes into a single time-sorted event stream per block. `tonband` follows the same model via `UnifiedEventQueue` combined with sub-block splitting.
- **Thread separation**: GUI/host threads and the real-time audio thread never share locks. All mutations and telemetry travel over pre-allocated lock-free SPSC/MPMC queues and atomics.

## 2. Core Engine Subsystems

### 2.1 Plain-Value Parameters and `Param<'a>`

`Param<'a>` unifies unmodulated and audio/automation-modulated control ports in node `process()` methods:

- **Constant path (`Param::constant`)**: When a control port has no buffer input, `param.is_constant()` returns `true` and nodes can take a block-rate fast path instead of recomputing coefficients per sample.
- **Varying path (`Param::varying`)**: When a control port is driven by an audio-rate modulator or dense automation buffer, `Param<'a>` borrows the upstream slice directly with zero copies and zero heap allocation.
- **Buffer bounds**: Pre-allocated pools and parameter buffers scale by target via `buffer_pool::MAX_FRAMES`: `8192` frames on desktop `std`, `2048` on `wasm32`, and `256` on embedded `no_std` / `embedded-dsp`.
- **Integer-indexed dispatch**: Each parameter has a compile-time index (`PARAM_IDX_*`). `set_parameter_fast(idx, value)` and `get_parameter_fast(idx)` read and write fields without string hashing or comparisons.

### 2.2 `UnifiedEventQueue` and Sub-Block Processing

`events::unified::UnifiedEventQueue` is a fixed-capacity, non-allocating queue storing `(frame_offset, EventKind)` entries in pre-allocated storage:

- Chronological pushes execute in $O(1)$ without re-sorting.
- During block execution (`crates/tonband/src/engine/execution/`), the engine queries `next_event_frame()`, processes audio up to the next event boundary, applies events scheduled at that frame, and advances through the remainder of the block.
- Discrete triggers (MIDI notes, per-step parameter locks, transport jumps) therefore land on their exact sample offset inside the callback buffer.

### 2.3 Lock-Free Command, Gesture, and IPC Queues

Host and cross-core communication uses bounded lock-free queues (`crates/tonband/src/engine/commands/` and `state.rs`):

- **Command throttling**: In real-time safety mode, the callback drains at most `MAX_COMMANDS_PER_BLOCK` (`256`) graph or IPC commands per block; excess commands remain queued for subsequent blocks.
- **IPC status queue**: When an IPC host attaches a status ring (`AudioThreadState::ipc_status_queue`, bounded `ArrayQueue<IpcStatus>`), `ProcessContext` exposes it to nodes for parameter feedback and status notifications; offline or standalone graphs that do not register an IPC consumer pass `None` with zero overhead.
- **Parameter gestures and flush**: `BeginGesture` and `EndGesture` bracket interactive knob edits for host automation recording, and `Flush` invokes `GraphNode::flush()` across nodes when parameters move while transport is stopped.
- **Multi-core / embedded transport**: Commands and status payloads serialize compactly (for example via `postcard`) so the UI can run on a separate microcontroller core, browser main thread, or desktop thread without shared mutable state.

### 2.4 Visualizer and Metering Streams

High-rate waveform, spectrum, and loudness taps never lock on the audio thread:

- Nodes annotated with `#[visualizer(decimation = N)]` receive generated `VisualizerOutput` helpers in `crates/tonband-macros`.
- Visualizer and recorder nodes push decimated samples into pre-allocated lock-free SPSC ring producers (`Option<SendProducer<f32>>`) mutated exclusively through `&mut self` in `process()`, or hand pooled buffers back through `IpcStatus::VisualizerReady`.

### 2.5 The `#[audio_node]` Procedural Macro

`crates/tonband-macros` generates `GraphNode` implementations, port tables, fast parameter dispatch, and optional serializable state structs from declarative attributes:

```rust
#[audio_node]
#[node(name = "Distortion", doc = "docs/modules/distortion.md")]
#[inputs(
    in_signal(Audio, required, doc = "Audio input signal."),
    drive(Control, Audio, min = 0.0, max = 1.0, default = 0.5, doc = "Drive"),
    mix(Control, Audio, min = 0.0, max = 1.0, default = 1.0, doc = "Dry/wet mix"),
)]
#[outputs(out(Audio, required, doc = "Processed output."))]
struct DistortionNode {
    drive: f32,
    mix: f32,
}
```

Generated items include:

- Port and parameter index constants (`INPUT_IN_SIGNAL`, `PARAM_IDX_DRIVE`).
- `set_parameter_fast` / `get_parameter_fast`, parameter range clamping, and `param_snapshot()` / `params_changed()` helpers.
- Typed `<Node>Inputs<'a>` and `<Node>OutputsWriter` wrappers constructed from each block's `DataBatch`.
- Optional `<Node>State` structs with `serde` derives (plus extra derives via `derive_state(...)`) and embedded module documentation (`docs/modules/*.md`, verified by `scripts/check_modules.py`).

### 2.6 Dynamic Port Groups

Nodes with a runtime-sized set of repeated channel ports (such as `Mixer` and multi-channel routers) declare `#[group]` and `#[group_ports]`:

```rust
#[audio_node]
#[node(name = "Mixer", doc = "docs/modules/mixer.md")]
#[inputs(out_gain(Control, min = 0.0, max = 1.0, default = 0.8, doc = "Master gain"))]
#[outputs(out(Audio, required, doc = "Mixed output"))]
#[group(name = "channel", count = "self.channel_count")]
#[group_ports(
    audio(Audio, prefix = "in", doc = "Channel audio"),
    gain(Control, prefix = "gain", default = 0.8, min = 0.0, max = 1.0,
         field = "gains", doc = "Per-channel gain"),
    pan(Control, prefix = "pan", default = 0.5, min = 0.0, max = 1.0,
         field = "pans", doc = "Per-channel pan"),
)]
struct MixerNode {
    out_gain: f32,
    channel_count: usize,
    gains: Vec<f32>,
    pans: Vec<f32>,
}
```

| Generated item                    | Purpose                                                                        |
| --------------------------------- | ------------------------------------------------------------------------------ |
| `ChannelInputs<'a>`               | Per-channel view with `Option<&AudioBuffer>` audio and `Param<'a>` controls    |
| `STATIC_INPUT_COUNT`              | Count of fixed (non-group) input ports                                         |
| `group_count()`                   | Active channel count evaluated from `count`                                    |
| `group_<port>_idx(ch)`            | `DataBatch` index for port `<port>` of channel `ch`                            |
| `iter_<group>(&self, &DataBatch)` | Non-allocating iterator yielding `ChannelInputs<'a>` for each channel instance |

### 2.7 Parallel Execution, Chain Fusion, Latency, and Tail Suspension

- **DAG scheduling**: Nodes are sorted into topological wavefront layers (`engine::parallel`) with single-fanout chains fused into contiguous stages (`engine::parallel_chains`) to preserve cache locality.
- **Worker pool**: `engine::dag_pool::AudioThreadPool` dispatches tasks via lock-free atomics with real-time priority setup where available, bounded spin before parking, and `catch_unwind` isolation per worker task.
- **Latency compensation (PDC)**: Branch delay lines align differing `GraphNode::latency_samples()` paths across parallel splits and sidechains (`engine::latency`).
- **Tail-aware suspension**: Sequential, parallel, and fused-chain schedulers query `GraphNode::tail_samples()` and suspend silent nodes only once `silent_samples >= tail_samples`, waking them immediately when new audio, MIDI, or parameter changes arrive.
- **Lifecycle hooks**: `activate(sample_rate, max_frames)` prepares sample-rate-dependent state and scratch capacity off the steady-state loop; `reset()` clears filter states, delay lines, and smoothers on seek or transport stop.

## 3. Data and Control Flow

```mermaid
flowchart TD
    subgraph UI["UI / Host Thread"]
        Controls["Controls, Sequencer Edits, Automation"]
        State["UI & Metering State"]
    end

    subgraph RT["Real-Time Audio Thread"]
        CmdDrain["Bounded Command Drain (MAX_COMMANDS_PER_BLOCK)"]
        EventQ["UnifiedEventQueue (Sub-Block Split)"]
        ParamBuf["Param<'a> Constant / Varying Slices"]
        Nodes["GraphNode Wavefronts & Fused Chains"]
    end

    Controls -->|"Lock-free command / IPC queue"| CmdDrain
    CmdDrain --> EventQ
    EventQ -->|"next_event_frame()"| Nodes
    ParamBuf --> Nodes
    Nodes -->|"SPSC visualizer rings & IpcStatus"| State
```

## 4. Subsystem Summary

| Subsystem                          | Location in `crates/tonband` / `tonband-macros`             | Status                                                             |
| ---------------------------------- | ----------------------------------------------------------- | ------------------------------------------------------------------ |
| `Param<'a>` abstraction            | `src/graph/parameter/`                                      | Implemented; constant fast path and zero-copy varying slices       |
| Integer-indexed parameter dispatch | `tonband-macros` + `GraphNode::*_parameter_fast`            | Implemented across all `#[audio_node]` modules                     |
| `UnifiedEventQueue` sub-blocks     | `src/events/unified.rs`, `src/engine/execution/`            | Implemented; chronological $O(1)$ insert and sample-accurate split |
| IPC command and status queues      | `src/engine/commands/`, `src/engine/state.rs`               | Implemented; optional bounded `ArrayQueue<IpcStatus>` per graph    |
| `BeginGesture` / `EndGesture`      | `src/engine/commands/`                                      | Implemented                                                        |
| `Flush`, `reset()`, `activate()`   | `src/graph/`, `src/engine/`                                 | Implemented                                                        |
| Lock-free visualizer outputs       | `src/graph/visualizer.rs`, `tonband-macros`                 | Implemented; SPSC producers without real-time mutexes              |
| `#[audio_node]` and port groups    | `crates/tonband-macros/src/`                                | Implemented; typed I/O, state structs, and dynamic channel groups  |
| Parallel scheduler & chain fusion  | `src/engine/dag_pool/`, `parallel.rs`, `parallel_chains.rs` | Implemented; lock-free dispatch with panic isolation               |
| Plugin delay compensation (PDC)    | `src/engine/latency.rs`                                     | Implemented                                                        |
| Tail-aware auto-suspension         | `src/engine/execution/node.rs`, `parallel*.rs`              | Implemented; enforces `GraphNode::tail_samples()` before suspend   |
| Embedded AOT graph compilation     | `crates/tona-compiler`                                      | Implemented; Cranelift object output + C99 fallback for 32-bit ARM |
