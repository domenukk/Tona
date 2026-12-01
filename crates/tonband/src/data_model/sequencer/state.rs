use alloc::vec::Vec;

#[cfg(feature = "bevy")]
use bevy_ecs::prelude::Resource;
#[cfg(feature = "bevy")]
use bevy_reflect::{Reflect, prelude::ReflectDefault};
use fast_rands::{Rand, StdRand};
use serde::{Deserialize, Serialize};

use super::{
    ArpMode, CvMapping, HarmonyMarker, NoteEvent, Pattern, QuantizeGrid, Scale, TrackCompingState,
};
use crate::{data_model::synth::DrumPattern, fast_math::FastMathExt};

/// Default number of tracks in a new sequencer.
pub const DEFAULT_TRACK_COUNT: usize = 16;

/// Number of pattern slots per track (`P00`–`P15`).
pub const PATTERNS_PER_TRACK: usize = 16;

/// Per-track euclidean rhythm configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct EuclideanConfig {
    /// Number of steps in the euclidean sequence (1-32).
    pub steps: u8,
    /// Number of active hits (0-steps).
    pub hits: u8,
    /// Rotation offset.
    pub offset: u8,
    /// Probability of each hit triggering (0.0-1.0).
    pub probability: f32,
    /// MIDI note number for generated hits.
    pub note: u8,
}

impl Default for EuclideanConfig {
    fn default() -> Self {
        Self {
            steps: 16,
            hits: 0,
            offset: 0,
            probability: 1.0,
            note: 60,
        }
    }
}

/// Per-track data grouping all fields that were previously stored as parallel Vecs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct TrackData {
    /// Whether this track is muted.
    #[serde(default)]
    pub muted: bool,
    /// Whether this track is soloed.
    #[serde(default)]
    pub soloed: bool,
    /// Whether this track is armed for recording.
    #[serde(default)]
    pub armed: bool,
    /// Track volume (0.0 to 1.0).
    #[serde(default = "default_volume")]
    pub volume: f32,
    /// Track pan (-1.0 to 1.0).
    #[serde(default)]
    pub pan: f32,
    /// Arpeggiator mode for this track.
    #[serde(default)]
    pub arp_mode: ArpMode,
    /// Track-level swing override (None = use pattern swing).
    #[serde(default)]
    pub swing: Option<f32>,
    /// Whether global Scale Lock and Harmony Markers quantize/transpose this track's MIDI notes.
    #[serde(default = "default_true")]
    pub melodic_scale_follow: bool,
    /// Euclidean rhythm configuration.
    #[serde(default)]
    pub euclidean: EuclideanConfig,
    /// CV1 mapping target.
    #[serde(default)]
    pub cv1_mapping: Option<CvMapping>,
    /// CV2 mapping target.
    #[serde(default)]
    pub cv2_mapping: Option<CvMapping>,
    /// Automation mode for this track.
    #[serde(default = "default_automation_mode")]
    pub automation_mode: crate::data_model::automation::AutomationMode,
    /// Comping/take state for this track.
    #[serde(default)]
    pub comping: TrackCompingState,
    /// Pattern slots for this track.
    #[serde(default = "default_track_patterns")]
    pub patterns: Vec<Pattern>,
    /// Fill pattern slots for this track.
    #[serde(default = "default_track_fill_patterns")]
    pub fill_patterns: Vec<Pattern>,
}

const fn default_volume() -> f32 {
    0.8
}

const fn default_automation_mode() -> crate::data_model::automation::AutomationMode {
    crate::data_model::automation::AutomationMode::Read
}

fn default_track_patterns() -> Vec<Pattern> {
    core::iter::repeat_with(Pattern::default)
        .take(PATTERNS_PER_TRACK)
        .collect()
}

fn default_track_fill_patterns() -> Vec<Pattern> {
    if cfg!(any(
        target_os = "none",
        all(feature = "embedded-dsp", not(test))
    )) {
        Vec::new()
    } else {
        default_track_patterns()
    }
}

