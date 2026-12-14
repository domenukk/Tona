# AAA Analog-Modeled Filter Topologies, Implicit ZDF Solvers & Polyphase Oversampling

## 1. Executive Summary & Current Shortcomings

An audit of `crates/tonband/src/dsp/filter/mod.rs`, `crates/tonband/src/modules/ladder_filter.rs`, `crates/tonband/src/modules/zdf_filter/mod.rs`, and `crates/tonband/src/resample/mod.rs` identified five structural gaps separating Tona's current filter pipeline from reference DAWs and synthesizers (Ableton Live 12 _Auto Filter_ / Cytomic MS2 / PRD / OSR, u-he Diva, Bitwig _Filter+_):

1. **Unit-Delay ($z^{-1}$) Feedback in "ZDF" and Ladder Filters**:
   - `LiteLadder::process` (`dsp/filter.rs:307`), `LadderFilterNode` (`modules/ladder_filter.rs:257`), and `ZdfFilterNode::process_sample_ladder` (`modules/zdf_filter.rs:158`) compute global resonance feedback as `feedback = k * state.s4` using the **previous sample's** $s_4$ state rather than solving the instantaneous algebraic loop $y_4[n] = f(x[n] - k \cdot y_4[n])$.
   - **Acoustic Consequence**: The extra $z^{-1}$ phase lag shifts the self-oscillation threshold $k_{\text{osc}}$ as a function of $f_c / f_s$, detunes self-oscillation flat at high frequencies, and causes resonance peak compression when sweeping cutoff above $3\text{ kHz}$.
2. **Unimplemented `Korg35` and `DiodeLadder` Topologies**:
   - In `ZdfFilterNode::process_buffer` (`modules/zdf_filter.rs:280-287`), `ZdfFilterType::Korg35` and `ZdfFilterType::DiodeLadder` fall through to the wildcard arm `_ => Self::process_sample_ladder(..., 4)`, executing the identical 4-pole transistor ladder code.
3. **Real-Time Heap Allocations & Missing Parameter Smoothing in `ZdfFilterNode`**:
   - `ZdfFilterNode::process_buffer` (`modules/zdf_filter.rs:303-370`) allocates `vec![0.0f32; frames * 2]` and `vec![0.0f32; stage1.len() * 2]` on the heap per channel every block when `oversample_factor > 1`, violating real-time zero-allocation invariants.
   - `ZdfFilterNode` lacks `ParameterSmoother` instances on `cutoff`, `resonance`, and `drive`, and reads only `.base()` on its modulation inputs, causing zipper noise and 256-sample staircase stepping on audio-rate filter FM.
4. **Scalar vs. SIMD Non-Linearity Mismatch in `LadderFilterNode`**:
   - Scalar `LadderFilterNode` (`modules/ladder_filter.rs:258`) applies `fast_tanh(x * drive - feedback)`, whereas the 8-channel SIMD path (`modules/ladder_filter.rs:737`) applies `diff / (1.0 + diff.abs())`, producing ~3.2 dB different harmonic distortion spectra depending on channel count.
5. **Low-Rejection 4-Tap Lagrange Oversampling & Missing Latency Reporting**:
   - `Upsampler` and `Downsampler` (`crates/tonband/src/resample/mod.rs:74-176`) use a 4-tap cubic Lagrange FIR (`[-0.0625, 0.5625, 0.5625, -0.0625]`) with only ~28 dB stopband attenuation and significant passband droop at $0.45 f_s$.
   - Neither `LadderFilterNode` nor `ZdfFilterNode` implements `get_latency(&self) -> u32`, breaking phase alignment in parallel dry/wet paths under `engine/latency.rs` (PDC).

---

## 2. Modular Architecture & File Layout (`< 1200` Lines Strict)

All filter and oversampling DSP is factored into self-contained, `#![no_std]`-compatible kernels in `crates/tonband/src/dsp/` and `crates/tonband/src/resample/`, shared across standalone graph nodes (`LadderFilterNode`, `ZdfFilterNode`) and per-voice synth/sampler filters (`PolySynthNode`, `SynthNode`, `SamplerNode`):

