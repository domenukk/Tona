# Flagship 140 BPM Dubstep Drop Template (F minor)

Compact, multi-section 140 BPM half-time dubstep template combining a 3-layer 200 Hz snare cannon, dedicated mono sub-bass, custom `Fm` metallic growl + analog unison hybrid wobble, dynamic pre-drop air-pocket `#build`, and a `#drop_a` → `#drop_b` rhythm switch-up.

```tona
use "stdlib/fx/tone_shapers.tona"
use "stdlib/instruments/pads.tona"

bpm: 140
root: F1
scale: #minor

// Tight punchy kick + 3-layer 200 Hz snare cannon (body + crack + bright transient)
kick = Drum(#kick, punch: 0.94, tone: 0.34, decay: 260ms, gain: 0.68)
sn_body = Drum(#tom, pitch: 0.42, decay: 165ms, gain: 0.56)
    .eq(peak1_freq: 200hz, peak1_gain: 3.5db, peak1_q: 1.6)
sn_crack = Drum(#snare, snap: 0.94, tone: 0.62, decay: 195ms, gain: 0.6)
    .hpf(240hz)
    .reverb(#room, decay: 0.55s, mix: 0.16)
sn_clap = Drum(#clap, decay: 150ms, gain: 0.46).hpf(550hz).width(1.28)
sn_roll = Drum(#snare, snap: 0.78, tone: 0.72, decay: 95ms, gain: 0.48)
    .hpf(420hz)
hat_c = Drum(#hat_closed, brightness: 11.5khz, decay: 38ms, choke: 1, gain: 0.52)
    .chorus(0.6hz, depth: 0.35, mix: 0.32)
    .width(1.35)
hat_o = Drum(#hat_open, brightness: 11khz, decay: 220ms, choke: 1, gain: 0.44)
crash = Drum(#crash, decay: 1.4s, gain: 0.46).hpf(800hz)

// Pure centered sub with gentle harmonic warmth for laptop/phone translation
sub = Synth(
    voices: 1,
    waveform: #sine,
    sub_osc: 0.35,
    drive: 0.28,
    cutoff: 280hz,
    filter_type: #ladder24,
    attack: 4ms,
    decay: 320ms,
    sustain: 0.68,
    release: 75ms,
    gain: 0.64,
)
    .mono_maker(120hz)

// Custom pitch-locked FM growl + analog unison mid-bass wobble hybrid
wobble = PolySynth(
    voices: 1,
    waveform: #saw,
    waveform_secondary: #square,
    osc_mix: 0.42,
    unison: 0.78,
    detune: 0.2,
    spread: 0.72,
    filter_type: #ladder24,
    cutoff: 1.3khz,
    res: 0.64,
    drive: 0.72,
    attack: 5ms,
    decay: 260ms,
    sustain: 0.55,
    release: 85ms,
    gain: 0.56,
)
    .hpf(135hz)
    .lpf(5.8khz)
    .chorus(#ensemble, warmth: 0.35, mix: 0.44)
    .width(1.48)
growl = Fm(
    algo: 1,
    op1_ratio: 1,
    op2_ratio: 1.5,
    op3_ratio: 3,
    op4_ratio: 4,
    index: 3.4,
    feedback: 0.32,
    attack: 8ms,
    decay: 240ms,
    sustain: 0.35,
    release: 90ms,
    gain: 0.46,
)
    .hpf(160hz)
    .lpf(4.8khz)
    .width(1.22)
atmo = DarkPad(cutoff: 4.8khz, gain: 0.62)
    .hpf(360hz)
    .width(1.22)
drums = Bus(kick, sn_body, sn_crack, sn_clap, sn_roll, hat_c, hat_o, crash)
    .drum_bus_glue()
master = MasterBus(preset: #transparent, limiter_ceiling: -1.1db)

kick.duck(sub, wobble, growl, atmo, amount: 0.65, release: 70ms)
sn_body.duck(wobble, growl, amount: 0.55, release: 80ms)

mix {
    drums   2db
    sub     0.5db
    wobble  0.5db   pan: -0.36
    growl   0.5db   pan: 0.38
    atmo    -2.5db  pan: 0.16
}

#drop_a 4bars {
    // Authentic half-time stomp: kick on 1, 3-layer 200 Hz snare on 3
    kick     [X _ _ _  _ _ _ _  _ _ _ _  _ _ x _]
    sn_body  [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    sn_crack [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ o]
    sn_clap  [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    hat_c    [x o x o  x o x o  x o x o  x o X o]
    hat_o    [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
    crash    [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    sub      [F1:4@0.94  ~ _ _ Ab1:2@0.82 G1:2@0.78 F1:4@0.9 ~  _ _ Eb1:2@0.8  F1:2@0.84]
    wobble   [ F2@0.78(cutoff: 900hz) _ F2@0.94(cutoff: 2.6khz) _
               Ab2@0.96(cutoff: 3.1khz) _ G2@0.76(cutoff: 1.4khz) _
               _ _ F2@0.9(cutoff: 2.4khz)  _
               Eb2@0.82(cutoff: 1.8khz) _ F2@0.92(cutoff: 2.9khz) _
             | F2@0.8(cutoff: 1.2khz) _ C3@0.98(cutoff: 3.4khz) _
               Ab2@0.86                 _ G2@0.8(cutoff: 2.2khz)  _
               _ _ F2@0.92(cutoff: 2.8khz) _
               Eb2@0.86(cutoff: 3khz)   _ F2@0.78                 _ ]
    growl    [_ _ _ _  _ _ _ _  _ _ C3@0.82 _  Ab2@0.72 _ _ _]
    atmo     [Fm:4bars]
}

#build 2bars {
    hat_c  [o _ o _  x _ x _  x o x o  x o X o]
    atmo   [Fm:2bars]
    wobble [F2:2@0.7 _ F2:2@0.78 _ Ab2:2@0.84  _ G2:2@0.8 _]
    wobble.cutoff 600hz -> 3.2khz over 2bars
    last(1bar) {
        // Dedicated roll snare leaves the main 200 Hz drop snare clean
        sn_roll.roll(16, dur: 1bar).vel(0.24 -> 0.8)
    }
}

#drop_b 4bars {
    // Switch-up: syncopated double-kick + call-and-response FM growl
    kick     [X _ _ _  _ _ x _  _ _ _ _  X _ _ _]
    sn_body  [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    sn_crack [_ _ _ _  _ _ _ _  X _ _ _  _ _ x _]
    sn_clap  [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    hat_c    [X o x o  X o x o  X o x o  x o X o]
    hat_o    [_ _ x _  _ _ _ _  _ _ x _  _ _ _ _]
    sub      [F1:3@0.95 _  _ _ Ab1:2@0.84  F1:2@0.88 F1:3@0.92 _ _ _  Eb1:2@0.82 C1:2@0.86]
    wobble   [ F2@0.94(cutoff: 2.8khz) _ _                       F2@0.76(cutoff: 1.4khz)
               Ab2@0.96(cutoff: 3.3khz) _ F2@0.8                   _
               _ _ F2@0.9(cutoff: 2.4khz) _
               Ab2@0.92(cutoff: 3khz) _ G2@0.78 _
             | F2@0.94(cutoff: 3.1khz) _ C3@0.98(cutoff: 3.6khz) _
               _                        _ Bb2@0.86(cutoff: 2.5khz) _
               _ _ Ab2@0.84               _
               G2@0.8(cutoff: 2.2khz) _ F2@0.78 _ ]
    growl    [_ _ F2@0.82 _  _ _ _ _  _ _ C3@0.88 _  Bb2@0.78 _ Ab2@0.74 _]
    atmo     [Fm:2bars Db:2bars]
}

song {
    #drop_a
    #build
    #drop_b
}
```
