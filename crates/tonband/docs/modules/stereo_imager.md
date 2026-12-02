# Stereo Imager Module

Adjusts the stereo width of the audio signal using Mid-Side processing.

## Description

The Stereo Imager module allows you to widen or narrow the stereo image of a signal. It decomposes the signal into Mid (Mono) and Side (Difference) components, attenuates or boosts the Side component, and then reconstructs the Stereo signal.

## Features

- **Width Control**:
  - **0.0**: Mono (Side component removed).
  - **1.0**: Normal (Original stereo image).
  - **> 1.0**: Widened (Side component boosted).
  - **2.0**: Extra Wide (Side component doubled).
- **Modulation**: The Width parameter can be modulated at audio rates or controlled via automation.
- **Mid-Side Processing**: Uses standard M/S decomposition: $M = (L+R)/2$, $S = (L-R)/2$.

## Inputs

- **`input`**: Stereo Input
- **`width`**: Stereo Width (0-2)
- **`haas_ms`**: Haas effect delay (ms) applied to right channel
- **`freq_width`**: Frequency-dependent widening (0=off, 1=full)

## Outputs

- **`out`**: Stereo Output

## Parameters

- **Width**: Base width factor.
