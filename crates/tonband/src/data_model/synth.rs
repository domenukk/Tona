#[cfg(feature = "bevy")]
use bevy_ecs::prelude::Resource;
#[cfg(feature = "bevy")]
use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::fast_math::FastMathExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Presets for drum patterns.
pub enum DrumPattern {
    /// Techno style pattern.
    Techno,
    /// Hip-Hop style pattern.
    HipHop,
    /// Drum and Bass style pattern.
    DnB,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect, Resource))]
/// State of the synthesizer.
pub struct SynthState {
    /// Current preset loaded.
    pub preset: SynthPreset,
    /// Current synthesizer parameters.
    pub params: SynthParametersData,
}

impl Default for SynthState {
    fn default() -> Self {
        Self {
            preset: SynthPreset::Lead,
            params: SynthParametersData::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Supported synthesizer presets.
pub enum SynthPreset {
    /// Bass preset.
    Bass,
    /// Lead preset.
    Lead,
    /// Pad preset.
    Pad,
    /// Pluck preset.
    Pluck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[repr(u8)]
/// LFO Waveform shapes.
pub enum LfoShape {
    #[default]
    /// Sine wave.
    Sine = 0,
    /// Triangle wave.
    Triangle = 1,
    /// Square wave.
    Square = 2,
    /// Sawtooth wave.
    Saw = 3,
    /// Random (Noise).
    Random = 4,
    /// Sample and Hold.
    SampleAndHold = 5,
    /// Smoothly interpolated random targets per cycle.
    SmoothRandom = 6,
}

/// Static array of all LFO shapes in index order.
pub const ALL_LFO_SHAPES: [LfoShape; 7] = [
    LfoShape::Sine,
    LfoShape::Triangle,
    LfoShape::Square,
    LfoShape::Saw,
    LfoShape::Random,
    LfoShape::SampleAndHold,
    LfoShape::SmoothRandom,
];

impl LfoShape {
    #[must_use]
    #[inline]
    pub const fn to_f32(self) -> f32 {
        self as u8 as f32
    }

    #[must_use]
    #[inline]
    pub const fn to_index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub fn from_f32(v: f32) -> Option<Self> {
        if v.is_finite() && v >= 0.0 {
            Self::from_index(v.fast_round() as usize)
        } else {
            None
        }
    }

    #[must_use]
    #[inline]
    pub const fn from_index(idx: usize) -> Option<Self> {
        if idx < ALL_LFO_SHAPES.len() {
            Some(ALL_LFO_SHAPES[idx])
        } else {
            None
        }
    }

    #[must_use]
    pub fn from_name(s: &str) -> Option<Self> {
        let clean = s.trim_start_matches('#').trim();
        if clean.eq_ignore_ascii_case("sin") || clean.eq_ignore_ascii_case("sine") {
            Some(Self::Sine)
        } else if clean.eq_ignore_ascii_case("tri") || clean.eq_ignore_ascii_case("triangle") {
            Some(Self::Triangle)
        } else if clean.eq_ignore_ascii_case("square")
            || clean.eq_ignore_ascii_case("sq")
            || clean.eq_ignore_ascii_case("pulse")
        {
            Some(Self::Square)
        } else if clean.eq_ignore_ascii_case("saw") || clean.eq_ignore_ascii_case("sawtooth") {
            Some(Self::Saw)
        } else if clean.eq_ignore_ascii_case("rand")
            || clean.eq_ignore_ascii_case("random")
            || clean.eq_ignore_ascii_case("noise")
        {
            Some(Self::Random)
        } else if clean.eq_ignore_ascii_case("snh")
            || clean.eq_ignore_ascii_case("sh")
            || clean.eq_ignore_ascii_case("sample_and_hold")
            || clean.eq_ignore_ascii_case("sample_hold")
        {
            Some(Self::SampleAndHold)
        } else if clean.eq_ignore_ascii_case("smooth_random")
            || clean.eq_ignore_ascii_case("smooth_rand")
            || clean.eq_ignore_ascii_case("slewed_random")
        {
            Some(Self::SmoothRandom)
        } else {
            None
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Square => "square",
            Self::Saw => "saw",
            Self::Random => "random",
            Self::SampleAndHold => "sample_and_hold",
            Self::SmoothRandom => "smooth_random",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[repr(u8)]
/// Oscillator waveforms.
pub enum Waveform {
    #[default]
    /// Sawtooth wave.
    Saw = 0,
    /// Square wave.
    Square = 1,
    /// Triangle wave.
    Triangle = 2,
    /// Sine wave.
    Sine = 3,
}

/// Static array of all waveforms in index order.
pub const ALL_WAVEFORMS: [Waveform; 4] = [
    Waveform::Saw,
    Waveform::Square,
    Waveform::Triangle,
    Waveform::Sine,
];

impl Waveform {
    #[must_use]
    #[inline]
    pub const fn to_f32(self) -> f32 {
        self as u8 as f32
    }

    #[must_use]
    #[inline]
    pub const fn to_index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub fn from_f32(v: f32) -> Option<Self> {
        if v.is_finite() && v >= 0.0 {
            Self::from_index(v.fast_round() as usize)
        } else {
            None
        }
    }

    #[must_use]
    #[inline]
    pub const fn from_index(idx: usize) -> Option<Self> {
        if idx < ALL_WAVEFORMS.len() {
            Some(ALL_WAVEFORMS[idx])
        } else {
            None
        }
    }

    #[must_use]
    pub fn from_name(s: &str) -> Option<Self> {
        let clean = s.trim_start_matches('#').trim();
        if clean.eq_ignore_ascii_case("saw") || clean.eq_ignore_ascii_case("sawtooth") {
            Some(Self::Saw)
        } else if clean.eq_ignore_ascii_case("square")
            || clean.eq_ignore_ascii_case("sq")
            || clean.eq_ignore_ascii_case("pulse")
        {
            Some(Self::Square)
        } else if clean.eq_ignore_ascii_case("tri") || clean.eq_ignore_ascii_case("triangle") {
            Some(Self::Triangle)
        } else if clean.eq_ignore_ascii_case("sin") || clean.eq_ignore_ascii_case("sine") {
            Some(Self::Sine)
        } else {
            None
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Saw => "saw",
            Self::Square => "square",
            Self::Triangle => "triangle",
            Self::Sine => "sine",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[repr(u8)]
/// Modulation destinations for LFO.
pub enum LfoDestination {
    #[default]
    /// Modulate pitch.
    Pitch = 0,
    /// Modulate amplitude.
    Amp = 1,
    /// Modulate filter cutoff.
    Filter = 2,
}

/// Static array of all LFO destinations in index order.
pub const ALL_LFO_DESTINATIONS: [LfoDestination; 3] = [
    LfoDestination::Pitch,
    LfoDestination::Amp,
    LfoDestination::Filter,
];

impl LfoDestination {
    #[must_use]
    #[inline]
    pub const fn to_f32(self) -> f32 {
        self as u8 as f32
    }

    #[must_use]
    #[inline]
    pub const fn to_index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub fn from_f32(v: f32) -> Option<Self> {
        if v.is_finite() && v >= 0.0 {
            Self::from_index(v.fast_round() as usize)
        } else {
            None
        }
    }

    #[must_use]
    #[inline]
    pub const fn from_index(idx: usize) -> Option<Self> {
        if idx < ALL_LFO_DESTINATIONS.len() {
            Some(ALL_LFO_DESTINATIONS[idx])
        } else {
            None
        }
    }

    #[must_use]
    pub fn from_name(s: &str) -> Option<Self> {
        let clean = s.trim_start_matches('#').trim();
        if clean.eq_ignore_ascii_case("pitch")
            || clean.eq_ignore_ascii_case("tune")
            || clean.eq_ignore_ascii_case("freq")
        {
            Some(Self::Pitch)
        } else if clean.eq_ignore_ascii_case("amp")
            || clean.eq_ignore_ascii_case("amplitude")
            || clean.eq_ignore_ascii_case("vol")
            || clean.eq_ignore_ascii_case("gain")
        {
            Some(Self::Amp)
        } else if clean.eq_ignore_ascii_case("filter")
            || clean.eq_ignore_ascii_case("cutoff")
            || clean.eq_ignore_ascii_case("lpf")
        {
            Some(Self::Filter)
        } else {
            None
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pitch => "pitch",
            Self::Amp => "amp",
            Self::Filter => "filter",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Parameters for the synthesizer engine.
pub struct SynthParametersData {
    /// Filter cutoff frequency (Hz).
    pub filter_cutoff: f32,
    /// Filter resonance (0.0 to 1.0).
    pub filter_resonance: f32,
    /// Envelope attack time (seconds).
    pub attack: f32,
    /// Envelope decay time (seconds).
    pub decay: f32,
    /// Envelope sustain level (0.0 to 1.0).
    pub sustain: f32,
    /// Envelope release time (seconds).
    pub release: f32,
    /// Oscillator mix/balance.
    pub osc_mix: f32,
    /// LFO depth/amount.
    pub lfo_depth: f32,
    /// LFO rate/frequency (Hz).
    pub lfo_rate: f32,
    /// LFO waveform shape.
    pub lfo_shape: LfoShape,
    /// LFO target destination.
    pub lfo_dest: LfoDestination,
    /// Main oscillator waveform.
    pub waveform: Waveform,
}

impl Default for SynthParametersData {
    fn default() -> Self {
        Self {
            filter_cutoff: 2000.0,
            filter_resonance: 0.1,
            attack: 0.01,
            decay: 0.1,
            sustain: 0.8,
            release: 0.5,
            osc_mix: 0.5,
            lfo_depth: 0.0,
            lfo_rate: 1.0,
            lfo_shape: LfoShape::Sine,
            lfo_dest: LfoDestination::Pitch,
            waveform: Waveform::Saw,
        }
    }
}

impl SynthParametersData {
    #[must_use]
    /// Returns default parameters for Bass preset.
    pub const fn bass() -> Self {
        Self {
            filter_cutoff: 500.0,
            filter_resonance: 0.4,
            attack: 0.01,
            decay: 0.2,
            sustain: 0.4,
            release: 0.1,
            osc_mix: 0.5,
            lfo_depth: 0.1,
            lfo_rate: 2.0,
            lfo_shape: LfoShape::Triangle,
            lfo_dest: LfoDestination::Filter,
            waveform: Waveform::Square,
        }
    }

    #[must_use]
    /// Returns default parameters for Lead preset.
    pub const fn lead() -> Self {
        Self {
            filter_cutoff: 2000.0,
            filter_resonance: 0.2,
            attack: 0.01,
            decay: 0.1,
            sustain: 0.8,
            release: 0.5,
            osc_mix: 0.6,
            lfo_depth: 0.2,
            lfo_rate: 6.0,
            lfo_shape: LfoShape::Sine,
            lfo_dest: LfoDestination::Pitch,
            waveform: Waveform::Saw,
        }
    }

    #[must_use]
    /// Returns default parameters for Pad preset.
    pub const fn pad() -> Self {
        Self {
            filter_cutoff: 800.0,
            filter_resonance: 0.1,
            attack: 1.0,
            decay: 2.0,
            sustain: 1.0,
            release: 2.0,
            osc_mix: 0.5,
            lfo_depth: 0.3,
            lfo_rate: 0.5,
            lfo_shape: LfoShape::Sine,
            lfo_dest: LfoDestination::Filter,
            waveform: Waveform::Triangle,
        }
    }

    #[must_use]
    /// Returns default parameters for Pluck preset.
    pub const fn pluck() -> Self {
        Self {
            filter_cutoff: 1500.0,
            filter_resonance: 0.1,
            attack: 0.001,
            decay: 0.3,
            sustain: 0.0,
            release: 0.3,
            osc_mix: 0.5,
            lfo_depth: 0.0,
            lfo_rate: 1.0,
            lfo_shape: LfoShape::Sine,
            lfo_dest: LfoDestination::Pitch,
            waveform: Waveform::Saw,
        }
    }
}

crate::impl_node_state!(SynthState, "SynthState", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "filter_cutoff" => Some(0),
            "filter_resonance" => Some(1),
            "attack" => Some(2),
            "decay" => Some(3),
            "sustain" => Some(4),
            "release" => Some(5),
            "osc_mix" => Some(6),
            "lfo_depth" => Some(7),
            "lfo_rate" => Some(8),
            "lfo_shape" => Some(9),
            "lfo_dest" => Some(10),
            "waveform" => Some(11),
            _ => None,
        }
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.params.filter_cutoff = value,
            1 => self.params.filter_resonance = value,
            2 => self.params.attack = value,
            3 => self.params.decay = value,
            4 => self.params.sustain = value,
            5 => self.params.release = value,
            6 => self.params.osc_mix = value,
            7 => self.params.lfo_depth = value,
            8 => self.params.lfo_rate = value,
            9 => {
                if let Some(shape) = LfoShape::from_f32(value) {
                    self.params.lfo_shape = shape;
                } else {
                    crate::logging::warn!("SynthState: invalid lfo_shape {value}");
                }
            }
            10 => {
                if let Some(dest) = LfoDestination::from_f32(value) {
                    self.params.lfo_dest = dest;
                } else {
                    crate::logging::warn!("SynthState: invalid lfo_dest {value}");
                }
            }
            11 => {
                if let Some(wave) = Waveform::from_f32(value) {
                    self.params.waveform = wave;
                } else {
                    crate::logging::warn!("SynthState: invalid waveform {value}");
                }
            }
            _ => {
                crate::logging::warn!(
                    "Unknown parameter index in SynthState::set_parameter_fast: {idx}"
                );
            }
        }
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.params.filter_cutoff),
            1 => Some(self.params.filter_resonance),
            2 => Some(self.params.attack),
            3 => Some(self.params.decay),
            4 => Some(self.params.sustain),
            5 => Some(self.params.release),
            6 => Some(self.params.osc_mix),
            7 => Some(self.params.lfo_depth),
            8 => Some(self.params.lfo_rate),
            9 => Some(self.params.lfo_shape.to_f32()),
            10 => Some(self.params.lfo_dest.to_f32()),
            11 => Some(self.params.waveform.to_f32()),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lfo_shape_single_source_of_truth() {
        for (i, &shape) in ALL_LFO_SHAPES.iter().enumerate() {
            assert_eq!(shape.to_index(), i);
            assert_eq!(shape.to_f32(), i as f32);
            assert_eq!(LfoShape::from_index(i), Some(shape));
            assert_eq!(LfoShape::from_f32(i as f32), Some(shape));
            assert_eq!(LfoShape::from_name(shape.as_str()), Some(shape));
        }
        assert_eq!(LfoShape::from_name("#snh"), Some(LfoShape::SampleAndHold));
        assert_eq!(
            LfoShape::from_name("#smooth_random"),
            Some(LfoShape::SmoothRandom)
        );
        assert_eq!(LfoShape::from_index(ALL_LFO_SHAPES.len()), None);
        assert_eq!(LfoShape::from_f32(99.0), None);
        assert_eq!(LfoShape::from_f32(-1.0), None);
    }

    #[test]
    fn test_waveform_single_source_of_truth() {
        for (i, &wave) in ALL_WAVEFORMS.iter().enumerate() {
            assert_eq!(wave.to_index(), i);
            assert_eq!(wave.to_f32(), i as f32);
            assert_eq!(Waveform::from_index(i), Some(wave));
            assert_eq!(Waveform::from_f32(i as f32), Some(wave));
            assert_eq!(Waveform::from_name(wave.as_str()), Some(wave));
        }
        assert_eq!(Waveform::from_index(ALL_WAVEFORMS.len()), None);
        assert_eq!(Waveform::from_f32(99.0), None);
    }

    #[test]
    fn test_lfo_destination_single_source_of_truth() {
        for (i, &dest) in ALL_LFO_DESTINATIONS.iter().enumerate() {
            assert_eq!(dest.to_index(), i);
            assert_eq!(dest.to_f32(), i as f32);
            assert_eq!(LfoDestination::from_index(i), Some(dest));
            assert_eq!(LfoDestination::from_f32(i as f32), Some(dest));
            assert_eq!(LfoDestination::from_name(dest.as_str()), Some(dest));
        }
        assert_eq!(LfoDestination::from_index(ALL_LFO_DESTINATIONS.len()), None);
        assert_eq!(LfoDestination::from_f32(99.0), None);
    }
}
