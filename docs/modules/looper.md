# Looper

Tempo-quantized multi-bar phrase looper with overdubbing, feedback decay, and reverse playback.

## Overview

`Looper` (`LooperNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Audio input to record or pass through.
- **`record`**: Record gate (1.0 = recording).
- **`play`**: Play gate (1.0 = playing).
- **`overdub`**: Overdub level (0.0 - 1.0).
- **`feedback`**: Feedback / decay multiplier on existing loop audio.
- **`mix`**: Dry/Wet mix (0.0 = input only, 1.0 = loop only).

## Outputs

- **`out`**: Looper stereo output.
