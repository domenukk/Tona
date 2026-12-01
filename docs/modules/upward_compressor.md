# Upward Compressor Module

Upward dynamics compressor and low-level detail booster that amplifies signals falling below a threshold without compressing peak transients.

## Description

The `UpwardCompressor` module provides upward dynamic range compression. Unlike traditional downward compressors that attenuate signals above a threshold, an upward compressor raises the gain of low-level signals falling _below_ the threshold.

Loud transients above $T_{\text{dB}}$ pass through completely unmodified ($0\text{ dB}$ gain adjustment), preserving punch and dynamic impact. Low-level ambient details, reverb tails, subtle acoustic harmonics, and room acoustics below $T_{\text{dB}}$ are smoothly boosted by $(1 - 1/R)(T_{\text{dB}} - E_{\text{dB}})$, capped at `max_boost_db` to keep the noise floor controlled.

$$\text{Gain}_{\text{dB}} = \begin{cases} 0 & \text{if } E_{\text{dB}} \ge T_{\text{dB}} \\ \min\big(\text{max\_boost\_db},\ (1 - 1/R)(T_{\text{dB}} - E_{\text{dB}})\big) & \text{if } E_{\text{dB}} < T_{\text{dB}} \end{cases}$$

## Inputs

- **`in`**: Audio input
- **`threshold`**: Upward compression threshold in dB (default -24 dB, range -60..0 dB)
- **`ratio`**: Compression ratio (default 2.0, range 1.0..20.0)
- **`attack`**: Attack time constant in seconds (speed to drop boost on loud incoming signals, default 0.010 s)
- **`release`**: Release time constant in seconds (speed to apply boost on quiet tails, default 0.100 s)
- **`max_boost_db`**: Maximum upward gain boost ceiling in dB (default 18 dB, range 0..36 dB)
- **`knee`**: Soft knee width in dB (default 3.0 dB, range 0..12 dB)
- **`mix`**: Dry / Wet mix balance (default 1.0, range 0.0..1.0)
- **`gain`**: Master output linear makeup gain (default 1.0, range 0.0..4.0)

## Outputs

- **`out`**: Upward compressed audio output
