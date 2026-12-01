#!/usr/bin/env python3
"""Run a command inside a memory-bounded sandbox to prevent system-wide OOM.

Bounding fallback chain:
  1. systemd-run --user --scope (cgroup MemoryMax + MemorySwapMax in heavy.slice).
  1b. GITHUB_ACTIONS=true isolated VM passthrough for >= 8 GiB suite sandboxes.
  2. RLIMIT_AS (ulimit -v equivalent) hard address-space cap for smaller ceilings
     or hosts without user systemd scopes.
  3. FAIL LOUD (exit 1) — never execute an unbounded command.
"""

from __future__ import annotations

import os
import secrets
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Final

import importlib
from types import ModuleType

resource: ModuleType | None = (
    importlib.import_module("resource") if sys.platform != "win32" else None
)

DEFAULT_MEM_LIMIT: Final[str] = "32G"
DEFAULT_SWAP_LIMIT: Final[str] = "8G"
HEAVY_SLICE: Final[str] = "heavy.slice"
OOM_SCORE_ADJ: Final[int] = 900
OOM_SCORE_ADJ_PATH: Final[Path] = Path("/proc/self/oom_score_adj")

# Linux fs/coredump.c treats RLIMIT_CORE=0 as RLIM_INFINITY when core_pattern is
# a pipe (e.g. systemd-coredump) and aborts spawning the pipe helper only when
# RLIMIT_CORE == 1 ("RLIMIT_CORE is set to 1, aborting core").
CORE_ABORT_RLIMIT_BYTES: Final[int] = 1

# Minimum KiB threshold (8 GiB) for CI VM direct passthrough under GITHUB_ACTIONS=true;
# smaller explicit caps (e.g. 512M OOM regression watchdogs) still enforce RLIMIT_AS.
CI_VM_PASSTHROUGH_MIN_KIB: Final[int] = 8 * 1024 * 1024

KIB_BYTES: Final[int] = 1024
MIB_BYTES: Final[int] = 1024 * 1024
GIB_BYTES: Final[int] = 1024 * 1024 * 1024

EXIT_USAGE_OR_FAIL: Final[int] = 1
EXIT_CANNOT_EXEC: Final[int] = 126
EXIT_COMMAND_NOT_FOUND: Final[int] = 127

UNIT_MULTIPLIERS_BYTES: Final[dict[str, int]] = {
    "K": KIB_BYTES,
    "k": KIB_BYTES,
    "M": MIB_BYTES,
    "m": MIB_BYTES,
    "G": GIB_BYTES,
    "g": GIB_BYTES,
}

DEFAULT_SANDBOX_ENV: Final[tuple[tuple[str, str], ...]] = (
    ("RUST_TEST_THREADS", "2"),
    ("CARGO_BUILD_JOBS", "4"),
    ("CARGO_PROFILE_DEV_DEBUG", "0"),
    ("CARGO_PROFILE_TEST_DEBUG", "0"),
    ("LP_NUM_THREADS", "2"),
    ("RAYON_NUM_THREADS", "4"),
)


@dataclass(frozen=True)
class ParsedCli:
    mem_limit: str
    swap_limit: str
    explicit_limit: bool
    command: list[str]


def parse_cli(argv: list[str], env: dict[str, str]) -> ParsedCli | None:
    swap_raw = env.get("CGROUP_SWAP_MAX", "")
    swap_limit = swap_raw if swap_raw else DEFAULT_SWAP_LIMIT

    if not argv:
        return None

    if argv[0] == "--":
        mem_limit = DEFAULT_MEM_LIMIT
        explicit_limit = False
        command = argv[1:]
    else:
        mem_limit = argv[0]
        explicit_limit = True
        rest = argv[1:]
        if rest and rest[0] == "--":
            rest = rest[1:]
        command = rest

    if not command:
        return None

    return ParsedCli(
        mem_limit=mem_limit,
        swap_limit=swap_limit,
        explicit_limit=explicit_limit,
        command=command,
    )


def parse_mem_limit_bytes(raw: str) -> int | None:
    if not raw:
        return None
    suffix = raw[-1]
    multiplier = UNIT_MULTIPLIERS_BYTES.get(suffix)
    if multiplier is not None:
        digits = raw[:-1]
        if not digits or not digits.isascii() or not digits.isdigit():
            return None
        value = int(digits) * multiplier
        return value if value >= KIB_BYTES else None

    if not raw.isascii() or not raw.isdigit():
        return None
    value = int(raw)
    return value if value >= KIB_BYTES else None


