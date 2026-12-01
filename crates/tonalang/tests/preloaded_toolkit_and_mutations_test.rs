//! Tests for Pre-Loaded Toolkits, Kit Presets, and Incremental Mutations in `Tona`.

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

#[test]
fn test_zero_boilerplate_5_line_banger() {
    // Kit-backed track declarations with zero explicit pipe routings!
    let script = r"
    bpm: 132
    root: F#2
    scale: #dorian
    kit: #techno

    kick.four()
    snare.backbeat()
    hats [x x x x  x x x x  x x x x  x x x x]
    acid [F#2 F#2 A2 B2] * 4
    lead.arp([F#3 A3 C#4 E4], 1/16)
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph");
    assert!(graph.nodes.contains_key("kick"));
    assert!(graph.nodes.contains_key("snare"));
    assert!(graph.nodes.contains_key("hats"));
    assert!(graph.nodes.contains_key("acid"));
    assert!(graph.nodes.contains_key("lead"));
    assert!(graph.nodes.contains_key("out"));
    assert!(graph.events.len() >= 20);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    assert_ne!(left.len(), 0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 132.0);
    assert_eq!(report.nan_inf_count, 0);
    assert!(
        report.peak_db_l > -20.0,
        "Must produce punchy audio: got {:.2} dBFS",
        report.peak_db_l
    );
}

#[test]
fn test_producer_kit_genre_presets() {
    let script = r"
    bpm: 140
    kit: #trap

    kick.four()
    snare.backbeat()
    hats [x*2 x*2 x*2 x*2  x*2 x*2 x*2 x*2  x*2 x*2 x*2 x*2  x*2 x*2 x*2 x*2]
    sub [C1:8 Eb1:8 G1:8 _:8]
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph");
    assert!(graph.nodes.contains_key("kick"));
    assert!(graph.nodes.contains_key("snare"));
    assert!(graph.nodes.contains_key("sub"));

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    assert_ne!(left.len(), 0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 140.0);
    assert_eq!(report.nan_inf_count, 0);
}

#[test]
fn test_incremental_node_mutation_property_assignments() {
    let script = r"
    bpm: 128
    kit: #techno

    // Override existing pre-loaded kit node parameters via canonical copy-override syntax
    kick = kick { punch: 0.99, decay: 500ms }
    lead = lead { cutoff: 2.8khz }
    space = Bus(kick, lead).reverb(room: 0.95)

    kick.four()
    lead [A3:2 C4:2 E4:2 _:2] * 2
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph");
    let kick_node = graph.nodes.get("kick").expect("kick node");
    assert_eq!(
        kick_node.params.get("punch").unwrap().as_f64().unwrap(),
        0.99
    );

    let lead_node = graph.nodes.get("lead").expect("lead node");
    assert_eq!(
        lead_node.params.get("cutoff").unwrap().as_f64().unwrap(),
        2800.0
    );

    assert!(graph.nodes.contains_key("space"), "space bus head node");
    let space_reverb_id = &graph
        .connections
        .iter()
        .find(|c| c.source_id == "space" && !c.is_modulation)
        .expect("space -> reverb connection")
        .target_id;
    let space_reverb = graph.nodes.get(space_reverb_id).expect("space reverb node");
    assert_eq!(space_reverb.module_type, "Reverb");
    assert_eq!(
        space_reverb.params.get("decay").unwrap().as_f64().unwrap(),
        0.95
    );
}

#[test]
fn test_method_setters_and_lfo_modulation() {
    let script = r"
    bpm: 125

    // Canonical declaration params, LFO modulation cable & mixer send
    space = Bus().reverb(room: 0.85)
    lead = Saw(cutoff: 3.2khz, res: 0.85)
    wob = Lfo(rate: 2hz)

    wob * 600hz -> lead.cutoff

    mix {
        lead  space: -6db
    }

    lead [C3 G3 Bb3 D4] * 4
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph");
    let lead_node = graph.nodes.get("lead").expect("lead node");
    assert_eq!(
        lead_node.params.get("cutoff").unwrap().as_f64().unwrap(),
        3200.0
    );
    assert_eq!(
        lead_node.params.get("resonance").unwrap().as_f64().unwrap(),
        0.85
    );

    // Verify LFO node was provisioned and wired as a modulation connection
    let lfo_conn = graph
        .connections
        .iter()
        .find(|c| c.target_id == "lead" && c.is_modulation);
    assert!(
        lfo_conn.is_some(),
        "LFO modulation connection must be created"
    );
    assert_eq!(lfo_conn.unwrap().target_param.as_deref(), Some("cutoff"));
}
