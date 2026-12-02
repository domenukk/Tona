# Arranger Module

The Arranger module processes timeline position information and generates triggers and automation control signals based on clips and automation curves defined in its state.

## Features

- **Clip Triggering**: Generates trigger signals when crossing clip boundaries.
- **Preset Changes**: Sends MIDI Program Change events based on clip overrides.
- **Automation Evaluation**: Evaluates multiple automation curves dynamically and outputs them on separate ports.

## Inputs

- **`position_in`**: Current Position Ramp

## Outputs

- **`trigger_out`**: Clip Triggers
- **`midi_out`**: MIDI Output

## State

The module relies on `ArrangerState` which contains:

- `clips`: A list of clips with start time, length, and optional preset override.
- `automation_curves`: A list of curves targeting specific node parameters.
