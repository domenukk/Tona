# ShmOut Module

The `ShmOut` module streams audio/control snapshots over a lock-free SPSC ring buffer (`ExternalSignalEvent`) to [`ExternalIoWorker`], which writes [`ShmExternalFrame`] packets directly into a POSIX / OS shared-memory segment ([`ShmRingBuffer`]) for sub-millisecond inter-process communication with external visualizers, TouchDesigner, Blender, or native C++/Rust tools.

## Description

`ShmOut` acts as both a zero-latency audio/control passthrough tap and an external IPC sink (`NodeSubsystemRole::ExternalSignalSink`). When `RenderSubsystemMask::EXTERNAL_SIGNAL_OUT` is disabled, `ShmOut` is bypassed in $O(1)$ time and any dedicated upstream analysis branches are pruned.

## Inputs

- **`in`**: Primary audio or control signal written to shared memory and passed through.
- **`aux1`**: Optional auxiliary control/audio value packed into channel 2.
- **`aux2`**: Optional auxiliary control/audio value packed into channel 3.
- **`channels`**: Number of active IPC channels (1 to 4).
- **`rate`**: Shared-memory frame update rate in Hz (1 to 1000 Hz).

## Outputs

- **`out`**: Zero-latency audio passthrough.

## Parameters

- **`aux1`**: Auxiliary channel 2 value (`-10000.0` to `10000.0`, default `0.0`).
- **`aux2`**: Auxiliary channel 3 value (`-10000.0` to `10000.0`, default `0.0`).
- **`channels`**: Number of active IPC channels (`1.0` to `4.0`, default `2.0`).
- **`rate`**: Shared-memory frame update rate in Hz (`1.0` to `1000.0`, default `240.0`).
- **`name`**: Shared-memory segment name hint (default `"/tona_shm_0"`).
- **`bypass`**: Bypass state (`0.0` or `1.0`, default `0.0`).
