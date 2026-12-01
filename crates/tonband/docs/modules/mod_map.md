# Mod Map Node

The Mod Map node turns a raw bipolar modulation signal (for example an LFO swinging between `-depth` and `+depth`) into an absolute parameter value centred on the parameter's base value.

The script bridge inserts one automatically for every modulation cable (`lfo -> node.param`, `lfo * 0.4 -> node.param`) whose target port expects an absolute value, so the parameter moves around its set value instead of being replaced by the raw LFO signal.

- Linear curve: `out = clamp(center + scale * in, lower, upper)`.
- Octave curve (frequency parameters): `out = clamp(center * 2^(scale * in), lower, upper)`, where `scale` is octaves per unit of modulation.
- Amplitude curve (linear amplitude parameters): `out = clamp(center * max(1 + scale * in, 0), lower, upper)`, modulating multiplicatively around `center` and muting cleanly when `center = 0`.

## Inputs

- **`input`**: Raw bipolar modulation signal
- **`center`**: Unmodulated base value
- **`scale`**: Modulation scale (value units, or octaves for the octave curve)
- **`lower`**: Lower output clamp
- **`upper`**: Upper output clamp
- **`curve`**: Mapping curve (0 = linear, 1 = octaves, 2 = amplitude)

## Outputs

- **`out`**: Mapped absolute parameter value
