# Amplifier Module

The Amplifier module provides high-quality gain and panoramic control (panning) in a single node. It replaces the separate Gain and Pan modules to simplify signal chains and provide a more unified interface for amplitude management.

## Features

- **Precise Gain**: Linear and logarithmic gain control.
- **Stereo Panning**: High-quality stereo imaging with multiple law options.
- **Baking Support**: Can be baked into preceding nodes for efficiency.

## Ports

- **Input**: Main audio input.
- **Output**: Main audio output.
- **Gain**: Control voltage input for amplitude.
- **Pan**: Control voltage input for stereo position.

## Inputs

- **`in_signal`**: Audio input signal.
- **`gain`**: Gain modulation (multiplier).
- **`pan`**: Pan modulation (-1 to 1).

## Outputs

- **`out`**: Processed stereo audio output.

## Parameters

- **Gain (`gain`)**: The base gain factor (multiplier). Default: 1.0.
- **Pan (`pan`)**: The base pan position (-1.0 for full left, 1.0 for full right). Default: 0.0.
