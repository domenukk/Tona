#[cfg(feature = "tonalang")]
use alloc::string::String;
use alloc::{format, vec::Vec};

use tona_studio_protocol::ids::{Beat, ClipId, TrackId};

use crate::{
    intents::{DomainKind, Reject, StateDelta, timeline::find_clip_mut},
    state::{ClipState, NoteState, StudioState},
};

const CLIP_EPSILON: f64 = 1e-9;

#[cfg(feature = "tonalang")]
const METER_BAR_TOL: f64 = 1.0e-4;

#[cfg(feature = "tonalang")]
const MIN_CLIP_BARS: f64 = 0.015_625;

#[cfg(feature = "tonalang")]
fn build_source_meter_map(code_text: &str) -> tonalang::lens::workspace::LensMeterMap {
    let compiled = tonalang::lens::compile_cached_arc(code_text);
    let maybe_song = compiled.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|s| match s {
            tonalang::types::ast::Statement::Song(sb) => Some(sb),
            _ => None,
        })
    });
    tonalang::lens::workspace::LensMeterMap::from_source_and_song(code_text, maybe_song)
}

#[cfg(feature = "tonalang")]
fn resolve_meter_bar_and_rem(
    meter_map: &tonalang::lens::workspace::LensMeterMap,
    beat: f64,
) -> (u32, f64, f64) {
    let safe_beat = beat.max(0.0);
    let mut bar = meter_map.beats_to_song_time_pos(safe_beat).bar.max(1);
    while bar > 1 {
        let bar_start = meter_map.pos_to_beats(&tonalang::ast::SongTimePos::bar(bar));
        if bar_start <= safe_beat + METER_BAR_TOL {
            break;
        }
        bar -= 1;
    }
    let bar_start = meter_map.pos_to_beats(&tonalang::ast::SongTimePos::bar(bar));
    let local_bpb = meter_map.bpb_at_beat(bar_start).max(0.25);
    let rem = (safe_beat - bar_start).clamp(0.0, local_bpb);
    (bar, rem, local_bpb)
}

#[cfg(feature = "tonalang")]
fn beat_to_mutation_bar(meter_map: &tonalang::lens::workspace::LensMeterMap, beat: f64) -> f64 {
    let safe_bpb = meter_map.default_bpb().max(0.25);
    let (bar, rem, local_bpb) = resolve_meter_bar_and_rem(meter_map, beat);
    if rem <= METER_BAR_TOL {
        f64::from(bar)
    } else if rem < safe_bpb - METER_BAR_TOL {
        f64::from(bar) + (rem / safe_bpb)
    } else {
        f64::from(bar) + (rem / local_bpb).min(1.0 - METER_BAR_TOL)
    }
}

#[cfg(feature = "tonalang")]
fn continuous_meter_bar(meter_map: &tonalang::lens::workspace::LensMeterMap, beat: f64) -> f64 {
    let (bar, rem, local_bpb) = resolve_meter_bar_and_rem(meter_map, beat);
    f64::from(bar) + (rem / local_bpb)
}

#[cfg(feature = "tonalang")]
fn duration_beats_to_mutation_bars(
    meter_map: &tonalang::lens::workspace::LensMeterMap,
    start_beat: f64,
    dur_beats: f64,
) -> f64 {
    let start_bar = continuous_meter_bar(meter_map, start_beat);
    let end_bar = continuous_meter_bar(meter_map, start_beat + dur_beats.max(0.0));
    (end_bar - start_bar).max(MIN_CLIP_BARS)
}

#[cfg(feature = "tonalang")]
fn resolve_code_only_source_clip_id(code_text: &str, track_name: &str, src_cid: String) -> String {
    let synth_default = format!("{track_name}_clip");
    if !src_cid.eq_ignore_ascii_case(&synth_default) {
        return src_cid;
    }
    let lens = tonalang::lens::extract_document_lens_arc(code_text);
    if let Some(sec) = lens.sections.first() {
        return format!("{track_name}_{}", sec.name.trim_start_matches('#'));
    }
    format!("{track_name}_loop")
}

