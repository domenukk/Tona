# `HiHatSynth` Module

Dedicated discrete analog hi-hat circuit synthesizer featuring 6 Schmitt-trigger square oscillators, ring-modulated metallic partials, continuous bandpass/highpass filtering, `6.4–15 kHz` air shelf, choke grouping, and hit-to-hit analog drift.

## Description

The `HiHatSynth` module models a transistor-based analog hi-hat circuit. It generates an inharmonic metallic shimmer using a cluster of 6 square wave oscillators ($245, 306, 384, 421, 517, 577\text{ Hz}$) with cross-ring-modulated overtones, shapes the metallic timbre continuously through a resonant bandpass/highpass stage and `6.4–15 kHz` air shelf, implements choke grouping to damp ringing open tails, and supports deterministic hit-to-hit `analog_drift`.

## Inputs

- **`trigger`**: Trigger pulse (rising edge triggers hit)
- **`choke`**: Choke trigger (immediately damps open tail)
- **`mode`**: Hi-Hat Mode (0=Closed, 1=Open)
- **`decay`**: Decay time constant (s)
- **`tone`**: Bandpass center filter frequency (Hz)
- **`analog_drift`**: Hit-to-hit analog component drift amount

## Outputs

- **`out`**: Analog Hi-Hat Output

## Parameters

- **`analog_drift`** (`0.0` – `1.0`, default `0.0`): Deterministic hit-to-hit analog tolerance drift (`±1.5%` pitch, `±5.0%` decay, `±3.0%` cutoff, `±0.35 dB` gain; `0.0` keeps consecutive hits bit-identical).
