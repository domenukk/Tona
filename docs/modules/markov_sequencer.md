# Markov Sequencer Module

Markov chain melodic generator producing scale-compliant, musically coherent pitch CV sequences using 1st-order transition matrices with temperature control.

## Description

The `MarkovSequencer` module models voice-leading probabilities using 12-state Markov transition matrices filtered dynamically against the active musical scale:

- **`PopLead` (0)**: Stepwise melodic motion, strong attractions toward 3rds, 5ths, and tonic resolutions.
- **`AcidBass` (1)**: Root pitch repetitions, minor 3rds, 4ths, 5ths, minor 7ths, and octave hops.
- **`JazzWalking` (2)**: Chromatic approach notes ($\pm 1$ semitone), walking whole-tones, and cycle-of-fifths intervals.
- **`AmbientDrift` (3)**: Open consonant intervals (perfect 5ths, 4ths, 9ths, major 7ths, and octaves).

On each clock trigger, transition weights are filtered by scale degree membership (e.g. Dorian, Minor, Pentatonic), scaled by the randomness temperature factor, and sampled to emit quantized 1V/Oct CV, gate, and trigger pulse signals.

## Inputs

- **`clock`**: Audio trigger input (rising edge triggers state transition)
- **`matrix`**: Preset matrix selection: 0=PopLead, 1=AcidBass, 2=JazzWalking, 3=AmbientDrift
- **`scale`**: Scale quantization mode: 0=Chromatic, 1=Major, 2=Minor, 3=Pentatonic, 4=Dorian, 5=Lydian, 6=Mixolydian, 7=WholeTone
- **`root`**: Root pitch offset in semitones (0=C, 1=C#, 2=D, ..., 11=B)
- **`octaves`**: Pitch CV octave range (1.0 to 5.0 octaves)
- **`randomness`**: Temperature/randomness factor (0.0=deterministic highest weight, 1.0=standard Markov weights, 2.0=flattened distribution)

## Outputs

- **`cv`**: Quantized 1V/Octave Pitch CV output
- **`gate`**: Rhythmic Gate output active on step
- **`pulse`**: 2ms trigger pulse emitted on each transition
