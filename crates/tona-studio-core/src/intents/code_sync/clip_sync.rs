#[cfg(feature = "tonalang")]
use alloc::{string::String, vec::Vec};

#[cfg(feature = "tonalang")]
use tona_studio_protocol::ids::{Beat, ClipId, Db, NoteId};

#[cfg(feature = "tonalang")]
use super::extract_drum_patterns_for_track;
#[cfg(feature = "tonalang")]
use crate::state::{ClipState, NoteState, StudioState};

#[cfg(feature = "tonalang")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipUndoCapture {
    Skip,
    RecordDirtyPrev,
}

#[cfg(feature = "tonalang")]
pub(super) fn sync_tracks_clips_and_patterns_from_lens(
    state: &mut StudioState,
    lens: &tonalang::lens::TonaDocumentLens,
    is_structured: bool,
) {
    if is_structured {
        for track in &mut state.tracks {
            if !track.name.eq_ignore_ascii_case("master") {
                track.drum_patterns = extract_drum_patterns_for_track(&track.name, lens);
            }
        }
    }
    let unused_prev = sync_tracks_clips_subset_inner(state, lens, None, ClipUndoCapture::Skip);
    debug_assert_eq!(unused_prev.len(), 0);
}

#[cfg(feature = "tonalang")]
pub(super) fn sync_tracks_clips_subset_from_lens(
    state: &mut StudioState,
    lens: &tonalang::lens::TonaDocumentLens,
    dirty_tracks_opt: Option<&[String]>,
) -> Vec<(usize, Vec<ClipState>)> {
    sync_tracks_clips_subset_inner(
        state,
        lens,
        dirty_tracks_opt,
        ClipUndoCapture::RecordDirtyPrev,
    )
}

