//! Symbolic view of a compiled song for the listening report: every part's sounding notes.
//!
//! Notes come straight from the compiled event list (what the engine will play), so the report
//! can say which part plays what, where, how loud and in which register without listening.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    stem_export::{
        FALLBACK_EVENT_DURATION_BEATS, FALLBACK_EVENT_VELOCITY, StemCategory,
        classify_generator_tracks, extract_event_midis, is_note_trigger_event,
    },
    types::{
        CompiledGraph,
        constants::{PARAM_DURATION_BEATS, PARAM_PITCH, PARAM_VELOCITY},
    },
};

/// Module of continuous noise generators (risers, sweeps, impacts).
const MODULE_NOISE: &str = "Noise";
/// Smallest and largest `pitch:` value treated as a playback frequency ratio.
const PITCH_RATIO_RANGE: core::ops::RangeInclusive<f64> = 0.125..=8.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;

/// What a part does in the arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartRole {
    Drums,
    Bass,
    Harmony,
    Melody,
    Effects,
}

impl PartRole {
    /// Lowercase label used in reports.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Drums => "drums",
            Self::Bass => "bass",
            Self::Harmony => "harmony",
            Self::Melody => "melody",
            Self::Effects => "fx",
        }
    }

    /// True for parts with meaningful pitch (bass, harmony, melody).
    #[must_use]
    pub const fn is_pitched(self) -> bool {
        matches!(self, Self::Bass | Self::Harmony | Self::Melody)
    }

    const fn from_category(category: StemCategory) -> Self {
        match category {
            StemCategory::Drums => Self::Drums,
            StemCategory::Bass => Self::Bass,
            StemCategory::Pads => Self::Harmony,
            StemCategory::Melody => Self::Melody,
        }
    }
}

/// One sounding note.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SongNote {
    pub start_beat: f64,
    pub end_beat: f64,
    /// Sounding pitch (MIDI note number after the part's `pitch:` ratio).
    pub midi: f32,
    pub velocity: f32,
}

impl SongNote {
    /// Overlap of two notes in beats (0 when they do not overlap).
    #[must_use]
    pub fn overlap_beats(&self, other: &Self) -> f64 {
        (self.end_beat.min(other.end_beat) - self.start_beat.max(other.start_beat)).max(0.0)
    }
}

/// A generator part and its notes, sorted by start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartNotes {
    pub id: String,
    pub module: String,
    pub role: PartRole,
    /// Semitones added by the part's `pitch:` ratio (e.g. -12 for `pitch: 0.5`).
    pub transpose_semitones: f32,
    pub notes: Vec<SongNote>,
}

impl PartNotes {
    /// Notes starting in `[start_beat, end_beat)`.
    pub fn notes_starting_in(
        &self,
        start_beat: f64,
        end_beat: f64,
    ) -> impl Iterator<Item = &SongNote> {
        self.notes
            .iter()
            .filter(move |note| note.start_beat >= start_beat && note.start_beat < end_beat)
    }

    /// True when the part sounds anywhere in `[start_beat, end_beat)`.
    #[must_use]
    pub fn sounds_in(&self, start_beat: f64, end_beat: f64) -> bool {
        let continuous_generator = self.role == PartRole::Effects && self.notes.is_empty();
        continuous_generator
            || self
                .notes
                .iter()
                .any(|note| note.start_beat < end_beat && note.end_beat > start_beat)
    }
}

