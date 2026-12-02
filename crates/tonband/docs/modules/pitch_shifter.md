# Pitch Shifter

Shifts the pitch of incoming audio while maintaining the original tempo.

## Inputs

- **`in`**: Audio In
- **`pitch`**: Pitch (st)
- **`key_shift`**: Key-aware pitch offset in semitones (added to Pitch)
- **`window_size`**: Window Size
- **`mix`**: Mix
- **`formant_preserve`**: Formant Preserve

## Outputs

- **`out`**: Audio Out

## Parameters

- **Pitch**: Base pitch shift amount.
- **Window Size**: Size of the analysis window.
- **Mix**: Balance between dry and pitch-shifted signal.
