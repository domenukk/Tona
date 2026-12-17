#!/usr/bin/env python3
"""Assemble a server-less static site (`tondaw` or standalone `tonarack`) for GitHub Pages.

Supports two deployment modes:
- `tondaw` (default): Full Tondaw Flutter web workstation at `/` plus TonaRack at `/modular_synth.html`.
- `tonarack`: Standalone TonaRack WebGL2 modular synthesizer SPA at `/` (no Flutter build required).

Both modes bundle the unified COOP/COEP Service Worker (`sw.js`), stamp `modular_synth.html` with the
content SHA-256 of `tonarack.{js,_bg.wasm}` for Cache-First zero-byte warm reloads, and prune dead
debug symbols, sourcemaps, `.d.ts` declarations, and unreferenced renderer/font files.
"""

from __future__ import annotations

import argparse
from enum import StrEnum
import hashlib
import shutil
import sys
from pathlib import Path
from typing import Final

REPO_ROOT: Final[Path] = Path(__file__).resolve().parent.parent

FLUTTER_WEB_BUILD_REL: Final[Path] = Path("tona") / "build" / "web"
TONDAW_WEB_SRC_REL: Final[Path] = Path("tona") / "web"
TONARACK_SHELL_REL: Final[Path] = Path("modular_synth.html")
TONARACK_BUNDLE_DIR_REL: Final[Path] = Path("out")
TONARACK_BUNDLE_FILES: Final[tuple[str, ...]] = ("tonarack.js", "tonarack_bg.wasm")
TONARACK_SNIPPETS_DIR_NAME: Final[str] = "snippets"
TONARACK_FONTS_REL: Final[Path] = Path("assets") / "fonts"
TONARACK_AUDIO_REL: Final[Path] = Path("assets") / "audio"
TONARACK_REFERENCED_FONTS: Final[tuple[str, ...]] = (
    "FiraSans-Bold.ttf",
    "NotoSansMono-Regular.ttf",
)
DEFAULT_OUTPUT_REL: Final[Path] = Path("dist") / "static-site"

INDEX_FILENAME: Final[str] = "index.html"
SPA_FALLBACK_FILENAME: Final[str] = "404.html"
NO_JEKYLL_FILENAME: Final[str] = ".nojekyll"
SERVICE_WORKER_FILENAME: Final[str] = "sw.js"
FAVICON_SVG_FILENAME: Final[str] = "favicon.svg"
FAVICON_ICO_FILENAME: Final[str] = "favicon.ico"
FLUTTER_BASE_PLACEHOLDER: Final[str] = "$FLUTTER_BASE_HREF"
ROOT_BASE_HREF: Final[str] = "/"
BUILT_BASE_TAG: Final[str] = f'<base href="{ROOT_BASE_HREF}">'
COI_SW_SCRIPT_TAG: Final[str] = f'<script src="{SERVICE_WORKER_FILENAME}"></script>'
HEAD_OPEN_TAG: Final[str] = "<head>"
BUILD_VERSION_PREFIX: Final[str] = 'const BUILD_VERSION = "'
BUNDLE_HASH_HEX_LEN: Final[int] = 12
URL_PATH_SEPARATOR: Final[str] = "/"

PRUNED_SUFFIXES: Final[tuple[str, ...]] = (".gz", ".br", ".symbols", ".map", ".d.ts")
PRUNED_FILENAMES: Final[frozenset[str]] = frozenset(
    {
        ".last_build_id",
        "flutter_service_worker.js",
        "wimp.js",
        "wimp.wasm",
    }
)


class SiteMode(StrEnum):
    """Static site target mode."""

    TONDAW = "tondaw"
    TONARACK = "tonarack"


class StaticSiteError(RuntimeError):
    """Raised when the static site cannot be assembled from the available build outputs."""


def validate_base_href(base_href: str) -> str:
    """Returns `base_href` when it is an absolute URL path with a trailing slash."""
    if not (
        base_href.startswith(URL_PATH_SEPARATOR)
        and base_href.endswith(URL_PATH_SEPARATOR)
    ):
        raise StaticSiteError(
            f"--base-href must start and end with '/': got {base_href!r}"
        )
    if '"' in base_href or "<" in base_href or ">" in base_href:
        raise StaticSiteError(
            f"--base-href contains HTML metacharacters: {base_href!r}"
        )
    return base_href


