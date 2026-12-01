# Sample-Accurate Sub-Block Scheduling, Variable-Slope Envelopes, Expressive Voices & Warp DSP

## 1. Executive Summary & Current Shortcomings

An audit of `crates/tonband` and `crates/tonalang` identified four categories of sample-timing, envelope, voice-architecture, and time-warping deficits relative to Ableton Live 12, Bitwig Studio 5, and Logic Pro:

1. **Intra-Block MIDI Timing Bugs & Sample-0 Quantization (Track Group A)**:
   - `VoiceManager::dispatch_midi` (`crates/tonband/src/modules/voice_manager.rs:228-235`, used by `SynthNode` and `FmSynthNode`) ignores `TimedMidiEvent::timing`, quantizing all note events to sample 0 of the 256-sample block (~5.8 ms jitter at 44.1 kHz).
   - `PolySynthNode::process` (`crates/tonband/src/modules/poly_synth/node.rs:416-622`) and `SamplerNode::handle_midi_events_block` (`crates/tonband/src/modules/sampler/node/process/voice_processing.rs:64-72`) delay `NoteOn` via `trigger_abs_sample` / `v.delay`, **but execute `NoteOff`, `PitchBend`, `ChannelPressure`, `PolyPressure`, and `CC74` immediately at sample 0 of the block**. If `NoteOn(t=10)` and `NoteOff(t=180)` arrive in the same 256-sample block, `NoteOff` executes at sample 0 before `NoteOn` triggers, leaving the note hanging or prematurely released.
   - `AudioRuntime::evaluate_automation_curves` (`crates/tonalang/src/runtime/events.rs:352-422`) evaluates curves once per 256-sample block and dispatches scalar `AudioCommand::UpdateParam` messages instead of populating `Engine`'s sample-accurate `AutomationBuffer` slices (`crates/tonband/src/engine/automation.rs`).
2. **Envelope & Voice Signal Flow Limitations (Track Group C)**:
   - `LiteEnvelope` (`crates/tonband/src/dsp/envelope.rs`) has fixed linear attack and fixed 1-pole exponential decay/release ($RC$ multiplier `LN_001 = -6.91`), with no Delay, Hold, or user-adjustable slope tension (`attack_curve`, `decay_curve`, `release_curve`).
   - `PolySynthNode` (`oscillator_voice.rs:400-406`) copies the amplitude `attack/decay/sustain/release` directly into `filter_envelope` (no independent filter ADSR) and updates SVF filter coefficients only once every 8 samples in `process_simd_block` (`oscillator_voice.rs:782-788`).
   - `SynthNode` (`synth.rs:803-828`) applies VCA amplitude envelope _before_ the VCF and has no dedicated filter ADSR.
   - `SamplerNode` (`ram_playback.rs:202-232`) applies stereo panning and VCA _before_ the per-voice SVF filter (`left * env_val * pan_l` -> `filter_l`), causing `NoteOff` release to sweep the filter cutoff down simultaneously with volume and lacking any independent filter envelope.
3. **Velocity Matrix, Multi-Velocity Layering, Round-Robin & Sample Aliasing (Track Group D)**:
   - Synths and samplers lack configurable velocity-to-amplitude (`vel_to_amp`), velocity-to-cutoff (`vel_to_cutoff`), velocity-to-filter-envelope (`vel_to_filter_env`), velocity-to-attack-time (`vel_to_attack`), velocity-to-sample-start (`vel_to_sample_offset`), and velocity curve shaping (`vel_curve`).
   - `DrumMachineNode` (`drum_machine/mod.rs:53`) stores `samples: HashMap<u8, Arc<Vec<f32>>>` (1 flat sample per MIDI note), preventing velocity layers or round-robin variation.
   - `SamplerNode` (`sampler/types.rs:31-74`) supports `min_vel..max_vel` in `SampleZone` but has no Round-Robin (`seq_position` / `seq_length` / `rr_group`) and uses un-windowed 4-point Hermite interpolation (`ram_playback.rs:156`) with no anti-aliasing filter when pitching upward (`speed > 1.0`).
