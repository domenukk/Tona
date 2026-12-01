# `tona-project-store`

Local-first durable project storage engine for [`tona-studio-core`](https://github.com/domenukk/vibevy/blob/main/crates/tona-studio-core/README.md), [`Tona`](https://github.com/domenukk/vibevy/blob/main/tona/README.md), and `tona-server`, combining a CRC32-framed write-ahead log (WAL), atomic compacted snapshots, and a SHA-256 content-addressed audio sample store.

## When to Use It

Add `tona-project-store` when hosting local or server-side Tona studio projects that require crash-safe incremental persistence, automatic recovery from truncated tail writes, deduplicated audio take storage, and durable UI session state.

## Installation

```bash
cargo add tona-project-store
```

## Key Public Types & Modules

- **`fs_store`**: `ProjectStore` trait and `FsProjectStore` (aliased as `NativeFsStore` / `PersistenceStore`) managing on-disk project directories with advisory file locking on native targets.
- **`wal`**: `WalLog` (`WalReader`) implementing append-only CRC32-checked records, torn-tail detection, and automatic quarantine recovery into `RecoveryReport`.
- **`snapshot` & `atomic`**: `atomic_write_durable` (write, `fsync`, rename) and rolling compacted state checkpoints (`snapshots/CURRENT`).
- **`cas`**: `CasStore`, `CasInsertResult`, `SAMPLES_CAS_RELATIVE_PATH`, and `compute_sha256_hex` for deduplicated recorded/imported audio blobs under `.tona/samples/sha256/`.
- **`manifest` & `session_store`**: `ProjectManifest` (`CURRENT_FORMAT_VERSION`), `SyncCursor`, `UiSessionStore` (`SessionStore`), and `StoreError`.

## Testing

```bash
cargo test -p tona-project-store -j 4 -- --test-threads=2
cargo test --doc -p tona-project-store -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
