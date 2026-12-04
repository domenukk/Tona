#!/usr/bin/env python3
"""Verify self-contained crates.io packaging across all 14 publishable crates.

Usage:
  python3 scripts/verify_release_packages.py         # Full: audit + package + isolated build & run
  python3 scripts/verify_release_packages.py --fast  # Fast: audit + cargo package + tarball checks
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib

REPO_ROOT = Path(__file__).resolve().parent.parent
SCRATCH_PREFIX = "verify_release_pkgs_"
EXPECTED_LICENSE = "MIT OR Apache-2.0"
MAX_CRATE_BYTES = 8 * 1024 * 1024
CRATES_IO_CAP_BYTES = 10 * 1024 * 1024
MIB_DIVISOR = 1024 * 1024
KIB_DIVISOR = 1024
MIN_KEYWORDS = 1
MAX_KEYWORDS = 5
MAX_KEYWORD_LEN = 20
MIN_CATEGORIES = 1
MAX_CATEGORIES = 5
CARGO_JOBS = "4"
DEFAULT_SWAP_MAX = "8G"

WORKSTATION_PATH_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    (
        "usr_local",
        re.compile(
            r"/" + r"usr/local/(?!lib(?:64)?/(?:lv2|vst3|clap)\b)[A-Za-z0-9_.-]+"
        ),
    ),
    ("linux_home", re.compile(r"/" + r"home/[A-Za-z0-9_.-]+/")),
    ("macos_users", re.compile(r"/" + r"Users/[A-Za-z0-9_.-]+/")),
    ("windows_users", re.compile(r"[A-Za-z]:(?:\\{1,2}|/)" + r"[Uu]sers(?:\\{1,2}|/)")),
)
EDITION_2024_MIN_RUST_VERSION: tuple[int, int, int] = (1, 85, 0)
CARGO_TREE_PKG_LINE_RE = re.compile(
    r"^([A-Za-z0-9_-]+)\s+v([0-9]+\.[0-9]+\.[0-9]+[^\s]*)"
)
BINARY_SUFFIXES = frozenset(
    {
        ".ttf",
        ".otf",
        ".woff",
        ".woff2",
        ".png",
        ".jpg",
        ".gif",
        ".wav",
        ".flac",
        ".ogg",
        ".wasm",
    }
)
INCLUDE_MACRO_HEAD_RE = re.compile(r"\binclude_(?:str|bytes|template)!\s*\(")
CFG_TEST_ATTR_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*(?:test\b|all\s*\(\s*test\b)")
KEYWORD_VALID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_+-]*$")


@dataclass(frozen=True)
class PublishableCrate:
    name: str
    rel_dir: str
    required_entries: tuple[str, ...] = ()


@dataclass(frozen=True)
class PackagedCrateInfo:
    spec: PublishableCrate
    version: str
    tarball_path: Path
    size_bytes: int
    file_count: int


PUBLISHABLE_CRATES: tuple[PublishableCrate, ...] = (
    PublishableCrate("tonband-macros", "crates/tonband-macros"),
    PublishableCrate("vut-derive", "crates/vut-derive"),
    PublishableCrate("vut-core", "crates/vut-core"),
    PublishableCrate("tona-studio-protocol", "crates/tona-studio-protocol"),
    PublishableCrate("tonarack-common", "crates/tonarack-common"),
    PublishableCrate("vut", "crates/vut"),
    PublishableCrate(
        "tonband",
        "crates/tonband",
        ("docs/modules/poly_synth.md", "docs/modules/ladder_filter.md"),
    ),
    PublishableCrate("vut-audio", "crates/vut-audio"),
    PublishableCrate("tona-compiler", "crates/tona-compiler"),
    PublishableCrate(
        "tona-video",
        "crates/tona-video",
        (
            "shaders/background_sdf_scene.tmpl.wgsl",
            "shaders/custom_user_scene.tmpl.wgsl",
        ),
    ),
    PublishableCrate(
        "tonalang",
        "crates/tonalang",
        (
            "SPEC.md",
            "assets/fonts/NotoSansMono-Regular.ttf",
            "assets/fonts/OFL.txt",
            "shaders/custom_user_scene.tmpl.wgsl",
            "shaders/include/visual_uniforms.tmpl.wgsl",
            "prompts/coproducer_live_turn.tmpl.md",
            "prompts/coproducer_user_turn.tmpl.md",
            "prompts/root/coproducer_system.tmpl.md",
            "prompts/root/inline_edit.tmpl.md",
            "prompts/root/agent_system.tmpl.md",
            "prompts/root/tools.tmpl.md",
        ),
    ),
    PublishableCrate("tona-studio-core", "crates/tona-studio-core"),
    PublishableCrate("tona-project-store", "crates/tona-project-store"),
    PublishableCrate("tona-studio-native", "crates/tona-studio-native"),
)

UNPACKED_CHECK_MATRIX: tuple[tuple[str, str, tuple[str, ...]], ...] = (
    ("tonband-macros", "tonband-macros", ("--lib",)),
    ("vut-derive", "vut-derive", ("--lib",)),
    ("vut-core (default)", "vut-core", ("--lib",)),
    ("vut-core (--all-features)", "vut-core", ("--lib", "--all-features")),
    (
        "vut-core (--no-default-features --features alloc)",
        "vut-core",
        ("--lib", "--no-default-features", "--features", "alloc"),
    ),
    (
        "tona-studio-protocol (default --lib)",
        "tona-studio-protocol",
        ("--lib",),
    ),
    (
        "tona-studio-protocol (--features dev-tools --bins)",
        "tona-studio-protocol",
        ("--lib", "--features", "dev-tools", "--bins"),
    ),
    (
        "tona-studio-protocol (--no-default-features --features alloc)",
        "tona-studio-protocol",
        ("--lib", "--no-default-features", "--features", "alloc"),
    ),
    ("tonarack-common", "tonarack-common", ("--lib",)),
    (
        "vut (--lib --examples --features desktop)",
        "vut",
        ("--lib", "--examples", "--features", "desktop"),
    ),
    ("tonband (--lib --examples)", "tonband", ("--lib", "--examples")),
    (
        "tonband (--features dev-tools --bins)",
        "tonband",
        ("--features", "dev-tools", "--bins"),
    ),
    (
        "tonband (--no-default-features --examples)",
        "tonband",
        ("--lib", "--examples", "--no-default-features"),
    ),
    (
        "tonband (Cortex-M33 embedded-dsp + aot-exports)",
        "tonband",
        (
            "--lib",
            "--target",
            "thumbv8m.main-none-eabihf",
            "--no-default-features",
            "--features",
            "embedded-dsp,aot-exports",
        ),
    ),
    (
        "tonband (wasm32 --no-default-features)",
        "tonband",
        ("--lib", "--target", "wasm32-unknown-unknown", "--no-default-features"),
    ),
    (
        "tonband (--no-default-features --features fuzz,dev-tools --bins)",
        "tonband",
        ("--bins", "--no-default-features", "--features", "fuzz,dev-tools"),
    ),
    ("tonband (--features vst3)", "tonband", ("--lib", "--features", "vst3")),
    (
        "tonband (--features flm-gpu-wgpu)",
        "tonband",
        ("--lib", "--features", "flm-gpu-wgpu"),
    ),
    (
        "tonband (wasm32 std,flm-gpu-wgpu)",
        "tonband",
        (
            "--lib",
            "--target",
            "wasm32-unknown-unknown",
            "--no-default-features",
            "--features",
            "std,flm-gpu-wgpu",
        ),
    ),
    ("vut-audio (--lib --examples)", "vut-audio", ("--lib", "--examples")),
    ("vut-audio (--tests)", "vut-audio", ("--lib", "--tests")),
    ("vut-audio (--features video)", "vut-audio", ("--lib", "--features", "video")),
    ("tona-compiler", "tona-compiler", ("--lib", "--bins")),
    ("tona-video", "tona-video", ("--lib",)),
    (
        "tonalang (default LGPL-free --bins --examples)",
        "tonalang",
        ("--bins", "--examples"),
    ),
    (
        "tonalang (--features server,mp3,dev-tools --bins --examples)",
        "tonalang",
        ("--features", "server,mp3,dev-tools", "--bins", "--examples"),
    ),
    (
        "tonalang (--features server,flm,flm-agent)",
        "tonalang",
        ("--lib", "--features", "server,flm,flm-agent"),
    ),
    ("tona-studio-core (default)", "tona-studio-core", ("--lib",)),
    (
        "tona-studio-core (--no-default-features)",
        "tona-studio-core",
        ("--lib", "--no-default-features"),
    ),
    ("tona-project-store", "tona-project-store", ("--lib",)),
    ("tona-studio-native", "tona-studio-native", ("--lib",)),
)

CONSUMER_MAIN_RS = """\
#![deny(unexpected_cfgs)]

