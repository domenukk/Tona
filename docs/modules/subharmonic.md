# `Subharmonic` Module

Subharmonic integer frequency divider synthesizer modeling classic polyphonic undertone oscillator generation.

## Description

The `Subharmonic` module generates subharmonic undertone series derived by mathematically dividing the fundamental frequencies of two primary master oscillators (`f0 / 1`, `f0 / 2`, ..., `f0 / 16`). Subharmonic accumulator phases reset on master cycle wrap-around to prevent inter-interval phase drift and DC offset accumulation.

## Inputs

- **`freq1`**: Master Oscillator 1 Frequency (Hz)
- **`freq2`**: Master Oscillator 2 Frequency (Hz)
- **`wave1`**: Osc 1 Waveform (0=Saw, 1=Square, 2=Sine, 3=Triangle)
- **`wave2`**: Osc 2 Waveform (0=Saw, 1=Square, 2=Sine, 3=Triangle)
- **`div1_1`**: Sub 1.1 Integer Division Ratio (1..16)
- **`div1_2`**: Sub 1.2 Integer Division Ratio (1..16)
- **`div2_1`**: Sub 2.1 Integer Division Ratio (1..16)
- **`div2_2`**: Sub 2.2 Integer Division Ratio (1..16)
- **`mix_osc1`**: Osc 1 Mix Level
- **`mix_osc2`**: Osc 2 Mix Level
- **`mix_sub1_1`**: Sub 1.1 Mix Level
- **`mix_sub1_2`**: Sub 1.2 Mix Level
- **`mix_sub2_1`**: Sub 2.1 Mix Level
- **`mix_sub2_2`**: Sub 2.2 Mix Level
- **`pulse_width`**: Pulse Width for Square Mode (0.01..0.99)

## Outputs

- **`out`**: Subharmonic Master Output
