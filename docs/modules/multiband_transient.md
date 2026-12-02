# Multiband Transient Module

3-band Linkwitz-Riley crossover multiband transient designer with independent attack punch and sustain body shaping per frequency band.

## Description

The `MultibandTransient` module splits an incoming audio stream into Low, Mid, and High frequency bands using phase-coherent 4th-order (24 dB/oct) Linkwitz-Riley crossover filters (`Lr4Branch`). Each band undergoes independent differential envelope extraction (`fast_attack_env - slow_sustain_env`), allowing precise transient attack boosting or softening and sustain body amplification or attenuation without frequency cross-talk.

This is ideal for punch shaping on complex drum buses (e.g. boosting kick thud at 60 Hz without harsh hi-hat attack, or softening snappy snare transients without losing high-frequency shimmer).

## Inputs

- **`in`**: Audio input
- **`low_attack`**: Low band attack punch gain in dB (-24.0 to +24.0 dB)
- **`low_sustain`**: Low band sustain body gain in dB (-24.0 to +24.0 dB)
- **`mid_attack`**: Mid band attack punch gain in dB (-24.0 to +24.0 dB)
- **`mid_sustain`**: Mid band sustain body gain in dB (-24.0 to +24.0 dB)
- **`high_attack`**: High band attack punch gain in dB (-24.0 to +24.0 dB)
- **`high_sustain`**: High band sustain body gain in dB (-24.0 to +24.0 dB)
- **`crossover_low`**: Low/Mid crossover frequency in Hz (default 200 Hz, range 40..1000 Hz)
- **`crossover_high`**: Mid/High crossover frequency in Hz (default 3000 Hz, range 1000..12000 Hz)
- **`mix`**: Dry / Wet mix balance (0.0 to 1.0)
- **`gain`**: Master output linear gain factor

## Outputs

- **`out`**: Multiband transient shaped stereo audio output
