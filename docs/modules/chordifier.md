# Chordifier

Real-time MIDI chord generator converting single input notes into voiced chords.

Supports continuous note-by-note voicing glides, independent bass split/voicing, harmonic extensions, diatonic key-lock snapping, multi-octave strum/harp sweeps, unordered finger-drop slop, and rhythmic comping.

## Parameters

- **Scheme** (`scheme`): Base chord quality (`Major`, `Minor`, `Maj7`, `Min7`, `Sus4`, `Power`, `Octave`, `Dim`, `Aug`).
- **Extension** (`extension`): Stackable harmonic extension (`none`, `sixth`, `m7`, `maj7`, `ninth`, `add9`).
- **Inversion** (`inversion`, `-3` to `3`, default `0`): Discrete chord inversion offset.
- **Voicing** (`voicing`, `-1.0` to `1.0`, default `0.0`): Continuous note-by-note voicing rotation across `±3` octaves; automating while notes are held preserves common tones.
- **Bass Split** (`bass_split`, boolean, default `false`): Adds an independent root-following bass voice.
- **Bass Voicing** (`bass_voicing`, `-2.0` to `2.0`, default `-1.0`): Independent bass octave offset (negative) or chord-tone rotation (positive), folded to `C1–C4`.
- **Strum** (`strum`, `0` to `500 ms`, default `0`): Ordered delay between consecutive chord voices.
- **Strum Octaves** (`strum_octaves`, `1` to `3`, default `1`): Multi-octave span for strum and harp sweeps.
- **Strum Dir** (`strum_direction`, `up`, `down`, `updown`): Ordering for multi-octave strum/harp sweeps.
- **Slop** (`slop`, `0` to `60 ms`, default `0`): Unordered finger-drop timing micro-spread and subtle `±8%` velocity variation without shifting the beat grid.
- **Vel Spread** (`vel_spread`, `0.0` to `1.0`, default `0.0`): Velocity randomization across generated voices.
- **Humanize** (`humanize`, `0.0` to `1.0`, default `0.0`): Legacy timing jitter (`0–20 ms`).
- **Key Lock** (`key_lock`, boolean, default `false`): Snaps incoming notes to `(key_root, key_scale)` and selects diatonic triad quality automatically.
- **Key Root** (`key_root`, `0` to `11`, default `0`): Tonic pitch class (`0=C .. 11=B`) for key lock.
- **Key Scale** (`key_scale`, `major` or `minor`): Diatonic mode for key lock.
- **Comp Pattern** (`comp_pattern`, `off`, `quarter`, `offbeat`, `bossa`, `broken`, `syncopated`, `waltz`): Tempo-synced rhythmic comping re-trigger pattern while keys are held.

## Usage

Connect a MIDI source (like a Sequencer or Keyboard) to the `in` port. Connect the `out` port to a synthesizer or other MIDI-compatible module.

## Inputs

- **`in`**: MIDI Input

## Outputs

- **`out`**: MIDI Output
