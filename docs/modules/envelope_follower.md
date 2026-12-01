# Envelope Follower Module

## Description

The Envelope Follower module analyzes the amplitude of an incoming audio signal and outputs a control signal (envelope) that follows the loudness of the audio. This is useful for "side-chain" effects, visualizers, or dynamic modulation.

## Ports

- **Input**: `in` (Audio) - The audio signal to analyze.
- **Output**: `out` (Control) - The resulting envelope value (0.0 to 1.0+).

## Parameters

- **Attack**: How fast the envelope rises when the signal gets louder.
- **Release**: How fast the envelope falls when the signal gets quieter.

## Inputs

- **`in`**: Input signal to follow.
- **`attack`**: Attack time (s)
- **`release`**: Release time (s)

## Outputs

- **`out`**: Envelope signal (0.0 - 1.0).