```text
crates/tonband/src/
├── dsp/
│   ├── filter.rs                 # Cytomic TPT 2-pole SVF (LP/HP/BP/Notch/Peak/Bell/Shelf) + multimode morph
│   ├── zdf_ladder.rs             # Implicit TPT 4-pole Moog transistor ladder (scalar f32 + SIMD f32x8 + NR solver)
│   ├── filter_korg35.rs          # Implicit TPT Korg-35 (MS-20) 2-pole Sallen-Key LP12/HP12 with dual-diode clipper
│   └── filter_diode.rs           # Implicit TPT 4-stage coupled Diode Ladder (TB-303/VCS3) with stage loading
├── resample/
│   ├── mod.rs                    # OversampleMode enum, OversampleFactor enum, shared traits
│   ├── polyphase_iir.rs          # 12th-order HIIR polyphase allpass half-band 2x/4x/8x cascade (zero-alloc)
│   └── fir_linear_phase.rs       # 32-tap / 64-tap Kaiser-windowed linear-phase half-band FIR (exact PDC)
└── modules/
    ├── ladder_filter.rs          # GraphNode wrapper around dsp::zdf_ladder + pre-allocated oversample scratch
    └── zdf_filter/
        ├── mod.rs                # ZdfFilterNode GraphNode, ParameterSmoothers, audio-rate FM, PDC reporting
        └── tests.rs              # Spectral, self-oscillation, phase-nulling, and zero-alloc unit tests
```

Every file is strictly capped below **800 lines** (enforced by `scripts/lint_hygiene.py` `MAX_FILE_LINES = 1199`).

---

## 3. Mathematical & Algorithmic Specifications

### 3.1 True Implicit Zero-Delay Feedback 4-Pole Transistor Ladder (`dsp::zdf_ladder`)

#### 3.1.1 Linear TPT Zero-Delay Predictor

Using Vadim Zavalishin's Topology-Preserving Transform (TPT), each 1-pole trapezoidal integrator stage $i \in \{1, 2, 3, 4\}$ with pre-warped cutoff coefficient $g = \tan(\pi f_c / f_s)$ satisfies:
$$v_i = G \cdot (u_i - s_i), \quad y_i = v_i + s_i = G u_i + S_i, \quad s_i^+ = y_i + v_i = 2 y_i - s_i$$
where:
$$G = \frac{g}{1 + g}, \quad S_i = \frac{s_i}{1 + g}$$

Cascading four identical stages ($u_1 = u, u_2 = y_1, u_3 = y_2, u_4 = y_3$) yields the instantaneous 4th-stage output $y_4$ as an explicit linear function of the feedback node $u$:
$$y_4 = G^4 u + G^3 S_1 + G^2 S_2 + G S_3 + S_4 = G^4 u + \Sigma_S$$
where $\Sigma_S = G (G (G S_1 + S_2) + S_3) + S_4$ (evaluated via 3 FMA instructions).

Closing the global negative feedback loop with resonance gain $k \in [0, 4.5]$ and bass-compensation factor $c_{\text{bass}} \in [0, 1]$ ($x_{\text{comp}} = (1 + c_{\text{bass}} k) \cdot x_{\text{in}} \cdot \text{drive}$):
$$u_{\text{lin}} = \frac{x_{\text{comp}} - k \Sigma_S}{1 + k G^4}$$

#### 3.1.2 Non-Linear 1-Step Newton-Raphson Transistor Saturation

In an authentic Moog differential transistor pair, the input differential pair and each capacitor stage saturate via $\tanh(\cdot)$. Define the implicit residual $F(u)$:
$$F(u) = u - \tanh\!\Big(x_{\text{comp}} - k \big(G^4 u + \Sigma_S\big)\Big) = 0$$
Using $u^{(0)} = \tanh(u_{\text{lin}})$ as the initial predictor, one analytical Newton-Raphson refinement step achieves $< 10^{-5}$ relative error across all stable and self-oscillating regimes:

$$
\begin{aligned}
\xi &= x_{\text{comp}} - k \big(G^4 u^{(0)} + \Sigma_S\big) \\
t &= \tanh(\xi), \quad \text{sech}^2(\xi) = 1 - t^2 \\
u^{(1)} &= u^{(0)} - \frac{u^{(0)} - t}{1 + k G^4 (1 - t^2)}
\end{aligned}
$$

