"""Signal helpers shared by analyze_audio.py and device_translation.py.

Level conversion, RMS, peak, mono fold-down, loudest-window search, the
ITU-R BS.1770 gated programme level and Goertzel probe power. Uses numpy when
numpy and scipy are installed and pure Python otherwise, so plain hygiene runs
need no extra packages.
"""

from __future__ import annotations

import importlib.util
import math
from enum import StrEnum
from typing import Any, Final


class DeliveryTarget(StrEnum):
    """Canonical delivery targets shared by tonal balance and device translation."""

    AUTO = "auto"
    CLUB = "club"
    STREAMING = "streaming"
    MOBILE = "mobile"
    AMBIENT = "ambient"
    DEEP_HOUSE = "deep_house"
    DUB_TECHNO = "dub_techno"
    LOFI = "lofi"
    BOOM_BAP = "boom_bap"


# Genre / delivery aliases accepted by `--target` and the Tona `mastering:` directive.
# Mirrors `DeliveryTarget::GENRE_SYNONYMS` in
# `crates/tonalang/src/analysis/device_translation.rs` (the Rust table is the single
# source of truth; `scripts/test_tonal_balance.py` asserts both tables stay identical).
DELIVERY_TARGET_SYNONYMS: Final[dict[str, DeliveryTarget]] = {
    # Club / dancefloor profiles: full-range systems, narrow mono-safe low end.
    "edm": DeliveryTarget.CLUB,
    "dance": DeliveryTarget.CLUB,
    "electronic": DeliveryTarget.CLUB,
    "techno": DeliveryTarget.CLUB,
    "hard_techno": DeliveryTarget.CLUB,
    "industrial": DeliveryTarget.CLUB,
    "acid": DeliveryTarget.CLUB,
    "trance": DeliveryTarget.CLUB,
    "eurodance": DeliveryTarget.CLUB,
    "electro": DeliveryTarget.CLUB,
    "dnb": DeliveryTarget.CLUB,
    "drum_and_bass": DeliveryTarget.CLUB,
    "breakbeat": DeliveryTarget.CLUB,
    "dubstep": DeliveryTarget.CLUB,
    "trap": DeliveryTarget.CLUB,
    "synthwave": DeliveryTarget.CLUB,
    "outrun": DeliveryTarget.CLUB,
    "nu_disco": DeliveryTarget.CLUB,
    "disco": DeliveryTarget.CLUB,
    # Deep house family.
    "house": DeliveryTarget.DEEP_HOUSE,
    "progressive_house": DeliveryTarget.DEEP_HOUSE,
    "microhouse": DeliveryTarget.DEEP_HOUSE,
    # Dub techno family.
    "dub": DeliveryTarget.DUB_TECHNO,
    # Lo-fi / tape family: dark top end and narrow stereo are stylistic.
    "lo_fi": DeliveryTarget.LOFI,
    "lo-fi": DeliveryTarget.LOFI,
    "chillhop": DeliveryTarget.LOFI,
    "vaporwave": DeliveryTarget.LOFI,
    "chiptune": DeliveryTarget.LOFI,
    "tape": DeliveryTarget.LOFI,
    # Boom bap / hip-hop family.
    "boombap": DeliveryTarget.BOOM_BAP,
    "hip_hop": DeliveryTarget.BOOM_BAP,
    "hiphop": DeliveryTarget.BOOM_BAP,
    # Ambient / cinematic family: wide, dark, dynamic.
    "cinematic": DeliveryTarget.AMBIENT,
    "wide": DeliveryTarget.AMBIENT,
    "soundtrack": DeliveryTarget.AMBIENT,
    "soundscape": DeliveryTarget.AMBIENT,
    "drone": DeliveryTarget.AMBIENT,
    "orchestral": DeliveryTarget.AMBIENT,
    "space": DeliveryTarget.AMBIENT,
    # Broad streaming profiles.
    "pop": DeliveryTarget.STREAMING,
    "synthpop": DeliveryTarget.STREAMING,
    "citypop": DeliveryTarget.STREAMING,
    "city_pop": DeliveryTarget.STREAMING,
    "jazz": DeliveryTarget.STREAMING,
    "nu_jazz": DeliveryTarget.STREAMING,
    "rock": DeliveryTarget.STREAMING,
    "folk": DeliveryTarget.STREAMING,
    "acoustic": DeliveryTarget.STREAMING,
    "classical": DeliveryTarget.STREAMING,
    "vocal": DeliveryTarget.STREAMING,
    "schlager": DeliveryTarget.STREAMING,
}

