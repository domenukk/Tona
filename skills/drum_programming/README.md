# Drum Programming & Groove Engineering Skill

Guide for programming drum circuits, sample articulation, and rhythmic grooves in Tona.

## What is covered

- `Drum` synthesized voices (`#kick`, `#snare`, `#hat_closed`, `#hat_open`, `#clap`, `#rim`, `#tom`, `#ride`, `#crash`, `#shaker`)
- Circuit parameters: pitch dive, snare snap, hi-hat `choke:` groups, and clap spread
- Groove timing: `swing:` (`0` straight, `0.15` light, `0.35` heavy), `groove:` templates, and `x(k, n)` Euclidean polyrhythms
- Breakbeat chopping with `Sample("...").slice(16, choke: true)` and `.rev`
- Interlocking percussion and transient spike prevention

## Related skills

- [tona_composition](../tona_composition/README.md) - Rhythmic arrangement and timeline sections
- [mixing_and_routing](../mixing_and_routing/README.md) - Dynamic spectral de-masking between kick and bass
- [sampler_and_slicing](../sampler_and_slicing/README.md) - PCM sample kits and audio chop workflows
