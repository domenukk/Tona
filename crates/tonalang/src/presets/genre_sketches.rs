//! Core genre sketch preset compositions.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Core genre sketch preset compositions.
pub(super) fn genre_sketch_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "ambient_lydian_drift".to_string(),
            name: "Ambient Lydian Drift".to_string(),
            category: "Ambient / Cinematic".to_string(),
            description: "Ethereal F Lydian pad textures with slow LFO sweeps and shimmer delay."
                .to_string(),
            code: r#"// === Ambient Lydian Drift ===

use "stdlib/instruments/pads.tona"

bpm: 72
root: F3
scale: #lydian
harmony [<F3 A3 C4 E4>:2bars <G3 B3 D4 F#4>:2bars] * 2

shimmer_step = [8@0.64 10@0.56 12@0.6 14@0.56  12@0.58 10@0.52 12@0.56 10@0.5]

macro filter = 0.5 {
    pad_chorus.mix: 0.08..0.32,
    shimmer_reverb.mix: 0.14..0.38,
}
macro space = 0.5 {
    pad_delay.mix: 0.06..0.22,
    shimmer.fm_amount: 0.12..0.38,
}
macro warmth = 0.5 {
    tape.mix: 0.04..0.2,
    tape.drive: 0.06..0.22,
}

pad = PolySynth(
    voices: 8,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.35,
    unison: 0.76,
    detune: 0.08,
    spread: 0.52,
    cutoff: 16.5khz,
    res: 0.12,
    attack: 220ms,
    decay: 1.2s,
    sustain: 0.86,
    release: 1.2s,
    keyboard_pan: 0,
    gain: 0.19,
    slop: 0.08,
)
shimmer = PolySynth(
    voices: 6,
    waveform: #supersaw,
    osc2: #pulse,
    osc_mix: 0.38,
    osc_sync: 0.38,
    fm_amount: 0.3,
    unison: 0.72,
    detune: 0.08,
    spread: 0.48,
    cutoff: 17.5khz,
    res: 0.08,
    attack: 55ms,
    decay: 850ms,
    sustain: 0.72,
    release: 850ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.08,
)
air_texture = GlassPad(gain: 0.46)
drift_lfo   = Lfo(rate: 0.14hz, depth: 0.06, shape: #sine)
pad_hpf     = HighPass(cutoff: 175hz, q: 0.707)
pad_filter  = LadderFilter(cutoff: 17.5khz, res: 0.1)
pad_chorus = Chorus(
    rate: 0.46hz,
    depth: 0.28,
    mix: 0.2,
    mode: #ensemble,
    warmth: 0.06,
)
pad_delay = PingPongDelay(
    time: 375ms,
    feedback: 0.22,
    damp: 0.08,
    mix: 0.14,
)
pad_reverb = Reverb(
    mode: #hall,
    decay: 2.2s,
    er_level: 0.24,
    damp: 0.1,
    pre_delay: 24ms,
    mix: 0.22,
)
shimmer_reverb = Reverb(
    mode: #hall,
    decay: 2.4s,
    er_level: 0.24,
    damp: 0.08,
    pre_delay: 22ms,
    shimmer: 0.48,
    mix: 0.26,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -1.8db,
    peak1_freq: 340hz,
    peak1_gain: -3.5db,
    peak1_q: 0.9,
    peak2_freq: 4.5khz,
    peak2_gain: 4.4db,
    peak2_q: 0.9,
    high_freq: 6.4khz,
    high: 8.6db,
)
imager = StereoImager(width: 1.24, haas_ms: 0ms, freq_width: 0.3)
tape = TapeEffect(
    drive: 0.14,
    tone: 19khz,
    flutter: 0.001,
    mix: 0.12,
    head_bump: 0.12,
)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 3db,
    limiter_ceiling: -1.5db,
    maximizer_ceiling: -1.5db,
)

pad -> pad_hpf -> pad_filter -> pad_chorus -> pad_delay -> pad_reverb -> sub_mono
shimmer -> pad_hpf -> shimmer_reverb -> pad_delay
air_texture -> pad_hpf -> shimmer_reverb
sub_mono -> master_eq -> imager -> tape
drift_lfo -> pad.cutoff

#opening_drift 8bars {
    harmony     [<F3 A3 C4 E4>:2bars <G3 B3 D4 F#4>:2bars] * 2
    pad         harmony
    pad.vel(0.68)
    air_texture harmony
    air_texture.vel(0.62)
    shimmer.follow(harmony, (shimmer_step / 4)).vel(0.72)
    pad_filter.cutoff 15khz -> 17.5khz over 8bars
}
#expanding_space 8bars {
    harmony     [<A3 C4 E4 G4>:2bars <E3 G3 B3 D4>:2bars] * 2
    pad         harmony
    pad.vel(0.74)
    shimmer.follow(harmony, (shimmer_step / 4)).vel(0.76)
    air_texture harmony
    air_texture.vel(0.72)
    pad_filter.cutoff 15khz -> 17.5khz over 8bars
    pad_reverb.mix 0.24 -> 0.32 over 8bars
}
#deep_lydian 8bars {
    harmony     [<D3 F3 A3 C4>:2bars <F3 A3 C4 E4>:2bars] * 2
    pad harmony
    pad.vel(0.64)
    air_texture harmony
    air_texture.vel(0.6)
    shimmer.follow(harmony, (shimmer_step / 4)).vel(0.68)
    pad_filter.cutoff 16.5khz -> 14khz over 8bars
    pad_reverb.mix 0.32 -> 0.24 over 8bars
}

