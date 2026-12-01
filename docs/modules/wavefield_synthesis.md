# Wavefield Synthesis

A Wavefield Synthesis (WFS) rendering node that simulates a virtual sound source positioned in 2D space and renders it to a linear array of speakers.

## Overview

Wavefield Synthesis creates a physically accurate spatial audio rendering by computing per-speaker delay and attenuation based on the geometric relationship between a virtual source position and a linear speaker array. The node uses inverse-distance attenuation and fractional delay interpolation.

## Inputs

- **`in`**: Audio input (Mono or Stereo)
- **`x`**: Virtual X position
- **`y`**: Virtual Y position
- **`spacing`**: Speaker spacing in meters

## Outputs

- **`out`**: N-channel Wavefield Synthesized output

## Parameters

- **X Position**: Horizontal position of the virtual sound source (-20 to +20 meters).
- **Y Position**: Distance of the virtual source from the speaker array (0.1 to 20 meters).
- **Spacing**: Physical spacing between speakers in the array (0.05 to 1.0 meters).
