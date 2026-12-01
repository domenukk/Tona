# OscOut Module

The `OscOut` module streams audio-reactive envelopes, control signals, and multi-argument float tuples over a lock-free SPSC ring buffer (`ExternalSignalEvent`) to [`ExternalIoWorker`], which formats and transmits standard **OSC 1.0 (`Open Sound Control`)** UDP packets off the real-time audio thread.

## Description

`OscOut` acts as both a zero-latency audio/control passthrough tap and an external signal sink (`NodeSubsystemRole::ExternalSignalSink`). It decimates high-rate audio/control signals to `rate` Hz (default `120.0 Hz`) and applies change-hysteresis filtering (`epsilon`, default `0.001`) so redundant UDP packets are suppressed during static periods. When `RenderSubsystemMask::EXTERNAL_SIGNAL_OUT` is disabled (such as during headless `.wav` or `.mp4` renders), `OscOut` is bypassed in $O(1)$ time and any dedicated upstream analysis branches are pruned.

## Inputs

- **`in`**: Primary audio or control signal to transmit via OSC and pass through.
- **`arg2`**: Optional second OSC float argument.
- **`arg3`**: Optional third OSC float argument.
- **`arg4`**: Optional fourth OSC float argument.
- **`rate`**: Maximum OSC packet transmission rate in Hz.
- **`epsilon`**: Change hysteresis threshold below which redundant OSC packets are suppressed.
- **`arg_count`**: Number of float arguments per OSC message (1 to 4).

## Outputs

- **`out`**: Zero-latency audio passthrough.

## Parameters

- **`arg2`**: Optional second OSC float argument (`-10000.0` to `10000.0`, default `0.0`).
- **`arg3`**: Optional third OSC float argument (`-10000.0` to `10000.0`, default `0.0`).
- **`arg4`**: Optional fourth OSC float argument (`-10000.0` to `10000.0`, default `0.0`).
- **`rate`**: Maximum OSC packet transmission rate in Hz (`1.0` to `1000.0`, default `120.0`).
- **`epsilon`**: Change hysteresis threshold (`0.0` to `1.0`, default `0.001`).
- **`arg_count`**: Number of float arguments per OSC message (`1.0` to `4.0`, default `1.0`).
- **`target`**: Target UDP host:port string (e.g. `"127.0.0.1:9000"`).
- **`address`**: OSC address pattern string (e.g. `"/vibe/kick_env"`).
- **`bypass`**: Bypass state (`0.0` or `1.0`, default `0.0`).
