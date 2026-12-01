#!/usr/bin/env python3
"""Estimate DSP module source-to-test line ratios across `crates/tonband` and `crates/tonarack`."""

from __future__ import annotations

from pathlib import Path
import sys

REPO_ROOT = Path(__file__).resolve().parent.parent

MODULE_ROOTS: tuple[tuple[str, Path, Path], ...] = (
    (
        "crates/tonband/src/modules",
        REPO_ROOT / "crates" / "tonband" / "src" / "modules",
        REPO_ROOT / "crates" / "tonband" / "tests",
    ),
    (
        "crates/tonarack/src/modules",
        REPO_ROOT / "crates" / "tonarack" / "src" / "modules",
        REPO_ROOT / "crates" / "tonarack" / "tests",
    ),
)


def count_non_comment_lines(path: Path) -> int:
    if not path.is_file():
        return 0
    total = 0
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        stripped = line.strip()
        if stripped and not stripped.startswith("//"):
            total += 1
    return total


def count_tree_lines(target: Path) -> int:
    if target.is_file():
        return count_non_comment_lines(target)
    if target.is_dir():
        return sum(count_non_comment_lines(rs) for rs in sorted(target.rglob("*.rs")))
    return 0


def scan_module_root(label: str, src_dir: Path, tests_root: Path) -> int:
    if not src_dir.is_dir():
        print(f"Error: directory not found: {src_dir}", file=sys.stderr)
        return -1

    print(f"\nScanning {label}...")
    print(f"{'Module':<30} | {'Src Lines':<10} | {'Test Lines':<10} | {'Ratio':<10}")
    print("-" * 70)

    rows: list[tuple[str, int, int, float]] = []
    for entry in sorted(src_dir.iterdir()):
        if entry.name == "mod.rs":
            continue
        if entry.is_file() and entry.suffix == ".rs":
            module_name = entry.stem
        elif entry.is_dir() and (entry / "mod.rs").is_file():
            module_name = entry.name
        else:
            continue

        src_count = count_tree_lines(entry)
        candidates = (
            tests_root / "modules" / f"{module_name}.rs",
            tests_root / f"{module_name}_test.rs",
            tests_root / f"verify_{module_name}.rs",
        )
        test_count = sum(count_non_comment_lines(c) for c in candidates)
        ratio = test_count / src_count if src_count > 0 else 0.0
        rows.append((module_name, src_count, test_count, ratio))

    rows.sort(key=lambda item: (item[3], item[0]))
    for mod_name, s_cnt, t_cnt, ratio in rows:
        print(f"{mod_name:<30} | {s_cnt:<10} | {t_cnt:<10} | {ratio:.2f}")
    return len(rows)


def main() -> int:
    total_modules = 0
    for label, src_dir, tests_root in MODULE_ROOTS:
        scanned = scan_module_root(label, src_dir, tests_root)
        if scanned < 0:
            return 1
        total_modules += scanned
    if total_modules == 0:
        print("Error: 0 modules discovered.", file=sys.stderr)
        return 1
    print(f"\nScanned {total_modules} modules total.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
