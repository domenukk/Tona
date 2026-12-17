"""Signal helpers shared by analyze_audio.py, digital_artifacts.py, and tonal_balance.py.

Level conversion, RMS, peak, mono fold-down, loudest-window search, ITU-R
BS.1770 gated programme level, Goertzel probe power, Welch PSD, Butterworth SOS
design/filtering, polyphase oversampling, 1D median filtering, and peak finding.
Uses scipy when installed, pure numpy otherwise, and pure Python for basic level
checks when numpy is absent.
"""

from __future__ import annotations

import cmath
import importlib.util
import math
from collections.abc import Sequence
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
    if HAS_NUMPY:
        arr = np.asarray(samples, dtype=np.float64)
        return float(np.sqrt(np.mean(arr * arr)))
    return math.sqrt(sum(s * s for s in samples) / len(samples))


def peak_magnitude(channels_data: list[Any]) -> float:
    """Largest absolute sample over all channels (0.0 when there are no samples)."""
    if HAS_NUMPY:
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
        return np.array([], dtype=np.float64) if HAS_NUMPY else []
    if HAS_NUMPY:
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

    if HAS_NUMPY:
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
    if HAS_NUMPY:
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


class FilterBandType(StrEnum):
    """Supported Butterworth filter band shapes."""

    LOWPASS = "lowpass"
    HIGHPASS = "highpass"
    BANDPASS = "bandpass"


NORMALIZED_DEFAULT_FS: Final[float] = 2.0
SOS_COLUMNS: Final[int] = 6
SOS_BLOCK_SAMPLES: Final[int] = 256
POLE_IMAG_TOL: Final[float] = 1e-12
CONJUGATE_PAIR_TOL: Final[float] = 1e-6
POLYPHASE_HALF_TAPS_PER_PHASE: Final[int] = 10
POLYPHASE_KAISER_BETA: Final[float] = 5.0
SIGNAL_FLOOR_EPS: Final[float] = 1e-12


def _prewarp_hz(freq_hz: float, sample_rate: float) -> float:
    nyquist = 0.5 * sample_rate
    if not (0.0 < freq_hz < nyquist):
        raise ValueError(
            f"cutoff {freq_hz} must lie strictly between 0 and Nyquist ({nyquist})"
        )
    return 2.0 * sample_rate * math.tan(math.pi * freq_hz / sample_rate)


def _pair_digital_poles(
    z_poles: list[complex],
) -> tuple[list[tuple[float, float]], list[float]]:
    """Groups digital poles into 2nd-order `(a1, a2)` pairs plus any trailing real pole."""
    ordered = sorted(z_poles, key=abs)
    used = [False] * len(ordered)
    quad_denoms: list[tuple[float, float]] = []
    for i, pole in enumerate(ordered):
        if used[i] or abs(pole.imag) <= POLE_IMAG_TOL:
            continue
        target = pole.conjugate()
        best_j = -1
        best_dist = math.inf
        for j in range(i + 1, len(ordered)):
            if used[j]:
                continue
            dist = abs(ordered[j] - target)
            if dist < best_dist:
                best_dist = dist
                best_j = j
        if best_j < 0 or best_dist > CONJUGATE_PAIR_TOL:
            raise ValueError("unpaired complex pole in Butterworth bilinear transform")
        used[i] = True
        used[best_j] = True
        partner = ordered[best_j]
        quad_denoms.append((-(pole.real + partner.real), (pole * partner).real))

    real_poles = [ordered[i].real for i in range(len(ordered)) if not used[i]]
    idx = 0
    while idx + 1 < len(real_poles):
        r1, r2 = real_poles[idx], real_poles[idx + 1]
        quad_denoms.append((-(r1 + r2), r1 * r2))
        idx += 2
    trailing_real = real_poles[idx:]
    return quad_denoms, trailing_real


