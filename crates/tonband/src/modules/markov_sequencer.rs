use audio_engine_macros::audio_node;
use fast_rands::{Rand, StdRand};

use crate::{
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    fast_math::{ext::MissingFloatExt, fast_random},
    graph::ProcessContext,
};
pub const PITCH_CLASSES_COUNT: usize = 12;

pub const PRESET_POP_LEAD: usize = 0;
pub const PRESET_ACID_BASS: usize = 1;
pub const PRESET_JAZZ_WALKING: usize = 2;
pub const PRESET_AMBIENT_DRIFT: usize = 3;

pub const SCALE_CHROMATIC: &[i32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
pub const SCALE_MAJOR: &[i32] = &[0, 2, 4, 5, 7, 9, 11];
pub const SCALE_MINOR: &[i32] = &[0, 2, 3, 5, 7, 8, 10];
pub const SCALE_PENTATONIC: &[i32] = &[0, 2, 4, 7, 9];
pub const SCALE_DORIAN: &[i32] = &[0, 2, 3, 5, 7, 9, 10];
pub const SCALE_LYDIAN: &[i32] = &[0, 2, 4, 6, 7, 9, 11];
pub const SCALE_MIXOLYDIAN: &[i32] = &[0, 2, 4, 5, 7, 9, 10];
pub const SCALE_WHOLE_TONE: &[i32] = &[0, 2, 4, 6, 8, 10];

#[inline(always)]
#[must_use]
pub const fn get_scale_notes(scale_mode: u8) -> &'static [i32] {
    match scale_mode {
        1 => SCALE_MAJOR,
        2 => SCALE_MINOR,
        3 => SCALE_PENTATONIC,
        4 => SCALE_DORIAN,
        5 => SCALE_LYDIAN,
        6 => SCALE_MIXOLYDIAN,
        7 => SCALE_WHOLE_TONE,
        _ => SCALE_CHROMATIC,
    }
}

// 12x12 Transition Matrices: T[from][to]
// Pop Lead: Stepwise motion, strong 3rd/5th attraction, tonic resolution
static POP_LEAD_MATRIX: [[f32; 12]; 12] = [
    // 0: Tonic -> prefers 2(M2), 4(M3), 5(P4), 7(P5), 9(M6)
    [
        0.10, 0.02, 0.25, 0.03, 0.20, 0.15, 0.02, 0.15, 0.01, 0.05, 0.01, 0.01,
    ],
    // 1: m2 -> resolves to 0 or 2
    [
        0.50, 0.05, 0.40, 0.01, 0.01, 0.01, 0.01, 0.01, 0.00, 0.00, 0.00, 0.00,
    ],
    // 2: M2 -> 0, 4, 5, 7
    [
        0.30, 0.01, 0.10, 0.02, 0.30, 0.15, 0.01, 0.10, 0.00, 0.01, 0.00, 0.00,
    ],
    // 3: m3 -> 2, 4, 5
    [
        0.20, 0.01, 0.30, 0.05, 0.30, 0.10, 0.01, 0.03, 0.00, 0.00, 0.00, 0.00,
    ],
    // 4: M3 -> 2, 5, 7, 0
    [
        0.20, 0.00, 0.20, 0.01, 0.10, 0.25, 0.01, 0.20, 0.01, 0.02, 0.00, 0.00,
    ],
    // 5: P4 -> 4, 7, 2, 0
    [
        0.15, 0.00, 0.15, 0.01, 0.35, 0.10, 0.01, 0.20, 0.01, 0.02, 0.00, 0.00,
    ],
    // 6: d5 -> 5, 7
    [
        0.10, 0.00, 0.05, 0.01, 0.10, 0.40, 0.05, 0.29, 0.00, 0.00, 0.00, 0.00,
    ],
    // 7: P5 -> 0, 9, 5, 4
    [
        0.30, 0.00, 0.10, 0.01, 0.15, 0.15, 0.01, 0.10, 0.01, 0.15, 0.01, 0.01,
    ],
    // 8: m6 -> 7, 9
    [
        0.10, 0.00, 0.05, 0.00, 0.05, 0.10, 0.01, 0.50, 0.05, 0.14, 0.00, 0.00,
    ],
    // 9: M6 -> 7, 11, 0
    [
        0.25, 0.00, 0.10, 0.00, 0.10, 0.10, 0.00, 0.30, 0.01, 0.05, 0.01, 0.08,
    ],
    // 10: m7 -> 9, 11, 0
    [
        0.35, 0.00, 0.05, 0.00, 0.05, 0.05, 0.00, 0.20, 0.00, 0.20, 0.05, 0.05,
    ],
    // 11: M7 -> 0, 9
    [
        0.70, 0.00, 0.05, 0.00, 0.05, 0.05, 0.00, 0.05, 0.00, 0.05, 0.00, 0.05,
    ],
];

