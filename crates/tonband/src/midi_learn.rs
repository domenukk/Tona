//! MIDI Learn system for mapping hardware MIDI CC controls to engine parameters.
//!
//! This module provides a real-time-safe mechanism for users to "learn" MIDI CC
//! mappings by wiggling a physical knob while a parameter is in learn mode.
//! All storage is pre-allocated to avoid heap allocations on the audio thread.
//!
//! # Example
//!
//! ```
//! use tonband::{graph::NodeId, midi_learn::MidiLearnState};
//!
//! let mut state = MidiLearnState::new();
//! let node = NodeId::default();
//!
//! // Enter learn mode for a parameter
//! state.start_learning(node, "cutoff");
//!
//! // Incoming CC message creates the mapping
//! state.process_cc(0, 74, 64);
//!
//! // Now the parameter tracks the CC value
//! assert!(state.get_param_value(&node, "cutoff").is_some());
//! ```

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::graph::NodeId;

/// Maximum number of simultaneous MIDI mappings.
///
/// Pre-allocated to avoid runtime heap allocations on the audio thread.
const MAX_MAPPINGS: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    16
} else {
    128
};

/// Maximum 7-bit MIDI CC integer value as `f32`.
const MIDI_CC_MAX_F32: f32 = 127.0;

/// Normalized tolerance (`1` MIDI step) for latching in `PickupCross` mode.
const PICKUP_CROSS_TOLERANCE: f32 = 1.0 / MIDI_CC_MAX_F32;

/// Normalized tolerance (`1.5` MIDI steps) for converging and latching in `ValueScaling` mode.
const VALUE_SCALING_LATCH_TOLERANCE: f32 = 1.5 / MIDI_CC_MAX_F32;

/// Hardware MIDI CC takeover behavior when physical knob position differs from software value.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiTakeoverMode {
    /// Immediately jumps parameter to hardware CC value.
    #[default]
    Immediate = 0,
    /// Ignores incoming CC changes until the physical control crosses the current software value.
    PickupCross = 1,
    /// Scales movement proportionally toward the min/max rail until physical and software values converge.
    ValueScaling = 2,
}

/// A single mapping from a MIDI CC source to an engine parameter target.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MidiMapping {
    /// MIDI channel filter. `None` means respond to any channel (omni).
    pub channel: Option<u8>,
    /// MIDI CC controller number (0–127).
    pub cc_number: u8,
    /// The graph node that owns the target parameter.
    pub target_module: NodeId,
    /// Name of the parameter on the target node.
    pub target_param: String,
    /// Minimum output value (mapped from CC value 0).
    pub range_min: f32,
    /// Maximum output value (mapped from CC value 127).
    pub range_max: f32,
    /// Current effective parameter value in `[range_min, range_max]`.
    current_value: f32,
    /// Soft-takeover mode for this mapping.
    #[serde(default)]
    pub takeover_mode: MidiTakeoverMode,
    /// Whether the physical hardware control has latched onto the software value.
    #[serde(default = "default_latched_true")]
    pub is_latched: bool,
    /// Previous normalized hardware CC position in `[0.0, 1.0]`.
    #[serde(default)]
    pub last_hw_normalized: Option<f32>,
}

const fn default_latched_true() -> bool {
    true
}

impl MidiMapping {
    /// Creates a new mapping with default range `[0.0, 1.0]` and immediate takeover.
    #[must_use]
    pub const fn new(
        channel: Option<u8>,
        cc_number: u8,
        target_module: NodeId,
        target_param: String,
    ) -> Self {
        Self {
            channel,
            cc_number,
            target_module,
            target_param,
            range_min: 0.0,
            range_max: 1.0,
            current_value: 0.0,
            takeover_mode: MidiTakeoverMode::Immediate,
            is_latched: true,
            last_hw_normalized: None,
        }
    }

