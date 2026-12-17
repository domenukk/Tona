# Releasing Tona, Tonband, and TonaRack

This document lists the required tools, pre-release verification order, web bundle builds, `crates.io` and `npm` packaging and publish steps, version bump locations, CI workflow coverage, and manual verification items.

## 1. Required Tools

- **Rust toolchains**:
  - **Stable toolchain** (`rust-toolchain.toml`, used for workspace builds, `npm run build:wasm`, `npm run build:wasm:embed`, Clippy, rustdoc, packaging, and tests; per-crate MSRV floors span `1.89.0` for leaf crates, `1.93.1` for default `tonband`, `1.95.0` for `tonalang` / `tona-video` / `tona-studio-*` / `tona-project-store`, `1.97.0` for `tona-compiler`, and `1.97.1` for Bevy-backed `tonarack-common` / `vut` / `vut-audio`, so `>= 1.97.1` builds the entire workspace) with targets `wasm32-unknown-unknown`, `thumbv7em-none-eabihf`, and `thumbv8m.main-none-eabihf`:
    ```bash
    rustup toolchain install stable
    rustup target add --toolchain stable wasm32-unknown-unknown thumbv7em-none-eabihf thumbv8m.main-none-eabihf
    ```
  - **Nightly toolchain** with `rust-src` and `wasm32-unknown-unknown` (required by `just wasm-build-release` for `-Z build-std=panic_abort,std` shared-memory/atomics WebAssembly compilation):
    ```bash
    rustup toolchain install nightly --component rust-src
    rustup target add --toolchain nightly wasm32-unknown-unknown
    ```
- **WebAssembly tools**:
  - `wasm-bindgen-cli` matching `Cargo.lock` (`0.2.130`): `cargo install wasm-bindgen-cli --version 0.2.130 --locked`
  - `wasm-opt` (`binaryen`) and `wasm-strip` (`wabt`) — required up front by `just wasm-build-release`, `npm run build:wasm`, and `npm run build:wasm:embed`
  - `gzip`
- **Node.js, npm, & Playwright**: Node.js `>= 20`, `npm` (`npm ci` at repository root), and Playwright Chromium (`npx playwright install --with-deps chromium`) for browser E2E verification.
- **Flutter**: Stable channel (`>= 3.7` Dart SDK, `tona/pubspec.yaml`).
- **Python 3 & `just`**: Python 3 (`python3-dev`, `python3-pytest`, `python3-yaml`, `python3-numpy`, `python3-scipy`) and `just`, used for hygiene scripts, workflow/release tarball verification, and workspace recipes.
- **Linux system libraries**: `pkg-config`, `cmake`, `python3-dev`, `python3-yaml`, ALSA (`libasound2-dev`), JACK (`libjack-jackd2-dev`), `libudev-dev`, X11/Wayland/xkbcommon headers, Vulkan (`libvulkan-dev`, `mesa-vulkan-drivers`), `ffmpeg` (for Flutter/audio CLI tests), and `libclang-dev` (for `--all-features` bindgen crates; `tonband/usb-hid` uses pure-Rust `nusb` with zero `libusb-1.0`, and `tonband/link` uses first-party pure-Rust UDP sync). Optional `vut-audio/video` is 100% pure Rust (`mp4`, `matroska-demuxer`, `rust_h264`, `vp9dec`, `y4m`, `gif`, `yuv`) and requires zero FFmpeg development headers.
- **Windows builds**: Standalone `cargo build` / `cargo clippy --workspace --all-targets` (including `vut-audio --features video`) works out of the box using native WASAPI (`cpal`) and `wgpu`/DX12/Vulkan without FFmpeg, Steinberg ASIO SDK, Visual Studio `tract-linalg`, or any sibling checkout. Opt-in extras: `tonarack/asio` (`CPAL_ASIO_DIR`) and `tonarack/tract-onnx`.
- **External Rust dependencies**: `tmpl-core` (`0.10.9`), `md-tmpl` (`0.10.9`), `llm-tool` (`0.10.8`), `agy-bridge` (`0.16.9`), `wgsl-tmpl` (`0.2.2`), `gpu-compute-derive` (`0.2.2`), `gpu-compute` (`0.2.2`), `flm-audio` (`0.2.2`, backing opt-in `tonband/flm` for in-process cross-platform `PocketTTS` and `AudioSpeechDecoder` RVQ across desktop, mobile, and WebAssembly with zero `flm` subprocess), `flm-agent` (`0.2.2`), `flm-get` (`0.2.2`), and `flm-agy-bridge` (`0.2.2`, backing opt-in `tonalang/flm-agent`) all resolve directly from public `crates.io` with zero sibling-checkout `[patch.crates-io]` overrides.

