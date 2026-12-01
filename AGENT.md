# Developer & Coding Agent Guidelines (`AGENTS.md`)

> **Living Design Documents (`crates/tonalang/SPEC.md`, `docs/design/*.md`, `TODO.md` & `LOOP.md`):**
> **Before starting any work, read [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md), [`docs/design/sota_ableton_collab_daw_master_design.md`](./docs/design/sota_ableton_collab_daw_master_design.md), [`TODO.md`](./TODO.md), [`TODO_TONALANG.md`](./TODO_TONALANG.md), and [`LOOP.md`](./LOOP.md) and keep them in mind throughout the task.**
>
> - **[`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md)**, **[`docs/design/sota_ableton_collab_daw_master_design.md`](./docs/design/sota_ableton_collab_daw_master_design.md)** (plus [`docs/design/*.md`](./docs/design)), and **[`docs/modules/*.md`](./docs/modules)** are the **Single Sources of Truth** for Tona grammar, DSP mathematics, real-time audio graph execution, GPU video shaders, multi-user collaboration, Flutter/Web studio UI, and engineering standards.
> - **`AGENTS.md`** (this file) is the **enforceable operational summary** of the engineering standards. If a rule here appears to conflict with [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md) or `docs/design/*.md`, the design spec wins — fix `AGENTS.md` in the same change.
> - **[`TODO.md`](./TODO.md)** and **[`TODO_TONALANG.md`](./TODO_TONALANG.md)** are the **work queues** — what remains to close the gap between the code and the design specs, with explicit verification criteria per track.
> - **Always update the relevant design documents, module references (`docs/modules/<stem>.md`), [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md), and `TODO.md` with new findings, behavioral changes, resolved bugs, or scope adjustments as part of your work.** Design docs are living specifications; never let implementation and documentation drift apart.

---

## 0. Golden Rules

1. **No `#[allow(...)]` at any scope, and NO `lint_hygiene` allowlists/baselines.**
   Fix the code. `KNOWN_BASELINE_LOCATIONS` and `KNOWN_LONG_FILES` allowlists in [`scripts/lint_hygiene.py`](./scripts/lint_hygiene.py) are strictly banned — fix every hygiene violation directly in the source code rather than grandfathering files or lines. If a Clippy lint is a genuine, locally unavoidable false positive (e.g. a numeric cast whose bounds were checked on the line above), use item-scoped `#[expect(clippy::..., reason = "...")]` preceded by `// NOLINT: <reason>` on the line above so the compiler fails the build the moment the suppression stops being needed, and justify it in the change description. Crate- or module-scope `#![allow(...)]` / `#![expect(...)]` is banned. **Never `#[allow]` or `#[expect]` `missing_docs`, `unsafe_code`, `clippy::too_many_lines`, `clippy::too_many_arguments`, `clippy::type_complexity`, or `clippy::cognitive_complexity` anywhere** — write the doc comments, refactor large functions into cohesive helpers, introduce type aliases (`MotorizedEncoderQueryData<'w>`, etc.), or group parameters into domain structs. Every `unsafe` block or `unsafe impl` in SIMD, FFI, JIT, or plugin IPC code must carry an uppercase `// SAFETY: <invariant>` comment (`undocumented_unsafe_blocks = "deny"`).
2. **No hardcoded or inline values, magic numbers, fake telemetry, hardcoded model names, or machine-specific paths.**
   Every tunable, DSP parameter identifier (`pub const PARAM_*`), protocol identifier, HTTP header, JSON field key, delimiter, env-var name, file/directory name, timeout, or numeric threshold must be a named `const` in the module that owns that domain, centralized in [`tona/lib/src/core/constants/app_constants.dart`](./tona/lib/src/core/constants/app_constants.dart), or single-sourced in `md-tmpl` (`prompts/*.tmpl.md`). Zero magic numbers, zero inline string literals, zero hardcoded LLM model names/codenames, and zero hardcoded machine hostnames or developer home paths across Rust, Dart, TypeScript, WGSL, Python, or Shell. **Strictly forbidden: fake/synthetic oscillator mockups in place of real DSP/PCM nodes, fabricated benchmark/audio telemetry, heuristic fallback estimates, or canned AI responses.** If a metric is not measured by the active backend, represent it as `Option::None` / `null` and fail loudly on missing or malformed configuration.
3. **No `unwrap`, `expect`, `panic!`, `todo!`, or `unimplemented!` in library crates or real-time audio paths, and zero swallowed errors or ignored return values.**
   Library crates (`tonband`, `tonalang`, `tona-video`, `vut`, `tonarack-vut`, `tonarack-common`, `tonband-daemon-common`) return `Result<T, CrateError>` and must **never panic on the real-time audio thread**. Never ignore return values (`let _ = ...`, `.map(|_| ())`, `drop(...)` — including in tests, where `assert!(...)` must be used) or silently swallow errors (`.ok()`, `.is_ok()`, `.is_err()`, `.unwrap_or_default()`, `.unwrap_or(())`, `.unwrap_or(0)`, `.unwrap_or(false)`, `.unwrap_or(T::MAX)`, `Err(_) => ...`, `if let Ok(...)` without handling `Err`, `|_|`, empty `catch` blocks, or `.catch(() => null)`). Always propagate (`?`) or explicitly bind and log the concrete error (`tracing::warn!(error = %err, ...)` / `tracing::debug!(error = %err, ...)`).
4. **Strict file length (`< 1,200` lines) and focused, modular functions.**
   Every source, test, shader, script, template, and documentation file (`.rs`, `.dart`, `.ts`, `.tsx`, `.wgsl`, `.py`, `.tona`, `.tmpl.md`, `.md`) must stay strictly below **1,200 lines** (`MAX_FILE_LINES = 1199` in [`scripts/lint_hygiene.py`](./scripts/lint_hygiene.py), target `< 800` lines) with zero grandfathered exceptions. Keep functions focused and modular (target `<= 100` lines; while `clippy::too_many_lines` is workspace-allowed in [`Cargo.toml`](./Cargo.toml) for cohesive proc-macro and ECS setup units, never `#[allow]` or `#[expect]` `too_many_lines`, `too_many_arguments`, `type_complexity`, or `cognitive_complexity` at item or module scope, enforced by `lint_hygiene.py`). Split large modules and functions into cohesive, single-responsibility sub-modules (`foo/mod.rs`, `foo/bar.rs`, `foo/tests.rs`) and helpers before they approach the limit.
5. **Strong typing across the entire stack (Rust, Dart/Flutter, TypeScript, WGSL, Prompts).**
   - **Enums over booleans:** Use descriptive two-variant domain enums over bare `bool` function parameters (`is_reversed: bool`, `read_only: bool`) and internal boolean state flags/clusters, while persisted wire/config/preset `Serialize`/`Deserialize` DTO structs (`StudioPreferences`, `TrackState`, `TransportState`, `SamplerState`) may carry independent boolean JSON fields for wire compatibility (`struct_excessive_bools = "allow"` in [`Cargo.toml`](./Cargo.toml)).
   - **Enums over strings:** Closed categorical domains (DSP module types, filter topologies, warp algorithms, waveform symbols, `RenderSubsystemMask`, `NodeSubsystemRole`, `VideoPreset`, `StdlibGroup`, `AgentRole`, `ToolCategory`, studio workbench tabs) must be strongly-typed enums (`#[repr(u8)]` / `FromStr` / `serde`), never raw `String` or `&str` comparisons in internal logic.
   - **Newtypes, stack-interned identifiers & explicit physical units:** Use `CompactIdent` (24-byte stack-interned identifier), typed graph identifiers (`NodeId`, `DenseNodeId`), and encode physical units in field and function names (`_hz`, `_db`, `_lufs`, `_ms`, `_secs`, `_beats`, `_bars`, `_frames`, `_samples`).
   - **Ban `serde_json::json!({...})` and untyped `serde_json::Value` maps in library, server, and FFI handler code:** Define dedicated `#[derive(Serialize, Deserialize)]` request/response/event DTO structs and enums instead of ad-hoc `serde_json::json!({...})` or `HashMap<String, Value>` in `crates/*/src/`.
   - **Typed tool schemas (`llm-tool` ONLY):** Define all AI Co-Producer and MCP tools via `#[llm_tool]` / `llm_tool::RustTool` (`ToolSpec::from_rust_tool` / `ToolSpec::from_schema::<Args>`), never `serde_json::to_value(schemars::schema_for!(...))` or hand-written JSON schema objects.
   - **Strong types in Dart / Flutter (`tona/`) & TypeScript (`src/`):** In Dart, always use enhanced enums with `const` properties, `sealed class` hierarchies with exhaustive `switch` expressions, bespoke GPU SVG vector icons (`TonaIcon` / `TonaSvgIcon` — zero `Icons.*` Material font usage), and centralized constants with zero stringly-typed logic. In TypeScript, ban `any` / `as any` and `!` non-null assertions.
   - **`#[must_use]` everywhere:** Annotate all pure functions, constructors, getters, builders, and DSP math helpers with `#[must_use]`.
6. **Single Source of Truth (SSOT) in Rust & Canonical Bespoke Tooling Stack.**
   - **Rust SSOT:** All heavy lifting — Tona lexing/parsing/evaluation, `TonaWorkspaceLens` byte-exact AST span projection, surgical code patching (never lossy regex serializers), DSP graph scheduling, ITU-R BS.1770-4 LUFS & 4x oversampled true-peak metering, section morph planning (`morph.rs`), multi-user Span-OT + WAL collaboration (`collab/`), and AI Co-Producer tool execution — lives in shared Rust crates (`crates/tonband`, `crates/tonalang`, `crates/tona-video`) so all frontends (Flutter FFI/Web, React/TypeScript web studio, WebAssembly `tonband_wasm`, Bevy `tonarack`, CLI `tona-render` / `tona-server`) stay thin reactive shells sharing one implementation.
   - **Templating (`md-tmpl` ONLY):** All agent prompts, personas, tool descriptions, and shared agent enums/constants live in [`prompts/`](./prompts) as `.tmpl.md` files compiled via `md_tmpl::include_template!`. **Zero prompt prose inside `.rs` files.** Always use proper multiline strings (never single-line `\n`-escaped strings), keep prompts ultra-concise (caveman style: `Verb + target + key args`), and apply `md-tmpl` prompt-injection defenses (`untrusted str`, `sanitize_tokens`, `quarantine`, `fence`, `xml`) to all untrusted code/peer inputs.
   - **Agent runtime bridge:** Use `agy-bridge` for local agent lifecycle and streaming tool execution.
   - **GPU compute (`gpu-compute` + `wgsl-tmpl` ONLY):** Write parameterized WGSL compute shaders in [`crates/tona-video/shaders/`](./crates/tona-video/shaders) (`#[wgsl_template]`, `{{DTYPE}}`); never use Python/PyTorch or CPU fallbacks where GPU/Rust crates belong.
   - **Randomness & fuzzing (`fast_rands` & `libafl` ONLY):** Use `fast_rands` for all non-cryptographic RNGs (dither, percussion noise, jitter, ID generation) — never `fastrand` or ad-hoc LCGs. Always use **LibAFL** (`libafl` / `libafl_bolts`) with **Autarkie** (`https://github.com/R9295/autarkie` compile-time exhaustive Rust grammar fuzzing) and/or **LibAFL Nautilus** (`NautilusContext`, `NautilusInput`, `NautilusRandomMutator`, `NautilusRecursionMutator`, `NautilusSpliceMutator`) for all compiler/DSP fuzzing harnesses, never ad-hoc PRNG loops.
   - **Off-the-shelf codecs & containers:** Never hand-roll audio/video/image codecs, container demuxers, archives, FFT/DSP primitives, or cryptography; always use battle-tested `no_std`/WASM-compatible Rust crates (`flacenc`, `hound`, `symphonia`, `mp4`, `y4m`, `png`, `gif`, `image`, `microfft`, `rustfft`, `rtrb`, `hashbrown`, `sha2`, `sha1`).
7. **No `include!` of source files.**
   `include!` is permitted **only** for `OUT_DIR` artifacts generated by a crate's `build.rs` (such as embedded stdlib `.tona` units). Never use `include!("part_b.rs")` to split hand-written source across files; use `mod`, `pub(crate)`, and `use`.
8. **Zero-allocation real-time audio hot path & zero-overhead formatting.**
   - Every `GraphNode::process`, synth voice loop, SPSC ringbuffer (`rtrb`), and external signal sink (`VideoOutNode`, `OscOutNode`, `DmxOutNode`, `ShmSinkNode`) must execute with **0 heap allocations, 0 deallocations, 0 `Arc::clone` atomic refcount updates, 0 `HashMap` lookups, and 0 mutex locks** on the audio thread (verified by `hot_path_alloc_test.rs` under `TrackingAllocator` and `PoolExpansionGuard::disable()`).
   - Size and preallocate all dynamic delay lines, filter states, and scratch buffers inside `activate_impl(&mut self, sample_rate: f32, max_frames: usize)`.
   - Use power-of-two bitmask addressing (`& mask`) instead of `%` / `rem_euclid` in circular buffers, and use `f.write_str(CONST)` instead of `write!(f, "{CONST}")` in `fmt::Display`.
9. **No stubs, mocks, or unwired code; reachability, brutal honesty & Mandatory Red-Before-Green (`Gate R`).**
   - Every public type, enum variant, DSP module, parameter, stdlib `.tona` unit, prompt template, and function must be wired into and reachable from a shipped entry point (`tona-render`, `tona-server`, `tonarack`, `tonband_wasm`, `tona/`, or `src/`). Delete dead code immediately.
   - **"Pre-existing" is never an acceptable excuse.** Fix broken tests, clippy warnings, documentation mismatches, or hygiene issues whenever encountered. Never mark any test `#[ignore]`, `.skip`, or `xfail`.
   - **A test that cannot fail is not a test (mandatory red check / `Gate R`):** Every bug fix or behavioral invariant must be verified by an automated test observed failing before the fix (or when the fix is reverted) and passing with the fix in place.
   - **Evidence, not adjectives:** Completion notes must cite the exact command run, the executed test count, measured metrics (LUFS, dBTP, FPS, ns/block), and `file:line`. Never pad reports with superlatives or mark a track `[x]` without running its verification command.
10. **Host load, RAM budget (`< 1 GB` peak RSS), process cleanup, and VCS safety.**
    - Check `uptime` (`/proc/loadavg`) and `free -g` before launching heavy builds, renders, or tests.
    - Keep build jobs bounded (`-j <= 4`) and run tests multi-core with bounded threads (`--test-threads=2` or `4`, never unbounded `nproc=64`, and avoid single-threaded `--test-threads=1` except where global allocator tracking strictly requires it so concurrency and thread safety are exercised). Reserve `flock` for heavy workspace-wide builds when needed; `scripts/cgroup_run.sh` and Cargo wrappers enforce `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, and memory caps.
    - Default unit and integration tests must stay comfortably under **1 GB peak RSS**.
    - Every spawned child process (`tonband-plugin-host`, `tonband-clap-host`, `tonband-au-host`, `tona-server`, headless browser), thread pool, or shared-memory segment must be cleaned up deterministically on `Drop`.
    - **NEVER push to remote repositories (`git push`, `hg push`) or commit without explicit user instruction.** Never modify commit descriptions or Change-Ids when amending.
    - **NEVER destroy work you did not create:** `git reset`, `git checkout -- <path>`, `git restore`, `git clean`, `git stash drop`, `git merge --abort`, and `git rebase --abort` are strictly forbidden unless the user explicitly names the command in the current turn. Assume concurrent changes by the user or other agents are intentional — inspect `git status` and `git log --oneline -20` and adapt cleanly.
    - Place one-off helper/verification scripts in `/tmp` (written in TypeScript `.ts` or Python `.py`, never `.js` or complex `.sh`; keep shell scripts at 0 complexity and `shellcheck`-clean) and delete them before finishing.

---

## 1. Crate Layering, Workspace Architecture & Dependency DAG

Dependencies flow strictly downward from UI and CLI shells into the shared Rust engine crates. Cycles and upward imports are forbidden:

```text
  tona (Dart/Flutter)      src/ (React/TS Web Studio)      crates/tonarack (Bevy DAW)
             \                                           |                            /        \
              +--------------------+---------------------+                           /          \
                                   |                                                /            \
                            crates/tonalang  <----------------------------------+        crates/vut &
                     (DSL, AST Lens, Collab, FFI, Agent)                                   crates/tonarack-vut
                               /              \                                                  |
                  crates/tona-video            +-------------------+-----------------------------+
               (gpu-compute / wgsl-tmpl)                           |
                               \                                   v
                                +-----------------------> crates/tonband
                                                   (no_std Real-Time SIMD DSP Core)
                                                                   |
                                                      crates/tonband-macros
```

| Crate / Package                                                                                                                                                               | Responsibility                                                                                                                                                                                                                                                                                                                                                                |
| :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`crates/tonband`](./crates/tonband)                                                                                                                                          | Real-time zero-allocation DSP core (`no_std` + `std`/SIMD), 140+ synth/filter/FX/metering modules, `AudioThreadPool`, SPSC ringbuffers, ITU-R BS.1770-4 LUFS & 4x oversampled true-peak finalizer, dead-branch `RenderSubsystemMask` pruning, Cranelift JIT chains, and lock-free external signal sinks (`VideoOut`, `OscOut`, `DmxOut`, `ShmOut`, `NetDsp`)                  |
| [`crates/tonband-macros`](./crates/tonband-macros)                                                                                                                            | Proc-macro crate providing `#[audio_node]`, port metadata generation, and SIMD dispatch helpers                                                                                                                                                                                                                                                                               |
| [`crates/tona-video`](./crates/tona-video)                                                                                                                                    | GPU-accelerated audio-reactive video rendering engine (`gpu-compute` + `wgsl-tmpl` compute shaders) and pure-Rust `.mp4` / `.y4m` / `.gif` / `.png` exporters                                                                                                                                                                                                                 |
| [`crates/tonalang`](./crates/tonalang)                                                                                                                                        | Tona compiler, lexer, parser, incremental evaluator, embedded `stdlib/**/*.tona` catalog, `TonaWorkspaceLens` surgical AST span patcher, tempo-aware section morph planner (`morph.rs`), C-ABI FFI (`ffi.rs`), `#<hash>` WebSocket + Span-OT/WAL collab server (`tona-server`), offline renderer (`tona-render`), and `agy-bridge` + `#[llm_tool]` + `md-tmpl` AI Co-Producer |
| [`crates/tonband-wasm`](./crates/tonband-wasm)                                                                                                                                | WebAssembly AudioWorklet bindings for browser real-time synthesis                                                                                                                                                                                                                                                                                                             |
| [`crates/tona-compiler`](./crates/tona-compiler) & [`crates/aot_test_runner`](./crates/aot_test_runner)                                                                       | Ahead-of-time C/Rust graph compiler and verification runner                                                                                                                                                                                                                                                                                                                   |
| [`crates/vut`](./crates/vut), [`crates/vut-derive`](./crates/vut-derive) & [`crates/tonarack-vut`](./crates/tonarack-vut)                                                     | Bevy hardware UI toolkit (motorized encoders, faders, portals, text inputs, reactive signals)                                                                                                                                                                                                                                                                                 |
| [`crates/tonarack-common`](./crates/tonarack-common) & [`crates/tonband-daemon-common`](./crates/tonband-daemon-common)                                                       | Shared data structures and out-of-process plugin IPC shared-memory protocol                                                                                                                                                                                                                                                                                                   |
| [`crates/tonarack`](./crates/tonarack)                                                                                                                                        | Native Bevy modular DAW application, clip launcher, arrangement view, universal sequencer, and plugin manager                                                                                                                                                                                                                                                                 |
| [`crates/tonband-plugin-host`](./crates/tonband-plugin-host), [`crates/tonband-clap-host`](./crates/tonband-clap-host) & [`crates/tonband-au-host`](./crates/tonband-au-host) | Sandboxed out-of-process VST3, CLAP, and AudioUnit IPC host daemons                                                                                                                                                                                                                                                                                                           |
| [`crates/e2e_tests`](./crates/e2e_tests) & [`crates/tonalang-test-support`](./crates/tonalang-test-support)                                                                   | End-to-end DSP, preset, and compiler test harnesses                                                                                                                                                                                                                                                                                                                           |
| [`tona/`](./tona)                                                                                                                                                             | Cross-platform Flutter Live Touch Studio (Desktop, Tablet, Mobile, Web) bound to Rust FFI & WebSocket collab                                                                                                                                                                                                                                                                  |
| [`src/`](./src)                                                                                                                                                               | Unified TypeScript/React Web Studio frontend and WebAssembly bridge                                                                                                                                                                                                                                                                                                           |

---

## 2. Real-Time DSP, Tona DSL & Studio Mastering Rigor

1. **Mathematical & Acoustic Invariants:**
   - **1 V/Oct Exponential Cutoff Modulation:** For cutoff $C > 0$ and modulation $m \in [-2.0, 2.0]$, $f(m) = \text{clamp}(C \cdot 2^m, 20.0, 20000.0)$ ($C^\infty$ smooth, strictly positive, zero step discontinuities).
   - **Constant-Power Panning Law:** For pan $p \in [-1.0, 1.0]$, $\theta = (p + 1.0)\frac{\pi}{4}$, $L(p) = \cos(\theta)$, $R(p) = \sin(\theta)$ such that $L(p)^2 + R(p)^2 \equiv 1.0$.
   - **Equal-Power 2 ms Wire & Choke Crossfading:** Live topology rewires (`WireCrossfadeRamp`), voice chokes, and exclusive section morphs must crossfade with $w_{\text{old}}^2 + w_{\text{new}}^2 = 1.0$ over $\ge 2\text{ ms}$ to guarantee zero clicks/pops.
   - **Sample-Rate Invariance:** Never hardcode `44100.0` Hz or fixed sample counts in filters, oscillators, or FDN reverb delay lines; always scale from `context.sample_rate`.
2. **Specification & Module Documentation Synchronization:**
   - [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md) is the single normative Tona specification (enforced by `grammar_spec_conformance_test::test_spec_code_snippets_parse_cleanly`).
   - Every `#[audio_node]` module must have a matching [`docs/modules/<stem>.md`](./docs/modules) whose `## Inputs` and `## Outputs` tables mirror the node's declared ports (enforced by [`scripts/check_modules.py`](./scripts/check_modules.py) and `documentation_integrity_test`).
   - Standard library presets in [`crates/tonalang/stdlib/`](./crates/tonalang/stdlib) are discovered automatically at build time from `///` doc comments and `alias` directives — never maintain hand-written preset lists.
3. **Studio-Grade Audio Mastering Gates & Agentic Listening (`tona-render --analyze`, `tona-render --listen`, `scripts/analyze_audio.py`, & `scripts/listen_critic.py`):**
   - Every example composition in [`examples/*.tona`](./examples) and [`crates/tonalang/stdlib/`](./crates/tonalang/stdlib) must pass technical hygiene in `tona-render --analyze` and `python3 scripts/analyze_audio.py --device-check`:
     - True Peak $\le -1.0\text{ dBTP}$ (`< 0.00 dBFS` hard ceiling)
     - Integrated Loudness within $-9.0$ to $-20.0\text{ LUFS}$
     - Crest Factor $> 3.0\text{ dB}$
     - Stereo Phase Correlation $\rho \in (0.15, 0.94)$, Stereo Width $\ge 0.20$, Spectral Mud Delta $\le 8.5\text{ dB}$
     - Zero `NaN`/`Inf` samples, zero DC offset ($\le 0.01$), and zero buffer discontinuities
   - Small-speaker (Laptop/Phone) crest (measured on the loudest 8 s window), device translation verdicts, and octave-band tonal balance notes in `scripts/analyze_audio.py --device-check` are **advisories** (`report.advisories`), not hard defects. Judge them musically using `tona-render --listen <DIR>` (per-section arc, mute-one part audibility, harmonic clashes, and `arrangement.png` / `spectrum.png`) and `scripts/listen_critic.py` — **never** carve stacked `2.5–3.3 kHz` enclosure notches (`W013`), chain serial brickwall limiters (`W012`), push bus/master `StereoImager` width `> 1.65` (`W014`), or feed a custom bus compressor+limiter stack into an active `MasterBus` (`W015`) to game non-target small-speaker advisories. Keep `AudioAnalyzer::lint_processing_budget` at `0` warnings and `AudioAnalyzer::measure_limiter_load_db` `< 3.0 dB` (use `master = MasterBus(preset: #transparent)` when clean, uncolored glue + ceiling is desired).
   - When fixing a mix or mastering issue, verify per-part audibility with `tona-render --listen` or `--solo` so dynamics/parameter changes never accidentally mute or bury an instrument. Gain-stage from a `--solo` loudness table (kick -13..-15, bass -15..-17, chord bed -14..-17, pad -18..-21, hats -22..-26 LUFS as starting points) rather than from the mute-one deltas alone.
   - Before scoring a new arrangement or comparing mixes, run `python3 scripts/listen_critic.py inventory CLIP.wav` or `python3 scripts/listen_critic.py ab BEFORE.wav AFTER.wav` (two-sided `--control` validation and `-18.0 LUFS` loudness matching are enabled by default; `--no-control` is explicit opt-out only). Act on recurring perceptual findings while cross-checking low-end (`< 150 Hz`) claims against objective DSP band meters.

---

## 3. Naming, Constants, Single Source of Truth & Path Hygiene

| Construct                                    | Case                       | Examples                                                   |
| :------------------------------------------- | :------------------------- | :--------------------------------------------------------- |
| Types, traits, enum variants (Rust/Dart/TS)  | `UpperCamelCase`           | `AudioRuntime`, `TonaWorkspaceLens`, `RenderSubsystemMask` |
| Functions, methods, modules, files (Rust)    | `snake_case`               | `seek_to_beat_warm`, `wire_crossfade`                      |
| Methods, variables (Dart/TS)                 | `lowerCamelCase`           | `stepAudioAndCaptureTelemetry`, `applySurgicalEdit`        |
| Constants & statics (Rust/TS)                | `SCREAMING_SNAKE_CASE`     | `PARAM_CUTOFF`, `MAX_VISUAL_STEMS`, `LUFS_METER_FLOOR`     |
| `md-tmpl` shared enums (`prompts/*.tmpl.md`) | As declared in frontmatter | `AgentRole`, `ToolCategory`                                |

### 3.1 No Committed Absolute or Machine-Specific Paths

- Never commit local user directory paths (`/Users/...`, `/home/...`, `/usr/local/...`, `/var/folders/...`, `/private/tmp/...`, `$HOME`), `file:///...` links to local checkouts, or personal/corporate workstation hostnames in source files, tests, scripts, configs, `README.md`, `docs/`, `TODO.md`, or `AGENTS.md`.
- Use repo-relative Markdown links (`[SPEC.md](./crates/tonalang/SPEC.md)`), `env!("CARGO_MANIFEST_DIR")` or `tempfile::tempdir()` in tests, and generic RFC 2606 hostnames (`node-alpha.example.com`) in network/collab unit tests.
- Write all `README.md` files in simple, non-technical, non-AI-sounding, straight-to-the-point language with zero marketing buzzwords or grandiose slogans.

---

## 4. Lint Policy & How to Fix Without `allow`

Workspace lints in [`Cargo.toml`](./Cargo.toml) set `clippy::all = "deny"`, `clippy::pedantic = "deny"`, `clippy::nursery = "deny"`, `rust::dead_code = "deny"`, `rust::unused_must_use = "deny"`, and `clippy::undocumented_unsafe_blocks = "deny"`.

- **Zero `#[allow(...)]` at any scope** (enforced by [`scripts/lint_hygiene.py`](./scripts/lint_hygiene.py)).
- **Zero `// eslint-disable` or `@ts-ignore` / `@ts-expect-error` / `@ts-nocheck` / `as any` / `!` non-null assertions** in TypeScript (`src/`).
- **Zero `// ignore:` or `dynamic` type escapes** in Dart (`tona/`).
- **Escape hatch:** When a local suppression is genuinely unavoidable, place `// NOLINT: <specific reason>` on the line immediately above the construct (and item-scoped `#[expect(clippy::<lint>, reason = "<specific reason>")]` in Rust). Stale or reason-less `// NOLINT` comments fail `lint_hygiene.py`.
- **Never suppress structural complexity:** `too_many_lines`, `too_many_arguments`, `type_complexity`, and `cognitive_complexity` cannot be suppressed under any circumstance.

| Lint                     | The Fix — Never `#[allow]`                                                                                                                                                                                                                                                                                                 |
| :----------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `indexing_slicing`       | `.get(i).ok_or(Error::...)?`, `chunks_exact`, iterators, or power-of-two `& MASK`                                                                                                                                                                                                                                          |
| `too_many_arguments`     | **Never suppress.** Group related parameters into domain structs (`ChordParams`, `MorphPlan`, `RenderConfig`)                                                                                                                                                                                                              |
| `too_many_lines`         | **Never suppress at item/module scope.** Keep functions focused and modular (target `<= 100` lines, `< 1,200` lines per file; workspace-allowed in `Cargo.toml` for cohesive proc-macro/ECS setup units, enforced against `#[allow]`/`#[expect]` by `lint_hygiene.py`)                                                     |
| `type_complexity`        | **Never suppress.** Introduce explicit type aliases (`MotorizedEncoderQueryData<'w>`, `FaderMomentumQueryData<'w>`)                                                                                                                                                                                                        |
| `struct_excessive_bools` | Replace internal boolean state clusters with a state machine `enum` or bitflags newtype (`RenderSubsystemMask`); persisted wire/config/preset `Serialize`/`Deserialize` DTO structs (`StudioPreferences`, `TrackState`, `TransportState`, `SamplerState`) may carry independent boolean JSON fields for wire compatibility |
| `large_enum_variant`     | `Box` the large payload variant                                                                                                                                                                                                                                                                                            |
| `dead_code`              | Wire it into the production pipeline, `#[cfg(test)]` if genuinely test-only, or delete it                                                                                                                                                                                                                                  |

---

## 5. Error Handling & Zero-Ignored Results

- **One `#[non_exhaustive]` `thiserror` error enum per library crate.** Library crates never use `anyhow` in their public API; only top-level binary entry points may use `anyhow::Result` at the CLI boundary.
- **No `unwrap` / `expect` / `panic!` / `todo!` / `unimplemented!` in library crates or audio callbacks.**
- **Zero ignored return values:** `let _ = ...` is banned across all Rust crates (including tests — assert on the result instead).
- **Zero swallowed errors:** Never use `.ok()`, `.is_ok()`, `.is_err()`, `.unwrap_or_default()`, `.unwrap_or(())`, `.unwrap_or(0)`, `.unwrap_or(false)`, `.unwrap_or(T::MAX)`, `Err(_)`, `if let Ok(...)` without handling `Err`, or `|_|` to silently discard an error. Either propagate with `?` or log the concrete error with `tracing::warn!(error = %err, ...)` / `tracing::debug!(error = %err, ...)`.

---

## 6. Strong Typing, Serialization & UI Design Discipline

1. **No `serde_json::json!({...})` in library, HTTP/WebSocket, or FFI handler code:**
   - Every REST/WebSocket endpoint in `crates/tonalang/src/collab/` and `tona_server.rs`, every C-ABI FFI JSON payload in `crates/tonalang/src/ffi.rs`, and every CLI `--json` output must serialize a dedicated `#[derive(Serialize, Deserialize)]` struct rather than constructing untyped `serde_json::json!({...})` values.
   - `serde_json::json!` is permitted only inside unit/integration test modules (`#[cfg(test)]`, `tests/`) for constructing wire-format test inputs.
2. **Typed Agent & MCP Tool Schemas (`llm-tool` & `md-tmpl`):**
   - All tools in `crates/tonalang/src/agent_tools.rs` must use `#[llm_tool]` / `llm_tool::RustTool` with strongly-typed argument structs and concise descriptions sourced from `prompts/*.tmpl.md`.
3. **Calm, Characterful Hardware Studio UI Design (`tona/` & `src/`):**
   - Keep UI designs clean and not visually overloaded (avoid duplicate tags, redundant multi-row headers, and nested scroll traps), using high-signal dark slate surfaces (`#0D0F14` canvas, `#13161E` bars, `#1E2330` 1px flat dividers) while preserving characterful visual anchors: 60 FPS real-time oscilloscope/Lissajous/waterfall visualizers, animated Bitwig-style modulation rings, peer presence avatars with live touch halos/slidies, semantic role pills, status badges, and bespoke GPU SVG vector icons (`TonaSvgIcon`).
   - Ensure fluid responsive adaptation across Desktop (`>= 1024px`), Tablet (`600–1024px`), and Mobile Phone (`< 600px`, `>= 44x44 dp` touch targets) with zero text clipping or layout overflow.
4. **Multi-Language Standards Matrix (Rust, Dart/Flutter, TypeScript, Python, WGSL, C/C++, Shell):**
   - **Rust (`crates/`, `daws/`):** Concrete types and `#[repr(transparent)]` newtypes (`NodeId`, `DenseNodeId`, `CompactIdent`); never `Box<dyn Any>`. One `#[non_exhaustive]` `thiserror` enum per library crate. `#[must_use]` on pure functions, constructors, getters, and builders; `f.write_str(CONST)` in `Display`.
   - **Dart / Flutter (`tona/`):** Enhanced enums with `const` properties, `sealed class` hierarchies with exhaustive `switch` expressions, centralized domain constant classes (`app_constants.dart`), zero `dynamic` or `// ignore:` suppressions, `.withValues(alpha: ...)` over deprecated `.withOpacity(...)`, and bespoke `TonaSvgIcon` vector icons.
   - **TypeScript (`src/`, `e2e/`):** Strict mode (`tsc --noEmit`), zero `any` / `as any`, zero `@ts-ignore` / `@ts-expect-error` / `@ts-nocheck` / `eslint-disable`, zero `!` non-null assertions, zero empty `catch {}` or `.catch(() => null)`, discriminated unions with exhaustive `switch`, and all helper/automation scripts in `.ts` (never `.js`).
   - **Python (`scripts/*.py`):** Full type annotations, `@dataclasses.dataclass(frozen=True, slots=True)` or `TypedDict` instead of `dict[str, Any]` grab-bags, `Final[...]` for constants, `enum.StrEnum` / `enum.Enum` for finite choices, `str | None` over `Optional[str]`, never use `assert` for runtime flow control, catch specific exceptions (`OSError`, `ValueError`, `json.JSONDecodeError`) — never bare `except:` or `except Exception: pass`, never discard return values (`_ = fn()`), use context managers (`__enter__`/`__exit__`) over `__del__`, and never use `inspect.getsource()` in tests.
   - **WGSL Compute Shaders (`crates/tona-video/shaders/*.tmpl.wgsl`):** Parameterize shaders with `wgsl-tmpl` (`#[wgsl_template]`, `{{DTYPE}}`), enforce 16-byte WebGPU uniform struct alignment, and guard array indices before `select(...)` (WGSL evaluates both branches eagerly).
   - **C / C++ Bridges (`ara.rs`, VST3/CLAP/AU host shims):** Write new systems code in Rust. Where C/C++ FFI bridges exist, use `enum class` and `constexpr` constants instead of `#define` macros, typed structs instead of `void*`, and never cast return codes to `(void)`.
   - **Shell (`scripts/*.sh`):** Keep shell scripts at **0 complexity** (`set -euo pipefail`, simple command invocation only) and `shellcheck`-clean; rewrite any script with branching, loops, or parsing to Python (`.py`) or TypeScript (`.ts`).
5. **Modularity, Authoritative Data Derivation & Boundary Key Normalization:**
   - **The "And" Rule & Flat Control Flow:** Each function does ONE thing — keep functions focused and modular (target `<= 100` lines in Rust, `< 200` lines in any language; never `#[allow]`/`#[expect]` `too_many_lines` at item/module scope). If describing a function requires "and", split it. Keep indentation `< 3` levels via early returns and guard clauses, and extract closures `> 20` lines into named module-level helpers.
   - **Authoritative Data-Structure Derivation:** Define canonical tables/records once (e.g., `stdlib/**/*.tona` `///` doc comments, `#[audio_node]` port declarations, `md-tmpl` frontmatter, or `Final[tuple[...]]` in Python) and derive all subsets, lookup maps, and validation sets from that single definition.
   - **No Static Tool Name Lists in Prompt Prose:** Rely on dynamically injected `ToolRegistry` / MCP schemas in `prompts/*.tmpl.md` rather than hardcoding static lists of tool names that drift.
   - **Boundary & Entity Key Normalization:** Normalize identifiers, session hashes (`#<hash>`), hex addresses, and module/parameter names at both insertion and lookup so formatting variations never cause false-negative misses.
   - **Orphaned Doc-Comment Guard:** After any dead-code removal or refactor, verify no `///` doc comment block was left stranded above a blank line or re-attached to an unrelated item below it.

---

## 7. Testing, Verification & Anti-Pathologies

### 7.1 Mandatory Red Check (`Gate R`)

A test that has never been seen to fail proves nothing. Every bug fix or new invariant must have a unit or integration test that:

1. Calls the real production function, DSP graph, or endpoint (never an inline re-implementation in the test).
2. Fails when the fix is absent/reverted (**Red**).
3. Passes with the fix applied (**Green**).

### 7.2 Banned Test Pathologies

| Pathology                        | Signature                                                                                      | Required Fix                                                              |
| :------------------------------- | :--------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------ |
| **Skip-guard swallowing errors** | `let Ok(x) = setup() else { return; };` or `setup().ok()?`                                     | Unwrap/expect in tests so setup failures fail the test loudly             |
| **Testing a copy / source text** | Test re-implements DSP math inline or inspects source via `inspect.getsource()`                | Call the production function directly and assert on behavioral output     |
| **Tautology**                    | Asserting on a struct field the test just constructed without running the evaluator/engine     | Drive the real compiler, runtime, or DSP node and assert on its output    |
| **Discarded return value**       | `let _ = runtime.process_block(frames);`                                                       | Bind and assert on the output samples, peak/RMS, or state transition      |
| **Synthetic mock audio/UI**      | Using dummy sine waves or mocked timers instead of real `AudioRuntime` / `GraphNode` execution | Run the real DSP graph and verify acoustic metrics                        |
| **Self-computed metric**         | Asserting on a speedup/quality formula derived analytically inside the function under test     | Measure real wall-clock / PCM output against an independent reference     |
| **Hardcoded machine paths**      | `file:///home/<user>/...` or `*.corp.example.com` in test fixtures                             | Use `env!("CARGO_MANIFEST_DIR")`, `tempfile::tempdir()`, or generic paths |

---

## 8. Workflow, Refactoring Order & Quality Gates

### 8.1 Lowest-Risk-First Cleanup & Refactoring Order

When cleaning up or refactoring a module, apply changes in small, independently verified batches in this order:

1. **Delete dead code** (verify zero callers repo-wide via `grep -rn` and ensure no orphaned `///` doc comments remain) -> 2. **Extract named constants & enums** -> 3. **Extract DRY helpers** -> 4. **Fix error handling** (replace `.ok()`, `let _ =`, bare `except:` with `?` or logged errors) -> 5. **Add strong types & DTO structs** -> 6. **Decompose large functions (`> 100` lines) & files (`>= 1,200` lines)** -> 7. **Upgrade tests to behavioral + `Gate R`** -> 8. **Add missing public API tests**.

### 8.2 Verification Commands

```sh
python3 scripts/lint_hygiene.py                                             # Zero suppressions, < 1,200 lines, zero empty catches
cargo +nightly fmt --check                                                  # Rust formatting gate
cargo clippy --workspace --all-targets --all-features -j 4 -- -D warnings   # Workspace Clippy pedantic/nursery gate
cargo test -p tonband --lib -j 4 -- --test-threads=2                    # Real-time DSP engine unit tests
cargo test -p tonalang --lib -j 4 -- --test-threads=2                   # Tona compiler, lens, morph & collab unit tests
cargo test -p tonband --test hot_path_alloc_test                        # Zero-allocation real-time audio hot-path gate
python3 scripts/check_modules.py                                            # DSP module registration, test & docs/modules/*.md parity
just check-arm                                                              # thumbv7em-none-eabihf no_std compilation check
just check-hosts                                                            # Standalone VST3, CLAP & AU host daemon crates
npx tsc --noEmit && npm test -- --run                                       # TypeScript typecheck & Vitest suite
cd tona && flutter analyze --no-pub && flutter test    # Flutter analyzer & widget/golden test suite
```

---

## 9. Definition of Done

- [ ] `python3 scripts/lint_hygiene.py` passes with **zero violations**, zero `#[allow(...)]`, zero files over 1,199 lines (`< 1,200`), zero empty catch blocks or bare `except:`, and zero machine-specific paths/hostnames.
- [ ] `cargo clippy --workspace --all-targets --all-features -j 4 -- -D warnings` (plus `just check-hosts` and `just check-arm`) passes with **0 warnings**.
- [ ] `cargo test`, `npx tsc --noEmit && npm test -- --run`, and `flutter analyze --no-pub && flutter test` pass 100% while staying within the `< 1 GB` RSS / `-j 4` / `--test-threads=2` host budget.
- [ ] `hot_path_alloc_test` confirms **0 allocations and 0 deallocations** on the real-time audio hot path.
- [ ] [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md) is kept in sync with the language implementation, and `python3 scripts/check_modules.py` passes with 0 missing module docs.
- [ ] Relevant design docs ([`docs/design/*.md`](./docs/design)), [`TODO.md`](./TODO.md), and [`TODO_TONALANG.md`](./TODO_TONALANG.md) are updated in the same change.
- [ ] Completion summary cites the exact commands run, test counts, measured metrics, and `file:line` references.

---

## 10. Anti-Patterns — Instant Rejection

- `#[allow(...)]` at any scope, `#![cfg_attr(test, allow(...))]`, or `#[expect]` on `too_many_lines` / `too_many_arguments` / `type_complexity` / `cognitive_complexity`.
- Adding a file to `KNOWN_LONG_FILES` or a baseline allowlist instead of splitting/fixing it.
- `.unwrap()` / `.expect()` / `panic!()` / `todo!()` in a library crate or audio callback, or `let _ = ...` / `.ok()` / `.unwrap_or_default()` / `.unwrap_or(T::MAX)` / `Err(_)` / `if let Ok(...)` / bare `except:` silently dropping errors.
- Any heap allocation, `Vec::resize`, `Box::new`, `Arc::clone`, or `Mutex::lock` inside `GraphNode::process` or real-time voice loops.
- `serde_json::json!({...})`, untyped `serde_json::Value` probing, or Python `dict[str, Any]` grab-bags in non-test library, server, or FFI handler code instead of a typed `#[derive(Serialize)]` struct / `@dataclass(frozen=True, slots=True)`.
- `include!("some_file.rs")` outside `OUT_DIR`.
- Prompt prose hardcoded inside a `.rs` / `.py` file instead of `prompts/**/*.tmpl.md`, single-line `\n`-escaped template frontmatter strings, or static tool-name lists duplicated in prompt prose.
- Using `fastrand` instead of `fast_rands`, or writing ad-hoc PRNG fuzz loops instead of `libafl` + `autarkie` / `nautilus`.
- Using Material `Icons.*` or deprecated `.withOpacity(...)` in `tona/`, `as any` in TypeScript, or `assert` for runtime flow control / `inspect.getsource()` in Python.
- Hardcoding LLM model names, `44100.0` Hz sample rates in DSP math, or machine-specific paths/hostnames (`/home/<user>/...`, `*.corp.example.com`, `file:///...`) in repo files or docs.
- Running destructive git commands (`git reset`, `git checkout --`, `git restore`, `git clean`, `git push`) without explicit user instruction.
