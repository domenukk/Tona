"""Digital-artifact detectors for analyze_audio.py.

Loudness and clipping meters miss the faults that make a render sound "digital":
inter-sample overs that clip in the DAC, aliasing or unfiltered noise that keeps
the top octave flat right up to Nyquist, isolated one-sample steps (clicks),
block-rate parameter stepping (zipper noise) and narrowband high-frequency spurs.

All detectors work on the mono fold-down (plus per-channel true peak) and run on
numpy via audio_signal (with optional scipy acceleration when installed).
analyze_audio.py skips them, with an explicit advisory, only when numpy is
missing so zero-dependency hygiene environments still run.
"""

from __future__ import annotations

from dataclasses import dataclass

import numpy as np

from audio_signal import (
    FilterBandType,
    butter_sos,
    find_peaks_1d,
    medfilt_1d,
    moving_average_same,
    resample_poly_up,
    sosfilt,
    welch_psd,
)

# True peak is measured on a 4x oversampled signal (ITU-R BS.1770-4 style).
TRUE_PEAK_OVERSAMPLE = 4
# Anything above 0 dBTP clips in a DAC; between the advisory line and 0 dBTP is a warning.
MAX_TRUE_PEAK_DBTP = 0.0
TRUE_PEAK_ADVISORY_DBTP = -1.0

# Top-octave excess: fit a log-log slope on the presence region and measure how far the
# alias band sits above the extrapolated line. Natural analog-style spectra keep falling;
# aliasing, white-noise hats and quantization spray flatten the top octave.
SLOPE_FIT_BAND_HZ = (3_000.0, 12_000.0)
ALIAS_BAND_HZ = (16_000.0, 21_000.0)
MAX_TOP_OCTAVE_EXCESS_DB = 0.0
# Mean alias-band PSD (dB) below which the band is treated as digitally silent.
DIGITALLY_SILENT_BAND_DB = -110.0
NO_TOP_OCTAVE_ENERGY_DB = -60.0
WELCH_SEGMENT = 8192

# Narrowband spurs above SPUR_MIN_HZ standing far above the local median floor.
SPUR_MIN_HZ = 12_000.0
SPUR_PROMINENCE_DB = 18.0
SPUR_MEDIAN_KERNEL = 61
SPUR_MIN_DISTANCE_BINS = 20
# More prominent peaks than this is a harmonic comb (a bright sustained note), not spurs.
MAX_ISOLATED_SPURS = 3

# Isolated clicks: a one-sample jump in the >6 kHz residual that dwarfs both the local
# 20 ms derivative RMS and its immediate neighbours (smooth synth attacks do not qualify).
CLICK_HPF_HZ = 6_000.0
CLICK_HPF_ORDER = 4
CLICK_WINDOW_SECONDS = 0.02
CLICK_LOCAL_RATIO = 9.0
CLICK_ABS_FLOOR = 0.02
CLICK_ISOLATION_RATIO = 3.0
CLICK_NEIGHBOUR_OFFSET = 2
MAX_ISOLATED_CLICKS_PER_MINUTE = 1.0

# Zipper: sharpness of the HF second-derivative autocorrelation at an audio block lag
# versus neighbouring lags. Musical periodicities give smooth peaks; block-rate stepping
# gives a needle exactly at the block size.
ZIPPER_HPF_HZ = 4_000.0
ZIPPER_HPF_ORDER = 2
ZIPPER_BLOCK_SIZES = (64, 128, 256, 512)
ZIPPER_NEIGHBOURHOOD_DIVISOR = 4
ZIPPER_NEEDLE_HALF_WIDTH = 2
MAX_ZIPPER_SHARPNESS = 0.05

MIN_ANALYSIS_SECONDS = 1.0
SECONDS_PER_MINUTE = 60.0
EPS = 1e-12


@dataclass(frozen=True)
class DigitalArtifactReadings:
    """Unrounded measurements behind the digital-artifact checks."""

    true_peak_dbtp: float
    top_octave_excess_db: float
    hf_spurs_hz: tuple[float, ...]
    isolated_clicks_per_minute: float
    isolated_click_times_s: tuple[float, ...]
    zipper_sharpness: float
    zipper_block: int


def _to_db(value: float) -> float:
    return 20.0 * float(np.log10(max(value, EPS)))


def measure_true_peak_dbtp(channels_data: list[np.ndarray]) -> float:
    peak = 0.0
    for channel in channels_data:
        upsampled = resample_poly_up(
            np.asarray(channel, dtype=np.float64), TRUE_PEAK_OVERSAMPLE
        )
        peak = max(peak, float(np.max(np.abs(upsampled))) if upsampled.size else 0.0)
    return _to_db(peak)


def top_octave_excess_db(freqs: np.ndarray, psd: np.ndarray) -> float:
    fit = (freqs >= SLOPE_FIT_BAND_HZ[0]) & (freqs < SLOPE_FIT_BAND_HZ[1])
    alias = (freqs >= ALIAS_BAND_HZ[0]) & (freqs < ALIAS_BAND_HZ[1])
    if fit.sum() < 2 or not alias.any():
        raise ValueError("sample rate too low for a top-octave excess measurement")
    measured = 10.0 * np.log10(np.maximum(psd[alias], EPS))
    if float(np.mean(measured)) < DIGITALLY_SILENT_BAND_DB:
        # Nothing up there at all (synthetic band-limited test tones): no artifact energy
        # to report, and a slope extrapolated into numerical silence is meaningless.
        return NO_TOP_OCTAVE_ENERGY_DB
    slope, intercept = np.polyfit(
        np.log10(freqs[fit]), 10.0 * np.log10(np.maximum(psd[fit], EPS)), 1
    )
    predicted = slope * np.log10(freqs[alias]) + intercept
    return float(np.mean(measured - predicted))