impl Default for TrackData {
    fn default() -> Self {
        Self {
            muted: false,
            soloed: false,
            armed: false,
            volume: 0.8,
            pan: 0.0,
            arp_mode: ArpMode::default(),
            swing: None,
            melodic_scale_follow: true,
            euclidean: EuclideanConfig::default(),
            cv1_mapping: None,
            cv2_mapping: None,
            automation_mode: crate::data_model::automation::AutomationMode::Read,
            comping: TrackCompingState::default(),
            patterns: default_track_patterns(),
            fill_patterns: default_track_fill_patterns(),
        }
    }
}

/// Canonical alias for a sequencer track entry.
pub type SequencerTrack = TrackData;

/// State of the music sequencer.
///
/// On bare-metal targets (`target_os = "none"`), `repr(align(32))` ensures `Arc<SequencerState>`
/// propagates 32-byte alignment to `ArcInner<SequencerState>` (`288 B`) so the platform allocator
/// can pin it in internal SRAM covered by the hardware Global Exclusive Monitor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(target_os = "none", repr(align(32)))]
#[cfg_attr(feature = "bevy", derive(Reflect, Resource))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct SequencerState {
    /// Data for sequencer patterns.
    #[serde(default)]
    pub sequencer_data: SequencerData,
    /// Index of the currently playing pattern (0-15).
    #[serde(default)]
    pub current_pattern_index: usize,
    /// Next pattern to play after the current loop finishes.
    #[serde(default)]
    pub queued_pattern_index: Option<usize>,
    /// Whether song mode (pattern chaining) is enabled.
    #[serde(default)]
    pub song_mode: bool,
    /// Sequence of pattern indices for song mode.
    #[serde(default)]
    pub song_sequence: Vec<usize>,
    /// Harmony markers for each step in the song sequence.
    #[serde(default)]
    pub song_harmony: Vec<Option<HarmonyMarker>>,
    /// Current position in the song sequence.
    #[serde(default)]
    pub song_position: usize,
    /// Swing amount (0.0 to 1.0).
    #[serde(default)]
    pub swing: f32,
    /// Index of the currently active track for editing (0-15).
    #[serde(default)]
    pub active_track_index: usize,
    /// Whether probability preview mode is active.
    #[serde(default)]
    pub preview_mode: bool,
}

impl SequencerState {
    /// Switches to the specified pattern index (0-15).
    pub const fn switch_pattern(&mut self, pattern_index: usize) {
        if pattern_index < PATTERNS_PER_TRACK {
            self.current_pattern_index = pattern_index;
        }
    }

    /// Retrieves note events at a specific step and track.
    pub fn get_notes_at_step(&self, track: usize, step: usize, out_notes: &mut Vec<NoteEvent>) {
        self.sequencer_data
            .get_notes_at_step(track, step, self.current_pattern_index, out_notes);
    }

    #[must_use]
    /// Copies the pattern from the specified track.
    ///
    /// Returns `None` if `from_track` is out of bounds.
    pub fn copy_pattern(&self, from_track: usize) -> Option<Pattern> {
        self.sequencer_data
            .tracks
            .get(from_track)
            .and_then(|track| track.patterns.get(self.current_pattern_index))
            .cloned()
    }

    /// Pastes a pattern to the specified track.
    ///
    /// Returns `false` if `to_track` is out of bounds.
    pub fn paste_pattern(&mut self, to_track: usize, mut pattern: Pattern) -> bool {
        let pat_idx = self.current_pattern_index;
        if let Some(track) = self.sequencer_data.tracks.get_mut(to_track)
            && let Some(slot) = track.patterns.get_mut(pat_idx)
        {
            let old_id = core::mem::take(&mut pattern.id);
            if !old_id.is_empty() {
                pattern.parent_id = Some(old_id);
            }
            *slot = pattern;
            return true;
        }
        false
    }