4. **Simplified `WarpNode` Kernels, Unmodulated `FdnReverb`, and Unfiltered `CompressorNode` Detector (Track Group E)**:
   - `BeatSyncGranularWarpKernel` (`modules/warp.rs:41-135`) leaves `grains: [WarpGrain; 8]` completely unused, advancing a single read pointer by `pitch_ratio / time_ratio` and hard-wrapping at `grain_len` with zero windowing or crossfade.
   - `ComplexPolyphonicPhaseVocoderKernel` (`modules/warp.rs:139-295`) uses `PV_FFT_SIZE = 256` (~172 Hz bin spacing) with no identity phase-locking around peaks or transient phase resets.
   - `FdnReverb` (`modules/reverb.rs:261-389`) has unmodulated integer delay lines and no input allpass diffusers.
   - `CompressorNode` (`modules/compressor.rs`) lacks an internal sidechain HPF/BPF EQ and program-dependent dual-stage auto-release.

---

## 2. Modular Architecture & File Layout (`< 1200` Lines Strict)

```text
crates/tonband/src/
├── dsp/
│   ├── sub_block_slicer.rs       # Zero-alloc sub-block event partitioning iterator over [0..frames]
│   ├── envelope.rs               # Existing LiteEnvelope + bridge to DahdsrEnvelope
│   ├── envelope_dahdsr.rs        # Variable-slope DAHDSR envelope (scalar + f32x8 SIMD + loop modes)
│   ├── velocity_matrix.rs        # Shared VelocityMatrix struct + curve evaluation (scalar + SIMD)
│   └── sinc_interp.rs            # 8-tap / 16-tap Kaiser-windowed sinc LUT + MIP-map selector
└── modules/
    ├── poly_synth/               # Independent filter_adsr, VelocityMatrix, per-sample SIMD SVF/ZDF
    ├── synth/                    # Osc -> Per-Voice VCF (with filter_env) -> VCA -> Pan + SubBlockSlicer
    ├── sampler/
    │   ├── types.rs              # SampleZone + RoundRobinMode + velocity crossfade + MIP-map levels
    │   └── node/                 # Sample -> Per-Voice VCF -> VCA -> Pan + SubBlockSlicer
    ├── drum_machine/
    │   ├── mod.rs                # SubBlockSlicer integration + VelocityMatrix
    │   └── sample_articulation.rs# Multi-velocity layers + Round-Robin groups per drum pad
    └── warp/
        ├── mod.rs                # WarpNode GraphNode + mode dispatch
        ├── beats_granular.rs     # True 8-grain Hann-windowed transient-locked Beats mode
        ├── complex_pv.rs         # 2048-pt STFT Phase Vocoder with peak phase-locking & transient reset
        └── complex_pro.rs        # True spectral-envelope (cepstral/liftered) formant-preserving warp
```

---

## 3. Detailed Subsystem Designs

### 3.1 Zero-Allocation Sub-Block Event Slicer (`dsp::sub_block_slicer`)

Instead of processing all MIDI events at sample 0 and hacking per-voice sample delays ONLY onto `NoteOn`, instruments use a shared, zero-allocation sub-block iterator that slices `[0..frames]` at event boundaries:

```rust
pub const MAX_EVENTS_PER_BLOCK: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubBlockSlice<'a> {
    pub start_frame: usize,
    pub end_frame: usize,
    pub events_at_start: &'a [TimedMidiEvent],
}

pub struct SubBlockSlicer<'a> {
    events: &'a [TimedMidiEvent],
    total_frames: usize,
    current_frame: usize,
    event_cursor: usize,
}
```

#### Execution Contract

1. Given `events: &[TimedMidiEvent]` (sorted in non-decreasing order of `timing.min(frames as u32 - 1)`), `SubBlockSlicer::new(events, frames)` yields contiguous sub-blocks `SubBlockSlice { start_frame, end_frame, events_at_start }`:
   - At `start_frame`, the instrument dispatches every `TimedMidiEvent` in `events_at_start` (`NoteOn`, `NoteOff`, `PitchBend`, `ChannelPressure`, `PolyPressure`, `ControlChange`) **immediately** into its voice state.
   - The instrument then renders frames `[start_frame .. end_frame]` (`sub_len = end_frame - start_frame`).
