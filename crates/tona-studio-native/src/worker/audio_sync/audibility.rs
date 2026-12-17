//! Graph-aware hierarchical folder-bus and return-bus solo/mute audibility synchronization
//! for the native real-time audio driver (`tona-studio-native`).

use std::borrow::Cow;

use audio_engine::{
    AudioCommand, NodeId, RealtimeAudioDriver,
    events::{MidiEvent, TimedMidiEvent},
    routing::{TrackAudibilitySpec, compute_effective_track_audibility_with_transitions},
};
use tona_studio_core::{StudioState, TrackState};
use tonalang::{
    audio_engine_bridge::{normalize_parameter_value, resolve_parameter_name},
    lens::{TrackGroupLens, extract_track_groups},
    types::{CompiledGraph, constants as vs_const},
};

use super::{
    MIDI_CC_ALL_NOTES_OFF, MUTED_LINEAR_GAIN, NativeScheduledSequence, SCHEDULED_SEQUENCE,
    SEND_AUDIBLE_THRESHOLD_DB, TRACK_TYPE_AUX, TRACK_TYPE_MASTER, TRACK_TYPE_RETURN,
    send_graph_cmd,
};

const PARAM_BUS_MEMBERS: &str = "bus_members";

pub(super) fn is_return_or_aux_track(track: &TrackState) -> bool {
    track.track_type.eq_ignore_ascii_case(TRACK_TYPE_RETURN)
        || track.track_type.eq_ignore_ascii_case(TRACK_TYPE_AUX)
        || tona_studio_core::intents::mixer::is_internal_return_bus_name(&track.name)
}

/// Resolves `node_or_stage_name` to a track index in `tracks`, checking exact case-insensitive
/// track-name matches across all tracks first before longest-prefix `<track>_*` stage names so
/// `"kick_sub"` never prefix-collides with `"kick"`.
#[must_use]
fn resolve_track_index_by_node_name(
    tracks: &[TrackState],
    node_or_stage_name: &str,
) -> Option<usize> {
    if let Some(exact_idx) = tracks
        .iter()
        .position(|t| node_or_stage_name.eq_ignore_ascii_case(&t.name))
    {
        return Some(exact_idx);
    }
    tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            !t.name.is_empty()
                && node_or_stage_name.len() > t.name.len()
                && node_or_stage_name[..t.name.len()].eq_ignore_ascii_case(&t.name)
                && node_or_stage_name.as_bytes()[t.name.len()] == b'_'
        })
        .max_by_key(|(_, t)| t.name.len())
        .map(|(idx, _)| idx)
}

fn extract_compiled_bus_groups(compiled: Option<&CompiledGraph>) -> Vec<(String, Vec<String>)> {
    let Some(graph) = compiled else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (node_name, cfg) in &graph.nodes {
        let Some(arr) = cfg
            .params
            .get(PARAM_BUS_MEMBERS)
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        let members: Vec<String> = arr
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        if !members.is_empty() {
            out.push((node_name.clone(), members));
        }
    }
    out
}

fn is_zero_member_return_bus_in_graph(track_name: &str, compiled: Option<&CompiledGraph>) -> bool {
    let Some(cfg) = compiled.and_then(|g| g.nodes.get(track_name)) else {
        return false;
    };
    cfg.params
        .get(PARAM_BUS_MEMBERS)
        .and_then(serde_json::Value::as_array)
        .is_some_and(Vec::is_empty)
}

