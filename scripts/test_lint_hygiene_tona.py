"""Gate R tests for `lint_hygiene_tona.py` executable-permission and formatting checks."""

from __future__ import annotations

import os
import sys
from pathlib import Path

import pytest

from lint_hygiene_tona import (
    ELF_MAGIC_PROBE,
    check_prebuilt_binary_permissions,
    check_tona_formatting,
    resolve_tona_fmt_binary,
)

REPO_ROOT = Path(__file__).resolve().parent.parent


@pytest.mark.skipif(os.name == "nt", reason="POSIX execute-bit check only")
def test_non_executable_release_binary_fails_loudly_without_debug_fallback(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    release_dir = tmp_path / "target" / "release"
    debug_dir = tmp_path / "target" / "debug"
    release_dir.mkdir(parents=True)
    debug_dir.mkdir(parents=True)

    release_fmt = release_dir / "tona-fmt"
    debug_fmt = debug_dir / "tona-fmt"
    release_fmt.write_bytes(ELF_MAGIC_PROBE)
    debug_fmt.write_bytes(ELF_MAGIC_PROBE)
    os.chmod(release_fmt, 0o600)
    os.chmod(debug_fmt, 0o755)

    assert (
        check_prebuilt_binary_permissions(base_root=tmp_path, include_env_target=False)
        is True
    )
    out = capsys.readouterr().out
    assert "mode 0o600" in out
    assert "chmod 755" in out

    with pytest.raises(PermissionError, match="mode 0o600"):
        resolve_tona_fmt_binary(tmp_path, include_env_target=False)

    assert check_tona_formatting(base_root=tmp_path, include_env_target=False) is True
    fmt_out = capsys.readouterr().out
    assert "lacks executable permission" in fmt_out

    os.chmod(release_fmt, 0o755)
    assert (
        check_prebuilt_binary_permissions(base_root=tmp_path, include_env_target=False)
        is False
    )
    assert resolve_tona_fmt_binary(tmp_path, include_env_target=False) == release_fmt


@pytest.mark.skipif(
    not sys.platform.startswith("linux"), reason="Linux .so permission check"
)
def test_non_executable_debug_shared_library_fails_permission_gate(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    debug_dir = tmp_path / "target" / "debug"
    debug_dir.mkdir(parents=True)

    lib_path = debug_dir / "libtona_studio_native.so"
    lib_path.write_bytes(ELF_MAGIC_PROBE)
    os.chmod(lib_path, 0o600)

    assert (
        check_prebuilt_binary_permissions(base_root=tmp_path, include_env_target=False)
        is True
    )
    out = capsys.readouterr().out
    assert "libtona_studio_native.so" in out
    assert "mode 0o600" in out

    os.chmod(lib_path, 0o755)
    assert (
        check_prebuilt_binary_permissions(base_root=tmp_path, include_env_target=False)
        is False
    )


def test_empty_target_skips_permission_gate_cleanly(tmp_path: Path) -> None:
    assert (
        check_prebuilt_binary_permissions(base_root=tmp_path, include_env_target=False)
        is False
    )
    assert resolve_tona_fmt_binary(tmp_path, include_env_target=False) is None


@pytest.mark.skipif(os.name == "nt", reason="POSIX execute-bit check only")
def test_live_repo_prebuilt_binaries_are_executable_and_prefer_release() -> None:
    assert check_prebuilt_binary_permissions(base_root=REPO_ROOT) is False
    resolved = resolve_tona_fmt_binary(REPO_ROOT)
    expected_release = REPO_ROOT / "target" / "release" / "tona-fmt"
    if expected_release.is_file():
        assert resolved == expected_release


def test_lint_hygiene_rejects_conflicting_ts_flags_and_passes_ts_only() -> None:
    import subprocess

    script = REPO_ROOT / "scripts" / "lint_hygiene.py"
    conflict = subprocess.run(
        [sys.executable, "-B", str(script), "--no-ts", "--ts-only"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
    )
    assert conflict.returncode == 2
    assert "Cannot combine --no-ts and --ts-only" in conflict.stdout

    ts_only = subprocess.run(
        [sys.executable, "-B", str(script), "--ts-only"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
    )
    assert ts_only.returncode == 0, ts_only.stdout + ts_only.stderr
    assert "SDK worklet TypeScript codegen" in ts_only.stdout
    assert "Dart protocol codegen" not in ts_only.stdout
