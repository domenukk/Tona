# Effects Processor Module

A multi-effects processor node containing several effect units in series.

## Description

The Effects Processor module provides signal processing for Tona, including Distortion, Bitcrush, Decimator, Tremolo, and Chorus.

## Features

- **Distortion**: Basic saturation/tanh distortion.
- **`BitCrush`**: Reduce bit depth.
- **Decimator**: Reduce sample rate.
- **Tremolo**: Amplitude modulation.
- **Chorus**: Stereo chorus effect.

## Ports

- **Inputs**:
  - `in`: Audio input.
  - `drive`: Distortion amount (0.0 - 1.0).
  - `crush`: Bitcrush amount (0.0 - 1.0).
  - `lofi`: Sample rate reduction (0.0 - 1.0).
  - `trem`: Tremolo depth (0.0 - 1.0).
  - `chorus`: Chorus mix (0.0 - 1.0).
- **Outputs**:
  - `out`: Processed audio output.

## Inputs

- **`in`**: Audio input.
- **`drive`**: Distortion drive amount
- **`crush`**: Bitcrush amount
- **`lofi`**: Lo-fi decimation amount
- **`trem`**: Tremolo depth
- **`chorus`**: Chorus mix
- **`rate`**: Modulation rate (Hz)

## Outputs

- **`out`**: Processed audio output.

## Parameters

- **Drive**: Distortion amount.
- **Crush**: Bitcrush amount.
- **Lofi**: Sample rate reduction.
- **Tremolo**: Tremolo depth.
- **Chorus**: Chorus mix.
- **Trem Rate**: Tremolo rate in Hz.
