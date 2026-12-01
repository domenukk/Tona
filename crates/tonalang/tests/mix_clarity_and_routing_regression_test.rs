//! Regression tests for mix clarity, stereo decorrelation, auto-filter routing,
//! FX drive filter exclusion, HighPass/LowPass modules, and dB unit normalization.

use tonalang::compile;

#[test]
fn test_auto_filter_does_not_leak_parallel_direct_to_master() {
    let script = r"
        bpm: 128
        sub_bass = Synth(waveform: #saw, lpf: 180hz, drive: 0.3)
        sidechain = Compressor(threshold: -16db, ratio: 4.0)
        sub_bass > sidechain > master
    ";
    let state = compile(script).graph.expect("script should evaluate");

    // `sub_bass` has an auto-created `sub_bass_filter` LadderFilter.
    assert!(
        state.nodes.contains_key("sub_bass_filter"),
        "Expected auto-created sub_bass_filter for generator with cutoff"
    );

    // `sub_bass_filter` must route to `sidechain`, NOT directly to `out`/`master`.
    let leaks_to_master = state.connections.iter().any(|c| {
        c.source_id == "sub_bass_filter" && (c.target_id == "out" || c.target_id == "master")
    });
    assert!(
        !leaks_to_master,
        "sub_bass_filter must not leak a duplicate unfiltered parallel signal directly to master; connections: {:?}",
        state.connections
    );

    let routes_to_sidechain = state
        .connections
        .iter()
        .any(|c| c.source_id == "sub_bass_filter" && c.target_id == "sidechain");
    assert!(
        routes_to_sidechain,
        "sub_bass_filter must route through user pipe target sidechain"
    );
}

#[test]
fn test_fx_drive_parameter_does_not_attach_auto_ladder_filter() {
    let script = r"
        bpm: 128
        warm_tape = TapeEffect { drive: 0.25, flutter: 0.08 }
        sat = Saturation { drive: 0.5 }
    ";
    let state = compile(script).graph.expect("script should evaluate");

    assert!(
        !state.nodes.contains_key("warm_tape_filter"),
        "TapeEffect with drive parameter must NOT have an auto-created 1200 Hz LadderFilter attached"
    );
    assert!(
        !state.nodes.contains_key("sat_filter"),
        "Saturation with drive parameter must NOT have an auto-created 1200 Hz LadderFilter attached"
    );
}

#[test]
fn test_highpass_and_lowpass_modules_and_db_unit_conversion() {
    let script = r"
        bpm: 128
        pad = Saw(voices: 4, mode: #poly, gain: -6db)
        mud_cut = HighPass { cutoff: 180hz, slope: 1.0 }
        air_tame = LowPass { cutoff: 12000hz }
        space = Reverb { room_size: 0.7, width: 1.5 }
        mix {
            pad space: -6db
        }
        pad > mud_cut > air_tame > master
    ";
    let state = compile(script).graph.expect("script should evaluate");

    assert_eq!(
        state.nodes.get("mud_cut").map(|n| n.module_type.as_str()),
        Some("HighPass")
    );
    assert_eq!(
        state.nodes.get("air_tame").map(|n| n.module_type.as_str()),
        Some("LowPass")
    );

    let pad_gain = state
        .nodes
        .get("pad")
        .and_then(|n| n.params.get("gain"))
        .and_then(serde_json::Value::as_f64)
        .expect("pad gain should be present");
    assert!(
        (pad_gain - 0.501_187).abs() < 0.01,
        "gain: -6db must convert to ~0.501 linear amplitude, got {pad_gain}"
    );
}

#[test]
fn test_mixer_channel_ports_and_ping_pong_delay_auto_master() {
    let script = r"
        bpm: 125
        lead = Synth { waveform: #saw }
        ping = PingPongDelay { time: 300ms, feedback: 0.4, width: 1.0 }
        lead > ping > master
    ";
    let state = compile(script).graph.expect("script should evaluate");

    // PingPongDelay already provides delay; auto_delay should not be injected.
    assert!(
        !state.nodes.contains_key("auto_delay"),
        "PingPongDelay should satisfy delay presence check without adding auto_delay"
    );
}

#[test]
fn test_empirical_stereo_decorrelation_and_spectral_clarity_render() {
    let script = r#"
        bpm: 128
        drums = Drum()
        drums.pattern(#kick, "x___x___x___x___")
        drums.pattern(#hat_closed, "__x___x___x___x_")
        drums.pattern(#clap, "____x_______x___")
        pad = PolySynth(voices: 6, waveform: #saw, cutoff: 3500hz, gain: -4db)
        mud_cut = HighPass(cutoff: 160hz, slope: 1.0)
        cathedral = Reverb(room_size: 0.75, width: 1.5, mix: 0.35)
        warm_tape = TapeEffect(drive: 0.25, flutter: 0.08)
        pad > mud_cut > cathedral > warm_tape > master
        drums > warm_tape
        #a 4beats {
          pad [Cmaj7:2beats Fmaj7:2beats]
        }
    "#;
    let decl_script = r#"
        bpm: 128
        drums = Drum {}
        drums.pattern(#kick, "x___x___x___x___")
        drums.pattern(#hat_closed, "__x___x___x___x_")
        drums.pattern(#clap, "____x_______x___")
        pad = PolySynth { voices: 6, waveform: #saw, cutoff: 3500hz, gain: -4db }
        mud_cut = HighPass { cutoff: 160hz, slope: 1.0 }
        cathedral = Reverb { room_size: 0.75, width: 1.5, mix: 0.35 }
        warm_tape = TapeEffect { drive: 0.25, flutter: 0.08 }
        pad > mud_cut > cathedral > warm_tape > master
        drums > warm_tape
        #a 4beats {
          pad [Cmaj7:2beats Fmaj7:2beats]
        }
    "#;
    let graph_assign = compile(script)
        .graph
        .expect("assignment script should compile");
    let graph_decl = compile(decl_script)
        .graph
        .expect("declaration script should compile");
    assert_eq!(
        graph_assign.nodes, graph_decl.nodes,
        "Statement::Assignment and Statement::Declaration must produce identical nodes"
    );
    assert_eq!(
        graph_assign.connections, graph_decl.connections,
        "Statement::Assignment and Statement::Declaration must produce identical connections"
    );
    let drum_notes: Vec<u8> = graph_assign
        .events
        .iter()
        .filter(|e| e.target_id == "drums" && e.event_type == "note_on")
        .filter_map(|e| e.params.get("note")?.as_f64().map(|n| n.round() as u8))
        .collect();
    assert!(
        drum_notes.contains(&36) && drum_notes.contains(&42) && drum_notes.contains(&39),
        "drums.pattern(#voice, pattern) must schedule kick (36), hat_closed (42), and clap (39), got {drum_notes:?}"
    );
    let (left, right) = tonalang_test_support::render_with_default_chain(script, 44100.0, 2.0);
    assert_eq!(left.len(), right.len());
    assert!(!left.is_empty(), "expected non-empty");

    // 1. Broadband correlation (including dead-center mono sub/kick energy)
    let mut sum_l2 = 0.0_f64;
    let mut sum_r2 = 0.0_f64;
    let mut sum_lr = 0.0_f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(l.is_finite() && r.is_finite(), "Output must be finite");
        sum_l2 += f64::from(l) * f64::from(l);
        sum_r2 += f64::from(r) * f64::from(r);
        sum_lr += f64::from(l) * f64::from(r);
    }
    let denom = (sum_l2 * sum_r2).sqrt().max(1e-12);
    let corr_broadband = sum_lr / denom;

    assert!(
        corr_broadband < 0.94,
        "Expected broadband stereo decorrelation (< 0.94), got corr_broadband={corr_broadband:.4}"
    );

    // 2. Mid/high (> 180 Hz) stereo correlation (where stereo image is perceived, excluding mono sub)
    let alpha = 0.975_f64; // 1st-order HPF around ~180 Hz at 44.1 kHz
    let (mut l_prev, mut r_prev, mut ly_prev, mut ry_prev) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let (mut mh_l2, mut mh_r2, mut mh_lr) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&l, &r) in left.iter().zip(right.iter()) {
        let lx = f64::from(l);
        let rx = f64::from(r);
        let ly = alpha * (ly_prev + lx - l_prev);
        let ry = alpha * (ry_prev + rx - r_prev);
        l_prev = lx;
        r_prev = rx;
        ly_prev = ly;
        ry_prev = ry;
        mh_l2 += ly * ly;
        mh_r2 += ry * ry;
        mh_lr += ly * ry;
    }
    let mh_denom = (mh_l2 * mh_r2).sqrt().max(1e-12);
    let corr_mid_high = mh_lr / mh_denom;

    assert!(
        corr_mid_high < 0.80,
        "Expected wide mid/high (> 180 Hz) stereo decorrelation (< 0.80), got corr_mid_high={corr_mid_high:.4}"
    );
}

#[test]
fn test_dynamic_eq_multiband_comp_spectral_balancer_and_exciter_scripting() {
    let script = r"
        bpm: 130
        lead = PolySynth { waveform: #saw, voices: 4, gain: -6db }
        dyn_eq = DynamicEq {
            mud_freq: 350hz,
            mud_gain: -3.0,
            mud_thresh: -14.0,
            air_freq: 12000hz,
            air_gain: 2.5
        }
        ott = MultibandComp {
            low_thresh: -18.0,
            mid_thresh: -14.0,
            high_thresh: -16.0,
            mode: 1.0
        }
        smart_balancer = SpectralBalancer {
            mud_max: 0.22,
            high_min: 0.06,
            max_mud_cut_db: 5.0
        }
        sparkle = Exciter {
            freq: 4500hz,
            drive: 0.35,
            mix: 0.25
        }
        lead > dyn_eq > ott > smart_balancer > sparkle > master
    ";
    let state = compile(script).graph.expect("script should evaluate");

    assert_eq!(
        state.nodes.get("dyn_eq").map(|n| n.module_type.as_str()),
        Some("DynamicEq")
    );
    assert_eq!(
        state.nodes.get("ott").map(|n| n.module_type.as_str()),
        Some("MultibandComp")
    );
    assert_eq!(
        state
            .nodes
            .get("smart_balancer")
            .map(|n| n.module_type.as_str()),
        Some("SpectralBalancer")
    );
    assert_eq!(
        state.nodes.get("sparkle").map(|n| n.module_type.as_str()),
        Some("Exciter")
    );
}

#[test]
fn test_advanced_mastering_nodes_render_audio_cleanly() {
    let script = r"
        bpm: 128
        lead = PolySynth { waveform: #saw, cutoff: 4000hz, gain: -6db }
        dyn_eq = DynamicEq { mud_freq: 320hz, mud_thresh: -12.0, mud_gain: -4.0 }
        mb = MultibandComp { mode: 1.0, threshold: -15.0 }
        demud = SpectralBalancer { mud_max: 0.22, high_min: 0.06 }
        air = Exciter { freq: 4000hz, drive: 0.3, mix: 0.2 }
        lead > dyn_eq > mb > demud > air > master
        #main 4beats {
          lead [Am7:1beat Fmaj7:1beat Cmaj7:1beat G:1beat]
        }
    ";
    let (left, right) = tonalang_test_support::render_with_default_chain(script, 44100.0, 1.5);
    assert_eq!(left.len(), right.len());
    assert!(!left.is_empty(), "expected non-empty");

    let mut peak = 0.0_f32;
    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(l.is_finite() && r.is_finite(), "Sample must be finite");
        peak = peak.max(l.abs()).max(r.abs());
    }

    assert!(
        peak > 0.01,
        "Rendered output should be audible, peak={peak}"
    );
    assert!(
        peak <= 2.0,
        "Rendered output should not blow up, peak={peak}"
    );
}

#[test]
fn test_mastering_genre_presets_dsl_compilation_and_acoustic_profiles() {
    // 1. Club / EDM mastering preset
    let script_club = r"
        bpm: 128
        mastering: #club
        kick = Drum {}
        kick > master
    ";
    let state_club = compile(script_club)
        .graph
        .expect("club script should compile");
    let master_club = state_club
        .nodes
        .get("master")
        .or_else(|| state_club.nodes.get("out"))
        .expect("master should exist");
    assert_eq!(
        master_club
            .params
            .get("preset")
            .and_then(serde_json::Value::as_f64),
        Some(1.0),
        "mastering: #club must set master preset to 1.0"
    );

    // 2. Warm / Analog mastering preset
    let script_warm = r"
        bpm: 120
        mastering: #warm
        pad = Synth { waveform: #saw }
        pad > master
    ";
    let state_warm = compile(script_warm)
        .graph
        .expect("warm script should compile");
    let master_warm = state_warm
        .nodes
        .get("master")
        .or_else(|| state_warm.nodes.get("out"))
        .expect("master should exist");
    assert_eq!(
        master_warm
            .params
            .get("preset")
            .and_then(serde_json::Value::as_f64),
        Some(2.0),
        "mastering: #warm must set master preset to 2.0"
    );

    // 3. Dynamic / Acoustic mastering preset
    let script_dyn = r"
        bpm: 95
        mastering: #dynamic
        piano = Keys {}
        piano > master
    ";
    let state_dyn = compile(script_dyn)
        .graph
        .expect("dynamic script should compile");
    let master_dyn = state_dyn
        .nodes
        .get("master")
        .or_else(|| state_dyn.nodes.get("out"))
        .expect("master should exist");
    assert_eq!(
        master_dyn
            .params
            .get("preset")
            .and_then(serde_json::Value::as_f64),
        Some(3.0),
        "mastering: #dynamic must set master preset to 3.0"
    );

    // 4. Cinematic / Wide mastering preset
    let script_wide = r"
        bpm: 110
        mastering: #wide
        lead = Synth { waveform: #saw }
        lead > master
    ";
    let state_wide = compile(script_wide)
        .graph
        .expect("wide script should compile");
    let master_wide = state_wide
        .nodes
        .get("master")
        .or_else(|| state_wide.nodes.get("out"))
        .expect("master should exist");
    assert_eq!(
        master_wide
            .params
            .get("preset")
            .and_then(serde_json::Value::as_f64),
        Some(4.0),
        "mastering: #wide must set master preset to 4.0"
    );

    // 5. User explicit parameters and sidechain HPF override in serialized graph
    let script_custom = r"
        bpm: 125
        master = MasterBus {
            preset: #club,
            mono_crossover: 140hz,
            comp_sc_hpf: 90hz
        }
    ";
    let state_custom = compile(script_custom)
        .graph
        .expect("custom script should compile");
    let (sg, ids) = tonalang::audio_engine_bridge::compile_to_serialized_graph(&state_custom);
    let master_id = ids
        .get("out")
        .or_else(|| ids.get("master"))
        .copied()
        .expect("master_id");
    assert_eq!(
        sg.nodes[&master_id].parameters["preset"], 1.0,
        "preset: #club must be translated to 1.0 in serialized graph"
    );
    assert_eq!(
        sg.nodes[&master_id].parameters["mono_crossover"], 140.0,
        "mono_crossover must be 140.0 in serialized graph"
    );
    assert_eq!(
        sg.nodes[&master_id].parameters["comp_sc_hpf"], 90.0,
        "comp_sc_hpf must be 90.0 in serialized graph"
    );
}

#[test]
fn test_compressor_sidechain_hpf_prevents_sub_bass_pumping_in_render() {
    // Render with sidechain HPF enabled (sc_hpf: 120 Hz)
    let script_with_hpf = r"
        bpm: 128
        sub = PolySynth { waveform: #sine, gain: 1.0 }
        lead = PolySynth { waveform: #sine, gain: 0.1 }
        bus_comp = Compressor { threshold: -18db, ratio: 8.0, attack: 5ms, release: 80ms, sc_hpf: 120hz }
        master = MasterBus { comp_ratio: 1.0, loudness_off: 1.0 }
        sub > bus_comp > master
        lead > bus_comp
        #a 2beats {
          sub [C1:2beats]
          lead [C6:2beats]
        }
    ";
    let (left_hpf, right_hpf) =
        tonalang_test_support::render_without_default_chain(script_with_hpf, 44100.0, 1.0);
    assert!(!left_hpf.is_empty(), "expected non-empty");

    // Render without sidechain HPF (sc_hpf: 0)
    let script_no_hpf = r"
        bpm: 128
        sub = PolySynth { waveform: #sine, gain: 1.0 }
        lead = PolySynth { waveform: #sine, gain: 0.1 }
        bus_comp = Compressor { threshold: -18db, ratio: 8.0, attack: 5ms, release: 80ms, sc_hpf: 0hz }
        master = MasterBus { comp_ratio: 1.0, loudness_off: 1.0 }
        sub > bus_comp > master
        lead > bus_comp
        #a 2beats {
          sub [C1:2beats]
          lead [C6:2beats]
        }
    ";
    let (left_no_hpf, right_no_hpf) =
        tonalang_test_support::render_without_default_chain(script_no_hpf, 44100.0, 1.0);
    assert!(!left_no_hpf.is_empty(), "expected non-empty");

    // Measure high-frequency (C6 ~ 1046 Hz) energy by passing through a 1st-order HPF at 500 Hz
    let alpha = 0.93_f64;
    let compute_hf_energy = |samples: &[f32]| -> f64 {
        let mut prev_x = 0.0_f64;
        let mut prev_y = 0.0_f64;
        let mut sum_sq = 0.0_f64;
        for &s in samples.iter().skip(4410) {
            // Skip initial onset ramp
            let x = f64::from(s);
            let y = alpha * (prev_y + x - prev_x);
            prev_x = x;
            prev_y = y;
            sum_sq += y * y;
        }
        sum_sq
    };

    let hf_energy_with_hpf =
        f64::midpoint(compute_hf_energy(&left_hpf), compute_hf_energy(&right_hpf));
    let hf_energy_no_hpf = f64::midpoint(
        compute_hf_energy(&left_no_hpf),
        compute_hf_energy(&right_no_hpf),
    );

    // With sidechain HPF, sub-bass does NOT trigger heavy gain reduction,
    // so high-frequency lead tone retains noticeably more headroom (> 1.10x energy)
    assert!(
        hf_energy_with_hpf > hf_energy_no_hpf * 1.10,
        "Sidechain HPF should preserve high-frequency lead energy against sub-bass pumping. with_hpf={hf_energy_with_hpf:.4}, no_hpf={hf_energy_no_hpf:.4}"
    );
}

#[test]
fn test_master_bus_mono_maker_centers_sub_bass_in_rendered_stream() {
    // 1. Wide sub-bass routed through a 200% stereo imager must be centered to mono
    let script_sub = r"
        bpm: 125
        sub = Synth { waveform: #saw, cutoff: 80hz, gain: 0.8 }
        widener = StereoImager { width: 2.0 }
        sub > widener > master
        #a 2beats {
          sub [C1:2beats]
        }
    ";
    let (left_sub, right_sub) =
        tonalang_test_support::render_with_default_chain(script_sub, 44100.0, 1.0);
    assert_eq!(left_sub.len(), right_sub.len());
    assert!(!left_sub.is_empty(), "expected non-empty");

    let mut sum_l2 = 0.0_f64;
    let mut sum_r2 = 0.0_f64;
    let mut sum_lr = 0.0_f64;
    for (&l, &r) in left_sub.iter().zip(right_sub.iter()).skip(2200) {
        let lx = f64::from(l);
        let rx = f64::from(r);
        sum_l2 += lx * lx;
        sum_r2 += rx * rx;
        sum_lr += lx * rx;
    }
    let sub_corr = sum_lr / (sum_l2 * sum_r2).sqrt().max(1e-12);

    // Sub-bass should be firmly centered mono (> 0.85) thanks to MonoMaker on MasterBus
    assert!(
        sub_corr > 0.85,
        "Sub-bass through 200% stereo widener must be centered to mono by MasterBus MonoMaker, got sub_corr={sub_corr:.4}"
    );

    // 2. High frequencies with wide reverb must retain stereo spread
    let script_lead = r"
        bpm: 125
        lead = PolySynth { waveform: #saw, cutoff: 5000hz, gain: -6db }
        space = Reverb { room_size: 0.8, width: 1.8, mix: 0.5 }
        lead > space > master
        #a 2beats {
          lead [Am7:1beat Fmaj7:1beat]
        }
    ";
    let (left_lead, right_lead) =
        tonalang_test_support::render_with_default_chain(script_lead, 44100.0, 1.0);
    assert_eq!(left_lead.len(), right_lead.len());
    assert!(!left_lead.is_empty(), "expected non-empty");

    let mut high_l2 = 0.0_f64;
    let mut high_r2 = 0.0_f64;
    let mut high_lr = 0.0_f64;
    for (&l, &r) in left_lead.iter().zip(right_lead.iter()).skip(2200) {
        let lx = f64::from(l);
        let rx = f64::from(r);
        high_l2 += lx * lx;
        high_r2 += rx * rx;
        high_lr += lx * rx;
    }
    let lead_corr = high_lr / (high_l2 * high_r2).sqrt().max(1e-12);

    assert!(
        lead_corr < 0.80,
        "High-frequency melodic content must preserve stereo width from Reverb, got lead_corr={lead_corr:.4}"
    );
}

#[test]
fn test_spectral_demask_dsl_routing_and_air_exciter_bridge() {
    let script = r"
        bpm: 128
        kick = Drum { type: #kick }
        bass = PolySynth { waveform: #saw, cutoff: 200hz }
        demask = SpectralDemask { amount: 0.85 }
        master = MasterBus { air: 0.15, style: #club }

        kick > master
        kick > demask.sc
        bass > demask > master
    ";
    let state = compile(script).graph.expect("script should evaluate");

    assert_eq!(
        state.nodes.get("demask").map(|n| n.module_type.as_str()),
        Some("SpectralDemask")
    );

    // Verify sidechain port connection exists from kick to demask
    let sc_conn = state
        .connections
        .iter()
        .find(|c| c.source_id == "kick" && c.target_id == "demask")
        .expect("expected kick -> demask edge");
    assert_eq!(sc_conn.target_param.as_deref(), Some("sc"));

    // Verify bass -> demask main audio connection
    let bass_conn = state
        .connections
        .iter()
        .find(|c| c.source_id == "bass" && c.target_id == "demask")
        .expect("expected bass -> demask edge");
    assert!(bass_conn.target_param.is_none() || bass_conn.target_param.as_deref() == Some("in"));

    // Verify demask -> master (or redirected to __automix mixer by default mix/master interpose)
    assert!(state.connections.iter().any(|c| {
        c.source_id == "demask"
            && (c.target_id == "master" || c.target_id == "out" || c.target_id == "__automix")
    }));
}

#[test]
fn test_all_built_in_presets_pass_mix_topology_linter() {
    let presets = tonalang::presets::get_presets();
    let analyzer = tonalang::analysis::AudioAnalyzer::new(44100.0);

    let mut all_findings = Vec::new();
    for p in presets {
        let compiled = compile(&p.code);
        if let Some(ref graph) = compiled.graph {
            let findings = analyzer.lint_graph(graph);
            for f in findings {
                all_findings.push(format!(
                    "[{}] {}: {} ({})",
                    p.id, f.code, f.message, f.recommendation
                ));
            }
        }
    }

    assert!(
        all_findings.is_empty(),
        "Built-in presets produced mix topology lint warnings:\n{}",
        all_findings.join("\n")
    );
}

#[test]
fn test_all_examples_pass_mix_topology_linter() {
    let analyzer = tonalang::analysis::AudioAnalyzer::new(44100.0);
    let mut all_findings = Vec::new();
    let mut checked_count = 0usize;

    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let entries = std::fs::read_dir(&examples_dir).expect("examples dir must exist");
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("tona") {
            continue;
        }
        let code = std::fs::read_to_string(&path).expect("read example .tona file");
        checked_count += 1;
        let compiled = compile(&code);
        if let Some(ref graph) = compiled.graph {
            let findings = analyzer.lint_graph(graph);
            let file_name = path
                .file_name()
                .expect("example .tona path must have file_name")
                .to_string_lossy()
                .to_string();
            for f in findings {
                all_findings.push(format!(
                    "[{}] {}: {} ({})",
                    file_name, f.code, f.message, f.recommendation
                ));
            }
        }
    }

    assert!(checked_count > 0, "Expected to check at least one example");
    assert!(
        all_findings.is_empty(),
        "Examples produced mix topology lint warnings:\n{}",
        all_findings.join("\n")
    );
}
