use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::{
        FastMathExt, ext::MissingFloatExt, fast_sin_cos_norm, fast_sin_norm, semitone_ratio,
    },
    graph::ProcessContext,
};

pub const BUFFER_SIZE: usize = 262_144; // 2^18 samples (~5.94s at 44.1 kHz)
pub const BUFFER_MASK: usize = BUFFER_SIZE - 1;
pub const MAX_TAPS: usize = 8;
/// Peak summed amplitude of the two sine-windowed heads of a pitch-shifted tap
/// (`sin(πp) + cos(πp) ≤ √2`), used to bound the feedback loop gain.
const PITCH_TAP_WINDOW_PEAK: f32 = core::f32::consts::SQRT_2;

/// Replaces non-finite samples (`NaN`, `Inf`) with silence before they enter the loop.
#[inline]
const fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// Configuration and state for a single delay tap.
#[derive(Debug, Clone, Copy)]
pub struct DelayTap {
    pub time_ratio: f32,
    pub gain: f32,
    pub pan: f32,
    pub pitch_semitones: f32,
    pub reverse: bool,
    pub pitch_phase: f32,
    pub reverse_phase: f32,
}

impl Default for DelayTap {
    fn default() -> Self {
        Self {
            time_ratio: 1.0,
            gain: 1.0,
            pan: 0.0,
            pitch_semitones: 0.0,
            reverse: false,
            pitch_phase: 0.0,
            reverse_phase: 0.0,
        }
    }
}

/// Multi-Tap Tap-Dance Delay with per-tap pitch shifting, reverse playback,
/// rhythmic macro patterns, and stereo spread.
#[derive(Debug)]
#[audio_node]
#[node(name = "MultiTapDelay", doc = "docs/modules/multitap_delay.md", effect)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    time(
        Audio,
        Control,
        default = 500.0,
        min = 1.0,
        max = 2000.0,
        unit = "ms",
        doc = "Base delay time in milliseconds"
    ),
    feedback(
        Audio,
        Control,
        default = 0.3,
        min = 0.0,
        max = 0.99,
        doc = "Feedback amount of the summed taps (loop gain is normalised to at most this value)"
    ),
    mix(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Dry / Wet mix balance"
    ),
    damping(
        Audio,
        Control,
        default = 0.2,
        min = 0.0,
        max = 1.0,
        doc = "High frequency feedback damping"
    ),
    spread(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Stereo tap pan spread"
    ),
    pattern(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 7.0,
        doc = "Tap rhythmic pattern macro preset (0: Straight, 1: Dotted, 2: Triplet, 3: `GoldenRatio`, 4: Fibonacci, 5: Exponential, 6: `PingPong`, 7: Custom)"
    )
)]
#[outputs(out(Audio, required, doc = "Multi-Tap stereo delayed output"))]
pub struct MultiTapDelayNode {
    pub delay_buffer_l: Vec<f32>,
    pub delay_buffer_r: Vec<f32>,
    pub write_pos: usize,
    pub feedback_l: f32,
    pub feedback_r: f32,
    pub damping_state_l: f32,
    pub damping_state_r: f32,
    pub taps: [DelayTap; MAX_TAPS],
    pub active_taps: usize,
    pub last_pattern: usize,
    pub sample_rate: f32,
    pub smoothed_time_ms: f32,
    pub smoothed_fb: f32,
    pub smoothed_mix: f32,
    pub smoothed_damping: f32,
    pub smoothed_spread: f32,
    pub smoother_initialized: bool,
}

