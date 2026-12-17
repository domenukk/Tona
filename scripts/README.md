# Tona Scripts Overview

Python utilities used for repository hygiene checks, audio QA, documentation sync, coverage checks, release packaging, and profiling. Every non-test script in this directory is listed here (`test_scripts_readme_index.py` enforces the index).

## Infrastructure & Development

- **`build_wasm.ts`**: Unified cross-platform TypeScript WebAssembly builder (`--mode release|fast|embed|embed-pack`) driving `npm run build:wasm`, `build:wasm:fast`, `build:wasm:embed`, and `build:wasm:embed:pack` across Windows `cmd.exe`, PowerShell, macOS, and Linux via `CARGO_ENCODED_RUSTFLAGS`, `CARGO_TARGET_DIR`, `wasm-bindgen`, `wasm-opt`, `wasm-strip`, and Node `zlib.gzipSync`.
- **`finalize_tonband_wasm_pkg.mjs`**: Post-processes `examples/web_embedding/pkg` (`wasm-pack` output) with dual ESM/Node exports, README, LICENSE, and provenance metadata for the `tonband` npm package.
- **`sync_ports.py`**: Synchronizes port definitions from Rust DSP module sources (`crates/tonband/src/modules/`) to `docs/modules/*.md`.
- **`build_wasm.ts`**: Cross-platform TypeScript builder powering all `npm run build:wasm*` scripts (`--mode release|fast|embed|embed-pack`) with `CARGO_ENCODED_RUSTFLAGS`, isolated Cargo invocations, zero-duplicate `wasm-opt` reuse for identical raw `tonband_wasm_bg.wasm` output, and deterministic `gzip -9` sidecars via Node `zlib`.
- **`sync_daw_worker_js.py`**: Syncs compiled worker JavaScript bundles from `tona/web/` into `tona/build/web/` and writes incremental `gzip -9` sidecars for Flutter Web, CanvasKit/Skwasm, `examples_catalog.json`, and worker assets.
- **`serve_wasm.py`**: Local HTTP server for serving WebAssembly builds with `.wasm` and `.js` MIME types.
- **`build_examples_catalog.py`**: Generates `tona/assets/examples_catalog.json` (every playable `.tona` example plus its transitively imported companion files) so Tondaw can browse and play the repository examples offline; supports `--check` (enforced by `lint_hygiene.py`).
- **`build_static_site.py`**: Assembles a server-less static site (`tondaw` or standalone `tonarack`) for GitHub Pages.
- **`build_android_apk.py`**: Portable Android APK builder for the TonaRack modular synthesizer.
- **`build_release_portable.py`**: Builds portable native release binaries with host and user paths scrubbed.
- **`verify_release_packages.py`**: Verifies self-contained crates.io packaging across all 14 publishable crates.
- **`publish_crates.py`**: Publishes all 14 publishable workspace crates to `crates.io` step by step in topological wave order with isolated `target/publish-staging` cleanup between crates, free-disk guards, sparse-index visibility polling, and automatic HTTP `429` retry handling (`just publish`).
- **`cgroup_run.py`** / **`cgroup_run.sh`**: Runs a command inside a memory-bounded sandbox (`systemd-run` cgroup `MemoryMax`, with fallbacks) to prevent system-wide OOM; used by the `Justfile` sandbox prefix.
- **`format_json.py`**: Canonically re-indents and key-sorts `assets/presets/*.json` (`just` formatting helper).

## Hygiene, Audio QA & Verification

