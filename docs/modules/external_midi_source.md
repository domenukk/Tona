# External MIDI Source Module

The **External MIDI Source** (`ExternalMidiSourceNode`) module bridges external hardware or IPC ring-buffer MIDI streams directly into the Tona real-time audio graph without heap allocations on the audio thread.

## Features

- **Lock-Free Ring Buffer Ingestion**: Drains incoming `TimedMidiEvent` messages from a lock-free `SendConsumer<TimedMidiEvent>` ring buffer during each audio processing block.
- **Zero-Allocation Real-Time Processing**: Uses a pre-allocated internal scratch buffer (`Vec::with_capacity(64)`) to transfer events into pooled `PooledBuffer<TimedMidiEvent>` instances.
- **Sample-Accurate Timing**: Preserves sample offset timestamps (`TimedMidiEvent.sample_offset`) for jitter-free hardware synthesizer and drum machine triggering.

## Inputs

- None (Hardware / IPC Source Node)

## Outputs

- **`out`**: MIDI Output

## Parameters

- None (Configured via hardware/IPC consumer channel upon node instantiation).
