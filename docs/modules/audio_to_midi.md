# Audio To Midi Module

The Audio To Midi module converts real-time audio input into MIDI notes using YIN pitch detection and transient analysis. It analyzes the incoming audio signal, detects transients using dual-envelope follower logic, and determines the pitch of the transient to generate MIDI note events.

## Ports

| Type  | Name        | Direction | Description |
| ----- | ----------- | --------- | ----------- |
| Audio | `in_signal` | Input     | Input Audio |
| Midi  | `out_midi`  | Output    | Output MIDI |

## Inputs

- **`in_signal`**: Input Audio

## Outputs

- **`out_midi`**: Output MIDI
