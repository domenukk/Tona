---
name: sound_design
description: "Design instrument patches in Tona: choose envelope and filter settings from a part's role, shape tone with filter envelopes, velocity and key tracking, add movement with Lfo cables, macros, step locks and ramps, build patches from PolySynth, Synth, Fm, Waveguide, ModalSynth and NeuralAmp (.nam), and customise stock presets. Use when crafting or tuning a timbre, ADSR or filter envelope, wobble or modulation, unison, or amp-modeling chain, or when a song sounds static or preset-like. Don't use for drum synthesis and grooves (use drum_programming), PCM sample slicing (use sampler_and_slicing), or song-level mixing and mastering (use mixing_and_routing or audio_mastering)."
---

# Synthesizer Sound Design & Timbre Architecture

This skill covers sound design in Tona: what each engine does, how to set envelopes and filters for the job a part has, how to make a patch move, and how to adapt a stock preset.

Every number here is a starting point. Songs differ, so the aim is that each envelope, filter and modulation choice was made on purpose for this song, not that every patch uses every device.

---

## 1. Synthesizer Architectures in Tona

### 1. `PolySynth` (Subtractive & Modeled Multi-Voice Engine)

The primary polyphonic synthesizer in Tona (`Saw()`, `Pulse()`, `Sine()`, and `Triangle()` are shorthands for `PolySynth` with that waveform). Provides polyphony, unison stacking, stereo spread, dual-oscillator blending, and zero-delay feedback (ZDF) filters:

```tona
lead = PolySynth(
    voices: 8,
    waveform: #saw,
    waveform_secondary: #pulse,
    osc_mix: 0.25,
    unison: 0.85,
    detune: 0.22,
    spread: 0.9,
    cutoff: 3.5khz,
    res: 0.4,
    filter_type: #ladder24,
    attack: 5ms,
    decay: 250ms,
    sustain: 0.7,
    release: 180ms,
)
```

#### Waveform Options (`waveform:`)

- `#saw`: Bright, harmonic-rich sawtooth with PolyBLEP anti-aliasing.
- `#square`: Hollow odd-harmonic square wave.
- `#pulse`: Asymmetric pulse wave with controllable `timbre` (pulse width).
- `#triangle`: Soft fundamental with gentle odd harmonics.
- `#sine`: Pure fundamental with zero harmonic overtone.
- `#supersaw`: Stacked multi-phase saws for anthem leads.
- `#pad` / `#tine` / `#epiano` / `#piano` / `#strings` / `#horns` / `#choir` / `#pluck`: Modeled ensemble, key, and sustained voices.

#### Filter Topologies (`filter_type:`)

- `#ladder` / `#ladder24`: 4-pole 24 dB/oct transistor ladder with smooth nonlinear drive and warm low end (`#ladder12` and `#ladder18` select intermediate slopes).
- `#diode`: 4-pole diode ladder filter with biting acid resonance.
- `#sallen_key` / `#sallen_key_lp` / `#sallen_key_hp`: Nonlinear dual-transistor Sallen-Key low-pass and high-pass topologies with gritty self-oscillation.
- `#svf` / `#morph`: Clean 2-pole zero-delay feedback state-variable and continuous-morph filters.

---

### 2. `Fm` (4-Operator Phase Modulation Matrix)

Phase-modulation synthesis for metallic bells, digital basses, electric pianos, and vocal growls:

```tona
fm_bell = Fm(
    algo: 1,
    op1_ratio: 1,
    op2_ratio: 2.756,
    op3_ratio: 5.404,
    op4_ratio: 8.93,
    index: 2.5,
    feedback: 0.15,
    attack: 2ms,
    decay: 1.2s,
)
```

---

### 3. `Modal` / `ModalSynth` (Physical Resonator Bank)

Models struck or plucked physical resonators:

```tona
metal_chime = ModalSynth(material: 0, damp: 0.35, brightness: 0.75, structure: 0.2, gain: 0.85)
```

---

### 4. `Waveguide` (Physical Acoustic Modeling)

Karplus-Strong waveguide modeling for plucked strings and resonant tubes:

```tona
acoustic_pluck = Waveguide(tension: 0.85, damp: 0.25, body_size: 0.6, tone: 0.7)
```

---

### 5. `NeuralAmp` (Pure-Rust `.nam` v0.5–v0.7 Amp & Cabinet Modeling)

Chain `.nam(...)` (or standalone `NeuralAmp("models/amp.nam", ...)`) onto any generator or bus for `WaveNet` A1/A2, `LSTM`, `ConvNet`, `Linear`, `Slimmable`, and `Sequential` neural amp/cabinet capture profiles. Bundled `MIT OR Apache-2.0` reference models live under `assets/models/` (`studio_cab_lowpass.nam`, `warm_tube_clean.nam`, `smooth_overdrive_lstm.nam`, `adaptive_crunch_slimmable.nam`):

