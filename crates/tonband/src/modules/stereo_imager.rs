use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext};

/// Default power-of-two Haas delay buffer length (covers `30 ms` up to `96 kHz` = `2,880` samples).
#[cfg(not(target_os = "none"))]
const DEFAULT_HAAS_DELAY_SAMPLES: usize = 4096;
/// Bare-metal default power-of-two Haas delay buffer length (covers `30 ms` up to `48 kHz`).
#[cfg(target_os = "none")]
const DEFAULT_HAAS_DELAY_SAMPLES: usize = 2048;
/// Maximum host power-of-two Haas delay buffer length (covers `30 ms` up to `384 kHz` = `11,520` samples).
#[cfg(not(target_os = "none"))]
const MAX_HAAS_BUFFER_SAMPLES: usize = 16_384;
/// Maximum Haas effect delay time in milliseconds.
const MAX_HAAS_MS: f32 = 30.0;
/// Milliseconds-to-seconds scale factor.
const MS_TO_SECONDS: f32 = 0.001;
/// Parameter smoothing duration in milliseconds for `width`, `haas_ms`, and `freq_width`.
const IMAGER_SMOOTHING_MS: f32 = 5.0;
/// Guard samples kept between write head and linear-interpolated read tap.
#[cfg(not(target_os = "none"))]
const HAAS_INTERP_GUARD_SAMPLES: usize = 4;
/// Threshold above which frequency-dependent side widening contributes.
const FREQ_WIDTH_ACTIVE_THRESHOLD: f32 = 0.001;
/// Base scaling applied to the delayed Haas side component.
const HAAS_SIDE_SCALE: f32 = 0.40;
/// Largest side gain any band may receive; equals the `width` parameter's own maximum, so
/// stacking `freq_width` on top of `width` can never push the side above the mid of a moderately
/// panned source and flip one channel's polarity.
const MAX_SIDE_GAIN: f32 = 2.0;
/// Extra high-band width per unit of `freq_width²` (`freq_width = 1` → `1 + 2.5` = 3.5× before the cap).
const HIGH_BAND_WIDEN_RANGE: f32 = 2.5;
/// Crossover between the mono-kept low band and the widened high band.
const BAND_CROSSOVER_HZ: f32 = 500.0;

/// Computes a power-of-two Haas delay buffer length holding the full `30 ms` range at `sample_rate`.
#[inline]
#[must_use]
fn haas_buffer_len_for_sr(sample_rate: f32) -> usize {
    #[cfg(target_os = "none")]
    {
        debug_assert!(sample_rate >= 0.0 || !sample_rate.is_finite());
        DEFAULT_HAAS_DELAY_SAMPLES
    }
    #[cfg(not(target_os = "none"))]
    {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let min_needed =
            (libm::ceilf(MAX_HAAS_MS * MS_TO_SECONDS * sr) as usize) + HAAS_INTERP_GUARD_SAMPLES;
        min_needed
            .next_power_of_two()
            .clamp(DEFAULT_HAAS_DELAY_SAMPLES, MAX_HAAS_BUFFER_SAMPLES)
    }
}

