---
name: dubstep_tona
description: Compose, sound-design, arrange, and master heavy dubstep, wobble bass, half-time stomp grooves, accelerating drum rolls, and multi-device translated mixes in Tona.
---

# Dubstep Composition & Sound Design in Tona

This skill covers end-to-end heavy dubstep and bass music production in Tona and the Tona audio engine. It documents prompt engineering principles, acoustic physics, synthesizer patch architectures, arrangement structures, and mastering chains necessary to produce authentic, hard-hitting tracks that translate across club subwoofers, studio monitors, laptops, and mobile devices.

---

## 1. Prompt Engineering for Heavy Bass Music

Producing authentic dubstep requires structured, musically precise prompting rather than open-ended genre requests.

### Why Naive Prompts Fail

| Naive Prompt                    | Sonic Failure Mode                                           | Root Cause                                                                                                              |
| :------------------------------ | :----------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------- |
| `"Make a dubstep banger"`       | Polka/techno 4/4 beats or hollow 8-bit chip tunes            | Engine defaults to straight 4/4 kicks without half-time snare anchoring.                                                |
| `"Make heavy wobble bass"`      | Unpitched white-noise hiss or static hash                    | Over-indexing on naive FM modulation index ($> 9.5\text{ rad}$) causes chaos noise in phase modulation.                 |
| `"Add a drum roll build"`       | Washed-out white noise drone                                 | Reusing standard 250 ms drop snares across 16th-note rolls blurs transients into a smeared tail.                        |
| `"Make it loud and bass heavy"` | Muddy club bass that disappears or buzzes tinnily on laptops | Pure sine subs (<60 Hz) lack harmonic overtones for small-speaker translation; harsh leads and hats pile up above them. |

### The 5-Part Dubstep Prompt Formula

When prompting or directing an agent to compose dubstep in Tona, specify:

1. **Tempo & Half-Time Pulse**: Explicitly state `140 BPM` with half-time kick/snare pulse (Kick on Beat 1, Snare on Beat 3).
2. **Snare Architecture**: Request a 3-layer 200 Hz snare (transient hit + 196 Hz G3 fundamental body + stereo clap).
3. **Wobble Sound Design**: Specify pitch-locked FM (low feedback $\le 0.09$, modulation depth $0.34..0.42$) layered with unison saw/pulse oscillators into resonant 4-pole Ladder filters and vowel Formant filters.
4. **Build Acceleration**: Demand an 8-bar acceleration through metric gears (half-time $\rightarrow$ 4x4 $\rightarrow$ double-time $\rightarrow$ 8ths $\rightarrow$ 16ths $\rightarrow$ ratchet burst) ending in a 2-beat pre-drop air pocket.
5. **Multi-Device Translation**: Enforce psychoacoustic missing fundamental harmonic saturation on sub-bass, low-mid mud scoop at 340–480 Hz on the parts that pile up there, and one light master (the engine `MasterBus`).

### Iterative Diagnostic Prompts

When refining a draft dubstep track, use targeted diagnostic prompts:

- **If the beat feels rushed or polka-like**:
  _"The rhythm is confused. In 140 BPM, place the primary kick on Beat 1 and the heavy snare on Beat 3 for a true half-time dubstep stomp. Reserve 4-on-the-floor kicks strictly for the Part B climax switchup."_
- **If the wobble sounds like digital noise**:
  _"The FM index is overloading. Lower `fm_depth` to 0.36 and `feedback` to 0.07. Layer a detuned 3-oscillator unison saw into the same filter, sweep cutoff from 120 Hz to 2200 Hz, and route through Formant { vowel: 0.44 } and Distortion { mode: #tanh }."_
- **If the drum roll washes out**:
  _"Add a dedicated short-decay roll snare (`decay: 0.16, tone: 0.62, punch: 0.85`). Accelerate from 8ths in Bar 6 to 16ths in Bar 7, ratchet in Bar 8 Beats 1-2, and leave Beats 3-4 completely silent before the drop."_
