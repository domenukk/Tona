# `ClapSynth` Module

Dedicated discrete analog handclap circuit synthesizer with 4-burst flam triggers, diffused room tail, and hit-to-hit analog drift.

## Description

The `ClapSynth` module models an analog handclap circuit. It schedules 4 distinct noise bursts spaced by a configurable flam interval (`spread`), transitioning from individual hand slap transients into a prolonged diffused decay tail shaped through a resonant bandpass filter, with deterministic hit-to-hit `analog_drift` component tolerances (`0.0` = bit-identical hits).

## Inputs

- **`trigger`**: Trigger pulse (rising edge triggers hit)
- **`decay`**: Tail reverb decay time (s)
- **`spread`**: Flam burst spacing interval (s)
- **`tone`**: Bandpass center frequency (Hz)
- **`analog_drift`**: Hit-to-hit analog component drift amount

## Outputs

- **`out`**: Analog Clap Output

## Parameters

- **`analog_drift`** (`0.0` – `1.0`, default `0.0`): Deterministic hit-to-hit analog tolerance drift (`±1.5%` flam timing, `±5.0%` decay, `±3.0%` cutoff, `±0.35 dB` gain; `0.0` keeps consecutive hits bit-identical).
