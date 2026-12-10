#[cfg(feature = "tonalang")]
mod clip_sync;

#[cfg(feature = "tonalang")]
use alloc::{string::String, vec::Vec};

#[cfg(feature = "tonalang")]
use clip_sync::{sync_tracks_clips_and_patterns_from_lens, sync_tracks_clips_subset_from_lens};
#[cfg(feature = "tonalang")]
use tona_studio_protocol::ids::{Beat, Db, DeviceId, Pan, ParamId};

use crate::state::StudioState;
#[cfg(feature = "tonalang")]
use crate::state::{
    ClipState, DeviceState, DrumPatternState, DrumStepState, EuclidConfig, MarkerState,
    SectionState, TrackState,
};

/// Minimal reversible patch captured when [`sync_state_after_song_edit_capturing_undo`] updates
/// only `song { }` (and optional appended `#section`s), avoiding `O(tracks)` state clones (`M40.8`).
#[cfg(feature = "tonalang")]
#[derive(Debug, Clone, PartialEq)]
pub struct FastSongSyncUndoPatch {
    pub prev_time_signature: (u8, u8),
    pub prev_sections: Option<alloc::vec::Vec<SectionState>>,
    pub prev_markers: alloc::vec::Vec<MarkerState>,
    pub prev_loop_region: (Beat, Beat),
    pub prev_loop_enabled: bool,
    pub prev_workspace_rev: u64,
    pub prev_last_changed_files: alloc::vec::Vec<alloc::string::String>,
    pub changed_workspace_prev:
        alloc::vec::Vec<(alloc::string::String, Option<alloc::string::String>)>,
    pub dirty_track_prev_clips: alloc::vec::Vec<(usize, alloc::vec::Vec<ClipState>)>,
    pub track_automation_lanes_delta:
        alloc::vec::Vec<(usize, alloc::vec::Vec<crate::state::AutomationLaneState>)>,
}

/// Synchronizes studio state from `state.code_text` via `tonalang::lens`.
pub fn sync_state_from_code_lens(state: &mut StudioState) {
    if state.code_text.trim().is_empty() {
        state.workspace_files.clear();
        state
            .tracks
            .retain(|t| t.name.eq_ignore_ascii_case("master"));
        state.sections.clear();
        state.markers.clear();
        if state
            .active_pattern_track
            .is_some_and(|tid| !state.tracks.iter().any(|t| t.id == tid))
        {
            state.active_pattern_track = None;
            state.active_pattern_clip = None;
        }
    } else {
        #[cfg(feature = "tonalang")]
        sync_non_empty_code_lens(state);
    }
}

#[cfg(feature = "tonalang")]
fn sync_non_empty_code_lens(state: &mut StudioState) {
    state.transport.time_signature =
        parse_header_meter_signature(&state.code_text).unwrap_or((4_u8, 4_u8));
    let mut next_ws = tonalang::lens::workspace_files_from_source(&state.code_text);
    tonalang::lens::preserve_workspace_companion_files(&state.workspace_files, &mut next_ws);
    let changed = tonalang::lens::diff_workspace_files(&state.workspace_files, &next_ws);
    if !changed.is_empty() {
        state.workspace_rev = state.workspace_rev.saturating_add(1);
    }
    state.last_changed_files = changed;
    state.workspace_files = next_ws;
    let lens = tonalang::lens::extract_document_lens_arc_with_virtual_files(
        &state.code_text,
        &state.workspace_files,
    );
    sync_state_with_document_lens(state, &lens);
}

