use std::sync::Mutex;

use bevy::{prelude::*, time::TimePlugin};
use rtrb::RingBuffer;
use tonarack::modules::visualizer::{
    VisualizerBar, VisualizerBuffer, VisualizerPeak, visualizer_system,
};

#[test]
fn test_visualizer_decays_on_silence() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins.build().disable::<TimePlugin>());
    app.insert_resource::<Time>(Time::default());

    let (mut producer, consumer) = RingBuffer::new(8192);

    // Spawn Visualizer Entity
    let root = app
        .world_mut()
        .spawn((
            tonarack::modules::visualizer::visualization::AudioVisualizationStream {
                consumer: Mutex::new(consumer),
            },
            VisualizerBuffer::default(),
            Node::default(), // Required for hierarchy query
        ))
        .id();

    // Spawn child Bar and Peak
    let child = app
        .world_mut()
        .spawn((
            VisualizerBar { band: 16 },
            VisualizerPeak {
                band: 16,
                value: 0.0,
            },
            Node::default(), // Required for height query
        ))
        .id();

    // Use add_child which handles Children/Parent components. `root` was just
    // spawned above, so it is always a live entity here.
    app.world_mut().entity_mut(root).add_child(child);

    app.add_systems(Update, visualizer_system);

    // Manual time advance since TimePlugin is disabled
    let mut time = app.world_mut().resource_mut::<Time>();
    time.advance_by(std::time::Duration::from_millis(100));

    // Frame 1: Initialize last_update_time
    app.update();

    // Send some "loud" audio AFTER initialization
    let mut chunk = producer.write_chunk(4096).unwrap();
    let (first, _) = chunk.as_mut_slices();
    // Generate Sine Wave (approx 440Hz at 44.1kHz)
    for (i, sample) in first.iter_mut().enumerate() {
        *sample = (i as f32 * 0.1).sin();
    }
    chunk.commit_all();

    // Manual time advance since TimePlugin is disabled
    let mut time = app.world_mut().resource_mut::<Time>();
    time.advance_by(std::time::Duration::from_millis(100));

    // Frame 2: Process audio
    app.update();

    // Verify values are high
    let peak_val_high = app
        .world_mut()
        .query::<&VisualizerPeak>()
        .single(app.world())
        .unwrap()
        .value;
    assert!(
        peak_val_high > 10.0,
        "Visualizer should be active with loud input, got {peak_val_high}"
    );

    for _ in 0..100 {
        // Advance time
        let mut time = app.world_mut().resource_mut::<Time>();
        time.advance_by(std::time::Duration::from_millis(16));
        app.update();
    }

    let peak_val_frozen = app
        .world_mut()
        .query::<&VisualizerPeak>()
        .single(app.world())
        .unwrap()
        .value;

    // I will write the assertion expecting the FIX (decay), so this test SHOULD FAIL now.
    assert!(
        peak_val_frozen < 5.0,
        "Visualizer should decay on silence, but stayed at {peak_val_frozen}"
    );
}
