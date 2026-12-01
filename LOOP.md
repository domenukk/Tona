# Implementation and Verification Loop (`LOOP.md`)

> **Active Queues:**
>
> - **Studio (Flutter app + Rust `StudioCore` / `tona-server` / `tona_project_store`):** [`TODO.md`](./TODO.md) (`M0`, `MC`, `M1`–`M9`)
> - **Language, Compiler, Evaluator, Formatter & Lenses:** [`TODO_TONALANG.md`](./TODO_TONALANG.md) (`ML.1`–`ML.20`)
> - **Target Design & Normative Spec:** [`docs/design/studio_concept.md`](./docs/design/studio_concept.md) · [`docs/design/core_sync_persistence.md`](./docs/design/core_sync_persistence.md) · [`crates/tonalang/SPEC.md`](./crates/tonalang/SPEC.md)
> - **Audit Evidence (`file:line`):** [`docs/audits/2026-10-05/`](./docs/audits/2026-10-05/)
> - **Coding Rules:** [`AGENTS.md`](./AGENTS.md)

Legacy roadmaps in [`docs/archive/`](./docs/archive/) are historical archives only.

---

## 1. Canonical `/goal` Supervisor Directive

```text
/goal implement TODO.md and TODO_TONALANG.md fully. Keep docs/design/studio_concept.md, docs/design/core_sync_persistence.md, crates/tonalang/SPEC.md, and AGENTS.md in mind at all times. DO NOT do the implementation work yourself! Spawn subagents, you are the overseer.

Do as follows:
0) On startup or resume, run the `[/]` Liveness & Stall Safeguard: inspect all items currently marked `[/]` in `TODO.md` and `TODO_TONALANG.md` against `manage_subagents list` and subagent transcript timestamps (`<appDataDir>/brain/<conv_id>/.system_generated/logs/transcript.jsonl`). If an owning subagent is actively running (< 5 min since last step), leave its `[/]` item untouched. If the subagent is dead, errored, throttled, or stalled, inspect disk state: if its code is complete on disk, route directly to an adversarial auditor (`todo_verifier`); otherwise kill the dead subagent husk (`manage_subagents kill`), revert or re-claim the `[/]` item, and assign it to a fresh worker (`todo_worker`).
1) Spawn subagents or resume existing ones in strict batches (2-3 max), and assign `[ ]` TODO entries to them with 100% disjoint file ownership. Immediately upon claiming or starting an item, mark the item `[/]` in `TODO.md` / `TODO_TONALANG.md` (with worker role/ID and exclusive file ownership) so no two subagents ever fight over the same item or file. Workers must write clean, DRY, strongly typed, target-agnostic, and fully optimized code following `AGENTS.md` and the Rust Single Source of Truth (SSOT) architecture.
2) After the subagents consider themselves done, spawn adversarial subagents (`todo_verifier`) that rigorously audit the code. The adversarial audit MUST enforce brutal honesty: reject any fabricated metrics, unmeasured claims, stubbed/hardcoded functions, source-string-only tests, target/model hardcoding, duplications, missing types, ignored returns, and hot-loop allocations. Only adversarial subagents can mark `[x]` done. If any check fails, revert to `[ ]` and document concrete blockers.
3) After a phase or wave of `[x]` items is completed, spawn a Re-Verification & Condensation auditor (`todo_verifier`) that double-checks every `[x]` item yet again (verifying symbol existence via `rg -n`, production call-site wiring, and passing tests). If any `[x]` item lacks tests, fails a gate, or regressed, immediately de-`[x]` it back to `[ ]` with concrete blockers! Once verified 100% green and tested, condense completed `[x]` sub-bullets into a concise receipt citing the verified modules, symbols, and test targets.
4) When all tracked items reach `[x]` (or at major milestone boundaries), spawn critical-review subagents (`todo_verifier`) to inspect the codebase against `crates/tonalang/SPEC.md`, `docs/design/studio_concept.md`, `docs/design/core_sync_persistence.md`, and `AGENTS.md` and spot: (a) missing pieces or untracked design gaps, (b) stale/dead/orphaned code, (c) unimplemented or unwired functions/tools, (d) missing realistic end-to-end tests, or (e) `[x]` todos that were not actually done properly. Uncheck any faulty `[x]` back to `[ ]`, append newly discovered actionable `[ ]` items, and continue the loop (Steps 0 - 4) until the critical sweep finds zero remaining issues!
```