#[cfg(feature = "tonalang")]
#[must_use]
fn find_trailing_song_block_offset(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut i = 0usize;
    let mut song_offset: Option<usize> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth -= 1,
            b'\n' => {
                let ls = i + 1;
                if depth == 0 && ls < bytes.len() {
                    let trimmed = source[ls..].trim_start_matches([' ', '\t']);
                    if trimmed
                        .strip_prefix("song")
                        .is_some_and(|r| r.trim_start().starts_with('{'))
                    {
                        song_offset = Some(ls);
                    } else if song_offset.is_some()
                        && !trimmed.is_empty()
                        && !trimmed.starts_with("//")
                        && !trimmed.starts_with('\n')
                        && !trimmed.starts_with('\r')
                    {
                        song_offset = None;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    song_offset
}

#[cfg(feature = "tonalang")]
type PartitionedTailTrackLines<'a> = (
    Vec<&'a str>,
    alloc::collections::BTreeMap<String, Vec<&'a str>>,
);

#[cfg(feature = "tonalang")]
#[must_use]
fn collect_non_track_and_by_track<'a>(tail: &'a str) -> PartitionedTailTrackLines<'a> {
    let mut global_lines = Vec::new();
    let mut by_track: alloc::collections::BTreeMap<String, Vec<&'a str>> =
        alloc::collections::BTreeMap::new();
    for line in tail.lines() {
        let t = line.trim();
        if t.is_empty() || t == "{" || t == "}" || t.starts_with("song") || t.starts_with("//") {
            continue;
        }
        let first = t.split_whitespace().next().unwrap_or("");
        if first.starts_with('#')
            || first.as_bytes().first().is_some_and(u8::is_ascii_digit)
            || matches!(first, "loop" | "marker" | "entry" | "bpm" | "meter")
            || first.contains('.')
        {
            global_lines.push(t);
        } else {
            by_track
                .entry(first.to_ascii_lowercase())
                .or_default()
                .push(t);
        }
    }
    (global_lines, by_track)
}

#[cfg(feature = "tonalang")]
#[must_use]
fn diff_song_tail_dirty_tracks(old_song: &str, new_song: &str) -> Option<Vec<String>> {
    let (old_globals, old_by_track) = collect_non_track_and_by_track(old_song);
    let (new_globals, new_by_track) = collect_non_track_and_by_track(new_song);
    if old_globals != new_globals {
        return None;
    }
    let mut dirty = Vec::new();
    for (trk, rows) in &new_by_track {
        if old_by_track.get(trk) != Some(rows) {
            dirty.push(trk.clone());
        }
    }
    for trk in old_by_track.keys() {
        if !new_by_track.contains_key(trk) && !dirty.contains(trk) {
            dirty.push(trk.clone());
        }
    }
    Some(dirty)
}

/// Fast-path state sync when only the trailing `song { }` block changed relative to `prev_code` (`M40.8`).
#[cfg(feature = "tonalang")]
pub fn sync_state_after_song_edit(
    state: &mut StudioState,
    prev_code: &str,
    refresh_workspace_files: bool,
    explicit_dirty_tracks: Option<&[String]>,
) -> bool {
    sync_state_after_song_edit_capturing_undo(
        state,
        prev_code,
        refresh_workspace_files,
        explicit_dirty_tracks,
    )
    .is_some()
}

