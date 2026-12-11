---
name: tona
description: "Quick-start guide and workflow hub for writing, formatting, rendering, measuring, bundling, serving, and embedding Tona (.tona) music and audio-reactive GPU shader projects. Use when authoring or debugging a .tona script, running Tona CLI tools (tona-render, tona-fmt, tona-measure, tona-server), or deciding which companion skill to load. Don't use for deep single-subsystem tasks covered by companion skills (mastering, audio QA, genre blueprints, dubstep design, sampler slicing, DJ performance, or Rust #[audio_node] DSP development)."
---

# Tona — Quick Start & Complete Workflow

Author, format, compile, render, measure, and embed Tona (`.tona`) music and audio-reactive GPU shaders using the canonical grammar (`crates/tonalang/SPEC.md` and `crates/tonalang/GRAMMAR.md`).

---

## 1. End-to-End Authoring Loop

```text
Write song.tona -> tona-fmt --check -> tona-render --analyze / --listen -> analyze_audio.py -> listen_critic.py -> share audio for user listening
```

1. **Choose the right output path (do not default to `examples/`)**: write new user-requested songs to the path the user asked for, the current workspace directory, or a dedicated output/scratch directory (e.g. `out/<slug>.tona` or `<slug>.tona`). Do **not** add user songs into `examples/` (or edit `examples/README.md`) unless the user explicitly asks to add a curated repository example.
2. **Research & think outside the box**: before writing, study the requested genre (use web search when available) for authentic BPM, groove/swing, modal/harmonic colors, instrumentation, and arrangement tropes instead of defaulting to generic 128 BPM C-minor loops. Combine concise `stdlib/` shorthands (`use`, `kit:`, `.four()`, `.backbeat()`, `harmony`, `.follow()`, `.roll()`, `.vel()`) with bespoke from-scratch `PolySynth`, `Fm`, `Waveguide`, `ModalSynth`, and `NeuralAmp` patches wherever signature timbre matters.
3. **Sculpt ADSR, filters & dynamic contrast**: never push every part to 100% loudness. Give plucks/leads snappy attacks (`1–8ms`) and controlled decay/sustain so notes breathe; give pads/strings slow attacks (`150–500ms`) and tailored release tails; carve space with `.hpf()`/`.lpf()`/resonant sweeps; contrast ghost notes (`o`), normal hits (`x`), and accents (`X`) plus `@vel`; keep quiet sections (intros/breaks/builds) `1.5–4 dB` lower in RMS than drops so transitions hit hard.
4. **Draft** in canonical `.tona` order: header comments, `use` imports, directives (`bpm:`, `meter:`, `root:`, `scale:`, `groove:`, `swing:`, `kit:`), pattern values / presets / `macro`s, tracks with `.device(...)` FX chains, routing (`kick.duck(...)`, `->`), `mix { }`, `#section LENGTH { }`, `song { }`, and `live { }`.
5. **Format** with `tona-fmt` (`--fix` rewrites deprecated spellings and formats canonically; `--check` fails on diff).
6. **Render & verify** with `tona-render song.tona -o /tmp/song.wav --analyze` (hygiene + tonal balance + limiter load + `E001`/`W001`–`W015` graph lints) and `--listen /tmp/listen_song` (per-section loudness arc, mute-one part audibility, solo LUFS/correlation, harmonic clashes, PNG charts, and section excerpts).
7. **Cross-check translation** with `python3 scripts/analyze_audio.py /tmp/song.wav --device-check --target auto` (see `skills/audio_mastering/SKILL.md` and `skills/audio_analysis_qa/SKILL.md`).
8. **Audition safely (keep raw audio out of text-only chat context)**: do **not** attach raw `.wav`/`.mp3`/`.flac`/`.ogg` binary audio blobs directly into the main text conversation via file-reading tools — text-only models and model switches often reject multimodal audio payloads in persistent transcripts. Instead, inspect rendered PNG charts (`tona-render --listen <DIR>` -> `arrangement.png`, `spectrum.png`), run isolated audio evaluation via `scripts/listen_critic.py` (using public `GEMINI_API_KEY` or `OPENAI_API_KEY` / `OPENAI_BASE_URL`, or an isolated audio-capable subagent), and always share rendered metrics and audio clips with the user.

### Before the First Line of a New Song

