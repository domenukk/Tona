# `Tona` Module

Recursive embedded `Tona` sub-session and fractal DSP engine ("we have to go deeper") that runs a multi-layered live-coded synth, rhythm, and FX sub-graph inside a single modular node.

## Description

The `Tona` module embeds a self-contained recursive `Tona` synthesis and effect sub-graph directly inside a modular patch. Inspired by _Inception_ ("we have to go deeper"), the `recursion` control (`1..4`) stacks up to four self-similar harmonic and time-dilated sub-graph layers (`Limbo`, `Dream`, `SubGraph`, `Inception`). Each deeper layer runs at a scaled clock ratio (`time_scale`) and octave canon while sharing the inner resonant zero-delay feedback filter (`macro_x`, `macro_y`) and stereo dub delay tank.

External audio (`in`) can be routed into the inner `Tona` FX chain, incoming MIDI (`midi`) transposes the inner sequence in real time, and dedicated multi-stem outputs (`out`, `stem_synth`, `stem_drums`, `midi_out`, `cv_out`) follow the $N+1$ grow-on-demand port rule.

## Inputs

- **`in`**: External stereo audio input routed into the inner `Tona` FX chain
- **`midi`**: MIDI note and pitch input transposing the inner `Tona` sub-session
- **`program`**: Inner `Tona` program preset (0: `AcidInception`, 1: `BerlinSubgraph`, 2: `LydianRecursion`, 3: `BreakbeatMatrix`, 4: `FractalArp`, 5: `GlitchWeaver`, 6: `DubSirenTank`, 7: `CyberChoir`)
- **`recursion`**: Recursive sub-graph depth (1: `Limbo`, 2: `Dream`, 3: `SubGraph`, 4: `Inception`)
- **`macro_x`**: Inner script Macro X controlling filter cutoff and harmonic brightness
- **`macro_y`**: Inner script Macro Y controlling resonance, FM index, and feedback morph
- **`time_scale`**: Recursive tempo time-dilation multiplier across inner layers
- **`mix`**: Dry / Wet balance between external audio input and the inner `Tona` engine
- **`gain`**: Master output gain of the `Tona` sub-session

## Outputs

- **`out`**: Master stereo audio output of the inner `Tona` sub-graph
- **`stem_synth`**: Isolated recursive synth and harmonic layer stem output
- **`stem_drums`**: Isolated recursive rhythm and percussion stem output
- **`midi_out`**: Generated inner `Tona` MIDI note event stream
- **`cv_out`**: Inner script envelope and LFO modulation telemetry
