use bevy::prelude::*;

/// Payload for dragging a ghost cable from the automation drawer.
#[derive(bevy::prelude::Message, Event, Debug, Clone, Reflect)]
pub struct GhostCablePayload {
    /// The index of the track this cable originates from.
    pub track_index: usize,
    /// The name of the parameter being automated, if any.
    pub param_name: Option<String>,
}

/// Event triggered to normalize a clip.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct NormalizeClip {
    #[event_target]
    pub target: Entity,
    pub clip_index: usize,
}

/// Event triggered to freeze a track.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct FreezeTrack {
    #[event_target]
    pub target: Entity,
    pub track_index: usize,
}

/// Event triggered to bounce a track.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct BounceTrack {
    #[event_target]
    pub target: Entity,
    pub track_index: usize,
}

/// Event triggered to bounce a selected clip.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct BounceSelection {
    #[event_target]
    pub target: Entity,
    pub clip_index: usize,
}

/// Event triggered to flatten a comp on a track.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct FlattenComp {
    #[event_target]
    pub target: Entity,
    pub track_index: usize,
}

/// Event triggered when a track is selected.
#[derive(Event, Message, Debug, Clone)]
pub struct TrackSelected {
    pub track_index: usize,
}

/// Event triggered when a track's recording state is toggled.
#[derive(Event, Message, Debug, Clone)]
pub struct ToggleTrackRecording {
    pub track_index: usize,
}

/// Event triggered when the loop region is dragged.
#[derive(bevy::prelude::EntityEvent, Message, Debug, Clone)]
pub struct LoopRegionDragged {
    #[event_target]
    pub target: Entity,
    pub delta_beats: f64,
}

/// Event triggered when the ruler is clicked.
#[derive(bevy::prelude::EntityEvent, Message, Debug, Clone)]
pub struct RulerClicked {
    #[event_target]
    pub target: Entity,
    pub beat: f64,
}

/// Event triggered to create a comp zone.
#[derive(bevy::prelude::EntityEvent, Message, Debug, Clone)]
pub struct CreateCompZone {
    #[event_target]
    pub target: Entity,
    pub track_index: usize,
    pub take_id: String,
    pub start_beat: f64,
    pub length_beats: f64,
}

/// Event triggered to separate stems of a clip.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct SeparateStemsEvent {
    #[event_target]
    pub target: Entity,
    pub clip_index: usize,
}

/// Event triggered to crossfade a clip.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct CrossfadeClips {
    #[event_target]
    pub target: Entity,
    pub clip_index: usize,
}

/// Event triggered to quantize a clip.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct QuantizeAudio {
    #[event_target]
    pub target: Entity,
    pub clip_index: usize,
}

/// Event triggered to split a clip.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct SplitClip {
    #[event_target]
    pub target: Entity,
    pub clip_index: usize,
    pub beat: f64,
}

/// Fired when a clip drag starts.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct ClipDragStart {
    #[event_target]
    pub target: Entity,
    pub track_index: usize,
    pub clip_index: usize,
    pub old_clip: crate::widgets::arrangement_timeline::types::TimelineClip,
}

/// Fired when a clip drag ends.
#[derive(bevy::prelude::EntityEvent, bevy::prelude::Message, Debug, Clone, Reflect)]
pub struct ClipDragEnd {
    #[event_target]
    pub target: Entity,
    pub track_index: usize,
    pub clip_index: usize,
    pub new_clip: crate::widgets::arrangement_timeline::types::TimelineClip,
}