1. **Read the companion skills that hold the decisions.** `skills/sound_design/SKILL.md` (envelopes, filter movement, presets), `skills/drum_programming/SKILL.md` (kit, groove, fills) and `skills/genre_sound_engineering/SKILL.md` (genre sheet, mix pillars) are required reading for a new song, not optional depth. This hub names the devices; those skills say how to choose them.
2. **Write a sound brief.** One line per part: its role, register, envelope character with numbers, how its tone moves (static, filter envelope, Lfo, ramp), and its source (preset as is, preset with overrides, or built from an engine) with the reason. Plan your own settings for the lead, the bass and one signature texture; supporting parts may stay on presets.
3. **Derive key, tempo, progression and instruments from the brief**, not from the starter below or from an example song. The starter shows syntax and file structure only.

---

## 2. Canonical Starter Composition (Soulful Deep House, `stdlib` + Custom Synth)

This concise 122 BPM deep-house track blends `stdlib` instruments and FX tone shapers with a custom `ModalSynth` bell counter-melody, breathing ADSR envelopes, velocity contrast, filter automation, and a single-stage `#transparent` `MasterBus`. It passes `tona-fmt --check` and Studio Grade analysis (`0` warnings, limiter load `< 1.0 dB`):

```tona
use "stdlib/drums/kits.tona"
use "stdlib/fx/tone_shapers.tona"
use "stdlib/instruments/bass.tona"
use "stdlib/instruments/keys.tona"
use "stdlib/instruments/strings.tona"

bpm: 122
root: F2
scale: #minor
swing: 0.16
kit: #club_drum_kit

// Blend stdlib instruments with a custom from-scratch modal chime voice
hat_c = hat_c.chorus(0.6hz, depth: 0.42, mix: 0.36).width(1.35)

bass = DeepHouseBass(cutoff: 820hz, gain: 0.56).bass_punch_strip().mono_maker(120hz)
keys = TinePiano(cutoff: 3.8khz, gain: 0.78).hpf(240hz).chorus(#ensemble, warmth: 0.4, mix: 0.42)
pad  = StringMachine(cutoff: 7.2khz, slop: 0.22, gain: 0.68).hpf(320hz).vintage_phaser(mix: 0.28)
chime = ModalSynth(material: 0.25, damp: 0.32, brightness: 0.72, structure: 0.18, gain: 0.42)
    .hpf(420hz)
    .tape_echo_space(time: 3/16, feedback: 0.34, mix: 0.32)

drums = Bus(kick, snare, hat_c, hat_o)
    .drum_bus_glue()
space = Bus()
    .reverb(mode: #plate, decay: 1.9s, er_level: 0.36, width: 1.35, mix: 1)
master = MasterBus(preset: #transparent, limiter_ceiling: -1.2db)

kick.duck(bass, keys, pad, amount: 0.42, release: 85ms)

mix {
    drums   -1db
    bass    -2.5db
    keys    -3.5db  pan: -0.22  space: -11db
    pad     -6db    pan: 0.22   space: -9db
    chime   -7.5db  pan: 0.15   space: -8db
    space   -7.5db
}

#groove 4bars {
    harmony [Fm9:1bar Dbmaj7:1bar Bbm9:1bar C7:1bar]
    kick.four()
    snare.backbeat()
    hat_c   [x o x o  x o x o  x o x o  x o X o]
    hat_o   [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    bass.follow(harmony, [1@0.92 ~ _ 1@0.76  _ _ 3@0.72 _  5@0.84 ~ _ 5@0.7  _ _ 7@0.74 _])
    keys    harmony
    pad     harmony
    chime   [ _ _ C5@0.58 _  Ab4@0.48 _ _ _  _ _ G4@0.5   _  F4@0.44  _ _ _
            | _ _ F5@0.62 _  C5@0.5   _ _ _  _ _ Ab4@0.48 _  F4@0.42  _ _ _
            | _ _ C5@0.58 _  Ab4@0.48 _ _ _  _ _ F4@0.46  _  Db4@0.42 _ _ _
            | _ _ E5@0.6  _  C5@0.5   _ _ _  _ _ Bb4@0.5  _  G4@0.46  _ _ _ ]
}

#break 2bars {
    harmony [Fm9:1bar Dbmaj7:1bar]
    hat_c   [_ _ o _  _ _ o _  _ _ o _  _ _ x o]
    keys    harmony
    pad     harmony
    chime   [_ _ Ab4@0.44 _  C5@0.54 _ _ _  _ _ G4@0.45 _  F4@0.42 _ _ _]
    keys.cutoff 1.4khz -> 3.8khz over 2bars
    last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.22 -> 0.72)
    }
}

#lift 4bars {
    harmony [Fm9:1bar Dbmaj7:1bar Bbm9:1bar C7:1bar]
    kick.four()
    snare.backbeat()
    hat_c   [X o x o  x o X o  x o x o  x o X o]
    hat_o   [_ _ x _  _ _ x _  _ _ x _  _ _ X _]
    bass.follow(
        harmony,
        [1@0.95 ~ _ 1@0.78  _ 3@0.74 5@0.86 _  1@0.88 ~ _ 5@0.76  _ _ 7@0.78 5@0.72],
    )
    keys    harmony
    pad     harmony
    chime   [ C5@0.66  _ Ab4@0.52 _  G4@0.48  _ F4@0.5  _  _ _ Eb5@0.65 _  C5@0.52  _ _ _
            | F5@0.68  _ C5@0.54  _  Ab4@0.5  _ _       _  _ _ Eb5@0.62 _  C5@0.5   _ _ _
            | Db5@0.64 _ C5@0.52  _  Ab4@0.48 _ F4@0.5  _  _ _ Bb4@0.56 _  Ab4@0.48 _ _ _
            | G4@0.56  _ Bb4@0.62 _  C5@0.68  _ E5@0.72 _  _ _ C5@0.58  _  G4@0.5   _ _ _ ]
}

song {
    #groove
    #break
    #lift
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
- **Modifier attachment order (no internal spaces):** `:dur` (`:2`, `:1bar`, or fractional `:1/4`, `:1/8`, `:1/16`), `@vel` (`@0.8`), `?prob` (`?0.7`, `?fill`), `*repeat` (`*4`), `->glide` (`C2->Eb2`), `(param: val)` per-step parameter lock.
- **Song timeline (`song { }`):** positions are 1-based `bar.beat` (omitting positions plays rows back-to-back). Supports section repeat `#drop x2`, per-track clips `bass 13 #drop from: 2beats dur: 8bars`, mute gaps `pad 21 _`, `meter` lane, and automation lanes `bass.cutoff 13: 380hz 21: 1.8khz`.
- **Ramps & curves:** `#smooth` (default cubic), `#lin`, `#exp`, `#step` (plus `#log`/`#sine` on section ramps).

