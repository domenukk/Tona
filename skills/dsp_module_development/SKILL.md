---
name: dsp_module_development
description: "Develop real-time safe pure-Rust audio DSP modules for the Tona/tonband engine using #[audio_node], GraphNode, SIMD, and fast math. Use when implementing, optimizing, or registering a new Rust DSP node or fixing audio-thread safety/allocations. Don't use for authoring .tona music scripts (use tona) or tuning synth/FX patches inside .tona files (use sound_design or mixing_and_routing)."
---

# Audio Engine DSP Module Development

This skill documents the architecture, real-time safety contracts, and wiring steps for implementing DSP modules in `crates/tonband` and exposing them to Tona.

---

## 1. Real-Time Audio Thread Safety Contracts

The audio callback executes on real-time worker threads (`crates/tonband/src/engine/`). Violating real-time safety causes buffer underruns, clicks, or priority inversion.

### Hard Rules for `process()`

1. **Zero Steady-State Heap Allocations**:
   - Never call `Vec::new()`, `Vec::push()`, `Vec::resize()`, `Box::new()`, `String::from()`, or `format!` inside `process()`.
   - Pre-allocate all state and scratch vectors in `Default::default()` or `activate_impl(sample_rate, max_frames)`.
   - Use fixed stack buffers (bounded by `buffer_pool::MAX_FRAMES`) or borrow pooled buffers from `AudioBufferPool`.
2. **Lock-Free Execution**:
   - Never acquire a blocking `Mutex` or `RwLock` on the audio path.
   - Communicate across threads via atomics or pre-allocated lock-free SPSC/MPMC queues (`rtrb`, `crossbeam_queue::ArrayQueue`).
3. **No I/O or System Calls**:
   - Never touch the filesystem, network sockets, logging locks, or blocking OS syscalls inside `process()`.
4. **Finite, Denormal-Free State**:
   - Guard recursive filters, delays, and feedback loops against subnormals (`1e-20` flush floor) and non-finite inputs, and implement `reset_impl()` and `tail_samples_impl()` where the node holds energy across blocks.

---

## 2. Implementing a Node with `#[audio_node]`

Audio modules in `crates/tonband/src/modules/` use the `#[audio_node]` procedural macro (`crates/tonband-macros`), which generates the `GraphNode` implementation (`crates/tonband/src/graph/node.rs`), compile-time parameter indices, `Param<'a>` slices, and typed input/output structs:

```rust
use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::exp::fast_tanh,
    graph::{AudioBufferExt, ProcessContext, parameter::GraphParameterSmoother},
};

#[audio_node]
#[node(name = "Saturation", doc = "docs/modules/saturation.md")]
#[inputs(
    in_signal(Audio, required, doc = "Audio input"),
    drive(Control, Audio, default = 1.0, min = 0.0, max = 10.0, doc = "Drive amount"),
    mix(Control, Audio, default = 1.0, min = 0.0, max = 1.0, doc = "Dry/wet mix"),
    bypass(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Bypass toggle")
)]
#[outputs(out(Audio, required, doc = "Processed output"))]
#[derive(Debug, Clone)]
pub struct SaturationExampleNode {
    pub drive: f32,
    pub mix: f32,
    pub bypass: f32,
    drive_smoother: GraphParameterSmoother,
}

impl SaturationExampleNode {
    pub fn process_impl(
        &mut self,
        ctx: &ProcessContext,
        inputs: SaturationExampleNodeInputs,
        outputs: &mut SaturationExampleNodeOutputsWriter,
        pool: &AudioBufferPool,
    ) {
        let Some(in_buf) = inputs.in_signal else {
            return;
        };
        let channels = in_buf.channels();
        let frames = ctx.frames;
        let mut out_buf = pool.get_dirty(frames, channels);
        let in_slice = in_buf.as_slice();
        let out_slice = out_buf.as_mut_slice();

        for frame in 0..frames {
            let drive = self.drive_smoother.next(inputs.drive.at(frame));
            let mix = inputs.mix.at(frame).clamp(0.0, 1.0);
            let dry = 1.0 - mix;
            for ch in 0..channels {
                let idx = frame * channels + ch;
                let x = in_slice[idx];
                out_slice[idx] = dry * x + mix * fast_tanh(x * drive);
            }
        }
        outputs.set_out(out_buf);
    }
}
```

---

## 3. Fast Math & SIMD Primitives

Use the `no_std`-compatible approximations in `crates/tonband/src/fast_math/` and SIMD types from `wide` (`f32x4`, `f32x8`) in hot inner loops:

- **Trigonometry (`crate::fast_math::trig`)**: `fast_sin_norm(phase)` evaluates a normalized phase in `[0.0, 1.0)` without libc overhead.
- **Waveshaping (`crate::fast_math::exp`)**: `fast_tanh(x)` provides smooth rational saturation for driven filters and clippers.
- **Pitch & Gain (`crate::fast_math::exp`)**: `fast_exp2(octaves)` and decibel/linear helpers convert semitones and dB values consistently across `std`, `wasm32`, and Cortex-M `no_std`.

---

## 4. Registering & Bridging to Tona

1. **Export and Register the Module**: Add the module to `crates/tonband/src/modules/mod.rs` and register its factory and metadata in `crates/tonband/src/modules/registry/`.
2. **Document the Module**: Add or update its reference sheet in `docs/modules/<module>.md` (for example `docs/modules/saturation.md` or `docs/modules/distortion.md`), referenced by `#[node(doc = "...")]`.
3. **Bridge to Tona**: Map the constructor, `.device(...)` chain shorthand, and parameter aliases in `crates/tonalang/src/audio_engine_bridge/mod.rs` (and its `instrument_params/` / `wiring_and_params/` submodules), and define canonical parameter constants in `crates/tonalang/src/evaluator/constants.rs`.
4. **Refresh Reference Docs**: Run `cargo run -p tonalang --features server,dev-tools --bin gen_reference_docs` so `docs/reference/modules.md` stays synchronized with the module registry.

---

## 5. Verification & Testing

Every audio module must pass:

- Module unit and integration tests in `crates/tonband/tests/modules/` (silence, full-scale, parameter smoothing, `reset()`, `bypass`, and `no_std` compilation on `thumbv7em-none-eabihf` and `thumbv8m.main-none-eabihf`).
- Registration, test, and `docs/modules/*.md` parity via `python3 scripts/check_modules.py`.
- Zero steady-state heap allocation verification in `crates/tonband/tests/hot_path_alloc_test.rs` and glitch/RT-safety audits in `crates/tonband/tests/all_modules_audio_glitch_audit_test.rs`.
