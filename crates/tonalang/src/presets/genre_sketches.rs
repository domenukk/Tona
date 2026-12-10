//! Core genre sketch preset compositions: ambient, acid house, microhouse, and chillhop.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Core genre sketch preset compositions.
pub(super) fn genre_sketch_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "ambient_lydian_drift".to_string(),
            name: "Ambient Lydian Drift".to_string(),
            category: "Ambient / Cinematic".to_string(),
            description: "Spacious F Lydian additive pad and sparse waveguide bell counter-melody."
                .to_string(),
            code: r#"// === Ambient Lydian Drift ===

use "stdlib/instruments/bass.tona"

bpm: 72
root: F3
scale: #lydian
harmony [<F3 A3 C4 E4>:2bars <G3 B3 D4 F#4>:2bars <A3 C4 E4 G4>:2bars <E3 G3 B3 D4>:2bars]

// Wide intervals emphasizing raised #4 (B) and major 7th (E) with generous silence
bell_a  = [4@0.54 _ _ _  _ _ 7@0.48 _  _ _ _ _  _ _ _ _]
bell_b  = [_ _ 5@0.52 _  _ _ _ _  8@0.58 _ _ _  4@0.44 _ _ _]
drone_p = [1@0.58 _ _ _  _ _ _ _]

macro space = 0.5 {
    pad_verb.mix: 0.2..0.44,
    bell_delay.mix: 0.14..0.34,
}
macro warmth = 0.5 {
    pad_lpf.cutoff: 2.2khz..6.4khz,
    pad_chorus.mix: 0.1..0.28,
}

drone = SubBass(
    osc_mix: 0,
    slop: 0,
    filter_env_amount: 0,
    waveform: #sine,
    cutoff: 220hz,
    res: 0.04,
    attack: 1.4s,
    decay: 1.5s,
    sustain: 0.85,
    release: 2.4s,
    gain: 0.22,
)
pad = Additive(
    partials: 16,
    tilt: -0.16,
    odd_even: 0.25,
    brightness: 0.82,
    attack: 1.2s,
    decay: 1.6s,
    sustain: 0.82,
    release: 2.2s,
    spread: 0.34,
    cutoff: 12khz,
    gain: 0.24,
)
bell = Waveguide(
    damp: 0.38,
    feedback: 0.84,
    brightness: 0.78,
    body_size: 0.56,
    tone: 0.68,
    gain: 0.52,
)
air_pad = PolySynth(
    voices: 6,
    waveform: #supersaw,
    osc2: #pad,
    osc_mix: 0.4,
    unison: 0.65,
    detune: 0.08,
    spread: 0.42,
    cutoff: 18khz,
    res: 0.06,
    attack: 650ms,
    decay: 1.4s,
    sustain: 0.78,
    release: 1.8s,
    gain: 0.48,
)

pad_hpf    = HighPass(cutoff: 165hz, q: 0.707)
pad_lpf    = LadderFilter(cutoff: 18khz, res: 0.06)
pad_chorus = Chorus(rate: 0.24hz, depth: 0.24, mix: 0.14, mode: #ensemble)
pad_verb   = Reverb(mode: #hall, decay: 3.4s, damp: 0.06, pre_delay: 48ms, width: 0.86, mix: 0.3)

bell_hpf   = HighPass(cutoff: 320hz, q: 0.707)
bell_delay = PingPongDelay(time: 3/16, feedback: 0.36, damp: 0.36, mix: 0.24)
bell_verb  = Reverb(mode: #hall, decay: 2.8s, damp: 0.08, pre_delay: 38ms, width: 0.84, mix: 0.26)

sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 3.8khz,
    peak2_gain: 5.5db,
    peak2_q: 0.85,
    high_freq: 6.2khz,
    high: 11.5db,
)
master_width = StereoImager(width: 1.12, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    loudness_off: 1,
    comp_makeup: 4.6db,
    limiter_ceiling: -1.8db,
    maximizer_ceiling: -1.8db,
)

drone -> sub_mono
pad -> pad_hpf -> pad_lpf -> pad_chorus -> pad_verb -> sub_mono
air_pad -> pad_hpf
bell -> bell_hpf -> bell_delay -> bell_verb -> sub_mono
sub_mono -> master_eq -> master_width

#origin 8bars {
    harmony [<F3 A3 C4 E4>:4bars <G3 B3 D4 F#4>:4bars]
    drone.follow(harmony, drone_p)
    pad harmony
    pad.vel(0.62)
    air_pad harmony
    air_pad.vel(0.56)
    bell.follow(harmony, bell_a).vel(0.62)
    pad_lpf.cutoff 12khz -> 17.5khz over 8bars
}
#horizon 8bars {
    harmony [<F3 A3 C4 E4>:2bars <G3 B3 D4 F#4>:2bars <A3 C4 E4 G4>:2bars <E3 G3 B3 D4>:2bars]
    drone.follow(harmony, drone_p)
    pad harmony
    pad.vel(0.7)
    air_pad harmony
    air_pad.vel(0.62)
    bell.follow(harmony, bell_b).vel(0.72)
    pad_lpf.cutoff 14khz -> 18khz over 8bars
}
#stillness 8bars {
    harmony [<F3 A3 C4 E4>:4bars <G3 B3 D4 F#4>:4bars]
    pad harmony
    pad.vel(0.56)
    bell.follow(harmony, bell_b).vel(0.54)
    pad_lpf.cutoff 5.8khz -> 2.4khz over 8bars
}

song {
    #origin
    #horizon
    #stillness
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "polyrhythmic_acid_303".to_string(),
            name: "Deep Polymetric Acid House".to_string(),
            category: "Acid House".to_string(),
            description: "G Minor acid house pairing a 7-step bassline with warm offbeat keys."
                .to_string(),
            code: r#"// === Deep Polymetric Acid House ===

use "stdlib/instruments/keys.tona"

bpm: 123
root: G2
scale: #minor
harmony [Gm9:2bars Cm9:2bars Gm9:2bars Dm7:2bars]

kick_pat = [x@0.9 _ _ _  x@0.86 _ _ _  x@0.9 _ _ _  x@0.86 _ _ _]
clap_pat = [_ _ _ _  x@0.76 _ _ _  _ _ _ _  x@0.8 _ _ _]
hat_pat  = [_ _ x@0.62 _  _ _ x@0.68 _  _ _ x@0.58 _  _ _ x@0.7 x@0.38]
// 7-step acid motif cycling organically against the 4/4 house beat
acid_7  = [1@0.82 _ 1@0.54 5@0.76  3@0.62 _ 7@0.84]
chord_p = [x@0.78 _ _ _  _ _ x@0.68 _  x@0.62 _ _ _  _ _ x@0.58 _]
mel_p   = [_ _ _ _  _ _ _ _  5@0.58 _ 3@0.52 _  2@0.48 _ _ _]

macro acid_bite = 0.45 {
    acid_lpf.cutoff: 900hz..4.2khz,
    acid_lpf.res: 0.32..0.68,
}
macro room_depth = 0.45 {
    keys_verb.mix: 0.12..0.3,
    acid_del.mix: 0.08..0.24,
}

kick = Drum(type: #kick, tune: 49hz, decay: 300ms, punch: 0.76, tone: 0.46, gain: 0.34)
clap = Drum(type: #clap, decay: 165ms, tone: 0.56, spread: 0.32, gain: 0.2)
hat  = Drum(type: #hat_closed, decay: 62ms, tone: 0.78, gain: 0.28)

acid = Synth(
    osc1: #saw,
    cutoff: 8.2khz,
    res: 0.28,
    filter_attack: 3ms,
    filter_decay: 175ms,
    filter_sustain: 0.14,
    filter_env_amount: 5.4,
    attack: 3ms,
    decay: 210ms,
    sustain: 0.2,
    release: 90ms,
    glide: 42ms,
    gain: 0.32,
)
keys = TinePiano(cutoff: 18khz, release: 680ms, gain: 0.92)
bell = Fm(
    algo: #dual_pair,
    op1_ratio: 1,
    op2_ratio: 3,
    op3_ratio: 2,
    op4_ratio: 7,
    op1_level: 0.84,
    op2_level: 0.28,
    op3_level: 0.38,
    op4_level: 0.18,
    op1_decay: 520ms,
    op1_sustain: 0,
    op1_release: 320ms,
    op2_decay: 240ms,
    op2_sustain: 0,
    op4_decay: 110ms,
    op4_sustain: 0,
    fm_depth: 0.58,
    feedback: 0.12,
    cutoff: 10.5khz,
    spread: 0.4,
    gain: 0.52,
)

acid_lpf    = ZdfFilter(cutoff: 4.8khz, res: 0.26, mode: #diode_lp)
acid_del    = Delay(time: 1/8, feedback: 0.24, damp: 0.38, mix: 0.14)
acid_sc     = Compressor(thresh: -16db, ratio: 3.4, attack: 5ms, release: 95ms)
keys_hpf    = HighPass(cutoff: 240hz, q: 0.707)
keys_chorus = Chorus(rate: 0.45hz, depth: 0.3, mix: 0.28, mode: #ensemble)
keys_verb   = Reverb(mode: #plate, decay: 1.3s, damp: 0.34, width: 0.8, mix: 0.2)
keys_sc     = Compressor(thresh: -18db, ratio: 2.8, attack: 10ms, release: 130ms)
hat_lpf     = LadderFilter(cutoff: 18khz, res: 0.06)
warm_bed = PolySynth(
    voices: 6,
    waveform: #supersaw,
    osc2: #saw,
    osc_mix: 0.35,
    unison: 0.52,
    detune: 0.1,
    spread: 0.3,
    cutoff: 18.5khz,
    res: 0.05,
    attack: 120ms,
    decay: 650ms,
    sustain: 0.78,
    release: 620ms,
    gain: 0.46,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 3.8khz,
    peak2_gain: 3.2db,
    peak2_q: 0.85,
    high_freq: 7.2khz,
    high: 11.2db,
)
master_width = StereoImager(width: 1.18, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_ratio: 2.6,
    comp_makeup: 4.6db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> acid_sc.sidechain
kick -> keys_sc.sidechain
clap -> sub_mono
hat -> hat_lpf -> sub_mono
acid -> acid_lpf -> acid_del -> acid_sc -> sub_mono
keys -> keys_hpf -> keys_chorus -> keys_verb -> keys_sc -> sub_mono
bell -> keys_hpf
warm_bed -> keys_hpf
sub_mono -> master_eq -> master_width

#groove_in 8bars {
    harmony  [Gm9:4bars Cm9:4bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick kick_pat
    hat  hat_pat.vel(0.72)
    acid.follow(harmony, acid_7).vel(0.76)
    keys chord_p
    acid_lpf.cutoff 3.6khz -> 6.8khz over 8bars
}
#house_pocket 8bars {
    harmony  [Gm9:2bars Cm9:2bars Gm9:2bars Dm7:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick kick_pat
    clap clap_pat
    hat  hat_pat.vel(0.84)
    acid.follow(harmony, acid_7).vel(0.86)
    keys chord_p
    bell.follow(harmony, mel_p).vel(0.68)
    acid_lpf.cutoff 6khz -> 8.6khz over 8bars
}
#strip_back 4bars {
    harmony [Gm9:2bars Cm9:2bars]
    hat  hat_pat.vel(0.62)
    keys chord_p
    bell.follow(harmony, mel_p).vel(0.62)
    acid_lpf.cutoff 3.6khz -> 1.3khz over 4bars
}
#late_floor 8bars {
    harmony  [Gm9:2bars Cm9:2bars Gm9:2bars Dm7:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick kick_pat
    clap clap_pat
    hat  hat_pat.vel(0.86)
    acid.follow(harmony, acid_7).vel(0.88)
    keys chord_p
    acid_lpf.cutoff = 7.2khz
}

song {
    #groove_in
    #house_pocket
    #strip_back
    #late_floor
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "euclidean_techno_generator".to_string(),
            name: "Minimal Microhouse Pulse".to_string(),
            category: "Minimal / Microhouse".to_string(),
            description: "Sparse E Minor microhouse with modal wood clicks and a 5-step pluck."
                .to_string(),
            code: r#"// === Minimal Microhouse Pulse ===

use "stdlib/instruments/bass.tona"

bpm: 122
swing: 0.14
root: E2
scale: #minor
harmony [Em9:4bars Am9:4bars]

kick_pat = [x@0.9 _ _ _  x@0.86 _ _ _  x@0.9 _ _ _  x@0.86 _ _ _]
hat_pat  = [_ _ x@0.58 _  _ _ x@0.66 _  _ _ x@0.54 _  _ _ x@0.68 _]
wood_eu  = [x@0.62 _ _ x@0.48  _ _ x@0.58 _  _ x@0.44 _ _  x@0.66 _ _ _]
sub_pat  = [1@0.82 _ _ _  _ _ 1@0.68 _  _ _ 5@0.58 _  _ _ _ _]
// 5-step delicate melodic phrase floating over the 4/4 minimal pulse
pluck_5 = [1@0.64 _ 5@0.58 7@0.72  _]
stab_p  = [x@0.76 _ _ _  _ _ x@0.64 _  x@0.62 _ _ _  _ _ x@0.56 _]

macro perc_tone = 0.5 {
    wood_lpf.cutoff: 9khz..18khz,
    pluck_del.mix: 0.1..0.28,
}
macro space = 0.45 {
    room_verb.mix: 0.1..0.28,
    stab_lpf.cutoff: 10khz..19khz,
}

kick = Drum(type: #kick, tune: 50hz, decay: 260ms, punch: 0.45, tone: 0.44, gain: 0.46)
hat  = Drum(type: #hat_closed, decay: 120ms, tone: 0.82, gain: 0.2)
wood = ModalSynth(
    material: #wood,
    structure: 0.46,
    brightness: 0.85,
    damp: 0.68,
    position: 0.5,
    voices: 4,
    gain: 0.16,
)
sub = SubBass(
    waveform: #sine,
    waveform_secondary: #triangle,
    osc_mix: 0.14,
    slop: 0,
    cutoff: 280hz,
    filter_env_amount: 0,
    attack: 6ms,
    decay: 260ms,
    sustain: 0.42,
    release: 120ms,
    gain: 0.2,
)
pluck = Waveguide(
    damp: 0.46,
    feedback: 0.76,
    brightness: 0.74,
    body_size: 0.44,
    tone: 0.52,
    gain: 0.09,
)
chord = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #sine,
    osc_mix: 0.4,
    unison: 0.72,
    detune: 0.18,
    spread: 0.42,
    cutoff: 16khz,
    res: 0.08,
    attack: 32ms,
    decay: 520ms,
    sustain: 0.82,
    release: 300ms,
    keyboard_pan: 0,
    gain: 0.52,
)

sub_sc      = Compressor(thresh: -16db, ratio: 3.2, attack: 5ms, release: 90ms)
wood_hpf    = HighPass(cutoff: 340hz, q: 0.707)
wood_lpf    = LadderFilter(cutoff: 17.5khz, res: 0.1)
pluck_hpf   = HighPass(cutoff: 280hz, q: 0.707)
pluck_del   = Delay(time: 3/16, feedback: 0.3, damp: 0.36, mix: 0)
stab_hpf    = HighPass(cutoff: 240hz, q: 0.707)
stab_lpf    = LadderFilter(cutoff: 17.5khz, res: 0.08)
stab_chorus = Chorus(rate: 0.38hz, depth: 0.02, mix: 0, mode: #ensemble)
room_verb   = Reverb(mode: #plate, decay: 1.1s, damp: 0.36, width: 0.68, mix: 0.16)
hat_lpf     = LadderFilter(cutoff: 18khz, res: 0.06)
warm_bed = PolySynth(
    voices: 12,
    waveform: #supersaw,
    osc2: #saw,
    osc_mix: 0.35,
    unison: 0.72,
    detune: 0.1,
    spread: 0.42,
    cutoff: 18.5khz,
    res: 0.05,
    attack: 120ms,
    decay: 650ms,
    sustain: 0.78,
    release: 620ms,
    keyboard_pan: 0,
    gain: 0.38,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 4.8khz,
    peak2_gain: 4.2db,
    peak2_q: 0.85,
    high_freq: 6khz,
    high: 9.2db,
)
master_width = StereoImager(width: 1.42, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 6.8db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> sub_sc.sidechain
hat -> hat_lpf -> sub_mono
sub -> sub_sc -> sub_mono
wood -> wood_hpf -> wood_lpf -> room_verb -> sub_mono
pluck -> pluck_hpf -> pluck_del -> room_verb
chord -> stab_hpf -> stab_lpf -> stab_chorus -> room_verb
warm_bed -> stab_hpf
sub_mono -> master_eq -> master_width

#pulse_intro 8bars {
    harmony  [Em9:4bars Am9:4bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick kick_pat
    hat  hat_pat.vel(0.66)
    wood wood_eu.vel(0.68)
    sub.follow(harmony, sub_pat).vel(0.76)
    chord stab_p
}
#micro_groove 8bars {
    harmony  [Em9:4bars Am9:4bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick  kick_pat
    hat   hat_pat.vel(0.8)
    wood  wood_eu.vel(0.78)
    sub.follow(harmony, sub_pat).vel(0.86)
    pluck.follow(harmony, pluck_5).vel(0.72)
    chord stab_p
}
#air_pocket 4bars {
    harmony [Em9:2bars Am9:2bars]
    hat   hat_pat.vel(0.56)
    pluck.follow(harmony, pluck_5).vel(0.62)
    chord stab_p
}
#minimal_out 8bars {
    harmony  [Em9:4bars Am9:4bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick  kick_pat
    hat   hat_pat.vel(0.78)
    wood  wood_eu.vel(0.74)
    sub.follow(harmony, sub_pat).vel(0.84)
    pluck.follow(harmony, pluck_5).vel(0.68)
}

song {
    #pulse_intro
    #micro_groove
    #air_pocket
    #minimal_out
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "microtonal_19edo_chillhop".to_string(),
            name: "Eb Dorian Tape Chillhop".to_string(),
            category: "Chillhop / Lo-Fi".to_string(),
            description: "Warm Eb Dorian chillhop at 78 BPM with tine chords and mellow pluck."
                .to_string(),
            code: r#"// === Eb Dorian Tape Chillhop ===

use "stdlib/instruments/keys.tona"

bpm: 78
swing: 0.22
root: Eb2
scale: #dorian
harmony [Ebm9:1bar Ab9:1bar Cm7:1bar Fm9:1bar] * 2

kick_pat  = [x@0.86 _ _ _  _ _ _ x@0.54  _ _ x@0.8 _  _ _ _ _]
snare_pat = [_ _ _ _  x@0.78 _ _ _  _ _ _ _  x@0.82 _ _ _]
hat_pat   = [x@0.48 _ x@0.38 _  x@0.54 _ x@0.42 _  x@0.5 _ x@0.36 _  x@0.56 _ x@0.44 _]
sub_pat   = [1@0.82 _ _ _  _ _ 5@0.58 _  1@0.74 _ _ _  _ _ _ _]
// Laid-back sparse melodic motif with soft human velocity contour
mel_a = [_ _ _ _  5@0.58 _ 6@0.64 _  5@0.52 _ _ _  _ _ _ _]
mel_b = [8@0.62 _ _ _  6@0.54 _ 5@0.58 _  3@0.48 _ _ _  _ _ _ _]

macro lofi_tone = 0.5 {
    keys_lpf.cutoff: 10khz..19khz,
    tape.mix: 0.14..0.38,
}
macro room = 0.45 {
    keys_verb.mix: 0.12..0.3,
    mel_delay.mix: 0.08..0.24,
}

kick  = Drum(type: #kick, tune: 54hz, decay: 260ms, punch: 0.62, tone: 0.34, gain: 0.32)
snare = Drum(type: #snare, tune: 175hz, decay: 185ms, snappy: 0.48, tone: 0.42, gain: 0.12)
hat   = Drum(type: #hat_closed, decay: 135ms, tone: 0.92, gain: 0.2)

sub = Synth(
    osc1: #sine,
    osc2: #triangle,
    osc_mix: 0.16,
    cutoff: 240hz,
    res: 0.06,
    attack: 10ms,
    decay: 360ms,
    sustain: 0.48,
    release: 180ms,
    gain: 0.42,
)
keys = TinePiano(cutoff: 17.5khz, release: 780ms, gain: 0.48)
pluck = Waveguide(
    damp: 0.52,
    feedback: 0.72,
    brightness: 0.72,
    body_size: 0.5,
    tone: 0.46,
    gain: 0.58,
)

drum_lpf    = LadderFilter(cutoff: 20khz, res: 0.06)
sub_sc      = Compressor(thresh: -16db, ratio: 2.8, attack: 8ms, release: 110ms)
keys_hpf    = HighPass(cutoff: 170hz, q: 0.707)
keys_lpf    = LadderFilter(cutoff: 20khz, res: 0.08)
keys_chorus = Chorus(rate: 0.36hz, depth: 0.28, mix: 0.26, mode: #ensemble)
keys_verb   = Reverb(mode: #plate, decay: 1.2s, damp: 0.08, width: 0.78, mix: 0.2)
keys_sc     = Compressor(thresh: -18db, ratio: 2.2, attack: 12ms, release: 140ms)
mel_hpf     = HighPass(cutoff: 280hz, q: 0.707)
mel_delay   = Delay(time: 3/16, feedback: 0.28, damp: 0.44, mix: 0.16)
tape        = TapeEffect(drive: 0.2, wow_depth: 0.16, flutter_depth: 0.08, mix: 0.24)
drum_comp   = Compressor(thresh: -18db, ratio: 6, attack: 0.2ms, release: 65ms)
warm_bed = PolySynth(
    voices: 6,
    waveform: #supersaw,
    osc2: #supersaw,
    osc_mix: 0.35,
    unison: 0.52,
    detune: 0.1,
    spread: 0.28,
    cutoff: 19khz,
    res: 0.05,
    attack: 120ms,
    decay: 650ms,
    sustain: 0.78,
    release: 620ms,
    gain: 0.42,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 5khz,
    peak2_gain: 3.6db,
    peak2_q: 0.85,
    high_freq: 7.2khz,
    high: 8.8db,
)
master_width = StereoImager(width: 1.18, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.8db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> drum_lpf -> drum_comp -> sub_mono
kick -> sub_sc.sidechain
kick -> keys_sc.sidechain
snare -> drum_lpf
hat -> drum_lpf
sub -> sub_sc -> sub_mono
keys -> keys_hpf -> keys_lpf -> keys_chorus -> keys_verb -> keys_sc -> tape -> sub_mono
pluck -> mel_hpf -> mel_delay -> keys_verb
warm_bed -> keys_hpf
sub_mono -> master_eq -> master_width

#coffee_intro 8bars {
    harmony  [Ebm9:1bar Ab9:1bar Cm7:1bar Fm9:1bar] * 2
    warm_bed harmony
    warm_bed.vel(0.62)
    kick  kick_pat.vel(0.84)
    snare snare_pat.vel(0.76)
    hat   hat_pat.vel(0.9)
    keys  harmony
    keys.vel(0.62)
    sub.follow(harmony, sub_pat).vel(0.74)
}
#warm_hook 8bars {
    harmony  [Ebm9:1bar Ab9:1bar Gbmaj9:1bar Bb9sus4:1bar] * 2
    warm_bed harmony
    warm_bed.vel(0.62)
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.78)
    keys  harmony
    keys.vel(0.66)
    pluck.follow(harmony, mel_b).vel(0.72)
    sub.follow(harmony, sub_pat).vel(0.82)
}
#late_fade 8bars {
    harmony [Ebm9:1bar Ab9:1bar Cm7:1bar Fm9:1bar] * 2
    hat   hat_pat.vel(0.56)
    keys  harmony
    keys.vel(0.58)
    pluck.follow(harmony, mel_a).vel(0.56)
    keys_lpf.cutoff 4.8khz -> 2.4khz over 8bars
}

song {
    #coffee_intro
    #warm_hook
    #late_fade
}
"#
            .to_string(),
        },
    ]
}
