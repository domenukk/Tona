# Effects Module

A multi-effects processor node containing several effect units in series.

## Features

- **Distortion**: Basic saturation/tanh distortion.
- **`BitCrush`**: Reduce bit depth.
- **Decimator**: Reduce sample rate.
- **Tremolo**: Amplitude modulation.
- **Chorus**: Stereo chorus effect.

## Ports

- **Inputs**:
  - `in`: Audio input.
  - `drive`, `crush`, `lofi`, `trem`, `chorus`: Control inputs for parameters.
- **Outputs**:
  - `out`: Processed audio output.

## Inputs

- None

## Outputs

- None

## Parameters

- **Drive**: Distortion amount.
- **Crush**: Bitcrush amount.
- **Lofi**: Sample rate reduction.
- **Tremolo**: Tremolo depth.
- **Chorus**: Chorus mix.
- **Trem Rate**: Tremolo rate in Hz.
