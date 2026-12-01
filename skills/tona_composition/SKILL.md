---
name: tona_composition
description: Compose and arrange electronic music in Tona with structured sections, harmony timelines, rhythmic patterns, parameter locks, ramps, and mix blocks.
---

# Tona Composition & Arrangement

This skill covers writing, structuring, and arranging canonical Tona compositions (`crates/tonalang/SPEC.md`).

---

## 1. File Structure & Song Settings (`SPEC.md` §§2, 4)

A Tona file follows a single canonical order enforced by `tona-fmt`: header comments, `use` imports, song settings (`bpm:`, `root:`, `scale:`, ...), values/presets/macros, tracks and `.device(...)` chains, routing statements (`kick.duck(...)`, `->`), `mix { }`, `#section` blocks, `song { }`, and `live { }`.

```tona
bpm: 128
root: C3
scale: #minor
swing: 0.15

kick = Drum(
    #kick,
    punch: 0.88,
    tone: 0.24,
    gain: 0.56,
)
snare = Drum(#snare).reverb(0.24)
hats = Drum(
    #hat_closed,
    decay: 38ms,
    brightness: 11khz,
    gain: 0.66,
)
    .chorus(0.65hz, depth: 0.48, mix: 0.42)
    .width(1.3)
bass = Saw(
    cutoff: 1.5khz,
    res: 0.26,
    decay: 200ms,
    gain: 0.48,
)
    .eq(
        peak1_freq: 340hz,
        peak1_gain: -6db,
        peak1_q: 1.1,
        peak2_freq: 1.5khz,
        peak2_gain: 3db,
        peak2_q: 1,
    )
keys = PolySynth(
    waveform: #saw,
    waveform_secondary: #pad,
    osc_mix: 0.34,
    voices: 6,
    unison: 0.9,
    detune: 0.22,
    spread: 0.72,
    cutoff: 15khz,
    gain: 0.86,
)
    .hpf(320hz)
    .eq(
        peak1_freq: 350hz,
        peak1_gain: -6db,
        peak1_q: 1,
        peak2_freq: 4.8khz,
        peak2_gain: 3.6db,
        peak2_q: 0.9,
        high_freq: 9khz,
        high_gain: 4.5db,
    )
    .chorus(mode: #ensemble, warmth: 0.35, mix: 0.38)
    .reverb(
        mode: #plate,
        decay: 1.6s,
        damping: 0.25,
        width: 1.25,
        mix: 0.24,
    )
    .width(1.22)

kick.duck(
    bass,
    keys,
    amount: 0.55,
    release: 80ms,
)

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x o x o  x o x o  x o x o  x o X o]
    bass  [C2 ~ _ C2  _ _ Eb2 _  F2 ~ _ G2  Eb2 _ _ _]
    keys  [Cm9:1bar  Abmaj7:1bar  Fm9:1bar  G7:1bar]
}

song {
    #drop
}
```

### Global Directives Reference

