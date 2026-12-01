# Tona Live Studio: Direct-Manipulation Bi-Directional Code & Performance Environment

## 1. Executive Vision & Core Concept

Traditional music software forces a dichotomy:

- **Timeline DAWs** hide musical structure inside deeply nested modal windows, opaque binary project files, and mouse-heavy piano rolls that cannot be diffed, versioned, or reasoned about by humans or language models.
- **Live-Coding Text Editors** treat code as static ASCII text where changing a filter cutoff from `820.hz` to `1400.hz`, programming a 16-step percussion groove with micro-velocities, or punching in a live `.stutter(1/8)` effect requires typing characters and hoping not to introduce a syntax error mid-performance.

**Tona Live Studio** unifies both worlds through a novel architectural paradigm: **Bi-Directional AST Span Projection ("The Living Score")**.

Every musical gesture in the Flutter UI—dragging an inline frequency pill, painting velocity stems in the polyphonic piano roll, tapping a 16-step percussion or Euclidean groove pad, rearranging song sections, or punching in a momentary tape-stop—performs **deterministic byte-span surgery on the canonical Tona AST in Rust** while simultaneously dispatching **sample-accurate or beat-quantized parameter updates** to the Rust `AudioRuntime`. Conversely, every character typed in the code editor or patched by the AI Co-Producer Agent (`agy-bridge` + `md-tmpl` + `llm-tool`) immediately re-projects into the touch surfaces, piano roll, parameter scrubbers, and arrangement launcher at 60 fps.

Code is the **Single Source of Truth (SSOT)**. The UI is a zero-latency, touch-native physical projection of the AST.

---

## 2. Novel Interaction Architecture

### 2.1 Calm, Understated Studio Aesthetic & 60fps Engine Telemetry

- **Flat Divider Topology**: No nested card boxes, loud colored badges, or emoji clutter. The studio uses a high-contrast obsidian slate surface (`#0B0D10` / `#11151A`) separated by `1px` hairline dividers (`#1E242D`) and quiet tabular monospace typography.
- **Live Telemetry Backdrop & Header Ribbon**:
  - The transport header and subtle canvas backdrop render live 60fps DSP telemetry directly from the Rust `AudioRuntime`:
    - **Time-Domain Zero-Crossing Oscilloscope** (`scope_buffer`, 512 samples).
    - **256-Bin Log-Frequency FFT Spectrum & Crest Curve** (`spectrum_buffer`).
    - **Stereo Phase / Lissajous Goniometer** derived from stereo frame pairs.
    - **Beat / Bar Phase Ring** showing exact cycle position (`current_beat`, `current_bar`, `bpm`, quantized hot-reload countdown).

### 2.2 Bi-Directional Code Editor with Inline Touch Value Scrubbers

The code editor is powered directly by the Rust `tonalang` lexer, parser, semantic token engine (`get_semantic_tokens`), and span-projection engine (`studio_editor::inspect_script`):

1. **Rust-Driven Semantic Highlighting**: Every token (`Keyword`, `ModuleType`, `Property`, `Number`, `Unit`, `Symbol`, `Note`, `Glyph`, `ScaleName`, `Operator`, `Comment`) is colored deterministically from Rust span telemetry.
2. **Inline Touch Value Pills (Direct In-Code Manipulation)**:
   - Every numeric literal with a unit (`440.hz`, `-6.db`, `260.ms`, `120.bpm`, `0.75`, `4.bars`) and every `#symbol` enum (`#saw`, `#lpf`, `#hall`, `#phrygian`, `#16n`) is indexed by Rust with its enclosing AST context (`node_name`, `module_type`, `param_name`, physical `min`, `max`, `default`, `unit`, and `enum_options` from `tonalang::module_registry()`).
   - Touching and dragging vertically/horizontally on any value token in the code—or in the synchronized **Touch Parameter Ribbon**—smoothly scrubs the value along a perceptual curve (logarithmic for `hz`/`ms`, linear for `db`/ratios), surgically patches the exact byte range `[start_offset..end_offset]` in the Tona source, and calls `AudioRuntime::update_parameter_live` without recompiling the graph.
   - Tapping a `#symbol` token opens a radial/horizontal touch wheel of valid enum variants for that exact DSP module parameter or scale.
