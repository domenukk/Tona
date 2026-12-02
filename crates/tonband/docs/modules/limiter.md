# Limiter

A Lookahead Brickwall Limiter designed for the master bus.

## Features

- **Lookahead**: 5ms lookahead allows the limiter to anticipate peaks and reduce gain _before_ the peak occurs, ensuring effectively zero clipping (brickwall).
- **Smooth Release**: Adjustable release time for transparent operation.

## Inputs

- **`in`**: Audio In
- **`ceiling`**: Ceiling (dB)
- **`release`**: Release (ms)
- **`makeup`**: Makeup Gain (dB)
- **`oversample`**: Oversampling (0=Off, 1=On)
- **`bypass`**: Bypass Limiter (0=Active, 1=Bypassed)
- **`lookahead_ms`**: Lookahead (ms)

## Outputs

- **`out`**: Audio Out
