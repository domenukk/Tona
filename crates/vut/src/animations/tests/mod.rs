use core::time::Duration;

use super::*;
use crate::Interaction;

fn build_animation_test_app() -> App {
    let mut app = App::new();
    app.init_resource::<Time>();
    app.add_plugins(VutAnimationPlugin);
    app
}

fn step_app_secs(app: &mut App, secs: f32) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(secs));
    app.world_mut().run_schedule(Update);
}

#[test]
fn test_update_animations_only_mutates_targeted_component() {
    let mut app = build_animation_test_app();

    let entity = app
        .world_mut()
        .spawn((
            Node::default(),
            BackgroundColor(Color::WHITE),
            Transform::default(),
            UiTransform::IDENTITY,
            AnimationTracks::new(AnimationTrack::new(
                AnimationProperty::ScaleUniform,
                1.0,
                1.5,
                1.0,
                EaseCurve::Linear,
            )),
        ))
        .id();

    let idle_spring_entity = app
        .world_mut()
        .spawn((
            Interaction::None,
            InteractionSpring::default(),
            Transform::default(),
            UiTransform::default(),
        ))
        .id();

    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update);

    let entity_ref = app.world().entity(entity);
    let node_ref = entity_ref.get_ref::<Node>().unwrap();
    let bg_ref = entity_ref.get_ref::<BackgroundColor>().unwrap();
    let tf_ref = entity_ref.get_ref::<Transform>().unwrap();
    let ui_tf_ref = entity_ref.get_ref::<UiTransform>().unwrap();
    assert!(
        !node_ref.is_changed(),
        "Animating ScaleUniform must not mark Node as Changed"
    );
    assert!(
        !bg_ref.is_changed(),
        "Animating ScaleUniform must not mark BackgroundColor as Changed"
    );
    assert!(
        !tf_ref.is_changed(),
        "Animating ScaleUniform must not mark 3D Transform as Changed"
    );
    assert!(
        ui_tf_ref.is_changed(),
        "Animating ScaleUniform must mark UiTransform as Changed"
    );

    let idle_entity_ref = app.world().entity(idle_spring_entity);
    assert!(
        !idle_entity_ref.get_ref::<Transform>().unwrap().is_changed(),
        "Converged InteractionSpring must not mark Transform as Changed"
    );
    assert!(
        !idle_entity_ref
            .get_ref::<UiTransform>()
            .unwrap()
            .is_changed(),
        "Converged InteractionSpring must not mark UiTransform as Changed"
    );
    assert!(
        !idle_entity_ref
            .get_ref::<InteractionSpring>()
            .unwrap()
            .is_changed(),
        "Converged InteractionSpring must not mark InteractionSpring as Changed"
    );
}

#[test]
fn test_animation_sequence_zero_delay_dispatch_ordering_and_cleanup() {
    let mut app = build_animation_test_app();

    let entity = app
        .world_mut()
        .spawn((
            Node::default(),
            BackgroundColor(Color::srgb(0.5, 0.5, 0.5)),
            UiTransform::IDENTITY,
            AnimationSequence::new(alloc::vec![
                (
                    AnimationTrack::new(
                        AnimationProperty::ScaleUniform,
                        1.0,
                        1.5,
                        0.1,
                        EaseCurve::QuadOut,
                    ),
                    0.0,
                ),
                (
                    AnimationTrack::new(
                        AnimationProperty::ScaleUniform,
                        1.5,
                        1.0,
                        0.1,
                        EaseCurve::QuadIn,
                    ),
                    0.1,
                ),
                (
                    AnimationTrack::new(
                        AnimationProperty::BackgroundColorR,
                        0.5,
                        1.0,
                        0.1,
                        EaseCurve::Linear,
                    ),
                    0.0,
                ),
            ]),
        ))
        .id();

    // Frame 1: delay == 0.0 tracks must dispatch immediately while delay == 0.1 stays queued.
    step_app_secs(&mut app, 0.016);
    let tracks_after_f1 = app
        .world()
        .get::<AnimationTracks>(entity)
        .expect("delay == 0.0 tracks must attach AnimationTracks on frame 1");
    assert_eq!(tracks_after_f1.0.len(), 2);
    let seq_after_f1 = app
        .world()
        .get::<AnimationSequence>(entity)
        .expect("pending delay == 0.1 track must remain in AnimationSequence");
    assert_eq!(seq_after_f1.tracks.len(), 1);

    // Mid pop phase: scale must rise above 1.0 and red channel must rise above 0.5.
    step_app_secs(&mut app, 0.05);
    let mid_scale = app.world().get::<UiTransform>(entity).unwrap().scale.x;
    let mid_red = app
        .world()
        .get::<BackgroundColor>(entity)
        .unwrap()
        .0
        .to_srgba()
        .red;
    assert!(
        mid_scale > 1.1 && mid_scale <= 1.5,
        "Expected pop scale in (1.1, 1.5], got {mid_scale}"
    );
    assert!(mid_red > 0.6, "Expected red flash > 0.6, got {mid_red}");

    // Cross 0.1s threshold: delayed return track dispatches and AnimationSequence is removed.
    step_app_secs(&mut app, 0.05);
    assert!(
        app.world().get::<AnimationSequence>(entity).is_none(),
        "Completed AnimationSequence must be removed cleanly"
    );
    assert!(
        app.world().get::<AnimationTracks>(entity).is_some(),
        "Delayed phase-2 track must now be active"
    );

    // Finish phase-2 return track and verify full cleanup at exact target scale 1.0.
    step_app_secs(&mut app, 0.12);
    assert!(
        app.world().get::<AnimationTracks>(entity).is_none(),
        "Finished AnimationTracks must be removed cleanly"
    );
    let final_scale = app.world().get::<UiTransform>(entity).unwrap().scale.x;
    assert!(
        (final_scale - 1.0).abs() < 1e-5,
        "Expected final scale 1.0, got {final_scale}"
    );
}

