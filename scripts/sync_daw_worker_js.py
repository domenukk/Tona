#!/usr/bin/env python3
"""Sync compiled worker JavaScript bundles from `tona/web/` into `tona/build/web/`."""

from __future__ import annotations

import shutil
import sys
from pathlib import Path

from lint_hygiene_codegen import WORKER_EXPECTED_JS

REPO_ROOT = Path(__file__).resolve().parent.parent
DAW_WEB_DIR_REL = Path("tona") / "web"
DAW_BUILD_WEB_DIR_REL = Path("tona") / "build" / "web"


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


def main() -> int:
    try:
        sync_worker_js_files(
            REPO_ROOT / DAW_WEB_DIR_REL, REPO_ROOT / DAW_BUILD_WEB_DIR_REL
        )
    except OSError as err:
        print(
            f"Error syncing worker JS into {DAW_BUILD_WEB_DIR_REL}: {err}",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
