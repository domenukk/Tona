# `CodecLoss` Module

Lossy psychoacoustic codec and MDCT/FFT masking simulator modeling MP3, AAC, and low-bitrate digital audio streaming degradation.

## Description

The `CodecLoss` module emulates vintage lossy digital compression artifacts. It models Bark-scale psychoacoustic masking curves, sub-threshold spectral hole cutting, Absolute Threshold of Hearing (ATH) elimination, bitrate-dependent high frequency bandwidth cutoff zeroing, bit-budget quantization, and stochastic packet drop frame loss.

## Inputs

- **`in`**: Audio input
- **`bitrate`**: Target codec bitrate in kbps
- **`masking`**: Psychoacoustic masking threshold depth
- **`packet_loss`**: Stochastic packet frame drop rate
- **`bandwidth`**: High frequency bandwidth cutoff scale

## Outputs

- **`out`**: Codec degraded audio output