    /// Resizes the number of tracks.
    pub fn resize_tracks(&mut self, count: usize) {
        self.sequencer_data.resize_tracks(count);
    }

    /// Sets the length for all patterns.
    pub fn set_global_length(&mut self, length: usize) {
        self.sequencer_data.set_global_length(length);
    }
}

impl Default for SequencerState {
    fn default() -> Self {
        Self {
            sequencer_data: SequencerData::default(),
            current_pattern_index: 0,
            queued_pattern_index: None,
            song_mode: false,
            song_sequence: alloc::vec![0, 1, 0, 2],
            song_harmony: alloc::vec![None, None, None, None],
            song_position: 0,
            swing: 0.0,
            active_track_index: 0,
            preview_mode: false,
        }
    }
}

/// Container for sequencing data.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
pub struct SequencerData {
    /// Per-track data (patterns, mute/solo/arm state, volumes, etc.).
    pub tracks: Vec<TrackData>,
    /// Global section markers (bar number, name).
    pub section_markers: Vec<(usize, alloc::string::String)>,
    /// Global scale for all patterns in this data set.
    pub scale: Scale,
    /// Global root note for scale quantization.
    pub root_note: u8,
    /// Is "Fill" mode active?
    pub fill_mode: bool,
    /// Global groove amount (0.0 to 1.0) applied to off-beat 16th notes.
    pub groove_amount: f32,
    /// Arpeggiator global enable state.
    pub arp_enabled: bool,
    /// Arpeggiator global hold (latch) state.
    pub arp_hold: bool,
    /// Quantize real-time recording to the nearest step.
    pub quantize_recording: bool,
    /// Strength of quantization (0.0 to 1.0).
    pub quantize_strength: f32,
    /// Quantization grid.
    pub quantize_grid: QuantizeGrid,
    /// Scene A snapshot.
    pub scene_a_snapshot: Option<[f32; 16]>,
    /// Scene B snapshot.
    pub scene_b_snapshot: Option<[f32; 16]>,
    /// Session snapshots (16 slots, each with 16 optional pattern indices), boxed to keep `SequencerNode <= 1,024 B`.
    #[cfg_attr(feature = "bevy", reflect(ignore))]
    pub session_snapshots: alloc::boxed::Box<[Option<[Option<usize>; 16]>; 16]>,
}

// --- Backward-compatible deserialization ---
//
// Old preset JSON used parallel Vecs (`patterns`, `muted_tracks`, `volume_tracks`, etc.)
// while the new format uses a single `tracks: Vec<TrackData>`. This custom Deserialize
// handles both formats transparently.

#[derive(Deserialize)]
struct DirectSequencerData {
    tracks: Vec<TrackData>,
    section_markers: Vec<(usize, alloc::string::String)>,
    scale: Scale,
    root_note: u8,
    fill_mode: bool,
    groove_amount: f32,
    arp_enabled: bool,
    arp_hold: bool,
    quantize_recording: bool,
    quantize_strength: f32,
    quantize_grid: QuantizeGrid,
    scene_a_snapshot: Option<[f32; 16]>,
    scene_b_snapshot: Option<[f32; 16]>,
    session_snapshots: alloc::boxed::Box<[Option<[Option<usize>; 16]>; 16]>,
}

/// Helper struct that accepts BOTH old and new fields.
#[derive(Deserialize)]
struct RawSequencerData {
    // New format field
    #[serde(default)]
    tracks: Vec<TrackData>,

