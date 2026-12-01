//! Parameter flow tracing test for `DrumMachine` nodes.
//!
//! Traces the full path: `Tona` DSL → evaluator → `CompiledGraph` → bridge → `SerializedGraph`
//! to identify why:
//! 1. The kick sounds like a snare
//! 2. The cowbell's brightness parameter doesn't produce high frequencies
//! 3. Everything sounds dark/muddy

use tonalang::{audio_engine_bridge::compile_to_serialized_graph, compile};

/// Compile a `Tona` snippet and print ALL parameters for every node in the
/// resulting `SerializedGraph`.
fn trace_params(label: &str, script: &str) {
    println!("\n{}", "=".repeat(72));
    println!("TRACE: {label}");
    println!("{}", "=".repeat(72));

    let res = compile(script);
    if !res.diagnostics.is_empty() {
        println!("  DIAGNOSTICS:");
        for d in &res.diagnostics {
            println!(
                "    [{:>7}] L{}:{} — {}",
                d.severity, d.line, d.column, d.message
            );
        }
    }
    let graph = res.graph.expect("Compiled graph must exist");

    println!("\n  --- CompiledGraph nodes ---");
    for (name, cfg) in &graph.nodes {
        println!("  node '{name}' (module_type='{}')", cfg.module_type);
        for (k, v) in &cfg.params {
            println!("    param '{k}' = {v}");
        }
    }

    let (serialized, id_map) = compile_to_serialized_graph(&graph);

    println!("\n  --- SerializedGraph nodes (what audio_engine receives) ---");
    for (name, node_id) in &id_map {
        if let Some(sn) = serialized.nodes.get(node_id) {
            println!(
                "  node '{name}' (module_type='{}', id={node_id:?})",
                sn.module_type
            );
            let mut params: Vec<_> = sn.parameters.iter().collect();
            params.sort_by_key(|(a, _)| *a);
            for (k, v) in &params {
                println!("    param '{k}' = {v}");
            }
            if params.is_empty() {
                println!("    (no parameters)");
            }
        }
    }

    println!("\n  --- Wires ---");
    for w in &serialized.wires {
        let src_name = id_map
            .iter()
            .find(|(_, id)| *id == &w.source_node)
            .map_or("?", |(n, _)| n.as_str());
        let tgt_name = id_map
            .iter()
            .find(|(_, id)| *id == &w.target_node)
            .map_or("?auto-mixer?", |(n, _)| n.as_str());
        println!(
            "  {src_name}:{} -> {tgt_name}:{}",
            w.source_port, w.target_port
        );
    }
}

#[test]
fn test_kick_parameter_flow() {
    let script = r"
bpm: 128

kick = Drum(#kick, punch: 0.92, decay: 220ms)
#a 1bar {
    kick [X _ _ _]
}
";

    trace_params("Kick DrumMachine", script);

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Compiled graph");
    let (serialized, id_map) = compile_to_serialized_graph(&graph);

    let kick_id = id_map.get("kick").expect("kick node must exist");
    let kick_node = serialized.nodes.get(kick_id).expect("kick serialized node");

    println!("\n  === KICK BUG ANALYSIS ===");
    println!("  module_type = '{}'", kick_node.module_type);
    println!("  All parameters: {:?}", kick_node.parameters);

    // Key question: Does "type: #kick" end up as a parameter that DrumMachineNode understands?
    // DrumMachineNode.set_parameter_impl expects "pad<N>_model" format, NOT "type"
    if kick_node.parameters.contains_key("type") {
        println!("  BUG CONFIRMED: 'type' is passed as a raw string parameter.");
        println!("    DrumMachineNode.set_parameter_impl does NOT handle 'type'.");
        println!("    It only handles 'pad<N>_model', 'pad<N>_pitch', etc.");
        println!("    Result: The 'type' parameter is SILENTLY IGNORED.");
    }

    // Check if pad0_model is set
    if !kick_node.parameters.contains_key("pad0_model") {
        println!("  BUG CONFIRMED: 'pad0_model' is NOT set in serialized parameters.");
        println!("    The DrumMachine defaults to pad_models from DEFAULT_PADS,");
        println!("    which already has Kick at pad 0. But the NOTE matters!");
        println!("    A DrumMachine 'kick' node triggers note 36 (kick) by default.");
    }

    // Check what 'punch' maps to
    if kick_node.parameters.contains_key("punch") {
        println!(
            "  NOTE: 'punch' = {} is passed through but DrumMachineNode",
            kick_node.parameters["punch"]
        );
        println!("    set_parameter_impl does NOT handle 'punch'. It's IGNORED.");
    }

    // Check what 'decay' maps to
    if let Some(&decay_val) = kick_node.parameters.get("decay") {
        println!("  NOTE: 'decay' = {decay_val} (converted from 220ms → 0.22 seconds)");
        println!("    DrumMachineNode set_parameter expects 'pad<N>_decay' format.");
        println!("    Plain 'decay' is NOT handled → IGNORED.");
    }
}

