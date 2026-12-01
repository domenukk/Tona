extern crate alloc;

use alloc::string::String;

use tona_studio_core::{
    intents::automation::{
        AutomationCurveType, ParameterUnit, compute_lane_value, compute_lane_value_log_hz,
        evaluate_curve_easing, handle_automation_intent,
    },
    state::{StudioCore, StudioState, TrackState},
};
use tona_studio_protocol::{
    ids::{Beat, TrackId},
    intent::StudioIntent,
};

fn setup_studio_with_track(track_id: TrackId) -> StudioCore {
    let mut state = StudioState::new();
    let track = TrackState::new(track_id, "Lead Synth", "synth");
    state.tracks.push(track);
    StudioCore::with_state(state)
}

#[test]
fn test_m38_point_crud_and_sorting() {
    let track_id = TrackId(1);
    let mut core = setup_studio_with_track(track_id);
    let lane_id = 0;

    // 1. Add points out of order: beat 4.0, then beat 1.0, then beat 8.0, then beat 2.0
    let intent1 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(4.0),
        value: 400.0,
    };
    let intent2 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(1.0),
        value: 100.0,
    };
    let intent3 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(8.0),
        value: 800.0,
    };
    let intent4 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(2.0),
        value: 200.0,
    };

    let delta1 = handle_automation_intent(core.state_mut(), intent1);
    assert!(delta1.is_ok(), "First upsert failed: {:?}", delta1.err());
    let delta2 = handle_automation_intent(core.state_mut(), intent2);
    assert!(delta2.is_ok(), "Second upsert failed: {:?}", delta2.err());
    let delta3 = handle_automation_intent(core.state_mut(), intent3);
    assert!(delta3.is_ok(), "Third upsert failed: {:?}", delta3.err());
    let delta4 = handle_automation_intent(core.state_mut(), intent4);
    assert!(delta4.is_ok(), "Fourth upsert failed: {:?}", delta4.err());

    let track = core.state().find_track(track_id).expect("track must exist");
    assert_eq!(track.automation_lanes.len(), 1);
    let lane = &track.automation_lanes[0];
    assert_eq!(lane.points.len(), 4);

    // Verify points are sorted by position
    assert!((lane.points[0].position.0 - 1.0).abs() < 1e-6);
    assert!((lane.points[1].position.0 - 2.0).abs() < 1e-6);
    assert!((lane.points[2].position.0 - 4.0).abs() < 1e-6);
    assert!((lane.points[3].position.0 - 8.0).abs() < 1e-6);

    // 2. Move point index 0 (beat 1.0) to beat 5.0 -> should maintain sorted order
    let move_intent = StudioIntent::MoveAutomationPoint {
        track_id,
        lane_id,
        point_index: 0,
        new_position: Beat(5.0),
        new_value: 500.0,
    };
    let move_delta = handle_automation_intent(core.state_mut(), move_intent);
    assert!(
        move_delta.is_ok(),
        "Move point failed: {:?}",
        move_delta.err()
    );

    let lane = &core
        .state()
        .find_track(track_id)
        .expect("track")
        .automation_lanes[0];
    assert_eq!(lane.points.len(), 4);
    assert!((lane.points[0].position.0 - 2.0).abs() < 1e-6);
    assert!((lane.points[1].position.0 - 4.0).abs() < 1e-6);
    assert!((lane.points[2].position.0 - 5.0).abs() < 1e-6);
    assert!((lane.points[3].position.0 - 8.0).abs() < 1e-6);

    // 3. Delete point at index 1 (beat 4.0)
    let del_intent = StudioIntent::DeleteAutomationPoint {
        track_id,
        lane_id,
        point_index: 1,
    };
    let del_delta = handle_automation_intent(core.state_mut(), del_intent);
    assert!(
        del_delta.is_ok(),
        "Delete point failed: {:?}",
        del_delta.err()
    );

    let lane = &core
        .state()
        .find_track(track_id)
        .expect("track")
        .automation_lanes[0];
    assert_eq!(lane.points.len(), 3);
    assert!((lane.points[0].position.0 - 2.0).abs() < 1e-6);
    assert!((lane.points[1].position.0 - 5.0).abs() < 1e-6);
    assert!((lane.points[2].position.0 - 8.0).abs() < 1e-6);
}

