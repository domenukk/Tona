#!/usr/bin/env python3
"""Build portable native release binaries with host and user paths scrubbed.

Uses an owner-only, non-world-writable staging directory for ``HOME``,
``CARGO_HOME``, ``RUSTUP_HOME``, and ``CARGO_TARGET_DIR`` (preferring a
validated ``TONA_PORTABLE_STAGE_DIR`` or ``XDG_RUNTIME_DIR`` with an
``fcntl.flock`` lock for deterministic, race-free, non-hijackable builds on
multi-user POSIX hosts, and refusing world-writable ``/tmp`` staging unless
``--allow-world-writable-stage`` is explicitly passed) combined with
``CARGO_ENCODED_RUSTFLAGS`` (``\\x1f``-delimited so paths containing spaces
work safely).

This ensures:
1. All ``rustc`` file/panic/tracing paths are remapped to ``.``, ``/cargo``,
   ``/rustup``, and ``/build``.
2. Third-party compile-time macros that bypass ``--remap-path-prefix``
   (specifically ``agy-bridge``'s ``option_env!("CARGO_MANIFEST_DIR")`` and
   ``build.rs`` ``NATIVE_HARNESS_PATH``) never embed the builder's real
   ``$HOME``, username, hostname, or checkout path, and never silently embed a
   world-writable ``/tmp`` path on multi-user hosts.
3. Concurrent invocations by the same user serialize cleanly under a file lock
   when reusing the deterministic private staging path, and different users
   never collide or block each other.
"""

from __future__ import annotations

import argparse
import contextlib
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
from typing import Iterator

if os.name == "posix":
    import fcntl

WORKSPACE_BUILD_ARGS: tuple[str, ...] = (
    "cargo",
    "build",
    "--release",
    "-p",
    "tonalang",
    "--features",
    "tonalang/server,tonalang/mp3",
    "-p",
    "tona-studio-native",
    "-p",
    "tonarack",
    "--lib",
    "--bin",
    "tona-server",
    "--bin",
    "tona-render",
    "--bin",
    "tona-fmt",
    "--bin",
    "tonarack_bin",
)

HOST_CRATES: tuple[str, ...] = (
    "tonband-au-host",
    "tonband-clap-host",
    "tonband-plugin-host",
)

HOME_SYMLINK_SUBDIRS: tuple[str, ...] = (".gemini", ".config", ".cache")
STAGE_DIR_NAME: str = "tona_portable_build"
STAGE_DIR_ENV_KEYS: tuple[str, ...] = ("TONA_PORTABLE_STAGE_DIR", "XDG_RUNTIME_DIR")
HARNESS_PATH_ENV_SUFFIX: str = "_HARNESS_PATH"
DEFAULT_JOBS: str = "4"
ENCODED_SEP: str = "\x1f"


def _symlink_if_exists(src: Path, dst: Path) -> None:
    if src.exists():
        dst.symlink_to(src)


def _is_relative_to(path: Path, parent: Path) -> bool:
    try:
        path.relative_to(parent)
        return True
    except ValueError:
        return False


def _is_safe_owner_only_dir(
    candidate: Path,
    real_home: Path,
    repo_root: Path,
    username: str | None,
) -> bool:
    """Return True if ``candidate`` is an existing private dir outside home/repo."""
    if os.name != "posix":
        return False
    try:
        resolved = candidate.resolve(strict=True)
        st = resolved.stat()
    except OSError:
        return False
    if not stat.S_ISDIR(st.st_mode):
        return False
    if st.st_uid != os.getuid():
        return False
    if (st.st_mode & 0o022) != 0:
        return False
    if _is_relative_to(resolved, real_home) or _is_relative_to(resolved, repo_root):
        return False
    parts_to_check = (
        resolved.parts[3:]
        if len(resolved.parts) >= 4
        and resolved.parts[:3] == ("/", "run", "user")
        and resolved.parts[3].isdigit()
        else resolved.parts
    )
    if username and username in parts_to_check:
        return False
    return True


def _is_world_writable_ancestor(path: Path) -> bool:
    """Return True if any existing ancestor directory is world-writable."""
    for ancestor in (path, *path.parents):
        try:
            st = ancestor.stat()
        except OSError:
            continue
        if stat.S_ISDIR(st.st_mode) and (st.st_mode & 0o002) != 0:
            return True
    return False