/// Node for adjusting the stereo width of an audio signal.
///
/// Supports basic mid/side width control, frequency-dependent widening
/// (high frequencies are widened more than low frequencies using a one-pole
/// crossover), and the Haas effect (a small inter-channel delay that
/// creates a perceived widening effect).
#[audio_node]
#[node(name = "StereoImager", doc = "docs/modules/stereo_imager.md")]
#[inputs(
    input(Audio, required, doc = "Stereo Input"),
    width(
        Control,
        min = 0.0,
        max = 2.0,
        default = 1.0,
        label = "Width",
        doc = "Stereo Width (0-2)"
    ),
    haas_ms(
        Control,
        min = 0.0,
        max = 30.0,
        default = 0.0,
        unit = "ms",
        doc = "Haas effect delay (ms) applied to right channel"
    ),
    freq_width(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Frequency-dependent widening (0=off, 1=full)"
    )
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
#[derive(Debug)]
pub struct StereoImagerNode {
    /// The stereo width (0.0 = mono, 1.0 = normal, 2.0 = wide).
    #[parameter(default = 1.0, min = 0.0, max = 2.0, label = "Width")]
    pub width: f32,
    /// Haas delay in milliseconds.
    #[parameter(
        default = 0.0,
        min = 0.0,
        max = 30.0,
        label = "Haas Delay",
        unit = "ms"
    )]
    pub haas_ms: f32,
    /// Frequency-dependent widening factor.
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Freq Width")]
    pub freq_width: f32,
    /// Circular delay buffer for the Haas effect (right channel).
    haas_buffer: Vec<f32>,
    /// Write position in the Haas delay buffer.
    haas_write_pos: usize,
    /// One-pole lowpass filter state for left channel (frequency-dependent split).
    lp_state_l: f32,
    /// One-pole lowpass filter state for right channel.
    lp_state_r: f32,
    /// One-pole lowpass filter state for Haas mid crossover (band-limits Haas to >500Hz).
    haas_lp_mid: f32,
    /// Per-sample smoother (5.0 ms) for `width` to prevent stereo M/S step clicks.
    width_smoother: crate::graph::GraphParameterSmoother,
    /// Per-sample smoother (5.0 ms) for `haas_ms` with linear delay interpolation.
    haas_ms_smoother: crate::graph::GraphParameterSmoother,
    /// Per-sample smoother (5.0 ms) for `freq_width`.
    freq_width_smoother: crate::graph::GraphParameterSmoother,
    /// Whether smoothers have been snapped to initial block-0 targets.
    smoother_initialized: bool,
}

impl Default for StereoImagerNode {
    fn default() -> Self {
        Self {
            width: 1.0,
            haas_ms: 0.0,
            freq_width: 0.0,
            haas_buffer: vec![0.0; DEFAULT_HAAS_DELAY_SAMPLES],
            haas_write_pos: 0,
            lp_state_l: 0.0,
            lp_state_r: 0.0,
            haas_lp_mid: 0.0,
            width_smoother: crate::graph::GraphParameterSmoother::with_time_ms(
                1.0,
                IMAGER_SMOOTHING_MS,
            ),
            haas_ms_smoother: crate::graph::GraphParameterSmoother::with_time_ms(
                0.0,
                IMAGER_SMOOTHING_MS,
            ),
            freq_width_smoother: crate::graph::GraphParameterSmoother::with_time_ms(
                0.0,
                IMAGER_SMOOTHING_MS,
            ),
            smoother_initialized: false,
        }
    }
}