/// Fast-path `song { }` state sync that also captures a lightweight [`FastSongSyncUndoPatch`] (`M40.8`).
#[cfg(feature = "tonalang")]
pub fn sync_state_after_song_edit_capturing_undo(
    state: &mut StudioState,
    prev_code: &str,
    refresh_workspace_files: bool,
    explicit_dirty_tracks: Option<&[String]>,
) -> Option<FastSongSyncUndoPatch> {
    let has_user_tracks = state
        .tracks
        .iter()
        .any(|t| !t.name.eq_ignore_ascii_case("master"));
    if !has_user_tracks || state.code_text.trim().is_empty() {
        return None;
    }
    let song_off = find_trailing_song_block_offset(&state.code_text)?;
    let old_song_off = find_trailing_song_block_offset(prev_code)?;
    if song_off < old_song_off
        || prev_code.as_bytes().get(..old_song_off)
            != state.code_text.as_bytes().get(..old_song_off)
    {
        return None;
    }
    let has_appended_sec = song_off > old_song_off;
    if has_appended_sec {
        let appended = &state.code_text[old_song_off..song_off];
        if !appended.trim_start().starts_with('#') || appended.contains("\nmix ") {
            return None;
        }
    }
    let prev_workspace_rev = state.workspace_rev;
    let mut prev_last_changed_files = state.last_changed_files.clone();
    let mut changed_workspace_prev = Vec::new();
    if refresh_workspace_files {
        let mut next_ws = tonalang::lens::workspace_files_from_source(&state.code_text);
        tonalang::lens::preserve_workspace_companion_files(&state.workspace_files, &mut next_ws);
        let changed = tonalang::lens::diff_workspace_files(&state.workspace_files, &next_ws);
        changed_workspace_prev.reserve(changed.len() + 1);
        for k in &changed {
            changed_workspace_prev.push((k.clone(), state.workspace_files.get(k).cloned()));
        }
        if !changed.iter().any(|k| k == "main.tona")
            && state.workspace_files.get("main.tona") != next_ws.get("main.tona")
        {
            changed_workspace_prev.push((
                String::from("main.tona"),
                state.workspace_files.get("main.tona").cloned(),
            ));
        }
        if !changed.is_empty() {
            state.workspace_rev = state.workspace_rev.saturating_add(1);
        }
        prev_last_changed_files = core::mem::replace(&mut state.last_changed_files, changed);
        state.workspace_files = next_ws;
    }
    let prev_time_signature = state.transport.time_signature;
    state.transport.time_signature =
        parse_header_meter_signature(&state.code_text).unwrap_or((4_u8, 4_u8));
    let lens = tonalang::lens::extract_document_lens_arc_with_virtual_files(
        &state.code_text,
        &state.workspace_files,
    );
    let bpb = resolve_source_bpb(&state.code_text, state.transport.time_signature);
    let next_sections = build_sections_from_lens(state, &lens.sections, bpb);
    let prev_sections = Some(core::mem::replace(&mut state.sections, next_sections));
    let prev_markers = sync_markers_from_lens(state, &lens.markers);
    let prev_loop_region = state.transport.loop_region;
    let prev_loop_enabled = state.transport.loop_enabled;
    sync_loop_state_from_lens(state, &lens, bpb);

    let inferred_dirty = if explicit_dirty_tracks.is_none() {
        diff_song_tail_dirty_tracks(&prev_code[old_song_off..], &state.code_text[song_off..])
    } else {
        None
    };
    let dirty_slice = explicit_dirty_tracks.or(inferred_dirty.as_deref());
    let dirty_track_prev_clips = sync_tracks_clips_subset_from_lens(state, &lens, dirty_slice);
    Some(FastSongSyncUndoPatch {
        prev_time_signature,
        prev_sections,
        prev_markers,
        prev_loop_region,
        prev_loop_enabled,
        prev_workspace_rev,
        prev_last_changed_files,
        changed_workspace_prev,
        dirty_track_prev_clips,
        track_automation_lanes_delta: Vec::new(),
    })
}

#[cfg(feature = "tonalang")]
fn is_return_fx_or_bus_module(module_type: &str) -> bool {
    let canonical = tonalang::audio_engine_bridge::resolve_canonical_module(module_type);
    matches!(
        canonical.as_str(),
        "Reverb" | "Delay" | "Distortion" | "Chorus" | "Flanger" | "Phaser" | "Bus" | "TrackBus"
    )
}

#[cfg(feature = "tonalang")]
fn resolve_send_slot_index(bus: &str, declared_return_buses: &[String]) -> Option<usize> {
    let lower = bus.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    match lower.as_str() {
        "send_0" | "send_a" | "reverb_send" | "space" | "reverb" => return Some(0),
        "send_1" | "send_b" | "delay_send" | "echo" | "delay" => return Some(1),
        "send_c" => return Some(2),
        "send_d" => return Some(3),
        _ => {}
    }
    if let Some(rest) = lower.strip_prefix("send_")
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return match rest.parse::<usize>() {
            Ok(idx) if idx < 64 => Some(idx),
            Ok(_) => None,
            Err(_parse_err) => None,
        };
    }
    declared_return_buses
        .iter()
        .position(|b| b.eq_ignore_ascii_case(&lower))
        .filter(|&idx| idx < 64)
}

#[cfg(feature = "tonalang")]
fn extract_drum_patterns_for_track(
    track_name: &str,
    lens: &tonalang::lens::TonaDocumentLens,
) -> Vec<DrumPatternState> {
    let mut patterns = Vec::new();
    for dp_lens in lens
        .drum_patterns
        .iter()
        .filter(|d| d.instrument_id.eq_ignore_ascii_case(track_name))
    {
        let local_idx = patterns.len() as u32;
        let mut dp_state = DrumPatternState::new(local_idx);
        for cell in &dp_lens.cells {
            let active = cell.state != tonalang::lens::DrumStepState::Off;
            let vel = if active {
                (cell.velocity * 127.0).round().clamp(1.0, 127.0) as u8
            } else {
                0
            };
            dp_state.steps.insert(
                (0, cell.step_index as u16),
                DrumStepState {
                    active,
                    velocity: vel,
                },
            );
        }
        if let (Some(hits), Some(steps)) = (dp_lens.euclidean_hits, dp_lens.euclidean_steps) {
            const DEFAULT_EUCLID_ROTATION: u16 = 0;
            dp_state.euclid_configs.insert(
                0,
                EuclidConfig {
                    hits: hits as u16,
                    steps: steps as u16,
                    rotation: dp_lens
                        .euclidean_rotation
                        .map_or(DEFAULT_EUCLID_ROTATION, |rot| rot as u16),
                },
            );
        }
        patterns.push(dp_state);
    }
    patterns
}

