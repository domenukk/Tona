# Equalizer

A 4-Band Parametric Equalizer with per-band `Q` and selectable 2nd-order filter shapes (`#hpf`, `#low_shelf`, `#bell`, `#notch`, `#high_shelf`, `#lpf`).

## Bands

1. **Low Band**: Defaults to `#low_shelf` (`Q = 0.707`).
   - **Freq**: Corner/cutoff frequency (`low_freq`).
   - **Gain**: Boost or cut in dB (`low_gain`).
   - **Q**: Bandwidth / resonance factor (`low_q`).
   - **Shape**: Filter shape (`low_shape`).
2. **Peak 1**: Defaults to `#bell` (`Q = 1.0`).
   - **Freq**: Center frequency (`peak1_freq`).
   - **Gain**: Boost or cut in dB (`peak1_gain`).
   - **Q**: Quality factor / bandwidth (`peak1_q`).
   - **Shape**: Filter shape (`peak1_shape`).
3. **Peak 2**: Defaults to `#bell` (`Q = 1.0`).
   - **Freq**: Center frequency (`peak2_freq`).
   - **Gain**: Boost or cut in dB (`peak2_gain`).
   - **Q**: Quality factor / bandwidth (`peak2_q`).
   - **Shape**: Filter shape (`peak2_shape`).
4. **High Band**: Defaults to `#high_shelf` (`Q = 0.707`).
   - **Freq**: Corner/cutoff frequency (`high_freq`).
   - **Gain**: Boost or cut in dB (`high_gain`).
   - **Q**: Bandwidth / resonance factor (`high_q`).
   - **Shape**: Filter shape (`high_shape`).

## Ports

- **Inputs**:
  - `in`: Audio Input.
  - `low_freq`, `low_gain`, `low_q`, `low_shape`, `peak1_freq`, `peak1_gain`, `peak1_q`, `peak1_shape`, `peak2_freq`, `peak2_gain`, `peak2_q`, `peak2_shape`, `high_freq`, `high_gain`, `high_q`, `high_shape`, `bypass`: Control inputs for the 4 bands.
- **Outputs**:
  - `out`: Audio Out.

## Inputs

- **`in`**: Audio In
- **`low_freq`**: Low Shelf Freq
- **`low_gain`**: Low Shelf Gain
- **`peak1_freq`**: Peak 1 Freq
- **`peak1_gain`**: Peak 1 Gain
- **`peak1_q`**: Peak 1 Q
- **`peak2_freq`**: Peak 2 Freq
- **`peak2_gain`**: Peak 2 Gain
- **`peak2_q`**: Peak 2 Q
- **`high_freq`**: High Shelf Freq
- **`high_gain`**: High Shelf Gain
- **`bypass`**: Bypass EQ (0=Active, 1=Bypassed)
- **`low_q`**: Low Band Q
- **`high_q`**: High Band Q
- **`low_shape`**: Low Band Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)
- **`peak1_shape`**: Peak 1 Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)
- **`peak2_shape`**: Peak 2 Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)
- **`high_shape`**: High Band Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)

## Outputs

- **`out`**: Audio Out

## Parameters

- **Low Band**: Corner frequency, Gain (dB), Q, and Shape.
- **Peak 1 & 2**: Center frequency, Gain (dB), Q (bandwidth), and Shape.
- **High Band**: Corner frequency, Gain (dB), Q, and Shape.