def find_hf_spurs_hz(freqs: np.ndarray, psd: np.ndarray) -> tuple[float, ...]:
    mask = freqs >= SPUR_MIN_HZ
    psd_db = 10.0 * np.log10(np.maximum(psd[mask], EPS))
    floor_db = medfilt_1d(psd_db, kernel_size=SPUR_MEDIAN_KERNEL)
    peaks = find_peaks_1d(
        psd_db - floor_db, height=SPUR_PROMINENCE_DB, distance=SPUR_MIN_DISTANCE_BINS
    )
    if len(peaks) > MAX_ISOLATED_SPURS:
        return ()
    return tuple(float(f) for f in freqs[mask][peaks])


def isolated_click_times_s(mono: np.ndarray, rate: int) -> tuple[float, ...]:
    sos = butter_sos(
        CLICK_HPF_ORDER, CLICK_HPF_HZ, btype=FilterBandType.HIGHPASS, fs=rate
    )
    derivative = np.abs(np.diff(sosfilt(sos, mono)))
    window = max(int(CLICK_WINDOW_SECONDS * rate), 8)
    local_power = moving_average_same(derivative**2, window)
    local_rms = np.sqrt(np.maximum(local_power, 0.0))
    neighbours = np.maximum(
        np.roll(derivative, CLICK_NEIGHBOUR_OFFSET),
        np.roll(derivative, -CLICK_NEIGHBOUR_OFFSET),
    )
    candidates = np.flatnonzero(
        (derivative > CLICK_LOCAL_RATIO * local_rms)
        & (derivative > CLICK_ABS_FLOOR)
        & (derivative > CLICK_ISOLATION_RATIO * neighbours)
    )
    times: list[float] = []
    last = -window
    for index in candidates:
        if index < window or index > derivative.size - window:
            continue
        if index - last > window:
            times.append(index / rate)
        last = index
    return tuple(times)


def zipper_sharpness(mono: np.ndarray, rate: int) -> tuple[float, int]:
    """
    Needle height of the HF second-derivative autocorrelation at an audio block lag.

    The needle is measured against the highest correlation anywhere in the surrounding
    quarter-block neighbourhood (excluding the needle itself) and at the half-block lag,
    so sustained tones, whose autocorrelation combs repeat at every multiple of their
    period, never read as block stepping; only an isolated peak exactly at the block
    size (and nothing comparable nearby or at half the block) does.
    """
    sos = butter_sos(
        ZIPPER_HPF_ORDER, ZIPPER_HPF_HZ, btype=FilterBandType.HIGHPASS, fs=rate
    )
    envelope = np.abs(np.diff(sosfilt(sos, mono), n=2))
    envelope -= np.mean(envelope)
    norm = float(np.dot(envelope, envelope)) + EPS

    def corr_at(lag: int) -> float:
        return float(np.dot(envelope, np.roll(envelope, lag))) / norm

    best_sharpness, best_block = 0.0, ZIPPER_BLOCK_SIZES[0]
    for block in ZIPPER_BLOCK_SIZES:
        radius = block // ZIPPER_NEIGHBOURHOOD_DIVISOR
        competitors = [
            corr_at(lag)
            for lag in range(block - radius, block + radius + 1)
            if abs(lag - block) > ZIPPER_NEEDLE_HALF_WIDTH
        ]
        competitors.append(corr_at(block // 2))
        sharpness = corr_at(block) - max(competitors)
        if sharpness > best_sharpness:
            best_sharpness, best_block = sharpness, block
    return best_sharpness, best_block


def measure_digital_artifacts(
    channels_data: list[np.ndarray], mono: np.ndarray, rate: int
) -> DigitalArtifactReadings:
    """Runs every detector; raises ValueError when the clip is too short to analyse."""
    mono = np.asarray(mono, dtype=np.float64)
    if mono.size < MIN_ANALYSIS_SECONDS * rate:
        raise ValueError(
            f"need at least {MIN_ANALYSIS_SECONDS:.0f} s of audio for artifact checks"
        )
    freqs, psd = welch_psd(
        mono, rate=float(rate), nperseg=min(WELCH_SEGMENT, mono.size)
    )
    clicks = isolated_click_times_s(mono, rate)
    sharpness, block = zipper_sharpness(mono, rate)
    minutes = mono.size / rate / SECONDS_PER_MINUTE
    return DigitalArtifactReadings(
        true_peak_dbtp=measure_true_peak_dbtp(channels_data),
        top_octave_excess_db=top_octave_excess_db(freqs, psd),
        hf_spurs_hz=find_hf_spurs_hz(freqs, psd),
        isolated_clicks_per_minute=len(clicks) / minutes,
        isolated_click_times_s=clicks,
        zipper_sharpness=sharpness,
        zipper_block=block,
    )
