use bevy::prelude::*;
use tonarack::{
    audio::music::Transport,
    core::{data_model::SequencerState, state::TonaRackState},
};
use vut_audio::widgets::arrangement_timeline::ArrangementTimelineState;

/// Plugin to manage the arrangement timeline and sync it with the sequencer state.
#[derive(Debug)]
pub struct TimelinePlugin;

impl Plugin for TimelinePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, sync_comping_to_timeline);
    }
}

/// System to sync comping data and recording state from `SequencerState` and `Transport` to the timeline.
pub fn sync_comping_to_timeline(
    state: Res<TonaRackState>,
    transport: Option<Res<Transport>>,
    mut timeline_q: Query<&mut ArrangementTimelineState>,
) {
    let (is_master_recording, current_beat) = if let Some(ref trans) = transport {
        (trans.is_recording, trans.position_beats)
    } else {
        (false, 0.0)
    };

    if let Some(sequencer_state) = state.get_global::<SequencerState>() {
        let required_tracks = sequencer_state.sequencer_data.tracks.len();
        for mut timeline_state in &mut timeline_q {
            let want_start_beat = if is_master_recording {
                timeline_state.recording_start_beat.or(Some(current_beat))
            } else {
                None
            };
            let recording_changed = timeline_state.is_master_recording != is_master_recording
                || timeline_state.recording_start_beat != want_start_beat;
            let tracks_changed = timeline_state.tracks.len() < required_tracks
                || sequencer_state
                    .sequencer_data
                    .tracks
                    .iter()
                    .enumerate()
                    .any(|(idx, trk)| {
                        timeline_state
                            .tracks
                            .get(idx)
                            .is_none_or(|meta| meta.is_recording != trk.armed)
                    });
            let comping_changed = timeline_state.track_comping.len() != required_tracks
                || timeline_state
                    .track_comping
                    .iter()
                    .zip(sequencer_state.sequencer_data.tracks.iter())
                    .any(|(cur, trk)| *cur != trk.comping);

            if !recording_changed && !tracks_changed && !comping_changed {
                continue;
            }

            timeline_state.recording_start_beat = want_start_beat;
            timeline_state.is_master_recording = is_master_recording;

            if timeline_state.tracks.len() < required_tracks {
                timeline_state.tracks.resize_with(
                    required_tracks,
                    vut_audio::widgets::arrangement_timeline::types::TimelineTrackMetadata::default,
                );
            }

            for (track_idx, track) in sequencer_state.sequencer_data.tracks.iter().enumerate() {
                if let Some(track_meta) = timeline_state.tracks.get_mut(track_idx) {
                    track_meta.is_recording = track.armed;
                }
            }

            if comping_changed {
                timeline_state.track_comping = sequencer_state
                    .sequencer_data
                    .tracks
                    .iter()
                    .map(|t| t.comping.clone())
                    .collect();
            }
        }
    }
}
