# `MultiTapDelay` Module

Multi-tap polyrhythmic delay line with 8 configurable delay taps, per-tap pitch shifting, reverse playback, macro rhythmic presets, and stereo pan spread.

## Description

The `MultiTapDelay` module provides 8 independent delay taps with individual time ratios, gain attenuation, stereo panning, pitch shifting ($\pm 12\text{ semitones}$), and reverse playback. It supports rhythmic macro presets (`Straight`, `Dotted`, `Triplet`, `GoldenRatio`, `Fibonacci`, `Exponential`, `PingPong`, `Custom`), 1-pole high-frequency damping filter, and master feedback.

## Inputs

- **`in`**: Audio input
- **`time`**: Base delay time in milliseconds
- **`feedback`**: Feedback amount of the summed taps (loop gain is normalised to at most this value)
- **`mix`**: Dry / Wet mix balance
- **`damping`**: High frequency feedback damping
- **`spread`**: Stereo tap pan spread
- **`pattern`**: Tap rhythmic pattern macro preset (0: Straight, 1: Dotted, 2: Triplet, 3: `GoldenRatio`, 4: Fibonacci, 5: Exponential, 6: `PingPong`, 7: Custom)

## Outputs

- **`out`**: Multi-Tap stereo delayed output
