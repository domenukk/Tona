//! Extended genre sketch and cyber-jam preset compositions.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Extended genre sketch and cyber-jam preset compositions.
pub(super) fn extended_sketch_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "cyberpunk_synthwave_arp".to_string(),
            name: "Cyberpunk Synthwave Arp".to_string(),
            category: "Synthwave / Cyberpunk".to_string(),
            description: "High-octane analog arpeggiator driving through stereo delay and chorus.".to_string(),
            code: r#"// === Cyberpunk Synthwave Arp ===

use "stdlib/instruments/bass.tona"

bpm: 128
root: C2
scale: #minor
groove: #outrun
harmony [Cm9:2bars Abmaj7:2bars Fm9:2bars G7sus4:2bars]

arp_grid  = [1@0.76 3@0.64 5@0.72 8@0.68  5@0.7 3@0.62 5@0.68 3@0.64]
lead_step = [5@0.78 ~ 3@0.68 _  5@0.74 ~ 1@0.66 _  3@0.76 ~ 5@0.7 _  8@0.8 5@0.68 3@0.64 _]

macro filter = 0.5 {
    arp_filter.res: 0.08..0.36,
    chorus.mix: 0.16..0.48,
}
macro space = 0.5 {
    reverb.mix: 0.1..0.38,
    delay.mix: 0.1..0.38,
}
macro drive = 0.5 {
    drum_tape.mix: 0.16..0.48,
    tape.mix: 0.12..0.44,
}

