#!/usr/bin/env python3
"""Canonical `.tona` formatting gate invoked by `scripts/lint_hygiene.py`."""

from __future__ import annotations

import contextlib
import io
import os
import shutil
import subprocess
import sys
import textwrap
from pathlib import Path
from typing import Final

TONA_CANONICAL_DIRS: Final[tuple[str, ...]] = (
    "crates/tonalang/stdlib",
    "crates/tonalang/examples",
    "examples",
)

# `SPEC.md` §18 Rule 2 / `call_layout.rs`: calls with >= 2 arguments exceeding 100 columns expand
# to struct-style multiline layout with a trailing comma.
SELFTEST_UNFORMATTED_CALL: Final[str] = textwrap.dedent("""\
    bpm: 120

    kick = Drum(#kick, punch: 0.85, decay: 220ms, tone: 0.4, drive: 0.25, click: 0.3, sub: 0.45, gain: -2db, pan: -0.1)
    """)
SELFTEST_CANONICAL_CALL: Final[str] = textwrap.dedent("""\
    bpm: 120

    kick = Drum(
        #kick,
        punch: 0.85,
        decay: 220ms,
        tone: 0.4,
        drive: 0.25,
        click: 0.3,
        sub: 0.45,
        gain: -2db,
        pan: -0.1,
    )
    """)


def resolve_tona_fmt_binary(repo_root: Path) -> Path | None:
    """Return a prebuilt `tona-fmt` binary under `CARGO_TARGET_DIR` or `target/{release,debug}`."""
    exe_name = "tona-fmt.exe" if os.name == "nt" else "tona-fmt"
    target_roots: list[Path] = []
    env_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
    if env_target:
        target_roots.append(Path(env_target))
    target_roots.append(repo_root / "target")

    for target_root in target_roots:
        candidates: list[tuple[float, int, Path]] = []
        for priority, profile in enumerate(("debug", "release")):
            candidate = target_root / profile / exe_name
            if candidate.is_file() and os.access(candidate, os.X_OK):
                try:
                    mtime = candidate.stat().st_mtime
                except OSError as err:
                    print(
                        f"  ⚠  Failed to stat {candidate}: {err}",
                        file=sys.stderr,
                    )
                    continue
                candidates.append((mtime, priority, candidate))
        if candidates:
            candidates.sort(key=lambda item: (item[0], item[1]), reverse=True)
            return candidates[0][2]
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

        # Red case: multi-argument call exceeding 100 columns on one line must fail `tona-fmt --check`.
        sample_file.write_text(SELFTEST_UNFORMATTED_CALL, encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()):
            red_failed = check_tona_formatting(
                base_root=selftest_dir, tona_fmt_bin=bin_path
            )
        if not red_failed:
            print(
                "❌ tona-fmt self-test expected >100-col inline call to fail check_tona_formatting"
            )
            return 1

        # Green case: canonical struct-style multi-argument call with trailing comma must pass.
        sample_file.write_text(SELFTEST_CANONICAL_CALL, encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()):
            green_failed = check_tona_formatting(
                base_root=selftest_dir, tona_fmt_bin=bin_path
            )
        if green_failed:
            print(
                "❌ tona-fmt self-test expected canonical struct-style call to pass check_tona_formatting"
            )
            return 1
        return 0
    finally:
        shutil.rmtree(selftest_dir, ignore_errors=True)
