use alloc::{format, string::String};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::{
    ids::{Beat, TrackId},
    intent::StudioIntent,
};

use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::{ClipSlotState, FollowActionState, SceneState, StudioState},
};

mod launcher;

pub use self::launcher::{execute_live_command, execute_live_command_str, parse_live_command};

/// Handles live performance, scene launching, and clip slot intents.
///
/// # Errors
/// Returns [`Reject`] if track ID is not found.
pub fn handle_live_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::LaunchScene { scene_index } => Ok(launch_scene(state, scene_index)),
        StudioIntent::LaunchClipSlot {
            track_id,
            slot_index,
        } => launch_clip_slot(state, track_id, slot_index),
        StudioIntent::StopClipTrack { track_id } => stop_clip_track(state, track_id),
        StudioIntent::ReturnToArrangement { track_id } => return_to_arrangement(state, track_id),
        StudioIntent::SetSceneFollowAction {
            scene_index,
            action,
            duration_beats,
        } => set_scene_follow_action(state, scene_index, action, duration_beats),
        _ => Err(Reject::bad_request("Unsupported live performance intent")),
    }
}

pub(super) fn launch_scene(state: &mut StudioState, scene_index: u32) -> StateDelta {
    while state.scenes.len() <= scene_index as usize {
        let idx = state.scenes.len() as u32;
        state.scenes.push(SceneState {
            index: idx,
            follow_action: None,
        });
    }
    for track in &mut state.tracks {
        while track.clip_slots.len() <= scene_index as usize {
            let idx = track.clip_slots.len() as u32;
            track.clip_slots.push(ClipSlotState {
                slot_index: idx,
                clip_id: None,
                is_playing: false,
            });
        }
        for slot in &mut track.clip_slots {
            slot.is_playing = slot.slot_index == scene_index;
        }
        track.active_clip_slot = Some(scene_index);
        track.in_session_mode = true;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    StateDelta::new(
        op_id,
        format!("Launched scene {scene_index}"),
        DomainKind::Live,
    )
}

pub(super) fn launch_clip_slot(
    state: &mut StudioState,
    track_id: TrackId,
    slot_index: u32,
) -> Result<StateDelta, Reject> {
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    while track.clip_slots.len() <= slot_index as usize {
        let idx = track.clip_slots.len() as u32;
        track.clip_slots.push(ClipSlotState {
            slot_index: idx,
            clip_id: None,
            is_playing: false,
        });
    }
    for slot in &mut track.clip_slots {
        slot.is_playing = slot.slot_index == slot_index;
    }
    track.active_clip_slot = Some(slot_index);
    track.in_session_mode = true;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Launched clip slot {slot_index} on track {track_id}"),
        DomainKind::Live,
    ))
}

pub(super) fn stop_clip_track(
    state: &mut StudioState,
    track_id: TrackId,
) -> Result<StateDelta, Reject> {
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    for slot in &mut track.clip_slots {
        slot.is_playing = false;
    }
    track.active_clip_slot = None;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Stopped clips on track {track_id}"),
        DomainKind::Live,
    ))
}

pub(super) fn return_to_arrangement(
    state: &mut StudioState,
    track_id: Option<TrackId>,
) -> Result<StateDelta, Reject> {
    if let Some(tid) = track_id {
        let track = state
            .find_track_mut(tid)
            .ok_or_else(|| Reject::not_found(format!("Track {tid} not found")))?;
        track.in_session_mode = false;
        track.active_clip_slot = None;
        for slot in &mut track.clip_slots {
            slot.is_playing = false;
        }
        let op_id = state.next_op_id();
        state.bump_revision();
        Ok(StateDelta::new(
            op_id,
            format!("Returned track {tid} to arrangement"),
            DomainKind::Live,
        ))
    } else {
        for track in &mut state.tracks {
            track.in_session_mode = false;
            track.active_clip_slot = None;
            for slot in &mut track.clip_slots {
                slot.is_playing = false;
            }
        }
        let op_id = state.next_op_id();
        state.bump_revision();
        Ok(StateDelta::new(
            op_id,
            "Returned all tracks to arrangement",
            DomainKind::Live,
        ))
    }
}