def _strip_harness_path_env_vars(env: dict[str, str]) -> None:
    """Remove any inherited ``*_HARNESS_PATH`` env overrides so builds stay portable."""
    for key in [k for k in env if k.endswith(HARNESS_PATH_ENV_SUFFIX)]:
        env.pop(key, None)


def _remove_stage_root(stage_root: Path) -> None:
    """Remove a prior or active staging tree without traversing symlinks."""
    if stage_root.is_symlink() or stage_root.is_file():
        stage_root.unlink()
    elif stage_root.exists():
        shutil.rmtree(stage_root)


@contextlib.contextmanager
def _acquired_stage_root(
    real_home: Path,
    repo_root: Path,
    username: str | None = None,
    xdg_runtime_dir: str | None = None,
    posix_tmp: Path = Path("/tmp"),
) -> Iterator[tuple[Path, bool]]:
    """Acquire a private, race-free staging directory and yield ``(path, in_world_writable)``."""
    runtime_val = (
        xdg_runtime_dir
        if xdg_runtime_dir is not None
        else os.environ.get("XDG_RUNTIME_DIR")
    )
    if runtime_val:
        runtime_path = Path(runtime_val)
        if _is_safe_owner_only_dir(runtime_path, real_home, repo_root, username):
            resolved_runtime = runtime_path.resolve(strict=True)
            stage_root = resolved_runtime / STAGE_DIR_NAME
            lock_path = resolved_runtime / f"{STAGE_DIR_NAME}.lock"
            with open(lock_path, "a+", encoding="utf-8") as lock_fh:
                os.chmod(lock_path, 0o600)
                if os.name == "posix":
                    fcntl.flock(lock_fh.fileno(), fcntl.LOCK_EX)
                try:
                    _remove_stage_root(stage_root)
                    stage_root.mkdir(mode=0o700, parents=True, exist_ok=False)
                    yield stage_root, _is_world_writable_ancestor(resolved_runtime)
                finally:
                    _remove_stage_root(stage_root)
                    if os.name == "posix":
                        fcntl.flock(lock_fh.fileno(), fcntl.LOCK_UN)
            return

    default_tmp = Path(tempfile.gettempdir()).resolve()
    user_scoped = _is_relative_to(default_tmp, real_home) or _is_relative_to(
        default_tmp, repo_root
    )
    if username and username in default_tmp.parts:
        user_scoped = True
    base_tmp = (
        posix_tmp
        if (
            user_scoped
            and os.name == "posix"
            and posix_tmp.is_dir()
            and os.access(posix_tmp, os.W_OK | os.X_OK)
        )
        else default_tmp
    )
    stage_root = Path(tempfile.mkdtemp(prefix=f"{STAGE_DIR_NAME}.", dir=str(base_tmp)))
    os.chmod(stage_root, 0o700)
    try:
        yield stage_root, _is_world_writable_ancestor(base_tmp)
    finally:
        _remove_stage_root(stage_root)


def _build_encoded_rustflags(
    existing_encoded: str | None,
    existing_plain: str | None,
    remap_pairs: tuple[tuple[Path, str], ...],
) -> str:
    tokens: list[str] = []
    if existing_encoded:
        tokens.extend(t for t in existing_encoded.split(ENCODED_SEP) if t)
    elif existing_plain:
        tokens.extend(existing_plain.split())
    for src, dst in remap_pairs:
        tokens.append(f"--remap-path-prefix={src}={dst}")
    return ENCODED_SEP.join(tokens)


def _reset_symlink(link_path: Path, target_path: Path) -> None:
    if link_path.is_symlink() or link_path.exists():
        link_path.unlink()
    link_path.symlink_to(target_path)


