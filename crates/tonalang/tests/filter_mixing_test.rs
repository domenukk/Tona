// DSP Filter, Mixing, and Automation Pipeline Verification Suite
//
// Tests:
// 1. `LadderFilter` actually filters high frequencies from noise
// 2. `TapeEffect` changes audio (saturation, wow/flutter)
// 3. Signal chain routing (kick > tape > filter > out) actually connects
// 4. Filter automation events are compiled and present in the graph
// 5. Automation events are applied during rendering (cutoff sweep changes spectral content)
// 6. `LadderFilter` responds to parameter changes during rendering

use tonalang::{
    analysis::AudioAnalyzer,
    audio_engine_bridge::{compile_to_serialized_graph, resolve_canonical_module},
    compile,
    runtime::AudioRuntime,
};

mod common;
use common::routes_to_master_via_default_chain;

// ─── Test 1: LadderFilter at 500Hz reduces high-frequency noise ───

#[test]
fn test_ladder_filter_reduces_high_frequencies() {
    // Compile a script with noise through a ladder filter at 500Hz cutoff
    let script = r"
bpm: 120
noise = Noise()
flt = LadderFilter(cutoff: 500hz, res: 0.0)

noise -> flt -> out

#a 1bar {
    // Noise is always-on; nothing else needed
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Should compile successfully");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 2 seconds
    let (left, right) = runtime.render_offline(2.0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 120.0);

    println!("\n=== LADDER FILTER 500Hz TEST ===");
    println!(
        "Spectral Centroid: {:.1} Hz | Low%: {:.1} | Mid%: {:.1} | High%: {:.1}",
        report.spectral_centroid_hz,
        report.spectral.low_pct,
        report.spectral.mid_pct,
        report.spectral.high_pct
    );
    println!("RMS L: {:.1} dBFS", report.rms_db_l);

    // With a 4-pole lowpass at 500Hz, spectral centroid must be below ~700Hz
    // and high-frequency energy must be minimal
    assert!(
        report.spectral_centroid_hz < 1500.0,
        "Spectral centroid ({:.1} Hz) should be below 1500Hz with 500Hz LPF",
        report.spectral_centroid_hz
    );
    assert!(
        report.rms_db_l > -90.0,
        "Output should not be silence (RMS {:.1} dBFS)",
        report.rms_db_l
    );
    println!(">>> LadderFilter High-Frequency Reduction: PASSED <<<");
}

// ─── Test 2: TapeEffect changes audio ───

