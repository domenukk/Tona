# Tona Implementation & Audio Engine Bridge Roadmap (`TODO.md`)

This document tracks actionable tasks to align **`tonalang`** with the updated language specification in [`SPEC.md`](SPEC.md) and fully leverage all underlying modules in **`tonband`**.

---

## 1. Implicit `out` & JIT Node Provisioning Runtime

- [x] **Default Terminal `out`**: (validated)
  - Automatically attach all active generator/effect output terminals to `out` (replacing `master`).
  - Eliminated the requirement for explicit `> out` in user scripts.
- [x] **On-The-Fly Sound Generator Provisioning**: (validated)
  - JIT voice allocation when undeclared track identifiers are encountered (`kick`, `snare`, `bass`, `acid`, `lead`, `pad`, `sub`, etc.).
  - Map default names to corresponding `DrumMachineNode`, `PolySynthNode`, or `FmSynthNode` presets.
- [x] **On-The-Fly Effect Splicing**: (validated)
  - Method call evaluator (`.ladder()`, `.tape()`, `.reverb()`, etc.) dynamically allocates DSP nodes and splices them into the active track's serial node graph.
- [x] **Automatic Bus Subgroup Rewiring**: (validated)
  - When `[track1 track2] > bus` is evaluated, automatically detaches `track1` and `track2` from direct `out`, routes them into `bus`, and ensures `bus` routes to `out`.

---

## 2. Complete `tonband` Module Hooks & Method Aliases

Hook up all 130+ modules in `crates/tonband/src/modules/` to `tonalang`:

### A. Sound Generators & Modular Synthesizers

- [x] **`OscillatorNode` (`Osc(...)`, `Oscillator(...)`)**: Modular raw oscillator with `#saw`, `#square`, `#pulse`, `#triangle`, `#sine`. (validated)
- [x] **`NoiseNode` (`Noise(...)`)**: Procedural `#white`, `#pink`, `#brown`, `#crackle` noise generators. (validated)
- [x] **`AdditiveNode` (`Additive(...)`)**: Harmonic additive synthesis node. (validated)
- [x] **`NitroNode` (`Nitro(...)`)**: High-energy analog lead synth. (validated)
- [x] **`HowlerNode` (`Howler(...)`)**: Chaotic feedback-loop noise/texture generator. (validated)
- [x] **`AudioInNode` (`AudioIn(...)`, `Mic(...)`)**: External hardware audio stream input. (validated)
- [x] **`ModalSynthNode` (`ModalSynth(...)`)** & **`WaveguideNode` (`Waveguide(...)`)**: Physical modeling synthesis. (validated)
- [x] **`ResonatorNode` (`Resonator(...)`)**: Tuned resonant bandpass filter bank. (validated)

### B. DSP Filters & Modulation Effects

- [x] **Ergonomic Filter Aliases**: (validated)
  - `.ladder()` with aliases `.lpf()`, `.hpf()`, `.bpf()`.
  - `.zdf()` with alias `.svf()` (State Variable Filter).
  - `.filter()` (`FilterSelectionNode`).
  - `.dj_filter()`, `.dj_eq()` (`DjFilterNode`, `DjEqNode`).
  - `.spectral()` (`SpectralNode`).
- [x] **Vocal & Pitch Processors**: (validated)
  - `.pitch_lock()` / `.tune()` (`PitchLockNode`).
  - `.vocoder()` (`VocoderNode`).
  - `.pitch_shift()` (`PitchShifterNode`).
  - `.freq_shift()` (`FrequencyShifterNode`).

### C. Space, Reverbs & Immersive Audio

- [x] **`ConvolutionNode` (`.convolution()`, `.cab()`, `.convo()`)**: Impulse response cabinet / hall simulator. (validated)
- [x] **`SpringReverbNode` (`.spring()`)**: Physical spring tank reverb. (validated)
- [x] **Immersive Spatial Nodes**: (validated)
  - `.spatial()` (`AmbisonicsEncodeNode`).
  - `.atmos()` (`AtmosNode`).
  - `.wfs()` (`WavefieldSynthesisNode`).

### D. Dynamics & Mastering Processors

- [x] **`DeEsserNode` (`.de_ess()`, `.de_esser()`)**: Vocal sibilance reduction. (validated)
- [x] **`PunchNode` (`.punch()`)**: Transient punch compressor. (validated)
- [x] **`SaturationNode` (`.saturate()`, `.saturation()`)**: Analog warmth saturation. (validated)
- [x] **Mastering Suite**: `.multiband()`, `.limit()`, `.mono_maker()`, `.stereo_imager()` / `.width()`. (validated)

### E. Hardware Control & External I/O

- [x] **`MidiOutputNode` (`MidiOut(...)`)** & **`MidiCCNode` (`.cc(...)`)**: External hardware MIDI note and CC automation. (validated)
- [x] **`ControlVoltageOutNode` (`CvOut(...)`)** & **`CvGateNode` (`CvGate(...)`)**: Eurorack CV/Gate control signals. (validated)

---

## 3. Pattern Engine & Expressive Music Theory

- [x] **Nested Mini-Notation Subdivisions**: (validated)
  - Support `[1 [1 1] 1 [1 1 1]]` for instant ratchets and proportional rhythmic subdivisions.
