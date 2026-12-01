"""Unit tests for cross-OS tool lookup and per-ABI RUSTFLAGS in `build_android_apk.py`."""

from __future__ import annotations

from pathlib import Path

import pytest
from build_android_apk import (
    MAX_ELF_PAGE_SIZE,
    cargo_target_rustflags_env_var,
    configure_android_target_rustflags,
    find_ndk_llvm_strip,
    resolve_adb_tool,
    resolve_tool_in_dir,
)


def test_windows_and_posix_android_sdk_tool_resolution(tmp_path: Path) -> None:
    build_tools = tmp_path / "build-tools" / "35.0.0"
    build_tools.mkdir(parents=True)
    for filename in ("aapt2.exe", "d8.bat", "zipalign.exe", "apksigner.bat"):
        (build_tools / filename).write_text("stub\n", encoding="utf-8")

    assert (
        resolve_tool_in_dir(build_tools, "aapt2", is_windows=True).name == "aapt2.exe"
    )
    assert resolve_tool_in_dir(build_tools, "d8", is_windows=True).name == "d8.bat"
    assert (
        resolve_tool_in_dir(build_tools, "zipalign", is_windows=True).name
        == "zipalign.exe"
    )
    assert (
        resolve_tool_in_dir(build_tools, "apksigner", is_windows=True).name
        == "apksigner.bat"
    )

    # When both POSIX and `.bat` wrappers exist, POSIX picks bare name and Windows picks `.bat`.
    (build_tools / "d8").write_text("#!/bin/sh\n", encoding="utf-8")
    assert resolve_tool_in_dir(build_tools, "d8", is_windows=False).name == "d8"
    assert resolve_tool_in_dir(build_tools, "d8", is_windows=True).name == "d8.bat"

    with pytest.raises(SystemExit, match="missing_tool"):
        resolve_tool_in_dir(build_tools, "missing_tool", is_windows=True)


def test_windows_and_posix_adb_and_llvm_strip_resolution(tmp_path: Path) -> None:
    sdk = tmp_path / "sdk"
    platform_tools = sdk / "platform-tools"
    platform_tools.mkdir(parents=True)
    adb_exe = platform_tools / "adb.exe"
    adb_exe.write_text("stub\n", encoding="utf-8")
    assert resolve_adb_tool(sdk, is_windows=True, which_adb="") == str(adb_exe)

    adb_posix = platform_tools / "adb"
    adb_posix.write_text("#!/bin/sh\n", encoding="utf-8")
    assert resolve_adb_tool(sdk, is_windows=False, which_adb="") == str(adb_posix)
    assert resolve_adb_tool(sdk, is_windows=True, which_adb="") == str(adb_exe)

    ndk = tmp_path / "ndk" / "27.2.0"
    win_bin = ndk / "toolchains" / "llvm" / "prebuilt" / "windows-x86_64" / "bin"
    win_bin.mkdir(parents=True)
    strip_exe = win_bin / "llvm-strip.exe"
    strip_exe.write_text("stub\n", encoding="utf-8")
    assert find_ndk_llvm_strip(ndk, is_windows=True) == strip_exe

    linux_bin = ndk / "toolchains" / "llvm" / "prebuilt" / "linux-x86_64" / "bin"
    linux_bin.mkdir(parents=True)
    strip_posix = linux_bin / "llvm-strip"
    strip_posix.write_text("stub\n", encoding="utf-8")
    assert find_ndk_llvm_strip(ndk, is_windows=False) == strip_posix
    assert find_ndk_llvm_strip(ndk, is_windows=True) == strip_exe


def test_dynamic_per_abi_rustflags_preserve_existing_and_cover_all_targets(
    tmp_path: Path,
) -> None:
    assert (
        cargo_target_rustflags_env_var("arm64-v8a")
        == "CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS"
    )
    assert (
        cargo_target_rustflags_env_var("aarch64-linux-android")
        == "CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS"
    )
    assert (
        cargo_target_rustflags_env_var("x86_64")
        == "CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS"
    )
    assert (
        cargo_target_rustflags_env_var("x86_64-linux-android")
        == "CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS"
    )
    assert (
        cargo_target_rustflags_env_var("armeabi-v7a")
        == "CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS"
    )
    assert (
        cargo_target_rustflags_env_var("armv7-linux-androideabi")
        == "CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS"
    )
    assert (
        cargo_target_rustflags_env_var("x86")
        == "CARGO_TARGET_I686_LINUX_ANDROID_RUSTFLAGS"
    )

    synth_home = tmp_path / "synth_home"
    synth_repo = tmp_path / "synth_repo"
    env: dict[str, str] = {
        "CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS": "-C target-cpu=x86-64-v2"
    }
    configured = configure_android_target_rustflags(
        env,
        ["arm64-v8a", "x86_64", "armeabi-v7a", "aarch64-linux-android"],
        home_dir=synth_home,
        repo_root=synth_repo,
    )
    expected_keys = {
        "CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS",
        "CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS",
        "CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS",
    }
    assert set(configured.keys()) == expected_keys
    for key in expected_keys:
        flags = env[key]
        assert flags.count(f"max-page-size={MAX_ELF_PAGE_SIZE}") == 1
        assert f"--remap-path-prefix={synth_home}=/home/builder" in flags
        assert f"--remap-path-prefix={synth_repo}=/workspace" in flags
    assert env["CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS"].startswith(
        "-C target-cpu=x86-64-v2 "
    )

    with pytest.raises(SystemExit, match="Unsupported Android `--abi`"):
        cargo_target_rustflags_env_var("mips64")