---

## 2. Role Division & Mandatory 5-Clause Implementer Brief Preamble

### 2.1 Specialized Subagent Roles

- **Supervisor (Overseer):** Coordinates workstreams, runs the Step 0 `[/]` Liveness & Stall Safeguard on every wakeup, assigns 100% disjoint file ownership, maintains `TODO.md` / `TODO_TONALANG.md`, and schedules adversarial verification and condensation.
- **Worker Subagents (`todo_worker`):** Claim assigned `[ ] -> [/]` items, implement the feature in Rust (`crates/tonalang`, `crates/tonband`, `crates/tona_studio_*`) first and thin Flutter presentation widgets (`tona/`) second, write unit/integration tests verified via `Gate R` (Red-Before-Green), and return literal command outputs.
- **Adversarial Auditors (`todo_verifier`):** Operate from the premise that the worker took shortcuts until proven otherwise. Run all 7 Adversarial Audit Gates and the 8-part Evidence Protocol (`Gates P, R, F, H, S, A, W`). **Only `todo_verifier` may promote `[/] -> [x]`** (or demote `[/] -> [ ]` with concrete `file:line` blockers).

### 2.2 Mandatory 5-Clause Implementer Brief Preamble

Include all 5 clauses verbatim in **every** `todo_worker` prompt:

1. **No Time Budget:** `"There is no time budget; DEFERRED is permitted only with an exact path:line technical blocker."`
2. **No Out-of-Scope Destruction:** `"Do not delete, stub, comment out, or 'temporarily simplify' any code outside your assigned files, and never edit or revert SPEC.md, docs/design/*, TODO.md, TODO_TONALANG.md, or AGENTS.md unless explicitly assigned."`
3. **Full VCS Ban List:** `"NEVER run git merge --abort, git rebase --abort, git reset, git checkout -- <path>, git restore, git clean, git stash, git commit, git push, hg revert, hg strip, hg commit, hg amend, or hg push."`
4. **Scratch Directory Rule:** `"Place all one-off helper or verification scripts in /tmp/tona_scratch/ (written in TypeScript .ts or Python .py, never in the repository root) and delete them when done."`
5. **Throttled Multi-Core Build & Test Flags:** `"Keep compiler jobs bounded (-j 2 or -j 4) and run tests with bounded multi-core concurrency (--test-threads=2 or 4, never --test-threads=1 and never unbounded default nproc; for Flutter use flutter test --concurrency=2 <test_file>)." `

---

## 3. Core Non-Negotiable Invariants

1. **User-Observable `Done when:` Evidence:** Every item has a `Done when:` line describing what a user sees or hears. Tests that only assert `source.contains(...)` do not count. Always test the mounted app (`TonaLiveStudioApp`), never an unmounted widget tree.
2. **Rust Single Source of Truth & Ironclad UI Codegen (`SPEC.md` §19.1):** Flutter never constructs or regex-replaces `.tona` strings. Every UI gesture sends a typed `StudioIntent` to Rust, which updates the AST, formats cleanly (`tona_fmt(&new_source) == new_source`), and verifies `0` `SEVERITY_ERROR` compile diagnostics before committing.
3. **Last-Known-Good Live Playback on Compile Error (`SPEC.md` §20.1):** When live code edits introduce a compile error, the running audio/video engine retains the previous valid compiled graph uninterrupted while highlighting the offending span in the code editor, and swaps in the new graph on the next quantized boundary once fixed.
4. **Canonical `song { }`, `mix { }`, `live { }` & `_` Rests:** `_` (`_:4`) is the sole canonical rest glyph (`.` rests are deprecated and rewritten by `tona-fmt --fix`). Top-level blocks are `song { }`, `mix { }`, and `live { }` using 1-based `bar.beat` ruler positions (`1`, `17`, `17.3`).
5. **Strict File Size Ceiling (`< 1200` Lines):** Every `.rs`, `.dart`, `.ts`, `.tsx`, `.py`, and `.md` file must stay strictly `< 1,199` lines (`MAX_FILE_LINES = 1199`).

---

## 4. Seven Adversarial Audit Gates & 8-Gate Evidence Protocol (`Gates P, R, F, H, S, A, W`)

Before any `[/]` item is promoted to `[x]`, `todo_verifier` must verify and paste literal command outputs for:

