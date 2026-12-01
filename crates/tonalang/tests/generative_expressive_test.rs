use tonalang::{
    compile,
    runtime::AudioRuntime,
    theory::{get_scale_intervals, parse_note},
};

mod common;
use common::routes_to_master_via_default_chain;

#[test]
fn test_choose_and_shuffle_properties() {
    let script = r"
    bpm: 120
    pool = [C3 Eb3 G3 Bb3]
    chosen = choose(pool)
    s = shuffle(pool)
    empty_pick = choose([])

    lead = SingingLead()
    lead -> out
    lead [chosen:4]
    lead s.slow(4)
    lead [empty_pick:4]
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    // Check that lead events contain only elements from pool or empty fallback (0.0/60.0)
    for evt in &graph.events {
        if evt.event_type == "note_on" {
            let note = evt
                .params
                .get("note")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            assert!(
                note == 48.0
                    || note == 51.0
                    || note == 55.0
                    || note == 58.0
                    || note == 0.0
                    || note == 60.0,
                "Note {note} must be from pool"
            );
        }
    }
}

#[test]
fn test_random_notes_scale_containment() {
    let script = r#"
    bpm: 120
    root: Eb2
    scale: #minor

    gen = random_notes(24, root: "Eb", octave: 2, scale: "minor")
    arp = SingingLead()
    arp -> out
    arp gen
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let eb_root_midi = parse_note("Eb2").unwrap().midi;
    let intervals = get_scale_intervals("minor");

    for evt in &graph.events {
        if evt.event_type == "note_on" {
            let note = evt.params.get("note").and_then(|v| v.as_f64()).unwrap();
            let semitone_offset = ((note - eb_root_midi).round() as i32 % 12 + 12) % 12;
            assert!(
                intervals.contains(&semitone_offset),
                "Generated note {note} (offset {semitone_offset}) must be in Eb minor scale"
            );
        }
    }
}

#[test]
fn test_parallel_chains_and_concurrent_routing() {
    let script = r#"
    bpm: 130
    kick = DrumRack(sample: "analog_kick_909")
    hat = DrumRack(sample: "closed_hat_909")
    lead = SingingLead()
    lpf = LadderFilter(cutoff: 1.2khz)
    delay = Delay(mix: 0.3)
    reverb = Reverb(mix: 0.2)

    // Multi-source parallel merge into master
    kick -> out
    hat -> out

    // Single source split to multiple parallel effects chains concurrently
    lead -> delay
    lead -> reverb
    delay -> lpf -> out
    reverb -> lpf

    #beat 1bar {
        kick.on(1, 2, 3, 4, dur: 4beats)
        hat.every(1/16, dur: 4beats)
        lead [C4:4 Eb4:4 G4:4 Bb4:4]
    }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    // Verify connections:
    // kick -> out, hat -> out, lead -> delay, lead -> reverb, delay -> lpf, reverb -> lpf, lpf -> out
    // The M2 default mix/master chain ADDS edges (producers→__automix, __automix→master,
    // master→__auto_visualizer) on top of the user's routing, so the total is no longer the
    // pre-M2 count of 7. Assert the user's routing survives (interpose only adds, never
    // removes) — the explicit per-edge + chain-faithful reachability assertions below verify
    // the exact required topology.
    assert!(
        graph.connections.len() >= 7,
        "user routing must survive the interpose (got {} edges)",
        graph.connections.len()
    );
    let delay_src = graph
        .connections
        .iter()
        .find(|c| c.target_id == "delay" && c.source_id != "__automix")
        .map(|c| c.source_id.clone());
    let reverb_src = graph
        .connections
        .iter()
        .find(|c| c.target_id == "reverb" && c.source_id != "__automix")
        .map(|c| c.source_id.clone());
    assert!(
        delay_src.is_some() && delay_src == reverb_src,
        "lead chain tail must fan out to both delay and reverb: delay_src={delay_src:?}, reverb_src={reverb_src:?}"
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "delay" && c.target_id == "lpf")
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "reverb" && c.target_id == "lpf")
    );
    // The M2 default mix/master chain reroutes each producer's terminal hop through
    // the auto-mixer, so verify each still reaches master THROUGH the default chain
    // (producer → … → __automix → master) rather than via a now-removed direct edge.
    assert!(routes_to_master_via_default_chain(&graph, "lpf"));
    assert!(routes_to_master_via_default_chain(&graph, "kick"));
    assert!(routes_to_master_via_default_chain(&graph, "hat"));
}