#[test]
fn test_animation_sequence_non_finite_delay_and_same_frame_order() {
    let mut app = build_animation_test_app();

    let entity = app
        .world_mut()
        .spawn((
            UiTransform::IDENTITY,
            AnimationSequence::new(alloc::vec![
                (
                    AnimationTrack::new(
                        AnimationProperty::TranslateX,
                        0.0,
                        80.0,
                        0.0,
                        EaseCurve::Linear,
                    ),
                    0.05,
                ),
                (
                    AnimationTrack::new(
                        AnimationProperty::TranslateX,
                        0.0,
                        20.0,
                        0.0,
                        EaseCurve::Linear,
                    ),
                    0.0,
                ),
                (
                    AnimationTrack::new(
                        AnimationProperty::TranslateY,
                        0.0,
                        42.0,
                        0.0,
                        EaseCurve::Linear,
                    ),
                    f32::NAN,
                ),
            ]),
        ))
        .id();

    // A single 0.08s step triggers all three tracks; later delay (0.05 -> 80.0) must apply last.
    step_app_secs(&mut app, 0.08);
    assert!(app.world().get::<AnimationSequence>(entity).is_none());

    step_app_secs(&mut app, 0.016);
    assert!(app.world().get::<AnimationTracks>(entity).is_none());
    let ui_tf = app.world().get::<UiTransform>(entity).unwrap();
    assert_eq!(ui_tf.translation.x, Val::Px(80.0));
    assert_eq!(ui_tf.translation.y, Val::Px(42.0));
}

