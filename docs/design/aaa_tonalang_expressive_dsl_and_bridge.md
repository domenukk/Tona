# Tona Expressive DSL, Per-Step Parameter Locks, MPE & Audio Engine Bridge Architecture

## 1. Executive Summary & Current Shortcomings

Although `crates/tonband` provides MPE per-note modulation (`MidiEvent::PitchBend`, `ChannelPressure`, `PolyPressure`, `CC74`), 17-port `DrumMachineNode` individual pad outputs, and `GrooveNode` timing/velocity templates, six structural disconnects in `crates/tonalang` currently prevent scripts from exercising these engine features:

1. **Per-Step Parameter Locks (`PatternToken::ParamLocked`) Drop All Parameters Except `vel`/`gate` (`crates/tonalang/src/evaluator/methods/sequencing/step_scheduler.rs` & `runtime/events.rs:245-350`)**:
   - The Tona parser parses `C3(cutoff: 1800.hz, res: 0.7, drive: 2.0, pan: -0.4)` into `PatternToken::ParamLocked { base, params }`.
   - However, `Evaluator::schedule_param_locked_step` only inspects `"vel" | "velocity" | "vol"` and `"gate" | "dur"` in `params`, storing the remaining `HashMap<String, f64>` in `ScheduledEvent::params`, which `AudioRuntime::dispatch_note_on_event` only checks for `"chord_strum_ms"` — **silently discarding every other per-step parameter lock**!
2. **Pitch Glides (`C2->C3` and `.bend()`) Allocate a Second Voice & Retrigger the Envelope (`crates/tonalang/src/evaluator/methods/sequencing/step_scheduler.rs`)**:
   - `Evaluator::push_glide_target` emits a **second `EVENT_NOTE_ON`** at `glide_start = beat + step_dur * 0.55` while extending the first note's duration to `step_dur * 0.65`.
   - In `PolySynthNode` (`poly_synth/node.rs:509-520`), a new `NoteOn` for a different MIDI note allocates a brand-new polyphonic voice and triggers its ADSR attack from zero, producing two overlapping voices rather than a true monophonic/per-voice legato slide (TB-303 slide or lead portamento).
3. **Hardcoded MIDI Channel `0` in `AudioRuntime` Prevents MPE Per-Note Expression (`crates/tonalang/src/runtime/events.rs:245-350`)**:
   - `PolySynthNode` and `SamplerNode` implement full MPE channel-per-voice modulation (`mpe_pitch_bend`, `mpe_pressure`, `mpe_timbre`), but `AudioRuntime` hardcodes `channel: 0` on every `MidiEvent::NoteOn` and `MidiEvent::NoteOff` and never emits `PitchBend`, `ChannelPressure`, `PolyPressure`, or `CC74`.
4. **Multi-Output Port Stripping (`drums.kick > comp`) & Ignored Modulation Depth (`lfo * 0.4 -> bass.cutoff`) (`crates/tonalang/src/evaluator/declarations_and_pipes.rs` & `types/graph.rs`)**:
   - `AudioConnection` (`types/graph.rs`) only has `{ from: String, to: String, target_param: Option<String> }` (no `source_port: Option<String>` and no `mod_amount: Option<f64>`).
   - When evaluating `drums.kick > comp`, `eval_pipe_hop` strips `.kick` down to `"drums"`, routing the entire drum mix (Port 0) instead of `DrumMachineNode`'s dedicated `out_kick` output port (Port 1).
   - When evaluating `lfo * 0.35 -> bass.cutoff`, the `* 0.35` depth multiplier is discarded because binary expressions on `NodeRef` are not lowered to attenuverted modulation connections.
5. **Global `swing:` & `groove:` Directives Are Ignored by Pattern Schedulers (`crates/tonalang/src/evaluator/mod.rs:70-71` & `theory_melody.rs:28-30`)**:
   - `self.global_swing` and `self.global_groove` are stored on `Evaluator`, but `.play`, `.step`, `.melody`, `.degrees`, `.chords`, `.arp`, and `.euclid` never fall back to `self.global_swing` when a local `swing:` argument is omitted.
   - Furthermore, `Feel::from_args` (`theory_melody.rs:28-30`) scales swing by `swing * 0.5 * step_dur`, whereas `eval_seq_step` (`sequencing.rs`) shifts offbeats by `swing * 0.33 * step_dur`, causing rhythmic phase drift between drums and bass at identical `swing:` settings.
