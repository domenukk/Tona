//! True-peak maximizer — the FINAL audio-altering stage of the master bus.
//!
//! This node sits after [`crate::modules::limiter::LimiterNode`] inside
//! `MasterBusNode` and guarantees the
//! rendered output stays under a true-peak (inter-sample) ceiling while pushing
//! the program material toward the project's loudness target.
//!
//! # Why a dedicated stage
//!
//! The master limiter runs at 2× oversampling and hard-clamps in the 2× domain,
//! then *downsamples* the clamped signal. Both facts let inter-sample peaks slip
//! through: (1) 2× is coarser than the meters' 4× estimate, and (2) downsampling a
//! hard-clamped signal reintroduces overshoot through the reconstruction filter's
//! negative FIR taps (Gibbs ringing).
//!
//! # Algorithm (deterministic, `#![no_std]`, reusable)
//!
//! 1. A single **static drive** (makeup) is applied *before* detection — a fixed gain,
//!    NOT a feedback AGC, so it is deterministic and preserves the relative loudness of
//!    intentionally quiet material.
//! 2. Inter-sample peaks are detected per channel with the shared BS.1770 4× windowed-sinc
//!    [`crate::dsp::true_peak::TruePeakInterpolator`] — the exact estimator the loudness meters use, so the limiter
//!    targets what the meters report (cubic or short-sinc detectors under-read bright
//!    material by up to ~0.7 dB).
//! 3. The stereo-linked required gain `min(1, ceiling / peak)` drives a
//!    [`crate::dsp::lookahead_envelope::LookaheadGainEnvelope`]: a sliding-minimum hold plus a moving-average attack ramp
//!    that reaches the required gain before the peak is emitted (no gain steps, no clicks),
//!    followed by a slow one-pole release.
//! 4. The gain is applied to the **native-rate**, look-ahead-delayed driven samples. The
//!    hold covers every output sample inside the interpolator's reconstruction window around
//!    a peak, so each of them is attenuated by at least that peak's required gain. The gain
//!    still varies inside the window (attack ramps toward later peaks), which can let the
//!    reconstructed peak land a few tenths of a dB above the ceiling (~0.3 dB measured on
//!    hard-clipped dense chords); [`crate::modules::true_peak_maximizer::MAXIMIZER_CEILING_DBTP`] sits 0.5 dB below the -1.0 dBTP
//!    delivery target to absorb that.
//!
//! # Graph module
//!
//! As a patchable module it passes the limited audio on `out` and exposes
//! `gain_reduction_db`: the deepest gain reduction of each block in dB (`<= 0`), held across
//! the block.

use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    dsp::{
        lookahead_envelope::LookaheadGainEnvelope,
        true_peak::{TRUE_PEAK_LATENCY_SAMPLES, TRUE_PEAK_TAPS, TruePeakInterpolator},
    },
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
    modules::metering::{constant_control_buffer, linear_to_db_floored},
};

/// Internal true-peak ceiling (dBTP).
///
/// Set below the -1.0 dBTP delivery target so the residual gain modulation of the release
/// and the final 16-bit quantisation stay well under -1.0 dBTP on any meter.
pub const MAXIMIZER_CEILING_DBTP: f32 = -1.5;

/// Default static drive (pre-brickwall makeup) in dB.
///
/// 0 dB makes the maximizer a TRANSPARENT true-peak limiter — unity gain for any signal
/// already under `MAXIMIZER_CEILING_DBTP`, reducing gain ONLY around peaks that would exceed
/// the ceiling. Loudness comes from the calibrated UPSTREAM gain staging (mixer master gain,
/// master-comp makeup), never from re-driving the brickwall, which would flatten dynamics.
pub const MAXIMIZER_DEFAULT_DRIVE_DB: f32 = 0.0;

/// Deepest gain reduction (dB) the `gain_reduction_db` output reports.
pub const MAXIMIZER_GAIN_REDUCTION_FLOOR_DB: f32 = -120.0;

