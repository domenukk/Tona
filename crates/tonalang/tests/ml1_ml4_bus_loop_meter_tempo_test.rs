//! Integration tests for `ML.1` (`Bus` topology & Return Bus), `ML.2` (top-level pattern looping),
//! `ML.3` (`meter: N/D` bar length & subdivisions), `ML.4` (section-header `bpm:` & restoration),
//! and `M0.6` (`apply_value_scrub_checked` stale byte-span guard).

use audio_engine::persistence::compile_topology;
use tonalang::{
    ValueScrubError, apply_value_scrub_checked,
    audio_engine_bridge::create_audio_module,
    compile, compile_to_serialized_graph,
    lens::{apply_value_scrub, extract_document_lens},
    runtime::AudioRuntime,
    types::constants::{EVENT_AUTOMATE, EVENT_NOTE_ON, SEVERITY_ERROR},
};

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

fn render_script_stereo(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    let graph = res.graph.expect("compiled graph");

    // Verify `compile_topology` succeeds with zero topology errors (`[compile_topology] Missing target port 'in'`).
    let (serialized, _) = compile_to_serialized_graph(&graph);
    let mut node_ids = Vec::with_capacity(serialized.nodes.len());
    let mut definitions = Vec::with_capacity(serialized.nodes.len());
    for (&nid, snode) in &serialized.nodes {
        let node = create_audio_module(&snode.module_type);
        node_ids.push(nid);
        definitions.push((nid, node.definition()));
    }
    let topo = compile_topology(&node_ids, &serialized.wires, &definitions);
    assert!(
        topo.is_ok(),
        "compile_topology must succeed without Missing target port 'in' error: {:?}",
        topo.err()
    );

    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);
    runtime.render_offline(duration_secs)
}

#[test]
fn ml1_bus_compiles_without_topology_error_and_renders_audible_mix() {
    let unbussed_script = r"
bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
hats  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
";
    let uncompressed_bus_script = r"
bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
drums = Bus(kick, snare, hats)
kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
hats  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
";
    let bussed_script = r"
bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db)
kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
hats  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
";
    let bussed_makeup_script = r"
bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db, makeup: 4.2db)
kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
hats  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
";

    let (unbussed_l, unbussed_r) = render_script_stereo(unbussed_script, 2.0);
    let (uncomp_l, uncomp_r) = render_script_stereo(uncompressed_bus_script, 2.0);
    let (bussed_l, bussed_r) = render_script_stereo(bussed_script, 2.0);
    let (makeup_l, makeup_r) = render_script_stereo(bussed_makeup_script, 2.0);

    let unbussed_rms_db = compute_rms_dbfs(&unbussed_l, &unbussed_r);
    let uncomp_rms_db = compute_rms_dbfs(&uncomp_l, &uncomp_r);
    let bussed_rms_db = compute_rms_dbfs(&bussed_l, &bussed_r);
    let makeup_rms_db = compute_rms_dbfs(&makeup_l, &makeup_r);

    let uncomp_diff_db = (uncomp_rms_db - unbussed_rms_db).abs();
    assert!(
        uncomp_diff_db <= 1.0,
        "Uncompressed Bus(kick, snare, hats) RMS ({uncomp_rms_db:.2} dBFS) must be within ±1.0 dB of unbussed mix ({unbussed_rms_db:.2} dBFS), diff={uncomp_diff_db:.2} dB"
    );

    assert!(
        bussed_rms_db > -30.0,
        "Bussed drum mix must be non-silent (RMS > -30 dBFS), got {bussed_rms_db:.2} dBFS"
    );
    let diff_db = (bussed_rms_db - unbussed_rms_db).abs();
    assert!(
        diff_db <= 3.0,
        "Bussed drum mix RMS ({bussed_rms_db:.2} dBFS) must be within ±3.0 dB of unbussed mix ({unbussed_rms_db:.2} dBFS), diff={diff_db:.2} dB"
    );

    assert!(
        makeup_rms_db > bussed_rms_db + 0.5,
        "Compressed Bus with +2 dB makeup ({makeup_rms_db:.2} dBFS) must recover > 0.5 dB over unmade-up bus ({bussed_rms_db:.2} dBFS)"
    );
    let makeup_diff_db = (makeup_rms_db - unbussed_rms_db).abs();
    assert!(
        makeup_diff_db <= 2.0,
        "Compressed Bus with makeup gain RMS ({makeup_rms_db:.2} dBFS) must be within ±2.0 dB of unbussed mix ({unbussed_rms_db:.2} dBFS), diff={makeup_diff_db:.2} dB"
    );

    // Also verify 0-argument `Bus()` works as a Return Bus fed by `mix { }` send.
    let return_bus_script = r"
