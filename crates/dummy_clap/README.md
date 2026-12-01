# dummy_clap

A minimal CLAP audio plugin for testing. Generates a sine wave tone and implements the bare minimum of the CLAP plugin API surface needed for integration testing.

## Features

- Minimal CLAP plugin implementation using `clack-plugin`
- Sine wave audio generation
- Used by integration tests in `tonarack`, `tonband`, and `tonband-clap-host`

## Build

```bash
cargo build -p dummy_clap
```

Produces a `cdylib` shared library that can be loaded by any CLAP host.