impl PartNotes {
    /// Fast necessary condition for at least three qualifying notes overlapping within a single
    /// beat window of length `beat_len` inside `[sec_start, sec_end)` (`M40.8`).
    #[must_use]
    pub fn can_form_triad_in(&self, sec_start: f64, sec_end: f64, beat_len: f64) -> bool {
        const MIN_TRIAD_NOTES: usize = 3;
        const MIN_OVERLAP: f64 = 0.02;
        const MIN_VEL: f32 = 0.2;
        if self.notes.len() < MIN_TRIAD_NOTES {
            return false;
        }
        let end_idx = self
            .notes
            .partition_point(|n| n.start_beat < sec_end - MIN_OVERLAP);
        if end_idx < MIN_TRIAD_NOTES {
            return false;
        }
        let mut top_two_ends: [f64; 2] = [f64::NEG_INFINITY; 2];
        for n in &self.notes[..end_idx] {
            if n.velocity < MIN_VEL || n.end_beat <= sec_start + MIN_OVERLAP {
                continue;
            }
            let win_start = n.start_beat.max(sec_start) - beat_len + MIN_OVERLAP;
            if top_two_ends[0] > win_start && top_two_ends[1] > win_start {
                return true;
            }
            let end = n.end_beat;
            if end >= top_two_ends[0] {
                top_two_ends[1] = top_two_ends[0];
                top_two_ends[0] = end;
            } else if end > top_two_ends[1] {
                top_two_ends[1] = end;
            }
        }
        false
    }
}

/// Pitched generator parts of `graph` (`Bass`, `Harmony`, `Melody`) with sounding notes (`M40.8`).
#[must_use]
pub fn extract_pitched_parts(graph: &CompiledGraph) -> Vec<PartNotes> {
    extract_parts_inner(graph, true)
}

/// Every generator part of `graph` with its sounding notes, in classification order.
#[must_use]
pub fn extract_parts(graph: &CompiledGraph) -> Vec<PartNotes> {
    extract_parts_inner(graph, false)
}

fn extract_parts_inner(graph: &CompiledGraph, pitched_only: bool) -> Vec<PartNotes> {
    let descriptors = classify_generator_tracks(graph);
    if descriptors.is_empty() {
        return Vec::new();
    }
    let mut classified = Vec::with_capacity(descriptors.len());
    for descriptor in descriptors {
        let role = if descriptor.module_type == MODULE_NOISE {
            PartRole::Effects
        } else {
            PartRole::from_category(descriptor.category)
        };
        if pitched_only && !role.is_pitched() {
            continue;
        }
        let transpose_semitones = if role.is_pitched() {
            pitch_ratio_semitones(graph, &descriptor.track_id)
        } else {
            0.0
        };
        classified.push((descriptor, role, transpose_semitones));
    }
    let mut buckets: Vec<Vec<SongNote>> = (0..classified.len()).map(|_| Vec::new()).collect();
    {
        let mut index_by_track: hashbrown::HashMap<&str, usize> =
            hashbrown::HashMap::with_capacity(classified.len());
        for (idx, (descriptor, _, _)) in classified.iter().enumerate() {
            index_by_track.insert(descriptor.track_id.as_str(), idx);
        }
        for event in &graph.events {
            if !is_note_trigger_event(&event.event_type) {
                continue;
            }
            let Some(&idx) = index_by_track.get(event.target_id.as_str()) else {
                continue;
            };
            let transpose = classified[idx].2;
            push_event_song_notes(event, transpose, &mut buckets[idx]);
        }
    }

    classified
        .into_iter()
        .zip(buckets)
        .map(|((descriptor, mut role, transpose_semitones), mut notes)| {
            notes.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            if role == PartRole::Melody && is_polyphonic_harmony_part(&descriptor.track_id, &notes)
            {
                role = PartRole::Harmony;
            }
            PartNotes {
                id: descriptor.track_id,
                module: descriptor.module_type,
                role,
                transpose_semitones,
                notes,
            }
        })
        .collect()
}

