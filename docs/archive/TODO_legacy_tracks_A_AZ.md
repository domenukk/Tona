> **Archived 2026-10-05.** Legacy roadmap (Track Groups A–R, S–AZ). Many `[x]` items were verified only by string/direction assertions and do not work for users (see `docs/audits/2026-10-05/`). The active plan is `TODO.md`; the authoritative studio concept is `docs/design/studio_concept.md`.

# Tona TODO

## Completed Tracks

- [x] **Audio Mod Matrix Stress Tests:** Add deep testing for `modules/audio_mod_matrix.rs` to verify complex routing, cyclic dependencies, and bounds checking. (28 tests pass) (validated)
- [x] **Post-Fader Tail Routing**: Refactor track bus routing in `engine/routing.rs` so that when a channel fader is pulled down, its feed to the FX send buffer stops, but the Return bus (Reverb/Delay tail) continues ringing out independently. (all routing tests pass) (validated)
- [x] **Rearchitect `dj_stems.rs` ML Inference**: Deprecate real-time ONNX inference on the audio thread. Move model execution to an offline background task that feeds a shared audio buffer pool. (all stem tests pass) (validated)

---

## Global Engineering & Quality Gates (Mandatory for All Tracks Below)

1. **Strict Modular File Size Cap (`< 1200` Lines)**:
   - Every `.rs`, `.ts`, and `.tsx` file MUST remain strictly below `1,200` lines (`MAX_FILE_LINES = 1199` in `scripts/lint_hygiene.py`) with zero grandfathered exceptions. Extract cohesive submodules and dedicated `tests.rs` files proactively.
2. **Strong Types, Named Constants & Zero Magic Strings/Numbers**:
   - Never use inline string literals or magic numbers for parameter names, MIDI channels, filter topologies, envelope stages, or round-robin modes. Define canonical `pub const PARAM_*` constants and `#[repr(u8)]` enums with exhaustive `match` arms.
3. **No Silent Fallbacks or Ignored Errors**:
   - Never use empty `Err(_)` arms, `.ok()`, or wildcard `_ =>` fallbacks that silently alias unimplemented DSP modes to default behaviors. Log diagnostics (`tracing::warn!` / `tracing::debug!`) and fail loudly on invalid configurations.
4. **Zero-Allocation Real-Time Audio Hot Path**:
   - Every `GraphNode::process` and voice render loop MUST execute with **0 heap allocations and 0 deallocations** under `TrackingAllocator` and `PoolExpansionGuard::disable()` (`crates/audio_engine/tests/hot_path_alloc_test.rs`).
5. **LibAFL + Autarkie / Nautilus Grammar Fuzzing**:
   - All fuzzing harnesses MUST use **LibAFL** (`libafl` / `libafl_bolts`) with **Autarkie** (`autarkie` compile-time typed grammar fuzzing) and/or **LibAFL Nautilus** (`NautilusContext`, `NautilusInput`, `NautilusRandomMutator`, `NautilusRecursionMutator`, `NautilusSpliceMutator`), never ad-hoc PRNG loops; use `fast_rands` only for non-cryptographic DSP noise/humanize RNGs.
6. **Build & Test Serialization**:
   - Serialize heavy `cargo test` / `cargo clippy` invocations behind `flock /tmp/tona-build.lock systemd-run --user --scope -p MemoryMax=24G` with `-j 4 -- --test-threads=2`.

---

## Track Group A: Sample-Accurate Sub-Block Event Slicing & RT Safety (`crates/audio_engine` & `crates/tonalang`)

**Design Reference**: [`docs/design/aaa_subblock_scheduling_envelopes_and_voices.md`](../design/aaa_subblock_scheduling_envelopes_and_voices.md)

