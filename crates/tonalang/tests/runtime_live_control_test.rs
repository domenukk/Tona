//! Integration tests for Track Group 2 (`VS.2.1`):
//! Live playhead seeking, section jumping, momentary punch-in FX, and 60 FPS telemetry frames.

use tonalang::{
    compile,
    runtime::{AudioRuntime, PunchInFxKind, TELEMETRY_SCOPE_SAMPLES, TELEMETRY_SPECTRUM_BINS},
};

#[test]
fn test_runtime_live_seek_section_jump_and_momentary_punch_in_fx() {
    let source = r"
bpm: 132
root: F3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 2.2khz, res: 0.45)
reverb = Reverb(mix: 0.25, decay: 0.65)
kick = Drum(#kick)
lead -> reverb -> out
kick -> out

#intro 4bars {
    kick.four()
    lead [F3:1bar Ab3:1bar C4:1bar F4:1bar]
}

#drop 8bars {
    kick.four()
    lead [F4:1bar G4:1bar Ab4:1bar C5:1bar | F4:1bar Eb4:1bar C4:1bar Ab3:1bar]
}
";

    let res = compile(source);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Expected clean compilation, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    let mut runtime = AudioRuntime::new(48_000.0);
    runtime.load_graph(graph, false);
    runtime.play();

    // 1. Process initial audio in Intro section
    let mut left = vec![0.0_f32; 2048];
    let mut right = vec![0.0_f32; 2048];
    runtime.process(&mut left, &mut right);

    let frame_intro = runtime.capture_telemetry_frame(&left, &right);
    assert!(frame_intro.is_running);
    assert_eq!(frame_intro.bpm, 132.0);
    assert_eq!(frame_intro.scope_samples.len(), TELEMETRY_SCOPE_SAMPLES);
    assert_eq!(frame_intro.spectrum_bins.len(), TELEMETRY_SPECTRUM_BINS);
    assert_eq!(frame_intro.active_section.as_deref(), Some("intro"));
    assert!(
        frame_intro.peak_l > 0.0 || frame_intro.peak_r > 0.0,
        "Expected non-zero audio output in intro"
    );

    // 2. Jump live to "drop" section (starts at beat 16.0)
    let drop_beat = runtime
        .jump_to_section("drop", 4.0)
        .expect("jump_to_section('drop') succeeded");
    assert!((drop_beat - 16.0).abs() < 1e-6);
    assert!((runtime.current_beat - 16.0).abs() < 1e-6);

    runtime.process(&mut left, &mut right);
    let frame_drop = runtime.capture_telemetry_frame(&left, &right);
    assert_eq!(frame_drop.active_section.as_deref(), Some("drop"));
    assert!(frame_drop.peak_l > 0.0);
    assert!(frame_drop.spectrum_bins.iter().any(|&b| b > 0.0));

    // 3. Trigger and release multiple Momentary Punch-In FX pads
    for fx in [
        PunchInFxKind::DjFilterLp,
        PunchInFxKind::DjFilterHp,
        PunchInFxKind::Stutter16,
        PunchInFxKind::TapeStop,
        PunchInFxKind::SpinUp,
        PunchInFxKind::SpaceWash,
        PunchInFxKind::Freeze,
        PunchInFxKind::BitCrush,
        PunchInFxKind::RhythmicGate,
        PunchInFxKind::SubDrop,
    ] {
        runtime.trigger_momentary_punch_in(fx, true, 0.85);
        runtime.process(&mut left, &mut right);
        let fx_frame = runtime.capture_telemetry_frame(&left, &right);
        assert!(
            fx_frame.scope_samples.iter().all(|s| s.is_finite()),
            "Punch-in FX {fx:?} produced non-finite samples"
        );
        assert!(!fx.script_method_name().is_empty(), "expected non-empty");
        assert!(!fx.default_bake_args().is_empty(), "expected non-empty");

        runtime.trigger_momentary_punch_in(fx, false, 0.0);
        runtime.process(&mut left, &mut right);
    }

    // 4. Seek directly to beat 4.0 (back inside intro)
    runtime.seek_to_beat(4.0);
    assert!((runtime.current_beat - 4.0).abs() < 1e-6);
    let frame_after_seek = runtime.capture_telemetry_frame(&left, &right);
    assert_eq!(frame_after_seek.active_section.as_deref(), Some("intro"));
}

