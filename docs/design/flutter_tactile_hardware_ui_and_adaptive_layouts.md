# Flutter Tactile Hardware UI, Views & Adaptive Multi-Device Ergonomics

## 1. Overview & Aesthetic Vision

Tona Studio's user interface is engineered to feel like physical European studio hardware (Buchla, Elektron, teenage engineering, SSL) while offering the infinite flexibility and multiplayer canvas power of modern high-performance Flutter:

- **100% Custom Vector Rendering**: Every knob, fader, waveform, and modulation ring is rendered via high-performance `CustomPainter` vector graphics at 60/120 FPS with zero raster pixelation.
- **Unified Tri-View Paradigm**:
  1. **Arrangement View**: Ableton-grade linear timeline with multi-track lanes, audio clip waveforms, MIDI note overviews, and inline Bézier automation curves.
  2. **Session View**: Ableton-grade non-linear clip matrix with scene launch rows, follow actions, and quantized trigger pads.
  3. **Bottom Device & Mixer Rack**: Bitwig-style series device chains (Instrument -> Audio FX) with animated modulation arcs, Macro knobs, FL-grade Piano Roll, and full Mixer Console.
- **Effortless Multi-Device Responsiveness**:
  - **Desktop (macOS / Linux / Windows)**: Multi-window docking, dual-monitor detached mixer/arrangement, keyboard shortcuts (`Space`, `Tab`, `B`, `Z`, `Ctrl+D`), MIDI controller mapping (Push, Launchpad).
  - **Web (Browser)**: High-throughput WebAssembly + Canvas/WebGL rendering, zero-install instant room join via `#s=<hash>`.
  - **Mobile & Tablet**: Touch-first ergonomics, radial thumb dials, horizontal swipeable device chains, bottom sheet drawers, pinch-to-zoom timeline.

---

## 2. Tactile Vector Controls: The Custom Widget Suite

```
  Standard Bipolar Knob        Bitwig Modulation Ring        Collaborator Touch Halo
     ┌──────────────┐             ┌──────────────┐              ┌──────────────┐
     │    . ── .    │             │   .-''''-.   │              │   .-''''-.   │
     │  /   │    \  │             │  / ~~~~~~ \  │ ◄─ Mod Arc   │  /  840Hz \  │
     │ |    └───  | │             │ |  ( • )   | │              │ |  ( • )   | │
     │  \        /  │             │  \        /  │              │  \  Alice /  │ ◄─ Peer Pill
     │    ` ── '    │             │   `-....-'   │              │   `-....-'   │
     │   420.0 Hz   │             │   Sweep LFO  │              │   [#38BDF8]  │
     └──────────────┘             └──────────────┘              └──────────────┘
```

### 2.1 `TactileKnob` (`tona/lib/src/core/widgets/tactile_knob.dart`)

- **Angular Range**: 270° standard arc (from 135° to 405°).
- **Gestural Interaction**:
  - Vertical or radial touch/mouse drag.
  - **Shift-Drag**: 10x fine resolution (0.1% increments).
  - **Double-Tap / Alt-Click**: Instantly resets to factory default value.
- **Bitwig-Style Dynamic Modulation Arc**:
  - When modulated by an active LFO or envelope, paints a secondary animated neon-tinted arc overlay tracking the instantaneous audio-rate modulation depth.
- **Collaborator Active Halo**:
  - When touched by a remote peer (`RemoteSliderSlidieState`), paints a glowing outer circle with the peer's hex color and a hovering pill: `Alice: 1.2 kHz`.

### 2.2 `TactileFader` (`tona/lib/src/core/widgets/tactile_fader.dart`)

- High-resolution logarithmic dB scale fader ($-\infty\text{ dB}$ to $+6.0\text{ dB}$, with $0.0\text{ dB}$ unity detent mark).
- Dual-channel peak & RMS bar meters rendered directly adjacent to the fader cap.
- Multi-touch latching for group fader moves.

---

## 3. Arrangement View: Linear Multi-Track Timeline

