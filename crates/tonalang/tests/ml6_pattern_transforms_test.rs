use tonalang::{compile, evaluator::velocity_overshoot::MIN_NOTE_VELOCITY, runtime::AudioRuntime};

#[test]
fn test_map_velocity_lambda_and_pipe_syntax() {
    let script_arrow = r"
lead = PolySynth()
#probe 1bar {
    lead ([C4 E4 G4 _  _ _ _ _  _ _ _ _  _ _ _ _].map_velocity((i, v) => v * 0.5))
}
";
    let res = compile(script_arrow);
    assert!(
        res.diagnostics.is_empty(),
        "Arrow syntax diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(graph.events.len(), 3);
    for ev in &graph.events {
        let vel = ev.params.get("velocity").unwrap().as_f64().unwrap();
        assert!((vel - 0.425).abs() < 1e-4, "Expected 0.425, got {vel}");
    }

    let script_pipe = r"
lead = PolySynth()
#probe 1bar {
    lead ([C4 E4 G4 _  _ _ _ _  _ _ _ _  _ _ _ _].map_velocity(|i, v| v * 0.5))
}
";
    let res = compile(script_pipe);
    assert!(
        res.diagnostics.is_empty(),
        "Pipe syntax diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(graph.events.len(), 3);
    for ev in &graph.events {
        let vel = ev.params.get("velocity").unwrap().as_f64().unwrap();
        assert!((vel - 0.425).abs() < 1e-4, "Expected 0.425, got {vel}");
    }
}

#[test]
fn test_map_velocity_step_index_and_clamping() {
    // Step index i (0-based) binding
    let script_index = r"
lead = PolySynth()
#probe 1bar {
    lead ([C4 E4 G4 _  _ _ _ _  _ _ _ _  _ _ _ _].map_velocity((i, v) => (i + 1) * 0.2))
}
";
    let res = compile(script_index);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(graph.events.len(), 3);
    let expected_vels = [0.2, 0.4, 0.6];
    for (idx, ev) in graph.events.iter().enumerate() {
        let vel = ev.params.get("velocity").unwrap().as_f64().unwrap();
        assert!(
            (vel - expected_vels[idx]).abs() < 1e-4,
            "Step {idx}: expected {}, got {vel}",
            expected_vels[idx]
        );
    }

    // Velocity clamping upper bound (1.0)
    let script_clamp_high = r"
lead = PolySynth()
#probe 1bar {
    lead ([C4 E4 _ _  _ _ _ _  _ _ _ _  _ _ _ _].map_velocity((i, v) => v * 5.0))
}
";
    let res = compile(script_clamp_high);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    for ev in &graph.events {
        let vel = ev.params.get("velocity").unwrap().as_f64().unwrap();
        assert!((vel - 1.0).abs() < 1e-4, "Expected clamped 1.0, got {vel}");
    }

    // Velocity clamping lower bound (0.0)
    let script_clamp_low = r"
lead = PolySynth()
#probe 1bar {
    lead ([C4 E4 _ _  _ _ _ _  _ _ _ _  _ _ _ _].map_velocity((i, v) => v - 2.0))
}
";
    let res = compile(script_clamp_low);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    // `map_velocity` clamps the lambda result to 0.0; `_` is the only rest glyph (SPEC §5.1), so
    // the step stays an active note and the scheduler floors it at the quietest note velocity.
    assert_eq!(graph.events.len(), 2);
    for ev in &graph.events {
        let vel = ev.params.get("velocity").unwrap().as_f64().unwrap();
        assert!(
            (vel - MIN_NOTE_VELOCITY).abs() < 1e-9,
            "Expected velocity clamped to the {MIN_NOTE_VELOCITY} note floor, got {vel}"
        );
    }
}

