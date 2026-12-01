# Sequencer

Polyphonic step and pattern sequencer (`Sequencer`) with per-step velocity, gate, ratchets, probability, and swing.

## Inputs

- **`clock`**: External transport or trigger clock input.
- **`reset`**: Sequence phase reset trigger.

## Outputs

- **`pitch`**: Target note pitch (V/Oct or Hz).
- **`gate`**: Gate trigger output.
- **`velocity`**: Step velocity output (`0.0` to `1.0`).
