# Wavefield Synthesis (WFS)

The `WFS` (Wavefield Synthesis) module spatializes standard mono/stereo signals for a multi-loudspeaker array.
It simulates the exact acoustic propagation delay and distance attenuation, allowing you to position sounds physically within a room.

### Ports

- **in**: Audio input (Mono or Stereo)
- **x**: Modulatable X position (left/right) of the virtual sound source.
- **y**: Modulatable Y position (depth/front) of the virtual sound source.
- **out**: The N-channel spatialized output to route to the Master Bus.

### Parameters

- **Spacing**: The physical distance between each loudspeaker in your linear speaker array (in meters).

## Inputs

- **`in`**: Audio input (Mono or Stereo).
- **`x`**: Virtual X position.
- **`y`**: Virtual Y position.
- **`spacing`**: Speaker spacing in meters.

## Outputs

- **`out`**: N-channel Wavefield Synthesized output.
