# Distortion

A multi-mode distortion effect (Tanh, Overdrive, Wavefolder, and Bitcrusher) with optional 2x oversampling to reduce aliasing.

## Usage

Select **Mode** (`0=Tanh`, `1=Overdrive`, `2=Wavefolder`, `3=Bitcrusher`), adjust **Drive** to increase saturation, and enable **Oversample** (`1`) to suppress high-frequency aliasing.

## Inputs

- **`in`**: Mono/Stereo Input
- **`mode`**: Mode: 0=Tanh, 1=Overdrive, 2=Wavefolder, 3=Bitcrusher
- **`drive`**: Drive amount (Tanh: 0-1, Overdrive: 1-20, Wavefolder: 1-8)
- **`mix`**: Mix (0-1)
- **`gain`**: Output Gain
- **`oversample`**: Oversampling (0=Off, 1=On)
- **`tone`**: Tone low-pass filter (Overdrive mode)
- **`symmetry`**: Symmetry offset (Wavefolder mode)
- **`bits`**: Bit depth (Bitcrusher mode)
- **`downsample`**: Downsample factor (Bitcrusher mode)

## Outputs

- **`out`**: Mono/Stereo Output
