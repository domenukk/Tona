//! Advanced showcase preset compositions demonstrating live performance and sound design.

use alloc::{string::ToString, vec, vec::Vec};

use super::TonaPreset;

/// Advanced showcase preset compositions demonstrating live performance and sound design.
pub(super) fn showcase_presets() -> Vec<TonaPreset> {
    vec![
        TonaPreset {
            id: "pocket_sampler_hiphop_groove".to_string(),
            name: "Groovebox Lo-Fi Boom-Bap".to_string(),
            category: "Lo-Fi Hip-Hop / Boom-Bap".to_string(),
            description: "Dusty C Minor boom-bap groove with warm tape flutter, chords, and sub bass.".to_string(),
            code: r#"// === GROOVEBOX LO-FI BOOM-BAP ===
// Dusty C Minor Boom-Bap Groove at 92 BPM with Warm Tape Flutter & Chops

use "stdlib/instruments/bass.tona"

bpm: 92
root: C2
scale: #minor
groove: #dilla
swing: 0.18
harmony [Cm9:1bar Abmaj9:1bar Fm9:1bar G7sus4:1bar] * 2

kick_pat  = [X _ _ _  _ _ x@0.72 _  X _ x@0.68 _  _ _ _ o?0.4]
snare_pat = [_ _ _ _  X _ _ o?0.3  _ _ _ _  X _ _ _]
hat_pat   = [x@0.44 o _ o  x@0.46 o _ o  x@0.44 o _ o  x@0.48 o _ o]
hat_o_pat = [_ _ _ _  _ _ x@0.46 _  _ _ _ _  _ _ x@0.44 _]
chop_step = [5@0.74 _ 3@0.66 5@0.7  8@0.76 _ 7@0.68 5@0.66]

macro filter = 0.5 {
    horn.cutoff: 5khz..16khz,
    sample_chor.mix: 0.08..0.36,
}
macro space = 0.5 {
    sample_verb.mix: 0.06..0.3,
    sample_delay.mix: 0.06..0.26,
}
macro vinyl_wear = 0.5 {
    vinyl.mix: 0.06..0.3,
    vinyl.flutter_depth: 0.0005..0.0035,
}

kick = Drum(
    #kick,
    punch: 0.45,
    decay: 215ms,
    gain: 0.46,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.38,
    tone: 190hz,
    decay: 155ms,
    gain: 0.34,
    analog_drift: 0.16,
)
hats = Drum(
    #hat_closed,
    brightness: 16.8khz,
    decay: 32ms,
    gain: 0.72,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 16.8khz,
    decay: 155ms,
    gain: 0.58,
    analog_drift: 0.16,
)

tine_chop = PolySynth(
    voices: 6,
    waveform: #saw,
    osc2: #tine_piano,
    osc_mix: 0.48,
    unison: 0.72,
    detune: 0.09,
    spread: 0.76,
    cutoff: 12khz,
    res: 0.14,
    attack: 10ms,
    decay: 620ms,
    sustain: 0.74,
    release: 420ms,
    keyboard_pan: 0,
    gain: 1.2,
    slop: 0.08,
)
horn = PolySynth(
    voices: 3,
    waveform: #horns,
    osc2: #saw,
    osc_mix: 0.3,
    unison: 0.45,
    detune: 0.08,
    spread: 0.5,
    cutoff: 10.5khz,
    res: 0.16,
    attack: 16ms,
    decay: 380ms,
    sustain: 0.68,
    release: 240ms,
    keyboard_pan: 0,
    gain: 0.61,
    slop: 0.08,
)
sub_bass = SubBass(voices: 2, cutoff: 260hz, gain: 0.52)

drum_filter = LadderFilter(cutoff: 18.8khz, res: 0.08, drive: 1.08)
snare_verb = Reverb(
    mode: #plate,
    decay: 1.62s,
    er_level: 0.24,
    damp: 0.22,
    pre_delay: 12ms,
    mix: 0.18,
)
drum_comp = Compressor(
    thresh: -19db,
    ratio: 4.5,
    attack: 2ms,
    release: 55ms,
    makeup: 0db,
)

sample_hpf = HighPass(cutoff: 190hz, q: 0.707)
sample_chor = Chorus(
    rate: 0.52hz,
    depth: 0.32,
    mix: 0.22,
    mode: #ensemble,
    warmth: 0.1,
)
sample_delay = PingPongDelay(
    time: 3/16,
    feedback: 0.22,
    damp: 0.16,
    mix: 0.16,
)
sample_verb = Reverb(
    mode: #plate,
    decay: 1.85s,
    er_level: 0.24,
    damp: 0.18,
    pre_delay: 15ms,
    mix: 0.18,
)
sample_sc = Compressor(
    thresh: -20db,
    ratio: 3.8,
    attack: 5ms,
    release: 90ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5,
    attack: 4ms,
    release: 88ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)

sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
lo_fi_eq = Eq(
    low_freq: 95hz,
    low: -2.5db,
    peak1_freq: 350hz,
    peak1_gain: -2.4db,
    peak1_q: 0.9,
    peak2_freq: 4.2khz,
    peak2_gain: 1.8db,
    peak2_q: 0.9,
    high_freq: 7.5khz,
    high: 6.8db,
)
master_width = StereoImager(width: 1.36, haas_ms: 0ms, freq_width: 0)
vinyl = TapeEffect(
    drive: 0.18,
    tone: 18.8khz,
    flutter_rate: 5hz,
    flutter_depth: 0.002,
    mix: 0.18,
    head_bump: 0.15,
)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 3.4db,
    limiter_ceiling: -1.4db,
    maximizer_ceiling: -1.4db,
)

kick -> drum_filter
kick -> sample_sc.sidechain
kick -> sub_sc.sidechain
snare -> snare_verb -> drum_filter
hats -> drum_filter
hat_o -> drum_filter
drum_filter -> drum_comp -> sub_mono

sub_bass -> sub_sc -> sub_mono
tine_chop -> sample_hpf -> sample_chor -> sample_delay -> sample_verb -> sample_sc
horn -> sample_hpf -> sample_chor -> sample_delay -> sample_verb -> sample_sc
sample_sc -> sub_mono
sub_mono -> lo_fi_eq -> master_width -> vinyl

#dusty_intro 8bars {
    kick      kick_pat.vel(0.84)
    snare     snare_pat.vel(0.82)
    hats      hat_pat.vel(0.66)
    tine_chop harmony
    tine_chop.vel(0.7)
    sub_bass.follow(harmony, [1@0.82 _ 5@0.64 8@0.7]/4)
}

#boom_bap_verse 8bars {
    kick      kick_pat.vel(0.94)
    snare     snare_pat.vel(0.9)
    hats      hat_pat.vel(0.72)
    hat_o     hat_o_pat.vel(0.64)
    tine_chop harmony
    tine_chop.vel(0.74)
    horn.follow(harmony, (chop_step / 8)).vel(0.76)
    sub_bass.follow(harmony, [1@0.9 _ 5@0.7 8@0.76]/4)
}

