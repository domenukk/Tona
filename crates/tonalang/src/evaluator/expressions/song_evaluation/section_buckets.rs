//! Single-pass section event partitioning and zero-clone / `Arc`-shared clip lowering (`M40.8`).

use alloc::{collections::BTreeSet, format, string::String, vec, vec::Vec};

use hashbrown::{HashMap, HashSet};

use super::{Evaluator, RuntimeValue, SongBlock, SongClipContent, SongRow, TrackClip};
use crate::{
    evaluator::values::Environment,
    types::{
        ScheduledEvent,
        constants::{EVENT_AUTOMATE, PARAM_DURATION_BEATS},
    },
};

const MIN_CLIP_LOOP_LEN_BEATS: f64 = 0.25;
const BEAT_EPS: f64 = 1.0e-6;
const GAIN_DB_EPS: f64 = 1.0e-4;
pub const MAX_PICKUP_NUDGE_BEATS: f64 = 0.75;

/// Per-section track name set and lowercased event-index map.
#[derive(Debug, Clone)]
pub struct SectionTrackIndex {
    pub tracks: BTreeSet<String>,
    pub first_track: Option<String>,
    pub by_track_lower: HashMap<String, (String, Vec<usize>)>,
}

/// Cached pre-partitioned section events, track indices, and top-level events.
#[derive(Debug, Clone)]
pub struct PrePartitionedSongSections {
    pub base_section_events: HashMap<String, (f64, Vec<ScheduledEvent>)>,
    pub by_section_track: HashMap<String, SectionTrackIndex>,
    pub top_level_events: Vec<ScheduledEvent>,
}

pub(super) struct SectionClipUseSummary {
    uses: HashMap<(String, String), usize>,
    sections_with_named_clips: HashSet<String>,
}

impl SectionClipUseSummary {
    #[must_use]
    pub(super) fn can_consume_uniquely(&self, clean_sec: &str, track_low: &str) -> bool {
        !self.sections_with_named_clips.contains(clean_sec)
            && self
                .uses
                .get(&(String::from(clean_sec), String::from(track_low)))
                .copied()
                == Some(1)
    }
}

pub(super) type SectionEventBuckets = HashMap<String, (f64, Vec<ScheduledEvent>)>;

pub(super) type PartitionedSectionEvents = (
    SectionEventBuckets,
    HashMap<String, SectionTrackIndex>,
    Vec<ScheduledEvent>,
);

pub(super) struct SectionClipEmitCtx<'a> {
    pub clean_sec: &'a str,
    pub gain_lin: f64,
    pub has_section_morphs: bool,
    pub by_section_track: &'a HashMap<String, SectionTrackIndex>,
    pub use_summary: &'a SectionClipUseSummary,
}

/// Partitions recorded section events into a reusable [`PrePartitionedSongSections`] bundle.
#[must_use]
pub fn partition_recorded_section_events_struct(
    recorded_sections: &HashMap<String, (f64, f64)>,
    raw_events: Vec<ScheduledEvent>,
) -> PrePartitionedSongSections {
    let (base_section_events, by_section_track, top_level_events) =
        partition_recorded_section_events(recorded_sections, raw_events);
    PrePartitionedSongSections {
        base_section_events,
        by_section_track,
        top_level_events,
    }
}

