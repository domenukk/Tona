# True Peak Maximizer

Look-ahead true-peak limiter. It applies a fixed drive, detects inter-sample peaks with the
same 4x BS.1770 interpolator the meters use, and lowers the gain smoothly before a peak
leaves the 5 ms look-ahead delay, so the output stays under the dBTP ceiling. With 0 dB
drive it is transparent for anything already under the ceiling.

The same DSP is the last audio stage of the master bus. As a module it can be patched
anywhere, and its gain reduction can drive other parameters:

```tona
tpmax.gain_reduction_db -> pump.depth
```

`gain_reduction_db` is the deepest gain reduction of each block in dB: 0 when idle, negative
while limiting. It holds one value per block.

## Inputs

- **`in`**: Audio input
- **`drive`**: Static makeup applied before peak detection
- **`ceiling`**: True-peak ceiling the output is held under

## Outputs

- **`out`**: True-peak limited audio output
- **`gain_reduction_db`**: Deepest limiter gain reduction of each block in dB (0 or negative), held across the block
