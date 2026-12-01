use tonalang::{compile, runtime::AudioRuntime};

mod common;
use common::routes_to_master_via_default_chain;

#[test]
fn test_explicit_port_and_sidechain_routing() {
    let script = r"
    kick = Drum(#kick)
    sub = Synth(waveform: #sine, cutoff: 120hz)
    comp = Compressor(ratio: 4.0)

    sub -> comp -> out
    kick -> comp.sidechain
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "sub" && c.target_id == "comp")
    );
    // comp feeds master through the M2 default chain (comp → __automix → master).
    assert!(routes_to_master_via_default_chain(&graph, "comp"));
    assert!(graph.connections.iter().any(|c| c.source_id == "kick"
        && c.target_id == "comp"
        && c.target_param == Some("sidechain".to_string())));
}

#[test]
fn test_parallel_split_and_merge_routing() {
    let script = r"
    lead = PolySynth(waveform: #saw)
    clean = Amplifier(gain: 1.0)
    chorus = Chorus(depth: 0.5)
    delay = Delay(time: 375ms)

    lead -> clean -> out
    lead -> chorus -> out
    lead -> delay -> out
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "lead" && c.target_id == "clean")
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "lead" && c.target_id == "chorus")
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "lead" && c.target_id == "delay")
    );
    // Each parallel branch merges to master through the M2 default chain
    // (branch → __automix → master).
    assert!(routes_to_master_via_default_chain(&graph, "clean"));
    assert!(routes_to_master_via_default_chain(&graph, "chorus"));
    assert!(routes_to_master_via_default_chain(&graph, "delay"));
}

#[test]
fn test_programmatic_lfo_and_parameter_curves() {
    let script = r"
    lead = PolySynth(waveform: #saw)
    send_amp = Amplifier(gain: -9db)
    space = Reverb(room: 0.8)
    wob = Lfo(shape: #sine, rate: 0.25hz)

    wob * 1.5khz -> lead.cutoff
    lead -> send_amp -> space -> out

    #main 4bars {
        lead [C3:4bars]
        lead.cutoff 300hz -> 4.5khz over 4bars #exp
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert!(graph.connections.iter().any(|c| c.target_id == "lead"
        && c.is_modulation
        && c.target_param == Some("cutoff".to_string())));
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.target_id == "lead" && e.event_type == "automate")
    );
    assert!(graph.nodes.values().any(|n| n.module_type == "Amplifier"));
}

#[test]
fn test_port_and_parameter_autocompletions() {
    let sidechain_completions = tonalang::get_completions("sidechain");
    assert_ne!(sidechain_completions.len(), 0);
    assert_eq!(sidechain_completions[0].kind, "port");

    let cutoff_completions = tonalang::get_completions("cutoff");
    assert_ne!(cutoff_completions.len(), 0);
    assert_eq!(cutoff_completions[0].kind, "parameter");

    let lfo_completions = tonalang::get_completions("lfo");
    assert_ne!(lfo_completions.len(), 0);

    let jump_completions = tonalang::get_completions("jump");
    assert_ne!(jump_completions.len(), 0);
    assert_eq!(jump_completions[0].label, "jump");
    assert_eq!(jump_completions[0].kind, "keyword");

    let mute_completions = tonalang::get_completions("mute");
    assert_ne!(mute_completions.len(), 0);
    assert_eq!(mute_completions[0].label, "mute");

    let solo_completions = tonalang::get_completions("solo");
    assert_ne!(solo_completions.len(), 0);
    assert_eq!(solo_completions[0].label, "solo");

    let vel_completions = tonalang::get_completions("vel");
    assert_ne!(vel_completions.len(), 0);
    assert_eq!(vel_completions[0].label, "vel");
}

#[test]
fn test_musical_frequency_and_math_calculations() {
    let script = r"
    bpm: 140
    root: A4

    // Mathematical calculations for frequencies and ratios
    base_freq = 440hz
    octave_up = base_freq * 2
    fifth = base_freq * 1.5
    fm_ratio = 1.0 + 0.618
    delay_time = (60.0 / 140.0) * 0.75 * 1s

    fm = Fm(ratio: fm_ratio, cutoff: octave_up + fifth)
    delay = Delay(time: delay_time)

    fm -> delay -> out
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();
    assert!(graph.nodes.contains_key("fm"));
    assert!(graph.nodes.contains_key("delay"));
}