kick = Drum(
    #kick,
    punch: 0.52,
    decay: 210ms,
    gain: 0.65,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.44,
    tone: 195hz,
    decay: 185ms,
    gain: 0.48,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 16.2khz,
    decay: 30ms,
    gain: 0.92,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 16.2khz,
    decay: 175ms,
    gain: 0.8,
    analog_drift: 0.16,
)
bass = SubBass(voices: 2, cutoff: 260hz, gain: 0.58)
lead_arp = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.36,
    unison: 0.58,
    detune: 0.14,
    spread: 0.62,
    cutoff: 15khz,
    res: 0.2,
    attack: 14ms,
    decay: 260ms,
    sustain: 0.66,
    release: 200ms,
    keyboard_pan: 0,
    gain: 0.61,
    slop: 0.22,
)
pad = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.45,
    unison: 0.72,
    detune: 0.16,
    spread: 0.72,
    cutoff: 15khz,
    attack: 30ms,
    decay: 640ms,
    sustain: 0.86,
    release: 480ms,
    keyboard_pan: 0,
    gain: 0.75,
    slop: 0.22,
)
lead = PolySynth(
    voices: 4,
    waveform: #saw,
    unison: 0.62,
    detune: 0.15,
    spread: 0.54,
    cutoff: 15khz,
    res: 0.18,
    attack: 10ms,
    decay: 340ms,
    sustain: 0.74,
    release: 220ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.22,
)
snare_verb = Reverb(
    mode: #plate,
    decay: 1.92s,
    er_level: 0.24,
    damp: 0.28,
    pre_delay: 14ms,
    mix: 0.26,
)
drum_comp = Compressor(
    thresh: -18db,
    ratio: 3.5,
    attack: 6ms,
    release: 55ms,
    makeup: 1.5db,
)
drum_tape = TapeEffect(
    drive: 0.28,
    tone: 18.8khz,
    flutter: 0.002,
    mix: 0.32,
    head_bump: 0.2,
)
hat_lpf  = LowPass(cutoff: 15.6khz, q: 0.707)
bass_hpf = HighPass(cutoff: 35hz, q: 0.707)
bass_sc = Compressor(
    thresh: -21db,
    ratio: 5.5,
    attack: 4ms,
    release: 90ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
arp_filter = LadderFilter(cutoff: 11khz, res: 0.22, drive: 1.2)
synth_hpf  = HighPass(cutoff: 200hz, q: 0.707)
chorus = Chorus(
    rate: 0.6hz,
    depth: 0.46,
    mix: 0.32,
    mode: #ensemble,
    warmth: 0.36,
)
delay = PingPongDelay(
    time: 3/16,
    feedback: 0.28,
    damp: 0.28,
    mix: 0.24,
)
reverb = Reverb(
    mode: #plate,
    decay: 2.04s,
    er_level: 0.24,
    damp: 0.26,
    pre_delay: 16ms,
    mix: 0.24,
)
synth_sc = Compressor(
    thresh: -19db,
    ratio: 4,
    attack: 5ms,
    release: 88ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
eq = Eq(
    low_freq: 95hz,
    low: -2.2db,
    peak1_freq: 350hz,
    peak1_gain: -3db,
    peak1_q: 0.9,
    peak2_freq: 4.4khz,
    peak2_gain: 2.6db,
    peak2_q: 0.9,
    high_freq: 7khz,
    high: 6.6db,
)
imager = StereoImager(width: 1.36, haas_ms: 0ms, freq_width: 0)
comp = Compressor(
    thresh: -18db,
    ratio: 3,
    attack: 8ms,
    release: 55ms,
    makeup: 2db,
    sidechain_hpf: 130hz,
)
tape = TapeEffect(
    drive: 0.24,
    tone: 18.8khz,
    flutter: 0.002,
    mix: 0.28,
    head_bump: 0.2,
)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 1.6db,
    limiter_ceiling: -1.4db,
    maximizer_ceiling: -1.4db,
)

kick -> drum_comp
kick -> bass_sc.sidechain
kick -> synth_sc.sidechain
snare -> snare_verb -> drum_comp
hat_c -> hat_lpf
hat_o -> hat_lpf
hat_lpf -> drum_comp
drum_comp -> drum_tape -> sub_mono
bass -> bass_hpf -> bass_sc -> sub_mono
lead_arp -> synth_hpf -> arp_filter -> chorus -> delay -> reverb -> synth_sc
pad -> synth_hpf -> chorus -> delay -> reverb -> synth_sc
lead -> synth_hpf -> chorus -> delay -> reverb -> synth_sc
synth_sc -> sub_mono
sub_mono -> eq -> imager -> comp -> tape

#neon_ignition 8bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _].vel(0.82)
    hat_c [x@0.4 o _ o  x@0.4 o _ o  x@0.4 o _ o  x@0.44 o _ o].vel(0.62)
    bass.follow(harmony, [1@0.82 1@0.64 8@0.74 1@0.62  1@0.8 1@0.64 8@0.72 1@0.62]/8)
    lead_arp.follow(harmony, (arp_grid / 8)).vel(0.72)
    pad   harmony
    pad.vel(0.66)
    arp_filter.cutoff 12.5khz -> 15.5khz over 8bars
}
#overdrive_arp 8bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _].vel(0.92)
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _].vel(0.84)
    hat_c [x@0.42 o _ o  x@0.42 o _ o  x@0.42 o _ o  x@0.46 o _ o].vel(0.72)
    hat_o [_ _ x@0.54 _  _ _ x@0.56 _  _ _ x@0.54 _  _ _ x@0.58 _].vel(0.66)
    bass.follow(harmony, [1@0.9 1@0.68 8@0.8 1@0.66  1@0.88 1@0.68 8@0.78 1@0.66]/8)
    lead_arp.follow(harmony, arp_grid).vel(0.74)
    pad   harmony
    pad.vel(0.72)
    arp_filter.cutoff 10khz -> 12khz over 8bars
}
#midnight_apex 8bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x@0.68 _].vel(0.98)
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o].vel(0.9)
    hat_c [x@0.44 o _ o  x@0.44 o _ o  x@0.44 o _ o  x@0.48 o _ o].vel(0.76)
    hat_o [_ _ x@0.58 _  _ _ x@0.6 _  _ _ x@0.58 _  _ _ x@0.62 _].vel(0.72)
    bass.follow(harmony, [1@0.95 1@0.72 8@0.86 1@0.7  1@0.92 1@0.72 8@0.84 1@0.7]/8)
    lead_arp.follow(harmony, arp_grid.reverse()).vel(0.76)
    pad   harmony
    pad.vel(0.76)
    lead.follow(harmony, (lead_step / 8)).vel(0.76)
    arp_filter.cutoff 11khz -> 13.5khz over 8bars
}

