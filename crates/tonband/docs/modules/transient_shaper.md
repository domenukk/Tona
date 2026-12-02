# Transient Shaper

The Transient Shaper provides envelope-independent dynamic range control. Instead of relying on a threshold like a traditional compressor, it separates the audio signal into attack (transient) and sustain (tail) phases.

This allows you to independently add punch (Attack) or body (Sustain) to percussive sounds, such as drum loops or plucked instruments.

## Inputs

- **`in_signal`**: Input
- **`attack`**: Attack amount (dB)
- **`sustain`**: Sustain amount (dB)

## Outputs

- **`out`**: Output
