# Euclidean Sequencer

Generates rhythmic trigger patterns using the Euclidean algorithm. Distributes a given number of hits as evenly as possible across a number of steps, producing classic world-music rhythms (e.g., 3 hits in 8 steps = Tresillo). Supports probability-based variation and configurable offset for rotation.

## Features

- **Euclidean Rhythm Generation**: Algorithmically distributes hits evenly across steps.
- **Clock Modes**: Accepts audio-rate clock (edge detection) or BPM control value.
- **Probability**: Per-step probability control for humanized variation.
- **Offset**: Rotate the pattern to shift accents.

## Inputs

- **`clock`**: Clock input to drive the sequencer
- **`steps`**: Number of Steps (1-32)
- **`hits`**: Number of Hits (0-Steps)
- **`offset`**: Sequence Offset
- **`probability`**: Probability of hit triggering (0.0 - 1.0)

## Outputs

- **`trigger`**: Outputs 1.0 on hits, 0.0 otherwise
