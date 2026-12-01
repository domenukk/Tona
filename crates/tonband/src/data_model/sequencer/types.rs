#[cfg(feature = "bevy")]
use bevy_reflect::{Reflect, prelude::ReflectDefault};
use serde::{Deserialize, Serialize};

use super::Scale;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
pub struct HarmonyMarker {
    pub scale: Scale,
    pub root_note: u8,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Grid size for quantization.
pub enum QuantizeGrid {
    #[default]
    /// 1/16th note (1 step)
    Grid1_16,
    /// 1/4 note (4 steps)
    Grid1_4,
    /// 1/8th note (2 steps)
    Grid1_8,
    /// 1/8th note triplet (1.33 steps)
    Grid1_8T,
    /// 1/16th note triplet (0.66 steps)
    Grid1_16T,
    /// 1/32nd note (0.5 steps)
    Grid1_32,
    /// 1/64th note (0.25 steps)
    Grid1_64,
}

impl QuantizeGrid {
    #[must_use]
    pub fn next(self, dir: i32) -> Self {
        let grids = [
            Self::Grid1_4,
            Self::Grid1_8,
            Self::Grid1_8T,
            Self::Grid1_16,
            Self::Grid1_16T,
            Self::Grid1_32,
            Self::Grid1_64,
        ];
        let mut idx = grids.iter().position(|&x| x == self).unwrap_or(3) as i32;
        idx = (idx + dir).clamp(0, (grids.len() - 1) as i32);
        grids[idx as usize]
    }

    /// Returns the grid size in 16th-note steps (used for pattern quantization).
    #[must_use]
    pub fn to_step_size(self) -> f32 {
        match self {
            Self::Grid1_16 => 1.0,
            Self::Grid1_4 => 4.0,
            Self::Grid1_8 => 2.0,
            Self::Grid1_8T => 4.0 / 3.0,
            Self::Grid1_16T => 2.0 / 3.0,
            Self::Grid1_32 => 0.5,
            Self::Grid1_64 => 0.25,
        }
    }

    /// Returns the grid size in beats (used for timeline quantization).
    #[must_use]
    pub fn to_beat_size(self) -> f64 {
        match self {
            Self::Grid1_16 => 0.25,
            Self::Grid1_4 => 1.0,
            Self::Grid1_8 => 0.5,
            Self::Grid1_8T => 1.0 / 3.0,
            Self::Grid1_16T => 1.0 / 6.0,
            Self::Grid1_32 => 0.125,
            Self::Grid1_64 => 0.0625,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Direction of pattern playback.
pub enum PlaybackDirection {
    #[default]
    /// Forward playback (0, 1, 2, 3...)
    Forward,
    /// Backward playback (...3, 2, 1, 0)
    Backward,
    /// Random step selection.
    Random,
    /// Back and forth playback (0, 1, 2, 3, 2, 1, 0...)
    PingPong,
    /// Random walk (current step + -1, 0, or 1)
    Drunk,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Arpeggiator processing mode for chords on a single step.
pub enum ArpMode {
    #[default]
    /// Play all notes in the chord simultaneously (default).
    Off,
    /// Re-trigger the notes in ascending pitch order.
    Up,
    /// Re-trigger the notes in descending pitch order.
    Down,
    /// Re-trigger the notes in random order.
    Random,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
/// Conditions for a note to trigger.
pub enum TrigCondition {
    #[default]
    /// Always trigger (if probability passes).
    Always,
    /// Trigger only on specific cycles (e.g., 1st of 2, 2nd of 4).
    Cycle(u8, u8),
    /// Only on the very first time the pattern plays.
    First,
    /// Every time except the first.
    NotFirst,
    /// If the previous trig in the same track fired.
    Pre,
    /// If the previous trig in the same track did NOT fire.
    NotPre,
    /// If "Fill" mode is active.
    Fill,
    /// If "Fill" mode is NOT active.
    NotFill,
    /// If the previous track's last trig fired.
    Neighbour,
    /// If the previous track's last trig did NOT fire.
    NotNeighbour,
    /// Random coin-flip (50% chance independent of probability).
    Random,
}

impl core::fmt::Display for TrigCondition {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Always => write!(f, "ALWAYS"),
            Self::Cycle(a, b) => write!(f, "{a}:{b}"),
            Self::First => write!(f, "1ST"),
            Self::NotFirst => write!(f, "!1ST"),
            Self::Pre => write!(f, "PRE"),
            Self::NotPre => write!(f, "!PRE"),
            Self::Fill => write!(f, "FILL"),
            Self::NotFill => write!(f, "!FILL"),
            Self::Neighbour => write!(f, "NEI"),
            Self::NotNeighbour => write!(f, "!NEI"),
            Self::Random => write!(f, "RND"),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
/// Maps a control voltage (CV) output to a target node and parameter.
pub struct CvMapping {
    pub target_node: crate::graph::NodeId,
    pub target_param: crate::data_model::arranger::ParameterId,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
pub enum FollowAction {
    #[default]
    None,
    Next,
    Previous,
    Random,
}