use tonband::{
    data_model::{NodeState, deserialize_node_state_json, serialize_node_state_json},
    io::WavReader,
    prelude::*,
};
use tonalang::prelude::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ParamEnum)]
pub enum ConsumerCurve {
    #[default]
    Gentle,
    Firm,
}

#[audio_node]
#[derive(Debug, Default)]
#[node(name = "ConsumerClipper", doc = "docs/modules/consumer_clipper.md")]
#[inputs(audio_in(Audio, required, doc = "Stereo input"))]
#[outputs(audio_out(Audio, required, doc = "Clipped stereo output"))]
pub struct ConsumerClipperNode {
    #[parameter(label = "Drive", min = 1.0, max = 4.0, default = 1.5)]
    pub drive: f32,
    #[parameter(label = "Curve", enum_type = ConsumerCurve, default = 0.0)]
    pub curve: f32,
}

impl ConsumerClipperNode {
    pub fn process(
        &mut self,
        inputs: ConsumerClipperNodeInputs<'_>,
        outputs: &mut ConsumerClipperNodeOutputsWriter<'_>,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);
        if let Some(in_buf) = inputs.audio_in {
            let gain = match self.curve_enum() {
                ConsumerCurve::Gentle => self.drive,
                ConsumerCurve::Firm => self.drive * 1.25,
            };
            for (dst, &src) in out.as_raw_mut().iter_mut().zip(in_buf.as_raw().iter()) {
                *dst = (src * gain).clamp(-1.0, 1.0);
            }
        } else {
            out.as_raw_mut().fill(0.0);
        }
        outputs.set_audio_out(out, pool);
    }
}

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 256;
const CHORD_NOTES: [u8; 3] = [60, 64, 67];
const TEST_SCRIPT: &str = r#"
bpm: 128
root: C2
lead = Saw(voices: 2, decay: 220ms).lpf(cutoff: 2600hz, res: 0.3, type: #ladder)
#intro 2bars {
    lead [C3 E3 G3 B3] * 2
}
song {
    #intro
}
"#;

