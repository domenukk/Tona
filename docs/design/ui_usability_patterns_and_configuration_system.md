# SOTA DAW UI, Usability Patterns & Comprehensive Configuration Architecture

## 1. Executive Summary & Design Paradigm

To surpass the usability benchmarks set by **Ableton Live 12**, **Bitwig Studio 5**, and **FL Studio 24**, Tona introduces an uncompromising, single-window, hardware-tactile user interface built on Flutter and powered by a pure Rust DSP engine. The interface marries the lightning-fast workflow of Ableton's session/arrangement duality with Bitwig's unified visual modulation and FL Studio's effortless melodic/step sequencing, augmented by real-time multiplayer co-presence and autonomous AI co-production.

```
+-------------------------------------------------------------------------------------------------------+
|  TOP CONTROL BAR (Transport, BPM, Key/Scale, Metronome, CPU/DSP Load, Global Mod, Collab Peers)      |
+------------------------------------+---------------------------------------------------+--------------+
| BROWSER & SOUND DISCOVERY          | MULTI-TRACK ARRANGEMENT TIMELINE / CLIP MATRIX    | MIXER STRIPS |
| - Tag-Driven Hierarchical Tree     | - Audio & MIDI Clip Lanes with Waveforms          | - 60fps LEDs |
| - Neural Similarity Search         | - Bézier Automation Lanes (Gain, Pan, Cutoff)     | - Faders     |
| - 1-Click Hot-Swap Audition        | - Multi-User Touch Halos & Peer Avatar Badges     | - Pan Pots   |
| - Splice / VST3 / Soundpacks       | - Interactive Playhead Scrub & Loop Brackets      | - Mute/Solo  |
+------------------------------------+---------------------------------------------------+--------------+
| STACKED DETAIL VIEW: DEVICE RACK + PIANO ROLL / CODE DRAWER + AI CO-PRODUCER DRAWER                   |
| [Device Rack: Analog Synth > Ladder Filter > Tape Delay > Space Reverb] [AI Co-Producer: Audition]    |
+-------------------------------------------------------------------------------------------------------+
| BOTTOM STATUS & INFO VIEW (Contextual Hover Docs, Parameter Values, Latency, Diagnostic Messages)    |
+-------------------------------------------------------------------------------------------------------+
```

---

## 2. Competitive Usability Patterns Breakdown

| Capability                  | Ableton Live 12                 | Bitwig Studio 5              | FL Studio 24                | **Tona (SOTA DAW)**                                         |
| --------------------------- | ------------------------------- | ---------------------------- | --------------------------- | ----------------------------------------------------------- |
| **View Architecture**       | Single-window + Stacked Details | Single-window + Modular Grid | Multi-window floating panes | **Unified Stacked Single-Window + Adaptive Mobile/Tablet**  |
| **Arrangement Mixer**       | Toggled in-place (`⌥⌘M`)        | Dedicated mix view / sidebar | Separate Mixer window       | **In-Place Arrangement Mixer + Detachable Console**         |
| **Modulation Feedback**     | Static parameter lines          | Circular glowing mod rings   | Automation clips only       | **Animated Dynamic Vector Mod Rings + MSEG Shapes**         |
| **MIDI / Piano Roll**       | Scale lock + Transformations    | Expression & Operators       | Ghost notes + Strum/Chop    | **All-in-One: Ghost Notes, Scale Fold, Strum/Chop & MPE**   |
| **Tactile Ergonomics**      | Linear vertical mouse drag      | Circular / Linear drag       | Vertical drag               | **High-Precision Vertical Velocity Drag + Shift Fine Step** |
| **Multiplayer Co-Presence** | None (Offline stems only)       | None                         | None                        | **Live Touch Halos, Slidie Telemetry, Comment Audio Pins**  |
| **AI Co-Production**        | None (Third-party plugins)      | None                         | Cloud AI tools (separate)   | **Integrated Real-Time Autonomous Agent with 1-Click A/B**  |
| **Code / AST Layer**        | Max for Live (Heavy Max UI)     | The Grid (Visual only)       | Python Scripting            | **Invisible Multi-File Tona + On-the-Fly AST Surgery**      |

