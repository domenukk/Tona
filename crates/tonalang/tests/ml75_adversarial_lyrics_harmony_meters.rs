//! Round-2 adversarial QA tests (`ML.75-T`) for lyric lines, `.follow(harmony, [...])`, meters,
//! section inheritance, chord clusters, and numeric edges:
//! - Meter inheritance `#b < #a` when `#a` declares `meter: 3/4`,
//! - Lyric lines paired with `<C4 E4 G4>` clusters on a `Voice` track,
//! - `.follow(harmony, [...])` `<...>` clusters with ties across `|` bar lines and `* N` repeats,
//! - `.follow(harmony, [...])` with `[a b]` sub-step bracket groups,
//! - `.follow(harmony, [...])` with multiple `<...>` clusters in a 1-bar rhythm looping over 4 bars,
//! - Numeric edges: `bpm: 32` / `bpm: 280`, 1-step patterns, and `AudioRuntime` at `22.05 kHz` / `96 kHz`.

use audio_engine::pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin};
use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE},
    },
};

const BEAT_TOLERANCE: f64 = 1e-4;
const TIED_DURATION_MIN_BEATS: f64 = 5.4;
const SAMPLE_RATE_22K_HZ: f32 = 22_050.0;
const SAMPLE_RATE_44K_HZ: f32 = 44_100.0;
const SAMPLE_RATE_96K_HZ: f32 = 96_000.0;
const TWO_SECONDS: f32 = 2.0;
const C4_FREQ_HZ: f32 = 261.625_6;
const E4_FREQ_HZ: f32 = 329.627_6;
const G4_FREQ_HZ: f32 = 391.995_4;
const CENTS_PER_OCTAVE: f32 = 1_200.0;
const MAX_PITCH_ERR_CENTS: f32 = 25.0;
const MIN_CLUSTER_UPPER_VOICE_RATIO: f64 = 0.08;

// F major (bar 1-2) and Bb major (bar 3-4) open voicings `<1 5 10>` in base octave 48 (C3).
const F3_MIDI: u8 = 53;
const C4_MIDI: u8 = 60;
const A4_MIDI: u8 = 69;
const BB3_MIDI: u8 = 58;
const F4_MIDI: u8 = 65;
const D5_MIDI: u8 = 74;

const TARGET_COMP: &str = "comp";
const TARGET_BASS: &str = "bass";

#[must_use]
fn compile_clean(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    res.graph
        .expect("Clean compilation must produce a CompiledGraph")
}

#[must_use]
fn notes_at_beat<'a>(
    graph: &'a CompiledGraph,
    target_id: &str,
    beat: f64,
) -> Vec<&'a ScheduledEvent> {
    let mut evs: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == target_id
                && e.event_type == EVENT_NOTE_ON
                && (e.time_in_beats - beat).abs() < BEAT_TOLERANCE
        })
        .collect();
    evs.sort_by(|a, b| {
        let na = a
            .params
            .get(PARAM_NOTE)
            .and_then(serde_json::Value::as_f64)
            .expect("note param");
        let nb = b
            .params
            .get(PARAM_NOTE)
            .and_then(serde_json::Value::as_f64)
            .expect("note param");
        na.total_cmp(&nb)
    });
    evs
}

#[must_use]
fn dft_mag(samples: &[f32], freq_hz: f32, sample_rate_hz: f32) -> f64 {
    let n = samples.len().max(1) as f64;
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate_hz);
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (idx, &s) in samples.iter().enumerate() {
        let phase = omega * (idx as f64);
        re += f64::from(s) * phase.cos();
        im -= f64::from(s) * phase.sin();
    }
    2.0 * re.hypot(im) / n
}

