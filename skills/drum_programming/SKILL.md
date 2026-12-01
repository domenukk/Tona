---
name: drum_programming
description: Program drum circuits, hi-hat choke groups, clap flam bursts, groove swing, polyrhythms, and breakbeat chops in Tona using Drum.
---

# Drum Programming & Groove Engineering

This skill covers drum programming in Tona: synthesized drum circuits, transient shaping, choke groups, groove swing, Euclidean polyrhythms, and breakbeat slicing.

---

## 1. `Drum` Synthesized Circuits

Tona provides modeled drum circuits with dedicated parameter sets per voice type:

```tona
kick = Drum(
    #kick,
    pitch: 52hz,
    decay: 380ms,
    punch: 0.9,
    tone: 0.35,
)
snare = Drum(
    #snare,
    tone: 0.55,
    snap: 0.75,
    decay: 220ms,
)
hat_c = Drum(
    #hat_closed,
    tone: 0.7,
    decay: 50ms,
    choke: 1,
)
hat_o = Drum(
    #hat_open,
    tone: 0.65,
    decay: 350ms,
    choke: 1,
)
clap = Drum(
    #clap,
    spread: 0.4,
    decay: 240ms,
    tone: 0.6,
)
```

### Voice Types (`SPEC.md` §8.1)

- `#kick`: Sub-bass body with exponential pitch-dive transient.
- `#snare`: Dual-component voice (tuned shell resonator + wire rattle).
- `#hat_closed`: Metallic multi-oscillator and filtered-noise voice with fast decay.
- `#hat_open`: Sustained metallic shimmer with high-pass filtering.
- `#clap`: Multi-transient burst modeling layered handclaps.
- `#rim` / `#clave` / `#cowbell`: Crisp pitched transient accents.
- `#tom` / `#conga` / `#conga_hi` / `#conga_lo` / `#bongo` / `#bongo_hi` / `#bongo_lo` / `#perc`: Tuned percussion shells.
- `#ride` / `#crash` / `#shaker`: Long-decay cymbals and high-frequency percussion.

---

## 2. Hi-Hat Choke Groups

When an open hi-hat is sounding and a closed hi-hat triggers, physical drum kits cut the open cymbal short. Assign the same `choke:` group ID on both voices:

```tona
hat_c = Drum(#hat_closed, choke: 1)
hat_o = Drum(#hat_open, choke: 1)

#pattern 2bars {
    // Open hat on the offbeat is choked on the next 16th by the closed hat:
    hat_o [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    hat_c [x x _ x  x x _ x  x x _ x  x x _ x]
}

song {
    #pattern
}
```

---

## 3. Groove Engineering & Timing

### 1. Global Swing & Groove Templates (`swing:`, `groove:`)

`swing:` delays every second 16th note by `swing * 2/3` of a step (`SPEC.md` §4), and overrides a `groove:` template's built-in swing:

- `swing: 0`: Straight grid (Techno, Trance).
- `swing: 0.15`: Light groove push (House, UK Garage).
- `swing: 0.25`: Medium sampler swing (Boom Bap, Lo-Fi).
- `swing: 0.35`: Heavy shuffle feel (Broken Beat, Swing).
- `groove:`: `#straight #vintage_swing #swing62 #shuffle #funk #dilla #cumbia #french_touch #outrun #arp16 #laidback`.

```tona
bpm: 124
groove: #vintage_swing
swing: 0.15

kick  = Drum(#kick, punch: 0.88, gain: 0.65)
snare = Drum(#snare, snap: 0.72, gain: 0.62)
hat_c = Drum(#hat_closed, decay: 40ms, gain: 0.55)

#groove 4bars {
    kick.four()
    snare.backbeat()
    hat_c [x o x o  x o x o  x o x o  x o x o]
}

song {
    #groove
}
```

### 2. Euclidean Polyrhythms (`x(hits, steps[, rot])`)

Generates maximally even rhythms inside step patterns (`SPEC.md` §5.2):

```tona
// Tresillo: 3 hits across 8 steps

shaker [x(3, 8)  x(3, 8)]

// Afro-Cuban Cinquillo: 5 hits across 16 steps
rim    [x(5, 16)]

// 7-hit cycle across 16 steps
perc   [x(7, 16)]
```

---

## 4. Breakbeat Chopping with `Sample("...").slice(N)`

Slice and re-sequence acoustic breakbeats (`SPEC.md` §14.1):

```tona
// Load a drum break and slice into 16 equal chops with monophonic choke:

breakbeat = Sample("drum_break_120bpm.wav").slice(16, choke: true).tape(0.25)

#chop 4bars {
    breakbeat [0 _ 2 _  4 _ 2 3  0 _ 2 _  4 _ 6.rev 7]
}

song {
    #chop
}
```

---

## 5. Drum Mixing & Acoustic Safety Rules

1. **Interlock High-Frequency Percussion**:
   Do not trigger closed hats, open hats, shakers, and claps on the exact same 16th-note step. Superimposing multiple noise bursts spikes sample-to-sample derivatives (`> 0.55` in `analyze_audio.py`), causing harshness. Interlock subdivisions across the grid.
2. **Dedicated Percussion Bus Filtering**:
   Group cymbal, hat, and shaker voices into a shared `Bus(hat_c, hat_o, shaker).lpf(11khz)` so high-end air stays intact without ultrasonic transients.
3. **Kick & Sub Separation**:
   Carve the kick transient out of the sub-bass using dynamic spectral unmasking (`SpectralDemask(amount: 0.65)`) or `kick.duck(bass, amount: 0.7, release: 85ms)`.