    // Old format fields (parallel Vecs)
    #[serde(default)]
    patterns: Vec<Vec<Pattern>>,
    #[serde(default)]
    fill_patterns: Vec<Vec<Pattern>>,
    #[serde(default)]
    muted_tracks: Vec<bool>,
    #[serde(default)]
    soloed_tracks: Vec<bool>,
    #[serde(default)]
    armed_tracks: Vec<bool>,
    #[serde(default)]
    volume_tracks: Vec<f32>,
    #[serde(default)]
    pan_tracks: Vec<f32>,
    #[serde(default)]
    automation_modes: Vec<crate::data_model::automation::AutomationMode>,
    #[serde(default)]
    comping: Vec<TrackCompingState>,
    #[serde(default)]
    arp_modes: Vec<ArpMode>,
    #[serde(default)]
    track_swings: Vec<Option<f32>>,
    #[serde(default)]
    euclidean_steps: Vec<u8>,
    #[serde(default)]
    euclidean_hits: Vec<u8>,
    #[serde(default)]
    euclidean_offset: Vec<u8>,
    #[serde(default)]
    euclidean_probability: Vec<f32>,
    #[serde(default)]
    euclidean_notes: Vec<u8>,
    #[serde(default)]
    cv1_mappings: Vec<Option<CvMapping>>,
    #[serde(default)]
    cv2_mappings: Vec<Option<CvMapping>>,

    // Global fields (shared by both formats)
    #[serde(default)]
    section_markers: Vec<(usize, alloc::string::String)>,
    #[serde(default)]
    scale: Scale,
    #[serde(default = "default_root_note")]
    root_note: u8,
    #[serde(default)]
    fill_mode: bool,
    #[serde(default)]
    groove_amount: f32,
    #[serde(default)]
    arp_enabled: bool,
    #[serde(default)]
    arp_hold: bool,
    #[serde(default = "default_true")]
    quantize_recording: bool,
    #[serde(default = "default_f32_one")]
    quantize_strength: f32,
    #[serde(default)]
    quantize_grid: QuantizeGrid,
    #[serde(default)]
    scene_a_snapshot: Option<[f32; 16]>,
    #[serde(default)]
    scene_b_snapshot: Option<[f32; 16]>,
    #[serde(default = "default_session_snapshots")]
    session_snapshots: alloc::boxed::Box<[Option<[Option<usize>; 16]>; 16]>,
}

impl<'de> Deserialize<'de> for SequencerData {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        if !deserializer.is_human_readable() {
            let direct = DirectSequencerData::deserialize(deserializer)?;
            return Ok(Self {
                tracks: direct.tracks,
                section_markers: direct.section_markers,
                scale: direct.scale,
                root_note: direct.root_note,
                fill_mode: direct.fill_mode,
                groove_amount: direct.groove_amount,
                arp_enabled: direct.arp_enabled,
                arp_hold: direct.arp_hold,
                quantize_recording: direct.quantize_recording,
                quantize_strength: direct.quantize_strength,
                quantize_grid: direct.quantize_grid,
                scene_a_snapshot: direct.scene_a_snapshot,
                scene_b_snapshot: direct.scene_b_snapshot,
                session_snapshots: direct.session_snapshots,
            });
        }

        let raw = RawSequencerData::deserialize(deserializer)?;

        // Determine if old-format fields are present (patterns is the canonical marker).
        let has_old_format = !raw.patterns.is_empty();
        let has_new_format = !raw.tracks.is_empty()
            && raw.tracks.iter().any(|t| {
                t.patterns.iter().any(|p| !p.active_notes().is_empty()) || t.muted || t.soloed
            });