song {
    #opening_drift
    #expanding_space
    #deep_lydian
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "polyrhythmic_acid_303".to_string(),
            name: "Polyrhythmic Acid".to_string(),
            category: "Acid / Polymeter".to_string(),
            description: "7-step resonant acid bassline modulating over a 4/4 Euclidean rhythm."
                .to_string(),
            code: r#"// === Polyrhythmic Acid ===

use "stdlib/instruments/bass.tona"

bpm: 136
root: D2
scale: #dorian

acid_7step = [D2@0.92 D3@0.72 F2@0.86 A2@0.78  C3@0.88 D3@0.74 G2@0.8]
acid_7peak = [D2@0.95 F2@0.82 A2@0.9 C3@0.84  D3@0.92 A2@0.78 F2@0.82]
dub_chords = [Dm9:2bars Cmaj7:2bars Bm7b5:2bars Gm9:2bars]

macro filter = 0.5 {
    acid303.res: 0.08..0.24,
    distortion.mix: 0.08..0.36,
}
macro space = 0.5 {
    reverb.mix: 0.06..0.3,
    delay.mix: 0.04..0.28,
}
macro drive = 0.5 {
    drum_tape.mix: 0.08..0.32,
    distortion.drive: 0.1..0.38,
}

kick = Drum(
    #kick,
    punch: 0.68,
    decay: 210ms,
    gain: 0.72,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.62,
    decay: 145ms,
    gain: 0.78,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 15.8khz,
    decay: 30ms,
    gain: 1.06,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 15.8khz,
    decay: 170ms,
    gain: 0.9,
    analog_drift: 0.16,
)
rim = Drum(
    #perc,
    punch: 0.52,
    decay: 68ms,
    gain: 0.62,
    analog_drift: 0.16,
)
sub_bass = SubBass(voices: 2, cutoff: 260hz, gain: 0.54)
acid303 = PolySynth(
    voices: 8,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.36,
    unison: 0.44,
    detune: 0.08,
    spread: 0.48,
    cutoff: 5.2khz,
    res: 0.16,
    filter_env_amount: 6semitones,
    attack: 16ms,
    decay: 240ms,
    sustain: 0.62,
    release: 180ms,
    keyboard_pan: 0,
    gain: 0.46,
    slop: 0.08,
)
dub_pad = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.42,
    unison: 0.68,
    detune: 0.09,
    spread: 0.48,
    cutoff: 14.5khz,
    res: 0.16,
    attack: 14ms,
    decay: 360ms,
    sustain: 0.64,
    release: 260ms,
    keyboard_pan: 0,
    gain: 0.68,
    slop: 0.08,
)
drum_comp = Compressor(
    thresh: -18db,
    ratio: 3.5,
    attack: 6ms,
    release: 55ms,
    makeup: 1.5db,
)
drum_tape = TapeEffect(
    drive: 0.2,
    tone: 18.8khz,
    flutter: 0.002,
    mix: 0.2,
    head_bump: 0.15,
)
hat_lpf = LowPass(cutoff: 15.2khz, q: 0.707)
sub_hpf = HighPass(cutoff: 34hz, q: 0.707)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5.5,
    attack: 4ms,
    release: 90ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