#[cfg(feature = "tonalang")]
fn reuse_or_default_device_id(
    prev_devices: &[DeviceState],
    slot: u32,
    device_type: &str,
    fallback_id: DeviceId,
) -> DeviceId {
    let target_canonical = tonalang::audio_engine_bridge::resolve_canonical_module(device_type);
    prev_devices
        .iter()
        .find(|d| {
            d.slot_index == slot
                && tonalang::audio_engine_bridge::resolve_canonical_module(&d.device_type)
                    == target_canonical
        })
        .map_or(fallback_id, |d| d.id)
}

#[cfg(feature = "tonalang")]
fn populate_chained_device_args(dev_state: &mut DeviceState, args_text: &str) {
    let mut p_idx = 0u16;
    for raw_arg in args_text.split(',') {
        let trimmed = raw_arg.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val_str = trimmed.split_once(':').map_or(trimmed, |(_, v)| v.trim());
        if val_str.eq_ignore_ascii_case("true") {
            dev_state.params.insert(ParamId(p_idx), 1.0);
            p_idx = p_idx.saturating_add(1);
            continue;
        }
        if val_str.eq_ignore_ascii_case("false") {
            dev_state.params.insert(ParamId(p_idx), 0.0);
            p_idx = p_idx.saturating_add(1);
            continue;
        }
        if val_str.starts_with('#') || val_str.starts_with('"') {
            continue;
        }
        let num_prefix = val_str
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.')
            .trim();
        if num_prefix.is_empty()
            || !num_prefix
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_digit() || *b == b'-' || *b == b'+')
        {
            continue;
        }
        if let Some(val) = parse_finite_f32(num_prefix) {
            dev_state.params.insert(ParamId(p_idx), val);
            p_idx = p_idx.saturating_add(1);
        }
    }
}

#[cfg(feature = "tonalang")]
fn parse_finite_f32(num_prefix: &str) -> Option<f32> {
    match num_prefix.parse::<f32>() {
        Ok(val) if val.is_finite() => Some(val),
        Ok(_non_finite) => None,
        Err(_parse_err) => None,
    }
}

#[cfg(feature = "tonalang")]
fn parse_header_meter_signature(source: &str) -> Option<(u8, u8)> {
    let mut found = None;
    for raw_line in source.lines() {
        let trimmed = raw_line.split("//").next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        for prefix in [
            "meter:",
            "meter =",
            "meter ",
            "time_signature:",
            "time_sig:",
        ] {
            let Some(rest) = trimmed.strip_prefix(prefix) else {
                continue;
            };
            let clean = rest.trim_start_matches([':', '=', ' ']);
            let mut parts = clean.split(['/', ',', ' ']).filter(|s| !s.is_empty());
            if let (Some(n_raw), Some(d_raw)) = (parts.next(), parts.next()) {
                let d_digits: String = d_raw
                    .trim()
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                if let (Ok(n), Ok(d)) = (n_raw.trim().parse::<u8>(), d_digits.parse::<u8>())
                    && n > 0
                    && d > 0
                {
                    found = Some((n, d));
                }
            }
        }
    }
    found
}

#[cfg(feature = "tonalang")]
fn resolve_source_bpb(source: &str, fallback_time_sig: (u8, u8)) -> f64 {
    let from_src = tonalang::lens::workspace::extract_source_beats_per_bar(source);
    if from_src.is_finite() && from_src > 0.0 {
        return from_src.clamp(0.25, 32.0);
    }
    if fallback_time_sig.0 > 0 && fallback_time_sig.1 > 0 {
        (f64::from(fallback_time_sig.0) * (4.0 / f64::from(fallback_time_sig.1))).clamp(0.25, 32.0)
    } else {
        4.0
    }
}