#[cfg(feature = "tonalang")]
fn sync_tracks_clips_subset_inner(
    state: &mut StudioState,
    lens: &tonalang::lens::TonaDocumentLens,
    dirty_tracks_opt: Option<&[String]>,
    undo_capture: ClipUndoCapture,
) -> Vec<(usize, Vec<ClipState>)> {
    if state.code_text.trim().is_empty() {
        return Vec::new();
    }
    let is_structured = !lens.instruments.is_empty() || !lens.sections.is_empty();
    let matches_dirty = |name: &str| -> bool {
        match dirty_tracks_opt {
            None => true,
            Some(dirty) => dirty.iter().any(|d| d.eq_ignore_ascii_case(name)),
        }
    };
    let track_names: Vec<String> = state
        .tracks
        .iter()
        .filter(|t| !t.name.eq_ignore_ascii_case("master") && matches_dirty(&t.name))
        .map(|t| t.name.clone())
        .collect();
    if track_names.is_empty() {
        return Vec::new();
    }
    let code_snapshot = state.code_text.clone();
    let compiled_arc = tonalang::lens::compile_cached_arc_with_virtual_files(
        &code_snapshot,
        &state.workspace_files,
    );
    let fallback_ast;
    let maybe_song_block = if let Some(ref prog) = compiled_arc.ast {
        prog.body.iter().find_map(|s| match s {
            tonalang::types::ast::Statement::Song(sb) => Some(sb),
            _ => None,
        })
    } else if code_snapshot.contains("song") || code_snapshot.contains("arrangement") {
        fallback_ast = tonalang::parser::parse_script_lenient(&code_snapshot);
        fallback_ast.body.iter().find_map(|s| match s {
            tonalang::types::ast::Statement::Song(sb) => Some(sb),
            _ => None,
        })
    } else {
        None
    };

    let mut batched_derived: alloc::collections::BTreeMap<
        String,
        Vec<tonalang::studio_preferences::StudioArrangementClipState>,
    > = tonalang::ffi_clip_derivation::extract_all_tracks_clips_from_source_with_samples(
        &track_names,
        &code_snapshot,
        lens,
        None,
        maybe_song_block,
        |_| None,
    )
    .into_iter()
    .collect();

    let mut default_track_notes: alloc::collections::BTreeMap<String, Vec<NoteState>> =
        alloc::collections::BTreeMap::new();
    let mut section_track_notes: alloc::collections::BTreeMap<(String, String), Vec<NoteState>> =
        alloc::collections::BTreeMap::new();
    for seq in &lens.melodic_sequences {
        if !matches_dirty(&seq.instrument_id) {
            continue;
        }
        let step_beats = if seq.step_duration_beats > 0.0 {
            seq.step_duration_beats
        } else {
            0.25
        };
        let mut notes = Vec::new();
        for (step_idx, step) in seq.steps.iter().enumerate() {
            if step.is_rest || step.is_tie || step.pitches.is_empty() {
                continue;
            }
            let start = Beat(step_idx as f64 * step_beats);
            let dur = Beat((f64::from(step.duration_steps) * step_beats).max(0.05));
            let vel = (step.velocity * 127.0).round().clamp(1.0, 127.0) as u8;
            for pitch_entry in &step.pitches {
                let nid = NoteId((notes.len() as u32) + 1);
                notes.push(NoteState::new(nid, pitch_entry.midi, start, dur, vel));
            }
        }
        let inst_low = seq.instrument_id.to_ascii_lowercase();
        let sec_low = seq
            .section_name
            .trim_start_matches('#')
            .to_ascii_lowercase();
        default_track_notes
            .entry(inst_low.clone())
            .or_insert_with(|| notes.clone());
        section_track_notes
            .entry((inst_low, sec_low))
            .or_insert(notes);
    }

    let mut dirty_prev = if undo_capture == ClipUndoCapture::RecordDirtyPrev {
        Vec::with_capacity(track_names.len())
    } else {
        Vec::new()
    };
    for (trk_idx, track) in state.tracks.iter_mut().enumerate() {
        if track.name.eq_ignore_ascii_case("master") || !matches_dirty(&track.name) {
            continue;
        }
        let Some(derived) = batched_derived.remove(&track.name) else {
            if is_structured && !track.clips.is_empty() {
                let prev = core::mem::take(&mut track.clips);
                if undo_capture == ClipUndoCapture::RecordDirtyPrev {
                    dirty_prev.push((trk_idx, prev));
                }
            }
            continue;
        };
        if is_structured || !derived.is_empty() {
            let tid = track.id;
            let tname = track.name.clone();
            let prev_clips = core::mem::take(&mut track.clips);
            let mut claimed_prev = alloc::vec![false; prev_clips.len()];
            let mut used_ids: alloc::vec::Vec<u32> = alloc::vec::Vec::with_capacity(derived.len());
            track.clips = derived
                .into_iter()
                .map(|c| {
                    let start_beat = Beat(((c.start_bar - 1.0) * 4.0).max(0.0));
                    let dur_beat = Beat((c.length_bars * 4.0).max(0.25));
                    let preserved_cid = prev_clips
                        .iter()
                        .enumerate()
                        .find(|(idx, prev)| {
                            !claimed_prev[*idx]
                                && (prev.source_clip_id == c.clip_id
                                    || (prev.name == c.label
                                        && (prev.start.0 - start_beat.0).abs() < 1e-4
                                        && (prev.duration.0 - dur_beat.0).abs() < 1e-4))
                        })
                        .map(|(idx, prev)| {
                            claimed_prev[idx] = true;
                            prev.id
                        });
                    let mut cid = preserved_cid
                        .unwrap_or_else(|| crate::state::deterministic_clip_id(&tname, &c.clip_id));
                    while used_ids.contains(&cid.0) {
                        cid = ClipId(cid.0.saturating_add(1));
                    }
                    used_ids.push(cid.0);
                    let mut cs = ClipState::new(cid, tid, &c.label, start_beat, dur_beat);
                    cs.source_clip_id = c.clip_id;
                    cs.slip_offset = Beat(c.slip_offset_beats);
                    cs.gain = Db(c.gain_db as f32);
                    cs.fade_in = Beat(c.fade_in_beats);
                    cs.fade_out = Beat(c.fade_out_beats);
                    cs.muted = c.muted;
                    cs.color_hex = c.color_hex;
                    let t_low = tname.to_ascii_lowercase();
                    let clip_sec = c
                        .label
                        .strip_prefix('#')
                        .and_then(|rest| rest.split_whitespace().next())
                        .map(|s| s.trim_end_matches('·').trim().to_ascii_lowercase());
                    let resolved_notes = if let Some(sec) = clip_sec {
                        section_track_notes
                            .get(&(t_low.clone(), sec))
                            .or_else(|| {
                                section_track_notes.get(&(t_low.clone(), String::from("global")))
                            })
                            .or_else(|| section_track_notes.get(&(t_low.clone(), String::new())))
                            .cloned()
                    } else {
                        default_track_notes.get(&t_low).cloned()
                    };
                    if let Some(n) = resolved_notes {
                        cs.notes = n;
                    }
                    cs
                })
                .collect();
            if undo_capture == ClipUndoCapture::RecordDirtyPrev {
                dirty_prev.push((trk_idx, prev_clips));
            }
        }
    }
    dirty_prev
}
