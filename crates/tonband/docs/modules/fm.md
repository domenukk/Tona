# FM Synth

A polyphonic 4-operator FM (Frequency Modulation) synthesizer.

## Features

- **4 Operators**: Each operator has its own ratio, level, and ADSR envelope.
- **Modulation Matrix**: Flexible routing between operators (Op1->Op2, Op2->Op3, etc.).
- **Feedback**: Operators can modulate themselves for complex, noisy textures.
- **Polyphonic**: Multiple voices with independent envelopes.

## Parameters

- **`op[1-4]_ratio`**: Frequency ratio relative to the base frequency.
- **`op[1-4]_level`**: Output level/modulation intensity of the operator.
- **`op[1-4]_attack/decay/sustain/release`**: ADSR envelope for the operator level.
- **`mod_[src]_[dst]`**: Modulation amount from operator `src` to operator `dst`.

## Inputs

- **`midi`**: MIDI Input
- **`cutoff`**: Master Cutoff
- **`resonance`**: Master Resonance
- **`op1_ratio`**: Op 1 Ratio
- **`op1_level`**: Op 1 Level
- **`op1_attack`**: Op 1 Attack
- **`op1_decay`**: Op 1 Decay
- **`op1_sustain`**: Op 1 Sustain
- **`op1_release`**: Op 1 Release
- **`op2_ratio`**: Op 2 Ratio
- **`op2_level`**: Op 2 Level
- **`op2_attack`**: Op 2 Attack
- **`op2_decay`**: Op 2 Decay
- **`op2_sustain`**: Op 2 Sustain
- **`op2_release`**: Op 2 Release
- **`op3_ratio`**: Op 3 Ratio
- **`op3_level`**: Op 3 Level
- **`op3_attack`**: Op 3 Attack
- **`op3_decay`**: Op 3 Decay
- **`op3_sustain`**: Op 3 Sustain
- **`op3_release`**: Op 3 Release
- **`op4_ratio`**: Op 4 Ratio
- **`op4_level`**: Op 4 Level
- **`op4_attack`**: Op 4 Attack
- **`op4_decay`**: Op 4 Decay
- **`op4_sustain`**: Op 4 Sustain
- **`op4_release`**: Op 4 Release
- **`algo`**: Algorithm
- **`lfo_rate`**: LFO Rate
- **`lfo_depth`**: LFO Depth
- **`lfo_shape`**: LFO Waveform (0=Saw 1=Sq 2=Tri 3=Sin)
- **`lfo_dest`**: LFO Destination (0=Pitch 1=Amp 2=Filter)
- **`lfo_sync`**: LFO Sync to Transport
- **`fm_depth`**: FM Depth
- **`cross_mod_depth`**: Cross Voice Mod Depth
- **`carrier_1`**: Carrier 1
- **`carrier_2`**: Carrier 2
- **`carrier_3`**: Carrier 3
- **`carrier_4`**: Carrier 4
- **`mod_env_amount`**: Mod Env Amount
- **`m0_0`**: Mod 0->0
- **`m0_1`**: Mod 0->1
- **`m0_2`**: Mod 0->2
- **`m0_3`**: Mod 0->3
- **`m1_0`**: Mod 1->0
- **`m1_1`**: Mod 1->1
- **`m1_2`**: Mod 1->2
- **`m1_3`**: Mod 1->3
- **`m2_0`**: Mod 2->0
- **`m2_1`**: Mod 2->1
- **`m2_2`**: Mod 2->2
- **`m2_3`**: Mod 2->3
- **`m3_0`**: Mod 3->0
- **`m3_1`**: Mod 3->1
- **`m3_2`**: Mod 3->2
- **`m3_3`**: Mod 3->3
- **`feedback`**: FM Operator Feedback / Self-Modulation

## Outputs

- **`out`**: Audio Output