_TARGET_LABEL_PREFIXES: Final[str] = "#:"
_TARGET_ALIAS_EXAMPLES: Final[str] = (
    "synthwave, vaporwave, chiptune, hip_hop, cinematic, pop"
)


def parse_delivery_target(raw: str | DeliveryTarget) -> DeliveryTarget:
    """Parses a canonical target or genre alias (case-insensitive, `#`/`:` prefix allowed).

    Mirrors `DeliveryTarget::from_str` in Rust and raises `ValueError` with the same
    wording for unknown labels so `argparse` surfaces an identical message.
    """
    if isinstance(raw, DeliveryTarget):
        return raw
    clean = raw.strip().lstrip(_TARGET_LABEL_PREFIXES).lower()
    for target in DeliveryTarget:
        if clean == target.value:
            return target
    alias = DELIVERY_TARGET_SYNONYMS.get(clean)
    if alias is not None:
        return alias
    canonical = ", ".join(target.value for target in DeliveryTarget)
    raise ValueError(
        f"unknown delivery target '{raw}' (expected {canonical}, "
        f"or a genre alias such as {_TARGET_ALIAS_EXAMPLES})"
    )


# numpy/scipy only speed things up; every helper has a pure-Python path.
OPTIONAL_ACCELERATION_MODULES = ("numpy", "scipy")
HAS_NUMPY = importlib.util.find_spec("numpy") is not None
HAS_SCIPY = all(
    importlib.util.find_spec(module) is not None
    for module in OPTIONAL_ACCELERATION_MODULES
)
if HAS_NUMPY:
    import numpy as np
if HAS_SCIPY:
    from scipy import signal as _scipy_signal

# JSON-safe stand-in for -inf dBFS (no signal at all).
NO_SIGNAL_DBFS = -999.0
DB_DECIMALS = 2
RATIO_DECIMALS = 3

LOUDNESS_WINDOW_SECONDS = 0.4
# ITU-R BS.1770 gating: blocks under the absolute gate are silence; blocks more than the
# relative gate below the absolute-gated mean are quiet passages excluded from programme level.
LOUDNESS_ABSOLUTE_GATE_LUFS = -70.0
LOUDNESS_RELATIVE_GATE_LU = -10.0
LUFS_OFFSET_DB = -0.691
WINDOW_SEARCH_STEP_SECONDS = 0.5

# Centre frequencies probed with the Goertzel algorithm.
PROBE_BANDS_HZ = (
    40,
    63,
    100,
    160,
    250,
    400,
    630,
    1000,
    1600,
    2500,
    4000,
    6300,
    10000,
    16000,
)


def to_dbfs(magnitude: float) -> float:
    if magnitude <= 0.0:
        return -math.inf
    return 20.0 * math.log10(magnitude)


def report_dbfs(magnitude: float) -> float:
    """Rounded dBFS for reports, with `NO_SIGNAL_DBFS` instead of -inf."""
    if magnitude <= 0.0:
        return NO_SIGNAL_DBFS
    return round(to_dbfs(magnitude), DB_DECIMALS)


def power_to_lufs(mean_power: float) -> float:
    """Approximate loudness of a mean power (no K-weighting); -inf for silence."""
    if mean_power <= 0.0:
        return -math.inf
    return LUFS_OFFSET_DB + 10.0 * math.log10(mean_power)


