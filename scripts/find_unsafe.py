#!/usr/bin/env python3
"""Audit Rust `unsafe` occurrences and enforce `// SAFETY:` / `# Safety` documentation."""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import sys

UNSAFE_SITE_RE = re.compile(
    r"\bunsafe\s*(?:\{|\bimpl\b|\bextern(?:\s+\"[^\"]*\")?\s*\{)"
    r"|\b(?:pub(?:\([^)]*\))?\s+)?(?:const\s+|async\s+)?unsafe\s+(?:extern\s+(?:\"[^\"]*\"\s+)?)?(?:fn|trait)\s+[A-Za-z_]"
    r"|#\[\s*unsafe\s*\("
)
GLOBAL_ALLOC_METHOD_RE = re.compile(
    r"^\s*unsafe\s+fn\s+(?:alloc|alloc_zeroed|dealloc|realloc)\s*\(\s*&self\b"
)
SAFETY_COMMENT_RE = re.compile(
    r"//.*\b(?:SAFETY|Safety):\s*\S|///.*#\s*Safety\b|//!\s*#\s*Safety\b|\bdoc\s*=\s*#\s*safety_comment\b"
)
SKIP_DIRS = frozenset({"target", ".git", "node_modules", "third_party"})


def _strip_rust_strings_and_comments(line: str) -> str:
    """Strip line comments (`//`) and double-quoted string literals before matching `unsafe`."""
    out: list[str] = []
    idx = 0
    in_str = False
    n = len(line)
    while idx < n:
        ch = line[idx]
        if in_str:
            if ch == "\\" and idx + 1 < n:
                idx += 2
                continue
            if ch == '"':
                in_str = False
            idx += 1
            continue
        if ch == "/" and idx + 1 < n and line[idx + 1] == "/":
            break
        if ch == '"':
            in_str = True
            idx += 1
            continue
        out.append(ch)
        idx += 1
    return "".join(out)


def has_safety_documentation(lines: list[str], line_idx: int) -> bool:
    """Return True if `lines[line_idx]` or an adjacent preceding comment/doc has `SAFETY:` / `# Safety`."""
    if SAFETY_COMMENT_RE.search(lines[line_idx]):
        return True
    j = line_idx - 1
    while j >= 0 and line_idx - j <= 48:
        prev = lines[j].strip()
        if SAFETY_COMMENT_RE.search(prev):
            return True
        if (
            prev == ""
            or prev.startswith("//")
            or prev.startswith("#[")
            or prev.startswith("/*")
            or prev.startswith("*")
        ):
            j -= 1
            continue
        prev_code = _strip_rust_strings_and_comments(prev).rstrip()
        if not prev_code.endswith((";", "{", "}")) and not UNSAFE_SITE_RE.search(
            prev_code
        ):
            j -= 1
            continue
        break
    return False


def scan_file(filepath: Path, *, ignore_safe: bool) -> tuple[int, list[str]]:
    """Return `(total_unsafe_sites, undocumented_locations)` for `filepath`."""
    try:
        lines = filepath.read_text(encoding="utf-8").splitlines()
    except OSError as err:
        print(f"Error reading {filepath}: {err}", file=sys.stderr)
        return 0, [f"{filepath}:0: <unreadable: {err}>"]

    total = 0
    undocumented: list[str] = []
    for idx, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("//") or stripped.startswith("*"):
            continue
        code = _strip_rust_strings_and_comments(line)
        if not UNSAFE_SITE_RE.search(code) or GLOBAL_ALLOC_METHOD_RE.match(code):
            continue
        total += 1
        documented = has_safety_documentation(lines, idx)
        loc = f"{filepath}:{idx + 1}: {stripped}"
        if not documented:
            undocumented.append(loc)
            print(loc)
        elif not ignore_safe:
            print(f"[SAFE-COMMENTED] {loc}")
    return total, undocumented


def scan_paths(paths: list[str], *, ignore_safe: bool) -> int:
    """Scan all `.rs` files in `paths`; return `0` when all `unsafe` sites are documented, `1` otherwise."""
    total_sites = 0
    all_undocumented: list[str] = []
    missing_paths = False

    for raw_target in paths:
        target = Path(raw_target)
        if target.is_file():
            cnt, undoc = scan_file(target, ignore_safe=ignore_safe)
            total_sites += cnt
            all_undocumented.extend(undoc)
        elif target.is_dir():
            for dirpath, dirnames, filenames in os.walk(target):
                dirnames[:] = sorted(
                    d
                    for d in dirnames
                    if d not in SKIP_DIRS and not d.startswith("target_")
                )
                for filename in sorted(filenames):
                    if not filename.endswith(".rs"):
                        continue
                    cnt, undoc = scan_file(
                        Path(dirpath) / filename, ignore_safe=ignore_safe
                    )
                    total_sites += cnt
                    all_undocumented.extend(undoc)
        else:
            print(f"Error: Path '{raw_target}' not found.", file=sys.stderr)
            missing_paths = True

    if missing_paths:
        return 1
    if all_undocumented:
        print(
            f"ERROR: {len(all_undocumented)} of {total_sites} `unsafe` site(s) missing `// SAFETY:` or `# Safety`.",
            file=sys.stderr,
        )
        return 1
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit Rust `unsafe` sites and require `// SAFETY:` / `# Safety` comments."
    )
    parser.add_argument(
        "paths",
        nargs="*",
        help="Files or directories to scan (default: crates)",
    )
    parser.add_argument(
        "--ignore-safe",
        action="store_true",
        help="Suppress output for properly documented `unsafe` sites",
    )
    args = parser.parse_args(argv)
    target_paths: list[str] = list(args.paths)
    if not target_paths:
        for candidate in ("crates", "src", "tests"):
            if Path(candidate).exists():
                target_paths.append(candidate)
        if not target_paths:
            target_paths = ["."]
    return scan_paths(target_paths, ignore_safe=bool(args.ignore_safe))


if __name__ == "__main__":
    raise SystemExit(main())
