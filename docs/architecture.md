# Tona Architecture Reference

This document describes the architecture of `tonband` (`crates/tonband`, the real-time modular DSP core) and `tonarack` (`crates/tonarack`, the Bevy visual modular synthesizer and plugin target), covering buffer pooling, topological scheduling, plugin hosting, ECS synchronization, and real-time safety invariants.

For the `#[audio_node]` macro, `Param<'a>` buffers, `UnifiedEventQueue`, and shared-memory ring details, see [`engine_architecture.md`](../engine_architecture.md). For browser `AudioWorklet` and Node.js WebAssembly embedding, see [`web_embedding.md`](./web_embedding.md).

## 1. Audio Engine Core (`crates/tonband` / `tonband`)

### 1.1 Buffers, Data Values, and Memory Pooling

- **Buffer pooling (`buffer_pool`)**: Audio and MIDI buffers are drawn from pre-allocated lock-free bucketed pools (`AudioBufferPool`) sized up to `MAX_FRAMES` (`8192` frames on desktop `std`, `2048` on `wasm32`, `256` on embedded `no_std`). Steady-state callback execution performs zero heap allocations.
- **Data transport (`AudioBuffer`, `DataValue`, `TimedMidiEvent`)**: Nodes exchange interleaved multi-channel `AudioBuffer` blocks with silence flags and deferred linear gain metadata, control buffers via `Param<'a>`, and sample-offset `TimedMidiEvent` sequences.
- **High-level embedding (`EmbeddedModularGraph`)**: Wraps graph nodes, `ModuleRegistry` lookup, topological compilation, dense O(1) parameter indexing (`resolve_param_index`, `set_node_parameter_fast`), sample-accurate MIDI injection, and pre-allocated planar render buffers for Rust apps, games, and `tonband-wasm` (`WasmModularGraph`).
- **Lazy gain and copy-on-write**: Scalar gain changes update `AudioBuffer` metadata in O(1) and are materialized only when a nonlinear stage, meter, or output boundary consumes the samples. Shared downstream buffers use `Arc` reference counting so single-consumer chains mutate in place without copying.
- **Load and xrun telemetry (`telemetry`)**: Wait-free atomics track per-callback execution time, CPU budget ratio, xrun counts, dropped-event counters, peak/RMS levels, and ITU-R BS.1770-4 loudness.

### 1.2 Synthesizers, Samplers, and SIMD DSP

- **Native Rust DSP**: Oscillators, filters, envelopes, reverbs, delays, dynamics, vocal synthesis, time-warp processors, and physical models are implemented in `crates/tonband/src/{dsp,modules}/` without an external DSP graph runtime.
- **Polyphonic voice management**: Instruments such as `PolySynthNode` and `SamplerNode` maintain pre-allocated voice arrays with per-voice parameter smoothers, MPE pitch/pressure/timbre routing, voice stealing, and automatic voice deactivation once envelopes decay.
- **SIMD processing**: On desktop and WebAssembly `simd128` targets, inner loops (oscillator banks, voice summing, nonlinear waveshaping, ZDF filters, and mastering stages) process multi-lane vectors via `wide` (`f32x4` / `f32x8`). On ARM Cortex-M `no_std` targets (`thumbv7em-none-eabihf`, `thumbv8m.main-none-eabihf`), scalar paths compile cleanly without `std`.
- **Silent-tail suspension (`tail_samples`)**: Nodes report their decay tail via `GraphNode::tail_samples()`. Both sequential and parallel schedulers count consecutive silent output frames and suspend idle subgraphs only after the full tail has drained.

### 1.3 Topological Scheduling, Parallel DAG Pool, and PDC

- **Layered topological sort**: Graph edits recompute a topological schedule using Kahn's algorithm, grouping independent nodes into wavefront layers and fusing linear single-fanout chains (`engine::parallel_chains`).
- **Feedback edges**: Cycles are broken at back-edges (`target_layer <= source_layer`) using one-block delay buffers so feedback patches execute deterministically as DAGs.
- **Parallel execution (`AudioThreadPool`)**: Multi-node layers execute across `engine::dag_pool::AudioThreadPool` workers using atomic task indices, bounded spin-wait followed by park/unpark, optional OS real-time thread priority, and per-task `std::panic::catch_unwind` isolation.
- **Plugin delay compensation (`engine::latency`)**: Nodes report lookahead or FFT latency through `latency_samples()`. The engine inserts matching delay lines on parallel branches so summed signals remain phase-aligned at every merge point and bus.
- **Subsystem dead-branch pruning (`RenderSubsystemMask`)**: Non-audio sinks (`VideoOut`, `OscOut`, `DmxOut`, `MidiOut`, `CvOut`) and upstream modulators feeding only disabled sinks are skipped during offline audio-only renders.

