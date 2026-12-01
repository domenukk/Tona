//! Independent per-track Live Session Clip Launcher and performance commit utilities (`M39.7`).
//!
//! Supports bar/beat launch quantization, distinct executed follow actions
//! (`Next`/`Repeat`/`Random`/`First`/`Section`/`Stop`/`Back`), Return-to-Arrangement,
//! Session-to-Arrangement recording, and live-beat Punch-In FX baking.

mod master_punch_in;
mod rt_dispatch;
mod script_commit;
mod types;

use alloc::{string::String, vec, vec::Vec};

use fast_rands::RomuDuoJrRand;
pub use master_punch_in::{MasterPunchInFxProcessor, PUNCH_IN_FX_COUNT};
pub use script_commit::{
    bake_punch_in_to_source, commit_session_spans_to_source,
    extract_cell_follow_actions_from_source, format_song_bar_pos, format_song_duration_token,
    upsert_cell_follow_action_in_source, upsert_distinct_follow_action_in_source,
    upsert_distinct_follow_action_with_repeats_in_source,
};
pub use types::{
    CellFollowActionSpec, LaunchQuantization, PendingTrackTransition, PreResolvedClipEventKind,
    RtFollowAction, SessionClipEvent, SessionLauncherStatusDto, SessionRecordingSpan,
    SessionSectionDef, SessionTrackSlot, SessionTrackSlotState, SessionTrackStatusDto,
};
use types::{ClipActivationParams, OpenRecordedSpan, RtRecordedSpan};

use super::AudioRuntime;
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    evaluator::live::{DEFAULT_LIVE_FOLLOW_RNG_SEED, FollowAction},
    runtime::mpe_allocator::MPE_DEFAULT_BEND_RANGE_SEMITONES,
    theory::parse_note,
    types::constants::{
        EVENT_NOTE_OFF, EVENT_NOTE_ON, MODULE_DRUM_MACHINE, MODULE_SAMPLER, PARAM_BEND,
        PARAM_SAMPLE_OFFSET, PARAM_VELOCITY,
    },
};

pub(super) const BEAT_EPSILON: f64 = 1.0e-6;
pub(super) const MIN_LOOP_BEATS: f64 = 0.25;
pub(super) const MIN_BPM: f64 = 20.0;
pub(super) const MIDI_CHANNEL_COUNT: u8 = 16;
pub(super) const MIDI_CC_ALL_SOUND_OFF: u8 = 120;
pub(super) const MIDI_CC_ALL_NOTES_OFF: u8 = 123;
pub(super) const MAX_CHORD_NOTES: usize = 8;
pub(super) const SECONDS_PER_MINUTE: f64 = 60.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const UNITY_RATE_EPS: f64 = 1.0e-4;
const MAX_RECORDED_SPANS: usize = 256;

#[must_use]
fn parse_ascii_usize(raw: &str) -> Option<usize> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc = 0usize;
    for b in raw.bytes() {
        acc = acc.checked_mul(10)?.checked_add(usize::from(b - b'0'))?;
    }
    Some(acc)
}

/// Zero-allocation real-time per-track Live Session clip & scene launcher shared between
/// [`AudioRuntime`] and `WasmAudioRuntime` (`M39.7`).
#[derive(Debug, Clone)]
pub struct LiveSessionLauncher {
    pub sections: Vec<SessionSectionDef>,
    pub tracks: Vec<SessionTrackSlot>,
    pub quantization: LaunchQuantization,
    pub beats_per_bar: f64,
    pub(super) rng: RomuDuoJrRand,
    recording_armed: bool,
    open_spans: Vec<OpenRecordedSpan>,
    rt_recorded_spans: Vec<RtRecordedSpan>,
}

