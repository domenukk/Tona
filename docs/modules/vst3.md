# VST3 Wrapper Module

The VST3 Wrapper module allows Tona to host external VST3 plugins.

## Description

The VST3 Wrapper node hosts a VST3 plugin in an out-of-process daemon. This architectural choice provides stability (a plugin crash won't take down the audio engine) and allows for better resource management. Communication between the engine and the plugin daemon happens via shared memory and fast RPC signaling.

## Features

- **Out-of-Process Hosting**: Robust isolation for 3rd party plugins.
- **Shared Memory DSP**: Fast, zero-copy audio data transfer.
- **Real-time Performance**: Optimized signaling for low-latency processing.

## Inputs

- **`audio_in`**: Audio Input
- **`param_mod_in`**: Audio-rate modulation input
- **`param_mod_id`**: ID of the VST3 parameter to modulate
- **`midi`**: MIDI event input for hosted plugin instruments

## Outputs

- **`audio_out`**: Main Audio Output
- **`aux_out_1`**: Auxiliary Output Bus 1
- **`aux_out_2`**: Auxiliary Output Bus 2
- **`aux_out_3`**: Auxiliary Output Bus 3
- **`aux_out_4`**: Auxiliary Output Bus 4

## Parameters

- (Parameters are dynamically discovered from the plugin and managed via the plugin's own UI or generic parameter mapping).
