# Waveguide Node

The `Waveguide` node provides physical modeling via **Karplus-Strong synthesis**.

It simulates a plucked string or a resonating tube using a delay line with feedback and a low-pass filter.

## Parameters

- **Frequency**: The pitch of the string.
- **Damping**: Controls the high-frequency absorption. Higher values produce a more muted, darker sound.
- **Feedback**: Controls the decay length (sustain) of the string.
- **Mix**: Dry/Wet mix of the waveguide.

## Usage

Excite the waveguide with a short burst of noise or a pulse into the `in` port. For a classic Karplus-Strong sound, use a very short (1-10ms) noise burst.

## Inputs

- **`in`**: Excitation Input
- **`midi`**: MIDI
- **`freq`**: Fundamental Frequency
- **`damping`**: HF Damping
- **`feedback`**: Feedback (Decay)
- **`stiffness`**: Stiffness (Inharmonicity)
- **`pick_pos`**: Pick Position
- **`tension`**: Tension Modulation
- **`mix`**: Dry/Wet Mix
- **`exciter`**: Exciter Gain
- **`body_size`**: Body Size Multiplier
- **`tone`**: Tone (HF Content)

## Outputs

- **`out`**: Mono/Stereo Output
