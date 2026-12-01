#[cfg(feature = "bevy")]
use bevy_ecs::prelude::Resource;
#[cfg(feature = "bevy")]
use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect, Resource))]
#[serde(default)]
/// Global application settings.
pub struct GlobalSettings {
    /// Global beats per minute.
    pub bpm: f32,
    /// Time signature numerator (e.g. 4 in 4/4)
    pub time_signature_num: u8,
    /// Time signature denominator (e.g. 4 in 4/4)
    pub time_signature_den: u8,
    /// Master volume output level (0.0 to 1.0).
    pub master_volume: f32,
}

impl GlobalSettings {
    /// Minimum valid BPM.
    pub const MIN_BPM: f32 = 1.0;
    /// Maximum valid BPM.
    pub const MAX_BPM: f32 = 999.0;
    /// Minimum valid time signature value (numerator or denominator).
    pub const MIN_TIME_SIG: u8 = 1;
    /// Maximum valid time signature value.
    pub const MAX_TIME_SIG: u8 = 64;

    /// Clamps all fields to valid ranges.
    ///
    /// Ensures BPM is within `[MIN_BPM, MAX_BPM]`, time signature values are
    /// within `[MIN_TIME_SIG, MAX_TIME_SIG]`, and master volume is within `[0.0, 1.0]`.
    /// NaN values are replaced with their respective defaults.
    pub fn sanitize(&mut self) {
        if self.bpm.is_nan() || self.bpm.is_infinite() {
            self.bpm = 120.0;
        }
        self.bpm = self.bpm.clamp(Self::MIN_BPM, Self::MAX_BPM);

        self.time_signature_num = self
            .time_signature_num
            .clamp(Self::MIN_TIME_SIG, Self::MAX_TIME_SIG);
        self.time_signature_den = self
            .time_signature_den
            .clamp(Self::MIN_TIME_SIG, Self::MAX_TIME_SIG);

        if self.master_volume.is_nan() || self.master_volume.is_infinite() {
            self.master_volume = 0.8;
        }
        self.master_volume = self.master_volume.clamp(0.0, 1.0);
    }
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            time_signature_num: 4,
            time_signature_den: 4,
            master_volume: 0.8,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
/// IDs of the default voice nodes in the audio graph.
#[cfg_attr(feature = "bevy", derive(Reflect, Resource))]
pub struct DefaultVoiceNodeIds {
    /// MIDI Input Node ID.
    pub midi: crate::graph::NodeId,
    /// Note to Frequency Node ID.
    pub note_to_freq: crate::graph::NodeId,
    /// Envelope Node ID.
    pub env: crate::graph::NodeId,
    /// Oscillator Node ID.
    pub osc: crate::graph::NodeId,
    /// Gain Node ID.
    pub gain: crate::graph::NodeId,
    /// Output Node ID.
    pub output: crate::graph::NodeId,
    /// Visualizer Node ID.
    pub vis: crate::graph::NodeId,
    /// Drum Machine Node ID.
    pub drums: crate::graph::NodeId,
    /// Drum Gain Node ID.
    pub drum_gain: crate::graph::NodeId,
    /// Filter Node ID.
    pub filter: crate::graph::NodeId,
    /// Reverb Node ID.
    pub reverb: crate::graph::NodeId,
    /// Mixer Node ID.
    pub mixer: crate::graph::NodeId,
    /// Universal Sequencer Node ID.
    pub sequencer: crate::graph::NodeId,
    /// Keyboard Input Node ID.
    pub keyboard: crate::graph::NodeId,
}

crate::impl_node_state!(GlobalSettings, "GlobalSettings");
