#!/usr/bin/env python3
"""Static anti-mock and Single-Source-of-Truth (SSOT) gate for Tona Studio (`Track AZ.1`).

Scans production Rust (`crates/tonband/src/`, `crates/tonalang/src/`,
`crates/tona-video/src/`) and Flutter (`tona/lib/`) source
files and fails with exit code 1 if any prohibited mock literal, synthetic PRNG
waveform fallback, non-cryptographic hash substitute, hardcoded 3-clip template
builder, or no-op studio callback is present.

Run directly:
  `python3 scripts/check_no_studio_mocks.py`
  `python3 scripts/check_no_studio_mocks.py --self-test`
"""

from __future__ import annotations

import re
import sys
from dataclasses import dataclass
from pathlib import Path

PROD_SCAN_DIRS: tuple[str, ...] = (
    "crates/tonband/src",
    "crates/tonalang/src",
    "crates/tona-video/src",
    "tona/lib",
)

TEST_FAKE_GOLDEN_COMPARATOR_RE: re.Pattern[str] = re.compile(
    r"\b_TolerantGoldenFileComparator\b|writeAsBytesSync\(\s*imageBytes"
)

SCAN_EXTS: frozenset[str] = frozenset({".rs", ".dart"})


@dataclass(frozen=True)
class MockRule:
    """A single anti-mock static check rule."""

    name: str
    pattern: re.Pattern[str]
    remediation: str
    exts: frozenset[str] = SCAN_EXTS


RULES: tuple[MockRule, ...] = (
    MockRule(
        name="Hardcoded merge-conflict / VST / style-mutation / comment-pin demo literals",
        pattern=re.compile(
            r"cutoff:\s*(?:420|1680)\.hz"
            r"|FabFilter Pro-Q 3"
            r"|tracks/lead\.tona:\s*\+3 lines"
            r"|pin_alexg_sub|pin_marias_lead|pin_liamk_kick"
            r"|sha256:live_preset|sha256:vstem24"
        ),
        remediation=(
            "Bind UI and FFI state to real TonaJjRepo conflicts, RemoteHostSession descriptors, "
            "AgentBootstrapper AST diffs, and RFC 6234 SHA-256 digests instead of demo literals."
        ),
    ),
    MockRule(
        name="Synthetic PRNG waveform fallback or ad-hoc XOR hash substitute",
        pattern=re.compile(
            r"\bgenerateDeterministicPeaks\b"
            r"|lanes\[i\s*&\s*7\]\s*\^"
            r"|0x9E3779B9\b"
            r"|\b_deterministicBreakbeatPeaks\b|1103515245|2166136261"
        ),
        remediation=(
            "Use real decoded MipmapWaveformPyramid buckets over FFI/HTTP and "
            "standard RFC 6234 SHA-256 (crypto.sha256 / sha2::Sha256)."
        ),
    ),
    MockRule(
        name="Hardcoded 3-clip arrangement template or [0.25, 0.78, 0.42, 0.88] automation curve",
        pattern=re.compile(
            r"\bbuild_default_clips_for_track\b"
            r"|\b_buildInitialClipsForTrack\b"
            r"|\bdefault_pts\s*\("
            r"|Offset\(\s*0\.35\s*,\s*0\.78\s*\)"
            r"|\(\s*0\.25\s*,\s*0\.78\s*,\s*0\.42\s*,\s*0\.88\s*\)"
        ),
        remediation=(
            "Derive arrangement clips and automation breakpoints solely from the compiled "
            "Tona AST, TonaDocumentLens, and CompiledGraph."
        ),
    ),
    MockRule(
        name="No-op widget callback or comment-only statement_to_sync",
        pattern=re.compile(
            r"\b(?:onChanged|onPressed|onTap)\s*:\s*\([^)]*\)\s*\{\s*\}"
            r'|statement_to_sync\s*=\s*Some\(\s*format!\(\s*"//'
        ),
        remediation=(
            "Wire every interactive studio control to a real TonaStudioController / "
            "StudioDomainEvent mutation that evaluates into the Tona AST."
        ),
    ),
)

TEST_MOD_BOUNDARY = re.compile(r"^\s*#\[\s*cfg\s*\(\s*test\s*\)\s*\]")


def strip_rust_inline_test_module(lines: list[str], is_rust: bool) -> list[str]:
    """Return production lines before any trailing `#[cfg(test)]` module in Rust files."""
    if not is_rust:
        return lines
    prod_lines: list[str] = []
    for line in lines:
        if TEST_MOD_BOUNDARY.match(line):
            break
        prod_lines.append(line)
    return prod_lines


