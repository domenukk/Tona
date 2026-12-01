use std::collections::HashMap;

use audio_engine::{
    commands::{AudioCommand, MidiParameterMapping},
    events::{CC, MidiBinding},
};
use bevy::prelude::*;

/// Resource holding the current MIDI mappings in the Bevy ECS.
///
/// These mappings are synchronized to the audio thread's DSP engine.
#[derive(Resource, Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MidiMappings {
    /// Map from `MidiBinding` to mapping definition.
    pub mappings: HashMap<MidiBinding, MidiParameterMapping>,
}

#[derive(Event, Debug, Clone)]
pub struct MidiCcMessage {
    pub channel: u8,
    pub controller: u8,
    pub value: f32,
}

impl Message for MidiCcMessage {}

#[derive(Event, Debug, Clone)]
pub struct MidiNoteMessage {
    pub channel: u8,
    pub note: u8,
    pub velocity: f32,
    pub is_on: bool,
}

impl Message for MidiNoteMessage {}

#[derive(Event, Debug, Clone)]
pub struct MidiEventMessage {
    pub event: audio_engine::data_model::MidiEvent,
}

impl Message for MidiEventMessage {}

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct MpeChannelState {
    pub note: u8,
    pub velocity: f32,
    pub pressure: f32,
    pub pitch_bend: f32,
    pub timbre: f32,
    pub lift: f32,
    pub active: bool,
}

#[derive(Resource, Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MpeState {
    pub channels: [MpeChannelState; 16],
}

#[derive(Resource, Default, Debug)]
pub struct MidiLearnState {
    pub is_learning: bool,
    pub target_node: Option<audio_engine::graph::NodeId>,
    pub target_param: Option<audio_engine::data_model::arranger::ParameterId>,
}

pub fn update_mpe_state(
    mut mpe_state: ResMut<MpeState>,
    mut midi_events: MessageReader<MidiEventMessage>,
) {
    for event_msg in midi_events.read() {
        use audio_engine::data_model::MidiEvent;
        match &event_msg.event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                let ch = *channel as usize;
                if ch < 16 {
                    mpe_state.channels[ch].note = *note;
                    mpe_state.channels[ch].velocity = *velocity;
                    mpe_state.channels[ch].active = true;
                    mpe_state.channels[ch].pressure = 0.0;
                    mpe_state.channels[ch].timbre = 0.0;
                    mpe_state.channels[ch].pitch_bend = 0.0;
                    mpe_state.channels[ch].lift = 0.0;
                }
            }
            MidiEvent::NoteOff {
                channel, velocity, ..
            } => {
                let ch = *channel as usize;
                if ch < 16 {
                    mpe_state.channels[ch].active = false;
                    mpe_state.channels[ch].lift = *velocity;
                }
            }
            MidiEvent::PitchBend { channel, value } => {
                let ch = *channel as usize;
                if ch < 16 {
                    mpe_state.channels[ch].pitch_bend = *value;
                }
            }
            MidiEvent::PolyPressure {
                channel, pressure, ..
            }
            | MidiEvent::ChannelPressure { channel, pressure } => {
                let ch = *channel as usize;
                if ch < 16 {
                    mpe_state.channels[ch].pressure = *pressure;
                }
            }
            MidiEvent::ControlChange {
                channel,
                controller,
                value,
            } => {
                let ch = *channel as usize;
                if ch < 16 && *controller == 74 {
                    mpe_state.channels[ch].timbre = *value;
                }
            }
            _ => {}
        }
    }
}

/// Plugin that registers the [`MidiMappings`] resource and its synchronization system.
#[derive(Debug)]
pub struct MidiMappingPlugin;

impl Plugin for MidiMappingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MidiMappings>()
            .init_resource::<MidiLearnState>()
            .init_resource::<MpeState>()
            .add_message::<MidiCcMessage>()
            .add_message::<MidiNoteMessage>()
            .add_message::<MidiEventMessage>()
            .add_systems(PostUpdate, sync_midi_mappings)
            .add_systems(Update, (handle_midi_learn, update_mpe_state));
    }
}

/// System that synchronizes `MidiMappings` changes to the audio backend.
fn sync_midi_mappings(
    mappings: Res<MidiMappings>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
    mut last_mappings: Local<HashMap<MidiBinding, MidiParameterMapping>>,
) {
    let Some(backend) = backend else {
        return;
    };

    if mappings.is_changed() {
        // Find added or updated mappings
        for (key, mapping) in &mappings.mappings {
            if let Some(last) = last_mappings.get(key) {
                if last != mapping {
                    // Updated
                    send_mapping(&backend, *key, mapping.clone());
                }
            } else {
                // Added
                send_mapping(&backend, *key, mapping.clone());
            }
        }

        // Find removed mappings
        for key in last_mappings.keys() {
            if !mappings.mappings.contains_key(key) {
                // Removed
                if let Err(e) = backend
                    .command_sender
                    .send(AudioCommand::RemoveMidiMapping { binding: *key })
                {
                    error!("Failed to send RemoveMidiMapping: {:?}", e);
                }
            }
        }

        (*last_mappings).clone_from(&mappings.mappings);
    }
}

fn send_mapping(
    backend: &crate::audio::backend::AudioBackend,
    binding: MidiBinding,
    mapping: MidiParameterMapping,
) {
    if let Err(e) = backend
        .command_sender
        .send(AudioCommand::AddMidiMapping { binding, mapping })
    {
        error!("Failed to send AddMidiMapping: {:?}", e);
    }
}

pub fn handle_midi_learn(
    mut events: MessageReader<MidiEventMessage>,
    mut learn_state: ResMut<MidiLearnState>,
    mut mappings: ResMut<MidiMappings>,
) {
    if !learn_state.is_learning {
        return;
    }

    for event_msg in events.read() {
        if let (Some(node_id), Some(param_id)) =
            (learn_state.target_node, learn_state.target_param.clone())
        {
            use audio_engine::data_model::MidiEvent;
            let binding = match &event_msg.event {
                MidiEvent::ControlChange {
                    channel,
                    controller,
                    ..
                } => Some(MidiBinding::CC(CC {
                    channel: *channel,
                    controller: *controller,
                })),
                MidiEvent::NoteOn { channel, note, .. } => Some(MidiBinding::Note {
                    channel: *channel,
                    note: *note,
                }),
                _ => None,
            };

            if let Some(b) = binding {
                mappings.mappings.insert(
                    b,
                    MidiParameterMapping {
                        target_node: node_id,
                        target_param: param_id.clone(),
                        min_val: 0.0,
                        max_val: 1.0,
                    },
                );

                info!(
                    "MIDI Learn: Bound {:?} to param {} on node {:?}",
                    b, param_id, node_id
                );

                learn_state.is_learning = false;
                learn_state.target_node = None;
                learn_state.target_param = None;

                mappings.as_mut();
            }
        }
    }
}