def rms(samples: Any) -> float:
    if len(samples) == 0:
        return 0.0
    if HAS_SCIPY:
        arr = np.asarray(samples, dtype=np.float64)
        return float(np.sqrt(np.mean(arr * arr)))
    return math.sqrt(sum(s * s for s in samples) / len(samples))


def peak_magnitude(channels_data: list[Any]) -> float:
    """Largest absolute sample over all channels (0.0 when there are no samples)."""
    if HAS_SCIPY:
        return max(
            (
                float(np.max(np.abs(np.asarray(ch, dtype=np.float64))))
                for ch in channels_data
                if len(ch) > 0
            ),
            default=0.0,
        )
    return max((abs(s) for ch in channels_data for s in ch), default=0.0)


def compute_mono(channels_data: list[Any]) -> Any:
    channels = len(channels_data)
    frame_count = len(channels_data[0]) if channels_data else 0
    if channels == 0 or frame_count == 0:
        return np.array([], dtype=np.float64) if HAS_SCIPY else []
    if HAS_SCIPY:
        if channels == 1:
            return np.asarray(channels_data[0], dtype=np.float64)
        acc = np.array(channels_data[0], dtype=np.float64, copy=True)
        for ch in channels_data[1:]:
            acc += np.asarray(ch, dtype=np.float64)
        acc /= channels
        return acc
    return (
        [sum(ch[i] for ch in channels_data) / channels for i in range(frame_count)]
        if channels > 1
        else list(channels_data[0])
    )


def loudest_window_bounds(
    mono: Any, rate: int, window_seconds: float
) -> tuple[int, int]:
    """Returns [start, end) of the most energetic window using a running sum."""
    window = min(len(mono), max(1, int(rate * window_seconds)))
    if window >= len(mono):
        return 0, len(mono)
    step = max(1, int(rate * WINDOW_SEARCH_STEP_SECONDS))

    if HAS_SCIPY:
        arr = np.asarray(mono, dtype=np.float64)
        prefix = np.empty(arr.size + 1, dtype=np.float64)
        prefix[0] = 0.0
        np.cumsum(arr * arr, out=prefix[1:])
        starts = np.arange(0, arr.size - window + 1, step)
        energies = prefix[starts + window] - prefix[starts]
        best_start = int(starts[int(np.argmax(energies))])
        return best_start, best_start + window

    prefix_list = [0.0]
    running = 0.0
    for sample in mono:
        running += sample * sample
        prefix_list.append(running)
    best_start = max(
        range(0, len(mono) - window + 1, step),
        key=lambda start: prefix_list[start + window] - prefix_list[start],
    )
    return best_start, best_start + window


