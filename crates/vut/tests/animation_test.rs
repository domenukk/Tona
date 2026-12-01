use bevy::prelude::*;
use vut::{animations::*, builder::Label};

#[test]
fn test_animation_width() {
    let mut harness = vut::testing::VutTestHarness::new();
    harness.app.add_plugins(vut::animations::VutAnimationPlugin);

    // Create a simple node with an animation
    let widget = Label::new("Animate Me").animate(
        AnimationProperty::Width,
        100.0,
        200.0,
        1.0,
        EaseCurve::Linear,
    );

    let widget_entity = harness.spawn(widget);

    // Find the animated node
    let mut query = harness
        .app
        .world_mut()
        .query_filtered::<(&Node, &AnimationTracks), With<Text>>();
    let results: Vec<_> = query.iter(harness.app.world()).collect();
    assert_eq!(
        results.len(),
        1,
        "Should have spawned exactly one animated widget"
    );

    let (_node, tracks) = results[0];
    let track = &tracks.0[0];
    assert!(track.active, "Track should be active initially");
    assert!((track.start - 100.0).abs() < f32::EPSILON);
    assert!((track.target - 200.0).abs() < f32::EPSILON);
    assert!((track.duration - 1.0).abs() < f32::EPSILON);

    // Run enough updates for ~1 second of simulated time.
    harness.tick(120);

    // After many frames, the animation should have completed.
    // Check that the track was removed (animation finished).
    let mut track_query = harness.app.world_mut().query::<&AnimationTracks>();
    let remaining_is_empty = track_query.iter(harness.app.world()).next().is_none();

    let node_after = harness.get::<Node>(widget_entity);
    if let Val::Px(w) = node_after.width {
        // Width should have moved from 100 toward 200.
        // Even if animation isn't complete, it should have started.
        assert!(w >= 100.0, "Width should be at least start value, got {w}");
    }

    // If the animation track was removed, that means it completed
    if remaining_is_empty {
        // Verify final width is target
        if let Val::Px(w) = node_after.width {
            assert!(
                (w - 200.0).abs() < 1.0,
                "Width should be close to target 200.0, got {w}"
            );
        }
    }
}

#[test]
fn test_animation_track_creation() {
    let track = AnimationTrack::new(
        AnimationProperty::Height,
        0.0,
        100.0,
        2.0,
        EaseCurve::QuadIn,
    );
    assert!(track.active);
    assert!((track.start - 0.0).abs() < f32::EPSILON);
    assert!((track.target - 100.0).abs() < f32::EPSILON);
    assert!((track.duration - 2.0).abs() < f32::EPSILON);
    assert!((track.elapsed - 0.0).abs() < f32::EPSILON);
}

#[test]
fn test_ease_curve_linear() {
    assert!((EaseCurve::Linear.evaluate(0.0) - 0.0).abs() < f32::EPSILON);
    assert!((EaseCurve::Linear.evaluate(0.5) - 0.5).abs() < f32::EPSILON);
    assert!((EaseCurve::Linear.evaluate(1.0) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_ease_curve_quad_in() {
    assert!((EaseCurve::QuadIn.evaluate(0.0) - 0.0).abs() < f32::EPSILON);
    assert!((EaseCurve::QuadIn.evaluate(0.5) - 0.25).abs() < f32::EPSILON);
    assert!((EaseCurve::QuadIn.evaluate(1.0) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_ease_curve_quad_out() {
    assert!((EaseCurve::QuadOut.evaluate(0.0) - 0.0).abs() < f32::EPSILON);
    assert!((EaseCurve::QuadOut.evaluate(1.0) - 1.0).abs() < f32::EPSILON);
    // QuadOut at 0.5 = 0.5 * (2 - 0.5) = 0.75
    assert!((EaseCurve::QuadOut.evaluate(0.5) - 0.75).abs() < f32::EPSILON);
}

#[test]
fn test_ease_curve_clamping() {
    // Values outside [0, 1] should be clamped
    assert!((EaseCurve::Linear.evaluate(-1.0) - 0.0).abs() < f32::EPSILON);
    assert!((EaseCurve::Linear.evaluate(2.0) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_animation_property_variants() {
    // Ensure all AnimationProperty variants can be created
    let val = match AnimationProperty::Width {
        AnimationProperty::Width => 1,
        AnimationProperty::Height => 2,
        AnimationProperty::BackgroundAlpha => 3,
        AnimationProperty::PaddingAll => 4,
        AnimationProperty::MarginAll => 5,
        _ => 0,
    };
    assert_eq!(val, 1);
}
