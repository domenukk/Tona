# Keyboard Input

The Keyboard Input module provides a way to play instruments using the computer keyboard. It injects MIDI events into the graph based on key presses.

## Functionality

- **MIDI Injection**: Captures keyboard events from the application window and converts them to MIDI NoteOn/NoteOff messages.
- **Octave Control**: Usually configured via global settings or key bindings (e.g., Z/X for octave down/up).

## Ports

- **out**: Outputs MIDI events generated from keyboard input.

## Usage

Connect this module to any synthesizer or MIDI effect to play it using your computer keyboard.

## Inputs

- None

## Outputs

- **`out`**: MIDI events from Keyboard.