pub(super) fn partition_recorded_section_events(
    recorded_sections: &HashMap<String, (f64, f64)>,
    raw_events: Vec<ScheduledEvent>,
) -> PartitionedSectionEvents {
    let mut sec_spans: Vec<(String, f64, f64)> = Vec::with_capacity(recorded_sections.len());
    let mut orig_starts: HashMap<String, f64> = HashMap::with_capacity(recorded_sections.len());
    let mut base_section_events: HashMap<String, (f64, Vec<ScheduledEvent>)> =
        HashMap::with_capacity(recorded_sections.len());
    for (sec_name, &(orig_start, orig_dur)) in recorded_sections {
        let clean = sec_name.trim_start_matches(['#', ':']).to_ascii_lowercase();
        base_section_events.insert(clean.clone(), (orig_dur, Vec::new()));
        orig_starts.insert(clean.clone(), orig_start);
        sec_spans.push((clean, orig_start, orig_dur));
    }
    let mut top_level_events: Vec<ScheduledEvent> = Vec::new();
    for evt in raw_events {
        let t = evt.time_in_beats;
        if let Some(origin_raw) = evt
            .params
            .get(crate::evaluator::PARAM_SECTION_ORIGIN)
            .and_then(serde_json::Value::as_str)
        {
            let origin_clean: alloc::borrow::Cow<'_, str> = if origin_raw.starts_with(['#', ':'])
                || origin_raw.bytes().any(|b| b.is_ascii_uppercase())
            {
                alloc::borrow::Cow::Owned(
                    origin_raw
                        .trim_start_matches(['#', ':'])
                        .to_ascii_lowercase(),
                )
            } else {
                alloc::borrow::Cow::Borrowed(origin_raw)
            };
            if let Some(&orig_start) = orig_starts.get(origin_clean.as_ref())
                && let Some((orig_dur, bucket)) = base_section_events.get_mut(origin_clean.as_ref())
            {
                let rel_t = t - orig_start;
                if rel_t >= -MAX_PICKUP_NUDGE_BEATS && rel_t < *orig_dur - BEAT_EPS {
                    let mut rel_e = evt;
                    rel_e.time_in_beats = rel_t;
                    bucket.push(rel_e);
                    continue;
                }
            }
        }
        let mut first_match: Option<usize> = None;
        let mut extra_matches = false;
        for (idx, (_, s, d)) in sec_spans.iter().enumerate() {
            if t >= *s - BEAT_EPS && t < *s + *d - BEAT_EPS {
                if first_match.is_none() {
                    first_match = Some(idx);
                } else {
                    extra_matches = true;
                    break;
                }
            }
        }
        match (first_match, extra_matches) {
            (None, _) => top_level_events.push(evt),
            (Some(only_idx), false) => {
                let (ref clean, orig_start, _) = sec_spans[only_idx];
                if let Some((_, bucket)) = base_section_events.get_mut(clean) {
                    let mut rel_e = evt;
                    rel_e.time_in_beats = (t - orig_start).max(0.0);
                    bucket.push(rel_e);
                }
            }
            (Some(_), true) => {
                for (clean, orig_start, orig_dur) in &sec_spans {
                    if t >= *orig_start - BEAT_EPS
                        && t < *orig_start + *orig_dur - BEAT_EPS
                        && let Some((_, bucket)) = base_section_events.get_mut(clean)
                    {
                        let mut rel_e = evt.clone();
                        rel_e.time_in_beats = (t - *orig_start).max(0.0);
                        bucket.push(rel_e);
                    }
                }
            }
        }
    }

    let mut by_section_track: HashMap<String, SectionTrackIndex> =
        HashMap::with_capacity(base_section_events.len());
    for (clean, (_, evts)) in &base_section_events {
        let mut tracks = BTreeSet::new();
        let mut by_track_lower: HashMap<String, (String, Vec<usize>)> = HashMap::new();
        let first_track = evts.first().map(|e| e.target_id.clone());
        for (ev_idx, e) in evts.iter().enumerate() {
            let key = e.target_id.to_ascii_lowercase();
            if let Some((_, indices)) = by_track_lower.get_mut(&key) {
                indices.push(ev_idx);
            } else {
                tracks.insert(e.target_id.clone());
                by_track_lower.insert(key, (e.target_id.clone(), vec![ev_idx]));
            }
        }
        by_section_track.insert(
            clean.clone(),
            SectionTrackIndex {
                tracks,
                first_track,
                by_track_lower,
            },
        );
    }

    (base_section_events, by_section_track, top_level_events)
}

