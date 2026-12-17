#!/usr/bin/env python3
"""Canonical `.tona` formatting gate invoked by `scripts/lint_hygiene.py`."""

from __future__ import annotations

import contextlib
import io
import os
import shutil
import stat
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
PREBUILT_TARGET_PROFILES: Final[tuple[str, ...]] = ("release", "debug")
PREBUILT_NATIVE_BIN_NAMES: Final[tuple[str, ...]] = (
    "gen_dart_protocol",
    "gen_reference_docs",
    "module-tester",
    "tona-compiler",
    "tona-fmt",
    "tona-measure",
    "tona-render",
    "tona-server",
    "tona_test",
)
PREBUILT_NATIVE_SHARED_LIB_STEMS: Final[tuple[str, ...]] = (
    "tonalang",
    "tona_studio_native",
)
ELF_MAGIC_PROBE: Final[bytes] = b"\x7fELF"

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


def _resolve_cargo_target_roots(
    repo_root: Path, *, include_env_target: bool = True
) -> list[Path]:
    """Return deduplicated Cargo target roots in priority order."""
    roots: list[Path] = []
    seen: set[Path] = set()
    candidates: list[Path] = []
    if include_env_target:
        env_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
        if env_target:
            candidates.append(Path(env_target))
    candidates.append(repo_root / "target")
    for candidate in candidates:
        resolved = candidate.resolve()
        if resolved not in seen:
            seen.add(resolved)
            roots.append(candidate)
    return roots


def _platform_shared_lib_names() -> tuple[str, ...]:
    """Return platform-specific shared library filenames for prebuilt native crates."""
    if sys.platform.startswith("linux"):
        return tuple(f"lib{stem}.so" for stem in PREBUILT_NATIVE_SHARED_LIB_STEMS)
    if sys.platform == "darwin":
        return tuple(f"lib{stem}.dylib" for stem in PREBUILT_NATIVE_SHARED_LIB_STEMS)
    return ()


def _prebuilt_executable_names() -> tuple[str, ...]:
    """Return prebuilt native binary and shared-library filenames requiring execute bits."""
    if os.name == "nt":
        return tuple(f"{name}.exe" for name in PREBUILT_NATIVE_BIN_NAMES)
    return PREBUILT_NATIVE_BIN_NAMES + _platform_shared_lib_names()


def check_prebuilt_binary_permissions(
    base_root: Path | None = None,
    *,
    include_env_target: bool = True,
) -> bool:
    """Fail loudly if any prebuilt native binary or shared library lacks execute permission.

    Prevents silent fallback from a `0600` release artifact to a debug artifact (or
    runtime `Permission denied` errors when launching `tona-fmt`/`tona-render`/`tona-server`).
    """
    print("=== Prebuilt native binary executable permissions ===")
    if os.name == "nt":
        print("  ℹ  skipped (POSIX execute-bit check not applicable on Windows)")
        return False

    repo_root = (base_root or Path(__file__).resolve().parent.parent).resolve()
    target_roots = _resolve_cargo_target_roots(
        repo_root, include_env_target=include_env_target
    )
    checked = 0
    non_executable: list[tuple[Path, int]] = []
    for target_root in target_roots:
        for profile in PREBUILT_TARGET_PROFILES:
            for artifact_name in _prebuilt_executable_names():
                candidate = target_root / profile / artifact_name
                if not candidate.is_file():
                    continue
                checked += 1
                if not os.access(candidate, os.X_OK):
                    mode = stat.S_IMODE(candidate.stat().st_mode)
                    non_executable.append((candidate, mode))

    if checked == 0:
        print(
            "  ℹ  skipped (no prebuilt target/{release,debug} native artifacts found)"
        )
        return False

    if non_executable:
        for artifact, mode in non_executable:
            print(
                f"  ❌ Non-executable prebuilt native artifact (mode 0o{mode:03o}): {artifact}"
            )
        fix_paths = " ".join(str(artifact) for artifact, _ in non_executable)
        print(f"^^^ Fix permissions without touching mtimes: `chmod 755 {fix_paths}`")
        return True

    print(f"  ✓ clean ({checked} prebuilt native artifacts executable)")
    return False


