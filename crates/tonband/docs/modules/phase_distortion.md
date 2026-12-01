# Phase Distortion Module

Digital Phase Distortion synthesis engine generating rich harmonic waveforms without filter group delay.

## Description

The `PhaseDistortion` module implements classic digital Phase Distortion (PD) synthesis. Unlike subtractive synthesis which filters harmonics using analog IIR filters (introducing group delay and phase lag), Phase Distortion modulates the non-linear read phase of a cosine lookup table. This dynamically produces saw-cosine, square-cosine, resonant trapezoid, and pulse waveforms directly in the time domain with zero filter ring.

## Features

- **8 Phase-Distortion Waveform Sets**: Saw, Square, Pulse, Double Sine, Resonant Saw, Resonant Triangle, Resonant Trapezoid, and `Saw-Pulse`.
- **Continuous DCW Modulation**: Digitally Controlled Waveform inflection warping parameter modulating harmonic brightness.
- **Resonant Formant Simulation**: Windowed cosine burst generator simulating resonant filter peaks without IIR instability.
- **Internal Envelope Decay**: Rate/depth envelope directly modulating the DCW index.

## Inputs

- **`freq`**: Base frequency (Hz)
- **`dcw`**: DCW Wave Distortion Index (0-1)
- **`waveform`**: CZ Waveform (0=Saw, 1=Square, 2=Pulse, 3=DoubleSine, 4=ResoSaw, 5=ResoTri, 6=ResoTrap, 7=SawPulse)
- **`resonance`**: Resonance multiplier for resonant waveforms (0-1)
- **`env_depth`**: Internal decay envelope depth to DCW
- **`env_rate`**: Internal decay envelope rate (Hz)

## Outputs

- **`out`**: Phase Distortion Output
