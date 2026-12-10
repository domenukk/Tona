#!/usr/bin/env python3
"""Unit tests for `scripts/publish_crates.py` and the `just publish` recipe in Tona."""

from __future__ import annotations

from collections import namedtuple
from datetime import datetime, timezone
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest import mock

sys.dont_write_bytecode = True

SCRIPTS_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import publish_crates as pc  # noqa: E402

DiskUsage = namedtuple("DiskUsage", ["total", "used", "free"])

GIB = pc.GIB_BYTES
PLENTY_DISK = DiskUsage(total=100 * GIB, used=50 * GIB, free=50 * GIB)
LOW_DISK = DiskUsage(total=100 * GIB, used=98 * GIB, free=2 * GIB)
RECOVERED_DISK = DiskUsage(total=100 * GIB, used=90 * GIB, free=10 * GIB)
FIXED_NOW = datetime(2026, 12, 2, 4, 20, 0, tzinfo=timezone.utc)
SAMPLE_429_OUTPUT = (
    "error: failed to publish tonband v0.1.0 to registry at https://crates.io\n"
    "Caused by:\n"
    "  the remote server responded with an error (status 429 Too Many Requests): "
    "You have published too many new crates in a short period of time. "
    "Please try again after Wed, 02 Dec 2026 04:24:43 GMT and see https://crates.io/docs/rate-limits\n"
)


def _make_graph(repo: Path) -> pc.WorkspacePublishGraph:
    waves = (("leaf-a", "vut-core"), ("mid-c",), ("top-d",))
    versions = {
        "leaf-a": "0.1.0",
        "vut-core": "0.2.0",
        "mid-c": "0.1.0",
        "top-d": "0.2.0",
    }
    dirs: dict[str, Path] = {}
    for wave in waves:
        for name in wave:
            cdir = repo / "crates" / name
            cdir.mkdir(parents=True, exist_ok=True)
            dirs[name] = cdir
    return pc.WorkspacePublishGraph(waves=waves, versions=versions, manifest_dirs=dirs)