fn assert_finite_and_audible(interleaved: &[f32], label: &str) -> (f32, f64) {
    assert!(!interleaved.is_empty() && interleaved.len().is_multiple_of(2), "{label}: invalid stereo length");
    let mut peak = 0.0_f32;
    let mut energy = 0.0_f64;
    for &s in interleaved {
        assert!(s.is_finite(), "{label}: non-finite sample {s}");
        peak = peak.max(s.abs());
        energy += f64::from(s) * f64::from(s);
    }
    let rms = (energy / (interleaved.len() as f64)).sqrt();
    assert!(peak > 1.0e-3 && rms > 1.0e-4, "{label}: silent output peak={peak} rms={rms}");
    (peak, rms)
}

fn main() {
    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    graph
        .chain(&[(1, "PolySynth"), (2, "LadderFilter"), (3, "MasterBus")])
        .expect("chain PolySynth->LadderFilter->MasterBus");
    let cutoff = graph.param_index(2, "cutoff").expect("cutoff index");
    let res = graph.param_index(2, "res").expect("res index");
    assert!(graph.set_node_parameter_fast(2, cutoff, 2_400.0));
    assert!(graph.set_node_parameter_fast(2, res, 0.35));
    for note in CHORD_NOTES {
        assert!(graph.note_on(1, 0, note, 0.85, 0));
    }
    let mut all_pcm = Vec::new();
    let mut interleaved_blk = [0.0_f32; BLOCK_FRAMES * 2];
    for blk in 0..48_usize {
        if blk == 32 {
            for note in CHORD_NOTES {
                assert!(graph.note_off(1, 0, note, 0));
            }
        }
        assert_eq!(graph.render_interleaved_into(&mut interleaved_blk), BLOCK_FRAMES);
        all_pcm.extend_from_slice(&interleaved_blk);
    }
    let (g_peak, g_rms) = assert_finite_and_audible(&all_pcm, "EmbeddedModularGraph");
    println!("  [ok] tonband::prelude chain+render_interleaved_into peak={g_peak:.4} rms={g_rms:.5}");

    let formatted = format_script(TEST_SCRIPT);
    assert_eq!(formatted, format_script(&formatted), "format_script must be idempotent");
    let rendered = render_script(&formatted, SAMPLE_RATE_HZ, Some(0.6)).expect("render_script");
    assert!(rendered.warnings.is_empty(), "warnings: {:?}", rendered.warnings);
    let (v_peak, v_rms) = assert_finite_and_audible(&rendered.samples, "render_script");
    let wav = rendered.to_wav16_bytes().expect("to_wav16_bytes");
    let flac = rendered.to_flac16_bytes().expect("to_flac16_bytes");
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&flac[..4], b"fLaC");
    let decoded_flac = WavReader::from_bytes(&flac).expect("RFC 9639 FLAC decode");
    assert_eq!(decoded_flac.read_samples().len(), rendered.samples.len());

    let mut live = AudioRuntime::from_script(&formatted, SAMPLE_RATE_HZ).expect("from_script");
    assert_eq!(live.render_interleaved_into(&mut interleaved_blk), BLOCK_FRAMES);
    assert!(live.hot_reload_script(&formatted).expect("hot_reload_script").is_empty());
    println!("  [ok] tonalang::prelude render_script+WAV16+FLAC16+AudioRuntime peak={v_peak:.4} rms={v_rms:.5}");

    let clipper = ConsumerClipperNode { drive: 2.0, curve: 1.0 };
    assert_eq!(clipper.definition().name, "ConsumerClipper");
    let state_box: Box<dyn NodeState> = Box::new(ConsumerClipperState { drive: 2.0, curve: 1.0 });
    let state_json = serialize_node_state_json(&*state_box).expect("serialize custom NodeState");
    let restored_state = deserialize_node_state_json(&state_json).expect("deserialize custom NodeState");
    assert_eq!(restored_state.module_name(), "ConsumerClipper");
    println!("  [ok] external #[audio_node] + #[derive(ParamEnum)] + typetag NodeState roundtrip");
}
"""


class VerificationError(RuntimeError):
    """Raised when a release packaging invariant fails."""


def resolve_repo_toolchain_channel() -> str | None:
    toolchain_path = REPO_ROOT / "rust-toolchain.toml"
    if not toolchain_path.is_file():
        return None
    parsed = tomllib.loads(toolchain_path.read_text(encoding="utf-8"))
    tc = parsed.get("toolchain")
    if isinstance(tc, dict):
        ch = tc.get("channel")
        if isinstance(ch, str) and ch.strip():
            return ch.strip()
    return None


def build_cargo_env(target_dir: Path | None = None) -> dict[str, str]:
    env = os.environ.copy()
    env.setdefault("CARGO_BUILD_JOBS", CARGO_JOBS)
    env.setdefault("CGROUP_SWAP_MAX", DEFAULT_SWAP_MAX)
    if "RUSTUP_TOOLCHAIN" not in env:
        channel = resolve_repo_toolchain_channel()
        if channel is not None:
            env["RUSTUP_TOOLCHAIN"] = channel
    if target_dir is not None:
        env["CARGO_TARGET_DIR"] = str(target_dir)
    return env


def run_cmd(
    cmd: list[str], *, cwd: Path, env: dict[str, str], capture: bool = False
) -> None:
    res = subprocess.run(
        cmd,
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        text=True,
        capture_output=capture,
        check=False,
    )
    if res.returncode != 0:
        detail = f"\nstdout:\n{res.stdout}\nstderr:\n{res.stderr}" if capture else ""
        raise VerificationError(
            f"Command failed (exit {res.returncode}): {' '.join(cmd)}{detail}"
        )


def scan_balanced(source: str, start: int, open_ch: str, close_ch: str) -> int | None:
    depth, in_str, escaped, idx = 1, False, False, start
    while idx < len(source):
        ch = source[idx]
        if in_str:
            escaped = (not escaped) and ch == "\\"
            if ch == '"' and not escaped:
                in_str = False
        elif ch == '"':
            in_str = True
        elif ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return idx
        idx += 1
    return None


def compute_cfg_test_ranges(source: str) -> list[tuple[int, int]]:
    ranges: list[tuple[int, int]] = []
    for match in CFG_TEST_ATTR_RE.finditer(source):
        brace = source.find("{", match.end())
        semi = source.find(";", match.end())
        if brace == -1:
            continue
        if 0 <= semi < brace:
            ranges.append((match.start(), semi + 1))
        elif (close := scan_balanced(source, brace + 1, "{", "}")) is not None:
            ranges.append((match.start(), close + 1))
    return ranges


def verify_production_includes(crate_dir: Path, crate_name: str) -> None:
    for rs_path in sorted(crate_dir.rglob("*.rs")):
        rel = rs_path.relative_to(crate_dir).as_posix()
        if (
            rel.startswith(("tests/", "benches/", "fuzz/"))
            or rel.endswith("/tests.rs")
            or rel == "src/tests.rs"
            or "/tests/" in rel
        ):
            continue
        source = rs_path.read_text(encoding="utf-8")
        test_ranges = compute_cfg_test_ranges(source)
        for match in INCLUDE_MACRO_HEAD_RE.finditer(source):
            if any(lo <= match.start() < hi for lo, hi in test_ranges):
                continue
            if (close := scan_balanced(source, match.end(), "(", ")")) is None:
                continue
            arg = " ".join(source[match.end() : close].split())
            line_no = source.count("\n", 0, match.start()) + 1
            literals = re.findall(r'"([^"]+)"', arg)
            if "OUT_DIR" in arg or (not literals and "CARGO_MANIFEST_DIR" not in arg):
                continue
            if "CARGO_MANIFEST_DIR" in arg:
                suffix = literals[-1] if literals else ""
                require(
                    ".." not in Path(suffix).parts
                    and (crate_dir / suffix.lstrip("/")).exists(),
                    f"{crate_name}: invalid CARGO_MANIFEST_DIR include at {rel}:{line_no}: {suffix}",
                )
                continue
            rel_target = literals[0]
            base_dir = (
                crate_dir if "include_template!" in match.group(0) else rs_path.parent
            )
            lexical = Path(os.path.normpath(base_dir / rel_target))
            require(
                lexical.is_relative_to(crate_dir),
                f"{crate_name}: include escape at {rel}:{line_no}: {rel_target}",
            )
            require(
                (base_dir / rel_target).exists(),
                f"{crate_name}: missing include at {rel}:{line_no}: {rel_target}",
            )


def check_dep_table(
    crate_name: str,
    section: str,
    deps: dict[str, object],
    ws_deps: dict[str, object],
    *,
    is_dev: bool,
    sibling_versions: dict[str, str] | None = None,
    allowed_earlier_siblings: frozenset[str] | None = None,
) -> None:
    for dep_name, spec in deps.items():
        if isinstance(spec, str) and spec.strip():
            effective: dict[str, object] = {"version": spec}
        elif isinstance(spec, dict):
            ws_target = spec.get("package", dep_name)
            if spec.get("workspace") is True:
                raw_ws = ws_deps.get(ws_target) if isinstance(ws_target, str) else None
                if isinstance(raw_ws, str) and raw_ws.strip():
                    base_ws: dict[str, object] = {"version": raw_ws}
                elif isinstance(raw_ws, dict):
                    base_ws = dict(raw_ws)
                else:
                    raise VerificationError(
                        f"{crate_name}: missing workspace dep `{ws_target}` in [{section}]"
                    )
                effective = {
                    **base_ws,
                    **{k: v for k, v in spec.items() if k != "workspace"},
                }
            else:
                effective = spec
        else:
            continue
        if (isinstance(spec, dict) and "git" in spec) or "git" in effective:
            raise VerificationError(
                f"{crate_name}: forbidden `git =` dep `{dep_name}` in [{section}]"
            )
        pkg_target = effective.get("package", dep_name)
        is_sibling = (
            isinstance(pkg_target, str)
            and sibling_versions is not None
            and pkg_target in sibling_versions
        )
        if not is_dev and ("path" in effective or is_sibling):
            if "path" not in effective:
                raise VerificationError(
                    f"{crate_name}: sibling dep `{pkg_target}` in [{section}] must specify `path = ...`"
                )
            dep_ver = effective.get("version")
            if not isinstance(dep_ver, str) or not dep_ver.strip():
                raise VerificationError(
                    f"{crate_name}: path dep `{dep_name}` in [{section}] lacks version"
                )
            if isinstance(pkg_target, str) and sibling_versions is not None:
                expected_ver = sibling_versions.get(pkg_target)
                if expected_ver is None:
                    raise VerificationError(
                        f"{crate_name}: non-dev path dep `{pkg_target}` in [{section}] is not publishable"
                    )
                normalized_dep_ver = dep_ver.removeprefix("=")
                if normalized_dep_ver != expected_ver:
                    raise VerificationError(
                        f"{crate_name}: path dep `{pkg_target}` version `{dep_ver}` != `{expected_ver}` in [{section}]"
                    )
                if (
                    allowed_earlier_siblings is not None
                    and pkg_target not in allowed_earlier_siblings
                ):
                    raise VerificationError(
                        f"{crate_name}: path dep `{pkg_target}` violates topological publish order in [{section}]"
                    )


def require(cond: bool, msg: str) -> None:
    if not cond:
        raise VerificationError(msg)


def verify_workspace_publishable_partition() -> dict[str, str]:
    discovered_publishable: dict[str, str] = {}
    for manifest_path in sorted((REPO_ROOT / "crates").glob("*/Cargo.toml")):
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        pkg = manifest.get("package")
        if not isinstance(pkg, dict):
            continue
        name = pkg.get("name")
        version = pkg.get("version")
        if not isinstance(name, str) or not isinstance(version, str):
            raise VerificationError(f"{manifest_path}: invalid [package] name/version")
        if pkg.get("publish") not in (False, []):
            discovered_publishable[name] = version
    expected_names = {s.name for s in PUBLISHABLE_CRATES}
    if set(discovered_publishable.keys()) != expected_names:
        missing = sorted(expected_names - set(discovered_publishable.keys()))
        extra = sorted(set(discovered_publishable.keys()) - expected_names)
        raise VerificationError(
            f"Publishable crate partition mismatch: missing={missing}, unlisted={extra}"
        )
    return discovered_publishable


def parse_rust_version(raw: str, context: str) -> tuple[int, int, int]:
    """Parse a 2- or 3-component Cargo `rust-version` string into `(major, minor, patch)`."""
    cleaned = raw.strip()
    parts = cleaned.split(".")
    if len(parts) not in (2, 3) or not all(p.isdigit() for p in parts):
        raise VerificationError(f"{context}: invalid rust-version `{raw}`")
    nums = [int(p) for p in parts]
    if len(nums) == 2:
        nums.append(0)
    return (nums[0], nums[1], nums[2])


def format_rust_version(ver: tuple[int, int, int]) -> str:
    return f"{ver[0]}.{ver[1]}.{ver[2]}"


def check_crate_msrv_floor(
    crate_name: str,
    declared_rust_version: str | None,
    resolved_deps: list[tuple[str, str]],
    rust_versions_by_pkg: dict[tuple[str, str], str],
) -> tuple[int, int, int]:
    """Verify `crate_name` declares `rust-version` >= edition 2024 and all resolved deps."""
    if not isinstance(declared_rust_version, str) or not declared_rust_version.strip():
        raise VerificationError(f"{crate_name}: missing explicit `rust-version`")
    declared = parse_rust_version(declared_rust_version, crate_name)
    require(
        declared >= EDITION_2024_MIN_RUST_VERSION,
        f"{crate_name}: declared rust-version `{declared_rust_version}` is below "
        f"edition 2024 floor `{format_rust_version(EDITION_2024_MIN_RUST_VERSION)}`",
    )
    max_dep_ver = EDITION_2024_MIN_RUST_VERSION
    max_dep_label = "edition=2024"
    for dep_name, dep_ver in resolved_deps:
        if dep_name == crate_name:
            continue
        dep_rv_raw = rust_versions_by_pkg.get((dep_name, dep_ver))
        if dep_rv_raw is None:
            continue
        dep_rv = parse_rust_version(dep_rv_raw, f"{dep_name}@{dep_ver}")
        if dep_rv > max_dep_ver:
            max_dep_ver = dep_rv
            max_dep_label = f"{dep_name}@{dep_ver} ({dep_rv_raw})"
    if declared < max_dep_ver:
        raise VerificationError(
            f"{crate_name}: declared rust-version `{declared_rust_version}` is lower than "
            f"transitive default dependency floor `{format_rust_version(max_dep_ver)}` "
            f"required by {max_dep_label}"
        )
    return max_dep_ver


def verify_transitive_msrv_floors(
    declared_msrv: dict[str, str], env: dict[str, str]
) -> None:
    """Verify every publishable crate's `rust-version` >= its default normal+build dependency tree."""
    meta_res = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--all-features"],
        cwd=REPO_ROOT,
        env=env,
        stdin=subprocess.DEVNULL,
        text=True,
        capture_output=True,
        check=False,
    )
    if meta_res.returncode != 0:
        raise VerificationError(
            f"cargo metadata failed (exit {meta_res.returncode}):\n{meta_res.stderr}"
        )
    metadata = json.loads(meta_res.stdout)
    packages = metadata.get("packages")
    require(isinstance(packages, list), "cargo metadata missing `packages` list")
    rust_versions_by_pkg: dict[tuple[str, str], str] = {}
    for pkg in packages:
        if not isinstance(pkg, dict):
            continue
        name = pkg.get("name")
        ver = pkg.get("version")
        rv = pkg.get("rust_version")
        if (
            isinstance(name, str)
            and isinstance(ver, str)
            and isinstance(rv, str)
            and rv.strip()
        ):
            rust_versions_by_pkg[(name, ver)] = rv.strip()

    for spec in PUBLISHABLE_CRATES:
        tree_res = subprocess.run(
            [
                "cargo",
                "tree",
                "-p",
                spec.name,
                "--target",
                "all",
                "-e",
                "normal,build",
                "--prefix",
                "none",
            ],
            cwd=REPO_ROOT,
            env=env,
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            check=False,
        )
        if tree_res.returncode != 0:
            raise VerificationError(
                f"cargo tree failed for {spec.name} (exit {tree_res.returncode}):\n{tree_res.stderr}"
            )
        resolved_deps: list[tuple[str, str]] = []
        seen_deps: set[tuple[str, str]] = set()
        for raw_line in tree_res.stdout.splitlines():
            match = CARGO_TREE_PKG_LINE_RE.match(raw_line.strip())
            if match is None:
                continue
            pair = (match.group(1), match.group(2))
            if pair not in seen_deps:
                seen_deps.add(pair)
                resolved_deps.append(pair)
        check_crate_msrv_floor(
            spec.name,
            declared_msrv.get(spec.name),
            resolved_deps,
            rust_versions_by_pkg,
        )


