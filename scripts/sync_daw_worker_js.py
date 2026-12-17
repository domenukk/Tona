#!/usr/bin/env python3
"""Sync compiled worker JavaScript bundles into `tona/build/web/` and pre-compress
Flutter Web, CanvasKit/Skwasm, and worker assets at `gzip -9` and `brotli -9`."""

from __future__ import annotations

import gzip
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Final

from lint_hygiene_codegen import WORKER_EXPECTED_JS

REPO_ROOT: Final[Path] = Path(__file__).resolve().parent.parent
DAW_WEB_DIR_REL: Final[Path] = Path("tona") / "web"
DAW_BUILD_WEB_DIR_REL: Final[Path] = Path("tona") / "build" / "web"
GZIP_MAX_LEVEL: Final[int] = 9
BROTLI_QUALITY: Final[int] = 9
GZIP_SUFFIX: Final[str] = ".gz"
BROTLI_SUFFIX: Final[str] = ".br"
NODE_BIN: Final[str] = "node"
ENV_SKIP_WASM_GZIP: Final[str] = "TONA_SKIP_WASM_GZIP"
BROTLI_BATCH_NODE_SCRIPT: Final[str] = """
const fs = require("node:fs");
const zlib = require("node:zlib");
const quality = Number(process.argv[1]);
const jobs = JSON.parse(fs.readFileSync(0, "utf8"));
const opts = { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: quality } };
for (const [src, dst] of jobs) {
  fs.writeFileSync(dst, zlib.brotliCompressSync(fs.readFileSync(src), opts));
}
"""
FLUTTER_WEB_PRECOMPRESS_REL: Final[tuple[str, ...]] = (
    "main.dart.wasm",
    "main.dart.js",
    "main.dart.mjs",
    "flutter.js",
    "flutter_bootstrap.js",
    "canvaskit/skwasm.wasm",
    "canvaskit/skwasm.js",
    "canvaskit/skwasm_heavy.wasm",
    "canvaskit/skwasm_heavy.js",
    "canvaskit/canvaskit.wasm",
    "canvaskit/canvaskit.js",
    "assets/assets/examples_catalog.json",
)


def sync_worker_js_files(
    web_dir: Path,
    build_web_dir: Path,
    expected_js: tuple[str, ...] = WORKER_EXPECTED_JS,
) -> list[str]:
    """Copy every expected worker JS bundle from `web_dir` to `build_web_dir` if `build_web_dir` exists."""
    if not build_web_dir.is_dir():
        return []
    missing = [name for name in expected_js if not (web_dir / name).is_file()]
    if missing:
        joined = ", ".join(missing)
        raise FileNotFoundError(f"Missing compiled worker JS in {web_dir}: {joined}")
    synced: list[str] = []
    for name in expected_js:
        shutil.copy2(web_dir / name, build_web_dir / name)
        synced.append(name)
    return synced


def _finalize_sidecar_atomic(tmp_path: Path, dst_path: Path, src_mtime_ns: int) -> None:
    """Sets canonical mode, enforces mtime >= `src_mtime_ns`, and atomically replaces `dst_path`."""
    os.chmod(tmp_path, 0o644)
    tmp_stat = tmp_path.stat()
    if tmp_stat.st_mtime_ns < src_mtime_ns:
        os.utime(tmp_path, ns=(tmp_stat.st_atime_ns, src_mtime_ns))
    os.replace(tmp_path, dst_path)


def _is_fresh_sidecar(sidecar_path: Path, src_mtime_ns: int) -> bool:
    """Returns True when `sidecar_path` is a non-symlink non-empty file at least as new as source."""
    if not sidecar_path.is_file() or sidecar_path.is_symlink():
        return False
    stat_info = sidecar_path.stat()
    return stat_info.st_size > 0 and stat_info.st_mtime_ns >= src_mtime_ns


def _write_gzip_sidecar_atomic(
    src_path: Path, dst_path: Path, src_mtime_ns: int
) -> None:
    """Atomically write a deterministic level-9 `.gz` sidecar with mtime >= `src_mtime_ns`."""
    payload = src_path.read_bytes()
    compressed = gzip.compress(payload, compresslevel=GZIP_MAX_LEVEL, mtime=0)
    fd, tmp_name = tempfile.mkstemp(prefix=".gz_tmp_", dir=dst_path.parent)
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(compressed)
        _finalize_sidecar_atomic(tmp_path, dst_path, src_mtime_ns)
    except BaseException:
        if tmp_path.exists():
            tmp_path.unlink()
        raise


