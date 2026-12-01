# `clack-host-node`

A `GraphNode` adapter that hosts CLAP audio plugins inside the [`tonband`](../tonband/README.md) audio graph. Wraps the `clack-host` library to run CLAP plugins as graph processing nodes.

## Features

- **CLAP plugin hosting**: Load and run CLAP audio plugins as graph nodes
- **Audio I/O**: Stereo audio input/output with automatic de-interleaving
- **MIDI support**: Forwards MIDI note events to hosted plugins
- **GUI integration**: Optional plugin GUI display via `clack-extensions`
- **Extension support**: Audio ports, note ports, GUI, state, latency, and tail extensions

## Architecture

The node manages plugin lifecycle (init, activate, process, deactivate) and translates between the `tonband` audio graph's data model and the CLAP C API.