#[test]
fn test_drunk_walk_bounds_and_steps() {
    let script = r"
    bpm: 120
    root: C3
    scale: #major

    walk = drunk(48, 16, step: 2)
    bass = AnalogMono()
    bass -> out
    bass walk
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let mut prev_note: Option<f64> = None;
    for evt in &graph.events {
        if evt.event_type == "note_on" {
            let note = evt.params.get("note").and_then(|v| v.as_f64()).unwrap();
            if let Some(prev) = prev_note {
                let delta = (note - prev).abs();
                assert!(
                    delta <= 12.0,
                    "Drunk walk delta {delta} between {prev} and {note} must be bounded"
                );
            }
            prev_note = Some(note);
        }
    }
}

#[test]
fn test_random_rhythm_hit_counts() {
    let script = r"
    bpm: 120
    r1 = random_rhythm(5, 16)
    r2 = random_rhythm(0, 8)
    r3 = random_rhythm(8, 8)
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    assert!(res.ast.is_some());
}

#[test]
fn test_maybe_conditional_prob_bounds() {
    let script_never = r#"
    bpm: 120
    hat = DrumRack(sample: "closed_hat_909")
    hat -> out
    maybe(0.0) {
        hat.on(1, 2, 3, 4, dur: 4beats)
    }
    "#;
    let res_never = compile(script_never);
    assert!(
        res_never.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res_never.diagnostics
    );
    assert_eq!(
        res_never.graph.unwrap().events.len(),
        0,
        "maybe(0.0) must schedule 0 events"
    );

    let script_always = r#"
    bpm: 120
    hat = DrumRack(sample: "closed_hat_909")
    hat -> out
    maybe(1.0) {
        hat.on(1, 2, 3, 4, dur: 4beats)
    }
    "#;
    let res_always = compile(script_always);
    assert!(
        res_always.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res_always.diagnostics
    );
    assert_eq!(
        res_always.graph.unwrap().events.len(),
        4,
        "maybe(1.0) must schedule all 4 events"
    );
}

#[test]
fn test_speed_double_and_half_time_timings() {
    let script = r#"
    bpm: 120
    hat = DrumRack(sample: "closed_hat_909")
    hat -> out

    #normal 2beats {
        hat.every(1/16, dur: 2beats)
    }

    #double 2beats {
        double_time {
            hat.every(1/16, dur: 2beats)
        }
    }

    #half 2beats {
        half_time {
            hat.every(1/16, dur: 2beats)
        }
    }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let mut normal_events = Vec::new();
    let mut double_events = Vec::new();
    let mut half_events = Vec::new();

    for e in &graph.events {
        if e.time_in_beats < 2.0 {
            normal_events.push(e.time_in_beats);
        } else if e.time_in_beats < 4.0 {
            double_events.push(e.time_in_beats);
        } else if e.time_in_beats < 6.0 {
            half_events.push(e.time_in_beats);
        }
    }

    // Normal: 1/16th = 0.25 beat spacing -> 8 events in 2 beats
    assert_eq!(normal_events.len(), 8);
    let normal_delta = normal_events[1] - normal_events[0];
    assert!((normal_delta - 0.25).abs() < 0.001);

    // Double time: 1/32nd = 0.125 beat spacing -> 16 events in 2 beats
    assert_eq!(double_events.len(), 16);
    let double_delta = double_events[1] - double_events[0];
    assert!((double_delta - 0.125).abs() < 0.001);

    // Half time: 1/8th = 0.5 beat spacing -> 4 events in 2 beats
    assert_eq!(half_events.len(), 4);
    let half_delta = half_events[1] - half_events[0];
    assert!((half_delta - 0.5).abs() < 0.001);
}

