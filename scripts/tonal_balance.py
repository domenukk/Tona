"""Octave-band tonal balance measurement and mix-level gates.

Hygiene checks (clipping, DC, clicks) cannot tell a dull, muddy or narrow mix
from a balanced one. This module measures the octave-band spectrum of the
loudest section of a render relative to 1 kHz and flags mixes whose tilt,
low-mid build-up, air or stereo width fall outside target-specific limits.

Reference point: pink noise measures 0 dB at every octave band and a
0 dB/oct high-frequency slope with this method.
"""

from __future__ import annotations

from dataclasses import dataclass, field

import numpy as np
from audio_signal import DeliveryTarget, loudest_window_bounds

OCTAVE_CENTERS_HZ: tuple[int, ...] = (63, 125, 250, 500, 1000, 2000, 4000, 8000, 16000)
REFERENCE_CENTER_HZ = 1000
HF_SLOPE_CENTERS_HZ: tuple[int, ...] = (1000, 2000, 4000, 8000)
LOW_MID_CENTERS_HZ: tuple[int, ...] = (250, 500)
PRESENCE_CENTERS_HZ: tuple[int, ...] = (1000, 2000)
AIR_CENTER_HZ = 16000
ANALYSIS_WINDOW_SECONDS = 30.0
WELCH_SEGMENT_SAMPLES = 8192
MIN_WELCH_SAMPLES = 16
POWER_FLOOR = 1e-20
LR_SILENCE_FLOOR = 1e-9
OCTAVE_HALF_WIDTH = np.sqrt(2.0)

# Backwards-compatible alias for the shared 9-variant DeliveryTarget enum.
TonalTarget = DeliveryTarget


@dataclass(frozen=True)
class TonalThresholds:
    min_hf_slope_db_per_oct: float
    max_hf_slope_db_per_oct: float
    max_low_mid_excess_db: float
    min_air_rel_db: float
    min_stereo_width: float
    max_lr_imbalance_db: float = 1.5


TONAL_THRESHOLDS: dict[TonalTarget, TonalThresholds] = {
    TonalTarget.AUTO: TonalThresholds(-3.8, 1.5, 6.0, -20.0, 0.25, 1.5),
    TonalTarget.STREAMING: TonalThresholds(-3.8, 1.5, 6.0, -20.0, 0.25, 1.5),
    TonalTarget.CLUB: TonalThresholds(-3.8, 1.5, 6.5, -20.0, 0.15, 1.5),
    TonalTarget.MOBILE: TonalThresholds(-4.5, 1.0, 5.0, -30.0, 0.15, 1.5),
    TonalTarget.AMBIENT: TonalThresholds(-7.0, 1.5, 8.0, -34.0, 0.30, 2.0),
    TonalTarget.DEEP_HOUSE: TonalThresholds(-5.5, 1.5, 7.5, -24.0, 0.15, 1.5),
    TonalTarget.DUB_TECHNO: TonalThresholds(-6.0, 1.5, 8.0, -28.0, 0.20, 1.5),
    TonalTarget.LOFI: TonalThresholds(-6.5, 1.0, 8.0, -32.0, 0.15, 1.5),
    TonalTarget.BOOM_BAP: TonalThresholds(-5.5, 1.5, 7.0, -28.0, 0.15, 1.5),
}


@dataclass
class TonalBalanceReport:
    target: str
    band_levels_rel_db: dict[int, float]
    hf_slope_db_per_oct: float
    low_mid_excess_db: float
    air_rel_db: float
    stereo_width: float
    lr_balance_db: float = 0.0
    issues: list[str] = field(default_factory=list)

    @property
    def ok(self) -> bool:
        return not self.issues


def loudest_window(
    mono: np.ndarray, rate: int, window_seconds: float
) -> tuple[int, int]:
    """Returns [start, end) sample indices of the most energetic window."""
    if rate <= 0 or window_seconds <= 0.0 or len(mono) == 0:
        return 0, len(mono)
    return loudest_window_bounds(mono, rate, window_seconds)


def octave_band_levels_db(mono: np.ndarray, rate: int) -> dict[int, float]:
    """Absolute octave-band power (dB) per center frequency below Nyquist."""
    if rate <= 0 or len(mono) < MIN_WELCH_SAMPLES:
        return {}
    from audio_signal import welch_psd

    segment = min(WELCH_SEGMENT_SAMPLES, len(mono))
    freqs, psd = welch_psd(mono, float(rate), segment)
    nyquist = rate / 2.0
    levels: dict[int, float] = {}
    for center in OCTAVE_CENTERS_HZ:
        low = center / OCTAVE_HALF_WIDTH
        high = min(center * OCTAVE_HALF_WIDTH, nyquist)
        if low >= nyquist:
            continue
        mask = (freqs >= low) & (freqs < high)
        if np.count_nonzero(mask) < 2:
            continue
        power = float(np.trapezoid(psd[mask], freqs[mask]))
        levels[center] = 10.0 * np.log10(power + POWER_FLOOR)
    return levels


def _mean_level(levels: dict[int, float], centers: tuple[int, ...]) -> float:
    return float(np.mean([levels[c] for c in centers]))