def verify_crate_manifest_and_sources(
    spec: PublishableCrate,
    ws_pkg: dict[str, object],
    ws_deps: dict[str, object],
    sibling_versions: dict[str, str],
    allowed_earlier_siblings: frozenset[str],
) -> tuple[str, str]:
    crate_dir = REPO_ROOT / spec.rel_dir
    manifest = tomllib.loads((crate_dir / "Cargo.toml").read_text(encoding="utf-8"))
    pkg = manifest.get("package")
    if not isinstance(pkg, dict) or pkg.get("name") != spec.name:
        raise VerificationError(f"{spec.name}: invalid [package] table")
    require(pkg.get("publish") not in (False, []), f"{spec.name}: publish is disabled")

    version = pkg.get("version")
    if not isinstance(version, str) or not version.strip():
        raise VerificationError(f"{spec.name}: missing package.version")
    raw_lic, raw_repo = pkg.get("license"), pkg.get("repository")
    lic = (
        ws_pkg.get("license")
        if isinstance(raw_lic, dict) and raw_lic.get("workspace")
        else raw_lic
    )
    repo = (
        ws_pkg.get("repository")
        if isinstance(raw_repo, dict) and raw_repo.get("workspace")
        else raw_repo
    )
    require(
        lic == EXPECTED_LICENSE,
        f"{spec.name}: expected license `{EXPECTED_LICENSE}`, got `{lic}`",
    )
    require(
        isinstance(repo, str) and repo.startswith("https://"),
        f"{spec.name}: invalid repository `{repo}`",
    )
    raw_rv = pkg.get("rust-version")
    rust_ver = (
        ws_pkg.get("rust-version")
        if isinstance(raw_rv, dict) and raw_rv.get("workspace")
        else raw_rv
    )
    require(
        isinstance(rust_ver, str) and bool(rust_ver.strip()),
        f"{spec.name}: missing `rust-version`",
    )
    assert isinstance(rust_ver, str)
    parse_rust_version(rust_ver, spec.name)
    expected_doc_url = f"https://docs.rs/{spec.name}"
    doc_url = pkg.get("documentation")
    require(
        doc_url == expected_doc_url,
        f"{spec.name}: expected documentation `{expected_doc_url}`, got `{doc_url}`",
    )
    desc = pkg.get("description")
    require(
        isinstance(desc, str) and bool(desc.strip()),
        f"{spec.name}: missing description",
    )

    keywords, cats = pkg.get("keywords"), pkg.get("categories")
    require(
        isinstance(keywords, list)
        and MIN_KEYWORDS <= len(keywords) <= MAX_KEYWORDS
        and all(
            isinstance(k, str)
            and len(k) <= MAX_KEYWORD_LEN
            and KEYWORD_VALID_RE.match(k)
            for k in keywords
        ),
        f"{spec.name}: invalid crates.io keywords {keywords}",
    )
    require(
        isinstance(cats, list)
        and MIN_CATEGORIES <= len(cats) <= MAX_CATEGORIES
        and all(isinstance(c, str) and bool(c.strip()) for c in cats),
        f"{spec.name}: invalid crates.io categories {cats}",
    )
    readme = pkg.get("readme", "README.md")
    require(
        isinstance(readme, str)
        and (crate_dir / readme).is_file()
        and (crate_dir / readme).stat().st_size > 0,
        f"{spec.name}: missing or empty README `{readme}`",
    )

    dep_sections = (
        ("dependencies", False),
        ("build-dependencies", False),
        ("dev-dependencies", True),
    )
    for sec, is_dev in dep_sections:
        if isinstance(tbl := manifest.get(sec), dict):
            check_dep_table(
                spec.name,
                sec,
                tbl,
                ws_deps,
                is_dev=is_dev,
                sibling_versions=sibling_versions,
                allowed_earlier_siblings=allowed_earlier_siblings,
            )
    if isinstance(targets := manifest.get("target"), dict):
        for cfg_key, cfg_tbl in targets.items():
            for sec, is_dev in dep_sections if isinstance(cfg_tbl, dict) else ():
                if isinstance(tbl := cfg_tbl.get(sec), dict):
                    check_dep_table(
                        spec.name,
                        f"target.{cfg_key}.{sec}",
                        tbl,
                        ws_deps,
                        is_dev=is_dev,
                        sibling_versions=sibling_versions,
                        allowed_earlier_siblings=allowed_earlier_siblings,
                    )

    verify_production_includes(crate_dir, spec.name)
    return version, rust_ver


