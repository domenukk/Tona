# Phaser Module

Classic Phase Shifter effect using cascaded all-pass filters.

## Inputs

- **`in`**: Audio Input
- **`rate`**: LFO Rate (Hz)
- **`depth`**: LFO Depth (0-1)
- **`feedback`**: Feedback (0-1)
- **`stages`**: Stages (2-12)
- **`mix`**: Dry/Wet Mix (0-1)

## Outputs

- **`out`**: Audio Output

## Parameters

- **Rate**: LFO frequency for the sweeping effect.
- **Depth**: How much the LFO modulates the filter frequencies.
- **Feedback**: Amount of signal fed back into the filter chain.
- **Stages**: Number of all-pass filter stages (2-12).
