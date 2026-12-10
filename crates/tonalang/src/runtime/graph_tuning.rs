//! Graph-level Scala (`SCL`/`KBM`) and oscillator reference tuning dispatch for [`super::AudioRuntime`].

use alloc::{borrow::Cow, string::String};

use audio_engine::{
    commands::AudioCommand, graph::NodeId, offline_renderer::OfflineCommandSender,
    persistence::SerializedNode,
};
use hashbrown::HashMap;

use super::send_audio_command;
use crate::types::CompiledGraph;

const STANDARD_A4_HZ: f64 = 440.0;
const TUNING_HZ_EPS: f64 = 1.0e-6;
const MIDI_A4_NOTE: u8 = 69;
const PARAM_SCL_DATA: &str = "scl_data";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeTuningOverride<'a> {
    InheritGraphTuning,
    ExplicitSclData(&'a str),
}

#[must_use]
pub(super) fn node_tuning_override<'a>(
    compiled: &'a CompiledGraph,
    id_to_name: &HashMap<NodeId, String>,
    node_id: NodeId,
) -> NodeTuningOverride<'a> {
    let explicit_scl = id_to_name
        .get(&node_id)
        .and_then(|name| compiled.nodes.get(name.as_str()))
        .and_then(|cfg| cfg.params.get(PARAM_SCL_DATA))
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.trim().is_empty());
    match explicit_scl {
        Some(scl) => NodeTuningOverride::ExplicitSclData(scl),
        None => NodeTuningOverride::InheritGraphTuning,
    }
}

pub(super) fn resolve_graph_tuning(
    compiled: &CompiledGraph,
) -> Option<(String, String, audio_engine::tuning::Tuning)> {
    let a4_hz = compiled
        .section_time_scales
        .get(crate::evaluator::routing_graph::TUNING_A4_HZ_KEY)
        .copied()
        .unwrap_or_else(|| compiled.tuning_a4_hz());
    let system = compiled
        .section_time_scales
        .get(crate::evaluator::routing_graph::TUNING_SYSTEM_KEY)
        .copied()
        .map_or(
            crate::evaluator::routing_graph::TuningSystem::Edo12,
            crate::evaluator::routing_graph::TuningSystem::from_code,
        );
    let is_custom = system != crate::evaluator::routing_graph::TuningSystem::Edo12
        || (a4_hz - STANDARD_A4_HZ).abs() > TUNING_HZ_EPS;
    if !is_custom {
        return None;
    }
    let (scl, kbm) = crate::evaluator::routing_graph::build_scl_and_kbm(system, a4_hz);
    match audio_engine::tuning::Tuning::from_scl(&scl, Some(&kbm)) {
        Ok(parsed) => Some((scl, kbm, parsed)),
        Err(err) => {
            tracing::warn!(error = %err, "Failed parsing synthesized graph tuning SCL/KBM");
            None
        }
    }
}

pub(super) fn dispatch_node_graph_tuning(
    sender: &OfflineCommandSender,
    node_id: NodeId,
    s_node: &SerializedNode,
    tuning: Option<&(String, String, audio_engine::tuning::Tuning)>,
    override_mode: NodeTuningOverride<'_>,
    force_reset_default: bool,
) {
    if let NodeTuningOverride::ExplicitSclData(scl) = override_mode {
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadScl {
                    data: scl.as_bytes().to_vec(),
                },
            ),
            "load_graph:LoadExplicitNodeScl"
        );
        return;
    }
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(&s_node.module_type);
    if canonical == crate::types::constants::MODULE_DRUM_MACHINE {
        return;
    }
    if canonical == "Oscillator" {
        if !s_node.parameters.contains_key("freq") && !s_node.parameters.contains_key("frequency") {
            let target_hz = tuning.map_or(STANDARD_A4_HZ as f32, |(_, _, t)| {
                t.note_to_freq(MIDI_A4_NOTE)
            });
            if tuning.is_some() || force_reset_default {
                send_audio_command!(
                    sender,
                    AudioCommand::UpdateParam(node_id, Cow::Borrowed("freq"), target_hz),
                    "load_graph:SetOscillatorTuningFreq"
                );
            }
        }
        return;
    }
    if let Some((scl, kbm, _)) = tuning {
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadScl {
                    data: scl.as_bytes().to_vec(),
                },
            ),
            "load_graph:LoadScl"
        );
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadKbm {
                    data: kbm.as_bytes().to_vec(),
                },
            ),
            "load_graph:LoadKbm"
        );
    } else if force_reset_default {
        let (scl, kbm) = crate::evaluator::routing_graph::build_scl_and_kbm(
            crate::evaluator::routing_graph::TuningSystem::Edo12,
            STANDARD_A4_HZ,
        );
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadScl {
                    data: scl.as_bytes().to_vec(),
                },
            ),
            "hot_reload:ResetDefaultScl"
        );
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadKbm {
                    data: kbm.as_bytes().to_vec(),
                },
            ),
            "hot_reload:ResetDefaultKbm"
        );
    }
}
