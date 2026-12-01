# Synth Module

The **Synth** (`SynthNode`) module is Tona's classic **3-Oscillator + Sub-Oscillator + Noise Subtractive Analog Synthesizer**. Unlike `PolySynth` (which uses a single multi-timbral algorithmic patch oscillator with unison macro models), `Synth` models a discrete hardware analog synthesizer signal path per voice with three independent oscillators, a dedicated sub-oscillator, white/pink noise injection, pulse-width modulation (PWM), pre-filter analog drive saturation, and envelope-modulated state-variable filtering.

## Architecture & How It Differs From Other Synth Modules

| Module                              | Synthesis Engine                     | Oscillators per Voice                                                                                                                        | Filter & Modulation Highlights                                                                                                                                        | Primary Use Case                                                                                 |
| :---------------------------------- | :----------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------- |
| **`Synth`** (`SynthNode`)           | Classic 3-Osc Subtractive Analog     | 3 Main Oscillators (`osc1`, `osc2`, `osc3`) + 1 Sub-Oscillator (-1 oct) + Noise Generator                                                    | Per-voice SVF with dedicated `env_mod` (0–20 kHz filter envelope sweep), pre-filter `drive`, `pwm`, and transport-syncable multi-shape LFO (`Pitch`, `Amp`, `Filter`) | Fat analog leads, ladder/polysynth-style basslines, PWM strings, and classic subtractive patches |
| **`PolySynth`** (`PolySynthNode`)   | Multi-Timbral Algorithmic & Unison   | 1 Algorithmic Patch Oscillator (26 patches: `Saw`, `Pluck`, `Pad`, `TinePiano`, `Acid`, `Brass`, `Choir`, etc.) with 8-voice internal Unison | Per-voice SVF + built-in DC blocker + first-class MPE (`mpe_p_gain`, `mpe_bend`)                                                                                      | Polyphonic chords, supersaw stacks, Karplus-Strong plucks, keys, and MPE performances            |
| **`Wavetable`** (`WavetableNode`)   | 3D Morphing Wavetable & FFT Spectral | Multi-frame 2048-sample wavetable with 8-voice unison & 2x oversampling                                                                      | Continuous linear or FFT spectral morphing (`morph`, `spectral_morph`) across custom or built-in wave tables                                                          | Evolving modern electronic timbres, dubstep/neuro bass, and harmonic morphing pads               |
| **`FmSynth`** (`FmSynthNode`)       | 4-Operator FM Phase Modulation       | 4 sine/LUT phase-modulated operators with feedback & routing matrix                                                                          | Per-operator ratio, level, feedback, and modulation index envelopes                                                                                                   | Electric pianos, metallic bells, classic FM bass, and percussive FM transients                   |
| **`ModalSynth`** (`ModalSynthNode`) | Resonant Bank Physical Modeling      | 16–64 parallel damped harmonic/inharmonic bandpass resonators                                                                                | Exciter impulse/noise shaping + material stiffness, brightness, and damping decay                                                                                     | Marimbas, vibraphones, struck metal plates, bells, and acoustic percussion                       |
| **`Waveguide`** (`WaveguideNode`)   | Digital Waveguide Physical Modeling  | Delay-line string/tube bore with dispersion and nonlinear feedback                                                                           | Exciter input, loop lowpass damping (`tone`), and body resonance size (`body_size`)                                                                                   | Bowed/plucked acoustic strings, clarinets, flutes, and blown pipes                               |

---

## Features

- **Triple-Oscillator Core + Sub + Noise**:
  - **OSC 1 (`osc1_waveform`)**: Primary pitch-locked oscillator (`0=Saw`, `1=Square/Pulse`, `2=Triangle`, `3=Sine`).
  - **OSC 2 (`osc2_waveform`)**: Secondary oscillator detuned upward by `+detune`.
  - **OSC 3 (`osc3_waveform`)**: Tertiary oscillator detuned downward by `-detune`.
  - **Sub-Oscillator (`sub_osc`)**: Dedicated sub-bass oscillator pitched one octave below the root note.
  - **Noise Generator (`noise`)**: White/pink noise source blended pre-filter for breath, percussion transients, and analog hiss.
- **Pulse Width Modulation (`pwm`)**: Adjusts pulse duty cycle (`0.05` to `0.95`, centered at `0.50`) on square/pulse oscillators.
- **Pre-Filter Saturation (`drive`)**: Soft-clipping hyperbolic saturation stage (`soft_clip`) ahead of the filter for warm harmonic overdrive.
- **Per-Voice State-Variable Filter (SVF)**:
  - Smooth parameter interpolation (`cutoff_smoother`, `resonance_smoother`) with calibrated Butterworth $Q = 0.707$ baseline.
  - **Envelope Modulation (`env_mod`)**: Dedicated bipolar/unipolar filter envelope depth (`0.0` to `20000.0 Hz`) adding `env * env_mod` directly to the instantaneous filter cutoff.
- **Multi-Destination LFO**:
  - Selectable waveform (`lfo_shape`: `0=Saw`, `1=Square`, `2=Triangle`, `3=Sine`).
  - Selectable target (`lfo_dest`: `0=Pitch/Vibrato`, `1=Amplitude/Tremolo`, `2=Filter Cutoff/Wah`).
  - Optional DAW transport tempo sync (`lfo_sync`: `0=Free-running Hz`, `1=Tempo-synced`).
- **Smart Voice Management (`VoiceManager<SynthVoice>`)**:
  - 12-voice polyphony (`4` voices on embedded DSP targets).
  - Envelope-stage priority voice stealing (`Attack > Decay > Sustain > Release > Idle`) with fast crossfade release (`trigger_release_fast`) to eliminate click artifacts during voice stealing.
  - Microtuning support via custom `Tuning` tables.

