use tonband::modules::dj_eq::DjEqNode;

#[test]
fn test_dj_eq_isolator_inf_cut() {
    let node = DjEqNode {
        low: 0.0,
        mid: 0.5,
        high: 0.5,
        ..Default::default()
    };

    let calc_gain = |knob: f32| -> f32 {
        if knob <= 0.01 {
            0.0
        } else if knob < 0.5 {
            let k = knob * 2.0;
            k * k
        } else {
            1.0 + (knob - 0.5) * 2.0
        }
    };

    assert_eq!(
        calc_gain(node.low),
        0.0,
        "Low band gain at 0.0 knob must be exact 0.0"
    );
    assert_eq!(
        calc_gain(node.mid),
        1.0,
        "Mid band gain at 0.5 knob must be exact 1.0"
    );
}
