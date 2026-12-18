"""Structural and safety invariants for `.github/workflows/release.yml`."""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import tomllib
from pathlib import Path

import pytest
import yaml
from verify_release_packages import (
    PUBLISHABLE_CRATES,
    UNPACKED_CHECK_MATRIX,
    WORKSTATION_PATH_PATTERNS,
    PublishableCrate,
    VerificationError,
    audit_crate_tarball,
    check_crate_msrv_floor,
    check_dep_table,
    parse_rust_version,
    repo_uses_reftable,
    stage_non_git_workspace,
    verify_workspace_publishable_partition,
)

REPO_ROOT = Path(__file__).resolve().parent.parent
RELEASE_WORKFLOW_PATH = REPO_ROOT / ".github" / "workflows" / "release.yml"
JUSTFILE_PATH = REPO_ROOT / "Justfile"
CARGO_LOCK_PATH = REPO_ROOT / "Cargo.lock"
PACKAGE_JSON_PATH = REPO_ROOT / "package.json"
PUBSPEC_PATH = REPO_ROOT / "tona" / "pubspec.yaml"

EXPECTED_JOBS = (
    "verify-release-readiness",
    "build-web-bundles",
    "publish-npm",
    "publish-crates",
    "github-release",
)
EXPECTED_TIER1_LEAF_CRATES = (
    "tonband-macros",
    "vut-derive",
    "vut-core",
    "tona-studio-protocol",
    "tonarack-common",
)
VUT_FAMILY_CRATES = frozenset({"vut-core", "vut-derive", "vut", "vut-audio"})
MAX_JOB_TIMEOUT_MINUTES = 120


def _load_release_workflow() -> tuple[str, dict[str, object]]:
    raw = RELEASE_WORKFLOW_PATH.read_text(encoding="utf-8")
    parsed = yaml.safe_load(raw)
    assert isinstance(parsed, dict)
    return raw, parsed


def test_release_workflow_triggers_permissions_and_timeouts() -> None:
    raw, wf = _load_release_workflow()
    for label, pattern in WORKSTATION_PATH_PATTERNS:
        assert (
            pattern.search(raw) is None
        ), f"release.yml leaked {label} workstation path"

    # PyYAML 1.1 parses bare `on:` as boolean `True`.
    triggers = wf.get("on", wf.get(True))
    assert isinstance(triggers, dict)
    push_cfg = triggers.get("push")
    assert isinstance(push_cfg, dict)
    assert push_cfg.get("tags") == ["v[0-9]+.[0-9]+.[0-9]*"]

    dispatch_cfg = triggers.get("workflow_dispatch")
    assert dispatch_cfg == {}

    assert wf.get("permissions") == {"contents": "read"}

    jobs = wf.get("jobs")
    assert isinstance(jobs, dict)
    assert tuple(jobs.keys()) == EXPECTED_JOBS
    for job_name, job_cfg in jobs.items():
        assert isinstance(job_cfg, dict), job_name
        timeout = job_cfg.get("timeout-minutes")
        assert (
            isinstance(timeout, int) and 1 <= timeout <= MAX_JOB_TIMEOUT_MINUTES
        ), job_name


def test_release_workflow_crate_order_and_tool_versions_match_ssot() -> None:
    _, wf = _load_release_workflow()
    env = wf.get("env")
    assert isinstance(env, dict)

    order_str = env.get("CRATE_PUBLISH_ORDER")
    assert isinstance(order_str, str)
    workflow_order = tuple(order_str.split())
    ssot_order = tuple(crate.name for crate in PUBLISHABLE_CRATES)
    assert workflow_order == ssot_order

    tier1_str = env.get("TIER1_CRATES")
    assert isinstance(tier1_str, str)
    tier1_order = tuple(tier1_str.split())
    assert tier1_order == EXPECTED_TIER1_LEAF_CRATES
    assert workflow_order[: len(EXPECTED_TIER1_LEAF_CRATES)] == tier1_order

    cli_ver = env.get("WASM_BINDGEN_CLI_VERSION")
    assert isinstance(cli_ver, str) and cli_ver
    justfile_text = JUSTFILE_PATH.read_text(encoding="utf-8")
    assert (
        f"cargo install wasm-bindgen-cli --version {cli_ver} --locked" in justfile_text
    )

    cargo_lock = tomllib.loads(CARGO_LOCK_PATH.read_text(encoding="utf-8"))
    lock_versions = [
        pkg["version"]
        for pkg in cargo_lock["package"]
        if pkg.get("name") == "wasm-bindgen"
    ]
    assert lock_versions == [cli_ver]


