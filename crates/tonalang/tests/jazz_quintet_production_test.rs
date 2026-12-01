use tonalang::{compile, runtime::AudioRuntime, theory::resolve_chord_notes};

#[test]
fn test_jazz_extended_chord_resolution() {
    // 1. Major 6/9 chord
    let f69 = resolve_chord_notes("F69", "F", "dorian");
    // F (65), A (69), C (72), D (74), G (79)
    assert!(f69.contains(&65.0), "F69 must contain root F");
    assert!(f69.contains(&69.0), "F69 must contain major 3rd A");
    assert!(f69.contains(&74.0), "F69 must contain 6th D");
    assert!(f69.contains(&79.0), "F69 must contain 9th G");

    // 2. Dominant 13th chord
    let c13 = resolve_chord_notes("C13", "C", "major");
    // C (60), E (64), G (67), Bb (70), D (74), A (81)
    assert!(c13.contains(&60.0), "C13 must contain root C");
    assert!(c13.contains(&70.0), "C13 must contain dominant 7th Bb");
    assert!(c13.contains(&81.0), "C13 must contain 13th A");

    // 3. Altered Dominant 7alt
    let d7alt = resolve_chord_notes("D7alt", "D", "minor");
    // D (62), F# (66), Bb (70), C (72), Eb (75)
    assert!(d7alt.contains(&62.0), "D7alt must contain root D");
    assert!(d7alt.contains(&66.0), "D7alt must contain 3rd F#");
    assert!(d7alt.contains(&72.0), "D7alt must contain 7th C");

    // 4. Minor 7b5 (Half-Diminished)
    let am7b5 = resolve_chord_notes("Am7b5", "A", "minor");
    // A (69), C (72), Eb (75), G (79)
    assert!(am7b5.contains(&69.0), "Am7b5 must contain root A");
    assert!(am7b5.contains(&75.0), "Am7b5 must contain b5 Eb");
    assert!(am7b5.contains(&79.0), "Am7b5 must contain b7 G");

    // 5. Minor 9th
    let gm9 = resolve_chord_notes("Gm9", "G", "dorian");
    // G (67), Bb (70), D (74), F (77), A (81)
    assert!(gm9.contains(&67.0), "Gm9 must contain root G");
    assert!(gm9.contains(&70.0), "Gm9 must contain minor 3rd Bb");
    assert!(gm9.contains(&81.0), "Gm9 must contain 9th A");

    // 6. Dominant 7#9 (Hendrix / Altered dominant)
    let e7sharp9 = resolve_chord_notes("E7#9", "E", "minor");
    // E (64), G# (68), B (71), D (74), G (79)
    assert!(e7sharp9.contains(&64.0), "E7#9 must contain root E");
    assert!(e7sharp9.contains(&79.0), "E7#9 must contain #9 G");

    // 7. Lydian Dominant 7#11
    let c7sharp11 = resolve_chord_notes("C7#11", "C", "major");
    assert!(c7sharp11.contains(&78.0), "C7#11 must contain #11 F#");
}

#[test]
fn test_jazz_producer_kit_loading() {
    let script = r"
        bpm: 112
        root: F2
        scale: #dorian
        kit: #jazz
        harmony [Fmaj9:1bar Gm9:1bar C13:1bar F69:1bar]

        #head 4bars {
            ride.hit(1, 2, 2.67, 3, 4, 4.67)
            hats.on(2, 4)
            piano harmony
            upright.follow(harmony, [1:4 3:4 5:4 b7:4])
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Jazz kit compilation errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    assert!(graph.nodes.contains_key("ride"), "Must contain ride cymbal");
    assert!(
        graph.nodes.contains_key("upright"),
        "Must contain upright bass"
    );
    assert!(graph.nodes.contains_key("piano"), "Must contain jazz piano");
    assert!(
        graph.nodes.contains_key("space"),
        "Must contain acoustic reverb"
    );
}

