# Euclidean Sequencer Module

The `Euclidean` sequencer module generates rhythmic patterns based on the Euclidean algorithm which attempts to space `hits` evenly across a given number of `steps`.

## Overview

- **Category:** Sequencer
- **Inputs:**
  - `clock` (Audio / Control): Drives the sequencer. Typically a tick, edge trigger, or BPM value.
  - `steps` (Control): Number of steps in the sequence (1-32).
  - `hits` (Control): Number of triggers/hits across the sequence steps (0-Steps).
  - `offset` (Control): Shifts the rhythmic pattern start offset.
  - `probability` (Control): Chance of a calculated hit actually triggering (0.0 - 1.0).
- **Outputs:**
  - `trigger` (Audio / Control): Output signal which is `1.0` on a trigger/hit and `0.0` otherwise.
- **State Parameters:**
  - `steps` (u8): Default `16`.
  - `hits` (u8): Default `0`.
  - `offset` (u8): Default `0`.
  - `probability` (Float): Default `1.0`.

## Operation

- Depending on the input clock format (BPM vs edge triggers), it calculates evenly spaced hits within the specified sequence bounds. Hit indices are resolved via the `generate_euclidean` function.

## Inputs

- **`clock`**: Clock input to drive the sequencer
- **`steps`**: Number of Steps (1-32)
- **`hits`**: Number of Hits (0-Steps)
- **`offset`**: Sequence Offset
- **`probability`**: Probability of hit triggering (0.0 - 1.0)

## Outputs

- **`trigger`**: Outputs 1.0 on hits, 0.0 otherwise
