//! CV/Gate output module for hardware synthesizer integration.
//!
//! Converts MIDI note, gate, velocity, and pitch bend signals into
//! control voltage representations suitable for driving analog/modular
//! synthesizers via a DC-coupled audio interface.

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, ProcessContext};

/// Gate high voltage (5V standard).
const GATE_VOLTAGE: f32 = 5.0;

/// Maximum velocity output voltage.
const VELOCITY_MAX_VOLTAGE: f32 = 5.0;

/// MIDI note number for C0 (0V in V/Oct standard).
const REFERENCE_NOTE: f32 = 24.0;

/// Number of semitones per octave.
const SEMITONES_PER_OCTAVE: f32 = crate::constants::SEMITONES_PER_OCTAVE;

/// Default A4 reference frequency in Hz.
const A4_FREQUENCY: f32 = crate::constants::DEFAULT_REFERENCE_FREQUENCY;

/// MIDI note number for A4.
const A4_NOTE: f32 = crate::constants::A4_MIDI_NOTE;

/// Control voltage output mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum CvMode {
    #[default]
    /// Volt-per-octave (Eurorack/Doepfer standard).
    /// C0 (MIDI 24) = 0V, each octave adds 1V.
    VoltPerOctave,
    /// Hz-per-volt (older Korg/Yamaha synths).
    /// Output voltage is proportional to frequency.
    HzPerVolt,
}

impl From<f32> for CvMode {
    fn from(v: f32) -> Self {
        if v >= 0.5 {
            Self::HzPerVolt
        } else {
            Self::VoltPerOctave
        }
    }
}

/// Converts a MIDI note number to voltage using the V/Oct standard.
///
/// C0 (note 24) = 0V, C1 (note 36) = 1V, etc.
#[inline]
fn note_to_voltage_v_per_oct(note: f32) -> f32 {
    (note - REFERENCE_NOTE) / SEMITONES_PER_OCTAVE
}

/// Converts a MIDI note number to voltage using the Hz/V standard.
///
/// Voltage is proportional to the frequency of the note, scaled by `hz_per_volt_scale`.
#[inline]
fn note_to_voltage_hz_per_volt(note: f32, hz_per_volt_scale: f32) -> f32 {
    let freq = A4_FREQUENCY * crate::fast_math::semitone_ratio(note - A4_NOTE);
    freq / hz_per_volt_scale
}

/// A node that converts MIDI note/gate/velocity/pitch-bend to CV/Gate signals
/// for driving hardware synthesizers via a DC-coupled audio interface.
#[audio_node]
#[node(name = "CV Gate", doc = "docs/modules/cv_out.md")]
#[inputs(
    note(Control, required, doc = "MIDI note number (0-127 as f32)."),
    gate(Control, required, doc = "Gate signal (0.0 = off, 1.0 = on)."),
    velocity(Control, doc = "Note velocity (0.0 to 1.0)."),
    pitch_bend(Control, doc = "Pitch bend amount (-1.0 to 1.0).")
)]
#[outputs(
    cv_out(Audio, required, doc = "CV output voltage (V/Oct or Hz/V)."),
    gate_out(Audio, required, doc = "Gate output (0V or 5V)."),
    velocity_out(Audio, doc = "Velocity output (0-5V)."),
    pitch_bend_out(Audio, doc = "Pitch bend CV output.")
)]
#[derive(Debug, Clone)]
pub struct CvGateNode {
    /// CV output mode: V/Oct (0.0) or Hz/V (1.0).
    #[parameter(label = "CV Mode", default = 0.0, min = 0.0, max = 1.0)]
    pub cv_mode: f32,
    /// Portamento/glide time in seconds.
    #[parameter(label = "Glide Time", default = 0.0, min = 0.0, max = 5.0)]
    pub glide_time: f32,
    /// Pitch bend range in semitones.
    #[parameter(label = "Pitch Bend Range", default = 2.0, min = 0.0, max = 48.0)]
    pub pitch_bend_range: f32,
    /// Hz/V scale factor (Hz per volt).
    #[parameter(label = "Hz/V Scale", default = 1000.0, min = 1.0, max = 10000.0)]
    pub hz_per_volt_scale: f32,
    /// Current smoothed voltage for portamento.
    current_voltage: f32,
    /// One-pole lowpass coefficient for glide.
    glide_coeff: f32,
    /// Last known sample rate for recalculating glide coefficient.
    last_sample_rate: f32,
}

