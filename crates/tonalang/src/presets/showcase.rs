//! Showcase composition presets: boom-bap hip-hop, nu-disco breakbeat, and modal jazz.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Showcase composition presets.
pub(super) fn showcase_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "pocket_sampler_hiphop_groove".to_string(),
            name: "Soulful Boom-Bap Groove".to_string(),
            category: "Hip-Hop / Boom-Bap".to_string(),
            description: "Dusty C Minor boom-bap with warm tine chords and plucked upright bass."
                .to_string(),
            code: r#"// === Soulful Boom-Bap Groove ===

use "stdlib/instruments/keys.tona"

bpm: 90
swing: 0.24
root: C2
scale: #minor
harmony [Cm9:2bars Fm9:2bars Abmaj7:2bars G7sus4:2bars]

kick_pat  = [x@0.9 _ _ _  _ _ _ x@0.56  x@0.82 _ x@0.68 _  _ _ _ _]
snare_pat = [_ _ _ _  x@0.88 _ _ _  _ _ _ _  x@0.9 _ _ x@0.32]
hat_pat   = [x@0.54 _ x@0.38 _  x@0.58 _ x@0.42 _  x@0.52 _ x@0.36 _  x@0.6 _ x@0.44 _]
// Melodic upright-style bass walking subtly around chord roots
bass_pat = [1@0.86 _ _ _  _ _ 5@0.64 _  1@0.78 _ 3@0.58 _  _ _ 8@0.52 _]
// Soft vibraphone counter-melody entering only on the hook
vibe_a = [_ _ _ _  _ _ 5@0.56 _  3@0.52 _ 2@0.48 _  _ _ _ _]
vibe_b = [7@0.6 _ _ _  5@0.54 _ _ _  _ _ _ _  _ _ _ _]

macro dust = 0.45 {
    keys_lpf.cutoff: 2.8khz..7.4khz,
    tape.mix: 0.12..0.34,
}
macro room = 0.45 {
    room_verb.mix: 0.1..0.28,
    vibe_del.mix: 0.08..0.24,
}