impl Default for MultiTapDelayNode {
    fn default() -> Self {
        let mut node = Self {
            time: 500.0,
            feedback: 0.3,
            mix: 0.5,
            damping: 0.2,
            spread: 0.5,
            pattern: 0.0,
            delay_buffer_l: vec![0.0; BUFFER_SIZE],
            delay_buffer_r: vec![0.0; BUFFER_SIZE],
            write_pos: 0,
            feedback_l: 0.0,
            feedback_r: 0.0,
            damping_state_l: 0.0,
            damping_state_r: 0.0,
            taps: [DelayTap::default(); MAX_TAPS],
            active_taps: 8,
            last_pattern: 999,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            smoothed_time_ms: 500.0,
            smoothed_fb: 0.3,
            smoothed_mix: 0.5,
            smoothed_damping: 0.2,
            smoothed_spread: 0.5,
            smoother_initialized: false,
        };
        node.apply_pattern(0);
        node
    }
}

impl MultiTapDelayNode {
    pub fn reset_impl(&mut self) {
        self.delay_buffer_l.fill(0.0);
        self.delay_buffer_r.fill(0.0);
        self.write_pos = 0;
        self.feedback_l = 0.0;
        self.feedback_r = 0.0;
        self.damping_state_l = 0.0;
        self.damping_state_r = 0.0;
        for tap in &mut self.taps {
            tap.pitch_phase = 0.0;
            tap.reverse_phase = 0.0;
        }
        self.smoother_initialized = false;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.mix <= 0.0 {
            return 0;
        }
        let max_ratio = self
            .taps
            .iter()
            .take(self.active_taps.min(MAX_TAPS))
            .fold(1.0_f32, |acc, t| acc.max(t.time_ratio));
        let base_delay =
            ((self.time.clamp(1.0, 2000.0) * 0.001 * max_ratio * self.sample_rate.max(1.0))
                .fast_round() as u32)
                .max(1);
        let fb = self.feedback.clamp(0.0, 0.99);
        if fb <= 0.001 {
            return base_delay;
        }
        let mut gain = 1.0_f32;
        let mut reps = 1_u32;
        while gain > 0.001 && reps < 10_000 {
            gain *= fb;
            reps += 1;
        }
        base_delay.saturating_mul(reps)
    }

    pub const fn set_tap(
        &mut self,
        tap_idx: usize,
        time_ratio: f32,
        gain: f32,
        pan: f32,
        pitch_semitones: f32,
        reverse: bool,
    ) {
        if tap_idx < MAX_TAPS {
            self.taps[tap_idx] = DelayTap {
                time_ratio,
                gain,
                pan,
                pitch_semitones,
                reverse,
                pitch_phase: 0.0,
                reverse_phase: 0.0,
            };
        }
    }

