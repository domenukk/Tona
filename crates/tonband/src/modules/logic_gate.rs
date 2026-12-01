use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool, constants::DEFAULT_SAMPLE_RATE, fast_math::ext::MissingFloatExt,
    graph::ProcessContext,
};
pub const LOGIC_THRESHOLD: f32 = 0.5;

pub const MODE_AND: u8 = 0;
pub const MODE_OR: u8 = 1;
pub const MODE_XOR: u8 = 2;
pub const MODE_NAND: u8 = 3;
pub const MODE_NOR: u8 = 4;
pub const MODE_XNOR: u8 = 5;
pub const MODE_FLIP_FLOP: u8 = 6;
pub const MODE_COMPARATOR: u8 = 7;
pub const MODE_SAMPLE_AND_HOLD: u8 = 8;

pub const CURVE_LINEAR: u8 = 0;
pub const CURVE_ACCELERATE: u8 = 1;
pub const CURVE_DECELERATE: u8 = 2;

/// Eurorack Multi-Mode Boolean Logic & Clock Ratchet Generator Node.
///
/// Provides sample-accurate hardware logic (AND, OR, XOR, NAND, NOR, XNOR, Flip-Flop, Comparator, Sample-and-Hold)
/// and parameterized exponential ratchet burst generation.
#[derive(Debug)]
#[audio_node]
#[node(name = "LogicGate", doc = "docs/modules/logic_gate.md", filter)]
#[inputs(
    gate_a(Audio, required, doc = "Gate/Audio Input A (threshold = 0.5V)"),
    gate_b(Audio, doc = "Gate/Audio Input B (threshold = 0.5V)"),
    mode(
        Control,
        default = 0.0,
        min = 0.0,
        max = 8.0,
        doc = "Logic mode (0..8)"
    ),
    ratchet_count(
        Control,
        default = 1.0,
        min = 1.0,
        max = 16.0,
        doc = "Ratchet sub-pulse count (1=off/pass-through, 2 to 16 sub-pulses)"
    ),
    ratchet_duration(
        Control,
        default = 0.125,
        min = 0.005,
        max = 2.0,
        doc = "Ratchet burst duration in seconds (0.005s to 2.0s)"
    ),
    ratchet_curve(
        Control,
        default = 0.0,
        min = 0.0,
        max = 2.0,
        doc = "Ratchet timing curve: 0=Linear, 1=Accelerate, 2=Decelerate"
    )
)]
#[outputs(
    out(
        Audio,
        required,
        doc = "Main logic or ratchet processed audio/gate output"
    ),
    ratchet(Audio, doc = "Dedicated ratchet pulse burst output"),
    inverted(Audio, doc = "Inverted logic output (1.0 - out)")
)]
pub struct LogicGateNode {
    pub last_a: f32,
    pub last_b: f32,
    pub flip_flop_state: bool,
    pub sh_held_value: f32,
    pub ratchet_active: bool,
    pub ratchet_sample_pos: usize,
    pub ratchet_total_samples: usize,
    pub ratchet_pulse_offsets: [usize; 16],
    pub ratchet_pulse_width: usize,
    pub ratchet_num_pulses: usize,
    pub sample_rate: f32,
}

impl Default for LogicGateNode {
    fn default() -> Self {
        Self {
            mode: 0.0,
            ratchet_count: 1.0,
            ratchet_duration: 0.125,
            ratchet_curve: 0.0,
            last_a: 0.0,
            last_b: 0.0,
            flip_flop_state: false,
            sh_held_value: 0.0,
            ratchet_active: false,
            ratchet_sample_pos: 0,
            ratchet_total_samples: 0,
            ratchet_pulse_offsets: [0; 16],
            ratchet_pulse_width: 48,
            ratchet_num_pulses: 1,
            sample_rate: DEFAULT_SAMPLE_RATE,
        }
    }
}

impl LogicGateNode {
    pub const fn reset_impl(&mut self) {
        self.last_a = 0.0;
        self.last_b = 0.0;
        self.flip_flop_state = false;
        self.sh_held_value = 0.0;
        self.ratchet_active = false;
        self.ratchet_sample_pos = 0;
        self.ratchet_total_samples = 0;
        self.ratchet_pulse_offsets = [0; 16];
        self.ratchet_pulse_width = 48;
        self.ratchet_num_pulses = 1;
    }

