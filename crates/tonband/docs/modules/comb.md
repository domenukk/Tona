# Comb Filter

A tunable comb filter that places evenly spaced spectral notches (and,
optionally, resonant peaks) across the frequency spectrum. Combs are the
building block of flangers, resonators, and metallic/robotic tones.

## How it works

The filter uses an integer delay `D = round(sample_rate / freq)` in a universal
(feedforward + feedback) topology:

```text
xh[n] = x[n] + feedback * xh[n-D]
wet   = xh[n] - depth * xh[n-D]
y[n]  = (1 - mix) * x[n] + mix * wet
```

- With `feedback = 0` and `depth = 1` the response is `1 - z^-D`, giving deep
  **notches** at every integer multiple of `freq`.
- Positive `feedback` adds resonant **peaks** at those same multiples for a
  ringing, tuned character.

## Ports

- **in**: Audio input
- **out**: Audio output

## Inputs

- **`input`**: Audio input
- **`freq`**: Comb tuning frequency; notches/peaks land at its integer multiples
- **`feedback`**: Recursive feedback; positive values create resonant peaks
- **`depth`**: Feedforward notch depth (1.0 = full nulls)
- **`mix`**: Dry/wet blend

## Outputs

- **`out`**: Audio output
