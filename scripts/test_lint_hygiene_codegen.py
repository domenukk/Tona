"""Tests for exhaustive TypeScript codegen hygiene and DAW worker JS sync."""

from __future__ import annotations

import gzip
import os
import subprocess
from pathlib import Path

import pytest

from lint_hygiene_codegen import (
    SDK_WORKLET_EXPECTED_PAIRS,
    WEB_EMBEDDING_EXPECTED_JS,
    WORKER_EXPECTED_JS,
    check_examples_catalog_codegen,
    check_sdk_worklet_codegen,
    check_web_embedding_js_codegen,
    compare_compiled_js_outputs,
    compare_sdk_worklet_outputs,
    find_stray_sdk_build_artifacts,
)
import build_examples_catalog
from sync_daw_worker_js import (
    precompress_flutter_web_bundles,
    sync_worker_js_files,
)

REPO_ROOT = Path(__file__).resolve().parent.parent
EXPECTED_SEVEN_WORKERS = (
    "live_session_bridge.js",
    "sw.js",
    "telemetry_decoder.js",
    "tona_rust_worklet.js",
    "tona_studio_worker.js",
    "tonband.js",
    "vocal_models.js",
    "wasm_plugin_host.js",
    "web_video_muxer.js",
)


def _populate_files(base: Path, entries: dict[str, bytes]) -> None:
    for rel, payload in entries.items():
        target = base / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(payload)


def test_worker_expected_js_covers_all_production_worker_sources() -> None:
    assert WORKER_EXPECTED_JS == EXPECTED_SEVEN_WORKERS
    worker_dir = REPO_ROOT / "src" / "worker"
    prod_ts_js = tuple(
        sorted(
            f"{p.stem}.js"
            for p in worker_dir.glob("*.ts")
            if not p.name.endswith(".test.ts") and not p.name.endswith(".d.ts")
        )
    )
    assert WORKER_EXPECTED_JS == prod_ts_js


def test_compare_compiled_js_outputs_passes_when_identical(tmp_path: Path) -> None:
    out_dir = tmp_path / "out"
    committed_dir = tmp_path / "committed"
    files = {name: f"// {name}\n".encode() for name in WORKER_EXPECTED_JS}
    _populate_files(out_dir, files)
    _populate_files(committed_dir, files)
    assert (
        compare_compiled_js_outputs(
            out_dir, committed_dir, WORKER_EXPECTED_JS, "tona/web"
        )
        == []
    )


def test_compare_compiled_js_outputs_detects_drift_missing_and_unexpected_extra(
    tmp_path: Path,
) -> None:
    out_dir = tmp_path / "out"
    committed_dir = tmp_path / "committed"
    files = {name: f"// {name}\n".encode() for name in WORKER_EXPECTED_JS}
    _populate_files(out_dir, files)
    _populate_files(committed_dir, files)

    (committed_dir / "telemetry_decoder.js").write_bytes(b"// stale\n")
    (committed_dir / "web_video_muxer.js").unlink()
    (out_dir / "live_session_bridge.js").unlink()
    (out_dir / "unregistered_helper.js").write_bytes(b"// surprise\n")

    mismatches = compare_compiled_js_outputs(
        out_dir, committed_dir, WORKER_EXPECTED_JS, "tona/web"
    )
    joined = "\n".join(mismatches)
    assert "drift in tona/web/telemetry_decoder.js" in joined
    assert "missing committed file:" in joined and "web_video_muxer.js" in joined
    assert "missing compiled output:" in joined and "live_session_bridge.js" in joined
    assert (
        "unexpected compiled output" in joined
        and "tona/web/unregistered_helper.js" in joined
    )


def test_find_stray_sdk_build_artifacts_flags_inplace_emits(tmp_path: Path) -> None:
    sdk_dir = tmp_path / "sdk"
    sdk_dir.mkdir()
    (sdk_dir / "worklet.ts").write_text("export const X = 1;\n", encoding="utf-8")
    assert find_stray_sdk_build_artifacts(sdk_dir) == []

    (sdk_dir / "worklet.js").write_text("export const X = 1;\n", encoding="utf-8")
    (sdk_dir / "worklet.d.ts").write_text(
        "export declare const X = 1;\n", encoding="utf-8"
    )
    stray = find_stray_sdk_build_artifacts(sdk_dir)
    assert len(stray) == 2
    assert "src/sdk/worklet.d.ts" in stray[0]
    assert "src/sdk/worklet.js" in stray[1]


def test_compare_sdk_worklet_outputs_detects_drift_and_passes_when_equal(
    tmp_path: Path,
) -> None:
    out_dir = tmp_path / "out"
    pkg_dir = tmp_path / "pkg"
    _populate_files(
        out_dir,
        {
            SDK_WORKLET_EXPECTED_PAIRS[0][0]: b"export const K = 768;\n",
            SDK_WORKLET_EXPECTED_PAIRS[1][0]: b"export declare const K = 768;\n",
        },
    )
    _populate_files(
        pkg_dir,
        {
            SDK_WORKLET_EXPECTED_PAIRS[0][1]: b"export const K = 768;\n",
            SDK_WORKLET_EXPECTED_PAIRS[1][1]: b"export declare const K = 768;\n",
        },
    )
    assert compare_sdk_worklet_outputs(out_dir, pkg_dir) == []

    (pkg_dir / "worklet.d.mts").write_bytes(b"export declare const K = 460;\n")
    mismatches = compare_sdk_worklet_outputs(out_dir, pkg_dir)
    assert len(mismatches) == 1
    assert "drift in examples/web_embedding/pkg/worklet.d.mts" in mismatches[0]


