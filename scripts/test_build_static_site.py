"""Unit tests for the server-less static site assembler (`tondaw` + standalone `tonarack`)."""

from __future__ import annotations

from pathlib import Path

import pytest
from build_static_site import (
    BUILT_BASE_TAG,
    COI_SW_SCRIPT_TAG,
    FAVICON_SVG_FILENAME,
    FLUTTER_WEB_BUILD_REL,
    INDEX_FILENAME,
    NO_JEKYLL_FILENAME,
    SERVICE_WORKER_FILENAME,
    SPA_FALLBACK_FILENAME,
    TONARACK_AUDIO_REL,
    TONARACK_BUNDLE_DIR_REL,
    TONARACK_BUNDLE_FILES,
    TONARACK_FONTS_REL,
    TONARACK_REFERENCED_FONTS,
    TONARACK_SHELL_REL,
    TONDAW_WEB_SRC_REL,
    REPO_ROOT,
    SiteMode,
    StaticSiteError,
    assemble_static_site,
    compute_tonarack_bundle_version,
    rewrite_base_href,
    rewrite_tonarack_shell,
    validate_base_href,
)

PROJECT_BASE_HREF = "/project-page/"


def _write_tonarack_inputs(root: Path) -> None:
    root.mkdir(parents=True, exist_ok=True)
    (root / TONARACK_SHELL_REL).write_text(
        '<!DOCTYPE html>\n<html>\n<head>\n  <meta charset="UTF-8">\n</head>\n'
        '<body><script type="module">\nconst BUILD_VERSION = "20261130_r44";\n</script></body>\n</html>\n',
        encoding="utf-8",
    )
    (root / FAVICON_SVG_FILENAME).write_text("<svg/>", encoding="utf-8")
    daw_web = root / TONDAW_WEB_SRC_REL
    daw_web.mkdir(parents=True, exist_ok=True)
    (daw_web / SERVICE_WORKER_FILENAME).write_text(
        "// coi + cache sw\n", encoding="utf-8"
    )
    bundle = root / TONARACK_BUNDLE_DIR_REL
    (bundle / "snippets" / "a").mkdir(parents=True, exist_ok=True)
    (bundle / TONARACK_BUNDLE_FILES[0]).write_bytes(
        b"export default function init() {}\n"
    )
    (bundle / TONARACK_BUNDLE_FILES[1]).write_bytes(b"\0asm\x01\x00\x00\x00tonarack")
    (bundle / "tonarack.js.gz").write_bytes(b"gz")
    (bundle / "tonarack.js.br").write_bytes(b"br")
    (bundle / "tonarack.d.ts").write_text("export {};\n", encoding="utf-8")
    (bundle / "snippets" / "a" / "inline0.js").write_text("// s\n", encoding="utf-8")
    fonts = root / TONARACK_FONTS_REL
    fonts.mkdir(parents=True, exist_ok=True)
    for font_name in TONARACK_REFERENCED_FONTS:
        (fonts / font_name).write_bytes(b"font")
    (fonts / "UnusedExtraFont.ttf").write_bytes(b"unused-font")
    (fonts / "OFL.txt").write_text("license\n", encoding="utf-8")
    audio = root / TONARACK_AUDIO_REL
    audio.mkdir(parents=True, exist_ok=True)
    (audio / "kick_demo.wav").write_bytes(b"RIFF\x24\x00\x00\x00WAVE")
    (audio / "kick_demo.wav.gz").write_bytes(b"gz")


def _write_fake_repo(root: Path) -> None:
    _write_tonarack_inputs(root)
    web = root / FLUTTER_WEB_BUILD_REL
    (web / "pkg").mkdir(parents=True, exist_ok=True)
    (web / "canvaskit").mkdir(parents=True, exist_ok=True)
    (web / INDEX_FILENAME).write_text(
        f"<html><head>{BUILT_BASE_TAG}</head></html>", encoding="utf-8"
    )
    (web / "main.dart.js").write_text("// app\n", encoding="utf-8")
    (web / "flutter.js.map").write_text("{}", encoding="utf-8")
    (web / "flutter_service_worker.js").write_text("", encoding="utf-8")
    (web / ".last_build_id").write_text("abc", encoding="utf-8")
    (web / "canvaskit" / "skwasm.wasm").write_bytes(b"\0asm")
    (web / "canvaskit" / "skwasm.wasm.symbols").write_bytes(b"sym" * 100)
    (web / "canvaskit" / "wimp.wasm").write_bytes(b"\0asm")
    (web / "pkg" / "engine.wasm").write_bytes(b"\0asm")
    (web / "pkg" / "engine.d.ts").write_text("export {};\n", encoding="utf-8")
    (web / "pkg" / "engine.wasm.gz").write_bytes(b"gz")
    (web / "pkg" / "engine.wasm.br").write_bytes(b"br")


