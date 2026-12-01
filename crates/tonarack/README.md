<div align="center">

<p>
  <img src="../../assets/brand/tona_studio_tin_reel.svg" alt="TonaRack emblem" height="88" />
</p>

<h1>TonaRack (<code>tonarack</code>)</h1>

<p>
  Visual modular synthesizer rack and <strong>VST3 / CLAP</strong> audio plugin built on Bevy, <a href="../tonband/README.md"><code>tonband</code></a>, and <a href="../vut/README.md"><code>vut</code></a>.
</p>

<p>
  <a href="#visual-overview">Overview</a> &middot;
  <a href="#1-desktop-build--headless-tools">Desktop</a> &middot;
  <a href="#2-browser-build-webgl2--webassembly">Browser</a> &middot;
  <a href="#3-building--installing-vst3-and-clap-plugins">VST3 / CLAP</a>
</p>

</div>

Runs natively on desktop, in the browser over WebGL2, and inside third-party DAWs, and hosts external VST3, CLAP, and macOS AudioUnit plugins through out-of-process shared-memory daemons.

_(For the collaborative Flutter DAW **TonaDAW**, see [`tona/`](../../tona/README.md). This crate is marked `publish = false` because its plugin stack depends on git revisions of `clack`, `baseview`, and `nih-plug`; build it directly from the workspace.)_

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

Compiling `tonarack`'s `cdylib` library target builds a single native shared library (`libtonarack.so` / `libtonarack.dylib` / `tonarack.dll`) exporting both the **CLAP** entry point (`clap_entry`) and the **VST3** factory (`GetPluginFactory`, enabled via `nih-plug` in `default = ["full"]`):