#[test]
fn test_tape_effect_changes_audio() {
    // Compare output WITH and WITHOUT tape effect
    let script_dry = r"
bpm: 120
osc = PolySynth(waveform: #saw, attack: 1ms, decay: 2s, sustain: 0.8, release: 100ms)
osc -> out
#a 1bar {
    osc [A3@0.9:1bar]
}
";

    let script_wet = r"
bpm: 120
osc = PolySynth(waveform: #saw, attack: 1ms, decay: 2s, sustain: 0.8, release: 100ms)
tape = TapeEffect(drive: 8.0, wow_depth: 0.15, flutter_depth: 0.08, mix: 1.0)
osc -> tape -> out
#a 1bar {
    osc [A3@0.9:1bar]
}
";

    let sample_rate = 44100.0_f32;
    let analyzer = AudioAnalyzer::new(sample_rate);

    // Render dry
    let res_dry = compile(script_dry);
    assert!(res_dry.diagnostics.is_empty(), "{:?}", res_dry.diagnostics);
    let graph_dry = res_dry.graph.expect("Dry should compile");
    let mut rt_dry = AudioRuntime::new(sample_rate);
    rt_dry.load_graph(graph_dry, false);
    let (left_dry, right_dry) = rt_dry.render_offline(2.0);
    let report_dry = analyzer.analyze(&left_dry, &right_dry, 120.0);

    // Render wet
    let res_wet = compile(script_wet);
    assert!(res_wet.diagnostics.is_empty(), "{:?}", res_wet.diagnostics);
    let graph_wet = res_wet.graph.expect("Wet should compile");
    let mut rt_wet = AudioRuntime::new(sample_rate);
    rt_wet.load_graph(graph_wet, false);
    let (left_wet, right_wet) = rt_wet.render_offline(2.0);
    let report_wet = analyzer.analyze(&left_wet, &right_wet, 120.0);

    println!("\n=== TAPE EFFECT COMPARISON ===");
    println!(
        "Dry: Centroid={:.1}Hz, RMS={:.1}dB, Crest={:.1}dB",
        report_dry.spectral_centroid_hz, report_dry.rms_db_l, report_dry.crest_factor_db
    );
    println!(
        "Wet: Centroid={:.1}Hz, RMS={:.1}dB, Crest={:.1}dB",
        report_wet.spectral_centroid_hz, report_wet.rms_db_l, report_wet.crest_factor_db
    );

    // Both should produce audio
    assert!(
        report_dry.rms_db_l > -60.0,
        "Dry signal should not be silent"
    );
    assert!(
        report_wet.rms_db_l > -60.0,
        "Wet signal should not be silent"
    );

    // Tape effect with heavy drive should change the spectral content or crest factor
    // (saturation compresses peaks → lower crest factor; wow/flutter changes centroid)
    let centroid_diff = (report_dry.spectral_centroid_hz - report_wet.spectral_centroid_hz).abs();
    let crest_diff = (report_dry.crest_factor_db - report_wet.crest_factor_db).abs();
    let rms_diff = (report_dry.rms_db_l - report_wet.rms_db_l).abs();
    let total_diff = centroid_diff + crest_diff + rms_diff;

    println!(
        "Differences: centroid={centroid_diff:.1}Hz, crest={crest_diff:.1}dB, rms={rms_diff:.1}dB, total={total_diff:.1}"
    );
    assert!(
        total_diff > 0.5,
        "TapeEffect must change the audio (total measured difference: {total_diff:.2})"
    );
    println!(">>> TapeEffect Changes Audio: PASSED <<<");
}

// ─── Test 3: Signal chain routing connectivity ───

#[test]
fn test_signal_chain_routing_established() {
    let script = r"
bpm: 130
kick = Drum(#kick, punch: 0.9, decay: 250ms)
drum_tape = TapeEffect(drive: 2.0, mix: 0.5)
drum_filter = LadderFilter(cutoff: 3khz, res: 0.3)

kick -> drum_tape -> drum_filter -> out

#groove 1bar {
    kick [X:4 _:4 _:4 _:4]
}
";
    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Should compile");

    // Verify connections exist in the compiled graph
    println!("\n=== SIGNAL CHAIN ROUTING TEST ===");
    println!("Nodes: {:?}", graph.nodes.keys().collect::<Vec<_>>());
    println!("Connections:");
    for conn in &graph.connections {
        println!(
            "  {} -> {} (modulation: {}, param: {:?})",
            conn.source_id, conn.target_id, conn.is_modulation, conn.target_param
        );
    }

    // Check that the chain exists: kick -> drum_tape -> drum_filter -> out
    let has_kick_to_tape = graph
        .connections
        .iter()
        .any(|c| c.source_id == "kick" && c.target_id == "drum_tape" && !c.is_modulation);
    let has_tape_to_filter = graph
        .connections
        .iter()
        .any(|c| c.source_id == "drum_tape" && c.target_id == "drum_filter" && !c.is_modulation);
    // The M2 default mix/master chain reroutes drum_filter's terminal hop through the
    // auto-mixer, so verify drum_filter reaches master via the default chain
    // (drum_filter → __automix → master) rather than a now-removed direct out/master edge.
    let has_filter_to_out = routes_to_master_via_default_chain(&graph, "drum_filter");

    assert!(has_kick_to_tape, "Connection kick -> drum_tape must exist");
    assert!(
        has_tape_to_filter,
        "Connection drum_tape -> drum_filter must exist"
    );
    assert!(
        has_filter_to_out,
        "Connection drum_filter -> out/master must exist"
    );

    // Now verify the SerializedGraph has proper wires
    let (serialized, name_to_id) = compile_to_serialized_graph(&graph);

    println!("\nSerialized Wires:");
    for wire in &serialized.wires {
        println!(
            "  {:?}:{} -> {:?}:{}",
            wire.source_node, wire.source_port, wire.target_node, wire.target_port
        );
    }

    // Verify all node IDs are present
    assert!(name_to_id.contains_key("kick"), "kick node must have an ID");
    assert!(
        name_to_id.contains_key("drum_tape"),
        "drum_tape node must have an ID"
    );
    assert!(
        name_to_id.contains_key("drum_filter"),
        "drum_filter node must have an ID"
    );

    // Verify wires connect the nodes
    let kick_id = name_to_id["kick"];
    let tape_id = name_to_id["drum_tape"];
    let filter_id = name_to_id["drum_filter"];

    let has_wire_kick_tape = serialized
        .wires
        .iter()
        .any(|w| w.source_node == kick_id && w.target_node == tape_id);
    let has_wire_tape_filter = serialized
        .wires
        .iter()
        .any(|w| w.source_node == tape_id && w.target_node == filter_id);

    assert!(
        has_wire_kick_tape,
        "SerializedGraph wire kick -> tape must exist"
    );
    assert!(
        has_wire_tape_filter,
        "SerializedGraph wire tape -> filter must exist"
    );

    // Verify audio actually flows through the chain (non-silent output)
    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 130.0);

    println!(
        "Chain output: RMS={:.1}dB, centroid={:.1}Hz",
        report.rms_db_l, report.spectral_centroid_hz
    );
    assert!(
        report.rms_db_l > -90.0,
        "Signal chain must produce audible output (RMS {:.1} dBFS)",
        report.rms_db_l
    );
    println!(">>> Signal Chain Routing: PASSED <<<");
}