song {
    #neon_ignition
    #overdrive_arp
    #midnight_apex
}
"#.to_string(),
        },
        TonaPreset {
            id: "titan_protocol".to_string(),
            name: "Titan Protocol".to_string(),
            category: "Peak-Time Techno / Electro".to_string(),
            description: "Peak-time D Phrygian techno with triplet arps, acid bass, and snare builds.".to_string(),
            code: r#"// TITAN PROTOCOL (134 BPM, D Phrygian Peak-Time Techno)

use "stdlib/instruments/bass.tona"

bpm: 134
root: D1
scale: #phrygian
harmony [Dm:2bars Ebmaj7:2bars Bb:2bars Gm:2bars] * 2

motif_drop = [D2@0.88 D2@0.64 F2@0.84 D2@0.62  Eb2@0.86 D2@0.68 A1@0.8 C2@0.72  D2@0.88 F2@0.76 G2@0.84 Bb2@0.74  A2@0.82 G2@0.72 F2@0.78 Eb2@0.7]
arp_motif  = [D4 F4 A4 Bb4  A4 F4]
fn groove_main() {
    kick.four().vel(0.94)
    clap [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _].vel(0.84)
    hat_c [x@0.4 o _ o  x@0.4 o _ o  x@0.4 o _ o  x@0.44 o _ o].vel(0.72)
    hat_o [_ _ x@0.56 _  _ _ x@0.58 _  _ _ x@0.56 _  _ _ x@0.6 _].vel(0.68)
    perc_metal [x(7, 16, 1)].vel(0.64)
}

macro filter = 0.5 {
    acid_303.res: 0.14..0.46,
    acid_filter.res: 0.1..0.38,
}
macro space = 0.5 {
    reverb.mix: 0.06..0.3,
    delay.mix: 0.04..0.28,
}
macro drive = 0.5 {
    drum_tape.mix: 0.08..0.32,
    warm_tape.mix: 0.06..0.26,
}

kick = Drum(
    #kick,
    punch: 0.84,
    decay: 220ms,
    gain: 0.76,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.5,
    tone: 200hz,
    decay: 135ms,
    gain: 0.78,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.58,
    decay: 145ms,
    gain: 0.78,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 16.2khz,
    decay: 28ms,
    gain: 1.08,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 16.2khz,
    decay: 175ms,
    gain: 0.94,
    analog_drift: 0.16,
)
perc_metal = Drum(
    #perc,
    punch: 0.56,
    decay: 72ms,
    gain: 0.66,
    analog_drift: 0.16,
)
sub_bass = SubBass(voices: 2, cutoff: 260hz, gain: 0.56)
acid_303 = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.34,
    unison: 0.42,
    detune: 0.08,
    spread: 0.46,
    cutoff: 7.5khz,
    res: 0.3,
    filter_env_amount: 10semitones,
    attack: 10ms,
    decay: 210ms,
    sustain: 0.5,
    release: 140ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.08,
)
arp_lead = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.38,
    unison: 0.58,
    detune: 0.09,
    spread: 0.58,
    cutoff: 11.5khz,
    res: 0.18,
    attack: 10ms,
    decay: 240ms,
    sustain: 0.52,
    release: 160ms,
    keyboard_pan: 0,
    gain: 0.4,
    slop: 0.08,
)
lush_pad = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.42,
    unison: 0.68,
    detune: 0.09,
    spread: 0.48,
    cutoff: 14khz,
    attack: 45ms,
    decay: 680ms,
    sustain: 0.82,
    release: 520ms,
    keyboard_pan: 0,
    gain: 0.58,
    slop: 0.08,
)
hat_lpf = LowPass(cutoff: 15.8khz, q: 0.707)
drum_comp = Compressor(
    thresh: -18db,
    ratio: 3.5,
    attack: 6ms,
    release: 60ms,
    makeup: 1.5db,
    detection_mode: #rms,
)
drum_tape = TapeEffect(
    drive: 0.2,
    tone: 18.5khz,
    flutter: 0.002,
    mix: 0.2,
    head_bump: 0.15,
)
sub_hpf = HighPass(cutoff: 34hz, q: 0.707)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5.5,
    attack: 4ms,
    release: 95ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
