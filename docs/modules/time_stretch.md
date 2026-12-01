# Time Stretch

Phase-vocoder and granular time-stretching and pitch-shifting processor (`TimeStretch`).

## Inputs

- **`in`**: Input Audio Stream
- **`time_ratio`**: Time ratio / speed multiplier (1.0 = normal speed, 2.0 = half speed)
- **`pitch`**: Pitch shift in semitones (-24 to +24)
- **`mode`**: 0: Beat-Sync, 1: Complex, 2: Texture
- **`grain_size`**: Grain size for Texture mode
- **`formant_preserve`**: Formant preservation (0: off, 1: on)
- **`transient_sensitivity`**: Transient locking sensitivity

## Outputs

- **`out`**: Stretched Output

## Parameters

- **`time_ratio`**: Playback time stretch ratio (`0.25` to `4.0`, default `1.0`).
- **`pitch`**: Pitch shift in semitones (`-24.0` to `+24.0`, default `0.0`).
- **`mode`**: Stretch algorithm (`0` = Phase Vocoder, `1` = Granular).
- **`grain_size`**: Grain window duration in milliseconds (`5.0` to `250.0`).