fn trim_notes_left(notes: &mut Vec<NoteState>, delta: f64) {
    let mut retained = Vec::new();
    for mut note in notes.drain(..) {
        let note_end = note.start.0 + note.duration.0;
        if note_end <= delta {
            continue;
        }
        if note.start.0 < delta {
            let cut = delta - note.start.0;
            note.duration = Beat(note.duration.0 - cut);
            note.start = Beat(0.0);
        } else {
            note.start = Beat(note.start.0 - delta);
        }
        retained.push(note);
    }
    *notes = retained;
}

fn trim_notes_right(notes: &mut Vec<NoteState>, max_dur: f64) {
    notes.retain_mut(|note| {
        if note.start.0 >= max_dur {
            false
        } else {
            if note.start.0 + note.duration.0 > max_dur {
                note.duration = Beat(max_dur - note.start.0);
            }
            true
        }
    });
}

struct OverlapResolution {
    main: Option<ClipState>,
    split: Option<ClipState>,
}

fn resolve_single_clip_overlap(
    mut clip: ClipState,
    s_a: f64,
    e_a: f64,
    next_id: ClipId,
) -> OverlapResolution {
    let s_b = clip.start.0;
    let e_b = s_b + clip.duration.0;

    let covers_start = s_b >= s_a - CLIP_EPSILON;
    let covers_end = e_b <= e_a + CLIP_EPSILON;

    if covers_start && covers_end {
        OverlapResolution {
            main: None,
            split: None,
        }
    } else if !covers_start && covers_end {
        let new_dur = s_a - s_b;
        if new_dur > CLIP_EPSILON {
            clip.duration = Beat(new_dur);
            clip.fade_out.0 = clip.fade_out.0.min(new_dur);
            trim_notes_right(&mut clip.notes, new_dur);
            OverlapResolution {
                main: Some(clip),
                split: None,
            }
        } else {
            OverlapResolution {
                main: None,
                split: None,
            }
        }
    } else if covers_start && !covers_end {
        let delta = e_a - s_b;
        let new_dur = e_b - e_a;
        if new_dur > CLIP_EPSILON {
            clip.start = Beat(e_a);
            clip.duration = Beat(new_dur);
            clip.slip_offset = Beat(clip.slip_offset.0 + delta);
            clip.fade_in.0 = clip.fade_in.0.min(new_dur);
            trim_notes_left(&mut clip.notes, delta);
            OverlapResolution {
                main: Some(clip),
                split: None,
            }
        } else {
            OverlapResolution {
                main: None,
                split: None,
            }
        }
    } else {
        let left_dur = s_a - s_b;
        let right_dur = e_b - e_a;
        let delta = e_a - s_b;

        let right_opt = if right_dur > CLIP_EPSILON {
            let mut right_clip = clip.clone();
            right_clip.id = next_id;
            right_clip.start = Beat(e_a);
            right_clip.duration = Beat(right_dur);
            right_clip.slip_offset = Beat(clip.slip_offset.0 + delta);
            right_clip.fade_in = Beat(0.0);
            right_clip.fade_out.0 = right_clip.fade_out.0.min(right_dur);
            trim_notes_left(&mut right_clip.notes, delta);
            Some(right_clip)
        } else {
            None
        };

        let left_opt = if left_dur > CLIP_EPSILON {
            clip.duration = Beat(left_dur);
            clip.fade_out = Beat(0.0);
            clip.fade_in.0 = clip.fade_in.0.min(left_dur);
            trim_notes_right(&mut clip.notes, left_dur);
            Some(clip)
        } else {
            None
        };

        OverlapResolution {
            main: left_opt,
            split: right_opt,
        }
    }
}