#[test]
fn test_village_vanguard_full_composition_render() {
    let script = r"
        bpm: 112
        root: C2
        scale: #dorian
        harmony [Dm9:1bar G13:1bar Cmaj9:1bar A7alt:1bar]

        kick  = Drum(#kick, punch: 0.38, decay: 120ms)
        snare = Drum(#snare, snap: 0.28, tone: 135hz, decay: 85ms)
        hats  = Drum(#hat_closed, brightness: 4.2khz, decay: 25ms)
        ride  = Drum(#ride, brightness: 4.8khz, decay: 320ms)

        upright = PolySynth(voices: 1, waveform: #upright, cutoff: 280hz, attack: 12ms, decay: 450ms, sustain: 0.1, release: 150ms, gain: 0.45)
        piano   = PolySynth(voices: 6, waveform: #piano, cutoff: 1.8khz, attack: 6ms, decay: 600ms, sustain: 0.15, release: 200ms, gain: 0.35)
        guitar  = PolySynth(voices: 4, waveform: #guitar, cutoff: 1.5khz, attack: 10ms, decay: 350ms, sustain: 0.1, release: 150ms, gain: 0.3)
        vibes   = PolySynth(voices: 4, waveform: #vibes, cutoff: 2khz, attack: 4ms, decay: 700ms, sustain: 0.1, release: 250ms, gain: 0.28)
        horns   = PolySynth(voices: 2, waveform: #horns, cutoff: 1.3khz, res: 0.15, attack: 28ms, decay: 350ms, sustain: 0.2, release: 200ms, gain: 0.25)
        strings = PolySynth(voices: 6, waveform: #strings, cutoff: 1.6khz, attack: 120ms, decay: 700ms, sustain: 0.35, release: 300ms, gain: 0.25)

        room_verb = Reverb(room: 0.45, mix: 0.1, decay: 1.1s)

        kick -> out
        hats -> out
        snare -> room_verb -> out
        ride -> room_verb -> out

        upright -> out
        piano -> room_verb -> out
        guitar -> room_verb -> out
        vibes -> room_verb -> out
        horns -> room_verb -> out
        strings -> room_verb -> out

        #intro 4bars {
            kick [o _:15]
            snare [_:4 o _:11]
            ride.hit(1, 2, 2.67, 3, 4, 4.67, vol: 0.52)
            hats.on(2, 4, vol: 0.44)
            piano harmony
            guitar harmony
            strings harmony
            upright.follow(harmony, [1:4 3:4 5:4 b7:4]).vel(0.7)
            horns.follow(harmony, [9:4 3:4 5:4 7:4]).vel(0.56)
            vibes.follow(harmony, [_:4 _:4 5:4 7:4]).vel(0.5)
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation failed: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph missing");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0); // 4 seconds
    assert_eq!(left.len(), right.len());
    assert_eq!(left.len(), (4.0 * sample_rate) as usize);

    // Audio Engineering Quality Verification & Measurements:
    let mut max_l: f32 = 0.0;
    let mut max_r: f32 = 0.0;
    let mut energy: f64 = 0.0;

    for i in 0..left.len() {
        let abs_l = left[i].abs();
        let abs_r = right[i].abs();
        if abs_l > max_l {
            max_l = abs_l;
        }
        if abs_r > max_r {
            max_r = abs_r;
        }
        energy += (left[i] * left[i] + right[i] * right[i]) as f64;
    }

    let rms = (energy / (left.len() as f64 * 2.0)).sqrt();

    assert!(
        max_l > 0.03,
        "Left channel should contain audible jazz audio, got max_l: {max_l}"
    );
    assert!(
        max_r > 0.03,
        "Right channel should contain audible jazz audio, got max_r: {max_r}"
    );
    assert!(
        max_l <= 0.95,
        "Audio must maintain pristine headroom (no clipping), got max_l: {max_l}"
    );
    assert!(
        max_r <= 0.95,
        "Audio must maintain pristine headroom (no clipping), got max_r: {max_r}"
    );
    assert!(
        rms > 0.005,
        "RMS level must show healthy dynamic headroom, got rms: {rms}"
    );
}

#[test]
fn test_acoustic_physical_modeling_measurements() {
    let script = r"
        bpm: 120
        grand_piano   = PolySynth(voices: 1, waveform: #piano, cutoff: 3.5khz, attack: 4ms, decay: 800ms, sustain: 0.0)
        cello_strings = PolySynth(voices: 1, waveform: #strings, cutoff: 2.4khz, attack: 50ms, decay: 500ms, sustain: 0.4)
        double_bass   = PolySynth(voices: 1, waveform: #upright, cutoff: 280hz, attack: 10ms, decay: 400ms, sustain: 0.0)

        grand_piano -> out
        cello_strings -> out
        double_bass -> out

        #probe 1bar {
            grand_piano   [C4:4@0.8 _:12]
            cello_strings [C3:8@0.7 _:8]
            double_bass   [C2:4@0.9 _:12]
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation failed: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph missing");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    let peak = left
        .iter()
        .chain(right.iter())
        .map(|s| s.abs())
        .fold(0.0_f32, f32::max);
    assert!(
        peak > 0.0,
        "Physical acoustic models must produce sound, got peak: {peak}"
    );
    assert!(
        peak <= 0.95,
        "Physical acoustic models must not clip, got peak: {peak}"
    );
}