synth_hpf   = HighPass(cutoff: 205hz, q: 0.707)
acid_filter = LadderFilter(cutoff: 7.8khz, res: 0.24, drive: 1.2)
chorus = Chorus(
    rate: 0.52hz,
    depth: 0.32,
    mix: 0.22,
    mode: #ensemble,
    warmth: 0.08,
)
delay = PingPongDelay(
    time: 3/16,
    feedback: 0.22,
    damp: 0.14,
    mix: 0.16,
)
reverb = Reverb(
    mode: #plate,
    decay: 1.85s,
    er_level: 0.24,
    damp: 0.16,
    pre_delay: 16ms,
    mix: 0.18,
)
sidechain = Compressor(
    thresh: -19db,
    ratio: 4,
    attack: 5ms,
    release: 90ms,
    makeup: 0.5db,
    detection_mode: #rms,
    sidechain_hpf: 30hz,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -2db,
    peak1_freq: 350hz,
    peak1_gain: -2.4db,
    peak1_q: 0.9,
    peak2_freq: 4.2khz,
    peak2_gain: 2.2db,
    peak2_q: 0.9,
    high_freq: 7.5khz,
    high: 6.2db,
)
master_width = StereoImager(width: 1.18, haas_ms: 0ms, freq_width: 0)
warm_tape = TapeEffect(
    drive: 0.16,
    tone: 18.8khz,
    flutter: 0.001,
    mix: 0.16,
    head_bump: 0.15,
)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.4db, maximizer_ceiling: -1.4db)

kick -> drum_comp
kick -> sub_sc.sidechain
kick -> sidechain.sidechain
snare -> reverb -> drum_comp
clap -> reverb -> drum_comp
hat_c -> hat_lpf
hat_o -> hat_lpf
hat_lpf -> drum_comp
perc_metal -> delay -> drum_comp
drum_comp -> drum_tape -> sub_mono
sub_bass -> sub_hpf -> sub_sc -> sub_mono
acid_303 -> acid_filter -> chorus -> delay -> sidechain
arp_lead -> synth_hpf -> chorus -> delay -> reverb -> sidechain
lush_pad -> synth_hpf -> chorus -> delay -> reverb -> sidechain
sidechain -> sub_mono
sub_mono -> master_eq -> master_width -> warm_tape

