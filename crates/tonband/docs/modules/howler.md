# Howler Node

Monophonic/unison virtual-analog synthesizer with Saw, Square (PWM), hard-sync Triangle, and FM Sine oscillator models, resonant dual ladder filters, and MIDI/CV triggering.

## Inputs

- **`freq`**: Frequency (Hz)
- **`gate`**: Gate (`0` or `1`)
- **`model`**: Model (`0` = Saw, `1` = Square, `2` = Triangle Sync, `3` = Sine FM)
- **`attack`**: Attack (`0.0..=10.0` s)
- **`decay`**: Decay (`0.0..=10.0` s)
- **`color`**: Color (Waveform / PWM)
- **`timbre`**: Timbre (Detune / Extra)
- **`cutoff`**: Cutoff (`20..=20000` Hz)
- **`resonance`**: Resonance (`0.0..=4.0`)
- **`unison`**: Unison (`1..=8` voices)
- **`midi`**: Optional MIDI Input

## Outputs

- **`out`**: Audio Output
