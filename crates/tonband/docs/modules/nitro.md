# Nitro Module

The Nitro module is a dual-sweeping resonant state-variable filter featuring two independent filter stages that can be routed in series or parallel.

## Features

- **Dual Filters**: Two independent filter sections with selectable types (Lowpass, Highpass, Bandpass, Peak).
- **Flexible Routing**: Route filters in Series (Filter 1 -> Filter 2) or Parallel.
- **Resonance Control**: Adjustable resonance for both filter stages.

## Ports

- **`in`**: Audio Input (Mandatory)
- **`cutoff1`**: Cutoff 1 modulation (Optional)
- **`cutoff2`**: Cutoff 2 modulation (Optional)
- **`out`**: Filtered Output (Mandatory)

## Parameters

- **cutoff1**: Filter 1 cutoff frequency (Hz).
- **res1**: Filter 1 resonance.
- **type1**: Filter 1 mode (LP, HP, BP, Peak).
- **cutoff2**: Filter 2 cutoff frequency (Hz).
- **res2**: Filter 2 resonance.
- **type2**: Filter 2 mode (LP, HP, BP, Peak).
- **routing**: Filter routing (Series, Parallel).

## Inputs

- **`in`**: Audio Input
- **`cutoff1`**: Filter 1 Cutoff
- **`res1`**: Filter 1 Resonance
- **`type1`**: Filter 1 Type (0=LP, 1=HP, 2=BP, 3=Peak)
- **`cutoff2`**: Filter 2 Cutoff
- **`res2`**: Filter 2 Resonance
- **`type2`**: Filter 2 Type (0=LP, 1=HP, 2=BP, 3=Peak)
- **`routing`**: Filter Routing (0=Series, 1=Parallel)

## Outputs

- **`out`**: Filtered Output
