# Blueprint A: Peak-Time Warehouse Techno & Acid (138 BPM, G minor)

Concise, multi-section warehouse techno blending `stdlib` club drums and FX chains with a custom `#diode` acid synth, Euclidean percussion, dynamic filter sweeps, and a breathing `#acid_break` between `#drop_a` and `#drop_b`.

```tona
use "stdlib/drums/kits.tona"
use "stdlib/fx/tone_shapers.tona"
use "stdlib/instruments/bass.tona"
use "stdlib/instruments/pads.tona"

bpm: 138
root: G1
scale: #minor
kit: #club_drum_kit

// Custom diode-ladder acid voice with snappy ADSR and per-step cutoff movement
acid = PolySynth(
    voices: 1,
    waveform: #saw,
    filter_type: #diode,
    cutoff: 1.1khz,
    res: 0.72,
    drive: 0.55,
    attack: 2ms,
    decay: 180ms,
    sustain: 0.12,
    release: 90ms,
    gain: 0.52,
)
    .hpf(240hz)
    .eq(peak1_freq: 360hz, peak1_gain: -4db, peak1_q: 1)
    .tape_echo_space(time: 3/16, feedback: 0.42, mix: 0.3)
rumble = SubBass(cutoff: 190hz, gain: 0.54).mono_maker(120hz)
drone = DarkPad(cutoff: 5.2khz, gain: 0.62)
    .hpf(420hz)
    .eq(peak1_freq: 360hz, peak1_gain: -5db, peak1_q: 1)
    .width(1.1)
stab = PolySynth(
    voices: 6,
    waveform: #saw,
    unison: 0.68,
    detune: 0.14,
    spread: 0.62,
    filter_type: #ladder24,
    cutoff: 3.6khz,
    res: 0.3,
    attack: 4ms,
    decay: 320ms,
    sustain: 0.36,
    release: 220ms,
    gain: 0.94,
)
    .hpf(380hz)
    .eq(peak1_freq: 360hz, peak1_gain: -4db, peak1_q: 1)
    .dub()
    .width(1.22)
drums = Bus(kick, snare, rim, hat_c, hat_o, ride)
    .lpf(10.5khz).drum_bus_glue()
master = MasterBus(preset: #transparent, limiter_ceiling: -1.1db)

kick.duck(rumble, drone, stab, amount: 0.62, release: 70ms)
kick.duck(acid, amount: 0.4, release: 60ms)

mix {
    drums   -1.5db
    rumble  -0.5db
    acid    -2.5db  pan: 0.22
    stab    3db     pan: -0.36
    drone   -2.5db  pan: 0.36
}

#drop_a 4bars {
    kick.four()
    hat_c  [x o x o  x o X o  x o x o  x o X o]
    hat_o  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    rim    [x(5, 16)]
    rumble [G1@0.92 ~ _ G1@0.72  _ G1@0.8 _ _  G1@0.9 ~ _ G1@0.7  _ _ Bb1@0.78 _]
    acid   [ G2@0.72(cutoff: 900hz) _ G2@0.86(cutoff: 1.6khz) _
             Bb2@0.94(cutoff: 2.2khz) _ G2@0.74 _
             F2@0.76                  _ G2@0.88(cutoff: 1.8khz) _
             Ab2@0.96(cutoff: 2.6khz) _ G2@0.72 _
           | G2@0.78                _ G3@0.96(cutoff: 2.8khz) _
             F2@0.76                  _ D2@0.72 _
             Eb2@0.88(cutoff: 1.9khz) _ F2@0.76                 _
             G2@0.92(cutoff: 2.4khz)  _ _       _ ]
    drone  [Gm:4bars]
    stab   [Gm7:1bar _:1bar Bb:1bar _:1bar]
}

#acid_break 2bars {
    hat_c [_ _ o _  _ _ o _  _ _ o _  x o x o]
    drone [Gm:2bars]
    acid  [G2@0.72 _ G2@0.82 _  Bb2@0.9 _ G2@0.74 _  Ab2@0.92 _ G2@0.76 _  F2@0.8 _ D2@0.72 _]
    acid.cutoff 650hz -> 3.4khz over 2bars
    last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.22 -> 0.72)
    }
}

#drop_b 4bars {
    kick.four()
    snare.backbeat()
    hat_c  [X o x o  x o X o  x o x o  x o X o]
    hat_o  [_ _ X _  _ _ x _  _ _ X _  _ _ x _]
    ride   [x(3, 8) x(3, 8)]
    rumble [G1@0.94 ~ _ G1@0.74  _ G1@0.82 _ _  Ab1@0.92 ~ _ Ab1@0.72  _ G1@0.8 _ _]
    acid   [ G2@0.82(cutoff: 1.4khz) _ G3@0.96(cutoff: 3.2khz) _
             Bb2@0.86                _ G2@0.74  _
             Ab2@0.94(cutoff: 2.8khz) _ G2@0.76 _
             F2@0.8                _ D2@0.72 _
           | G2@0.8                  _ Bb2@0.86                _
             C3@0.98(cutoff: 3.4khz) _ Bb2@0.82 _
             Ab2@0.86                 _ G2@0.74 _
             F2@0.88(cutoff: 2khz) _ G2@0.78 _ ]
    drone  [Gm:2bars Ab:2bars]
    stab   [Gm7:1bar _:1bar Ab:1bar _:1bar]
}

song {
    #drop_a
    #acid_break
    #drop_b
}
```