### Global Directives

| Directive    | Example                  | Notes                                                                                                                                                                            |
| :----------- | :----------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `bpm:`       | `bpm: 128`               | Initial tempo in beats per minute (default `120`)                                                                                                                                |
| `meter:`     | `meter: 4/4`             | Time signature (`4/4`, `3/4`, `7/8`, `11/16`)                                                                                                                                    |
| `root:`      | `root: C3`               | Global key center                                                                                                                                                                |
| `scale:`     | `scale: #minor`          | `#major`, `#minor`, `#dorian`, `#phrygian`, `#lydian`, `#blues`, …                                                                                                               |
| `groove:`    | `groove: #vintage_swing` | `#straight`, `#vintage_swing`, `#shuffle`, `#funk`, `#dilla`, …                                                                                                                  |
| `swing:`     | `swing: 0.14`            | Offbeat 16th-note delay (`0..1`; `swing * 2/3` of a step)                                                                                                                        |
| `kit:`       | `kit: #club_drum_kit`    | Loads a full drum kit or genre kit after importing its stdlib file                                                                                                               |
| `mastering:` | `mastering: #vaporwave`  | Gate profile for `--analyze` (`#club #lofi #ambient #techno #house #dub #hip_hop #cinematic #pop` …); `#raw` bypasses master dynamics; explicit `MasterBus(preset:)` always wins |
| `seed:`      | `seed: 42`               | Deterministic PRNG seed for probability (`?p`), `.humanize()`, `slop`                                                                                                            |

---

## 4. Embedded `stdlib/` Palette

All `stdlib/` modules are embedded inside `tonalang` — import only the files whose presets you instantiate:

- **Drum kits (`stdlib/drums/kits.tona`):** `#sub_boom_kit`, `#club_drum_kit`, `#gated_drum_kit`, `#studio_kit`, `#jazz_kit`, `#dusty_kit`, `#vintage_rhythm_box`, `#modular_pop_kit`, `#cinematic_hybrid_kit`.
- **Genre kits (`stdlib/kits/genres.tona`):** `#lofi`, `#techno`, `#trap`, `#dnb`, `#house`, `#synthwave`, `#ambient`, `#cyber_electro`, `#jazz`, `#orchestral`, `#rock`, `#pop`.
- **Bass (`stdlib/instruments/bass.tona`):** `SubBass`, `UprightBass`, `FingerBass`, `PickedBass`, `AcidBass`, `Reese`, `LadderBass`, `FmBass`, `DeepHouseBass`, `PulseSequencerBass`, `WarmPulseBass`, `RiddimSpringBass`, `SequencerOstinatoBass`, `ModularPunchBass`, `PalmMutedBass`.
- **Keys (`stdlib/instruments/keys.tona`):** `GrandPiano`, `PopPiano`, `TinePiano`, `ReedPiano`, `FmPiano`, `Organ`, `CathedralOrgan`, `Clavinet`, `Accordion`, `DeepHouseChords`, `DubChordThrow`, …
- **Pads (`stdlib/instruments/pads.tona`):** `WarmPad`, `AnalogPad`, `GlassPad`, `ChoirPad`, `SweepPad`, `DarkPad`, `PolyEnsemblePad`, `SoulVocalOoh`, `GranularCloudPad`, `VelvetChoir`, `AngelicChoir`, `CosmicWindPad`, `MajesticBrassPad`, `TriadEnsemblePad`, `WarmUnisonPad`.
- **Strings (`stdlib/instruments/strings.tona`):** `Strings`, `StringStabs`, `Pizzicato`, `SoloCello`, `StringMachine`, `PhaserStringEnsemble`.
- **Leads (`stdlib/instruments/leads.tona`):** `SingingLead`, `SupersawLead`, `SquareLead`, `WhistleLead`, `GritLead`, `WavetableLead`, `FormantTalkLead`, `DeepHouseMotifLead`, `ModularPhaserLead`, `StaccatoCounterLead`, `TouchFilterLead`, `VintageUnisonLead`.
- **Guitars (`stdlib/instruments/guitars.tona`):** `CleanElectricGuitar`, `CrunchRhythmGuitar`, `PowerChordGuitar`, `MutedFunkGuitar`, `PopLeadGuitar`, `ArchtopJazzGuitar`.
- **Plucks (`stdlib/instruments/plucks.tona`):** `AcousticGuitar`, `Harp`, `SynthPluck`, `NylonPluck`, `StaccatoLadderPluck`.
- **Mallets (`stdlib/instruments/mallets.tona`):** `Vibraphone`, `Marimba`, `Glockenspiel`, `Bell`, `MusicBox`, `Kalimba`, `OrchestralTimpani`, `GlassBowls`, `ConcertMarimba`, `TubularBells`, `KettleDrum`, `TonaMallet`.
- **Brass & Winds (`stdlib/instruments/brass_winds.tona`):** `Brass`, `SynthBrass`, `ExpressiveBrassLead`, `Saxophone`, `Flute`.
- **FX Chains (`stdlib/fx/tone_shapers.tona`):** `silk_vocal_strip`, `dream_vocal_space`, `drum_bus_glue`, `sub_kick_sculpt`, `bass_punch_strip`, `lead_space_strip`, `ensemble_pad_strip`, `tape_echo_space`, `vintage_phaser`, `vintage_analog_glue`, `analog_bass_strip`, `spatial_chorus`, `overdrive_amp`, `dub`, `cassette`, `vinyl`, `warm`, `lofi`, `air`, `sub_boost`, `telephone`, `radio`, `underwater`, `acid_squelch`.
- **Fills (`stdlib/patterns/fills.tona`):** `fill_snare`, `fill_ratchet`, `fill_break`, `roll16`, `roll32`.

```tona
use "stdlib/drums/kits.tona"

kit: #club_drum_kit
```

---

## 5. Expressive DSP, Vocals, Macros & Live Blocks

### Chained Analog & Spatial FX

```tona
warm_lead = PolySynth(voices: 6, waveform: #saw, cutoff: 2.4khz, slop: 0.22)
    .tape(drive: 0.32, head_bump: 0.25, flutter: 0.002, mix: 0.45)
    .chorus(mode: #ensemble, warmth: 0.4, mix: 0.3)
    .reverb(mode: #plate, decay: 1.8s, er_level: 0.35, mix: 0.22)
```

