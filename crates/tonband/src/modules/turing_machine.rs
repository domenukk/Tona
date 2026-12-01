use audio_engine_macros::audio_node;
use fast_rands::{Rand, StdRand};

use crate::{
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    fast_math::{ext::MissingFloatExt, fast_random},
    graph::ProcessContext,
};
pub const DEFAULT_SEED: u16 = 0x9645; // 0b1001_0110_0100_0101

pub const SCALE_CHROMATIC: &[i32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
pub const SCALE_MAJOR: &[i32] = &[0, 2, 4, 5, 7, 9, 11];
pub const SCALE_MINOR: &[i32] = &[0, 2, 3, 5, 7, 8, 10];
pub const SCALE_PENTATONIC: &[i32] = &[0, 2, 4, 7, 9];
pub const SCALE_DORIAN: &[i32] = &[0, 2, 3, 5, 7, 9, 10];
pub const SCALE_LYDIAN: &[i32] = &[0, 2, 4, 6, 7, 9, 11];
pub const SCALE_MIXOLYDIAN: &[i32] = &[0, 2, 4, 5, 7, 9, 10];
pub const SCALE_WHOLE_TONE: &[i32] = &[0, 2, 4, 6, 8, 10];

/// Quantizes semitone value to the nearest scale degree.
#[inline(always)]
#[must_use]
pub fn quantize_to_scale(semitones: f32, root: f32, scale_mode: u8) -> f32 {
    let scale = match scale_mode {
        1 => SCALE_MAJOR,
        2 => SCALE_MINOR,
        3 => SCALE_PENTATONIC,
        4 => SCALE_DORIAN,
        5 => SCALE_LYDIAN,
        6 => SCALE_MIXOLYDIAN,
        7 => SCALE_WHOLE_TONE,
        _ => SCALE_CHROMATIC,
    };

    let rel_semitones = semitones - root;
    let octave = MissingFloatExt::floor(rel_semitones / 12.0) as i32;
    let note_in_octave = (rel_semitones - octave as f32 * 12.0).round() as i32;
    let note_in_octave = note_in_octave.rem_euclid(12);

    let mut nearest_degree = scale[0];
    let mut min_dist = 99;
    for &deg in scale {
        let dist = (deg - note_in_octave).abs();
        if dist < min_dist {
            min_dist = dist;
            nearest_degree = deg;
        }
    }

    root + (octave * 12 + nearest_degree) as f32
}

/// Turing Machine Probabilistic Looping Shift Register Node.
/// Generates generative melodic pitch CV sequences and gate rhythms with controllable bit-slip probability.
#[derive(Debug)]
#[audio_node]
#[node(name = "TuringMachine", doc = "docs/modules/turing_machine.md", source)]
#[inputs(
    clock(
        Audio,
        required,
        doc = "Clock trigger input (rising edge triggers shift register advance)"
    ),
    slip(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Bit slip probability (0.0 = locked loop, 0.5 = random walk, 1.0 = inverted loop)"
    ),
    length(
        Control,
        default = 16.0,
        min = 1.0,
        max = 16.0,
        integer,
        doc = "Active shift register loop length in steps (1 to 16, default 16)"
    ),
    scale(
        Control,
        default = 0.0,
        min = 0.0,
        max = 7.0,
        integer,
        doc = "Scale quantization mode: 0=Chromatic, 1=Major, 2=Minor, 3=Pentatonic, 4=Dorian, 5=Lydian, 6=Mixolydian, 7=WholeTone"
    ),
    root(
        Control,
        default = 0.0,
        min = 0.0,
        max = 11.0,
        integer,
        doc = "Root pitch offset in semitones (0=C, 1=C#, 2=D, ..., 11=B)"
    ),
    octaves(
        Control,
        default = 2.0,
        min = 1.0,
        max = 5.0,
        doc = "Pitch CV octave range (1.0 to 5.0 octaves)"
    )
)]
#[outputs(
    cv(Audio, required, doc = "Quantized 1V/Octave Pitch CV output"),
    gate(Audio, doc = "Rhythmic Gate output (high whenever active bit is 1)"),
    pulse(Audio, doc = "2ms trigger pulse emitted on each clock step")
)]
pub struct TuringMachineNode {
    pub register: u16,
    pub last_clock: f32,
    pub pulse_samples_left: usize,
    pub current_cv: f32,
    pub current_gate: f32,
    pub sample_rate: f32,
    pub rng: StdRand,
}

impl Default for TuringMachineNode {
    fn default() -> Self {
        Self {
            slip: 0.0,
            length: 16.0,
            scale: 0.0,
            root: 0.0,
            octaves: 2.0,
            register: DEFAULT_SEED,
            last_clock: 0.0,
            pulse_samples_left: 0,
            current_cv: 0.0,
            current_gate: 0.0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            rng: StdRand::with_seed(0x1337_BEEF_CAFE),
        }
    }
}

