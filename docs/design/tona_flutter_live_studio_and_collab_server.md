# Tona Live Touch Studio & Collaborative Server Architecture

## 1. Executive Summary & Core Innovation

Traditional music coding environments force a painful dichotomy: either you type raw text into a fragile code editor (sacrificing tactile playability, visual piano rolls, and expressive parameter control), or you use a graphical DAW that generates opaque project files (sacrificing the composability, version control, and conciseness of code).

**Tona Live Touch Studio** resolves this through a novel architectural paradigm: **Direct-AST Surgical Span Projection ("The Code IS the Live Instrument")**.

1. **Zero-Intermediary Source of Truth**: The `.tona` source text is the sole representation of a composition. There is no secondary project file format and no lossy regex serializer.
2. **Continuous Sub-Millisecond AST Lens (`TonaDocumentLens`)**: On every keystroke or touch gesture, the Rust `tonalang` engine lexes, parses, and evaluates the script in `< 1 ms`, emitting a strongly-typed `TonaDocumentLens` alongside the `CompiledGraph`. Every numeric literal, unit value (`440.hz`, `0.85`, `4.bars`), symbol tag (`#saw`, `#minor`), melodic sequence (`.play([C4, Eb4, G4])`), drum pattern (`.step([x . x .])`), arrangement section (`section "Drop"`), and signal routing chain (`lead > chorus > out`) is annotated with its exact byte and line/column span (`SourceSpan`) in the source text.
3. **Bi-Directional Surgical Code Mutation**:
   - Touching and dragging an **In-Code Value Scrubber** in the Flutter UI immediately dispatches `AudioRuntime::update_parameter_live` for zero-latency sample-accurate parameter smoothing on the audio thread, while simultaneously applying a byte-exact `SurgicalTextEdit` to the literal's `SourceSpan` in the `.tona` buffer.
   - Drawing notes or adjusting velocity stalks in the **Touch Piano Roll**, toggling percussion hits or Euclidean parameters in the **Drum Matrix**, reordering or resizing blocks in the **Live Section Arranger**, or inserting/bypassing modules in the **Live FX Chain** computes a targeted AST span replacement in Rust, preserving all user comments, blank lines, and surrounding formatting.
4. **Unified Native FFI + Browser WebSocket Transport**:
   - **Native (Linux, macOS, Windows, iOS, Android)**: The Flutter application loads `libtonalang.so` / `.dylib` / `.dll` via Dart FFI (`flutter_rust_bridge`-compatible C-ABI), executing AST lens projection, surgical mutations, and 60 FPS real-time DSP audio rendering + telemetry (`scope_buffer`, `spectrum_buffer`, stereo peak/RMS) directly in-process.
   - **Browser & Multiplayer Collaboration (`#<session_hash>`)**: The lightweight Rust `tona-server` hosts content- and hash-addressed collaborative rooms over RFC 6455 WebSockets (`/ws/session/<hash>`) and REST (`/api/sessions/<hash>`), synchronizing surgical text edits, peer cursors, live transport state, cloud/disk snapshots, and the `agy-bridge` AI Co-Producer across multiple concurrent participants in real time.

---

## 2. System Architecture

```mermaid
flowchart TD
    subgraph FlutterApp["Flutter Cross-Platform Studio (tona)"]
        Editor["Syntax Editor & In-Code Touch Value Ribbon"]
        PianoRoll["Bi-Directional Scale Piano Roll & Velocity Lane"]
        DrumMatrix["16/32-Step Percussion & Euclidean Matrix"]
        Arranger["Live Section Jumper & Timeline Rearranger"]
        FxRack["Live Routing Chain & Momentary Punch-In FX"]
        Library["157-Module Registry Browser & Inspector"]
        Scopes["60 FPS Oscilloscope, FFT Spectrum & Phase Meters"]
        AgentUI["AI Co-Producer Chat & Tool Trace Drawer"]
    end

    subgraph BridgeLayer["Dual Transport Bridge (RustBridgeService)"]
        FFI["Native Dart FFI (libtonalang.so)"]
        WS["WebSocket & HTTP Client (/ws/session/:hash)"]
    end

    subgraph RustCore["Rust Single Source of Truth (crates/tonalang & crates/tonband)"]
        Lens["TonaDocumentLens & Surgical AST Span Mutator"]
        Compiler["Tona Lexer, Parser, Semantic Tokens & Evaluator"]
        Runtime["AudioRuntime (SIMD Graph, Quantized Hot-Reload, Punch-In FX)"]
        Registry["ModuleRegistry (157 DSP Modules & Parameter Specs)"]
        Agent["Co-Producer Agent (agy-bridge + md-tmpl + #[llm_tool])"]
        Collab["Hash Session Manager, Revision Ledger & Cloud/Disk Store"]
    end

    Editor --> BridgeLayer
    PianoRoll --> BridgeLayer
    DrumMatrix --> BridgeLayer
    Arranger --> BridgeLayer
    FxRack --> BridgeLayer
    Library --> BridgeLayer
    Scopes --> BridgeLayer
    AgentUI --> BridgeLayer

    BridgeLayer --> FFI
    BridgeLayer --> WS
    FFI --> RustCore
    WS --> RustCore
```