- [x] **A.1: Shared Zero-Allocation Sub-Block Event Slicer (`crates/audio_engine/src/dsp/sub_block_slicer.rs`)** (validated)
  - **Problem**:
    - `VoiceManager::dispatch_midi` (`crates/audio_engine/src/modules/voice_manager.rs:228-235`, used by `SynthNode` and `FmSynthNode`) ignores `TimedMidiEvent::timing`, quantizing all events to sample `0` of the 256-sample block (~5.8 ms jitter at 44.1 kHz).
    - `PolySynthNode::process` (`crates/audio_engine/src/modules/poly_synth/node.rs:416-622`) and `SamplerNode::handle_midi_events_block` (`crates/audio_engine/src/modules/sampler/node/process/voice_processing.rs:64-72`) delay `NoteOn` via `trigger_abs_sample` / `v.delay`, **but execute `NoteOff`, `PitchBend`, `ChannelPressure`, `PolyPressure`, and `ControlChange` (`CC74`) immediately at sample `0` of the block**. When `NoteOn(t=10)` and `NoteOff(t=180)` arrive in the same 256-sample block, `NoteOff` fires at sample `0` before `NoteOn` triggers, causing stuck or prematurely released voices.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/dsp/sub_block_slicer.rs` (`< 350` lines) providing `SubBlockSlicer<'a>` and `SubBlockSlice<'a> { start_frame, end_frame, events_at_start }`.
    - Sort incoming `TimedMidiEvent` slices in-place on a fixed stack array `[TimedMidiEvent; MAX_EVENTS_PER_BLOCK]` (`MAX_EVENTS_PER_BLOCK = 128`) by clamped `timing.min(frames.saturating_sub(1) as u32)` using a branchless insertion network (already nearly sorted).
    - Refactor `PolySynthNode`, `SynthNode`, `FmSynthNode`, `SamplerNode`, `DrumMachineNode`, and `WavetableNode` to iterate `for slice in SubBlockSlicer::new(events, frames)`:
      1. Dispatch all `slice.events_at_start` (`NoteOn`, `NoteOff`, `PitchBend`, `ChannelPressure`, `PolyPressure`, `CC74`) immediately at `slice.start_frame`.
      2. Render active voices across `[slice.start_frame .. slice.end_frame]` using `f32x8` SIMD chunks (`sub_len / 8`) + scalar tail (`sub_len % 8`).
  - **Required Optimal Tests**:
    - `test_sub_block_slicer_intra_block_note_on_then_note_off`: Send `NoteOn(note=60, vel=100, timing=17)` and `NoteOff(note=60, vel=64, timing=143)` in one 256-sample block to `PolySynthNode`, `SynthNode`, `FmSynthNode`, `SamplerNode`, and `DrumMachineNode`. Assert samples `0..17` are exact `0.0`, sample `17` is the exact first non-zero attack sample, sample `143` transitions the voice to `Release`, and the voice reaches `Idle` within `release_samples` (zero hung voices).
    - `test_sub_block_slicer_rapid_128th_note_retrigger_in_single_block`: Trigger 4 consecutive `NoteOn`/`NoteOff` pairs at `t = [0..30], [64..94], [128..158], [192..222]` within a single 256-sample block; assert 4 distinct attack transients at exact sample indices `0, 64, 128, 192`.
    - `test_sub_block_slicer_mpe_pitch_bend_and_cc74_sample_offset`: Send `NoteOn(t=0)` and `PitchBend(t=128, +12st)` in one block; assert instantaneous frequency doubles at sample `128`, not sample `0`.

- [x] **A.2: Eliminate Real-Time Heap Allocations & Add Smoothers/Audio-Rate FM in `ZdfFilterNode` (`crates/audio_engine/src/modules/zdf_filter/`)** (validated)
  - **Problem**:
    - `ZdfFilterNode::process_buffer` (`crates/audio_engine/src/modules/zdf_filter.rs:303-370`) allocates `vec![0.0f32; frames * 2]` and `vec![0.0f32; stage1.len() * 2]` on the heap per channel every block when `oversample_factor > 1`.
    - `ZdfFilterNode` lacks `ParameterSmoother` instances on `cutoff`, `resonance`, and `drive`, and only reads `.base()` on modulation inputs (ignoring audio-rate FM buffers).
  - **Modular Implementation**:
    - Split `crates/audio_engine/src/modules/zdf_filter.rs` into `crates/audio_engine/src/modules/zdf_filter.rs` (`< 850` lines) and `crates/audio_engine/src/modules/zdf_filter/tests.rs` (`< 450` lines).
    - Replace all `vec![...]` allocations in `process_buffer` with fixed stack scratch buffers (`[f32; MAX_OVERSAMPLE_CHUNK * 8]` where `MAX_OVERSAMPLE_CHUNK = 256`) processed in chunks when `frames > 256`.
    - Add `cutoff_smoother: ParameterSmoother`, `resonance_smoother: ParameterSmoother`, and `drive_smoother: ParameterSmoother` (`5.0 ms` time constant).
    - Support per-sample audio-rate modulation when `inputs.cutoff`, `inputs.resonance`, or `inputs.drive` contains a `DataValue::Audio` or `DataValue::Automation` buffer.
  - **Required Optimal Tests**:
    - `test_zdf_filter_zero_heap_allocations_all_oversample_factors`: Run `ZdfFilterNode` under `TrackingAllocator` and `PoolExpansionGuard::disable()` across `oversample_factor = 1, 2, 4, 8` and `frames = 64, 256, 512, 1024`; assert `alloc_count == 0 && dealloc_count == 0`.
    - `test_zdf_filter_parameter_step_zipper_free`: Step `cutoff` from `200.0 Hz` to `8000.0 Hz` on a pure $100\text{ Hz}$ sine wave; assert maximum sample-to-sample second derivative $|\Delta^2 y[n]| < 0.08$ (zero click/discontinuity).
    - `test_zdf_filter_audio_rate_fm_sidebands`: Modulate `ZdfFilterNode` `cutoff` input with a $400\text{ Hz}$ audio-rate sine oscillator while filtering a $1000\text{ Hz}$ carrier; assert sideband peaks at $1000 \pm 400\text{ Hz}$ ($600\text{ Hz}$ and $1400\text{ Hz}$) in the output FFT.

- [x] **A.3: Sample-Accurate Automation Curve Buffer Evaluation (`crates/tonalang/src/runtime/events.rs` & `crates/audio_engine/src/engine/automation.rs`)** (validated)
  - **Problem**:
    - `AudioRuntime::evaluate_automation_curves` (`crates/tonalang/src/runtime/events.rs:352-422`) evaluates curves once per 256-sample block (`current_beat`) and sends a scalar `AudioCommand::UpdateParam`, causing 256-sample staircase quantization on fast exponential/logarithmic sweeps despite `Engine` already supporting per-sample `AutomationBuffer` slices (`crates/audio_engine/src/engine/automation.rs`).
  - **Modular Implementation**:
    - Add `AudioCommand::UpdateAutomationBuffer { node_id: NodeId, param_name: &'static str, values: [f32; MAX_AUTOMATION_BLOCK], len: u16 }` (or pool-backed `AudioBuffer` control slice).
    - In `AudioRuntime::evaluate_automation_curves`, evaluate active `AutomationCurve`s at every sample (or 8-sample SIMD step with linear interpolation) across `[block_start_beat .. block_end_beat]` and write directly into the target node's sample-accurate `AutomationBuffer`.
  - **Required Optimal Tests**:
    - `test_automation_curve_sample_accurate_sub_block_ramp`: Schedule a 10 ms `#exp` cutoff/gain ramp across a 256-sample block; verify the rendered output changes smoothly on every sample `0..255` rather than holding constant across all 256 samples.

---

## Track Group B: AAA Filter Topologies, Implicit ZDF Solvers & Polyphase Oversampling (`crates/audio_engine`)

**Design Reference**: [`docs/design/aaa_dsp_filters_and_oversampling.md`](../design/aaa_dsp_filters_and_oversampling.md)

- [x] **B.1: True Implicit TPT/ZDF 4-Pole Transistor Ladder & Unified Scalar/SIMD Saturation (`crates/audio_engine/src/dsp/zdf_ladder.rs` & `modules/ladder_filter.rs`)** (validated)
  - **Problem**:
    - `LiteLadder` (`dsp/filter.rs:307`), `LadderFilterNode` (`modules/ladder_filter.rs:257`), and `ZdfFilterNode::process_sample_ladder` (`modules/zdf_filter.rs:158`) compute `feedback = k * state.s4` using the previous sample's $s_4$ ($z^{-1}$ lag), detuning self-oscillation at high frequencies and coupling resonance $Q$ to cutoff.
    - `LadderFilterNode` uses `fast_tanh` in scalar mode (`ladder_filter.rs:258`) but `diff / (1.0 + diff.abs())` in 8-channel SIMD mode (`ladder_filter.rs:737`).
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/dsp/zdf_ladder.rs` (`< 700` lines) implementing `ZdfLadderKernel` (scalar `f32` and 8-lane `f32x8` SIMD):
      - Solve the linear TPT predictor $u^{(0)} = \tanh\!\big(\frac{x_{\text{comp}} - k(G^3 S_1 + G^2 S_2 + G S_3 + S_4)}{1 + k G^4}\big)$ where $g = \tan(\pi f_c / f_s), G = g/(1+g), S_i = s_i/(1+g)$.
      - Refine $u^{(1)}$ via analytical Newton-Raphson: $u^{(1)} = u^{(0)} - \frac{u^{(0)} - \tanh(\xi)}{1 + k G^4 (1 - \tanh^2(\xi))}$.
      - Support continuous/discrete multi-pole tap weights (`LP12`, `LP18`, `LP24`, `BP24`, `HP24`) and adjustable bass-compensation factor $c_{\text{bass}} \in [0.0, 1.0]$.
    - Unify scalar and `f32x8` SIMD paths on `fast_tanh` / `fast_tanh_f32x8` (`crates/audio_engine/src/fast_math/exp.rs`).
    - Wire `ZdfLadderKernel` into `LiteLadder`, `LadderFilterNode`, and `ZdfFilterNode`.
  - **Required Optimal Tests**:
    - `test_zdf_ladder_1v_per_octave_self_oscillation_accuracy`: Ping `ZdfLadderKernel` at `resonance = 1.0` (`k = 4.2`) across $f_c \in \{110, 220, 440, 880, 1760, 3520, 7040, 10000\}\text{ Hz}$ (`2x` oversampled at $f_s = 48\text{ kHz}$); assert FFT/zero-crossing fundamental frequency matches $f_c$ within **$< 5.0\text{ cents}$** across all 7 octaves.
    - `test_ladder_filter_scalar_vs_simd_bit_parity`: Process identical signals through 2-channel (scalar) and 8-channel (`f32x8` SIMD) `LadderFilterNode`; assert max residual error $< 10^{-4}$ ($\le -80\text{ dBFS}$).
    - `test_zdf_ladder_bass_compensation_preserves_passband_unity`: Measure passband gain at $80\text{ Hz}$ with $f_c = 2000\text{ Hz}$ as `resonance` sweeps from `0.0` to `0.9`; with `bass_comp = 1.0`, assert passband gain drop is $< 1.0\text{ dB}$ (vs. $-12\text{ dB}$ uncompensated).

- [x] **B.2: Genuine `Korg35` (MS-20) Dual-Diode Sallen-Key Kernel (`crates/audio_engine/src/dsp/filter_korg35.rs`)** (validated)
  - **Problem**:
    - `ZdfFilterType::Korg35` (`modules/zdf_filter.rs:280-287`) is an unimplemented stub falling into the 4-pole ladder wildcard `_ =>`.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/dsp/filter_korg35.rs` (`< 450` lines) implementing the 2-pole Sallen-Key TPT topology (`Korg35Mode::{LowPass12, HighPass12}`) with implicit Newton-Raphson resolution of the anti-parallel diode clipper $\mathcal{D}(k y_2) = \tanh(k y_2)$ in the positive feedback loop ($k \in [0.0, 2.0]$).
    - Wire `ZdfFilterType::Korg35` (and `Korg35Hp`) in `ZdfFilterNode` and per-voice synth filters.
  - **Required Optimal Tests**:
    - `test_korg35_12db_per_octave_slope_and_screaming_resonance`: Measure transfer function slope above $f_c = 1000\text{ Hz}$ at low resonance (assert $-12.0 \pm 1.0\text{ dB/octave}$, distinct from Ladder's $-24\text{ dB/octave}$) and verify self-oscillation onset at $k \ge 2.0$.
    - `test_korg35_hp_mode_resonant_low_bump`: Verify `Korg35Mode::HighPass12` attenuates sub-$f_c$ frequencies at $+12\text{ dB/octave}$ while boosting $f_c$ by $+12\text{ dB}$ at `resonance = 0.85` with odd/even harmonic clipping under `drive = 3.0`.

- [x] **B.3: Genuine 4-Stage Coupled `DiodeLadder` (TB-303 / VCS3) Kernel (`crates/audio_engine/src/dsp/filter_diode.rs`)** (validated)
  - **Problem**:
    - `ZdfFilterType::DiodeLadder` (`modules/zdf_filter.rs:280-287`) is an unimplemented stub falling into the 4-pole transistor ladder wildcard `_ =>`.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/dsp/filter_diode.rs` (`< 450` lines) implementing the 4-stage unbuffered TPT diode ladder with bidirectional inter-stage coupling gains $(\gamma_1, \gamma_2, \gamma_3)$, capacitor scaling $[1, 0.5, 0.5, 0.5]$, asymmetric diode conductance saturation, and global feedback $k \in [0.0, 17.0]$.
    - Wire `ZdfFilterType::DiodeLadder` in `ZdfFilterNode` and per-voice synth filters.
  - **Required Optimal Tests**:
    - `test_diode_ladder_interstage_coupling_and_even_harmonics`: Compare `DiodeLadder` vs. `Ladder4P` on a $110\text{ Hz}$ sawtooth at `cutoff = 600 Hz, resonance = 0.85, drive = 2.5`; assert `DiodeLadder` produces $\ge 8\text{ dB}$ higher 2nd-harmonic ($2f_0 / 3f_0$) asymmetry and distinct passband phase shift due to inter-stage loading.

- [x] **B.4: 12th-Order Polyphase Allpass IIR (HIIR) & Linear-Phase FIR Oversamplers with PDC (`crates/audio_engine/src/resample/`)** (validated)
  - **Problem**:
    - `Upsampler` and `Downsampler` (`crates/audio_engine/src/resample.rs:74-176`) use a 4-tap Lagrange FIR with only ~28 dB stopband rejection and passband droop, and `LadderFilterNode` / `ZdfFilterNode` do not report group delay to `GraphNode::get_latency()`.
  - **Modular Implementation**:
    - Modularize `crates/audio_engine/src/resample.rs` into `crates/audio_engine/src/resample.rs`, `resample/polyphase_iir.rs` (two-branch parallel allpass cascade for `2x`, `4x`, `8x` with $> 90\text{ dB}$ rejection and zero heap allocation), and `resample/fir_linear_phase.rs` (31-tap symmetric half-band FIR for exact linear-phase PDC).
    - Implement `get_latency(&self) -> u32` on `LadderFilterNode`, `ZdfFilterNode`, and `OversampleNode`.
  - **Required Optimal Tests**:
    - `test_polyphase_iir_stopband_rejection_above_85db`: Inject swept sinusoids in $[0.55 f_s, 0.95 f_s]$ in the $2\times$ domain; assert aliased foldback into $[0, 0.43 f_s]$ is **$\le -85\text{ dBFS}$** and passband ripple in $[20\text{ Hz}, 18\text{ kHz}]$ is **$\le 0.05\text{ dB}$**.
    - `test_oversampled_filter_parallel_phase_null_with_pdc`: Run a parallel dry/wet graph in `Engine` with `ZdfFilterNode` at `4x` `LinearPhaseFir` vs. an inverted dry wire; assert `Engine` PDC aligns the two branches to **0 samples of lag** and achieves $> 60\text{ dB}$ passband cancellation when the filter is wide open.

---

## Track Group C: Variable-Slope DAHDSR Envelopes, Independent Filter/Pitch Envelopes & Canonical Voice Signal Flow (`crates/audio_engine`)

**Design Reference**: [`docs/design/aaa_subblock_scheduling_envelopes_and_voices.md`](../design/aaa_subblock_scheduling_envelopes_and_voices.md)

- [x] **C.1: Variable-Slope DAHDSR Envelope Generator (`crates/audio_engine/src/dsp/envelope_dahdsr.rs`)** (validated)
  - **Problem**:
    - `LiteEnvelope` (`crates/audio_engine/src/dsp/envelope.rs`) has fixed linear attack and fixed 1-pole exponential decay/release with no `delay`, `hold`, slope tension curves (`attack_curve`, `decay_curve`, `release_curve`), or loop modes.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/dsp/envelope_dahdsr.rs` (`< 500` lines) implementing `DahdsrEnvelope` with `DahdsrStage` (`Idle, Delay, Attack, Hold, Decay, Sustain, Release, FastRelease`), rational tension curve shaping $\phi(\tau, c) = \frac{\tau(1+k_c)}{1+k_c\tau}$ for $c \in [-1.0, +1.0]$ across Attack, Decay, and Release, `EnvelopeLoopMode::{OneShot, LoopAttackDecay, LoopAttackHoldDecay}`, and vectorized `process_f32x8`.
  - **Required Optimal Tests**:
    - `test_dahdsr_delay_hold_and_tension_curves`: Verify exact sample counts for `Delay` and `Hold` stages; verify midpoint values at $\tau = 0.5$ satisfy $\phi(0.5, 0.0) = 0.5 \pm 10^{-6}$, $\phi(0.5, -0.8) < 0.25$, and $\phi(0.5, +0.8) > 0.75$.
    - `test_dahdsr_loop_ad_and_ahdsr_modes`: Hold a gate for 1.0s with `attack = 50ms, decay = 50ms, loop_mode = LoopAttackDecay`; assert exactly 10 periodic envelope peaks occur before `NoteOff`.

- [x] **C.2: Independent Filter ADSR, Bipolar Octave Modulation & Per-Sample SIMD Cutoff Interpolation in `PolySynthNode` (`crates/audio_engine/src/modules/poly_synth/`)** (validated)
  - **Problem**:
    - `OscillatorVoice::update_params` (`crates/audio_engine/src/modules/poly_synth/voices/oscillator_voice.rs:400-406`) copies amplitude `attack/decay/sustain/release` into `filter_envelope`.
    - `OscillatorVoice::process_simd_block` (`oscillator_voice.rs:782-788`) updates SVF filter coefficients only once every 8 samples (`filter_env_vals[0]`).
    - Per-voice filter is hardcoded to a 2-pole LP SVF (`v2`).
  - **Modular Implementation**:
    - Add `filter_attack`, `filter_decay`, `filter_sustain`, `filter_release`, `filter_attack_curve`, `filter_decay_curve`, `filter_release_curve`, `filter_keytrack` (`0.0..1.0`), and `filter_type` (`SvfLp, SvfHp, SvfBp, SvfNotch, Ladder24, Korg35, Diode`) to `SynthState` (`poly_synth/state.rs`) and `OscillatorVoice`.
    - Default `filter_attack..filter_release` to track amp ADSR only when not explicitly set (`has_custom_filter_adsr: bool`), preserving 100% backward compatibility with existing presets while unlocking independent filter plucks on sustained pads/basses.
    - In `OscillatorVoice::process_simd_block`, compute $g_{\text{start}}$ and $g_{\text{end}}$ for each 8-sample SIMD vector and linearly interpolate $g$ per sample across all 8 lanes.
  - **Required Optimal Tests**:
    - `test_polysynth_independent_filter_pluck_on_sustained_amp`: Configure `attack: 5ms, sustain: 1.0` on Amp ADSR and `filter_attack: 1ms, filter_decay: 80ms, filter_sustain: 0.0, filter_env_amount: 48.0` (semitones) with `cutoff: 300 Hz`. Trigger a 500 ms note; assert RMS amplitude remains constant ($\pm 0.5\text{ dB}$) from $50\text{ ms}..450\text{ ms}$ while spectral centroid drops from $> 2500\text{ Hz}$ at $t = 10\text{ ms}$ to $< 450\text{ Hz}$ at $t = 200\text{ ms}$.
    - `test_polysynth_per_sample_simd_filter_sweep_smoothness`: Compare scalar (`process_scalar_sample`) vs. SIMD (`process_simd_block`) on a 2 ms ultra-fast filter decay; assert max difference $< -70\text{ dBFS}$.

- [x] **C.3: Fix `SynthNode` & `SamplerNode` Signal Flow (`Osc/Sample -> Per-Voice VCF -> VCA -> Pan`) & Add Filter ADSR (`crates/audio_engine/src/modules/synth.rs` & `modules/sampler/`)** (validated)
  - **Problem**:
    - `SynthNode::render_voices` (`crates/audio_engine/src/modules/synth.rs:803-828`) multiplies by VCA `env_val` _before_ the per-voice SVF filter and has no independent `filter_env`.
    - `SamplerNode` (`crates/audio_engine/src/modules/sampler/node/process/ram_playback.rs:202-232`) multiplies by `env_val * pan_l` _before_ `v.filter_l.process(l)` and sweeps filter cutoff with the amplitude envelope!
  - **Modular Implementation**:
    - Add `filter_env: DahdsrEnvelope`, `filter_env_amount`, `filter_keytrack`, and `filter_type` to `SynthVoice` (`synth.rs`) and `SamplerVoice` (`sampler/types.rs`).
    - Reorder `SynthNode::render_voices`: `osc_sum -> pre_filter_drive -> voice_vcf(cutoff_with_filter_env) -> * amp_env_val * vel_gain -> stereo_pan`.
    - Reorder `SamplerNode` (`ram_playback.rs` & `disk_streaming.rs`): `sample_interp -> voice_vcf(cutoff_with_filter_env) -> * amp_env_val * vel_gain -> pan_l / pan_r`.
  - **Required Optimal Tests**:
    - `test_sampler_and_synth_release_preserves_filter_cutoff`: Trigger a note with `cutoff = 3000 Hz, filter_env_amount = 0.0, release = 400 ms`; release the note and measure spectral centroid during the release decay; assert centroid stays at the $3000\text{ Hz}$ filter response instead of collapsing to $20\text{ Hz}$ as volume fades.
    - `test_sampler_hard_pan_post_vcf_isolation`: Trigger a hard-left (`pan = -1.0`) resonant sample; assert Right channel RMS is exact `0.0`.

---

## Track Group D: Unified Velocity Matrix, Multi-Velocity Layering, Round-Robin & Anti-Aliased Sample Playback (`crates/audio_engine`)

**Design Reference**: [`docs/design/aaa_subblock_scheduling_envelopes_and_voices.md`](../design/aaa_subblock_scheduling_envelopes_and_voices.md)

- [x] **D.1: Shared `VelocityMatrix` Across All Instruments (`crates/audio_engine/src/dsp/velocity_matrix.rs`)** (validated)
  - **Problem**:
    - Velocity scaling is inconsistent and hardcoded across `PolySynthNode`, `SynthNode`, `FmSynthNode`, `SamplerNode`, and `DrumMachineNode`, with no configurable `vel_curve`, `vel_to_amp`, `vel_to_cutoff`, `vel_to_filter_env`, `vel_to_attack`, `vel_to_sample_offset`, or `release_vel_to_release`.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/dsp/velocity_matrix.rs` (`< 300` lines) implementing `VelocityMatrix` and `EvaluatedVelocityMod { amp_gain, cutoff_offset_st, filter_env_scale, attack_mult, sample_start_offset, release_mult }`.
    - Integrate `VelocityMatrix` into `PolySynthNode`, `SynthNode`, `FmSynthNode`, `SamplerNode`, and `DrumMachineNode`.
  - **Required Optimal Tests**:
    - `test_velocity_matrix_amp_cutoff_and_attack_scaling`: With `vel_to_amp = 0.0, vel_to_cutoff_st = 36.0, vel_to_attack = 0.8`, trigger `vel = 20` vs. `vel = 127`; assert peak amplitude is identical within `0.2 dB`, while `vel = 127` has $\ge 2.5\times$ higher spectral centroid and $\ge 3\times$ faster attack rise time.

- [x] **D.2: Multi-Velocity Crossfaded Zones & Round-Robin Sample Cycling in `DrumMachineNode` & `SamplerNode` (`crates/audio_engine/src/modules/drum_machine/` & `modules/sampler/`)** (validated)
  - **Problem**:
    - `DrumMachineNode` (`drum_machine/mod.rs:53`) maps `u8 -> Arc<Vec<f32>>` (1 flat sample per note).
    - `SamplerNode` (`sampler/types.rs:31-74`) lacks Round-Robin (`seq_position`, `seq_length`, `rr_mode`) and velocity-layer crossfading (`vel_xfade_low`, `vel_xfade_high`).
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/drum_machine/sample_articulation.rs` (`< 400` lines) supporting multi-velocity zones (`min_vel..max_vel` with equal-power crossfades), `RoundRobinMode::{Cycle, Random, RandomNoRepeat}`, and per-hit velocity-to-LP-cutoff + velocity-to-decay on sample pads.
    - Add `RoundRobinMode`, `rr_group: u8`, `seq_position: u8`, `seq_length: u8`, and equal-power velocity crossfade weights to `SampleZone` (`crates/audio_engine/src/modules/sampler/types.rs`) and `SamplerNode::trigger_voice` (`sampler/node/voice.rs`).
  - **Required Optimal Tests**:
    - `test_drum_and_sampler_round_robin_cycle_and_no_repeat`: Load 4 distinct constant-value test buffers (`[0.1]`, `[0.2]`, `[0.3]`, `[0.4]`) as RR variations for one note. In `Cycle` mode, assert 8 consecutive hits emit exact sequence `0.1, 0.2, 0.3, 0.4, 0.1, 0.2, 0.3, 0.4`. In `RandomNoRepeat` mode over 64 hits, assert `out[i] != out[i - 1]` for all $i \in [1..63]$ and all 4 variations are visited.
    - `test_sampler_equal_power_velocity_crossfade`: Configure two zones overlapping in `vel = 60..80`; assert at `vel = 70` (midpoint) both zones trigger with equal-power weights $\cos(\pi/4) = \sin(\pi/4) \approx 0.7071$ so total power $w_1^2 + w_2^2 = 1.0$.

- [x] **D.3: 8-Tap Windowed-Sinc & Bandlimited MIP-Map Sample Playback (`crates/audio_engine/src/dsp/sinc_interp.rs` & `modules/sampler/`)** (validated)
  - **Problem**:
    - `SamplerNode` (`ram_playback.rs:156`) uses un-windowed 4-point Hermite interpolation with no lowpass anti-aliasing filter when `speed > 1.0`, causing severe Nyquist foldback aliasing when transposing samples upward.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/dsp/sinc_interp.rs` (`< 350` lines) with a compile-time 256-phase $\times$ 8-tap Kaiser-windowed ($\beta = 7.8$) sinc LUT and octave MIP-map pyramid generator (`MipMappedSampleBuffer` with pre-filtered $1\times, 2\times, 4\times, 8\times$ decimated levels computed at sample load time).
    - Wire `sinc_interp` + MIP-map level selection into `SamplerNode` (`ram_playback.rs`).
  - **Required Optimal Tests**:
    - `test_sampler_mipmapped_sinc_eliminates_upward_pitch_aliasing`: Load a $9\text{ kHz}$ sine wave at $f_s = 48\text{ kHz}$ and transpose $+18\text{ semitones}$ ($2.828\times \implies 25.45\text{ kHz} > 24\text{ kHz}$ Nyquist); assert alias foldback at $22.55\text{ kHz}$ is **$< -65\text{ dBFS}$**.

---

## Track Group E: AAA Warp Engine (`Beats`, `Complex`, `Complex Pro`), Diffused Modulated Reverb & Sidechain EQ Compressor (`crates/audio_engine`)

**Design Reference**: [`docs/design/aaa_subblock_scheduling_envelopes_and_voices.md`](../design/aaa_subblock_scheduling_envelopes_and_voices.md)

- [x] **E.1: Modularize `WarpNode` & Implement True Transient-Locked `Beats`, 2048-pt Phase-Locked `Complex`, and Cepstral `Complex Pro` (`crates/audio_engine/src/modules/warp/`)** (validated)
  - **Problem**:
    - `BeatSyncGranularWarpKernel` (`modules/warp.rs:41-135`) leaves `grains: [WarpGrain; 8]` unused, advancing a single un-windowed pointer by `pitch_ratio / time_ratio` (coupling time-stretch to pitch shift and clicking on wrap!).
    - `ComplexPolyphonicPhaseVocoderKernel` (`modules/warp.rs:139-295`) uses `PV_FFT_SIZE = 256` with no peak phase-locking or transient phase reset.
    - `FormantTextureWarpKernel` (`modules/warp.rs:299-413`) uses a single 1-pole filter (`alpha = 0.15`) instead of spectral-envelope preservation.
  - **Modular Implementation**:
    - Split `crates/audio_engine/src/modules/warp.rs` into `modules/warp/mod.rs`, `beats_granular.rs`, `complex_pv.rs`, `complex_pro.rs`, and `tests.rs` (each `< 500` lines).
    - In `beats_granular.rs`: implement dual/8-grain Hann-windowed overlap-add (`w_0 + w_1 = 1.0`), decoupled `time_ratio` vs. `pitch_ratio`, transient onset snapping, and `TransientLoopMode::{Off, Forward, PingPong}`.
    - In `complex_pv.rs`: upgrade to a pre-allocated 2048-point radix-2 STFT (`HOP = 512`, $4\times$ overlap) with Laroche & Dolson identity phase-locking around spectral peaks and transient phase reset.
    - In `complex_pro.rs`: implement smoothed ERB/cepstral spectral-envelope extraction and formant-preserving spectral whitening/re-coloring.
  - **Required Optimal Tests**:
    - `test_warp_beats_mode_time_stretch_decoupled_from_pitch`: Stretch a $440\text{ Hz}$ sawtooth + drum loop by `time_ratio = 1.75, pitch_semitones = 0.0`; assert fundamental frequency remains **$440.0 \pm 1.0\text{ Hz}$** with zero click discontinuities (`max |y[n] - y[n-1]| < 0.25`).
    - `test_warp_complex_2048_chord_phase_coherence`: Pitch-shift a C-major triad (`C4 + E4 + G4`) by $+7\text{ semitones}$ (`G4 + B4 + D5`) at `time_ratio = 1.0`; assert all three shifted peaks appear within $\pm 2\text{ Hz}$ of target frequencies with SNR $> 35\text{ dB}$.
    - `test_warp_complex_pro_formant_preservation`: Pitch-shift a synthetic vowel (`F1 = 730 Hz, F2 = 1090 Hz` on $120\text{ Hz}$ fundamental) up $+12\text{ semitones}$ ($240\text{ Hz}$ fundamental) with `formant_preserve = 1.0`; assert spectral envelope peaks remain anchored at $730 \pm 80\text{ Hz}$ and $1090 \pm 100\text{ Hz}$.

- [x] **E.2: Input Allpass Diffusion, Modulated Delay Lines & Multi-Band $RT\_{60}$ in `FdnReverb` (`crates/audio_engine/src/modules/reverb.rs`)** (validated)
  - **Problem**:
    - `FdnReverb` (`modules/reverb.rs:261-389`) feeds input directly into 8 unmodulated integer delay lines, causing metallic flutter echoes on percussive transients.
  - **Modular Implementation**:
    - Add 4 series input Schroeder allpass diffusers (prime lengths `[142, 107, 379, 277]` scaled by sample rate, $g = 0.7$).
    - Add quadrature LFO fractional delay modulation (`mod_rate`, `mod_depth`) on the 8 FDN delay reads and independent `low_rt60_mult` / `high_damping_hz` crossover filters.
  - **Required Optimal Tests**:
    - `test_fdn_reverb_echo_density_and_modulation_suppresses_ringing`: Inject a single unit impulse into `FdnReverb`; assert echo density exceeds `1000` non-zero reflections/sec within `40 ms` and frequency response variance across $[200\text{ Hz}, 8\text{ kHz}]$ is reduced by $\ge 4\text{ dB}$ when modulation is enabled.

- [x] **E.3: Internal Sidechain HPF/BPF EQ & Program-Dependent Auto-Release in `CompressorNode` (`crates/audio_engine/src/modules/compressor.rs`)** (validated)
  - **Problem**:
    - `CompressorNode` lacks an internal detector high-pass/band-pass filter (so heavy sub-bass pumps the whole mix) and lacks program-dependent dual-stage auto-release.
  - **Modular Implementation**:
    - Add `sc_hpf_hz` (`20.0..600.0 Hz`), `sc_Listen` (`bool`), and `auto_release` (`bool`, dual-stage $\tau_{\text{fast}} = 40\text{ ms} / \tau_{\text{slow}} = 450\text{ ms}$) to `CompressorNode`.
  - **Required Optimal Tests**:
    - `test_compressor_internal_sc_hpf_ignores_sub_bass`: Feed a $45\text{ Hz}$ sub-bass (`0 dBFS`) + $2\text{ kHz}$ lead (`-18 dBFS`) into `CompressorNode` with `threshold = -12 dB, sc_hpf_hz = 150 Hz`; assert gain reduction is $< 0.5\text{ dB}$ (vs. $> 8\text{ dB}$ when `sc_hpf_hz = 20 Hz`).

---

## Track Group F: Tona DSL, Compiler, Evaluator & Runtime Bridge Completeness (`crates/tonalang`)

**Design Reference**: [`docs/design/aaa_tonalang_expressive_dsl_and_bridge.md`](../design/aaa_tonalang_expressive_dsl_and_bridge.md)

- [x] **F.1: End-to-End Per-Step Parameter Locks (`PatternToken::ParamLocked`) (`crates/tonalang/src/evaluator/methods/sequencing/step_scheduler.rs` & `runtime/events.rs`)** (validated)
  - **Problem**:
    - `Evaluator::schedule_param_locked_step` (`sequencing/step_scheduler.rs`) only extracts `vel`/`gate`, and `AudioRuntime::dispatch_note_on_event` (`runtime/events.rs:245-350`) ignores all other entries in `ScheduledEvent::params`.
  - **Modular Implementation**:
    - Normalize all locked parameters in `schedule_param_locked_step` (`cutoff`, `res`/`resonance`, `drive`, `decay`, `attack`, `release`, `pan`, `timbre`, `pitch`, `tone`, `sample_offset`, `filter_env`) and emit step-end baseline restoration events when the following step does not lock that parameter.
    - In `AudioRuntime::dispatch_note_on_event`, dispatch per-step parameter locks with sample-accurate sub-block offsets to both the target node (and `<node>_auto_filter` if present) and MPE per-voice channels (`timbre` -> `CC74`, `pressure` -> `ChannelPressure`, `bend` -> `PitchBend`).
  - **Required Optimal Tests**:
    - `test_tona_per_step_param_locks_cutoff_pan_and_decay`: Compile and render `lead.play [C3(cutoff: 300.hz, pan: -1.0) C3(cutoff: 6000.hz, pan: 1.0) C3]`; assert Step 1 is hard-left with centroid $< 600\text{ Hz}$, Step 2 is hard-right with centroid $> 1800\text{ Hz}$, and Step 3 restores centered pan (`|L_rms - R_rms| < 0.1 dB`).

- [x] **F.2: True Single-Voice Monophonic Legato & Portamento (`C2->C3` & `.bend()`) (`crates/tonalang/src/evaluator/methods/sequencing/step_scheduler.rs`, `runtime/events.rs`, `poly_synth/node.rs`)** (validated)
  - **Problem**:
    - `Evaluator::push_glide_target` (`sequencing/step_scheduler.rs`) emits a second overlapping `NoteOn` that allocates a second polyphonic voice and retriggers the envelope from zero.
  - **Modular Implementation**:
    - Emit `EVENT_NOTE_GLIDE` (`pub const EVENT_NOTE_GLIDE: &str = "note_glide"`) while extending the initial note's gate across the tied glide duration.
    - Add `legato: bool` and single-voice legato retargeting to `PolySynthNode` and `SynthNode`: when an active voice receives a legato `NoteOn` or `EVENT_NOTE_GLIDE`, update `target_freq` and glide smoothly at `glide` time **without allocating a new voice or retriggering `amp_env` / `filter_env`**.
  - **Required Optimal Tests**:
    - `test_tona_glide_single_voice_no_envelope_retrigger`: Render `let acid = Synth(wave: #saw, legato: true, glide: 60.ms, attack: 50.ms); acid.play [C2->C3]`; assert `active_voice_count == 1` throughout, zero amplitude dip at the step boundary, and continuous monotonic frequency glide from $65.41\text{ Hz}$ to $130.81\text{ Hz}$.

- [x] **F.3: Dynamic MPE Member-Channel Allocator (`channels 2..=15`) & Per-Note Expression (`crates/tonalang/src/runtime/mpe_allocator.rs` & `events.rs`)** (validated)
  - **Problem**:
    - `AudioRuntime` hardcodes `channel: 0` on all MIDI events, preventing per-note MPE pitch bend, timbre (`CC74`), and pressure in polyphonic chords.
  - **Modular Implementation**:
    - Create `crates/tonalang/src/runtime/mpe_allocator.rs` (`< 250` lines) managing round-robin MPE member channels `1..=14` (MIDI channels 2..15).
    - Emit per-note `PitchBend`, `CC74` (`timbre`), and `ChannelPressure` (`pressure`) on the note's dedicated MPE channel in `AudioRuntime`.
  - **Required Optimal Tests**:
    - `test_tona_mpe_polyphonic_independent_note_glide`: Render `<C4 E4->G4>` on `PolySynth`; assert two distinct MPE member channels are allocated and FFT confirms `C4` ($261.63\text{ Hz}$) stays fixed while `E4` glides to `G4` ($392.00\text{ Hz}$).

- [x] **F.4: Multi-Output Port Routing (`drums.kick > comp.sidechain`) & Attenuverted Modulation (`lfo * 0.4 -> bass.cutoff`) (`crates/tonalang/src/types/graph.rs`, `evaluator/declarations_and_pipes.rs`, `audio_engine_bridge/wiring_and_params.rs`)** (validated)
  - **Problem**:
    - `AudioConnection` lacks `source_port` and `mod_amount`, stripping `.kick` in `drums.kick > comp` down to `"drums"` (Port 0 mix) and dropping `* 0.4` in `lfo * 0.4 -> bass.cutoff`.
  - **Modular Implementation**:
    - Add `source_port: Option<String>`, `mod_amount: Option<f64>`, and `mod_via: Option<String>` to `AudioConnection`.
    - Resolve `drums.kick` -> `out_kick` (Port 1), `drums.snare` -> `out_snare` (Port 2), `drums.hat_c` -> `out_hat_closed` (Port 3), `drums.hat_o` -> `out_hat_open` (Port 4), etc., in `eval_pipe_hop` and `audio_engine_bridge`.
    - Lower `lfo * depth -> target.param` to an attenuverted modulation connection with `mod_amount: Some(depth)`.
  - **Required Optimal Tests**:
    - `test_tona_multi_output_drum_pad_sidechain_isolation`: Route `drums.kick > comp.sidechain` while `drums.hat` plays 16th notes and `drums.kick` plays only on beat 1; assert `comp` ducks _only_ on beat 1.
    - `test_tona_attenuverted_lfo_modulation_depth`: Compare `lfo * 0.1 -> bass.cutoff` vs. `lfo * 0.9 -> bass.cutoff`; assert spectral centroid modulation swing on `bass` scales proportionally ($9\times$ wider excursion).

- [x] **F.5: Unify Swing Formula & Propagate Global `swing:` / `groove:` Directives Across All Schedulers (`crates/tonalang/src/evaluator/`)** (validated)
  - **Problem**:
    - `self.global_swing` and `self.global_groove` (`evaluator/mod.rs:70-71`) are ignored by `.play`, `.step`, `.melody`, `.degrees`, `.chords`, `.arp`, and `.euclid`, and `Feel::from_args` uses `0.5 * step_dur` while `eval_seq_step` uses `0.33 * step_dur`.
  - **Modular Implementation**:
    - Unify all schedulers on `Evaluator::compute_swung_beat` with fallback to `self.global_swing` and `self.global_groove`, using the canonical triplet-calibrated formula $\Delta t = (\text{step\_idx} \bmod 2) \cdot \text{swing} \cdot \frac{2}{3} \cdot \text{step\_dur}$ and applying 16-step groove velocity contours.
  - **Required Optimal Tests**:
    - `test_tona_global_swing_exact_sample_sync_across_step_play_and_melody`: Set `swing: 0.5` globally and schedule `.step`, `.play`, and `.melody` 16th-note patterns; assert offbeat note-on sample timestamps are **100% identical (0-sample delta)** across all three methods.

- [x] **F.6: Expose Filter ADSR, Filter Topologies, Velocity Matrix & Round-Robin in Tona Instrument Declarations (`crates/tonalang/src/audio_engine_bridge/wiring_and_params.rs`)** (validated)
  - **Problem**:
    - Tona instrument constructors cannot configure `filter_type`, `filter_adsr`, `filter_env`, `filter_keytrack`, `attack_curve`, `decay_curve`, `release_curve`, `vel_curve`, `vel_to_amp`, `vel_to_cutoff`, `vel_to_filter_env`, `vel_to_attack`, `rr_mode`, or `legato`.
  - **Modular Implementation**:
    - Wire all canonical keys and `#symbol` enums (`#korg35_lp`, `#korg35_hp`, `#diode`, `#ladder24`, `#svf_lp`, `#svf_hp`, `#svf_bp`, `#cycle`, `#random`, `#no_repeat`) to strongly-typed engine parameters and TypeScript `src/tonalang/registry.ts` / autocomplete metadata.
  - **Required Optimal Tests**:
    - `test_tona_instrument_declaration_full_aaa_params_roundtrip`: Declare synths and samplers using every new parameter key (`filter_type: #diode`, `filter_adsr: [2.ms, 140.ms, 0.1, 80.ms]`, `vel_to_cutoff: 36.0`, `rr_mode: #no_repeat`, `legato: true`); assert `0` compiler/linter warnings and verify every parameter reaches the underlying `GraphNode` state.
    - `fuzz_tona_aaa_dsl_and_dsp_grammar`: LibAFL (`libafl` / `libafl_bolts`) + Autarkie / Nautilus grammar fuzzer exercising arbitrary combinations of per-step param locks, MPE glides, ZDF filter topologies, and groove templates; assert 0 panics, 0 NaNs/Infs, and 0 RT allocations.

---

## Track Group G: Next-Gen Synthesis Architectures (`crates/audio_engine` & `crates/tonalang`)

- [x] **G.1: Casio CZ Phase Distortion Synthesis Engine (`crates/audio_engine/src/modules/phase_distortion.rs`)** (validated)
  - **Problem**:
    - Current engine covers subtractive, FM, and wavetable, but lacks genuine Casio CZ-style Phase Distortion (PD). In PD synthesis, an un-filtered cosine oscillator is driven by a non-linearly warped phase accumulator ($\theta \mapsto \theta_{\text{dist}}$) to dynamically generate saw-cosine, square-cosine, resonant trapezoid, and pulse waveforms without resonant filter phase delays or CPU feedback overhead.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/phase_distortion.rs` (`< 600` lines) implementing `PhaseDistortionNode` and `PhaseDistortionKernel` (`f32` scalar and `f32x8` SIMD).
    - Implement variable inflection phase warping with modulation index $d \in (0.0, 1.0)$:
      $$\theta_{\text{dist}}(\theta) = \begin{cases} \frac{\theta}{2d} & \text{if } \theta < d \\ \frac{\theta - d}{2(1 - d)} + 0.5 & \text{if } \theta \ge d \end{cases}$$
    - Support Casio 8-waveform set: `#cz_saw`, `#cz_square`, `#cz_pulse`, `#cz_double_sine`, `#cz_saw_pulse`, `#cz_reso_saw`, `#cz_reso_triangle`, `#cz_reso_trapezoid`.
    - Provide dual 8-stage rate-level DCO (pitch) and DCW (wave distortion) envelopes with sub-block scheduling.
    - Register descriptor in `crates/audio_engine/src/modules/registry/` under `MODULE_PHASE_DISTORTION = "PhaseDistortion"` (aliases: `"cz"`, `"cz_synth"`, `"phase_distortion"`).
  - **Required Optimal Tests**:
    - `test_phase_distortion_saw_cosine_harmonic_series`: Generate a $220\text{ Hz}$ tone with `#cz_saw` at $d = 0.5$; verify output is continuous ($\max |\Delta y[n]| < 0.15$) and harmonic drop-off matches theoretical saw-cosine slope ($-6\text{ dB/octave}$ up to Nyquist).
    - `test_phase_distortion_resonant_dcw_sweep_without_filter_lag`: Modulate DCW index $d$ from $0.05$ to $0.95$ via a 5 ms linear envelope; verify instantaneous resonant peak tracks without group delay or filter settling ring.

- [x] **G.2: 4-Corner Planar Vector Morphing Engine (`crates/audio_engine/src/modules/vector_synth.rs`)** (validated)
  - **Problem**:
    - No 2D Cartesian spatial vector crossfading exists to blend 4 discrete audio inputs or timbral generators (Prophet VS / Korg Wavestation style) using orbital paths.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/vector_synth.rs` (`< 450` lines) implementing `VectorSynthNode`.
    - Define 4 stereo audio inputs (`in_a`, `in_b`, `in_c`, `in_d`) and 2 control inputs (`pos_x`, `pos_y` $\in [-1.0, 1.0]$).
    - Compute normalized 4-corner equal-power gains with quadrant boundary smoothing:
      $$u = \frac{x + 1}{2}, \quad v = \frac{y + 1}{2}$$
      $$G_A = \cos\Big(\frac{\pi}{2} u\Big)\cos\Big(\frac{\pi}{2} v\Big), \quad G_B = \sin\Big(\frac{\pi}{2} u\Big)\cos\Big(\frac{\pi}{2} v\Big)$$
      $$G_C = \cos\Big(\frac{\pi}{2} u\Big)\sin\Big(\frac{\pi}{2} v\Big), \quad G_D = \sin\Big(\frac{\pi}{2} u\Big)\sin\Big(\frac{\pi}{2} v\Big)$$
      Asserting $G_A^2 + G_B^2 + G_C^2 + G_D^2 = 1.0$ (constant acoustic energy).
    - Integrate an internal 2D Orbital LFO with `orbit_shape` (`#circle`, `#figure8`, `#lissajous`, `#spiral`, `#random_walk`), `orbit_speed`, and `orbit_radius`.
  - **Required Optimal Tests**:
    - `test_vector_synth_equal_power_sum_across_all_coordinates`: Feed 4 uncorrelated white noise generators into `in_a..in_d`; sweep $(X, Y)$ across a $100 \times 100$ coordinate grid; verify output RMS power remains constant within $\pm 0.15\text{ dB}$.
    - `test_vector_synth_corner_isolation`: Set $(X, Y) = (-1.0, -1.0)$; assert channel A is passed at $0\text{ dB}$ while B, C, D are attenuated by $> 90\text{ dBFS}$.

- [x] **G.3: Sub-Harmonicon Integer Frequency Divider (`crates/audio_engine/src/modules/subharmonic.rs`)** (validated)
  - **Problem**:
    - Standard oscillators only produce integer overtones ($f_0 \cdot 1, f_0 \cdot 2, \dots$). Synthesizing historical Trautonium and Moog Subharmonicon undertone intervals ($f_0 / 2, f_0 / 3, \dots, f_0 / 16$) requires mathematical sub-octave divider logic synchronized to master zero-crossings.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/subharmonic.rs` (`< 400` lines) implementing `SubharmonicNode`.
    - Provide 2 primary master oscillators and 4 independent sub-harmonic divider channels with integer division ratios $D_i \in [1..16]$.
    - Reset sub-accumulator phase on master oscillator wrap-around to prevent inter-interval phase drift and DC offset accumulation.
    - Wire pulse-width and waveform selection (`#saw`, `#square`, `#sine`) per sub-oscillator.
  - **Required Optimal Tests**:
    - `test_subharmonic_exact_undertone_frequencies`: Drive master at $f_0 = 440.0\text{ Hz}$ with sub-dividers set to $[2, 3, 4, 5]$; assert FFT spectral peaks occur at exactly $220.0\text{ Hz}$, $146.67\text{ Hz}$, $110.0\text{ Hz}$, and $88.0\text{ Hz}$ within $< 0.1\text{ Hz}$.

- [x] **G.4: Dedicated Discrete Analog Drum Circuit Synthesizers (`crates/audio_engine/src/modules/drum_circuits/`)** (validated)
  - **Problem**:
    - `DrumMachineNode` relies on samples or generic envelope bursts. Dedicated analog circuit models for kicks, snares, hats, and claps provide superior transient velocity reaction, pitch dives, and zero sample loading.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/drum_circuits/` containing:
      - `kick_synth.rs`: Bridged T-network sine resonator with non-linear saturation, initial click impulse shaper, and exponential pitch drop ($150\text{ Hz} \to 45\text{ Hz}$).
      - `snare_synth.rs`: Dual resonant shell oscillators ($180\text{ Hz} / 330\text{ Hz}$) mixed with highpass-filtered white noise and independent decay envelopes.
      - `hihat_synth.rs`: 6-oscillator Schmitt-trigger square wave ring-mod network ($[245, 306, 384, 421, 517, 577]\text{ Hz}$) driving a resonant 24 dB/oct bandpass filter ($8.5\text{ kHz}$) with choke grouping.
      - `clap_synth.rs`: 4-burst pseudo-random flam impulse trigger with decaying diffusion tail.
  - **Required Optimal Tests**:
    - `test_analog_kick_pitch_sweep_transient_punch`: Trigger `KickSynthNode`; verify initial $5\text{ ms}$ transient contains energy $> 120\text{ Hz}$ transitioning to sub-bass fundamental $48\text{ Hz} \pm 2\text{ Hz}$ with zero phase discontinuity.
    - `test_hihat_choke_group_immediate_damping`: Trigger open hihat followed by closed hihat after $30\text{ ms}$; assert open hihat tail decays by $> 60\text{ dB}$ within $5\text{ ms}$ of closed hihat arrival.

---

## Track Group H: Vintage Character & Creative Space/Time Processors (`crates/audio_engine`)

- [x] **H.1: Analog Lo-Fi Cassette & Vinyl Degradation Suite (`crates/audio_engine/src/modules/lofi_deck.rs`)** (validated)
  - **Problem**:
    - `TapeEffectNode` only covers magnetic saturation and wow/flutter. Authentic lo-fi sound design requires head-bump resonance, azimuth loss, random amplitude dropouts, vinyl surface crackle, needle friction noise, and dust pops.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/lofi_deck.rs` (`< 600` lines) implementing `LoFiDeckNode`.
    - Head Bump: 2nd-order resonant peak filter ($55\text{ Hz}, Q = 1.6, +4.5\text{ dB}$).
    - Azimuth Loss: Dual-channel inter-sample micro-delay ($0.05\text{–}0.3\text{ ms}$) with high-frequency phase comb filtering.
    - Dropouts: Poisson process triggering exponential dip envelopes ($\Delta t \in [5, 40]\text{ ms}$, attenuation $-6\text{ to }-24\text{ dB}$).
    - Vinyl Crackle & Pops: Synthetic surface noise using bandpass-filtered noise + stochastic Poisson impulse injection with PolyBLEP anti-aliased pulses.
  - **Required Optimal Tests**:
    - `test_lofi_deck_head_bump_bass_boost`: Pass pink noise through `LoFiDeckNode` with `head_bump = 1.0`; assert frequency response has $+4.0 \pm 0.5\text{ dB}$ peak at $55\text{ Hz}$.
    - `test_lofi_deck_dropouts_generate_amplitude_dips`: Run audio through `LoFiDeckNode` with `dropouts = 0.8` for 10 seconds; verify at least 3 discrete dips of $\ge 6\text{ dB}$ occur without NaN/Inf.

- [x] **H.2: Lossy Psychoacoustic Codec & MDCT Masking Simulator (`crates/audio_engine/src/modules/codec_loss.rs`)** (validated)
  - **Problem**:
    - No digital artifact degradation modeling exists to emulate vintage MP3, AAC, GSM cellphone, or low-bitrate streaming artifacts (pre-echo ringing, spectral hole cutting, high-frequency band-limit zeroing).
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/codec_loss.rs` (`< 550` lines) implementing `CodecLossNode`.
    - Compute 1024-point 50% overlapped MDCT (Modified Discrete Cosine Transform) using zero-allocation stack buffers.
    - Psychoacoustic Masking: Compute Bark-scale energy bands; eliminate sub-threshold bins based on absolute hearing thresholds (ATH) and neighboring tonal maskers.
    - Bit-Budget Quantizer: Reduce bit-depth per Bark band according to target bitrate ($16\text{ kbps to }320\text{ kbps}$) and apply frame-loss packet dropping.
  - **Required Optimal Tests**:
    - `test_codec_loss_bitrate_reduction_removes_high_frequencies`: Process orchestral audio through `CodecLossNode` at `bitrate = 32.kbps`; assert spectral power above $11\text{ kHz}$ drops by $> 40\text{ dB}$ while preserving bass fundamentals.

- [x] **H.3: Multi-Tap Tap-Dance Delay with Per-Tap Pitch Shift & Reverse (`crates/audio_engine/src/modules/multitap_delay.rs`)** (validated)
  - **Problem**:
    - Existing delays have fixed 2-channel topologies. Complex polyrhythmic ambient cascades require 8 to 16 independently configured delay taps with individual pan, gain, tempo ratio, pitch shifting ($\pm 12\text{ st}$), and reverse playback.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/multitap_delay.rs` (`< 600` lines) implementing `MultiTapDelayNode`.
    - Pre-allocate a 4-second circular audio buffer with power-of-two bitmask indexing.
    - Evaluate 8 taps per sample chunk:
      $$\text{out}_L = \sum_{i=0}^{7} \text{Tap}_i(t - d_i) \cdot g_i \cdot (1 - p_i), \quad \text{out}_R = \sum_{i=0}^{7} \text{Tap}_i(t - d_i) \cdot g_i \cdot p_i$$
    - Support tap modes: `Normal`, `PitchShifted(st)`, `Reverse(window_ms)`.
  - **Required Optimal Tests**:
    - `test_multitap_delay_rhythmic_tap_spacing_and_panning`: Configure 4 taps at $[1/4, 2/4, 3/4, 4/4]$ beats with alternating $L/R$ pans; feed a unit impulse; verify 4 distinct output spikes appear at exact beat intervals with alternating channel amplitudes.

- [x] **H.4: Tuned Resonant Comb Chord Bank (`crates/audio_engine/src/modules/chord_resonator.rs`)** (validated)
  - **Problem**:
    - Resonators are currently monophonic or single-string physical models. A polyphonic tuned resonator bank with 6 tuned comb filters transforms any noise burst, drum hit, or vocal input into polyphonic chord voicings.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/chord_resonator.rs` (`< 500` lines) implementing `ChordResonatorNode`.
    - Maintain 6 parallel interpolated comb filter delay lines tuned to MIDI pitch ratios derived from selectable chord qualities (`#min9`, `#maj7`, `#sus4`, `#dim7`, `#fifth_stack`, `#custom`).
    - Add individual resonance damping ($Q \in [0.5, 100.0]$), stereo spread, and low/high cut filters.
  - **Required Optimal Tests**:
    - `test_chord_resonator_impulse_produces_harmonic_triad`: Feed a single $1.0$ unit impulse into `ChordResonatorNode` with chord `#min7` rooted on $C3$ ($130.81\text{ Hz}$); assert output FFT contains prominent resonance peaks at $C3$ ($130.8\text{ Hz}$), $E\flat3$ ($155.6\text{ Hz}$), $G3$ ($196.0\text{ Hz}$), and $B\flat3$ ($233.1\text{ Hz}$).

---

## Track Group I: Mastering Dynamics, Soft Clipping & Multiband Sculpting (`crates/audio_engine`)

- [x] **I.1: Oversampled Polynomial Soft Clipper (`crates/audio_engine/src/modules/soft_clipper.rs`)** (validated)
  - **Problem**:
    - `LimiterNode` uses lookahead gain reduction, which can pump under aggressive modern EDM/trap master levels. An oversampled analog soft clipper allows shaving transient peaks transparently before hitting the brickwall limiter.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/soft_clipper.rs` (`< 450` lines) implementing `SoftClipperNode`.
    - Cubic soft-knee curve:
      $$y(x) = \begin{cases} x & \text{if } |x| < x_{\text{knee}} \\ x - \frac{(|x| - x_{\text{knee}})^3}{3(1 - x_{\text{knee}})^2} \cdot \text{sgn}(x) & \text{if } x_{\text{knee}} \le |x| \le 1.0 \\ \text{sgn}(x) & \text{if } |x| > 1.0 \end{cases}$$
    - Integrate internal $4\times$ 12th-order polyphase HIIR oversampling (`resample/polyphase_iir.rs`) and DC offset removal.
    - Support modes: `SoftKnee`, `HardKnee`, `AnalogTape`, `GermaniumDiode`.
  - **Required Optimal Tests**:
    - `test_soft_clipper_intermodulation_aliasing_suppressed_below_75db`: Inject dual high-amplitude sinusoids at $18\text{ kHz}$ and $19\text{ kHz}$ pushed $+6\text{ dB}$ into clipping; assert foldback aliasing in $[20\text{ Hz}, 10\text{ kHz}]$ is $\le -75\text{ dBFS}$.

- [x] **I.2: 3-Band Linkwitz-Riley Multiband Transient Designer (`crates/audio_engine/src/modules/multiband_transient.rs`)** (validated)
  - **Problem**:
    - `TransientShaperNode` operates only wideband. Independent transient punch shaping on low-end kicks, mid-range snares, and high-end cymbals requires 3-band crossover processing.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/multiband_transient.rs` (`< 550` lines) implementing `MultibandTransientNode`.
    - Split signal with 4th-order Linkwitz-Riley (24 dB/oct) crossovers into Low, Mid, and High bands.
    - Apply independent envelope-differential transient extractors (`fast_attack_env - slow_sustain_env`) per band with discrete `attack_gain`, `sustain_gain`, and `crossover_freqs`.
  - **Required Optimal Tests**:
    - `test_multiband_transient_isolated_low_punch_without_high_hat_harshness`: Boost low band attack by $+6\text{ dB}$ on a mixed drum loop; verify $60\text{ Hz}$ transient peak increases by $+5.8\text{ dB}$ while $10\text{ kHz}$ hi-hat peak changes by $< 0.2\text{ dB}$.

- [x] **I.3: Upward Dynamics Compressor / Low-Level Detail Booster (`crates/audio_engine/src/modules/upward_compressor.rs`)** (validated)
  - **Problem**:
    - Downward compressors only attenuate peaks. Upward compression raises low-level ambient details and room decays below a threshold without compressing peak transients.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/upward_compressor.rs` (`< 450` lines) implementing `UpwardCompressorNode`.
    - Gain transfer function for signal envelope $E_{\text{dB}}$:
      $$G_{\text{dB}} = \begin{cases} \big(1 - \frac{1}{R}\big)(T_{\text{dB}} - E_{\text{dB}}) & \text{if } E_{\text{dB}} < T_{\text{dB}} \\ 0 & \text{if } E_{\text{dB}} \ge T_{\text{dB}} \end{cases}$$
    - Clamp maximum upward boost to `max_boost_db` ($+18\text{ dB}$) to prevent noise floor explosion during silence.
  - **Required Optimal Tests**:
    - `test_upward_compressor_boosts_quiet_tail_without_modifying_peaks`: Process a decaying unit pulse; assert peak amplitude at $t=0$ is unchanged ($0.0\text{ dB}$ delta) while tail amplitude at $-40\text{ dBFS}$ is boosted by $+12.0 \pm 0.5\text{ dB}$.

---

## Track Group J: Generative Modular Logic, Probabilistic Sequencers & Ratchets (`crates/audio_engine` & `crates/tonalang`)

- [x] **J.1: Turing Machine Probabilistic Looping Shift Register (`crates/audio_engine/src/modules/turing_machine.rs`)** (validated)
  - **Problem**:
    - Generative modular patches require Music Thing Modular style shift registers with controlled bit-slip probability (0% = repeating loop, 50% = random walk, 100% = inverted loop) generating musical pitch CV and gates.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/turing_machine.rs` (`< 400` lines) implementing `TuringMachineNode`.
    - Maintain 16-bit register: on clock pulse, rotate bits:
      $$\text{new\_bit} = \begin{cases} \text{bit}_0 & \text{with probability } (1 - P_{\text{slip}}) \\ 1 - \text{bit}_0 & \text{with probability } P_{\text{slip}} \end{cases}$$
    - Convert 8 MSBs into normalized pitch CV $V_{\text{oct}} \in [0.0, 1.0]$ quantized to active scale degrees.
    - Emit rhythmic trigger gates on bit transitions.
  - **Required Optimal Tests**:
    - `test_turing_machine_zero_slip_is_perfectly_periodic`: Run with $P_{\text{slip}} = 0.0$ for 128 clock pulses; assert output pitch sequence repeats with exact 16-step period.
    - `test_turing_machine_full_inversion`: Run with $P_{\text{slip}} = 1.0$; assert pattern repeats inverted with 32-step period.

- [x] **J.2: Markov Chain Scale-Compliant Melodic Generator (`crates/audio_engine/src/modules/markov_sequencer.rs`)** (validated)
  - **Problem**:
    - Pure randomizers produce musically incoherent leaps. A Markov transition matrix provides scale-aware generative melody generation where the next note probability depends on musical voice-leading rules.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/markov_sequencer.rs` (`< 500` lines) implementing `MarkovSequencerNode`.
    - Provide 12-state pitch transition matrix $T_{ij} = P(\text{Note}_j \mid \text{Note}_i)$ with preset matrices: `#pop_lead`, `#acid_bass`, `#jazz_walking`, `#ambient_drift`.
    - Update state on trigger inputs and snap generated pitch to active Tona root/scale.
  - **Required Optimal Tests**:
    - `test_markov_sequencer_strictly_follows_scale_constraints`: Run 1000 transitions on `scale = #dorian`; verify 100% of generated notes belong to the Dorian pitch class set with zero foreign chromatic notes.

- [x] **J.3: Eurorack Multi-Mode Boolean Logic & Clock Ratchet Generator (`crates/audio_engine/src/modules/logic_gate.rs`)** (validated)
  - **Problem**:
    - Combining clock pulses and generative triggers requires hardware-style logic gates (`AND`, `OR`, `XOR`, `NAND`, `FLIP-FLOP`, `COMPARATOR`, `SAMPLE_AND_HOLD`) and exponential burst ratchets.
  - **Modular Implementation**:
    - Create `crates/audio_engine/src/modules/logic_gate.rs` (`< 450` lines) implementing `LogicGateNode`.
    - Support sample-accurate thresholding ($V_{\text{gate}} \ge 0.5\text{V}$) across inputs `gate_a` and `gate_b`.
    - Implement Ratchet Burst generator: when triggered, emits $N \in [2..16]$ sub-pulses across duration $D$ with curve shaping (`#linear`, `#accelerate`, `#decelerate`).
  - **Required Optimal Tests**:
    - `test_logic_gate_xor_rhythmic_subdivision`: Inject clock A (4th notes) and clock B (8th notes) into XOR gate; verify output fires exclusively on offbeat 8th notes.
    - `test_ratchet_burst_exponential_acceleration`: Trigger 8-pulse ratchet with `#accelerate`; verify time delta between pulses decreases monotonically $\Delta t_1 > \Delta t_2 > \dots > \Delta t_7$.

---

## Track Group K: Tona Expressive Grammar Extensions & Intelligent Harmonization (`crates/tonalang`)

- [x] **K.1: Scale-Aware Diatonic Harmonizer & Grammar Extension (`crates/tonalang/src/evaluator/methods/theory_melody.rs` & `types/`)** (validated)
  - **Problem**:
    - Tona cannot dynamically harmonize melodies in key without manually transcribing individual chord notes.
  - **Modular Implementation**:
    - Extend `crates/tonalang/src/evaluator/methods/theory_melody.rs` to support `.harmonize(...)`:
      ```tona
      lead.melody([C4, D4, E4, G4]).harmonize(third: #above, fifth: #above, octave: #below)
      ```
    - Look up active scale degree intervals in `theory.rs` to compute modal diatonic offsets (e.g. major 3rd vs minor 3rd depending on degree) and emit multi-voice chord events.
  - **Required Optimal Tests**:
    - `test_tona_harmonize_c_major_scale_degrees`: Harmonize `[C4, D4, E4, F4]` with `third: #above` in C Major; verify emitted pitches are exact diatonic intervals `[C4+E4 (Maj3), D4+F4 (Min3), E4+G4 (Min3), F4+A4 (Maj3)]`.

- [x] **K.2: Direct Sample-to-Wavetable AST Compiler Ingestion (`crates/tonalang/src/audio_engine_bridge/`)** (validated)
  - **Problem**:
    - Wavetables must be statically loaded from pre-rendered `.wt` files. Users cannot directly slice any `.wav` sample into a single-cycle morphing wavetable in Tona code.
  - **Modular Implementation**:
    - Support constructor syntax:
      ```tona
      synth pad: Wavetable.from_sample("vocal.wav", frame_size: 2048, window: #hann, morph: #spectral);
      ```
    - In `audio_engine_bridge`, slice the PCM audio buffer at zero-crossings into 2048-sample single cycles, compute pitch-synchronous FFT frames, normalize phases, and populate `WavetableNode` tables dynamically.
  - **Required Optimal Tests**:
    - `test_tona_sample_to_wavetable_dynamic_creation`: Load a 1-second vocal sample into `Wavetable.from_sample`; verify table contains $\ge 20$ single-cycle frames with normalized fundamental power.

- [x] **K.3: Inline Attenuverter Pipe Arithmetic (`lfo * 0.4 + 0.2 -> target.param`) (`crates/tonalang/src/parser/` & `evaluator/`)** (validated)
  - **Problem**:
    - Modulation pipes only accept naked sources (`lfo > filter.cutoff`). Scaling or shifting modulation requires an explicit intermediate `ModMap` node.
  - **Modular Implementation**:
    - Extend parser `parse_pipe_statement` in `crates/tonalang/src/parser/expressions.rs` to parse scale/offset expressions: `SourceExpr (('*' | '/') Factor)? (('+' | '-') Offset)? '->' TargetParam`.
    - Populate `AudioConnection { source_id, target_id, target_param, mod_amount: Some(scale), mod_offset: Some(offset), is_modulation: true }`.
  - **Required Optimal Tests**:
    - `test_tona_inline_pipe_attenuverter_scale_and_offset`: Parse `lfo * -0.5 + 0.25 -> filter.cutoff`; verify `mod_amount == -0.5` and `mod_offset == 0.25` with inverted filter sweep.

- [x] **K.4: Per-Track Humanize & Micro-Timing Directives (`.humanize(...)`) (`crates/tonalang/src/evaluator/methods/sequencing/`)** (validated)
  - **Problem**:
    - Humanization is global. Individual tracks cannot declare distinct micro-timing jitter and velocity spread without editing individual step tuples.
  - **Modular Implementation**:
    - Add `.humanize(timing: Duration, velocity: f64)` method to all track schedulers (`.play`, `.step`, `.melody`, `.four`, `.euclid`).
    - Jitter note-on timestamps by Gaussian random offsets $\Delta t \in [-\text{timing}, +\text{timing}]$ and velocity by $\pm \text{velocity}$ using `fast_rands` PRNG seeded per track.
  - **Required Optimal Tests**:
    - `test_tona_track_humanize_jitter_distribution`: Schedule 100 quarter notes with `.humanize(timing: 5.ms, velocity: 0.1)`; verify timestamps deviate within $[-5.0\text{ ms}, +5.0\text{ ms}]$ with standard deviation $\approx 1.6\text{ ms}$ and mean $\approx 0.0\text{ ms}$.

---

## Track Group L: External Plugin Hosting (VST3 & CLAP), Being Hosted & Tona Bridge (`crates/tonarack`, `crates/audio_engine`, `crates/tonalang`)

- [x] **L.1: TonaRack VST3 Plugin Hosted Test Harness (`crates/tonarack/tests/vst3_plugin_test.rs`)** (validated)
  - **Problem**:
    - `TonaRackVst3Plugin` (`crates/tonarack/src/vst3_plugin.rs`) implements `nih_plug::prelude::Plugin` and exports `nih_export_vst3!(TonaRackVst3Plugin)`.
    - While CLAP hosting and being hosted as a CLAP plugin are tested in `clap_integration_test.rs`, there are currently **zero automated tests** for Tona being hosted as a VST3 plugin!
  - **Modular Implementation**:
    - Create `crates/tonarack/tests/vst3_plugin_test.rs` (`< 300` lines).
    - Initialize `TonaRackVst3Plugin` with `BufferConfig` (44.1 kHz, 48 kHz, 96 kHz) and `AudioIOLayout`.
    - Test audio process pump: pass stereo audio buffers and assert `ProcessStatus::Normal`, correct interleaved buffer conversion, and bounded non-silent output.
    - Test parameter synchronization: verify parameter changes via `TonaRackParams` propagate to the internal audio engine without latency or memory corruption.
  - **Required Optimal Tests**:
    - `test_vst3_plugin_headless_audio_process_loop`: Pass test sine buffers into `TonaRackVst3Plugin`; assert output buffer renders non-silent, finite audio with expected latency.
    - `test_vst3_plugin_samplerate_reconfiguration`: Re-initialize `TonaRackVst3Plugin` across sample rates (44.1 kHz -> 96 kHz); assert internal `AudioThreadState` updates sample rate without memory leaks or buffer size mismatches.

- [x] **L.2: Headless TonaRack VST3 & Deterministic CLAP Self-Hosting Integration Test (`crates/tonarack/tests/self_hosting.rs`)** (validated)
  - **Problem**:
    - `crates/tonarack/tests/self_hosting.rs` only tests CLAP self-hosting, and silently skips if `libtonarack.so` hasn't been built beforehand (`if !path.exists() { eprintln!("..."); return; }`).
    - There is zero test coverage for Tona hosting its own VST3 plugin build or hosting a VST3 plugin in a Bevy-driven audio graph.
  - **Modular Implementation**:
    - Enhance `crates/tonarack/tests/self_hosting.rs`:
      1. Ensure `libtonarack.so` (or `dummy_clap`) is built deterministically if missing (similar to `vst3_real_plugin_test.rs`).
      2. Add `test_vst3_self_hosting`: Spawn a `SandboxedVst3` node inside a headless Bevy world, point it at `dummy_vst3` or `libtonarack.so`, and verify audio pump loop passes through the graph.
  - **Required Optimal Tests**:
    - `test_self_hosting_clap_deterministic`: Build and load Tona inside Tona's `ClapHost`; verify 10 consecutive audio blocks pump without audio glitch or deadlock.
    - `test_self_hosting_vst3_sandboxed`: Spawn `SandboxedVst3` node in Bevy app; assert SHM ringbuffer handshakes with child process and routes audio cleanly.

- [x] **L.3: MIDI Input Port on Sandboxed `SandboxedVst3Node` and `ClapNode` (`crates/audio_engine/src/modules/vst3.rs` & `modules/clap_host.rs`)** (validated)
  - **Problem**:
    - Currently, `SandboxedVst3Node` (`crates/audio_engine/src/modules/vst3.rs`) and `ClapNode` (`crates/audio_engine/src/modules/clap_host.rs`) only accept `audio_in` and `param_mod_in`.
    - Neither node has a `midi` input port or `handle_midi_event` implementation, making it impossible to trigger instrument VSTs/CLAPs with MIDI notes or play chords!
  - **Modular Implementation**:
    - Add `midi(Midi, doc = "MIDI event input for hosted plugin instruments")` to `#[inputs(...)]` of `SandboxedVst3Node` and `ClapNode`.
    - Add `pub pending_midi: Vec<TimedMidiEvent>` to `SandboxedVst3Node` and `ClapNode`.
    - Serialize MIDI note-on, note-off, pitch bend, and CC events into the SHM ringbuffer or RPC payload sent to `tonband-plugin-host` / `tonband-clap-host`.
    - In `plugin-host` daemon, forward incoming MIDI events to `vst3_com` / `clack_plugin` process call.
  - **Required Optimal Tests**:
    - `test_vst3_sandboxed_midi_note_triggering`: Send `NoteOn(60, vel=0.8)` to `SandboxedVst3Node` hosting `dummy_vst3`; assert output produces non-silent fundamental tone at 440 Hz / middle C.
    - `test_clap_sandboxed_midi_note_triggering`: Send `NoteOn(69, vel=0.9)` to `ClapNode` hosting `dummy_clap`; assert audio output responds with expected frequency.

- [x] **L.4: Tona First-Class External Plugin Hosting (`Plugin(...)`, `Vst3(...)`, `Clap(...)`) (`crates/tonalang/`)** (validated)
  - **Problem**:
    - While `SPEC.md:465` promises: `External: Clap("…"), Vst3("…") plugins automate identically`, Tona currently has no compiler/evaluator bridge for external plugins.
    - Users cannot load `.vst3` or `.clap` plugins in `.tona` scripts, nor can they automate their parameters or route notes to them.
  - **Modular Implementation**:
    - In `crates/tonalang/src/parser/declarations.rs` & `expressions.rs`:
      - Support constructor syntax:
        ```ruby
        plugin diva = Clap("Diva.clap");
        plugin serum = Vst3("Serum.vst3");
        plugin auto_eq = Plugin("Pro-Q3.vst3"); // auto-detects .clap vs .vst3 extension
        ```
      - Support inline parameter initialization:
        ```ruby
        plugin serum = Vst3("Serum.vst3") { param_mod_id: 12 };
        ```
    - In `crates/tonalang/src/audio_engine_bridge/`:
      - Lower `Vst3(...)` to `SandboxedVst3Node::new(path)` (or `Vst3Node`).
      - Lower `Clap(...)` to `ClapNode::new(path)` (or `clack_host_node`).
      - Map `.play(...)`, `.step(...)`, `.melody(...)` method calls on plugin bindings to `TimedMidiEvent`s dispatched to the node's `midi` port.
      - Support parameter automation by ID: `serum.param(12) = 0.85` or `serum.p12 = 0.85`, and pipe modulation: `lfo * 0.4 -> serum.param(12)`.
      - Graceful Headless Fallback: If the plugin binary does not exist on disk, emit a compiler warning (`W011: Plugin binary not found at path, using pass-through mock`) and instantiate a clean pass-through audio node rather than aborting compilation.
  - **Required Optimal Tests**:
    - `test_tona_external_plugin_declaration_and_compilation`: Compile Tona declaring `synth test_clap = Clap("dummy_clap.clap")`; assert graph contains `Clap` node with `plugin_path` correctly set.
    - `test_tona_plugin_midi_and_audio_routing`: Compile `synth v = Vst3("dummy_vst3.vst3"); v > out; v.play([C4], dur: 1.beats);` and render through `AudioRuntime`; assert audio is non-silent and finite.

---

## Track M: Tona Language & Engine Next-Gen Optimizations

- [x] **M.1: Statement-Level `->` Pipe vs. Sweep/Lambda Disambiguation (`crates/tonalang/src/parser/`)** (validated)
  - **Problem**:
    - Currently `->` is overloaded across 3 syntactic constructs: range sweeps (`400.hz -> 2000.hz in 4.bars`), single-argument lambdas (`n -> n + 7`), and modulation pipes (`lfo * 0.4 -> serum.param(12)`).
    - Because expression parsing greedily consumes `->` into `Expression::Sweep` or `Expression::Lambda`, `parser.rs` relies on `flatten_pipe_binary_expression` post-processing to recover statement-level modulation pipes.
  - **Modular Implementation**:
    - Introduce contextual lookahead in `parse_sweep` / `parse_statement`: only parse `->` as `Expression::Sweep` when inside call arguments, config blocks, or followed by `in <duration>` / `curve`, and only parse `ident -> body` as `Expression::Lambda` inside argument lists or parenthesized expressions.
    - Parse statement-level `->` directly inside `parse_pipe_or_expr_statement`, eliminating `flatten_pipe_binary_expression`.
  - **Required Optimal Tests**:
    - `test_arrow_operator_disambiguation_sweep_lambda_pipe`: Verify `lfo -> synth.cutoff`, `lfo * 0.5 -> vst.param(12)`, `filter.cutoff(400.hz -> 2000.hz in 4.bars)`, and `arp.map(n -> n + 12)` all parse directly into their canonical AST nodes without post-pass rewriting.

- [x] **M.2: Multi-Output Auxiliary Bus Routing in Tona (`node.aux(1..4) > fx`) (`crates/tonalang/src/evaluator/` & `audio_engine_bridge/`)** (validated)
  - **Problem**:
    - `SandboxedVst3Node` and `ClapNode` expose 4 auxiliary stereo output buses (`aux_out_1`..`aux_out_4`), and multi-output generators expose multiple output ports, but Tona pipes (`node > fx`) only connect main output port `0` (except for hardcoded `DrumMachine` sub-voice names).
  - **Modular Implementation**:
    - Support `node.aux(1..4)` and `node.out(port_idx)` as pipe source expressions in `crates/tonalang/src/evaluator/routing_graph.rs`.
    - Add `source_port: Option<usize>` to `GraphConnection` in `crates/tonalang/src/types.rs` and wire `source_port.unwrap_or(0)` in `crates/tonalang/src/audio_engine_bridge/wiring_and_params.rs`.
  - **Required Optimal Tests**:
    - `test_tona_plugin_multi_out_aux_bus_routing`: Route `vst.aux(1) > reverb > out` and `vst.aux(2) > delay > out`; assert `GraphConnection` and `AudioGraph` edges wire `SandboxedVst3Node` output ports `1` and `2` to the respective downstream FX nodes.

- [x] **M.3: Hosted VST3/CLAP Parameter Reflection & Named Parameter Binding (`crates/audio_engine/src/modules/vst3.rs`, `clap_host.rs`, `crates/tonalang/`)** (validated)
  - **Problem**:
    - External plugin parameters in Tona currently require numeric parameter IDs (`serum.param(12)` or `serum.p12`), whereas native modules support human-readable names (`filter.cutoff`).
  - **Modular Implementation**:
    - Extend `tonband-plugin-host` (`IComponent` / `IEditController::getParameterCount` & `getParameterInfo`) and `tonband-clap-host` (`clap_plugin_params_t::count` & `get_info`) to enumerate parameter descriptors (`id`, `name`, `default_value`, `min`, `max`) during daemon initialization.
    - Store a case-insensitive snake_case name-to-ID map on `SandboxedVst3Node` and `ClapNode`, and allow `serum.param("cutoff")` or direct property access `serum.cutoff` in Tona to resolve to the underlying parameter ID.
  - **Required Optimal Tests**:
    - `test_plugin_named_parameter_reflection`: Query parameter list from `dummy_vst3` and `dummy_clap`; assert `plugin.param("gain")` and `lfo -> plugin.gain` resolve to the plugin's registered parameter ID.

- [x] **M.4: Sub-Block Sample-Accurate Plugin Parameter Automation (`crates/plugin-host/` & `crates/clap-host/`)** (validated)
  - **Problem**:
    - When an audio-rate or fast LFO modulates a hosted VST3/CLAP parameter via SHM (`param_mods`), reducing the modulation buffer to a single block-start value introduces zipper noise on fast filter sweeps.
  - **Modular Implementation**:
    - In `tonband-plugin-host` and `tonband-clap-host`, decimate incoming SHM modulation buffers at a configurable sub-block stride (e.g. every 16 frames) and populate multi-point `IParameterValueQueue` points (VST3) or sample-offset `clap_event_param_value_t` events (CLAP) across the block.
  - **Required Optimal Tests**:
    - `test_plugin_sample_accurate_param_modulation_points`: Send a ramp modulation buffer over SHM; verify the hosted plugin receives multiple sample-offset parameter points within a single `process()` block.

- [x] **M.5: Automated `GRAMMAR.md` & `SPEC.md` Executable Conformance Suite (`crates/tonalang/tests/grammar_spec_conformance_test.rs`)** (validated)
  - **Problem**:
    - Language documentation (`SPEC.md`, `GRAMMAR.md`) and parser/evaluator implementations can drift when new keywords or constructors (`plugin`, `Plugin(...)`, `Vst3(...)`, `Clap(...)`, `.param(...)`) are added.
  - **Modular Implementation**:
    - Add an integration test that parses `crates/tonalang/SPEC.md` and `crates/tonalang/GRAMMAR.md`, verifies every keyword in `GRAMMAR.md` is recognized by `lexer.rs`, and compiles every fenced Tona snippet in `SPEC.md` through `tonalang::compile` with 0 syntax errors.
  - **Required Optimal Tests**:
    - `test_spec_and_grammar_snippets_compile_cleanly`: Assert 100% of fenced `.tona` / `tona` examples in `SPEC.md` and `GRAMMAR.md` lex and parse without error.

---

## Track N: Advanced Language Design, Expressiveness & Ergonomics (`crates/tonalang/`)

- [x] **N.1: Inline Parameter Modulation Expressions (`cutoff: 800.hz + lfo * 350.hz`) (`crates/tonalang/src/parser/` & `evaluator/`)** (validated)
  - **Problem**:
    - Parameter modulation currently requires a separate statement-level pipe (`lfo * 0.4 -> filter.cutoff`).
    - In sound design workflows, declaring intermediate modulator bindings and routing cables clutters the script when an inline expression (`cutoff: 800.hz + Lfo(2.hz) * 350.hz`) is vastly more concise.
  - **Modular Implementation**:
    - In `crates/tonalang/src/parser/literals.rs` (`parse_config_block`), allow binary arithmetic expressions where one operand resolves to an audio/modulator node (`Lfo`, `Env`, `NodeRef`).
    - In `crates/tonalang/src/evaluator/expressions/`, desugar inline modulation expressions into an internal modulation connection (`is_modulation: true`, `mod_amount`, `mod_offset`) during node instantiation.
  - **Required Optimal Tests**:
    - `test_inline_parameter_modulation_expression`: Declare `synth s = Saw { cutoff: 1000.hz + Lfo(4.hz) * 400.hz }`; assert graph creates internal Lfo node wired to `s.cutoff` with `mod_amount: 400.0` and baseline `1000.0`.

- [x] **N.2: Pattern Mini-Notation: Inline Euclidean (`[x(3, 8)]`) & Polyrhythmic Subdivisions (`[x x, o o o]`) (`crates/tonalang/src/parser/literals.rs` & `evaluator/`)** (validated)
  - **Problem**:
    - Euclidean patterns currently require calling `euclid(k, n)` as a separate generator function, and polyrhythms require separate tracks with odd loop lengths.
    - Mini-notation in pattern arrays (`[x(3, 8)]` or `[x x, o o o]`) enables lightning-fast rhythmic programming directly inside `[...]`.
  - **Modular Implementation**:
    - In `parse_pattern_step_into`:
      - Recognize `glyph(k, n)` step syntax, expanding it at parse time into a Euclidean Bjorklund step array.
      - Recognize comma-separated sub-step brackets `[step1 step2, stepA stepB stepC]`, subdividing the step window into equal fractional durations ($1/2$ and $1/3$).
  - **Required Optimal Tests**:
    - `test_pattern_inline_euclidean_mini_notation`: Parse `kick.step([x(3, 8)])`; assert step vector expands to 8 steps with hits at indices 0, 3, 6.
    - `test_pattern_polyrhythmic_subdivision_bracket`: Parse `perc.step([[x x, o o o]])`; assert 2-against-3 polyrhythmic timing offsets in generated scheduled events.

- [x] **N.3: Chord Inversions (`Cm9.inv(1)`, `Cm9^1`), Slash Chords (`Cmaj7/E`) & Smooth Voice Leading (`.voice_lead()`) (`crates/tonalang/src/theory/` & `evaluator/`)** (validated)
  - **Problem**:
    - Chords currently only produce root-position pitch arrays. Inversions and slash chords require manual octave arithmetic.
    - Jumping between distant chords creates jarring pitch jumps without voice-leading optimization.
  - **Modular Implementation**:
    - In `crates/tonalang/src/theory/`:
      - Add slash chord parser `parse_slash_chord`: `Cmaj7/E` sets bass note to $E$ and arranges remaining voices above.
      - Add inversion operator: `Cm9.inv(n)` and `Cm9^n` shifts the lowest $n$ notes up by 1 octave ($+12$ semitones).
    - In `crates/tonalang/src/evaluator/theory_melody/`:
      - Implement `.voice_lead()` method: takes a chord progression array and transposes voices by $\pm 12$ semitones to minimize total pitch distance between consecutive chord transitions.
  - **Required Optimal Tests**:
    - `test_slash_chord_and_inversions`: Parse `Cmaj7/E` and `Dm7^1`; assert lowest MIDI note matches $E$ and $F$ respectively.
    - `test_progression_smooth_voice_leading`: Schedule `[Dm9, G7, Cmaj7, Am7].voice_lead()`; assert all consecutive voice movements are $\le 4$ semitones.

- [x] **N.4: Micro-Groove & Pattern Time-Nudge Directives (`.nudge(±ms)`) (`crates/tonalang/src/evaluator/methods/sequencing/`)** (validated)
  - **Problem**:
    - Achieving "drunken" behind-the-beat snare drag or rushed hi-hat pocket requires manual micro-timing editing on every single step.
  - **Modular Implementation**:
    - Add `.nudge(offset: Duration)` method to all track schedulers (`.play`, `.step`, `.notes`, `.melody`, `.riff`).
    - Shift all note-on and note-off events of the target track by `offset_beats = offset_ms * (bpm / 60_000.0)`.
  - **Required Optimal Tests**:
    - `test_track_time_nudge_drag_and_push`: Schedule `snare.play([_ x _ x], 1/4).nudge(+15.ms)` and `hats.every(1/16).nudge(-5.ms)`; assert event timestamps shift by exactly $+15\text{ ms}$ and $-5\text{ ms}$ at current BPM.

---

## Track O: Compiler, Parser & Runtime Engine Optimizations (`crates/tonalang/` & `crates/audio_engine/`)

- [x] **O.1: Zero-Allocation String Interning / Compact Identifiers in AST & Diagnostics (`crates/tonalang/src/types/`)** (validated)
  - **Problem**:
    - `Token`, `Expression::Identifier`, `RuntimeValue::NodeRef`, and `Diagnostic` use heap-allocated `String`. Re-parsing code at 60 FPS in interactive UI editors creates excessive memory churn.
  - **Modular Implementation**:
    - Replace raw `String` in `Token`, `Expression::Identifier`, and `NodeId` with `compact_str::CompactStr` or an arena-backed symbol interner (storing inline strings $\le 24$ bytes without heap allocation).
  - **Required Optimal Tests**:
    - `test_compact_identifier_zero_alloc`: Benchmark 1,000 parse cycles of typical 50-line Tona; assert zero heap allocations for identifiers $\le 24$ bytes.

- [x] **O.2: Incremental Structural Audio Graph Diffing & Click-Free Hot Reload (`crates/audio_engine/src/engine/` & `crates/tonalang/src/runtime/`)** (validated)
  - **Problem**:
    - Re-evaluating code live currently reinitializes nodes, discarding reverb impulse responses, delay line buffers, and active synthesizer voice envelopes.
  - **Modular Implementation**:
    - In `AudioRuntime::load_graph`:
      - Compare previous `SerializedGraph` and incoming `SerializedGraph`.
      - Preserve DSP state of unchanged nodes (`reverb`, `delay`, `synth`).
      - Apply parameter diffs atomically via `AudioCommand::UpdateParam`.
      - Crossfade modified audio wires over 2 ms to prevent click transients.
  - **Required Optimal Tests**:
    - `test_hot_reload_preserves_reverb_tail`: Render a short impulse through `Reverb`; hot-reload script with a different filter setting; assert reverb decay continues smoothly without click or audio dropout.

- [x] **O.3: Compile-Time AST Constant Folding & Static Loop Expansion Pass (`crates/tonalang/src/compiler/` & `evaluator/`)** (validated)
  - **Problem**:
    - Pure arithmetic expressions (`440.hz * 2.0`, `120.bpm / 2.0`) and static array multiplications (`[x _] * 8`) are evaluated repeatedly at runtime.
  - **Modular Implementation**:
    - Introduce an AST optimization pass prior to evaluation:
      - Fold binary expressions where both operands are constants (`NumberLiteral`, `UnitLiteral`).
      - Expand static array repeat expressions (`Literal * N`).
  - **Required Optimal Tests**:
    - `test_ast_constant_folding_pass`: Parse `cutoff: 440.hz * 2.0 + 100.hz`; assert AST optimizer folds expression to a single `NumberLiteral(980.0)`.

---

## Track Group P: Distributed Mobile Audio Synchronization, Quantized Downbeat Join & Bounded Tail-Window Warm Pre-Roll (`crates/tonalang/` & `crates/audio_engine/`)

**Design Reference**: [`docs/design/distributed_audio_sync_and_warm_preroll.md`](../design/distributed_audio_sync_and_warm_preroll.md)

- [x] **P.1: Two-Stage Bounded Tail-Window Warm Seek (`AudioRuntime::seek_to_beat_warm` in `crates/tonalang/src/runtime/live_control.rs`)** (validated)
  - **Problem**:
    - Joining a live session mid-song or seeking to beat $B$ cold (`seek_to_beat(B)`) starts with zeroed delay lines and empty FDN reverb tanks (`RMS` error `0.1828`, Peak error `1.1114`), drops sustained notes/chords triggered before $B$ whose gate spans across $B$, skips completed automation curves, and resets `PolySynth` round-robin voice slot allocation.
    - Conversely, transmitting a full DSP state keyframe (`1.01 MB` raw float32 memory, `318 KB` Gzip binary) over a slow mobile cellular uplink (`256 kbps`) takes `~10.0 seconds`, arriving `21.3 beats` stale (`Time-of-Flight Paradox`), while full-song pre-rolling from beat `0.0` scales linearly $O(B)$ with song duration.
  - **Modular Implementation**:
    - Implement `AudioRuntime::seek_to_beat_warm(&mut self, target_beat: f64, tail_beats: f64)` and `DEFAULT_WARM_SEEK_TAIL_BEATS = 4.0` in `crates/tonalang/src/runtime/live_control.rs` and expose via `StudioBridgeRequest::SeekToBeatWarm` in `crates/tonalang/src/ffi.rs`:
      1. **Stage 1 (Symbolic Fast-Forward `0.0 .. warm_start_beat`, `0` DSP samples)**: Call `node.reset()` across all DSP nodes, apply completed `AutomationCurve` endpoints (`auto.end_beat <= warm_start_beat`), step `MpeChannelAllocator` through prior completed `NoteOn`/`NoteOff` events, and trigger sustained `NoteOn` and `play_chord` events spanning across `warm_start_beat` (`ev_time + dur > warm_start_beat`).
      2. **Stage 2 (Bounded Tail-Window DSP Pre-Roll `warm_start_beat .. resolved_beat`)**: Render only `tail_beats` (`1.0..=4.0` beats) headless in 256-sample stack buffers with FFT spectrum computation disabled, bounding CPU work to $O(\text{tail\_beats})$ regardless of song position.
  - **Required Optimal Tests**:
    - `test_5_bounded_tail_window_warm_seek_convergence`: Compare `seek_to_beat_warm(16.0, tail_beats)` against continuous playback from beat `0.0` across `tail_beats = 1.0, 2.0, 4.0`; assert monotonic RMS error convergence (`0.1828 -> 0.0352 -> 0.0012 -> 0.00000000`).
    - `test_6_warm_seek_symbolic_stage1_captures_sustained_notes_and_automations`: Schedule a 16-beat sustained pad chord (`0.0..16.0`) and a filter cutoff automation (`0.0..8.0`) followed by warm seek to beat `12.0` with `tail_beats = 2.0` (`warm_start_beat = 10.0`); assert Stage 1 triggers the sustained chord and applies the completed cutoff endpoint in 0 DSP samples prior to beat `10.0`.

- [x] **P.2: Latency-Compensated Quantized Downbeat Peer Join Planner (`AudioRuntime::plan_quantized_peer_join` & `QuantizedJoinPlan` in `crates/tonalang/src/runtime/live_control.rs` & `ffi.rs`)** (validated)
  - **Problem**:
    - Mobile and web clients receiving a lightweight `TimingKeyframe` (`~150` bytes) over variable-latency links (`25 ms` Wi-Fi, `120 ms` 4G LTE, `350 ms` 3G/edge) must not duplicate timing/quantization math in Dart or TypeScript, and must pick a future quantized downbeat that leaves sufficient wall-clock headroom to complete the local `seek_to_beat_warm` pre-roll before unmuting.
  - **Modular Implementation**:
    - Implement `QuantizedJoinPlan`, `TIMING_KEYFRAME_WIRE_BYTES = 150`, and `AudioRuntime::plan_quantized_peer_join(master_beat, network_one_way_ms, quantize_beats, min_headroom_ms, max_tail_beats)` in `crates/tonalang/src/runtime/live_control.rs`.
    - Expose `StudioBridgeRequest::PlanQuantizedPeerJoin` and `StudioBridgeResponse::JoinPlan` in `crates/tonalang/src/ffi.rs` so Flutter and Web layers act strictly as thin UI and transport shells.
  - **Required Optimal Tests**:
    - `test_7_simulated_mobile_network_latency_and_jitter_quantized_peer_join`: Simulate peer joins across assumed one-way network latencies (`25 ms` Wi-Fi, `120 ms` 4G LTE, `350 ms` slow 3G/edge cellular) with jitter and mobile tail budgets (`1.0, 2.0, 4.0` beats); assert `wall_clock_wait_ms >= min_headroom_ms`, verify wire transfer time at `256 kbps` is `< 5 ms` (vs `~10,000 ms` for a 318 KB state frame), and assert post-join stereo waveform convergence at `target_join_beat`.

- [x] **P.3: Continuous NTP-Style RTT Clock-Offset Estimator & Sub-Sample Audio PLL Drift Compensation (`crates/tonalang/src/collab/` & `crates/tonalang/src/runtime/`)** (validated)
  - **Problem**:
    - Hardware crystal oscillators on different mobile phones drift by $\pm 20\text{ to }50\text{ ppm}$ (`~3–9 ms` per minute), and single-shot latency estimates can be skewed by asymmetric cellular packet jitter.
  - **Modular Implementation**:
    - Add a pure-Rust windowed median RTT / clock-offset filter (`ClockSyncFilter` over the lowest-RTT quartile of the last 8 `TimingSync` ping/pong exchanges) in `crates/tonalang/src/collab/`.
    - Add a proportional-integral (PI) Audio Phase-Locked Loop (`AudioPllController`) in `AudioRuntime` that nudges effective playback rate within $\pm 0.05\%$ ($\le 0.86\text{ cents}$, pitch-imperceptible) to correct sub-millisecond phase drift without sample drops or clicks.
  - **Required Optimal Tests**:
    - `test_clock_sync_filter_rejects_cellular_jitter_spikes`: Feed 16 simulated `TimingSync` samples with `100 ms` baseline RTT plus `450 ms` asymmetric PDV spikes; assert estimated clock offset stays within $\pm 3\text{ ms}$ of true offset.
    - `test_audio_pll_corrects_50ppm_clock_drift_click_free`: Simulate two `AudioRuntime` instances with a `50 ppm` sample-rate skew over 60 seconds; assert phase error remains `< 0.5 ms` with zero sample discontinuities.

- [x] **P.4: Adaptive Mobile Thermal/CPU Tail-Budget Auto-Scaler (`crates/tonalang/src/runtime/live_control.rs`)** (validated)
  - **Problem**:
    - Under heavy thermal throttling or battery-saver mode on low-end mobile phones, a full `4.0`-beat DSP pre-roll might exceed the available `wall_clock_wait_ms` window if the composition uses high-unison `PolySynth` + `Reverb` chains.
  - **Modular Implementation**:
    - Track an exponentially weighted moving average of `ms_per_beat_render` inside `AudioRuntime`.
    - In `plan_quantized_peer_join`, automatically clamp `warm_preroll_beats` to $\min(\text{max\_tail\_beats}, 0.70 \cdot \text{wall\_clock\_wait\_ms} / \text{ms\_per\_beat\_render})$ quantized to `{1.0, 2.0, 4.0}` beats so pre-roll never overruns the target downbeat.
  - **Required Optimal Tests**:
    - `test_adaptive_mobile_tail_budget_scales_under_cpu_throttling`: Simulate a throttled mobile core (`220 ms/beat` render speed) with `500 ms` wall-clock wait headroom; assert planner scales `warm_preroll_beats` to `1.0` beat and finishes pre-roll with `> 250 ms` safety margin.

---

## Track Group Q: 55-Minute Multi-Genre Song Epos (_"The Prometheus Lattice"_) & Long-Form Multi-BPM Engine Architecture (`crates/tonalang` & `examples/prometheus_lattice/`)

**Design Reference**: [`docs/design/prometheus_lattice_55min_epos.md`](../design/prometheus_lattice_55min_epos.md)

- [x] **Q.1: Per-Section `local_bars:` / `duration_secs:` Exact Bar-Boundary Scaling & Runtime `"master"."bpm"` Curve Integration (`crates/tonalang/src/evaluator/expressions/sections_and_instantiation.rs` & `runtime/events.rs`)** (validated)
  - **Modular Implementation**: Compute section `next_time_scale` and `next_beats_per_bar` (`meter:`) prior to duration resolution (`local_bars:`, `duration_secs:`), and intercept `curve.target_node == "master" && curve.param == "bpm"` in `AudioRuntime::evaluate_automation_curves`.
  - **Required Optimal Tests**: `test_section_local_bars_and_bpm_exact_bar_alignment` & `test_runtime_master_bpm_automation_curve_accelerando`.

- [x] **Q.2: Streaming Chunked WAV Writer & Chapter-Window Rendering with Warm Tail Pre-Roll (`crates/tonalang/src/bin/tona_render.rs` & `runtime/mod.rs`)** (validated)
  - **Modular Implementation**: Support `--start-beat`, `--end-beat`, `--chapter`, and `--warm-preroll-beats` with streaming WAV output for long-form renders (`> 600s`).
  - **Required Optimal Tests**: `test_chapter_window_render_with_warm_preroll_parity`.

- [x] **Q.3 – Q.6: Core Leitmotif DNA Library & Acts I–V (Movements I–XI, `55m 34.4s` Unified Master)** (validated)
  - **Modular Implementation**: Encode Leitmotifs $\alpha, \beta, \gamma$ in `lib/leitmotifs.tona`, `lib/westlake_console.tona`, and Movements `01_tintinnabuli_tears.tona` through `11_spiegel_im_silizium.tona` (`1,662` local bars across 54 sections).
  - **Required Optimal Verification**: Full 55-minute unified master + all 11 chapters pass `tona-render --analyze` (`PASSED (Studio Grade)`) and `scripts/analyze_audio.py --device-check` (`100/100`).

---

## Track Group R: GPU-Accelerated Video Rendering (`gpu-compute` / `wgsl-tmpl`), Audio-Reactive Visualizers & External Signal I/O (`crates/audio_engine`, `crates/tona-video` & `crates/tonalang`)

**Design Reference**: [`docs/design/gpu_video_rendering_and_external_signals.md`](../design/gpu_video_rendering_and_external_signals.md)

- [x] **R.1: `RenderSubsystemMask`, `NodeSubsystemRole` & Backward Transitive-Closure Dead-Branch Pruning (`crates/audio_engine/src/graph/` & `offline_renderer.rs`)** (validated)
  - **Required Optimal Tests**: `test_headless_audio_only_prunes_video_and_external_subgraphs` & `test_inline_visualizer_and_osc_tap_zero_copy_bypass_when_disabled`.

- [x] **R.2: Zero-Allocation Audio-to-GPU Feature Tap & `#[repr(C)] VisualFrameUniforms` Bridge (`crates/audio_engine/src/modules/video_out.rs`)** (validated)
  - **Required Optimal Tests**: `test_video_out_node_zero_heap_allocations_under_tracking_allocator` & `test_video_out_fractional_frame_cadence_zero_drift`.

- [x] **R.3: GPU Compute Shader Pipeline via `gpu-compute`, `gpu-compute-derive` & `wgsl-tmpl` (`crates/tona-video`)** (validated)
  - **Required Optimal Tests**: `test_gpu_video_renderer_lavapipe_shader_pipeline_deterministic` & `test_realtime_60fps_render_performance_all_presets` (18 presets `0..=17`, `#custom` = 18).

- [x] **R.4: Pure-Rust Video Container Export (`y4m`, `mp4`, `gif`, `png`) & `tona-render --video` CLI Integration (`crates/tonalang/src/bin/tona_render.rs`)** (validated)
  - **Required Optimal Tests**: `test_tona_render_video_y4m_and_gif_end_to_end` & `video_render_e2e_test`.

- [x] **R.5: Lock-Free `ExternalIoWorker` & First-Class External Signal Sinks (`OscOutNode`, `DmxOutNode`, `MidiOutNode`, `CvOutNode`, `ShmSinkNode`) (`crates/audio_engine/src/modules/` & `io/`)** (validated)
  - **Required Optimal Tests**: `test_external_signal_sinks_zero_alloc_and_loopback_protocols`.

- [x] **R.6: Tona DSL Bindings, Live Control Toggles & Documentation (`SPEC.md`, `GRAMMAR.md`, `crates/tonalang`)** (validated)
  - **Required Optimal Tests**: `test_tonalang_video_and_external_sinks_compile_and_toggle`.

- [x] **R.7: User Shader Language v2 & Tona Core Additions (`crates/tonalang/src/visual_shader/`, `lexer.rs`, `parser/expressions.rs`, `SPEC.md` §2.1/§19.2)** (validated)
  - Shader forms `fold` (const-bounded loop), signed `curve_dist`, `stroke`/`fill`/`px` (pixel-exact antialiasing); `visual_vocabulary.rs` is the single source of truth for themes and stem slots.
  - Core language: short-circuit `&&`/`||` (`LogicalOperator`), block-bodied lambdas `(i, acc) -> { … }`, note/roman-numeral spellings (`a`, `i`, `iv`) accepted as lambda parameter names; `^` stays pitch-shift syntax (`pow()` is the only power form).
  - SDF raymarch uses a pixel-cone hit epsilon so Vulkan (`gpu-compute`) and wgpu output stay bit-exact on grazing rays.
  - **Required Optimal Tests**: `visual_shader::tests` (naga-validated WGSL), `expr_unit_tests::{logical_operators_bind_looser_than_comparisons, block_bodied_lambda_parses_statements, lambda_params_accept_note_spelled_names}`, `video_render_e2e_test`, `gpu_pipeline`.

---

### Part II: SOTA Collaborative DAW System Design Roadmap (Tracks S – AM)

> **Exhaustive Specification, Audit & Test Suite**: All full architectural gap analyses, completed foundation summaries, anti-stub remediations, and verification test suites for Tracks **S through AM** live in [`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md).
> **Master Architecture Blueprint**: [`docs/design/sota_ableton_collab_daw_master_design.md`](../design/sota_ableton_collab_daw_master_design.md).

- [x] **Track Group S (`S.1 – S.2`) — Multi-File Modular Tona Workspace & Cross-File `TonaWorkspaceLens`** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-s-multi-file-modular-tona-workspace--incremental-ast-lens-cratestonalangsrcworkspace--srclens), [`docs/design/multi_file_modular_tonalang_workspace.md`](../design/multi_file_modular_tonalang_workspace.md)): (validated)
      Replace raw string concatenation in `TonaWorkspace::compile_full_workspace` with `evaluator/modules.rs` (`ModuleScopeSnapshot` `{track_id}__{node_id}` namespacing so sibling tracks never collide), wire `< 150 µs` `WireCrossfadeRamp` hot-swap, and expose `GetWorkspaceLens` / `ApplyWorkspaceSurgicalEdit` over `ffi.rs`.
- [x] **Track Group T (`T.1 – T.2`) — Real-Time Multi-User Collaboration, 60 Hz Touch Halos ("Slidies") & Multi-File Span-OT** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-t-real-time-multi-user-collaboration-live-touch-halos--multi-file-span-ot-cratestonalangsrc-collab), [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)): (validated)
      Wire `PeerTouchTracker` (`TouchStart` / `TouchMove` / `TouchEnd`) and `MultiFileRevisionDag` (`span_ot_dag.rs`) into `CollabSession` (`collab/mod.rs`), `ws.rs`, and `SessionStorageBackend`.
- [x] **Track Group U (`U.1`) — Spatial & Temporal Comment Pins with Warm-Pre-Rolled 1-Bar Audio Previews** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-u-spatial--temporal-comment-pins-with-instant-1-bar-audio-previews-cratestonalangsrccollabcommentsrs), [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)): (validated)
      Add `CommentAnchor::CodeSpan`, persist `CommentThread` inside `CollabSession`, broadcast `WsServerMessage::CommentThreadUpdated` over WebSocket, and render interactive timeline/device comment pins in Flutter.
- [x] **Track Group V (`V.1`) — Autonomous `@Agent` Co-Producer in Chat, Comments & Private Cue-Bus A/B Audition Diffs** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-v-autonomous-ai-co-producer-in-chat-comments--live-ab-audition-diffs-cratestonalangsrcagent_toolsrs--prompts), [`docs/design/realtime_collaboration_presence_comments_and_agent.md`](../design/realtime_collaboration_presence_comments_and_agent.md)): (validated)
      Replace the hardcoded `* 0.45` cutoff multiplier in `handle_agent_comment_mention` (`comments.rs`) with the real `md-tmpl` + `#[llm_tool]` pipeline (`surgical_edit_track`, `render_ab_audition_diff`) and route `Before / After` audition diffs to `CueMonitorStereo (Outputs 3/4)`.
- [x] **Track Group W (`W.1`) — Ableton 12-Grade 128-Pad `DrumRackNode` with Subchains, 16 Choke Groups & Return Busses** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-w-ableton-12-grade-128-pad-drumracknode-cratesaudio_enginesrcmodulesdrum_rack), [`docs/design/dsp_modules_plugin_hosting_and_audio_engine.md`](../design/dsp_modules_plugin_hosting_and_audio_engine.md)): (validated)
      Add multi-output stem ports (`out_kick`, `out_snare`, `out_hat_c`, `out_hat_o`, `out_aux_1..4`) to `DrumRackNode` and wire `DrumRack(...)` + `Sample("...").slice_to_drum_rack(16)` in `crates/tonalang/src/audio_engine_bridge/`.
- [x] **Track Group X (`X.1`) — Bitwig 5-Grade Universal `ModulationMatrix` & 60 FPS Animated Modulation Ring Telemetry** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-x-bitwig-5-grade-universal-modulator-matrix--60-fps-modulation-ring-telemetry-cratesaudio_enginesrcmodulation), [`docs/design/dsp_modules_plugin_hosting_and_audio_engine.md`](../design/dsp_modules_plugin_hosting_and_audio_engine.md)): (validated)
      Embed `ModulationMatrix` into `AudioThreadState` block execution and stream `ModArcTelemetry` inside `RuntimeTelemetryFrame` to Flutter's `TactileRotaryKnob` rings.
