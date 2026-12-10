//! Serializable [`MasterBusState`] synchronized with transparent zero-config [`super::MasterBusNode`] defaults.

use serde::{Deserialize, Serialize};

use super::{
    super::{
        compressor::CompressorState,
        eq::EqState,
        limiter::LimiterState,
        loudness_normalizer::{MAKEUP_MAX_DB_DEFAULT, TARGET_LUFS_DEFAULT},
        spectral_balancer::{
            HIGH_MIN_FRACTION_DEFAULT, LOW_MAX_FRACTION_DEFAULT, MUD_MAX_FRACTION_DEFAULT,
        },
        true_peak_maximizer::MAXIMIZER_DEFAULT_DRIVE_DB,
    },
    DEFAULT_MASTER_PRESET_ID, EXCITER_MAX_FREQ_HZ, EXCITER_MIN_FREQ_HZ, MASTER_COMP_ATTACK,
    MASTER_COMP_KNEE, MASTER_COMP_MAKEUP, MASTER_COMP_RATIO, MASTER_COMP_RELEASE,
    MASTER_COMP_SC_HPF, MASTER_COMP_THRESH, MASTER_EQ_HIGH_FREQ, MASTER_EQ_HIGH_GAIN,
    MASTER_EQ_LOW_FREQ, MASTER_EQ_LOW_GAIN, MASTER_EQ_PEAK1_FREQ, MASTER_EQ_PEAK1_GAIN,
    MASTER_EQ_PEAK1_Q, MASTER_EQ_PEAK2_FREQ, MASTER_EQ_PEAK2_GAIN, MASTER_EQ_PEAK2_Q,
    MASTER_EXCITER_DRIVE, MASTER_EXCITER_FREQ_HZ, MASTER_EXCITER_MIX, MASTER_LIMITER_CEILING,
    MASTER_LIMITER_OVERSAMPLE, MASTER_LIMITER_RELEASE, MASTER_MAXIMIZER_CEILING_DBTP,
    MASTER_MONO_AMOUNT, MASTER_MONO_CROSSOVER_HZ, MASTER_MONO_WIDTH, MASTER_STAGE_BYPASSED,
    MASTER_STAGE_ENABLED, MONO_MAX_CROSSOVER_HZ, MONO_MAX_WIDTH, MONO_MIN_CROSSOVER_HZ, UNIT_MAX,
    UNIT_MIN,
};
use crate::graph::DataValue;

const COMP_SC_HPF_MAX_HZ: f32 = 500.0;
const MAXIMIZER_DRIVE_MAX_DB: f32 = 24.0;
const MAXIMIZER_CEILING_MIN_DB: f32 = -24.0;
const LOUDNESS_TARGET_MIN_LUFS: f32 = -24.0;
const LOUDNESS_RANGE_MAX_DB: f32 = 48.0;
const BALANCE_LOW_MIN_FRAC: f32 = 0.3;
const BALANCE_MUD_MIN_FRAC: f32 = 0.1;
const BALANCE_HIGH_MAX_FRAC: f32 = 0.3;

#[inline]
#[must_use]
fn normalize_bypass_flag(value: f32) -> f32 {
    if value.clamp(UNIT_MIN, UNIT_MAX) == MASTER_STAGE_ENABLED {
        MASTER_STAGE_ENABLED
    } else {
        MASTER_STAGE_BYPASSED
    }
}

/// Serializable state for [`super::MasterBusNode`], defaulting to the spectrally neutral
/// zero-config mastering profile (`MasterBusPreset::Default`, `preset = 0.0`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MasterBusState {
    /// Four-band parametric master EQ state (flat `0.0 dB` at `90 / 320 / 4000 (Q=0.9) / 6800 Hz`).
    pub eq: EqState,
    /// Bus glue compressor state (`-14.0 dB`, `1.5:1`, `25 / 160 ms`, `6.0 dB` knee, `110 Hz` SC HPF).
    pub comp: CompressorState,
    /// Look-ahead brickwall limiter state (`-1.2 dB` ceiling, `120 ms` release, oversampling on).
    pub limiter: LimiterState,
    /// Mastering preset ID (`0` = Default, `1` = Club, `2` = Warm, `3` = Dynamic,
    /// `4` = Cinematic, `5` = Transparent).
    pub preset: f32,
    /// Sub-bass mono crossover frequency (Hz).
    pub mono_crossover: f32,
    /// Sub-bass mono amount (`0.0..=1.0`).
    pub mono_amount: f32,
    /// Stereo width above crossover (`0.0..=2.0`).
    pub mono_width: f32,
    /// `MonoMaker` bypass flag (`0.0` = enabled, `1.0` = bypassed).
    pub mono_off: f32,
    /// Exciter high-pass frequency (Hz).
    pub exciter_freq: f32,
    /// Exciter drive (`0.0..=1.0`).
    pub exciter_drive: f32,
    /// Exciter wet mix (`0.0..=1.0`).
    pub exciter_mix: f32,
    /// Exciter bypass flag (`0.0` = active, `1.0` = bypassed; bypassed by default).
    pub exciter_off: f32,
    /// True-peak maximizer input drive (dB).
    pub maximizer_drive: f32,
    /// Final 4× true-peak maximizer ceiling (dBTP).
    pub maximizer_ceiling: f32,
    /// Programme loudness normalizer target (LUFS).
    pub loudness_target: f32,
    /// Programme loudness normalizer max upward makeup (dB).
    pub loudness_range: f32,
    /// Programme loudness normalizer bypass flag (`0.0` = active, `1.0` = bypassed; bypassed by default).
    pub loudness_off: f32,
    /// Spectral balancer low-band dominance ceiling.
    pub balance_low_max: f32,
    /// Spectral balancer low-mid mud ceiling.
    pub balance_mud_max: f32,
    /// Spectral balancer high-band presence floor.
    pub balance_high_min: f32,
    /// Spectral balancer bypass flag (`0.0` = active, `1.0` = bypassed; bypassed by default).
    pub balance_off: f32,
}