---

## 3. Direct-AST Surgical Span Projection (`crates/tonalang/src/lens/`)

### 3.1 Byte-Exact Source Spans

Every token in `crates/tonalang/src/lexer.rs` carries `start: SourceLocation { line, column, offset }` and `end: SourceLocation { line, column, offset }` where `offset` is the 0-indexed byte offset in the UTF-8 source string.

`TonaDocumentLens::analyze(source: &str)` walks the token stream and parsed `Program` AST to construct a complete, strongly-typed UI projection without duplicating any parser logic in Dart:

1. **`InCodeValueLens`**:
   - Captures every numeric literal (with or without unit suffix: `.hz`, `.khz`, `.ms`, `.s`, `.bars`, `.beats`, `.db`), symbol tag (`#saw`, `#pulse`, `#minor`, `#dorian`, `#ladder24`), and note/chord token.
   - Associates each token with its enclosing context:
     - `GlobalSetting` (`bpm`, `root`, `scale`, `swing`)
     - `ModuleConfigParam` (`node_id`, `module_type`, `param_name`, plus canonical `min`, `max`, `default_value`, `unit` resolved from `ModuleRegistry`)
     - `MethodCallArg` (`receiver_id`, `method_name`, `arg_name`)
   - Exposes `span: ByteSpan { start_byte, end_byte, line, column }` so dragging a touch slider in Flutter calls `apply_value_scrub(source, span, new_value)` in Rust, returning the updated `.tona` string and immediately updating `AudioRuntime`.

2. **`MelodicSequenceLens` (Piano Roll & Velocity Projection)**:
   - Identifies every melodic call in the AST: `.play(...)`, `.melody(...)`, `.notes(...)`, `.riff(...)`, `.arp(...)`, `.chords(...)`, `.stab(...)`.
   - Extracts each step as a `PianoRollStep`:
     - `step_index: usize`
     - `is_rest: bool` (`.` or `_`)
     - `pitches: Vec<PianoRollPitch>` (each with `note_name`, `midi_note: u8`, `freq_hz: f32`)
     - `velocity: f32` (parsed from `@vel` parameter lock or named `vel:` argument, normalized `0.0..=1.0`)
     - `duration_beats: f32` (parsed from `*dur` tie/multiplier or `duration:` argument)
     - `probability: f32` (parsed from `?prob` gate, `0.0..=1.0`)
   - Stores `array_span: ByteSpan` covering the `[...]` pattern expression and `vel_arg_span: Option<ByteSpan>`.
   - When the user adds/moves/resizes notes or drags velocity bars in the Flutter Piano Roll, `rewrite_melodic_sequence(source, edit)` formats the updated note array (`[C4@0.95, Eb4@0.70, ., G4*2@0.85]`) directly into `array_span`.

3. **`DrumPatternLens` (Percussion Step Grid & Euclidean Projection)**:
   - Identifies every percussion pattern call: `.step([x . X .])`, `.four()`, `.four_on_floor()`, `.backbeat()`, `.offbeat()`, `.euclid(hits, steps)`, `.roll(subdiv)`.
   - Normalizes the pattern into a 16- or 32-step `Vec<DrumStepCell>` where each cell has:
     - `state: DrumStepState` (`Off`, `Hit`, `Accent`, `Ghost`, `Roll2`, `Roll4`, `Tie`)
     - `velocity: f32` (`0.0` for `Off`, `0.45` for `Ghost`, `0.80` for `Hit`, `1.0` for `Accent`, or custom `@vel`)
     - `probability: f32`
   - Toggling steps or dragging per-step velocity stalks in the UI rewrites the exact pattern expression in the `.tona` source.

