#!/usr/bin/env python3
"""Hygiene linter — flags suppression patterns and structural issues.

Run via `just lint` or directly: `python3 scripts/lint_hygiene.py`

Exit code 0 = clean, 1 = violations found.

Escape hatch: add `// NOLINT: <reason>` (Rust/TS) on the line ABOVE a flagged
pattern to suppress it.  The reason is mandatory.
Bare `// NOLINT` without a reason is itself flagged as a violation.
Stale NOLINTs (where the next line doesn't trigger any check) are also flagged.

Rust `#[allow(...)]` / `#[expect(...)]` attributes that carry a non-empty
`reason = "..."` are treated as self-documenting and exempt, mirroring the
`// NOLINT: <reason>` mechanism — the `reason=` string is Rust's native way to
justify a suppression. Bare (reason-less) allow/expect stay flagged so they get
documented. Prefer `#[expect]` over `#[allow]` where the lint is guaranteed to
fire, so a stale suppression breaks the build.
"""

from collections.abc import Callable
import contextlib
import io
import os
import re
import shutil
import sys
from dataclasses import dataclass, field
from pathlib import Path

from lint_hygiene_codegen import (
    check_dart_protocol_codegen,
    check_examples_catalog_codegen,
    check_reference_docs_codegen,
    check_sdk_worklet_codegen,
    check_web_embedding_js_codegen,
    check_worker_js_codegen,
)
from lint_hygiene_dart import (
    check_dart_bare_dynamic,
    check_dart_buttons_dialogs_and_radii,
    check_dart_daylight_luminance,
    check_dart_hairline_borders,
    check_dart_multiline_anti_slop,
    check_dart_tabular_figures,
    check_dart_zero_latency_tap,
    run_dart_bare_dynamic_self_test,
    run_dart_zero_latency_tap_self_test,
)
from lint_hygiene_rust_md import (
    run_markdown_machine_path_check,
    run_rust_and_let_ok_check,
    run_rust_attr_and_skip_guard_check,
    run_rust_empty_err_arm_check,
    run_rust_md_hygiene_self_test,
    run_rust_prod_json_macro_check,
    scan_and_let_ok_lines,
    scan_empty_err_arm_lines,
    scan_prod_json_object_lines,
    scan_rust_attr_and_skip_guard_lines,
)
from lint_hygiene_tona import check_tona_formatting, run_tona_formatting_self_test

SCRIPT_REPO_ROOT = Path(__file__).resolve().parent.parent
INVOKED_CWD = Path.cwd().resolve()
REPO_ROOT = (
    INVOKED_CWD
    if "--self-test" not in sys.argv[1:]
    and INVOKED_CWD != SCRIPT_REPO_ROOT
    and (INVOKED_CWD / "Cargo.toml").is_file()
    and SCRIPT_REPO_ROOT.is_relative_to(INVOKED_CWD)
    else SCRIPT_REPO_ROOT
)
os.chdir(REPO_ROOT)

# ── Configuration ────────────────────────────────────────────────────────────

MAX_FILE_LINES = 1199

RUST_DIRS = ["crates/", "firmware/", "tools/"] + (
    ["fuzz/"] if os.path.isdir("fuzz") else []
)
TS_DIRS = [
    "src/sdk/",
    "src/worker/",
    "e2e/",
    "web/src/",
    "web/tests/",
    "examples/web_embedding/",
]
DART_DIRS = [
    "tona/lib/",
    "tona/test/",
]
PYTHON_DIRS = ["scripts/"]
VS_DIRS = ["examples/"]
LONG_FILE_EXTRA_DIRS = [
    "docs/",
    "prompts/",
    "skills/",
    "assets/",
    "crates/tonalang/stdlib/",
    "crates/tonalang/examples/",
]
RUST_EXTS = {".rs"}
TS_EXTS = {".ts", ".tsx", ".svelte"}
DART_EXTS = {".dart"}
PYTHON_EXTS = {".py"}
VS_EXTS = {".tona", ".vs"}
ALL_DIRS = RUST_DIRS + TS_DIRS + DART_DIRS + PYTHON_DIRS + VS_DIRS
ALL_EXTS = RUST_EXTS | TS_EXTS | DART_EXTS | PYTHON_EXTS | VS_EXTS
LONG_FILE_EXTS = ALL_EXTS | {".md", ".wgsl", ".tona", ".vs", ".sh"}

# Suppression markers (anchored to real `//` or `#` comment lines so docstrings
# and print strings in Python scripts are not mistaken for NOLINT directives).
NOLINT_WITH_REASON = re.compile(r"^\s*(?://|#)\s*NOLINT:\s*\S")
NOLINT_ANY = re.compile(r"^\s*(?://|#)\s*NOLINT")
NOLINT_BARE = re.compile(r"^\s*(?://|#)\s*NOLINT\s*$")

# A non-empty `reason = "..."` inside an #[expect] attribute. This is Rust's
# native equivalent of `// NOLINT: <reason>` — an #[expect] attribute carrying
# such a reason is self-documenting for permitted false-positive lints. Requires
# at least one non-whitespace character between the quotes so bare `reason = ""`
# stays flagged.
REASON_ATTR = re.compile(r'reason\s*=\s*"[^"]*\S[^"]*"')

# An assert-family macro opening: `assert!(`, `assert_eq!(`, `debug_assert!(`, …
# Used to exempt `.is_ok()/.is_err()` conditions that rustfmt has wrapped onto
# their own line inside a multi-line assert (see `within_assert_macro`).
ASSERT_OPEN = re.compile(r"\b(?:debug_)?assert(?:_eq|_ne)?!\s*\(")


# ── Check definitions ────────────────────────────────────────────────────────


@dataclass
class Check:
    """A single hygiene check definition."""

    name: str
    pattern: re.Pattern[str]
    dirs: list[str]
    exts: set[str]
    message: str
    exclude: re.Pattern[str] | None = None  # lines matching this are skipped
    exclude_path: re.Pattern[str] | None = None  # file paths matching this are skipped
    self_document_reason: bool = False
    allow_nolint: bool = True
    exempt_in_assert: bool = False
    informational: bool = False
    hits: list[str] = field(default_factory=list)
    suppressed: list[str] = field(default_factory=list)


