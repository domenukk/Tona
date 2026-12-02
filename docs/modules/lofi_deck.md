# `LoFiDeck` Module

Analog lo-fi cassette tape and vinyl degradation suite modeling head-bump, azimuth phase loss, stochastic dropouts, surface crackle, and dust pops.

## Description

The `LoFiDeck` module models authentic vintage cassette tape and vinyl record degradation. It provides 55 Hz head-bump low-end resonance ($+4.5\text{ dB}$ peak at $Q=1.6$), right-channel azimuth micro-delay phase comb filtering, stochastic Poisson-triggered tape dropouts ($-6\text{ to }-24\text{ dB}$ amplitude dips), bandpass-filtered vinyl surface crackle, and impulsive vinyl dust pops.

## Inputs

- **`in`**: Audio input
- **`head_bump`**: 55 Hz head-bump resonance boost
- **`azimuth`**: Tape head azimuth alignment phase lag
- **`dropouts`**: Tape oxide dropout probability rate
- **`crackle`**: Vinyl surface crackle and hiss level
- **`pops`**: Vinyl dust pops and impulse click rate
- **`wear`**: High frequency roll-off and magnetic wear

## Outputs

- **`out`**: Degraded Lo-Fi Output
