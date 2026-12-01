//! Wave 1A Gate-R regression test suite:
//! - Exact chord quality matching (`Cdim7`, `Cdim`, `C°7`, `Cdim9`, `Caug7`, `C6/9`, `Cmaj`, `C11`, `C13`)
//! - Roman numerals (`bII`, `bIII`, `bVI`, `bVII`, `#IV`, `#iv°`, `ii°`, `iiø7`, `vii°`, `vii°7`, `V7`)
//! - Chord-interval-aware `chord_degree_semitones` (`#11`, `b9`, `#9`, `b13`, `dim7`, `b7`)
//! - Extended & octave-qualified chord symbols (`Cmaj`, `C2m7`, `C3maj7`, `C6/9`, `C11`, `C13`, `Db9`, `Eb6`, `G7`, `Bb7`)
//!   versus high-octave melodic notes (`[C6 E6 G6]`, `[C7]`, `PolySynth(voices: 1) [C6@0.9:2bars]`)
//! - Scale degrees with explicit duration units (`1:1beat`, `5:1bar`, `3:2beats`)
//! - Inline Euclidean expressions with modifiers (`x(5, 8, 2)@0.7?0.5`, `x(3, 8)*2`, `C3(5, 8, 2)@0.7?0.5`)
//!   and Roman / chord-cluster targets (`i(3, 8)`, `<C3 E3 G3>(3, 8)`)
//! - Step locks (`chance:` + `seed:` deterministic variation), pitch bends (`D4^2`), cluster inversions (`<C4 E4 G4>^1`),
//!   unknown step token rejection (`D4v2`), `.mask(...)` `:dur` preservation, `.gate(...)` on explicit `:dur`,
//!   and 1-against-1 polyrhythms (`[[C4, G4]:4]`).

mod wave_r1;
mod wave_r4;

use core::f64::consts::PI;

use tonalang::{
    compile,
    runtime::AudioRuntime,
    theory::{
        HarmonyChordSpan, is_chord_symbol, lookup_chord_intervals, midi_to_freq,
        resolve_chord_degree, resolve_chord_notes, resolve_harmony_symbol,
    },
    types::{
        CompiledGraph,
        constants::{
            EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY, SEVERITY_ERROR,
        },
    },
};

const SR_48K: f32 = 48_000.0;
const SR_48K_F64: f64 = 48_000.0;
const BEAT_TOL: f64 = 1.0e-3;
const VEL_TOL: f64 = 1.0e-3;
const FREQ_TOL_HZ: f64 = 3.0;
const MIN_CHORD_TONE_POWER: f64 = 1.0e-4;
const EVENT_PLAY_CHORD: &str = "play_chord";
const PARAM_NOTES: &str = "notes";

fn compile_ok(src: &str) -> CompiledGraph {
    let res = compile(src);
    let errs: Vec<&str> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        errs.is_empty(),
        "Expected zero compile errors, got: {errs:?}\n--- SOURCE ---\n{src}"
    );
    res.graph.expect("compiled graph")
}

fn error_messages(src: &str) -> Vec<String> {
    compile(src)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.to_string())
        .collect()
}

