//! Flexible $N+1$ grow-on-demand port and parameter lane rules for multi-lane DSP modules.

use std::collections::HashSet;

use crate::{
    audio::graph::{AudioGraph, NodeId},
    ui::widgets::ports::Port,
};

/// Maximum number of per-track input lanes on `Universal Sequencer`.
const MAX_SEQUENCER_INPUT_LANES: usize = 16;
/// Maximum number of pad output lanes on `Drum Machine`.
const MAX_DRUM_PAD_LANES: usize = 16;
/// Minimum active pad lanes shown when `Drum Machine` is expanded (`Kick`, `Snare`, `CHH`, `OHH`).
pub(super) const MIN_EXPANDED_DRUM_PAD_LANES: usize = 3;
/// Maximum number of channels in `AudioModMatrix`.
const MAX_AUDIO_MOD_MATRIX_LANES: usize = 16;

#[derive(Clone, Debug, Default)]
pub(super) struct FlexibleLaneContext {
    pub(super) module_name: String,
    pub(super) connected_mixer_lanes: HashSet<usize>,
    pub(super) connected_mixer_out_lanes: HashSet<usize>,
    pub(super) spare_mixer_lane: Option<usize>,
    pub(super) spare_mixer_out_lane: Option<usize>,
    pub(super) spare_voice_lane: Option<usize>,
    pub(super) spare_clip_lane: Option<usize>,
    pub(super) spare_seq_in_lane: Option<usize>,
    pub(super) spare_drum_pad_lane: Option<usize>,
    pub(super) spare_mod_matrix_in: Option<usize>,
    pub(super) spare_mod_matrix_out: Option<usize>,
}

fn compute_spare_lane(connected: &HashSet<usize>, max_lanes: usize) -> Option<usize> {
    let next_after_max = connected.iter().copied().max().map_or(0, |m| m + 1);
    if next_after_max < max_lanes {
        Some(next_after_max)
    } else {
        (0..max_lanes).find(|l| !connected.contains(l))
    }
}

fn extract_drum_pad_output_lane(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("pad")?;
    let Ok(lane) = rest.parse::<usize>() else {
        return None;
    };
    (lane < MAX_DRUM_PAD_LANES).then_some(lane)
}

pub(super) fn extract_drum_pad_param(name: &str) -> Option<(usize, &str)> {
    let rest = name.strip_prefix("pad")?;
    let (idx_str, suffix) = rest.split_once('_')?;
    let Ok(lane) = idx_str.parse::<usize>() else {
        return None;
    };
    (lane < MAX_DRUM_PAD_LANES).then_some((lane, suffix))
}

pub(super) fn is_core_drum_pad_param(suffix: &str) -> bool {
    matches!(suffix, "pitch" | "decay" | "tone" | "snap")
}

pub(super) fn is_core_poly_synth_param(name: &str) -> bool {
    name.starts_with("mpe_")
        || matches!(
            name,
            "synth_performance_pad"
                | "node_micro_actions"
                | "poly_synth_tabs"
                | "filter_type"
                | "gain"
                | "cutoff"
                | "resonance"
                | "unison"
                | "detune"
                | "osc_detune"
                | "attack"
                | "decay"
                | "sustain"
                | "release"
                | "glide"
        )
}

fn extract_audio_mod_matrix_lane(name: &str) -> Option<usize> {
    for prefix in ["in", "out"] {
        if let Some(rest) = name.strip_prefix(prefix)
            && let Ok(lane) = rest.parse::<usize>()
        {
            return (lane < MAX_AUDIO_MOD_MATRIX_LANES).then_some(lane);
        }
    }
    None
}