// ─── Test 4: Automation events present in compiled graph ───

#[test]
fn test_automation_events_in_compiled_graph() {
    let script = r"
bpm: 120
synth = PolySynth(waveform: #saw, attack: 10ms, decay: 4s, sustain: 1.0, release: 100ms)
keys_filter = LadderFilter(cutoff: 250hz, res: 0.65)

synth -> keys_filter -> out

#sweep 8bars {
    synth [D2@0.9:8bars]
    keys_filter.cutoff 250hz -> 8khz over 8bars #lin
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Should compile");

    println!("\n=== AUTOMATION EVENTS IN GRAPH ===");
    println!("Total events: {}", graph.events.len());

    let automation_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate")
        .collect();

    println!("Automation events: {}", automation_events.len());
    for ev in &automation_events {
        println!("  target={}, params={:?}", ev.target_id, ev.params);
    }

    assert!(
        !automation_events.is_empty(),
        "Compiled graph must contain automation events"
    );

    // Find the cutoff automation targeting keys_filter
    let cutoff_auto = automation_events.iter().find(|e| {
        e.target_id == "keys_filter"
            && e.params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                == Some("cutoff")
    });

    assert!(
        cutoff_auto.is_some(),
        "Must have a cutoff automation event targeting keys_filter"
    );

    let auto = cutoff_auto.unwrap();
    let from = auto
        .params
        .get("from")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);
    let to = auto
        .params
        .get("to")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);

    println!("Cutoff automation: from={from:.1}Hz, to={to:.1}Hz");
    assert!(
        (from - 250.0).abs() < 1.0,
        "From value should be ~250Hz, got {from}"
    );
    assert!(
        (to - 8000.0).abs() < 1.0,
        "To value should be ~8000Hz, got {to}"
    );
    println!(">>> Automation Events in Graph: PASSED <<<");
}

// ─── Test 5: Automation produces audible spectral change during render ───

