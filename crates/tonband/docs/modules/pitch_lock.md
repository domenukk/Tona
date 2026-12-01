# PitchLock

Vocal pitch correction, MIDI melody lock, and polyphonic chord harmonizer module.

## Description

The `PitchLock` module detects the fundamental pitch ($f_0$) of the input audio using the YIN/pYIN autocorrelation algorithm and shifts voiced epochs using glottal-epoch-locked pitch-synchronous TD-PSOLA with true vocal-tract formant preservation and latency-aligned unvoiced consonant bypass (plus optional varispeed shifting when `formant_preserve = 0.0`). It supports three pitch-targeting modes:

- **Scale (`mode = 0`, `#scale`)**: Quantizes input pitch to the nearest degree of `(root, scale)`.
- **Melody (`mode = 1`, `#melody`)**: Locks pitch directly to incoming MIDI `NoteOn` notes and MPE/channel `PitchBend` glides.
- **Chord (`mode = 2`, `#chord`)**: Synthesizes up to 4 stereo-spread harmony voices tracking held MIDI chords or a diatonic triad in `(root, scale)`.

## Inputs

- **`in`**: Audio In
- **`midi`**: Optional MIDI notes and pitch bend for Melody (`mode = 1`) and Chord (`mode = 2`) modes

## Outputs

- **`out`**: Audio Out

## Parameters

- **Speed (`speed`)**: How fast it corrects pitch (`0.0` = slow, `1.0` = instant). Default: `0.5`.
- **Amount (`amount`)**: Amount of correction (`0.0` = none, `1.0` = full). Default: `1.0`.
- **Mix (`mix`)**: Wet/dry mix (`0.0` = zero-latency dry bypass, `0.0..1.0` = latency-aligned comb-free parallel dry/wet blend, `1.0` = wet). Default: `1.0`.
- **Root (`root`)**: Scale root pitch class (`0` = C, `1` = C#, ..., `11` = B). Default: `0`.
- **Scale (`scale`)**: Scale preset (`0` = Chromatic, `1` = Major, `2` = Minor, `3` = Dorian, `4` = Phrygian, `5` = Lydian, `6` = Mixolydian, `7` = Locrian, `8` = HarmonicMinor, `9` = MelodicMinor, `10` = PentMajor, `11` = PentMinor, `12` = Blues, `13` = PhrygianDominant, `14` = HungarianMinor, `15` = WholeTone, `16` = Arabic, `17` = JapaneseInzen, `18` = Hirajoshi, `19` = Slendro, `20` = Pelog). Default: `0`.
- **Mode (`mode`)**: Pitch target mode (`0` = Scale, `1` = Melody, `2` = Chord). Default: `0`.
- **Formant Preserve (`formant_preserve`)**: Whether to apply formant preservation (`0.0` = off, `1.0` = on). Default: `1.0`.
- **Formant Shift (`formant_shift`)**: Additional formant spectral tilt shift in semitones (`-12.0` to `12.0`). Default: `0.0`.
- **Pitch Shift (`pitch_shift`)**: Post-quantization transpose offset in semitones (`-24.0` to `24.0`). Default: `0.0`.
- **Spread (`spread`)**: Stereo pan width across chord harmony voices (`0.0` to `1.0`). Default: `0.65`.
- **Dry Lead (`dry`)**: Center lead vocal level mixed beneath chord harmonies (`0.0` to `1.0`). Default: `0.35`.
- **Reference Pitch (`reference_pitch`)**: Optional known reference pitch of the incoming vocal in Hz (`0.0` = auto-detect). Default: `0.0`.