2. **SIMD Alignment Compatibility**:
   - In `PolySynthNode` (`OscillatorVoice::process_simd_block`), sub-blocks of length `sub_len` are processed in 8-sample `f32x8` chunks (`sub_len / 8`) followed by a scalar tail (`sub_len % 8`, at most 7 samples), achieving **exact 1-sample accuracy** for `NoteOn`, `NoteOff`, `PitchBend`, `PolyPressure`, and `CC74` while keeping $>95\%$ of frames on the 8-wide SIMD fast path!
3. **Sample-Accurate Automation Curve Evaluation (`crates/tonalang/src/runtime/events.rs`)**:
   - Replace the once-per-block `AudioCommand::UpdateParam` loop in `AudioRuntime::evaluate_automation_curves` with `AudioCommand::WriteAutomationSlice { node_id, param_idx, values: [f32; MAX_BLOCK_SIZE], len }`, writing directly into `Engine`'s `AutomationBuffer` (`crates/tonband/src/engine/automation.rs`) evaluated per-sample (or 8-sample SIMD step).

---

### 3.2 Variable-Slope DAHDSR Envelope (`dsp::envelope_dahdsr`)

```rust
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DahdsrStage {
    #[default]
    Idle = 0,
    Delay = 1,
    Attack = 2,
    Hold = 3,
    Decay = 4,
    Sustain = 5,
    Release = 6,
    FastRelease = 7,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnvelopeLoopMode {
    #[default]
    OneShot = 0,
    LoopAttackDecay = 1,
    LoopAttackHoldDecay = 2,
}
```

#### Tension Curve Math ($c \in [-1.0, +1.0]$)

For normalized linear stage progress $\tau \in [0.0, 1.0]$ during Attack, Decay, or Release, the shaped progress $\phi(\tau, c)$ is computed without branches or transcendentals in the sample loop using a rational tension transfer function:
$$\phi(\tau, c) = \frac{\tau \cdot (1 + k_c)}{1 + k_c \cdot \tau}, \quad k_c = \begin{cases} \frac{2c}{1 - 0.95 |c|} & c \neq 0 \\ 0 & c = 0 \end{cases}$$
where $k_c$ is precomputed once when stage parameters change:

- $c = 0.0 \implies k_c = 0 \implies \phi(\tau) = \tau$ (exact linear slope)
- $c < 0.0 \implies$ concave/exponential punch (ideal for plucks and percussive decays)
- $c > 0.0 \implies$ convex/logarithmic swell (ideal for brass/pad attacks)
- Cost: **1 multiplication, 1 FMA, and 1 reciprocal approximation per sample** (or `f32x8` vector).

---

### 3.3 Independent Filter/Pitch Envelopes & Canonical Voice Signal Flow

Every pitched voice in `PolySynthNode`, `SynthNode`, and `SamplerNode` enforces the canonical subtractive/sampling signal chain:

```mermaid
flowchart LR
    Osc["Oscillators / MIP-Mapped Sample"] --> Drive["Pre-Filter Drive"]
    Drive --> VCF["Per-Voice Multi-Mode VCF (SVF / ZDF Ladder / Korg35 / Diode)"]
    FEnv["Independent Filter DAHDSR + Keytrack + Vel-to-Filter"] --> VCF
    VCF --> VCA["Per-Voice VCA"]
    AEnv["Amp DAHDSR + Vel-to-Amp"] --> VCA
    VCA --> Pan["Equal-Power Stereo Pan"]
```