def _write_brotli_sidecars_atomic(
    jobs: list[tuple[Path, Path, int]],
) -> None:
    """Atomically write quality-9 `.br` sidecars in one Node `node:zlib` batch invocation."""
    if not jobs:
        return
    node_exe = shutil.which(NODE_BIN)
    if node_exe is None:
        raise FileNotFoundError(
            f"Required `{NODE_BIN}` binary not found on PATH for Brotli sidecar compression"
        )
    staged: list[tuple[Path, Path, Path, int]] = []
    try:
        for src_path, dst_path, src_mtime_ns in jobs:
            fd, tmp_name = tempfile.mkstemp(prefix=".br_tmp_", dir=dst_path.parent)
            os.close(fd)
            staged.append((src_path, Path(tmp_name), dst_path, src_mtime_ns))
        manifest = json.dumps([[str(src), str(tmp)] for src, tmp, _, _ in staged])
        proc = subprocess.run(
            [node_exe, "-e", BROTLI_BATCH_NODE_SCRIPT, str(BROTLI_QUALITY)],
            input=manifest,
            text=True,
            capture_output=True,
            check=False,
        )
        if proc.returncode != 0:
            raise OSError(
                f"Brotli sidecar compression failed (exit {proc.returncode}): {proc.stderr.strip()}"
            )
        for _, tmp_path, dst_path, src_mtime_ns in staged:
            _finalize_sidecar_atomic(tmp_path, dst_path, src_mtime_ns)
    except BaseException:
        for _, tmp_path, _, _ in staged:
            if tmp_path.exists():
                tmp_path.unlink()
        raise


def precompress_flutter_web_bundles(
    build_web_dir: Path,
    extra_rel_paths: tuple[str, ...] = FLUTTER_WEB_PRECOMPRESS_REL,
    worker_js: tuple[str, ...] = WORKER_EXPECTED_JS,
) -> list[str]:
    """Generate fresh `gzip -9` `.gz` and `brotli -9` `.br` sidecars alongside Flutter/worker bundles.

    Skips files that do not exist yet and sidecars that are already non-empty with
    `mtime_ns >= source.mtime_ns`, returning relative paths of newly written sidecar files.
    """
    if not build_web_dir.is_dir():
        return []
    written: list[str] = []
    brotli_jobs: list[tuple[Path, Path, int]] = []
    seen: set[str] = set()
    for rel in (*extra_rel_paths, *worker_js):
        if rel in seen:
            continue
        seen.add(rel)
        src_path = build_web_dir / rel
        if not src_path.is_file() or src_path.is_symlink():
            continue
        src_stat = src_path.stat()
        if src_stat.st_size == 0:
            continue
        gz_path = src_path.with_name(src_path.name + GZIP_SUFFIX)
        if not _is_fresh_sidecar(gz_path, src_stat.st_mtime_ns):
            _write_gzip_sidecar_atomic(src_path, gz_path, src_stat.st_mtime_ns)
            written.append(f"{rel}{GZIP_SUFFIX}")
        br_path = src_path.with_name(src_path.name + BROTLI_SUFFIX)
        if not _is_fresh_sidecar(br_path, src_stat.st_mtime_ns):
            brotli_jobs.append((src_path, br_path, src_stat.st_mtime_ns))
            written.append(f"{rel}{BROTLI_SUFFIX}")
    _write_brotli_sidecars_atomic(brotli_jobs)
    return written


def main() -> int:
    build_web_dir = REPO_ROOT / DAW_BUILD_WEB_DIR_REL
    try:
        sync_worker_js_files(REPO_ROOT / DAW_WEB_DIR_REL, build_web_dir)
        if os.environ.get(ENV_SKIP_WASM_GZIP, "0") != "1":
            precompress_flutter_web_bundles(build_web_dir)
    except OSError as err:
        print(
            f"Error syncing worker JS into {DAW_BUILD_WEB_DIR_REL}: {err}",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