impl Default for MasterBusState {
    fn default() -> Self {
        Self {
            eq: EqState {
                low_freq: MASTER_EQ_LOW_FREQ,
                low_gain: MASTER_EQ_LOW_GAIN,
                peak1_freq: MASTER_EQ_PEAK1_FREQ,
                peak1_gain: MASTER_EQ_PEAK1_GAIN,
                peak1_q: MASTER_EQ_PEAK1_Q,
                peak2_freq: MASTER_EQ_PEAK2_FREQ,
                peak2_gain: MASTER_EQ_PEAK2_GAIN,
                peak2_q: MASTER_EQ_PEAK2_Q,
                high_freq: MASTER_EQ_HIGH_FREQ,
                high_gain: MASTER_EQ_HIGH_GAIN,
                ..EqState::default()
            },
            comp: CompressorState {
                threshold_db: MASTER_COMP_THRESH,
                ratio: MASTER_COMP_RATIO,
                attack_ms: MASTER_COMP_ATTACK,
                release_ms: MASTER_COMP_RELEASE,
                makeup_db: MASTER_COMP_MAKEUP,
                knee_db: MASTER_COMP_KNEE,
                sidechain_hpf: MASTER_COMP_SC_HPF,
                sc_hpf_hz: MASTER_COMP_SC_HPF,
                ..CompressorState::default()
            },
            limiter: LimiterState {
                ceiling: MASTER_LIMITER_CEILING,
                release: MASTER_LIMITER_RELEASE,
                oversample: MASTER_LIMITER_OVERSAMPLE,
                ..LimiterState::default()
            },
            preset: DEFAULT_MASTER_PRESET_ID,
            mono_crossover: MASTER_MONO_CROSSOVER_HZ,
            mono_amount: MASTER_MONO_AMOUNT,
            mono_width: MASTER_MONO_WIDTH,
            mono_off: MASTER_STAGE_ENABLED,
            exciter_freq: MASTER_EXCITER_FREQ_HZ,
            exciter_drive: MASTER_EXCITER_DRIVE,
            exciter_mix: MASTER_EXCITER_MIX,
            exciter_off: MASTER_STAGE_BYPASSED,
            maximizer_drive: MAXIMIZER_DEFAULT_DRIVE_DB,
            maximizer_ceiling: MASTER_MAXIMIZER_CEILING_DBTP,
            loudness_target: TARGET_LUFS_DEFAULT,
            loudness_range: MAKEUP_MAX_DB_DEFAULT,
            loudness_off: MASTER_STAGE_BYPASSED,
            balance_low_max: LOW_MAX_FRACTION_DEFAULT,
            balance_mud_max: MUD_MAX_FRACTION_DEFAULT,
            balance_high_min: HIGH_MIN_FRACTION_DEFAULT,
            balance_off: MASTER_STAGE_BYPASSED,
        }
    }
}

