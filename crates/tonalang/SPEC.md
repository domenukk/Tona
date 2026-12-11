# Tona Language Specification

Tona (`.tona`) is a text format for songs. One file (or a folder of files) holds the sounds, the patterns, the song structure, the mix and the visuals. You can write it by hand, or build it in the studio UI, which saves every gesture as a small, readable edit to the same text. The same Rust engine plays it everywhere: desktop, browser (WebAssembly) and offline render. What you hear live is what you get in a render. Part I is a short tour, Part II the reference, Part III complete example songs.

# Part I — A short tour

### A first song

```tona
// First song: two sections that play in order.
// expect: 12 bars
// expect: 16 events
// expect: audible

bpm: 120
root: A1
scale: #minor

kick  = Drum(#kick)
snare = Drum(#snare).reverb(0.2)
hats  = Drum(#hat_closed, decay: 60ms)
bass  = Saw(cutoff: 400hz, decay: 200ms)
keys  = Saw(voices: 6, attack: 20ms, release: 600ms).chorus(0.5hz).reverb(0.4)

#intro 4bars {
    keys [Am9:2bars  Fmaj7:2bars]
    hats [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
}

#groove 8bars {
    kick  [X _ _ _  _ _ x _  X _ _ _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x _ x _  x _ x _  x _ x _  x _ x o]
    bass  [A1 ~ _ A1  _ _ C2 _  E1 ~ _ G1  A1 _ _ _]
    keys  [Am9:2bars  Fmaj7:2bars] * 2
    keys.cutoff 800hz -> 3khz over 8bars
}
```

Read it top to bottom:

1. **Settings.** `bpm`, `root` and `scale` set tempo and key.
2. **Tracks.** Each line `name = Instrument(...)` makes a track. Effects are added with `.effect(...)` after the instrument: `.reverb(0.2)` puts a reverb on the snare.
3. **Patterns.** `name [ ... ]` says what a track plays. Each step is one 16th note. `X x o` are loud, normal and soft drum hits, `_` is a rest and `~` holds the previous note. Notes (`A1`), chords (`Am9`) and scale degrees (`1 b3 5`) work the same way. `:2bars` makes a step last two bars. Groups of four steps (one beat) are separated by two spaces so the beats line up visually.
4. **Sections.** `#intro 4bars { ... }` is a part of the song. Patterns inside it loop for the section's length. Without an arrangement, sections play in file order.
5. **Changes over time.** `keys.cutoff 800hz -> 3khz over 8bars` smoothly opens the filter across the section in octaves.

### Song timeline, mixing, live playing

