# `ChordResonator` Module

Polyphonic tuned resonant comb filter chord bank with 6 parallel tuned delay lines, chord voicing presets, decay damping, and stereo pan spread.

## Description

The `ChordResonator` module transforms incoming audio (impulse clicks, drum hits, noise, or melodic instruments) into polyphonic chord voicings using 6 tuned parallel comb filters. It provides selectable chord presets (`Min7`, `Maj7`, `Min9`, `Maj9`, `Sus4`, `Dim7`, `FifthStack`, `Octaves`), RT60 decay time control ($0.05\text{ to }10.0\text{ seconds}$), 1-pole high-frequency damping, stereo pan spread, and dry/wet blending.

## Inputs

- **`in`**: Audio input
- **`root`**: Root MIDI note (48.0 = C3 = 130.81 Hz)
- **`chord`**: Chord quality preset (0: Min7, 1: Maj7, 2: Min9, 3: Maj9, 4: Sus4, 5: Dim7, 6: `FifthStack`, 7: Octaves)
- **`decay`**: Resonance RT60 decay time in seconds
- **`damping`**: High frequency feedback damping
- **`spread`**: Stereo pan spread across resonant voices
- **`mix`**: Dry / Wet mix balance

## Outputs

- **`out`**: Resonated stereo chord output
