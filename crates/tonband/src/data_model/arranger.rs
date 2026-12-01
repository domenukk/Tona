use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClipMidiEvent {
    pub beat_offset: f64,
    pub event: crate::events::MidiEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ClipData {
    String(String),
    Pattern(u8),
    Midi(Vec<ClipMidiEvent>),
    Video(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum WarpMode {
    #[default]
    None,
    PhaseVocoder,
    Granular,
    Elastique,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WarpMarker {
    pub sample_offset: u64,
    pub beat_offset: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct PitchCurve {
    #[serde(flatten)]
    pub lane: crate::data_model::AutomationLane<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Clip {
    pub start_beat: f64,
    pub length_beats: f64,
    pub start_bar: u32,
    pub length_bars: u32,
    pub track_target: usize,
    pub data: ClipData,
    pub preset_override: Option<u8>,
    #[serde(default)]
    pub detected_bpm: Option<f32>,
    #[serde(default)]
    pub target_duration_beats: Option<f64>,
    #[serde(default)]
    pub fade_in_beats: f64,
    #[serde(default)]
    pub fade_out_beats: f64,
    #[serde(default)]
    pub warp_mode: WarpMode,
    #[serde(default)]
    pub warp_markers: Vec<WarpMarker>,
    #[serde(default)]
    pub pitch_curve: Option<PitchCurve>,
    /// Optional override for the underlying pattern length (in steps)
    #[serde(default)]
    pub length_override: Option<usize>,
    /// Dynamic length variations applied sequentially each time the pattern loops
    #[serde(default)]
    pub dynamic_length_variations: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutomationEvent {
    pub trigger_beat: f64,
    pub track_target: usize,
    pub parameter_name: String,
    pub value: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum StandardParameter {
    #[default]
    Gain,
    Pan,
    Pitch,
    Cutoff,
    Resonance,
    Bpm,
    // Add more as needed
}

impl StandardParameter {
    /// Zero-allocation conversion to `&'static str`.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Gain => "Gain",
            Self::Pan => "Pan",
            Self::Pitch => "Pitch",
            Self::Cutoff => "Cutoff",
            Self::Resonance => "Resonance",
            Self::Bpm => "Bpm",
        }
    }
}

impl core::fmt::Display for StandardParameter {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ParameterId {
    Standard(StandardParameter),
    Custom(alloc::borrow::Cow<'static, str>),
}

impl ParameterId {
    /// Zero-allocation conversion to `&str`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Standard(p) => p.as_str(),
            Self::Custom(s) => s.as_ref(),
        }
    }
}

impl core::fmt::Display for ParameterId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Default for ParameterId {
    fn default() -> Self {
        Self::Standard(StandardParameter::Gain)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct AutomationCurve {
    pub node_target: crate::graph::NodeId,
    pub target_param: ParameterId,
    /// Flatten ensures JSON structure matches the old `points: Vec<AutomationPoint>` for backwards compatibility
    #[serde(flatten)]
    pub lane: crate::data_model::AutomationLane<f32>,
}

impl AutomationCurve {
    #[must_use]
    pub fn evaluate_at(&self, current_pos: f64) -> f32 {
        self.lane.evaluate_at(current_pos)
    }

    /// Evaluates a whole block of samples efficiently.
    pub fn evaluate_block(
        &self,
        start_pos: f64,
        beats_per_sample: f64,
        frames: usize,
        output: &mut [f32],
    ) {
        self.lane
            .evaluate_block(start_pos, beats_per_sample, frames, output);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// Marker for a time signature change on the timeline.
pub struct TimeSignatureMarker {
    /// Position in beats where this time signature takes effect.
    pub position_beats: f64,
    /// Numerator of the time signature (e.g. 4 in 4/4).
    pub numerator: u32,
    /// Denominator of the time signature (e.g. 4 in 4/4).
    pub denominator: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
/// State of the arranger, including clips and automation.
pub struct ArrangerState {
    /// Clips in the arrangement.
    pub clips: Vec<Clip>,
    /// Automation events — deprecated in favor of `automation_curves`.
    #[deprecated(
        since = "0.1.0",
        note = "Use `automation_curves` (Vec<AutomationCurve>) instead for continuous, interpolated automation"
    )]
    #[serde(default, skip_serializing)]
    pub automation_events: Vec<AutomationEvent>,
    /// Automation curves.
    pub automation_curves: Vec<AutomationCurve>,
    /// Time signature changes on the timeline. Should be sorted by `position_beats`.
    #[serde(default)]
    pub time_signatures: Vec<TimeSignatureMarker>,
    /// Indicates if a track is currently overridden by the Clip Launcher.
    #[serde(default)]
    pub track_overrides: Vec<bool>,
    /// Optional pre-rendered frozen cache paths mapped by track index.
    #[serde(default)]
    pub track_frozen_caches: hashbrown::HashMap<usize, String>,
}

impl ArrangerState {
    /// Returns the time signature at the given beat position.
    /// Defaults to 4/4 if no markers are present or if the position is before the first marker.
    #[must_use]
    pub fn time_signature_at(&self, beat: f64) -> (u32, u32) {
        let mut current = (4, 4);
        for marker in &self.time_signatures {
            if marker.position_beats <= beat {
                current = (marker.numerator, marker.denominator);
            } else {
                break;
            }
        }
        current
    }

    /// Set whether a track is overridden by the clip launcher.
    pub fn set_track_override(&mut self, track: usize, overridden: bool) {
        if track >= self.track_overrides.len() {
            self.track_overrides.resize(track + 1, false);
        }
        self.track_overrides[track] = overridden;
    }

    /// Clear all track overrides (Back to Arrangement).
    pub fn clear_track_overrides(&mut self) {
        self.track_overrides.fill(false);
    }
}

crate::impl_node_state!(ArrangerState, "Arranger", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, _name: &str, _value: crate::graph::DataValue) {}
    fn get_parameter(&self, _name: &str) -> Option<crate::graph::DataValue> {
        None
    }
    fn get_external_assets(&self) -> alloc::vec::Vec<alloc::string::String> {
        let mut assets = alloc::vec::Vec::new();
        for clip in &self.clips {
            if let ClipData::String(path) = &clip.data {
                if !path.is_empty() {
                    assets.push(path.clone());
                }
            } else if let ClipData::Video(path) = &clip.data
                && !path.is_empty()
            {
                assets.push(path.clone());
            }
        }
        for path in self.track_frozen_caches.values() {
            if !path.is_empty() {
                assets.push(path.clone());
            }
        }
        assets
    }
    fn set_external_asset(&mut self, old_path: &str, new_path: &str) {
        for clip in &mut self.clips {
            if let ClipData::String(path) = &mut clip.data {
                if path == old_path {
                    *path = String::from(new_path);
                }
            } else if let ClipData::Video(path) = &mut clip.data
                && path == old_path
            {
                *path = new_path.to_string();
            }
        }
        for path in self.track_frozen_caches.values_mut() {
            if path == old_path {
                *path = String::from(new_path);
            }
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_time_signature_at() {
        let mut state = ArrangerState::default();

        // Default should be 4/4
        assert_eq!(state.time_signature_at(0.0), (4, 4));
        assert_eq!(state.time_signature_at(10.0), (4, 4));

        state.time_signatures.push(TimeSignatureMarker {
            position_beats: 4.0,
            numerator: 3,
            denominator: 4,
        });
        state.time_signatures.push(TimeSignatureMarker {
            position_beats: 10.0,
            numerator: 5,
            denominator: 4,
        });

        assert_eq!(state.time_signature_at(0.0), (4, 4));
        assert_eq!(state.time_signature_at(3.9), (4, 4));
        assert_eq!(state.time_signature_at(4.0), (3, 4));
        assert_eq!(state.time_signature_at(5.0), (3, 4));
        assert_eq!(state.time_signature_at(9.9), (3, 4));
        assert_eq!(state.time_signature_at(10.0), (5, 4));
        assert_eq!(state.time_signature_at(20.0), (5, 4));
    }
}
