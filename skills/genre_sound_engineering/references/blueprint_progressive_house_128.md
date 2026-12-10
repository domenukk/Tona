# Blueprint B: Progressive House & Melodic EDM (128 BPM, A minor)

Concise, multi-section progressive house combining `stdlib` instruments and tone shapers with a custom sculpted-ADSR pluck arpeggio, mono-safe evolving pad, soaring lead melody, and real dynamic contrast across `#drop_a`, `#break`, `#drop_b`, and `#outro`.

```tona
use "stdlib/drums/kits.tona"
use "stdlib/fx/tone_shapers.tona"
use "stdlib/instruments/bass.tona"
use "stdlib/instruments/leads.tona"

bpm: 128
root: A2
scale: #minor
kit: #club_drum_kit

// Custom crisp pluck with fast attack and tight musical release
hat_c = hat_c.chorus(0.6hz, depth: 0.35, mix: 0.3).width(1.28)

pluck = PolySynth(
    voices: 8,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.3,
    unison: 0.62,
    detune: 0.12,
    spread: 0.55,
    filter_type: #ladder24,
    cutoff: 5.8khz,
    res: 0.22,
    attack: 2ms,
    decay: 300ms,
    sustain: 0.32,
    release: 180ms,
    gain: 1,
)
    .hpf(240hz)
    .delay(time: 3/16, feedback: 0.28, mix: 0.22)
    .width(1.18)
pad = PolySynth(
    voices: 8,
    waveform: #pad,
    unison: 0.58,
    detune: 0.08,
    spread: 0.5,
    filter_type: #svf,
    cutoff: 5.4khz,
    res: 0.18,
    attack: 340ms,
    decay: 900ms,
    sustain: 0.78,
    release: 950ms,
    gain: 0.56,
)
    .hpf(340hz)
    .eq(peak1_freq: 340hz, peak1_gain: -4db, peak1_q: 1)
    .chorus(#ensemble, warmth: 0.34, mix: 0.22)
    .reverb(#hall, decay: 2s, mix: 0.24)
    .width(1.08)
bass = WarmPulseBass(cutoff: 1.5khz, gain: 0.54).bass_punch_strip().mono_maker(120hz)
lead = SingingLead(cutoff: 7.2khz, gain: 0.96)
    .hpf(320hz)
    .delay(time: 1/4, feedback: 0.26, mix: 0.22)
    .reverb(#plate, decay: 1.6s, mix: 0.2)
drums = Bus(kick, snare, clap, hat_c, hat_o)
    .drum_bus_glue()
master = MasterBus(preset: #transparent, limiter_ceiling: -1.1db)

kick.duck(bass, pad, pluck, amount: 0.45, release: 78ms)

mix {
    drums   -1db
    bass    -2db
    pluck   6db     pan: -0.36
    lead    4.5db   pan: 0.24
    pad     -2.5db  pan: 0.36
}

#drop_a 4bars {
    harmony [Am9:1bar Fmaj7:1bar C:1bar G:1bar]
    kick.four()
    clap.backbeat()
    hat_c   [x o x o  x o X o  x o x o  x o X o]
    hat_o   [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    bass.follow(harmony, [1@0.92 _ 1@0.76 _  1@0.86 _ 5@0.8 _  1@0.9 _ 1@0.74 _  5@0.82 _ 3@0.74 _])
    pad     harmony
    pluck   [ A4@0.88 _ C5@0.76 _  E5@0.9  _ A4@0.78 _  E5@0.84 _ C5@0.74 _  B4@0.82 _ E5@0.78 _
            | F4@0.88 _ A4@0.76 _  C5@0.9  _ E5@0.84 _  C5@0.8  _ A4@0.74 _  E5@0.86 _ C5@0.76 _
            | C5@0.88 _ E5@0.78 _  G5@0.92 _ E5@0.8  _  C5@0.82 _ G4@0.74 _  E5@0.86 _ C5@0.76 _
            | G4@0.88 _ B4@0.76 _  D5@0.9  _ G5@0.86 _  D5@0.82 _ B4@0.74 _  D5@0.84 _ B4@0.76 _ ]
    lead    [ E5:4@0.92 D5:4@0.82 C5:4@0.86 A4:4@0.78
            | C5:4@0.88 A4:4@0.78 E5:4@0.9  C5:4@0.82
            | G5:4@0.94 E5:4@0.84 D5:4@0.86 C5:4@0.8
            | D5:4@0.9  B4:4@0.82 G4:4@0.78 B4:4@0.84 ]
}

#break 2bars {
    harmony [Am9:1bar Fmaj7:1bar]
    hat_c   [_ _ o _  _ _ o _  _ _ o _  _ _ x o]
    pad     harmony
    pluck   [ A4@0.78 _ C5@0.7 _  E5@0.82 _ A4@0.72 _  E5@0.78 _ C5@0.68 _  B4@0.76 _ E5@0.72 _
            | F4@0.78 _ A4@0.7 _  C5@0.82 _ E5@0.78 _  C5@0.74 _ A4@0.68 _  E5@0.8  _ C5@0.72 _ ]
    pluck.cutoff 1.6khz -> 5.8khz over 2bars
    last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.16 -> 0.48)
    }
}

#drop_b 4bars {
    harmony [Am9:1bar Fmaj7:1bar C:1bar G:1bar]
    kick.four()
    clap.backbeat()
    hat_c   [X o x o  x o X o  X o x o  x o X o]
    hat_o   [_ _ X _  _ _ x _  _ _ X _  _ _ X _]
    bass.follow(
        harmony,
        [1@0.94 _ 1@0.78 5@0.74  1@0.88 _ 5@0.82 _  1@0.92 _ 3@0.76 _  5@0.86 _ 3@0.78 _],
    )
    pad     harmony
    pluck   [ A4@0.9 _ E5@0.8  _  C5@0.84 _ A4@0.76 _  E5@0.88 _ C5@0.76 _  B4@0.84 _ E5@0.8  _
            | F4@0.9 _ C5@0.8  _  A4@0.84 _ E5@0.86 _  C5@0.82 _ A4@0.76 _  E5@0.88 _ C5@0.78 _
            | C5@0.9 _ G5@0.84 _  E5@0.86 _ C5@0.78 _  G5@0.92 _ E5@0.82 _  C5@0.84 _ G4@0.76 _
            | G4@0.9 _ D5@0.82 _  B4@0.84 _ G5@0.9  _  D5@0.86 _ B4@0.78 _  D5@0.88 _ G5@0.84 _ ]
    lead    [ A5:4@0.94 G5:4@0.86 E5:4@0.88 C5:4@0.8
            | E5:4@0.9  C5:4@0.82 A4:4@0.78 E5:4@0.86
            | G5:4@0.96 E5:4@0.86 C5:4@0.84 G5:4@0.9
            | G5:4@0.92 D5:4@0.84 B4:4@0.8  D5:4@0.86 ]
}

#outro 4bars {
    harmony [Am9:1bar Fmaj7:1bar C:1bar G:1bar]
    kick.four()
    hat_c   [_ _ x _  _ _ x _  _ _ x _  _ _ o _]
    bass.follow(harmony, [1@0.82 ~ _ _  1@0.72 ~ _ _  1@0.76 ~ _ _  5@0.68 ~ _ _])
    pad     harmony
}

song {
    #drop_a
    #break
    #drop_b
    #outro
}
```
