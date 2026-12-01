# Adaptive Multi-Form-Factor UI ("One Scaling DAW") & Synchronized Live Play Engine

**Status:** Canonical Specification (`Track Group AD` & `Track Group AE` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `tona/lib/src/features/studio/`, `tona/lib/src/features/sync/`, `crates/tonband/src/sync/`, `crates/tonalang/src/runtime/`
**Related Docs:** [`flutter_tactile_hardware_ui_and_adaptive_layouts.md`](./flutter_tactile_hardware_ui_and_adaptive_layouts.md), [`distributed_audio_sync_and_warm_preroll.md`](./distributed_audio_sync_and_warm_preroll.md), [`sota_ableton_collab_daw_master_design.md`](./sota_ableton_collab_daw_master_design.md)

---

## 1. Core Architectural Invariant: One DAW That Scales (Never Three Separate Apps)

A fatal flaw of legacy DAW ecosystems is splitting product lines into an incompatible "Mobile Sketchpad App," a "Browser Toy," and a "Desktop DAW." Even within a single codebase, naively branching `if (width < 600) return ToyPadView()` destroys feature parity and resets widget state on window resize.

**Tona Studio enforces a strict architectural law**:

> **There is only ONE DAW engine, ONE `TonaStudioController`, ONE `DockingWorkspaceState`, and ONE complete set of studio workbenches (`Timeline`, `Session Clips & 16-Pads`, `Piano Roll`, `Sampler & 16-Slice Chopper`, `Device Chain Rack`, `Mixer Console`, `16-Preset GPU Visualizer & Punch-In FX`, `Code Drawer`, `Collab & @Agent Hub`).**

Across **Compact (`< 600 dp`)**, **Medium (`600 – 1023 dp`)**, and **Expanded (`>= 1024 dp` + Multi-Monitor)** viewports, `AdaptiveStudioShell` continuously adapts **simultaneous pane count, control density, and pointer ergonomics** while preserving **100% of capabilities** and **zero audio playback interruption**.

```
+--------------------------------------------------------------------------------------------------------------------+
|                              ONE CONTINUOUSLY SCALING DAW (`AdaptiveStudioShell`)                                  |
+-----------------------------------+----------------------------------------+---------------------------------------+
| COMPACT TIER (< 600 dp · Phone)   | MEDIUM TIER (600 - 1023 dp · Tablet)   | EXPANDED TIER (>= 1024 dp · Desktop)  |
| - 1 Primary Workbench Stage       | - 2-Zone Proportional Split Stage      | - 4-Zone Proportional Docking Grid    |
|   switched via Thumb Mode Bar:    |   (Top: Timeline / Session / Visuals;  |   (Left Browser, Center Stage +       |
|   [Timeline|Pads|Edit|FX|Mix|AI]  |    Bottom: 10-Finger Mixer / Piano /   |    In-Place Mixer, Right Collab/AI,   |
| - Persistent Mini Transport +     |    Sampler Chop / Device Chain / Pads) |    Bottom Dual-Stacked Clip + Devices)|
|   1-Track Thumb Fader/Macro Strip | - 10-Finger Simultaneous Fader & Pad   | - Precision Mouse Drag (`Shift` 10x,  |
| - Swipe-Up Bottom Sheet Inspector |   Multiplexing (`Listener` pointer map)|   `Alt` Mod Depth, Cursor 2D Zoom)    |
|   & `⌥⌘C` Track Code Drawer       | - 2-Finger Pinch-to-Zoom & Slide-Over  | - Multi-Monitor Detached OS/Web       |
| - 100% Feature Parity (Record,    |   Browser / Code / Collab Drawers      |   Windows (`WindowStageManager`)      |
|   Chop, Warp, Piano Roll, Code)   |                                        |                                       |
+-----------------------------------+----------------------------------------+---------------------------------------+
```

---

## 2. Form-Factor Ergonomics & Progressive Disclosure

### 2.1 Compact Tier (`< 600 dp` — Mobile Phones & Narrow Split Windows)

On small screens, visual overload is prevented through **single-stage focus + thumb-zone anchoring**:

1. **Top Compact Transport & Telemetry Header (`44 dp`)**:
   - Play/Pause, Record Arm (`●`), Bar/Beat readout (`017.2`), BPM/Scale pill, Mini Stereo Peak/LUFS meter, and Collab Peer / Sync badge.
2. **Center Full-Bleed Active Workbench Stage**:
   - Renders the exact same `GlobalKey`-backed workbench widget selected in the bottom Thumb Mode Bar:
     - **`Timeline`**: Horizontal pinch-zoomable Arrangement with multi-take comping, Razor/Slip/Warp tool pill bar, and track selector ribbon.
     - **`Clips & Pads`**: Switchable between Session Clip Matrix and the $4 \times 4$ MPC Velocity/Note-Repeat Drum Pad deck + 2D XY Punch-In FX surface.
     - **`Edit` (`Piano Roll` / `Sampler Chop`)**: Full scale-locked Piano Roll (with ghost notes and velocity stalks) or 16-Slice Sampler Chopper.
     - **`Devices`**: Horizontal swipe carousel of the active track's Device Chain cards (`TactileRotaryKnob`s sized at `56x56 dp` with Bitwig modulation arcs).
     - **`Mixer`**: 4-channel bank-scrollable fader console with `Mute`, `Solo`, `Cue 🎧`, and Send knobs.
     - **`Collab & AI`**: Timeline comment feed, `@Agent` chat, 5 style mutation sliders, and 1-tap A/B Cue audition pills.
3. **Persistent Thumb Strip & Swipeable Bottom Sheet**:
   - Directly above the bottom navigation bar sits a 1-line **Active Track Thumb Strip** (Track Selector Pill + Master/Track Volume Slider + 2 Quick Macro Dials + `[Code ⌥⌘C]` button).
   - Swiping up on the Thumb Strip opens the modal **Bottom Sheet Code & Parameter Drawer** (`TonaCodeEditorPanel` + `InCodeValueTouchRibbon`).

### 2.2 Medium Tier (`600 – 1023 dp` — iPads, Android Tablets & Touch Laptops)

Tablets combine generous 2D canvas space with 10-finger direct manipulation:

1. **Dual-Pane Proportional Split (`Top Stage` + `Bottom Dock`)**:
   - **Top Pane (`40% – 65%` height)**: Arrangement Timeline, Session Clip Matrix, or 16-Preset GPU Visualizer.
   - **Bottom Pane (`35% – 60%` height)**: Simultaneously displays the 8/16-Channel Multitouch Mixer, Piano Roll, Sampler Chopper, or Device Chain Rack.
2. **True 10-Finger Multitouch Pointer Multiplexing**:
   - Standard single-pointer drag recognizers block when a second finger touches the glass.
   - Tona's `MultitouchFaderAndPadArena` uses raw `Listener` pointer ID tracking (`Map<int, ActivePointerBinding>`) so a producer (or two people sitting at one iPad) can move 8 mixer faders with 8 fingers simultaneously, or hold 3 Punch-In FX pads with the left hand while sweeping the 2D XY morph pad with the right hand.
3. **Two-Finger Pinch-to-Zoom & Two-Finger Pan**:
   - Horizontal two-finger pinch zooms the timeline or sample waveform centered at the midpoint between the two fingers; vertical two-finger spread scales track lane heights.

### 2.3 Expanded Tier (`>= 1024 dp` — Desktop Workstations & Multi-Monitor Rigs)

1. **Ableton 12 + Bitwig 5 4-Zone Single-Window Architecture**:
   - **Left Dock (`⌥⌘B`)**: Tag/search Browser (`160+ Modules`, `44 stdlib Instruments`, `6 Drum Kits`, `Samples`, `.vstem` cache) with 1-click spacebar preview.
   - **Center Stage (`Tab`)**: Arrangement Timeline or Session Clip Matrix with **In-Place Arrangement Mixer (`⌥⌘M`)** docked along the right column of the track lanes.
   - **Right Dock (`⌥⌘P`)**: Multi-User Collab Chat, Timeline Comment Thread Inspector, and `@Agent` Co-Producer with Style Mutation Sliders.
   - **Bottom Dual-Stacked Detail Dock (`Shift+Tab` / `⌥⌘D`)**: Simultaneously docks the **Clip Editor (Piano Roll / Sampler Chopper / Automation)** and the **Track Device Chain Rack**, plus the slide-out **Multi-File Code Drawer (`⌥⌘C`)** and bottom **1-Line Info View HUD (`?`)**.
2. **Detached Multi-Monitor Floating Windows (`WindowStageManager`, `⌥⌘W`)**:
   - Pop out the **64-Channel Studio Mixer Console**, **60 FPS GPU Visualizer & Lissajous/LUFS Mastering Bridge**, **Full-Screen Piano Roll / Sampler Studio**, or **Remote VST GUI Window** onto secondary/tertiary 4K displays.

---

## 3. Synchronized Multi-User Live Play & Optional Jamming Engine

Producers collaborating together need **two orthogonal synchronization capabilities**:

1. **Project State Sync (Always Active in a Shared Room)**: Edits to notes, clips, devices, comments, and touch halos sync in real time via `CollabSessionManager`.
2. **Live Play Transport Sync (User-Selectable per Peer)**: Collaborators can choose to lock their audio transport together for live jamming—or decouple their local playhead (`Cue Solo 🎧`) to work on a part privately in headphones while others keep jamming!

```mermaid
flowchart TD
    subgraph SyncSources["Clock & Phase Reference Sources"]
        LinkUDP["Local LAN: Ableton Link UDP Multicast (`224.0.0.1:20808`)"]
        WanWS["Global WAN: `TimingKeyframe` (150B) + `ClockSyncFilter` (Lowest-RTT Quartile)"]
    end

    subgraph RuntimeClock["Rust `AudioRuntime` Clock & Transport Core (`crates/tonalang/src/runtime/`)"]
        ModeSelect{"Peer `SyncParticipationMode`"}
        PLL["`AudioPllController` (PI Sub-Sample Rate Slew within ±0.05% / 0.86 cents)"]
        WarmJoin["`plan_quantized_peer_join` + `seek_to_beat_warm` (2-Stage Symbolic + Tail Pre-Roll)"]
        SecMorph["`AudioRuntime::morph_to_section` (Tempo-Aware Equal-Power Section Crossfade)"]
    end

    subgraph AudioBusses["Multi-Channel Output Bus Routing"]
        MasterOut["`MasterStereo (Outputs 1/2)`: Shared Live Jam Mix"]
        CueOut["`CueMonitorStereo (Outputs 3/4)`: Private Headphone Audition & Metronome"]
    end

    LinkUDP --> PLL
    WanWS --> PLL
    WanWS --> WarmJoin
    PLL --> ModeSelect
    WarmJoin --> ModeSelect
    ModeSelect -->|"`GlobalLockstep` or `QuantizedBarSync`"| SecMorph
    SecMorph --> MasterOut
    ModeSelect -->|"`FreeCueSolo (🎧)`"| CueOut
```

### 3.1 The Three Transport Participation Modes (`SyncParticipationMode`)

| Mode                                 | Playhead & Tempo Behavior                                                                                                                       | Scene / Section Launch Behavior                                                                              | Audio Output Routing                                   | Ideal Producer Use Case                                                                                                                    |
| :----------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------- | :----------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------- |
| **`GlobalLockstep`**                 | Play/Pause, BPM, and active Bar/Beat are locked across all peers in the room via `AudioPllController`.                                          | Launching a scene or seeking jumps all lockstep peers on the next quantized bar boundary.                    | `MasterStereo (Outputs 1/2)`                           | Live band jamming, co-arranging a drop together, or joint mixing/mastering.                                                                |
| **`QuantizedBarSync` (Link Mode)**   | Shared BPM and 4-beat quantum phase ($\phi \bmod Q$) stay locked via Ableton Link / WAN PLL, but each peer can loop different sections locally. | Triggering clips/scenes or `morph_to_section` snaps to the shared quantum downbeat locally.                  | `MasterStereo (Outputs 1/2)`                           | In-room electronic live sets with multiple laptops, tablets, and hardware synths.                                                          |
| **`FreeCueSolo` (`🎧 Private Cue`)** | Local playhead, seek, loop region, and track solos are **100% decoupled** from the room transport.                                              | Local edits still sync to the workspace AST, but playback position and `@Agent` A/B auditioning are private. | `CueMonitorStereo (Outputs 3/4)` (or local headphones) | Editing a vocal chop, designing a synth patch, or auditioning an `@Agent` diff while the rest of the band continues playing the main loop. |

### 3.2 Decentralized Ableton Link Protocol (`crates/tonband/src/sync/link.rs`)

- Speaks UDP multicast on `224.0.0.1:20808` (IPv4) / `[ff12::...]:20808` (IPv6) with automatic peer discovery (`Alive`, `Payload`, `Bye` packets).
- Computes continuous session beat and quantum phase for quantum $Q \in \{1, 2, 4, 8, 16\}$:
  $$\phi(t) = \left(\frac{(t_{\text{network}} - t_0) \cdot \text{BPM}}{60.0}\right) \bmod Q$$
- Feeds the phase residual $\Delta \phi = \phi_{\text{link}}(t) - \phi_{\text{engine}}(t)$ directly into `AudioRuntime`'s `AudioPllController` (`crates/tonalang/src/runtime/clock_sync.rs`), slewing the internal fractional sample increment by at most $\pm 0.05\%$ ($\le 0.86\text{ cents}$) so phase locks within `< 0.5 ms` with zero clicks or pitch artifacts.

### 3.3 WAN Quantized Downbeat Join & Bounded Warm Pre-Roll (`Track Group P` Integration)

When a mobile, web, or desktop collaborator joins an active session over Wi-Fi or cellular LTE (`25–350 ms` RTT):

1. The server sends a 150-byte `TimingKeyframe { master_beat, bpm, quantum, server_timestamp_us }`.
2. `ClockSyncFilter` estimates true one-way network latency over the lowest-RTT quartile of 8 ping/pong exchanges.
3. `AudioRuntime::plan_quantized_peer_join` selects the next quantized downbeat $B_{\text{join}}$ that leaves sufficient wall-clock headroom (scaled dynamically by `ewma_ms_per_beat_render` for mobile thermal/CPU safety).
4. During the wait window, `AudioRuntime::seek_to_beat_warm(B_join, tail_beats)` executes:
   - **Stage 1 (`0` DSP samples)**: Resets nodes in place, applies all prior automation endpoints, advances `DrumMachineNode` RNGs and `MpeChannelAllocator`, triggers sustained chords spanning across $B_{\text{join}}$, and resolves mid-clip `WarpMap` sample offsets.
   - **Stage 2 (`1..4` beats headless DSP)**: Pre-rolls FDN reverb tanks, delay lines, and `ComplexPro` 2048-sample STFT windows so when the wall clock reaches $B_{\text{join}}$, the client unmutes in exact bit-convergent lockstep!

---

## 4. Verification & Quality Gates

1. `test_adaptive_studio_shell_preserves_state_and_all_workbenches_across_390_820_1920_viewports`: Mount `TonaLiveStudioApp`, start playback, and resize dynamically across `390x844`, `820x1180`, and `1920x1080`; verify zero audio clock drift (`0.000 ms`), zero widget tree state loss, and verify every workbench (`Timeline`, `Clips/Pads`, `Piano Roll`, `Sampler Chop`, `Devices`, `Mixer`, `Visuals`, `Code Drawer`) is interactive at all three resolutions.
2. `test_10_finger_multitouch_fader_and_pad_arena_no_pointer_contention`: Inject 6 simultaneous pointer drag streams across 4 channel faders and 2 Punch-In FX pads; assert all 6 controls update independently on every frame.
3. `test_ableton_link_and_wan_pll_quantum_lock_with_cue_solo_isolation`: Run 3 peers in `GlobalLockstep` / `QuantizedBarSync` and switch Peer 3 into `FreeCueSolo`; verify Peers 1 & 2 stay phase-locked within `< 0.5 ms` across a `120 -> 132 BPM` tempo ramp while Peer 3 seeks privately to Bar 5 on `CueMonitorStereo (Outputs 3/4)` without disturbing Peers 1 & 2.
