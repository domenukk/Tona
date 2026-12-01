---
name: tona
description: End-to-end guide for writing, formatting, rendering, measuring, serving, and embedding Tona (.tona) music and audio-reactive GPU shader projects with Tona. Covers canonical SPEC.md syntax, unit suffixes, stdlib instruments/kits/FX, vocals, macros, live follow actions, CLI tools (tona-render, tona-fmt, tona-measure, tona-server), W012-W015 mix budgets, transparent mastering, Rust/Node/WASM embedding, and routing to companion skills.
---

# Tona — Quick Start & Complete Workflow

Author, format, compile, render, measure, and embed Tona (`.tona`) music and audio-reactive GPU shaders using the canonical grammar (`crates/tonalang/SPEC.md` and `crates/tonalang/GRAMMAR.md`).

---

## 1. End-to-End Authoring Loop

```text
Write song.tona -> tona-fmt --check -> tona-render --analyze / --listen -> analyze_audio.py -> listen_critic.py -> share audio for user listening
```

1. **Draft** in canonical `.tona` order: header comments, `use` imports, directives (`bpm:`, `meter:`, `root:`, `scale:`, `groove:`, `swing:`, `kit:`), pattern values / presets / `macro`s, tracks with `.device(...)` FX chains, routing (`kick.duck(...)`, `->`), `mix { }`, `#section LENGTH { }`, `song { }`, and `live { }`.
2. **Format** with `tona-fmt` (`--fix` rewrites deprecated spellings and formats canonically; `--check` fails on diff).
3. **Render & verify** with `tona-render song.tona -o /tmp/song.wav --analyze` (hygiene + tonal balance + limiter load + `W008`–`W015` graph lints) and `--listen /tmp/listen_song` (per-section loudness arc, mute-one part audibility, solo LUFS/correlation, harmonic clashes, PNG charts, and section excerpts).
4. **Cross-check translation** with `python3 scripts/analyze_audio.py /tmp/song.wav --device-check --target auto` (see `skills/audio_mastering/SKILL.md` and `skills/audio_analysis_qa/SKILL.md`).
5. **Audition**: agents cannot hear audio directly. Always share rendered metrics and audio clips with the user instead of claiming a mix sounds good from numbers alone.

---

## 2. Canonical Starter Composition (`stdlib` + `#transparent` Master)

This minimal track imports calibrated `stdlib` instruments, applies stereo unison/ensemble/dimension/plate processing, routes sidechain ducking and a plate send bus, balances levels in `mix { }`, uses a single-stage `#transparent` `MasterBus`, and passes `tona-fmt --check` and Studio Grade analysis (`0` warnings, limiter load `< 1.0 dB`):

