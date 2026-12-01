# Visualizer Module

The Visualizer module analyzes audio signals and sends the data to the UI for real-time visualization.

## Description

The Visualizer node acts as a tap on an audio signal. It copies the audio data into a ring buffer which is then consumed by the user interface to render waveforms or spectrum analyzers. It passes the audio through unchanged (Zero-latency passthrough).

## Features

- **Real-time Monitoring**: Sends high-resolution audio samples to the UI.
- **Zero-latency Passthrough**: Does not introduce any delay or coloration to the signal.

## Inputs

- **`in`**: Audio input for visualization.

## Outputs

- **`out`**: Passthrough audio output.

## Parameters

- None.
