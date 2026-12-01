# MIDI CC Module

## Description

The MIDI CC (Control Change) module extracts a specific MIDI Control Change message from a stream of MIDI events and outputs it as a control signal. It can also filter by MIDI channel.

## Ports

- **Input**: `midi_in` (Midi) - The MIDI event stream.
- **Output**: `out` (Control) - The value of the selected CC parameter (normalized 0.0 to 1.0).

## Parameters

- **CC**: The MIDI Control Change number to listen for (e.g., 1 for Mod Wheel).
- **Channel**: The MIDI Channel to listen on (1-16, or 0 for Omni).

## Inputs

- **`midi_in`**: MIDI Input events
- **`cc`**: CC Number
- **`channel`**: Channel (-1 for Omni)
- **`min`**: Min value
- **`max`**: Max value

## Outputs

- **`out`**: Control signal (min - max)
