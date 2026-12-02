# Compressor

Standard Dynamics Compressor with sidechain support. Reduces the dynamic range of the audio signal.

- **Threshold**: Level above which compression is applied (dB).
- **Ratio**: Amount of compression applied (input:output).
- **Attack**: Time to reach full compression (ms).
- **Release**: Time to return to zero compression (ms).
- **Knee**: Smoothness of the transition at the threshold (dB).
- **Makeup**: Output gain to compensate for volume loss (dB).
- **Auto Makeup**: Auto makeup gain (0.0 = off, 1.0 = on).

## Inputs

- **`in_signal`**: Input
- **`sidechain`**: Sidechain
- **`thresh`**: Threshold in decibels above which compression begins.
- **`ratio`**: Compression ratio (e.g., 4.0 for 4:1).
- **`attack`**: Attack time in milliseconds.
- **`release`**: Release time in milliseconds.
- **`makeup`**: Makeup gain in decibels applied after compression.
- **`knee`**: Knee width in decibels for soft knee compression.
- **`auto_makeup`**: Auto makeup gain toggle (0.0 = off, 1.0 = on).
- **`detection_mode`**: Peak vs RMS Detection mode (0.0 = Peak, 1.0 = RMS).
- **`rms_window_ms`**: Temporal averaging window size for RMS detector.
- **`lookahead`**: Lookahead time in milliseconds.
- **`sidechain_hpf`**: Legacy sidechain detector highpass cutoff in Hz.
- **`sc_hpf_hz`**: Cytomic SVF sidechain detector cutoff in Hz (20..600 Hz).
- **`range`**: Maximum gain reduction cap in decibels (0.0 = unlimited).

## Outputs

- **`out`**: Output

## Parameters

- **Threshold (`thresh`)**: Level above which compression is applied (dB). Range: -60.0 to 0.0.
- **Ratio (`ratio`)**: Amount of compression applied (input:output). Range: 1.0 to 20.0.
- **Attack (`attack`)**: Time to reach full compression (ms). Range: 0.1 to 500.0.
- **Release (`release`)**: Time to return to zero compression (ms). Range: 10.0 to 2000.0.
- **Gain (`makeup`)**: Output gain to compensate for volume loss (dB). Range: 0.0 to 24.0.
- **Knee (`knee`)**: Smoothness of the transition at the threshold (dB). Range: 0.0 to 24.0.
- **Auto Makeup (`auto_makeup`)**: Auto makeup gain (0.0 = off, 1.0 = on).
- **Lookahead (`lookahead`)**: Lookahead delay in milliseconds (0.0 to 20.0 ms).
- **Sidechain HPF (`sidechain_hpf` / `sc_hpf_hz`)**: Cytomic SVF sidechain detector cutoff frequency in Hz (`20.0` to `600.0 Hz`, `0.0` = bypass).
- **Range (`range`)**: Maximum gain reduction cap in decibels (`0.0` = unlimited, `0.0` to `60.0 dB`).
- **Sidechain Filter Mode (`sc_filter_mode`)**: Detector filter topology (`0` / `#hp` for High-Pass, `1` / `#bp` for Band-Pass).
- **Sidechain Listen (`sc_listen`)**: Audition the filtered detector key signal directly (`0.0` = normal, `1.0` = listen).
- **Auto Release (`auto_release`)**: Dual-stage program-dependent release ballistics (`0.0` = manual release, `1.0` = auto).