6. **Missing Filter ADSR, Filter Topology, Velocity Matrix & Round-Robin Keys in `audio_engine_bridge/wiring_and_params.rs`**:
   - Instrument declarations cannot configure `filter_adsr`, `filter_env`, `filter_type` (`#korg35`, `#diode`, `#ladder24`, `#svf_lp`, `#svf_hp`, `#svf_bp`), `filter_keytrack`, `vel_curve`, `vel_to_amp`, `vel_to_cutoff`, `vel_to_filter_env`, `vel_to_attack`, or `rr_mode`.

---

## 2. Modular Architecture & File Layout (`< 1200` Lines Strict)

```text
crates/tonalang/src/
├── types/
│   ├── graph.rs                  # AudioConnection { from, source_port, to, target_param, mod_amount, mod_via }
│   └── param_locks.rs            # Strongly-typed StepParamLock, GlideSpec, MpeNoteExpression structs
├── evaluator/
│   ├── methods/sequencing.rs     # Unified swing timing helper + global_swing / global_groove fallback
│   ├── methods/sequencing/
│   │   ├── melodic_and_step.rs   # Bracket pattern evaluation with legato glide & MPE expression
│   │   └── step_scheduler.rs     # Complete schedule_param_locked_step & true EVENT_NOTE_GLIDE emission
│   └── declarations_and_pipes.rs # Multi-output source_port resolution & lfo * depth attenuverted pipes
├── runtime/
│   ├── events.rs                 # MPE channel rotator (ch 1..15), sample-accurate ParamLock & Glide dispatch
│   └── mpe_allocator.rs          # Deterministic 15-channel MPE voice-channel state tracker
└── audio_engine_bridge/
    ├── mod.rs                    # Source-port & attenuverted connection wiring
    └── wiring_and_params.rs      # Filter ADSR, FilterType, VelocityMatrix, RoundRobin parameter mapping
```

---

## 3. Detailed Subsystem Designs

### 3.1 End-to-End Per-Step Parameter Locks (`ParamLocked`)

#### Syntax (Already Parsed by `PatternToken::ParamLocked`)

```ruby
acid.play [C2(cutoff: 2400.hz, res: 0.85, drive: 2.2) _ C2(cutoff: 420.hz, res: 0.3) Eb2@0.9(cutoff: 3100.hz, slide: 60.ms)]
drums.hat.step [x(decay: 35.ms, pan: -0.25) x(decay: 140.ms, tone: 0.8, pan: 0.25)]
```

#### Compilation & Runtime Dispatch Protocol

1. **`Evaluator::schedule_param_locked_step` (`evaluator/methods/sequencing/part_3.rs`)**:
   - Extract `vel`/`vol` and `gate`/`dur` as before.
   - Normalize all remaining key-value pairs in `params` using canonical parameter constants (`PARAM_CUTOFF`, `PARAM_RESONANCE`, `PARAM_DRIVE`, `PARAM_DECAY`, `PARAM_ATTACK`, `PARAM_RELEASE`, `PARAM_PAN`, `PARAM_TIMBRE`, `PARAM_PITCH`, `PARAM_TONE`, `PARAM_SAMPLE_OFFSET`, `PARAM_FILTER_ENV_AMOUNT`) and attach them to the emitted `ScheduledEvent::params`.
   - Record the target node's baseline parameter values so that if the next step on the same track does _not_ lock parameter $P$, a restoration value is scheduled at the next step's sample boundary (`step_end_beat`), matching Elektron Digitakt/Syntakt trig-lock semantics.
2. **`AudioRuntime::dispatch_note_on_event` (`runtime/events.rs`)**:
   - When an event with non-empty `ev.params` triggers at `sample_offset` within the current block:
     - For MPE-capable per-voice parameters (`timbre` -> `CC74`, `pressure` -> `ChannelPressure`, `bend` -> `PitchBend`), emit `TimedMidiEvent` on the note's assigned MPE channel at `timing = sample_offset`.
     - For node-level / voice-parameter locks (`cutoff`, `resonance`, `drive`, `decay`, `attack`, `release`, `pan`, `tone`, `sample_offset`), write the locked value into the target node's `AutomationBuffer` at `sample_offset` (and also forward to `<node_id>_auto_filter` if `cutoff`/`resonance` is locked and an auto-filter exists).

---

### 3.2 True Monophonic Legato & Per-Note Portamento (`EVENT_NOTE_GLIDE`)

#### Syntax

