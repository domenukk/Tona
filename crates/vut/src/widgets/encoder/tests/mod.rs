use core::{f32::consts::PI, time::Duration};

use bevy::prelude::*;

use super::*;
use crate::Interaction;

#[test]
fn test_sync_encoder_visual_rotation() {
    let mut app = App::new();
    app.add_systems(Update, sync_encoder_visual_rotation);

    let fill_child = app
        .world_mut()
        .spawn((
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            EncoderFill,
        ))
        .id();

    let encoder_entity = app
        .world_mut()
        .spawn(EncoderState {
            min: 0.0,
            max: 100.0,
            current: 50.0,
            state_key: None,
        })
        .add_child(fill_child)
        .id();

    app.update();

    let tf = app.world().get::<Transform>(fill_child).unwrap();
    let expected_quat = Quat::from_rotation_z(0.0);
    assert!(
        (tf.rotation.z - expected_quat.z).abs() < 1e-5,
        "Center position should have zero rotation"
    );

    {
        let mut enc = app
            .world_mut()
            .get_mut::<EncoderState>(encoder_entity)
            .unwrap();
        enc.current = 100.0;
    }
    app.update();

    let tf_max = app.world().get::<Transform>(fill_child).unwrap();
    let expected_max = Quat::from_rotation_z(-PI * 0.75);
    assert!(
        (tf_max.rotation.z - expected_max.z).abs() < 1e-5,
        "Max position rotation should match -0.75*PI"
    );
}

#[test]
fn test_idle_encoder_systems_produce_zero_change_ticks() {
    let mut app = App::new();
    app.init_resource::<Time>();
    app.add_systems(
        Update,
        (
            update_encoder_momentum,
            update_encoder_animations,
            sync_encoder_visual_rotation,
        ),
    );

    let initial_angle = encoder_angle(0.5, 0.0, 1.0);
    let fill = app
        .world_mut()
        .spawn((
            Node::default(),
            Transform::from_rotation(Quat::from_rotation_z(-initial_angle)),
            encoder_needle_ui_transform(initial_angle),
            EncoderFill,
        ))
        .id();
    let ring = app
        .world_mut()
        .spawn((
            Node {
                border: UiRect::all(Val::Px(AUTOMATION_RING_BASE_WIDTH_PX)),
                ..default()
            },
            BorderColor::all(Color::NONE),
            AutomationRing,
        ))
        .id();
    let encoder = app
        .world_mut()
        .spawn((
            Interaction::None,
            Transform::from_scale(Vec3::ONE),
            EncoderMomentum::default(),
            EncoderState {
                min: 0.0,
                max: 1.0,
                current: 0.5,
                state_key: None,
            },
        ))
        .add_children(&[fill, ring])
        .id();

    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update);

    let enc_ref = app.world().entity(encoder);
    assert!(!enc_ref.get_ref::<Transform>().unwrap().is_changed());
    assert!(!enc_ref.get_ref::<EncoderState>().unwrap().is_changed());
    assert!(!enc_ref.get_ref::<EncoderMomentum>().unwrap().is_changed());

    let fill_ref = app.world().entity(fill);
    assert!(!fill_ref.get_ref::<Transform>().unwrap().is_changed());
    assert!(!fill_ref.get_ref::<UiTransform>().unwrap().is_changed());

    let ring_ref = app.world().entity(ring);
    assert!(!ring_ref.get_ref::<Node>().unwrap().is_changed());
    assert!(!ring_ref.get_ref::<BorderColor>().unwrap().is_changed());
}

#[test]
fn test_encoder_momentum_clamps_large_dt_spike_and_recovers_nan() {
    let mut app = App::new();
    app.init_resource::<Time>();
    app.add_systems(Update, (update_encoder_momentum, update_encoder_animations));

    let fill = app
        .world_mut()
        .spawn((Transform::default(), UiTransform::default(), EncoderFill))
        .id();
    let spiked = app
        .world_mut()
        .spawn((
            Interaction::None,
            Transform::from_scale(Vec3::splat(1.05)),
            EncoderMomentum { velocity: 2.0 },
            EncoderState {
                min: 0.0,
                max: 1.0,
                current: 0.2,
                state_key: None,
            },
        ))
        .add_child(fill)
        .id();
    let poisoned = app
        .world_mut()
        .spawn((
            Interaction::None,
            Transform::from_scale(Vec3::splat(f32::NAN)),
            EncoderMomentum { velocity: f32::NAN },
            EncoderState {
                min: 0.0,
                max: 1.0,
                current: f32::NAN,
                state_key: None,
            },
        ))
        .add_children(&[])
        .id();

    // Huge 0.5s frame hitch must be clamped to MAX_MOMENTUM_DT_SECS (0.05s): 0.2 + 2.0 * 0.05 == 0.30.
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(500));
    app.world_mut().run_schedule(Update);

    let state = app.world().get::<EncoderState>(spiked).unwrap();
    assert!(
        (state.current - 0.30).abs() < 1e-4,
        "Expected bounded step 0.30 under 0.5s spike, got {}",
        state.current
    );
    let tf = app.world().get::<Transform>(spiked).unwrap();
    assert!(tf.scale.x >= 1.0 && tf.scale.x < 1.05);

    let recovered_state = app.world().get::<EncoderState>(poisoned).unwrap();
    let recovered_mom = app.world().get::<EncoderMomentum>(poisoned).unwrap();
    let recovered_tf = app.world().get::<Transform>(poisoned).unwrap();
    assert_eq!(recovered_state.current, 0.0);
    assert_eq!(recovered_mom.velocity, 0.0);
    assert_eq!(recovered_tf.scale, Vec3::ONE);
}

#[test]
fn test_encoder_drag_sensitivity_is_invariant_across_ui_scale() {
    let mut results = Vec::new();
    for zoom in [0.4_f32, 1.0_f32, 2.0_f32] {
        let mut harness = crate::testing::VutTestHarness::new_full();
        harness.app.insert_resource(UiScale(zoom));
        let entity = harness.spawn(Encoder::new("Cutoff").min(0.0).max(100.0));
        let mut fixed_time: Time<()> = Time::default();
        fixed_time.advance_by(Duration::from_millis(16));
        harness.app.insert_resource(fixed_time);
        harness.simulate_drag(entity, Vec2::new(0.0, -44.0));
        results.push(harness.get::<EncoderState>(entity).current);
    }
    assert!(
        (results[0] - results[1]).abs() < 1e-4 && (results[1] - results[2]).abs() < 1e-4,
        "Encoder drag must match across UiScale 0.4x/1.0x/2.0x, got {results:?}"
    );
}