pub(super) fn resolve_clip_overlaps(
    state: &mut StudioState,
    track_id: TrackId,
    winner_id: ClipId,
) -> Result<(), Reject> {
    let old_clips = {
        let track = state
            .find_track_mut(track_id)
            .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
        core::mem::take(&mut track.clips)
    };

    let winner = old_clips
        .iter()
        .find(|c| c.id == winner_id)
        .ok_or_else(|| {
            Reject::not_found(format!("Clip {winner_id} not found on track {track_id}"))
        })?;
    let s_a = winner.start.0;
    let e_a = s_a + winner.duration.0;

    let mut new_clips = Vec::with_capacity(old_clips.len() + 1);
    let mut split_clips = Vec::new();

    for clip in old_clips {
        if clip.id == winner_id {
            new_clips.push(clip);
            continue;
        }

        let s_b = clip.start.0;
        let e_b = s_b + clip.duration.0;

        if s_a >= e_b - CLIP_EPSILON || s_b >= e_a - CLIP_EPSILON {
            new_clips.push(clip);
            continue;
        }

        let is_contained = s_b < s_a - CLIP_EPSILON && e_b > e_a + CLIP_EPSILON;
        let next_id = if is_contained {
            state.next_clip_id()
        } else {
            ClipId(0)
        };

        let res = resolve_single_clip_overlap(clip, s_a, e_a, next_id);
        if let Some(main) = res.main {
            new_clips.push(main);
        }
        if let Some(split) = res.split {
            split_clips.push(split);
        }
    }

    new_clips.extend(split_clips);
    new_clips.sort_by(|a, b| {
        a.start
            .0
            .total_cmp(&b.start.0)
            .then_with(|| a.id.0.cmp(&b.id.0))
    });

    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.clips = new_clips;
    Ok(())
}

pub(super) fn move_clip(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    new_start: Beat,
    target_track_id: Option<TrackId>,
) -> Result<StateDelta, Reject> {
    if new_start.0 < 0.0 {
        return Err(Reject::bad_request(
            "Clip start position cannot be negative",
        ));
    }
    super::ensure_clip_if_code_only(state, track_id, clip_id);
    let resolved_cid = state.find_clip(track_id, clip_id).map_or(clip_id, |c| c.id);
    #[cfg(feature = "tonalang")]
    let src_cid = state
        .find_clip(track_id, resolved_cid)
        .map_or_else(Default::default, super::effective_source_clip_id);
    let dest_track_id = target_track_id.unwrap_or(track_id);
    if dest_track_id == track_id {
        let clip = find_clip_mut(state, track_id, resolved_cid)?;
        clip.start = new_start;
    } else {
        if state.find_track(dest_track_id).is_none() {
            return Err(Reject::not_found(format!(
                "Target track {dest_track_id} not found"
            )));
        }
        let src_track = state
            .find_track_mut(track_id)
            .ok_or_else(|| Reject::not_found(format!("Source track {track_id} not found")))?;
        let clip_idx = src_track
            .clips
            .iter()
            .position(|c| c.id == resolved_cid)
            .ok_or_else(|| {
                Reject::not_found(format!("Clip {clip_id} not found on track {track_id}"))
            })?;
        let mut clip = src_track.clips.remove(clip_idx);
        let actual_dest_tid = state
            .find_track(dest_track_id)
            .map_or(dest_track_id, |t| t.id);
        clip.track_id = actual_dest_tid;
        clip.start = new_start;
        let dest_track = state
            .find_track_mut(dest_track_id)
            .ok_or_else(|| Reject::not_found(format!("Target track {dest_track_id} not found")))?;
        dest_track.clips.push(clip);
    }
    resolve_clip_overlaps(state, dest_track_id, resolved_cid)?;
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() && !src_cid.is_empty() {
        let meter_map = build_source_meter_map(&state.code_text);
        let dest_track_name = state.find_track(dest_track_id).map(|t| t.name.clone());
        let mutation = tonalang::lens::workspace::SongClipMutation::Move {
            new_start_bar: beat_to_mutation_bar(&meter_map, new_start.0),
            target_track_id: dest_track_name,
        };
        super::apply_song_clip_edit_if_tracked(state, track_id, &src_cid, &mutation)?;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Moved clip {clip_id} to start {new_start} on track {dest_track_id}"),
        DomainKind::Timeline,
    ))
}

