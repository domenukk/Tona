# Synchronized 16-Preset GPU Visualizers (`tona-video`), Multi-Channel Outs, Punch-In FX & Non-Overloaded Web/Native Architecture

**Status:** Canonical Specification (`Track Group AK` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tona-video`, `crates/tonband/src/modules/video_out.rs`, `crates/tonband/src/io/external_worker.rs`, `crates/tonalang/src/runtime/live_control.rs`, `tona/lib/src/features/visualizers_and_collab/`
**Related Docs:** [`gpu_video_rendering_and_external_signals.md`](./gpu_video_rendering_and_external_signals.md), [`adaptive_multi_form_factor_ui_and_live_play_sync.md`](./adaptive_multi_form_factor_ui_and_live_play_sync.md), [`sota_ableton_collab_daw_master_design.md`](./sota_ableton_collab_daw_master_design.md)

---

## 1. Executive Summary & Architectural Integration

Tona already possesses a world-class GPU compute video and external signal infrastructure (`Track Group R` in `crates/tona-video` and `crates/tonband/src/modules/video_out.rs`):

- **16 Composable GPU Compute Scenes (`0..=15`)** written in `wgsl-tmpl` (`.tmpl.wgsl`) running at `75–520 FPS`:
  `0: #cyberpunk_default`, `1: #studio_analyzer`, `2: #minimal_scope`, `3: #kaleido_mandala`, `4: #neon_tunnel`, `5: #liquid_plasma`, `6: #retro_crt`, `7: #particle_nebula`, `8: #synthwave_canyon`, `9: #voronoi_cells`, `10: #attractor_rings`, `11: #event_horizon`, `12: #cyber_city_rain`, `13: #crystal_cavern`, `14: #solar_eclipse`, `15: #lotus_zen_garden`.
- **Zero-Allocation 8-Stem Audio-to-GPU Tap (`VideoOutNode`)**: Extracts `VisualFrameUniforms` (`21,856` bytes, 16-byte aligned `bytemuck::Pod`) with up to `MAX_VISUAL_STEMS = 8` stems (`rms`, `peak`, `0.70*fast_env + 0.30*slow_env`, `transient_flux`, `spectral_centroid`, 3-band energy, 64 Catmull-Rom log-spaced FFT bins with $+3.5\text{ dB/oct}$ pink-noise tilt, and 256-sample stereo Lissajous scope slices).
- **Lock-Free Stage & Hardware Signal Sinks (`ExternalIoWorker`)**: `OscOutNode`, `DmxOutNode` (Art-Net `0x5000` DMX512 lighting), `MidiOutputNode`, DC-coupled `ControlVoltageOutNode` (`1V/oct` Eurorack CV bypassing master DC blocker), and `ShmSinkNode`.
- **Dead-Branch Subsystem Pruning (`RenderSubsystemMask`)**: Automatically prunes 100% of `VideoOutNode`, external sinks, and their upstream analysis branches (`active_nodes[dense_id] = false`) when `VIDEO_OUT` / `EXTERNAL_SIGNAL_OUT` are disabled.

This specification defines how the Collaborative DAW surfaces these capabilities for **synchronized multi-user live play**, **multi-channel hardware output routing**, **momentary/latching Punch-In FX performance**, **non-overloaded UI scaling**, and **browser WebAssembly parity**.

```
+--------------------------------------------------------------------------------------------------------------------+
|                              UNIFIED LIVE VISUALS, MULTI-OUT & PERFORMANCE ENGINE                                  |
+-----------------------------------+----------------------------------------+---------------------------------------+
| 1. SYNCED 16-PRESET GPU VISUALS   | 2. MULTI-CHANNEL OUTPUT MATRIX         | 3. LIVE PUNCH-IN FX & MORPH DECK      |
| - `VideoOutNode` 8-stem tap       | - `Outputs 1/2`: Master Stereo PA      | - 10 Momentary / Latch `PunchInFxKind`|
| - 5 orthogonal composable stages  | - `Outputs 3/4`: Private Cue Solo (🎧) |   pads (`Stutter`, `TapeStop`, etc.)  |
|   (`scene`, `spectrum_mode`,      |   & `@Agent` A/B Audition Bus          | - 2D XY Spring-to-Center Morph Pad    |
|    `scope_mode`, `color_theme`,   | - `Outputs 5..20`: 8 Stereo / 16 Mono  | - Tempo-aware `morph_to_section`      |
|    `mirror_mode`) + 12 mod params |   External Stem & Analog Summing Outs  | - 1-Click `"Bake to Script"` AST      |
| - Beat-locked across peers via    | - `5.1 / 7.1` Surround Spatial Bed     |   automation capture                  |
|   Ableton Link / WAN PLL clock    | - Direct DC-Coupled CV + DMX512 + OSC  |                                       |
+-----------------------------------+----------------------------------------+---------------------------------------+
                                                        |
                                        +---------------+---------------+
                                        |                               |
                         [ PROGRESSIVE DISCLOSURE UI ]           [ BROWSER WASM / WEBGPU PARITY ]
                         - Zero visual overload                  - `wasm32` AudioWorklet + SharedArrayBuffer
                         - Collapsible trays & `RenderSubsystem` - COOP/COEP multi-threaded DSP
                           auto-pruning when hidden              - WebGPU / WebGL2 shader canvas
```

---

## 2. Synchronized Multi-Peer GPU Visualizations & Stage Lighting

### 2.1 Deterministic Local GPU Rendering + Compact Remote Stem Sync

When multiple collaborators jam together (locally via Ableton Link or globally via WAN Lockstep):

1. **Shared Musical Clock & AST**: Because all lockstep peers run the same `.tona` workspace and are phase-locked within `< 0.5 ms` via `AudioPllController`, each peer's local `VideoOutNode` produces synchronized `timing = [time_sec, beat_phase, bar_phase, bpm]` uniforms and local stem features (`stems[1..8]`).
2. **Compact Remote Stem Feature Overlay (`128 B/frame` for Streamed Tracks)**:
   - If Peer A is streaming a live microphone vocal or a Tier-1 remote VST stem, Peer A's `VideoOutNode` optionally broadcasts a compressed 128-byte `CompactStemVisualPacket` (`rms`, `peak`, `envelope`, `band_sub/mid/high`, 32 quantized FFT bins, 32 `i8` Lissajous points) at 60 FPS (`7.68 KB/s`).
3. **5 Orthogonal Composable Stage Selectors in UI & Tona**:
   - The Visualizer Toolbar lets performers mix and match any of the 5 orthogonal GPU stages live (writing surgically to `VideoOut { ... }` in `main.tona`):
     - **`scene` (`0..=15`)**: `#cyberpunk_default` .. `#lotus_zen_garden`.
     - **`spectrum_mode`**: `#preset_default`, `#off`, `#bars_bottom`, `#horizon_waterfall`, `#hud_meters`, `#polar_ring`.
     - **`scope_mode`**: `#preset_default`, `#off`, `#ribbon`, `#lissajous_xy`, `#octagon_portal`, `#orbital_ring`.
     - **`color_theme`**: `#preset_default`, `#cyberpunk`, `#outrun`, `#solar_gold`, `#acid_emerald`, `#bioluminescent`, `#infrared`, `#monochrome`.
     - **`mirror_mode`**: `#none`, `#horizontal`, `#vertical`, `#quad`.
4. **Stage DMX512 & OSC Synchronization**:
   - When `RenderSubsystemMask::EXTERNAL_SIGNAL_OUT` is enabled in Live Performance Mode, `DmxOutNode` (Art-Net UDP `0x5000`) and `OscOutNode` fire beat-locked lighting and VJ cues from the exact same audio-graph envelopes driving the GPU shaders.

---

## 3. Multi-Channel Hardware & Virtual Output Routing Matrix

Producers in studios and on live stages require more than a single stereo output. `crates/tonband/src/engine/routing.rs` and the Preferences `Audio Engine` I/O Matrix expose a full multi-bus output architecture:

| Output Bus / Target           |    Default Hardware Channels    | Signal Source & Role                                                                                                                                                                                                          |
| :---------------------------- | :-----------------------------: | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **`MasterStereo`**            |           `Out 1 / 2`           | Main studio monitors / FOH PA feed (passes through `MasterBusNode`, `SpectralBalancerNode`, `LoudnessNormalizerNode`, and `TruePeakMaximizerNode`).                                                                           |
| **`CueMonitorStereo` (`🎧`)** |           `Out 3 / 4`           | Independent headphone cue bus: receives pre-fader `Cue Solo` tracks, local metronome click, comment pin 1-bar previews, and `@Agent` `Before / After` audition diffs so live performers never leak auditions to the audience! |
| **`HardwareStemPair(1..8)`**  |       `Out 5/6 .. 19/20`        | Up to 8 stereo (16 mono) direct track/group stem outputs for external analog mixing consoles, outboard hardware compressors, or FOH live stem mixing.                                                                         |
| **`SurroundBed (5.1 / 7.1)`** |      `Out 1..6` or `1..8`       | Multi-channel spatial panning (`L, R, C, LFE, Ls, Rs, Lrs, Rrs`) with vector field monitor.                                                                                                                                   |
| **`DirectCvOut(1..8)`**       | DC-Coupled Audio Interface Outs | `ControlVoltageOutNode` (`1V/oct` pitch CV, bipolar LFO/envelope CV, and $+5\text{V}$ trigger gates), bypassing `MasterBusNode`'s DC-blocking highpass filter.                                                                |

---

## 4. Momentary Punch-In FX, 2D XY Morph Pad & Section Morphing

Live performance requires immediate, expressive transitions that never leave stuck parameter states when the performer releases their fingers:

1. **10 Momentary / Latching `PunchInFxKind` Pads (`crates/tonalang/src/runtime/live_control.rs`)**:
   - `Stutter16`, `Stutter32`, `TapeStop`, `SpinUp`, `DjFilterLp`, `DjFilterHp`, `SpaceWash`, `Freeze`, `BitCrush`, `RhythmicGate`, `SubDrop`.
   - **Momentary Hold (Default)**: Engaging a pad snapshots `locked_param_baselines` and modulates the target track or master bus; releasing the pad smoothly restores exact baseline parameters over a `2 ms – 50 ms` anti-click ramp.
   - **Latch Toggle (`Shift + Tap`)**: Holds the effect until tapped again or until the next bar downbeat.
2. **Assignable 2D XY Spring-to-Center Performance Pad**:
   - Coupled to either the active Punch-In FX (e.g., X = Filter Cutoff `20 Hz..20 kHz`, Y = Resonance $Q$) or the active `VideoOut` GPU shader (`bloom`, `kaleidoscope`, `aberration`, `zoom`).
   - Releasing the finger smoothly springs $(X, Y)$ back to center $(0, 0)$ over a configurable `100 ms` cosine curve.
3. **Tempo-Aware Live Section Morphing (`AudioRuntime::morph_to_section`)**:
   - Powered by `crates/tonalang/src/morph/mod.rs` (`MorphPlan`), performers can trigger a `1-Bar`, `2-Bar`, or `4-Bar` morph between any two song sections (even across differing section BPMs!), executing equal-power velocity crossfades for exclusive instruments, bar-line handovers for shared instruments, and continuous parameter glides.
4. **1-Click `"Bake to Script"` (`bake_punch_in_fx`)**:
   - When Record (`F9`) or `"Bake to Script"` is active, live Punch-In FX gestures are surgically written into the active section's `.tona` block via `TonaWorkspaceLens`.

---

## 5. How the UI Stays Clean, Fast & Never Visually Overloaded

Exposing 160+ DSP modules, 16 GPU visualizers, multi-channel routing, collaboration, and code in a single app without creating visual chaos relies on **four strict UI architecture rules**:

1. **Strict Context-Sensitive Progressive Disclosure**:
   - Track headers show only essential controls (`Name`, `Mute`, `Solo`, `Arm`, `Mini Meter`) until expanded or until the In-Place Mixer (`⌥⌘M`) is toggled.
   - Device Cards in the Bottom Rack show the 4–8 primary `TactileRotaryKnob`s by default; advanced modulation routing matrices or sidechain EQ curves unfold only when the card's `[▾ Expand]` pill is clicked.
2. **Automatic Subsystem Pruning Linked to UI Visibility (`RenderSubsystemMask`)**:
   - When the GPU Visualizer pane is collapsed or closed and no external hardware sinks are armed, `TonaStudioController` automatically sends `EngineCommand::SetSubsystemMask(RenderSubsystemMask::AUDIO_OUT | RenderSubsystemMask::UI_TELEMETRY)`, pruning `VideoOutNode` and GPU compute dispatches to **0% CPU/GPU overhead**.
3. **5 Dedicated Workspace Layout Presets (`DockingLayoutEngine`)**:
   - Rather than showing every panel at 10% size simultaneously, 1-click presets (`Arranger Focus`, `Mix & Master Focus`, `Sample & Chop Focus`, `Live Performance & Visuals Focus`, `Code & AST Focus`) open only the 2–3 zones relevant to the producer's current task.
4. **Detached Secondary Windows (`⌥⌘W`)**:
   - Power users with 2 or 3 monitors pop the **16-Preset GPU Visualizer** or **64-Channel Mixer Console** onto a dedicated display (`WindowStageManager`), leaving the main screen 100% focused on arrangement and editing.

---

## 6. 100% Browser & WebAssembly Parity

Tona runs natively in modern browsers with two complementary execution tiers already proven in the repository:

1. **Full Bevy/Rust `wasm32-unknown-unknown` Multithreaded Engine (`scripts/serve_wasm.py`)**:
   - Compiled with `+atomics,+bulk-memory,+mutable-globals,+simd128` and served with `Cross-Origin-Opener-Policy: same-origin` / `Cross-Origin-Embedder-Policy: require-corp` (`SharedArrayBuffer`), running the full Rust `tonband` and WebGL2/WebGPU shaders directly in the browser.
2. **Flutter Web Studio + Off-Main-Thread Lookahead Web Worker (`tona/web/tonband.js`)**:
   - Pre-allocates all percussion and reversed sample `AudioBuffer`s at init (`0` hot-path allocations), ticks a dedicated Web Worker every `20 ms` with a `160 ms` `AudioContext.currentTime` hardware-clock lookahead window (`0.000 ms` drift even if the browser UI thread stalls for `115 ms` during window resizing), and syncs with `tona-server` over `/ws/session/<hash>`.

---

## 7. Verification & Quality Gates

1. `test_visualizer_pane_visibility_toggles_render_subsystem_mask_and_prunes_video_out`: Open Visualizer pane -> assert `RenderSubsystemMask::VIDEO_OUT` is set and `VideoOutNode` emits `VisualFrameUniforms`; close Visualizer pane -> assert `VIDEO_OUT` clears and `VideoOutNode::process` executes `0` times.
2. `test_cue_monitor_bus_isolates_private_audition_from_master_stereo_out`: Trigger an `@Agent` A/B audition diff and enable `Cue Solo` on Track 2; assert audio appears on `CueMonitorStereo (Outputs 3/4)` while `MasterStereo (Outputs 1/2)` contains `0.0` leakage from the audition buffer.
3. `test_momentary_punch_in_fx_and_xy_pad_restore_exact_baselines_on_release`: Engage `PunchInFxKind::TapeStop` and drag XY pad to `(0.8, 0.9)`, then release; assert all modified node parameters return to their exact pre-punch baseline values (`delta < 1e-6`) with zero sample discontinuities.
