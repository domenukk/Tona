# Mid/Side

Stereo Mid/Side matrix encoder, decoder, and independent M/S gain and width processor.

## Overview

`Mid/Side` (`MidSideNode`) processes audio and control signals inside the `TonaRack` modular graph and `Tona` engine with real-time parameter smoothing and zero-allocation buffer pooling.

## Inputs

- **`left`**: Left channel input
- **`right`**: Right channel input
- **`mid_gain`**: Mid channel gain
- **`side_gain`**: Side channel gain
- **`width`**: Stereo width (0=mono, 1=normal, 2=wide)
- **`mode`**: Mode (0=Encode, 1=Decode, 2=Process)

## Outputs

- **`left_out`**: Left / Mid output
- **`right_out`**: Right / Side output
