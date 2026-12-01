use alloc::vec::Vec;

use tona_studio_protocol::server::{
    AgentChatSlice, ArrangementSlice, AutomationLaneEntry, AutomationPointEntry, ClipSlotEntry,
    ClipSummary, CollabSlice, DeviceEntry, DevicesSlice, DrumPatternEntry, DrumStepEntry,
    LiveSlice, MarkerSummary, ModulatorEntry, NoteEntry, ParamEntry, PatternEditorSlice,
    PreferencesSlice, SceneEntry, SectionSummary, StudioSlice, TrackDevicesEntry, TrackMixerEntry,
    TrackSlotsEntry, TracksMixerSlice, TransportSlice, WorkspaceSlice,
};

use crate::state::StudioState;

/// Extracts the [`WorkspaceSlice`] from current state.
#[must_use]
pub fn extract_workspace_slice(state: &StudioState) -> WorkspaceSlice {
    WorkspaceSlice::new(
        state.slice_versions.workspace,
        state.code_text.clone(),
        state.active_file.clone(),
    )
}

/// Extracts the [`ArrangementSlice`] from current state.
#[must_use]
pub fn extract_arrangement_slice(state: &StudioState) -> ArrangementSlice {
    let mut clips = Vec::new();
    for track in &state.tracks {
        for clip in &track.clips {
            clips.push(ClipSummary {
                id: clip.id,
                track_id: clip.track_id,
                name: clip.name.clone(),
                start: clip.start,
                duration: clip.duration,
                slip_offset: clip.slip_offset,
                gain: clip.gain,
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
                muted: clip.muted,
                color_hex: clip.color_hex.clone(),
            });
        }
    }
    let markers = state
        .markers
        .iter()
        .map(|m| MarkerSummary {
            id: m.id,
            position: m.position,
            label: m.label.clone(),
            color_hex: m.color_hex.clone(),
        })
        .collect();
    let sections = state
        .sections
        .iter()
        .map(|s| SectionSummary {
            id: s.id,
            name: s.name.clone(),
            length_bars: s.length_bars,
        })
        .collect();
    ArrangementSlice::new(state.slice_versions.arrangement, clips, markers, sections)
}

/// Extracts the [`TracksMixerSlice`] from current state.
#[must_use]
pub fn extract_tracks_mixer_slice(state: &StudioState) -> TracksMixerSlice {
    let tracks = state
        .tracks
        .iter()
        .map(|t| TrackMixerEntry {
            id: t.id,
            name: t.name.clone(),
            track_type: t.track_type.clone(),
            volume: t.volume,
            pan: t.pan,
            muted: t.muted,
            soloed: t.soloed,
            armed: t.armed,
            sends: t.sends.clone(),
            color_hex: t.color_hex.clone(),
        })
        .collect();
    TracksMixerSlice::new(state.slice_versions.tracks_mixer, tracks)
}

/// Extracts the [`DevicesSlice`] from current state.
#[must_use]
pub fn extract_devices_slice(state: &StudioState) -> DevicesSlice {
    let track_devices = state
        .tracks
        .iter()
        .map(|t| {
            let devices = t
                .devices
                .iter()
                .map(|d| {
                    let params = d
                        .params
                        .iter()
                        .map(|(&id, &value)| ParamEntry { id, value })
                        .collect();
                    DeviceEntry {
                        id: d.id,
                        device_type: d.device_type.clone(),
                        slot_index: d.slot_index,
                        bypassed: d.bypassed,
                        params,
                    }
                })
                .collect();
            let modulators = t
                .modulators
                .iter()
                .map(|m| ModulatorEntry {
                    id: m.id,
                    modulator_type: m.modulator_type.clone(),
                    target_device_id: m.target_device_id,
                    target_param_id: m.target_param_id,
                    depth: m.depth,
                })
                .collect();
            let automation_lanes = t
                .automation_lanes
                .iter()
                .map(|lane| {
                    let points = lane
                        .points
                        .iter()
                        .map(|p| AutomationPointEntry {
                            position: p.position,
                            value: p.value,
                            curve_type: p.curve_type.clone(),
                            tension: p.tension,
                        })
                        .collect();
                    AutomationLaneEntry {
                        lane_id: lane.lane_id,
                        points,
                    }
                })
                .collect();
            TrackDevicesEntry {
                track_id: t.id,
                devices,
                modulators,
                automation_lanes,
            }
        })
        .collect();
    DevicesSlice::new(state.slice_versions.devices, track_devices)
}

