# DmxOut Module

The `DmxOut` module maps audio-reactive envelopes, LFOs, and control signals in `[0.0, 1.0]` to 8-bit DMX512 lighting channels (`0..=255`) and streams updates over a lock-free SPSC ring buffer (`ExternalSignalEvent`) to [`ExternalIoWorker`], which transmits standard **Art-Net (`OpOutput` `0x5000`)** UDP packets at up to `44.0 Hz`.

## Description

`DmxOut` acts as both a zero-latency audio/control passthrough tap and an external lighting sink (`NodeSubsystemRole::ExternalSignalSink`). Each instance drives up to 4 contiguous DMX512 channels starting at 1-based `channel` (`1..=512`) within `universe` (`0..=32767`). When `RenderSubsystemMask::EXTERNAL_SIGNAL_OUT` is disabled, `DmxOut` is bypassed in $O(1)$ time and any dedicated upstream lighting envelope branches are pruned.

## Inputs

- **`in`**: Primary `[0.0, 1.0]` audio or control signal mapped to DMX slot `channel`.
- **`ch2`**: Optional `[0.0, 1.0]` control/audio signal mapped to DMX slot `channel + 1`.
- **`ch3`**: Optional `[0.0, 1.0]` control/audio signal mapped to DMX slot `channel + 2`.
- **`ch4`**: Optional `[0.0, 1.0]` control/audio signal mapped to DMX slot `channel + 3`.
- **`universe`**: Art-Net universe index (0 to 32767).
- **`channel`**: Starting 1-based DMX512 slot index (1 to 512).
- **`slot_count`**: Number of contiguous DMX slots driven by this node (1 to 4).
- **`rate`**: Maximum Art-Net DMX512 refresh rate in Hz (1 to 44 Hz).

## Outputs

- **`out`**: Zero-latency audio passthrough.

## Parameters

- **`ch2`**: Second DMX slot normalized value (`0.0` to `1.0`, default `0.0`).
- **`ch3`**: Third DMX slot normalized value (`0.0` to `1.0`, default `0.0`).
- **`ch4`**: Fourth DMX slot normalized value (`0.0` to `1.0`, default `0.0`).
- **`universe`**: Art-Net universe index (`0.0` to `32767.0`, default `0.0`).
- **`channel`**: Starting 1-based DMX512 slot index (`1.0` to `512.0`, default `1.0`).
- **`slot_count`**: Number of contiguous DMX slots (`1.0` to `4.0`, default `1.0`).
- **`rate`**: Maximum Art-Net DMX512 refresh rate in Hz (`1.0` to `44.0`, default `44.0`).
- **`target`**: Target Art-Net UDP `host:port` string (default `"127.0.0.1:6454"`).
- **`bypass`**: Bypass state (`0.0` or `1.0`, default `0.0`).