- **`lint_hygiene.py`**: Repository linter checking error-handling rules, lint suppressions, file length limits, orphan files, and codegen freshness. Delegates to `lint_hygiene_rust_md.py` (Rust silent-drop / untyped-JSON, Markdown machine-path, and active-doc relative-link checks), `lint_hygiene_dart.py` (Flutter studio UI hygiene), `lint_hygiene_tona.py` (canonical `.tona` formatting and prebuilt binary permission gate), `lint_hygiene_orphans.py` (orphan `.rs` / `.dart` detector), `lint_hygiene_mod_rs.py` (canonical `<module>/mod.rs` multi-file Rust hierarchy check), and `lint_hygiene_codegen.py` (codegen freshness).
- **`check_no_studio_mocks.py`**: Static gate verifying production Rust and Flutter studio code contains no demo stubs, fake telemetry, or hardcoded mock data.
- **`verify_skills.py`**: Validates `skills/*/SKILL.md` frontmatter (including `Use when` / `Don't use` triggers), line counts, local links/references, `skills/README.md` index completeness, and Tona code blocks (pass `--skip-cargo` for static checks only).
- **`analyze_audio.py`**: Measures LUFS loudness, true peak, clipping, DC offset, clicks, stereo balance, tonal balance, and device translation on rendered WAV files (shared DSP helpers live in `audio_signal.py`).
- **`digital_artifacts.py`**: Detects inter-sample overs, Nyquist-band aliasing, single-sample clicks, and denormal noise for `analyze_audio.py`.
- **`tonal_balance.py`**: Computes octave-band spectral balance relative to 1 kHz and flags muddy, dark, or narrow mixes.
- **`device_translation.py`**: Simulates laptop, phone, and earbud playback filters and reports mono compatibility and missing-fundamental balance.
- **`listen_critic.py`**: Runs staged multi-trial audio listening (`describe`, `inventory`, non-gating `genre`, `-18 LUFS` loudness-matched counterbalanced `ab`, and bar-aligned multi-window reference-vs-candidate `sxs`) over `.wav`/`.mp3` clips or `--window START_S:DURATION_S` excerpts via standard HTTPS Gemini / OpenAI-compatible audio endpoints (`--backend {auto,gemini,openai,cli}`, `$GEMINI_API_KEY`, `$OPENAI_API_KEY`, `$OPENAI_BASE_URL`, `$TONA_CRITIC_MODEL`, `--api-base-url` in `listen_critic_http.py`) or an optional user-supplied local CLI (`--cli` / `$TONA_CRITIC_CLI`, `--cli-arg`; optional `--compact-wav`, `--schema-mode {strict,prompt}` / `--no-response-schema`, `--max-output-tokens`), backed by `listen_critic_dsp.py`, `listen_critic_schema.py`, and `listen_critic_sxs.py` for non-empty staging verification, a two-sided identical + RMS-matched hard-clip `--control` gate (default on for `ab` and `sxs`; `--no-control` to disable), and audibility-gated DSP low-end hallucination filtering.
- **`listen_critic_sxs.py`**: Plans and runs `listen_critic.py sxs REF_CLIP CAND_CLIP` across bar-aligned windows (`--bpm`, `--beats-per-bar`, `--bars-per-window`, `--max-windows`, `--ref-offset`, `--cand-offset`, and optional `--compare-json` window and worst-bar hints from `tona-render` or `tona-measure`), pairing counterbalanced `-18.0 LUFS` trials and a single session `--control` gate with per-window LUFS, RMS delta, probe-band MAE, and 8th-note envelope correlation.

## Quality & Coverage

- **`check_modules.py`**: Verifies DSP module registration in `lib.rs`, unit test presence, and port documentation sync.
- **`check_duplicate_modules.py`**: Module registry deduplication, module-doc parity, and conflict-marker release gate.
- **`check_unused_docs.py`**: Flags `docs/modules/*.md` pages with no matching `tonband` / `tonarack` module source.
- **`check_preset_coverage.py`**: Checks that preset JSON files in `assets/presets/` are registered in the UI library and covered by integration tests.
- **`check_module_coverage.py`**: Checks module coverage in `verify_ui_ports.rs`.
- **`estimate_coverage.py`**: Compares source line counts against test line counts per module.

## Maintenance & Static Analysis

- **`find_unused_vars.py`**: Scans for `_`-prefixed variable bindings.
- **`find_unsafe.py`**: Lists `unsafe` blocks and checks for preceding `// Safety:` comments.
- **`find_duplicate_lines.py`**: Detects repeated blocks of lines across files.
- **`find_multiline_comments.py`**: Finds block comments (`/* ... */`) in Rust files.

## Profiling & Performance

- **`profile_and_analyze.py`**: Runs profiling targets and summarizes captured output.
- **`profile_all_presets.py`** / **`profile_all_presets.sh`**: Profiles all TonaRack audio simulator presets with bounded build jobs and optional perf capture.
- **`analyze_samply.py`** / **`analyze_samply_v2.py`**: Summarizes CPU profile JSON output from `samply`.
- **`analyze_dhat.py`**: Summarizes heap allocation profiles from `DHAT`.
- **`analyze_tracy.py`**: Summarizes trace captures from the `Tracy` profiler.
