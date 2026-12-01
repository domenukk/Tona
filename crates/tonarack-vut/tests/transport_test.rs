use bevy::prelude::*;
use tonarack::audio::{backend::AudioBackend, music::Transport};
use tonarack_vut::ui::widgets::transport::{PreRollState, TransportPlugin, TransportSignals};
use vut::signals::SignalCommandsExt;

#[test]
fn test_transport_pre_roll_countdown() {
    let mut app = App::new();

    // Add minimal plugins required for time, but disable TimePlugin to manual advance
    app.add_plugins(MinimalPlugins.build().disable::<bevy::time::TimePlugin>());
    app.insert_resource::<Time>(Time::default());

    // Initialize AudioBackend with dummy queues
    let command_queue = audio_engine::queues::CommandQueue::with_capacity(100);
    let status_queue = std::sync::Arc::new(audio_engine::queues::StatusQueue::new());
    let undo_queue = std::sync::Arc::new(audio_engine::queues::UndoQueue::new());

    app.insert_resource(AudioBackend {
        command_sender: command_queue,
        status_queue,
        undo_queue,
        ..Default::default()
    });

    // Initialize Transport
    app.insert_resource(Transport::default());

    // Add TransportPlugin
    app.add_plugins(TransportPlugin);

    // Run once to setup signals
    app.update();

    // Get signals and pre-roll state
    let signals = app.world().resource::<TransportSignals>();
    let record_entity = signals.record;

    // Trigger record change to true
    {
        let mut commands = app.world_mut().commands();
        commands.set_signal(record_entity, true);
    }

    // Run again to process commands and trigger observer
    app.update();

    // Check that pre-roll is active
    let pre_roll = app.world().resource::<PreRollState>();
    assert!(
        pre_roll.active,
        "Pre-roll should be active after enabling record"
    );
    assert!(pre_roll.countdown > 0.0, "Countdown should be positive");

    // Advance time by 1 second
    {
        let mut time = app.world_mut().resource_mut::<Time>();
        time.advance_by(std::time::Duration::from_secs(1));
    }
    app.update();

    // Check countdown decreased
    let pre_roll = app.world().resource::<PreRollState>();
    assert!(pre_roll.countdown < 3.0, "Countdown should have decreased");
    assert!(pre_roll.active, "Pre-roll should still be active");

    // Advance time by 3 more seconds (total 4)
    {
        let mut time = app.world_mut().resource_mut::<Time>();
        time.advance_by(std::time::Duration::from_secs(3));
    }
    app.update();

    // Pre-roll should be finished
    let pre_roll = app.world().resource::<PreRollState>();
    println!("Countdown after 4s: {}", pre_roll.countdown);
    assert!(!pre_roll.active, "Pre-roll should be finished");
}
