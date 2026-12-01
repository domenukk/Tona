# Arpeggiator

Generates arpeggios from chords.

- **Rate**: Speed in Hz.
- **Mode**: `Up`, `Down`, `UpDown`, `Random`, `AsPlayed`, `Chord`.
- **Swing**: Shifts every even step to create groove.
- **Chance**: Probability of playing a step.

## Inputs

- **`in_midi`**: MIDI Input

## Outputs

- **`out`**: MIDI Output
- **`freq`**: Frequency Output (CV)

## Parameters

- **Rate (`rate`)**: Speed in Hz. Range: 0.1 to 32.0.
- **Gate (`gate`)**: Gate Length. Range: 0.01 to 1.0.
- **Mode (`mode`)**: Arp Mode (`Up`, `Down`, `UpDn`, `Rnd`, `Play`, `Chrd`).
- **Octaves (`octaves`)**: Octave Range. Range: 1 to 4.
- **Swing (`swing`)**: Shifts every even step to create groove. Range: 0.0 to 1.0.
- **Chance (`chance`)**: Probability of playing a step. Range: 0.0 to 1.0.
- **Hold (`hold`)**: Latches the notes even after they are released.
- **Bypass (`bypass`)**: Passes MIDI through without arpeggiation.