When you want more control than "sections in order", add a `song` block. It is a table: each row places a section (or one track's part of it) on the song timeline, by 1-based bar and beat number (`17` = bar 17, `17.3` = bar 17 beat 3) as shown on the ruler.

```tona
mix {
    kick    -2db
    bass    -4db    pan: -0.1
    keys    -8db    space: -12db
}

#intro 4bars { }
#groove 8bars { }

song {
    #intro
    #groove x2
    25 #groove  // starts at bar 25
    marker 17 "Second half"
    bass  17  #groove  from: 2beats
    keys  21  _  // keys rest from bar 21 to the end of that section
    keys.cutoff  17: 800hz  25: 3khz
}
```

`mix` is the mixer as a table: one row per channel with fader, pan, sends, mute and colour (`solo` is live audition state, never saved into the file). The `live` block and the live console let you launch sections, jump around the song and loop parts while it plays (§16). Things you do live do not change the file unless you record them.

Next: patterns §5, sounds §8–9, automation §11, structure §12–13, audio §14, video §15, live playing §16, what the studio writes §19, live error resilience §20.

# Part II — Reference

## 1. Status and conventions

- Every construct in this specification is implemented and verified by `grammar_spec_conformance_test`. Every code block fenced `tona` compiles with zero diagnostics.
- Every concept has a single canonical spelling. There is one way to play a pattern (`track [steps]`), one way to add a device (`.device(...)`), one canonical operator for signal and modulation routing (`->`, with `>` also accepted on named-node routing statements while inline device-chain `>` pipes are removed per Appendix B), one way to state a chord progression (`harmony`), and one way to give a lyric-sung vocal its words (a lyric line under the pattern; see §14.4 for `Voice(phrase: ...)` speech-phrase mode). Removed spellings are listed in Appendix B; the parser rejects them with a diagnostic that names the replacement, and `tona-fmt --fix` rewrites common legacy spellings.
- The language fails loudly. A construct whose meaning depends on something the compiler cannot see (a pattern that silently loops four chords under a pad holding one, a lyric with more syllables than notes) is a diagnostic, never a guess.
- Code examples use the canonical form produced by the formatter (§18).

## 2. Files and their layout

A project is a folder with `main.tona` and optional lane files under `tracks/` (`tracks/<track>.tona`, one timeline lane per file; see §17), plus assets under `audio/`, `video/`, and `patches/` (`patches/<track>.tonarack.json` sidecar patch specs). Single-file projects (`main.tona` alone) and multi-file lane workspaces share the same per-file block order (the formatter enforces it):

| Order | Block                                                | Example                               |
| ----- | ---------------------------------------------------- | ------------------------------------- |
| 1     | Header comment                                       | `// Night Drive — synthwave, 100 BPM` |
| 2     | Imports                                              | `use "tracks/bass.tona"`              |
| 3     | Song settings                                        | `bpm: 100`                            |
| 4     | Values, patterns, functions, presets, macros         | `riff = [C3 _ Eb3 G3]`                |
| 5     | Tracks: instruments, audio, video, buses, modulators | `bass = Saw(cutoff: 320hz)`           |
| 6     | Routing statements                                   | `kick.duck(bass, amount: 0.8)`        |
| 7     | `mix { }`                                            | `mix { kick -2db }`                   |
| 8     | Sections, in song order                              | `#intro 8bars { ... }`                |
| 9     | `song { }`                                           | `song { #intro }`                     |
| 10    | `live { }`                                           | `live { #intro then #verse }`         |

Groups are separated by one blank line. One statement per line. In a lane workspace, `main.tona` holds settings, `use "tracks/<track>.tona"` lines (in lane order), shared buses/returns, section headers with lengths (`#intro 4bars { }`), and global `song { }` structure; each `tracks/<track>.tona` holds that lane's declaration and device chain, its `mix { }` row, its length-less `#section { }` parts, and its `song { }` track rows and automation lanes (§13, §17).

## 3. Lexical elements

**Comments.** `// text` to end of line. `/// text` directly above a definition is its documentation (shown in the preset browser and completions).
**Names.** Tracks, values and functions use `lower_snake_case` (`kick`, `pad_2`). Instrument and preset constructors use `PascalCase` (`Drum`, `ElectricPiano`). A word spelled like a note or chord (`C3`, `F#2`, `Am7`) is a note or chord, never a name. Section and arrangement keywords (`verse`, `drop`, `build`, `last`, `fast`, `slow`, `speed`, `song`, `live`, ...) cannot be binding names either.
**Numbers and units.** Physical values always carry a unit. A bare number is only allowed for counts, ratios and normalized `0..1` amounts.

| Kind         | Units                         | Examples                                   |
| ------------ | ----------------------------- | ------------------------------------------ |
| Frequency    | `hz` `khz`                    | `440hz`, `2.4khz`                          |
| Time         | `ms` `s`                      | `250ms`, `1.5s`                            |
| Musical time | `beat(s)` `bar(s)`, fractions | `1bar`, `2beats`, `1/16`, `1/8t` (triplet) |
| Gain         | `db`                          | `-6db`, `+3db`                             |
| Interval     | `semitones` `cents` `octaves` | `+7semitones`, `-1octave`                  |

Use the singular unit for exactly 1 (`1bar`, `1octave`). A `db` value given to a linear gain parameter is converted (`gain: -6db` halves the level). Unit arithmetic works (`1bar + 2beats`, `100ms * 1.5`).

**Song positions.** Inside `song` and live commands, a position follows music theory and the DAW timeline ruler (1-based bars and 1-based beats): `17` is bar 17 beat 1, `17.3` is bar 17 beat 3, and `17 + 2beats` is equivalent to `17.3` in 4/4. Inside sections, times are relative durations from the section start (`at(4bars)`).
**Notes and chords.** `C3`, `F#2`, `Eb4` are notes. `Fm9`, `Cmaj7/E`, `G7alt` are chord symbols. `<C3 Eb3 G3>` is a cluster of notes played together. Scale degrees `1`..`7` with `b`/`#` (`b3`, `#4`) and roman numerals (`i`, `iv7`, `V`, `bVI`) follow `root` and `scale`.
**Symbols.** `#name` selects an option (`#saw`, `#dorian`) or names a section (`#drop`). **Strings** (`"double quoted"`) are only for file paths and labels.

## 4. Song settings

```tona
bpm: 128
meter: 4/4
root: F#1
scale: #phrygian
groove: #vintage_swing
swing: 0.15
seed: 42
kit: #techno
mastering: #raw
```

- `bpm:` sets the initial song tempo at bar 1 (default `120`); `meter:` sets the time signature (`4/4`, `3/4`, `7/8`, `11/16`); `root:` sets the key centre (default `C1`); `scale:` sets the mode/scale (default `#minor`); `tuning:` sets concert pitch for `A4` (default `440hz`, e.g. `432hz`).
- `seed:` sets the deterministic random-number generator seed for `choose`, `?p`, `.drunk()`, `.mutate()` and `rand(...)` so generative patterns reproduce identically across renders.
- `kit:` loads preset drum and genre tracks (`kick snare clap hats hats_o perc ...`): stdlib genre kits (`#techno #house #trap #dnb #lofi #synthwave #ambient #cyber_electro #jazz #orchestral #rock #pop`) and built-in drum kits (`#default #acoustic #boom_bap #punchy_dance #sub_boom`, adding `hat_c hat_o ride crash tom_lo tom_hi`). `mastering:` selects `#auto` (default), `#raw` (bypass master EQ/compression/auto-gain), a master character (`#warm`, `#dynamic`, `#transparent`), or a delivery target that becomes the song's **analysis gate profile** (`tona-render --analyze`, `--compare-reference`, `tona-measure`): the 9 canonical targets (`#club #streaming #mobile #ambient #deep_house #dub_techno #lofi #boom_bap #auto`) or any genre alias from `DeliveryTarget::GENRE_SYNONYMS` (for example `#techno #synthwave #dnb -> club`, `#house -> deep_house`, `#dub -> dub_techno`, `#vaporwave #chiptune #chillhop #tape -> lofi`, `#hip_hop -> boom_bap`, `#cinematic #soundscape #drone -> ambient`, `#pop #citypop #jazz #rock -> streaming`). A delivery target also implies a matching `MasterBus` character preset **only when the song does not declare an explicit `master = MasterBus(preset: ...)`**; an explicit master preset always wins. `tona-render --target <TARGET>` overrides the script's profile for one analysis run without editing the file.
- Scales: `#major #minor #dorian #phrygian #lydian #mixolydian #locrian #harmonic_minor #melodic_minor #phrygian_dominant #hungarian_minor #pentatonic_major #pentatonic_minor #blues #whole_tone #chromatic #arabic #japanese_inzen #hirajoshi #slendro #pelog`. Grooves: `#straight #vintage_swing #swing62 #shuffle #funk #dilla #cumbia #french_touch #outrun #arp16 #laidback`. `swing` sets the swing amount (overriding the groove's own swing) and delays every second 16th by `swing * 2/3` of a step. Settings are written once at the top with a colon; tempo and meter changes over time are section settings (§12) or arrangement lanes (§13).

## 5. Patterns

A pattern is a list of steps in square brackets. `track [steps]` sets what a track plays. Square brackets are only ever used for patterns (and pattern groups inside them).

```tona
// expect: 20 events

kick  [X _ _ _  _ _ x _  X _ _ _  _ _ o _]
bass  [F#1 ~ _ _  F#1 G1 _ _  F#1 ~ _ _  A1 ~ G1 _]
bass  [1 ~ _ 1  b3 ~ 4 _  5 ~ _ b7  1 ~ ~ _]
pad   [Fm9:2bars  Dbmaj7/F:2bars]
pad   [i:2bars  iv:2bars  v:2bars  i:2bars]
brk   [0 1 2 3  0 1 6.rev 7]
```

### 5.1 Steps

| Step              | Meaning                                                                                                                                              |
| ----------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `X` `x` `o`       | Drum hit at velocity 1.0, 0.8, 0.35                                                                                                                  |
| `_`               | Rest / empty step (`_` is the only rest glyph so `.` never collides with decimals, method calls, units, or `bar.beat` positions)                     |
| `~`               | Tie: the previous note or chord keeps sounding for one more step (`~` is the tie glyph so `-` is reserved for negative numbers and `-1` scale walks) |
| `C3`              | Note                                                                                                                                                 |
| `Fm9`, `Cmaj7/E`  | Chord symbol (slash = bass note)                                                                                                                     |
| `<C3 Eb3 G3>`     | Cluster; each note may carry its own modifiers                                                                                                       |
| `1` `b3` `#4`     | Scale degree                                                                                                                                         |
| `i` `iv7` `V`     | Roman numeral chord                                                                                                                                  |
| `0`..`N`          | Sample slice (on a sliced sampler)                                                                                                                   |
| `[a b c]`         | Group: the steps share one step's time                                                                                                               |
| `[a b, c d e]`    | Polyrhythm: comma-separated groups share the same time                                                                                               |
| `+2` `-1`         | Walk: scale steps up/down from the previous note                                                                                                     |
| `choose(Eb3, G3)` | Picks one option each time the step plays                                                                                                            |

On a drum track only hit glyphs are valid; on a melodic track only notes, chords and degrees; on a sliced sampler only slice numbers. The compiler reports anything else.

### 5.2 Step modifiers

Modifiers attach to a step without spaces, in this order: length, velocity, chance, repeat, glide, lock.

| Modifier      | Meaning                                    | Example                                                     |
| ------------- | ------------------------------------------ | ----------------------------------------------------------- |
| `:n` / `:dur` | Length in steps or as a duration           | `C3:4`, `Fm9:2bars`, `_:12`, `~:7`, `_:1bar`                |
| `@v`          | Velocity `0..1`                            | `C3@0.6`, `x@0.5`                                           |
| `?` / `?p`    | Plays with 50% / `p` chance                | `x?`, `Eb3?0.3`                                             |
| `?cond`       | Plays only when condition holds            | `x?fill`, `x?1st`, `x?not_1st`, `x?odd`, `x?even`, `x?2of4` |
| `*n`          | Ratchet: n hits inside the step            | `x*4`                                                       |
| `->note`      | Glide into the next note without retrigger | `F#2->A2`                                                   |
| `(k, n[, r])` | Euclidean: k hits over n steps, rotated r  | `x(3, 8)`, `C3(5, 16, 2)`                                   |
| `(param: v)`  | Parameter lock for this step only          | `C2(cutoff: 2.4khz, res: 0.85)`                             |
| `^n`          | Chord inversion                            | `Dm9^1`                                                     |
| `.rev`        | Play this slice reversed                   | `6.rev`                                                     |

- A group's length sets how its steps divide time: `[D3 E3 F3]:4` puts three notes in one beat (triplet eighths); `[C3 D3 E3 F3 G3]:16` spreads five notes over one bar. `[x x _ x] * 4` repeats a pattern four times; `F4:3` holds a note for three steps. Drum glyph runs without spaces (`[x__x__x_]`) are accepted; the formatter writes them spaced.
- Lockable parameters: `cutoff res drive attack decay sustain release env_mod pan gain pitch timbre pressure bend reverse`. A lock lasts one step, then the track's own value returns; in clusters each note may carry its own locks and glides (MPE). A note plays at the pattern's `.vel(...)` scaling x its step velocity (`@v` or a drum glyph). Velocities run `0..1`; anything above `1.0` is clamped to full scale, so the compiler warns when a call would clamp notes and flatten their accents.

### 5.3 Length, bar lines and looping

Each step is a 16th note unless it has a length or the pattern carries a grid division suffix (`[C3 E3 G3 B3]/8` for 8th notes, `[C3 E3 G3]/8t` for triplet 8ths, `[x x x x]/32` for 32nds). A pattern's length is the sum of its step lengths. Use `[...]/8` or `.slow(2)` for an 8th-note grid and `[...]/32` or `.fast(2)` for 32nds.

**Bar lines.** `|` inside a pattern asserts a bar boundary. The compiler reports `BarLineMisplaced` when the steps before a `|` do not add up to whole bars. In canonical form a pattern longer than one bar is written one bar per line, so a pattern that fits on one line is one bar long and a line is never more than one bar:

```tona
bpm: 124
root: F3
scale: #minor

bass = Saw(cutoff: 320hz, decay: 200ms)
pad  = Saw(voices: 6, attack: 40ms, release: 400ms)

#verse 4bars {
    bass [ F1  ~ _ F1   _ _ C2  _  F1  ~ _ F1   _ _ Eb2 _
         | Db1 ~ _ Db1  _ _ Ab1 _  Db1 ~ _ Db1  _ _ F1  _
         | Ab1 ~ _ Ab1  _ _ Eb2 _  Ab1 ~ _ Ab1  _ _ C2  _
         | Eb1 ~ _ Eb1  _ _ Bb1 _  Eb1 ~ _ Eb1  _ _ G1  _ ]
    pad  [Fm:1bar  Db:1bar  Ab:1bar  Eb:1bar]
}
```

**Looping.** A pattern loops at its own length to fill its section or clip: a 1-bar hi-hat pattern repeats every bar of a 16-bar section; a 3-beat pattern drifts against a 4/4 bar. Top-level patterns outside sections loop across the song as a continuous bed. Looping is for rhythm, not for harmony: a pattern shorter than its section that contains two or more chord roots (chord symbols, roman numerals or clusters) is the diagnostic `ProgressionLoopsInSection` unless the repeat is written out (`[Fm:1beat Db:1beat Ab:1beat Eb:1beat] * 4`). Chord progressions belong in `harmony` (§7), which makes the question moot: parts that read `harmony` cannot disagree with it.

### 5.4 Ornaments and fills

```tona
lead.arp(Cm9, 1/16, mode: #updown, octaves: 2)
keys.strum([F#3 A3 C#4], spread: 18ms)
snare.roll(16, dur: 1bar).vel(0.3 -> 1)
```

| Call                                                                              | Meaning                                                                                                                      |
| --------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `lead.arp(Cm9, 1/16, mode: #updown, octaves: 2)`                                  | Arpeggio (`#up #down #updown #random #converge #diverge`)                                                                    |
| `keys.strum([F#3 A3 C#4], spread: 18ms)`                                          | Strummed chord (`harmony` supported; optional `octaves: 1..3`, `direction: #up #down #updown`, `voicing:`, `bass:`, `slop:`) |
| `keys.harp(harmony, spread: 24ms, octaves: 3, direction: #updown)`                | Multi-octave harp sweep across chord tones with arched velocity contour                                                      |
| `keys.comp(harmony, #bossa, voicing: 0.25, slop: 16ms, bass: true)`               | Idiomatic chord comping (`#pad #quarter #offbeat #bossa #broken #syncopated #waltz`)                                         |
| `keys.voicing 0.2 -> 0.8 over 8bars` / `keys.slop(18ms)`                          | Continuous note-by-note voicing glide (`-1..1`) & unordered finger-drop attack slop                                          |
| `lead.grace(F4, F#4, dur: 1/32)` / `lead.trill(F#4, G#4, rate: 1/32, dur: 1beat)` | Grace note / trill                                                                                                           |
| `snare.roll(16, dur: 1bar).vel(0.3 -> 1)`                                         | Roll with a crescendo                                                                                                        |
| `snare.stutter(1/16, dur: 2beats)` / `kick.tape_stop(dur: 1beat)`                 | Live-style effects                                                                                                           |
| `kick.four()` `snare.backbeat()` `hats.eighths()` `hats.offbeat()`                | Library patterns                                                                                                             |

## 6. Pattern values and transforms

Patterns are values. Name them to reuse them; every transform returns a new pattern. A track plays a pattern value the same way it plays a literal: `track pattern` or `track (expression)`.

```tona
riff = [C3 _ Eb3 G3]

lead = Saw()

lead (riff + 1octave).reverse().every(4, riff.fast(2))
```

| Transform                                                                  | Meaning                                              |
| -------------------------------------------------------------------------- | ---------------------------------------------------- |
| `p + interval`                                                             | Transpose (`+ 7semitones`, `- 1octave`)              |
| `p + q`                                                                    | Play p then q                                        |
| `p \| q`                                                                   | Play p and q together                                |
| `p * n`                                                                    | Repeat n times                                       |
| `p[a..b]`                                                                  | Steps a to b-1                                       |
| `.fast(n)` `.slow(n)`                                                      | Speed up / slow down                                 |
| `.reverse()` `.rotate(n)` `.palindrome()` `.invert()`                      | Reorder / mirror                                     |
| `.every(n, q)`                                                             | Replace every n-th pass with q (or a transform of p) |
| `.mask([1 0 1 1])` `.filter(n => n >= C3)`                                 | Drop steps                                           |
| `.interleave(q)`                                                           | Alternate steps of p and q                           |
| `.quantize(#scale)` `.voice_lead()`                                        | Fit to scale / minimise chord movement               |
| `.vel(0.8)` `.vel(0.3 -> 1)` `.vel([1 0.5 0.7 0.5])`                       | Scale velocities / ramp them / one value per step    |
| `.dynamics(0.5, 0.9)` `.accent(every: 4, boost: 1.25)`                     | Compress velocity range / accent every n-th hit      |
| `.gate(0.4)` `.gate([0.9 0.4])`                                            | Note length as a fraction of the step                |
| `.swing(0.2)` `.nudge(+15ms)` `.humanize(timing: 4ms, vel: 0.08)`          | Timing feel                                          |
| `.drunk(step: 2)` `.mutate(prob: 0.35)` `.map_velocity((i, v) => v * 0.9)` | Generative changes                                   |

Lambdas: `x => body` or `(x, i) => body`. Functions: `fn wide(t) { t.chorus(0.5hz) }`. A list given to `.vel` or `.gate` is a lane: one value per step, repeated to the length of the pattern. It keeps dynamics out of the note text, so `riff.vel([1 0.5 0.7 0.5])` accents every beat of `riff` without an `@v` on each note. A transform reads only the arguments shown in this table. An unknown named argument (`riff.vel(amount: 0.8)`), a surplus positional argument (`riff.fast(2, 4)`), a call without the value it needs (`riff.vel()`) and a lower bound above its upper bound (`riff[6..2]`) are errors (`UnreadTransformArgument`, §20).

## 7. Harmony

`harmony` is the chord progression of the song: one timeline that every pitched part reads. It is not a track, it never sounds, and it is the only place a chord progression is written down.

```tona
bpm: 124
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]  // Fm  Db  Ab  Eb

bass  = Saw(cutoff: 320hz, decay: 200ms)
pad   = Saw(voices: 6, attack: 40ms, release: 400ms)
arp   = Pulse(decay: 160ms).delay(time: 3/16, mix: 0.2)
choir = Voice(voice: #choir, vowel: #ooh).pitch_lock(#chord, spread: 0.6)

#verse 4bars {
    pad   harmony
    choir harmony
    bass.follow(harmony, [1 ~ _ 1  _ _ 5 _  1 ~ _ 1  _ _ b7 _])
    arp.arp(harmony, 1/16, mode: #up, octaves: 2)
}

#bridge 4bars {
    harmony [iv:2bars  V7:2bars]  // this section only
    pad   harmony
    bass.follow(harmony, [1 ~ ~ ~  _ _ 1 _  5 ~ ~ ~  _ _ 1 _])
}
```

- **One timeline.** A top-level `harmony [...]` covers the whole song; a `harmony [...]` inside a section replaces it for that section (and for sections that inherit from it with `<`). Its length must equal the song or section length, or divide it with the repeat written out (`[i:1bar bVI:1bar] * 2`). Steps are chord symbols, roman numerals (resolved against `root` and `scale`) or clusters.
- **Reading it.** `track harmony` plays the chords as written. `track.follow(harmony, [steps])` plays chord-relative degrees: `1` is the current chord's root, `3 5 7` its chord tones, `b7 9 11 13` extensions, `+1` / `-1` the next chord tone up or down; a bare `_` and `~` rest and tie as usual. `track.arp(harmony, 1/16, mode:, octaves:)` arpeggiates the current chord. `.pitch_lock(#chord)` harmonizes a voice into the current chord and `.pitch_lock(#scale)` corrects toward its chord tones. `--listen` grades every pitched part against `harmony`.
- **Disagreement is a diagnostic.** `HarmonicRhythmMismatch` is reported when two pitched parts in one section change chord root on different grids (a bass line cycling four roots inside every bar under a pad holding one chord per bar). `HarmonyIsNotATrack` is reported for anything that treats `harmony` as an instrument (`harmony = Saw()`, `mix { harmony -3db }`). Parts that read `harmony` cannot trigger either.

## 8. Tracks and instruments

```tona
kick  = Drum(#kick, punch: 0.85, decay: 220ms)
bass  = Saw(cutoff: 320hz, decay: 220ms)
reese = Layer(Saw(detune: 16cents), Sine()).tape(0.25)
kick2 = kick { decay: 80ms }
```

- A track is a named binding: `name = Constructor(args)` followed by its device chain (§9). The name is the track name everywhere: in patterns, the mixer, the arrangement and the UI. Renaming a track renames every reference (§19).
- Arguments: at most one positional argument, then named ones (`cutoff: 320hz`); §8.2. Leave out arguments that equal the default.
- Settings are changed in the declaration. To change a value for one section, set it in that section (§11).
- **Drum kits.** `kit: #name` (§4) loads a kit: a set of drum tracks with standard names (`kick snare clap hat_c hat_o ...`). A kit is a table with one voice per line, `name #voice (args)`; `#voice` may be left out when the name is a standard voice. A named kit (`kit dry_kit = { kit { ... } }`) is loaded by `kit: #dry_kit` wherever it is defined in the file; a bare `kit { ... }` table declares its tracks directly, adjusting the standard voice of that name and keeping the standard values of arguments it does not list. For multiple independent kits in one file, bind a **scoped kit** (`dry = kit { ... }`, with optional trailing `.device(...)` bus FX): each row starts cleanly from `Drum(#voice, ...)` engine defaults (bound as `dry__<voice>`), the kit name is bound to a summing `Bus` of its voices, and voices are addressed as `dry.kick` in patterns, shorthands, automation, macros, `song { }`, and `mix { }` (undeclared drum voices are compile errors; scoped kits also export/import across files via `use`, including selective and aliased `use { dry as tight } from "./kits.tona"`). `kit:` is a song setting and is rejected in a section header.

```tona
kit: #dry_kit

kit dry_kit = {
    kit {
        kick  (punch: 0.8, decay: 200ms)
        snare (snap: 0.7, decay: 150ms)
        hat_c #hat_closed (decay: 40ms)
    }
}
```

### 8.1 Instruments

| Constructor                                                                                  | Sound                                                                                                                                                                                                                                         |
| -------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Drum(#kick)` `KickSynth()` `SnareSynth()` `HiHatSynth()` `ClapSynth()`                      | Drum voice: `#kick #snare #clap #hat_closed #hat_open #ride #crash #perc #tom #cowbell #conga #conga_hi #conga_lo #bongo #bongo_hi #bongo_lo #rim #shaker #guiro #tambourine #clave`; params `punch decay pitch tone snap drive analog_drift` |
| `Saw()` `Pulse()` `Sine()` `Triangle()`                                                      | Polysynth with that waveform (shorthand for `PolySynth(waveform: #saw)`)                                                                                                                                                                      |
| `PolySynth(waveform: #tine_piano)`                                                           | Polysynth with modeled waveforms (`#piano #tine_piano #reed_piano #tine #epiano #strings #pad #pluck #horns #sax #guitar #vibes ...`), second oscillator, filter, envelopes                                                                   |
| `Synth()`                                                                                    | Three-oscillator analog-style mono/poly synth with sub and noise                                                                                                                                                                              |
| `Fm(algo: 3, index: 2.4)`                                                                    | Four-operator FM                                                                                                                                                                                                                              |
| `Wavetable(table: "x.wav", position: 0.3)`                                                   | Wavetable synth                                                                                                                                                                                                                               |
| `Granular(size: 80ms, density: 0.6)`                                                         | Grain cloud                                                                                                                                                                                                                                   |
| `Modal()` `Waveguide()` `Resonator()`                                                        | Physical models                                                                                                                                                                                                                               |
| `Additive(harmonics: 12)` `Osc(#saw)` `Noise(#pink)`                                         | Basic sources (`Additive` supports up to `12` harmonics; `Noise` colors: `#white #pink #brown #blue #violet #crackle`)                                                                                                                        |
| `Sample("@drums/snare.wav")`                                                                 | Sampler (§14)                                                                                                                                                                                                                                 |
| `Voice(voice: #nova, model: #flm)`                                                           | Singer: sings its pattern's notes with the lyric line under the pattern; `#formant` (default) or local `#flm` engine (§14.4)                                                                                                                  |
| `Layer(a, b, ...)`                                                                           | Several instruments played as one; shares the chain after it                                                                                                                                                                                  |
| `Clap("TonaRack.clap", patch: "patches/lead.tonarack.json")` `Vst3("synths/Wavetable.vst3")` | Plugins and embedded `TonaRack` sidecar patches; parameters by name: `synth_plug.cutoff`                                                                                                                                                      |
| `MidiOut(port: "hw:1,0", channel: 1)` `CvOut(channel: 1)`                                    | External gear                                                                                                                                                                                                                                 |

Common voice parameters: `voices mode glide unison detune spread slop osc_sync fm_amount attack hold decay sustain release filter_hold cutoff res filter_type env_mod` (`filter_env_amount`: `semitones` on `PolySynth`/`Saw`/`Pulse`/`Sine`/`Triangle`, `hz` on `Synth`) `vel_to_cutoff`. Full list: `docs/reference/modules.md`.

### 8.2 Arguments

```tona
pad  = Saw(cutoff: 900hz).reverb(0.4)
hiss = Noise(#pink)
grit = Pulse().distortion(#tube, drive: 0.3)
```

- One rule covers every constructor and device: positional arguments bind, in order, to the module's declared parameters (**Positional order** column of `docs/reference/modules.md`, generated from the engine; first entry is the main control: `mix` for `.reverb`, `time` for `.delay`, `cutoff` for `.lpf`, `drive` for `.tape`, `color` for `Noise`). A call spelled like one of the module's parameters binds that parameter first, wherever it sits in the order: `.gain(-3db)` inserts an `Amplifier` with `gain` at `-3db` (while channel panning lives in `mix { }` `pan:`).
- A constructor that picks a variant takes it first: `Drum(#kick)`. Anywhere else a `#tag` is an ordinary value: `Noise(#pink)` sets `color`, `.distortion(#tube)` sets `mode`. Named arguments come after positional ones; write at most one positional argument and name the rest (an extra positional argument, or a parameter given both positionally and by name, is an error).

## 9. Device chains

```tona
lead = Saw(cutoff: 2khz)
    .lpf(1.2khz, res: 0.4)
    .chorus(mix: 0.3)
    .delay(time: 3/16, feedback: 0.35, mix: 0.25)
    .reverb(mix: 0.2)
```

- Devices run in the written order. A chain with three or more devices, or longer than 100 characters, is written one device per line (formatter rule) so inserting, removing or moving a device is a one-line edit; `bypass: true` switches a device off without removing it. Arguments follow §8.2: `.lpf(1.2khz)` sets `cutoff`, `.reverb(0.35)` sets `mix`.
- A device is addressed as `track.device.param`: `lead.chorus.mix`, `drums.compress.thresh` (duplicates use `lead.eq#2`). `track.name` is a parameter when the track's source or any device in its chain has a parameter of that name (`lead.pan`, `pad.drive`); otherwise it names a device (`keys.lpf`). In a longer path every part but the last is a device (`pad.tape.drive`), and `track.device#n` is always a device.

```tona
keys = Saw(voices: 6)
    .eq(low: -2db)
    .eq(high: 1db)
    .lpf(1.4khz, res: 0.25, type: #ladder)
    .reverb(0.35)

#chorus 4bars {
    keys.eq#1.low = -5db
    keys.eq#2.high = 4db
}
```

| Group        | Devices                                                                                                                                                                                                                                                                                       |
| ------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Filters      | `.lpf` `.hpf` `.bpf` `.notch` (cutoff, `res`, `drive`, `type: #svf #ladder #ladder12 #ladder18 #ladder24 #diode #sallen_key #sallen_key_lp #sallen_key_hp #morph`), `.comb` `.formant`                                                                                                        |
| EQ           | `.eq(low: -3db, mid: +1db, high: +2db)` with optional `low_freq` `mid_freq` `high_freq` `mid_q`, `.dynamic_eq` `.dj_filter`                                                                                                                                                                   |
| Modulation   | `.chorus` (`#classic #ensemble #dimension`, `warmth`), `.phaser` `.flanger` `.tremolo` `.auto_pan` `.ring_mod` `.freq_shift` `.pitch_shift` `.pitch_lock` `.vocoder`                                                                                                                          |
| Space        | `.delay` `.ping_pong` `.grain_delay` `.reverb` (`#hall #room #shimmer #plate #gated`, `rt60` / time-unit `decay: 1.4s`, `size`, `er_level`), `.shimmer` `.spring` `.convolution(ir: "hall.wav")`                                                                                              |
| Color        | `.tape` (`head_bump`, `flutter_rate`), `.saturate` `.overdrive` `.distortion(#tube \| #gritty_12bit)` `.wavefolder` `.bitcrush(#gritty_12bit)` `.nam("models/amp.nam", drive:, bass:, mid:, treble:, oversample: #1x \| #2x \| #4x \| #8x, stereo_mode: #mono \| #dual_mono, quality:, mix:)` |
| Dynamics     | `.compress` `.multiband` `.transient` `.gate` `.de_ess` `.limit` `.demask`                                                                                                                                                                                                                    |
| Utility      | `.gain(-3db)` `.width(1.2)` `.mono_maker(120hz)`                                                                                                                                                                                                                                              |
| Tone presets | `.telephone()` `.radio()` `.underwater()` `.lofi()` `.air()` (library chains, §17)                                                                                                                                                                                                            |

Dynamics thresholds are always in dB: `.compress(thresh: -16db)`, `.de_ess(threshold: -26db, ratio: 4)`. `.nam("models/amp.nam", ...)` (standalone `NeuralAmp("models/amp.nam", ...)`) loads `.nam` v0.5–v0.7 JSON captures in pure Rust; its gain, gate and tone-stack controls are also in dB (`drive`/`input_gain`, `gain`/`output_gain`, `gate`, `bass`/`low`, `mid`, `treble`/`high`, `target_loudness`), with `normalize`, `calibrate` (`input_dbu`), `dc_block` and `quality` (`0..1` for slimmable captures).

## 10. Mixer, groups and returns

```tona
drums = Bus(kick, snare, hats).compress(ratio: 4, thresh: -16db)
space = Bus().reverb(room: 0.9)  // return

kick.duck(bass, pad, amount: 0.85, release: 80ms)

mix {
    kick    -1.5db
    snare   -3db    space: -10db
    hats    -8db    pan: 0.2
    drums   -1db
    bass    -4db
    pad     -9db    space: -6db   mute
    lead    -6db    space: -14db  color: #amber
    space   -8db
}
```

- **Groups & returns.** `Bus(a, b, ...)` sums tracks into a shared chain; `Bus()` without members is a return (effects on a return are fully wet by default). **Sidechain:** `source.duck(targets..., amount:, release:)` ducks targets on each hit; for other keyed devices route explicitly with canonical `->`: `kick -> bass.compress.sidechain` (`>` is also accepted on named-node routing statements, whereas inline device-chain `>` pipes are removed per Appendix B).
- **`mix` table.** One row per channel strip, in display order (track order in the UI). Columns, all optional: fader level (first value, `db`), `pan:` (`-1..1`), sends as `return_name: level`, `mute`, `color: #name`. `solo` is live session/audition state and is never saved in `mix` so a peer never accidentally commits a soloed track that silences the song. Tracks without a row keep automatic levels (automix) and appear after the listed ones in declaration order. The master channel is the row `master` (fader only). The implicit `out` is a spectrally neutral default `MasterBus` (matching `preset: #transparent`: flat `0db` EQ, `120hz` sub-mono, `1.5:1` glue, `-1.2db` true-peak ceiling, exciter/balancer/loudness-normalizer off); `master = MasterBus(preset: #club | #warm | #dynamic | #cinematic)` opts into character mastering, and `mastering: #raw` turns off master dynamics while keeping the safety limiter.

## 11. Parameters: set, ramp, step, modulate

```tona
lead = Saw(cutoff: 800hz + Lfo(2hz) * 350hz)
wob  = Lfo(rate: 1/8, shape: #triangle)

wob * 350hz -> lead.cutoff
kick.env(release: 90ms) * -1.8khz -> bass.cutoff
```

| Form                                                                       | Meaning                                                                          |
| -------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| `lead.cutoff = 4khz`                                                       | Set: jumps to the value where it is written (section start, `at` block, console) |
| `lead.cutoff -> 4khz over 2bars`                                           | Ramp from the current value                                                      |
| `lead.cutoff 400hz -> 4khz over 8bars`                                     | Ramp between two values                                                          |
| `lead.cutoff 400hz -> 4khz over 4bars -> 1khz over 4bars`                  | Multi-segment ramp                                                               |
| `lead.cutoff [400hz 800hz 1.6khz 3.2khz]`                                  | Step-sequence the parameter                                                      |
| `Saw(cutoff: 800hz + Lfo(2hz) * 350hz)`                                    | Modulate one parameter inline                                                    |
| `wob = Lfo(rate: 1/8, shape: #triangle)` then `wob * 350hz -> lead.cutoff` | Shared modulator cable; depth in the target's units                              |
| `kick.env(release: 90ms) * -1.8khz -> bass.cutoff`                         | Envelope follower cable                                                          |

- `->` is canonical for modulation cables and named-node signal routing (`>` is also accepted on named-node routing statements). Inside a section, a ramp without `over` lasts until the section ends. In the console it ends at the next bar line.
- **Perceptual scale and default `#smooth` curve.** Ramps interpolate in the parameter's perceptual scale: per octave (log-Hz) for frequencies, per dB for gain and threshold, and linear for normalized `0..1` and pan. By default ramps use `#smooth` (cubic smoothstep S-curve ease-in/ease-out, `3p² − 2p³`) so filter and level moves ease in and out without sharp corners. An explicit curve tag may follow the duration: `over 8bars #lin`, `#exp`, `#log`, `#sine`, or `#step`.
- `bpm` is a parameter too: `bpm -> 140 over 8bars`, `bpm = bpm * 2`.
- A musical division is converted wherever a modulator rate or delay time is written: in the declaration (`Lfo(rate: 1/8)`), in a section set (`wob.rate = 1/16`) and in a step sequence (`wob.rate [1/8 1/16]`). A top-level `Lfo` that no cable or inline expression connects to a parameter is reported (`UnusedModulator`, §20).
- Precedence when several sources touch one parameter: arrangement lane (§13), then section ramps and sets, then the declaration. Modulation is added on top. The compiler warns when a lane and a section both automate the same parameter.
- **Macros.** One knob that moves several parameters: `macro energy = 0.5 { lead.cutoff: 400hz..6khz, drums.tape.drive: 0.15..0.55 }`. `energy` can be set, ramped, put in a lane or played live like any parameter.
- Lfo shapes: `#sine #triangle #saw #square #snh #smooth_random`; rates in `hz` or `1/8`.

## 12. Sections

```tona
#drop 16bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [F#1 ~ _ _  F#1 G1 _ _  F#1 ~ _ _  A1 ~ G1 _]
    bass.cutoff 300hz -> 1.8khz over 8bars
    at(12bars, dur: 4bars) {
        snare.roll(16, dur: 4bars).vel(0.3 -> 1)
    }
    last(1bar) {
        hats [x x x x  x x x x  X X X X  X X X X]
    }
}

#drop_b 16bars < #drop {
    hats [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    lead [3 ~ ~ 5  ~ ~ 6 ~  5 ~ ~ 3  2 ~ _ _]
}
```

- Header: `#name LENGTH`, optional settings after a comma (`#bridge 8bars, bpm: 96, meter: 7/8, transition: #riser { ... }`), optional `< #base`. The body lists what each track plays in this section and any parameter changes.
- A section is the content library for the arrangement and the scene for live playing: each track's lines in a section form that track's _part_ (one clip).
- **Inheritance.** `#drop_b 16bars < #drop { ... }` starts from `#drop`'s parts and replaces only the tracks and parameters written in the body.
- **Sub-blocks.** `at(offset[, dur: d]) { }` runs from an offset after the section start. `last(d) { }` runs during the last `d` of the section and stays at the end when the section is resized. `every(4bars[, at: 3bars, dur: 1bar]) { }` runs once per period across the section. A sub-block replaces the track's pattern for its window.
- **Section settings.** `bpm:` sets the section tempo (when a `song` `bpm` lane is also present, the lane wins), `meter:`, `root:`, `scale:`, `speed:` (plays the patterns faster or slower without changing tempo), `transition:` (`#riser #wash_out #tape_stop #filter_drop #glitch #impact`, played into the section), `morph:` and `morph_curve:` (`#smooth` default cubic S-curve or `#lin` linear; `#scurve` and `#linear` are accepted aliases). Section tags must not collide with built-in `VideoOut` scene names (§15).
- **Morph.** `#drop 16bars, morph: 4bars { }` blends from the previous section into `#drop` over 4 bars. Both play on one beat grid whose tempo glides from the old section's tempo to the new one. Tracks heard in only one section crossfade; tracks heard in both switch at the bar nearest the middle; parameters automated in both glide. The morph must fit inside both sections.
- **Parts in other files.** `#drop { ... }` without a length adds parts to a section defined elsewhere (e.g. in `tracks/bass.tona`); two definitions with a length are an error.
- **Top-level patterns.** Pattern statements outside any section loop continuously across the song (as the whole loop when no sections exist, or as a continuous bed under sections unless overridden by a section part).

## 13. Song timeline (`song { }`)

The `song` block places sections and track parts on the song timeline. It is one block, so it is easy to read, diff and edit. Without it, sections play once each in file order.

```tona
vox = Audio()

#intro 4bars { }
#verse 8bars { }
#chorus 8bars { }
#break 8bars { }

song {
    #intro  // section rows
    #verse x2
    49 #chorus
    #break  dur: 4bars
    #chorus x2  morph: 2bars
    marker 33 "Vocals in"
    loop 49..57
    bass  17  #verse           from: 2beats  // track rows
    bass  25  #chorus          dur: 8bars
    lead  49  _
    vox   33  "vox_take3.wav"  dur: 8bars  fade_in: 10ms  gain: -2db
    bpm          65: 132 #step
    lead.cutoff  49: 400hz  57: 4khz  61: 800hz #step  // lanes
}
```

### 13.1 Section rows

`[position] #section [xN] [props]` — places every track's part of the section (tracks without a part are silent). Without a position, the row starts where the previous row ends; with a position (`49` or `49.3`), it starts at that bar/beat and later rows follow (gaps are silence). `xN` repeats the row N times back to back; rows must not overlap (except in a `morph:`).

### 13.2 Track rows

`track position content [props]` — `content` is `#section` (that track's part of the section), a pattern name (`riff`), an audio file `"name.wav"` (§14), a video scene or shader (§15), or `_` (rest: nothing plays; without `dur:`, covers the section-row clip starting at its position). A track row replaces what section rows give that track during its time range so you can move, shorten, split or remove one track's clip independently. Track rows on the same track never overlap: the studio resolves drops last-wins (shortening, splitting or removing covered clips), while overlapping rows written by hand are a compile error.

### 13.3 Clip properties

Written only when they differ from the default, in this order:

| Property                            | Default                                | Meaning                                                              |
| ----------------------------------- | -------------------------------------- | -------------------------------------------------------------------- |
| `from: 2beats`                      | `0`                                    | Start this far into the content (slip)                               |
| `dur: 8bars`                        | content length                         | Clip length                                                          |
| `loop: 1bar`                        | content length (patterns); off (audio) | Loop length inside the clip, starting at `from`                      |
| `gain: -3db`                        | `0db`                                  | Clip gain                                                            |
| `fade_in: 1beat` `fade_out: 2beats` | none                                   | Fades, with optional `#curve` tag (audio and video clips: crossfade) |
| `mute`                              | off                                    | Muted clip: shown, not heard                                         |
| `warp: #complex`                    | track `warp:` (`#beats`)               | Audio clips: time-stretch mode (§14.2)                               |
| `bpm: 92`                           | detected                               | Audio clips: source tempo override (§14.2)                           |
| `pitch: +2semitones`                | `0semitones`                           | Audio clips: transpose shift (§14.2)                                 |
| `reverse`                           | off                                    | Audio clips: reverse playback (§14.2)                                |
| `transition: #portal`               | none                                   | Video clips: crossfade transition style (§15)                        |
| `name: "Hook B"`                    | content name                           | Label                                                                |
| `color: #teal`                      | track colour                           | Colour                                                               |
| `morph: 2bars`                      | none                                   | Section rows only: morph into this row (§12)                         |

Patterns loop at their own length inside a clip. A clip longer than its section part keeps looping the part.

### 13.4 Markers, loop region and lanes

- `marker 33 "Vocals in"` — a named position on the ruler.
- `loop 49..57` — the transport loop region, bars 49 to 56. `loop 49..57 off` keeps the region but disables looping.
- **Lanes.** `target  position: value [#curve] ...` draws breakpoint automation in song time. `target` is any parameter path (`lead.cutoff`, `drums.compress.thresh`, `energy`, `visuals.zoom`) or `bpm` / `meter`. Between points the value interpolates in the parameter's perceptual scale with `#smooth` by default; an explicit curve tag (`#lin`, `#exp`, `#step`) shapes the segment that ends at that point (`#step` jumps at that point). Before its first point, a `bpm` or `meter` lane holds the song's initial `bpm:` / `meter:` setting (so `bpm  65: 132 #step` keeps the initial tempo across bars 1–64; a `bpm` point at bar 1 must match `bpm:`), whereas a parameter lane holds its first value; after the last point every lane holds its last value.
- Clip automation lives in sections (§11) and moves with the clip. Lanes stay in song time.
- **Multi-file merging and ownership (§17).** `song { }` and `mix { }` blocks may appear in both `main.tona` and `tracks/<track>.tona` lane files; the compiler merges them (`main.tona` rows first, then lane files in `use` order). Section rows, `marker` rows, `loop` rows, and `bpm` / `meter` lanes are only allowed in `main.tona` (`SongStructureOutsideMain`). Track rows, rest rows, and parameter lanes in a file `F` may only target tracks declared in `F` (`SongRowOutsideOwningFile`). Each mixer channel may appear at most once in `mix { }` across the workspace (`DuplicateMixRow`).

**Layout.** Section rows first (in time order), then markers and the loop, then track rows grouped by track (in `mix` order) and sorted by position, then lanes. Columns are aligned within each group. A lane with more points than fit in 100 characters continues on the next line, indented under its first point.

## 14. Audio clips, sampling and recording

### 14.1 Samplers

```tona
brk = Sample("breaks/think.wav").slice(16, choke: true).tape(0.35)
snr = Sample("@drums/snare.wav", rr_mode: #no_repeat, cutoff: 8khz)

brk [0 1 2 3  0 1 6.rev 7  12(pitch: +5semitones) 13 14 15  8 9 10 11]
```

- `.slice(n)` cuts into n equal slices, `.slice(#transients)` at detected hits, `.slice([times])` at given times.
- Slice steps take the usual modifiers and locks (`pitch`, `reverse`, `cutoff`, `pan`).
- Paths: `@pack/...` (library packs; `@breaks` and `@vocals` used in older docs do not exist), `@user/...` (your uploads), paths relative to the project's `audio/` folder (`"breaks/think.wav"`), `https://...` (downloaded and cached).
- `Sample("path", ...)` is the only sampler constructor.

### 14.2 Audio tracks

```tona
vox   = Audio(warp: #complex).compress(ratio: 3).reverb(mix: 0.15)
vinyl = Audio()

#verse 8bars {
    vinyl "vinyl_loop.wav"  // plays from the section start
}
```

- `Audio(...)` is a track that plays audio files on the timeline through its chain.
- Content is a file path string, in a section (`vox "take3.wav"`) or a track row in the arrangement. Paths are relative to the project's `audio/` folder. Clips play once unless they have `loop:`.
- Audio clips follow the song tempo. `warp:` sets the method: `#beats` (default, for drums), `#complex` (full mixes, vocals), `#complex_pro` (keeps formants), `#off` (no stretching). The file's own tempo is detected; set it with the clip property `bpm: 92` if detection is wrong. Extra clip properties: `warp:`, `bpm:`, `pitch: +2semitones`, `reverse`.

### 14.3 Recording and resampling

- `Audio(in: 1)` records from input 1 (`audio/rec/<track>_<n>.wav` + track row at the recorded position; arming and monitoring are live state, not text; offline renders never hear live input). `drum_loop = Looper(bars: 2)` captures live audio: `drum_loop.record(drums)`, then `drum_loop [0 1 2 3]`.
- `resample(target, dur: 4bars, ...)` renders a track, bus, section or the master (`out`) into an in-memory stereo buffer and returns a sample value for `Sample(...)`, `Granular(...)`, `Wavetable(...)`, `Audio(...)` or `.vocoder(...)` (e.g. `Sample(resample(vox, dur: 2bars, slices: 8))`). Options: `from: 2bars` (start offset), `dur: 2bars` (defaults to section length when `section:` is given, else `4bars`), `section: #verse` (bounce only events inside `#verse`), `notes: [C4 Eb4 G4 C5]` / `chord: Cm9` (trigger notes or chord when bouncing an inline instrument, e.g. `resample(Voice(voice: #choir).pitch_lock(#chord), dur: 1bar, chord: Cm9)`), `tail: 250ms` (extra decay tail), `slices: 16` (pre-partition into `N` equal slices), `normalize: true` (peak-normalize stereo buffer, default `true`).
- **Bounce in place** (studio action) renders a track to `audio/bounce/<track>.wav`, adds `<track>_audio = Audio()` with track rows at the same positions, and mutes the original in `mix` (undo removes all three edits). **Stems**: `tona-render song.tona --stems out/` writes one file per mixer channel.

### 14.4 Vocals: `Voice`, lyric lines and `.pitch_lock`

A lyric-sung `Voice` track sings its pattern's notes with the lyric line directly under the pattern and `harmony` giving the chords (with no positional lyric string in `Voice("...")`). For rhythmic spoken or vocoder hooks, speech-phrase mode `Voice(phrase: ..., bars:, line_dur:, pitch:, slice:)` renders and slices a spoken phrase for sampler-style or note-gated triggering.

```tona
bpm: 124
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]

lead = Voice(voice: #nova, model: #flm)
    .eq(high: +2db)
    .delay(time: 3/16, mix: 0.1)
    .reverb(mix: 0.12)
choir = Voice(voice: #choir, vowel: #ooh).pitch_lock(#chord, spread: 0.6).reverb(mix: 0.25)
take  = Audio(warp: #complex).pitch_lock(#scale, speed: 0.6)

#verse 4bars {
    lead  [ Ab3:2 C4:2  C4:2  Bb3:2  Ab3:2 F3:2  Ab3:4
          | Ab3:2 C4:2  Db4:2 C4:2   Ab3:2 F3:2  Ab3:4
          | C4:2  Eb4:2 Eb4:2 Db4:2  C4:2  Ab3:2 C4:4
          | Bb3:2 G3:2  Bb3:2 C4:2   Bb3:2 G3:2  Bb3:4 ]
        """
        Walk-ing through the ne-on rain
        Search-ing for a mid-night flame
        Hold-ing on to ev-ery spark
        Shin-ing through the af-ter-dark
        """
    choir harmony
}
```

- **`Voice(voice:, model:, fallback:, vowel:, vibrato:, breath:, formant:, gain:)`** declares a singer: `voice:` selects `#nova` (alto lead, default), `#shimmer` (soprano), `#echo` (tenor), `#fable` (baritone), `#onyx` (bass), `#robot` (vocoder carrier), or `#choir` (ensemble); `model:` selects `#formant` (default; built-in synthesis, no files, works everywhere), `#flm` (local neural vocal engine: sings lyric melodies directly via `TechSinger` + `48 kHz` `HifiGAN_NSF` SVS when installed, and speaks `phrase:` hooks via `PocketTTS`), `#pocket_tts` (local `PocketTTS` speech + `WORLD` vocoder), or `#flm_rvq` / `#edge0` (direct neural singing / RVQ model) — a neural model the host lacks resolves as §21.2 defines: a fresh frozen stem, else the optional `fallback:` model (for example `fallback: #formant`), else the error `ModelNotInstalled`, never a silent downgrade; `vowel:` sets what a voice sings without a lyric line (`#aah` default, `#ooh`, `#eh`, `#ee`, `#oh`); `vibrato:` `0..2` semitones, `breath:` `0..1`, `formant:` `-12..+12` semitones, `gain:` `0..4` or in dB (`gain: +3db`) (values outside these ranges are errors).
- **Speech-phrase mode** `Voice(phrase: ..., bars:, line_dur:, pitch:, slice:)` renders spoken lines for rhythmic or vocoder hooks, cut by line (`slice: #line`) or into `N` slices across `bars:` or `line_dur:` at base `pitch:`, and plays them as `[0 1 2 3]` slices or note-gated.
- **Lyric line & sung by construction.** A string directly after a `Voice` track's pattern gives one syllable per note onset, in order (spaces separate words, `-` splits syllables `Walk-ing`, `_` is a melisma; ties `~` and rests `_` are not onsets; glides `C4->Eb4` and clusters `<C4 E4 G4>` are one onset). Multi-bar patterns take a triple-quoted string with one line per bar; grid suffixes (`[...]/8`, `/8t`, `/32`) count the same way, and `LyricCountMismatch` ("bar 2: 7 syllables, 6 notes") fires whenever counts differ. A `Voice` without a lyric line sings its `vowel:`. Each syllable is sung at its note's pitch and length (plus `vibrato:`); Japanese romaji lines (`do n ki ho _ te`, `tat ta`, `ryu`) are detected whole-line and sung with Japanese mora phonetics (five pure vowels, moraic `n`, geminate stops).
- **`.pitch_lock(mode, ...)`** processes recorded takes (`Audio`), sampled vocals, or a `Voice`: `#scale` (default, snaps to nearest tone of `harmony` or `(root, scale)`), `#melody` (locks to the track's own pattern `take [C4:4 Eb4:4]`), `#chord` (four-voice harmonizer following `harmony` or `chord:`, with `spread:` `0..1` and `dry:` `0..1`). Shared parameters: `speed` (`0..1`, `1.0` snaps hard), `amount` (`0..1`), `mix`, `formant_preserve` (`true` default), `formant` (`-12..+12` st), `transpose` (`-24..+24` st). **Live editing:** changing a lyric line or `Voice` argument while playing re-renders in the background and swaps on the next bar (§20.1).

## 15. Video

Visuals are tracks too. A video track has a scene or shader per section or clip, its parameters are automated and modulated like audio parameters, and shaders read any audio track by name.

```tona
visuals = VideoOut(theme: #cyberpunk, bloom: 0.6)

kick.env(release: 120ms) * 0.5 -> visuals.bloom

#intro 8bars {
    visuals #plasma_aurora  // built-in scene
}
#drop 16bars {
    visuals tunnel  // user shader function
    visuals.zoom 1 -> 2 over 16bars
}
```

- `VideoOut(...)` is the video track and its output. Options: `width:` `height:` `fps:` (defaults 1280×720, 60), `theme:`, `spectrum:`, `scope:`, `mirror:`, and post effects `bloom hue_shift aberration vignette contrast strobe kaleidoscope zoom rotation speed camera_shake reactivity`. Two `VideoOut` tracks drive two outputs.
- **Content**: `visuals #scene` (built-in scene), `visuals name` (a shader function), `visuals "clip.mp4"` (video file from `video/`), in a section or as a track row. Clips crossfade with `fade_in:`; `transition: #portal` picks a transition style (`scene:` and `shader:` / `sdf:` arguments remain supported as the default when no section sets content).
- Built-in scenes: `#cyberpunk_spectrum`, `#studio_meters`, `#lissajous_oscilloscope`, `#neon_tunnel`, `#fractal_mandala`, `#plasma_aurora`, `#radial_harmonics`, `#chladni_cymatics`, `#synthwave_canyon`, `#voronoi_caustics`, `#quantum_attractor`, `#blackhole_gravitational`, `#cyber_city_rain`, `#crystal_cavern`, `#solar_eclipse`, `#lotus_zen_garden`, `#celestial_magnetosphere`, `#minimal_spline`, `#custom`.
- `tona-render song.tona --video out.mp4` renders video and audio from the same timeline; without `--video`, video work is skipped.

### 15.1 Shader functions

```tona
bpm: 120

RIDGES = 6

fn ridge_y(x, row, t) {
    let bell = exp(-x * x * 3)
    0.4 - row * 0.15 + bell * 0.12 * spectrum(row / RIDGES) * sin(x * 7 + t + row)
}

fn ridgelines(p, t) {
    let ink = fold(RIDGES, 0, (row, acc) => {
        let d = curve_dist(p, x => ridge_y(x, row, t))
        acc * (1 - fill(d)) + stroke(d, 1.5)
    })
    palette(0.2 + bass * 0.3, #arctic_ice) * ink
}

scene = VideoOut(width: 1280, height: 720, shader: ridgelines, spectrum: #off, scope: #off)
```

A shader is a function `fn name(p, t)` returning a colour (2D, `p` in `-1..1` with `y` up, `t` in seconds), or `fn name(pos, t)` returning a distance or `vec4(distance, material)` when used as `VideoOut(sdf: name)` (3D raymarched). Shader functions are compiled to WGSL and run on every GPU backend, including the browser.

- **Types**: `f32`, `vec2`, `vec3`, `vec4`, `bool`, inferred. Swizzles (`.xy`, `.rgb`) are checked. `let x = e` declares a local; `x = e` reassigns; the last expression is the result. Recursion and early returns are errors.
- **Bindings**: `t` (`time`), `px` (one output pixel in `p` units, zoom-aware), `uv` (current `p`), `r`, `angle`, `beat`, `bar`, `bpm`, `pi`, `tau`, `phi`, master audio features `bass`, `mid`, `high`, `rms`, `peak`, `flux`, `gate`, `centroid`, `corr`, `lufs`, `VideoOut` controls `morph`, `zoom`, `rotation`, `speed`, `bloom`, `kaleidoscope`, `reactivity`, and the parameter bank `p0` .. `p19` (`p0`, `p1`, `p2`, `p3`, `p4`, `p5`, `p6`, `p7`, `p8`, `p9`, `p10`, `p11`, `p12`, `p13`, `p14`, `p15`, `p16`, `p17`, `p18`, `p19`). Top-level numeric constants (`RIDGES = 6`) are inlined.
- **Track features**: any track by name (`kick.env`, `bass.rms`, `lead.centroid`, `hats.flux`, `pad.low` / `.mid` / `.high`) exposing `rms`, `peak`, `env`, `flux`, `centroid`, `low`, `mid`, `high`.
- **Themes**: `palette(x)` uses the `VideoOut` theme; `palette(x, #tag)` picks one of `#auto`, `#cyberpunk`, `#emerald_crt`, `#solar_gold`, `#arctic_ice`, `#ultraviolet`, `#monochrome`, `#infrared`.
- **Builtins — Math & vectors**: `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `sqrt`, `abs`, `sign`, `floor`, `ceil`, `round`, `fract`, `exp`, `exp2`, `log`, `log2`, `saturate`, `pow` (`^` is chord inversion, not power), `mod`, `min`, `max`, `clamp`, `step`, `smoothstep`, `mix`, `select(cond, a, b)`; `vec2`, `vec3` (`rgb`), `vec4` (`rgba`, `sdf_mat`), `length`, `distance`, `dot`, `cross`, `normalize`, `reflect`.
- **Builtins — Colour, drawing & domain**: `palette`, `hsv`, `iq_palette(x, a, b, c, d)`, `stroke(d, width_px)`, `fill(d)`, `glow(d, radius, [intensity])`; `rot2`, `rot_x`, `rot_y`, `rot_z`, `kaleido`, `fold_radial3`, `repeat2`, `repeat3`, `twist3`, `bend3`.
- **Builtins — SDF, patterns & higher-order**: `smin`, `smax`, `ssub`, `op_onion`; 2D `sd_circle`, `sd_ring`, `sd_box2`, `sd_hex`, `sd_polygon`, `sd_star`, `sd_segment`; 3D `sd_sphere`, `sd_box`, `sd_cube`, `sd_torus`, `sd_octahedron`, `sd_hex_prism`, `sd_cylinder`, `sd_capsule`, `sd_gyroid`, `sd_mandelbulb`; `hash21`, `noise`, `fbm`, `domain_warp`, `voronoi`, `chladni`, `starfield`, `neon_grid`, `spectrum(f)`, `wave(x)`, `wave_l(x)`, `wave_r(x)`; `fold(n, init, (i, acc) => next)` (`n` in `1..=256`) and `curve_dist(p, x => y)` (slope-corrected signed distance to `y = f(x)`). A string containing `@compute` is used verbatim as a WGSL kernel.

### 15.2 Other outputs

`OscOut(target: "127.0.0.1:9000", path: "/vibe/kick")`, `DmxOut(target:, universe:)`, `MidiOut(...)`, `CvOut(...)` take audio or control signals via canonical `->` (`kick -> osc`, `kick.env() -> dmx.channel(1)`; `>` is also accepted on named-node routing statements). On hosts without the device (for example the browser) they are inactive and the compiler says so.

## 16. Live view and live commands (`live { }`)

Sections are scenes. The Live view shows a grid: rows are sections, columns are tracks, each cell is a track's part. You launch sections or single parts while the song plays. Live actions do not edit the file; you can record them into the `song` block.

### 16.1 The `live` block

```tona
#intro 4bars { }
#verse 8bars { }
#build 8bars { }
#drop 8bars { }
#break 8bars { }
#outro 4bars { }

live {
    launch: 1bar  // when launches take effect (default 1bar)
    #intro   then #verse
    #build   x2 then #drop  // play twice, then launch #drop
    #drop    x4 then #break
    #outro   then stop
}
```

- `launch:` quantizes launches and jumps: `1bar`, `4bars`, `1beat`, or `0` (immediately).
- Follow actions: `then #section`, `then next` (next section in file order), `then stop`, `then back` (return to the `song` timeline). `xN` sets how many times the section plays first. A section without a row loops until you launch something else.

### 16.2 Live commands

Live commands are typed in the console, or bound to pads, keys and MIDI controls. They act at the next launch point; add `now` to act immediately.

| Command                                               | Effect                                                                       |
| ----------------------------------------------------- | ---------------------------------------------------------------------------- |
| `play #drop`                                          | Launch the section on all tracks                                             |
| `play bass #drop`                                     | Launch one track's part; other tracks keep playing                           |
| `play #drop morph: 4bars`                             | Blend into the section (same rules as §12)                                   |
| `stop` / `stop bass`                                  | Stop all / one track                                                         |
| `go 49` / `go 17.3` / `go #chorus` / `go "Vocals in"` | Jump the song position to a bar/beat, the next row of a section, or a marker |
| `loop #break` / `loop 49..57` / `loop off`            | Loop a section's span or a bar range (like the `song` `loop` row, not saved) |
| `back`                                                | All tracks follow the `song` timeline again                                  |
| `lead.cutoff -> 4khz` / `bpm = 140`                   | Any parameter form from §11                                                  |
| `record` / `record off`                               | Capture launches into the `song` block                                       |

### 16.3 Recording a performance

While recording, every launch is captured at its quantized position. When recording stops, the studio writes the result into `song` as one undo step: section launches become section rows, single-part launches become track rows, and rows inside the recorded range are replaced. Parameter moves made with a knob during recording become lane points (thinned to the fewest points that stay within 1% of the gesture).

## 17. Projects, presets and macros

- `main.tona` is the entry file. `use "path.tona"` includes another file; its top-level names become visible. One lane per file under `tracks/` (`tracks/<track>.tona`) is the multi-file workspace layout: `main.tona` holds settings, `use "tracks/<track>.tona"` lines, buses/returns, master, section headers with lengths, and global `song { }` structure (section rows, markers, `loop`, `bpm`/`meter` lanes), while each `tracks/<track>.tona` file holds that lane's instrument and `.device(...)` chain, its `mix { }` row, its length-less `#section { }` parts, and its `song { }` rows and automation lanes.

### 17.1 Multi-file workspaces

Lane files, the ownership diagnostics (`SongRowOutsideOwningFile`, `SongStructureOutsideMain`, `DuplicateMixRow`, `DuplicateSectionLength`) and the lossless split/join round trip are specified in `docs/reference/workspace.md`.

- **Presets** name reusable sounds and chains:

```tona
/// Warm electric piano.
preset ElectricPiano = PolySynth(waveform: #tine, voices: 8).chorus(0.6hz).reverb(mix: 0.25)

keys = ElectricPiano { cutoff: 4khz }
```

Chain fragment presets (`preset telephone = .hpf(400hz).lpf(3.2khz).saturate(0.2)`) can be called as methods (`lead = Saw().telephone()`). The library ships as `.tona` files under `crates/tonalang/stdlib/` (`instruments/`, `drums/`, `kits/`, `fx/`, `patterns/`). They load before your file; your definitions win. Adding a preset is a `.tona` edit.

- **Macros** are performance knobs (§11); reusable patterns are named values (`fill = [x x x x  o x x x]`).

## 18. Canonical form

The formatter (`tona-fmt`) defines the one way each thing is written. The studio formats every statement it writes, so files edited by hand and by the UI look the same.

1. Block order as in §2; one blank line between groups; one statement per line; no `;`.
2. 4-space indent; lines at most 100 characters.
3. Patterns: one space between steps, two spaces between beats (4 steps), one bar per line. Single-bar patterns stay compact (`[X _ _ _  _ _ x _  X _ _ _  _ _ _ _]`); multi-bar `|`-separated patterns open with `[ `, align each continuation `| ` directly under `[`, close with ` ]`, and right-pad uniform step columns vertically across bars. In a block of pattern lines the opening `[` are aligned. Rests are always `_` (never `.`); a long silence or hold is written with a length (`[_:12  _ _ X _]`, `[X _:15]`, `[D2 ~:15]`) and counts as that many steps when beats are grouped. A top-level concatenation wider than 100 characters is written one operand per line with each `+` under the `=` (`hook = [bar one]` / `     + [bar two]`). When a pattern row exceeds 100 characters, the block wraps evenly at beat boundaries (using the coarsest split that fits across every bar of the block, or greedily at token boundaries when step lengths have units such as `:1bar`), placing continuation lines under the first step and keeping the opening `[` spaced (`[ ... ]`); a single beat group or token already wider than 100 characters is left intact, and hand-wrapped blocks that already fit keep their layout. A lyric line is written directly under its pattern, indented one level deeper; a multi-bar lyric is a triple-quoted string with one line per bar.
4. Consecutive single-line declarations align their `=`; `song`, `mix` and `live` rows align columns.
5. Numbers: no trailing zeros (`0.5`, `-3db`), a leading zero (`0.5`, not `.5`), `khz` at 1000 Hz and up (`1.25khz`), `s` at 1 second and up, singular unit for 1.
6. Calls and named arguments: write named arguments as `key: value` separated by `, ` (table rows use spaces only). A call stays on one line whenever the statement fits within 100 characters, whatever its argument count (`kick = Drum(#kick, pitch: 0.16, decay: 300ms, punch: 0.44, gain: 0.64)`); a call with two or more arguments that does not fit (or that contains multi-line nested calls) formats struct-style with 4-space indentation and a trailing comma on every argument, splitting chained `.method(...)` calls onto 4-space continuation lines.
7. Default values are left out of clip properties, `mix` rows and `live` rows. The studio also removes a device argument when you reset it to its default; arguments you typed are kept.
8. Removed spellings (Appendix B) are rewritten: `.play([[C3, 0.8] ~])` becomes `[C3@0.8 ~]`, `.chords([Fm, Db], step: 1bar)` becomes `[Fm:1bar Db:1bar]`, `Voice("words")` plus a pattern becomes the pattern plus a lyric line, `> Device(...)` becomes `.device(...)`.
9. Formatting is idempotent and never changes meaning: `format(format(x)) == format(x)` and both parse to the same program.

## 19. What the studio writes

Every gesture becomes one typed intent, which the Rust core turns into the smallest edit of the canonical text, formats it and applies it as one undo step. Nothing is appended at the end of the file and no generated ids appear in the text.

### 19.1 Edits are always valid

The studio never edits `.tona` text directly. An edit is applied only if the new file compiles with no errors and is already in canonical form (`tona_fmt(x) == x`); otherwise it is rolled back. Element identity, the ownership map and the full gesture-to-edit table are in `docs/reference/studio_edits.md`.

## 20. Errors and live-coding resilience

The compiler reports, with file, line, column and byte span: unknown names, methods, parameters and section tags; values without a unit or with the wrong unit; values out of range; overlapping track rows; steps that do not fit the track type; live commands written in a file; removed spellings (Appendix B), naming the replacement. Nothing unknown is silently ignored and nothing ambiguous is guessed. A value that cannot take effect as written is reported too: `ClampedParameter` (warning) for a literal outside any registered module's listed engine range (`SubBass(pitch: -12)`, `mix: 9`, `Lfo(rate: 40hz)`, enforced centrally by `tonband-macros` and verified across all registered modules), `UnreadTransformArgument` (error, §6) and `UnusedModulator` (warning, §11); the ranges the language enforces (`cutoff`, `res`, dynamics thresholds) stay errors. Diagnostic codes are listed in `docs/reference/diagnostics.md`; the musical-structure diagnostics introduced by §5.3, §7 and §14.4 are:

| Code                        | Severity | Reported when                                                                                               |
| --------------------------- | -------- | ----------------------------------------------------------------------------------------------------------- |
| `BarLineMisplaced`          | error    | The steps before a `\|` do not add up to whole bars                                                         |
| `ProgressionLoopsInSection` | error    | A pattern with two or more chord roots is shorter than its section and has no explicit `* n`                |
| `HarmonyLengthMismatch`     | error    | A `harmony` timeline neither equals nor (with explicit `* n`) divides its song or section length            |
| `HarmonyIsNotATrack`        | error    | `harmony` is declared, mixed, routed or given a device chain like an instrument                             |
| `HarmonicRhythmMismatch`    | warning  | Two pitched parts in one section change chord root on different grids; parts that read `harmony` are exempt |
| `LyricCountMismatch`        | error    | A lyric line's syllable count differs from its pattern's note onsets (reported per bar)                     |
| `LyricWithoutVoice`         | error    | A lyric line follows a pattern on a track that is not a `Voice`                                             |
| `ModelNotInstalled`         | error    | A `Voice` names a neural `model:` the host lacks and no frozen stem or `fallback:` resolves it (§21.2)      |
| `HostCapabilityUnavailable` | err/warn | Missing plugin (error by default) or non-live resolution: frozen stem, fallback, ignore/replace (§21.2)     |

Static graph analysis (`AudioAnalyzer::lint_graph` and `AudioAnalyzer::lint_processing_budget`, documented in `docs/reference/diagnostics.md`) additionally reports mix topology and processing-budget warnings: `W008` (unkeyed sidechain), `W009` (low-pass `LadderFilter` named as HPF), `W010` (dangling effect node), `W012` (`>= 2` serial brickwall limiters), `W013` (stacked `2.5–3.3 kHz` enclosure notches), `W014` (`StereoImager` `width > 1.65` on bus/master), and `W015` (custom upstream mastering dynamics stack feeding an active `MasterBus`).

### 20.1 Last-Known-Good Playback on Compile Error

When editing `.tona` code live while the transport is playing:

- If the buffer has any compile or syntax error (`SEVERITY_ERROR`), the audio and video engine **keeps playing the last valid compiled graph and schedule without interruption**.
- The offending span (`start_byte..end_byte`, `line`, `column`) is highlighted directly in the code editor (squiggly underline, gutter marker, and status bar message) with a `Compile error — playing last valid version` badge in the top bar.
- As soon as the file compiles cleanly again (`0` errors), the new graph and schedule swap in on the next quantized beat/bar boundary.

## 21. Portability and reproducibility

A project means the same thing on every host: nothing substitutes silently, and `.tona` source has no per-platform branches. Built-in instruments/devices, `#formant` voices, embedded `TonaRack` patches (`patches/*.tonarack.json`), and workspace-bundled `.nam` captures (`models/*.nam`) are self-contained across desktop, mobile, browser, and microcontroller builds.

### 21.1 Host requirements

| Requirement     | Constructs                                                                  | Availability                                           |
| --------------- | --------------------------------------------------------------------------- | ------------------------------------------------------ |
| Neural model    | `Voice` with `model:` `#flm`, `#pocket_tts`, `#flm_rvq` or `#edge0` (§14.4) | Any host, once the pinned model revision is downloaded |
| Native plugin   | `Vst3`, `Clap`, `AudioUnit`                                                 | Hosts with the plugin installed; never browsers        |
| External output | `OscOut`, `DmxOut`, `MidiOut`, `CvOut` (§15.2)                              | Hosts that can reach the device or peer                |

### 21.2 Resolution

On load, each neural model or native plugin resolves to the first outcome that applies: (1) **Live** — host has it, renders normally; (2) **Frozen** — project carries a fresh frozen stem (§21.3), played in the instrument's place; (3) **Fallback** — declaration names one (e.g. `Voice(model: #flm, fallback: #formant)`), which renders; (4) **Unresolved** — governed by the host's missing-capability policy (`--missing`, or the Studio prompt):

- **`error` (default):** rejects the project (`ModelNotInstalled` for a model, `HostCapabilityUnavailable` error for a plugin).
- **`ignore`:** warns (`W011`); missing nodes drop MIDI/audio and output pure silence (a missing inline effect silences its track).
- **`replace`:** warns (`W011`); substitutes `#formant` for a missing neural `Voice`, a built-in synth for a missing instrument plugin, or dry bypass for a missing effect.

Outcomes 2 and 3 also emit `W011` (`HostCapabilityUnavailable`) so non-live tracks stay visible. Unreachable external outputs stay warning-only offline (they never change audio). **Strict mode** (`--strict`) requires live resolution only — no frozen stems, fallbacks, `--missing=ignore|replace`, or lock drift (§21.4).

### 21.3 Frozen stems

Freezing captures the instrument's own output (before inserts, sends, and the mixer) as lossless 24-bit audio (`frozen/<track>.flac`) and plays it as a seekable timeline clip, so inserts, sends, sidechains, mix, mastering, and mid-song seeks stay live. A track can be frozen only on a host where it resolves live. A stem plays only while **intact** (SHA-256 matches recorded bytes) and **fresh** (song settings/structure, the track's transitive upstream dependencies, patches, and samples, and any neural model digest match what was recorded; unrelated track or `mix { }` edits keep the stem fresh). Stale or damaged stems are reported and skipped, falling through to outcome 3 or 4.

### 21.4 Audio lock

Exported projects stamp `project.json` with the engine version, vocal DSP profile, and each neural model's pinned revision and file digests; loading reports any drift as a warning. In `tona-render`, these map to `--capabilities`, `--pull-models`, `--freeze <tracks>`, `--freeze-nonportable`, `--check-lock`, `--missing=error|ignore|replace`, and `--strict`.

# Part III — Examples

The Part I tour song, the Acid & Breaks sketch, and the three full multi-block songs (`Night Drive`, `Dust and Vinyl`, `Pulse Field`) compile and render directly, demonstrating `song { }`, `mix { }` and `live { }` blocks.

### Sketch — Acid & Breaks

```tona
bpm: 132
root: F#1
scale: #phrygian

kick  = Drum(#kick, decay: 220ms).tape(0.25)
snare = Drum(#snare).reverb(0.18)
hats  = Drum(#hat_closed, decay: 50ms)
bass  = Saw(cutoff: 420hz, res: 0.65).tape(0.22)
keys  = PolySynth(waveform: #pad, cutoff: 1.8khz).chorus(0.45hz).reverb(0.35)

#intro 4bars {
    kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    hats [_ _ x _  _ _ x _  _ _ x _  _ _ x o]
    keys [i:2bars  iv:2bars]
}
#drop 8bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o]
    hats  [x o x o  x o x o  x o x o  x o X o]
    bass  [F#1 ~ _ F#1  G1 _ F#1 _  F#1 ~ _ A1  G1 _ E1 _]
    keys  [F#m9:2bars  Gmaj7:2bars  Em9:2bars  F#m9:2bars]
    kick.duck(bass, keys, amount: 0.8, release: 90ms)
    keys.cutoff 800hz -> 3.2khz over 8bars
    last(1bar) { snare.roll(16, dur: 1bar).vel(0.3 -> 1) }
}
```

### Example 1 — Night Drive (`song`, `mix`, `live`)

```tona
// Night Drive — synthwave, 100 BPM, D minor
// expect: 50 events
// expect: audible

bpm: 100
root: D2
scale: #minor
groove: #outrun

kick  = Drum(#kick, punch: 0.8).tape(0.2)
snare = Drum(#snare, tone: 0.4).reverb(mix: 0.25)
hats  = Drum(#hat_closed, decay: 50ms)
bass  = Saw(cutoff: 300hz, decay: 180ms, glide: 30ms)
pad = PolySynth(waveform: #pad, voices: 8, attack: 400ms, release: 1.5s)
    .chorus(mix: 0.4)
lead = Pulse(attack: 5ms, release: 300ms)
    .lpf(2khz, res: 0.3)
    .delay(time: 3/16, feedback: 0.4, mix: 0.3)
    .reverb(mix: 0.2)
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db)
space = Bus().reverb(room: 0.9)

kick.duck(bass, pad, amount: 0.7, release: 120ms)

mix {
    drums   -1db
    bass    -4db
    pad     -10db   space: -8db
    lead    -6db    space: -14db  color: #magenta
    space   -6db
}

#intro 8bars {
    pad [Dm9:2bars  Bbmaj7:2bars  Gm9:2bars  A7sus4:2bars]
    pad.cutoff 600hz -> 3khz over 8bars
}
#verse 16bars {
    kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x x x x  x x x x  x x x x  x x x x?]
    bass  [D2 _ D3 _  D2 _ D3 _  Bb1 _ Bb2 _  C2 _ C3 _]
    pad   [Dm9:2bars  Bbmaj7:2bars  Gm9:2bars  A7sus4:2bars] * 2
}
#chorus 16bars < #verse {
    lead [ A4 ~ ~ ~  F4 ~ G4 ~  A4 ~ C5 ~  A4 ~ ~ _
         | G4 ~ ~ ~  E4 ~ F4 ~  G4 ~ A4 ~  E4 ~ ~ _ ]
    last(1bar) { snare [x x x x  x x x x  X X X X  X X X X] }
}
#break 8bars {
    pad  [Gm9:4bars  A7sus4:4bars]
    lead [D5:4bars  E5:4bars]
}
#outro 8bars < #intro {
    pad.cutoff 3khz -> 400hz over 8bars
}

song {
    #intro
    #verse
    #chorus x2
    #break
    #chorus  morph: 2bars
    #outro
    marker 57 "Last chorus"
    loop 25..41
    lead  41  #chorus  dur: 8bars  fade_out: 1beat
    hats  49  _
    lead.delay.mix  49: 0.3  57: 0.6  57.3: 0.3 #step
}

live {
    launch: 1bar
    #intro   then #verse
    #verse   then #chorus
    #chorus  x2 then #break
    #break   then #chorus
    #outro   then stop
}
```

### Example 2 — Dust and Vinyl (samples and audio clips)

```tona
// Dust and Vinyl — boom bap, 88 BPM, F minor
// expect: 30 events
// expect: audible

bpm: 88
root: F1
scale: #minor
swing: 0.22

brk   = Sample("breaks/think.wav").slice(16, choke: true).saturate(0.3)
sub   = Sine(decay: 400ms)
keys  = PolySynth(waveform: #tine_piano, voices: 6).tremolo(rate: 1/8).lofi()
vinyl = Audio().hpf(200hz)
vox   = Audio(warp: #complex).compress(ratio: 3).reverb(mix: 0.15)

brk.duck(sub, amount: 0.5, release: 60ms)

mix {
    brk     -3db
    sub     -6db
    keys    -9db    pan: -0.2
    vinyl   -18db
    vox     -4db
}

#intro 4bars {
    vinyl "vinyl_crackle.wav"
    keys  [Fm9:2bars  Db9:2bars]
}
#verse 16bars {
    brk  [0 _ 2 _  4 _ 2 3  0 _ 2 _  4 _ 6.rev 7]
    sub  [1 ~ ~ _  _ _ _ _  b6 ~ ~ _  b7 ~ _ _]
    keys [Fm9:2bars  Db9:2bars] * 4
    every(4bars) { brk [0 _ 2 _  4 _ 2 3  12 13 14 15  12(pitch: +5semitones) 13 14 15] }
}
#hook 8bars < #verse {
    vinyl "vinyl_crackle.wav"
    keys.tremolo.depth 0.2 -> 0.6 over 8bars
}

song {
    #intro
    #verse
    #hook
    #verse
    #hook x2
    vox    5   "verse1_take2.wav"  bpm: 90  fade_in: 20ms  fade_out: 200ms
    vox    21  "hook_take5.wav"    loop: 4bars  dur: 8bars
    vox    45  "hook_take5.wav"    loop: 4bars  dur: 16bars  gain: -1db
    vinyl  21  _
}
```

### Example 3 — Pulse Field (techno with video)

```tona
// Pulse Field — techno, 130 BPM, A minor, with visuals
// expect: 50 events
// expect: audible

bpm: 130
root: A1
scale: #minor

fn rings(p, t) {
    let d = sd_ring(p.kaleido(6), 0.3 + kick.env * 0.25, 0.01 + hats.flux * 0.02)
    glow(d, 0.02, 1.5) * palette(length(p) - t * 0.1) + starfield(p, t) * acid.rms
}

kick    = Drum(#kick, punch: 0.9, decay: 300ms).saturate(0.2)
hats    = Drum(#hat_closed, decay: 40ms)
acid    = Saw(decay: 200ms).lpf(800hz, res: 0.8, type: #diode).distortion(#tube, 0.3)
visuals = VideoOut(theme: #ultraviolet, bloom: 0.5, width: 1920, height: 1080)

kick.duck(acid, amount: 0.6, release: 90ms)
kick.env(release: 150ms) * 0.6 -> visuals.bloom

#intro 16bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats    [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    visuals #minimal_spline
}
#drive 32bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats    [x x x x  x x x x  x x x x  x x X x]
    acid    [A1 A2 _ A1  C2 _ A1 G2  _ A1 E2 _  A1 _ G1 A2]
    acid.lpf.cutoff 300hz -> 3khz over 32bars
    visuals rings
}
#break 8bars {
    acid    [A1:4  _ _ _ _  C2:4  _ _ _ _]
    visuals #neon_tunnel
    visuals.speed 0.5 -> 1.5 over 8bars
}

song {
    #intro
    #drive
    #break
    #drive
    visuals  49  #neon_tunnel  fade_in: 2beats  transition: #portal
    visuals  57  rings         fade_in: 4beats
    visuals.zoom  57: 1  89: 2.5
}
```

# Appendix A — Grammar summary

The full grammar lives in `crates/tonalang/GRAMMAR.md`. Core block and statement productions:

```ebnf
SongBlock        ::= "song" "{" { SongRow NEWLINE } "}" ;
SongRow          ::= SectionRow | TrackRow | LaneRow | MarkerRow | LoopRow ;
SectionRow       ::= [ Position ] SectionTag [ "x" Int ] { ClipProp } ;
TrackRow         ::= Ident Position ClipContent { ClipProp } ;
ClipContent      ::= SectionTag | Ident | StringLiteral | "_" ;
LaneRow          ::= ParamPath LanePoint { LanePoint } ;
LanePoint        ::= Position ":" Expression [ CurveTag ] ;
MarkerRow        ::= "marker" Position StringLiteral ;
LoopRow          ::= "loop" Position ".." Position [ "off" ] ;
Position         ::= Int [ "." Int | "+" Duration ] ;
ClipProp         ::= ( "fade_in" | "fade_out" ) ":" Duration [ CurveTag ]
                   | Ident ":" Expression | "mute" | "reverse" ;
MixBlock         ::= "mix" "{" { Ident [ Expression ] { MixProp } NEWLINE } "}" ;
MixProp          ::= Ident ":" Expression | "mute" ;
LiveBlock        ::= "live" "{" { LiveRow NEWLINE } "}" ;
LiveRow          ::= "launch" ":" Duration | SectionTag [ "x" Int ] "then" FollowTarget ;
FollowTarget     ::= SectionTag | "next" | "stop" | "back" ;
LiveCommand      ::= "play" [ Ident ] SectionTag [ "morph" ":" Duration ] [ "now" ]
                   | "stop" [ Ident ] | "go" ( Position | SectionTag | StringLiteral ) [ "now" ]
                   | "loop" ( SectionTag | Position ".." Position | "off" )
                   | "back" | "record" [ "off" ] | RampStmt | AssignmentStmt ;
UseStmt          ::= "use" StringLiteral ;
PipeStmt         ::= Expression ( "->" | ">" ) Expression { ( "->" | ">" ) Expression } ;
RampStmt         ::= ParamPath [ Expression ] Segment { Segment } ;
Segment          ::= "->" Expression [ "over" Duration [ CurveTag ] ] ;
ContentStmt      ::= TrackTarget ( Pattern [ MethodChain ] | "(" Expression ")" [ MethodChain ]
                   | StringLiteral | SectionTag | Ident ) [ LyricLine ] ;
LyricLine        ::= StringLiteral ;                (* only after a Voice track's pattern *)
HarmonyStmt      ::= "harmony" ( Pattern | Ident ) ;
Pattern          ::= "[" Bar { "|" Bar } "]" [ "/" Int [ "t" ] ] [ "*" Int ] ;
Bar              ::= { StepItem } ;
```

# Appendix B — Removed spellings

| Removed                                                                                                                                                                          | Use instead                                                                                                                                                                       |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `.` rest, `-` tie, `.:4`, `@8`, `@80%`, `!C3`, `~C3`, `x?70%`, `?Eb3`                                                                                                            | `_`, `~`, `_:4`, `@0.8`, `C3@1`, `C3@0.35`, `x?0.7`, `Eb3?`                                                                                                                       |
| `~>` (glide and cable), `in` (ramp time), `curve: #exp`, `x -> body` lambda, `macro x = v -> { ... }`                                                                            | `->`, `over`, `over 8bars #exp`, `x => body`, `macro x = v { ... }`                                                                                                               |
| `lead.cutoff 4khz`, `bpm *2`, `bpm +5%`, `bpm =*2`                                                                                                                               | `lead.cutoff -> 4khz`, `bpm = bpm * 2`                                                                                                                                            |
| `.play` `.step` `.notes` `.melody` `.degrees` `.chords` `.progression` `.riff` `.stab`, `[C3, 0.8]` velocity tuples, `step:` `dur:` `repeat:` `vels:` `gate:` args               | `track [pattern]`, `C3@0.8`, `/8` `:dur` `* n` `@v` `.gate(...)`                                                                                                                  |
| `[pat, hold: 2bars]`, `[F4, hold: 3]`                                                                                                                                            | `pat * 2`, `F4:3`                                                                                                                                                                 |
| `:3t`, `%N`, `euclid(k, n)`, `.slice(a, b)` `.take` `.drop` on patterns, `:1st` `:fill` conditions                                                                               | group `:length`, `x(k, n)`, `p[a..b]`, `?1st` `?fill`                                                                                                                             |
| `gates:` `vels:` `cutoffs:` arrays, `.crescendo` `.decrescendo`, `.vel(+0.1)`, `.legato()` `.staccato()`                                                                         | `.gate([...])`, `.vel(a -> b)`, `.vel(scale)`, `.gate(x)`                                                                                                                         |
| `section` / `sec` keyword, `#x(8bars)`, string section names, `pickup`                                                                                                           | `#x 8bars`, `last`                                                                                                                                                                |
| `arrange [...]`, `arrangement { }`, `perform { }`, `focus:`, `active:`, `cue`, `transition(...)` statement, `#x.fast(n)`                                                         | `song { }`, `live { }`, live `loop` / `play`, `transition:` header, `speed:`                                                                                                      |
| `let` / `const` / `synth` / `inst` / `fx` / `plugin` declaration prefixes, `drums { }` / `drumkit`, `kit #x` statement, `tempo:`, `key:`                                         | `name = ...`, `kit: #x`, `bpm:`, `root:` + `scale:`                                                                                                                               |
| `cut` `resonance` `dec` `att` `sus` `rel` `vol` `volume` `level` `amp` `duration` `len` `length`                                                                                 | `cutoff` `res` `decay` `attack` `sustain` `release` `gain` `dur`                                                                                                                  |
| Dot-qualified units `.hz` `.khz` `.ms` `.s` `.db` `.bars` `.beats`, `sec` `secs` `bt` `oct` `dotted` `triplet` `bpm`, `75%`                                                      | `hz` `khz` `ms` `s` `db` `bars` `beats` `semitones` `octaves`, `0.75`                                                                                                             |
| `.ladder` `.zdf` `.svf` `.filter(mode:)`                                                                                                                                         | `.lpf` `.hpf` `.bpf` `.notch` with `type:`                                                                                                                                        |
| `.chop`, `.slices`, `~6` reversed slice, `12^+5`                                                                                                                                 | `.slice(#transients)`, `.slice([...])`, `6.rev`, `12(pitch: +5semitones)`                                                                                                         |
| `.clip(...)`, `.clip_fade/_gain/_mute/_slip`, `.automate(clip:)`, `.envelope([...])`, `master.tempo_ramp(...)`; `.send()` `.mute()` `.solo()` `.pan()` `gain_db()`               | `song { }` rows and lanes; `mix { }` rows (`solo` is live session state)                                                                                                          |
| `.set(key: v)`, top-level `x.param = v`, `.clone()`, `.lfo(...)` on a param, `.seq`                                                                                              | argument in the declaration, `x { ... }`, cable or inline `Lfo`, `x.param [...]`                                                                                                  |
| `>` pipes for device chains, `> PitchLock(...)`, `> Sample(bars:, slices:)`, `> resample(...)`, `preset x = > a > b`, `[a b] > bus`, `kick.duck [a b]`                           | method chains, `.pitch_lock(...)`, `Sample(resample(x, dur:, slices:))`, `preset x = .a().b()`, `Bus(a, b)`, `kick.duck(a, b)`                                                    |
| `Plugin(...)`, `Mic`, `AudioIn`, `Oscillator`, `CvGate`, `DrumMachine`                                                                                                           | `Clap`/`Vst3`, `Audio(in:)`, `Osc`, `CvOut`, `Drum` / `kit:`                                                                                                                      |
| `Voice("words", ...)`, `voice(...)` `tts(...)` `ferris_voice(...)` `vocal(...)`, `["we", "are"]` lyric arrays, `preset:` `backend:` `rate:` `syllable_dur:` `legato:` on `Voice` | `Voice(voice:, model:, vowel:)` + a lyric line under the pattern, or `Voice(phrase: ...)` (§14.4)                                                                                 |
| `model: #tts` / `#neural` (network TTS), `#ferrislm`, `#formant` fallback when `#flm` is missing                                                                                 | `model: #flm` (local model, `ModelNotInstalled` when absent) or `model: #formant`                                                                                                 |
| `.text = "..."`, `.text("...")`, `.lyrics`, `.say`, `.sing(...)`, `set_voice_text`                                                                                               | the lyric line under the pattern                                                                                                                                                  |
| `PitchLock(...)` constructor, `.pitchlock` `.tune`, `pitch_lock:` / `tune:` arguments, `retune` `key` `formant_shift` `pitch_shift`, `chord:` steps as harmony                   | `.pitch_lock(#mode, ...)` with `speed` `root` `formant` `transpose`; `harmony`                                                                                                    |
| `harmony` as an instrument or `mix` channel                                                                                                                                      | `harmony [...]` timeline (§7)                                                                                                                                                     |
| `palette:` / `preset:` on `VideoOut`, `>> scene.stem(n)`, `stem1..8`                                                                                                             | `theme:` / `scene:`, track features `kick.env`                                                                                                                                    |
| `macro` for patterns, `\|>` `<~` `<+>` operators, `loop(...) { }` block, `import`, `from ... import`                                                                             | values, method chains, `every()` / `xN`, `use "file.tona"`                                                                                                                        |
| `#rhodes`, `#wurlitzer` / `#wurli`, `#mpc60` / `#mpc62` / `#mpc66`, `#sp1200` / `#sp404`, `#tr808` / `#tr909`, `#korg35` / `#korg35_hp` / `#ms20`, `#moog`, `#tb303`             | `#tine_piano`, `#reed_piano`, `#vintage_swing` / `#swing62` / `#shuffle`, `#gritty_12bit`, `#sub_boom` / `#punchy_dance`, `#sallen_key` / `#sallen_key_hp`, `#ladder24`, `#diode` |

# Appendix C — Moved out of this spec

| Old section                                                  | New home                                                              |
| ------------------------------------------------------------ | --------------------------------------------------------------------- |
| §0.9 lens and autocomplete invariants, §15 tooling           | `docs/design/invisible_code_and_integrated_tona_editor.md`            |
| §0.10 lexer disambiguation, §16 EBNF                         | `crates/tonalang/GRAMMAR.md` (single grammar source)                  |
| §9.1 parameter matrix                                        | `docs/reference/modules.md`, generated from the module registry       |
| §11.1 automix role gains                                     | `docs/design/aaa_tonalang_expressive_dsl_and_bridge.md`               |
| §12 live morph runtime API                                   | `docs/design/adaptive_multi_form_factor_ui_and_live_play_sync.md`     |
| §15.3 diagnostic codes                                       | `docs/reference/diagnostics.md`, generated from the compiler          |
| §17 execution targets and ABI                                | `engine_architecture.md`                                              |
| §18 CRDT protocol                                            | `docs/archive/` (the studio concept uses server-side OT, §6)          |
| §19 render flags, subsystem pruning, scene catalog           | `docs/design/gpu_video_rendering_and_external_signals.md`             |
| §7 sampler interpolation and warp algorithms, MPE allocation | `docs/design/sample_manipulation_warping_and_timeline_audio_clips.md` |
| Shader builtin list                                          | `docs/reference/shader_builtins.md`, generated from the WGSL prelude  |
| §17.1 lane files and workspace ownership                     | `docs/reference/workspace.md`                                         |
| §19 studio identity, ownership map and gesture table         | `docs/reference/studio_edits.md`                                      |