#[cfg(feature = "tonalang")]
fn sync_loop_state_from_lens(
    state: &mut StudioState,
    lens: &tonalang::lens::TonaDocumentLens,
    bpb: f64,
) {
    if let Some((start_beat, end_beat)) = lens.loop_region_beats
        && end_beat > start_beat
    {
        state.transport.loop_region = (Beat(start_beat.max(0.0)), Beat(end_beat));
        state.transport.loop_enabled = lens.loop_enabled;
    } else {
        state.transport.loop_region = (Beat(0.0), Beat(4.0 * bpb));
        state.transport.loop_enabled = false;
    }
}

#[cfg(feature = "tonalang")]
fn build_sections_from_lens(
    state: &mut StudioState,
    lens_sections: &[tonalang::lens::SectionLens],
    bpb: f64,
) -> Vec<SectionState> {
    let mut next_sections = Vec::with_capacity(lens_sections.len());
    for sec in lens_sections {
        let bars = (sec.duration_beats / bpb).max(0.25);
        if let Some(existing) = state
            .sections
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(&sec.name))
        {
            let mut updated = existing.clone();
            updated.name.clone_from(&sec.name);
            updated.length_bars = bars;
            next_sections.push(updated);
        } else {
            let sid = state.next_section_id();
            next_sections.push(SectionState::new(sid, sec.name.clone(), bars));
        }
    }
    next_sections
}

#[cfg(feature = "tonalang")]
fn sync_markers_from_lens(
    state: &mut StudioState,
    lens_markers: &[(f64, String)],
) -> Vec<MarkerState> {
    let prev_markers = core::mem::take(&mut state.markers);
    let mut claimed = alloc::vec![false; prev_markers.len()];
    let mut next_markers = Vec::with_capacity(lens_markers.len());
    for (beat, label) in lens_markers {
        let pos = Beat(beat.max(0.0));
        let preserved = prev_markers
            .iter()
            .enumerate()
            .find(|(idx, m)| {
                !claimed[*idx] && m.label == *label && (m.position.0 - pos.0).abs() < 1e-4
            })
            .or_else(|| {
                prev_markers
                    .iter()
                    .enumerate()
                    .find(|(idx, m)| !claimed[*idx] && m.label == *label)
            })
            .or_else(|| {
                prev_markers
                    .iter()
                    .enumerate()
                    .find(|(idx, m)| !claimed[*idx] && (m.position.0 - pos.0).abs() < 1e-4)
            });
        if let Some((idx, existing)) = preserved {
            claimed[idx] = true;
            let mut updated = existing.clone();
            updated.position = pos;
            updated.label.clone_from(label);
            next_markers.push(updated);
        } else {
            let mid = state.next_marker_id();
            next_markers.push(MarkerState::new(mid, pos, label.clone()));
        }
    }
    state.markers = next_markers;
    prev_markers
}