```bash
# Build both VST3 and CLAP entrypoints (note: enabling `nih-plug` links GPL-3.0 `vst3-sys`;
# see ../../THIRD_PARTY_NOTICES.md)
cargo build --release -p tonarack --lib

# Optional: build a strictly permissive (MIT OR Apache-2.0) CLAP-only binary without `nih-plug`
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
  <key>CFBundleVersion</key><string>0.1.0</string>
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
- **CLAP**: [`tonband-clap-host`](../tonband-clap-host/README.md) (plus trusted in-process hosting via [`clack-host-node`](../clack-host-node/README.md)) — scans `~/.clap`, `/usr/lib/clap` (Linux), `/Library/Audio/Plug-Ins/CLAP` and `~/Library/Audio/Plug-Ins/CLAP` (macOS), and `C:\Program Files\Common Files\CLAP` (Windows).
- **AudioUnit (macOS)**: [`tonband-au-host`](../tonband-au-host/README.md) — scans `/Library/Audio/Plug-Ins/Components` and `~/Library/Audio/Plug-Ins/Components`.

Build the out-of-process host daemons before loading external plugins:

```bash
cargo build --release --manifest-path crates/tonband-plugin-host/Cargo.toml
cargo build --release --manifest-path crates/tonband-clap-host/Cargo.toml
# On macOS only:
cargo build --release --manifest-path crates/tonband-au-host/Cargo.toml
```

## 5. Controls, Shortcuts, & Patch Save/Load

### Knobs, Direct Numeric Entry, & Canvas Navigation

- **Drag & fine adjust**: Drag vertically on rotary knobs and faders; hold `Shift` for 10x fine resolution.
- **Direct numeric entry & keyboard stepping**: Double-click continuous `vut` encoders and faders to open inline numeric entry (`0–9`, `.`, `-`, `+`, `e`), press `Enter` to commit (clamped to parameter bounds) or `Escape` to restore the prior value; use arrow keys (`1%` step, `Shift` + arrow for `0.1%`) or `PageUp`/`PageDown` (`10%`). Double-click rack module knobs to reset to their default value; click the sequencer BPM readout to type an exact tempo.
- **Zoom & pan**: Scroll the mouse wheel or use two-finger trackpad/touch pinch gestures to zoom the patch canvas smoothly around the pointer; drag empty canvas space (or move near canvas edges while routing cables) to pan; use the bottom-right minimap to jump across large patches.
- **Cables & modules**: Right-click the canvas (or use the library sidebar / `Ctrl+P` command palette) to spawn modules; drag between input and output jacks to patch audio, MIDI, or control modulation cables.
- **Utility & metering nodes**:
  - **`Note to Freq`**: MIDI-to-CV converter translating incoming MIDI notes (or clicks on its embedded 1-octave piano strip) into pitch frequency in `Hz` (`out`) and a `0..1` note gate (`gate`) for patching raw oscillators and envelopes.
  - **`Visualizer`**: Patchable 32-band Hann-windowed logarithmic FFT spectrum analyzer (`20 Hz..20 kHz`) with peak-hold decay, usable at any point in a signal chain.
- **PC keyboard playing**: Open **Keys** in the top bar (or spawn a `Keyboard Input` / `Poly Synth` / `Drum Machine` node) to play a 2-octave computer piano (`Z`–`M` with `S`/`D`/`G`/`H`/`J` sharps for `C4`–`B4`; `Q`–`I` with `2`/`3`/`5`/`6`/`7` sharps for `C5`–`C6`) and trigger the 16 drum pads via `F1`–`F12`.

### Default Keyboard Shortcuts

Use `Cmd` in place of `Ctrl` on macOS. Single-key shortcuts pause automatically whenever a text input, search field, or modal is focused.

| Shortcut                     | Action                                                                 |
| :--------------------------- | :--------------------------------------------------------------------- |
| `Space`                      | Toggle transport play / pause                                          |
| `Ctrl+R`                     | Toggle transport recording                                             |
| `Ctrl+S`                     | Save current patch                                                     |
| `Ctrl+O`                     | Open / load patch                                                      |
| `Ctrl+Z` / `Ctrl+Y`          | Undo / redo graph and parameter edits                                  |
| `Ctrl+P`                     | Toggle command palette                                                 |
| `Ctrl+T`                     | Toggle between Light Aluminum and Dark Obsidian workspace themes       |
| `Delete` / `Backspace`       | Delete selected modules or cables                                      |
| `S` / `X` (arrangement view) | Split / cut selected timeline item                                     |
| `Z`–`M` & `Q`–`U` rows       | Play two-octave computer MIDI keyboard (when Keyboard Input is active) |
| `Escape`                     | Close open context menu, modal, or inline numeric edit                 |

### Local & JSON Patch Save / Load

- **Desktop**: `Ctrl+S` / `Ctrl+O` and toolbar actions save and load validated JSON patch envelopes via native file dialogs (default `patch.json`) with periodic 120-second autosave.
- **Browser (WebAssembly)**: Saves locally in `localStorage` (`tona_patch`, with 120-second autosave under `tona_autosave`) and supports exporting (`tona_patch.json`) and importing `.json` patch files from disk. All imported and restored patches are checked for size (`<= 32 MiB`), node/wire bounds (`<= 4,096` nodes, `<= 16,384` wires), valid port endpoints, and finite parameter values.

## 6. Built-In Presets (43 Patches)

All 43 presets live in `assets/presets/*.json` (minified at compile time by `build.rs` and validated in CI by `preset_validation_test` and `scripts/check_preset_coverage.py`):

- **Basses, Leads, & Keys (9)**: `bass_face`, `chord_cathedral`, `cyberpunk_bass`, `duophonic_lead`, `ethereal_pad`, `heavenly_chords`, `lead_screamer`, `robot_voice`, `techno_rumble`.
- **Modular, Rhythmic, & Generative (7)**: `euclidean_polyrhythm`, `eurorack_vibes`, `generative_dream`, `glitch_garden`, `live_performance`, `noise_industrial`, `ring_mod_mayhem`.
- **Ambient, Physical, & Soundscapes (8)**: `cave_soundscape`, `deep_cavern`, `drone_scape`, `howling_winds`, `light_rain`, `physical_resonance`, `spectral_shimmer`, `thunderstorm`.
- **Tape, Module Showcases, & Benchmarks (19)**: `additive_showcase`, `all_modules_showcase`, `audit_showcase`, `benchmarking`, `benchmarking_parallel`, `bundled_instruments`, `effects_extended`, `experimental_showcase`, `fm_cue_showcase`, `io_midi_showcase`, `kitchen_sink`, `module_showcase_new`, `plugin_hosts_showcase`, `polysynth_showcase`, `premium_instruments`, `sequencer_clip_showcase`, `synthesis_showcase`, `utility_showcase`, `tonband_tape_saturated`.

## Testing

```bash
cargo test -p tonarack --test preset_validation_test --test documentation_integrity_test -j 4 -- --test-threads=2
cargo test -p tonarack -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)). Note that building with the opt-in `nih-plug` VST3 exporter feature (included in `default = ["full"]`) links `third_party/vst3-sys` (`GPL-3.0`); see [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).
