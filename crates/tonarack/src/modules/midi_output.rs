//! MIDI Output module.

pub use audio_engine::modules::midi_output::{MidiOutputNode, MidiOutputState};
use bevy::prelude::*;

use crate::{audio::graph::GraphNode, core::module::TonaRackModule};

/// The `MidiOutput` module collects MIDI events from the graph.
#[derive(Debug, Default)]
pub struct MidiOutputModule;

const ICON_SVG_PATH: &str = "M12 3.5 A8.5 8.5 0 1 0 12 20.5 A8.5 8.5 0 1 0 12 3.5 M7.5 11 h0.01 M9.5 8 h0.01 M12 7 h0.01 M14.5 8 h0.01 M16.5 11 h0.01 M12 13 V17 M10 15 L12 17 L14 15";

impl TonaRackModule for MidiOutputModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        "Collects MIDI events from the graph."
    }

    fn name(&self) -> &'static str {
        "MIDI Output"
    }

    fn category(&self) -> &'static str {
        "IO"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(MidiOutputNode::default())
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(MidiOutputState)
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(commands, parent, &MidiOutputNode::default());
    }
}