        let tracks = if has_old_format && !has_new_format {
            // Migrate from old parallel-Vec format to new TrackData format
            let track_count = raw.patterns.len();
            let track_defaults = TrackData::default();
            let euclid_defaults = EuclideanConfig::default();
            (0..track_count)
                .map(|i| TrackData {
                    muted: raw
                        .muted_tracks
                        .get(i)
                        .copied()
                        .unwrap_or(track_defaults.muted),
                    soloed: raw
                        .soloed_tracks
                        .get(i)
                        .copied()
                        .unwrap_or(track_defaults.soloed),
                    armed: raw
                        .armed_tracks
                        .get(i)
                        .copied()
                        .unwrap_or(track_defaults.armed),
                    volume: raw
                        .volume_tracks
                        .get(i)
                        .copied()
                        .unwrap_or(track_defaults.volume),
                    pan: raw.pan_tracks.get(i).copied().unwrap_or(track_defaults.pan),
                    arp_mode: raw
                        .arp_modes
                        .get(i)
                        .copied()
                        .unwrap_or(track_defaults.arp_mode),
                    swing: raw
                        .track_swings
                        .get(i)
                        .copied()
                        .unwrap_or(track_defaults.swing),
                    melodic_scale_follow: track_defaults.melodic_scale_follow,
                    euclidean: EuclideanConfig {
                        steps: raw
                            .euclidean_steps
                            .get(i)
                            .copied()
                            .unwrap_or(euclid_defaults.steps),
                        hits: raw
                            .euclidean_hits
                            .get(i)
                            .copied()
                            .unwrap_or(euclid_defaults.hits),
                        offset: raw
                            .euclidean_offset
                            .get(i)
                            .copied()
                            .unwrap_or(euclid_defaults.offset),
                        probability: raw
                            .euclidean_probability
                            .get(i)
                            .copied()
                            .unwrap_or(euclid_defaults.probability),
                        note: raw
                            .euclidean_notes
                            .get(i)
                            .copied()
                            .unwrap_or(euclid_defaults.note),
                    },
                    cv1_mapping: raw.cv1_mappings.get(i).cloned().unwrap_or(None),
                    cv2_mapping: raw.cv2_mappings.get(i).cloned().unwrap_or(None),
                    automation_mode: raw
                        .automation_modes
                        .get(i)
                        .copied()
                        .unwrap_or(track_defaults.automation_mode),
                    comping: raw
                        .comping
                        .get(i)
                        .cloned()
                        .unwrap_or_else(|| track_defaults.comping.clone()),
                    patterns: raw
                        .patterns
                        .get(i)
                        .cloned()
                        .unwrap_or_else(default_track_patterns),
                    fill_patterns: raw
                        .fill_patterns
                        .get(i)
                        .cloned()
                        .unwrap_or_else(default_track_patterns),
                })
                .collect()
        } else if has_new_format {
            raw.tracks
        } else {
            // Neither format has data — use defaults
            default_tracks()
        };

        Ok(Self {
            tracks,
            section_markers: raw.section_markers,
            scale: raw.scale,
            root_note: raw.root_note,
            fill_mode: raw.fill_mode,
            groove_amount: raw.groove_amount,
            arp_enabled: raw.arp_enabled,
            arp_hold: raw.arp_hold,
            quantize_recording: raw.quantize_recording,
            quantize_strength: raw.quantize_strength,
            quantize_grid: raw.quantize_grid,
            scene_a_snapshot: raw.scene_a_snapshot,
            scene_b_snapshot: raw.scene_b_snapshot,
            session_snapshots: raw.session_snapshots,
        })
    }
}

fn default_session_snapshots() -> alloc::boxed::Box<[Option<[Option<usize>; 16]>; 16]> {
    alloc::boxed::Box::new([const { None }; 16])
}

const fn default_true() -> bool {
    true
}

const fn default_f32_one() -> f32 {
    1.0
}

const fn default_root_note() -> u8 {
    60 // Middle C
}

fn default_tracks() -> Vec<TrackData> {
    core::iter::repeat_with(TrackData::default)
        .take(DEFAULT_TRACK_COUNT)
        .collect()
}

impl SequencerData {
    /// Returns the number of tracks.
    #[must_use]
    pub const fn track_count(&self) -> usize {
        self.tracks.len()
    }