// Acid Bass: Root repetition, minor 3rd, 4th, 5th, octave hops, minor 7th
static ACID_BASS_MATRIX: [[f32; 12]; 12] = [
    [
        0.35, 0.02, 0.08, 0.20, 0.02, 0.10, 0.01, 0.15, 0.01, 0.01, 0.05, 0.00,
    ],
    [
        0.60, 0.10, 0.20, 0.05, 0.01, 0.01, 0.01, 0.01, 0.00, 0.00, 0.01, 0.00,
    ],
    [
        0.40, 0.01, 0.20, 0.25, 0.02, 0.05, 0.01, 0.05, 0.00, 0.00, 0.01, 0.00,
    ],
    [
        0.30, 0.01, 0.15, 0.20, 0.02, 0.15, 0.01, 0.12, 0.00, 0.01, 0.03, 0.00,
    ],
    [
        0.40, 0.00, 0.10, 0.10, 0.10, 0.15, 0.01, 0.12, 0.00, 0.01, 0.01, 0.00,
    ],
    [
        0.25, 0.01, 0.10, 0.15, 0.02, 0.20, 0.01, 0.20, 0.00, 0.01, 0.05, 0.00,
    ],
    [
        0.30, 0.00, 0.05, 0.10, 0.01, 0.30, 0.05, 0.19, 0.00, 0.00, 0.00, 0.00,
    ],
    [
        0.45, 0.01, 0.05, 0.12, 0.01, 0.10, 0.01, 0.15, 0.00, 0.02, 0.08, 0.00,
    ],
    [
        0.40, 0.00, 0.05, 0.10, 0.01, 0.10, 0.00, 0.30, 0.02, 0.01, 0.01, 0.00,
    ],
    [
        0.35, 0.00, 0.10, 0.10, 0.01, 0.10, 0.00, 0.25, 0.01, 0.05, 0.03, 0.00,
    ],
    [
        0.55, 0.01, 0.05, 0.10, 0.01, 0.05, 0.00, 0.15, 0.00, 0.03, 0.05, 0.00,
    ],
    [
        0.80, 0.01, 0.05, 0.02, 0.01, 0.02, 0.00, 0.05, 0.00, 0.01, 0.02, 0.01,
    ],
];

// Jazz Walking: Chromatic approach notes (+-1), whole steps, circle of fourths/fifths
static JAZZ_WALKING_MATRIX: [[f32; 12]; 12] = [
    [
        0.05, 0.15, 0.20, 0.05, 0.20, 0.15, 0.02, 0.10, 0.01, 0.02, 0.02, 0.03,
    ],
    [
        0.35, 0.05, 0.35, 0.05, 0.05, 0.05, 0.02, 0.05, 0.01, 0.01, 0.00, 0.01,
    ],
    [
        0.15, 0.15, 0.05, 0.20, 0.20, 0.10, 0.02, 0.08, 0.01, 0.02, 0.01, 0.01,
    ],
    [
        0.10, 0.05, 0.25, 0.05, 0.25, 0.15, 0.05, 0.05, 0.01, 0.02, 0.01, 0.01,
    ],
    [
        0.15, 0.02, 0.15, 0.10, 0.05, 0.25, 0.05, 0.15, 0.02, 0.03, 0.01, 0.02,
    ],
    [
        0.10, 0.01, 0.10, 0.05, 0.20, 0.05, 0.15, 0.25, 0.02, 0.04, 0.01, 0.02,
    ],
    [
        0.05, 0.01, 0.05, 0.02, 0.08, 0.35, 0.05, 0.35, 0.01, 0.02, 0.00, 0.01,
    ],
    [
        0.20, 0.02, 0.08, 0.02, 0.10, 0.15, 0.05, 0.05, 0.12, 0.12, 0.04, 0.05,
    ],
    [
        0.05, 0.01, 0.02, 0.01, 0.05, 0.05, 0.02, 0.35, 0.05, 0.35, 0.02, 0.02,
    ],
    [
        0.15, 0.01, 0.05, 0.01, 0.05, 0.08, 0.02, 0.15, 0.15, 0.05, 0.15, 0.13,
    ],
    [
        0.20, 0.01, 0.02, 0.01, 0.05, 0.05, 0.01, 0.15, 0.05, 0.20, 0.05, 0.20,
    ],
    [
        0.45, 0.05, 0.05, 0.01, 0.05, 0.05, 0.01, 0.05, 0.02, 0.05, 0.15, 0.06,
    ],
];

