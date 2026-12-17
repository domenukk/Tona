"""Tests for the digital-artifact detectors behind analyze_audio.py.

Each detector gets a clean control signal that must not trigger and a signal with
exactly the injected fault that must trigger: inter-sample overs, a flat top
octave (aliasing / unfiltered noise), isolated one-sample clicks, block-rate
zipper stepping and narrowband HF spurs. The last test runs the full
analyze_audio pipeline on a WAV to prove the readings and verdict are wired in.
"""

from __future__ import annotations

import wave
from pathlib import Path

import audio_signal
import numpy as np
import pytest

from analyze_audio import DefectKind, analyze
from audio_signal import FilterBandType, butter_sos, sosfilt
from digital_artifacts import (
    MAX_ISOLATED_CLICKS_PER_MINUTE,
    MAX_TOP_OCTAVE_EXCESS_DB,
    MAX_TRUE_PEAK_DBTP,
    MAX_ZIPPER_SHARPNESS,
    measure_digital_artifacts,
)

SAMPLE_RATE = 44100
DURATION_SECONDS = 6.0
PCM16_MAX = 32767
RNG_SEED = 20261021
# A band-limited sawtooth with an analog-style top-end rolloff.
SAW_HZ = 110.0
# Partials all the way to Nyquist, then an analog-style 24 dB/oct rolloff above 9 kHz.
SAW_PARTIALS = 200
SAW_AMPLITUDE = 0.25
ROLLOFF_HZ = 9_000.0
ROLLOFF_ORDER = 4
# Fault injections.
NOISE_TO_NYQUIST_AMPLITUDE = 0.02
CLICK_COUNT = 12
CLICK_STEP = 0.4
ZIPPER_BLOCK = 128
ZIPPER_GAIN_LOW = 0.55
ZIPPER_GAIN_HIGH = 1.0
SPUR_HZ = 15_873.0
SPUR_AMPLITUDE = 0.05
# A dark pad-like background for the spur test: few partials plus a faint noise floor.
DARK_SAW_PARTIALS = 40
NOISE_FLOOR_AMPLITUDE = 1e-4
# A full-scale tone at fs/4 sampled at 45 degrees has sample peaks at 0.707 but a true peak of 1.0.
INTERSAMPLE_TONE_FRACTION = 0.25
INTERSAMPLE_PHASE = np.pi / 4
INTERSAMPLE_AMPLITUDE = 1.3
HALF = 0.5
ZIPPER_GAIN_SETTLE_SAMPLES = 1
SECONDS_PER_MINUTE = 60.0


def _time() -> np.ndarray:
    return np.arange(int(DURATION_SECONDS * SAMPLE_RATE)) / SAMPLE_RATE


def _band_limited_saw(partials: int) -> np.ndarray:
    t = _time()
    saw = sum(np.sin(2 * np.pi * SAW_HZ * k * t) / k for k in range(1, partials + 1))
    sos = butter_sos(
        ROLLOFF_ORDER, ROLLOFF_HZ, btype=FilterBandType.LOWPASS, fs=SAMPLE_RATE
    )
    return SAW_AMPLITUDE * sosfilt(sos, saw)


def _clean_saw() -> np.ndarray:
    return _band_limited_saw(SAW_PARTIALS)


def _dark_pad() -> np.ndarray:
    rng = np.random.default_rng(RNG_SEED)
    return _band_limited_saw(
        DARK_SAW_PARTIALS
    ) + NOISE_FLOOR_AMPLITUDE * rng.standard_normal(len(_time()))


def _readings(mono: np.ndarray):
    return measure_digital_artifacts([mono, mono], mono, SAMPLE_RATE)


def test_clean_saw_triggers_nothing() -> None:
    r = _readings(_clean_saw())
    assert r.true_peak_dbtp <= MAX_TRUE_PEAK_DBTP
    assert r.top_octave_excess_db <= MAX_TOP_OCTAVE_EXCESS_DB
    assert r.isolated_clicks_per_minute <= MAX_ISOLATED_CLICKS_PER_MINUTE
    assert r.zipper_sharpness <= MAX_ZIPPER_SHARPNESS
    assert r.hf_spurs_hz == ()


def test_noise_to_nyquist_flattens_top_octave() -> None:
    rng = np.random.default_rng(RNG_SEED)
    mono = _clean_saw() + NOISE_TO_NYQUIST_AMPLITUDE * rng.standard_normal(len(_time()))
    assert _readings(mono).top_octave_excess_db > MAX_TOP_OCTAVE_EXCESS_DB


