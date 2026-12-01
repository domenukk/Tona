use core::{
    f32::consts::PI,
    sync::atomic::{AtomicU32, Ordering},
};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

/// Initial shift register seed for the Turing machine mode.
const INITIAL_TURING_REGISTER: u32 = 0xAAAA_AAAA;
/// Initial LCG PRNG seed for deterministic random generation.
const INITIAL_RNG_STATE: u32 = 123_456_789;

/// `TURING_SHIFT_REGISTER` static variable.
pub static TURING_SHIFT_REGISTER: AtomicU32 = AtomicU32::new(INITIAL_TURING_REGISTER);

/// `RandomMode` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RandomMode {
    #[default]
    SampleAndHold,
    TuringMachine,
    PerlinNoise,
}

/// `RandomState` struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RandomState {
    /// `e` module.
    pub mode: f32,
    // Perlin
    /// The `rate`.
    pub rate: f32,
    // Turing
    /// The `prob`.
    pub prob: f32,
    /// The `length`.
    pub length: f32,
}

impl Default for RandomState {
    fn default() -> Self {
        Self {
            mode: 0.0,
            rate: 1.0,
            prob: 0.0,
            length: 16.0,
        }
    }
}

crate::impl_node_state!(
    RandomState,
    "Random",
    params {
        mode,
        rate,
        prob,
        length
    }
);

/// `RandomNode` struct.
#[audio_node]
#[node(name = "Random", doc = "docs/modules/random.md", source, manual_state)]
#[inputs(
    in_signal(Audio, Control, doc = "Source Signal (S&H)"),
    trig(Audio, Control, doc = "Trigger Signal (S&H/Turing)"),
    prob(Audio, Control, doc = "Probability (0.0-1.0) (Turing)"),
    rate(Audio, Control, doc = "Modulation Rate Hz (Perlin)")
)]
#[outputs(out(Audio, required, doc = "Random CV Output"))]
#[derive(Debug)]
pub struct RandomNode {
    #[parameter(default = 0.0, min = 0.0, max = 2.0, label = "Mode")]
    pub mode: f32,

    #[parameter(default = 16.0, min = 1.0, max = 32.0, label = "Length", unit = "bits")]
    pub length: f32,

    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Probability")]
    pub prob: f32,

    #[parameter(default = 1.0, min = 0.01, max = 1000.0, label = "Rate", unit = "Hz")]
    pub rate: f32,

    // S&H / Trigger shared
    pub last_trig: f32,

    // S&H
    pub held_value: f32,

    // Perlin
    pub perlin_phase: f32,
    pub perlin_current: f32,
    pub perlin_target: f32,

    // Turing
    pub turing_register: u32,
    pub turing_out: f32,

    // PRNG
    pub rng_state: u32,
}

impl Default for RandomNode {
    fn default() -> Self {
        let mut node = Self {
            mode: 0.0,
            length: 16.0,
            prob: 0.0,
            rate: 1.0,
            last_trig: 0.0,
            held_value: 0.0,
            perlin_phase: 0.0,
            perlin_current: 0.0,
            perlin_target: 0.0,
            turing_register: INITIAL_TURING_REGISTER,
            turing_out: 0.0,
            rng_state: INITIAL_RNG_STATE,
        };
        node.perlin_target = node.next_rand_bipolar();
        node
    }
}

