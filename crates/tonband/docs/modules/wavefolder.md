# Wavefolder Node

The Wavefolder node applies wavefolding distortion, reflecting the signal at boundaries to create rich harmonic content. Fold corners are anti-aliased with first-order periodic antiderivative anti-aliasing (ADAA), and 2x oversampling is enabled by default (`oversample = 1`) to suppress high-frequency aliasing clicks.

## Inputs

- **`input`**: Audio input
- **`folds`**: Number of folds
- **`symmetry`**: Symmetry offset
- **`mix`**: Dry/Wet mix
- **`oversample`**: 2x oversampling (0=Off, 1=On, default 1)

## Outputs

- **`out`**: Audio output