Key DSP parameters supported across `tonband`:

- **`PolySynth`:** `slop` (analog per-voice drift), `osc_sync`, `fm_amount`, `unison`, `detune`, `spread`, `filter_type` (`#ladder24`, `#diode`, `#sallen_key_lp`, `#svf`, `#morph`).
- **`Drum`:** `analog_drift` (micro pitch/filter/level drift per hit), `choke` group integer.
- **`Chorus`:** `mode: #classic | #ensemble | #dimension`, `warmth`.
- **`TapeEffect`:** `head_bump` (~75 Hz contour), continuous auto-gain `drive`, `flutter` / `flutter_rate`.
- **`Reverb`:** `mode: #hall | #room | #plate | #gated`, `decay: 1.8s` (`rt60`), `size`, `er_level`.
- **Physical & neural engines:** `Waveguide` (plucked/bowed strings), `ModalSynth` (marimba/vibes/bells), `Wavetable`, `Additive` (drawbar organ/choir), `Fm` (4-op phase modulation), `NeuralAmp` (pure-Rust `.nam` v0.5–v0.7 amp/cab modeling supporting `WaveNet` A1/A2, `LSTM`, `ConvNet`, `Linear`, `Slimmable`, and `Sequential`; chain inline via `.nam("assets/models/warm_tube_clean.nam", drive: 4db, oversample: #2x)` — gain/gate/tone params are in dB, `oversample: #1x | #2x | #4x | #8x`, `quality: 0..1` for slimmable captures; bundled `MIT OR Apache-2.0` models in `assets/models/`: `studio_cab_lowpass.nam`, `warm_tube_clean.nam`, `smooth_overdrive_lstm.nam`, `adaptive_crunch_slimmable.nam`).

### Sung Vocals (`Voice` + Syllable Lyrics)

Syllables hyphenated with `-` align 1:1 to pitched note events (`_` rests do not consume a syllable):

```tona
vox = Voice(vibrato: 0.14, breath: 0.04, gain: 0.78)
    .hpf(110hz)
    .reverb(mode: #plate, decay: 1.6s, mix: 0.24)

#verse 1bar {
    vox [C4:3 Eb4:2 F4:2 Eb4:3 C4:6]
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

### Samples, Timeline `Audio()` Clips & Project Bundles

- **Chopping/kits:** `breakbeat = Sample("drum_break_120bpm.wav").slice(16)` (supports slice playback, pitch shifting, and time-stretch warping; see `skills/sampler_and_slicing/SKILL.md`).
- **Linear audio clips:** declare an `Audio()` track (`vocals = Audio()`) and place clips directly inside `song { }` with optional `from:`, `dur:`, `pitch:`, `warp: #beats | #complex_pro | #off`, `bpm:`, `reverse`, `fade_in:`, and `fade_out:`.
- **Multi-file workspaces & bundles (`SPEC.md` §21):** `tona-render` accepts a single `.tona` file, a modular project directory (`main.tona`, `tracks/*.tona`, `project.json`, `samples/*`, `models/*.nam`, `patches/*.tonarack.json`), a `.zip` archive, or a seekable `.tona` v3 bundle (with auto-stamped `audio_lock` and optional 24-bit FLAC frozen stems under `frozen/<track>.flac`).

---

## 6. CLI Tools Reference