    /// Randomizes notes in the current pattern.
    pub fn randomize(&mut self, current_pattern: usize, rng: &mut StdRand) {
        const BASE_MIDI_NOTE_C4: u8 = 60;
        const RANDOM_NOTE_SPAN: u64 = 10;
        for track in &mut self.tracks {
            let Some(pat) = track.patterns.get_mut(current_pattern) else {
                continue;
            };
            pat.clear();
            for _ in 0..8 {
                let step = ((rng.next() % 3200) as f32 / 100.0).fast_floor();
                let note_offset = (rng.next() % RANDOM_NOTE_SPAN) as u8;
                let note_index = usize::from(note_offset);
                let velocity = (rng.next() as f64 / u64::MAX as f64) as f32 * 0.5 + 0.5;
                pat.add_note(NoteEvent {
                    step,
                    note: BASE_MIDI_NOTE_C4.saturating_add(note_offset),
                    note_index,
                    duration: 1.0,
                    velocity,
                    probability: 1.0,
                    nudge: 0.0,
                    ratchet: 1,
                    ..Default::default()
                });
            }
        }
    }

    /// Clears the current pattern.
    pub fn clear(&mut self, current_pattern: usize) {
        for track in &mut self.tracks {
            if let Some(pat) = track.patterns.get_mut(current_pattern) {
                pat.clear();
            }
        }
    }

    /// Loads a preset pattern.
    pub fn load_preset(
        &mut self,
        current_pattern: usize,
        pattern_type: DrumPattern,
        rng: &mut StdRand,
    ) {
        const BASE_MIDI_NOTE_C4: u8 = 60;
        self.clear(current_pattern);

        match pattern_type {
            DrumPattern::Techno => {
                self.add_drum_hits(0, current_pattern, &[0.0, 4.0, 8.0, 12.0], 36, 1.0);
                self.add_drum_hits(1, current_pattern, &[4.0, 12.0], 38, 0.9);
                self.add_drum_hits(2, current_pattern, &[2.0, 6.0, 10.0, 14.0], 42, 0.7);
                // Lead melody
                if let Some(pat) = self
                    .tracks
                    .get_mut(7)
                    .and_then(|t| t.patterns.get_mut(current_pattern))
                {
                    for (step, semitone_offset) in [
                        (0.0, 0_u8),
                        (2.0, 3_u8),
                        (4.0, 7_u8),
                        (6.0, 10_u8),
                        (8.0, 12_u8),
                        (10.0, 10_u8),
                        (12.0, 7_u8),
                        (14.0, 3_u8),
                    ] {
                        pat.add_note(NoteEvent {
                            step,
                            note: BASE_MIDI_NOTE_C4.saturating_add(semitone_offset),
                            note_index: usize::from(semitone_offset),
                            duration: 1.0,
                            velocity: 0.8,
                            ..Default::default()
                        });
                    }
                }
            }
            DrumPattern::HipHop => {
                self.add_drum_hits(0, current_pattern, &[0.0, 7.0, 10.0], 36, 0.95);
                self.add_drum_hits(1, current_pattern, &[4.0, 12.0], 38, 1.0);
                let hat_steps: Vec<f32> = (0..32).step_by(2).map(|i| i as f32).collect();
                if let Some(pat) = self
                    .tracks
                    .get_mut(2)
                    .and_then(|t| t.patterns.get_mut(current_pattern))
                {
                    for &step in &hat_steps {
                        let vel = if (step as u32).is_multiple_of(4) {
                            0.8
                        } else {
                            0.5
                        };
                        pat.add_note(NoteEvent {
                            step,
                            note: 42,
                            note_index: 0,
                            duration: 1.0,
                            velocity: vel,
                            ..Default::default()
                        });
                    }
                }
            }
            DrumPattern::DnB => {
                self.add_drum_hits(0, current_pattern, &[0.0, 10.0], 36, 1.0);
                self.add_drum_hits(1, current_pattern, &[4.0, 12.0], 38, 0.95);
                if let Some(pat) = self
                    .tracks
                    .get_mut(2)
                    .and_then(|t| t.patterns.get_mut(current_pattern))
                {
                    for i in 0..32 {
                        if i % 2 == 0 || (rng.next() % 100) < 30 {
                            let vel = if i % 4 == 0 { 0.8 } else { 0.4 };
                            pat.add_note(NoteEvent {
                                step: i as f32,
                                note: 42,
                                note_index: 0,
                                duration: 1.0,
                                velocity: vel,
                                ..Default::default()
                            });
                        }
                    }
                }
            }
        }
    }

