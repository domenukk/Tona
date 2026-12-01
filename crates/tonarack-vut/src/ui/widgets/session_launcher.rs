use audio_engine::commands::AudioCommand;
use bevy::prelude::*;
use tonarack::audio::backend::AudioBackend;
use vut_audio::widgets::session_launcher::SessionLauncherAction;

/// Plugin for handling session launcher actions.
#[derive(Debug)]
pub struct SessionLauncherPlugin;

impl Plugin for SessionLauncherPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, handle_session_launcher_actions);
    }
}

fn handle_session_launcher_actions(
    mut action_reader: MessageReader<SessionLauncherAction>,
    backend: Res<AudioBackend>,
) {
    for action in action_reader.read() {
        match action {
            SessionLauncherAction::PlayClip {
                track_index,
                scene_index,
            } => {
                info!("Playing clip: track={}, scene={}", track_index, scene_index);
                if let Err(e) = backend.command_sender.send(AudioCommand::PlayClip {
                    track_index: *track_index,
                    scene_index: *scene_index,
                }) {
                    error!("Failed to send PlayClip command: {:?}", e);
                }
            }
            SessionLauncherAction::RecordClip {
                track_index,
                scene_index,
            } => {
                info!(
                    "Recording clip: track={}, scene={}",
                    track_index, scene_index
                );
                if let Err(e) = backend.command_sender.send(AudioCommand::RecordClip {
                    track_index: *track_index,
                    scene_index: *scene_index,
                }) {
                    error!("Failed to send RecordClip command: {:?}", e);
                }
            }
            SessionLauncherAction::PlayScene { scene_index } => {
                info!("Playing scene: scene={}", scene_index);
                if let Err(e) = backend.command_sender.send(AudioCommand::PlayScene {
                    scene_index: *scene_index,
                }) {
                    error!("Failed to send PlayScene command: {:?}", e);
                }
            }
            SessionLauncherAction::SetQuantization { beats } => {
                info!("Setting quantization: beats={}", beats);
            }
        }
    }
}
