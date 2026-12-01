# Oversample Module

The Oversample module is a wrapper node that provides 2x oversampling for any inner module. It upsamples input signals, processes them through the inner node at double the sample rate, and then downsamples the results back to the original rate. This is useful for reducing aliasing in non-linear processes like distortion, waveshaping, or synthesis.

## Features

- **Variable Oversampling**: Supports 2x, 4x, and 8x oversampling factors.
- **Transparency**: Delegates parameters and display info to the inner node.
- **MIDI Support**: Scales MIDI event timings to match the oversampled rate and restores them on output.

## Ports

The Oversample module delegates its definition to the inner node. Its inputs and outputs depend entirely on the wrapped node.

### Inputs

- **Audio Inputs**: Automatically upsampled by a factor of 2.
- **MIDI Inputs**: Event timings are scaled (multiplied by 2).
- **Control/Other Inputs**: Passed through without modification.

### Outputs

- **Audio Outputs**: Automatically downsampled by a factor of 2.
- **MIDI Outputs**: Event timings are restored (divided by 2).
- **Control/Other Outputs**: Passed through without modification.

## Inputs

- None

## Outputs

- None
