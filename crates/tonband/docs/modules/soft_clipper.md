# `SoftClipper` Module

Oversampled polynomial soft clipper with cubic soft knee, analog tape saturation, Germanium diode emulation, and 4x polyphase HIIR anti-aliasing.

## Description

The `SoftClipper` module provides pristine analog saturation and transparent transient peak shaving designed for mastering, drum bus compression, and aggressive mix loudness enhancement. It integrates a 4x 12th-order polyphase half-band IIR (HIIR) oversampler and a 5 Hz DC offset removal filter, suppressing intermodulation distortion and aliasing artifacts by over 75 dBFS.

Four clipping modes are supported:

- **`SoftKnee`** (0): Smooth cubic polynomial saturation curve.
- **`HardKnee`** (1): Brickwall clamp at threshold.
- **`AnalogTape`** (2): Hyperbolic tangent saturation with harmonic warmth.
- **`GermaniumDiode`** (3): Asymmetric Germanium diode response with even harmonic coloration.

## Inputs

- **`in`**: Audio input
- **`drive`**: Input drive gain factor
- **`knee`**: Soft-knee inflection threshold (0.0=soft, 1.0=hard)
- **`threshold`**: Clipping ceiling threshold level
- **`mode`**: Clipper mode: 0=SoftKnee, 1=HardKnee, 2=AnalogTape, 3=GermaniumDiode
- **`oversample`**: Oversampling rate: 0=1x, 1=2x, 2=4x (default), 3=8x
- **`post_gain`**: Output make-up gain
- **`mix`**: Dry / Wet mix ratio

## Outputs

- **`out`**: Soft-clipped stereo audio output
