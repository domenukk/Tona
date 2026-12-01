use audio_engine::data_model::{
    arranger::PitchCurve,
    sequencer::{CompLane, TrackCompingState},
};
use bevy::prelude::*;
use vut::theme::ThemeTokens;

/// Time-Stretch Algorithms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect, Default)]
pub enum TimeStretchAlgorithm {
    #[default]
    Beats,
    Tones,
    RePitch,
}

/// Tools available in the arrangement timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect, Default)]
pub enum TimelineTool {
    #[default]
    Pointer,
    Scissors,
    Quantize,
    Crossfade,
}

/// A marker for time-stretching audio.
#[derive(Debug, Clone, PartialEq, Reflect)]
pub struct WarpMarker {
    /// Beat position relative to the start of the clip.
    pub beat: f64,
}

/// Represents a clip in the arrangement timeline.
#[derive(Debug, Clone, PartialEq, Reflect, Default)]
#[reflect(Default)]
pub struct TimelineClip {
    /// Index of the track this clip belongs to.
    pub track_index: usize,
    /// Index of the lane within the track.
    pub lane_index: usize,
    /// Start time in beats.
    pub start_beat: f64,
    /// Duration in beats.
    pub duration_beats: f64,
    /// Fade in duration in beats.
    pub fade_in: f64,
    /// Fade out duration in beats.
    pub fade_out: f64,
    /// Name of the clip.
    pub name: String,
    /// Color of the clip in the UI.
    pub color: Color,
    /// File path of the audio sample.
    pub file_path: String,
    /// Whether the clip is reversed.
    pub is_reversed: bool,
    /// Warp markers for time-stretching.
    pub warp_markers: Vec<WarpMarker>,
    /// Time-stretch algorithm.
    pub stretch_algorithm: TimeStretchAlgorithm,
    /// Pitch curve for manual editing.
    pub pitch_curve: Option<PitchCurve>,
}

/// Record modes for automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect, Default)]
pub enum AutomationRecordMode {
    #[default]
    Read,
    Touch,
    Latch,
    Write,
}

/// Metadata for a track in the timeline.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(Default)]
pub struct TimelineTrackMetadata {
    pub name: String,
    pub is_expanded: bool,
    pub is_recording: bool,
    pub is_automation_expanded: bool,
    pub is_frozen: bool,
    pub height: f32,
    pub target_height: f32,
    pub color: Color,
    #[reflect(ignore)]
    pub comp_lanes: Vec<CompLane>,
    pub automation_mode: AutomationRecordMode,
    pub is_automation_armed: bool,
}

impl Default for TimelineTrackMetadata {
    fn default() -> Self {
        Self {
            name: String::from("New Track"),
            is_expanded: true,
            is_recording: false,
            is_automation_expanded: false,
            is_frozen: false,
            height: 60.0,
            target_height: 60.0,
            color: ThemeTokens::default().surface_bright,
            comp_lanes: Vec::new(),
            automation_mode: AutomationRecordMode::default(),
            is_automation_armed: false,
        }
    }
}

/// State for the arrangement timeline widget.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct ArrangementTimelineState {
    pub zoom_x: f32,
    pub target_zoom_x: f32,
    pub offset: Vec2,
    pub target_offset: Vec2,
    pub min_zoom_x: f32,
    pub max_zoom_x: f32,
    pub track_headers: Option<Entity>,
    /// Active tool in the timeline.
    pub active_tool: TimelineTool,
    /// List of clips in the timeline.
    pub clips: Vec<TimelineClip>,
    /// Metadata for tracks.
    pub tracks: Vec<TimelineTrackMetadata>,
    /// Comping state for each track.
    #[reflect(ignore)]
    pub track_comping: Vec<TrackCompingState>,
    /// Whether the master record button is active.
    pub is_master_recording: bool,
    /// The beat at which recording started.
    pub recording_start_beat: Option<f64>,
}

impl Default for ArrangementTimelineState {
    fn default() -> Self {
        Self {
            zoom_x: 1.0,
            target_zoom_x: 1.0,
            offset: Vec2::ZERO,
            target_offset: Vec2::ZERO,
            min_zoom_x: 0.1,
            max_zoom_x: 10.0,
            track_headers: None,
            active_tool: TimelineTool::default(),
            clips: vec![
                TimelineClip {
                    track_index: 0,
                    lane_index: 0,
                    start_beat: 1.0,
                    duration_beats: 3.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    name: "Audio Clip".to_string(),
                    color: ThemeTokens::default().success,
                    file_path: "samples/kick.wav".to_string(),
                    is_reversed: false,
                    warp_markers: vec![],
                    stretch_algorithm: TimeStretchAlgorithm::Beats,
                    pitch_curve: None,
                },
                TimelineClip {
                    track_index: 0,
                    lane_index: 1,
                    start_beat: 2.0,
                    duration_beats: 2.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    name: "Audio Clip Take 2".to_string(),
                    color: ThemeTokens::default().success.with_alpha(0.8),
                    file_path: "samples/snare.wav".to_string(),
                    is_reversed: false,
                    warp_markers: vec![],
                    stretch_algorithm: TimeStretchAlgorithm::Beats,
                    pitch_curve: None,
                },
                TimelineClip {
                    track_index: 1,
                    lane_index: 0,
                    start_beat: 5.0,
                    duration_beats: 2.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    name: "MIDI Clip".to_string(),
                    color: ThemeTokens::default().error,
                    file_path: "samples/hihat.wav".to_string(),
                    is_reversed: false,
                    warp_markers: vec![],
                    stretch_algorithm: TimeStretchAlgorithm::Beats,
                    pitch_curve: None,
                },
                TimelineClip {
                    track_index: 2,
                    lane_index: 0,
                    start_beat: 2.0,
                    duration_beats: 4.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    name: "Synth Clip".to_string(),
                    color: ThemeTokens::default().secondary,
                    file_path: "samples/synth.wav".to_string(),
                    is_reversed: false,
                    warp_markers: vec![],
                    stretch_algorithm: TimeStretchAlgorithm::Beats,
                    pitch_curve: None,
                },
            ],
            tracks: vec![
                TimelineTrackMetadata {
                    name: "Track 1".to_string(),
                    is_expanded: true,
                    height: 80.0,
                    target_height: 80.0,
                    ..default()
                },
                TimelineTrackMetadata {
                    name: "Track 2".to_string(),
                    is_expanded: false,
                    height: 60.0,
                    target_height: 60.0,
                    ..default()
                },
                TimelineTrackMetadata {
                    name: "Track 3".to_string(),
                    is_expanded: false,
                    height: 60.0,
                    target_height: 60.0,
                    ..default()
                },
            ],
            track_comping: vec![
                TrackCompingState::default(),
                TrackCompingState::default(),
                TrackCompingState::default(),
            ],
            is_master_recording: false,
            recording_start_beat: None,
        }
    }
}

/// Component to store the playback position in beats.
#[derive(Component, Debug, Clone, Default, Reflect)]
#[reflect(Component)]
pub struct PlaybackPosition(pub f64);

#[derive(Component, Debug, Clone, Default, Reflect)]
#[reflect(Component)]
pub struct LoopRegion {
    pub start: f64,
    pub end: f64,
}