def block_powers(mono: Any, window: int) -> list[float]:
    """Mean power of consecutive `window`-sample blocks (the last one may be shorter)."""
    if HAS_SCIPY:
        arr = np.asarray(mono, dtype=np.float64)
        n_full = (arr.size // window) * window
        powers: list[float] = (
            [float(p) for p in np.mean(arr[:n_full].reshape(-1, window) ** 2, axis=1)]
            if n_full > 0
            else []
        )
        if arr.size > n_full:
            tail = arr[n_full:]
            powers.append(float(np.mean(tail * tail)))
        return powers
    powers = []
    for start in range(0, len(mono), window):
        block = mono[start : start + window]
        powers.append(sum(s * s for s in block) / len(block))
    return powers


def gated_programme_power(mono: Any, rate: int) -> float:
    """Mean power of the ITU-R BS.1770 gated blocks (absolute, then relative gate).

    The relative gate drops blocks more than `LOUDNESS_RELATIVE_GATE_LU` below the
    absolute-gated mean, so intentional quiet passages (intros, breakdowns, codas) do not
    drag the programme level down. Returns 0.0 when every block is below the absolute gate.
    """
    window = max(1, int(rate * LOUDNESS_WINDOW_SECONDS))
    absolute_gate = 10 ** (LOUDNESS_ABSOLUTE_GATE_LUFS / 10.0)
    above_absolute = [p for p in block_powers(mono, window) if p > absolute_gate]
    if not above_absolute:
        return 0.0
    relative_gate = (sum(above_absolute) / len(above_absolute)) * 10 ** (
        LOUDNESS_RELATIVE_GATE_LU / 10.0
    )
    gated = [p for p in above_absolute if p > relative_gate]
    return sum(gated) / len(gated)


def approx_lufs(mono: Any, rate: int) -> float:
    """Gated loudness approximation (BS.1770 gates, no K-weighting)."""
    return power_to_lufs(gated_programme_power(mono, rate))


def goertzel_power(samples: Any, freq_hz: float, rate: int) -> float:
    """Unnormalised Goertzel power of `samples` at `freq_hz` (never negative)."""
    coeff = 2.0 * math.cos(2.0 * math.pi * freq_hz / rate)
    s_prev = 0.0
    s_prev2 = 0.0
    for sample in samples:
        s = float(sample) + coeff * s_prev - s_prev2
        s_prev2 = s_prev
        s_prev = s
    return max(0.0, s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2)


def welch_psd(mono: Any, rate: float, nperseg: int) -> tuple[Any, Any]:
    """One-sided Hann-windowed 50%-overlap Welch PSD matching `scipy.signal.welch`."""
    arr = np.asarray(mono, dtype=np.float64)
    if arr.size == 0 or rate <= 0.0 or nperseg <= 0:
        return np.empty(0, dtype=np.float64), np.empty(0, dtype=np.float64)
    seg = min(int(nperseg), int(arr.size))
    if HAS_SCIPY:
        freqs, psd = _scipy_signal.welch(arr, fs=rate, nperseg=seg)
        return np.asarray(freqs, dtype=np.float64), np.asarray(psd, dtype=np.float64)
    win = (
        0.5 - 0.5 * np.cos(2.0 * math.pi * np.arange(seg, dtype=np.float64) / seg)
        if seg > 1
        else np.ones(1, dtype=np.float64)
    )
    step = max(1, seg - (seg // 2))
    windows = np.lib.stride_tricks.sliding_window_view(arr, seg)[::step]
    detrended = windows - np.mean(windows, axis=-1, keepdims=True)
    spec = np.fft.rfft(detrended * win, n=seg, axis=-1)
    scale = float(rate) * float(np.sum(win * win))
    psd = np.mean(spec.real * spec.real + spec.imag * spec.imag, axis=0) / scale
    if seg % 2 == 0:
        if psd.size > 2:
            psd[1:-1] *= 2.0
    elif psd.size > 1:
        psd[1:] *= 2.0
    freqs = np.fft.rfftfreq(seg, d=1.0 / float(rate))
    return freqs, psd


def true_peak_dbtp_numpy(
    channels_data: list[Any], oversample: int = 4, half_taps_per_phase: int = 12
) -> float:
    """4x windowed-sinc polyphase true-peak measurement (dBTP) using only numpy."""
    total_taps = oversample * (2 * half_taps_per_phase) + 1
    center = total_taps // 2
    idx = (np.arange(total_taps, dtype=np.float64) - center) / float(oversample)
    # Periodic-free Kaiser-approx (Hamming/Blackman-Harris) windowed sinc normalized per phase.
    window = np.hanning(total_taps)
    kernel = np.sinc(idx) * window
    peak = 0.0
    for channel in channels_data:
        arr = np.asarray(channel, dtype=np.float64)
        if arr.size == 0:
            continue
        peak = max(peak, float(np.max(np.abs(arr))))
        for phase in range(oversample):
            phase_taps = kernel[phase::oversample]
            tap_sum = float(np.sum(phase_taps))
            if tap_sum > 0.0:
                phase_taps = phase_taps / tap_sum
            up = np.convolve(arr, phase_taps, mode="same")
            peak = max(peak, float(np.max(np.abs(up))))
    return 20.0 * math.log10(max(peak, 1e-12))
