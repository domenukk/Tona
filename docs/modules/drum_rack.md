# Drum Rack

128-pad drum rack instrument node with per-pad subchains, 16 choke groups, and 16 return busses.

Supports 2 ms anti-click choke release envelopes and isolated multi-stem outputs.

## Features

- **128 Independent Pads**: Full MIDI note 0..127 mapping.
- **16 Choke Groups**: Smooth 2 ms equal-power anti-click choking between linked voices.
- **16 Internal Return Busses**: Per-pad auxiliary send levels to dedicated internal return chains.

## Ports

- **Inputs**:
  - `midi`: MIDI input for note-on and note-off events.
- **Outputs**:
  - `out`: Master stereo drum rack mix output.
  - `out_kick`: Isolated kick stem output (Pad 36).
  - `out_snare`: Isolated snare, rimshot, and clap stem output (Pads 37-40).
  - `out_hat_closed`: Isolated closed and pedal hi-hat stem output (Pads 42, 44).
  - `out_hat_open`: Isolated open hi-hat stem output (Pad 46).
  - `out_perc`: Isolated percussion and remaining pads stem output.
  - `return_0`: Auxiliary return bus 0 output.
  - `return_1`: Auxiliary return bus 1 output.
  - `return_2`: Auxiliary return bus 2 output.
  - `return_3`: Auxiliary return bus 3 output.

## Inputs

- **`midi`**: MIDI Input

## Outputs

- **`out`**: Drum rack mix output.
- **`out_kick`**: Isolated kick stem output (Pad 36).
- **`out_snare`**: Isolated snare, rimshot, and clap stem output (Pads 37-40).
- **`out_hat_closed`**: Isolated closed and pedal hi-hat stem output (Pads 42, 44).
- **`out_hat_open`**: Isolated open hi-hat stem output (Pad 46).
- **`out_perc`**: Isolated percussion and remaining pads stem output.
- **`return_0`**: Auxiliary return bus 0 output.
- **`return_1`**: Auxiliary return bus 1 output.
- **`return_2`**: Auxiliary return bus 2 output.
- **`return_3`**: Auxiliary return bus 3 output.

## Parameters

- **Pad 0-127 Parameters**:
  - **Gain**: Individual pad volume gain.
  - **Pan**: Individual pad stereo pan.
  - **Choke Group**: Choke group assignment (0..15 or None).
  - **Mute / Solo**: Individual pad mute and solo toggles.
  - **Send 0-15**: Send levels to internal return busses.
