# Tona Composition Skill

Guide for writing, structuring, and arranging canonical musical compositions in Tona.

## What is covered

- Canonical block order, song settings (`bpm:`, `meter:`, `root:`, `scale:`, `groove:`, `swing:` `0..1`), and `.device(...)` track chains
- Tag-first `#section LENGTH` blocks, `< #base` inheritance, sub-blocks (`at`, `last`, `every`), and `song { }` timelines
- Rhythmic library methods (`.four()`, `.backbeat()`, `.offbeat()`, `.eighths()`, `.roll()`) and step glyphs (`X`, `x`, `o`, `_`, `~`, `x(k, n)`)
- Non-sounding `harmony [...]` timelines, chord symbols, `.arp(...)` (`#up #down #updown #random #converge #diverge`), and scale degrees
- Per-step parameter locks (`C2(cutoff: 400hz)`) and portamento glides (`C1->Eb1`)
- Perceptual parameter ramps (`#smooth`, `#lin`, `#exp`, `#step`), `Bus(...)` groups/returns, and `mix { }` tables

## Related skills

- [sound_design](../sound_design/README.md) - Synthesizer architecture and preset sound design
- [drum_programming](../drum_programming/README.md) - Drum circuit modeling and groove engineering
- [mixing_and_routing](../mixing_and_routing/README.md) - Signal chains, sidechain ducking, and DAG routing
- [audio_mastering](../audio_mastering/README.md) - Multi-device translation and loudness optimization
