#!/usr/bin/env python3
"""Sync compiled worker JavaScript bundles into `tona/build/web/` and pre-compress
Flutter Web, CanvasKit/Skwasm, and worker assets at `gzip -9` for zero-stall serving."""

from __future__ import annotations

import gzip
import os
import shutil
import sys
import tempfile
from pathlib import Path
from typing import Final

from lint_hygiene_codegen import WORKER_EXPECTED_JS

REPO_ROOT: Final[Path] = Path(__file__).resolve().parent.parent
DAW_WEB_DIR_REL: Final[Path] = Path("tona") / "web"
DAW_BUILD_WEB_DIR_REL: Final[Path] = Path("tona") / "build" / "web"
GZIP_MAX_LEVEL: Final[int] = 9
GZIP_SUFFIX: Final[str] = ".gz"
ENV_SKIP_WASM_GZIP: Final[str] = "TONA_SKIP_WASM_GZIP"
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
        os.chmod(tmp_path, 0o644)
        tmp_stat = tmp_path.stat()
        if tmp_stat.st_mtime_ns < src_mtime_ns:
            os.utime(tmp_path, ns=(tmp_stat.st_atime_ns, src_mtime_ns))
        os.replace(tmp_path, dst_path)
    except BaseException:
        if tmp_path.exists():
            tmp_path.unlink()
        raise


def precompress_flutter_web_bundles(
    build_web_dir: Path,
    extra_rel_paths: tuple[str, ...] = FLUTTER_WEB_PRECOMPRESS_REL,
    worker_js: tuple[str, ...] = WORKER_EXPECTED_JS,
) -> list[str]:
    """Generate fresh `gzip -9` `.gz` sidecars alongside existing Flutter/worker bundles.

    Skips files that do not exist yet and sidecars that are already non-empty with
    `mtime_ns >= source.mtime_ns`, returning relative paths of newly written `.gz` files.
    """
    if not build_web_dir.is_dir():
        return []
    written: list[str] = []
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
        if gz_path.is_file() and not gz_path.is_symlink():
            gz_stat = gz_path.stat()
            if gz_stat.st_size > 0 and gz_stat.st_mtime_ns >= src_stat.st_mtime_ns:
                continue
        _write_gzip_sidecar_atomic(src_path, gz_path, src_stat.st_mtime_ns)
        written.append(f"{rel}{GZIP_SUFFIX}")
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
