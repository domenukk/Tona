# Modular Docking Window System, Snapping Layout Engine & Multi-Monitor Workspace

**Status:** Canonical Specification (`Track Group AJ` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `tona/lib/src/features/studio/`, `tona/lib/src/features/arranger/`, `crates/tonband/src/engine/routing.rs`, `crates/tonalang/src/lens/arrangement_and_fx.rs`
**Related Docs:** [`adaptive_multi_form_factor_ui_and_live_play_sync.md`](./adaptive_multi_form_factor_ui_and_live_play_sync.md), [`keyboard_shortcuts_navigation_and_ergonomics.md`](./keyboard_shortcuts_navigation_and_ergonomics.md), [`sota_ableton_collab_daw_master_design.md`](./sota_ableton_collab_daw_master_design.md)

---

## 1. Executive Summary & Single-Window vs. Multi-Monitor Balance

Historically, DAWs have fallen into one of two layout traps:

- **Rigid Monolithic Lock (Early Ableton Live)**: Every editor is trapped in fixed slots; you cannot view the Piano Roll and the Device Chain simultaneously or dock the Code Editor next to the Arrangement Timeline.
- **Chaotic "Window Soup" (FL Studio)**: Dozens of overlapping floating sub-windows obscure the playlist, require constant manual z-order juggling, and break down completely on laptops or tablets.

**Tona Studio** solves both problems via a **4-Zone Magnetic Tile Docking Engine (`DockingLayoutEngine`)** paired with **On-Demand Multi-Monitor Detachable Stages (`WindowStageManager`, `⌥⌘W`)**:

1. **Zero-Overlap 4-Zone Tile Grid by Default**:
   - Inside the main studio window, panels live in four proportional, magnetic docking zones (`LeftZone`, `CenterStageZone`, `RightZone`, `BottomDetailZone`) separated by `6 dp` interactive splitters with double-click default resets and 1-click collapse chevrons.
2. **Ableton 12-Grade Dual-Stacked Bottom Detail (`Shift+Tab` / `⌥⌘D`)**:
   - `BottomDetailZone` can either tab-switch between the **Clip Editor** (`Piano Roll` / `Sampler 16-Slice Chopper` / `Audio Clip Waveform`) and the **Track Device Chain Rack** (`Shift+Tab`), OR split horizontally/vertically to display **both simultaneously (`⌥⌘D`)**.
3. **Drag-to-Snap Panel Headers & 5 Instant Workspace Presets**:
   - Every workbench panel (`Browser`, `Arrangement`, `Session Matrix`, `In-Place Mixer`, `Piano Roll`, `Sampler Chopper`, `Device Rack`, `Code Drawer`, `16-Preset GPU Visualizer`, `Collab & @Agent`) can be dragged by its header tab and snapped into any of the 4 zones—or recalled instantly via 5 task-focused Workspace Presets.
4. **Multi-Monitor Pop-Out Windows (`WindowStageManager`, `⌥⌘W`)**:
   - On multi-display desktop and web setups, any major surface (64-Channel Mixer Console, 60 FPS 16-Preset GPU Visualizer & Lissajous/LUFS Bridge, Full-Screen Piano Roll, or Remote VST GUI) can be popped out to a secondary 4K monitor while remaining 100% bound to the shared `TonaStudioController`.

```
+--------------------------------------------------------------------------------------------------------------------+
|                                   4-ZONE MAGNETIC DOCKING GRID (`DockingLayoutEngine`)                             |
+---------------------------+--------------------------------------------------------+-------------------------------+
| LEFT DOCK ZONE (`⌥⌘B`)    | CENTER STAGE ZONE (`Tab` Switch / Split)               | RIGHT DOCK ZONE (`⌥⌘P`)       |
| Width: 180..420 dp (240)  | Flex: Remaining Horizontal Space                       | Width: 280..520 dp (340)      |
| - 160+ Module Registry    | - Arrangement Timeline + RGB Mipmap Waveforms          | - `@Agent` Co-Producer &      |
| - 44 `stdlib` Instruments | - Session Clip Matrix + Scene Morph Launcher           |   5 Style Mutation Sliders    |
| - 6 Calibrated Drum Kits  | - In-Place Arrangement Track Mixer Column (`⌥⌘M`)      | - Multi-User Chat & Timeline  |
| - Sample Packs & `.vstem` | - Optional Split: 16-Preset GPU Visualizer Stage       |   Audio Comment Thread Feed   |
+---------------------------+--------------------------------------------------------+-------------------------------+
| BOTTOM DETAIL DOCK ZONE (`Shift+Tab` Focus | `⌥⌘D` Dual-Stack | `⌥⌘C` Slide-Out Multi-File Code Drawer)            |
| Height: 160..560 dp (280)                                                                                          |
| [ Pane A: Piano Roll / 16-Slice Sampler Chopper / Warp Editor ]  ||  [ Pane B: Track Device Chain + 16 Macro Rack ]|
+--------------------------------------------------------------------------------------------------------------------+
| PERSISTENT 1-LINE STATUS & INFO VIEW HUD (`?` Toggle: Hovered Knob Name, Value, Tona Syntax & Hotkey Hint)   |
+--------------------------------------------------------------------------------------------------------------------+
```

---

## 2. Strongly-Typed Docking State & Magnetic Snap Mechanics

### 2.1 `DockingWorkspaceState` Schema (`docking_layout_engine.dart`)

```dart
enum DockZoneId {
  leftBrowser,
  centerStage,
  rightInspectorCollab,
  bottomDetailPrimary,
  bottomDetailSecondary,
  detachedFloatingWindow,
}

enum StudioPanelId {
  moduleAndSampleBrowser,
  arrangementTimeline,
  sessionClipMatrix,
  inPlaceArrangementMixer,
  fullMixerConsole,
  pianoRollEditor,
  samplerChopAndWarpEditor,
  trackDeviceChainRack,
  tonaScriptCodeDrawer,
  gpuVisualizerAndPunchInDeck,
  collabChatAndCommentThreads,
  aiCoProducerAndBootstrap,
}
```

### 2.2 Clamped Proportional Splitters & Drag-to-Dock Drop Targets

1. **Clamped Splitter Physics**:
   - Dragging any zone divider updates its normalized ratio $r \in [r_{\min}, r_{\max}]$ while clamping minimum panel dimensions (`minWidth: 180 dp` for sidebars, `minHeight: 160 dp` for bottom detail, `minCenterWidth: 360 dp`) so layout overflow (`RenderFlex overflowed`) is mathematically impossible at any window size.
   - **Double-Click Splitter**: Resets the zone to its ergonomic default width/height (`240 dp` left, `340 dp` right, `280 dp` bottom).
2. **Magnetic Zone Drop Overlay**:
   - Dragging a panel's header tab displays translucent cyan magnetic dropzones (`Dock Left`, `Dock Center Split`, `Dock Bottom Left`, `Dock Bottom Right`, `Dock Right`, `Pop Out Floating ↗`).
   - Releasing the tab updates `DockingWorkspaceState` in place without unmounting `GlobalKey` state.

---

## 3. Drag-and-Drop Device Card Placement & Live AST Pipe Rewriting

In the **Track Device Chain Rack** (`trackDeviceChainRack`), every synthesizer, sampler, ZDF filter, dynamics processor, and hosted VST3/CLAP plugin is rendered as a modular hardware card:

```
┌────────────────────────┐     ┌────────────────────────┐     ┌────────────────────────┐
│ ≡ [⏻] 1. Synth         │     │ ≡ [⏻] 2. LadderFilter  │     │ ≡ [⏻] 3. PingPongDelay │
│  Wave: #saw  Sub: 0.85 │ ──► │  Cut: 680Hz  Res: 0.55 │ ──► │  Time: 3/16  Mix: 0.32 │
│  [Preset ▼]  [Hot ↻]   │     │  Drive: 1.8  #ladder24 │     │  FB: 0.48    [×]       │
└────────────────────────┘     └────────────────────────┘     └────────────────────────┘
```

1. **Drag-to-Reorder Signal Chain**:
   - Grabbing a card's drag handle (`≡`) and dragging it horizontally animates a gap between target cards.
   - Dropping `PingPongDelay` _before_ `LadderFilter` invokes `TonaWorkspaceLens::reorder_effect_in_chain(track_id, from_idx, to_idx)`:
     - Rewrites the pipe statement in `tracks/<track>.tona` from `sub_osc > sub_filter > delay > out` to `sub_osc > delay > sub_filter > out`.
     - Rewires the audio graph in `AudioRuntime` using a `2 ms` equal-power `WireCrossfadeRamp` (`Track O.2`), producing zero clicks even while notes are actively ringing!
2. **Drag-from-Browser Insertion & Hot-Swap (`[Hot ↻]`)**:
   - Dragging any of the 160+ modules or 44 `stdlib` presets from `LeftZone` onto the Device Rack splices the new module into the exact drop index (`insert_effect_into_chain`).
   - Clicking `[Hot ↻]` on an existing card filters the Left Browser to compatible modules/presets so a single click swaps the device in place while preserving matching parameters (`cutoff`, `resonance`, `mix`).

---

## 4. Multi-Monitor Detachable Floating Windows (`WindowStageManager`, `⌥⌘W`)

For multi-monitor studio workstations, `WindowStageManager` (`window_stage_manager.dart`) supports detaching any panel into an OS-level or browser secondary window:

1. **Native Desktop (`Linux / macOS / Windows`)**:
   - Spawns a secondary hardware-accelerated Flutter window stage bound to the same in-process Rust `TonaNativeStudioInstance` (`libtonalang.so` C-ABI handle).
2. **Browser / Web (`BroadcastChannel` + Shared `/ws/session/<hash>`)**:
   - Calls `window.open('/#s=<hash>&panel=mixerConsole', '_blank')` and synchronizes local playhead/selection state at 120 Hz over a zero-latency `BroadcastChannel('tona_studio_bus')`.
3. **Automatic Re-Dock on Close**:
   - Closing a popped-out window (`⌘W`) automatically returns the panel cleanly to its previous home `DockZoneId` in the main studio window.

---

## 5. The 5 Instant Workspace Layout Presets

| Preset (`⌘F1 .. ⌘F5`)        | `LeftZone`             | `CenterStageZone`                     | `RightZone`                | `BottomDetailZone`                         | Detached Secondary Windows                         |
| :--------------------------- | :--------------------- | :------------------------------------ | :------------------------- | :----------------------------------------- | :------------------------------------------------- |
| **`1. Arranger Focus`**      | Collapsed (`⌥⌘B`)      | Arrangement Timeline + In-Place Mixer | Collapsed                  | Dual-Stacked: Clip Editor + Device Rack    | None                                               |
| **`2. Mix & Master Focus`**  | Collapsed              | Compact Arrangement Overview          | Loudness / Phase Inspector | Full-Height 100mm Fader Mixer Console      | Optional 60 FPS GPU Scope / LUFS Bridge            |
| **`3. Sample & Chop Focus`** | Sample Pack Browser    | Arrangement Timeline (Take Comping)   | Clip & Warp Inspector      | Dual-Stacked: 16-Slice Chopper + Drum Rack | None                                               |
| **`4. Live Performance`**    | Collapsed              | Session Clip Matrix + Section Morph   | Sync & Link HUD            | 16-Pad MPC Deck + 10 Punch-In FX + 2D XY   | Full-Screen 16-Preset GPU Visualizer (`Monitor 2`) |
| **`5. Code & AST Focus`**    | Module & `stdlib` Docs | Arrangement / Session Stage           | `@Agent` Co-Producer       | 50% Split Multi-File `TonaCodeEditorPanel` | None                                               |

---

## 6. Verification & Quality Gates

1. `test_docking_layout_splitter_bounds_and_zero_flex_overflow`: Sweep all 4 zone splitters across extreme positions on `1024x768`, `1440x900`, and `3840x2160` canvases; assert clamping invariants hold and `0` Flutter layout overflow errors occur.
2. `test_drag_and_drop_device_card_reorders_tona_pipe_and_crossfades_cleanly`: Drag device card 3 (`delay`) before device card 2 (`filter`) on Track 2; assert `tracks/02_bass.tona` rewrites the `>` pipe order and `AudioRuntime` transitions with `< -75 dBFS` discontinuity.
3. `test_window_stage_manager_popout_and_auto_redock_on_close`: Detach `gpuVisualizerAndPunchInDeck` via `WindowStageManager::popOut`, verify state synchronization with `TonaStudioController`, close the secondary stage, and assert the panel re-docks into its prior zone with all settings intact.