/// Synchronizes studio state from a pre-extracted [`tonalang::lens::TonaDocumentLens`].
#[cfg(feature = "tonalang")]
pub fn sync_state_with_document_lens(
    state: &mut StudioState,
    lens: &tonalang::lens::TonaDocumentLens,
) {
    for v in &lens.in_code_values {
        if v.owner_id == "global"
            && (v.param_name.eq_ignore_ascii_case("bpm")
                || v.param_name.eq_ignore_ascii_case("tempo"))
            && let Some(bpm) = v.numeric_value
            && (1.0..=999.0).contains(&bpm)
        {
            state.transport.bpm = bpm;
        }
    }
    if let Some((num, den)) = parse_header_meter_signature(&state.code_text) {
        state.transport.time_signature = (num, den);
    }
    let bpb = resolve_source_bpb(&state.code_text, state.transport.time_signature);
    sync_loop_state_from_lens(state, lens, bpb);

    let mut active_tracks: Vec<(String, String)> = Vec::new();
    for inst in &lens.instruments {
        if !inst.instrument_id.eq_ignore_ascii_case("master")
            && !inst.instrument_id.eq_ignore_ascii_case("harmony")
            && !inst.module_type.eq_ignore_ascii_case("VideoOut")
            && !active_tracks
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(&inst.instrument_id))
        {
            active_tracks.push((inst.instrument_id.clone(), inst.module_type.clone()));
        }
    }
    for dp in &lens.drum_patterns {
        if !dp.instrument_id.eq_ignore_ascii_case("master")
            && !dp.instrument_id.eq_ignore_ascii_case("harmony")
            && !active_tracks
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(&dp.instrument_id))
        {
            active_tracks.push((dp.instrument_id.clone(), String::from("DrumMachine")));
        }
    }
    for ms in &lens.melodic_sequences {
        if !ms.instrument_id.eq_ignore_ascii_case("master")
            && !ms.instrument_id.eq_ignore_ascii_case("harmony")
            && !active_tracks
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(&ms.instrument_id))
        {
            active_tracks.push((ms.instrument_id.clone(), String::from("PolySynth")));
        }
    }

    let is_structured = !active_tracks.is_empty()
        || !lens.sections.is_empty()
        || !lens.mix_rows.is_empty()
        || (!lens.in_code_values.is_empty()
            && super::mixer::has_parseable_script(&state.code_text));

    if is_structured {
        let mut next_tracks: Vec<TrackState> = Vec::with_capacity(1 + active_tracks.len());
        if let Some(master) = state
            .tracks
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case("master"))
            .cloned()
        {
            next_tracks.push(master);
        }
        for (name, mod_type) in &active_tracks {
            if let Some(mut existing) = state
                .tracks
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(name))
                .cloned()
            {
                existing.name.clone_from(name);
                if !mod_type.is_empty() {
                    existing.track_type.clone_from(mod_type);
                }
                next_tracks.push(existing);
            } else {
                let tid = state.next_track_id();
                next_tracks.push(TrackState::new(tid, name.clone(), mod_type.clone()));
            }
        }
        state.tracks = next_tracks;
        if state
            .active_pattern_track
            .is_some_and(|tid| !state.tracks.iter().any(|t| t.id == tid))
        {
            state.active_pattern_track = None;
            state.active_pattern_clip = None;
        }
    }

    let declared_return_buses: Vec<String> = lens
        .instruments
        .iter()
        .filter(|i| is_return_fx_or_bus_module(&i.module_type))
        .map(|i| i.instrument_id.clone())
        .collect();

    if is_structured && !lens.mix_rows.is_empty() {
        for track in &mut state.tracks {
            if !track.name.eq_ignore_ascii_case("master")
                && !lens
                    .mix_rows
                    .iter()
                    .any(|r| r.target.eq_ignore_ascii_case(&track.name))
            {
                track.muted = false;
                track.sends.clear();
            }
        }
    }

    for row in &lens.mix_rows {
        if let Some(track) = state
            .tracks
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(&row.target))
        {
            track.muted = false;
            track.sends.clear();
            if let Some(gain) = row.gain_db {
                track.volume = Db(gain as f32);
            }
            for prop in &row.props {
                match prop {
                    tonalang::ast::MixProp::Pan { value, .. } => {
                        track.pan = Pan((*value as f32).clamp(-1.0, 1.0));
                    }
                    tonalang::ast::MixProp::Mute { .. } => {
                        track.muted = true;
                    }
                    tonalang::ast::MixProp::Color { tag, .. } => {
                        track.color_hex.clone_from(tag);
                    }
                    tonalang::ast::MixProp::Send(send) => {
                        if let Some(slot_idx) =
                            resolve_send_slot_index(&send.bus, &declared_return_buses)
                        {
                            if track.sends.len() <= slot_idx {
                                track.sends.resize(slot_idx + 1, Db(0.0));
                            }
                            track.sends[slot_idx] = Db(send.gain_db as f32);
                        }
                    }
                }
            }
        }
    }

    if is_structured {
        state.sections = build_sections_from_lens(state, &lens.sections, bpb);
    }
    if is_structured || !lens.markers.is_empty() {
        let prev_markers = sync_markers_from_lens(state, &lens.markers);
        debug_assert_eq!(state.markers.len(), lens.markers.len());
        let _prev_count = prev_markers.len();
    }

    sync_tracks_devices_from_lens(state, lens, is_structured);
    sync_tracks_clips_and_patterns_from_lens(state, lens, is_structured);
}

