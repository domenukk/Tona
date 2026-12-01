//! Live signal-level estimation (`Cable3d::rms_level`) driven strictly by real node activity.

use std::collections::{HashMap, HashSet};

use audio_engine::data_model::SequencerState;
use bevy::prelude::*;

use super::Cable3d;
use crate::{
    audio::{
        graph::{AudioGraph, NodeId, Wire},
        music::Transport,
    },
    core::{module::ModuleTypeComponent, state::TonaRackState},
    modules::{
        keyboard_input::logic::KeyboardMidiMap,
        lfo::{LfoScope, lfo_scope_live_level},
        oscillator::OscillatorScope,
        output::MasterOutputNode,
        universal_sequencer::visuals::sequencer_pin_live_activity,
        visualizer::{
            STALE_GRACE_SECS, VisualizerBuffer,
            visualization::{AudioVisualizationStream, read_stream_to_buffer},
        },
    },
    simulation::visuals::AudioReactiveState,
    ui::widgets::blocks_lens::NodeBypassed,
};

/// Maximum clamped frame delta-time (in seconds) for cable RMS envelope smoothing.
const MAX_CABLE_SIGNAL_DT_SECS: f32 = 0.25;
/// Exponential decay rate (`1/s`) when playback stops or a source node is bypassed.
const CABLE_STOP_DECAY_RATE: f32 = 12.0;
/// Exponential attack rate (`1/s`) when live signal energy rises on a cable.
const CABLE_SIGNAL_ATTACK_RATE: f32 = 22.0;
/// Exponential release rate (`1/s`) between rhythmic note triggers during playback.
const CABLE_SIGNAL_RELEASE_RATE: f32 = 7.5;
/// Minimum change required to mutate `Cable3d::rms_level` (prevents idle `Changed<Cable3d>` churn).
const CABLE_RMS_WRITE_EPS: f32 = 1e-3;
/// Snap-to-zero floor so decaying tails terminate cleanly at exact `0.0`.
const CABLE_RMS_ZERO_SNAP: f32 = 5e-4;
/// Per-hop signal retention across downstream `AudioGraph` wires (`source -> target`).
const SIGNAL_HOP_GAIN: f32 = 0.92;
/// Maximum graph propagation passes across connected downstream modules.
const MAX_SIGNAL_PROPAGATION_PASSES: usize = 8;
/// Scale converting normalized `AudioReactiveState` band energy into `[0.0, 1.0]` cable RMS.
const OUTPUT_REACTIVE_ENERGY_SCALE: f32 = 0.06;
/// Minimum output energy threshold recognizing live self-clocked generator playback.
const LIVE_OUTPUT_ENERGY_FLOOR: f32 = 0.02;
/// Nominal live level for continuous self-clocked generators (`Noise`, `Clock`, `Euclidean`, etc.).
const SELF_GENERATOR_LIVE_LEVEL: f32 = 0.56;
/// Scratch buffer reserve size when draining a standalone `AudioVisualizationStream`.
const STANDALONE_STREAM_SCRATCH_CAP: usize = 1024;

#[inline]
fn is_continuous_generator_module(name: &str) -> bool {
    matches!(
        name,
        "Noise"
            | "AudioClip"
            | "Audio Clip"
            | "Euclidean Sequencer"
            | "Markov Sequencer"
            | "Arpeggiator"
            | "Clock"
            | "Chaos"
            | "Random"
            | "AudioInput"
            | "Audio Input"
    )
}

#[inline]
fn is_sample_dependent_module(name: &str) -> bool {
    matches!(name, "Sampler" | "Granular Sampler" | "Granular")
}

type NodeSignalQueryItem<'a> = (
    &'a NodeId,
    Option<&'a ModuleTypeComponent>,
    Has<NodeBypassed>,
    Option<&'a OscillatorScope>,
    Option<&'a LfoScope>,
    Option<&'a VisualizerBuffer>,
    Has<MasterOutputNode>,
    Option<&'a crate::modules::sampler::SamplerWaveformCache>,
);

type StandaloneStreamQuery<'w, 's> = Query<
    'w,
    's,
    (&'static NodeId, &'static AudioVisualizationStream),
    (
        Without<NodeBypassed>,
        Without<OscillatorScope>,
        Without<LfoScope>,
        Without<VisualizerBuffer>,
        Without<MasterOutputNode>,
    ),
>;

/// Reusable scratch allocations for [`update_cable_signal_levels`].
#[derive(Debug, Default)]
pub struct CableSignalScratch {
    node_levels: HashMap<NodeId, f32>,
    bypassed_nodes: HashSet<NodeId>,
    unloaded_sample_nodes: HashSet<NodeId>,
    sequencer_nodes: HashSet<NodeId>,
    tonalang_nodes: Vec<NodeId>,
    stream_samples: Vec<f32>,
}

