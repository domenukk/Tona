# Filter Selection Module

A wrapper node that allows selecting between different filter implementations. Currently supports Ladder Filter and Parametric EQ.

## Overview

The Filter Selection module provides a unified interface to switch between high-quality filter types without changing the graph structure.

## Features

- **Ladder Filter**: Classic 4-pole transistor ladder resonant lowpass filter.
- **Parametric EQ**: 4-band parametric equalizer.

## Ports

- **Inputs**:
  - `in`: Audio Input.
  - `type`: Filter Type (0=Ladder, 1=Eq).
  - `cutoff`: Cutoff / Low Freq.
  - `res`: Resonance / Q.
  - `drive`: Drive (Ladder only).
  - `gain`: Gain (EQ only).
- **Outputs**:
  - `out`: Filtered Output.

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

- **Type**: Selects the active filter algorithm.
- **Cutoff**: Controls the primary frequency parameter.
- **Resonance**: Controls the primary resonance/Q parameter.
- **Drive**: Saturation amount (Ladder only).
- **Gain**: Master gain offset (EQ only).