---

## Signal Flow

```text
[OSC 1] ──┐
[OSC 2] ──┼─► [Pre-Filter Drive] ─► [Per-Voice SVF Filter] ─► [ADSR VCA] ─► [Stereo Pan & Spread] ─► out
[OSC 3] ──┤                              ▲           ▲             ▲
[Sub Osc] ┤                              │           │             │
[Noise] ──┘                        [Cutoff + Q]  [Env Mod]     [ADSR Env]
                                         ▲
                                   [Multi-Dest LFO]
```

---

## Inputs

- **`midi`**: MIDI Input
- **`cutoff`**: Filter Cutoff (Hz)
- **`resonance`**: Filter Resonance
- **`detune`**: Detune Amount
- **`env_mod`**: Filter envelope amount in Hz
- **`attack`**: Envelope Attack Time
- **`decay`**: Envelope Decay Time
- **`sustain`**: Envelope Sustain Level
- **`release`**: Envelope Release Time
- **`spread`**: Stereo Spread Amount
- **`drive`**: Drive/Distortion Amount
- **`noise`**: Noise Level
- **`timbre`**: Timbre / Brightness
- **`lfo_rate`**: LFO Rate
- **`lfo_depth`**: LFO Depth
- **`lfo_shape`**: LFO Waveform (0=Saw 1=Sq 2=Tri 3=Sin)
- **`lfo_dest`**: LFO Destination (0=Pitch 1=Amp 2=Filter 3=PWM)
- **`lfo_sync`**: LFO Sync to Transport
- **`pwm`**: Pulse Width Modulation
- **`pitch`**: Pitch Offset (Semitones)
- **`osc1_waveform`**: OSC 1 Waveform (0=Saw 1=Sq 2=Tri 3=Sin)
- **`osc2_waveform`**: OSC 2 Waveform (0=Saw 1=Sq 2=Tri 3=Sin)
- **`osc3_waveform`**: OSC 3 Waveform (0=Saw 1=Sq 2=Tri 3=Sin)
- **`pan`**: Track stereo position
- **`gain`**: Output Gain

## Outputs

- **`out`**: Audio Output

## Parameters

- **`cutoff`** (`20.0` – `20000.0 Hz`, default `20000.0`): Base low-pass filter cutoff frequency.
- **`resonance`** (`0.0` – `1.0`, default `0.0`): Filter resonance ($Q$ emphasis at cutoff frequency).
- **`detune`** (`0.0` – `1.0`, default `0.005`): Symmetrical pitch detuning applied between OSC 2 (`+detune`) and OSC 3 (`-detune`).
- **`env_mod`** (`0.0` – `20000.0 Hz`, default `4000.0`): Filter envelope modulation depth in Hz added to `cutoff` proportionally to the ADSR envelope level.
- **`attack`** (`0.001` – `10.0 s`, default `0.01`): AHDSR envelope attack time in seconds.
- **`hold`** (`0.0` – `10.0 s`, default `0.0`): AHDSR amplitude hold time at peak level before decay begins.
- **`filter_hold`** (`0.0` – `10.0 s`, default `0.0`): Filter AHDSR envelope hold time at peak level before decay begins.
- **`decay`** (`0.001` – `10.0 s`, default `0.2`): AHDSR envelope decay time in seconds.
- **`sustain`** (`0.0` – `1.0`, default `0.5`): ADSR envelope sustain amplitude level.
- **`release`** (`0.001` – `10.0 s`, default `0.3`): ADSR envelope release time in seconds.
- **`spread`** (`0.0` – `1.0`, default `0.4`): Stereo panning width across polyphonic voices.
- **`drive`** (`0.0` – `1.0`, default `0.0`): Pre-filter analog soft-clipping saturation amount.
- **`noise`** (`0.0` – `1.0`, default `0.0`): White/pink noise oscillator mix level.
- **`timbre`** (`0.0` – `1.0`, default `0.0`): Timbral brightness / harmonic emphasis control (also responds to MPE CC74).
- **`lfo_rate`** (`0.01` – `50.0 Hz`, default `3.0`): Modulation LFO frequency in Hz (or beat division when `lfo_sync = 1.0`).
- **`lfo_depth`** (`0.0` – `1.0`, default `0.0`): LFO modulation depth applied to the selected destination.
- **`lfo_shape`** (`0` – `3`, default `3`): LFO waveform shape (`0=Sawtooth`, `1=Square`, `2=Triangle`, `3=Sine`).
- **`lfo_dest`** (`0` – `2`, default `0`): LFO target (`0=Pitch Vibrato`, `1=Amplitude Tremolo`, `2=Filter Cutoff Sweep`).
- **`lfo_sync`** (`0` – `1`, default `0`): Sync LFO phase/rate to DAW transport clock (`0=Free`, `1=Synced`).
- **`pwm`** (`0.05` – `0.95`, default `0.5`): Duty cycle width for square/pulse oscillator waveforms.
- **`pitch`** (`-48.0` – `+48.0 semitones`, default `0.0`): Global coarse pitch transposition in semitones.
- **`osc1_waveform`**, **`osc2_waveform`**, **`osc3_waveform`** (`0` – `3`): Waveform selection for each oscillator (`0=Saw`, `1=Pulse`, `2=Triangle`, `3=Sine`).
- **`pan`** (`-1.0` – `1.0`, default `0.0`): Track stereo position (`-1` left, `+1` right). Changes glide smoothly so pan locks never click.
- **`gain`** (`0.0` – `4.0`, default `1.0`): Output linear amplitude gain multiplier (accepts both control values and audio-rate modulation cables).