    /// Adds drum hits at the given steps on a specific track.
    fn add_drum_hits(
        &mut self,
        track: usize,
        pattern: usize,
        steps: &[f32],
        note: u8,
        velocity: f32,
    ) {
        let Some(pat) = self
            .tracks
            .get_mut(track)
            .and_then(|t| t.patterns.get_mut(pattern))
        else {
            return;
        };
        for &step in steps {
            pat.add_note(NoteEvent {
                step,
                note,
                note_index: 0,
                duration: 1.0,
                velocity,
                ..Default::default()
            });
        }
    }

    /// Resizes the number of tracks.
    pub fn resize_tracks(&mut self, count: usize) {
        let current = self.tracks.len();
        if count == current {
            return;
        }

        if count > current {
            // Use existing pattern length or default
            let length = self
                .tracks
                .first()
                .and_then(|t| t.patterns.first())
                .map_or(32, |p| p.length);

            for _ in current..count {
                let mut track = TrackData::default();
                // Match pattern lengths to existing tracks
                for pat in &mut track.patterns {
                    pat.length = length;
                }
                for pat in &mut track.fill_patterns {
                    pat.length = length;
                }
                self.tracks.push(track);
            }
        } else {
            self.tracks.truncate(count);
        }
    }

    /// Sets the length for all patterns.
    pub fn set_global_length(&mut self, length: usize) {
        for track in &mut self.tracks {
            for pattern in &mut track.patterns {
                pattern.length = length;
            }
        }
    }

    /// Retrieves note events at a specific step, track and pattern.
    pub fn get_notes_at_step(
        &self,
        track: usize,
        step: usize,
        current_pattern: usize,
        out_notes: &mut Vec<NoteEvent>,
    ) {
        let Some(track_data) = self.tracks.get(track) else {
            return;
        };
        let pattern_opt = if self.fill_mode {
            track_data.fill_patterns.get(current_pattern)
        } else {
            track_data.patterns.get(current_pattern)
        };
        let Some(pattern) = pattern_opt else {
            return;
        };
        out_notes.extend(
            pattern
                .active_notes()
                .iter()
                .filter(|n| n.step.fast_floor() as usize == step)
                .cloned(),
        );
    }

    /// Derives and assigns a 4-character Pattern DNA name from a filename or preset string, handling collision deduplication.
    pub fn ensure_pattern_dna(&mut self, track: usize, pattern_idx: usize, source_name: &str) {
        let Some(track_data) = self.tracks.get(track) else {
            return;
        };
        if pattern_idx >= track_data.patterns.len() {
            return;
        }

        let current_name = &track_data.patterns[pattern_idx].name;
        if !current_name.is_empty()
            && current_name != "PAT"
            && !track_data.patterns[pattern_idx].id.is_empty()
        {
            return;
        }

        let base_dna = self.derive_base_dna(track, pattern_idx, source_name);
        let final_dna =
            Self::deduplicate_dna_name(&self.tracks[track].patterns, pattern_idx, &base_dna);
        let color = Self::generate_dna_color(&final_dna);

        let target_pattern = &mut self.tracks[track].patterns[pattern_idx];
        target_pattern.name = final_dna.clone().into();
        target_pattern.color = color;

        if target_pattern.id.is_empty() {
            target_pattern.id = alloc::format!("T{track}_{final_dna}").into();
        }
    }

