#!/usr/bin/env python3
"""Codegen freshness checks invoked by `scripts/lint_hygiene.py`."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from typing import Final

WORKER_EXPECTED_JS: Final[tuple[str, ...]] = (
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

WEB_EMBEDDING_EXPECTED_JS: Final[tuple[str, ...]] = (
    "shared/audio_fade.js",
    "shared/worklet_polyfills.js",
    "audio_engine_worklet/app.js",
    "audio_engine_worklet/worklet_processor.js",
    "tona_live_embed/app.js",
    "tona_live_embed/worklet_processor.js",
)

SDK_WORKLET_EXPECTED_PAIRS: Final[tuple[tuple[str, str], ...]] = (
    ("worklet.js", "worklet.mjs"),
    ("worklet.d.ts", "worklet.d.mts"),
)

STRAY_SDK_SUFFIXES: Final[tuple[str, ...]] = (".js", ".mjs", ".cjs", ".d.ts", ".d.mts")


def _resolve_tsc_cmd(repo_root: Path) -> list[str]:
    """Resolve the workspace TypeScript compiler (`node_modules` -> sibling `web/node_modules` -> Node -> PATH)."""
    for candidate in (
        repo_root / "node_modules" / ".bin" / "tsc",
        repo_root.parent / "web" / "node_modules" / ".bin" / "tsc",
    ):
        if candidate.is_file():
            return [str(candidate)]
    node_bin = shutil.which("node")
    if node_bin:
        try:
            probe = subprocess.run(
                [
                    node_bin,
                    "-e",
                    "process.stdout.write(require.resolve('typescript/bin/tsc'))",
                ],
                cwd=repo_root,
                capture_output=True,
                text=True,
                stdin=subprocess.DEVNULL,
            )
            if probe.returncode == 0 and probe.stdout.strip():
                resolved = Path(probe.stdout.strip())
                if resolved.is_file():
                    return [node_bin, str(resolved)]
        except OSError as err:
            print(f"  ⚠  Node TypeScript probe failed: {err}")
    found = shutil.which("tsc")
    if found:
        return [found]
    return ["npx", "--yes", "--package=typescript", "tsc"]


def compare_compiled_js_outputs(
    out_dir: Path,
    committed_dir: Path,
    expected_rel_js: tuple[str, ...],
    display_prefix: str,
) -> list[str]:
    """Compare compiled JS files against committed copies and reject unlisted extra outputs."""
    mismatches: list[str] = []
    expected_set = frozenset(expected_rel_js)

    for rel_js in expected_rel_js:
        compiled_path = out_dir / rel_js
        committed_path = committed_dir / rel_js
        if not compiled_path.is_file():
            mismatches.append(f"  missing compiled output: {compiled_path}")
            continue
        if not committed_path.is_file():
            mismatches.append(f"  missing committed file: {committed_path}")
            continue
        compiled_bytes = compiled_path.read_bytes()
        committed_bytes = committed_path.read_bytes()
        if compiled_bytes.replace(b"\r\n", b"\n") != committed_bytes.replace(
            b"\r\n", b"\n"
        ):
            mismatches.append(
                f"  drift in {display_prefix}/{rel_js} "
                f"(compiled={len(compiled_bytes)}B vs committed={len(committed_bytes)}B)"
            )

    if out_dir.is_dir():
        actual_rel_js = sorted(
            p.relative_to(out_dir).as_posix()
            for p in out_dir.rglob("*.js")
            if p.is_file()
        )
        for rel_js in actual_rel_js:
            if rel_js not in expected_set:
                mismatches.append(
                    f"  unexpected compiled output not registered in lint_hygiene_codegen.py: "
                    f"{display_prefix}/{rel_js}"
                )

    return mismatches


def find_stray_sdk_build_artifacts(sdk_src_dir: Path) -> list[str]:
    """Report any compiled `.js` / `.d.ts` artifacts accidentally emitted inside `src/sdk/`."""
    if not sdk_src_dir.is_dir():
        return []
    stray: list[str] = []
    for entry in sorted(sdk_src_dir.iterdir()):
        if not entry.is_file():
            continue
        name = entry.name
        if any(name.endswith(suffix) for suffix in STRAY_SDK_SUFFIXES):
            stray.append(
                f"  stray compiled artifact in src/sdk/{name} (use outDir, never emit in-place)"
            )
    return stray


def compare_sdk_worklet_outputs(out_dir: Path, pkg_dir: Path) -> list[str]:
    """Verify compiled `src/sdk/worklet.ts` matches `examples/web_embedding/pkg/worklet.{mjs,d.mts}`."""
    mismatches: list[str] = []
    for emitted_name, pkg_name in SDK_WORKLET_EXPECTED_PAIRS:
        compiled_path = out_dir / emitted_name
        committed_path = pkg_dir / pkg_name
        if not compiled_path.is_file():
            mismatches.append(f"  missing compiled SDK output: {compiled_path}")
            continue
        if not committed_path.is_file():
            mismatches.append(f"  missing packaged SDK file: {committed_path}")
            continue
        compiled_bytes = compiled_path.read_bytes()
        committed_bytes = committed_path.read_bytes()
        if compiled_bytes.replace(b"\r\n", b"\n") != committed_bytes.replace(
            b"\r\n", b"\n"
        ):
            mismatches.append(
                f"  drift in examples/web_embedding/pkg/{pkg_name} "
                f"(compiled={len(compiled_bytes)}B vs committed={len(committed_bytes)}B)"
            )
    return mismatches


def check_examples_catalog_codegen() -> bool:
    """Verify `tona/assets/examples_catalog.json` matches all playable `.tona` examples."""
    print("=== Examples catalog codegen (`build_examples_catalog.py --check`) ===")
    repo_root = Path(__file__).resolve().parent.parent
    script_path = repo_root / "scripts" / "build_examples_catalog.py"
    try:
        res = subprocess.run(
            ["python3", "-B", str(script_path), "--check"],
            cwd=repo_root,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
        )
    except OSError as err:
        print(f"  ⚠  Failed to execute build_examples_catalog.py: {err}")
        return True

    if res.returncode != 0:
        if res.stdout:
            print(res.stdout.strip())
        if res.stderr:
            print(res.stderr.strip())
        print(
            "^^^ tona/assets/examples_catalog.json out of date. Run `python3 -B scripts/build_examples_catalog.py` to update."
        )
        return True

    print("  ✓ clean")
    return False


def check_dart_protocol_codegen() -> bool:
    """Verify that the generated Dart protocol is up to date."""
    print("=== Dart protocol codegen (`gen_dart_protocol --check`) ===")
    repo_root = Path(__file__).resolve().parent.parent
    cmd = [
        "cargo",
        "run",
        "-j",
        "2",
        "-p",
        "tona-studio-protocol",
        "--features",
        "dev-tools",
        "--bin",
        "gen_dart_protocol",
        "--",
        "--check",
    ]
    try:
        res = subprocess.run(
            cmd,
            cwd=repo_root,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
        )
    except OSError as err:
        print(f"  ⚠  Failed to execute cargo: {err}")
        return True

    if res.returncode != 0:
        if res.stdout:
            print(res.stdout.strip())
        if res.stderr:
            print(res.stderr.strip())
        print(
            "^^^ Generated Dart protocol out of date. Run `cargo run -p tona-studio-protocol --features dev-tools --bin gen_dart_protocol` to update."
        )
        return True

    print("  ✓ clean")
    return False


def check_reference_docs_codegen() -> bool:
    """Verify that the generated Tona reference docs are up to date."""
    print("=== Reference docs codegen (`gen_reference_docs --check`) ===")
    repo_root = Path(__file__).resolve().parent.parent
    cmd = [
        "cargo",
        "run",
        "-j",
        "4",
        "-p",
        "tonalang",
        "--features",
        "server,dev-tools",
        "--bin",
        "gen_reference_docs",
        "--",
        "--check",
    ]
    try:
        res = subprocess.run(
            cmd,
            cwd=repo_root,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
        )
    except OSError as err:
        print(f"  ⚠  Failed to execute cargo: {err}")
        return True

    if res.returncode != 0:
        if res.stdout:
            print(res.stdout.strip())
        if res.stderr:
            print(res.stderr.strip())
        print(
            "^^^ Reference docs out of date. Run `cargo run -p tonalang --features server,dev-tools --bin gen_reference_docs` to update."
        )
        return True

    print("  ✓ clean")
    return False


def _run_tsc_to_dir(
    repo_root: Path, tsconfig_rel: str, out_dir: Path, fix_hint: str
) -> bool:
    cmd = [*_resolve_tsc_cmd(repo_root), "-p", tsconfig_rel, "--outDir", str(out_dir)]
    try:
        res = subprocess.run(
            cmd,
            cwd=repo_root,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
        )
    except OSError as err:
        print(f"  ⚠  Failed to execute tsc: {err}")
        return True

    if res.returncode != 0:
        if res.stdout:
            print(res.stdout.strip())
        if res.stderr:
            print(res.stderr.strip())
        print(f"^^^ {fix_hint}")
        return True
    return False


def check_worker_js_codegen() -> bool:
    """Verify that all compiled worker JS files in tona/web/ match src/worker/*.ts."""
    print("=== Worker TypeScript codegen (`tsc -p tsconfig.worker.json`) ===")
    repo_root = Path(__file__).resolve().parent.parent
    out_dir = repo_root / "target" / "lint_worker_check"
    fix_hint = "Compiled worker JS in tona/web/ out of date with src/worker/. Run `npm run build:worker` to update."
    shutil.rmtree(out_dir, ignore_errors=True)
    try:
        if _run_tsc_to_dir(repo_root, "tsconfig.worker.json", out_dir, fix_hint):
            return True
        mismatches = compare_compiled_js_outputs(
            out_dir,
            repo_root / "tona" / "web",
            WORKER_EXPECTED_JS,
            "tona/web",
        )
        if mismatches:
            for msg in mismatches:
                print(msg)
            print(f"^^^ {fix_hint}")
            return True
        print("  ✓ clean")
        return False
    finally:
        shutil.rmtree(out_dir, ignore_errors=True)


def check_web_embedding_js_codegen() -> bool:
    """Verify that compiled JS in examples/web_embedding/ matches *.ts sources."""
    print(
        "=== Web embedding TypeScript codegen (`tsc -p examples/web_embedding/tsconfig.json`) ==="
    )
    repo_root = Path(__file__).resolve().parent.parent
    out_dir = repo_root / "target" / "lint_web_embedding_check"
    fix_hint = "Committed JS in examples/web_embedding/ out of date. Run `npm run build:embed`."
    shutil.rmtree(out_dir, ignore_errors=True)
    try:
        if _run_tsc_to_dir(
            repo_root, "examples/web_embedding/tsconfig.json", out_dir, fix_hint
        ):
            return True
        mismatches = compare_compiled_js_outputs(
            out_dir,
            repo_root / "examples" / "web_embedding",
            WEB_EMBEDDING_EXPECTED_JS,
            "examples/web_embedding",
        )
        if mismatches:
            for msg in mismatches:
                print(msg)
            print(f"^^^ {fix_hint}")
            return True
        print("  ✓ clean")
        return False
    finally:
        shutil.rmtree(out_dir, ignore_errors=True)


def check_sdk_worklet_codegen() -> bool:
    """Verify `src/sdk/worklet.ts` matches `examples/web_embedding/pkg/worklet.{mjs,d.mts}` cleanly."""
    print("=== SDK worklet TypeScript codegen (`tsc -p tsconfig.sdk.json`) ===")
    repo_root = Path(__file__).resolve().parent.parent
    out_dir = repo_root / "target" / "lint_sdk_worklet_check"
    fix_hint = "Packaged SDK worklet in examples/web_embedding/pkg/ out of date. Run `node scripts/finalize_tonband_wasm_pkg.mjs`."
    shutil.rmtree(out_dir, ignore_errors=True)
    try:
        stray = find_stray_sdk_build_artifacts(repo_root / "src" / "sdk")
        if _run_tsc_to_dir(repo_root, "tsconfig.sdk.json", out_dir, fix_hint):
            return True
        mismatches = [
            *stray,
            *compare_sdk_worklet_outputs(
                out_dir, repo_root / "examples" / "web_embedding" / "pkg"
            ),
        ]
        if mismatches:
            for msg in mismatches:
                print(msg)
            print(f"^^^ {fix_hint}")
            return True
        print("  ✓ clean")
        return False
    finally:
        shutil.rmtree(out_dir, ignore_errors=True)