pub(super) fn build_flexible_lane_context(
    node_id: NodeId,
    module_name: &str,
    graph: &AudioGraph,
    active_drag_anchor: Option<(NodeId, &str)>,
    detached_anchor: Option<(NodeId, &str)>,
) -> FlexibleLaneContext {
    let mut ctx = FlexibleLaneContext {
        module_name: module_name.to_string(),
        ..Default::default()
    };
    let collect_target_lanes = |extract: fn(&str) -> Option<usize>| -> HashSet<usize> {
        let mut set: HashSet<usize> = graph
            .wires
            .iter()
            .filter(|w| w.target_node == node_id)
            .filter_map(|w| extract(&w.target_pin))
            .collect();
        for anchor in [active_drag_anchor, detached_anchor].into_iter().flatten() {
            if anchor.0 == node_id
                && let Some(l) = extract(anchor.1)
            {
                set.insert(l);
            }
        }
        set
    };
    let collect_source_lanes = |extract: fn(&str) -> Option<usize>| -> HashSet<usize> {
        let mut set: HashSet<usize> = graph
            .wires
            .iter()
            .filter(|w| w.source_node == node_id)
            .filter_map(|w| extract(&w.source_pin))
            .collect();
        for anchor in [active_drag_anchor, detached_anchor].into_iter().flatten() {
            if anchor.0 == node_id
                && let Some(l) = extract(anchor.1)
            {
                set.insert(l);
            }
        }
        set
    };

    match module_name {
        "Mixer" => {
            ctx.connected_mixer_lanes =
                collect_target_lanes(crate::modules::mixer::extract_lane_number);
            ctx.spare_mixer_lane = Some(
                ctx.connected_mixer_lanes
                    .iter()
                    .copied()
                    .max()
                    .map_or(0, |m| m + 1),
            );
            ctx.connected_mixer_out_lanes =
                collect_source_lanes(crate::modules::mixer::extract_out_lane_number);
            ctx.spare_mixer_out_lane = Some(
                ctx.connected_mixer_out_lanes
                    .iter()
                    .copied()
                    .max()
                    .map_or(0, |m| m + 1),
            );
        }
        "AudioModMatrix" => {
            let connected_in = collect_target_lanes(extract_audio_mod_matrix_lane);
            ctx.spare_mod_matrix_in = compute_spare_lane(&connected_in, MAX_AUDIO_MOD_MATRIX_LANES);
            let connected_out = collect_source_lanes(extract_audio_mod_matrix_lane);
            ctx.spare_mod_matrix_out =
                compute_spare_lane(&connected_out, MAX_AUDIO_MOD_MATRIX_LANES);
        }
        "Voice Combiner" => {
            let connected =
                collect_target_lanes(crate::modules::voice_combiner::extract_voice_lane);
            ctx.spare_voice_lane = compute_spare_lane(
                &connected,
                crate::modules::voice_combiner::MAX_VOICE_COMBINER_LANES,
            );
        }
        "Clip Launcher" | "ClipLauncher" => {
            let connected =
                collect_source_lanes(crate::modules::clip_launcher::extract_clip_launcher_lane);
            ctx.spare_clip_lane = compute_spare_lane(
                &connected,
                crate::modules::clip_launcher::MAX_CLIP_LAUNCHER_LANES,
            );
        }
        "Universal Sequencer" => {
            let connected = collect_target_lanes(
                crate::modules::universal_sequencer::ports::extract_sequencer_input_lane,
            );
            ctx.spare_seq_in_lane = compute_spare_lane(&connected, MAX_SEQUENCER_INPUT_LANES);
        }
        "Drum Machine" => {
            let connected = collect_source_lanes(extract_drum_pad_output_lane);
            ctx.spare_drum_pad_lane = compute_spare_lane(&connected, MAX_DRUM_PAD_LANES);
        }
        _ => {}
    }
    ctx
}

