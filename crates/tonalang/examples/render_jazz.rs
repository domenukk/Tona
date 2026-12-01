use std::path::PathBuf;

use tonalang::{compile, render_output::EncodedAudioSink, runtime::AudioRuntime};

pub const JAZZ_SCRIPT: &str = r#"// === MIDNIGHT AT THE VILLAGE VANGUARD (PURE ACOUSTIC MASTER) ===
// 110 BPM Smoky Modal Jazz Quintet (Canonical Single-Dialect Tona)
bpm: 110
root: C2
scale: #dorian
kit: #jazz

upright = PolySynth(waveform: #upright, voices: 2, cutoff: 1.8khz, gain: 0.7)
piano   = PolySynth(waveform: #piano, voices: 8, cutoff: 3.8khz, gain: 0.58)
strings = PolySynth(waveform: #strings, voices: 8, cutoff: 2.4khz, attack: 180ms, gain: 0.22)
guitar  = PolySynth(waveform: #guitar, voices: 4, cutoff: 2.6khz, gain: 0.48)
sax     = PolySynth(waveform: #sax, voices: 2, cutoff: 3.2khz, gain: 0.6)
vibes   = PolySynth(waveform: #vibes, voices: 4, cutoff: 4.2khz, gain: 0.45)

chords_a1  = [Dm9:1bar G13:1bar Cmaj9:1bar A7alt:1bar Dm9:1bar G7b9:1bar Em7b5:1bar A7alt:1bar]
chords_a2  = [Dm9:1bar G13:1bar Cmaj9:1bar A7alt:1bar Dm9:1bar G7b9:1bar Cmaj9:1bar Cmaj9:1bar]
chords_b   = [Fm9:1bar Bb13:1bar Ebmaj9:1bar Abmaj7#11:1bar Dm7b5:1bar G7#9:1bar Cm9:1bar A7alt:1bar]
chords_out = [Dm9:2bars G13:2bars Em7b5:2bars A7alt:2bars]

walking_a1 = [
    D2 F2 A2 Ab2  G1 B1 D2 Db2
    C2 E2 G2 G#1  A1 C#2 E2 Eb2
    D2 F2 A2 Ab2  G1 B1 D2 Eb2
    E2 G2 Bb2 A1  A1 C#2 E2 Eb2
]/4
walking_a2 = (walking_a1[0..24] + [C2 E2 G2 B2  C2 G1 E1 C1])/4
walking_bridge = [
    F1 Ab1 C2 B1  Bb1 D2 F2 E2
    Eb2 G1 Bb1 A1  Ab1 C2 Eb2 D2
    D2 F2 Ab2 G1  G1 B1 F2 E2
    C2 Eb2 G2 G#1  A1 C#2 E2 Eb2
]/4

tenor_theme_a = [
    E3 G3->A3 C4 D4->E4  D4 C4 A3->G3 E3
    B3 D4 E4 G3  A3 G3 E3 D3
    C3 E3 G3 A3  G3 E3 D3 C3
    E3 G3 A3 Bb3  A3 G3 E3 C#3
]/4
tenor_theme_b = [
    G3 Bb3->C4 Eb4 D4->C4  Bb3 G3 F3 D3
    F3 A3 C4 D4  C4 A3 F3 D3
    Eb3 G3 Bb3 C4  Bb3 G3 Eb3 C3
    D3 F#3 A3 C4  A3 F#3 D3 C3
]/4

guitar_solo = [
    E3 G3->A3 C4 B3  A3->G3 E3 D3 C3
    D3 E3->G3 A3 G3  E3 D3 C3 D3
    E3 G3 A3 B3  D4->E4 D4 B3 A3
    G3 A3->G3 E3 D3  C3 D3 E3 G3
]/4
piano_solo = [
    G3 A3 C4 D4->E4  D4 C4 A3 G3
    E3 D3 C3 D3  E3 G3 A3 C4
    D4 E4 G4 E4  D4 C4 A3 G3
    A3 C4 D4 C4  A3 G3 E3 D3
]/4

ride_swing = [X _ x o  X _ x _  X _ x o  X _ x _]
hat_two_four = [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
snare_comp = [_ _ _ _  o _ _ o  _ _ _ _  o _ _ _]
kick_feather = [o _ _ _  _ _ _ _  o _ _ _  _ _ _ _]

#midnight_serenade 8bars {
    ride ride_swing
    hats hat_two_four
    kick kick_feather
    upright (walking_a1[0..16])
    piano [Dm9:2bars G13:2bars Cmaj9:2bars A7alt:2bars]
    strings [Dm9:4bars Cmaj9:4bars]
    guitar [E3 G3->A3 C4 D4->C4 A3 G3 _ _]/2
}

#head_statement_a1 8bars {
    ride ride_swing
    hats hat_two_four
    snare snare_comp
    kick kick_feather
    upright walking_a1
    piano chords_a1
    strings chords_a1
    guitar chords_a1
    sax tenor_theme_a
}

#head_statement_a2 < #head_statement_a1 {
    upright walking_a2
    piano chords_a2
    strings chords_a2
    guitar tenor_theme_a
    vibes [_ _ G3 A3 _ _ D4 C4]/4
}

#the_bridge_b < #head_statement_a1 {
    upright walking_bridge
    piano chords_b
    strings chords_b
    guitar chords_b
    sax tenor_theme_b
    vibes [_ _ Bb3 C4 _ _ F4 Eb4]/4
}

#tenor_recap_a3 < #head_statement_a1 {
}

#guitar_improv 8bars {
    ride ride_swing
    hats hat_two_four
    snare snare_comp
    kick kick_feather
    upright walking_a2
    piano chords_a2
    strings chords_a2
    guitar guitar_solo
}

#piano_improv 8bars {
    ride ride_swing
    hats hat_two_four
    snare snare_comp
    kick kick_feather
    upright walking_a1
    guitar chords_a1
    strings chords_a1
    piano piano_solo
}

#vibes_tenor_climax < #the_bridge_b {
    vibes [G3 Bb3->C4 D4 Eb4->D4  C4 Bb3 F3 A3  C4 D4->C4 A3 F3  D3 _ _ _]/4
}