---

## 3. Tactile Control & Ergonomic Interaction Rules

Every rotary knob, linear fader, toggle switch, and button adheres to precise physics-based input rules:

1. **Knob Drag Dynamics**:
   - **Vertical Drag**: Clicking and dragging up increases value; dragging down decreases value. Total travel distance for $0.0 \to 1.0$ is normalized to 150 logical pixels.
   - **Fine Adjustment (`Shift` Key / Slow Drag)**: Pressing `Shift` scales drag sensitivity by $0.1\times$ (1500 logical pixels for full range), allowing $0.01\text{ dB}$ or $0.1\text{ Hz}$ calibration.
   - **Modulation Range Assignment (`Alt` / `Option` Drag)**: Dragging with `Alt` held adjusts the bipolar/unipolar modulation depth ring around the knob.
   - **Double-Click Reset**: Double-clicking any control snaps it instantly to its factory default value (`PARAM_DEFAULT`).
   - **Text Direct Entry**: Right-click or `Ctrl+Click` opens an inline numeric text field accepting units (`1.2k`, `-6db`, `1/8t`, `45ms`).

2. **Knob Visual Anatomy (Bitwig-Style Mod Ring)**:
   - Outer Track: Muted dark ring background (`#202632`).
   - Value Arc: Primary accent arc (`#00E5FF` Cyan or `#7C4DFF` Purple).
   - Modulation Range Band: Translucent glowing arc (`#FF007F` Pink or `#00E676` Lime) showing active LFO/Envelope traversal in real time at 60fps.
   - Needle Indicator: 2px sharp radial vector pointer with subtle drop shadow.

3. **Status & Info View (Bottom Left Anchor)**:
   - Persistent contextual helper displaying:
     - **Control Name**: e.g., `Ladder Filter Cutoff Frequency`.
     - **Current Value**: e.g., `1,420.0 Hz` (MIDI Note: `F5 +12ct`).
     - **Tona Syntax**: e.g., `.lpf(cutoff: 1420.hz, q: 0.707)`.
     - **Documentation & Hotkey**: e.g., `Hold Shift for fine adjust, Alt for mod depth`.

---

## 4. Comprehensive 9-Tab Preferences & Configuration System

The DAW features a centralized, persistent preferences dialog accessible via `Ctrl+,` / `Cmd+,` or `Options > Preferences`:

```
+-------------------------------------------------------------------------------------------------+
|                                           PREFERENCES                                           |
+---------------------+---------------------------------------------------------------------------+
| [🖥️ Display & Input]| User Interface Scale: [  100% (Default)  ▼ ] (50% .. 200% HiDPI)          |
| [🎨 Theme & Colors] | Knob Drag Mode:       (●) Vertical Linear   (○) Circular   (○) Left/Right   |
| [🔊 Audio Engine]   | Touch & Pen Mode:     [X] Enable Multitouch Pinch-to-Zoom & Dual Faders   |
| [🎹 MIDI & Link]    | Double-Click Action:  (●) Reset to Default  (○) Enter Text Value          |
| [📁 File & Workspace| Use Tab Navigation:   [X] Move Focus Across Device Parameters             |
| [🧩 Plugins & Host] | Animation Framerate:  (●) 120 FPS ProMotion   (○) 60 FPS   (○) 30 FPS Power  |
| [⏺️ Record & Warp]  | Hardware Accel:       [X] Use Vulkan / Metal / Impeller Vector Engine     |
+---------------------+---------------------------------------------------------------------------+
```

### Detailed Tab Specifications:

1. **Display & Input**:
   - `ui_scale`: Float from `0.5` to `2.0` with instant vector font and widget scaling.
   - `knob_mode`: Enum `VerticalLinear`, `Circular`, `HorizontalLinear`.
   - `touch_gestures_enabled`: Multitouch support for simultaneous 10-finger mixer fader adjustments.
   - `fps_limit`: `30`, `60`, `120`, `Unlimited`.

2. **Theme & Colors**:
   - Built-in Themes:
     - `Nordic Obsidian` (Default: Ultra-deep graphite `#0B0E14`, cyan `#00E5FF`, violet `#7C4DFF`).
     - `Ableton Classic Light` (Clean grey `#D8D8D8`, amber `#FF764D`).
     - `Ableton Modern Dark` (Charcoal `#1E1E1E`, orange `#E58B3A`).
     - `Cyberpunk Synthwave` (Neon magenta `#FF007F`, cyan `#00F0FF`, deep violet `#12072B`).
     - `Studio Console Vintage` (Warm slate `#1A1D20`, brushed aluminum `#8E9A9E`).
   - Custom Palette Modifiers: Track color auto-assignment palette (16 pastel & neon hues), meter ballistics color stops (`-∞ to -18 dB`: Green, `-18 to -6 dB`: Yellow, `-6 to 0 dB`: Orange, `> 0 dB`: Clip Red).

3. **Audio Engine**:
   - `audio_driver`: Native backend selector (`ALSA`, `JACK`, `PipeWire`, `CoreAudio`, `ASIO`, `WebAudio Worklet`).
   - `sample_rate`: `44100 Hz`, `48000 Hz`, `88200 Hz`, `96000 Hz`, `192000 Hz`.
   - `buffer_size`: `64`, `128`, `256`, `512`, `1024`, `2048` frames.
   - Real-time Latency Calculation:
     $$\text{Input Latency} = \frac{\text{Buffer Size}}{\text{Sample Rate}} + \text{Driver Overhead}$$
     $$\text{Output Latency} = \frac{\text{Buffer Size}}{\text{Sample Rate}} + \text{DAC Overhead}$$
     $$\text{Round-Trip Latency} = \text{Input Latency} + \text{Output Latency}$$
   - Channel I/O Routing Matrix: Multi-channel input/output pairing checkboxes.
   - Engine Precision: 64-bit float summing bus with zero-clipping intermediate headroom.

4. **MIDI & Link**:
   - `ableton_link_enabled`: Peer-to-peer clock synchronization over UDP multicast.
   - Control Surfaces: Pre-mapped scripts for Ableton Push 2/3, Novation Launchkey, Akai APC40, Arturia KeyLab, MIDI Fighter 3D.
   - MIDI Ports: Per-port flags for `Track` (note input), `Sync` (MIDI Clock/MTC), `Remote` (CC parameter mapping), and `MPE` (MIDI Polyphonic Expression per-note pitch and pressure).

5. **File & Workspace**:
   - `workspace_root`: Directory for modular `.tona` projects.
   - `auto_save_interval`: 1 min, 5 min, 10 min, or Disabled.
   - `stem_export_format`: 24-bit PCM WAV, 32-bit Float WAV, FLAC, MP3 320kbps.
   - `project_bundle_format`: Single-file compressed container `.tona` (Zstd level 3).

6. **Plugins & Sandboxing**:
   - VST3 / CLAP Directory Search Paths.
   - Crash Isolation Sandbox: `OutOfProcess` (default) vs `InProcess` (low-latency direct).
   - Plugin Latency Compensation (PDC): Automated sample-accurate delay compensation across all routing branches.

7. **Record, Warp & Launch**:
   - `default_warp_mode`: `Beats`, `Tones`, `Texture`, `RePitch`, `Complex`, `ComplexPro`.
   - `metronome_sound`: `Woodblock`, `Click`, `Beep`, `Cowbell`.
   - `metronome_volume`: `-24 dB` to `0 dB`.
   - `launch_quantization`: `None`, `1/16`, `1/8`, `1/4`, `1 Bar`, `2 Bars`, `4 Bars`.