#[must_use]
pub(super) fn count_section_clip_uses(
    clips_by_track: &alloc::collections::BTreeMap<String, Vec<TrackClip>>,
    base_section_events: &HashMap<String, (f64, Vec<ScheduledEvent>)>,
    has_section_morphs: bool,
    env: &Environment,
) -> SectionClipUseSummary {
    let mut uses: HashMap<(String, String), usize> = HashMap::new();
    let mut sections_with_named_clips: HashSet<String> = HashSet::new();
    if has_section_morphs {
        return SectionClipUseSummary {
            uses,
            sections_with_named_clips,
        };
    }
    for clips in clips_by_track.values() {
        for clip in clips {
            if clip.is_rest || clip.is_muted || clip.end_beat - clip.start_beat <= BEAT_EPS {
                continue;
            }
            if let SongClipContent::SectionRef(sec_name) = &clip.content {
                let cs = Evaluator::resolve_imported_section_key(
                    sec_name,
                    |k| base_section_events.contains_key(k),
                    env,
                );
                if clip.name.is_some() {
                    sections_with_named_clips.insert(cs.clone());
                }
                *uses
                    .entry((cs, clip.track.to_ascii_lowercase()))
                    .or_insert(0) += 1;
            }
        }
    }
    SectionClipUseSummary {
        uses,
        sections_with_named_clips,
    }
}

impl Evaluator {
    pub(super) fn emit_section_ref_clip_events_shared(
        &mut self,
        clip: &TrackClip,
        clean_sec: &str,
        gain_lin: f64,
        base_section_events: &SectionEventBuckets,
        by_section_track: &HashMap<String, SectionTrackIndex>,
    ) {
        let Some((orig_dur, evs)) = base_section_events.get(clean_sec) else {
            return;
        };
        let Some(sec_index) = by_section_track.get(clean_sec) else {
            return;
        };
        let clip_track_low = clip.track.to_ascii_lowercase();
        let source_track = resolve_clip_source_track(clip, clean_sec, &clip_track_low, sec_index);
        let src_low = if source_track == clip.track {
            clip_track_low.clone()
        } else {
            source_track.to_ascii_lowercase()
        };
        let Some((_, indices)) = sec_index.by_track_lower.get(&src_low) else {
            return;
        };
        let drum_midi = (!source_track.eq_ignore_ascii_case(&clip.track)
            && self.is_drum_target(&clip.track)
            && !self.is_drum_target(&source_track))
        .then(|| self.resolve_target_default_midi(&clip.track));
        let dur_beats = clip.end_beat - clip.start_beat;
        let invalidate_spans = (dur_beats - *orig_dur).abs() > 1.0e-4 || src_low != clip_track_low;
        let before = self.events.len();
        let track_evts: Vec<ScheduledEvent> = indices.iter().map(|&idx| evs[idx].clone()).collect();
        self.schedule_looped_clip_events(clip, &track_evts, "", drum_midi, *orig_dur, gain_lin);
        if invalidate_spans {
            for ev in &mut self.events[before..] {
                ev.source_spans.clear();
            }
        }
    }

