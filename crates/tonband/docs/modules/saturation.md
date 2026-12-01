# Saturation

Analog tape and triode harmonic saturator with pre/post tilt EQ and optional 2x oversampling.

## Overview

`Saturation` (`SaturationNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`input`**: Audio input
- **`drive`**: Drive amount (0-1)
- **`mix`**: Dry/Wet mix (0-1)
- **`model`**: Saturation model (0=Tape, 1=Tube)
- **`tone`**: Post-saturation tilt EQ (0=dark, 0.5=flat, 1=bright)
- **`oversample`**: Oversampling (0=Off, 1=On)

## Outputs

- **`out`**: Audio output