```tona
use "stdlib/instruments/bass.tona"
use "stdlib/instruments/keys.tona"
use "stdlib/instruments/strings.tona"

bpm: 124
root: C3
scale: #minor
swing: 0.14

kick = Drum(
    #kick,
    punch: 0.88,
    tone: 0.28,
    decay: 340ms,
    analog_drift: 0.24,
    gain: 0.62,
)
snare = Drum(
    #snare,
    snap: 0.82,
    tone: 0.54,
    decay: 210ms,
    analog_drift: 0.3,
    gain: 0.52,
)
hat_c = Drum(
    #hat_closed,
    brightness: 10.5khz,
    decay: 40ms,
    choke: 1,
    analog_drift: 0.28,
    gain: 0.68,
)
    .chorus(0.6hz, depth: 0.48, mix: 0.42)
    .width(1.45)
hat_o = Drum(
    #hat_open,
    brightness: 10.5khz,
    decay: 240ms,
    choke: 1,
    analog_drift: 0.28,
    gain: 0.44,
)
bass = DeepHouseBass(cutoff: 780hz, gain: 0.54)
    .eq(
        peak1_freq: 320hz,
        peak1_gain: -4db,
        peak1_q: 1,
        peak2_freq: 1.4khz,
        peak2_gain: 2.5db,
        peak2_q: 1,
    )
    .mono_maker(120hz)
keys = TinePiano(cutoff: 3.6khz, gain: 0.82)
    .hpf(240hz)
    .chorus(mode: #ensemble, warmth: 0.42, mix: 0.46)
    .width(1.4)
pad = StringMachine(cutoff: 6.8khz, slop: 0.22, gain: 0.82)
    .hpf(320hz)
    .eq(
        peak1_freq: 340hz,
        peak1_gain: -5db,
        peak1_q: 1,
        high_freq: 9khz,
        high_gain: 3.8db,
    )
    .chorus(mode: #dimension, mix: 0.5)
    .width(1.45)
space = Bus()
    .reverb(
        mode: #plate,
        decay: 1.8s,
        er_level: 0.38,
        width: 1.4,
        mix: 1,
    )
drums = Bus(
    kick,
    snare,
    hat_c,
    hat_o,
)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.2db)

kick.duck(
    bass,
    keys,
    pad,
    amount: 0.45,
    release: 85ms,
)

mix {
    drums   -1db
    bass    -3db
    keys    -3db    pan: -0.2  space: -11db
    pad     -4.5db  pan: 0.2   space: -9db
    space   -7db
}

#intro 2bars {
    harmony [Cm9:1bar  Fm9:1bar]
    hat_c   [x o x o  x o x o  x o x o  x o X o]
    keys    [Cm9:1bar  Fm9:1bar]
    pad     [Cm9:1bar  Fm9:1bar]
}

#groove 4bars {
    harmony [Cm9:1bar  Abmaj7:1bar  Fm9:1bar  G7:1bar]
    kick.four()
    snare.backbeat()
    hat_c   [x o x o  x o x o  x o x o  x o X o]
    hat_o   [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    bass    [ C2 ~ _ C2  _ _ Eb2 _  Ab1 ~ _ Ab1  _ _ C2  _
            | F1 ~ _ F1  _ _ Ab1 _  G1  ~ _ G1   _ _ Bb1 _ ]
    keys    [Cm9:1bar  Abmaj7:1bar  Fm9:1bar  G7:1bar]
    pad     [Cm9:1bar  Abmaj7:1bar  Fm9:1bar  G7:1bar]
}

song {
    #groove
    #intro
}
```

---

## 3. Core Grammar Cheat Sheet (`SPEC.md`)

- **Suffix units (never dotted `.ms`/`.hz`/`.db`):** `ms`, `s`, `hz`, `khz`, `db`, `bar`, `bars`, `beats`, `semitones` (e.g. `220ms`, `1.8s`, `380hz`, `6.5khz`, `-2db`, `4bars`).
- **Bare note & tag literals (never quoted strings):** notes `C3`, `Eb4`, `F#1`; tags `#minor`, `#dorian`, `#saw`, `#transparent`, `#plate`, `#ensemble`, `#dimension`, `#gated`.
- **Step grids (`track [...]`):** default grid is 16 steps/bar (group beats with 2 spaces; separate multi-bar lines with `|`). Add `/8`, `/8t`, `/16`, or `/32` after `]` for alternate grid divisions.
  - Rest: `_` (never `.`)
  - Tie / sustain: `~` (never `-`)
  - Drum hit velocities: `X` (`1.0` accent), `x` (`0.8` normal), `o` (`0.35` ghost)
  - Chords: named (`Cm9`, `Abmaj7`, `G7`) or cluster literals (`<C4 Eb4 G4 Bb4>`)
  - Scale degrees: `1`, `b3`, `5`, `b7`, `#4` (resolved against `root:` / `scale:`)
  - Roman numerals on `harmony`: `[i:1bar bVI:1bar bIII:1bar bVII:1bar]`
  - Euclidean hits: `[x(5, 16)]`, `[x(7, 16, 2)]`
- **Modifier attachment order (no internal spaces):** `:dur` (`:2`, `:1bar`), `@vel` (`@0.8`), `?prob` (`?0.7`, `?fill`), `*repeat` (`*4`), `->glide` (`C2->Eb2`), `(param: val)` per-step parameter lock.
- **Song timeline (`song { }`):** positions are 1-based `bar.beat` (omitting positions plays rows back-to-back). Supports section repeat `#drop x2`, per-track clips `bass 13 #drop from: 2beats dur: 8bars`, mute gaps `pad 21 _`, `meter` lane, and automation lanes `bass.cutoff 13: 380hz 21: 1.8khz`.
- **Ramps & curves:** `#smooth` (default cubic), `#lin`, `#exp`, `#step` (plus `#log`/`#sine` on section ramps).