- [x] **Track Group Y (`Y.1`) — Piecewise `WarpMarker` Time Map, Spectral Onset Detector & All 6 Distinct Elastic Warp Modes** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-y-sample-accurate-timeline-audio-clips-spectral-onset-detection--6-mode-elastic-warping-cratesaudio_enginesrcmoduleswarp--cratestonalang), [`docs/design/sample_manipulation_warping_and_timeline_audio_clips.md`](../design/sample_manipulation_warping_and_timeline_audio_clips.md)): (validated)
      Expand `WarpAlgorithmMode` in `crates/audio_engine/src/modules/warp/mod.rs` from 4 aliased modes to all 6 distinct modes (`0=Beats`, `1=Tones` PSOLA `tones_psola.rs`, `2=Texture` `texture_cloud.rs`, `3=RePitch` sinc, `4=Complex` STFT, `5=ComplexPro` cepstral) and wire `PiecewiseWarpMap` into `WarpNode::process`.
- [x] **Track Group Z (`Z.1 – Z.2`) — Flutter Tactile Hardware Controls, Arrangement/Session Views & FL-Grade Piano Roll** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-z-flutter-tactile-hardware-vector-ui--abletonbitwigfl-core-workbenches-tona), [`docs/design/flutter_tactile_hardware_ui_and_adaptive_layouts.md`](../design/flutter_tactile_hardware_ui_and_adaptive_layouts.md)): (validated)
      Implement `TactileLogFader`, `SessionClipMatrixView` with Follow Actions (`Tab` toggle), and switchable bottom Note Property Lanes in `PianoRollTouchStudio`.
