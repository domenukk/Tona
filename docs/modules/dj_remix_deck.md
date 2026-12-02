# DJ Remix Deck

Multi-slot loop and one-shot sample remix deck synchronized to the master transport tempo.

## Overview

`DJ Remix Deck` (`DjRemixDeckNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`midi`**: MIDI Input
- **`speed`**: Global speed multiplier
- **`sync_quantize`**: Quantize triggers to next beat/bar
- **`start`**: Deck-wide start offset, added to each slot's start
- **`length`**: Deck-wide length scale, multiplied with each slot's length

## Outputs

- **`out`**: Stereo Output
