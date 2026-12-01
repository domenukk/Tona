use bevy::prelude::*;
use vut_audio::widgets::automation_curve::{
    AutomationCurve, AutomationCurveState, CurvePointView, TensionHandleView,
};

#[test]
fn test_automation_curve_initialization() {
    let mut harness = vut_audio::new_audio_test_harness();
    let widget = AutomationCurve::new();

    let entity = harness.spawn(widget);
    harness.tick(2);

    // Verify state exists
    let state = harness.get::<AutomationCurveState>(entity);
    assert_eq!(state.points.len(), 3);
    assert_eq!(state.tensions.len(), 2);

    // Verify child views (points and tension handles) are spawned
    let points = harness.query_entities::<CurvePointView>();
    assert_eq!(points.len(), 3);

    let tensions = harness.query_entities::<TensionHandleView>();
    assert_eq!(tensions.len(), 2);
}

#[test]
fn test_automation_curve_mutation() {
    let mut harness = vut_audio::new_audio_test_harness();
    let widget = AutomationCurve::new();

    let entity = harness.spawn(widget);
    harness.tick(2);

    // Mutate state
    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<AutomationCurveState>(entity)
            .unwrap();
        state.points.insert(1, Vec2::new(0.25, 0.25));
        state.tensions.insert(1, 0.1);
    }

    harness.tick(2);

    // Verify updated view counts
    let points = harness.query_entities::<CurvePointView>();
    assert_eq!(points.len(), 4);

    let tensions = harness.query_entities::<TensionHandleView>();
    assert_eq!(tensions.len(), 3);
}

#[test]
fn test_cubic_bezier_2d_evaluation() {
    use vut_audio::widgets::automation_curve::{BezierControlPoints, evaluate_cubic_bezier_2d};

    let p0 = Vec2::new(0.0, 0.0);
    let p3 = Vec2::new(1.0, 1.0);
    let bez = BezierControlPoints {
        control_x1: 0.25,
        control_y1: 0.0,
        control_x2: 0.75,
        control_y2: 1.0,
    };

    let p1 = p0
        + Vec2::new(
            (p3.x - p0.x) * bez.control_x1,
            (p3.y - p0.y) * bez.control_y1,
        );
    let p2 = p0
        + Vec2::new(
            (p3.x - p0.x) * bez.control_x2,
            (p3.y - p0.y) * bez.control_y2,
        );

    let start = evaluate_cubic_bezier_2d(p0, p1, p2, p3, 0.0);
    let mid = evaluate_cubic_bezier_2d(p0, p1, p2, p3, 0.5);
    let end = evaluate_cubic_bezier_2d(p0, p1, p2, p3, 1.0);

    assert_eq!(start, p0);
    assert_eq!(end, p3);
    assert_eq!(mid.x, 0.5);
    assert_eq!(mid.y, 0.5);
}
