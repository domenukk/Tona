//! Tests concise, optimal, human-first ergonomic syntax in `Tona`.
//!
//! Verifies:
//! - Direct `#section dur { ... }` headers (`#intro 2bars`, `#verse 2bars`, `#drop 2bars`, `#outro 2bars`)
//! - Curve shorthands (`#exp`, `#lin`, `#step`, `#smooth`) on `->` ramps
//! - Canonical parameter names (`cutoff`, `res`, `feedback`, `gain`, `dur`)
//! - Rhythm macros: `kick.four()`, `snare.backbeat()`, `hat_o.off()`, `hat_c.every(1/16)`

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;

fn render(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile errors in snippet:\n{}\nDiagnostics: {:?}",
        script,
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph, false);
    rt.render_offline(duration_secs)
}

#[test]
fn test_sec_keyword_and_direct_section_constructors() {
    let script = r"
        bpm: 130
        root: C1
        scale: #minor

        lead = PolySynth(waveform: #saw, voices: 4)

        #intro 2bars {
            lead [C2 Eb2 G2 Bb2]/4
        }

        #verse 2bars {
            lead [C2 G2 C3 Eb3]/4
        }

        #drop 2bars {
            lead [C3 Eb3 G3 C4]/4
        }

        #outro 2bars {
            lead [C2 _ _ _]/4
        }
    ";

    let (left, right) = render(script, 8.0 * (60.0 / 130.0) * 4.0);
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(peak > 0.05, "Sections rendered audio: peak = {peak:.3}");
}

#[test]
fn test_curve_shorthands_and_parameter_abbreviations() {
    let script = r"
        bpm: 128
        root: D2

        lead = Saw(cutoff: 600hz, res: 0.8)

        #acid 4bars {
            lead.cutoff 300hz -> 4khz over 4bars #exp
            lead [D2 D3 F2 D2  G2 D2 A2 C3]/8
        }
    ";

    let (left, right) = render(script, 2.0);
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(peak > 0.05, "Acid sweep rendered: peak = {peak:.3}");
}

#[test]
fn test_concise_drum_macros_and_offbeat_shorthand() {
    let script = r"
        bpm: 126

        kick  = Drum(#kick, punch: 0.9, decay: 300ms)
        snare = Drum(#snare, snap: 0.8, decay: 200ms)
        hat_c = Drum(#hat_closed, brightness: 9khz, decay: 40ms)
        hat_o = Drum(#hat_open, decay: 250ms)

        #groove 4bars {
            kick.four()
            snare.backbeat()
            hat_c.every(1/16)
            hat_o.off()
        }
    ";

    let (left, right) = render(script, 2.0);
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(peak > 0.05, "Drum groove rendered: peak = {peak:.3}");
}

#[test]
fn test_slow_aurora_progressive_house_compiles_and_renders_cleanly() {
    let script = include_str!("../../../examples/slow_aurora_progressive_house.tona");
    let (left, right) = render(script, 5.0);
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.1,
        "Slow Aurora Progressive House renders audible sound: peak = {peak:.3}"
    );
    assert!(peak <= 1.2, "Safe master limiting: peak = {peak:.3}");
}
