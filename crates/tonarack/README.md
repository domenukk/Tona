<div align="center">

<p>
  <img src="../../assets/brand/tona_studio_tin_reel.svg" alt="TonaRack emblem" height="88" />
</p>

<h1>TonaRack (<code>tonarack</code>)</h1>

<p>
  Visual modular synthesizer rack and <strong>VST3 / CLAP</strong> audio plugin built on Bevy, <a href="../tonband/README.md"><code>tonband</code></a>, and <a href="../vut/README.md"><code>vut</code></a>.
</p>

<p>
  <a href="https://domenukk.github.io/tona/modular_synth.html"><strong>Live Web Synth</strong></a> &middot;
  <a href="#architecture">Architecture</a> &middot;
  <a href="#visual-overview">Screenshots</a> &middot;
  <a href="#1-desktop-build--headless-tools">Desktop</a> &middot;
  <a href="#2-browser-build-webgl2--webassembly">Browser</a> &middot;
  <a href="#3-building--installing-vst3-and-clap-plugins">VST3 / CLAP</a> &middot;
  <a href="https://github.com/domenukk/tona/releases">Releases</a>
</p>

</div>

_(For the collaborative Flutter DAW **Tondaw**, see [`tona/`](../../tona/README.md). This application/plugin binary crate (`publish = false`) builds entirely from upstream `crates.io` dependencies and distributes via GitHub Releases and web bundles.)_

## Architecture

<p align="center">
  <img src="../../docs/media/svg/tonarack_signal_and_targets.svg" alt="TonaRack Signal Routing and Build Targets" width="100%" />
</p>

## Visual Overview

|          Light Aluminum Workspace (`Eurorack Vibes` Default Patch)          |      Live Audition (`KeyZ` = `C4` & `F1` = Pad `1` Held) + Spectrum & Piano/MPC HUD      |
| :-------------------------------------------------------------------------: | :--------------------------------------------------------------------------------------: |
| ![TonaRack Light Aluminum Patch](../../docs/media/tonarack_light_patch.png) | ![TonaRack Active Keyboard and Drum Pads](../../docs/media/tonarack_active_keyboard.png) |

|    Dark Obsidian Anodized Finish (`Ctrl+T` / `Theme`, Resting Keys)    |
| :--------------------------------------------------------------------: |
| ![TonaRack Dark Obsidian](../../docs/media/tonarack_dark_obsidian.png) |

## 1. Desktop Build & Headless Tools

```bash
# Launch the interactive Bevy modular synthesizer
cargo run --release -p tonarack --bin tonarack_bin

# Render or benchmark a built-in patch headlessly
cargo run --release -p tonarack --bin simulator -- 10 CyberpunkBass
cargo run --release -p tonarack --bin simulator -- 20 "Eurorack Vibes" --wav /tmp/eurorack.wav

# Profile per-module DSP execution time
cargo run --release -p tonarack --bin profile_audio
```

## 2. Browser Build (WebGL2 + WebAssembly)

Requires `nightly` Rust with `rust-src` and `wasm32-unknown-unknown`, `wasm-bindgen-cli 0.2.130`, `wasm-opt`, `wasm-strip`, and `gzip` (see [`docs/web_bundles.md`](../../docs/web_bundles.md)):

```bash
# Build optimized out/tonarack_bg.wasm and start scripts/serve_wasm.py on 127.0.0.1
just wasm-release

# Or build non-interactively and serve on a custom port (open http://127.0.0.1:8090/modular_synth.html)
just wasm-build-release
python3 scripts/serve_wasm.py --root . --port 8090
```

## 3. Building & Installing VST3 and CLAP Plugins

Compiling `tonarack`'s `cdylib` library target builds a single native shared library (`libtonarack.so` / `libtonarack.dylib` / `tonarack.dll`) exporting both the **CLAP** entry point (`clap_entry`) and the **VST3** factory (`GetPluginFactory`, enabled via first-party permissive `vst3-export` in `default = ["full"]` using `vst3 = "0.3"` under `MIT OR Apache-2.0`):

```bash
# Build both VST3 and CLAP entrypoints (100% permissive MIT OR Apache-2.0; zero GPL dependencies)
cargo build --release -p tonarack --lib

# Optional: build a minimal CLAP-only binary without `vst3-export`
cargo build --release -p tonarack --lib --no-default-features --features std
```