/// Extracts the [`PatternEditorSlice`] from current state.
#[must_use]
pub fn extract_pattern_editor_slice(state: &StudioState) -> PatternEditorSlice {
    let mut notes = Vec::new();
    let mut drum_patterns = Vec::new();

    if let Some(tid) = state.active_pattern_track
        && let Some(track) = state.find_track(tid)
    {
        let target_clip = state
            .active_pattern_clip
            .and_then(|cid| track.clips.iter().find(|c| c.id == cid))
            .or_else(|| track.clips.iter().find(|c| !c.notes.is_empty()))
            .or_else(|| track.clips.first());

        if let Some(clip) = target_clip {
            for n in &clip.notes {
                notes.push(NoteEntry {
                    id: n.id,
                    pitch: n.pitch,
                    start: n.start,
                    duration: n.duration,
                    velocity: n.velocity,
                });
            }
        }
        for dp in &track.drum_patterns {
            let mut steps = Vec::new();
            for (&(voice, step), s) in &dp.steps {
                steps.push(DrumStepEntry {
                    voice,
                    step,
                    active: s.active,
                    velocity: s.velocity,
                });
            }
            drum_patterns.push(DrumPatternEntry {
                pattern_index: dp.pattern_index,
                steps,
            });
        }

        return PatternEditorSlice::new(
            state.slice_versions.pattern_editor,
            Some(track.id),
            target_clip.map(|c| c.id).or(state.active_pattern_clip),
            notes,
            drum_patterns,
        );
    }

    let has_non_master = state
        .tracks
        .iter()
        .any(|t| !t.name.eq_ignore_ascii_case("master"));

    let melodic_track = state.tracks.iter().find(|t| {
        (!has_non_master || !t.name.eq_ignore_ascii_case("master"))
            && t.clips.iter().any(|c| !c.notes.is_empty())
    });

    let mut resolved_track_id = state.active_pattern_track;
    let mut resolved_clip_id = state.active_pattern_clip;

    if let Some(track) = melodic_track {
        resolved_track_id = Some(track.id);
        let target_clip = state
            .active_pattern_clip
            .and_then(|cid| track.clips.iter().find(|c| c.id == cid))
            .or_else(|| track.clips.iter().find(|c| !c.notes.is_empty()))
            .or_else(|| track.clips.first());
        if let Some(clip) = target_clip {
            resolved_clip_id = Some(clip.id);
            for n in &clip.notes {
                notes.push(NoteEntry {
                    id: n.id,
                    pitch: n.pitch,
                    start: n.start,
                    duration: n.duration,
                    velocity: n.velocity,
                });
            }
        }
    }

    let mut voice_slot: u8 = 0;
    for track in &state.tracks {
        if has_non_master && track.name.eq_ignore_ascii_case("master") {
            continue;
        }
        if track.drum_patterns.is_empty() {
            continue;
        }
        if resolved_track_id.is_none() {
            resolved_track_id = Some(track.id);
            if resolved_clip_id.is_none() {
                resolved_clip_id = track.clips.first().map(|c| c.id);
            }
        }
        for dp in &track.drum_patterns {
            let mut steps = Vec::new();
            for (&(voice, step), s) in &dp.steps {
                let effective_voice = if voice == 0 && voice_slot > 0 {
                    voice_slot
                } else {
                    voice
                };
                steps.push(DrumStepEntry {
                    voice: effective_voice,
                    step,
                    active: s.active,
                    velocity: s.velocity,
                });
            }
            if let Some(existing) = drum_patterns
                .iter_mut()
                .find(|e: &&mut DrumPatternEntry| e.pattern_index == dp.pattern_index)
            {
                existing.steps.extend(steps);
            } else {
                drum_patterns.push(DrumPatternEntry {
                    pattern_index: dp.pattern_index,
                    steps,
                });
            }
        }
        voice_slot = voice_slot.saturating_add(1);
    }

    PatternEditorSlice::new(
        state.slice_versions.pattern_editor,
        resolved_track_id,
        resolved_clip_id,
        notes,
        drum_patterns,
    )
}