3. **Touch-First Autocomplete & Hover Inspector**:
   - Cursor movement queries `get_completions_at(source, offset)` and `get_hover_info(source, offset)` in Rust.
   - Completions appear in a touch-scrollable horizontal pill strip directly above the virtual keyboard / dock, categorized by `DspModule`, `Method`, `Parameter`, `Symbol`, `Scale`, and `Preset`, with one-tap insertion and parameter snippet expansion.

### 2.3 Context-Synchronized Musical Input Dock (Piano Roll & Percussion Matrix)

When the cursor rests inside—or the performer taps—any pattern expression (`.step("[...]")`, `.melody("[...]")`, `.play(...)`, or `let pat = [...]`), the bottom **Musical Input Dock** binds to that exact AST pattern span:

1. **Polyphonic Touch Piano Roll (Melodic & Chord Patterns)**:
   - Parses and projects Tona note tokens (`C4`, `F#3@0.9:2`, `<C4 E4 G4>`, glides `C3 -> C4`, rests `.`, ties `_`, and Elektron-style per-step parameter locks `C3(cutoff: 2400.hz, q: 4.0)`).
   - **Touch Gestures**:
     - Tap empty grid cell to insert note at quantized step & pitch (optionally constrained to the active `scale C #minor` AST declaration).
     - Drag right edge of a note bar to adjust gate duration (`:2`, `:0.5`).
     - Drag vertical stem in the lower velocity lane to adjust per-note velocity (`@0.10`–`@1.00`).
     - Toggle **Glide Link (`->`)** between adjacent notes.
     - Tap a note's **P-Lock Badge** to add/scrub per-step parameter locks (`cutoff`, `q`, `pan`, `pitch`) serialized directly back into `C3@0.85:1(cutoff: 1800.hz)`.
2. **16/32-Step Percussion, Velocity & Euclidean Sequencer**:
   - Projects drum/groove patterns (`x` normal hit, `X` accented hit, `o` open/secondary hit, `g` ghost note, `.` rest, `[xx]` ratchet subdivision, and `euclid(hits, steps, rot)`).
   - Single tap cycles hit state (`.` -> `x` -> `X` -> `g` -> `[xx]`); vertical drag on any step pad adjusts its velocity stem and updates the companion `.velocities([...])` chain or inline `@vel` modifier in the script.
   - Built-in **Euclidean Generator Controls** (`hits`, `steps`, `rotation`) that either emit `euclid(5, 16, 2)` or expand into explicit step glyphs.

### 2.4 Live Performance Deck: Quantized Section Jumping, Arrangement & Punch-In FX

Designed for zero-stop live performance:

1. **Section Launcher & Arrangement Timeline**:
   - Extracts all `section #name(N.bars) { ... }` blocks and `arrange [ #intro, #drop * 2, ... ]` entries from the AST.
   - Performers can tap any section pad (`#intro`, `#verse`, `#drop`, `#outro`) to set or clear `focus: #section_name` at the next bar boundary (`hot_reload_quantized`), reorder arrangement slots via drag-and-drop, or duplicate/change bar multipliers (`* 2`, `* 4`).
2. **Live Punch-In FX & Bus Performance Strip**:
   - Provides tactile momentary (hold-to-engage, release-to-revert) and latched (tap-to-toggle) performance pads for all Tona performance transforms:
     - `.stutter(1/8)` / `.stutter(1/16)`
     - `.tape_stop(1.bars)`
     - `.spin_down(2.bars)`
     - `.freeze(true)`
     - `.sub_drop(1.bars)`
     - `.telephone(0.8)`
     - `.acid_squelch(0.75)`
     - Per-stem `.mute()` and `.solo()` switches.
   - Engaging a Punch-In FX pad both applies the live DSP effect immediately in `AudioRuntime` AND reflects the active performance chain in the Tona AST so collaborative peers see and hear the exact same state.

### 2.5 Full Instrument, Preset & DSP Module Library

- Queries `tonalang::module_registry()` (all 139 DSP modules across `Oscillators & Sources`, `Drums & Percussion`, `Filters`, `Amplifiers & Envelopes`, `Modulators`, `Time & Space Effects`, `Distortion & Dynamics`, `Pitch & Spectral`, `Mixing & Routing`, `Utilities & Math`, and `Live Performance`) and `tonalang::completion::get_presets()`.
- Filterable by category and search query, showing every parameter's physical unit, range, default value, and a one-tap **"Insert Node"** or **"Chain FX to Selected Stem"** action that writes idiomatic, formatted Tona directly into the current section or graph.

