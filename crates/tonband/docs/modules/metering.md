# Metering Modules

Tona provides several specialized metering nodes for professional audio monitoring. Every
meter passes its audio through unchanged on `out`. The LUFS and true-peak meters also expose
their readings as control outputs, so they can be cabled into any parameter like a modular
synth module:

```tona
lufs.short_term_lufs -> duck.threshold
```

Control outputs are mono buffers with one value per frame. Readings hold their value until
the meter refreshes them.

## `LufsMeterNode`

Professional LUFS (EBU R128) Loudness Meter implementing ITU-R BS.1770 K-weighting. The
momentary (400 ms) and short-term (3 s) windows and the gated integrated loudness are
refreshed every 100 ms hop. Each control output changes at the exact frame a hop completes
and holds until the next one. Before the first audible block every reading is -70 LUFS
(`LUFS_METER_FLOOR`, the BS.1770 absolute gate).

### Inputs

- **`in`**: Audio Input (Mandatory)

### Outputs

- **`out`**: Audio Output (Mandatory, Passthrough)
- **`momentary_lufs`**: Momentary (400 ms) loudness in LUFS
- **`short_term_lufs`**: Short-term (3 s) loudness in LUFS
- **`integrated_lufs`**: Gated integrated programme loudness in LUFS

## `TruePeakMeterNode`

Professional True Peak (Inter-Sample) Meter. See [true_peak_meter.md](true_peak_meter.md)
for its `true_peak_db` control output.

## `SpectrumAnalyzerNode`

Real-time Spectrum Analyzer using FFT.

### Inputs

- **`in`**: Audio Input (Mandatory)

### Outputs

- **`out`**: Audio Output (Mandatory, Passthrough)

## `CorrelationMeterNode`

Stereo Correlation Meter (-1.0 to 1.0) for phase coherency monitoring.

### Inputs

- **`in`**: Audio Input (Mandatory)

### Outputs

- **`out`**: Audio Output (Mandatory, Passthrough)

## Inputs

- **`in`**: Audio Input

## Outputs

- **`out`**: Audio Output
- **`momentary_lufs`**: Momentary (400 ms) loudness in LUFS, held between 100 ms hops
- **`short_term_lufs`**: Short-term (3 s) loudness in LUFS, held between 100 ms hops
- **`integrated_lufs`**: Gated integrated programme loudness in LUFS, held between 100 ms hops