### Global Directives

| Directive    | Example                  | Notes                                                                 |
| :----------- | :----------------------- | :-------------------------------------------------------------------- |
| `bpm:`       | `bpm: 128`               | Initial tempo in beats per minute (default `120`)                     |
| `meter:`     | `meter: 4/4`             | Time signature (`4/4`, `3/4`, `7/8`, `11/16`)                         |
| `root:`      | `root: C3`               | Global key center                                                     |
| `scale:`     | `scale: #minor`          | `#major`, `#minor`, `#dorian`, `#phrygian`, `#lydian`, `#blues`, …    |
| `groove:`    | `groove: #vintage_swing` | `#straight`, `#vintage_swing`, `#shuffle`, `#funk`, `#dilla`, …       |
| `swing:`     | `swing: 0.14`            | Offbeat 16th-note delay (`0..1`; `swing * 2/3` of a step)             |
| `kit:`       | `kit: #club_drum_kit`    | Loads a full drum kit or genre kit after importing its stdlib file    |
| `mastering:` | `mastering: #raw`        | Optional shorthand; prefer explicit `MasterBus(preset: #transparent)` |
| `seed:`      | `seed: 42`               | Deterministic PRNG seed for probability (`?p`), `.humanize()`, `slop` |

---

## 4. Embedded `stdlib/` Palette

All `stdlib/` modules are embedded inside `tonalang` — import only the files whose presets you instantiate:

- **Drum kits (`stdlib/drums/kits.tona`):** `#sub_boom_kit`, `#club_drum_kit`, `#gated_drum_kit`, `#studio_kit`, `#jazz_kit`, `#dusty_kit`, `#vintage_rhythm_box`, `#modular_pop_kit`, `#cinematic_hybrid_kit`.
- **Genre kits (`stdlib/kits/genres.tona`):** `#lofi`, `#techno`, `#trap`, `#dnb`, `#house`, `#synthwave`, `#ambient`, `#cyber_electro`, `#jazz`, `#orchestral`, `#rock`, `#pop`.
- **Bass (`stdlib/instruments/bass.tona`):** `SubBass`, `UprightBass`, `FingerBass`, `PickedBass`, `AcidBass`, `Reese`, `LadderBass`, `FmBass`, `DeepHouseBass`, `PulseSequencerBass`, `WarmPulseBass`, `RiddimSpringBass`, …
- **Keys (`stdlib/instruments/keys.tona`):** `GrandPiano`, `PopPiano`, `TinePiano`, `ReedPiano`, `FmPiano`, `Organ`, `CathedralOrgan`, `Clavinet`, `Accordion`, `DeepHouseChords`, `DubChordThrow`, …
- **Pads (`stdlib/instruments/pads.tona`):** `WarmPad`, `AnalogPad`, `GlassPad`, `ChoirPad`, `SweepPad`, `DarkPad`, `PolyEnsemblePad`, `SoulVocalOoh`, `GranularCloudPad`, `VelvetChoir`, `AngelicChoir`, …
- **Strings (`stdlib/instruments/strings.tona`):** `Strings`, `StringStabs`, `Pizzicato`, `SoloCello`, `StringMachine`, `PhaserStringEnsemble`.
- **Leads (`stdlib/instruments/leads.tona`):** `SingingLead`, `SupersawLead`, `SquareLead`, `WhistleLead`, `GritLead`, `WavetableLead`, `FormantTalkLead`, …
- **Guitars (`stdlib/instruments/guitars.tona`):** `CleanElectricGuitar`, `CrunchRhythmGuitar`, `PowerChordGuitar`, `MutedFunkGuitar`, `PopLeadGuitar`, `ArchtopJazzGuitar`.
- **Plucks (`stdlib/instruments/plucks.tona`):** `AcousticGuitar`, `Harp`, `SynthPluck`, `NylonPluck`, `StaccatoLadderPluck`.
- **Mallets (`stdlib/instruments/mallets.tona`):** `Vibraphone`, `Marimba`, `Glockenspiel`, `Bell`, `MusicBox`, `Kalimba`, `OrchestralTimpani`, `GlassBowls`.
- **Brass & Winds (`stdlib/instruments/brass_winds.tona`):** `Brass`, `SynthBrass`, `ExpressiveBrassLead`, `Saxophone`, `Flute`.
- **FX Chains (`stdlib/fx/tone_shapers.tona`):** `silk_vocal_strip`, `dream_vocal_space`, `drum_bus_glue`, `sub_kick_sculpt`, `bass_punch_strip`, `lead_space_strip`, `ensemble_pad_strip`, `tape_echo_space`, `vintage_phaser`, `cassette`, `vinyl`, `warm`, `lofi`, …
- **Fills (`stdlib/patterns/fills.tona`):** `fill_snare`, `fill_ratchet`, `fill_break`, `roll16`, `roll32`.