8. **Collaboration & Cloud**:
   - `peer_nickname`: Producer handle.
   - `peer_avatar_color`: Assigned RGB color for cursor/touch halo.
   - `collab_server_url`: WebSocket URL for session sync.
   - `e2e_encryption`: Optional AES-256-GCM session key for private multi-studio jamming.

9. **AI Co-Producer & Bootstrapping**:
   - `agent_endpoint`: Configurable OpenAI-compatible HTTP or gRPC LLM gateway URL.
   - `agent_model`: Dynamically populated at runtime by querying the active endpoint's model registry (`GET /v1/models` or `StudioBridgeRequest::ListAvailableModels`)—never hardcoded to static model strings.
   - `auto_audition_enabled`: Automatically render warm-pre-rolled 1-bar `Before / After` preview snippets routed to the local `CueMonitorStereo (Outputs 3/4)` bus on agent proposals.
   - `theory_strictness`: Scale adherence vs. chromatic/modal experimentation slider (`0% .. 100%`).

---

## 5. Keyboard Navigation & Shortcut System

Tona provides standard Ableton-compatible shortcuts with optional DAW / Vim power modes:

| Action                            | Shortcut (Mac) | Shortcut (Windows/Linux) | Description                                              |
| --------------------------------- | -------------- | ------------------------ | -------------------------------------------------------- |
| **Toggle Arrangement / Session**  | `Tab`          | `Tab`                    | Switch between Linear Timeline and Clip Launcher Matrix  |
| **Toggle Bottom Detail View**     | `⇧ Tab`        | `Shift + Tab`            | Switch between Piano Roll/Clip Editor and Device Rack    |
| **Toggle Dual-Stacked Detail**    | `⌥ ⌘ D`        | `Alt + Ctrl + D`         | Show Clip Editor AND Device Rack simultaneously          |
| **Toggle Mixer in Arrangement**   | `⌥ ⌘ M`        | `Alt + Ctrl + M`         | Slide-in arrangement mixer strip column                  |
| **Toggle Browser**                | `⌥ ⌘ B`        | `Alt + Ctrl + B`         | Show/hide sound browser and similarity finder            |
| **Toggle AI Co-Producer Drawer**  | `⌥ ⌘ P`        | `Alt + Ctrl + P`         | Open `@Agent` Co-Producer, Collab Chat & audition diffs  |
| **Toggle Code / AST Drawer**      | `⌥ ⌘ C`        | `Alt + Ctrl + C`         | Reveal underlying Tona multi-file editor                 |
| **Pop Out Secondary Window**      | `⌥ ⌘ W`        | `Alt + Ctrl + W`         | Detach active panel (Mixer/Visualizer/VST) to Monitor 2  |
| **Play / Pause Transport**        | `Space`        | `Space`                  | Start / stop audio playback from current playhead        |
| **Record Arm / Punch-In**         | `F9`           | `F9`                     | Trigger global recording                                 |
| **Capture Retroactive MIDI**      | `⇧ ⌘ C`        | `Shift + Ctrl + C`       | Commit last 5 minutes of unrecorded MIDI jamming to clip |
| **Split Clip at Playhead**        | `C` / `⌘ E`    | `C` / `Ctrl + E`         | Cut audio or MIDI clip at cursor or playhead position    |
| **Duplicate Selection**           | `⌘ D`          | `Ctrl + D`               | Duplicate selected clips, notes, or devices              |
| **Quantize Notes / Warp Markers** | `⌘ U`          | `Ctrl + U`               | Snap MIDI notes or warp markers to active grid/groove    |
| **Hardware MIDI Learn**           | `⌘ M`          | `Ctrl + M`               | Enter MIDI CC / Note learn overlay with soft takeover    |
| **Preferences Modal**             | `⌘ ,`          | `Ctrl + ,`               | Open comprehensive 9-tab configuration preferences modal |
