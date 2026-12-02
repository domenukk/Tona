//! Reference techno and synthwave compositions.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Reference techno and synthwave compositions.
pub(super) fn techno_and_synthwave_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "concrete_monolith".to_string(),
            name: "Monolith: Warehouse Peak-Time Techno".to_string(),
            category: "Full Composition / Industrial Techno".to_string(),
            description: "32-bar warehouse techno with acid bass, ladder sweeps, and sidechain.".to_string(),
            code: r#"// === MONOLITH: PEAK-TIME INDUSTRIAL TECHNO ===

use "stdlib/instruments/bass.tona"

bpm: 135
root: Eb1
scale: #phrygian
harmony [Ebm:2bars Fb:2bars Cb:2bars Db:2bars] * 4

kick_4x4     = [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
offbeat_hat  = [_ _ x@0.56 _  _ _ x@0.58 _  _ _ x@0.56 _  _ _ x@0.6 _]
hat_16ths    = [x@0.42 o _ o  x@0.42 o _ o  x@0.42 o _ o  x@0.46 o _ o]
clap_2_4     = [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
ride_pattern = [x@0.38 _ o _  x@0.36 _ o _  x@0.38 _ o _  x@0.36 _ o _]
perc_tribal  = [x@0.48 _ _ x@0.36  _ x@0.42 _ _  x@0.5 _ _ x@0.36  _ x@0.44 _ _]
theme_acid   = [Eb2@0.86 Eb2@0.6 Gb2@0.82 Eb2@0.58  Bb2@0.84 Db3@0.74 Cb3@0.8 Bb2@0.62  Eb2@0.86 Fb2@0.74 Gb2@0.8 Fb2@0.6  Eb2@0.84 Bb2@0.7 Db3@0.76 Bb2@0.66]
lead_motif   = [Bb4@0.76 ~ Gb4@0.68 _  Fb4@0.72 ~ Eb4@0.66 _  Gb4@0.74 ~ Bb4@0.7 _  Cb5@0.78 Bb4@0.68 Gb4@0.64 _]

macro filter = 0.5 {
    acid_303.res: 0.12..0.48,
    overdrive.mix: 0.08..0.36,
}
macro space = 0.5 {
    hall_reverb.mix: 0.06..0.3,
    ping_pong.mix: 0.04..0.28,
}
macro punch = 0.5 {
    drum_tape.mix: 0.08..0.32,
    tape_warmth.mix: 0.06..0.26,
}

kick = Drum(
    #kick,
    punch: 0.68,
    decay: 200ms,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.58,
    decay: 140ms,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 15.8khz,
    decay: 30ms,
    gain: 1.32,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 15.8khz,
    decay: 175ms,
    gain: 1.18,
    analog_drift: 0.16,
)
ride = Drum(
    #ride,
    brightness: 15.8khz,
    decay: 310ms,
    analog_drift: 0.16,
)
perc = Drum(
    #perc,
    punch: 0.54,
    decay: 75ms,
    analog_drift: 0.16,
)
sub_rumble = SubBass(voices: 2, cutoff: 260hz, gain: 0.68)
acid_303 = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.34,
    unison: 0.42,
    detune: 0.08,
    spread: 0.45,
    cutoff: 7.2khz,
    res: 0.3,
    filter_env_amount: 10semitones,
    attack: 12ms,
    decay: 220ms,
    sustain: 0.55,
    release: 140ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.08,
)
dub_chord = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.4,
    unison: 0.68,
    detune: 0.09,
    spread: 0.68,
    cutoff: 14khz,
    res: 0.16,
    attack: 20ms,
    decay: 540ms,
    sustain: 0.82,
    release: 420ms,
    keyboard_pan: 0,
    gain: 0.68,
    slop: 0.08,
)
drone_lead = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.4,
    unison: 0.58,
    detune: 0.09,
    spread: 0.56,
    cutoff: 10.5khz,
    res: 0.2,
    attack: 12ms,
    decay: 340ms,
    sustain: 0.72,
    release: 220ms,
    keyboard_pan: 0,
    gain: 0.38,
    slop: 0.08,
)
kick_eq = Eq(
    low_freq: 95hz,
    low: -2.5db,
    peak1_freq: 350hz,
    peak1_gain: -3db,
    peak1_q: 0.9,
    peak2_freq: 3.1khz,
    peak2_gain: -0.8db,
    peak2_q: 1.1,
    high_freq: 7.5khz,
    high: 2.8db,
)
drum_comp = Compressor(
    thresh: -18db,
    ratio: 3.5,
    attack: 6ms,
    release: 55ms,
    makeup: 1.5db,
)
drum_tape = TapeEffect(
    drive: 0.22,
    tone: 18.8khz,
    flutter: 0.002,
    mix: 0.2,
    head_bump: 0.15,
)
hat_lpf  = LowPass(cutoff: 14.2khz, q: 0.707)
perc_pan = Amplifier(gain: 0.9, pan: -0.22)
sub_hpf  = HighPass(cutoff: 34hz, q: 0.707)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5.5,
    attack: 4ms,
    release: 95ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
