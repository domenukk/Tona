//! Test verifying direct compilation of `Tona` into `audio_engine`'s native `SerializedGraph`.

use tonalang::{audio_engine_bridge::compile_to_serialized_graph, compile};

#[test]
fn test_tonalang_to_audio_engine_graph() {
    let script = r#"
bpm 132;
root: "Eb1";
scale: "minor";

kick = DrumSynth { tone: 55, decay: 0.35 };
acid = LadderFilter { cutoff: 350, res: 0.85 };
lead = PolySynth { wave: "saw" };
delay = Delay { time: 0.375, feedback: 0.5 };
space = Reverb { room: 0.8, mix: 0.3 };

lead > delay > space > out;
acid > out;
kick > out;
"#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compile errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    // Convert to audio_engine SerializedGraph
    let (serialized_graph, id_map) = compile_to_serialized_graph(&graph);
    assert!(
        serialized_graph.nodes.len() >= 5,
        "Must contain all synth and effect nodes"
    );
    assert!(
        serialized_graph.wires.len() >= 3,
        "Must contain routing wires"
    );

    let kick_id = id_map.get("kick").unwrap();
    let kick_node = serialized_graph.nodes.get(kick_id).unwrap();
    assert_eq!(kick_node.module_type, "DrumMachine");

    let acid_id = id_map.get("acid").unwrap();
    let acid_node = serialized_graph.nodes.get(acid_id).unwrap();
    assert_eq!(acid_node.module_type, "LadderFilter");
}
