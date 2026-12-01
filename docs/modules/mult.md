# Mult

Splits one signal into multiple identical copies. Useful for sending a single signal to multiple destinations (e.g. one LFO to Filter and Pitch).

## Features

- **Configurable Outputs**: The number of outputs can be adjusted (default: 2, max: 8).
- **Signal Types**: Supports both Audio and Control signals.

## Ports

- **`in`**: Input Signal. (Mandatory)
- **`out1` - `outN`**: Output copies. (`out1` is Mandatory)

## Parameters

- **Output Count**: Number of output ports (1-8).

## Inputs

- **`in`**: Input Signal

## Outputs

- **`out0`**: Output Signal 0
- **`out1`**: Output Signal 1
