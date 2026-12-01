mod basic_tests;
mod context_menu_tests;
mod recording_and_automation_tests;
mod tools_tests;

use vut_audio::widgets::arrangement_timeline::ArrangementTimelineState;

#[derive(bevy::prelude::Resource, Default)]
pub(crate) struct EventFired(pub(crate) bool);

pub(crate) fn handle_toggle_recording(
    _trigger: bevy::prelude::On<vut_audio::widgets::arrangement_timeline::ToggleTrackRecording>,
    mut fired: bevy::prelude::ResMut<EventFired>,
) {
    fired.0 = true;
}

pub(crate) fn test_handle_quantize_clip(
    trigger: bevy::prelude::On<vut_audio::widgets::arrangement_timeline::events::QuantizeAudio>,
    mut q_state: bevy::prelude::Query<&mut ArrangementTimelineState>,
) {
    let event = trigger.event();
    if let Ok(mut state) = q_state.get_mut(event.target)
        && event.clip_index < state.clips.len()
    {
        let grid_size = 0.25;
        let start = state.clips[event.clip_index].start_beat;
        state.clips[event.clip_index].start_beat = (start / grid_size).round() * grid_size;
    }
}
