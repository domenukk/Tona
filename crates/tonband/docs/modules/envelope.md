# Envelope Module

Generates time-variant control signals (ADSR).

## Description

The Envelope module produces a control signal that evolves over time, typically used to control amplitude (VCA) or filter cutoff (VCF). It follows the standard Attack, Decay, Sustain, Release (ADSR) stages.

## Features

- **ADSR**: Classic 4-stage envelope.
- **Gate Input**: Triggers and holds the envelope.
- **Exponential/Linear**: shape control (optional).

## Inputs

- **`gate`**: Gate/Trigger input.
- **`attack`**: Attack
- **`decay`**: Decay
- **`sustain`**: Sustain
- **`release`**: Release
- **`delay`**: Delay Time (s)
- **`hold`**: Hold Time (s)
- **`attack_curve`**: Attack Curve Tension (-1.0..1.0)
- **`decay_curve`**: Decay Curve Tension (-1.0..1.0)
- **`release_curve`**: Release Curve Tension (-1.0..1.0)
- **`loop_mode`**: Envelope Loop Mode (0=OneShot, 1=LoopAD, 2=LoopAHD)

## Outputs

- **`out`**: Envelope output

## Parameters

- **Attack (`attack`)**: Time to reach peak level (`0.0` to `2.0 s`).
- **Decay (`decay`)**: Time to fall to sustain level (`0.0` to `2.0 s`).
- **Sustain (`sustain`)**: Level held while gate is active (`0.0` to `1.0`).
- **Release (`release`)**: Time to fall to zero after gate ends (`0.0` to `5.0 s`).
- **Delay (`delay`)**: Pre-attack delay stage duration (`0.0` to `2.0 s`).
- **Hold (`hold`)**: Peak hold duration after attack before decay (`0.0` to `2.0 s`).
- **Attack Curve (`attack_curve`)**: Continuous curve tension (`-1.0` logarithmic to `+1.0` exponential, `0.0` linear).
- **Decay Curve (`decay_curve`)**: Continuous decay curve tension (`-1.0` to `+1.0`).
- **Release Curve (`release_curve`)**: Continuous release curve tension (`-1.0` to `+1.0`).
- **Loop Mode (`loop_mode`)**: Envelope looping mode (`0` / `#oneshot`, `1` / `#ad`, `2` / `#ahd`).
