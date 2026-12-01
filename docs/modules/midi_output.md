# Midi Output Module

The Midi Output module collects MIDI events from the graph and dispatches them over a lock-free `rtrb` ring (`ExternalSignalEvent`) to `ExternalIoWorker` and a configured `MidiOutputSink` (native hardware MIDI port or loopback capture), as well as exposing them via `get_midi_output`.

## Features

- **Exhaustive MIDI 1.0 Encoding**: Encodes `NoteOn`, `NoteOff`, `ControlChange`, `PolyPressure`, `ChannelPressure`, `PitchBend`, `ProgramChange`, `Clock`, `Start`, `Continue`, `Stop`, `MidiTimeCode`, `SongPositionPointer`, `SongSelect`, and `NoteExpression` messages with exact 1-, 2-, or 3-byte wire lengths.
- **`SysEx` Framing**: Supports chunked `0xF0..0xF7` `SysEx` transmission (`push_sysex`) within fixed 32-byte `ExternalSignalEvent` packets with zero real-time heap allocations.

## Ports

### Inputs

- **`Midi In`**: MIDI buffer containing events to be output.

### Outputs

- None.

## Functionality

The module stores received MIDI events for UI/graph inspection and pushes encoded wire events lock-free to `ExternalIoWorker`, which transmits exact wire bytes to the active hardware `MidiOutputSink`.

## Inputs

- **`midi_in`**: MIDI input to send to hardware/UI

## Outputs

- None