def test_release_workflow_live_publish_steps_are_strictly_tag_gated() -> None:
    _, wf = _load_release_workflow()
    jobs = wf.get("jobs")
    assert isinstance(jobs, dict)

    live_tag_cond = (
        "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')"
    )

    npm_job = jobs["publish-npm"]
    assert isinstance(npm_job, dict)
    assert npm_job.get("permissions") == {"contents": "read", "id-token": "write"}
    npm_steps = npm_job.get("steps")
    assert isinstance(npm_steps, list)
    live_npm = [
        s
        for s in npm_steps
        if isinstance(s, dict)
        and isinstance(s.get("run"), str)
        and "npm publish" in s["run"]
        and "--dry-run" not in s["run"]
    ]
    assert len(live_npm) == 1
    assert live_npm[0].get("if") == live_tag_cond
    assert "--provenance" in live_npm[0]["run"]
    assert "npm view" in live_npm[0]["run"]
    assert "already published on npmjs.org" in live_npm[0]["run"]
    assert "NPM_TOKEN" in live_npm[0]["run"]
    assert "not yet published on npmjs.org" in live_npm[0]["run"]

    crates_job = jobs["publish-crates"]
    assert isinstance(crates_job, dict)
    crates_steps = crates_job.get("steps")
    assert isinstance(crates_steps, list)
    live_crates = [
        s
        for s in crates_steps
        if isinstance(s, dict)
        and isinstance(s.get("run"), str)
        and "cargo publish" in s["run"]
        and "--dry-run" not in s["run"]
    ]
    assert len(live_crates) == 1
    assert live_crates[0].get("if") == live_tag_cond
    assert "https://index.crates.io/" in live_crates[0]["run"]
    assert "already published on crates.io" in live_crates[0]["run"]
    for step in crates_steps:
        if (
            isinstance(step, dict)
            and isinstance(step.get("run"), str)
            and "cargo publish" in step["run"]
        ):
            assert (
                "--locked" not in step["run"]
            ), "cargo publish must not pass --locked with workspace patches/path deps"

    readiness_runs = "\n".join(
        s["run"]
        for s in jobs["verify-release-readiness"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    assert "release_licenses_and_readmes_test" in readiness_runs
    assert "cargo check --workspace --locked" in readiness_runs

    gh_rel_job = jobs["github-release"]
    assert isinstance(gh_rel_job, dict)
    assert gh_rel_job.get("if") == live_tag_cond
    assert gh_rel_job.get("permissions") == {"contents": "write"}
    gh_rel_needs = gh_rel_job.get("needs")
    assert gh_rel_needs == [
        "build-web-bundles",
        "publish-crates",
    ], f"github-release must be decoupled from publish-npm, got needs={gh_rel_needs!r}"


def test_repo_manifest_versions_align_with_release_gate() -> None:
    pkg_version = json.loads(PACKAGE_JSON_PATH.read_text(encoding="utf-8"))["version"]
    assert isinstance(pkg_version, str) and pkg_version

    manifest_paths = sorted((REPO_ROOT / "crates").glob("*/Cargo.toml"))
    assert len(manifest_paths) >= 28
    vut_versions: set[str] = set()
    for manifest in manifest_paths:
        pkg_tbl = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]
        crate_name = pkg_tbl["name"]
        crate_ver = pkg_tbl["version"]
        if crate_name in VUT_FAMILY_CRATES:
            assert isinstance(crate_ver, str) and crate_ver
            vut_versions.add(crate_ver)
        else:
            assert crate_ver == pkg_version, f"{manifest}: {crate_ver} != {pkg_version}"
    assert len(vut_versions) == 1, f"VUT family versions diverged: {vut_versions}"

    changelog_text = (REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    assert f"## [{pkg_version}] -" in changelog_text
    assert f"## [{pkg_version}] - Unreleased" not in changelog_text

    sdk_pkg = json.loads(
        (REPO_ROOT / "examples/web_embedding/pkg/package.json").read_text(
            encoding="utf-8"
        )
    )
    assert sdk_pkg["version"] == pkg_version

    pubspec_text = PUBSPEC_PATH.read_text(encoding="utf-8")
    match = re.search(r"^version:\s*([^\s+]+)", pubspec_text, re.MULTILINE)
    assert match is not None and match.group(1) == pkg_version

    for rel_path, pattern in (
        ("android/app/build.gradle.kts", r'versionName\s*=\s*"([^"]+)"'),
        (
            "android/app/src/main/AndroidManifest.xml",
            r'android:versionName="([^"]+)"',
        ),
    ):
        android_text = (REPO_ROOT / rel_path).read_text(encoding="utf-8")
        android_match = re.search(pattern, android_text)
        assert android_match is not None and android_match.group(1) == pkg_version


def test_rust_ci_workflow_structure_and_caching() -> None:
    rust_wf_path = REPO_ROOT / ".github" / "workflows" / "rust.yml"
    doc = yaml.safe_load(rust_wf_path.read_text(encoding="utf-8"))
    assert isinstance(doc, dict)
    assert doc.get("permissions") == {"contents": "read"}

    jobs = doc.get("jobs")
    assert isinstance(jobs, dict)
    expected_jobs = {
        "build",
        "rustdoc",
        "typescript-and-vitest",
        "web-embedding-e2e",
        "flutter-daw",
        "cross-os-check",
    }
    assert set(jobs.keys()) == expected_jobs

    for job_name, job_cfg in jobs.items():
        assert isinstance(job_cfg, dict), job_name
        timeout = job_cfg.get("timeout-minutes")
        assert (
            isinstance(timeout, int) and 10 <= timeout <= MAX_JOB_TIMEOUT_MINUTES
        ), job_name
    assert jobs["build"]["timeout-minutes"] >= 90

    for rust_job in (
        "build",
        "rustdoc",
        "typescript-and-vitest",
        "flutter-daw",
        "cross-os-check",
    ):
        steps = jobs[rust_job]["steps"]
        assert any(
            isinstance(s, dict) and s.get("uses") == "Swatinem/rust-cache@v2"
            for s in steps
        ), f"{rust_job} missing Swatinem/rust-cache@v2"
        assert not any(
            isinstance(s, dict)
            and isinstance(s.get("run"), str)
            and "cargo install wasm-bindgen-cli" in s["run"]
            for s in steps
        ), f"{rust_job} still compiles wasm-bindgen-cli from source"

    assert jobs["web-embedding-e2e"].get("needs") == "typescript-and-vitest"
    e2e_uses = [
        s.get("uses") for s in jobs["web-embedding-e2e"]["steps"] if isinstance(s, dict)
    ]
    assert "actions/download-artifact@v4" in e2e_uses

    build_runs = "\n".join(
        s["run"]
        for s in jobs["build"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    assert "-p tonarack --bin tonarack_bin" in build_runs
    for required_pkg in (
        "libjack-jackd2-dev",
        "cmake",
        "python3-yaml",
    ):
        assert required_pkg in build_runs, f"rust.yml build missing {required_pkg}"
    assert (
        "libusb-1.0-0-dev" not in build_runs
    ), "pure-Rust nusb removes libusb-1.0-0-dev"
    assert (
        'cargo +"${TONA_NIGHTLY_TOOLCHAIN}" fmt --manifest-path "crates/$c/Cargo.toml" --check'
        in build_runs
    )
    assert "scripts/lint_hygiene.py --no-ts" in build_runs

    ts_runs = "\n".join(
        s["run"]
        for s in jobs["typescript-and-vitest"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    assert "scripts/lint_hygiene.py --ts-only" in ts_runs

    rustdoc_runs = "\n".join(
        s["run"]
        for s in jobs["rustdoc"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    assert "cargo doc --workspace --no-deps" in rustdoc_runs
    assert "tonband-au-host tonband-clap-host tonband-plugin-host" in rustdoc_runs
    assert "-p tona-compiler" in rustdoc_runs
    assert jobs["rustdoc"]["timeout-minutes"] >= 60
    assert jobs["cross-os-check"]["timeout-minutes"] >= 90

    cross_os_runs = "\n".join(
        s["run"]
        for s in jobs["cross-os-check"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    assert "sudo " not in cross_os_runs, "cross-os-check must not run sudo on Windows"
    assert "tonalang/server,tonalang/mp3" in cross_os_runs

    flutter_runs = "\n".join(
        s["run"]
        for s in jobs["flutter-daw"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    assert "flutter build web --wasm --release --no-web-resources-cdn" in flutter_runs
    assert "tonalang/server,tonalang/mp3" in flutter_runs
    assert "ffmpeg" in flutter_runs
    pages_wf_path = REPO_ROOT / ".github" / "workflows" / "pages.yml"
    pages_doc = yaml.safe_load(pages_wf_path.read_text(encoding="utf-8"))
    assert isinstance(pages_doc, dict)
    pages_triggers = pages_doc.get("on", pages_doc.get(True))
    assert isinstance(pages_triggers, dict)
    pages_push = pages_triggers.get("push")
    assert isinstance(pages_push, dict)
    assert pages_push.get("branches") == ["main"]
    assert (
        "tags" not in pages_push
    ), "pages.yml must not trigger on tag refs rejected by github-pages protection"

    _, rel_wf = _load_release_workflow()
    rel_jobs = rel_wf.get("jobs")
    assert isinstance(rel_jobs, dict)
    rel_web_runs = "\n".join(
        s["run"]
        for s in rel_jobs["build-web-bundles"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    assert "flutter build web --wasm --release --no-web-resources-cdn" in rel_web_runs

    # All three workflows pin the exact same nightly toolchain and omit deprecated --pwa-strategy.
    nightly_pins = {
        "rust.yml": doc.get("env", {}).get("TONA_NIGHTLY_TOOLCHAIN"),
        "pages.yml": pages_doc.get("env", {}).get("TONA_NIGHTLY_TOOLCHAIN"),
        "release.yml": rel_wf.get("env", {}).get("TONA_NIGHTLY_TOOLCHAIN"),
    }
    for wf_name, pin in nightly_pins.items():
        assert isinstance(pin, str) and re.fullmatch(
            r"nightly-\d{4}-\d{2}-\d{2}", pin
        ), f"{wf_name} must pin TONA_NIGHTLY_TOOLCHAIN to nightly-YYYY-MM-DD, got {pin!r}"
    assert (
        len(set(nightly_pins.values())) == 1
    ), f"Workflow TONA_NIGHTLY_TOOLCHAIN pins diverged: {nightly_pins}"
    for wf_name in ("rust.yml", "pages.yml", "release.yml"):
        wf_text = (REPO_ROOT / ".github" / "workflows" / wf_name).read_text(
            encoding="utf-8"
        )
        assert (
            "cargo +nightly " not in wf_text
            and "rustup toolchain install nightly " not in wf_text
        ), f"{wf_name} contains unpinned floating nightly toolchain reference"
        assert (
            "--pwa-strategy" not in wf_text
        ), f"{wf_name} still passes removed Flutter --pwa-strategy flag"


def test_check_dep_table_accepts_string_and_dict_workspace_deps() -> None:
    check_dep_table(
        "tona-video",
        "dependencies",
        {
            "gpu-compute-derive": {"workspace": True},
            "gpu-compute": {"workspace": True, "features": ["wgsl"]},
        },
        {
            "gpu-compute-derive": "0.2.0",
            "gpu-compute": {"version": "0.2.0", "default-features": False},
        },
        is_dev=False,
    )
    with pytest.raises(VerificationError, match="missing workspace dep"):
        check_dep_table(
            "tona-video",
            "dependencies",
            {"nonexistent-dep": {"workspace": True}},
            {},
            is_dev=False,
        )
    with pytest.raises(VerificationError, match="missing workspace dep"):
        check_dep_table(
            "tona-video",
            "dependencies",
            {"wgsl-tmpl": {"workspace": True}},
            {"wgsl-tmpl": "   "},
            is_dev=False,
        )
    with pytest.raises(VerificationError, match="lacks version"):
        check_dep_table(
            "tona-video",
            "dependencies",
            {"unversioned-local": {"workspace": True}},
            {"unversioned-local": {"path": "../foo"}},
            is_dev=False,
        )
    with pytest.raises(VerificationError, match="version `0.1.0` != `0.2.0`"):
        check_dep_table(
            "vut",
            "dependencies",
            {"vut-core": {"path": "../vut-core", "version": "0.1.0"}},
            {},
            is_dev=False,
            sibling_versions={"vut-core": "0.2.0"},
            allowed_earlier_siblings=frozenset({"vut-core"}),
        )
    with pytest.raises(VerificationError, match="violates topological publish order"):
        check_dep_table(
            "vut-core",
            "dependencies",
            {"vut": {"path": "../vut", "version": "0.2.0"}},
            {},
            is_dev=False,
            sibling_versions={"vut": "0.2.0"},
            allowed_earlier_siblings=frozenset(),
        )
    with pytest.raises(VerificationError, match="must specify `path = ...`"):
        check_dep_table(
            "vut-core",
            "dependencies",
            {"tonalang": "0.1.0"},
            {},
            is_dev=False,
            sibling_versions={"tonalang": "0.1.0"},
            allowed_earlier_siblings=frozenset(),
        )
    # Renamed `workspace = true` sibling dep merges `ws_deps[package]` cleanly.
    check_dep_table(
        "tonalang",
        "dependencies",
        {"audio_engine": {"package": "tonband", "workspace": True}},
        {"tonband": {"path": "../tonband", "version": "=0.1.0"}},
        is_dev=False,
        sibling_versions={"tonband": "0.1.0"},
        allowed_earlier_siblings=frozenset({"tonband"}),
    )


def test_unpacked_check_matrix_covers_all_14_publishable_crates() -> None:
    publishable = verify_workspace_publishable_partition()
    assert len(publishable) == 14
    checked_crates = {entry[1] for entry in UNPACKED_CHECK_MATRIX}
    assert checked_crates == {c.name for c in PUBLISHABLE_CRATES}


def test_reftable_stage_mirrors_tracked_files_without_git_dir(tmp_path: Path) -> None:
    import subprocess

    repo_files = tmp_path / "repo_files"
    repo_files.mkdir()
    subprocess.run(
        ["git", "init", "-q", "--ref-format=files"], cwd=repo_files, check=True
    )
    assert repo_uses_reftable(repo_files) is False

    repo = tmp_path / "repo_reftable"
    repo.mkdir()
    subprocess.run(["git", "init", "-q", "--ref-format=reftable"], cwd=repo, check=True)
    assert repo_uses_reftable(repo) is True

    (repo / "src").mkdir()
    (repo / "src" / "lib.rs").write_text("pub const X: u32 = 1;\n", encoding="utf-8")
    (repo / ".gitignore").write_text("ignored.txt\n", encoding="utf-8")
    (repo / "ignored.txt").write_text("ignore me\n", encoding="utf-8")
    subprocess.run(["git", "add", "src/lib.rs", ".gitignore"], cwd=repo, check=True)

    stage = tmp_path / "stage"
    stage_non_git_workspace(repo, stage)
    assert not (stage / ".git").exists()
    assert (stage / "src" / "lib.rs").read_text(
        encoding="utf-8"
    ) == "pub const X: u32 = 1;\n"
    assert not (stage / "ignored.txt").exists()


def test_consumer_smoke_manifest_uses_current_publishable_crate_names() -> None:
    src = (REPO_ROOT / "scripts" / "verify_release_packages.py").read_text(
        encoding="utf-8"
    )
    assert 'vibe_audio = "' not in src
    assert 'vibe_script = "' not in src
    assert 'tona_lang = "' not in src
    assert 'tonband = "{versions["tonband"]}"' in src
    assert 'tonalang = "{versions["tonalang"]}"' in src


def test_release_workflow_linux_deps_timeouts_host_fmt_and_web_archive() -> None:
    _, wf = _load_release_workflow()
    jobs = wf["jobs"]
    assert isinstance(jobs, dict)
    assert jobs["verify-release-readiness"]["timeout-minutes"] >= 90
    assert jobs["build-web-bundles"]["timeout-minutes"] >= 90
    assert jobs["publish-crates"]["timeout-minutes"] >= 90

    readiness_runs = "\n".join(
        s["run"]
        for s in jobs["verify-release-readiness"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    publish_runs = "\n".join(
        s["run"]
        for s in jobs["publish-crates"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    web_runs = "\n".join(
        s["run"]
        for s in jobs["build-web-bundles"]["steps"]
        if isinstance(s, dict) and isinstance(s.get("run"), str)
    )
    for pkg in ("libjack-jackd2-dev", "cmake", "python3-yaml"):
        assert pkg in readiness_runs
        assert pkg in publish_runs
    assert "libusb-1.0-0-dev" not in readiness_runs
    assert "libusb-1.0-0-dev" not in publish_runs
    assert (
        'cargo +"${TONA_NIGHTLY_TOOLCHAIN}" fmt --manifest-path "crates/$c/Cargo.toml" --check'
        in readiness_runs
    )
    assert (
        "tona-web-synth.tar.gz index.html favicon.svg modular_synth.html out/ assets/"
        in web_runs
    )
    assert (REPO_ROOT / "favicon.svg").is_file()


def test_transitive_msrv_floor_guard_accepts_truthful_and_rejects_underdeclared() -> (
    None
):
    assert parse_rust_version("1.95", "test") == (1, 95, 0)
    assert parse_rust_version("1.97.1", "test") == (1, 97, 1)

    rv_map = {
        ("fast_rands", "0.16.1"): "1.93.1",
        ("parking_lot", "0.13.0"): "1.95",
        ("bevy", "0.20.1"): "1.97.1",
        ("tonband", "0.1.0"): "1.93.1",
    }
    assert check_crate_msrv_floor(
        "tonband",
        "1.93.1",
        [("tonband", "0.1.0"), ("fast_rands", "0.16.1")],
        rv_map,
    ) == (1, 93, 1)
    assert check_crate_msrv_floor(
        "tona-studio-native",
        "1.95.0",
        [("tonband", "0.1.0"), ("parking_lot", "0.13.0")],
        rv_map,
    ) == (1, 95, 0)

    with pytest.raises(
        VerificationError, match="lower than transitive default dependency floor"
    ):
        check_crate_msrv_floor(
            "vut",
            "1.89.0",
            [("vut", "0.2.0"), ("bevy", "0.20.1")],
            rv_map,
        )
    with pytest.raises(
        VerificationError, match="lower than transitive default dependency floor"
    ):
        check_crate_msrv_floor(
            "downstream",
            "1.89.0",
            [("tonband", "0.1.0")],
            rv_map,
        )
    with pytest.raises(VerificationError, match="below edition 2024 floor"):
        check_crate_msrv_floor("tiny", "1.80.0", [], rv_map)
    with pytest.raises(VerificationError, match="missing explicit `rust-version`"):
        check_crate_msrv_floor("tiny", None, [], rv_map)


def test_windows_path_leak_scanners_catch_synthetic_paths(tmp_path: Path) -> None:
    import io
    import shutil
    import subprocess
    import tarfile

    win_backslash = "C:" + "\\" + "Users" + "\\" + "alice" + "\\" + "project"
    win_json_escaped = "C:" + "\\\\" + "Users" + "\\\\" + "alice" + "\\\\" + "project"
    win_forward = "d:" + "/" + "users" + "/" + "bob" + "/" + "src/lib.rs"
    clean_drive_text = "Ratio 3:1 and section A: overview"

    win_patterns = [
        p for name, p in WORKSTATION_PATH_PATTERNS if name == "windows_users"
    ]
    assert len(win_patterns) == 1
    assert win_patterns[0].search(win_backslash) is not None
    assert win_patterns[0].search(win_json_escaped) is not None
    assert win_patterns[0].search(win_forward) is not None
    assert win_patterns[0].search(clean_drive_text) is None

    # 1. `audit_crate_tarball` rejects synthetic Windows user path inside packaged source.
    tarball = tmp_path / "synth-0.1.0.crate"
    with tarfile.open(tarball, "w:gz") as tf:
        for rel, body in (
            ("Cargo.toml", '[package]\nname = "synth"\nversion = "0.1.0"\n'),
            ("README.md", "# synth\n"),
            ("LICENSE-MIT", "MIT\n"),
            ("LICENSE-APACHE", "Apache-2.0\n"),
            ("src/lib.rs", f'pub const P: &str = r"{win_backslash}";\n'),
        ):
            payload = body.encode("utf-8")
            info = tarfile.TarInfo(name=f"synth-0.1.0/{rel}")
            info.size = len(payload)
            tf.addfile(info, io.BytesIO(payload))
    with pytest.raises(VerificationError, match="windows_users"):
        audit_crate_tarball(PublishableCrate("synth", "crates/synth"), "0.1.0", tarball)

    # 2. `release.yml` embeds the Windows user-path byte regex in both WASM audit blocks.
    raw_wf, _ = _load_release_workflow()
    win_re_literal = 're.compile(rb"[A-Za-z]:[/\\\\][Uu]sers[/\\\\]")'
    assert raw_wf.count(win_re_literal) == 2

    # 3. `finalize_tonband_wasm_pkg.mjs` `assertZeroPathLeaks` rejects both Windows forms.
    node_bin = shutil.which("node")
    assert node_bin is not None
    clean_file = tmp_path / "clean.js"
    clean_file.write_text(f"// {clean_drive_text}\n", encoding="utf-8")
    leak_bs_file = tmp_path / "leak_bs.js"
    leak_bs_file.write_text(f"// {win_backslash}\n", encoding="utf-8")
    leak_fs_file = tmp_path / "leak_fs.js"
    leak_fs_file.write_text(f"// {win_forward}\n", encoding="utf-8")
    mjs_url = (REPO_ROOT / "scripts" / "finalize_tonband_wasm_pkg.mjs").as_uri()
    probe_js = (
        f"import {{ assertZeroPathLeaks }} from {json.dumps(mjs_url)};"
        f"assertZeroPathLeaks({json.dumps(str(clean_file))});"
        f"for (const bad of [{json.dumps(str(leak_bs_file))}, {json.dumps(str(leak_fs_file))}]) {{"
        "  let caught = false;"
        "  try { assertZeroPathLeaks(bad); } catch (e) { caught = /Workstation path leak/.test(String(e)); }"
        "  if (!caught) { process.exit(1); }"
        "}"
    )
    res = subprocess.run(
        [node_bin, "--input-type=module", "-e", probe_js],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    assert res.returncode == 0, f"node probe failed: {res.stdout}\n{res.stderr}"


def test_all_build_wasm_scripts_are_cross_platform_and_dry_run_cleanly() -> None:
    import os

    pkg = json.loads((REPO_ROOT / "package.json").read_text(encoding="utf-8"))
    npm_bin = shutil.which("npm")
    assert npm_bin is not None
    expected_modes = (
        ("build:wasm", "release", ["tonband-wasm", "tona-studio-wasm"]),
        ("build:wasm:fast", "fast", ["tonband-wasm", "tona-studio-wasm"]),
        ("build:wasm:embed", "embed", ["tonband-wasm"]),
        ("build:wasm:embed:pack", "embed-pack", []),
    )
    for script_name, mode, expected_crates in expected_modes:
        cmd = pkg["scripts"][script_name]
        for posix_only_token in (
            "RUSTFLAGS=",
            "rm -f",
            "$HOME",
            "${",
            "gzip -",
            "if [",
        ):
            assert posix_only_token not in cmd, (
                f"{script_name} contains POSIX-only shell syntax {posix_only_token!r} "
                "that fails under Windows cmd.exe"
            )
        probe_env = {
            **os.environ,
            "CARGO_TARGET_DIR": "   ",
            "CARGO_BUILD_JOBS": "",
            "BINARYEN_CORES": "  ",
        }
        res = subprocess.run(
            [npm_bin, "run", "--silent", script_name, "--", "--dry-run"],
            cwd=REPO_ROOT,
            env=probe_env,
            capture_output=True,
            text=True,
            check=False,
        )
        assert res.returncode == 0, f"{script_name} --dry-run failed: {res.stderr}"
        plan = json.loads(res.stdout.strip())
        assert plan["mode"] == mode
        assert plan["crates"] == expected_crates
        assert plan["buildJobs"] == "4"
        assert plan["binaryenCores"] == "4"
        assert Path(plan["targetDir"]) == (REPO_ROOT / "target").resolve()
        assert 'getrandom_backend="wasm_js"' in plan["rustflagsArgs"]
        assert any(a.startswith("--remap-path-prefix=") for a in plan["rustflagsArgs"])


def test_release_and_pages_workflows_execute_inline_parity_and_respect_env_rules() -> (
    None
):
    import os
    import sys

    _, wf = _load_release_workflow()
    readiness_steps = wf["jobs"]["verify-release-readiness"]["steps"]
    parity_step = next(
        s
        for s in readiness_steps
        if isinstance(s, dict)
        and s.get("name") == "Verify manifest version parity and release tag alignment"
    )
    run_cmd = parity_step["run"]
    assert isinstance(run_cmd, str)
    pkg_version = json.loads(PACKAGE_JSON_PATH.read_text(encoding="utf-8"))["version"]
    env = dict(os.environ)
    env["GIT_REF"] = f"refs/tags/v{pkg_version}"
    res = subprocess.run(
        ["bash", "-euo", "pipefail", "-c", run_cmd],
        cwd=REPO_ROOT,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert (
        res.returncode == 0
    ), f"release.yml inline parity failed ({sys.executable}): {res.stdout}\n{res.stderr}"
    assert f"Verified unified release version {pkg_version}" in res.stdout

    pages_wf_path = REPO_ROOT / ".github" / "workflows" / "pages.yml"
    pages_doc = yaml.safe_load(pages_wf_path.read_text(encoding="utf-8"))
    assert isinstance(pages_doc, dict)
    pages_triggers = pages_doc.get("on", pages_doc.get(True))
    assert isinstance(pages_triggers, dict)
    pages_push = pages_triggers.get("push")
    assert isinstance(pages_push, dict)
    assert pages_push.get("branches") == ["main"]
    assert (
        "tags" not in pages_push
    ), "github-pages environment protection rejects tag refs; deploy from main only"