#intro 8bars {
    harmony  [Dm:2bars Ebmaj7:2bars Bb:2bars Gm:2bars]
    kick     [X _ _ _  X _ _ _  X _ _ _  X _ _ _].vel(0.8)
    hat_c    [x@0.52 o _ o  x@0.52 o _ o  x@0.52 o _ o  x@0.56 o _ o].vel(0.8)
    hat_o    [_ _ x@0.5 _  _ _ x@0.52 _  _ _ x@0.5 _  _ _ x@0.54 _].vel(0.62)
    sub_bass.follow(harmony, [1@0.8 1@0.54 1@0.74 1@0.54]/4)
    lush_pad harmony
    lush_pad.vel(0.68)
    lush_pad.cutoff 11khz -> 13.5khz over 8bars
}
#acid_build 8bars {
    harmony    [Dm:2bars Ebmaj7:2bars Bb:2bars Gm:2bars]
    kick       [X _ _ _  X _ _ _  X _ _ _  X _ _ _].vel(0.88)
    hat_c      [x@0.46 o _ o  x@0.46 o _ o  x@0.46 o _ o  x@0.5 o _ o].vel(0.78)
    perc_metal [x(5, 16, 1)].vel(0.6)
    sub_bass.follow(harmony, [1@0.86 1@0.58 1@0.8 1@0.58]/4)
    acid_303   (motif_drop * 8).vel(0.74)
    lush_pad   harmony
    lush_pad.vel(0.7)
    acid_filter.cutoff 3.2khz -> 6.4khz over 8bars
    at(6bars, dur: 2bars) {
        snare [ x@0.5 _ x@0.58 _  x@0.64 _ x@0.7 _  x@0.76 x@0.8 x@0.84 x@0.88  X _ _ _
              | X     X X      X  X      X _     _  _      _     _      _       _ _ _ _ ]
    }
}
#drop_a 16bars {
    groove_main()
    sub_bass.follow(harmony, [1@0.94 1@0.62 1@0.88 1@0.62]/4)
    acid_303 (motif_drop * 16).vel(0.84)
    arp_lead (arp_motif / 8t * 8).vel(0.74)
    lush_pad harmony
    lush_pad.vel(0.74)
    arp_lead.cutoff 5.2khz -> 7.6khz over 16bars
}
#breakdown 8bars {
    harmony  [Dm:2bars Ebmaj7:2bars Bb:2bars Gm:2bars]
    lush_pad harmony
    lush_pad.vel(0.68)
    arp_lead (arp_motif / 8t * 4).vel(0.64)
    acid_303 (motif_drop * 8).vel(0.64)
    acid_filter.cutoff 3khz -> 6.8khz over 8bars
    at(6bars, dur: 2bars) {
        snare [ x@0.52 _ x@0.6 _  x@0.66 _ x@0.72 _  x@0.78 x@0.82 x@0.86 x@0.9  X _ _ _
              | X      X X     X  X      X _      _  _      _      _      _      _ _ _ _ ]
    }
}
#climax 16bars {
    groove_main()
    sub_bass.follow(harmony, [1@0.96 1@0.64 1@0.9 1@0.64]/4)
    acid_303 (motif_drop * 16).vel(0.88)
    arp_lead.arp(
        harmony,
        1/8t,
        mode: #updown,
        octaves: 2,
    )
        .vel(0.76)
    lush_pad harmony
    lush_pad.vel(0.76)
    arp_lead.cutoff 5.8khz -> 8.2khz over 16bars
}
#outro 8bars {
    harmony  [Dm:4bars Ebmaj7:4bars]
    kick.four().vel(0.8)
    hat_o    [_ _ x@0.48 _  _ _ x@0.5 _  _ _ x@0.48 _  _ _ x@0.5 _].vel(0.56)
    sub_bass.follow(harmony, [1@0.8 1@0.52 1@0.74 1@0.52]/4)
    lush_pad harmony
    lush_pad.vel(0.6)
    lush_pad.cutoff 6khz -> 2.8khz over 8bars
}

