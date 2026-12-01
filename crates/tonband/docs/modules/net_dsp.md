# NetworkDsp (`NetDsp`)

Lock-free UDP network audio offload and remote DSP bridge (`NodeSubsystemRole::ExternalSignalSink`).

## Overview

`NetworkDsp` streams audio blocks over UDP to a remote DSP server and mixes back returned audio frames via lock-free SPSC ring buffers (`rtrb`) serviced by a dedicated background network thread. All socket syscalls occur off the real-time audio thread.

## Inputs

- **`input`**: Stereo audio signal to transmit to the remote UDP DSP endpoint (`Audio`).

## Outputs

- **`output`**: Processed audio signal returned from the remote UDP DSP endpoint, or zero-copy passthrough while awaiting remote packets (`Audio`).
