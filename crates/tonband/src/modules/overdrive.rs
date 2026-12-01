use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext, parameter::GraphParameterSmoother},
    resample::ChannelOversampler,
};

/// Maximum number of channels for pre-allocated filter state.
const MAX_CHANNELS: usize = 16;
/// Fixed base-rate chunk size (frames) for zero-allocation stack-safe 2× oversampling (`128` oversampled samples = `512 B` per array).
const OVERSAMPLE_CHUNK_FRAMES: usize = 64;
/// One-pole DC-blocking high-pass feedback coefficient. `y[n] = x[n] - x[n-1] +
/// R*y[n-1]` with `R = 0.995` places the -3 dB corner around 35 Hz at 44.1 kHz,
/// matching the local DC blockers in `distortion.rs` and `tape_effect.rs`.
const DC_BLOCK_COEFF: f32 = 0.995;
/// Upper clamp for `tone` when computing `1 - sqrt(1 - tone)` for 2× oversampled one-pole low-pass cutoff invariance.
const TONE_MAX_CLAMP: f32 = 0.999;
/// Hard safety bound on the post-DC-blocker wet soft-clip signal so high-pass tilt on
/// heavily driven low-frequency square-ish waves never overshoots unit full scale.
const WET_SOFT_CLIP_LIMIT: f32 = 1.0;

/// An audio node that applies soft-clip overdrive distortion.
///
/// Uses `x / (1 + |x|)` soft clipping followed by a one-pole low-pass
/// filter controlled by the `tone` parameter. Same algorithm as the
/// distortion module's overdrive mode but as a dedicated node.
///
/// Supports optional 2× oversampling to reduce aliasing artifacts introduced
/// by the non-linear soft-clip waveshaping. When oversampling is enabled, the
/// input is upsampled, processed at the higher rate, then downsampled.
#[audio_node]
#[node(name = "Overdrive", doc = "docs/modules/overdrive.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    drive(
        Control,
        Audio,
        min = 1.0,
        max = 20.0,
        default = 5.0,
        doc = "Drive amount"
    ),
    tone(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Tone low-pass filter"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Dry/Wet mix"
    ),
    oversample(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Oversampling (0=Off, 1=On)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug, Clone)]
pub struct OverdriveNode {
    pub lp_states: Vec<f32>,
    pub drive_smoother: GraphParameterSmoother,
    pub tone_smoother: GraphParameterSmoother,
    pub mix_smoother: GraphParameterSmoother,
    pub oversampler: ChannelOversampler,
    pub dry_oversampler: ChannelOversampler,
    /// Per-channel DC-blocker feedback state (`y[n-1]`).
    pub dc_state: Vec<f32>,
    /// Per-channel DC-blocker input history (`x[n-1]`).
    pub dc_prev_in: Vec<f32>,
    pub smoother_initialized: bool,
}

impl Default for OverdriveNode {
    fn default() -> Self {
        Self {
            lp_states: vec![0.0; MAX_CHANNELS],
            drive: 5.0,
            tone: 0.5,
            mix: 1.0,
            oversample: 0.0,
            drive_smoother: GraphParameterSmoother::new(5.0),
            tone_smoother: GraphParameterSmoother::new(0.5),
            mix_smoother: GraphParameterSmoother::new(1.0),
            oversampler: ChannelOversampler::new(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES),
            dry_oversampler: ChannelOversampler::new(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES),
            dc_state: vec![0.0; MAX_CHANNELS],
            dc_prev_in: vec![0.0; MAX_CHANNELS],
            smoother_initialized: false,
        }
    }
}