impl TuringMachineNode {
    pub fn reset_impl(&mut self) {
        self.register = DEFAULT_SEED;
        self.last_clock = 0.0;
        self.pulse_samples_left = 0;
        self.current_cv = 0.0;
        self.current_gate = 0.0;
        self.rng = StdRand::with_seed(0x1337_BEEF_CAFE);
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    /// Advances the shift register by one step with slip probability.
    #[inline]
    pub fn step(
        &mut self,
        slip_prob: f32,
        length_val: usize,
        scale_val: u8,
        root_val: f32,
        octaves_val: f32,
    ) {
        let len = length_val.clamp(1, 16);
        let mask = if len >= 16 {
            0xFFFFu32
        } else {
            (1u32 << len) - 1
        };

        // Old bit at position (len - 1)
        let old_bit = (self.register >> (len - 1)) & 1;

        // Decide if bit flips based on slip probability
        let new_bit = if slip_prob <= 0.0 {
            old_bit
        } else if slip_prob >= 1.0 {
            1 - old_bit
        } else {
            let rnd_u32 = (self.rng.next() & 0xFFFF_FFFF) as u32;
            let rnd = fast_random(rnd_u32);
            if rnd < slip_prob {
                1 - old_bit
            } else {
                old_bit
            }
        };

        // Shift left and insert new bit at LSB
        let shifted = (((self.register as u32) << 1) | (new_bit as u32)) & mask;
        self.register = shifted as u16;

        // Compute 8-bit DAC value from the active register
        let dac_byte = if len >= 8 {
            (self.register >> (len - 8)) & 0xFF
        } else {
            (self.register << (8 - len)) & 0xFF
        };

        let norm_val = dac_byte as f32 / 255.0;
        let raw_semitones = norm_val * (octaves_val * 12.0) + root_val;
        let quantized_semitones = quantize_to_scale(raw_semitones, root_val, scale_val);

        // 1V/Octave standard: semitones / 12.0
        self.current_cv = quantized_semitones / 12.0;

        // Gate: High (1.0) if MSB is 1, else 0.0
        self.current_gate = if new_bit == 1 { 1.0 } else { 0.0 };

        // 2 ms trigger pulse
        self.pulse_samples_left = ((0.002 * self.sample_rate) as usize).max(1);
    }

    pub(crate) fn process(
        &mut self,
        inputs: TuringMachineNodeInputs,
        outputs: &mut TuringMachineNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        if context.sample_rate > 0.0 {
            self.sample_rate = context.sample_rate as f32;
        }

        let len_val = libm::roundf(inputs.length.base().clamp(1.0, 16.0)) as usize;
        let scale_val = libm::roundf(inputs.scale.base().clamp(0.0, 7.0)) as u8;
        let root_val = libm::roundf(inputs.root.base().clamp(0.0, 11.0));
        let octaves_val = inputs.octaves.base().clamp(1.0, 5.0);
        let slip_base = inputs.slip.base().clamp(0.0, 1.0);

        let mut cv_buffer = pool.get_audio_buffer(frames, 1);
        let mut gate_buffer = pool.get_audio_buffer(frames, 1);
        let mut pulse_buffer = pool.get_audio_buffer(frames, 1);

        let raw_cv = cv_buffer.as_raw_mut();
        let raw_gate = gate_buffer.as_raw_mut();
        let raw_pulse = pulse_buffer.as_raw_mut();

        if let Some(mut clk_in) = inputs.clock {
            clk_in.bake_gain();
            let clk_raw = clk_in.as_raw();
            let clk_chans = clk_in.channels().max(1);

            for i in 0..frames {
                let clk_val = clk_raw.get(i * clk_chans).copied().unwrap_or(0.0);

                // Detect clock rising edge (Schmitt trigger threshold at 0.5)
                if clk_val >= 0.5 && self.last_clock < 0.5 {
                    self.step(slip_base, len_val, scale_val, root_val, octaves_val);
                }
                self.last_clock = clk_val;

                raw_cv[i] = self.current_cv;
                raw_gate[i] = self.current_gate;

                if self.pulse_samples_left > 0 {
                    raw_pulse[i] = 1.0;
                    self.pulse_samples_left -= 1;
                } else {
                    raw_pulse[i] = 0.0;
                }
            }
            pool.return_audio_buffer(clk_in);
        } else {
            raw_cv.fill(self.current_cv);
            raw_gate.fill(self.current_gate);
            raw_pulse.fill(0.0);
        }

        outputs.set_cv(cv_buffer, pool);
        outputs.set_gate(gate_buffer, pool);
        outputs.set_pulse(pulse_buffer, pool);
    }
}

#[cfg(test)]
pub mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn test_turing_machine_zero_slip_is_perfectly_periodic() {
        let mut node = TuringMachineNode {
            sample_rate: 48000.0,
            register: 0b1011_0010_1101_0100,
            ..Default::default()
        };

        let total_steps = 128;
        let mut cv_sequence = Vec::new();

        // Run with P_slip = 0.0 (locked loop of length 16)
        for _ in 0..total_steps {
            node.step(0.0, 16, 0, 0.0, 2.0);
            cv_sequence.push(node.current_cv);
        }

        // Verify exact 16-step periodicity across the entire 128-step run
        for i in 0..(total_steps - 16) {
            assert_eq!(
                cv_sequence[i],
                cv_sequence[i + 16],
                "Step {i} must match step {} in 16-step loop",
                i + 16
            );
        }
    }

    #[test]
    fn test_turing_machine_full_inversion() {
        let mut node = TuringMachineNode {
            sample_rate: 48000.0,
            register: 0b1011_0010_1101_0100,
            ..Default::default()
        };

        let total_steps = 128;
        let mut cv_sequence = Vec::new();

        // Run with P_slip = 1.0 (inverted loop of period 32)
        for _ in 0..total_steps {
            node.step(1.0, 16, 0, 0.0, 2.0);
            cv_sequence.push(node.current_cv);
        }

        // Step i and step i + 16 must NOT all match (inverted pattern)
        let mut has_difference = false;
        for i in 0..16 {
            if cv_sequence[i] != cv_sequence[i + 16] {
                has_difference = true;
            }
        }
        assert!(
            has_difference,
            "Inverted pattern must differ from original at step +16"
        );

        // Verify exact 32-step periodicity (inverted + inverted = original)
        for i in 0..(total_steps - 32) {
            assert_eq!(
                cv_sequence[i],
                cv_sequence[i + 32],
                "Step {i} must match step {} in 32-step inverted cycle",
                i + 32
            );
        }
    }
}