acid_ladder = LadderFilter(cutoff: 7.8khz, res: 0.24, drive: 1.2)
overdrive = TapeEffect(
    drive: 0.24,
    tone: 18khz,
    flutter: 0.002,
    mix: 0.22,
    head_bump: 0.15,
)
ping_pong = PingPongDelay(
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
hall_reverb = Reverb(
    mode: #plate,
    decay: 1.85s,
    er_level: 0.24,
    damp: 0.16,
    pre_delay: 18ms,
    mix: 0.18,
)
hpf_dj = HighPass(cutoff: 200hz, q: 0.707)
synth_sc = Compressor(
    thresh: -19db,
    ratio: 4,
    attack: 5ms,
    release: 88ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -2.5db,
    peak1_freq: 350hz,
    peak1_gain: -3db,
    peak1_q: 0.9,
    peak2_freq: 4.2khz,
    peak2_gain: 2.2db,
    peak2_q: 0.9,
    high_freq: 7.5khz,
    high: 7.8db,
)
imager = StereoImager(width: 1.32, haas_ms: 0ms, freq_width: 0)
tape_warmth = TapeEffect(
    drive: 0.16,
    tone: 19khz,
    flutter: 0.001,
    mix: 0.16,
    head_bump: 0.15,
)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.4db, maximizer_ceiling: -1.4db)

kick -> kick_eq -> sub_mono
kick -> sub_sc.sidechain
kick -> synth_sc.sidechain
clap -> hall_reverb -> drum_comp
hat_c -> hat_lpf
hat_o -> hat_lpf
ride -> hat_lpf
hat_lpf -> drum_comp
perc -> ping_pong -> perc_pan -> drum_comp
drum_comp -> drum_tape -> sub_mono
sub_rumble -> sub_hpf -> sub_sc -> sub_mono
acid_303 -> acid_ladder -> overdrive -> ping_pong -> synth_sc
dub_chord -> hpf_dj -> chorus -> ping_pong -> hall_reverb -> synth_sc
drone_lead -> hpf_dj -> chorus -> ping_pong -> hall_reverb -> synth_sc
synth_sc -> sub_mono
sub_mono -> master_eq -> imager -> tape_warmth