    /// Configures soft-takeover (`PickupCross` or `ValueScaling`), custom range `(range_min, range_max)`,
    /// and initial software parameter value on this mapping.
    #[must_use]
    pub const fn with_takeover(
        mut self,
        range: (f32, f32),
        initial_software_value: f32,
        takeover_mode: MidiTakeoverMode,
    ) -> Self {
        self.range_min = range.0;
        self.range_max = range.1;
        self.current_value = initial_software_value.clamp(range.0, range.1);
        self.takeover_mode = takeover_mode;
        self.is_latched = matches!(takeover_mode, MidiTakeoverMode::Immediate);
        self.last_hw_normalized = None;
        self
    }

    /// Returns the normalized software parameter value in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn normalized_software_value(&self) -> f32 {
        let span = self.range_max - self.range_min;
        if span.abs() <= f32::EPSILON {
            0.0
        } else {
            ((self.current_value - self.range_min) / span).clamp(0.0, 1.0)
        }
    }

    /// Updates the software parameter value from GUI/preset/remote-peer edit and unlatches pickup mode.
    #[inline]
    pub const fn set_software_value(&mut self, new_software_value: f32) {
        self.current_value = new_software_value.clamp(self.range_min, self.range_max);
        if !matches!(self.takeover_mode, MidiTakeoverMode::Immediate) {
            self.is_latched = false;
        }
    }

    /// Checks whether this mapping should respond to the given channel and CC number.
    #[inline]
    fn matches(&self, channel: u8, cc: u8) -> bool {
        cc == self.cc_number && self.channel.is_none_or(|ch| ch == channel)
    }

    /// Updates the internal value from a raw CC value (0–127) respecting `takeover_mode`.
    ///
    /// Returns `true` when hardware input actually updated `current_value` (latched `Immediate`,
    /// latched/crossed `PickupCross`, or scaled `ValueScaling` movement), or `false` when the
    /// CC event was suppressed to prevent a jarring parameter jump.
    #[inline]
    fn update_from_cc(&mut self, value: u8) -> bool {
        let hw_norm = (f32::from(value) / MIDI_CC_MAX_F32).clamp(0.0, 1.0);
        let sw_norm = self.normalized_software_value();
        let span = self.range_max - self.range_min;
        let mut applied = false;

        match self.takeover_mode {
            MidiTakeoverMode::Immediate => {
                self.is_latched = true;
                self.current_value = self.range_min + hw_norm * span;
                applied = true;
            }
            MidiTakeoverMode::PickupCross => {
                if !self.is_latched {
                    let crossed = if let Some(prev_hw) = self.last_hw_normalized {
                        (prev_hw <= sw_norm && hw_norm >= sw_norm)
                            || (prev_hw >= sw_norm && hw_norm <= sw_norm)
                            || (hw_norm - sw_norm).abs() <= PICKUP_CROSS_TOLERANCE
                    } else {
                        (hw_norm - sw_norm).abs() <= PICKUP_CROSS_TOLERANCE
                    };
                    if crossed {
                        self.is_latched = true;
                    }
                }
                if self.is_latched {
                    self.current_value = self.range_min + hw_norm * span;
                    applied = true;
                }
            }
            MidiTakeoverMode::ValueScaling => {
                if self.is_latched {
                    self.current_value = self.range_min + hw_norm * span;
                    applied = true;
                } else if let Some(prev_hw) = self.last_hw_normalized {
                    let delta_hw = hw_norm - prev_hw;
                    if delta_hw.abs() > f32::EPSILON {
                        let new_sw_norm = if delta_hw > 0.0 {
                            let rem_hw = (1.0 - prev_hw).max(PICKUP_CROSS_TOLERANCE);
                            sw_norm + delta_hw * ((1.0 - sw_norm) / rem_hw)
                        } else {
                            let rem_hw = prev_hw.max(PICKUP_CROSS_TOLERANCE);
                            sw_norm + delta_hw * (sw_norm / rem_hw)
                        }
                        .clamp(0.0, 1.0);
                        self.current_value = self.range_min + new_sw_norm * span;
                        if (new_sw_norm - hw_norm).abs() <= VALUE_SCALING_LATCH_TOLERANCE {
                            self.is_latched = true;
                        }
                        applied = true;
                    }
                }
            }
        }
        self.last_hw_normalized = Some(hw_norm);
        applied
    }
}

