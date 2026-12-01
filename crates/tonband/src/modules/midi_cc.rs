use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, DataValue, ProcessContext};

/// `MidiCCState` struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiCCState {
    /// The `cc_number`.
    pub cc_number: u8,
    /// The `channel`.
    pub channel: i8, // -1 for Omni
    /// The `min`.
    pub min: f32,
    /// The `max`.
    pub max: f32,
}
impl Default for MidiCCState {
    fn default() -> Self {
        Self {
            cc_number: 1, // Mod Wheel
            channel: 0,   // Channel 1
            min: 0.0,
            max: 1.0,
        }
    }
}
/// `MidiCCNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "MidiCc", doc = "docs/modules/midi_cc.md", manual_state)]
#[inputs(
    midi_in(Midi, required, doc = "MIDI Input events"),
    cc(Control, default = 1.0, min = 0.0, max = 127.0, doc = "CC Number"),
    channel(Control, default = 0.0, min = -1.0, max = 15.0, doc = "Channel (-1 for Omni)"),
    min(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Min value"),
    max(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Max value")
)]
#[outputs(out(Control, required, doc = "Control signal (min - max)"))]
pub struct MidiCCNode {
    /// The `current_value`.
    pub current_value: f32,
    /// The `cc`.
    pub cc: f32,
    /// The `channel`.
    pub channel: f32,
    /// The `min`.
    pub min: f32,
    /// The `max`.
    pub max: f32,
}
impl Default for MidiCCNode {
    fn default() -> Self {
        Self {
            current_value: 0.0,
            cc: 1.0,
            channel: 0.0,
            min: 0.0,
            max: 1.0,
        }
    }
}

impl MidiCCNode {
    pub(crate) fn process(
        &mut self,
        inputs: MidiCCNodeInputs,
        outputs: &mut MidiCCNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        self.cc = inputs.cc.base();
        self.channel = inputs.channel.base();
        self.min = inputs.min.base();
        self.max = inputs.max.base();

        if let Some(events) = inputs.midi_in {
            for timed_event in events.iter() {
                use crate::events::MidiEvent;
                if let MidiEvent::ControlChange {
                    channel,
                    controller,
                    value,
                } = timed_event.event
                {
                    let target_channel = self.channel as i8;
                    let target_cc = self.cc as u8;
                    if (target_channel == -1 || target_channel == channel as i8)
                        && controller == target_cc
                    {
                        self.current_value = self.min + (value * (self.max - self.min));
                    }
                }
            }
            pool.return_midi_buffer(events);
        }
        outputs.set_out(self.current_value, pool);
    }
}

