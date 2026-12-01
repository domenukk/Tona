# Zdf Filter

Oversampled Zero-Delay Feedback (TPT implicit solving) multi-topology analog model filter supporting state-variable (LP, HP, BP, Notch, continuous Morph), transistor ladder (12dB & 24dB), nonlinear dual-transistor Sallen-Key (LP & HP), and diode ladder topologies with selectable minimum-phase IIR or linear-phase FIR oversampling (`1x`, `2x`, `4x`, `8x`) and passband bass compensation.

## Inputs

- **`in_audio`**: Audio Input
- **`cutoff`**: Cutoff Frequency Modulation
- **`resonance`**: Resonance Modulation
- **`drive`**: Drive Modulation
- **`morph`**: SVF Morph Position (0.0..1.0)
- **`filter_type`**: Filter Topology (0=SVF LP, 1=SVF HP, 2=SVF BP, 3=SVF Notch, 4=Ladder 12dB, 5=Ladder 24dB, 6=Sallen-Key LP, 7=Sallen-Key HP, 8=Diode Ladder, 9=SVF Morph)
- **`oversample`**: Oversampling Factor (1, 2, 4, 8)
- **`oversample_mode`**: Oversampling Phase Mode (0=MinimumPhaseIir, 1=LinearPhaseFir)
- **`bass_comp`**: Passband Bass Compensation (0.0..1.0)

## Outputs

- **`out_audio`**: Audio Output

## Parameters

- **`cutoff`**: Filter cutoff frequency in Hz (`10.0` to `20000.0`, default `1000.0`).
- **`resonance`**: Filter resonance (`0.0` to `1.0`, default `0.0`).
- **`drive`**: Pre-filter input saturation drive in dB (`0.0` to `36.0`, default `0.0`).
- **`morph`**: Continuous LP → BP → HP → Notch morph position when `filter_type` is `#svf_morph` (`0.0` to `1.0`, default `0.0`).
- **`filter_type`**: Filter topology (`0` / `#svf_lp`, `1` / `#svf_hp`, `2` / `#svf_bp`, `3` / `#svf_notch`, `4` / `#ladder_2p`, `5` / `#ladder_4p`, `6` / `#sallen_key_lp`, `7` / `#sallen_key_hp`, `8` / `#diode`, `9` / `#svf_morph`).
- **`oversample`**: Oversampling factor (`1`, `2`, `4`, or `8`, default `1`).
- **`oversample_mode`**: Oversampling phase mode (`0` / `#iir` for minimum-phase HIIR allpass, `1` / `#fir` for linear-phase FIR with PDC reporting).
- **`bass_comp`**: Passband bass compensation amount (`0.0` to `1.0`, default `0.5`).