/// Builds hierarchical [`TrackAudibilitySpec`] descriptors across `state.tracks`, wiring both
/// `.tona` folder-bus memberships (`Bus(member1, ...)`) and compiled audio routing edges.
#[must_use]
pub(super) fn build_mixer_audibility_specs(
    state: &StudioState,
    seq: &NativeScheduledSequence,
    return_indices: &[usize],
) -> Vec<TrackAudibilitySpec> {
    let ast_groups: Vec<TrackGroupLens> = extract_track_groups(&state.code_text, None);
    let compiled_groups = extract_compiled_bus_groups(seq.last_compiled_graph.as_ref());

    let is_folder_bus_name = |name: &str| -> bool {
        ast_groups
            .iter()
            .any(|g| g.bus_id.eq_ignore_ascii_case(name))
            || compiled_groups
                .iter()
                .any(|(b, _)| b.eq_ignore_ascii_case(name))
    };

    let mut specs: Vec<TrackAudibilitySpec> = state
        .tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let is_folder = is_folder_bus_name(&track.name);
            let solo_safe = !is_folder
                && (track.track_type.eq_ignore_ascii_case(TRACK_TYPE_MASTER)
                    || track.name.eq_ignore_ascii_case(TRACK_TYPE_MASTER)
                    || is_return_or_aux_track(track)
                    || is_zero_member_return_bus_in_graph(
                        &track.name,
                        seq.last_compiled_graph.as_ref(),
                    ));
            TrackAudibilitySpec {
                track_id: idx,
                muted: track.muted,
                soloed: track.soloed,
                solo_safe,
                was_audible: seq
                    .last_track_audibility
                    .get(&track.id)
                    .copied()
                    .unwrap_or(!track.muted),
                parent_group: None,
                downstream_targets: track
                    .sends
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, db)| {
                        (db.0 > SEND_AUDIBLE_THRESHOLD_DB)
                            .then(|| return_indices.get(slot).copied())
                            .flatten()
                            .filter(|&ret| ret != idx)
                    })
                    .collect(),
            }
        })
        .collect();

    let find_exact_idx = |name: &str| -> Option<usize> {
        state
            .tracks
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name))
    };

    for group in &ast_groups {
        if let Some(bus_idx) = find_exact_idx(&group.bus_id) {
            for member in &group.members {
                if let Some(child_idx) = find_exact_idx(member)
                    && child_idx != bus_idx
                {
                    specs[child_idx].parent_group = Some(bus_idx);
                    if !specs[child_idx].downstream_targets.contains(&bus_idx) {
                        specs[child_idx].downstream_targets.push(bus_idx);
                    }
                }
            }
        }
    }
    for (bus_name, members) in &compiled_groups {
        if let Some(bus_idx) = find_exact_idx(bus_name) {
            for member in members {
                if let Some(child_idx) = find_exact_idx(member)
                    && child_idx != bus_idx
                {
                    if specs[child_idx].parent_group.is_none() {
                        specs[child_idx].parent_group = Some(bus_idx);
                    }
                    if !specs[child_idx].downstream_targets.contains(&bus_idx) {
                        specs[child_idx].downstream_targets.push(bus_idx);
                    }
                }
            }
        }
    }

    if let Some(ref compiled) = seq.last_compiled_graph {
        for conn in &compiled.connections {
            if !conn.is_modulation
                && conn.target_param.is_none()
                && let (Some(src), Some(dst)) = (
                    resolve_track_index_by_node_name(&state.tracks, &conn.source_id),
                    resolve_track_index_by_node_name(&state.tracks, &conn.target_id),
                )
                && src != dst
                && !specs[src].downstream_targets.contains(&dst)
            {
                specs[src].downstream_targets.push(dst);
            }
        }
    }
    specs
}

pub(super) fn send_resolved_node_param(
    seq: &mut NativeScheduledSequence,
    node_id: NodeId,
    module_type: &str,
    param_name: &str,
    raw_value: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    let resolved_name = resolve_parameter_name(module_type, param_name);
    let normalized_val = normalize_parameter_value(module_type, &resolved_name, raw_value) as f32;
    seq.applied_params
        .insert((node_id, resolved_name.clone()), normalized_val);
    send_graph_cmd(
        audio_driver,
        AudioCommand::UpdateParam(node_id, Cow::Owned(resolved_name), normalized_val),
        "send live UpdateParam",
    );
}

fn send_live_track_gain(
    track_name: &str,
    fader_linear_gain: f32,
    audible: bool,
    audio_driver: &RealtimeAudioDriver,
) -> bool {
    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let strip_name = format!("{track_name}_strip");
        let (target_node_id, is_strip) = if let Some(&strip_id) = seq.name_to_id.get(&strip_name) {
            (Some(strip_id), true)
        } else {
            (seq.name_to_id.get(track_name).copied(), false)
        };
        let Some(node_id) = target_node_id else {
            return false;
        };
        let effective_gain = if !audible {
            MUTED_LINEAR_GAIN
        } else if is_strip {
            fader_linear_gain
        } else {
            let base_gain = seq
                .last_compiled_graph
                .as_ref()
                .and_then(|g| g.nodes.get(track_name))
                .and_then(|n| n.params.get(vs_const::PARAM_GAIN))
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map_or(1.0_f32, |v| v as f32);
            base_gain * fader_linear_gain
        };
        send_graph_cmd(
            audio_driver,
            AudioCommand::SetGain(node_id, effective_gain),
            "send live SetGain",
        );
        send_resolved_node_param(
            &mut seq,
            node_id,
            vs_const::MODULE_AMPLIFIER,
            vs_const::PARAM_GAIN,
            f64::from(effective_gain),
            audio_driver,
        );
        true
    })
}

