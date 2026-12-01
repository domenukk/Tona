#!/usr/bin/env python3
"""Profile all TonaRack audio simulator presets with bounded build jobs and optional perf capture."""

from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
import time
from pathlib import Path

DEFAULT_PRESETS: tuple[str, ...] = (
    "BassFace",
    "EurorackVibes",
    "GenerativeDream",
    "DuophonicLead",
    "DroneScape",
    "TechnoRumble",
    "GlitchGarden",
    "EtherealPad",
    "LeadScreamer",
    "NoiseIndustrial",
    "CyberpunkBass",
    "HeavenlyChords",
    "KitchenSink",
    "ModuleShowcaseNew",
    "PolysynthShowcase",
    "CaveSoundscape",
    "AdditiveShowcase",
    "AuditShowcase",
    "TonbandTapeSaturated",
    "BenchmarkingParallel",
    "BundledInstruments",
    "SynthesisShowcase",
    "AllModulesShowcase",
)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    """Parse CLI flags for preset profiling."""
    parser = argparse.ArgumentParser(
        prog="profile_all_presets.py",
        description="Build the release TonaRack simulator (-j 4) and profile preset render wall-clock/resource usage.",
    )
    parser.add_argument(
        "--duration",
        type=float,
        default=5.0,
        help="Simulated render duration in seconds per preset (default: 5.0).",
    )
    parser.add_argument(
        "--preset",
        action="append",
        dest="presets",
        help="Specific preset name to profile (repeatable; defaults to all 23 built-in presets).",
    )
    parser.add_argument(
        "--jobs",
        type=int,
        default=4,
        choices=(1, 2, 3, 4),
        help="Bounded Cargo compiler jobs for building simulator (1..4, default: 4).",
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Skip `cargo build --release` if `./target/release/simulator` is already current.",
    )
    parser.add_argument(
        "--perf-preset",
        default="CyberpunkBass",
        help="Preset to profile with `perf record` when `--with-perf` is enabled (default: CyberpunkBass).",
    )
    parser.add_argument(
        "--with-perf",
        action="store_true",
        help="Run `perf record -F 99 -g` into `target/perf.data` after timing presets.",
    )
    return parser.parse_args(argv)


def run_checked(cmd: list[str], cwd: Path) -> None:
    """Run a child command with `stdin=subprocess.DEVNULL` and raise on non-zero exit."""
    res = subprocess.run(cmd, cwd=cwd, stdin=subprocess.DEVNULL, check=False)
    if res.returncode != 0:
        raise RuntimeError(
            f"Command failed with exit code {res.returncode}: {' '.join(cmd)}"
        )


def build_simulator(repo_root: Path, jobs: int) -> Path:
    """Build the release `simulator` binary with bounded `-j` concurrency."""
    print(f"Building simulator in release mode (-j {jobs})...")
    cmd = [
        "cargo",
        "build",
        "--release",
        "-j",
        str(jobs),
        "-p",
        "tonarack",
        "--features",
        "all_nodes",
        "--bin",
        "simulator",
    ]
    run_checked(cmd, cwd=repo_root)
    sim_bin = repo_root / "target" / "release" / "simulator"
    if not sim_bin.is_file():
        raise FileNotFoundError(f"Expected simulator binary not found at {sim_bin}")
    return sim_bin


def profile_preset(
    sim_bin: Path, repo_root: Path, duration: float, preset: str
) -> None:
    """Profile a single preset via `/usr/bin/time -v` if available, else Python wall-clock timing."""
    print(f"Profiling preset: {preset}")
    gnu_time = shutil.which("time")
    duration_arg = f"{duration:g}"
    start = time.perf_counter()
    if gnu_time is not None and Path("/usr/bin/time").is_file():
        cmd = ["/usr/bin/time", "-v", str(sim_bin), duration_arg, preset]
    else:
        cmd = [str(sim_bin), duration_arg, preset]
    run_checked(cmd, cwd=repo_root)
    elapsed = time.perf_counter() - start
    print(f"Completed {preset} in {elapsed:.3f}s wall-clock.")
    print("-" * 40)


def main(argv: list[str] | None = None) -> int:
    """Entry point for preset performance profiling."""
    args = parse_args(argv)
    if args.duration <= 0.0:
        print("--duration must be > 0", file=sys.stderr)
        return 2

    repo_root = Path(__file__).resolve().parent.parent
    presets: tuple[str, ...] = tuple(args.presets) if args.presets else DEFAULT_PRESETS

    try:
        sim_bin = (
            repo_root / "target" / "release" / "simulator"
            if args.skip_build
            else build_simulator(repo_root, args.jobs)
        )
        if not sim_bin.is_file():
            print(f"Simulator binary missing at {sim_bin}", file=sys.stderr)
            return 1

        print("Starting performance analysis for presets...")
        print(
            f"Duration: {args.duration:g} seconds per preset ({len(presets)} presets)"
        )
        print("-" * 40)
        for preset in presets:
            profile_preset(sim_bin, repo_root, args.duration, preset)

        if args.with_perf:
            perf_bin = shutil.which("perf")
            if perf_bin is None:
                print(
                    "`perf` binary not found in PATH; cannot run --with-perf.",
                    file=sys.stderr,
                )
                return 1
            perf_out = repo_root / "target" / "perf.data"
            perf_out.parent.mkdir(parents=True, exist_ok=True)
            print(
                f"Running detailed profiling with perf for {args.perf_preset} -> {perf_out}..."
            )
            run_checked(
                [
                    perf_bin,
                    "record",
                    "-F",
                    "99",
                    "-g",
                    "-o",
                    str(perf_out),
                    "--",
                    str(sim_bin),
                    f"{args.duration:g}",
                    str(args.perf_preset),
                ],
                cwd=repo_root,
            )
    except (OSError, RuntimeError, FileNotFoundError) as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1

    print("Performance analysis complete.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
