#!/usr/bin/env python3
"""Assemble a server-less static site (`tondaw` or standalone `tonarack`) for GitHub Pages.

Supports two deployment modes:
- `tondaw` (default): Full Tondaw Flutter web workstation at `/` plus TonaRack at `/modular_synth.html`.
- `tonarack`: Standalone TonaRack WebGL2 modular synthesizer SPA at `/` (no Flutter build required).

Both modes bundle the unified COOP/COEP Service Worker (`sw.js`) so `SharedArrayBuffer`,
`wasm-bindgen-rayon`, and dedicated real-time `AudioWorklet` rings run natively on headerless
static hosts such as GitHub Pages, including `/<repo>/` Project Pages subpaths and `404.html` SPA routes.
"""

from __future__ import annotations

import argparse
from enum import StrEnum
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
TONARACK_FONT_SUFFIXES: Final[frozenset[str]] = frozenset({".ttf", ".otf", ".woff2"})
DEFAULT_OUTPUT_REL: Final[Path] = Path("target") / "static-site"

INDEX_FILENAME: Final[str] = "index.html"
SPA_FALLBACK_FILENAME: Final[str] = "404.html"
NO_JEKYLL_FILENAME: Final[str] = ".nojekyll"
SERVICE_WORKER_FILENAME: Final[str] = "sw.js"
FAVICON_SVG_FILENAME: Final[str] = "favicon.svg"
PRECOMPRESSED_SUFFIX: Final[str] = ".gz"
ROOT_BASE_HREF: Final[str] = "/"
BUILT_BASE_TAG: Final[str] = f'<base href="{ROOT_BASE_HREF}">'
COI_SW_SCRIPT_TAG: Final[str] = f'<script src="{SERVICE_WORKER_FILENAME}"></script>'
HEAD_OPEN_TAG: Final[str] = "<head>"
URL_PATH_SEPARATOR: Final[str] = "/"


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


def rewrite_base_href(index_html: str, base_href: str) -> str:
    """Replaces the single root `<base>` tag of the Flutter build and ensures COI `sw.js` bootstrap."""
    occurrences = index_html.count(BUILT_BASE_TAG)
    if occurrences != 1:
        raise StaticSiteError(
            f"expected exactly one {BUILT_BASE_TAG!r} in {INDEX_FILENAME}, found {occurrences}; "
            "build with `flutter build web` using the default base href"
        )
    target_base_tag = f'<base href="{base_href}">'
    if COI_SW_SCRIPT_TAG in index_html:
        return index_html.replace(BUILT_BASE_TAG, target_base_tag, 1)
    return index_html.replace(
        BUILT_BASE_TAG, f"{target_base_tag}\n  {COI_SW_SCRIPT_TAG}", 1
    )


def rewrite_tonarack_shell(shell_html: str, base_href: str) -> str:
    """Injects `<base href="...">` into `modular_synth.html` so subpath and `404.html` routes resolve."""
    base_tag = f'<base href="{base_href}">'
    if BUILT_BASE_TAG in shell_html:
        return shell_html.replace(BUILT_BASE_TAG, base_tag, 1)
    if HEAD_OPEN_TAG not in shell_html:
        raise StaticSiteError(
            f"expected {HEAD_OPEN_TAG!r} in {TONARACK_SHELL_REL} to inject {base_tag!r}"
        )
    return shell_html.replace(HEAD_OPEN_TAG, f"{HEAD_OPEN_TAG}\n    {base_tag}", 1)


def _require_file(path: Path) -> Path:
    if not path.is_file():
        raise StaticSiteError(f"missing build output: {path}")
    return path


def _require_dir(path: Path) -> Path:
    if not path.is_dir():
        raise StaticSiteError(f"missing build output directory: {path}")
    return path


def _skip_precompressed(_directory: str, names: list[str]) -> set[str]:
    return {name for name in names if name.endswith(PRECOMPRESSED_SUFFIX)}


def _copy_tonarack_assets(
    bundle_dir: Path,
    bundle_sources: list[Path],
    fonts_dir: Path,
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
            ignore=_skip_precompressed,
        )

    fonts_out = output_dir / TONARACK_FONTS_REL
    fonts_out.mkdir(parents=True, exist_ok=True)
    for font in sorted(fonts_dir.iterdir()):
        if font.is_file() and font.suffix.lower() in TONARACK_FONT_SUFFIXES:
            shutil.copy2(font, fonts_out / font.name)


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
    rack_html = rewrite_tonarack_shell(
        shell_source.read_text(encoding="utf-8"), base_href
    )

    if mode == SiteMode.TONDAW:
        flutter_build = _require_dir(repo_root / FLUTTER_WEB_BUILD_REL)
        index_source = _require_file(flutter_build / INDEX_FILENAME)
        if output_dir.exists():
            shutil.rmtree(output_dir)
        shutil.copytree(flutter_build, output_dir, ignore=_skip_precompressed)

        index_html = rewrite_base_href(
            index_source.read_text(encoding="utf-8"), base_href
        )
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
    else:
        raise StaticSiteError(f"unsupported static site mode: {mode!r}")

    shutil.copy2(sw_source, output_dir / SERVICE_WORKER_FILENAME)
    (output_dir / NO_JEKYLL_FILENAME).write_text("", encoding="utf-8")
    _copy_tonarack_assets(bundle_dir, bundle_sources, fonts_dir, output_dir)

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
