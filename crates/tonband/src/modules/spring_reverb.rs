//! Physical spring reverb model.
//!
//! Simulates the dispersive delay-line behaviour of real springs attached to a
//! tank.  Unlike the existing algorithmic reverb, this module models the
//! characteristic chirp/drip artefact of a spring reverb at high feedback, the
//! frequency-dependent propagation speed (dispersion), and multi-spring
//! parallelism with per-spring variation.

use alloc::{vec, vec::Vec};

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

/// Maximum delay-line size per spring (~1s at 192 kHz on desktop).
const SPRING_BUFFER_SIZE: usize = if cfg!(target_os = "none") {
    8192
} else {
    192_000
};

/// Maximum number of parallel springs.
const MAX_SPRINGS: usize = 6;

/// Default number of springs.
const DEFAULT_SPRING_COUNT: usize = 3;

/// Internal state for one physical spring delay line.
#[derive(Debug, Clone)]
struct Spring {
    /// Circular delay buffer.
    buffer: Vec<f32>,
    /// Write cursor into `buffer`.
    write_pos: usize,
    /// One-pole low-pass state for HF damping.
    lp_state: f32,
    /// All-pass state for dispersion simulation.
    ap_state: [f32; 4],
}

impl Spring {
    fn new() -> Self {
        Self {
            buffer: vec![0.0; SPRING_BUFFER_SIZE],
            write_pos: 0,
            lp_state: 0.0,
            ap_state: [0.0; 4],
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.write_pos = 0;
        self.lp_state = 0.0;
        self.ap_state = [0.0; 4];
    }
}

impl Default for Spring {
    fn default() -> Self {
        Self::new()
    }
}

use audio_engine_macros::audio_node;

/// Physical spring reverb effect.
///
/// Models dispersive wave propagation through a set of parallel springs.
/// Controls include tension (dispersion), damping (HF absorption), drive
/// (input saturation), spring count, and dry/wet mix.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "SpringReverb",
    doc = "docs/modules/spring_reverb.md",
    bypassable
)]
#[inputs(
    r#in(Audio, required, doc = "Stereo Input"),
    tension(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Spring Tension (dispersion)"
    ),
    damping(Control, default = 0.4, min = 0.0, max = 1.0, doc = "HF Damping"),
    feedback(Control, default = 0.5, min = 0.0, max = 0.95, doc = "Feedback Amount"),
    drive(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Input Drive/Saturation"
    ),
    spring_count(
        Control,
        default = 3.0,
        min = 1.0,
        max = 6.0,
        doc = "Number of Springs"
    ),
    mix(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Dry/Wet Mix")
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
pub struct SpringReverbNode {
    /// Spring tension (affects dispersion / chirp).
    pub tension: f32,
    /// High-frequency damping coefficient.
    pub damping: f32,
    /// Feedback amount.
    pub feedback: f32,
    /// Input drive (soft-clip saturation).
    pub drive: f32,
    /// Number of active springs (`1..MAX_SPRINGS`) stored as f32 for macro compat.
    pub spring_count: f32,
    /// Dry/wet mix.
    pub mix: f32,
    /// Per-spring state.
    springs: Vec<Spring>,
    /// Cached sample rate for delay calculations.
    sample_rate: f32,
    pub smoothed_mix: f32,
    pub smoothed_tension: f32,
    pub smoothed_drive: f32,
    pub smoother_initialized: bool,
}

impl Default for SpringReverbNode {
    fn default() -> Self {
        let mut springs = Vec::with_capacity(MAX_SPRINGS);
        for _ in 0..MAX_SPRINGS {
            springs.push(Spring::new());
        }
        Self {
            tension: 0.5,
            damping: 0.4,
            feedback: 0.5,
            drive: 0.0,
            spring_count: DEFAULT_SPRING_COUNT as f32,
            mix: 0.5,
            springs,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            smoothed_mix: 0.5,
            smoothed_tension: 0.5,
            smoothed_drive: 0.0,
            smoother_initialized: false,
        }
    }
}

/// Maximum feedback amount to guarantee loop stability.
const MAX_FEEDBACK: f32 = 0.95;
/// Maximum one-pole low-pass damping coefficient scale at reference sample rate.
const MAX_DAMPING_SCALE: f32 = 0.7;
/// Maximum all-pass dispersion coefficient scale at reference sample rate.
const MAX_DISPERSION_SCALE: f32 = 0.7;
/// Drive saturation slope multiplier.
const DRIVE_SLOPE: f32 = 4.0;

impl SpringReverbNode {
    /// Compute per-spring base delay in seconds.
    #[inline]
    #[must_use]
    fn base_delay_for_spring(spring_idx: usize, tension: f32) -> f32 {
        // Each spring has a slightly different length, producing a richer sound.
        let offsets = [0.015, 0.025, 0.037, 0.019, 0.031, 0.043];
        let tension_scale = [0.020, 0.015, 0.010, 0.018, 0.012, 0.008];
        let idx = spring_idx.min(MAX_SPRINGS - 1);
        offsets[idx] + tension * tension_scale[idx]
    }

    /// Process a single spring and return its output sample.
    #[inline(always)]
    fn process_spring(
        spring: &mut Spring,
        input: f32,
        delay_int: usize,
        frac: f32,
        lp_coeff: f32,
        feedback: f32,
        dispersion_coeff: f32,
    ) -> f32 {
        let buf_len = spring.buffer.len();
        let wp = spring.write_pos;

        // Read from delay line with fractional linear interpolation (division-free wrap).
        let rp0 = if wp >= delay_int {
            wp - delay_int
        } else {
            wp + buf_len - delay_int
        };
        let rp1 = if rp0 == 0 { buf_len - 1 } else { rp0 - 1 };
        let delayed = spring.buffer[rp0] + frac * (spring.buffer[rp1] - spring.buffer[rp0]);

        // Dispersion: chain of 4 first-order all-pass filters.
        // Each stage: y = -c*x + state; state = c*y + x
        let [mut ap0, mut ap1, mut ap2, mut ap3] = spring.ap_state;
        let y0 = (-dispersion_coeff).fast_mul_add(delayed, ap0);
        ap0 = dispersion_coeff.fast_mul_add(y0, delayed);
        let y1 = (-dispersion_coeff).fast_mul_add(y0, ap1);
        ap1 = dispersion_coeff.fast_mul_add(y1, y0);
        let y2 = (-dispersion_coeff).fast_mul_add(y1, ap2);
        ap2 = dispersion_coeff.fast_mul_add(y2, y1);
        let y3 = (-dispersion_coeff).fast_mul_add(y2, ap3);
        ap3 = dispersion_coeff.fast_mul_add(y3, y2);
        spring.ap_state = [ap0, ap1, ap2, ap3];
        let disp = if y3.is_finite() { y3 } else { 0.0 };

        // Sample-rate-invariant one-pole low-pass damping.
        spring.lp_state += lp_coeff * (disp - spring.lp_state);
        let filtered = if spring.lp_state.is_finite() {
            spring.lp_state
        } else {
            spring.lp_state = 0.0;
            0.0
        };

        // Write to delay line: input + feedback.
        let next_val = input + filtered * feedback;
        spring.buffer[wp] = if next_val.is_finite() { next_val } else { 0.0 };
        let next_wp = wp + 1;
        spring.write_pos = if next_wp >= buf_len { 0 } else { next_wp };

        filtered
    }

    /// Reset all spring state without changing parameters.
    pub fn reset_impl(&mut self) {
        for s in &mut self.springs {
            s.reset();
        }
        self.smoother_initialized = false;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(
        &mut self,
    ) -> Option<alloc::vec::Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.mix <= 0.0 {
            return 0;
        }
        let sr = self.sample_rate.max(1.0);
        let base_delay = (Self::base_delay_for_spring(2, self.tension.clamp(0.0, 1.0)) * sr)
            .fast_round()
            .max(1.0) as u32;
        let fb = self.feedback.clamp(0.0, MAX_FEEDBACK);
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

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "springs" | "num_springs" => {
                    self.spring_count = v.clamp(1.0, MAX_SPRINGS as f32);
                }
                "decay" => {
                    self.feedback = v.clamp(0.0, MAX_FEEDBACK);
                }
                "damp" => {
                    self.damping = v.clamp(0.0, 1.0);
                }
                _ => {}
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "springs" | "num_springs" => Some(crate::graph::DataValue::Control(self.spring_count)),
            "decay" => Some(crate::graph::DataValue::Control(self.feedback)),
            "damp" => Some(crate::graph::DataValue::Control(self.damping)),
            _ => None,
        }
    }
}

