# Additive Synthesis Module

The `Additive` module (`AdditiveNode`) is a 16-voice polyphonic, continuous-phase, Nyquist-band-limited harmonic oscillator-bank synthesizer for drawbar/pipe organs, crystalline bells, and evolving spectral pads.

## Overview

`Additive` synthesizes audio directly from individually controlled harmonic partials with sample-rate-invariant parameter/magnitude smoothing, Scala (`.scl`/`.kbm`) microtuning support, channel-scoped MIDI voice management (`NoteOn`, `NoteOff`, `CC 120`, `CC 123`), and zero real-time heap allocations.

- **Polyphony**: Up to 16 simultaneous polyphonic voices on desktop/WebAssembly (`4` on `embedded-dsp`), with lowest-level release-first voice stealing, `2.5 ms` fade-to-zero retrigger envelopes (`steal_fade_rem`), and smooth `1 / sqrt(N)` polyphonic headroom normalization.
- **Harmonic Engine**: Partials `1..=24` (`MAX_POLY_PARTIALS`) render full 16-voice polyphony via drift-free coupled-quadrature sinusoid rotators (switching automatically to continuous-phase `sincos_exact_f32` oscillators when `blur > 0`), while painted upper spectral bins (`25..512` on desktop/WebAssembly) layer band-limited scalar sinusoids below `0.49 * sample_rate` without aliasing.
- **Interactive Spectral Canvas**: Supports direct per-bin magnitude painting (`AdditiveCommand::SetMagnitudes`) across 512 harmonic bins alongside parametric harmonic sculpting.

## Parameters

- **Gain (`gain`)**: Output level multiplier (`0.0..=4.0`, default `1.0`).
- **Mix (`mix`)**: Wet output scaling of the synthesized signal (`0.0..=1.0`, default `1.0`).
- **Blur (`blur`)**: Continuous sinusoidal phase-jitter modulation across upper partials (`0.0..=1.0`, default `0.0`) for warm ensemble/chorus smear.
- **Attack / Decay / Sustain / Release (`attack`, `decay`, `sustain`, `release`)**: Per-voice ADSR amplitude envelope (`attack` default `0.01 s`, `decay` `0.2 s`, `sustain` `0.8`, `release` `0.3 s`).
- **Env Rate (`env_rate`)**: Global speed multiplier applied to attack, decay, and release times (`0.1..=10.0`, default `1.0`).
- **Partials Count (`partials_count`)**: Number of active parametric harmonic partials (`1..=24`, default `12`; `partials` extends up to `512` bins).
- **Fundamental (`fund`)**: Overall harmonic magnitude scale (`0.0..=1.0`, default `1.0`).
- **Spectral Tilt (`tilt`)**: Power-law high-partial rolloff exponent `h^(-tilt)` (`0.0..=5.0`, default `1.0`).
- **Even/Odd (`even_odd`)**: Balance between odd (`0.0`, hollow clarinet/stopped-pipe) and even (`1.0`, octave/saw-even) harmonics (default `0.5`).
- **Inharmonicity (`inharmonicity`)**: Stretches partial ratios `h * (1 + inharmonicity * (h - 1))` for bell/metallic spectra (`0.0..=1.0`, default `0.0`).
- **Percussion (`percussion`)**: Fast-decaying (`145 ms` time constant) tonewheel key-percussion attack transient on the 2nd (`4'`) and 3rd (`2 2/3'`) harmonics (`0.0..=1.0`, default `0.0`), rendered below Nyquist even when `partials_count < 3` or `even_odd == 1.0`.
- **Shimmer (`shimmer`)**: Per-partial asynchronous amplitude modulation (`0.0..=1.0`, default `0.0`).
- **Spread (`spread`)**: Alternating equal-power stereo panning across upper harmonics (`0.0..=1.0`, default `0.0`).
- **Pitch (`pitch`)**: Semitone transposition offset (`-24.0..=24.0`, default `0.0`).

## Inputs

- **`midi`**: MIDI Input
- **`mix`**: Wet/Dry Mix
- **`blur`**: Phase Blur

## Outputs

- **`out`**: Stereo/Mono Output
