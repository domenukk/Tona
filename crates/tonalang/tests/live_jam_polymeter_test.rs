use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_concurrent_polymetric_bpm_blocks() {
    let script = r#"
    bpm: 120

    kick = DrumRack(sample: "analog_kick_909")
    lead = SingingLead(osc: #saw)
    perc = AnalogMono(osc: #triangle)

    kick -> out
    lead -> out
    perc -> out

    // Master Section @ 120 BPM
    #polymetric_jam 8bars {
        kick.on(1, 2, 3, 4)

        // Concurrent Block 1: Running simultaneously at 160 BPM!
        at(0beats, dur: 32beats, bpm: 160) {
            lead.arp([C4 E4 G4 B4], 1/16, mode: #updown)
        }

        // Concurrent Block 2: Running simultaneously at 5:4 metric ratio!
        at(0beats, dur: 32beats, ratio: 5/4) {
            perc [C3 G3 Bb3 C4 Eb4]
        }
    }
    "#;

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Expected compiled graph");

    // Verify events were compiled for all concurrent time-domain blocks
    let kick_events = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .count();
    let lead_events = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .count();
    let perc_events = graph
        .events
        .iter()
        .filter(|e| e.target_id == "perc")
        .count();

    assert!(kick_events > 0, "Kick events must exist");
    assert!(lead_events > 0, "Concurrent 160 BPM lead events must exist");
    assert!(
        perc_events > 0,
        "Concurrent 5:4 metric ratio perc events must exist"
    );

    // 160 BPM produces more steps per 32 master beats than standard 120 BPM
    assert!(
        lead_events > kick_events,
        "Faster BPM block should produce higher density of events"
    );

    // Render offline without errors
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(4.0);
    assert_eq!(left.len(), right.len());
    assert_ne!(left.len(), 0);
}

#[test]
fn test_live_jam_hot_reload_next_bar() {
    let script_v1 = r#"
    bpm: 136
    kick = DrumRack(sample: "analog_kick_909")
    kick -> out
    #groove 4bars {
        kick.on(1, 2, 3, 4, vol: 0.8)
    }
    "#;

    let script_v2 = r#"
    bpm: 136
    kick = DrumRack(sample: "analog_kick_909")
    snare = DrumRack(sample: "crisp_snare_808")
    kick -> out
    snare -> out
    #groove 4bars {
        kick.on(1, 2, 3, 4, vol: 1.0)
        snare.on(2, 4, vol: 0.9)
    }
    "#;

    let g1 = compile(script_v1).graph.expect("Graph 1");
    let g2 = compile(script_v2).graph.expect("Graph 2");

    let sample_rate = 44100.0;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(g1, false);

    // Render 1 bar (4 beats = ~1.76 seconds @ 136 BPM)
    let bar_secs = (4.0 / 136.0) * 60.0;
    let (l1, r1) = runtime.render_offline(bar_secs);
    assert_ne!(l1.len(), 0);
    assert_ne!(r1.len(), 0);

    // Live Hot Reload with graph 2 without recreating runtime or cutting audio
    runtime.load_graph(g2, false);
    let (l2, r2) = runtime.render_offline(bar_secs);
    assert_ne!(l2.len(), 0);
    assert_ne!(r2.len(), 0);
}