acid_filter = LadderFilter(cutoff: 5.8khz, res: 0.14, drive: 1.05)
distortion = TapeEffect(
    drive: 0.24,
    tone: 18khz,
    flutter: 0.002,
    mix: 0.22,
    head_bump: 0.15,
)
delay = PingPongDelay(
    time: 3/16,
    feedback: 0.22,
    damp: 0.14,
    mix: 0.16,
)
chorus = Chorus(
    rate: 0.52hz,
    depth: 0.32,
    mix: 0.22,
    mode: #ensemble,
    warmth: 0.08,
)
reverb = Reverb(
    mode: #plate,
    decay: 1.85s,
    er_level: 0.24,
    damp: 0.16,
    pre_delay: 16ms,
    mix: 0.18,
)
stab_hpf = HighPass(cutoff: 210hz, q: 0.707)
synth_sc = Compressor(
    thresh: -19db,
    ratio: 4,
    attack: 5ms,
    release: 85ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)
acid_lfo = Lfo(rate: 0.22hz, depth: 0.08, shape: #sine)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
eq = Eq(
    low_freq: 95hz,
    low: -2.2db,
    peak1_freq: 350hz,
    peak1_gain: -2.6db,
    peak1_q: 0.9,
    peak2_freq: 4.2khz,
    peak2_gain: 1.8db,
    peak2_q: 0.9,
    high_freq: 7.8khz,
    high: 5.2db,
)
imager = StereoImager(width: 1.12, haas_ms: 0ms, freq_width: 0)
comp = Compressor(
    thresh: -18db,
    ratio: 3,
    attack: 8ms,
    release: 55ms,
    makeup: 2db,
    sidechain_hpf: 130hz,
)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.4db, maximizer_ceiling: -1.4db)

kick -> drum_comp
kick -> sub_sc.sidechain
kick -> synth_sc.sidechain
clap -> reverb -> drum_comp
hat_c -> hat_lpf
hat_o -> hat_lpf
hat_lpf -> drum_comp
rim -> delay -> hat_lpf
drum_comp -> drum_tape -> sub_mono
sub_bass -> sub_hpf -> sub_sc -> sub_mono
acid303 -> acid_filter -> distortion -> chorus -> delay -> synth_sc
dub_pad -> stab_hpf -> chorus -> delay -> reverb -> synth_sc
synth_sc -> sub_mono
sub_mono -> eq -> imager -> comp
acid_lfo -> acid303.cutoff

