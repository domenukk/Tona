//! Metering and loudness modules expose control-signal outputs that `Tona` can patch
//! into any parameter: `meter.short_term_lufs -> lead.cutoff` must keep the named source
//! port all the way from the compiled graph to the engine wires.

use tonalang::{audio_engine_bridge::compile_to_serialized_graph, compile};

const METER_NODE: &str = "meter";
const LEAD_NODE: &str = "lead";
const SHORT_TERM_LUFS_PORT: &str = "short_term_lufs";
const CUTOFF_PARAM: &str = "cutoff";
const ERROR_SEVERITY: &str = "error";

const SCRIPT: &str = r"
bpm: 120
lead = Synth(waveform: #saw, cutoff: 1200hz, res: 0.2)
meter = LufsMeter()
lead > meter > out
meter.short_term_lufs -> lead.cutoff
lead [C4:1beat]
";

#[test]
fn lufs_short_term_output_compiles_to_a_named_port_modulation() {
    let compiled = compile(SCRIPT);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != ERROR_SEVERITY),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let modulation = graph
        .connections
        .iter()
        .find(|connection| {
            connection.is_modulation
                && connection.source_id == METER_NODE
                && connection.target_id == LEAD_NODE
        })
        .unwrap_or_else(|| {
            panic!(
                "missing meter -> lead modulation, got {:?}",
                graph.connections
            )
        });
    assert_eq!(
        modulation.source_port.as_deref(),
        Some(SHORT_TERM_LUFS_PORT)
    );
    assert_eq!(modulation.target_param.as_deref(), Some(CUTOFF_PARAM));

    let (serialized, ids) = compile_to_serialized_graph(&graph);
    let meter_id = ids[METER_NODE];
    let lead_id = ids[LEAD_NODE];
    assert!(
        serialized
            .wires
            .iter()
            .any(|wire| wire.source_node == meter_id
                && wire.target_node == lead_id
                && wire.source_port == SHORT_TERM_LUFS_PORT),
        "the engine wire must leave the meter from {SHORT_TERM_LUFS_PORT}, got {:?}",
        serialized.wires
    );
}
