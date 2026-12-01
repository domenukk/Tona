# Tona SPEC review

Companion to the historical `spec_proposal.md` draft (landed in
[`crates/tonalang/SPEC.md`](../../../crates/tonalang/SPEC.md)). Working tree of 2026-10-05.
I did not change any repo file.

Evidence sources:

- `spec_probe/gap_report.md`: construct-by-construct probes run with
  `target/debug/tona-render`. Individual probe files were scratch and are not kept.
- `spec_probe/ui_codegen_inventory.md`: what each UI gesture writes, with
  Dart/Rust file:line.
- `spec_probe/examples/`:
  - `tut.tona`: the Part I tour song. It renders audibly at about -10 LUFS today.
  - `ex1.tona`, `ex2.tona`, `ex3.tona`: the old SPEC §14 examples.
  - `bus.tona` and `nobus.tona`: the Bus silence repro.

Path abbreviations:

- `VS` = `crates/tonalang/src`
- `SPEC` = `crates/tonalang/SPEC.md` (992 lines)
- `COL` = `tona/lib/src/core/bridge/tona_studio_collab_tracks_part.dart`
- `ARR` = `…/tona_studio_arrangement_part.dart`
- `CRV` = `…/tona_studio_interactive_curves_part.dart`
- `SMP` = `…/tona_studio_sampler_part.dart`
- `EVT` = `VS/ffi_studio_events.rs`
- `STS` = `VS/ffi_studio_state.rs`
- `WSX` = `VS/ffi_workspace_ext.rs`
- `LFX` = `VS/lens/arrangement_and_fx.rs`

---

## A. Audit findings

### A1. The SPEC promises behaviour the engine does not deliver

| #   | Finding                                                                                                             | Evidence                                                                                                                                                                                                                                                                                                                                                                              |
| --- | ------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---- | ------------------------------- |
| 1   | **Any `Bus(...)` silences the whole render.** All three §14 examples are affected: ex1 and ex3 render at -120 LUFS. | Error `[compile_topology] Missing target port 'in'`. Minimal repro: `spec_probe/examples/bus.tona` vs `nobus.tona`. The SPEC uses `Bus` at SPEC:22, 428, 562 and in ex1/ex3.                                                                                                                                                                                                          |
| 2   | **Top-level patterns play once and never loop.** This breaks Law 6 (SPEC:43).                                       | A top-level 16-step `kick [...]` gives 4 events in a 16-beat song, and bars 2–4 are silent. Inside a section the same pattern loops (32 events / 8 bars). Probes `loop_16step_8s` and `loop_4step_8s`.                                                                                                                                                                                |
| 3   | **`meter:` never changes bar length.**                                                                              | `beats_per_bar` is set (`VS/evaluator/statements.rs:708`, `values.rs:350`), but the code that converts bars to beats always uses 4: `.bars` is `n * 4.0` (`VS/evaluator/expressions.rs:288,331`), the `bars:` arg is `* 4.0` (`…/sections_and_instantiation.rs:209`), and the parser maps a bar to 16 steps (`VS/parser/patterns.rs:291`). Result: `meter: 3/4` + `2.bars` = 8 beats. |
| 4   | **Section `bpm:` only time-scales the patterns.** The section length and the reported BPM stay unchanged.           | `sections_and_instantiation.rs:173-179`. Probe `s_odd_args`: 32 beats, BPM 120, 40 events.                                                                                                                                                                                                                                                                                            |
| 5   | **The "implicit ramp" (`lead.cutoff 4.khz`, SPEC:98) snaps exactly like `=`.**                                      | The probes `q_cut_low_noarrow` and `q_cut_low_snap` give the same events and the same -18.1 LUFS. There is no default-ramp code.                                                                                                                                                                                                                                                      |
| 6   | **`tempo:`, `key:` and `tuning:` are accepted silently and ignored.**                                               | They are missing from `GLOBAL_SETTING_KEYWORDS` (`VS/lexer.rs:150-172`) and fall through `_ => {}` (`VS/evaluator/statements.rs:850`). `tempo: 140` renders at 120 BPM. `tuning:` has no implementation (SPEC:235).                                                                                                                                                                   |
| 7   | **`cue #x` does nothing.**                                                                                          | `cue_section` is written at `statements.rs:837` and never read.                                                                                                                                                                                                                                                                                                                       |
| 8   | **Unknown names are not errors.**                                                                                   | Unknown methods only warn (`VS/evaluator/methods/mod.rs:810`). Unknown identifiers, unknown constructors (`NotAModule(...)` still plays), bad `scale:`, `groove:` or `kit:` values, and `#drop.fast()` are all silent. Unknown voices auto-provision a synth.                                                                                                                         |
| 9   | **The diagnostic codes in SPEC:777-795 do not exist in the compiler.**                                              | E002–E007 and W004 appear nowhere in `VS`. E001 and W001–W003 appear only in `VS/agent_tools.rs`.                                                                                                                                                                                                                                                                                     |
| 10  | **Constructs that are documented but broken.**                                                                      | `.map_velocity` gives events but -120 LUFS (`VS/evaluator/methods/array_transforms.rs:125-154`). `Cmaj7.drop2()` in a bare pattern gives 0 events. `G7.inv(2)` gives 1 event. `Warp` is silent. `resample(...)` fails with `@resample/resample_1 failed to load` (`expressions.rs:948`). `Looper(bars:)` and `.record()` are unrecognized and collapse the graph.                     |
| 11  | **Constructs that are documented but missing.**                                                                     | Array `.legato()` / `.staccato()`: the parser lists them (`VS/parser.rs:988-989`) but the evaluator has no arm. The macro rack `macro e = 0.5 -> {}` fails with `Unexpected token '->'`. `every 2.bars {}` without parens is not accepted.                                                                                                                                            |
| 12  | **Constructs that only parse; the evaluator ignores them with a warning.**                                          | `.filter_adsr`, `.slices([...])`, and `macro fill4 = ...` used as a pattern.                                                                                                                                                                                                                                                                                                          |
| 13  | **Assets used in SPEC examples are missing.**                                                                       | `@breaks/amen.wav` and `@vocals/...` (SPEC:452-455, §14.2) resolve to `tona://packs/breaks/...` NotFound, so ex2's `brk` is silent. A missing sample is only a runtime log line, not a diagnostic.                                                                                                                                                                                    |
| 14  | **Plugin mocks warn inconsistently.**                                                                               | `Plugin` and `Vst3` warn W011 "pass-through mock". `Clap` is the same mock with no warning.                                                                                                                                                                                                                                                                                           |
| 15  | \*\*`                                                                                                               | >` compiles silently with 0 events.\*\*                                                                                                                                                                                                                                                                                                                                               | `[…] | > lead.notes` produces nothing. |

