# Sampling Recorder Module

A module that implements the Sampling Recorder functionality.

## Description

The Sampling Recorder module provides signal processing for Tona.

## Features

- Real-time audio processing.
- Modular integration.

## Inputs

- **`in`**: Audio input to record.
- **`control`**: Control signal (0=Idle, 1=Arm, 2=Force Start, 3=Stop).
- **`threshold`**: Threshold
- **`max_samples`**: Max Samples

## Outputs

- **`out`**: Pass-through audio output.

## Parameters

- **Threshold**: Peak energy threshold to trigger recording when armed (0.0 - 1.0).
- **Max Samples**: Maximum samples to record before stopping automatically.