#intro_basement 8bars {
    kick       kick_4x4.vel(0.68)
    hat_c      hat_16ths.vel(0.64)
    perc       perc_tribal.vel(0.58)
    sub_rumble.follow(harmony, [1@0.8 1@0.54 1@0.74 1@0.54]/4)
    dub_chord  harmony
    dub_chord.vel(0.68)
    acid_303   (theme_acid * 8).vel(0.56)
    acid_ladder.cutoff 6.2khz -> 7.8khz over 8bars
}
#acid_groove 8bars {
    kick       kick_4x4.vel(0.76)
    clap       clap_2_4.vel(0.82)
    hat_c      hat_16ths.vel(0.72)
    hat_o      offbeat_hat.vel(0.68)
    perc       perc_tribal.vel(0.66)
    sub_rumble.follow(harmony, [1@0.88 1@0.58 1@0.82 1@0.58]/4)
    acid_303   (theme_acid * 8).vel(0.78)
    dub_chord  harmony
    dub_chord.vel(0.72)
    acid_ladder.cutoff 7.8khz -> 8.4khz over 8bars
}
#tension_build 4bars {
    harmony    [Ebm:1bar Fb:1bar Cb:1bar Db:1bar]
    dub_chord  harmony
    dub_chord.vel(0.72)
    acid_303   (theme_acid * 4).vel(0.74)
    drone_lead (lead_motif * 4).vel(0.68)
    hat_c      hat_16ths.vel(0.68)
    perc       perc_tribal.vel(0.64)
    acid_ladder.cutoff 8.4khz -> 6khz over 2bars -> 8.2khz over 4bars
    at(2bars, dur: 2bars) {
        clap [ x@0.55 _ x@0.6 _  x@0.65 _ x@0.7 _  x@0.75 x@0.78 x@0.82 x@0.86  X _ _ _
             | X      X X     X  X      X _     _  _      _      _      _       _ _ _ _ ]
    }
}
#monolith_drop 8bars {
    kick       kick_4x4.vel(0.82)
    clap       clap_2_4.vel(0.88)
    hat_c      hat_16ths.vel(0.78)
    hat_o      offbeat_hat.vel(0.74)
    ride       ride_pattern.vel(0.56)
    perc       perc_tribal.vel(0.72)
    sub_rumble.follow(harmony, [1@0.95 1@0.62 1@0.88 1@0.62]/4)
    acid_303   (theme_acid * 8).vel(0.88)
    drone_lead (lead_motif * 8).vel(0.76)
    dub_chord  harmony
    dub_chord.vel(0.76)
    acid_ladder.cutoff 8.2khz -> 9khz over 8bars
}
#hypnotic_decay 4bars {
    harmony   [Ebm:2bars Fb:2bars]
    kick       kick_4x4.vel(0.68)
    hat_o      offbeat_hat.vel(0.56)
    sub_rumble.follow(harmony, [1@0.8 1@0.52 1@0.74 1@0.52]/4)
    acid_303   (theme_acid * 4).vel(0.64)
    dub_chord  harmony
    dub_chord.vel(0.62)
    acid_ladder.cutoff 9khz -> 4.5khz over 4bars
}

