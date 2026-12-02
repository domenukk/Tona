# Audio Clip Module

A module that implements the Audio Clip functionality.

## Description

The Audio Clip module plays back an audio sample synchronized to a beat-based position ramp. It supports phase-vocoder based time-stretching and warp markers.

## Features

- **Time-stretching**: High-quality Phase Vocoder for independent time and pitch control.
- **Warp Markers**: Sample-accurate beat mapping for non-linear timing.
- **BPM Sync**: Automatic synchronization between source and target BPM.

## Inputs

- **`position_in`**: Current Position Ramp

## Outputs

- **`audio_out`**: Audio Output

## Parameters

- **Source BPM (`source_bpm`)**: The original BPM of the audio clip.
- **Target BPM (`target_bpm`)**: The BPM to which the clip should be stretched.
- **Playing (`playing`)**: Gate control for playback.
- **Start Beat (`start_beat`)**: The beat position on the timeline where the clip starts.
- **Length Beats (`length_beats`)**: The duration of the clip in beats.