#vinyl_outro 8bars {
    kick      kick_pat.vel(0.76)
    hats      hat_pat.vel(0.58)
    tine_chop harmony
    tine_chop.vel(0.64)
    sub_bass.follow(harmony, [1@0.76 _ 5@0.58 8@0.62]/4)
    tine_chop.cutoff 6.4khz -> 3.6khz over 8bars
}

song {
    #dusty_intro
    #boom_bap_verse
    #vinyl_outro
}
"#.to_string(),
        },
        TonaPreset {
            id: "punch_in_circus".to_string(),
            name: "Funky Breakbeat & Filter Sweep Showcase".to_string(),
            category: "Live Coding Showcase".to_string(),
            description: "A Minor funky breakbeat at 126 BPM with phaser 9th stabs and ladder sweeps.".to_string(),
            code: r#"// =========================================================================
// PUNCH-IN CIRCUS: FUNKY BREAKBEAT GROOVE (126 BPM, A Minor)
// Syncopated Breakbeat, Phaser 9th Stabs, Dual Bass & Ladder Sweeps
// =========================================================================

use "stdlib/instruments/bass.tona"

bpm: 126
root: A1
scale: #minor
groove: #funk
swing: 0.14
harmony [Am9:2bars Fmaj9:2bars Dm9:2bars Em7:2bars] * 2

kick_break    = [X _ _ _  _ _ x@0.82 _  X _ x@0.78 _  _ _ x@0.76 _]
snare_break   = [_ _ _ _  X _ _ o?0.35  _ o?0.3 _ _  X _ _ _]
clap_offbeat  = [_ _ _ _  x@0.72 _ _ _  _ _ _ _  x@0.74 _ _ _]
hat_funky     = [x@0.42 o _ o  x@0.4 o _ _  x@0.44 o x@0.48 o  x@0.42 o _ _]
hat_open_funk = [_ _ _ _  _ _ x@0.54 _  _ _ _ _  _ _ x@0.56 _]
perc_fill     = [_ x@0.42 _ x@0.44  _ x@0.38 _ _  _ _ _ x@0.44  _ x@0.4 _ _]
bass_groove   = [1@0.86 _ 3@0.7 _  5@0.76 _ 7@0.68 _  1@0.84 _ 5@0.72 _  7@0.7 _ 5@0.66 _]
lead_step     = [5@0.76 _ 3@0.68 _  8@0.78 _ 5@0.7 _  3@0.74 _ 1@0.66 _  3@0.74 5@0.7 8@0.76 _]
peak_step     = [8@0.8 _ 7@0.72 5@0.76  3@0.74 _ 5@0.76 7@0.78  8@0.82 _ 9@0.76 8@0.74  7@0.78 5@0.72 3@0.76 _]
arp_step      = [5@0.64 _ 8@0.58 _  5@0.6 _ 3@0.56 _  5@0.62 _ 9@0.58 _  7@0.58 _ 5@0.54 _]

macro filter = 0.5 {
    phaser_fx.mix: 0.08..0.36,
    stab_chorus.mix: 0.08..0.36,
}
macro space = 0.5 {
    stab_verb.mix: 0.06..0.3,
    stab_delay.mix: 0.06..0.26,
}
macro drive = 0.5 {
    drum_tape.mix: 0.08..0.32,
    master_tape.mix: 0.06..0.26,
}

kick = Drum(
    #kick,
    punch: 0.68,
    decay: 210ms,
    gain: 0.72,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.4,
    punch: 0.48,
    decay: 155ms,
    gain: 0.68,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 15.8khz,
    decay: 28ms,
    gain: 1.12,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 15.8khz,
    decay: 155ms,
    gain: 0.94,
    analog_drift: 0.16,
)
clap = Drum(
    #clap,
    spread: 0.68,
    decay: 145ms,
    gain: 0.7,
    analog_drift: 0.16,
)
perc = Drum(
    #perc,
    punch: 0.52,
    decay: 70ms,
    gain: 0.6,
    analog_drift: 0.16,
)

sub_bass = SubBass(voices: 2, cutoff: 260hz, gain: 0.54)
bass = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.4,
    cutoff: 5.2khz,
    res: 0.22,
    attack: 10ms,
    decay: 260ms,
    sustain: 0.6,
    release: 110ms,
    keyboard_pan: 0,
    gain: 0.48,
    slop: 0.08,
)
stab = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.38,
    unison: 0.58,
    detune: 0.09,
    spread: 0.6,
    cutoff: 14khz,
    res: 0.14,
    attack: 10ms,
    decay: 320ms,
    sustain: 0.58,
    release: 200ms,
    keyboard_pan: 0,
    gain: 0.46,
    slop: 0.08,
)
pad = PolySynth(
    voices: 12,
    waveform: #saw,
    osc2: #pad,
    osc_mix: 0.45,
    unison: 0.72,
    detune: 0.09,
    spread: 0.72,
    cutoff: 14.5khz,
    res: 0.12,
    attack: 30ms,
    decay: 680ms,
    sustain: 0.86,
    release: 480ms,
    keyboard_pan: 0,
    gain: 0.58,
    slop: 0.08,
)
lead = PolySynth(
    voices: 4,
    waveform: #saw,
    osc2: #pulse,
    osc_mix: 0.38,
    unison: 0.54,
    detune: 0.08,
    spread: 0.5,
    cutoff: 11.5khz,
    res: 0.16,
    attack: 10ms,
    decay: 320ms,
    sustain: 0.68,
    release: 200ms,
    keyboard_pan: 0,
    gain: 0.38,
    slop: 0.08,
)
sparkle = PolySynth(
    voices: 4,
    waveform: #vibes,
    osc2: #saw,
    osc_mix: 0.28,
    unison: 0.48,
    detune: 0.08,
    spread: 0.54,
    cutoff: 12.5khz,
    res: 0.12,
    attack: 10ms,
    decay: 280ms,
    sustain: 0.52,
    release: 180ms,
    keyboard_pan: 0,
    gain: 0.34,
    slop: 0.08,
)

