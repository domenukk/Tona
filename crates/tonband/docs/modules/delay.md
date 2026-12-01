# Delay Module

A time-based effect that creates echoes of the input signal.

## Description

The Delay module records the input signal and plays it back after a specified time interval. It features feedback for repeating echoes and mix control.

## Features

- **Feedback**: Controls the number of repeats.
- **Time**: Delay time in seconds or synced to BPM.
- **Mix**: Balance between dry and wet signal.
- **Stereo**: Supports stereo delay (ping-pong or offsets).

## Inputs

- **`input`**: Audio input
- **`time`**: Delay time (seconds)
- **`feedback`**: Feedback amount
- **`mix`**: Dry/Wet mix
- **`mode`**: Mode: 0=Normal, 1=PingPong, 2=Granular, 3=Spring
- **`spread`**: Stereo spread (`PingPong` and `Spring` mode)
- **`pitch`**: Grain pitch shift (semitones)
- **`size`**: Grain size
- **`send_level`**: Output/send level (0-1). 1.0 = unity/neutral. In a fully-wet parallel send this attenuates the wet contribution.
- **`damping`**: High-frequency feedback damping (0=bright, 1=dark)

## Outputs

- **`out`**: Delayed audio output

## Parameters

- **Time**: Delay time (seconds).
- **Feedback**: Amount of output fed back into input (0.0 to 0.99).
- **Mix**: Dry/Wet blend.