    /// Derives a base DNA name (up to 4 chars) from the source filename or pattern content.
    fn derive_base_dna(
        &self,
        track: usize,
        pattern_idx: usize,
        source_name: &str,
    ) -> alloc::string::String {
        let mut base_dna = alloc::string::String::new();

        let clean_source = source_name
            .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
            .trim();
        let without_ext = clean_source.split('.').next().unwrap_or(clean_source);
        let mut tokens = without_ext.split(['_', '-', ' ']);
        if let Some(first_token) = tokens.find(|t| !t.is_empty()) {
            let mut chars = first_token.chars();
            for _ in 0..4 {
                if let Some(c) = chars.next() {
                    base_dna.push(c.to_ascii_uppercase());
                } else {
                    break;
                }
            }
        }

        if base_dna.is_empty() {
            let notes = self.tracks[track].patterns[pattern_idx].active_notes();
            let low_notes = notes.iter().filter(|n| n.note < 48).count();
            if !notes.is_empty() && low_notes > notes.len() / 2 {
                base_dna = alloc::string::String::from("DRUM");
            } else {
                base_dna = alloc::string::String::from("PAT");
            }
        }

        if let Some((idx, _)) = base_dna.char_indices().nth(4) {
            base_dna.truncate(idx);
        }
        base_dna
    }

    /// Ensures the DNA name is unique among sibling patterns by appending a numeric suffix.
    fn deduplicate_dna_name(
        patterns: &[crate::data_model::sequencer::Pattern],
        pattern_idx: usize,
        base_dna: &str,
    ) -> alloc::string::String {
        let mut final_dna = alloc::string::String::from(base_dna);
        let mut variant_num = 1;

        loop {
            let collision = patterns
                .iter()
                .enumerate()
                .any(|(p_idx, pat)| p_idx != pattern_idx && pat.name == final_dna);
            if !collision {
                break;
            }
            variant_num += 1;
            let num_str = alloc::format!("{variant_num}");
            let take_chars = 4_usize.saturating_sub(num_str.len());
            let mut substr: alloc::string::String = base_dna.chars().take(take_chars).collect();
            substr.push_str(&num_str);
            final_dna = substr;
        }

        final_dna
    }

    /// Generates a deterministic color from the DNA name characters.
    fn generate_dna_color(dna: &str) -> [u8; 3] {
        let mut r = 50_u8;
        let mut g = 50_u8;
        let mut b = 50_u8;
        if let Some(c) = dna.chars().next() {
            r = ((c as u32).wrapping_mul(43) % 155 + 60) as u8;
        }
        if let Some(c) = dna.chars().nth(1) {
            g = ((c as u32).wrapping_mul(67) % 155 + 60) as u8;
        }
        if let Some(c) = dna.chars().nth(2) {
            b = ((c as u32).wrapping_mul(89) % 155 + 60) as u8;
        }
        if let Some(c) = dna.chars().nth(3) {
            let shade = ((c as u32).wrapping_mul(17) % 40) as u8;
            r = r.saturating_add(shade);
            g = g.saturating_add(shade);
            b = b.saturating_add(shade);
        }
        [r, g, b]
    }
}

impl Default for SequencerData {
    fn default() -> Self {
        Self {
            tracks: default_tracks(),
            section_markers: Vec::new(),
            scale: Scale::default(),
            root_note: default_root_note(),
            fill_mode: false,
            groove_amount: 0.0,
            arp_enabled: false,
            arp_hold: false,
            quantize_recording: true,
            quantize_strength: 1.0,
            quantize_grid: QuantizeGrid::default(),
            scene_a_snapshot: None,
            scene_b_snapshot: None,
            session_snapshots: default_session_snapshots(),
        }
    }
}
crate::impl_node_state!(SequencerState, "Universal Sequencer");
crate::impl_node_state!((), "EmptyState");