pub(super) fn trim_clip_start(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    new_start: Beat,
) -> Result<StateDelta, Reject> {
    super::ensure_clip_if_code_only(state, track_id, clip_id);
    let resolved_lookup_id = state.find_clip(track_id, clip_id).map_or(clip_id, |c| c.id);
    let clip = find_clip_mut(state, track_id, resolved_lookup_id)?;
    let resolved_cid = clip.id;
    let clip_end = clip.start.0 + clip.duration.0;
    if new_start.0 >= clip_end || new_start.0 < 0.0 {
        return Err(Reject::bad_request("Invalid trim start position"));
    }
    #[cfg(feature = "tonalang")]
    let src_cid = super::effective_source_clip_id(clip);
    let delta = new_start.0 - clip.start.0;
    clip.start = new_start;
    clip.duration = Beat(clip.duration.0 - delta);
    #[cfg(feature = "tonalang")]
    let new_dur_beats = clip.duration.0;
    clip.slip_offset = Beat(clip.slip_offset.0 + delta);
    #[cfg(feature = "tonalang")]
    let new_slip_beats = clip.slip_offset.0;
    trim_notes_left(&mut clip.notes, delta);

    resolve_clip_overlaps(state, track_id, resolved_cid)?;
    #[cfg(feature = "tonalang")]
    {
        let meter_map = build_source_meter_map(&state.code_text);
        let safe_bpb = meter_map.default_bpb().max(0.25);
        let (_, _, local_bpb) = resolve_meter_bar_and_rem(&meter_map, new_start.0);
        super::apply_song_clip_edit_if_tracked(
            state,
            track_id,
            &src_cid,
            &tonalang::lens::workspace::SongClipMutation::Trim {
                new_start_bar: beat_to_mutation_bar(&meter_map, new_start.0),
                new_length_bars: duration_beats_to_mutation_bars(
                    &meter_map,
                    new_start.0,
                    new_dur_beats,
                ),
            },
        )?;
        if (local_bpb - safe_bpb).abs() > METER_BAR_TOL && delta.abs() > METER_BAR_TOL {
            super::apply_song_clip_edit_if_tracked(
                state,
                track_id,
                &src_cid,
                &tonalang::lens::workspace::SongClipMutation::Slip {
                    new_slip_offset_beats: new_slip_beats,
                },
            )?;
        }
    }

    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Trimmed start of clip {clip_id} to {new_start}"),
        DomainKind::Timeline,
    ))
}

pub(super) fn trim_clip_end(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    new_end: Beat,
) -> Result<StateDelta, Reject> {
    super::ensure_clip_if_code_only(state, track_id, clip_id);
    let resolved_lookup_id = state.find_clip(track_id, clip_id).map_or(clip_id, |c| c.id);
    let clip = find_clip_mut(state, track_id, resolved_lookup_id)?;
    let resolved_cid = clip.id;
    if new_end.0 <= clip.start.0 {
        return Err(Reject::bad_request(
            "Trim end must be greater than clip start",
        ));
    }
    #[cfg(feature = "tonalang")]
    let src_cid = super::effective_source_clip_id(clip);
    #[cfg(feature = "tonalang")]
    let start_beats = clip.start.0;
    clip.duration = Beat(new_end.0 - clip.start.0);
    let max_dur = clip.duration.0;
    trim_notes_right(&mut clip.notes, max_dur);

    resolve_clip_overlaps(state, track_id, resolved_cid)?;
    #[cfg(feature = "tonalang")]
    {
        let meter_map = build_source_meter_map(&state.code_text);
        super::apply_song_clip_edit_if_tracked(
            state,
            track_id,
            &src_cid,
            &tonalang::lens::workspace::SongClipMutation::Trim {
                new_start_bar: beat_to_mutation_bar(&meter_map, start_beats),
                new_length_bars: duration_beats_to_mutation_bars(&meter_map, start_beats, max_dur),
            },
        )?;
    }

    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Trimmed end of clip {clip_id} to {new_end}"),
        DomainKind::Timeline,
    ))
}

