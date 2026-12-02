# Resonator Node

The `Resonator` node provides high-quality physical modeling via **modal synthesis**.

It consists of a bank of 16 resonant bandpass filters (partials) that respond to an excitation source.

## Parameters

- **Frequency**: The fundamental frequency of the resonance.
- **Structure**: Controls the inharmonicity. At 0.0, the partials are harmonic (string-like). Higher values produce more inharmonic, metallic, or bell-like timbres.
- **Brightness**: Controls the damping of higher partials. Lower values produce a darker, warmer sound.
- **Damping**: Global decay time for all partials.
- **Position**: Simulates the excitation point (e.g., where a string is plucked or a bar is struck).

## Usage

Connect an excitation source like a `Noise` node (short burst) or a `Sampler` (with a transient) to the `in` port. Use an `Envelope` to trigger the excitation.

## Inputs

- **`in`**: Excitation Input
- **`freq`**: Fundamental Frequency
- **`structure`**: Inharmonicity
- **`brightness`**: High Frequency Decay
- **`damping`**: Global Decay
- **`position`**: Excitation Position
- **`midi`**: MIDI Input
- **`stiffness`**: Stiffness (Inharmonicity)
- **`coupling`**: Mode Coupling

## Outputs

- **`out`**: Mono/Stereo Output
