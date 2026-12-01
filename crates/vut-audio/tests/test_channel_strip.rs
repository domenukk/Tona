use vut::widgets::{
    encoder::EncoderState, fader::FaderState, machined_button::MachinedButtonState,
};
use vut_audio::widgets::{
    advanced_meter::AdvancedMeterState,
    channel_strip::{ChannelStrip, ChannelStripState},
};

#[test]
fn test_channel_strip_creation() {
    let mut harness = vut_audio::new_audio_test_harness();
    let strip = ChannelStrip::new("Test Track");
    harness.spawn(strip);

    let state_entities = harness.query_entities::<ChannelStripState>();
    assert_eq!(state_entities.len(), 1);

    // Verify it spawned its integrated components
    let fader_entities = harness.query_entities::<FaderState>();
    assert_eq!(fader_entities.len(), 1);

    let meter_entities = harness.query_entities::<AdvancedMeterState>();
    assert_eq!(meter_entities.len(), 1);

    let encoder_entities = harness.query_entities::<EncoderState>();
    assert_ne!(encoder_entities.len(), 0); // Pan knob

    let button_entities = harness.query_entities::<MachinedButtonState>();
    assert!(button_entities.len() >= 3); // Mute, Solo, Arm
}

#[test]
fn test_channel_strip_bind_track_hydrates_frame_zero_and_leaves_zero_leaks_on_despawn() {
    let mut harness = vut_audio::new_audio_test_harness();
    let mut initial_track = audio_engine::track::Track::new(0, "Lead Synth");
    initial_track.volume = -3.5;
    initial_track.pan = -0.45;
    initial_track.mute = true;
    initial_track.solo = false;
    let track_sig = harness.create_signal(initial_track);
    let persistent_mixer_row = harness.spawn(vut::Row::new());
    harness.tick(2);

    let baseline_spawned = harness.app.world().entities().count_spawned();
    let baseline_observers = harness
        .app
        .world_mut()
        .query::<&bevy::ecs::observer::Observer>()
        .iter(harness.app.world())
        .count();

    for _ in 0..5 {
        let env = vut::environment::VutEnvironment::default();
        let mut strip_entity = bevy::prelude::Entity::PLACEHOLDER;
        harness
            .app
            .world_mut()
            .commands()
            .entity(persistent_mixer_row)
            .with_children(|p| {
                strip_entity = vut::Widget::spawn(
                    ChannelStrip::new("Lead Synth").bind_track(track_sig),
                    p,
                    &env,
                );
            });
        harness.tick(2);

        let fader_ent = harness.query_entities::<FaderState>()[0];
        assert!(
            (harness.get::<FaderState>(fader_ent).current - (-3.5)).abs() < 1e-3,
            "ChannelStrip::bind_track must hydrate FaderState on frame 0"
        );
        let pan_ent = harness
            .query_entities::<EncoderState>()
            .into_iter()
            .find(|&e| (harness.get::<EncoderState>(e).min - (-1.0)).abs() < 1e-3)
            .expect("Pan encoder");
        assert!(
            (harness.get::<EncoderState>(pan_ent).current - (-0.45)).abs() < 1e-3,
            "ChannelStrip::bind_track must hydrate Pan EncoderState on frame 0"
        );

        // Despawn ONLY ChannelStrip while `persistent_mixer_row` and external `track_sig` remain alive!
        harness.app.world_mut().despawn(strip_entity);
        harness.tick(2);
    }

    let after_spawned = harness.app.world().entities().count_spawned();
    let after_observers = harness
        .app
        .world_mut()
        .query::<&bevy::ecs::observer::Observer>()
        .iter(harness.app.world())
        .count();
    assert_eq!(
        after_observers, baseline_observers,
        "Despawning ChannelStrip must leave 0 leaked Observer entities on track_sig"
    );
    assert_eq!(
        after_spawned, baseline_spawned,
        "Despawning ChannelStrip must despawn all derived vol/pan/mute/solo Signal entities"
    );
}
