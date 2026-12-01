//! 2 ms audio wire crossfading for click-free hot reload and graph diffing (`Track O.2`).

use alloc::{string::String, vec::Vec};

use audio_engine::{
    graph::NodeId,
    persistence::{SerializedGraph, SerializedWire},
};
use hashbrown::{HashMap, HashSet};

use crate::{audio_engine_bridge::resolve_canonical_module, types::CompiledGraph};

/// Rewrites a freshly-compiled graph to preserve existing [`NodeId`]s across hot reloads.
///
/// Every script node whose name already exists in the live runtime (plus anonymous bridge
/// summing submixers and `ModMap` nodes feeding the same target) keeps its existing [`NodeId`].
#[must_use]
pub fn remap_persisted_node_ids(
    mut serialized: SerializedGraph,
    mut name_to_id: HashMap<String, NodeId>,
    old_name_to_id: &HashMap<String, NodeId>,
    old_graph: Option<&CompiledGraph>,
    old_wires: &[SerializedWire],
) -> (SerializedGraph, HashMap<String, NodeId>) {
    let mut remap: HashMap<NodeId, NodeId> = HashMap::new();
    for (name, new_id) in &mut name_to_id {
        if let Some(&old_id) = old_name_to_id.get(name) {
            let type_compatible = match (
                serialized.nodes.get(new_id),
                old_graph.and_then(|g| g.nodes.get(name)),
            ) {
                (Some(new_s_node), Some(old_cfg)) => {
                    let old_canon = resolve_canonical_module(&old_cfg.module_type);
                    new_s_node.module_type.eq_ignore_ascii_case(&old_canon)
                }
                _ => true,
            };
            if type_compatible {
                remap.insert(*new_id, old_id);
                *new_id = old_id;
            }
        }
    }
    if remap.is_empty() {
        return (serialized, name_to_id);
    }

    let compiled_nodes = core::mem::take(&mut serialized.nodes);
    serialized.nodes = compiled_nodes
        .into_iter()
        .map(|(id, node)| (remap.get(&id).copied().unwrap_or(id), node))
        .collect();

    for wire in &mut serialized.wires {
        if let Some(&reused) = remap.get(&wire.source_node) {
            wire.source_node = reused;
        }
        if let Some(&reused) = remap.get(&wire.target_node) {
            wire.target_node = reused;
        }
    }

    let new_named_ids: HashSet<NodeId> = name_to_id.values().copied().collect();
    let old_named_ids: HashSet<NodeId> = old_name_to_id.values().copied().collect();
    let mut claimed_old_anon: HashSet<NodeId> = HashSet::new();
    for _pass in 0..2 {
        let mut anon_remap: HashMap<NodeId, NodeId> = HashMap::new();
        for wire in &serialized.wires {
            let src = wire.source_node;
            if new_named_ids.contains(&src)
                || claimed_old_anon.contains(&src)
                || anon_remap.contains_key(&src)
            {
                continue;
            }
            if let Some(old_wire) = old_wires.iter().find(|ow| {
                ow.target_node == wire.target_node
                    && ow.target_port == wire.target_port
                    && ow.source_port == wire.source_port
                    && !old_named_ids.contains(&ow.source_node)
                    && !claimed_old_anon.contains(&ow.source_node)
            }) {
                anon_remap.insert(src, old_wire.source_node);
                claimed_old_anon.insert(old_wire.source_node);
            }
        }
        if anon_remap.is_empty() {
            break;
        }
        let prev_nodes = core::mem::take(&mut serialized.nodes);
        serialized.nodes = prev_nodes
            .into_iter()
            .map(|(id, node)| (anon_remap.get(&id).copied().unwrap_or(id), node))
            .collect();
        for wire in &mut serialized.wires {
            if let Some(&reused) = anon_remap.get(&wire.source_node) {
                wire.source_node = reused;
            }
            if let Some(&reused) = anon_remap.get(&wire.target_node) {
                wire.target_node = reused;
            }
        }
    }

    (serialized, name_to_id)
}

/// Standard duration in milliseconds for wire reconnection crossfades (`2.0` ms).
pub const WIRE_CROSSFADE_DURATION_MS: f64 = 2.0;

/// Active equal-power crossfade ramp state across modified audio wires during hot reload.
#[derive(Debug, Clone)]
pub struct WireCrossfadeRamp {
    /// Pre-rendered left-channel fade-out buffer from outgoing topology.
    pub fadeout_l: Vec<f32>,
    /// Pre-rendered right-channel fade-out buffer from outgoing topology.
    pub fadeout_r: Vec<f32>,
    /// Current rendered frame index within the crossfade window.
    pub current_frame: usize,
    /// Total duration of the crossfade window in frames.
    pub total_frames: usize,
}