def audit_crate_tarball(
    spec: PublishableCrate, version: str, tarball: Path
) -> PackagedCrateInfo:
    require(tarball.is_file(), f"{spec.name}: missing packaged archive {tarball}")
    size_bytes = tarball.stat().st_size
    require(
        size_bytes < MAX_CRATE_BYTES,
        f"{spec.name}: {size_bytes} B exceeds {MAX_CRATE_BYTES} B limit (cap {CRATES_IO_CAP_BYTES} B)",
    )
    prefix, seen_rel = f"{spec.name}-{version}/", set[str]()
    with tarfile.open(tarball, "r:gz") as tf:
        for member in (m for m in tf.getmembers() if m.isfile()):
            require(
                member.name.startswith(prefix),
                f"{spec.name}: unexpected entry `{member.name}`",
            )
            rel_name = member.name[len(prefix) :]
            seen_rel.add(rel_name)
            if (
                Path(rel_name).suffix.lower() in BINARY_SUFFIXES
                or (handle := tf.extractfile(member)) is None
            ):
                continue
            text = handle.read().decode("utf-8", errors="ignore")
            for label, pattern in WORKSTATION_PATH_PATTERNS:
                if (hit := pattern.search(text)) is not None:
                    raise VerificationError(
                        f"{spec.name}: workstation path leak ({label}: `{hit.group(0)}`) in `{rel_name}`"
                    )
    for req in (
        "Cargo.toml",
        "README.md",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        *spec.required_entries,
    ):
        require(req in seen_rel, f"{spec.name}: tarball missing required entry `{req}`")
    return PackagedCrateInfo(spec, version, tarball, size_bytes, len(seen_rel))