#[test]
fn test_m38_curve_types_and_tension_updates() {
    let track_id = TrackId(10);
    let mut core = setup_studio_with_track(track_id);
    let lane_id = 1;

    let p0 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(0.0),
        value: 0.0,
    };
    let p1 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(4.0),
        value: 1.0,
    };
    assert!(handle_automation_intent(core.state_mut(), p0).is_ok());
    assert!(handle_automation_intent(core.state_mut(), p1).is_ok());

    // Set curve to #exp with tension 0.5
    let curve_intent = StudioIntent::SetAutomationCurve {
        track_id,
        lane_id,
        segment_index: 0,
        curve_type: String::from("#exp"),
        tension: 0.5,
    };
    let curve_delta = handle_automation_intent(core.state_mut(), curve_intent);
    assert!(
        curve_delta.is_ok(),
        "Set curve failed: {:?}",
        curve_delta.err()
    );

    let lane = &core
        .state()
        .find_track(track_id)
        .expect("track")
        .automation_lanes[0];
    assert_eq!(lane.points[0].curve_type, "exp");
    assert!((lane.points[0].tension - 0.5).abs() < 1e-6);

    // Set curve to #smooth with tension -0.25
    let smooth_intent = StudioIntent::SetAutomationCurve {
        track_id,
        lane_id,
        segment_index: 0,
        curve_type: String::from("#smooth"),
        tension: -0.25,
    };
    assert!(handle_automation_intent(core.state_mut(), smooth_intent).is_ok());

    let lane = &core
        .state()
        .find_track(track_id)
        .expect("track")
        .automation_lanes[0];
    assert_eq!(lane.points[0].curve_type, "smooth");
    assert!((lane.points[0].tension - (-0.25)).abs() < 1e-6);
}

#[test]
fn test_m38_cutoff_curve_interpolation_accurate() {
    // b) Drawing a 2-point lead.lpf.cutoff lane (1: 200.hz 5: 4.khz #smooth) computes curve interpolation accurately.
    let track_id = TrackId(42);
    let mut core = setup_studio_with_track(track_id);
    let lane_id = 0;

    let p1 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(1.0),
        value: 200.0,
    };
    let p2 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id,
        position: Beat(5.0),
        value: 4000.0,
    };
    assert!(handle_automation_intent(core.state_mut(), p1).is_ok());
    assert!(handle_automation_intent(core.state_mut(), p2).is_ok());

    let set_curve = StudioIntent::SetAutomationCurve {
        track_id,
        lane_id,
        segment_index: 0,
        curve_type: String::from("#smooth"),
        tension: 0.0,
    };
    assert!(handle_automation_intent(core.state_mut(), set_curve).is_ok());

    let lane = &core
        .state()
        .find_track(track_id)
        .expect("track")
        .automation_lanes[0];

    // Endpoint 1: beat 1.0 should be 200.0 Hz
    let val_1 = compute_lane_value_log_hz(lane, Beat(1.0)).expect("value at beat 1");
    assert!(
        (val_1 - 200.0).abs() < 1e-3,
        "Expected 200 Hz at beat 1, got {val_1}"
    );

    // Endpoint 2: beat 5.0 should be 4000.0 Hz
    let val_5 = compute_lane_value_log_hz(lane, Beat(5.0)).expect("value at beat 5");
    assert!(
        (val_5 - 4000.0).abs() < 1e-3,
        "Expected 4000 Hz at beat 5, got {val_5}"
    );

    // Midpoint: beat 3.0 (t = 0.5 of 4 beats)
    // For #smooth with tension 0.0:
    // u(0.5) = 0.5 * (1 - cos(pi * 0.5)) = 0.5
    // In log-Hz: 200 * (4000/200)^0.5 = 200 * sqrt(20) = 894.42719 Hz
    let val_3 = compute_lane_value_log_hz(lane, Beat(3.0)).expect("value at beat 3");
    let expected_mid = 200.0 * 20.0_f64.sqrt();
    assert!(
        ((val_3 as f64) - expected_mid).abs() < 1.0,
        "Expected ~{expected_mid} Hz at beat 3, got {val_3}"
    );

    // Linear value interpolation at beat 3:
    // 200 + (4000 - 200) * 0.5 = 2100.0
    let val_3_lin =
        compute_lane_value(lane, Beat(3.0), ParameterUnit::Linear).expect("lin at beat 3");
    assert!(
        (val_3_lin - 2100.0).abs() < 1e-3,
        "Expected 2100 at beat 3 linear, got {val_3_lin}"
    );

    // Quarter-point: beat 2.0 (t = 0.25)
    // u = 0.5 * (1 - cos(pi * 0.25)) = 0.5 * (1 - sqrt(2)/2) ≈ 0.1464466
    let val_2 = compute_lane_value_log_hz(lane, Beat(2.0)).expect("value at beat 2");
    assert!(
        val_2 > 200.0 && val_2 < val_3,
        "Quarter point must be monotonic"
    );

    // Three-quarter-point: beat 4.0 (t = 0.75)
    let val_4 = compute_lane_value_log_hz(lane, Beat(4.0)).expect("value at beat 4");
    assert!(
        val_4 > val_3 && val_4 < 4000.0,
        "Three-quarter point must be monotonic"
    );
}

