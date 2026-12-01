# Frozen Track

Plays pre-rendered (frozen) audio tracks to save CPU at full 32-bit floating-point precision and native engine sample rate.

Supports both in-memory 32-bit float playback and zero-allocation disk-backed WAV streaming via `SeekableStreamConsumer` on `SharedDiskStreamPool`, synchronizes playback position automatically with transport seeks, and applies smooth `gain` control (`0.0..=2.0`) with zero real-time mutexes or allocations.

## Inputs

- None

## Outputs

- **`out`**: Frozen Audio Output
