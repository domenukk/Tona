# DJ Timecode Decoder

Digital Vinyl System (DVS) phase/quadrature timecode decoder outputting turntable speed and direction.

## Overview

`DJ Timecode Decoder` (`DjTimecodeNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Stereo input from turntable with control vinyl
- **`carrier_freq`**: Carrier frequency (Hz) - e.g. 1000 for Serato, 2000 for Traktor

## Outputs

- **`speed_out`**: Calculated playback speed multiplier (-x to +x)
