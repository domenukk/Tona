//! Pure `no_std` implementation of Fons Adriaensen's 13-tone MTDM estimator.
//!
//! A continuous 13-tone signal is synthesized purely from the absolute stream
//! frame index and transmitted through the hardware path under test. The
//! returned signal is quadrature-demodulated against all 13 tones and passed
//! through a two-stage low-pass filter (`200 / sample_rate` per 16-sample decimation
//! step):
//!
//! - Tone 0 (strong reference tone) determines the fractional delay within one
//!   [`DEMOD_INTERVAL`] (`16` frames).
//! - Tones 1..12 (quiet binary-weighted helper tones) resolve 12 integer bits,
//!   yielding an unambiguous measurement range of `16 * 2^12 = 65,536` frames
//!   (`~1.365 s` at `48 kHz`) with sub-sample precision, resilience to polarity
//!   inversion, heavy attenuation (`-24 dB+`), and additive noise.
//!
//! Zero mutexes, zero heap allocations in
//! [`Mtdm::process`],
//! [`Mtdm::process_sample`],
//! [`Mtdm::resolve`], and
//! [`Mtdm::make_report`].

use alloc::vec::Vec;

/// Number of simultaneous tones in the MTDM probe signal (1 reference + 12 helpers).
pub const NUM_TONES: usize = 13;

/// Quadrature accumulator decimation cadence in samples.
///
/// The resolved delay is expressed in multiples of this interval (`16` frames).
pub const DEMOD_INTERVAL: usize = 16;

/// Unambiguous round-trip delay range in frames (`16 * 2^12 = 65,536`).
pub const MAX_DELAY_FRAMES: f64 = (DEMOD_INTERVAL as f64) * 4096.0;

/// Per-tone phase increments in `1/65536`ths of a turn per sample (`jack_delay` table).
///
/// At `48 kHz` the reference tone (`4096`) sits at `3,000 Hz`. Only the integer
/// step ratios matter to the phase resolver, not the absolute sample rate.
pub const TONE_STEP: [u32; NUM_TONES] = [
    4096, 2048, 3072, 2560, 2304, 2176, 1088, 1312, 1552, 1800, 3332, 3586, 3841,
];

/// Amplitude of the strong reference tone (`index 0`) in the probe signal.
pub const REFERENCE_AMPLITUDE: f32 = 0.20;

/// Amplitude of each of the twelve helper tones (`indices 1..13`) in the probe signal.
pub const HELPER_AMPLITUDE: f32 = 0.01;

/// Maximum helper-tone residual (in turns) considered a clean, locked resolution.
pub const MTDM_MAX_ERROR: f64 = 0.3;

/// Default sample rate (Hz) used when constructing a default [`Mtdm`] instance.
pub const MTDM_DEFAULT_SAMPLE_RATE: f32 = 48_000.0;

/// Phase table resolution (`2^16` steps per full turn).
const PHASE_STEPS_PER_TURN: u32 = 65_536;

/// Bitmask wrapping accumulated phase into `0..PHASE_STEPS_PER_TURN`.
const PHASE_MASK: u32 = PHASE_STEPS_PER_TURN - 1;

/// Radians per discrete phase step (`2*pi / 65536`).
const PHASE_TO_RADIANS: f32 = core::f32::consts::TAU / (PHASE_STEPS_PER_TURN as f32);

/// Low-pass coefficient numerator (`wlp = 200.0 / sample_rate`).
const LP_COEFF_NUMERATOR: f32 = 200.0;

/// Minimum allowed sample rate to prevent division by zero.
const MIN_SAMPLE_RATE_HZ: f32 = 1.0;

/// Minimum sample-rate delta (Hz) required to recompute the low-pass coefficient.
const SAMPLE_RATE_CHANGE_EPSILON: f32 = 1e-3;

/// Tiny anti-denormal bias injected into the two-stage low-pass integrators.
const ANTI_DENORMAL_BIAS: f32 = 1e-20;

/// Minimum reference-tone magnitude required to attempt phase resolution.
const REFERENCE_ENERGY_THRESHOLD: f64 = 0.001;

/// Hard helper-tone residual limit (in turns) above which resolution fails.
const MAX_HELPER_RESIDUAL_TURNS: f64 = 0.4;