    pub(super) fn emit_section_ref_clip_events(
        &mut self,
        clip: &TrackClip,
        base_section_events: &mut SectionEventBuckets,
        ctx: &SectionClipEmitCtx<'_>,
    ) {
        let SectionClipEmitCtx {
            clean_sec,
            gain_lin,
            has_section_morphs,
            by_section_track,
            use_summary,
        } = *ctx;
        let Some(&(orig_dur, _)) = base_section_events.get(clean_sec) else {
            return;
        };
        let Some(sec_index) = by_section_track.get(clean_sec) else {
            return;
        };
        let clip_track_low = clip.track.to_ascii_lowercase();
        let source_track = resolve_clip_source_track(clip, clean_sec, &clip_track_low, sec_index);
        let src_low = if source_track == clip.track {
            clip_track_low.clone()
        } else {
            source_track.to_ascii_lowercase()
        };
        let Some((_, indices)) = sec_index.by_track_lower.get(&src_low) else {
            return;
        };
        let drum_midi = (!source_track.eq_ignore_ascii_case(&clip.track)
            && self.is_drum_target(&clip.track)
            && !self.is_drum_target(&source_track))
        .then(|| self.resolve_target_default_midi(&clip.track));

        let dur_beats = clip.end_beat - clip.start_beat;
        let invalidate_spans = (dur_beats - orig_dur).abs() > 1.0e-4 || src_low != clip_track_low;
        let loop_len = clip
            .loop_dur
            .unwrap_or(orig_dur)
            .max(MIN_CLIP_LOOP_LEN_BEATS);
        let single_loop = ((dur_beats / loop_len).ceil() as usize) <= 1;
        let can_move_in_place = !has_section_morphs
            && single_loop
            && clip.name.is_none()
            && src_low == clip_track_low
            && clip.from_offset.abs() <= 1.0e-9
            && drum_midi.is_none()
            && clip.gain_db.abs() <= GAIN_DB_EPS
            && use_summary.can_consume_uniquely(clean_sec, &src_low)
            && base_section_events.get(clean_sec).is_some_and(|(_, evs)| {
                indices.iter().all(|&i| evs[i].event_type != EVENT_AUTOMATE)
            });

        if can_move_in_place {
            if let Some((_, evs)) = base_section_events.get_mut(clean_sec) {
                self.events.reserve(indices.len());
                for &idx in indices {
                    let ev_time = evs[idx].time_in_beats;
                    if ev_time < -MAX_PICKUP_NUDGE_BEATS || ev_time >= dur_beats - BEAT_EPS {
                        continue;
                    }
                    let sched_t = (clip.start_beat + ev_time).max(0.0);
                    let max_evt_dur = (clip.end_beat - sched_t).max(0.0);
                    if max_evt_dur <= BEAT_EPS {
                        continue;
                    }
                    let mut evt = core::mem::replace(
                        &mut evs[idx],
                        ScheduledEvent {
                            time_in_beats: 0.0,
                            target_id: String::new(),
                            event_type: String::new(),
                            params: HashMap::new(),
                            source_spans: Vec::new(),
                        },
                    );
                    if evt.target_id != clip.track {
                        evt.target_id.clone_from(&clip.track);
                    }
                    evt.time_in_beats = sched_t;
                    for dur_key in [PARAM_DURATION_BEATS, "duration"] {
                        if let Some(d_slot) = evt.params.get_mut(dur_key)
                            && let Some(d) = d_slot.as_f64()
                            && d > max_evt_dur
                        {
                            *d_slot = serde_json::Value::from(max_evt_dur);
                        }
                    }
                    if invalidate_spans {
                        evt.source_spans.clear();
                    }
                    self.events.push(evt);
                }
            }
            return;
        }

        if let Some((_, evs)) = base_section_events.get(clean_sec) {
            let before = self.events.len();
            let track_evts: Vec<ScheduledEvent> =
                indices.iter().map(|&idx| evs[idx].clone()).collect();
            self.schedule_looped_clip_events(clip, &track_evts, "", drum_midi, orig_dur, gain_lin);
            if invalidate_spans {
                for ev in &mut self.events[before..] {
                    ev.source_spans.clear();
                }
            }
        }
    }

    /// Checks whether `evt` belongs to `sec_name_lower` (`[orig_start, orig_start + orig_dur)`)
    /// including negative-nudged pickups tagged with [`crate::evaluator::PARAM_SECTION_ORIGIN`].
    #[must_use]
    pub(crate) fn event_belongs_to_section_span(
        evt: &ScheduledEvent,
        sec_name_lower: &str,
        orig_start: f64,
        orig_dur: f64,
    ) -> bool {
        let t = evt.time_in_beats;
        if let Some(origin) = evt
            .params
            .get(crate::evaluator::PARAM_SECTION_ORIGIN)
            .and_then(serde_json::Value::as_str)
        {
            if origin.eq_ignore_ascii_case(sec_name_lower) {
                let rel = t - orig_start;
                return rel >= -MAX_PICKUP_NUDGE_BEATS && rel < orig_dur - BEAT_EPS;
            }
            return false;
        }
        t >= orig_start - BEAT_EPS && t < orig_start + orig_dur - BEAT_EPS
    }

