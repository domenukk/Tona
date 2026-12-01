use serde::{Deserialize, Serialize};

use crate::fast_math::FastMathExt;

fn deserialize_bool_or_f32<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoolOrF32Visitor;
    impl serde::de::Visitor<'_> for BoolOrF32Visitor {
        type Value = f32;
        fn expecting(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            formatter.write_str("a boolean or float in 0.0..=1.0")
        }
        fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
            Ok(if v { 1.0 } else { 0.0 })
        }
        fn visit_f32<E: serde::de::Error>(self, v: f32) -> Result<Self::Value, E> {
            Ok(v.clamp(0.0, 1.0))
        }
        fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
            Ok(crate::fast_math::f64_to_f32_soft_free(v).clamp(0.0, 1.0))
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok((v as f32).clamp(0.0, 1.0))
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok((v as f32).clamp(0.0, 1.0))
        }
    }
    deserializer.deserialize_any(BoolOrF32Visitor)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WavetableState {
    pub frequency: f32,
    #[serde(default)]
    pub pitch: f32,
    pub morph: f32,
    pub oversample: bool,
    /// Spectral morphing blend (`0.0..=1.0`).
    #[serde(default, deserialize_with = "deserialize_bool_or_f32")]
    pub spectral_morph: f32,
    pub unison: u32,
    pub spread: f32,
    pub detune: f32,
    pub midi_controlled: bool,
    pub legato: bool,
    pub vel_curve: f32,
    pub vel_to_amp: f32,
    pub vel_to_cutoff_st: f32,
    pub vel_to_filter_env: f32,
    pub vel_to_attack: f32,
    pub vel_to_sample_offset: f32,
    pub release_vel_to_release: f32,
    pub window: u32,
    pub custom_table_size: f32,
    pub gain: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

impl Default for WavetableState {
    fn default() -> Self {
        Self {
            frequency: 440.0,
            pitch: 0.0,
            morph: 0.0,
            oversample: false,
            spectral_morph: 0.0,
            unison: 1,
            spread: 0.0,
            detune: 0.0,
            midi_controlled: false,
            legato: false,
            vel_curve: 0.0,
            vel_to_amp: 0.85,
            vel_to_cutoff_st: 24.0,
            vel_to_filter_env: 0.5,
            vel_to_attack: -0.4,
            vel_to_sample_offset: 0.0,
            release_vel_to_release: -0.3,
            window: 1,
            custom_table_size: 2048.0,
            gain: 1.0,
            attack: 0.01,
            decay: 0.1,
            sustain: 0.8,
            release: 0.2,
        }
    }
}

crate::impl_node_state!(WavetableState, "Wavetable", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "freq" | "frequency" => Some(0),
            "morph" | "position" | "wavetable_pos" | "wavetable_morph" => Some(1),
            "oversample" => Some(2),
            "custom_table_size" => Some(3),
            "spectral_morph" => Some(4),
            "unison" | "voices" => Some(5),
            "spread" | "wavetable_spread" => Some(6),
            "detune" => Some(7),
            "midi_controlled" => Some(8),
            "window" => Some(9),
            "legato" => Some(10),
            "vel_curve" => Some(11),
            "vel_to_amp" => Some(12),
            "vel_to_cutoff" | "vel_to_cutoff_st" => Some(13),
            "vel_to_filter_env" => Some(14),
            "vel_to_attack" => Some(15),
            "vel_to_sample_offset" => Some(16),
            "release_vel_to_release" => Some(17),
            "gain" | "vol" | "volume" | "level" => Some(18),
            "attack" => Some(19),
            "decay" => Some(20),
            "sustain" => Some(21),
            "release" => Some(22),
            "pitch" | "pitch_offset" => Some(23),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.frequency = value.clamp(0.0, 20000.0),
            1 => self.morph = value.clamp(0.0, 1.0),
            2 => self.oversample = value > 0.5,
            3 => self.custom_table_size = value.clamp(256.0, 8192.0),
            4 => self.spectral_morph = value.clamp(0.0, 1.0),
            5 => self.unison = (value.fast_round() as u32).clamp(1, 8),
            6 => self.spread = value.clamp(0.0, 1.0),
            7 => self.detune = value.clamp(0.0, 1.0),
            8 => self.midi_controlled = value > 0.5,
            9 => self.window = value.clamp(0.0, 3.0) as u32,
            10 => self.legato = value >= 0.5,
            11 => self.vel_curve = value.clamp(-1.0, 1.0),
            12 => self.vel_to_amp = value.clamp(0.0, 1.0),
            13 => self.vel_to_cutoff_st = value.clamp(-60.0, 60.0),
            14 => self.vel_to_filter_env = value.clamp(-1.0, 1.0),
            15 => self.vel_to_attack = value.clamp(-1.0, 1.0),
            16 => self.vel_to_sample_offset = value.clamp(0.0, 0.5),
            17 => self.release_vel_to_release = value.clamp(-1.0, 1.0),
            18 => self.gain = value.clamp(0.0, 16.0),
            19 => self.attack = value.clamp(0.0005, 10.0),
            20 => self.decay = value.clamp(0.001, 20.0),
            21 => self.sustain = value.clamp(0.0, 1.0),
            22 => self.release = value.clamp(0.001, 20.0),
            23 => self.pitch = value.clamp(-24.0, 24.0),
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.frequency),
            1 => Some(self.morph),
            2 => Some(if self.oversample { 1.0 } else { 0.0 }),
            3 => Some(self.custom_table_size),
            4 => Some(self.spectral_morph),
            5 => Some(self.unison as f32),
            6 => Some(self.spread),
            7 => Some(self.detune),
            8 => Some(if self.midi_controlled { 1.0 } else { 0.0 }),
            9 => Some(self.window as f32),
            10 => Some(if self.legato { 1.0 } else { 0.0 }),
            11 => Some(self.vel_curve),
            12 => Some(self.vel_to_amp),
            13 => Some(self.vel_to_cutoff_st),
            14 => Some(self.vel_to_filter_env),
            15 => Some(self.vel_to_attack),
            16 => Some(self.vel_to_sample_offset),
            17 => Some(self.release_vel_to_release),
            18 => Some(self.gain),
            19 => Some(self.attack),
            20 => Some(self.decay),
            21 => Some(self.sustain),
            22 => Some(self.release),
            23 => Some(self.pitch),
            _ => None,
        }
    }
});