- Gain, gate, and 3-band tone stack are all in **dB**: `drive:` (`input_gain`, `-24..=24db`), `gain:` (`output_gain`), `gate:` (`-100db` disables), `bass:`/`low:`, `mid:`, `treble:`/`high:`, plus `oversample: #1x | #2x | #4x | #8x`, `stereo_mode: #mono | #dual_mono`, `quality:` (`0..1`, `0=Lite` / `1=Full` for slimmable models), `normalize:`, `calibrate:`, `dc_block:`, and `mix:`.
- Place `.nam(...)` before spatial/time FX (`.delay(...)`, `.reverb(...)`) and keep a `MonoMaker` downstream when processing low bass tracks. See `docs/modules/neural_amp.md`.

---

## 2. Design From the Part's Role

Decide what the part does in the arrangement first, then write the envelope and filter numbers that follow from it. Tempo, register and the other parts change the right values; adjust them deliberately.

| Role                      | Amp attack  | Amp decay / sustain      | Release     | Filter movement that fits                                  |
| :------------------------ | :---------- | :----------------------- | :---------- | :--------------------------------------------------------- |
| Pluck, clav, mallet       | `1–5ms`     | `80–300ms` / `0–0.2`     | `40–120ms`  | Envelope with a fast decay (`60–150ms`), `18–36` semitones |
| Keys (tine, reed, piano)  | `2–10ms`    | `0.6–1.5s` / `0.1–0.4`   | `200–400ms` | Envelope with a medium decay plus `vel_to_cutoff`          |
| Finger or picked bass     | `2–6ms`     | `150–350ms` / `0.4–0.6`  | `50–100ms`  | Small envelope (`12–24` semitones) plus `vel_to_cutoff`    |
| Sustained synth bass      | `2–10ms`    | `200–500ms` / `0.6–0.8`  | `60–120ms`  | Lfo cable, section ramp or step locks                      |
| Brass, reed, bowed string | `20–80ms`   | `200–400ms` / `0.7–0.9`  | `100–200ms` | Envelope with a slow attack (`40–100ms`): tone opens late  |
| Pad, string bed           | `150–600ms` | `1–2s` / `0.7–0.9`       | `0.8–2s`    | Slow envelope, or one ramp across the section              |
| Lead                      | `3–20ms`    | `150–300ms` / `0.6–0.85` | `80–200ms`  | `vel_to_cutoff`, delayed vibrato, `glide`                  |

Two checks keep parts from smearing or clicking:

- **Release fits the gap to the next note.** One 16th note lasts `15 / bpm` seconds (`125ms` at 120 BPM, `144ms` at 104 BPM). A release longer than the gap turns a riff into a wash.
- **Fix sharp transients at the envelope first.** When the analyzer reports clicks or `PEAKY TRANSIENTS` for a bright part, raise its `attack` to `3–5ms` before adding compression; the note keeps its edge and the spike goes away.

---

## 3. Filter Envelope, Velocity and Key Tracking

A static `cutoff` gives every note the same tone. On `PolySynth` and its shorthands (`Saw`, `Pulse`, `Sine`, `Triangle`) the filter has its own envelope and velocity routing:

```tona
bass = Saw(
    voices: 1,
    cutoff: 300hz,
    res: 0.3,
    filter_env_amount: 36,
    filter_attack: 2ms,
    filter_decay: 180ms,
    filter_sustain: 0.1,
    vel_to_cutoff: 18,
)
```

- `cutoff` is where the filter rests; `filter_env_amount` is how many semitones the envelope opens it at its peak (negative values close it).
- `filter_attack`, `filter_hold`, `filter_decay`, `filter_sustain`, `filter_release` shape that envelope; `filter_decay_curve` (`-1..1`) bends the decay.
- `vel_to_cutoff` adds semitones of cutoff at full velocity, so accents are brighter as well as louder; `vel_to_filter_env` scales the envelope depth with velocity instead.
- `filter_keytrack` (`0..1`) moves the cutoff with pitch around C4. It keeps a lead or keys part evenly bright across octaves; on a bass below C4 it darkens the tone.

Measured on a one-voice saw bass at `cutoff: 300hz`: the envelope above raised the spectral centroid from 139 Hz to 284 Hz, and `vel_to_cutoff: 30` on its own raised it to 274 Hz. Check your own patch the same way with `tona-render song.tona --solo bass --analyze`.

---

## 4. Movement: Modulators, Macros, Step Locks and Ramps

