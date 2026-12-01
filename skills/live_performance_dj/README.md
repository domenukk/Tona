# Live Performance & DJ Modules Skill

Guide for live scene launching, section morphing, console commands, DJ DSP modules, and hot-reload in Tona.

## What is covered

- Declarative `live { }` blocks, launch quantization, follow actions, and section `morph:` / `morph_curve:` (`SPEC.md` §§12, 16.1)
- Interactive live console commands (`play`, `stop`, `go`, `loop`, `back`, `record`) and performance capture into `song { }` (`SPEC.md` §16.2–16.3)
- Bipolar `.dj_filter` (`DjFilter`), `DjDeck` (slip mode, scratch inertia, loop rolls, spin-up/brake, phase sync), `DjMixer` (`#linear`, `#constant_power`, `#cut` crossfader curves), and `macro` controls
- Last-known-good error resilience and bar-quantized hot-reload in `AudioRuntime` (`SPEC.md` §20.1)

## Related skills

- [tona_composition](../tona_composition/README.md) - Writing sections, macros, and arrangements
- [mixing_and_routing](../mixing_and_routing/README.md) - Bus grouping, EQ, and signal chain routing
