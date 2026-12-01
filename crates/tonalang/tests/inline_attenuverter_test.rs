//! Integration and AST compilation tests for inline attenuverter pipe arithmetic (Track K.3).

use tonalang::{compile, runtime::AudioRuntime};

const TEST_SAMPLE_RATE: f32 = 44100.0;
const PARAM_NAME_CUTOFF: &str = "cutoff";
const NODE_NAME_LFO: &str = "lfo";
const NODE_NAME_FILTER: &str = "filter";
const TOLERANCE: f64 = 1e-4;

#[test]
fn test_tona_inline_pipe_attenuverter_scale_and_offset() {
    let script = r"
        lfo = Lfo(rate: 2hz, shape: #sine)
        filter = LadderFilter(cutoff: 1khz, res: 0.5)
        lead = Synth(waveform: #saw)
        lead -> filter -> out
        lfo * -0.5 + 0.25 -> filter.cutoff
        lead [C3]
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    // Verify modulation connection AST properties
    let mod_conn = graph
        .connections
        .iter()
        .find(|c| {
            c.source_id == NODE_NAME_LFO
                && c.target_id == NODE_NAME_FILTER
                && c.target_param.as_deref() == Some(PARAM_NAME_CUTOFF)
        })
        .expect("Expected modulation connection from lfo to filter.cutoff");

    assert!(
        mod_conn.is_modulation,
        "Connection should be marked as modulation"
    );
    assert_eq!(mod_conn.target_param.as_deref(), Some(PARAM_NAME_CUTOFF));
    assert!(
        (mod_conn.mod_amount.expect("mod_amount present") - (-0.5)).abs() < TOLERANCE,
        "Expected mod_amount == -0.5, got {:?}",
        mod_conn.mod_amount
    );
    assert!(
        (mod_conn.mod_offset.expect("mod_offset present") - 0.25).abs() < TOLERANCE,
        "Expected mod_offset == 0.25, got {:?}",
        mod_conn.mod_offset
    );

    // Verify AudioRuntime renders audio cleanly with this attenuverted modulation
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.play();

    let mut out_l = vec![0.0_f32; 256];
    let mut out_r = vec![0.0_f32; 256];
    let mut max_abs = 0.0_f32;

    for _ in 0..16 {
        runtime.process(&mut out_l, &mut out_r);
        for &s in out_l.iter().chain(out_r.iter()) {
            assert!(!s.is_nan(), "Audio output contained NaN");
            assert!(!s.is_infinite(), "Audio output contained Inf");
            max_abs = max_abs.max(s.abs());
        }
    }

    assert!(
        max_abs > 0.001,
        "Expected active audio output through attenuverted filter, got max peak {max_abs}"
    );
}

#[test]
fn test_tona_inline_pipe_attenuverter_variations() {
    // 1. Division and subtraction: lfo / 2.0 - 0.1 -> filter.cutoff
    let script1 = r"
        lfo = Lfo(rate: 1hz)
        filter = ZdfFilter(cutoff: 2khz)
        lead = Synth(waveform: #saw)
        lead -> filter -> out
        lfo / 2.0 - 0.1 -> filter.cutoff
        lead [C3]
    ";
    let res1 = compile(script1);
    assert!(res1.diagnostics.is_empty(), "{:?}", res1.diagnostics);
    let g1 = res1.graph.expect("graph1");
    let conn1 = g1
        .connections
        .iter()
        .find(|c| c.source_id == "lfo" && c.target_id == "filter" && c.is_modulation)
        .expect("conn1");
    assert!((conn1.mod_amount.expect("scale") - 0.5).abs() < TOLERANCE);
    assert!((conn1.mod_offset.expect("offset") - (-0.1)).abs() < TOLERANCE);

    // 2. Addition before scale or positive scaling: lfo * 0.4 + 0.2 -> filter.cutoff
    let script2 = r"
        lfo = Lfo(rate: 1hz)
        filter = ZdfFilter(cutoff: 2khz)
        lead = Synth(waveform: #saw)
        lead -> filter -> out
        lfo * 0.4 + 0.2 -> filter.cutoff
        lead [C3]
    ";
    let res2 = compile(script2);
    assert!(res2.diagnostics.is_empty(), "{:?}", res2.diagnostics);
    let g2 = res2.graph.expect("graph2");
    let conn2 = g2
        .connections
        .iter()
        .find(|c| c.source_id == "lfo" && c.target_id == "filter" && c.is_modulation)
        .expect("conn2");
    assert!((conn2.mod_amount.expect("scale") - 0.4).abs() < TOLERANCE);
    assert!((conn2.mod_offset.expect("offset") - 0.2).abs() < TOLERANCE);
}
