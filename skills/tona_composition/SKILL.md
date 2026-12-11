---
name: tona_composition
description: Compose and arrange structured music in Tona using sections, song { } timelines, harmony and Roman-numeral progressions, rhythmic patterns, parameter locks, glides, and automation ramps. Use when structuring songs, chord progressions, melodies, fills, and section transitions, deciding whether to name or inline a pattern, writing velocity lanes, or making repeated sections differ. Don't use for CLI flags/embedding (use tona), synth patch design (use sound_design), or mastering/LUFS tuning (use audio_mastering).
---

# Tona Composition & Arrangement

This skill covers writing, structuring, and arranging canonical Tona compositions (`crates/tonalang/SPEC.md`).

---

## 1. File Structure & Song Settings (`SPEC.md` §§2, 4)

Save new user-requested songs to the path specified by the user, the current working directory, or a local output/scratch folder — do **not** write into `examples/` unless explicitly asked to add a curated repository example.

A Tona file follows a single canonical order enforced by `tona-fmt`: header comments, `use` imports, song settings (`bpm:`, `root:`, `scale:`, ...), values/presets/macros, tracks and `.device(...)` chains, routing statements (`kick.duck(...)`, `->`), `mix { }`, `#section` blocks, `song { }`, and `live { }`.

```tona
// Neo-soul / midnight synth-jazz groove (94 BPM, Eb major)

use "stdlib/drums/kits.tona"
use "stdlib/fx/tone_shapers.tona"
use "stdlib/instruments/bass.tona"
use "stdlib/instruments/keys.tona"

bpm: 94
root: Eb2
scale: #major
swing: 0.24
kit: #studio_kit

// Custom FM glass-bell lead with expressive ADSR (short pluck attack, gentle release)
bell = Fm(
    algo: 1,
    op1_ratio: 1,
    op2_ratio: 2,
    op3_ratio: 3,
    op4_ratio: 5,
    index: 1.35,
    feedback: 0.06,
    attack: 10ms,
    decay: 480ms,
    sustain: 0.42,
    release: 320ms,
    gain: 1,
)
    .hpf(300hz)
    .delay(time: 3/16, feedback: 0.28, mix: 0.22)
    .reverb(#plate, decay: 1.5s, mix: 0.2)
bass = WarmPulseBass(cutoff: 1.1khz, gain: 0.54)
    .analog_bass_strip()
    .mono_maker(120hz)
keys = TinePiano(cutoff: 4.2khz, attack: 10ms, gain: 0.72)
    .hpf(240hz)
    .chorus(#ensemble, warmth: 0.42, mix: 0.34)
    .width(1.22)
pad = PolySynth(
    voices: 8,
    waveform: #pad,
    unison: 0.55,
    detune: 0.06,
    spread: 0.52,
    filter_type: #svf,
    cutoff: 14khz,
    attack: 320ms,
    decay: 900ms,
    sustain: 0.72,
    release: 750ms,
    gain: 0.52,
)
    .hpf(280hz)
    .eq(high_freq: 10khz, high: 4.5db)
    .chorus(#dimension, mix: 0.22)
    .reverb(#hall, decay: 2s, mix: 0.26)
    .width(1.08)
drums = Bus(kick, snare, rim, hat_c, hat_o)
    .drum_bus_glue()
    .eq(high_freq: 12khz, high: 3.5db)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.2db)

kick.duck(bass, keys, pad, amount: 0.34, release: 95ms)

mix {
    drums   -1.5db
    bass    -1db
    keys    -1.5db  pan: -0.34
    pad     -4.5db  pan: 0.34
    bell    4.5db   pan: 0.2
}

#verse 4bars {
    harmony [Fm9:1bar Bb9:1bar Ebmaj9:1bar C7:1bar]
    kick    [X _ _ _  _ _ x _  _ _ X _  _ _ _ _]
    rim     [_ _ _ _  o _ _ o  _ _ _ _  o _ _ _]
    hat_c   [x o x o  x o x o  x o x o  x o x o]
    bass.follow(harmony, [1@0.9 ~ _ _  5@0.78 _ 7@0.72 _  1@0.86 ~ _ 3@0.74  5@0.8 _ _ _])
    keys    harmony
    pad     harmony
    bell    [ C5:2@0.88 _ Ab4:2@0.76 G4:2@0.72   F4:2@0.7   _ _ _  _ _ _ _
            | D5:2@0.88 _ C5:2@0.76  Bb4:2@0.74  F4:2@0.68  _ _ _  _ _ _ _
            | G5:2@0.9  _ F5:2@0.78  D5:2@0.74   Bb4:2@0.72 _ _ _  _ _ _ _
            | E5:2@0.86 _ C5:2@0.76  Bb4:2@0.72  G4:2@0.7   _ _ _  _ _ _ _ ]
}

#chorus 4bars {
    harmony [Abmaj9:1bar G7:1bar Cm9:1bar Bb9:1bar]
    kick    [X _ _ o  _ _ x _  X _ _ _  _ _ x _]
    snare   [_ _ _ _  X _ _ o  _ _ _ _  X _ _ _]
    hat_c   [x o x o  x o X o  x o x o  x o X o]
    hat_o   [_ _ _ _  _ _ x _  _ _ _ _  _ _ x _]
    bass.follow(harmony, [1@0.92 ~ _ 5@0.8  1@0.86 _ 3@0.76 _  1@0.9 ~ _ 7@0.74  5@0.82 _ 3@0.74 _])
    keys    harmony
    pad     harmony
    bell    [ Eb5:2@0.92 C5:2@0.8  G4:2@0.74 Bb4:2@0.8   C5:4@0.86  _ _ _  _
            | D5:2@0.9   B4:2@0.78 G4:2@0.74 F5:2@0.84   D5:4@0.82  _ _ _  _
            | Eb5:2@0.94 D5:2@0.82 C5:2@0.8  G4:2@0.74   Bb4:4@0.84 _ _ _  _
            | F5:2@0.9   D5:2@0.8  C5:2@0.78 Bb4:2@0.76  Ab4:4@0.8  _ _ _  _ ]
}

#outro 2bars {
    harmony [Fm9:1bar Ebmaj9:1bar]
    hat_c   [_ _ o _  _ _ o _  _ _ o _  _ _ _ _]
    keys    harmony
    pad     harmony
    bell    [ C5:4@0.72 G4:4@0.62 _ _  _ _ _ _  _ _
            | G5:4@0.76 D5:4@0.66 _ _  _ _ _ _  _ _ ]
}

song {
    #verse
    #chorus
    #outro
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
    pad [Cm7:1bar Fm7:1bar Cm7:1bar Fm7:1bar]
}

#build 4bars {
    pad [Cm7:2bars G7:2bars]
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
chords [Cm9:1bar Abmaj7:1bar Ebmaj9:1bar Bb7:1bar]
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
acid [ C2(cutoff: 400hz, res: 0.3) _ C2(cutoff: 2.4khz, res: 0.85, drive: 0.6)
       Eb2(cutoff: 1.2khz) ] * 4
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

---

## 8. Readable Patterns and Repeats That Change (`SPEC.md` §§6, 12)

### Name a Pattern Only When It Is Reused

A section is where notes are heard, so a pattern used once reads best written inline in its section. Name a pattern when two sections or two tracks share it, and use `fn` when one figure repeats over different chords. In a 170-second song written with every part named, 48 of 65 named patterns were used once, and following any single part meant jumping between four places in the file.

Keep dynamics beside the notes instead of on every note:

- `riff.vel([1 0.5 0.7 0.5])` is a velocity lane: one value per step, repeated to the pattern length.
- `riff.accent(every: 4, boost: 1.25)` and `riff.vel(0.3 -> 1)` cover regular accents and crescendos.
- Write `@v` only on the notes that break the lane. A pattern without `.vel(...)` plays at 0.85.

```tona
riff = [E2 _ _ E2  _ G2 _ A2  _ _ B2 _  D3 _ E3 _]

