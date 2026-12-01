//! Serializable state for [`super::PerformanceFxNode`].

use serde::{Deserialize, Serialize};

/// Persistent parameter state for `PerformanceFxNode`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceFxState {
    pub stutter: f32,
    pub tape_stop: f32,
    pub bitcrush: f32,
    pub filter_sweep: f32,
    pub reverse: f32,
    pub avalanche: f32,
    #[serde(alias = "stutter_div")]
    pub stutter_division: f32,
    pub gate: f32,
    pub pitch_rise: f32,
    pub mix: f32,
}

impl Default for PerformanceFxState {
    fn default() -> Self {
        Self {
            stutter: 0.0,
            tape_stop: 0.0,
            bitcrush: 0.0,
            filter_sweep: 0.0,
            reverse: 0.0,
            avalanche: 0.0,
            stutter_division: 2.0,
            gate: 0.0,
            pitch_rise: 0.0,
            mix: 1.0,
        }
    }
}

crate::impl_node_state!(PerformanceFxState, "PerformanceFx", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "stutter" => Some(0),
            "tape_stop" => Some(1),
            "bitcrush" => Some(2),
            "filter_sweep" => Some(3),
            "reverse" => Some(4),
            "avalanche" => Some(5),
            "stutter_div" | "stutter_division" => Some(6),
            "gate" => Some(7),
            "pitch_rise" => Some(8),
            "mix" => Some(9),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, v: f32) {
        match idx {
            0 => self.stutter = v,
            1 => self.tape_stop = v,
            2 => self.bitcrush = v,
            3 => self.filter_sweep = v,
            4 => self.reverse = v,
            5 => self.avalanche = v,
            6 => self.stutter_division = v,
            7 => self.gate = v,
            8 => self.pitch_rise = v,
            9 => self.mix = v,
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.stutter),
            1 => Some(self.tape_stop),
            2 => Some(self.bitcrush),
            3 => Some(self.filter_sweep),
            4 => Some(self.reverse),
            5 => Some(self.avalanche),
            6 => Some(self.stutter_division),
            7 => Some(self.gate),
            8 => Some(self.pitch_rise),
            9 => Some(self.mix),
            _ => None,
        }
    }
});