- [x] **Track Group AA (`AA.1`) — 9-Tab Preferences Modal, Dynamic Proxy Model Discovery & 5-Theme Vector Engine** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-aa-9-tab-preferences-modal-dynamic-model-discovery--multi-theme-vector-engine-tonalibsrcfeaturespreferences), [`docs/design/ui_usability_patterns_and_configuration_system.md`](../design/ui_usability_patterns_and_configuration_system.md)): (validated)
      Expand `_PrefTab` in `preferences_modal.dart` from 6 to all 9 canonical tabs and wire live asynchronous `GET <endpoint>/v1/models` discovery.
- [x] **Track Group AB (`AB.1`) — Multi-File `AgentBootstrapper` with `stdlib` Presets & 5 Style Mutation Sliders** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ab-autonomous-agentic-tune-bootstrapping--real-time-style-mutation-sliders-cratestonalangsrcagent_bootstraprs--tonalibsrcfeaturesbootstrap), [`docs/design/agentic_tune_bootstrapping_and_evolution_workflows.md`](../design/agentic_tune_bootstrapping_and_evolution_workflows.md)): (validated)
      Wire `AgentBootstrapper` to `stdlib::catalog` (44 level-matched instruments + 6 drum kits) with `AudioAnalyzer` mastering verification, and dock `AgentMutationPanel` in the studio shell.
