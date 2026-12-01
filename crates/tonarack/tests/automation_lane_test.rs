use audio_engine::data_model::automation::{AutomationLane, AutomationPoint, CurveType};

#[test]
fn test_automation_lane_linear() {
    let mut lane = AutomationLane::<f32>::default();
    lane.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.0,
        curve: CurveType::Linear,
    });
    lane.points.push(AutomationPoint {
        position_beats: 2.0,
        value: 1.0,
        curve: CurveType::Linear,
    });

    assert_eq!(lane.evaluate_at(-1.0), 0.0);
    assert_eq!(lane.evaluate_at(0.0), 0.0);
    assert_eq!(lane.evaluate_at(1.0), 0.5);
    assert_eq!(lane.evaluate_at(2.0), 1.0);
    assert_eq!(lane.evaluate_at(3.0), 1.0);
}

#[test]
fn test_automation_lane_bezier() {
    let mut lane = AutomationLane::<f32>::default();
    lane.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.0,
        curve: CurveType::Bezier {
            control_x1: 0.0,
            control_y1: 1.0,
            control_x2: 1.0,
            control_y2: 0.0,
        },
    });
    lane.points.push(AutomationPoint {
        position_beats: 1.0,
        value: 1.0,
        curve: CurveType::Linear,
    });

    let val_mid = lane.evaluate_at(0.5);
    assert!(val_mid > 0.0 && val_mid < 1.0);
    assert_eq!(lane.evaluate_at(0.0), 0.0);
    assert_eq!(lane.evaluate_at(1.0), 1.0);
}

#[test]
fn test_automation_lane_hold() {
    let mut lane = AutomationLane::<f32>::default();
    lane.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.5,
        curve: CurveType::Hold,
    });
    lane.points.push(AutomationPoint {
        position_beats: 1.0,
        value: 1.0,
        curve: CurveType::Linear,
    });

    assert_eq!(lane.evaluate_at(0.0), 0.5);
    assert_eq!(lane.evaluate_at(0.5), 0.5);
    assert_eq!(lane.evaluate_at(0.999), 0.5);
    assert_eq!(lane.evaluate_at(1.0), 1.0);
}