pub(super) fn slip_clip_content(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    offset: Beat,
) -> Result<StateDelta, Reject> {
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty()
        && (state.find_track(track_id).is_none()
            || state
                .tracks
                .iter()
                .all(|t| t.name.eq_ignore_ascii_case("master")))
    {
        crate::intents::sync_state_from_code_lens(state);
    }
    super::ensure_clip_if_code_only(state, track_id, clip_id);
    let resolved_lookup_id = state.find_clip(track_id, clip_id).map_or(clip_id, |c| c.id);
    #[cfg(feature = "tonalang")]
    let track_name = state
        .find_track(track_id)
        .map_or_else(Default::default, |t| t.name.clone());
    let clip = find_clip_mut(state, track_id, resolved_lookup_id)?;
    #[cfg(feature = "tonalang")]
    let raw_src_cid = super::effective_source_clip_id(clip);
    clip.slip_offset = offset;
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        let src_cid = resolve_code_only_source_clip_id(&state.code_text, &track_name, raw_src_cid);
        let mutation = tonalang::lens::workspace::SongClipMutation::Slip {
            new_slip_offset_beats: offset.0,
        };
        super::apply_song_clip_edit_if_tracked(state, track_id, &src_cid, &mutation)?;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Slipped content of clip {clip_id} by {offset}"),
        DomainKind::Timeline,
    ))
}

