# Logic Gate Module

Eurorack multi-mode Boolean logic and clock ratchet burst generator for algorithmic rhythmic gating, clock manipulation, and parameter sequencing.

## Description

The `LogicGate` module provides sample-accurate hardware logic operations ($V_{\text{gate}} \ge 0.5\text{V}$) across two inputs (`gate_a` and `gate_b`), combined with a parameterized exponential ratchet burst generator:

### Logic Modes (`mode`)

- **`AND` (0)**: High ($1.0$) only when both $A$ and $B$ are high.
- **`OR` (1)**: High ($1.0$) when either $A$ or $B$ is high.
- **`XOR` (2)**: High ($1.0$) when exactly one of $A$ or $B$ is high (used for offbeat rhythmic subdivisions).
- **`NAND` (3)**: Inverted AND logic.
- **`NOR` (4)**: Inverted OR logic.
- **`XNOR` (5)**: Inverted XOR logic.
- **`FlipFlop` (6)**: T-Flip-Flop toggling state on rising edges of $A$ and resetting on rising edges of $B$.
- **`Comparator` (7)**: Emits $1.0$ when $A \ge B$, else $0.0$.
- **`SampleAndHold` (8)**: Samples analog value $A$ on rising edge of trigger $B$ and holds output.

### Ratchet Burst Generator

When `ratchet_count > 1`, a trigger on `gate_a` launches a sub-pulse burst of $N \in [2..16]$ pulses across `ratchet_duration` with shape:

- **`Linear`** (0): Uniform spacing $\Delta t = \text{const}$.
- **`Accelerate`** (1): Exponentially accelerating burst with decreasing inter-pulse intervals.
- **`Decelerate`** (2): Exponentially decelerating burst with increasing inter-pulse intervals.

## Inputs

- **`gate_a`**: Gate/Audio Input A (threshold = 0.5V)
- **`gate_b`**: Gate/Audio Input B (threshold = 0.5V)
- **`mode`**: Logic mode (0..8)
- **`ratchet_count`**: Ratchet sub-pulse count (1=off/pass-through, 2 to 16 sub-pulses)
- **`ratchet_duration`**: Ratchet burst duration in seconds (0.005s to 2.0s)
- **`ratchet_curve`**: Ratchet timing curve: 0=Linear, 1=Accelerate, 2=Decelerate

## Outputs

- **`out`**: Main logic or ratchet processed audio/gate output
- **`ratchet`**: Dedicated ratchet pulse burst output
- **`inverted`**: Inverted logic output (1.0 - out)