def butter_sos(
    order: int,
    cutoff: float | Sequence[float],
    btype: FilterBandType | str = FilterBandType.LOWPASS,
    fs: float | None = None,
) -> Any:
    """Designs an Nth-order digital Butterworth filter in `(n_sections, 6)` SOS form."""
    band = FilterBandType(btype)
    if HAS_SCIPY:
        return np.asarray(
            _scipy_signal.butter(order, cutoff, btype=band.value, fs=fs, output="sos"),
            dtype=np.float64,
        )
    if order < 1:
        raise ValueError(f"Butterworth filter order must be >= 1, got {order}")
    sample_rate = NORMALIZED_DEFAULT_FS if fs is None else float(fs)
    if sample_rate <= 0.0:
        raise ValueError(f"sample rate must be positive, got {sample_rate}")

    proto_poles = [
        complex(
            math.cos(math.pi * (2 * k + order + 1) / (2 * order)),
            math.sin(math.pi * (2 * k + order + 1) / (2 * order)),
        )
        for k in range(order)
    ]

    if band in (FilterBandType.LOWPASS, FilterBandType.HIGHPASS):
        if not isinstance(cutoff, (int, float)):
            raise ValueError(f"{band.value} filter requires a scalar cutoff frequency")
        warped = _prewarp_hz(float(cutoff), sample_rate)
        if band is FilterBandType.LOWPASS:
            analog_zeros: list[complex] = []
            analog_poles = [warped * pole for pole in proto_poles]
            analog_gain = warped**order
            quad_num = (1.0, 2.0, 1.0)
            single_num = (1.0, 1.0, 0.0)
        else:
            analog_zeros = [0.0j] * order
            analog_poles = [warped / pole for pole in proto_poles]
            analog_gain = 1.0
            quad_num = (1.0, -2.0, 1.0)
            single_num = (1.0, -1.0, 0.0)
    else:
        if isinstance(cutoff, (int, float)) or len(cutoff) != 2:
            raise ValueError("bandpass filter requires a 2-element (low, high) cutoff")
        low_hz, high_hz = float(cutoff[0]), float(cutoff[1])
        if low_hz >= high_hz:
            raise ValueError(f"bandpass low cutoff {low_hz} must be < high {high_hz}")
        w_low = _prewarp_hz(low_hz, sample_rate)
        w_high = _prewarp_hz(high_hz, sample_rate)
        bandwidth = w_high - w_low
        w0_sq = w_low * w_high
        analog_zeros = [0.0j] * order
        analog_poles = []
        for pole in proto_poles:
            half_b = 0.5 * bandwidth * pole
            disc = cmath.sqrt(half_b * half_b - w0_sq)
            analog_poles.append(half_b + disc)
            analog_poles.append(half_b - disc)
        analog_gain = bandwidth**order
        quad_num = (1.0, 0.0, -1.0)
        single_num = (1.0, 0.0, 0.0)

    fs_2 = 2.0 * sample_rate
    z_poles = [(fs_2 + pole) / (fs_2 - pole) for pole in analog_poles]
    c_num = complex(1.0, 0.0)
    for zero in analog_zeros:
        c_num *= fs_2 - zero
    c_den = complex(1.0, 0.0)
    for pole in analog_poles:
        c_den *= fs_2 - pole
    z_gain = float((analog_gain * c_num / c_den).real)

    quad_denoms, trailing_real = _pair_digital_poles(z_poles)
    rows: list[list[float]] = [
        [quad_num[0], quad_num[1], quad_num[2], 1.0, a1, a2] for a1, a2 in quad_denoms
    ]
    for r_pole in trailing_real:
        rows.append([single_num[0], single_num[1], single_num[2], 1.0, -r_pole, 0.0])

    sos = np.asarray(rows, dtype=np.float64).reshape(-1, SOS_COLUMNS)
    sos[0, :3] *= z_gain
    return sos


