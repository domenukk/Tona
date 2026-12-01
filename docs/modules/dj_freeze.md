# DJ Freeze

Beat-synchronized audio buffer freeze and micro-loop slicer for performance transitions.

## Overview

`DJ Freeze` (`DjFreezeNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`audio_in`**: Audio Input from DJ Deck
- **`freeze`**: Freeze Pad Active
- **`spray`**: Grain Spray
- **`size`**: Grain Size (ms)
- **`density`**: Grain Density
- **`pitch`**: Pitch Shift
- **`pan_spray`**: Pan Spray

## Outputs

- **`out`**: Stereo Output
