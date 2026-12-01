# Drum Machine

A sample-based drum machine module.

## Features

- **Sample Playback**: Triggers samples based on MIDI notes.
- **Multi-Output**: (If supported) Individual outputs for drum sounds.

## Ports

- **Inputs**:
  - `midi`: MIDI input for triggering drum sounds.
  - `gain`: Drum kit master output gain.
- **Outputs**:
  - `out`: Audio output.

## Inputs

- **`midi`**: MIDI Input
- **`gain`**: Drum kit master output gain
- **`pad_gain0`**: Pad Gain CV 0.
- **`pad_gain1`**: Pad Gain CV 1.
- **`pad_gain2`**: Pad Gain CV 2.
- **`pad_gain3`**: Pad Gain CV 3.
- **`pad_gain4`**: Pad Gain CV 4.
- **`pad_gain5`**: Pad Gain CV 5.
- **`pad_gain6`**: Pad Gain CV 6.
- **`pad_gain7`**: Pad Gain CV 7.
- **`pad_gain8`**: Pad Gain CV 8.
- **`pad_gain9`**: Pad Gain CV 9.
- **`pad_gain10`**: Pad Gain CV 10.
- **`pad_gain11`**: Pad Gain CV 11.
- **`pad_gain12`**: Pad Gain CV 12.
- **`pad_gain13`**: Pad Gain CV 13.
- **`pad_gain14`**: Pad Gain CV 14.
- **`pad_gain15`**: Pad Gain CV 15.
- **`pad_pan0`**: Pad Pan CV 0.
- **`pad_pan1`**: Pad Pan CV 1.
- **`pad_pan2`**: Pad Pan CV 2.
- **`pad_pan3`**: Pad Pan CV 3.
- **`pad_pan4`**: Pad Pan CV 4.
- **`pad_pan5`**: Pad Pan CV 5.
- **`pad_pan6`**: Pad Pan CV 6.
- **`pad_pan7`**: Pad Pan CV 7.
- **`pad_pan8`**: Pad Pan CV 8.
- **`pad_pan9`**: Pad Pan CV 9.
- **`pad_pan10`**: Pad Pan CV 10.
- **`pad_pan11`**: Pad Pan CV 11.
- **`pad_pan12`**: Pad Pan CV 12.
- **`pad_pan13`**: Pad Pan CV 13.
- **`pad_pan14`**: Pad Pan CV 14.
- **`pad_pan15`**: Pad Pan CV 15.
- **`pad_pitch0`**: Pad Pitch CV 0.
- **`pad_pitch1`**: Pad Pitch CV 1.
- **`pad_pitch2`**: Pad Pitch CV 2.
- **`pad_pitch3`**: Pad Pitch CV 3.
- **`pad_pitch4`**: Pad Pitch CV 4.
- **`pad_pitch5`**: Pad Pitch CV 5.
- **`pad_pitch6`**: Pad Pitch CV 6.
- **`pad_pitch7`**: Pad Pitch CV 7.
- **`pad_pitch8`**: Pad Pitch CV 8.
- **`pad_pitch9`**: Pad Pitch CV 9.
- **`pad_pitch10`**: Pad Pitch CV 10.
- **`pad_pitch11`**: Pad Pitch CV 11.
- **`pad_pitch12`**: Pad Pitch CV 12.
- **`pad_pitch13`**: Pad Pitch CV 13.
- **`pad_pitch14`**: Pad Pitch CV 14.
- **`pad_pitch15`**: Pad Pitch CV 15.
- **`pad_decay0`**: Pad Decay CV 0.
- **`pad_decay1`**: Pad Decay CV 1.
- **`pad_decay2`**: Pad Decay CV 2.
- **`pad_decay3`**: Pad Decay CV 3.
- **`pad_decay4`**: Pad Decay CV 4.
- **`pad_decay5`**: Pad Decay CV 5.
- **`pad_decay6`**: Pad Decay CV 6.
- **`pad_decay7`**: Pad Decay CV 7.
- **`pad_decay8`**: Pad Decay CV 8.
- **`pad_decay9`**: Pad Decay CV 9.
- **`pad_decay10`**: Pad Decay CV 10.
- **`pad_decay11`**: Pad Decay CV 11.
- **`pad_decay12`**: Pad Decay CV 12.
- **`pad_decay13`**: Pad Decay CV 13.
- **`pad_decay14`**: Pad Decay CV 14.
- **`pad_decay15`**: Pad Decay CV 15.
- **`pad_tone0`**: Pad Tone CV 0.
- **`pad_tone1`**: Pad Tone CV 1.
- **`pad_tone2`**: Pad Tone CV 2.
- **`pad_tone3`**: Pad Tone CV 3.
- **`pad_tone4`**: Pad Tone CV 4.
- **`pad_tone5`**: Pad Tone CV 5.
- **`pad_tone6`**: Pad Tone CV 6.
- **`pad_tone7`**: Pad Tone CV 7.
- **`pad_tone8`**: Pad Tone CV 8.
- **`pad_tone9`**: Pad Tone CV 9.
- **`pad_tone10`**: Pad Tone CV 10.
- **`pad_tone11`**: Pad Tone CV 11.
- **`pad_tone12`**: Pad Tone CV 12.
- **`pad_tone13`**: Pad Tone CV 13.
- **`pad_tone14`**: Pad Tone CV 14.
- **`pad_tone15`**: Pad Tone CV 15.