/// The learn-mode target: which parameter is waiting for a CC assignment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct LearnTarget {
    /// Node that owns the parameter.
    module_id: NodeId,
    /// Name of the parameter to map.
    param_name: String,
}

/// Central MIDI Learn state machine.
///
/// Manages a pre-allocated list of [`MidiMapping`]s and an optional "learning"
/// target. When learning is active, the next incoming CC message automatically
/// creates a mapping to the target parameter.
///
/// # Real-time safety
///
/// The mapping storage is pre-allocated via [`Vec::with_capacity`] to avoid
/// heap allocations during audio processing. The [`process_cc`](Self::process_cc)
/// method is designed to be called from the audio thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidiLearnState {
    /// Active mappings. Pre-allocated to [`MAX_MAPPINGS`].
    mappings: Vec<MidiMapping>,
    /// When `Some`, the next incoming CC will be mapped to this target.
    learning: Option<LearnTarget>,
}

impl Default for MidiLearnState {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiLearnState {
    /// Creates a new, empty `MidiLearnState` with pre-allocated mapping storage.
    #[must_use]
    pub fn new() -> Self {
        Self {
            mappings: Vec::with_capacity(MAX_MAPPINGS),
            learning: None,
        }
    }

    /// Enters learn mode for the given module parameter.
    ///
    /// The next call to [`process_cc`](Self::process_cc) will create a mapping
    /// from the received CC to this parameter, replacing any existing mapping
    /// for the same `(module_id, param_name)` pair.
    pub fn start_learning(&mut self, module_id: NodeId, param_name: &str) {
        self.learning = Some(LearnTarget {
            module_id,
            param_name: String::from(param_name),
        });
    }

    /// Cancels learn mode without creating a mapping.
    pub fn cancel_learning(&mut self) {
        self.learning = None;
    }

    /// Returns `true` if currently in learn mode.
    #[must_use]
    pub const fn is_learning(&self) -> bool {
        self.learning.is_some()
    }

    /// Processes an incoming MIDI CC message and invokes `on_applied(target_module, target_param,
    /// effective_value)` for every matched mapping whose effective parameter value changed under
    /// soft-takeover rules (`Immediate`, `PickupCross`, or `ValueScaling`), performing zero heap
    /// allocations during normal playback.
    pub fn process_cc_and_apply<F>(&mut self, channel: u8, cc: u8, value: u8, mut on_applied: F)
    where
        F: FnMut(NodeId, &str, f32),
    {
        if let Some(target) = self.learning.take() {
            // Remove any existing mapping for this target parameter
            self.mappings.retain(|m| {
                m.target_module != target.module_id || m.target_param != target.param_name
            });

            if self.mappings.len() < MAX_MAPPINGS {
                let mut mapping =
                    MidiMapping::new(Some(channel), cc, target.module_id, target.param_name);
                if mapping.update_from_cc(value) {
                    on_applied(
                        mapping.target_module,
                        &mapping.target_param,
                        mapping.current_value,
                    );
                }
                self.mappings.push(mapping);
            }
            return;
        }

        // Normal mode: update all mappings that match this CC
        for mapping in &mut self.mappings {
            if mapping.matches(channel, cc) && mapping.update_from_cc(value) {
                on_applied(
                    mapping.target_module,
                    &mapping.target_param,
                    mapping.current_value,
                );
            }
        }
    }

    /// Processes an incoming MIDI CC message.
    ///
    /// If the system is in learn mode, a new mapping is created (or an existing
    /// one for the same target is replaced). Otherwise, all matching mappings
    /// have their current value updated.
    ///
    /// # Arguments
    ///
    /// * `channel` — MIDI channel (0–15)
    /// * `cc` — CC controller number (0–127)
    /// * `value` — CC value (0–127)
    pub fn process_cc(&mut self, channel: u8, cc: u8, value: u8) {
        self.process_cc_and_apply(channel, cc, value, |_, _, _| {});
    }

