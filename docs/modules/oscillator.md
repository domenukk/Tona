# Oscillator Module

A fundamental sound generation module providing standard waveforms.

## Description

The Oscillator module generates periodic waveforms (Sine, Triangle, Saw, Pulse) at a specified frequency. It is the core building block of subtractive synthesis.

## Features

- **Multiple Waveforms**: Sine, Triangle, Sawtooth, Pulse (Square).
- **Frequency Control**: Set the base frequency in Hz.
- **Detune**: Fine-tune the frequency for thickening sounds.
- **Anti-aliasing**: Uses `PolyBLEP` or oversampling (implementation dependent) for clean generated audio.

## Ports

- **`freq`**: Frequency (Hz) or direct bipolar audio/LFO modulation (-1..1) (Optional)
- **`pw`**: Pulse Width modulation (0-1) (Optional)
- **`waveform`**: Waveform select (0=Sine, 1=Saw, 2=Square, 3=Tri) (Optional)
- **`oversample`**: Oversampling toggle (0=Off, 1=On) (Optional)
- **`fm`**: Frequency Modulation (bipolar -1..1 audio or LFO) (Optional)
- **`fm_depth`**: FM Depth (octaves, 1V/Oct exponential) (Optional)
- **`out`**: Oscillator Output (Mandatory)

## Parameters

- **freq**: Base frequency in Hertz (Hz).
- **pw**: Base pulse width (for Square/Pulse waveform).
- **waveform**: Shape of the generated waveform.
- **oversample**: Enable 2x oversampling to reduce aliasing.
- **fm**: Bipolar frequency modulation offset (-1..1).
- **fm_depth**: Exponential FM depth in octaves (0..4 oct, 1V/Oct).

## Inputs

- **`freq`**: Frequency (Hz) or direct bipolar audio/LFO modulation (-1..1)
- **`pw`**: Pulse Width (0-1)
- **`waveform`**: Waveform (0=Sine, 1=Saw, 2=Square, 3=Tri)
- **`oversample`**: Oversampling (0=Off, 1=On)
- **`fm`**: Frequency Modulation (bipolar -1..1 audio or LFO)
- **`fm_depth`**: FM Depth (octaves, 1V/Oct exponential)

## Outputs

- **`out`**: Oscillator Output