#[test]
fn test_cowbell_brightness_parameter_flow() {
    let script = r"
bpm: 128

cowbell = Drum(#cowbell, brightness: 8khz, decay: 150ms)
#a 1bar {
    cowbell [X _ _ _]
}
";

    trace_params("Cowbell with brightness: 8kHz", script);

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Compiled graph");
    let (serialized, id_map) = compile_to_serialized_graph(&graph);

    let cb_id = id_map.get("cowbell").expect("cowbell node must exist");
    let cb_node = serialized
        .nodes
        .get(cb_id)
        .expect("cowbell serialized node");

    println!("\n  === COWBELL BRIGHTNESS BUG ANALYSIS ===");
    println!("  module_type = '{}'", cb_node.module_type);
    println!("  All parameters: {:?}", cb_node.parameters);

    // Check brightness value
    if let Some(&brightness) = cb_node.parameters.get("brightness") {
        println!("  'brightness' = {brightness}");
        println!("    This is 8000.0 Hz passed as a FLOAT to SerializedGraph.");
        println!("    DrumMachineNode.set_parameter_impl does NOT handle 'brightness'.");
        println!("    It expects 'pad<N>_pitch' (normalized 0.0-1.0), NOT Hz values.");
        println!("    RESULT: brightness = 8000.0 Hz is SILENTLY IGNORED.");
    }

    println!("\n  === COWBELL DSP ANALYSIS ===");
    println!("  CowbellSynth DSP hardcodes:");
    println!("    COWBELL_OSC1_FREQ = 540 Hz (square wave)");
    println!("    COWBELL_OSC2_FREQ = 800 Hz (square wave)");
    println!("    COWBELL_FILTER_BASE_FREQ = 800 Hz (BANDPASS filter Q=2.0)");
    println!("  The 'pitch' parameter (0.0-1.0) scales these:");
    println!("    final_pitch = (pitch * 2.0 * master * fine).max(0.1)");
    println!("    → At pitch=0.5 (default): final_pitch = 0.5*2*1*1 = 1.0");
    println!("    → osc1 = 540 * 1.0 = 540 Hz, osc2 = 800 * 1.0 = 800 Hz");
    println!("    → filter = 800 * 1.0 = 800 Hz BANDPASS");
    println!("  Even at pitch=1.0: final_pitch = 2.0");
    println!("    → osc1 = 1080 Hz, osc2 = 1600 Hz, filter = 1600 Hz BANDPASS");
    println!("  NOTHING can produce 8 kHz frequencies.");
    println!("  The bandpass at 800 Hz actively removes everything above ~1.6 kHz.");
}

