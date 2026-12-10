//! Custom UI widgets: 3D cables, meters, knobs, and visualizers.

/// TEMBRO "Blocks"-inspired archetype mini-lenses, bypass freeze, and Seed/Snap micro-actions.
pub mod blocks_lens;
/// Extracted rendering systems for 3D cables.
pub mod cable_rendering;
/// Awesome 3D Cables.
pub mod cables_3d;
/// Grain Visualization widget.
pub mod grain_view;
/// Isolator (EQ band) knob with inertia simulation.
pub mod isolator_knob;
/// Phase correlation meter widget.
pub mod phase_meter;
/// Reusable Scroll Container
pub mod scroll_container;
/// Spectrum analyzer shader material widget.
pub mod spectrum;
/// VU meter widget (RMS + peak hold) — reusable across all DAW apps.
pub mod vu_meter;
/// DJ/audio waveform shader material widget.
pub mod waveform;

/// Control widgets (Legacy wrapper).
pub mod controls;
/// Documentation modal widget.
pub mod documentation_modal;
/// File selector widget.
pub mod file_selector;
/// Redesigned tabbed, preset-driven FM synthesizer panel widget.
pub mod fm_panel;
/// Virtual keyboard widget.
pub mod keyboard;
/// Knob widget.
pub mod knob;
/// Markdown renderer widget.
pub mod markdown;
pub mod meter;
/// Minimap widget.
pub mod minimap;
pub mod mpe_visualizer;
/// Node widget components and logic.
pub mod node;
/// Port visual map update system (extracted from cables_3d).
pub mod port_visual_map;
/// Port widgets.
pub mod ports;
/// Radio group widget.
pub mod radio_group;

/// Expansion widget/system
pub mod expansion;
/// High-DPI supersampled SVG/vector icon renderer and cache.
pub mod svg_icons;
/// Zero-dependency SVG path (`d="..."`) parser and high-resolution per-module icon atlas.
pub mod svg_path;
/// Interactive touch-friendly Synth Performance Pad (presets, audition, 2D XY morph pad).
pub mod synth_pad;
/// Toggle widget.
pub mod toggle;
/// Animated multi-color Tona Tin-Reel widget for rack modules and transport HUD.
pub mod tona_reel;
/// Widget interaction systems.
pub mod widget_interactions;
/// XY Pad widget.
pub mod xy_pad;
pub mod zoom_hud;

use bevy::prelude::*;

#[derive(Component, Debug, Default)]
/// Marker for detailed UI elements (e.g. knob visuals) that might be culled at low zoom.
pub struct DetailElement;

#[derive(Component, Debug, Default)]
/// Marker for currently selected entities.
pub struct Selected;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
/// Marker for discrete/stepped/boolean parameter controls (toggles, radio buttons, integer/stepped knobs)
/// that should not be subjected to continuous sub-unit analog momentum coasting.
pub struct DiscreteControl;

/// Helper to find the `NodeId` of a widget's parent node.
#[must_use]
pub fn find_node_id(
    start_entity: Entity,
    node_id_query: &Query<&crate::audio::graph::NodeId>,
    parent_query: &Query<&ChildOf>,
) -> Option<crate::audio::graph::NodeId> {
    let mut current = start_entity;
    for _ in 0..10 {
        if let Ok(node_id) = node_id_query.get(current) {
            return Some(*node_id);
        }
        if let Ok(parent) = parent_query.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }
    None
}

/// System to handle feedback messages from the audio thread and update widget effective values.
pub fn handle_feedback_events(
    receiver: Res<crate::audio::feedback::AudioFeedbackReceiver>,
    mut knobs: Query<(Entity, &mut crate::ui::widgets::knob::Knob)>,
    node_id_query: Query<&crate::audio::graph::NodeId>,
    parent_query: Query<&ChildOf>,
) {
    // 1. Collect latest values for parameters
    let mut updates = std::collections::HashMap::new();
    while let Ok(msg) = receiver.receiver.try_recv() {
        updates.insert((msg.node_id, msg.param_name), msg.value);
    }

    if updates.is_empty() {
        return;
    }

    // 2. Update Knobs
    for (entity, mut knob) in &mut knobs {
        if let Some(node_id) = find_node_id(entity, &node_id_query, &parent_query)
            && let Some(&val) = updates.get(&(node_id.into(), knob.param_name.clone()))
        {
            knob.effective_value = val;
        }
    }
}
