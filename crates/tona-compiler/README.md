# `tona-compiler`

Ahead-of-time (AOT) graph compiler for [`tonband`](https://github.com/domenukk/tona/blob/main/crates/tonband/README.md). Turns serialized patch graphs (`SerializedGraph` JSON) into relocatable native object files via Cranelift or standalone C99 source code for 32-bit ARM and Cortex-M targets.

## When to Use It

Use `tona-compiler` when deploying a fixed `tonband` patch into a firmware image, native game binary, or audio appliance where graph topology is known at build time and you want static node state without runtime graph parsing or JIT compilation.

## Installation

```bash
# CLI binary
cargo install tona-compiler

# Rust library (build.rs or host tooling)
cargo add tona-compiler
```

## Backends & Pipeline

1. Parses and validates a `SerializedGraph` JSON file (enforcing ASCII module identifiers and finite parameter values).
2. Computes topological execution order (`NodeId`) and port channel layout (`PortChannelMode`).
3. Emits code via one of two backends:
   - **Cranelift object backend** (default for the host triple, `x86_64-*`, `aarch64-*`, and other Cranelift targets): writes a native relocatable `.o` object file via `cranelift-object`.
   - **C99 fallback backend** (`c_backend::emit_c`, selected for 32-bit `arm*`, `thumb*` Cortex-M triples, or explicit `c-fallback`): writes self-contained C99 source with escaped literals (`escape_c_string_literal`) and sanitized comments (`sanitize_c_comment`) calling `tonband`'s `aot-exports` C ABI.

## CLI Usage

```bash
# Compile a graph for the current host target triple
cargo run -p tona-compiler -- input_graph.json output.o

# Cross-compile an AArch64 relocatable object file
cargo run -p tona-compiler -- input_graph.json output.o aarch64-unknown-linux-gnu

# Emit portable C99 source (32-bit ARM, Cortex-M thumb*, or explicit fallback)
cargo run -p tona-compiler -- input_graph.json output.c arm-unknown-linux-gnueabihf
cargo run -p tona-compiler -- input_graph.json output.c c-fallback
```

## Testing

```bash
cargo test -p tona-compiler -j 4 -- --test-threads=2
```

_(Cross-compiled ARMv7 and AArch64 object and C99 outputs are also executed under QEMU in CI via `crates/aot_test_runner`.)_

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
