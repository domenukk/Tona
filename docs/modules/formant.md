# Formant Filter

A vowel formant filter that imposes a vocal-tract resonance envelope on any
input signal, making synths, drums, or noise "speak" vowel colours.

## How it works

Three parallel band-pass resonators are tuned to the first three formant
frequencies (F1/F2/F3) of a chosen vowel and summed with a natural spectral
tilt (higher formants are quieter):

```text
y[n] = (1 - resonance) * x[n]
     + resonance * (g1*BP(F1) + g2*BP(F2) + g3*BP(F3)) * x[n]
```

The `vowel` parameter morphs continuously across the five cardinal vowels
a → e → i → o → u, interpolating each formant frequency. Formant centres follow
the classic adult-male Peterson & Barney measurements.

## Ports

- **in**: Audio input
- **out**: Audio output

## Inputs

- **`input`**: Audio input
- **`vowel`**: Vowel morph position across a(0), e, i, o, u(1)
- **`resonance`**: Formant emphasis (wet/dry blend toward the resonators)

## Formant table (Hz)

| Vowel | F1  | F2   | F3   |
| ----- | --- | ---- | ---- |
| a     | 730 | 1090 | 2440 |
| e     | 530 | 1840 | 2480 |
| i     | 270 | 2290 | 3010 |
| o     | 570 | 840  | 2410 |
| u     | 300 | 870  | 2240 |

## Outputs

- **`out`**: Audio output