#[test]
fn test_cmaj7_drop2_emits_4_notes_with_drop2_voicing() {
    let script = r"
keys = PolySynth()
#probe 1bar {
    keys [Cmaj7.drop2():1bar]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(
        graph.events.len(),
        4,
        "drop2 should emit all 4 chord voices"
    );
    let mut notes: Vec<f64> = graph
        .events
        .iter()
        .map(|ev| {
            assert_eq!(
                ev.time_in_beats, 0.0,
                "All chord voices trigger concurrently at beat 0"
            );
            ev.params.get("note").unwrap().as_f64().unwrap()
        })
        .collect();
    notes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // Cmaj7: [C4(60), E4(64), G4(67), B4(71)] -> drop2 lowers 2nd from top (G4=67) by 12 -> G3(55)
    // Expected: [G3(55), C4(60), E4(64), B4(71)]
    assert_eq!(notes, vec![55.0, 60.0, 64.0, 71.0]);
}

#[test]
fn test_g7_inv2_emits_4_notes_with_second_inversion() {
    let script = r"
keys = PolySynth()
#probe 1bar {
    keys [G7.inv(2):1bar]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(
        graph.events.len(),
        4,
        "inv(2) should emit all 4 chord voices"
    );
    let mut notes: Vec<f64> = graph
        .events
        .iter()
        .map(|ev| {
            assert_eq!(
                ev.time_in_beats, 0.0,
                "All chord voices trigger concurrently at beat 0"
            );
            ev.params.get("note").unwrap().as_f64().unwrap()
        })
        .collect();
    notes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // G7: [G4(67), B4(71), D5(74), F5(77)] -> inv(2) raises 2 lowest voices by 12 -> D5(74), F5(77), G5(79), B5(83)
    assert_eq!(notes, vec![74.0, 77.0, 79.0, 83.0]);
}

#[test]
fn test_cmaj7_spread_emits_4_notes_with_spread_voicing() {
    let script = r"
keys = PolySynth()
#probe 1bar {
    keys [Cmaj7.spread():1bar]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(
        graph.events.len(),
        4,
        "spread should emit all 4 chord voices"
    );
    let mut notes: Vec<f64> = graph
        .events
        .iter()
        .map(|ev| {
            assert_eq!(
                ev.time_in_beats, 0.0,
                "All chord voices trigger concurrently at beat 0"
            );
            ev.params.get("note").unwrap().as_f64().unwrap()
        })
        .collect();
    notes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // Cmaj7: [C4(60), E4(64), G4(67), B4(71)] -> spread raises alternating odd voices (E4+12=76, B4+12=83)
    // Result: [C4(60), G4(67), E5(76), B5(83)]
    assert_eq!(notes, vec![60.0, 67.0, 76.0, 83.0]);
}

#[test]
fn test_chained_chord_transforms_inv_then_drop2() {
    let script = r"
keys = PolySynth()
#probe 1bar {
    keys [Cmaj7.inv(1).drop2():1bar]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(
        graph.events.len(),
        4,
        "chained inv(1).drop2() should emit all 4 chord voices"
    );
    let mut notes: Vec<f64> = graph
        .events
        .iter()
        .map(|ev| {
            assert_eq!(
                ev.time_in_beats, 0.0,
                "All chord voices trigger concurrently at beat 0"
            );
            ev.params.get("note").unwrap().as_f64().unwrap()
        })
        .collect();
    notes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // Cmaj7: [60, 64, 67, 71] -> inv(1): [64, 67, 71, 72] -> drop2 lowers 2nd from top (71) by 12 -> 59
    // Sorted: [59.0, 64.0, 67.0, 72.0]
    assert_eq!(notes, vec![59.0, 64.0, 67.0, 72.0]);
}