4. **`SectionLens` (Live Arrangement & Section Jumping)**:
   - Extracts every arrangement block (`section "Intro" (0.bars, dur: 8.bars) { ... }`, `at(16.beats) { ... }`, `loop(4.bars) { ... }`) with:
     - `id: String`, `name: String`
     - `start_beat: f64`, `duration_beats: f64`
     - `active_instruments: Vec<String>`
     - `statement_span: ByteSpan`
   - Supports surgical arrangement operations in Rust:
     - `reorder_sections(source, from_index, to_index)` (swaps section blocks and recalculates sequential start beats when sections are timeline-contiguous).
     - `resize_section(source, section_index, new_duration_bars)`.
     - `duplicate_section(source, section_index, new_name)`.
     - `jump_to_section(runtime, section_name, quantize_beats)` (live playhead jump).

5. **`RoutingChainLens` (On-the-Fly FX Insertion, Bypass & Punch-In)**:
   - Extracts every instrument declaration (`let acid = PolySynth { ... }`) and its signal routing chain (`acid > filter > delay > reverb > out`).
   - Supports live surgical chain edits:
     - `insert_effect_in_chain(source, instrument_id, effect_module_type, position_index)`: Declares a uniquely named effect instance (`let acid_chorus = Chorus { mix: 0.35 }`) if needed and splices it into the pipe chain (`acid > acid_chorus > out`).
     - `remove_effect_from_chain(source, instrument_id, effect_node_id)`: Bypass/removes the hop from the pipe chain while keeping the signal path unbroken to `out`.
     - `trigger_live_punch_in_fx(runtime, fx_kind, active, intensity)`: Momentarily engages or releases real-time performance FX (`Stutter`, `TapeStop`, `SpinDown`, `SpinUp`, `DjFilterLp`, `DjFilterHp`, `SpaceWash`, `Freeze`, `BitCrush`, `Gate`, `SubDrop`) on the running `AudioRuntime`, and optionally appends the corresponding `.stutter(...)` / `.tape_stop(...)` statement into the active section via `bake_punch_in_fx_to_code`.

---

## 4. AI Co-Producer Agent (`agy-bridge` + `md-tmpl` + `#[llm_tool]`)

### 4.1 Strongly-Typed `md-tmpl` Prompt Templates (`crates/tonalang/prompts/`)

All prompts live in `crates/tonalang/prompts/*.tmpl.md` and are compiled into Rust types at build time via `md_tmpl::include_template!`:

- `crates/tonalang/prompts/coproducer_system.tmpl.md`:
  - Declares `AgentTaskMode = enum(Compose, SoundDesign, MixMaster, Arrange, FixErrors)` in `types:`.
  - Declares strongly-typed parameters (`bpm = float`, `root = str`, `scale = str`, `scale_notes_oct4 = str`, `scale_notes_oct2 = str`, `mode_label = str`, `registered_module_count = int`, `current_code = untrusted str`, `diagnostics = list(line = int, severity = str, message = str)`).
  - Uses `untrusted str` for `current_code` so `md-tmpl` automatically neutralizes control tokens and XML breakouts in a single zero-allocation pass.
- `crates/tonalang/prompts/coproducer_user_turn.tmpl.md`:
  - Formats the user's request (`user_request = untrusted str`), active section focus (`active_section = option(str)`), and selected instrument (`selected_instrument = option(str)`).

### 4.2 `#[llm_tool]` Tool Suite (`crates/tonalang/src/agent_tools.rs`)

Every tool is annotated with `#[llm_tool]` (zero manual `serde_json::Value` schema construction) and follows the strict caveman-style description contract (`Verb + target + key args`, single paragraph `<= 700` bytes, every required schema property enclosed in backticks):