#[test]
fn test_m38_all_curve_types_evaluation() {
    // Lin
    let lin_0 = evaluate_curve_easing(0.0, AutomationCurveType::Lin, 0.0);
    let lin_mid = evaluate_curve_easing(0.5, AutomationCurveType::Lin, 0.0);
    let lin_1 = evaluate_curve_easing(1.0, AutomationCurveType::Lin, 0.0);
    assert!((lin_0 - 0.0).abs() < 1e-6);
    assert!((lin_mid - 0.5).abs() < 1e-6);
    assert!((lin_1 - 1.0).abs() < 1e-6);

    // Exp (t^3)
    let exp_0 = evaluate_curve_easing(0.0, AutomationCurveType::Exp, 0.0);
    let exp_mid = evaluate_curve_easing(0.5, AutomationCurveType::Exp, 0.0);
    let exp_1 = evaluate_curve_easing(1.0, AutomationCurveType::Exp, 0.0);
    assert!((exp_0 - 0.0).abs() < 1e-6);
    assert!((exp_mid - 0.125).abs() < 1e-6);
    assert!((exp_1 - 1.0).abs() < 1e-6);

    // Step (0 until 1.0)
    let step_0 = evaluate_curve_easing(0.0, AutomationCurveType::Step, 0.0);
    let step_almost = evaluate_curve_easing(0.999, AutomationCurveType::Step, 0.0);
    let step_1 = evaluate_curve_easing(1.0, AutomationCurveType::Step, 0.0);
    assert_eq!(step_0, 0.0);
    assert_eq!(step_almost, 0.0);
    assert_eq!(step_1, 1.0);

    // Smooth (half-cosine)
    let sm_0 = evaluate_curve_easing(0.0, AutomationCurveType::Smooth, 0.0);
    let sm_mid = evaluate_curve_easing(0.5, AutomationCurveType::Smooth, 0.0);
    let sm_1 = evaluate_curve_easing(1.0, AutomationCurveType::Smooth, 0.0);
    assert!((sm_0 - 0.0).abs() < 1e-6);
    assert!((sm_mid - 0.5).abs() < 1e-6);
    assert!((sm_1 - 1.0).abs() < 1e-6);

    // Tension warping
    let sm_mid_pos_tension = evaluate_curve_easing(0.5, AutomationCurveType::Smooth, 0.5);
    assert!(
        sm_mid_pos_tension > sm_mid,
        "Positive tension increases midpoint easing"
    );
    let sm_mid_neg_tension = evaluate_curve_easing(0.5, AutomationCurveType::Smooth, -0.5);
    assert!(
        sm_mid_neg_tension < sm_mid,
        "Negative tension decreases midpoint easing"
    );
}

#[test]
fn test_m38_out_of_bounds_and_error_handling() {
    let track_id = TrackId(99);
    let mut core = setup_studio_with_track(track_id);

    // Non-existent track error
    let bad_track_intent = StudioIntent::UpsertAutomationPoint {
        track_id: TrackId(9999),
        lane_id: 0,
        position: Beat(0.0),
        value: 1.0,
    };
    let res = handle_automation_intent(core.state_mut(), bad_track_intent);
    assert!(res.is_err(), "Must reject non-existent track");

    // Move out-of-bounds point index
    let bad_move_intent = StudioIntent::MoveAutomationPoint {
        track_id,
        lane_id: 0,
        point_index: 10,
        new_position: Beat(1.0),
        new_value: 2.0,
    };
    let res = handle_automation_intent(core.state_mut(), bad_move_intent);
    assert!(res.is_err(), "Must reject out-of-bounds point index");

    // Delete out-of-bounds point index
    let bad_del_intent = StudioIntent::DeleteAutomationPoint {
        track_id,
        lane_id: 0,
        point_index: 5,
    };
    let res = handle_automation_intent(core.state_mut(), bad_del_intent);
    assert!(res.is_err(), "Must reject out-of-bounds delete point index");

    // Invalid curve type rejection
    let p0 = StudioIntent::UpsertAutomationPoint {
        track_id,
        lane_id: 0,
        position: Beat(0.0),
        value: 10.0,
    };
    assert!(handle_automation_intent(core.state_mut(), p0).is_ok());

    let bad_curve_intent = StudioIntent::SetAutomationCurve {
        track_id,
        lane_id: 0,
        segment_index: 0,
        curve_type: String::from("unknown_curve"),
        tension: 0.0,
    };
    let res = handle_automation_intent(core.state_mut(), bad_curve_intent);
    assert!(res.is_err(), "Must reject invalid curve type");
}
