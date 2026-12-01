# Turing Machine Module

Music Thing Modular inspired probabilistic looping shift register generative sequencer emitting scale-quantized 1V/Oct pitch CV, rhythmic gates, and trigger pulses.

## Description

The `TuringMachine` module implements an authentic 16-bit looping shift register with continuous bit-slip probability control ($P_{\text{slip}}$):

- **$P\_{\text{slip}} = 0.0$**: Exact repeating lock loop of length $N$ steps.
- **$P\_{\text{slip}} = 1.0$**: Exact inverted loop, repeating with an inverted pattern across $2N$ steps.
- **$P\_{\text{slip}} = 0.5$**: Brownian random walk evolving endlessly.

On each clock pulse, the register shifts left and recirculates the bit at position $(N-1)$, with probability $P_{\text{slip}}$ of inverting the bit. The 8 active bits are converted to normalized CV and quantized to selectable musical scales (Chromatic, Major, Minor, Pentatonic, Dorian, Lydian, Mixolydian, `WholeTone`) across an adjustable octave range.

## Inputs

- **`clock`**: Clock trigger input (rising edge triggers shift register advance)
- **`slip`**: Bit slip probability (0.0 = locked loop, 0.5 = random walk, 1.0 = inverted loop)
- **`length`**: Active shift register loop length in steps (1 to 16, default 16)
- **`scale`**: Scale quantization mode: 0=Chromatic, 1=Major, 2=Minor, 3=Pentatonic, 4=Dorian, 5=Lydian, 6=Mixolydian, 7=WholeTone
- **`root`**: Root pitch offset in semitones (0=C, 1=C#, 2=D, ..., 11=B)
- **`octaves`**: Pitch CV octave range (1.0 to 5.0 octaves)

## Outputs

- **`cv`**: Quantized 1V/Octave Pitch CV output
- **`gate`**: Rhythmic Gate output (high whenever active bit is 1)
- **`pulse`**: 2ms trigger pulse emitted on each clock step