1. `search_dsp_modules`: ``Search registered DSP modules and parameter specs in ModuleRegistry by `query` keyword.``
2. `inspect_studio_graph`: ``Parse Tona `code` and return AST nodes, routing connections, sections, and diagnostics.``
3. `get_scale_notes`: ``Compute diatonic scale notes, bass roots, and chord voicings for `root`, `scale`, and `octave`.``
4. `lint_mix_topology`: ``Audit Tona `code` for mix topology warnings, unkeyed sidechains, and filter cutoff traps.``
5. `compile_tonalang`: ``Compile candidate Tona `code` and return syntax diagnostics, node count, and event count.``
6. `surgical_edit_param`: ``Update parameter `param_name` on node `node_id` to `new_value` in Tona `code`.``
7. `submit_composition`: ``Submit verified Tona `code` with `summary`, `thought`, and `explanation` after tool inspection.``

---

## 5. Collaborative Hash Session & Cloud Storage Infrastructure (`crates/tonalang/src/collab/`)

### 5.1 Hash-Addressed Sessions (`#s=<hash>`)

- Every session is uniquely addressed by a 12-character URL-safe base62/hex session hash (e.g. `7f3a9c2e1b04`), either generated on creation or derived deterministically from a user room slug.
- Opening `http://<host>:<port>/#s=7f3a9c2e1b04` in the browser or entering `7f3a9c2e1b04` in the Flutter app immediately joins the live collaborative session.

### 5.2 Optimistic Concurrency, Span-OT & Revision Ledger

Each `CollabSession` maintains:

- `session_hash: String`
- `title: String`
- `revision: u64` (monotonically increasing on every edit)
- `content_sha256: String` (hex SHA-256 of `code`)
- `code: String` (the canonical `.tona` script)
- `peers: BTreeMap<String, PeerPresence>` (active connected collaborators, cursor byte offsets, active section/instrument, and peer color)
- `history: VecDeque<SessionRevisionEntry>` (chronological revision log with author, timestamp, summary, `content_sha256`, and 1-click snapshot restore)

When two collaborators submit a `SurgicalTextEdit { base_revision, start_byte, end_byte, replacement }` concurrently:

- If `base_revision < current_revision`, the server rebases `(start_byte, end_byte)` across intervening edits in `history[base_revision..current_revision]` if the spans are disjoint, applying both edits cleanly without data loss!

### 5.3 Pluggable Disk + Cloud Storage Persistence (`SessionStorageBackend`)

- **Local Atomic Disk + WAL**: Every session state and revision is persisted atomically to `<storage_dir>/sessions/<hash>.json` with an append-only `<hash>.wal.jsonl` write-ahead log and content-addressed snapshot blobs under `<storage_dir>/snapshots/<sha256>.tona`.
- **Cloud Storage Sync Adapter**: Supports remote cloud bucket synchronization (GCS / S3 / HTTP object store via configurable `TONA_CLOUD_STORAGE_URL` and `TONA_CLOUD_STORAGE_TOKEN`), automatically uploading content-addressed `.tona` snapshots and session manifests and pulling remote sessions on demand.

### 5.4 WebSocket Real-Time Protocol (`/ws/session/<hash>`)

`tona-server` runs a dedicated WebSocket listener (via `tungstenite`) alongside the HTTP REST server, supporting:

- Client $\rightarrow$ Server:
  - `Join { session_hash, peer_id, display_name }`
  - `SurgicalEdit { base_revision, start_byte, end_byte, replacement, description }`
  - `FullSync { base_revision, code, description }`
  - `CursorUpdate { cursor_byte, selection_end_byte, active_instrument, active_section }`
  - `TransportControl { command, beat, section_name, fx_kind, fx_active, fx_intensity }`
  - `CreateSnapshot { label }`
  - `RestoreSnapshot { target_revision }`
  - `AgentChat { prompt, mode }`
- Server $\rightarrow$ Client:
  - `SessionSnapshot { session_hash, revision, content_sha256, code, lens, peers, history, transport }`
  - `EditApplied { revision, content_sha256, author_peer_id, edit, code, lens }`
  - `PeerPresenceUpdated { peers }`
  - `TransportUpdated { transport }`
  - `TelemetryFrame { current_beat, bpm, is_playing, peak_l, peak_r, rms_l, rms_r, scope, spectrum }`
  - `AgentTurnResult { author_peer_id, prompt, mode, response }`

---

## 6. Calm, Understated Flutter Studio UI (`tona/`)

### 6.1 Visual Design Language

