use bevy::prelude::*;

#[derive(Event, Clone, Debug)]
/// Event triggered to save the current audio graph state to disk (`Some(path)`)
/// or into the unified user `Preset Library` (`None`).
pub struct SaveGraphEvent(pub Option<String>);

impl bevy::ecs::message::Message for SaveGraphEvent {}

#[derive(Event, Clone, Debug)]
/// Event triggered to save the current graph into the unified user `Preset Library`
/// with an optional custom display title (`None` auto-numbers from [`super::ActivePatchTitle`]).
pub struct SaveUserPresetEvent(pub Option<String>);

impl bevy::ecs::message::Message for SaveUserPresetEvent {}

#[derive(Event, Clone, Debug)]
/// Event triggered to load the audio graph state from disk.
pub struct LoadGraphEvent(pub Option<String>);

impl bevy::ecs::message::Message for LoadGraphEvent {}

#[derive(Event, Clone, Debug)]
/// Event triggered to clear the audio graph.
pub struct ClearGraphEvent;

impl bevy::ecs::message::Message for ClearGraphEvent {}

#[derive(Event, Clone, Debug)]
/// Event triggered to collect assets and save the project to a directory.
pub struct CollectAndSaveEvent(pub Option<String>);

impl bevy::ecs::message::Message for CollectAndSaveEvent {}

#[derive(Event, Clone, Debug)]
pub struct ExportEvent {
    pub path: String,
    pub options: audio_engine::io::ExportOptions,
    pub range: Option<std::ops::Range<f64>>,
    pub spawn_cassette_parent: Option<Entity>,
}
impl bevy::ecs::message::Message for ExportEvent {}

#[derive(Event, Clone, Debug)]
/// Event triggered to export stems to a directory.
pub struct ExportStemsEvent {
    pub dir_path: String,
    pub options: audio_engine::io::ExportOptions,
    /// Optional time range for stem export. If None, defaults to 10 seconds.
    pub range: Option<std::ops::Range<f64>>,
}
impl bevy::ecs::message::Message for ExportStemsEvent {}
