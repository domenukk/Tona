# WebAssembly Bundles, Profiles, and Size Budgets

This document describes how the four release `.wasm` bundles in this repository are built, which Cargo profiles they use, their measured sizes, and where size and hygiene budgets are enforced.

## Required Tools

`wasm-opt` and `wasm-strip` must be on `PATH`. Every web release build checks both tools up front (`wasm-opt --version` and `wasm-strip --version`) and exits non-zero if either is missing.

| Tool                                              | Version                                                                             |
| :------------------------------------------------ | :---------------------------------------------------------------------------------- |
| `rustc` / `cargo` (`+nightly` for `-Z build-std`) | `1.101.0-nightly (41089d07a 2026-10-27)` / `1.101.0-nightly (cad07cf8e 2026-10-23)` |
| `wasm-bindgen-cli`                                | `0.2.130`                                                                           |
| `wasm-opt` (Binaryen)                             | `version 117`                                                                       |
| `wasm-strip` (WABT)                               | `1.0.36`                                                                            |
| `node` / `npm`                                    | `>= 20.0.0` (measured with `v24.21.0` / `12.0.2`)                                   |
| `just`                                            | `1.59.0`                                                                            |
| `gzip`                                            | `1.14`                                                                              |

## Build Commands

### 1. TonaRack Bevy Modular Synth (`out/tonarack_bg.wasm`)

```bash
just wasm-build-release
```

Underlying commands (`Justfile`):

```bash
wasm-opt --version
wasm-strip --version
CARGO_TARGET_DIR='target/wasm_mt' RUSTFLAGS='--cfg getrandom_backend="wasm_js" -C target-feature=+atomics,+bulk-memory,+mutable-globals,+simd128 -C link-arg=--max-memory=2147483648 -C link-arg=--shared-memory -C link-arg=--import-memory -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base -C link-arg=--export=__heap_base'" --remap-path-prefix=$HOME=/build --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=. -Z location-detail=none" \
  cargo +nightly build -Z build-std=panic_abort,std -Z build-std-features=optimize_for_size --profile wasm-release --config 'profile.wasm-release.lto="fat"' --config 'profile.wasm-release.codegen-units=1' --target wasm32-unknown-unknown -p tonarack --bin tonarack_bin -j 4
wasm-bindgen --out-dir ./out --target web --out-name tonarack target/wasm_mt/wasm32-unknown-unknown/wasm-release/tonarack_bin.wasm
BINARYEN_CORES="${BINARYEN_CORES:-4}" wasm-opt -Oz --converge --enable-threads \
  --low-memory-unused --enable-reference-types --enable-multivalue --enable-bulk-memory --enable-simd \
  --enable-mutable-globals --enable-nontrapping-float-to-int --enable-sign-ext --strip-debug \
  ./out/tonarack_bg.wasm -o ./out/tonarack_bg.wasm
wasm-strip ./out/tonarack_bg.wasm
gzip -9 -k -f ./out/tonarack_bg.wasm ./out/tonarack.js
node -e 'const fs=require("node:fs"),z=require("node:zlib");for(const p of process.argv.slice(1))fs.writeFileSync(p+".br",z.brotliCompressSync(fs.readFileSync(p),{params:{[z.constants.BROTLI_PARAM_QUALITY]:9}}));' ./out/tonarack_bg.wasm ./out/tonarack.js
```

### 2. Tona Web (`tona/web/pkg/*.wasm`) and `tonband` npm SDK (`examples/web_embedding/pkg/`)

```bash
npm run build:wasm
```

To rebuild only `examples/web_embedding/pkg/` (`tonband` + `tonband/worklet` on npm):

```bash
npm run build:wasm:embed
```

Both scripts run `scripts/finalize_tonband_wasm_pkg.mjs` at the end (compiling `src/sdk/worklet.ts` to `worklet.mjs`, `worklet.d.mts`, `worklet.mjs.gz`, and `worklet.mjs.br`, generating `tonband_wasm.node.mjs` and DOM-free `tonband_wasm.node.d.mts`, syncing `tona/web/pkg` into `tona/build/web/pkg` when present, and verifying export parity and zero path leaks). They pass explicit `RUSTFLAGS` preserving `-C target-feature=+bulk-memory,+simd128` alongside `--cfg getrandom_backend="wasm_js"` and `--remap-path-prefix` mappings (`$HOME=/build`, `${RUSTUP_HOME:-$HOME/.rustup}=/rustup`, `${CARGO_HOME:-$HOME/.cargo}=/cargo`, and `$PWD=.`):

