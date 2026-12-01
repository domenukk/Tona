//! Comprehensive Feature Acceptance Test Suite for `Tona`
//!
//! Validates that every syntactic, musical, routing, and DSP feature
//! is cleanly accepted by compiler, evaluator, audio graph bridge, and runtime.

use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_feature_acceptance_global_directives_and_music_theory() {
    let script = r"
bpm: 128
root: Eb2
scale: #dorian
swing: 0.12
harmony [Dm9:2beats Bbmaj7:2beats Gm9:2beats Am7:2beats | Fdim7:2beats Csus4:2beats Aaug:1bar]

euc_rhythm = [x(5, 16)]

kick = Drum(#kick)
arp_synth = Saw(decay: 180ms)
pad = PolySynth(waveform: #triangle, attack: 400ms, release: 1.2s)

kick -> out
arp_synth -> out
pad -> out

#theory_test 4bars {
    pad harmony
    kick euc_rhythm
    arp_synth.arp(harmony, 1/16, mode: #updown)
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");
    assert_eq!(graph.bpm, 128.0);
    assert_eq!(graph.root, "Eb2");
}

#[test]
fn test_feature_acceptance_all_dsp_modules_and_parameter_aliases() {
    let script = r"
bpm: 130
root: D1

// Drum Synthesis Voices
kick  = Drum(#kick, punch: 0.95, decay: 350ms)
snare = Drum(#snare, punch: 0.8, decay: 150ms)
hat_c = Drum(#hat_closed, brightness: 9khz, decay: 50ms)
hat_o = Drum(#hat_open, brightness: 8.5khz, decay: 300ms)
clap  = Drum(#clap, snap: 0.85, decay: 200ms)
ride  = Drum(#ride, brightness: 10khz, decay: 600ms)
perc  = Drum(#perc, punch: 0.75)

// Synthesizer Modules & Waveforms
sub      = Synth(osc1: #sine, cutoff: 120hz)
acid     = PolySynth(voices: 1, waveform: #saw, cutoff: 1.4khz, res: 0.85)
poly     = PolySynth(voices: 6, waveform: #triangle, attack: 50ms, release: 500ms)
lead     = PolySynth(voices: 4, waveform: #pulse, attack: 20ms, release: 300ms)
fm_synth = Fm(algo: 1, index: 3.5)

// Filters, Distortion & Dynamic Hardware DSP
ladder = LadderFilter(cutoff: 1.2khz, res: 0.75, drive: 0.25)
zdf    = ZdfFilter(cutoff: 2khz, res: 0.5)
dist   = Distortion(#overdrive, drive: 0.35)
comp   = Compressor(thresh: -14db, ratio: 4.0, attack: 5ms, release: 120ms)

// Spatial, Modulation & Time-based Effects
delay     = Delay(time: 375ms, feedback: 0.45, mix: 0.25)
ping_pong = PingPongDelay(time: 250ms, feedback: 0.5, mix: 0.3)
reverb    = Reverb(room: 0.8, damp: 0.3, mix: 0.3)
chorus    = Chorus(rate: 0.8hz, depth: 0.6, mix: 0.4)
lfo       = Lfo(rate: 2hz, depth: 0.7, shape: #sine)

// Signal Graph Connections
kick -> out
snare -> out
hat_c -> out
hat_o -> out
clap -> out
ride -> out
perc -> out

sub -> comp -> out
acid -> ladder -> dist -> out
poly -> chorus -> reverb -> out
lead -> delay -> ping_pong -> reverb -> out
fm_synth -> zdf -> out
lfo -> ladder.cutoff

#main 2bars {
    kick [X:4 _:4 _:4 _:4] * 2
    acid [D2:4 F2:4 G2:4 A2:4] * 2
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");
    assert!(graph.nodes.contains_key("kick"));
    assert!(graph.nodes.contains_key("acid"));
    assert!(graph.nodes.contains_key("fm_synth"));
    assert!(graph.nodes.contains_key("ladder"));
    assert!(graph.nodes.contains_key("reverb"));
}

#[test]
fn test_feature_acceptance_pattern_expressiveness_and_sequencing_notations() {
    let script = r"
bpm: 124
root: D1

kick  = Drum(#kick, punch: 0.9)
hat   = Drum(#hat_closed, brightness: 8khz)
synth = PolySynth(waveform: #saw, cutoff: 3khz)
pad   = PolySynth(waveform: #triangle, attack: 200ms, release: 800ms)

kick -> out
hat -> out
synth -> out
pad -> out

#sequencer_features 4bars {
    // 1. Multi-velocity drum hits
    kick [X:2 x@0.15:2 x@0.7:2 x@0.2:2  x@0.9:2 x@0.1:2 x@0.6:2 x@0.25:2]

    // 2. Sub-group subdivisions and ghost notes
    hat [x _ x _  [x x] x x x  x o _ _  x _ x o].vel(0.75)

    // 3. Per-step @velocity locks
    synth [D3@0.9:4 F3@0.4:4 A3@0.75:4 C4@0.5:4]

    // 4. Melodic pattern transforms: humanize, swing, velocity scaling
    synth ([D4 F4 G4 A4  C5 A4 G4 F4]/8 * 4).humanize(timing: 6ms, vel: 0.08).swing(0.08).vel(0.8)

    // 5. Chords with explicit bar durations
    pad [Dm7:1bar | Bbmaj7:1bar | Gm7:1bar | C7:1bar].vel(0.5)
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");
    assert!(
        !graph.events.is_empty(),
        "Scheduled events must be non-empty"
    );
}

#[test]
fn test_feature_acceptance_parameter_automations_and_curves() {
    let script = r"
bpm: 120
osc    = PolySynth(waveform: #saw, cutoff: 500hz)
filter = LadderFilter(cutoff: 200hz, res: 0.7)
delay  = Delay(time: 250ms, feedback: 0.3, mix: 0.2)

osc -> filter -> delay -> out

#automations 8bars {
    osc [A3:8bars]

    // Continuous parameter automation curves
    filter.cutoff 200hz -> 8khz over 4bars #exp
    filter.res 0.2 -> 0.85 over 4bars #lin
    delay.mix 0.1 -> 0.6 over 8bars
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");
    assert_ne!(graph.events.len(), 0);
}

#[test]
fn test_feature_acceptance_structural_sections_and_nested_timing() {
    let script = r"
bpm: 124
root: D1

kick = Drum(#kick)
hat  = Drum(#hat_closed)
lead = PolySynth(waveform: #pulse)

kick -> out
hat -> out
lead -> out

#intro 4bars {
    lead [D4:4 F4:4 A4:4 C5:4] * 4

    // Nested timed entry
    at(2bars, dur: 2bars) {
        hat [X:2 x@0.5:2 x@0.8:2 x@0.4:2]
    }
}

#main_drop 4bars {
    kick [X:2 _:2 X:2 _:2]
    hat  [x@0.8:2 x@0.3:2 x@0.9:2 x@0.4:2]
    lead ([D5 C5 A4 G4  F4 G4 A4 D5]/8 * 4)
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    // Verify offline audio render
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(4.0);
    assert_eq!(left.len(), right.len());
    assert_ne!(left.len(), 0);
    assert!(left.iter().all(|&s| !s.is_nan() && !s.is_infinite()));
}