fn push(c) {
    [c@0.8 ~ _ c@0.5  _ _ c@0.7 _  _ c@0.6 _ _  c@0.75 ~ _ _]
}

bass = Saw(voices: 1, cutoff: 600hz)
keys = Pulse(voices: 6, cutoff: 1.4khz)

#verse 2bars {
    bass riff.vel([1 0.5 0.7 0.5]) * 2
    keys push(<E3 G3 B3 D4>) + push(<A3 C4 E4 G4>)
}

song {
    #verse
}
```

Transforms reject arguments they do not read (`riff.vel(amount: 0.8)`, `riff.fast(2, 4)`, `riff.vel()`), so a typo is a compile error rather than a silent no-op.

### Give Each Repeat a Reason

A section that returns unchanged is the most common cause of a flat arrangement. Pick the devices that suit the song; none is mandatory:

| Device                   | Written as                                                                       |
| :----------------------- | :------------------------------------------------------------------------------- |
| Vary a returning section | `#verse_b < #verse_a { ... }` overrides only what changes                        |
| Drop a part out          | Leave the track out of the section, or rest it with `_:2beats` before a downbeat |
| Fill into the next part  | `last(1bar) { snare.roll(16, dur: 1bar).vel(0.3 -> 0.9) }`                       |
| Call and response        | Two tracks that play in alternate bars                                           |
| Re-voice                 | `riff + 1octave`, another inversion, or another instrument on the same notes     |
| Change every nth pass    | `riff.every(4, riff.fast(2))`                                                    |

```tona
riff = [E2 _ _ E2  _ G2 _ A2  _ _ B2 _  D3 _ E3 _]

kick  = Drum(#kick)
snare = Drum(#snare)
bass  = Saw(voices: 1, cutoff: 600hz)
lead  = Pulse(voices: 1, cutoff: 2khz)

#verse_a 4bars {
    kick [X _ _ _  _ _ X _  _ _ X _  _ _ _ _] * 4
    bass riff * 4
    lead [ E4 ~ G4 _  _ _ _ _  _  _ _  _  _  _ _  _
         | _  _ _  _  _ _ _ _  B4 ~ A4 _  G4 ~ E4 _ ] * 2
}

#verse_b < #verse_a {
    bass (riff * 3) + [E2 _ _ E2  _ G2 _ A2  _:2beats]
    lead [ E5 ~ G5 _  _ _ _ _  _  _ _  _  _  _ _  _
         | _  _ _  _  _ _ _ _  B5 ~ A5 _  G5 ~ E5 _ ] * 2
    last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.3 -> 0.9)
    }
}

song {
    #verse_a
    #verse_b
}
```
