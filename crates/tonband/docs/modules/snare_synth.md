# `SnareSynth` Module

Dedicated discrete analog snare drum circuit synthesizer with dual resonant shell oscillators, band-limited snare wire noise, and hit-to-hit analog drift.

## Description

The `SnareSynth` module implements an analog snare drum circuit. It mixes two resonant shell modes (fundamental `f0` and second mode `1.833 * f0`) with highpass- and lowpass-filtered white noise for the snare wires, independent decay envelopes for shell resonance and snappy wire buzz, and deterministic hit-to-hit `analog_drift` component tolerances (`0.0` = bit-identical hits).

## Inputs

- **`trigger`**: Trigger pulse (rising edge triggers hit)
- **`tune`**: Shell fundamental tune (Hz)
- **`decay`**: Shell tone decay time (s)
- **`snappy`**: Snare wire snappy noise amount
- **`noise_decay`**: Snare wire noise decay time (s)
- **`tone`**: Shell harmonic blend ratio
- **`analog_drift`**: Hit-to-hit analog component drift amount

## Outputs

- **`out`**: Analog Snare Output

## Parameters

- **`analog_drift`** (`0.0` – `1.0`, default `0.0`): Deterministic hit-to-hit analog tolerance drift (`±1.5%` pitch, `±5.0%` decay, `±3.0%` tone, `±0.35 dB` gain; `0.0` keeps consecutive hits bit-identical).