def _sosfilt_single_section(row: Any, arr: Any) -> Any:
    """Exact LTI Direct-Form biquad pass accelerated via 256-sample block state-space BLAS."""
    n_samples = int(arr.size)
    if n_samples == 0:
        return np.empty(0, dtype=np.float64)
    b0, b1, b2, a0, a1, a2 = (float(v) for v in row)
    if a0 != 1.0:
        inv_a0 = 1.0 / a0
        b0, b1, b2, a1, a2 = (
            b0 * inv_a0,
            b1 * inv_a0,
            b2 * inv_a0,
            a1 * inv_a0,
            a2 * inv_a0,
        )

    u = b0 * arr
    if b1 != 0.0 and n_samples > 1:
        u = u.copy()
        u[1:] += b1 * arr[:-1]
    if b2 != 0.0 and n_samples > 2:
        if u is arr:
            u = u.copy()
        u[2:] += b2 * arr[:-2]
    if a1 == 0.0 and a2 == 0.0:
        return u

    block = SOS_BLOCK_SAMPLES
    if n_samples <= block:
        out = np.empty(n_samples, dtype=np.float64)
        y1 = 0.0
        y2 = 0.0
        for idx in range(n_samples):
            yn = float(u[idx]) - a1 * y1 - a2 * y2
            out[idx] = yn
            y2 = y1
            y1 = yn
        return out

    h = np.empty(block + 1, dtype=np.float64)
    h[0] = 1.0
    h[1] = -a1
    for k in range(2, block + 1):
        h[k] = -a1 * h[k - 1] - a2 * h[k - 2]

    grid = np.arange(block)
    diff = grid[:, None] - grid[None, :]
    toeplitz_t = np.where(diff >= 0, h[np.maximum(diff, 0)], 0.0)

    state_f = np.empty((block, 2), dtype=np.float64)
    state_f[:, 0] = h[1 : block + 1]
    state_f[:, 1] = -a2 * h[:block]

    n_blocks = (n_samples + block - 1) // block
    padded_len = n_blocks * block
    if padded_len == n_samples:
        u_blocks = u.reshape(n_blocks, block)
    else:
        u_pad = np.zeros(padded_len, dtype=np.float64)
        u_pad[:n_samples] = u
        u_blocks = u_pad.reshape(n_blocks, block)

    y_zs = u_blocks @ toeplitz_t.T
    f_end1_0, f_end1_1 = float(state_f[block - 1, 0]), float(state_f[block - 1, 1])
    f_end2_0, f_end2_1 = float(state_f[block - 2, 0]), float(state_f[block - 2, 1])
    zs_end1 = y_zs[:, block - 1]
    zs_end2 = y_zs[:, block - 2]

    states = np.empty((n_blocks, 2), dtype=np.float64)
    y_prev1 = 0.0
    y_prev2 = 0.0
    for m in range(n_blocks):
        states[m, 0] = y_prev1
        states[m, 1] = y_prev2
        next_prev1 = float(zs_end1[m]) + f_end1_0 * y_prev1 + f_end1_1 * y_prev2
        next_prev2 = float(zs_end2[m]) + f_end2_0 * y_prev1 + f_end2_1 * y_prev2
        y_prev1 = next_prev1
        y_prev2 = next_prev2

    return (y_zs + states @ state_f.T).reshape(-1)[:n_samples]


def sosfilt(sos: Any, samples: Any) -> Any:
    """Filters a 1D signal through cascaded second-order sections with zero initial state."""
    arr = np.asarray(samples, dtype=np.float64)
    sos_arr = np.asarray(sos, dtype=np.float64).reshape(-1, SOS_COLUMNS)
    if arr.size == 0 or sos_arr.shape[0] == 0:
        return arr.copy()
    if HAS_SCIPY:
        return np.asarray(_scipy_signal.sosfilt(sos_arr, arr), dtype=np.float64)
    current = arr
    for section in sos_arr:
        current = _sosfilt_single_section(section, current)
    return current