#euclid_intro 8bars {
    kick     [X(4, 16)].vel(0.84)
    rim      [_ _ _ x@0.48  _ x@0.44 _ _  _ _ _ x@0.48  _ x@0.44 _ _].vel(0.64)
    hat_c    [x@0.4 o _ _  x@0.4 _ _ o  x@0.4 o _ _  x@0.42 _ _ o].vel(0.64)
    sub_bass [D1@0.82 _ D2@0.66 _  D1@0.78 _ C2@0.68 _]/8
    acid303  acid_7step.vel(0.72)
    dub_pad  dub_chords.vel(0.68)
    acid_filter.cutoff 5.2khz -> 6.4khz over 8bars
}
#polymeter_lock 8bars {
    kick     [X(4, 16)].vel(0.92)
    clap     [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _].vel(0.84)
    rim      [_ _ _ x@0.5  _ x@0.46 _ _  _ _ _ x@0.5  _ x@0.46 _ _].vel(0.68)
    hat_c    [x@0.4 o _ _  x@0.4 _ _ o  x@0.4 o _ _  x@0.44 _ _ o].vel(0.7)
    hat_o    [_ _ x@0.56 _  _ _ x@0.58 _  _ _ x@0.56 _  _ _ x@0.6 _].vel(0.7)
    sub_bass [D1@0.88 _ D2@0.7 _  D1@0.84 _ C2@0.72 _]/8
    acid303  acid_7step.vel(0.82)
    dub_pad  dub_chords.vel(0.74)
    acid_filter.cutoff 6.4khz -> 7.2khz over 8bars
}
#acid_overdrive 8bars {
    kick     [X(4, 16)].vel(0.98)
    clap     [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o?fill].vel(0.88)
    rim      [_ _ _ x@0.52  _ x@0.48 _ _  _ _ _ x@0.52  _ x@0.48 _ _].vel(0.72)
    hat_c    [x@0.42 o _ _  x@0.42 _ _ o  x@0.42 o _ _  x@0.46 _ _ o].vel(0.74)
    hat_o    [_ _ x@0.58 _  _ _ x@0.6 _  _ _ x@0.58 _  _ _ x@0.62 _].vel(0.74)
    sub_bass [D1@0.94 _ D2@0.74 _  F1@0.86 _ G1@0.78 _]/8
    acid303  acid_7peak.vel(0.86)
    dub_pad  dub_chords.vel(0.78)
    acid_filter.cutoff 7.2khz -> 8khz over 8bars
}

song {
    #euclid_intro
    #polymeter_lock
    #acid_overdrive
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "euclidean_techno_generator".to_string(),
            name: "Euclidean Techno Generator".to_string(),
            category: "Techno / Generative".to_string(),
            description: "Polymetric Euclidean rhythm triggers with resonant filter sweeps."
                .to_string(),
            code: r#"// === Euclidean Techno Generator ===

use "stdlib/instruments/bass.tona"

bpm: 132
root: A1
scale: #minor
seed: 108
harmony [Am7:2bars Fm7:2bars Dm9:2bars Em7:2bars]

gen_motif = [A2@0.86 _ choose(C3@0.74, E3@0.74) A2@0.66  E3@0.8 _ C3@0.7 choose(D3@0.72, G3@0.72)]

macro filter = 0.5 {
    res_sweep.res: 0.1..0.38,
    chorus.mix: 0.16..0.48,
}
macro space = 0.5 {
    reverb.mix: 0.1..0.38,
    delay.mix: 0.02..0.1,
}
macro drive = 0.5 {
    drum_tape.mix: 0.16..0.52,
    tape.mix: 0.12..0.44,
}

kick = Drum(
    #kick,
    punch: 0.84,
    decay: 215ms,
    gain: 0.76,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.08,
    decay: 145ms,
    gain: 0.48,
    analog_drift: 0.16,
)
rim = Drum(
    #perc,
    punch: 0.52,
    decay: 68ms,
    gain: 0.62,
    analog_drift: 0.16,
)
tom = Drum(
    #tom,
    punch: 0.7,
    pitch: 0.36,
    decay: 160ms,
    gain: 0.68,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 15.8khz,
    decay: 30ms,
    gain: 0.84,
    analog_drift: 0.16,
)
shaker = Drum(
    #hat_open,
    brightness: 15.8khz,
    decay: 140ms,
    gain: 0.74,
    analog_drift: 0.16,
)
sub_bass = SubBass(voices: 2, cutoff: 260hz, gain: 0.56)
seq_stab = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.4,
    unison: 0.62,
    detune: 0.15,
    spread: 0.34,
    cutoff: 17.5khz,
    res: 0.18,
    attack: 10ms,
    decay: 260ms,
    sustain: 0.58,
    release: 160ms,
    keyboard_pan: 0,
    gain: 0.52,
    slop: 0.22,
)
atmos = PolySynth(
    voices: 6,
    waveform: #pad,
    osc2: #saw,
    osc_mix: 0.45,
    unison: 0.68,
    detune: 0.16,
    spread: 0.46,
    cutoff: 17.5khz,
    attack: 40ms,
    decay: 620ms,
    sustain: 0.82,
    release: 460ms,
    keyboard_pan: 0,
    gain: 0.68,
    slop: 0.22,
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
    mix: 0.34,
    head_bump: 0.2,
)
hat_lpf = LowPass(cutoff: 14.2khz, q: 0.707)
sub_hpf = HighPass(cutoff: 34hz, q: 0.707)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5.5,
    attack: 4ms,
    release: 90ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