def test_assembles_tondaw_site_prunes_bloat_and_stamps_bundle_hash(
    tmp_path: Path,
) -> None:
    repo = tmp_path / "repo"
    _write_fake_repo(repo)
    out = tmp_path / "site"

    written = assemble_static_site(repo, out, PROJECT_BASE_HREF, mode=SiteMode.TONDAW)

    expected_base = f'<base href="{PROJECT_BASE_HREF}">'
    expected_ver = compute_tonarack_bundle_version(
        [repo / TONARACK_BUNDLE_DIR_REL / name for name in TONARACK_BUNDLE_FILES]
    )
    index_html = (out / INDEX_FILENAME).read_text(encoding="utf-8")
    rack_html = (out / TONARACK_SHELL_REL).read_text(encoding="utf-8")
    assert expected_base in index_html
    assert COI_SW_SCRIPT_TAG in index_html
    assert expected_base in rack_html
    assert COI_SW_SCRIPT_TAG in rack_html
    assert f'const BUILD_VERSION = "{expected_ver}";' in rack_html
    assert (out / SPA_FALLBACK_FILENAME).read_text(encoding="utf-8") == index_html
    assert (out / NO_JEKYLL_FILENAME).is_file()
    assert (out / SERVICE_WORKER_FILENAME).read_text(
        encoding="utf-8"
    ) == "// coi + cache sw\n"
    for name in TONARACK_BUNDLE_FILES:
        assert (out / TONARACK_BUNDLE_DIR_REL / name).is_file()
    assert (out / TONARACK_BUNDLE_DIR_REL / "snippets" / "a" / "inline0.js").is_file()
    for font_name in TONARACK_REFERENCED_FONTS:
        assert (out / TONARACK_FONTS_REL / font_name).is_file()
    assert (out / TONARACK_AUDIO_REL / "kick_demo.wav").is_file()
    assert not (out / TONARACK_AUDIO_REL / "kick_demo.wav.gz").exists()
    assert not (out / TONARACK_FONTS_REL / "UnusedExtraFont.ttf").exists()
    assert not (out / TONARACK_FONTS_REL / "OFL.txt").exists()
    # Dead symbols, sourcemaps, .d.ts, .gz, .br, .last_build_id, flutter_service_worker.js, and wimp.* pruned.
    assert not any(
        rel.endswith((".gz", ".br", ".symbols", ".map", ".d.ts"))
        or rel.endswith(("flutter_service_worker.js", ".last_build_id", "wimp.wasm"))
        for rel in written
    )
    assert (out / "canvaskit" / "skwasm.wasm").is_file()
    # Source files stay untouched.
    assert BUILT_BASE_TAG in (repo / FLUTTER_WEB_BUILD_REL / INDEX_FILENAME).read_text(
        encoding="utf-8"
    )
    assert expected_base not in (repo / TONARACK_SHELL_REL).read_text(encoding="utf-8")


def test_assembles_standalone_tonarack_site_without_flutter_build(
    tmp_path: Path,
) -> None:
    repo = tmp_path / "repo"
    _write_tonarack_inputs(repo)
    assert not (repo / FLUTTER_WEB_BUILD_REL).exists()
    out = tmp_path / "site_rack"

    written = assemble_static_site(repo, out, PROJECT_BASE_HREF, mode=SiteMode.TONARACK)

    expected_base = f'<base href="{PROJECT_BASE_HREF}">'
    index_html = (out / INDEX_FILENAME).read_text(encoding="utf-8")
    fallback_html = (out / SPA_FALLBACK_FILENAME).read_text(encoding="utf-8")
    alias_html = (out / TONARACK_SHELL_REL).read_text(encoding="utf-8")
    assert expected_base in index_html
    assert COI_SW_SCRIPT_TAG in index_html
    assert fallback_html == index_html
    assert alias_html == index_html
    assert (out / NO_JEKYLL_FILENAME).is_file()
    assert (out / FAVICON_SVG_FILENAME).is_file()
    assert (out / SERVICE_WORKER_FILENAME).read_text(
        encoding="utf-8"
    ) == "// coi + cache sw\n"
    for name in TONARACK_BUNDLE_FILES:
        assert (out / TONARACK_BUNDLE_DIR_REL / name).is_file()
    assert (out / TONARACK_AUDIO_REL / "kick_demo.wav").is_file()
    assert "main.dart.js" not in written
    assert not any(rel.endswith((".gz", ".br")) for rel in written)