/// Fraction of [`MAX_DELAY_FRAMES`] above which a resolved value is treated as
/// near-wraparound and rejected in [`Mtdm::make_report`].
const WRAPAROUND_GUARD_RATIO: f64 = 0.9;

/// Tolerance below zero (in frames) clamped to `0.0` for zero-delay jitter.
const NEGATIVE_ZERO_TOLERANCE_FRAMES: f64 = -0.5;

/// Minimum signal integration duration (seconds) before allowing a converged lock.
const MTDM_MIN_INTEGRATION_SECS: f32 = 0.25;

/// Minimum continuous stability duration (seconds) required to lock a resolved delay.
const MTDM_LOCK_STABLE_SECS: f32 = 0.125;

/// Sub-block frame cadence at which [`MtdmLockTracker`] evaluates [`Mtdm::make_report`].
pub const MTDM_CONVERGENCE_STEP_FRAMES: usize = 512;

/// Maximum drift (in frames) between consecutive resolved reports while locking.
const MTDM_LOCK_STABILITY_TOLERANCE_FRAMES: f64 = 0.20;

const HALF_TURN: f64 = 0.5;
const FULL_TURN: f64 = 1.0;
const BINARY_RADIX: f64 = 2.0;

/// Failure modes returned by [`Mtdm::resolve`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MtdmResolveError {
    /// Reference-tone energy is below `REFERENCE_ENERGY_THRESHOLD`: silent,
    /// disconnected, or excessively attenuated return path.
    BelowThreshold,
    /// Helper-tone phase residuals exceed `MAX_HELPER_RESIDUAL_TURNS`: the
    /// integration window straddles a discontinuity, wrong polarity, or noise.
    Inconsistent,
}

/// High-level convergence state of an MTDM latency measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MtdmStatus {
    /// No loopback signal detected above threshold.
    #[default]
    BelowThreshold,
    /// Signal detected, but helper tones have not yet converged cleanly.
    Collecting,
    /// Clean, phase-locked round-trip delay resolved within error tolerance.
    Resolved,
}

