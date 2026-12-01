# Spectral Demask

The Spectral Demask module performs real-time multi-band dynamic spectral de-masking. It dynamically carves competing frequency energy from the main signal using a sidechain trigger source (such as a kick drum masking a bass synth, or vocals masking melodic guitars/synths).

Unlike static broadband ducking or sidechain compression, Spectral Demask separates the audio into frequency bands (Low, Mid, High) and applies ducking only in the specific spectral regions where masking actually occurs, preserving clarity and punch without pumping.

## Inputs

- **`in_signal`**: Main Audio Input
- **`sidechain`**: Sidechain Trigger Audio
- **`amount`**: Demasking strength (0.0 = bypass, 1.0 = full)
- **`bypass`**: Bypass demasking

## Outputs

- **`out`**: Audio Out
