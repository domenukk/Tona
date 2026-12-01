# CV Out Node

The Control Voltage Output node maps internal modulation signals (typically in the range 0.0 to 1.0) to physical CV ranges suitable for driving external hardware (like Eurorack synthesizers) via DC-coupled audio interfaces.

It supports different mapping modes to handle linear control, pitch-to-Hz/Volt, and frequency-to-Volt/Octave conversions.

## Parameters

- **`min_voltage`**: Minimum physical voltage output (e.g., -10.0 to 10.0, default: 0.0). Maps to digital 0.0 in linear mode.
- **`max_voltage`**: Maximum physical voltage output (e.g., -10.0 to 10.0, default: 5.0). Maps to digital 1.0 in linear mode.
- **`interface_max_voltage`**: The voltage corresponding to full-scale digital 1.0 (default: 10.0). Used to scale the output digital sample.
- **`base_frequency`**: Base frequency for Volt/Octave mapping (default: 440.0 Hz).
- **`mode`**: Mapping mode.
  - `0` or `Linear`: Linear mapping.
  - `1` or `PitchToHzVolt`: Input is assumed to be pitch, output is proportional to frequency.
  - `2` or `FrequencyToVoltOct`: Input is assumed to be frequency, output is proportional to log frequency.

## Ports

- **Inputs**:
  - `in`: Control signal input.
- **Outputs**:
  - `out`: CV Output (normalized -1.0 to 1.0)

## Inputs

- **`in`**: Modulation input (0.0 to 1.0).

## Outputs

- **`out`**: CV Audio output.

## Details

### Mapping Modes

#### Linear

Maps the input range `[0.0, 1.0]` linearly to `[min_voltage, max_voltage]`.
Formula: `voltage = min_voltage + (max_voltage - min_voltage) * input`

#### Pitch to Hz/Volt

Assumes the input is pitch (0.0-1.0 mapping to 0-10 octaves), output voltage is proportional to frequency.

#### Frequency to Volt/Octave

Assumes the input is frequency (0.0-1.0 mapping to 0-20kHz), output voltage is proportional to log frequency (Volt/Octave) relative to `base_frequency`.