snare_verb = Reverb(
    mode: #plate,
    decay: 1.67s,
    er_level: 0.24,
    damp: 0.22,
    pre_delay: 14ms,
    mix: 0.18,
)
drum_filter = LadderFilter(cutoff: 15.4khz, res: 0.08, drive: 1.04)
drum_comp = Compressor(
    thresh: -19db,
    ratio: 3.8,
    attack: 4ms,
    release: 48ms,
    makeup: 1db,
)
drum_tape = TapeEffect(
    drive: 0.2,
    tone: 18.5khz,
    flutter_rate: 5hz,
    flutter_depth: 0.002,
    mix: 0.2,
    head_bump: 0.15,
)

bass_filter = LadderFilter(cutoff: 4.8khz, res: 0.22, drive: 1.2)
bass_demask = SpectralDemask(amount: 0.5)
sub_sc = Compressor(
    thresh: -21db,
    ratio: 5,
    attack: 4ms,
    release: 85ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)

stab_hpf   = HighPass(cutoff: 205hz, q: 0.707)
stab_sweep = LadderFilter(cutoff: 10.5khz, res: 0.16, drive: 1.12)
phaser_fx  = Phaser(rate: 0.48hz, depth: 0.3, mix: 0.22)
stab_chorus = Chorus(
    rate: 0.52hz,
    depth: 0.32,
    mix: 0.22,
    mode: #ensemble,
    warmth: 0.08,
)
stab_delay = PingPongDelay(
    time: 3/16,
    feedback: 0.22,
    damp: 0.16,
    mix: 0.16,
)
stab_verb = Reverb(
    mode: #plate,
    decay: 1.85s,
    er_level: 0.24,
    damp: 0.18,
    pre_delay: 16ms,
    mix: 0.18,
)
sweep_filter = LadderFilter(cutoff: 10.5khz, res: 0.12)
harm_sc = Compressor(
    thresh: -19db,
    ratio: 3.8,
    attack: 5ms,
    release: 85ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)