def compute_tonarack_bundle_version(bundle_sources: list[Path]) -> str:
    """Computes a 12-hex-char SHA-256 content version across `tonarack.js` + `tonarack_bg.wasm`."""
    digest = hashlib.sha256()
    for src in bundle_sources:
        digest.update(src.name.encode("utf-8"))
        digest.update(b"\0")
        with src.open("rb") as fh:
            for chunk in iter(lambda: fh.read(1 << 20), b""):
                digest.update(chunk)
    return digest.hexdigest()[:BUNDLE_HASH_HEX_LEN]


def rewrite_base_href(index_html: str, base_href: str) -> str:
    """Replaces the single root `<base>` tag of the Flutter build and ensures COI `sw.js` bootstrap."""
    normalized = index_html.replace(
        f'<base href="{FLUTTER_BASE_PLACEHOLDER}">', BUILT_BASE_TAG
    )
    occurrences = normalized.count(BUILT_BASE_TAG)
    if occurrences != 1:
        raise StaticSiteError(
            f"expected exactly one {BUILT_BASE_TAG!r} in {INDEX_FILENAME}, found {occurrences}; "
            "build with `flutter build web` using the default base href"
        )
    target_base_tag = f'<base href="{base_href}">'
    if COI_SW_SCRIPT_TAG in normalized:
        return normalized.replace(BUILT_BASE_TAG, target_base_tag, 1)
    return normalized.replace(
        BUILT_BASE_TAG, f"{target_base_tag}\n  {COI_SW_SCRIPT_TAG}", 1
    )


def _stamp_build_version(shell_html: str, bundle_version: str) -> str:
    start = shell_html.find(BUILD_VERSION_PREFIX)
    if start < 0:
        return shell_html
    val_start = start + len(BUILD_VERSION_PREFIX)
    val_end = shell_html.find('";', val_start)
    if val_end < 0:
        return shell_html
    return f"{shell_html[:val_start]}{bundle_version}{shell_html[val_end:]}"


def rewrite_tonarack_shell(
    shell_html: str,
    base_href: str,
    bundle_version: str,
) -> str:
    """Injects `<base href="...">`, COI `sw.js`, and content `BUILD_VERSION` into `modular_synth.html`."""
    stamped = _stamp_build_version(shell_html, bundle_version)
    base_and_sw = f'<base href="{base_href}">\n    {COI_SW_SCRIPT_TAG}'
    if BUILT_BASE_TAG in stamped:
        if COI_SW_SCRIPT_TAG in stamped:
            return stamped.replace(BUILT_BASE_TAG, f'<base href="{base_href}">', 1)
        return stamped.replace(BUILT_BASE_TAG, base_and_sw, 1)
    if HEAD_OPEN_TAG not in stamped:
        raise StaticSiteError(
            f"expected {HEAD_OPEN_TAG!r} in {TONARACK_SHELL_REL} to inject <base href>"
        )
    return stamped.replace(HEAD_OPEN_TAG, f"{HEAD_OPEN_TAG}\n    {base_and_sw}", 1)


def _require_file(path: Path) -> Path:
    if not path.is_file():
        raise StaticSiteError(f"missing build output: {path}")
    return path


def _require_dir(path: Path) -> Path:
    if not path.is_dir():
        raise StaticSiteError(f"missing build output directory: {path}")
    return path


def _ignore_static_bloat(_directory: str, names: list[str]) -> set[str]:
    return {
        name
        for name in names
        if name in PRUNED_FILENAMES or name.endswith(PRUNED_SUFFIXES)
    }


def _copy_tonarack_assets(
    bundle_dir: Path,
    bundle_sources: list[Path],
    font_sources: list[Path],
    audio_dir: Path,
    output_dir: Path,
) -> None:
    bundle_out = output_dir / TONARACK_BUNDLE_DIR_REL
    bundle_out.mkdir(parents=True, exist_ok=True)
    for source in bundle_sources:
        shutil.copy2(source, bundle_out / source.name)
    snippets = bundle_dir / TONARACK_SNIPPETS_DIR_NAME
    if snippets.is_dir():
        shutil.copytree(
            snippets,
            bundle_out / TONARACK_SNIPPETS_DIR_NAME,
            ignore=_ignore_static_bloat,
        )

    fonts_out = output_dir / TONARACK_FONTS_REL
    fonts_out.mkdir(parents=True, exist_ok=True)
    for font_src in font_sources:
        shutil.copy2(font_src, fonts_out / font_src.name)

    shutil.copytree(
        audio_dir,
        output_dir / TONARACK_AUDIO_REL,
        ignore=_ignore_static_bloat,
        dirs_exist_ok=True,
    )


