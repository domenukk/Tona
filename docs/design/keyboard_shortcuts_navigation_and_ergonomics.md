# Keyboard Shortcuts, Cursor-Anchored 2D Zoom Physics, Sampler Scrubbing & Hardware MIDI Learn

**Status:** Canonical Specification (`Track Group AI` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `tona/lib/src/core/input/`, `crates/tonband/src/io/`, `crates/tonalang/src/runtime/`
**Related Docs:** [`ui_usability_patterns_and_configuration_system.md`](./ui_usability_patterns_and_configuration_system.md), [`sample_manipulation_warping_and_timeline_audio_clips.md`](./sample_manipulation_warping_and_timeline_audio_clips.md), [`modular_docking_window_system_and_layout_engine.md`](./modular_docking_window_system_and_layout_engine.md)

---

## 1. Executive Overview & Muscle-Memory Ergonomics

Professional producers work at the speed of thought using two-hand muscle memory: one hand on keyboard shortcuts/modifiers (`Tab`, `Space`, `C`, `S`, `⌘D`, `⌘E`, `⌘U`, `1..5`, `Shift`, `Alt`), the other on mouse/trackpad/touchscreen or a MIDI controller.

Tona provides a unified, zero-latency **Input, Keymap & Viewport Physics Engine**:

1. **5 Switchable Industry Keymap Profiles + Custom JSON Keymaps**: Instant 1-click switching between **Tona Pro (Default)**, **Ableton Live 12 Match**, **FL Studio 24 Match**, **Bitwig Studio 5 Match**, and **Pro Tools Match**, with full per-action custom rebinding and conflict detection.
2. **Mathematically Exact Cursor-Anchored 2D Exponential Zoom**: In the Arrangement Timeline, Piano Roll, and Sampler Waveform Editor, zooming via `Alt/Ctrl + Scroll`, pinch-to-zoom, `+`/`-`, or `G`/`H` keeps the exact musical beat or sample frame underneath the mouse cursor / pinch centroid 100% stationary on screen.
3. **5 Instant Zoom Memory Slots (`1..5`) & Micro-Sample Mipmap Scrubbing**: Jump in `< 1 ms` between a 64-bar full-song overview (`Mipmap Level 3, 1:4096`) and single-sample zero-crossing inspection (`Mipmap Level 0, 1:1`).
4. **Universal Hardware MIDI Learn (`⌘M`) with Soft-Takeover Pickup**: Click any knob, fader, pad, or Punch-In FX button and wiggle a hardware MIDI knob to bind it with zero parameter jump via `PickupCross` or `ValueScaling` takeover modes.

---

## 2. Cursor-Anchored 2D Exponential Zoom & Panning Physics (`viewport_zoom_controller.dart`)

A common defect in amateur timeline UIs is zooming relative to the left edge (`beat = 0`), which flings the transient or note the producer is inspecting off the right side of the screen.

### 2.1 Cursor-Invariant Horizontal Time Zoom Law

Let:

- $B_{\text{scroll}}$ be the musical beat (or sample frame $n_{\text{scroll}}$ in the Sampler) currently visible at the left edge ($x = 0$) of the viewport.
- $P_{\text{old}} \in [P_{\min}, P_{\max}]$ be the current horizontal scale in logical pixels per beat (`pixelsPerBeat` $\in [4.0, 4096.0]$, or `pixelsPerSample` $\in [0.0002, 32.0]$ in the Sampler).
- $x_c \in [0, W_{\text{viewport}}]$ be the pointer cursor X coordinate (or two-finger pinch midpoint).

The musical beat directly underneath the cursor before zooming is:
$$B_{\text{anchor}} = B_{\text{scroll, old}} + \frac{x_c}{P_{\text{old}}}$$

When a scroll wheel delta $\Delta_w$ or pinch scale factor $s$ is applied, the new scale is updated exponentially:
$$P_{\text{new}} = \text{clamp}\!\left(P_{\text{old}} \cdot 2^{\alpha \Delta_w},\; P_{\min},\; P_{\max}\right)$$
And the new scroll offset $B_{\text{scroll, new}}$ is solved so $B_{\text{anchor}}$ remains at the **exact same pixel coordinate $x_c$**:
$$B_{\text{scroll, new}} = \max\!\left(0.0,\; B_{\text{anchor}} - \frac{x_c}{P_{\text{new}}}\right) = \max\!\left(0.0,\; B_{\text{scroll, old}} + x_c \left(\frac{1}{P_{\text{old}}} - \frac{1}{P_{\text{new}}}\right)\right)$$

### 2.2 Vertical Track / Pitch / Waveform Gain Zoom

- **In Arrangement Timeline (`Shift + Alt + Scroll` or Vertical Header Drag)**: Scales track lane height $H_{\text{lane}} \in [28\text{ dp (Compact)} .. 320\text{ dp (Micro-Automation)}]$ anchored at the hovered track.
- **In Sampler & Audio Clip Waveform Editor (`Shift + Scroll` or `[dB Zoom]` Drag)**: Applies vertical waveform amplitude magnification $G_{\text{vis}} \in [1.0\times (0\text{ dB}) .. 32.0\times (+30\text{ dB})]$ so quiet room tails, breath noises, and zero-crossings are clearly visible for surgical Razor cuts without altering the audio clip's actual DSP gain!

### 2.3 5 Instant Zoom Memory Presets & `Zoom to Fit`

|        Zoom Slot         | Arrangement Timeline (`pixelsPerBeat`)                                           | Sampler / Clip Waveform Editor             |  Active `MipmapWaveformPyramid` Level  |
| :----------------------: | :------------------------------------------------------------------------------- | :----------------------------------------- | :------------------------------------: |
|     **`⌘0` (`Fit`)**     | Scales $P$ so selected clips (or full song) fill $95\%$ of $W_{\text{viewport}}$ | Fits full sample length (`0..N_samples`)   |     Auto (`Level 2` or `Level 3`)      |
|  **`Alt+1` (Overview)**  | `8 px/beat` (`32–64 Bars` visible)                                               | Full stem / loop overview                  |          `Level 3` (`1:4096`)          |
|  **`Alt+2` (Section)**   | `32 px/beat` (`8–16 Bars` phrase view)                                           | `4-Bar` breakbeat view                     |          `Level 2` (`1:256`)           |
|  **`Alt+3` (Bar/Beat)**  | `128 px/beat` (`2–4 Bars` standard edit)                                         | `1-Bar` slice & warp marker view           |           `Level 1` (`1:16`)           |
| **`Alt+4` (Transient)**  | `512 px/beat` (`1/16` & `1/64` transient alignment)                              | Individual drum hit / transient attack     |   `Level 1` (`1:16`) $\to$ `Level 0`   |
| **`Alt+5` (Sample 1:1)** | `4096 px/beat` (Sub-millisecond phase alignment)                                 | Single-cycle / zero-crossing sample points | `Level 0` (`1:1` Raw PCM + Sinc Curve) |

---

## 3. Complete Configurable Keymap Matrix (`keymap_controller.dart`)

All shortcuts are dispatched through `KeymapController` and are 100% user-rebindable in `Preferences -> Display & Input -> Keymap`:

| Action ID (`StudioAction`)        | Tona Pro / Ableton 12 | FL Studio 24 Match     | Pro Tools / Bitwig  | Description                                          |
| :-------------------------------- | :-------------------- | :--------------------- | :------------------ | :--------------------------------------------------- |
| `transport.play_pause`            | `Space`               | `Space`                | `Space`             | Start / stop playback from current locator           |
| `transport.continue_at_cursor`    | `Shift + Space`       | `Ctrl + Space`         | `Shift + Space`     | Resume playback from stopped playhead position       |
| `transport.record_arm_global`     | `F9`                  | `R`                    | `F12` / `3 (Num)`   | Toggle global arrangement/clip recording             |
| `transport.capture_retro_midi`    | `⇧ ⌘ C`               | `⇧ ⌘ M`                | `⇧ ⌘ C`             | **Capture MIDI** from 5-min rolling input buffer     |
| `transport.loop_toggle`           | `⌘ L` / `Ctrl+L`      | `L`                    | `⌘ L` / `Ctrl+L`    | Set loop braces to selection & toggle loop           |
| `view.switch_arrange_session`     | `Tab`                 | `F5` (Playlist) / `F6` | `Tab`               | Switch Center Stage between Arrangement & Session    |
| `view.switch_clip_device`         | `⇧ Tab`               | `F7` (Piano) / `F9`    | `⇧ Tab`             | Switch Bottom Detail between Clip Editor & Devices   |
| `view.toggle_dual_stacked_detail` | `⌥ ⌘ D`               | `Alt + F12`            | `⌥ ⌘ D`             | Show Clip Editor AND Device Rack simultaneously      |
| `view.toggle_in_place_mixer`      | `⌥ ⌘ M`               | `F9`                   | `=`                 | Toggle In-Place Arrangement Mixer strips             |
| `view.toggle_browser`             | `⌥ ⌘ B`               | `Alt + F8`             | `⌥ ⌘ B`             | Expand / collapse Left Browser & `stdlib` catalog    |
| `view.toggle_code_drawer`         | `⌥ ⌘ C`               | `⌥ ⌘ C`                | `⌥ ⌘ C`             | Slide open Multi-File Tona Code Drawer               |
| `view.toggle_coproducer_ai`       | `⌥ ⌘ P`               | `⌥ ⌘ P`                | `⌥ ⌘ P`             | Open `@Agent` Co-Producer & Collab Drawer            |
| `view.pop_out_floating_window`    | `⌥ ⌘ W`               | `F12`                  | `⌥ ⌘ W`             | Detach active panel to secondary monitor             |
| `view.toggle_automation_lanes`    | `A`                   | `A`                    | `A`                 | Unfold / fold multi-parameter Bézier automation      |
| `tool.pointer_select`             | `1` / `V`             | `P` (Draw) / `E`       | `F7`                | Standard selection & move tool                       |
| `tool.pencil_draw`                | `B` / `2`             | `B` (Paint)            | `F10`               | Draw MIDI notes, step hits, or freehand envelopes    |
| `tool.razor_split`                | `C` / `⌘ E`           | `C` (Slice)            | `B` (Separate)      | Split audio clip or MIDI note at cursor/playhead     |
| `tool.slip_content`               | `S` / `⌥ + Drag`      | `S` (Slip)             | `⌥ + Drag`          | Slip sample offset inside fixed clip boundaries      |
| `tool.warp_marker`                | `W` / `5`             | `M`                    | `W`                 | Insert / drag piecewise elastic `WarpMarker`         |
| `edit.duplicate_selection`        | `⌘ D` / `Ctrl+D`      | `⌘ B` / `Ctrl+B`       | `⌘ D` / `Ctrl+D`    | Duplicate clip, note range, or section contiguously  |
| `edit.consolidate_to_vstem`       | `⌘ J` / `Ctrl+J`      | `Ctrl + Alt + C`       | `⇧ ⌥ 3`             | Consolidate selected clips into 24-bit `.vstem`      |
| `edit.quantize_to_grid`           | `⌘ U` / `Ctrl+U`      | `⌘ Q` / `Ctrl+Q`       | `⌘ 0`               | Quantize notes or warp markers to active grid/groove |
| `edit.reverse_sample_clip`        | `R`                   | `Alt + Y`              | `R`                 | Non-destructively reverse selected audio clip/slice  |
| `grid.narrow_subdivision`         | `⌘ 1` / `Ctrl+1`      | `[`                    | `⌘ 1`               | Halve grid spacing (`1/4 -> 1/8 -> 1/16 -> 1/32`)    |
| `grid.widen_subdivision`          | `⌘ 2` / `Ctrl+2`      | `]`                    | `⌘ 2`               | Double grid spacing (`1/32 -> 1/16 -> 1/8 -> 1/4`)   |
| `grid.toggle_triplet`             | `⌘ 3` / `Ctrl+3`      | `Alt + 3`              | `⌘ 3`               | Toggle Triplet Grid (`1/8T, 1/16T, 1/32T`)           |
| `grid.toggle_magnetic_snap`       | `⌘ 4` / `Ctrl+4`      | `Backspace`            | `N`                 | Enable / disable magnetic grid snapping              |
| `zoom.in_out_cursor`              | `+` / `-` (`G`/`H`)   | `Ctrl + Scroll`        | `T` / `R` (`G`/`H`) | Cursor-anchored exponential horizontal zoom          |
| `midi.toggle_midi_learn`          | `⌘ M` / `Ctrl+M`      | `Ctrl + M`             | `⌘ M`               | Enter Hardware MIDI CC / Note Learn Overlay          |

_(Note: Single-letter tool/navigation hotkeys like `A`, `B`, `C`, `R`, `S`, `G`, `H` automatically yield when a text field or the `TonaCodeEditorPanel` has keyboard focus.)_

---

## 4. Universal Hardware MIDI Learn (`⌘M`) & Soft-Takeover State Machine

When a producer presses `⌘M` and maps a physical endless encoder or 100mm fader (`CC 0..127` on `Channel 1..16`) to a software parameter $p \in [0.0, 1.0]$, `crates/tonband/src/io/midi_learn.rs` prevents harsh parameter jumps when switching banks or loading presets via three selectable **Takeover Modes**:

1. **`Immediate` (Jump)**: Parameter immediately snaps to $v_{\text{hw}} = \text{CC} / 127.0$ (ideal for momentary buttons and drum pads).
2. **`PickupCross` (Pass-Through Latch — Default for Potentiometers/Faders)**:
   - Maintains `is_latched: bool` per binding (reset to `false` whenever the software parameter is changed by GUI mouse drag, preset load, or a remote collaborator!).
   - While `!is_latched`, incoming hardware values $v_{\text{hw}}(t)$ are ignored until two consecutive hardware readings cross the current software value $p_{\text{sw}}$:
     $$\big(v_{\text{hw}}(t-1) \le p_{\text{sw}} \le v_{\text{hw}}(t)\big) \;\lor\; \big(v_{\text{hw}}(t-1) \ge p_{\text{sw}} \ge v_{\text{hw}}(t)\big)$$
   - Meanwhile, the Flutter knob displays a ghost amber tick mark at $v_{\text{hw}}$ showing the producer which direction to turn the physical knob to pick up the parameter!
3. **`ValueScaling` (Proportional Convergence)**:
   - Smoothly scales $\Delta v_{\text{hw}}$ proportionally to the remaining distance to the rail ($1.0 - p_{\text{sw}}$ when moving up, $p_{\text{sw}}$ when moving down) so $v_{\text{hw}}$ and $p_{\text{sw}}$ converge smoothly at the extreme without a dead zone or sudden jump.

---

## 5. Verification & Quality Gates

1. `test_cursor_anchored_zoom_preserves_exact_beat_and_sample_under_pointer`: Across 100 random `(scrollBeat, pixelsPerBeat, cursorX, zoomDelta)` tuples in both Arrangement Timeline and Sampler Editor, assert `|beatAtPixel(cursorX)_before - beatAtPixel(cursorX)_after| < 1e-9`.
2. `test_single_key_shortcuts_yield_when_tona_code_editor_has_focus`: Focus `TonaCodeEditorPanel` and type `"let c = Saw { release: 100.ms }"`; assert typing `c`, `r`, `s`, `a`, `b` inserts characters into the code buffer and dispatches `0` DAW tool switches (`Razor`, `Reverse`, `Slip`, `Automation`, `Pencil`).
3. `test_midi_learn_pickup_cross_prevents_jump_and_relatches_on_remote_peer_edit`: Set software cutoff to `0.70` while hardware CC #74 starts at `0.10`; sweep CC `0.10 -> 0.65` and assert software stays at `0.70`; sweep `0.65 -> 0.72` and assert latch engages at `0.70`; apply a remote peer edit moving software cutoff to `0.30` and assert `is_latched` resets to `false`.
