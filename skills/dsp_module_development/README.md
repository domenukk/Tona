# DSP Module Development Skill

Guide for developing real-time audio DSP modules in pure Rust for `crates/tonband` and exposing them to Tona.

## What is covered

- Implementing `GraphNode` modules with `#[audio_node]` (`crates/tonband-macros`) and `Param<'a>`
- Real-time safety rules: zero steady-state allocations, lock-free queues, parameter smoothing, and denormal guards
- Fast math (`crate::fast_math`) and `wide` SIMD primitives across `std`, `wasm32`, and `no_std`
- Module registry wiring, `docs/modules/*.md` sheets, and Tona bridging (`crates/tonalang/src/audio_engine_bridge/mod.rs`)
- Verification via `scripts/check_modules.py`, `hot_path_alloc_test`, and module test suites

## Related skills

- [mixing_and_routing](../mixing_and_routing/README.md) - Audio graph connections and DAG topology
- [audio_analysis_qa](../audio_analysis_qa/README.md) - Acoustic verification and telemetry metering
