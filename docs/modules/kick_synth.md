# `KickSynth` Module

Dedicated discrete analog kick drum circuit synthesizer modeling a bridged T-network sine resonator with nonlinear saturation, pitch dive, and hit-to-hit analog drift.

## Description

The `KickSynth` module models an analog kick drum circuit. It features a bridged T-network sine wave resonator excited by an initial impulse, dynamic exponential pitch dive modulation, transient click shaping, cubic soft-knee overdrive saturation, and deterministic hit-to-hit `analog_drift` component tolerances (`0.0` = bit-identical hits).

## Inputs

- **`trigger`**: Trigger pulse (rising edge triggers hit)
- **`tune`**: Fundamental pitch frequency (Hz)
- **`decay`**: Amplitude decay time constant (s)
- **`pitch_depth`**: Initial pitch dive excursion (Hz)
- **`pitch_decay`**: Pitch dive decay time (s)
- **`click`**: Beater click transient level
- **`drive`**: Resonator overdrive saturation
- **`analog_drift`**: Hit-to-hit analog component drift amount

## Outputs

- **`out`**: Analog Kick Output

## Parameters

- **`analog_drift`** (`0.0` – `1.0`, default `0.0`): Deterministic hit-to-hit analog tolerance drift (`±1.5%` pitch, `±5.0%` decay, `±3.0%` tone, `±0.35 dB` gain; `0.0` keeps consecutive hits bit-identical).