impl MasterBusState {
    fn set_stage_control(&mut self, name: &str, v: f32) {
        if let Some(n) = name.strip_prefix("mono_") {
            match n {
                "crossover" | "freq" => {
                    self.mono_crossover = v.clamp(MONO_MIN_CROSSOVER_HZ, MONO_MAX_CROSSOVER_HZ);
                }
                "amount" => self.mono_amount = v.clamp(UNIT_MIN, UNIT_MAX),
                "width" | "stereo_width" => self.mono_width = v.clamp(UNIT_MIN, MONO_MAX_WIDTH),
                "off" => self.mono_off = normalize_bypass_flag(v),
                _ => {}
            }
        } else if let Some(n) = name.strip_prefix("exciter_") {
            match n {
                "freq" => self.exciter_freq = v.clamp(EXCITER_MIN_FREQ_HZ, EXCITER_MAX_FREQ_HZ),
                "drive" => self.exciter_drive = v.clamp(UNIT_MIN, UNIT_MAX),
                "mix" => self.exciter_mix = v.clamp(UNIT_MIN, UNIT_MAX),
                "off" => self.exciter_off = normalize_bypass_flag(v),
                _ => {}
            }
        } else if let Some(n) = name.strip_prefix("maximizer_") {
            match n {
                "drive" => self.maximizer_drive = v.clamp(UNIT_MIN, MAXIMIZER_DRIVE_MAX_DB),
                "ceiling" => self.maximizer_ceiling = v.clamp(MAXIMIZER_CEILING_MIN_DB, UNIT_MIN),
                _ => {}
            }
        } else if let Some(n) = name.strip_prefix("loudness_") {
            match n {
                "target" => self.loudness_target = v.clamp(LOUDNESS_TARGET_MIN_LUFS, UNIT_MIN),
                "range" | "max_makeup" => {
                    self.loudness_range = v.clamp(UNIT_MIN, LOUDNESS_RANGE_MAX_DB);
                }
                "off" => self.loudness_off = normalize_bypass_flag(v),
                _ => {}
            }
        } else if let Some(n) = name.strip_prefix("balance_") {
            match n {
                "low_max" => self.balance_low_max = v.clamp(BALANCE_LOW_MIN_FRAC, UNIT_MAX),
                "mud_max" => self.balance_mud_max = v.clamp(BALANCE_MUD_MIN_FRAC, UNIT_MAX),
                "high_min" => self.balance_high_min = v.clamp(UNIT_MIN, BALANCE_HIGH_MAX_FRAC),
                "off" => self.balance_off = normalize_bypass_flag(v),
                _ => {}
            }
        } else if name == "preset" || name == "style" {
            self.preset = v;
        }
    }

    #[must_use]
    fn get_stage_control(&self, name: &str) -> Option<f32> {
        if let Some(n) = name.strip_prefix("mono_") {
            match n {
                "crossover" | "freq" => Some(self.mono_crossover),
                "amount" => Some(self.mono_amount),
                "width" | "stereo_width" => Some(self.mono_width),
                "off" => Some(self.mono_off),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("exciter_") {
            match n {
                "freq" => Some(self.exciter_freq),
                "drive" => Some(self.exciter_drive),
                "mix" => Some(self.exciter_mix),
                "off" => Some(self.exciter_off),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("maximizer_") {
            match n {
                "drive" => Some(self.maximizer_drive),
                "ceiling" => Some(self.maximizer_ceiling),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("loudness_") {
            match n {
                "target" => Some(self.loudness_target),
                "range" | "max_makeup" => Some(self.loudness_range),
                "off" => Some(self.loudness_off),
                _ => None,
            }
        } else if let Some(n) = name.strip_prefix("balance_") {
            match n {
                "low_max" => Some(self.balance_low_max),
                "mud_max" => Some(self.balance_mud_max),
                "high_min" => Some(self.balance_high_min),
                "off" => Some(self.balance_off),
                _ => None,
            }
        } else if name == "preset" || name == "style" {
            Some(self.preset)
        } else {
            None
        }
    }
}

crate::impl_node_state!(MasterBusState, "MasterBus", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if value.as_control().is_some_and(|v| !v.is_finite()) {
            return;
        }
        if let Some(sub) = name.strip_prefix("eq_") {
            crate::data_model::NodeState::set_parameter(&mut self.eq, sub, value);
        } else if let Some(sub) = name.strip_prefix("comp_") {
            if sub == "sc_hpf" || sub == "sidechain_hpf" {
                if let Some(v) = value.as_control() {
                    let clamped = v.clamp(UNIT_MIN, COMP_SC_HPF_MAX_HZ);
                    self.comp.sidechain_hpf = clamped;
                    self.comp.sc_hpf_hz = clamped;
                }
            } else {
                crate::data_model::NodeState::set_parameter(&mut self.comp, sub, value);
            }
        } else if let Some(sub) = name.strip_prefix("limiter_") {
            crate::data_model::NodeState::set_parameter(&mut self.limiter, sub, value);
        } else if let Some(v) = value.as_control() {
            self.set_stage_control(name, v);
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if let Some(sub) = name.strip_prefix("eq_") {
            crate::data_model::NodeState::get_parameter(&self.eq, sub)
        } else if let Some(sub) = name.strip_prefix("comp_") {
            if sub == "sc_hpf" || sub == "sidechain_hpf" {
                Some(DataValue::Control(self.comp.sidechain_hpf))
            } else {
                crate::data_model::NodeState::get_parameter(&self.comp, sub)
            }
        } else if let Some(sub) = name.strip_prefix("limiter_") {
            crate::data_model::NodeState::get_parameter(&self.limiter, sub)
        } else {
            self.get_stage_control(name).map(DataValue::Control)
        }
    }
});