/// Look-ahead time (ms). Matches the master limiter's 5 ms so the two stages share the
/// same latency budget; the attack ramp spans most of this window.
const MAXIMIZER_LOOKAHEAD_MS: f32 = 5.0;

/// Gain-envelope release time constant (ms).
const MAXIMIZER_RELEASE_MS: f32 = 100.0;

/// Shortest look-ahead (samples) at any sample rate: the hold must cover the interpolator's
/// detection latency plus its reconstruction window, and still leave room for an attack ramp.
const MIN_LOOKAHEAD_SAMPLES: usize = 4 * TRUE_PEAK_LATENCY_SAMPLES;

/// Sample rate assumed until [`TruePeakMaximizerNode::activate`] is called.
const DEFAULT_SAMPLE_RATE: f32 = 44_100.0;

/// Channel capacity reserved by [`TruePeakMaximizerNode::activate`].
const ACTIVATE_CHANNEL_CAPACITY: usize = 8;

/// Required-gain floor below which the envelope is not driven (silence / denormals).
const MIN_DETECTABLE_PEAK: f32 = 1e-6;

/// A `#![no_std]`, deterministic true-peak maximizer.
///
/// Operates in place on an interleaved, native-rate audio buffer via
/// [`Self::process_in_place`] (reusable outside the master bus, unit-tested at engine
/// level), and is also a patchable graph module (see the module docs).
#[derive(Debug)]
#[audio_node]
#[node(
    name = "True Peak Maximizer",
    doc = "docs/modules/true_peak_maximizer.md",
    cannot_cluster
)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    drive(
        Control,
        min = 0.0,
        max = 24.0,
        default = 0.0,
        unit = "dB",
        doc = "Static makeup applied before peak detection"
    ),
    ceiling(
        Control,
        min = -12.0,
        max = 0.0,
        default = -1.5,
        unit = "dBTP",
        doc = "True-peak ceiling the output is held under"
    )
)]
#[outputs(
    out(Audio, required, doc = "True-peak limited audio output"),
    gain_reduction_db(
        Audio,
        Control,
        doc = "Deepest limiter gain reduction of each block in dB (0 or negative), held across the block"
    )
)]
pub struct TruePeakMaximizerNode {
    /// Static drive / makeup applied before detection (dB).
    pub drive: f32,
    /// True-peak ceiling the gain reduction targets (dBTP).
    pub ceiling: f32,
    /// Look-ahead time (ms).
    lookahead_ms: f32,
    /// Gain-envelope release time (ms).
    release_ms: f32,
    /// Current sample rate (Hz).
    sample_rate: f32,

    /// Per-channel look-ahead delay lines, storing the DRIVEN native-rate samples.
    delay_lines: Vec<f32>,
    /// Per-channel circular-buffer cursors into `delay_lines`.
    delay_cursors: Vec<usize>,
    /// Size (power of two) of each channel's delay line.
    delay_buffer_size: usize,

    /// Per-channel 4× true-peak detectors (state persists across blocks).
    detectors: Vec<TruePeakInterpolator>,
    /// Stereo-linked smooth look-ahead gain envelope.
    envelope: LookaheadGainEnvelope,
    /// Minimum gain applied over the last block (linear), for UI metering.
    current_gr: f32,
    /// Per-sample smoothed linear drive to prevent clicks on dynamic drive changes.
    smoothed_drive_lin: f32,
    smoother_initialized: bool,
}

impl Default for TruePeakMaximizerNode {
    fn default() -> Self {
        let mut node = Self {
            drive: MAXIMIZER_DEFAULT_DRIVE_DB,
            ceiling: MAXIMIZER_CEILING_DBTP,
            lookahead_ms: MAXIMIZER_LOOKAHEAD_MS,
            release_ms: MAXIMIZER_RELEASE_MS,
            sample_rate: DEFAULT_SAMPLE_RATE,
            delay_lines: Vec::new(),
            delay_cursors: Vec::new(),
            delay_buffer_size: 1,
            detectors: Vec::new(),
            envelope: LookaheadGainEnvelope::default(),
            current_gr: 1.0,
            smoothed_drive_lin: 1.0,
            smoother_initialized: false,
        };
        node.ensure(ACTIVATE_CHANNEL_CAPACITY, 96_000.0);
        node.ensure(ACTIVATE_CHANNEL_CAPACITY, DEFAULT_SAMPLE_RATE);
        node
    }
}

