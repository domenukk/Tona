//! Reference compositions for dub techno, melodic techno, and retro synthwave.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Techno and synthwave reference composition presets.
pub(super) fn techno_and_synthwave_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "concrete_monolith".to_string(),
            name: "Monolith: Hypnotic Dub Techno".to_string(),
            category: "Dub Techno".to_string(),
            description: "Spacious D Minor dub techno with narrow minor-7th stabs and sub rumble."
                .to_string(),
            code: r#"// === Monolith: Hypnotic Dub Techno ===

use "stdlib/instruments/bass.tona"

bpm: 124
root: D2
scale: #minor
harmony [Dm7:2bars Gm7:2bars Bbmaj7:2bars A7sus4:2bars]

// Sparse dub rhythms leaving space for delay and reverb tails
kick_4x4       = [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
kick_pat_intro = [x@0.88 _ _ _  x@0.84 _ _ _  x@0.88 _ _ _  x@0.84 _ _ _]
hat_off        = [_ _ x@0.58 _  _ _ x@0.66 _  _ _ x@0.54 _  _ _ x@0.68 x@0.36]
perc_pat       = [_ _ _ x@0.42  _ _ _ _  _ x@0.52 _ _  _ _ x@0.38 _]
stab_pat       = [x@0.8 _ _ _  _ _ x@0.68 _  x@0.62 _ _ _  _ _ x@0.58 _]
stab_var       = [x@0.82 _ _ _  _ _ x@0.66 _  _ _ x@0.56 _  _ _ x@0.52 _]
acid_low       = [1@0.56 _ 1@0.44 3@0.62  _ _ 5@0.52 _  1@0.58 _ 2@0.42 _  _ _ _ _]
acid_dev       = [1@0.68 _ 3@0.56 5@0.72  _ 1@0.48 7@0.64 _  3@0.58 _ 2@0.46 _  1@0.52 _ _ _]
sub_pat        = [1@0.78 _ _ _  1@0.64 _ 5@0.52 _  1@0.76 _ _ _  1@0.62 _ _ _]

macro dub_space = 0.5 {
    chord_delay.mix: 0.16..0.44,
    chord_verb.mix: 0.14..0.34,
}
macro filter_open = 0.5 {
    chord_lpf.cutoff: 9khz..18khz,
    acid_lpf.cutoff: 1.4khz..5.8khz,
}

kick  = Drum(type: #kick, tune: 48hz, decay: 340ms, punch: 0.35, tone: 0.42, gain: 0.2)
hat_c = Drum(type: #hat_closed, decay: 110ms, tone: 0.64, gain: 0.07)
perc = ModalSynth(
    material: #wood,
    structure: 0.42,
    brightness: 0.48,
    damp: 0.6,
    position: 0.38,
    voices: 4,
    gain: 0.08,
)
sub_rumble = SubBass(
    slop: 0,
    filter_env_amount: 0,
    waveform: #sine,
    waveform_secondary: #triangle,
    osc_mix: 0.22,
    cutoff: 190hz,
    res: 0.08,
    attack: 12ms,
    decay: 320ms,
    sustain: 0.45,
    release: 180ms,
    gain: 0.16,
)
dub_chord = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #square,
    osc_mix: 0.32,
    unison: 0.85,
    detune: 0.22,
    spread: 0.85,
    cutoff: 9.5khz,
    res: 0.16,
    filter_attack: 45ms,
    filter_decay: 260ms,
    filter_sustain: 0.78,
    filter_env_amount: 4.5,
    attack: 38ms,
    decay: 520ms,
    sustain: 0.74,
    release: 580ms,
    gain: 0.16,
)
acid_303 = Synth(
    osc1: #saw,
    cutoff: 4.8khz,
    res: 0.42,
    filter_attack: 18ms,
    filter_decay: 190ms,
    filter_sustain: 0.14,
    filter_env_amount: 5,
    attack: 4ms,
    decay: 220ms,
    sustain: 0.18,
    release: 110ms,
    glide: 35ms,
    gain: 0.11,
)

chord_hpf    = HighPass(cutoff: 220hz, q: 0.707)
chord_lpf    = LadderFilter(cutoff: 16khz, res: 0.14)
chord_chorus = Chorus(rate: 0.42hz, depth: 0.3, mix: 0.24, mode: #ensemble)
chord_delay  = PingPongDelay(time: 3/16, feedback: 0.42, damp: 0.26, mix: 0.2)
chord_verb   = Reverb(mode: #hall, decay: 2.1s, damp: 0.24, pre_delay: 28ms, width: 0.92, mix: 0.32)
chord_sc     = Compressor(thresh: -18db, ratio: 1.2, attack: 8ms, release: 140ms)

acid_hpf = HighPass(cutoff: 160hz, q: 0.707)
acid_lpf = LadderFilter(cutoff: 4.8khz, res: 0.28)
acid_del = Delay(time: 1/8, feedback: 0.28, damp: 0.35, mix: 0.16)
acid_sc  = Compressor(thresh: -18db, ratio: 3, attack: 6ms, release: 110ms)

sub_sc    = Compressor(thresh: -16db, ratio: 3.5, attack: 5ms, release: 95ms)
hat_lpf   = LadderFilter(cutoff: 18khz, res: 0.08)
perc_hpf  = HighPass(cutoff: 320hz, q: 0.707)
perc_verb = Reverb(mode: #plate, decay: 0.85s, damp: 0.42, width: 0.8, mix: 0.18)
warm_bed = PolySynth(
    voices: 12,
    waveform: #supersaw,
    osc2: #saw,
    osc_mix: 0.35,
    unison: 0.35,
    detune: 0.1,
    spread: 0.28,
    cutoff: 18.5khz,
    res: 0.05,
    attack: 220ms,
    decay: 650ms,
    sustain: 0.78,
    release: 620ms,
    gain: 0.92,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 3.8khz,
    peak2_gain: 3.4db,
    peak2_q: 0.85,
    high_freq: 7.5khz,
    high: 8.2db,
)
master_width = StereoImager(width: 1.35, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.6db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> sub_sc.sidechain
kick -> chord_sc.sidechain
kick -> acid_sc.sidechain
hat_c -> hat_lpf -> sub_mono
perc -> perc_hpf -> perc_verb -> sub_mono
sub_rumble -> sub_sc -> sub_mono
dub_chord -> chord_hpf -> chord_lpf -> chord_chorus -> chord_delay -> chord_verb -> chord_sc -> sub_mono
acid_303 -> acid_hpf -> acid_lpf -> acid_del -> acid_sc -> sub_mono
warm_bed -> chord_hpf
sub_mono -> master_eq -> master_width

// Narrow rootless-feel voicings in D Minor keep low-mids open for sub and kick
#intro_basement 8bars {
    harmony    [<F3 A3 C4>:2bars <Bb3 D4 F4>:2bars <F3 A3 C4>:2bars <G3 Bb3 D4>:2bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick       kick_pat_intro
    hat_c      hat_off.vel(0.68)
    perc       perc_pat.vel(0.62)
    sub_rumble sub_pat.vel(0.66)
    dub_chord  stab_pat
    acid_303   acid_low.vel(0.55)
    chord_lpf.cutoff 9khz -> 16khz over 8bars
}
#dub_drift 8bars {
    harmony    [<F3 A3 C4 E4>:2bars <G3 Bb3 D4 F4>:2bars <F3 A3 C4>:2bars <A3 C4 E4>:2bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick       kick_4x4.vel(0.92)
    hat_c      hat_off.vel(0.84)
    perc       perc_pat.vel(0.76)
    sub_rumble sub_pat.vel(0.86)
    dub_chord  stab_var
    acid_303   acid_dev.vel(0.72)
    chord_lpf.cutoff 11khz -> 17khz over 8bars
    acid_lpf.cutoff 3.2khz -> 6khz over 8bars
}
#breath_break 4bars {
    harmony   [<F3 A3 C4 E4>:2bars <G3 Bb3 D4 F4>:2bars]
    hat_c     hat_off.vel(0.56)
    perc      perc_pat.vel(0.58)
    dub_chord stab_pat
    chord_lpf.cutoff 8.2khz -> 4.2khz over 4bars
}
#main_groove 8bars {
    harmony    [<F3 A3 C4 E4>:2bars <G3 Bb3 D4 F4>:2bars <F3 A3 C4>:2bars <A3 C4 E4>:2bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick       kick_4x4.vel(0.94)
    hat_c      hat_off.vel(0.88)
    perc       perc_pat.vel(0.8)
    sub_rumble sub_pat.vel(0.88)
    dub_chord  stab_var
    acid_303   acid_dev.vel(0.78)
    chord_lpf.cutoff = 15khz
    acid_lpf.cutoff = 5.4khz
}

song {
    #intro_basement
    #dub_drift
    #breath_break
    #main_groove
}
"#
                .to_string(),
        },
        TonaPreset {
            id: "apex_techno".to_string(),
            name: "Apex: Melodic Techno".to_string(),
            category: "Melodic Techno".to_string(),
            description: "F Minor melodic techno with wavetable arps, FM plucks, and rolling sub."
                .to_string(),
            code: r#"// === Apex: Melodic Techno ===

use "stdlib/instruments/bass.tona"

bpm: 126
root: F2
scale: #minor
harmony [Fm9:2bars Db6:2bars Eb6:2bars Cm7:2bars]

kick_pat = [x@0.92 _ _ _  x@0.88 _ _ _  x@0.92 _ _ _  x@0.88 _ _ _]
clap_pat = [_ _ _ _  x@0.78 _ _ _  _ _ _ _  x@0.82 _ _ _]
hat_pat  = [_ _ x@0.66 _  _ _ x@0.72 _  _ _ x@0.64 _  _ _ x@0.74 x@0.38]
bass_pat = [_ 1@0.72 1@0.58 _  _ 1@0.74 1@0.54 _  _ 1@0.72 1@0.6 _  _ 1@0.76 3@0.58 _]
arp_a    = [1@0.64 _ 3@0.56 5@0.72  _ 7@0.62 5@0.54 _  3@0.66 _ 2@0.52 _  _ _ _ _]
arp_b    = [5@0.68 _ 7@0.62 8@0.76  _ 7@0.58 5@0.52 _  6@0.66 _ 5@0.56 3@0.48  _ _ _ _]
hook_mel = [_ _ _ _  5@0.66 _ _ 7@0.72  6@0.6 _ 5@0.54 _  _ _ _ _]

macro arp_morph = 0.45 {
    wt_arp.morph: 0.15..0.78,
    arp_lpf.cutoff: 2.2khz..9.8khz,
}
macro atmosphere = 0.5 {
    pad_verb.mix: 0.14..0.34,
    arp_delay.mix: 0.1..0.34,
}

kick = Drum(type: #kick, tune: 46hz, decay: 330ms, punch: 0.76, tone: 0.46, gain: 0.46)
clap = Drum(type: #clap, decay: 180ms, tone: 0.55, spread: 0.35, gain: 0.42)
hat  = Drum(type: #hat_closed, decay: 72ms, tone: 0.66, gain: 0.44)

sub = SubBass(
    slop: 0,
    filter_env_amount: 0,
    waveform: #sine,
    waveform_secondary: #saw,
    osc_mix: 0.18,
    cutoff: 360hz,
    res: 0.12,
    attack: 6ms,
    decay: 190ms,
    sustain: 0.32,
    release: 95ms,
    gain: 0.3,
)
wt_arp = Wavetable(
    morph: 0.42,
    cutoff: 11.5khz,
    res: 0.16,
    attack: 6ms,
    decay: 260ms,
    sustain: 0.12,
    release: 180ms,
    gain: 0.86,
)
fm_hook = Fm(
    algo: #dual_pair,
    op1_ratio: 1,
    op2_ratio: 2,
    op3_ratio: 1,
    op4_ratio: 3,
    op1_level: 0.86,
    op2_level: 0.36,
    op3_level: 0.44,
    op4_level: 0.18,
    op1_decay: 480ms,
    op1_sustain: 0.12,
    op1_release: 320ms,
    op2_decay: 210ms,
    op2_sustain: 0,
    op4_decay: 120ms,
    op4_sustain: 0,
    fm_depth: 0.68,
    feedback: 0.22,
    cutoff: 9.2khz,
    spread: 0.36,
    gain: 0.54,
)
pad = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.4,
    unison: 0.52,
    detune: 0.14,
    spread: 0.68,
    cutoff: 9.6khz,
    res: 0.08,
    attack: 420ms,
    decay: 900ms,
    sustain: 0.68,
    release: 850ms,
    gain: 0.66,
)

sub_sc     = Compressor(thresh: -16db, ratio: 3.8, attack: 5ms, release: 90ms)
arp_hpf    = HighPass(cutoff: 210hz, q: 0.707)
arp_lpf    = LadderFilter(cutoff: 8.8khz, res: 0.12)
arp_chorus = Chorus(rate: 0.48hz, depth: 0.3, mix: 0.44, mode: #ensemble)
arp_delay  = PingPongDelay(time: 3/16, feedback: 0.34, damp: 0.22, mix: 0.34)
arp_sc     = Compressor(thresh: -18db, ratio: 2.6, attack: 10ms, release: 120ms)
hook_hpf   = HighPass(cutoff: 260hz, q: 0.707)
pad_hpf    = HighPass(cutoff: 240hz, q: 0.707)
pad_verb   = Reverb(mode: #hall, decay: 2s, damp: 0.28, pre_delay: 24ms, width: 0.84, mix: 0.22)
pad_sc     = Compressor(thresh: -18db, ratio: 3, attack: 12ms, release: 150ms)
hat_lpf    = LadderFilter(cutoff: 18khz, res: 0.06)
sub_mono   = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 3.8khz,
    peak2_gain: 5.5db,
    peak2_q: 0.85,
    high_freq: 7.2khz,
    high: 9.2db,
)
master_width = StereoImager(width: 1.6, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 6db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> sub_sc.sidechain
kick -> arp_sc.sidechain
kick -> pad_sc.sidechain
clap -> sub_mono
hat -> hat_lpf -> sub_mono
sub -> sub_sc -> sub_mono
wt_arp -> arp_hpf -> arp_lpf -> arp_chorus -> arp_delay -> arp_sc -> sub_mono
fm_hook -> hook_hpf -> arp_delay
pad -> pad_hpf -> pad_verb -> pad_sc -> sub_mono
sub_mono -> master_eq -> master_width

#intro 8bars {
    harmony [Fm7:2bars Db6:2bars Eb6:2bars Cm7:2bars]
    kick kick_pat.vel(0.86)
    hat  hat_pat.vel(0.68)
    pad  harmony
    pad.vel(0.54)
    sub.follow(harmony, bass_pat).vel(0.76)
    wt_arp.follow(harmony, arp_a).vel(0.66)
    arp_lpf.cutoff 5.2khz -> 8.8khz over 8bars
}
#lift 8bars {
    harmony [Fm9:2bars Db6:2bars Eb6:2bars Cm7:2bars]
    kick kick_pat
    clap clap_pat.vel(0.76)
    hat  hat_pat.vel(0.82)
    sub.follow(harmony, bass_pat).vel(0.9)
    wt_arp.follow(harmony, arp_b).vel(0.78)
    fm_hook.follow(harmony, hook_mel).vel(0.74)
    pad  harmony
    pad.vel(0.58)
    arp_lpf.cutoff 7.8khz -> 11.2khz over 8bars
}
#breakdown 4bars {
    harmony [Db6:2bars Eb6:2bars]
    pad     harmony
    pad.vel(0.72)
    fm_hook.follow(harmony, hook_mel).vel(0.68)
    arp_lpf.cutoff 6.8khz -> 2.4khz over 4bars
}
#peak 8bars {
    harmony [Fm9:2bars Db6:2bars Eb6:2bars Cm7:2bars]
    kick kick_pat
    clap clap_pat.vel(0.84)
    hat  hat_pat.vel(0.86)
    sub.follow(harmony, bass_pat).vel(0.94)
    wt_arp.follow(harmony, arp_a).vel(0.82)
    fm_hook.follow(harmony, hook_mel).vel(0.78)
    pad  harmony
    pad.vel(0.56)
    arp_lpf.cutoff = 9.8khz
}

song {
    #intro
    #lift
    #breakdown
    #peak
}
"#
                .to_string(),
        },
        TonaPreset {
            id: "neon_horizon".to_string(),
            name: "Neon Horizon: Retro Synthwave".to_string(),
            category: "Synthwave".to_string(),
            description: "Warm A Minor retro synthwave with unison analog lead and octave bass."
                .to_string(),
            code: r#"// === Neon Horizon: Retro Synthwave ===

use "stdlib/instruments/bass.tona"

bpm: 108
root: A2
scale: #minor
harmony [Am9:2bars Fmaj7:2bars Cmaj7:2bars G6:2bars]

kick_pat  = [x@0.9 _ _ _  _ _ _ _  x@0.88 _ _ _  _ _ _ _]
snare_pat = [_ _ _ _  x@0.86 _ _ _  _ _ _ _  x@0.9 _ _ _]
hat_pat   = [x@0.54 _ x@0.42 _  x@0.58 _ x@0.44 _  x@0.54 _ x@0.42 _  x@0.6 _ x@0.48 _]
bass_oct  = [1@0.84 _ 8@0.64 _  1@0.78 _ 8@0.6 _  1@0.84 _ 8@0.64 _  1@0.76 _ 5@0.62 _]
// Spacious pentatonic/Aeolian melody with deliberate rests and soft phrasing
lead_a = [5@0.72 _ _ 3@0.58  2@0.64 _ _ _  1@0.6 _ 3@0.68 5@0.74  _ _ _ _]
lead_b = [8@0.76 _ _ 7@0.62  5@0.68 _ 3@0.56 _  2@0.62 _ _ _  _ _ _ _]

macro warmth = 0.45 {
    pad_lpf.cutoff: 3.5khz..16khz,
    pad_chorus.mix: 0.14..0.28,
}
macro shimmer = 0.5 {
    lead_delay.mix: 0.1..0.26,
    snare_verb.mix: 0.16..0.34,
}

kick  = Drum(type: #kick, tune: 52hz, decay: 280ms, punch: 0.74, tone: 0.48, gain: 0.46)
snare = Drum(type: #snare, tune: 185hz, decay: 230ms, snappy: 0.4, tone: 0.52, gain: 0.3)
hat   = Drum(type: #hat_closed, decay: 58ms, tone: 0.56, gain: 0.46)

bass = SubBass(
    slop: 0,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.36,
    cutoff: 1.45khz,
    res: 0.16,
    filter_attack: 5ms,
    filter_decay: 170ms,
    filter_sustain: 0.22,
    filter_env_amount: 3.4,
    attack: 5ms,
    decay: 210ms,
    sustain: 0.35,
    release: 110ms,
    gain: 0.44,
)
pad = PolySynth(
    voices: 8,
    waveform: #saw,
    osc2: #triangle,
    osc_mix: 0.38,
    unison: 0.56,
    detune: 0.14,
    spread: 0.44,
    cutoff: 16.5khz,
    res: 0.08,
    attack: 320ms,
    decay: 750ms,
    sustain: 0.72,
    release: 780ms,
    gain: 0.5,
)
lead = Howler(
    model: 0,
    color: 0.52,
    timbre: 0.42,
    unison: 4,
    cutoff: 7.4khz,
    res: 0.35,
    attack: 14ms,
    decay: 420ms,
    gain: 0.34,
)

bass_sc    = Compressor(thresh: -16db, ratio: 3.2, attack: 6ms, release: 100ms)
snare_verb = Reverb(mode: #gated, decay: 0.48s, damp: 0.32, pre_delay: 14ms, width: 0.78, mix: 0.24)
hat_lpf    = LadderFilter(cutoff: 19khz, res: 0.06)
pad_hpf    = HighPass(cutoff: 210hz, q: 0.707)
pad_lpf    = LadderFilter(cutoff: 16khz, res: 0.08)
pad_chorus = Chorus(rate: 0.42hz, depth: 0.26, mix: 0.2, mode: #ensemble)
pad_sc     = Compressor(thresh: -18db, ratio: 2.6, attack: 12ms, release: 160ms)
lead_hpf   = HighPass(cutoff: 280hz, q: 0.707)
lead_lpf   = LadderFilter(cutoff: 16.5khz, res: 0.08)
lead_delay = PingPongDelay(time: 3/16, feedback: 0.3, damp: 0.36, mix: 0.18)
lead_verb  = Reverb(mode: #plate, decay: 1.4s, damp: 0.34, pre_delay: 22ms, width: 0.8, mix: 0.16)
sub_mono   = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 3.8khz,
    peak2_gain: 5.5db,
    peak2_q: 0.85,
    high_freq: 8.2khz,
    high: 11.2db,
)
master_width = StereoImager(width: 1.6, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 1.8db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> bass_sc.sidechain
kick -> pad_sc.sidechain
snare -> hat_lpf -> snare_verb -> sub_mono
hat -> hat_lpf -> sub_mono
bass -> bass_sc -> sub_mono
pad -> pad_hpf -> pad_lpf -> pad_chorus -> pad_sc -> sub_mono
lead -> lead_hpf -> lead_lpf -> lead_delay -> lead_verb -> sub_mono
sub_mono -> master_eq -> master_width

#coast_intro 8bars {
    harmony [Am9:2bars Fmaj7:2bars Cmaj7:2bars G6:2bars]
    pad  harmony
    pad.vel(0.66)
    bass.follow(harmony, bass_oct).vel(0.72)
    hat  hat_pat.vel(0.62)
    pad_lpf.cutoff 8.5khz -> 16khz over 8bars
}
#sunset_drive 8bars {
    harmony [Am9:2bars Fmaj7:2bars Cmaj7:2bars G6:2bars]
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.82)
    bass.follow(harmony, bass_oct).vel(0.88)
    pad   harmony
    pad.vel(0.62)
    lead.follow(harmony, lead_a).vel(0.74)
}
#quiet_bridge 4bars {
    harmony [Fmaj7:2bars Em7:2bars]
    pad  harmony
    pad.vel(0.68)
    lead.follow(harmony, lead_a).vel(0.58)
}
#horizon_chorus 8bars {
    harmony [Am9:2bars Fmaj7:2bars Cmaj7:2bars G6:2bars]
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.86)
    bass.follow(harmony, bass_oct).vel(0.92)
    pad   harmony
    pad.vel(0.64)
    lead.follow(harmony, lead_b).vel(0.78)
}

song {
    #coast_intro
    #sunset_drive
    #quiet_bridge
    #horizon_chorus
}
"#
                .to_string(),
        },
    ]
}
