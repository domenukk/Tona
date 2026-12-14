#!/usr/bin/env python3
"""Canonical `<module>/mod.rs` multi-file module hierarchy check for workspace crates."""

from __future__ import annotations

import contextlib
import io
import os
import shutil
import sys
from pathlib import Path

EXEMPT_MODULE_STEMS = frozenset({"lib", "main", "mod", "build"})

SKIP_DIRS = frozenset(
    {
        "target",
        "third_party",
        ".git",
        "node_modules",
        "build",
        ".dart_tool",
        "dist",
        "out",
        "pkg",
        "wasm",
    }
)


def find_non_mod_rs_modules(repo_root: Path) -> list[Path]:
    """Return sorted absolute paths of `<stem>.rs` files in `crates/*/src/**` with a sibling `<stem>/` dir."""
    violations: list[Path] = []
    crates_dir = repo_root.resolve() / "crates"
    if not crates_dir.is_dir():
        return violations

    for crate_dir in sorted(crates_dir.iterdir()):
        if not crate_dir.is_dir() or crate_dir.name in SKIP_DIRS:
            continue
        src_dir = crate_dir / "src"
        if not src_dir.is_dir():
            continue
        for cur_root, dirnames, filenames in os.walk(src_dir):
            dirnames[:] = [d for d in sorted(dirnames) if d not in SKIP_DIRS]
            cur_path = Path(cur_root)
            dir_set = set(dirnames)
            for fname in sorted(filenames):
                if not fname.endswith(".rs"):
                    continue
                stem = fname[:-3]
                if stem in EXEMPT_MODULE_STEMS:
                    continue
                if stem in dir_set and (cur_path / stem).is_dir():
                    violations.append((cur_path / fname).resolve())

    return sorted(violations)


def run_canonical_mod_rs_check(repo_root: Path | None = None) -> bool:
    """Scan `crates/*/src/**/*.rs` and fail if any `<stem>.rs` coexists with `<stem>/`."""
    name = "Rust: canonical <module>/mod.rs multi-file hierarchy"
    print(f"=== {name} ===")
    root = (repo_root or Path(__file__).resolve().parent.parent).resolve()
    violations = find_non_mod_rs_modules(root)
    if not violations:
        print("  ✓ clean")
        return False

    for path in violations:
        rel = path.relative_to(root) if path.is_relative_to(root) else path
        sib_dir = rel.parent / rel.stem
        print(
            f"  {rel}:1: multi-file module coexists with sibling directory '{sib_dir}/' "
            f"— move '{rel}' to '{sib_dir}/mod.rs'"
        )
    print(
        "^^^ Use canonical `<module>/mod.rs` layout for all multi-file modules in `crates/*/src/`."
    )
    print(f"FAILED CHECK: {name}")
    return True


def run_canonical_mod_rs_self_test(repo_root: Path | None = None) -> int:
    """Gate R self-test verifying `foo.rs` + `foo/bar.rs` fails RED and `foo/mod.rs` + `foo/bar.rs` passes GREEN."""
    root = (repo_root or Path(__file__).resolve().parent.parent).resolve()
    scratch = root / "target" / "lint_canonical_mod_rs_selftest"
    shutil.rmtree(scratch, ignore_errors=True)
    try:
        synth_src = scratch / "crates" / "synth" / "src"
        (synth_src / "foo").mkdir(parents=True)
        (synth_src / "lib").mkdir(parents=True)
        (synth_src / "bin" / "main").mkdir(parents=True)

        (synth_src / "lib.rs").write_text("pub mod foo;\n", encoding="utf-8")
        (synth_src / "foo.rs").write_text("pub mod bar;\n", encoding="utf-8")
        (synth_src / "foo" / "bar.rs").write_text("pub fn osc() {}\n", encoding="utf-8")
        (synth_src / "bin" / "main.rs").write_text("fn main() {}\n", encoding="utf-8")

        red_hits = find_non_mod_rs_modules(scratch)
        expected_red = [(synth_src / "foo.rs").resolve()]
        if red_hits != expected_red:
            print(
                f"❌ Canonical mod.rs self-test RED mismatch: expected {expected_red}, got {red_hits}"
            )
            return 1

        red_buf = io.StringIO()
        with contextlib.redirect_stdout(red_buf):
            red_failed = run_canonical_mod_rs_check(scratch)
        if not red_failed or "crates/synth/src/foo.rs" not in red_buf.getvalue():
            print(
                "❌ Canonical mod.rs self-test expected run_canonical_mod_rs_check() to fail RED on foo.rs + foo/bar.rs"
            )
            return 1

        (synth_src / "foo.rs").rename(synth_src / "foo" / "mod.rs")
        green_hits = find_non_mod_rs_modules(scratch)
        if green_hits:
            print(
                f"❌ Canonical mod.rs self-test GREEN unexpectedly flagged {green_hits}"
            )
            return 1

        with contextlib.redirect_stdout(io.StringIO()):
            green_failed = run_canonical_mod_rs_check(scratch)
        if green_failed:
            print(
                "❌ Canonical mod.rs self-test expected foo/mod.rs + foo/bar.rs to pass GREEN"
            )
            return 1

        return 0
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def main() -> int:
    if "--self-test" in sys.argv[1:]:
        rc = run_canonical_mod_rs_self_test()
        if rc == 0:
            print("✅ lint_hygiene_mod_rs.py Gate R self-test passed")
        return rc
    return 1 if run_canonical_mod_rs_check() else 0


if __name__ == "__main__":
    sys.exit(main())
