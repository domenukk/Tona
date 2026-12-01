//! Core zero-allocation data types, enums, and status DTOs for [`super::LiveSessionLauncher`] (`M39.7`).

use alloc::{string::String, vec::Vec};

use audio_engine::graph::NodeId;
use serde::{Deserialize, Serialize};

use super::{BEAT_EPSILON, MAX_CHORD_NOTES};
use crate::evaluator::live::FollowAction;

/// Launch quantization grid for Live Session clip and scene triggers (`SPEC.md` §16.1, `M39.7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchQuantization {
    /// Trigger immediately (`0` beats).
    None,
    /// Quantize to the next 16th note (`0.25` beats).
    Sixteenth,
    /// Quantize to the next 8th note (`0.5` beats).
    Eighth,
    /// Quantize to the next quarter-note beat (`1.0` beat).
    Quarter,
    /// Quantize to the next half-note (`2.0` beats).
    Half,
    /// Quantize to the next bar boundary (`1bar`, default).
    #[default]
    Bar1,
    /// Quantize to the next 2-bar boundary (`2bars`).
    Bar2,
    /// Quantize to the next 4-bar boundary (`4bars`).
    Bar4,
}

impl LaunchQuantization {
    /// Returns the quantization grid interval in beats for the given meter (`beats_per_bar`).
    #[must_use]
    pub fn beats_for_meter(self, beats_per_bar: f64) -> f64 {
        let bpb = if beats_per_bar > 0.0 {
            beats_per_bar
        } else {
            4.0
        };
        match self {
            Self::None => 0.0,
            Self::Sixteenth => 0.25,
            Self::Eighth => 0.5,
            Self::Quarter => 1.0,
            Self::Half => 2.0,
            Self::Bar1 => bpb,
            Self::Bar2 => 2.0 * bpb,
            Self::Bar4 => 4.0 * bpb,
        }
    }

    /// Parses a UI or `Tona` launch quantization token (`"0"`, `"none"`, `"1/16"`, `"1/4"`,
    /// `"1/2"`, `"1bar"`, `"2bars"`, `"4bars"`).
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.is_empty()
            || lower == "0"
            || lower == "none"
            || lower == "immediate"
            || lower.starts_with("0beat")
            || lower.starts_with("0.beat")
            || lower.starts_with("0bar")
        {
            return Self::None;
        }
        if lower == "1/16" || lower == "0.25beats" {
            return Self::Sixteenth;
        }
        if lower == "1/8" || lower == "0.5beats" {
            return Self::Eighth;
        }
        if lower == "1/4" || lower == "1beat" || lower == "1.beat" || lower == "1 beat" {
            return Self::Quarter;
        }
        if lower == "1/2" || lower == "2beats" || lower == "2.beats" || lower == "2 beats" {
            return Self::Half;
        }
        if lower.contains("4bar") || lower.contains("4.bar") || lower.contains("4 bar") {
            return Self::Bar4;
        }
        if lower.contains("2bar") || lower.contains("2.bar") || lower.contains("2 bar") {
            return Self::Bar2;
        }
        Self::Bar1
    }

    /// Converts an explicit beat interval into the closest [`LaunchQuantization`].
    #[must_use]
    pub fn from_beats(beats: f64, beats_per_bar: f64) -> Self {
        let bpb = if beats_per_bar > 0.0 {
            beats_per_bar
        } else {
            4.0
        };
        if !beats.is_finite() || beats <= BEAT_EPSILON {
            Self::None
        } else if beats <= 0.375 {
            Self::Sixteenth
        } else if beats <= 0.75 {
            Self::Eighth
        } else if beats <= 1.5 {
            Self::Quarter
        } else if beats < bpb * 0.75 {
            Self::Half
        } else if beats < bpb * 1.5 {
            Self::Bar1
        } else if beats < bpb * 3.0 {
            Self::Bar2
        } else {
            Self::Bar4
        }
    }

    /// Computes the next quantized beat boundary at or after `current_beat`.
    #[must_use]
    pub fn next_boundary(self, current_beat: f64, beats_per_bar: f64) -> f64 {
        let q = self.beats_for_meter(beats_per_bar);
        let beat = current_beat.max(0.0);
        if q <= BEAT_EPSILON {
            return beat;
        }
        let rem = beat % q;
        if rem <= BEAT_EPSILON || (q - rem) <= BEAT_EPSILON {
            beat
        } else {
            beat + (q - rem)
        }
    }
}

/// Zero-allocation copyable follow action used on the real-time audio thread (`M39.7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RtFollowAction {
    /// Advance to the next section index in declaration order.
    Next,
    /// Repeat the active section indefinitely.
    #[default]
    Repeat,
    /// Pick a section pseudo-randomly via deterministic `fast_rands` RNG.
    Random,
    /// Jump to section index `0`.
    First,
    /// Jump to a specific resolved section index.
    Section(usize),
    /// Stop this track cleanly.
    Stop,
    /// Return this track to the `song { }` arrangement timeline.
    Back,
}

impl RtFollowAction {
    /// Resolves a domain [`FollowAction`] against pre-indexed [`SessionSectionDef`]s off the RT thread.
    #[must_use]
    pub fn resolve(action: &FollowAction, sections: &[SessionSectionDef]) -> Self {
        match action {
            FollowAction::Next => Self::Next,
            FollowAction::Repeat => Self::Repeat,
            FollowAction::Random => Self::Random,
            FollowAction::First => Self::First,
            FollowAction::Stop => Self::Stop,
            FollowAction::Back => Self::Back,
            FollowAction::Section(name) => {
                let clean = name.trim().trim_start_matches('#');
                sections
                    .iter()
                    .position(|s| s.name.eq_ignore_ascii_case(clean))
                    .map_or(Self::Repeat, Self::Section)
            }
        }
    }

