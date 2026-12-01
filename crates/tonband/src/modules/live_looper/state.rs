//! Serializable state and command types for [`super::LiveLooperNode`].

use serde::{Deserialize, Serialize};

pub(super) const DEFAULT_MIX: f32 = 0.5;
pub(super) const DEFAULT_OVERDUB: f32 = 1.0;
pub(super) const DEFAULT_DECAY: f32 = 0.0;
pub(super) const DEFAULT_FEEDBACK: f32 = 1.0;
pub(super) const DEFAULT_SPEED: f32 = 1.0;
pub(super) const DEFAULT_REVERSE: f32 = 0.0;
pub(super) const DEFAULT_QUANTIZE: f32 = 0.0;
pub(super) const QUANTIZE_DEFAULT_STATE: f32 = 1.0;
pub(super) const DEFAULT_LOW_CUT: f32 = 0.0;
pub(super) const DEFAULT_HIGH_CUT: f32 = 1.0;
pub(super) const TRIGGER_THRESHOLD: f32 = 0.5;

const PARAM_MIX: &str = "mix";
const PARAM_OVERDUB: &str = "overdub";
const PARAM_DECAY: &str = "decay";
const PARAM_FEEDBACK: &str = "feedback";
const PARAM_SPEED: &str = "speed";
const PARAM_REVERSE: &str = "reverse";
const PARAM_QUANTIZE: &str = "quantize";
const PARAM_LOW_CUT: &str = "low_cut";
const PARAM_HIGH_CUT: &str = "high_cut";
const PARAM_RECORD: &str = "record";
const PARAM_PLAY: &str = "play";
const PARAM_SOURCE: &str = "source";
const DEFAULT_SOURCE: f32 = 16.0;

/// `LiveLooperCommand` enum.
#[derive(Debug)]
pub enum LiveLooperCommand {
    ToggleLayerMute(usize),
    ClearLoop,
    UndoLayer,
    RedoLayer,
    ToggleReverse,
    ExportToSlot(u8),
    ExportToSlotWithBuffer {
        slot: usize,
        buffer: spin::Mutex<Option<alloc::vec::Vec<f32>>>,
    },
}

impl LiveLooperCommand {
    /// Wraps a pre-allocated Core 0 `Vec<f32>` for zero-allocation real-time looper export.
    #[must_use]
    pub const fn export_to_slot_with_buffer(slot: usize, buffer: alloc::vec::Vec<f32>) -> Self {
        Self::ExportToSlotWithBuffer {
            slot,
            buffer: spin::Mutex::new(Some(buffer)),
        }
    }
}

impl Clone for LiveLooperCommand {
    fn clone(&self) -> Self {
        match self {
            Self::ToggleLayerMute(idx) => Self::ToggleLayerMute(*idx),
            Self::ClearLoop => Self::ClearLoop,
            Self::UndoLayer => Self::UndoLayer,
            Self::RedoLayer => Self::RedoLayer,
            Self::ToggleReverse => Self::ToggleReverse,
            Self::ExportToSlot(slot) => Self::ExportToSlot(*slot),
            Self::ExportToSlotWithBuffer { slot, buffer } => Self::ExportToSlotWithBuffer {
                slot: *slot,
                buffer: spin::Mutex::new(buffer.try_lock().and_then(|guard| guard.clone())),
            },
        }
    }
}

/// `LiveLooperState` struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct LiveLooperState {
    pub record: f32,
    pub play: f32,
    pub mix: f32,
    pub overdub: f32,
    pub decay: f32,
    pub feedback: f32,
    pub speed: f32,
    pub reverse: bool,
    pub quantize: f32,
    pub low_cut: f32,
    pub high_cut: f32,
    pub source: f32,
}

impl Default for LiveLooperState {
    fn default() -> Self {
        Self {
            record: DEFAULT_QUANTIZE,
            play: DEFAULT_QUANTIZE,
            mix: DEFAULT_MIX,
            overdub: DEFAULT_OVERDUB,
            decay: DEFAULT_DECAY,
            feedback: DEFAULT_FEEDBACK,
            speed: DEFAULT_SPEED,
            reverse: false,
            quantize: QUANTIZE_DEFAULT_STATE,
            low_cut: DEFAULT_LOW_CUT,
            high_cut: DEFAULT_HIGH_CUT,
            source: DEFAULT_SOURCE,
        }
    }
}

crate::impl_node_state!(LiveLooperState, "LiveLooper", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            PARAM_MIX => Some(0),
            PARAM_OVERDUB => Some(1),
            PARAM_DECAY => Some(2),
            PARAM_FEEDBACK => Some(3),
            PARAM_SPEED => Some(4),
            PARAM_REVERSE => Some(5),
            PARAM_QUANTIZE => Some(6),
            PARAM_LOW_CUT => Some(7),
            PARAM_HIGH_CUT => Some(8),
            PARAM_RECORD => Some(9),
            PARAM_PLAY => Some(10),
            PARAM_SOURCE => Some(11),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, v: f32) {
        if !v.is_finite() {
            return;
        }
        match idx {
            0 => self.mix = v,
            1 => self.overdub = v,
            2 => self.decay = v,
            3 => self.feedback = v,
            4 => self.speed = v,
            5 => self.reverse = v > TRIGGER_THRESHOLD,
            6 => self.quantize = v,
            7 => self.low_cut = v,
            8 => self.high_cut = v,
            9 => self.record = v,
            10 => self.play = v,
            11 => self.source = v,
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.mix),
            1 => Some(self.overdub),
            2 => Some(self.decay),
            3 => Some(self.feedback),
            4 => Some(self.speed),
            5 => Some(if self.reverse { 1.0 } else { 0.0 }),
            6 => Some(self.quantize),
            7 => Some(self.low_cut),
            8 => Some(self.high_cut),
            9 => Some(self.record),
            10 => Some(self.play),
            11 => Some(self.source),
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            if let Some(idx) = self.parameter_index(name) {
                self.set_parameter_fast(idx, v);
            } else {
                crate::logging::warn!(
                    "Unknown parameter in LiveLooperState::set_parameter: {name}"
                );
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<crate::graph::DataValue> {
        self.parameter_index(name)
            .and_then(|idx| self.get_parameter_fast(idx))
            .map(crate::graph::DataValue::Control)
    }
});
