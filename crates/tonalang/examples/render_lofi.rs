use std::path::PathBuf;

use tonalang::{compile, render_output::EncodedAudioSink, runtime::AudioRuntime};

pub const LOFI_SCRIPT_WITH_FILTERS: &str = r#"
// ==============================================================================
// ☕ MIDNIGHT RAIN (Vintage Lo-Fi Beats with Analog Filters)
// ==============================================================================
bpm: 82
root: Ab2
scale: #major
kit: #lofi_hiphop

lofi_chords = [Dbmaj7:1bar C7alt:1bar Fm9:1bar Eb9:1bar]
bass_line   = [Db1 _ Db1 C1  _ C1 F1 _  F1 Eb1 _ Eb1]/8
guitar_riff = [F3 Ab3 C4 Eb4  C4 Ab3 E3 G3  Bb3 Db4 Bb3 G3  F3 Ab3 C4 Eb4]/8
horn_solo   = [C4 Eb4 F4 Ab4  G4 F4 Eb4 C4  Eb4 F4 G4 F4  Eb4 C4 Bb3 Ab3]/4

keys  = PolySynth(waveform: #tine_piano, voices: 6, cutoff: 1.8khz, gain: 0.72)
pluck = PolySynth(waveform: #pluck, voices: 4, cutoff: 2.2khz, gain: 0.65)
sub   = Sine(cutoff: 180hz, gain: 0.85)
lead  = PolySynth(waveform: #sax, voices: 2, cutoff: 2.6khz, gain: 0.7)
perc  = Drum(#perc, gain: 0.45)
space = Reverb(room: 0.75, mix: 0.25)
keys > space

#needle_drop 4bars transition: #riser {
    keys.radio()
    keys lofi_chords
    pluck (guitar_riff[0..8])
}

#lazy_groove 8bars transition: #build {
    kick [X _ _ x  _ _ X x  _ _ X _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat_c [x _ x _  x _ x _  x _ x _  x _ x _]
    perc [x(5, 16)]
    sub bass_line
    keys lofi_chords
    pluck guitar_riff
    hat_c.hihat_fill(every: 4bars)
}

#raindrops 8bars transition: #tape_stop {
    kick [X _ _ x  _ _ X x  _ _ X _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat_c [x x x x  x x x x  x x x x  x x x x]
    hat_o [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    sub bass_line
    keys lofi_chords
    pluck guitar_riff
    lead horn_solo
    snare.fill_roll(every: 8bars, hits: 8)
}

#coffee_steam 8bars transition: #wash_out {
    keys.underwater()
    keys lofi_chords
    pluck guitar_riff
    space.freeze(dur: 4beats)
    last(4bars) {
        lead horn_solo
        hat_c [x _ x _  x _ x _  x _ x _  x _ x _]
    }
}

#outro 8bars {
    kick [X _ _ x  _ _ X x  _ _ X _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat_c [x _ x _  x _ x _  x _ x _  x _ x _]
    sub bass_line
    keys lofi_chords
    pluck guitar_riff
    lead horn_solo
    keys.wash(dur: 8beats)
}

song {
    #needle_drop
    #lazy_groove
    #raindrops
    #coffee_steam
    #outro
    bpm 1: 82 13: 86 29: 86 37: 72
}
"#;

const DEFAULT_WAV_FILENAME: &str = "midnight_rain_lofi.wav";
const SAMPLE_RATE_HZ: f32 = 44_100.0;
const SAMPLE_RATE_U32: u32 = 44_100;
const FULL_DURATION_SECS: f32 = 105.4;

fn main() {
    let out_path = std::env::args().nth(1).map_or_else(
        || std::env::temp_dir().join(DEFAULT_WAV_FILENAME),
        PathBuf::from,
    );
    let duration_seconds = std::env::args().nth(2).map_or(FULL_DURATION_SECS, |raw| {
        raw.parse::<f32>().expect("valid duration in seconds")
    });

    println!("Compiling 'Midnight Rain' lo-fi track...");
    let res = compile(LOFI_SCRIPT_WITH_FILTERS);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compilation failed");

    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);

    println!("Rendering {duration_seconds:.1} seconds of audio at {SAMPLE_RATE_HZ} Hz...");
    let (left, right) = runtime.render_offline(duration_seconds);

    let mut sink =
        EncodedAudioSink::create(&out_path, SAMPLE_RATE_U32).expect("create encoded audio output");
    sink.write_stereo(&left, &right)
        .expect("encode stereo audio");
    let frames = sink.finalize().expect("finalize audio output");
    println!("Wrote {frames} stereo frames to {}", out_path.display());
}
