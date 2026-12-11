# Spatial3d

Zero-allocation 3D binaural emitter node (`feature = "spatial-3d"`, included in `game-audio` and `all_modules`).

Combines:

- Temperature-adjusted speed-of-sound (`343 m/s` at `20 °C`) Hermite cubic fractional propagation delay
- Exact ISO 9613-1 distance, temperature, and humidity air-absorption lowpass filtering
- Dynamic wall occlusion and vehicle cabin-seal dual-stage lowpass + broadband attenuation
- Spherical-head Woodworth ITD/ILD and elevation pinna-notch binaural HRTF decoding

## Inputs

- `in` (Audio, required): Mono or stereo input (summed to mono before binaural projection).
- `distance` (Control, `0.0..=500.0`, default `1.5`): Distance from listener in meters.
- `azimuth` (Control, `-PI..=PI`, default `0.0`): Head-relative azimuth in radians (`+PI/2` = left).
- `elevation` (Control, `-PI/2..=PI/2`, default `0.0`): Head-relative elevation in radians (`+PI/2` = up).
- `occlusion` (Control, `0.0..=1.0`, default `0.0`): Wall/obstacle occlusion factor.
- `cabin_seal` (Control, `0.0..=1.0`, default `0.0`): Vehicle cabin seal factor.
- `temperature_c` (Control, `-40.0..=60.0`, default `20.0`): Ambient air temperature in degrees Celsius.
- `humidity_pct` (Control, `1.0..=100.0`, default `50.0`): Ambient relative humidity percentage.

## Outputs

- `out` (Audio): Binaural stereo output.