#[test]
fn test_zero_and_non_finite_duration_complete_without_nan() {
    let mut app = build_animation_test_app();

    let mut tracks = AnimationTracks::default();
    tracks.add(AnimationTrack::new(
        AnimationProperty::Width,
        10.0,
        240.0,
        0.0,
        EaseCurve::Linear,
    ));
    tracks.add(AnimationTrack::new(
        AnimationProperty::Height,
        20.0,
        120.0,
        -0.5,
        EaseCurve::CubicOut,
    ));
    tracks.add(
        AnimationTrack::new(
            AnimationProperty::Opacity,
            0.0,
            0.75,
            0.0,
            EaseCurve::QuadInOut,
        )
        .with_looping(true),
    );
    tracks.add(AnimationTrack::new(
        AnimationProperty::TranslateX,
        0.0,
        64.0,
        f32::NAN,
        EaseCurve::Spring {
            stiffness: -10.0,
            damping: f32::NAN,
        },
    ));

    let entity = app
        .world_mut()
        .spawn((
            Node::default(),
            BackgroundColor(Color::WHITE),
            UiTransform::IDENTITY,
            tracks,
        ))
        .id();

    let single_entity = app
        .world_mut()
        .spawn((
            Node::default(),
            AnimationTrack::new(AnimationProperty::Left, 5.0, 55.0, 0.0, EaseCurve::Linear),
        ))
        .id();

    // Even with dt == 0.0, zero-duration tracks must never divide 0.0 / 0.0 into NaN.
    app.world_mut().run_schedule(Update);

    let node = app.world().get::<Node>(entity).unwrap();
    assert_eq!(node.width, Val::Px(240.0));
    assert_eq!(node.height, Val::Px(120.0));
    let bg = app
        .world()
        .get::<BackgroundColor>(entity)
        .unwrap()
        .0
        .to_srgba();
    assert!(bg.alpha.is_finite() && (bg.alpha - 0.75).abs() < 1e-5);
    let ui_tf = app.world().get::<UiTransform>(entity).unwrap();
    assert_eq!(ui_tf.translation.x, Val::Px(64.0));
    let neg_spring = EaseCurve::Spring {
        stiffness: -10.0,
        damping: 5.0,
    };
    assert!(neg_spring.evaluate(0.5).is_finite());
    assert_eq!(neg_spring.evaluate(1.0), 1.0);
    assert!(app.world().get::<AnimationTracks>(entity).is_none());

    let single_node = app.world().get::<Node>(single_entity).unwrap();
    assert_eq!(single_node.left, Val::Px(55.0));
    assert!(app.world().get::<AnimationTrack>(single_entity).is_none());
}

#[test]
fn test_looping_animation_track_wraps_seamlessly_across_multi_cycle_spikes() {
    let mut app = build_animation_test_app();

    let entity = app
        .world_mut()
        .spawn((
            UiTransform::IDENTITY,
            AnimationTracks::new(
                AnimationTrack::new(
                    AnimationProperty::TranslateX,
                    0.0,
                    100.0,
                    1.0,
                    EaseCurve::Linear,
                )
                .with_looping(true),
            ),
        ))
        .id();

    let single_loop = app
        .world_mut()
        .spawn((
            UiTransform::IDENTITY,
            AnimationTrack::new(
                AnimationProperty::Rotation,
                0.0,
                core::f32::consts::TAU,
                2.0,
                EaseCurve::Linear,
            )
            .with_looping(true),
        ))
        .id();

    step_app_secs(&mut app, 0.25);
    let Val::Px(x1) = app
        .world()
        .get::<UiTransform>(entity)
        .unwrap()
        .translation
        .x
    else {
        panic!("expected Val::Px translation.x");
    };
    assert!((x1 - 25.0).abs() < 1e-3, "Expected 25.0, got {x1}");

    // Advance by 3.5s in one hitch (total 3.75s -> rem_euclid(1.0) == 0.75 -> 75.0).
    step_app_secs(&mut app, 3.5);
    let Val::Px(x2) = app
        .world()
        .get::<UiTransform>(entity)
        .unwrap()
        .translation
        .x
    else {
        panic!("expected Val::Px translation.x");
    };
    assert!((x2 - 75.0).abs() < 1e-3, "Expected 75.0, got {x2}");
    let tracks = app
        .world()
        .get::<AnimationTracks>(entity)
        .expect("Looping track must remain active across multi-cycle frames");
    assert!(tracks.0[0].active);
    assert!((tracks.0[0].elapsed - 0.75).abs() < 1e-4);

    // Advance another 0.4s -> 1.15.rem_euclid(1.0) == 0.15 -> 15.0 (zero overshoot past 100.0).
    step_app_secs(&mut app, 0.4);
    let Val::Px(x3) = app
        .world()
        .get::<UiTransform>(entity)
        .unwrap()
        .translation
        .x
    else {
        panic!("expected Val::Px translation.x");
    };
    assert!((x3 - 15.0).abs() < 1e-3, "Expected 15.0, got {x3}");

    // Standalone looping AnimationTrack must also still be active with finite rotation.
    let single_track = app
        .world()
        .get::<AnimationTrack>(single_loop)
        .expect("Standalone looping AnimationTrack must remain attached");
    assert!(single_track.active);
    assert!((single_track.elapsed - 0.15).abs() < 1e-3);
    assert!(
        app.world()
            .get::<UiTransform>(single_loop)
            .unwrap()
            .rotation
            .as_radians()
            .is_finite()
    );
}