- **If the track sounds tinny on phone or laptop speakers**:
  _"Add psychoacoustic missing-fundamental harmonic reinforcement to the sub-bass with warm saturation up to 320 Hz so small speakers carry the bassline. Fix harsh leads and hats on their own buses, and keep the master to the engine `MasterBus` with no extra limiter chain."_

---

## 2. Rhythm Architecture: Half-Time Stomp & 3-Layer Snare

Dubstep operates at 140 BPM, but its perceived pulse is 70 BPM.

### Half-Time Stomp vs. Double-Time Mistake

In Tona `track [16 tokens]`, 16 tokens represent 4 beats (1 bar):

- **Incorrect (Double-Time / Polka)**: `kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]` (Beats 1 & 3), `snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]` (Beats 2 & 4). Alternates every 0.428s.
- **Correct (Half-Time Dubstep Stomp)**: `kick [X _ _ _  _ _ _ _  _ _ x _  _ _ _ _]` (Beat 1 with ghost pickup), `snare [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]` (Beat 3). 0.857s between kick and snare.

### The 3-Layer 200 Hz Snare Cannon

A heavy dubstep snare requires three synchronized layers:

1. **Transient Click & Snap**: Fast noise crack with high punch.
2. **Tuned 196 Hz (G3) Fundamental Body**: A dedicated triangle synth with 1 ms attack and 145 ms decay, providing chest-hitting weight.
3. **Stereo Flam & Room Space**: A wide clap routed through pre-delayed plate reverb.

```tona
kick = Drum(
    #kick,
    pitch: 0.2,
    decay: 0.48,
    tone: 0.58,
    punch: 1,
    gain: 0.98,
)
snare = Drum(
    #snare,
    pitch: 0.4,
    decay: 0.45,
    tone: 0.6,
    punch: 0.98,
    gain: 0.82,
)
clap = Drum(
    #clap,
    pitch: 0.52,
    decay: 0.54,
    tone: 0.66,
    gain: 0.82,
)
snare_body = Synth(
    waveform: #triangle,
    cutoff: 950hz,
    res: 0.68,
    env_mod: 680hz,
    attack: 1ms,
    decay: 145ms,
    sustain: 0,
    release: 45ms,
    gain: 0.74,
)
snare_verb = Reverb(
    room_size: 0.42,
    decay: 0.38,
    damping: 0.58,
    pre_delay: 10ms,
    mix: 0.2,
)
snare_eq = Eq(
    low_freq: 196hz,
    low_gain: 1.5db,
    peak1_freq: 380hz,
    peak1_gain: -3.5db,
    peak1_q: 1.2,
    peak2_freq: 2.6khz,
    peak2_gain: -10.5db,
    peak2_q: 1.2,
    high_freq: 6.2khz,
    high_gain: 0.5db,
)

kick -> out
snare -> snare_eq
snare_body -> snare_eq
clap -> snare_verb -> snare_eq
snare_eq -> out
```

### Drop Climax Switchup (Part B)

In Part B of the drop, switch the kick to 4-on-the-floor while holding the snare firmly on Beat 3:

```tona
snare_body = Synth(
    waveform: #triangle,
    cutoff: 950hz,
    decay: 145ms,
    sustain: 0,
    gain: 0.74,
)

#drop_climax 4bars {
    kick       [X _ _ _  X _ _ _  X _ _ _  X _ _ _].vel(0.96)
    snare      [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _].vel(0.92)
    clap       [_ _ _ _  _ _ _ _  x _ _ _  _ _ _ _].vel(0.8)
    snare_body [_ _ G3@0.94 _]/4
}

song {
    #drop_climax
}
```

---

## 3. Sub-Bass & Spectral Demasking

Sub-bass (35–90 Hz) is the physical anchor of dubstep. It must remain pure, centered, and dynamically carved around drum transients.

### Clean Sub Architecture

