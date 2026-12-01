# SOTA Collaborative DAW Master Architecture: Tona Studio

> **Superseded (2026-10-05):** the authoritative plan is now
> [`studio_concept.md`](./studio_concept.md) with the queue in [`TODO.md`](../../TODO.md).
> This document describes intent, not the current state; the 2026-10-05 audits in
> [`docs/audits/2026-10-05/`](../audits/2026-10-05/) show most of it is not wired up.

**Status:** Master Architectural Blueprint (`Tracks S – AM` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonband`, `crates/tonalang`, `crates/tona-video`, `crates/tonband-plugin-host`, `tona`, `src/tonalang`

---

## 1. Executive Vision & The New State-of-the-Art (SOTA)

For over two decades, digital audio workstations have been trapped in single-user desktop silos or compromised browser toys:

- **Ableton Live 12**: Gold standard for dual Session View (non-linear clip launching) and Arrangement View (linear timeline), stacked detail views (`Shift+Tab`), in-place arrangement mixer (`⌥⌘M`), Drum Racks, and `Complex Pro` warping—but completely lacks real-time multi-user collaboration, has no readable/composable code representation, offers no unified phone/tablet/browser studio, and has zero autonomous AI co-producer workflows.
- **Bitwig Studio 5**: Pioneer of unified modulation (any LFO/MSEG/Audio-Rate modulator can modulate any device parameter with live 60 FPS animated rings) and out-of-process crash-isolated plugin sandboxing—but has zero multiplayer co-presence, no web/mobile continuum, and no AST-backed workspace.
- **FL Studio 24**: Benchmark for Piano Roll speed (slide notes, ghost notes across tracks, chord stampers, strum/chop) and step sequencing—but suffers from detached multi-window clutter ("window soup"), cumbersome audio recording/comping, and zero collaborative sync.
- **Cloud Web DAWs (BandLab, Soundtrap)**: Provide basic multi-user projects, but rely on toy-grade DSP, high-latency audio threads, no true ZDF filters or phase-vocoder formant warping, no GPU compute visualizers, and no VST3/CLAP bridging.

**Tona Studio** establishes a unified, uncompromised State of the Art:

> **"One Continuously Scaling Hardware-Tactile DAW (Phone $\leftrightarrow$ Tablet $\leftrightarrow$ Browser $\leftrightarrow$ Multi-Monitor Desktop) + Ableton 12 / Bitwig 5 / FL 24 Workflow Speed + Real-Time Multiplayer Canvas (Live Touch Halos, Timeline Audio Comment Pins, Optional Synced Jamming) + Invisible Multi-File Tona AST Engine + Autonomous AI Co-Producer + 16-Preset GPU Audio-Reactive Visuals"**

```
┌──────────────────────────────────────────────────────────────────────────────────────────────────┐
│                                      TONA STUDIO (SOTA)                                        │
├─────────────────────────────┬─────────────────────────────────┬──────────────────────────────────┤
│      ABLETON LIVE 12 DNA    │         BITWIG STUDIO 5         │           FL STUDIO 24           │
│ - Dual Arrangement/Session  │ - Universal Modulator Matrix    │ - Fluid Piano Roll & Slide Notes │
│ - Stacked Detail + Mixer    │ - 60 FPS Animated Mod Rings     │ - Multi-Track Ghost Notes        │
│ - 128-Pad Drum Rack + Chokes│ - Out-of-Process Plugin Sandbox │ - Euclidean & Step Choppers      │
│ - 6-Mode Elastic Warping    │ - Parallel / Multiband Racks    │ - Instant Pattern Bootstrapping  │
├─────────────────────────────┴─────────────────────────────────┴──────────────────────────────────┤
│                             REVOLUTIONARY TONA SOTA CAPABILITIES                               │
│ ★ One Continuously Scaling DAW: Same engine & state across Phone (<600dp), Tablet, Web & Desktop │
│ ★ Real-Time Multiplayer Presence: 60Hz Touch Halos ("Slidies"), Multi-File Span-OT & Undo DAG    │
│ ★ Timeline & Device Comment Pins: Warm-pre-rolled 1-bar FLAC audio context snippets on every pin │
│ ★ Invisible Multi-File Tona SSOT: `main.tona` + `tracks/*.tona` + `<150µs` incremental hot-swap│
│ ★ Integrated Code Drawer (`⌥⌘C`): Zero-alloc tokens, `InCodeScrubberSpan`, `stdlib` autocomplete │
│ ★ First-Class `@Agent` Co-Producer: Participates in chat/comments with Cue-Bus A/B audition diffs│
│ ★ 3-Tier Remote VST3/CLAP Bridge: Live Opus/PCM stem + 60fps GUI stream, `.vstem` freeze, Rust FB│
│ ★ Sample-First Workflow: Live multi-take comping, 4-level RGB mipmap waveforms, adaptive grid    │
│ ★ Synced Live Play & Visuals: Ableton Link + PLL clock sync, 16 GPU WGSL scenes, Punch-In FX     │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
```

---

## 2. Competitive Architectural Benchmark Matrix

| Capability / Dimension                | Ableton Live 12 Suite | Bitwig Studio 5 Pro |      FL Studio 24      | Cloud Web DAWs |                       **Tona Studio (SOTA)**                       |
| :------------------------------------ | :-------------------: | :-----------------: | :--------------------: | :------------: | :----------------------------------------------------------------: |
| **Linear Arrangement & Comping**      |         ★★★★★         |        ★★★★☆        |         ★★★☆☆          |     ★★☆☆☆      |   **★★★★★ (Multi-Take Comping, 2ms Crossfades, Adaptive Grid)**    |
| **Session Clip Matrix & Morphing**    |         ★★★★★         |        ★★★★★        |         ★★☆☆☆          |     ★☆☆☆☆      |      **★★★★★ (Quantized Launch + Tempo-Aware Section Morph)**      |
| **Sample Manipulation & Warping**     |         ★★★★★         |        ★★★★☆        |         ★★★☆☆          |     ★★☆☆☆      |    **★★★★★ (6 Warp Modes, Spectral Onsets, 16-Slice Chopper)**     |
| **Universal Modulators & Racks**      |         ★★★☆☆         |        ★★★★★        |         ★★☆☆☆          |     ☆☆☆☆☆      |   **★★★★★ (Bitwig Mod Rings + 16 Macros + Parallel Splitters)**    |
| **Piano Roll & Harmonic Tools**       |         ★★★★☆         |        ★★★★☆        |         ★★★★★          |     ★★☆☆☆      |   **★★★★★ (Ghost Notes, Slide Glides, Scale Lock, Voice Lead)**    |
| **Real-Time Multiplayer Collab**      |         ☆☆☆☆☆         |        ☆☆☆☆☆        |         ☆☆☆☆☆          |     ★★★☆☆      |     **★★★★★ (60Hz Touch Halos, Span-OT, Timeline Audio Pins)**     |
| **Synchronized Live Jamming**         |   ★★★☆☆ (Link Only)   |  ★★★☆☆ (Link Only)  |         ★☆☆☆☆          |     ★☆☆☆☆      |  **★★★★★ (LAN Ableton Link + WAN Warm-Pre-Roll PLL + Cue Solo)**   |
| **Underlying Project Representation** |   Opaque XML/Binary   |    Opaque Binary    |     Opaque Binary      |   Cloud JSON   | **★★★★★ (Modular `main.tona` + `tracks/*.tona` + `.tona` Bundle)** |
| **Code Visibility & Live Coding**     |          N/A          |         N/A         |          N/A           |      N/A       |    **★★★★★ (100% Invisible by Default; `⌥⌘C` Scrubbable Code)**    |
| **Remote VST3/CLAP Collaboration**    |         ☆☆☆☆☆         |        ☆☆☆☆☆        |         ☆☆☆☆☆          |     ☆☆☆☆☆      | **★★★★★ (Live Stem + 60fps GUI Stream, `.vstem` Freeze, Rust FB)** |
| **GPU Visualizers & Stage I/O**       |         ★☆☆☆☆         |        ★☆☆☆☆        |         ★★☆☆☆          |     ☆☆☆☆☆      |    **★★★★★ (16 WGSL Compute Scenes + DMX512/OSC/CV/Multi-Out)**    |
| **One Scaling UI (Phone $\to$ 4K)**   |     Desktop Only      |   Desktop/Surface   | Desktop + Separate App |  Browser Only  |   **★★★★★ (Single Continuously Scaling Flutter + Rust Engine)**    |

---

## 3. High-Level Three-Tier Architecture

```mermaid
flowchart TB
    subgraph UI_Tier["Tier 3: One Continuously Scaling Flutter Studio (tona)"]
        AdaptiveShell["AdaptiveStudioShell (<600dp Compact | 600-1023dp Medium | >=1024dp 4-Zone Dock + Multi-Window)"]
        TimelineAndClips["Arrangement Timeline (RGB Mipmap Waveforms, Take Comping) & Session Clip Matrix"]
        DetailEditors["Stacked Detail Views: Piano Roll (Ghost/Slide), 16-Slice Sampler Chopper, Bézier Automation"]
        DeviceAndMixer["Series/Parallel Device Rack (TactileRotaryKnob + Mod Rings) & In-Place / 64-Ch Mixer"]
        CodeDrawer["Slide-Out Multi-File Tona Drawer (⌥⌘C: Zero-Alloc Tokens & InCodeScrubberSpan)"]
        LiveAndVis["Synced 16-Preset GPU Visualizer Viewport, 8-Pad + 2D XY Punch-In FX & Keymap/Prefs Modal"]
        CollabAndAgent["Peer Touch Halos, Timeline/Device Audio Comment Pins & @Agent Cue-Bus A/B Diffs"]
    end

    subgraph Bridge_Tier["Tier 2: Unified Zero-Copy / Low-Latency Transport Bridge"]
        NativeFFI["In-Process C-ABI FFI (`crates/tonalang/src/ffi.rs` -> `libtonalang.so`)"]
        CollabWS["RFC 6455 WebSocket + WebRTC Bridge (`/ws/session/:hash` + Opus/Tile Streams)"]
        WasmWorklet["Browser `wasm32` AudioWorklet + `SharedArrayBuffer` + OPFS Asset Cache"]
    end

    subgraph Rust_Tier["Tier 1: Pure-Rust Single Source of Truth (`crates/tonband`, `tonalang`, `tona-video`)"]
        subgraph Workspace_AST["Modular Tona Compiler & Lens Engine"]
            ModEval["Multi-File Module Evaluator (`evaluator/modules.rs`, `ModuleScopeSnapshot`)"]
            WorkLens["`TonaWorkspaceLens` (Cross-File `FileSpanRef` & Zero-Loss AST Text Surgery)"]
            StdlibCat["Embedded `stdlib` Catalog (44 Calibrated Instruments, 6 Drum Kits) & `AgentBootstrapper`"]
        end

        subgraph DSP_Core["Zero-Allocation SIMD Real-Time Audio & Warp Engine"]
            SubBlock["`SubBlockSlicer`, 160+ `GraphNode`s, True Implicit ZDF Filters & `DrumRackNode` (128 Pads)"]
            ModAndWarp["`ModulationMatrix` (60fps Arcs), 6-Mode `WarpNode` (`ComplexPro`) & `MipMappedSampleBuffer`"]
            TransAndSync["Sample-Accurate Transport (64-Sample De-Clicker, `seek_to_beat_warm`, Link UDP + `AudioPllController`)"]
            MultiIO["Multi-Channel Routing (Master 1/2, Cue Solo 3/4, Stems 5..20, 5.1/7.1, OSC/DMX/CV/SHM)"]
            VstBridge["Out-of-Process `SandboxedVst3Node`/`ClapNode` + 3-Tier Stem/`.vstem`/Fallback + GUI Streamer"]
        end

        subgraph GPU_And_Collab["GPU Video Pipeline & Multiplayer Collab Server"]
            TonaVideo["`crates/tona-video` (`gpu-compute` + `wgsl-tmpl` 16 Scenes, `VideoOutNode` 8-Stem Tap)"]
            SessionHub["`CollabSessionManager` (Multi-File Span-OT, Branching Undo DAG, Warm 1-Bar Comment Previews)"]
            AgentCore["`@Agent` Co-Producer (`md-tmpl` + `#[llm_tool]` + Dynamic Proxy Model Discovery)"]
        end
    end

    UI_Tier --> Bridge_Tier
    Bridge_Tier --> Rust_Tier
```

---

## 4. Core Architectural Pillars & Invariants

### 4.1 One DAW That Scales (Never Three Separate Apps)

Rather than maintaining stripped-down "mobile companion" or "web lite" apps, Tona runs **one unified state graph and widget library** across all viewports:

- **Phone (`< 600 dp`)**: Single focused stage with a thumb-zone mode bar (`Timeline`, `Clips/Pads`, `Edit [Piano/Sample]`, `Devices`, `Mixer`, `Visuals/FX`, `Collab/AI`), persistent mini-transport + thumb fader strip, and swipeable bottom-sheet inspectors. Every capability—including sample recording, transient chopping, warp marker dragging, piano roll editing, and the `⌥⌘C` code drawer—is 100% accessible.
- **Tablet (`600 – 1023 dp`)**: Dual-pane split stage (e.g., Arrangement/Session top + 10-finger multitouch Mixer, 16-Pad Drum Rack, or Piano Roll bottom) with two-finger pinch-to-zoom and slide-over Browser/Code/Collab drawers.
- **Desktop & Multi-Monitor (`>= 1024 dp`)**: 4-Zone proportional docking workspace (`Left Browser`, `Center Stage`, `Right AI/Collab/Inspector`, `Bottom Dual-Stacked Clip+Device Rack`) + In-Place Arrangement Mixer (`⌥⌘M`) + detached OS windows (`WindowStageManager`) for a 64-channel mixer console, 60 FPS Lissajous/Waterfall analyzer, or remote VST GUIs on secondary 4K monitors.

### 4.2 Sample-First Production & Exact Bar/Time Transport

1. **End-to-End Sample Workflow**: Record multi-channel audio (`Input 1..32` or `Resample Master`) into lock-free ring buffers with real-time 4-level RGB spectral mipmap waveform generation (`1:1`, `1:16`, `1:256`, `1:4096`), comp across loop takes with `4 ms` equal-power crossfades, cut with the Razor tool (`C` / `⌘E`), slip-edit content (`⌥+Drag`), shuffle clips (`⌘+Drag`), snap to the hierarchical adaptive/triplet/groove grid, warp with 6 algorithms (`Beats`, `Tones`, `Texture`, `RePitch`, `Complex`, `ComplexPro`), or 1-click **Slice to 128-Pad Drum Rack**.
2. **Mid-Clip Sample-Accurate Start/Stop/Seek**: Starting or seeking playback at any bar/beat $B$ evaluates the inverse piecewise warp map $n_{\text{source}}(B) = \text{offset\_frames} + \text{WarpMap}^{-1}(B - B_{\text{clip\_start}}) \cdot f_s$, primes the `ComplexPro` 2048-sample STFT window during `seek_to_beat_warm`, and applies a 64-sample $\cos^2/\sin^2$ de-click envelope so audio starts and stops at exact bar/beat boundaries with zero pops.

### 4.3 Invisible Multi-File Tona & Integrated Live Code Editor

- Every track is a clean module (`tracks/01_drums.tona`, `tracks/02_bass.tona`) imported into `main.tona` via `crates/tonalang/src/evaluator/modules.rs`.
- Everyday producers never have to open code; power users press `⌥⌘C` to slide open the Track Code Drawer featuring zero-allocation 12-category token highlighting, inline draggable `InCodeScrubberSpan` pills (`420.hz`, `-6.db`, `#complex_pro`), position-aware `stdlib` autocomplete, and bi-directional knob-to-span focus sync.

### 4.4 Synchronized Live Play, 16-Preset GPU Visuals, Multi-Channel Outs & Remote VST Bridge

- **Optional Multi-Machine Sync**: Local LAN jamming via **Ableton Link** UDP multicast (`224.0.0.1:20808`) and WAN jamming via `plan_quantized_peer_join` + `AudioPllController` (`±0.05%` sub-sample drift lock), with 1-click **Cue Solo (`🎧`)** routed to `Outputs 3/4` so any producer can privately audition edits or `@Agent` A/B diffs in headphones without affecting the live master mix (`Outputs 1/2` + `Stems 5..20`).
- **Synced 60 FPS Visuals & Stage I/O**: `VideoOutNode` and `crates/tona-video` render 16 composable WGSL GPU scenes driven by 8 stems, 64 Catmull-Rom FFT bins, and 256 stereo Lissajous points alongside lock-free `OscOutNode`, `DmxOutNode` (Art-Net DMX512), `MidiOutputNode`, and DC-coupled `CvOutNode`—automatically pruned at zero CPU cost when disabled via `RenderSubsystemMask`.
- **3-Tier Remote VST3/CLAP Bridge**: Collaborators without a commercial VST binary receive (1) a `< 15 ms` WebRTC Opus/Float32 sub-mix stem stream + 60 FPS offscreen VST GUI pixel/tile stream while actively tweaking, (2) an automatic lossless 24-bit FLAC `.vstem` freeze after `500 ms` of track inactivity for 0-CPU/0-bandwidth playback, or (3) a pure-Rust `stdlib` semantic fallback patch when offline + Tier 2 reflected vector `TactileRotaryKnob` rack.

---

## 5. Complete Design Document & Roadmap Matrix

All 19 companion design documents and 33 implementation track groups (`S` through `AZ` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md)) are organized below:

|  #  | Design Document                                                                                                                          | Primary Track Groups                                  | Core Architectural Scope                                                                                                   |
| :-: | :--------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------- |
|  1  | [`multi_file_modular_tonalang_workspace.md`](./multi_file_modular_tonalang_workspace.md)                                                 | **Tracks S, AS, AT** (`S.1–S.2`, `AS.1–AS.2`, `AT.2`) | `main.tona` + `tracks/*.tona` module imports (`evaluator/modules.rs`), `TonaWorkspaceLens`, pure AST clip/track derivation |
|  2  | [`invisible_code_and_integrated_tona_editor.md`](./invisible_code_and_integrated_tona_editor.md)                                         | **Tracks AG, AT** (`AG.1`, `AT.2`)                    | Invisible code default, `⌥⌘C` Track Code Drawer, `TonaSyntaxTextController`, `InCodeScrubberSpan`, per-track buffer edit   |
|  3  | [`realtime_collaboration_presence_comments_and_agent.md`](./realtime_collaboration_presence_comments_and_agent.md)                       | **Tracks T, U, V, AR**                                | 60Hz live touch halos ("slidies"), multi-file Span-OT, warm 1-bar audio comment pins, `@Agent` Cue-Bus A/B diffs           |
|  4  | [`agentic_tune_bootstrapping_and_evolution_workflows.md`](./agentic_tune_bootstrapping_and_evolution_workflows.md)                       | **Tracks AB, AY** (`AB.1`, `AY.1`)                    | `AgentBootstrapper` with `stdlib` presets, mix-lint/LUFS gate, 5 real-time style mutation sliders wired to Rust AST diffs  |
|  5  | [`dsp_modules_plugin_hosting_and_audio_engine.md`](./dsp_modules_plugin_hosting_and_audio_engine.md)                                     | **Tracks W, X**                                       | 160+ module catalog, 128-pad `DrumRackNode` with 16 choke groups, Bitwig `ModulationMatrix` & 60fps mod rings              |
|  6  | [`sample_manipulation_warping_and_timeline_audio_clips.md`](./sample_manipulation_warping_and_timeline_audio_clips.md)                   | **Tracks Y, AH, AS, AU** (`Y.1`, `AH.1–3`, `AU.2`)    | Multi-channel recording/comping, bridged 4-level RGB `MipmapWaveformPyramid`, razor/slip/shuffle, 6 warp modes             |
|  7  | [`flutter_tactile_hardware_ui_and_adaptive_layouts.md`](./flutter_tactile_hardware_ui_and_adaptive_layouts.md)                           | **Tracks Z, AQ, AR** (`Z.1–Z.2`, `AQ.1–AQ.5`)         | Matte dark palette, `TactileRotaryKnob`, `TactileLogFader`, 1:1 row-aligned Arrangement/Mixer, Hardware Device Cards       |
|  8  | [`adaptive_multi_form_factor_ui_and_live_play_sync.md`](./adaptive_multi_form_factor_ui_and_live_play_sync.md)                           | **Tracks AD, AE, AR** (`AD.1–AD.2`, `AE.1–AE.2`)      | One continuously scaling DAW (`<600dp`, `600–1023dp`, `>=1024dp`), Ableton Link UDP + WAN PLL sync + Cue Solo              |
|  9  | [`ui_usability_patterns_and_configuration_system.md`](./ui_usability_patterns_and_configuration_system.md)                               | **Tracks AA, AC, AX** (`AA.1`, `AC.1`, `AX.1`)        | 9-tab Preferences modal, dynamic proxy model discovery, 5 themes, persistent routing matrix & live test tone               |
| 10  | [`keyboard_shortcuts_navigation_and_ergonomics.md`](./keyboard_shortcuts_navigation_and_ergonomics.md)                                   | **Track AI** (`AI.1`)                                 | 5 DAW keymap profiles (Ableton/FL/Bitwig/ProTools/Tona), cursor-anchored 2D exponential zoom, MIDI Learn (`⌘M`)            |
| 11  | [`modular_docking_window_system_and_layout_engine.md`](./modular_docking_window_system_and_layout_engine.md)                             | **Track AJ** (`AJ.1`)                                 | 4-zone proportional docking splitters, 5 layout presets, multi-monitor `WindowStageManager`, drag-and-drop DSP cards       |
| 12  | [`remote_vst_streaming_and_hybrid_rendering_bridge.md`](./remote_vst_streaming_and_hybrid_rendering_bridge.md)                           | **Tracks AF, AW** (`AF.1–AF.3`, `AW.1`)               | Tier 1 WebRTC Opus/PCM stem stream + CC proxy, Tier 2 idle `.vstem` 24-bit FLAC freeze (RFC 6234 SHA-256), Tier 3 FB       |
| 13  | [`remote_vst_gui_rendering_and_pixel_streaming.md`](./remote_vst_gui_rendering_and_pixel_streaming.md)                                   | **Tracks AF.3, AW** (`gui_codec/`, `AW.1`)            | `no_std` YCoCg-R + 256-slot LRU cache + 2D motion + AV1-SCC palette + QOI/LOCO-I GUI stream bound to `RemoteHostSession`   |
| 14  | [`synced_visualizations_multichannel_outs_and_punchin_fx.md`](./synced_visualizations_multichannel_outs_and_punchin_fx.md)               | **Tracks AK, AV** (`AK.1–AK.4`, `AV.1`)               | Live `GpuVideoRenderer` RGBA frame bridge into Flutter stage, multi-channel outs (Master, Cue 3/4, 16 Stems, 5.1/7.1)      |
| 15  | [`advanced_producer_features_groove_automation_and_capture.md`](./advanced_producer_features_groove_automation_and_capture.md)           | **Track AL** (`AL.1–AL.6`)                            | Hardware Groove Pool & `.vgroove` extractor, Touch/Latch Bézier automation, 5-min Capture MIDI, 16-Macro Racks, 4-Stem ML  |
| 16  | [`session_management_and_import_export.md`](./session_management_and_import_export.md)                                                   | **Tracks AM, AX** (`AM.1–AM.3`, `AX.2`)               | Zstd `.tona` bundle archive, 2-pass ITU-R BS.1770 LUFS master & parallel stem bounce, `.mid` & Ableton `.als` UI/FFI       |
| 17  | [`os_platform_integrations_spatial_audio_and_web_workers.md`](./os_platform_integrations_spatial_audio_and_web_workers.md)               | **Tracks AN, AU, AX** (`AN.1–3`, `AU.1`, `AX.1–2`)    | Seekable `.tona` TOC mmap/OPFS, `AudioRouteManager` FFI, Binaural HRTF + Ambisonics + IMU, `wasm32` `AudioWorklet`         |
| 18  | [`jujutsu_version_control_project_forking_and_deep_link_sharing.md`](./jujutsu_version_control_project_forking_and_deep_link_sharing.md) | **Tracks AO, AT** (`AO.1–AO.3`, `AT.1`)               | Embedded `jj` (`TonaJjRepo`, `@` snapshots, `ChangeId`, `op_log`, live `JjMerge::Conflicted` Cue-Bus audition & resolve)   |
| 19  | [`offline_first_backends_user_roles_and_review_modes.md`](./offline_first_backends_user_roles_and_review_modes.md)                       | **Track AP** (`AP.1–AP.2`)                            | 100% Offline-First + 3 Backend Modes (`Offline`, `EmbeddedLanHost`, `CustomRemote`), Ed25519 RBAC & `@Agent` safety guard  |

---

## 6. Zero-Mock End-to-End Seam Closure & 4-Point Causal Verification (`Tracks AS – AZ`)

To guarantee that **zero UI components or FFI bridges rely on hardcoded templates, synthetic PRNG data, or disconnected local state**, Tracks **AS through AZ** in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md) enforce the following architectural and verification invariants across all 19 design documents:

1. **100% AST-Derived Timeline Clips, Automation Envelopes & Track Metadata (`Track Group AS`)**:
   - No fallback 3-clip templates (`Bar 1..3 Intro`, `Bar 3.5..4.5 Fill`, `Bar 5..9 Drop`), no fixed 4-point `[0.25, 0.78, 0.42, 0.88]` automation curves, and no pre-seeded fake comment pins or tempo nodes. All clips, envelopes, mixer strips, and tempo ramps derive from the parsed `.tona` AST and `TonaWorkspaceLens`.
2. **Live Algebraic `JjMerge::Conflicted` Serialization & Multi-File Buffer Unification (`Track Group AT`)**:
   - `MusicalConflictAuditionCard` is driven strictly by `StudioStateSnapshot.active_conflicts` from `TonaJjRepo`'s working-copy tree, auditioning `sides[0]` and `sides[1]` through `AudioRuntime` on `CueMonitorStereo (3/4)` and resolving via `TonaJjRepo::resolve_conflict`. Multi-file track tabs (`tracks/*.tona`) bind directly to `TonaWorkspace.track_sources`.
3. **Unified `wasm32` Rust `AudioWorklet` & Decoded `MipmapWaveformPyramid` (`Track Group AU`)**:
   - Browser audio runs `crates/tonband-wasm` (`AudioRuntime`) inside an `AudioWorkletProcessor` rather than a JS oscillator approximation, and sample waveforms stream real 4-level RGB spectral buckets from `MipmapWaveformPyramid` (`waveform_pyramid.rs`) with zero filename-hashed PRNG fallbacks.
4. **Live `GpuVideoRenderer` Textures, `RemoteHostSession` VST Streaming & OS `AudioRouteManager` (`Tracks AV, AW, AX, AY`)**:
   - `TonaVideoStageDeckPanel` displays RGBA frames rendered by `crates/tona-video::GpuVideoRenderer`; `RemoteVstPluginViewport` binds to `RemoteHostSession` with genuine RFC 6234 SHA-256 `.vstem` digests; `PreferencesModal` binds to `AudioRouteManager`, `BinauralHrtfDecoder`, and `.tona` V3 / `.als` / `.mid` FFI commands; and `AgentMutationPanel` previews and commits real Rust `AgentBootstrapper` AST mutations.
5. **Static Anti-Mock Gate (`scripts/check_no_studio_mocks.py`) & 4-Point Causal Proof (`Track Group AZ`)**:
   - Every subsystem test must prove: **(1) AST & `CompiledGraph` mutation**, **(2) non-zero `AudioRuntime` PCM $L_2$ delta**, **(3) disk reboot persistence (`studio_state.json`)**, and **(4) bit-exact `TonaJjRepo` `JjUndo` recovery**.