CHECKS: list[Check] = [
    # ── Rust: lint suppression & module layout ────────────────────────────
    Check(
        name="Rust: module-level #![allow(...)] or #![expect(...)]",
        pattern=re.compile(r"^\s*#!\[\s*(?:allow|expect)\s*\("),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Crate- or module-scope #![allow(...)] and #![expect(...)] suppressions are unconditionally banned (AGENTS.md §0.1).",
        allow_nolint=False,
    ),
    Check(
        name="Rust: #[allow(...)]",
        pattern=re.compile(
            r"^\s*#\[\s*(?:allow\s*\(|cfg_attr\s*\([^,]+,\s*allow\s*\()"
        ),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message='Never use #[allow(...)] or #[cfg_attr(..., allow(...))] at any scope (AGENTS.md §0.1); fix the code, or for genuine unavoidable false positives use item-scoped #[expect(..., reason = "...")] with // NOLINT: <reason>.',
        allow_nolint=False,
    ),
    Check(
        name="Rust: #[expect(...)]",
        pattern=re.compile(r"^\s*#\[\s*expect\s*\("),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message='Fix the underlying issue, or justify with reason = "...".',
        self_document_reason=True,
    ),
    Check(
        name='Rust: #[path = "..."] module path override',
        pattern=re.compile(r"^\s*#\[\s*path\s*="),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message='Never use #[path = "..."] module path overrides; use canonical <mod>/mod.rs, bin/<name>/main.rs, or tests/<suite>/main.rs directory layouts.',
        allow_nolint=False,
    ),
    Check(
        name="Rust: include!(...) outside OUT_DIR",
        pattern=re.compile(
            r'\binclude!\s*\((?!\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\))'
        ),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Never use include!() to stitch handwritten .rs files; use normal mod declarations.",
        exclude=re.compile(r'^\s*//|\.h"\s*\)'),
    ),
    Check(
        name="Rust: non-suppressible lint suppression (missing_docs / unsafe_code / too_many_lines / too_many_arguments / type_complexity / cognitive_complexity)",
        pattern=re.compile(
            r"(?:^\s*#!?\[\s*(?:allow|expect)\s*\([^)]*\b(?:clippy::)?(?:missing_docs|unsafe_code|too_many_lines|too_many_arguments|type_complexity|cognitive_complexity)\b"
            r"|^\s*(?:clippy::)?(?:missing_docs|unsafe_code|too_many_lines|too_many_arguments|type_complexity|cognitive_complexity)\s*[,)])"
        ),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="NEVER #[allow] or #[expect] missing_docs, unsafe_code, too_many_lines, too_many_arguments, type_complexity, or cognitive_complexity (AGENTS.md §0.1) — write doc comments, refactor into helpers, add type aliases, or group parameters into domain structs.",
        exclude=re.compile(r"^\s*//"),
        allow_nolint=False,
    ),
    # ── Rust: silently discarded values ───────────────────────────────────
    Check(
        name="Rust: let _ = (ignored Result/value)",
        pattern=re.compile(r"\blet _\s*="),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Handle the Result/value properly — don't silently discard it.",
    ),
    Check(
        name="Rust: if let Ok(...) (silent Err drop)",
        pattern=re.compile(r"\bif let Ok\("),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="The Err branch is silently ignored. Use match, map_err, or ? to handle errors.",
        exclude=re.compile(
            r"=\s*[\w.]*\.(get|get_mut|get_many|get_many_mut|single|single_mut)\("
        ),
    ),
    Check(
        name="Rust: .unwrap_or_default() (hidden errors)",
        pattern=re.compile(r"\.unwrap_or_default\(\)"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Silently replaces errors/None with defaults. Log or propagate instead.",
    ),
    Check(
        name="Rust: .ok() (Result→Option, error discarded)",
        pattern=re.compile(r"\.ok\(\)"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Converts Result to Option, silently discarding the error.",
    ),
    Check(
        name="Rust: .is_ok() / .is_err() (value discarded)",
        pattern=re.compile(r"\.(is_ok|is_err)\(\)"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Checks the Result but discards the inner value. Use match or ? instead.",
        exclude=re.compile(r"assert|if |while |\|\||&&|return .*\.is_"),
        exempt_in_assert=True,
    ),
    Check(
        name="Rust: |_| discards an error (map_err/unwrap_or_else/…)",
        pattern=re.compile(
            r"\.(map_err|unwrap_or_else|or_else|map_or_else|map_or)\(\s*\|_\|"
        ),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Closure discards the error. Name it and log/propagate it instead.",
        exclude=re.compile(r"^\s*///|^\s*//[^/].*\|_\||" + r'".*\|_\|'),
    ),
    Check(
        name="Rust: Err(_) (error value discarded in match)",
        pattern=re.compile(r"\bErr\(_\)"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Error value is discarded in pattern match. Capture and log/propagate it.",
    ),
    Check(
        name="Rust: black_box(err) (error discarded via black_box)",
        pattern=re.compile(
            r"\bErr\([^)]*\)\s*=>[^\n]*\bblack_box\s*\("
            r"|\bblack_box\s*\(\s*&?\s*(?:(?:[a-z0-9_]+_)?err(?:or)?(?:_[a-z0-9_]+)?|e)\b"
        ),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Never discard an error value via black_box; log, propagate, increment a metric, or assert on it.",
        allow_nolint=False,
    ),
    Check(
        name="Rust: .unwrap_or(()) / .unwrap_or(0) (silent swallow)",
        pattern=re.compile(r"\.unwrap_or\(\s*(\(\)|\b0\b|false|true)\s*\)"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Silently swallows errors with a trivial default. Handle the error explicitly.",
    ),
    Check(
        name="Rust: .unwrap_or(T::MAX) (saturating conversion hides bugs)",
        pattern=re.compile(r"\.unwrap_or\(\s*[iu](?:8|16|32|64|128|size)::MAX\s*\)"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message=(
            "Saturating a fallible conversion to T::MAX silently substitutes a "
            "wrong value. Clamp the input where a real domain cap exists, or use "
            ".expect() to surface the impossible loudly."
        ),
    ),
    Check(
        name="Rust tests: .ok()? skip-guard (swallowed test failure)",
        pattern=re.compile(r"\.ok\(\)\?"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Never use .ok()? in tests as a skip guard. Propagate or expect/unwrap errors.",
        exclude_path=re.compile(
            r"^(?!.*(?:(?:^|/)(?:tests|[^/]*_tests)/|(?:^|/|_)(?:tests|test)\.rs$)).*$"
        ),
    ),
    Check(
        name="Rust tests: illegal skip guard (else { return; })",
        pattern=re.compile(r"\belse\s*\{\s*return\s*;\s*\}"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Skip-guards in tests are banned. Never swallow errors with early return.",
        exclude_path=re.compile(
            r"^(?!.*(?:(?:^|/)(?:tests|[^/]*_tests)/|(?:^|/|_)(?:tests|test)\.rs$)).*$"
        ),
    ),
    # ── TypeScript: lint suppression ──────────────────────────────────────
    Check(
        name="TypeScript: @ts-ignore / @ts-expect-error",
        pattern=re.compile(r"@ts-ignore|@ts-expect-error"),
        dirs=TS_DIRS,
        exts=TS_EXTS,
        message="Fix the type error instead of suppressing it.",
    ),
    Check(
        name="TypeScript: eslint-disable",
        pattern=re.compile(r"eslint-disable"),
        dirs=TS_DIRS,
        exts=TS_EXTS,
        message="Fix the lint error instead of disabling the rule.",
    ),
    Check(
        name="TypeScript: @ts-nocheck",
        pattern=re.compile(r"@ts-nocheck"),
        dirs=TS_DIRS,
        exts=TS_EXTS,
        message="Whole-file type suppression — fix the type errors instead.",
    ),
    # ── TypeScript: type safety ───────────────────────────────────────────
    Check(
        name="TypeScript: as any (type escape)",
        pattern=re.compile(r"\bas\s+any\b"),
        dirs=TS_DIRS,
        exts=TS_EXTS,
        message="'as any' defeats TypeScript's type system. Use a proper type or generic.",
        # Exclude comments that happen to say "as any".
        exclude=re.compile(r"^\s*//|^\s*\*"),
    ),
    # ── TypeScript: swallowed errors ──────────────────────────────────────
    Check(
        name="TypeScript: .catch(() => null/undefined) (swallowed error)",
        pattern=re.compile(r"\.catch\(\s*\(\)\s*=>\s*(null|undefined|\{\s*\})"),
        dirs=TS_DIRS,
        exts=TS_EXTS,
        message="Promise error is silently swallowed. Log or propagate the error.",
    ),
    Check(
        name="TypeScript: non-null assertion (!) (unsafe)",
        # Match foo!. or foo![ — the TS non-null assertion operator.
        pattern=re.compile(r"\w![\.\[]"),
        dirs=TS_DIRS,
        exts=TS_EXTS,
        message="Non-null assertion will crash at runtime if value is null. Use ?? or handle the null case.",
        # Exclude comments.
        exclude=re.compile(r"^\s*//|^\s*\*"),
        # Exclude test files.
        exclude_path=re.compile(r"\.test\.|\.spec\."),
    ),
    Check(
        name="TypeScript: console.log in production code",
        pattern=re.compile(r"\bconsole\.log\b"),
        dirs=TS_DIRS,
        exts=TS_EXTS,
        message="Use a proper logger or console.error/warn for intentional output.",
        # Exclude test files.
        exclude_path=re.compile(r"\.test\.|\.spec\."),
    ),
    # ── Rust: panic-at-runtime markers ────────────────────────────────────
    Check(
        name="Rust: todo!() / unimplemented!()",
        pattern=re.compile(r"\b(todo|unimplemented)!\("),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Will panic at runtime. Implement or return an error.",
    ),
    # ── Rust: RNG & schema typing (AGENTS.md §0, §6) ──────────────────────
    Check(
        name="Rust: using fastrand instead of fast_rands",
        pattern=re.compile(r"\bfastrand::"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Use fast_rands for all non-cryptographic RNGs.",
    ),
    Check(
        name="Rust: serde_json::to_value(schemars::schema_for!(...))",
        pattern=re.compile(r"serde_json::to_value\s*\(\s*schemars::schema_for!"),
        dirs=RUST_DIRS,
        exts=RUST_EXTS,
        message="Use strongly-typed ToolSpec::from_schema::<T> or #[llm_tool] instead of ad-hoc serde_json::to_value(schemars::schema_for!(...)).",
    ),
    # ── Dart: lint suppression & UI anti-slop (M11.7) ─────────────────────
    Check(
        name="Dart: // ignore: lint suppression",
        pattern=re.compile(r"//\s*ignore(?:_for_file)?:"),
        dirs=DART_DIRS,
        exts=DART_EXTS,
        message="Fix the Dart analyzer warning instead of suppressing it.",
    ),
    Check(
        name="Dart UI Anti-Slop: SizedBox.shrink(child: ...) test-gaming stub",
        pattern=re.compile(r"SizedBox\.shrink\(\s*child:"),
        dirs=["tona/lib/"],
        exts=DART_EXTS,
        message="Never hide widgets inside SizedBox.shrink(child: ...) to fake test passes.",
    ),
    Check(
        name="Dart UI Anti-Slop: 0x0 zero-size widget test-gaming stub",
        pattern=re.compile(
            r"width:\s*0(?:\.0)?\s*,\s*height:\s*0|height:\s*0(?:\.0)?\s*,\s*child:"
        ),
        dirs=["tona/lib/"],
        exts=DART_EXTS,
        message="Never use 0x0 or height: 0 widget wrappers to hide controls from the user.",
    ),
    Check(
        name="Dart UI Anti-Slop: Opacity(opacity: 0.0) invisible widget stub",
        pattern=re.compile(r"Opacity\(\s*opacity:\s*0(?:\.0*)?(?![.0-9])"),
        dirs=["tona/lib/"],
        exts=DART_EXTS,
        message="Never wrap widgets in Opacity(opacity: 0.0) to hide them while keeping them in the widget tree.",
    ),
    Check(
        name="Dart UI Typography: fontSize < 10.0px",
        pattern=re.compile(
            r"fontSize:\s*(?:[^,\n)]*?\?\s*)?[0-9](?:\.[0-9]+)?\b|fontSize:\s*[^,\n)]*?:\s*[0-9](?:\.[0-9]+)?\b"
        ),
        dirs=["tona/lib/"],
        exts=DART_EXTS,
        message="All Studio UI text must use fontSize >= 10.0px for legibility.",
    ),
    # ── Python: bare except & source-inspection tests ─────────────────────
    Check(
        name="Python: bare except:",
        pattern=re.compile(r"^\s*except\s*:"),
        dirs=PYTHON_DIRS,
        exts=PYTHON_EXTS,
        message="Catch specific exceptions (e.g. OSError, ValueError) and log/handle them instead of bare except:.",
    ),
    Check(
        name="Python: inspect.getsource in tests",
        pattern=re.compile(r"\binspect\.[g]etsource\s*\("),
        dirs=PYTHON_DIRS,
        exts=PYTHON_EXTS,
        message="Test behavior (input -> output) rather than inspecting source text with inspect.getsource.",
    ),
    # ── Machine-specific paths & hostnames (AGENTS.md §0, §3) ─────────────
    Check(
        name="Machine-specific path or hostname literal",
        pattern=re.compile(
            r"/usr/local/[^/\s'\"]+/[h]ome/|/[U]sers/(?!runner/|builder/)[a-zA-Z0-9._-]+/|/[h]ome/(?!runner/|ubuntu/|user/)[a-zA-Z0-9._-]+/|[A-Za-z]:(?:\\{1,2}|/)[Uu]sers(?:\\{1,2}|/)|\.c\.[g]ooglers\.com"
        ),
        dirs=ALL_DIRS,
        exts=ALL_EXTS,
        message="Never hardcode developer-specific paths (/home/..., /Users/..., <drive>:\\Users\\..., /usr/local/.../home/...) or corporate workstation hostnames.",
        exclude_path=re.compile(r"lint_hygiene(?:_rust_md)?\.py$|^(?:qemu|\.agents)/"),
    ),
]


# ── Helpers ──────────────────────────────────────────────────────────────────


# Directories to skip entirely (third-party, build artifacts).
SKIP_DIRS = {
    "node_modules",
    "target",
    "build",
    "pkg",
    ".git",
    "dist",
    "out",
    ".dart_tool",
    "third_party",
    "wasm",
}


def source_files(
    dirs: list[str], exts: set[str], base_root: Path = REPO_ROOT
) -> list[Path]:
    """Collect all source files under `dirs` matching `exts`, anchored at `base_root`."""
    resolved_base = base_root.resolve()
    cwd_matches_base = Path.cwd().resolve() == resolved_base
    files: set[Path] = set()
    for d in dirs:
        d_path = Path(d)
        search_root = d_path if d_path.is_absolute() else (resolved_base / d_path)
        if not search_root.is_dir():
            continue
        for dirpath, dirnames, filenames in os.walk(search_root):
            dirnames[:] = sorted(sub for sub in dirnames if sub not in SKIP_DIRS)
            for filename in filenames:
                if "video_capture_ui_loop_" in filename:
                    continue
                full_path = Path(dirpath) / filename
                if full_path.suffix not in exts:
                    continue
                rel = (
                    full_path.relative_to(resolved_base)
                    if full_path.is_relative_to(resolved_base)
                    else full_path
                )
                if SKIP_DIRS.intersection(rel.parts):
                    continue
                files.add(rel if cwd_matches_base else full_path)
    return sorted(files)


def is_nolinted(lines: list[str], lineno: int) -> bool:
    """Check if the line above `lineno` (1-indexed) has a valid NOLINT: reason."""
    if lineno < 2:
        return False
    prev_line = lines[lineno - 2]  # lineno 1-indexed, list 0-indexed
    return bool(NOLINT_WITH_REASON.search(prev_line))


def is_comment_line(line: str, ext: str = "") -> bool:
    """Return True if `line` is a pure Rust/TS/Dart (`//`) or Python (`#`) comment line.

    A flagged token appearing inside a comment — explanatory prose, a doc
    comment, or (critically) a `// NOLINT: <reason>` / `# NOLINT: <reason>`
    justification that has to name the very construct it excuses — is never a
    real code violation. The pattern checks must therefore skip comment-only
    lines; otherwise the escape-hatch text (e.g. a NOLINT explaining why `.ok()`
    is fine) flags itself, making annotation self-defeating.
    """
    stripped = line.lstrip()
    return stripped.startswith("//") or (ext == ".py" and stripped.startswith("#"))


def within_assert_macro(lines: list[str], lineno: int) -> bool:
    """Return True if line `lineno` (1-indexed) is inside an assert macro's args.

    rustfmt frequently wraps a long `assert!(cond, "msg")` across several lines,
    moving a `.is_ok()/.is_err()` condition onto its own line and defeating the
    same-line `assert` exclude. Using a Result's `.is_ok()/.is_err()` as an
    assertion condition is idiomatic (the assert message surfaces the failure),
    so any such condition still inside the macro's parentheses is exempt,
    regardless of how rustfmt wrapped it.

    Walks backwards a bounded number of lines, accumulating parenthesis balance.
    A positive running balance means some `(` opened on an earlier line is still
    unclosed at the flagged line; if that opening line is an assert macro, the
    flagged line sits within its arguments.
    """
    max_scan = 8
    running = 0
    for i in range(lineno - 2, max(-1, lineno - 2 - max_scan), -1):
        text = lines[i]
        running += text.count("(") - text.count(")")
        if running > 0 and ASSERT_OPEN.search(text):
            return True
    return False


def attr_has_reason(lines: list[str], lineno: int) -> bool:
    """Return True if the attribute starting at `lineno` carries a non-empty reason=.

    `lineno` is 1-indexed and points at the `#[allow(` / `#[expect(` line. The
    attribute may span multiple lines, so we scan forward until it closes with
    `)]` (bounded to avoid runaway scans). A non-empty `reason = "..."` anywhere
    within the attribute makes it self-documenting, mirroring `// NOLINT: reason`.
    """
    max_scan = 20
    for i in range(lineno - 1, min(lineno - 1 + max_scan, len(lines))):
        line = lines[i]
        if REASON_ATTR.search(line):
            return True
        if ")]" in line:
            # Attribute closed without a reason.
            return False
    return False


def line_matches_any_check(line: str, checks: list[Check]) -> bool:
    """Return True if `line` would trigger any check pattern (ignoring excludes)."""
    for check in checks:
        if check.pattern.search(line):
            return True
    return False


# ── Check runners ────────────────────────────────────────────────────────────


def collect_nolint_locations() -> dict[tuple[Path, int], bool]:
    """Return `(path, lineno) -> consumed` map for all `// NOLINT: <reason>` comments."""
    nolint_locations: dict[tuple[Path, int], bool] = {}
    all_dirs_set = {d for check in CHECKS for d in check.dirs}
    all_exts_set = {e for check in CHECKS for e in check.exts}
    for path in source_files(list(all_dirs_set), all_exts_set):
        try:
            lines = path.read_text(errors="replace").splitlines()
        except OSError:
            continue
        for lineno, line in enumerate(lines, start=1):
            if NOLINT_WITH_REASON.search(line):
                nolint_locations[(path, lineno)] = False
    return nolint_locations


def mark_nolint_consumed(
    nolint_locations: dict[tuple[Path, int], bool], path: Path, lineno: int
) -> None:
    for candidate_line in (lineno, lineno - 1, lineno - 2):
        key = (path, candidate_line)
        if key in nolint_locations:
            nolint_locations[key] = True


def run_stale_nolint_check(nolint_locations: dict[tuple[Path, int], bool]) -> bool:
    """Fail if any `// NOLINT: ...` comment did not suppress any real hygiene check."""
    print("=== Stale NOLINT comments ===")
    stale: list[str] = []
    for (path, lineno), consumed in sorted(nolint_locations.items()):
        if not consumed:
            try:
                lines = path.read_text(errors="replace").splitlines()
                line_text = lines[lineno - 1].strip() if lineno <= len(lines) else "???"
            except OSError:
                line_text = "???"
            stale.append(f"  {path}:{lineno}: {line_text}")
    if stale:
        for s in stale:
            print(s)
        print("^^^ NOLINT comment doesn't suppress anything — remove it.")
        print("FAILED CHECK: Stale NOLINT comments")
        return True
    print("  ✓ clean")
    return False


def run_pattern_checks(nolint_locations: dict[tuple[Path, int], bool]) -> bool:
    """Run all pattern checks and mark consumed NOLINTs in `nolint_locations`."""
    failed = False
    for check in CHECKS:
        print(f"=== {check.name} ===")
        files = source_files(check.dirs, check.exts)
        for path in files:
            if check.exclude_path and check.exclude_path.search(str(path)):
                continue
            try:
                lines = path.read_text(errors="replace").splitlines()
            except OSError:
                continue
            for lineno, line in enumerate(lines, start=1):
                if not check.pattern.search(line):
                    continue
                if is_comment_line(line, path.suffix):
                    # Tokens inside a comment (prose, doc-comment, or a
                    # `// NOLINT: <reason>` that must name what it excuses) are
                    # never real code violations.
                    continue
                if check.exclude and check.exclude.search(line):
                    continue
                if check.exempt_in_assert and within_assert_macro(lines, lineno):
                    # Condition inside a multi-line assert macro (rustfmt-wrapped).
                    continue
                if check.self_document_reason and attr_has_reason(lines, lineno):
                    if is_nolinted(lines, lineno):
                        mark_nolint_consumed(nolint_locations, path, lineno)
                    check.suppressed.append(f"  {path}:{lineno}: {line.strip()}")
                    continue
                if check.allow_nolint and is_nolinted(lines, lineno):
                    mark_nolint_consumed(nolint_locations, path, lineno)
                    check.suppressed.append(f"  {path}:{lineno}: {line.strip()}")
                    continue
                check.hits.append(f"  {path}:{lineno}: {line.strip()}")
        if check.hits:
            for hit in check.hits:
                print(hit)
            print(f"^^^ {check.message}")
            if not check.informational:
                print(f"FAILED CHECK: {check.name}")
                failed = True
        else:
            print("  ✓ clean")
        if check.suppressed:
            for sup in check.suppressed:
                print(f"  ℹ  (suppressed) {sup.strip()}")

    return failed


def run_bare_nolint_check() -> bool:
    """Flag NOLINT comments that don't include a reason."""
    print("=== Bare NOLINT (missing reason) ===")
    hits: list[str] = []
    for path in source_files(ALL_DIRS, ALL_EXTS):
        if "generated_" in path.name:
            continue
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        for lineno, line in enumerate(content.splitlines(), start=1):
            if NOLINT_BARE.search(line):
                hits.append(f"  {path}:{lineno}: {line.strip()}")
    if hits:
        for hit in hits:
            print(hit)
        print("^^^ NOLINT must include a reason: // NOLINT: <why this is acceptable>")
        return True
    print("  ✓ clean")
    return False


def run_empty_catch_check(
    nolint_locations: dict[tuple[Path, int], bool] | None = None,
) -> bool:
    """Flag empty catch blocks in TypeScript.

    Detects patterns like:
        catch (err) {
        }
    where the body contains nothing meaningful.
    """
    print("=== TypeScript: empty catch blocks ===")
    hits: list[str] = []
    for path in source_files(TS_DIRS, TS_EXTS):
        try:
            lines = path.read_text(errors="replace").splitlines()
        except OSError:
            continue
        for i, line in enumerate(lines):
            stripped = line.strip()
            m = re.search(r"\bcatch\b.*\{", stripped)
            if not m:
                continue
            if is_nolinted(lines, i + 1):
                if nolint_locations is not None:
                    mark_nolint_consumed(nolint_locations, path, i + 1)
                continue
            # Single-line catch: if the closing brace is on the same line,
            # it's not an empty multi-line block — skip it.
            from_catch = stripped[m.start() :]
            brace_depth = from_catch.count("{") - from_catch.count("}")
            if brace_depth <= 0:
                continue
            # Scan forward for closing brace, check if body is empty.
            body_has_code = False
            found_close = False
            for j in range(i + 1, min(i + 10, len(lines))):
                body = lines[j].strip()
                if body == "}":
                    found_close = True
                    break
                if body and not body.startswith("//"):
                    body_has_code = True
                    break
            if found_close and not body_has_code:
                hits.append(f"  {path}:{i + 1}: {stripped}")
    if hits:
        for hit in hits:
            print(hit)
        print("^^^ Empty catch block — log or handle the error, don't swallow it.")
        return True
    print("  ✓ clean")
    return False


def run_dart_multiline_anti_slop_check() -> bool:
    """=== Dart UI Anti-Slop: Multi-line hidden widget stubs ==="""
    return check_dart_multiline_anti_slop(source_files)


def run_dart_tabular_figures_check() -> bool:
    """=== Dart UI Typography: TextStyle(...) FontFeature.tabularFigures() ==="""
    return check_dart_tabular_figures(source_files)


def run_dart_hairline_borders_check() -> bool:
    """=== Dart UI Borders: Border.all(...) & BorderSide(...) explicit hairline width ==="""
    return check_dart_hairline_borders(source_files)


def run_dart_buttons_dialogs_and_radii_check() -> bool:
    """=== Dart UI Controls: shrinkWrap buttons, bordered dialogs/menus & double radii ==="""
    return check_dart_buttons_dialogs_and_radii(source_files)


def run_dart_daylight_luminance_check() -> bool:
    """=== Dart UI Daylight Contrast: no legacy computeLuminance() > 0.5 / background > 0.4 ==="""
    return check_dart_daylight_luminance(source_files)


def run_dart_zero_latency_tap_check() -> bool:
    """=== Dart UI Gestures: TonaZeroLatencyTap (no dual onDoubleTap + onTap* arena delay) ==="""
    return check_dart_zero_latency_tap(source_files)


def run_long_file_check(base_root: Path = REPO_ROOT) -> bool:
    """Flag files exceeding MAX_FILE_LINES across code, docs, shaders, stdlib, scripts, and root."""
    print(f"=== Long files (>{MAX_FILE_LINES} lines) ===")
    resolved_base = base_root.resolve()
    cwd_matches_base = Path.cwd().resolve() == resolved_base
    candidates: set[Path] = set(
        source_files(
            ALL_DIRS + LONG_FILE_EXTRA_DIRS, LONG_FILE_EXTS, base_root=resolved_base
        )
    )
    if resolved_base.is_dir():
        for entry in sorted(resolved_base.iterdir()):
            if (
                entry.is_file()
                and entry.suffix in LONG_FILE_EXTS
                and not entry.name.startswith(".")
                and "video_capture_ui_loop_" not in entry.name
            ):
                candidates.add(
                    entry.relative_to(resolved_base) if cwd_matches_base else entry
                )

    long_files: list[tuple[Path, int]] = []
    for path in sorted(candidates):
        if "generated_" in path.name:
            continue
        disk_path = path if path.is_absolute() else (resolved_base / path)
        try:
            line_count = sum(1 for _ in disk_path.open(errors="replace"))
        except OSError:
            continue
        if line_count > MAX_FILE_LINES:
            display_path = (
                disk_path.relative_to(resolved_base)
                if disk_path.is_relative_to(resolved_base)
                else path
            )
            long_files.append((display_path, line_count))

    if long_files:
        long_files.sort(key=lambda x: (-x[1], str(x[0])))
        for path, count in long_files:
            print(f"  ⚠  {path} ({count} lines)")
        print(
            "^^^ Long file detected. Should be refactored to be modular "
            "and testable (with good testing) and a good folder structure."
        )
        return True

    print("  ✓ clean")
    return False


# ── Main ─────────────────────────────────────────────────────────────────────


def _check_snippet_hits(snippet: str) -> list[str]:
    """Return check names that flag any non-exempt line in a synthetic .rs snippet."""
    lines = snippet.splitlines()
    triggered: list[str] = []
    for check in CHECKS:
        if ".rs" not in check.exts:
            continue
        for lineno, line in enumerate(lines, start=1):
            if not check.pattern.search(line):
                continue
            if is_comment_line(line, ".rs"):
                continue
            if check.exclude and check.exclude.search(line):
                continue
            if check.exempt_in_assert and within_assert_macro(lines, lineno):
                continue
            if check.self_document_reason and attr_has_reason(lines, lineno):
                continue
            if check.allow_nolint and is_nolinted(lines, lineno):
                continue
            triggered.append(check.name)
            break
    if scan_empty_err_arm_lines(lines, is_nolinted):
        triggered.append("Rust: Err(_ident) => {} (empty error match arm)")
    if scan_and_let_ok_lines(lines, is_nolinted):
        triggered.append("Rust: && let Ok(...) (silent fallible Result drop)")
    if scan_prod_json_object_lines(lines, is_nolinted):
        triggered.append(
            "Rust: production serde_json::json!({ ... }) untyped object literal"
        )
    for _ln, category, _txt in scan_rust_attr_and_skip_guard_lines(lines):
        triggered.append(f"Rust attr/skip: {category}")
    return triggered


def _run_cwd_and_long_file_self_test() -> int:
    """Gate R self-test for CWD portability (`target/hygiene_cwd_selftest`) and expanded long-file checks."""
    selftest_dir = REPO_ROOT / "target" / "hygiene_cwd_selftest"
    shutil.rmtree(selftest_dir, ignore_errors=True)
    orig_cwd = Path.cwd()
    try:
        selftest_dir.mkdir(parents=True, exist_ok=True)
        bad_machine_path = "/" + "usr/local/corp/" + "home/alice/external_workspace"
        (selftest_dir / "external_bad.md").write_text(
            f"- External leak: {bad_machine_path}\n", encoding="utf-8"
        )
        with contextlib.redirect_stdout(io.StringIO()):
            explicit_bad = run_markdown_machine_path_check(selftest_dir)
        if not explicit_bad:
            print(
                "❌ CWD self-test expected synthetic external_bad.md to fail when scanned directly"
            )
            return 1

        os.chdir(selftest_dir)
        with contextlib.redirect_stdout(io.StringIO()):
            repo_md_failed = run_markdown_machine_path_check()
        if repo_md_failed:
            print(
                "❌ CWD self-test failed: run_markdown_machine_path_check() scanned external CWD instead of REPO_ROOT"
            )
            return 1
        repo_rs_files = source_files(RUST_DIRS, RUST_EXTS)
        if len(repo_rs_files) <= 100:
            print(
                f"❌ CWD self-test expected > 100 repo .rs files from external CWD, got {len(repo_rs_files)}"
            )
            return 1

        synth_root = selftest_dir / "synthetic_repo"
        for rel_file, lines_count in (
            ("TODO.md", 20),
            ("docs/guide.md", 20),
            ("assets/shader.wgsl", 20),
            ("crates/tonalang/stdlib/pluck.tona", 20),
            ("scripts/helper.sh", 20),
            ("third_party/vendored_long.md", MAX_FILE_LINES + 50),
        ):
            target = synth_root / rel_file
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text("line\n" * lines_count, encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()):
            clean_long = run_long_file_check(base_root=synth_root)
        if clean_long:
            print(
                "❌ Long-file self-test unexpectedly flagged <=1199 files or third_party/"
            )
            return 1
        (synth_root / "docs" / "guide.md").write_text(
            "line\n" * (MAX_FILE_LINES + 1), encoding="utf-8"
        )
        with contextlib.redirect_stdout(io.StringIO()):
            over_limit_long = run_long_file_check(base_root=synth_root)
        if not over_limit_long:
            print("❌ Long-file self-test failed to flag 1200-line docs/guide.md")
            return 1
        return 0
    finally:
        os.chdir(orig_cwd)
        shutil.rmtree(selftest_dir, ignore_errors=True)


def run_self_test() -> int:
    """Gate R self-test verifying banned Rust/Dart/Markdown patterns fail and clean code passes."""
    info_rust = [
        c.name for c in CHECKS if c.name.startswith("Rust") and c.informational
    ]
    if info_rust:
        print(
            f"❌ Self-test expected all Rust checks to be blocking, found informational: {info_rust}"
        )
        return 1
    must_fail = [
        ('#![allow(dead_code, reason = "no excuse")]\n', "module-level"),
        ('#![expect(unused_must_use, reason = "no excuse")]\n', "module-level"),
        ("#![cfg_attr(test, allow(dead_code))]\n", "module-level"),
        ('#[allow(unused_imports, reason = "banned at all scopes")]\n', "#[allow"),
        ('#[cfg_attr(not(feature = "std"), allow(unused_mut))]\n', "#[allow"),
        (
            '#[cfg_attr(all(unix, target_pointer_width = "64"), allow(dead_code))]\n',
            "#[allow",
        ),
        ("#[inline] #[allow(dead_code)]\nfn f() {}\n", "#[allow"),
        ("// " + "NOLINT: attempted bypass\n#[allow(dead_code)]\n", "#[allow"),
        (
            '#[cfg_attr(all(), expect(clippy::too_many_lines, reason = "banned"))]\n',
            "non-suppressible",
        ),
        (
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        let Ok(_x) = setup() else {\n            return;\n        };\n    }\n}\n",
            "else { return; }",
        ),
        (
            '#[expect(clippy::too_many_arguments, reason = "banned")]\n',
            "non-suppressible",
        ),
        (
            '#[expect(\n    missing_docs,\n    reason = "banned"\n)]\n',
            "non-suppressible",
        ),
        ('#[expect(unsafe_code, reason = "banned")]\n', "non-suppressible"),
        ('#[path = "foo/bar.rs"]\nmod bar;\n', "#[path"),
        ("fn f() { let _ = fallible_io(); }\n", "let _ ="),
        ("fn f() { if let Ok(v) = fallible_io() { use_v(v); } }\n", "if let Ok"),
        ("fn f() -> String { parse_cfg().unwrap_or_default() }\n", "unwrap_or_default"),
        ("fn f() -> Option<u32> { parse_num().ok() }\n", ".ok()"),
        ("fn f() { let flag = compute().is_ok(); }\n", ".is_ok()"),
        ("fn f() -> Result<(), String> { run().map_err(|_| String::new()) }\n", "|_|"),
        ("fn f() { match run() { Ok(v) => use_v(v), Err(_) => {} } }\n", "Err(_)"),
        (
            "fn f() { match run() { Ok(v) => use_v(v), Err(_err) => {} } }\n",
            "Err(_ident)",
        ),
        (
            "fn f(p: &str) { if p.len() > 1 && let Ok(b) = std::fs::read(p) { use_b(b); } }\n",
            "&& let Ok",
        ),
        (
            'pub fn h() -> String { serde_json::json!({ "ok": true }).to_string() }\n',
            "serde_json::json!",
        ),
        (
            "fn f() { if let Err(lex_err) = lex() {\n    std::hint::black_box(&lex_err);\n} }\n",
            "black_box(err)",
        ),
        (
            "fn f() { match run() { Ok(v) => use_v(v), Err(x) => core::hint::black_box(x) } }\n",
            "black_box(err)",
        ),
        ("fn f() -> usize { count().unwrap_or(0) }\n", "unwrap_or(())"),
        (
            'const BAD_DEV_PATH: &str = "' + "/Users/alice/work/src/lib.rs" + '";\n',
            "Machine-specific path",
        ),
        (
            'const BAD_WIN_PATH: &str = r"'
            + "C:"
            + "\\"
            + "Users"
            + "\\"
            + "alice"
            + "\\"
            + 'src";\n',
            "Machine-specific path",
        ),
        (
            'const BAD_WIN_FWD: &str = "' + "D:" + "/users/alice/work/lib.rs" + '";\n',
            "Machine-specific path",
        ),
    ]
    for snippet, expected_substr in must_fail:
        hits = _check_snippet_hits(snippet)
        if not any(expected_substr in h for h in hits):
            print(
                f"❌ Self-test expected '{expected_substr}' failure on:\n{snippet}got: {hits}"
            )
            return 1

    must_pass = (
        '/// Doc comment mentioning #[allow(foo)], too_many_arguments, and #[path = "x.rs"].\n'
        "// " + "NOLINT: bounds checked on preceding line\n"
        '#[expect(clippy::cast_possible_truncation, reason = "clamped to u8 range")]\n'
        "fn clean_assertion(src: &str, res: Result<u32, String>, slice: &[u8], samples: &[f32]) {\n"
        '    assert!(!src.contains("#[allow") && !src.contains("clippy::too_many_arguments"));\n'
        '    assert!(!src.contains("#[path"));\n'
        "    assert!(res.is_ok());\n"
        '    assert!(\n        res.is_ok(),\n        "multi-line assert is exempt"\n    );\n'
        "    if let Ok(elem) = slice.get(0) { let _used = elem; }\n"
        '    if let Err(err) = res { eprintln!("explicit error branch: {err}"); }\n'
        "    let output = samples.len();\n"
        "    std::hint::black_box(&output);\n"
        "    std::hint::black_box(samples);\n"
        '    let _ci_fixture = "' + "/Users/builder/work/tona/src/lib.rs" + '";\n'
        "}\n"
    )
    unexpected = _check_snippet_hits(must_pass)
    if unexpected:
        print(f"❌ Self-test unexpected hits on clean snippet: {unexpected}")
        return 1

    from lint_hygiene_orphans import (
        run_orphan_dart_self_test,
        run_orphan_rs_self_test,
    )

    if run_rust_md_hygiene_self_test() != 0:
        return 1
    if _run_cwd_and_long_file_self_test() != 0:
        return 1
    if run_orphan_rs_self_test() != 0:
        return 1
    if run_orphan_dart_self_test() != 0:
        return 1
    if run_dart_zero_latency_tap_self_test() != 0:
        return 1
    if run_dart_bare_dynamic_self_test() != 0:
        return 1
    if run_tona_formatting_self_test(SCRIPT_REPO_ROOT) != 0:
        return 1

    print(
        "✅ lint_hygiene.py Gate R self-test passed "
        "(21 Rust red cases + 3 Markdown path red cases + CWD/long-file red/green cases + 5 orphan .rs red cases + 3 orphan .dart red cases + 3 Dart tap red cases + 9 Dart bare dynamic red cases caught, clean tree green)"
    )
    return 0


def main() -> int:
    os.chdir(REPO_ROOT)
    if "--self-test" in sys.argv[1:]:
        os.chdir(SCRIPT_REPO_ROOT)
        return run_self_test()

    from check_no_studio_mocks import run_studio_mock_checks
    from lint_hygiene_orphans import run_orphan_dart_check, run_orphan_rs_check

    is_tona_root = REPO_ROOT == SCRIPT_REPO_ROOT
    no_cargo = "--no-cargo" in sys.argv[1:]
    no_ts = "--no-ts" in sys.argv[1:]
    if "--ts-only" in sys.argv[1:]:
        failed = (
            check_worker_js_codegen()
            or check_web_embedding_js_codegen()
            or check_sdk_worklet_codegen()
        )
        print(
            "\n❌ Hygiene check failed — see above"
            if failed
            else "\n✅ All hygiene checks passed"
        )
        return 1 if failed else 0
    nolint_locations = collect_nolint_locations()

    def nolint_checker(lines: list[str], lineno: int) -> bool:
        if not is_nolinted(lines, lineno):
            return False
        for cand_path, cand_line in list(nolint_locations):
            if cand_line in (lineno, lineno - 1, lineno - 2):
                try:
                    if cand_path.read_text(errors="replace").splitlines() == lines:
                        mark_nolint_consumed(nolint_locations, cand_path, lineno)
                except OSError:
                    continue
        return True

    failed = run_pattern_checks(nolint_locations)
    failed = run_rust_attr_and_skip_guard_check(source_files, nolint_checker) or failed
    failed = run_rust_empty_err_arm_check(source_files, nolint_checker) or failed
    failed = run_rust_and_let_ok_check(source_files, nolint_checker) or failed
    failed = (
        run_rust_prod_json_macro_check(source_files, nolint_checker, REPO_ROOT)
        or failed
    )
    failed = run_markdown_machine_path_check(REPO_ROOT) or failed
    failed = run_orphan_rs_check(REPO_ROOT) or failed
    if is_tona_root:
        failed = run_orphan_dart_check(REPO_ROOT) or failed
    failed = run_bare_nolint_check() or failed
    failed = run_empty_catch_check(nolint_locations) or failed
    failed = run_stale_nolint_check(nolint_locations) or failed
    if is_tona_root:
        failed = run_dart_multiline_anti_slop_check() or failed
        failed = run_dart_tabular_figures_check() or failed
        failed = run_dart_hairline_borders_check() or failed
        failed = run_dart_buttons_dialogs_and_radii_check() or failed
        failed = run_dart_daylight_luminance_check() or failed
        failed = run_dart_zero_latency_tap_check() or failed
        failed = check_dart_bare_dynamic(source_files) or failed
    failed = run_long_file_check(base_root=REPO_ROOT) or failed
    if is_tona_root:
        failed = check_tona_formatting(base_root=REPO_ROOT) or failed
        failed = run_studio_mock_checks() or failed
        failed = check_examples_catalog_codegen() or failed
        if not no_cargo:
            failed = check_dart_protocol_codegen() or failed
            failed = check_reference_docs_codegen() or failed
            if not no_ts:
                failed = check_worker_js_codegen() or failed
                failed = check_web_embedding_js_codegen() or failed
                failed = check_sdk_worklet_codegen() or failed

    print()
    if failed:
        print("❌ Hygiene check failed — see above")
        return 1
    print("✅ All hygiene checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