- [x] **Scale-Degree Relative Notation**: (validated)
  - Support `track.degrees [1 b3 4 5 b7]` and Roman numerals `[i iv v]` for automatic modal re-harmonization when `root` or `scale` changes.
- [x] **Voice Leading & Chord Inversions**: (validated)
  - Support `.inv(1)`, `.inv(2)`, `.drop2()`, and automatic minimal voice movement `.voice_lead()`.
- [x] **Disambiguate Pattern Operators**: (validated)
  - Formalize pitch glide as `->` or `~>` to avoid collision with top-level DSP routing `>`.
  - Formalize chord cluster notation `<C3 E3 G3>:4`.

---

## 4. Advanced Modular DSP Routing

- [x] **Parallel Signal Splits & Aux Sends**: (validated)
  - Implement `.send(bus, db)` and split/merge routing pipelines.
- [x] **Audio-Rate vs. Control-Rate Modulation Semantics**: (validated)
  - Support continuous LFO modulation (`~>`), envelope follower hooks, and parameter locks.

---

## 5. Resampling & Sample Slicing Engine

- [x] **Static Sub-Graph Bouncing (`resample()`)**: (validated)
  - Wire `resample(subgraph, dur)` to offline audio evaluation and in-memory sample buffers.
- [x] **Live Looper & Slicing (`Looper(...)`, `Sample.slice()`, `Sample.chop()`)**: (validated)
  - Support transient and grid slicing, `.rev`, pitch shifts (`^+7`), and choke groups.

---

## 6. Live Coding Performance & Hot-Swapping

- [x] **Quantized Bar Transitions**: (validated)
  - Enforce atomic audio graph hot-reloading at bar boundaries with smooth voice crossfades.
- [x] **Performance FX Binding**: (validated)
  - Bind `.stutter()`, `.tape_stop()`, `.wash()`, `.fill()`, and `.duck()` directly to runtime event scheduling.

---

## 7. Expressive Language Specification Features & SoundFont Engine

- [x] **Micro-Timing Offsets & Groove Quantization**: (validated)
  - Support `1(+14.ms)`, `1(-8.ms)` and groove presets (`.groove(#sp1200)`, `.groove(#mpc60)`).
- [x] **Stochastic Generative Functions & Combinators**: (validated)
  - Support `choose([A, B, C], [weights])`, `rand(min, max)`, `prob(p, a, b)`, `.sometimes()`, `.often()`, `.rarely()`, `.degrade()`.
- [x] **User-Defined Functions (`fn`) & Custom Synths (`synthdef`)**: (validated)
  - First-class parameterizable helper functions, custom instruments, and lambda closures (`->`).
- [x] **Multisample, SoundFont & SFZ Acoustic Instruments**: (validated)
  - Support `Multisample({ "C1..B2@0..64": "@sample.wav" })`, `SoundFont("@orch.sf2")`, `SFZ("@kit.sfz")`.
- [x] **Per-Section Tempo & Automation**: (validated)
  - Dynamic `tempo_ramp(from, to, dur)` automation targeting transport BPM.
- [x] **Stems & Export Targets**: (validated)
  - Declarative stems export definitions and LUFS / true peak targets.

---

## 8. Phase ML-K — Optimal Single-Dialect Language, `harmony` SSOT, `|` Bar Lines & Lyric-Aligned Offline `ferrisLM` Vocals (`ML.49`–`ML.55`)

- [x] **ML.49: `harmony [...]` timeline as non-sounding single source of truth (`SPEC.md` §7)**: `Statement::Harmony`, `track harmony`, chord-relative `.follow(harmony, [...])`, `.arp(harmony, ...)`, `.pitch_lock(#chord | #scale)` reading `harmony`, `HarmonyIsNotATrack`, and `HarmonyLengthMismatch`. (validated)
- [x] **ML.50: `|` bar lines, `BarLineMisplaced`, one-bar-per-line canonical layout & `ProgressionLoopsInSection` (`SPEC.md` §5.3, §18)**: Lex `|` inside pattern brackets, verify bar durations, warn/error on multi-chord progressions shorter than section without `* N`, and format multi-bar patterns one bar per line. (validated)
- [x] **ML.51: `HarmonicRhythmMismatch` in compiler and `tona-render --listen` (`SPEC.md` §7, §20)**: Detect root-change grid mismatches across pitched parts (`Bass` vs `Harmony`) within a section. (validated)
- [x] **ML.52: `Voice` lyric lines, syllable-to-note alignment (`LyricCountMismatch`), sung-by-construction `#formant` & offline `ferrisLM` (`#flm`) rendering, `vowel:`, `ModelNotInstalled`, & live-pitch `PitchLockNode` (`SPEC.md` §14.4)**. (validated)
- [x] **ML.53: Single-dialect `tona-fmt --fix` rewrites & Appendix B legacy spelling diagnostics (`SPEC.md` §1, §18, Appendix B)**. (validated)
- [x] **ML.54: `track (expression)` content statements for transformed pattern values (`SPEC.md` §6)**. (validated)
- [x] **ML.55: Canonical rewrite & musical verification of `examples/midnight_signal_vocal_anthem.tona` and flipping all `next-tona` fences in `SPEC.md` / `GRAMMAR.md` to `tona`**. (validated)