    pub fn apply_pattern(&mut self, pattern_idx: usize) {
        self.last_pattern = pattern_idx;
        match pattern_idx {
            0 => {
                // Straight 8ths (1/8 .. 8/8) with alternating stereo panning
                let ratios = [0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0];
                let pans = [-0.8, 0.8, -0.5, 0.5, -0.3, 0.3, -0.7, 0.7];
                let gains = [0.95, 0.88, 0.82, 0.75, 0.68, 0.60, 0.52, 0.45];
                for i in 0..MAX_TAPS {
                    self.taps[i].time_ratio = ratios[i];
                    self.taps[i].pan = pans[i];
                    self.taps[i].gain = gains[i];
                    self.taps[i].pitch_semitones = 0.0;
                    self.taps[i].reverse = false;
                }
            }
            1 => {
                // Dotted Rhythms (3/16, 6/16, 9/16, 12/16, etc.)
                let ratios = [0.1875, 0.375, 0.5625, 0.75, 0.9375, 1.125, 1.3125, 1.5];
                let pans = [-0.6, 0.6, -0.8, 0.8, -0.4, 0.4, -0.9, 0.9];
                for i in 0..MAX_TAPS {
                    self.taps[i].time_ratio = ratios[i];
                    self.taps[i].pan = pans[i];
                    self.taps[i].gain = 0.9 * (1.0 - i as f32 * 0.07);
                    self.taps[i].pitch_semitones = 0.0;
                    self.taps[i].reverse = false;
                }
            }
            2 => {
                // Triplet Subdivisions (1/6, 2/6, 3/6, 4/6, etc.)
                for (i, tap) in self.taps.iter_mut().enumerate().take(MAX_TAPS) {
                    tap.time_ratio = (i + 1) as f32 / 6.0;
                    tap.pan = if i % 2 == 0 { -0.75 } else { 0.75 };
                    tap.gain = 0.9 * (1.0 - i as f32 * 0.08);
                    tap.pitch_semitones = 0.0;
                    tap.reverse = false;
                }
            }
            3 => {
                // Golden Ratio (Fibonacci golden fraction ~0.618)
                let mut r = 0.2;
                for (i, tap) in self.taps.iter_mut().enumerate().take(MAX_TAPS) {
                    tap.time_ratio = r;
                    tap.pan = MissingFloatExt::sin(i as f32 * 1.618).clamp(-1.0, 1.0);
                    tap.gain = 0.85 * (1.0 - i as f32 * 0.06);
                    tap.pitch_semitones = 0.0;
                    tap.reverse = false;
                    r += 0.618 * 0.25;
                }
            }
            4 => {
                // Fibonacci sequence spacing
                let fibs = [1.0, 2.0, 3.0, 5.0, 8.0, 13.0, 21.0, 34.0];
                let max_fib = 34.0;
                for (i, &fib) in fibs.iter().enumerate().take(MAX_TAPS) {
                    self.taps[i].time_ratio = fib / max_fib;
                    self.taps[i].pan = if i % 2 == 0 { -0.7 } else { 0.7 };
                    self.taps[i].gain = 0.9 * (1.0 - i as f32 * 0.08);
                    self.taps[i].pitch_semitones = 0.0;
                    self.taps[i].reverse = false;
                }
            }
            5 => {
                // Exponential acceleration
                for (i, tap) in self.taps.iter_mut().enumerate().take(MAX_TAPS) {
                    let norm = (i + 1) as f32 / MAX_TAPS as f32;
                    tap.time_ratio = norm * norm;
                    tap.pan = (norm * 2.0 - 1.0).clamp(-1.0, 1.0);
                    tap.gain = 0.88 * (1.0 - i as f32 * 0.07);
                    tap.pitch_semitones = 0.0;
                    tap.reverse = false;
                }
            }
            6 => {
                // Ping-Pong Cascade
                for (i, tap) in self.taps.iter_mut().enumerate().take(MAX_TAPS) {
                    tap.time_ratio = (i + 1) as f32 * 0.125;
                    tap.pan = if i % 2 == 0 { -1.0 } else { 1.0 };
                    tap.gain = 0.95 * (1.0 - i as f32 * 0.09);
                    tap.pitch_semitones = 0.0;
                    tap.reverse = false;
                }
            }
            _ => {}
        }
    }

    #[inline]
    fn read_interpolated(buffer: &[f32], delay_samples: f32, write_pos: usize) -> f32 {
        let read_pos = write_pos as f32 - delay_samples;
        let read_idx = read_pos.fast_floor() as isize;
        let frac = read_pos - read_idx as f32;

        let idx0 =
            ((read_idx % BUFFER_SIZE as isize + BUFFER_SIZE as isize) as usize) & BUFFER_MASK;
        let idx1 = (idx0 + 1) & BUFFER_MASK;

        buffer[idx0] * (1.0 - frac) + buffer[idx1] * frac
    }