pub(super) fn split_clip(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    split_at: Beat,
) -> Result<StateDelta, Reject> {
    super::ensure_clip_if_code_only(state, track_id, clip_id);
    let resolved_cid = state.find_clip(track_id, clip_id).map_or(clip_id, |c| c.id);
    let next_id = state.next_clip_id();
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    let clip_idx = track
        .clips
        .iter()
        .position(|c| c.id == resolved_cid)
        .ok_or_else(|| {
            Reject::not_found(format!("Clip {clip_id} not found on track {track_id}"))
        })?;
    let clip = &mut track.clips[clip_idx];
    let clip_end = clip.start.0 + clip.duration.0;
    if split_at.0 <= clip.start.0 || split_at.0 >= clip_end {
        return Err(Reject::bad_request(
            "Split point must be strictly within clip bounds",
        ));
    }
    #[cfg(feature = "tonalang")]
    let orig_start_beats = clip.start.0;
    #[cfg(feature = "tonalang")]
    let src_cid = super::effective_source_clip_id(clip);
    let left_len = split_at.0 - clip.start.0;
    let right_len = clip_end - split_at.0;
    let orig_fade_out = clip.fade_out;
    clip.duration = Beat(left_len);
    clip.fade_in = Beat(clip.fade_in.0.min(left_len));
    clip.fade_out = Beat(0.0);

    let mut right_clip = ClipState::new(
        next_id,
        track_id,
        format!("{} [split]", clip.name),
        split_at,
        Beat(right_len),
    );
    right_clip.slip_offset = Beat(clip.slip_offset.0 + left_len);
    #[cfg(feature = "tonalang")]
    let right_slip_beats = right_clip.slip_offset.0;
    right_clip.gain = clip.gain;
    right_clip.color_hex.clone_from(&clip.color_hex);
    right_clip.muted = clip.muted;
    right_clip.fade_in = Beat(0.0);
    right_clip.fade_out = Beat(orig_fade_out.0.min(right_len));

    let mut moved_notes = Vec::new();
    clip.notes.retain_mut(|note| {
        if note.start.0 >= left_len {
            let mut moved = note.clone();
            moved.start = Beat(moved.start.0 - left_len);
            moved_notes.push(moved);
            false
        } else {
            if note.start.0 + note.duration.0 > left_len {
                note.duration = Beat(left_len - note.start.0);
            }
            true
        }
    });
    right_clip.notes = moved_notes;

    track.clips.push(right_clip);
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        let meter_map = build_source_meter_map(&state.code_text);
        let safe_bpb = meter_map.default_bpb().max(0.25);
        let (_, _, local_bpb) = resolve_meter_bar_and_rem(&meter_map, split_at.0);
        let split_mut_bar = beat_to_mutation_bar(&meter_map, split_at.0);
        let mutation = tonalang::lens::workspace::SongClipMutation::Split {
            split_bar: split_mut_bar,
        };
        super::apply_song_clip_edit_if_tracked(state, track_id, &src_cid, &mutation)?;
        if (local_bpb - safe_bpb).abs() > METER_BAR_TOL {
            let left_cid = format!("{src_cid}_L");
            let right_cid = format!("{src_cid}_R");
            super::apply_song_clip_edit_if_tracked(
                state,
                track_id,
                &left_cid,
                &tonalang::lens::workspace::SongClipMutation::Trim {
                    new_start_bar: beat_to_mutation_bar(&meter_map, orig_start_beats),
                    new_length_bars: duration_beats_to_mutation_bars(
                        &meter_map,
                        orig_start_beats,
                        left_len,
                    ),
                },
            )?;
            super::apply_song_clip_edit_if_tracked(
                state,
                track_id,
                &right_cid,
                &tonalang::lens::workspace::SongClipMutation::Trim {
                    new_start_bar: split_mut_bar,
                    new_length_bars: duration_beats_to_mutation_bars(
                        &meter_map, split_at.0, right_len,
                    ),
                },
            )?;
            super::apply_song_clip_edit_if_tracked(
                state,
                track_id,
                &right_cid,
                &tonalang::lens::workspace::SongClipMutation::Slip {
                    new_slip_offset_beats: right_slip_beats,
                },
            )?;
        }
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Split clip {clip_id} at {split_at} producing new clip {next_id}"),
        DomainKind::Timeline,
    ))
}

#[cfg(all(test, feature = "tonalang"))]
mod tests {
    use tona_studio_protocol::{
        ids::{Beat, ClipId},
        intent::StudioIntent,
    };

    use crate::{intents::timeline::handle_timeline_intent, state::StudioState};

    const BEAT_TOL: f64 = 1.0e-3;

