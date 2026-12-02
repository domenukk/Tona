#!/usr/bin/env python3
"""Assemble a server-less static site (Tondaw + TonaRack) for hosts such as GitHub Pages.

The site is the Flutter web build plus the TonaRack WebGL2 shell and its WASM bundle. It needs no
`tona-server`: the DAW engine runs in the in-browser worker, and TonaRack falls back to its
single-threaded audio backend when the host cannot send COOP/COEP headers. Features that need a
server (live collaboration sessions, shared sample storage, the AI co-producer) are unavailable.
"""

from __future__ import annotations

import argparse
import shutil
import sys
from pathlib import Path
from typing import Final

REPO_ROOT: Final[Path] = Path(__file__).resolve().parent.parent

FLUTTER_WEB_BUILD_REL: Final[Path] = Path("tona") / "build" / "web"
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
PRECOMPRESSED_SUFFIX: Final[str] = ".gz"
ROOT_BASE_HREF: Final[str] = "/"
BUILT_BASE_TAG: Final[str] = f'<base href="{ROOT_BASE_HREF}">'
URL_PATH_SEPARATOR: Final[str] = "/"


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
        raise StaticSiteError(f"--base-href contains HTML metacharacters: {base_href!r}")
    return base_href


def rewrite_base_href(index_html: str, base_href: str) -> str:
    """Replaces the single root `<base>` tag of the Flutter build with `base_href`."""
    occurrences = index_html.count(BUILT_BASE_TAG)
    if occurrences != 1:
        raise StaticSiteError(
            f"expected exactly one {BUILT_BASE_TAG!r} in {INDEX_FILENAME}, found {occurrences}; "
            "build with `flutter build web` using the default base href"
        )
    return index_html.replace(BUILT_BASE_TAG, f'<base href="{base_href}">')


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


def assemble_static_site(repo_root: Path, output_dir: Path, base_href: str) -> list[str]:
    """Copies every site file into `output_dir` and returns the relative paths written."""
    base_href = validate_base_href(base_href)
    flutter_build = _require_dir(repo_root / FLUTTER_WEB_BUILD_REL)
    index_source = _require_file(flutter_build / INDEX_FILENAME)
    shell_source = _require_file(repo_root / TONARACK_SHELL_REL)
    bundle_dir = _require_dir(repo_root / TONARACK_BUNDLE_DIR_REL)
    bundle_sources = [_require_file(bundle_dir / name) for name in TONARACK_BUNDLE_FILES]
    fonts_dir = _require_dir(repo_root / TONARACK_FONTS_REL)

    if output_dir.exists():
        shutil.rmtree(output_dir)
    shutil.copytree(flutter_build, output_dir, ignore=_skip_precompressed)

    index_html = rewrite_base_href(index_source.read_text(encoding="utf-8"), base_href)
    (output_dir / INDEX_FILENAME).write_text(index_html, encoding="utf-8")
    (output_dir / SPA_FALLBACK_FILENAME).write_text(index_html, encoding="utf-8")
    (output_dir / NO_JEKYLL_FILENAME).write_text("", encoding="utf-8")

    shutil.copy2(shell_source, output_dir / TONARACK_SHELL_REL)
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

    return sorted(
        str(path.relative_to(output_dir))
        for path in output_dir.rglob("*")
        if path.is_file()
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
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
        written = assemble_static_site(REPO_ROOT, args.output, args.base_href)
    except (StaticSiteError, OSError) as err:
        print(f"Error assembling static site: {err}", file=sys.stderr)
        return 1
    total_bytes = sum((args.output / rel).stat().st_size for rel in written)
    print(
        f"Wrote {len(written)} files ({total_bytes / 1_000_000:.1f} MB) to {args.output} "
        f"for base href {args.base_href}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
