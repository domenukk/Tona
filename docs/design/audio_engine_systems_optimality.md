# Audio Engine Systems Architecture & Real-Time Optimality

**Status:** Shipped (Waves 1–6)
**Target Crates:** [`crates/tonband`](../../crates/tonband), [`crates/tonband-daemon-common`](../../crates/tonband-daemon-common), [`crates/tonband-clap-host`](../../crates/tonband-clap-host), [`crates/tonband-plugin-host`](../../crates/tonband-plugin-host), [`crates/tonband-au-host`](../../crates/tonband-au-host), [`crates/tona-studio-native`](../../crates/tona-studio-native)

---

## 1. Overview & Non-Negotiable Invariants

`crates/tonband` remains a `no_std` + `alloc`-compatible, pull-model, zero-allocation real-time DSP core (targeting native desktop, WebAssembly AudioWorklet, and ARM Cortex-M33/M4F microcontrollers) paired with desktop systems infrastructure that keeps all I/O, topology compilation, memory reclamation, and third-party plugin execution strictly isolated from the real-time audio callback.

1. **Zero Tokio / Zero Blocking Locks on RT:** The OS audio callback drives `AudioThreadState::process` directly with `RealTimeGuard` / `AuditAllocator` verification and off-RT garbage collection queues (`node_gc_queue`, `plan_gc_queue`, `delay_gc_queue`, `automation_gc_queue`).
2. **Unified `no_std` Core, Opt-In Native Systems:** Desktop OS drivers (`hw-alsa`, `hw-jack`, `realtime-cpal`), binary out-of-process plugin IPC, and shared-pool disk streaming sit cleanly behind `std` / platform feature gates without regressing `wasm32-unknown-unknown` or `thumbv7em`/`thumbv8m` bare-metal builds.

---

## 2. Lock-Free Primitives, MTDM Calibration, Export SRC & SIMD Conversions (Wave 1)

- **Wait-Free `TripleBuffer<T>` ([`triple_buffer.rs`](../../crates/tonband/src/triple_buffer.rs)):** Single packed `AtomicU8` (`DIRTY_BIT | index`) `swap(..., Ordering::AcqRel)` protocol (`no_std` + `alloc`, zero CAS loops) for tear-free latest-wins UI telemetry (`MeterTelemetrySnapshot`, `TransportSnapshot`, `ModulationTelemetrySnapshot`, `SessionRuntimeSnapshot`).
- **Pipeline Cycle Tracer ([`cycle_trace.rs`](../../crates/tonband/src/cycle_trace.rs)):** Env-gated (`TONBAND_CYCLE_TRACE`) + runtime-toggleable 1,024-slot ring of per-phase timestamps (`CallbackStart` through `CallbackEnd`), RAII `PluginWaitGuard`, and 4,096-sample overwrite-oldest `min`/`p50`/`p95`/`max` histograms (`const fn` zero-cost stubs on `no_std`).
- **13-Tone MTDM Round-Trip Latency Calibration ([`dsp/mtdm.rs`](../../crates/tonband/src/dsp/mtdm.rs)):** Pure `no_std` Multi-Tone Delay Measurement (`jack_delay` algorithm: 13 phase-locked tones, sub-sample accuracy over `65,536` frames, automatic polarity-inversion recovery, noise/attenuation immunity). Replaces single-sample impulse detection in `HardwarePingNode` and `ExternalHardwareFxNode`, with `ExternalHardwareFxNode::latency_samples_impl()` feeding graph PDC automatically.
- **Click-Free Zero-Alloc PDC Crossfading ([`dsp/delay.rs`](../../crates/tonband/src/dsp/delay.rs)):** `DelayLine::set_delay_crossfaded` crossfades over `128` samples across dual taps inside the pre-allocated power-of-two ring buffer when integer PDC latency changes dynamically.
- **Denormal Guard Unification ([`dsp/denormal.rs`](../../crates/tonband/src/dsp/denormal.rs), [`engine/rt_os.rs`](../../crates/tonband/src/engine/rt_os.rs)):** Deduplicated `ScopedAudioHotLoopGuard` onto `ScopedFlushDenormal` with `not(miri)` guards and hoisted a batch guard into `AudioThreadPool::worker_loop`.
- **Anti-Aliased SRC, Codecs & SIMD Conversions ([`resample/streaming_resampler.rs`](../../crates/tonband/src/resample/streaming_resampler.rs), [`io/wav_io.rs`](../../crates/tonband/src/io/wav_io.rs), [`io/ogg_io.rs`](../../crates/tonband/src/io/ogg_io.rs), [`dsp/simd/convert.rs`](../../crates/tonband/src/dsp/simd/convert.rs)):**
  - `StreamingLinearResampler` combines compile-time `.rodata` `SINC_TABLE` + Q32.32 phase accumulation with an O(1) circular ring, Kaiser-windowed downsampling cutoff scaling (`> 45 dB` alias rejection), and `latency_samples()`/`flush()`.
  - `WavWriter` avoids per-block `finalize()`/`seek()` and emits the standard 12-byte RIFF `fact` chunk for Float32; `AiffWriter` is wired into `OfflineRenderContext`; `OggWriter` writes compressed `flacenc` Ogg-FLAC across `1..=96_000` Hz and `1..=8` channels; `decode_wav_pcm` separates 32-bit int PCM from IEEE Float32 with symmetric integer scaling.
  - `dsp/simd/convert.rs` provides `no_std` SIMD stereo interleave/deinterleave and `i8`/`i16`/`i24`/`i32` ↔ `f32` kernels with overflow-safe `i32::MAX` clamping.