    /// Formats this resolved action into its canonical wire/script target string (off-RT).
    #[must_use]
    pub fn to_wire_target(self, sections: &[SessionSectionDef]) -> String {
        match self {
            Self::Next => String::from("next"),
            Self::Repeat => String::from("repeat"),
            Self::Random => String::from("random"),
            Self::First => String::from("first"),
            Self::Stop => String::from("stop"),
            Self::Back => String::from("back"),
            Self::Section(idx) => sections
                .get(idx)
                .map_or_else(|| String::from("repeat"), |s| alloc::format!("#{}", s.name)),
        }
    }
}

/// Independent per-track playback state in the Live Session launcher (`M39.7`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionTrackSlotState {
    /// Track follows the `song { }` arrangement timeline normally.
    Arrangement,
    /// Track is independently looping/playing a specific section clip.
    PlayingClip {
        section_idx: usize,
        local_beat: f64,
        loop_len_beats: f64,
        next_clip_event_idx: usize,
        completed_repeats: u32,
        follow_action: RtFollowAction,
        follow_bars: u32,
    },
    /// Track has a clip queued for launch at `launch_at_beat`.
    QueuedClip {
        section_idx: usize,
        launch_at_beat: f64,
        loop_len_beats: f64,
        follow_action: RtFollowAction,
        follow_bars: u32,
        continue_arrangement_until_launch: bool,
    },
    /// Track is explicitly stopped in Session View (silenced while sibling tracks keep playing).
    Stopped,
}

/// Quantized pending state transition scheduled for a track at an exact beat boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PendingTrackTransition {
    /// Launch `section_idx` at `launch_at_beat`.
    LaunchClip {
        section_idx: usize,
        launch_at_beat: f64,
        loop_len_beats: f64,
        follow_action: RtFollowAction,
        follow_bars: u32,
    },
    /// Stop this track at `stop_at_beat`.
    Stop { stop_at_beat: f64 },
    /// Return this track to `song { }` arrangement at `at_beat`.
    ReturnToArrangement { at_beat: f64 },
}

/// Parameter bundle for activating a clip on a specific track without excessive arguments.
#[derive(Debug, Clone, Copy)]
pub(super) struct ClipActivationParams {
    pub track_idx: usize,
    pub section_idx: usize,
    pub loop_len_beats: f64,
    pub follow_action: RtFollowAction,
    pub follow_bars: u32,
    pub at_beat: f64,
    pub timing: u32,
}

/// Zero-allocation pre-resolved MIDI event payload stored inside a session clip cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PreResolvedClipEventKind {
    NoteOn {
        midi: u8,
        velocity: f32,
        bend: f32,
        sample_offset_norm: f32,
        has_sample_offset: bool,
    },
    NoteOff {
        midi: u8,
    },
    ChordOn {
        notes: [u8; MAX_CHORD_NOTES],
        count: u8,
        velocity: f32,
    },
    ChordOff {
        notes: [u8; MAX_CHORD_NOTES],
        count: u8,
    },
}

/// Pre-resolved event timestamped relative to clip start (`local_beat`) or arrangement start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SessionClipEvent {
    pub local_beat: f64,
    pub kind: PreResolvedClipEventKind,
}

/// Pre-indexed scene/section metadata inside [`super::LiveSessionLauncher`].
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSectionDef {
    pub index: usize,
    pub name: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub follow_action: RtFollowAction,
    pub follow_repeats: u32,
}

/// Per-track independent slot controller and pre-resolved clip event banks.
#[derive(Debug, Clone)]
pub struct SessionTrackSlot {
    pub track_name: String,
    pub node_id: NodeId,
    pub is_sampler: bool,
    pub is_drum: bool,
    pub state: SessionTrackSlotState,
    pub pending: Option<PendingTrackTransition>,
    pub arrangement_events: Vec<SessionClipEvent>,
    pub arrangement_cursor: usize,
    pub section_clips: Vec<Vec<SessionClipEvent>>,
    /// Per-cell `(section_idx -> (RtFollowAction, repeats))` overrides independent of sibling tracks (`M40.5`).
    pub cell_follow_overrides: Vec<Option<(RtFollowAction, u32)>>,
}

/// Canonical per-cell `(section_name, track_id)` follow-action descriptor persisted in `live { }` (`M40.5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellFollowActionSpec {
    pub section_name: String,
    pub track_id: String,
    pub action: String,
    pub repeats: u32,
}

/// Captured live performance span recorded while Session Record is armed (`SPEC.md` §16.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRecordingSpan {
    pub track_name: String,
    pub section_name: String,
    pub start_beat: f64,
    pub duration_beats: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct OpenRecordedSpan {
    pub track_idx: usize,
    pub section_idx: usize,
    pub start_beat: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RtRecordedSpan {
    pub track_idx: usize,
    pub section_idx: usize,
    pub start_beat: f64,
    pub duration_beats: f64,
}

/// Serializable status snapshot of a single track in the Live Session launcher.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionTrackStatusDto {
    pub track_name: String,
    pub mode: String,
    pub active_section_idx: Option<usize>,
    pub active_section_name: Option<String>,
    pub queued_section_idx: Option<usize>,
    pub queued_section_name: Option<String>,
    pub local_beat: f64,
    pub loop_len_beats: f64,
}

/// Serializable status snapshot of the entire Live Session launcher.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionLauncherStatusDto {
    pub quantize_beats: f64,
    pub has_overrides: bool,
    pub recording_armed: bool,
    pub tracks: Vec<SessionTrackStatusDto>,
    #[serde(default)]
    pub cell_follow_actions: Vec<CellFollowActionSpec>,
}
