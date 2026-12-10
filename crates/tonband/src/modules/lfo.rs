use core::f32::consts::PI;

use serde::{Deserialize, Serialize};

#[cfg(feature = "std")]
use crate::graph::SendProducer;
use crate::{
    fast_math::FastMathExt,
    fast_rands::Rand,
    graph::{AudioBufferPool, GraphParameterSmoother, ProcessContext},
};
/// Modes for the Low Frequency Oscillator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LfoMode {
    #[default]
    FreeHz,
    BeatSync,
    Random,
}

use audio_engine_macros::audio_node;

/// A Low Frequency Oscillator node for modulating other parameters.
/// Supports various waveforms and sync modes.
#[derive(Debug)]
#[audio_node]
#[node(name = "LFO", doc = "docs/modules/lfo.md", source)]
#[inputs(
    rate(
        Control,
        Audio,
        min = 0.01,
        max = 20.0,
        default = 1.0,
        unit = "Hz",
        doc = "LFO Rate Hz"
    ),
    depth(Control, Audio, min = 0.0, max = 1.0, default = 1.0, doc = "LFO Depth"),
    shape(
        Control,
        min = 0.0,
        max = 6.0,
        default = 0.0,
        labels = [
            "sine",
            "triangle",
            "square",
            "saw",
            "random",
            "sample_and_hold",
            "smooth_random"
        ],
        doc = "LFO Shape"
    ),
    mode(
        Control,
        min = 0.0,
        max = 2.0,
        default = 0.0,
        labels = ["hz", "sync", "random"],
        doc = "LFO Mode (0=Hz, 1=Sync, 2=Rand)"
    ),
    division(
        Control,
        min = 0.125,
        max = 32.0,
        default = 1.0,
        doc = "LFO Beat Division"
    )
)]
#[outputs(out(Audio, required, doc = "LFO Out"))]
pub struct LfoNode {
    /// Phase accumulator using u64 fixed-point for zero-drift tracking.
    /// Maps [0, 2^64) to [0.0, 1.0) of the waveform cycle.
    pub phase: u64,
    /// The `sample_rate`.
    pub sample_rate: f32,
    /// The `rate`.
    pub rate: f32,
    /// The `depth`.
    pub depth: f32,
    /// The `shape`.
    pub shape: f32,
    /// The `mode`.
    pub mode: f32,
    /// The `division`.
    pub division: f32,

    /// The `rate_smoother`.
    pub rate_smoother: GraphParameterSmoother,
    /// The `depth_smoother`.
    pub depth_smoother: GraphParameterSmoother,
    /// The `shape_smoother`.
    pub shape_smoother: GraphParameterSmoother,
    /// `e_smoother` module.
    pub mode_smoother: GraphParameterSmoother,
    /// The `division_smoother`.
    pub division_smoother: GraphParameterSmoother,
    /// The `last_sh_val`.
    pub last_sh_val: f32,
    /// Whether `SampleAndHold` has drawn its initial cycle value from `rng`.
    pub sh_initialized: bool,
    /// Start target for cubic-interpolated `SmoothRandom` cycle.
    pub smooth_rand_prev: f32,
    /// End target for cubic-interpolated `SmoothRandom` cycle.
    pub smooth_rand_next: f32,
    /// Whether `SmoothRandom` cycle endpoints have been seeded from `rng`.
    pub smooth_rand_initialized: bool,
    /// Whether smoother states have been snapped to initial parameters on block 0.
    pub smoothers_initialized: bool,
    /// The `rng`.
    pub rng: fast_rands::StdRand,
    /// The `producer`.
    #[cfg(feature = "std")]
    pub producer: Option<SendProducer<f32>>,
    /// The `last_processed_abs_sample`.
    pub last_processed_abs_sample: Option<i64>,
    /// The `last_rand_rate_mult`.
    pub last_rand_rate_mult: f32,
}

// SAFETY: producer mutated only via &mut self in process(); no interior mutability exposed.
#[cfg(feature = "std")]
unsafe impl Sync for LfoNode {}

impl LfoNode {
    /// Creates a new LFO node with a producer for waveform visualization.
    #[must_use]
    #[cfg(feature = "std")]
    pub fn new(producer: Option<rtrb::Producer<f32>>) -> Self {
        Self {
            producer: producer.map(crate::graph::SendProducer),
            ..Self::default()
        }
    }
}