```bash
# Format in-place / check / auto-migrate deprecated spellings
tona-fmt --check song.tona
tona-fmt --fix song.tona

# Render audio + spectral/hygiene/limiter-load report (plus JSON & reference comparison)
tona-render song.tona -o /tmp/song.wav --analyze --analyze-json /tmp/analysis.json
tona-render song.tona -o /tmp/song.wav --analyze --target vaporwave   # gate profile override (else from mastering:)
tona-render song.tona -o /tmp/song.flac -b 24 -s 48000 --target-lufs -14
tona-render song.tona -o /tmp/song.wav --compare-reference /tmp/ref.wav --auto-align --compare-json /tmp/compare.json

# Per-section arc, mute-one part balance, solo LUFS/corr, PNG charts, excerpts
tona-render song.tona --listen /tmp/listen_song

# Render chapter slice with warm reverb/delay tail pre-roll
tona-render song.tona --start-beat 32 --end-beat 64 --warm-tail-beats 4 -o /tmp/drop.wav

# Export stems / individual instruments / melody / solo tracks
tona-render song.tona --stems /tmp/stems
tona-render song.tona --export-instruments /tmp/instruments
tona-render song.tona --solo kick,bass -o /tmp/lowend.wav

# Export / flatten multi-file project trees & portable .tona v3 bundles (SPEC.md §21)
tona-render song.tona --export-tree /tmp/project_dir
tona-render song.tona --export-tree-zip /tmp/project.zip
tona-render song.tona --export-bundle /tmp/project.tona --freeze-nonportable
tona-render song.tona --export-bundle /tmp/project.tona --freeze vox,lead
tona-render /tmp/project.tona --join-script /tmp/flat.tona

# Host capability checks, missing-asset policy, audio lock & neural vocal models
tona-render song.tona --capabilities
tona-render song.tona --missing error --strict
tona-render song.tona --lock-audio-json /tmp/audio.lock.json
tona-render song.tona --check-lock /tmp/audio.lock.json
tona-render --list-models
tona-render song.tona --pull-models        # or --offline to disable downloads

# Built-in presets (14 total)
tona-render --list-presets
tona-render --preset concrete_monolith -o /tmp/concrete_monolith.wav --analyze

# Multi-threaded stem metering, mastering gate & reference comparison
tona-measure song.tona

# Serve the Web DAW + HTTP/WS collaboration API (requires --features server)
# Binds 127.0.0.1:3000 by default; non-loopback binds require --auth-token or --unsafe-no-auth
cargo run --release -p tonalang --features server --bin tona-server -- \
  --port 3001 --storage-dir /tmp/tona-data --cors-origin http://127.0.0.1:3001 --lan-sync
```

---

## 7. Mixing Rules & Graph Lints (`E001` / `W001`–`W015`)

Keep every script free of static mix warnings and hidden limiter crunch:

| Code   | Defect                                  | Fix                                                                              |
| :----- | :-------------------------------------- | :------------------------------------------------------------------------------- |
| `E001` | Audio feedback loop                     | Insert a delay buffer or remove the cyclic wire                                  |
| `W001` | Sub-audible low-pass cutoff (`<= 40hz`) | Use `.hpf(...)` for rumble carving or raise `.lpf(...)` cutoff above `250hz`     |
| `W002` | Unkeyed sidechain compression (source)  | Route trigger to `comp.sidechain` or use `kick.duck(target, amount: ...)`        |
| `W003` | Unrouted legacy `let` instrument node   | Use top-level `track = Synth(...)` with `mix { ... }` or `track -> out`          |
| `W008` | Unkeyed sidechain (graph)               | Use `kick.duck(bass, ...)` or feed `.sidechain` instead of main audio port       |
| `W009` | Low-pass named `hpf` at ~20 Hz          | Use `HighPass` / `.hpf(...)` instead of `LadderFilter`                           |
| `W010` | Dangling FX node                        | Connect the node into a bus or master, or delete it                              |
| `W011` | `HostCapabilityUnavailable`             | Install missing neural model/plugin, pass `--freeze-nonportable`, or `--missing` |
| `W012` | Serial brickwall limiters (`>= 2`)      | Remove inline `.limiter(...)` / `TruePeakMaximizer`; keep one `MasterBus`        |
| `W013` | Stacked `2.5–3.3 kHz` notches           | Fix bright/harsh source timbre instead of cutting `>= 3` notches                 |
| `W014` | Bus/master `StereoImager > 1.65`        | Keep bus/master `width <= 1.65` to avoid mono fold-down cancellation             |
| `W015` | Double mastering into `MasterBus`       | Use single-stage `master = MasterBus(preset: #transparent)`                      |

Keep `AudioAnalyzer::measure_limiter_load_db` below **`3.0 dB`**, true peak `<= -1.0 dBTP` (streaming) or `<= -0.5 dBTP` (club), bass mono below `120 Hz` (`.mono_maker(120hz)`), and never ramp a filter `cutoff` that an `Lfo` already modulates (stack a separate `.lpf(...)` for macro sweeps).

---

## 8. Embedding in Rust, Node.js, & Browser (`AudioWorklet`)

### Rust (`tonalang` crate, dual `MIT OR Apache-2.0`)

