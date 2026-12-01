# Tona Entrypoint Skill

Primary overview skill for working with Tona (`.tona`) files, CLI tools, `stdlib` libraries, audio QA workflows, and Rust/Node/Web embedding in Tona.

## What is covered

- End-to-end authoring loop (`tona-fmt`, `tona-render --analyze`, `--listen`, `analyze_audio.py`)
- Complete Studio-Grade starter template using embedded `stdlib/` presets and single-stage `#transparent` mastering
- Canonical `SPEC.md` grammar cheat sheet (units, bare literals, step grids, chords, modifier order, directives)
- Embedded `stdlib/` instrument, drum kit, genre kit, FX, and pattern fill index
- Expressive DSP parameters (`slop`, `analog_drift`, `head_bump`, `#ensemble`, `#dimension`, `#plate`, `Voice` syllable lyrics, `macro`, `live { }`, `VideoOut`)
- CLI command reference for `tona-render`, `tona-fmt`, `tona-measure`, and `tona-server`
- Mix routing lint rules (`W008`–`W015`, `E001`) and limiter-load budget (`< 3.0 dB`)
- Rust (`tonalang`) and npm (`tonband`, `tonband/worklet`) embedding quick reference
- Routing table linking to the 11 specialized companion skills

## Companion skills

- [tona_composition](../tona_composition/README.md) — Patterns, harmony, sections, ramps, and `song { }` timelines
- [sound_design](../sound_design/README.md) — `PolySynth`, `Fm`, `Waveguide`, and `ModalSynth` sound design
- [drum_programming](../drum_programming/README.md) — Drum synthesis, swing grooves, fills, and choke groups
- [mixing_and_routing](../mixing_and_routing/README.md) — `Bus`, sends, sidechain ducking, and spectral carving
- [audio_mastering](../audio_mastering/README.md) — Measure-first mastering loop and device translation
- [audio_analysis_qa](../audio_analysis_qa/README.md) — Objective metrics, `analyze_audio.py`, and static mix linting
- [genre_sound_engineering](../genre_sound_engineering/README.md) — Genre production targets and acoustic blueprints
- [dubstep_tona](../dubstep_tona/README.md) — Heavy bass sound design and half-time groove production
- [sampler_and_slicing](../sampler_and_slicing/README.md) — PCM playback, chopping, and time-stretching
- [live_performance_dj](../live_performance_dj/README.md) — Live scenes, `DjDeck`, `DjMixer`, and hot-swapping
- [dsp_module_development](../dsp_module_development/README.md) — Writing real-time safe DSP modules in Rust