def scan_text_for_mocks(
    text: str, virtual_path: str, ext: str = ".dart"
) -> list[tuple[str, str]]:
    """Scan `text` against all `RULES` and return `(rule_name, location_line)` hits."""
    raw_lines = text.splitlines()
    lines = strip_rust_inline_test_module(raw_lines, is_rust=(ext == ".rs"))
    violations: list[tuple[str, str]] = []
    for lineno, line in enumerate(lines, start=1):
        stripped = line.lstrip()
        if stripped.startswith("//"):
            continue
        for rule in RULES:
            if ext not in rule.exts:
                continue
            if rule.pattern.search(line):
                violations.append(
                    (rule.name, f"  {virtual_path}:{lineno}: {line.strip()}")
                )
    return violations


def collect_prod_files(repo_root: Path) -> list[Path]:
    """Collect all production `.rs` and `.dart` files under `PROD_SCAN_DIRS`."""
    files: list[Path] = []
    for rel_dir in PROD_SCAN_DIRS:
        base = repo_root / rel_dir
        if not base.is_dir():
            continue
        for path in base.rglob("*"):
            if not path.is_file() or path.suffix not in SCAN_EXTS:
                continue
            if path.name.endswith("_test.rs") or path.name == "tests.rs":
                continue
            files.append(path)
    return sorted(files)


def run_studio_mock_checks(repo_root: Path | None = None) -> bool:
    """Run all studio anti-mock checks across `PROD_SCAN_DIRS`.

    Returns True if any violation was found (failure), False when clean.
    """
    root = (
        repo_root if repo_root is not None else Path(__file__).resolve().parent.parent
    )
    files = collect_prod_files(root)
    hits_by_rule: dict[str, list[str]] = {r.name: [] for r in RULES}

    for path in files:
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        rel = str(path.relative_to(root)) if path.is_relative_to(root) else str(path)
        for rule_name, hit in scan_text_for_mocks(text, rel, path.suffix):
            hits_by_rule[rule_name].append(hit)

    failed = False
    for rule in RULES:
        print(f"=== Studio Anti-Mock Gate: {rule.name} ===")
        hits = hits_by_rule[rule.name]
        if hits:
            for hit in hits:
                print(hit)
            print(f"^^^ {rule.remediation}")
            print(f"FAILED CHECK: {rule.name}")
            failed = True
        else:
            print("  ✓ clean")

    print(
        "=== Studio Anti-Mock Gate: Unconditional golden comparator overwrite in tona/test ==="
    )
    test_dir = root / "tona/test"
    fake_golden_hits: list[str] = []
    if test_dir.is_dir():
        for tpath in sorted(test_dir.glob("*.dart")):
            try:
                ttext = tpath.read_text(encoding="utf-8", errors="replace")
            except OSError:
                continue
            if TEST_FAKE_GOLDEN_COMPARATOR_RE.search(ttext):
                rel = (
                    str(tpath.relative_to(root))
                    if tpath.is_relative_to(root)
                    else str(tpath)
                )
                fake_golden_hits.append(
                    f"  {rel}: unconditional writeAsBytesSync(imageBytes) + return true"
                )
    if fake_golden_hits:
        for h in fake_golden_hits:
            print(h)
        print("FAILED CHECK: Unconditional golden comparator overwrite in tona/test")
        failed = True
    else:
        print("  ✓ clean")
    return failed


def test_check_no_studio_mocks_gate_catches_synthetic_stubs_and_passes_clean_repo() -> (
    int
):
    """Verify positive-control synthetic mock snippets fail and the live repo passes."""
    synthetic_samples: tuple[tuple[str, str, str], ...] = (
        (
            "conflict_mock.dart",
            "final code = 'lead.set(cutoff: 420.hz)';",
            ".dart",
        ),
        (
            "prng_waveform.dart",
            "final peaks = SampleChopLens.generateDeterministicPeaks(path);",
            ".dart",
        ),
        (
            "template_clips.rs",
            "let clips = build_default_clips_for_track(id);",
            ".rs",
        ),
        (
            "noop_callback.dart",
            "IconButton(onPressed: () {}, icon: const SizedBox())",
            ".dart",
        ),
    )

    for fname, snippet, ext in synthetic_samples:
        hits = scan_text_for_mocks(snippet, fname, ext)
        if not hits:
            print(
                f"❌ Self-test failed: expected synthetic snippet {fname!r} to be flagged"
            )
            return 1

    clean_snippet = "final sha = GuiStreamDecoder.computePayloadSha256(bytes);\n"
    if scan_text_for_mocks(clean_snippet, "clean.dart", ".dart"):
        print("❌ Self-test failed: clean snippet was falsely flagged")
        return 1

    print(
        "✓ Positive-control synthetic mock detection verified (4/4 caught, 0 false positives)"
    )
    failed = run_studio_mock_checks()
    if failed:
        return 1
    print(
        "✅ test_check_no_studio_mocks_gate_catches_synthetic_stubs_and_passes_clean_repo PASSED"
    )
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return (
            test_check_no_studio_mocks_gate_catches_synthetic_stubs_and_passes_clean_repo()
        )
    if run_studio_mock_checks():
        print("\n❌ Studio anti-mock gate failed — see above")
        return 1
    print("\n✅ All studio anti-mock checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
