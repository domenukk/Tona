"""Tests for scripts/tonal_balance.py using synthetic signals with known spectra."""

from __future__ import annotations

import numpy as np
import pytest
from scipy import signal
from tonal_balance import (
    TONAL_THRESHOLDS,
    TonalTarget,
    loudest_window,
    measure_tonal_balance,
)

SAMPLE_RATE = 44100
DURATION_SECONDS = 12.0
SEED = 1234
PINK_TOLERANCE_DB = 1.0
DARK_LOWPASS_HZ = 1500.0
MUD_BAND_HZ = (200.0, 600.0)
MUD_BOOST_GAIN = 4.0
WIDE_DECORRELATION = 0.6
QUIET_GAIN = 0.05
LOUD_GAIN = 0.5
TIGHT_MIN_SLOPE_DB_PER_OCT = -3.8
TIGHT_MIN_AIR_REL_DB = -20.0
MUFFLED_LPF_HZ = 1400.0
AIRLESS_LPF_HZ = 8200.0
AIRLESS_LPF_ORDER = 4


def _pink(frames: int, rng: np.random.Generator) -> np.ndarray:
    white = rng.standard_normal(frames)
    spectrum = np.fft.rfft(white)
    freqs = np.fft.rfftfreq(frames, 1.0 / SAMPLE_RATE)
    spectrum[1:] /= np.sqrt(freqs[1:])
    spectrum[0] = 0.0
    pink = np.fft.irfft(spectrum, frames)
    return pink / np.max(np.abs(pink)) * LOUD_GAIN


def _stereo(left: np.ndarray, right: np.ndarray | None = None) -> np.ndarray:
    return np.stack([left, left if right is None else right], axis=1)


@pytest.fixture(name="rng")
def fixture_rng() -> np.random.Generator:
    return np.random.default_rng(SEED)


@pytest.fixture(name="frames")
def fixture_frames() -> int:
    return int(SAMPLE_RATE * DURATION_SECONDS)


def _rms(samples: np.ndarray) -> float:
    return float(np.sqrt(np.mean(samples**2)))


def _wide_pink(frames: int, rng: np.random.Generator) -> np.ndarray:
    """Partly decorrelated stereo pink noise with equal left/right level."""
    common = _pink(frames, rng)
    other = _pink(frames, rng)
    right = (1.0 - WIDE_DECORRELATION) * common + WIDE_DECORRELATION * other
    return _stereo(common, right * (_rms(common) / _rms(right)))


def test_pink_noise_is_flat_and_passes(frames: int, rng: np.random.Generator) -> None:
    report = measure_tonal_balance(_wide_pink(frames, rng), SAMPLE_RATE)
    assert abs(report.hf_slope_db_per_oct) < PINK_TOLERANCE_DB
    assert abs(report.low_mid_excess_db) < PINK_TOLERANCE_DB
    assert report.ok, report.issues


def test_lowpassed_mix_is_flagged_dull_and_airless(
    frames: int, rng: np.random.Generator
) -> None:
    sos = signal.butter(
        4, DARK_LOWPASS_HZ, btype="lowpass", fs=SAMPLE_RATE, output="sos"
    )
    wide = _wide_pink(frames, rng)
    dark = np.stack([signal.sosfilt(sos, wide[:, ch]) for ch in range(2)], axis=1)
    report = measure_tonal_balance(dark, SAMPLE_RATE)
    kinds = {issue.split(":")[0] for issue in report.issues}
    assert {"dull", "no_air"} <= kinds
    assert (
        report.hf_slope_db_per_oct
        < TONAL_THRESHOLDS[TonalTarget.AUTO].min_hf_slope_db_per_oct
    )