- `bpm: <number>`: Sets initial song tempo at bar 1 (default `120`).
- `meter: <n/d>`: Sets time signature (`4/4`, `3/4`, `7/8`, `11/16`).
- `root: <note>`: Sets key centre (default `C1`, e.g. `root: F2`, `root: C3`).
- `scale: <#tag>`: Sets global mode (`#minor` default, `#major`, `#dorian`, `#phrygian`, `#lydian`, `#mixolydian`, `#locrian`, `#harmonic_minor`, `#melodic_minor`, `#phrygian_dominant`, `#pentatonic_minor`, `#blues`, ...).
- `groove: <#tag>`: Selects a micro-timing template (`#straight`, `#vintage_swing`, `#swing62`, `#shuffle`, `#funk`, `#dilla`, `#cumbia`, `#french_touch`, `#outrun`, `#arp16`, `#laidback`).
- `swing: <0..1>`: Offbeat 16th-note delay (`swing * 2/3` of a step: `0` = straight, `0.15` = light groove, `0.35` = heavy swing; overrides the groove's own swing).
- `tuning: <hz>`, `seed: <int>`, `kit: <#tag>`, `mastering: #auto | #raw | #club | #deep_house | #dub_techno | #lofi | #boom_bap`.

---

## 2. Sections & Song Timeline (`SPEC.md` §§12–13)

Sections are declared tag-first (`#name LENGTH { ... }`), support `< #base` inheritance plus `at(...)`, `last(...)`, and `every(...)` sub-blocks, and are arranged in `song { }` (without positions, rows play back-to-back; explicit positions are 1-based bars like `17` or `17.3`):

```tona
#intro 4bars {
    hats.eighths()
    pad [Cm7:1bar  Fm7:1bar  Cm7:1bar  Fm7:1bar]
}

#build 4bars {
    pad [Cm7:2bars  G7:2bars]
    filter.cutoff 200hz -> 6.5khz over 4bars #exp
    last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.3 -> 1)
    }
}

#drop 8bars {
    kick.four()
    snare.backbeat()
    bass [C1 _ C1 _  Eb1 _ G1 _]/8
}

song {
    #intro
    #build
    #drop x2
}
```

---

## 3. Rhythmic Patterns & Fills (`SPEC.md` §§5.1–5.4)

### 1. Four-on-the-Floor (`.four()`)

```tona
kick.four()
```

### 2. Backbeat (`.backbeat()`)

```tona
snare.backbeat()
```

### 3. Offbeats & Eighths (`.offbeat()`, `.eighths()`)

```tona
hat_open.offbeat()
hats.eighths()
```

### 4. Step Drum Glyphs (`X`, `x`, `o`, `_`, `~`)

`X` (`1.0`), `x` (`0.8`), and `o` (`0.35`) set accent, normal, and ghost hits; `_` rests and `~` ties:

```tona
shaker [x o x o  x o x o  x o x o  x o x o]
```

### 5. Snare & Hi-Hat Rolls (`.roll()`)

```tona
snare.roll(16, dur: 1bar).vel(0.3 -> 1)
```

### 6. Euclidean Rhythms (`x(hits, steps[, rot])`)

```tona
// 5 hits across 16 steps:

perc [x(5, 16)]

// 7 hits across 16 steps, rotated by 2:
bell [x(7, 16, 2)]
```

---

## 4. Harmony Timeline & Melodic Sequencing (`SPEC.md` §§5, 7)

### 1. Bar-Aligned Melodic Patterns (`track [...]`)

`|` asserts a bar boundary; multi-bar patterns write one bar per line:

```tona
bass [ C2  _ Eb2 G2
     | Bb1 ~ C2  D2 ]/4
```

### 2. Grid Division Suffixes (`/8`, `/8t`, `/16`, `/32`)

```tona
lead [C4 D4 Eb4 G4  F4 Eb4 D4 C4]/8
```

### 3. Chord Progressions & `harmony` Timeline

Multi-chord progressions either use explicit `* n` when shorter than a section or live in the shared non-sounding `harmony [...]` timeline (`pad harmony`, `bass.follow(harmony, [...])`, `synth.arp(harmony, ...)`):

```tona
chords [Cm9:1bar  Abmaj7:1bar  Ebmaj9:1bar  Bb7:1bar]
```

### 4. Arpeggiator (`.arp(...)`)

Arpeggiates a chord symbol, note list, or `harmony`. Modes: `#up`, `#down`, `#updown`, `#random`, `#converge`, `#diverge`:

```tona
synth.arp(Cm9, 1/16, mode: #updown, octaves: 2)
```

### 5. Scale Degree Sequencing (`1`, `b3`, `#4`, `+2`, `-1`)

Resolves scale degrees against the active `root:` and `scale:`:

```tona
// In C minor: 1 = C, b3 = Eb, 5 = G, b7 = Bb

lead [1 b3 5 b7  1 b7 5 b3]/8
```

---

## 5. Parameter Locks & Glides (`SPEC.md` §5.2)

### Per-Step Parameter Locks (`Note(param: val)`)

Modifiers attach without spaces in order: length (`:n`), velocity (`@v`), chance (`?p` / `?fill`), repeat (`*n`), glide (`->note`), lock (`(cutoff: ...)`):

```tona
acid [C2(cutoff: 400hz, res: 0.3) _ C2(cutoff: 2.4khz, res: 0.85, drive: 0.6) Eb2(cutoff: 1.2khz)] * 4
```

### Portamento Glides (`Note->Note`)

```tona
bass [C1 _ C1->Eb1 _  F1->G1 _ Eb1->C1 _]/8
```

---

## 6. Parameter Ramps & Modulation (`SPEC.md` §11)

Ramps interpolate in each parameter's perceptual scale (per octave for `hz`/`khz`, per dB for `db`, linear for `0..1`):

```tona
#build 4bars {
    // Exponential filter sweep:
    lead_filter.cutoff 250hz -> 8.5khz over 4bars #exp

    // Linear level fade-in:
    riser.gain 0 -> 0.85 over 4bars #lin
}
```

Supported ramp and lane curves: `#smooth` (default cubic S-curve ease-in/ease-out), `#lin`, `#exp`, `#step` (plus `#log` and `#sine` on section ramps).

---

## 7. Buses, `mix { }` & Master Routing (`SPEC.md` §10)

Group tracks with `Bus(a, b, ...)`, create send returns with `Bus()`, balance levels/pans/sends in `mix { }`, or route explicit node pipelines with canonical `->`:

```tona
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db)
space = Bus().reverb(room: 0.85)

mix {
    drums   -1db
    bass    -4db
    lead    -6db    pan: 0.1  space: -12db
    space   -8db
}
```
