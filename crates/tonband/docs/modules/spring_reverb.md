# Spring Reverb Module

Physical spring tank reverb simulating dispersive acoustic wave propagation across parallel metallic springs.

## Description

The Spring Reverb module emulates vintage mechanical spring reverbs with authentic dispersive "chirp" and "boing", high-frequency damping, input drive saturation, and stereo decorrelation.

## Features

- **Physical Dispersion Model**: Cascaded all-pass dispersive delay networks.
- **Adjustable Spring Count**: 1 to 6 parallel mechanical springs.
- **Input Drive**: Non-linear saturation pre-tank.
- **HF Damping**: Tunable absorption across tank reflections.
- **Dry/Wet Mix**: Seamless blend between dry and wet output.

## Inputs

- **`in`**: Stereo Input
- **`tension`**: Spring Tension (dispersion)
- **`damping`**: HF Damping
- **`feedback`**: Feedback Amount
- **`drive`**: Input Drive/Saturation
- **`spring_count`**: Number of Springs
- **`mix`**: Dry/Wet Mix

## Outputs

- **`out`**: Stereo Output