    /// Clamps any pre-beat-zero (`time_in_beats < 0.0`) events to `0.0` while trimming their
    /// remaining duration so they never bleed past their original end beat or drift subsequent
    /// sung vocal syllables inside [`Self::finalize_sung_voice_phrases`].
    pub(crate) fn clamp_negative_event_times_in_place(&mut self) {
        for ev in &mut self.events {
            if ev.time_in_beats < 0.0 {
                let neg_shift = -ev.time_in_beats;
                ev.time_in_beats = 0.0;
                for dur_key in [PARAM_DURATION_BEATS, "duration"] {
                    if let Some(d_slot) = ev.params.get_mut(dur_key)
                        && let Some(d) = d_slot.as_f64()
                    {
                        *d_slot = serde_json::Value::from(
                            (d - neg_shift)
                                .max(crate::evaluator::harmony_ssot::MIN_LYRIC_STEP_BEATS),
                        );
                    }
                }
                if let Some(sb) = ev
                    .params
                    .get("start_beat")
                    .and_then(serde_json::Value::as_f64)
                    && sb < 0.0
                {
                    ev.params
                        .insert(String::from("start_beat"), serde_json::Value::from(0.0));
                }
            }
        }
    }

    pub(crate) fn apply_arrangement_and_section_focus(&mut self, max_end_beat: &mut f64) {
        if !self.arrangement_order.is_empty() {
            let mut arranged_events = Vec::new();
            let mut current_offset = 0.0_f64;
            let mut new_sections = HashMap::new();

            for (sec_name, count) in &self.arrangement_order {
                let clean_name = String::from(sec_name.trim_start_matches(['#', ':']));
                if let Some((_, &(orig_start, orig_dur))) = self
                    .recorded_sections
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&clean_name))
                {
                    let clean_lower = clean_name.to_ascii_lowercase();
                    let orig_events: Vec<ScheduledEvent> = self
                        .events
                        .iter()
                        .filter(|e| {
                            Self::event_belongs_to_section_span(
                                e,
                                &clean_lower,
                                orig_start,
                                orig_dur,
                            )
                        })
                        .cloned()
                        .collect();

                    let total_sec_dur = orig_dur * (*count as f64);
                    new_sections.insert(clean_name, (current_offset, total_sec_dur));

                    for rep in 0..*count {
                        let rep_offset = current_offset + (rep as f64) * orig_dur;
                        for orig_evt in &orig_events {
                            let mut evt = orig_evt.clone();
                            let relative_time = orig_evt.time_in_beats - orig_start;
                            evt.time_in_beats = rep_offset + relative_time;
                            evt.params.insert(
                                String::from(crate::evaluator::PARAM_SECTION_ORIGIN),
                                serde_json::Value::String(clean_lower.clone()),
                            );
                            arranged_events.push(evt);
                        }
                    }
                    current_offset += total_sec_dur;
                }
            }

            if !arranged_events.is_empty() {
                self.events = arranged_events;
                self.recorded_sections = new_sections;
                *max_end_beat = current_offset;
            }
        }

        if !self.focused_sections.is_empty() {
            let active_spans: Vec<(String, f64, f64)> = self
                .focused_sections
                .iter()
                .filter_map(|target| {
                    let target_clean = target.trim_start_matches(['#', ':']);
                    self.recorded_sections
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(target_clean))
                        .map(|(k, &(s, d))| {
                            (k.trim_start_matches(['#', ':']).to_ascii_lowercase(), s, d)
                        })
                })
                .collect();

            if !active_spans.is_empty() {
                let min_start = active_spans
                    .iter()
                    .map(|(_, s, _)| *s)
                    .fold(f64::INFINITY, f64::min);
                let max_dur = active_spans
                    .iter()
                    .map(|(_, _, d)| *d)
                    .fold(0.0_f64, f64::max);

                self.events.retain(|e| {
                    active_spans.iter().any(|(sec_low, start, dur)| {
                        Self::event_belongs_to_section_span(e, sec_low, *start, *dur)
                    })
                });
                for e in &mut self.events {
                    e.time_in_beats -= min_start;
                }
                *max_end_beat = max_dur;
            }
        } else if let Some(ref target) = self.focused_section {
            let target_clean = target.trim_start_matches(['#', ':']);
            if let Some((sec_key, &(start_beat, dur_beats))) = self
                .recorded_sections
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(target_clean))
            {
                let sec_low = sec_key.trim_start_matches(['#', ':']).to_ascii_lowercase();
                self.events.retain(|e| {
                    Self::event_belongs_to_section_span(e, &sec_low, start_beat, dur_beats)
                });
                for e in &mut self.events {
                    e.time_in_beats -= start_beat;
                }
                *max_end_beat = dur_beats;
            }
        }
    }
}

