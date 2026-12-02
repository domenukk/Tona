# Milestone M14 — Optimal SOTA Studio Polish, Canonical Presets & Single-Engine Convergence

Status: authoritative specification for `TODO.md` milestone `M14`. Extends
[`studio_concept.md`](./studio_concept.md),
[`core_sync_persistence.md`](./core_sync_persistence.md), and
[`tona_frontend_lane_workspace.md`](./tona_frontend_lane_workspace.md).

---

## 1. Visual & Architectural Audit of Post-M13 Golden Captures (`2026-10-18`)

Inspection of the freshly rendered `2026-10-18` studio golden captures (`test/goldens/01..19_*.png`, `regression_01..06_*.png`, `desktop_1280x900_studio.png`, `tablet_820x1180_studio.png`) and the post-`M13` codebase (`crates/tonalang`, `crates/tona-studio-core`, `tona`) revealed eight high-impact visual, ergonomic, and architectural defects that prevent a 100% optimal studio experience:

| ID        | Defect Observed in `2026-10-18` Golden Captures & Codebase                                                                                                   | Exact Root Cause (`file:line`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| :-------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **M14.1** | **`14000%` Knob Readout on `1. DrumMachine` (`12_ai_coproducer_agent_modes_and_tool_trace.png`)**                                                            | `DeviceCardData.fromEntry` (`hardware_device_rack_strip.dart:77-94`) indexes `slotLensValues[idx]` positionally against `entry.params[idx]`. When `entry.params[0]` holds `140.0` (`decay: 140.ms`) while `slotLensValues[0]` is `punch` (`minVal: 0.0, maxVal: 1.0, unit: ""`), `p.value (140.0) <= matchedSpec.max (1.0)` fails and the `else` branch pairs `p.value = 140.0` with `punch`'s unitless `0..1` spec, formatting `(140.0 * 100).round()% = "14000%"`.                                              |
| **M14.2** | **3rd Knob (`cutoff 1.8...`) Sliced in Half in `340px` Bottom Split Pane (`12`, `14`, `19`)**                                                                | `BottomDetailTray._buildShellEmbeddedBody` (`bottom_detail_tray.dart:615-618`) mounts `HardwareDeviceRackStrip(compactSplitPane: true)` in a `340px` left pane. `_buildDeviceCard` (`hardware_device_rack_strip.dart:917-920`) renders a `96px` `DeviceCardMiniVisualizer` plus `take(3)` knobs (`3 * 58px = 174px`) plus card margins and `+` insert button (`> 340px`), slicing the 3rd knob at the divider.                                                                                                    |
| **M14.3** | **All 13 Built-In Presets (`crates/tonalang/src/presets.rs` & `presets/showcase.rs`) Use Legacy Appendix B Syntax**                                          | `presets.rs:58-104` still emits `let kick = DrumMachine { type: #kick, ... }`, `let filter_moog = LadderFilter { ... }`, and `kick > drum_comp > sub_mono` instead of canonical `SPEC.md` syntax (`kick = Drum(#kick, ...)`, `.lpf(...)`, `mix { }`, `song { }`).                                                                                                                                                                                                                                                 |
| **M14.4** | \*\*Removed Appendix B Tokens (`track`, `stage`, `:=`, `                                                                                                     | >`) & Legacy Stem Tabs (`drums`, `bass`, `chords`) Leak Into Code Editor (`12`, `regression_05`)\*\*                                                                                                                                                                                                                                                                                                                                                                                                              | `TouchAutocompleteBar.build` (`tona_code_editor_ribbons_part.dart:223-229`) filters `controller.completions` only when `item.kind == 'variable'`, letting `'track'`, `'stage'`, `':='`, `' | >'`pass through from`\_completions`, while legacy stem tabs (`drums`, `bass`, `chords`) remain in test/fallback tab lists when undeclared in the script. |
| **M14.5** | **Piano Roll Header Bar Clips 2nd Sequence Pill (`sub_rumbl...`) and Right Chord Stamp (`Stamp m...`) (`14`, `16`, `19`)**                                   | `PianoRollTouchStudio._buildSequenceHeaderBar` (`piano_roll_and_drums_panel.dart:368-540`) places all sequence selector pills and 14+ action/stamp buttons in a single overflowing horizontal strip without compacting chord stamp pills or constraining multi-sequence selector pills inside the split-tray width.                                                                                                                                                                                               |
| **M14.6** | **Left Browser Category Strip Clips `[Bass]` (`19`) & Catalog Mixes Raw Rust Struct Names (`Wavetablesynth`, `ClapSynth`, `HiHatSynth`) (`14`, `16`, `19`)** | `LeftCollapsibleBrowser._buildCategoryPills` (`left_collapsible_browser.dart:627-680`) overflows the `236px` browser column on the 5th pill (`[Bass]`), and `_buildDynamicCatalog` (`lines 260-310`) displays raw CamelCase Rust module identifiers (`Wavetablesynth`, `ClapSynth`, `DrumMachine`, `HiHatSynth`, `KickSynth`, `ModalSynth`, `SnareSynth`) instead of human-readable display titles (`Wavetable Synth`, `Clap Synth`, `Drum Machine`, `Hi-Hat Synth`, `Kick Synth`, `Modal Synth`, `Snare Synth`). |
| **M14.7** | **Track Header Row 1 Truncates `7. sub_r...` / `8. acid_3...` (`14`) & Mobile `390x844` Sampler Chop Shows Raw `.tona` Assignment String (`17`)**            | In `TimelineIntegratedTrackHeader` (`track_header_column.dart:411-480`), `[💬] [R] [M] [S] [A]` occupies `96px` on Row 1 next to the track name inside the `168px` track column; and on mobile (`17_phone_390x844_compact_mpc_and_sampler_chop.png`), `SamplerChopStudioPanel` clips `SLICE 12..15` vertically and truncates the header when rendered inside a `390x844` portrait viewport.                                                                                                                       |
| **M14.8** | **Duplicate `SPEC.md` Copies (`docs/SPEC.md`, `docs/design/spec_proposal.md`) & Dual Intent-Lowering Paths (`tona_studio_core` vs `ffi_studio_events`)**     | `docs/SPEC.md` and `docs/design/spec_proposal.md` duplicate `crates/tonalang/SPEC.md`, and `crates/tonalang/src/ffi_studio_events/` duplicates intent lowering already implemented in `crates/tona-studio-core/src/intents/` + `crates/tonalang/src/workspace/lanes.rs`.                                                                                                                                                                                                                                          |

---

## 2. Detailed Specifications (`M14.1`–`M14.8`)

### 2.1 `M14.1`: Name-Matched `DeviceCardData.fromEntry` Parameter Resolution (Zero `14000%` Mismatches)

In `tona/lib/src/features/studio/hardware_device_rack_strip.dart` (`lines 67-120`):

1. Never pair `entry.params[idx]` (`p.value`) with `slotLensValues[idx]` (`lv`) when `lv.numericValue != null && (lv.numericValue! - p.value).abs() > 1e-4`.
2. When `slotLensValues` is non-empty for the device slot, build `DeviceCardParam` entries directly from `slotLensValues` (using `lv.numericValue ?? spec.defaultValue` as the authoritative parameter value and matching `spec` via `_findSpecByNameOrAlias(specs, lv.paramName)`).
3. Clamp unitless percentage display in `_formatParamValue` so parameters whose `unit` is `'ms'`, `'s'`, `'hz'`, `'khz'`, `'db'`, or `'st'` (or whose value exceeds `2.0` on a `0..1` spec) are formatted with their physical unit rather than `(val * 100).round()%`.

### 2.2 `M14.2`: Unclipped `compactSplitPane` Device Cards in the `340px` Bottom Split Tray

In `tona/lib/src/features/studio/hardware_device_rack_strip.dart` (`lines 890-960`):

1. When `compactSplitPane == true`:
   - Compact `DeviceCardMiniVisualizer` width from `96.0` to `64.0` (`compact: true`).
   - Display up to `2` primary knobs (`visibleParams = card.params.take(2).toList()`) per card so the visualizer (`64px`) + 2 knobs (`2 * 54px = 108px`) + card padding (`24px`) = `196px`, leaving ample room inside the `340px` split pane for the card and the trailing `+` insert button with `0` horizontal clipping.
   - Switching to the dedicated `Devices` tab (`compactSplitPane == false`) displays all device parameters and full `96px` visualizers.

### 2.3 `M14.3`: Migrate All 13 Built-In Studio Presets (`presets.rs` & `showcase.rs`) to Canonical `SPEC.md` Syntax

In `crates/tonalang/src/presets.rs` and `crates/tonalang/src/presets/showcase.rs`:

1. Rewrite all 13 built-in studio presets (`concrete_monolith`, `apex_techno`, `poly_acid_303`, `euclidean_techno`, `cyberpunk_synthwave_arp`, `ambient_lydian_drift`, `pocket_sequencer_cyber_jam`, `titan_protocol`, `punch_in_circus`, etc.) into 100% canonical `SPEC.md` syntax:
   - Zero `let` / `synth` declaration prefixes (`kick = Drum(#kick, punch: 0.68, decay: 200.ms)`).
   - Method-chain effects (`.lpf(...)`, `.tape(...)`, `.chorus(...)`, `.reverb(...)`) and `Bus(...)` / `.duck(...)` instead of `{ ... }` constructors and `>` pipes.
   - Declarative `mix { }` and `song { }` blocks with `_` canonical rests and 2-space beat groups (`tona_fmt(code) == code`).
2. Verify all 13 presets pass `tona_fmt --check`, compile with `0` diagnostics (including `0` deprecation warnings), and achieve `PASSED (Studio Grade)` + `100/100` multi-device translation.

### 2.4 `M14.4`: Ban Removed Appendix B Tokens (`:=`, `|>`, `track`, `stage`) from `TouchAutocompleteBar` & Prune Non-Script Tabs

In `tona/lib/src/features/editor/tona_code_editor_ribbons_part.dart` and `tona_studio_controller_delegates.dart`:

1. Remove `_legacySectionAliases` (`track`, `stage`, `:=`, `|>`) from `TouchAutocompleteBar` and filter out `{':=', '|>', 'track', 'stage', '~>'}` from `controller.completions` in `TouchAutocompleteBar.build` and `_buildDynamicCompletionPool`.
2. Ensure `TonaCodeEditorPanel` file tabs strictly equal `['main.tona', ...declaredOrImportedLaneFiles]` with zero phantom `drums`/`bass`/`chords` tabs when those tracks do not exist in the active workspace.

### 2.5 `M14.5`: Responsive Piano Roll Header Bar Without Right-Edge Clipping (`piano_roll_and_drums_panel.dart`)

In `tona/lib/src/features/sequencer/piano_roll_and_drums_panel.dart` (`lines 348-550`):

1. When `panelW < 1100.0` (such as inside the right split pane of `BottomDetailTray` or on `820x1180` Tablet), collapse the 3 individual `Stamp m9` / `Stamp maj7` / `Stamp sus4` buttons into a single compact `Stamp ▾` (`Key('piano_roll_chord_stamp_menu_btn')`) popup/cycle pill (while keeping individual `piano_roll_stamp_m9_btn` keys reachable or compact `'m9'`/`'maj7'`/`'sus4'` pills without `'Stamp '` prefix so all pills fit inside `panelW` with `>= 8px` right margin).
2. Format multi-sequence selector pills concisely (`sub_rumble · #intro` -> `sub_rumble`) when `sequences.length > 1 && isMedium` so no sequence pill truncates mid-word (`sub_rumbl...`).

### 2.6 `M14.6`: Human-Readable Module Display Titles & Unclipped Category Strip in `LeftCollapsibleBrowser`

In `tona/lib/src/features/browser/left_collapsible_browser.dart`:

1. Add a canonical display-title formatter `formatModuleDisplayName(String rawName)` mapping CamelCase module identifiers to clean studio names (`WavetableSynth`/`Wavetablesynth` -> `'Wavetable Synth'`, `ClapSynth` -> `'Clap Synth'`, `DrumMachine` -> `'Drum Machine'`, `HiHatSynth` -> `'Hi-Hat Synth'`, `KickSynth` -> `'Kick Synth'`, `ModalSynth` -> `'Modal Synth'`, `SnareSynth` -> `'Snare Synth'`, `Fm` -> `'FM Synth'`, `PolySynth` -> `'Poly Synth'`).
2. Tighten `_buildCategoryPills` horizontal padding (`padding: EdgeInsets.symmetric(horizontal: 6.0)`) and font size (`10.5px`) so `[All] [Synths] [Drums] [Keys] [Bass]` fits unclipped inside the `236px` left browser column.

### 2.7 `M14.7`: Full-Width Track Header Titles (`track_header_column.dart`) & Unclipped Mobile `390x844` Sampler Chop (`sampler_chop_panel.dart`)

1. In `TimelineIntegratedTrackHeader` (`track_header_column.dart:411-520`), move the compact `[R] [M] [S] [A]` button group onto Row 2 alongside the horizontal volume bar (or compact `[R][M][S][A]` to `15px` pills with `2px` spacing) so Row 1 gives the track number and name (`7. sub_rumble`, `8. acid_303`) `>= 110px` of unobstructed width (`0` mid-word ellipsis on 12-char track names).
2. In `SamplerChopStudioPanel` (`sampler_chop_panel.dart`), wrap the mobile portrait (`< 480px`) body in a single smooth vertical `SingleChildScrollView` / compact flex layout so all 16 slice pads (`SLICE 0..15`) and clean Title Case labels (`Transient`, `Chop Mode`, `Warp`, `Slice Pads (16)`) render without bottom clipping.

### 2.8 `M14.8`: Single-Source `SPEC.md` & Unified `tona_studio_core` Intent Lowering

1. Keep `crates/tonalang/SPEC.md` as the sole normative specification file, removing duplicate copies (`docs/SPEC.md` and `docs/design/spec_proposal.md`) and updating `grammar_spec_conformance_test.rs` to assert `test_spec_has_no_copies`.
2. Route `crates/tonalang/src/ffi_studio_events/` domain mutations through `crates/tona-studio-core/src/intents/` + `crates/tonalang/src/workspace/lanes.rs` so native FFI, Web Worker WASM, and `tona-server` execute one unified intent-lowering implementation.

---

## 3. Milestone `M17` — Radical Visual Simplification, De-Boxing & Clean Borderless Studio Layout

To make the overall studio design as simple and clean as possible (eliminating card-in-card nesting, walls of rectangular boxes around static text labels, and duplicate/crowded bars while preserving 100% of `scripts/lint_hygiene.py` and existing widget keys):

### 3.1 `M17.1`: Clean Borderless Top Header, Info HUD, Left Browser Rows, & 32px Arrangement Ruler Left Column (`live_studio_app_shell.dart`, `live_studio_top_header*.dart`, `left_collapsible_browser*.dart`, `center_arrangement_timeline_tracks_part.dart`, `arrangement_clip_painters.dart`)

1. **Top Header & Info HUD De-Boxing (`live_studio_top_header.dart`, `live_studio_top_header_controls_part.dart`, `live_studio_app_shell.dart`)**:
   - De-box static readouts (`top_bar_project_title_badge`, `_buildPillFrame`, `top_bar_bpm_scrubber_box`), inactive toolbar icon buttons (`_buildHeaderIconButton`, `top_bar_preset_selector_box`, `top_bar_command_palette_button`, `_buildPreferencesButton`, and inactive states of `top_bar_click_button`, `top_bar_snap_button`, `top_bar_independent_audition_toggle`, `top_bar_community_chat_badge`, `toggleCoProducerButtonKey`, `_buildPanelTabButton`, `_buildTransportIconButton`, and `_buildViewSegmentButton`), and the bottom Info HUD (`info_view_hud_status_badge`, `info_view_active_file_badge`) by using transparent backgrounds (`Colors.transparent`) and transparent hairline borders (`Border.all(color: Colors.transparent, width: 0.8)`) when inactive/static, highlighting only active/playing states.
   - In `live_studio_app_shell.dart` (`_buildCenterAndBottomZones`), when `showCenterCodeDrawer == true` (`<> Code` view mode active in center stage), hide the bottom splitter and `BottomDetailTray` (`!controller.dockingEngine.isBottomCollapsed && !showCenterCodeDrawer`) so `<> Code` mode provides a clean, full-height Tona editor without a duplicate bottom tray underneath.
2. **Left Browser De-Boxing (`left_collapsible_browser.dart`, `left_collapsible_browser_cards_part.dart`)**:
   - Eliminate 5-boxes-per-row nesting in `_buildItemRow`: make idle `browser_item_row_${item.id}`, `browser_item_name_badge_${item.id}`, `browser_item_category_badge_${item.id}`, `browser_audition_${item.id}`, `browser_add_${item.id}`, `browser_header_title_badge`, and `browser_collapse_btn` borderless (`color: Colors.transparent`, `Border.all(color: Colors.transparent, width: 0.8)`).
3. **Arrangement Timeline Ruler & Clip Header Simplification (`center_arrangement_timeline_tracks_part.dart`, `arrangement_clip_painters.dart`)**:
   - Compact `_buildRulerLeftColumn` height from `60.0` to `32.0` (matching the 32px `TimelineRulerAndMarkers` height and eliminating the 28px empty black void below the bar ruler) by placing `timeline_scrub_ruler_header_badge` (`▶ 1.1`) and `timeline_add_marker_header_btn` (`+Cue`) side-by-side in a single `32.0px` row, and de-box `timeline_scrub_ruler_header_badge`, `timeline_add_marker_header_btn`, `timeline_master_tempo_badge`, `timeline_time_signature_badge`, and clip header inner badges (`clip_polymeter_badge_*` and clip micro-action buttons) with `color: Colors.transparent` and `Border.all(color: Colors.transparent, width: 0.8)`.

### 3.2 `M17.2`: Clean Borderless Bottom Detail Tray, Device Rack Knob/Card Labels, Right Inspector Form Labels, & AI Co-Producer Header (`bottom_detail_tray.dart`, `hardware_device_rack_strip_cards_part.dart`, `device_rack_controls.dart`, `live_studio_right_inspector*.dart`, `visualizers_collab_and_agent_panel.dart`)

1. **Bottom Detail Tray De-Boxing (`bottom_detail_tray.dart`)**:
   - De-box inactive tab buttons (`_buildCanonicalTabButton`, `_buildInlinePatternSubPill`, `_buildAuxiliaryWorkbenchPill`), `bottom_detail_active_context_pill` (`Target: <track>`), and `_buildCollapseButton` when inactive/static using `color: Colors.transparent` and `Border.all(color: Colors.transparent, width: 0.8)`.
2. **Device Rack Card-in-Card De-Boxing (`hardware_device_rack_strip_cards_part.dart`, `device_rack_controls.dart`)**:
   - De-box static inner badges inside device cards (`device_card_slot_badge_*`, `device_card_title_badge_*`, `device_knob_label_badge_*`, `device_knob_value_badge_*`, `device_rack_empty_title_badge`, `device_rack_empty_subtitle_badge`, and inactive `device_rack_track_select_badge_*`) with `color: Colors.transparent` and `Border.all(color: Colors.transparent, width: 0.8)` so device cards present rotary knobs with clean typography underneath instead of nested boxes.
3. **Right Inspector & AI Co-Producer De-Boxing (`live_studio_right_inspector.dart`, `live_studio_right_inspector_clip_part.dart`, `visualizers_collab_and_agent_panel.dart`)**:
   - De-box static section headers, field labels, stat titles, and inactive tabs in `LiveStudioRightInspector` and `AiCoProducerDrawer` (`color: Colors.transparent`, `Border.all(color: Colors.transparent, width: 0.8)`) so form labels and drawer headers read as clean typography rather than nested boxes.
