//! Extended sketch preset compositions: darksynth, progressive house, and electro-funk.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Extended sketch preset compositions.
pub(super) fn extended_sketch_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "cyberpunk_synthwave_arp".to_string(),
            name: "Nightfall Darksynth Arp".to_string(),
            category: "Dark Electro / Darksynth".to_string(),
            description: "C Minor darksynth with pulsing wavetable arp and additive counter-line."
                .to_string(),
            code: r#"// === Nightfall Dark Electro Arp ===

use "stdlib/instruments/bass.tona"

bpm: 116
root: C2
scale: #minor
harmony [Cm7:2bars Abmaj7:2bars Fm7:2bars G7sus4:2bars]

kick_pat  = [x@0.9 _ _ _  x@0.86 _ _ _  x@0.9 _ _ _  x@0.86 _ _ _]
snare_pat = [_ _ _ _  x@0.84 _ _ _  _ _ _ _  x@0.88 _ _ _]
hat_pat   = [_ _ x@0.6 _  _ _ x@0.66 _  _ _ x@0.58 _  _ _ x@0.68 x@0.38]
arp_pat   = [1@0.72 _ 5@0.58 8@0.68  _ 5@0.54 3@0.62 _  1@0.7 _ 5@0.56 7@0.66  _ 5@0.52 _ _]
bass_pat  = [1@0.86 _ _ 1@0.62  _ _ 1@0.78 _  1@0.84 _ _ 1@0.6  _ _ 5@0.66 _]
// Haunting sparse counter-melody that answers the arp without crowding it
flute_a = [_ _ _ _  _ _ _ _  5@0.62 _ _ 6@0.66  5@0.56 _ 3@0.5 _]
flute_b = [8@0.68 _ _ _  7@0.6 _ _ _  5@0.56 _ _ _  _ _ _ _]

macro pulse = 0.5 {
    arp_lpf.cutoff: 1.8khz..7.4khz,
    arp_wt.morph: 0.2..0.72,
}
macro echo = 0.45 {
    arp_del.mix: 0.1..0.28,
    lead_verb.mix: 0.14..0.32,
}