1. **Gate 1 (Brutal Honesty & Zero Fabricated Data) + Gate F:** Zero fake peers, zero synthetic waveform fallbacks, zero canned LLM strings, zero `?? 'lead'` / `'kick'` / `'sub'` fallbacks.
2. **Gate 2 (No Stubs, Mocks, or Disconnected Code) + Gate P (Phantom Symbol):** `rg -n "<Symbol>" crates/ tona/lib/` proving both definition and non-test production caller in the mounted `TonaLiveStudioApp` / `StudioCore` path.
3. **Gate 3 (Duplication, DRY & Single-SPEC Audit):** `! test -e docs/SPEC.md && ! test -e docs/design/spec_proposal.md` (`crates/tonalang/SPEC.md` is the sole SPEC file per `test_spec_has_no_copies`), and zero duplicate business logic in Dart.
4. **Gate 4 (Strong Typing & Zero Hardcoding):** Exhaustive enums/sealed classes, centralized constants, and `#[must_use]` on pure functions/builders.
5. **Gate 5 (Return Value & Error Audit):** Zero `let _ =` on fallible I/O, zero `.ok()` / `.unwrap_or_default()` hiding errors, and zero `.unwrap()` / `.expect()` in library code.
6. **Gate 6 (Hot-Path & Real-Time Audio Safety):** Zero heap allocations, `.clone()`, or blocking mutexes on the audio callback thread; per-sample `SmoothedValue` on all filter/synth/gain parameters.
7. **Gate 7 (Toolchain, Hygiene Linter, File-Length & Gate R Red-Before-Green):**
   - `cargo clippy --workspace --all-targets -j 4 -- -D warnings` (exit `0`)
   - `cargo check --target wasm32-unknown-unknown -p tonalang --no-default-features -p tonband-wasm` (exit `0` once `M0.17` lands)
   - `cargo test -p <crate> --test <target> -j 4 -- --test-threads=2` (exit `0`, observed failing before fix for `Gate R`)
   - `flutter analyze --no-pub` and `flutter test --concurrency=2 <test_file>` (exit `0`)
   - `python3 scripts/lint_hygiene.py` (exit `0`, all files `< 1199` lines)

### 4.1 Tona Surface Validity Table (`Gate S`)

| Subsystem Surface                              | Valid Evidence (Required)                                                                                                                | Not Valid (Instant Rejection)                                                    |
| ---------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- | ------------------- | ----------------------------------------------------------------------- |
| **Language / Evaluator (`ML.*`)**              | Compiled `AudioGraph` + rendered PCM tested for event count, bar duration, spectral centroid, and LUFS (`> -24 LUFS` for full songs)     | Checking only that the parser returns `Ok` or `source.contains(...)`             |
| **Timeline & Clips (`M3.*`)**                  | Pixel drag on mounted `TonaLiveStudioApp` (`1:1` cursor delta) + canonical `song { }` row edit + rendered PCM onset/RMS verification     | Appending `.clip(...)` at EOF or testing an unmounted widget                     |
| **Devices & Mixer (`M4.*`)**                   | AST-derived `DeviceCard`s in mounted shell + formatted unit readout (`1.80 kHz`, `-4.5 dB`) + click-free parameter sweep ($              | \Delta^2 x[n]                                                                    | < -45\text{ dBFS}$) | Hardcoded 5-card rack, `chorus.set` on reverb knob, or unsmoothed jumps |
| **Persistence & Offline (`M0.11–16`, `MC.*`)** | `SIGKILL` crash-recovery test replaying `.tona/ops.wal` + Playwright offline reload (`context.setOffline(true)`) + outbox OT convergence | In-memory-only state, un-`fsync`ed writes, or resetting to starter code on error |
| **AI Co-Producer (`M7.*`)**                    | Real `agy-bridge` tool calls (`#[llm_tool]`) producing `tona_fmt`-clean, `0`-error diffs with Audition/Apply/Undo                        | Regex/substring matching in Rust or Dart fallback string injection               |
| **Collab & `jj` (`M8.*`)**                     | Two-client WebSocket `/ws/session/<id>` OT convergence + NTP clock-synced transport + content-addressed `jj` commit restore              | Hardcoded fake peers (`Sarah`, `Alex`, `Mia`) or modulo-100 ID rings             |