### 1.4 Sequencer and Transport Timing

- **Double-precision phase accumulation**: `SequencerNode` and `tonalang::runtime::AudioRuntime` track transport position in `f64` samples and beats so long sessions and tempo changes do not accumulate floating-point drift.
- **Sample-accurate triggers**: Note-on, note-off, per-step parameter locks, and sub-block automation splits carry exact frame offsets within the current audio block.

## 2. Plugin Hosting and Export

- **Out-of-process sandboxing**: External VST3 (`tonband-plugin-host`, built on permissive `vst3 = "0.3"` COM bindings under `MIT OR Apache-2.0`), CLAP (`tonband-clap-host`, built directly on `clap-sys = "0.5"` under `MIT OR Apache-2.0`), and macOS AudioUnit (`tonband-au-host`) plugins execute in isolated child processes over binary shared-memory v2 rings and OS event pairs (`tonband-daemon-common`, `tonband::modules::plugin_host_common`), isolating plugin crashes and metadata scans (`--scan`) from the host audio thread.
- **In-process VST3 hosting**: `tonband::modules::vst3` additionally exposes opt-in in-process VST3 hosting (`--features vst3`, `vst3 = "0.3"`, `MIT OR Apache-2.0`).
- **First-party raw C-ABI plugin export**: `crates/tonarack` compiles as a shared library (`cdylib`) exporting both a raw `clap-sys` CLAP plugin (`clap_plugin.rs`, `TonaRackClapPlugin`) and an opt-in raw `vst3 = "0.3"` COM VST3 plugin (`vst3_plugin/`, `TonaRackVst3Plugin`, behind `tonarack/vst3-export`), sharing the same `tonband` DSP graph and JSON patch format as the standalone binary with zero external plugin-framework wrappers.

## 3. Bevy ECS Integration (`crates/tonarack`)

- **UI and canvas**: `crates/tonarack` renders the interactive patch canvas, module faceplates, rotary controls, level meters, minimap, and curved patch cables (with padded `Aabb` bounds to prevent frustum culling) on desktop (Vulkan/Metal/DX12) and in browsers (`wasm32-unknown-unknown` over WebGL2). Reusable declarative ECS widgets, signals, and direct inline numeric entry live in [`crates/vut`](../crates/vut/README.md) and [`crates/tonarack-vut`](../crates/tonarack-vut/README.md).
- **`PendingProcessor` handoff**: When the UI spawns or restores a module entity, it attaches a `PendingProcessor(Box<dyn GraphNode>)` component (`crates/tonarack/src/audio/graph.rs`). The graph sync system extracts that component and sends ownership to the audio thread via a lock-free `AudioCommand::SpawnNode` message so `GraphNode` processing stays off ECS threads.
- **MIDI delivery**: Nodes declaring a MIDI input port receive timestamped events in pooled per-port MIDI buffers; nodes without a dedicated MIDI port receive messages through `GraphNode::handle_message`.
- **Telemetry return path**: Oscilloscopes, spectrum analyzers, and peak/loudness meters read from lock-free SPSC ring buffers written by the audio thread without blocking DSP execution.

## 4. Real-Time Safety Invariants

- **Bounded command draining**: In real-time mode, the engine processes at most `MAX_COMMANDS_PER_BLOCK` (`256`, `crates/tonband/src/engine/commands/mod.rs`) control and IPC messages per callback so UI edit bursts cannot stall audio rendering.
- **CPU budget tracking and overload shedding**: `ProcessContext` tracks the callback deadline (`95%` of the nominal buffer period in `engine::rt_os`). Under overload (`context.budget_exceeded()`), polyphonic generators (`DrumMachineNode`, `SamplerNode`, `GranularNode`) cap or shed excess voices, and overrun recovery applies a 64-sample linear de-click fade (`apply_fade_out_64`).
- **Panic containment**: Real-time audio callbacks, `AudioThreadPool` workers, C-ABI FFI entrypoints (`tona-studio-native`), and background workers guard execution with `std::panic::catch_unwind`, emitting silence for the affected block instead of aborting the host process.
- **Denormal and non-finite guards**: Recursive filters, reverbs, delays, and dynamics stages flush subnormal state and clamp or zero non-finite samples so decay tails do not cause subnormal CPU spikes or propagate `NaN`.
