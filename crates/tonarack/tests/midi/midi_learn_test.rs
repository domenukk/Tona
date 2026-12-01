use audio_engine::{
    data_model::arranger::ParameterId,
    events::{CC, MidiBinding},
    graph::NodeId,
};
use bevy::prelude::*;
use tonarack::audio::midi_mapping::*;
use uuid::Uuid;

#[test]
fn test_midi_learn() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(MidiMappingPlugin);

    // Set up learn state
    let target_node = NodeId(Uuid::new_v4());
    let target_param = ParameterId::Custom("gain".into());

    {
        let mut learn_state = app.world_mut().resource_mut::<MidiLearnState>();
        learn_state.is_learning = true;
        learn_state.target_node = Some(target_node);
        learn_state.target_param = Some(target_param.clone());
    }

    // Send MIDI CC message
    app.world_mut()
        .resource_mut::<bevy::ecs::message::Messages<tonarack::audio::midi_mapping::MidiEventMessage>>()
        .write(tonarack::audio::midi_mapping::MidiEventMessage {
            event: audio_engine::data_model::MidiEvent::ControlChange {
                channel: 0,
                controller: 10,
                value: 64.0, // 0.5 * 127
            },
        });

    // Update app
    app.update();

    // Check mappings
    let mappings = app.world().resource::<MidiMappings>();
    let binding = MidiBinding::CC(CC {
        channel: 0,
        controller: 10,
    });
    assert!(mappings.mappings.contains_key(&binding));
    let mapping = mappings.mappings.get(&binding).unwrap();
    assert_eq!(mapping.target_node, target_node);
    assert_eq!(mapping.target_param, target_param);

    // Check that learn state is reset
    let learn_state = app.world().resource::<MidiLearnState>();
    assert!(!learn_state.is_learning);
    assert!(learn_state.target_node.is_none());
    assert!(learn_state.target_param.is_none());
}