#outro_cadence 8bars {
    ride ride_swing
    hats hat_two_four
    kick kick_feather
    upright [D2:2bars G1:2bars C2:2bars C1:2bars]
    guitar chords_out
    strings chords_out
    vibes [_ _ G3 A3 _ _ D4 C4]/2
    piano chords_out
}

song {
    #midnight_serenade
    #head_statement_a1
    #head_statement_a2
    #the_bridge_b
    #tenor_recap_a3
    #guitar_improv
    #piano_improv
    #vibes_tenor_climax
    #outro_cadence
}
"#;

const DEFAULT_WAV_FILENAME: &str = "midnight_at_the_village_vanguard.wav";
const SAMPLE_RATE_HZ: f32 = 44_100.0;
const SAMPLE_RATE_U32: u32 = 44_100;
const FULL_DURATION_SECS: f32 = 139.0;

fn main() {
    let out_path = std::env::args().nth(1).map_or_else(
        || std::env::temp_dir().join(DEFAULT_WAV_FILENAME),
        PathBuf::from,
    );
    let duration_seconds = std::env::args().nth(2).map_or(FULL_DURATION_SECS, |raw| {
        raw.parse::<f32>().expect("valid duration in seconds")
    });

    println!("Compiling 'Midnight at the Village Vanguard'...");
    let res = compile(JAZZ_SCRIPT);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compilation failed");

    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);

    println!("Rendering {duration_seconds:.1} seconds of jazz audio at {SAMPLE_RATE_HZ} Hz...");
    let (left, right) = runtime.render_offline(duration_seconds);

    let mut sink =
        EncodedAudioSink::create(&out_path, SAMPLE_RATE_U32).expect("create encoded audio output");
    sink.write_stereo(&left, &right)
        .expect("encode stereo audio");
    let frames = sink.finalize().expect("finalize audio output");
    println!("Wrote {frames} stereo frames to {}", out_path.display());
}