```tona
use "stdlib/drums/kits.tona"

kit: #club_drum_kit
```

---

## 5. Expressive DSP, Vocals, Macros & Live Blocks

### Chained Analog & Spatial FX

```tona
warm_lead = PolySynth(
    voices: 6,
    waveform: #saw,
    cutoff: 2.4khz,
    slop: 0.22,
)
    .tape(
        drive: 0.32,
        head_bump: 0.25,
        flutter: 0.002,
        mix: 0.45,
    )
    .chorus(mode: #ensemble, warmth: 0.4, mix: 0.3)
    .reverb(
        mode: #plate,
        decay: 1.8s,
        er_level: 0.35,
        mix: 0.22,
    )
```

Key DSP parameters supported across `tonband`:

- **`PolySynth`:** `slop` (analog per-voice drift), `osc_sync`, `fm_amount`, `unison`, `detune`, `spread`, `filter_type` (`#ladder24`, `#diode`, `#sallen_key_lp`, `#svf`, `#morph`).
- **`Drum`:** `analog_drift` (micro pitch/filter/level drift per hit), `choke` group integer.
- **`Chorus`:** `mode: #classic | #ensemble | #dimension`, `warmth`.
- **`TapeEffect`:** `head_bump` (~75 Hz contour), continuous auto-gain `drive`, `flutter` / `flutter_rate`.
- **`Reverb`:** `mode: #hall | #room | #plate | #gated`, `decay: 1.8s` (`rt60`), `size`, `er_level`.
- **Physical engines:** `Waveguide` (plucked/bowed strings), `ModalSynth` (marimba/vibes/bells), `Wavetable`, `Additive` (drawbar organ/choir), `Fm` (4-op phase modulation).

### Sung Vocals (`Voice` + Syllable Lyrics)

Syllables hyphenated with `-` align 1:1 to pitched note events (`_` rests do not consume a syllable):

```tona
vox = Voice(vibrato: 0.14, breath: 0.04, gain: 0.78)
    .hpf(110hz)
    .reverb(mode: #plate, decay: 1.6s, mix: 0.24)

#verse 1bar {
    vox [C4:3 Eb4:2 F4:2 Eb4:3  C4:6]
        """
        Walk-ing through the night
        """
}
```

Add `model: #flm` (with optional neural voice weights) to switch from the built-in zero-dependency `Voice` formant/PSOLA backend to the neural singing backend (`--features flm`).

### Performance Macros & Live Session Launch

```tona
macro filter_open = 0.5 {
    lead.cutoff: 350hz..8khz
}
```

```tona
#intro 2bars {
    kick.four()
}

#groove 4bars {
    kick.four()
}

live {
    launch: 1bar
    #intro   then #groove
    #groove  x2 then #intro
}
```

### Audio-Reactive Video Out

```tona
viz = VideoOut(scene: #cyberpunk_spectrum)
```

Render offline video with `tona-render song.tona -o /tmp/song.wav --video /tmp/out.mp4 --video-resolution 1280x720 --video-fps 60` (supports `.y4m`, `.gif`, `.png`, `.mp4`, and custom WGSL shaders via `VideoOut(shader: "...")`).

### Samples & Timeline `Audio()` Clips

