# `tonalang_test_support`

Shared integration-test helpers for [`tonalang`](../tonalang/README.md) DSP and compiler test suites.

## Overview

- Provides `strip_default_chain` and deterministic offline render helpers in a dedicated library crate so individual `crates/tonalang/tests/*.rs` binaries can measure isolated DSP node output without unused-function warnings under `dead_code = "deny"`.

## Usage

```bash
cargo check -p tonalang_test_support
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
