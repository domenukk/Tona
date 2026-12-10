# Third-Party Notices

Tona first-party crates and sources are dual-licensed under **MIT OR Apache-2.0**
(see [LICENSE](LICENSE), [LICENSE-MIT](LICENSE-MIT), and [LICENSE-APACHE](LICENSE-APACHE)).

This document summarizes the licenses and copyright notices of vendored third-party
components, weak-copyleft (`MPL-2.0`) library dependencies, permissive pure-Rust optional
feature crates, and bundled font and sample assets distributed with this repository.
**This repository contains zero GPL, LGPL, or AGPL-only dependencies across all workspace
crates, optional Cargo features, and `third_party/` directories.**

---

## 1. Vendored Dependencies (`third_party/`)

### `third_party/bevy_tasks` (`bevy_tasks`)

- **License:** `MIT OR Apache-2.0`
- **Usage:** Task scheduling utilities in desktop Bevy targets.
- **License texts:** `third_party/bevy_tasks/LICENSE-MIT` and `third_party/bevy_tasks/LICENSE-APACHE`.

---

## 2. Optional Pure-Rust Permissive Feature Backends

All optional desktop/codec/transport Cargo features use strictly permissive pure-Rust crates
with zero GPL, LGPL, or AGPL dependencies:

| Feature / Target                                            | Pure-Rust Implementation / Dependency                                                                                                                                                  | SPDX License        |
| :---------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------ |
| `tonband/link` (LAN peer clock & transport sync)            | First-party zero-`unsafe` UDP LAN peer sync (`crates/tonband/src/sync/lan_udp.rs`)                                                                                                     | `MIT OR Apache-2.0` |
| `tonband/mp3` & `tonalang/mp3` (MP3 encoding)               | `rusty_mp3` `1.2.5` (zero C/FFI, zero runtime dependencies)                                                                                                                            | `Apache-2.0`        |
| `tonband/usb-hid` (USB HID DJ deck controller transport)    | `nusb` `0.2.9` (pure-Rust OS USB backend, zero C library dependency)                                                                                                                   | `Apache-2.0 OR MIT` |
| `tonarack/vst3-export` (desktop VST3 plugin factory export) | First-party VST3 COM exporter (`crates/tonarack/src/vst3_plugin/`) via `vst3` `0.3`                                                                                                    | `MIT OR Apache-2.0` |
| `tonband/vst3` & `tonband-plugin-host` (VST3 hosting)       | Upstream crates.io `vst3` `0.3` COM bindings (`https://github.com/coupler-rs/vst3-rs`)                                                                                                 | `MIT OR Apache-2.0` |
| `tonband` `NeuralAmp` (`.nam` v0.5.0–v0.7.0 amp modeling)   | First-party pure-Rust implementation (`crates/tonband/src/modules/neural_amp/`) matching upstream `NeuralAmpModelerCore` (`https://github.com/sdatkinson/NeuralAmpModelerCore`, `MIT`) | `MIT OR Apache-2.0` |

---

## 3. File-Level Weak-Copyleft Dependencies (MPL-2.0)

The following unmodified crates.io dependencies are licensed under the **Mozilla Public
License 2.0 (`MPL-2.0`)**, which is compatible with MIT and Apache-2.0 distribution and
applies at the individual file level:

- **`symphonia`** (0.6.1, `https://github.com/pdeljanov/Symphonia`) — pure-Rust audio
  container and codec decoding (`tonband/symphonia`). Source code is available from
  crates.io and the upstream repository under `MPL-2.0`.
- **`audio_thread_priority`** (0.35.1, `https://github.com/padenot/audio_thread_priority`) —
  cross-platform real-time audio callback thread priority elevation pulled via `cpal`
  (`tonband/realtime-cpal`, `tona-studio-native`, `tonarack`). Source code is available
  from crates.io and the upstream repository under `MPL-2.0`.
- **`smartstring`** (1.0.1, `https://github.com/bodil/smartstring`) — compact inline
  string storage pulled transitively by `rhai` (`MPL-2.0+`). Source code is available from
  crates.io and the upstream repository under `MPL-2.0`.
- **`option-ext`** (0.2.0, `https://github.com/soc/option-ext`) — `Option` extension helpers
  pulled transitively via `dirs-sys` only when opting into optional `wasmtime`
  (`tonband/wasmtime`, `tonarack/wasm-plugins`). Source code is available from crates.io
  and the upstream repository under `MPL-2.0`.

---

## 4. Bundled Fonts

### `assets/fonts/FiraSans-Bold.ttf` (`FiraSans-Bold`)

