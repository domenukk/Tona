# External Hardware FX

Sample-accurate external hardware insert send/return loop (`ExternalHardwareFx`) with 13-tone MTDM round-trip latency calibration and automatic graph PDC reporting (`latency_samples_impl`).

Handles polarity-inverted, attenuated, or noisy outboard send/return loops without false impulse triggers, exposes fractional latency and polarity diagnostics, and automatically reports the measured loop latency into `AudioThreadState`'s Plugin Delay Compensation graph.

## Inputs

- **`in_audio`**: Audio from track
- **`return_audio`**: Audio returned from hardware

## Outputs

- **`out`**: Audio sent to hardware / return output