song {
    #intro
    #acid_build
    #drop_a
    #breakdown
    #climax
    #outro
}
"#.to_string(),
        },
        TonaPreset {
            id: "pocket_sequencer_cyber_jam".to_string(),
            name: "Cybernetic Electro Live Jam".to_string(),
            category: "Live Performance / Electro".to_string(),
            description: "Live F# Dorian electro groove with filter sweeps, stutters, and scale arps.".to_string(),
            code: r#"// =========================================================================
// CYBERNETIC ELECTRO LIVE JAM (138 BPM, F# Dorian)
// Multi-Layer Synths, FM Crystal, LFO Modulation & Filter Sweeps
// =========================================================================

use "stdlib/instruments/bass.tona"

bpm: 138
root: F#1
scale: #dorian
harmony [F#m9:2bars Amaj7:2bars Bm9:2bars C#m7:2bars] * 2

kick_glitch  = [X _ _ _  x@0.82 _ x@0.58 _  X _ _ _  x@0.84 _ x@0.54 _]
snare_off    = [_ _ _ _  X _ _ o  _ _ _ _  X _ _ o]
hat_glitch   = [x@0.4 o _ _  x@0.4 _ _ o  x@0.4 o _ _  x@0.42 _ _ o]
hat_open_acc = [_ _ x@0.54 _  _ _ x@0.56 _  _ _ x@0.54 _  _ _ x@0.58 _]
perc_stutter = [_ _ _ x@0.42  _ x@0.38 _ _  _ _ _ x@0.42  _ x@0.38 _ _]
clap_accent  = [_ _ _ _  x@0.74 _ _ _  _ _ _ _  x@0.72 _ _ _]
bass_step    = [1@0.86 8@0.58 3@0.74 8@0.54  5@0.8 8@0.56 7@0.72 5@0.62]
arp_grid     = [1@0.78 3@0.66 5@0.74 8@0.7  5@0.72 3@0.64 5@0.7 8@0.68  1@0.78 3@0.66 5@0.74 7@0.7  8@0.76 7@0.68 5@0.7 3@0.64]
lead_step    = [5@0.78 ~ 3@0.68 _  5@0.74 ~ 1@0.66 _  3@0.76 ~ 5@0.7 _  8@0.8 5@0.68 3@0.64 _]

macro filter = 0.5 {
    bass_filter.res: 0.1..0.38,
    lead_chorus.mix: 0.16..0.48,
}
macro space = 0.5 {
    lead_verb.mix: 0.1..0.38,
    lead_delay.mix: 0.08..0.36,
}
macro drive = 0.5 {
    drum_tape.mix: 0.16..0.48,
    master_tape.mix: 0.12..0.44,
}

kick = Drum(
    #kick,
    punch: 0.72,
    decay: 195ms,
    gain: 0.74,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.36,
    tone: 205hz,
    decay: 135ms,
    gain: 0.7,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 16.4khz,
    decay: 28ms,
    gain: 0.86,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 16.4khz,
    decay: 175ms,
    gain: 0.76,
    analog_drift: 0.16,
)
perc = Drum(
    #perc,
    punch: 0.54,
    brightness: 7.5khz,
    decay: 58ms,
    gain: 0.6,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.42,
    decay: 135ms,
    gain: 0.58,
    analog_drift: 0.16,
)

sub = SubBass(voices: 2, cutoff: 260hz, gain: 0.56)
bass = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.44,
    cutoff: 3.6khz,
    res: 0.24,
    attack: 10ms,
    decay: 220ms,
    sustain: 0.58,
    release: 120ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.22,
)
lead = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.42,
    unison: 0.6,
    osc_detune: 0.14,
    spread: 0.54,
    cutoff: 16.5khz,
    res: 0.16,
    attack: 10ms,
    decay: 320ms,
    sustain: 0.72,
    release: 210ms,
    keyboard_pan: 0,
    gain: 0.52,
    slop: 0.22,
)
pad = PolySynth(
    voices: 12,
    waveform: #pad,
    osc2: #saw,
    osc_mix: 0.46,
    unison: 0.68,
    osc_detune: 0.16,
    spread: 0.68,
    cutoff: 16.5khz,
    attack: 55ms,
    decay: 780ms,
    sustain: 0.84,
    release: 560ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.22,
)
pluck = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.38,
    unison: 0.56,
    osc_detune: 0.13,
    spread: 0.6,
    cutoff: 16.5khz,
    res: 0.14,
    attack: 14ms,
    decay: 260ms,
    sustain: 0.64,
    release: 210ms,
    keyboard_pan: 0,
    gain: 0.5,
    slop: 0.22,
)
fm_crystal = Fm(
    algo: #bell,
    op1_ratio: 1,
    op2_ratio: 2,
    op3_ratio: 3,
    op4_ratio: 4,
    op1_level: 0.78,
    op2_level: 0.54,
    op3_level: 0.34,
    op4_level: 0.2,
    index: 0.74,
    cutoff: 14.5khz,
)