def apply_default_sandbox_env() -> None:
    for key, default_val in DEFAULT_SANDBOX_ENV:
        if not os.environ.get(key):
            os.environ[key] = default_val


def suppress_core_dumps() -> None:
    if resource is None:
        return
    try:
        _soft, hard = resource.getrlimit(resource.RLIMIT_CORE)
    except (OSError, ValueError) as exc:
        print(
            f"cgroup_run: note: getrlimit(RLIMIT_CORE) unavailable: {exc}",
            file=sys.stderr,
        )
        return

    if hard == 0:
        return
    target_soft = (
        CORE_ABORT_RLIMIT_BYTES
        if hard == resource.RLIM_INFINITY or hard >= CORE_ABORT_RLIMIT_BYTES
        else hard
    )
    try:
        resource.setrlimit(resource.RLIMIT_CORE, (target_soft, hard))
    except (OSError, ValueError) as exc:
        print(
            f"cgroup_run: note: setrlimit(RLIMIT_CORE) skipped: {exc}",
            file=sys.stderr,
        )


def raise_oom_score() -> None:
    if not OOM_SCORE_ADJ_PATH.exists():
        return
    try:
        current_text = OOM_SCORE_ADJ_PATH.read_text(encoding="ascii").strip()
        current_score = int(current_text)
        if current_score >= OOM_SCORE_ADJ:
            return
        OOM_SCORE_ADJ_PATH.write_text(f"{OOM_SCORE_ADJ}\n", encoding="ascii")
    except (OSError, ValueError) as exc:
        print(
            f"cgroup_run: note: could not set oom_score_adj={OOM_SCORE_ADJ}: {exc}",
            file=sys.stderr,
        )


def exec_command(command: list[str]) -> int:
    sys.stdout.flush()
    sys.stderr.flush()
    if sys.platform == "win32":
        try:
            completed = subprocess.run(command, check=False)
            return completed.returncode
        except FileNotFoundError as exc:
            print(
                f"cgroup_run: command not found {command[0]!r}: {exc}",
                file=sys.stderr,
                flush=True,
            )
            return EXIT_COMMAND_NOT_FOUND
        except OSError as exc:
            print(
                f"cgroup_run: failed to exec {command[0]!r}: {exc}",
                file=sys.stderr,
                flush=True,
            )
            return EXIT_CANNOT_EXEC
    try:
        os.execvp(command[0], command)
    except FileNotFoundError as exc:
        print(
            f"cgroup_run: command not found {command[0]!r}: {exc}",
            file=sys.stderr,
            flush=True,
        )
        return EXIT_COMMAND_NOT_FOUND
    except OSError as exc:
        print(
            f"cgroup_run: failed to exec {command[0]!r}: {exc}",
            file=sys.stderr,
            flush=True,
        )
        return EXIT_CANNOT_EXEC