#[test]
fn test_plan_quantized_peer_join_polyrhythms_and_sub_beat_grids() {
    let mut runtime = AudioRuntime::new(48_000.0);
    runtime.bpm = 120.0; // 2 beats/sec => 500 ms per beat

    // 1. 16th-note sub-beat quantization (0.25 beats = 125 ms)
    let plan_16th = runtime.plan_quantized_peer_join(10.10, 40.0, 0.25, 100.0, 4.0);
    assert!(plan_16th.target_join_beat >= plan_16th.estimated_current_beat);
    // target must align to 0.25 grid
    let rem_16th = (plan_16th.target_join_beat / 0.25).round() * 0.25;
    assert!((plan_16th.target_join_beat - rem_16th).abs() < 1e-6);
    assert!(plan_16th.wall_clock_wait_ms >= 100.0);
    assert_eq!(plan_16th.wire_payload_bytes, 150);

    // 2. Odd meters: 3/4 meter (3.0 beats/bar), 5/4 meter (5.0 beats/bar), 7/8 meter (3.5 beats/bar)
    for odd_meter in [3.0, 5.0, 3.5] {
        let plan_odd = runtime.plan_quantized_peer_join(8.3, 50.0, odd_meter, 250.0, 4.0);
        let quant_rem = (plan_odd.target_join_beat / odd_meter).round() * odd_meter;
        assert!(
            (plan_odd.target_join_beat - quant_rem).abs() < 1e-6,
            "Target join beat {} must align to {odd_meter} grid",
            plan_odd.target_join_beat
        );
        assert!(plan_odd.wall_clock_wait_ms >= 250.0);
    }

    // 3. Zero latency local peer join
    let plan_zero_lat = runtime.plan_quantized_peer_join(4.01, 0.0, 1.0, 50.0, 2.0);
    assert_eq!(plan_zero_lat.target_join_beat, 5.0);
    assert!(plan_zero_lat.wall_clock_wait_ms >= 50.0);
}

#[test]
fn test_seek_to_beat_warm_boundary_conditions() {
    let source = r"
bpm: 120
pad = PolySynth(waveform: #saw, cutoff: 800hz)
pad -> out
#main 8bars {
    pad [C3:2bars G3:2bars C4:2bars E4:2bars]
}
";
    let res = compile(source);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Expected clean compilation, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);

    // Boundary 1: Warm seek to beat 0.0 with 4.0 beat tail (warm_start clamped to 0.0)
    runtime.seek_to_beat_warm(0.0, 4.0);
    assert!((runtime.current_beat - 0.0).abs() < 1e-6);

    // Boundary 2: Warm seek with tail_beats = 0.0 (zero-tail pre-roll)
    runtime.seek_to_beat_warm(12.0, 0.0);
    assert!((runtime.current_beat - 12.0).abs() < 1e-6);

    // Boundary 3: Warm seek with tail_beats exceeding target_beat (clamped to 0.0..target)
    runtime.seek_to_beat_warm(2.0, 8.0);
    assert!((runtime.current_beat - 2.0).abs() < 1e-6);

    // Render audio and verify all samples are finite and non-NaN
    let (left, right) = runtime.render_live_block(512);
    assert_eq!(left.len(), 512);
    assert_eq!(right.len(), 512);
    assert!(left.iter().all(|s| s.is_finite()));
    assert!(right.iter().all(|s| s.is_finite()));
}