kick  = Drum(type: #kick, tune: 48hz, decay: 290ms, punch: 0.76, tone: 0.46, gain: 0.36)
snare = Drum(type: #snare, tune: 180hz, decay: 210ms, snappy: 0.58, tone: 0.5, gain: 0.2)
hat   = Drum(type: #hat_closed, decay: 54ms, tone: 0.58, gain: 0.26)

bass = SubBass(
    slop: 0,
    filter_env_amount: 0,
    waveform: #saw,
    waveform_secondary: #sine,
    osc_mix: 0.42,
    cutoff: 680hz,
    res: 0.14,
    attack: 5ms,
    decay: 220ms,
    sustain: 0.34,
    release: 100ms,
    gain: 0.32,
)
arp_wt = Wavetable(
    morph: 0.48,
    cutoff: 12khz,
    res: 0.18,
    attack: 4ms,
    decay: 190ms,
    sustain: 0.38,
    release: 130ms,
    gain: 0.88,
)
flute = Additive(
    partials: 6,
    tilt: -0.26,
    odd_even: 0.35,
    brightness: 0.72,
    attack: 65ms,
    decay: 480ms,
    sustain: 0.56,
    release: 420ms,
    spread: 0.38,
    cutoff: 5.6khz,
    gain: 0.64,
)

bass_sc    = Compressor(thresh: -16db, ratio: 3.4, attack: 5ms, release: 95ms)
arp_hpf    = HighPass(cutoff: 200hz, q: 0.707)
arp_lpf    = LadderFilter(cutoff: 16.5khz, res: 0.14)
arp_chorus = Chorus(rate: 0.44hz, depth: 0.3, mix: 0.44, mode: #ensemble)
arp_del    = PingPongDelay(time: 3/16, feedback: 0.32, damp: 0.34, mix: 0.18)
arp_sc     = Compressor(thresh: -18db, ratio: 2.8, attack: 8ms, release: 120ms)
lead_hpf   = HighPass(cutoff: 280hz, q: 0.707)
lead_verb  = Reverb(mode: #hall, decay: 1.8s, damp: 0.32, pre_delay: 26ms, width: 0.82, mix: 0.22)
hat_lpf    = LadderFilter(cutoff: 18.5khz, res: 0.06)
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
    gain: 0.42,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 3.8khz,
    peak2_gain: 2.8db,
    peak2_q: 0.85,
    high_freq: 7.2khz,
    high: 11.2db,
)
master_width = StereoImager(width: 1.22, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.6db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> bass_sc.sidechain
kick -> arp_sc.sidechain
snare -> hat_lpf
hat -> hat_lpf -> sub_mono
bass -> bass_sc -> sub_mono
arp_wt -> arp_hpf -> arp_lpf -> arp_chorus -> arp_del -> arp_sc -> sub_mono
flute -> lead_hpf -> lead_verb -> sub_mono
warm_bed -> arp_hpf
sub_mono -> master_eq -> master_width

#intro_pulse 8bars {
    harmony  [Cm7:2bars Abmaj7:2bars Fm7:2bars G7sus4:2bars]
    warm_bed harmony
    warm_bed.vel(0.58)
    kick kick_pat.vel(0.84)
    hat  hat_pat.vel(0.68)
    arp_wt.follow(harmony, arp_pat).vel(0.66)
    flute.follow(harmony, flute_a).vel(0.64)
    arp_lpf.cutoff 8.5khz -> 16khz over 8bars
}
#city_drive 8bars {
    harmony  [Cm7:2bars Abmaj7:2bars Fm7:2bars G7sus4:2bars]
    warm_bed harmony
    warm_bed.vel(0.58)
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.82)
    bass.follow(harmony, bass_pat).vel(0.88)
    arp_wt.follow(harmony, arp_pat).vel(0.76)
    flute.follow(harmony, flute_a).vel(0.74)
}
#shadow_break 4bars {
    harmony [Abmaj7:2bars G7sus4:2bars]
    arp_wt.follow(harmony, arp_pat).vel(0.56)
    flute.follow(harmony, flute_b).vel(0.68)
    arp_lpf.cutoff 4.6khz -> 2khz over 4bars
}
#final_run 8bars {
    harmony  [Cm7:2bars Abmaj7:2bars Fm7:2bars G7sus4:2bars]
    warm_bed harmony
    warm_bed.vel(0.58)
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.86)
    bass.follow(harmony, bass_pat).vel(0.92)
    arp_wt.follow(harmony, arp_pat).vel(0.8)
    flute.follow(harmony, flute_b).vel(0.76)
    arp_lpf.cutoff = 15.5khz
}