```
ARRANGEMENT TIMELINE
BAR:        | 1           | 9 (Build)   | 17 (Drop)         | 25 (Break)        |
Tempo/Meter:| 128 BPM 4/4 |             |                   |                   |
Markers:    | [▶ Intro]   | [▶ Build]   | [▶ Drop]          | [▶ Outro]         |
────────────┼─────────────┼─────────────┼───────────────────┼───────────────────┤
[+] Track 1 │ ───Kick──── │ ─Kick-Roll─ │ █ █ █ █ █ █ █ █ █ │ ───────────────── │
Drums [M][S]│ ───Hats──── │ ─Snare-Swp─ │ █ █ █ █ █ █ █ █ █ │ ───────────────── │
────────────┼─────────────┼─────────────┼───────────────────┼───────────────────┤
[+] Track 2 │             │ ───Riser─── │ ═══Sub-Bass-Drop═ │ ════Sub-Groove═══ │
Bass  [M][S]│             │ ╱╱╱Cutoff╱╱ │ ═════════════════ │ ═════════════════ │
────────────┼─────────────┼─────────────┼───────────────────┼───────────────────┤
[+] Track 3 │ ░░░░░░░░░░░ │ ░░░░░░░░░░░ │ ♫ ♫ ♫ ♫ ♫ ♫ ♫ ♫ ♫ │ ░░░░░░░░░░░░░░░░░ │
Chords[M][S]│ ░░Chords░░░ │ ░░Chords░░░ │ ♫♫ Lead Stabs ♫♫♫ │ ░░Chords░░░░░░░░░ │
────────────┼─────────────┼─────────────┼───────────────────┼───────────────────┤
▼ Auto Lane │ ─────────── │ ╱╱╱╱╱╱╱╱╱╱╱ │ ═════════════════ │ ╲╲╲╲╲╲╲╲╲╲╲╲╲╲╲╲╲ │
Track 2 Cut │ 180 Hz      │ 180 -> 12k  │ 680 Hz            │ 680 -> 200 Hz     │
```

### 3.1 Features & Precision

1. **Multi-Track Lane Headers**:
   - Track Color Pill, Track Name, Track Type Icon (Audio, MIDI, Instrument, Drum).
   - `M` (Mute), `S` (Solo), `R` (Record Arm), `I/O` (Input/Output routing dropdown).
   - Miniature Track Volume Fader and Pan Knob.
   - Send Knobs: `A` (Reverb), `B` (Delay), `+` (Add Return).
2. **Audio Clips & Elastic Waveforms**:
   - Peak and RMS envelope waveforms rendered with sub-sample antialiasing.
   - Slip Editing (Alt+drag waveform inside clip boundaries).
   - Non-destructive Fade-In / Fade-Out curvature handles.
   - Clip Gain Handle ($-24\text{ dB}$ to $+12\text{ dB}$).
3. **MIDI Clips**:
   - High-density vector preview of MIDI note bars inside the clip rectangle.
   - Color-coded by velocity.
4. **Inline Automation Lanes**:
   - Unfold automation sub-lanes for any parameter across the track or insert devices.
   - Point-and-click breakpoint creation, linear and exponential Bézier curvature handles.
   - Multi-point selection, scaling, and inverted tilting.

---

## 4. Session View: Non-Linear Clip Launcher Grid

Ableton's beloved clip launching workflow, fully integrated into the collaborative canvas:

