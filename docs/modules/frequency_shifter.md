# Frequency Shifter

Single-sideband (Hilbert transform) linear frequency shifter for metallic and Barber-pole phaser textures.

## Overview

`Frequency Shifter` (`FrequencyShifterNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`input`**: Audio input
- **`shift`**: Frequency shift amount
- **`mix`**: Dry/Wet mix
- **`feedback`**: Feedback amount

## Outputs

- **`out`**: Frequency-shifted output
