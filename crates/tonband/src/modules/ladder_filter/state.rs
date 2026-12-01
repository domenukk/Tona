//! Serializable state snapshot for [`super::LadderFilterNode`].

use serde::{Deserialize, Serialize};

use super::{
    DEFAULT_STATE_CUTOFF_HZ, OVERSAMPLE_ON_THRESHOLD, PARAM_BASS, PARAM_BASS_COMP,
    PARAM_COMPENSATION, PARAM_CUTOFF, PARAM_DRIVE, PARAM_DRV, PARAM_FILTER_TYPE,
    PARAM_IDX_BASS_COMP, PARAM_IDX_CUTOFF, PARAM_IDX_DRIVE, PARAM_IDX_FILTER_TYPE,
    PARAM_IDX_OVERSAMPLE, PARAM_IDX_RESONANCE, PARAM_OVERSAMPLE, PARAM_RES, PARAM_RESONANCE,
    PARAM_TYPE,
};
use crate::dsp::zdf_ladder::DEFAULT_BASS_COMP;

/// `LadderFilterState` struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LadderFilterState {
    /// The `cutoff`.
    pub cutoff: f32,
    /// The `resonance`.
    pub resonance: f32,
    /// The `filter_type`.
    pub filter_type: f32,
    /// The `drive`.
    pub drive: f32,
    /// The `oversample`.
    pub oversample: bool,
    /// Passband bass compensation (`0.0..=1.0`).
    pub bass_comp: f32,
}

impl Default for LadderFilterState {
    fn default() -> Self {
        Self {
            cutoff: DEFAULT_STATE_CUTOFF_HZ,
            resonance: 0.0,
            filter_type: 0.0,
            drive: 0.0,
            oversample: true,
            bass_comp: DEFAULT_BASS_COMP,
        }
    }
}

crate::impl_node_state!(LadderFilterState, "Ladder Filter", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            PARAM_CUTOFF => Some(PARAM_IDX_CUTOFF),
            PARAM_RES | PARAM_RESONANCE => Some(PARAM_IDX_RESONANCE),
            PARAM_DRIVE | PARAM_DRV => Some(PARAM_IDX_DRIVE),
            PARAM_OVERSAMPLE => Some(PARAM_IDX_OVERSAMPLE),
            PARAM_FILTER_TYPE | PARAM_TYPE => Some(PARAM_IDX_FILTER_TYPE),
            PARAM_BASS_COMP | PARAM_COMPENSATION | PARAM_BASS => Some(PARAM_IDX_BASS_COMP),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            PARAM_IDX_CUTOFF => self.cutoff = value,
            PARAM_IDX_RESONANCE => self.resonance = value,
            PARAM_IDX_DRIVE => self.drive = value,
            PARAM_IDX_OVERSAMPLE => self.oversample = value > OVERSAMPLE_ON_THRESHOLD,
            PARAM_IDX_FILTER_TYPE => self.filter_type = value,
            PARAM_IDX_BASS_COMP => self.bass_comp = value.clamp(0.0, 1.0),
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            PARAM_IDX_CUTOFF => Some(self.cutoff),
            PARAM_IDX_RESONANCE => Some(self.resonance),
            PARAM_IDX_DRIVE => Some(self.drive),
            PARAM_IDX_OVERSAMPLE => Some(if self.oversample { 1.0 } else { 0.0 }),
            PARAM_IDX_FILTER_TYPE => Some(self.filter_type),
            PARAM_IDX_BASS_COMP => Some(self.bass_comp),
            _ => None,
        }
    }
});