```ruby
let acid = Synth(wave: #saw, filter_type: #diode, legato: true, glide: 55.ms)
acid.play [C2 _ C2->C3 Eb2->D2 _]
```

#### Execution Contract

1. Define `pub const EVENT_NOTE_GLIDE: &str = "note_glide";` in `crates/tonalang/src/types/mod.rs`.
2. In `Evaluator::push_glide_target` (`evaluator/methods/sequencing/part_3.rs`):
   - Instead of emitting a second overlapping `EVENT_NOTE_ON` that retriggers the envelope and steals a second voice:
   - Extend the origin `EVENT_NOTE_ON`'s duration across the entire tied glide span (`total_dur = step_1_dur + step_2_dur`).
   - Emit an `EVENT_NOTE_GLIDE` event at `beat = step_2_start_beat` with `note = target_midi`, `from_note = source_midi`, and `glide_duration_beats` (derived from the step's `slide:` lock or the node's `glide` parameter).
3. In `AudioRuntime` (`runtime/events.rs`) & `PolySynthNode` / `SynthNode`:
   - When `legato: true` (or on an explicit `C2->C3` glide token):
     - Emit a legato `MidiEvent::NoteOn` on the **same MPE channel** while the previous note is still held (standard MIDI legato protocol: `NoteOn(new_note)` before `NoteOff(old_note)`), or emit a sample-accurate `MidiEvent::PitchBend` ramp on the active voice's MPE channel.
     - Update `PolySynthNode` (`poly_synth/node.rs`) and `SynthNode` (`synth.rs`) so that when `legato == true` (or `voice_mode == VoiceMode::MonoLegato`) and a voice is currently active in `Attack | Hold | Decay | Sustain`, a new `NoteOn` retargets `voice.target_freq` (sliding smoothly at `voice.glide_rate`) **without resetting `amp_env` or `filter_env` to `Attack` and without allocating a second voice**.

---

### 3.3 Dynamic MPE Member-Channel Allocator (`runtime/mpe_allocator.rs`)

```rust
pub const MPE_MASTER_CHANNEL: u8 = 0;       // MIDI Ch 1 (global messages)
pub const MPE_FIRST_MEMBER_CHANNEL: u8 = 1; // MIDI Ch 2
pub const MPE_LAST_MEMBER_CHANNEL: u8 = 14; // MIDI Ch 15 (14 member channels)
```

1. `MpeChannelAllocator` tracks `active_notes: [Option<(String, u8)>; 14]` mapping member channels `1..=14` to `(node_id, midi_note)`.
2. On `NoteOn(node_id, note)` in `AudioRuntime`:
   - Allocate the next free (or oldest released) member channel $c \in [1..=14]$.
   - If the `ScheduledEvent` carries per-note expression (`bend_semitones`, `timbre`, `pressure`, or a per-note ramp `timbre: 0.2 -> 0.9`), emit `TimedMidiEvent` (`PitchBend`, `CC74`, `ChannelPressure`) on channel $c$ at the exact sub-block `sample_offset` before `MidiEvent::NoteOn { channel: c, note, velocity }`.
3. On `NoteOff(node_id, note)`:
   - Look up the member channel $c$ assigned to `(node_id, note)`, emit `MidiEvent::NoteOff { channel: c, note, velocity }`, and mark channel $c$ as released.

---

### 3.4 Multi-Output Port Routing & Attenuverted Modulation Pipes

1. **Extend `AudioConnection` (`crates/tonalang/src/types/mod.rs`)**:
   ```rust
   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   pub struct AudioConnection {
       pub from: String,
       #[serde(default, skip_serializing_if = "Option::is_none")]
       pub source_port: Option<String>,
       pub to: String,
       pub target_param: Option<String>,
       #[serde(default, skip_serializing_if = "Option::is_none")]
       pub mod_amount: Option<f64>,
       #[serde(default, skip_serializing_if = "Option::is_none")]
       pub mod_via: Option<String>,
   }
   ```
2. **Multi-Output Drum & Synth Port Resolution (`evaluator/subparts/part_3.rs` & `audio_engine_bridge.rs`)**:
   - When the left-hand side of `>` is `MemberAccess { object: "drums", property: "kick" }`:
     - Map `"kick"` -> `source_port: Some("out_kick".to_string())` (Port 1 of `DrumMachineNode`), `"snare"` -> `"out_snare"` (Port 2), `"hat_c" | "hat"` -> `"out_hat_closed"` (Port 3), `"hat_o"` -> `"out_hat_open"` (Port 4), `"clap"` -> `"out_clap"`, `"tom"` -> `"out_tom"`, `"perc"` -> `"out_perc"`, `"rim"` -> `"out_rim"`.
     - In `audio_engine_bridge.rs`, resolve `conn.source_port` against `source_node.outputs()` instead of hardcoding output port `0`.