#[test]
fn test_ultra_fast_semantic_live_jam() {
    let script = r"
    bpm: 132
    root: Eb1
    scale: #minor
    harmony [i:8bars]

    sub = Sine(cutoff: 140hz)
    arp = Saw(cutoff: 1.8khz)

    kick.duck(sub, amount: 0.7)

    #jam 8bars {
        kick.four()
        hats.offbeat()
        clap.backbeat()
        sub.follow(harmony, [1] * 16)
        arp.arp(harmony, 1/16, mode: #up, octaves: 2)
        arp.cutoff 400hz -> 3.8khz over 8bars
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    // 1. Track presence checks
    assert!(
        graph.nodes.contains_key("kick"),
        "kick must be auto-provisioned"
    );
    assert!(
        graph.nodes.contains_key("hats"),
        "hats must be auto-provisioned"
    );
    assert!(
        graph.nodes.contains_key("clap"),
        "clap must be auto-provisioned"
    );
    assert!(graph.nodes.contains_key("sub"), "sub must be present");
    assert!(graph.nodes.contains_key("arp"), "arp must be present");

    // 2. Auto-routing to master (through the M2 default chain: producer → __automix → master)
    assert!(routes_to_master_via_default_chain(&graph, "kick"));
    assert!(routes_to_master_via_default_chain(&graph, "hats"));
    assert!(routes_to_master_via_default_chain(&graph, "clap"));
    assert!(routes_to_master_via_default_chain(&graph, "sub"));
    assert!(routes_to_master_via_default_chain(&graph, "arp"));

    // 3. Events scheduled properly
    let kick_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == "note_on")
        .count();
    assert_eq!(
        kick_events_count, 32,
        "32-beat four on the floor kick must have 32 hits"
    );

    let hat_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "hats" && e.event_type == "note_on")
        .count();
    assert_eq!(
        hat_events_count, 32,
        "32-beat offbeat hats must have 32 hits"
    );

    let sub_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "sub" && e.event_type == "note_on")
        .count();
    assert_eq!(
        sub_events_count, 128,
        "32-beat 16th note sub follow must have 128 hits"
    );

    let arp_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "arp" && e.event_type == "note_on")
        .count();
    assert_eq!(
        arp_events_count, 128,
        "32-beat 16th note arp must have 128 hits"
    );

    let auto_events_count = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate" && e.target_id == "arp")
        .count();
    assert_eq!(
        auto_events_count, 1,
        "arp.cutoff ramp must generate 1 automation event"
    );
}

#[test]
fn test_live_muting_and_soloing() {
    let script = r"
    bpm: 130
    arp = Saw()

    #jam 8bars {
        kick.four()
        hats.offbeat()
        arp [Eb2 Gb2 Bb2 Db3]
    }

    // Mute kick for breakdown via canonical mix table
    mix {
        kick  mute
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let kick_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .count();
    assert_eq!(
        kick_events_count, 0,
        "Muted kick must have 0 scheduled events"
    );

    let has_hat_events = graph.events.iter().any(|e| e.target_id == "hats");
    assert!(has_hat_events, "Unmuted hats must remain active");
}

#[test]
fn test_live_jam_offline_audio_render() {
    let script = r"
    bpm: 132
    root: Eb1
    scale: #minor
    harmony [i:8bars]

    sub = Sine(cutoff: 140hz)
    arp = Saw(cutoff: 1.8khz)

    kick.duck(sub, amount: 0.7)

    #jam 8bars {
        kick.four()
        hats.offbeat()
        clap.backbeat()
        sub.follow(harmony, [1] * 16)
        arp.arp(harmony, 1/16, mode: #up, octaves: 2)
        arp.cutoff 400hz -> 3.8khz over 8bars
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let sample_rate = 44100.0;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    assert_eq!(left.len(), right.len());
    assert!(left.len() > 10000);

    for (&sample_l, &sample_r) in left.iter().zip(right.iter()) {
        assert!(!sample_l.is_nan() && !sample_r.is_nan());
        assert!(!sample_l.is_infinite() && !sample_r.is_infinite());
    }
}

#[test]
fn test_arithmetic_repetition_multipliers_and_rhythm_chains() {
    let script = r"
    bpm: 128
    root: Eb1
    scale: #minor

    sub = Sine(cutoff: 140hz)
    lead = Saw(cutoff: 1.8khz)

    #jam 8bars {
        kick [X:4] * 4
        hats [x:2] * 8
        sub [Eb1:2] * 8
        lead [Eb2:2 Gb2:2 Bb2:2 Db3:2] * 2
        lead.cutoff 400hz -> 3.5khz over 8bars
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compile error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let kick_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == "note_on")
        .count();
    assert_eq!(
        kick_events_count, 32,
        "kick [X:4] * 4 must generate 32 quarter-note kicks across 32 beats"
    );

    let hat_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "hats" && e.event_type == "note_on")
        .count();
    assert_eq!(
        hat_events_count, 64,
        "hats [x:2] * 8 must generate 64 eighth-note hats across 32 beats"
    );

    let sub_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "sub" && e.event_type == "note_on")
        .count();
    assert_eq!(
        sub_events_count, 64,
        "sub [Eb1:2] * 8 must generate 64 eighth-note sub notes across 32 beats"
    );

    let lead_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .count();
    assert_eq!(
        lead_events_count, 64,
        "lead [Eb2:2 Gb2:2 Bb2:2 Db3:2] * 2 must generate 64 melodic notes across 32 beats"
    );
}