#[test]
fn test_hot_reload_quantized_glitch_free_preserves_submixer_and_skips_crossfade() {
    let source_v1 = r"
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.35)
bass = PolySynth(waveform: #square, cutoff: 600hz, res: 0.25)
lead -> out
bass -> out
#main 4bars {
    lead [C4:1bar E4:1bar G4:1bar B4:1bar]
    bass [C2:1bar G2:1bar C2:1bar G2:1bar]
}
";
    let res_v1 = compile(source_v1);
    assert!(res_v1.diagnostics.iter().all(|d| d.severity != "error"));
    let graph_v1 = res_v1.graph.expect("compiled v1 graph");

    let mut runtime = AudioRuntime::new(48_000.0);
    runtime.load_graph(graph_v1, false);
    runtime.play();

    // Render 2 blocks so the synths and summing submixer are actively producing audio
    let (b1_l, b1_r) = runtime.render_live_block(512);
    assert_eq!(b1_l.len(), b1_r.len());
    let (b2_l, b2_r) = runtime.render_live_block(512);
    assert_eq!(b2_l.len(), b2_r.len());
    let wires_before = runtime.current_serialized_wires.clone();
    let names_before = runtime.name_to_node_id.clone();
    assert!(
        wires_before.len() >= 3,
        "Expected summing submixer wires in multi-track routing, got {:?}",
        wires_before
    );
    assert!(runtime.wire_crossfade.is_none());

    // Hot-reload with modified parameters and notes on the exact same routing topology
    let source_v2 = r"
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 3.2khz, res: 0.55)
bass = PolySynth(waveform: #square, cutoff: 900hz, res: 0.4)
lead -> out
bass -> out
#main 4bars {
    lead [D4:1bar F4:1bar A4:1bar C5:1bar]
    bass [D2:1bar A2:1bar D2:1bar A2:1bar]
}
";
    let res_v2 = compile(source_v2);
    assert!(res_v2.diagnostics.iter().all(|d| d.severity != "error"));
    let graph_v2 = res_v2.graph.expect("compiled v2 graph");

    runtime.hot_reload_quantized(graph_v2, 0.0);

    // 1. Named node IDs and anonymous summing submixer wire IDs must remain 100% identical
    assert_eq!(runtime.name_to_node_id, names_before);
    assert!(
        !tonalang::runtime::wire_crossfade::detect_reconnected_wires(
            &wires_before,
            &runtime.current_serialized_wires,
        ),
        "Wire topology must remain identical across parameter/note hot reloads"
    );

    // 2. Wire crossfade MUST NOT have been triggered (which would cause a 96-sample phase jump + 2ms dip)
    assert!(
        runtime.wire_crossfade.is_none(),
        "Parameter/note/clip edits on unchanged routing must not trigger a wire crossfade ramp"
    );

    // 3. Subsequent audio block renders cleanly without phase discontinuity or silence
    let (left, right) = runtime.render_live_block(512);
    assert!(left.iter().all(|s| s.is_finite()));
    assert!(right.iter().all(|s| s.is_finite()));
    assert!(
        left.iter().any(|&s| s.abs() > 1e-4),
        "Expected continuous non-zero audio output immediately after hot_reload_quantized"
    );
}

#[test]
fn test_hot_reload_quantized_next_bar_takeover_and_loop_wrap_promotion() {
    let v1 = "\
bpm: 120
kick = Drum(#kick, punch: 0.9)
#main 1bar {
    kick [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
song {
    #main
    loop 1..2
}
";
    let v2 = "\
bpm: 120
kick = Drum(#kick, punch: 0.9)
#main 1bar {
    kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    kick.punch 0.5 -> 0.95 over 1bar
}
song {
    #main
    loop 1..2
}
";
    let g1 = compile(v1).graph.expect("g1");
    let g2 = compile(v2).graph.expect("g2");

    let mut runtime = AudioRuntime::new(48_000.0);
    runtime.load_graph(g1, false);
    runtime.play();

    // Advance to beat 1.25 (inside Bar 1 of the 1-bar loop [0.0, 4.0))
    let mut left = vec![0.0_f32; 30_000];
    let mut right = vec![0.0_f32; 30_000];
    runtime.process_live_looping(&mut left, &mut right, Some((0.0, 4.0)));
    assert!((runtime.current_beat - 1.25).abs() < 1e-3);

    // Trigger smooth hot-reload (`load_graph(g2, true)` -> `hot_reload_quantized(g2, 1.0)`)
    runtime.load_graph(g2, true);
    assert_eq!(
        runtime
            .pending_quantized_events
            .as_ref()
            .map(|(b, _, _)| *b),
        Some(4.0),
        "Expected next-bar swap scheduled at beat 4.0"
    );

    // Before beat 4.0, neither beat 2.0 nor the new automation curve should be active yet
    assert!(
        !runtime
            .sorted_events
            .iter()
            .any(|ev| (ev.time_in_beats - 2.0).abs() < 1e-3),
        "Current bar must not inject beat 2.0 mid-bar before next_swap_beat=4.0"
    );
    assert!(
        runtime.automations.is_empty(),
        "Current bar must preserve Bar 1's automations until next_swap_beat=4.0"
    );

    // Render across the loop boundary (beat 4.0 wraps to 0.0): pending_quantized_events must promote!
    let mut wrap_l = vec![0.0_f32; 72_000];
    let mut wrap_r = vec![0.0_f32; 72_000];
    runtime.process_live_looping(&mut wrap_l, &mut wrap_r, Some((0.0, 4.0)));
    assert!(
        runtime.pending_quantized_events.is_none(),
        "pending_quantized_events must be promoted on bar/loop boundary"
    );
    assert!(
        runtime
            .sorted_events
            .iter()
            .any(|ev| (ev.time_in_beats - 2.0).abs() < 1e-3),
        "After bar boundary takeover, sorted_events must include beat 2.0 from v2"
    );
    assert!(
        !runtime.automations.is_empty(),
        "After bar boundary takeover, automations must include v2's automation curve"
    );
}