---

## 3. Off-RT Plan Compilation, Deadline-Bounded DAG Pool & Telemetry (Wave 2)

- **Compiled Topology Plans ([`plan_builder/`](../../crates/tonband/src/plan_builder/mod.rs)):** `CompiledTopologyPlan::verify()` statically verifies forward topological order on non-feedback edges, duplicate-node absence, same-layer write-slot non-aliasing, and valid PDC targets. `BackgroundPlanBuilder` coalesces rapid edits off-RT and hands off verified plans + pre-allocated `DelayLine`s (`>= 4096`-sample headroom) via atomic swap (`AudioCommand::ApplyCompiledPlan`), retiring displaced plans/delays/automation curves into off-RT GC queues.
- **Exhaustive IPC Commands ([`engine/commands/ipc.rs`](../../crates/tonband/src/engine/commands/ipc.rs)):** Handles `SetParam`, `BeginGesture`, `EndGesture`, `NoteOn`, `NoteOff`, `SetPlaying`, `SetTempo`, and `Flush` with zero RT allocations.
- **Deadline-Bounded DAG `AudioThreadPool` ([`engine/dag_pool/`](../../crates/tonband/src/engine/dag_pool/mod.rs)):** Replaces global layer barriers with atomic `remaining_deps` DAG ready-queue scheduling over fused chain macro-nodes, backed by 4 pre-allocated detachable `BatchSlot`s (`ParallelExecStatus::{Completed, TimedOut}`), calling-thread participation, `catch_unwind` panic isolation, fail-closed timeout silence, and `finish_pending()` late-worker retirement.
- **Consolidated Telemetry & Audible Playhead ([`telemetry.rs`](../../crates/tonband/src/telemetry.rs), [`engine/execution/buffers.rs`](../../crates/tonband/src/engine/execution/buffers.rs)):** Wires `AudioTelemetryAnalyzer` (LUFS, 64-bin FFT, peak/RMS + 1 s post-stop linear decay) and output-latency-compensated `audible_sample` into triple buffers, classifying `StatusUpdate` by `StatusDeliveryPriority::{BestEffort, Guaranteed}`.

---

## 4. Binary Out-of-Process Plugin Hosting & OS Crash Watchdog (Wave 3)