## Outputs

- **`out`**: Drum mix output.
- **`pad0`**: Individual pad outputs. 0
- **`pad1`**: Individual pad outputs. 1
- **`pad2`**: Individual pad outputs. 2
- **`pad3`**: Individual pad outputs. 3
- **`pad4`**: Individual pad outputs. 4
- **`pad5`**: Individual pad outputs. 5
- **`pad6`**: Individual pad outputs. 6
- **`pad7`**: Individual pad outputs. 7
- **`pad8`**: Individual pad outputs. 8
- **`pad9`**: Individual pad outputs. 9
- **`pad10`**: Individual pad outputs. 10
- **`pad11`**: Individual pad outputs. 11
- **`pad12`**: Individual pad outputs. 12
- **`pad13`**: Individual pad outputs. 13
- **`pad14`**: Individual pad outputs. 14
- **`pad15`**: Individual pad outputs. 15

## Parameters

- **`type`** / **`model`** (`0` – `13`, default `0`): Synthesized `DrumModel` selector (`0`: `kick`, `1`: `snare`, `2`: `hat_closed`, `3`: `hat_open`, `4`: `clap`, `5`: `crash`, `6`: `ride`, `7`: `cowbell`, `8`: `tom`, `9`: `conga`, `10`: `bongo`, `11`: `shaker`, `12`: `guiro`, `13`: `tambourine`).
- **`master_tune`** (`0.0` – `1.0`, default `0.5`): Global tuning offset across the drum kit.
- **`analog_drift`** (`0.0` – `1.0`, default `0.0`): Deterministic per-pad hit-to-hit analog tolerance drift (`±1.5%` pitch, `±5.0%` decay, `±3.0%` tone/cutoff, `±0.35 dB` gain; `0.0` keeps consecutive hits bit-identical).
- **Pad 0-15 Parameters** (`pad0_*` – `pad15_*`):
  - **`model`** (`0` – `13`): Synthesized `DrumModel` for the specific pad (pad `14` defaults to `13`: `tambourine`).
  - **Pitch**: Tuning for the specific pad.
  - **Level**: Volume for the specific pad.
  - **Decay**: Decay time for the envelope.
  - **Tone**: Continuous spectral tone/shimmer control (`0.0` – `1.0`).
  - **Sample**: Index of the sample to use (if in sample mode).
