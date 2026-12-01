# Mixing & Audio Graph Routing Skill

Guide for routing audio graphs, dynamic spectral carving, sidechain ducking, and bus processing in Tona.

## What is covered

- Inline `.device(...)` chains, `Bus(...)` groups/returns, `mix { }` tables, and canonical `->` signal/modulation routing (`SPEC.md` §§9–11)
- Dedicated series FX chains vs shared-node fan-out amplification traps
- Dynamic frequency carving with `SpectralDemask(amount:)`
- Sidechain ducking via `kick.duck(...)` and keyed `Compressor` `.sidechain` routing
- Mid/Side matrixing (`MidSide`) and frequency-dependent stereo width (`StereoImager`)
- Single-stage master bus gain staging with `MasterBus`

## Related skills

- [audio_mastering](../audio_mastering/README.md) - Loudness, target profiles, and multi-device translation
- [tona_composition](../tona_composition/README.md) - Composition arrangement and timeline sections
- [sound_design](../sound_design/README.md) - Synthesizer sound design and patch recipes