impl RandomNode {
    fn next_rand(&mut self) -> f32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);

        (self.rng_state as f32) / (u32::MAX as f32)
    }

    fn next_rand_bipolar(&mut self) -> f32 {
        self.next_rand() * 2.0 - 1.0
    }

    #[inline]
    const fn extract_audio_or_automation(
        val: &crate::graph::DataValue,
    ) -> Option<&crate::graph::AudioBuffer> {
        match val {
            crate::graph::DataValue::Audio(buf) => Some(buf),
            crate::graph::DataValue::Automation(buf) => Some(buf.as_audio_buffer()),
            _ => None,
        }
    }

    #[inline]
    fn sample_buffer_at(
        buf: Option<&crate::graph::AudioBuffer>,
        frame_idx: usize,
        fallback: f32,
    ) -> f32 {
        let Some(b) = buf else {
            return fallback;
        };
        if b.is_silent() {
            return 0.0;
        }
        let ch = b.channels().max(1);
        b.as_raw()
            .get(frame_idx * ch)
            .copied()
            .map(|v| v * b.gain())
            .filter(|v| v.is_finite())
            .unwrap_or(fallback)
    }

    pub(crate) fn process(
        &mut self,
        inputs: RandomNodeInputs,
        outputs: &mut RandomNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;

        // Destructure the inputs so the value is consumed (rather than merely
        // borrowed) inside this function.
        let RandomNodeInputs {
            in_signal,
            trig,
            prob,
            rate,
            ..
        } = inputs;

        let src_connected = in_signal
            .as_ref()
            .is_some_and(|v| !matches!(v, crate::graph::DataValue::None));
        let trig_connected = trig
            .as_ref()
            .is_some_and(|v| !matches!(v, crate::graph::DataValue::None));

        let src_audio = in_signal
            .as_ref()
            .and_then(Self::extract_audio_or_automation);
        let trig_audio = trig.as_ref().and_then(Self::extract_audio_or_automation);
        let prob_audio = prob.as_ref().and_then(Self::extract_audio_or_automation);
        let rate_audio = rate.as_ref().and_then(Self::extract_audio_or_automation);

        let clean_or = |opt: Option<f32>, fallback: f32| -> f32 {
            let fb = if fallback.is_finite() { fallback } else { 0.0 };
            opt.filter(|v| v.is_finite()).unwrap_or(fb)
        };
        let src_val = clean_or(
            in_signal
                .as_ref()
                .and_then(super::super::graph::data_value::DataValue::as_control),
            0.0,
        );
        let trig_val = clean_or(
            trig.as_ref()
                .and_then(super::super::graph::data_value::DataValue::as_control),
            self.last_trig,
        );
        let prob_val = clean_or(
            prob.as_ref()
                .and_then(super::super::graph::data_value::DataValue::as_control),
            self.prob,
        );
        let rate_val = clean_or(
            rate.as_ref()
                .and_then(super::super::graph::data_value::DataValue::as_control),
            self.rate,
        );
        if !self.held_value.is_finite() {
            self.held_value = 0.0;
        }
        if !self.perlin_phase.is_finite() {
            self.perlin_phase = 0.0;
        }
        if !self.perlin_current.is_finite() {
            self.perlin_current = 0.0;
        }
        if !self.perlin_target.is_finite() {
            self.perlin_target = 0.0;
        }

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);

        let sr_f32 = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        let sr_inv = 1.0 / sr_f32;
        let safe_mode = if self.mode.is_finite() {
            self.mode.fast_round() as i32
        } else {
            0
        };
        let mode = match safe_mode {
            0 => RandomMode::SampleAndHold,
            1 => RandomMode::TuringMachine,
            _ => RandomMode::PerlinNoise,
        };

        for (i, frame) in out_buf.frames_iter_mut().enumerate() {
            let current_rate = Self::sample_buffer_at(rate_audio, i, rate_val).clamp(0.001, sr_f32);
            let is_trig = if trig_connected {
                let current_trig = Self::sample_buffer_at(trig_audio, i, trig_val);
                let rising = current_trig > 0.5 && self.last_trig <= 0.5;
                self.last_trig = current_trig;
                rising
            } else if matches!(mode, RandomMode::SampleAndHold | RandomMode::TuringMachine) {
                self.perlin_phase += current_rate * sr_inv;
                if self.perlin_phase >= 1.0 {
                    self.perlin_phase -= crate::fast_math::floor_f32(self.perlin_phase);
                    true
                } else {
                    false
                }
            } else {
                false
            };

            let out_val = match mode {
                RandomMode::SampleAndHold => {
                    if is_trig {
                        self.held_value = if src_connected {
                            Self::sample_buffer_at(src_audio, i, src_val)
                        } else {
                            self.next_rand_bipolar()
                        };
                    }
                    self.held_value
                }
                RandomMode::TuringMachine => {
                    let current_prob =
                        Self::sample_buffer_at(prob_audio, i, prob_val).clamp(0.0, 1.0);
                    if is_trig {
                        let r = self.next_rand();
                        let flip = r < current_prob;

                        let safe_len = if self.length.is_finite() {
                            self.length
                        } else {
                            8.0
                        };
                        let len = safe_len.clamp(1.0, 32.0).fast_round() as u32;

                        let mut last_bit = (self.turing_register >> (len - 1)) & 1;
                        if flip {
                            last_bit ^= 1;
                        }

                        self.turing_register = (self.turing_register << 1) | last_bit;

                        let mask = (1u64 << len) - 1;
                        self.turing_register &= mask as u32;

                        let dac_val = self.turing_register & 0xFF;
                        self.turing_out = (dac_val as f32) / 255.0;

                        TURING_SHIFT_REGISTER.store(self.turing_register, Ordering::Relaxed);
                    }
                    self.turing_out
                }
                RandomMode::PerlinNoise => {
                    let phase_inc = current_rate * sr_inv;
                    self.perlin_phase += phase_inc;

                    if self.perlin_phase >= 1.0 {
                        self.perlin_phase -= crate::fast_math::floor_f32(self.perlin_phase);
                        self.perlin_current = self.perlin_target;
                        self.perlin_target = self.next_rand_bipolar();
                    }

                    // Cosine interpolation for smoothness
                    let f = (1.0 - crate::fast_math::fast_cos(PI * self.perlin_phase)) * 0.5;
                    self.perlin_current * (1.0 - f) + self.perlin_target * f
                }
            };

            for sample in frame.iter_mut() {
                *sample = out_val;
            }
        }

        for input_val in [in_signal, trig, prob, rate].into_iter().flatten() {
            input_val.recycle(pool);
        }

        outputs.set_out(out_buf, pool);
    }

    /// Resets the internal S&H, Perlin, Turing shift register, and PRNG state while preserving parameters.
    pub fn reset_impl(&mut self) {
        self.last_trig = 0.0;
        self.held_value = 0.0;
        self.perlin_phase = 0.0;
        self.perlin_current = 0.0;
        self.turing_register = INITIAL_TURING_REGISTER;
        self.turing_out = 0.0;
        self.rng_state = INITIAL_RNG_STATE;
        self.perlin_target = self.next_rand_bipolar();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_random_node_default() {
        let node = RandomNode::default();
        assert_eq!(node.mode, 0.0);
        assert_eq!(node.length, 16.0);
        assert_eq!(node.prob, 0.0);
        assert_eq!(node.rate, 1.0);
    }

    #[test]
    fn test_random_node_process() {
        let mut node = RandomNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();
        let inputs = node.create_input_batch(&mut pool);
        let output = node.process_buffer(inputs, 64, &mut pool, &ctx);
        assert_eq!(output.len(), 1);
        if let Some(DataValue::Audio(buf)) = output.get(0) {
            assert_eq!(buf.frames(), 64);
        } else {
            panic!("Expected audio output");
        }
    }

    #[test]
    fn test_random_prng_produces_values_in_unit_range() {
        let mut node = RandomNode::default();
        // next_rand should produce values in [0, 1]
        for _ in 0..1000 {
            let val = node.next_rand();
            assert!(
                (0.0..=1.0).contains(&val),
                "PRNG value {val} should be in [0, 1]"
            );
        }
    }

    #[test]
    fn test_random_perlin_mode_produces_smooth_bounded_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = RandomNode {
            mode: 2.0, // Perlin mode
            rate: 10.0,
            ..RandomNode::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(44100.0, 1, 0);
        let frames = 512;

        let inputs = node.create_input_batch(&mut pool);
        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);
        let buf = output[0].as_audio().expect("expected audio");

        // Perlin output should be bounded to [-1, 1] (it interpolates between
        // bipolar random values)
        for &sample in buf.as_raw() {
            assert!(
                (-1.1..=1.1).contains(&sample),
                "Perlin sample {sample} out of expected range"
            );
        }

        // Perlin should be smoother than raw S&H — check that max delta is moderate
        let max_delta = buf
            .as_raw()
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_delta < 1.0,
            "Perlin noise max delta should be moderate, got {max_delta}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_random_turing_mode_output_bounded() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = RandomNode {
            mode: 1.0, // Turing machine mode
            prob: 0.5,
            length: 8.0,
            ..RandomNode::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(44100.0, 1, 0);
        let frames = 256;

        // Build a trigger signal that fires every 10 samples
        let mut trig_buf = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            trig_buf.as_raw_mut()[i] = if i % 10 == 0 { 1.0 } else { 0.0 };
        }

        // Inputs: in_signal, trig, prob, rate
        let mut batch = DataBatch::default();
        batch.push(DataValue::None); // in_signal (unused in Turing)
        batch.push(DataValue::Audio(trig_buf)); // trig
        batch.push(DataValue::Control(0.5)); // prob
        batch.push(DataValue::Control(1.0)); // rate (unused in Turing)

        let output = node.process_buffer(batch, frames, &mut pool, &ctx);
        let buf = output[0].as_audio().expect("expected audio");

        // Turing machine DAC output is register & 0xFF / 255.0, so in [0, 1]
        for &sample in buf.as_raw() {
            assert!(
                (0.0..=1.0).contains(&sample),
                "Turing machine sample {sample} should be in [0, 1]"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_random_reset_clears_state_and_restores_fresh_output() {
        const FRAMES: usize = 64;
        const CHANNELS: usize = 1;
        const SAMPLE_RATE: f32 = 44100.0;
        const PERLIN_MODE: f32 = 2.0;
        const PERLIN_RATE: f32 = 250.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

        let mut node = RandomNode {
            mode: PERLIN_MODE,
            rate: PERLIN_RATE,
            ..RandomNode::default()
        };
        node.held_value = 0.77;
        node.last_trig = 1.0;
        node.turing_register = 0x1234_5678;
        node.turing_out = 0.55;

        let dirty_inputs = node.create_input_batch(&mut pool);
        let dirty_out = node.process_buffer(dirty_inputs, FRAMES, &mut pool, &ctx);
        assert_ne!(dirty_out.len(), 0);
        assert!(node.perlin_phase > 0.0);

        node.reset();

        assert!(node.last_trig.abs() < f32::EPSILON);
        assert!(node.held_value.abs() < f32::EPSILON);
        assert!(node.perlin_phase.abs() < f32::EPSILON);
        assert!(node.perlin_current.abs() < f32::EPSILON);
        assert_eq!(node.turing_register, INITIAL_TURING_REGISTER);
        assert!(node.turing_out.abs() < f32::EPSILON);
        assert!((node.mode - PERLIN_MODE).abs() < f32::EPSILON);
        assert!((node.rate - PERLIN_RATE).abs() < f32::EPSILON);

        let mut fresh = RandomNode {
            mode: PERLIN_MODE,
            rate: PERLIN_RATE,
            ..RandomNode::default()
        };

        let inputs_reset = node.create_input_batch(&mut pool);
        let inputs_fresh = fresh.create_input_batch(&mut pool);
        let out_reset = node.process_buffer(inputs_reset, FRAMES, &mut pool, &ctx);
        let out_fresh = fresh.process_buffer(inputs_fresh, FRAMES, &mut pool, &ctx);

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "RandomNode mismatch after reset: {a} vs {b}"
            );
        }
    }
}
