# Loudness Normalizer

Slow programme-loudness normalizer (`target_lufs` default `-14.0 LUFS`, standard EBU /
streaming reference). It measures the gated integrated (BS.1770) loudness of its input and
moves a makeup gain toward the target with an 8 s time constant. Quiet passages stay quiet
and loud passages stay loud; the programme as a whole lands near the target. The gain is
computed from the input (feed-forward), so it cannot ring or hunt, and it holds while the
input is below the -70 LUFS absolute gate, so silence is never pumped up.

The same DSP is available inside the master bus (bypassed by default via `loudness_off = 1.0`
to preserve quiet intros, breakdowns, and fadeouts; opt in with `loudness_off: 0` or an
explicit genre preset such as `#club`, `#warm`, `#dynamic`, or `#cinematic`). As a standalone
module it can be patched anywhere, and its readings can drive other parameters:

```tona
norm.gain_db -> fx.drive
```

Both control outputs hold one value per block. `programme_lufs` reads -70 LUFS before the
first gated block.

## Inputs

- **`in`**: Audio input
- **`target_lufs`**: Integrated loudness the makeup gain drives toward
- **`max_makeup_db`**: Upper bound on the applied makeup gain
- **`min_makeup_db`**: Lower bound on the applied makeup gain; negative values attenuate

## Outputs

- **`out`**: Normalized audio output
- **`gain_db`**: Applied smoothed makeup gain in dB, held across each block
- **`programme_lufs`**: Gated integrated loudness of the input in LUFS, held across each block
