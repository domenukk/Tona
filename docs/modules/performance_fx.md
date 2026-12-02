# Performance Fx

## Description

Performance Fx module documentation.

## Ports

- **`in`**: Audio Input (Mandatory).
- **`stutter`**: Stutter Toggle (0/1) (Optional).
- **`tape_stop`**: Tape Stop Toggle (0/1) (Optional).
- **`bitcrush`**: Bitcrush Toggle (0/1) (Optional).
- **`filter_sweep`**: Sweep Toggle (0/1) (Optional).
- **`avalanche`**: Avalanche Macro (0.0 - 1.0) (Optional).
- **`out`**: FX Output (Mandatory).

## Parameters

- **stutter**: Activate beat-repeater / stutter effect.
- **tape_stop**: Activate virtual tape slowdown effect.
- **bitcrush**: Activate bit-depth reduction.
- **filter_sweep**: Activate rising HPF sweep.
- **reverse**: Activate real-time audio reversal (requires buffer).
- **avalanche**: Macro control combining sweep, noise, and stutter.
- **stutter_div**: Select stutter length (1/4, 1/8, 1/16, 1/32).

## Inputs

- **`in`**: Audio Input
- **`stutter`**: Stutter Toggle (0/1)
- **`tape_stop`**: Tape Stop Toggle (0/1)
- **`bitcrush`**: Bitcrush Toggle (0/1)
- **`filter_sweep`**: Sweep Toggle (0/1)
- **`avalanche`**: Avalanche Macro (0.0 - 1.0)
- **`reverse`**: Reverse Toggle (0/1)
- **`stutter_div`**: Stutter Division
- **`gate`**: Gate Chop Toggle (0/1)
- **`pitch_rise`**: Pitch Rise Toggle (0/1)
- **`mix`**: Wet/Dry Mix (0.0 - 1.0)

## Outputs

- **`out`**: FX Output
