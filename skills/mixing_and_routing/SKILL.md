---
name: mixing_and_routing
description: Construct clean audio signal graphs, Bus sends, dynamic spectral carving (SpectralDemask), keyed sidechain ducking, Mid/Side matrixing, and mix { } tables in Tona. Use when wiring buses, FX sends, sidechains, or fixing fan-out amplification and graph topology lints. Don't use for synthesizer voice design (use sound_design) or final LUFS/device-translation mastering (use audio_mastering).
---

# Audio Graph Mixing & Routing Architecture

This skill covers device chains, `Bus(...)` grouping, `mix { }` tables, canonical `->` signal/modulation routing, dynamic spectral unmasking, sidechain compression, and Mid/Side processing in Tona.

---

## 1. Device Chains, `Bus(...)` & Canonical `->` Routing (`SPEC.md` §§9–11)

Tona evaluates audio processing graphs as a Directed Acyclic Graph (DAG). Inline per-track effects use `.device(...)` chains, group and return channels use `Bus(...)`, and explicit node-to-node audio and modulation cables use canonical `->`:

```tona
// Audio stream routing:

kick -> drum_bus

// Parameter modulation routing (depth in target units):
lfo * 400hz -> filter.cutoff
```

### The Terminal Bus Convention

Tracks declared with `.device(...)` chains and `mix { }` rows route to the master bus automatically; explicit node pipelines terminate into `out`:

```tona
sub_bus -> master_chain
```

---

## 2. Preventing the Shared FX Fan-Out Amplification Bug

A common topology trap in audio graphs:

- **The Bug**: Routing multiple tracks into a shared inline effect node and fanning its output to several downstream nodes.
- **The Consequence**: Connected signals fan out across downstream paths, multiplying gain by $2\times$ to $5\times$ ($+6\text{ dB}$ to $+14\text{ dB}$) and introducing comb filtering.
- **The Rule**: Attach dedicated `.device(...)` chains per track, sum groups with `Bus(a, b, ...)`, and place shared spatial effects on return buses (`space = Bus().reverb(room: 0.85)`) fed via `mix { }` sends:

```tona
// Dedicated per-track chains summed at an explicit group bus:

lead -> lead_eq -> lead_delay -> synth_bus
pad -> pad_filter -> pad_reverb -> synth_bus
synth_bus -> out
```

---

## 3. Dynamic Spectral Unmasking (`SpectralDemask`)

Broadband sidechain volume ducking lowers the entire level of a bass whenever the kick hits. `SpectralDemask(amount:)` performs dynamic multi-band frequency carving, attenuating only the bands masked by the sidechain trigger while leaving unmasked midrange and presence intact:

```tona
kick   = Drum(#kick, punch: 0.92)
bass   = PolySynth(waveform: #saw, cutoff: 650hz)
demask = SpectralDemask(amount: 0.65)

// Route kick into demask sidechain trigger and bass through main input:
kick -> demask.sidechain
kick -> drum_bus
bass -> demask -> bass_bus
```

---

## 4. Keyed Sidechain Ducking (`kick.duck(...)` & `Compressor`)

For rhythmic volume pumping (pads, chords, or drop basses), use the concise `kick.duck(pad, amount: 0.75, release: 120ms)` helper (`SPEC.md` §10) or wire an explicit `Compressor` `.sidechain` port:

```tona
kick     = Drum(#kick)
pad      = PolySynth(waveform: #pad)
pad_duck = Compressor(thresh: -16db, ratio: 4, attack: 4ms, release: 140ms)

// 1. Send kick as key trigger:
kick -> pad_duck.sidechain
kick -> out

// 2. Pass pad through compressor:
pad -> pad_duck
```

> [!WARNING]
> Routing multiple audio signals directly into a compressor's main input (`kick -> comp` and `pad -> comp`) causes static summing compression, not sidechain ducking. The mix topology linter flags this as `W008`.

---

## 5. Mid/Side Matrixing (`MidSide`) & `mix { }` Tables

`MidSide` separates mono center ($M = \frac{L+R}{2}$) from stereo side ($S = \frac{L-R}{2}$), letting you anchor low-mid punch while controlling stereo width without mono cancellation:

```tona
ms_matrix = MidSide(mid_gain: 1.08, side_gain: 0.92, width: 1.15, mode: 2)

synth_bus -> ms_matrix -> master_bus
```

---

## 6. Master Bus

`out` is the engine `MasterBus`. By default it is spectrally flat (`0db` EQ), centres the low end below `120hz` in mono, applies gentle `1.5:1` glue compression, and limits true peak at `-1.2db`, keeping the exciter, spectral balancer, and loudness normaliser bypassed. Declare it explicitly to shape master EQ, select an opt-in character preset (`#club`, `#warm`, `#dynamic`, `#cinematic`), or adjust the ceiling, and send the mix bus straight to `out`. A clipper, compressor, and limiter chained in front of it masters the track twice (`W015`).

```tona
// 1. Frequency-dependent stereo widening on the mix bus:

mix_imager = StereoImager(width: 1.22, haas_ms: 10ms, freq_width: 0.45)

// 2. The engine master (tone lives in eq_low_gain / eq_peak1_gain / eq_peak2_gain / eq_high_gain):
master = MasterBus(preset: #transparent)

// Connect the mix bus to the master:
mix_bus -> mix_imager
```

Check how hard the limiter works with the 6 dB test in `genre_sound_engineering` Pillar V.