struct SpringBlockParams {
    lp_coeff: f32,
    dispersion_coeff: f32,
    pan_l: [f32; MAX_SPRINGS],
    pan_r: [f32; MAX_SPRINGS],
    has_drive: bool,
    drive_amount: f32,
    inv_drive_norm: f32,
}

impl SpringReverbNode {
    #[must_use]
    fn compute_block_params(&self, num_springs: usize) -> SpringBlockParams {
        let sr_ratio = crate::constants::DEFAULT_SAMPLE_RATE / self.sample_rate.max(1.0);
        let pole_ref = (self.damping * MAX_DAMPING_SCALE).clamp(0.0, MAX_DAMPING_SCALE);
        let lp_coeff = if pole_ref <= 1e-6 {
            1.0
        } else if (sr_ratio - 1.0).abs() < 1e-5 {
            1.0 - pole_ref
        } else {
            1.0 - crate::fast_math::fast_exp(sr_ratio * libm::logf(pole_ref))
        };

        let disp_ref = (self.tension * MAX_DISPERSION_SCALE).clamp(0.0, MAX_DISPERSION_SCALE);
        let dispersion_coeff = if disp_ref <= 1e-6 {
            0.0
        } else if (sr_ratio - 1.0).abs() < 1e-5 {
            disp_ref
        } else {
            crate::fast_math::fast_exp(sr_ratio * libm::logf(disp_ref))
        };

        let mut pan_l = [1.0_f32; MAX_SPRINGS];
        let mut pan_r = [1.0_f32; MAX_SPRINGS];
        if num_springs > 1 {
            let mut sum_sq = 0.0_f32;
            let step = 2.0 / (num_springs - 1) as f32;
            for s_idx in 0..num_springs {
                let p = -1.0 + (s_idx as f32 * step);
                let angle = (p + 1.0) * core::f32::consts::FRAC_PI_4;
                let gl = crate::fast_math::fast_cos(angle);
                let gr = crate::fast_math::fast_sin(angle);
                pan_l[s_idx] = gl;
                pan_r[s_idx] = gr;
                sum_sq += gl * gl;
            }
            let inv_norm = 1.0 / sum_sq.fast_sqrt().max(1e-6);
            for s_idx in 0..num_springs {
                pan_l[s_idx] *= inv_norm;
                pan_r[s_idx] *= inv_norm;
            }
        }

        let has_drive = self.drive >= 0.001;
        let drive_amount = 1.0 + self.drive * DRIVE_SLOPE;
        let inv_drive_norm = if has_drive {
            1.0 / crate::fast_math::fast_tanh(drive_amount).max(1e-6)
        } else {
            1.0
        };

        SpringBlockParams {
            lp_coeff,
            dispersion_coeff,
            pan_l,
            pan_r,
            has_drive,
            drive_amount,
            inv_drive_norm,
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: SpringReverbNodeInputs,
        outputs: &mut SpringReverbNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        let channels = context.channels;

        self.tension = inputs.tension.base().clamp(0.0, 1.0);
        self.damping = inputs.damping.base().clamp(0.0, 1.0);
        self.feedback = inputs.feedback.base().clamp(0.0, MAX_FEEDBACK);
        self.drive = inputs.drive.base().clamp(0.0, 1.0);
        self.spring_count = inputs.spring_count.base().clamp(1.0, MAX_SPRINGS as f32);
        self.mix = inputs.mix.base().clamp(0.0, 1.0);

        let mut output = pool.get_audio_buffer_zeroed(frames, channels);
        let out_channels = output.channels;
        let actual_frames = frames.min(output.frames());
        let out_raw = output.as_raw_mut();
        let num_springs = (self.spring_count as usize).clamp(1, MAX_SPRINGS);
        let bp = self.compute_block_params(num_springs);

        if let Some(ref mut buf) = inputs.r#in {
            buf.bake_gain();
        }
        let in_slice = inputs.r#in.as_ref().map(|buf| {
            const ZERO_FRAMES: usize = 0;
            let in_channels = buf.channels;
            let in_raw = buf.as_raw();
            let available_frames = in_raw.len().checked_div(in_channels).unwrap_or(ZERO_FRAMES);
            (in_raw, in_channels, available_frames)
        });

        let target_mix = self.mix;
        let target_tension = self.tension;
        let target_drive = self.drive;
        if !self.smoother_initialized {
            self.smoothed_mix = target_mix;
            self.smoothed_tension = target_tension;
            self.smoothed_drive = target_drive;
            self.smoother_initialized = true;
        }
        let smooth_alpha = (1.0
            - crate::fast_math::fast_exp(-1.0 / (0.0025 * self.sample_rate.max(1000.0))))
        .clamp(0.0, 1.0);
        let tension_alpha = (1.0
            - crate::fast_math::fast_exp(-1.0 / (0.035 * self.sample_rate.max(1000.0))))
        .clamp(0.0, 1.0);

        let mut cached_tension = -1.0_f32;
        let mut cached_drive = -1.0_f32;
        let mut cur_has_drive = bp.has_drive;
        let mut cur_drive_amount = bp.drive_amount;
        let mut cur_inv_drive_norm = bp.inv_drive_norm;
        let mut spring_delay_ints = [1usize; MAX_SPRINGS];
        let mut spring_delay_fracs = [0.0f32; MAX_SPRINGS];

        for i in 0..actual_frames {
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
            self.smoothed_tension += tension_alpha * (target_tension - self.smoothed_tension);
            self.smoothed_drive += smooth_alpha * (target_drive - self.smoothed_drive);
            let mix = self.smoothed_mix;
            let dry_gain = 1.0 - mix;
            let cur_tension = self.smoothed_tension;
            let cur_drive = self.smoothed_drive;
            if (cur_drive - cached_drive).abs() > 1e-6 {
                cached_drive = cur_drive;
                cur_has_drive = cur_drive >= 0.001;
                cur_drive_amount = 1.0 + cur_drive * DRIVE_SLOPE;
                cur_inv_drive_norm = if cur_has_drive {
                    1.0 / crate::fast_math::fast_tanh(cur_drive_amount).max(1e-6)
                } else {
                    1.0
                };
            }
            if (cur_tension - cached_tension).abs() > 1e-6 {
                cached_tension = cur_tension;
                for s_idx in 0..num_springs {
                    let buf_len = self.springs[s_idx].buffer.len();
                    let delay_samples =
                        Self::base_delay_for_spring(s_idx, cur_tension) * self.sample_rate;
                    let delay_clamped = delay_samples.clamp(1.0, (buf_len - 2) as f32);
                    let d_int = delay_clamped as usize;
                    spring_delay_ints[s_idx] = d_int;
                    spring_delay_fracs[s_idx] = delay_clamped - (d_int as f32);
                }
            }
            let (in_l, in_r) = if let Some((in_raw, in_channels, available_frames)) = in_slice {
                let l = if i < available_frames && in_channels > 0 {
                    in_raw[i * in_channels]
                } else {
                    0.0
                };
                let r = if i < available_frames && in_channels > 1 {
                    in_raw[i * in_channels + 1]
                } else {
                    l
                };
                (l, r)
            } else {
                (0.0, 0.0)
            };

            let mid = f32::midpoint(in_l, in_r);
            let input_mono = if cur_has_drive {
                crate::fast_math::fast_tanh(mid * cur_drive_amount) * cur_inv_drive_norm
            } else {
                mid
            };

            let mut wet_l = 0.0_f32;
            let mut wet_r = 0.0_f32;
            for s_idx in 0..num_springs {
                let spring_out = Self::process_spring(
                    &mut self.springs[s_idx],
                    input_mono,
                    spring_delay_ints[s_idx],
                    spring_delay_fracs[s_idx],
                    bp.lp_coeff,
                    self.feedback,
                    bp.dispersion_coeff,
                );
                wet_l += spring_out * bp.pan_l[s_idx];
                wet_r += spring_out * bp.pan_r[s_idx];
            }

            if out_channels > 0 {
                out_raw[i * out_channels] = in_l * dry_gain + wet_l * mix;
                if out_channels > 1 {
                    out_raw[i * out_channels + 1] = in_r * dry_gain + wet_r * mix;
                }
            }
        }

        if let Some(buf) = inputs.r#in {
            pool.return_audio_buffer(buf);
        }

        outputs.set_out(output, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    /// Block size for all spring reverb tests (within `MAX_FRAMES=256` limit).
    const TEST_BLOCK: usize = 128;

    /// Helper: process one block through the spring reverb with given parameters.
    fn process_spring_reverb(
        node: &mut SpringReverbNode,
        input_data: &[f32],
        channels: usize,
        frames: usize,
    ) -> Vec<f32> {
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, channels, 0);

        let audio_in = crate::graph::AudioBuffer::from_pooled(
            crate::buffer_pool::PooledBuffer::new(input_data.to_vec()),
            channels,
        );
        let inputs = DataBatch::new(alloc::vec![DataValue::Audio(audio_in)]);
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        outputs[0].as_audio().unwrap().as_raw().to_vec()
    }

    /// Helper: process multiple blocks, collecting all output into a single Vec.
    /// The impulse (if any) is in the first block only.
    fn process_spring_reverb_multiblock(
        node: &mut SpringReverbNode,
        num_blocks: usize,
        channels: usize,
    ) -> Vec<f32> {
        let mut all_output = Vec::new();
        for block_idx in 0..num_blocks {
            let mut input = vec![0.0f32; TEST_BLOCK * channels];
            if block_idx == 0 {
                input[0] = 1.0; // Impulse at sample 0
                if channels > 1 {
                    input[1] = 1.0;
                }
            }
            let raw = process_spring_reverb(node, &input, channels, TEST_BLOCK);
            all_output.extend_from_slice(&raw);
        }
        all_output
    }

    #[test]
    fn test_spring_reverb_produces_output() {
        let mut node = SpringReverbNode::default();
        // Process multiple blocks to let the delay line ring
        let raw = process_spring_reverb_multiblock(&mut node, 16, 2);
        let max_amp = raw.iter().fold(0.0f32, |a, &s| a.max(s.abs()));
        assert!(
            max_amp > 0.0,
            "Spring reverb should produce output on impulse, max_amp: {max_amp}"
        );
    }

    #[test]
    fn test_spring_reverb_silence_in_silence_out() {
        let mut node = SpringReverbNode {
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let input = vec![0.0f32; TEST_BLOCK * 2];
        let raw = process_spring_reverb(&mut node, &input, 2, TEST_BLOCK);
        for (i, &s) in raw.iter().enumerate() {
            assert!(
                s.abs() < 1e-6,
                "Silence in → silence out, got {s} at index {i}"
            );
        }
    }

    #[test]
    fn test_spring_reverb_tension_changes_output() {
        let mut node_low = SpringReverbNode {
            tension: 0.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let raw_low = process_spring_reverb_multiblock(&mut node_low, 16, 1);

        let mut node_high = SpringReverbNode {
            tension: 1.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let raw_high = process_spring_reverb_multiblock(&mut node_high, 16, 1);

        let diff: f32 = raw_low
            .iter()
            .zip(raw_high.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(
            diff > 1e-4,
            "Different tension should produce different output, diff: {diff}"
        );
    }

    #[test]
    fn test_spring_reverb_damping_changes_output() {
        let mut node_low = SpringReverbNode {
            damping: 0.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let raw_low = process_spring_reverb_multiblock(&mut node_low, 16, 1);

        let mut node_high = SpringReverbNode {
            damping: 1.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let raw_high = process_spring_reverb_multiblock(&mut node_high, 16, 1);

        let differs = raw_low
            .iter()
            .zip(raw_high.iter())
            .any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(differs, "Different damping should produce different output");
    }

    #[test]
    fn test_spring_reverb_drive_saturates() {
        // Use a moderate amplitude so tanh saturation is clearly visible.
        // Unit impulse maps to ~1.0 for both clean and driven (tanh(5.0)≈1.0).
        let mut input = vec![0.0f32; TEST_BLOCK];
        input[0] = 0.3;

        let mut node_clean = SpringReverbNode {
            drive: 0.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let mut node_driven = SpringReverbNode {
            drive: 1.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };

        // Process multiple blocks to let the signal propagate through the delay.
        let mut raw_clean = Vec::new();
        let mut raw_driven = Vec::new();
        for block_idx in 0..16 {
            let block_input = if block_idx == 0 {
                input.clone()
            } else {
                vec![0.0f32; TEST_BLOCK]
            };
            raw_clean.extend_from_slice(&process_spring_reverb(
                &mut node_clean,
                &block_input,
                1,
                TEST_BLOCK,
            ));
            raw_driven.extend_from_slice(&process_spring_reverb(
                &mut node_driven,
                &block_input,
                1,
                TEST_BLOCK,
            ));
        }

        let differs = raw_clean
            .iter()
            .zip(raw_driven.iter())
            .any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(differs, "Drive should change the output");
    }

    #[test]
    fn test_spring_reverb_mix_zero_is_dry() {
        let input: Vec<f32> = (0..TEST_BLOCK)
            .map(|i| libm::sinf(i as f32 * 0.1) * 0.5)
            .collect();

        let mut node = SpringReverbNode {
            mix: 0.0,
            ..SpringReverbNode::default()
        };
        let raw = process_spring_reverb(&mut node, &input, 1, TEST_BLOCK);

        for (i, (&out, &inp)) in raw.iter().zip(input.iter()).enumerate() {
            assert!(
                (out - inp).abs() < 1e-5,
                "Mix=0 should produce dry signal at {i}: got {out}, expected {inp}"
            );
        }
    }

    #[test]
    fn test_spring_reverb_output_is_finite() {
        let mut node = SpringReverbNode {
            feedback: 0.9,
            drive: 0.8,
            ..SpringReverbNode::default()
        };
        let raw = process_spring_reverb_multiblock(&mut node, 16, 1);
        for (i, &s) in raw.iter().enumerate() {
            assert!(s.is_finite(), "Sample {i} is not finite: {s}");
        }
    }

    #[test]
    fn test_spring_reverb_spring_count_changes_output() {
        let mut node1 = SpringReverbNode {
            spring_count: 1.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let raw1 = process_spring_reverb_multiblock(&mut node1, 16, 1);

        let mut node6 = SpringReverbNode {
            spring_count: 6.0,
            mix: 1.0,
            ..SpringReverbNode::default()
        };
        let raw6 = process_spring_reverb_multiblock(&mut node6, 16, 1);

        let differs = raw1
            .iter()
            .zip(raw6.iter())
            .any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(
            differs,
            "Different spring count should produce different output"
        );
    }

    #[test]
    fn test_spring_reverb_set_parameter_aliases() {
        let mut node = SpringReverbNode::default();
        node.set_parameter("springs", DataValue::Control(5.0));
        assert!((node.spring_count - 5.0).abs() < 1e-5);
        node.set_parameter("num_springs", DataValue::Control(2.0));
        assert!((node.spring_count - 2.0).abs() < 1e-5);
    }

    #[test]
    fn test_spring_reverb_feedback_decay() {
        // Process many blocks to accumulate output over 0.5s (~172 blocks of 128).
        let num_blocks = 172;
        let mut node = SpringReverbNode {
            mix: 1.0,
            feedback: 0.5,
            ..SpringReverbNode::default()
        };
        let raw = process_spring_reverb_multiblock(&mut node, num_blocks, 1);
        let total_samples = raw.len();

        // Energy in early vs late portion should decay.
        let early_end = total_samples / 4;
        let late_start = 3 * total_samples / 4;

        let early_rms: f32 =
            libm::sqrtf(raw[..early_end].iter().map(|x| x * x).sum::<f32>() / early_end as f32);
        let late_rms: f32 = libm::sqrtf(
            raw[late_start..].iter().map(|x| x * x).sum::<f32>()
                / (total_samples - late_start) as f32,
        );

        assert!(
            early_rms > late_rms || (early_rms < 1e-6 && late_rms < 1e-6),
            "Early RMS ({early_rms}) should be > late RMS ({late_rms})"
        );
    }

    #[test]
    fn test_spring_reverb_reset() {
        let mut node = SpringReverbNode::default();
        let mut input = vec![0.0f32; TEST_BLOCK];
        input[0] = 1.0;

        // Process once to fill springs.
        drop(process_spring_reverb(&mut node, &input, 1, TEST_BLOCK));
        node.reset_impl();

        // After reset, processing silence should produce silence.
        let silence = vec![0.0f32; TEST_BLOCK];
        let raw = process_spring_reverb(&mut node, &silence, 1, TEST_BLOCK);
        for (i, &s) in raw.iter().enumerate() {
            assert!(
                s.abs() < 1e-6,
                "After reset, should be silent at {i}, got {s}"
            );
        }
    }

    #[test]
    fn test_spring_reverb_stereo_decorrelation() {
        let mut node = SpringReverbNode {
            mix: 1.0,
            feedback: 0.5,
            tension: 0.5,
            damping: 0.5,
            spring_count: 3.0,
            ..SpringReverbNode::default()
        };
        let raw = process_spring_reverb_multiblock(&mut node, 16, 2);
        let mut lr_diff_energy = 0.0_f32;
        for i in 0..raw.len() / 2 {
            let diff = raw[i * 2] - raw[i * 2 + 1];
            lr_diff_energy += diff * diff;
        }

        assert!(
            lr_diff_energy > 0.0001,
            "SpringReverbNode wet output must be decorrelated in stereo (L - R != 0), got diff energy: {lr_diff_energy}"
        );
    }

    #[test]
    fn test_spring_reverb_decay_and_damp_aliases() {
        let mut node = SpringReverbNode::default();
        node.set_parameter("decay", DataValue::Control(0.78));
        assert!(
            (node.feedback - 0.78).abs() < 1e-5,
            "decay alias must update feedback, got {}",
            node.feedback
        );
        assert_eq!(
            node.get_parameter("decay").and_then(|v| v.as_control()),
            Some(0.78)
        );

        node.set_parameter("damp", DataValue::Control(0.65));
        assert!(
            (node.damping - 0.65).abs() < 1e-5,
            "damp alias must update damping, got {}",
            node.damping
        );
        assert_eq!(
            node.get_parameter("damp").and_then(|v| v.as_control()),
            Some(0.65)
        );
    }

    #[test]
    fn test_spring_reverb_sample_rate_invariant_damping() {
        let run_at_sr = |sr: f32| -> f32 {
            let mut node = SpringReverbNode {
                mix: 1.0,
                feedback: 0.75,
                tension: 0.5,
                damping: 0.85,
                spring_count: 3.0,
                ..SpringReverbNode::default()
            };
            let mut pool = AudioBufferPool::new();
            let context = ProcessContext::new(sr, 1, 0);
            let total_frames = (sr * 0.25) as usize;
            let blocks = total_frames / TEST_BLOCK;
            let mut energy = 0.0_f32;
            for b in 0..blocks {
                let mut input = vec![0.0_f32; TEST_BLOCK];
                if b == 0 {
                    let pulse_len = ((sr / 44_100.0).round() as usize).max(1);
                    for s in input.iter_mut().take(pulse_len) {
                        *s = 1.0;
                    }
                }
                let audio_in = crate::graph::AudioBuffer::from_pooled(
                    crate::buffer_pool::PooledBuffer::new(input),
                    1,
                );
                let inputs = DataBatch::new(alloc::vec![DataValue::Audio(audio_in)]);
                let outputs = node.process_buffer(inputs, TEST_BLOCK, &mut pool, &context);
                let out = outputs[0].as_audio().unwrap().as_raw();
                energy += out.iter().map(|x| x * x).sum::<f32>();
            }
            (energy / (blocks * TEST_BLOCK) as f32).sqrt()
        };

        let rms_44k = run_at_sr(44_100.0);
        let rms_88k = run_at_sr(88_200.0);
        let ratio_db = 20.0 * (rms_88k.max(1e-9) / rms_44k.max(1e-9)).log10();
        assert!(
            ratio_db.abs() <= 2.5,
            "SpringReverbNode tail RMS must be consistent across 44.1 kHz ({rms_44k:.5}) and 88.2 kHz ({rms_88k:.5}), diff = {ratio_db:+.2} dB"
        );
    }
}
