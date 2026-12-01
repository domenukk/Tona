use audio_engine::engine::CommandReceiver;
use bevy::{input::keyboard::KeyboardInput, prelude::*};
use tonarack::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::NodeId,
    },
    core::{data_model::DefaultVoiceNodeIds, state::TonaRackState},
};

#[test]
fn verify_keyboard_to_midi_injection() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::state::app::StatesPlugin);
    app.add_message::<KeyboardInput>();
    app.init_resource::<ButtonInput<KeyCode>>();

    // Mock AudioBackend
    let tx = audio_engine::queues::CommandQueue::new();
    let rx = tx.clone();
    app.insert_resource(AudioBackend {
        command_sender: tx,
        ..Default::default()
    });

    // Mock Default Ids
    app.insert_resource(DefaultVoiceNodeIds {
        midi: NodeId::default().into(),
        osc: NodeId::default().into(),
        filter: NodeId::default().into(),
        gain: NodeId::default().into(),
        output: NodeId::default().into(),
        env: NodeId::default().into(),
        note_to_freq: NodeId::default().into(),
        drums: NodeId::default().into(),
        reverb: NodeId::default().into(),
        vis: NodeId::default().into(),
        drum_gain: NodeId::default().into(),
        mixer: NodeId::default().into(),
        sequencer: NodeId::default().into(),
        keyboard: NodeId::default().into(),
    });

    // Mock TonaRackState
    app.init_resource::<TonaRackState>();
    {
        let mut state = app.world_mut().resource_mut::<TonaRackState>();
        let node_id = uuid::Uuid::new_v4();
        state.nodes.insert(
            node_id,
            tonarack::core::state::NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::<tonarack::modules::keyboard_input::KeyboardInputState>::default(),
                metadata: tonarack::core::state::NodeMetadata::default(),
            },
        );
    }

    // Add KeyboardMusicPlugin
    app.add_plugins(tonarack::modules::keyboard_input::logic::KeyboardMusicPlugin);

    // 1. Initial Update
    app.update();

    // 2. Send KeyboardInput Message
    app.add_systems(Update, |mut writer: MessageWriter<KeyboardInput>| {
        writer.write(KeyboardInput {
            key_code: KeyCode::KeyQ,
            logical_key: bevy::input::keyboard::Key::Unidentified(
                bevy::input::keyboard::NativeKey::Unidentified,
            ),
            state: bevy::input::ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
            text: None,
        });
    });

    // 3. Update to process events
    app.update(); // Frame 1: Message is written
    app.update(); // Frame 2: Message is read by keyboard_to_midi_system

    // 4. Check Backend Receiver
    let mut found_midi = false;
    let mut messages_count = 0;
    while let Some(cmd) = rx.try_receive() {
        if let AudioCommand::SendNodeMessage(node_id, msg) = cmd {
            messages_count += 1;
            if let tonarack::audio::graph::GraphMessage::MidiEvent(events) = msg
                && !events.is_empty()
            {
                found_midi = true;
                // Debug print
                println!("Node {node_id:?} got midi: {events:?}");
            }
        }
    }

    assert!(messages_count > 0, "Should have received audio commands");
    assert!(
        found_midi,
        "Should have received InjectMidi with actual events"
    );
}
