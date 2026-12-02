# Noise Gate

Hysteresis-based Noise Gate to silence background noise.

## Features

- **Hysteresis**: Ensures smooth operation by using separate Open and Close thresholds. Ideally, set Hysteresis to 3-6dB to prevent "chattering".
- **Fast Attack**: Should be set relatively fast (e.g. 10ms) to open as soon as signal is present.
- **Release**: Controls how long the gate stays open after the signal drops below the Close threshold.

## Inputs

- **`in`**: Audio Input
- **`sidechain`**: Sidechain Key Input
- **`threshold`**: Threshold (dB)
- **`hysteresis`**: Hysteresis (dB)
- **`attack`**: Attack (ms)
- **`release`**: Release (ms)

## Outputs

- **`out`**: Audio Output