    pub const fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    /// Triggers a new ratchet burst sequence.
    pub fn trigger_ratchet(&mut self, count: usize, duration_sec: f32, curve: u8) {
        let count = count.clamp(1, 16);
        self.ratchet_num_pulses = count;
        self.ratchet_total_samples =
            ((duration_sec.max(0.005) * self.sample_rate) as usize).max(count);
        self.ratchet_sample_pos = 0;
        self.ratchet_active = true;

        let total = self.ratchet_total_samples as f32;
        let n = count as f32;
        self.ratchet_pulse_width = ((0.001 * self.sample_rate) as usize)
            .min(self.ratchet_total_samples / (count * 2).max(1))
            .max(1);

        for k in 0..count {
            let offset_frac = match curve {
                CURVE_ACCELERATE => {
                    // Quadratic acceleration: f(k) = 1.0 - (1.0 - k/N)^2
                    let rem = 1.0 - (k as f32 / n);
                    1.0 - (rem * rem)
                }
                CURVE_DECELERATE => {
                    // Quadratic deceleration: f(k) = (k/N)^2
                    let progress = k as f32 / n;
                    progress * progress
                }
                _ => {
                    // Linear: f(k) = k / N
                    k as f32 / n
                }
            };
            self.ratchet_pulse_offsets[k] =
                ((offset_frac * total) as usize).min(self.ratchet_total_samples - 1);
        }
    }

    /// Computes the instantaneous Boolean/logic output sample.
    #[inline(always)]
    pub fn compute_logic_sample(&mut self, a: f32, b: f32, mode: u8) -> f32 {
        let a_high = a >= LOGIC_THRESHOLD;
        let b_high = b >= LOGIC_THRESHOLD;

        let a_rising = a >= LOGIC_THRESHOLD && self.last_a < LOGIC_THRESHOLD;
        let b_rising = b >= LOGIC_THRESHOLD && self.last_b < LOGIC_THRESHOLD;

        let val = match mode {
            MODE_AND => {
                if a_high && b_high {
                    1.0
                } else {
                    0.0
                }
            }
            MODE_OR => {
                if a_high || b_high {
                    1.0
                } else {
                    0.0
                }
            }
            MODE_XOR => {
                if a_high ^ b_high {
                    1.0
                } else {
                    0.0
                }
            }
            MODE_NAND => {
                if a_high && b_high {
                    0.0
                } else {
                    1.0
                }
            }
            MODE_NOR => {
                if a_high || b_high {
                    0.0
                } else {
                    1.0
                }
            }
            MODE_XNOR => {
                if a_high ^ b_high {
                    0.0
                } else {
                    1.0
                }
            }
            MODE_FLIP_FLOP => {
                // Toggles on rising A, resets on rising B
                if b_rising {
                    self.flip_flop_state = false;
                } else if a_rising {
                    self.flip_flop_state = !self.flip_flop_state;
                }
                if self.flip_flop_state { 1.0 } else { 0.0 }
            }
            MODE_COMPARATOR => {
                if a >= b {
                    1.0
                } else {
                    0.0
                }
            }
            MODE_SAMPLE_AND_HOLD => {
                // Samples A on rising edge of B, holds otherwise
                if b_rising {
                    self.sh_held_value = a;
                }
                self.sh_held_value
            }
            _ => {
                if a_high {
                    1.0
                } else {
                    0.0
                }
            }
        };

        self.last_a = a;
        self.last_b = b;
        val
    }

    /// Processes ratchet state for one sample step and returns the pulse level (0.0 or 1.0).
    #[inline(always)]
    pub fn tick_ratchet(&mut self) -> f32 {
        if !self.ratchet_active {
            return 0.0;
        }

        let pos = self.ratchet_sample_pos;
        let mut pulse_out = 0.0f32;

        for k in 0..self.ratchet_num_pulses {
            let start = self.ratchet_pulse_offsets[k];
            let end = start + self.ratchet_pulse_width;
            if pos >= start && pos < end {
                pulse_out = 1.0;
                break;
            }
        }

        self.ratchet_sample_pos += 1;
        if self.ratchet_sample_pos >= self.ratchet_total_samples {
            self.ratchet_active = false;
        }

        pulse_out
    }