def resample_poly_up(samples: Any, up: int = 4) -> Any:
    """Upsamples a 1D signal by integer factor `up` using a Kaiser-windowed polyphase FIR."""
    arr = np.asarray(samples, dtype=np.float64)
    if arr.size == 0 or up <= 1:
        return arr.copy()
    if HAS_SCIPY:
        return np.asarray(_scipy_signal.resample_poly(arr, up, 1), dtype=np.float64)
    half_per_phase = POLYPHASE_HALF_TAPS_PER_PHASE
    half_taps = half_per_phase * up
    n = np.arange(-half_taps, half_taps + 1, dtype=np.float64)
    kaiser_arg = POLYPHASE_KAISER_BETA * np.sqrt(
        np.maximum(0.0, 1.0 - (n / float(half_taps)) ** 2)
    )
    window = np.i0(kaiser_arg) / float(np.i0(POLYPHASE_KAISER_BETA))
    kernel = np.sinc(n / float(up)) * window
    kernel *= float(up) / max(float(np.sum(kernel)), SIGNAL_FLOOR_EPS)

    out = np.empty(arr.size * up, dtype=np.float64)
    for phase in range(up):
        phase_taps = kernel[phase::up]
        conv = np.convolve(arr, phase_taps, mode="full")
        out[phase::up] = conv[half_per_phase : half_per_phase + arr.size]
    return out


def medfilt_1d(samples: Any, kernel_size: int) -> Any:
    """1D median filter with zero-padded boundaries matching `scipy.signal.medfilt`."""
    arr = np.asarray(samples, dtype=np.float64)
    if arr.size == 0 or kernel_size <= 1:
        return arr.copy()
    if kernel_size % 2 == 0:
        raise ValueError(f"medfilt_1d kernel_size must be odd, got {kernel_size}")
    if HAS_SCIPY:
        return np.asarray(
            _scipy_signal.medfilt(arr, kernel_size=kernel_size), dtype=np.float64
        )
    pad = kernel_size // 2
    padded = np.pad(arr, (pad, pad), mode="constant", constant_values=0.0)
    windows = np.lib.stride_tricks.sliding_window_view(padded, kernel_size)
    return np.median(windows, axis=-1)


def find_peaks_1d(samples: Any, height: float, distance: int = 1) -> Any:
    """Finds 1D local maxima >= `height` separated by at least `distance` bins."""
    arr = np.asarray(samples, dtype=np.float64)
    if arr.size < 3:
        return np.empty(0, dtype=np.intp)
    if HAS_SCIPY:
        peaks, _ = _scipy_signal.find_peaks(arr, height=height, distance=distance)
        return np.asarray(peaks, dtype=np.intp)

    candidates: list[int] = []
    n = int(arr.size)
    idx = 1
    while idx < n - 1:
        if arr[idx - 1] < arr[idx]:
            right = idx
            while right + 1 < n and arr[right + 1] == arr[idx]:
                right += 1
            if right < n - 1 and arr[right + 1] < arr[idx]:
                mid = (idx + right) // 2
                if arr[mid] >= height:
                    candidates.append(mid)
            idx = right + 1
        else:
            idx += 1

    if not candidates:
        return np.empty(0, dtype=np.intp)
    peaks_arr = np.asarray(candidates, dtype=np.intp)
    if distance <= 1 or peaks_arr.size <= 1:
        return peaks_arr

    priority = np.argsort(arr[peaks_arr], kind="mergesort")[::-1]
    keep = np.ones(peaks_arr.size, dtype=bool)
    for pos in priority:
        if not keep[pos]:
            continue
        center = int(peaks_arr[pos])
        within = np.abs(peaks_arr - center) < distance
        keep[within] = False
        keep[pos] = True
    return peaks_arr[keep]


def moving_average_same(samples: Any, window: int) -> Any:
    """Exact `mode='same'` uniform boxcar convolution (`ones(window) / window`) in O(N)."""
    arr = np.asarray(samples, dtype=np.float64)
    if arr.size == 0 or window <= 1:
        return arr.copy()
    if HAS_SCIPY:
        kernel = np.ones(window, dtype=np.float64) / float(window)
        return np.asarray(
            _scipy_signal.fftconvolve(arr, kernel, mode="same"), dtype=np.float64
        )
    prefix = np.empty(arr.size + 1, dtype=np.float64)
    prefix[0] = 0.0
    np.cumsum(arr, out=prefix[1:])
    start = (window - 1) // 2
    full_indices = np.arange(start, start + arr.size)
    lo = np.maximum(0, full_indices - window + 1)
    hi = np.minimum(arr.size, full_indices + 1)
    return (prefix[hi] - prefix[lo]) / float(window)