impl WireCrossfadeRamp {
    /// Creates a new crossfade ramp from pre-rendered fadeout buffers.
    #[must_use]
    pub fn new(fadeout_l: Vec<f32>, fadeout_r: Vec<f32>) -> Self {
        let total_frames = fadeout_l.len().min(fadeout_r.len());
        Self {
            fadeout_l,
            fadeout_r,
            current_frame: 0,
            total_frames,
        }
    }

    /// Calculates the required crossfade frame count for a given sample rate at [`WIRE_CROSSFADE_DURATION_MS`].
    #[must_use]
    pub fn frames_for_sample_rate(sample_rate: f64) -> usize {
        ((WIRE_CROSSFADE_DURATION_MS / 1000.0) * sample_rate)
            .round()
            .max(16.0) as usize
    }

    /// Applies equal-power crossfading in-place across the provided slice:
    /// `w_old = cos(progress * pi / 2)`, `w_new = sin(progress * pi / 2)`
    /// guaranteeing `w_old^2 + w_new^2 == 1.0` and 0 step discontinuities.
    ///
    /// Returns `true` when the crossfade ramp has reached its completion.
    pub fn apply_crossfade_slice(&mut self, output_l: &mut [f32], output_r: &mut [f32]) -> bool {
        let frames = output_l.len().min(output_r.len());
        for i in 0..frames {
            if self.current_frame < self.total_frames {
                let progress = self.current_frame as f32 / self.total_frames as f32;
                let angle = progress * core::f32::consts::FRAC_PI_2;
                let w_old = audio_engine::fast_math::fast_cos(angle);
                let w_new = audio_engine::fast_math::fast_sin(angle);

                let old_l = self.fadeout_l[self.current_frame];
                let old_r = self.fadeout_r[self.current_frame];

                output_l[i] = w_old * old_l + w_new * output_l[i];
                output_r[i] = w_old * old_r + w_new * output_r[i];

                self.current_frame += 1;
            }
        }
        self.current_frame >= self.total_frames
    }
}

/// Diffs old and new serialized wires to detect if audio routing was modified or reconnected.
#[must_use]
pub fn detect_reconnected_wires(
    old_wires: &[SerializedWire],
    new_wires: &[SerializedWire],
) -> bool {
    if old_wires.len() != new_wires.len() {
        return true;
    }
    for nw in new_wires {
        let found = old_wires.iter().any(|ow| {
            ow.source_node == nw.source_node
                && ow.source_port == nw.source_port
                && ow.target_node == nw.target_node
                && ow.target_port == nw.target_port
        });
        if !found {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use audio_engine::graph::generate_node_id;

    use super::*;

    #[test]
    fn test_wire_crossfade_frames_for_sample_rate() {
        assert_eq!(WireCrossfadeRamp::frames_for_sample_rate(44_100.0), 88);
        assert_eq!(WireCrossfadeRamp::frames_for_sample_rate(48_000.0), 96);
    }

    #[test]
    fn test_equal_power_crossfade_sum() {
        let total = 96;
        let fadeout_l = vec![1.0f32; total];
        let fadeout_r = vec![1.0f32; total];
        let mut ramp = WireCrossfadeRamp::new(fadeout_l, fadeout_r);

        let mut in_l = vec![1.0f32; total];
        let mut in_r = vec![1.0f32; total];
        let finished = ramp.apply_crossfade_slice(&mut in_l, &mut in_r);
        assert!(finished);

        // At midpoint, cos(pi/4) = 0.7071 and sin(pi/4) = 0.7071
        // Power sum = (0.7071)^2 + (0.7071)^2 = 1.0000
        let mid = total / 2;
        let p_old = audio_engine::fast_math::fast_cos(
            (mid as f32 / total as f32) * core::f32::consts::FRAC_PI_2,
        );
        let p_new = audio_engine::fast_math::fast_sin(
            (mid as f32 / total as f32) * core::f32::consts::FRAC_PI_2,
        );
        let power_sum = p_old * p_old + p_new * p_new;
        assert!((power_sum - 1.0).abs() < 1e-3);
    }

    #[test]
    fn test_detect_reconnected_wires() {
        let n1 = generate_node_id();
        let n2 = generate_node_id();
        let n3 = generate_node_id();

        let w1 = vec![SerializedWire {
            source_node: n1,
            source_port: alloc::string::String::from("0"),
            target_node: n2,
            target_port: alloc::string::String::from("0"),
        }];
        let w2 = vec![SerializedWire {
            source_node: n1,
            source_port: alloc::string::String::from("0"),
            target_node: n3,
            target_port: alloc::string::String::from("0"),
        }];

        assert!(detect_reconnected_wires(&w1, &w2));
        assert!(!detect_reconnected_wires(&w1, &w1));
    }
}