// Ambient Drift: Wide open intervals (5ths, 4ths, 9ths, major 7ths, octaves)
static AMBIENT_DRIFT_MATRIX: [[f32; 12]; 12] = [
    [
        0.15, 0.01, 0.18, 0.02, 0.15, 0.12, 0.01, 0.20, 0.01, 0.10, 0.01, 0.04,
    ],
    [
        0.30, 0.05, 0.20, 0.05, 0.10, 0.10, 0.01, 0.10, 0.01, 0.05, 0.02, 0.01,
    ],
    [
        0.15, 0.01, 0.15, 0.02, 0.18, 0.12, 0.01, 0.18, 0.01, 0.12, 0.01, 0.04,
    ],
    [
        0.20, 0.01, 0.15, 0.10, 0.15, 0.12, 0.01, 0.15, 0.01, 0.08, 0.01, 0.01,
    ],
    [
        0.15, 0.01, 0.15, 0.01, 0.15, 0.15, 0.01, 0.20, 0.01, 0.12, 0.01, 0.03,
    ],
    [
        0.18, 0.01, 0.12, 0.01, 0.15, 0.15, 0.01, 0.20, 0.01, 0.12, 0.01, 0.03,
    ],
    [
        0.15, 0.01, 0.10, 0.01, 0.10, 0.25, 0.05, 0.25, 0.01, 0.05, 0.01, 0.01,
    ],
    [
        0.22, 0.01, 0.15, 0.01, 0.15, 0.12, 0.01, 0.15, 0.01, 0.12, 0.01, 0.04,
    ],
    [
        0.20, 0.01, 0.10, 0.01, 0.10, 0.10, 0.01, 0.25, 0.05, 0.12, 0.02, 0.03,
    ],
    [
        0.18, 0.01, 0.15, 0.01, 0.12, 0.12, 0.01, 0.20, 0.01, 0.12, 0.01, 0.06,
    ],
    [
        0.25, 0.01, 0.12, 0.01, 0.10, 0.10, 0.01, 0.20, 0.01, 0.12, 0.02, 0.05,
    ],
    [
        0.35, 0.01, 0.10, 0.01, 0.12, 0.10, 0.01, 0.15, 0.01, 0.08, 0.02, 0.04,
    ],
];

/// Markov Chain Scale-Compliant Melodic Generator Node.
/// Generates scale-aware generative melody sequences using 1st-order Markov pitch transitions.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "MarkovSequencer",
    doc = "docs/modules/markov_sequencer.md",
    source
)]
#[inputs(
    clock(
        Audio,
        required,
        doc = "Audio trigger input (rising edge triggers state transition)"
    ),
    matrix(
        Control,
        default = 0.0,
        min = 0.0,
        max = 3.0,
        doc = "Preset matrix selection: 0=PopLead, 1=AcidBass, 2=JazzWalking, 3=AmbientDrift"
    ),
    scale(
        Control,
        default = 0.0,
        min = 0.0,
        max = 7.0,
        doc = "Scale quantization mode: 0=Chromatic, 1=Major, 2=Minor, 3=Pentatonic, 4=Dorian, 5=Lydian, 6=Mixolydian, 7=WholeTone"
    ),
    root(
        Control,
        default = 0.0,
        min = 0.0,
        max = 11.0,
        doc = "Root pitch offset in semitones (0=C, 1=C#, 2=D, ..., 11=B)"
    ),
    octaves(
        Control,
        default = 2.0,
        min = 1.0,
        max = 5.0,
        doc = "Pitch CV octave range (1.0 to 5.0 octaves)"
    ),
    randomness(
        Control,
        default = 1.0,
        min = 0.0,
        max = 2.0,
        doc = "Temperature/randomness factor (0.0=deterministic highest weight, 1.0=standard Markov weights, 2.0=flattened distribution)"
    )
)]
#[outputs(
    cv(Audio, required, doc = "Quantized 1V/Octave Pitch CV output"),
    gate(Audio, doc = "Rhythmic Gate output active on step"),
    pulse(Audio, doc = "2ms trigger pulse emitted on each transition")
)]
pub struct MarkovSequencerNode {
    pub current_pitch_class: usize,
    pub current_octave: i32,
    pub last_clock: f32,
    pub pulse_samples_left: usize,
    pub current_cv: f32,
    pub current_gate: f32,
    pub sample_rate: f32,
    pub rng: StdRand,
}

