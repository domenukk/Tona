# DiskWriter Module

The DiskWriter module provides a lock-free direct-to-disk recording mechanism.

## Description

Buffers output audio to PSRAM/Disk via a lock-free ringbuffer. It captures the incoming audio signal and safely transfers it to a background thread for writing without taking locks on the audio thread.

## Parameters

Currently, the DiskWriter has no automatable parameters.

## Ports

- **Inputs**:
  - `in`: Audio input to record.
  - `record`: Recording trigger (gate).
- **Outputs**:
  - `out`: Pass-through audio output.

## Inputs

- **`in`**: Audio input to record.
- **`record`**: Gate to record (1.0 = recording).

## Outputs

- **`out`**: Pass-through audio output.