def assemble_static_site(
    repo_root: Path,
    output_dir: Path,
    base_href: str,
    mode: SiteMode = SiteMode.TONDAW,
) -> list[str]:
    """Copies every site file for `mode` into `output_dir` and returns relative paths written."""
    base_href = validate_base_href(base_href)
    shell_source = _require_file(repo_root / TONARACK_SHELL_REL)
    sw_source = _require_file(repo_root / TONDAW_WEB_SRC_REL / SERVICE_WORKER_FILENAME)
    bundle_dir = _require_dir(repo_root / TONARACK_BUNDLE_DIR_REL)
    bundle_sources = [
        _require_file(bundle_dir / name) for name in TONARACK_BUNDLE_FILES
    ]
    fonts_dir = _require_dir(repo_root / TONARACK_FONTS_REL)
    font_sources = [
        _require_file(fonts_dir / font_name) for font_name in TONARACK_REFERENCED_FONTS
    ]
    audio_dir = _require_dir(repo_root / TONARACK_AUDIO_REL)
    bundle_version = compute_tonarack_bundle_version(bundle_sources)
    rack_html = rewrite_tonarack_shell(
        shell_source.read_text(encoding="utf-8"), base_href, bundle_version
    )

    if mode == SiteMode.TONDAW:
        flutter_build = _require_dir(repo_root / FLUTTER_WEB_BUILD_REL)
        src_index = repo_root / TONDAW_WEB_SRC_REL / INDEX_FILENAME
        index_source = (
            src_index
            if src_index.is_file()
            else _require_file(flutter_build / INDEX_FILENAME)
        )
        index_html = rewrite_base_href(
            index_source.read_text(encoding="utf-8"), base_href
        )
        if output_dir.exists():
            shutil.rmtree(output_dir)
        shutil.copytree(flutter_build, output_dir, ignore=_ignore_static_bloat)
        (output_dir / INDEX_FILENAME).write_text(index_html, encoding="utf-8")
        (output_dir / SPA_FALLBACK_FILENAME).write_text(index_html, encoding="utf-8")
        (output_dir / TONARACK_SHELL_REL).write_text(rack_html, encoding="utf-8")
    elif mode == SiteMode.TONARACK:
        favicon_source = _require_file(repo_root / FAVICON_SVG_FILENAME)
        if output_dir.exists():
            shutil.rmtree(output_dir)
        output_dir.mkdir(parents=True, exist_ok=True)
        (output_dir / INDEX_FILENAME).write_text(rack_html, encoding="utf-8")
        (output_dir / SPA_FALLBACK_FILENAME).write_text(rack_html, encoding="utf-8")
        (output_dir / TONARACK_SHELL_REL).write_text(rack_html, encoding="utf-8")
        shutil.copy2(favicon_source, output_dir / FAVICON_SVG_FILENAME)
        favicon_ico_source = repo_root / FAVICON_ICO_FILENAME
        if favicon_ico_source.is_file():
            shutil.copy2(favicon_ico_source, output_dir / FAVICON_ICO_FILENAME)
    else:
        raise StaticSiteError(f"unsupported static site mode: {mode!r}")

    shutil.copy2(sw_source, output_dir / SERVICE_WORKER_FILENAME)
    (output_dir / NO_JEKYLL_FILENAME).write_text("", encoding="utf-8")
    _copy_tonarack_assets(
        bundle_dir, bundle_sources, font_sources, audio_dir, output_dir
    )

    return sorted(
        str(path.relative_to(output_dir))
        for path in output_dir.rglob("*")
        if path.is_file()
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--mode",
        type=SiteMode,
        choices=tuple(SiteMode),
        default=SiteMode.TONDAW,
        help="static site mode: 'tondaw' (Tondaw + TonaRack) or 'tonarack' (standalone TonaRack SPA)",
    )
    parser.add_argument(
        "--base-href",
        default=ROOT_BASE_HREF,
        help="URL path the site is served from, e.g. /my-repo/ for a GitHub project page",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=REPO_ROOT / DEFAULT_OUTPUT_REL,
        help=f"output directory (default: {DEFAULT_OUTPUT_REL})",
    )
    args = parser.parse_args(argv)
    try:
        written = assemble_static_site(
            REPO_ROOT, args.output, args.base_href, mode=args.mode
        )
    except (StaticSiteError, OSError) as err:
        print(f"Error assembling static site: {err}", file=sys.stderr)
        return 1
    total_bytes = sum((args.output / rel).stat().st_size for rel in written)
    print(
        f"Wrote {len(written)} files ({total_bytes / 1_000_000:.1f} MB) to {args.output} "
        f"for mode={args.mode} base_href={args.base_href}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