1. **Independent Filter Envelope Parameters**:
   - `filter_attack`, `filter_decay`, `filter_sustain`, `filter_release`, `filter_attack_curve`, `filter_decay_curve`, `filter_release_curve`, `filter_env_amount` (bipolar in semitones/octaves: `[-96.0, +96.0]` semitones so filter modulation is perceptual across octaves rather than linear Hz), and `filter_keytrack` (`[0.0, 1.0]`, where `1.0` = 100% 1V/oct tracking around `C4 = 261.63 Hz`).
   - Instantaneous per-voice cutoff frequency:
     $$f_{c,\text{voice}}[n] = f_{c,\text{base}}[n] \cdot 2^{\left(\frac{\text{env}_{\text{filt}}[n] \cdot \text{env\_amt\_st} + \text{keytrack} \cdot (\text{note} - 60.0) + \text{vel\_mod\_st}}{12.0}\right)}$$
2. **Per-Sample SIMD SVF Coefficient Interpolation (`OscillatorVoice::process_simd_block`)**:
   - Compute $g_{\text{start}}$ and $g_{\text{end}}$ at the boundaries of the 8-sample SIMD chunk and linearly interpolate $g[i] = g_{\text{start}} + \frac{i}{8}(g_{\text{end}} - g_{\text{start}})$ across the 8 samples, eliminating 8-sample coefficient stepping during ultra-fast (< 5 ms) percussive filter plucks.
3. **`SynthNode` & `SamplerNode` Signal-Flow Reordering**:
   - In `SynthNode::render_voices` (`crates/tonband/src/modules/synth.rs`), compute the oscillator sum, pass through per-voice `LiteSvf` / `ZdfLadder` modulated by `voice.filter_env`, and multiply by `amp_env_val` _after_ filtering.
   - In `SamplerNode` (`crates/tonband/src/modules/sampler/node/process/ram_playback.rs`), filter the mono/stereo sample through the per-voice filter modulated by `voice.filter_env`, then multiply by `amp_env_val * velocity_gain`, and apply `pan_l` / `pan_r` last.

---

### 3.4 Unified Velocity Matrix, Multi-Velocity Layering, Round-Robin & Sinc Interpolation

