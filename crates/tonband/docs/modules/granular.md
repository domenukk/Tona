# Granular Sampler

A state-of-the-art Granular Synthesizer module that splits an audio recording into tiny grains to reassemble them wildly.

## Parameters

- **Pos**: Scan position (normalized 0 to 1). Maps to the starting sample offset.
- **Spray**: Spray position. Amount of random jitter applied to grain spawn positions.
- **Size**: The duration of each spawned grain (in milliseconds).
- **Dens**: The density of grain spawning (in Hertz, or grains per second).
- **Pitch**: Synthesizer pitch shift in semitones (-48 to +48).
- **P.Spry**: Randomization of each grain's pitch around the center (in semitones).
- **Pan**: Randomization of the stereo pan position for each grain.

## Usage

Simply connect an audio/file trigger or load a sample via the UI button, and the granular cloud will begin looping indefinitely.

## Inputs

- **`position`**: Pos
- **`spray`**: Spray
- **`size`**: Grain size (ms)
- **`density`**: Dens
- **`pitch`**: Pitch
- **`pitch_spray`**: P.Spry
- **`pan_spray`**: Pan
- **`gate`**: Gate
- **`x`**: X
- **`y`**: Y
- **`z`**: Z
- **`spatial_mode`**: Mode
- **`midi`**: MIDI
- **`envelope`**: Env
- **`reverse_prob`**: Reverse Prob

## Outputs

- **`out`**: Out