3. **Attenuverted Modulation (`lfo * 0.4 -> bass.cutoff`)**:
   - Support multiplying a modulation source `NodeRef` by a scalar depth (`BinaryOp::Mul(NodeRef("lfo"), Number(0.4))` or `lfo.depth(0.4)`), setting `mod_amount: Some(0.4)` on the resulting `AudioConnection` and inserting a zero-allocation `Gain` / modulation scale factor on the connection edge in `audio_engine_bridge.rs`.

---

### 3.5 Unified Swing Timing & Groove Template Propagation

1. **Canonical Swing Formula**:
   - Standardize all schedulers (`.play`, `.step`, `.melody`, `.degrees`, `.chords`, `.arp`, `.euclid`) on a single helper `Evaluator::compute_swung_beat(&self, step_idx: usize, step_dur: f64, local_swing: Option<f64>) -> (f64, f64)`:
     - Resolve effective swing $s = \text{local\_swing}.\text{unwrap\_or}(self.\text{global\_swing}).\text{clamp}(0.0, 0.75)$.
     - At $s = 0.0$, offbeat 16th steps (`step_idx % 2 == 1`) occur at $0.50 \times (2 \cdot \text{step\_dur})$ (straight 50% ratio).
     - At $s = 0.5$, offbeat steps shift by $+\frac{1}{3} \text{step\_dur}$ (66.7% true 2:1 triplet shuffle, matching MPC `66%` / Ableton `16th 66`).
     - Formula: $\Delta t_{\text{swing}} = (\text{step\_idx} \bmod 2) as f64 \cdot s \cdot \frac{2.0}{3.0} \cdot \text{step\_dur}$.
2. **Groove Preset Integration**:
   - When `groove: #mpc62 | #mpc66 | #funk | #dilla | #cumbia` is active globally or per-call, apply both the 16-step micro-timing table (`timing_offsets_16th: [f64; 16]`) AND the 16-step velocity contour (`vel_multipliers_16th: [f64; 16]`) during event scheduling.

---

### 3.6 Complete Instrument Parameter Schema (`audio_engine_bridge/instrument_params.rs`)

Expose the following strongly-typed parameter constants in `crates/tonalang/src/types/mod.rs` and wire them in `audio_engine_bridge.rs` for `PolySynthNode`, `SynthNode`, `SamplerNode`, `FmSynthNode`, and `DrumMachineNode`:

| Tona Key                                            | Canonical Engine Parameter                                          | Type / Range                                                                                                  | Description                                 |
| :-------------------------------------------------- | :------------------------------------------------------------------ | :------------------------------------------------------------------------------------------------------------ | :------------------------------------------ |
| `filter_type:`                                      | `PARAM_FILTER_TYPE`                                                 | `#svf_lp \| #svf_hp \| #svf_bp \| #svf_notch \| #ladder12 \| #ladder24 \| #korg35_lp \| #korg35_hp \| #diode` | Selects per-voice or ZDF filter topology    |
| `filter_adsr:`                                      | `filter_attack`, `filter_decay`, `filter_sustain`, `filter_release` | `[Duration, Duration, 0.0..1.0, Duration]`                                                                    | Independent 4-stage filter envelope         |
| `filter_env:`                                       | `PARAM_FILTER_ENV_AMOUNT`                                           | `-96.0..+96.0` (semitones) or `-1.0..+1.0`                                                                    | Bipolar filter envelope modulation depth    |
| `filter_keytrack:`                                  | `PARAM_FILTER_KEYTRACK`                                             | `0.0..1.0`                                                                                                    | 1V/octave keyboard filter tracking          |
| `attack_curve:` / `decay_curve:` / `release_curve:` | `PARAM_ATTACK_CURVE` etc.                                           | `-1.0..+1.0`                                                                                                  | Variable DAHDSR stage slope tension         |
| `vel_to_amp:`                                       | `PARAM_VEL_TO_AMP`                                                  | `0.0..1.0`                                                                                                    | Velocity sensitivity of VCA amplitude       |
| `vel_to_cutoff:`                                    | `PARAM_VEL_TO_CUTOFF`                                               | `-60.0..+60.0` (or `-1.0..+1.0`)                                                                              | Velocity modulation of filter cutoff        |
| `vel_to_filter_env:`                                | `PARAM_VEL_TO_FILTER_ENV`                                           | `-1.0..+1.0`                                                                                                  | Velocity scaling of filter envelope depth   |
| `vel_to_attack:`                                    | `PARAM_VEL_TO_ATTACK`                                               | `-1.0..+1.0`                                                                                                  | Fast attack on high-velocity strikes        |
| `vel_curve:`                                        | `PARAM_VEL_CURVE`                                                   | `-1.0..+1.0`                                                                                                  | Concave / Linear / Convex velocity response |
| `rr_mode:`                                          | `PARAM_RR_MODE`                                                     | `#cycle \| #random \| #no_repeat`                                                                             | Sampler & DrumMachine Round-Robin mode      |
| `legato:`                                           | `PARAM_LEGATO`                                                      | `bool` (`0.0` / `1.0`)                                                                                        | Single-trigger monophonic/MPE legato glide  |

