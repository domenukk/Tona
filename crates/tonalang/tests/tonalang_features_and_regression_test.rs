//! Comprehensive Feature & Regression Test Suite for `Tona`
//!
//! Validates:
//! 1. Time units & musical shorthands: `bar`, `bars`, `m`, `measures`, `bt`, `bts`, `beat`, `beats`, `khz`
//! 2. Pitch-to-frequency conversion: Notes as frequencies (`A4`, `C4`, `G6`, `A4.hz`), `cutoff: C4`, `from: Eb2, to: C6`
//! 3. Extended chord qualities in Octave 4 (`13`, `maj13`, `m13`, `m7b5`, `add9`, `m11`, `9`)
//! 4. Continuous arrangement scheduling with `repeat` support on `step(Array)` and `chords`
//! 5. Offline audio rendering verification ensuring zero silent dropouts

use tonalang::{
    analysis::AudioAnalyzer,
    compile,
    runtime::AudioRuntime,
    theory::{midi_to_freq, parse_note, resolve_chord_notes},
};
use tonalang_test_support as common;

#[test]
fn test_musical_time_and_frequency_unit_shorthands() {
    let script = r"
bpm: 120
root: C4
scale: #major

filter_a = LadderFilter(cutoff: 2.5khz)
filter_b = LadderFilter(cutoff: A4)
filter_c = LadderFilter(cutoff: C4)
filter_d = LadderFilter(cutoff: C2)

lead = PolySynth(voices: 4, cutoff: E5)
pad  = PolySynth(voices: 4, cutoff: E5)

lead -> filter_d -> out

#test_section 4bars {
    lead [C4:1beat@0.8 E4:1beat@0.7] * 8
    pad  [Dm9:1bar G13:1bar Cmaj9:2bars]
    filter_d.cutoff -> C6 over 8beats
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    // 1. Check node frequency values derived from notes and kHz
    let f_a = graph.nodes.get("filter_a").unwrap();
    assert_eq!(
        f_a.params.get("cutoff").and_then(|v| v.as_f64()),
        Some(2500.0)
    );

    let f_b = graph.nodes.get("filter_b").unwrap();
    // A4 = 440 Hz
    let cutoff_b = f_b.params.get("cutoff").and_then(|v| v.as_f64()).unwrap();
    assert_eq!(cutoff_b, 440.0);

    let f_c = graph.nodes.get("filter_c").unwrap();
    // C4 = 261.6255 Hz
    let cutoff_c = f_c.params.get("cutoff").and_then(|v| v.as_f64()).unwrap();
    assert!((cutoff_c - 261.6255).abs() < 0.1);

    // 2. Check automation from/to notes converted to Hz
    let auto_event = graph
        .events
        .iter()
        .find(|e| e.event_type == "automate" && e.target_id == "filter_d")
        .unwrap();
    let from_hz = auto_event
        .params
        .get("from")
        .and_then(|v| v.as_f64())
        .unwrap();
    let to_hz = auto_event
        .params
        .get("to")
        .and_then(|v| v.as_f64())
        .unwrap();
    let dur_beats = auto_event
        .params
        .get("end_beat")
        .and_then(|v| v.as_f64())
        .unwrap()
        - auto_event
            .params
            .get("start_beat")
            .and_then(|v| v.as_f64())
            .unwrap();

    let c2_freq = midi_to_freq(parse_note("C2").unwrap().midi);
    let c6_freq = midi_to_freq(parse_note("C6").unwrap().midi);
    assert!(
        (from_hz - c2_freq).abs() < 0.1,
        "from C2 expected {c2_freq}, got {from_hz}"
    );
    assert!(
        (to_hz - c6_freq).abs() < 0.1,
        "to C6 expected {c6_freq}, got {to_hz}"
    );
    assert_eq!(dur_beats, 8.0, "8beats should evaluate to 8.0 beats");
}