## 2. Pre-Release Gate Commands (Strict Order)

Run the gates in the order below. Two ordering rules apply:

1. **`python3 -B scripts/lint_hygiene.py` must run before rebuilding release, debug, and web artifacts.** Its self-test writes temporary directories under `target/`, and any source or `Cargo.toml` edit made while fixing lints advances source mtimes checked by `m37_2_whole_repo_artifact_freshness_test`.
2. **After building debug artifacts, copy `target/debug/libtonalang.so` to `/tmp/libtonalang_server.so`** before running `m37_2_whole_repo_artifact_freshness_test` and `flutter test` (`m37_2` checks byte-for-byte identity and freshness between `target/debug/libtonalang.so` and `/tmp/libtonalang_server.so`).

```bash
# 0. On a clean checkout (where gitignored `examples/web_embedding/pkg` does not exist yet):
npm ci && npm run build:wasm:embed

# 1. Source hygiene, formatting, and static checks (run BEFORE artifact rebuilds)
python3 -B scripts/lint_hygiene.py
python3 scripts/check_modules.py
python3 scripts/check_no_studio_mocks.py
python3 scripts/check_preset_coverage.py
python3 -B scripts/verify_skills.py
PYTHONPATH=scripts python3 -B -m pytest scripts/
cargo +nightly fmt --check

# 2. Rust lint, no_std, host daemon, and documentation gates
cargo clippy --workspace --all-targets --all-features -j 4 -- -D warnings
just check-hosts
just check-arm
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps -j 4
cargo test --doc -p tonband -p tonband-macros -p tona-compiler -p tonalang -p tona-video -p tona-studio-protocol -p tona-studio-core -p tona-project-store -p tona-studio-native -p tonarack-common -p vut-core -p vut-derive -p vut -p vut-audio -j 4 -- --test-threads=2

# 3. Rebuild native release + debug binaries/cdylibs, desktop bundle, and all web bundles
cargo build --release -j 4 -p tonalang --features tonalang/server,tonalang/mp3 -p tona-studio-native -p tonarack
cargo build -j 4 -p tonalang --features tonalang/server,tonalang/mp3 -p tona-studio-native -p tonarack
cp target/debug/libtonalang.so /tmp/libtonalang_server.so
npm run build:wasm
npm run build
just wasm-build-release
cd tona && flutter build web --wasm --release --no-web-resources-cdn && flutter build linux --release && cd ..
python3 -B scripts/sync_daw_worker_js.py
node scripts/finalize_tonband_wasm_pkg.mjs

# 4. Self-contained crates.io (.crate) & npm (tonband) package audits
just check-release
python3 -B scripts/verify_release_packages.py

# 5. TypeScript, Vitest, Playwright, Flutter, and Rust workspace + freshness suites
npm run lint
npx vitest run
npx playwright test e2e/web_embedding_examples.spec.ts
(cd tona && flutter analyze --no-pub --no-fatal-infos --fatal-warnings && flutter test --concurrency=2)
cargo test --workspace --exclude tona-studio-native -j 4 -- --test-threads=2
cargo test -p tona-studio-native -j 4 -- --test-threads=2
```

## 3. Building Web Bundles

Three WebAssembly and web distributions are produced from the workspace:

- **Tona Web (`tona/web/pkg` + `tona/build/web`)**: `npm run build:wasm` (via cross-platform `scripts/build_wasm.ts`), `npm run build:worker`, and `cd tona && flutter build web --wasm --release --no-web-resources-cdn`.
- **Node.js + Browser `AudioWorklet` SDK (`examples/web_embedding/pkg`, `tonband`, `tonband/worklet`, and `tonband/wasm` on npm)**: `npm run build:wasm:embed` and `npm run build:embed`.
- **TonaRack Bevy Web App (`out/`)**: `just wasm-build-release` (WebGL2 browser build served via `modular_synth.html` and `index.html`).

