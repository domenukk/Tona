//! Serializable [`PitchLockState`] and canonical 21-scale quantization interval tables
//! (`0..=20`) shared between [`super::PitchLockNode`] and `Tona`'s `scale:` SSOT.

use serde::{Deserialize, Serialize};

use crate::graph::DataValue;

/// Pitch target resolution mode for `PitchLockNode`: diatonic scale quantization (`#scale`).
pub const PITCH_LOCK_MODE_SCALE: u8 = 0;
/// Pitch target resolution mode for `PitchLockNode`: MIDI melody lock (`#melody`).
pub const PITCH_LOCK_MODE_MELODY: u8 = 1;
/// Pitch target resolution mode for `PitchLockNode`: polyphonic 4-voice chord harmonizer (`#chord`).
pub const PITCH_LOCK_MODE_CHORD: u8 = 2;

/// Maximum valid scale preset index in [`SCALE_INTERVALS`] (`0..=20`).
pub const MAX_PITCH_LOCK_SCALE_INDEX: u8 = 20;

/// Scale interval tables (semitones from root in `[0, 11]`) re-exported from [`crate::theory::ALL_SCALE_INTERVALS_U8`].
pub use crate::theory::ALL_SCALE_INTERVALS_U8 as SCALE_INTERVALS;

/// State for the `PitchLock` module.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct PitchLockState {
    /// How fast it corrects pitch (`0.0` = slow, `1.0` = instant).
    pub speed: f32,
    /// Amount of correction (`0.0` = none, `1.0` = full).
    pub amount: f32,
    /// Dry/wet mix (`0.0` = dry, `1.0` = wet).
    pub mix: f32,
    /// Root pitch class (`0` = C, `1` = C#, ..., `11` = B).
    pub root: u8,
    /// Scale index into [`SCALE_INTERVALS`] (`0..=20`).
    pub scale: u8,
    /// Pitch target mode (`0 = Scale`, `1 = Melody`, `2 = Chord`).
    pub mode: u8,
    /// Whether to apply formant preservation.
    pub formant_preserve: bool,
    /// Additional formant spectral tilt shift in semitones (`-12.0..12.0`).
    pub formant_shift: f32,
    /// Post-quantization pitch transpose offset in semitones (`-24.0..24.0`).
    pub pitch_shift: f32,
    /// Stereo spread across chord harmony voices (`0.0..1.0`).
    pub spread: f32,
    /// Center lead vocal level mixed beneath chord harmonies (`0.0..1.0`).
    pub dry: f32,
    /// Optional known reference pitch of the incoming vocal in Hz (`0.0` = auto-detect via YIN).
    pub reference_pitch: f32,
}

impl Default for PitchLockState {
    fn default() -> Self {
        Self {
            speed: 0.5,
            amount: 1.0,
            mix: 1.0,
            root: 0,
            scale: 0,
            mode: PITCH_LOCK_MODE_SCALE,
            formant_preserve: true,
            formant_shift: 0.0,
            pitch_shift: 0.0,
            spread: 0.65,
            dry: 0.35,
            reference_pitch: 0.0,
        }
    }
}

crate::impl_node_state!(PitchLockState, "PitchLock", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(val) = value.as_control() {
            if !val.is_finite() {
                return;
            }
            match name {
                "speed" | "retune" => self.speed = val.clamp(0.0, 1.0),
                "amount" => self.amount = val.clamp(0.0, 1.0),
                "mix" => self.mix = val.clamp(0.0, 1.0),
                "root" | "key" => self.root = (val.clamp(0.0, 127.0) as u8) % 12,
                "scale" => {
                    self.scale = (val.clamp(0.0, f32::from(MAX_PITCH_LOCK_SCALE_INDEX)) as u8)
                        .min(MAX_PITCH_LOCK_SCALE_INDEX);
                }
                "mode" => self.mode = (val.clamp(0.0, 2.0) as u8).min(2),
                "formant_preserve" => self.formant_preserve = val > 0.5,
                "formant_shift" | "formant" => self.formant_shift = val.clamp(-12.0, 12.0),
                "pitch_shift" | "transpose" => self.pitch_shift = val.clamp(-24.0, 24.0),
                "spread" | "width" => self.spread = val.clamp(0.0, 1.0),
                "dry" => self.dry = val.clamp(0.0, 1.0),
                "reference_pitch" | "base_pitch" => self.reference_pitch = val.clamp(-1.0, 1200.0),
                _ => {
                    crate::logging::warn!(
                        "Unknown parameter in PitchLockState::set_parameter: {name}"
                    );
                }
            }
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "speed" | "retune" => Some(DataValue::Control(self.speed)),
            "amount" => Some(DataValue::Control(self.amount)),
            "mix" => Some(DataValue::Control(self.mix)),
            "root" | "key" => Some(DataValue::Control(f32::from(self.root))),
            "scale" => Some(DataValue::Control(f32::from(self.scale))),
            "mode" => Some(DataValue::Control(f32::from(self.mode))),
            "formant_preserve" => Some(DataValue::Control(if self.formant_preserve {
                1.0
            } else {
                0.0
            })),
            "formant_shift" | "formant" => Some(DataValue::Control(self.formant_shift)),
            "pitch_shift" | "transpose" => Some(DataValue::Control(self.pitch_shift)),
            "spread" | "width" => Some(DataValue::Control(self.spread)),
            "dry" => Some(DataValue::Control(self.dry)),
            "reference_pitch" | "base_pitch" => Some(DataValue::Control(self.reference_pitch)),
            _ => None,
        }
    }
});
