# Output Module

The final destination for audio signals.

## Description

The Output module represents the hardware audio output (Speakers/Headphones). Signals sent here are rendered to the audio device. It usually contains a safety limiter.

## Features

- **Visualization**: VU Meter / Oscilloscope (optional).
- **Safety**: Hard clipper / Limiter to prevent speaker damage.

## Ports

- **`in`**: System Audio Input (Mandatory).
- **`out`**: Passthrough Output (Optional).

## Parameters

- None.

## Inputs

- **`in`**: System Audio Output.
- **`aux_in`**: Auxiliary/Preview Audio Input.
- **`gain`**: Gain
- **`pan`**: Pan

## Outputs

- **`out`**: Passthrough.