def test_low_mid_bump_is_flagged_muddy(frames: int, rng: np.random.Generator) -> None:
    wide = _wide_pink(frames, rng)
    sos = signal.butter(2, MUD_BAND_HZ, btype="bandpass", fs=SAMPLE_RATE, output="sos")
    boosted = wide + MUD_BOOST_GAIN * np.stack(
        [signal.sosfilt(sos, wide[:, ch]) for ch in range(2)], axis=1
    )
    report = measure_tonal_balance(boosted, SAMPLE_RATE)
    assert any(issue.startswith("muddy") for issue in report.issues), report.issues


def test_white_noise_is_flagged_harsh(frames: int, rng: np.random.Generator) -> None:
    white = rng.standard_normal((frames, 2)) * QUIET_GAIN
    report = measure_tonal_balance(white, SAMPLE_RATE)
    assert any(issue.startswith("harsh") for issue in report.issues), report.issues


def test_mono_mix_is_flagged_narrow_for_streaming_but_not_club_limits(
    frames: int, rng: np.random.Generator
) -> None:
    mono = _stereo(_pink(frames, rng))
    streaming = measure_tonal_balance(mono, SAMPLE_RATE, TonalTarget.STREAMING)
    assert any(issue.startswith("narrow") for issue in streaming.issues)
    assert streaming.stereo_width == pytest.approx(0.0)


def test_loudest_window_finds_the_loud_section(
    frames: int, rng: np.random.Generator
) -> None:
    quiet = _pink(frames, rng) * QUIET_GAIN
    loud_start = frames // 2
    quiet[loud_start:] /= QUIET_GAIN
    window_seconds = 2.0
    start, end = loudest_window(quiet, SAMPLE_RATE, window_seconds)
    assert start >= loud_start
    assert end - start == int(SAMPLE_RATE * window_seconds)


def test_rejects_sample_rates_that_cannot_reach_air_band(
    rng: np.random.Generator,
) -> None:
    low_rate = 16000
    frames = low_rate * 4
    with pytest.raises(ValueError, match="too low"):
        measure_tonal_balance(_stereo(rng.standard_normal(frames)), low_rate)


def test_ml102_tightened_slope_and_air_thresholds_catch_blanket_lpf(
    frames: int, rng: np.random.Generator
) -> None:
    for target in (TonalTarget.AUTO, TonalTarget.STREAMING, TonalTarget.CLUB):
        limits = TONAL_THRESHOLDS[target]
        assert limits.min_hf_slope_db_per_oct == pytest.approx(
            TIGHT_MIN_SLOPE_DB_PER_OCT
        )
        assert limits.min_air_rel_db == pytest.approx(TIGHT_MIN_AIR_REL_DB)

    # First-order lowpass around 2.4 kHz (~ -4.3 dB/oct 1-8 kHz slope) and 9.8 kHz
    # 4th-order brickwall (~ -24 dB @ 16 kHz) previously slipped under -5.0/-5.5 & -28/-30.
    sos = signal.butter(
        1, MUFFLED_LPF_HZ, btype="lowpass", fs=SAMPLE_RATE, output="sos"
    )
    wide = _wide_pink(frames, rng)
    muffled = np.stack([signal.sosfilt(sos, wide[:, ch]) for ch in range(2)], axis=1)
    for target in (TonalTarget.AUTO, TonalTarget.STREAMING, TonalTarget.CLUB):
        report = measure_tonal_balance(muffled, SAMPLE_RATE, target)
        kinds = {issue.split(":")[0] for issue in report.issues}
        assert "dull" in kinds, (target, report)
    sos_air = signal.butter(
        AIRLESS_LPF_ORDER, AIRLESS_LPF_HZ, btype="lowpass", fs=SAMPLE_RATE, output="sos"
    )
    airless = np.stack(
        [signal.sosfilt(sos_air, wide[:, ch]) for ch in range(2)], axis=1
    )
    for target in (TonalTarget.AUTO, TonalTarget.STREAMING, TonalTarget.CLUB):
        air_report = measure_tonal_balance(airless, SAMPLE_RATE, target)
        air_kinds = {issue.split(":")[0] for issue in air_report.issues}
        assert "no_air" in air_kinds, (target, air_report)