song {
    #intro_pulse
    #city_drive
    #shadow_break
    #final_run
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "titan_protocol".to_string(),
            name: "Titan: Progressive Melodic House".to_string(),
            category: "Progressive House".to_string(),
            description:
                "D Minor progressive house building into a spacious FM pluck and bass drop."
                    .to_string(),
            code: r#"// === Titan: Progressive Melodic House ===

use "stdlib/instruments/bass.tona"

bpm: 128
root: D2
scale: #minor
harmony [Dm9:2bars Bbmaj7:2bars Gm7:2bars A7sus4:2bars]

kick_pat = [x@0.92 _ _ _  x@0.88 _ _ _  x@0.92 _ _ _  x@0.88 _ _ _]
clap_pat = [_ _ _ _  x@0.8 _ _ _  _ _ _ _  x@0.84 _ _ _]
hat_c_p  = [x@0.48 _ x@0.6 _  x@0.46 _ x@0.62 _  x@0.48 _ x@0.6 _  x@0.5 _ x@0.64 _]
hat_o_p  = [_ _ x@0.62 _  _ _ x@0.66 _  _ _ x@0.62 _  _ _ x@0.68 _]
perc_p   = [_ _ _ x@0.48  _ _ _ _  _ x@0.56 _ _  _ _ x@0.44 _]
acid_p   = [1@0.78 _ 1@0.54 3@0.7  _ 5@0.62 _ _  1@0.76 _ 3@0.58 _  5@0.68 _ _ _]
lead_a   = [5@0.7 _ 7@0.62 _  8@0.76 _ _ _  7@0.64 _ 5@0.56 _  3@0.52 _ _ _]
lead_b   = [8@0.74 _ 9@0.68 _  8@0.66 _ 7@0.58 _  5@0.64 _ _ _  _ _ _ _]

macro drive_filter = 0.5 {
    acid_lpf.cutoff: 1khz..4.6khz,
    pad_lpf.cutoff: 1.8khz..6.2khz,
}
macro space = 0.45 {
    lead_del.mix: 0.1..0.28,
    pad_verb.mix: 0.14..0.34,
}

kick  = Drum(type: #kick, tune: 48hz, decay: 320ms, punch: 0.78, tone: 0.46, gain: 0.56)
clap  = Drum(type: #clap, decay: 175ms, tone: 0.56, spread: 0.34, gain: 0.44)
hat_c = Drum(type: #hat_closed, decay: 44ms, tone: 0.62, gain: 0.4)
hat_o = Drum(type: #hat_open, decay: 165ms, tone: 0.54, gain: 0.26)
perc_metal = ModalSynth(
    material: #metal,
    structure: 0.5,
    brightness: 0.48,
    damp: 0.66,
    position: 0.4,
    voices: 4,
    gain: 0.26,
)
acid_303 = SubBass(
    slop: 0,
    waveform: #saw,
    waveform_secondary: #sine,
    osc_mix: 0.32,
    cutoff: 1.9khz,
    res: 0.34,
    filter_attack: 4ms,
    filter_decay: 185ms,
    filter_sustain: 0.18,
    filter_env_amount: 4.4,
    attack: 4ms,
    decay: 210ms,
    sustain: 0.28,
    release: 100ms,
    glide: 28ms,
    gain: 0.44,
)
arp_lead = Fm(
    algo: #split,
    op1_ratio: 1,
    op2_ratio: 2,
    op3_ratio: 4,
    op4_ratio: 7,
    op1_level: 0.88,
    op2_level: 0.48,
    op3_level: 0.32,
    op4_level: 0.18,
    op1_decay: 420ms,
    op1_sustain: 0.08,
    op1_release: 280ms,
    op2_decay: 180ms,
    op2_sustain: 0,
    op3_decay: 120ms,
    op3_sustain: 0,
    op4_decay: 70ms,
    op4_sustain: 0,
    fm_depth: 0.76,
    feedback: 0.2,
    cutoff: 11.2khz,
    spread: 0.38,
    gain: 0.58,
)
pad = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #triangle,
    osc_mix: 0.36,
    unison: 0.52,
    detune: 0.14,
    spread: 0.42,
    cutoff: 11khz,
    res: 0.08,
    attack: 360ms,
    decay: 820ms,
    sustain: 0.68,
    release: 720ms,
    gain: 0.54,
)

acid_lpf   = LadderFilter(cutoff: 5.8khz, res: 0.24)
acid_sc    = Compressor(thresh: -16db, ratio: 3.6, attack: 5ms, release: 92ms)
lead_hpf   = HighPass(cutoff: 260hz, q: 0.707)
lead_del   = PingPongDelay(time: 3/16, feedback: 0.32, damp: 0.34, mix: 0.18)
lead_sc    = Compressor(thresh: -18db, ratio: 2.4, attack: 10ms, release: 120ms)
pad_hpf    = HighPass(cutoff: 240hz, q: 0.707)
pad_lpf    = LadderFilter(cutoff: 17khz, res: 0.08)
pad_chorus = Chorus(rate: 0.4hz, depth: 0.3, mix: 0.44, mode: #ensemble)
pad_verb   = Reverb(mode: #hall, decay: 2s, damp: 0.3, pre_delay: 24ms, width: 0.84, mix: 0.22)
pad_sc     = Compressor(thresh: -18db, ratio: 3, attack: 12ms, release: 150ms)
perc_hpf   = HighPass(cutoff: 380hz, q: 0.707)
hat_lpf    = LadderFilter(cutoff: 17.5khz, res: 0.06)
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
    comp_makeup: 3.4db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> acid_sc.sidechain
kick -> lead_sc.sidechain
kick -> pad_sc.sidechain
clap -> sub_mono
hat_c -> hat_lpf -> sub_mono
hat_o -> hat_lpf
perc_metal -> perc_hpf -> sub_mono
acid_303 -> acid_lpf -> acid_sc -> sub_mono
arp_lead -> lead_hpf -> lead_del -> lead_sc -> sub_mono
pad -> pad_hpf -> pad_lpf -> pad_chorus -> pad_verb -> pad_sc -> sub_mono
sub_mono -> master_eq -> master_width

#intro 8bars {
    harmony [Dm9:2bars Bbmaj7:2bars Gm7:2bars A7sus4:2bars]
    kick  kick_pat.vel(0.84)
    hat_c hat_c_p.vel(0.64)
    pad   harmony
    pad.vel(0.56)
    pad_lpf.cutoff 11khz -> 17khz over 8bars
}
#build 8bars {
    harmony [Dm9:2bars Bbmaj7:2bars Gm7:2bars A7sus4:2bars]
    clap     clap_pat.vel(0.68)
    hat_c    hat_c_p.vel(0.76)
    arp_lead.follow(harmony, lead_a).vel(0.66)
    pad      harmony
    pad.vel(0.68)
    acid_lpf.cutoff 1.1khz -> 3khz over 8bars
    pad_lpf.cutoff 12khz -> 17.5khz over 8bars
}
#drop_a 8bars {
    harmony    [Dm9:2bars Bbmaj7:2bars Gm7:2bars A7sus4:2bars]
    kick       kick_pat
    clap       clap_pat
    hat_c      hat_c_p.vel(0.82)
    hat_o      hat_o_p.vel(0.78)
    perc_metal perc_p.vel(0.76)
    acid_303.follow(harmony, acid_p).vel(0.88)
    arp_lead.follow(harmony, lead_b).vel(0.78)
    pad        harmony
    pad.vel(0.54)
    acid_lpf.cutoff = 6.4khz
}
#outro 8bars {
    harmony [Dm9:2bars Bbmaj7:2bars Gm7:2bars A7sus4:2bars]
    kick  kick_pat.vel(0.84)
    hat_c hat_c_p.vel(0.64)
    pad   harmony
    pad.vel(0.52)
    pad_lpf.cutoff 4.2khz -> 1.6khz over 8bars
}

song {
    #intro
    #build
    #drop_a
    #outro
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "pocket_sequencer_cyber_jam".to_string(),
            name: "Electro-Funk Boogie Jam".to_string(),
            category: "Electro-Funk".to_string(),
            description: "G Dorian electro-funk groove with syncopated bass and crisp 9th stabs."
                .to_string(),
            code: r#"// === Electro-Funk Boogie Jam ===

use "stdlib/instruments/keys.tona"

bpm: 114
swing: 0.16
root: G2
scale: #dorian
harmony [Gm9:2bars C9:2bars Dm7:2bars C9:2bars]

kick_pat  = [x@0.9 _ _ _  _ _ x@0.72 _  _ _ x@0.86 _  _ _ _ _]
snare_pat = [_ _ _ _  x@0.88 _ _ _  _ _ _ _  x@0.9 _ _ x@0.38]
hat_pat   = [x@0.58 _ x@0.42 _  x@0.62 _ x@0.46 _  x@0.58 _ x@0.42 _  x@0.58 _ x@0.44 _]
// Syncopated 16th-note boogie bass with ghost-note velocities and rests
funk_bass = [1@0.88 _ 1@0.44 3@0.68  _ _ 5@0.82 _  8@0.74 _ 5@0.56 _  3@0.72 _ _ _]
stab_pat  = [x@0.8 _ _ x@0.68  _ _ x@0.62 _  x@0.72 _ x@0.64 _  _ _ _ _]
hook_a    = [_ _ _ _  7@0.68 _ 5@0.58 _  3@0.62 _ _ _  _ _ _ _]
hook_b    = [8@0.72 _ 7@0.62 _  5@0.66 _ 3@0.54 _  2@0.6 _ _ _  _ _ _ _]

macro funk_filter = 0.5 {
    bass.cutoff: 380hz..780hz,
    keys_lpf.cutoff: 10khz..19khz,
}
macro groove_space = 0.45 {
    hook_del.mix: 0.08..0.24,
    keys_verb.mix: 0.1..0.26,
}

kick  = Drum(type: #kick, tune: 52hz, decay: 240ms, punch: 0.32, tone: 0.42, gain: 0.11)
snare = Drum(type: #snare, tune: 192hz, decay: 185ms, snappy: 0.32, tone: 0.52, gain: 0.06)
hat   = Drum(type: #hat_closed, decay: 120ms, tone: 0.72, gain: 0.1)

bass = Synth(
    osc1: #triangle,
    osc2: #sine,
    osc_mix: 0.3,
    cutoff: 520hz,
    res: 0.1,
    filter_attack: 16ms,
    filter_decay: 140ms,
    filter_sustain: 0.16,
    filter_env_amount: 2.2,
    attack: 18ms,
    decay: 180ms,
    sustain: 0.26,
    release: 150ms,
    gain: 0.32,
)
keys = TinePiano(cutoff: 12khz, release: 680ms, gain: 0.18)
hook = Howler(
    model: 1,
    color: 0.44,
    timbre: 0.36,
    unison: 3,
    cutoff: 4.8khz,
    res: 0.45,
    attack: 8ms,
    decay: 260ms,
    gain: 0.24,
)

bass_sc     = Compressor(thresh: -16db, ratio: 3.2, attack: 5ms, release: 85ms)
keys_hpf    = HighPass(cutoff: 220hz, q: 0.707)
keys_lpf    = LadderFilter(cutoff: 16.5khz, res: 0.08)
keys_chorus = Chorus(rate: 0.46hz, depth: 0.3, mix: 0.28, mode: #ensemble)
keys_sc     = Compressor(thresh: -18db, ratio: 2.4, attack: 10ms, release: 130ms)
keys_verb   = Reverb(mode: #plate, decay: 1s, damp: 0.1, width: 0.78, mix: 0.16)
hook_hpf    = HighPass(cutoff: 520hz, q: 0.707)
hook_del    = PingPongDelay(time: 1/8, feedback: 0.26, damp: 0.36, mix: 0.36)
hat_lpf     = LadderFilter(cutoff: 12.5khz, res: 0.06)
warm_bed = PolySynth(
    voices: 12,
    waveform: #supersaw,
    osc2: #supersaw,
    osc_mix: 0.35,
    unison: 0.52,
    detune: 0.1,
    spread: 0.28,
    cutoff: 19khz,
    res: 0.05,
    attack: 180ms,
    decay: 650ms,
    sustain: 0.78,
    release: 620ms,
    keyboard_pan: 0,
    gain: 0.44,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -7.5db,
    peak1_q: 0.85,
    peak2_freq: 5.2khz,
    peak2_gain: 3.2db,
    peak2_q: 0.85,
    high_freq: 7.2khz,
    high: 8.6db,
)
master_width = StereoImager(width: 1.18, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.4db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> bass_sc.sidechain
kick -> keys_sc.sidechain
snare -> hat_lpf
hat -> hat_lpf -> sub_mono
bass -> bass_sc -> sub_mono
keys -> keys_hpf -> keys_lpf -> keys_chorus -> keys_verb -> keys_sc -> sub_mono
hook -> hook_hpf -> hook_del -> keys_verb
warm_bed -> keys_hpf
sub_mono -> master_eq -> master_width

#pocket_in 8bars {
    harmony  [Gm9:2bars C9:2bars Dm7:2bars C9:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick  kick_pat.vel(0.86)
    snare snare_pat.vel(0.8)
    hat   hat_pat.vel(0.72)
    bass.follow(harmony, funk_bass).vel(0.82)
}
#boogie_verse 8bars {
    harmony  [Gm9:2bars C9:2bars Dm7:2bars C9:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.84)
    bass.follow(harmony, funk_bass).vel(0.9)
    keys  stab_pat
    hook.follow(harmony, hook_a).vel(0.72)
}
#keys_break 4bars {
    harmony [Gm9:2bars C9:2bars]
    hat  hat_pat.vel(0.6)
    keys stab_pat
    hook.follow(harmony, hook_a).vel(0.64)
}
#boogie_out 8bars {
    harmony  [Gm9:2bars C9:2bars Dm7:2bars C9:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.86)
    bass.follow(harmony, funk_bass).vel(0.92)
    keys  stab_pat
    hook.follow(harmony, hook_b).vel(0.76)
}

song {
    #pocket_in
    #boogie_verse
    #keys_break
    #boogie_out
}
"#
            .to_string(),
        },
    ]
}