    pub(crate) fn process(
        &mut self,
        inputs: LogicGateNodeInputs,
        outputs: &mut LogicGateNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        if context.sample_rate.is_finite() && context.sample_rate > 0.0 {
            self.sample_rate = context.sample_rate as f32;
        }

        let mode_val = MissingFloatExt::round(inputs.mode.base().clamp(0.0, 8.0)) as u8;
        let ratchet_count_val = inputs.ratchet_count.base().clamp(1.0, 16.0).round() as usize;
        let ratchet_dur_val = inputs.ratchet_duration.base().clamp(0.005, 2.0);
        let ratchet_curve_val = libm::roundf(inputs.ratchet_curve.base().clamp(0.0, 2.0)) as u8;

        let mut out_buffer = pool.get_audio_buffer(frames, 1);
        let mut ratchet_buffer = pool.get_audio_buffer(frames, 1);
        let mut inv_buffer = pool.get_audio_buffer(frames, 1);

        let raw_out = out_buffer.as_raw_mut();
        let raw_ratchet = ratchet_buffer.as_raw_mut();
        let raw_inv = inv_buffer.as_raw_mut();

        if let Some(in_a) = inputs.gate_a {
            let a_raw = in_a.as_raw();
            let a_chans = in_a.channels().max(1);
            let b_chans = inputs.gate_b.as_ref().map_or(1, |b| b.channels().max(1));
            let b_raw = inputs.gate_b.as_ref().map(|b| b.as_raw());

            for i in 0..frames {
                let a_val = a_raw.get(i * a_chans).copied().unwrap_or(0.0);
                let b_val = b_raw
                    .and_then(|b| b.get(i * b_chans).copied())
                    .unwrap_or(0.0);
                let prev_a = self.last_a;

                let logic_val = self.compute_logic_sample(a_val, b_val, mode_val);

                // If ratchet is configured (> 1), trigger ratchet on rising edge of input A
                if ratchet_count_val > 1 && a_val >= LOGIC_THRESHOLD && prev_a < LOGIC_THRESHOLD {
                    self.trigger_ratchet(ratchet_count_val, ratchet_dur_val, ratchet_curve_val);
                }

                let ratchet_pulse = self.tick_ratchet();

                let final_out = if ratchet_count_val > 1 {
                    ratchet_pulse
                } else {
                    logic_val
                };

                raw_out[i] = final_out;
                raw_ratchet[i] = ratchet_pulse;
                raw_inv[i] = 1.0 - final_out;
            }
            pool.return_audio_buffer(in_a);
        } else {
            raw_out.fill(0.0);
            raw_ratchet.fill(0.0);
            raw_inv.fill(1.0);
        }
        if let Some(in_b) = inputs.gate_b {
            pool.return_audio_buffer(in_b);
        }

        outputs.set_out(out_buffer, pool);
        outputs.set_ratchet(ratchet_buffer, pool);
        outputs.set_inverted(inv_buffer, pool);
    }
}

#[cfg(test)]
pub mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn test_logic_gate_xor_rhythmic_subdivision() {
        let mut node = LogicGateNode {
            sample_rate: 48000.0,
            ..Default::default()
        };

        let total_frames = 480;
        let mut out_samples = Vec::with_capacity(total_frames);

        // Clock A (4th notes: pulses at 0, 120, 240, 360)
        // Clock B (8th notes: pulses at 0, 60, 120, 180, 240, 300, 360, 420)
        for i in 0..total_frames {
            let a = if (i % 120) < 10 { 1.0 } else { 0.0 };
            let b = if (i % 60) < 10 { 1.0 } else { 0.0 };

            let y = node.compute_logic_sample(a, b, MODE_XOR);
            out_samples.push(y);
        }

        // On-beats (0, 120, 240, 360): Both A and B are 1.0 -> XOR is 0.0
        for onbeat in [0, 120, 240, 360] {
            assert_eq!(
                out_samples[onbeat], 0.0,
                "On-beat at sample {onbeat} must be 0.0 because 1.0 XOR 1.0 = 0"
            );
        }

        // Off-beats (60, 180, 300, 420): A is 0.0, B is 1.0 -> XOR is 1.0
        for offbeat in [60, 180, 300, 420] {
            assert_eq!(
                out_samples[offbeat], 1.0,
                "Off-beat at sample {offbeat} must be 1.0 because 0.0 XOR 1.0 = 1"
            );
        }
    }

    #[test]
    fn test_ratchet_burst_exponential_acceleration() {
        let mut node = LogicGateNode {
            sample_rate: 48000.0,
            ..Default::default()
        };

        let num_pulses = 8;
        let duration_sec = 0.100; // 100ms
        node.trigger_ratchet(num_pulses, duration_sec, CURVE_ACCELERATE);

        let offsets = &node.ratchet_pulse_offsets[0..num_pulses];
        assert_eq!(offsets.len(), 8);

        // Compute deltas between consecutive pulse onset positions
        let mut deltas = Vec::new();
        for i in 0..(num_pulses - 1) {
            let delta = offsets[i + 1] - offsets[i];
            deltas.push(delta);
        }

        // Verify strictly monotonic decrease in time delta: delta_0 > delta_1 > ... > delta_6
        for i in 0..(deltas.len() - 1) {
            assert!(
                deltas[i] > deltas[i + 1],
                "Accelerating ratchet delta at step {i} ({}) must be > step {} ({})",
                deltas[i],
                i + 1,
                deltas[i + 1]
            );
        }
    }
}
