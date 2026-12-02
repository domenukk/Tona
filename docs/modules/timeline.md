# Timeline Module

The Timeline module tracks position, tempo, and record state for the Tona audio engine.

## Description

The Timeline node serves as the global transport and timekeeper for the audio graph. It manages tempo (BPM), time signature, and provides a centralized reference for synchronization across all other nodes.

## Features

- Real-time transport tracking.
- Tempo and time signature management.
- Synchronization source for sequencers and modulation.

## Inputs

- **`play`**: Play Trigger
- **`stop`**: Stop Trigger
- **`record`**: Record State

## Outputs

- **`position_out`**: Current Position Ramp
- **`tempo_out`**: Current Tempo
- **`recording_out`**: Current Record State

## Parameters

- **`position`**: Current transport position in beats.
- **`tempo`**: Tempo in Beats Per Minute (BPM).
- **`playing`**: Playback state (0.0 = Stopped, 1.0 = Playing).
- **`recording`**: Recording state (0.0 = Off, 1.0 = On).
- **`time_sig_num`**: Time signature numerator (e.g., 4).
- **`time_sig_den`**: Time signature denominator (e.g., 4).