def _run_cargo_build(
    cmd: list[str],
    cwd: Path,
    base_env: dict[str, str],
    staged_target_link: Path,
    real_target_dir: Path,
    remap_pairs: tuple[tuple[Path, str], ...],
) -> None:
    real_target_dir.mkdir(parents=True, exist_ok=True)
    _reset_symlink(staged_target_link, real_target_dir)
    env = dict(base_env)
    env["CARGO_TARGET_DIR"] = str(staged_target_link)
    env["CARGO_ENCODED_RUSTFLAGS"] = _build_encoded_rustflags(
        existing_encoded=base_env.get("CARGO_ENCODED_RUSTFLAGS"),
        existing_plain=base_env.get("RUSTFLAGS"),
        remap_pairs=(*remap_pairs, (staged_target_link, "./target")),
    )
    env.pop("RUSTFLAGS", None)
    subprocess.run(cmd, cwd=cwd, env=env, check=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build portable native release binaries with host/user paths scrubbed."
    )
    parser.add_argument(
        "--allow-world-writable-stage",
        action="store_true",
        help=(
            "Permit temporary staging under a world-writable ancestor (e.g. /tmp) "
            "on single-user containers when XDG_RUNTIME_DIR/TONA_PORTABLE_STAGE_DIR "
            "is unavailable."
        ),
    )
    args = parser.parse_args(argv)

    repo_root = Path(__file__).resolve().parent.parent
    jobs = os.environ.get("CARGO_BUILD_JOBS", DEFAULT_JOBS)
    real_home = Path(os.environ.get("HOME", str(Path.home()))).resolve()
    real_cargo = Path(os.environ.get("CARGO_HOME", str(real_home / ".cargo"))).resolve()
    real_rustup = Path(
        os.environ.get("RUSTUP_HOME", str(real_home / ".rustup"))
    ).resolve()
    username = os.environ.get("USER") or os.environ.get("LOGNAME")
    private_stage_hint = next(
        (os.environ[k] for k in STAGE_DIR_ENV_KEYS if os.environ.get(k)),
        None,
    )

    with _acquired_stage_root(
        real_home=real_home,
        repo_root=repo_root,
        username=username,
        xdg_runtime_dir=private_stage_hint,
    ) as (stage_root, in_world_writable):
        if in_world_writable and not args.allow_world_writable_stage:
            raise SystemExit(
                "ERROR: Refusing to stage portable release build under a world-writable "
                f"directory ({stage_root.parent}). Set XDG_RUNTIME_DIR or "
                "TONA_PORTABLE_STAGE_DIR to a private owner-only (0700) directory outside "
                "HOME/repo, or pass --allow-world-writable-stage on a single-user container."
            )
        staged_home = stage_root / "home"
        staged_cargo = stage_root / "cargo"
        staged_rustup = stage_root / "rustup"
        staged_target = stage_root / "target"
        staged_home.mkdir(mode=0o700, parents=True, exist_ok=True)
        staged_cargo.symlink_to(real_cargo)
        staged_rustup.symlink_to(real_rustup)
        for subdir in HOME_SYMLINK_SUBDIRS:
            _symlink_if_exists(real_home / subdir, staged_home / subdir)

        # rustc applies --remap-path-prefix rules last-to-first, so put the most
        # specific directory mappings (repo root, cargo, rustup) after HOME.
        remap_pairs: tuple[tuple[Path, str], ...] = (
            (staged_home, "/build"),
            (real_home, "/build"),
            (staged_rustup, "/rustup"),
            (real_rustup, "/rustup"),
            (staged_cargo, "/cargo"),
            (real_cargo, "/cargo"),
            (repo_root, "."),
        )

        base_env = dict(os.environ)
        _strip_harness_path_env_vars(base_env)

        base_env["HOME"] = str(staged_home)
        base_env["CARGO_HOME"] = str(staged_cargo)
        base_env["RUSTUP_HOME"] = str(staged_rustup)
        cargo_bin = str(real_cargo / "bin")
        base_env["PATH"] = f"{cargo_bin}{os.pathsep}{base_env.get('PATH', '')}"

        _run_cargo_build(
            cmd=[*WORKSPACE_BUILD_ARGS, "-j", jobs],
            cwd=repo_root,
            base_env=base_env,
            staged_target_link=staged_target,
            real_target_dir=repo_root / "target",
            remap_pairs=remap_pairs,
        )

        for crate in HOST_CRATES:
            crate_dir = repo_root / "crates" / crate
            manifest = crate_dir / "Cargo.toml"
            _run_cargo_build(
                cmd=[
                    "cargo",
                    "build",
                    "--release",
                    "-j",
                    jobs,
                    "--manifest-path",
                    str(manifest),
                ],
                cwd=repo_root,
                base_env=base_env,
                staged_target_link=staged_target,
                real_target_dir=crate_dir / "target",
                remap_pairs=remap_pairs,
            )

    return 0


if __name__ == "__main__":
    sys.exit(main())
