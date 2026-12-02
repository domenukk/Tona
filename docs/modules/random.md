# Random Mode

A multi-purpose random modulation source. Select between three modes:

- **Sample & Hold**: Captures the input CV when triggered by a rising edge on `trig`. (Essentially stepped randomness).
- **Turing Machine**: Uses a shift-register to produce looping pseudo-random sequences. Change `prob` to alter the loop over time.
- **Perlin Noise**: A continuous, smoothly gliding random signal scaled by `rate`. Use this for organic, slowly evolving drift.

## Inputs

- **`in_signal`**: Source Signal (S&H)
- **`trig`**: Trigger Signal (S&H/Turing)
- **`prob`**: Probability (0.0-1.0) (Turing)
- **`rate`**: Modulation Rate Hz (Perlin)

## Outputs

- **`out`**: Random CV Output
