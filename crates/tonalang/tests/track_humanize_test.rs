//! Tests for per-track humanize and micro-timing directives (.humanize(...)) in `Tona`.

use tonalang::compile;

#[test]
fn test_tona_track_humanize_jitter_distribution() {
    let script = r"
        bpm: 120
        lead = PolySynth()
        #main 100beats {
            lead ([C4:1beat@0.8] * 100)
            lead.humanize(timing: 5ms, velocity: 0.1)
        }
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("compile tona graph");

    let note_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();

    assert_eq!(
        note_events.len(),
        100,
        "Expected exactly 100 note events, got {}",
        note_events.len()
    );

    let bpm = 120.0;
    let ms_per_beat = 60_000.0 / bpm; // 500 ms per beat at 120 bpm

    let mut dt_ms_list = Vec::with_capacity(100);
    let mut vel_list = Vec::with_capacity(100);

    for (i, ev) in note_events.iter().enumerate() {
        let nominal_beat = i as f64 * 1.0;
        let actual_beat = ev.time_in_beats;
        let dt_beats = actual_beat - nominal_beat;
        let dt_ms = dt_beats * ms_per_beat;

        dt_ms_list.push(dt_ms);

        let vel = ev
            .params
            .get("velocity")
            .or_else(|| ev.params.get("vel"))
            .and_then(serde_json::Value::as_f64)
            .expect("note event has velocity param");
        vel_list.push(vel);

        // Verify bounds: Δt ∈ [-5.001 ms, +5.001 ms]
        assert!(
            (-5.001..=5.001).contains(&dt_ms),
            "Event {i} timing offset {dt_ms:.4} ms exceeded [-5.0, +5.0] ms bound"
        );
    }

    // Statistical checks on timing jitter distribution
    let n = dt_ms_list.len() as f64;
    let mean_dt_ms: f64 = dt_ms_list.iter().sum::<f64>() / n;
    let variance_ms: f64 = dt_ms_list
        .iter()
        .map(|&x| (x - mean_dt_ms).powi(2))
        .sum::<f64>()
        / (n - 1.0);
    let std_dev_ms = variance_ms.sqrt();

    // Mean should be close to 0.0 ms
    assert!(
        mean_dt_ms.abs() < 0.6,
        "Expected mean jitter ≈ 0.0 ms, got {mean_dt_ms:.4} ms"
    );

    // Standard deviation should be ≈ timing / 3.0 ≈ 5.0 / 3.0 ≈ 1.67 ms (between 1.1 ms and 2.1 ms)
    assert!(
        (1.1..=2.1).contains(&std_dev_ms),
        "Expected std dev ≈ 1.67 ms, got {std_dev_ms:.4} ms"
    );

    // Velocity checks: default velocity is 0.8, velocity spread is 0.1 -> [0.70, 0.90]
    let mean_vel: f64 = vel_list.iter().sum::<f64>() / n;
    for (i, &v) in vel_list.iter().enumerate() {
        assert!(
            (0.699..=0.901).contains(&v),
            "Event {i} velocity {v:.4} outside expected [0.70, 0.90] spread around 0.80"
        );
    }
    assert!(
        (mean_vel - 0.80).abs() < 0.05,
        "Expected mean velocity ≈ 0.80, got {mean_vel:.4}"
    );
}

#[test]
fn test_tona_track_humanize_four_on_floor() {
    let script = r"
        bpm: 120
        kick = Drum(#kick)
        kick.four(dur: 16beats, humanize: 4ms, velocity: 0.08)
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("compile tona graph");

    let kick_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .collect();

    assert_eq!(
        kick_events.len(),
        16,
        "Expected 16 kick events for 16 beats of four-on-the-floor, got {}",
        kick_events.len()
    );

    let ms_per_beat = 500.0; // 120 bpm
    for (i, ev) in kick_events.iter().enumerate() {
        let nominal_beat = i as f64 * 1.0;
        let dt_ms = (ev.time_in_beats - nominal_beat) * ms_per_beat;
        assert!(
            dt_ms.abs() <= 4.001,
            "Kick event {i} timing offset {dt_ms:.4} ms exceeded 4.0 ms"
        );
    }
}

#[test]
fn test_tona_track_humanize_chained_on_four() {
    let script = r"
        bpm: 120
        kick = Drum(#kick)
        kick.four(dur: 16beats).humanize(timing: 6ms, velocity: 0.05)
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("compile tona graph");

    let kick_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .collect();

    assert_eq!(kick_events.len(), 16);
    let ms_per_beat = 500.0;
    for (i, ev) in kick_events.iter().enumerate() {
        let nominal_beat = i as f64 * 1.0;
        let dt_ms = (ev.time_in_beats - nominal_beat) * ms_per_beat;
        assert!(
            dt_ms.abs() <= 6.001,
            "Kick event {i} timing offset {dt_ms:.4} ms exceeded 6.0 ms"
        );
    }
}

#[test]
fn test_tona_track_humanize_array_pattern() {
    let script = r"
        bpm: 120
        lead = PolySynth()
        #main 2beats {
            lead ([C4:2 D4:2 E4:2 G4:2].humanize(timing: 3ms, velocity: 0.05))
        }
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("compile tona graph");

    let lead_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .collect();

    assert_eq!(lead_events.len(), 4);
    let ms_per_beat = 500.0;
    for (i, ev) in lead_events.iter().enumerate() {
        let nominal_beat = i as f64 * 0.5;
        let dt_ms = (ev.time_in_beats - nominal_beat) * ms_per_beat;
        assert!(
            dt_ms.abs() <= 3.001,
            "Lead event {i} timing offset {dt_ms:.4} ms exceeded 3.0 ms"
        );
    }
}
