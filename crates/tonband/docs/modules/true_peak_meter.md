# True Peak Meter

Inter-sample (true) peak meter following ITU-R BS.1770. Each channel runs through a 4x
windowed-sinc interpolator that keeps its history across blocks, so a peak that falls
between two blocks is still caught. The audio passes through unchanged.

The `true_peak_db` output carries the running maximum true peak in dBTP since the last
reset. It changes at the exact frame a new maximum arrives and holds until the next one.
Before any non-silent sample it reads -120 dBTP (`TRUE_PEAK_METER_FLOOR_DBTP`). A 0.5
amplitude sine reads about -6 dBTP.

```tona
tp.true_peak_db -> warning_light.level
```

## Inputs

- **`in`**: Audio Input

## Outputs

- **`out`**: Audio Output
- **`true_peak_db`**: Running maximum true peak in dBTP since the last reset, held between new peaks