fn resolve_clip_source_track(
    clip: &TrackClip,
    clean_sec: &str,
    clip_track_low: &str,
    sec_index: &SectionTrackIndex,
) -> String {
    clip.name
        .as_deref()
        .and_then(|cname| {
            let lower = cname.to_ascii_lowercase();
            sec_index
                .by_track_lower
                .iter()
                .find_map(|(tid, (orig_tid, _))| {
                    let stem = format!("{tid}_{clean_sec}");
                    (lower == stem
                        || (lower.starts_with(&stem)
                            && lower.as_bytes().get(stem.len()) == Some(&b'_')))
                    .then(|| orig_tid.clone())
                })
        })
        .or_else(|| {
            sec_index
                .by_track_lower
                .contains_key(clip_track_low)
                .then(|| clip.track.clone())
        })
        .or_else(|| sec_index.first_track.clone())
        .unwrap_or_else(|| clip.track.clone())
}

#[must_use]
pub(super) fn song_has_timeline_placements(song: &SongBlock) -> bool {
    song.rows.iter().any(|row| {
        matches!(
            row,
            SongRow::Section(_) | SongRow::Track(_) | SongRow::Rest(_)
        )
    })
}

pub(super) fn populate_unscheduled_song_section_fallback(
    recorded_sections: &HashMap<String, (f64, f64)>,
    base_section_by_track: &HashMap<String, SectionTrackIndex>,
    clips_by_track: &mut alloc::collections::BTreeMap<String, Vec<TrackClip>>,
    new_sections: &mut HashMap<String, (f64, f64)>,
    cursor_beat: &mut f64,
) {
    let mut ordered: Vec<(f64, String, f64)> = recorded_sections
        .iter()
        .filter_map(|(sec_name, &(orig_start, orig_dur))| {
            let clean = sec_name.trim_start_matches(['#', ':']).to_ascii_lowercase();
            let has_tracks = base_section_by_track
                .get(&clean)
                .is_some_and(|idx| !idx.tracks.is_empty());
            (has_tracks && orig_dur > BEAT_EPS).then_some((orig_start, clean, orig_dur))
        })
        .collect();
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0));

    for (_, clean_name, sec_dur) in ordered {
        let start_beat = *cursor_beat;
        let end_beat = start_beat + sec_dur;
        if let Some(sec_idx) = base_section_by_track.get(&clean_name) {
            for trk_id in &sec_idx.tracks {
                clips_by_track
                    .entry(trk_id.clone())
                    .or_default()
                    .push(TrackClip {
                        track: trk_id.clone(),
                        name: None,
                        start_beat,
                        end_beat,
                        content: SongClipContent::SectionRef(clean_name.clone()),
                        from_offset: 0.0,
                        loop_dur: None,
                        gain_db: 0.0,
                        fade_in: None,
                        fade_out: None,
                        is_muted: false,
                        is_rest: false,
                        warp: None,
                        bpm: None,
                        pitch: None,
                        is_reversed: false,
                        warp_markers: None,
                        crossfade_curve: None,
                    });
            }
        }
        new_sections.insert(clean_name, (start_beat, sec_dur));
        *cursor_beat = end_beat;
    }
}

#[must_use]
pub(super) fn pattern_has_explicit_step_length(val: &RuntimeValue) -> bool {
    match val {
        RuntimeValue::ParamLocked { base, params } => {
            params.contains_key(crate::parser::patterns::PARAM_STEP_SPAN)
                || params.contains_key("duration")
                || params.contains_key("dur")
                || pattern_has_explicit_step_length(base)
        }
        RuntimeValue::SliceTransform { duration, .. } => duration.is_some(),
        RuntimeValue::Array(items) => items.iter().any(pattern_has_explicit_step_length),
        RuntimeValue::Stochastic { options, .. } => {
            options.iter().any(pattern_has_explicit_step_length)
        }
        _ => false,
    }
}
