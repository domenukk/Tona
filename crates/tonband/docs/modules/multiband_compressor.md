# Multiband Compressor

A 3-band dynamics processor utilizing Linkwitz-Riley 4th-order (24dB/octave) crossovers.
It allows independent compression of low, mid, and high frequencies.

## Controls

- **L/M Xover**: Frequency splitting the Low and Mid bands.
- **M/H Xover**: Frequency splitting the Mid and High bands.
- **Thresh**: Compress threshold per band.
- **Ratio**: Gain reduction ratio per band.
- **Attack/Release**: Envelope timing per band.
- **Gain**: Makeup gain per band.
- **Auto Makeup**: Auto makeup gain per band (Low, Mid, High).

## Inputs

- **`in`**: Stereo Input
- **`crossover1`**: Low-Mid Crossover
- **`crossover2`**: Mid-High Crossover
- **`l_thresh`**: Low Threshold
- **`l_ratio`**: Low Ratio
- **`l_attack`**: Low Attack
- **`l_release`**: Low Release
- **`l_makeup`**: Low Makeup
- **`l_knee`**: Low Knee
- **`m_thresh`**: Mid Threshold
- **`m_ratio`**: Mid Ratio
- **`m_attack`**: Mid Attack
- **`m_release`**: Mid Release
- **`m_makeup`**: Mid Makeup
- **`m_knee`**: Mid Knee
- **`h_thresh`**: High Threshold
- **`h_ratio`**: High Ratio
- **`h_attack`**: High Attack
- **`h_release`**: High Release
- **`h_makeup`**: High Makeup
- **`h_knee`**: High Knee
- **`lookahead`**: Lookahead
- **`bypass`**: Bypass Compressor (0=Active, 1=Bypassed)

## Outputs

- **`out`**: Combined Output (sum of all bands)
- **`low`**: Low Band Output
- **`mid`**: Mid Band Output
- **`high`**: High Band Output
