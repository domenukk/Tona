#!/usr/bin/env python3
"""Portable Android APK builder for the TonaRack modular synthesizer.

Dynamically discovers the Android SDK, NDK, build-tools, platform JAR, Kotlin
compiler, JDK, and cargo-ndk without hardcoded host paths or pinned local NDK
revisions. Cross-compiles `libtonarack.so` with 16 KiB ELF page alignment,
compiles the Kotlin `MainActivity`, packages application resources and runtime
assets via `aapt2`, aligns with `zipalign`, and signs with `apksigner`.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

REPO_ROOT = Path(__file__).resolve().parent.parent
ANDROID_APP_DIR = REPO_ROOT / "android" / "app" / "src" / "main"
DEFAULT_MIN_SDK = 29
DEFAULT_ABIS = ("arm64-v8a",)
MAX_ELF_PAGE_SIZE = 16384
UNCOMPRESSED_ASSET_SUFFIXES = frozenset(
    {
        ".ttf",
        ".otf",
        ".wav",
        ".ogg",
        ".mp3",
        ".flac",
        ".json",
    }
)
INCLUDED_ASSET_DIRS = ("fonts", "samples", "audio", "shaders")
DEBUG_KEY_ALIAS = "androiddebugkey"
DEBUG_KEY_PASS = "android"
DEBUG_KEY_DNAME = "CN=Android Debug,O=Android,C=US"
WINDOWS_TOOL_SUFFIXES: tuple[str, ...] = (".exe", ".bat", ".cmd")
ANDROID_ABI_TO_TARGET_TRIPLE: dict[str, str] = {
    "arm64-v8a": "aarch64-linux-android",
    "aarch64-linux-android": "aarch64-linux-android",
    "x86_64": "x86_64-linux-android",
    "x86_64-linux-android": "x86_64-linux-android",
    "armeabi-v7a": "armv7-linux-androideabi",
    "armv7-linux-androideabi": "armv7-linux-androideabi",
    "x86": "i686-linux-android",
    "i686-linux-android": "i686-linux-android",
}


def resolve_tool_in_dir(
    directory: Path, name: str, *, is_windows: bool | None = None
) -> Path:
    """Resolve an SDK/JDK/Cargo tool binary across POSIX and Windows (`.exe`/`.bat`/`.cmd`)."""
    win = (os.name == "nt") if is_windows is None else is_windows
    win_names = tuple(f"{name}{suffix}" for suffix in WINDOWS_TOOL_SUFFIXES)
    ordered_names = (*win_names, name) if win else (name, *win_names)
    for candidate_name in ordered_names:
        candidate = directory / candidate_name
        if candidate.is_file():
            return candidate
    raise SystemExit(f"ERROR: `{name}` not found in {directory}")


def try_resolve_tool_in_dir(
    directory: Path, name: str, *, is_windows: bool | None = None
) -> Path | None:
    """Return the resolved tool path in `directory`, or `None` if absent."""
    win = (os.name == "nt") if is_windows is None else is_windows
    win_names = tuple(f"{name}{suffix}" for suffix in WINDOWS_TOOL_SUFFIXES)
    ordered_names = (*win_names, name) if win else (name, *win_names)
    for candidate_name in ordered_names:
        candidate = directory / candidate_name
        if candidate.is_file():
            return candidate
    return None


def find_ndk_llvm_strip(ndk: Path, *, is_windows: bool | None = None) -> Path | None:
    """Locate `llvm-strip` (or `llvm-strip.exe` on Windows) inside an Android NDK tree."""
    win = (os.name == "nt") if is_windows is None else is_windows
    names = (
        ("llvm-strip.exe", "llvm-strip") if win else ("llvm-strip", "llvm-strip.exe")
    )
    for binary_name in names:
        for match in sorted(ndk.rglob(binary_name)):
            if match.is_file():
                return match
    return None


def resolve_adb_tool(
    sdk: Path,
    *,
    is_windows: bool | None = None,
    which_adb: str | None = None,
) -> str:
    """Resolve `adb` from PATH or `<sdk>/platform-tools/adb(.exe)`."""
    found = shutil.which("adb") if which_adb is None else which_adb
    if found:
        return found
    return str(
        resolve_tool_in_dir(sdk / "platform-tools", "adb", is_windows=is_windows)
    )


def cargo_target_rustflags_env_var(abi: str) -> str:
    """Map an Android ABI or Rust target triple to its `CARGO_TARGET_<TRIPLE>_RUSTFLAGS` key."""
    triple = ANDROID_ABI_TO_TARGET_TRIPLE.get(abi.strip())
    if triple is None:
        supported = ", ".join(sorted(ANDROID_ABI_TO_TARGET_TRIPLE))
        raise SystemExit(
            f"ERROR: Unsupported Android `--abi` `{abi}`. Supported values: {supported}"
        )
    return f"CARGO_TARGET_{triple.upper().replace('-', '_')}_RUSTFLAGS"


def configure_android_target_rustflags(
    env: dict[str, str],
    abis: list[str],
    *,
    home_dir: Path | None = None,
    repo_root: Path = REPO_ROOT,
) -> dict[str, str]:
    """Set 16 KiB ELF page alignment and path-remap RUSTFLAGS for every requested ABI."""
    resolved_home = Path.home() if home_dir is None else home_dir
    rustup_dir = (
        env.get("RUSTUP_HOME", str(resolved_home / ".rustup"))
        if home_dir is None
        else str(resolved_home / ".rustup")
    )
    cargo_dir = (
        env.get("CARGO_HOME", str(resolved_home / ".cargo"))
        if home_dir is None
        else str(resolved_home / ".cargo")
    )
    page_flag = f"-C link-arg=-Wl,-z,max-page-size={MAX_ELF_PAGE_SIZE}"
    remap_rustup = f"--remap-path-prefix={rustup_dir}=/rustup"
    remap_cargo = f"--remap-path-prefix={cargo_dir}=/cargo"
    remap_home = f"--remap-path-prefix={resolved_home}=/home/builder"
    remap_repo = f"--remap-path-prefix={repo_root}=/workspace"
    configured: dict[str, str] = {}
    seen_env_keys: set[str] = set()
    for abi in abis:
        env_key = cargo_target_rustflags_env_var(abi)
        if env_key in seen_env_keys:
            continue
        seen_env_keys.add(env_key)
        existing = env.get(env_key, "").strip()
        merged = (
            f"{existing} {page_flag} {remap_rustup} {remap_cargo} {remap_home} {remap_repo}"
        ).strip()
        env[env_key] = merged
        configured[env_key] = merged
    return configured


def parse_version_tuple(name: str) -> tuple[int, ...]:
    cleaned = name.removeprefix("android-")
    parts: list[int] = []
    for token in cleaned.replace("-", ".").split("."):
        if token.isdigit():
            parts.append(int(token))
        else:
            break
    return tuple(parts)


def find_android_sdk() -> Path:
    candidates: list[Path] = []
    for env_key in ("ANDROID_HOME", "ANDROID_SDK_ROOT"):
        val = os.environ.get(env_key, "").strip()
        if val:
            candidates.append(Path(val))
    home = Path.home()
    candidates.extend(
        [
            home / "Android" / "Sdk",
            home / "Library" / "Android" / "sdk",
            Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk",
        ]
    )
    for candidate in candidates:
        if candidate.is_dir() and (candidate / "platforms").is_dir():
            return candidate
    raise SystemExit(
        "ERROR: Android SDK not found. Set ANDROID_HOME or ANDROID_SDK_ROOT."
    )


def find_latest_subdir(parent: Path, label: str) -> Path:
    if not parent.is_dir():
        raise SystemExit(f"ERROR: Missing Android SDK {label} directory: {parent}")
    dirs = [d for d in parent.iterdir() if d.is_dir()]
    if not dirs:
        raise SystemExit(f"ERROR: No installed Android {label} under {parent}")
    dirs.sort(key=lambda d: parse_version_tuple(d.name))
    return dirs[-1]


def find_android_ndk(sdk: Path) -> Path:
    for env_key in ("ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "NDK_HOME"):
        val = os.environ.get(env_key, "").strip()
        if val and Path(val).is_dir():
            return Path(val)
    ndk_bundle = sdk / "ndk-bundle"
    if ndk_bundle.is_dir():
        return ndk_bundle
    return find_latest_subdir(sdk / "ndk", "NDK")


def find_platform_jar(sdk: Path, preferred_api: int | None) -> Path:
    platforms_dir = sdk / "platforms"
    if preferred_api is not None:
        preferred = platforms_dir / f"android-{preferred_api}" / "android.jar"
        if preferred.is_file():
            return preferred
    candidates = [
        d
        for d in platforms_dir.iterdir()
        if d.is_dir() and (d / "android.jar").is_file()
    ]
    if not candidates:
        raise SystemExit(f"ERROR: No android.jar found under {platforms_dir}")
    candidates.sort(key=lambda d: parse_version_tuple(d.name))
    return candidates[-1] / "android.jar"


def find_java_tool(name: str, *, is_windows: bool | None = None) -> str:
    java_home = os.environ.get("JAVA_HOME", "").strip()
    if java_home:
        candidate = try_resolve_tool_in_dir(
            Path(java_home) / "bin", name, is_windows=is_windows
        )
        if candidate is not None:
            return str(candidate)
    found = shutil.which(name)
    if found:
        return found
    raise SystemExit(f"ERROR: `{name}` not found on PATH or in JAVA_HOME/bin.")


def find_gradle_cached_jar(
    group: str,
    artifact: str,
    max_version: tuple[int, ...] | None = None,
) -> tuple[tuple[int, ...], Path] | None:
    gradle_home = Path(os.environ.get("GRADLE_USER_HOME", str(Path.home() / ".gradle")))
    base = gradle_home / "caches" / "modules-2" / "files-2.1" / group / artifact
    if not base.is_dir():
        return None
    best: tuple[tuple[int, ...], Path] | None = None
    fallback: tuple[tuple[int, ...], Path] | None = None
    for ver_dir in base.iterdir():
        if not ver_dir.is_dir():
            continue
        ver = parse_version_tuple(ver_dir.name)
        for jar in ver_dir.rglob(f"{artifact}-{ver_dir.name}.jar"):
            if fallback is None or ver > fallback[0]:
                fallback = (ver, jar)
            if max_version is not None and ver > max_version:
                continue
            if best is None or ver > best[0]:
                best = (ver, jar)
    return best or fallback


def compile_kotlin_sources(
    kotlin_files: list[Path],
    android_jar: Path,
    classes_out: Path,
    java_bin: str,
) -> list[Path]:
    """Compiles Kotlin sources to JVM bytecode and returns runtime stdlib JARs for d8."""
    classes_out.mkdir(parents=True, exist_ok=True)
    kotlinc_bin = shutil.which("kotlinc")
    if kotlinc_bin:
        cmd = [
            kotlinc_bin,
            "-classpath",
            str(android_jar),
            "-jvm-target",
            "11",
            "-no-reflect",
            "-d",
            str(classes_out),
            *[str(p) for p in kotlin_files],
        ]
        run_checked(cmd)
        kotlinc_lib = (
            Path(kotlinc_bin).resolve().parent.parent / "lib" / "kotlin-stdlib.jar"
        )
        return [kotlinc_lib] if kotlinc_lib.is_file() else []

    # Prefer Kotlin 2.2.x metadata when available so Android build-tools d8 stays warning-free,
    # keeping all org.jetbrains.kotlin compiler artifacts version-matched.
    max_kotlin = (2, 2, 99)
    compiler = find_gradle_cached_jar(
        "org.jetbrains.kotlin", "kotlin-compiler-embeddable", max_version=max_kotlin
    )
    stdlib = find_gradle_cached_jar(
        "org.jetbrains.kotlin", "kotlin-stdlib", max_version=max_kotlin
    )
    trove = find_gradle_cached_jar("org.jetbrains.intellij.deps", "trove4j")
    coroutines = find_gradle_cached_jar(
        "org.jetbrains.kotlinx", "kotlinx-coroutines-core-jvm"
    )
    annotations = find_gradle_cached_jar("org.jetbrains", "annotations")
    daemon = find_gradle_cached_jar(
        "org.jetbrains.kotlin", "kotlin-daemon-embeddable", max_version=max_kotlin
    )
    script_rt = find_gradle_cached_jar(
        "org.jetbrains.kotlin", "kotlin-script-runtime", max_version=max_kotlin
    )
    reflect = find_gradle_cached_jar(
        "org.jetbrains.kotlin", "kotlin-reflect", max_version=max_kotlin
    )
    if compiler is None or stdlib is None:
        raise SystemExit(
            "ERROR: `kotlinc` not found on PATH and no cached kotlin-compiler-embeddable "
            "found in GRADLE_USER_HOME. Install Kotlin (`kotlinc`) or run `./gradlew assembleRelease`."
        )

    compiler_cp = [str(compiler[1]), str(stdlib[1])]
    for extra in (coroutines, annotations, trove, daemon, script_rt, reflect):
        if extra is not None:
            compiler_cp.append(str(extra[1]))

    compile_cp = os.pathsep.join([str(android_jar), str(stdlib[1])])
    cmd = [
        java_bin,
        "-cp",
        os.pathsep.join(compiler_cp),
        "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler",
        "-no-stdlib",
        "-no-reflect",
        "-jvm-target",
        "11",
        "-classpath",
        compile_cp,
        "-d",
        str(classes_out),
        *[str(p) for p in kotlin_files],
    ]
    run_checked(cmd)
    return [stdlib[1]]


def run_checked(
    cmd: list[str], env: dict[str, str] | None = None, cwd: Path | None = None
) -> None:
    print(f"+ {' '.join(cmd)}", flush=True)
    subprocess.run(cmd, check=True, env=env, cwd=cwd or REPO_ROOT)


def ensure_debug_keystore(keystore_path: Path, keytool_bin: str) -> None:
    if keystore_path.is_file():
        return
    keystore_path.parent.mkdir(parents=True, exist_ok=True)
    run_checked(
        [
            keytool_bin,
            "-genkeypair",
            "-v",
            "-keystore",
            str(keystore_path),
            "-storepass",
            DEBUG_KEY_PASS,
            "-alias",
            DEBUG_KEY_ALIAS,
            "-keypass",
            DEBUG_KEY_PASS,
            "-keyalg",
            "RSA",
            "-keysize",
            "2048",
            "-validity",
            "10000",
            "-dname",
            DEBUG_KEY_DNAME,
        ]
    )


def build_native_libs(
    sdk: Path,
    ndk: Path,
    abis: list[str],
    min_sdk: int,
    profile: str,
    jobs: int,
    jni_out_dir: Path,
) -> None:
    cargo_bin_path = Path.home() / ".cargo" / "bin"
    cargo = shutil.which("cargo")
    if not cargo:
        cargo_fallback = try_resolve_tool_in_dir(cargo_bin_path, "cargo")
        if cargo_fallback is not None:
            cargo = str(cargo_fallback)
    if not cargo:
        raise SystemExit("ERROR: `cargo` not found on PATH.")
    cargo_ndk_fallback = try_resolve_tool_in_dir(cargo_bin_path, "cargo-ndk")
    cargo_ndk = shutil.which("cargo-ndk") or (
        str(cargo_ndk_fallback) if cargo_ndk_fallback is not None else None
    )
    if not cargo_ndk:
        raise SystemExit(
            "ERROR: `cargo-ndk` not found. Install with `cargo install cargo-ndk`."
        )

    env = os.environ.copy()
    cargo_bin_dir = str(cargo_bin_path)
    env["PATH"] = f"{cargo_bin_dir}{os.pathsep}{env.get('PATH', '')}"
    env["ANDROID_HOME"] = str(sdk)
    env["ANDROID_SDK_ROOT"] = str(sdk)
    env["ANDROID_NDK_HOME"] = str(ndk)
    configure_android_target_rustflags(env, abis)

    cmd = [cargo, "ndk"]
    for abi in abis:
        cmd.extend(["-t", abi])
    cmd.extend(
        [
            "-P",
            str(min_sdk),
            "-o",
            str(jni_out_dir),
            "build",
            "-p",
            "tonarack",
            "--lib",
            "-j",
            str(jobs),
        ]
    )
    if profile == "release":
        cmd.append("--release")
    elif profile != "dev":
        cmd.extend(["--profile", profile])

    for stale_so in jni_out_dir.rglob("*.so"):
        stale_so.unlink()
    run_checked(cmd, env=env)

    # Strip debug symbols for lean APK size while preserving dynamic JNI/NativeActivity exports.
    llvm_strip = find_ndk_llvm_strip(ndk)
    if llvm_strip is not None:
        for so_path in jni_out_dir.rglob("*.so"):
            run_checked([str(llvm_strip), "--strip-unneeded", str(so_path)])


def append_dex_assets_and_jni_libs(
    base_apk: Path,
    dex_dir: Path,
    jni_dir: Path,
    assets_root: Path,
) -> None:
    with zipfile.ZipFile(base_apk, "a") as zf:
        for dex_file in sorted(dex_dir.glob("classes*.dex")):
            zf.write(dex_file, f"{dex_file.name}", compress_type=zipfile.ZIP_DEFLATED)

        for so_file in sorted(jni_dir.rglob("*.so")):
            rel = so_file.relative_to(jni_dir).as_posix()
            # Uncompressed STORED layout paired with `zipalign -p 16` enables direct kernel mmap.
            zf.write(so_file, f"lib/{rel}", compress_type=zipfile.ZIP_STORED)

        for subdir_name in INCLUDED_ASSET_DIRS:
            subdir = assets_root / subdir_name
            if not subdir.is_dir():
                continue
            for asset_file in sorted(subdir.rglob("*")):
                if not asset_file.is_file() or asset_file.name.startswith("."):
                    continue
                rel = asset_file.relative_to(assets_root).as_posix()
                compress = (
                    zipfile.ZIP_STORED
                    if asset_file.suffix.lower() in UNCOMPRESSED_ASSET_SUFFIXES
                    else zipfile.ZIP_DEFLATED
                )
                zf.write(asset_file, f"assets/{rel}", compress_type=compress)


def main() -> int:
    parser = argparse.ArgumentParser(description="Build signed TonaRack Android APK.")
    parser.add_argument(
        "--profile",
        default="release",
        help="Cargo profile (`release`, `dev`, or custom workspace profile; default: release).",
    )
    parser.add_argument(
        "--abi",
        action="append",
        dest="abis",
        help="Target Android ABI (repeatable; default: arm64-v8a).",
    )
    parser.add_argument(
        "--min-sdk",
        type=int,
        default=DEFAULT_MIN_SDK,
        help=f"Minimum Android API level (default: {DEFAULT_MIN_SDK}).",
    )
    parser.add_argument(
        "--compile-sdk",
        type=int,
        default=35,
        help="Preferred Android compileSdk API level (falls back to latest installed).",
    )
    parser.add_argument(
        "--jobs",
        type=int,
        default=4,
        help="Parallel Cargo build jobs (default: 4).",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=REPO_ROOT / "target" / "android" / "tonarack.apk",
        help="Output path for signed aligned APK.",
    )
    parser.add_argument(
        "--skip-rust",
        action="store_true",
        help="Reuse existing compiled JNI libraries in target/android/jniLibs.",
    )
    parser.add_argument(
        "--install",
        action="store_true",
        help="Install the resulting APK via `adb install -r` (respects ANDROID_SERIAL).",
    )
    args = parser.parse_args()

    abis = args.abis or list(DEFAULT_ABIS)
    sdk = find_android_sdk()
    ndk = find_android_ndk(sdk)
    build_tools = find_latest_subdir(sdk / "build-tools", "build-tools")
    android_jar = find_platform_jar(sdk, args.compile_sdk)
    java_bin = find_java_tool("java")
    keytool_bin = find_java_tool("keytool")

    aapt2 = str(resolve_tool_in_dir(build_tools, "aapt2"))
    d8 = str(resolve_tool_in_dir(build_tools, "d8"))
    zipalign = str(resolve_tool_in_dir(build_tools, "zipalign"))
    apksigner = str(resolve_tool_in_dir(build_tools, "apksigner"))

    print(f"Android SDK:        {sdk}")
    print(f"Android NDK:        {ndk.name}")
    print(f"Build-Tools:        {build_tools.name}")
    print(f"Platform JAR:       {android_jar.parent.name}")
    print(f"Target ABIs:        {', '.join(abis)} (profile={args.profile})")

    jni_dir = REPO_ROOT / "target" / "android" / "jniLibs" / args.profile
    jni_dir.mkdir(parents=True, exist_ok=True)
    if not args.skip_rust:
        build_native_libs(
            sdk, ndk, abis, args.min_sdk, args.profile, args.jobs, jni_dir
        )

    kotlin_sources = sorted((ANDROID_APP_DIR / "kotlin").rglob("*.kt"))
    if not kotlin_sources:
        raise SystemExit(
            f"ERROR: No Kotlin sources found under {ANDROID_APP_DIR / 'kotlin'}"
        )

    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="tonarack_apk_") as tmp_str:
        tmp = Path(tmp_str)
        classes_dir = tmp / "classes"
        dex_dir = tmp / "dex"
        dex_dir.mkdir()
        res_zip = tmp / "compiled_res.zip"
        unaligned_apk = tmp / "tonarack-unaligned.apk"
        aligned_apk = tmp / "tonarack-aligned.apk"

        runtime_jars = compile_kotlin_sources(
            kotlin_sources, android_jar, classes_dir, java_bin
        )

        class_files = sorted(classes_dir.rglob("*.class"))
        d8_cmd = [
            d8,
            "--min-api",
            str(args.min_sdk),
            "--lib",
            str(android_jar),
            "--output",
            str(dex_dir),
            *[str(cf) for cf in class_files],
            *[str(jar) for jar in runtime_jars],
        ]
        if args.profile == "release":
            d8_cmd.insert(1, "--release")
        run_checked(d8_cmd)

        run_checked(
            [
                aapt2,
                "compile",
                "--dir",
                str(ANDROID_APP_DIR / "res"),
                "-o",
                str(res_zip),
            ]
        )

        link_cmd = [
            aapt2,
            "link",
            "-I",
            str(android_jar),
            "--manifest",
            str(ANDROID_APP_DIR / "AndroidManifest.xml"),
            "--min-sdk-version",
            str(args.min_sdk),
            "--target-sdk-version",
            str(args.compile_sdk),
            "-o",
            str(unaligned_apk),
            str(res_zip),
        ]
        for suffix in sorted(UNCOMPRESSED_ASSET_SUFFIXES):
            link_cmd.extend(["-0", suffix.lstrip(".")])
        run_checked(link_cmd)

        append_dex_assets_and_jni_libs(
            unaligned_apk, dex_dir, jni_dir, REPO_ROOT / "assets"
        )

        run_checked(
            [
                zipalign,
                "-P",
                "16",
                "-f",
                "4",
                str(unaligned_apk),
                str(aligned_apk),
            ]
        )

        keystore = Path(
            os.environ.get(
                "TONARACK_ANDROID_KEYSTORE",
                str(Path.home() / ".android" / "debug.keystore"),
            )
        )
        key_alias = os.environ.get("TONARACK_ANDROID_KEY_ALIAS", DEBUG_KEY_ALIAS)
        key_pass = os.environ.get("TONARACK_ANDROID_KEY_PASS", DEBUG_KEY_PASS)
        store_pass = os.environ.get("TONARACK_ANDROID_STORE_PASS", DEBUG_KEY_PASS)
        if "TONARACK_ANDROID_KEYSTORE" not in os.environ:
            ensure_debug_keystore(keystore, keytool_bin)

        run_checked(
            [
                apksigner,
                "sign",
                "--ks",
                str(keystore),
                "--ks-key-alias",
                key_alias,
                "--ks-pass",
                f"pass:{store_pass}",
                "--key-pass",
                f"pass:{key_pass}",
                "--out",
                str(args.output),
                str(aligned_apk),
            ]
        )
        run_checked([apksigner, "verify", "--verbose", str(args.output)])

    size_mb = args.output.stat().st_size / (1024.0 * 1024.0)
    print(f"\nBuilt signed APK: {args.output} ({size_mb:.2f} MiB)")

    if args.install:
        adb = resolve_adb_tool(sdk)
        run_checked([adb, "install", "-r", str(args.output)])

    return 0


if __name__ == "__main__":
    sys.exit(main())