#[cfg(feature = "tonalang")]
fn sync_tracks_devices_from_lens(
    state: &mut StudioState,
    lens: &tonalang::lens::TonaDocumentLens,
    is_structured: bool,
) {
    for (inst_idx, inst) in lens.instruments.iter().enumerate() {
        let Some(track_idx) = state
            .tracks
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(&inst.instrument_id))
        else {
            continue;
        };
        let prev_devices = state.tracks[track_idx].devices.clone();
        let chain_opt = lens
            .device_chains
            .iter()
            .find(|c| c.track_name.eq_ignore_ascii_case(&inst.instrument_id));

        let base_id = (inst_idx as u32).saturating_add(1).saturating_mul(100);
        let src_name = if inst.module_type.is_empty() {
            inst.instrument_id.clone()
        } else {
            inst.module_type.clone()
        };
        let src_dev_id =
            reuse_or_default_device_id(&prev_devices, 0, &src_name, DeviceId(base_id + 1));
        let mut src_dev = DeviceState::new(src_dev_id, src_name, 0);
        if let Some(prev) = prev_devices.iter().find(|d| d.id == src_dev_id) {
            src_dev.bypassed = prev.bypassed;
            src_dev.default_params.clone_from(&prev.default_params);
        }
        if let Some(chain) = chain_opt
            && !chain.base_constructor.trim().is_empty()
        {
            src_dev.bypassed =
                tonalang::lens::devices::is_base_constructor_bypassed(&chain.base_constructor);
        }

        let base_end_byte = chain_opt.map_or(inst.declaration_span.end_byte, |c| {
            if c.base_span.end_byte > c.base_span.start_byte {
                c.base_span.end_byte
            } else {
                inst.declaration_span.end_byte
            }
        });
        let mut p_idx = 1u16;
        for v in &lens.in_code_values {
            let in_decl_span = base_end_byte <= inst.declaration_span.start_byte
                || (v.span.start_byte >= inst.declaration_span.start_byte
                    && v.span.end_byte <= base_end_byte);
            if in_decl_span
                && v.owner_id.eq_ignore_ascii_case(&inst.instrument_id)
                && !v.param_name.eq_ignore_ascii_case("db")
                && !v.param_name.eq_ignore_ascii_case("pan")
                && !v.param_name.eq_ignore_ascii_case("bpm")
                && let Some(num) = v.numeric_value
            {
                if p_idx == 1 {
                    src_dev.params.insert(ParamId(0), num as f32);
                }
                src_dev.params.insert(ParamId(p_idx), num as f32);
                p_idx = p_idx.saturating_add(1);
            }
        }

        let mut synced_devices = Vec::new();
        synced_devices.push(src_dev);

        if let Some(chain) = chain_opt
            && !chain.devices.is_empty()
        {
            for dev_lens in &chain.devices {
                let slot = synced_devices.len() as u32;
                let did = reuse_or_default_device_id(
                    &prev_devices,
                    slot,
                    &dev_lens.method_name,
                    DeviceId(base_id + 1 + slot),
                );
                let mut dev_state = DeviceState::new(did, dev_lens.method_name.clone(), slot);
                dev_state.bypassed = dev_lens.is_bypassed;
                if let Some(prev) = prev_devices.iter().find(|d| d.id == did) {
                    dev_state.default_params.clone_from(&prev.default_params);
                }
                populate_chained_device_args(&mut dev_state, &dev_lens.args_text);
                synced_devices.push(dev_state);
            }
            for fx in &inst.effects {
                if fx.hop_span.start_byte >= chain.declaration_span.end_byte {
                    let slot = synced_devices.len() as u32;
                    synced_devices.push(build_routed_fx_device(
                        &prev_devices,
                        base_id,
                        slot,
                        &fx.module_type,
                        &fx.effect_id,
                    ));
                }
            }
        } else {
            for fx in &inst.effects {
                let slot = synced_devices.len() as u32;
                synced_devices.push(build_routed_fx_device(
                    &prev_devices,
                    base_id,
                    slot,
                    &fx.module_type,
                    &fx.effect_id,
                ));
            }
        }
        state.tracks[track_idx].devices = synced_devices;
    }

    if is_structured {
        for (idx, track) in state.tracks.iter_mut().enumerate() {
            if track.name.eq_ignore_ascii_case("master") {
                continue;
            }
            let declared = lens
                .instruments
                .iter()
                .any(|i| i.instrument_id.eq_ignore_ascii_case(&track.name));
            if !declared && track.devices.is_empty() {
                let base_id = (idx as u32).saturating_add(1).saturating_mul(100);
                let dev_type = if track.track_type.is_empty() {
                    track.name.clone()
                } else {
                    track.track_type.clone()
                };
                track
                    .devices
                    .push(DeviceState::new(DeviceId(base_id + 1), dev_type, 0));
            }
        }
    }
}