    #[inline]
    fn compute_hoisted_taps(
        taps: &[DelayTap; MAX_TAPS],
        active_taps: usize,
        spread_val: f32,
        grain_window_samples: f32,
    ) -> ([HoistedTap; MAX_TAPS], f32, f32) {
        const PITCH_ACTIVE_SEMITONES: f32 = 0.05;
        const PAN_NORM_TURN_SCALE: f32 = 0.125;

        let mut hoisted = [HoistedTap::default(); MAX_TAPS];
        let mut bound_l = 0.0_f32;
        let mut bound_r = 0.0_f32;
        for tap_idx in 0..active_taps.min(MAX_TAPS) {
            let tap = &taps[tap_idx];
            let panned_val = tap.pan * spread_val;
            let (pan_r, pan_l) = fast_sin_cos_norm((panned_val + 1.0) * PAN_NORM_TURN_SCALE);
            let gain_l = tap.gain * pan_l;
            let gain_r = tap.gain * pan_r;
            let pitch_active = tap.pitch_semitones.abs() > PITCH_ACTIVE_SEMITONES;
            let pitch_inc = if pitch_active {
                (1.0 - semitone_ratio(tap.pitch_semitones)) / grain_window_samples
            } else {
                0.0
            };
            let window_peak = if pitch_active {
                PITCH_TAP_WINDOW_PEAK
            } else {
                1.0
            };
            bound_l += gain_l.abs() * window_peak;
            bound_r += gain_r.abs() * window_peak;
            hoisted[tap_idx] = HoistedTap {
                gain_l,
                gain_r,
                pitch_inc,
                pitch_active,
            };
        }
        (hoisted, 1.0 / bound_l.max(1.0), 1.0 / bound_r.max(1.0))
    }

    #[inline]
    fn read_tap_stereo(
        delay_buffer_l: &[f32],
        delay_buffer_r: &[f32],
        write_pos: usize,
        tap: &mut DelayTap,
        tap_delay: f32,
        hoisted: HoistedTap,
        timing: TapWindowTiming,
    ) -> (f32, f32) {
        const HALF_CYCLE_NORM: f32 = 0.5;
        if hoisted.pitch_active {
            let next_p = tap.pitch_phase + hoisted.pitch_inc;
            tap.pitch_phase = next_p - next_p.fast_floor();
            let p1 = tap.pitch_phase;
            let p2_raw = p1 + HALF_CYCLE_NORM;
            let p2 = p2_raw - p2_raw.fast_floor();

            let d1 = tap_delay + p1 * timing.grain_samples;
            let d2 = tap_delay + p2 * timing.grain_samples;
            let w1 = fast_sin_norm(p1 * HALF_CYCLE_NORM);
            let w2 = fast_sin_norm(p2 * HALF_CYCLE_NORM);

            let r1_l = Self::read_interpolated(delay_buffer_l, d1, write_pos);
            let r1_r = Self::read_interpolated(delay_buffer_r, d1, write_pos);
            let r2_l = Self::read_interpolated(delay_buffer_l, d2, write_pos);
            let r2_r = Self::read_interpolated(delay_buffer_r, d2, write_pos);
            (r1_l * w1 + r2_l * w2, r1_r * w1 + r2_r * w2)
        } else if tap.reverse {
            tap.reverse_phase += timing.rev_phase_inc;
            if tap.reverse_phase >= 1.0 {
                tap.reverse_phase -= 1.0;
            }
            let d_rev = tap_delay + tap.reverse_phase * timing.rev_samples;
            let w_rev = fast_sin_norm(tap.reverse_phase * HALF_CYCLE_NORM);
            let r_l = Self::read_interpolated(delay_buffer_l, d_rev, write_pos) * w_rev;
            let r_r = Self::read_interpolated(delay_buffer_r, d_rev, write_pos) * w_rev;
            (r_l, r_r)
        } else {
            let r_l = Self::read_interpolated(delay_buffer_l, tap_delay, write_pos);
            let r_r = Self::read_interpolated(delay_buffer_r, tap_delay, write_pos);
            (r_l, r_r)
        }
    }