Each subsequent 1-pole stage applies local transistor pair saturation with thermal asymmetry offset $\delta_{\text{asym}}$:
$$y_i = \tanh\!\big(G \cdot (y_{i-1} - s_i) + s_i\big)$$
Multi-pole tap weights $(c_0, c_1, c_2, c_3, c_4)$ on $(u, y_1, y_2, y_3, y_4)$ provide continuous or discrete mode selection:

- **LP24 (4-pole)**: $(0, 0, 0, 0, 1)$
- **LP18 (3-pole)**: $(0, 0, 0, 1, 0)$
- **LP12 (2-pole)**: $(0, 0, 1, 0, 0)$
- **BP24 (4-pole Bandpass)**: $(0, 0, 2, -4, 2)$
- **HP24 (4-pole Highpass)**: $(1, -4, 6, -4, 1)$

#### 3.1.3 Unified Scalar & SIMD Saturation

Both scalar (`f32`) and 8-lane SIMD (`wide::f32x8`) execution paths MUST invoke the identical `[5/4]` Padé $\tanh$ approximant (`fast_tanh` / `fast_tanh_f32x8` in `crates/tonband/src/fast_math/exp.rs`), eliminating the `diff / (1.0 + diff.abs())` divergence in `LadderFilterNode`.

---

### 3.2 Korg-35 (MS-20 Rev 1) Sallen-Key Topology (`dsp::filter_korg35`)

The Korg-35 IC is a 2-pole positive-feedback Sallen-Key topology where resonance is pushed into screaming self-oscillation ($k \in [0, 2.0]$, self-oscillation at $k = 2.0$) and clamped by an anti-parallel silicon diode pair in the feedback path.

1. **Linear TPT Integrator States** ($i \in \{1, 2\}$):
   $$G = \frac{g}{1 + g}, \quad S_1 = \frac{s_1}{1 + g}, \quad S_2 = \frac{s_2}{1 + g}$$
2. **Low-Pass Mode (`Korg35Mode::LowPass12`)**:
   - Stage 1 input: $u_1 = x_{\text{in}} \cdot \text{drive}$
   - Stage 1 output: $y_1 = G u_1 + S_1 + G \cdot \mathcal{D}(k \cdot y_2) - G \cdot y_2$
   - Stage 2 output: $y_2 = G y_1 + S_2$
   - Where the anti-parallel diode clipper transfer function $\mathcal{D}(v)$ is modeled smoothly as:
     $$\mathcal{D}(v) = v - \frac{v}{\sqrt{1 + (v / V_t)^2}} \quad \text{or} \quad \mathcal{D}(v) = \tanh(\alpha v)$$
   - Solving the implicit scalar equation for $y_2$:
     $$F(y_2) = y_2 \big(1 + G^2\big) - G \big(G u_1 + S_1\big) - S_2 - G^2 \tanh(k \cdot y_2) = 0$$
     via 1-step Newton-Raphson from predictor $y_2^{(0)} = \frac{G(G u_1 + S_1) + S_2}{1 + G^2 - k G^2 \text{sech}^2(k s_2)}$:
     $$y_2^{(1)} = y_2^{(0)} - \frac{F(y_2^{(0)})}{1 + G^2 - k G^2 \big(1 - \tanh^2(k y_2^{(0)})\big)}$$
3. **High-Pass Mode (`Korg35Mode::HighPass12`)**:
   - Exchanges capacitor/resistor injection ports so $u_{\text{hp}} = x_{\text{in}} \cdot \text{drive} - y_1$, producing the iconic MS-20 resonant low-end bump immediately above the high-pass cutoff.

---

### 3.3 Coupled 4-Stage Diode Ladder Topology (`dsp::filter_diode`)

Unlike the Moog transistor ladder (where transistor buffers isolate each RC stage), a diode ladder (Roland TB-303 / EMS VCS3) directly cascades four unbuffered diode-capacitor stages. Each stage $i$ loads stage $i-1$, creating bidirectional coupling:

