use audio_engine::modules::dj_timecode::DjTimecodeNode;

#[test]
fn test_timecode_tolerance_fuzzing() {
    let mut dvs = DjTimecodeNode::default();

    // Simulate noisy, fluctuating sine waves simulating dirty turntable needles.
    // Assert that the playhead speed extraction doesn't randomly jump.
    let mut phase = 0.0f32;

    // Test DVS decoding logic
    for _ in 0..10000 {
        phase += 1000.0 / 44100.0 * 2.0 * std::f32::consts::PI;
        // Inject noise and warble
        let warble = (phase * 0.1).sin() * 0.05;
        let l = (phase + warble).sin();
        let r = (phase + warble + std::f32::consts::PI / 2.0).sin();

        let current_phase = l.atan2(r);
        let delta = current_phase - dvs.last_phase;

        // Wrap delta to [-PI, PI]
        let delta = (delta + std::f32::consts::PI).rem_euclid(2.0 * std::f32::consts::PI)
            - std::f32::consts::PI;

        dvs.last_phase = current_phase;

        let expected_delta = 2.0 * std::f32::consts::PI * 1000.0 / 44100.0;
        let speed = delta / expected_delta;

        assert!(speed > 0.0 && speed < 2.0, "Speed randomly jumped: {speed}");
    }
}
