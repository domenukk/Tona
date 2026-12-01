"""Tests for the analyze_audio.py verdict: hard defects versus advisories.

Only technical faults (clipping, DC, clicks, silence, ...) are defects that fail
the run. Device and tonal notes from `--device-check` are advisories: they are
listed in the report and the console output but never change the exit code.
"""

from __future__ import annotations

import json
import math
import subprocess
import sys
import wave
from pathlib import Path

import numpy as np
from analyze_audio import analyze

ANALYZE_SCRIPT = Path(__file__).resolve().parent / "analyze_audio.py"
SAMPLE_RATE = 44100
DURATION_SECONDS = 4.0
PCM16_MAX = 32767
PCM16_SAMPLE_BYTES = 2
STEREO_CHANNELS = 2
# A plain mono chord: clean for hygiene, but narrow and without air, so it
# always draws tonal advisories.
CHORD_HZ = (220.0, 1000.0, 3000.0)
CHORD_PARTIAL_AMPLITUDE = 0.15
CLIP_TONE_HZ = 1000.0
CLIP_DRIVE = 1.5

EXIT_OK = 0
EXIT_DEFECTS = 1
EXIT_IO_ERROR = 2
VERDICT_OK_LINE = "VERDICT: OK"
VERDICT_DEFECTS_LINE = "VERDICT: DEFECTS FOUND"
ADVISORIES_NONE_LINE = "ADVISORIES: none"
ADVISORY_PREFIXES = ("device: ", "tonal: ")
CLIPPING_DEFECT_PREFIX = "clipping:"
DEVICE_CHECK_FLAG = "--device-check"
OUT_FLAG = "--out"
NOT_A_WAV_TEXT = "plain text, not RIFF audio"


def _time() -> np.ndarray:
    return np.arange(int(SAMPLE_RATE * DURATION_SECONDS)) / SAMPLE_RATE


def _mono_chord() -> np.ndarray:
    time = _time()
    return sum(
        CHORD_PARTIAL_AMPLITUDE * np.sin(2.0 * math.pi * hz * time) for hz in CHORD_HZ
    )


def _clipped_tone() -> np.ndarray:
    tone = CLIP_DRIVE * np.sin(2.0 * math.pi * CLIP_TONE_HZ * _time())
    return np.clip(tone, -1.0, 1.0)


def _write_dual_mono_wav(path: Path, mono: np.ndarray) -> Path:
    frames = np.stack([mono, mono], axis=1)
    pcm = np.round(np.clip(frames, -1.0, 1.0) * PCM16_MAX).astype("<i2")
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(STEREO_CHANNELS)
        wav.setsampwidth(PCM16_SAMPLE_BYTES)
        wav.setframerate(SAMPLE_RATE)
        wav.writeframes(pcm.tobytes())
    return path


def _run_cli(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(ANALYZE_SCRIPT), *args],
        capture_output=True,
        text=True,
        check=False,
    )


def _run_device_check(wav: Path, report_path: Path) -> tuple[int, str, dict]:
    result = _run_cli(str(wav), DEVICE_CHECK_FLAG, OUT_FLAG, str(report_path))
    return result.returncode, result.stdout, json.loads(report_path.read_text())


def test_advisories_alone_keep_the_report_ok(tmp_path: Path) -> None:
    wav = _write_dual_mono_wav(tmp_path / "chord.wav", _mono_chord())
    report = analyze(str(wav), check_devices=True)
    assert report.defects == []
    assert report.ok
    assert report.advisories, "a narrow chord without air must draw advisories"
    assert all(note.startswith(ADVISORY_PREFIXES) for note in report.advisories)


def test_cli_exits_zero_and_lists_advisories(tmp_path: Path) -> None:
    wav = _write_dual_mono_wav(tmp_path / "chord.wav", _mono_chord())
    exit_code, stdout, payload = _run_device_check(wav, tmp_path / "report.json")
    assert exit_code == EXIT_OK, stdout
    assert payload["defects"] == []
    advisories = payload["advisories"]
    assert advisories
    lines = stdout.splitlines()
    verdict_index = lines.index(VERDICT_OK_LINE)
    assert lines[verdict_index + 1] == f"ADVISORIES ({len(advisories)}):"
    listed = lines[verdict_index + 2 : verdict_index + 2 + len(advisories)]
    assert [line.strip().removeprefix("- ") for line in listed] == advisories


def test_clipped_file_exits_one(tmp_path: Path) -> None:
    wav = _write_dual_mono_wav(tmp_path / "clipped.wav", _clipped_tone())
    exit_code, stdout, payload = _run_device_check(wav, tmp_path / "report.json")
    assert exit_code == EXIT_DEFECTS, stdout
    assert VERDICT_DEFECTS_LINE in stdout.splitlines()
    assert any(d.startswith(CLIPPING_DEFECT_PREFIX) for d in payload["defects"])


def test_hygiene_only_run_has_no_advisories(tmp_path: Path) -> None:
    wav = _write_dual_mono_wav(tmp_path / "chord.wav", _mono_chord())
    result = _run_cli(str(wav), OUT_FLAG, str(tmp_path / "report.json"))
    assert result.returncode == EXIT_OK, result.stdout
    lines = result.stdout.splitlines()
    assert lines[lines.index(VERDICT_OK_LINE) + 1] == ADVISORIES_NONE_LINE
    assert json.loads((tmp_path / "report.json").read_text())["advisories"] == []


def test_unreadable_file_exits_two(tmp_path: Path) -> None:
    result = _run_cli(str(tmp_path / "missing.wav"), DEVICE_CHECK_FLAG)
    assert result.returncode == EXIT_IO_ERROR


def test_file_that_is_not_a_wav_exits_two(tmp_path: Path) -> None:
    not_wav = tmp_path / "notes.wav"
    not_wav.write_text(NOT_A_WAV_TEXT, encoding="utf-8")
    result = _run_cli(str(not_wav), DEVICE_CHECK_FLAG)
    assert result.returncode == EXIT_IO_ERROR, result.stderr
