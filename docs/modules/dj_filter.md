# DJ Filter

Bipolar one-knob DJ sweep filter morphing smoothly from low-pass through bypass to high-pass.

## Overview

`DJ Filter` (`DjFilterNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Audio In
- **`filter_color`**: Bipolar Filter Color (0.0 = LP, 0.5 = Bypass, 1.0 = HP)
- **`tilt_x`**: Tilt X
- **`tilt_y`**: Tilt Y

## Outputs

- **`out`**: Audio Out
