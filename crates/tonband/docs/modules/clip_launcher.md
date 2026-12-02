# Clip Launcher Module

The Clip Launcher module manages a grid of clip slots across multiple tracks, allowing for non-linear playback and live performance workflows similar to Session View.

## Features

- **Multi-track Support**: Manages clips across arbitrary track counts (`> 16` tracks published uncapped via lock-free `TripleBuffer<SessionRuntimeSnapshot>`).
- **4-State Scene Switching (`SceneSwitch`)**: Resolves `Play`, `Stop`, `InheritPlay`, and `Continue` per track based on slot occupancy and per-slot `stop_button_enabled` state.
- **Quantized Launching & Longest-Clip `QueueScene`**: Supports sub-sample beat-ramp quantization, longest-clip scene-cycle scheduling (`queue_scene`), and atomic `cancel_queued_scene` cleanup.
- **Allocation-Free MIDI Note-Off Safety**: Tracks active notes in a 256-byte `[u128; 16]` `ActiveSessionMidiTracker` bitset and flushes deterministic `MidiEvent::NoteOff` events on scene switches, quantized stops, clip completion, loop wraps, and return-to-arrangement.
- **Follow Actions, Play Modes & Pass Capture**: Preserves probabilistic Follow Actions, `ClipPlayMode` (`Forward`/`Reverse`/`PingPong`/`OneShot`), arrangement override/resync, and `SessionCompletedClipPass` recording.
- **Pattern Index Output**: Outputs control signals for each track indicating the active pattern index, volume, and length override.

## Inputs

- **`position_in`**: Global Timeline Position (Beats)

## Outputs

- **`pattern_cv_out_0`**: Active pattern CV for Track 0
- **`pattern_cv_out_1`**: Active pattern CV for Track 1
- **`pattern_cv_out_2`**: Active pattern CV for Track 2
- **`pattern_cv_out_3`**: Active pattern CV for Track 3
- **`pattern_cv_out_4`**: Active pattern CV for Track 4
- **`pattern_cv_out_5`**: Active pattern CV for Track 5
- **`pattern_cv_out_6`**: Active pattern CV for Track 6
- **`pattern_cv_out_7`**: Active pattern CV for Track 7
- **`pattern_cv_out_8`**: Active pattern CV for Track 8
- **`pattern_cv_out_9`**: Active pattern CV for Track 9
- **`pattern_cv_out_10`**: Active pattern CV for Track 10
- **`pattern_cv_out_11`**: Active pattern CV for Track 11
- **`pattern_cv_out_12`**: Active pattern CV for Track 12
- **`pattern_cv_out_13`**: Active pattern CV for Track 13
- **`pattern_cv_out_14`**: Active pattern CV for Track 14
- **`pattern_cv_out_15`**: Active pattern CV for Track 15
- **`volume_cv_out_0`**: Volume CV for Track 0
- **`volume_cv_out_1`**: Volume CV for Track 1
- **`volume_cv_out_2`**: Volume CV for Track 2
- **`volume_cv_out_3`**: Volume CV for Track 3
- **`volume_cv_out_4`**: Volume CV for Track 4
- **`volume_cv_out_5`**: Volume CV for Track 5
- **`volume_cv_out_6`**: Volume CV for Track 6
- **`volume_cv_out_7`**: Volume CV for Track 7
- **`volume_cv_out_8`**: Volume CV for Track 8
- **`volume_cv_out_9`**: Volume CV for Track 9
- **`volume_cv_out_10`**: Volume CV for Track 10
- **`volume_cv_out_11`**: Volume CV for Track 11
- **`volume_cv_out_12`**: Volume CV for Track 12
- **`volume_cv_out_13`**: Volume CV for Track 13
- **`volume_cv_out_14`**: Volume CV for Track 14
- **`volume_cv_out_15`**: Volume CV for Track 15
- **`length_cv_out_0`**: Length Override CV for Track (-1.0 for none) 0
- **`length_cv_out_1`**: Length Override CV for Track (-1.0 for none) 1
- **`length_cv_out_2`**: Length Override CV for Track (-1.0 for none) 2
- **`length_cv_out_3`**: Length Override CV for Track (-1.0 for none) 3
- **`length_cv_out_4`**: Length Override CV for Track (-1.0 for none) 4
- **`length_cv_out_5`**: Length Override CV for Track (-1.0 for none) 5
- **`length_cv_out_6`**: Length Override CV for Track (-1.0 for none) 6
- **`length_cv_out_7`**: Length Override CV for Track (-1.0 for none) 7
- **`length_cv_out_8`**: Length Override CV for Track (-1.0 for none) 8
- **`length_cv_out_9`**: Length Override CV for Track (-1.0 for none) 9
- **`length_cv_out_10`**: Length Override CV for Track (-1.0 for none) 10
- **`length_cv_out_11`**: Length Override CV for Track (-1.0 for none) 11
- **`length_cv_out_12`**: Length Override CV for Track (-1.0 for none) 12
- **`length_cv_out_13`**: Length Override CV for Track (-1.0 for none) 13
- **`length_cv_out_14`**: Length Override CV for Track (-1.0 for none) 14
- **`length_cv_out_15`**: Length Override CV for Track (-1.0 for none) 15

## Parameters

- **Follow Action Type (`follow_action_type`)**: The type of action to take when a clip finished.
- **Follow Action Chance (`follow_action_chance`)**: Probability of taking action A vs action B.
- **Follow Action Time (`follow_action_time`)**: Duration before the follow action triggers.
