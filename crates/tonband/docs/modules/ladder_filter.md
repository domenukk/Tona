# Transistor Ladder Filter

Classic 4-pole 24dB/octave resonant transistor ladder low-pass filter emulation.

## Features

- **Cutoff**: Filter cutoff frequency in Hz.
- **Resonance**: Feedback amount, capable of self-oscillation at high values (~4.0).
- **Drive**: Input saturation for added harmonic content.
- **HQ (Oversampling)**: Built-in 2x oversampling to reduce aliasing and improve stability at high resonance/drive settings.

## Ports

- **in**: Audio Input
- **out**: Audio Output
- **cutoff**: Modulatable Cutoff Frequency
- **res**: Modulatable Resonance
- **drive**: Input Drive Amount

## Inputs

- **`in`**: Audio Input
- **`sidechain`**: Sidechain Key Input
- **`cutoff`**: Cutoff Frequency (Hz)
- **`res`**: Resonance (0.0 - 4.0)
- **`drive`**: Drive (Input Saturation)
- **`oversample`**: Oversampling (0=Off, 1=On)
- **`filter_type`**: Filter Type (0=LP24, 1=HP24, 2=BP24, 3=Notch, 4=LP12, 5=LP18)

## Outputs

- **`out`**: Filtered Output