#[test]
fn test_gate_scaling() {
    // Staccato gate scaling: .gate(0.35)
    let script_staccato = r"
lead = PolySynth()
#probe 1bar {
    lead ([C4 E4 G4 _  _ _ _ _  _ _ _ _  _ _ _ _].gate(0.35))
}
";
    let res = compile(script_staccato);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(graph.events.len(), 3);
    for ev in &graph.events {
        let dur = ev.params.get("duration_beats").unwrap().as_f64().unwrap();
        // default step duration is 0.25 beats; 0.25 * 0.35 = 0.0875
        assert!(
            (dur - 0.25 * 0.35).abs() < 1e-4,
            "Expected 0.0875, got {dur}"
        );
    }

    // Legato gate scaling: .gate(0.95)
    let script_legato = r"
lead = PolySynth()
#probe 1bar {
    lead ([C4 E4 G4 _  _ _ _ _  _ _ _ _  _ _ _ _].gate(0.95))
}
";
    let res = compile(script_legato);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert_eq!(graph.events.len(), 3);
    for ev in &graph.events {
        let dur = ev.params.get("duration_beats").unwrap().as_f64().unwrap();
        // default step duration is 0.25 beats; 0.25 * 0.95 = 0.2375
        assert!(
            (dur - 0.25 * 0.95).abs() < 1e-4,
            "Expected 0.2375, got {dur}"
        );
    }
}