res_sweep = LadderFilter(cutoff: 10.5khz, res: 0.24, drive: 1.2)
synth_hpf = HighPass(cutoff: 200hz, q: 0.707)
chorus = Chorus(
    rate: 0.58hz,
    depth: 0.36,
    mix: 0.28,
    mode: #ensemble,
    warmth: 0.36,
)
delay = PingPongDelay(
    time: 3/16,
    feedback: 0.28,
    damp: 0.24,
    mix: 0.06,
)
reverb = Reverb(
    mode: #plate,
    decay: 2s,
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
sweep_lfo = Lfo(rate: 0.19hz, depth: 0.14, shape: #triangle)
sub_mono  = MonoMaker(crossover: 120hz, mono_amount: 1)
eq = Eq(
    low_freq: 95hz,
    low: -2.4db,
    peak1_freq: 520hz,
    peak1_gain: -3.6db,
    peak1_q: 0.8,
    peak2_freq: 5khz,
    peak2_gain: 4db,
    peak2_q: 0.85,
    high_freq: 6.8khz,
    high: 7.4db,
)
imager = StereoImager(width: 1.06, haas_ms: 0ms, freq_width: 0)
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
    comp_makeup: 2.8db,
    limiter_ceiling: -1.4db,
    maximizer_ceiling: -1.4db,
)

kick -> drum_comp
kick -> sub_sc.sidechain
kick -> synth_sc.sidechain
clap -> reverb -> drum_comp
rim -> reverb
tom -> drum_comp
hat_c -> hat_lpf
shaker -> hat_lpf
hat_lpf -> drum_comp
drum_comp -> drum_tape -> sub_mono
sub_bass -> sub_hpf -> sub_sc -> sub_mono
seq_stab -> synth_hpf -> res_sweep -> chorus -> delay -> reverb -> synth_sc
atmos -> synth_hpf -> chorus -> delay -> reverb -> synth_sc
synth_sc -> sub_mono
sub_mono -> eq -> imager -> comp -> tape
sweep_lfo -> atmos.cutoff

#seed_pulse 8bars {
    kick     [X(4, 16)].vel(0.84)
    rim      [x(5, 16, 1)].vel(0.62)
    hat_c    [x@0.42 o _ o  x@0.42 o _ o  x@0.42 o _ o  x@0.45 o _ o].vel(0.75)
    shaker   [_ _ x@0.56 _  _ _ x@0.56 _  _ _ x@0.56 _  _ _ x@0.56 _].vel(0.76)
    sub_bass.follow(harmony, [1@0.82 1@0.54 1@0.76 1@0.54]/4)
    seq_stab (gen_motif / 8 * 8).vel(0.68)
    atmos    harmony
    atmos.vel(0.58)
    res_sweep.cutoff 16khz -> 18khz over 8bars
}
#euclid_matrix 8bars {
    kick     [X(4, 16)].vel(0.92)
    clap     [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _].vel(0.82)
    tom      [x(3, 8, 1)].vel(0.72)
    rim      [x(5, 16, 3)].vel(0.72)
    hat_c    [x@0.4 o _ o  x@0.4 o _ o  x@0.4 o _ o  x@0.44 o _ o].vel(0.68)
    shaker   [_ _ x@0.48 _  _ _ x@0.5 _  _ _ x@0.48 _  _ _ x@0.5 _].vel(0.62)
    sub_bass.follow(harmony, [1@0.9 1@0.58 1@0.82 1@0.58]/4)
    seq_stab (gen_motif.mutate(prob: 0.22) * 16).vel(0.76)
    atmos    harmony
    atmos.vel(0.62)
    res_sweep.cutoff 15khz -> 18khz over 8bars
}
#generator_peak 8bars {
    kick     [X(4, 16)].vel(0.98)
    clap     [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o?not_1st].vel(0.88)
    tom      [x(5, 16, 2)].vel(0.76)
    rim      [x(7, 16, 1)].vel(0.74)
    hat_c    [x@0.42 o _ o  x@0.42 o _ o  x@0.42 o _ o  x@0.46 o _ o].vel(0.72)
    shaker   [_ _ x@0.52 _  _ _ x@0.54 _  _ _ x@0.52 _  _ _ x@0.54 _].vel(0.66)
    sub_bass.follow(harmony, [1@0.95 1@0.62 1@0.88 1@0.62]/4)
    seq_stab (gen_motif.mutate(prob: 0.28) * 16).vel(0.82)
    atmos    harmony
    atmos.vel(0.68)
    res_sweep.cutoff 15.5khz -> 18.5khz over 8bars
}