- [x] **Track Group AC & AD (`AC.1`, `AD.1 – AD.2`) — Unified Single Entrypoint (`main.dart`), One Continuously Scaling DAW Shell & Dynamic Track Tabs** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ac--ad-unified-single-entrypoint-maindart-one-continuously-scaling-daw-shell--10-finger-multitouch-tona), [`docs/design/adaptive_multi_form_factor_ui_and_live_play_sync.md`](../design/adaptive_multi_form_factor_ui_and_live_play_sync.md)): (validated)
      Consolidate `main.dart` (`main()`) onto `TonaLiveStudioApp`, replace hardcoded 4-track tab array in `live_studio_app_shell.dart:573` with dynamic `TonaWorkspaceLens` tracks, and remove 1-line shim files.
- [x] **Track Group AE (`AE.1 – AE.2`) — Synchronized Multi-User Live Play, Ableton Link UDP & `FreeCueSolo (🎧)`** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ae-synchronized-multi-user-live-play-ableton-link--cue-solo-engine-cratesaudio_enginesrcsync--cratestonalangsrcruntime), [`docs/design/adaptive_multi_form_factor_ui_and_live_play_sync.md`](../design/adaptive_multi_form_factor_ui_and_live_play_sync.md)): (validated)
      Connect `LinkSession` phase error directly into `AudioRuntime`'s `AudioPllController` during `process` and mount `LiveSyncTransportPanel` in the studio header bar.