#[cfg(feature = "tonalang")]
fn build_routed_fx_device(
    prev_devices: &[DeviceState],
    base_id: u32,
    slot: u32,
    module_type: &str,
    effect_id: &str,
) -> DeviceState {
    let fx_name = if module_type.is_empty() {
        String::from(effect_id)
    } else {
        String::from(module_type)
    };
    let did =
        reuse_or_default_device_id(prev_devices, slot, &fx_name, DeviceId(base_id + 1 + slot));
    let mut fx_dev = DeviceState::new(did, fx_name, slot);
    if let Some(prev) = prev_devices.iter().find(|d| d.id == did) {
        fx_dev.bypassed = prev.bypassed;
        fx_dev.params.clone_from(&prev.params);
        fx_dev.default_params.clone_from(&prev.default_params);
    }
    fx_dev
}

#[cfg(all(test, feature = "tonalang"))]
mod tests {
    use tona_studio_protocol::intent::StudioIntent;

    use super::*;
    use crate::intents::reduce_intent;

    #[test]
    fn toggle_device_bypass_survives_document_lens_sync_for_generator_and_fx() {
        let mut state = StudioState::new();
        state.code_text = String::from(
            r#"bpm: 126
verb = Reverb(room: 0.7)
pad = PolySynth(waveform: #triangle)
pad > verb > out
lead = PolySynth(waveform: #saw, cutoff: 1200hz).chorus(rate: 0.8hz, depth: 0.35)
lead > verb > out
#main 2bars {
lead [C4 Eb4 G4 Bb4]
}
"#,
        );
        sync_state_from_code_lens(&mut state);

        let lead_idx = state
            .tracks
            .iter()
            .position(|t| t.name == "lead")
            .expect("lead track synced");
        let lead_id = state.tracks[lead_idx].id;
        assert_eq!(state.tracks[lead_idx].devices.len(), 3);
        let gen_id = state.tracks[lead_idx].devices[0].id;
        let chained_fx_id = state.tracks[lead_idx].devices[1].id;
        let routed_fx_id = state.tracks[lead_idx].devices[2].id;

        let pad_idx = state
            .tracks
            .iter()
            .position(|t| t.name == "pad")
            .expect("pad track synced");
        let pad_id = state.tracks[pad_idx].id;
        assert_eq!(state.tracks[pad_idx].devices.len(), 2);
        let pad_routed_fx_id = state.tracks[pad_idx].devices[1].id;

        reduce_intent(
            &mut state,
            StudioIntent::ToggleDeviceBypass {
                track_id: lead_id,
                device_id: gen_id,
            },
        )
        .expect("toggle generator bypass");
        reduce_intent(
            &mut state,
            StudioIntent::ToggleDeviceBypass {
                track_id: lead_id,
                device_id: chained_fx_id,
            },
        )
        .expect("toggle chained fx bypass");
        reduce_intent(
            &mut state,
            StudioIntent::ToggleDeviceBypass {
                track_id: lead_id,
                device_id: routed_fx_id,
            },
        )
        .expect("toggle routed fx bypass after chain");
        reduce_intent(
            &mut state,
            StudioIntent::ToggleDeviceBypass {
                track_id: pad_id,
                device_id: pad_routed_fx_id,
            },
        )
        .expect("toggle routed fx bypass without chain");

        let lens = tonalang::lens::extract_document_lens_arc(&state.code_text);
        sync_state_with_document_lens(&mut state, &lens);

        let lead = state
            .tracks
            .iter()
            .find(|t| t.id == lead_id)
            .expect("lead track retained");
        assert!(
            lead.devices
                .iter()
                .find(|d| d.id == gen_id)
                .expect("slot-0 generator")
                .bypassed,
            "slot-0 generator bypass must survive sync_state_with_document_lens"
        );
        assert!(
            lead.devices
                .iter()
                .find(|d| d.id == chained_fx_id)
                .expect("chained fx")
                .bypassed,
            "chained fx bypass must survive sync_state_with_document_lens"
        );
        assert!(
            lead.devices
                .iter()
                .find(|d| d.id == routed_fx_id)
                .expect("routed fx after chain")
                .bypassed,
            "routed fx (chained track) bypass must survive sync_state_with_document_lens"
        );

        let pad = state
            .tracks
            .iter()
            .find(|t| t.id == pad_id)
            .expect("pad track retained");
        assert!(
            pad.devices
                .iter()
                .find(|d| d.id == pad_routed_fx_id)
                .expect("routed fx without chain")
                .bypassed,
            "routed fx (unchained track) bypass must survive sync_state_with_document_lens"
        );
    }
}