#[test]
fn test_motif_reuse_mutation_and_section_arrangement() {
    let script = r"
    bpm: 132
    root: Eb1
    scale: #minor

    // 1. Define master musical motif (4 eighth notes = 2 beats)
    theme = [Eb2:2 Gb2:2 Bb2:2 Db3:2]

    sub = Sine(cutoff: 140hz)
    lead = Saw(cutoff: 1.8khz)
    pad = PolySynth(waveform: #pad)

    // 2. Section 1: Intro (motif in bass 1 octave down)
    #intro 4bars {
        sub ((theme - 1octave) * 2)
    }

    // 3. Section 2: Drop (bass, lead +1 octave, and reversed pad +2 octaves)
    #drop 4bars {
        kick.four()
        sub ((theme - 1octave) * 2)
        lead ((theme + 1octave) * 2)
        pad ((theme.reverse() + 2octaves) * 2)
        lead.cutoff 400hz -> 3.8khz over 4bars
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compile error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let lead_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .count();
    assert_eq!(lead_events_count, 32, "Lead in Drop must have 32 notes");

    let sub_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "sub" && e.event_type == "note_on")
        .count();
    assert_eq!(
        sub_events_count, 64,
        "Sub across Intro and Drop must have 64 notes"
    );

    let pad_events_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "pad" && e.event_type == "note_on")
        .count();
    assert_eq!(
        pad_events_count, 32,
        "Pad with reversed motif must have 32 notes"
    );
}

#[test]
fn test_script_to_audio_engine_dag_sync() {
    let script = r"
        bpm: 132
        root: A1
        scale: #minor

        kick = Drum(#kick)
        sub = Synth(waveform: #sine, cutoff: 90hz)
        lead = PolySynth(waveform: #saw, cutoff: 2.4khz, res: 0.5)
        verb = Reverb(decay: 0.85, mix: 0.3)

        kick -> out
        sub -> out
        lead -> verb -> out

        #intro 2bars {
            kick.four()
            sub [A1:4 A1:4 C2:4 A1:4].vel(0.9)
            lead.arp([A3 C4 E4 G4], 1/8, mode: #up)
            lead.cutoff 600hz -> 3khz over 2bars
        }
    ";

    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "Expected zero diagnostics during compilation: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("Expected CompiledGraph");

    let sample_rate = 44100.0;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    assert!(runtime.name_to_node_id.contains_key("kick"));
    assert!(runtime.name_to_node_id.contains_key("sub"));
    assert!(runtime.name_to_node_id.contains_key("lead"));
    assert!(runtime.name_to_node_id.contains_key("verb"));
    assert!(runtime.name_to_node_id.contains_key("out"));
    assert_ne!(runtime.sorted_events.len(), 0);

    let (left, right) = runtime.render_offline(4.0);
    assert_eq!(left.len(), right.len());
    assert!(left.len() > 10000);

    for (&sample_l, &sample_r) in left.iter().zip(right.iter()) {
        assert!(!sample_l.is_nan() && !sample_r.is_nan());
        assert!(!sample_l.is_infinite() && !sample_r.is_infinite());
    }
}

#[test]
fn test_live_hot_reloading_clean_sync() {
    let sample_rate = 44100.0;
    let mut runtime = AudioRuntime::new(sample_rate);

    let script_v1 = r"
        bpm: 130
        sub = Synth(waveform: #sine, cutoff: 80hz)
        sub -> out
        #a 1bar {
            sub [C1:4 C1:4 Eb1:4 C1:4].vel(0.8)
        }
    ";
    let g1 = compile(script_v1).graph.expect("Compile v1");
    runtime.load_graph(g1, true);

    let mut left = [0.0f32; 128];
    let mut right = [0.0f32; 128];
    for _ in 0..30 {
        runtime.process(&mut left, &mut right);
    }

    let script_v2 = r"
        bpm: 130
        sub = Synth(waveform: #sine, cutoff: 80hz)
        lead = PolySynth(waveform: #saw, cutoff: 1.8khz)
        delay = Delay(time: 250ms, feedback: 0.4, mix: 0.3)

        sub -> out
        lead -> delay -> out

        #a 1bar {
            sub [C1:4 C1:4 Eb1:4 C1:4].vel(0.8)
            lead.arp([C3 Eb3 G3 Bb3], 1/8, mode: #up)
            lead.cutoff 400hz -> 2.8khz over 1bar
        }
    ";
    let g2 = compile(script_v2).graph.expect("Compile v2");
    runtime.load_graph(g2, true);

    for _ in 0..60 {
        runtime.process(&mut left, &mut right);
        for i in 0..128 {
            assert!(!left[i].is_nan() && !left[i].is_infinite());
            assert!(!right[i].is_nan() && !right[i].is_infinite());
        }
    }
}
