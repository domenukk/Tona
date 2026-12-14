#!/usr/bin/env python3
"""Unit and mock-cargo wiring tests for ``scripts/build_release_portable.py``."""

from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest

SCRIPT_PATH = Path(__file__).resolve().parent / "build_release_portable.py"
SPEC = importlib.util.spec_from_file_location("build_release_portable", SCRIPT_PATH)
assert SPEC is not None and SPEC.loader is not None
BRP = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BRP)


class BuildReleasePortableTests(unittest.TestCase):
    def test_encoded_rustflags_preserves_spaces_and_plain_rustflags(self) -> None:
        encoded = BRP._build_encoded_rustflags(
            existing_encoded=None,
            existing_plain="-C target-cpu=generic -D warnings",
            remap_pairs=(
                (Path("/Users/Jane Doe"), "/build"),
                (Path("/Users/Jane Doe/my repo"), "."),
            ),
        )
        self.assertEqual(
            encoded.split("\x1f"),
            [
                "-C",
                "target-cpu=generic",
                "-D",
                "warnings",
                "--remap-path-prefix=/Users/Jane Doe=/build",
                "--remap-path-prefix=/Users/Jane Doe/my repo=.",
            ],
        )

    def test_encoded_rustflags_prefers_existing_encoded_over_plain(self) -> None:
        encoded = BRP._build_encoded_rustflags(
            existing_encoded="-C\x1flink-arg=-Wl,--as-needed",
            existing_plain="-D ignored_when_encoded_set",
            remap_pairs=((Path("/opt/src"), "."),),
        )
        self.assertEqual(
            encoded.split("\x1f"),
            [
                "-C",
                "link-arg=-Wl,--as-needed",
                "--remap-path-prefix=/opt/src=.",
            ],
        )

    def test_acquired_stage_root_prefers_private_xdg_runtime_dir_and_locks(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as sandbox:
            base = Path(sandbox).resolve()
            real_home = base / "home" / "alice"
            repo_root = real_home / "code" / "tona"
            xdg_dir = base / "run_user_1000"
            repo_root.mkdir(parents=True)
            xdg_dir.mkdir(mode=0o700)

            with BRP._acquired_stage_root(
                real_home=real_home,
                repo_root=repo_root,
                username="alice",
                xdg_runtime_dir=str(xdg_dir),
            ) as (stage_root, in_world_writable):
                self.assertEqual(stage_root, xdg_dir / BRP.STAGE_DIR_NAME)
                self.assertTrue(stage_root.is_dir())
                self.assertEqual(stat.S_IMODE(stage_root.stat().st_mode), 0o700)
                self.assertTrue((xdg_dir / f"{BRP.STAGE_DIR_NAME}.lock").exists())
                self.assertIsInstance(in_world_writable, bool)

            self.assertFalse(stage_root.exists())

    def test_acquired_stage_root_rejects_world_writable_xdg_and_uses_unique_mkdtemp(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as sandbox:
            base = Path(sandbox).resolve()
            real_home = base / "home" / "alice"
            user_tmp = real_home / "tmp"
            bad_xdg = base / "shared_xdg"
            posix_tmp = base / "global_tmp"
            user_tmp.mkdir(parents=True)
            bad_xdg.mkdir(mode=0o777)
            os.chmod(bad_xdg, 0o777)
            posix_tmp.mkdir(mode=0o777)
            os.chmod(posix_tmp, 0o777)
            repo_root = real_home / "code" / "tona"
            repo_root.mkdir(parents=True)

            old_tmpdir = os.environ.get("TMPDIR")
            try:
                os.environ["TMPDIR"] = str(user_tmp)
                tempfile.tempdir = None
                with BRP._acquired_stage_root(
                    real_home=real_home,
                    repo_root=repo_root,
                    username="alice",
                    xdg_runtime_dir=str(bad_xdg),
                    posix_tmp=posix_tmp,
                ) as (stage1, in_ww1), BRP._acquired_stage_root(
                    real_home=real_home,
                    repo_root=repo_root,
                    username="alice",
                    xdg_runtime_dir=str(bad_xdg),
                    posix_tmp=posix_tmp,
                ) as (
                    stage2,
                    in_ww2,
                ):
                    self.assertEqual(stage1.parent, posix_tmp)
                    self.assertEqual(stage2.parent, posix_tmp)
                    self.assertNotEqual(stage1, stage2)
                    self.assertTrue(in_ww1 and in_ww2)
                    self.assertEqual(stat.S_IMODE(stage1.stat().st_mode), 0o700)
                self.assertFalse(stage1.exists())
                self.assertFalse(stage2.exists())
            finally:
                if old_tmpdir is None:
                    os.environ.pop("TMPDIR", None)
                else:
                    os.environ["TMPDIR"] = old_tmpdir
                tempfile.tempdir = None

    def test_remove_stage_root_cleans_stale_entries_without_following_symlinks(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as sandbox:
            base = Path(sandbox)
            real_cargo = base / "real_cargo"
            real_cargo.mkdir()
            sentinel = real_cargo / "keep.txt"
            sentinel.write_text("must survive", encoding="utf-8")

            stage = base / BRP.STAGE_DIR_NAME
            stage.mkdir()
            (stage / "cargo").symlink_to(real_cargo)
            (stage / "dangling").symlink_to(base / "does_not_exist")
            BRP._remove_stage_root(stage)

            self.assertFalse(stage.exists())
            self.assertTrue(sentinel.exists())

            stage.write_text("stale", encoding="utf-8")
            BRP._remove_stage_root(stage)
            self.assertFalse(stage.exists())

    def test_main_env_wiring_and_cleanup_with_fake_cargo(self) -> None:
        with tempfile.TemporaryDirectory() as sandbox:
            base = Path(sandbox).resolve()
            fake_home = base / "User With Spaces"
            fake_cargo = fake_home / ".cargo"
            fake_cargo_bin = fake_cargo / "bin"
            fake_rustup = fake_home / ".rustup"
            xdg_runtime = base / "xdg_run"
            log_file = base / "cargo_calls.jsonl"
            fake_cargo_bin.mkdir(parents=True)
            fake_rustup.mkdir(parents=True)
            xdg_runtime.mkdir(mode=0o700)

            fake_cargo_exe = fake_cargo_bin / "cargo"
            fake_cargo_exe.write_text(
                f"#!{sys.executable}\n"
                "import json, os, sys\n"
                f"log_path = {str(log_file)!r}\n"
                "rec = {\n"
                "  'argv': sys.argv[1:],\n"
                "  'HOME': os.environ.get('HOME'),\n"
                "  'CARGO_HOME': os.environ.get('CARGO_HOME'),\n"
                "  'RUSTUP_HOME': os.environ.get('RUSTUP_HOME'),\n"
                "  'CARGO_TARGET_DIR': os.environ.get('CARGO_TARGET_DIR'),\n"
                "  'CUSTOM_HARNESS_PATH': os.environ.get('CUSTOM_HARNESS_PATH'),\n"
                "  'NATIVE_HARNESS_PATH': os.environ.get('NATIVE_HARNESS_PATH'),\n"
                "  'RUSTFLAGS': os.environ.get('RUSTFLAGS'),\n"
                "  'CARGO_ENCODED_RUSTFLAGS': os.environ.get('CARGO_ENCODED_RUSTFLAGS'),\n"
                "}\n"
                "with open(log_path, 'a', encoding='utf-8') as fh:\n"
                "  fh.write(json.dumps(rec) + '\\n')\n"
                "sys.exit(int(os.environ.get('FAKE_CARGO_EXIT', '0')))\n",
                encoding="utf-8",
            )
            fake_cargo_exe.chmod(fake_cargo_exe.stat().st_mode | stat.S_IEXEC)

            env = {
                "PATH": str(fake_cargo_bin),
                "HOME": str(fake_home),
                "CARGO_HOME": str(fake_cargo),
                "RUSTUP_HOME": str(fake_rustup),
                "XDG_RUNTIME_DIR": str(xdg_runtime),
                "CARGO_BUILD_JOBS": "2",
                "CUSTOM_HARNESS_PATH": "/secret/user/harness_bin",
                "NATIVE_HARNESS_PATH": "/secret/user/native_harness_bin",
                "RUSTFLAGS": "-C codegen-units=1",
            }
            subprocess.run(
                [
                    sys.executable,
                    "-B",
                    str(SCRIPT_PATH),
                    "--allow-world-writable-stage",
                ],
                env=env,
                check=True,
            )

            expected_stage = xdg_runtime / BRP.STAGE_DIR_NAME
            self.assertFalse(
                expected_stage.exists(),
                "staging directory must be cleaned up after successful run",
            )

            records = [
                json.loads(line)
                for line in log_file.read_text(encoding="utf-8").splitlines()
            ]
            self.assertEqual(len(records), 1 + len(BRP.HOST_CRATES))
            for rec in records:
                self.assertEqual(rec["HOME"], str(expected_stage / "home"))
                self.assertEqual(rec["CARGO_HOME"], str(expected_stage / "cargo"))
                self.assertEqual(rec["RUSTUP_HOME"], str(expected_stage / "rustup"))
                self.assertEqual(
                    rec["CARGO_TARGET_DIR"], str(expected_stage / "target")
                )
                self.assertIsNone(rec["CUSTOM_HARNESS_PATH"])
                self.assertIsNone(rec["NATIVE_HARNESS_PATH"])
                self.assertIsNone(rec["RUSTFLAGS"])
                flags = rec["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
                self.assertEqual(flags[:2], ["-C", "codegen-units=1"])
                self.assertIn(f"--remap-path-prefix={fake_home}=/build", flags)
                self.assertIn(
                    f"--remap-path-prefix={expected_stage / 'target'}=./target",
                    flags,
                )

            env["FAKE_CARGO_EXIT"] = "7"
            failed = subprocess.run(
                [
                    sys.executable,
                    "-B",
                    str(SCRIPT_PATH),
                    "--allow-world-writable-stage",
                ],
                env=env,
                check=False,
            )
            self.assertNotEqual(failed.returncode, 0)
            self.assertFalse(
                expected_stage.exists(),
                "staging directory must be cleaned up after failed run",
            )

    def test_safe_owner_only_dir_allows_systemd_run_user_when_username_is_user(
        self,
    ) -> None:
        if os.name != "posix":
            self.skipTest("POSIX-only")
        xdg = os.environ.get("XDG_RUNTIME_DIR")
        if not xdg:
            self.skipTest("XDG_RUNTIME_DIR not set")
        xdg_path = Path(xdg).resolve()
        if len(xdg_path.parts) < 4 or xdg_path.parts[:3] != ("/", "run", "user"):
            self.skipTest("XDG_RUNTIME_DIR is not /run/user/<uid>")
        self.assertTrue(
            BRP._is_safe_owner_only_dir(
                candidate=xdg_path,
                real_home=Path("/nonexistent/home"),
                repo_root=Path("/nonexistent/repo"),
                username="user",
            )
        )

    def test_main_world_writable_stage_fails_loudly_unless_explicitly_allowed(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as sandbox:
            base = Path(sandbox).resolve()
            fake_home = base / "home"
            fake_cargo = fake_home / ".cargo"
            fake_cargo_bin = fake_cargo / "bin"
            fake_rustup = fake_home / ".rustup"
            ww_tmp = base / "ww_tmp"
            log_file = base / "cargo_calls.jsonl"
            fake_cargo_bin.mkdir(parents=True)
            fake_rustup.mkdir(parents=True)
            ww_tmp.mkdir(mode=0o777)
            os.chmod(ww_tmp, 0o777)

            fake_cargo_exe = fake_cargo_bin / "cargo"
            fake_cargo_exe.write_text(
                f"#!{sys.executable}\n"
                "import json, os, sys\n"
                f"with open({str(log_file)!r}, 'a', encoding='utf-8') as fh:\n"
                "  fh.write(json.dumps({\n"
                "    'HOME': os.environ.get('HOME'),\n"
                "    'CUSTOM_HARNESS_PATH': os.environ.get('CUSTOM_HARNESS_PATH'),\n"
                "    'NATIVE_HARNESS_PATH': os.environ.get('NATIVE_HARNESS_PATH'),\n"
                "  }) + '\\n')\n",
                encoding="utf-8",
            )
            fake_cargo_exe.chmod(fake_cargo_exe.stat().st_mode | stat.S_IEXEC)

            env = {
                "PATH": str(fake_cargo_bin),
                "HOME": str(fake_home),
                "CARGO_HOME": str(fake_cargo),
                "RUSTUP_HOME": str(fake_rustup),
                "TMPDIR": str(ww_tmp),
                "CUSTOM_HARNESS_PATH": "/secret/user/harness",
                "CARGO_BUILD_JOBS": "2",
            }
            refused = subprocess.run(
                [sys.executable, "-B", str(SCRIPT_PATH)],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("world-writable", refused.stderr)
            self.assertFalse(log_file.exists())
            self.assertEqual(list(ww_tmp.iterdir()), [])

            subprocess.run(
                [
                    sys.executable,
                    "-B",
                    str(SCRIPT_PATH),
                    "--allow-world-writable-stage",
                ],
                env=env,
                check=True,
            )
            records = [
                json.loads(line)
                for line in log_file.read_text(encoding="utf-8").splitlines()
            ]
            self.assertEqual(len(records), 1 + len(BRP.HOST_CRATES))
            for rec in records:
                self.assertIsNone(rec["CUSTOM_HARNESS_PATH"])
                self.assertIsNone(rec["NATIVE_HARNESS_PATH"])
                self.assertTrue(
                    rec["HOME"].startswith(str(ww_tmp / f"{BRP.STAGE_DIR_NAME}."))
                )
            self.assertEqual(list(ww_tmp.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
