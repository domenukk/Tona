use bevy::prelude::*;
use tonarack::core::state::TonaRackState;

/// Syncs `SessionLauncherState` from `ClipLauncherNode` in `TonaRackState`.
pub fn sync_session_launcher_from_state(
    mut session_launchers: Query<&mut vut_audio::widgets::session_launcher::SessionLauncherState>,
    state: Res<TonaRackState>,
) {
    if !state.is_changed() {
        return;
    }

    for node_data in state.nodes.values() {
        if node_data.state.module_name() == "ClipLauncher"
            && let Some(clip_launcher_state) =
                node_data
                    .state
                    .as_any()
                    .downcast_ref::<audio_engine::modules::clip_launcher::ClipLauncherState>()
        {
            for mut ui_state in &mut session_launchers {
                ui_state.tracks = clip_launcher_state.tracks.len();
                ui_state.scenes = clip_launcher_state
                    .tracks
                    .iter()
                    .map(|t| t.clips.len())
                    .max()
                    // NOLINT: an empty track list naturally yields 0 scenes.
                    .unwrap_or(0);

                ui_state.clips.clear();
                for (track_idx, track) in clip_launcher_state.tracks.iter().enumerate() {
                    for (slot_idx, slot) in track.clips.iter().enumerate() {
                        if let Some(clip) = slot {
                            let mut status =
                                vut_audio::widgets::session_launcher::ClipStatus::Stopped;
                            if clip_launcher_state.recording_clip_index.get(track_idx)
                                == Some(&Some(slot_idx))
                            {
                                status =
                                    vut_audio::widgets::session_launcher::ClipStatus::Recording;
                            } else if clip_launcher_state.playing_clip_index.get(track_idx)
                                == Some(&Some(slot_idx))
                            {
                                status = vut_audio::widgets::session_launcher::ClipStatus::Playing;
                            } else if clip_launcher_state.queued_clip_index.get(track_idx)
                                == Some(&Some(slot_idx))
                            {
                                status = vut_audio::widgets::session_launcher::ClipStatus::Queued;
                            }

                            ui_state
                                .clips
                                .push(vut_audio::widgets::session_launcher::SessionClip {
                                track_index: track_idx,
                                scene_index: slot_idx,
                                name: clip.name.clone(),
                                color: Color::srgba(0.2, 0.8, 0.2, 1.0), // Green for clips
                                status,
                                loop_start_beats: clip.loop_start_beats,
                                loop_end_beats: clip.loop_end_beats,
                                loop_enabled: clip.play_mode
                                    != audio_engine::modules::clip_launcher::ClipPlayMode::OneShot,
                                pitch_offset_semitones: clip.pitch_offset_semitones,
                            });
                        }
                    }
                }
            }
        }
    }
}
