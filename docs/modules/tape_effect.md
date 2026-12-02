# Tape Effect Module

The Tape Effect module (Tape Vibe) simulates analog tape saturation, hysteresis, HF self-erasure, head bump, wow, and capstan flutter.

## Description

This module provides program-level-calibrated analog magnetic saturation (`~ -18 dBFS` auto-gain compensated, continuous $C^1$ drive law), 1-state coercive hysteresis memory, level-dependent HF gap self-erasure (`> 3 kHz`), a sample-rate-invariant `72 Hz` playback-head contour (`head_bump`), and transport pitch modulation (wow and capstan flutter) via a cubic-Hermite circular delay line with phase-aligned 2x oversampling.

## Features

- **Calibrated Magnetic Saturation & Hysteresis**: Continuous $C^1$ drive mapping with `-18 dBFS` program auto-gain compensation, 1-state remanence hysteresis, and dynamic HF self-erasure that smoothly rounds hot high-frequency transients.
- **Playback Head Bump**: Sample-rate-invariant `72 Hz` resonant playback-head contour up to `+3.5 dB` (`0.0` = bit-transparent bypass).
- **Wow & Capstan Flutter**: Low-frequency motor wow and realistic capstan flutter (`8.5 Hz` default, proportional speed modulation) across a Hermite-interpolated transport line.
- **Phase-Matched Dry/Wet Mix & Crackle**: Phase-aligned 2x oversampled wet/dry blend plus optional analog crackle/hiss layer.

## Inputs

- **`in`**: Audio input.

## Outputs

- **`out`**: Stereo Out with tape effect.

## Parameters

- **`drive`**: Continuous magnetic saturation drive (`0.0` to `10.0`, default `1.0`).
- **`wow_rate`**: Frequency of motor wow modulation (`0.1` to `10.0 Hz`, default `1.0 Hz`).
- **`wow_depth`**: Depth of wow pitch modulation (`0.0` to `0.2`, default `0.004`).
- **`flutter_rate`**: Frequency of capstan flutter modulation (`2.0` to `100.0 Hz`, default `8.5 Hz`).
- **`flutter_depth`**: Depth of flutter pitch modulation (`0.0` to `0.1`, default `0.002`).
- **`tone`**: Post-saturation tape head low-pass cutoff (`2000.0` to `20000.0 Hz`, default `14000.0 Hz`).
- **`mix`**: Dry/Wet balance (`0.0` to `1.0`, default `1.0`).
- **`oversample`**: Toggle phase-matched 2x saturation anti-aliasing oversampler (`0.0` to `1.0`, default `1.0`).
- **`crackle`**: Optional vinyl/oxide dust and crackle level (`0.0` to `1.0`, default `0.0`).
- **`head_bump`**: Low-frequency `72 Hz` resonant playback-head contour up to `+3.5 dB` (`0.0` to `1.0`, default `0.0`, bit-transparent bypass at `0.0`).