impl OverdriveNode {
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.oversample > 0.5 { 2 } else { 0 }
    }

    pub fn activate_impl(&mut self, _sr: f64, _frames: usize) {
        if self.lp_states.len() < MAX_CHANNELS {
            self.lp_states.resize(MAX_CHANNELS, 0.0);
            self.dc_state.resize(MAX_CHANNELS, 0.0);
            self.dc_prev_in.resize(MAX_CHANNELS, 0.0);
        }
        self.oversampler
            .ensure(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES);
        self.dry_oversampler
            .ensure(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES);
        self.reset_impl();
    }
    pub fn reset_impl(&mut self) {
        self.lp_states.fill(0.0);
        self.dc_state.fill(0.0);
        self.dc_prev_in.fill(0.0);
        self.oversampler.reset();
        self.dry_oversampler.reset();
        self.smoother_initialized = false;
    }
    /// Soft-clip function: `x / (1 + |x|)`.
    #[inline]
    fn soft_clip(x: f32) -> f32 {
        x / (1.0 + x.abs())
    }

    /// Waveshape a single sample: soft-clip drive followed by the one-pole tone
    /// low-pass. Returns the wet (processed) signal *before* the dry/wet mix so
    /// the DC blocker can be applied to the wet path only.
    #[inline]
    fn shape_sample(sample: f32, drive: f32, tone: f32, lp_state: &mut f32) -> f32 {
        const DRIVE_AUTO_COMP_EXP: f32 = -0.58;
        let clean = if sample.is_finite() { sample } else { 0.0 };
        let eff_drive = drive.max(1.0);
        let auto_comp = libm::powf(eff_drive, DRIVE_AUTO_COMP_EXP);
        let driven = Self::soft_clip(clean * eff_drive) * auto_comp;
        let next = *lp_state + tone * (driven - *lp_state);
        *lp_state = if next.is_finite() { next } else { 0.0 };
        *lp_state
    }

    /// One-pole DC-blocking high-pass applied to the (already waveshaped) output.
    ///
    /// The soft-clip curve is odd, but any DC-biased or asymmetric input passing
    /// through it leaves a residual DC component; this removes it so downstream
    /// bus/aux chains that tap before the master DC blocker stay DC-free.
    #[inline]
    fn dc_block(sample: f32, dc_state: &mut f32, dc_prev: &mut f32) -> f32 {
        let clean = if sample.is_finite() { sample } else { 0.0 };
        let y = clean - *dc_prev + DC_BLOCK_COEFF * *dc_state;
        if !y.is_finite() {
            *dc_prev = 0.0;
            *dc_state = 0.0;
            return 0.0;
        }
        *dc_prev = clean;
        *dc_state = y;
        y.clamp(-WET_SOFT_CLIP_LIMIT, WET_SOFT_CLIP_LIMIT)
    }

    pub(crate) fn process(
        &mut self,
        inputs: OverdriveNodeInputs,
        outputs: &mut OverdriveNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let channels = audio_buf.channels().max(context.channels);
        let os_val = inputs.oversample.base();
        self.oversample = os_val;
        let do_oversample = os_val > 0.5;

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(8000.0);
        self.drive_smoother.set_sample_rate(sr);
        self.tone_smoother.set_sample_rate(sr);
        self.mix_smoother.set_sample_rate(sr);
        if !self.smoother_initialized {
            self.drive_smoother.reset(inputs.drive.base());
            self.tone_smoother.reset(inputs.tone.base());
            self.mix_smoother.reset(inputs.mix.base());
            self.smoother_initialized = true;
        }
        self.drive_smoother.set_target(inputs.drive.base());
        self.tone_smoother.set_target(inputs.tone.base());
        self.mix_smoother.set_target(inputs.mix.base());

        let required_channels = channels.max(MAX_CHANNELS);
        if self.lp_states.len() < required_channels {
            self.lp_states.resize(required_channels, 0.0);
        }
        if self.dc_state.len() < required_channels {
            self.dc_state.resize(required_channels, 0.0);
        }
        if self.dc_prev_in.len() < required_channels {
            self.dc_prev_in.resize(required_channels, 0.0);
        }

        if do_oversample {
            self.oversampler.ensure(channels, OVERSAMPLE_CHUNK_FRAMES);
            self.dry_oversampler
                .ensure(channels, OVERSAMPLE_CHUNK_FRAMES);

            let buffer_channels = audio_buf.channels();
            let valid_frames = audio_buf.frames();
            let raw = audio_buf.as_raw_mut();
            let frames_to_process = frames.min(valid_frames);

            let mut drive_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut tone_2x_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut mix_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut ch_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut dry_ch_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];

            let mut frame_offset = 0usize;
            while frame_offset < frames_to_process {
                let chunk_len = (frames_to_process - frame_offset).min(OVERSAMPLE_CHUNK_FRAMES);
                for i in 0..chunk_len {
                    let global_i = frame_offset + i;
                    self.drive_smoother.set_target(inputs.drive.at(global_i));
                    self.tone_smoother.set_target(inputs.tone.at(global_i));
                    self.mix_smoother.set_target(inputs.mix.at(global_i));
                    drive_buf[i] = self.drive_smoother.next_value();
                    let tone = self.tone_smoother.next_value();
                    tone_2x_buf[i] = 1.0 - (1.0 - tone.clamp(0.0, TONE_MAX_CLAMP)).fast_sqrt();
                    mix_buf[i] = self.mix_smoother.next_value();
                }

                for ch in 0..buffer_channels {
                    for i in 0..chunk_len {
                        let raw_s = raw[(frame_offset + i) * buffer_channels + ch];
                        let s = if raw_s.is_finite() { raw_s } else { 0.0 };
                        ch_buf[i] = s;
                        dry_ch_buf[i] = s;
                    }

                    let lp_state = &mut self.lp_states[ch];
                    let mut os_idx = 0usize;
                    self.oversampler
                        .process_channel(ch, &mut ch_buf[..chunk_len], |s| {
                            let frame_idx = os_idx >> 1;
                            os_idx += 1;
                            Self::shape_sample(
                                s,
                                drive_buf[frame_idx],
                                tone_2x_buf[frame_idx],
                                lp_state,
                            )
                        });
                    self.dry_oversampler
                        .process_channel(ch, &mut dry_ch_buf[..chunk_len], |s| s);

                    let dc_state = &mut self.dc_state[ch];
                    let dc_prev = &mut self.dc_prev_in[ch];
                    for (i, &wet_in) in ch_buf[..chunk_len].iter().enumerate() {
                        let idx = (frame_offset + i) * buffer_channels + ch;
                        let dry = if dry_ch_buf[i].is_finite() {
                            dry_ch_buf[i]
                        } else {
                            0.0
                        };
                        let wet = Self::dc_block(wet_in, dc_state, dc_prev);
                        let mix = mix_buf[i];
                        raw[idx] = dry * (1.0 - mix) + wet * mix;
                    }
                }
                frame_offset += chunk_len;
            }
        } else {
            let drive_const = inputs.drive.is_constant();
            let tone_const = inputs.tone.is_constant();
            let mix_const = inputs.mix.is_constant();
            for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
                if !drive_const {
                    self.drive_smoother.set_target(inputs.drive.at(i));
                }
                if !tone_const {
                    self.tone_smoother.set_target(inputs.tone.at(i));
                }
                if !mix_const {
                    self.mix_smoother.set_target(inputs.mix.at(i));
                }
                let drive = self.drive_smoother.next_value();
                let tone = self.tone_smoother.next_value();
                let mix = self.mix_smoother.next_value();

                for (ch, sample) in frame.iter_mut().enumerate() {
                    let dry = if sample.is_finite() { *sample } else { 0.0 };
                    let wet = Self::shape_sample(dry, drive, tone, &mut self.lp_states[ch]);
                    let wet_blocked =
                        Self::dc_block(wet, &mut self.dc_state[ch], &mut self.dc_prev_in[ch]);
                    let out_s = dry * (1.0 - mix) + wet_blocked * mix;
                    *sample = if out_s.is_finite() { out_s } else { 0.0 };
                }
            }
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_overdrive_transforms_audio() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = OverdriveNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 512;
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        for i in 0..num_frames {
            let t = i as f32 / 44100.0;
            in_buf.as_raw_mut()[i] = (core::f32::consts::TAU * 440.0 * t).sin();
        }

        let input_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(10.0), // drive
            DataValue::Control(0.5),  // tone
            DataValue::Control(1.0),  // full wet
            DataValue::Control(0.0),  // oversample off
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        let raw = out_buf.as_raw();
        let differs = raw
            .iter()
            .zip(input_copy.iter())
            .any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(differs, "Overdrive should modify the signal");

        let max_val = raw.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            max_val <= 1.01,
            "Soft-clip output should stay bounded, got max {max_val}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_overdrive_silence_passthrough() {
        let mut node = OverdriveNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(5.0),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
            DataValue::Control(0.0), // oversample off
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        for &s in out_buf.as_raw() {
            assert!(
                s.abs() < f32::EPSILON,
                "Silence in should produce silence out, got {s}"
            );
        }
    }

    #[test]
    fn test_overdrive_zero_frames() {
        let mut node = OverdriveNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(5.0),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
            DataValue::Control(0.0), // oversample off
        ]);

        node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_overdrive_dry_mix_passthrough() {
        let mut node = OverdriveNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        // Warm up smoothers so mix converges from default (1.0) to target (0.0)
        for _ in 0..50 {
            let warmup = pool.get_audio_buffer_zeroed(64, 1);
            let warmup_batch = DataBatch::new(vec![
                DataValue::Audio(warmup),
                DataValue::Control(10.0),
                DataValue::Control(0.5),
                DataValue::Control(0.0), // mix = 0 (dry)
                DataValue::Control(0.0), // oversample off
            ]);
            node.process_buffer(warmup_batch, 64, &mut pool, &ctx);
        }

        let mut in_buf = pool.get_audio_buffer(64, 1);
        in_buf.as_raw_mut()[0] = 0.7;

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(10.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0), // mix = 0 (dry)
            DataValue::Control(0.0), // oversample off
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        assert!(
            (out_buf.as_raw()[0] - 0.7).abs() < 0.001,
            "Mix=0 should pass signal through, got {}",
            out_buf.as_raw()[0]
        );
    }

    /// Verify that 2× oversampling reduces aliasing energy from overdrive.
    #[test]
    fn test_overdrive_oversampling_reduces_aliasing() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate = 44100.0;
        let freq = 5000.0;
        let num_frames = 512;

        // Generate a sine wave input
        let mut sine_input = alloc::vec::Vec::with_capacity(num_frames);
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            sine_input.push((2.0 * core::f32::consts::PI * freq * t).sin() * 0.8);
        }

        let ctx = ProcessContext {
            channels: 1,
            sample_rate,
            ..ProcessContext::default()
        };

        // Process WITHOUT oversampling
        let mut node_no_os = OverdriveNode::default();
        let mut pool = AudioBufferPool::new();
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        in_buf.as_raw_mut()[..num_frames].copy_from_slice(&sine_input);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(15.0), // high drive
            DataValue::Control(1.0),  // tone
            DataValue::Control(1.0),  // full wet
            DataValue::Control(0.0),  // oversample OFF
        ]);
        let out_no_os = node_no_os.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let raw_no_os: alloc::vec::Vec<f32> = match out_no_os.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };

        // Process WITH oversampling
        let mut node_os = OverdriveNode::default();
        let mut in_buf2 = pool.get_audio_buffer(num_frames, 1);
        in_buf2.as_raw_mut()[..num_frames].copy_from_slice(&sine_input);
        let input_batch2 = DataBatch::new(vec![
            DataValue::Audio(in_buf2),
            DataValue::Control(15.0), // high drive
            DataValue::Control(1.0),  // tone
            DataValue::Control(1.0),  // full wet
            DataValue::Control(1.0),  // oversample ON
        ]);
        let out_os = node_os.process_buffer(input_batch2, num_frames, &mut pool, &ctx);
        let raw_os: alloc::vec::Vec<f32> = match out_os.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };

        // Measure energy above Nyquist/2 using DFT
        let n = num_frames;
        let upper_start = n / 4;

        let energy_upper = |signal: &[f32]| -> f64 {
            let mut total = 0.0f64;
            for k in upper_start..n / 2 {
                let mut re = 0.0f64;
                let mut im = 0.0f64;
                for (i, &s) in signal.iter().enumerate() {
                    let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
                    re += s as f64 * angle.cos();
                    im += s as f64 * angle.sin();
                }
                total += re * re + im * im;
            }
            total
        };

        let energy_no_os = energy_upper(&raw_no_os);
        let energy_os = energy_upper(&raw_os);

        assert!(
            energy_os < energy_no_os,
            "Oversampled aliasing energy ({energy_os:.2}) should be less than non-oversampled ({energy_no_os:.2})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    /// Feeding a DC-biased signal through the asymmetric (post soft-clip) path
    /// must leave the steady-state output free of DC — the residual mean should
    /// be far smaller than without the DC blocker, and near zero in absolute
    /// terms once the one-pole high-pass has settled.
    #[test]
    fn test_overdrive_dc_blocker_removes_dc_offset() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate = 44100.0_f32;
        // 441 Hz has an exact 100-sample period at 44.1 kHz, and block = 500 is
        // 5 whole periods, so the per-block mean cancels AC and exposes only DC.
        let freq = 441.0;
        let block = 500;
        let bias = 0.6;

        let ctx = ProcessContext {
            channels: 1,
            sample_rate: f64::from(sample_rate),
            ..ProcessContext::default()
        };

        let mut node = OverdriveNode::default();
        let mut pool = AudioBufferPool::new();

        // Run several blocks of a DC-biased sine so the DC blocker settles, then
        // measure the mean of the final block.
        let mut last_block: alloc::vec::Vec<f32> = alloc::vec::Vec::new();
        let mut phase = 0usize;
        for _ in 0..16 {
            let mut in_buf = pool.get_audio_buffer(block, 1);
            for i in 0..block {
                let t = phase as f32 / sample_rate;
                in_buf.as_raw_mut()[i] = (core::f32::consts::TAU * freq * t).sin() * 0.5 + bias;
                phase += 1;
            }
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(8.0), // drive
                DataValue::Control(1.0), // tone (wide open, keep highs)
                DataValue::Control(1.0), // full wet
                DataValue::Control(0.0), // oversample off
            ]);
            let out = node.process_buffer(batch, block, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio buffer")
            };
            last_block = out_buf.as_raw().to_vec();
        }

        let mean: f32 = last_block.iter().copied().sum::<f32>() / last_block.len() as f32;

        // Reference: the same waveshaping WITHOUT the DC blocker. The odd
        // soft-clip of a DC-biased sine rectifies asymmetrically and leaves a
        // clearly non-zero mean, which is exactly what the blocker removes.
        let mut ref_lp = 0.0f32;
        let mut ref_sum = 0.0f32;
        let ref_phase_start = phase - block;
        for i in 0..block {
            let t = (ref_phase_start + i) as f32 / sample_rate;
            let x = (core::f32::consts::TAU * freq * t).sin() * 0.5 + bias;
            let shaped = OverdriveNode::shape_sample(x, 8.0, 1.0, &mut ref_lp);
            ref_sum += shaped;
        }
        let ref_mean = ref_sum / block as f32;

        assert!(
            ref_mean.abs() > 0.05,
            "test precondition: un-blocked asymmetric output should carry DC, got {ref_mean}"
        );
        assert!(
            mean.abs() < 0.01,
            "DC blocker should drive steady-state output DC to ~0, got {mean} (unblocked {ref_mean})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    /// Verifies that 2× oversampling scales the one-pole low-pass `tone` coefficient
    /// (`1.0 - (1.0 - tone).sqrt()`) so the filter cutoff remains invariant between
    /// 1× (`oversample = 0.0`) and 2× (`oversample = 1.0`).
    #[test]
    fn test_overdrive_oversampled_tone_invariance() {
        const SAMPLE_RATE: f32 = 44100.0;
        const NUM_FRAMES: usize = 1024;
        const LOW_FREQ_HZ: f32 = 220.0;
        const HIGH_FREQ_HZ: f32 = 3520.0;
        const SIGNAL_AMP: f32 = 0.15;
        const MODERATE_DRIVE: f32 = 2.0;
        const DARK_TONE: f32 = 0.2;
        const MAX_RELATIVE_DIFF: f32 = 0.20;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let ctx = ProcessContext {
            channels: 1,
            sample_rate: f64::from(SAMPLE_RATE),
            ..ProcessContext::default()
        };
        let mut pool = AudioBufferPool::new();

        let mut measure_high_to_low_ratio = |oversample_val: f32| -> f32 {
            let mut node = OverdriveNode::default();
            let mut last_raw = alloc::vec::Vec::new();
            for block_idx in 0..8 {
                let mut buf = pool.get_audio_buffer(NUM_FRAMES, 1);
                for i in 0..NUM_FRAMES {
                    let t = ((block_idx * NUM_FRAMES + i) as f32) / SAMPLE_RATE;
                    buf.as_raw_mut()[i] = (core::f32::consts::TAU * LOW_FREQ_HZ * t).sin()
                        * SIGNAL_AMP
                        + (core::f32::consts::TAU * HIGH_FREQ_HZ * t).sin() * SIGNAL_AMP;
                }
                let batch = DataBatch::new(vec![
                    DataValue::Audio(buf),
                    DataValue::Control(MODERATE_DRIVE),
                    DataValue::Control(DARK_TONE),
                    DataValue::Control(1.0),
                    DataValue::Control(oversample_val),
                ]);
                let out = node.process_buffer(batch, NUM_FRAMES, &mut pool, &ctx);
                let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                    panic!("Expected audio buffer")
                };
                if block_idx == 7 {
                    last_raw = out_buf.as_raw().to_vec();
                }
            }

            let bin_magnitude = |target_hz: f32| -> f32 {
                let mut re = 0.0f64;
                let mut im = 0.0f64;
                for (i, &s) in last_raw.iter().enumerate() {
                    let phase = -core::f64::consts::TAU * f64::from(target_hz) * (i as f64)
                        / f64::from(SAMPLE_RATE);
                    re += f64::from(s) * phase.cos();
                    im += f64::from(s) * phase.sin();
                }
                (re.hypot(im) / (NUM_FRAMES as f64)) as f32
            };

            let low_mag = bin_magnitude(LOW_FREQ_HZ);
            let high_mag = bin_magnitude(HIGH_FREQ_HZ);
            high_mag / low_mag.max(1e-6)
        };

        let ratio_1x = measure_high_to_low_ratio(0.0);
        let ratio_2x = measure_high_to_low_ratio(1.0);
        let rel_diff = (ratio_1x - ratio_2x).abs() / ratio_1x;

        assert!(
            ratio_1x < 0.75,
            "Dark tone low-pass should attenuate high frequency at 1x, got high/low ratio {ratio_1x}"
        );
        assert!(
            rel_diff < MAX_RELATIVE_DIFF,
            "2x oversampled tone attenuation ratio ({ratio_2x:.3}) diverged from 1x ({ratio_1x:.3}), rel_diff={rel_diff:.3}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_overdrive_non_oversampled_tracks_audio_rate_mix_modulation() {
        const SAMPLE_RATE: f64 = 44_100.0;
        const FRAMES: usize = 512;
        const HALF: usize = FRAMES / 2;
        const DRY_LEVEL: f32 = 0.7;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = OverdriveNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer(FRAMES, 1);
        for i in 0..FRAMES {
            let phase = core::f32::consts::TAU * 440.0 * (i as f32) / (SAMPLE_RATE as f32);
            in_buf.as_raw_mut()[i] = libm::sinf(phase) * DRY_LEVEL;
        }
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();

        // Audio-rate mix starts at 0.0 (dry) for the first half and jumps to 1.0 (full wet) for the second half.
        let mut mix_cv = pool.get_audio_buffer_zeroed(FRAMES, 1);
        for s in &mut mix_cv.as_raw_mut()[HALF..] {
            *s = 1.0;
        }

        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(15.0), // heavy drive
            DataValue::Control(0.4),  // dark tone
            DataValue::Audio(mix_cv), // audio-rate mix modulation
            DataValue::Control(0.0),  // non-oversampled path
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        let raw = out_buf.as_raw();
        let early_diff = raw[..32]
            .iter()
            .zip(&dry_copy[..32])
            .fold(0.0_f32, |acc, (&w, &d)| acc.max((w - d).abs()));
        let late_diff = raw[FRAMES - 64..]
            .iter()
            .zip(&dry_copy[FRAMES - 64..])
            .fold(0.0_f32, |acc, (&w, &d)| acc.max((w - d).abs()));
        assert!(
            early_diff < 1e-4,
            "Early frames with mix_cv=0.0 should stay dry, early_diff={early_diff}"
        );
        assert!(
            late_diff > 0.1,
            "Late frames with mix_cv=1.0 must track audio-rate mix in non-oversampled path, late_diff={late_diff}"
        );
        out.return_to_pool(&mut pool);
        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
