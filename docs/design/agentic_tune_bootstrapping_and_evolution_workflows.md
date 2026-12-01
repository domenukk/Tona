# Autonomous Agentic Tune Bootstrapping, `stdlib` Orchestration & Private Cue-Bus A/B Evolution Workflows

**Status:** Canonical Specification (`Track Group AB` & `Track Group V` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonalang/src/agent_bootstrap.rs`, `crates/tonalang/src/agent_tools.rs`, `crates/tonalang/src/stdlib/`, `crates/tonalang/prompts/`, `tona/lib/src/features/bootstrap/`
**Related Docs:** [`realtime_collaboration_presence_comments_and_agent.md`](./realtime_collaboration_presence_comments_and_agent.md), [`multi_file_modular_tonalang_workspace.md`](./multi_file_modular_tonalang_workspace.md), [`synced_visualizations_multichannel_outs_and_punchin_fx.md`](./synced_visualizations_multichannel_outs_and_punchin_fx.md)

---

## 1. Executive Vision: From Toy Chatbot to Studio-Grade AI Co-Producer

In Tona Studio, the autonomous **AI Co-Producer (`@Agent`)** is built directly on the Rust compiler, `crates/tonalang/stdlib/**/*.tona` (44 level-matched instrument presets + 6 calibrated drum kits), `AudioAnalyzer` mastering gates (`scripts/analyze_audio.py` / `tona-render --analyze`), `md-tmpl` strongly-typed templates, and `#[llm_tool]` AST surgery tools.

This enables three high-velocity agentic workflows that work **live on the fly during single-user or multi-user sessions**:

1. **Zero-Shot Multi-File Workspace Bootstrapping (`AgentBootstrapper`)**: Converts a natural-language musical brief or reference vibe into a complete, studio-mastered multi-file workspace (`main.tona` + `tracks/01_drums.tona` .. `tracks/05_fx.tona` + `VideoOut` GPU visual scene) using real `stdlib` instruments, verified automatically against True Peak, LUFS, Crest Factor, and Phase Correlation gates before presenting to the user.
2. **In-Flight Parametric Style Mutation Sliders (`AgentMutationPanel`)**: 5 real-time musical macro sliders (`Humanize / Pocket`, `Harmonic Tension`, `Voice-Leading & Strum`, `Euclidean Rhythmic Density`, `Syncopation / Funk`) that rewrite and audition variations of any selected track or section on the fly.
3. **Non-Destructive Private Cue-Bus A/B Auditioning (`⏮ Before / ⏭ After` on `Outputs 3/4`)**: Every agent proposal renders a warm-pre-rolled (`seek_to_beat_warm`) `Before` vs. `After` audio buffer routed to the producer's private **`CueMonitorStereo (Outputs 3/4)`** headphone bus so collaborators can audition AI changes during a live jam without disrupting the main room mix (`Outputs 1/2`)!

```
+--------------------------------------------------------------------------------------------------------------------+
|                              AUTONOMOUS AI CO-PRODUCER & BOOTSTRAPPING PIPELINE                                    |
+--------------------------------------------------------------------------------------------------------------------+
| 1. MUSICAL BRIEF + DYNAMIC MODEL DISCOVERY (`GET /v1/models` -> `coproducer_system.tmpl.md`)                       |
|    "126 BPM French Touch / Baroque Complextro in F# Minor with harpsichord mordents & sidechained justice basses"  |
+--------------------------------------------------------------------------------------------------------------------+
| 2. `stdlib` CATALOG SELECTION & MULTI-FILE WORKSPACE GENERATION (`crates/tonalang/src/agent_bootstrap.rs`)      |
|    - `tracks/01_drums.tona`:     `use "stdlib/drums/kits.tona" { kit_french_electro }` + transient-shaped punch        |
|    - `tracks/02_sub_bass.tona`:  `use "stdlib/instruments/reese_sub.tona"` + `drums.kick > duck.sidechain`             |
|    - `tracks/03_chords.tona`:    `use "stdlib/instruments/harpsichord_baroque.tona"` + `.voice_lead()`                 |
|    - `tracks/04_lead_arp.tona`:  `use "stdlib/instruments/moog_lead.tona"` + continuous section cutoff handoffs        |
|    - `main.tona`:                Imports, return busses (`space_reverb`, `tape_delay`), `VideoOut`, `arrange [...]`  |
+--------------------------------------------------------------------------------------------------------------------+
| 3. CLOSED-LOOP COMPILER, MIX-TOPOLOGY & STUDIO-GRADE AUDIO VERIFICATION GATE                                       |
|    - Compiles multi-file AST (`0` syntax/type errors, `0` unknown param drops)                                     |
|    - Runs `lint_mix_topology`: verifies sidechains, `keyboard_pan: 0` on mono leads, continuous section filters    |
|    - Renders headless preview via `AudioRuntime` & checks `AudioAnalyzer`:                                         |
|      True Peak <= -1.0 dBTP | Integrated LUFS -11..-14 | Laptop/Phone Crest <= 16.5 dB | Phase Corr >= +0.25       |
+--------------------------------------------------------------------------------------------------------------------+
| 4. PRIVATE CUE-BUS (`Outputs 3/4`) A/B AUDITION PILL & ATOMIC AST COMMIT                                           |
|    - Producer clicks `[ 🎧 Audition After (Cue) ]` or `[ ⏮ Compare Before ]` in headphones                         |
|    - Clicking `[ ✔ Accept & Commit ]` applies `WorkspaceSurgicalEdit` across `tracks/*.tona` with 2ms crossfade      |
+--------------------------------------------------------------------------------------------------------------------+
```

---

## 2. Studio-Grade Sound Design Laws Enforced by `AgentBootstrapper`

Based on empirical findings across Tona's 55-minute master epos (`examples/prometheus_lattice/`) and `stdlib` catalog calibration:

1. **Always Use Calibrated `stdlib` Instruments & Kits First (`crates/tonalang/stdlib/`)**:
   - Instead of emitting bare uncalibrated `PolySynth { waveform: #saw }` declarations (which sound static and lack velocity-to-cutoff articulation), `AgentBootstrapper` queries `stdlib::catalog` (`44` level-matched `-20 dBFS RMS` instruments and `6` drum kits) and overrides musical parameters (`vel_to_cutoff: 28.0`, `vel_curve`, `filter_adsr`, `vibrato_rate`, `keyboard_pan: 0` for solo leads).
2. **Zero-Discontinuity Section Filter Handoffs**:
   - Never use abrupt per-step `cutoffs:` locks on sustained pads or `TransientShaper` extreme negative attacks; use smooth section-level exponential curves `filter.cutoff(from: f_a, to: f_b, curve: #exp)` enforcing $f_{\text{end}}(\text{Section } k) == f_{\text{start}}(\text{Section } k+1)$ so section boundaries have `0.00 discontinuities/sec`.
3. **Small-Speaker (Laptop & Phone) Translation Gate (`Crest <= 16.5 dB`)**:
   - Every bootstrapped bassline includes upper-harmonic saturation/drive (`150–400 Hz` overtones) so bass lines remain audible on phone speakers below `100 Hz` roll-off, and breakdown sections maintain a warm pad/rhodes/heartbeat floor so global post-HPF Crest Factor passes `[OPTIMAL]` on Laptop and Phone profiles.

---

## 3. Direct `agy-bridge` / `flm-agent` Co-Producer Architecture (Replacing Over-Engineered Style Mutator & Staged Diff Chrome)

Earlier iterations (`M7.1`–`M7.5`) over-complicated the Co-Producer UI (`AiCoProducerDrawer` + `AgentMutationPanel` + `ProposedAgentDiffCard`) with 5 artificial task-mode pills (`Compose`, `Sound Design`, `Mix & Master`, `Arrange`, `Fix Errors`), a 5-slider "Style Mutator" panel (`Humanize & Groove`, `Harmonic Tension`, `Strum & Flam`, `Euclidean Density`, `Syncopation & Push`), duplicate `@agent` input bars, and a manual staged diff-card approval workflow (`propose_workspace_edit` -> `Audition` / `Apply` / `Reject`).

In the streamlined Co-Producer architecture:

1. **Single Direct Agent Backend (`agy-bridge` now, `flm-agent` drop-in via `CoProducerChatClient`)**:
   - The Co-Producer drawer is a clean, single-input chat connected directly to `StreamingCoProducerSession` (`crates/tonalang/src/agent_streaming.rs`) over `agy-bridge` (or `flm-agent`).
   - Zero artificial task-mode pills, zero hardcoded quick-prompt pills, and zero separate 5-slider "Style Mutator" sub-panels.
2. **Direct Tona Editing & Audio Listening Tools (`crates/tonalang/src/agent_tools/`)**:
   - `list_workspace_files` / `read_workspace_file`: Inspect `.tona` files and AST structure across `main.tona` and `tracks/*.tona`.
   - `edit_workspace_file`: Directly edit `.tona` line ranges in the active workspace (`tona_fmt` + strict zero-error compile check + immediate revision increment `self.rev += 1`).
   - `listen_workspace_audio`: Render the workspace audio and run the full `analysis::listening::build_listening_report` + `AudioAnalyzer` pass (returning integrated LUFS, peak dBFS, stereo correlation, per-section part audibility/masking, harmonic clashes, Plomp-Levelt roughness, and advisory mix/arrangement findings so the agent can listen to and verify its own edits in closed loop).
   - `query_module_registry` / `get_arrangement_and_mix_summary`: Discover registered synths, effects, and `stdlib` presets.

---

## 4. `md-tmpl` + `#[llm_tool]` Multi-File Agent Architecture

All LLM prompts live in `crates/tonalang/prompts/*.tmpl.md` (`coproducer_system.tmpl.md`, `coproducer_user_turn.tmpl.md`) with `untrusted str` sanitization on all user/peer text and `.tona` code buffers. All tools in `crates/tonalang/src/agent_tools.rs` use `#[llm_tool]` with strict single-paragraph caveman descriptions (`<= 700` bytes, every required parameter backticked):

1. `search_dsp_modules`: ``Search registered DSP modules, parameter ranges, and calibrated stdlib presets by `query` keyword.``
2. `inspect_studio_graph`: ``Parse workspace `code` and return multi-file AST nodes, routing wires, sections, and diagnostics.``
3. `get_scale_notes`: ``Compute diatonic scale pitches, bass roots, and voice-led chord progressions for `root`, `scale`, and `octave`.``
4. `lint_mix_topology`: ``Audit workspace `code` for frequency masking, missing sidechains, filter cutoff jumps, and phase traps.``
5. `compile_tonalang`: ``Compile candidate Tona `code` and return syntax diagnostics, node count, and scheduled event count.``
6. `surgical_edit_param`: ``Update parameter `param_name` on node `node_id` to `new_value` in Tona `code`.``
7. `render_ab_audition_diff`: ``Render warm-pre-rolled `before` and `after` audio preview buffers across `[start_beat .. end_beat]` for `candidate_code` and return LUFS/Crest/Peak metrics.``
8. `submit_composition`: ``Submit verified Tona `code` with `summary`, `thought`, and `explanation` after passing compilation and audio lint gates.``

---

## 5. Verification & Quality Gates

1. `test_agent_bootstrap_4_genres_compile_and_pass_100_100_device_translation_gate`: Run `AgentBootstrapper` across 4 genre archetypes; assert each generated multi-file workspace compiles with `0` warnings, uses calibrated `stdlib` instruments, and achieves `PASSED (Studio Grade)` (`True Peak <= -1.0 dBTP`, `Crest <= 16.5 dB`, `Phase >= +0.25`).
2. `test_style_mutation_sliders_rewrite_ast_and_preserve_comments`: Sweep `Harmonic Tension` from `0%` to `80%` and `Euclidean Density` from `4` to `7` on `tracks/03_chords.tona` and `tracks/01_drums.tona`; assert surgical AST rewrites apply `.voice_lead()` and `x(7, 16)` while preserving 100% of file comments and compiling in `< 200 µs`.
3. `test_agent_ab_audition_diff_routes_to_private_cue_bus_with_warm_preroll`: Generate an agent proposal at Bar 9 (`Beat 32.0..40.0`); assert `render_ab_audition_diff` uses `seek_to_beat_warm(32.0, 2.0)` and clicking `Audition After` routes audio strictly to `CueMonitorStereo (Outputs 3/4)`.
