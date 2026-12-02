# Sampler Module

The Sampler module is a heavyweight audio node designed for advanced loop and instrument manipulation. It supports multisample mapping, disk streaming, time stretching (phase vocoder), and per-voice filters.

## Features

- **Multisampling**: Maps different samples to different note and velocity ranges (zones).
- **Disk Streaming**: Supports streaming large samples directly from storage to minimize memory usage.
- **Time Stretching**: High-quality time stretching and pitch shifting using a Phase Vocoder.
- **Slicing**: Supports dividing samples into slices triggerable by different MIDI notes.
- **Per-Voice Processing**: Each voice has its own amplitude envelope and multi-mode filter.

## Inputs

- **`midi`**: MIDI Input
- **`pitch`**: VPO Pitch Offset
- **`cutoff`**: Filter Cutoff (0.0 - 1.0)
- **`res`**: Filter Res (0.0 - 1.0)
- **`record_in`**: Audio Input for Recording
- **`volume`**: Volume Envelope
- **`speed`**: Playback Speed
- **`pan`**: Stereo Pan

## Outputs

- **`out`**: Audio Output

## Parameters

- **Sample**: Audio sample path / filename to load.
- **Attack**: Envelope attack time (s).
- **Decay**: Envelope decay time (s).
- **Sustain**: Envelope sustain level (0.0 - 1.0).
- **Release**: Envelope release time (s).
- **Cutoff**: Base filter cutoff frequency.
- **Resonance**: Base filter resonance.
- **Filter Type**: Selectable filter mode (Lowpass, Highpass, Bandpass, Notch, Ladder).
- **Drive**: Filter drive/saturation (0.0 - 1.0).
- **Pitch**: Pitch offset in semitones (-24.0 - 24.0).
- **Speed**: Playback speed for time stretching (0.01x - 8.0x).
- **Grain Size**: Grain size for time stretching (ms).
- **Warp**: Enable time stretching / warping.
- **BPM Sync**: Sync playback to transport BPM.
- **Volume**: Output gain multiplier (0.0 - 4.0, default 1.0).
- **Pan**: Stereo balance (-1.0 left to +1.0 right, default 0.0).