#[test]
fn test_hat_brightness_parameter_flow() {
    let script = r"
bpm: 128

hats = Drum(#hat_closed, brightness: 12khz, decay: 50ms)
#a 1bar {
    hats [x _ _ _]
}
";

    trace_params("Hat with brightness: 12kHz", script);

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Compiled graph");
    let (serialized, id_map) = compile_to_serialized_graph(&graph);

    let hat_id = id_map.get("hats").expect("hats node must exist");
    let hat_node = serialized.nodes.get(hat_id).expect("hat serialized node");

    println!("\n  === HAT BRIGHTNESS BUG ANALYSIS ===");
    println!("  All parameters: {:?}", hat_node.parameters);

    if let Some(&brightness) = hat_node.parameters.get("brightness") {
        println!("  'brightness' = {brightness}");
        println!("  HatSynth.process() signature: fn process(&mut self, decay: f32)");
        println!("  HatSynth does NOT accept pitch at all!");
        println!("  DrumVoice dispatches: Self::Hat(s) => s.process(decay)");
        println!("  pitch parameter is COMPLETELY DISCARDED for hats.");
        println!("  Hat filter is hardcoded to 8000 Hz highpass.");
    }
}

#[test]
fn test_parameter_domain_mismatch() {
    println!("\n  === DOMAIN MISMATCH ANALYSIS ===");
    println!("  The fundamental problem: UNIT MISMATCH between Tona and DrumMachineNode");
    println!();
    println!("  Tona sends:         DrumMachineNode expects:");
    println!("  ─────────────────────────  ─────────────────────────");
    println!("  type: 'kick' (string)      pad<N>_model: 0.0 (f32 enum)");
    println!("  brightness: 8000.0 (Hz)    pad<N>_pitch: 0.5 (0.0-1.0)");
    println!("  decay: 0.22 (seconds)      pad<N>_decay: 0.5 (0.0-1.0)");
    println!("  punch: 0.92 (0-1)          (not handled at all)");
    println!();
    println!("  The bridge (compile_to_serialized_graph) does NO DrumMachine-specific mapping.");
    println!("  Parameters pass through as-is, and DrumMachineNode.set_parameter_impl");
    println!("  only handles 'pad<N>_<param>' format. So ALL of these are silently dropped:");
    println!("    - 'type', 'brightness', 'punch', 'decay', 'tone', 'snap'");
    println!();
    println!("  WHY EVERYTHING SOUNDS MUDDY:");
    println!("  Since no user params reach the DSP, everything plays with DEFAULT values:");
    println!("    - Kick: pitch=0.5 → 56 Hz base (correct-ish)");
    println!("    - Cowbell: pitch=0.5 → 540/800 Hz with 800 Hz bandpass (very dark)");
    println!("    - Hats: 8 kHz highpass on noise (OK but pitch is ignored)");
    println!("    - All instruments: decay=0.5 (medium, ignoring user decay)");
}

#[test]
fn test_kick_vs_snare_confusion() {
    println!("\n  === KICK-SOUNDS-LIKE-SNARE ANALYSIS ===");
    println!();
    println!("  KickSynth frequencies at default pitch=0.5:");
    println!("    base_freq = 36 + 0.5 * 40 = 56 Hz");
    println!("    pitch_mod_depth = 3.5 (downward sweep from ~250 Hz → 56 Hz)");
    println!("    This IS a kick-like sound.");
    println!();
    println!("  BUT if pitch is NOT 0.5 but some large value (e.g. brightness=8000.0):");
    println!("    base_freq = 36 + 8000 * 40 = 320,036 Hz (ALIASING NOISE)");
    println!("    This would sound like NOISE → snare-like!");
    println!();
    println!("  The 'type' parameter is a STRING and gets dropped by the bridge,");
    println!("  so if 'type' was somehow passed as 'pitch' to pad0, a string would");
    println!("  fail to parse as f32 and the default pitch=0.5 stays. The kick model");
    println!("  is correct (Kick by default at pad 0).");
    println!();
    println!("  The real confusion could come from:");
    println!("  1. The DrumMachine auto-assigns all 16 pads with DEFAULT_PADS models");
    println!("     → pad0=Kick, pad1=Snare, etc.");
    println!("  2. MIDI note routing: if the wrong MIDI note triggers, pad1 (Snare) fires.");
    println!("  3. The 'type: #kick' parameter is IGNORED, so if the user expects it to");
    println!("     configure which model to use, the default pad layout takes over.");
}