```
SESSION VIEW (CLIP MATRIX)
SCENES       │ TRACK 1 (Drums) │ TRACK 2 (Bass)  │ TRACK 3 (Chords)│ MASTER SCENE
─────────────┼─────────────────┼─────────────────┼─────────────────┼─────────────
Scene 1      │ [ ▶ 4-Bar Beat] │ [ ▶ Sub Ostin ] │ [ ▶ Pad Loop  ] │ [ ▶ INTRO ]
Scene 2      │ [ ▶ Snare Roll] │ [ ▶ 303 Riser ] │ [ ▶ Stabs     ] │ [ ▶ BUILD ]
Scene 3      │ [ ▶ Drop Kick ] │ [ ▶ Heavy Sub ] │ [ ▶ Wall Chords]│ [ ▶ DROP  ]
Scene 4      │ [ ■ Stop      ] │ [ ▶ Chill Bass] │ [ ▶ Rhodes Vibe]│ [ ▶ BREAK ]
─────────────┼─────────────────┼─────────────────┼─────────────────┼─────────────
Track Faders │ ────[||||]────  │ ────[||||]────  │ ────[||||]────  │ ───[||||||]───
Track Meters │  ███████ 0 dB   │  █████ -1.5 dB  │  ████ -3.0 dB   │  ███████ 0 dBTP
```

- **Quantized Launching**: Configurable launch quantization (`1 Bar`, `1/2`, `1/4`, `1/8`, `None`, `Legato`).
- **Follow Actions**: Automatic probabilistic clip jumping (`Play Next`, `Jump to Scene X`, `Repeat N times`, `Random`, `Stop`).
- **Scene Firing**: Single-click master scene launch triggers all horizontal clips in perfect sync.

---

## 5. Bottom Device Rack & Inspector

The Bottom Rack displays the active track's complete signal processing chain from left to right:

```
┌────────────────────────────────────────────────────────────────────────────────────────┐
│ TRACK 2 (Sub Bass) DEVICE CHAIN                                  [+ Add Device] [⚡ Mod]│
├────────────────────┬────────────────────┬────────────────────┬─────────────────────────┤
│ 1. [⏻] Synth       │ 2. [⏻] LadderFilter│ 3. [⏻] Compressor  │ 4. [⏻] Saturator        │
│ Waveform: #saw     │ Cutoff:   680.0 Hz │ Thresh:   -18.0 dB │ Mode:    #tube          │
│ Sub Level: 0.85    │ Resonance: 0.65    │ Ratio:     4.0 : 1 │ Drive:    2.4 dB        │
│ Glide:     35.0 ms │ Drive:     1.8x    │ Attack:     4.0 ms │ Warmth:   0.45          │
│ Unison:    2       │ Bass Comp: 1.0     │ Release:   65.0 ms │ Mix:      0.80          │
│ [Preset ▼] [Hot]   │ [Preset ▼] [Hot]   │ [Sidechain: Kick ▼]│ [Preset ▼] [Hot]        │
└────────────────────┴────────────────────┴────────────────────┴─────────────────────────┘
```

- **Device Power Switch (`[⏻]`)**: 1-click zero-latency DSP bypass.
- **Hot-Swap Button (`[Hot]`)**: Opens the 160-Module Preset Browser filtered specifically to the target device category.
- **Drag-to-Reorder**: Reorder devices in the chain with live audio wire rerouting.
- **Macro Controls**: 8 global macro knobs mapped to multiple device parameters with custom min/max bounds.

---

## 6. FL-Grade Piano Roll & Musical Transformers

```
PIANO ROLL (Track 3: Chords · Key: F Minor · Scale Locked)
D4 ───┬───────────────────────────────────────────────────────────
C4 ───┼──────────████████████──────────████████████───────────────
Bb3───┼────────────────────────────────────────────████████████───
Ab3───┼──────────████████████─────────────────────────────────────
G3 ───┼────────────────────────────────████████████───────────────
F3 ───┼████████████──────────████████████──────────████████████───
Eb3───┼───────────────────────────────────────────────────────────
      │ 1.1        1.2         1.3         1.4         2.1
──────┼───────────────────────────────────────────────────────────
Vel:  │ █ (0.95)   █ (0.80)    █ (0.90)    █ (0.85)    █ (1.0)
Chance│ 100%       100%        85%         100%        75%
```

