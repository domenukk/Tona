#!/usr/bin/env python3
"""Canonical `.tona` formatting gate invoked by `scripts/lint_hygiene.py`."""

from __future__ import annotations

import contextlib
import io
import os
import shutil
import subprocess
from pathlib import Path
from typing import Final

TONA_CANONICAL_DIRS: Final[tuple[str, ...]] = (
    "crates/tonalang/stdlib",
    "crates/tonalang/examples",
    "examples",
)


def resolve_tona_fmt_binary(repo_root: Path) -> Path | None:
    """Return a prebuilt `tona-fmt` binary under `CARGO_TARGET_DIR` or `target/{release,debug}`."""
    exe_name = "tona-fmt.exe" if os.name == "nt" else "tona-fmt"
    target_roots: list[Path] = []
    env_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
    if env_target:
        target_roots.append(Path(env_target))
    target_roots.append(repo_root / "target")

    for target_root in target_roots:
        for profile in ("release", "debug"):
            candidate = target_root / profile / exe_name
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return candidate
    return None


def check_tona_formatting(
    base_root: Path | None = None,
    tona_fmt_bin: Path | None = None,
) -> bool:
    """Verify canonical `tona-fmt --check` across stdlib and example `.tona` directories.

    Returns `True` if formatting drift or an execution error occurred, `False` when clean
    (or when no prebuilt `tona-fmt` binary exists yet).
    """
    print("=== Tona canonical formatting (`tona-fmt --check`) ===")
    repo_root = (base_root or Path(__file__).resolve().parent.parent).resolve()
    bin_path = tona_fmt_bin or resolve_tona_fmt_binary(repo_root)
    if bin_path is None:
        print("  ℹ  skipped (prebuilt target/{release,debug}/tona-fmt not found)")
        return False

    existing_dirs = [
        str(repo_root / rel)
        for rel in TONA_CANONICAL_DIRS
        if (repo_root / rel).is_dir()
    ]
    if not existing_dirs:
        print("  ✓ clean (no canonical .tona directories)")
        return False

    try:
        res = subprocess.run(
            [str(bin_path), "--check", *existing_dirs],
            cwd=repo_root,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
        )
    except OSError as err:
        print(f"  ⚠  Failed to execute {bin_path}: {err}")
        return True

    if res.returncode != 0:
        if res.stderr:
            print(res.stderr.strip())
        elif res.stdout:
            print(res.stdout.strip())
        print(
            "^^^ Unformatted .tona files detected. Run `just fmt-tona` to format canonically."
        )
        return True

    print("  ✓ clean")
    return False


def run_tona_formatting_self_test(repo_root: Path) -> int:
    """Gate R self-test for `check_tona_formatting()` when a prebuilt `tona-fmt` exists."""
    bin_path = resolve_tona_fmt_binary(repo_root)
    if bin_path is None:
        return 0

    selftest_dir = repo_root / "target" / "hygiene_tona_fmt_selftest"
    shutil.rmtree(selftest_dir, ignore_errors=True)
    try:
        sample_dir = selftest_dir / "examples"
        sample_dir.mkdir(parents=True, exist_ok=True)
        sample_file = sample_dir / "gate_r_probe.tona"

        # Red case: 4-argument call collapsed on one line must fail `tona-fmt --check`.
        sample_file.write_text(
            "bpm: 120\n\nkick = Drum(#kick, punch: 0.85, decay: 220ms, tone: 0.4)\n",
            encoding="utf-8",
        )
        with contextlib.redirect_stdout(io.StringIO()):
            red_failed = check_tona_formatting(
                base_root=selftest_dir, tona_fmt_bin=bin_path
            )
        if not red_failed:
            print(
                "❌ tona-fmt self-test expected unformatted 4-arg call to fail check_tona_formatting"
            )
            return 1

        # Green case: canonical struct-style 4-argument call with trailing comma must pass.
        sample_file.write_text(
            "bpm: 120\n\nkick = Drum(\n    #kick,\n    punch: 0.85,\n    decay: 220ms,\n    tone: 0.4,\n)\n",
            encoding="utf-8",
        )
        with contextlib.redirect_stdout(io.StringIO()):
            green_failed = check_tona_formatting(
                base_root=selftest_dir, tona_fmt_bin=bin_path
            )
        if green_failed:
            print(
                "❌ tona-fmt self-test expected canonical struct-style 4-arg call to pass check_tona_formatting"
            )
            return 1
        return 0
    finally:
        shutil.rmtree(selftest_dir, ignore_errors=True)
