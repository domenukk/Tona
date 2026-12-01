extern crate alloc;
use alloc::boxed::Box;
use core::fmt::Write as _;

use audio_engine::{
    graph::GraphNode,
    modules::tuning_node::{TuningNode, TuningState},
    tuning::{ScalaLine, Tuning},
};
use bevy::prelude::*;
use vut_audio::widgets::microtonal_scale::MicrotonalScaleState;

use crate::core::module::TonaRackModule;

/// `TuningNodeModule` struct.
#[derive(Debug, Default)]
pub struct TuningNodeModule {}

const ICON_SVG_PATH: &str = "M8.5 4 V10 A3.5 3.5 0 0 0 15.5 10 V4 M12 13.5 V20 M9.5 20 H14.5";
const MAX_TUNING_ANCESTOR_HOPS: usize = 8;
const PARAM_SCL_DATA: &str = "scl_data";

/// Formats a parsed [`Tuning`] back into valid Scala (`.scl`) text for state persistence and DSP sync.
#[must_use]
pub fn format_tuning_to_scl(tuning: &Tuning) -> String {
    let mut out = String::new();
    let desc = tuning.description.lines().next().unwrap_or("Custom Scale");
    if let Err(err) = writeln!(out, "{desc}") {
        warn!("Failed formatting Scala header: {err}");
    }
    if let Err(err) = writeln!(out, "{}", tuning.notes.len()) {
        warn!("Failed formatting Scala note count: {err}");
    }
    for note in &tuning.notes {
        let res = match *note {
            ScalaLine::Cents(c) => writeln!(out, "{c:.6}"),
            ScalaLine::Ratio(n, d) => writeln!(out, "{n}/{d}"),
        };
        if let Err(err) = res {
            warn!("Failed formatting Scala line: {err}");
        }
    }
    out
}

/// Synchronizes edited [`MicrotonalScaleState`] widgets back into [`TuningState`] and live DSP nodes.
pub fn sync_microtonal_scale_to_tuning_node(
    q_scales: Query<(Entity, &MicrotonalScaleState), Changed<MicrotonalScaleState>>,
    q_parents: Query<&ChildOf>,
    q_node_ids: Query<&crate::audio::graph::NodeId>,
    mut state: Option<ResMut<crate::core::state::TonaRackState>>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    for (widget_entity, scale_state) in &q_scales {
        let mut cursor = widget_entity;
        let mut found_node_id = None;
        for _ in 0..MAX_TUNING_ANCESTOR_HOPS {
            if let Ok(nid) = q_node_ids.get(cursor) {
                found_node_id = Some(*nid);
                break;
            }
            if let Ok(parent) = q_parents.get(cursor) {
                cursor = parent.0;
            } else {
                break;
            }
        }
        let Some(node_id) = found_node_id else {
            continue;
        };
        let scl_text = format_tuning_to_scl(&scale_state.tuning);
        let mut should_send = true;
        if let Some(st) = state.as_deref_mut()
            && let Some(node_data) = st.nodes.get_mut(&node_id.0)
        {
            let existing = node_data.state.get_string_parameter(PARAM_SCL_DATA);
            if existing.as_deref() == Some(scl_text.as_str()) {
                should_send = false;
            } else {
                node_data
                    .state
                    .set_string_parameter(PARAM_SCL_DATA, &scl_text);
            }
        }
        if should_send
            && let Some(be) = backend.as_deref()
            && let Err(err) =
                be.command_sender
                    .try_send(crate::audio::backend::AudioCommand::SendNodeMessage(
                        node_id.into(),
                        audio_engine::graph::GraphMessage::LoadScl {
                            data: scl_text.into_bytes(),
                        },
                    ))
        {
            warn!("Failed sending LoadScl to TuningNode {node_id:?}: {err:?}");
        }
    }
}

fn find_descendant_scale_state(root: Entity, world: &World) -> Option<Entity> {
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        if world.get::<MicrotonalScaleState>(e).is_some() {
            return Some(e);
        }
        if let Some(children) = world.get::<Children>(e) {
            stack.extend(children.iter());
        }
    }
    None
}

impl TonaRackModule for TuningNodeModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(TuningNode::NODE_DOC, self.name())
    }

    fn name(&self) -> &'static str {
        "Tuning Fork"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(TuningState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<TuningState>(self.name(), raw_json)
    }

    fn category(&self) -> &'static str {
        "MIDI & Pitch"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(TuningNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(tuning_node) = node.as_any_mut().downcast_mut::<TuningNode>()
            && let Some(state) = node_data.state.as_any().downcast_ref::<TuningState>()
        {
            tuning_node.state = state.clone();
            if !tuning_node.state.scl_data.is_empty() && tuning_node.state.tuning.is_none() {
                let kbm = (!tuning_node.state.kbm_data.is_empty())
                    .then_some(tuning_node.state.kbm_data.as_str());
                match Tuning::from_scl(&tuning_node.state.scl_data, kbm) {
                    Ok(tuning) => tuning_node.state.tuning = Some(tuning),
                    Err(e) => warn!("Failed to parse Scala tuning data: {}", e),
                }
            }
        }
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(state) = node_data.state.as_any().downcast_ref::<TuningState>()
            && !state.scl_data.is_empty()
        {
            let kbm = (!state.kbm_data.is_empty()).then_some(state.kbm_data.as_str());
            match Tuning::from_scl(&state.scl_data, kbm) {
                Ok(parsed) => {
                    commands.queue(move |world: &mut World| {
                        if let Some(scale_entity) = find_descendant_scale_state(entity, world)
                            && let Some(mut scale_state) =
                                world.get_mut::<MicrotonalScaleState>(scale_entity)
                        {
                            scale_state.tuning = parsed;
                            scale_state.selected_note = None;
                        }
                    });
                }
                Err(err) => {
                    warn!("Failed to parse Scala tuning data during node hydration: {err}");
                }
            }
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(commands, parent, &TuningNode::default());
        let env = vut::environment::VutEnvironment::default();

        commands.entity(parent).with_children(|p| {
            use vut::widget::Widget;

            let widget = vut_audio::widgets::microtonal_scale::MicrotonalScale::new(None);
            widget.spawn(p, &env);
        });
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::data_model::NodeState as _;

    use super::*;

    #[test]
    fn format_tuning_to_scl_round_trips_cents_and_ratios() {
        let scl = "Test 5-note\n5\n200.0\n400.0\n3/2\n900.0\n2/1\n";
        let parsed = Tuning::from_scl(scl, None).expect("valid scl");
        let serialized = format_tuning_to_scl(&parsed);
        let reparsed = Tuning::from_scl(&serialized, None).expect("round-trip scl");
        assert_eq!(reparsed.notes.len(), 5);
        assert!((reparsed.note_to_freq(67) - parsed.note_to_freq(67)).abs() < 1e-3);
    }

    #[test]
    fn tuning_state_indexes_pitch_bend_range_and_guards_zero() {
        let mut state = TuningState::default();
        let idx = state
            .parameter_index("pitch_bend_range")
            .expect("pitch_bend_range must be indexed");
        state.set_parameter_fast(idx, 24.0);
        assert_eq!(state.get_parameter_fast(idx), Some(24.0));
        state.set_parameter_fast(idx, 0.0);
        assert_eq!(
            state.get_parameter_fast(idx),
            Some(1.0),
            "pitch_bend_range must clamp >= 1.0 to avoid divide-by-zero"
        );
    }
}
