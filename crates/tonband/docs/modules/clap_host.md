# CLAP Host Module

The **CLAP Host** module hosts external [CLAP (Clever Audio Plugin)](https://cleveraudio.org/) instruments and effects inside an isolated `tonband-clap-host` child process.

## Description

`ClapNode` runs third-party `.clap` binaries out-of-process over lock-free planar shared-memory v2 buffers, dual OS event pairs, and a global process watchdog (`tonband-clap-host` built directly on permissive `clap-sys = "0.5"`). Isolating plugin execution keeps plugin faults and metadata scans (`--scan`) off the real-time audio callback thread.

## Features

- **Out-of-Process Sandboxing**: Isolated `tonband-clap-host` worker process with automatic watchdog supervision.
- **Planar Shared-Memory DSP**: Zero-allocation audio, MIDI, transport, and parameter modulation rings.
- **Multi-Bus & State Support**: Main stereo output plus four auxiliary buses and binary state save/load.

## Inputs

- **`audio_in`**: Audio Input
- **`param_mod_in`**: Audio-rate modulation input
- **`param_mod_id`**: ID of the CLAP parameter to modulate
- **`midi`**: MIDI event input for hosted plugin instruments

## Outputs

- **`audio_out`**: Main Audio Output
- **`aux_out_1`**: Auxiliary Output Bus 1
- **`aux_out_2`**: Auxiliary Output Bus 2
- **`aux_out_3`**: Auxiliary Output Bus 3
- **`aux_out_4`**: Auxiliary Output Bus 4

## Parameters

- Parameters are dynamically discovered from the hosted CLAP plugin via `clap.params` (`tonband-clap-host --scan --format clap`).
