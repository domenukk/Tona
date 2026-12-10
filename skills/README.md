# Tona & Tonband Skills Library

Developer and sound engineering reference guides for Tona, TonaRack, `tonalang` (`.tona`), and `tonband`.

## Available Skills

| Skill                                                       | Focus Area               | Description                                                                                            |
| :---------------------------------------------------------- | :----------------------- | :----------------------------------------------------------------------------------------------------- |
| [tona](tona/SKILL.md)                                       | Start Here / Overview    | End-to-end Tona (`.tona`) syntax, `stdlib` catalog, CLI tools, vocals, macros, mastering, and SDK.     |
| [audio_mastering](audio_mastering/SKILL.md)                 | Mastering & Translation  | Multi-device playback translation, missing fundamental, mono compatibility, and target LUFS profiles.  |
| [tona_composition](tona_composition/SKILL.md)               | Tona Composition         | Project syntax, sections, melodic sequencing, rhythmic methods, and master bus routing.                |
| [sound_design](sound_design/SKILL.md)                       | Synthesizer Sound Design | Subtractive, FM, modal, wavetable, and wavefolder synthesis architectures.                             |
| [drum_programming](drum_programming/SKILL.md)               | Drum Circuits & Grooves  | Drum synthesis, sample articulation, swing grooves, micro-timing offsets, and Euclidean rhythms.       |
| [dubstep_tona](dubstep_tona/SKILL.md)                       | Dubstep & Bass Music     | Half-time drum grooves, 200 Hz snare fundamentals, multi-rate FM bass modulation, fills, and sub mono. |
| [genre_sound_engineering](genre_sound_engineering/SKILL.md) | Multi-Genre Production   | Genre-specific production targets, timbre selection, low-mid EQ cuts, and playback translation.        |
| [mixing_and_routing](mixing_and_routing/SKILL.md)           | Mixing & Audio Graphs    | Signal flow, DAG topology, dynamic EQ unmasking, sidechain ducking, and Mid/Side processing.           |
| [dsp_module_development](dsp_module_development/SKILL.md)   | Rust Engine Development  | Real-time safe audio modules, SIMD vectorization, and fast math in `tonband`.                          |
| [audio_analysis_qa](audio_analysis_qa/SKILL.md)             | Audio QA & Verification  | Automated test suites, EBU R128 LUFS metering, True Peak estimation, and defect detection.             |
| [sampler_and_slicing](sampler_and_slicing/SKILL.md)         | Sampler & Audio Clips    | PCM sample playback, slice chopping, timestretching with `WarpNode`, and 16-pad sampler kits.          |
| [live_performance_dj](live_performance_dj/SKILL.md)         | DJ Decks & Live Coding   | 4-channel DJ decks, 3-band EQ kill switches, bipolar filter sweeps, and live code hot-swapping.        |

## Authoring Conventions

- Save user-requested songs to the user's chosen path, working directory, or a local output directory — do **not** place new songs into `examples/` unless explicitly adding a repository example.
- Keep all skills and companion scripts portable and self-contained: never hardcode model names, specific artist names, hostnames, or proprietary/internal infrastructure.

## Verification & Testing

Run the skills verification suite:

```bash
# Verify skill YAML frontmatter, line limits, and compile every code block
python3 scripts/verify_skills.py

# Run Rust regression test verifying code snippets compile through tonalang
cargo test -p tonalang --test skills_verification_test -- --test-threads=2
```