- **Chopping/kits:** `breakbeat = Sample("drum_break_120bpm.wav").slice(16)` (supports slice playback, pitch shifting, and time-stretch warping; see `skills/sampler_and_slicing/SKILL.md`).
- **Linear audio clips:** declare an `Audio()` track (`vocals = Audio()`) and place clips directly inside `song { }` with optional `from:`, `dur:`, `pitch:`, `warp: #beats | #complex_pro | #off`, `bpm:`, `reverse`, `fade_in:`, and `fade_out:`.

---

## 6. CLI Tools Reference

```bash
# Format in-place / check / auto-migrate deprecated spellings
tona-fmt --check song.tona
tona-fmt --fix song.tona

# Render audio + spectral/hygiene/limiter-load report
tona-render song.tona -o /tmp/song.wav --analyze
tona-render song.tona -o /tmp/song.flac -b 24 -s 48000 --target-lufs -14

# Per-section arc, mute-one part balance, solo LUFS/corr, PNG charts, excerpts
tona-render song.tona --listen /tmp/listen_song

# Render chapter slice with warm reverb/delay tail pre-roll
tona-render song.tona --start-beat 32 --end-beat 64 --warm-tail-beats 4 -o /tmp/drop.wav

# Export stems / individual instruments / melody / solo tracks
tona-render song.tona --stems /tmp/stems
tona-render song.tona --export-instruments /tmp/instruments
tona-render song.tona --solo kick,bass -o /tmp/lowend.wav

# Built-in presets
tona-render --list-presets
tona-render --preset monolith -o /tmp/monolith.wav --analyze

# Multi-threaded conciseness & per-instrument stem probe
tona-measure song.tona

# Serve the Web DAW + HTTP/WS collaboration API (requires --features server)
# Binds 127.0.0.1:3000 by default; non-loopback binds require auth token or --unsafe-no-auth
cargo run --release -p tonalang --features server --bin tona-server -- --port 3001
```

---

## 7. Mixing Rules & Graph Lints (`W008`–`W015` / `E001`)

Keep every script free of static mix warnings and hidden limiter crunch:

| Code   | Defect                             | Fix                                                                        |
| :----- | :--------------------------------- | :------------------------------------------------------------------------- |
| `E001` | Audio feedback loop                | Insert a delay buffer or remove the cyclic wire                            |
| `W008` | Unkeyed sidechain                  | Use `kick.duck(bass, ...)` or feed `.sidechain` instead of main audio port |
| `W009` | Low-pass named `hpf` at ~20 Hz     | Use `HighPass` / `.hpf(...)` instead of `LadderFilter`                     |
| `W010` | Dangling FX node                   | Connect the node into a bus or master, or delete it                        |
| `W012` | Serial brickwall limiters (`>= 2`) | Remove inline `.limiter(...)` / `TruePeakMaximizer`; keep one `MasterBus`  |
| `W013` | Stacked `2.5–3.3 kHz` notches      | Fix bright/harsh source timbre instead of cutting `>= 3` notches           |
| `W014` | Bus/master `StereoImager > 1.65`   | Keep bus/master `width <= 1.65` to avoid mono fold-down cancellation       |
| `W015` | Double mastering into `MasterBus`  | Use single-stage `master = MasterBus(preset: #transparent)`                |

Keep `AudioAnalyzer::measure_limiter_load_db` below **`3.0 dB`**, true peak `<= -1.0 dBTP` (streaming) or `<= -0.5 dBTP` (club), bass mono below `120 Hz` (`.mono_maker(120hz)`), and never ramp a filter `cutoff` that an `Lfo` already modulates (stack a separate `.lpf(...)` for macro sweeps).

---

## 8. Embedding in Rust, Node.js, & Browser (`AudioWorklet`)

### Rust (`tonalang` crate, dual `MIT OR Apache-2.0`)

Default `tonalang` enables pure-Rust WAV, lossless FLAC, Ogg, and PNG output with **zero** copyleft encoders (`mp3` is opt-in `LGPL-3.0-or-later`; `server` adds `axum`/`tokio`; `flm` adds neural vocals):

