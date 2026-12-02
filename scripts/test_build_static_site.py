"""Unit tests for the server-less static site assembler in `build_static_site.py`."""

from __future__ import annotations

from pathlib import Path

import pytest
from build_static_site import (
    BUILT_BASE_TAG,
    FLUTTER_WEB_BUILD_REL,
    INDEX_FILENAME,
    NO_JEKYLL_FILENAME,
    SPA_FALLBACK_FILENAME,
    TONARACK_BUNDLE_DIR_REL,
    TONARACK_BUNDLE_FILES,
    TONARACK_FONTS_REL,
    TONARACK_SHELL_REL,
    StaticSiteError,
    assemble_static_site,
    rewrite_base_href,
    validate_base_href,
)

PROJECT_BASE_HREF = "/project-page/"


def _write_fake_repo(root: Path) -> None:
    web = root / FLUTTER_WEB_BUILD_REL
    (web / "pkg").mkdir(parents=True)
    (web / INDEX_FILENAME).write_text(
        f"<html><head>{BUILT_BASE_TAG}</head></html>", encoding="utf-8"
    )
    (web / "main.dart.js").write_text("// app\n", encoding="utf-8")
    (web / "pkg" / "engine.wasm").write_bytes(b"\0asm")
    (web / "pkg" / "engine.wasm.gz").write_bytes(b"gz")
    (root / TONARACK_SHELL_REL).write_text("<html>rack</html>", encoding="utf-8")
    bundle = root / TONARACK_BUNDLE_DIR_REL
    (bundle / "snippets" / "a").mkdir(parents=True)
    for name in TONARACK_BUNDLE_FILES:
        (bundle / name).write_bytes(b"bundle")
    (bundle / "tonarack.js.gz").write_bytes(b"gz")
    (bundle / "snippets" / "a" / "inline0.js").write_text("// s\n", encoding="utf-8")
    fonts = root / TONARACK_FONTS_REL
    fonts.mkdir(parents=True)
    (fonts / "Mono.ttf").write_bytes(b"font")
    (fonts / "OFL.txt").write_text("license\n", encoding="utf-8")


def test_assembles_site_with_project_base_href(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    _write_fake_repo(repo)
    out = tmp_path / "site"

    written = assemble_static_site(repo, out, PROJECT_BASE_HREF)

    expected_base = f'<base href="{PROJECT_BASE_HREF}">'
    assert expected_base in (out / INDEX_FILENAME).read_text(encoding="utf-8")
    assert (out / SPA_FALLBACK_FILENAME).read_text(encoding="utf-8") == (
        out / INDEX_FILENAME
    ).read_text(encoding="utf-8")
    assert (out / NO_JEKYLL_FILENAME).is_file()
    assert (out / TONARACK_SHELL_REL).is_file()
    for name in TONARACK_BUNDLE_FILES:
        assert (out / TONARACK_BUNDLE_DIR_REL / name).is_file()
    assert (out / TONARACK_BUNDLE_DIR_REL / "snippets" / "a" / "inline0.js").is_file()
    assert (out / TONARACK_FONTS_REL / "Mono.ttf").is_file()
    assert not (out / TONARACK_FONTS_REL / "OFL.txt").exists()
    assert not any(rel.endswith(".gz") for rel in written)
    # The source build is left untouched so `tona-server` keeps serving it from `/`.
    assert BUILT_BASE_TAG in (repo / FLUTTER_WEB_BUILD_REL / INDEX_FILENAME).read_text(
        encoding="utf-8"
    )


def test_reassembly_replaces_stale_output(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    _write_fake_repo(repo)
    out = tmp_path / "site"
    out.mkdir()
    (out / "stale.txt").write_text("old\n", encoding="utf-8")

    assemble_static_site(repo, out, "/")

    assert not (out / "stale.txt").exists()


def test_missing_tonarack_bundle_fails_loudly(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    _write_fake_repo(repo)
    (repo / TONARACK_BUNDLE_DIR_REL / TONARACK_BUNDLE_FILES[1]).unlink()

    with pytest.raises(StaticSiteError, match="missing build output"):
        assemble_static_site(repo, tmp_path / "site", "/")


@pytest.mark.parametrize("bad", ["repo/", "/repo", "", '/a"b/', "/<x>/"])
def test_rejects_malformed_base_href(bad: str) -> None:
    with pytest.raises(StaticSiteError):
        validate_base_href(bad)


def test_rewrite_requires_exactly_one_root_base_tag() -> None:
    with pytest.raises(StaticSiteError, match="found 0"):
        rewrite_base_href("<html></html>", PROJECT_BASE_HREF)
    with pytest.raises(StaticSiteError, match="found 2"):
        rewrite_base_href(BUILT_BASE_TAG * 2, PROJECT_BASE_HREF)
