# Tape Loop Module

The Tape Loop module implements a continuous tape loop delay with variable speed, pitch modulation, analog tape saturation, and wet/dry mix control.

## Description

This module simulates a continuous magnetic tape loop delay line. It supports dynamic loop length resizing, tape speed adjustments, independent semitone pitch modulation, and soft tape saturation.

## Features

- **Variable Loop Length**: Adjustable delay buffer length from 50ms to 2000ms.
- **Tape Speed**: Variable tape playback speed (0.25x to 2.0x).
- **Pitch Shift**: Semitone pitch modulation (-12 to +12 semitones).
- **Tape Saturation**: Smooth tanh non-linear saturation on feedback and output.
- **Adjustable Mix**: Continuous dry/wet blend.

## Inputs

- **`in`**: Audio input.

## Outputs

- **`out`**: Stereo Out with tape loop effect.

## Parameters

- **`length`**: Loop length in milliseconds (50.0 to 2000.0 ms).
- **`speed`**: Playback speed multiplier (0.25 to 2.0).
- **`pitch`**: Pitch offset in semitones (-12.0 to 12.0 st).
- **`mix`**: Dry/Wet balance (0.0 to 1.0).