#### 3.4.1 `VelocityMatrix` (`dsp::velocity_matrix`)

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VelocityMatrix {
    pub vel_curve: f32,             // [-1.0, 1.0] (concave, linear, convex)
    pub vel_to_amp: f32,            // [0.0, 1.0] (default: 0.70 for synths, 0.85 for drums/samplers)
    pub vel_to_cutoff_st: f32,      // [-60.0, 60.0] semitones
    pub vel_to_filter_env: f32,     // [-1.0, 1.0] scales filter_env_amount
    pub vel_to_attack: f32,         // [-1.0, 1.0] scales attack time: attack * 2^(-vel * vel_to_attack * 2)
    pub vel_to_sample_offset: f32,  // [0.0, 1.0] shifts sample start deeper on soft hits
    pub release_vel_to_release: f32,// [-1.0, 1.0] scales release time by NoteOff velocity
}
```

With shaped velocity $v_s = \phi(\text{vel}, \text{vel\_curve}) \in [0, 1]$:

- Amplitude gain: $g_{\text{amp}} = (1 - \text{vel\_to\_amp}) + \text{vel\_to\_amp} \cdot v_s^2$ (40 dB dynamic range at `vel_to_amp = 1.0`, exact unity `1.0` at `vel_to_amp = 0.0`).

#### 3.4.2 Multi-Velocity Crossfade & Round-Robin (`SamplerNode` & `DrumMachineNode`)

```rust
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoundRobinMode {
    #[default]
    Cycle = 0,
    Random = 1,
    RandomNoRepeat = 2,
}
```

- Extend `SampleZone` (`crates/tonband/src/modules/sampler/types.rs`) and `DrumPadArticulation` (`crates/tonband/src/modules/drum_machine/sample_articulation.rs`) with:
  - `vel_xfade_low: u8`, `vel_xfade_high: u8` (equal-power $\cos/\sin$ velocity crossfade between adjacent velocity zones).
  - `rr_group: u8`, `seq_position: u8`, `seq_length: u8`, and per-pad/per-group `rr_counter: u8` + `last_rr_idx: u8` advancing deterministically via the node's Xorshift PRNG (`voice_rng_state`).
- **Bandlimited MIP-Map + 8-Tap Windowed-Sinc Sample Playback (`dsp::sinc_interp`)**:
  - Precompute a 256-phase $\times$ 8-tap Kaiser-windowed ($\beta = 7.8$) sinc table (`SINC_TABLE_256X8: [[f32; 8]; 256]`, 8 KB in `rodata`).
  - When pitching samples upward (`speed > 1.0`), scale the sinc filter cutoff by $1 / \text{speed}$ (or select from pre-filtered octave MIP-map levels generated at sample load time), eliminating high-frequency foldback aliasing across $\pm 3$ octaves.

---

### 3.5 AAA Warp Engine (`modules/warp/`), Modulated `FdnReverb`, and `CompressorNode`

1. **`Beats` Mode (`modules/warp/beats_granular.rs`)**:
   - Maintain 2 active overlapping grains (`WarpGrain`) per channel with Hann window crossfading ($w(\theta) = 0.5 - 0.5 \cos(2\pi \theta)$, $w_0 + w_1 \equiv 1.0$).
   - Advance each grain's internal read pointer at `pitch_ratio` (`2^(pitch_semitones / 12)`) while advancing the master timeline anchor at `1.0 / time_ratio`, completely decoupling pitch from time!
   - When `transient_envelope` detects an onset (`fast_env > slow_env * 2.2`), phase-align the next grain spawn directly to the transient sample index and support Ableton's 3 transient loop modes (`LoopOff`, `LoopForward`, `LoopPingPong`).
2. **`Complex` Mode (`modules/warp/complex_pv.rs`)**:
   - Upgrade from `PV_FFT_SIZE = 256` to `PV_FFT_SIZE = 2048` (`HOP_SYNTH = 512`, $4\times$ overlap) using a pre-allocated ring buffer and radix-2 Cooley-Tukey FFT.
   - Implement **Identity Phase Locking** (Laroche & Dolson): identify local spectral magnitude peaks $|X[k]| > |X[k\pm 1]|$ and lock the synthesis phases of neighboring bins $m \in [k_{\text{left}} .. k_{\text{right}}]$ to the peak bin's phase increment:
     $$\phi_{\text{syn}}[m, u] = \phi_{\text{syn}}[k_{\text{peak}}, u] + \big(\phi_{\text{ana}}[m, u] - \phi_{\text{ana}}[k_{\text{peak}}, u]\big)$$
   - Reset phase accumulators to $\phi_{\text{ana}}$ on broadband transient frames to eliminate phase-vocoder transient smearing.
3. **`Complex Pro` Mode (`modules/warp/complex_pro.rs`)**:
   - Estimate the true spectral envelope $E[k]$ via liftered real cepstrum (or smoothed log-magnitude moving average across 1/3-octave ERB bands), whiten the STFT spectrum $W[k] = X[k] / E[k]$ prior to pitch-shifting by $\alpha = \text{pitch\_ratio}$, and reapply $E[k \cdot \alpha^{1 - \text{formant\_preserve}}]$ at synthesis time.
4. **Modulated Diffused `FdnReverb` (`modules/reverb.rs`)**:
   - Add 4 series input Schroeder allpass diffusers ($g = 0.7$, prime lengths `[142, 107, 379, 277]` scaled by $f_s / 44100$), sinusoidal LFO fractional delay modulation (`Thiran` allpass or linear interpolation at `mod_rate = 0.65 Hz`, `mod_depth = 6.0` samples) inside the 8-line Householder FDN loop, and a 3-band crossover shelf (`low_rt60_mult`, `high_damping_hz`).
5. **Internal Sidechain EQ & Program-Dependent Auto-Release (`modules/compressor.rs`)**:
   - Add a 2-pole Cytomic SVF detector filter (`sc_hpf_hz: 20..600 Hz`, `sc_listen: bool`) in the sidechain RMS/Peak path and a dual-time-constant program-dependent release ($\tau_{\text{fast}} = 40\text{ ms}$ for transient peaks, $\tau_{\text{slow}} = 450\text{ ms}$ for sustained gain reduction).

---

## 4. Verification & Optimal Test Matrix

1. **Intra-Block `NoteOn` + `NoteOff` & Sub-Sample Offset Accuracy Test (`test_sub_block_slicer_intra_block_note_on_off`)**:
   - Send `NoteOn(note=60, vel=100, timing=17)` and `NoteOff(note=60, vel=64, timing=143)` inside a single 256-sample block to `PolySynthNode`, `SynthNode`, `FmSynthNode`, `SamplerNode`, and `DrumMachineNode`.
   - **Assertions**:
     - Samples `0..16` are exact digital silence (`0.0`).
     - Sample `17` is the exact first non-zero attack sample.
     - Sample `143` transitions the voice envelope to `Release` (and the voice eventually reaches `Idle` instead of hanging forever!).
2. **Sample-Accurate Automation Ramp Linearity Test (`test_sample_accurate_automation_no_staircase`)**:
   - Automate a synth's amplitude/cutoff over a 256-sample block via `AudioRuntime`.
   - **Assertion**: Sample-to-sample first derivative $\Delta y[n]$ is smooth and continuous across all 256 samples without a 256-sample staircase step at sample 0.
3. **DAHDSR Slope Tension & Loop Mode Test (`test_dahdsr_envelope_tension_curves_and_looping`)**:
   - Verify midpoint value at $\tau = 0.5$: for $c = 0.0$, $\phi(0.5) = 0.5 \pm 10^{-6}$; for $c = -0.8$, $\phi(0.5) < 0.25$ (concave); for $c = +0.8$, $\phi(0.5) > 0.75$ (convex). Verify `LoopAttackDecay` retriggers continuously while gated.
4. **Canonical Voice Signal-Flow Verification (`test_synth_and_sampler_vcf_before_vca_and_pan`)**:
   - Configure `SynthNode` and `SamplerNode` with `filter_env_amount = 0.0`, `cutoff = 1500 Hz`, `resonance = 0.85`, `release = 300 ms`, `pan = -1.0` (hard left). Trigger a note and release.
   - **Assertions**:
     - Right channel is exact zero (`< 1e-7`), proving Pan is post-VCF (no resonant ring leakage into opposite channel).
     - Spectral centroid during the 300 ms `Release` tail remains constant at the `Sustain` cutoff when `filter_env_amount = 0.0` (proving VCA release no longer sweeps the filter input or cutoff).
5. **Multi-Velocity Crossfade & Round-Robin Determinism Test (`test_sampler_and_drum_round_robin_and_vel_xfade`)**:
   - Configure a drum pad with 3 Round-Robin zones (`seq_length = 3`) and 2 velocity layers. Trigger 12 consecutive hits in `Cycle` and `RandomNoRepeat` modes.
   - **Assertions**: `Cycle` plays `0, 1, 2, 0, 1, 2...`; `RandomNoRepeat` never plays the same sample twice in a row (`idx[k] != idx[k-1]`) and visits all 3 zones.
6. **Sinc Interpolation Aliasing Suppression Test (`test_sampler_sinc_antialiasing_at_plus_24_semitones`)**:
   - Load a $7\text{ kHz}$ sine wave at $f_s = 48\text{ kHz}$ into `SamplerNode` and play at $+24$ semitones ($4\times$ speed, nominal $28\text{ kHz} > \text{Nyquist}$).
   - **Assertion**: Folded alias energy at $48 - 28 = 20\text{ kHz}$ is attenuated by **$\ge 60\text{ dB}$** relative to un-filtered Hermite interpolation.
7. **Warp `Beats` & `Complex` Independence Test (`test_warp_time_stretch_preserves_pitch_and_transients`)**:
   - Stretch a $440\text{ Hz}$ harmonic tone with transient clicks by `time_ratio = 2.0, pitch_semitones = 0.0` in both `Beats` and `Complex` modes.
   - **Assertion**: Output fundamental frequency remains **$440.0 \pm 0.5\text{ Hz}$** (previously shifted to $220\text{ Hz}$ in `Beats` mode!), and click transients have zero rectangular-wrap discontinuities.