    /// Returns whether the mapping for `(module_id, param_name)` is currently latched onto hardware,
    /// or `None` if no mapping exists.
    #[must_use]
    pub fn is_mapping_latched(&self, module_id: &NodeId, param_name: &str) -> Option<bool> {
        self.mappings
            .iter()
            .find(|m| m.target_module == *module_id && m.target_param == param_name)
            .map(|m| m.is_latched)
    }

    /// Notifies `MidiLearnState` that a parameter was modified externally (GUI drag, preset load,
    /// or remote collaborator edit), unlatching any `PickupCross` or `ValueScaling` binding.
    pub fn notify_software_param_changed(
        &mut self,
        module_id: &NodeId,
        param_name: &str,
        new_software_value: f32,
    ) {
        for mapping in &mut self.mappings {
            if mapping.target_module == *module_id && mapping.target_param == param_name {
                mapping.set_software_value(new_software_value);
            }
        }
    }

    /// Returns the current mapped value for a parameter, or `None` if no mapping exists.
    #[must_use]
    pub fn get_param_value(&self, module_id: &NodeId, param_name: &str) -> Option<f32> {
        self.mappings
            .iter()
            .find(|m| m.target_module == *module_id && m.target_param == param_name)
            .map(|m| m.current_value)
    }

    /// Removes the mapping for the given module parameter, if one exists.
    pub fn remove_mapping(&mut self, module_id: &NodeId, param_name: &str) {
        self.mappings
            .retain(|m| m.target_module != *module_id || m.target_param != param_name);
    }

    /// Removes all mappings and cancels any active learning.
    pub fn clear_all(&mut self) {
        self.mappings.clear();
        self.learning = None;
    }

    /// Returns the number of active mappings.
    #[must_use]
    pub const fn mapping_count(&self) -> usize {
        self.mappings.len()
    }

    /// Returns an iterator over all active mappings.
    pub fn mappings(&self) -> impl Iterator<Item = &MidiMapping> {
        self.mappings.iter()
    }

    /// Adds a mapping directly (e.g. when loading from a saved preset).
    ///
    /// Returns `true` if the mapping was added, `false` if capacity is full.
    pub fn add_mapping(&mut self, mapping: MidiMapping) -> bool {
        if self.mappings.len() >= MAX_MAPPINGS {
            return false;
        }
        self.mappings.push(mapping);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_node_id(val: u64) -> NodeId {
        NodeId(uuid::Uuid::from_u64_pair(0, val))
    }

    #[test]
    fn test_learning_flow() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        // Start learning for "cutoff"
        state.start_learning(node, "cutoff");
        assert!(state.is_learning());

        // Send a CC message — should create mapping
        state.process_cc(0, 74, 64);
        assert!(!state.is_learning());
        assert_eq!(state.mapping_count(), 1);

        // Verify the value is correctly scaled (64/127 ≈ 0.5039)
        let val = state.get_param_value(&node, "cutoff").unwrap();
        assert!((val - 64.0 / 127.0).abs() < 0.001);
    }

    #[test]
    fn test_cancel_learning() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        state.start_learning(node, "cutoff");
        assert!(state.is_learning());

        state.cancel_learning();
        assert!(!state.is_learning());

        // CC should not create a mapping
        state.process_cc(0, 74, 64);
        assert_eq!(state.mapping_count(), 0);
    }

    #[test]
    fn test_value_mapping_with_range() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        // Create a mapping with custom range
        let mapping = MidiMapping {
            channel: Some(0),
            cc_number: 1,
            target_module: node,
            target_param: String::from("volume"),
            range_min: -60.0,
            range_max: 6.0,
            current_value: 0.0,
            takeover_mode: MidiTakeoverMode::Immediate,
            is_latched: true,
            last_hw_normalized: None,
        };
        assert!(state.add_mapping(mapping));

        // Send CC 0 → should map to range_min (-60.0)
        state.process_cc(0, 1, 0);
        let val = state.get_param_value(&node, "volume").unwrap();
        assert!((val - (-60.0)).abs() < 0.01, "expected -60.0, got {val}");

