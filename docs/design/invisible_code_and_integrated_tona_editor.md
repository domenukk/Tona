# Invisible Code Paradigm & Integrated Multi-File Tona Editor Architecture

**Status:** Canonical Specification (`Track Group AG` & `Track Group S`)
**Target Crates & Packages:** `crates/tonalang/src/lens/`, `crates/tonalang/src/completion/`, `tona/lib/src/features/editor/`
**Related Docs:** [`multi_file_modular_tonalang_workspace.md`](./multi_file_modular_tonalang_workspace.md), [`sota_ableton_collab_daw_master_design.md`](./sota_ableton_collab_daw_master_design.md), [`tona_flutter_live_studio_and_collab_server.md`](./tona_flutter_live_studio_and_collab_server.md)

---

## 1. Executive Summary & Core Philosophy

A defining innovation of **Tona Studio** is that **the code is the engine and Single Source of Truth, while the default user experience is a 100% graphical, tactile DAW**:

1. **Zero Code Visible by Default (`Invisible Studio Mode`)**:
   - When an everyday music producer opens Tona Studio on a phone, tablet, browser, or desktop workstation, they see a hardware-grade DAW: Arrangement Timeline, Session Clip Matrix, 128-Pad Drum Rack, FL-grade Piano Roll, Sampler & Waveform Chopper, Series Device Chain Rack with Bitwig modulation rings, and 100mm Mixer Console.
   - Every GUI action—turning a filter knob, drawing a piano roll note, slicing a drum break, adding a warp marker, or reordering an FX card—immediately updates the real-time Rust `AudioRuntime` (`< 50 µs`) and performs non-destructive byte-span AST surgery (`TonaWorkspaceLens`) on the underlying modular `.tona` files (`main.tona`, `tracks/*.tona`) in the background.
2. **First-Class Multi-File Live Code Workbench When Revealed (`⌥⌘C` / `Ctrl+Alt+C`)**:
   - Power users, sound designers, live coders, and the autonomous `@Agent` can slide open the **Tona Code Drawer** (`⌥⌘C`) or switch to the **Code & AST Focus** layout preset at any moment.
   - Instead of a monolithic wall of text, the Code Drawer is organized around **modular track files** (`main.tona`, `tracks/01_drums.tona`, `tracks/02_sub_bass.tona`, `tracks/03_chords.tona`, `tracks/04_vocal_chops.tona`) and automatically follows the track or device currently selected in the DAW UI.
3. **Full Heritage & Upgrade of the Flutter Live Touch Studio Editor**:
   - The integrated editor carries forward and upgrades every capability proven in `tona/lib/src/features/editor/tona_code_editor_panel.dart`:
     - **Zero-Allocation 12-Category Semantic Token Highlighting (`TonaSyntaxTextController`)** with cached `_sortedTokens` and `_cachedTextSpan`.
     - **Inline & Ribbon Touchable Value Scrubbers (`InCodeScrubberSpan` & `InCodeValueTouchRibbon`)** bound to `ModuleRegistry` min/max/unit/curve metadata.
     - **Context-Aware Touch & Keyboard Autocomplete (`TouchAutocompleteBar` & IntelliSense Popover)** backed by `crates/tonalang/src/completion/mod.rs` and `stdlib/catalog.rs` (160+ DSP modules, 44 calibrated instrument presets, 6 drum kits, scale pitches, and `#tag` enums).
     - **Bi-Directional Focus, Scroll & Highlighting Sync** between tactile GUI controls and exact source byte spans (`FileSpanRef`).