snare_verb = Reverb(
    mode: #plate,
    decay: 1.71s,
    er_level: 0.24,
    damp: 0.28,
    pre_delay: 14ms,
    mix: 0.2,
)
hat_hpf = HighPass(cutoff: 650hz, q: 0.707)
drum_comp = Compressor(
    thresh: -18db,
    ratio: 3.5,
    attack: 6ms,
    release: 50ms,
    makeup: 1.5db,
)
drum_tape = TapeEffect(
    drive: 0.28,
    tone: 18.8khz,
    flutter: 0.002,
    mix: 0.32,
    head_bump: 0.2,
)
hat_lpf = LowPass(cutoff: 16.2khz, q: 0.707)

bass_filter = LadderFilter(cutoff: 3.4khz, res: 0.24, drive: 1.25)
bass_demask = SpectralDemask(amount: 0.55)
bass_sc = Compressor(
    thresh: -21db,
    ratio: 5.5,
    attack: 4ms,
    release: 88ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)

synth_hpf = HighPass(cutoff: 205hz, q: 0.707)
lead_chorus = Chorus(
    rate: 0.6hz,
    depth: 0.44,
    mix: 0.32,
    mode: #ensemble,
    warmth: 0.36,
)
lead_delay = PingPongDelay(
    time: 3/16,
    feedback: 0.26,
    damp: 0.28,
    mix: 0.22,
)
lead_verb = Reverb(
    mode: #plate,
    decay: 2s,
    er_level: 0.24,
    damp: 0.26,
    pre_delay: 16ms,
    mix: 0.24,
)
synth_filter = LadderFilter(cutoff: 16khz, res: 0.12, drive: 1.05)
synth_sc = Compressor(
    thresh: -19db,
    ratio: 4,
    attack: 5ms,
    release: 85ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)

bass_lfo = Lfo(rate: 0.16hz, depth: 0.14, shape: #sine)
lead_lfo = Lfo(rate: 0.22hz, depth: 0.12, shape: #sine)
pad_lfo  = Lfo(rate: 0.12hz, depth: 0.12, shape: #triangle)

sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -2.4db,
    peak1_freq: 480hz,
    peak1_gain: -3.6db,
    peak1_q: 0.85,
    peak2_freq: 4.2khz,
    peak2_gain: 3.2db,
    peak2_q: 0.85,
    high_freq: 7khz,
    high: 6.4db,
)
master_width = StereoImager(width: 1.36, haas_ms: 0ms, freq_width: 0)
master_tape = TapeEffect(
    drive: 0.24,
    tone: 18.8khz,
    flutter: 0.002,
    mix: 0.28,
    head_bump: 0.2,
)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.4db, maximizer_ceiling: -1.4db)

kick -> bass_demask.sidechain
kick -> bass_sc.sidechain
kick -> synth_sc.sidechain

kick -> drum_comp
snare -> snare_verb -> drum_comp
clap -> snare_verb
perc -> hat_hpf
hat_c -> hat_hpf
hat_o -> hat_hpf
hat_hpf -> hat_lpf -> drum_comp
drum_comp -> drum_tape -> sub_mono

sub -> bass_demask
bass -> bass_filter -> bass_demask
bass_demask -> bass_sc -> sub_mono

lead -> synth_hpf -> lead_chorus -> lead_delay -> lead_verb -> synth_filter
pad -> synth_hpf -> lead_chorus -> lead_delay -> lead_verb -> synth_filter
fm_crystal -> synth_hpf -> lead_delay -> lead_verb -> synth_filter
pluck -> synth_hpf -> lead_chorus -> lead_delay -> synth_filter
synth_filter -> synth_sc -> sub_mono

sub_mono -> master_eq -> master_width -> master_tape

bass_lfo -> bass.cutoff
lead_lfo -> lead.cutoff
pad_lfo -> pad.cutoff

#cyber_intro 8bars {
    harmony [F#m9:2bars Amaj7:2bars Bm9:2bars C#m7:2bars]
    kick  kick_glitch.vel(0.78)
    hat_c hat_glitch.vel(0.76)
    sub.follow(harmony, [1@0.8 1@0.54 1@0.74 1@0.54]/4)
    pad   harmony
    pad.vel(0.66)
    pluck.follow(harmony, (arp_grid / 8)).vel(0.66)
    synth_filter.cutoff 14khz -> 17khz over 8bars
}

#groove_assembly 8bars {
    harmony    [F#m9:2bars Amaj7:2bars Bm9:2bars C#m7:2bars]
    kick       kick_glitch.vel(0.88)
    snare      snare_off.vel(0.82)
    hat_c      hat_glitch.vel(0.68)
    hat_o      hat_open_acc.vel(0.62)
    clap       clap_accent.vel(0.72)
    sub.follow(harmony, [1@0.88 1@0.58 1@0.82 1@0.58]/4)
    bass.follow(harmony, (bass_step / 8)).vel(0.72)
    pluck.follow(harmony, (arp_grid / 8)).vel(0.68)
    fm_crystal harmony
    fm_crystal.vel(0.54)
    pad        harmony
    pad.vel(0.68)
    bass_filter.cutoff 2.2khz -> 3.6khz over 8bars
    synth_filter.cutoff 13.5khz -> 16khz over 8bars
}

#neon_drop 16bars {
    kick       kick_glitch.vel(0.96)
    snare      snare_off.vel(0.88)
    hat_c      hat_glitch.vel(0.76)
    hat_o      hat_open_acc.vel(0.7)
    perc       perc_stutter.vel(0.64)
    clap       clap_accent.vel(0.8)
    sub.follow(harmony, [1@0.94 1@0.62 1@0.88 1@0.62]/4)
    bass.follow(harmony, (bass_step / 8)).vel(0.82)
    pluck.follow(harmony, (arp_grid / 8)).vel(0.72)
    fm_crystal harmony
    fm_crystal.vel(0.58)
    pad        harmony
    pad.vel(0.72)
    lead.follow(harmony, (lead_step / 8)).vel(0.76)
    bass_filter.cutoff 2.8khz -> 4.4khz over 16bars
    synth_filter.cutoff 14.5khz -> 16.5khz over 16bars
}