#[test]
fn test_section_local_bars_and_bpm_exact_bar_alignment() {
    let script = r"
    bpm: 120
    kick = Drum(#kick)
    kick -> out

    #mvt1 60bars, local_bars: 60, bpm: 54 {
        kick [x _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    }

    #mvt2 120bars, local_bars: 120, bpm: 96 {
        kick [x _ x _  _ _ _ _  _ _ _ _  _ _ _ _]
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    // 60 bars @ 54 BPM in 4/4 = 240 local beats = 266.6667s = 533.3333 master beats @ 120 BPM
    // 120 bars @ 96 BPM in 4/4 = 480 local beats = 300.0s = 600.0 master beats @ 120 BPM
    // Total master beats = 1133.3333
    assert!(
        (graph.loop_length_beats - 1_133.333_333_333_333_5).abs() < 1e-6,
        "Expected 1133.333333 total master beats, got {}",
        graph.loop_length_beats
    );
    assert_eq!(
        graph.sections.get("mvt1").copied(),
        Some((0.0, 533.333_333_333_333_4))
    );
    assert_eq!(
        graph.sections.get("mvt2").copied(),
        Some((533.333_333_333_333_4, 600.0))
    );

    let mvt2_first_event = graph
        .events
        .iter()
        .filter(|e| e.time_in_beats >= 533.3 && e.event_type == "note_on")
        .min_by(|a, b| a.time_in_beats.partial_cmp(&b.time_in_beats).unwrap())
        .expect("Expected mvt2 kick event");
    assert!(
        (mvt2_first_event.time_in_beats - 533.333_333_333_333_4).abs() < 1e-6,
        "Expected mvt2 to start at exact beat 533.333333, got {}",
        mvt2_first_event.time_in_beats
    );
}

#[test]
fn test_runtime_master_bpm_automation_curve_accelerando() {
    let script = r"
    bpm: 60
    kick = Drum(#kick)
    kick -> out
    #accel 1bar {
        bpm 60 -> 120 over 4beats
        kick [x:4 x:4 x:4 x:4]
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (_l, _r) = runtime.render_offline(3.5);
    assert!(
        runtime.bpm > 95.0,
        "Expected runtime.bpm to accelerate above 95 BPM along the curve, got {}",
        runtime.bpm
    );
}

#[test]
fn test_module_audio_node_namespacing_and_section_exports() {
    let script = r"
    bpm: 120

    module Mvt01 {
        lead = PolySynth(waveform: #saw)
        lead -> out
        #dawn 4bars {
            lead [D4:1bar A4:1bar E5:1bar F5:1bar]
        }
    }

    module Mvt02 {
        lead = PolySynth(waveform: #square)
        lead -> out
        #pulse 4bars {
            lead [D3:1bar A3:1bar D4:1bar F4:1bar]
        }
    }

    song {
        #Mvt01__dawn
        #Mvt02__pulse
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    assert!(
        graph.nodes.contains_key("Mvt01__lead"),
        "Expected namespaced node Mvt01__lead in {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        graph.nodes.contains_key("Mvt02__lead"),
        "Expected namespaced node Mvt02__lead in {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        graph.sections.contains_key("Mvt01__dawn"),
        "Expected namespaced section Mvt01__dawn"
    );
    assert!(
        graph.sections.contains_key("Mvt02__pulse"),
        "Expected namespaced section Mvt02__pulse"
    );
    assert!(
        graph.events.iter().any(|e| e.target_id == "Mvt01__lead"),
        "Events in Mvt01 should target Mvt01__lead"
    );
    assert!(
        graph.events.iter().any(|e| e.target_id == "Mvt02__lead"),
        "Events in Mvt02 should target Mvt02__lead"
    );
}

#[test]
fn test_all_import_syntaxes_with_prometheus_leitmotifs() {
    let script = r#"
    bpm: 108
    use { motif_alpha_prime, motif_beta_pedal_d as beta } from "prometheus_lattice/lib/leitmotifs.tona"
    use motif_alpha_lydian, motif_gamma_clav_a as gamma from "prometheus_lattice/lib/leitmotifs.tona"
    use { motif_alpha_retrograde } from "prometheus_lattice/lib/leitmotifs.tona"
    use * as motifs from "prometheus_lattice/lib/leitmotifs.tona"

    lead = PolySynth(waveform: #saw)
    bass = PolySynth(waveform: #sine)
    lead -> out
    bass -> out

    #exposition 4bars {
        lead (motif_alpha_prime + motif_alpha_lydian + motif_alpha_retrograde + motifs.motif_alpha_inversion)
        bass beta
    }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");
    assert!(
        graph.events.len() >= 20,
        "Expected events scheduled from imported leitmotifs, got {}",
        graph.events.len()
    );
}

#[test]
fn test_multifile_import_namespacing_diamond_caching_and_cycle_detection() {
    let tmp_dir = std::env::temp_dir().join(format!("tona_import_test_{}", std::process::id()));
    let lib_dir = tmp_dir.join("lib");
    let act1_dir = tmp_dir.join("act1");
    std::fs::create_dir_all(&lib_dir).expect("create lib dir");
    std::fs::create_dir_all(&act1_dir).expect("create act1 dir");

    std::fs::write(
        lib_dir.join("themes.tona"),
        r"
        export shared_theme = [D4:1bar A4:1bar E5:1bar F5:1bar]
        internal_bass = [D2:1bar D2:1bar A1:1bar D2:1bar]
        export { internal_bass as exported_bass }
        ",
    )
    .expect("write themes.tona");

    std::fs::write(
        act1_dir.join("mvt1.tona"),
        r#"
        use { shared_theme } from "../lib/themes.tona"
        lead = PolySynth(waveform: #saw)
        lead -> out
        #opening 4bars, bpm: 60 {
            lead shared_theme
        }
        "#,
    )
    .expect("write mvt1.tona");

    std::fs::write(
        act1_dir.join("mvt2.tona"),
        r#"
        use { exported_bass } from "../lib/themes.tona"
        lead = PolySynth(waveform: #square)
        lead -> out
        #followup 4bars, bpm: 120 {
            lead exported_bass
        }
        "#,
    )
    .expect("write mvt2.tona");

    let master_path = tmp_dir.join("master.tona");
    std::fs::write(
        &master_path,
        r#"
        bpm: 120
        use "act1/mvt1.tona" as mvt1
        use "act1/mvt2.tona" as mvt2
        song {
            #mvt1__opening
            #mvt2__followup
        }
        "#,
    )
    .expect("write master.tona");

    let res = tonalang::compile_file(&master_path);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected diagnostics in multi-file master.tona: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled multi-file graph");
    assert!(graph.nodes.contains_key("mvt1__lead"));
    assert!(graph.nodes.contains_key("mvt2__lead"));
    assert!(graph.sections.contains_key("mvt1__opening"));
    assert!(graph.sections.contains_key("mvt2__followup"));

    // Test circular import detection
    let cycle_a = tmp_dir.join("cycle_a.tona");
    let cycle_b = tmp_dir.join("cycle_b.tona");
    std::fs::write(&cycle_a, r#"use "cycle_b.tona""#).expect("write cycle_a");
    std::fs::write(&cycle_b, r#"use "cycle_a.tona""#).expect("write cycle_b");
    let cycle_res = tonalang::compile_file(&cycle_a);
    assert!(
        cycle_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Circular module import")),
        "Expected circular import error diagnostic, got {:?}",
        cycle_res.diagnostics
    );

    // Test missing file loud diagnostic
    let missing_res = tonalang::compile_with_base_dir(r#"use "does_not_exist.tona""#, &tmp_dir);
    assert!(
        missing_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Failed to import module")),
        "Expected missing file error diagnostic, got {:?}",
        missing_res.diagnostics
    );

    std::fs::remove_dir_all(&tmp_dir).expect("cleanup tmp_dir");
}

#[test]
fn test_step_melody_and_chords_beat_locked_across_90_to_180_bpm() {
    let script = r"
    bpm: 120
    kick = Drum(#kick)
    lead = PolySynth(waveform: #saw)
    pad = PolySynth(waveform: #saw)
    kick -> out
    lead -> out
    pad -> out

    pad_chords = [Dm9:2beats Bbmaj7:2beats]

    #slow_90 1bar, local_bars: 1, bpm: 90 {
        kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
        lead [D4:4 A4:4 E5:4 F5:4]
        pad pad_chords
    }

    #fast_180 1bar, local_bars: 1, bpm: 180 {
        kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
        lead [D4:4 A4:4 E5:4 F5:4]
        pad pad_chords
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    // 1 bar @ 90 BPM = 4 local beats = 4 * (120/90) = 5.3333333 master beats
    // 1 bar @ 180 BPM = 4 local beats = 4 * (120/180) = 2.6666667 master beats
    let slow_kick_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.time_in_beats < 5.3)
        .map(|e| e.time_in_beats)
        .collect();
    let slow_lead_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.time_in_beats < 5.3)
        .map(|e| e.time_in_beats)
        .collect();
    assert_eq!(slow_kick_times.len(), 4);
    assert_eq!(slow_lead_times.len(), 4);
    for (k, l) in slow_kick_times.iter().zip(slow_lead_times.iter()) {
        assert!(
            (k - l).abs() < 1e-6,
            "90 BPM kick ({k}) and lead ({l}) must be beat-locked"
        );
    }

    let fast_kick_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.time_in_beats >= 5.3)
        .map(|e| e.time_in_beats)
        .collect();
    let fast_lead_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.time_in_beats >= 5.3)
        .map(|e| e.time_in_beats)
        .collect();
    assert_eq!(fast_kick_times.len(), 4);
    assert_eq!(fast_lead_times.len(), 4);
    for (k, l) in fast_kick_times.iter().zip(fast_lead_times.iter()) {
        assert!(
            (k - l).abs() < 1e-6,
            "180 BPM kick ({k}) and lead ({l}) must be beat-locked"
        );
    }
}