impl Default for MarkovSequencerNode {
    fn default() -> Self {
        Self {
            matrix: 0.0,
            scale: 0.0,
            root: 0.0,
            octaves: 2.0,
            randomness: 1.0,
            current_pitch_class: 0,
            current_octave: 0,
            last_clock: 0.0,
            pulse_samples_left: 0,
            current_cv: 0.0,
            current_gate: 0.0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            rng: StdRand::with_seed(0xCAFE_BABE_9988),
        }
    }
}

impl MarkovSequencerNode {
    pub fn reset_impl(&mut self) {
        self.current_pitch_class = 0;
        self.current_octave = 0;
        self.last_clock = 0.0;
        self.pulse_samples_left = 0;
        self.current_cv = 0.0;
        self.current_gate = 0.0;
        self.rng = StdRand::with_seed(0xCAFE_BABE_9988);
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    /// Advances the Markov chain by one step, filtering candidate transitions to the active scale.
    #[inline]
    pub fn step(
        &mut self,
        matrix_idx: usize,
        scale_mode: u8,
        root_val: f32,
        octaves_val: f32,
        randomness_val: f32,
    ) {
        let matrix_table = match matrix_idx {
            PRESET_ACID_BASS => &ACID_BASS_MATRIX,
            PRESET_JAZZ_WALKING => &JAZZ_WALKING_MATRIX,
            PRESET_AMBIENT_DRIFT => &AMBIENT_DRIFT_MATRIX,
            _ => &POP_LEAD_MATRIX,
        };

        let scale = get_scale_notes(scale_mode);
        let from_pc = self.current_pitch_class.clamp(0, 11);
        let row = &matrix_table[from_pc];

        // Filter weights by scale membership
        let mut filtered_weights = [0.0f32; 12];
        let mut total_weight = 0.0f32;
        let temp = randomness_val.max(0.01);

        for &deg in scale {
            let idx = (deg as usize) % 12;
            let raw_w = row[idx];
            let w = if randomness_val <= 0.05 || (randomness_val - 1.0).abs() < 0.01 {
                raw_w
            } else {
                // Approximate power scaling
                MissingFloatExt::powf(raw_w, 1.0 / temp)
            };
            filtered_weights[idx] = w;
            total_weight += w;
        }

        let next_pc = if total_weight <= 1e-6 {
            // Fallback: pick first degree of scale
            scale[0] as usize
        } else if randomness_val <= 0.05 {
            // Deterministic argmax among valid scale degrees
            let mut best_idx = scale[0] as usize;
            let mut best_w = -1.0f32;
            for &deg in scale {
                let idx = (deg as usize) % 12;
                if filtered_weights[idx] > best_w {
                    best_w = filtered_weights[idx];
                    best_idx = idx;
                }
            }
            best_idx
        } else {
            // Sample randomly according to weights
            let rnd_u32 = (self.rng.next() & 0xFFFF_FFFF) as u32;
            let rnd = fast_random(rnd_u32) * total_weight;
            let mut accum = 0.0f32;
            let mut chosen = scale[0] as usize;
            for &deg in scale {
                let idx = (deg as usize) % 12;
                accum += filtered_weights[idx];
                if rnd <= accum {
                    chosen = idx;
                    break;
                }
            }
            chosen
        };

        self.current_pitch_class = next_pc;

        // Octave handling (probabilistic leap within [0..max_octaves))
        let max_oct = (libm::roundf(octaves_val) as i32).max(1);
        if max_oct > 1 {
            let rnd_oct = ((self.rng.next() & 0xFFFF_FFFF) as u32) % 100;
            if rnd_oct < 15 && self.current_octave > 0 {
                self.current_octave -= 1;
            } else if rnd_oct > 85 && self.current_octave < max_oct - 1 {
                self.current_octave += 1;
            }
        } else {
            self.current_octave = 0;
        }

        let total_semitones =
            root_val + (self.current_octave * 12 + self.current_pitch_class as i32) as f32;
        self.current_cv = total_semitones / 12.0;
        self.current_gate = 1.0;
        self.pulse_samples_left = ((0.002 * self.sample_rate) as usize).max(1);
    }

    pub(crate) fn process(
        &mut self,
        inputs: MarkovSequencerNodeInputs,
        outputs: &mut MarkovSequencerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        if context.sample_rate > 0.0 {
            self.sample_rate = context.sample_rate as f32;
        }

        let mat_val = libm::roundf(inputs.matrix.base().clamp(0.0, 3.0)) as usize;
        let scale_val = libm::roundf(inputs.scale.base().clamp(0.0, 7.0)) as u8;
        let root_val = inputs.root.base().clamp(0.0, 11.0);
        let octaves_val = inputs.octaves.base().clamp(1.0, 5.0);
        let rand_val = inputs.randomness.base().clamp(0.0, 2.0);

        let mut cv_buffer = pool.get_audio_buffer(frames, 1);
        let mut gate_buffer = pool.get_audio_buffer(frames, 1);
        let mut pulse_buffer = pool.get_audio_buffer(frames, 1);

        let raw_cv = cv_buffer.as_raw_mut();
        let raw_gate = gate_buffer.as_raw_mut();
        let raw_pulse = pulse_buffer.as_raw_mut();

        if let Some(clk_in) = inputs.clock {
            let clk_raw = clk_in.as_raw();
            let clk_chans = clk_in.channels();

            for i in 0..frames {
                let clk_val = clk_raw[i * clk_chans];

                // Detect clock rising edge (Schmitt trigger threshold at 0.5)
                if clk_val >= 0.5 && self.last_clock < 0.5 {
                    self.step(mat_val, scale_val, root_val, octaves_val, rand_val);
                } else if clk_val < 0.5 {
                    self.current_gate = 0.0;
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
    use super::*;

    #[test]
    fn test_markov_sequencer_strictly_follows_scale_constraints() {
        let mut node = MarkovSequencerNode {
            sample_rate: 48000.0,
            ..Default::default()
        };
        let dorian_scale_mode = 4u8; // SCALE_DORIAN: [0, 2, 3, 5, 7, 9, 10]
        let dorian_degrees = SCALE_DORIAN;

        let total_transitions = 1000;
        for _ in 0..total_transitions {
            node.step(PRESET_POP_LEAD, dorian_scale_mode, 0.0, 2.0, 1.0);
            let semitone = (node.current_cv * 12.0).round() as i32;
            let note_in_octave = semitone.rem_euclid(12);
            let cv = node.current_cv;

            assert!(
                dorian_degrees.contains(&note_in_octave),
                "Generated pitch {note_in_octave} (CV {cv}) must belong to Dorian scale {dorian_degrees:?}"
            );
        }
    }

    #[test]
    fn test_markov_sequencer_all_presets_scale_compliance() {
        let mut node = MarkovSequencerNode {
            sample_rate: 48000.0,
            ..Default::default()
        };
        let minor_scale_mode = 2u8; // SCALE_MINOR: [0, 2, 3, 5, 7, 8, 10]
        let minor_degrees = SCALE_MINOR;

        for preset in [
            PRESET_POP_LEAD,
            PRESET_ACID_BASS,
            PRESET_JAZZ_WALKING,
            PRESET_AMBIENT_DRIFT,
        ] {
            for _ in 0..250 {
                node.step(preset, minor_scale_mode, 2.0, 3.0, 1.2);
                let semitone = ((node.current_cv * 12.0) - 2.0).round() as i32;
                let note_in_octave = semitone.rem_euclid(12);

                assert!(
                    minor_degrees.contains(&note_in_octave),
                    "Preset {preset} generated pitch {note_in_octave} outside minor scale {minor_degrees:?}"
                );
            }
        }
    }
}