def _stereo_width(frames: np.ndarray) -> float:
    if frames.shape[1] < 2:
        return 0.0
    mid = (frames[:, 0] + frames[:, 1]) * 0.5
    side = (frames[:, 0] - frames[:, 1]) * 0.5
    mid_rms = float(np.sqrt(np.mean(mid**2)))
    if mid_rms <= 0.0:
        return 0.0
    return float(np.sqrt(np.mean(side**2))) / mid_rms


def _lr_balance_db(frames: np.ndarray) -> float:
    """Returns R_rms - L_rms in dB (0.0 for balanced stereo or mono)."""
    if frames.shape[1] < 2:
        return 0.0
    l_rms = float(np.sqrt(np.mean(frames[:, 0].astype(np.float64) ** 2)))
    r_rms = float(np.sqrt(np.mean(frames[:, 1].astype(np.float64) ** 2)))
    if l_rms <= LR_SILENCE_FLOOR or r_rms <= LR_SILENCE_FLOOR:
        return 0.0
    return 20.0 * float(np.log10(r_rms / l_rms))


def measure_tonal_balance(
    frames: np.ndarray, rate: int, target: TonalTarget = TonalTarget.AUTO
) -> TonalBalanceReport:
    """Measures tonal balance on the loudest section of a (frames, channels) array."""
    if frames.ndim != 2 or frames.shape[0] == 0 or frames.shape[1] == 0:
        raise ValueError("expected a non-empty (frames, channels) array")
    if rate <= 0:
        raise ValueError(f"sample rate {rate} Hz too low (must be positive)")
    mono = frames.mean(axis=1)
    start, end = loudest_window(mono, rate, ANALYSIS_WINDOW_SECONDS)
    section = frames[start:end]
    levels = octave_band_levels_db(section.mean(axis=1), rate)
    required = set(HF_SLOPE_CENTERS_HZ) | set(LOW_MID_CENTERS_HZ) | {AIR_CENTER_HZ}
    missing = sorted(required - levels.keys())
    if missing:
        nyquist = rate / 2.0
        if any(center / OCTAVE_HALF_WIDTH >= nyquist for center in missing):
            raise ValueError(
                f"sample rate {rate} Hz too low to measure bands {missing}"
            )
        raise ValueError(
            f"audio buffer ({section.shape[0]} frames at {rate} Hz) too short "
            f"to resolve bands {missing}"
        )

    reference = levels[REFERENCE_CENTER_HZ]
    relative = {c: round(v - reference, 1) for c, v in levels.items()}
    slope = float(
        np.polyfit(
            np.log2(HF_SLOPE_CENTERS_HZ),
            [levels[c] for c in HF_SLOPE_CENTERS_HZ],
            1,
        )[0]
    )
    low_mid_excess = _mean_level(levels, LOW_MID_CENTERS_HZ) - _mean_level(
        levels, PRESENCE_CENTERS_HZ
    )
    report = TonalBalanceReport(
        target=target.value,
        band_levels_rel_db=relative,
        hf_slope_db_per_oct=round(slope, 2),
        low_mid_excess_db=round(low_mid_excess, 2),
        air_rel_db=relative[AIR_CENTER_HZ],
        stereo_width=round(_stereo_width(section), 3),
        lr_balance_db=round(_lr_balance_db(section), 2),
    )
    _apply_thresholds(report, TONAL_THRESHOLDS[target])
    return report


def _apply_thresholds(report: TonalBalanceReport, limits: TonalThresholds) -> None:
    if report.hf_slope_db_per_oct < limits.min_hf_slope_db_per_oct:
        report.issues.append(
            f"dull: 1-8 kHz slope {report.hf_slope_db_per_oct:.1f} dB/oct "
            f"(min {limits.min_hf_slope_db_per_oct:.1f}); open filters / lift 3-10 kHz"
        )
    if report.hf_slope_db_per_oct > limits.max_hf_slope_db_per_oct:
        report.issues.append(
            f"harsh: 1-8 kHz slope {report.hf_slope_db_per_oct:.1f} dB/oct "
            f"(max {limits.max_hf_slope_db_per_oct:.1f}); tame 2-8 kHz"
        )
    if report.low_mid_excess_db > limits.max_low_mid_excess_db:
        report.issues.append(
            f"muddy: 250-500 Hz sits {report.low_mid_excess_db:.1f} dB over 1-2 kHz "
            f"(max {limits.max_low_mid_excess_db:.1f}); cut 200-500 Hz"
        )
    if report.air_rel_db < limits.min_air_rel_db:
        report.issues.append(
            f"no_air: 16 kHz band {report.air_rel_db:.1f} dB vs 1 kHz "
            f"(min {limits.min_air_rel_db:.1f}); raise lowpass cutoffs / add air shelf"
        )
    if report.stereo_width < limits.min_stereo_width:
        report.issues.append(
            f"narrow: side/mid {report.stereo_width:.2f} "
            f"(min {limits.min_stereo_width:.2f}); widen pads/FX above 300 Hz"
        )
    if abs(report.lr_balance_db) > limits.max_lr_imbalance_db:
        report.issues.append(
            f"lr_imbalance: R-L balance {report.lr_balance_db:+.2f} dB "
            f"(max +/-{limits.max_lr_imbalance_db:.1f} dB); center bass/lead and balance poly pads"
        )
