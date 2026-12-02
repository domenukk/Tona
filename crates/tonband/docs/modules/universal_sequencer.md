# Universal Sequencer Module

The Universal Sequencer is a powerful multi-track MIDI and automation sequencer with support for pattern-based sequencing, recording, and live performance.

## Description

The Universal Sequencer node manages multiple tracks of MIDI events and automation. It supports complex playback directions (Forward, Backward, Ping-Pong, Random, Drunk), per-track timing divisions, and real-time recording of both MIDI and automation.

## Features

- **Pattern-Based Sequencing**: Support for up to 4 independent patterns per track.
- **Multi-Track Management**: Dynamic track allocation with per-track MIDI and CV outputs.
- **Real-time Recording**: Capture MIDI and automation events live from inputs.
- **Advanced Playback**: Multiple playback directions including Random and Drunk modes.
- **Groove & Quantization**: Built-in swing/groove engine and grid-based quantization.
- **Dynamic Automation**: Automated evaluation of control lanes for any synth parameter.

## Parameters

- **pattern**: Pattern Index (0-3)
- **pattern_len**: Pattern Length override (-1 for default)
- **track**: Active Track Index
- **recording**: Recording Toggle
- **recording_mode**: Recording Mode (Pattern vs Timeline)
- **multi_track_record**: Multi-Track Record Toggle
- **groove_amount**: Groove/Swing Amount
- **quantize**: Quantize Toggle
- **quantize_grid**: Quantize Grid Selection

## Inputs

- **`midi_in`**: MIDI Input for Recording/Thru
- **`recording_in`**: Live Print Recording State from Timeline
- **`pattern`**: Pattern Index Modulation
- **`pattern_len`**: Pattern Length Modulation
- **`track`**: Active Track Index Modulation
- **`recording`**: Recording Toggle Modulation
- **`recording_mode_param`**: Recording Mode Modulation
- **`multi_track_record_param`**: Multi-Track Record Modulation
- **`groove_amount`**: Groove Amount Modulation
- **`quantize`**: Quantize Toggle Modulation
- **`quantize_grid`**: Quantize Grid Modulation
- **`length_in_0`**: Length Override for Track 0.
- **`length_in_1`**: Length Override for Track 1.
- **`length_in_2`**: Length Override for Track 2.
- **`length_in_3`**: Length Override for Track 3.
- **`length_in_4`**: Length Override for Track 4.
- **`length_in_5`**: Length Override for Track 5.
- **`length_in_6`**: Length Override for Track 6.
- **`length_in_7`**: Length Override for Track 7.
- **`length_in_8`**: Length Override for Track 8.
- **`length_in_9`**: Length Override for Track 9.
- **`length_in_10`**: Length Override for Track 10.
- **`length_in_11`**: Length Override for Track 11.
- **`length_in_12`**: Length Override for Track 12.
- **`length_in_13`**: Length Override for Track 13.
- **`length_in_14`**: Length Override for Track 14.
- **`length_in_15`**: Length Override for Track 15.

## Outputs