impl Default for LiveSessionLauncher {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveSessionLauncher {
    /// Creates an empty [`LiveSessionLauncher`] with default 1-bar launch quantization.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sections: Vec::new(),
            tracks: Vec::new(),
            quantization: LaunchQuantization::Bar1,
            beats_per_bar: 4.0,
            rng: RomuDuoJrRand::with_seed(DEFAULT_LIVE_FOLLOW_RNG_SEED | 1),
            recording_armed: false,
            open_spans: Vec::with_capacity(32),
            rt_recorded_spans: Vec::with_capacity(MAX_RECORDED_SPANS),
        }
    }

    /// Builds a [`LiveSessionLauncher`] pre-indexed from the compiled graph in `runtime`.
    #[must_use]
    pub fn from_runtime(runtime: &AudioRuntime) -> Self {
        let mut launcher = Self::new();
        launcher.rebuild_from_runtime(runtime);
        launcher
    }

    /// Sets the deterministic RNG seed used for [`RtFollowAction::Random`].
    pub fn set_rng_seed(&mut self, seed: u64) {
        self.rng = RomuDuoJrRand::with_seed(seed | 1);
    }

    /// Updates launch quantization from a [`LaunchQuantization`] variant (0 RT allocations).
    pub const fn set_launch_quantization(&mut self, quantization: LaunchQuantization) {
        self.quantization = quantization;
    }

    /// Updates launch quantization from an explicit beat interval (0 RT allocations).
    pub fn set_quantize_beats(&mut self, beats: f64) {
        self.quantization = LaunchQuantization::from_beats(beats, self.beats_per_bar);
    }

    /// Returns the active launch quantization interval in beats.
    #[must_use]
    pub fn quantize_beats(&self) -> f64 {
        self.quantization.beats_for_meter(self.beats_per_bar)
    }

    /// Rebuilds all pre-resolved section and per-track clip event banks off the RT thread.
    pub fn rebuild_from_runtime(&mut self, runtime: &AudioRuntime) {
        self.sections.clear();
        self.tracks.clear();
        self.open_spans.clear();
        self.rt_recorded_spans.clear();
        if self.rt_recorded_spans.capacity() < MAX_RECORDED_SPANS {
            self.rt_recorded_spans
                .reserve(MAX_RECORDED_SPANS - self.rt_recorded_spans.capacity());
        }
        self.beats_per_bar = if runtime.beats_per_bar > 0.0 {
            runtime.beats_per_bar
        } else {
            4.0
        };
        let Some(ref graph) = runtime.current_graph else {
            return;
        };

        let mut raw_sections: Vec<(String, f64, f64)> = graph
            .sections
            .iter()
            .filter(|(name, _)| !name.starts_with("__"))
            .map(|(name, &(start, dur))| (name.clone(), start, dur.max(MIN_LOOP_BEATS)))
            .collect();
        raw_sections.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

        for (index, (name, start_beat, duration_beats)) in raw_sections.into_iter().enumerate() {
            self.sections.push(SessionSectionDef {
                index,
                name,
                start_beat,
                duration_beats,
                follow_action: RtFollowAction::Repeat,
                follow_repeats: 1,
            });
        }

        if let Some(live_block) = graph.live_block() {
            if live_block.launch_quantization.is_some() {
                let q_beats = live_block.launch_quantization_beats(self.beats_per_bar);
                self.quantization = LaunchQuantization::from_beats(q_beats, self.beats_per_bar);
            }
            let section_count = self.sections.len();
            for sec_idx in 0..section_count {
                if let Some(row) = live_block.find_row(&self.sections[sec_idx].name) {
                    let action = FollowAction::from_target(&row.then);
                    let rt_action = RtFollowAction::resolve(&action, &self.sections);
                    self.sections[sec_idx].follow_action = rt_action;
                    self.sections[sec_idx].follow_repeats = row.repeats.max(1);
                }
            }
        }

        let mut track_names: Vec<String> = Vec::new();
        for ev in &runtime.sorted_events {
            if !ev.target_id.is_empty()
                && runtime.name_to_node_id.contains_key(&ev.target_id)
                && !track_names
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&ev.target_id))
            {
                track_names.push(ev.target_id.clone());
            }
        }
        for (name, cfg) in &graph.nodes {
            if runtime.name_to_node_id.contains_key(name)
                && !name.contains("_fx_")
                && !name.starts_with("__")
                && !name.eq_ignore_ascii_case("master")
                && !name.eq_ignore_ascii_case("out")
                && !track_names.iter().any(|n| n.eq_ignore_ascii_case(name))
            {
                let canon = resolve_canonical_module(&cfg.module_type);
                if matches!(
                    canon.as_str(),
                    "PolySynth" | "DrumMachine" | "DrumSynth" | "Sampler" | "FmSynth" | "MonoSynth"
                ) {
                    track_names.push(name.clone());
                }
            }
        }
        track_names.sort();

        for track_name in track_names {
            let Some(&node_id) = runtime.name_to_node_id.get(&track_name) else {
                continue;
            };
            let canonical = graph
                .nodes
                .get(&track_name)
                .map_or_else(String::new, |n| resolve_canonical_module(&n.module_type));
            let is_sampler = canonical == MODULE_SAMPLER;
            let is_drum = canonical == MODULE_DRUM_MACHINE;

            let mut arrangement_events: Vec<SessionClipEvent> = Vec::new();
            for ev in &runtime.sorted_events {
                if !ev.target_id.eq_ignore_ascii_case(&track_name) {
                    continue;
                }
                if let Some(kind) = Self::pre_resolve_event(runtime, &track_name, ev) {
                    arrangement_events.push(SessionClipEvent {
                        local_beat: ev.time_in_beats,
                        kind,
                    });
                }
            }

            let mut section_clips: Vec<Vec<SessionClipEvent>> =
                Vec::with_capacity(self.sections.len());
            for sec in &self.sections {
                let sec_start = sec.start_beat;
                let sec_end = sec.start_beat + sec.duration_beats;
                let mut clip_evs = Vec::new();
                for ev in &arrangement_events {
                    let is_release = matches!(
                        ev.kind,
                        PreResolvedClipEventKind::NoteOff { .. }
                            | PreResolvedClipEventKind::ChordOff { .. }
                    );
                    let in_span = if is_release {
                        ev.local_beat > sec_start + BEAT_EPSILON
                            && ev.local_beat <= sec_end + BEAT_EPSILON
                    } else {
                        ev.local_beat >= sec_start - BEAT_EPSILON
                            && ev.local_beat < sec_end - BEAT_EPSILON
                    };
                    if in_span {
                        clip_evs.push(SessionClipEvent {
                            local_beat: (ev.local_beat - sec_start).clamp(0.0, sec.duration_beats),
                            kind: ev.kind,
                        });
                    }
                }
                clip_evs.sort_by(|a, b| a.local_beat.total_cmp(&b.local_beat));
                section_clips.push(clip_evs);
            }

            let arrangement_cursor = arrangement_events
                .partition_point(|e| e.local_beat < runtime.current_beat - BEAT_EPSILON);

            let section_count = self.sections.len();
            self.tracks.push(SessionTrackSlot {
                track_name,
                node_id,
                is_sampler,
                is_drum,
                state: SessionTrackSlotState::Arrangement,
                pending: None,
                arrangement_events,
                arrangement_cursor,
                section_clips,
                cell_follow_overrides: vec![None; section_count],
            });
        }
        let min_open_cap = self.tracks.len().max(32);
        if self.open_spans.capacity() < min_open_cap {
            self.open_spans
                .reserve(min_open_cap - self.open_spans.capacity());
        }
    }

    fn lookup_sample_duration_secs(
        runtime: &AudioRuntime,
        track_name: &str,
        params: &hashbrown::HashMap<String, serde_json::Value>,
    ) -> Option<f64> {
        if let Some(&node_id) = runtime.name_to_node_id.get(track_name)
            && let Some(meta) = runtime.sampler_clip_meta.get(node_id)
            && meta.duration_secs > 1.0e-6
        {
            return Some(meta.duration_secs);
        }
        let sample_key = params
            .get("sample")
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                runtime
                    .current_graph
                    .as_ref()
                    .and_then(|g| g.nodes.get(track_name))
                    .and_then(|n| {
                        n.params
                            .get("sample")
                            .or_else(|| n.params.get("path"))
                            .and_then(serde_json::Value::as_str)
                    })
            })?;
        let lower = sample_key.to_ascii_lowercase();
        let base_lower = lower.rsplit(['/', '\\']).next().unwrap_or(lower.as_str());
        let buf = runtime
            .sample_bank
            .get(sample_key)
            .or_else(|| runtime.sample_bank.get(&lower))
            .or_else(|| runtime.sample_bank.get(base_lower))?;
        let frames = buf.data.len() / buf.channels.max(1);
        let sr = f64::from(buf.sample_rate.max(1.0));
        let dur = (frames as f64) / sr;
        (dur > 1.0e-6).then_some(dur)
    }

    fn resolve_clip_sample_offset_norm(
        runtime: &AudioRuntime,
        track_name: &str,
        params: &hashbrown::HashMap<String, serde_json::Value>,
    ) -> Option<f32> {
        if let Some(norm) = params
            .get(PARAM_SAMPLE_OFFSET)
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite())
        {
            return Some(norm.clamp(0.0, 1.0) as f32);
        }
        let offset_beats = params
            .get("offset")
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite())?;
        if offset_beats <= 0.0 {
            return Some(0.0);
        }
        if let Some(dur_secs) = Self::lookup_sample_duration_secs(runtime, track_name, params) {
            let warp_mode = params
                .get("warp")
                .and_then(serde_json::Value::as_str)
                .map_or(
                    crate::evaluator::audio_tracks::WarpMode::Off,
                    crate::evaluator::audio_tracks::WarpMode::parse,
                );
            let playback_rate = params
                .get("playback_rate")
                .and_then(serde_json::Value::as_f64)
                .filter(|r| r.is_finite() && *r > 0.0)
                .unwrap_or(1.0);
            let pitch_st = params
                .get("pitch")
                .and_then(|v| {
                    v.as_f64().or_else(|| {
                        v.as_str()
                            .and_then(crate::evaluator::audio_tracks::parse_pitch_semitones)
                    })
                })
                .filter(|p| p.is_finite())
                .unwrap_or(0.0);
            let is_stretched = warp_mode != crate::evaluator::audio_tracks::WarpMode::Off
                && ((playback_rate - 1.0).abs() > UNITY_RATE_EPS
                    || pitch_st.abs() > UNITY_RATE_EPS);
            let effective_rate = if is_stretched {
                playback_rate
            } else {
                playback_rate * libm::exp2(pitch_st / SEMITONES_PER_OCTAVE)
            };
            let is_looped = params
                .get("loop")
                .and_then(serde_json::Value::as_bool)
                .is_some_and(|b| b);
            let offset_secs =
                offset_beats * (SECONDS_PER_MINUTE / runtime.bpm.max(MIN_BPM)) * effective_rate;
            let raw_norm = offset_secs / dur_secs;
            let norm = if is_looped && raw_norm >= 1.0 - 1.0e-5 {
                raw_norm.rem_euclid(1.0)
            } else {
                raw_norm.clamp(0.0, 1.0)
            };
            Some(norm as f32)
        } else {
            Some(offset_beats.clamp(0.0, 1.0) as f32)
        }
    }

    fn pre_resolve_event(
        runtime: &AudioRuntime,
        track_name: &str,
        ev: &crate::types::ScheduledEvent,
    ) -> Option<PreResolvedClipEventKind> {
        let ev_type = ev.event_type.as_str();
        if ev_type == EVENT_NOTE_ON {
            let (midi, exact_midi) = runtime.resolve_event_midi_note(track_name, &ev.params);
            let velocity = ev
                .params
                .get(PARAM_VELOCITY)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.8)
                .clamp(0.01, 1.0) as f32;
            let fractional_semitones = exact_midi - f32::from(midi);
            let explicit_bend_st = ev
                .params
                .get(PARAM_BEND)
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0) as f32;
            let bend = ((explicit_bend_st + fractional_semitones)
                / MPE_DEFAULT_BEND_RANGE_SEMITONES)
                .clamp(-1.0, 1.0);
            let offset_opt = Self::resolve_clip_sample_offset_norm(runtime, track_name, &ev.params);
            return Some(PreResolvedClipEventKind::NoteOn {
                midi,
                velocity,
                bend,
                sample_offset_norm: offset_opt.unwrap_or(0.0),
                has_sample_offset: offset_opt.is_some(),
            });
        }
        if ev_type == EVENT_NOTE_OFF {
            let (midi, _) = runtime.resolve_event_midi_note(track_name, &ev.params);
            return Some(PreResolvedClipEventKind::NoteOff { midi });
        }
        if ev_type == "play_chord" || ev_type == "chords" {
            let velocity = ev
                .params
                .get(PARAM_VELOCITY)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.8)
                .clamp(0.01, 1.0) as f32;
            let (notes, count) = Self::extract_chord_notes(&ev.params);
            if count > 0 {
                return Some(PreResolvedClipEventKind::ChordOn {
                    notes,
                    count,
                    velocity,
                });
            }
        }
        if ev_type == "chord_off" {
            let (notes, count) = Self::extract_chord_notes(&ev.params);
            if count > 0 {
                return Some(PreResolvedClipEventKind::ChordOff { notes, count });
            }
        }
        None
    }

    fn extract_chord_notes(
        params: &hashbrown::HashMap<String, serde_json::Value>,
    ) -> ([u8; MAX_CHORD_NOTES], u8) {
        let mut notes = [60u8; MAX_CHORD_NOTES];
        let mut count = 0usize;
        if let Some(serde_json::Value::Array(arr)) = params.get("notes") {
            for val in arr {
                if count >= MAX_CHORD_NOTES {
                    break;
                }
                let midi = val
                    .as_str()
                    .and_then(|s| parse_note(s).map(|n| n.midi.round().clamp(0.0, 127.0) as u8))
                    .or_else(|| val.as_f64().map(|n| n.round().clamp(0.0, 127.0) as u8))
                    .unwrap_or(60);
                notes[count] = midi;
                count += 1;
            }
        }
        (notes, count as u8)
    }

    /// Returns `true` when any track is overridden by Session View (playing a clip, queued, or stopped).
    #[must_use]
    pub fn has_any_override(&self) -> bool {
        self.tracks
            .iter()
            .any(|t| t.state != SessionTrackSlotState::Arrangement || t.pending.is_some())
    }

    /// Resolves a track index by exact/case-insensitive track name or 1-based numeric index string.
    #[must_use]
    pub fn resolve_track_index(&self, track_id: &str) -> Option<usize> {
        let clean = track_id.trim();
        if clean.is_empty() {
            return None;
        }
        if let Some(idx) = self
            .tracks
            .iter()
            .position(|t| t.track_name.eq_ignore_ascii_case(clean))
        {
            return Some(idx);
        }
        if let Some(parsed) = parse_ascii_usize(clean)
            && parsed >= 1
            && parsed <= self.tracks.len()
        {
            return Some(parsed - 1);
        }
        None
    }

    /// Resolves a section index by section name (`#drop` / `drop`) or 0-based numeric index string.
    #[must_use]
    pub fn resolve_section_index(&self, section_ref: &str) -> Option<usize> {
        let clean = section_ref.trim().trim_start_matches('#').trim();
        if clean.is_empty() {
            return None;
        }
        if let Some(idx) = self
            .sections
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(clean))
        {
            return Some(idx);
        }
        if let Some(parsed) = parse_ascii_usize(clean)
            && parsed < self.sections.len()
        {
            return Some(parsed);
        }
        None
    }

    /// Configures a distinct follow action (`Next`/`Repeat`/`Random`/`First`/`Section`/`Stop`/`Back`)
    /// on a section (and updates any currently playing clips in that section) with 0 RT allocations.
    pub fn set_follow_action_idx(
        &mut self,
        section_idx: usize,
        action: RtFollowAction,
        repeats: u32,
    ) -> bool {
        let Some(sec) = self.sections.get_mut(section_idx) else {
            return false;
        };
        let clamped_rep = repeats.max(1);
        sec.follow_action = action;
        sec.follow_repeats = clamped_rep;
        for track in &mut self.tracks {
            if track
                .cell_follow_overrides
                .get(section_idx)
                .copied()
                .flatten()
                .is_some()
            {
                continue;
            }
            if let SessionTrackSlotState::PlayingClip {
                section_idx: active_sec,
                follow_action,
                follow_bars,
                ..
            } = &mut track.state
                && *active_sec == section_idx
            {
                *follow_action = action;
                *follow_bars = clamped_rep;
            }
            if let Some(PendingTrackTransition::LaunchClip {
                section_idx: queued_sec,
                follow_action,
                follow_bars,
                ..
            }) = &mut track.pending
                && *queued_sec == section_idx
            {
                *follow_action = action;
                *follow_bars = clamped_rep;
            }
        }
        true
    }

    /// Resolves the effective `(RtFollowAction, repeats)` for `(track_idx, section_idx)`,
    /// preferring any explicit per-cell override over the scene-wide default (`0` RT allocations).
    #[must_use]
    pub fn effective_cell_follow_action(
        &self,
        track_idx: usize,
        section_idx: usize,
    ) -> (RtFollowAction, u32) {
        if let Some(Some(cell)) = self
            .tracks
            .get(track_idx)
            .and_then(|t| t.cell_follow_overrides.get(section_idx))
        {
            return (cell.0, cell.1.max(1));
        }
        self.sections
            .get(section_idx)
            .map_or((RtFollowAction::Repeat, 1), |sec| {
                (sec.follow_action, sec.follow_repeats.max(1))
            })
    }

    /// Configures a per-cell `(section_idx, track_idx)` follow action independently of sibling
    /// tracks in the same scene (`0` RT allocations, `M40.5`).
    pub fn set_cell_follow_action_idx(
        &mut self,
        section_idx: usize,
        track_idx: usize,
        action: RtFollowAction,
        repeats: u32,
    ) -> bool {
        if section_idx >= self.sections.len() {
            return false;
        }
        let section_count = self.sections.len();
        let Some(track) = self.tracks.get_mut(track_idx) else {
            return false;
        };
        if track.cell_follow_overrides.len() < section_count {
            track.cell_follow_overrides.resize(section_count, None);
        }
        let clamped_rep = repeats.max(1);
        track.cell_follow_overrides[section_idx] = Some((action, clamped_rep));
        if let SessionTrackSlotState::PlayingClip {
            section_idx: active_sec,
            follow_action,
            follow_bars,
            ..
        } = &mut track.state
            && *active_sec == section_idx
        {
            *follow_action = action;
            *follow_bars = clamped_rep;
        }
        if let Some(PendingTrackTransition::LaunchClip {
            section_idx: queued_sec,
            follow_action,
            follow_bars,
            ..
        }) = &mut track.pending
            && *queued_sec == section_idx
        {
            *follow_action = action;
            *follow_bars = clamped_rep;
        }
        true
    }

    /// Configures a per-cell `(section_ref, track_id)` follow action by name/index and clause string.
    pub fn set_cell_follow_action_by_name(
        &mut self,
        section_ref: &str,
        track_id: &str,
        action_clause: &str,
        repeats_override: Option<u32>,
    ) -> bool {
        let Some(sec_idx) = self.resolve_section_index(section_ref) else {
            return false;
        };
        let Some(track_idx) = self.resolve_track_index(track_id) else {
            return false;
        };
        let (parsed_rep, action) = FollowAction::parse_clause(action_clause);
        let rt_action = RtFollowAction::resolve(&action, &self.sections);
        let reps = repeats_override.unwrap_or(parsed_rep).max(1);
        self.set_cell_follow_action_idx(sec_idx, track_idx, rt_action, reps)
    }

    /// Hydrates all persisted `// cell_follow:` directives from `.tona` `source` into `self` (off-RT).
    pub fn hydrate_cell_follow_actions_from_source(&mut self, source: &str) {
        let section_count = self.sections.len();
        for track in &mut self.tracks {
            if track.cell_follow_overrides.len() < section_count {
                track.cell_follow_overrides.resize(section_count, None);
            } else {
                track.cell_follow_overrides.fill(None);
            }
        }
        for spec in extract_cell_follow_actions_from_source(source) {
            let _applied = self.set_cell_follow_action_by_name(
                &spec.section_name,
                &spec.track_id,
                &spec.action,
                Some(spec.repeats),
            );
        }
    }

    /// Configures a distinct follow action by section name/index and clause string
    /// (`"Next"`, `"Repeat"`, `"Random"`, `"First"`, `"Stop"`, `"Back"`, `"x2 then #drop"`).
    pub fn set_follow_action_by_name(
        &mut self,
        section_ref: &str,
        action_clause: &str,
        repeats_override: Option<u32>,
    ) -> bool {
        let Some(sec_idx) = self.resolve_section_index(section_ref) else {
            return false;
        };
        let (parsed_rep, action) = FollowAction::parse_clause(action_clause);
        let rt_action = RtFollowAction::resolve(&action, &self.sections);
        let reps = repeats_override.unwrap_or(parsed_rep).max(1);
        self.set_follow_action_idx(sec_idx, rt_action, reps)
    }

    /// Launches a single track's clip from `section_idx` independently without jumping transport
    /// or disturbing sibling tracks (zero heap allocations on the RT thread).
    pub fn launch_clip_slot_idx(
        &mut self,
        runtime: &mut AudioRuntime,
        track_idx: usize,
        section_idx: usize,
        now: bool,
    ) -> bool {
        let Some(sec) = self.sections.get(section_idx) else {
            return false;
        };
        if track_idx >= self.tracks.len() {
            return false;
        }
        let loop_len_beats = sec.duration_beats.max(MIN_LOOP_BEATS);
        let (follow_action, follow_bars) =
            self.effective_cell_follow_action(track_idx, section_idx);
        let cur_beat = runtime.current_beat.max(0.0);
        let target_beat = if now {
            cur_beat
        } else {
            self.quantization
                .next_boundary(cur_beat, self.beats_per_bar)
        };

        if now || target_beat <= cur_beat + BEAT_EPSILON {
            self.activate_clip_on_track(
                runtime,
                ClipActivationParams {
                    track_idx,
                    section_idx,
                    loop_len_beats,
                    follow_action,
                    follow_bars,
                    at_beat: cur_beat,
                    timing: 0,
                },
            );
        } else {
            let pending = PendingTrackTransition::LaunchClip {
                section_idx,
                launch_at_beat: target_beat,
                loop_len_beats,
                follow_action,
                follow_bars,
            };
            let track = &mut self.tracks[track_idx];
            track.pending = Some(pending);
            match track.state {
                SessionTrackSlotState::PlayingClip { .. } => {}
                SessionTrackSlotState::Arrangement => {
                    track.state = SessionTrackSlotState::QueuedClip {
                        section_idx,
                        launch_at_beat: target_beat,
                        loop_len_beats,
                        follow_action,
                        follow_bars,
                        continue_arrangement_until_launch: true,
                    };
                }
                SessionTrackSlotState::Stopped | SessionTrackSlotState::QueuedClip { .. } => {
                    track.state = SessionTrackSlotState::QueuedClip {
                        section_idx,
                        launch_at_beat: target_beat,
                        loop_len_beats,
                        follow_action,
                        follow_bars,
                        continue_arrangement_until_launch: false,
                    };
                }
            }
        }
        true
    }

    /// Launches a single track's clip by track name/index and section name/index.
    pub fn launch_clip_slot(
        &mut self,
        runtime: &mut AudioRuntime,
        track_id: &str,
        section_ref: &str,
        now: bool,
    ) -> bool {
        let Some(track_idx) = self.resolve_track_index(track_id) else {
            return false;
        };
        let Some(section_idx) = self.resolve_section_index(section_ref) else {
            return false;
        };
        self.launch_clip_slot_idx(runtime, track_idx, section_idx, now)
    }

    /// Launches an entire scene (`section_idx`) coherently across all tracks (zero RT allocations).
    pub fn launch_scene_idx(
        &mut self,
        runtime: &mut AudioRuntime,
        section_idx: usize,
        now: bool,
    ) -> bool {
        if section_idx >= self.sections.len() {
            return false;
        }
        let track_count = self.tracks.len();
        for track_idx in 0..track_count {
            let _launched = self.launch_clip_slot_idx(runtime, track_idx, section_idx, now);
        }
        true
    }

    /// Launches an entire scene by section name or 0-based index string.
    pub fn launch_scene(
        &mut self,
        runtime: &mut AudioRuntime,
        section_ref: &str,
        now: bool,
    ) -> bool {
        let Some(section_idx) = self.resolve_section_index(section_ref) else {
            return false;
        };
        self.launch_scene_idx(runtime, section_idx, now)
    }

    /// Stops ONLY `track_idx` cleanly while sibling playing tracks continue audibly uninterrupted
    /// (zero RT allocations).
    pub fn stop_clip_track_idx(
        &mut self,
        runtime: &mut AudioRuntime,
        track_idx: usize,
        now: bool,
    ) -> bool {
        if track_idx >= self.tracks.len() {
            return false;
        }
        let cur_beat = runtime.current_beat.max(0.0);
        let target_beat = if now {
            cur_beat
        } else {
            self.quantization
                .next_boundary(cur_beat, self.beats_per_bar)
        };
        if now || target_beat <= cur_beat + BEAT_EPSILON {
            self.silence_track_voices(runtime, track_idx, 0, true);
            self.tracks[track_idx].state = SessionTrackSlotState::Stopped;
            self.tracks[track_idx].pending = None;
            self.close_recorded_span_for_track(track_idx, cur_beat);
        } else {
            self.tracks[track_idx].pending = Some(PendingTrackTransition::Stop {
                stop_at_beat: target_beat,
            });
        }
        true
    }

    /// Stops ONLY `track_id` cleanly while sibling playing tracks continue audibly uninterrupted.
    pub fn stop_clip_track(
        &mut self,
        runtime: &mut AudioRuntime,
        track_id: &str,
        now: bool,
    ) -> bool {
        let Some(track_idx) = self.resolve_track_index(track_id) else {
            return false;
        };
        self.stop_clip_track_idx(runtime, track_idx, now)
    }

    /// Returns all session-overridden tracks cleanly to following the `song { }` arrangement
    /// timeline (zero RT allocations).
    pub fn back_to_arrangement(&mut self, runtime: &mut AudioRuntime, now: bool) {
        let cur_beat = runtime.current_beat.max(0.0);
        let target_beat = if now {
            cur_beat
        } else {
            self.quantization
                .next_boundary(cur_beat, self.beats_per_bar)
        };
        let track_count = self.tracks.len();
        if now || target_beat <= cur_beat + BEAT_EPSILON {
            for track_idx in 0..track_count {
                if self.tracks[track_idx].state != SessionTrackSlotState::Arrangement {
                    self.silence_track_voices(runtime, track_idx, 0, false);
                }
                self.tracks[track_idx].state = SessionTrackSlotState::Arrangement;
                self.tracks[track_idx].pending = None;
                self.tracks[track_idx].arrangement_cursor = self.tracks[track_idx]
                    .arrangement_events
                    .partition_point(|e| e.local_beat < cur_beat - BEAT_EPSILON);
                self.close_recorded_span_for_track(track_idx, cur_beat);
            }
            runtime.next_event_idx = runtime
                .sorted_events
                .partition_point(|ev| ev.time_in_beats < cur_beat - BEAT_EPSILON);
        } else {
            for slot in self.tracks.iter_mut().take(track_count) {
                if slot.state != SessionTrackSlotState::Arrangement || slot.pending.is_some() {
                    slot.pending = Some(PendingTrackTransition::ReturnToArrangement {
                        at_beat: target_beat,
                    });
                }
            }
        }
    }

    /// Arms or disarms Session-to-Arrangement recording (`SPEC.md` §16.3, 0 RT allocations).
    pub fn set_recording_armed(&mut self, armed: bool, current_beat: f64) {
        if armed && !self.recording_armed {
            self.recording_armed = true;
            self.open_spans.clear();
            self.rt_recorded_spans.clear();
            for (track_idx, track) in self.tracks.iter().enumerate() {
                if let SessionTrackSlotState::PlayingClip { section_idx, .. } = track.state
                    && self.open_spans.len() < self.open_spans.capacity()
                {
                    self.open_spans.push(OpenRecordedSpan {
                        track_idx,
                        section_idx,
                        start_beat: current_beat.max(0.0),
                    });
                }
            }
        } else if !armed && self.recording_armed {
            self.close_all_recorded_spans(current_beat.max(0.0));
            self.recording_armed = false;
        }
    }

    /// Returns `true` when Session-to-Arrangement recording is currently armed.
    #[must_use]
    pub const fn is_recording_armed(&self) -> bool {
        self.recording_armed
    }

    /// Resolves all captured Session-to-Arrangement spans off the RT thread, sorted by `(start_beat, track_name)`.
    #[must_use]
    pub fn recorded_spans(&self) -> Vec<SessionRecordingSpan> {
        let mut resolved = Vec::with_capacity(self.rt_recorded_spans.len());
        for span in &self.rt_recorded_spans {
            if let (Some(track), Some(sec)) = (
                self.tracks.get(span.track_idx),
                self.sections.get(span.section_idx),
            ) {
                resolved.push(SessionRecordingSpan {
                    track_name: track.track_name.clone(),
                    section_name: sec.name.clone(),
                    start_beat: span.start_beat,
                    duration_beats: span.duration_beats,
                });
            }
        }
        resolved.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then_with(|| a.track_name.cmp(&b.track_name))
        });
        resolved
    }

    /// Stops Session-to-Arrangement recording at `end_beat` and commits all captured
    /// `(track, beat, section_name, dur)` spans into canonical `song { }` rows in `source`.
    #[must_use]
    pub fn stop_recording_and_commit_to_source(&mut self, source: &str, end_beat: f64) -> String {
        self.close_all_recorded_spans(end_beat.max(0.0));
        self.recording_armed = false;
        let spans = self.recorded_spans();
        commit_session_spans_to_source(source, &spans, self.beats_per_bar)
    }

    pub(super) fn record_track_launch_span(
        &mut self,
        track_idx: usize,
        section_idx: usize,
        start_beat: f64,
    ) {
        if !self.recording_armed {
            return;
        }
        self.close_recorded_span_for_track(track_idx, start_beat);
        if self.open_spans.len() < self.open_spans.capacity() {
            self.open_spans.push(OpenRecordedSpan {
                track_idx,
                section_idx,
                start_beat: start_beat.max(0.0),
            });
        }
    }

    pub(super) fn close_recorded_span_for_track(&mut self, track_idx: usize, end_beat: f64) {
        if !self.recording_armed {
            return;
        }
        if let Some(pos) = self
            .open_spans
            .iter()
            .position(|s| s.track_idx == track_idx)
        {
            let span = self.open_spans.swap_remove(pos);
            let dur = (end_beat - span.start_beat).max(MIN_LOOP_BEATS);
            if self.rt_recorded_spans.len() < self.rt_recorded_spans.capacity()
                && span.track_idx < self.tracks.len()
                && span.section_idx < self.sections.len()
            {
                self.rt_recorded_spans.push(RtRecordedSpan {
                    track_idx: span.track_idx,
                    section_idx: span.section_idx,
                    start_beat: span.start_beat,
                    duration_beats: dur,
                });
            }
        }
    }

    fn close_all_recorded_spans(&mut self, end_beat: f64) {
        while let Some(span) = self.open_spans.pop() {
            let dur = (end_beat - span.start_beat).max(MIN_LOOP_BEATS);
            if self.rt_recorded_spans.len() < self.rt_recorded_spans.capacity()
                && span.track_idx < self.tracks.len()
                && span.section_idx < self.sections.len()
            {
                self.rt_recorded_spans.push(RtRecordedSpan {
                    track_idx: span.track_idx,
                    section_idx: span.section_idx,
                    start_beat: span.start_beat,
                    duration_beats: dur,
                });
            }
        }
    }

    /// Captures a serializable status snapshot for UI indicators (off-RT).
    #[must_use]
    pub fn status_snapshot(&self) -> SessionLauncherStatusDto {
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for t in &self.tracks {
            let (mode, active_idx, local_beat, loop_len) = match t.state {
                SessionTrackSlotState::Arrangement => (String::from("arrangement"), None, 0.0, 0.0),
                SessionTrackSlotState::PlayingClip {
                    section_idx,
                    local_beat,
                    loop_len_beats,
                    ..
                } => (
                    String::from("playing"),
                    Some(section_idx),
                    local_beat,
                    loop_len_beats,
                ),
                SessionTrackSlotState::QueuedClip {
                    section_idx,
                    loop_len_beats,
                    ..
                } => (
                    String::from("queued"),
                    Some(section_idx),
                    0.0,
                    loop_len_beats,
                ),
                SessionTrackSlotState::Stopped => (String::from("stopped"), None, 0.0, 0.0),
            };
            let queued_idx = match t.pending {
                Some(PendingTrackTransition::LaunchClip { section_idx, .. }) => Some(section_idx),
                _ => match t.state {
                    SessionTrackSlotState::QueuedClip { section_idx, .. } => Some(section_idx),
                    _ => None,
                },
            };
            tracks.push(SessionTrackStatusDto {
                track_name: t.track_name.clone(),
                mode,
                active_section_idx: active_idx,
                active_section_name: active_idx
                    .and_then(|i| self.sections.get(i))
                    .map(|s| s.name.clone()),
                queued_section_idx: queued_idx,
                queued_section_name: queued_idx
                    .and_then(|i| self.sections.get(i))
                    .map(|s| s.name.clone()),
                local_beat,
                loop_len_beats: loop_len,
            });
        }
        let mut cell_follow_actions = Vec::new();
        for t in &self.tracks {
            for (sec_idx, ov) in t.cell_follow_overrides.iter().enumerate() {
                if let (Some((act, reps)), Some(sec)) = (ov, self.sections.get(sec_idx)) {
                    cell_follow_actions.push(CellFollowActionSpec {
                        section_name: sec.name.clone(),
                        track_id: t.track_name.clone(),
                        action: act.to_wire_target(&self.sections),
                        repeats: (*reps).max(1),
                    });
                }
            }
        }
        SessionLauncherStatusDto {
            quantize_beats: self.quantize_beats(),
            has_overrides: self.has_any_override(),
            recording_armed: self.recording_armed,
            tracks,
            cell_follow_actions,
        }
    }
}
