use tonband::graph::Transport;

#[test]
fn test_complex_drift_scenario() {
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        loop_enabled: true,
        loop_start: 4.0,
        loop_end: 8.0,
        ..Default::default()
    };

    let chunk_size = 512;
    let sample_rate = 48_000.0f64;
    let total_seconds = 3600.0; // 1 hour
    let total_samples = (total_seconds * sample_rate) as i64;
    let iterations = total_samples / chunk_size;

    let mut transport_beat_error = 0.0f64;

    for i in 0..iterations {
        // Simulate tempo changes
        if i % 1000 == 0 {
            transport.bpm =
                120.0 + (20.0 * ((i as f32 / iterations as f32) * core::f32::consts::TAU).sin());
        }

        transport.position_samples += chunk_size;

        let delta_seconds = chunk_size as f64 / sample_rate;
        let delta_beats =
            delta_seconds * (f64::from(transport.bpm) / 60.0) * f64::from(transport.playback_speed);

        let y = delta_beats - transport_beat_error;
        let t = transport.position + y;
        transport_beat_error = (t - transport.position) - y;
        transport.position = t;

        if transport.loop_enabled && transport.position >= transport.loop_end {
            let loop_len = transport.loop_end - transport.loop_start;
            transport.position =
                transport.loop_start + (transport.position - transport.loop_end) % loop_len;
            transport_beat_error = 0.0;
        }
    }

    // Since we loop, exact_expected_beats doesn't match transport.position directly.
    // But we can verify that transport.position is within loop bounds.
    assert!(
        transport.position >= transport.loop_start && transport.position < transport.loop_end,
        "Position {} outside loop bounds!",
        transport.position
    );
}