bpm: 120
pad = Saw(cutoff: 1200hz)
space = Bus().reverb(room: 0.9)
mix {
    pad space: -6db
}
pad [C3 _ _ _  G3 _ _ _  Eb3 _ _ _  F3 _ _ _]
";
    let (ret_l, ret_r) = render_script_stereo(return_bus_script, 2.0);
    let ret_rms_db = compute_rms_dbfs(&ret_l, &ret_r);
    assert!(
        ret_rms_db > -30.0,
        "Return Bus() mix must be audible (RMS > -30 dBFS), got {ret_rms_db:.2} dBFS"
    );
}

#[test]
fn ml2_top_level_patterns_loop_across_entire_song_and_under_sections() {
    // 1. Standalone top-level `kick [X _ _ _]` over 4 bars (16 beats) produces 16 kick events
    // across all 4 bars and renders non-silent audio in bar 4 ([6.0s .. 8.0s] at 120 BPM).
    let script = r#"bpm: 120
kick = Drum(#kick)
kick [X _ _ _]
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "Unexpected errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    assert!(
        (graph.loop_length_beats - 16.0).abs() < 1e-6,
        "Default 4-bar loop length should be 16.0 beats, got {}",
        graph.loop_length_beats
    );

    let kick_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_eq!(
        kick_events.len(),
        16,
        "Expected 16 kick events across 4 bars, got {}",
        kick_events.len()
    );
    for (bar_idx, expected_start) in [0.0_f64, 4.0, 8.0, 12.0].into_iter().enumerate() {
        let count_in_bar = kick_events
            .iter()
            .filter(|e| e.time_in_beats >= expected_start && e.time_in_beats < expected_start + 4.0)
            .count();
        assert_eq!(
            count_in_bar,
            4,
            "Bar {} ([{expected_start}..{})) must have 4 kick events, got {count_in_bar}",
            bar_idx + 1,
            expected_start + 4.0
        );
    }

    // Render all 8.0 seconds (4 bars at 120 BPM) and verify bar 4 ([6.0s..8.0s]) is non-silent.
    let (left, right) = render_script_stereo(script, 8.0);
    let bar4_start_frame = (6.0 * 44_100.0) as usize;
    let bar4_rms_db = compute_rms_dbfs(&left[bar4_start_frame..], &right[bar4_start_frame..]);
    assert!(
        bar4_rms_db > -30.0,
        "Bar 4 of top-level `kick [X _ _ _]` must be non-silent (RMS > -30 dBFS), got {bar4_rms_db:.2} dBFS"
    );

    // 2. Top-level pattern under sections tiles where not overridden and yields to section override.
    let section_bed_script = r"
bpm: 120
kick   = Drum(#kick)
shaker = Drum(#hat_closed)
kick   [X _ _ _]
shaker [x x x x]

#a 4bars {
    // Neither kick nor shaker overridden in #a
}
#b 4bars {
    // Override kick to half-time (2 hits per bar = 8 hits in 4 bars) in #b
    kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
}
";
    let bed_graph = compile(section_bed_script).graph.expect("compiled graph");
    assert!((bed_graph.loop_length_beats - 32.0).abs() < 1e-6);

    let shaker_count = bed_graph
        .events
        .iter()
        .filter(|e| e.target_id == "shaker" && e.event_type == EVENT_NOTE_ON)
        .count();
    assert_eq!(
        shaker_count, 128,
        "Top-level shaker [x x x x] must tile across all 8 bars (128 sixteenth notes)"
    );

    let kick_in_a = bed_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 16.0
        })
        .count();
    let kick_in_b = bed_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats >= 16.0
        })
        .count();
    assert_eq!(
        kick_in_a, 16,
        "Top-level kick should play 16 hits in #a where not overridden"
    );
    assert_eq!(
        kick_in_b, 8,
        "Section #b's kick pattern should override top-level kick in [16.0..32.0)"
    );
}