Default `tonalang` enables pure-Rust WAV, lossless FLAC, Ogg, and PNG output with **zero** copyleft dependencies (`mp3` is opt-in pure-Rust `rusty_mp3` under `Apache-2.0`; `server` adds `axum`/`tokio`; `flm` adds neural vocals):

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

For a new song read `sound_design`, `drum_programming` and `genre_sound_engineering` before drafting (see §1). Load the others when the task reaches their subsystem:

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

| Mistake                                             | Canonical Fix                                                                                 |
| :-------------------------------------------------- | :-------------------------------------------------------------------------------------------- |
| Dotted units (`220.ms`, `380.hz`, `-2.db`)          | Suffix units (`220ms`, `380hz`, `-2db`)                                                       |
| `.` rests or `-` ties in step arrays                | Use `_` for rests and `~` for ties                                                            |
| Quoted note/tag (`"C3"`, `"#minor"`)                | Use bare literals (`C3`, `#minor`)                                                            |
| `VideoOut(preset: #...)`                            | Use `VideoOut(scene: #...)` (per `SPEC.md` §15)                                               |
| Inline track/bus `Limiter` (`W012`/`W015`)          | Single `master = MasterBus(preset: #transparent)` at the end                                  |
| Deprecated trademark drum/key/groove tags           | Use descriptive canonical tags (`#tine_piano`, `#vintage_swing`)                              |
| Legacy kwargs on `ModalSynth`/`Waveguide`           | Verify parameters with `tona-render` or `docs/modules/*.md`                                   |
| Chords sent to a monophonic `voices: 1`             | Increase `voices:` (e.g. `6`–`12`) and keep mono `spread: 0` on bass                          |
| Ramping an `Lfo`-modulated cutoff                   | Chain a separate `.lpf(cutoff: ...)` for automation sweeps                                    |
| `b3`/`b7` in `bass.follow(harmony, [...])`          | Use chord-adaptive `3`/`7` (`b3`/`b7` force minor intervals on maj7)                          |
| Naming a track `solo`                               | Reserved inside `mix { }` (`SoloInMixBlock`); use e.g. `lead_solo`                            |
| Adding `.saturate(...)` without re-trim             | Saturation adds several dB of RMS; re-check fader via `--listen`                              |
| `pitch: -12` on a `PolySynth` preset                | `pitch` is a frequency ratio there; write `pitch: -12semitones` or `0.5` (`ClampedParameter`) |
| `oversample: 2`                                     | `oversample` is an on/off switch; write `1` (`ClampedParameter`)                              |
| `riff.vel()`, `riff.fast(2, 4)`, `riff.vel(amt: 1)` | Transforms read only their listed arguments (`UnreadTransformArgument`, `SPEC.md` §6)         |
| `Lfo` declared without a cable                      | Add `wob * 300hz -> bass.cutoff` or remove it (`UnusedModulator`)                             |
| `@v` on every note of a melody                      | Use a lane: `riff.vel([1 0.5 0.7 0.5])`; keep `@v` for exceptions                             |
| A new layer that changes nothing                    | Mute its `mix` row and compare `--analyze`; a silent or masked layer shows no difference      |
| Stacking FX on a stock preset                       | Read the preset in `crates/tonalang/stdlib/instruments/` first; many already carry FX         |
| `transition: #riser` / `#glitch` on a section       | Adds extra default-kit tracks to the mix; check the `--listen` part table afterwards          |

---

## 11. Before Delivery: Was Every Choice Deliberate?

Loudness and hygiene meters cannot tell whether a song is interesting. Answer these from the source before calling it done. They are questions, not quotas: songs differ, a sparse piece with no modulation can pass, and a busy one where nothing was decided cannot.

1. **Parts**: for each pitched part, can you state its role and say why its envelope and filter settings are what they are (including "the preset's values suit it")?
2. **Identity**: are the lead, the bass and one signature texture shaped for this song, or left at defaults?
3. **Motion**: in each section, does something change over time (a ramp, an Lfo, a macro, step locks, dynamics, a part entering or leaving), or is stillness the intent?
4. **Repeats**: when a section returns, what is different?
5. **Sameness**: does the song share its key, tempo, progression, instrument list or form with the starter, an example, or the last song you wrote? If so, go back to the brief.
6. **Listening**: has anything heard it? Read the `tona-render --listen` findings (flat arc, flat dynamics, buried lead) and run `scripts/listen_critic.py` when a backend exists. If nothing listened, say so when you deliver.