- **`midi_out_0`**: MIDI output Track 0
- **`midi_out_1`**: MIDI output Track 1
- **`midi_out_2`**: MIDI output Track 2
- **`midi_out_3`**: MIDI output Track 3
- **`midi_out_4`**: MIDI output Track 4
- **`midi_out_5`**: MIDI output Track 5
- **`midi_out_6`**: MIDI output Track 6
- **`midi_out_7`**: MIDI output Track 7
- **`midi_out_8`**: MIDI output Track 8
- **`midi_out_9`**: MIDI output Track 9
- **`midi_out_10`**: MIDI output Track 10
- **`midi_out_11`**: MIDI output Track 11
- **`midi_out_12`**: MIDI output Track 12
- **`midi_out_13`**: MIDI output Track 13
- **`midi_out_14`**: MIDI output Track 14
- **`midi_out_15`**: MIDI output Track 15
- **`cv1_out_0`**: CV 1 automation output Track 0
- **`cv1_out_1`**: CV 1 automation output Track 1
- **`cv1_out_2`**: CV 1 automation output Track 2
- **`cv1_out_3`**: CV 1 automation output Track 3
- **`cv1_out_4`**: CV 1 automation output Track 4
- **`cv1_out_5`**: CV 1 automation output Track 5
- **`cv1_out_6`**: CV 1 automation output Track 6
- **`cv1_out_7`**: CV 1 automation output Track 7
- **`cv1_out_8`**: CV 1 automation output Track 8
- **`cv1_out_9`**: CV 1 automation output Track 9
- **`cv1_out_10`**: CV 1 automation output Track 10
- **`cv1_out_11`**: CV 1 automation output Track 11
- **`cv1_out_12`**: CV 1 automation output Track 12
- **`cv1_out_13`**: CV 1 automation output Track 13
- **`cv1_out_14`**: CV 1 automation output Track 14
- **`cv1_out_15`**: CV 1 automation output Track 15
- **`cv2_out_0`**: CV 2 automation output Track 0
- **`cv2_out_1`**: CV 2 automation output Track 1
- **`cv2_out_2`**: CV 2 automation output Track 2
- **`cv2_out_3`**: CV 2 automation output Track 3
- **`cv2_out_4`**: CV 2 automation output Track 4
- **`cv2_out_5`**: CV 2 automation output Track 5
- **`cv2_out_6`**: CV 2 automation output Track 6
- **`cv2_out_7`**: CV 2 automation output Track 7
- **`cv2_out_8`**: CV 2 automation output Track 8
- **`cv2_out_9`**: CV 2 automation output Track 9
- **`cv2_out_10`**: CV 2 automation output Track 10
- **`cv2_out_11`**: CV 2 automation output Track 11
- **`cv2_out_12`**: CV 2 automation output Track 12
- **`cv2_out_13`**: CV 2 automation output Track 13
- **`cv2_out_14`**: CV 2 automation output Track 14
- **`cv2_out_15`**: CV 2 automation output Track 15
- **`vol_out_0`**: Volume fade output Track 0
- **`vol_out_1`**: Volume fade output Track 1
- **`vol_out_2`**: Volume fade output Track 2
- **`vol_out_3`**: Volume fade output Track 3
- **`vol_out_4`**: Volume fade output Track 4
- **`vol_out_5`**: Volume fade output Track 5
- **`vol_out_6`**: Volume fade output Track 6
- **`vol_out_7`**: Volume fade output Track 7
- **`vol_out_8`**: Volume fade output Track 8
- **`vol_out_9`**: Volume fade output Track 9
- **`vol_out_10`**: Volume fade output Track 10
- **`vol_out_11`**: Volume fade output Track 11
- **`vol_out_12`**: Volume fade output Track 12
- **`vol_out_13`**: Volume fade output Track 13
- **`vol_out_14`**: Volume fade output Track 14
- **`vol_out_15`**: Volume fade output Track 15
- **`events`**: Alias for midi_out_0 (Legacy)
- **`midi_synth_8`**: Legacy expansion port
- **`midi_drums_0`**: Legacy alias for midi_out_0
- **`midi_drums_1`**: Legacy alias for midi_out_1
- **`midi_drums_2`**: Legacy alias for midi_out_2
- **`midi_drums_3`**: Legacy alias for midi_out_3
- **`midi_drums_4`**: Legacy alias for midi_out_4
- **`midi_drums_5`**: Legacy alias for midi_out_5
- **`midi_drums_6`**: Legacy alias for midi_out_6
- **`midi_drums_7`**: Legacy alias for midi_out_7
- **`midi_synth_0`**: Legacy alias for midi_out_8
- **`midi_synth_1`**: Legacy alias for midi_out_9
- **`midi_synth_2`**: Legacy alias for midi_out_10
- **`midi_synth_3`**: Legacy alias for midi_out_11
- **`midi_synth_4`**: Legacy alias for midi_out_12
- **`midi_synth_5`**: Legacy alias for midi_out_13
- **`midi_synth_6`**: Legacy alias for midi_out_14
- **`midi_synth_7`**: Legacy alias for midi_out_15