    #[test]
    fn m41_7_move_trim_and_split_clip_honor_mid_song_meter_changes() {
        let mut state = StudioState::new();
        state.code_text = alloc::string::String::from(
            "bpm: 120\nmeter: 4/4\nlead = PolySynth()\n\
             #intro 2bars {\n    lead [C4 _ _ _  E4 _ _ _  G4 _ _ _  B4 _ _ _]\n}\n\
             song {\n    #intro\n    lead 1 #intro dur: 2bars name: \"lead_a\"\n    meter 1: 4/4  3: 7/8\n}\n",
        );
        crate::intents::sync_state_from_code_lens(&mut state);
        let lead_idx = state
            .tracks
            .iter()
            .position(|t| t.name == "lead")
            .expect("lead track synced");
        let track_id = state.tracks[lead_idx].id;
        let clip_id = state.tracks[lead_idx].clips[0].id;

        // Bar 1..3 is 2 bars of 4/4 = 8.0 beats; Bar 3 is 7/8 (3.5 beats/bar), so Bar 4 starts at beat 11.5!
        let move_res = handle_timeline_intent(
            &mut state,
            StudioIntent::MoveClip {
                track_id,
                clip_id,
                new_start: Beat(11.5),
                target_track_id: None,
            },
        );
        assert!(move_res.is_ok(), "MoveClip failed: {move_res:?}");
        let collapsed_move = state
            .code_text
            .split_whitespace()
            .collect::<alloc::vec::Vec<_>>()
            .join(" ");
        assert!(
            collapsed_move.contains("lead 4 #intro"),
            "Moving clip to beat 11.5 after 4/4->7/8 meter change must land at bar 4, got:\n{}",
            state.code_text
        );
        let lead_idx = state
            .tracks
            .iter()
            .position(|t| t.name == "lead")
            .expect("lead track after move");
        let moved_clip = &state.tracks[lead_idx].clips[0];
        assert!((moved_clip.start.0 - 11.5).abs() < BEAT_TOL);

        // Trim end to 2 bars of 7/8 (7.0 beats -> end at 18.5 = Bar 6)
        let trim_cid = state.tracks[lead_idx].clips[0].id;
        let trim_res = handle_timeline_intent(
            &mut state,
            StudioIntent::TrimClipEnd {
                track_id,
                clip_id: trim_cid,
                new_end: Beat(18.5),
            },
        );
        assert!(trim_res.is_ok(), "TrimClipEnd failed: {trim_res:?}");
        assert!(
            state.code_text.contains("dur: 2bars"),
            "7.0 beats in 7/8 must serialize as dur: 2bars (not 1.75bars), got:\n{}",
            state.code_text
        );

        // Split at Bar 5 downbeat (beat 15.0 = 11.5 + 3.5)
        let lead_idx = state
            .tracks
            .iter()
            .position(|t| t.name == "lead")
            .expect("lead track after trim");
        let split_cid = state.tracks[lead_idx].clips[0].id;
        let split_res = handle_timeline_intent(
            &mut state,
            StudioIntent::SplitClip {
                track_id,
                clip_id: split_cid,
                split_at: Beat(15.0),
            },
        );
        assert!(split_res.is_ok(), "SplitClip failed: {split_res:?}");
        let collapsed_split = state
            .code_text
            .split_whitespace()
            .collect::<alloc::vec::Vec<_>>()
            .join(" ");
        assert!(
            collapsed_split.contains("lead 5 #intro") && collapsed_split.contains("from: 3.5beats"),
            "Splitting 2-bar 7/8 clip at beat 15.0 must place right half at bar 5 with from: 3.5beats, got:\n{}",
            state.code_text
        );
    }

    #[test]
    fn m41_7_slip_clip_content_materializes_code_only_clip_without_not_found() {
        let mut state = StudioState::new();
        state.code_text = alloc::string::String::from(
            "bpm: 120\nmeter: 7/8\nlead = PolySynth()\n\
             #main 2bars {\n    lead [C4 _ E4 _ G4 _ B4]\n}\n\
             song {\n    #main\n}\n",
        );
        // Deliberately clear `lead.clips` on a code-only track to verify `ensure_clip_if_code_only`
        crate::intents::sync_state_from_code_lens(&mut state);
        let lead_idx = state
            .tracks
            .iter()
            .position(|t| t.name == "lead")
            .expect("lead track synced");
        let lead_id = state.tracks[lead_idx].id;
        state.tracks[lead_idx].clips.clear();
        let res = handle_timeline_intent(
            &mut state,
            StudioIntent::SlipClipContent {
                track_id: lead_id,
                clip_id: ClipId(1),
                offset: Beat(1.5),
            },
        );
        assert!(
            res.is_ok(),
            "SlipClipContent on unmaterialized code-only track must succeed: {res:?}"
        );
        assert!(
            state.code_text.contains("from: 1.5beats"),
            "SlipClipContent must persist `from: 1.5beats` into song block, got:\n{}",
            state.code_text
        );
    }
}
