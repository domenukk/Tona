# Third-Party Notices

Tona first-party crates and sources are dual-licensed under **MIT OR Apache-2.0**
(see [LICENSE](LICENSE), [LICENSE-MIT](LICENSE-MIT), and [LICENSE-APACHE](LICENSE-APACHE)).

This document summarizes the licenses and copyright notices of vendored third-party
components, weak-copyleft library dependencies, opt-in copyleft Cargo features, and
bundled font assets distributed with or optionally linked by this repository.

---

## 1. Vendored Dependencies (`third_party/`)

### `third_party/nih_plug` (`nih_plug`)

- **License:** `ISC`
- **Copyright:** Robbert van der Helm (`https://github.com/robbert-vdh/nih-plug`).
- **Usage:** Desktop VST3/CLAP plugin target (`crates/tonarack`, optional `nih-plug` feature).
- **License text:** `third_party/nih_plug/LICENSE`.

### `third_party/bevy_tasks` (`bevy_tasks`)

- **License:** `MIT OR Apache-2.0`
- **Usage:** Task scheduling utilities in desktop Bevy targets.
- **License texts:** `third_party/bevy_tasks/LICENSE-MIT` and `third_party/bevy_tasks/LICENSE-APACHE`.

### `third_party/vst3-sys` (`vst3-sys` 0.1.0) — Opt-In Plugin Export Only

- **License:** `GPL-3.0` (`GPLv3`, per Steinberg VST3 SDK dual-licensing terms)
- **Copyright:** Mike Hilgendorf, Mirko Covizzi, and Steinberg Media Technologies GmbH.
- **Isolation:** **Not linked into `tonband` (including `tonband/vst3` and
  `tonband/daw`), `tonband-plugin-host`, `tonalang`, `tona-render`, `tona-fmt`,
  `tona-measure`, `tona-server`, WebAssembly targets, or any of the 14 publishable crates.**
  All in-process (`tonband/vst3`) and out-of-process (`tonband-plugin-host`) VST3 plugin
  hosting uses the permissive `vst3` 0.3 crate (`MIT OR Apache-2.0`,
  `https://github.com/coupler-rs/vst3-rs`). `third_party/vst3-sys` is compiled only when
  explicitly opting into `tonarack/nih-plug` to export TonaRack itself as a VST3 plugin; binaries
  built with `tonarack/nih-plug` are subject to GPL-3.0 terms (or a separate proprietary
  Steinberg VST3 license agreement).
- **License text:** `third_party/vst3-sys/license.md`.

---

## 2. Opt-In Copyleft Cargo Features

All core synthesis, sequencing, mixing, Bevy UI widgets (`vut-core`, `vut`, and `vut-audio` default features), VST3 hosting
(`tonband/vst3` via `vst3` 0.3, `MIT OR Apache-2.0`), WAV/FLAC/OGG/PNG rendering, and default
`tonalang` (`default = ["std", "all_modules", "native-codecs"]`) builds stay strictly free of
GPL/LGPL dependencies. All copyleft dependencies are disabled by default and require explicit
opt-in Cargo features:

| Feature / Crate                                                                          | Dependency                                           | SPDX License                                             | Scope & Compliance Note                                                                                                                                                                                                                                                                                                           |
| :--------------------------------------------------------------------------------------- | :--------------------------------------------------- | :------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `tonband/mp3-lame` & `tonalang/mp3` (opt-in; disabled by default; also in `tonband/daw`) | `mp3lame-encoder` 0.3.0 / `mp3lame-sys` 0.2.0 (LAME) | `LGPL-3.0`                                               | MP3 encoding only (MP3 decoding uses `symphonia` under `MPL-2.0`, and default `cargo add tonalang` enables WAV/FLAC/OGG/PNG with zero LGPL crates). `mp3lame-encoder` 0.3.0 and `mp3lame-sys` 0.2.0 are published under `LGPL-3.0`; enabling `mp3` / `mp3-lame` requires complying with LGPL-3.0 source and relinking terms.      |
| `tonband/usb-hid` (opt-in; disabled by default across all crates)                        | `rusb` 0.9.4 -> `libusb1-sys` 0.7.0 (`libusb-1.0`)   | `MIT` (Rust crates) + `LGPL-2.1-or-later` (`libusb-1.0`) | Opt-in USB HID DJ controller transport; disabled by default in `tonband` and never enabled by `tonalang` or any other publishable crate. `rusb` 0.9.4 and `libusb1-sys` 0.7.0 are `MIT`-licensed wrappers linking the C `libusb-1.0` library (`LGPL-2.1-or-later`); enabling `usb-hid` requires complying with LGPL-2.1-or-later. |
| `tonband/link` (`rusty_link`)                                                            | `rusty_link` 0.4.9 (Ableton Link)                    | `GPL-2.0-or-later`                                       | Opt-in Ableton Link tempo sync; disabled by default across all workspace crates. Enabling `link` subjects the resulting binary to GPL-2.0-or-later terms.                                                                                                                                                                         |
| `tonarack/nih-plug` (unpublished desktop plugin target `crates/tonarack`)                | `nih_plug` -> `vst3-sys` (`third_party/vst3-sys`)    | `GPL-3.0-only`                                           | Opt-in VST3 plugin exporter for the desktop `crates/tonarack` crate only; never enabled by any publishable crate or VST3 host (`tonband/vst3` and `tonband-plugin-host` use `vst3` 0.3 under `MIT OR Apache-2.0`).                                                                                                                |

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
