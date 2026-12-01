//! Offline composition rendering example using `tonalang::prelude::*`.
//!
//! Compiles and renders an arrangement with [`render_script`] and writes either a 16-bit PCM
//! `.wav` file or a lossless 16-bit `.flac` file (based on the output extension) with zero
//! external codec dependencies.

use std::path::PathBuf;

use tonalang::prelude::*;

pub const SCRIPT: &str = r#"
// ==============================================================================
// 🌅 SOLARIS: AFTERLIGHT
// Melodic Deep House & Progressive Melodic Techno (124 BPM, C Minor / Eb Major)
// ==============================================================================
bpm: 124
root: C2
scale: #minor

kick     = Drum(#kick, punch: 0.88, decay: 340ms)
clap     = Drum(#clap, decay: 150ms)
hats_c   = Drum(#hat_closed, brightness: 9000hz, decay: 45ms)
hats_o   = Drum(#hat_open, decay: 280ms)
perc     = Drum(#perc, decay: 110ms)

sub_bass = PolySynth(voices: 1, waveform: #sine, cutoff: 120hz, gain: 0.90)
pluck_bs = PolySynth(voices: 1, waveform: #saw, cutoff: 650hz, res: 0.45, decay: 220ms, sustain: 0.2)
pad_warm = PolySynth(voices: 6, waveform: #saw, cutoff: 950hz, attack: 150ms, decay: 900ms, sustain: 0.7)
lead_arp = PolySynth(voices: 4, waveform: #triangle, cutoff: 750hz, res: 0.50, decay: 240ms, sustain: 0.1)
bell_mel = PolySynth(voices: 4, waveform: #triangle, cutoff: 1800hz, decay: 400ms)

space    = Reverb(room: 0.82, mix: 0.28, decay: 2.4s)
echo     = Delay(time: 3/16, feedback: 0.42, mix: 0.25)
tape_sat = Distortion(drive: 0.20, mix: 0.35)

clap > space
hats_o > echo
perc > echo
pluck_bs > tape_sat
pad_warm > space
lead_arp > echo > space
bell_mel > echo > space

main_chords  = [Cm9:2bars Abmaj7:2bars Ebmaj7:2bars Bb:2bars]
sub_notes    = [C1:2bars Ab0:2bars Eb1:2bars Bb0:2bars]
bass_groove  = [C1 C1 _ C1  Ab0 Ab0 _ Ab0  Eb1 Eb1 _ Eb1  Bb0 Bb0 _ Bb0]
solar_arp    = [C3 Eb3 G3 Bb3  C4 Bb3 G3 Eb3  Ab2 C3 Eb3 G3  Ab3 G3 Eb3 C3  Eb3 G3 Bb3 D4  Eb4 D4 Bb3 G3  Bb2 D3 F3 Bb3  D4 Bb3 F3 D3]
melody_solo  = [G4 Bb4 C5 D5  C5 Bb4 G4 F4  G4 Eb4 F4 G4  Eb4 D4 C4 _]/4

kick_four = [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
clap_back = [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
hat_16    = [x x x x  x x x x  x x x x  x x x x]
hat_off   = [_ _ x _  _ _ x _  _ _ x _  _ _ x _]

#atmosphere 8bars transition: #riser {
    pad_warm main_chords
    sub_bass sub_notes
    lead_arp.cutoff = 550hz
    lead_arp (solar_arp[0..16])
}

#groove 8bars transition: #build {
    kick kick_four
    clap clap_back
    hats_c hat_16
    perc [x(5, 16)]
    sub_bass sub_notes
    pluck_bs bass_groove
    pad_warm main_chords
    lead_arp.cutoff = 900hz
    lead_arp solar_arp
    hats_c.hihat_fill(every: 4bars)
}

#rising 8bars transition: #riser {
    kick kick_four
    clap clap_back
    hats_c hat_16
    hats_o hat_off
    perc [x(7, 16)]
    pluck_bs bass_groove
    lead_arp.cutoff = 1400hz
    lead_arp solar_arp
    clap.fill_roll(every: 4bars, hits: 16)
}

#solar_drop 16bars transition: #wash_out {
    kick kick_four
    clap clap_back
    hats_c hat_16
    hats_o hat_off
    perc [x(9, 16)]
    sub_bass sub_notes
    pluck_bs bass_groove
    pad_warm main_chords
    lead_arp.cutoff = 2200hz
    lead_arp solar_arp
    bell_mel melody_solo
    lead_arp.dj_filter(from: -0.4, to: 0.0, dur: 16beats)
    clap.fill_roll(every: 8bars, hits: 16)
}

#breakdown 8bars transition: #wash_out {
    pad_warm main_chords
    pad_warm.underwater()
    bell_mel melody_solo
    space.freeze(dur: 4beats)
    last(4bars) {
        lead_arp.cutoff = 1100hz
        lead_arp solar_arp
        clap.fill_roll(every: 4bars, hits: 32)
        lead_arp.wash(dur: 8beats)
    }
}

#synth_solo 12bars {
    lead_arp.cutoff 500hz -> 5200hz over 32beats #exp
    sub_bass sub_notes
    kick kick_four
    hats_c hat_16
    lead_arp [Bb3->C4:2 _ _  Eb4->G4:4  G4 Bb4 C5 D5 C5 Bb4 G4 F4  C5:2 Bb4 _ G4:4 Eb4:2 F4:2 G4:8]
    pad_warm (main_chords.strum(25ms))
    last(1bar) {
        clap.fill_roll(every: 4bars, hits: 32)
        lead_arp.wash(dur: 4beats)
    }
}

#climax 16bars {
    kick kick_four
    clap clap_back
    hats_c hat_16
    hats_o hat_off
    sub_bass sub_notes
    pluck_bs bass_groove
    pad_warm main_chords
    lead_arp.cutoff = 2600hz
    lead_arp solar_arp
    bell_mel melody_solo
    hats_c.hihat_fill(every: 4bars)
    clap.fill_roll(every: 8bars, hits: 16)
}

song {
    #atmosphere
    #groove
    #rising
    #solar_drop
    #breakdown
    #synth_solo
    #climax
}
"#;

const DEFAULT_WAV_FILENAME: &str = "solaris_afterlight.wav";
const SAMPLE_RATE_HZ: f32 = 44_100.0;
const FLAC_EXTENSION: &str = "flac";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_path = std::env::args().nth(1).map_or_else(
        || std::env::temp_dir().join(DEFAULT_WAV_FILENAME),
        PathBuf::from,
    );
    let duration_seconds = std::env::args()
        .nth(2)
        .map(|raw| raw.parse::<f64>())
        .transpose()?;

    println!("Compiling and rendering 'SOLARIS: AFTERLIGHT' at {SAMPLE_RATE_HZ} Hz...");
    let audio = render_script(SCRIPT, SAMPLE_RATE_HZ, duration_seconds)?;

    let is_flac = out_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(FLAC_EXTENSION));
    let encoded = if is_flac {
        audio.to_flac16_bytes()?
    } else {
        audio.to_wav16_bytes()?
    };
    std::fs::write(&out_path, &encoded)?;

    println!(
        "Wrote {} stereo frames ({:.2}s @ {} BPM, peak {:.3}) to {}",
        audio.frames(),
        audio.duration_secs,
        audio.bpm,
        audio.peak_amplitude(),
        out_path.display()
    );
    Ok(())
}
