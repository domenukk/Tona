# Sampler & Audio Slicing Skill

Guide for PCM audio sample playback, transient chopping, time-stretching, resampling, and sampler kits in Tona.

## What is covered

- Loading PCM WAV samples with canonical `Sample("path", ...)` (`SPEC.md` §14.1)
- Equal-division (`.slice(16)`), transient (`.slice(#transients)`), and windowed (`start:`, `end:`) slicing
- Per-step slice articulation: `0(pitch: +2semitones)`, `6.rev`, `cutoff` locks, and click-free envelopes
- Timeline audio warping (`Audio(warp: #complex)`), `Warp(...)`, and in-memory `resample(...)` bounces
- Assembling multi-sample drum kits summed through `Bus(...)`

## Related skills

- [drum_programming](../drum_programming/README.md) - Drum machine sequencing and breakbeat grooves
- [tona_composition](../tona_composition/README.md) - Arranging sliced patterns in timeline sections