impl TruePeakMaximizerNode {
    /// Minimum gain reduction (linear) applied over the last processed block, for metering.
    #[must_use]
    pub const fn current_gain_reduction(&self) -> f32 {
        self.current_gr
    }

    /// Resets all DSP state (delay lines, envelope, detector history) without changing
    /// parameter values.
    pub fn reset(&mut self) {
        self.delay_lines.fill(0.0);
        self.delay_cursors.fill(0);
        self.current_gr = 1.0;
        self.smoother_initialized = false;
        for detector in &mut self.detectors {
            detector.reset();
        }
        self.envelope.reset();
    }

    /// Prepares state for `sample_rate` and up to `ACTIVATE_CHANNEL_CAPACITY` channels.
    pub fn activate(&mut self, sample_rate: f32, _max_frames: usize) {
        self.ensure(ACTIVATE_CHANNEL_CAPACITY, sample_rate);
    }

    /// Grows the per-channel state to fit `channels` at `sample_rate`.
    ///
    /// Never shrinks, so steady-state processing performs no allocations. Resets the
    /// envelope when the channel count, sample rate or delay length changes.
    fn ensure(&mut self, channels: usize, sample_rate: f32) {
        self.sample_rate = sample_rate;
        let lookahead_samples = self.lookahead_samples();
        let required_delay = (lookahead_samples + 1).next_power_of_two();

        if self.delay_cursors.len() < channels {
            self.delay_cursors.resize(channels, 0);
            self.detectors.resize(channels, TruePeakInterpolator::new());
        }
        if self.delay_buffer_size != required_delay
            || self.delay_lines.len() < self.delay_cursors.len() * required_delay
        {
            self.delay_buffer_size = required_delay;
            self.delay_lines.clear();
            self.delay_lines
                .resize(self.delay_cursors.len() * required_delay, 0.0);
            self.delay_cursors.fill(0);
        }
        self.envelope = LookaheadGainEnvelope::new(
            Self::attack_ramp_samples(lookahead_samples),
            lookahead_samples + 1,
            self.release_coeff(),
        );
        for detector in &mut self.detectors {
            detector.reset();
        }
    }

    /// Attack ramp length that still protects the full reconstruction window of a peak.
    ///
    /// A peak between samples `s` and `s + 1` is detected [`TRUE_PEAK_LATENCY_SAMPLES`]
    /// pushes later and depends on the [`TRUE_PEAK_TAPS`] output samples around it, so the
    /// ramp must complete `TRUE_PEAK_TAPS` samples before the peak sample is emitted.
    const fn attack_ramp_samples(lookahead_samples: usize) -> usize {
        lookahead_samples + 1 - TRUE_PEAK_TAPS
    }

    /// Per-sample release coefficient at the current sample rate.
    fn release_coeff(&self) -> f32 {
        crate::fast_math::fast_exp(-1.0 / (self.sample_rate * self.release_ms.max(0.1) * 0.001))
            .clamp(0.0, 1.0)
    }

    /// Look-ahead delay length in samples at the current sample rate.
    fn lookahead_samples(&self) -> usize {
        ((self.lookahead_ms * 0.001 * self.sample_rate).fast_round() as usize)
            .max(MIN_LOOKAHEAD_SAMPLES)
    }

    /// Look-ahead latency this node contributes, in samples.
    #[must_use]
    pub fn latency_samples(&self) -> u32 {
        self.lookahead_samples() as u32
    }

