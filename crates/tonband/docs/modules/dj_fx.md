# `DjFx`

Multi-mode DJ performance effect rack featuring dub echo, rhythmic gate, and filter sweep.

## Overview

`DjFx` (`DjFxNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Audio Input
- **`frequency`**: LFO Frequency in Beats
- **`amount`**: Effect Amount
- **`mode`**: 0 = Gater, 1 = Roll
- **`sidechain`**: Optional Sidechain Input for Gater Modulation

## Outputs

- **`out`**: Audio Output