#[test]
fn inherited_section_preserves_parent_meter_for_bar_lines_and_lyrics() {
    // `#waltz_b < #waltz` inherits `#waltz`'s `meter: 3/4` setting (`SPEC.md` §12), so 6 eighth-notes
    // (`3.0` beats) before `|` is a valid whole bar and each 6-note bar aligns with 6 syllables.
    let script = "\
bpm: 120
meter: 4/4
lead = Voice(voice: #nova, model: #formant)

#waltz 2bars, meter: 3/4 {
    lead [C4 D4 E4 F4 G4 A4 | G4 F4 E4 D4 C4 _]/8
        \"\"\"
        one two three four five six
        sev eight nine ten elev
        \"\"\"
}

#waltz_b 2bars < #waltz {
    lead [E4 F4 G4 A4 B4 C5 | B4 A4 G4 F4 E4 _]/8
        \"\"\"
        one two three four five six
        sev eight nine ten elev
        \"\"\"
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty() && res.graph.is_some(),
        "Inherited section `#waltz_b 2bars < #waltz` must inherit `meter: 3/4` for `|` bar-line and per-bar lyric validation, got diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn lyrics_with_chord_clusters_on_voice_either_diagnose_or_render_all_cluster_notes() {
    // SPEC §1 ("The language fails loudly... never a guess") & §5.1 (`<C4 E4 G4>` cluster):
    // Pairing `<C4 E4 G4>` with a lyric line on a `Voice` track must EITHER emit a compile-time
    // diagnostic OR render all 3 cluster voices (`C4`, `E4`, `G4`) — NEVER compile with 0 diagnostics
    // while silently discarding `E4` and `G4` via `.find_map(...)`!
    let cluster_lyric_script = "\
bpm: 120
mastering: #raw
automix: false
choir = Voice(voice: #robot, model: #formant, vibrato: 0.0)
#v 1bar {
    choir [<C4 E4 G4>:16]
        \"aah\"
}
";
    let res = compile(cluster_lyric_script);
    if !res.diagnostics.is_empty() {
        // Explicit diagnostic rejecting clusters on a monophonic lyric line satisfies SPEC §1.
        return;
    }

    let graph = res
        .graph
        .expect("0-diagnostic compilation must emit a CompiledGraph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE_44K_HZ);
    rt.load_graph(graph, false);
    let (mono, _) = rt.render_offline(TWO_SECONDS);
    let seg = &mono[(0.20 * SAMPLE_RATE_44K_HZ) as usize..(1.60 * SAMPLE_RATE_44K_HZ) as usize];

    let c4_mag = dft_mag(seg, C4_FREQ_HZ, SAMPLE_RATE_44K_HZ);
    let e4_mag = dft_mag(seg, E4_FREQ_HZ, SAMPLE_RATE_44K_HZ);
    let g4_mag = dft_mag(seg, G4_FREQ_HZ, SAMPLE_RATE_44K_HZ);
    // Note: C4's 3rd harmonic is G5 (784 Hz, not G4 392 Hz) and 5th harmonic is E6 (1318 Hz, not E4 330 Hz),
    // so fundamental energy at 329.63 Hz (E4) and 392.00 Hz (G4) is strictly zero unless E4 and G4 were sung!
    assert!(
        e4_mag >= c4_mag * MIN_CLUSTER_UPPER_VOICE_RATIO
            && g4_mag >= c4_mag * MIN_CLUSTER_UPPER_VOICE_RATIO,
        "`choir [<C4 E4 G4>:16] \"aah\"` compiled with 0 diagnostics yet silently dropped upper cluster notes E4 and G4 (mag C4={c4_mag:.5}, E4={e4_mag:.5}, G4={g4_mag:.5})"
    );
}

#[test]
fn follow_harmony_clusters_with_ties_across_bar_lines_and_star_repeat() {
    let script = "\
bpm: 120
root: F3
scale: #major
harmony [F:2bars  Bb:2bars]

comp = PolySynth(waveform: #saw)

#verse 4bars {
    comp.follow(harmony, [<1 5 10>:12 ~ ~ ~ ~ | ~ ~ ~ ~  ~ ~ ~ ~  _:8] * 2)
}
";
    let graph = compile_clean(script);

    // Repetition 1 at beat 0.0 (F major): `<F3 C4 A4>` tied across `12 + 4 + 8 = 24` sixteenths (`6.0` beats).
    let bar1_evs = notes_at_beat(&graph, TARGET_COMP, 0.0);
    let bar1_midis: Vec<u8> = bar1_evs
        .iter()
        .map(|e| e.params[PARAM_NOTE].as_f64().expect("note").round() as u8)
        .collect();
    assert_eq!(bar1_midis, vec![F3_MIDI, C4_MIDI, A4_MIDI]);
    for ev in &bar1_evs {
        let dur = ev.params[PARAM_DURATION_BEATS]
            .as_f64()
            .expect("duration_beats");
        assert!(
            dur >= TIED_DURATION_MIN_BEATS,
            "Expected `<1 5 10>:12 ~:4 | ~:8` to tie all 3 cluster voices across bar line (>= {TIED_DURATION_MIN_BEATS} beats), got {dur}"
        );
    }

    // Repetition 2 at beat 8.0 (bar 3, Bb major): `<Bb3 F4 D5>` also tied across bar 3->4 boundary.
    let bar3_evs = notes_at_beat(&graph, TARGET_COMP, 8.0);
    let bar3_midis: Vec<u8> = bar3_evs
        .iter()
        .map(|e| e.params[PARAM_NOTE].as_f64().expect("note").round() as u8)
        .collect();
    assert_eq!(bar3_midis, vec![BB3_MIDI, F4_MIDI, D5_MIDI]);
    for ev in &bar3_evs {
        let dur = ev.params[PARAM_DURATION_BEATS]
            .as_f64()
            .expect("duration_beats");
        assert!(
            dur >= TIED_DURATION_MIN_BEATS,
            "Expected second `* 2` pass at beat 8.0 to tie all 3 cluster voices across bar 3->4, got {dur}"
        );
    }
}

#[test]
fn follow_harmony_with_bracket_subdivision_group_on_beat() {
    // SPEC §5.1 (`[a b]` subdivides one step) & §7 (`.follow(harmony, [steps])`):
    let script = "\
bpm: 120
root: C2
scale: #major
harmony [C:1bar]

bass = Saw(cutoff: 400hz)

#verse 1bar {
    bass.follow(harmony, [[1 5] 3 _ _  _ _ _ _  _ _ _ _  _ _ _ _])
}
";
    let graph = compile_clean(script);
    let b0 = notes_at_beat(&graph, TARGET_BASS, 0.0);
    let b_eighth = notes_at_beat(&graph, TARGET_BASS, 0.125);
    let b_quarter = notes_at_beat(&graph, TARGET_BASS, 0.25);
    assert_eq!(
        (b0.len(), b_eighth.len(), b_quarter.len()),
        (1, 1, 1),
        "Expected `[1 5]` inside `.follow(harmony, ...)` to schedule 32nd-note subdivision at 0.0 and 0.125 followed by `3` at 0.25"
    );
}