    #[inline]
    fn sync_block_targets(
        &mut self,
        inputs: &MultiTapDelayNodeInputs,
    ) -> (f32, f32, f32, f32, f32) {
        let target_time_ms = inputs.time.base().clamp(1.0, 2000.0);
        let target_fb = inputs.feedback.base().clamp(0.0, 0.99);
        let target_mix = inputs.mix.base().clamp(0.0, 1.0);
        let target_damping = inputs.damping.base().clamp(0.0, 1.0);
        let target_spread = inputs.spread.base().clamp(0.0, 1.0);
        let pattern_val = inputs.pattern.base().clamp(0.0, 7.0) as usize;

        if !self.smoother_initialized {
            self.smoothed_time_ms = target_time_ms;
            self.smoothed_fb = target_fb;
            self.smoothed_mix = target_mix;
            self.smoothed_damping = target_damping;
            self.smoothed_spread = target_spread;
            self.smoother_initialized = true;
        }
        if pattern_val != self.last_pattern && pattern_val < 7 {
            self.apply_pattern(pattern_val);
        }
        (
            target_time_ms,
            target_fb,
            target_mix,
            target_damping,
            target_spread,
        )
    }

    #[inline]
    fn read_stereo_input_frame(raw_in: Option<(&[f32], usize)>, i: usize) -> (f32, f32) {
        let Some((r, in_chans)) = raw_in else {
            return (0.0, 0.0);
        };
        let l = r.get(i * in_chans).copied().unwrap_or(0.0);
        let right = if in_chans > 1 {
            r.get(i * in_chans + 1).copied().unwrap_or(l)
        } else {
            l
        };
        (l, right)
    }

    #[inline]
    fn accumulate_taps_frame(
        &mut self,
        active_taps: usize,
        hoisted_taps: &[HoistedTap; MAX_TAPS],
        base_delay_samples: f32,
        timing: TapWindowTiming,
    ) -> (f32, f32) {
        let mut tap_sum_l = 0.0_f32;
        let mut tap_sum_r = 0.0_f32;
        for (tap_idx, &hoisted) in hoisted_taps.iter().enumerate().take(active_taps) {
            let tap = &mut self.taps[tap_idx];
            let tap_delay = (base_delay_samples * tap.time_ratio).clamp(1.0, timing.max_delay);
            let (sig_l, sig_r) = Self::read_tap_stereo(
                &self.delay_buffer_l,
                &self.delay_buffer_r,
                self.write_pos,
                tap,
                tap_delay,
                hoisted,
                timing,
            );
            tap_sum_l += sig_l * hoisted.gain_l;
            tap_sum_r += sig_r * hoisted.gain_r;
        }
        (tap_sum_l, tap_sum_r)
    }