---

## 3. AI Co-Producer Agent (`agy-bridge` + `md-tmpl` + `llm-tool`)

The integrated AI Co-Producer lives in a collapsible side drawer and operates on the live session without mocks:

1. **Typed Prompt Engineering with `md-tmpl`**:
   - All system prompts and tool descriptions reside in `prompts/` as `.tmpl.md` files compiled into Rust via `md_tmpl::include_template!`:
     - `prompts/agent_system.tmpl.md`: Uses typed frontmatter (`types:` for `StudioMode` enum `[live_performance, composition, mix_doctor, sound_design]` and `params:` for `mode`, `bpm`, `active_section`, `node_count`, `diagnostic_summary`).
     - `prompts/tools/*.tmpl.md`: Ultra-concise caveman-style descriptions (`Verb + target + key args`) for every `#[llm_tool]`.
2. **Strongly-Typed Tool Suite (`#[llm_tool]`)**:
   - `search_dsp_modules`: Search the 139 DSP modules by category or keyword.
   - `get_scale_notes`: Compute exact pitch classes and frequencies for any root + scale mode.
   - `inspect_studio_session`: Inspect current AST nodes, sections, arrangement, interactive parameters, and diagnostics.
   - `apply_span_patch`: Surgically edit a specific parameter, pattern, or section in the live session and hot-reload the audio engine.
   - `trigger_punch_in_fx`: Engage/disengage a live punch-in effect or stem mute/solo on the active session.
   - `lint_mix_topology`: Run static headroom, feedback, CPU, and sub-bass mud checks (`W001`–`W010`).
   - `compile_tonalang`: Validate candidate Tona code and return AST metrics + diagnostics.
   - `submit_composition`: Commit the final verified Tona update to the live collaborative session.
3. **Dynamic Model Discovery via `agy-bridge`**:
   - Discovers available models dynamically from the configured OpenAI-compatible LLM endpoint (`TONA_LLM_ENDPOINT` / `/v1/models`) or `TONA_AGENT_MODEL`, with zero hardcoded model codenames in source code.

---

## 4. Server Infrastructure: Sessions, Persistence & Live Hash Multiplayer (`tona-server`)

### 4.1 Unified Dual-Transport Architecture (Native FFI + Browser WebSockets)

`flutter_studio` shares a single strongly-typed Dart domain layer (`StudioSessionController`) backed by a transport abstraction (`StudioEngineBridge`):

- **Native Desktop / Mobile Mode (`FfiStudioBridge`)**: Calls `libtonalang.so` directly in-process via `dart:ffi` C-ABI JSON/PCM buffers for zero-copy 60fps audio scope/spectrum telemetry, while optionally connecting to `tona-server` over WebSockets when joining a shared `#session=<hash>` room.
- **Browser / Web & Multiplayer Mode (`WsStudioBridge`)**: Connects to `tona-server` over a single full-duplex WebSocket (`/ws/session/<hash>`) + REST API (`/api/sessions/<hash>`), enabling any browser tab to edit, play, visualize, and collaborate in real time.

### 4.2 Hash-Addressed Collaborative Sessions & CRDT Synchronization

- Every session is identified by a URL-safe hash (e.g., `#s/7f9a2c4e` or user-named slug hashed/normalized by the server). Opening the app with `#s/<hash>` automatically joins or initializes that session.
- **Rust Session CRDT (`crates/tonalang/src/session_crdt.rs`)**:
  - Maintains:
    - Monotonic **Lamport timestamp** + `peer_id` tie-breaking (`SPEC.md` Appendix C).
    - **Document state** with atomic span-patch operations (`SpanPatchOp`), full-script revisions, and per-parameter LWW registers (`(node_id, param_name) -> (lamport, peer_id, value)`).
    - **Ephemeral Peer Presence** (`peer_id`, display name, color index, cursor offset, active selection span, active section focus).
    - **Live Transport & Telemetry Broadcast** (play/pause, BPM, current beat/bar, active punch-in FX, and 30Hz/60Hz downsampled scope + FFT spectrum frames).
- **Persistent Session Storage (`crates/tonalang/src/session_store.rs`)**:
  - Local atomic disk persistence under `.tona_sessions/<hash>.json` with revision history snapshots.
  - Pluggable cloud/remote object webhook/storage adapter (`CloudStorageBackend` trait + HTTP PUT/GET blob store implementation configured via `TONA_CLOUD_STORAGE_URL`) for durable cloud session backup and restore.