impl Default for CvGateNode {
    fn default() -> Self {
        Self {
            cv_mode: 0.0,
            glide_time: 0.0,
            pitch_bend_range: 2.0,
            hz_per_volt_scale: 1000.0,
            current_voltage: 0.0,
            glide_coeff: 1.0,
            last_sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl CvGateNode {
    /// Recalculates the glide coefficient from glide time and sample rate.
    fn update_glide_coeff(&mut self, sample_rate: f32) {
        if !self.glide_time.is_finite()
            || self.glide_time <= 0.0
            || !sample_rate.is_finite()
            || sample_rate <= 0.0
        {
            self.glide_coeff = 1.0;
        } else {
            // One-pole lowpass: coeff = 1 - exp(-1 / (time * sr))
            self.glide_coeff =
                (1.0 - libm::expf(-1.0 / (self.glide_time * sample_rate))).clamp(0.0, 1.0);
        }
    }

    pub fn set_parameter_impl(&mut self, _name: &str, value: crate::graph::DataValue) {
        if value.as_control().is_some_and(|v| !v.is_finite()) {
            return;
        }
        self.update_glide_coeff(self.last_sample_rate);
    }

    /// Called when the node is activated with a given sample rate.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.last_sample_rate = sample_rate as f32;
        self.update_glide_coeff(self.last_sample_rate);
    }
    pub(crate) fn process(
        &mut self,
        inputs: CvGateNodeInputs,
        outputs: &mut CvGateNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        let mode = CvMode::from(self.cv_mode);

        // Read control input values with defaults.
        // The `#[audio_node]` macro provides Control inputs as `Option<f32>`.
        let note_val = inputs.note.filter(|v| v.is_finite()).unwrap_or(60.0);
        let gate_val = inputs.gate.filter(|v| v.is_finite()).unwrap_or(0.0);
        let velocity_val = inputs.velocity.filter(|v| v.is_finite()).unwrap_or(0.8);
        let pitch_bend_val = inputs.pitch_bend.filter(|v| v.is_finite()).unwrap_or(0.0);

        // Recalculate glide if parameters changed
        let sr = context.sample_rate as f32;
        if sr.is_finite() && sr > 0.0 && (sr - self.last_sample_rate).abs() > 1.0 {
            self.last_sample_rate = sr;
            self.update_glide_coeff(sr);
        } else {
            self.update_glide_coeff(self.last_sample_rate);
        }

        // Calculate target CV voltage
        let pitch_bend_offset = pitch_bend_val * self.pitch_bend_range / SEMITONES_PER_OCTAVE;
        let raw_target = match mode {
            CvMode::VoltPerOctave => note_to_voltage_v_per_oct(note_val) + pitch_bend_offset,
            CvMode::HzPerVolt => note_to_voltage_hz_per_volt(
                note_val + pitch_bend_val * self.pitch_bend_range,
                self.hz_per_volt_scale.max(1.0),
            ),
        };
        let target_voltage = if raw_target.is_finite() {
            raw_target
        } else {
            0.0
        };
        if !self.current_voltage.is_finite() {
            self.current_voltage = 0.0;
        }

        // Prepare output buffers
        let mut cv_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let mut gate_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let mut vel_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let mut pb_buf = pool.get_audio_buffer_zeroed(frames, channels);

        let cv_raw = cv_buf.as_raw_mut();
        let gate_raw = gate_buf.as_raw_mut();
        let vel_raw = vel_buf.as_raw_mut();
        let pb_raw = pb_buf.as_raw_mut();

        let gate_output = if gate_val > 0.5 { GATE_VOLTAGE } else { 0.0 };
        let velocity_output = velocity_val.clamp(0.0, 1.0) * VELOCITY_MAX_VOLTAGE;

        for i in 0..frames {
            // Apply portamento/glide
            self.current_voltage += (target_voltage - self.current_voltage) * self.glide_coeff;
            if !self.current_voltage.is_finite() {
                self.current_voltage = target_voltage;
            }

            for ch in 0..channels {
                let idx = i * channels + ch;
                cv_raw[idx] = self.current_voltage;
                gate_raw[idx] = gate_output;
                vel_raw[idx] = velocity_output;
                pb_raw[idx] = pitch_bend_val;
            }
        }

        outputs.set_cv_out(cv_buf, pool);
        outputs.set_gate_out(gate_buf, pool);
        outputs.set_velocity_out(vel_buf, pool);
        outputs.set_pitch_bend_out(pb_buf, pool);
    }

    /// Resets the smoothed portamento voltage while preserving user parameters.
    pub fn reset_impl(&mut self) {
        self.current_voltage = 0.0;
        self.update_glide_coeff(self.last_sample_rate);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn test_volt_per_octave_conversion() {
        // C0 = MIDI 24 = 0V
        let v = note_to_voltage_v_per_oct(24.0);
        assert!(v.abs() < 1e-6, "C0 (note 24) should be 0V, got {v}");

        // C1 = MIDI 36 = 1V
        let v = note_to_voltage_v_per_oct(36.0);
        assert!((v - 1.0).abs() < 1e-6, "C1 (note 36) should be 1V, got {v}");

        // A4 = MIDI 69 = (69-24)/12 = 3.75V
        let v = note_to_voltage_v_per_oct(69.0);
        assert!(
            (v - 3.75).abs() < 1e-6,
            "A4 (note 69) should be 3.75V, got {v}"
        );
    }

    #[test]
    fn test_hz_per_volt_conversion() {
        // A4 = 440Hz, with scale=1000 => 0.44V
        let v = note_to_voltage_hz_per_volt(69.0, 1000.0);
        assert!(
            (v - 0.44).abs() < 0.01,
            "A4 with scale 1000 should be ~0.44V, got {v}"
        );

        // A4 with scale=1 => 440V
        let v = note_to_voltage_hz_per_volt(69.0, 1.0);
        assert!(
            (v - 440.0).abs() < 0.1,
            "A4 with scale 1 should be ~440V, got {v}"
        );
    }

    #[test]
    fn test_gate_output() {
        // Gate high should produce GATE_VOLTAGE (5V)
        let gate_out = if 1.0_f32 > 0.5 { GATE_VOLTAGE } else { 0.0 };
        assert_eq!(gate_out, 5.0);

        // Gate low should produce 0V
        let gate_out = if 0.0_f32 > 0.5 { GATE_VOLTAGE } else { 0.0 };
        assert_eq!(gate_out, 0.0);
    }

    #[test]
    fn test_velocity_scaling() {
        // Full velocity (1.0) -> 5V
        let vel_out = 1.0_f32.clamp(0.0, 1.0) * VELOCITY_MAX_VOLTAGE;
        assert_eq!(vel_out, 5.0);

        // Half velocity (0.5) -> 2.5V
        let vel_out = 0.5_f32.clamp(0.0, 1.0) * VELOCITY_MAX_VOLTAGE;
        assert_eq!(vel_out, 2.5);

        // Zero velocity -> 0V
        let vel_out = 0.0_f32.clamp(0.0, 1.0) * VELOCITY_MAX_VOLTAGE;
        assert_eq!(vel_out, 0.0);
    }

    #[test]
    fn test_portamento_glide() {
        let mut node = CvGateNode {
            glide_time: 0.1, // 100ms glide
            ..CvGateNode::default()
        };
        node.activate_impl(44100.0, 512);

        // Start at 0V
        node.current_voltage = 0.0;

        // Target 1V (C1)
        let target = note_to_voltage_v_per_oct(36.0); // 1.0V

        // The one-pole time constant is glide_time * sample_rate = 4410 samples.
        // Run 10000 samples (~2.3 time constants) to reach ~90% of target.
        let n_samples = 10000;
        let mut voltages = Vec::new();
        for _ in 0..n_samples {
            node.current_voltage += (target - node.current_voltage) * node.glide_coeff;
            voltages.push(node.current_voltage);
        }

        // Should start below target and approach it
        assert!(
            voltages[0] < target,
            "First sample should be below target: {} vs {}",
            voltages[0],
            target
        );
        let last = *voltages.last().unwrap();
        assert!(last > voltages[0], "Voltage should increase over time");
        // After 10000 samples (~2.3 time constants), should be close to target
        assert!(
            (last - target).abs() < 0.5,
            "Should approach target after {n_samples} samples: {last} vs {target}"
        );
    }

    #[test]
    fn test_cv_gate_reset_clears_current_voltage_and_restores_fresh_output() {
        use crate::graph::{DataBatch, DataValue, GraphNode};

        const FRAMES: usize = 32;
        const CHANNELS: usize = 1;
        const GLIDE_TIME: f32 = 0.05;
        const HIGH_NOTE: f32 = 84.0;
        const TARGET_NOTE: f32 = 48.0;
        const GATE_ON: f32 = 1.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            ..ProcessContext::default()
        };

        let mut node = CvGateNode {
            glide_time: GLIDE_TIME,
            ..CvGateNode::default()
        };
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Control(HIGH_NOTE),
                DataValue::Control(GATE_ON),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.current_voltage > 0.0);

        node.reset();

        assert!(node.current_voltage.abs() < f32::EPSILON);
        assert!((node.glide_time - GLIDE_TIME).abs() < f32::EPSILON);

        let mut fresh = CvGateNode {
            glide_time: GLIDE_TIME,
            ..CvGateNode::default()
        };

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Control(TARGET_NOTE),
                DataValue::Control(GATE_ON),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Control(TARGET_NOTE),
                DataValue::Control(GATE_ON),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected CV audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected CV audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "CV output mismatch after reset: {a} vs {b}"
            );
        }
    }
}
