# `DynamicEq`

8-band dynamic parametric equalizer with per-band threshold, attack/release, and sidechain detection.

## Overview

`DynamicEq` (`DynamicEqNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Audio Input
- **`sidechain`**: Optional external sidechain for detection
- **`freq`**: Center frequency (Band 4)
- **`gain`**: Static gain (Band 4)
- **`q`**: Q factor / bandwidth (Band 4)
- **`threshold`**: Dynamic threshold (Band 4)
- **`ratio`**: Dynamic compression ratio (Band 4)
- **`attack`**: Attack time (s)
- **`release`**: Release time (s)
- **`b1_freq`**: Band 1 Low Shelf Freq
- **`b1_gain`**: Band 1 Static Gain
- **`b1_thresh`**: Band 1 Dynamic Threshold
- **`b1_ratio`**: Band 1 Compression Ratio
- **`b1_q`**: Band 1 Q factor
- **`b2_freq`**: Band 2 Bass Freq
- **`b2_gain`**: Band 2 Static Gain
- **`b2_thresh`**: Band 2 Dynamic Threshold
- **`b2_ratio`**: Band 2 Compression Ratio
- **`b2_q`**: Band 2 Q factor
- **`b3_freq`**: Band 3 Low-Mid/Mud Freq
- **`b3_gain`**: Band 3 Static Gain
- **`b3_thresh`**: Band 3 Dynamic Threshold
- **`b3_ratio`**: Band 3 Compression Ratio
- **`b3_q`**: Band 3 Q factor
- **`b4_freq`**: Band 4 Mid Freq
- **`b4_gain`**: Band 4 Static Gain
- **`b4_thresh`**: Band 4 Dynamic Threshold
- **`b4_ratio`**: Band 4 Compression Ratio
- **`b4_q`**: Band 4 Q factor
- **`b5_freq`**: Band 5 Upper Mid Freq
- **`b5_gain`**: Band 5 Static Gain
- **`b5_thresh`**: Band 5 Dynamic Threshold
- **`b5_ratio`**: Band 5 Compression Ratio
- **`b5_q`**: Band 5 Q factor
- **`b6_freq`**: Band 6 Presence Freq
- **`b6_gain`**: Band 6 Static Gain
- **`b6_thresh`**: Band 6 Dynamic Threshold
- **`b6_ratio`**: Band 6 Compression Ratio
- **`b6_q`**: Band 6 Q factor
- **`b7_freq`**: Band 7 Treble Freq
- **`b7_gain`**: Band 7 Static Gain
- **`b7_thresh`**: Band 7 Dynamic Threshold
- **`b7_ratio`**: Band 7 Compression Ratio
- **`b7_q`**: Band 7 Q factor
- **`b8_freq`**: Band 8 High Shelf Freq
- **`b8_gain`**: Band 8 Static Gain
- **`b8_thresh`**: Band 8 Dynamic Threshold
- **`b8_ratio`**: Band 8 Compression Ratio
- **`b8_q`**: Band 8 Q factor

## Outputs

- **`out`**: Audio Output
