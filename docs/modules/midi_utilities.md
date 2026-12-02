# Midi Utilities (Note to Frequency)

A utility module that converts MIDI Note Number to Frequency (Hz).

## Usage

Connect a MIDI source to the `in` port. The `out` port will emit the frequency of the last pressed note.

## Ports

- **Inputs**:
  - `in`: MIDI Note events or Note Number (Control). (Mandatory)
  - `events`: Alias for 'in' (Legacy)
- **Outputs**:
  - `out`: Frequency (Hz) of last note.
  - `gate`: Gate signal (1.0 = Note On, 0.0 = Note Off).

## Inputs

- **`in`**: MIDI Note events or Note Number (Control).
- **`events`**: Alias for 'in' (Legacy)

## Outputs

- **`out`**: Frequency (Hz) of last note.
- **`gate`**: Gate signal (1.0 = Note On, 0.0 = Note Off).
