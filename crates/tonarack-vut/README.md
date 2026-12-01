# `tonarack-vut`

Application widget and inspector bridge connecting the [`tonarack`](../tonarack/README.md) Bevy modular synthesizer with the [`vut`](../vut/README.md) declarative UI toolkit (`publish = false`).

## Overview

- **`TonaRackVutPlugin` & `ui` module**: Node inspector panels, patch and plugin browsers, and parameter encoders/faders wired directly to [`tonband`](../tonband/README.md) graph state.
- **Shared state integration**: Connects generic `vut` signals, focus, and theme primitives to [`tonarack-common`](../tonarack-common/README.md) resources across desktop and `wasm32` builds.
- **Native dialogs**: Patch and sample file dialogs on desktop targets via `rfd`.

## Testing

```bash
cargo test -p tonarack-vut -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