1. **Pure Fundamental**: Use a dedicated `Synth` with `#sine` waveform tracking every bass note.
2. **Harmonic Satiation**: Add slight drive (`0.30..0.35`) and cutoff at `320 Hz` to generate audible 2nd and 3rd harmonics without muddiness.
3. **Phase-Locked Mono Summing**: Collapse all frequencies below `120 Hz` to mono using `MonoMaker`.
4. **Keyed Ducking**: Route the kick into both `SpectralDemask` and a fast FET `Compressor`.

```tona
sub_bass = Synth(
    waveform: #sine,
    drive: 0.32,
    cutoff: 320hz,
    res: 0.55,
    attack: 3ms,
    decay: 320ms,
    sustain: 0.9,
    release: 55ms,
    gain: 0.68,
)
sub_demask = SpectralDemask(amount: 0.65)
sub_mono   = MonoMaker(crossover: 130hz, mono_amount: 1)
sub_sc = Compressor(
    thresh: -24db,
    ratio: 10,
    attack: 0.8ms,
    release: 85ms,
    sidechain_hpf: 20hz,
    makeup: 0db,
)

kick -> sub_demask.sidechain
kick -> sub_sc.sidechain
sub_bass -> sub_demask -> sub_mono -> sub_sc
```

---

## 4. The 4-Speed Wobble Bass Arsenal

Authentic dubstep avoids monotonous single-speed LFOs. High-energy drops alternate between 4 metric speeds across the bar.

### The Pitch-Locked FM + Analog Unison Hybrid

Naive FM with excessive modulation depth creates white noise because `fast_sin_norm` scales $1.0 = 2\pi\text{ rad}$. The solution is moderate FM depth coupled with detuned analog unison oscillators:

```tona
lfo_quarter = Lfo(rate: 1/4, shape: #sine, depth: 0.38)
wab_growl = Fm(
    op1_ratio: 1,
    op1_level: 0.96,
    op1_attack: 2ms,
    op1_decay: 440ms,
    op1_sustain: 0.9,
    op1_release: 55ms,
    op2_ratio: 2,
    op2_level: 0.86,
    op2_attack: 2ms,
    op2_decay: 380ms,
    op2_sustain: 0.8,
    op2_release: 50ms,
    op3_ratio: 3,
    op3_level: 0.68,
    op3_attack: 2ms,
    op3_decay: 300ms,
    op3_sustain: 0.64,
    op3_release: 45ms,
    op4_ratio: 4,
    op4_level: 0.5,
    op4_attack: 2ms,
    op4_decay: 240ms,
    op4_sustain: 0.48,
    op4_release: 40ms,
    algo: 2,
    carrier_1: 1,
    carrier_2: 0.85,
    fm_depth: 0.36,
    feedback: 0.07,
    cutoff: 4.2khz,
    res: 0.32,
    gain: 0.92,
)
saw_growl = Synth(
    waveform: #saw,
    detune: 0.24,
    cutoff: 3.8khz,
    res: 0.35,
    env_mod: 600hz,
    drive: 0.52,
    attack: 2ms,
    decay: 420ms,
    sustain: 0.88,
    release: 55ms,
    gain: 0.84,
)
growl_flt = LadderFilter(
    cutoff: 620hz,
    res: 0.5,
    drive: 1.6,
    oversample: 2,
)
growl_formant = Formant(vowel: 0.38, res: 0.36)
growl_dist = Distortion(
    mode: #tanh,
    drive: 0.58,
    mix: 0.68,
    gain: 1.28,
)

lfo_quarter -> growl_flt.cutoff
lfo_quarter -> growl_formant.vowel
wab_growl -> growl_flt
saw_growl -> growl_flt
growl_flt -> growl_formant -> growl_dist
```

### The 4 Clock-Synced LFO Speeds

Use tempo-synced fractional divisions on `Lfo(rate: ...)` so LFO speeds automatically lock to the track `bpm:`:

- **`rate: 1/4` (2.333 Hz at 140 BPM)**: Monster Growl ("BWAAAH - WUUUB"), fundamental sweep from 75 Hz to 1500 Hz.
- **`rate: 1/8` (4.667 Hz at 140 BPM)**: Classic Wobble ("WUB-WUB-WUB-WUB"), rhythmic bounce.
- **`rate: 1/12` (7.000 Hz at 140 BPM)**: Hypnotic Triplet ("WUB-A-WUB"), provides syncopated rolling motion.
- **`rate: 1/16` (9.333 Hz at 140 BPM)**: Machine-Gun Vowel Stutter ("YOI-YOI-YOI-YOI"), high-intensity turnaround fill.

### Wobble Bus Processing: OTT & Anti-Fizz LPF

Wobble buses require multi-band upward/downward compression (`MultibandCompressor`) to pin midrange body, followed by a steep low-pass filter at 2.4–3.2 kHz to remove high-frequency aliasing hash:

```tona
bass_ott = MultibandCompressor(
    crossover1: 140hz,
    crossover2: 1.8khz,
    l_thresh: -16db,
    l_ratio: 3.4,
    l_attack: 5ms,
    l_release: 70ms,
    l_makeup: 1db,
    m_thresh: -18db,
    m_ratio: 4,
    m_attack: 2ms,
    m_release: 45ms,
    m_makeup: 2.4db,
    h_thresh: -20db,
    h_ratio: 4.5,
    h_attack: 1.5ms,
    h_release: 40ms,
    h_makeup: 0.4db,
    lookahead: 0ms,
)
bass_lpf = LowPass(cutoff: 2.8khz, q: 0.707)

bass_bus -> bass_ott -> bass_lpf
```

---

## 5. Drum Roll Acceleration & Pre-Drop Air-Pocket

Build-ups build tension through metric gear changes and strict transient separation.

### The Separate Roll Snare Rule

Drop snares have long natural decays (200–300 ms). Playing them as 16th notes (107 ms spacing) causes tails to overlap into noise mud. Always instantiate a dedicated `snare_roll`:

```tona
snare_roll = Drum(
    #snare,
    pitch: 0.48,
    decay: 160ms,
    tone: 0.62,
    punch: 0.85,
    gain: 0.7,
)
```

### The 8-Bar Tension Gear Formula

| Bar                   | Metric Gear          | Drum Pattern                                                      | Function                                        |
| :-------------------- | :------------------- | :---------------------------------------------------------------- | :---------------------------------------------- |
| **Bars 1–2**          | Half-Time            | Kick on 1, Snare on 3                                             | Establish initial build tension                 |
| **Bars 3–4**          | 4-on-the-Floor       | Kick on 1, 2, 3, 4; Snare on 2 & 4                                | Step up rhythmic density                        |
| **Bar 5**             | Double-Time March    | Kick & Snare on all 4 beats: `X _ _ _  X _ _ _  X _ _ _  X _ _ _` | First energy spike                              |
| **Bar 6**             | 8th-Note Drive       | Kick & Snare 8ths: `X _ X _  X _ X _  X _ X _  X _ X _`           | Drive forward momentum                          |
| **Bar 7**             | 16th Machine-Gun     | Roll Snare 16ths: `x X x X  x X x X  x X x X  x X x X`            | Climax velocity acceleration                    |
| **Bar 8 (Beats 1-2)** | 32nd Ratchet         | Ratchet burst: `X X X X  X X X X`                                 | Peak tension release                            |
| **Bar 8 (Beats 3-4)** | **Dead Air Silence** | Complete silence: `_ _ _ _  _ _ _ _`                              | Pre-drop air-pocket for vocal call / solo growl |

