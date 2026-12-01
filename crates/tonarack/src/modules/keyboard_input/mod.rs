//! Virtual keyboard MIDI input module.
//!
//! Converts computer keyboard events into MIDI note messages
//! for use with synthesizers and samplers.

/// `logic` module.
pub mod logic;
use bevy::prelude::*;

use crate::{
    audio::graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphMessage, GraphNode, NodeDefinition,
        PortDefinition, ProcessContext,
    },
    core::data_model::TimedMidiEvent,
};

/// Preallocated capacity for pending keyboard MIDI events on the real-time audio thread.
const KEYBOARD_INPUT_PENDING_CAPACITY: usize = 256;

/// Internal node that handles events injected from the UI keyboard.
#[derive(Debug)]
pub struct KeyboardInputNode {
    pending_events: Vec<TimedMidiEvent>,
}

impl Default for KeyboardInputNode {
    fn default() -> Self {
        Self {
            pending_events: Vec::with_capacity(KEYBOARD_INPUT_PENDING_CAPACITY),
        }
    }
}

impl GraphNode for KeyboardInputNode {
    audio_engine::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "KeyboardInput".into(),
            inputs: vec![],

            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Midi],
                audio_engine::graph::PortType::Mandatory,
                "MIDI events from Keyboard.",
            )],
        }
    }

    fn handle_message(&mut self, message: GraphMessage) {
        if let GraphMessage::MidiEvent(events) = message {
            use audio_engine::buffer_pool::Poolable;
            let remaining = self
                .pending_events
                .capacity()
                .saturating_sub(self.pending_events.len());
            let take = events.len().min(remaining);
            self.pending_events.extend_from_slice(&events[..take]);
            TimedMidiEvent::return_to_global(events);
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: audio_engine::graph::DataBatch,
        _: usize,
        pool: &mut AudioBufferPool,
        _: &ProcessContext,
    ) -> DataBatch {
        // Clear inputs just in case
        inputs.clear(pool);

        let mut buf = pool.get_midi_buffer();

        if !self.pending_events.is_empty() {
            self.pending_events.dedup();
            buf.as_vec_mut().extend_from_slice(&self.pending_events);
            self.pending_events.clear();
        }

        inputs.push(DataValue::Midi(buf));
        inputs
    }

    fn is_generator(&self) -> bool {
        true
    }
}

/// The `KeyboardInput` module provides a playable virtual keyboard.
///
/// It translates specific key presses into MIDI Note On/Off events,
/// enabling basic instrument playing without external hardware.
#[derive(Default, Debug)]
pub struct KeyboardInputModule;

/// `KeyboardInputState` struct.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct KeyboardInputState;

crate::impl_node_state!(KeyboardInputState, "Keyboard Input", {
    fn parameter_index(&self, _: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, _: &str, _: crate::audio::graph::DataValue) {}
    fn get_parameter(&self, _: &str) -> Option<crate::audio::graph::DataValue> {
        None
    }
});

const ICON_SVG_PATH: &str =
    "M3 6 H21 V18 H3 Z M7.5 6 V18 M12 6 V18 M16.5 6 V18 M6 6 V12.5 M10.5 6 V12.5 M15 6 V12.5";

impl crate::core::module::TonaRackModule for KeyboardInputModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        include_str!("../../../../../docs/modules/keyboard_input.md")
    }
    fn name(&self) -> &'static str {
        "Keyboard Input"
    }
    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(KeyboardInputState)
    }
    fn category(&self) -> &'static str {
        "IO"
    }
    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(KeyboardInputNode::default())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );

        // Automatic UI builder handles ports and parameters.
    }
}
