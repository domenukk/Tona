"""Playback device simulation and translation advisories.

Filters a render through simple laptop, phone and earbud speaker models and
reports level, crest and harshness on each, plus missing-fundamental strength,
mono compatibility and stereo width. Every verdict here is an advisory: a prompt
to listen to the simulated device (`analyze_audio.py --simulate-device`), not a
pass/fail gate. The translation score is informational only.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field
from enum import StrEnum
from typing import Any, Protocol

from audio_signal import (
    DB_DECIMALS,
    HAS_SCIPY,
    HAS_NUMPY,
    NO_SIGNAL_DBFS,
    PROBE_BANDS_HZ,
    RATIO_DECIMALS,
    DeliveryTarget,
    compute_mono,
    gated_programme_power,
    goertzel_power,
    loudest_window_bounds,
    parse_delivery_target,
    peak_magnitude,
    power_to_lufs,
    report_dbfs,
    rms,
    to_dbfs,
    welch_psd,
)

if HAS_NUMPY:
    import numpy as np
if HAS_SCIPY:
    from scipy import signal as scipy_signal


class Device(StrEnum):
    """Playback devices that can be simulated."""

    STUDIO = "studio"
    LAPTOP = "laptop"
    PHONE = "phone"
    EARBUDS = "earbuds"
    MONO = "mono"


# Backwards-compatible alias for the shared 9-variant DeliveryTarget enum.
TranslationTarget = DeliveryTarget


class DeviceVerdict(StrEnum):
    """Advisory verdict per simulated device; anything but OPTIMAL is worth a listen."""

    OPTIMAL = "OPTIMAL"
    TINNY_HARSH = "TINNY / HARSH"
    SEVERE_LEVEL_DROP = "SEVERE LEVEL DROP"
    SQUASHED_DYNAMICS = "SQUASHED DYNAMICS"
    PEAKY_TRANSIENTS = "PEAKY TRANSIENTS"


class FundamentalStatus(StrEnum):
    """How well the bass survives speakers that cannot play the sub fundamental."""

    STRONG = "STRONG (Punchy on small speakers)"
    MODERATE = "MODERATE (Noticeable low-end drop on laptops)"
    DEFICIENT = "DEFICIENT (Bass disappears on laptop/phone speakers)"


@dataclass(frozen=True)
class TranslationThresholds:
    max_mono_loss_db: float
    min_fundamental_ratio: float
    critical_fundamental_ratio: float
    max_harshness_index: float


TRANSLATION_THRESHOLDS: dict[TranslationTarget, TranslationThresholds] = {
    TranslationTarget.AUTO: TranslationThresholds(1.50, 0.30, 0.22, 1.80),
    TranslationTarget.STREAMING: TranslationThresholds(1.80, 0.28, 0.20, 1.80),
    TranslationTarget.CLUB: TranslationThresholds(1.40, 0.30, 0.22, 1.70),
    TranslationTarget.MOBILE: TranslationThresholds(1.20, 0.35, 0.25, 1.65),
    TranslationTarget.AMBIENT: TranslationThresholds(4.00, 0.15, 0.10, 2.20),
    TranslationTarget.DEEP_HOUSE: TranslationThresholds(1.40, 0.30, 0.22, 1.70),
    TranslationTarget.DUB_TECHNO: TranslationThresholds(1.60, 0.25, 0.18, 1.75),
    TranslationTarget.LOFI: TranslationThresholds(1.80, 0.25, 0.18, 1.65),
    TranslationTarget.BOOM_BAP: TranslationThresholds(1.50, 0.30, 0.22, 1.70),
}
# The fundamental status label describes the bass on every target with the default limits.
FUNDAMENTAL_STATUS_THRESHOLDS = TRANSLATION_THRESHOLDS[TranslationTarget.AUTO]

# Loudest section used for the missing-fundamental, harshness and crest readings.
TRANSLATION_WINDOW_SECONDS = 8.0
MAX_ACCEPTABLE_DEVICE_LEVEL_LOSS_DB = 6.50
# Crest = peak (all channels) minus BS.1770-gated RMS (mono fold-down) of the loudest
# TRANSLATION_WINDOW_SECONDS after the device filter. Above this on a laptop or phone,
# transients stand far out of the sustained sound ("PEAKY TRANSIENTS" advisory). Quiet
# intros, breakdowns and one-off hits outside the loudest window do not count.
MAX_SMALL_SPEAKER_CREST_DB = 18.0
# Below this crest on the loudest window, playback on the device sounds squashed
# ("SQUASHED DYNAMICS" advisory).
MIN_DEVICE_CREST_DB = 4.0
SMALL_SPEAKER_DEVICES = frozenset({Device.LAPTOP, Device.PHONE})
# Levels at or below this are unmeasurable, so no level loss is reported against them.
MIN_MEASURABLE_LUFS = -100.0
# Denominators at or below this count as silence in band and width ratios.
RATIO_FLOOR = 1e-9
# Without sub energy there is no fundamental to lose.
FUNDAMENTAL_RATIO_WITHOUT_SUB = 1.0
HARSHNESS_DECIMALS = 2

# The informational translation score starts here and loses points per finding.
MAX_TRANSLATION_SCORE = 100
CRITICAL_FUNDAMENTAL_PENALTY = 25
WEAK_FUNDAMENTAL_PENALTY = 10
LAPTOP_HARSHNESS_PENALTY = 20
MONO_LOSS_PENALTY = 15
VERDICT_PENALTY: dict[DeviceVerdict, int] = {
    DeviceVerdict.OPTIMAL: 0,
    DeviceVerdict.TINNY_HARSH: 20,
    DeviceVerdict.SEVERE_LEVEL_DROP: 15,
    DeviceVerdict.SQUASHED_DYNAMICS: 10,
    DeviceVerdict.PEAKY_TRANSIENTS: 10,
}

# Band-energy measurement.
MIN_BAND_ENERGY_SAMPLES = 64
BAND_FILTER_ORDER = 4
MIN_NORMALIZED_FREQ = 1e-4
MAX_NORMALIZED_FREQ = 0.999

# 4th-order Butterworth Q factors (cascaded 2nd-order stages)
BUTTERWORTH_4TH_Q1 = 0.54119610
BUTTERWORTH_4TH_Q2 = 1.30656296
BUTTERWORTH_2ND_Q = 0.70710678
HZ_PER_KHZ = 1000.0


@dataclass(frozen=True)
class FrequencyBand:
    low_hz: float
    high_hz: float

    @property
    def center_hz(self) -> float:
        return 0.5 * (self.low_hz + self.high_hz)


SUB_BAND = FrequencyBand(20.0, 60.0)
BASS_HARMONICS_BAND = FrequencyBand(100.0, 350.0)
HARSH_BAND = FrequencyBand(2500.0, 5500.0)
BODY_BAND = FrequencyBand(150.0, 800.0)


@dataclass(frozen=True)
class BiquadFilter:
    """Normalized biquad coefficients (RBJ audio EQ cookbook)."""

    b0: float
    b1: float
    b2: float
    a1: float
    a2: float

    @classmethod
    def highpass(cls, freq_hz: float, q: float, sample_rate: int) -> BiquadFilter:
        w0 = 2.0 * math.pi * (freq_hz / sample_rate)
        cos_w0 = math.cos(w0)
        alpha = math.sin(w0) / (2.0 * q)
        a0 = 1.0 + alpha
        return cls(
            b0=((1.0 + cos_w0) * 0.5) / a0,
            b1=(-(1.0 + cos_w0)) / a0,
            b2=((1.0 + cos_w0) * 0.5) / a0,
            a1=(-2.0 * cos_w0) / a0,
            a2=(1.0 - alpha) / a0,
        )

    @classmethod
    def lowpass(cls, freq_hz: float, q: float, sample_rate: int) -> BiquadFilter:
        w0 = 2.0 * math.pi * (freq_hz / sample_rate)
        cos_w0 = math.cos(w0)
        alpha = math.sin(w0) / (2.0 * q)
        a0 = 1.0 + alpha
        return cls(
            b0=((1.0 - cos_w0) * 0.5) / a0,
            b1=(1.0 - cos_w0) / a0,
            b2=((1.0 - cos_w0) * 0.5) / a0,
            a1=(-2.0 * cos_w0) / a0,
            a2=(1.0 - alpha) / a0,
        )

    @classmethod
    def peaking(
        cls, freq_hz: float, gain_db: float, q: float, sample_rate: int
    ) -> BiquadFilter:
        w0 = 2.0 * math.pi * (freq_hz / sample_rate)
        cos_w0 = math.cos(w0)
        amp = 10.0 ** (gain_db / 40.0)
        alpha = math.sin(w0) / (2.0 * q)
        a0 = 1.0 + alpha / amp
        return cls(
            b0=(1.0 + alpha * amp) / a0,
            b1=(-2.0 * cos_w0) / a0,
            b2=(1.0 - alpha * amp) / a0,
            a1=(-2.0 * cos_w0) / a0,
            a2=(1.0 - alpha / amp) / a0,
        )

    @classmethod
    def highshelf(
        cls, freq_hz: float, gain_db: float, sample_rate: int
    ) -> BiquadFilter:
        w0 = 2.0 * math.pi * (freq_hz / sample_rate)
        cos_w0 = math.cos(w0)
        amp = 10.0 ** (gain_db / 40.0)
        alpha = (math.sin(w0) * 0.5) * math.sqrt(2.0)
        two_sqrt_a_alpha = 2.0 * math.sqrt(amp) * alpha
        a0 = (amp + 1.0) - (amp - 1.0) * cos_w0 + two_sqrt_a_alpha
        return cls(
            b0=(amp * ((amp + 1.0) + (amp - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0,
            b1=(-2.0 * amp * ((amp - 1.0) + (amp + 1.0) * cos_w0)) / a0,
            b2=(amp * ((amp + 1.0) + (amp - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0,
            a1=(2.0 * ((amp - 1.0) - (amp + 1.0) * cos_w0)) / a0,
            a2=((amp + 1.0) - (amp - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0,
        )


class PlaybackModel(Protocol):
    @property
    def display_name(self) -> str:
        """Human-readable device model name."""
        ...

    def biquads(self, sample_rate: int) -> list[BiquadFilter]:
        """Returns the biquad filter cascade for `sample_rate`."""
        ...


@dataclass(frozen=True)
class FullRangeModel:
    """Studio monitors / club PA: no filtering."""

    name: str

    @property
    def display_name(self) -> str:
        return f"{self.name} (Full Range)"

    def biquads(self, sample_rate: int) -> list[BiquadFilter]:
        return []


@dataclass(frozen=True)
class SmallSpeakerModel:
    """Micro-speaker: 4th-order Butterworth HPF, cabinet resonance, 2nd-order LPF."""

    name: str
    highpass_hz: float
    resonance_hz: float
    resonance_gain_db: float
    resonance_q: float
    lowpass_hz: float

    @property
    def display_name(self) -> str:
        return (
            f"{self.name} ({self.highpass_hz:.0f} Hz HPF + "
            f"{self.resonance_hz / HZ_PER_KHZ:.1f} kHz Res)"
        )

    def biquads(self, sample_rate: int) -> list[BiquadFilter]:
        return [
            BiquadFilter.highpass(self.highpass_hz, BUTTERWORTH_4TH_Q1, sample_rate),
            BiquadFilter.highpass(self.highpass_hz, BUTTERWORTH_4TH_Q2, sample_rate),
            BiquadFilter.peaking(
                self.resonance_hz,
                self.resonance_gain_db,
                self.resonance_q,
                sample_rate,
            ),
            BiquadFilter.lowpass(self.lowpass_hz, BUTTERWORTH_2ND_Q, sample_rate),
        ]


@dataclass(frozen=True)
class EarbudModel:
    """Earbuds / car audio: 2nd-order HPF, low-mid dip, treble shelf."""

    name: str
    highpass_hz: float
    dip_hz: float
    dip_gain_db: float
    dip_q: float
    shelf_hz: float
    shelf_gain_db: float

    @property
    def display_name(self) -> str:
        return f"{self.name} ({self.highpass_hz:.0f} Hz HPF + Treble Shelf)"

    def biquads(self, sample_rate: int) -> list[BiquadFilter]:
        return [
            BiquadFilter.highpass(self.highpass_hz, BUTTERWORTH_2ND_Q, sample_rate),
            BiquadFilter.peaking(
                self.dip_hz, self.dip_gain_db, self.dip_q, sample_rate
            ),
            BiquadFilter.highshelf(self.shelf_hz, self.shelf_gain_db, sample_rate),
        ]


# Filtered playback paths in report order; Device.MONO is a fold-down, not a filter.
DEVICE_MODELS: dict[Device, PlaybackModel] = {
    Device.STUDIO: FullRangeModel(name="Studio / Club PA"),
    Device.LAPTOP: SmallSpeakerModel(
        name="Laptop Speakers",
        highpass_hz=180.0,
        resonance_hz=3200.0,
        resonance_gain_db=3.5,
        resonance_q=1.8,
        lowpass_hz=13500.0,
    ),
    Device.PHONE: SmallSpeakerModel(
        name="Smart Phone Speaker",
        highpass_hz=250.0,
        resonance_hz=2600.0,
        resonance_gain_db=4.5,
        resonance_q=2.2,
        lowpass_hz=11500.0,
    ),
    Device.EARBUDS: EarbudModel(
        name="Earbuds / Car Audio",
        highpass_hz=45.0,
        dip_hz=350.0,
        dip_gain_db=-1.5,
        dip_q=1.0,
        shelf_hz=8000.0,
        shelf_gain_db=2.2,
    ),
}


@dataclass
class DeviceProfileReport:
    """Advisory readings for one simulated playback device.

    `approx_lufs` and `level_loss_db` use the gated programme level of the whole
    song. `peak_dbfs`, `rms_dbfs` and `crest_factor_db` describe the loudest
    TRANSLATION_WINDOW_SECONDS only.
    """

    device: Device
    display_name: str
    peak_dbfs: float
    rms_dbfs: float
    approx_lufs: float
    level_loss_db: float
    crest_factor_db: float
    harshness_index: float
    verdict: DeviceVerdict


@dataclass
class MultiDeviceReport:
    """Advisory translation report; `overall_translation_score` is informational."""

    target_profile: TranslationTarget
    missing_fundamental_ratio: float
    missing_fundamental_status: FundamentalStatus
    laptop_harshness_index: float
    mono_compatibility_loss_db: float
    mid_rms_dbfs: float
    side_rms_dbfs: float
    side_to_mid_ratio_db: float
    stereo_width: float
    overall_translation_score: int
    devices: list[DeviceProfileReport] = field(default_factory=list)
    recommendations: list[str] = field(default_factory=list)


@dataclass(frozen=True)
class StereoField:
    mid_rms_dbfs: float
    side_rms_dbfs: float
    side_to_mid_ratio_db: float
    width: float


@dataclass(frozen=True)
class TranslationFinding:
    """One recommendation and the score points it costs."""

    penalty: int
    recommendation: str


def _apply_biquad_cascade(samples: Any, biquads: list[BiquadFilter]) -> Any:
    """Applies cascaded biquad filters to a float buffer."""
    if HAS_SCIPY:
        arr = np.asarray(samples, dtype=np.float64)
        if not biquads or arr.size == 0:
            return arr
        sos = np.array(
            [[bq.b0, bq.b1, bq.b2, 1.0, bq.a1, bq.a2] for bq in biquads],
            dtype=np.float64,
        )
        return scipy_signal.sosfilt(sos, arr)

    # Pure Python Direct Form II Transposed implementation
    current = list(samples)
    for bq in biquads:
        out = [0.0] * len(current)
        d1 = 0.0
        d2 = 0.0
        for idx, x in enumerate(current):
            y = bq.b0 * x + d1
            d1 = bq.b1 * x - bq.a1 * y + d2
            d2 = bq.b2 * x - bq.a2 * y
            out[idx] = y
        current = out
    return current


def simulate_device_audio(
    channels_data: list[Any], sample_rate: int, device: str
) -> list[Any]:
    """Plays every channel through `device`; Device.MONO folds down to dual mono.

    Raises ValueError for unknown device names.
    """
    playback = Device(device)
    if playback is Device.MONO:
        mono = compute_mono(channels_data)
        if HAS_SCIPY:
            return [mono, mono.copy()]
        return [list(mono), list(mono)]
    biquads = DEVICE_MODELS[playback].biquads(sample_rate)
    return [_apply_biquad_cascade(ch, biquads) for ch in channels_data]


def _clamp_normalized(freq: float) -> float:
    return max(MIN_NORMALIZED_FREQ, min(MAX_NORMALIZED_FREQ, freq))


def measure_band_energy(mono: Any, band: FrequencyBand, sample_rate: int) -> float:
    """Mean power of `mono` inside `band` (4th-order Butterworth band-pass).

    Without scipy, sums Goertzel probe powers inside the band instead.
    """
    if len(mono) < MIN_BAND_ENERGY_SAMPLES:
        return 0.0
    nyquist_hz = sample_rate * 0.5

    if HAS_SCIPY:
        low_norm = _clamp_normalized(band.low_hz / nyquist_hz)
        high_norm = _clamp_normalized(band.high_hz / nyquist_hz)
        if low_norm >= high_norm:
            return 0.0
        sos = scipy_signal.butter(
            BAND_FILTER_ORDER, [low_norm, high_norm], btype="bandpass", output="sos"
        )
        filtered = scipy_signal.sosfilt(sos, np.asarray(mono, dtype=np.float64))
        return float(np.mean(filtered**2))

    if HAS_NUMPY:
        low_hz = max(0.0, band.low_hz)
        high_hz = min(nyquist_hz, band.high_hz)
        if low_hz >= high_hz:
            return 0.0
        freqs, psd = welch_psd(mono, float(sample_rate), min(8192, len(mono)))
        mask = (freqs >= low_hz) & (freqs <= high_hz)
        if int(np.count_nonzero(mask)) >= 2:
            return float(np.trapezoid(psd[mask], freqs[mask]))
        if int(np.count_nonzero(mask)) == 1 and freqs.size > 1:
            return float(psd[mask][0]) * float(freqs[1] - freqs[0])

    probes = [f for f in PROBE_BANDS_HZ if band.low_hz <= f <= band.high_hz]
    n = len(mono)
    return sum(
        goertzel_power(mono, freq, sample_rate) / (n * n)
        for freq in probes or [band.center_hz]
        if freq < nyquist_hz
    )


def _missing_fundamental_ratio(loudest_mono: Any, sample_rate: int) -> float:
    """Bass harmonics (100-350 Hz) over sub (20-60 Hz) energy in the loudest window."""
    sub_energy = measure_band_energy(loudest_mono, SUB_BAND, sample_rate)
    harmonic_energy = measure_band_energy(
        loudest_mono, BASS_HARMONICS_BAND, sample_rate
    )
    if sub_energy <= RATIO_FLOOR:
        return FUNDAMENTAL_RATIO_WITHOUT_SUB
    return harmonic_energy / sub_energy


def _fundamental_status(ratio: float) -> FundamentalStatus:
    if ratio >= FUNDAMENTAL_STATUS_THRESHOLDS.min_fundamental_ratio:
        return FundamentalStatus.STRONG
    if ratio >= FUNDAMENTAL_STATUS_THRESHOLDS.critical_fundamental_ratio:
        return FundamentalStatus.MODERATE
    return FundamentalStatus.DEFICIENT


def _stereo_field(channels_data: list[Any]) -> StereoField:
    if len(channels_data) < 2:
        return StereoField(
            mid_rms_dbfs=report_dbfs(rms(channels_data[0])),
            side_rms_dbfs=NO_SIGNAL_DBFS,
            side_to_mid_ratio_db=NO_SIGNAL_DBFS,
            width=0.0,
        )
    left, right = channels_data[0], channels_data[1]
    if HAS_SCIPY:
        left_arr = np.asarray(left, dtype=np.float64)
        right_arr = np.asarray(right, dtype=np.float64)
        mid_rms = rms((left_arr + right_arr) * 0.5)
        side_rms = rms((left_arr - right_arr) * 0.5)
    else:
        mid_rms = rms([(lft + rgt) * 0.5 for lft, rgt in zip(left, right)])
        side_rms = rms([(lft - rgt) * 0.5 for lft, rgt in zip(left, right)])
    mid_db = report_dbfs(mid_rms)
    side_db = report_dbfs(side_rms)
    return StereoField(
        mid_rms_dbfs=mid_db,
        side_rms_dbfs=side_db,
        side_to_mid_ratio_db=(
            round(side_db - mid_db, DB_DECIMALS)
            if mid_rms > 0 and side_rms > 0
            else NO_SIGNAL_DBFS
        ),
        width=(
            round(side_rms / mid_rms, RATIO_DECIMALS) if mid_rms > RATIO_FLOOR else 0.0
        ),
    )


def _mono_compatibility_loss_db(channels_data: list[Any], mono: Any) -> float:
    """Level drop (dB) from the mean channel RMS to the mono fold-down RMS."""
    stereo_rms = math.sqrt(
        sum(rms(ch) ** 2 for ch in channels_data) / max(1, len(channels_data))
    )
    mono_rms = rms(mono)
    if stereo_rms > 0 and mono_rms > 0:
        return to_dbfs(stereo_rms) - to_dbfs(mono_rms)
    return 0.0


def _harshness_index(section_mono: Any, sample_rate: int) -> float:
    """2.5-5.5 kHz energy over 150-800 Hz body energy."""
    harsh_energy = measure_band_energy(section_mono, HARSH_BAND, sample_rate)
    body_energy = measure_band_energy(section_mono, BODY_BAND, sample_rate)
    if body_energy <= RATIO_FLOOR:
        return 0.0
    return round(harsh_energy / body_energy, HARSHNESS_DECIMALS)


def _device_verdict(
    device: Device,
    harshness: float,
    level_loss_db: float,
    crest_db: float,
    limits: TranslationThresholds,
) -> DeviceVerdict:
    if harshness > limits.max_harshness_index:
        return DeviceVerdict.TINNY_HARSH
    if level_loss_db > MAX_ACCEPTABLE_DEVICE_LEVEL_LOSS_DB:
        return DeviceVerdict.SEVERE_LEVEL_DROP
    if crest_db < MIN_DEVICE_CREST_DB:
        return DeviceVerdict.SQUASHED_DYNAMICS
    if device in SMALL_SPEAKER_DEVICES and crest_db > MAX_SMALL_SPEAKER_CREST_DB:
        return DeviceVerdict.PEAKY_TRANSIENTS
    return DeviceVerdict.OPTIMAL


def _measure_device(
    channels_data: list[Any],
    sample_rate: int,
    device: Device,
    studio_lufs: float,
    loud_window: slice,
    limits: TranslationThresholds,
) -> DeviceProfileReport:
    sim_channels = simulate_device_audio(channels_data, sample_rate, device)
    sim_mono = compute_mono(sim_channels)
    # Programme level ignores quiet passages (BS.1770 relative gate).
    device_lufs = power_to_lufs(gated_programme_power(sim_mono, sample_rate))
    level_loss = (
        round(studio_lufs - device_lufs, DB_DECIMALS)
        if studio_lufs > MIN_MEASURABLE_LUFS and device_lufs > MIN_MEASURABLE_LUFS
        else 0.0
    )
    # Crest and harshness use the loudest section only, so quiet intros, breakdowns and
    # one-off hits elsewhere in the song do not move them.
    section_mono = sim_mono[loud_window]
    section_peak = peak_magnitude([ch[loud_window] for ch in sim_channels])
    section_rms = math.sqrt(gated_programme_power(section_mono, sample_rate))
    peak_db = report_dbfs(section_peak)
    rms_db = report_dbfs(section_rms)
    crest = (
        round(peak_db - rms_db, DB_DECIMALS)
        if section_peak > 0 and section_rms > 0
        else 0.0
    )
    harshness = _harshness_index(section_mono, sample_rate)
    return DeviceProfileReport(
        device=device,
        display_name=DEVICE_MODELS[device].display_name,
        peak_dbfs=peak_db,
        rms_dbfs=rms_db,
        approx_lufs=round(device_lufs, DB_DECIMALS),
        level_loss_db=level_loss,
        crest_factor_db=crest,
        harshness_index=harshness,
        verdict=_device_verdict(device, harshness, level_loss, crest, limits),
    )


def _fundamental_finding(
    ratio: float, limits: TranslationThresholds
) -> TranslationFinding | None:
    if ratio < limits.critical_fundamental_ratio:
        return TranslationFinding(
            CRITICAL_FUNDAMENTAL_PENALTY,
            f"Add 2nd & 3rd harmonic saturation (100-300 Hz) to sub-bass (ratio: {ratio:.2f} "
            f"< {limits.critical_fundamental_ratio}) so the bass remains audible on small speakers.",
        )
    if ratio < limits.min_fundamental_ratio:
        return TranslationFinding(
            WEAK_FUNDAMENTAL_PENALTY,
            f"Boost low-mid presence (160-350 Hz) on bass/synths to reinforce missing fundamental "
            f"translation (ratio: {ratio:.2f} < {limits.min_fundamental_ratio}).",
        )
    return None


def _translation_findings(
    fundamental_ratio: float,
    laptop_harshness: float,
    mono_loss_db: float,
    devices: list[DeviceProfileReport],
    limits: TranslationThresholds,
) -> list[TranslationFinding]:
    findings: list[TranslationFinding] = []
    fundamental = _fundamental_finding(fundamental_ratio, limits)
    if fundamental is not None:
        findings.append(fundamental)
    if laptop_harshness > limits.max_harshness_index:
        findings.append(
            TranslationFinding(
                LAPTOP_HARSHNESS_PENALTY,
                f"Tame harsh upper-mid bite (2.5-4.5 kHz) or back off high-mid EQ boost; laptop "
                f"harshness index is {laptop_harshness:.2f} (target <= {limits.max_harshness_index}).",
            )
        )
    if mono_loss_db > limits.max_mono_loss_db:
        findings.append(
            TranslationFinding(
                MONO_LOSS_PENALTY,
                f"Reduce stereo width / Haas delay on leads and basses; mono summing loss is "
                f"{mono_loss_db:.2f} dB (target <= {limits.max_mono_loss_db} dB).",
            )
        )
    findings.extend(
        TranslationFinding(
            VERDICT_PENALTY[d.verdict],
            f"{d.display_name}: {d.verdict} (crest {d.crest_factor_db:.1f} dB, loss "
            f"{d.level_loss_db:.1f} dB); listen to the --simulate-device {d.device} "
            "preview before changing the mix.",
        )
        for d in devices
        if d.verdict is not DeviceVerdict.OPTIMAL
    )
    return findings


def evaluate_device_translation(
    channels_data: list[Any],
    sample_rate: int,
    studio_lufs: float,
    target_profile: str = TranslationTarget.AUTO,
) -> MultiDeviceReport:
    """Advisory multi-device translation report for per-channel float samples.

    Raises ValueError for unknown target profiles (genre aliases are accepted).
    """
    target = parse_delivery_target(target_profile)
    limits = TRANSLATION_THRESHOLDS[target]
    mono = compute_mono(channels_data)
    loud_window = slice(
        *loudest_window_bounds(mono, sample_rate, TRANSLATION_WINDOW_SECONDS)
    )
    fundamental_ratio = _missing_fundamental_ratio(mono[loud_window], sample_rate)
    stereo = _stereo_field(channels_data)
    mono_loss_db = _mono_compatibility_loss_db(channels_data, mono)
    devices = [
        _measure_device(
            channels_data, sample_rate, device, studio_lufs, loud_window, limits
        )
        for device in DEVICE_MODELS
    ]
    laptop_harshness = next(
        d.harshness_index for d in devices if d.device is Device.LAPTOP
    )
    findings = _translation_findings(
        fundamental_ratio, laptop_harshness, mono_loss_db, devices, limits
    )
    clean_note = (
        "Mix translates cleanly across Club, Laptop, Phone, and Earbuds for target "
        f"[{target.upper()}]."
    )
    recommendations = [finding.recommendation for finding in findings] or [clean_note]
    return MultiDeviceReport(
        target_profile=target,
        missing_fundamental_ratio=round(fundamental_ratio, RATIO_DECIMALS),
        missing_fundamental_status=_fundamental_status(fundamental_ratio),
        laptop_harshness_index=laptop_harshness,
        mono_compatibility_loss_db=round(mono_loss_db, DB_DECIMALS),
        mid_rms_dbfs=stereo.mid_rms_dbfs,
        side_rms_dbfs=stereo.side_rms_dbfs,
        side_to_mid_ratio_db=stereo.side_to_mid_ratio_db,
        stereo_width=stereo.width,
        overall_translation_score=max(
            0, MAX_TRANSLATION_SCORE - sum(finding.penalty for finding in findings)
        ),
        devices=devices,
        recommendations=recommendations,
    )