/// Resolved snapshot produced by [`Mtdm::make_report`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MtdmReport {
    /// Convergence status of this measurement.
    pub status: MtdmStatus,
    /// Resolved round-trip delay in fractional frames (`0.0` unless `Resolved`).
    pub delay_frames: f64,
    /// Worst helper-tone phase residual in turns (`0.0..=0.5`).
    pub error: f64,
    /// Whether the measured hardware path inverts signal polarity (`180 deg`).
    pub inverted: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct ToneState {
    xa: f32,
    ya: f32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

/// Multi-Tone Delay Measurement demodulator and phase resolver.
#[derive(Debug, Clone)]
pub struct Mtdm {
    sample_rate: f32,
    wlp: f32,
    cnt: usize,
    inv: bool,
    del: f64,
    err: f64,
    next_frame: u64,
    tones: [ToneState; NUM_TONES],
}

impl Default for Mtdm {
    fn default() -> Self {
        Self::new(MTDM_DEFAULT_SAMPLE_RATE)
    }
}

/// Computes the discrete tone phase (`0..65536` mod `2^32`) at absolute stream
/// `frame` for a given `step` from [`TONE_STEP`].
#[inline]
#[must_use]
pub const fn tone_phase(step: u32, frame: u64) -> u32 {
    frame.wrapping_mul(step as u64) as u32
}

/// Synthesizes one sample of the 13-tone MTDM probe signal at absolute stream
/// `frame`.
#[inline]
#[must_use]
pub fn synthesize_frame(frame: u64) -> f32 {
    let mut out = 0.0_f32;
    for (idx, &step) in TONE_STEP.iter().enumerate() {
        let phase_rad = ((tone_phase(step, frame) & PHASE_MASK) as f32) * PHASE_TO_RADIANS;
        let amp = if idx == 0 {
            REFERENCE_AMPLITUDE
        } else {
            HELPER_AMPLITUDE
        };
        out += amp * -libm::sinf(phase_rad);
    }
    out
}

/// Synthesizes a `frames`-sample MTDM probe signal starting at frame index `0`.
#[must_use]
pub fn synthesize(frames: usize) -> Vec<f32> {
    (0..frames as u64).map(synthesize_frame).collect()
}

impl Mtdm {
    /// Creates a new MTDM demodulator configured for `sample_rate` (Hz).
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let safe_sr = if sample_rate.is_finite() {
            sample_rate.max(MIN_SAMPLE_RATE_HZ)
        } else {
            MTDM_DEFAULT_SAMPLE_RATE
        };
        Self {
            sample_rate: safe_sr,
            wlp: LP_COEFF_NUMERATOR / safe_sr,
            cnt: 0,
            inv: false,
            del: 0.0,
            err: 0.0,
            next_frame: 0,
            tones: [ToneState::default(); NUM_TONES],
        }
    }

    /// Updates the sample rate and low-pass smoothing coefficient without
    /// allocating.
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate.is_finite() && sample_rate >= MIN_SAMPLE_RATE_HZ {
            self.sample_rate = sample_rate;
            self.wlp = LP_COEFF_NUMERATOR / sample_rate;
        }
    }

    /// Returns the configured sample rate in Hz.
    #[must_use]
    #[inline]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns the absolute stream index that the next demodulated sample will occupy.
    #[must_use]
    #[inline]
    pub const fn stream_position(&self) -> u64 {
        self.next_frame
    }

    /// Sets the absolute stream index used for quadrature reference phases.
    #[inline]
    pub const fn set_stream_position(&mut self, frame: u64) {
        self.next_frame = frame;
    }

    /// Returns the last resolved delay in fractional frames.
    #[must_use]
    #[inline]
    pub const fn delay_frames(&self) -> f64 {
        self.del
    }

    /// Returns the worst helper-tone residual (in turns, `0.0..=0.5`) from the
    /// most recent [`Self::resolve`] call.
    #[must_use]
    #[inline]
    pub const fn error(&self) -> f64 {
        self.err
    }

    /// Returns `true` if polarity inversion (`180 deg`) is currently assumed.
    #[must_use]
    #[inline]
    pub const fn inverted(&self) -> bool {
        self.inv
    }

    /// Toggles the polarity-inversion assumption for subsequent [`Self::resolve`] calls.
    #[inline]
    pub const fn toggle_invert(&mut self) {
        self.inv = !self.inv;
    }

    /// Clears the quadrature accumulators and two-stage low-pass filter states
    /// while preserving `stream_position` and `sample_rate`.
    #[inline]
    pub const fn reset_filters(&mut self) {
        self.cnt = 0;
        let mut idx = 0;
        while idx < NUM_TONES {
            self.tones[idx] = ToneState {
                xa: 0.0,
                ya: 0.0,
                x1: 0.0,
                y1: 0.0,
                x2: 0.0,
                y2: 0.0,
            };
            idx += 1;
        }
    }

    /// Resets all measurement state (filters, stream position, resolved delay,
    /// error, and polarity flag) while preserving `sample_rate`.
    #[inline]
    pub const fn reset(&mut self) {
        self.reset_filters();
        self.inv = false;
        self.del = 0.0;
        self.err = 0.0;
        self.next_frame = 0;
    }

    /// Demodulates a single returned loopback sample and advances the internal
    /// stream position by one frame. Zero heap allocations.
    #[inline]
    pub fn process_sample(&mut self, sample: f32) {
        let frame = self.next_frame;
        for (tone, &step) in self.tones.iter_mut().zip(TONE_STEP.iter()) {
            let phase_rad = ((tone_phase(step, frame) & PHASE_MASK) as f32) * PHASE_TO_RADIANS;
            let cos_val = libm::cosf(phase_rad);
            let neg_sin_val = -libm::sinf(phase_rad);
            tone.xa += neg_sin_val * sample;
            tone.ya += cos_val * sample;
        }
        self.cnt += 1;
        if self.cnt == DEMOD_INTERVAL {
            let wlp = self.wlp;
            for tone in &mut self.tones {
                tone.x1 += wlp * (tone.xa - tone.x1 + ANTI_DENORMAL_BIAS);
                tone.y1 += wlp * (tone.ya - tone.y1 + ANTI_DENORMAL_BIAS);
                tone.x2 += wlp * (tone.x1 - tone.x2 + ANTI_DENORMAL_BIAS);
                tone.y2 += wlp * (tone.y1 - tone.y2 + ANTI_DENORMAL_BIAS);
                tone.xa = 0.0;
                tone.ya = 0.0;
            }
            self.cnt = 0;
        }
        self.next_frame = frame.wrapping_add(1);
    }

    /// Demodulates a contiguous slice of returned loopback samples. Chunk
    /// boundaries have zero effect on the demodulated state.
    pub fn process(&mut self, samples: &[f32]) {
        for &sample in samples {
            self.process_sample(sample);
        }
    }

    /// Resolves the 13 demodulated tone phases into a fractional delay in frames.
    ///
    /// # Errors
    ///
    /// - [`MtdmResolveError::BelowThreshold`] if the reference tone energy is
    ///   below `REFERENCE_ENERGY_THRESHOLD`.
    /// - [`MtdmResolveError::Inconsistent`] if any helper tone residual exceeds
    ///   `MAX_HELPER_RESIDUAL_TURNS`.
    pub fn resolve(&mut self) -> Result<f64, MtdmResolveError> {
        let ref_tone = &self.tones[0];
        let ref_mag = libm::hypot(f64::from(ref_tone.x2), f64::from(ref_tone.y2));
        if ref_mag < REFERENCE_ENERGY_THRESHOLD {
            return Err(MtdmResolveError::BelowThreshold);
        }

        let mut d =
            libm::atan2(f64::from(ref_tone.y2), f64::from(ref_tone.x2)) / core::f64::consts::TAU;
        if self.inv {
            d += HALF_TURN;
        }
        if d > HALF_TURN {
            d -= FULL_TURN;
        }

        let f0 = f64::from(TONE_STEP[0]);
        let mut bit_weight: u32 = 1;
        self.err = 0.0;

        for (tone, &step) in self.tones.iter().zip(TONE_STEP.iter()).skip(1) {
            let mut phase_diff = libm::atan2(f64::from(tone.y2), f64::from(tone.x2))
                / core::f64::consts::TAU
                - d * f64::from(step) / f0;
            if self.inv {
                phase_diff += HALF_TURN;
            }
            phase_diff -= libm::floor(phase_diff);
            phase_diff *= BINARY_RADIX;
            let k = libm::floor(phase_diff + HALF_TURN) as i64;
            let residual = libm::fabs(phase_diff - (k as f64));
            if residual > self.err {
                self.err = residual;
            }
            if residual > MAX_HELPER_RESIDUAL_TURNS {
                return Err(MtdmResolveError::Inconsistent);
            }
            let bit = (k as u32) & 1;
            d += f64::from(bit_weight * bit);
            bit_weight <<= 1;
        }

        self.del = (DEMOD_INTERVAL as f64) * d;
        Ok(self.del)
    }

    /// Produces a complete [`MtdmReport`], automatically retrying with flipped
    /// polarity inversion on marginal/inconsistent phase residuals and guarding
    /// against near-wraparound estimates.
    #[must_use]
    pub fn make_report(&mut self) -> MtdmReport {
        let mut status = match self.resolve() {
            Ok(_delay) if self.err <= MTDM_MAX_ERROR => MtdmStatus::Resolved,
            Err(MtdmResolveError::BelowThreshold) => MtdmStatus::BelowThreshold,
            Ok(_) | Err(MtdmResolveError::Inconsistent) => {
                self.toggle_invert();
                match self.resolve() {
                    Ok(_delay) if self.err <= MTDM_MAX_ERROR => MtdmStatus::Resolved,
                    Err(MtdmResolveError::BelowThreshold) => MtdmStatus::BelowThreshold,
                    Ok(_) | Err(MtdmResolveError::Inconsistent) => MtdmStatus::Collecting,
                }
            }
        };

        if status == MtdmStatus::Resolved
            && (self.del >= MAX_DELAY_FRAMES * WRAPAROUND_GUARD_RATIO
                || self.del < NEGATIVE_ZERO_TOLERANCE_FRAMES)
        {
            status = MtdmStatus::Collecting;
        }

        let delay_frames = if status == MtdmStatus::Resolved {
            self.del.max(0.0)
        } else {
            0.0
        };

        MtdmReport {
            status,
            delay_frames,
            error: self.err,
            inverted: self.inv,
        }
    }
}

