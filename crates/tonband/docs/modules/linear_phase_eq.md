# `LinearPhaseEq`

Zero-phase-distortion FIR linear-phase mastering equalizer with smooth kernel crossfading.

## Overview

`LinearPhaseEq` (`LinearPhaseEqNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Audio In
- **`low_freq`**: Low Shelf Freq
- **`low_gain`**: Low Shelf Gain
- **`peak1_freq`**: Peak 1 Freq
- **`peak1_gain`**: Peak 1 Gain
- **`peak1_q`**: Peak 1 Q
- **`peak2_freq`**: Peak 2 Freq
- **`peak2_gain`**: Peak 2 Gain
- **`peak2_q`**: Peak 2 Q
- **`high_freq`**: High Shelf Freq
- **`high_gain`**: High Shelf Gain

## Outputs

- **`out`**: Audio Out