        // Send CC 127 → should map to range_max (6.0)
        state.process_cc(0, 1, 127);
        let val = state.get_param_value(&node, "volume").unwrap();
        assert!((val - 6.0).abs() < 0.01, "expected 6.0, got {val}");

        // Send CC 64 → should map to midpoint (-27.0)
        state.process_cc(0, 1, 64);
        let val = state.get_param_value(&node, "volume").unwrap();
        let expected = -60.0 + (64.0 / 127.0) * 66.0;
        assert!(
            (val - expected).abs() < 0.1,
            "expected ~{expected}, got {val}"
        );
    }

    #[test]
    fn test_multiple_mappings_same_cc_fan_out() {
        let mut state = MidiLearnState::new();
        let node_a = make_node_id(1);
        let node_b = make_node_id(2);

        // Map CC 7 to two different parameters on different nodes
        let mapping_a = MidiMapping {
            channel: None, // omni
            cc_number: 7,
            target_module: node_a,
            target_param: String::from("volume"),
            range_min: 0.0,
            range_max: 1.0,
            current_value: 0.0,
            takeover_mode: MidiTakeoverMode::Immediate,
            is_latched: true,
            last_hw_normalized: None,
        };
        let mapping_b = MidiMapping {
            channel: None,
            cc_number: 7,
            target_module: node_b,
            target_param: String::from("gain"),
            range_min: 0.0,
            range_max: 2.0,
            current_value: 0.0,
            takeover_mode: MidiTakeoverMode::Immediate,
            is_latched: true,
            last_hw_normalized: None,
        };
        state.add_mapping(mapping_a);
        state.add_mapping(mapping_b);

        // Send CC 7 value 127 on channel 5
        state.process_cc(5, 7, 127);

        let val_a = state.get_param_value(&node_a, "volume").unwrap();
        assert!((val_a - 1.0).abs() < 0.01);

        let val_b = state.get_param_value(&node_b, "gain").unwrap();
        assert!((val_b - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_channel_filtering() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        // Map CC 10 on channel 3 only
        let mapping = MidiMapping {
            channel: Some(3),
            cc_number: 10,
            target_module: node,
            target_param: String::from("pan"),
            range_min: -1.0,
            range_max: 1.0,
            current_value: 0.0,
            takeover_mode: MidiTakeoverMode::Immediate,
            is_latched: true,
            last_hw_normalized: None,
        };
        state.add_mapping(mapping);

        // Send CC 10 on channel 0 — should NOT update
        state.process_cc(0, 10, 127);
        let val = state.get_param_value(&node, "pan").unwrap();
        assert!(
            (val - 0.0).abs() < 0.01,
            "should not have changed, got {val}"
        );

        // Send CC 10 on channel 3 — SHOULD update
        state.process_cc(3, 10, 127);
        let val = state.get_param_value(&node, "pan").unwrap();
        assert!((val - 1.0).abs() < 0.01, "should be 1.0, got {val}");
    }

    #[test]
    fn test_omni_channel() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        let mapping = MidiMapping {
            channel: None, // omni — respond to any channel
            cc_number: 1,
            target_module: node,
            target_param: String::from("mod"),
            range_min: 0.0,
            range_max: 1.0,
            current_value: 0.0,
            takeover_mode: MidiTakeoverMode::Immediate,
            is_latched: true,
            last_hw_normalized: None,
        };
        state.add_mapping(mapping);

        // Should respond to any channel
        for ch in 0..16u8 {
            state.process_cc(ch, 1, 100);
            let val = state.get_param_value(&node, "mod").unwrap();
            assert!(val > 0.5, "omni mapping should respond to channel {ch}");
        }
    }

    #[test]
    fn test_remove_mapping() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        state.start_learning(node, "cutoff");
        state.process_cc(0, 74, 64);
        assert_eq!(state.mapping_count(), 1);

        state.remove_mapping(&node, "cutoff");
        assert_eq!(state.mapping_count(), 0);
        assert!(state.get_param_value(&node, "cutoff").is_none());
    }

    #[test]
    fn test_clear_all() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        state.start_learning(node, "a");
        state.process_cc(0, 1, 64);
        state.start_learning(node, "b");
        state.process_cc(0, 2, 64);
        assert_eq!(state.mapping_count(), 2);

        state.clear_all();
        assert_eq!(state.mapping_count(), 0);
        assert!(!state.is_learning());
    }

    #[test]
    fn test_learn_replaces_existing_mapping() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(1);

        // First learn: CC 74
        state.start_learning(node, "cutoff");
        state.process_cc(0, 74, 64);
        assert_eq!(state.mapping_count(), 1);

        // Re-learn same param: CC 71 should replace the old mapping
        state.start_learning(node, "cutoff");
        state.process_cc(0, 71, 100);
        assert_eq!(state.mapping_count(), 1);

        // Old CC 74 should no longer affect the param
        state.process_cc(0, 74, 0);
        let val = state.get_param_value(&node, "cutoff").unwrap();
        assert!(val > 0.5, "should still hold old value from CC 71");
    }

    #[test]
    fn test_serialization_roundtrip() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(42);

        state.start_learning(node, "resonance");
        state.process_cc(2, 71, 100);

        let json = serde_json::to_string(&state).expect("serialize");
        let restored: MidiLearnState = serde_json::from_str(&json).expect("deserialize");

        assert_eq!(restored.mapping_count(), 1);
        let val = restored.get_param_value(&node, "resonance").unwrap();
        let original_val = state.get_param_value(&node, "resonance").unwrap();
        assert!((val - original_val).abs() < 0.001);
    }

    #[test]
    fn test_no_mapping_returns_none() {
        let state = MidiLearnState::new();
        let node = make_node_id(1);
        assert!(state.get_param_value(&node, "nonexistent").is_none());
    }

    #[test]
    fn test_max_mappings_capacity() {
        let mut state = MidiLearnState::new();

        for i in 0..MAX_MAPPINGS {
            let node = make_node_id(i as u64);
            let mapping = MidiMapping::new(None, i as u8, node, String::from("param"));
            assert!(state.add_mapping(mapping), "should accept mapping {i}");
        }

        // One more should fail
        let node = make_node_id(999);
        let mapping = MidiMapping::new(None, 0, node, String::from("overflow"));
        assert!(!state.add_mapping(mapping), "should reject at capacity");
    }

    #[test]
    fn test_midi_learn_binding_and_soft_takeover() {
        let mut state = MidiLearnState::new();
        let node = make_node_id(7);

        // Bind CC #74 to filter cutoff in PickupCross mode with software value at 0.45
        let mapping = MidiMapping::new(Some(0), 74, node, String::from("cutoff")).with_takeover(
            (0.0, 1.0),
            0.45,
            MidiTakeoverMode::PickupCross,
        );
        state.add_mapping(mapping);

        // Hardware starts below 0.45 (CC 10 ≈ 0.078, CC 40 ≈ 0.315) -> should NOT jump software value
        state.process_cc(0, 74, 10);
        assert!((state.get_param_value(&node, "cutoff").unwrap() - 0.45).abs() < 1e-5);
        state.process_cc(0, 74, 40);
        assert!((state.get_param_value(&node, "cutoff").unwrap() - 0.45).abs() < 1e-5);

        // Hardware sweeps across 0.45 (CC 76 ≈ 0.598) -> latches and updates
        state.process_cc(0, 74, 76);
        let latched_val = state.get_param_value(&node, "cutoff").unwrap();
        assert!((latched_val - (76.0 / 127.0)).abs() < 1e-4);

        // Remote peer or GUI edits software value to 0.20 -> unlatches hardware until next cross
        state.notify_software_param_changed(&node, "cutoff", 0.20);
        state.process_cc(0, 74, 70); // Still above 0.20 -> ignored
        assert!((state.get_param_value(&node, "cutoff").unwrap() - 0.20).abs() < 1e-5);
        state.process_cc(0, 74, 12); // Crosses downward past 0.20 -> re-latches!
        assert!((state.get_param_value(&node, "cutoff").unwrap() - (12.0 / 127.0)).abs() < 1e-4);
    }
}