bass_lfo = Lfo(rate: 0.22hz, depth: 0.14, shape: #sine)
lead_lfo = Lfo(rate: 0.18hz, depth: 0.12, shape: #triangle)

master_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
main_eq = Eq(
    low_freq: 95hz,
    low: -2db,
    peak1_freq: 350hz,
    peak1_gain: -2.8db,
    peak1_q: 0.9,
    peak2_freq: 4.4khz,
    peak2_gain: 2.6db,
    peak2_q: 0.9,
    high_freq: 7.2khz,
    high: 6.4db,
)
master_width = StereoImager(width: 1.32, haas_ms: 0ms, freq_width: 0)
master_tape = TapeEffect(
    drive: 0.16,
    tone: 18.8khz,
    flutter: 0.001,
    mix: 0.16,
    head_bump: 0.15,
)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.4db, maximizer_ceiling: -1.4db)

kick -> bass_demask.sidechain
kick -> sub_sc.sidechain
kick -> harm_sc.sidechain

kick -> drum_comp
snare -> snare_verb -> drum_filter
clap -> drum_filter
perc -> drum_filter
hat_c -> drum_filter
hat_o -> drum_filter
drum_filter -> drum_comp -> drum_tape -> master_mono

sub_bass -> bass_demask
bass -> bass_filter -> bass_demask
bass_demask -> sub_sc -> master_mono

stab -> stab_hpf -> stab_sweep -> phaser_fx -> stab_chorus -> stab_delay -> stab_verb -> harm_sc
pad -> stab_hpf -> sweep_filter -> stab_chorus -> stab_delay -> stab_verb -> harm_sc
lead -> stab_hpf -> stab_chorus -> stab_delay -> stab_verb -> harm_sc
sparkle -> stab_hpf -> stab_chorus -> stab_delay -> stab_verb -> harm_sc
harm_sc -> master_mono

master_mono -> main_eq -> master_width -> master_tape

bass_lfo -> bass_filter.cutoff
lead_lfo -> lead.cutoff

#groove_intro 8bars {
    harmony [Am9:2bars Fmaj9:2bars Dm9:2bars Em7:2bars]
    kick     kick_break.vel(0.8)
    snare    snare_break.vel(0.74)
    hat_c    hat_funky.vel(0.64)
    perc     perc_fill.vel(0.58)
    sub_bass.follow(harmony, [1@0.8 _ 1@0.62 _  5@0.72 _ 1@0.62 _]/8)
    stab.follow(harmony, [_ 1@0.72 _ 3@0.62  _ 5@0.68 _ _]/8)
    pad      harmony
    pad.vel(0.68)
    stab_sweep.cutoff 11.5khz -> 14.5khz over 8bars
    sweep_filter.cutoff 11.5khz -> 14.5khz over 8bars
}

#funky_verse 16bars {
    kick     kick_break.vel(0.92)
    snare    snare_break.vel(0.86)
    clap     clap_offbeat.vel(0.78)
    hat_c    hat_funky.vel(0.72)
    hat_o    hat_open_funk.vel(0.66)
    perc     perc_fill.vel(0.64)
    sub_bass.follow(harmony, [1@0.88 _ 1@0.68 _  5@0.78 _ 1@0.68 _]/8)
    bass.follow(harmony, (bass_groove / 16)).vel(0.8)
    stab.follow(harmony, [_ 1@0.78 _ 3@0.68  _ 5@0.74 _ 7@0.64]/8)
    pad      harmony
    pad.vel(0.72)
    lead.follow(harmony, (lead_step / 8)).vel(0.74)
    bass_filter.cutoff 2.4khz -> 3.8khz over 16bars
    stab_sweep.cutoff 12.5khz -> 15.5khz over 16bars
    sweep_filter.cutoff 12.5khz -> 15.5khz over 16bars
}