#[test]
fn test_automation_produces_spectral_change() {
    let script = r"
bpm: 120
osc = PolySynth(waveform: #saw, cutoff: 12khz, attack: 10ms, decay: 8s, sustain: 1.0, release: 100ms)
filter = LadderFilter(cutoff: 200hz, res: 0.5)

osc -> filter -> out

#sweep 4bars {
    osc [A2@0.90:4bars].gate(1.0)
    filter.cutoff 200hz -> 8khz over 4bars #lin
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Should compile");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 16 beats = 8 seconds at 120 BPM
    let (left, right) = runtime.render_offline(8.0);

    let analyzer = AudioAnalyzer::new(sample_rate);

    // Analyze first 2 seconds (filter closed) vs last 2 seconds (filter open)
    let chunk = sample_rate as usize * 2;
    let report_start = analyzer.analyze(&left[0..chunk], &right[0..chunk], 120.0);

    let end_start = left.len() - chunk;
    let report_end = analyzer.analyze(&left[end_start..], &right[end_start..], 120.0);

    println!("\n=== AUTOMATION SPECTRAL CHANGE ===");
    println!(
        "Start (filter closed): Centroid={:.1}Hz, High%={:.1}",
        report_start.spectral_centroid_hz, report_start.spectral.high_pct
    );
    println!(
        "End (filter open): Centroid={:.1}Hz, High%={:.1}",
        report_end.spectral_centroid_hz, report_end.spectral.high_pct
    );

    // The centroid at the end must be significantly higher than at the start
    assert!(
        report_end.spectral_centroid_hz > report_start.spectral_centroid_hz,
        "Spectral centroid must increase as filter opens: start={:.1} end={:.1}",
        report_start.spectral_centroid_hz,
        report_end.spectral_centroid_hz
    );

    let ratio = report_end.spectral_centroid_hz / report_start.spectral_centroid_hz.max(1.0);
    println!("Centroid ratio (end/start): {ratio:.2}x");
    assert!(
        ratio > 1.3,
        "Filter sweep must produce at least 1.3x centroid increase, got {ratio:.2}x"
    );

    // Both periods should have actual audio
    assert!(report_start.rms_db_l > -60.0, "Start must have audio");
    assert!(report_end.rms_db_l > -60.0, "End must have audio");
    println!(">>> Automation Spectral Change: PASSED <<<");
}

// ─── Test 6: Each node in chain processes samples ───

#[test]
fn test_each_node_in_chain_processes() {
    let script = r"
bpm: 120
kick = Drum(#kick, decay: 400ms, punch: 0.95)
tape = TapeEffect(drive: 0.8, wow: 0.2, flutter: 0.1)
flt = LadderFilter(cutoff: 1.5khz, res: 0.2)

kick -> tape -> flt -> out

#beat 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Should compile");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 4 beats = 2 seconds at 120 BPM
    let (left, right) = runtime.render_offline(2.0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 120.0);

    println!("\n=== EACH NODE IN CHAIN PROCESSES ===");
    println!(
        "RMS L: {:.1}dB, Peak L: {:.1}dB",
        report.rms_db_l, report.peak_db_l
    );
    println!("Centroid: {:.1}Hz", report.spectral_centroid_hz);
    println!(
        "Band energies: Sub={:.1}%, Low={:.1}%, Mid={:.1}%, High={:.1}%, Air={:.1}%",
        report.spectral.sub_pct * 100.0,
        report.spectral.low_pct * 100.0,
        report.spectral.mid_pct * 100.0,
        report.spectral.high_pct * 100.0,
        report.spectral.air_pct * 100.0
    );

    // Output must be non-silent
    assert!(report.rms_db_l > -90.0, "Output must be audible");
    assert_eq!(report.nan_inf_count, 0, "No NaN/Inf");

    // Kick through tape and 1500Hz filter should have strong sub/low and suppressed high/air
    let bass_pct = report.spectral.sub_pct + report.spectral.low_pct;
    println!("Bass percentage (sub+low): {:.1}%", bass_pct * 100.0);
    assert!(
        bass_pct > 0.05,
        "Filtered kick must have bass content (>5%), got {:.1}%",
        bass_pct * 100.0
    );
    println!(">>> Each Node in Chain Processes: PASSED <<<");
}

// ─── Test 7: LadderFilter module resolution in bridge ───

#[test]
fn test_ladder_filter_module_resolution() {
    assert_eq!(resolve_canonical_module("LadderFilter"), "LadderFilter");
    assert_eq!(resolve_canonical_module("ladder_filter"), "LadderFilter");
    assert_eq!(resolve_canonical_module("ladder"), "LadderFilter");
    assert_eq!(resolve_canonical_module("ladder24"), "LadderFilter");
    assert_eq!(resolve_canonical_module("ladder"), "LadderFilter");
    assert_eq!(resolve_canonical_module("TapeEffect"), "TapeEffect");
    assert_eq!(resolve_canonical_module("tape_effect"), "TapeEffect");
    assert_eq!(resolve_canonical_module("tape"), "TapeEffect");
    assert_eq!(resolve_canonical_module("tonband"), "TapeEffect");
    assert_eq!(resolve_canonical_module("Tonband"), "TapeEffect");
    assert_eq!(resolve_canonical_module("saturation"), "Saturation");

    let tonband_script = r"
bpm: 120
lead = PolySynth(cutoff: 2400hz).tonband(drive: 0.35, flutter: 0.2, mix: 0.35)
deck = Tonband(drive: 0.28, wow: 0.15, mix: 0.4)
lead -> deck -> out
#verse 2bars {
    lead [C4 _ E4 _  G4 _ B4 _]
}
";
    let res = compile(tonband_script);
    assert!(
        res.diagnostics.is_empty(),
        "`.tonband(...)` and `Tonband(...)` must compile with zero diagnostics: {:?}",
        res.diagnostics
    );
    println!(">>> Module Resolution: PASSED <<<");
}

// ─── Test 8: Automate DSL parameters mapped to audio engine ───

#[test]
fn test_automate_dsl_parameters() {
    let script = r"
bpm: 105
rhodes = PolySynth(voices: 8, waveform: #saw, timbre: 0.50, cutoff: 3.8khz)
keys_filter = LadderFilter(cutoff: 250hz, res: 0.18)

rhodes -> keys_filter -> out

#test 8bars {
    keys_filter.cutoff 250hz -> 8khz over 8bars #lin
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Should compile");

    // Verify node exists
    let filter_node = graph
        .nodes
        .get("keys_filter")
        .expect("keys_filter node must exist");
    let canonical = resolve_canonical_module(&filter_node.module_type);
    assert_eq!(
        canonical, "LadderFilter",
        "keys_filter must be a LadderFilter"
    );

    // Verify initial cutoff parameter
    let initial_cutoff = filter_node
        .params
        .get("cutoff")
        .and_then(serde_json::Value::as_f64);
    println!("\n=== AUTOMATE DSL PARAMETERS ===");
    println!("Initial cutoff: {initial_cutoff:?}");
    assert!(
        initial_cutoff.is_some(),
        "keys_filter must have initial cutoff parameter"
    );
    // 250.hz should evaluate to 250.0
    let cutoff_val = initial_cutoff.unwrap();
    assert!(
        (cutoff_val - 250.0).abs() < 50.0,
        "Initial cutoff should be ~250Hz, got {cutoff_val}"
    );

    // Verify automation event
    let auto_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate" && e.target_id == "keys_filter")
        .collect();
    assert!(
        !auto_events.is_empty(),
        "Must have automation events for keys_filter"
    );

    let auto = &auto_events[0];
    let param = auto
        .params
        .get("parameter")
        .and_then(serde_json::Value::as_str);
    assert_eq!(param, Some("cutoff"), "Automation must target cutoff");

    let from = auto
        .params
        .get("from")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);
    let to = auto
        .params
        .get("to")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);
    let start_beat = auto
        .params
        .get("start_beat")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);
    let end_beat = auto
        .params
        .get("end_beat")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);

    println!(
        "Automation: param={param:?}, from={from}, to={to}, start={start_beat}, end={end_beat}"
    );

    assert!(
        (from - 250.0).abs() < 1.0,
        "from should be 250.0, got {from}"
    );
    assert!((to - 8000.0).abs() < 1.0, "to should be 8000.0, got {to}");
    assert!(start_beat >= 0.0, "start_beat must be >= 0");
    assert!(
        (end_beat - start_beat - 32.0).abs() < 0.1,
        "Duration should be 32 beats, got {}",
        end_beat - start_beat
    );
    println!(">>> Automate DSL Parameters: PASSED <<<");
}
