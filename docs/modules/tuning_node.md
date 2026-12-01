# Tuning Fork Module

The Tuning Fork module applies microtonal tuning to MIDI events using Scala (.scl) files.

## Description

The Tuning Fork node parses Scala files and maps incoming MIDI notes to precise frequencies by utilizing MPE (MIDI Polyphonic Expression) pitch bend messages on separate channels. It enables microtonal and non-Western scales to be played on standard MIDI instruments that support MPE.

## Features

- **Microtonal Mapping**: Converts MIDI notes to frequencies defined in Scala files.
- **MPE Integration**: Uses Pitch Bend per channel to achieve precise microtonal pitch.
- **Dynamic Allocation**: Automatically allocates MIDI channels (1-15) for voices.

## Inputs

- **`midi_in`**: MIDI Input

## Outputs

- **`midi_out`**: Microtonal MPE MIDI

## Parameters

- **`scl_data`**: (String) The Scala (.scl) scale data.
- **`pitch_bend_range`**: Pitch bend range in semitones (Default: 48.0).
