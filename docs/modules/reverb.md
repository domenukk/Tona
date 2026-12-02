# Reverb Module

Multi-mode stereo reverberator offering Hall FDN, Spring, Shimmer, studio Plate, and 1980s Gated reverb.

## Description

The Reverb module combines a zero-allocation 8-tap asymmetric stereo early-reflection network (`er_level`, `7..48 ms`), a 4-stage series Schroeder allpass input diffuser, and an 8-line quadrature-modulated Householder FDN supporting both exact sample-rate-invariant physical `rt60` decay calibration (`g_i = 10^(-3 * d_i / (f_s * T_60))`) and continuous zero-allocation room `size` scaling (`0.25x` to `2.0x`), alongside dedicated Spring, Shimmer, studio Plate, and input-triggered nonlinear Gated modes.

## Features

- **Five Algorithms (`mode`)**: `0` `#hall`/`#fdn`, `1` `#spring`, `2` `#shimmer`, `3` `#plate` (`0.72 * size` modal density, `g = 0.75` diffusion, bright HF sheen), and `4` `#gated` (dense early+FDN cluster with input-triggered `80..600 ms` hold and click-free `35 ms` raised-cosine gate close).
- **Physical `rt60` Calibration**: Sample-rate-invariant per-line Jot FDN loop gains across `44.1 / 48 / 96 kHz` when `rt60 > 0.01 s`, leaving legacy `decay` untouched at default `0.0 s`.
- **Zero-Allocation `size` & `er_level`**: Smooth tank/diffuser scaling (`0.25..=2.0`) and 8-tap asymmetric stereo early reflections tapped directly off the pre-delay ring buffers.
- **Multi-Band Decay & Stereo Control**: Independent `low_rt60_mult`, `high_damping_hz`, `damping`, `pre_delay`, and mono-compatible Mid/Side `width`.

## Inputs

- **`in`**: Stereo Input
- **`mix`**: Mix (0-1)
- **`decay`**: Decay (0-1)
- **`damping`**: Damping (0-1)
- **`pre_delay`**: Pre-Delay (ms)
- **`width`**: Width (0-2)
- **`mode`**: Reverb Mode (0: Fdn, 1: Spring, 2: Shimmer, 3: Plate, 4: Gated)
- **`tension`**: Spring tension
- **`shimmer`**: Shimmer amount
- **`send_level`**: Output/send level (0-1). 1.0 = unity/neutral.
- **`mod_rate`**: FDN LFO modulation rate in Hz
- **`mod_depth`**: FDN LFO fractional delay modulation depth in samples
- **`low_rt60_mult`**: Low-frequency (< 250 Hz) RT60 decay time multiplier
- **`high_damping_hz`**: High-frequency damping crossover cutoff in Hz
- **`rt60`**: Physical RT60 decay time in seconds (0 = use decay)
- **`size`**: Room/tank delay-line size multiplier (0.25-2.0)
- **`er_level`**: Discrete multi-tap stereo early-reflection blend level (0-1)

## Outputs

- **`out`**: Stereo Output

## Parameters

- **Mix (`mix`)**: Balance between dry and wet signal (`0.0` to `1.0`, default `0.3`).
- **Decay (`decay`)**: Legacy feedback decay (`0.0` to `0.999`, default `0.5`) when `rt60 <= 0.01 s`; controls gated hold (`120..480 ms`) in `#gated` mode.
- **Damping (`damping`)**: High-frequency absorption (`0.0` to `0.999`, default `0.5`).
- **Pre-Delay (`pre_delay`)**: Delay before reverb onset (`0.0` to `200.0 ms`, default `20.0 ms`).
- **Width (`width`)**: Mid/Side stereo spread of the wet signal (`0.0` = exact mono to `2.0` = extra-wide, default `1.0`).
- **Mode (`mode`)**: Reverb algorithm (`0` `#hall`/`#fdn`, `1` `#spring`, `2` `#shimmer`, `3` `#plate`, `4` `#gated`).
- **Tension (`tension`)**: Spring dispersion/delay tension (`0.0` to `1.0`, default `0.5`).
- **Shimmer (`shimmer`)**: Octave-up dual-grain shimmer feedback/mix (`0.0` to `1.0`, default `0.5`).
- **Send Level (`send_level`)**: Smoothed post-reverb output trim (`0.0` to `1.0`, default `1.0`).
- **Mod Rate (`mod_rate`)**: Quadrature tank LFO rate (`0.0` to `10.0 Hz`, default `0.35 Hz`).
- **Mod Depth (`mod_depth`)**: Quadrature tank LFO depth (`0.0` to `32.0 samples`, default `1.8`).
- **Low RT60 Multiplier (`low_rt60_mult`)**: Sub-`250 Hz` decay multiplier (`0.2` to `4.0`, default `1.0`).
- **High Damping Hz (`high_damping_hz`)**: High-frequency absorption cutoff (`500.0` to `20000.0 Hz`, default `6800.0 Hz`).
- **RT60 (`rt60`)**: Physical `-60 dB` decay time in seconds (`0.0` to `30.0 s`, default `0.0 s`).
- **Size (`size`)**: Zero-allocation tank and input-diffuser delay length scale (`0.25` to `2.0`, default `1.0`).
- **Early Reflections (`er_level`)**: Discrete stereo room reflection cluster level (`0.0` to `1.0`, default `0.0`).
