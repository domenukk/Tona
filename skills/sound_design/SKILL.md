---
name: sound_design
description: Design synthesizer patches, physical modeling instruments, FM algorithms, and timbres in Tona using PolySynth, Synth, Fm, Waveguide, and ModalSynth.
---

# Synthesizer Sound Design & Timbre Architecture

This skill covers synthesizer sound design in Tona: oscillator architectures, filter topologies, modulation matrices, and canonical patch recipes.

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
metal_chime = ModalSynth(
    material: 0,
    damping: 0.35,
    brightness: 0.75,
    structure: 0.2,
    gain: 0.85,
)
```

---

### 4. `Waveguide` (Physical Acoustic Modeling)

Karplus-Strong waveguide modeling for plucked strings and resonant tubes:

```tona
acoustic_pluck = Waveguide(
    tension: 0.85,
    damping: 0.25,
    body_size: 0.6,
    tone: 0.7,
)
```

---

## 2. Timbre Design Recipes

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

---

## 3. Best Practices & Gotchas

1. **Avoid Dense Chords on Maximum-Unison Leads**:
   Keep `detune <= 0.09` on polyphonic chord pads for clean intonation, and reserve extreme unison stacking for monophonic lead riffs or bass hooks.
2. **Avoid Automating an LFO-Driven Filter**:
   Do not ramp the same cutoff parameter (`filter.cutoff 400hz -> 4khz over 4bars`) that a fast LFO cable (`lfo * 800hz -> filter.cutoff`) modulates directly; place the macro sweep on a chained `.lpf(...)` stage instead.
3. **Sub-Bass Mono Centering**:
   Sum sub-bass frequencies below 120 Hz to mono (`.mono_maker(120hz)` or `MonoMaker(crossover: 120hz, mono_amount: 1)`) for club and phone mono compatibility.
