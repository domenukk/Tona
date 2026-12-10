---
name: quick_guide
description: Strongly-typed contextual Quick Guide & Controls modal sheet for TonaRack Modular Synth
types:
  - GuideInputProfile = enum(Desktop, Touch)

params:
  - profile = GuideInputProfile
  - bpm = str
  - finish_label = str
  - cable_label = str
---

## Live Studio Status

- **Session**: `{{ bpm }} BPM` · Finish: **{{ finish_label }}** · Cables: **{{ cable_label }}**

> {% match profile %}
> {% case Touch %}

- **Touch Mode**: Pinch with two fingers to zoom, tap two jacks sequentially to patch cables, and rotate to landscape for the full-width **Pad + Piano + Expression** live stage.

> {% case Desktop %}

- **Desktop Mode**: Scroll wheel or pinch (`+`/`-`) to zoom, drag empty canvas (`Space+Drag`, middle-drag, or `Shift+Scroll` / 2-finger trackpad) to pan, double-click a module to focus (double-click canvas or `0`/`Home` to fit, `1` for `100%`), and drag or two-click jacks to patch cables.

> {% /match %}

## Top Bar Controls

- **Play / Loop / Bar**: Start or pause audio (`Space`), toggle cycle loop, and click the `Bar` counter (`1.1`) to rewind to the start.
- **BPM**: Click the `BPM` readout to type an exact tempo (press `Enter` to apply), drag horizontally to scrub, double-click for `120.0`, or step with `<` / `>`.
- **File & Edit**: **Save Preset** (`Ctrl+S`), browse **Presets...** (`Ctrl+O`), **Import...** or download `.json` / `.zip` patches, **Export Audio...** (WAV / FLAC / OGG / Stems), **New Patch**, Undo/Redo (`Ctrl+Z`/`Ctrl+Y`), Select All (`Ctrl+A`), Group (`Ctrl+G`), or **Fit Patch** (`Home`).
- **Files**: Toggle the sample browser (`Ctrl+B`), drag its edge on desktop to resize, and tap or upload audio into a selected `Sampler`.
- **Add & Presets**: Browse modules (`Ctrl+P` or right-click/long-press canvas), factory presets, and your **Saved** patches (`+ Save Current`); toggle `Light` / `Dark` or expand the grid from the header.
- **Keys**: Open the resizable **Drum Pads, Piano & Expression** deck. Slide the `C1–C6` shuttle for octaves, drag the `Bend × Mod` pad for pitch bend and filter modulation, and use `To:` to steer MIDI.
- **Select / Cables / Theme / Guide**: Box-select (`Shift+B`) to move, group (`Ctrl+G`), or replace (`Shift+R`) modules; cycle `Smart` / `Front` / `Minimal` cables (`Shift+C`); switch `Light` / `Dark` (`Ctrl+T`, `Alt+T` on web, or inside **Presets**); toggle this guide (`?`).

## Modules, Sequencer & Touch Patching

- **Two-tap patching**: Drag between jacks, or tap a source jack then tap a destination jack (pinch-zoom freely between taps). **Orange** = Audio, **Blue** = CV, **Green** = MIDI.
- **Universal Sequencer**: Tap steps directly on the compact overview or expand for full velocity/pitch/automation lanes; switch `1/16`, `1/8T` (triplets), `1/16T`, `7/8`, or `Euclid` in one tap.
- **Knobs & Displays**: Drag knobs vertically, double-tap to reset or type exact values (`1.5k`, `-3dB`, `0.25`), tap mini keys on `Note to Freq` to audition pitches, and sculpt filters on `Poly Synth`'s XY pad.