Package and copy the resulting shared library into your OS plugin directories, then rescan plugins in your DAW:

### Linux (`target/release/libtonarack.so`)

```bash
# VST3 bundle (~/.vst3 or /usr/lib/vst3; substitute aarch64-linux on ARM64)
mkdir -p ~/.vst3/TonaRack.vst3/Contents/x86_64-linux
cp target/release/libtonarack.so ~/.vst3/TonaRack.vst3/Contents/x86_64-linux/TonaRack.so

# CLAP single-file plugin (~/.clap or /usr/lib/clap)
mkdir -p ~/.clap
cp target/release/libtonarack.so ~/.clap/TonaRack.clap
```

### macOS (`target/release/libtonarack.dylib`)

```bash
# VST3 bundle (~/Library/Audio/Plug-Ins/VST3 or /Library/Audio/Plug-Ins/VST3)
mkdir -p ~/Library/Audio/Plug-Ins/VST3/TonaRack.vst3/Contents/MacOS
cp target/release/libtonarack.dylib ~/Library/Audio/Plug-Ins/VST3/TonaRack.vst3/Contents/MacOS/TonaRack
cat > ~/Library/Audio/Plug-Ins/VST3/TonaRack.vst3/Contents/Info.plist <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>TonaRack</string>
  <key>CFBundleIdentifier</key><string>org.tonarack.vst3</string>
  <key>CFBundleName</key><string>TonaRack</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleVersion</key><string>0.2.0</string>
</dict>
</plist>
PLIST
codesign --force --sign - ~/Library/Audio/Plug-Ins/VST3/TonaRack.vst3

# CLAP bundle (~/Library/Audio/Plug-Ins/CLAP or /Library/Audio/Plug-Ins/CLAP)
mkdir -p ~/Library/Audio/Plug-Ins/CLAP/TonaRack.clap/Contents/MacOS
cp target/release/libtonarack.dylib ~/Library/Audio/Plug-Ins/CLAP/TonaRack.clap/Contents/MacOS/TonaRack
sed 's/org\.tonarack\.vst3/org.tonarack.clap/' \
  ~/Library/Audio/Plug-Ins/VST3/TonaRack.vst3/Contents/Info.plist \
  > ~/Library/Audio/Plug-Ins/CLAP/TonaRack.clap/Contents/Info.plist
codesign --force --sign - ~/Library/Audio/Plug-Ins/CLAP/TonaRack.clap
```

### Windows (PowerShell, `target\release\tonarack.dll`)

```powershell
# VST3 bundle (C:\Program Files\Common Files\VST3)
$Vst3Dir = "$env:CommonProgramFiles\VST3\TonaRack.vst3\Contents\x86_64-win"
New-Item -ItemType Directory -Force -Path $Vst3Dir | Out-Null
Copy-Item target\release\tonarack.dll "$Vst3Dir\TonaRack.vst3" -Force

# CLAP plugin (C:\Program Files\Common Files\CLAP or $env:USERPROFILE\.clap)
$ClapDir = "$env:CommonProgramFiles\CLAP"
New-Item -ItemType Directory -Force -Path $ClapDir | Out-Null
Copy-Item target\release\tonarack.dll "$ClapDir\TonaRack.clap" -Force
```

## 4. Hosting External VST3, CLAP, & AudioUnit Plugins

TonaRack isolates hosted third-party plugins in child processes communicating over lock-free binary shared-memory v2 buffers and OS event pairs, keeping plugin crashes and metadata probes (`--scan`) off the main audio thread:

- **VST3**: [`tonband-plugin-host`](../tonband-plugin-host/README.md) (permissive `vst3 = "0.3"` COM bindings, `MIT OR Apache-2.0`) — scans `~/.vst3`, `/usr/lib/vst3` (Linux), `/Library/Audio/Plug-Ins/VST3` and `~/Library/Audio/Plug-Ins/VST3` (macOS), and `C:\Program Files\Common Files\VST3` (Windows).
- **CLAP**: [`tonband-clap-host`](../tonband-clap-host/README.md) (permissive `clap-sys = "0.5"` C-ABI bindings, `MIT OR Apache-2.0`) — scans `~/.clap`, `/usr/lib/clap` (Linux), `/Library/Audio/Plug-Ins/CLAP` and `~/Library/Audio/Plug-Ins/CLAP` (macOS), and `C:\Program Files\Common Files\CLAP` (Windows).
- **AudioUnit (macOS)**: [`tonband-au-host`](../tonband-au-host/README.md) — scans `/Library/Audio/Plug-Ins/Components` and `~/Library/Audio/Plug-Ins/Components`.

