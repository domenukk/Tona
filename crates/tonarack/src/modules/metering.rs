//! Metering module for LUFS and peak monitoring.
pub use audio_engine::modules::metering::{LufsMeterNode, MeteringState};
use bevy::prelude::*;

/// `MeteringModule` struct.
#[derive(Debug, Default)]
pub struct MeteringModule;

const ICON_SVG_PATH: &str = "M5 19 V5 H9 V19 Z M15 19 V8 H19 V19 Z M5 12 H9 M15 13 H19";

impl crate::core::module::TonaRackModule for MeteringModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Metering"
    }

    fn category(&self) -> &'static str {
        "Utility"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(LufsMeterNode::default())
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(MeteringState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<MeteringState>(
            self.name(),
            raw_json,
        )
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        let row = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceEvenly,
                    margin: UiRect::all(Val::Px(5.0)),
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();

        commands.entity(parent).add_child(row);

        crate::ui::widgets::meter::spawn_level_meter(
            commands,
            row,
            "Short Term",
            "lufs_short_term",
            -70.0,
            0.0,
        );
        crate::ui::widgets::meter::spawn_level_meter(
            commands,
            row,
            "Integrated",
            "lufs_integrated",
            -70.0,
            0.0,
        );
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(LufsMeterNode::NODE_DOC, "Metering")
    }
}
