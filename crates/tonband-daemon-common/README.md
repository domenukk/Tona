# `tonband-daemon-common`

Zero-dependency shared-memory layout constants, ring-buffer bounds validation, and IPC framing helpers shared by [`tonband`](../tonband/README.md) and the out-of-process plugin host daemons ([`tonband-plugin-host`](../tonband-plugin-host/README.md), [`tonband-clap-host`](../tonband-clap-host/README.md), and [`tonband-au-host`](../tonband-au-host/README.md); `publish = false`).

## Key Public Constants & Functions

- **Layout limits**: `SHM_HEADER_SIZE` (`16` bytes), `SHM_STATE_RESERVED_SIZE` (`4 MiB`), `MAX_CHANNELS` (`16`), `MAX_FRAMES` (`8192`), and `F32_BYTES`.
- **Bounds validation**: `validate_process_bounds`, `validate_state_bounds`, and `advance_ring_tail` guard every shared-memory audio and state transfer against out-of-bounds or overflowing offsets.
- **Framing helper**: `DaemonIo<W>` for deterministic line/message responses in host helpers and tests.

## Testing

```bash
cargo test -p tonband-daemon-common -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