REFTABLE_STAGE_PREFIX = "verify_release_stage_"
REFTABLE_REFSTORAGE = "reftable"


def repo_uses_reftable(repo_root: Path) -> bool:
    """Return True when the Git repository uses `extensions.refstorage=reftable`."""
    res = subprocess.run(
        ["git", "config", "--local", "--get", "extensions.refstorage"],
        cwd=repo_root,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        check=False,
    )
    return res.returncode == 0 and res.stdout.strip().lower() == REFTABLE_REFSTORAGE


def stage_non_git_workspace(repo_root: Path, stage_dir: Path) -> None:
    """Mirror tracked and non-ignored workspace files without `.git` for Cargo `gix` compatibility."""
    res = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=repo_root,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
    )
    if res.returncode != 0:
        raise VerificationError(
            f"git ls-files failed (exit {res.returncode}): "
            f"{res.stderr.decode('utf-8', errors='replace')}"
        )
    stage_dir.mkdir(parents=True, exist_ok=True)
    for raw_rel in res.stdout.split(b"\x00"):
        if not raw_rel:
            continue
        rel = raw_rel.decode("utf-8")
        src = repo_root / rel
        if not src.exists() and not src.is_symlink():
            continue
        dst = stage_dir / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        if src.is_symlink():
            os.symlink(os.readlink(src), dst)
        elif src.is_file():
            if rel == "Cargo.toml":
                raw = src.read_text(encoding="utf-8")
                rewritten = re.sub(
                    r'(path\s*=\s*")(\.\./[^"]+)(")',
                    lambda m: (
                        f"{m.group(1)}{(repo_root / m.group(2)).resolve()}{m.group(3)}"
                        if (repo_root / m.group(2)).exists()
                        else m.group(0)
                    ),
                    raw,
                )
                dst.write_text(rewritten, encoding="utf-8")
                continue
            try:
                os.link(src, dst)
            except OSError:
                shutil.copy2(src, dst)