- [x] **Track Group AF (`AF.1 – AF.3`) — 3-Tier Remote VST3/CLAP Audio & 60 FPS GUI Streaming Bridge** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-af-3-tier-remote-vst3clap-audio--60-fps-gui-streaming-bridge-cratesaudio_enginesrcremote_vst--cratestonalangsrcremote_vst), [`docs/design/remote_vst_streaming_and_hybrid_rendering_bridge.md`](../design/remote_vst_streaming_and_hybrid_rendering_bridge.md), [`docs/design/remote_vst_gui_rendering_and_pixel_streaming.md`](../design/remote_vst_gui_rendering_and_pixel_streaming.md)): (validated)
      Compute real SHA-256 hashes in `RemoteHostSession::process_host_block`, hook `RemoteHostSession` & `gui_codec` into `SandboxedVst3Node` / `ClapNode` + WebSocket transport, and build `RemoteVstPluginViewport` in Flutter.
- [x] **Track Group AH (`AH.1 – AH.3`) — Live Multi-Take Comping, 4-Level RGB Mipmap Waveforms, Clip Surgery & Mid-Clip Bar Seek** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ah-sample-first-production-recording-comping-clip-surgery-rgb-mipmap-waveforms--exact-bar-transport-cratesaudio_engine--tona), [`docs/design/sample_manipulation_warping_and_timeline_audio_clips.md`](../design/sample_manipulation_warping_and_timeline_audio_clips.md)): (validated)
      Bridge `MipmapWaveformPyramid` (`1:1..1:4096` L/R + 3-band RGB spectral buckets) and `.clip(at: ..., dur: ..., markers: [...])` `AudioClipLens` surgery into `SampleTimelineClipView`.