crate::impl_node_state!(MidiCCState, "MIDI CC", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "cc" => Some(0),
            "channel" => Some(1),
            "min" => Some(2),
            "max" => Some(3),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, index: u32, value: f32) {
        if !value.is_finite() {
            return;
        }
        match index {
            0 => self.cc_number = value.clamp(0.0, 127.0) as u8,
            1 => self.channel = value.clamp(-1.0, 15.0) as i8,
            2 => self.min = value,
            3 => self.max = value,
            _ => {}
        }
    }
    fn get_parameter_fast(&self, index: u32) -> Option<f32> {
        match index {
            0 => Some(f32::from(self.cc_number)),
            1 => Some(f32::from(self.channel)),
            2 => Some(self.min),
            3 => Some(self.max),
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control()
            && let Some(idx) = self.parameter_index(name)
        {
            self.set_parameter_fast(idx, v);
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        self.parameter_index(name)
            .and_then(|idx| self.get_parameter_fast(idx))
            .map(DataValue::Control)
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::NodeState;

    #[test]
    fn test_midi_cc_state_defaults() {
        let state = MidiCCState::default();
        assert_eq!(state.cc_number, 1, "Default CC should be mod wheel (1)");
        assert_eq!(state.channel, 0, "Default channel should be 0 (ch 1)");
        assert!(state.min.abs() < f32::EPSILON);
        assert!((state.max - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_midi_cc_node_defaults() {
        let node = MidiCCNode::default();
        assert!(node.current_value.abs() < f32::EPSILON);
        assert!((node.cc - 1.0).abs() < f32::EPSILON);
        assert!(node.channel.abs() < f32::EPSILON);
        assert!(node.min.abs() < f32::EPSILON);
        assert!((node.max - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_midi_cc_state_set_get_cc() {
        let mut state = MidiCCState::default();
        state.set_parameter("cc", DataValue::Control(64.0));
        let val = state.get_parameter("cc");
        match val {
            Some(DataValue::Control(v)) => {
                assert!(
                    (v - 64.0).abs() < f32::EPSILON,
                    "CC number should be 64, got {v}"
                );
            }
            _ => panic!("Expected Control value for cc"),
        }
    }

    #[test]
    fn test_midi_cc_state_set_get_channel() {
        let mut state = MidiCCState::default();
        state.set_parameter("channel", DataValue::Control(-1.0));
        let val = state.get_parameter("channel");
        match val {
            Some(DataValue::Control(v)) => {
                assert!(
                    (v - (-1.0)).abs() < f32::EPSILON,
                    "Channel should be -1 (omni), got {v}"
                );
            }
            _ => panic!("Expected Control value for channel"),
        }
    }

    #[test]
    fn test_midi_cc_state_set_get_range() {
        let mut state = MidiCCState::default();
        state.set_parameter("min", DataValue::Control(0.2));
        state.set_parameter("max", DataValue::Control(0.8));

        match state.get_parameter("min") {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.2).abs() < f32::EPSILON, "Min should be 0.2, got {v}");
            }
            _ => panic!("Expected Control value for min"),
        }
        match state.get_parameter("max") {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.8).abs() < f32::EPSILON, "Max should be 0.8, got {v}");
            }
            _ => panic!("Expected Control value for max"),
        }
    }

    #[test]
    fn test_midi_cc_state_unknown_parameter() {
        let state = MidiCCState::default();
        assert!(state.get_parameter("nonexistent").is_none());
    }

    /// Helper to apply CC filtering logic (replicates `MidiCCNode::process` core).
    fn apply_cc_event(node: &mut MidiCCNode, event: crate::events::MidiEvent) {
        use crate::events::MidiEvent;
        if let MidiEvent::ControlChange {
            channel,
            controller,
            value,
        } = event
        {
            let target_channel = node.channel as i8;
            let target_cc = node.cc as u8;
            if (target_channel == -1 || target_channel == channel as i8) && controller == target_cc
            {
                node.current_value = node.min + (value * (node.max - node.min));
            }
        }
    }

    #[test]
    fn test_midi_cc_automation_updates_correct_parameter() {
        let mut node = MidiCCNode {
            cc: 1.0,
            channel: 0.0,
            min: 0.0,
            max: 1.0,
            ..Default::default()
        };

        // Send CC 1 on channel 0 with value 0.5.
        apply_cc_event(
            &mut node,
            crate::events::MidiEvent::ControlChange {
                channel: 0,
                controller: 1,
                value: 0.5,
            },
        );
        assert!(
            (node.current_value - 0.5).abs() < f32::EPSILON,
            "CC 1 value 0.5 should produce output 0.5, got {}",
            node.current_value
        );

        // Send different CC (CC 7) on same channel — should be ignored.
        apply_cc_event(
            &mut node,
            crate::events::MidiEvent::ControlChange {
                channel: 0,
                controller: 7,
                value: 1.0,
            },
        );
        assert!(
            (node.current_value - 0.5).abs() < f32::EPSILON,
            "CC 7 should be ignored, value should still be 0.5, got {}",
            node.current_value
        );

        // Verify min/max range mapping.
        node.min = 0.2;
        node.max = 0.8;
        apply_cc_event(
            &mut node,
            crate::events::MidiEvent::ControlChange {
                channel: 0,
                controller: 1,
                value: 0.5,
            },
        );
        let expected = 0.2 + (0.5 * (0.8 - 0.2));
        assert!(
            (node.current_value - expected).abs() < f32::EPSILON,
            "CC with range [0.2, 0.8] and value 0.5 should produce {expected}, got {}",
            node.current_value
        );
    }

    #[test]
    fn test_midi_cc_channel_filtering_passes_and_blocks() {
        let mut node = MidiCCNode {
            cc: 1.0,
            channel: 2.0,
            min: 0.0,
            max: 1.0,
            ..Default::default()
        };

        // Send CC on matching channel 2 → should be processed.
        apply_cc_event(
            &mut node,
            crate::events::MidiEvent::ControlChange {
                channel: 2,
                controller: 1,
                value: 0.7,
            },
        );
        assert!(
            (node.current_value - 0.7).abs() < f32::EPSILON,
            "CC on matching channel 2 should be processed, got {}",
            node.current_value
        );

        // Send CC on non-matching channel 5 → should be ignored.
        apply_cc_event(
            &mut node,
            crate::events::MidiEvent::ControlChange {
                channel: 5,
                controller: 1,
                value: 0.1,
            },
        );
        assert!(
            (node.current_value - 0.7).abs() < f32::EPSILON,
            "CC on non-matching channel 5 should be ignored, value still 0.7, got {}",
            node.current_value
        );

        // Set to omni mode (channel -1) — should accept any channel.
        node.channel = -1.0;
        apply_cc_event(
            &mut node,
            crate::events::MidiEvent::ControlChange {
                channel: 10,
                controller: 1,
                value: 0.3,
            },
        );
        assert!(
            (node.current_value - 0.3).abs() < f32::EPSILON,
            "Omni mode should accept CC from any channel, got {}",
            node.current_value
        );
    }
}
