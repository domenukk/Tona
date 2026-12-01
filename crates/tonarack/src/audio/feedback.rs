use audio_engine::engine::MonitorMessage;
use bevy::prelude::*;

#[derive(Resource, Debug)]
/// Resource to receive feedback from the audio thread.
pub struct AudioFeedbackReceiver {
    /// Receiver for monitor messages from the audio thread.
    pub receiver: crossbeam_channel::Receiver<MonitorMessage>,
}
