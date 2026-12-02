# Hardware Ping

External Hardware Latency Ping (`HardwarePingNode`).

Continuously synthesizes a phase-locked 13-tone Multi-Tone Delay Measurement (MTDM) stimulus on `hardware_out` and demodulates `hardware_in` to measure sub-sample hardware round-trip latency (up to 65,536 frames) with automatic polarity-inversion detection, noise/attenuation immunity, and zero real-time heap allocations, while reporting converged integer latency to the graph PDC scheduler.

## Inputs

- **`in_port`**: Input
- **`hardware_in`**: Hardware In

## Outputs

- **`out`**: Output
- **`hardware_out`**: Hardware Out