song {
    #intro_basement
    #acid_groove
    #tension_build
    #monolith_drop
    #hypnotic_decay
}
"#.to_string(),
        },
        TonaPreset {
            id: "apex_techno".to_string(),
            name: "Apex Cybernetic Techno".to_string(),
            category: "Full Composition / Peak-Time Techno".to_string(),
            description: "Driving industrial techno with motif mutations, polyrhythms, and ducking.".to_string(),
            code: r#"// === APEX CYBERNETIC TECHNO (134 BPM, F Phrygian) ===

use "stdlib/instruments/bass.tona"

bpm: 134
root: F1
scale: #phrygian
seed: 303
harmony [Fm:2bars Gb:2bars Db:2bars Eb:2bars] * 2

kick_drive  = [X _ _ _  X _ _ _  X _ _ _  X _ o?0.35 _]
hat_groove  = [x@0.4 o _ o  x@0.42 o _ o  x@0.4 o _ o  x@0.44 o _ o]
hat_upbeat  = [_ _ x@0.58 _  _ _ x@0.6 _  _ _ x@0.58 _  _ _ x@0.62 _]
clap_impact = [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o?fill]
acid_core   = [F2@0.88 F2@0.62 Ab2@0.84 F2@0.6  C3@0.86 Gb2@0.78 F2@0.74 Eb2@0.64  F2@0.88 Gb2@0.8 Ab2@0.84 Bb2@0.74  Ab2@0.82 Gb2@0.74 F2@0.8 C2@0.68]
cyber_hook  = [C5@0.78 ~ Ab4@0.7 _  Gb4@0.74 ~ F4@0.66 _  Ab4@0.76 ~ C5@0.72 _  Db5@0.8 C5@0.7 Ab4@0.66 _]

macro filter = 0.5 {
    acid.res: 0.12..0.48,
    acid_dist.mix: 0.08..0.36,
}
macro space = 0.5 {
    hall_verb.mix: 0.06..0.3,
    dub_delay.mix: 0.04..0.28,
}
macro drive = 0.5 {
    drum_tape.mix: 0.08..0.32,
    master_tape.mix: 0.06..0.26,
}

kick = Drum(
    #kick,
    punch: 0.7,
    decay: 210ms,
    gain: 0.72,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.62,
    decay: 150ms,
    gain: 0.72,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 15.2khz,
    decay: 30ms,
    gain: 1.15,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 15.2khz,
    decay: 175ms,
    gain: 1.02,
    analog_drift: 0.16,
)
ride = Drum(
    #ride,
    brightness: 15.2khz,
    decay: 300ms,
    gain: 0.82,
    analog_drift: 0.16,
)
perc = Drum(
    #perc,
    punch: 0.6,
    decay: 68ms,
    gain: 0.62,
    analog_drift: 0.16,
)
sub = SubBass(voices: 2, cutoff: 260hz, gain: 0.68)
acid = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.34,
    unison: 0.44,
    detune: 0.08,
    spread: 0.48,
    cutoff: 7.5khz,
    res: 0.3,
    filter_env_amount: 10semitones,
    attack: 12ms,
    decay: 220ms,
    sustain: 0.54,
    release: 140ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.08,
)
lead = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.4,
    unison: 0.62,
    detune: 0.09,
    spread: 0.58,
    cutoff: 11khz,
    res: 0.18,
    attack: 10ms,
    decay: 320ms,
    sustain: 0.72,
    release: 210ms,
    keyboard_pan: 0,
    gain: 0.38,
    slop: 0.08,
)
pad = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.4,
    unison: 0.68,
    detune: 0.09,
    spread: 0.68,
    cutoff: 12khz,
    res: 0.14,
    attack: 25ms,
    decay: 580ms,
    sustain: 0.82,
    release: 420ms,
    keyboard_pan: 0,
    gain: 0.68,
    slop: 0.08,
)
kick_eq = Eq(
    low_freq: 95hz,
    low: -2.5db,
    peak1_freq: 350hz,
    peak1_gain: -3db,
    peak1_q: 0.9,
    peak2_freq: 3.1khz,
    peak2_gain: -0.8db,
    peak2_q: 1.1,
    high_freq: 7.5khz,
    high: 2.8db,
)
drum_comp = Compressor(
    thresh: -18db,
    ratio: 3.5,
    attack: 6ms,
    release: 55ms,
    makeup: 1.4db,
)
drum_tape = TapeEffect(
    drive: 0.22,
    tone: 18.5khz,
    flutter: 0.002,
    mix: 0.2,
    head_bump: 0.15,
)
hat_lpf = LowPass(cutoff: 13.6khz, q: 0.707)
clap_verb = Reverb(
    mode: #plate,
    decay: 1.79s,
    er_level: 0.24,
    damp: 0.22,
    pre_delay: 14ms,
    mix: 0.18,
)
sub_hpf = HighPass(cutoff: 34hz, q: 0.707)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5.5,
    attack: 4ms,
    release: 90ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
