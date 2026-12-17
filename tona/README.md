<div align="center">

<p>
  <img src="../assets/brand/tona_studio_tin_reel.svg" alt="Tona Studio Tin-Reel emblem" height="96" />
  &nbsp;&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="../assets/brand/tona_bongo_mascot.svg" alt="Tona Bongo Tuna mascot" height="96" />
</p>

<h1>Tondaw</h1>

<p>
  Collaborative digital audio workstation for <a href="../crates/tonalang/README.md"><code>tonalang</code></a> (<code>.tona</code>) and <a href="../crates/tonband/README.md"><code>tonband</code></a>, built with Flutter and Rust.
</p>

<p>
  <a href="https://domenukk.github.io/tona/"><strong>Live Web App</strong></a> &middot;
  <a href="#workspace-views">Views</a> &middot;
  <a href="#architecture--capabilities">Architecture</a> &middot;
  <a href="#running--building">Build &amp; Run</a> &middot;
  <a href="#common-keyboard-shortcuts">Shortcuts</a> &middot;
  <a href="#verification">Verification</a>
</p>

</div>

Runs in the browser (`AudioWorklet` + Web Worker + OPFS/IndexedDB) and natively on desktop and mobile (`dart:ffi` + CPAL).

---

## Workspace Views

|                Arrangement, Live `.tona` Code & Scale-Aware Piano Roll                 |          Multi-Stage Synth & FX Hardware Device Rack           |
| :------------------------------------------------------------------------------------: | :------------------------------------------------------------: |
| ![Arrangement, Code, and Piano Roll](../docs/media/tondaw_arrange_code_piano_roll.png) | ![Hardware Device Rack](../docs/media/tondaw_devices_rack.png) |

|                         Drum & Euclidean Step Matrix                         | Mix Console, LUFS Metering & 160-Module DSP Library  |
| :--------------------------------------------------------------------------: | :--------------------------------------------------: |
| ![Drum and Euclidean Matrix](../docs/media/tondaw_drum_euclidean_matrix.png) | ![Mix Console](../docs/media/tondaw_mix_console.png) |

|             Live Scene & Clip Launcher + Macro Morphing              |          Auto-Transient 16-Slice Sampler Chop Studio          |
| :------------------------------------------------------------------: | :-----------------------------------------------------------: |
| ![Live Scene Launcher](../docs/media/tondaw_live_scene_launcher.png) | ![Sampler Chop Studio](../docs/media/tondaw_sampler_chop.png) |

|        Audio-Reactive GPU Shader Video Stage         |                       Mobile (`390×844`) 16-Pad MPC Live Performance                        |
| :--------------------------------------------------: | :-----------------------------------------------------------------------------------------: |
| ![Video Stage](../docs/media/tondaw_video_stage.png) | <img src="../docs/media/tondaw_mobile_pads.png" alt="Mobile 16-Pad MPC View" width="260" /> |

---

## Architecture & Capabilities

<p align="center">
  <img src="../docs/media/svg/tondaw_sync_architecture.svg" alt="Tondaw Bidirectional Sync Architecture" width="100%" />
</p>

| Layer                          | Crates & Responsibilities                                                                                                                                                                                                                                           |
| :----------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Bidirectional `.tona` Sync** | Visual edits apply surgical byte-span patches via `tonalang::lens` (preserving comments/formatting); code edits update all views and hot-reload at bar boundaries.                                                                                                  |
| **State & Storage**            | [`tona-studio-protocol`](../crates/tona-studio-protocol/README.md) (`#![no_std]` wire/bounds SSOT), [`tona-studio-core`](../crates/tona-studio-core/README.md) (O(1) undo), [`tona-project-store`](../crates/tona-project-store/README.md) (CRC32 WAL, CAS, diffs). |
| **Web & Native Audio**         | [`tona-studio-wasm`](../crates/tona-studio-wasm/README.md) + [`tonband-wasm`](../crates/tonband-wasm/README.md) (Web Worker + `AudioWorklet` + OPFS) and [`tona-studio-native`](../crates/tona-studio-native/README.md) (`dart:ffi`, CPAL, `midir`, VST3/CLAP/AU).  |
| **Collab & AI (`✦ AI`)**       | [`tona-server`](../crates/tonalang/README.md) rooms (`/#s=<room>`) with Diamond Span-OT, selective undo, track locks, and pluggable `ferrisLM` / `agy-bridge` patch diff cards.                                                                                     |
| **Import / Export**            | Import WAV, FLAC, OGG, MP3, MIDI, `.tona`, `.als`; export WAV, FLAC, Stems ZIP, MIDI, `.als`, WebM/MP4 GPU video, GIF.                                                                                                                                              |

---

## Running & Building

### 1. Browser Development & Production WebAssembly Build

```bash
# Build the Rust WASM worker & AudioWorklet packages first (from repo root):
npm run build:wasm && npm run build

# Run interactively in Chrome:
cd tona
flutter run -d chrome

# Or build the self-hosted release WebAssembly bundle (tona/build/web) and serve via tona-server:
flutter build web --wasm --release --no-web-resources-cdn
cd ..
python3 -B scripts/sync_daw_worker_js.py
cargo run --release -p tonalang --features server --bin tona-server -- --port 3000
```

### 2. Native Desktop & Mobile Builds

Native shells live in `tona/linux/`, `tona/macos/`, `tona/windows/`, and `tona/android/` (Linux and Windows CMake scripts automatically bundle `libtonalang` and `libtona_studio_native` from `../target/`):

```bash
# Build native Rust FFI libraries from repo root:
cargo build --release -p tonalang --features tonalang/server,tonalang/mp3 -p tona-studio-native

# Build or run native desktop / Android from tona/:
cd tona
flutter build linux --release
# On macOS / Windows / Android:
# flutter run -d macos
# flutter run -d windows
# flutter build apk --release
```

---

## Common Keyboard Shortcuts

Use `Cmd` in place of `Ctrl` on macOS:

| Shortcut                   | Action                                                                               |
| :------------------------- | :----------------------------------------------------------------------------------- |
| `Space`                    | Play / Pause transport                                                               |
| `Ctrl+Z` / `Ctrl+Shift+Z`  | Undo / Redo (selective per-author undo in collaborative rooms)                       |
| `Ctrl+B`                   | Toggle Left Instrument / Effect / Sample / Preset Browser                            |
| `Ctrl+E`                   | Open Export Studio Modal (WAV, FLAC, Stems ZIP, MIDI, `.als`, Video, GIF)            |
| `Ctrl+,`                   | Open Preferences Modal (Audio Engine, MIDI & Link, Themes, Collaboration, Shortcuts) |
| `+` / `-` (`Ctrl+Scroll`)  | Zoom arrangement timeline horizontally (`Z` fit selection/song, `Shift+Z` unzoom)    |
| `Alt+Scroll` (`Alt+±`)     | Zoom arrangement track heights vertically (`H` optimize height, `Alt+U` fold/unfold) |
| Drag `↕` on Minimap/Ruler | Ableton-style magnifying-glass horizontal zoom anchored on the clicked beat          |

---

## Verification

```bash
cd tona
flutter analyze --no-pub --no-fatal-infos --fatal-warnings
flutter test --no-pub --concurrency=2
```

For full browser E2E verification across Desktop (`1920×1080`), Tablet (`820×1180`), and Mobile (`390×844`), run from the repository root:

```bash
npx playwright test e2e/tonarack_and_tona_browser_screenshots.spec.ts --workers=1
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../LICENSE-MIT), [LICENSE-APACHE](../LICENSE-APACHE)).
