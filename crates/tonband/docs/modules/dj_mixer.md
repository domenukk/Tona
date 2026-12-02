# DJ Mixer

2-deck DJ performance mixer with adjustable crossfader curve, channel gain, and headphone cue mix.

## Overview

`DJ Mixer` (`DjMixerNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`deck_a`**: Deck A Audio In
- **`deck_b`**: Deck B Audio In
- **`crossfader`**: Crossfader Position (0.0 = A, 1.0 = B)
- **`curve`**: Curve (0=Linear, 1=ConstantPower, 2=Cut)
- **`master_volume`**: Master output volume (0.0 = silence, 1.0 = unity, 2.0 = +6dB)

## Outputs

- **`out`**: Master Mix Out
