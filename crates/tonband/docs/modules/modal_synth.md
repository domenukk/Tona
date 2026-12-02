# `ModalSynth`

8-voice polyphonic physical-modeling modal resonator synthesizer simulating struck bars, cast bronze bells, orchestral timpani, membranes, and plates.

## Overview

`ModalSynth` (`ModalSynthNode`) renders up to 8 simultaneous stereo voices (a primary stereo resonator bank plus 7 supplemental polyphonic voices on desktop/WebAssembly; 2 total voices on embedded `target_os = "none"`), each driven by up to 24 parallel second-order `f64` resonators. Voices are excited by a sample-rate-invariant Hertzian half-sine mallet contact pulse plus interpolated contact noise (or external audio routed to `in`), with velocity-to-mallet-hardness upper-mode shading, smooth click-free polyphonic voice reclamation, and physical `NoteOff` damper envelopes on damped instruments (`MarimbaBar` bar damping, `TonaBar` felt damper, and `TimpaniHead` hand muffle).

## Material Presets

- **`0` — `Metal` (`#metal`, aliases: `#steel`, `#iron`, `#bell`)**: Near-harmonic metallic bar with subtle Euler-Bernoulli stiffness inharmonicity.
- **`1` — `Wood` (`#wood`, aliases: `#rosewood`, `#marimba`)**: Uniform free-free wooden bar transverse modes with rapid high-frequency decay.
- **`2` — `Glass` (`#glass`, aliases: `#crystal`, `#celesta`)**: Crystalline blown-glass resonator with widely spaced luminous upper modes.
- **`3` — `Membrane` (`#membrane`, aliases: `#drum`, `#ceramic`, `#clay`)**: Unloaded circular drum membrane tuned to Bessel-function radial/azimuthal zeros.
- **`4` — `MarimbaBar` (`#marimba_bar`, aliases: `#arch_wood`, `#concert_marimba`)**: Arch-undercut concert Honduras rosewood marimba bar (`1 : 4 : 9.88`) with coupled cylindrical Helmholtz resonator warmth and gentle `NoteOff` bar damping (`~0.36 s` `T60`).
- **`5` — `TonaBar` (`#tona_bar`, aliases: `#vibraphone`, `#aluminum`)**: Arch-undercut concert aluminum vibraphone bar (`1 : 4 : 10.02`) with long ring and `NoteOff` felt-bar damper (`~0.42 s` `T60`).
- **`6` — `BronzeBell` (`#bronze`, aliases: `#carillon`, `#church_bell`, `#tubular`)**: 5-point-tuned cast bronze church/orchestral bell (`0.5` hum, `1.0` prime, `1.189` minor-third tierce doublet, `1.5` quint, `2.0` nominal, plus upper crown clang).
- **`7` — `TimpaniHead` (`#timpani`, aliases: `#kettledrum`, `#kettle`)**: Air-loaded parabolic copper-bowl concert timpani (`1 : 1.50 : 2.00 : 2.44 : 2.89`) with sub-fundamental bowl air thump and gentle `NoteOff` muffle (`~0.92 s` `T60`).

## Inputs

- **`in`**: Excitation Input
- **`midi`**: MIDI Input
- **`freq`**: Fundamental Frequency
- **`damping`**: Global Decay Multiplier
- **`brightness`**: Higher-Mode Attenuation
- **`material`**: Material Preset (0=Metal 1=Wood 2=Glass 3=Membrane 4=MarimbaBar 5=TonaBar 6=BronzeBell 7=TimpaniHead)
- **`mix`**: Dry/Wet Mix

## Outputs

- **`out`**: Mono/Stereo Output