```rust
use tonalang::prelude::*;

let audio = render_script(source, 48_000.0, Some(4.0))?;
let wav_bytes = audio.to_wav16_bytes()?;
let flac_bytes = audio.to_flac16_bytes()?;

let mut rt = AudioRuntime::from_script(source, 48_000.0)?;
rt.update_parameter_live("lead", "cutoff", 2_600.0);
let mut out = [0.0_f32; 512];
rt.render_interleaved_into(&mut out);
```

### JavaScript / TypeScript (`tonband` npm package)

- `"tonband"` — conditional export selecting the synchronous Node.js (`>= 20`) loader or browser ESM bindings (`WasmModularGraph` for explicit DSP node graphs, `WasmAudioRuntime` for live `.tona` playback & hot-reload).
- `"tonband/worklet"` — DOM-free `AudioWorklet` helpers (`installWorkletPolyfills`, `PlanarRenderView`, `encodeWavPcm16`, `encodeWavFloat32`, `BINARY_TELEMETRY_F32_LEN`). Fetch the `.wasm` on the main thread and pass bytes via `processorOptions`. See `docs/web_embedding.md`.

---

## 9. Companion Skill Index

Load a specialized skill whenever diving deep into one subsystem:

| Need                                                    | Skill                                                                 |
| :------------------------------------------------------ | :-------------------------------------------------------------------- |
| Song syntax, timelines, chord/harmony, ramps, `.arp()`  | `skills/tona_composition/SKILL.md` (`tona_composition`)               |
| Synth engines (`PolySynth`, `Fm`, `Waveguide`, `Modal`) | `skills/sound_design/SKILL.md` (`sound_design`)                       |
| Drum synthesis, chokes, grooves, fills, Euclidean hits  | `skills/drum_programming/SKILL.md` (`drum_programming`)               |
| Signal routing, `Bus`, sends, sidechain, spectral EQ    | `skills/mixing_and_routing/SKILL.md` (`mixing_and_routing`)           |
| Measure-first mastering loop & device translation       | `skills/audio_mastering/SKILL.md` (`audio_mastering`)                 |
| Objective QA metrics, `analyze_audio.py`, `W008`–`W015` | `skills/audio_analysis_qa/SKILL.md` (`audio_analysis_qa`)             |
| Multi-genre timbre blueprints & acoustic targets        | `skills/genre_sound_engineering/SKILL.md` (`genre_sound_engineering`) |
| Dubstep & bass music wobbles, drops, half-time grooves  | `skills/dubstep_tona/SKILL.md` (`dubstep_tona`)                       |
| PCM samples, slicing, chopping, time-stretch warping    | `skills/sampler_and_slicing/SKILL.md` (`sampler_and_slicing`)         |
| Live scenes, `DjDeck`/`DjMixer`, hot-swap performance   | `skills/live_performance_dj/SKILL.md` (`live_performance_dj`)         |
| Authoring pure-Rust DSP nodes (`#[audio_node]`, SIMD)   | `skills/dsp_module_development/SKILL.md` (`dsp_module_development`)   |

---

## 10. Common Pitfalls & Quick Fixes

| Mistake                                    | Canonical Fix                                                        |
| :----------------------------------------- | :------------------------------------------------------------------- |
| Dotted units (`220.ms`, `380.hz`, `-2.db`) | Suffix units (`220ms`, `380hz`, `-2db`)                              |
| `.` rests or `-` ties in step arrays       | Use `_` for rests and `~` for ties                                   |
| Quoted note/tag (`"C3"`, `"#minor"`)       | Use bare literals (`C3`, `#minor`)                                   |
| `VideoOut(preset: #...)`                   | Use `VideoOut(scene: #...)` (per `SPEC.md` §15)                      |
| Inline track/bus `Limiter` (`W012`/`W015`) | Single `master = MasterBus(preset: #transparent)` at the end         |
| Deprecated trademark drum/key/groove tags  | Use descriptive canonical tags (`#tine_piano`, `#vintage_swing`)     |
| Legacy kwargs on `ModalSynth`/`Waveguide`  | Verify parameters with `tona-render` or `docs/modules/*.md`          |
| Chords sent to a monophonic `voices: 1`    | Increase `voices:` (e.g. `6`–`12`) and keep mono `spread: 0` on bass |
| Ramping an `Lfo`-modulated cutoff          | Chain a separate `.lpf(cutoff: ...)` for automation sweeps           |