impl Clone for LfoNode {
    fn clone(&self) -> Self {
        Self {
            phase: self.phase,
            sample_rate: self.sample_rate,
            shape: self.shape,
            mode: self.mode,
            division: self.division,
            rate: self.rate,
            depth: self.depth,
            rate_smoother: self.rate_smoother.clone(),
            depth_smoother: self.depth_smoother.clone(),
            shape_smoother: self.shape_smoother.clone(),
            mode_smoother: self.mode_smoother.clone(),
            division_smoother: self.division_smoother.clone(),
            last_sh_val: self.last_sh_val,
            sh_initialized: self.sh_initialized,
            smooth_rand_prev: self.smooth_rand_prev,
            smooth_rand_next: self.smooth_rand_next,
            smooth_rand_initialized: self.smooth_rand_initialized,
            smoothers_initialized: self.smoothers_initialized,
            rng: self.rng,
            #[cfg(feature = "std")]
            producer: None,
            last_processed_abs_sample: self.last_processed_abs_sample,
            last_rand_rate_mult: self.last_rand_rate_mult,
        }
    }
}

/// Default PRNG seed for deterministic LFO `Random`, `SampleAndHold`, and `SmoothRandom` waveforms.
const DEFAULT_LFO_RNG_SEED: u64 = 0x1F05_EED0_CAFE_BABE;

impl Default for LfoNode {
    fn default() -> Self {
        Self {
            phase: 0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            rate: 1.0,
            depth: 1.0,
            shape: 0.0,
            mode: 0.0,
            division: 1.0,
            rate_smoother: GraphParameterSmoother::new(1.0),
            depth_smoother: GraphParameterSmoother::new(1.0),
            shape_smoother: GraphParameterSmoother::new(0.0),
            mode_smoother: GraphParameterSmoother::new(0.0),
            division_smoother: GraphParameterSmoother::new(1.0),
            last_sh_val: 0.0,
            sh_initialized: false,
            smooth_rand_prev: 0.0,
            smooth_rand_next: 0.0,
            smooth_rand_initialized: false,
            smoothers_initialized: false,
            rng: fast_rands::StdRand::with_seed(DEFAULT_LFO_RNG_SEED),
            #[cfg(feature = "std")]
            producer: None,
            last_processed_abs_sample: None,
            last_rand_rate_mult: 1.0,
        }
    }
}

impl LfoNode {
    /// Initializes sample rate on the oscillator and all parameter smoothers.
    pub fn activate_impl(&mut self, sr: f64, _max_frames: usize) {
        let sr_f32 = crate::fast_math::positive_f64_to_f32(sr);
        if sr_f32 > 0.0 {
            self.set_smoother_sample_rates(sr_f32);
        }
    }

    fn set_smoother_sample_rates(&mut self, sr_f32: f32) {
        self.sample_rate = sr_f32;
        self.rate_smoother.set_sample_rate(sr_f32);
        self.depth_smoother.set_sample_rate(sr_f32);
        self.shape_smoother.set_sample_rate(sr_f32);
        self.mode_smoother.set_sample_rate(sr_f32);
        self.division_smoother.set_sample_rate(sr_f32);
    }

    /// Returns the oscillator to its freshly-constructed runtime state while
    /// keeping user parameters, the sample rate and the visualizer producer.
    pub fn reset_impl(&mut self) {
        self.phase = 0;
        self.rate_smoother.reset(self.rate);
        self.depth_smoother.reset(self.depth);
        self.shape_smoother.reset(self.shape);
        self.mode_smoother.reset(self.mode);
        self.division_smoother.reset(self.division);
        self.last_sh_val = 0.0;
        self.sh_initialized = false;
        self.smooth_rand_prev = 0.0;
        self.smooth_rand_next = 0.0;
        self.smooth_rand_initialized = false;
        self.smoothers_initialized = false;
        self.rng = fast_rands::StdRand::with_seed(DEFAULT_LFO_RNG_SEED);
        self.last_processed_abs_sample = None;
        self.last_rand_rate_mult = 1.0;
    }