#[test]
fn follow_harmony_two_clusters_in_one_bar_looping_across_four_bar_section() {
    let script = "\
bpm: 120
root: F3
scale: #minor
harmony [Fm9:1bar  Dbmaj7:1bar  Abmaj7:1bar  Eb7:1bar]

comp = PolySynth(waveform: #saw)

#verse 4bars {
    comp.follow(harmony, [<1 5 10> _ _ _  _ _ <1 3 7> _  _ _ _ _  _ _ _ _])
}
";
    let graph = compile_clean(script);
    for bar_idx in 0..4 {
        let downbeat = f64::from(bar_idx) * 4.0;
        let offbeat = downbeat + 1.5;
        assert_eq!(
            notes_at_beat(&graph, TARGET_COMP, downbeat).len(),
            3,
            "Expected 3-voice `<1 5 10>` cluster at bar {} beat 1",
            bar_idx + 1
        );
        assert_eq!(
            notes_at_beat(&graph, TARGET_COMP, offbeat).len(),
            3,
            "Expected 3-voice `<1 3 7>` cluster at bar {} beat 2.5",
            bar_idx + 1
        );
    }
}

#[test]
fn numeric_edges_extreme_bpm_one_step_pattern_and_non_44100_runtime_rates() {
    // 1. 1-step patterns at extreme slow (`bpm: 32`) and fast (`bpm: 280`) tempos.
    for bpm in [32, 280] {
        let script = format!(
            "\
bpm: {bpm}
root: C4
scale: #major
mastering: #raw
automix: false
harmony [C:1bar]
lead = Voice(voice: #nova, model: #formant, vibrato: 0.0)
comp = PolySynth(waveform: #saw)
#edge 1bar {{
    lead [C4] * 16
        \"one two three four five six sev eight nine ten el twel thir four fif six\"
    comp.follow(harmony, [<1 5 10>])
}}
"
        );
        let graph = compile_clean(&script);
        let mut rt = AudioRuntime::new(SAMPLE_RATE_44K_HZ);
        rt.load_graph(graph, false);
        let (left, right) = rt.render_offline(1.0);
        assert!(
            left.iter()
                .chain(right.iter())
                .all(|s| s.is_finite() && s.abs() <= 1.0),
            "Non-finite or unbounded sample at bpm={bpm}"
        );
    }

    // 2. Rendering a lyric-sung `Voice` at `22_050` Hz and `96_000` Hz in `AudioRuntime` must
    //    preserve exact target pitch (`C4 = 261.63 Hz`) without sampler rate-mismatch detuning.
    let pitch_script = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, vibrato: 0.0)
#v 1bar {
    lead [C4:16]
        \"aah\"
}
";
    for sr in [SAMPLE_RATE_22K_HZ, SAMPLE_RATE_96K_HZ] {
        let graph = compile_clean(pitch_script);
        let mut rt = AudioRuntime::new(sr);
        rt.load_graph(graph, false);
        let (left, right) = rt.render_offline(1.5);
        for (&l, &r) in left.iter().zip(right.iter()) {
            assert!(
                l.is_finite() && r.is_finite() && l.abs() <= 1.0 && r.abs() <= 1.0,
                "Invalid rendered sample at AudioRuntime sr={sr} Hz"
            );
        }
        let seg = &left[(0.20 * sr) as usize..(1.00 * sr) as usize];
        let detected = detect_pitch_yin(seg, sr, 120.0, 520.0, DEFAULT_YIN_THRESHOLD)
            .expect("YIN must detect C4 from Voice at 22.05k/96k runtime sample rates");
        let cents_err = (CENTS_PER_OCTAVE * (detected / C4_FREQ_HZ).log2()).abs();
        assert!(
            cents_err <= MAX_PITCH_ERR_CENTS,
            "AudioRuntime at sr={sr} Hz detuned C4 ({C4_FREQ_HZ:.2} Hz) to {detected:.2} Hz ({cents_err:.2} cents)"
        );
    }
}
