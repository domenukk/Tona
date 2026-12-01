"""Cross-language differential parity between Rust `tona-measure` and Python `analyze_audio.py`.

Verifies that Python's Single-SSOT delegation to `tona-measure --analyze-audio`
matches the pure-Python engine across clean, defective, silent, anti-phase,
harsh, and sub-only stereo WAV fixtures, checks binary discovery and legacy
fallback behavior, and verifies end-to-end `tona-measure --reference --json`
handoff directly into `listen_critic.py sxs --compare-json`.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import wave
from collections.abc import Sequence
from enum import StrEnum
from pathlib import Path
from typing import Final

import analyze_audio as aa
import listen_critic as lc
import listen_critic_schema as sc
import listen_critic_sxs as sxs_mod
import numpy as np
import pytest
from analyze_audio import (
    ANALYZE_BACKEND_ENV,
    AnalysisBackend,
    AudioReport,
    DefectKind,
    ExitCode,
    analyze,
    analyze_audio_via_rust,
    analyze_wav,
    find_tona_measure_binary,
)
from device_translation import (
    Device,
    DeviceVerdict,
    FundamentalStatus,
    TranslationTarget,
)

ANALYZE_SCRIPT: Final[Path] = Path(__file__).resolve().parent / "analyze_audio.py"
SAMPLE_RATE: Final[int] = 44100
DURATION_SECONDS: Final[float] = 6.0
PCM16_MAX: Final[float] = 32767.0
PCM16_WIDTH_BYTES: Final[int] = 2
STEREO_CHANNELS: Final[int] = 2

# Strict cross-language numerical parity tolerances.
PEAK_TOL_DB: Final[float] = 0.05
TRUE_PEAK_TOL_DB: Final[float] = 0.25
LUFS_TOL_LU: Final[float] = 0.6
CREST_TOL_DB: Final[float] = 0.6
PHASE_TOL: Final[float] = 0.02
DC_TOL: Final[float] = 1e-4
SIM_LEVEL_TOL_DB: Final[float] = 0.25

# Clean mix calibration assertions (~ -16 LUFS, ~ -2.5 dBTP).
CLEAN_LUFS_MIN: Final[float] = -18.0
CLEAN_LUFS_MAX: Final[float] = -14.0
CLEAN_TP_MIN: Final[float] = -4.0
CLEAN_TP_MAX: Final[float] = -1.2

# Synthetic reference-comparison SxS test constants (zero real model/song names).
SXS_BPM: Final[float] = 120.0
SXS_BEATS_PER_BAR: Final[float] = 4.0
SXS_REF_OFFSET_S: Final[float] = 1.0
SXS_DURATION_S: Final[float] = 16.0
SXS_BARS_PER_WINDOW: Final[int] = 2
SXS_MAX_WINDOWS: Final[int] = 3
SYNTHETIC_CRITIC_CLI: Final[str] = "/bin/synthetic-critic-cli"
SYNTHETIC_MODEL_ID: Final[str] = "models/synthetic-sxs-parity"
LEGACY_STDERR_MSG: Final[str] = "error: unknown option '--analyze-audio'"
EXEC_MODE: Final[int] = 0o755
NONEXEC_MODE: Final[int] = 0o600


class FixtureName(StrEnum):
    CLEAN_MIX = "clean_mix"
    HARD_CLIPPED = "hard_clipped"
    DC_OFFSET = "dc_offset"
    DIGITAL_SILENCE = "digital_silence"
    HARSH_3K5 = "harsh_3k5"
    ANTIPHASE_STEREO = "antiphase_stereo"
    SUB_ONLY_40HZ = "sub_only_40hz"


def _require_tona_measure() -> Path:
    binary = find_tona_measure_binary()
    assert binary is not None, (
        "Compiled 'tona-measure' binary not found in target/{release,debug} or PATH; "
        "build tonalang before running cross-language parity tests"
    )
    return binary


def _write_stereo_wav(
    path: Path, left: np.ndarray, right: np.ndarray, rate: int = SAMPLE_RATE
) -> Path:
    frames = np.column_stack([left, right])
    pcm = np.round(np.clip(frames, -1.0, 1.0) * PCM16_MAX).astype("<i2")
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(STEREO_CHANNELS)
        wav.setsampwidth(PCM16_WIDTH_BYTES)
        wav.setframerate(rate)
        wav.writeframes(pcm.tobytes())
    return path


def _time_axis(duration_s: float = DURATION_SECONDS) -> np.ndarray:
    return (
        np.arange(int(round(SAMPLE_RATE * duration_s)), dtype=np.float64) / SAMPLE_RATE
    )


def _synth_clean_mix() -> tuple[np.ndarray, np.ndarray]:
    """Deterministic broadband stereo mix calibrated around -16 LUFS and -2.5 dBTP."""
    t = _time_axis()
    tau = (t % 0.5).astype(np.float64)
    kick_attack = 1.0 - np.exp(-tau / 0.003)
    kick_decay = np.exp(-tau / 0.085)
    kick_phase = (
        2.0 * np.pi * (52.0 * tau + 88.0 * 0.015 * (1.0 - np.exp(-tau / 0.015)))
    )
    kick = 0.28 * kick_attack * kick_decay * np.sin(kick_phase)
    sub = 0.12 * np.sin(2.0 * np.pi * 55.0 * t)
    bass_harm = (
        0.11 * np.sin(2.0 * np.pi * 110.0 * t)
        + 0.08 * np.sin(2.0 * np.pi * 165.0 * t)
        + 0.07 * np.sin(2.0 * np.pi * 220.0 * t)
    )
    pad_l = (
        0.09 * np.sin(2.0 * np.pi * 330.0 * t)
        + 0.075 * np.sin(2.0 * np.pi * 440.0 * t + 0.3)
        + 0.055 * np.sin(2.0 * np.pi * 880.0 * t)
        + 0.036 * np.sin(2.0 * np.pi * 1760.0 * t)
        + 0.022 * np.sin(2.0 * np.pi * 3520.0 * t)
        + 0.012 * np.sin(2.0 * np.pi * 7040.0 * t)
    )
    pad_r = (
        0.09 * np.sin(2.0 * np.pi * 331.2 * t + 1.1)
        + 0.075 * np.sin(2.0 * np.pi * 441.5 * t + 2.0)
        + 0.055 * np.sin(2.0 * np.pi * 882.0 * t + 0.8)
        + 0.036 * np.sin(2.0 * np.pi * 1763.0 * t + 1.4)
        + 0.022 * np.sin(2.0 * np.pi * 3524.0 * t + 0.5)
        + 0.012 * np.sin(2.0 * np.pi * 7046.0 * t + 1.9)
    )
    return kick + sub + bass_harm + pad_l, kick + sub + bass_harm + pad_r


def _build_fixture(name: FixtureName, tmp_path: Path) -> Path:
    t = _time_axis()
    if name is FixtureName.CLEAN_MIX:
        left, right = _synth_clean_mix()
    elif name is FixtureName.HARD_CLIPPED:
        clipped = np.clip(1.6 * np.sin(2.0 * np.pi * 440.0 * t), -1.0, 1.0)
        left, right = clipped, clipped
    elif name is FixtureName.DC_OFFSET:
        dc = 0.08 + 0.2 * np.sin(2.0 * np.pi * 440.0 * t)
        left, right = dc, dc
    elif name is FixtureName.DIGITAL_SILENCE:
        zeros = np.zeros_like(t)
        left, right = zeros, zeros
    elif name is FixtureName.HARSH_3K5:
        harsh = 0.05 * np.sin(2.0 * np.pi * 300.0 * t) + 0.25 * np.sin(
            2.0 * np.pi * 3500.0 * t
        )
        left, right = harsh, harsh
    elif name is FixtureName.ANTIPHASE_STEREO:
        tone = 0.3 * np.sin(2.0 * np.pi * 440.0 * t)
        left, right = tone, -tone
    else:
        sub40 = 0.3 * np.sin(2.0 * np.pi * 40.0 * t)
        left, right = sub40, sub40
    return _write_stereo_wav(tmp_path / f"{name.value}.wav", left, right)


def _defect_kinds(report: AudioReport) -> set[DefectKind]:
    return {DefectKind(entry.split(":", 1)[0]) for entry in report.defects}


def _run_analyze_cli(
    *args: str, env_overrides: dict[str, str] | None = None
) -> subprocess.CompletedProcess[str]:
    env = dict(os.environ)
    if env_overrides:
        env.update(env_overrides)
    return subprocess.run(
        [sys.executable, "-B", str(ANALYZE_SCRIPT), *args],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )


def _write_stub_executable(path: Path, body: str, mode: int = EXEC_MODE) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body, encoding="utf-8")
    os.chmod(path, mode)
    return path


def test_find_tona_measure_binary_prefers_newest_executable_and_skips_nonexec(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("PATH", "")
    assert find_tona_measure_binary(repo_root=tmp_path) is None

    rel = _write_stub_executable(
        tmp_path / "target" / "release" / "tona-measure", "#!/bin/sh\nexit 0\n"
    )
    dbg = _write_stub_executable(
        tmp_path / "target" / "debug" / "tona-measure", "#!/bin/sh\nexit 0\n"
    )
    os.utime(rel, (1_700_000_000, 1_700_000_000))
    os.utime(dbg, (1_700_000_500, 1_700_000_500))
    assert find_tona_measure_binary(repo_root=tmp_path) == dbg

    os.utime(rel, (1_700_001_000, 1_700_001_000))
    assert find_tona_measure_binary(repo_root=tmp_path) == rel

    os.chmod(rel, NONEXEC_MODE)
    assert find_tona_measure_binary(repo_root=tmp_path) == dbg

    os.chmod(dbg, NONEXEC_MODE)
    assert find_tona_measure_binary(repo_root=tmp_path) is None


def test_legacy_binary_fallback_and_strict_rust_errors(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    wav = _build_fixture(FixtureName.CLEAN_MIX, tmp_path)
    legacy = _write_stub_executable(
        tmp_path / "target" / "debug" / "tona-measure",
        f'#!/bin/sh\necho "{LEGACY_STDERR_MSG}" >&2\nexit 2\n',
    )
    monkeypatch.setattr(aa, "find_tona_measure_binary", lambda repo_root=None: legacy)

    # AUTO detects legacy binary lacking --analyze-audio and falls back to Python.
    auto_report = analyze(str(wav), backend=AnalysisBackend.AUTO)
    assert auto_report.ok
    assert auto_report.sample_rate == SAMPLE_RATE

    # Explicit RUST fails loudly instead of falling back (API + CLI exit 2).
    with pytest.raises(ValueError, match="unknown option"):
        analyze(str(wav), backend=AnalysisBackend.RUST)
    monkeypatch.setattr(
        sys,
        "argv",
        [str(ANALYZE_SCRIPT), str(wav), "--backend", AnalysisBackend.RUST.value],
    )
    assert aa.main() == ExitCode.IO_ERROR

    # Missing binary fails loudly under explicit RUST.
    monkeypatch.setattr(aa, "find_tona_measure_binary", lambda repo_root=None: None)
    with pytest.raises(FileNotFoundError, match="tona-measure"):
        analyze(str(wav), backend=AnalysisBackend.RUST)

    # Invalid backend env var fails loudly both programmatically and via CLI.
    monkeypatch.setenv(ANALYZE_BACKEND_ENV, "bogus_engine")
    with pytest.raises(ValueError):
        analyze(str(wav))
    bad_env = _run_analyze_cli(str(wav), env_overrides={ANALYZE_BACKEND_ENV: "bogus"})
    assert bad_env.returncode == ExitCode.IO_ERROR

    # Missing file exits 2 under both Rust and Python CLI backends.
    missing = tmp_path / "does_not_exist.wav"
    for backend in (AnalysisBackend.RUST, AnalysisBackend.PYTHON):
        res = _run_analyze_cli(str(missing), "--backend", backend.value)
        assert res.returncode == ExitCode.IO_ERROR, (backend, res.stderr)


@pytest.mark.parametrize("fixture_name", list(FixtureName))
def test_rust_python_differential_parity_across_seven_fixtures(
    tmp_path: Path, fixture_name: FixtureName
) -> None:
    binary = _require_tona_measure()
    assert binary.is_file()
    wav = _build_fixture(fixture_name, tmp_path)

    rust_rep = analyze_wav(
        str(wav),
        device_check=True,
        target=TranslationTarget.AUTO,
        backend=AnalysisBackend.RUST,
    )
    py_rep = analyze_wav(
        str(wav),
        device_check=True,
        target=TranslationTarget.AUTO,
        backend=AnalysisBackend.PYTHON,
    )

    assert rust_rep.ok == py_rep.ok
    assert rust_rep.sample_rate == py_rep.sample_rate == SAMPLE_RATE
    assert rust_rep.channels == py_rep.channels == STEREO_CHANNELS
    assert _defect_kinds(rust_rep) == _defect_kinds(py_rep)

    # CLI exit code parity (0 vs 1).
    rust_cli = _run_analyze_cli(
        str(wav), "--device-check", "--json", "--backend", AnalysisBackend.RUST.value
    )
    py_cli = _run_analyze_cli(
        str(wav), "--device-check", "--json", "--backend", AnalysisBackend.PYTHON.value
    )
    expected_rc = ExitCode.OK if rust_rep.ok else ExitCode.DEFECTS
    assert rust_cli.returncode == expected_rc, rust_cli.stderr
    assert py_cli.returncode == expected_rc, py_cli.stderr

    # Core numerical parity bounds.
    assert rust_rep.peak_dbfs == pytest.approx(py_rep.peak_dbfs, abs=PEAK_TOL_DB)
    assert rust_rep.true_peak_dbtp is not None and py_rep.true_peak_dbtp is not None
    assert rust_rep.true_peak_dbtp == pytest.approx(
        py_rep.true_peak_dbtp, abs=TRUE_PEAK_TOL_DB
    )
    assert rust_rep.approx_lufs == pytest.approx(py_rep.approx_lufs, abs=LUFS_TOL_LU)
    assert rust_rep.crest_factor_db == pytest.approx(
        py_rep.crest_factor_db, abs=CREST_TOL_DB
    )
    assert rust_rep.phase_correlation == pytest.approx(
        py_rep.phase_correlation, abs=PHASE_TOL
    )
    assert rust_rep.dc_offset == pytest.approx(py_rep.dc_offset, abs=DC_TOL)

    # Multi-device translation 4-device verdict & missing-fundamental parity.
    assert rust_rep.device_translation is not None
    assert py_rep.device_translation is not None
    assert (
        rust_rep.device_translation.missing_fundamental_status
        is py_rep.device_translation.missing_fundamental_status
    )
    rust_verdicts = [(d.device, d.verdict) for d in rust_rep.device_translation.devices]
    py_verdicts = [(d.device, d.verdict) for d in py_rep.device_translation.devices]
    assert rust_verdicts == py_verdicts

    # Fixture-specific behavioral invariants.
    if fixture_name is FixtureName.CLEAN_MIX:
        assert rust_rep.ok and _defect_kinds(rust_rep) == set()
        assert CLEAN_LUFS_MIN <= rust_rep.approx_lufs <= CLEAN_LUFS_MAX
        assert CLEAN_TP_MIN <= rust_rep.true_peak_dbtp <= CLEAN_TP_MAX
    elif fixture_name is FixtureName.HARD_CLIPPED:
        assert not rust_rep.ok
        assert {DefectKind.CLIPPING, DefectKind.TRUE_PEAK} <= _defect_kinds(rust_rep)
        assert rust_rep.clipped_sample_ratio > aa.MAX_CLIP_RATIO
        assert rust_rep.true_peak_dbtp > -1.0
    elif fixture_name is FixtureName.DC_OFFSET:
        assert not rust_rep.ok
        assert _defect_kinds(rust_rep) == {DefectKind.DC_OFFSET}
    elif fixture_name is FixtureName.DIGITAL_SILENCE:
        assert not rust_rep.ok
        assert {DefectKind.SILENT, DefectKind.MOSTLY_SILENT} <= _defect_kinds(rust_rep)
    elif fixture_name is FixtureName.HARSH_3K5:
        assert rust_rep.ok
        laptop = next(
            d for d in rust_rep.device_translation.devices if d.device is Device.LAPTOP
        )
        assert laptop.verdict is DeviceVerdict.TINNY_HARSH
    elif fixture_name is FixtureName.ANTIPHASE_STEREO:
        assert not rust_rep.ok
        assert DefectKind.PHASE in _defect_kinds(rust_rep)
        assert rust_rep.phase_correlation < aa.MIN_PHASE_CORRELATION
    elif fixture_name is FixtureName.SUB_ONLY_40HZ:
        assert rust_rep.ok
        assert (
            rust_rep.device_translation.missing_fundamental_status
            is FundamentalStatus.DEFICIENT
        )


def test_simulate_device_laptop_wav_parity_and_via_rust(tmp_path: Path) -> None:
    binary = _require_tona_measure()
    src_wav = _build_fixture(FixtureName.CLEAN_MIX, tmp_path)

    via_rust_out = tmp_path / "via_rust_laptop.wav"
    rep = analyze_audio_via_rust(
        str(src_wav),
        binary=binary,
        device_check=True,
        target=TranslationTarget.AUTO,
        simulate_device=Device.LAPTOP,
        sim_out_path=str(via_rust_out),
    )
    assert rep.ok and via_rust_out.is_file()

    cli_rust_out = tmp_path / "cli_rust_laptop.wav"
    cli_py_out = tmp_path / "cli_py_laptop.wav"
    res_rust = _run_analyze_cli(
        str(src_wav),
        "--simulate-device",
        Device.LAPTOP.value,
        "--sim-out",
        str(cli_rust_out),
        "--backend",
        AnalysisBackend.RUST.value,
    )
    res_py = _run_analyze_cli(
        str(src_wav),
        "--simulate-device",
        Device.LAPTOP.value,
        "--sim-out",
        str(cli_py_out),
        "--backend",
        AnalysisBackend.PYTHON.value,
    )
    assert res_rust.returncode == ExitCode.OK, res_rust.stderr
    assert res_py.returncode == ExitCode.OK, res_py.stderr
    assert cli_rust_out.is_file() and cli_py_out.is_file()

    rust_sim_rep = analyze_wav(str(cli_rust_out), backend=AnalysisBackend.PYTHON)
    py_sim_rep = analyze_wav(str(cli_py_out), backend=AnalysisBackend.PYTHON)
    assert rust_sim_rep.sample_rate == py_sim_rep.sample_rate == SAMPLE_RATE
    assert rust_sim_rep.channels == py_sim_rep.channels == STEREO_CHANNELS
    assert rust_sim_rep.rms_dbfs == pytest.approx(
        py_sim_rep.rms_dbfs, abs=SIM_LEVEL_TOL_DB
    )
    assert rust_sim_rep.peak_dbfs == pytest.approx(
        py_sim_rep.peak_dbfs, abs=SIM_LEVEL_TOL_DB
    )


def _synth_pulsed_pair(
    duration_s: float, *, dip_bars_5_6: bool
) -> tuple[np.ndarray, np.ndarray]:
    t = _time_axis(duration_s)
    eighth_s = 60.0 / (SXS_BPM * 2.0)
    env = np.where((np.floor(t / eighth_s).astype(np.int64) % 2) == 0, 1.0, 0.14)
    bar_idx = np.floor(t / (60.0 / SXS_BPM * SXS_BEATS_PER_BAR)).astype(np.int64) + 1
    hf_gain = np.where(dip_bars_5_6 & ((bar_idx == 5) | (bar_idx == 6)), 0.12, 1.0)
    left = env * (
        0.22 * np.sin(2.0 * np.pi * 63.0 * t)
        + 0.18 * np.sin(2.0 * np.pi * 250.0 * t)
        + 0.14 * np.sin(2.0 * np.pi * 1000.0 * t)
        + 0.10 * hf_gain * np.sin(2.0 * np.pi * 4000.0 * t)
    )
    right = env * (
        0.22 * np.sin(2.0 * np.pi * 63.0 * t)
        + 0.18 * np.sin(2.0 * np.pi * 251.0 * t + 0.4)
        + 0.14 * np.sin(2.0 * np.pi * 1002.0 * t + 0.8)
        + 0.10 * hf_gain * np.sin(2.0 * np.pi * 4004.0 * t + 0.3)
    )
    return left, right


def _deterministic_sxs_envelope(choice: sc.Choice) -> str:
    ans = {
        sc.AnswerKey.DIFFERENCE: "balanced bar-aligned stereo comparison",
        sc.AnswerKey.CHOICE: choice.value,
        sc.AnswerKey.REASON: "deterministic parity verification",
    }
    cand = {
        sc.Rest.FINISH_REASON: sc.FINISH_REASON_STOP,
        sc.Rest.CONTENT: {sc.Rest.PARTS: [{sc.Rest.TEXT: json.dumps(ans)}]},
    }
    return json.dumps(
        {sc.Rest.MODEL_VERSION: "synthetic-parity-probe", sc.Rest.CANDIDATES: [cand]}
    )


def test_e2e_rust_reference_json_feeds_listen_critic_sxs(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    binary = _require_tona_measure()
    clean_tmp = tmp_path / "isolated_tmp"
    clean_tmp.mkdir()
    monkeypatch.setenv("TMPDIR", str(clean_tmp))
    monkeypatch.setattr("tempfile.tempdir", None)

    ref_l, ref_r = _synth_pulsed_pair(SXS_DURATION_S, dip_bars_5_6=False)
    lead = np.full(int(SAMPLE_RATE * SXS_REF_OFFSET_S), 0.01, dtype=np.float64)
    ref_wav = _write_stereo_wav(
        tmp_path / "ref.wav",
        np.concatenate([lead, ref_l]),
        np.concatenate([lead, ref_r]),
    )
    cand_l, cand_r = _synth_pulsed_pair(SXS_DURATION_S, dip_bars_5_6=True)
    cand_wav = _write_stereo_wav(tmp_path / "cand.wav", cand_l, cand_r)

    cmp_json = tmp_path / "rust_reference_compare.json"
    ref_proc = subprocess.run(
        [
            str(binary),
            "--reference",
            str(ref_wav),
            str(cand_wav),
            "--bpm",
            str(SXS_BPM),
            "--beats-per-bar",
            str(SXS_BEATS_PER_BAR),
            "--reference-offset",
            str(SXS_REF_OFFSET_S),
            "--sxs-bars",
            str(SXS_BARS_PER_WINDOW),
            "--sxs-windows",
            str(SXS_MAX_WINDOWS),
            "--json",
            str(cmp_json),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert ref_proc.returncode == ExitCode.OK, ref_proc.stderr
    assert cmp_json.is_file()

    # Validate direct zero-glue schema compatibility via listen_critic_sxs.
    hints = sxs_mod.load_compare_json(cmp_json)
    assert hints.bpm == pytest.approx(SXS_BPM)
    assert hints.beats_per_bar == pytest.approx(SXS_BEATS_PER_BAR)
    assert hints.ref_offset_s == pytest.approx(SXS_REF_OFFSET_S)
    assert hints.cand_offset_s == pytest.approx(0.0)
    assert len(hints.suggested_windows) >= 2

    # Feed Rust's JSON directly into `listen_critic.py sxs --compare-json`.
    def deterministic_runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        if argv[0] == "ffmpeg":
            return subprocess.run(
                list(argv), capture_output=True, text=True, check=False
            )
        return subprocess.CompletedProcess(
            list(argv), 0, _deterministic_sxs_envelope(sc.Choice.NO_DIFFERENCE), ""
        )

    sxs_out = tmp_path / "sxs_report.json"
    sxs_argv = [
        sc.Command.SXS.value,
        "--generate-cli",
        SYNTHETIC_CRITIC_CLI,
        "--model",
        SYNTHETIC_MODEL_ID,
        "--compare-json",
        str(cmp_json),
        "--no-control",
        "--trials-per-order",
        "1",
        "--out",
        str(sxs_out),
        str(ref_wav),
        str(cand_wav),
    ]
    rc = lc.main(sxs_argv, runner=deterministic_runner, sleeper=lambda _: None)
    assert rc == sc.ExitCode.OK
    assert list(clean_tmp.iterdir()) == []

    report = json.loads(sxs_out.read_text(encoding="utf-8"))
    assert report["status"] == sc.Status.OK.value
    assert report["bpm"] == pytest.approx(SXS_BPM)
    assert report["beats_per_bar"] == pytest.approx(SXS_BEATS_PER_BAR)
    assert report["ref_offset_s"] == pytest.approx(SXS_REF_OFFSET_S)
    assert report["cand_offset_s"] == pytest.approx(0.0)
    assert len(report["windows"]) >= 2
    sources = {w["window"]["source"] for w in report["windows"]}
    assert sources <= {
        sc.SxsWindowSource.SUGGESTED.value,
        sc.SxsWindowSource.WORST_BAR.value,
    }
    assert sc.SxsWindowSource.SUGGESTED.value in sources
    labels = {w["window"]["label"] for w in report["windows"]}
    assert {"anchor_1", "lowest_scoring", "anchor_2"} <= labels
    assert report["ties"] == len(report["windows"])
    assert report["parity_rate"] == pytest.approx(1.0)
    assert report["mean_envelope_correlation"] > 0.95