```tona
snare_roll = Drum(
    #snare,
    pitch: 0.48,
    decay: 160ms,
    tone: 0.62,
    punch: 0.85,
    gain: 0.7,
)

#tension_build 8bars {
    kick       [ X _ _ _  _ _ _ _  _ _ x _  _ _ _ _
               | X _ _ _  _ _ _ _  _ _ x _  _ _ _ _
               | X _ _ _  X _ _ _  X _ _ _  X _ _ _
               | X _ _ _  X _ _ _  X _ _ _  X _ _ _
               | X _ _ _  X _ _ _  X _ _ _  X _ _ _
               | X _ X _  X _ X _  X _ X _  X _ X _
               | X _ X _  X _ X _  X _ X _  X _ X _
               | X _ _ _  X _ _ _  _ _ _ _  _ _ _ _ ].vel(0.96)
    snare_roll [ _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _
               | _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _
               | _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _
               | _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _
               | _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _
               | x _ x _  x _ x _  x _ x _  x _ x _
               | x X x X  x X x X  x X x X  x X x X
               | X X X X  X X X X  _ _ _ _  _ _ _ _ ].vel(0.95)
}

song {
    #tension_build
}
```

---

## 6. Multi-Device Mastering & Translation

Small laptop and mobile speakers roll off steeply below 180 Hz, so a mix that leans on its sub sounds thin on a phone. Build translation into the bass and the mix, and keep the master light.

### The Missing-Fundamental Psychoacoustic Principle

The human brain reconstructs perceived sub pitch $f_0$ (e.g. 43 Hz F1) if coherent upper harmonics ($2f_0, 3f_0, 4f_0$) are present in the 85–350 Hz band. Warm analog saturation on the sub-bass and low-mids ensures mobile listeners hear the bassline clearly.

### Master Bus Configuration

`out` is already the engine `MasterBus` (mono low end, EQ, glue compression, loudness normaliser, true-peak limiter). Declare it once and route the mix straight into it. A multiband compressor, bus compressor, tape stage, and limiter stacked in front of it masters the drop twice.

```tona
master_mono   = MonoMaker(crossover: 120hz, mono_amount: 1)
master_imager = StereoImager(width: 1.32, haas_ms: 0ms, freq_width: 0.42)
master        = MasterBus(preset: #club, loudness_target: -12, eq_peak2_gain: 0db)

mix_bus -> master_mono -> master_imager
```

### Target Verification Targets

- **Integrated Loudness**: `-11.0 to -13.5 LUFS`
- **True Peak**: `<= -1.0 dBTP` (the engine ceiling defaults to `-1.2 dBTP` on `#transparent`)
- **Crest Factor**: `11.0 to 14.5 dB` on the drop
- **Limiter Load**: about `3 dB` or less on the drop (6 dB check in `genre_sound_engineering` Pillar V)
- **Phase Correlation**: `+0.75 to +0.95`
- **Missing Fundamental Ratio**: $\ge 0.35$ (evaluated via `scripts/analyze_audio.py --device-check`)

---

## 7. Flagship 140 BPM Dubstep Drop Template

A complete, self-contained reference template implementing all dubstep sound design and mixing rules:

```tona
bpm: 140
root: F1
scale: #minor

kick = Drum(
    #kick,
    pitch: 0.2,
    decay: 0.48,
    tone: 0.34,
    punch: 0.96,
    gain: 0.92,
)
snare = Drum(
    #snare,
    pitch: 0.4,
    decay: 0.45,
    tone: 0.56,
    punch: 0.96,
    gain: 0.82,
)
clap = Drum(
    #clap,
    pitch: 0.52,
    decay: 0.54,
    tone: 0.62,
    gain: 0.82,
)
hat_c = Drum(
    #hat_closed,
    pitch: 0.52,
    decay: 0.03,
    brightness: 8.5khz,
    tone: 0.72,
    gain: 0.84,
)
hat_o = Drum(
    #hat_open,
    pitch: 0.44,
    decay: 0.22,
    brightness: 9.2khz,
    tone: 0.58,
    gain: 0.54,
)

snare_body = Synth(
    waveform: #triangle,
    cutoff: 950hz,
    res: 0.68,
    env_mod: 680hz,
    attack: 1ms,
    decay: 145ms,
    sustain: 0,
    release: 45ms,
    gain: 0.72,
)
snare_verb = Reverb(
    room_size: 0.42,
    decay: 0.38,
    damping: 0.58,
    pre_delay: 10ms,
    mod_depth: 0,
    width: 1.25,
    mix: 0.24,
)
snare_eq = Eq(
    low_freq: 196hz,
    low_gain: 2db,
    peak1_freq: 380hz,
    peak1_gain: -4db,
    peak1_q: 1.2,
    peak2_freq: 2.7khz,
    peak2_gain: -1.5db,
    peak2_q: 1,
    high_freq: 8.5khz,
    high_gain: 2db,
)
hat_chorus = Chorus(rate: 0.65hz, depth: 0.52, mix: 0.48)
drum_bus = Compressor(
    thresh: -12db,
    ratio: 3,
    attack: 5ms,
    release: 65ms,
    makeup: 0.5db,
)

sub_bass = Synth(
    waveform: #sine,
    osc2_type: 2,
    detune: 0.02,
    drive: 0.34,
    cutoff: 320hz,
    res: 0.55,
    attack: 3ms,
    decay: 320ms,
    sustain: 0.9,
    release: 55ms,
    gain: 0.54,
)
sub_demask = SpectralDemask(amount: 0.65)
sub_mono   = MonoMaker(crossover: 130hz, mono_amount: 1)
sub_sc = Compressor(
    thresh: -24db,
    ratio: 10,
    attack: 0.8ms,
    release: 85ms,
    sidechain_hpf: 20hz,
)

lfo_growl = Lfo(rate: 1/8, shape: #sine, depth: 0.38)
fm_bass = Fm(
    op1_ratio: 1,
    op1_level: 0.96,
    op1_attack: 2ms,
    op1_decay: 380ms,
    op1_sustain: 0.88,
    op1_release: 50ms,
    op2_ratio: 2,
    op2_level: 0.88,
    op2_attack: 2ms,
    op2_decay: 340ms,
    op2_sustain: 0.78,
    op2_release: 45ms,
    op3_ratio: 3,
    op3_level: 0.72,
    op3_attack: 2ms,
    op3_decay: 280ms,
    op3_sustain: 0.66,
    op3_release: 40ms,
    algo: 2,
    carrier_1: 1,
    carrier_2: 0.85,
    fm_depth: 0.36,
    feedback: 0.07,
    cutoff: 4.2khz,
    gain: 0.92,
)
saw_bass = Synth(
    waveform: #saw,
    osc2_type: 2,
    osc3_type: 1,
    detune: 0.24,
    cutoff: 3.8khz,
    res: 0.35,
    env_mod: 650hz,
    drive: 0.52,
    attack: 2ms,
    decay: 360ms,
    sustain: 0.86,
    release: 50ms,
    gain: 0.84,
)
bass_filter = LadderFilter(
    cutoff: 620hz,
    res: 0.5,
    drive: 1.6,
    oversample: 2,
)
bass_formant = Formant(vowel: 0.44, res: 0.36)
bass_dist = Distortion(
    mode: #tanh,
    drive: 0.56,
    mix: 0.65,
    gain: 1.24,
)
bass_lpf = LowPass(cutoff: 3.2khz, q: 0.82)
bass_eq = Eq(
    low_freq: 85hz,
    low_gain: 1db,
    peak1_freq: 320hz,
    peak1_gain: -7.5db,
    peak1_q: 1.1,
    peak2_freq: 1.4khz,
    peak2_gain: 6db,
    peak2_q: 1.2,
    high_freq: 4.2khz,
    high_gain: -1.5db,
)
bass_chorus = Chorus(rate: 0.42hz, depth: 0.58, mix: 0.48)
bass_sc = Compressor(
    thresh: -23db,
    ratio: 9.5,
    attack: 0.8ms,
    release: 85ms,
    sidechain_hpf: 20hz,
    makeup: 1db,
)

dark_stab = PolySynth(
    waveform: #saw,
    waveform_secondary: #pulse,
    osc_mix: 0.42,
    unison: 0.85,
    detune: 0.24,
    spread: 0.65,
    timbre: 0.78,
    cutoff: 2.7khz,
    res: 0.24,
    env_mod: 12semitones,
    attack: 8ms,
    decay: 420ms,
    sustain: 0.74,
    release: 140ms,
    gain: 0.52,
)
synth_hpf    = HighPass(cutoff: 220hz, q: 0.707)
synth_chorus = Chorus(rate: 0.52hz, depth: 0.68, mix: 0.58)
synth_sc = Compressor(
    thresh: -22db,
    ratio: 8.5,
    attack: 1ms,
    release: 88ms,
    sidechain_hpf: 20hz,
    makeup: 1.2db,
)

master_mono   = MonoMaker(crossover: 120hz, mono_amount: 1)
master_imager = StereoImager(width: 1.32, haas_ms: 0ms, freq_width: 0.42)
master        = MasterBus(preset: #transparent)

kick -> sub_demask.sidechain
kick -> sub_sc.sidechain
kick -> bass_sc.sidechain
kick -> synth_sc.sidechain
snare -> sub_sc.sidechain
snare -> bass_sc.sidechain
snare -> synth_sc.sidechain

kick -> master_mono
snare -> snare_eq
snare_body -> snare_eq
clap -> snare_verb -> snare_eq
snare_eq -> drum_bus
hat_c -> drum_bus
hat_o -> hat_chorus -> drum_bus
drum_bus -> master_mono

sub_bass -> sub_demask -> sub_mono -> sub_sc -> master_mono
fm_bass -> bass_filter
saw_bass -> bass_filter
bass_filter -> bass_formant -> bass_dist -> bass_lpf -> bass_eq -> bass_chorus -> bass_sc -> master_mono
dark_stab -> synth_hpf -> synth_chorus -> synth_sc -> master_mono
master_mono -> master_imager

lfo_growl -> bass_filter.cutoff
lfo_growl -> bass_formant.vowel

#dubstep_drop 4bars {
    kick       [X _ _ _  _ _ _ _  _ _ x _  _ _ _ _].vel(0.96)
    snare      [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _].vel(0.94)
    clap       [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _].vel(0.88)
    snare_body [_ _ G3@0.94 _]/4
    hat_c      [_ _ x _  _ _ x _  _ _ x _  _ _ x _].vel(0.82)
    hat_o      [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _].vel(0.64)

    dark_stab  [Fm:1bar  Gbmaj:1bar  Fm:1bar  Em:1bar].vel(0.82)

    sub_bass   [ F1@0.92 ~        F1@0.88 Gb1@0.88
               | F1@0.92 Ab1@0.88 G1@0.9  Gb1@0.88
               | F1@0.92 Ab1@0.88 G1@0.9  Gb1@0.88
               | E1@0.92 ~        G1@0.88 C1@0.9   ]/4

    bass_pat = [ F1@0.96 ~        F1@0.92 Gb1@0.92
               | F1@0.96 Ab1@0.92 G1@0.94 Gb1@0.92
               | F1@0.96 Ab1@0.92 G1@0.94 Gb1@0.92
               | E1@0.96 ~        G1@0.92 C1@0.94  ]/4
    fm_bass bass_pat
    saw_bass bass_pat
}

song {
    #dubstep_drop
}
```