#[test]
fn test_accelerando_drum_roll_timing() {
    let script = r#"
    bpm: 120
    snare = DrumRack(sample: "crisp_snare_808")
    snare -> out
    snare.roll(hits: 16, dur: 4beats, accel: true, vol: 0.9)
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    assert_eq!(graph.events.len(), 16);
    let times: Vec<f64> = graph.events.iter().map(|e| e.time_in_beats).collect();

    // First delta vs last delta: last delta must be substantially smaller (accelerating into the drop!)
    let first_delta = times[1] - times[0];
    let last_delta = times[15] - times[14];
    assert!(
        last_delta < first_delta,
        "Accelerando roll must decrease interval (first: {first_delta}, last: {last_delta})"
    );
}

#[test]
fn test_filter_macros_and_automation_events() {
    let script = r"
    bpm: 128
    arp = SingingLead(osc: #saw)
    arp -> out

    #main 8bars {
        arp [C3:1bar] * 8
        arp.lpf(from: 350hz, to: 3.2khz, dur: 16beats)
        arp.hpf(from: 20hz, to: 500hz, dur: 8beats)
        arp.dive(from: 3.2khz, to: 400hz, dur: 4beats)
        bpm 128 -> 140 over 32beats
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let auto_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate")
        .collect();
    assert_eq!(auto_events.len(), 4);

    let lpf_evt = auto_events
        .iter()
        .find(|e| {
            e.params.get("parameter").and_then(|v| v.as_str()) == Some("cutoff")
                && e.params.get("from").and_then(|v| v.as_f64()) == Some(350.0)
        })
        .unwrap();
    assert_eq!(
        lpf_evt.params.get("to").and_then(|v| v.as_f64()),
        Some(3200.0)
    );

    let hpf_evt = auto_events
        .iter()
        .find(|e| e.params.get("parameter").and_then(|v| v.as_str()) == Some("hpf_cutoff"))
        .unwrap();
    assert_eq!(
        hpf_evt.params.get("from").and_then(|v| v.as_f64()),
        Some(20.0)
    );
    assert_eq!(
        hpf_evt.params.get("to").and_then(|v| v.as_f64()),
        Some(500.0)
    );

    let bpm_evt = auto_events
        .iter()
        .find(|e| e.params.get("parameter").and_then(|v| v.as_str()) == Some("bpm"))
        .unwrap();
    assert_eq!(
        bpm_evt.params.get("from").and_then(|v| v.as_f64()),
        Some(128.0)
    );
    assert_eq!(
        bpm_evt.params.get("to").and_then(|v| v.as_f64()),
        Some(140.0)
    );
}

#[test]
fn test_full_generative_composition_offline_render() {
    let script = r#"
    bpm: 132
    root: Eb1
    scale: #minor

    kick = DrumRack(sample: "analog_kick_909")
    sub = AnalogMono(osc: #sine, cutoff: 120hz)
    arp = SingingLead(osc: #saw, res: 0.7)
    hat = DrumRack(sample: "open_hat_909")
    snare = DrumRack(sample: "crisp_snare_808")

    kick -> out
    sub -> out
    arp -> out
    hat -> out
    snare -> out

    gen_arp = random_notes(16, root: "Eb", octave: 2, scale: "minor")

    #intro 4bars {
        kick.on(1, 2, 3, 4, dur: 16beats)
        sub [Eb1:4 Eb1:4 Eb1:4 Eb1:4]
        arp gen_arp
        arp.lpf(from: 300hz, to: 1.8khz, dur: 16beats)
    }

    #drop 4bars {
        kick.on(1, 2, 3, 4, dur: 16beats)
        hat.off(dur: 16beats)
        sub [Eb1:4 Eb1:4 Gb1:4 Bb1:4]
        arp gen_arp
        arp.lpf(from: 1.8khz, to: 3.8khz, dur: 16beats)
    }

    #breakdown_roll 2bars {
        arp.dive(from: 3.8khz, to: 600hz, dur: 4beats)
        snare.roll(hits: 16, dur: 8beats, accel: true)
        bpm 132 -> 140 over 8beats
    }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(6.0);
    assert_eq!(left.len(), right.len());
    assert!(left.len() > 10000);

    for (l, r) in left.iter().zip(right.iter()) {
        assert!(!l.is_nan() && !r.is_nan(), "Samples must not be NaN");
        assert!(
            !l.is_infinite() && !r.is_infinite(),
            "Samples must not be Infinite"
        );
        assert!(
            l.abs() <= 1.05 && r.abs() <= 1.05,
            "Samples must not hard clip beyond ceiling"
        );
    }
}
