use tonband::data_model::automation::{AutomationLane, AutomationPoint, CurveType};

#[test]
fn test_automation_lane_linear_no_loop() {
    let lane = AutomationLane::<f32> {
        points: vec![
            AutomationPoint {
                position_beats: 0.0,
                value: 0.0,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: 1.0,
                value: 1.0,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: 2.0,
                value: 0.0,
                curve: CurveType::Linear,
            },
        ],
        loop_start_idx: None,
        loop_end_idx: None,
    };

    assert_eq!(lane.evaluate_at(0.0), 0.0);
    assert_eq!(lane.evaluate_at(0.5), 0.5);
    assert_eq!(lane.evaluate_at(1.0), 1.0);
    assert_eq!(lane.evaluate_at(1.5), 0.5);
    assert_eq!(lane.evaluate_at(2.0), 0.0);
    assert_eq!(lane.evaluate_at(3.0), 0.0);
}

#[test]
fn test_automation_lane_linear_loop() {
    let lane = AutomationLane::<f32> {
        points: vec![
            AutomationPoint {
                position_beats: 0.0,
                value: 0.0,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: 1.0,
                value: 1.0,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: 2.0,
                value: 0.0,
                curve: CurveType::Linear,
            },
        ],
        loop_start_idx: Some(1),
        loop_end_idx: Some(2),
    };

    // Before loop
    assert_eq!(lane.evaluate_at(0.0), 0.0);
    assert_eq!(lane.evaluate_at(0.5), 0.5);
    assert_eq!(lane.evaluate_at(1.0), 1.0);

    // First loop iteration (time=1.0 to 2.0)
    assert_eq!(lane.evaluate_at(1.5), 0.5);
    // At loop end point, wraps back to loop start
    assert_eq!(lane.evaluate_at(2.0), 1.0);

    // Second loop iteration (mapped time=1.5)
    assert_eq!(lane.evaluate_at(2.5), 0.5);
    assert_eq!(lane.evaluate_at(3.0), 1.0);
}

#[test]
fn test_automation_lane_spline() {
    let lane = AutomationLane::<f32> {
        points: vec![
            AutomationPoint {
                position_beats: 0.0,
                value: 0.0,
                curve: CurveType::Bezier {
                    control_x1: 0.5,
                    control_y1: 0.0,
                    control_x2: 0.5,
                    control_y2: 1.0,
                },
            },
            AutomationPoint {
                position_beats: 1.0,
                value: 1.0,
                curve: CurveType::Linear,
            },
        ],
        loop_start_idx: None,
        loop_end_idx: None,
    };

    let v_start = lane.evaluate_at(0.0);
    let v_mid = lane.evaluate_at(0.5);
    let v_end = lane.evaluate_at(1.0);

    assert_eq!(v_start, 0.0);
    assert_eq!(v_end, 1.0);
    assert!(v_mid > 0.0 && v_mid < 1.0); // Simple check for bezier evaluation
}