fn set_scene_follow_action(
    state: &mut StudioState,
    scene_index: u32,
    action: String,
    duration_beats: Beat,
) -> Result<StateDelta, Reject> {
    if duration_beats.0 <= 0.0 {
        return Err(Reject::bad_request(
            "Follow action duration must be positive",
        ));
    }
    while state.scenes.len() <= scene_index as usize {
        let idx = state.scenes.len() as u32;
        state.scenes.push(SceneState {
            index: idx,
            follow_action: None,
        });
    }
    state.scenes[scene_index as usize].follow_action = Some(FollowActionState {
        action: action.clone(),
        duration_beats,
    });
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        let sec_name = state
            .sections
            .get(scene_index as usize)
            .map_or_else(|| String::from("intro"), |s| s.name.clone());
        state.code_text =
            tonalang::runtime::live_control::upsert_distinct_follow_action_with_repeats_in_source(
                &state.code_text,
                &sec_name,
                &action,
                None,
            );
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set scene {scene_index} follow action '{action}' for {duration_beats}"),
        DomainKind::Live,
    ))
}

/// Target destination for a live jump (`go`) command (`SPEC.md` §16.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GoTarget {
    /// 1-based bar number, jumping to its downbeat (e.g. `go 49`).
    Bar(u32),
    /// 1-based bar and beat (e.g. `go 17.3`).
    BarBeat(u32, u32),
    /// Section name without `#` prefix (e.g. `go #chorus`).
    Section(String),
    /// Marker label (e.g. `go "Last chorus"`).
    Marker(String),
}

/// Target for a live looping command (`SPEC.md` §16.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LoopTarget {
    /// Section name without `#` prefix (e.g. `loop #break`).
    Section(String),
    /// Bar range (e.g. `loop 49..57`).
    Range(f64, f64),
    /// Disable loop (`loop off`).
    Off,
}

/// Strongly-typed live console command (`SPEC.md` §16.2, Appendix A).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LiveConsoleCommand {
    /// `play #section [now] [morph: <dur>]` or `play <track> #section [now]`.
    Play {
        track: Option<String>,
        section: String,
        morph: Option<String>,
        now: bool,
    },
    /// `stop` or `stop <track>`.
    Stop { track: Option<String> },
    /// `go <bar>` / `go <bar.beat>` / `go #section` / `go "Marker Name" [now]`.
    Go { target: GoTarget, now: bool },
    /// `loop #section` / `loop <start>..<end>` / `loop off`.
    Loop { target: LoopTarget },
    /// `back`: return all tracks to arrangement timeline.
    Back,
    /// `record` or `record off`: capture live launches into song block.
    Record { enabled: bool },
}

impl LiveConsoleCommand {
    /// Attempts to map this live console command to a strongly-typed [`StudioIntent`].
    #[must_use]
    pub fn to_studio_intent(&self, state: &StudioState) -> Option<StudioIntent> {
        match self {
            Self::Play {
                track: None,
                section,
                ..
            } => {
                let scene_idx = find_scene_index(state, section)?;
                Some(StudioIntent::LaunchScene {
                    scene_index: scene_idx,
                })
            }
            Self::Play {
                track: Some(track_name),
                section,
                ..
            } => {
                let track = state
                    .tracks
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(track_name))?;
                let scene_idx = find_scene_index(state, section)?;
                Some(StudioIntent::LaunchClipSlot {
                    track_id: track.id,
                    slot_index: scene_idx,
                })
            }
            Self::Stop {
                track: Some(track_name),
            } => {
                let track = state
                    .tracks
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(track_name))?;
                Some(StudioIntent::StopClipTrack { track_id: track.id })
            }
            Self::Back => Some(StudioIntent::ReturnToArrangement { track_id: None }),
            Self::Loop {
                target: LoopTarget::Off,
            } => Some(StudioIntent::ToggleLoop {
                enabled: Some(false),
            }),
            Self::Loop {
                target: LoopTarget::Range(start_bar, end_bar),
            } => {
                let bpb = if state.transport.time_signature.0 == 0 {
                    4.0
                } else {
                    f64::from(state.transport.time_signature.0)
                };
                let start_beat = Beat((start_bar - 1.0).max(0.0) * bpb);
                let end_beat = Beat((end_bar - 1.0).max(0.0) * bpb);
                Some(StudioIntent::SetLoopRegion {
                    start: start_beat,
                    end: end_beat,
                })
            }
            Self::Loop {
                target: LoopTarget::Section(sec_name),
            } => {
                let (start_beat, end_beat) = resolve_section_span_beats(state, sec_name)?;
                Some(StudioIntent::SetLoopRegion {
                    start: start_beat,
                    end: end_beat,
                })
            }
            _ => None,
        }
    }
}