See [`docs/web_bundles.md`](./docs/web_bundles.md) for the exact flags, size optimization steps (`wasm-opt`, `wasm-strip`, `gzip -9`), and enforced byte caps, and [`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md) / [`SECURITY.md`](./SECURITY.md) for the zero-GPL/LGPL dependency architecture (`tonalang` default builds enable WAV/FLAC/OGG/PNG; opt-in `tonalang/mp3` -> `tonband/mp3` uses pure-Rust `rusty_mp3` `1.2.5` under `Apache-2.0`; `tonband/usb-hid` uses pure-Rust `nusb` `0.2.9` under `Apache-2.0 OR MIT` with zero `libusb-1.0`; `tonband/link` uses first-party zero-`unsafe` pure-Rust UDP LAN peer sync under `MIT OR Apache-2.0`; `tonarack/vst3-export`, `tonband/vst3`, and `tonband-plugin-host` all use permissive `vst3 = "0.3"` under `MIT OR Apache-2.0`; `vut-audio/video` is 100% pure Rust under permissive licenses with zero system `FFmpeg` libraries).

## 4. Rust Crates: Packaging, Publish Order, & Status

### Crates Marked `publish = false` (15 of 29)

- **Internal tests, benchmarks, WASM cdylib wrappers, and IPC host daemons (12)**: `aot_test_runner`, `dummy_clap`, `dummy_vst3`, `e2e_tests`, `topology-export`, `tonband-wasm`, `tonalang_test_support`, `tona-studio-wasm`, `tonband-au-host`, `tonband-clap-host`, `tonband-daemon-common`, `tonband-plugin-host`.
- **Unpublished desktop/plugin crates with git dependencies and workspace patches (3)**:
  - `clack-host-node` (pinned git dependencies on `prokopyl/clack`)
  - `tonarack` (git dependencies on `clack` and `baseview` plus workspace patch `third_party/bevy_tasks`)
  - `tonarack-vut` (depends directly on `tonarack`)

### Topological Publish Order for Publishable Crates (14 of 29)

1. **Tier 1 (leaf crates — zero internal dependencies)**:
   - `tonband-macros`
   - `vut-derive` (`0.3.0`)
   - `vut-core` (`0.3.0`)
   - `tona-studio-protocol`
   - `tonarack-common`
2. **Tier 2**: `vut` (`0.3.0`, after `vut-core` and `vut-derive`), `tonband` _(after Tier 1)_
3. **Tier 3**: `vut-audio` (`0.3.0`, after `vut` and `tonband`), `tona-compiler`, `tona-video` _(after Tiers 1–2; uses `gpu-compute` and `wgsl-tmpl` `0.2.2`)_
4. **Tier 4**: `tonalang` _(after Tiers 1–3; `mp3`, `server`, `flm`, and `dev-tools` are opt-in so default `cargo add tonalang` pulls zero LGPL/GPL C codecs and zero HTTP/async server crates, and `cargo install tonalang` installs only user-facing binaries)_
5. **Tier 5**: `tona-studio-core` _(after `tona-studio-protocol` and `tonalang`)_
6. **Tier 6**: `tona-project-store` _(after `tona-studio-protocol` and `tona-studio-core`)_
7. **Tier 7**: `tona-studio-native` _(after `tonband`, `tonalang`, `tona-studio-core`, and `tona-project-store`)_

Run `python3 -B scripts/verify_release_packages.py` before publishing across tiers, then run `cargo publish -p <crate> --dry-run` followed by `cargo publish -p <crate>` in tier order. All 14 publishable crates specify dual `MIT OR Apache-2.0` licensing (`0.2.0` across `tonband*`/`tona-*`/`tonarack-common`; `0.3.0` across the VUT family `vut-core`/`vut-derive`/`vut`/`vut-audio`), truthful transitive `rust-version` floors, `documentation` (`docs.rs`), `keywords`, `categories`, `description`, `readme`, and explicit version specifiers on every non-dev internal dependency (enforced by `release_licenses_and_readmes_test` and `scripts/verify_release_packages.py`).

### Self-Contained Packaging & License Architecture

- **Self-contained `.crate` archives (no staging steps required)**: Every publishable `.crate` tarball bundles `LICENSE-MIT`, `LICENSE-APACHE`, `README.md`, and all crate-local production `include_str!` / `include_bytes!` / `include_template!` assets (`crates/tonband/docs/modules/*.md`, `crates/tonalang/SPEC.md`, `crates/tonalang/assets/fonts/{NotoSansMono-Regular.ttf,OFL.txt}`, `crates/tonalang/shaders/**`, and `crates/tonalang/prompts/**/*.tmpl.md`). `python3 -B scripts/verify_release_packages.py --fast` packages all 14 `.crate` tarballs and verifies sizes (`< 8 MiB`), `LICENSE-MIT` + `LICENSE-APACHE` + required asset entries, zero `git =` dependencies, and zero workstation path leaks; full `python3 -B scripts/verify_release_packages.py` additionally unpacks all 14 archives into a clean temporary directory, compiles and runs an external consumer crate (`EmbeddedModularGraph` + `render_script` + `format_script` + `AudioRuntime`), and checks the full feature, binary, and example matrix (`tonband` `--lib --examples`, `--no-default-features`, and `--features vst3`; `tonalang` default LGPL-free `--bins --examples` and `--features server,mp3 --bins --examples`; `vut-core` default and `--all-features`; `vut --lib`; `vut-audio --lib` default without FFmpeg and `vut-audio --lib --features video`; `tona-compiler --lib --bins`; `tona-video`; `tona-studio-core`; `tona-project-store`; and `tona-studio-native`).
- **Permissive VST3 hosting & default `vut` / `vut-audio` (`MIT OR Apache-2.0`)**: Both in-process hosting (`tonband --features vst3`) and out-of-process sandboxing (`tonband-plugin-host`) use upstream crates.io `vst3 = "0.3"` (`MIT OR Apache-2.0`) with zero `git =` or GPL dependencies. `vut-core`, `vut`, and default `vut-audio` build with zero `FFmpeg`/`libclang` dependencies; native video decoding is gated behind opt-in `vut-audio --features video`.
- **Unified kebab-case naming**: `crates/tonband` publishes as `tonband` (`use tonband::EmbeddedModularGraph;`), `crates/tonband-macros` publishes as `tonband-macros` emitting `::tonband::...` tokens, and all companion crates use consistent kebab-case (`tonalang`, `tona-compiler`, `tona-video`, `tona-project-store`, `tona-studio-protocol`, `tona-studio-core`, `tona-studio-native`, `tonarack-common`, `vut-core`, `vut`, `vut-audio`, `vut-derive`).
- **Strictly permissive workspace with lean default `tonalang` (`mp3` & `server` opt-in)**: Zero GPL/LGPL dependencies exist anywhere in `Cargo.lock` or `third_party/`. Default `cargo add tonalang` (`default = ["std", "all_modules", "native-codecs"]`) keeps WAV, FLAC, OGG, and PNG output minimal without pulling `rusty_mp3` or HTTP/async server crates; pure-Rust MP3 encoding (`rusty_mp3`, `Apache-2.0`) is gated behind opt-in `--features mp3` (`tonband/mp3`), and `tona-server` uses `axum`, `hyper`, and `tokio` behind opt-in `--features server`, while `tonalang_test_support` (`[dev-dependencies]`) enables `["server", "flm", "mp3"]` automatically during `cargo test -p tonalang`.
- **Zero external `crates.io` prerequisites**: `tmpl-core` (`0.10.9`), `md-tmpl` (`0.10.9`), `llm-tool` (`0.10.8`), `agy-bridge` (`0.16.9`), `wgsl-tmpl` (`0.2.2`), `gpu-compute-derive` (`0.2.2`), `gpu-compute` (`0.2.2`), `flm-audio` (`0.2.2`, backing opt-in `tonband/flm`), `flm-agent` (`0.2.2`), `flm-get` (`0.2.2`), and `flm-agy-bridge` (`0.2.2`, backing opt-in `tonalang/flm-agent`) are all published on `crates.io` with zero sibling-checkout `[patch.crates-io]` overrides, so unmodified `scripts/verify_release_packages.py` (Stages 1–4) and tiered `cargo publish` work standalone.

## 5. Publishing `tonband` to npm

The unscoped dual Node.js (`>= 20`) + Browser `AudioWorklet` package `tonband` in `examples/web_embedding/pkg` is generated by `scripts/finalize_tonband_wasm_pkg.mjs` (including DOM-free Node declarations `tonband_wasm.node.d.mts` and the compiled `tonband/worklet` submodule `worklet.mjs` / `worklet.d.mts` from `src/sdk/worklet.ts`), verified unoccupied (`404`) on `npmjs.org`, and has zero external registry prerequisites:

```bash
npm run build:wasm:embed
cd examples/web_embedding/pkg
npm pack --dry-run
npm publish --dry-run
# When ready to publish for real:
npm publish --registry https://registry.npmjs.org/
```

## 6. Version Bump Checklist

When bumping from `0.2.0` (and VUT `0.3.0`) to `<NEW_VERSION>`:

1. Update `version = "<NEW_VERSION>"` in all `crates/*/Cargo.toml` manifests and on internal dependency `version` entries.
2. Update `"version"` in root `package.json`. (`scripts/finalize_tonband_wasm_pkg.mjs` reads its version directly from `crates/tonband-wasm/Cargo.toml`.)
3. Update `version: <NEW_VERSION>+1` in `tona/pubspec.yaml`.
4. Run `npm run build:wasm` so `examples/web_embedding/pkg/package.json` and `tona/web/pkg/package.json` pick up `<NEW_VERSION>`.
5. Run `cargo metadata --format-version 1 >/dev/null` (and inside `crates/tonband-{au,clap,plugin}-host`) to refresh `Cargo.lock` files. If `wasm-bindgen` changes in `Cargo.lock`, update the pinned `wasm-bindgen-cli` version in lockstep across `.github/workflows/rust.yml` (`WASM_BINDGEN_CLI_VERSION`), `.github/workflows/release.yml` (`WASM_BINDGEN_CLI_VERSION`), `Justfile` (`install-deps`), `RELEASING.md` (Section 1), `docs/web_bundles.md`, and `crates/tonarack/README.md` (enforced by `scripts/test_release_workflow.py`).
6. Add the `<NEW_VERSION>` section to [`CHANGELOG.md`](./CHANGELOG.md), then run the Section 2 verification sequence.

## 7. Continuous Integration & Release Workflows (`.github/workflows/{rust,release}.yml`)

`.github/workflows/rust.yml` defines six timeout-bounded jobs (with `Swatinem/rust-cache@v2` and `taiki-e/install-action@v2` prebuilt `wasm-bindgen-cli`, requiring zero external sibling checkouts):

1. **`build` (`ubuntu-latest`, `120 min`)**: `cargo +"${TONA_NIGHTLY_TOOLCHAIN}" fmt --check` (workspace + all 3 excluded host daemon crates, pinned to `nightly-2026-11-25`), workspace + `wasm32` + excluded host daemon Clippy, pinned nightly `-Z build-std=panic_abort,std` Bevy `tonarack_bin` `wasm32` check, `lint_hygiene.py --self-test` + `lint_hygiene.py --no-ts`, `python3 -B scripts/verify_release_packages.py --fast` (14-crate `.crate` archive, MSRV floor, and path-leak verification), workspace and `tona-studio-native` tests, excluded host daemon tests, `no_std` Cortex-M4F (`thumbv7em-none-eabihf`) and Cortex-M33 (`thumbv8m.main-none-eabihf`) checks, module/anti-mock/preset/unused-doc/skill checks, Python `pytest` suite, and QEMU `arm`/`aarch64` AOT execution tests.
2. **`rustdoc` (`ubuntu-latest`, `60 min`)**: `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` across all 29 crates (all 26 workspace crates including `vut-audio --features video`, `tonalang --features default,flm`, and `tonalang --features server,mp3`, plus all 3 excluded host daemon crates `tonband-{au,clap,plugin}-host`) and `cargo test --doc` across all publishable library crates.
3. **`typescript-and-vitest` (`ubuntu-latest`, `60 min`)**: Builds `tonband` (`npm run build:wasm:embed` via `scripts/build_wasm.ts`), compiles TypeScript targets (`npm run build`), runs `lint_hygiene.py --ts-only`, `npm run lint` (including `tsconfig.sdk.json`) and `npx tsc --noEmit`, runs `npx vitest run`, checks `npm pack --dry-run` on `examples/web_embedding/pkg`, and uploads the built `tonband-sdk-pkg` artifact for `web-embedding-e2e`.
4. **`web-embedding-e2e` (`ubuntu-latest`, `30 min`, `needs: typescript-and-vitest`)**: Downloads `tonband-sdk-pkg`, compiles web examples (`npm run build:embed`), installs Playwright Chromium (`npx playwright install --with-deps chromium`), and runs `npx playwright test e2e/web_embedding_examples.spec.ts --workers=1` against the live browser `AudioWorklet` demos without recompiling WASM.
5. **`flutter-daw` (`ubuntu-latest`, `120 min`)**: Installs `ffmpeg` and WASM tools, builds WASM studio packages and native release/debug FFI cdylibs (`-p tonalang -p tona-studio-native --features tonalang/server,tonalang/mp3`), runs `flutter analyze --no-pub --no-fatal-infos --fatal-warnings` and `flutter test --concurrency=2` in `tona/`, and verifies `flutter build web --wasm --release --no-web-resources-cdn` + `sync_daw_worker_js.py` + `finalize_tonband_wasm_pkg.mjs`.
6. **`cross-os-check` (`macos-latest` and `windows-latest` matrix, `120 min`)**: Installs `stable` Rust standalone, runs `cargo check` across the core crates (including `tonband --features vst3`), checks and tests `tonband-plugin-host`, `tonband-clap-host`, and `tonband-au-host`, and on `windows-latest` builds and tests `tonalang`, `tona-studio-native`, `tonarack`, `npm run build:wasm:fast` (`scripts/build_wasm.ts --mode fast`), and `tona` (Flutter analyze, tests, and Windows desktop bundle).

`.github/workflows/release.yml` automates version-checked dry-run (`workflow_dispatch`) and `vX.Y.Z` tag releases across `verify-release-readiness` (`120 min`, verifying unified version parity across all 29 Cargo manifests, `package.json`, `examples/web_embedding/pkg/package.json`, `tona/pubspec.yaml`, and `CHANGELOG.md`, plus workspace + host-daemon pinned nightly `rustfmt`, `cargo check --workspace --locked`, `release_licenses_and_readmes_test`, full unpacked `verify_release_packages.py`, and stripped-WASM custom-section/path-leak checks), `build-web-bundles` (`120 min`, stripped WASM custom-section/path-leak audit + `SHA256SUMS.txt`), idempotent `publish-npm` (`--provenance`, skipping if `tonband@<version>` is already live), idempotent `publish-crates` (`120 min`, exact Tier 1–7 topological order skipping versions already in the `crates.io` sparse index), and tag-only `github-release` (decoupled from `publish-npm`).

**Note:** All Linux commands, release packaging gates, and Chromium Playwright E2E tests have been run locally and `.github/workflows/rust.yml` has been schema/graph-validated, but the newly added jobs (`rustdoc`, `typescript-and-vitest`, `web-embedding-e2e`, `flutter-daw`, and `cross-os-check`) have not yet executed on hosted GitHub Actions runners.

## 8. Manual Verification Checklist (Not Covered by Automated Tests)

Before cutting a public release, verify the following manually:

- **Plugins in external DAWs**: Loading `TonaRack.vst3` and `TonaRack.clap` in desktop DAWs (REAPER, Bitwig Studio, Ableton Live, Logic Pro), and hosting third-party commercial VST3, CLAP, and AudioUnit plugins inside Tona.
- **macOS CoreAudio & AudioUnit runtime**: `cross-os-check` verifies `tonband-au-host` and CoreAudio compilation on `macos-latest`, but loading and processing live `.component` AudioUnit plugins requires manual testing on macOS hardware.
- **Non-Chromium browsers**: Automated browser E2E runs use Playwright Chromium; test `AudioWorklet`, WebGPU/WebGL2, `SharedArrayBuffer`, and OPFS manually in Firefox and Safari/WebKit.
- **Physical mobile devices**: `tona` mobile layouts (`390x844`, `820x1180`) are verified in headless Flutter and Chromium viewport tests, not on physical iOS or Android hardware (touch latency, OS audio session interruptions, thermal behavior).
- **Human listening checks**: `tona-render --analyze`, `tona-render --listen`, and `scripts/analyze_audio.py` verify loudness, true-peak ceiling, phase correlation, stem audibility, clipping, and discontinuities, not subjective musical balance on speakers, headphones, laptops, and phones.