def test_isolated_one_sample_steps_are_clicks() -> None:
    mono = _clean_saw()
    positions = np.linspace(
        HALF * SAMPLE_RATE, len(mono) - HALF * SAMPLE_RATE, CLICK_COUNT
    ).astype(int)
    mono[positions] += CLICK_STEP
    r = _readings(mono)
    assert r.isolated_clicks_per_minute > MAX_ISOLATED_CLICKS_PER_MINUTE
    assert len(r.isolated_click_times_s) == CLICK_COUNT


def test_block_rate_gain_stepping_is_zipper() -> None:
    mono = _clean_saw()
    gains = np.where(
        (np.arange(len(mono)) // ZIPPER_BLOCK) % 2 == 0,
        ZIPPER_GAIN_LOW,
        ZIPPER_GAIN_HIGH,
    )
    r = _readings(mono * gains)
    assert r.zipper_sharpness > MAX_ZIPPER_SHARPNESS
    assert r.zipper_block in (ZIPPER_BLOCK, 2 * ZIPPER_BLOCK)


def test_narrowband_hf_spur_is_reported() -> None:
    mono = _dark_pad() + SPUR_AMPLITUDE * np.sin(2 * np.pi * SPUR_HZ * _time())
    assert _readings(_dark_pad()).hf_spurs_hz == ()
    spurs = _readings(mono).hf_spurs_hz
    assert spurs, "expected the injected 15.9 kHz spur to be reported"
    assert any(abs(f - SPUR_HZ) < SAMPLE_RATE / 8192 * 2 for f in spurs)


def test_intersample_peak_exceeds_sample_peak() -> None:
    n = np.arange(len(_time()))
    mono = INTERSAMPLE_AMPLITUDE * np.sin(
        2 * np.pi * INTERSAMPLE_TONE_FRACTION * n + INTERSAMPLE_PHASE
    )
    assert (
        np.max(np.abs(mono)) < 1.0
    ), "sample peaks must stay below full scale for this test"
    assert _readings(mono).true_peak_dbtp > MAX_TRUE_PEAK_DBTP


def _write_wav(path: Path, mono: np.ndarray) -> None:
    pcm = np.clip(mono * PCM16_MAX, -PCM16_MAX, PCM16_MAX).astype("<i2")
    stereo = np.column_stack([pcm, pcm]).reshape(-1)
    with wave.open(str(path), "wb") as handle:
        handle.setnchannels(2)
        handle.setsampwidth(2)
        handle.setframerate(SAMPLE_RATE)
        handle.writeframes(stereo.tobytes())


def test_analyze_audio_reports_artifact_defects(tmp_path: Path) -> None:
    clean_path = tmp_path / "clean.wav"
    clicky_path = tmp_path / "clicky.wav"
    clean = _clean_saw()
    clicky = clean.copy()
    positions = np.linspace(
        HALF * SAMPLE_RATE, len(clicky) - HALF * SAMPLE_RATE, CLICK_COUNT
    ).astype(int)
    clicky[positions] += CLICK_STEP
    _write_wav(clean_path, clean)
    _write_wav(clicky_path, clicky)

    clean_report = analyze(str(clean_path))
    assert clean_report.ok, clean_report.defects
    assert clean_report.true_peak_dbtp is not None
    assert clean_report.zipper_sharpness is not None

    clicky_report = analyze(str(clicky_path))
    assert not clicky_report.ok
    assert any(
        d.startswith(f"{DefectKind.ISOLATED_CLICKS}:") for d in clicky_report.defects
    )
    assert clicky_report.isolated_clicks_per_minute is not None
    assert clicky_report.isolated_clicks_per_minute > MAX_ISOLATED_CLICKS_PER_MINUTE


def test_pure_numpy_dsp_path_matches_when_scipy_disabled(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Exercises pure-NumPy butter_sos, sosfilt, resample_poly_up, medfilt_1d, and find_peaks_1d even when scipy is installed."""
    monkeypatch.setattr(audio_signal, "HAS_SCIPY", False)
    clean_r = _readings(_clean_saw())
    assert clean_r.true_peak_dbtp <= MAX_TRUE_PEAK_DBTP
    assert clean_r.top_octave_excess_db <= MAX_TOP_OCTAVE_EXCESS_DB
    assert clean_r.isolated_clicks_per_minute <= MAX_ISOLATED_CLICKS_PER_MINUTE
    assert clean_r.zipper_sharpness <= MAX_ZIPPER_SHARPNESS
    assert clean_r.hf_spurs_hz == ()

    spur_mono = _dark_pad() + SPUR_AMPLITUDE * np.sin(2 * np.pi * SPUR_HZ * _time())
    assert _readings(spur_mono).hf_spurs_hz, "pure-NumPy spur detector must find spur"
