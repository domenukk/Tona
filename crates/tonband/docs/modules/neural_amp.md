# NeuralAmp

Pure-Rust Neural Amp Modeler (`.nam`) amplifier, pedal, and studio gear modeler supporting `.nam` v0.5.0–v0.7.0 (`Linear`, `ConvNet`, `LSTM`, `WaveNet` A1/A2 with `condition_dsp`, post-stack `Head`, 8 `FiLM` hooks, and gated/blended activations, `SlimmableWavenet`, `SlimmableContainer`, and `Sequential`). Includes a SIMD planar fast path for A2-Lite (`C=3`) and A2-Full (`C=8`), host/model sample-rate resampling, HIIR polyphase oversampling (`1x`/`2x`/`4x`/`8x`), dBu input calibration, `-18 dBFS` loudness normalization, a 5 Hz first-order DC blocker, an input noise gate, and a 3-band tone stack.

## Overview

`NeuralAmp` (`NeuralAmpNode`) loads standard `.nam` JSON captures across native desktop, mobile, embedded `no_std + alloc`, and WebAssembly (`AudioWorklet` / `TonaRack`) with zero real-time heap allocations during `process()`.

## Inputs

- **`in`**: Mono/Stereo Input
- **`model`**: Neural Amp Modeler (.nam) JSON file path
- **`input_gain`**: Pre-model input gain in dB
- **`output_gain`**: Post-model output gain in dB
- **`gate`**: Input noise gate threshold in dB (-100 disables)
- **`bass`**: Tone stack low shelf gain at 150 Hz
- **`mid`**: Tone stack peaking midrange gain at 425 Hz
- **`treble`**: Tone stack high shelf gain at 1800 Hz
- **`normalize`**: Normalize output loudness using .nam metadata
- **`target_loudness`**: Target loudness normalization level in dB
- **`calibrate`**: Enable dBu input calibration against .nam metadata
- **`input_dbu`**: Interface 0 dBFS peak level in dBu when calibrate is enabled
- **`oversample`**: HIIR polyphase oversampling factor (0=1x, 1=2x, 2=4x, 3=8x)
- **`stereo_mode`**: Voice mode (0=Mono shared model, 1=Dual-Mono stereo)
- **`quality`**: Slimmable model quality tier (0=Lite, 1=Full)
- **`dc_block`**: First-order 5 Hz DC blocker after model
- **`mix`**: Dry/Wet mix (0=Dry, 1=Wet)

## Outputs

- **`out`**: Stereo Output

## Tona Language Usage

```tona
guitar = PolySynth(waveform: #saw, cutoff: 4khz)
    .nam("models/crunch.nam", drive: 4db, bass: 1.5db, treble: 1db, oversample: #2x)

#chorus 4bars {
    guitar.nam.drive -> 9db over 2bars
}
```

Standalone node routing is also supported (`amp = NeuralAmp("models/crunch.nam")`, `src -> amp -> out`). Common aliases: `drive` (`input_gain`), `gain` (`output_gain`), `threshold` (`gate`), `low` (`bass`), `high` (`treble`), `loudness` (`target_loudness`), `dual_mono` (`stereo_mode`), and `model_path` (`model`).

Bundled first-party, license-free example models (`MIT OR Apache-2.0`) live under `assets/models/`: `studio_cab_lowpass.nam` (`Linear`), `warm_tube_clean.nam` (`WaveNet`), `smooth_overdrive_lstm.nam` (`LSTM`), and `adaptive_crunch_slimmable.nam` (`SlimmableContainer`).

## References

- Format & C++ DSP reference: [NeuralAmpModelerCore](https://github.com/sdatkinson/NeuralAmpModelerCore) (`MIT`)
- Model training & `.nam` capture tooling: [Neural Amp Modeler](https://github.com/sdatkinson/neural-amp-modeler)