class TestTonaPublishCrates(unittest.TestCase):
    def test_crates_io_index_path_all_length_buckets(self) -> None:
        self.assertEqual(pc.crates_io_index_path("a"), "1/a")
        self.assertEqual(pc.crates_io_index_path("ab"), "2/ab")
        self.assertEqual(pc.crates_io_index_path("vut"), "3/v/vut")
        self.assertEqual(pc.crates_io_index_path("tonband"), "to/nb/tonband")
        self.assertEqual(pc.crates_io_index_path("vut-audio"), "vu/t-/vut-audio")

    def test_parse_rate_limit_retry_after_handles_rfc2822_fallback_and_non_429(
        self,
    ) -> None:
        wait = pc.parse_rate_limit_retry_after(SAMPLE_429_OUTPUT, now=FIXED_NOW)
        self.assertEqual(wait, 283.0 + pc.RATE_LIMIT_SAFETY_MARGIN_SECONDS)

        past_wait = pc.parse_rate_limit_retry_after(
            SAMPLE_429_OUTPUT,
            now=datetime(2026, 12, 2, 4, 30, 0, tzinfo=timezone.utc),
        )
        self.assertEqual(past_wait, pc.RATE_LIMIT_SAFETY_MARGIN_SECONDS)

        fallback = pc.parse_rate_limit_retry_after(
            "status 429 Too Many Requests without date",
            now=FIXED_NOW,
        )
        self.assertEqual(fallback, pc.DEFAULT_RATE_LIMIT_FALLBACK_SECONDS)
        self.assertIsNone(
            pc.parse_rate_limit_retry_after(
                "error[E0308]: mismatched types", now=FIXED_NOW
            )
        )

    def test_select_steps_supports_mixed_versions_and_filters(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            graph = _make_graph(Path(tmp_str))
            all_steps = pc.select_steps(graph)
            self.assertEqual(
                [(s.wave_idx, s.crate_name, s.version) for s in all_steps],
                [
                    (0, "leaf-a", "0.1.0"),
                    (0, "vut-core", "0.2.0"),
                    (1, "mid-c", "0.1.0"),
                    (2, "top-d", "0.2.0"),
                ],
            )
            picked = pc.select_steps(graph, crates=("top-d", "vut-core"))
            self.assertEqual(
                [(s.wave_idx, s.crate_name, s.version) for s in picked],
                [(0, "vut-core", "0.2.0"), (2, "top-d", "0.2.0")],
            )
            with self.assertRaisesRegex(ValueError, "--wave cannot be combined"):
                pc.select_steps(graph, wave=0, from_wave=1)
            with self.assertRaisesRegex(ValueError, "Unknown or unpublishable crate"):
                pc.select_steps(graph, crates=("nonexistent",))

    def test_publish_cleans_staging_per_crate_retries_429_and_waits_for_index(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp_path = Path(tmp_str)
            graph = _make_graph(tmp_path)
            staging_dir = tmp_path / "target" / "publish-staging"
            published_on_index: set[tuple[str, str]] = {("leaf-a", "0.1.0")}
            index_polls: dict[tuple[str, str], int] = {}
            attempts: dict[str, int] = {}
            slept: list[tuple[float, bool]] = []
            now = [0.0]

            def fake_is_published(name: str, version: str) -> bool:
                key = (name, version)
                if key in published_on_index:
                    return True
                count = index_polls.get(key, 0) + 1
                index_polls[key] = count
                if count >= 3:
                    published_on_index.add(key)
                    return True
                return False

            def fake_run(
                cmd: list[str],
                *,
                cwd: str,
                env: dict[str, str],
            ) -> subprocess.CompletedProcess[str]:
                self.assertEqual(cwd, str(tmp_path))
                self.assertEqual(env[pc.CARGO_TARGET_DIR_ENV], str(staging_dir))
                self.assertEqual(env[pc.CARGO_INCREMENTAL_ENV], "0")
                self.assertEqual(env[pc.CARGO_PROFILE_DEV_DEBUG_ENV], "0")
                self.assertFalse(staging_dir.exists())
                crate_name = cmd[3]
                attempts[crate_name] = attempts.get(crate_name, 0) + 1
                (staging_dir / "debug").mkdir(parents=True)
                (staging_dir / "debug" / "obj.o").write_bytes(b"o")
                if crate_name == "mid-c" and attempts[crate_name] == 1:
                    return subprocess.CompletedProcess(
                        cmd, 101, stdout=SAMPLE_429_OUTPUT, stderr=""
                    )
                return subprocess.CompletedProcess(
                    cmd, 0, stdout="Published\n", stderr=""
                )

            def fake_sleep(seconds: float) -> None:
                slept.append((seconds, staging_dir.exists()))
                now[0] += seconds

            with mock.patch.object(pc, "load_workspace_graph", return_value=graph):
                summary = pc.publish_step_by_step(
                    tmp_path,
                    pc.PublishOptions(
                        dry_run=False,
                        clean_mode=pc.CleanMode.CRATE,
                        index_timeout_seconds=30.0,
                        index_poll_interval_seconds=2.0,
                    ),
                    run_cmd_fn=fake_run,
                    is_published_fn=fake_is_published,
                    disk_usage_fn=lambda _p: PLENTY_DISK,
                    sleep_fn=fake_sleep,
                    monotonic_fn=lambda: now[0],
                    utc_now_fn=lambda: FIXED_NOW,
                )

            self.assertFalse(staging_dir.exists())
            self.assertEqual(summary.skipped, ("leaf-a",))
            self.assertEqual(summary.published, ("vut-core", "mid-c", "top-d"))
            self.assertEqual(attempts["mid-c"], 2)
            self.assertTrue(
                any(
                    secs == 283.0 + pc.RATE_LIMIT_SAFETY_MARGIN_SECONDS and not exists
                    for secs, exists in slept
                )
            )

    def test_low_disk_space_cleans_staging_first_and_fails_early_when_still_insufficient(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp_path = Path(tmp_str)
            staging_dir = tmp_path / "target" / "publish-staging"
            staging_dir.mkdir(parents=True)
            (staging_dir / "huge.bin").write_bytes(b"data")

            readings = iter([LOW_DISK, RECOVERED_DISK])
            free_after = pc._ensure_free_disk_space(
                tmp_path,
                staging_dir,
                4.0,
                disk_usage_fn=lambda _p: next(readings),
            )
            self.assertEqual(free_after, RECOVERED_DISK.free)
            self.assertFalse(staging_dir.exists())

            with self.assertRaisesRegex(RuntimeError, "Insufficient free disk space"):
                pc._ensure_free_disk_space(
                    tmp_path,
                    staging_dir,
                    4.0,
                    disk_usage_fn=lambda _p: LOW_DISK,
                )

    def test_real_tona_workspace_has_14_publishable_crates_in_7_waves(self) -> None:
        graph = pc.load_workspace_graph(REPO_ROOT)
        self.assertEqual(len(graph.waves), 7)
        self.assertEqual(sum(len(w) for w in graph.waves), 14)

        expected_tona_version = json.loads(
            (REPO_ROOT / "package.json").read_text(encoding="utf-8")
        )["version"]
        package_lock = json.loads(
            (REPO_ROOT / "package-lock.json").read_text(encoding="utf-8")
        )
        self.assertEqual(package_lock["version"], expected_tona_version)
        self.assertEqual(package_lock["packages"][""]["version"], expected_tona_version)
        expected_vut_version = tomllib.loads(
            (REPO_ROOT / "crates" / "vut-core" / "Cargo.toml").read_text(
                encoding="utf-8"
            )
        )["package"]["version"]
        self.assertEqual(graph.versions["tonband"], expected_tona_version)
        self.assertEqual(graph.versions["vut-core"], expected_vut_version)
        self.assertEqual(graph.versions["vut"], expected_vut_version)

        justfile_text = (REPO_ROOT / "Justfile").read_text(encoding="utf-8")
        self.assertIn('publish *args="":', justfile_text)
        self.assertIn("scripts/publish_crates.py", justfile_text)


if __name__ == "__main__":
    unittest.main()