- **Single-Source Binary SHM Protocol ([`modules/plugin_host_common/`](../../crates/tonband/src/modules/plugin_host_common/protocol.rs)):** Unifies `SHM_STATE_RESERVED_SIZE = 4 MiB` across `audio_engine::shm` and `tonband-daemon-common`. Defines a typed 256-byte `#[repr(C)]` `PluginShmHeader` (atomic `latency_samples`, `tail_samples`, `state_dirty`, GUI fields, `ShmAtomicTransport`, 16-sample audio-rate modulation slots), planar audio slabs, and 4 lock-free SPSC rings (`param_in`, `param_echo`, `midi_in`, `midi_out`).
- **Dual Kernel `EventPair`s & Period-Scaled Timeouts ([`events.rs`](../../crates/tonband/src/modules/plugin_host_common/events.rs)):** Separate Unix `pipe`/`poll` (or Windows named auto-reset event) pairs isolate RT audio blocks from off-RT control RPCs, bounded by `min(100 ms, 2 × period)`.
- **Global OS `ProcessWatchdog` & Async Reaper ([`watchdog.rs`](../../crates/tonband/src/modules/plugin_host_common/watchdog.rs), [`transport.rs`](../../crates/tonband/src/modules/plugin_host_common/transport.rs)):** One singleton OS watcher (`pidfd_open`+`epoll` on Linux, `kqueue EVFILT_PROC|NOTE_EXIT` on macOS/FreeBSD, chunked `WaitForMultipleObjects` on Windows) flips `bypassed`/`crashed` atomics with zero RT syscalls; consecutive block timeouts isolate hung hosts; `reap_host_async` reaps hosts off-RT with a 5 s graceful shutdown before `kill()`.
- **Pre-Allocated Daemons & Isolated `--scan` ([`scanner.rs`](../../crates/tonband/src/modules/plugin_host_common/scanner.rs)):** `ClapNode`, `SandboxedVst3Node`, `AuNode`, and all three standalone binaries (`tonband-clap-host`, `tonband-plugin-host`, `tonband-au-host`) share `OutOfProcessPluginHost` / binary SHM v2 with pre-allocated audio/COM scratch, full MIDI in/out, `SaveState`/`LoadState`, and isolated `--scan --format <fmt>` metadata probing.

---

## 5. Seekable Disk Streaming, Freeze, Single-Pass Multi-Stem Bounce & Recording Timing (Wave 4)

- **Generation-Tagged O(1) Disk Streaming ([`spooling.rs`](../../crates/tonband/src/spooling.rs), [`io/stream_reader/`](../../crates/tonband/src/io/stream_reader/mod.rs)):** `QueuedStreamFrame { frame, generation, left, right }` over lock-free `rtrb` (consumer owned via `&mut self`, zero RT mutexes) with generation-bumped seeks and underrun deadline jumps (`from_frame + frames`), fed by a shared 2-thread `SharedDiskStreamPool` doing codec-free `pread` RIFF/WAVE decoding (PCM 8/16/24/32i, Float32, `WAVE_FORMAT_EXTENSIBLE`) and Symphonia `FormatReader::seek()` for compressed files.
- **Float32 Seeking `FrozenTrackNode` & Streaming `AudioClipNode` ([`modules/frozen_track.rs`](../../crates/tonband/src/modules/frozen_track.rs), [`modules/audio_clip/`](../../crates/tonband/src/modules/audio_clip/mod.rs)):** Full 32-bit float precision, native sample rate, transport-synced seeking, gain/automation application, and O(1)-RAM disk-backed clip playback.
- **Single-Pass Streaming Multi-Stem Bounce ([`offline_renderer/stems/`](../../crates/tonband/src/offline_renderer/stems/mod.rs)):** `render_streaming_to_wav` and `render_stems_single_pass` evaluate the graph once per block for all stems with optional pre-fader freeze (`apply_fader: false`), per-stem SRC + flush, limiter ceiling, and cancellation.
- **Recording Latency Compensation & Streaming Recorder ([`engine/input_capture/`](../../crates/tonband/src/engine/input_capture/timing.rs), [`modules/disk_writer.rs`](../../crates/tonband/src/modules/disk_writer.rs), [`modules/sampling_recorder.rs`](../../crates/tonband/src/modules/sampling_recorder.rs)):** `recording_segments_for_cycle` compensates `hw_out + hw_in` round-trip latency, discards unsettled startup capture frames, splits punch/loop boundaries sample-accurately within blocks, accumulates live `RecordingPeakStripes`, and streams multi-take WAVs on a background thread (`StreamingDiskRecorder`).

---

## 6. Unified `HwDriver`, Native Audio/MIDI I/O, MPE v1.1 & OS RT Promotion (Wave 5)

