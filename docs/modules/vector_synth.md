# `VectorSynth` Module

4-Corner Planar Vector Morphing Synthesizer and Spatial Crossfader Node.

## Description

The `VectorSynth` node implements 2D Cartesian spatial crossfading to blend four discrete audio sources (`in_a`, `in_b`, `in_c`, `in_d`) using normalized equal-power quadrant panning (where the sum of squared quadrant gains equals 1.0). An internal orbital modulation LFO supports autonomous circular, figure-8, Lissajous, spiral, and random-walk trajectories across the 2D sound space.

## Inputs

- **`in_a`**: Input A (Top-Left / [-1, -1])
- **`in_b`**: Input B (Top-Right / [+1, -1])
- **`in_c`**: Input C (Bottom-Left / [-1, +1])
- **`in_d`**: Input D (Bottom-Right / [+1, +1])
- **`pos_x`**: X position coordinate (-1.0 to +1.0)
- **`pos_y`**: Y position coordinate (-1.0 to +1.0)
- **`orbit_shape`**: Orbital LFO shape (0=Manual, 1=Circle, 2=Figure8, 3=Lissajous, 4=Spiral, 5=RandomWalk)
- **`orbit_speed`**: Orbital LFO speed
- **`orbit_radius`**: Orbital LFO radius / depth

## Outputs

- **`out`**: Vector Morph Output