kick  = Drum(type: #kick, tune: 52hz, decay: 240ms, punch: 0.72, tone: 0.38, gain: 0.28)
snare = Drum(type: #snare, tune: 184hz, decay: 195ms, snappy: 0.62, tone: 0.48, gain: 0.16)
hat   = Drum(type: #hat_closed, decay: 92ms, tone: 0.82, gain: 0.26)

bass = Waveguide(
    damp: 0.56,
    feedback: 0.78,
    brightness: 0.28,
    body_size: 0.68,
    tone: 0.34,
    gain: 0.44,
)
keys = TinePiano(cutoff: 11.6khz, release: 780ms, gain: 0.54)
vibes = ModalSynth(
    material: #metal,
    structure: 0.44,
    brightness: 0.72,
    damp: 0.48,
    position: 0.42,
    voices: 6,
    gain: 0.52,
)

drum_lpf    = LadderFilter(cutoff: 16.5khz, res: 0.06)
drum_comp   = Compressor(thresh: -18db, ratio: 6, attack: 0.2ms, release: 65ms)
bass_lpf    = LadderFilter(cutoff: 520hz, res: 0.08)
bass_sc     = Compressor(thresh: -16db, ratio: 2.8, attack: 6ms, release: 95ms)
keys_hpf    = HighPass(cutoff: 185hz, q: 0.707)
keys_lpf    = LadderFilter(cutoff: 10.4khz, res: 0.08)
keys_chorus = Chorus(rate: 0.36hz, depth: 0.28, mix: 0.26, mode: #ensemble)
keys_sc     = Compressor(thresh: -18db, ratio: 2.4, attack: 10ms, release: 130ms)
vibe_hpf    = HighPass(cutoff: 320hz, q: 0.707)
vibe_del    = Delay(time: 3/16, feedback: 0.26, damp: 0.42, mix: 0.14)
room_verb   = Reverb(mode: #plate, decay: 1.15s, damp: 0.38, width: 0.78, mix: 0.18)
tape        = TapeEffect(drive: 0.18, wow_depth: 0.12, flutter_depth: 0.06, mix: 0.22)
warm_bed = PolySynth(
    voices: 6,
    waveform: #supersaw,
    osc2: #saw,
    osc_mix: 0.35,
    unison: 0.52,
    detune: 0.1,
    spread: 0.26,
    cutoff: 18.5khz,
    res: 0.05,
    attack: 120ms,
    decay: 650ms,
    sustain: 0.78,
    release: 620ms,
    gain: 0.34,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -7.5db,
    peak1_q: 0.85,
    peak2_freq: 5.2khz,
    peak2_gain: 6.6db,
    peak2_q: 0.85,
    high_freq: 7.5khz,
    high: 14db,
)
master_width = StereoImager(width: 1.16, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.8db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> drum_lpf -> drum_comp -> sub_mono
kick -> bass_sc.sidechain
kick -> keys_sc.sidechain
snare -> drum_lpf
hat -> drum_lpf
bass -> bass_lpf -> bass_sc -> sub_mono
keys -> keys_hpf -> keys_lpf -> keys_chorus -> room_verb -> keys_sc -> tape -> sub_mono
vibes -> vibe_hpf -> vibe_del -> room_verb
warm_bed -> keys_hpf
sub_mono -> master_eq -> master_width

#verse_a 8bars {
    harmony  [Cm9:2bars Fm9:2bars Abmaj7:2bars G7sus4:2bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick  kick_pat.vel(0.88)
    snare snare_pat.vel(0.84)
    hat   hat_pat.vel(0.72)
    bass.follow(harmony, bass_pat).vel(0.82)
    keys  harmony
    keys.vel(0.62)
}
#hook_b 8bars {
    harmony  [Cm9:2bars Fm9:2bars Abmaj7:2bars G7sus4:2bars]
    warm_bed harmony
    warm_bed.vel(0.62)
    kick  kick_pat
    snare snare_pat
    hat   hat_pat.vel(0.82)
    bass.follow(harmony, bass_pat).vel(0.88)
    keys  harmony
    keys.vel(0.66)
    vibes.follow(harmony, vibe_b).vel(0.7)
}
#dusty_out 8bars {
    harmony [Cm9:2bars Fm9:2bars Abmaj7:2bars G7sus4:2bars]
    kick  kick_pat.vel(0.78)
    hat   hat_pat.vel(0.6)
    keys  harmony
    keys.vel(0.58)
    vibes.follow(harmony, vibe_a).vel(0.56)
    keys_lpf.cutoff 5.2khz -> 2.8khz over 8bars
}

song {
    #verse_a
    #hook_b
    #dusty_out
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "punch_in_circus".to_string(),
            name: "Funky Nu-Disco Breakbeat".to_string(),
            category: "Nu-Disco / Breakbeat".to_string(),
            description:
                "Bouncy 126 BPM A Minor breakbeat with 9th chord sweeps and FM pluck hook."
                    .to_string(),
            code: r#"// === Funky Nu-Disco Breakbeat ===

use "stdlib/instruments/bass.tona"

bpm: 126
swing: 0.14
root: A2
scale: #minor
harmony [Am9:2bars Dm9:2bars G9:2bars Cmaj7:2bars]

kick_pat  = [x@0.9 _ _ _  _ _ x@0.76 _  _ _ x@0.88 _  _ _ _ _]
snare_pat = [_ _ _ _  x@0.86 _ _ _  _ _ _ _  x@0.9 _ _ _]
hat_pat   = [x@0.52 _ x@0.66 _  x@0.54 _ x@0.68 _  x@0.52 _ x@0.66 _  x@0.58 _ x@0.7 x@0.4]
bass_oct  = [1@0.88 _ 8@0.68 _  _ 1@0.72 5@0.64 _  1@0.86 _ 8@0.66 _  _ _ 3@0.62 _]
stab_pat  = [x@0.8 _ _ _  _ _ x@0.68 _  x@0.64 _ _ _  _ _ x@0.6 _]
pluck_a   = [_ _ _ _  5@0.68 _ 3@0.58 _  2@0.64 _ _ _  _ _ _ _]
pluck_b   = [8@0.72 _ 7@0.64 _  5@0.66 _ _ _  3@0.58 _ 5@0.62 _  _ _ _ _]

macro disco_sweep = 0.5 {
    chord_lpf.cutoff: 1.6khz..7.2khz,
    chord_lpf.res: 0.1..0.38,
}
macro shimmer = 0.45 {
    pluck_del.mix: 0.08..0.24,
    chord_verb.mix: 0.12..0.28,
}

kick  = Drum(type: #kick, tune: 50hz, decay: 260ms, punch: 0.54, tone: 0.42, gain: 0.28)
snare = Drum(type: #snare, tune: 190hz, decay: 185ms, snappy: 0.5, tone: 0.5, gain: 0.18)
hat   = Drum(type: #hat_closed, decay: 52ms, tone: 0.6, gain: 0.24)

bass = SubBass(
    slop: 0,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.34,
    cutoff: 1.35khz,
    res: 0.18,
    filter_attack: 4ms,
    filter_decay: 150ms,
    filter_sustain: 0.2,
    filter_env_amount: 3.8,
    attack: 4ms,
    decay: 190ms,
    sustain: 0.28,
    release: 90ms,
    gain: 0.3,
)
chords = Additive(
    partials: 12,
    tilt: -0.18,
    odd_even: 0.22,
    brightness: 0.78,
    attack: 12ms,
    decay: 360ms,
    sustain: 0.62,
    release: 480ms,
    spread: 0.42,
    cutoff: 13khz,
    gain: 0.84,
)
pluck = Fm(
    algo: #pair_plus_two,
    op1_ratio: 1,
    op2_ratio: 2,
    op3_ratio: 1,
    op4_ratio: 3,
    op1_level: 0.84,
    op2_level: 0.38,
    op3_level: 0.46,
    op4_level: 0.32,
    op1_decay: 380ms,
    op1_sustain: 0,
    op1_release: 220ms,
    op2_decay: 220ms,
    op2_sustain: 0,
    op4_decay: 95ms,
    op4_sustain: 0,
    fm_depth: 0.56,
    feedback: 0.14,
    cutoff: 10.2khz,
    spread: 0.38,
    gain: 0.54,
)

bass_sc      = Compressor(thresh: -16db, ratio: 3.4, attack: 5ms, release: 90ms)
chord_hpf    = HighPass(cutoff: 220hz, q: 0.707)
chord_lpf    = LadderFilter(cutoff: 17khz, res: 0.14)
chord_chorus = Chorus(rate: 0.48hz, depth: 0.3, mix: 0.44, mode: #ensemble)
chord_verb   = Reverb(mode: #plate, decay: 1.1s, damp: 0.34, width: 0.8, mix: 0.16)
chord_sc     = Compressor(thresh: -18db, ratio: 2.8, attack: 10ms, release: 120ms)
pluck_hpf    = HighPass(cutoff: 280hz, q: 0.707)
pluck_del    = PingPongDelay(time: 3/16, feedback: 0.26, damp: 0.36, mix: 0.14)
hat_lpf      = LadderFilter(cutoff: 18.5khz, res: 0.06)
warm_bed = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #triangle,
    osc_mix: 0.38,
    unison: 0.5,
    detune: 0.1,
    spread: 0.48,
    cutoff: 14khz,
    res: 0.06,
    attack: 120ms,
    decay: 650ms,
    sustain: 0.72,
    release: 620ms,
    gain: 0.36,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 3.8khz,
    peak2_gain: 3db,
    peak2_q: 0.85,
    high_freq: 7.2khz,
    high: 13.2db,
)
master_width = StereoImager(width: 1.28, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.6db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> sub_mono
kick -> bass_sc.sidechain
kick -> chord_sc.sidechain
snare -> hat_lpf
hat -> hat_lpf -> sub_mono
bass -> bass_sc -> sub_mono
chords -> chord_hpf -> chord_lpf -> chord_chorus -> chord_verb -> chord_sc -> sub_mono
pluck -> pluck_hpf -> pluck_del -> chord_verb
warm_bed -> chord_hpf
sub_mono -> master_eq -> master_width

#disco_intro 8bars {
    harmony  [Am9:2bars Dm9:2bars G9:2bars Cmaj7:2bars]
    warm_bed harmony
    warm_bed.vel(0.5)
    kick   kick_pat.vel(0.86)
    hat    hat_pat.vel(0.72)
    chords stab_pat
    chord_lpf.cutoff 9.5khz -> 17khz over 8bars
}
#funk_drop 8bars {
    harmony  [Am9:2bars Dm9:2bars G9:2bars Cmaj7:2bars]
    warm_bed harmony
    warm_bed.vel(0.5)
    kick   kick_pat
    snare  snare_pat
    hat    hat_pat.vel(0.86)
    bass.follow(harmony, bass_oct).vel(0.9)
    chords stab_pat
    pluck.follow(harmony, pluck_a).vel(0.74)
}
#filter_dip 4bars {
    harmony [Am9:2bars Dm9:2bars]
    hat    hat_pat.vel(0.62)
    chords stab_pat
    chord_lpf.cutoff 4.8khz -> 1.8khz over 4bars
}
#groove_out 8bars {
    harmony  [Am9:2bars Dm9:2bars G9:2bars Cmaj7:2bars]
    warm_bed harmony
    warm_bed.vel(0.5)
    kick   kick_pat
    snare  snare_pat
    hat    hat_pat.vel(0.84)
    bass.follow(harmony, bass_oct).vel(0.9)
    chords stab_pat
    pluck.follow(harmony, pluck_b).vel(0.76)
    chord_lpf.cutoff = 16.5khz
}

song {
    #disco_intro
    #funk_drop
    #filter_dip
    #groove_out
}
"#
            .to_string(),
        },
        TonaPreset {
            id: "midnight_cellar_nu_jazz".to_string(),
            name: "Midnight Modal Jazz".to_string(),
            category: "Modern Modal Jazz".to_string(),
            description:
                "Intimate 110 BPM C Dorian modal jazz with walking bass, tines, and FM vibes."
                    .to_string(),
            code: r#"// === Midnight Modal Jazz ===

use "stdlib/instruments/keys.tona"

bpm: 110
swing: 0.28
root: C2
scale: #dorian
harmony [Cm9:2bars F9:2bars Cm9:2bars F9:2bars]

// Swung club-jazz ride/hat feel and light walking quarter-note bass
kick_pat = [x@0.72 _ _ _  _ _ _ _  _ _ x@0.54 _  _ _ _ _]
rim_pat  = [_ _ _ _  x@0.68 _ _ _  _ _ _ _  x@0.72 _ _ _]
ride_pat = [x@0.58 _ _ _  x@0.52 _ x@0.42 _  x@0.58 _ _ _  x@0.52 _ x@0.44 _]
walk_a   = [1@0.8 _ _ _  3@0.68 _ _ _  5@0.74 _ _ _  6@0.64 _ _ _]
walk_b   = [8@0.76 _ _ _  5@0.66 _ _ _  3@0.7 _ _ _  2@0.62 _ _ _]
// Sparse, conversational Dorian melody phrased asymmetrically across bars
vibe_a = [_ _ _ _  5@0.62 _ _ _  6@0.68 _ 5@0.54 _  3@0.5 _ _ _]
vibe_b = [8@0.66 _ _ _  _ _ 6@0.58 _  5@0.54 _ _ _  _ _ _ _]
comp_p = [x@0.78 _ _ _  _ _ x@0.62 _  x@0.68 _ _ _  _ _ x@0.58 _]

macro club_warmth = 0.5 {
    keys_lpf.cutoff: 10khz..19khz,
    club_verb.mix: 0.14..0.34,
}
macro vibe_air = 0.45 {
    vibe_del.mix: 0.08..0.24,
    ride_lpf.cutoff: 12khz..20khz,
}

kick = Drum(type: #kick, tune: 56hz, decay: 210ms, punch: 0.54, tone: 0.36, gain: 0.24)
rim  = Drum(type: #snare, tune: 210hz, decay: 125ms, snappy: 0.42, tone: 0.48, gain: 0.1)
ride = Drum(type: #hat_open, decay: 220ms, tone: 0.94, gain: 0.22)

bass = Synth(
    osc1: #triangle,
    osc2: #sine,
    osc_mix: 0.45,
    cutoff: 480hz,
    res: 0.06,
    attack: 12ms,
    decay: 320ms,
    sustain: 0.38,
    release: 150ms,
    gain: 0.32,
)
keys = TinePiano(cutoff: 18.5khz, release: 820ms, gain: 0.36)
vibes = Fm(
    algo: #dual_pair,
    op1_ratio: 1,
    op2_ratio: 3,
    op3_ratio: 2,
    op4_ratio: 6,
    op1_level: 0.86,
    op2_level: 0.24,
    op3_level: 0.36,
    op4_level: 0.14,
    op1_decay: 1.2s,
    op1_sustain: 0,
    op1_release: 620ms,
    op2_decay: 380ms,
    op2_sustain: 0,
    op4_decay: 140ms,
    op4_sustain: 0,
    fm_depth: 0.48,
    feedback: 0.08,
    cutoff: 18.5khz,
    spread: 0.42,
    gain: 0.62,
)

ride_lpf    = LadderFilter(cutoff: 20khz, res: 0.06)
drum_comp   = Compressor(thresh: -18db, ratio: 6, attack: 0.2ms, release: 65ms)
keys_chorus = Chorus(rate: 0.34hz, depth: 0.3, mix: 0.26, mode: #ensemble)
keys_hpf    = HighPass(cutoff: 200hz, q: 0.707)
keys_lpf    = LadderFilter(cutoff: 17.5khz, res: 0.06)
vibe_hpf    = HighPass(cutoff: 300hz, q: 0.707)
vibe_del    = Delay(time: 3/16, feedback: 0.22, damp: 0.4, mix: 0.12)
club_verb   = Reverb(mode: #plate, decay: 1.35s, damp: 0.06, pre_delay: 20ms, width: 0.8, mix: 0.2)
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
    gain: 0.38,
)
sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -3.5db,
    peak1_freq: 330hz,
    peak1_gain: -5.8db,
    peak1_q: 0.85,
    peak2_freq: 5.2khz,
    peak2_gain: 3.2db,
    peak2_q: 0.85,
    high_freq: 7.2khz,
    high: 9.2db,
)
master_width = StereoImager(width: 1.18, haas_ms: 0ms, freq_width: 0.25)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 4.8db,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

kick -> drum_comp -> sub_mono
rim -> ride_lpf
ride -> ride_lpf -> sub_mono
bass -> sub_mono
keys -> keys_hpf -> keys_lpf -> keys_chorus -> club_verb -> sub_mono
vibes -> vibe_hpf -> vibe_del -> club_verb
warm_bed -> keys_hpf
sub_mono -> master_eq -> master_width

#head_in 8bars {
    harmony  [Cm9:2bars F9:2bars Cm9:2bars F9:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick kick_pat.vel(0.82)
    rim  rim_pat.vel(0.76)
    ride ride_pat.vel(0.72)
    bass.follow(harmony, walk_a).vel(0.84)
    keys comp_p
}
#vibes_solo 8bars {
    harmony  [Cm9:2bars F9:2bars Gm7:2bars F9:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick  kick_pat.vel(0.86)
    rim   rim_pat.vel(0.82)
    ride  ride_pat.vel(0.82)
    bass.follow(harmony, walk_b).vel(0.88)
    keys  comp_p
    vibes.follow(harmony, vibe_a).vel(0.74)
}
#duo_space 4bars {
    harmony [Cm9:2bars F9:2bars]
    ride  ride_pat.vel(0.56)
    keys  comp_p
    vibes.follow(harmony, vibe_b).vel(0.62)
}
#head_out 8bars {
    harmony  [Cm9:2bars F9:2bars Cm9:2bars F9:2bars]
    warm_bed harmony
    warm_bed.vel(0.6)
    kick  kick_pat.vel(0.8)
    rim   rim_pat.vel(0.74)
    ride  ride_pat.vel(0.74)
    bass.follow(harmony, walk_a).vel(0.84)
    keys  comp_p
    vibes.follow(harmony, vibe_a).vel(0.66)
}

song {
    #head_in
    #vibes_solo
    #duo_space
    #head_out
}
"#
            .to_string(),
        },
    ]
}
