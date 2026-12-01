//! Core audio module components and identifiers.
//!
//! Defines the `AudioModule` component used to tag entities as
//! audio processing nodes in the Bevy ECS world.

use bevy::prelude::*;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Component)]
/// Component identifying an entity as an audio module.
pub struct AudioModule {
    /// Human-readable name of the module.
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Type of data a port handles.
pub enum PortDataType {
    /// Audio signal.
    Audio,
    /// Control signal (float).
    Control, // f32
    /// MIDI events.
    Midi, // NoteEvent / MidiMessage
}

#[derive(Component, Debug, Clone)]
/// An input port for a module.
pub struct InputPort {
    /// Name of the port.
    pub name: String,
    /// Type of data accepted.
    pub data_type: PortDataType,
}

#[derive(Component, Debug, Clone)]
/// An output port for a module.
pub struct OutputPort {
    /// Name of the port.
    pub name: String,
    /// Type of data produced.
    pub data_type: PortDataType,
}

#[derive(Component, Debug, Clone)]
/// A connection between two ports.
pub struct Wire {
    /// Entity ID of the source port.
    pub source_port: Entity,
    /// Entity ID of the destination port.
    pub dest_port: Entity,
}

// Holds the instantaneous value of a control signal (0.0 - 1.0 usually)
#[derive(Component, Default, Debug, Clone, Reflect)]
/// Holds the current value of a control signal.
pub struct SignalValue {
    /// The current scalar value.
    pub value: f32,
}

#[derive(Component, Default, Debug, Clone, Reflect)]
/// Component that receives and buffers MIDI events.
pub struct MidiReceiver {
    /// List of received note events.
    pub events: Vec<audio_engine::data_model::NoteEvent>,
}

/// Wiring logic and connection management.
pub mod wiring;

/// Borrowed `(node_id, pin_name)` anchor for an active wire drag or detached port.
pub type DragPortAnchor<'a> = (crate::audio::graph::NodeId, &'a str);

/// Reusable zero-allocation cache of active wire-drag and detached-port anchors from `InteractionState`.
///
/// Prevents dynamic-port systems (`Mixer`, `Mult`, `VoiceCombiner`, `ClipLauncher`,
/// `UniversalSequencer`) from re-running and allocating scratch collections on every mouse-move,
/// pan, zoom, or node-drag frame when only `InteractionState::cursor_pos` changes.
#[derive(Default, Debug)]
pub struct DragAnchorCache {
    active_drag: Option<(crate::audio::graph::NodeId, String)>,
    detached_anchor: Option<(crate::audio::graph::NodeId, String)>,
}

impl DragAnchorCache {
    /// Extracts the current `(active_drag, detached_anchor)` anchors from `interaction_state`.
    #[must_use]
    pub fn extract_anchors(
        interaction_state: Option<&crate::ui::interaction::InteractionState>,
    ) -> (Option<DragPortAnchor<'_>>, Option<DragPortAnchor<'_>>) {
        let active_drag = interaction_state.and_then(|is| match &is.mode {
            crate::ui::interaction::InteractionMode::DraggingWire {
                source_node,
                source_pin,
                ..
            }
            | crate::ui::interaction::InteractionMode::WiringPending {
                source_node,
                source_pin,
                ..
            } => Some((*source_node, source_pin.as_str())),
            _ => None,
        });
        let detached_anchor = interaction_state
            .and_then(|is| is.detached_port.as_ref())
            .map(|(nid, pin)| (*nid, pin.as_str()));
        (active_drag, detached_anchor)
    }

    /// Updates cached drag anchors from `interaction_state` and returns `true` only when either
    /// anchor actually changed, performing zero heap allocations when anchors are unchanged.
    pub fn sync_and_changed(
        &mut self,
        interaction_state: Option<&crate::ui::interaction::InteractionState>,
    ) -> bool {
        let (active_drag, detached_anchor) = Self::extract_anchors(interaction_state);
        let active_same = match (&self.active_drag, active_drag) {
            (Some((n0, p0)), Some((n1, p1))) => *n0 == n1 && p0 == p1,
            (None, None) => true,
            _ => false,
        };
        let detached_same = match (&self.detached_anchor, detached_anchor) {
            (Some((n0, p0)), Some((n1, p1))) => *n0 == n1 && p0 == p1,
            (None, None) => true,
            _ => false,
        };
        if active_same && detached_same {
            return false;
        }
        if !active_same {
            match (&mut self.active_drag, active_drag) {
                (Some((dst_n, dst_p)), Some((src_n, src_p))) => {
                    *dst_n = src_n;
                    dst_p.clear();
                    dst_p.push_str(src_p);
                }
                (slot, next) => {
                    *slot = next.map(|(n, p)| (n, p.to_string()));
                }
            }
        }
        if !detached_same {
            match (&mut self.detached_anchor, detached_anchor) {
                (Some((dst_n, dst_p)), Some((src_n, src_p))) => {
                    *dst_n = src_n;
                    dst_p.clear();
                    dst_p.push_str(src_p);
                }
                (slot, next) => {
                    *slot = next.map(|(n, p)| (n, p.to_string()));
                }
            }
        }
        true
    }
}

#[derive(Debug)]
/// Plugin providing core module functionality.
pub struct CoreModulePlugin;

impl Plugin for CoreModulePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SignalValue>()
            .register_type::<MidiReceiver>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio::graph::NodeId,
        ui::interaction::{InteractionMode, InteractionState},
    };

    #[test]
    fn test_drag_anchor_cache_ignores_cursor_only_updates() {
        let mut cache = DragAnchorCache::default();
        let mut is = InteractionState::default();
        assert!(!cache.sync_and_changed(Some(&is)));

        // Cursor moves, panning, or node drags without wire drag do not trigger change.
        is.cursor_pos = Vec2::new(120.0, 240.0);
        assert!(!cache.sync_and_changed(Some(&is)));

        // Starting a wire drag reports a change once; subsequent cursor updates do not.
        let n1 = NodeId::new();
        is.mode = InteractionMode::DraggingWire {
            source_node: n1,
            source_pin: "out0".to_string(),
            source_entity: Entity::from_bits(1),
        };
        assert!(cache.sync_and_changed(Some(&is)));
        is.cursor_pos = Vec2::new(300.0, 400.0);
        assert!(!cache.sync_and_changed(Some(&is)));

        // Clearing wire drag reports a change once.
        is.mode = InteractionMode::Idle;
        assert!(cache.sync_and_changed(Some(&is)));
        assert!(!cache.sync_and_changed(Some(&is)));
    }
}
