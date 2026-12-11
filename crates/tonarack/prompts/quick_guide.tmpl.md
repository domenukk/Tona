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

## Live Status

- `{{ bpm }} BPM` · **{{ finish_label }}** · Cables: **{{ cable_label }}**

> {% match profile %}
> {% case Touch %}

- **Touch**: 2-finger pinch zoom · tap two jacks to patch · rotate for full **Pad + Piano + XY** stage.

> {% case Desktop %}

- **Desktop**: Wheel/`+`/`-` zoom · `Space+Drag` or middle-drag pan · `0`/`Home` fit · `1` `100%` · drag or 2-click jacks to patch.

> {% /match %}

## Shortcuts

- **Transport**: `Space` Play/Pause · click `1.1` rewind · click/drag `BPM` (`120.0` double-click)
- **File**: **Save Preset** `Ctrl+S` · **Presets...** `Ctrl+O` · **Import...** / Download · **Export Audio...** · **New Patch**
- **Edit**: Undo `Ctrl+Z` · Redo `Ctrl+Y` · Select All `Ctrl+A` · Group `Ctrl+G` · Replace `Shift+R` · Fit `Home`
- **Panels**: **Files** `Ctrl+B` · **Add** `Ctrl+P` · **Keys** (octaves `C1–C6`, `XY`, MIDI target) · **Guide** `?`
- **Tools**: Box-Select `Shift+B` · Cables `Shift+C` · Theme `Ctrl+T` (`Alt+T` on web)

## Patching & Controls

- **Cables**: **Orange** Audio · **Blue** CV · **Green** MIDI
- **Knobs**: Drag vertically (`Shift` fine) · double-tap to reset or type (`1.5k`, `-3dB`)
- **Sequencer**: Tap steps directly · switch `1/16`, `1/8T`, `1/16T`, `7/8`, `Euclid` · expand for Vel/Pitch/Auto