/// Sample-rate-invariant convergence and lock tracker wrapping [`Mtdm`].
///
/// Shared by `HardwarePingNode` and `ExternalHardwareFxNode` (`std`) so both
/// hardware-loopback probes lock cleanly once the two-stage low-pass filter has
/// settled and consecutive reports agree within tolerance, without ever
/// overwriting a locked measurement with subsequent noise.
#[derive(Debug, Clone)]
pub struct MtdmLockTracker {
    mtdm: Mtdm,
    tx_frame: u64,
    frames_since_check: usize,
    signal_frames: usize,
    stable_frames: usize,
    candidate_delay: f64,
    candidate_inverted: bool,
    has_candidate: bool,
    locked_report: Option<MtdmReport>,
    latest_status: MtdmStatus,
}

impl Default for MtdmLockTracker {
    fn default() -> Self {
        Self::new(MTDM_DEFAULT_SAMPLE_RATE)
    }
}

impl MtdmLockTracker {
    /// Creates a new lock tracker configured for `sample_rate` (Hz).
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            mtdm: Mtdm::new(sample_rate),
            tx_frame: 0,
            frames_since_check: 0,
            signal_frames: 0,
            stable_frames: 0,
            candidate_delay: 0.0,
            candidate_inverted: false,
            has_candidate: false,
            locked_report: None,
            latest_status: MtdmStatus::BelowThreshold,
        }
    }

    /// Updates the sample rate without allocating.
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate.is_finite()
            && sample_rate >= MIN_SAMPLE_RATE_HZ
            && (self.mtdm.sample_rate() - sample_rate).abs() > SAMPLE_RATE_CHANGE_EPSILON
        {
            self.mtdm.set_sample_rate(sample_rate);
        }
    }

    /// Returns the configured sample rate in Hz.
    #[must_use]
    #[inline]
    pub const fn sample_rate(&self) -> f32 {
        self.mtdm.sample_rate()
    }

    /// Resets stimulus phase, demodulator filters, and lock state while
    /// preserving the configured sample rate.
    #[inline]
    pub const fn reset(&mut self) {
        self.mtdm.reset();
        self.tx_frame = 0;
        self.frames_since_check = 0;
        self.signal_frames = 0;
        self.stable_frames = 0;
        self.candidate_delay = 0.0;
        self.candidate_inverted = false;
        self.has_candidate = false;
        self.locked_report = None;
        self.latest_status = MtdmStatus::BelowThreshold;
    }

    /// Returns the locked [`MtdmReport`] if convergence has completed.
    #[must_use]
    #[inline]
    pub const fn locked_report(&self) -> Option<MtdmReport> {
        self.locked_report
    }

    /// Returns the most recent convergence status (`Resolved` once locked).
    #[must_use]
    #[inline]
    pub const fn status(&self) -> MtdmStatus {
        self.latest_status
    }

    /// Synthesizes `frames` of phase-locked MTDM stimulus into an interleaved
    /// output buffer with `channels` channels, advancing the transmit frame counter.
    pub fn synthesize_interleaved(&mut self, out_raw: &mut [f32], frames: usize, channels: usize) {
        if channels == 0 || frames == 0 {
            return;
        }
        let max_frames = frames.min(out_raw.len() / channels);
        for frame_idx in 0..max_frames {
            let sample = synthesize_frame(self.tx_frame);
            self.tx_frame = self.tx_frame.wrapping_add(1);
            let base = frame_idx * channels;
            for ch in 0..channels {
                out_raw[base + ch] = sample;
            }
        }
    }

    /// Advances the demodulator stream position to match transmit phase when
    /// no hardware return input buffer is connected during a block.
    #[inline]
    pub const fn skip_disconnected_return(&mut self) {
        self.mtdm.set_stream_position(self.tx_frame);
        if self.locked_report.is_none() {
            self.signal_frames = 0;
            self.stable_frames = 0;
            self.has_candidate = false;
            self.latest_status = MtdmStatus::BelowThreshold;
        }
    }

    /// Demodulates channel 0 of an interleaved hardware return buffer and
    /// updates convergence state. Returns `Some(report)` on the exact call
    /// where the tracker transitions into the locked state.
    pub fn demodulate_interleaved(
        &mut self,
        in_raw: &[f32],
        frames: usize,
        channels: usize,
    ) -> Option<MtdmReport> {
        if self.locked_report.is_some() {
            self.mtdm.set_stream_position(self.tx_frame);
            return None;
        }
        if channels == 0 || frames == 0 {
            return None;
        }
        let max_frames = frames.min(in_raw.len() / channels);
        let mut frame_idx = 0usize;
        while frame_idx < max_frames {
            let step_end = (frame_idx + MTDM_CONVERGENCE_STEP_FRAMES).min(max_frames);
            for i in frame_idx..step_end {
                self.mtdm.process_sample(in_raw[i * channels]);
            }
            let chunk_len = step_end - frame_idx;
            frame_idx = step_end;
            self.frames_since_check += chunk_len;

            if self.frames_since_check >= MTDM_CONVERGENCE_STEP_FRAMES || frame_idx == max_frames {
                let elapsed = self.frames_since_check;
                self.frames_since_check = 0;
                if let Some(locked) = self.evaluate_convergence(elapsed) {
                    return Some(locked);
                }
            }
        }
        None
    }

    fn evaluate_convergence(&mut self, elapsed_frames: usize) -> Option<MtdmReport> {
        let report = self.mtdm.make_report();
        match report.status {
            MtdmStatus::BelowThreshold => {
                self.signal_frames = 0;
                self.stable_frames = 0;
                self.has_candidate = false;
                self.latest_status = MtdmStatus::BelowThreshold;
                None
            }
            MtdmStatus::Collecting => {
                self.signal_frames = self.signal_frames.saturating_add(elapsed_frames);
                self.stable_frames = 0;
                self.has_candidate = false;
                self.latest_status = MtdmStatus::Collecting;
                None
            }
            MtdmStatus::Resolved => {
                self.signal_frames = self.signal_frames.saturating_add(elapsed_frames);
                let sr = self.mtdm.sample_rate();
                let min_integration = ((sr * MTDM_MIN_INTEGRATION_SECS) as usize).max(1);
                let required_stable = ((sr * MTDM_LOCK_STABLE_SECS) as usize).max(1);

                if self.has_candidate
                    && report.inverted == self.candidate_inverted
                    && libm::fabs(report.delay_frames - self.candidate_delay)
                        <= MTDM_LOCK_STABILITY_TOLERANCE_FRAMES
                {
                    self.stable_frames = self.stable_frames.saturating_add(elapsed_frames);
                } else {
                    self.stable_frames = 0;
                }
                self.candidate_delay = report.delay_frames;
                self.candidate_inverted = report.inverted;
                self.has_candidate = true;

                if self.signal_frames >= min_integration && self.stable_frames >= required_stable {
                    self.locked_report = Some(report);
                    self.latest_status = MtdmStatus::Resolved;
                    Some(report)
                } else {
                    self.latest_status = MtdmStatus::Collecting;
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;

    const TEST_RATE: f32 = 48_000.0;
    const TEST_RATE_USIZE: usize = 48_000;

    /// Synthesizes a loopback signal delayed by a fractional `delay_frames`
    /// using exact continuous-time phase evaluation (`frame - delay_frames`).
    fn fractional_delayed_signal(total_frames: usize, delay_frames: f64, gain: f32) -> Vec<f32> {
        let mut out = vec![0.0_f32; total_frames];
        for (idx, sample) in out.iter_mut().enumerate() {
            let src_frame = (idx as f64) - delay_frames;
            if src_frame < 0.0 {
                continue;
            }
            let mut val = 0.0_f64;
            for (tone_idx, &step) in TONE_STEP.iter().enumerate() {
                let turns = (src_frame * f64::from(step)) / f64::from(PHASE_STEPS_PER_TURN);
                let frac_turns = turns - libm::floor(turns);
                let phase_rad = frac_turns * core::f64::consts::TAU;
                let amp = if tone_idx == 0 {
                    f64::from(REFERENCE_AMPLITUDE)
                } else {
                    f64::from(HELPER_AMPLITUDE)
                };
                val += amp * -libm::sin(phase_rad);
            }
            *sample = (val as f32) * gain;
        }
        out
    }

    #[test]
    fn recovers_integer_and_fractional_delays_accurately() {
        for &delay in &[0.0_f64, 17.3, 512.0, 14_321.75, 50_000.25] {
            let total_frames = (delay as usize) + TEST_RATE_USIZE;
            let signal = fractional_delayed_signal(total_frames, delay, 1.0);
            let mut mtdm = Mtdm::new(TEST_RATE);
            mtdm.process(&signal);
            let report = mtdm.make_report();
            assert_eq!(
                report.status,
                MtdmStatus::Resolved,
                "delay {delay} must resolve, got {report:?}"
            );
            assert!(
                !report.inverted,
                "non-inverted delay {delay} flagged inverted"
            );
            assert!(
                libm::fabs(report.delay_frames - delay) < 0.05,
                "delay {delay}: resolved {:.4} (err {:.4})",
                report.delay_frames,
                report.error
            );
            assert!(
                report.error < 0.1,
                "delay {delay}: unexpected helper error {}",
                report.error
            );
        }
    }

    #[test]
    fn chunk_boundaries_produce_bit_identical_results() {
        let signal = fractional_delayed_signal(TEST_RATE_USIZE, 1000.0, 1.0);
        let mut chunked = Mtdm::new(TEST_RATE);
        for chunk in signal.chunks(997) {
            chunked.process(chunk);
        }
        let mut whole = Mtdm::new(TEST_RATE);
        whole.process(&signal);
        assert_eq!(chunked.resolve(), whole.resolve());
    }

    #[test]
    fn resolves_polarity_inverted_and_attenuated_paths() {
        // Polarity-inverted (-1.0) AND -24 dB attenuated (0.0625)
        let delay = 2_345.5_f64;
        let signal = fractional_delayed_signal(TEST_RATE_USIZE + 4096, delay, -0.0625);
        let mut mtdm = Mtdm::new(TEST_RATE);
        mtdm.process(&signal);
        let report = mtdm.make_report();
        assert_eq!(report.status, MtdmStatus::Resolved);
        assert!(report.inverted, "must detect 180-degree polarity inversion");
        assert!(
            libm::fabs(report.delay_frames - delay) < 0.05,
            "expected {delay}, got {:.4}",
            report.delay_frames
        );
    }

    #[test]
    fn resolves_under_additive_noise() {
        use fast_rands::Rand;

        let delay = 777.25_f64;
        let mut signal = fractional_delayed_signal(TEST_RATE_USIZE + 4096, delay, 1.0);
        let mut rng = fast_rands::StdRand::with_seed(0x5150_CAFE_D00D_1234);
        for sample in &mut signal {
            let unit = ((rng.next() as u32) as f32) / (u32::MAX as f32);
            let noise = (unit * 2.0 - 1.0) * 0.08;
            *sample += noise;
        }
        let mut mtdm = Mtdm::new(TEST_RATE);
        mtdm.process(&signal);
        let report = mtdm.make_report();
        assert_eq!(report.status, MtdmStatus::Resolved);
        assert!(
            libm::fabs(report.delay_frames - delay) < 0.15,
            "noisy path expected {delay}, got {:.4} (err {:.4})",
            report.delay_frames,
            report.error
        );
    }

    #[test]
    fn silence_reports_below_threshold() {
        let mut mtdm = Mtdm::new(TEST_RATE);
        mtdm.process(&vec![0.0_f32; TEST_RATE_USIZE / 8]);
        assert_eq!(mtdm.resolve(), Err(MtdmResolveError::BelowThreshold));
        let report = mtdm.make_report();
        assert_eq!(report.status, MtdmStatus::BelowThreshold);
        assert_eq!(report.delay_frames, 0.0);
    }

    #[test]
    fn synthesize_is_deterministic_and_amplitude_bounded() {
        let a = synthesize(2048);
        let b = synthesize(2048);
        assert_eq!(a, b);
        let peak = a.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(peak <= REFERENCE_AMPLITUDE + 12.0 * HELPER_AMPLITUDE + 1e-6);
        assert!(peak > REFERENCE_AMPLITUDE);
    }

    #[test]
    fn reset_filters_preserves_stream_position() {
        let mut mtdm = Mtdm::new(TEST_RATE);
        mtdm.set_stream_position(1234);
        let sig = synthesize(512);
        mtdm.process(&sig);
        assert_eq!(mtdm.stream_position(), 1234 + 512);
        mtdm.reset_filters();
        assert_eq!(mtdm.stream_position(), 1234 + 512);
        assert_eq!(mtdm.resolve(), Err(MtdmResolveError::BelowThreshold));
    }
}