    /// Pushes the driven frame into the detectors and returns its stereo-linked true peak.
    fn detect_frame_peak(&mut self, frame: &[f32], drive_lin: f32) -> f32 {
        frame
            .iter()
            .zip(&mut self.detectors)
            .map(|(&sample, detector)| detector.push(sanitize(sample * drive_lin)))
            .fold(0.0, f32::max)
    }

    /// Writes `driven` into channel `channel`'s delay line and returns the delayed sample.
    fn delay(&mut self, channel: usize, driven: f32, lookahead_samples: usize) -> f32 {
        let mask = self.delay_buffer_size - 1;
        let cursor = self.delay_cursors[channel];
        let base = channel * self.delay_buffer_size;
        let delayed =
            self.delay_lines[base + ((cursor + self.delay_buffer_size - lookahead_samples) & mask)];
        self.delay_lines[base + cursor] = driven;
        self.delay_cursors[channel] = (cursor + 1) & mask;
        delayed
    }

    /// Processes an interleaved, native-rate audio buffer in place.
    ///
    /// `raw` is `frames * channels` interleaved samples. Applies the static drive, detects
    /// 4× inter-sample peaks, and applies a stereo-linked, look-ahead-delayed gain so the
    /// output stays under [`Self::ceiling`] dBTP. Emits only native-rate samples.
    pub fn process_in_place(
        &mut self,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        let _denormal_guard = crate::dsp::denormal::ScopedFlushDenormal::new();
        if channels == 0 || frames == 0 || sample_rate <= 0.0 {
            return;
        }
        if self.delay_cursors.len() < channels
            || (self.sample_rate - sample_rate).abs() > f32::EPSILON
        {
            self.ensure(channels, sample_rate);
        }

        // Exact conversions: evaluated once per block, and the ceiling / static drive must not
        // inherit the fast approximation's ~0.01 dB error.
        let target_drive_lin = positive_or_unity(exact_db_to_linear(self.drive));
        if !self.smoother_initialized {
            self.smoothed_drive_lin = target_drive_lin;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 0.025_f32;
        let ceiling_lin = positive_or_unity(exact_db_to_linear(self.ceiling));
        self.envelope.set_release_coeff(self.release_coeff());
        let lookahead_samples = self.lookahead_samples();

        self.current_gr = 1.0;
        for frame in raw.chunks_exact_mut(channels).take(frames) {
            if (target_drive_lin - self.smoothed_drive_lin).abs() <= 1e-6 {
                self.smoothed_drive_lin = target_drive_lin;
            } else {
                self.smoothed_drive_lin +=
                    smooth_alpha * (target_drive_lin - self.smoothed_drive_lin);
            }
            let drive_lin = self.smoothed_drive_lin;
            let peak = self.detect_frame_peak(frame, drive_lin);
            let required_gain = if peak > MIN_DETECTABLE_PEAK {
                (ceiling_lin / peak).min(1.0)
            } else {
                1.0
            };
            let gain = self.envelope.process(required_gain);
            self.current_gr = self.current_gr.min(gain);
            for (channel, sample) in frame.iter_mut().enumerate() {
                let driven = sanitize(*sample * drive_lin);
                *sample = sanitize(self.delay(channel, driven, lookahead_samples) * gain);
            }
        }
    }

    /// Deepest gain reduction of the last processed block in dB (`<= 0`), floored at
    /// [`MAXIMIZER_GAIN_REDUCTION_FLOOR_DB`].
    #[must_use]
    pub fn current_gain_reduction_db(&self) -> f32 {
        linear_to_db_floored(self.current_gr, MAXIMIZER_GAIN_REDUCTION_FLOOR_DB).min(0.0)
    }

    /// Graph-module entry point: limits `in` onto `out` through [`Self::process_in_place`]
    /// and publishes `gain_reduction_db`.
    pub fn process(
        &mut self,
        inputs: TruePeakMaximizerNodeInputs,
        outputs: &mut TruePeakMaximizerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        self.drive = inputs.drive.base();
        self.ceiling = inputs.ceiling.base();
        let mut buf = if let Some(b) = inputs.r#in {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, ctx.channels.max(1))
        };
        buf.bake_gain();
        let channels = buf.channels();
        self.process_in_place(buf.as_raw_mut(), channels, frames, ctx.sample_rate as f32);
        outputs.set_out(buf, pool);
        let gain_reduction_db =
            constant_control_buffer(pool, frames, self.current_gain_reduction_db());
        outputs.set_gain_reduction_db(gain_reduction_db, pool);
    }