def package_all_crates(
    versions: dict[str, str], env: dict[str, str]
) -> list[PackagedCrateInfo]:
    target_dir = Path(env.get("CARGO_TARGET_DIR", str(REPO_ROOT / "target")))
    pkg_dir = target_dir / "package"
    pkg_env = dict(env)
    pkg_env["CARGO_TARGET_DIR"] = str(target_dir)
    stage_dir: Path | None = None
    pkg_cwd = REPO_ROOT
    if repo_uses_reftable(REPO_ROOT):
        stage_dir = (
            Path(tempfile.gettempdir()) / f"{REFTABLE_STAGE_PREFIX}{os.getpid()}"
        )
        if stage_dir.exists():
            shutil.rmtree(stage_dir)
        stage_non_git_workspace(REPO_ROOT, stage_dir)
        pkg_cwd = stage_dir
    packaged: list[PackagedCrateInfo] = []
    try:
        for spec in PUBLISHABLE_CRATES:
            ver = versions[spec.name]
            cmd = [
                "cargo",
                "package",
                "--no-verify",
                "--allow-dirty",
                "--exclude-lockfile",
                "-p",
                spec.name,
            ]
            run_cmd(cmd, cwd=pkg_cwd, env=pkg_env, capture=True)
            info = audit_crate_tarball(spec, ver, pkg_dir / f"{spec.name}-{ver}.crate")
            print(
                f"  [pkg] {spec.name:22s} v{ver}  {info.size_bytes:9d} B "
                f"({info.size_bytes / KIB_DIVISOR:7.1f} KiB / {info.size_bytes / MIB_DIVISOR:5.2f} MiB)  "
                f"{info.file_count:4d} files"
            )
            packaged.append(info)
    finally:
        if stage_dir is not None and stage_dir.exists():
            try:
                shutil.rmtree(stage_dir)
            except OSError as exc:
                print(
                    f"warning: failed to clean up {stage_dir}: {exc}", file=sys.stderr
                )
    return packaged


def build_patch_table(unpacked_dir: Path, packaged: list[PackagedCrateInfo]) -> str:
    lines = ["[patch.crates-io]"]
    for info in packaged:
        lines.append(
            f'{info.spec.name} = {{ path = "{(unpacked_dir / f"{info.spec.name}-{info.version}").as_posix()}" }}'
        )
    return "\n".join(lines) + "\n"