```
+--------------------------------------------------------------------------------------------------------------------+
|                                 3-MODE PROGRESSIVE CODE VISIBILITY ARCHITECTURE                                    |
+-----------------------------------+----------------------------------------+---------------------------------------+
| MODE 1: INVISIBLE STUDIO (Default)| MODE 2: CONTEXTUAL CODE DRAWER (⌥⌘C)   | MODE 3: SPLIT LIVE-CODING WORKBENCH   |
| - 100% Graphical DAW UI           | - Docked Bottom/Right Drawer           | - 50/50 Side-by-Side Code + DAW Stage |
| - Zero code on screen             | - Auto-follows active selected track   | - Multi-file tab bar (`tracks/*.tona`)  |
| - Background AST surgery on every | - Inline `InCodeScrubberSpan` pills    | - Live beat/step execution highlights |
|   knob turn, clip slice, or note  | - Hovering a GUI knob highlights the   | - Inline `@Agent` & peer diff lenses  |
|   edit via `TonaWorkspaceLens`    |   exact token span in the drawer       | - Touch Value Ribbon + Autocomplete   |
+-----------------------------------+----------------------------------------+---------------------------------------+
```

---

## 2. Bi-Directional AST $\leftrightarrow$ GUI Synchronization Pipeline

```mermaid
sequenceDiagram
    autonumber
    actor Producer as Producer (GUI or Code)
    participant GUI as Tactile DAW Widget (Knob / Piano Roll / Clip)
    participant Editor as Tona Code Drawer (TonaSyntaxTextController)
    participant Lens as Rust TonaWorkspaceLens (crates/tonalang/src/lens/)
    participant Engine as Rust AudioRuntime & Engine (crates/tonband)

    rect rgb(20, 28, 40)
    Note over Producer,Engine: Path A: Producer drags Filter Cutoff Knob in Device Rack (GUI -> AST -> Code)
    Producer->>GUI: PointerDrag on `TactileRotaryKnob` (420 Hz -> 1420 Hz)
    GUI->>Engine: Ephemeral `AudioCommand::UpdateParam` (60-120 Hz, 0.05 ms latency, 5ms smoother)
    GUI->>Editor: Highlight `FileSpanRef("tracks/02_bass.tona", bytes 148..155)` with Amber Pulse
    Producer->>GUI: PointerUp (Release Knob at 1420 Hz)
    GUI->>Lens: `apply_workspace_value_scrub(FileSpanRef, 1420.0, Some("hz"))`
    Lens->>Lens: Surgical byte replacement `"420.hz"` -> `"1420.hz"` (preserves comments & formatting)
    Lens->>Editor: Emit updated `TonaDocumentLens` for `tracks/02_bass.tona` (0 cursor jump)
    end

    rect rgb(28, 22, 38)
    Note over Producer,Engine: Path B: Producer scrubs `1420.hz` token or edits text in Code Drawer (Code -> AST -> GUI)
    Producer->>Editor: Drag `InCodeScrubberSpan` on `"1420.hz"` -> `"680.hz"` (or type in editor)
    Editor->>Lens: Incremental re-parse & evaluate `tracks/02_bass.tona` (< 150 µs)
    Lens->>Engine: Hot-swap `02_bass` sub-graph with 2ms `WireCrossfadeRamp` (0 clicks)
    Lens->>GUI: Notify `TonaStudioController` -> `TactileRotaryKnob` animates to 680 Hz
    end
```

### 2.1 Automatic Track-Following File Tabs

When the Code Drawer is opened (`⌥⌘C`):

- The top bar of the Code Drawer displays a compact file tab strip:
  `[ 🔗 Follow Active Track (ON) ]  |  [ main.tona ]  [ ● 01_drums.tona ]  [ ● 02_sub_bass.tona * ]  [ ● 03_chords.tona ]  [ + New Module ]`
- When **Follow Active Track** is enabled (default):
  - Clicking Track 2 (`Sub Bass`) in the Arrangement Timeline, Session Matrix, or Mixer immediately switches the Code Drawer buffer to `tracks/02_sub_bass.tona`.
  - Clicking a specific Device Card (e.g., `LadderFilter`) or an Audio/MIDI Clip scrolls the editor smoothly so the corresponding AST declaration (`let sub_filter = LadderFilter { ... }` or `section #drop { ... }`) is centered in the viewport.
- Conversely, placing the text caret inside a `let node = ...` block or `section #name { ... }` block in the Code Drawer highlights the corresponding Device Card and Timeline section in the graphical DAW.

---

## 3. Zero-Allocation Syntax Highlighting & Semantic Token Architecture

### 3.1 12-Category Semantic Token Stream (`crates/tonalang/src/lens/mod.rs`)

All lexical and semantic analysis happens in Rust (`TonaDocumentLens::analyze`). The Flutter editor never runs regexes on the UI thread; instead, `TonaSyntaxTextController` consumes the flat, byte-sorted `Vec<SemanticToken>` returned by Rust:

| Token Category (`SemanticTokenKind`) | Example Tona Syntax                                              | Nordic Obsidian Color          | Musical / Semantic Role                  |
| :----------------------------------- | :--------------------------------------------------------------- | :----------------------------- | :--------------------------------------- |
| `Keyword`                            | `import`, `as`, `let`, `section`, `arrange`, `loop`, `at`        | `#38BDF8` (Arctic Cyan)        | Structural control & module scoping      |
| `ModuleType`                         | `PolySynth`, `DrumRack`, `LadderFilter`, `AudioClip`, `VideoOut` | `#2DD4BF` (Ice Teal)           | Registered `ModuleRegistry` DSP node     |
| `InstrumentPreset`                   | `rhodes_mk1`, `kit_909`, `reese_sub`, `acid_303`                 | `#34D399` (Emerald Mint)       | Embedded `stdlib` instrument/kit         |
| `VariableIdent`                      | `sub_osc`, `lead_filter`, `drums`, `master_bus`                  | `#ECEFF4` (Crisp Frost)        | User-bound node or module alias          |
| `ParameterKey`                       | `cutoff:`, `resonance:`, `warp:`, `formant:`, `local_bars:`      | `#94A3B8` (Slate Silver)       | Strongly-typed parameter identifier      |
| `NumberUnit`                         | `1420.hz`, `-6.5.db`, `35.ms`, `4.bars`, `128.bpm`, `+2.st`      | `#F59E0B` (Warm Amber Pill)    | **Interactive scrubbable numeric value** |
| `SymbolTag`                          | `#saw`, `#complex_pro`, `#diode`, `#dorian`, `#dilla`            | `#A78BFA` (Soft Lavender Pill) | **Interactive selectable enum tag**      |
| `NoteOrChord`                        | `F2`, `Eb4@0.9`, `C2->C3`, `<Cm9/G>`, `Cmaj7^1`                  | `#4CC9F0` (Harmonic Sky)       | **Auditionable pitch / chord token**     |
| `PatternGlyph`                       | `[x . X o]`, `x(5, 16)`, `[x x, o o o]`                          | `#FB7185` (Rhythmic Coral)     | Step matrix / Euclidean mini-notation    |
| `PipeOperator`                       | `>`, `>>`, `->`, `~>`                                            | `#F43F5E` (Signal Rose)        | Audio pipe, stem route, or modulation    |
| `StringLiteral`                      | `"samples/amen_174.wav"`, `"tracks/01_drums.tona"`               | `#A3E635` (Lime Moss)          | Sample asset path or module import path  |
| `Comment`                            | `// ...`, `/// Doc comment`                                      | `#64748B` (Muted Slate Italic) | User notes & `stdlib` docstrings         |

### 3.2 Zero-Allocation Render Caching (`TonaSyntaxTextController`)

As proven in `tona/lib/src/features/editor/tona_code_editor_panel.dart`:

- `TonaSyntaxTextController` caches `_sortedTokens` and the built `TextSpan` tree (`_cachedTextSpan`), invalidating **only** when `(sourceText, tokensRevision, activeDiagnosticCount, activePeerHighlightRevision)` changes.
- During 60–120 FPS audio telemetry ticks (playhead movement, scope rendering, meter updates), `buildTextSpan` returns `_cachedTextSpan` in $O(1)$ with **0 Dart heap allocations** (`spanComputationCount == 1` across 600 frames).
- For files $> 200$ lines, binary search on line-start byte offsets (`_lineStartOffsets`) restricts token span construction to the visible viewport lines plus a 20-line lookahead apron.

---

## 4. In-Code Interactive Value Scrubbers & Touch Value Ribbon

### 4.1 Inline Token Scrubbing (`InCodeScrubberSpan`)

Every `InCodeValueLens` emitted by Rust (`crates/tonalang/src/lens/values.rs`) carries full parameter metadata resolved from `ModuleRegistry`:

```rust
pub struct InCodeValueLens {
    pub file_span: FileSpanRef,
    pub kind: InCodeTokenKind,          // NumberUnit, SymbolTag, NoteChord, SamplePath
    pub raw_text: CompactIdent,         // e.g. "420.hz"
    pub numeric_value: Option<f64>,     // e.g. 420.0
    pub unit: Option<CompactIdent>,     // e.g. Some("hz")
    pub owner_node_id: Option<CompactIdent>,
    pub module_type: Option<CompactIdent>,
    pub param_name: Option<CompactIdent>,
    pub min_value: f64,                 // e.g. 20.0
    pub max_value: f64,                 // e.g. 20000.0
    pub default_value: f64,             // e.g. 1000.0
    pub scaling: ParamScalingCurve,     // Linear, LogarithmicHz, Decibel, IntegerStep
    pub allowed_tags: &'static [&'static str], // e.g. &["#ladder24", "#korg35_lp", "#diode"]
}
```

1. **Numeric & Unit Scrubbing (`NumberUnit`)**:
   - In the Code Drawer, `NumberUnit` tokens render with a subtle amber underline pill (`420.hz`).
   - **Mouse / Touch Drag**: Dragging vertically or horizontally directly on `420.hz` scrubs the value along its canonical `ParamScalingCurve` (`LogarithmicHz` for frequencies so octave sweeps feel linear; `Decibel` for gains; `Linear` for ratios), streaming live `AudioCommand::UpdateParam` to the audio engine at 60 FPS and rewriting the literal in place (`420.hz` $\to$ `1380.hz`) without losing caret focus.
   - **Fine & Reset Modifiers**: `Shift + Drag` engages $0.1\times$ fine resolution; `Double-Tap` / `Alt+Click` resets to `default_value`.
2. **Enum Symbol Tag Popover (`SymbolTag`)**:
   - Clicking or tapping a `#tag` token (e.g., `filter_type: #ladder24` or `warp: #complex_pro`) opens an inline radial/pill selector listing all `allowed_tags` from `ModuleRegistry` (`#ladder24`, `#diode`, `#korg35_lp`, `#korg35_hp`, `#svf_lp`). Tapping an option calls `apply_tag_selection` and hot-swaps the DSP kernel immediately.
3. **Note & Chord Audition (`NoteOrChord`)**:
   - Tapping or hovering+clicking any note or chord token (`Eb4@0.85`, `<Cm9/G>`) triggers an immediate audible preview on that track's instrument via `inject_midi_event` and offers a miniature pitch/inversion transpose wheel (`-12`, `-1`, `+1`, `+12`, `.inv(1)`).
4. **Sample Asset Inline Waveform Preview (`SamplePath`)**:
   - Hovering or tapping a sample path literal (`"samples/amen_174.wav"`) displays a compact inline waveform tooltip with `[▶ Audition]`, `[✂ Open in Chopper]`, and `[📂 Swap Sample]`.

### 4.2 Docked `InCodeValueTouchRibbon` (Mobile & Tablet Ergonomics)

On touch devices where dragging a 12pt text token with a finger can be imprecise, the bottom of the Code Drawer docks the **`InCodeValueTouchRibbon`**:

- Automatically surfaces large (`>= 48x48 dp`) touch sliders, rotary dials, and `-10% / -1 / +1 / +10%` step buttons for every `InCodeValueLens` on the current cursor line (plus any user-pinned parameters).
- Scrubbing a slider in the Touch Ribbon updates both the code text and the corresponding GUI knob simultaneously.

---

## 5. Position-Aware Autocomplete, `stdlib` Catalog & Inline Diagnostics

### 5.1 Rust-Driven Completion Engine (`crates/tonalang/src/completion/`)

Both the desktop IntelliSense popover (`Ctrl+Space` / automatic trigger on `.`, `:`, `#`, `"`) and the mobile horizontal `TouchAutocompleteBar` query `get_touch_completions(workspace, file_id, cursor_byte)` in Rust:

1. **After `import "` or `Sample("`**: Completes relative `.tona` track/library files and `.wav`/`.flac` project sample paths with duration and BPM metadata.
2. **At Instrument/Node Constructor Position**: Completes all 160+ `ModuleRegistry` nodes (`PolySynth`, `DrumRack`, `AudioClip`, `LadderFilter`, `VideoOut`, `OscOut`, `DmxOut`) AND all 44 embedded `stdlib` instruments + 6 drum kits (`crates/tonalang/src/stdlib/catalog.rs`, with their `///` doc summaries and RMS/peak level tags).
3. **Inside Config Block `{ ... }` or Method Args**: Completes only valid parameter names for that specific module type (`cutoff:`, `resonance:`, `filter_adsr:`, `warp:`, `formant:`) with range and default tooltips.
4. **After `#` Symbol Prefix**: Completes context-valid enum tags (`#complex_pro`, `#beats`, `#dorian`, `#phrygian`, `#dilla`, `#cyberpunk_default`, `#event_horizon`).
5. **Inside Melodic `[...]` Arrays**: Completes scale-locked pitches (`F3`, `Ab3`, `C4`) and diatonic chords (`Fm9`, `Abmaj7`, `Dbmaj7^1`) computed from the active `root` and `scale`.

### 5.2 Live Diagnostic Squigglies & 1-Click Quick Fixes

- Compiler and mix-topology diagnostics (`Diagnostic { span, severity, code, message, quick_fix }`) render as red (error) or amber (warning) wavy underlines in the Code Drawer and as a badge on the track header even when the Code Drawer is closed.
- Clicking a diagnostic chip applies its `SurgicalTextEdit` quick fix in 1 tap (e.g., _"`W004`: Sub-bass `02_bass` has no high-pass or sidechain ducking against `01_drums.kick` — `[⚡ Insert Kick Sidechain]`"_).

---

## 6. Collaborative Peer Cursors & Inline `@Agent` Surgical Diff Lenses

1. **Remote Peer Carets & Selection Spans (`RemotePeerEditHighlight`)**:
   - When collaborator Alice is editing `tracks/02_sub_bass.tona` (either by typing in her Code Drawer or by turning a GUI knob on Track 2), her colored caret badge (`Alice · #38BDF8`) and an animated 1.5-second fade highlight appear on the modified byte span in real time.
2. **Inline `@Agent` Proposal Code Lenses**:
   - When `@Agent` proposes a modification to a track or section, the Code Drawer renders a non-destructive phantom diff block (`- old line` / `+ new line`) with an inline CodeLens bar above the section:
     `🤖 @Agent Proposal: Added 4-bar exponential filter riser  [ ⏮ Audition Before ]  [ ⏭ Audition After ]  [ ✔ Accept (⌘Enter) ]  [ ✖ Reject (Esc) ]`

---

## 7. Code-First Mode, Play/Tweak Lock & Zero-Relayout Inline Visualizers

While Invisible Studio Mode remains the default boot layout, producers and live coders can switch into the full-stage live-coding workbench without adding any view directives or comments to `.tona` source files:

1. **Code-First Full-Stage Mode (`CodePadLayoutMode.fullStage`)**:
   - Reachable via the editor header expand button (`editor_code_first_toggle_button`), the Command Palette, the persisted user preference `code_first_mode` (`Preferences -> Display -> Code Pad & Live Coding`), or startup URL `?mode=code` (including `#?mode=code`).
   - Saves and collapses the left browser, right inspector, and bottom detail tray so `TonaCodeEditorPanel` spans 100% of the center stage (and opens directly on compact mobile viewports), restoring the prior dock layout on return to `Split`, `Arrange`, `Live`, or `Mix`.
   - Mounts `CodePadTransportPlayheadStrip` (`30px` seekable `#section` timeline, fixed-width tabular `Bar.Beat.Sub` readout, and clickable live Master Scope/FFT sparkline in full-stage mode; `4px` seekable hairline in split mode to preserve `>= 20` visible lines at `1280x720`).
2. **Direct In-Code Slide, Tap & Play (`CodePadInteractionMode`)**:
   - `computeCodePadGeometry` (`code_pad_geometry.dart`) maps Rust UTF-8 `ByteSpan`s (`InCodeValueLens`, `DrumPatternLens`, `MelodicSequenceLens`, `SectionLens`) to exact `TextPainter.getBoxesForSelection` glyph rectangles once per `(source, style, wrapWidth, lens)`.
   - **`edit` (default)**: normal typing, caret placement, selection, autocomplete, and hover work unchanged, while subtle `2px` normalized fill bars appear beneath numeric literals and dragging directly on a number (`+dx` / `-dy`, `Shift` = `0.1x` fine) streams 60 Hz `scrubInCodeValueLive` with a floating readout HUD and commits surgically via `scrubInCodeValue` on release (`Alt+Click` auditions notes, opens `#tag` pickers, toggles drum steps, or resets numbers).
   - **`perform` (`Play / Tweak Lock`, `editor_play_lock_toggle_button`)**: locks the `TextField` read-only so touch/mouse jamming never steals focus or pops up the soft keyboard — slide numbers (double-tap reset), tap `#tags`/root notes for a borderless inline popover (`selectInCodeTag`), tap notes/chords repeatedly to audition (`auditionNote`), drag sequence notes vertically to transpose (`updatePianoRollStep`) or horizontally for velocity (`updatePianoRollStepProperty`), tap/sweep drum steps (`setDrumStep`), and tap `#section` headers to seek (`seekToBeat`).
3. **Optional 60 FPS Playhead & Inline Visualizers (`editor_inline_playhead`, `editor_inline_viz_mode`)**:
   - `CodePadPlayheadOverlayPainter` and `CodePadGutterProgressPainter` (`code_pad_painters.dart`) repaint strictly from `telemetryNotifier`, `playheadBeatNotifier`, and scroll controllers inside isolated `RepaintBoundary` layers — zero `setState` ticks and zero `TonaSyntaxTextController.buildTextSpan` invalidations during playback (`spanComputationCount` stays flat).
   - `CodePadInlineVizMode` cycles `off -> compact -> expanded`: `compact` renders non-overlapping end-of-line stereo peak meters, filter/EQ/ADSR curves (reusing `EqEightFrequencyResponsePainter.computeCurveY`), mini drum step strips, and mini piano-roll sparklines whenever clear horizontal margin exists past a line's last glyph; clicking any expandable gauge (or selecting `expanded`) opens `CodePadInlineVizDock` with live interactive drum step paint strips, Euclidean hit steppers, auditionable/transposable mini piano rolls, 2D draggable filter curves, and a real-time Master Scope/FFT strip.

---

## 8. Verification & Quality Gates

1. `test_tona_syntax_text_controller_zero_alloc_on_60fps_telemetry_ticks`: Pump 600 consecutive `RuntimeTelemetryFrame` ticks while `TonaCodeEditorPanel` is mounted; assert `spanComputationCount == 1` and zero `TextSpan` rebuilds when source text is unchanged.
2. `test_in_code_scrubber_logarithmic_hz_drag_and_gui_knob_mirroring`: Drag `InCodeScrubberSpan` on `cutoff: 400.hz` by `+75px`; assert logarithmic frequency mapping updates source to `~1600.hz`, dispatches live `AudioCommand::UpdateParam`, and updates the corresponding `TactileRotaryKnob` angle in the Device Rack within the same frame.
3. `test_track_selection_auto_switches_code_drawer_file_tab_and_scrolls_to_device`: With `Follow Active Track` enabled, select Track 3 (`03_chords`) and click its `Chorus` device card; assert Code Drawer switches active buffer to `tracks/03_chords.tona` and scrolls to the `Chorus` declaration span.
4. `test_touch_autocomplete_surfaces_stdlib_presets_and_module_params`: Place caret inside `LadderFilter { c| }`; assert `get_touch_completions` returns `cutoff:` with `min: 20.0, max: 20000.0, unit: "hz"` as the top completion item.
