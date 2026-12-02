# Tona Scripts Overview

Python utilities used for repository hygiene checks, audio QA, documentation sync, coverage checks, and profiling.

## Infrastructure & Development

- **`sync_ports.py`**: Synchronizes port definitions from Rust DSP module sources (`crates/tonband/src/modules/`) to `docs/modules/*.md`.
- **`serve_wasm.py`**: Local HTTP server for serving WebAssembly builds with `.wasm` and `.js` MIME types.
- **`publish_crates.py`**: Publishes all 14 publishable workspace crates to `crates.io` step by step in topological wave order with isolated `target/publish-staging` cleanup between crates, free-disk guards, sparse-index visibility polling, and automatic HTTP `429` retry handling (`just publish`).

## Hygiene, Audio QA & Verification

- **`lint_hygiene.py`**: Repository linter checking error-handling rules, lint suppressions, file length limits, orphan files, and codegen freshness.
- **`check_no_studio_mocks.py`**: Static gate verifying production Rust and Flutter studio code contains no demo stubs, fake telemetry, or hardcoded mock data.
- **`verify_skills.py`**: Validates `skills/*/SKILL.md` frontmatter, line counts, and Tona code blocks.
- **`analyze_audio.py`**: Measures LUFS loudness, true peak, clipping, DC offset, clicks, stereo balance, tonal balance, and device translation on rendered WAV files.
- **`digital_artifacts.py`**: Detects inter-sample overs, Nyquist-band aliasing, single-sample clicks, and denormal noise for `analyze_audio.py`.
- **`tonal_balance.py`**: Computes octave-band spectral balance relative to 1 kHz and flags muddy, dark, or narrow mixes.
- **`device_translation.py`**: Simulates laptop, phone, and earbud playback filters and reports mono compatibility and missing-fundamental balance.
- **`listen_critic.py`**: Runs staged multi-trial audio listening (`describe`, `inventory`, non-gating `genre`, `-18 LUFS` loudness-matched counterbalanced `ab`, and bar-aligned multi-window reference-vs-candidate `sxs`) over `.wav`/`.mp3` clips or `--window START_S:DURATION_S` excerpts via either a gateway CLI (`--generate-cli`, `$TONA_CRITIC_CLI`, or `generate` on `PATH`; optional `--compact-wav`, `--schema-mode {strict,prompt}` / `--no-response-schema`, `--max-output-tokens`, `--prod`, `--quota-bucket`) or standard HTTPS Gemini / OpenAI-compatible audio endpoints (`--backend {auto,cli,gemini,openai}`, `$GEMINI_API_KEY`, `$OPENAI_API_KEY`, `$OPENAI_BASE_URL`, `--api-base-url` in `listen_critic_http.py`), backed by `listen_critic_dsp.py`, `listen_critic_schema.py`, and `listen_critic_sxs.py` for non-empty staging verification, a two-sided identical + RMS-matched hard-clip `--control` gate (default on for `ab` and `sxs`; `--no-control` to disable), and audibility-gated DSP low-end hallucination filtering.
- **`listen_critic_sxs.py`**: Plans and runs `listen_critic.py sxs REF_CLIP CAND_CLIP` across bar-aligned windows (`--bpm`, `--beats-per-bar`, `--bars-per-window`, `--max-windows`, `--ref-offset`, `--cand-offset`, and optional `--compare-json` window and worst-bar hints from `tona-render` or `tona-measure`), pairing counterbalanced `-18.0 LUFS` trials and a single session `--control` gate with per-window LUFS, RMS delta, probe-band MAE, and 8th-note envelope correlation.

## Quality & Coverage

- **`check_modules.py`**: Verifies DSP module registration in `lib.rs`, unit test presence, and port documentation sync.
- **`check_preset_coverage.py`**: Checks that preset JSON files in `assets/presets/` are registered in the UI library and covered by integration tests.
- **`check_module_coverage.py`**: Checks module coverage in `verify_ui_ports.rs`.
- **`estimate_coverage.py`**: Compares source line counts against test line counts per module.

## Maintenance & Static Analysis

- **`find_unused_vars.py`**: Scans for `_`-prefixed variable bindings.
- **`find_unsafe.py`**: Lists `unsafe` blocks and checks for preceding `// Safety:` comments.
- **`find_unused_files.py`**: Scans for unreferenced source files.
- **`find_duplicate_lines.py`**: Detects repeated blocks of lines across files.
- **`find_multiline_comments.py`**: Finds block comments (`/* ... */`) in Rust files.

## Profiling & Performance

- **`profile_and_analyze.py`**: Runs profiling targets and summarizes captured output.
- **`analyze_samply.py`** / **`analyze_samply_v2.py`**: Summarizes CPU profile JSON output from `samply`.
- **`analyze_dhat.py`**: Summarizes heap allocation profiles from `DHAT`.
- **`analyze_tracy.py`**: Summarizes trace captures from the `Tracy` profiler.