def probe_systemd_user_scope(
    systemd_run_bin: str, mem_limit: str, swap_limit: str
) -> bool:
    unit_name = f"cgroup-probe-{os.getpid()}-{secrets.token_hex(4)}"
    probe_cmd = [
        systemd_run_bin,
        "--user",
        "--scope",
        f"--unit={unit_name}",
        f"--slice={HEAVY_SLICE}",
        "-p",
        f"MemoryMax={mem_limit}",
        "-p",
        f"MemorySwapMax={swap_limit}",
        "true",
    ]
    completed = subprocess.run(
        probe_cmd,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    return completed.returncode == 0


def try_apply_rlimit_as(limit_bytes: int) -> bool:
    if resource is None:
        return False
    try:
        _cur_soft, cur_hard = resource.getrlimit(resource.RLIMIT_AS)
        if cur_hard != resource.RLIM_INFINITY and limit_bytes > cur_hard:
            return False
        resource.setrlimit(resource.RLIMIT_AS, (limit_bytes, limit_bytes))
        return True
    except (OSError, ValueError) as exc:
        print(
            f"cgroup_run: note: RLIMIT_AS ({limit_bytes} B) rejected: {exc}",
            file=sys.stderr,
        )
        return False


def main() -> int:
    prog = sys.argv[0] if sys.argv else "cgroup_run.py"
    parsed = parse_cli(sys.argv[1:], dict(os.environ))
    if parsed is None:
        print(f"Usage: {prog} [mem_limit] -- <command>...", file=sys.stderr)
        return EXIT_USAGE_OR_FAIL

    apply_default_sandbox_env()
    suppress_core_dumps()

    # If already inside an active cgroup_run scope and no explicit override limit
    # was requested, stay inside the current scope rather than spawning a sibling
    # 32G scope under heavy.slice (which would escape tighter per-test caps).
    if os.environ.get("CGROUP_RUN_ACTIVE", "0") == "1" and not parsed.explicit_limit:
        raise_oom_score()
        return exec_command(parsed.command)

    os.environ["CGROUP_RUN_ACTIVE"] = "1"

    limit_bytes = parse_mem_limit_bytes(parsed.mem_limit)
    limit_kib = (limit_bytes // KIB_BYTES) if limit_bytes is not None else None

    # 1. Preferred: systemd-run user scope inside heavy.slice with MemoryMax + MemorySwapMax.
    systemd_run_bin = shutil.which("systemd-run")
    if (
        limit_bytes is not None
        and systemd_run_bin is not None
        and probe_systemd_user_scope(
            systemd_run_bin, parsed.mem_limit, parsed.swap_limit
        )
    ):
        print(
            f"cgroup_run: mechanism=systemd limit={parsed.mem_limit} "
            f"swap_limit={parsed.swap_limit} slice={HEAVY_SLICE} "
            f"oom_score_adj={OOM_SCORE_ADJ}",
            file=sys.stderr,
            flush=True,
        )
        raise_oom_score()
        unit_name = f"cgroup-run-{os.getpid()}-{secrets.token_hex(4)}"
        systemd_cmd = [
            systemd_run_bin,
            "--user",
            "--scope",
            f"--unit={unit_name}",
            f"--slice={HEAVY_SLICE}",
            "-p",
            f"MemoryMax={parsed.mem_limit}",
            "-p",
            f"MemorySwapMax={parsed.swap_limit}",
            "--",
            *parsed.command,
        ]
        return exec_command(systemd_cmd)

    # 1b. Hosted CI runner VM fallback (no user systemd slice; isolated VM).
    if (
        os.environ.get("GITHUB_ACTIONS") == "true"
        and limit_kib is not None
        and limit_kib >= CI_VM_PASSTHROUGH_MIN_KIB
    ):
        print(
            f"cgroup_run: mechanism=ci-vm limit={parsed.mem_limit} "
            f"(vm-isolated, skipping RLIMIT_AS >= 8G)",
            file=sys.stderr,
            flush=True,
        )
        raise_oom_score()
        return exec_command(parsed.command)

    # 1c. Windows host fallback (POSIX cgroup/RLIMIT_AS unavailable; bounded env vars applied).
    if sys.platform == "win32" and limit_bytes is not None:
        print(
            f"cgroup_run: mechanism=win32-passthrough limit={parsed.mem_limit} "
            f"(bounded env applied; POSIX cgroup/rlimit unavailable on Windows)",
            file=sys.stderr,
            flush=True,
        )
        return exec_command(parsed.command)

    # 2. Fallback: OS-level address-space hard cap via RLIMIT_AS (ulimit -v equivalent).
    if (
        limit_bytes is not None
        and limit_kib is not None
        and try_apply_rlimit_as(limit_bytes)
    ):
        print(
            f"cgroup_run: mechanism=ulimit effective_limit={parsed.mem_limit} "
            f"(address-space {limit_kib} KiB) oom_score_adj={OOM_SCORE_ADJ}; "
            f"systemd-run unavailable",
            file=sys.stderr,
            flush=True,
        )
        raise_oom_score()
        return exec_command(parsed.command)

    # 3. No bounding mechanism available — FAIL LOUD, never exec uncapped.
    cmd_display = " ".join(parsed.command)
    print(
        f"cgroup_run: FATAL mechanism=FAIL — could not bound memory to "
        f"{parsed.mem_limit} via systemd-run or ulimit -v; refusing to run "
        f"'{cmd_display}' uncapped.",
        file=sys.stderr,
        flush=True,
    )
    return EXIT_USAGE_OR_FAIL


if __name__ == "__main__":
    sys.exit(main())
