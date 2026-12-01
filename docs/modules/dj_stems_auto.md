# DJ Stems Auto Duck

Automatic stem-aware ducking processor that carves vocal and kick space during deck blends.

## Overview

`DJ Stems Auto Duck` (`DjStemsAutoNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`deck_a_vocals`**: Deck A Vocals
- **`deck_a_bass`**: Deck A Bass
- **`deck_b_vocals`**: Deck B Vocals
- **`deck_b_bass`**: Deck B Bass
- **`ducking_speed`**: Ducking release/attack speed
- **`ducking_threshold`**: Energy threshold above which ducking is engaged
- **`ducking_depth`**: Maximum ducking depth (0.0 = no ducking, 1.0 = full silence)

## Outputs

- **`deck_b_vocals_out`**: Ducked Deck B Vocals
- **`deck_b_bass_out`**: Ducked Deck B Bass