    pub(crate) fn process(
        &mut self,
        inputs: MultiTapDelayNodeInputs,
        outputs: &mut MultiTapDelayNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const MIN_SAMPLE_RATE_HZ: f32 = 1_000.0;
        const SMOOTH_TAU_SEC: f32 = 0.0025;
        const MAX_DELAY_GUARD: usize = 2_048;
        const GRAIN_WINDOW_SEC: f32 = 0.050;
        const MIN_GRAIN_SAMPLES: f32 = 64.0;
        const REV_WINDOW_SEC: f32 = 0.100;
        const MIN_REV_SAMPLES: f32 = 128.0;
        const REV_READ_SLOPE: f32 = 2.0;
        const SPREAD_SLEW_EPSILON: f32 = 1.0e-6;
        const DAMPING_SCALE: f32 = 0.75;
        const MS_TO_SEC: f32 = 0.001;

        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > 0.1 {
            self.sample_rate = ctx_sr;
        }
        let sr = self.sample_rate.max(MIN_SAMPLE_RATE_HZ);
        let smooth_alpha =
            (1.0 - crate::fast_math::fast_exp(-1.0 / (SMOOTH_TAU_SEC * sr))).clamp(0.0, 1.0);
        let (target_time_ms, target_fb, target_mix, target_damping, target_spread) =
            self.sync_block_targets(&inputs);
        let mut in_buf = inputs.r#in;
        let channels = in_buf
            .as_ref()
            .map_or_else(|| context.channels.max(2), |b| b.channels().max(2));

        let grain_samples = (GRAIN_WINDOW_SEC * sr).max(MIN_GRAIN_SAMPLES);
        let rev_samples = (REV_WINDOW_SEC * sr).max(MIN_REV_SAMPLES);
        let timing = TapWindowTiming {
            grain_samples,
            rev_samples,
            rev_phase_inc: REV_READ_SLOPE / rev_samples,
            max_delay: (BUFFER_SIZE - MAX_DELAY_GUARD) as f32,
        };

        let spread_slewing = (target_spread - self.smoothed_spread).abs() > SPREAD_SLEW_EPSILON;
        if !spread_slewing {
            self.smoothed_spread = target_spread;
        }
        let (mut hoisted_taps, mut inv_loop_bound_l, mut inv_loop_bound_r) =
            Self::compute_hoisted_taps(
                &self.taps,
                self.active_taps,
                self.smoothed_spread,
                timing.grain_samples,
            );

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw_out = out_buffer.as_raw_mut();
        if let Some(ref mut b) = in_buf {
            b.bake_gain();
        }
        let raw_in = in_buf.as_ref().map(|b| (b.as_raw(), b.channels()));
        let active_taps = self.active_taps.min(MAX_TAPS);

        for i in 0..frames {
            self.smoothed_time_ms += smooth_alpha * (target_time_ms - self.smoothed_time_ms);
            self.smoothed_fb += smooth_alpha * (target_fb - self.smoothed_fb);
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
            self.smoothed_damping += smooth_alpha * (target_damping - self.smoothed_damping);
            if spread_slewing {
                self.smoothed_spread += smooth_alpha * (target_spread - self.smoothed_spread);
                (hoisted_taps, inv_loop_bound_l, inv_loop_bound_r) = Self::compute_hoisted_taps(
                    &self.taps,
                    active_taps,
                    self.smoothed_spread,
                    timing.grain_samples,
                );
            }

            let base_delay_samples =
                (self.smoothed_time_ms * MS_TO_SEC * sr).clamp(1.0, timing.max_delay);
            let damp_alpha = 1.0 - self.smoothed_damping * DAMPING_SCALE;
            let (in_l, in_r) = Self::read_stereo_input_frame(raw_in, i);

            self.damping_state_l += damp_alpha * (self.feedback_l - self.damping_state_l);
            self.damping_state_r += damp_alpha * (self.feedback_r - self.damping_state_r);
            self.delay_buffer_l[self.write_pos] =
                sanitize_sample(in_l + self.damping_state_l * self.smoothed_fb);
            self.delay_buffer_r[self.write_pos] =
                sanitize_sample(in_r + self.damping_state_r * self.smoothed_fb);

            let (tap_sum_l, tap_sum_r) =
                self.accumulate_taps_frame(active_taps, &hoisted_taps, base_delay_samples, timing);
            self.feedback_l = tap_sum_l * inv_loop_bound_l;
            self.feedback_r = tap_sum_r * inv_loop_bound_r;

            let wet_gain = self.smoothed_mix;
            let dry_gain = 1.0 - wet_gain;
            raw_out[i * channels] = in_l * dry_gain + tap_sum_l * wet_gain;
            if channels > 1 {
                raw_out[i * channels + 1] = in_r * dry_gain + tap_sum_r * wet_gain;
            }
            self.write_pos = (self.write_pos + 1) & BUFFER_MASK;
        }

        if let Some(in_audio) = in_buf {
            pool.return_audio_buffer(in_audio);
        }
        outputs.set_out(out_buffer, pool);
    }
}

#[derive(Clone, Copy, Default)]
struct HoistedTap {
    gain_l: f32,
    gain_r: f32,
    pitch_inc: f32,
    pitch_active: bool,
}

