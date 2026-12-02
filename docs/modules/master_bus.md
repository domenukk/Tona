# `MasterBusNode`

The `MasterBusNode` integrates spectral balancing, 4-band EQ, exciter, sub-bass mono-maker, glue compression, true-peak limiting, and BS.1770 metering.

### Mastering Presets (`preset` / `style`, `0..=5`)

- **`0` / `#default` (`Default`)**: Spectrally neutral, dynamics-preserving zero-config mastering profile — flat `0.0 dB` across all 4 EQ bands, `exciter_off = 1.0`, `balance_off = 1.0`, `loudness_off = 1.0` (nominal `loudness_target = -14.0 LUFS` when explicitly enabled via `loudness_off: 0`), `mono_off = 0.0` (`120 Hz` sub-bass mono, `mono_width = 1.0`), gentle glue compressor (`comp_thresh = -14.0 dB`, `comp_ratio = 1.5`, `comp_attack = 25.0 ms`, `comp_release = 160.0 ms`, `comp_knee = 6.0 dB`, `comp_makeup = 0.0 dB`, `comp_sc_hpf = 110.0 Hz`), and a unified streaming-safe ceiling (`limiter_ceiling = -1.2 dB`, `maximizer_ceiling = -1.2 dBTP`, `maximizer_drive = 0.0 dB`).
- **`1` / `#club` (`Club`)**: Punchy EDM/club profile (`135 Hz` sub-mono, `1.15` width, `-13 dB` / `1.7:1` glue with `85 Hz` SC HPF, `-9.5 LUFS` target).
- **`2` / `#warm` (`Warm`)**: Smooth analog/vintage contour (`110 Hz` sub-mono, `0.95` width, slow `45 ms / 240 ms` soft-knee glue, `-11.5 LUFS` target).
- **`3` / `#dynamic` (`Dynamic`)**: Open acoustic/classical/jazz profile (exciter bypassed, `1.25:1` gentle compression, `-14.0 LUFS` target).
- **`4` / `#cinematic` (`Cinematic`)**: Wide soundtrack profile (`1.30` width, extended `12 kHz` air, `-12.5 LUFS` target).
- **`5` / `#transparent` (`Transparent`)**: Uncolored flat reference mastering profile — `0.0 dB` across all 4 EQ bands, `exciter_off = 1.0`, `balance_off = 1.0`, `loudness_off = 1.0`, `mono_off = 0.0` (`120 Hz` sub-mono, `mono_width = 1.0`), transparent glue compressor (`comp_thresh = -14.0 dB`, `comp_ratio = 1.5`, `comp_attack = 25.0 ms`, `comp_release = 160.0 ms`, `comp_knee = 6.0 dB`, `comp_makeup = 0.0 dB`, `comp_sc_hpf = 110.0 Hz`), and a single clean ceiling (`limiter_ceiling = -1.2 dB`, `maximizer_ceiling = -1.2 dB`, `maximizer_drive = 0.0 dB`).

### Sidechaining

The `MasterBus` compressor supports a sidechain input via the secondary audio port. When populated, the compressor's envelope detector drives gain reduction from the sidechain signal.

## Inputs

- **`in`**: Main Mix In
- **`sidechain`**: Comp Sidechain

## Outputs

- **`out`**: Master Out
