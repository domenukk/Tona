# Convolution

Partitioned FFT convolution reverb and cabinet processor using loaded impulse responses.

## Overview

`Convolution` (`ConvolutionNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`in`**: Mono/Stereo Input
- **`mix`**: Wet/Dry Mix

## Outputs

- **`out`**: Stereo Output