---

## 8. Heavy Hybrid-Trap Pitch-Dive Bass & Anti-Ringtone Intros

When building **modern hybrid-trap / bass-heavy festival drops** (145–155 BPM half-time) without thin or ringtone-like openings:

- **Full-Spectrum Opening, Bridge & Build Contrast**: Avoid 7-harmonic `#brass`/`#horns`, bare `#piano`/`#pluck` 16th-note arps, and sub-6 kHz blanket LPFs. Stack an opening `#svf_lp` supersaw (`3 -> 15 kHz`) + 12-partial `Additive(blur: 0.55, shimmer: 0.5)` halo + breathy `Voice(voice: #soprano, breath: 0.22, formant: 2)` + `4–16.5 kHz` pink-noise air + wide Reese; evacuate `< 160 Hz` sub in the final 4 build bars under a `2.2 -> 16.5 kHz` stereo noise riser into a 2-beat reverbed vocal blackout; and write a contrasting deceptive-harmony bridge (`bVI -> bVII -> i -> bIII` -> `iv -> V7`).
- **Stadium Supersaw Walls & Sustained Long-Tone Hooks (Zero Ringtone Chatter)**: Replace staccato 16th-note single-voice drop leads with a sidechained 3-tier chord wall (12-voice `#saw + #pulse` at `15.5 kHz` + 6-voice `Wavetable(spectral_morph: 1)` + `6–16 kHz` noise shimmer into `Exciter` and 3-band `MultibandCompressor`), crowned by a sustained long-tone gliding lead (`Wavetable` + unison `#saw`) and breathy vocal-chop answers in phrase gaps.
- **Split-Band OTT Bass, White-Noise Snare Crack & Glossy `13–16 kHz` Tops**: Pair a mono `< 135 Hz` sub (saturated at `98/192 Hz` for `MFR >= 0.5`) with a stereo `125 Hz – 16 kHz` mid/top growl (LFO-morphing `Wavetable` + integer-ratio 4-op `Fm` at `12 kHz` + hard-sync `#saw` + gated `5–15.5 kHz` noise erosion into `-2.5 dB @ 380 Hz`, `Exciter`, and `MultibandCompressor`), a 4-layer `198 Hz` + `4–15 kHz` noise-tail snare (`Reverb damp: 0.22`), `13–15 kHz` swung hats/shakers/tambourines/rides/crashes, and a Drop-2 4×4 switch-up (targeting `-1.5..-0.4 dB/oct` `1–8 kHz` slope and `-7..-4 dB` `16 kHz` air):