```bash
# Built in separate Cargo invocations so `tonband-wasm` never unifies optional studio crates (`flm-*`, `symphonia`):
RUSTFLAGS="--cfg getrandom_backend=\"wasm_js\" -C target-feature=+bulk-memory,+simd128 --remap-path-prefix=$HOME=/build --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=." \
  cargo build --target wasm32-unknown-unknown --profile wasm-release --config 'profile.wasm-release.lto="fat"' --config 'profile.wasm-release.codegen-units=1' -j 4 -p tonband-wasm
RUSTFLAGS="--cfg getrandom_backend=\"wasm_js\" -C target-feature=+bulk-memory,+simd128 --remap-path-prefix=$HOME=/build --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=." \
  cargo build --target wasm32-unknown-unknown --profile wasm-release --config 'profile.wasm-release.lto="fat"' --config 'profile.wasm-release.codegen-units=1' -j 4 -p tona-studio-wasm
# Followed by wasm-bindgen, `wasm-opt -Oz --converge --low-memory-unused ... --strip-debug` (reusing identical raw `tonband_wasm_bg.wasm` output for `examples/web_embedding/pkg/`), `wasm-strip`, and Node `node:zlib` `gzip -9` (`.gz`) + `brotli -9` (`.br`) sidecars.
```

## Static Hosting Without `tona-server` (GitHub Pages)

Tondaw and TonaRack both run as server-less static SPAs in two modes (`tondaw` and standalone `tonarack`):

```bash
# 1. Combined Tondaw (`/`) + TonaRack (`/modular_synth.html`):
python3 -B scripts/build_static_site.py --mode tondaw --base-href /my-repo/

# 2. Standalone TonaRack SPA at `/` (no Flutter build required):
just static-site-tonarack /my-repo/
```

This writes `dist/static-site/` (`index.html`, `404.html`, `.nojekyll`, `sw.js`, `out/tonarack*`, `assets/audio/`, and referenced TonaRack fonts — pruning `.gz`, `.br`, `.symbols`, `.map`, `.d.ts`, and unused renderer files) with `<base href>` set to `/` or `/<repository>/` and `modular_synth.html` stamped with the SHA-256 of `tonarack.{js,_bg.wasm}` for Cache-First zero-byte warm reloads. [`pages.yml`](../.github/workflows/pages.yml) accepts `site_mode` (`auto`, `tondaw`, or `tonarack`, honoring repository variable `TONA_PAGES_MODE`).

What differs from a `tona-server` deployment:

- **Cross-Origin Isolation (`SharedArrayBuffer` + `AudioWorklet`):** Even on headerless static hosts such as GitHub Pages, `sw.js` (`src/worker/sw.ts`) performs a one-time cold-visit bootstrap (`sw.js?coi=1`) and injects `Cross-Origin-Opener-Policy: same-origin` + `Cross-Origin-Embedder-Policy: require-corp` + `Cross-Origin-Resource-Policy: same-origin` on same-origin responses, enabling `SharedArrayBuffer`, `wasm-bindgen-rayon`, and TonaRack's dedicated real-time `AudioWorklet` ring.
- **Server-only features unavailable:** Live collaboration sessions and presence, shared sample storage (`/api/tona/blobs`), the AI co-producer, and server-side auth require `tona-server`. Projects stay in local browser storage; use project `.zip` export and import to move them.

## Cargo Profiles and Web Feature Set

### `[profile.wasm-release]`

Defined in root [`Cargo.toml`](../Cargo.toml):

- Inherits `[profile.release]` (`opt-level = 3`, `lto = "thin"`, `codegen-units = 16`, `strip = "symbols"` unchanged for native binaries) and overrides `strip = "none"` so `wasm-bindgen` can read the `target_features` custom section (`+bulk-memory`, `+simd128`, `+atomics`) before `wasm-opt --strip-debug` and `wasm-strip` strip all custom sections afterward (enforced by `m37_2`).
- Sets `opt-level = "z"`, `lto = "thin"`, `codegen-units = 16`, and `panic = "abort"` by default across Bevy ECS, UI, text shaping, WGSL/WebGL2 shader translation, and serialization crates; release recipes (`just wasm-build-release`, `npm run build:wasm`, and `npm run build:wasm:embed`) override `--config 'profile.wasm-release.lto="fat"' --config 'profile.wasm-release.codegen-units=1'` for peak cross-crate dead-code elimination, and `just wasm-build-release` passes `-Z location-detail=none` with `-Z build-std-features=optimize_for_size` to strip caller-location tables from `out/tonarack_bg.wasm`.
- Overrides `[profile.wasm-release.package.<crate>]` with `opt-level = 3` for `tonband` and its per-sample DSP dependencies (`wide`, `bytemuck`, `libm`, `microfft`, `num-complex`, `num-traits`, `fast_rands`, `rtrb`, `smallvec`).
- [`crates/tonarack/Cargo.toml`](../crates/tonarack/Cargo.toml) places native-only features and crates (`bevy/bevy_pbr`, `bevy/bevy_gizmos`, `bevy/bevy_ui_widgets`, `bevy/jpeg`, `bevy/webgpu`, `bevy_utils/debug`, `tonband/vst3`, `image`, `clap-sys`, `vst3`) under `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]`, splits `tonband/symphonia-web` from desktop AAC/ALAC/ISOMP4, and embeds all 43 factory presets as Zlib-9 blobs (`OUT_DIR/compressed_presets/*.zlib`, `119 KB` vs `3.83 MB` raw JSON) lazily decompressed on first access.

### Studio and SDK Bundles (`tonband-wasm` and `tona-studio-wasm`)