pub(super) fn send_live_track_or_device_param(
    track_name: &str,
    module_type: &str,
    param_name: &str,
    raw_value: f64,
    audio_driver: &RealtimeAudioDriver,
) -> bool {
    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let strip_name = format!("{track_name}_strip");
        let target_node_id =
            if param_name == vs_const::PARAM_GAIN || param_name == vs_const::PARAM_PAN {
                seq.name_to_id
                    .get(&strip_name)
                    .or_else(|| seq.name_to_id.get(track_name))
                    .copied()
            } else {
                seq.name_to_id.get(track_name).copied()
            };
        let Some(node_id) = target_node_id else {
            return false;
        };
        send_resolved_node_param(
            &mut seq,
            node_id,
            module_type,
            param_name,
            raw_value,
            audio_driver,
        );
        true
    })
}

pub(super) fn sync_live_mixer_gains_to_driver(
    state: &StudioState,
    changed_track_id: Option<tona_studio_protocol::ids::TrackId>,
    audio_driver: &RealtimeAudioDriver,
) -> bool {
    if state.tracks.is_empty() {
        return false;
    }
    let return_indices: Vec<usize> = state
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| is_return_or_aux_track(t))
        .map(|(idx, _)| idx)
        .collect();

    let (summary, prev_audible) = SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let specs = build_mixer_audibility_specs(state, &seq, &return_indices);
        let prev: Vec<bool> = specs.iter().map(|s| s.was_audible).collect();
        let summary = compute_effective_track_audibility_with_transitions(&specs);
        for (track, res) in state.tracks.iter().zip(&summary.results) {
            seq.last_track_audibility.insert(track.id, res.audible);
        }
        for &muted_idx in &summary.newly_muted_tracks {
            if let Some(track) = state.tracks.get(muted_idx)
                && let Some(&node_id) = seq.name_to_id.get(&track.name)
            {
                let cc = TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 0,
                        controller: MIDI_CC_ALL_NOTES_OFF,
                        value: 0.0,
                    },
                };
                send_graph_cmd(
                    audio_driver,
                    AudioCommand::InjectMidi(node_id, vec![cc]),
                    "emit All-Notes-Off",
                );
            }
        }
        (summary, prev)
    });

    let mut updated_any = false;
    for ((track, res), &was_audible) in state.tracks.iter().zip(&summary.results).zip(&prev_audible)
    {
        if was_audible == res.audible
            && !res.newly_muted
            && changed_track_id.is_some_and(|id| id != track.id)
        {
            continue;
        }
        let fader_linear = audio_engine::fast_math::db_to_linear(track.volume.0);
        updated_any |= send_live_track_gain(&track.name, fader_linear, res.audible, audio_driver);
    }
    updated_any
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use audio_engine::{
        RealtimeAudioConfig, RealtimeAudioDriver, routing::compute_effective_track_audibility,
    };
    use tona_studio_core::{StudioCore, TrackState};
    use tona_studio_protocol::ids::TrackId;

    use super::{
        build_mixer_audibility_specs, resolve_track_index_by_node_name,
        sync_live_mixer_gains_to_driver,
    };
    use crate::worker::{
        audio_sync::{
            NativeScheduledSequence, SCHEDULED_SEQUENCE, dispatch_events_in_window,
            sync_compiled_graph_to_driver,
        },
        calibration_tone::CalibrationTestToneControl,
        plan_sync::shutdown_thread_plan_sync,
    };

    #[test]
    fn resolve_track_index_disambiguates_prefix_track_names_and_folder_hierarchy() {
        let tracks = vec![
            TrackState::new(TrackId(1), "kick", "Drum"),
            TrackState::new(TrackId(2), "kick_sub", "PolySynth"),
            TrackState::new(TrackId(3), "drums", "Bus"),
        ];
        assert_eq!(resolve_track_index_by_node_name(&tracks, "kick"), Some(0));
        assert_eq!(
            resolve_track_index_by_node_name(&tracks, "kick_sub"),
            Some(1)
        );
        assert_eq!(
            resolve_track_index_by_node_name(&tracks, "kick_sub_fx_1"),
            Some(1)
        );
        assert_eq!(
            resolve_track_index_by_node_name(&tracks, "kick_strip"),
            Some(0)
        );

        let mut core = StudioCore::new();
        core.state_mut().code_text = String::from(
            r#"bpm: 120
kick = PolySynth(waveform: #sine, attack: 0.002, sustain: 1.0)
kick_sub = PolySynth(waveform: #sine, attack: 0.002, sustain: 1.0)
lead = PolySynth(waveform: #saw, attack: 0.002, sustain: 1.0)
drums = Bus(kick, kick_sub)
#s 2bars {
    kick [C3:8]
    kick_sub [C2:8]
    lead [C5:8]
}
song {
    #s
}
"#,
        );
        core.state_mut().tracks = vec![
            TrackState::new(TrackId(1), "kick", "PolySynth"),
            TrackState::new(TrackId(2), "kick_sub", "PolySynth"),
            TrackState::new(TrackId(3), "lead", "PolySynth"),
            TrackState::new(TrackId(4), "drums", "Bus"),
        ];
        // Solo folder `drums` -> `kick` and `kick_sub` stay audible, `lead` is muted!
        core.state_mut().tracks[3].soloed = true;
        let seq = NativeScheduledSequence::default();
        let specs = build_mixer_audibility_specs(core.state(), &seq, &[]);
        assert_eq!(specs[0].parent_group, Some(3));
        assert_eq!(specs[1].parent_group, Some(3));
        assert_eq!(specs[2].parent_group, None);
        let res = compute_effective_track_audibility(&specs);
        assert!(res[0].audible && res[1].audible && !res[2].audible && res[3].audible);

        // Verify hot-recompile preserves active solo silence on `lead` while `drums` renders audio!
        core.state_mut().tracks[0].muted = true;
        core.state_mut().tracks[1].muted = true;
        core.state_mut().tracks[3].soloed = false;
        core.state_mut().tracks[0].soloed = true;
        core.state_mut().tracks[0].muted = false;
        // Only `kick` (inside `drums`) is soloed and unmuted; `lead` must remain silent after hot recompile!
        core.state_mut().tracks[0].muted = true; // mute `kick` too while soloed -> total silence!
        core.state_mut().transport.is_playing = true;
        let cal = Arc::new(CalibrationTestToneControl::new());
        let mut driver = RealtimeAudioDriver::new_manual(RealtimeAudioConfig::default());
        driver.play().expect("start manual driver");
        sync_compiled_graph_to_driver(&core, None, &driver, true, &cal);
        SCHEDULED_SEQUENCE
            .with(|c| dispatch_events_in_window(&mut c.borrow_mut(), -1e-6, 1.0, &driver));
        let mut block = [0.0_f32; 1024];
        let mut muted_peak = 0.0_f32;
        for _ in 0..8 {
            assert!(driver.process_manual_block(&mut block));
            for &s in &block {
                muted_peak = muted_peak.max(s.abs());
            }
        }
        assert!(
            muted_peak < 1.0e-4,
            "hot-compiled graph must preserve solo/mute silencing on lead, got peak={muted_peak}"
        );

        // Unmute soloed `kick` -> `drums` (`Bus`) + `kick` produce audible signal!
        core.state_mut().tracks[0].muted = false;
        assert!(sync_live_mixer_gains_to_driver(
            core.state(),
            Some(TrackId(1)),
            &driver
        ));
        let mut unmuted_peak = 0.0_f32;
        for _ in 0..8 {
            assert!(driver.process_manual_block(&mut block));
            for &s in &block {
                unmuted_peak = unmuted_peak.max(s.abs());
            }
        }
        assert!(
            unmuted_peak > 1.0e-3,
            "unmuting soloed child kick must pass audio through parent Bus drums, got peak={unmuted_peak}"
        );
        shutdown_thread_plan_sync();
    }
}
