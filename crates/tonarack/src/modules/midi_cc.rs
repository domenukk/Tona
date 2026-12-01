//! MIDI Control Change (CC) input module.
//!
//! This module provides the `MidiCCModule`, which extracts specific
//! CC values from a MIDI stream and converts them into control signals.

use audio_engine::graph::GraphNode;
/// MIDI CC node and its associated state, re-exported from the engine.
pub use audio_engine::modules::midi_cc::{MidiCCNode, MidiCCState};
use bevy::prelude::*;

use crate::{core::module::TonaRackModule, ui::theme::Theme};

const MIDI_CC_READOUT_FONT_SIZE_PX: f32 = 11.0;
const MIDI_CC_READOUT_MARGIN_BOTTOM_PX: f32 = 4.0;
const MIDI_CC_MIN: f32 = 0.0;
const MIDI_CC_MAX: f32 = 127.0;
const MIDI_CC_DEFAULT: f32 = 1.0;
const MIDI_CH_MIN: f32 = -1.0;
const MIDI_CH_MAX: f32 = 15.0;
const MIDI_CH_DEFAULT: f32 = 0.0;
const MIDI_RANGE_MIN: f32 = 0.0;
const MIDI_RANGE_MAX: f32 = 1000.0;
const MIDI_MAX_DEFAULT: f32 = 1.0;

/// The `MidiCC` module extracts automation data from MIDI controllers.
///
/// It listens for a specific CC number on a specific channel and outputs
/// a normalized control signal (0.0 to 1.0) based on the incoming
/// values, with optional min/max scaling.
#[derive(Debug, Default)]
pub struct MidiCCModule;

const ICON_SVG_PATH: &str = "M4 7 H20 M9 4.5 V9.5 M4 12 H20 M15 9.5 V14.5 M4 17 H20 M11 14.5 V19.5";

impl TonaRackModule for MidiCCModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(MidiCCNode::NODE_DOC, self.name())
    }
    fn name(&self) -> &'static str {
        "MIDI CC"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(MidiCCState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<MidiCCState>(self.name(), raw_json)
    }

    fn category(&self) -> &'static str {
        "IO"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(MidiCCNode::default())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        commands.entity(parent).with_children(|p| {
            p.spawn((
                Text::new("CC: --\nVal: --"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(MIDI_CC_READOUT_FONT_SIZE_PX),
                    ..default()
                },
                TextColor(Theme::INK_PRIMARY),
                Node {
                    margin: UiRect::bottom(Val::Px(MIDI_CC_READOUT_MARGIN_BOTTOM_PX)),
                    ..default()
                },
                crate::ui::widgets::node::NodeDisplayText,
            ));
        });

        // Controls
        crate::ui::widgets::controls::spawn_knob(
            commands,
            parent,
            "CC",
            "cc",
            (MIDI_CC_MIN, MIDI_CC_MAX),
            (MIDI_CC_DEFAULT, MIDI_CC_DEFAULT),
        );
        crate::ui::widgets::controls::spawn_knob(
            commands,
            parent,
            "Ch",
            "channel",
            (MIDI_CH_MIN, MIDI_CH_MAX),
            (MIDI_CH_DEFAULT, MIDI_CH_DEFAULT),
        );
        crate::ui::widgets::controls::spawn_knob(
            commands,
            parent,
            "Min",
            "min",
            (MIDI_RANGE_MIN, MIDI_RANGE_MAX),
            (MIDI_RANGE_MIN, MIDI_RANGE_MIN),
        );
        crate::ui::widgets::controls::spawn_knob(
            commands,
            parent,
            "Max",
            "max",
            (MIDI_RANGE_MIN, MIDI_RANGE_MAX),
            (MIDI_MAX_DEFAULT, MIDI_MAX_DEFAULT),
        );
    }
}