pub(super) fn should_show_flexible_port(
    port: &Port,
    is_connected: bool,
    full_port_expand: bool,
    first_signal_input_pin: Option<&str>,
    spare_input_pin: Option<&str>,
    spare_output_pin: Option<&str>,
    lane_ctx: &FlexibleLaneContext,
) -> bool {
    match lane_ctx.module_name.as_str() {
        "Mixer" => {
            if port.is_input {
                let is_active_or_spare_audio_in = port.pin_id.starts_with("in")
                    && crate::modules::mixer::extract_lane_number(&port.pin_id)
                        .is_some_and(|lane| lane_ctx.spare_mixer_lane.is_some_and(|s| lane <= s));
                let is_expanded_mixer_cv = full_port_expand
                    && (port.pin_id == "master_gain"
                        || port.pin_id == "aux1_in"
                        || port.pin_id == "aux2_in"
                        || ((port.pin_id.starts_with("vol_cv") || port.pin_id.starts_with("pan"))
                            && crate::modules::mixer::extract_lane_number(&port.pin_id)
                                .is_some_and(|lane| {
                                    lane_ctx.spare_mixer_lane.is_some_and(|s| lane <= s)
                                })));
                is_connected || is_active_or_spare_audio_in || is_expanded_mixer_cv
            } else if let Some(lane) = crate::modules::mixer::extract_out_lane_number(&port.pin_id)
            {
                let is_active_or_spare_out =
                    lane_ctx.spare_mixer_out_lane.is_some_and(|s| lane <= s);
                is_connected || is_active_or_spare_out
            } else {
                let is_secondary_send = port.pin_id.starts_with("aux") || port.pin_id == "cue_out";
                is_connected
                    || full_port_expand
                    || (!is_secondary_send && spare_output_pin == Some(port.pin_id.as_str()))
            }
        }
        "AudioModMatrix" => {
            if port.is_input {
                let is_active_or_spare = extract_audio_mod_matrix_lane(&port.pin_id)
                    .is_some_and(|lane| lane_ctx.spare_mod_matrix_in.is_some_and(|s| lane <= s));
                is_connected || is_active_or_spare
            } else {
                let is_active_or_spare = extract_audio_mod_matrix_lane(&port.pin_id)
                    .is_some_and(|lane| lane_ctx.spare_mod_matrix_out.is_some_and(|s| lane <= s));
                is_connected || is_active_or_spare
            }
        }
        "Voice Combiner" if port.is_input => {
            let is_active_or_spare_voice =
                crate::modules::voice_combiner::extract_voice_lane(&port.pin_id)
                    .is_some_and(|lane| lane_ctx.spare_voice_lane.is_some_and(|s| lane <= s));
            is_connected || is_active_or_spare_voice
        }
        "Clip Launcher" | "ClipLauncher" if !port.is_input => {
            if let Some(lane) =
                crate::modules::clip_launcher::extract_clip_launcher_lane(&port.pin_id)
            {
                let within_spare = lane_ctx.spare_clip_lane.is_some_and(|s| lane <= s);
                if full_port_expand {
                    is_connected || within_spare
                } else {
                    let is_spare_pattern = port.pin_id.starts_with("pattern_cv_out_")
                        && lane_ctx.spare_clip_lane == Some(lane);
                    is_connected || is_spare_pattern
                }
            } else {
                is_connected || spare_output_pin == Some(port.pin_id.as_str()) || full_port_expand
            }
        }
        "Universal Sequencer" if port.is_input => {
            if let Some(lane) =
                crate::modules::universal_sequencer::ports::extract_sequencer_input_lane(
                    &port.pin_id,
                )
            {
                is_connected
                    || (full_port_expand && lane_ctx.spare_seq_in_lane.is_some_and(|s| lane <= s))
            } else {
                is_connected || full_port_expand
            }
        }
        "Drum Machine" if !port.is_input => {
            if let Some(lane) = extract_drum_pad_output_lane(&port.pin_id) {
                is_connected || lane_ctx.spare_drum_pad_lane == Some(lane)
            } else {
                is_connected || port.pin_id == "out"
            }
        }
        "Oscillator" if port.is_input => {
            let is_primary_osc_in = matches!(port.pin_id.as_str(), "freq" | "fm");
            is_connected || is_primary_osc_in || full_port_expand
        }
        _ if !port.is_input => {
            let is_spare_out = spare_output_pin == Some(port.pin_id.as_str());
            is_connected || is_spare_out || full_port_expand
        }
        _ => {
            let is_primary_signal_in = first_signal_input_pin == Some(port.pin_id.as_str());
            let is_spare_in = spare_input_pin == Some(port.pin_id.as_str());
            is_connected || is_primary_signal_in || is_spare_in || full_port_expand
        }
    }
}