### A2. The UI-generated clip and mix statements have little or no audible effect

| Statement the UI writes              | What it does                                                                                                          | Evidence                                                            |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| `kick.clip(id:, at:, dur:)`          | It writes node params that nothing reads. The pattern is not moved, and a placeholder C4 is added in an empty window. | `VS/evaluator/methods/sampler.rs:198-513` (placeholder at :436-462) |
| `.clip_fade(...)`, `.clip_mute(...)` | No audible change. If it acts at all, it acts on the window of whichever `.clip` line ran last.                       | gap_report rows 124 and 126                                         |
| `.clip_gain(...)`                    | Attenuates the **whole track**: -17.0 → -40.1 LUFS.                                                                   | `sampler.rs:318-319`                                                |
| `.automate(clip:, pt:, x:, y:)`      | No consumer. No parameter is named.                                                                                   | ui inventory §2                                                     |
| `master.tempo_ramp(bar:, ...)`       | The match key includes the bar value, so a drag appends one line per frame.                                           | `EVT:604-639`, key `STS:604-618`                                    |
| `<tid>_eq.band1(...)`                | Creates a phantom PolySynth.                                                                                          | `CRV:492-507`                                                       |
| Reverb mix knob                      | Writes `chorus.set(mix:)` when no lens exists.                                                                        | `SMP:635-652`                                                       |
| Unknown track id                     | Prepends a phantom `synth X: PolySynth {...}` or `let X = DrumMachine` at the start of the file.                      | `WSX:137-159`                                                       |

On the web build the audible output comes from the JS synth (`web/tona_audio.js`), which
has no clip concept. On native there is no audio driver (`docs/audits/2026-10-05/timeline.md` §2).

### A3. There are two text writers, and they disagree

- **Dart** `_appendOrReplaceStatementInScript` (`COL:190-245`):
  - searches bottom-up and replaces the last match
  - writes no `;`
  - always appends `.clip(at:` lines
- **Rust** `append_or_replace_statement_in_source` with `statement_match_key` (`STS:604-647`):
  - searches top-down and replaces the first match
  - always writes `;`
  - the key is the text up to the first comma, the second comma or the first paren, depending on the statement
- **Both** append at EOF when nothing matches. On the web build both run for the same gesture and race, so a split writes 4 lines.
- **Prefix collisions.** Matching is by prefix, so one key can hit other lines:
  - `#kick_c1` also matches `#kick_c1_L`, `_dup3` and `#kick_c10`
  - `pt: 1` also matches `pt: 10`
  - `kick.pan` also matches `kick.pan_lfo`
  - `kick.mute` also matches `kick.mute_*`
- **Consequence:** edits overwrite the wrong line.
- **Edits that already work in place** are the model to follow (`VS/lens/drums.rs:707-802`, `VS/lens/piano_roll.rs:752-884`, `LFX:807-923`, `VS/lens/values.rs:840-900`):
  - drum step toggles
  - piano-roll arrays
  - section resize and swap
  - value and tag scrub
- **`apply_value_scrub` has no span check.** It does not verify that the span still holds the expected literal, so a stale span corrupts the text.

### A4. The formatter breaks the SPEC's own layout rule

`tona-fmt` is idempotent, but it does not follow the grid rule (SPEC:167-181, §0.9 invariant 4 at SPEC:190):

- It collapses the two spaces between beat groups: `[o o x o  o o X o]` becomes `[o o x o o o X o]`.
- It removes the `=` column alignment.
- It de-indents pattern continuation lines and multi-line call arguments.

Reproduced on ex1–ex3 and on `tut.tona`. Code: `VS/formatter.rs`. Because the formatter
destroys beat columns, the UI's "1:1 grid token" claim (SPEC:190) cannot hold after a format.

### A5. The conformance test does not test behaviour

`crates/tonalang/tests/grammar_spec_conformance_test.rs`:

- **What it checks.** It extracts the SPEC code blocks and asserts only "no SEVERITY_ERROR" (L184).
- **Skipped blocks.** It skips every block that contains `…` or `≡` (L49), so §1.1, §12 and parts of §0.4 are untested.
- **Fallback harness.** On failure it retries inside a harness that pre-declares voices (L69-71), which can hide snippet failures.
- **Keyword test.** It checks that `tempo` and `tuning` _lex_ (L90-154), not that they do anything.
- **No behaviour checks.** There is no assertion on event counts, audibility or bar length.
- **Result.** The Bus silence (#1), the top-level looping bug (#2), meter (#3) and every parse-only construct pass the test.

### A6. Problems in the SPEC text itself

| #   | Problem                                                                                                                                                                                                                                                                                                                     | Where                                                                                      |
| --- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| 1   | Marketing tone and claims nobody measured: an emoji in the title, "$O(1)$" in four places, "Zero-Cost", and capitalised "Laws"                                                                                                                                                                                              | SPEC:1, 187, 190, 206, 735, 891-892, 908                                                   |
| 2   | Implementation detail inside the language spec: lens and autocomplete invariants, lexer disambiguation, the full parameter matrix, automix gain staging, the multi-target ABI, the CRDT protocol, CLI flags and the scene catalog                                                                                           | SPEC:183-225, 501-531, 582-598, 733-800, 868-914                                           |
| 3   | The CRDT protocol contradicts the studio design, which uses server-side OT                                                                                                                                                                                                                                                  | SPEC:880-896 vs `docs/design` studio concept §6                                            |
| 4   | The EQ is spelled two ways: `.eq(low:, mid:, high:)` vs the `low_gain` / `peak1_gain` / `peak2_gain` / `high_gain` table                                                                                                                                                                                                    | SPEC:484, 562, 761 vs SPEC:516                                                             |
| 5   | Kit voice names differ: `hat_c hat_o tom_lo` in §0.7 vs `#hat_closed #hat_open #tom` in §6                                                                                                                                                                                                                                  | SPEC:154 vs SPEC:406                                                                       |
| 6   | Contradictory ramp timing: "live: ramp to next bar" vs ramps that span the section                                                                                                                                                                                                                                          | SPEC:92-111, 260, 267                                                                      |
| 7   | `pickup` is described as its own construct but behaves exactly like `last`                                                                                                                                                                                                                                                  | SPEC:621-623; `sections_and_instantiation.rs:76`                                           |
| 8   | Two rests (`_` and `.`) while Law 1 promises one spelling per concept. The examples mix both; the UI writes `.`                                                                                                                                                                                                             | SPEC:170, 201, 330, 670                                                                    |
| 9   | Several synonyms per concept: `@8` / `@80%` / `@0.8`, `x?70%` / `x?0.7`, `in` / `over`, `~>` / `->`, `:3t` / `%N`, and `.play` / `.step` / `.notes` / `.melody`                                                                                                                                                             | SPEC:66-90, 105, 335, 358-359                                                              |
| 10  | The arrangement has no timeline representation. `arrange [...]` is a list, with no positions, per-track clips, markers, loop region or song-time lanes. This is why the UI falls back to EOF statement logs                                                                                                                 | SPEC:599-634                                                                               |
| 11  | No mixer representation: there are no faders, pans or sends as data, only `.send()`, `.mute()` and `.solo()` statements                                                                                                                                                                                                     | SPEC:555-598, 647                                                                          |
| 12  | No Perform-view model: no follow actions, launch quantize or live commands, and no rule that live actions stay out of the file                                                                                                                                                                                              | SPEC:635-650                                                                               |
| 13  | About 199 of 454 evaluator method and enum names are undocumented: declaration keywords (`synth`, `inst`, `fx`, …), section aliases (`verse`, `chorus`, …), extra globals (`time_sig`, `genre`, `play`, …), extra section args (`after`, `local_bars`, `secs`, `inherit`, …), operators (`<+>`, `<~`, `<`) and unit aliases | `VS/lexer.rs:44-172`, `VS/parser.rs:945-1012`; list in `spec_probe/undocumented_names.txt` |
| 14  | `docs/SPEC.md` must be byte-identical to `crates/tonalang/SPEC.md` (enforced by the conformance test), so there are two copies of one file                                                                                                                                                                                  | conformance test                                                                           |

---

## B. Removed or merged synonyms

The rule is one spelling per concept. Every removed spelling:

- is accepted for one release with a deprecation warning
- is rewritten by `tona-fmt` (`--fix`)
- appears in Appendix B of the proposed SPEC

| Removed                                                                                                                  | Canonical                                                                              | Why                                                                                                                                                                                                                                                            |
| ------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `.` rest, `.:4`                                                                                                          | `_`, `_:4`                                                                             | `_` is more legible on the step grid and never visually collides with decimal points (`0.8`), method dots (`.lpf`), or range dots (`25..41`). `tona-fmt --fix` and UI pattern mutators (`VS/lens/piano_roll.rs`, `VS/lens/drums.rs`) rewrite `.` rests to `_`. |
| `@8`, `@80%`, `!C3`, `~C3`                                                                                               | `@0.8`, `C3@1`, `C3@0.35`                                                              | One 0–1 velocity scale everywhere: steps, `.vel()` and the UI. `!` and `~` collide with other meanings (`~` slice reverse, `~>` glide).                                                                                                                        |
| `x?70%`, `?Eb3`                                                                                                          | `x?0.7`, `Eb3?`                                                                        | A postfix chance is consistent with the other modifiers, and the 0–1 scale matches velocity.                                                                                                                                                                   |
| `:1st` `:fill` `:odd` …                                                                                                  | `?1st` `?fill` `?odd`                                                                  | A condition is a kind of chance ("plays if"). `:` is kept for length only.                                                                                                                                                                                     |
| `:3t`, `%N`                                                                                                              | group `:length` (`[D3 E3 F3]:4`)                                                       | One mechanism: a group's length divides time. `%N` reads like modulo.                                                                                                                                                                                          |
| `~>` glide, `in` (ramp time), `curve: #exp`                                                                              | `->`, `over`, `over 8.bars #exp`                                                       | One arrow means "goes to", and it is the same in ramps, glides and cables.                                                                                                                                                                                     |
| `lead.cutoff 4.khz` (implicit ramp)                                                                                      | `lead.cutoff -> 4.khz` or `= 4.khz`                                                    | Today it is identical to `=`. A ramp should always be visible as `->`.                                                                                                                                                                                         |
| `bpm *2`, `bpm +5%`, `bpm =*2`, `bpm 140`                                                                                | `bpm = bpm * 2`, `bpm -> 140 over …`, `bpm: 140` (setting)                             | `bpm` becomes an ordinary parameter, plus one top-level setting.                                                                                                                                                                                               |
| `.play` `.step` `.notes` `.melody` `.degrees` `.chords` `.progression` `.riff` `.stab`                                   | `track [pattern]`                                                                      | All of them assign a pattern. The step type comes from the content. The drum and piano-roll lenses already rewrite brackets.                                                                                                                                   |
| `gates:` `vels:` `cutoffs:`, `.crescendo`, `.legato()`, `.staccato()`                                                    | `.gate([...])`, `.vel(a -> b)`, `lead.cutoff [...]`, `.gate(x)`                        | One transform per property. `.legato` and `.staccato` are missing today anyway.                                                                                                                                                                                |
| `.slice(a, b)` `.take` `.drop` on patterns, `euclid(k, n)`                                                               | `p[a..b]`, `x(k, n)`                                                                   | One slicing syntax. Euclid is a step modifier.                                                                                                                                                                                                                 |
| `section` / `sec` / `verse` / … keywords, `#x(8.bars)`, string section names                                             | `#x 8.bars { }`                                                                        | One section header. The UI already writes the hash form (`LFX:890-923`).                                                                                                                                                                                       |
| `pickup(d)`                                                                                                              | `last(d)`                                                                              | Same behaviour (`sections_and_instantiation.rs:76`).                                                                                                                                                                                                           |
| `arrange [...]`, `arrangement { }`, `perform { }`, `focus:`, `active:`, `cue`, `#x.fast(n)`, `transition(...)` statement | `song { }`, `live { }`, live `loop` / `play`, `speed:`, `transition:` header           | `arrange` has no positions or per-track clips; `song { }` (4 chars) and `live { }` (4 chars) pair cleanly with `mix { }` (3 chars). Focus and cue are live state and should not be saved. `.fast` on a tag is silent today.                                    |
| `let` / `const` / `synth X:` / `inst` / `fx` / `plugin` prefixes, `drums { }` / `drumkit`, `kit #x` statement            | `name = Ctor(...)`, `kit: #x`                                                          | There are three declaration forms today, plus the phantom ones the UI writes (ui inventory §4). One form makes renames and lookups trivial.                                                                                                                    |
| `tempo:`, `key:`                                                                                                         | `bpm:`, `root:` + `scale:`                                                             | They are silently ignored today.                                                                                                                                                                                                                               |
| `cut res dec att sus rel vol volume level amp duration len length`                                                       | `cutoff res decay attack sustain release gain dur`                                     | One parameter name each, which completion and lanes depend on.                                                                                                                                                                                                 |
| Units `sec secs bt st oct semitone dotted triplet m measures`, `75%`                                                     | `.s .beats .semitones .octaves`, `1/8t`, `0.75`                                        | One unit spelling. The formatter prints singular for 1.                                                                                                                                                                                                        |
| `.ladder` `.zdf` `.svf` `.filter(mode:)`                                                                                 | `.lpf` `.hpf` `.bpf` `.notch` with `type:`                                             | Users pick a response, then a flavour. One device name per response keeps paths like `lead.lpf.cutoff` stable.                                                                                                                                                 |
| `.chop`, `.slices([...])`, `~6`, `12^+5`                                                                                 | `.slice(#transients)`, `.slice([...])`, `6.rev`, `12(pitch: +5.semitones)`             | One slicer. Slice modifiers become ordinary step modifiers and locks. `.slices` does nothing today.                                                                                                                                                            |
| `Sampler { sample: }`                                                                                                    | `Sample("path", ...)`                                                                  | One constructor.                                                                                                                                                                                                                                               |
| `.send()` `.mute()` `.solo()` `.pan()` `gain_db()` statements                                                            | `mix { }` rows                                                                         | The mixer becomes a table: one row per strip, edited in place, with no EOF appends and no prefix collisions.                                                                                                                                                   |
| `.clip(...)`, `.clip_fade/_gain/_mute/_slip`, `.automate(clip:)`, `.envelope([...])`, `master.tempo_ramp(...)`           | `song { }` track rows, clip props and lanes                                            | None of them has a correct audible effect today (A2). The rows are addressed by `(track, start)`, so no ids are needed.                                                                                                                                        |
| `.set(key: v)`, top-level `x.param = v`, `.clone()`, `.lfo()` on a param, `.seq`                                         | the argument in the declaration, `x { ... }`, a cable or inline `Lfo`, `x.param [...]` | One home for a static value (the declaration), so a knob edits one argument.                                                                                                                                                                                   |
| `>` device pipes, `preset x = > a > b`, `[a b] > bus`, `kick.duck [a b]`                                                 | method chains, `preset x = .a().b()`, `Bus(a, b)`, `kick.duck(a, b)`                   | Pipes and chains duplicate each other, and inserting into a pipe leaves orphan declarations behind (`LFX:992-1019`). One device per line makes inserts single-line edits. `>` stays for signal taps (`kick > bass.compress.sidechain`).                        |
| `Plugin(...)`, `Mic`, `AudioIn`, `Oscillator`, `CvGate`, `DrumMachine`                                                   | `Clap` / `Vst3`, `Audio(in:)`, `Osc`, `CvOut`, `Drum` / `kit:`                         | One constructor per thing. Audio input lives on audio tracks.                                                                                                                                                                                                  |
| `scene:` aliases `palette:` `preset:`, `>> scene.stem(n)`, `stem1..8`                                                    | `scene:` / track content, `kick.env` features                                          | Shaders read tracks by name, so there are no numbered stems to keep in sync.                                                                                                                                                                                   |
| `import`, `from … import`, `as`                                                                                          | `use "file.tona"`                                                                      | One include form.                                                                                                                                                                                                                                              |
| `macro` for patterns, `\|>` `<~` `<+>`, `loop(…) { }`                                                                    | values, method chains, `every()` / `xN`                                                | Pattern macros do nothing today, and `\|>` compiles to nothing.                                                                                                                                                                                                |

---

## C. UI action → current text → proposed canonical text

General rules for every gesture:

- The UI sends one typed intent to Rust, which makes the smallest edit, formats it and applies it as one undo step.
- Dart never writes text.
- Nothing is appended at EOF.
- Identity is never an id string.

Positions are 1-based bars as shown on the ruler.

| UI action                                    | Current generated text (file:line)                                                                                                                          | Proposed canonical text                                                                                                                                             |
| -------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| First timeline edit in a file without `song` | n/a (clips are derived from sections and re-derived on load)                                                                                                | Insert once: `song {` / `    #intro` / `    #verse x2` … `}`, then apply the edit.                                                                                  |
| Move clip                                    | `kick.clip(id: #kick_intro, at: 4.25.beats, dur: 16.00.beats);` appended or prefix-replaced (`CRV:35-38`, `EVT:270-294`)                                    | Change the row position: `kick  17  #verse` → `kick  21  #verse`. If the clip came from a section row, insert the track row.                                        |
| Move section                                 | n/a (only section swap `LFX:807-844`)                                                                                                                       | Section row position: `#chorus` → `49 #chorus`.                                                                                                                     |
| Trim end                                     | `kick.clip(id: #kick_intro, at: 0.00.beats, dur: 12.00.beats)` (`ARR:681-682`; clamp throws past beat 31)                                                   | `kick  17  #verse  dur: 3.bars`. `dur:` is removed when it equals the content length.                                                                               |
| Trim start                                   | `….clip(id:, at: 2.00.beats, dur: 14.00.beats)` (`ARR:650-651`)                                                                                             | `kick  17+2.beats  #verse  from: 2.beats`.                                                                                                                          |
| Slip                                         | `kick.clip_slip(id: #kick_intro, offset: -0.50.beats);` (`ARR:717-718`, `EVT:333-336`)                                                                      | `from: 2.beats` on the row.                                                                                                                                         |
| Split at bar 33                              | 2 id-less Dart lines plus 2 Rust lines with `_L`/`_R` ids, all at EOF (`ARR:583-585`, `EVT:263-265`)                                                        | One row becomes two: `bass  25  #drop  dur: 8.bars` and `bass  33  #drop  from: 8.bars`.                                                                            |
| Duplicate / paste                            | `kick.clip(id: #kick_intro_dup3, at: 16.0.beats, dur: 16.0.beats);`. The prefix key later collides (`ARR:743-753`, `EVT:425-437`).                          | Insert `kick  33  #verse` (copying the source row's props). Overlapped clips: last placed wins.                                                                     |
| Delete clip                                  | absent                                                                                                                                                      | Remove the track row. For a section-row clip, write the rest row `kick  33  _`.                                                                                     |
| Copy / cut                                   | absent                                                                                                                                                      | Clipboard holds the row text. Cut = copy + delete.                                                                                                                  |
| Fade in / out                                | `kick.clip_fade(id: #kick_intro, fade_in: 1.25.beats, fade_out: 0.00.beats);` (`CRV:109-112`)                                                               | `fade_in: 1.beat` / `fade_out: 2.beats` on the row. Zero means the property is removed.                                                                             |
| Fade curve                                   | `kick.clip_gain(id:, gain: -3.0.db, tension: 0.40)` (`CRV:204-207`)                                                                                         | `fade_in: 1.beat #exp` (a curve tag after the duration, same as ramps).                                                                                             |
| Clip gain                                    | the same `clip_gain` line, which attenuates the whole track (`sampler.rs:318`)                                                                              | `gain: -3.db` on the row.                                                                                                                                           |
| Clip mute                                    | `kick.clip_mute(id: #kick_intro, muted: true);` (`CRV:249-250`, `EVT:404-406`)                                                                              | The bare word `mute` on the row.                                                                                                                                    |
| Clip rename / colour                         | absent                                                                                                                                                      | `name: "Hook B"` / `color: #teal` on the row.                                                                                                                       |
| Sample drop onto timeline                    | absent                                                                                                                                                      | `vox  33  "vox_take3.wav"`. Adds `vox = Audio()` if you drop onto a new lane.                                                                                       |
| Automation point add / move / delete         | `kick.automate(clip: #kick_intro, pt: 1, x: 0.50, y: 0.75, curve: #s_curve);` with no parameter named (`ARR:788-789`, `CRV:355-359`)                        | Section-relative (moves with the clip): `lead.cutoff 400.hz -> 4.khz over 8.bars` inside the section. Song-time: the lane row `lead.cutoff  49: 400.hz  57: 4.khz`. |
| Automation curve                             | `kick.automate(clip:, curve: #exp(0.6))` from 3 different curve vocabularies (`ARR:499-500`, `EVT:36-43`)                                                   | A curve tag on the point: `57: 4.khz #exp`. Tags: `#lin #smooth #exp #step` (default `#smooth`).                                                                    |
| Tempo node add / drag                        | `master.tempo_ramp(bar: 3.00, bpm: 128.0, curve: #s_curve);`, one new line per drag frame (`EVT:604-639`)                                                   | The `bpm` lane: `bpm  65: 132 #step`. Point identity is `(lane, position)`.                                                                                         |
| Time signature                               | metadata only                                                                                                                                               | The `meter` lane: `meter  33: 7/8` (planned with the meter fix).                                                                                                    |
| Marker / comment pin                         | metadata only (`EVT:640-662`)                                                                                                                               | `marker 33 "Vocals in"`. Review comments stay in the review system, not the text.                                                                                   |
| Loop brace                                   | absent (`toggleLoop` just seeks to 0)                                                                                                                       | `loop 49..57`. Disable: `loop 49..57 off`.                                                                                                                          |
| Knob (cutoff, res, drive, mix)               | a lens scrub, otherwise `lead.set(cutoff: 999.hz)` with an `?? 'lead'` fallback; for the reverb knob `chorus.set(mix:)` (`SMP:545-652`)                     | Edit the argument in the device call: `.reverb(mix: 0.3)` → `.reverb(mix: 0.45)`. Insert the argument if absent; remove it on reset to default.                     |
| EQ band drag                                 | `lead_eq.band1(freq: 120.hz, gain: 3.0.db)`, a phantom PolySynth (`CRV:492-507`)                                                                            | `.eq(low: +3.db, low_freq: 120.hz)` on the track's chain. Insert `.eq(...)` if there is none.                                                                       |
| ADSR handles                                 | `lead.adsr(attack: 62.ms, …)` starting from Dart defaults (`CRV:448-486`)                                                                                   | Arguments in the constructor: `Saw(attack: 60.ms, decay: 330.ms, sustain: 0.56, release: 460.ms)`.                                                                  |
| Waveform                                     | `lead.osc(wave: #square)`, which actually hits an LFO handler (`CRV:536-550`, `automation.rs:327`)                                                          | `Pulse()`, or `PolySynth(waveform: #square)`.                                                                                                                       |
| Device insert                                | `lead_chorus_2 = Chorus {}` plus a rewritten `>` pipe (`LFX:930-985`)                                                                                       | Insert one chain line: `    .chorus(mix: 0.3)`.                                                                                                                     |
| Device remove                                | deletes ` > fx_id` and leaves an orphan declaration (`LFX:992-1019`)                                                                                        | Delete that chain line.                                                                                                                                             |
| Device reorder                               | full rewrite, with no UI caller (`SMP:826-838`)                                                                                                             | Move one chain line.                                                                                                                                                |
| Device bypass                                | `lead_filter_1.bypass(true)` on a fake card id (`SMP:1059-1072`)                                                                                            | `bypass: true` in that device call.                                                                                                                                 |
| Fader                                        | `kick.gain_db(-6.0);`, EOF or prefix replace, plus a possible phantom declaration (`EVT:505`, `WSX:137-159`)                                                | The `mix` row: `kick  -6.db`.                                                                                                                                       |
| Pan                                          | `kick.pan(-0.25);` (`EVT:509`)                                                                                                                              | `kick  -6.db  pan: -0.25`.                                                                                                                                          |
| Send                                         | metadata only, no caller (`EVT:522-527`)                                                                                                                    | `pad  -9.db  space: -8.db`.                                                                                                                                         |
| Mute / solo                                  | `kick.mute(true);` / `kick.solo(true);` (`EVT:513-517`)                                                                                                     | `mute` in the `mix` row (`kick  -6.db  mute`); `solo` is live session/audition state and is never written to `.tona`.                                               |
| Track add                                    | an empty `tracks/X.tona` file with no statement in main (`EVT:721-768`); the library spawns `bass2 = PolySynth { waveform: #saw }` (`LFX:1026-1070`)        | `bass2 = Saw()` in the track group. Plus `use "tracks/bass2.tona"` if it is in its own file.                                                                        |
| Track rename                                 | absent                                                                                                                                                      | Rename the binding and every reference (patterns, rows, lanes, mix, features).                                                                                      |
| Track delete                                 | absent                                                                                                                                                      | Remove the declaration and its patterns, rows, lanes, mix row and references.                                                                                       |
| Track reorder                                | absent                                                                                                                                                      | Move the `mix` row. Row order is display order.                                                                                                                     |
| Track colour                                 | absent                                                                                                                                                      | `color: #amber` in the mix row.                                                                                                                                     |
| Drum step toggle                             | in place, `.step([x . . . …])` (`VS/lens/drums.rs:707-802`)                                                                                                 | In place, bare brackets inside the section: `kick [X _ _ _  x _ _ _]`, with two spaces between beats.                                                               |
| Piano roll note edit                         | in place `[C4 . Eb4:2@0.6 - G4?0.5]` (`VS/lens/piano_roll.rs:752-884`)                                                                                      | `[C4 _ Eb4:2@0.6 - G4?0.5]`, with beat grouping kept.                                                                                                               |
| Piano-roll cutoff / pan lane                 | writes track-global cutoff/pan and overwrites the step velocity (`CRV:652-680`)                                                                             | A per-step lock `C3(cutoff: 2.4.khz)`, or a step-sequenced parameter `lead.cutoff [400.hz 800.hz …]` in the section.                                                |
| Piano-roll MPE pitch                         | computed, never written (`CRV:681-692`)                                                                                                                     | A per-note lock in a cluster: `<C3(bend: +2.semitones) Eb3>`.                                                                                                       |
| Section add                                  | absent                                                                                                                                                      | `#bridge 8.bars { }` inserted after the selected section, plus a section row if a `song` block exists.                                                              |
| Section rename                               | absent                                                                                                                                                      | Rename the tag and its uses (rows, `<` bases, `live` rows).                                                                                                         |
| Section resize                               | in place `8.bars` (`LFX:851-883`)                                                                                                                           | Same.                                                                                                                                                               |
| Section duplicate                            | `#slug N.bars {…}` or `section "x" (N.bars) {…}` (`LFX:890-923`)                                                                                            | `#drop_2 16.bars < #drop { }` (inherits; the empty body grows with edits).                                                                                          |
| Scene launch (Live)                          | runtime command only, no source (correct)                                                                                                                   | Live command `play #drop` at the next launch point. Not saved.                                                                                                      |
| Scene follow action                          | local only (`SMP:714-718`)                                                                                                                                  | `live` row: `#drop  x4 then #break`.                                                                                                                                |
| Record a performance                         | retro MIDI writes `lead.play([C4 E4@0.60 G4])` with no timing (`DLJ:358-397`); punch-in bake inserts `master.stutter(...)` into section 0 (`LFX:1078-1106`) | Launches become `song` rows; knob moves become lane points. One undo step.                                                                                          |
| Root / scale                                 | regex `replaceFirst` on the first `root:`/`scale:` anywhere, or prepend at BOF (`CRV:584-621`)                                                              | Edit the `root:` / `scale:` setting line. Insert it in the settings group if absent.                                                                                |
| Video scene deck                             | replaces the whole `video = VideoOut { … }` and renames the variable (`visualizers_and_collab_panel.dart:197-221`)                                          | Constructor args for defaults (`VideoOut(bloom: 0.6)`); per-section content `visuals #neon_tunnel`; a clip row `visuals  49  #neon_tunnel  fade_in: 2.beats`.       |
| XY pad bake                                  | `lead.morph_xy(cutoff: 4100.hz, res: 0.50, return: 100.ms)` with a linear mapping (`COL:336-355`)                                                           | Lane points on `lead.lpf.cutoff` / `lead.lpf.res` (live mapping, thinned).                                                                                          |
| Preset load                                  | replaces the whole file (`CTL:599-607`)                                                                                                                     | Instrument preset: replace the constructor call (`keys = Rhodes { cutoff: 4.khz }`). Song template: a new project.                                                  |
| Undo                                         | `jj_undo`, one drag frame per step (`DLJ:122-125`)                                                                                                          | One intent per gesture (drag start → end) = one undo step.                                                                                                          |

---

## D. Implementation TODO (spec vs implementation gaps)

Each item has a user-observable **Done when** condition. They are ordered roughly by
priority: correctness first, then the new model, then cleanup.

### D1. Correctness bugs in implemented features

- [ ] **Bus silences the render.** Fix `[compile_topology] Missing target port 'in'` for `Bus(...)`.
  - Done when `spec_probe/examples/bus.tona` renders at the same loudness as `nobus.tona` (±1 LU), and the proposed Example 1 (with its drum bus) is audible.
  - Also done when a conformance test asserts non-silence for every SPEC example.
- [ ] **Top-level patterns loop.**
  - Done when a top-level `kick [x _ _ _]` in an 8-bar render gives 32 events and every bar is audible, both standalone and as a continuous bed under sections.
- [ ] **`meter:` changes bar length.** Thread `beats_per_bar` into `.bars` (`expressions.rs:288,331`), `bars:` (`sections_and_instantiation.rs:209`) and the parser (`patterns.rs:291`).
  - Done when `meter: 7/8` + `#a 4.bars` is 14 beats.
  - Done when `meter: 3/4` puts the ruler bar lines every 3 beats in the studio.
- [ ] **Section `bpm:` sets tempo.**
  - Done when `#b 8.bars, bpm: 96` reports 96 BPM during the section, lasts 8 bars of 96 BPM in seconds, and the following section returns to the song tempo.
- [ ] **Unknown things are compile errors, and live playback retains the last-known-good graph.**
  - Unknown method, identifier, constructor, parameter, section tag, scale, groove or kit, and settings that are not implemented, are reported with file:line:col.
  - Done when `kick.totally_fake()`, `tempo: 140`, `scale: #nope` and `foo = NotAModule()` each produce an error in the editor gutter and in `tona-render` (offline CLI exits non-zero; live studio keeps playing the previous valid compiled graph uninterrupted while highlighting the offending span in the code editor, and hot-swaps on the next quantized boundary once fixed).
- [ ] **Ironclad UI codegen invariant.**
  - Every `StudioIntent` lowered in Rust validates `tonalang::compile(&new_source)` has 0 errors and `tona_fmt(&new_source) == new_source` before committing.
  - Done when property/fuzz tests (`LibAFL` + `Autarkie`) over arbitrary `StudioIntent` sequences and mounted-shell widget tests over every UI control prove the Flutter UI can never write broken code.
- [ ] **Diagnostics catalogue.** Generate `docs/reference/diagnostics.md` from the compiler's code table.
  - Done when every code in the doc is emitted by at least one test, and the SPEC lists no codes itself.
- [ ] **Broken documented transforms.**
  - Done when `.map_velocity((i, v) -> v * 0.9)` is audible.
  - Done when `[Cmaj7.drop2()]` gives 4 notes per chord and `[G7.inv(2)]` gives 4 notes.
  - Done when `.gate(x)` replaces the missing `.legato`/`.staccato`.
- [ ] **Sampler paths and missing samples.**
  - Done when the shipped packs are documented by listing.
  - Done when a missing sample file is a compile error that names the path.
  - Done when proposed Example 2 renders `brk` audibly from `audio/breaks/think.wav`.
- [ ] **`resample`, `Looper`, `Warp`.**
  - Done when `glitch = Sample(resample(lead, dur: 4.bars)).slice(16)` plays slices of the lead.
  - Done when `Looper(bars: 2)` with `drums > loop.record()` replays the captured audio.
  - Done when these are otherwise removed from the SPEC.
- [ ] **Plugin mocks warn consistently.**
  - Done when `Clap(...)` shows the same "plugin hosting not available, pass-through" warning as `Vst3`.
- [ ] **Formatter follows the grid rule (§18).**
  - Done when formatting ex1–ex3 and `tut.tona` keeps the two spaces between beats, `=` alignment, aligned table columns and continuation-line indent.
  - Done when `format(format(x)) == format(x)` holds and a golden test covers this.
- [ ] **Value scrub checks its span.** `apply_value_scrub` must check that the span still holds the expected literal.
  - Done when a scrub against a stale span is rejected with a visible "source changed" notice instead of corrupting text.

### D2. New language model (all marked `(planned)` in the proposed SPEC)

- [ ] **`song { }` block**: parser, evaluator, formatter and lens (accepting `arrangement { }` as a deprecated alias rewritten by `tona-fmt --fix`).
  - Section rows, track rows, clip props, markers, loop, lanes.
  - Done when proposed Example 1's `song { }` plays: the lead stops at bar 49, the hats rest at bar 49, the loop brace shows 25..41, and a marker shows at 57.
  - Done when moving a clip in the UI changes exactly one row.
- [ ] **Clips drive playback.**
  - Done when trimming, slipping, splitting, fading, gaining and muting a clip in the UI is audible on web and native, matches the offline render, and reloading the file shows the same clips.
- [ ] **`mix { }` table.**
  - Done when fader, pan, send, mute and colour gestures each edit one column of one row (`solo` stays session-local).
  - Done when there are no `gain_db(` / `.pan(` / `.mute(` lines anywhere.
  - Done when tracks without a row keep their automix level.
- [ ] **Returns.** `Bus()` with no members is a return; its effects are fully wet.
  - Done when `space = Bus().reverb(room: 0.9)` with `pad … space: -8.db` adds reverb without changing the dry pad level.
- [ ] **Remove the EOF writers.** Delete Dart `_appendOrReplaceStatementInScript` (`COL:190-245`) and Rust `append_or_replace_statement_in_source` / `statement_match_key` (`STS:604-647`) and `ensure_track_node_declared_in_source` (`WSX:137-159`). Replace them with typed intents lowered in Rust (one intent per gesture, one undo step, with the base revision checked).
  - Done when no UI gesture appends at EOF or prepends at BOF.
  - Done when a 2-second knob drag is one undo step.
  - Done when web and native produce byte-identical files for the same gesture sequence.
- [ ] **Live view and live commands (`live { }`).**
  - Implement the `live { }` follow actions and `launch:` quantize (accepting `perform { }` as a deprecated alias rewritten by `tona-fmt --fix`).
  - Implement the console `play` / `stop` / `go` / `loop` / `back` / `record` commands, plus `now`.
  - Done when launching `#drop` in the Live grid switches all tracks at the next bar.
  - Done when `play bass #drop` switches only bass.
  - Done when `go "Last chorus"` jumps at the next bar.
  - Done when live actions leave the file unchanged until `record`, after which the rows appear as one undo step.
- [ ] **Parameter forms.**
  - `->` ramps in the natural perceptual scale (per octave for Hz, per dB for gain) with `#smooth` default curve.
  - Curve tags after `over` (`#smooth`, `#lin`, `#exp`, `#step`).
  - Precedence: lane > section > declaration.
  - A warning when a lane and a section both automate the same parameter.
  - Done when `lead.cutoff 400.hz -> 4.khz over 8.bars` is at about 1.26.khz after 4 bars (per-octave interpolation), the lane overrides the section in the overlap, and the warning appears.
- [ ] **Multi-segment ramps.**
  - Done when `a -> b over 4.bars -> c over 4.bars` produces both segments (probe `r_cut_multiseg` length doubles and the value curve shows two segments).
- [ ] **Macro rack.**
  - Done when `macro energy = 0.5 -> { lead.cutoff: 400.hz..6.khz }` parses, and turning `energy` moves the cutoff, both live and in a lane.
- [ ] **Audio tracks.** Implement `Audio(warp:)` with `"file.wav"` content in sections and rows, plus the clip props `bpm:` `pitch:` `warp:` `reverse`.
  - Done when proposed Example 2's `vox` rows play time-stretched to 88 BPM at bars 5, 21 and 45.
  - Done when dropping a WAV on the timeline writes one row.
- [ ] **Recording.**
  - Done when `Audio(in: 1)` records a take to `audio/rec/` and writes one track row at the punch position.
  - Done when bounce-in-place writes the file, the track and the rows, and mutes the original in one undo step.
- [ ] **Video as a track.** Video content per section and row: `#scene`, a shader fn or `"clip.mp4"`, with `fade_in:` crossfades and a `transition:` style.
  - Done when proposed Example 3 renders `--video` with the scene changing at bars 17, 49 and 57.
- [ ] **Track features in shaders.** Make `kick.env`, `bass.rms`, `hats.flux` and `lead.centroid` available inside shader functions, tapping only the tracks that are read.
  - Done when `rings` in Example 3 pulses with the kick, and `stem(n)` is gone.
- [ ] **Conformance tests check behaviour.** For every SPEC code block, assert:
  - parse without errors or warnings, unless the block is marked `(planned)`
  - expected event counts or song length where a block declares them (`// expect: 32 events`)
  - non-silence for complete songs
  - Done when re-introducing the Bus bug or the meter bug fails CI.
  - Done when no block is skipped for containing `…` (illustrative blocks get a `tona-sketch` fence).
- [ ] **Deprecation path.** Every Appendix B spelling warns ("`.` rest is now `_`") and `tona-fmt --fix` rewrites it (including UI pattern mutators in `VS/lens/drums.rs` and `VS/lens/piano_roll.rs` emitting `_`).
  - Done when running `--fix` on ex1–ex3 and all `examples/**/*.tona` gives files with zero deprecation warnings that render with the same event counts.
- [ ] **Projects.**
  - Done when `use "tracks/bass.tona"` merges names and section parts, and two definitions of a section with a length is an error.
  - Done when spawning a track creates the file plus the `use` line.
- [ ] **Undocumented features.** For each of the ~199 undocumented names (`spec_probe/undocumented_names.txt`), either document it in the reference docs or remove it with a deprecation warning.
  - Done when that list is empty when re-generated.
- [ ] **Move implementation detail out of the SPEC** (Appendix C of the proposal).
  - Done when the listed docs exist.
  - Done when `docs/SPEC.md` is a link, not a byte copy.
  - Done when `docs/reference/modules.md` and `shader_builtins.md` are generated by a build step.

---

## E. Resolved Design Decisions (5)

1. **Rest glyph (`_`, drop `.`).** `_` (`_:4`) is the sole canonical rest glyph across drum patterns, melodic patterns, and `song { }` rest rows (`kick  49  _`). `.` as a rest is deprecated and rewritten to `_` by `tona-fmt --fix`; `VS/lens/drums.rs` and `VS/lens/piano_roll.rs` emit `_`.
2. **Short block names (`song { }`, `mix { }`, `live { }`) and 1-based `bar.beat` positions.** `song { }` (timeline of sections, clips, markers, loop, and lanes), `mix { }` (mixer table), and `live { }` (live launcher follow actions & launch quantization) use 1-based bars and beats matching standard music theory and the DAW timeline ruler (`1`, `17`, `17.3` = bar 17 beat 3, or `17 + 2.beats`). `arrangement { }` and `perform { }` are accepted as deprecated aliases rewritten by `tona-fmt --fix`.
3. **Default ramp curve & tempo precedence.** Ramps interpolate in the parameter's perceptual scale (**per-octave log-Hz** for frequency, **linear-in-dB** for gain/threshold, linear for `0..1` and pan) with `#smooth` (cosine/Hermite ease-in/out) as the default curve and optional `#lin`, `#exp`, `#step` tags. Both section `bpm:` and the `song` `bpm` lane are supported, with the `bpm` lane taking precedence.
4. **Mute saved in `mix { }`; solo is session-local.** `mute` is saved in `mix { }` rows (compositional state shared with peers), while `solo` is live session/audition state and is never written to `.tona`.
5. **Last-known-good live compilation & ironclad UI codegen.** When live code edits introduce a compile error, the previous valid compiled graph keeps playing uninterrupted while the offending span is highlighted in the code editor; once the file compiles cleanly again, the new graph hot-swaps on the next quantized boundary. Top-level patterns loop continuously across the song. Furthermore, the Flutter UI never builds `.tona` text strings; Rust lowers `StudioIntent`s and enforces `tonalang::compile(&new_source)` has 0 errors and `tona_fmt(&new_source) == new_source` before committing any edit, verified by property/fuzz tests (`LibAFL` + `Autarkie`) and mounted-shell widget tests.