def test_live_sdk_worklet_and_web_embedding_codegen_gates_pass(
    tmp_path: Path,
) -> None:
    assert len(WEB_EMBEDDING_EXPECTED_JS) == 6
    assert check_sdk_worklet_codegen() is False
    assert check_web_embedding_js_codegen() is False
    assert check_examples_catalog_codegen() is False

    stale_catalog = tmp_path / "stale_catalog.json"
    stale_catalog.write_text('{"schema_version":1,"count":0}\n', encoding="utf-8")
    assert build_examples_catalog.main(["--check", "--output", str(stale_catalog)]) == 1
    assert build_examples_catalog.main(["--output", str(stale_catalog)]) == 0
    assert build_examples_catalog.main(["--check", "--output", str(stale_catalog)]) == 0


def test_sync_worker_js_files_copies_all_seven_and_fails_on_missing(
    tmp_path: Path,
) -> None:
    web_dir = tmp_path / "web"
    build_dir = tmp_path / "build_web"
    _populate_files(
        web_dir, {name: f"/* {name} */".encode() for name in WORKER_EXPECTED_JS}
    )

    # No-op when Flutter build/web directory does not exist yet.
    assert sync_worker_js_files(web_dir, build_dir) == []

    build_dir.mkdir()
    synced = sync_worker_js_files(web_dir, build_dir)
    assert tuple(synced) == WORKER_EXPECTED_JS
    for name in WORKER_EXPECTED_JS:
        assert (build_dir / name).read_bytes() == (web_dir / name).read_bytes()

    (web_dir / "web_video_muxer.js").unlink()
    with pytest.raises(FileNotFoundError, match="web_video_muxer.js"):
        sync_worker_js_files(web_dir, build_dir)


def _decompress_brotli(br_path: Path) -> bytes:
    script = """
const fs = require("node:fs");
const zlib = require("node:zlib");
process.stdout.write(zlib.brotliDecompressSync(fs.readFileSync(process.argv[1])));
"""
    return subprocess.run(
        ["node", "-e", script, str(br_path)],
        check=True,
        capture_output=True,
    ).stdout


def test_precompress_flutter_web_bundles_generates_level9_sidecars_and_skips_fresh(
    tmp_path: Path,
) -> None:
    build_dir = tmp_path / "build_web"
    assert precompress_flutter_web_bundles(build_dir) == []

    wasm_payload = b"\x00asm\x01\x00\x00\x00" + (b"tonband-dsp-frame-" * 2048)
    js_payload = b"self.onmessage = () => {};\n" * 256
    _populate_files(
        build_dir,
        {
            "main.dart.wasm": wasm_payload,
            "canvaskit/skwasm.wasm": wasm_payload,
            "tona_rust_worklet.js": js_payload,
        },
    )

    written = precompress_flutter_web_bundles(build_dir)
    assert written == [
        "main.dart.wasm.gz",
        "main.dart.wasm.br",
        "canvaskit/skwasm.wasm.gz",
        "canvaskit/skwasm.wasm.br",
        "tona_rust_worklet.js.gz",
        "tona_rust_worklet.js.br",
    ]
    for rel, raw in (
        ("main.dart.wasm", wasm_payload),
        ("canvaskit/skwasm.wasm", wasm_payload),
        ("tona_rust_worklet.js", js_payload),
    ):
        src = build_dir / rel
        gz = build_dir / f"{rel}.gz"
        br = build_dir / f"{rel}.br"
        assert gz.is_file()
        assert gz.stat().st_size < len(raw)
        assert gz.stat().st_mtime_ns >= src.stat().st_mtime_ns
        assert gzip.decompress(gz.read_bytes()) == raw
        assert br.is_file()
        assert br.stat().st_size < len(raw)
        assert br.stat().st_mtime_ns >= src.stat().st_mtime_ns
        assert _decompress_brotli(br) == raw

    # Second run is an incremental no-op while sidecars are fresh.
    assert precompress_flutter_web_bundles(build_dir) == []

    # Updating the source with a strictly newer mtime triggers regeneration of both sidecars.
    updated_wasm = wasm_payload + b"v2-payload"
    src_wasm = build_dir / "main.dart.wasm"
    src_wasm.write_bytes(updated_wasm)
    gz_wasm = build_dir / "main.dart.wasm.gz"
    br_wasm = build_dir / "main.dart.wasm.br"
    bumped_ns = (
        max(gz_wasm.stat().st_mtime_ns, br_wasm.stat().st_mtime_ns) + 1_000_000_000
    )
    os.utime(src_wasm, ns=(bumped_ns, bumped_ns))

    rewritten = precompress_flutter_web_bundles(build_dir)
    assert rewritten == ["main.dart.wasm.gz", "main.dart.wasm.br"]
    assert gzip.decompress(gz_wasm.read_bytes()) == updated_wasm
    assert _decompress_brotli(br_wasm) == updated_wasm
    assert gz_wasm.stat().st_mtime_ns >= src_wasm.stat().st_mtime_ns
    assert br_wasm.stat().st_mtime_ns >= src_wasm.stat().st_mtime_ns