#[test]
fn ml3_meter_controls_bar_length_and_section_duration() {
    let script = r"
bpm: 120
meter: 7/8
kick = Drum(#kick)
#a 4bars {
    kick [X _ x _  x _ _]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "Unexpected errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    // 7/8 meter => beats_per_bar = 7 * (4 / 8) = 3.5 quarter-note beats per bar.
    // 4bars => 4 * 3.5 = 14.0 quarter-note beats.
    assert_eq!(
        graph.sections.get("a").copied(),
        Some((0.0, 14.0)),
        "Section #a 4bars in 7/8 meter must span (0.0, 14.0) quarter-note beats"
    );
    assert!(
        (graph.loop_length_beats - 14.0).abs() < 1e-6,
        "Total loop length in 7/8 meter for 4bars must be 14.0 quarter-note beats, got {}",
        graph.loop_length_beats
    );
}

#[test]
fn ml4_section_header_bpm_sets_tempo_and_restores_song_bpm_after_section() {
    let script = r"
bpm: 120
kick = Drum(#kick)
#a 4bars {
    kick [X _ _ _]
}
#b 4bars, bpm: 96 {
    kick [X _ _ _]
}
#c 4bars {
    kick [X _ _ _]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "Unexpected errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    assert_eq!(graph.bpm, 120.0);
    assert_eq!(graph.sections.get("a").copied(), Some((0.0, 16.0)));
    assert_eq!(graph.sections.get("b").copied(), Some((16.0, 16.0)));
    assert_eq!(graph.sections.get("c").copied(), Some((32.0, 16.0)));
    assert!((graph.loop_length_beats - 48.0).abs() < 1e-6);

    // Verify `bpm_at_beat` across #a ([0, 16)), #b ([16, 32)), and #c ([32, 48)).
    assert!((graph.bpm_at_beat(0.0) - 120.0).abs() < 1e-4);
    assert!((graph.bpm_at_beat(8.0) - 120.0).abs() < 1e-4);
    assert!((graph.bpm_at_beat(16.0) - 96.0).abs() < 1e-4);
    assert!((graph.bpm_at_beat(24.0) - 96.0).abs() < 1e-4);
    assert!((graph.bpm_at_beat(31.9) - 96.0).abs() < 1e-4);
    assert!((graph.bpm_at_beat(32.0) - 120.0).abs() < 1e-4);
    assert!((graph.bpm_at_beat(40.0) - 120.0).abs() < 1e-4);

    // Verify scheduled `bpm` automation events in `graph.events`.
    let bpm_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| {
            e.event_type == EVENT_AUTOMATE
                && e.params.get("parameter").and_then(|v| v.as_str()) == Some("bpm")
        })
        .collect();
    assert!(
        bpm_events.iter().any(|e| {
            (e.time_in_beats - 16.0).abs() < 1e-6
                && e.params
                    .get("from")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|v| (v - 96.0).abs() < 1e-4)
        }),
        "Expected 96.0 BPM automation event at beat 16.0 (#b): {bpm_events:?}"
    );
    assert!(
        bpm_events.iter().any(|e| {
            (e.time_in_beats - 32.0).abs() < 1e-6
                && e.params
                    .get("from")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|v| (v - 120.0).abs() < 1e-4)
        }),
        "Expected 120.0 BPM restore event at beat 32.0 (#c): {bpm_events:?}"
    );

    // Also verify `AudioRuntime` transitions to 96.0 BPM during #b and restores 120.0 BPM at #c.
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);
    // #a: 16 beats @ 120 BPM = 8.0s. Render 8.5s to enter #b (past beat 16.0).
    let (seg1_l, seg1_r) = runtime.render_offline(8.5);
    assert_eq!(seg1_l.len(), seg1_r.len());
    assert!(
        (runtime.bpm - 96.0).abs() < 1e-3,
        "AudioRuntime must report 96.0 BPM during #b, got {}",
        runtime.bpm
    );
    // #b lasts 16 beats @ 96 BPM = 10.0s (total 18.0s). Render another 10.0s (to 18.5s, inside #c).
    let (seg2_l, seg2_r) = runtime.render_offline(10.0);
    assert_eq!(seg2_l.len(), seg2_r.len());
    assert!(
        (runtime.bpm - 120.0).abs() < 1e-3,
        "AudioRuntime must restore 120.0 BPM during #c, got {}",
        runtime.bpm
    );
}

#[test]
fn m0_6_apply_value_scrub_checked_rejects_stale_span_when_source_shifted() {
    let original_source = r#"bpm: 128
lead = Saw(cutoff: 400hz, res: 0.4)
"#;
    let lens = extract_document_lens(original_source);
    let cutoff_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "cutoff")
        .expect("cutoff value lens");
    let span_start = cutoff_lens.span.start_byte;
    let span_end = cutoff_lens.span.end_byte;
    assert_eq!(&original_source[span_start..span_end], "400hz");

    // 1. Valid scrub against unshifted source succeeds.
    let updated = apply_value_scrub_checked(
        original_source,
        span_start,
        span_end,
        &cutoff_lens.raw_text,
        "1200hz",
    )
    .expect("valid span should succeed");
    assert_eq!(
        updated,
        r#"bpm: 128
lead = Saw(cutoff: 1200hz, res: 0.4)
"#
    );

    // 2. Mutate the source before the span so byte offsets shift into the middle of `cutoff`.
    let shifted_source = r#"// header comment inserted
bpm: 128
lead = Saw(cutoff: 400hz, res: 0.4)
"#;
    let err = apply_value_scrub_checked(
        shifted_source,
        span_start,
        span_end,
        &cutoff_lens.raw_text,
        "1200hz",
    )
    .expect_err("stale span must be rejected");
    assert!(
        matches!(err, ValueScrubError::StaleSpan { .. }),
        "Expected ValueScrubError::StaleSpan, got {err:?}"
    );

    // 3. Even `apply_value_scrub` rejects a shifted span that lands inside an identifier.
    let id_slice_start = shifted_source.find("cutoff").expect("cutoff ident") + 1;
    let id_slice_end = id_slice_start + 4;
    let scrub_err = apply_value_scrub(
        shifted_source,
        id_slice_start,
        id_slice_end,
        1200.0,
        Some("hz"),
    );
    assert!(
        scrub_err.is_err(),
        "apply_value_scrub must reject stale span landing inside identifier 'cutoff'"
    );
}