#void_breakdown 8bars {
    harmony    [F#m9:2bars Amaj7:2bars Bm9:2bars C#m7:2bars]
    pad        harmony
    pad.vel(0.68)
    fm_crystal harmony
    fm_crystal.vel(0.54)
    pluck.follow(harmony, (arp_grid.reverse() / 8)).vel(0.66)
    bass.follow(harmony, (bass_step / 8)).vel(0.62)
    synth_filter.cutoff 14.5khz -> 9.5khz over 4bars -> 14khz over 4bars
    at(6bars, dur: 2bars) {
        snare [ x@0.52 _ x@0.6 _  x@0.66 _ x@0.72 _  x@0.78 x@0.82 x@0.86 x@0.9  X _ _ _
              | X      X X     X  X      X _      _  _      _      _      _      _ _ _ _ ]
    }
}

#final_apex 16bars {
    kick       kick_glitch.vel(0.98)
    snare      snare_off.vel(0.92)
    hat_c      hat_glitch.vel(0.78)
    hat_o      hat_open_acc.vel(0.74)
    perc       perc_stutter.vel(0.68)
    clap       clap_accent.vel(0.84)
    sub.follow(harmony, [1@0.96 1@0.64 1@0.9 1@0.64]/4)
    bass.follow(harmony, (bass_step / 8)).vel(0.86)
    pluck.follow(harmony, (arp_grid.reverse() / 8)).vel(0.74)
    fm_crystal harmony
    fm_crystal.vel(0.6)
    pad        harmony
    pad.vel(0.74)
    lead.follow(harmony, (lead_step / 8)).vel(0.8)
    bass_filter.cutoff 3.2khz -> 4.8khz over 16bars
    synth_filter.cutoff 14.5khz -> 16.5khz over 16bars
}

song {
    #cyber_intro
    #groove_assembly
    #neon_drop
    #void_breakdown
    #final_apex
}
"#.to_string(),
        },
    ]
}