#[test]
fn test_multisegment_ramps() {
    // 2-segment ramp with #linear curve
    let script_2seg = r"
lead = PolySynth()
lead.cutoff 200hz -> 4khz over 4bars -> 300hz over 4bars #linear
";
    let res = compile(script_2seg);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    let auto_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate")
        .collect();
    assert_eq!(
        auto_events.len(),
        2,
        "Expected 2 automate events for 2-segment ramp"
    );

    // Segment 1: 0.0 to 16.0 beats, 200 -> 4000
    assert_eq!(auto_events[0].time_in_beats, 0.0);
    assert_eq!(
        auto_events[0].params.get("from").unwrap().as_f64().unwrap(),
        200.0
    );
    assert_eq!(
        auto_events[0].params.get("to").unwrap().as_f64().unwrap(),
        4000.0
    );
    assert_eq!(
        auto_events[0]
            .params
            .get("start_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        0.0
    );
    assert_eq!(
        auto_events[0]
            .params
            .get("end_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        16.0
    );
    assert_eq!(
        auto_events[0]
            .params
            .get("curve")
            .unwrap()
            .as_str()
            .unwrap(),
        "linear"
    );

    // Segment 2: 16.0 to 32.0 beats, 4000 -> 300
    assert_eq!(auto_events[1].time_in_beats, 16.0);
    assert_eq!(
        auto_events[1].params.get("from").unwrap().as_f64().unwrap(),
        4000.0
    );
    assert_eq!(
        auto_events[1].params.get("to").unwrap().as_f64().unwrap(),
        300.0
    );
    assert_eq!(
        auto_events[1]
            .params
            .get("start_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        16.0
    );
    assert_eq!(
        auto_events[1]
            .params
            .get("end_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        32.0
    );
    assert_eq!(
        auto_events[1]
            .params
            .get("curve")
            .unwrap()
            .as_str()
            .unwrap(),
        "linear"
    );

    // 3-segment ramp with #exponential curve
    let script_3seg = r"
pad = PolySynth()
pad.cutoff 100hz -> 500hz over 2bars -> 2khz over 2bars -> 50hz over 4bars #exponential
";
    let res = compile(script_3seg);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    let pad_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate")
        .collect();
    assert_eq!(
        pad_events.len(),
        3,
        "Expected 3 automate events for 3-segment ramp"
    );

    // Seg 1: 0..8 beats (2 bars * 4 beats/bar), 100 -> 500
    assert_eq!(pad_events[0].time_in_beats, 0.0);
    assert_eq!(
        pad_events[0].params.get("from").unwrap().as_f64().unwrap(),
        100.0
    );
    assert_eq!(
        pad_events[0].params.get("to").unwrap().as_f64().unwrap(),
        500.0
    );
    assert_eq!(
        pad_events[0]
            .params
            .get("start_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        0.0
    );
    assert_eq!(
        pad_events[0]
            .params
            .get("end_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        8.0
    );
    assert_eq!(
        pad_events[0].params.get("curve").unwrap().as_str().unwrap(),
        "exponential"
    );

    // Seg 2: 8..16 beats (2 bars), 500 -> 2000
    assert_eq!(pad_events[1].time_in_beats, 8.0);
    assert_eq!(
        pad_events[1].params.get("from").unwrap().as_f64().unwrap(),
        500.0
    );
    assert_eq!(
        pad_events[1].params.get("to").unwrap().as_f64().unwrap(),
        2000.0
    );
    assert_eq!(
        pad_events[1]
            .params
            .get("start_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        8.0
    );
    assert_eq!(
        pad_events[1]
            .params
            .get("end_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        16.0
    );
    assert_eq!(
        pad_events[1].params.get("curve").unwrap().as_str().unwrap(),
        "exponential"
    );

    // Seg 3: 16..32 beats (4 bars), 2000 -> 50
    assert_eq!(pad_events[2].time_in_beats, 16.0);
    assert_eq!(
        pad_events[2].params.get("from").unwrap().as_f64().unwrap(),
        2000.0
    );
    assert_eq!(
        pad_events[2].params.get("to").unwrap().as_f64().unwrap(),
        50.0
    );
    assert_eq!(
        pad_events[2]
            .params
            .get("start_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        16.0
    );
    assert_eq!(
        pad_events[2]
            .params
            .get("end_beat")
            .unwrap()
            .as_f64()
            .unwrap(),
        32.0
    );
    assert_eq!(
        pad_events[2].params.get("curve").unwrap().as_str().unwrap(),
        "exponential"
    );
}

fn compute_rms_dbfs(left: &[f32], right: &[f32]) -> f64 {
    let frames = left.len().min(right.len());
    assert!(frames > 0, "rendered audio must have > 0 frames");
    let sum_sq: f64 = left
        .iter()
        .zip(right.iter())
        .take(frames)
        .map(|(&l, &r)| f64::midpoint(f64::from(l).powi(2), f64::from(r).powi(2)))
        .sum();
    let rms = (sum_sq / frames as f64).sqrt();
    if rms <= 1e-12 {
        -120.0
    } else {
        20.0 * rms.log10()
    }
}

#[test]
fn test_pattern_transforms_and_ramps_render_audible_audio() {
    // 1. Verify map_velocity renders audible audio (NOT -inf dBFS silence from gap_report row 58)
    let script_map_vel = r"
lead = PolySynth()
lead ([C4 E4 G4].map_velocity((i, v) => v * 0.8))
";
    let res = compile(script_map_vel);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(res.graph.unwrap(), false);
    let (l, r) = runtime.render_offline(1.0);
    let rms = compute_rms_dbfs(&l, &r);
    assert!(
        rms > -60.0,
        "map_velocity must render audible audio, got {rms} dBFS"
    );

    // 2. Verify Cmaj7.drop2() chord transform renders audible polyphonic audio
    let script_chord = r"
keys = PolySynth()
keys [Cmaj7.drop2()]
";
    let res = compile(script_chord);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(res.graph.unwrap(), false);
    let (l, r) = runtime.render_offline(1.0);
    let rms = compute_rms_dbfs(&l, &r);
    assert!(
        rms > -60.0,
        "Cmaj7.drop2() must render audible audio, got {rms} dBFS"
    );

    // 3. Verify multisegment ramp renders audible audio
    let script_ramp = r"
lead = PolySynth()
lead.cutoff 200hz -> 4khz over 4bars -> 300hz over 4bars #linear
lead [C4 E4 G4 B4]
";
    let res = compile(script_ramp);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(res.graph.unwrap(), false);
    let (l, r) = runtime.render_offline(2.0);
    let rms = compute_rms_dbfs(&l, &r);
    assert!(
        rms > -60.0,
        "multisegment ramp must render audible audio, got {rms} dBFS"
    );
}