/// ECS queries and optional resources feeding real live signal energy into cables.
#[derive(bevy::ecs::system::SystemParam)]
pub struct CableSignalInputs<'w, 's> {
    nodes: Query<'w, 's, NodeSignalQueryItem<'static>>,
    standalone_streams: StandaloneStreamQuery<'w, 's>,
    audio_graph: Option<Res<'w, AudioGraph>>,
    state: Option<Res<'w, TonaRackState>>,
    reactive_output: Option<Res<'w, AudioReactiveState>>,
    keyboard_map: Option<Res<'w, KeyboardMidiMap>>,
}

impl std::fmt::Debug for CableSignalInputs<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CableSignalInputs").finish_non_exhaustive()
    }
}

#[inline]
const fn sanitize_dt(dt: f32) -> f32 {
    if dt.is_finite() {
        dt.clamp(0.0, MAX_CABLE_SIGNAL_DT_SECS)
    } else {
        0.0
    }
}

#[inline]
const fn sanitize_unit(val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Smoothly updates a single cable RMS envelope value from `current` toward `target`.
#[must_use]
pub fn step_cable_rms_envelope(
    current: f32,
    target: f32,
    dt: f32,
    stopped_or_bypassed: bool,
) -> f32 {
    let cur = sanitize_unit(current);
    let safe_dt = sanitize_dt(dt);
    let next = if stopped_or_bypassed {
        cur * (-CABLE_STOP_DECAY_RATE * safe_dt).exp()
    } else {
        let tgt = sanitize_unit(target);
        if tgt >= cur {
            let alpha_up = 1.0 - (-CABLE_SIGNAL_ATTACK_RATE * safe_dt).exp();
            cur + (tgt - cur) * alpha_up
        } else {
            let decay = (-CABLE_SIGNAL_RELEASE_RATE * safe_dt).exp();
            tgt + (cur - tgt) * decay
        }
    };
    let clamped = sanitize_unit(next);
    if clamped < CABLE_RMS_ZERO_SNAP {
        0.0
    } else {
        clamped
    }
}

/// Propagates live upstream source levels along `wires`, blocking bypassed and unpowered nodes.
pub fn propagate_wire_signal_levels(
    wires: &[Wire],
    scratch: &mut CableSignalScratch,
    mut pin_override: impl FnMut(bool, &Wire) -> Option<f32>,
) {
    let CableSignalScratch {
        node_levels,
        bypassed_nodes,
        unloaded_sample_nodes,
        sequencer_nodes,
        ..
    } = scratch;
    for _ in 0..MAX_SIGNAL_PROPAGATION_PASSES {
        let mut any_raised = false;
        for wire in wires {
            if bypassed_nodes.contains(&wire.source_node)
                || bypassed_nodes.contains(&wire.target_node)
                || unloaded_sample_nodes.contains(&wire.source_node)
                || unloaded_sample_nodes.contains(&wire.target_node)
            {
                continue;
            }
            let is_seq = sequencer_nodes.contains(&wire.source_node);
            let src = pin_override(is_seq, wire)
                .or_else(|| node_levels.get(&wire.source_node).copied())
                .map_or(0.0, sanitize_unit);
            if src <= CABLE_RMS_WRITE_EPS {
                continue;
            }
            let propagated = sanitize_unit(src * SIGNAL_HOP_GAIN);
            let dst_entry = node_levels.entry(wire.target_node).or_insert(0.0);
            if propagated - *dst_entry > CABLE_RMS_WRITE_EPS {
                *dst_entry = propagated;
                any_raised = true;
            }
        }
        if !any_raised {
            break;
        }
    }
}

fn compute_output_reactive_level(reactive: Option<&AudioReactiveState>) -> f32 {
    let Some(r) = reactive else {
        return 0.0;
    };
    let peak = sanitize_unit(r.smoothed_bass * OUTPUT_REACTIVE_ENERGY_SCALE)
        .max(sanitize_unit(r.smoothed_mid * OUTPUT_REACTIVE_ENERGY_SCALE))
        .max(sanitize_unit(
            r.smoothed_high * OUTPUT_REACTIVE_ENERGY_SCALE,
        ));
    sanitize_unit(peak)
}

fn compute_keyboard_live_level(keyboard: Option<&KeyboardMidiMap>) -> f32 {
    let Some(map) = keyboard else {
        return 0.0;
    };
    let has_active_notes =
        !map.active_key_notes.is_empty() || (map.hold_latch && !map.latched_notes.is_empty());
    if has_active_notes {
        sanitize_unit(map.velocity.max(0.35))
    } else {
        0.0
    }
}

fn collect_live_node_levels(
    inputs: &CableSignalInputs,
    scratch: &mut CableSignalScratch,
    now_secs: f64,
    output_level: f32,
    keyboard_level: f32,
) {
    scratch.node_levels.clear();
    scratch.bypassed_nodes.clear();
    scratch.unloaded_sample_nodes.clear();
    scratch.sequencer_nodes.clear();
    scratch.tonalang_nodes.clear();

    for (node_id, mod_type, is_bypassed, osc_opt, lfo_opt, vis_opt, is_master_out, wf_opt) in
        &inputs.nodes
    {
        if is_bypassed {
            scratch.bypassed_nodes.insert(*node_id);
            continue;
        }
        let mut level = 0.0f32;
        if let Some(osc) = osc_opt {
            level = level.max(sanitize_unit(osc.live_rms));
        }
        if let Some(lfo) = lfo_opt {
            level = level.max(lfo_scope_live_level(lfo));
        }
        if let Some(vis) = vis_opt
            && now_secs - vis.last_update_time <= STALE_GRACE_SECS
        {
            level = level.max(vis.normalized_live_energy());
        }
        if is_master_out {
            level = level.max(output_level);
        }
        if let Some(mt) = mod_type {
            let mname = mt.0.as_str();
            match mname {
                "Universal Sequencer" => {
                    scratch.sequencer_nodes.insert(*node_id);
                }
                "Keyboard Input" | "Midi Input" => level = level.max(keyboard_level),
                "Tona" => scratch.tonalang_nodes.push(*node_id),
                _ if is_continuous_generator_module(mname) => {
                    level = level.max(SELF_GENERATOR_LIVE_LEVEL);
                }
                _ if is_sample_dependent_module(mname) => {
                    let has_sample = wf_opt.is_some_and(|wc| !wc.display_points.is_empty());
                    if !has_sample {
                        scratch.unloaded_sample_nodes.insert(*node_id);
                    }
                }
                _ => {}
            }
        }
        if level > CABLE_RMS_WRITE_EPS {
            scratch.node_levels.insert(*node_id, level);
        }
    }

    drain_standalone_streams(&inputs.standalone_streams, scratch);

    if output_level > LIVE_OUTPUT_ENERGY_FLOOR
        && let Some(graph) = inputs.audio_graph.as_deref()
    {
        for &vs_id in &scratch.tonalang_nodes {
            if graph.wires.iter().any(|w| w.source_node == vs_id) {
                let entry = scratch.node_levels.entry(vs_id).or_insert(0.0);
                *entry = entry.max(output_level);
            }
        }
    }
}

fn drain_standalone_streams(
    standalone_streams: &StandaloneStreamQuery,
    scratch: &mut CableSignalScratch,
) {
    for (node_id, stream) in standalone_streams {
        if scratch.stream_samples.capacity() < STANDALONE_STREAM_SCRATCH_CAP {
            scratch
                .stream_samples
                .reserve(STANDALONE_STREAM_SCRATCH_CAP);
        }
        scratch.stream_samples.clear();
        read_stream_to_buffer(stream, &mut scratch.stream_samples);
        if scratch.stream_samples.is_empty() {
            continue;
        }
        let mut sum_sq = 0.0f32;
        for &s in &scratch.stream_samples {
            let clean = if s.is_finite() { s } else { 0.0 };
            sum_sq += clean * clean;
        }
        let rms = sanitize_unit((sum_sq / (scratch.stream_samples.len() as f32)).sqrt());
        if rms > CABLE_RMS_WRITE_EPS {
            let entry = scratch.node_levels.entry(*node_id).or_insert(0.0);
            *entry = entry.max(rms);
        }
        scratch.stream_samples.clear();
    }
}

fn decay_all_cables_stopped(cables: &mut Query<&mut Cable3d>, safe_dt: f32) {
    for mut cable in cables {
        let finite = cable.rms_level.is_finite();
        let cur = sanitize_unit(cable.rms_level);
        if finite && cur == 0.0 {
            continue;
        }
        let next = step_cable_rms_envelope(cur, 0.0, safe_dt, true);
        if !finite || (next - cur).abs() > CABLE_RMS_WRITE_EPS || (next == 0.0 && cur > 0.0) {
            cable.rms_level = next;
        }
    }
}

/// Updates `Cable3d::rms_level` from authentic node visualization streams, MIDI triggers,
/// and connected `AudioGraph` signal paths, decaying cleanly to `0.0` when paused or bypassed.
pub fn update_cable_signal_levels(
    time: Res<Time>,
    transport: Option<Res<Transport>>,
    mut cables: Query<&mut Cable3d>,
    inputs: CableSignalInputs,
    mut scratch: Local<CableSignalScratch>,
) {
    if cables.is_empty() {
        return;
    }

    let safe_dt = sanitize_dt(time.delta_secs());
    let Some(active_t) = transport.as_deref().filter(|t| t.is_playing) else {
        decay_all_cables_stopped(&mut cables, safe_dt);
        return;
    };

    let raw_now = time.elapsed_secs_f64();
    let now_secs = if raw_now.is_finite() { raw_now } else { 0.0 };
    let output_level = compute_output_reactive_level(inputs.reactive_output.as_deref());
    let keyboard_level = compute_keyboard_live_level(inputs.keyboard_map.as_deref());
    collect_live_node_levels(
        &inputs,
        &mut scratch,
        now_secs,
        output_level,
        keyboard_level,
    );

    let state_ref = inputs.state.as_deref();
    let seq_pin_level = |is_seq: bool, src: NodeId, pin: &str| -> Option<f32> {
        if !is_seq {
            return None;
        }
        let seq_state = state_ref
            .and_then(|st| st.nodes.get(&src.0))
            .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>())?;
        Some(sequencer_pin_live_activity(seq_state, pin, active_t))
    };

    if let Some(graph) = inputs.audio_graph.as_deref() {
        propagate_wire_signal_levels(&graph.wires, &mut scratch, |is_seq, wire| {
            seq_pin_level(is_seq, wire.source_node, &wire.source_pin)
        });
    }

    for mut cable in &mut cables {
        let finite = cable.rms_level.is_finite();
        let cur = sanitize_unit(cable.rms_level);
        if cable.is_drag {
            if !finite || cur > 0.0 {
                cable.rms_level = 0.0;
            }
            continue;
        }
        let Some(src_node) = cable.source_node else {
            if !finite || cur > 0.0 {
                cable.rms_level = step_cable_rms_envelope(cur, 0.0, safe_dt, true);
            }
            continue;
        };

        let is_src_bypassed = scratch.bypassed_nodes.contains(&src_node);
        let is_src_seq = scratch.sequencer_nodes.contains(&src_node);
        let target = if is_src_bypassed {
            0.0
        } else if let Some(pin) = cable.source_pin.as_deref()
            && let Some(pin_lvl) = seq_pin_level(is_src_seq, src_node, pin)
        {
            pin_lvl
        } else {
            scratch
                .node_levels
                .get(&src_node)
                .copied()
                .map_or(0.0, sanitize_unit)
        };

        let next = step_cable_rms_envelope(cur, target, safe_dt, is_src_bypassed);
        if !finite || (next - cur).abs() > CABLE_RMS_WRITE_EPS || (next == 0.0 && cur > 0.0) {
            cable.rms_level = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cable_signal_envelope_and_bypass_propagation() {
        let n_src = NodeId::new();
        let n_mid = NodeId::new();
        let n_dst = NodeId::new();
        let n_isolated = NodeId::new();

        let wires = vec![
            Wire {
                source_node: n_src,
                source_pin: "out".to_string(),
                target_node: n_mid,
                target_pin: "in".to_string(),
            },
            Wire {
                source_node: n_mid,
                source_pin: "out".to_string(),
                target_node: n_dst,
                target_pin: "in".to_string(),
            },
        ];

        let mut scratch = CableSignalScratch::default();
        scratch.node_levels.insert(n_src, 0.8);
        propagate_wire_signal_levels(&wires, &mut scratch, |_, _| None);
        assert!(
            scratch
                .node_levels
                .get(&n_mid)
                .copied()
                .is_some_and(|v| v > 0.7)
        );
        assert!(
            scratch
                .node_levels
                .get(&n_dst)
                .copied()
                .is_some_and(|v| v > 0.6)
        );
        assert!(!scratch.node_levels.contains_key(&n_isolated));

        // Bypassing middle node blocks downstream target completely.
        scratch.bypassed_nodes.insert(n_mid);
        scratch.node_levels.clear();
        scratch.node_levels.insert(n_src, 0.8);
        propagate_wire_signal_levels(&wires, &mut scratch, |_, _| None);
        assert!(!scratch.node_levels.contains_key(&n_dst));

        // Non-finite RMS & extreme dt remain strictly bounded in [0.0, 1.0].
        assert_eq!(step_cable_rms_envelope(f32::NAN, 0.5, 5.0, true), 0.0);
        let attacked = step_cable_rms_envelope(0.0, 0.9, 0.05, false);
        assert!(attacked > 0.4 && attacked <= 0.9);
    }
}