song {
    #seed_pulse
    #euclid_matrix
    #generator_peak
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "microtonal_19edo_chillhop".to_string(),
            name: "Eb Dorian Tape Chillhop".to_string(),
            category: "Chillhop / Lo-Fi".to_string(),
            description:
                "Eb Dorian lo-fi chillhop at 78 BPM with extended chords and tape flutter."
                    .to_string(),
            code: r#"// === Eb Dorian Tape Chillhop ===

use "stdlib/instruments/bass.tona"

bpm: 78
root: Eb2
scale: #dorian
groove: #dilla
swing: 0.16
harmony [Ebm9:1bar Ab9:1bar Cm7:1bar Fm9:1bar] * 2

kick_pat   = [X _ _ _  _ _ x@0.7 _  X _ x@0.66 _  _ _ _ _]
snare_pat  = [_ _ _ _  X _ _ o?0.35  _ _ _ _  X _ _ _]
hat_pat    = [x@0.44 o _ o  x@0.46 o _ o  x@0.44 o _ o  x@0.46 o _ o]
hat_o_pat  = [_ _ x@0.44 _  _ _ _ _  _ _ x@0.42 _  _ _ _ _]
vibes_step = [5@0.74 _ 3@0.66 5@0.7  8@0.76 _ 7@0.68 5@0.66]

macro filter = 0.5 {
    vibes.cutoff: 4.5khz..16.5khz,
    keys_chorus.mix: 0.16..0.48,
}
macro space = 0.5 {
    keys_reverb.mix: 0.1..0.38,
    keys_delay.mix: 0.1..0.38,
}
macro tape_wear = 0.5 {
    tape.mix: 0.12..0.4,
    tape.flutter_depth: 0.0005..0.0035,
}

kick = Drum(
    #kick,
    punch: 0.43,
    decay: 210ms,
    gain: 0.46,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.36,
    tone: 190hz,
    decay: 150ms,
    gain: 0.4,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 16.2khz,
    decay: 32ms,
    gain: 0.68,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 16.2khz,
    decay: 155ms,
    gain: 0.48,
    analog_drift: 0.16,
)
keys = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #tine_piano,
    osc_mix: 0.48,
    unison: 0.72,
    detune: 0.16,
    spread: 0.76,
    cutoff: 10.5khz,
    res: 0.12,
    attack: 10ms,
    decay: 680ms,
    sustain: 0.76,
    release: 460ms,
    keyboard_pan: 0,
    gain: 1.2,
    slop: 0.22,
)
vibes = PolySynth(
    voices: 4,
    waveform: #vibes,
    osc2: #saw,
    osc_mix: 0.28,
    unison: 0.48,
    detune: 0.1,
    spread: 0.54,
    cutoff: 10.5khz,
    res: 0.1,
    attack: 10ms,
    decay: 520ms,
    sustain: 0.62,
    release: 420ms,
    keyboard_pan: 0,
    gain: 0.67,
    slop: 0.22,
)
sub         = SubBass(voices: 2, cutoff: 260hz, gain: 0.5)
drum_filter = LadderFilter(cutoff: 16khz, res: 0.08, drive: 1.05)
drum_comp = Compressor(
    thresh: -19db,
    ratio: 4.5,
    attack: 2ms,
    release: 55ms,
    makeup: 0db,
)
snare_verb = Reverb(
    mode: #plate,
    decay: 1.67s,
    er_level: 0.24,
    damp: 0.3,
    pre_delay: 12ms,
    mix: 0.2,
)
keys_lpf = LowPass(cutoff: 12.5khz, q: 0.707)
keys_hpf = HighPass(cutoff: 190hz, q: 0.707)
keys_chorus = Chorus(
    rate: 0.62hz,
    depth: 0.56,
    mix: 0.32,
    mode: #ensemble,
    warmth: 0.36,
)
keys_delay = PingPongDelay(
    time: 3/16,
    feedback: 0.26,
    damp: 0.28,
    mix: 0.24,
)
keys_reverb = Reverb(
    mode: #plate,
    decay: 1.96s,
    er_level: 0.24,
    damp: 0.26,
    pre_delay: 16ms,
    mix: 0.24,
)
keys_sc = Compressor(
    thresh: -20db,
    ratio: 3.5,
    attack: 5ms,
    release: 95ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)