---

## 5. System Architecture Diagram

```
+-----------------------------------------------------------------------------------+
|                        Flutter Live Studio (Web & Native)                         |
|                                                                                   |
|  +-----------------------+  +------------------------+  +----------------------+  |
|  | 60fps Engine HUD      |  | Bi-Directional Code    |  | Live Performance     |  |
|  | - Oscilloscope (512)  |  | Editor                 |  | Deck                 |  |
|  | - FFT Spectrum (256)  |  | - Rust Semantic Tokens |  | - Section Jump Pads  |  |
|  | - Stereo Phase Scope  |  | - Inline Touch Value   |  | - Arrangement Strip  |  |
|  | - Beat/Bar Ring       |  |   Scrubbers (hz/db/ms) |  | - Punch-In FX Pads   |  |
|  +-----------------------+  | - Touch Autocomplete   |  | - Stem Mute / Solo   |  |
|                             +------------------------+  +----------------------+  |
|  +---------------------------------------------------+  +----------------------+  |
|  | Musical Input Dock (AST-Bound)                    |  | AI Co-Producer &     |  |
|  | - Polyphonic Piano Roll (Pitch, Vel, Gate, Glide, |  | Library Drawer       |  |
|  |   Per-Step Elektron Parameter Locks)              |  | - 139 DSP Modules    |  |
|  | - 16/32-Step Percussion & Euclidean Sequencer     |  | - agy-bridge Chat    |  |
|  +---------------------------------------------------+  +----------------------+  |
+-----------------------------------------+-----------------------------------------+
                                          |
                 +------------------------+------------------------+
                 |                                                 |
     [Native Desktop/Mobile: dart:ffi]               [Browser / Multiplayer: WebSocket]
                 |                                                 |
                 v                                                 v
+-----------------------------------------------------------------------------------+
|                     Rust Single Source of Truth (`tonalang`)                   |
|                                                                                   |
|  +--------------------------+  +-----------------------+  +--------------------+  |
|  | `studio_editor.rs`       |  | `session_crdt.rs` &   |  | `agent_tools.rs`   |  |
|  | - AST Span Extractor     |  | `session_store.rs`    |  | - `md-tmpl` (.tmpl)|  |
|  | - Inline Value Surgery   |  | - Hash Rooms (#s/...) |  | - `#[llm_tool]`    |  |
|  | - Piano Roll <-> Pattern |  | - Lamport LWW CRDT    |  | - `agy-bridge`     |  |
|  | - Drum Grid <-> Pattern  |  | - Peer Cursor Presence|  |   ReAct Loop       |  |
|  | - Punch-In FX Mutator    |  | - Disk + Cloud Store  |  |                    |  |
|  +--------------------------+  +-----------------------+  +--------------------+  |
|                                          |                                        |
|                                          v                                        |
|  +-----------------------------------------------------------------------------+  |
|  | `AudioRuntime` & `tonband` (Sample-Accurate DSP, 60fps Scope/FFT)      |  |
|  +-----------------------------------------------------------------------------+  |
+-----------------------------------------------------------------------------------+
```

---

## 6. Strict Engineering Standards & Invariants

1. **Single Source of Truth in Rust**: All parsing, semantic token generation, parameter range lookup, AST byte-span surgery, piano-roll/step-grid serialization, CRDT conflict resolution, and AI agent tool execution live in Rust (`crates/tonalang`). Dart/Flutter contains zero duplicated grammar or DSP math.
2. **File Size Hygiene**: Every `.rs`, `.dart`, `.py`, and `.tmpl.md` file is strictly `< 1200` lines.
3. **Strong Typing Everywhere**:
   - In Rust: Strongly-typed structs/enums, `#[llm_tool]` schemas, and `md-tmpl` typed frontmatter (`types:` + `params:`).
   - In Dart: Enhanced enums with `const` metadata, `sealed class` hierarchies with exhaustive `switch` expressions, and centralized layout/theme constants.
4. **Zero Mocks & Full Verification**: Every feature—from touch value scrubbing and piano roll parameter locks to WebSocket CRDT multiplayer sync and `agy-bridge` agent tool execution—is backed by real implementations and verified by automated unit, integration, and property/fuzz tests.