1. **Stage Recurrence Relations**:
   - Stage 4 (terminal): $y_4 = G_4 y_3 + S_4$
   - Stage 3: $y_3 = G_3 (y_2 + \gamma_3 S_4) + S_3$
   - Stage 2: $y_2 = G_2 (y_1 + \gamma_2 \hat{S}_3) + S_2$
   - Stage 1: $y_1 = G_1 (u_{\text{in}} + \gamma_1 \hat{S}_2) + S_1$
2. **Stage Gain Factors & Feedback**:
   - Due to inter-stage loading (with relative capacitor scaling $[1, 0.5, 0.5, 0.5]$ as in the TB-303):
     $$g_1 = g, \quad g_2 = g_3 = g_4 = \frac{g}{2}$$
   - The backward coupling gains $\gamma_i$ and forward effective gains $G_i$ are solved bottom-up from stage 4 to stage 1 in $O(1)$ closed form (12 scalar multiplications per coefficient update), yielding overall open-loop gain $G_{\text{total}} = G_1 G_2 G_3 G_4$ and state contribution $\Sigma_{\text{diode}}$.
   - Global resonance feedback $k \in [0, 17.0]$ (self-oscillation at $k \approx 15.5$) with asymmetric diode bias saturation:
     $$u_{\text{in}} = \tanh\!\left(\frac{x_{\text{in}} \cdot \text{drive} - k \big(G_{\text{total}} u^{(0)} + \Sigma_{\text{diode}}\big)}{1 + k G_{\text{total}}}\right)$$
   - Followed by 1-step Newton-Raphson refinement on the input differential clipper.

---

### 3.4 Polyphase Allpass Half-Band Oversampling (`resample::polyphase_iir`)

To replace the 4-tap Lagrange interpolator in `crates/tonband/src/resample/mod.rs`:

1. **Architecture**:
   - Implement a 2-branch Parallel Allpass Polyphase Half-Band IIR filter (Laurent de Soras HIIR topology) using 6 first-order allpass sections (3 in Branch $A_0(z^2)$, 3 in Branch $A_1(z^2)$, yielding a 12th-order elliptic half-band response):
     - Stopband attenuation: **$> 92\text{ dB}$**
     - Passband ripple: **$< 0.001\text{ dB}$** up to $0.43 f_s$
     - Computational cost: **6 multiply-adds per 2x sample** (vectorizable across stereo/8-voice SIMD).
2. **Canonical Coefficient Constants (`crates/tonband/src/resample/polyphase_iir.rs`)**:
   ```rust
   pub const HIIR_2X_STAGE_COEFFS_A0: [f32; 3] = [0.077_115_08, 0.389_680_42, 0.781_189_2];
   pub const HIIR_2X_STAGE_COEFFS_A1: [f32; 3] = [0.211_324_87, 0.577_350_26, 0.931_851_6];
   ```
   For `4x` and `8x` oversampling, cascade stage 2 (`HIIR_4X_STAGE_COEFFS_*`) and stage 3 (`HIIR_8X_STAGE_COEFFS_*`) using looser transition bands ($0.25 f_s$), requiring only 2 allpass sections for the outer stages.
3. **Zero-Allocation Scratch Stack**:
   - Define a fixed-capacity stack buffer `pub const MAX_OVERSAMPLE_BLOCK_FRAMES: usize = 512;` (`[f32; MAX_OVERSAMPLE_BLOCK_FRAMES * 8]` or pre-allocated inside the node struct at `prepare()` time, never allocated during `process()`).
   - If a host requests `frames > MAX_OVERSAMPLE_BLOCK_FRAMES`, process in fixed chunks of `MAX_OVERSAMPLE_BLOCK_FRAMES` in a loop — guaranteeing **0 heap allocations** for any block size.
4. **Selectable Linear-Phase FIR Mode (`OversampleMode::LinearPhaseFir`) & PDC**:
   - Provide `OversampleMode::{MinimumPhaseIir, LinearPhaseFir}` parameter on `ZdfFilterNode`, `LadderFilterNode`, and `OversampleNode`.
   - Implement `GraphNode::get_latency(&self) -> u32`:
     - `1x`: `0` samples
     - `MinimumPhaseIir`: `2x -> 2`, `4x -> 3`, `8x -> 4` samples (integer group delay at $1\text{ kHz}$)
     - `LinearPhaseFir` (32-tap half-band): `2x -> 8`, `4x -> 12`, `8x -> 14` samples (exact constant group delay across $0\text{ Hz}..\text{Nyquist}$).