keys_lfo = Lfo(rate: 0.18hz, depth: 0.1, shape: #sine)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5,
    attack: 4ms,
    release: 90ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -2.2db,
    peak1_freq: 350hz,
    peak1_gain: -2.2db,
    peak1_q: 0.9,
    peak2_freq: 2.8khz,
    peak2_gain: -0.6db,
    peak2_q: 1.2,
    high_freq: 7.5khz,
    high: 6.2db,
)
master_width = StereoImager(width: 1.28, haas_ms: 0ms, freq_width: 0)
tape = TapeEffect(
    drive: 0.24,
    tone: 19khz,
    flutter_rate: 5hz,
    flutter_depth: 0.002,
    mix: 0.26,
    head_bump: 0.2,
)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.2db,
    limiter_ceiling: -1.4db,
    maximizer_ceiling: -1.4db,
)

kick -> drum_filter
kick -> keys_sc.sidechain
kick -> sub_sc.sidechain
snare -> snare_verb -> drum_filter
hat_c -> drum_filter
hat_o -> drum_filter
drum_filter -> drum_comp -> sub_mono
sub -> sub_sc -> sub_mono
keys -> keys_lpf -> keys_hpf -> keys_chorus -> keys_delay -> keys_reverb -> keys_sc
vibes -> keys_hpf -> keys_chorus -> keys_delay -> keys_reverb -> keys_sc
keys_sc -> sub_mono
sub_mono -> master_eq -> master_width -> tape
keys_lfo -> keys.cutoff

#lofi_dawn 8bars {
    harmony [Ebm9:1bar Ab9:1bar Cm7:1bar Fm9:1bar] * 2
    kick  kick_pat.vel(0.84)
    snare snare_pat.vel(0.82)
    hat_c hat_pat.vel(0.66)
    keys  harmony
    keys.vel(0.7)
    sub.follow(harmony, [1@0.8 _ 5@0.62 8@0.68]/4)
}
#tape_haze 8bars {
    harmony [Gbmaj9:1bar Ab9:1bar Ebm9:1bar Bb9sus4:1bar] * 2
    kick  kick_pat.vel(0.92)
    snare snare_pat.vel(0.88)
    hat_c hat_pat.vel(0.72)
    hat_o hat_o_pat.vel(0.64)
    keys  harmony
    keys.vel(0.74)
    vibes.follow(harmony, (vibes_step / 8)).vel(0.76)
    sub.follow(harmony, [1@0.88 _ 5@0.68 8@0.74]/4)
}
#sunset_fade 8bars {
    harmony [Ebm9:1bar Ab9:1bar Cm7:1bar Fm9:1bar] * 2
    kick  kick_pat.vel(0.76)
    hat_c hat_pat.vel(0.58)
    keys  harmony
    keys.vel(0.64)
    sub.follow(harmony, [1@0.74 _ 5@0.58 8@0.62]/4)
    keys_lpf.cutoff 8.2khz -> 5.2khz over 8bars
}

song {
    #lofi_dawn
    #tape_haze
    #sunset_fade
}
"#
            .to_string(),
        },
    ]
}
