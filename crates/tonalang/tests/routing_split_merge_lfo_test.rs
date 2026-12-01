use tonalang::{compile, runtime::AudioRuntime};

mod common;
use common::routes_to_master_via_default_chain;

#[test]
fn test_routing_out_split_merge_and_lfo() {
    let script = r"
bpm: 130
root: D2
scale: #phrygian

// 1. Direct Module Declarations
kick = Drum(#kick, punch: 0.95)
clap = Drum(#clap)
bass = PolySynth(voices: 1, waveform: #saw, cutoff: 200hz)
lead = PolySynth(voices: 2, waveform: #saw)
filter = LadderFilter(cutoff: 800hz, res: 0.7)
chorus = Chorus(rate: 0.5hz, depth: 0.8)
delay = Delay(time: 250ms, feedback: 0.4)
sidechain = Compressor(thresh: -16db, ratio: 4.0)
sweep_lfo = Lfo(rate: 0.25hz, shape: #sine)

// 2. Routing Features:
// A. Using 'out' directly (alias for master):
kick -> out

// B. Merging: multiple sources routed to a single node:
bass -> filter
lead -> filter

// C. Splitting: single source split into parallel effects:
filter -> chorus
filter -> delay

// D. Merging back into sidechain and 'out':
chorus -> sidechain -> out
delay -> sidechain -> out

// E. LFO Modulation of another node's parameter:
sweep_lfo -> filter.cutoff

// F. Note: 'clap' has no explicit routing, so it routes to 'out' by default!

#groove 2bars {
    kick.four()
    clap.backbeat()
    bass [D2 D2 F2 G2]/4
    lead [A3 C4 D4 F4]/4
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Expected compiled audio graph");

    // Check connections
    // kick -> out (rerouted through the M2 default chain: kick → __automix → master)
    assert!(routes_to_master_via_default_chain(&graph, "kick"));

    // clap -> out (default auto-routing, likewise through the default chain)
    assert!(routes_to_master_via_default_chain(&graph, "clap"));

    // bass -> filter and lead -> filter (merging)
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "bass" && c.target_id == "filter")
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "lead" && c.target_id == "filter")
    );

    // filter -> chorus and filter -> delay (splitting)
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "filter" && c.target_id == "chorus")
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "filter" && c.target_id == "delay")
    );

    // sweep_lfo -> filter.cutoff (LFO modulation)
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "sweep_lfo" && c.target_id == "filter" && c.is_modulation)
    );

    // Offline audio rendering test
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);

    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak > 0.001, "Audio rendering must produce sound");
}