- **Scale Highlighting & Scale Snapping**: All in-key notes highlighted; out-of-scale notes can be hidden or locked.
- **Ghost Notes**: Displays dim ghost note bars from other tracks (`Track 1 Kick`, `Track 4 Lead`) for effortless counterpoint and harmonic arrangement.
- **Slide Notes (FL Parity)**: Native slide note events that glide pitch smoothly to the target note without retriggering envelopes.
- **Chord Stamp Palette**: 1-tap stamp triads, 7ths, 9ths, 11ths, suspensions, and inversions.
- **Strum & Flam Engine**: Automatic micro-delay strumming with velocity ramp and humanization.
- **Switchable Note Properties Lane**: Velocity, Pan, Pitch Bend, Chance / Probability, Release Velocity, MPE Slide, MPE Pressure.

---

## 7. One Continuously Scaling Studio Shell (`AdaptiveStudioShell`)

See [`adaptive_multi_form_factor_ui_and_live_play_sync.md`](./adaptive_multi_form_factor_ui_and_live_play_sync.md) for the complete responsive specification. All viewports share **one unified `TonaStudioController` and `GlobalKey`-preserved workbench graph** with zero feature stripping:

```mermaid
graph TD
    Screen{"Viewport Width (`AdaptiveStudioShell`)"}
    Screen -->|"Expanded >= 1024 dp"| ExpandedDock["4-Zone Proportional Dock + Multi-Monitor `WindowStageManager`"]
    Screen -->|"Medium 600 - 1023 dp"| MediumSplit["2-Zone Split Stage + 10-Finger Multitouch Fader/Pad Arena"]
    Screen -->|"Compact < 600 dp"| CompactThumb["Full-Bleed Workbench Stage + Thumb Mode Bar + Bottom Sheet"]

    ExpandedDock --> E1["Left Browser (⌥⌘B) + Center Stage + In-Place Mixer (⌥⌘M)"]
    ExpandedDock --> E2["Bottom Dual-Stacked Clip + Device Rack (⇧Tab / ⌥⌘D) + Code Drawer (⌥⌘C)"]
    ExpandedDock --> E3["Detached OS/Web Windows (64-Ch Mixer, 60 FPS GPU Visuals, Remote VST GUI)"]

    MediumSplit --> T1["Top Stage: Arrangement Timeline / Session Matrix / 16-Preset GPU Visualizer"]
    MediumSplit --> T2["Bottom Stage: 10-Finger Mixer / Piano Roll / 16-Slice Chopper / Device Rack"]
    MediumSplit --> T3["Slide-Over Browser, Multi-File Code Drawer & Collab/@Agent Sheet"]

    CompactThumb --> M1["100% Workbench Parity Switched via Thumb Bar (Timeline, Pads, Edit, FX, Mix, AI)"]
    CompactThumb --> M2["Persistent 1-Track Thumb Fader & Macro Strip + Swipe-Up Code/Inspector Sheet"]
```

### 7.1 Desktop & Multi-Monitor Ergonomics (`>= 1024 dp`)

- Multi-Window staging (`WindowStageManager`, `⌥⌘W`): Pop out the 64-Channel Mixer Console, 16-Preset GPU Visualizer / Lissajous Bridge, or Piano Roll to a secondary 4K display.
- Configurable 5-profile Keyboard Engine (`Tona Pro`, `Ableton Live 12`, `FL Studio 24`, `Bitwig 5`, `Pro Tools`) with cursor-anchored 2D exponential zoom (`Alt+Scroll`, `G`/`H`, `1..5` zoom presets).

### 7.2 Tablet, Mobile & Web Ergonomics (`< 1024 dp`)

- Touch targets strictly $\ge 48 \times 48\text{ dp}$ in Compact/Medium tiers.
- True 10-finger pointer multiplexing (`Listener` pointer ID tracking) across mixer faders, 16-pad MPC drum matrix, and 2D XY Punch-In FX pads.
- Zero-drift hardware-clock audio lookahead (`AudioContext.currentTime` Web Worker on Web; native lock-free C-ABI on iOS/Android/Desktop) so resizing or rotating the screen never slows down or glitches audio playback.