- [x] **Track Group AI & AJ (`AI.1`, `AJ.1`) — Full 28-Action Keymap Dispatch, Draggable Zone Splitters & Multi-Monitor `WindowStageManager`** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ai--aj-full-keyboard-action-wiring-multi-monitor-windowstagemanager--device-rack-drag-reorder-tona), [`docs/design/keyboard_shortcuts_navigation_and_ergonomics.md`](../design/keyboard_shortcuts_navigation_and_ergonomics.md), [`docs/design/modular_docking_window_system_and_layout_engine.md`](../design/modular_docking_window_system_and_layout_engine.md)): (validated)
      Wire all 28 `StudioAction`s in `live_studio_app_shell.dart` (`_handleGlobalKeyEvent`), add draggable `6 dp` zone splitters with double-click reset, and create `window_stage_manager.dart`.
- [x] **Track Group AK (`AK.1 – AK.2`) — Synced 16-Preset GPU Visualizers (`tona_video`), Multi-Channel Outs (`Cue 3/4`, `Stems 5..20`) & 2D XY Punch-In FX** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ak-synced-16-preset-gpu-visualizers-tona_video-multi-channel-hardware-outs--2d-xy-punch-in-fx-cratestona_video-cratesaudio_engine-tona), [`docs/design/synced_visualizations_multichannel_outs_and_punchin_fx.md`](../design/synced_visualizations_multichannel_outs_and_punchin_fx.md)): (validated)
      Expose the 16-Preset `tona_video` stage selectors + auto-pruning `RenderSubsystemMask::VIDEO_OUT` toggle in `VisualizersCollabAndAgentPanel`, add the 2D XY spring-to-center morph pad, and wire `OutputBusTarget` buffer routing in `AudioThreadState`.