| Device           | Written as                                                        | Good for                                             |
| :--------------- | :---------------------------------------------------------------- | :--------------------------------------------------- |
| Shared Lfo       | `wob = Lfo(rate: 1/8)` then `wob * 300hz -> bass.cutoff`          | Rhythmic wobble; depth is in the target's units      |
| Inline Lfo       | `Saw(cutoff: 500hz + Lfo(2hz) * 300hz)`                           | One slow drift that belongs to a single patch        |
| Rate per section | `wob.rate = 1/16` or `wob.rate [1/8 1/16]` inside a section       | Changing the wobble speed between or within sections |
| Macro            | `macro energy = 0.2 { keys.cutoff: 600hz..5khz }`                 | One arc that moves several parameters together       |
| Step lock        | `B4(cutoff: 3khz)` inside a pattern                               | Accenting single notes                               |
| Section ramp     | `bass.cutoff 300hz -> 3khz`                                       | Builds and fades over a section                      |
| Per-note         | `vibrato_rate`, `vibrato_depth`, `vibrato_delay`, `glide`, `slop` | Expression that restarts with every note             |

```tona
macro energy = 0.2 {
    keys.cutoff: 600hz..5khz
    keys.res: 0.1..0.45
}

bass = Saw(voices: 1, cutoff: 500hz, res: 0.3)
keys = Pulse(voices: 6, timbre: 0.3, cutoff: 900hz)
wob  = Lfo(rate: 1/8, shape: #triangle)

wob * 300hz -> bass.cutoff

#verse 2bars {
    bass [E2 ~ ~ ~  ~ ~ G2 ~  A2 ~ ~ ~  ~ ~ B2 ~] * 2
    keys [E4 _ G4 _  B4(cutoff: 3khz) _ G4 _  E4 _ G4 _  D5(cutoff: 4khz) _ B4 _] * 2
}

#lift 2bars {
    bass   [E2 ~ ~ ~  ~ ~ G2 ~  A2 ~ ~ ~  ~ ~ B2 ~] * 2
    keys   [E4 _ G4 _  B4 _ G4 _  E4 _ G4 _  D5 _ B4 _] * 2
    wob.rate = 1/16
    energy 0.2 -> 0.9
}

song {
    #verse
    #lift
}
```

- A declared `Lfo` with no cable does nothing; the compiler reports it as `UnusedModulator`.
- Do not ramp a cutoff that an `Lfo` already drives. Put the ramp on a chained `.lpf(...)` stage or on a macro that targets another parameter.
- Rates accept note divisions (`1/8`, `1/16`, `1/8t`) or `hz`. A division follows `bpm:`.

---

## 5. Timbre Design Recipes

### Recipe 1: 16-Voice Unison Supersaw Lead (Anthem / Trance)

- **Goal**: Wide unison lead that cuts through a dense mix without mono cancellation.
- **Architecture**: Dual `#saw` + `#pulse` oscillators, controlled detune, fast attack, and diode filter saturation:

```tona
anthem_lead = PolySynth(
    voices: 16,
    waveform: #saw,
    waveform_secondary: #pulse,
    osc_mix: 0.2,
    unison: 0.88,
    detune: 0.24,
    spread: 0.92,
    filter_type: #diode,
    cutoff: 4.2khz,
    res: 0.3,
    attack: 4ms,
    decay: 180ms,
    sustain: 0.82,
    release: 120ms,
)
```

### Recipe 2: Electro Growl & Overdrive Bass

- **Goal**: Aggressive monophonic mid-bass with resonant ladder bite and saturation:

```tona
electro_bass = PolySynth(
    voices: 1,
    waveform: #saw,
    unison: 0.65,
    detune: 0.15,
    filter_type: #ladder24,
    cutoff: 2.8khz,
    res: 0.68,
    drive: 0.85,
    attack: 2ms,
    decay: 220ms,
    sustain: 0.2,
    release: 60ms,
)
```

### Recipe 3: Club Sub Bass with 2nd Harmonic Warmth

- **Goal**: Deep 40 Hz sub-bass that translates onto laptop and phone speakers via missing-fundamental upper harmonics:

```tona
club_sub = Synth(
    voices: 1,
    waveform: #sine,
    sub_osc: 0.4,
    drive: 0.25,
    cutoff: 320hz,
    filter_type: #ladder24,
    attack: 6ms,
    decay: 650ms,
    sustain: 0.45,
    release: 120ms,
)
    .mono_maker(120hz)
```

### Recipe 4: Atmospheric Evolving Pad Cloud (Ambient / Cinematic)

- **Goal**: Wide, slow-attack pad with smooth ZDF filtering:

```tona
ambient_pad = PolySynth(
    voices: 8,
    waveform: #pad,
    unison: 0.75,
    detune: 0.08,
    spread: 0.85,
    filter_type: #svf,
    cutoff: 1.8khz,
    res: 0.25,
    attack: 450ms,
    decay: 1.2s,
    sustain: 0.85,
    release: 1.5s,
)
```

### Recipe 5: Percussive Keys With a Fast Filter Envelope (Funk, Disco)

- **Goal**: Short, bright chord stabs whose tone closes within a 16th note, with accents that open the filter further:

```tona
clav = Pulse(
    voices: 6,
    timbre: 0.22,
    cutoff: 900hz,
    res: 0.35,
    filter_env_amount: 30,
    filter_decay: 90ms,
    vel_to_cutoff: 18,
    attack: 1ms,
    decay: 260ms,
    sustain: 0.15,
    release: 60ms,
)
    .hpf(160hz)
```

### Recipe 6: Section Brass With a Late-Opening Tone

- **Goal**: Sustained chords that start soft and brighten after the attack, with vibrato only on held notes:

```tona
brass = Saw(
    voices: 4,
    cutoff: 500hz,
    res: 0.15,
    filter_env_amount: 28,
    filter_attack: 70ms,
    filter_decay: 400ms,
    filter_sustain: 0.55,
    attack: 35ms,
    decay: 300ms,
    sustain: 0.8,
    release: 140ms,
    unison: 0.3,
    vibrato_rate: 5hz,
    vibrato_depth: 0.12,
    vibrato_delay: 350ms,
)
```

### Recipe 7: Finger-Style Bass That Answers Velocity

- **Goal**: A round bass whose louder notes bite, so a written accent pattern is audible in the tone:

```tona
bass = Saw(
    voices: 1,
    cutoff: 420hz,
    res: 0.2,
    filter_env_amount: 20,
    filter_decay: 120ms,
    vel_to_cutoff: 14,
    attack: 3ms,
    decay: 280ms,
    sustain: 0.5,
    release: 70ms,
)
    .mono_maker(120hz)
```

Recipes 5 to 7 compile cleanly and their envelopes were checked with the analyzer (spectral centroid and level), not by ear. Audition them in your mix and retune.

---

## 6. Customising a Stock Preset

Stock presets are complete patches: most already set an amp envelope, a filter envelope, velocity routing and sometimes an effect chain. Read the definition before changing or extending one:

```bash
sed -n '/^preset TinePiano/,/^$/p' crates/tonalang/stdlib/instruments/keys.tona
```

- **Override by name.** Arguments you pass replace the preset's values and everything else stays: `TinePiano(cutoff: 3.2khz, filter_decay: 300ms, release: 200ms)`.
- **Do not stack what is already there.** If the preset chain ends in a chorus or reverb, a second one doubles it. Change the existing stage or use a send.
- **`pitch` is a frequency ratio on `PolySynth` presets.** `0.5` is one octave down. Write an interval when you think in semitones:

```tona
use "stdlib/instruments/bass.tona"

sub = SubBass(pitch: -12semitones, cutoff: 180hz)
```

`SubBass(pitch: -12)` asks for a ratio of -12, which the engine clamps to near silence; the compiler reports it as `ClampedParameter`.

- **Give the lead, the bass and one signature texture your own settings** when the song depends on them. A preset used untouched is fine for a supporting part; decide it, do not default to it.

---

## 7. Best Practices & Gotchas

1. **Avoid Dense Chords on Maximum-Unison Leads**:
   Keep `detune <= 0.09` on polyphonic chord pads for clean intonation, and reserve extreme unison stacking for monophonic lead riffs or bass hooks.
2. **Avoid Automating an LFO-Driven Filter**:
   Do not ramp the same cutoff parameter (`filter.cutoff 400hz -> 4khz over 4bars`) that a fast LFO cable (`lfo * 800hz -> filter.cutoff`) modulates directly; place the macro sweep on a chained `.lpf(...)` stage instead.
3. **Sub-Bass Mono Centering**:
   Sum sub-bass frequencies below 120 Hz to mono (`.mono_maker(120hz)` or `MonoMaker(crossover: 120hz, mono_amount: 1)`) for club and phone mono compatibility.
4. **Confirm a New Layer Is Audible**:
   Mute its `mix { }` row (`sub -2db mute`) and compare `tona-render --analyze` band levels with and without it. A layer that changes nothing is either silent or masked.
5. **Re-Trim After Saturation**:
   `.saturate(0.2–0.35)` adds roughly 3.5 to 4 dB of level. Lower the fader afterwards and check the part again with `--solo`.
6. **Switches Take `0` or `1`**:
   `oversample` on the ladder filter, `.distortion` and `.overdrive` is on or off. `oversample: 2` is clamped to `1` and reported as `ClampedParameter`.
