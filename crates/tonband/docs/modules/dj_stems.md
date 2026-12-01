# DJ Stems

Real-time 4-band stem isolator separating vocals, drums, bass, and harmonic accompaniment.

## Overview

`DJ Stems` (`DjStemsNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`audio_in`**: Audio In

## Outputs

- **`vocals`**: Vocals Out
- **`drums`**: Drums Out
- **`bass`**: Bass Out
- **`melody`**: Melody/Other Out