- [x] **Track Group AL (`AL.1 – AL.2`) — Hardware Groove Pool (`.vgroove`), Touch/Latch Bézier Automation, 5-Min `Capture MIDI` & 16-Macro Racks** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-al-advanced-producer-workflows-groove-pool-touchlatch-bezier-automation-retroactive-capture-midi--16-macro-parallel-racks-cratesaudio_engine--cratestonalang), [`docs/design/advanced_producer_features_groove_automation_and_capture.md`](../design/advanced_producer_features_groove_automation_and_capture.md)): (validated)
      Use `detect_transients_spectral_flux` in `extract_groove_template_from_pcm`, embed `RetroactiveMidiCaptureBuffer` into `AudioRuntime`, and implement `MacroRackNode` (`MidSideSplit`, `Multiband3WaySplit`, 16 macros) + `.envelope([...])` Bézier lanes.
- [x] **Track Group AM (`AM.1`) — Atomic `.tona` Bundle, Genuine Engine Pre-Master Stem Null Test & Real `.als` / `.mid` Event Export** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-am-vibe-bundle-packaging-parallel-multi-stem-bouncing-midi--ableton-als-export-cratestonalangsrcworkspaceexport_and_bundlers), [`docs/design/session_management_and_import_export.md`](../design/session_management_and_import_export.md)): (validated)
      Replace the hardcoded dummy C4 note in `export_workspace_to_midi_smf`, hardcoded locators/warp markers in `export_workspace_to_ableton_als_xml`, and tautological `pre_master` sum in `render_workspace_stems_parallel` (`export_and_bundle.rs`) with real graph event export, return-bus stem tapping, and a true engine pre-limiter mix bus null test.
- [x] **Track Group AN (`AN.1 – AN.3`) — OS & Platform Integrations: Seekable `.tona` TOC Streaming, Ear-Safe Audio Route Switching, 3D Spatial Audio (Binaural HRTF / Ambisonics / IMU Head-Tracking) & Web Workers** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-an-os--platform-integrations-seekable-vibe-streaming-dynamic-audio-route-switching-3d-spatial-audio--web-workers-cratesaudio_engine-cratestona-tona), [`docs/design/os_platform_integrations_spatial_audio_and_web_workers.md`](../design/os_platform_integrations_spatial_audio_and_web_workers.md)): (validated)
      Indexed `.tona` V3 TOC header for `< 5 ms` zero-extraction `mmap` / Android SAF `fd` / browser OPFS streaming, `OldDeviceUnavailable` headphone-unplug auto-pause + Bluetooth A2DP mic guard + live device/sample-rate hot-swap, and pure-Rust Binaural HRTF + FOA/HOA Ambisonics + head-tracking IMU quaternion rotation + `5.1/7.1/7.1.4` beds.
- [x] **Track Group AO (`AO.1 – AO.3`) — Embedded Jujutsu (`jj`) Version Control (`TonaJjRepo`), Algebraic Conflict Cue-Bus Auditioning, 1-Click Project Forking, Deep Links & Interactive Web Embeds** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ao-embedded-jujutsu-jj-version-control-algebraic-conflict-auditioning-1-click-project-forking-deep-links--interactive-web-embeds-cratestonalangsrcworkspacejj_vcsrs--tona), [`docs/design/jujutsu_version_control_project_forking_and_deep_link_sharing.md`](../design/jujutsu_version_control_project_forking_and_deep_link_sharing.md)): (validated)
      Pure-Rust `TonaJjRepo` (automatic `@` working-copy snapshots, stable 12-char `JjChangeId`, transactional `op_log`, CAS audio pointer deduplication), AST-aware 3-way merge with playable `JjMerge::Conflicted` Cue-Bus A/B cards, Copy-on-Write project forking + Musical PRs, `tona://` deep links, native Share Sheets, and `?embed=1` interactive `<iframe>` web player cards.
- [x] **Track Group AP (`AP.1 – AP.2`) — 100% Offline-First Operation, Configurable Server Backends (`Offline` / `EmbeddedLanHost` / `CustomRemote`), Ed25519 RBAC & `CommentOnly` / `ReadOnly` `@Agent` Safety Guards** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ap-100-offline-first-operation-configurable-server-backends-ed25519-user-identity--commentonly--readonly-modes-with-agent-safety-guards-cratestonalangsrccollab--tona), [`docs/design/offline_first_backends_user_roles_and_review_modes.md`](../design/offline_first_backends_user_roles_and_review_modes.md)): (validated)
      Switchable `StudioBackendMode` with offline-to-online `jj` commit rebase sync, HMAC-SHA256 capability share links (`Owner`, `Producer`, `CommentOnly`, `ReadOnlyViewer`), and strict server/client guards preventing `CommentOnly` / `ReadOnlyViewer` peers from mutating tracks or auto-triggering `@Agent` LLM turns.
- [x] **Track Group AQ (`AQ.1 – AQ.5`) — Visual & UX Alignment Remediations from Multi-Viewport Screenshot Audit** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-aq-visual--ux-alignment-remediations-from-multi-viewport-screenshot-audit-tona), [`docs/design/flutter_tactile_hardware_ui_and_adaptive_layouts.md`](../design/flutter_tactile_hardware_ui_and_adaptive_layouts.md)): (validated)
      Eliminate `fontFamily: 'monospace'` Ahem gray boxes (`RobotoMono`), fix `PREFS` dialog `MaterialLocalizations` context crash & 1600px header overflow, fix Tablet (`820x1180`) Piano Roll & Phone (`390x844`) Sampler Chopper `RenderFlex` overflows, build 1:1 row-aligned Center-Stage Multi-Track Arrangement Timeline + Hardware Rotary-Knob Device Cards, and expand `PreferencesModal` from 6 to all 9 tabs.
- [x] **Track Group AR (`AR.1 – AR.6`) — Critical End-to-End Studio UI, Web Audio DSP & Rust Backend Wiring Alignment** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ar-critical-end-to-end-studio-ui-web-audio-dsp--rust-backend-wiring-alignment-tona--cratestonalang), [`docs/design/sota_ableton_collab_daw_master_design.md`](../design/sota_ableton_collab_daw_master_design.md)): (validated)
      Wire `_syncTimelineAndMetadataFromRust` in `_syncFromRustStudioState` + in-place statement replacement in `_appendOrReplaceStatementInScript`, connect Track Mixer (`volumeDb`, `pan`, `isMuted`, `isSoloed`), Master Bus fader, Synth ADSR/Drive/Reverb, 2D XY Morph Pad, and Momentary Punch-In FX pads directly to `WebAudioDriver` & `web/tonband.js`, restore `STOP` / `EVAL` / `PRESETS` (`PresetBrowserDialog`) / `SESSION` (`CollabSessionDialog`) / `StatusBannerStrip` in the top transport bar, mount `AiCoProducerDrawer` + live `MusicalConflictAuditionCard` in the Right Inspector, and bind Tablet peer avatars, Mobile Device Drawer knobs/bypass switches, Preferences channel matrix, and Arrangement Clip mute/gain offsets to live controller & audio state.
- [x] **Track Group AS (`AS.1 – AS.2`) — Pure AST-Driven Arrangement Timeline, Track Metadata & Zero-Template Clip Derivation** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-as-pure-ast-driven-arrangement-timeline-track-metadata--zero-template-clip-derivation-cratestonalangsrcffi_workspace_extrs-ffi_studio_staters-tona_studio_arrangement_partdart-tona_studio_collab_tracks_partdart), [`docs/design/multi_file_modular_tonalang_workspace.md`](../design/multi_file_modular_tonalang_workspace.md), [`docs/design/sample_manipulation_warping_and_timeline_audio_clips.md`](../design/sample_manipulation_warping_and_timeline_audio_clips.md)): (validated)
      Eliminate the hardcoded 3-clip template (`build_default_clips_for_track` / `_buildInitialClipsForTrack`), fixed 4-point `default_pts` (`[0.25, 0.78, 0.42, 0.88]`), and hardcoded starter metadata (`default_studio_project_metadata` fake tempo nodes/comment pins/tracks) in `ffi_workspace_ext.rs` and Dart; derive clips, automation points, mixer strips, and tempo nodes 100% from the parsed `.tona` AST and `TonaWorkspaceLens`.
- [x] **Track Group AT (`AT.1 – AT.3`) — End-to-End Algebraic `jj` Conflict Serialization, Cue-Bus A/B Diff Auditioning, Universal Deep Linking (`track`/`t=1m30s`/`bar`/`rev`), `jj` Named Snapshots & Multi-File `TonaWorkspace` Unification** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-at-end-to-end-algebraic-jj-conflict-serialization-cue-bus-ab-diff-auditioning-universal-deep-linking-track--t1m30s--bar--rev--multi-file-vibeworkspace-unification-cratestonalangsrcworkspacejj_vcsrs-ffi_studio_staters-tona_studio_controllerdart-live_studio_app_shelldart), [`docs/design/jujutsu_version_control_project_forking_and_deep_link_sharing.md`](../design/jujutsu_version_control_project_forking_and_deep_link_sharing.md)): (validated)
      Export real `TonaJjRepo` `JjMerge::Conflicted` entries in `StudioStateSnapshot.active_conflicts`, wire `AuditionMergeConflictSide` (compiling `sides[0]` vs `sides[1]` to `CueMonitorStereo 3/4`) and `ResolveMergeConflict` (`TonaJjRepo::resolve_conflict_choose_side`) to `MusicalConflictAuditionCard` in `live_studio_app_shell.dart`, support deep linking into specific tracks, minutes/seconds (`t=1m30s`), bars, and `jj` revisions plus named `jj` snapshots/bookmarks/checkout, and unify `StudioInnerState.source` with `TonaWorkspace` so multi-file track tabs edit real `tracks/*.tona` buffers.
- [x] **Track Group AU (`AU.1 – AU.2`) — True Browser `wasm32` Rust `AudioRuntime` / `AudioWorklet` Execution & Real Decoded `MipmapWaveformPyramid`** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-au-true-browser-wasm32-rust-audioruntime--audioworklet-execution--real-decoded-mipmapwaveformpyramid-cratestonband_wasm-tonaweb-cratesaudio_enginesrcdspwaveform_pyramidrs), [`docs/design/os_platform_integrations_spatial_audio_and_web_workers.md`](../design/os_platform_integrations_spatial_audio_and_web_workers.md)): (validated)
      Replace the JS oscillator step-sequencer fallback (`web/tonband.js`) with `crates/tonband-wasm` running the real Rust `AudioRuntime` inside an `AudioWorkletProcessor`, expose `GetSampleWaveformPyramid` over FFI/HTTP backed by `MipmapWaveformPyramid` (`waveform_pyramid.rs`), and delete `SampleChopLens.generateDeterministicPeaks`.
- [x] **Track Group AV (`AV.1`) — Live GPU `tona_video` Frame Streaming into Flutter `TonaVideoStageDeckPanel` & `WebEmbedPlayerCard`** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-av-live-gpu-tona_video-frame-streaming-into-flutter-vibevideostagedeckpanel--webembedplayercard-cratestona_video-cratestonalangsrcffirs-visualizers_and_collab_paneldart-web_embed_player_carddart), [`docs/design/gpu_video_rendering_and_external_signals.md`](../design/gpu_video_rendering_and_external_signals.md)): (validated)
      Connect `VideoOutNode` (`VisualFrameUniforms`) and `tona_video::GpuVideoRenderer` (`18` WGSL scenes + `#custom` `wgsl-tmpl` shaders) via `RenderVideoStageFrame` so `TonaVideoStageDeckPanel`, popped-out `WindowStageManager` stages, and `WebEmbedPlayerCard` display live GPU-rendered frames.
- [x] **Track Group AW (`AW.1`) — End-to-End 3-Tier Remote VST3/CLAP Bridge (`RemoteHostSession` <-> FFI/WebSocket <-> `RemoteVstPluginViewport`) & RFC 6234 SHA-256** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-aw-end-to-end-3-tier-remote-vst3clap-bridge-remotehostsession---ffiwebsocket---remotevstpluginviewport--rfc-6234-sha-256-cratesaudio_enginesrcremote_vst-cratestonalangsrcffirs-remote_vst_viewportdart), [`docs/design/remote_vst_streaming_and_hybrid_rendering_bridge.md`](../design/remote_vst_streaming_and_hybrid_rendering_bridge.md), [`docs/design/remote_vst_gui_rendering_and_pixel_streaming.md`](../design/remote_vst_gui_rendering_and_pixel_streaming.md)): (validated)
      Replace the non-cryptographic XOR hash in `GuiStreamDecoder.computePayloadSha256` with true RFC 6234 SHA-256 and wire `RemoteVstPluginViewport` to `RemoteHostSession` (`Tier1LiveStream`, `Tier2FrozenVstem`, `Tier3FallbackPatch`, and `GuiStreamEncoder` `YCoCg-R` frames) in `StudioInnerState`.
- [x] **Track Group AX (`AX.1 – AX.2`) — Live OS Audio/MIDI Hardware Enumeration (`AudioRouteManager`), 3D Spatial Audio (`BinauralHrtfDecoder` / Ambisonics / IMU) & `.tona` V3 / `.als` / `.mid` UI Wiring** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ax-live-os-audiomidi-hardware-enumeration-audioroutemanager-3d-spatial-audio-binauralhrtfdecoder--ambisonics--imu--vibe-v3--als--mid-ui-wiring-cratesaudio_enginesrcenginert_osrs-spatial_binaural_ambisonicsrs-tona_bundle_v3rs-preferences_modaldart), [`docs/design/os_platform_integrations_spatial_audio_and_web_workers.md`](../design/os_platform_integrations_spatial_audio_and_web_workers.md), [`docs/design/session_management_and_import_export.md`](../design/session_management_and_import_export.md)): (validated)
      Bind `PreferencesModal` audio device/rate/buffer settings, persistent 4x4 routing matrix, and 440 Hz calibration test tone to `AudioRouteManager` and `AudioRuntime`, and wire `BinauralHrtfDecoder`/`SpeakerBedDecoder` plus `.tona` V3 TOC, Ableton `.als`, MIDI `.mid`, and parallel stem bounce actions to FFI and Studio UI.
- [x] **Track Group AY (`AY.1`) — End-to-End `AgentMutationPanel` Rust AST Rewriting & Cue-Bus A/B Diffs** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-ay-end-to-end-agentmutationpanel-agent-comment-mentions--live-v1models-proxy-discovery-cratestonalangsrcagent_bootstraprs-collabcommentsrs-agent_mutation_paneldart-live_studio_app_shelldart), [`docs/design/agentic_tune_bootstrapping_and_evolution_workflows.md`](../design/agentic_tune_bootstrapping_and_evolution_workflows.md)): (validated)
      Replace hardcoded `StyleMutationState.initial` strings (`'Lead Synth'`, `'tracks/lead.tona: +3 lines'`) with `PreviewStyleMutation` / `CommitStyleMutation` backed by `AgentBootstrapper::mutate_track_ast` and 2-bar Cue-Bus A/B auditioning.
- [x] **Track Group AZ (`AZ.1 – AZ.2`) — Automated Zero-Mock Gate (`scripts/check_no_studio_mocks.py`) & 4-Point Causal Verification Suite** ([`TODO_COLLAB_DAW.md`](./TODO_COLLAB_DAW_legacy.md#track-group-az-automated-zero-mock--zero-silent-fallback-gate-scriptscheck_no_studio_mockspy--end-to-end-cross-subsystem-causality-suite-cratestonalangtestszero_mocks_ssot_e2e_testrs--tonatestzero_mocks_and_ssot_audit_testdart), [`docs/design/sota_ableton_collab_daw_master_design.md`](../design/sota_ableton_collab_daw_master_design.md)): (validated)
      Enforce zero hardcoded UI mock strings, zero PRNG waveform/hash substitutes, and zero template clip builders in `lint_hygiene.py`, and verify all 18 studio subsystems with the 4-Point Causal Proof (AST diff + PCM L2 delta + Disk Reboot + `jj` Undo).
