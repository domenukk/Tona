# Wavetable Module

The Wavetable module is a morphing wavetable oscillator that allows for complex timbres by scanning through tables of waveforms.

## Description

The Wavetable node uses a set of pre-defined or custom waveforms (tables). By morphing between these tables, it can create evolving sounds that are much richer than simple sine or square waves. It supports oversampling to reduce aliasing at high frequencies.

## Features

- **Full-Bandwidth Built-In Harmonic & Formant-Morphing Banks**: Built-in 4-frame 2048-point wavetable bank (`0.0` pure sine → `0.33` full-bandwidth harmonic saw `h1..h512` → `0.67` formant-sculpted reed/pulse → `1.0` vocal singer's-formant spectral choir/bell) synthesized with pitch-adaptive Nyquist harmonic truncation (`0.98 * nyquist`) for rich `8–16 kHz` air and zero foldback aliasing.
- **Morphing**: Smoothly interpolates between wavetable frames in either linear time-domain or magnitude/phase spectral mode (`spectral_morph`).
- **Custom Tables**: Load your own 3D wavetable data via the `custom_table` asset port.
- **Oversampling**: 2x oversampling with high-quality downsampling filter.
- **Hermite Interpolation**: High-quality cubic interpolation for smooth playback at any pitch.

## Inputs

- **`freq`**: Frequency (Hz)
- **`morph`**: Wave Morph (0.0 - 1.0)
- **`oversample`**: Oversample (0=Off, 1=On)
- **`custom_table`**: Custom 3D Wavetable Data
- **`custom_table_size`**: Custom Frame Size
- **`spectral_morph`**: Spectral Morph (0=Linear, 1=Spectral)
- **`unison`**: Unison Voices
- **`spread`**: Stereo Spread
- **`detune`**: Detune Amount
- **`midi`**: MIDI Input
- **`midi_controlled`**: MIDI Envelope Controlled (0=Continuous, 1=MIDI Gated)
- **`window`**: Window Function (0=Rect, 1=Hann, 2=Blackman, 3=Hamming)

## Outputs

- **`out`**: Audio Output

## Parameters

- **`freq`**: Base Frequency in Hz.
- **`morph`**: Morph position in the wavetable set.
- **`oversample`**: Oversampling toggle.
- **`custom_table_size`**: Size of the frames in the custom wavetable.