#phaser_break 8bars {
    harmony [Am9:2bars Fmaj9:2bars Dm9:2bars Em7:2bars]
    hat_c   hat_funky.vel(0.62)
    perc    perc_fill.vel(0.62)
    bass.follow(harmony, (bass_groove / 16)).vel(0.68)
    stab.follow(harmony, [_ 1@0.74 _ 3@0.64  _ 5@0.7 _ 7@0.62]/8)
    pad     harmony
    pad.vel(0.7)
    sparkle.follow(harmony, (arp_step / 8)).vel(0.7)
    stab_sweep.cutoff 4.8khz -> 7.8khz over 8bars
    at(6bars, dur: 2bars) {
        snare [ x@0.54 _ x@0.62 _  x@0.68 _ x@0.74 _  x@0.8 x@0.84 x@0.88 x@0.92  X _ _ _
              | X      X X      X  X      X _      _  _     _      _      _       _ _ _ _ ]
    }
}

#peak_circus 16bars {
    kick     kick_break.vel(0.98)
    snare    snare_break.vel(0.92)
    clap     clap_offbeat.vel(0.84)
    hat_c    hat_funky.vel(0.78)
    hat_o    hat_open_funk.vel(0.72)
    perc     perc_fill.vel(0.7)
    sub_bass.follow(harmony, [1@0.94 _ 1@0.72 _  5@0.86 _ 8@0.74 _]/8)
    bass.follow(harmony, (bass_groove / 16)).vel(0.84)
    stab.follow(harmony, [1@0.82 _ 3@0.7 5@0.76  _ 7@0.68 _ _]/8)
    pad      harmony
    pad.vel(0.76)
    lead.follow(harmony, (peak_step / 8)).vel(0.8)
    sparkle.follow(harmony, (arp_step / 8)).vel(0.72)
    bass_filter.cutoff 2.8khz -> 4.4khz over 16bars
    stab_sweep.cutoff 9.5khz -> 12.5khz over 16bars
}