```tona
bubble_bass = PolySynth(
    voices: 1,
    waveform: #saw,
    waveform_secondary: #pulse,
    osc_mix: 0.46,
    filter_type: #ladder24,
    cutoff: 300hz,
    res: 0.64,
    filter_env_amount: 30,
    filter_attack: 12ms,
    filter_decay: 145ms,
    filter_sustain: 0.16,
    pitch_env_amount: -12,
    pitch_decay: 88ms,
    attack: 9ms,
    decay: 210ms,
    sustain: 0.32,
    release: 46ms,
    glide: 42ms,
    drive: 0.3,
    gain: 1.05,
)
    .distortion(
        mode: #tanh,
        drive: 0.4,
        mix: 0.66,
        oversample: 1,
    )
    .phaser(
        rate: 3.125hz,
        depth: 0.5,
        feedback: 0.4,
        stages: 6,
        mix: 0.36,
    )
    .lpf(3khz)

zap_bass = PolySynth(
    voices: 1,
    waveform: #pulse,
    waveform_secondary: #saw,
    osc_mix: 0.48,
    filter_type: #ladder24,
    cutoff: 360hz,
    res: 0.72,
    filter_env_amount: 30,
    filter_attack: 8ms,
    filter_decay: 120ms,
    filter_sustain: 0.2,
    pitch_env_amount: 14,
    pitch_decay: 70ms,
    attack: 7ms,
    decay: 185ms,
    sustain: 0.32,
    release: 42ms,
    glide: 32ms,
    drive: 0.36,
    gain: 1,
)
    .comb(freq: 349.2hz, feedback: 0.38, mix: 0.32)
    .distortion(
        mode: #tanh,
        drive: 0.48,
        mix: 0.66,
        oversample: 1,
    )
    .lpf(3.8khz)

bubble_bass -> out
zap_bass -> out
```

- **Never Cascade `StereoImager(freq_width > 0)`**: Keep a single `StereoImager(haas_ms: 0ms, freq_width: 0.22..0.28)` on the master bus only; place a trailing `LowPass` after every nonlinear `Distortion` / `GrainDelay` stage and verify `isolated_clicks_per_minute == 0.00`.
