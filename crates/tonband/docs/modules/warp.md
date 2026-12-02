# Warp

Studio-grade non-linear time-warping and pitch-shifting audio clip processor supporting piece-wise beat-to-sample warp markers and four distinct DSP engines: **Beats** (transient-locked loop/decay modes), **Tones** (pitch-tracked Hann-windowed granular overlap-add), **Texture / Complex Pro** (formant-preserving spectral-envelope texture warping), and **Complex** (2048-point identity-phase-locked STFT phase vocoder).

## Inputs

- **`position_in`**: Transport position ramp in beats
- **`pitch`**: Clip pitch shift in semitones
- **`warp_mode`**: 0: Beats, 1: Tones, 2: Texture, 3: Complex
- **`grain_size`**: Grain size for Beats/Texture mode
- **`transient_loop_mode`**: 0: Off, 1: Forward, 2: Alternate

## Outputs

- **`audio_out`**: Warped Audio Output

## Parameters

- **`pitch`**: Pitch transposition in semitones (`-24.0` to `24.0`, default `0.0`).
- **`warp_mode`**: Time-warping algorithm (`0` / `#beats`, `1` / `#tones`, `2` / `#texture`, `3` / `#complex`, default `0`).
- **`grain_size`**: Grain window duration in milliseconds for Beats and Texture modes (`10.0` to `100.0`, default `50.0`).
- **`transient_loop_mode`**: Sub-segment looping behavior between transients in Beats mode (`0` / `#off`, `1` / `#forward`, `2` / `#alternate`, default `0`).