The three studio and SDK bundles (`tona/web/pkg/tonband_wasm_bg.wasm`, `tona/web/pkg/tona_studio_wasm_bg.wasm`, and `examples/web_embedding/pkg/tonband_wasm_bg.wasm`) are built cross-platform via [`scripts/build_wasm.ts`](../scripts/build_wasm.ts) (`CARGO_ENCODED_RUSTFLAGS`, separate Cargo invocations per crate) with `--profile wasm-release` (`opt-level = "z"` on glue crates, `opt-level = 3` on `tonband` and all DSP leaf crates) plus `--config 'profile.wasm-release.lto="fat"' --config 'profile.wasm-release.codegen-units=1'`, followed by `wasm-opt -Oz --converge --low-memory-unused` (reusing the already-optimized `tonband_wasm_bg.wasm` for `examples/web_embedding/pkg/` whenever raw `wasm-bindgen` bytes are SHA-256 identical) and `wasm-strip`, preserving full real-time DSP throughput in 128-frame `AudioWorklet` callbacks and offline Node.js renders while minimizing download size (`tona-studio-wasm` enables optional `flm` by default and exposes opt-in `flm-gpu-wgpu` for WebGPU `PocketTTS` compute).

- `tona/web/pkg/tonband_wasm_bg.wasm`, `tona/web/pkg/tona_studio_wasm_bg.wasm`, `examples/web_embedding/pkg/tonband_wasm_bg.wasm`, and `out/tonarack_bg.wasm` ship alongside pre-compressed `gzip -9` (`.gz`) and `brotli -9` (`.br`) sidecars (honoring `TONA_SKIP_WASM_GZIP=1` across all modes); [`scripts/sync_daw_worker_js.py`](../scripts/sync_daw_worker_js.py) also writes incremental `gzip -9` and `brotli -9` sidecars for `tona/build/web/{main.dart.{wasm,js,mjs},flutter.js,flutter_bootstrap.js,canvaskit/{skwasm,skwasm_heavy,canvaskit}.{wasm,js},assets/assets/examples_catalog.json}` and all synced worker scripts so `tona-server` and `serve_wasm.py` serve pre-compressed Brotli/gzip responses via RFC 9110 negotiation with zero first-request compression stall (automatically pruned by `scripts/build_static_site.py` for static Pages).

## Measured Bundle Sizes and Enforced Caps

Per-bundle size caps, zero-custom-section strip checks, GZIP + Brotli round-trip integrity, and zero unremapped home/workstation path checks are enforced by `wasm_release_bundles_are_stripped_with_zero_custom_or_name_sections` in [`crates/tona-studio-native/tests/m37_2_whole_repo_artifact_freshness_test/main.rs`](../crates/tona-studio-native/tests/m37_2_whole_repo_artifact_freshness_test/main.rs):

| Bundle                                            | Constant                         |             Measured Raw |        Measured Gzip (-9) |      Measured Brotli (-9) |               Enforced Cap |
| :------------------------------------------------ | :------------------------------- | -----------------------: | ------------------------: | ------------------------: | -------------------------: |
| `out/tonarack_bg.wasm`                            | `MAX_TONARACK_BG_WASM_BYTES`     | 32,931,124 B (31.41 MiB) |  10,501,519 B (10.01 MiB) |   7,913,388 B (7.55 MiB)  | `35,000,000` B (33.38 MiB) |
| `tona/web/pkg/tonband_wasm_bg.wasm`               | `MAX_TONA_AUDIO_WASM_BYTES`      | 12,095,344 B (11.54 MiB) |   4,440,990 B (4.24 MiB)  |   3,552,406 B (3.39 MiB)  | `12,800,000` B (12.21 MiB) |
| `tona/web/pkg/tona_studio_wasm_bg.wasm`           | `MAX_TONA_STUDIO_WASM_BYTES`     | 16,563,713 B (15.80 MiB) |   6,136,365 B (5.85 MiB)  |   4,929,190 B (4.70 MiB)  | `17,500,000` B (16.69 MiB) |
| `examples/web_embedding/pkg/tonband_wasm_bg.wasm` | `MAX_WEB_EMBED_AUDIO_WASM_BYTES` | 12,095,344 B (11.54 MiB) |   4,440,990 B (4.24 MiB)  |   3,552,406 B (3.39 MiB)  | `12,800,000` B (12.21 MiB) |

Flutter Web engine/app WASM sidecars generated by `scripts/sync_daw_worker_js.py`:

| Bundle                                    |            Measured Raw |      Measured Gzip (-9) |    Measured Brotli (-9) |
| :---------------------------------------- | ----------------------: | ----------------------: | ----------------------: |
| `tona/build/web/main.dart.wasm`           | 5,693,943 B (5.43 MiB)  | 2,041,759 B (1.95 MiB)  | 1,780,943 B (1.70 MiB)  |
| `tona/build/web/canvaskit/skwasm.wasm`    | 3,612,593 B (3.45 MiB)  | 1,544,204 B (1.47 MiB)  | 1,383,763 B (1.32 MiB)  |
| `tona/build/web/canvaskit/canvaskit.wasm` | 7,315,452 B (6.98 MiB)  | 2,925,332 B (2.79 MiB)  | 2,576,499 B (2.46 MiB)  |