acid_filter = LadderFilter(cutoff: 7.8khz, res: 0.24, drive: 1.2)
acid_dist = TapeEffect(
    drive: 0.24,
    tone: 18khz,
    flutter: 0.002,
    mix: 0.22,
    head_bump: 0.15,
)
dub_delay = PingPongDelay(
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
hall_verb = Reverb(
    mode: #plate,
    decay: 1.85s,
    er_level: 0.24,
    damp: 0.16,
    pre_delay: 18ms,
    mix: 0.18,
)
hpf_sweep = HighPass(cutoff: 205hz, q: 0.707)
synth_sc = Compressor(
    thresh: -19db,
    ratio: 4,
    attack: 5ms,
    release: 85ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)
acid_lfo   = Lfo(rate: 0.22hz, depth: 0.14, shape: #sine)
lead_lfo   = Lfo(rate: 0.16hz, depth: 0.12, shape: #triangle)
mono_maker = MonoMaker(crossover: 120hz, mono_amount: 1)
main_eq = Eq(
    low_freq: 95hz,
    low: -2db,
    peak1_freq: 350hz,
    peak1_gain: -2.4db,
    peak1_q: 0.9,
    peak2_freq: 4.2khz,
    peak2_gain: 2.8db,
    peak2_q: 0.9,
    high_freq: 7.5khz,
    high: 8db,
)
stereo_imager = StereoImager(width: 1.32, haas_ms: 0ms, freq_width: 0)
master_tape = TapeEffect(
    drive: 0.16,
    tone: 18.8khz,
    flutter: 0.001,
    mix: 0.16,
    head_bump: 0.15,
)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.4db, maximizer_ceiling: -1.4db)

kick -> kick_eq -> mono_maker
kick -> sub_sc.sidechain
kick -> synth_sc.sidechain
clap -> clap_verb -> drum_comp
hat_c -> hat_lpf
hat_o -> hat_lpf
ride -> hat_lpf
hat_lpf -> drum_comp
perc -> dub_delay -> drum_comp
drum_comp -> drum_tape -> mono_maker
sub -> sub_hpf -> sub_sc -> mono_maker
acid -> acid_filter -> acid_dist -> dub_delay -> synth_sc
lead -> hpf_sweep -> chorus -> dub_delay -> hall_verb -> synth_sc
pad -> hpf_sweep -> chorus -> dub_delay -> hall_verb -> synth_sc
synth_sc -> mono_maker
mono_maker -> main_eq -> stereo_imager -> master_tape
acid_lfo -> acid.cutoff
lead_lfo -> lead.cutoff

#sub_basement 8bars {
    harmony [Fm:2bars Gb:2bars Db:2bars Eb:2bars]
    kick  kick_drive.vel(0.82)
    hat_c hat_groove.vel(0.84)
    hat_o hat_upbeat.vel(0.62)
    perc    [x(5, 16, 1)].vel(0.6)
    sub.follow(harmony, [1@0.82 1@0.54 1@0.76 1@0.54]/4)
    acid  (acid_core * 8).vel(0.58)
    pad   harmony
    pad.vel(0.68)
    acid_filter.cutoff 6.2khz -> 7.8khz over 8bars
}
#rising_pulse 8bars {
    harmony [Fm:2bars Gb:2bars Db:2bars Eb:2bars]
    kick  kick_drive.vel(0.9)
    clap  clap_impact.vel(0.82)
    hat_c hat_groove.vel(0.72)
    hat_o hat_upbeat.vel(0.68)
    perc    [x(7, 16, 2)].vel(0.66)
    sub.follow(harmony, [1@0.88 1@0.58 1@0.82 1@0.58]/4)
    acid  (acid_core.mutate(prob: 0.18) * 8).vel(0.78)
    pad   harmony
    pad.vel(0.72)
    acid_filter.cutoff 7.8khz -> 8.5khz over 8bars
}
#tension_breakdown 8bars {
    harmony [Fm:2bars Gb:2bars Db:2bars Eb:2bars]
    pad   harmony
    pad.vel(0.72)
    acid  (acid_core * 8).vel(0.72)
    lead  (cyber_hook * 8).vel(0.68)
    hat_c hat_groove.vel(0.64)
    perc    [x(5, 16, 3)].vel(0.62)
    acid_filter.cutoff 8.5khz -> 6.2khz over 4bars -> 8.2khz over 8bars
    at(6bars, dur: 2bars) {
        clap [ x@0.55 _ x@0.62 _  x@0.68 _ x@0.74 _  x@0.8 x@0.84 x@0.88 x@0.92  X _ _ _
             | X      X X      X  X      X _      _  _     _      _      _       _ _ _ _ ]
    }
}
#apex_drop 16bars {
    kick  kick_drive.vel(0.98)
    clap  clap_impact.vel(0.9)
    hat_c hat_groove.vel(0.78)
    hat_o hat_upbeat.vel(0.74)
    ride  [x(3, 8)].vel(0.54)
    perc  [x(7, 16, 1)].vel(0.72)
    sub.follow(harmony, [1@0.95 1@0.62 1@0.88 1@0.62]/4)
    acid  (acid_core.mutate(prob: 0.22) * 16).vel(0.88)
    lead  (cyber_hook * 16).vel(0.76)
    pad   harmony
    pad.vel(0.76)
    acid_filter.cutoff 8.2khz -> 9khz over 16bars
}
#hypnotic_outro 8bars {
    harmony [Fm:2bars Gb:2bars Db:2bars Eb:2bars]
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _].vel(0.8)
    hat_o hat_upbeat.vel(0.56)
    sub.follow(harmony, [1@0.8 1@0.52 1@0.74 1@0.52]/4)
    acid  (acid_core * 8).vel(0.64)
    pad   harmony
    pad.vel(0.62)
    acid_filter.cutoff 9khz -> 4.5khz over 8bars
}

