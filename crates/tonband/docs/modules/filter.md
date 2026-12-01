# Filter

A versatile filter module that supports switching between Ladder Filter and Parametric EQ modes.

## Overview

The Filter module provides a unified interface to two high-quality filter implementations:

- **Ladder Filter**: Classic 4-pole transistor ladder resonant lowpass filter with drive/saturation.
- **Parametric EQ**: 4-band parametric equalizer for surgical frequency shaping.

## Inputs

- **`in`**: Audio Input
- **`filter_type`**: Filter Mode (0=LP24, 1=HP24, 2=BP24, 3=Notch)
- **`cutoff`**: Cutoff / Low Freq
- **`res`**: Resonance / Q
- **`drive`**: Drive (Ladder only)
- **`gain`**: Gain (EQ only)

## Outputs

- **`out`**: Filtered Output

## Parameters

- **Type**: Selects the active filter algorithm (Ladder or EQ).
- **Cutoff**: Controls the primary frequency parameter (20–20000 Hz).
- **Resonance**: Controls the resonance/Q parameter (0.01–10.0).
- **Drive**: Saturation amount for Ladder mode (0.0–1.0).
- **Gain**: Gain offset for EQ mode (-24 to +24 dB).
