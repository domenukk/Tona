# e2e_tests

End-to-end test suite for Tonband and TonaRack. Contains integration tests that exercise the full pipeline from audio engine graph construction through rendering, verifying that the complete system works correctly.

## Dependencies

- [`tonband`](../tonband/README.md) — core DSP graph processing
- [`tonarack`](../tonarack/README.md) — Bevy modular synthesizer application layer
- [`vut`](../vut/README.md) — UI toolkit

## Usage

```bash
cargo test -p e2e_tests
```