song {
    #sub_basement
    #rising_pulse
    #tension_breakdown
    #apex_drop
    #hypnotic_outro
}
"#.to_string(),
        },
        TonaPreset {
            id: "neon_horizon".to_string(),
            name: "Neon Horizon".to_string(),
            category: "Full Composition / Synthwave".to_string(),
            description: "64-bar cyberpunk synthwave with 11 instruments, acid bass, and lush pads.".to_string(),
            code: r#"// === NEON HORIZON ===

use "stdlib/instruments/keys.tona"

bpm: 124
root: F2
scale: #minor
groove: #outrun
harmony [Fm9:2bars Dbmaj7:2bars Abmaj7:2bars Eb6:2bars] * 2

kick_4x4    = [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare_2_4   = [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
hat_16ths   = [x@0.4 o _ o  x@0.4 o _ o  x@0.4 o _ o  x@0.44 o _ o]
hat_offbeat = [_ _ x@0.54 _  _ _ x@0.56 _  _ _ x@0.54 _  _ _ x@0.58 _]
clap_back   = [_ _ _ _  x@0.68 _ _ _  _ _ _ _  x@0.7 _ _ o]
perc_pat    = [x@0.44 _ _ x@0.34  _ x@0.38 _ _  x@0.46 _ _ x@0.34  _ x@0.4 _ _]
arp_pulse   = [1@0.82 5@0.66 8@0.76 5@0.62  3@0.78 5@0.64 8@0.74 5@0.62]
lead_step   = [5@0.78 ~ 3@0.68 _  5@0.74 ~ 1@0.66 _  3@0.76 ~ 5@0.7 _  8@0.8 5@0.68 3@0.64 _]

macro filter = 0.5 {
    acid_bass.res: 0.12..0.44,
    chorus.mix: 0.16..0.48,
}
macro space = 0.5 {
    reverb.mix: 0.1..0.38,
    delay.mix: 0.08..0.36,
}
macro drive = 0.5 {
    drum_tape.mix: 0.18..0.58,
    tape.mix: 0.12..0.44,
}

kick = Drum(
    #kick,
    punch: 0.82,
    decay: 215ms,
    gain: 0.9,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.54,
    tone: 195hz,
    decay: 185ms,
    gain: 0.84,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 16.2khz,
    decay: 32ms,
    gain: 0.86,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 16.2khz,
    decay: 185ms,
    gain: 0.76,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.66,
    decay: 150ms,
    gain: 0.7,
    analog_drift: 0.16,
)
perc = Drum(
    #perc,
    punch: 0.52,
    decay: 72ms,
    gain: 0.62,
    analog_drift: 0.16,
)
sub_bass = PolySynth(
    voices: 2,
    waveform: #saw,
    cutoff: 235hz,
    drive: 0.35,
    attack: 10ms,
    decay: 260ms,
    sustain: 0.8,
    release: 110ms,
    keyboard_pan: 0,
    gain: 0.56,
    slop: 0.08,
)
acid_bass = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.38,
    unison: 0.42,
    detune: 0.1,
    spread: 0.45,
    cutoff: 4.6khz,
    res: 0.28,
    filter_env_amount: 8semitones,
    attack: 8ms,
    decay: 220ms,
    sustain: 0.52,
    release: 130ms,
    keyboard_pan: 0,
    gain: 0.46,
    slop: 0.22,
)
tine_keys = TinePiano(
    voices: 8,
    cutoff: 4.2khz,
    keyboard_pan: 0.18,
    gain: 0.65,
)
lush_pad = PolySynth(
    voices: 6,
    waveform: #pad,
    osc2: #saw,
    osc_mix: 0.45,
    unison: 0.68,
    detune: 0.16,
    spread: 0.68,
    cutoff: 12khz,
    attack: 45ms,
    decay: 680ms,
    sustain: 0.84,
    release: 520ms,
    keyboard_pan: 0,
    gain: 0.42,
    slop: 0.22,
)
lead = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.4,
    unison: 0.58,
    detune: 0.14,
    spread: 0.52,
    cutoff: 7.2khz,
    res: 0.18,
    attack: 10ms,
    decay: 340ms,
    sustain: 0.72,
    release: 240ms,
    keyboard_pan: 0,
    gain: 0.34,
    slop: 0.22,
)
snare_verb = Reverb(
    mode: #plate,
    decay: 1.88s,
    er_level: 0.24,
    damp: 0.28,
    pre_delay: 12ms,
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
    tone: 17.5khz,
    flutter: 0.002,
    mix: 0.38,
    head_bump: 0.2,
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
hat_lpf = LowPass(cutoff: 15.6khz, q: 0.707)
pad_lpf = LowPass(cutoff: 16.5khz, q: 0.707)
hpf_pad = HighPass(cutoff: 200hz, q: 0.707)
chorus = Chorus(
    rate: 0.58hz,
    depth: 0.46,
    mix: 0.32,
    mode: #ensemble,
    warmth: 0.36,
)
delay = PingPongDelay(
    time: 3/16,
    feedback: 0.26,
    damp: 0.28,
    mix: 0.22,
)
reverb = Reverb(
    mode: #plate,
    decay: 2.04s,
    er_level: 0.24,
    damp: 0.26,
    pre_delay: 18ms,
    mix: 0.24,
)
synth_sc = Compressor(
    thresh: -19db,
    ratio: 4,
    attack: 5ms,
    release: 90ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)
lead_sc = Compressor(
    thresh: -18db,
    ratio: 2.5,
    attack: 8ms,
    release: 75ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)
lfo_filter = Lfo(shape: #sine, rate: 0.18hz, depth: 0.14)
sub_mono   = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -2.2db,
    peak1_freq: 350hz,
    peak1_gain: -2.6db,
    peak1_q: 0.9,
    peak2_freq: 4.4khz,
    peak2_gain: 2.4db,
    peak2_q: 0.9,
    high_freq: 7.2khz,
    high: 6db,
)
imager = StereoImager(width: 1.18, haas_ms: 0ms, freq_width: 0.25)
tape = TapeEffect(
    drive: 0.24,
    tone: 18.8khz,
    flutter: 0.002,
    mix: 0.28,
    head_bump: 0.2,
)
air_lpf = LowPass(cutoff: 19.5khz, q: 0.707)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 1db,
    limiter_ceiling: -1.4db,
    maximizer_ceiling: -1.4db,
)

kick -> drum_comp
kick -> sub_sc.sidechain
kick -> synth_sc.sidechain
kick -> lead_sc.sidechain
snare -> snare_verb -> drum_comp
clap -> snare_verb
hat_c -> hat_lpf
hat_o -> hat_lpf
hat_lpf -> drum_comp
perc -> delay -> drum_comp
drum_comp -> drum_tape -> sub_mono
sub_bass -> sub_hpf -> sub_sc -> sub_mono
acid_bass -> delay -> synth_sc
tine_keys -> hpf_pad -> chorus -> delay -> reverb -> synth_sc
lush_pad -> pad_lpf -> hpf_pad -> chorus -> delay -> reverb -> synth_sc
synth_sc -> sub_mono
lead -> hpf_pad -> chorus -> delay -> reverb -> lead_sc -> sub_mono
sub_mono -> master_eq -> imager -> tape -> air_lpf
lfo_filter -> lush_pad.cutoff

#intro 8bars {
    harmony  [Fm9:2bars Dbmaj7:2bars Abmaj7:2bars Eb6:2bars]
    kick      kick_4x4.vel(0.76)
    hat_c     hat_16ths.vel(0.86)
    sub_bass.follow(harmony, [1@0.78 1@0.52 1@0.72 1@0.52]/4)
    acid_bass.follow(harmony, (arp_pulse / 8)).vel(0.56)
    lush_pad  harmony
    lush_pad.vel(0.62)
    pad_lpf.cutoff 14khz -> 17khz over 8bars
}
#groove 8bars {
    harmony   [Fm9:2bars Dbmaj7:2bars Abmaj7:2bars Eb6:2bars]
    kick      kick_4x4.vel(0.88)
    snare     snare_2_4.vel(0.8)
    hat_c     hat_16ths.vel(0.68)
    hat_o     hat_offbeat.vel(0.62)
    perc      perc_pat.vel(0.6)
    sub_bass.follow(harmony, [1@0.86 1@0.58 1@0.8 1@0.58]/4)
    acid_bass.follow(harmony, arp_pulse).vel(0.72)
    tine_keys    harmony
    tine_keys.vel(0.68)
    lush_pad  harmony
    lush_pad.vel(0.66)
    acid_bass.cutoff 6.2khz -> 7.8khz over 8bars
}
#drop_a 16bars {
    kick      kick_4x4.vel(0.96)
    snare     snare_2_4.vel(0.88)
    hat_c     hat_16ths.vel(0.76)
    hat_o     hat_offbeat.vel(0.7)
    clap      clap_back.vel(0.8)
    perc      perc_pat.vel(0.68)
    sub_bass.follow(harmony, [1@0.94 1@0.64 1@0.88 1@0.64]/4)
    acid_bass.follow(harmony, arp_pulse).vel(0.84)
    tine_keys    harmony
    tine_keys.vel(0.74)
    lush_pad  harmony
    lush_pad.vel(0.74)
    lead.follow(harmony, (lead_step / 8)).vel(0.72)
    lead.cutoff 5.2khz -> 7.8khz over 16bars
}
#breakdown 8bars {
    harmony   [Fm9:2bars Dbmaj7:2bars Abmaj7:2bars Eb6:2bars]
    lush_pad  harmony
    lush_pad.vel(0.64)
    tine_keys    harmony
    tine_keys.vel(0.62)
    acid_bass.follow(harmony, (arp_pulse / 8)).vel(0.56)
    hat_c     hat_16ths.vel(0.54)
    acid_bass.cutoff 2.8khz -> 5.8khz over 8bars
    at(6bars, dur: 2bars) {
        snare [ x@0.5 _ x@0.58 _  x@0.64 _ x@0.7 _  x@0.76 x@0.8 x@0.84 x@0.88  X _ _ _
              | X     X X      X  X      X _     _  _      _     _      _       _ _ _ _ ]
    }
}
#climax 16bars {
    kick      kick_4x4.vel(0.98)
    snare     snare_2_4.vel(0.92)
    hat_c     hat_16ths.vel(0.78)
    hat_o     hat_offbeat.vel(0.72)
    clap      clap_back.vel(0.84)
    perc      perc_pat.vel(0.72)
    sub_bass.follow(harmony, [1@0.96 1@0.64 1@0.9 1@0.64]/4)
    acid_bass.follow(harmony, arp_pulse).vel(0.88)
    tine_keys    harmony
    tine_keys.vel(0.76)
    lush_pad  harmony
    lush_pad.vel(0.76)
    lead.follow(harmony, (lead_step / 8)).vel(0.76)
    lead.cutoff 5.8khz -> 8.5khz over 16bars
}
#outro 8bars {
    harmony  [Fm9:2bars Dbmaj7:2bars Abmaj7:2bars Fm9:2bars]
    kick     kick_4x4.vel(0.76)
    hat_o    hat_offbeat.vel(0.52)
    sub_bass.follow(harmony, [1@0.78 1@0.52 1@0.72 1@0.52]/4)
    lush_pad harmony
    lush_pad.vel(0.58)
    pad_lpf.cutoff 7.5khz -> 4.2khz over 8bars
}

song {
    #intro
    #groove
    #drop_a
    #breakdown
    #climax
    #outro
}
"#.to_string(),
        },
    ]
}