def test_reassembly_replaces_stale_output(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    _write_fake_repo(repo)
    out = tmp_path / "site"
    out.mkdir()
    (out / "stale.txt").write_text("old\n", encoding="utf-8")

    assemble_static_site(repo, out, "/")

    assert not (out / "stale.txt").exists()


def test_missing_tonarack_bundle_or_sw_fails_loudly(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    _write_tonarack_inputs(repo)
    (repo / TONDAW_WEB_SRC_REL / SERVICE_WORKER_FILENAME).unlink()

    with pytest.raises(StaticSiteError, match="missing build output"):
        assemble_static_site(
            repo, tmp_path / "site_missing_sw", "/", mode=SiteMode.TONARACK
        )

    _write_tonarack_inputs(repo)
    (repo / TONARACK_BUNDLE_DIR_REL / TONARACK_BUNDLE_FILES[1]).unlink()
    with pytest.raises(StaticSiteError, match="missing build output"):
        assemble_static_site(
            repo, tmp_path / "site_missing_wasm", "/", mode=SiteMode.TONARACK
        )


@pytest.mark.parametrize("bad", ["repo/", "/repo", "", '/a"b/', "/<x>/"])
def test_rejects_malformed_base_href(bad: str) -> None:
    with pytest.raises(StaticSiteError):
        validate_base_href(bad)


def test_rewrite_requires_exactly_one_root_base_tag_or_head_tag() -> None:
    with pytest.raises(StaticSiteError, match="found 0"):
        rewrite_base_href("<html></html>", PROJECT_BASE_HREF)
    with pytest.raises(StaticSiteError, match="found 2"):
        rewrite_base_href(BUILT_BASE_TAG * 2, PROJECT_BASE_HREF)
    with pytest.raises(StaticSiteError, match="<head>"):
        rewrite_tonarack_shell(
            "<html><body>no head</body></html>", PROJECT_BASE_HREF, "deadbeefcafe"
        )


def test_validation_failure_preserves_existing_output_dir(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    _write_fake_repo(repo)
    out = tmp_path / "site"
    out.mkdir()
    sentinel = out / "existing_valid.html"
    sentinel.write_text("keep-me\n", encoding="utf-8")

    # Missing required referenced font must fail before wiping `out`.
    missing_font = repo / TONARACK_FONTS_REL / TONARACK_REFERENCED_FONTS[0]
    missing_font.unlink()
    with pytest.raises(StaticSiteError, match="missing build output"):
        assemble_static_site(repo, out, "/", mode=SiteMode.TONDAW)
    assert sentinel.read_text(encoding="utf-8") == "keep-me\n"

    # Restore font, break `<base>` tag in Flutter index.html -> must still preserve `out`.
    missing_font.write_bytes(b"font")
    (repo / FLUTTER_WEB_BUILD_REL / INDEX_FILENAME).write_text(
        "<html><head></head></html>", encoding="utf-8"
    )
    with pytest.raises(StaticSiteError, match="found 0"):
        assemble_static_site(repo, out, "/", mode=SiteMode.TONDAW)
    assert sentinel.read_text(encoding="utf-8") == "keep-me\n"


def test_all_tondaw_browser_catalog_samples_exist_in_web_samples() -> None:
    browser_models = (
        REPO_ROOT
        / "tona"
        / "lib"
        / "src"
        / "features"
        / "browser"
        / "browser_models.dart"
    )
    web_samples = REPO_ROOT / TONDAW_WEB_SRC_REL / "samples"
    text = browser_models.read_text(encoding="utf-8")
    prefix = "samplePath: 'assets/samples/"
    found: list[str] = []
    pos = 0
    while True:
        idx = text.find(prefix, pos)
        if idx < 0:
            break
        start = idx + len(prefix)
        end = text.find("'", start)
        assert end > start, "unterminated samplePath literal"
        found.append(text[start:end])
        pos = end + 1
    assert len(found) >= 6, f"expected >= 6 browser catalog samples, got {found}"
    missing = [name for name in found if not (web_samples / name).is_file()]
    assert not missing, f"missing sample WAVs in {web_samples}: {missing}"