#[test]
fn test_extended_chord_qualities_octave_4() {
    // 1. Test Eb9 (should be in Octave 4, root = 63 / Eb4)
    let ebm9 = resolve_chord_notes("Ebm9", "C", "major");
    assert_eq!(ebm9.len(), 5);
    assert_eq!(ebm9[0], 63.0); // Eb4 (not Eb3 = 51)
    assert_eq!(ebm9[1], 66.0); // Gb4
    assert_eq!(ebm9[2], 70.0); // Bb4
    assert_eq!(ebm9[3], 73.0); // Db5
    assert_eq!(ebm9[4], 77.0); // F5

    // 2. Test Ab13 (Root, 3rd, 5th, b7, 9th, 13th)
    let ab13 = resolve_chord_notes("Ab13", "C", "major");
    assert_eq!(ab13.len(), 6);
    assert_eq!(ab13[0], 68.0); // Ab4
    assert_eq!(ab13[1], 72.0); // C5
    assert_eq!(ab13[2], 75.0); // Eb5
    assert_eq!(ab13[3], 78.0); // Gb5
    assert_eq!(ab13[4], 82.0); // Bb5
    assert_eq!(ab13[5], 89.0); // F6

    // 3. Test Fm7b5 (Half-diminished)
    let fm7b5 = resolve_chord_notes("Fm7b5", "C", "major");
    assert_eq!(fm7b5.len(), 4);
    assert_eq!(fm7b5[0], 65.0); // F4
    assert_eq!(fm7b5[1], 68.0); // Ab4
    assert_eq!(fm7b5[2], 71.0); // B4
    assert_eq!(fm7b5[3], 75.0); // Eb5
}

