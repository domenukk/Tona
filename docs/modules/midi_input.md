# Midi Input Module

Brings external MIDI signals into the graph.

## Description

The Midi Input module captures MIDI messages from external hardware or virtual MIDI ports and injects them into the Tona graph as control data.

## Features

- **Device Selection**: Choose between available MIDI devices.
- **Channel Filter**: Listen to specific MIDI channels.

## Inputs

- **`events`**: Midi events to merge.

## Outputs

- **`out`**: Main MIDI output.
- **`midi_out`**: MIDI events (Duplicate).

## Parameters

- **Device**: MIDI Interface ID.
