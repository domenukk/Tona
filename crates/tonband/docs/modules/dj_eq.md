# DJ Isolator EQ

3-band full-kill DJ isolator equalizer with crossover filters and band kill switches.

## Overview

`DJ Isolator EQ` (`DjEqNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Audio In
- **`low`**: Low Band Gain (0.0 = Kill, 0.5 = Unity, 1.0 = +6dB)
- **`mid`**: Mid Band Gain (0.0 = Kill, 0.5 = Unity, 1.0 = +6dB)
- **`high`**: High Band Gain (0.0 = Kill, 0.5 = Unity, 1.0 = +6dB)
- **`low_mid_freq`**: Low/Mid Crossover Freq
- **`mid_high_freq`**: Mid/High Crossover Freq

## Outputs

- **`out`**: Audio Out