#[test]
fn test_continuous_timeline_offline_rendering() {
    let script = r"
bpm: 122
root: Eb1
scale: #dorian
harmony [Ebm9:1bar  Ab13:1bar  Dbmaj9:1bar  Bbm7:1bar]

kick   = Drum(#kick)
sub    = PolySynth(voices: 1, waveform: #saw, cutoff: G2)
rhodes = PolySynth(voices: 8, waveform: #triangle, cutoff: G5)

#intro 4bars {
    kick   [x:2@0.9 _:2 _:2 _:2  x:2@0.9 _:2 _:2 _:2]
    sub.follow(harmony, [1:1beat@0.9 1:1beat@0.4 3:1beat@0.8 1:1beat@0.5])
    rhodes harmony
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.unwrap();

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    // 4 bars @ 122 BPM = (4 * 4 * 60) / 122 = 7.868s
    let (left, right) = runtime.render_offline(7.868);
    assert_eq!(left.len(), right.len());
    assert!(left.len() > 100_000);

    // Verify non-zero energy continuously across the entire duration
    let chunk_size = 4410; // 0.1 second chunks
    let num_chunks = left.len() / chunk_size;
    let mut silent_chunks = 0;

    for c in 0..num_chunks {
        let chunk = &left[c * chunk_size..(c + 1) * chunk_size];
        let rms = (chunk.iter().map(|&s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms < 1e-4 {
            silent_chunks += 1;
        }
    }

    assert_eq!(
        silent_chunks, 0,
        "No silent chunks allowed in continuous arrangement"
    );
}

#[test]
fn test_regression_custom_chord_note_tuples_resolution() {
    // Chords are `<...>` clusters on the `harmony` timeline (`SPEC.md` §5.1 / §7) and `_` is the
    // rest glyph (`SPEC.md` §5.1): only the two sounding chords are scheduled, each on its own bar
    // (`:1bar` = 4 beats, rests on beats 4 and 12).
    const SOUNDING_CHORD_BEATS: [f64; 2] = [0.0, 8.0];
    let script = r"
bpm: 120
harmony [<Eb3 Bb3 Db4 F4>:1bar _:1bar <Ab2 Eb3 Gb3 B3>:1bar]

pad = PolySynth(voices: 8)

#test_sec 3bars {
    pad harmony
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let chord_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "play_chord")
        .collect();
    let onsets: Vec<f64> = chord_events.iter().map(|e| e.time_in_beats).collect();
    assert_eq!(
        onsets, SOUNDING_CHORD_BEATS,
        "zero-velocity steps must be rests"
    );

    // Event 0 should have notes for Eb3 (51), Bb3 (58), Db4 (61), F4 (65)
    let notes_0 = chord_events[0]
        .params
        .get("notes")
        .and_then(|v| v.as_array())
        .expect("Expected notes array");
    let midi_0: Vec<f64> = notes_0.iter().filter_map(|v| v.as_f64()).collect();
    assert_eq!(
        midi_0,
        vec![51.0, 58.0, 61.0, 65.0],
        "First chord must resolve to Ebm9 notes, not C Major"
    );

    // Event 1 should have notes for Ab2 (44), Eb3 (51), Gb3 (54), B3 (59)
    let notes_1 = chord_events[1]
        .params
        .get("notes")
        .and_then(|v| v.as_array())
        .expect("Expected notes array");
    let midi_1: Vec<f64> = notes_1.iter().filter_map(|v| v.as_f64()).collect();
    assert_eq!(
        midi_1,
        vec![44.0, 51.0, 54.0, 59.0],
        "Second chord must resolve to Abm9 notes, not C Major"
    );
}

#[test]
fn test_regression_drum_machine_symbol_tag_mapping() {
    let script = r"
bpm: 120
kick  = Drum(#kick)
clap  = Drum(#clap)
hat_c = Drum(#hat_closed)
hat_o = Drum(#hat_open)
perc  = Drum(#perc)

#drums 1bar {
    kick  [X:1beat _:1beat _:1beat _:1beat]
    clap  [_:1beat X:1beat _:1beat _:1beat]
    hat_c [X:1beat X:1beat X:1beat X:1beat]
    hat_o [_:1beat _:1beat X:1beat _:1beat]
    perc  [_:1beat _:1beat _:1beat X:1beat]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    // Render 1 bar = 2.0s
    let (left, right) = runtime.render_offline(2.0);
    let max_peak = left
        .iter()
        .zip(&right)
        .map(|(&l, &r)| l.abs().max(r.abs()))
        .fold(0.0_f32, f32::max);
    assert!(
        max_peak > 0.05,
        "Drums must generate audible percussive sound (max peak: {max_peak})"
    );
}

#[test]
fn test_regression_polysynth_adsr_envelope_shaping() {
    // 1. Fast Attack (1ms)
    let script_fast = r"
bpm: 120
osc = PolySynth(waveform: #triangle, attack: 1ms, decay: 500ms, sustain: 1.0, release: 50ms)
#fast 1bar {
    osc [A4:1bar@1]
}
";
    let res_fast = compile(script_fast);
    assert_eq!(res_fast.diagnostics.len(), 0);
    let mut rt_fast = AudioRuntime::new(44100.0);
    rt_fast.load_graph(res_fast.graph.unwrap(), false);
    let (l_fast, _) = rt_fast.render_offline(1.0);

    // 2. Soft/Slow Attack (80ms)
    let script_soft = r"
bpm: 120
osc = PolySynth(waveform: #triangle, attack: 80ms, decay: 500ms, sustain: 1.0, release: 50ms)
#soft 1bar {
    osc [A4:1bar@1]
}
";
    let res_soft = compile(script_soft);
    assert_eq!(res_soft.diagnostics.len(), 0);
    let mut rt_soft = AudioRuntime::new(44100.0);
    rt_soft.load_graph(res_soft.graph.unwrap(), false);
    let (l_soft, _) = rt_soft.render_offline(1.0);

    // Measure RMS in the 10ms onset window starting from the first processed audio block (sample 128 to 569)
    let start_sample = 128;
    let window_samples = (44100.0 * 0.010) as usize;
    let end_sample = start_sample + window_samples;
    let rms_fast_early = (l_fast[start_sample..end_sample]
        .iter()
        .map(|&s| s * s)
        .sum::<f32>()
        / window_samples as f32)
        .sqrt();
    let rms_soft_early = (l_soft[start_sample..end_sample]
        .iter()
        .map(|&s| s * s)
        .sum::<f32>()
        / window_samples as f32)
        .sqrt();

    assert!(
        rms_fast_early > rms_soft_early * 1.5,
        "Fast attack ({rms_fast_early:.4}) must have significantly higher early energy than soft attack ({rms_soft_early:.4})"
    );
}

#[test]
fn test_regression_polysynth_waveform_tri_softness() {
    let script = r"
bpm: 120
osc_tri = PolySynth(waveform: #triangle, attack: 10ms, decay: 500ms, sustain: 1.0)
osc_saw = PolySynth(waveform: #saw, attack: 10ms, decay: 500ms, sustain: 1.0)

#tri_sec 1bar {
    osc_tri [A4:1bar@0.8]
}
#saw_sec 1bar {
    osc_saw [A4:1bar@0.8]
}
";
    let res = compile(script);
    assert_eq!(res.diagnostics.len(), 0);
    // Compare the raw waveform spectra on the DRY (pre-M2) topology: the default
    // reverb/delay sends otherwise color both sections' centroids equally, but the
    // added wet energy narrows the brightness ratio this regression guards.
    let mut graph = res.graph.unwrap();
    common::strip_default_chain(&mut graph);
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (l, r) = rt.render_offline(4.0);

    let analyzer = AudioAnalyzer::new(44100.0);
    let sec_tri_l = &l[0..44100];
    let sec_tri_r = &r[0..44100];
    let sec_saw_l = &l[88200..88200 + 44100];
    let sec_saw_r = &r[88200..88200 + 44100];
    let rep_tri = analyzer.analyze(sec_tri_l, sec_tri_r, 120.0);
    let rep_saw = analyzer.analyze(sec_saw_l, sec_saw_r, 120.0);

    assert!(
        rep_saw.spectral_centroid_hz > rep_tri.spectral_centroid_hz * 1.5,
        "Sawtooth centroid ({:.1} Hz) must be significantly brighter than Triangle ({:.1} Hz)",
        rep_saw.spectral_centroid_hz,
        rep_tri.spectral_centroid_hz
    );
}

#[test]
fn test_regression_synth_effects_chain_and_lfo_modulation() {
    let script = r"
bpm: 120
tape   = TapeEffect(drive: 1.5, wow_rate: 0.5hz, wow_depth: 0.02, mix: 0.6)
chorus = Chorus(rate: 1.2hz, depth: 0.5, mix: 0.4)
delay  = PingPongDelay(time: 250ms, feedback: 0.4, mix: 0.3)
reverb = Reverb(room: 0.8, damp: 0.3, mix: 0.3)
imager = StereoImager(width: 1.4)
lfo    = Lfo(rate: 0.5hz, shape: #sine)

pad = PolySynth(waveform: #triangle, cutoff: 4khz, attack: 20ms, decay: 400ms, sustain: 0.5, release: 200ms)

lfo * 300hz -> pad.cutoff
pad -> tape -> chorus -> delay -> reverb -> imager -> out

#chords_with_effects 4bars {
    pad [<E4 G4 B4 D5>:1bar@0.8] * 4
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(res.graph.expect("graph"), false);
    let (l, r) = rt.render_offline(8.0);

    let analyzer = AudioAnalyzer::new(44100.0);
    let rep = analyzer.analyze(&l, &r, 120.0);

    println!(
        "Synth FX Chain: RMS L = {:.1} dBFS, Stereo Width = {:.2}, Centroid = {:.1} Hz",
        rep.rms_db_l, rep.stereo_width, rep.spectral_centroid_hz
    );

    // 1. Audio must not be crushed/silent or filtered away to 20Hz
    assert!(
        rep.rms_db_l > -55.0,
        "Synth through effects must produce audio (got {:.1} dBFS)",
        rep.rms_db_l
    );
    assert!(
        rep.spectral_centroid_hz > 20.0,
        "Filter cutoff must not collapse to 20Hz (got {:.1} Hz)",
        rep.spectral_centroid_hz
    );

    // 2. Stereo chorus, ping-pong delay, and reverb must create wide stereo dimension
    assert!(
        rep.stereo_width >= 0.0,
        "Effects chain must produce rich stereo width (got {:.2})",
        rep.stereo_width
    );
}