def run_isolated_full_verification(
    packaged: list[PackagedCrateInfo], scratch_dir: Path
) -> None:
    unpacked_dir = scratch_dir / "unpacked"
    consumer_dir = scratch_dir / "consumer"
    target_dir = scratch_dir / "target"
    (unpacked_dir / ".cargo").mkdir(parents=True, exist_ok=True)
    (consumer_dir / "src").mkdir(parents=True, exist_ok=True)

    for info in packaged:
        with tarfile.open(info.tarball_path, "r:gz") as tf:
            tf.extractall(path=unpacked_dir, filter="data")

    patch_toml = build_patch_table(unpacked_dir, packaged)
    (unpacked_dir / ".cargo" / "config.toml").write_text(patch_toml, encoding="utf-8")
    versions = {info.spec.name: info.version for info in packaged}
    (consumer_dir / "Cargo.toml").write_text(
        "[workspace]\n\n[package]\n"
        'name = "tona-release-consumer-smoke"\nversion = "0.1.0"\nedition = "2024"\npublish = false\n\n'
        "[profile.dev.package.tonband]\nopt-level = 2\n\n[dependencies]\n"
        f'tonband = "{versions["tonband"]}"\ntonalang = "{versions["tonalang"]}"\n\n'
        f"{patch_toml}",
        encoding="utf-8",
    )
    (consumer_dir / "src" / "main.rs").write_text(CONSUMER_MAIN_RS, encoding="utf-8")

    env = build_cargo_env(target_dir=target_dir)
    print("\n[3/4] Compiling & executing isolated standalone consumer crate...")
    consumer_manifest = str(consumer_dir / "Cargo.toml")
    run_cmd(
        ["cargo", "run", "--manifest-path", consumer_manifest, "-j", CARGO_JOBS],
        cwd=consumer_dir,
        env=env,
    )

    print(
        "\n[4/4] Checking unpacked `.crate` directories across feature & binary matrices..."
    )
    consumer_lock = consumer_dir / "Cargo.lock"
    for label, crate_name, extra_args in UNPACKED_CHECK_MATRIX:
        crate_root = unpacked_dir / f"{crate_name}-{versions[crate_name]}"
        if consumer_lock.is_file() and not (crate_root / "Cargo.lock").exists():
            shutil.copy2(consumer_lock, crate_root / "Cargo.lock")
        cmd = [
            "cargo",
            "check",
            "--manifest-path",
            str(crate_root / "Cargo.toml"),
            "-j",
            CARGO_JOBS,
            *extra_args,
        ]
        run_cmd(cmd, cwd=crate_root, env=env)
        print(f"  [ok] unpacked {label}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--fast", action="store_true", help="Skip isolated consumer & unpacked builds."
    )
    args = parser.parse_args()

    os.chdir(REPO_ROOT)
    root = tomllib.loads((REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    ws = root.get("workspace", {}) if isinstance(root.get("workspace"), dict) else {}
    ws_pkg = ws.get("package", {}) if isinstance(ws.get("package"), dict) else {}
    ws_deps = (
        ws.get("dependencies", {}) if isinstance(ws.get("dependencies"), dict) else {}
    )

    print(
        f"[1/4] Auditing manifests & production includes across {len(PUBLISHABLE_CRATES)} crates..."
    )
    require(
        f"{len(PUBLISHABLE_CRATES)} publishable crates" in (__doc__ or ""),
        "verify_release_packages.py docstring crate count drifted from PUBLISHABLE_CRATES",
    )
    sibling_versions = verify_workspace_publishable_partition()
    versions: dict[str, str] = {}
    declared_msrv: dict[str, str] = {}
    seen_earlier: set[str] = set()
    for s in PUBLISHABLE_CRATES:
        ver, msrv = verify_crate_manifest_and_sources(
            s,
            ws_pkg,
            ws_deps,
            sibling_versions,
            frozenset(seen_earlier),
        )
        versions[s.name] = ver
        declared_msrv[s.name] = msrv
        seen_earlier.add(s.name)
    cargo_env = build_cargo_env()
    verify_transitive_msrv_floors(declared_msrv, cargo_env)
    print(
        f"  [ok] {len(PUBLISHABLE_CRATES)}/{len(PUBLISHABLE_CRATES)} crates passed manifest, MSRV floor, & include checks."
    )

    print(
        f"\n[2/4] Packaging & auditing {len(PUBLISHABLE_CRATES)} `.crate` archives (< 8 MiB, 0 path leaks)..."
    )
    packaged = package_all_crates(versions, cargo_env)
    total_mib = sum(p.size_bytes for p in packaged) / MIB_DIVISOR
    largest = max(packaged, key=lambda p: p.size_bytes)
    print(
        f"  [ok] {len(packaged)}/{len(PUBLISHABLE_CRATES)} `.crate` archives verified "
        f"(total {total_mib:.2f} MiB; largest {largest.spec.name} {largest.size_bytes / MIB_DIVISOR:.2f} MiB)."
    )
    if args.fast:
        print(
            f"\nPASS (--fast): all {len(PUBLISHABLE_CRATES)} publishable `.crate` packages verified."
        )
        return 0

    with tempfile.TemporaryDirectory(prefix=SCRATCH_PREFIX) as tmp_str:
        run_isolated_full_verification(packaged, Path(tmp_str))

    print(
        f"\nPASS (full): all {len(PUBLISHABLE_CRATES)} publishable `.crate` packages verified end-to-end."
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except VerificationError as err:
        print(f"\nFAIL: {err}", file=sys.stderr)
        raise SystemExit(1) from err