song {
    #groove_intro
    #funky_verse
    #phaser_break
    #peak_circus
}
"#.to_string(),
        },
        TonaPreset {
            id: "midnight_cellar_nu_jazz".to_string(),
            name: "Midnight Modal Jazz".to_string(),
            category: "Full Composition / Modern Modal Jazz".to_string(),
            description: "C Dorian modal nu-jazz at 110 BPM with walking bass, FM bells, and vibes.".to_string(),
            code: r#"// =========================================================================
// MIDNIGHT MODAL JAZZ (110 BPM, C Dorian)
// Modal Nu-Jazz Fusion — Walking Bass, Electric Keys, FM Bells & Vibes
// =========================================================================

use "stdlib/instruments/bass.tona"

bpm: 110
root: C2
scale: #dorian
groove: #laidback
swing: 0.2
harmony [Cm9:2bars Fm9:2bars Abmaj9:2bars Bb9sus4:2bars] * 2

ride_swing   = [x@0.48 _ x@0.36 x@0.42  x@0.46 _ x@0.34 _  x@0.48 _ x@0.36 x@0.42  x@0.46 _ x@0.36 _]
hat_brush    = [_ _ o _  x@0.34 _ o _  _ _ o _  x@0.36 _ o _]
hat_open_pat = [_ _ _ _  _ _ _ x@0.4  _ _ _ _  _ _ _ x@0.38]
kick_jazz    = [x@0.72 _ _ x@0.5  _ _ x@0.6 _  x@0.68 _ _ _  _ _ x@0.58 _]
snare_brush  = [_ _ _ _  x@0.64 _ _ o?0.4  _ o?0.35 _ _  x@0.66 _ _ o?0.4]
perc_accent  = [_ o x@0.36 _  _ o x@0.34 _  _ o x@0.38 _  _ o x@0.34 _]
walking_step = [1@0.82 3@0.64 5@0.74 7@0.62  8@0.78 7@0.64 5@0.72 3@0.62]
head_step    = [5@0.76 ~ 7@0.68 8@0.78  9@0.74 ~ 8@0.68 7@0.72  5@0.74 ~ 3@0.66 1@0.7  3@0.72 5@0.68 ~ _]
solo_step    = [8@0.8 9@0.72 10@0.78 9@0.74  8@0.76 7@0.7 5@0.74 3@0.68  5@0.76 7@0.7 8@0.78 7@0.68  5@0.74 ~ ~ _]
arp_step     = [5@0.58 7@0.5 9@0.54 8@0.5  7@0.52 5@0.48 3@0.5 5@0.46]

macro filter = 0.5 {
    chord_chorus.mix: 0.08..0.36,
    fm_bell.index: 0.42..0.94,
}
macro space = 0.5 {
    chord_verb.mix: 0.08..0.32,
    lead_verb.mix: 0.06..0.3,
}
macro warmth = 0.5 {
    master_tape.mix: 0.06..0.26,
    master_tape.drive: 0.08..0.24,
}

kick = Drum(
    #kick,
    punch: 0.55,
    decay: 190ms,
    gain: 0.5,
    analog_drift: 0.16,
)
snare = Drum(
    #snare,
    snap: 0.3,
    tone: 195hz,
    decay: 135ms,
    gain: 0.37,
    analog_drift: 0.16,
)
hat_c = Drum(
    #hat_closed,
    brightness: 15.8khz,
    decay: 32ms,
    gain: 0.76,
    analog_drift: 0.16,
)
hat_o = Drum(
    #hat_open,
    brightness: 15.8khz,
    decay: 185ms,
    gain: 0.64,
    analog_drift: 0.16,
)
ride = Drum(
    #ride,
    brightness: 15.6khz,
    decay: 440ms,
    gain: 0.72,
    analog_drift: 0.16,
)
perc = Drum(
    #perc,
    punch: 0.46,
    brightness: 7.5khz,
    decay: 58ms,
    gain: 0.4,
    analog_drift: 0.16,
)

sub_bass = SubBass(voices: 2, cutoff: 260hz, gain: 0.48)
fusion_bass = PolySynth(
    keyboard_pan: 0,
    voices: 2,
    waveform: #upright,
    osc2: #saw,
    osc_mix: 0.34,
    cutoff: 2.8khz,
    res: 0.14,
    attack: 10ms,
    decay: 320ms,
    sustain: 0.66,
    release: 120ms,
    gain: 0.48,
    slop: 0.08,
)
modal_chords = PolySynth(
    keyboard_pan: 0,
    voices: 8,
    waveform: #saw,
    osc2: #tine_piano,
    osc_mix: 0.48,
    unison: 0.72,
    osc_detune: 0.09,
    spread: 0.76,
    cutoff: 14khz,
    res: 0.12,
    filter_env_amount: 6semitones,
    attack: 12ms,
    decay: 620ms,
    sustain: 0.76,
    release: 440ms,
    gain: 0.76,
    slop: 0.08,
)
fm_bell = Fm(
    algo: #bell,
    op1_ratio: 1,
    op2_ratio: 2,
    op3_ratio: 3,
    op4_ratio: 4,
    op1_level: 0.76,
    op2_level: 0.48,
    op3_level: 0.28,
    op4_level: 0.14,
    index: 0.68,
    cutoff: 14khz,
)
nebula_pad = PolySynth(
    keyboard_pan: 0,
    voices: 6,
    waveform: #pad,
    osc2: #saw,
    osc_mix: 0.42,
    unison: 0.66,
    osc_detune: 0.09,
    spread: 0.66,
    cutoff: 14khz,
    attack: 75ms,
    decay: 880ms,
    sustain: 0.84,
    release: 680ms,
    gain: 0.68,
    slop: 0.08,
)
fusion_lead = PolySynth(
    keyboard_pan: 0,
    voices: 2,
    waveform: #sax,
    osc2: #saw,
    osc_mix: 0.34,
    unison: 0.44,
    osc_detune: 0.08,
    spread: 0.46,
    cutoff: 11.5khz,
    res: 0.16,
    attack: 16ms,
    decay: 360ms,
    sustain: 0.76,
    release: 220ms,
    gain: 0.49,
    slop: 0.08,
)
plucked_tube = Waveguide(
    damp: 0.28,
    feedback: 0.84,
    brightness: 0.54,
    body_size: 0.42,
    tone: 0.56,
)
glass_vibes = ModalSynth(
    material: #glass,
    damp: 0.36,
    brightness: 0.62,
    mix: 0.85,
)

drum_verb = Reverb(
    mode: #plate,
    decay: 1.67s,
    er_level: 0.24,
    damp: 0.2,
    pre_delay: 14ms,
    mix: 0.18,
)
ride_delay = PingPongDelay(
    time: 272ms,
    feedback: 0.18,
    damp: 0.16,
    mix: 0.14,
)
hat_hpf     = HighPass(cutoff: 550hz, q: 0.707)
drum_filter = LowPass(cutoff: 15.6khz, q: 0.707)
drum_comp = Compressor(
    thresh: -19db,
    ratio: 3.5,
    attack: 6ms,
    release: 55ms,
    makeup: 0.8db,
)

bass_demask = SpectralDemask(amount: 0.45)
bass_sc = Compressor(
    thresh: -21db,
    ratio: 4,
    attack: 4ms,
    release: 85ms,
    makeup: 0db,
    sidechain_hpf: 30hz,
)

chord_hpf = HighPass(cutoff: 185hz, q: 0.707)
chord_chorus = Chorus(
    rate: 0.52hz,
    depth: 0.32,
    mix: 0.22,
    mode: #ensemble,
    warmth: 0.08,
)
chord_delay = PingPongDelay(
    time: 3/16,
    feedback: 0.2,
    damp: 0.18,
    mix: 0.16,
)
chord_verb = Reverb(
    mode: #plate,
    decay: 1.95s,
    er_level: 0.24,
    damp: 0.18,
    pre_delay: 18ms,
    mix: 0.2,
)
chord_filter = LadderFilter(cutoff: 15.5khz, res: 0.1)
synth_sc = Compressor(
    thresh: -19db,
    ratio: 2.8,
    attack: 6ms,
    release: 85ms,
    makeup: 0.5db,
    sidechain_hpf: 30hz,
)

lead_hpf    = HighPass(cutoff: 240hz, q: 0.707)
lead_filter = LadderFilter(cutoff: 12.5khz, res: 0.14, drive: 1.06)
lead_delay = PingPongDelay(
    time: 272ms,
    feedback: 0.2,
    damp: 0.2,
    mix: 0.16,
)
lead_verb = Reverb(
    mode: #plate,
    decay: 1.85s,
    er_level: 0.24,
    damp: 0.2,
    pre_delay: 16ms,
    mix: 0.18,
)

chord_lfo = Lfo(rate: 0.18hz, depth: 0.1, shape: #sine)
lead_lfo  = Lfo(rate: 0.14hz, depth: 0.1, shape: #triangle)
pad_lfo   = Lfo(rate: 0.1hz, depth: 0.1, shape: #sine)

sub_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 95hz,
    low: -1.8db,
    peak1_freq: 360hz,
    peak1_gain: -2.6db,
    peak1_q: 0.85,
    peak2_freq: 4.4khz,
    peak2_gain: 2.8db,
    peak2_q: 0.9,
    high_freq: 6.8khz,
    high: 6.4db,
)
master_width = StereoImager(width: 1.18, haas_ms: 0ms, freq_width: 0)
master_tape = TapeEffect(
    drive: 0.16,
    tone: 18.8khz,
    flutter: 0.001,
    mix: 0.16,
    head_bump: 0.15,
)
master = MasterBus(
    preset: #transparent,
    comp_makeup: 5.2db,
    limiter_ceiling: -1.4db,
    maximizer_ceiling: -1.4db,
)

kick -> bass_demask.sidechain
kick -> bass_sc.sidechain
kick -> synth_sc.sidechain

kick -> drum_comp
snare -> drum_verb -> drum_filter
perc -> drum_verb
ride -> ride_delay -> hat_hpf
hat_c -> hat_hpf
hat_o -> hat_hpf
hat_hpf -> drum_filter
drum_filter -> drum_comp -> sub_mono

sub_bass -> bass_demask
fusion_bass -> bass_demask
bass_demask -> bass_sc -> sub_mono

modal_chords -> chord_hpf
fm_bell -> chord_hpf
nebula_pad -> chord_hpf
plucked_tube -> chord_hpf
glass_vibes -> chord_hpf
chord_hpf -> chord_chorus -> chord_delay -> chord_verb -> chord_filter -> synth_sc -> sub_mono

fusion_lead -> lead_hpf -> lead_filter -> lead_delay -> lead_verb -> sub_mono
sub_mono -> master_eq -> master_width -> master_tape

chord_lfo -> modal_chords.cutoff
pad_lfo -> nebula_pad.cutoff
lead_lfo -> fusion_lead.cutoff

#midnight_serenade 8bars {
    harmony      [Cm9:2bars Fm9:2bars Abmaj9:2bars Bb9sus4:2bars]
    ride         ride_swing.vel(0.42)
    hat_c        hat_brush.vel(0.38)
    kick         kick_jazz.vel(0.48)
    snare        snare_brush.vel(0.44)
    sub_bass.follow(harmony, (walking_step / 4)).vel(0.66)
    fusion_bass.follow(harmony, (walking_step / 4)).vel(0.7)
    modal_chords harmony
    modal_chords.vel(0.76)
    nebula_pad   harmony
    nebula_pad.vel(0.72)
    fm_bell      harmony
    fm_bell.vel(0.5)
    chord_filter.cutoff 11.5khz -> 14.5khz over 8bars
}

#head_statement_a 8bars {
    harmony      [Cm9:2bars Fm9:2bars Abmaj9:2bars Bb9sus4:2bars]
    ride         ride_swing.vel(0.72)
    hat_c        hat_brush.vel(0.64)
    hat_o        hat_open_pat.vel(0.58)
    kick         kick_jazz.vel(0.78)
    snare        snare_brush.vel(0.74)
    perc         perc_accent.vel(0.58)
    sub_bass.follow(harmony, (walking_step / 4)).vel(0.74)
    fusion_bass.follow(harmony, (walking_step / 4)).vel(0.78)
    modal_chords harmony
    modal_chords.vel(0.72)
    nebula_pad   harmony
    nebula_pad.vel(0.66)
    fusion_lead.follow(harmony, (head_step / 8)).vel(0.76)
    glass_vibes.follow(harmony, (arp_step / 8)).vel(0.54)
    lead_filter.cutoff 9khz -> 12khz over 8bars
}

#the_bridge 8bars {
    harmony      [Ebmaj9:2bars Abmaj9:2bars Fm9:2bars Bb9sus4:2bars]
    ride         ride_swing.vel(0.72)
    hat_c        hat_brush.vel(0.64)
    kick         kick_jazz.vel(0.76)
    snare        snare_brush.vel(0.72)
    perc         perc_accent.vel(0.58)
    sub_bass.follow(harmony, (walking_step / 4)).vel(0.74)
    fusion_bass.follow(harmony, (walking_step / 4)).vel(0.78)
    modal_chords harmony
    modal_chords.vel(0.72)
    fm_bell      harmony
    fm_bell.vel(0.54)
    nebula_pad   harmony
    nebula_pad.vel(0.68)
    plucked_tube.follow(harmony, (arp_step / 8)).vel(0.58)
    chord_filter.cutoff 10khz -> 13khz over 8bars
}

