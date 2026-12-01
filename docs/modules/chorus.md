# Chorus Node

The Chorus node applies multi-mode modulated delay (`Classic`, `Ensemble`, `Dimension`) with BBD warmth for rich stereo width.

## Modes

- **`0` / `#classic` (`ChorusMode::Classic`)**: Coherent dual-tap opposite-phase stereo chorus (`8 ms` base delay, `±3 ms` sinusoidal excursion).
- **`1` / `#ensemble` (`ChorusMode::Ensemble`, aliases `#bbd`, `#string`, `#tri_phase`)**: Three-phase (`0°`, `120°`, `240°`) bucket-brigade string ensemble modulated by a slow chorus LFO (`rate` Hz) plus a fast vibrato LFO (`5.8 * clamp(rate, 0.4, 1.4)` Hz) with an equal-power stereo matrix balancing wide imaging and rich, comb-free mono fold-down.
- **`2` / `#dimension` (`ChorusMode::Dimension`, aliases `#spatial`, `#cross`, `#wide`)**: Cross-coupled dual-BBD triangle-LFO spatial chorus (`0.28 * rate` Hz) with opposite-channel high-passed phase relief for wide, motionless, mono-solid stereo depth.

## Inputs

- **`input`**: Audio input
- **`rate`**: LFO Rate
- **`depth`**: LFO Depth
- **`mix`**: Dry/Wet mix
- **`mode`**: Chorus mode (0: Classic, 1: Ensemble, 2: Dimension)
- **`warmth`**: BBD wet low-pass warmth (20 kHz down to 7.5 kHz)

## Outputs

- **`out`**: Chorus audio output

## Parameters

- **Rate (`rate`)**: LFO modulation frequency (`0.1` to `10.0 Hz`, default `1.0 Hz`).
- **Depth (`depth`)**: Delay modulation excursion (`0.0` to `1.0`, default `0.5`).
- **Mix (`mix`)**: Dry/wet balance (`0.0` to `1.0`, default `0.5`; click-free crossfade across modes).
- **Mode (`mode`)**: Modulation topology (`0`: `#classic`, `1`: `#ensemble`, `2`: `#dimension`, default `0.0`).
- **Warmth (`warmth`)**: Sample-rate-invariant 1-pole BBD wet low-pass filter (`0.0` = `20 kHz` transparent down to `1.0` = `7.5 kHz`, default `0.0`).