- **License:** SIL Open Font License 1.1 (`OFL-1.1`)
- **Copyright:** Copyright (c) 2012-2015, The Mozilla Foundation and Telefonica S.A.
- **License text:** [assets/fonts/OFL.txt](assets/fonts/OFL.txt).

### `assets/fonts/NotoSans-Regular.ttf` & `NotoSansMono-Regular.ttf` (`NotoSans-Regular`, `NotoSansMono-Regular`)

- **License:** SIL Open Font License 1.1 (`OFL-1.1`)
- **Copyright:** Copyright 2015-2022 Google LLC. All Rights Reserved.
- **License text:** [assets/fonts/OFL.txt](assets/fonts/OFL.txt).

### `assets/fonts/PlusJakartaSans-Regular.ttf` & `PlusJakartaSans-SemiBold.ttf` (`Plus Jakarta Sans`)

- **License:** SIL Open Font License 1.1 (`OFL-1.1`)
- **Copyright:** Copyright 2020 The Plus Jakarta Sans Project Authors (Tokotype).
- **License text:** [assets/fonts/OFL.txt](assets/fonts/OFL.txt).

### `tona/assets/fonts/RobotoMono-Regular.ttf` & `RobotoMono-Bold.ttf`

- **License:** `Apache-2.0`
- **Copyright:** Copyright 2015 The Roboto Mono Project Authors.
- **License text:** [LICENSE-APACHE](LICENSE-APACHE).

---

## 5. Bundled Audio & Sample Directories

None of the 14 publishable `crates.io` archives or the `tonband` `npm` package bundle
files from `assets/audio/`, `assets/samples/`, or `public/samples/`; those directories
live in the repository for desktop/web demos, `.tona` example songs, and integration tests:

- **`assets/audio/` (including `guitar_cab_4x12_ir.wav` and `studio_drum_room_ir.wav`)** —
  100% original, first-party, brand-free synthesized audio assets (analytically synthesized
  minimum-phase speaker enclosure and shoebox image-source + diffuse studio room impulse
  responses, synthesized drum/synth one-shots, loops, and `.sfz` multi-sample instruments;
  zero third-party sample material), dual-licensed under **MIT OR Apache-2.0** alongside Tona.
- **`assets/models/` (`warm_tube_clean.nam`, `smooth_overdrive_lstm.nam`, `studio_cab_lowpass.nam`, `adaptive_crunch_slimmable.nam`)** —
  100% original, first-party, brand-free analytically constructed `.nam` v0.5–v0.7 reference/example
  captures (zero third-party weights or proprietary amp profiles), dual-licensed under
  **MIT OR Apache-2.0** alongside Tona.
- **`assets/samples/` (including `breaks/` and `vox/`, excluding `jpop_band/` below)** — first-party
  synthesized and engine-rendered one-shots, breakbeat loop stems, vocal test phrases, and loop
  fixtures used by `.tona` example compositions, `Tona` studio browser presets, and automated
  test suites, distributed under **MIT OR Apache-2.0** alongside Tona (public-domain / synthesized
  rhythmic loop renderings; zero commercial sample-pack redistributions).
- **`public/samples/`** — first-party brand-free synthesized and rendered one-shots, chords,
  foley textures, and rhythmic loops served to web sample-browser demos, dual-licensed under
  **MIT OR Apache-2.0** alongside Tona.
- **`crates/tonalang/tests/assets/`** — first-party synthesized test fixture audio (`chop4.wav`),
  excluded from published `.crate` tarballs and dual-licensed under **MIT OR Apache-2.0**.

---

## 6. CC0-1.0 Public Domain Studio Sample Pack (`assets/samples/jpop_band/`)

All SFZ definitions and lossless FLAC instrument samples under `assets/samples/jpop_band/` are
curated from **CC0-1.0 (Public Domain Dedication)** open-source acoustic recordings:

- **Acoustic Drum Kit (`drums/`):** Virtuosity Drums (Versilian Studios & Karoryfer Samples, `CC0-1.0`).
- **Acoustic Piano, Organ, Brass, Strings, Mallets & Latin Percussion (`keys/`, `brass/tpt_*`, `brass/fh_*`, `brass/tbn_*`, `strings/`, `mallets/`, `perc/perc_*`):** VSCO 2 Community Edition (Versilian Studios, `CC0-1.0`).
- **Studio Handclaps (`perc/clap_*`):** SFZInstruments Body Percussion (`CC0-1.0`).
- **Electric Bass, Clean Electric Guitar & Alto Saxophone (`bass/`, `guitar/`, `brass/sax_*`):** Karoryfer Samples (`CC0-1.0`).