#[derive(Clone, Copy)]
struct TapWindowTiming {
    grain_samples: f32,
    rev_samples: f32,
    rev_phase_inc: f32,
    max_delay: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_multitap_delay_rhythmic_tap_spacing_and_panning() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = MultiTapDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0f32;
        let context = ProcessContext {
            sample_rate: sr as f64,
            channels: 2,
            ..Default::default()
        };

        // Configure 4 taps at [0.25, 0.50, 0.75, 1.0] of base time (400 ms base -> 100ms, 200ms, 300ms, 400ms)
        // with alternating hard left (-1.0) and hard right (+1.0) pans
        node.active_taps = 4;
        node.set_tap(0, 0.25, 1.0, -1.0, 0.0, false); // 100 ms Left
        node.set_tap(1, 0.50, 1.0, 1.0, 0.0, false); // 200 ms Right
        node.set_tap(2, 0.75, 1.0, -1.0, 0.0, false); // 300 ms Left
        node.set_tap(3, 1.00, 1.0, 1.0, 0.0, false); // 400 ms Right

        let block_size = 512;
        let total_blocks = 50; // ~580 ms
        let total_samples = block_size * total_blocks;

        let mut out_left = Vec::with_capacity(total_samples);
        let mut out_right = Vec::with_capacity(total_samples);

        for block_idx in 0..total_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 2);
            let raw = in_buf.as_raw_mut();
            raw[..(block_size * 2)].fill(0.0);
            if block_idx == 0 {
                // Unit impulse at sample 0
                raw[0] = 1.0;
                raw[1] = 1.0;
            }

            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(400.0), // base delay time = 400 ms
                DataValue::Control(0.0),   // feedback = 0.0 (clean single hits)
                DataValue::Control(1.0),   // 100% wet
                DataValue::Control(0.0),   // damping = 0.0
                DataValue::Control(1.0),   // spread = 1.0
                DataValue::Control(7.0),   // pattern = Custom
            ]);

            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("Expected audio output");
            };

            let out_raw = out_buf.as_raw();
            for i in 0..block_size {
                out_left.push(out_raw[i * 2]);
                out_right.push(out_raw[i * 2 + 1]);
            }
        }

        // Expected spike locations in samples:
        // Tap 0 (100 ms): 0.100 * 44100 = 4410 samples (Left)
        // Tap 1 (200 ms): 0.200 * 44100 = 8820 samples (Right)
        // Tap 2 (300 ms): 0.300 * 44100 = 13230 samples (Left)
        // Tap 3 (400 ms): 0.400 * 44100 = 17640 samples (Right)
        let exp_samples: [usize; 4] = [4410, 8820, 13230, 17640];

        for (tap_idx, &exp_pos) in exp_samples.iter().enumerate() {
            let window = (exp_pos.saturating_sub(10))..=(exp_pos + 10).min(total_samples - 1);
            let max_l = window
                .clone()
                .map(|idx| out_left[idx].abs())
                .fold(0.0f32, f32::max);
            let max_r = window
                .map(|idx| out_right[idx].abs())
                .fold(0.0f32, f32::max);

            if tap_idx % 2 == 0 {
                // Left channel dominant
                assert!(
                    max_l > 0.8,
                    "Tap {tap_idx} at ~{exp_pos} should have Left peak > 0.8, got {max_l}"
                );
                assert!(
                    max_r < 0.1,
                    "Tap {tap_idx} at ~{exp_pos} should have Right < 0.1, got {max_r}"
                );
            } else {
                // Right channel dominant
                assert!(
                    max_r > 0.8,
                    "Tap {tap_idx} at ~{exp_pos} should have Right peak > 0.8, got {max_r}"
                );
                assert!(
                    max_l < 0.1,
                    "Tap {tap_idx} at ~{exp_pos} should have Left < 0.1, got {max_l}"
                );
            }
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