#[test]
fn test_interaction_spring_monotonic_stability_under_009s_and_050s_spikes() {
    for spike_dt in [0.09_f32, 0.5_f32] {
        let mut app = build_animation_test_app();
        let entity = app
            .world_mut()
            .spawn((
                Interaction::Pressed,
                InteractionSpring::default(),
                Transform::default(),
                UiTransform::default(),
            ))
            .id();

        let mut prev_scale = 1.0_f32;
        let mut prev_y = 0.0_f32;
        for step in 0..12 {
            step_app_secs(&mut app, spike_dt);
            let tf = app.world().get::<Transform>(entity).unwrap();
            let scale = tf.scale.x;
            let y = tf.translation.y;
            assert!(
                scale.is_finite() && y.is_finite(),
                "Non-finite spring output at dt={spike_dt} step={step}"
            );
            assert!(
                scale <= prev_scale + 1e-6 && scale >= 0.975 - 1e-6,
                "Scale overshot or rang at dt={spike_dt} step={step}: prev={prev_scale}, cur={scale}"
            );
            assert!(
                y >= prev_y - 1e-6 && y <= 1.0 + 1e-6,
                "TranslateY overshot or rang at dt={spike_dt} step={step}: prev={prev_y}, cur={y}"
            );
            prev_scale = scale;
            prev_y = y;
        }

        let settled_tf = app.world().get::<Transform>(entity).unwrap();
        let settled_ui = app.world().get::<UiTransform>(entity).unwrap();
        let settled_spring = app.world().get::<InteractionSpring>(entity).unwrap();
        assert_eq!(settled_tf.scale, Vec3::splat(0.975));
        assert_eq!(settled_tf.translation.y, 1.0);
        assert_eq!(settled_ui.scale, Vec2::splat(0.975));
        assert_eq!(settled_ui.translation.y, Val::Px(1.0));
        assert_eq!(settled_spring.vel_scale, 0.0);
        assert_eq!(settled_spring.vel_y, 0.0);

        // Next frame at rest must generate zero component change mutations.
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(spike_dt));
        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);

        let entity_ref = app.world().entity(entity);
        assert!(!entity_ref.get_ref::<Transform>().unwrap().is_changed());
        assert!(!entity_ref.get_ref::<UiTransform>().unwrap().is_changed());
        assert!(
            !entity_ref
                .get_ref::<InteractionSpring>()
                .unwrap()
                .is_changed()
        );
    }
}

#[test]
fn test_exp2_ease_curves_match_powf_reference_and_cached_motion_v2_converges() {
    for step in 0_u8..=40 {
        let t = f32::from(step) / 40.0;
        let expected_expo_in = if t <= 0.0 {
            0.0
        } else {
            2.0_f32.powf(10.0 * t - 10.0)
        };
        let expected_expo_out = if t >= 1.0 {
            1.0
        } else {
            1.0 - 2.0_f32.powf(-10.0 * t)
        };
        assert!(
            (EaseCurve::ExpoIn.evaluate(t) - expected_expo_in).abs() < 1e-5,
            "ExpoIn mismatch at t={t}"
        );
        assert!(
            (EaseCurve::ExpoOut.evaluate(t) - expected_expo_out).abs() < 1e-5,
            "ExpoOut mismatch at t={t}"
        );
        assert!(EaseCurve::ExpoInOut.evaluate(t).is_finite());
        assert!(EaseCurve::ElasticIn.evaluate(t).is_finite());
        assert!(EaseCurve::ElasticOut.evaluate(t).is_finite());
        assert!(EaseCurve::ElasticInOut.evaluate(t).is_finite());
    }

    let mut app = build_animation_test_app();
    let mut anim = AnimatedNumber::new(0.0);
    anim.set_target(100.0);
    let num_ent = app.world_mut().spawn((anim, Text::new("0"))).id();
    for _ in 0..120 {
        step_app_secs(&mut app, 1.0 / 60.0);
    }
    let settled = app.world().get::<AnimatedNumber>(num_ent);
    assert!(
        settled
            .is_some_and(|n| { (n.spring.value - 100.0).abs() < 1e-3 && n.spring.velocity == 0.0 })
    );

    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update);
    assert!(
        !app.world()
            .entity(num_ent)
            .get_ref::<AnimatedNumber>()
            .is_some_and(|r| r.is_changed()),
        "Settled AnimatedNumber must not churn change trackers"
    );
}