- **Unified Hardware Audio Stack ([`hw/`](../../crates/tonband/src/hw/mod.rs)):** Common `HwDriver` trait and `HwOptions` spanning format-negotiating `CpalHwDriver` (`F32`/`I32`/`I16`/`U16` via SIMD converters), native Linux `AlsaHwDriver` (`hw-alsa`, mmap+rw linked duplex, XRun recovery, clean thread join), native Unix `JackHwDriver` (`hw-jack`), and deterministic full-duplex `HeadlessHwDriver`.
- **Live Full-Duplex Input & Route Declick ([`realtime/mod.rs`](../../crates/tonband/src/realtime/mod.rs), [`realtime/realtime_context.rs`](../../crates/tonband/src/realtime/realtime_context.rs)):** Wires live hardware capture into `AudioThreadState::process` via lock-free ring + pre-allocated scratch and applies `AudioRouteManager`'s 64-sample $\cos^2$/$\sin^2$ route-change declick.
- **OS RT Primitives ([`engine/rt_os.rs`](../../crates/tonband/src/engine/rt_os.rs)):** Linux `SCHED_FIFO` + `mlockall`, macOS Mach `THREAD_TIME_CONSTRAINT_POLICY`, Windows MMCSS `"Pro Audio"` + RAII `WindowsTimerResolutionGuard` (`timeBeginPeriod(1)`).
- **Native MIDI Hub, Real HW MIDI Out & MPE v1.1 ([`hw/midi.rs`](../../crates/tonband/src/hw/midi.rs), [`events/mpe.rs`](../../crates/tonband/src/events/mpe.rs), [`io/external_worker.rs`](../../crates/tonband/src/io/external_worker.rs), [`modules/midi_output.rs`](../../crates/tonband/src/modules/midi_output.rs)):** `HardwareMidiIngress` maps microsecond timestamps to sample offsets; `ExternalIoWorker` transmits exact 1/2/3-byte MIDI + reassembled SysEx to `MidiOutputSink`; `MpeZoneState` + `MpeVoiceRouter` implement MPE v1.1 `RPN #6` zone stealing, `RPN #0` bend ranges, `0x90 vel=0` release, and pre-NoteOn reset triplets; `AudioThreadState` wires `MidiClockSync` and soft-takeover `MidiLearnState`.

---

## 7. Graph-Aware Solo, Modulation Runtime, `TempoMap`, Automation Modes & Session View (Wave 6)

- **Graph-Aware Solo-in-Place & Pre-Fader Tapping ([`track.rs`](../../crates/tonband/src/track.rs), [`routing/mod.rs`](../../crates/tonband/src/routing/mod.rs), [`crates/tona-studio-native/src/worker/audio_sync/mod.rs`](../../crates/tona-studio-native/src/worker/audio_sync/mod.rs)):** `compute_effective_track_audibility` preserves `solo_safe` buses, transitive upstream feeders, and folder hierarchies while emitting MIDI CC 123 on newly muted tracks. Pre-fader sends tap `pre_fader_node_id` directly (surviving $-\infty$ faders) with pre-resolved fader parameter indices; `MultiChannelOutputMatrix` routes master, cue-solo, stem, and surround outputs in `process_audio_blocks`.
- **Indexed `ModulationRuntime` ([`engine/modulation_runtime.rs`](../../crates/tonband/src/engine/modulation_runtime.rs), [`modulation/lfo.rs`](../../crates/tonband/src/modulation/lfo.rs)):** 16 LFOs, 16 MSEGs, 16 envelope followers, deterministic `fast_rands` S&H, MIDI expression, time-signature-aware `SyncSubdivision`, real base parameter caching, fast-path indexed writes, and triple-buffered arc telemetry.
- **Piecewise `TempoMap` & Automation Recording ([`graph/transport.rs`](../../crates/tonband/src/graph/transport.rs), [`data_model/automation.rs`](../../crates/tonband/src/data_model/automation.rs)):** Binary-search `TempoMap` with sample↔beat conversion, paired with lock-free `AutomationRecorder` implementing `Read`, `Touch`, `Latch`, and `Write` modes.
- **Session View Scene Control ([`modules/clip_launcher/session_scene.rs`](../../crates/tonband/src/modules/clip_launcher/session_scene.rs), [`scene_control.rs`](../../crates/tonband/src/modules/clip_launcher/scene_control.rs)):** 4-state `SceneSwitch::{Play, Stop, InheritPlay, Continue}`, longest-clip `queue_scene`/`cancel_queued_scene`, 256-byte allocation-free `ActiveSessionMidiTracker` Note-Off cleanup, `SessionCompletedClipPass` capture, and uncapped `TripleBuffer<SessionRuntimeSnapshot>`.