Build the out-of-process host daemons before loading external plugins:

```bash
cargo build --release --manifest-path crates/tonband-plugin-host/Cargo.toml
cargo build --release --manifest-path crates/tonband-clap-host/Cargo.toml
# On macOS only:
cargo build --release --manifest-path crates/tonband-au-host/Cargo.toml
```

## 5. Controls, Shortcuts, & Patches

- **Knobs & direct entry**: Drag vertically (`Shift` = 10x fine); double-click `vut` encoders to type exact values (`Enter`/`Escape`), or double-click rack knobs to reset.
- **Canvas & cables**: Wheel or 2-finger pinch to zoom, drag empty space to pan, right-click or `Ctrl+P` to add modules, drag or two-click jacks to patch (**Orange** Audio, **Blue** CV, **Green** MIDI).
- **Utility nodes & playing**: `Note to Freq` (MIDI-to-CV + mini keyboard), `Visualizer` (32-band log FFT), and **Keys** (2-octave `Z`–`M` / `Q`–`I` piano, `F1`–`F12` pads, XY pad, `C1–C6` range slider).

| Shortcut                  | Action                                                                            |
| :------------------------ | :-------------------------------------------------------------------------------- |
| `Space` / `Ctrl+R`        | Play/Pause / Record transport                                                     |
| `Ctrl+S` / `Ctrl+O`       | Save / Open patch (`localStorage` + JSON export on web, native dialog on desktop) |
| `Ctrl+Z` / `Ctrl+Y`       | Undo / Redo                                                                       |
| `Ctrl+P` / `Ctrl+B`       | Add module palette / Files sidebar                                                |
| `Ctrl+T` (`Alt+T` web)    | Toggle Light Aluminum / Dark Obsidian theme                                       |
| `Shift+B` / `Shift+C`     | Box-select tool / Cycle cable visibility                                          |
| `Home` / `Delete` / `Esc` | Fit view / Delete selection / Close menu or modal                                 |

## 6. Built-In Presets (43 Patches)

Validated in CI by `preset_validation_test` (`assets/presets/*.json`, minified at build time):

| Group                           | Presets                                                                                                                                                                                                                                                                                                                                                                                                                       |
| :------------------------------ | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Basses, Leads & Keys (9)**    | `bass_face`, `chord_cathedral`, `cyberpunk_bass`, `duophonic_lead`, `ethereal_pad`, `heavenly_chords`, `lead_screamer`, `robot_voice`, `techno_rumble`                                                                                                                                                                                                                                                                        |
| **Modular & Rhythmic (7)**      | `euclidean_polyrhythm`, `eurorack_vibes`, `generative_dream`, `glitch_garden`, `live_performance`, `noise_industrial`, `ring_mod_mayhem`                                                                                                                                                                                                                                                                                      |
| **Ambient & Physical (8)**      | `cave_soundscape`, `deep_cavern`, `drone_scape`, `howling_winds`, `light_rain`, `physical_resonance`, `spectral_shimmer`, `thunderstorm`                                                                                                                                                                                                                                                                                      |
| **Showcases & Benchmarks (19)** | `additive_showcase`, `all_modules_showcase`, `audit_showcase`, `benchmarking`, `benchmarking_parallel`, `bundled_instruments`, `effects_extended`, `experimental_showcase`, `fm_cue_showcase`, `io_midi_showcase`, `kitchen_sink`, `module_showcase_new`, `plugin_hosts_showcase`, `polysynth_showcase`, `premium_instruments`, `sequencer_clip_showcase`, `synthesis_showcase`, `utility_showcase`, `tonband_tape_saturated` |

## Testing

```bash
cargo test -p tonarack --test preset_validation_test --test documentation_integrity_test -j 4 -- --test-threads=2
cargo test -p tonarack -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)) with zero GPL/LGPL dependencies across both desktop and WebAssembly builds; see [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).