---

## 4. Verification & Optimal Test Matrix

1. **End-to-End Per-Step Parameter Lock Spectral Test (`test_tona_per_step_param_locks_modulate_audio`)**:
   - Render a 2-step Tona pattern: `lead.play [C3(cutoff: 300.hz, pan: -1.0) C3(cutoff: 6000.hz, pan: 1.0)]`.
   - **Assertions**:
     - Step 1 audio energy is $> 99\%$ in the Left channel with spectral centroid $< 600\text{ Hz}$.
     - Step 2 audio energy is $> 99\%$ in the Right channel with spectral centroid $> 1800\text{ Hz}$.
     - Step 3 (`C3` with no locks) restores default centered pan (`L == R` within `0.1 dB`).
2. **True Monophonic Legato Glide Continuity Test (`test_tona_legato_glide_single_voice_no_retrigger`)**:
   - Render `let bass = Synth(wave: #saw, legato: true, glide: 80.ms, attack: 40.ms); bass.play [C2->C3]`.
   - **Assertions**:
     - `PolySynthNode::active_voice_count()` never exceeds `1` across the glide transition.
     - Instantaneous pitch tracked via zero-crossings glides monotonically from $65.41\text{ Hz}$ (`C2`) to $130.81\text{ Hz}$ (`C3`) over $80\text{ ms}$ without an amplitude dip or second attack transient.
3. **MPE Per-Note Independent Pitch Bend & Timbre Test (`test_tona_mpe_chord_independent_glides`)**:
   - Trigger a 2-note dyad where `C4` holds steady and `E4` bends to `G4` (`<C4 E4->G4>`).
   - **Assertions**: `AudioRuntime` allocates two distinct MPE member channels (`ch 1` and `ch 2`); FFT shows $261.63\text{ Hz}$ (`C4`) remains stationary while the upper voice sweeps from $329.63\text{ Hz}$ to $392.00\text{ Hz}$.
4. **Multi-Output Drum Port Isolation Test (`test_tona_drum_multi_output_port_routing`)**:
   - Route `drums.kick > comp.sidechain` while `drums.hat` plays 16th notes and `drums.kick` plays only on beat 1.
   - **Assertion**: `comp` gain reduction triggers exclusively on beat 1 (`out_kick` port 1), with zero gain reduction on beats 1.25, 1.5, 1.75 when only `hat` fires.
5. **Global `swing:` & Cross-Scheduler Phase Alignment Test (`test_tona_global_swing_synchronizes_step_and_play`)**:
   - Set top-level `swing: 0.5` and schedule `drums.hat.step([x x x x])` alongside `bass.play([C2 C2 C2 C2])`.
   - **Assertion**: Transient onset timestamps of `drums.hat` and `bass` on offbeat 16th notes match to the **exact sample index** (`0` samples of drift).
6. **LibAFL + Autarkie / Nautilus Tona AST & ParamLock Fuzzing (`fuzz_tona_param_locks_and_mpe`)**:
   - Fuzz arbitrary combinations of nested bracket patterns `[C3@0.8(cutoff: ..., res: ...)->G3 ...]`, MPE chords, and multi-port pipe graphs using `libafl` + `autarkie` / `NautilusContext`.
   - **Assertion**: Zero panics, deterministic event ordering, bounded MPE channel indices $\in [1, 14]$, and zero NaN/Inf samples on render.