- **Palette**:
  - Primary Canvas: `#0D0F14`
  - Elevated Surface / Bar: `#13161E`
  - Subtle Divider: `#1E2330` (`1.0 px` flat dividers, zero heavy nested borders)
  - Primary Typography: `#ECEFF4` (Inter / Roboto, clean hierarchy)
  - Muted Typography: `#7E879B`
  - Semantic Syntax & Musical Accents:
    - Keywords & Structure: `#81A1C1` (Calm Arctic Blue)
    - Musical Notes & Pitches: `#4CC9F0` (Harmonic Cyan)
    - Numbers & Units (`hz`, `ms`, `bars`): `#E5A93C` (Warm Amber — signals touch-scrubbable token)
    - Symbol Tags (`#saw`, `#minor`): `#B48EAD` (Soft Lavender)
    - Module Types (`PolySynth`, `Reverb`): `#88C0D0` (Ice Teal)
    - Punch-In / Active Record: `#F25F5C` (Warm Coral)
    - Valid / Synced Status: `#52B788` (Studio Sage)

### 6.2 Workspace Layout & Touch Ergonomics

1. **Top Transport & Live Telemetry Bar (`52 dp`)**:
   - Play / Pause / Stop buttons (`>= 44x44 dp` touch targets).
   - Live Beat / Bar counter (`BAR 04 · BEAT 2.3`) + interactive BPM & Root/Scale touch pills.
   - Live **60 FPS Mini-Oscilloscope, 256-bin FFT Spectrum & Stereo Peak/RMS Meter** painted via `CustomPainter` directly from Rust `AudioRuntime` telemetry.
   - Collaborative Session Hash Pill (`#7f3a9c`) with peer count badge, Cloud Sync indicator, and `AI Co-Producer` drawer toggle.
2. **Primary Split / Adaptive Studio Workbench**:
   - **Left / Top Pane — Live Code Editor + Touch Value Ribbon + Autocomplete Strip**:
     - Syntax-highlighted `Tona` code editor with synchronized line numbers, diagnostic underlines, and peer cursor markers.
     - **In-Code Touch Value Ribbon**: Automatically displays touch-friendly rotary/horizontal scrub sliders for all numeric parameters and `#tags` on the current cursor line (or all pinned parameters), with `-10%`, `-1`, `+1`, `+10%` quick-step buttons and continuous drag scrubbing.
     - **Touch Autocomplete Bar**: Docked directly above the keyboard / bottom of the editor showing context-aware completions (`CompletionItem`s from Rust) as 1-tap touch chips.
   - **Right / Bottom Interactive Musical Surface (Switched via Calm Flat Tab Strip)**:
     - **Tab 1: Piano Roll & Velocity Studio**: Scale-locked 2D pitch/time canvas (`CustomPainter` + `GestureDetector`) with note creation, duration drag, pitch transpose, audible MIDI preview, and a synchronized bottom **Velocity & Probability Stalk Editor**.
     - **Tab 2: Percussion Matrix & Euclidean Sequencer**: 16/32-step touch pad grid for all drum voices (`kick`, `snare`, `clap`, `hat`, `perc`) with vertical drag-for-velocity per step, roll/ratchet toggles, and interactive Euclidean ring controls (`hits`, `steps`, `rotation`).
     - **Tab 3: Live Song Arranger & Section Jumper**: Flat timeline list of all song sections with live progress bars, 1-tap quantized **Jump to Section**, drag-to-reorder, bar-length steppers, and per-section instrument mutes.
     - **Tab 4: Live FX Chain & Punch-In Performance Deck**:
       - Top half: Signal routing pipeline for each instrument with `+ Add Effect`, 1-tap bypass/remove, and parameter sliders.
       - Bottom half: 10 momentary touch-hold **Punch-In FX Pads** (`Stutter`, `Tape Stop`, `Spin Up`, `DJ Filter LP`, `DJ Filter HP`, `Space Wash`, `Freeze`, `BitCrush`, `Gate`, `Sub Drop`) with live visual feedback and `"Bake to Script"` toggle.
     - **Tab 5: 157-Module Instrument & DSP Library**: Searchable catalog of all 157 modules from `ModuleRegistry` with category filter pills, parameter documentation, and 1-tap `"Spawn in Script"`.
3. **Slide-Out AI Co-Producer & Collab Drawer**:
   - Mode selector (`Compose`, `Sound Design`, `Mix & Master`, `Arrange`, `Fix Errors`), live `#[llm_tool]` execution trace pills, code diff viewer, 1-tap `"Apply to Script"`, and session revision history with 1-tap snapshot restore.