#solo_chorus 16bars {
    ride         ride_swing.vel(0.78)
    hat_c        hat_brush.vel(0.68)
    hat_o        hat_open_pat.vel(0.64)
    kick         kick_jazz.vel(0.86)
    snare        snare_brush.vel(0.82)
    perc         perc_accent.vel(0.64)
    sub_bass.follow(harmony, (walking_step / 4)).vel(0.82)
    fusion_bass.follow(harmony, (walking_step / 4)).vel(0.86)
    modal_chords harmony
    modal_chords.vel(0.76)
    fm_bell      harmony
    fm_bell.vel(0.58)
    nebula_pad   harmony
    nebula_pad.vel(0.72)
    fusion_lead.follow(harmony, (solo_step / 8)).vel(0.82)
    plucked_tube.follow(harmony, (arp_step / 8)).vel(0.56)
    glass_vibes.follow(harmony, (arp_step / 8)).vel(0.54)
    chord_filter.cutoff 10.5khz -> 13.5khz over 16bars
    lead_filter.cutoff 9.5khz -> 12.5khz over 16bars
}

#recapitulation 8bars {
    harmony      [Cm9:2bars Fm9:2bars Abmaj9:2bars Bb9sus4:2bars]
    ride         ride_swing.vel(0.72)
    hat_c        hat_brush.vel(0.62)
    kick         kick_jazz.vel(0.76)
    snare        snare_brush.vel(0.72)
    sub_bass.follow(harmony, (walking_step / 4)).vel(0.74)
    fusion_bass.follow(harmony, (walking_step / 4)).vel(0.76)
    modal_chords harmony
    modal_chords.vel(0.7)
    nebula_pad   harmony
    nebula_pad.vel(0.66)
    fusion_lead.follow(harmony, (head_step / 8)).vel(0.74)
    chord_filter.cutoff 11.5khz -> 9.5khz over 8bars
}

#outro_cadence 8bars {
    harmony      [Cm9:4bars Fm9:2bars Cm9:2bars]
    ride         ride_swing.vel(0.58)
    hat_c        hat_brush.vel(0.52)
    kick         kick_jazz.vel(0.62)
    sub_bass.follow(harmony, [1@0.7 _ 5@0.54 _]/2)
    modal_chords harmony
    modal_chords.vel(0.62)
    nebula_pad   harmony
    nebula_pad.vel(0.56)
    fm_bell      harmony
    fm_bell.vel(0.46)
    glass_vibes.follow(harmony, (arp_step / 8)).vel(0.48)
    chord_filter.cutoff 9.5khz -> 7khz over 8bars
}

song {
    #midnight_serenade
    #head_statement_a
    #the_bridge
    #solo_chorus
    #recapitulation
    #outro_cadence
}
"#.to_string(),
        },
    ]
}