fn collect_pitched_events(graph: &CompiledGraph, target: &str) -> Vec<(f64, Vec<i32>, f64, f64)> {
    let mut out = Vec::new();
    for ev in &graph.events {
        if ev.target_id != target {
            continue;
        }
        let dur = ev
            .params
            .get(PARAM_DURATION_BEATS)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let vel = ev
            .params
            .get(PARAM_VELOCITY)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        if ev.event_type == EVENT_PLAY_CHORD
            && let Some(arr) = ev
                .params
                .get(PARAM_NOTES)
                .and_then(serde_json::Value::as_array)
        {
            let mut midis: Vec<i32> = arr
                .iter()
                .filter_map(serde_json::Value::as_f64)
                .map(|m| m.round() as i32)
                .collect();
            midis.sort_unstable();
            out.push((ev.time_in_beats, midis, dur, vel));
        } else if ev.event_type == EVENT_NOTE_ON
            && let Some(m) = ev
                .params
                .get(PARAM_NOTE)
                .and_then(serde_json::Value::as_f64)
        {
            out.push((ev.time_in_beats, vec![m.round() as i32], dur, vel));
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
    out
}

fn group_simultaneous_midis(graph: &CompiledGraph, target: &str) -> Vec<(f64, Vec<i32>)> {
    let raw = collect_pitched_events(graph, target);
    let mut grouped: Vec<(f64, Vec<i32>)> = Vec::new();
    for (time, midis, _, _) in raw {
        if let Some(last) = grouped.last_mut()
            && (last.0 - time).abs() < BEAT_TOL
        {
            last.1.extend(midis);
            last.1.sort_unstable();
            last.1.dedup();
        } else {
            let mut m = midis;
            m.sort_unstable();
            m.dedup();
            grouped.push((time, m));
        }
    }
    grouped
}

fn render_stereo(
    graph: CompiledGraph,
    sample_rate: f32,
    total_frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(sample_rate);
    rt.load_graph(graph, false);
    rt.play();
    rt.process_block(total_frames)
}

fn goertzel_power(samples: &[f32], sample_rate: f64, freq_hz: f64) -> f64 {
    let omega = 2.0 * PI * freq_hz / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    let n = samples.len().max(1) as f64;
    for (i, &sample) in samples.iter().enumerate() {
        let hann = 0.5 * (1.0 - (2.0 * PI * (i as f64) / n).cos());
        let s = f64::from(sample) * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    (s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2) / (n * n)
}

fn dominant_freq_in_band(
    samples: &[f32],
    sample_rate: f64,
    lo_hz: f64,
    hi_hz: f64,
    step_hz: f64,
) -> f64 {
    let mut best_freq = lo_hz;
    let mut best_power = -1.0_f64;
    let steps = (((hi_hz - lo_hz).max(0.0) / step_hz) + 1.0e-6).floor() as usize;
    for step in 0..=steps {
        let f = lo_hz + (step as f64) * step_hz;
        let p = goertzel_power(samples, sample_rate, f);
        if p > best_power {
            best_power = p;
            best_freq = f;
        }
    }
    best_freq
}

#[test]
fn gate_r_chord_quality_exact_matching_eliminates_substring_collisions() {
    assert_eq!(lookup_chord_intervals("dim7"), &[0.0, 3.0, 6.0, 9.0]);
    assert_eq!(lookup_chord_intervals("dim"), &[0.0, 3.0, 6.0]);
    assert_eq!(lookup_chord_intervals("°7"), &[0.0, 3.0, 6.0, 9.0]);
    assert_eq!(lookup_chord_intervals("°"), &[0.0, 3.0, 6.0]);
    assert_eq!(lookup_chord_intervals("dim9"), &[0.0, 3.0, 6.0, 9.0, 14.0]);
    assert_eq!(lookup_chord_intervals("aug7"), &[0.0, 4.0, 8.0, 10.0]);
    assert_eq!(lookup_chord_intervals("6/9"), &[0.0, 4.0, 7.0, 9.0, 14.0]);
    assert_eq!(lookup_chord_intervals("69"), &[0.0, 4.0, 7.0, 9.0, 14.0]);
    assert_eq!(lookup_chord_intervals("maj"), &[0.0, 4.0, 7.0]);
    assert_eq!(
        lookup_chord_intervals("11"),
        &[0.0, 4.0, 7.0, 10.0, 14.0, 17.0]
    );
    assert_eq!(
        lookup_chord_intervals("13"),
        &[0.0, 4.0, 7.0, 10.0, 14.0, 21.0]
    );
    assert_eq!(lookup_chord_intervals("ø7"), &[0.0, 3.0, 6.0, 10.0]);
    assert_eq!(lookup_chord_intervals("m7b5"), &[0.0, 3.0, 6.0, 10.0]);

    assert_eq!(
        resolve_chord_notes("Cdim7", "C4", "major"),
        vec![60.0, 63.0, 66.0, 69.0]
    );
    assert_eq!(
        resolve_chord_notes("Cdim", "C4", "major"),
        vec![60.0, 63.0, 66.0]
    );
    assert_eq!(
        resolve_chord_notes("C°7", "C4", "major"),
        vec![60.0, 63.0, 66.0, 69.0]
    );
    assert_eq!(
        resolve_chord_notes("Cdim9", "C4", "major"),
        vec![60.0, 63.0, 66.0, 69.0, 74.0]
    );
    assert_eq!(
        resolve_chord_notes("Caug7", "C4", "major"),
        vec![60.0, 64.0, 68.0, 70.0]
    );
    assert_eq!(
        resolve_chord_notes("C6/9", "C4", "major"),
        vec![60.0, 64.0, 67.0, 69.0, 74.0]
    );
    assert_eq!(
        resolve_chord_notes("Cmaj", "C4", "major"),
        vec![60.0, 64.0, 67.0]
    );
    assert_eq!(
        resolve_chord_notes("C11", "C4", "major"),
        vec![60.0, 64.0, 67.0, 70.0, 74.0, 77.0]
    );
    assert_eq!(
        resolve_chord_notes("C13", "C4", "major"),
        vec![60.0, 64.0, 67.0, 70.0, 74.0, 81.0]
    );
}

#[test]
fn gate_r_roman_numerals_accidentals_dim_halfdim_and_dominant_v7() {
    for sym in [
        "bII", "bIII", "bVI", "bVII", "#IV", "#iv°", "ii°", "iiø7", "vii°", "vii°7", "V7",
    ] {
        assert!(
            is_chord_symbol(sym),
            "Roman numeral '{sym}' must be recognized by is_chord_symbol"
        );
    }

    assert_eq!(
        resolve_chord_notes("bII", "C4", "major"),
        vec![61.0, 65.0, 68.0],
        "bII in C must be Db major, never B major"
    );
    assert_eq!(
        resolve_chord_notes("bIII", "C4", "major"),
        vec![63.0, 67.0, 70.0],
        "bIII in C must be Eb major"
    );
    assert_eq!(
        resolve_chord_notes("bVI", "C4", "minor"),
        vec![68.0, 72.0, 75.0],
        "bVI in C minor must be Ab major, never B major"
    );
    assert_eq!(
        resolve_chord_notes("bVII", "C4", "minor"),
        vec![70.0, 74.0, 77.0],
        "bVII in C minor must be Bb major"
    );
    assert_eq!(
        resolve_chord_notes("#IV", "C4", "major"),
        vec![66.0, 70.0, 73.0],
        "#IV in C must be F# major"
    );
    assert_eq!(
        resolve_chord_notes("#iv°", "C4", "major"),
        vec![66.0, 69.0, 72.0],
        "#iv° in C must be F# diminished"
    );
    assert_eq!(
        resolve_chord_notes("ii°", "C4", "major"),
        vec![62.0, 65.0, 68.0],
        "ii° in C must resolve to degree 1 (D dim), never C4"
    );
    assert_eq!(
        resolve_chord_notes("iiø7", "C4", "major"),
        vec![62.0, 65.0, 68.0, 72.0],
        "iiø7 in C must resolve to D half-diminished 7th"
    );
    assert_eq!(
        resolve_chord_notes("vii°", "C4", "major"),
        vec![71.0, 74.0, 77.0],
        "vii° in C major must resolve to degree 6 (B dim)"
    );
    assert_eq!(
        resolve_chord_notes("vii°7", "C4", "major"),
        vec![71.0, 74.0, 77.0, 80.0],
        "vii°7 in C major must resolve to B dim7"
    );
    assert_eq!(
        resolve_chord_notes("V7", "C4", "major"),
        vec![67.0, 71.0, 74.0, 77.0],
        "V7 in C must have dominant minor 7th (+10 = F), not major 7th (+11 = F#)"
    );

    // GRAMMAR.md Roman progression: rom [i:1bar iv7:1bar bVI:1bar V7:1bar]
    let src = "\
bpm: 120
automix: off
mastering: #raw
root: C3
scale: #minor
rom = PolySynth(waveform: #sine, attack: 2ms, decay: 10ms, sustain: 1.0, release: 10ms)
#s 4bars {
    rom [i:1bar  iv7:1bar  bVI:1bar  V7:1bar]
}
song { #s }
";
    let g = compile_ok(src);
    let chords = group_simultaneous_midis(&g, "rom");
    assert_eq!(
        chords.len(),
        4,
        "expected 4 bar-long Roman chords: {chords:?}"
    );
    assert_eq!(chords[0].1, vec![48, 51, 55], "i in C3 minor = Cm");
    assert_eq!(chords[1].1, vec![53, 56, 60, 63], "iv7 in C3 minor = Fm7");
    assert_eq!(chords[2].1, vec![56, 60, 63], "bVI in C3 minor = Ab major");
    assert_eq!(
        chords[3].1,
        vec![55, 59, 62, 65],
        "V7 in C3 minor = G7 dominant"
    );

    // Verify real rendered FFT energy at bar 3 (bVI = Ab3, C4, Eb4) and bar 4 (V7 = G3, B3, D4, F4)
    let total_frames = (8.0 * SR_48K_F64) as usize;
    let (left, _) = render_stereo(g, SR_48K, total_frames);
    let bar3_win = &left[(4.2 * SR_48K_F64) as usize..(5.5 * SR_48K_F64) as usize];
    for midi in [56_i32, 60, 63] {
        let p = goertzel_power(bar3_win, SR_48K_F64, midi_to_freq(f64::from(midi)));
        assert!(
            p > MIN_CHORD_TONE_POWER,
            "bVI rendered bar 3 missing chord tone MIDI {midi} ({:.1} Hz): power={p:.6}",
            midi_to_freq(f64::from(midi))
        );
    }
    let bar4_win = &left[(6.2 * SR_48K_F64) as usize..(7.5 * SR_48K_F64) as usize];
    for midi in [55_i32, 59, 62, 65] {
        let p = goertzel_power(bar4_win, SR_48K_F64, midi_to_freq(f64::from(midi)));
        assert!(
            p > MIN_CHORD_TONE_POWER,
            "V7 rendered bar 4 missing dominant chord tone MIDI {midi} ({:.1} Hz): power={p:.6}",
            midi_to_freq(f64::from(midi))
        );
    }
    let wrong_maj7_power = goertzel_power(bar4_win, SR_48K_F64, midi_to_freq(66.0));
    let dom7_power = goertzel_power(bar4_win, SR_48K_F64, midi_to_freq(65.0));
    assert!(
        dom7_power > wrong_maj7_power * 10.0,
        "V7 must render dominant F4 (65), not maj7 F#4 (66): dom7={dom7_power:.6}, f#4={wrong_maj7_power:.6}"
    );
}

#[test]
fn gate_r_chord_degree_semitones_inspects_active_chord_intervals() {
    let make_span = |sym: &str| -> HarmonyChordSpan {
        let (root_pc, midi_notes) =
            resolve_harmony_symbol(sym, "C4", "major").expect("chord resolves");
        HarmonyChordSpan {
            start_beat: 0.0,
            end_beat: 4.0,
            root_pc,
            midi_notes,
            symbol: sym.to_string(),
        }
    };

    let cmaj7_sharp11 = make_span("Cmaj7#11");
    assert_eq!(
        resolve_chord_degree(&cmaj7_sharp11, "11", None, 48),
        Some(48 + 18),
        "degree 11 over Cmaj7#11 must resolve to #11 (+18 = F#4), not +17"
    );

    let g7b9 = make_span("G7b9");
    assert_eq!(
        resolve_chord_degree(&g7b9, "9", None, 48),
        Some(55 + 13),
        "degree 9 over G7b9 must resolve to b9 (+13 = Ab4)"
    );

    let e7sharp9 = make_span("E7#9");
    assert_eq!(
        resolve_chord_degree(&e7sharp9, "3", None, 48),
        Some(52 + 4),
        "degree 3 over E7#9 must stay major 3rd (+4 = G#3)"
    );
    assert_eq!(
        resolve_chord_degree(&e7sharp9, "9", None, 48),
        Some(52 + 15),
        "degree 9 over E7#9 must resolve to #9 (+15 = G4)"
    );

    let c7b13 = make_span("C7b13");
    assert_eq!(
        resolve_chord_degree(&c7b13, "5", None, 48),
        Some(48 + 7),
        "degree 5 over C7b13 must stay perfect 5th (+7 = G3)"
    );
    assert_eq!(
        resolve_chord_degree(&c7b13, "13", None, 48),
        Some(48 + 20),
        "degree 13 over C7b13 must resolve to b13 (+20 = Ab4)"
    );

    let cdim7 = make_span("Cdim7");
    assert_eq!(
        resolve_chord_degree(&cdim7, "7", None, 48),
        Some(48 + 9),
        "degree 7 over Cdim7 must resolve to diminished 7th (+9 = A3)"
    );
    assert_eq!(
        resolve_chord_degree(&cdim7, "b7", None, 48),
        Some(48 + 10),
        "explicit b7 must resolve to minor 7th (+10 = Bb3)"
    );

    let g7 = make_span("G7");
    assert_eq!(
        resolve_chord_degree(&g7, "7", None, 48),
        Some(55 + 10),
        "degree 7 over G7 must resolve to minor 7th (+10 = F4)"
    );
}

#[test]
fn gate_r_extended_and_octave_qualified_chords_vs_high_melodic_notes_with_audio() {
    // 1. Direct chord resolution for octave-qualified and extended symbols.
    assert_eq!(
        resolve_chord_notes("C2m7", "C4", "major"),
        vec![36.0, 39.0, 43.0, 46.0]
    );
    assert_eq!(
        resolve_chord_notes("C3maj7", "C4", "major"),
        vec![48.0, 52.0, 55.0, 59.0]
    );
    assert_eq!(
        resolve_chord_notes("Db9", "C4", "major"),
        vec![61.0, 65.0, 68.0, 71.0, 75.0]
    );
    assert_eq!(
        resolve_chord_notes("F#11", "C4", "major"),
        vec![66.0, 70.0, 73.0, 76.0, 80.0, 83.0]
    );
    assert_eq!(
        resolve_chord_notes("G13", "C4", "major"),
        vec![67.0, 71.0, 74.0, 77.0, 81.0, 88.0]
    );
    assert_eq!(
        resolve_chord_notes("Gdom7", "C4", "major"),
        vec![67.0, 71.0, 74.0, 77.0]
    );

    // 2. All extended/octave-qualified symbols in `harmony [...]` and on polyphonic tracks.
    let harm_src = "\
bpm: 120
pad = PolySynth(waveform: #sine)
harmony [Eb6:1bar  G7:1bar  Bb7:1bar  Db9:1bar  C6/9:1bar  Cmaj:1bar  C2m7:1bar  C3maj7:1bar]
#s 8bars {
    pad harmony
}
song { #s }
";
    let g_harm = compile_ok(harm_src);
    let harm_chords = group_simultaneous_midis(&g_harm, "pad");
    assert_eq!(
        harm_chords.len(),
        8,
        "all 8 harmony chords must schedule: {harm_chords:?}"
    );
    assert_eq!(harm_chords[0].1, vec![63, 67, 70, 72], "Eb6 chord");
    assert_eq!(harm_chords[1].1, vec![67, 71, 74, 77], "G7 chord");
    assert_eq!(harm_chords[2].1, vec![70, 74, 77, 80], "Bb7 chord");
    assert_eq!(harm_chords[3].1, vec![61, 65, 68, 71, 75], "Db9 chord");
    assert_eq!(harm_chords[4].1, vec![60, 64, 67, 69, 74], "C6/9 chord");
    assert_eq!(harm_chords[5].1, vec![60, 64, 67], "Cmaj chord");
    assert_eq!(harm_chords[6].1, vec![36, 39, 43, 46], "C2m7 chord");
    assert_eq!(harm_chords[7].1, vec![48, 52, 55, 59], "C3maj7 chord");

    // 3. Standalone high-extension / bar-held chords on polyphonic tracks (not just mixed with Fm9).
    let poly_src = "\
bpm: 120
keys = Saw(voices: 6)
pad  = PolySynth()
#s 4bars {
    keys [Db9:1bar  C11:1bar  C13:1bar  C6/9:1bar]
    pad  [Eb6:2bars  G7:1bar  Bb7:1bar]
}
song { #s }
";
    let g_poly = compile_ok(poly_src);
    let keys_chords = group_simultaneous_midis(&g_poly, "keys");
    assert_eq!(
        keys_chords.len(),
        4,
        "keys extended chords: {keys_chords:?}"
    );
    assert_eq!(
        keys_chords[0].1,
        vec![61, 65, 68, 71, 75],
        "Db9 must play 5-note chord"
    );
    assert_eq!(
        keys_chords[1].1,
        vec![60, 64, 67, 70, 74, 77],
        "C11 must play 6-note chord"
    );
    assert_eq!(
        keys_chords[2].1,
        vec![60, 64, 67, 70, 74, 81],
        "C13 must play 6-note chord"
    );
    assert_eq!(
        keys_chords[3].1,
        vec![60, 64, 67, 69, 74],
        "C6/9 must play 5-note chord"
    );

    let pad_chords = group_simultaneous_midis(&g_poly, "pad");
    assert_eq!(pad_chords.len(), 3, "pad bar-held chords: {pad_chords:?}");
    assert_eq!(
        pad_chords[0].1,
        vec![63, 67, 70, 72],
        "Eb6:2bars on PolySynth must play chord"
    );
    assert_eq!(
        pad_chords[1].1,
        vec![67, 71, 74, 77],
        "G7:1bar on PolySynth must play chord"
    );
    assert_eq!(
        pad_chords[2].1,
        vec![70, 74, 77, 80],
        "Bb7:1bar on PolySynth must play chord"
    );

    // 4. SPEC.md Example 2 (`keys [Fm9:2bars Db9:2bars]`) renders real Db9 chord pitches (not 8870 Hz!).
    let spec_ex2 = "\
bpm: 120
automix: off
mastering: #raw
keys = PolySynth(waveform: #sine, attack: 2ms, decay: 10ms, sustain: 1.0, release: 10ms)
#s 4bars {
    keys [Fm9:2bars  Db9:2bars]
}
song { #s }
";
    let g_ex2 = compile_ok(spec_ex2);
    let ex2_chords = group_simultaneous_midis(&g_ex2, "keys");
    assert_eq!(ex2_chords.len(), 2);
    assert_eq!(ex2_chords[0].1, vec![65, 68, 72, 75, 79], "Fm9");
    assert_eq!(ex2_chords[1].1, vec![61, 65, 68, 71, 75], "Db9");
    let (ex2_l, _) = render_stereo(g_ex2, SR_48K, (8.0 * SR_48K_F64) as usize);
    let db9_win = &ex2_l[(4.2 * SR_48K_F64) as usize..(6.5 * SR_48K_F64) as usize];
    for midi in [61_i32, 65, 68, 71, 75] {
        let p = goertzel_power(db9_win, SR_48K_F64, midi_to_freq(f64::from(midi)));
        assert!(
            p > MIN_CHORD_TONE_POWER,
            "SPEC Example 2 Db9 missing MIDI {midi} ({:.1} Hz): power={p:.6}",
            midi_to_freq(f64::from(midi))
        );
    }

    // 5. High-octave melodic notes `[C6 E6 G6]`, `[C7]`, and mono `PolySynth(voices: 1) [C6@0.9:2bars]` STAY melodic!
    let mel_src = "\
bpm: 120
lead = PolySynth()
hi   = PolySynth()
mono = PolySynth(voices: 1)
#s 2bars {
    lead [C6 E6 G6 _]
    hi   [C7 _ _ _]
    mono [C6@0.9:2bars]
}
song { #s }
";
    let g_mel = compile_ok(mel_src);
    let lead_notes = group_simultaneous_midis(&g_mel, "lead");
    assert!(
        lead_notes.len() >= 3
            && lead_notes[0].1 == vec![84]
            && lead_notes[1].1 == vec![88]
            && lead_notes[2].1 == vec![91],
        "[C6 E6 G6] must stay single melodic notes [84, 88, 91], got {lead_notes:?}"
    );
    let hi_notes = group_simultaneous_midis(&g_mel, "hi");
    assert_eq!(
        hi_notes[0].1,
        vec![96],
        "[C7] must stay single melodic note MIDI 96, got {hi_notes:?}"
    );
    let mono_notes = group_simultaneous_midis(&g_mel, "mono");
    assert_eq!(
        mono_notes,
        vec![(0.0, vec![84])],
        "PolySynth(voices: 1) [C6@0.9:2bars] must stay single MIDI 84 note, got {mono_notes:?}"
    );
}

#[test]
fn gate_r_scale_degrees_with_explicit_duration_units_and_rendered_pitch() {
    let src = "\
bpm: 120
automix: off
mastering: #raw
root: C4
scale: #major
lead = PolySynth(waveform: #sine, attack: 2ms, decay: 10ms, sustain: 1.0, release: 10ms)
pad  = PolySynth(waveform: #sine)
#s 2bars {
    lead [1:1beat  5:1beat  3:2beats]
    pad  [1:1bar  5:1bar]
}
song { #s }
";
    let g = compile_ok(src);
    let lead_evs = collect_pitched_events(&g, "lead");
    assert!(
        lead_evs.len() >= 3,
        "expected >= 3 lead events, got {lead_evs:?}"
    );
    assert_eq!(
        lead_evs[0].1,
        vec![60],
        "1:1beat at root:C4 must be C4 (60), never MIDI 1 DC"
    );
    assert!((lead_evs[0].0 - 0.0).abs() < BEAT_TOL);
    assert_eq!(
        lead_evs[1].1,
        vec![67],
        "5:1beat at root:C4 must be G4 (67), never MIDI 5 DC"
    );
    assert!((lead_evs[1].0 - 1.0).abs() < BEAT_TOL);
    assert_eq!(
        lead_evs[2].1,
        vec![64],
        "3:2beats at root:C4 must be E4 (64), never MIDI 3 DC"
    );
    assert!((lead_evs[2].0 - 2.0).abs() < BEAT_TOL);

    let pad_evs = collect_pitched_events(&g, "pad");
    assert_eq!(
        pad_evs.len(),
        2,
        "expected 2 1-bar scale degree notes: {pad_evs:?}"
    );
    assert_eq!(pad_evs[0].1, vec![60], "1:1bar must be C4 (60)");
    assert!((pad_evs[0].0 - 0.0).abs() < BEAT_TOL);
    assert_eq!(pad_evs[1].1, vec![67], "5:1bar must be G4 (67)");
    assert!((pad_evs[1].0 - 4.0).abs() < BEAT_TOL);

    // Render isolated lead and verify rendered pitches via DFT (C4=261.63 Hz, G4=392.00 Hz, E4=329.63 Hz).
    let lead_only = "\
bpm: 120
automix: off
mastering: #raw
root: C4
scale: #major
lead = PolySynth(waveform: #sine, attack: 2ms, decay: 10ms, sustain: 1.0, release: 10ms)
#s 1bar {
    lead [1:1beat  5:1beat  3:2beats]
}
song { #s }
";
    let g_lead = compile_ok(lead_only);
    let (pcm, _) = render_stereo(g_lead, SR_48K, (2.0 * SR_48K_F64) as usize);
    let f1 = dominant_freq_in_band(
        &pcm[(0.05 * SR_48K_F64) as usize..(0.40 * SR_48K_F64) as usize],
        SR_48K_F64,
        200.0,
        450.0,
        1.0,
    );
    let f2 = dominant_freq_in_band(
        &pcm[(0.55 * SR_48K_F64) as usize..(0.90 * SR_48K_F64) as usize],
        SR_48K_F64,
        200.0,
        450.0,
        1.0,
    );
    let f3 = dominant_freq_in_band(
        &pcm[(1.10 * SR_48K_F64) as usize..(1.70 * SR_48K_F64) as usize],
        SR_48K_F64,
        200.0,
        450.0,
        1.0,
    );
    assert!(
        (f1 - midi_to_freq(60.0)).abs() < FREQ_TOL_HZ,
        "1:1beat rendered {f1:.1} Hz, expected C4 ({:.1} Hz)",
        midi_to_freq(60.0)
    );
    assert!(
        (f2 - midi_to_freq(67.0)).abs() < FREQ_TOL_HZ,
        "5:1beat rendered {f2:.1} Hz, expected G4 ({:.1} Hz)",
        midi_to_freq(67.0)
    );
    assert!(
        (f3 - midi_to_freq(64.0)).abs() < FREQ_TOL_HZ,
        "3:2beats rendered {f3:.1} Hz, expected E4 ({:.1} Hz)",
        midi_to_freq(64.0)
    );
}

#[test]
fn gate_r_inline_euclidean_modifiers_roman_and_cluster_targets() {
    // 1. x(5, 8, 2)@0.7?0.5, x(3, 8)*2, C3(5, 8, 2)@0.7?0.5
    let src = "\
bpm: 120
seed: 42
root: C3
scale: #minor
hat = Drum(#hat_closed)
sn  = Drum(#snare)
syn = Saw()
rom = PolySynth()
pad = PolySynth()
#s 2bars {
    hat [x(5, 8, 2)@0.7?0.5]
    sn  [x(3, 8)*2]
    syn [C3(5, 8, 2)@0.7?0.5]
    rom [i(3, 8)  i(3, 8)]
    pad [<C3 E3 G3>(3, 8)  _:8]
}
song { #s }
";
    let g = compile_ok(src);

    // hat: 2bars = 4 cycles of 8 16th steps = 20 candidate active slots at 50% prob; all emitted hits have vel <= 0.72
    let hat_evs = collect_pitched_events(&g, "hat");
    assert!(
        !hat_evs.is_empty() && hat_evs.len() < 20,
        "x(5, 8, 2)@0.7?0.5 over 2 bars should stochastically trigger some but not all 20 hits: {}",
        hat_evs.len()
    );
    for &(_, _, _, vel) in &hat_evs {
        assert!(
            vel <= 0.75,
            "x(5, 8, 2)@0.7?0.5 must apply @0.7 velocity modifier, got {vel}"
        );
    }

    // sn: x(3, 8)*2 over 2bars (= 4 cycles of 8 steps = 32 steps). Each 8-step cycle has 3 ratcheted steps * 2 hits = 6 hits -> 24 total!
    let sn_evs = collect_pitched_events(&g, "sn");
    assert_eq!(
        sn_evs.len(),
        24,
        "x(3, 8)*2 over 2 bars must emit 6 hits per 2-beat cycle = 24 hits, got {}",
        sn_evs.len()
    );
    assert!((sn_evs[0].0 - 0.0).abs() < BEAT_TOL);
    assert!(
        (sn_evs[1].0 - 0.125).abs() < BEAT_TOL,
        "second ratchet hit at 1/32 = 0.125 beat"
    );

    // syn: C3(5, 8, 2)@0.7?0.5 over 2bars: every emitted note must be C3 (48) with vel ~0.7
    let syn_evs = collect_pitched_events(&g, "syn");
    assert!(
        !syn_evs.is_empty() && syn_evs.len() < 20,
        "C3(5, 8, 2)@0.7?0.5 should stochastically trigger between 1..19 notes, got {}",
        syn_evs.len()
    );
    for (_, midis, _, vel) in &syn_evs {
        assert_eq!(midis, &vec![48], "C3 Euclidean hit must play C3 (48)");
        assert!(
            (*vel - 0.7).abs() < 0.05,
            "C3(5, 8, 2)@0.7?0.5 must keep @0.7 velocity, got {vel}"
        );
    }

    // rom: [i(3, 8) i(3, 8)] = 16 steps spread over 2 bars (0.5 beat/step) -> 6 chords at [0.0, 1.5, 3.0, 4.0, 5.5, 7.0], starting at beat 0.0 (NOT offset by k=3!)
    let rom_chords = group_simultaneous_midis(&g, "rom");
    assert_eq!(
        rom_chords.len(),
        6,
        "i(3, 8) i(3, 8) must emit 6 Euclidean chords (no 3-beat offset/collapse): {rom_chords:?}"
    );
    let expected_rom_beats = [0.0_f64, 1.5, 3.0, 4.0, 5.5, 7.0];
    for ((actual_t, notes), &exp_t) in rom_chords.iter().zip(expected_rom_beats.iter()) {
        assert!(
            (*actual_t - exp_t).abs() < BEAT_TOL,
            "i(3, 8) chord expected at beat {exp_t}, got {actual_t} (all: {rom_chords:?})"
        );
        assert_eq!(notes, &vec![48, 51, 55], "i in C3 minor = Cm");
    }

    // Standalone single `i(3, 8)` in a 1-bar section: 8 steps -> 3 hits at [0.0, 1.5, 3.0]
    let rom_single = compile_ok(
        "bpm: 120\nroot: C3\nscale: #minor\nrom = PolySynth()\n#s 1bar { rom [i(3, 8)] }\nsong { #s }\n",
    );
    let rom_single_chords = group_simultaneous_midis(&rom_single, "rom");
    assert_eq!(
        rom_single_chords.len(),
        3,
        "standalone i(3, 8) must expand to 8 steps with 3 chords, got {rom_single_chords:?}"
    );
    assert!((rom_single_chords[0].0 - 0.0).abs() < BEAT_TOL);
    assert!((rom_single_chords[1].0 - 1.5).abs() < BEAT_TOL);
    assert!((rom_single_chords[2].0 - 3.0).abs() < BEAT_TOL);

    // pad: [<C3 E3 G3>(3, 8) _:8] = 16 steps = 1 bar (2 bars = 6 cluster hits), starting at beat 0.0!
    let pad_clusters = group_simultaneous_midis(&g, "pad");
    assert_eq!(
        pad_clusters.len(),
        6,
        "<C3 E3 G3>(3, 8) over 2 bars must emit 6 simultaneous chord clusters (no 3-beat offset/collapse): {pad_clusters:?}"
    );
    assert!(
        (pad_clusters[0].0 - 0.0).abs() < BEAT_TOL,
        "first cluster at beat 0.0"
    );
    assert!(
        (pad_clusters[1].0 - 0.75).abs() < BEAT_TOL,
        "second cluster at beat 0.75"
    );
    assert!(
        (pad_clusters[2].0 - 1.5).abs() < BEAT_TOL,
        "third cluster at beat 1.5"
    );
    assert_eq!(pad_clusters[0].1, vec![48, 52, 55]);
}

#[test]
fn gate_r_step_locks_chance_and_seed_variation() {
    let make_src = |seed: u64, lock_expr: &str| -> String {
        format!(
            "bpm: 120\nseed: {seed}\nkick = Drum(#kick)\n#s 1bar {{\n    kick [{lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr} {lock_expr}]\n}}\nsong {{ #s }}\n"
        )
    };

    let zero_events = collect_pitched_events(&compile_ok(&make_src(1, "x(chance: 0.0)")), "kick");
    assert!(
        zero_events.is_empty(),
        "x(chance: 0.0) must emit 0 hits, got {}",
        zero_events.len()
    );

    let full_events = collect_pitched_events(&compile_ok(&make_src(1, "x(chance: 1.0)")), "kick");
    assert_eq!(
        full_events.len(),
        16,
        "x(chance: 1.0) must emit all 16 hits, got {}",
        full_events.len()
    );

    let times_for = |seed: u64, key: &str| -> Vec<i32> {
        let g = compile_ok(&make_src(seed, &format!("x({key}: 0.5)")));
        collect_pitched_events(&g, "kick")
            .into_iter()
            .map(|(t, _, _, _)| (t * 100.0).round() as i32)
            .collect()
    };

    // Determinism: same seed gives identical sequence
    assert_eq!(times_for(7, "chance"), times_for(7, "chance"));
    assert_eq!(times_for(7, "prob"), times_for(7, "prob"));
    // Parity: chance and prob hash identically
    assert_eq!(times_for(7, "chance"), times_for(7, "prob"));
    // Seed variation: different seeds must produce distinct hit masks
    let mut distinct_masks = std::collections::BTreeSet::new();
    for seed in [1_u64, 2, 7, 42, 999] {
        distinct_masks.insert(times_for(seed, "chance"));
    }
    assert!(
        distinct_masks.len() >= 4,
        "changing `seed:` must vary `(chance: 0.5)` outcomes, got only {} distinct masks: {distinct_masks:?}",
        distinct_masks.len()
    );
}

#[test]
fn gate_r_pitch_bends_cluster_inversions_and_unknown_step_token_rejection() {
    // 1. D4^2 upward pitch bend (+2 semitones = E4 = MIDI 64) + audio pitch verification
    let bend_src = "\
bpm: 120
automix: off
mastering: #raw
lead = PolySynth(waveform: #sine, attack: 2ms, decay: 10ms, sustain: 1.0, release: 10ms)
#s 1bar {
    lead [D4^2:1bar]
}
song { #s }
";
    let g_bend = compile_ok(bend_src);
    let bend_evs = collect_pitched_events(&g_bend, "lead");
    assert_eq!(bend_evs.len(), 1);
    assert_eq!(bend_evs[0].1, vec![64], "D4^2 must resolve to MIDI 64 (E4)");
    let (bend_l, _) = render_stereo(g_bend, SR_48K, (1.5 * SR_48K_F64) as usize);
    let peak_hz = dominant_freq_in_band(
        &bend_l[(0.1 * SR_48K_F64) as usize..(1.0 * SR_48K_F64) as usize],
        SR_48K_F64,
        280.0,
        380.0,
        1.0,
    );
    assert!(
        (peak_hz - midi_to_freq(64.0)).abs() < FREQ_TOL_HZ,
        "D4^2 rendered {peak_hz:.1} Hz, expected E4 ({:.1} Hz)",
        midi_to_freq(64.0)
    );

    // 2. <C4 E4 G4>^1 chord cluster 1st inversion -> [E4 (64), G4 (67), C5 (72)]
    let inv_src = "\
bpm: 120
pad = PolySynth()
#s 1bar {
    pad [<C4 E4 G4>^1:1bar]
}
song { #s }
";
    let g_inv = compile_ok(inv_src);
    let inv_clusters = group_simultaneous_midis(&g_inv, "pad");
    assert_eq!(
        inv_clusters,
        vec![(0.0, vec![64, 67, 72])],
        "<C4 E4 G4>^1 must invert C4 up to C5 -> [64, 67, 72], got {inv_clusters:?}"
    );

    // 3. Reject unknown step identifiers like `D4v2` and `bogus_step` instead of silently playing C4!
    let d4v2_src = "bpm: 120\nlead = Saw()\n#s 1bar { lead [D4v2 _ _ _] }\nsong { #s }\n";
    let d4v2_errs = error_messages(d4v2_src);
    assert!(
        !d4v2_errs.is_empty(),
        "unknown step token `D4v2` on melodic track must emit SEVERITY_ERROR, got none"
    );
    if let Some(g_bad) = compile(d4v2_src).graph {
        let bad_evs = collect_pitched_events(&g_bad, "lead");
        assert!(
            bad_evs.is_empty(),
            "rejected `D4v2` must not silently schedule C4 note_on events: {bad_evs:?}"
        );
    }

    let bogus_src = "bpm: 120\nlead = Saw()\n#s 1bar { lead [Q4 bogus_xyz _ _] }\nsong { #s }\n";
    let bogus_errs = error_messages(bogus_src);
    assert!(
        bogus_errs.len() >= 2,
        "unknown step tokens `Q4` and `bogus_xyz` must each emit SEVERITY_ERROR, got {bogus_errs:?}"
    );
}

#[test]
fn gate_r_mask_preserves_dur_gate_scales_explicit_dur_and_1v1_polyrhythms() {
    // 1. .mask([1 0 0 0]) must preserve `:1bar` durations on replaced rests so 4-bar period doesn't collapse!
    let mask_src = "\
bpm: 120
lead = PolySynth()
#s 8bars {
    lead ([C4:1bar  E4:1bar  G4:1bar  B4:1bar].mask([1 0 0 0]))
}
song { #s }
";
    let g_mask = compile_ok(mask_src);
    let mask_evs = collect_pitched_events(&g_mask, "lead");
    assert_eq!(
        mask_evs.len(),
        2,
        "4-bar pattern masked with [1 0 0 0] over 8 bars must trigger twice (at beats 0 and 16), got {mask_evs:?}"
    );
    assert!((mask_evs[0].0 - 0.0).abs() < BEAT_TOL);
    assert!(
        (mask_evs[1].0 - 16.0).abs() < BEAT_TOL,
        "2nd masked hit must land at beat 16.0 (not collapsed to 4.75), got {}",
        mask_evs[1].0
    );

    // 2. .gate([0.9 0.1]) must scale explicit `:1beat` steps (not skip them!)
    let gate_src = "\
bpm: 120
lead = PolySynth()
#s 1bar {
    lead ([C4:1beat  E4:1beat  G4:1beat  B4:1beat].gate([0.9 0.1]))
}
song { #s }
";
    let g_gate = compile_ok(gate_src);
    let gate_evs = collect_pitched_events(&g_gate, "lead");
    assert_eq!(
        gate_evs.len(),
        4,
        "expected 4 gated 1-beat notes: {gate_evs:?}"
    );
    let expected_durs = [0.9_f64, 0.1, 0.9, 0.1];
    for (idx, (&(_, _, dur, _), &exp)) in gate_evs.iter().zip(expected_durs.iter()).enumerate() {
        assert!(
            (dur - exp).abs() < VEL_TOL,
            "step {idx}: `.gate([0.9 0.1])` on `:1beat` must yield duration {exp}, got {dur}"
        );
    }

    // 3. 1-against-1 polyrhythms `[[C4, G4]:4]` play C4 & G4 simultaneously while numeric matrices stay arrays
    let poly_1v1_src = "\
bpm: 120
matrix = [[0, 1], [2, 3]]
assert_eq(matrix[0][1], 1)
assert_eq(matrix[1][1], 3)
lead = PolySynth()
#s 1bar {
    lead [[C4, G4]:4  _:12]
}
song { #s }
";
    let g_1v1 = compile_ok(poly_1v1_src);
    let poly_clusters = group_simultaneous_midis(&g_1v1, "lead");
    assert_eq!(
        poly_clusters,
        vec![(0.0, vec![60, 67])],
        "1-against-1 polyrhythm [[C4, G4]:4] must play C4 (60) and G4 (67) simultaneously at beat 0.0, got {poly_clusters:?}"
    );
    let raw_1v1 = collect_pitched_events(&g_1v1, "lead");
    assert_eq!(raw_1v1.len(), 2);
    for (_, _, dur, _) in &raw_1v1 {
        assert!(
            (*dur - 0.9).abs() < 0.05,
            "[[C4, G4]:4] must hold for 4 steps (1 beat * 0.9 default step gate = 0.9), got {dur}"
        );
    }
}
