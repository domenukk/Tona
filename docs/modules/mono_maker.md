# Mono Maker

Elliptical crossover processor that collapses sub-bass frequencies below a target cutoff to mono.

## Overview

`Mono Maker` (`MonoMakerNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`input`**: Audio input
- **`crossover`**: Crossover frequency below which audio is summed to mono
- **`stereo_width`**: Stereo width for above-crossover frequencies (0=mono, 1=normal, 2=wide)
- **`mono_amount`**: How much bass gets summed to mono (0=no mono summing, 1=full mono)

## Outputs

- **`out`**: Mono-made output