impl StereoImagerNode {
    /// Sizes the power-of-two Haas delay buffer for `sample_rate` (supporting the full `30 ms`
    /// range up to `192..384 kHz` with zero RT heap allocations) and updates smoother rates.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate);
        let needed_len = haas_buffer_len_for_sr(sr);
        if self.haas_buffer.len() != needed_len {
            self.haas_buffer.resize(needed_len, 0.0);
        }
        self.width_smoother.set_sample_rate(sr);
        self.haas_ms_smoother.set_sample_rate(sr);
        self.freq_width_smoother.set_sample_rate(sr);
        self.reset_impl();
    }

    /// Clears the Haas delay line, its write cursor, all one-pole crossover integrators, and smoothers.
    pub fn reset_impl(&mut self) {
        self.haas_buffer.fill(0.0);
        self.haas_write_pos = 0;
        self.lp_state_l = 0.0;
        self.lp_state_r = 0.0;
        self.haas_lp_mid = 0.0;
        self.width_smoother.reset(self.width);
        self.haas_ms_smoother.reset(self.haas_ms);
        self.freq_width_smoother.reset(self.freq_width);
        self.smoother_initialized = false;
    }

    /// Side gain of the high band: `width` scaled by the `freq_width` tilt, capped at
    /// [`MAX_SIDE_GAIN`].
    #[inline]
    fn high_band_side_gain(width: f32, freq_width: f32) -> f32 {
        (width * (1.0 + HIGH_BAND_WIDEN_RANGE * freq_width * freq_width)).min(MAX_SIDE_GAIN)
    }

    /// Compute one-pole lowpass coefficient for a given crossover frequency.
    #[inline]
    fn lp_coeff(crossover_hz: f32, sample_rate: f32) -> f32 {
        let rc = 1.0 / (core::f32::consts::TAU * crossover_hz);
        let dt = 1.0 / sample_rate;
        dt / (rc + dt)
    }

    pub(crate) fn process(
        &mut self,
        inputs: StereoImagerNodeInputs,
        outputs: &mut StereoImagerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut audio_buf = if let Some(in_buf) = inputs.input {
            in_buf
        } else {
            pool.get_audio_buffer_zeroed(frames, context.channels)
        };

        audio_buf.ensure_size(frames, context.channels);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        audio_buf.bake_gain();
        self.width = inputs.width.base();
        self.haas_ms = inputs.haas_ms.base();
        self.freq_width = inputs.freq_width.base();

        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        let clean_haas_ms = if self.haas_ms.is_finite() {
            self.haas_ms.clamp(0.0, MAX_HAAS_MS)
        } else {
            0.0
        };
        self.width_smoother.set_sample_rate(sample_rate);
        self.haas_ms_smoother.set_sample_rate(sample_rate);
        self.freq_width_smoother.set_sample_rate(sample_rate);
        if self.smoother_initialized {
            self.width_smoother.set_target(self.width);
            self.haas_ms_smoother.set_target(clean_haas_ms);
            self.freq_width_smoother.set_target(self.freq_width);
        } else {
            self.width_smoother.reset(self.width);
            self.haas_ms_smoother.reset(clean_haas_ms);
            self.freq_width_smoother.reset(self.freq_width);
            self.smoother_initialized = true;
        }
        let raw = audio_buf.as_raw_mut();

        if channels >= 2 && self.haas_buffer.len().is_power_of_two() && self.haas_buffer.len() >= 4
        {
            let buf_len = self.haas_buffer.len();
            let mask = buf_len - 1;
            let max_delay_f32 = (buf_len - 2) as f32;
            let ms_to_samples = MS_TO_SECONDS * sample_rate;
            let lp_alpha = Self::lp_coeff(BAND_CROSSOVER_HZ, sample_rate);

            for i in 0..frames {
                let idx = i * channels;
                if idx + 1 >= raw.len() {
                    break;
                }

                let width = self.width_smoother.next_value();
                let haas_ms = self.haas_ms_smoother.next_value().clamp(0.0, MAX_HAAS_MS);
                let freq_width = self.freq_width_smoother.next_value();

                let l = raw[idx];
                let r = raw[idx + 1];
                let mid = f32::midpoint(l, r);
                let side = (r - l) * 0.5;

                // Keep L/R crossover integrators continuously warm so crossing `freq_width = 0.001`
                // never injects a cold-state step transient (when `freq_width == 0`,
                // `high_side_gain == width`, so `low_side * width + high_side * width == side * width`).
                self.lp_state_l += lp_alpha * (l - self.lp_state_l);
                self.lp_state_r += lp_alpha * (r - self.lp_state_r);
                let new_side = if freq_width > FREQ_WIDTH_ACTIVE_THRESHOLD {
                    let high_side_gain = Self::high_band_side_gain(width, freq_width);
                    let low_side = (self.lp_state_r - self.lp_state_l) * 0.5;
                    let high_side = side - low_side;
                    low_side * width + high_side * high_side_gain
                } else {
                    side * width
                };
                let mut l_out = mid - new_side;
                let mut r_out = mid + new_side;

                // Always update the band-limited mid filter and write the circular Haas buffer so
                // engaging or sweeping `haas_ms` reads true signal history without stale clicks.
                self.haas_lp_mid += lp_alpha * (mid - self.haas_lp_mid);
                let mid_high = mid - self.haas_lp_mid;
                let wp = self.haas_write_pos & mask;
                self.haas_buffer[wp] = mid_high;

                let delay_samples = (haas_ms * ms_to_samples).clamp(0.0, max_delay_f32);
                if delay_samples > 0.0 {
                    let d0 = delay_samples as usize;
                    let frac = delay_samples - (d0 as f32);
                    let rp0 = wp.wrapping_sub(d0) & mask;
                    let rp1 = wp.wrapping_sub(d0 + 1) & mask;
                    let s0 = self.haas_buffer[rp0];
                    let s1 = self.haas_buffer[rp1];
                    let delayed_mid_high = s0 + frac * (s1 - s0);
                    let engage = delay_samples.min(1.0);
                    let haas_side = (HAAS_SIDE_SCALE * engage * width.clamp(0.0, MAX_SIDE_GAIN))
                        * delayed_mid_high;
                    l_out -= haas_side;
                    r_out += haas_side;
                }
                self.haas_write_pos = (wp + 1) & mask;

                raw[idx] = l_out;
                raw[idx + 1] = r_out;
            }
        } else {
            self.width_smoother.advance_n(frames);
            self.haas_ms_smoother.advance_n(frames);
            self.freq_width_smoother.advance_n(frames);
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_stereo_imager_width_mono() {
        // Width=0 should produce mono (L == R)
        let mut node = StereoImagerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
        // Stereo signal: L=0.8, R=0.2
        let raw = in_buf.as_raw_mut();
        for i in 0..64 {
            raw[i * 2] = 0.8;
            raw[i * 2 + 1] = 0.2;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0), // width = 0 → mono
            DataValue::Control(0.0), // haas_ms = 0
            DataValue::Control(0.0), // freq_width = 0
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        let raw = out_buf.as_raw();
        // With width=0, L and R should both be the mid value = (0.8 + 0.2)/2 = 0.5
        for i in 0..64 {
            let l = raw[i * 2];
            let r = raw[i * 2 + 1];
            assert!(
                (l - r).abs() < 0.001,
                "Width=0 should produce mono, frame {i}: L={l}, R={r}"
            );
            assert!(
                (l - 0.5).abs() < 0.001,
                "Width=0 mid value should be 0.5, got {l}"
            );
        }
    }

    #[test]
    fn test_stereo_imager_mono_safe_haas_decorrelation() {
        let mut node = StereoImagerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 1024;
        let mut in_buf = pool.get_audio_buffer_zeroed(num_frames, 2);
        let raw = in_buf.as_raw_mut();
        // Complex multi-frequency stereo signal
        for i in 0..num_frames {
            let t = i as f32 / 44100.0;
            let l = (t * 220.0 * core::f32::consts::TAU).sin() * 0.6;
            let r = (t * 440.0 * core::f32::consts::TAU).sin() * 0.4;
            raw[i * 2] = l;
            raw[i * 2 + 1] = r;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.5),  // width = 1.5
            DataValue::Control(12.0), // haas_ms = 12ms
            DataValue::Control(0.5),  // freq_width = 0.5
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        let out_raw = out_buf.as_raw();
        for i in 0..num_frames {
            let t = i as f32 / 44100.0;
            let orig_l = (t * 220.0 * core::f32::consts::TAU).sin() * 0.6;
            let orig_r = (t * 440.0 * core::f32::consts::TAU).sin() * 0.4;
            let orig_mono = f32::midpoint(orig_l, orig_r);

            let out_l = out_raw[i * 2];
            let out_r = out_raw[i * 2 + 1];
            let out_mono = f32::midpoint(out_l, out_r);

            assert!(
                (out_mono - orig_mono).abs() < 1e-5,
                "Mono fold-down at frame {i} must match original input: out={out_mono}, orig={orig_mono}"
            );
        }
    }

    #[test]
    fn test_stereo_imager_freq_dependent_widens_highs() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 2048;

        // Helper: compute stereo width (side energy / total energy) for a signal
        let compute_width = |raw: &[f32], frames: usize| -> f32 {
            let mut side_energy = 0.0f64;
            let mut total_energy = 0.0f64;
            for i in 0..frames {
                let l = raw[i * 2] as f64;
                let r = raw[i * 2 + 1] as f64;
                let side = (r - l) * 0.5;
                let mid = f64::midpoint(l, r);
                side_energy += side * side;
                total_energy += mid * mid + side * side;
            }
            if total_energy > 0.0 {
                (side_energy / total_energy) as f32
            } else {
                0.0
            }
        };

        // Test with low frequency (100 Hz) — should not be widened much
        let mut node_low = StereoImagerNode::default();
        let mut in_buf_low = pool.get_audio_buffer_zeroed(num_frames, 2);
        {
            let raw = in_buf_low.as_raw_mut();
            for i in 0..num_frames {
                let t = i as f32 / 44100.0;
                let s = (2.0 * core::f32::consts::PI * 100.0 * t).sin() * 0.5;
                raw[i * 2] = s;
                raw[i * 2 + 1] = s * 0.9; // Slightly different for some side content
            }
        }
        let batch_low = DataBatch::new(vec![
            DataValue::Audio(in_buf_low),
            DataValue::Control(1.0), // width
            DataValue::Control(0.0), // haas
            DataValue::Control(1.0), // freq_width = full
        ]);
        let out_low = node_low.process_buffer(batch_low, num_frames, &mut pool, &ctx);
        let raw_low = match out_low.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };
        let width_low = compute_width(&raw_low, num_frames);

        // Test with high frequency (5000 Hz) — should be widened more
        let mut node_high = StereoImagerNode::default();
        let mut in_buf_high = pool.get_audio_buffer_zeroed(num_frames, 2);
        {
            let raw = in_buf_high.as_raw_mut();
            for i in 0..num_frames {
                let t = i as f32 / 44100.0;
                let s = (2.0 * core::f32::consts::PI * 5000.0 * t).sin() * 0.5;
                raw[i * 2] = s;
                raw[i * 2 + 1] = s * 0.9;
            }
        }
        let batch_high = DataBatch::new(vec![
            DataValue::Audio(in_buf_high),
            DataValue::Control(1.0), // width
            DataValue::Control(0.0), // haas
            DataValue::Control(1.0), // freq_width = full
        ]);
        let out_high = node_high.process_buffer(batch_high, num_frames, &mut pool, &ctx);
        let raw_high = match out_high.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };
        let width_high = compute_width(&raw_high, num_frames);

        assert!(
            width_high > width_low,
            "High freq should be wider ({width_high:.4}) than low freq ({width_low:.4}) with freq_width=1"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    /// Regression: `width: 1.66` stacked with `freq_width: 0.5` used to give the high band a 2.7×
    /// side gain, which flipped the quiet channel of a moderately panned hi-hat (side/mid 0.45)
    /// out of phase (L/R correlation -0.95, 3.6 dB lost in mono).
    #[test]
    fn stacked_width_and_freq_width_keep_a_panned_high_band_in_phase() {
        const FRAMES: usize = 4096;
        const SAMPLE_RATE: f32 = 44100.0;
        const HAT_HZ: f32 = 6000.0;
        const QUIET_CHANNEL_GAIN: f32 = 0.38;
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: f64::from(SAMPLE_RATE),
            ..ProcessContext::default()
        };
        let mut input = pool.get_audio_buffer_zeroed(FRAMES, 2);
        for (i, frame) in input
            .as_raw_mut()
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            let s = (core::f32::consts::TAU * HAT_HZ * i as f32 / SAMPLE_RATE).sin() * 0.5;
            frame[0] = s * QUIET_CHANNEL_GAIN;
            frame[1] = s;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(input),
            DataValue::Control(1.66),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
        ]);
        let mut node = StereoImagerNode::default();
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let raw = match out.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };
        let (mut lr, mut ll, mut rr) = (0.0f64, 0.0f64, 0.0f64);
        for frame in raw.as_chunks::<2>().0.iter().skip(FRAMES / 4) {
            let (l, r) = (f64::from(frame[0]), f64::from(frame[1]));
            lr += l * r;
            ll += l * l;
            rr += r * r;
        }
        let correlation = lr / (ll * rr).sqrt().max(1e-12);
        assert!(
            correlation > 0.0,
            "high band flipped out of phase: L/R correlation {correlation:.3}"
        );
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_stereo_imager_zero_frames_no_panic() {
        let mut node = StereoImagerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(0, 2);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);

        let _out = node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_stereo_imager_width_2_widens_stereo() {
        let mut node = StereoImagerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 256;
        // Input signal with some stereo content
        let mut in_buf = pool.get_audio_buffer_zeroed(num_frames, 2);
        {
            let raw = in_buf.as_raw_mut();
            for i in 0..num_frames {
                let t = i as f32 / 44100.0;
                let s = (2.0 * core::f32::consts::PI * 1000.0 * t).sin();
                raw[i * 2] = s;
                raw[i * 2 + 1] = s * 0.7; // slightly narrower
            }
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0), // width = 2 (exaggerated stereo)
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        let raw = out_buf.as_raw();

        // With width=2, L and R should differ more than the original (0.3 difference)
        let mut max_diff = 0.0_f32;
        for i in 0..num_frames {
            let diff = (raw[i * 2] - raw[i * 2 + 1]).abs();
            if diff > max_diff {
                max_diff = diff;
            }
        }

        // Original max diff would be |s - 0.7*s| = 0.3*|s| ≈ 0.3
        // Width=2 should increase the stereo width beyond original
        assert!(
            max_diff > 0.3,
            "Width=2 should increase stereo separation beyond original, got max_diff={max_diff}"
        );
    }

    /// Builds a deterministic stereo sine block (`frames` frames, interleaved L/R).
    fn stereo_sine_block(
        pool: &mut AudioBufferPool,
        frames: usize,
        sample_rate: f32,
        freq_l: f32,
        freq_r: f32,
    ) -> crate::graph::AudioBuffer {
        let mut buf = pool.get_audio_buffer_zeroed(frames, 2);
        let raw = buf.as_raw_mut();
        for i in 0..frames {
            let t = i as f32 / sample_rate;
            raw[i * 2] = (t * freq_l * core::f32::consts::TAU).sin();
            raw[i * 2 + 1] = (t * freq_r * core::f32::consts::TAU).sin();
        }
        buf
    }

    #[test]
    fn test_stereo_imager_reset_matches_fresh_instance() {
        const SAMPLE_RATE: f32 = 44_100.0;
        const RESET_FRAMES: usize = 2048;
        const WARMUP_FREQ_L: f32 = 3_000.0;
        const WARMUP_FREQ_R: f32 = 5_000.0;
        const PROBE_FREQ_L: f32 = 700.0;
        const PROBE_FREQ_R: f32 = 1_100.0;
        const WIDTH: f32 = 1.8;
        const HAAS_MS: f32 = 15.0;
        const FREQ_WIDTH: f32 = 0.7;
        const TOLERANCE: f32 = 1e-6;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: f64::from(SAMPLE_RATE),
            ..ProcessContext::default()
        };
        let mut run = |node: &mut StereoImagerNode, freq_l: f32, freq_r: f32| -> Vec<f32> {
            let input = stereo_sine_block(&mut pool, RESET_FRAMES, SAMPLE_RATE, freq_l, freq_r);
            let batch = DataBatch::new(vec![
                DataValue::Audio(input),
                DataValue::Control(WIDTH),
                DataValue::Control(HAAS_MS),
                DataValue::Control(FREQ_WIDTH),
            ]);
            let out = node.process_buffer(batch, RESET_FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio buffer")
            };
            out_buf.as_raw().to_vec()
        };

        let mut used = StereoImagerNode::default();
        let _warmup = run(&mut used, WARMUP_FREQ_L, WARMUP_FREQ_R);
        assert!(used.haas_write_pos != 0 && used.lp_state_l != 0.0);
        used.reset();
        let after_reset = run(&mut used, PROBE_FREQ_L, PROBE_FREQ_R);

        let mut fresh = StereoImagerNode::default();
        let expected = run(&mut fresh, PROBE_FREQ_L, PROBE_FREQ_R);

        for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
            assert!(
                (got - want).abs() <= TOLERANCE,
                "sample {i}: reset output {got} != fresh output {want}"
            );
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_stereo_imager_haas_preserves_low_frequency_phase() {
        let mut node = StereoImagerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 2048;
        let mut in_buf = pool.get_audio_buffer_zeroed(num_frames, 2);
        {
            let raw = in_buf.as_raw_mut();
            for i in 0..num_frames {
                let t = i as f32 / 44100.0;
                // Pure 80 Hz sub-bass sine wave
                let s = (2.0 * core::f32::consts::PI * 80.0 * t).sin();
                raw[i * 2] = s;
                raw[i * 2 + 1] = s;
            }
        }

        // Apply aggressive Haas delay (e.g. 5ms, which would invert 100Hz if full-band)
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // width = 1.0
            DataValue::Control(5.0), // haas_ms = 5.0ms
            DataValue::Control(0.0), // freq_width = 0.0
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        let raw = out_buf.as_raw();

        // Calculate phase correlation rho = sum(L*R) / sqrt(sum(L^2)*sum(R^2))
        // Skip first 500 frames to avoid initial transient
        let mut sum_lr = 0.0_f64;
        let mut sum_l2 = 0.0_f64;
        let mut sum_r2 = 0.0_f64;
        for i in 500..num_frames {
            let l = raw[i * 2] as f64;
            let r = raw[i * 2 + 1] as f64;
            sum_lr += l * r;
            sum_l2 += l * l;
            sum_r2 += r * r;
        }

        let denom = (sum_l2 * sum_r2).sqrt();
        let rho = if denom > 0.0 { sum_lr / denom } else { 1.0 };

        // Haas is band-limited to > 500 Hz, so 80 Hz sub-bass must have high correlation (>= 0.95)
        assert!(
            rho >= 0.95,
            "Low-frequency phase correlation must remain high with Haas active, got {rho:.4}"
        );
    }
}