    /// Graph reset: clears all DSP state.
    pub fn reset_impl(&mut self) {
        self.reset();
    }

    /// Graph activation: prepares state for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        self.activate(sample_rate as f32, max_frames);
    }

    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        self.latency_samples()
    }
}

/// Replaces NaN/Inf with silence so a corrupt sample can never poison the detectors.
#[inline]
const fn sanitize(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// Exact decibel to linear amplitude conversion.
fn exact_db_to_linear(db: f32) -> f32 {
    libm::powf(10.0, db / 20.0)
}

/// Returns `value` if it is a finite positive gain, otherwise unity.
fn positive_or_unity(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    /// Linear amplitude of a `dBFS`/`dBTP` value.
    fn db_to_lin(db: f32) -> f32 {
        crate::fast_math::db_to_linear(db)
    }

    /// Accurate 4× true peak of an interleaved buffer (the meters' estimator).
    fn measure_true_peak(raw: &[f32], channels: usize, frames: usize) -> f32 {
        let mut peak = 0.0f32;
        for ch in 0..channels {
            let mut interpolator = TruePeakInterpolator::new();
            for i in 0..frames {
                peak = peak.max(interpolator.push(raw[i * channels + ch]));
            }
            for _ in 0..TRUE_PEAK_LATENCY_SAMPLES {
                peak = peak.max(interpolator.push(0.0));
            }
        }
        peak
    }

    /// Hot, bright noise (hats/cymbals) is where cubic and short-sinc detectors under-read
    /// inter-sample peaks. With the shared accurate estimator the delivered true peak must
    /// sit at the internal ceiling, and the gain envelope must never step audibly.
    #[test]
    fn maximizer_holds_ceiling_on_hot_bright_noise() {
        use fast_rands::{Rand, StdRand};
        const SAMPLE_RATE: f32 = 44_100.0;
        const FRAMES: usize = 256;
        const CHANNELS: usize = 2;
        const BLOCKS: usize = 400;
        const SETTLE_BLOCKS: usize = 4;
        const INPUT_GAIN: f32 = 1.6;
        const CEILING_TOLERANCE_DB: f32 = 0.05;
        const MAX_GAIN_STEP_PER_SAMPLE: f32 = 0.01;

        let mut node = TruePeakMaximizerNode::default();
        let mut rng = StdRand::with_seed(0x5EED);
        let mut previous = [0.0f32; CHANNELS];
        let mut output = Vec::with_capacity(FRAMES * CHANNELS * BLOCKS);
        let mut worst_gain_step = 0.0f32;
        let mut previous_gain = 1.0f32;
        for _ in 0..BLOCKS {
            let mut buf = vec![0.0f32; FRAMES * CHANNELS];
            for frame in buf.as_chunks_mut::<CHANNELS>().0 {
                for (sample, last) in frame.iter_mut().zip(&mut previous) {
                    let white = (rng.next_float() * 2.0 - 1.0) as f32;
                    // First-difference emphasis pushes energy towards Nyquist.
                    *sample = INPUT_GAIN * 0.5 * (white - *last);
                    *last = white;
                }
            }
            node.process_in_place(&mut buf, CHANNELS, FRAMES, SAMPLE_RATE);
            let gain = node.current_gain_reduction();
            worst_gain_step = worst_gain_step.max((gain - previous_gain).abs() / FRAMES as f32);
            previous_gain = gain;
            output.extend_from_slice(&buf);
        }
        let settled = &output[SETTLE_BLOCKS * FRAMES * CHANNELS..];
        let peak = measure_true_peak(settled, CHANNELS, settled.len() / CHANNELS);
        let peak_dbtp = 20.0 * libm::log10f(peak.max(1e-9));
        assert!(
            peak_dbtp <= MAXIMIZER_CEILING_DBTP + CEILING_TOLERANCE_DB,
            "delivered true peak {peak_dbtp:.3} dBTP exceeds ceiling {MAXIMIZER_CEILING_DBTP}"
        );
        assert!(
            worst_gain_step < MAX_GAIN_STEP_PER_SAMPLE,
            "gain moved {worst_gain_step} per sample"
        );
    }

    /// A hot sine well above the ceiling must be pulled under the true-peak ceiling
    /// (with the internal safety margin) once the gain reduction has engaged.
    #[test]
    fn maximizer_enforces_true_peak_ceiling() {
        let sr = 48_000.0;
        let frames = 512;
        let channels = 2;
        let mut node = TruePeakMaximizerNode {
            drive: 6.0,
            ..Default::default()
        };

        // Drive several blocks of a loud 997 Hz tone (a classic inter-sample stressor).
        let ceiling_lin = db_to_lin(node.ceiling);
        let mut last = vec![0.0f32; frames * channels];
        for block in 0..20 {
            let mut buf = vec![0.0f32; frames * channels];
            for i in 0..frames {
                let t = (block * frames + i) as f32 / sr;
                let s = 0.9 * (core::f32::consts::TAU * 997.0 * t).sin();
                buf[i * channels] = s;
                buf[i * channels + 1] = s;
            }
            node.process_in_place(&mut buf, channels, frames, sr);
            last = buf;
        }

        let tp = measure_true_peak(&last, channels, frames);
        // Allow a small tolerance above the internal ceiling for smoothing transients,
        // but it MUST be safely under the -1.0 dBTP acceptance target.
        let target = db_to_lin(-1.0);
        assert!(
            tp <= target,
            "true peak {} (={} dBTP) exceeds -1.0 dBTP target",
            tp,
            20.0 * tp.max(1e-9).log10()
        );
        assert!(
            tp <= ceiling_lin * 1.10,
            "true peak {tp} should sit near the internal ceiling {ceiling_lin}"
        );
    }

    /// A loud burst that abruptly stops must STILL be held under the ceiling as it is
    /// emitted. The burst sample travels through the look-ahead delay and is output when the
    /// live input is already silent; without the peak-hold, the envelope would have released
    /// (~0.4 dB over 5 ms of a 100 ms release) and let the delayed peak overshoot. This is
    /// the exact defect that leaked inter-sample peaks to the acceptance analyzer on real
    /// corpus renders, so the check uses the analyzer's own sinc estimate via
    /// [`measure_true_peak`].
    #[test]
    fn maximizer_holds_peak_across_lookahead_on_transient() {
        let sr = 48_000.0;
        let frames = 512;
        let channels = 2;
        let mut node = TruePeakMaximizerNode {
            drive: 6.0,
            ..Default::default()
        };

        // Prime the envelope with a loud tone so a reduction is engaged.
        for block in 0..8 {
            let mut buf = vec![0.0f32; frames * channels];
            for i in 0..frames {
                let t = (block * frames + i) as f32 / sr;
                let s = 0.95 * (core::f32::consts::TAU * 997.0 * t).sin();
                buf[i * channels] = s;
                buf[i * channels + 1] = s;
            }
            node.process_in_place(&mut buf, channels, frames, sr);
        }

        let target = db_to_lin(-1.0);
        // Now feed a block that is loud for only the first few samples, then silent. The loud
        // samples are emitted a look-ahead later, into the silent tail. Check the true peak
        // of every emitted block through the decay.
        for block in 0..6 {
            let mut buf = vec![0.0f32; frames * channels];
            if block == 0 {
                for i in 0..32 {
                    let s = 0.98 * (core::f32::consts::TAU * 997.0 * i as f32 / sr).sin();
                    buf[i * channels] = s;
                    buf[i * channels + 1] = s;
                }
            }
            node.process_in_place(&mut buf, channels, frames, sr);
            let tp = measure_true_peak(&buf, channels, frames);
            assert!(
                tp <= target,
                "transient block {block}: true peak {tp} (={} dBTP) exceeds -1.0 dBTP target",
                20.0 * tp.max(1e-9).log10()
            );
        }
    }

    /// With unity drive and a signal already under the ceiling, the maximizer must be
    /// (near) transparent: no gain reduction and output tracks the delayed input.
    #[test]
    fn maximizer_transparent_below_ceiling() {
        let sr = 48_000.0;
        let frames = 256;
        let channels = 2;
        let mut node = TruePeakMaximizerNode {
            drive: 0.0, // unity
            ..Default::default()
        };

        for _ in 0..10 {
            let mut buf = vec![0.0f32; frames * channels];
            for i in 0..frames {
                let s = 0.1 * (core::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
                buf[i * channels] = s;
                buf[i * channels + 1] = s;
            }
            node.process_in_place(&mut buf, channels, frames, sr);
        }
        // A quiet signal never trips the ceiling, so no reduction should be applied.
        assert!(
            node.current_gain_reduction() > 0.999,
            "quiet signal must not be attenuated, gr={}",
            node.current_gain_reduction()
        );
    }

    /// A higher static drive must produce a louder (or equal) output RMS — the maximizer
    /// genuinely raises loudness rather than normalizing it away (deterministic makeup).
    #[test]
    fn maximizer_drive_increases_loudness() {
        let sr = 48_000.0;
        let frames = 512;
        let channels = 1;

        let rms_for_drive = |drive: f32| -> f64 {
            let mut node = TruePeakMaximizerNode {
                drive,
                ..Default::default()
            };
            let mut sum_sq = 0.0f64;
            let mut count = 0u64;
            for block in 0..30 {
                let mut buf = vec![0.0f32; frames * channels];
                for (i, sample) in buf.iter_mut().enumerate().take(frames) {
                    let t = (block * frames + i) as f32 / sr;
                    *sample = 0.2 * (core::f32::consts::TAU * 440.0 * t).sin();
                }
                node.process_in_place(&mut buf, channels, frames, sr);
                // Skip the first blocks so the envelope/gain smoothers have settled.
                if block >= 20 {
                    for &s in &buf {
                        sum_sq += f64::from(s) * f64::from(s);
                        count += 1;
                    }
                }
            }
            (sum_sq / count as f64).sqrt()
        };

        let quiet = rms_for_drive(0.0);
        let loud = rms_for_drive(9.0);
        assert!(
            loud > quiet,
            "higher drive must raise loudness: drive9={loud} vs drive0={quiet}"
        );
    }

    /// Determinism: identical input across two fresh nodes yields byte-identical output.
    #[test]
    fn maximizer_is_deterministic() {
        let sr = 48_000.0;
        let frames = 300;
        let channels = 2;

        let render = || -> Vec<f32> {
            let mut node = TruePeakMaximizerNode::default();
            let mut all = Vec::new();
            for block in 0..8 {
                let mut buf = vec![0.0f32; frames * channels];
                for i in 0..frames {
                    let t = (block * frames + i) as f32 / sr;
                    let s = 0.8 * (core::f32::consts::TAU * 660.0 * t).sin();
                    buf[i * channels] = s;
                    buf[i * channels + 1] = 0.7 * s;
                }
                node.process_in_place(&mut buf, channels, frames, sr);
                all.extend_from_slice(&buf);
            }
            all
        };

        assert_eq!(render(), render(), "maximizer output must be deterministic");
    }

    /// Non-finite inputs must never leak NaN/Inf downstream.
    #[test]
    fn maximizer_sanitizes_non_finite() {
        let sr = 48_000.0;
        let frames = 128;
        let channels = 2;
        let mut node = TruePeakMaximizerNode::default();
        let mut buf = vec![0.0f32; frames * channels];
        buf[10] = f32::NAN;
        buf[11] = f32::INFINITY;
        buf[20] = 2.0;
        node.process_in_place(&mut buf, channels, frames, sr);
        assert!(
            buf.iter().all(|s| s.is_finite()),
            "output must contain no NaN/Inf"
        );
    }

    mod graph {
        use super::*;
        use crate::{
            GraphNode,
            buffer_pool::{TEST_MUTEX, set_allow_pool_expansion},
            modules::metering::control_test_support::{
                STEREO, control_samples, dbfs_amplitude, output_names, render_sine,
            },
        };

        /// Long enough for the look-ahead envelope to settle on a steady sine.
        const RENDER_SECONDS: f32 = 0.5;
        /// Allowed shortfall of the reported reduction against the ideal ceiling distance.
        const GAIN_REDUCTION_TOLERANCE_DB: f32 = 0.1;
        /// Largest reading still treated as "no limiting" (fast dB conversion error).
        const UNITY_TOLERANCE_DB: f32 = 0.01;

        /// Renders a stereo sine at `input_dbfs` and returns the `gain_reduction_db` samples
        /// of the last block, plus the node for cross-checking.
        fn render_gain_reduction(input_dbfs: f32) -> (Vec<f32>, TruePeakMaximizerNode) {
            let _guard = TEST_MUTEX.lock();
            set_allow_pool_expansion(true);
            let mut node = TruePeakMaximizerNode::default();
            let mut pool = AudioBufferPool::new();
            let outputs = render_sine(
                &mut node,
                RENDER_SECONDS,
                STEREO,
                dbfs_amplitude(input_dbfs),
                &mut pool,
            );
            let reduction =
                control_samples(&outputs, TruePeakMaximizerNode::OUTPUT_GAIN_REDUCTION_DB);
            outputs.return_to_pool(&mut pool);
            (reduction, node)
        }

        #[test]
        fn keeps_audio_passthrough_as_first_output() {
            let node = TruePeakMaximizerNode::default();
            assert_eq!(output_names(&node), ["out", "gain_reduction_db"]);
            assert_eq!(TruePeakMaximizerNode::OUTPUT_OUT, 0);
        }

        #[test]
        fn parameter_defaults_match_the_engine_constants() {
            let node = TruePeakMaximizerNode::default();
            let default_of = |name: &str| {
                node.parameters()
                    .into_iter()
                    .find(|parameter| parameter.name == name)
                    .unwrap_or_else(|| panic!("missing parameter {name}"))
                    .default
            };
            assert_eq!(default_of("drive"), MAXIMIZER_DEFAULT_DRIVE_DB);
            assert_eq!(default_of("ceiling"), MAXIMIZER_CEILING_DBTP);
        }

        #[test]
        fn gain_reduction_db_output_reports_the_limiting_depth_on_a_full_scale_sine() {
            const FULL_SCALE_DBFS: f32 = 0.0;
            let (reduction, node) = render_gain_reduction(FULL_SCALE_DBFS);
            let reported = node.current_gain_reduction_db();
            assert!(reduction.iter().all(|&db| db == reported));
            let ideal = MAXIMIZER_CEILING_DBTP - FULL_SCALE_DBFS;
            assert!(
                reported <= ideal + GAIN_REDUCTION_TOLERANCE_DB,
                "a 0 dBFS sine must be pulled down to the {MAXIMIZER_CEILING_DBTP} dBTP \
                 ceiling, reported {reported} dB"
            );
        }

        #[test]
        fn gain_reduction_db_output_stays_at_unity_below_the_ceiling() {
            const QUIET_DBFS: f32 = -20.0;
            let (reduction, _) = render_gain_reduction(QUIET_DBFS);
            assert!(
                reduction
                    .iter()
                    .all(|&db| db <= 0.0 && db > -UNITY_TOLERANCE_DB),
                "a signal under the ceiling must report about 0 dB and never a positive gain"
            );
        }
    }
}