fn is_polyphonic_harmony_part(track_id: &str, notes: &[SongNote]) -> bool {
    const CHORD_SIMULTANEITY_EPS_BEATS: f64 = 1e-3;
    const MIN_CHORD_VOICE_COUNT: usize = 3;

    let lower = track_id.to_ascii_lowercase();
    if ["chord", "stab", "throw", "comp"]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        return true;
    }
    if ["lead", "melody", "hook", "solo", "vox", "vocal"]
        .iter()
        .any(|kw| lower.contains(kw))
        || notes.len() < MIN_CHORD_VOICE_COUNT
    {
        return false;
    }
    // `notes` is sorted in ascending `start_beat` order: slide `[left..right)` in O(N) time.
    let mut left = 0usize;
    let mut right = 0usize;
    let mut chord_notes = 0usize;
    for note in notes {
        while left < notes.len()
            && note.start_beat - notes[left].start_beat >= CHORD_SIMULTANEITY_EPS_BEATS
        {
            left += 1;
        }
        while right < notes.len()
            && notes[right].start_beat - note.start_beat < CHORD_SIMULTANEITY_EPS_BEATS
        {
            right += 1;
        }
        if right.saturating_sub(left) >= MIN_CHORD_VOICE_COUNT {
            chord_notes += 1;
        }
    }
    chord_notes * 2 >= notes.len()
}

fn pitch_ratio_semitones(graph: &CompiledGraph, track_id: &str) -> f32 {
    graph
        .nodes
        .get(track_id)
        .and_then(|node| node.params.get(PARAM_PITCH))
        .and_then(serde_json::Value::as_f64)
        .filter(|ratio| PITCH_RATIO_RANGE.contains(ratio))
        .map_or(0.0, |ratio| (SEMITONES_PER_OCTAVE * ratio.log2()) as f32)
}

fn push_event_song_notes(
    event: &crate::types::ScheduledEvent,
    transpose: f32,
    notes: &mut Vec<SongNote>,
) {
    let number = |key: &str, fallback: f64| {
        event
            .params
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(fallback)
    };
    let duration = number(PARAM_DURATION_BEATS, FALLBACK_EVENT_DURATION_BEATS).max(0.0);
    let velocity = number(PARAM_VELOCITY, FALLBACK_EVENT_VELOCITY) as f32;
    for midi in extract_event_midis(event) {
        notes.push(SongNote {
            start_beat: event.time_in_beats,
            end_beat: event.time_in_beats + duration,
            midi: f32::from(midi) + transpose,
            velocity,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r"
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 3000hz)
body = PolySynth(waveform: #saw, pitch: 0.5)
kick = Drum(#kick)
lead > out
body > out
kick > out
#main 1bar {
    lead [A4:4@0.9 C5:4@0.5 _:8].vel(1.0)
    body [A4:4@0.9 _:12].vel(1.0)
    kick [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
";

    fn parts() -> Vec<PartNotes> {
        let graph = crate::compile(SCRIPT).graph.expect("test script compiles");
        extract_parts(&graph)
    }

    #[test]
    fn notes_carry_pitch_velocity_and_timing() {
        let parts = parts();
        let lead = parts.iter().find(|p| p.id == "lead").expect("lead part");
        assert_eq!(lead.role, PartRole::Melody);
        let pitches: Vec<f32> = lead.notes.iter().map(|n| n.midi).collect();
        assert_eq!(pitches, [69.0, 72.0]);
        assert!((lead.notes[1].velocity - 0.5).abs() < 1e-6);
        assert!(lead.notes[1].start_beat > lead.notes[0].start_beat);
    }

    #[test]
    fn pitch_ratio_transposes_sounding_notes() {
        let parts = parts();
        let body = parts.iter().find(|p| p.id == "body").expect("body part");
        assert!((body.transpose_semitones + 12.0).abs() < 1e-4);
        assert!(
            (body.notes[0].midi - 57.0).abs() < 1e-4,
            "A4 an octave down is A3"
        );
    }

    #[test]
    fn drums_are_not_transposed() {
        let parts = parts();
        let kick = parts.iter().find(|p| p.id == "kick").expect("kick part");
        assert_eq!(kick.role, PartRole::Drums);
        assert!(kick.transpose_semitones.abs() < f32::EPSILON);
        assert!(!kick.notes.is_empty(), "expected non-empty");
    }
}