    fn fill_smoothed_param_buf(
        smoother: &mut GraphParameterSmoother,
        param: crate::graph::Param<'_>,
        target: f32,
        frames: usize,
        out: &mut [f32],
    ) {
        smoother.set_target(target);
        smoother.get_smoothed_buffer(None, frames, out);
        if let Some(mod_buf) = param.as_option_slice() {
            for (val, &m) in out.iter_mut().zip(mod_buf.iter()) {
                *val += m;
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: LfoNodeInputs,
        outputs: &mut LfoNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const SR_CHANGE_EPSILON: f32 = 0.1;
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > SR_CHANGE_EPSILON {
            self.set_smoother_sample_rates(ctx_sr);
        }
        self.sample_rate = self.sample_rate.max(1.0);

        let rate_target = inputs.rate.base();
        let depth_target = inputs.depth.base();
        let shape_target = inputs.shape.base();
        let mode_target = inputs.mode.base();
        let division_target = inputs.division.base();
        if !self.smoothers_initialized {
            self.rate_smoother.reset(rate_target);
            self.depth_smoother.reset(depth_target);
            self.division_smoother.reset(division_target);
            self.smoothers_initialized = true;
        }

        let mut rate_buf = pool.get_audio_buffer(frames, 1);
        Self::fill_smoothed_param_buf(
            &mut self.rate_smoother,
            inputs.rate,
            rate_target,
            frames,
            rate_buf.as_raw_mut(),
        );
        let mut depth_buf = pool.get_audio_buffer(frames, 1);
        Self::fill_smoothed_param_buf(
            &mut self.depth_smoother,
            inputs.depth,
            depth_target,
            frames,
            depth_buf.as_raw_mut(),
        );

        let mut shape_buf = pool.get_audio_buffer(frames, 1);
        let discrete_shape = shape_target.fast_round();
        self.shape_smoother.reset(discrete_shape);
        self.mode_smoother.reset(mode_target.fast_round());
        shape_buf.as_raw_mut().fill(discrete_shape);
        if let Some(mod_buf) = inputs.shape.as_option_slice() {
            for (val, &m) in shape_buf.as_raw_mut().iter_mut().zip(mod_buf.iter()) {
                *val = (*val + m).fast_round();
            }
        }

        let mut out_buf = pool.get_audio_buffer(frames, channels);
        let out_raw = out_buf.as_raw_mut();
        let sample_rate_inv = 1.0 / self.sample_rate;
        let mode_enum = match mode_target.fast_round() as i32 {
            1 => LfoMode::BeatSync,
            2 => LfoMode::Random,
            _ => LfoMode::FreeHz,
        };

        #[cfg(feature = "simd")]
        let i = if mode_enum == LfoMode::FreeHz
            && discrete_shape as i32 <= 3
            && shape_buf
                .as_raw()
                .iter()
                .all(|&s| s.fast_round() as i32 <= 3)
        {
            self.process_simd(
                (frames, channels, sample_rate_inv),
                (rate_buf.as_raw(), depth_buf.as_raw(), shape_buf.as_raw()),
                (rate_target, depth_target, discrete_shape),
                out_raw,
                context,
            )
        } else {
            0
        };
        #[cfg(not(feature = "simd"))]
        let i = 0;

        self.process_scalar(
            i,
            (frames, channels, sample_rate_inv),
            (
                rate_buf.as_raw(),
                depth_buf.as_raw(),
                shape_buf.as_raw(),
                rate_target,
                depth_target,
                discrete_shape,
                division_target,
            ),
            out_raw,
            context,
            mode_enum,
        );

        pool.return_audio_buffer(rate_buf);
        pool.return_audio_buffer(depth_buf);
        pool.return_audio_buffer(shape_buf);
        #[cfg(feature = "std")]
        self.send_to_producer(&out_buf);
        outputs.set_out(out_buf, pool);
    }
}

/// Scale factor for converting between f64 [0, 1) and u64 [0, 2^64) in unit tests.
#[cfg(test)]
use crate::constants::U64_PHASE_SCALE;

impl LfoNode {
    /// Convert the u64 phase to an f32 in [0.0, 1.0) for waveform evaluation.
    #[inline]
    const fn phase_to_f32(phase: u64) -> f32 {
        crate::fast_math::phase_u64_to_unit_f32(phase)
    }

    /// Convert an f64 phase ratio in [0.0, 1.0) to a u64 phase accumulator.
    #[cfg(test)]
    #[inline]
    fn f64_to_phase(ratio: f64) -> u64 {
        let wrapped = ratio - libm::floor(ratio);
        let positive = if wrapped < 0.0 {
            wrapped + 1.0
        } else {
            wrapped
        };
        (positive * U64_PHASE_SCALE) as u64
    }

    /// Compute the u64 phase increment for a given rate and sample rate.
    #[cfg(test)]
    #[inline]
    fn phase_increment(rate: f32, sample_rate_inv: f32) -> u64 {
        crate::fast_math::hz_to_phase_inc_u64(rate, sample_rate_inv)
    }

    #[cfg(feature = "simd")]
    fn process_simd(
        &mut self,
        (frames, channels, _sample_rate_inv): (usize, usize, f32),
        (rate_slice, depth_slice, shape_slice): (&[f32], &[f32], &[f32]),
        (rate_target, depth_target, shape_target): (f32, f32, f32),
        out_raw: &mut [f32],
        context: &ProcessContext<'_>,
    ) -> usize {
        use wide::f32x8;
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(self.sample_rate);
        let target_inc_u64 = sr_scale.hz_to_inc_u64(rate_target);
        let mut i = 0;
        let v_zero = f32x8::splat(0.0);
        let v_one = f32x8::splat(1.0);
        let v_neg_one = f32x8::splat(-1.0);
        let v_two = f32x8::splat(2.0);
        let v_four = f32x8::splat(4.0);
        let v_point_five = f32x8::splat(0.5);
        let v_two_pi = f32x8::splat(2.0 * PI);
        while i + 8 <= frames {
            let mut r = [0.0; 8];
            let mut d = [0.0; 8];
            let mut s = [0.0; 8];
            for k in 0..8 {
                r[k] = rate_slice.get(i + k).copied().unwrap_or(rate_target);
                d[k] = depth_slice.get(i + k).copied().unwrap_or(depth_target);
                s[k] = shape_slice.get(i + k).copied().unwrap_or(shape_target);
            }
            let d_vec = f32x8::from(d);
            let s_vec = f32x8::from(s);
            // Build per-sample u64 phase values for SIMD f32 evaluation
            let mut phases_f32 = [0.0_f32; 8];
            let mut running_phase = self.phase;
            for k in 0..8 {
                phases_f32[k] = Self::phase_to_f32(running_phase);
                let inc_u64 = sr_scale.hz_to_inc_u64(r[k]);
                running_phase = running_phase.wrapping_add(inc_u64);
            }
            let phases = f32x8::from(phases_f32);
            let val_sine = crate::fast_math::fast_sin_f32x8(phases * v_two_pi);
            let mask_half = phases.simd_lt(v_point_five);
            let val_tri =
                mask_half.select(phases * v_four - v_one, f32x8::splat(3.0) - phases * v_four);
            let val_sqr = mask_half.select(v_one, v_neg_one);
            let val_saw = phases * v_two - v_one;
            let shape_idx = s_vec.round();
            let res = shape_idx.simd_eq(v_zero).select(
                val_sine,
                shape_idx
                    .simd_eq(v_one)
                    .select(val_tri, shape_idx.simd_eq(v_two).select(val_sqr, val_saw)),
            );
            let final_val: [f32; 8] = (res * d_vec).into();
            for (k, val) in final_val.iter().enumerate() {
                let fs = (i + k) * channels;
                for ch in 0..channels {
                    if fs + ch < out_raw.len() {
                        out_raw[fs + ch] = *val;
                    }
                }
            }
            // Advance phase using u64 wrapping arithmetic (zero drift)
            self.phase = running_phase;
            // Drift Correction: Re-align with absolute transport position if possible.
            if context.transport.playing {
                let current_abs = context
                    .transport
                    .position_samples
                    .wrapping_add((i + 8) as i64);
                self.phase = (current_abs as u64).wrapping_mul(target_inc_u64);
            }
            i += 8;
        }
        i
    }

    #[inline]
    fn process_scalar(
        &mut self,
        start_idx: usize,
        (frames, channels, _sample_rate_inv): (usize, usize, f32),
        (
            rate_slice,
            depth_slice,
            shape_slice,
            rate_target,
            depth_target,
            shape_target,
            division_target,
        ): (&[f32], &[f32], &[f32], f32, f32, f32, f32),
        out_raw: &mut [f32],
        context: &ProcessContext<'_>,
        mode: LfoMode,
    ) {
        const MAX_LFO_SHAPE_ROUND_BOUND: f32 = 6.5;
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(self.sample_rate);
        let mut i = start_idx;
        while i < frames {
            let cur_rate_base = rate_slice.get(i).copied().unwrap_or(rate_target);
            let cur_depth = depth_slice.get(i).copied().unwrap_or(depth_target);
            let raw_shape = shape_slice.get(i).copied().unwrap_or(shape_target);
            let cur_shape = if raw_shape.is_finite()
                && (0.0..=MAX_LFO_SHAPE_ROUND_BOUND).contains(&raw_shape)
            {
                crate::data_model::LfoShape::from_f32(raw_shape)
            } else {
                crate::logging::warn!(
                    "LfoNode: unexpected shape value {raw_shape}, defaulting to Sine"
                );
                Some(crate::data_model::LfoShape::Sine)
            }
            .unwrap_or(crate::data_model::LfoShape::Sine);

            let cur_rate =
                self.compute_effective_rate(cur_rate_base, division_target, mode, context);
            let phase_inc = sr_scale.hz_to_inc_u64(cur_rate);

            if mode == LfoMode::BeatSync && context.transport.playing {
                let current_abs = context.transport.position_samples.wrapping_add(i as i64);
                self.phase = (current_abs as u64).wrapping_mul(phase_inc);
            }

            let t = Self::phase_to_f32(self.phase);
            let raw = self.evaluate_waveform_shape(cur_shape, t);
            let val = raw * cur_depth;

            for ch in 0..channels {
                if i * channels + ch < out_raw.len() {
                    out_raw[i * channels + ch] = val;
                }
            }

            let next_phase = self.phase.wrapping_add(phase_inc);
            if next_phase < self.phase {
                self.handle_phase_wrap(mode);
            }
            self.phase = next_phase;
            i += 1;
        }
    }

    /// Computes the effective LFO rate based on the current mode.
    #[inline]
    fn compute_effective_rate(
        &self,
        base_rate: f32,
        division: f32,
        mode: LfoMode,
        context: &ProcessContext<'_>,
    ) -> f32 {
        match mode {
            LfoMode::BeatSync => {
                let bps = context.transport.bpm / 60.0;
                bps / division.max(0.001)
            }
            LfoMode::Random => base_rate * self.last_rand_rate_mult,
            LfoMode::FreeHz => base_rate,
        }
    }

    /// Generates a random bipolar value in [-1.0, 1.0].
    fn random_bipolar(&mut self) -> f32 {
        (self.rng.next() as u32) as f32 / 4_294_967_295.0 * 2.0 - 1.0
    }

    /// Evaluates the selected waveform shape at the given phase.
    fn evaluate_waveform_shape(&mut self, shape: crate::data_model::LfoShape, t: f32) -> f32 {
        const SMOOTHSTEP_LINEAR: f32 = 3.0;
        const SMOOTHSTEP_CUBIC: f32 = 2.0;
        match shape {
            crate::data_model::LfoShape::Sine => crate::fast_math::fast_sin(t * 2.0 * PI),
            crate::data_model::LfoShape::Triangle => {
                if t < 0.5 {
                    4.0 * t - 1.0
                } else {
                    3.0 - 4.0 * t
                }
            }
            crate::data_model::LfoShape::Square => {
                if t < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            crate::data_model::LfoShape::Saw => 2.0 * t - 1.0,
            crate::data_model::LfoShape::Random => self.random_bipolar(),
            crate::data_model::LfoShape::SampleAndHold => {
                if !self.sh_initialized {
                    self.last_sh_val = self.random_bipolar();
                    self.sh_initialized = true;
                }
                self.last_sh_val
            }
            crate::data_model::LfoShape::SmoothRandom => {
                if !self.smooth_rand_initialized {
                    self.smooth_rand_prev = self.random_bipolar();
                    self.smooth_rand_next = self.random_bipolar();
                    self.smooth_rand_initialized = true;
                }
                let tc = t.clamp(0.0, 1.0);
                let w = tc * tc * (SMOOTHSTEP_LINEAR - SMOOTHSTEP_CUBIC * tc);
                self.smooth_rand_prev + (self.smooth_rand_next - self.smooth_rand_prev) * w
            }
        }
    }

    /// Handles phase wrap-around: triggers S&H, advances `SmoothRandom` target, and picks new random rate multiplier.
    fn handle_phase_wrap(&mut self, mode: LfoMode) {
        self.last_sh_val = self.random_bipolar();
        self.sh_initialized = true;
        if self.smooth_rand_initialized {
            self.smooth_rand_prev = self.smooth_rand_next;
            self.smooth_rand_next = self.random_bipolar();
        }
        if mode == LfoMode::Random {
            self.last_rand_rate_mult =
                0.5 + ((self.rng.next() as u32) as f32 / 4_294_967_295.0) * 1.5;
        }
    }

    #[cfg(feature = "std")]
    fn send_to_producer(&mut self, out_buf: &crate::graph::AudioBuffer) {
        if let Some(send_prod) = self.producer.as_mut() {
            let count = out_buf.frames();
            if count > 0
                && let Ok(mut chunk) = send_prod.0.write_chunk(count)
            {
                let (first, second) = chunk.as_mut_slices();
                let first_len = first.len();
                for (i, val) in first.iter_mut().enumerate() {
                    *val = out_buf.get(i, 0).unwrap_or(0.0);
                }
                if first_len < count {
                    for (i, val) in second.iter_mut().enumerate() {
                        *val = out_buf.get(first_len + i, 0).unwrap_or(0.0);
                    }
                }
                chunk.commit_all();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    /// Block size used by the reset regression test.
    const RESET_TEST_FRAMES: usize = 4096;
    /// Blocks rendered per pass: more than one full 1 Hz cycle at 44.1 kHz, so
    /// the phase wraps and the RNG, S&H value and random rate multiplier move.
    const RESET_TEST_BLOCKS: usize = 12;
    /// Sample rate used by the reset regression test.
    const RESET_TEST_SAMPLE_RATE: f32 = 44100.0;
    /// Random mode, whose rate multiplier is re-drawn from the RNG on every wrap.
    const RANDOM_MODE: f32 = 2.0;
    /// Shared RNG seed so the reset and fresh instances draw identical values.
    const RESET_TEST_RNG_SEED: u64 = 0x5EED;

    /// Renders `RESET_TEST_BLOCKS` blocks in random mode. Smoothed inputs stay at
    /// their defaults so a fresh instance starts from the same smoother targets.
    fn render_lfo_pass(node: &mut LfoNode, pool: &mut AudioBufferPool) -> Vec<f32> {
        let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 1, 0);
        let defaults = LfoNode::default();
        let mut rendered = Vec::new();
        for _ in 0..RESET_TEST_BLOCKS {
            let batch = DataBatch::new(vec![
                DataValue::Control(defaults.rate),
                DataValue::Control(defaults.depth),
                DataValue::Control(defaults.shape),
                DataValue::Control(RANDOM_MODE),
                DataValue::Control(defaults.division),
            ]);
            let outputs = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &context);
            let Some(audio) = outputs[0].as_audio() else {
                panic!("LFO output was not audio: {:?}", outputs[0]);
            };
            rendered.extend_from_slice(audio.as_raw());
        }
        rendered
    }

    #[test]
    fn test_lfo_reset_matches_fresh_instance() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();

        let mut used = LfoNode::default();
        render_lfo_pass(&mut used, &mut pool);
        assert_ne!(
            used.last_rand_rate_mult,
            LfoNode::default().last_rand_rate_mult,
            "warm-up must wrap the phase and re-draw the random rate"
        );

        used.reset();

        // Construction seeds the RNG randomly; pin both to one seed to compare.
        used.rng = fast_rands::StdRand::with_seed(RESET_TEST_RNG_SEED);
        let mut fresh = LfoNode {
            rng: fast_rands::StdRand::with_seed(RESET_TEST_RNG_SEED),
            ..LfoNode::default()
        };
        let after_reset = render_lfo_pass(&mut used, &mut pool);
        let expected = render_lfo_pass(&mut fresh, &mut pool);
        crate::buffer_pool::set_allow_pool_expansion(false);
        assert_eq!(after_reset, expected, "reset LFO must match a fresh one");
    }

    #[test]
    fn test_phase_to_f32_zero() {
        assert_eq!(LfoNode::phase_to_f32(0), 0.0);
    }

    #[test]
    fn test_phase_to_f32_midpoint() {
        // u64::MAX / 2 should map to ~0.5
        let half = u64::MAX / 2;
        let result = LfoNode::phase_to_f32(half);
        assert!(
            (result - 0.5).abs() < 0.01,
            "Midpoint phase should be ~0.5, got {result}"
        );
    }

    #[test]
    fn test_f64_to_phase_roundtrip() {
        // 0.0 should round-trip cleanly
        let phase = LfoNode::f64_to_phase(0.0);
        assert_eq!(phase, 0);

        // A known ratio should approximately roundtrip
        let ratio = 0.25;
        let phase = LfoNode::f64_to_phase(ratio);
        let back = LfoNode::phase_to_f32(phase);
        assert!(
            (back - ratio as f32).abs() < 0.01,
            "Roundtrip failed: {ratio} → {phase} → {back}"
        );
    }

    #[test]
    fn test_f64_to_phase_wraps_values_above_one() {
        // 1.25 should wrap to 0.25
        let phase = LfoNode::f64_to_phase(1.25);
        let result = LfoNode::phase_to_f32(phase);
        assert!(
            (result - 0.25).abs() < 0.01,
            "1.25 should wrap to ~0.25, got {result}"
        );
    }

    #[test]
    fn test_f64_to_phase_handles_negative_input() {
        // -0.25 should wrap to 0.75
        let phase = LfoNode::f64_to_phase(-0.25);
        let result = LfoNode::phase_to_f32(phase);
        assert!(
            (result - 0.75).abs() < 0.01,
            "-0.25 should wrap to ~0.75, got {result}"
        );
    }

    #[test]
    fn test_phase_increment_proportional_to_rate() {
        let sr_inv = 1.0 / 44100.0;
        let inc_1hz = LfoNode::phase_increment(1.0, sr_inv);
        let inc_2hz = LfoNode::phase_increment(2.0, sr_inv);
        // 2 Hz should produce ~2x the increment of 1 Hz
        let ratio = inc_2hz as f64 / inc_1hz as f64;
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "2 Hz increment should be ~2x 1 Hz, got {ratio}x"
        );
    }

    #[test]
    fn test_lfo_node_default_values() {
        let node = LfoNode::default();
        assert_eq!(node.rate, 1.0);
        assert_eq!(node.depth, 1.0);
        assert_eq!(node.shape, 0.0);
        assert_eq!(node.mode, 0.0);
        assert_eq!(node.division, 1.0);
        assert_eq!(node.phase, 0);
    }

    #[test]
    fn test_lfo_phase_to_f32_boundaries() {
        // Phase 0 should map to 0.0
        let val = LfoNode::phase_to_f32(0);
        assert!(val.abs() < 1e-6, "Phase 0 should be ~0.0, got {val}");

        // Midpoint phase should map to ~0.5
        let half = u64::MAX / 2;
        let val = LfoNode::phase_to_f32(half);
        assert!(
            (val - 0.5).abs() < 0.01,
            "Half phase should be ~0.5, got {val}"
        );
    }

    #[test]
    fn test_lfo_f64_to_phase_wrapping() {
        // 0.0 should map to phase 0
        let phase = LfoNode::f64_to_phase(0.0);
        assert_eq!(phase, 0);

        // 1.0 should wrap to 0
        let phase = LfoNode::f64_to_phase(1.0);
        assert_eq!(phase, 0, "Phase of 1.0 should wrap to 0");

        // Negative values should wrap properly
        let phase = LfoNode::f64_to_phase(-0.25);
        let val = LfoNode::phase_to_f32(phase);
        assert!(
            (val - 0.75).abs() < 0.01,
            "Phase of -0.25 should wrap to ~0.75, got {val}"
        );
    }

    #[test]
    fn test_lfo_phase_increment_proportional_to_rate() {
        let sr_inv = 1.0 / 44100.0;
        let inc_1hz = LfoNode::phase_increment(1.0, sr_inv);
        let inc_2hz = LfoNode::phase_increment(2.0, sr_inv);

        // 2 Hz should have roughly double the increment of 1 Hz
        let ratio = inc_2hz as f64 / inc_1hz as f64;
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "2 Hz should be ~2x increment of 1 Hz, ratio={ratio}"
        );

        // Higher sample rate means smaller increment per sample
        let sr_inv_96k = 1.0 / 96000.0;
        let inc_96k = LfoNode::phase_increment(1.0, sr_inv_96k);
        assert!(
            inc_96k < inc_1hz,
            "Higher sample rate should give smaller increment"
        );
    }

    #[test]
    fn test_lfo_mode_enum_from_round() {
        // Mode 0 = FreeHz, 1 = BeatSync, 2 = Random
        assert_eq!(
            match 0i32 {
                1 => LfoMode::BeatSync,
                2 => LfoMode::Random,
                _ => LfoMode::FreeHz,
            },
            LfoMode::FreeHz
        );
        assert_eq!(
            match 1i32 {
                1 => LfoMode::BeatSync,
                2 => LfoMode::Random,
                _ => LfoMode::FreeHz,
            },
            LfoMode::BeatSync
        );
        assert_eq!(
            match 2i32 {
                1 => LfoMode::BeatSync,
                2 => LfoMode::Random,
                _ => LfoMode::FreeHz,
            },
            LfoMode::Random
        );
    }

    #[test]
    fn test_lfo_sh_shape() {
        use crate::data_model::LfoShape;
        let mut node = LfoNode {
            rng: fast_rands::StdRand::with_seed(RESET_TEST_RNG_SEED),
            ..Default::default()
        };
        let initial = node.evaluate_waveform_shape(LfoShape::SampleAndHold, 0.0);
        assert!((-1.0..=1.0).contains(&initial) && node.sh_initialized);
        for &t in &[0.001_f32, 0.02, 0.049, 0.5, 0.99] {
            assert_eq!(
                node.evaluate_waveform_shape(LfoShape::SampleAndHold, t),
                initial,
                "SampleAndHold must hold constant across 100% of cycle (t={t})"
            );
        }
        node.handle_phase_wrap(LfoMode::FreeHz);
        let wrapped = node.evaluate_waveform_shape(LfoShape::SampleAndHold, 0.01);
        assert!((-1.0..=1.0).contains(&wrapped) && (wrapped - initial).abs() > 1e-6);
    }

    #[test]
    fn test_lfo_smooth_random_is_continuous_and_bounded() {
        use crate::data_model::LfoShape;
        let mut node = LfoNode {
            rng: fast_rands::StdRand::with_seed(RESET_TEST_RNG_SEED),
            ..Default::default()
        };
        let v0 = node.evaluate_waveform_shape(LfoShape::SmoothRandom, 0.0);
        let v_mid = node.evaluate_waveform_shape(LfoShape::SmoothRandom, 0.5);
        let v1 = node.evaluate_waveform_shape(LfoShape::SmoothRandom, 1.0);
        assert!((-1.0..=1.0).contains(&v0) && (-1.0..=1.0).contains(&v1));
        assert!(
            (v_mid - f32::midpoint(v0, v1)).abs() < 1e-5,
            "Cubic smoothstep midpoint must equal midpoint of endpoints"
        );
        node.handle_phase_wrap(LfoMode::FreeHz);
        let v_next_start = node.evaluate_waveform_shape(LfoShape::SmoothRandom, 0.0);
        assert!(
            (v_next_start - v1).abs() < 1e-6,
            "SmoothRandom must be C0/C1 continuous across cycle wrap ({v_next_start} vs {v1})"
        );
    }

    #[test]
    fn test_lfo_u64_max_phase_stays_below_one_and_wraps_glitch_free() {
        let max_t = LfoNode::phase_to_f32(u64::MAX);
        assert!(
            max_t < 1.0 && max_t > 0.999_999_8,
            "LfoNode::phase_to_f32(u64::MAX) must be strictly < 1.0, got {max_t:.9}"
        );
        let mut node = LfoNode {
            phase: u64::MAX - (u64::MAX / 200),
            rate: 10.0,
            ..LfoNode::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48_000.0, 1, 0);
        let batch = DataBatch::new(vec![
            DataValue::Control(10.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0), // Sine
            DataValue::Control(0.0), // FreeHz
            DataValue::Control(1.0),
        ]);
        let outputs = node.process_buffer(batch, 64, &mut pool, &ctx);
        let audio = outputs[0].as_audio().expect("LFO audio output");
        let raw = audio.as_raw();
        let max_step = raw
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_step < 0.005,
            "10 Hz Sine LFO wrapping across u64::MAX->0 must be glitch-free, max_step={max_step}"
        );
        outputs.return_to_pool(&mut pool);
    }
}
