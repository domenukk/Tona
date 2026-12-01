use bevy::prelude::*;

#[derive(Component, Debug)]
pub struct LoopRegionBar;

/// Component to store the index of a clip in the state.
#[derive(Component, Debug)]
pub struct ClipIndex(pub usize);

/// Component to store the index of a track header.
#[derive(Component, Debug)]
pub struct TrackHeader(pub usize);

/// Component to store the index of a track record button.
#[derive(Component, Debug)]
pub struct TrackRecordButton(pub usize);

/// Component marking a track header that is currently recording.
#[derive(Component, Debug)]
pub struct RecordingTrackHeader;

#[derive(Component, Debug)]
pub struct LeftResizeHandle;

#[derive(Component, Debug)]
pub struct RightResizeHandle;

#[derive(Component, Debug)]
pub struct TimelineContent;

#[derive(Component, Debug)]
pub struct PlaybackCursor;

#[derive(Component, Debug)]
pub struct TrackHeadersContent;

#[derive(Component, Debug)]
pub struct RulerContent;

#[derive(Component, Debug)]
pub struct TimelineContainer;

#[derive(Component, Debug)]
pub struct TimelineClipMarker;

/// Resource to track clips that have just been split, to trigger animations.
#[derive(Resource, Default, Debug)]
pub struct JustSplitClips(pub Vec<(usize, f64)>); // (track_index, start_beat)

/// Component marking a comp region in the timeline.
#[derive(Component, Debug)]
pub struct TimelineCompRegionMarker;

#[derive(Component, Debug)]
pub struct CompLaneMarker;

#[derive(Component, Debug)]
pub struct TakeRegionMarker;

#[derive(Component, Debug)]
pub struct CompZoneMarker;

/// Component marking an automation canvas in the UI.
#[derive(Component, Debug)]
pub struct AutomationCanvasMarker {
    pub track_index: usize,
}

/// Component marking an automation point in the UI.
#[derive(Component, Debug)]
pub struct AutomationPointMarker;

/// Component marking a live recording clip in the UI.
#[derive(Component, Debug)]
pub struct LiveRecordingClipMarker {
    pub track_index: usize,
    pub start_beat: f64,
}

/// Component marking a live waveform bar in the UI.
#[derive(Component, Debug)]
pub struct LiveWaveformBar(pub usize);