### 3.5 `PolySynth` Per-Voice 2× Nonlinear Filter Path (`ML.101` — implemented 2026-11-23)

**Previous baseline (before `ML.101`, measured 2026-11-23 at 48 kHz).** The per-voice 2× path in `poly_synth/voices/oscillator_voice/filter/oversample.rs` and `poly_synth/node/simd_voices.rs` did not use `resample::polyphase_iir`. It upsampled with a linear midpoint (`x_mid = 0.5 * (x[n-1] + x[n])`), stepped the filter twice at `2 * fs`, saturated both samples, and decimated with a 2-tap average. This was implemented three times (scalar, block-8, SIMD 8×8 lockstep).

Consequences:

- **Passband droop.** Midpoint interpolation plus the 2-tap average give $\cos^3(\pi f / 2 f_s)$: −0.35 dB at 5 kHz, −1.4 dB at 10 kHz, −6 dB at 20 kHz. Measured against the 1× path on an open-cutoff A2 saw: −0.4 dB (SVF) to −0.9 dB (ladder) at 5 kHz and −1.75 dB to −2.1 dB at 10 kHz. A voice therefore changes brightness when it crosses the oversampling gate.
- **Weak decimation.** The 2-tap average rejects only $\cos(\pi f / 2 f_s)$ between $f_s/2$ and $f_s$ (−5 dB at 30 kHz), so harmonics the saturators create in that band fold back almost unattenuated.
- **Small net benefit.** Inharmonic energy below 16 kHz, 1× versus 2× (C#7 saw, cutoff 9 kHz, `res: 0.22`): SVF `drive: 0.6` −38.6 → −46.2 dB, diode `drive: 0.6` −32.6 → −40.2 dB, Korg-35 `drive: 0.9` −31.4 → −39.0 dB, ladder `drive: 0.9` worst spur −48.0 → −61.2 dBc. The 2× path costs 45–80 % more voice CPU.
- **Gate.** `oversample_drive_min(filter_type)` (SVF and diode `1.20`, Korg-35 `1.40`, ladder `1.55`) was calibrated with `LADDER_RES_FEEDBACK_DRIVE_WEIGHT = 0.16`. That weight is now `0.90`, so the ladder threshold needs re-measuring.

**Target design.**

1. **Decimation.** One `PolyphaseIirDownsampler` per voice channel (8 `f32` of state). Keep saturating both 2× samples before decimation.
2. **Interpolation.** One `PolyphaseIirUpsampler` per voice channel, unless measurement shows that the intermodulation from midpoint images stays below the alias floor of the half-band decimator. Decide by measurement, not by default.
3. **Latency and gate flips.** Each half-band has 3.74 samples of group delay at the 2× rate near DC (sum of $2 (1 - a_k) / (1 + a_k)$ over a branch, plus the `z^-1` branch delay), so the 2× path lags the 1× path by 1.87 base-rate samples (decimator only) or 3.74 (both). Timbre and MPE can move a held voice across the gate, so:
   - add hysteresis (engage at the threshold, release 0.1 below it);
   - on a flip, run old and new paths for one 8-sample sub-block on a copy of `VoiceSvfState` and crossfade;
   - prime the half-band states with `prime_dc(x[n-1])` when engaging.
4. **SIMD.** `[f32x8; 4]` per branch for the lockstep path, gathered and scattered with the per-voice state, bit-comparable to the scalar path within the existing parity tolerance.
5. **PDC.** The delay is below 4 samples and internal to a voice; do not report node latency. Document it in `docs/modules/poly_synth.md`.

**Acceptance measurements (Gate R).**

- C#7 saw through `#svf_lp`, `drive: 0.6`, cutoff 9 kHz: inharmonic energy below 16 kHz ≤ −60 dB (now −46.2 dB).
- Open-cutoff A2 saw: 10 kHz harmonic of the 2× path within ±0.3 dB of the 1× path (now −1.75 to −2.1 dB).
- Sweeping `drive` across the gate on a held note: no sample step larger than the same sweep with the gate forced off.
- Scalar, block-8 and SIMD 8×8 paths agree within the existing parity tolerance.
- 12-voice ladder benchmark: 2× path at most 2× the 1× voice cost.

**Measured outcome (2026-11-23, 48 kHz dry `.reverb(mix: 0).delay(mix: 0)` to disable auto-sends):** `C#7` saw (`cutoff: 9khz`, `res: 0.22`) total inharmonic / worst spur `< 16 kHz`: `#svf_lp d=0.6` `-44.8/-47.6` (`1×`) → `-53.9/-55.7` (midpoint `2×`) → **`-60.5 dB / -67.3 dBc` (`HIIR 2×`)**; `#diode d=0.6` `-38.8/-42.7` → `-47.2/-49.6` → **`-54.6/-61.2`**; `#sallen_key_lp d=0.9` `-39.6/-44.1` → `-48.2/-50.9` → **`-56.1/-63.3`**; `#ladder24 d=0.6` `-67.7/-73.0` → `-75.8/-81.7` → **`-97.8/-106.3`** (with `LADDER_RES_FEEDBACK_DRIVE_WEIGHT = 0.90`, `LADDER_OVERSAMPLE_DRIVE_MIN = 1.55` catches every cell exceeding `-60 dB` while leaving every `1×` cell `≤ -71.1 dB / -77.1 dBc`). Round-trip DC group delay of `process_sample` → `process_pair` is `~3.24` base-rate samples (`1.87` `A0` + `1.37` `A1`). Open-cutoff `A2` saw restores the `cos³(π f / 2 fs)` midpoint droop (`+0.30 / +1.33 / +3.38 dB` at `4.95 / 9.9 / 15.07 kHz`). 12-voice `#ladder24` median render cost: `3.078 s` (`1×`) vs `4.543 s` (`2× HIIR`, **`1.48×`** vs `1.53×` midpoint).

---

## 4. `ZdfFilterNode` Real-Time Hardening & Audio-Rate FM

`ZdfFilterNode` (`crates/tonband/src/modules/zdf_filter/mod.rs`) is upgraded to match `LadderFilterNode`'s real-time safety and modulation capabilities:

1. **Pre-Allocated Smoothers**:
   - Embed `cutoff_smoother: ParameterSmoother`, `resonance_smoother: ParameterSmoother`, and `drive_smoother: ParameterSmoother` (`DEFAULT_SMOOTH_TIME_MS = 5.0`).
2. **Audio-Rate Modulation Inputs**:
   - When `inputs.cutoff`, `inputs.resonance`, or `inputs.drive` receives an `AudioBuffer` (via `ModulatedInput`), evaluate the modulation buffer **per-sample** (with coefficient caching when $|\Delta f_c| < 0.05\text{ Hz}$ and $|\Delta Q| < 10^{-4}$).
3. **Complete `ZdfFilterType` Dispatch**:
   - `ZdfFilterType::Ladder2P` -> `zdf_ladder::process_sample(..., LadderPoles::Two)`
   - `ZdfFilterType::Ladder4P` -> `zdf_ladder::process_sample(..., LadderPoles::Four)`
   - `ZdfFilterType::SvfLp` / `SvfHp` / `SvfBp` / `SvfNotch` -> `dsp::filter::CytomicSvf` with internal state saturation
   - `ZdfFilterType::Korg35` -> `filter_korg35::process_sample` (with `Korg35Mode::{LowPass12, HighPass12}`)
   - `ZdfFilterType::DiodeLadder` -> `filter_diode::process_sample`

---

## 5. Verification & Optimal Test Matrix

All implementations must pass the following deterministic test suite in `crates/tonband/src/modules/zdf_filter/tests.rs` and `crates/tonband/tests/`:

1. **1V/Octave Self-Oscillation Pitch Tracking Test (`test_zdf_ladder_self_oscillation_pitch_accuracy`)**:
   - Drive `zdf_ladder`, `filter_korg35`, and `filter_diode` into self-oscillation with a single Dirac impulse at $t = 0$ across target frequencies $f_c \in \{110, 440, 1760, 3520, 7040, 11000\}\text{ Hz}$ at $f_s = 48\text{ kHz}$ (`2x` oversampled).
   - Measure fundamental frequency via parabolic-interpolated zero-crossing and 16384-point Hann FFT peak.
   - **Assertion**: Measured frequency error must be **$< 5.0\text{ cents}$** across $110\text{ Hz}..11\text{ kHz}$ (demonstrating elimination of the $z^{-1}$ feedback tuning droop).
2. **Distinct Non-Linear Topology Spectral Fingerprint Test (`test_zdf_topologies_have_distinct_harmonic_spectra`)**:
   - Feed a $220\text{ Hz}$ sawtooth at `drive = 2.5, cutoff = 1200.0, resonance = 0.78` through `Ladder4P`, `Korg35`, and `DiodeLadder`.
   - **Assertion**:
     - `Ladder4P` exhibits predominantly odd-order ($3f_0, 5f_0$) symmetric saturation with $-24\text{ dB/oct}$ rolloff above $f_c$.
     - `Korg35` exhibits $-12\text{ dB/oct}$ rolloff with higher 2nd/3rd harmonic feedback edge around $f_c$.
     - `DiodeLadder` exhibits strong even-order ($2f_0, 4f_0$) asymmetry and shifted inter-stage resonance peak.
     - Pairwise L2 spectral distance between any two topologies must exceed $6.0\text{ dB}$ (proving zero fallback aliasing between enum variants).
3. **Scalar vs. `f32x8` SIMD Bit-Parity / `< -90 dB` Residual Test (`test_ladder_scalar_vs_simd_equivalence`)**:
   - Process identical 2-channel (scalar) and 8-channel (SIMD) swept-cutoff signals through `LadderFilterNode`.
   - **Assertion**: Max absolute difference $\max_n |y_{\text{scalar}}[n] - y_{\text{simd}}[n]| < 10^{-4}$ ($\le -80\text{ dBFS}$).
4. **HIIR Polyphase Stopband Rejection & Passband Flatness Test (`test_polyphase_iir_oversampler_rejection`)**:
   - Sweep sine tones above Nyquist/2 in the $2\times$ domain that would fold back into $[20\text{ Hz}, 18\text{ kHz}]$.
   - **Assertion**: Aliased foldback components are attenuated by **$\ge 85\text{ dB}$**, and passband ripple in $[20\text{ Hz}, 18\text{ kHz}]$ is **$\le 0.05\text{ dB}$**.
5. **Parallel Dry/Wet Phase-Nulling PDC Test (`test_oversampled_filter_pdc_phase_alignment`)**:
   - Route a broadband impulse through two parallel branches into a summing bus: Branch A = `ZdfFilterNode` (`oversample = 4x`, `LinearPhaseFir`, wide-open bypass), Branch B = polarity-inverted passthrough delayed by `Engine` PDC.
   - **Assertion**: Peak cross-correlation occurs at **lag = 0 samples**.
6. **Zero-Allocation Real-Time Audit (`test_zdf_filter_zero_heap_allocations`)**:
   - Run 1,000 blocks of `ZdfFilterNode` across `oversample_factor = 1, 2, 4, 8` and block sizes `64, 256, 1024` under `TrackingAllocator` (`hot_path_alloc_test.rs`).
   - **Assertion**: `alloc_count == 0 && dealloc_count == 0`.
7. **LibAFL + Autarkie Parameter & Audio Fuzzing (`fuzz_zdf_filters`)**:
   - Use `libafl` + `autarkie` grammar fuzzing over rapid sample-by-sample modulation of `(cutoff, resonance, drive, filter_type, oversample_factor)` including extreme step discontinuities ($20\text{ Hz} \leftrightarrow 20\text{ kHz}$, $Q: 0 \leftrightarrow 1.0$).
   - **Assertion**: Zero `NaN`, zero `Inf`, zero denormals (`|y| > 0 && |y| < 1e-30`), and bounded output energy $|y[n]| \le 8.0$.