#[must_use]
pub(super) fn find_scene_index(state: &StudioState, section_name: &str) -> Option<u32> {
    let clean = section_name.trim().trim_start_matches('#');
    if clean.is_empty() {
        return None;
    }
    if let Some(idx) = state
        .sections
        .iter()
        .position(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(clean))
    {
        return match u32::try_from(idx) {
            Ok(id) => Some(id),
            Err(err) => {
                tracing::warn!(scene_index = idx, error = %err, "Scene index overflowed u32");
                None
            }
        };
    }
    #[cfg(feature = "tonalang")]
    if state.sections.is_empty() && !state.code_text.trim().is_empty() {
        let lens = tonalang::lens::extract_document_lens(&state.code_text);
        if let Some(idx) = lens
            .sections
            .iter()
            .position(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(clean))
        {
            return match u32::try_from(idx) {
                Ok(id) => Some(id),
                Err(err) => {
                    tracing::warn!(scene_index = idx, error = %err, "Scene index overflowed u32");
                    None
                }
            };
        }
    }
    None
}

pub(super) fn resolve_section_start_beat(state: &StudioState, sec_name: &str) -> Option<Beat> {
    let clean = sec_name.trim_start_matches('#');
    let bpb = if state.transport.time_signature.0 == 0 {
        4.0
    } else {
        f64::from(state.transport.time_signature.0)
    };

    if let Some(idx) = state
        .sections
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(clean))
    {
        let prev_bars: f64 = state.sections[..idx].iter().map(|s| s.length_bars).sum();
        return Some(Beat(prev_bars * bpb));
    }

    let mut min_start: Option<Beat> = None;
    for track in &state.tracks {
        for clip in &track.clips {
            if clip.name.eq_ignore_ascii_case(clean) {
                min_start = match min_start {
                    None => Some(clip.start),
                    Some(cur) => Some(Beat(cur.0.min(clip.start.0))),
                };
            }
        }
    }

    min_start
}

pub(super) fn resolve_section_span_beats(
    state: &StudioState,
    sec_name: &str,
) -> Option<(Beat, Beat)> {
    let clean = sec_name.trim_start_matches('#');
    let bpb = if state.transport.time_signature.0 == 0 {
        4.0
    } else {
        f64::from(state.transport.time_signature.0)
    };

    if let Some(idx) = state
        .sections
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(clean))
    {
        let prev_bars: f64 = state.sections[..idx].iter().map(|s| s.length_bars).sum();
        let cur_bars = state.sections[idx].length_bars;
        let start = Beat(prev_bars * bpb);
        let end = Beat((prev_bars + cur_bars) * bpb);
        return Some((start, end));
    }

    let mut min_start: Option<Beat> = None;
    let mut max_end: Option<Beat> = None;
    for track in &state.tracks {
        for clip in &track.clips {
            if clip.name.eq_ignore_ascii_case(clean) {
                let clip_end = Beat(clip.start.0 + clip.duration.0);
                min_start = match min_start {
                    None => Some(clip.start),
                    Some(cur) => Some(Beat(cur.0.min(clip.start.0))),
                };
                max_end = match max_end {
                    None => Some(clip_end),
                    Some(cur) => Some(Beat(cur.0.max(clip_end.0))),
                };
            }
        }
    }

    match (min_start, max_end) {
        (Some(s), Some(e)) => Some((s, e)),
        _ => None,
    }
}
