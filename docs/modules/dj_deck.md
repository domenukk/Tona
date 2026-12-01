# DJ Deck

Turntable and CDJ performance deck with tempo bend, cue points, keylock, and slip mode.

## Overview

`DJ Deck` (`DjDeckNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`track_input`**: Optional continuous audio input for streaming into the ring buffer
- **`speed`**: Target playback speed multiplier
- **`play`**: Play (1.0) / Pause (0.0) toggle
- **`slip_mode`**: Slip Mode active (1.0)
- **`scratch_active`**: Scratch mode active (1.0)
- **`scratch_delta`**: Scratch phase delta in samples
- **`loop_active`**: Loop active (1.0)
- **`loop_start`**: Loop start in samples
- **`loop_length`**: Loop length in samples
- **`spin_up_duration`**: Spin Up Duration (s)
- **`brake_duration`**: Brake Duration (s)
- **`sync_phase_active`**: Phase sync active (1.0)
- **`target_downbeat`**: Target downbeat sample index (e.g. from Deck B)
- **`current_downbeat`**: Current deck downbeat sample index
- **`time_stretch_ratio`**: Time stretch ratio for phase sync

## Outputs

- **`out`**: Stereo Output