def resolve_tona_fmt_binary(
    repo_root: Path, *, include_env_target: bool = True
) -> Path | None:
    """Return a prebuilt `tona-fmt` binary under `CARGO_TARGET_DIR` or `target/{release,debug}`.

    Raises `PermissionError` instead of silently falling back when a higher-priority
    prebuilt `tona-fmt` binary exists without executable permissions.
    """
    exe_name = "tona-fmt.exe" if os.name == "nt" else "tona-fmt"
    target_roots = _resolve_cargo_target_roots(
        repo_root, include_env_target=include_env_target
    )

    for target_root in target_roots:
        for profile in PREBUILT_TARGET_PROFILES:
            candidate = target_root / profile / exe_name
            if not candidate.is_file():
                continue
            if os.name != "nt" and not os.access(candidate, os.X_OK):
                mode = stat.S_IMODE(candidate.stat().st_mode)
                raise PermissionError(
                    f"Prebuilt tona-fmt lacks executable permission (mode 0o{mode:03o}): "
                    f"{candidate}. Fix with `chmod 755 {candidate}`."
                )
            return candidate
    return None


def check_tona_formatting(
    base_root: Path | None = None,
    tona_fmt_bin: Path | None = None,
    *,
    include_env_target: bool = True,
) -> bool:
    """Verify canonical `tona-fmt --check` across stdlib and example `.tona` directories.

    Returns `True` if formatting drift or an execution error occurred, `False` when clean
    (or when no prebuilt `tona-fmt` binary exists yet).
    """
    print("=== Tona canonical formatting (`tona-fmt --check`) ===")
    repo_root = (base_root or Path(__file__).resolve().parent.parent).resolve()
    try:
        bin_path = tona_fmt_bin or resolve_tona_fmt_binary(
            repo_root, include_env_target=include_env_target
        )
    except PermissionError as err:
        print(f"  ❌ {err}")
        return True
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


def run_prebuilt_binary_permissions_self_test(repo_root: Path) -> int:
    """Gate R self-test verifying `0o600` prebuilt binaries fail loudly without fallback."""
    if os.name == "nt":
        return 0

    selftest_dir = repo_root / "target" / "hygiene_prebuilt_perms_selftest"
    shutil.rmtree(selftest_dir, ignore_errors=True)
    try:
        release_dir = selftest_dir / "target" / "release"
        debug_dir = selftest_dir / "target" / "debug"
        release_dir.mkdir(parents=True, exist_ok=True)
        debug_dir.mkdir(parents=True, exist_ok=True)

        release_fmt = release_dir / "tona-fmt"
        debug_fmt = debug_dir / "tona-fmt"
        release_fmt.write_bytes(ELF_MAGIC_PROBE)
        debug_fmt.write_bytes(ELF_MAGIC_PROBE)
        os.chmod(release_fmt, 0o600)
        os.chmod(debug_fmt, 0o755)

        # Red case 1: permission gate must reject `0o600` release binary.
        with contextlib.redirect_stdout(io.StringIO()):
            red_perm_failed = check_prebuilt_binary_permissions(
                base_root=selftest_dir, include_env_target=False
            )
        if not red_perm_failed:
            print(
                "❌ prebuilt-perms self-test expected 0o600 target/release/tona-fmt to fail"
            )
            return 1

        # Red case 2: `check_tona_formatting` must NOT silently fall back to debug binary.
        with contextlib.redirect_stdout(io.StringIO()):
            red_fmt_failed = check_tona_formatting(
                base_root=selftest_dir, include_env_target=False
            )
        if not red_fmt_failed:
            print(
                "❌ prebuilt-perms self-test expected 0o600 release tona-fmt to block silent debug fallback"
            )
            return 1

        # Green case: restoring `0o755` clears the permission gate.
        os.chmod(release_fmt, 0o755)
        with contextlib.redirect_stdout(io.StringIO()):
            green_perm_failed = check_prebuilt_binary_permissions(
                base_root=selftest_dir, include_env_target=False
            )
        if green_perm_failed:
            print(
                "❌ prebuilt-perms self-test expected 0o755 prebuilt binaries to pass"
            )
            return 1
        return 0
    finally:
        shutil.rmtree(selftest_dir, ignore_errors=True)


def run_tona_formatting_self_test(repo_root: Path) -> int:
    """Gate R self-test for `check_tona_formatting()` when a prebuilt `tona-fmt` exists."""
    if run_prebuilt_binary_permissions_self_test(repo_root) != 0:
        return 1
    try:
        bin_path = resolve_tona_fmt_binary(repo_root)
    except PermissionError as err:
        print(f"❌ tona-fmt self-test failed: {err}")
        return 1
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
