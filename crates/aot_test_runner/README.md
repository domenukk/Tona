# `aot_test_runner`

Ahead-of-time (AOT) test runner for [`tonband`](../tonband/README.md) and [`tona-compiler`](../tona-compiler/README.md). Validates AOT-compiled audio graph exports by executing them against known-good reference outputs.

## Features

- Runs AOT-exported audio graphs outside the main engine
- Validates output correctness against reference data
- Links against C-compiled AOT artifacts via `cc` build script

## Usage

```bash
cargo test -p aot_test_runner
```