/// Extracts the [`LiveSlice`] from current state.
#[must_use]
pub fn extract_live_slice(state: &StudioState) -> LiveSlice {
    let scenes = state
        .scenes
        .iter()
        .map(|s| {
            let (action, duration_beats) = match &s.follow_action {
                Some(fa) => (Some(fa.action.clone()), Some(fa.duration_beats)),
                None => (None, None),
            };
            SceneEntry {
                index: s.index,
                action,
                duration_beats,
            }
        })
        .collect();
    let tracks_slots = state
        .tracks
        .iter()
        .map(|t| {
            let slots = t
                .clip_slots
                .iter()
                .map(|slot| ClipSlotEntry {
                    slot_index: slot.slot_index,
                    clip_id: slot.clip_id,
                    is_playing: slot.is_playing,
                })
                .collect();
            TrackSlotsEntry {
                track_id: t.id,
                slots,
                active_slot: t.active_clip_slot,
                in_session_mode: t.in_session_mode,
            }
        })
        .collect();
    #[cfg(feature = "tonalang")]
    let cell_follow_actions = {
        let mut map = alloc::collections::BTreeMap::new();
        if !state.code_text.is_empty() {
            let lens = tonalang::lens::extract_document_lens(&state.code_text);
            for spec in tonalang::runtime::live_control::session_launcher::extract_cell_follow_actions_from_source(&state.code_text) {
                if let Some(sec_idx) = lens.sections.iter().position(|s| {
                    s.name
                        .trim_start_matches('#')
                        .eq_ignore_ascii_case(&spec.section_name)
                }) {
                    map.insert(
                        alloc::format!("{sec_idx}:{}", spec.track_id.to_ascii_lowercase()),
                        spec.action,
                    );
                }
            }
        }
        map
    };
    #[cfg(not(feature = "tonalang"))]
    let cell_follow_actions = alloc::collections::BTreeMap::new();
    LiveSlice::new(state.slice_versions.live, scenes, tracks_slots)
        .with_cell_follow_actions(cell_follow_actions)
}

/// Extracts the [`TransportSlice`] from current state.
#[must_use]
pub const fn extract_transport_slice(state: &StudioState) -> TransportSlice {
    TransportSlice::new(
        state.slice_versions.transport,
        state.transport.bpm,
        state.transport.time_signature,
        (
            state.transport.loop_region.0,
            state.transport.loop_region.1,
            state.transport.loop_enabled,
        ),
        state.transport.playhead,
        state.transport.is_playing,
    )
}

/// Extracts the [`CollabSlice`] from current state.
#[must_use]
pub fn extract_collab_slice(state: &StudioState) -> CollabSlice {
    CollabSlice::new(
        state.slice_versions.collab,
        state.collab_peers.clone(),
        state.collab_chat_messages.clone(),
    )
}

/// Extracts the [`AgentChatSlice`] from current state.
#[must_use]
pub fn extract_agent_chat_slice(state: &StudioState) -> AgentChatSlice {
    AgentChatSlice::new(
        state.slice_versions.agent_chat,
        state.agent_is_busy,
        state.agent_messages.clone(),
        state.agent_pending_diff.clone(),
    )
}

/// Extracts the [`PreferencesSlice`] from current state.
#[must_use]
pub fn extract_preferences_slice(state: &StudioState) -> PreferencesSlice {
    PreferencesSlice::new(
        state.slice_versions.preferences,
        state.theme.clone(),
        state.preferences_json.clone(),
    )
}

/// Extracts all 10 slices from current state.
#[must_use]
pub fn extract_all_slices(state: &StudioState) -> Vec<StudioSlice> {
    alloc::vec![
        StudioSlice::Workspace(extract_workspace_slice(state)),
        StudioSlice::Arrangement(extract_arrangement_slice(state)),
        StudioSlice::TracksMixer(extract_tracks_mixer_slice(state)),
        StudioSlice::Devices(extract_devices_slice(state)),
        StudioSlice::PatternEditor(extract_pattern_editor_slice(state)),
        StudioSlice::Live(extract_live_slice(state)),
        StudioSlice::Transport(extract_transport_slice(state)),
        StudioSlice::Collab(extract_collab_slice(state)),
        StudioSlice::AgentChat(extract_agent_chat_slice(state)),
        StudioSlice::Preferences(extract_preferences_slice(state)),
    ]
}
