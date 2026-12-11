#!/usr/bin/env python3
"""Objective audio quality and multi-device mastering analysis for Tona song renders.

Reads a WAV file and reports the defects that matter for a music tool:
silence, clipping, DC offset, sample discontinuities (clicks/pops), stereo
phase problems and dynamic range collapse. With --device-check it also lists
advisories: tonal balance and playback translation across Studio/Club, Laptop
Speakers, Mobile Phone and Consumer Earbuds.

Exit code 1 means a hard defect was found, so the capture loop can treat "the
song sounds broken" as a build failure. Advisories never change the exit code;
they need judgment and listening. Exit code 2 means the file could not be read
or the report could not be written.
"""

from __future__ import annotations

import argparse
import json
import logging
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import types
import wave
import typing
from collections.abc import Callable, Iterable, Mapping
from dataclasses import asdict, dataclass, field, fields, is_dataclass
from enum import IntEnum, StrEnum
from pathlib import Path
from typing import TYPE_CHECKING, Any, Final, TypeVar

import audio_signal as sig
from audio_signal import HAS_NUMPY, HAS_SCIPY, parse_delivery_target
from device_translation import (
    MAX_TRANSLATION_SCORE,
    TRANSLATION_WINDOW_SECONDS,
    Device,
    DeviceVerdict,
    MultiDeviceReport,
    TranslationTarget,
    evaluate_device_translation,
    simulate_device_audio,
)

if HAS_NUMPY:
    import numpy as np

if TYPE_CHECKING:
    from tonal_balance import TonalBalanceReport

# --- Hard defect thresholds -----------------------------------------------
SILENCE_RMS_DBFS = -60.0
CLIP_MAGNITUDE = 0.999
MAX_CLIP_RATIO = 0.0001
MAX_DC_OFFSET = 0.01
DISCONTINUITY_DELTA = 0.55
MAX_DISCONTINUITIES_PER_SECOND = 1.0
MIN_PHASE_CORRELATION = -0.2
MIN_CREST_FACTOR_DB = 3.0
MAX_SILENT_RATIO = 0.5
SILENCE_BLOCK_SECONDS = 0.1
CENTROID_WINDOW_SECONDS = 4.0

# --- Report formatting ----------------------------------------------------
SECONDS_DECIMALS = 3
DC_OFFSET_DECIMALS = 5
CLIP_RATIO_DECIMALS = 6
CENTROID_DECIMALS = 1
DEVICE_NAME_COLUMN_WIDTH = 46

PCM16_WIDTH_BYTES = 2
PCM16_MAX = 32767.0
# Errors that mean the input could not be read or decoded (exit code 2).
READ_ERRORS = (OSError, EOFError, ValueError, wave.Error)

# --- Rust SSOT backend delegation -----------------------------------------
LOGGER: Final[logging.Logger] = logging.getLogger(__name__)
ANALYZE_BACKEND_ENV: Final[str] = "TONA_ANALYZE_BACKEND"
TONA_MEASURE_BIN_NAME: Final[str] = "tona-measure"
REPO_LOCAL_BINARY_REL_PATHS: Final[tuple[tuple[str, ...], ...]] = (
    ("target", "release", TONA_MEASURE_BIN_NAME),
    ("target", "debug", TONA_MEASURE_BIN_NAME),
)
RUST_JSON_FILENAME: Final[str] = "report.json"
RUST_UNSUPPORTED_FLAG_MARKERS: Final[tuple[str, ...]] = (
    "unknown option",
    "unknown flag",
    "unrecognized option",
    "unexpected argument",
)


class _RustFlag(StrEnum):
    ANALYZE_AUDIO = "--analyze-audio"
    DEVICE_CHECK = "--device-check"
    TARGET = "--target"
    JSON = "--json"
    SIMULATE_DEVICE = "--simulate-device"
    OUTPUT = "-o"


class _RustKey(StrEnum):
    CLIP_RATIO = "clip_ratio"
    SILENT_BLOCK_RATIO = "silent_block_ratio"
    CLIPPED_SAMPLE_RATIO = "clipped_sample_ratio"
    SILENT_RATIO = "silent_ratio"
    OK = "ok"
    DEFECTS = "defects"
    DIGITAL_ARTIFACTS = "digital_artifacts"
    TOP_OCTAVE_EXCESS_DB = "top_octave_excess_db"
    HF_SPURS_HZ = "hf_spurs_hz"
    HF_SPUR_COUNT = "hf_spur_count"
    ISOLATED_CLICKS_PER_MINUTE = "isolated_clicks_per_minute"
    ZIPPER_SHARPNESS = "zipper_sharpness"
    TONAL_BALANCE = "tonal_balance"


_RUST_REPORT_RENAMES: Final[dict[str, str]] = {
    _RustKey.CLIPPED_SAMPLE_RATIO.value: _RustKey.CLIP_RATIO.value,
    _RustKey.SILENT_RATIO.value: _RustKey.SILENT_BLOCK_RATIO.value,
}


class _UnsupportedRustFlagError(ValueError):
    """Raised when `tona-measure` does not recognize `--analyze-audio`."""


class AnalysisBackend(StrEnum):
    """Execution engine for audio file analysis and device simulation."""

    AUTO = "auto"
    RUST = "rust"
    PYTHON = "python"


class ExitCode(IntEnum):
    OK = 0
    DEFECTS = 1
    IO_ERROR = 2


class DefectKind(StrEnum):
    """Hard technical faults; any of them fails the run."""

    EMPTY = "empty"
    NAN_INF = "nan_inf"
    SILENT = "silent"
    CLIPPING = "clipping"
    TRUE_PEAK = "true_peak"
    DC_OFFSET = "dc_offset"
    CLICKS = "clicks"
    ISOLATED_CLICKS = "isolated_clicks"
    ZIPPER = "zipper"
    PHASE = "phase"
    SQUASHED = "squashed"
    MOSTLY_SILENT = "mostly_silent"


class AdvisoryKind(StrEnum):
    """Notes that need judgment and listening; they never fail the run."""

    DEVICE = "device"
    TONAL = "tonal"
    ARTIFACT = "artifact"


@dataclass(frozen=True)
class PcmFormat:
    """How one integer PCM sample width maps to floats in [-1, 1)."""

    numpy_dtype: str
    struct_code: str
    full_scale: float
    zero_offset: float


# Keyed by sample width in bytes.
PCM_FORMATS: dict[int, PcmFormat] = {
    1: PcmFormat("u1", "B", 128.0, 128.0),
    2: PcmFormat("<i2", "h", 32768.0, 0.0),
    4: PcmFormat("<i4", "i", 2147483648.0, 0.0),
}


@dataclass
class AudioReport:
    path: str
    sample_rate: int
    channels: int
    duration_seconds: float
    peak_dbfs: float
    rms_dbfs: float
    approx_lufs: float
    crest_factor_db: float
    dc_offset: float
    clipped_sample_ratio: float
    discontinuities_per_second: float
    phase_correlation: float
    spectral_centroid_hz: float
    silent_ratio: float
    true_peak_dbtp: float | None = None
    top_octave_excess_db: float | None = None
    hf_spur_count: int | None = None
    isolated_clicks_per_minute: float | None = None
    zipper_sharpness: float | None = None
    defects: list[str] = field(default_factory=list)
    advisories: list[str] = field(default_factory=list)
    device_translation: MultiDeviceReport | None = None
    tonal_balance: TonalBalanceReport | None = None

    @property
    def ok(self) -> bool:
        """True when there are no hard defects; advisories do not count."""
        return not self.defects


@dataclass(frozen=True)
class HygieneReadings:
    """Unrounded measurements behind the hard defect checks."""

    duration_seconds: float
    peak: float
    rms: float
    crest_factor_db: float
    dc_offset: float
    clipped_sample_ratio: float
    discontinuities_per_second: float
    phase_correlation: float


def _note(kind: StrEnum, detail: str) -> str:
    return f"{kind}: {detail}"


WAVE_FORMAT_PCM = 1
WAVE_FORMAT_IEEE_FLOAT = 3
WAVE_FORMAT_EXTENSIBLE = 0xFFFE
PCM24_WIDTH_BYTES = 3
PCM24_FULL_SCALE = 8_388_608.0


def _split_channels_np(arr: np.ndarray, channels: int) -> list[np.ndarray]:
    if channels <= 1:
        return [arr]
    usable = (arr.size // channels) * channels
    reshaped = arr[:usable].reshape(-1, channels)
    return [reshaped[:, ch] for ch in range(channels)]


def _deinterleave_seq(values: Iterable[float], channels: int) -> list[list[float]]:
    out: list[list[float]] = [[] for _ in range(channels)]
    for index, value in enumerate(values):
        out[index % channels].append(value)
    return out


def _decode_pcm_frames(
    frames: bytes, width: int, channels: int, rate: int
) -> tuple[list[Any], int]:
    """Decodes interleaved integer PCM bytes (8/16/24/32-bit) into per-channel floats."""
    if width == PCM24_WIDTH_BYTES:
        if HAS_SCIPY:
            raw_u8 = np.frombuffer(frames, dtype=np.uint8)
            tri = raw_u8[: (raw_u8.size // 3) * 3].reshape(-1, 3)
            signed = (
                tri[:, 0].astype(np.int32)
                | (tri[:, 1].astype(np.int32) << 8)
                | (tri[:, 2].astype(np.int8).astype(np.int32) << 16)
            )
            arr = signed.astype(np.float64) / PCM24_FULL_SCALE
            return _split_channels_np(arr, channels), rate
        vals = (
            int.from_bytes(frames[i : i + 3], "little", signed=True) / PCM24_FULL_SCALE
            for i in range(0, (len(frames) // 3) * 3, 3)
        )
        return _deinterleave_seq(vals, channels), rate
    pcm = PCM_FORMATS.get(width)
    if pcm is None:
        raise ValueError(f"Unsupported sample width: {width} bytes")
    if HAS_SCIPY:
        buf = np.frombuffer(frames, dtype=pcm.numpy_dtype).astype(np.float64)
        return (
            _split_channels_np((buf - pcm.zero_offset) / pcm.full_scale, channels),
            rate,
        )
    count = len(frames) // width
    raw = struct.unpack(f"<{count}{pcm.struct_code}", frames[: count * width])
    scaled = ((v - pcm.zero_offset) / pcm.full_scale for v in raw)
    return _deinterleave_seq(scaled, channels), rate


def _read_riff_float_wav(path: str) -> tuple[list[Any], int]:
    """Reads an IEEE-754 float or WAVE_FORMAT_EXTENSIBLE RIFF WAV file."""
    with open(path, "rb") as handle:
        blob = handle.read()
    if len(blob) < 12 or blob[:4] != b"RIFF" or blob[8:12] != b"WAVE":
        raise ValueError("Not a valid RIFF WAVE file")
    pos, fmt_tag, channels, rate, bits_per_sample, data_bytes = 12, 0, 0, 0, 0, b""
    while pos + 8 <= len(blob):
        chunk_id = blob[pos : pos + 4]
        chunk_size = struct.unpack_from("<I", blob, pos + 4)[0]
        chunk_start = pos + 8
        chunk_end = min(len(blob), chunk_start + chunk_size)
        if chunk_id == b"fmt " and chunk_size >= 16:
            fmt_tag, channels, rate, _, _, bits_per_sample = struct.unpack_from(
                "<HHIIHH", blob, chunk_start
            )
            if fmt_tag == WAVE_FORMAT_EXTENSIBLE and chunk_size >= 40:
                fmt_tag = struct.unpack_from("<H", blob, chunk_start + 24)[0]
        elif chunk_id == b"data":
            data_bytes = blob[chunk_start:chunk_end]
            break
        pos = chunk_start + chunk_size + (chunk_size & 1)
    if channels <= 0 or rate <= 0:
        raise ValueError(f"Unsupported WAV format tag: {fmt_tag}")
    width = bits_per_sample // 8
    if fmt_tag == WAVE_FORMAT_PCM:
        return _decode_pcm_frames(data_bytes, width, channels, rate)
    if fmt_tag != WAVE_FORMAT_IEEE_FLOAT:
        raise ValueError(f"Unsupported WAV format tag: {fmt_tag}")
    if width not in (4, 8):
        raise ValueError(f"Unsupported IEEE float sample width: {width} bytes")
    if HAS_SCIPY:
        arr = np.frombuffer(data_bytes, dtype="<f4" if width == 4 else "<f8").astype(
            np.float64
        )
        return _split_channels_np(arr, channels), rate
    count = len(data_bytes) // width
    raw = struct.unpack(
        f"<{count}{'f' if width == 4 else 'd'}", data_bytes[: count * width]
    )
    return _deinterleave_seq((float(v) for v in raw), channels), rate


def _read_wav(path: str) -> tuple[list[Any], int]:
    """Returns per-channel float samples in [-1, 1] plus the sample rate."""
    try:
        with wave.open(path, "rb") as wav:
            ch, w, rate = wav.getnchannels(), wav.getsampwidth(), wav.getframerate()
            frames = wav.readframes(wav.getnframes())
    except wave.Error:
        return _read_riff_float_wav(path)
    return _decode_pcm_frames(frames, w, ch, rate)


def _write_wav(path: str, channels_data: list[Any], sample_rate: int) -> None:
    """Writes per-channel float samples in [-1, 1] as 16-bit PCM WAV."""
    channels = len(channels_data)
    frame_count = len(channels_data[0]) if channels_data else 0
    if HAS_SCIPY:
        inter = np.empty((frame_count, channels), dtype=np.int16)
        for ch in range(channels):
            inter[:, ch] = (np.clip(channels_data[ch], -1.0, 1.0) * PCM16_MAX).astype(
                np.int16
            )
        raw_bytes = inter.tobytes()
    else:
        raw_samples = [
            int(max(-1.0, min(1.0, channels_data[ch][i])) * PCM16_MAX)
            for i in range(frame_count)
            for ch in range(channels)
        ]
        raw_bytes = struct.pack(f"<{len(raw_samples)}h", *raw_samples)
    with wave.open(path, "wb") as wav:
        wav.setnchannels(channels)
        wav.setsampwidth(PCM16_WIDTH_BYTES)
        wav.setframerate(sample_rate)
        wav.writeframes(raw_bytes)


def _mean(samples: Any) -> float:
    if len(samples) == 0:
        return 0.0
    if HAS_SCIPY:
        return float(np.mean(np.asarray(samples, dtype=np.float64)))
    return sum(samples) / len(samples)


def _clipped_ratio(channels_data: list[Any]) -> float:
    total = sum(len(ch) for ch in channels_data)
    if total == 0:
        return 0.0
    if HAS_SCIPY:
        clipped = sum(
            int(np.sum(np.abs(np.asarray(ch, dtype=np.float64)) >= CLIP_MAGNITUDE))
            for ch in channels_data
        )
    else:
        clipped = sum(1 for ch in channels_data for s in ch if abs(s) >= CLIP_MAGNITUDE)
    return clipped / total


def _count_discontinuities(mono: Any) -> int:
    if HAS_SCIPY:
        arr = np.asarray(mono, dtype=np.float64)
        return (
            int(np.sum(np.abs(np.diff(arr)) > DISCONTINUITY_DELTA))
            if arr.size > 1
            else 0
        )
    return sum(
        1
        for i in range(1, len(mono))
        if abs(mono[i] - mono[i - 1]) > DISCONTINUITY_DELTA
    )


def _phase_correlation(left: Any, right: Any) -> float:
    n = min(len(left), len(right))
    if n == 0:
        return 1.0
    if HAS_SCIPY:
        l_arr, r_arr = (
            np.asarray(left, dtype=np.float64)[:n],
            np.asarray(right, dtype=np.float64)[:n],
        )
        denom = float(np.sqrt(np.sum(l_arr * l_arr) * np.sum(r_arr * r_arr)))
        return 1.0 if denom == 0.0 else float(np.sum(l_arr * r_arr)) / denom
    sum_lr = sum(left[i] * right[i] for i in range(n))
    denom = math.sqrt(
        sum(left[i] * left[i] for i in range(n))
        * sum(right[i] * right[i] for i in range(n))
    )
    return 1.0 if denom == 0.0 else sum_lr / denom


def _spectral_centroid(mono: Any, rate: int) -> float:
    if len(mono) == 0:
        return 0.0
    start, end = sig.loudest_window_bounds(mono, rate, CENTROID_WINDOW_SECONDS)
    segment = mono[start:end]
    n = len(segment)
    if n == 0:
        return 0.0
    nyquist_hz = rate / 2.0
    weighted, total = 0.0, 0.0
    for freq in sig.PROBE_BANDS_HZ:
        if freq < nyquist_hz:
            mag = math.sqrt(sig.goertzel_power(segment, freq, rate)) / n
            weighted += freq * mag
            total += mag
    return weighted / total if total > 0 else 0.0


def _silent_ratio(mono: Any, rate: int) -> float:
    powers = sig.block_powers(mono, max(1, int(rate * SILENCE_BLOCK_SECONDS)))
    if not powers:
        return 1.0
    silent = sum(1 for p in powers if sig.to_dbfs(math.sqrt(p)) < SILENCE_RMS_DBFS)
    return silent / len(powers)


def _measure_hygiene(chs: list[Any], mono: Any, rate: int) -> HygieneReadings:
    dur = (len(chs[0]) if chs else 0) / rate if rate else 0.0
    pk, lv = sig.peak_magnitude(chs), sig.rms(mono)
    cr = sig.to_dbfs(pk) - sig.to_dbfs(lv) if lv > 0 and pk > 0 else 0.0
    dc = _count_discontinuities(mono) / dur if dur > 0 else 0.0
    ph = _phase_correlation(chs[0], chs[1]) if len(chs) > 1 else 1.0
    return HygieneReadings(dur, pk, lv, cr, _mean(mono), _clipped_ratio(chs), dc, ph)


def _hygiene_defects(r: HygieneReadings, rep: AudioReport) -> list[str]:
    out: list[str] = []

    def add(kind: DefectKind, detail: str) -> None:
        out.append(_note(kind, detail))

    if r.duration_seconds <= 0.0:
        add(DefectKind.EMPTY, "file contains no audio frames")
    if rep.rms_dbfs < SILENCE_RMS_DBFS:
        add(DefectKind.SILENT, f"RMS {rep.rms_dbfs} dBFS below {SILENCE_RMS_DBFS} dBFS")
    if r.clipped_sample_ratio > MAX_CLIP_RATIO:
        add(
            DefectKind.CLIPPING,
            f"{r.clipped_sample_ratio:.4%} of samples at full scale",
        )
    if abs(r.dc_offset) > MAX_DC_OFFSET:
        add(DefectKind.DC_OFFSET, f"mean {r.dc_offset:.4f}")
    if r.discontinuities_per_second > MAX_DISCONTINUITIES_PER_SECOND:
        add(
            DefectKind.CLICKS,
            f"{r.discontinuities_per_second:.2f} discontinuities/second",
        )
    if r.phase_correlation < MIN_PHASE_CORRELATION:
        add(
            DefectKind.PHASE,
            f"correlation {r.phase_correlation:.2f} risks mono cancellation",
        )
    if 0.0 < r.crest_factor_db < MIN_CREST_FACTOR_DB:
        add(DefectKind.SQUASHED, f"crest factor only {r.crest_factor_db:.2f} dB")
    if rep.silent_ratio > MAX_SILENT_RATIO:
        add(
            DefectKind.MOSTLY_SILENT,
            f"{rep.silent_ratio:.0%} of blocks below the noise floor",
        )
    return out


def _apply_digital_artifact_checks(
    report: AudioReport, channels_data: list[Any], mono: Any
) -> None:
    """Fills digital-artifact readings, defects, and advisories."""
    if report.peak_dbfs <= sig.NO_SIGNAL_DBFS:
        report.true_peak_dbtp = sig.NO_SIGNAL_DBFS
        return
    if not HAS_SCIPY:
        if HAS_NUMPY:
            tp_db = round(sig.true_peak_dbtp_numpy(channels_data), sig.DB_DECIMALS)
            report.true_peak_dbtp = tp_db
            if tp_db > 0.0:
                report.defects.append(
                    _note(
                        DefectKind.TRUE_PEAK,
                        f"{tp_db:.2f} dBTP inter-sample peak clips in the DAC",
                    )
                )
            elif tp_db > -1.0:
                report.advisories.append(
                    _note(
                        AdvisoryKind.ARTIFACT,
                        f"true peak {tp_db:.2f} dBTP leaves under 1 dB of codec headroom",
                    )
                )
        msg = "digital artifact checks skipped: numpy/scipy not installed"
        report.advisories.append(_note(AdvisoryKind.ARTIFACT, msg))
        return
    import digital_artifacts as da

    try:
        chs = [np.asarray(ch, dtype=np.float64) for ch in channels_data]
        r = da.measure_digital_artifacts(
            chs, np.asarray(mono, dtype=np.float64), report.sample_rate
        )
    except ValueError as err:
        report.advisories.append(_note(AdvisoryKind.ARTIFACT, f"checks skipped: {err}"))
        return
    report.true_peak_dbtp = round(r.true_peak_dbtp, sig.DB_DECIMALS)
    report.top_octave_excess_db = round(r.top_octave_excess_db, sig.DB_DECIMALS)
    report.hf_spur_count = len(r.hf_spurs_hz)
    report.isolated_clicks_per_minute = round(
        r.isolated_clicks_per_minute, sig.RATIO_DECIMALS
    )
    report.zipper_sharpness = round(r.zipper_sharpness, sig.RATIO_DECIMALS)
    if r.true_peak_dbtp > da.MAX_TRUE_PEAK_DBTP:
        report.defects.append(
            _note(
                DefectKind.TRUE_PEAK,
                f"{r.true_peak_dbtp:.2f} dBTP inter-sample peak clips in the DAC",
            )
        )
    elif r.true_peak_dbtp > da.TRUE_PEAK_ADVISORY_DBTP:
        report.advisories.append(
            _note(
                AdvisoryKind.ARTIFACT,
                f"true peak {r.true_peak_dbtp:.2f} dBTP leaves under 1 dB of codec headroom",
            )
        )
    if r.isolated_clicks_per_minute > da.MAX_ISOLATED_CLICKS_PER_MINUTE:
        ts = ", ".join(f"{t:.2f}s" for t in r.isolated_click_times_s[:5])
        report.defects.append(
            _note(
                DefectKind.ISOLATED_CLICKS,
                f"{r.isolated_clicks_per_minute:.2f} one-sample steps/minute at {ts}",
            )
        )
    if r.zipper_sharpness > da.MAX_ZIPPER_SHARPNESS:
        detail = f"block-rate stepping (sharpness {r.zipper_sharpness:.3f} at {r.zipper_block}-sample lag)"
        report.defects.append(_note(DefectKind.ZIPPER, detail))
    if r.top_octave_excess_db > da.MAX_TOP_OCTAVE_EXCESS_DB:
        detail = f"top octave {r.top_octave_excess_db:+.1f} dB above the 3-12 kHz slope: aliasing or unfiltered noise reaching Nyquist; low-pass hats / oversample saturation"
        report.advisories.append(_note(AdvisoryKind.ARTIFACT, detail))
    if r.hf_spurs_hz:
        spurs = ", ".join(f"{f:.0f} Hz" for f in r.hf_spurs_hz[:4])
        report.advisories.append(
            _note(AdvisoryKind.ARTIFACT, f"narrowband HF spurs at {spurs}")
        )


def _device_advisories(translation: MultiDeviceReport) -> list[str]:
    return [
        _note(
            AdvisoryKind.DEVICE,
            f"{d.device} {d.verdict.lower()} (crest {d.crest_factor_db:.1f} dB, harshness {d.harshness_index:.2f})",
        )
        for d in translation.devices
        if d.verdict is not DeviceVerdict.OPTIMAL
    ]


def _add_advisories(
    report: AudioReport, channels_data: list[Any], mono: Any, target: TranslationTarget
) -> None:
    """Fills device translation and tonal balance reports and their advisories."""
    rate = report.sample_rate
    dt = evaluate_device_translation(channels_data, rate, report.approx_lufs, target)
    report.device_translation = dt
    report.advisories.extend(_device_advisories(dt))
    if not HAS_NUMPY:
        return
    import tonal_balance as tb_mod

    w0, w1 = tb_mod.loudest_window(
        np.asarray(mono, dtype=np.float64), rate, tb_mod.ANALYSIS_WINDOW_SECONDS
    )
    frames = np.column_stack([ch[w0:w1] for ch in channels_data])
    tb = tb_mod.measure_tonal_balance(frames, rate, tb_mod.TonalTarget(target.value))
    report.tonal_balance = tb
    report.advisories.extend(_note(AdvisoryKind.TONAL, issue) for issue in tb.issues)


_T = TypeVar("_T")
_TONAL_HINT_STUB: Final[dict[str, object]] = {"TonalBalanceReport": object}


def _coerce_json(val: object, tp: object, ctx: str) -> object:
    origin = typing.get_origin(tp)
    if origin is types.UnionType:
        if val is None and types.NoneType in typing.get_args(tp):
            return None
        opts = [a for a in typing.get_args(tp) if a is not types.NoneType]
        if len(opts) == 1:
            return _coerce_json(val, opts[0], ctx)
    if origin is list and isinstance(val, list):
        et = typing.get_args(tp)[0]
        return [_coerce_json(x, et, f"{ctx}[{i}]") for i, x in enumerate(val)]
    if origin is dict and isinstance(val, dict):
        kt, vt = typing.get_args(tp)
        return {
            (int(k) if kt is int else str(k)): _coerce_json(v, vt, f"{ctx}.{k}")
            for k, v in val.items()
        }
    if isinstance(tp, type):
        if issubclass(tp, StrEnum) and isinstance(val, str):
            return tp(val)
        if is_dataclass(tp):
            return _decode_dc(tp, val)
        if tp is str and isinstance(val, str):
            return val
        if tp is int and not isinstance(val, bool) and isinstance(val, int):
            return val
        if tp is float and not isinstance(val, bool) and isinstance(val, int | float):
            return float(val)
    raise ValueError(f"{ctx}: invalid value for {tp!r}")


def _decode_dc(
    cls: type[_T],
    raw: object,
    *,
    renames: Mapping[str, str] = (),
    overrides: Mapping[str, object] = (),
    localns: Mapping[str, object] | None = None,
) -> _T:
    if not isinstance(raw, dict):
        raise ValueError(f"{cls.__name__}: expected JSON object")
    hints = typing.get_type_hints(cls, localns=dict(localns) if localns else None)
    rmap, omap = dict(renames), dict(overrides)
    kwargs: dict[str, object] = {}
    for f in fields(cls):
        if f.name in omap:
            kwargs[f.name] = omap[f.name]
            continue
        jk = rmap.get(f.name, f.name)
        if jk not in raw:
            raise ValueError(f"{cls.__name__}: missing JSON key '{jk}'")
        kwargs[f.name] = _coerce_json(
            raw[jk], hints[f.name], f"{cls.__name__}.{f.name}"
        )
    return cls(**kwargs)


def _rfloat_field(obj: Mapping[str, object], key: _RustKey) -> float:
    val = obj.get(key)
    if isinstance(val, bool) or not isinstance(val, int | float):
        raise ValueError(f"Rust JSON missing float '{key}'")
    return float(val)


def _parse_rust_report(raw: object) -> AudioReport:
    if not isinstance(raw, dict):
        raise ValueError(f"{TONA_MEASURE_BIN_NAME}: expected JSON object")
    k = _RustKey
    defects = _coerce_json(raw.get(k.DEFECTS), list[str], k.DEFECTS)
    ok_raw = raw.get(k.OK)
    if (
        not isinstance(ok_raw, bool)
        or not isinstance(defects, list)
        or ok_raw != (not defects)
    ):
        raise ValueError(f"Rust JSON inconsistent '{k.OK}' vs '{k.DEFECTS}'")
    overrides: dict[str, object] = {
        k.TOP_OCTAVE_EXCESS_DB: None,
        k.HF_SPUR_COUNT: None,
        k.ISOLATED_CLICKS_PER_MINUTE: None,
        k.ZIPPER_SHARPNESS: None,
        k.TONAL_BALANCE: None,
    }
    if (raw_art := raw.get(k.DIGITAL_ARTIFACTS)) is not None:
        if not isinstance(raw_art, dict) or not isinstance(
            raw_art.get(k.HF_SPURS_HZ), list
        ):
            raise ValueError(f"Rust JSON invalid '{k.DIGITAL_ARTIFACTS}'")
        overrides[k.HF_SPUR_COUNT] = len(raw_art[k.HF_SPURS_HZ])
        for key, dec in (
            (k.TOP_OCTAVE_EXCESS_DB, sig.DB_DECIMALS),
            (k.ISOLATED_CLICKS_PER_MINUTE, sig.RATIO_DECIMALS),
            (k.ZIPPER_SHARPNESS, sig.RATIO_DECIMALS),
        ):
            overrides[key] = round(_rfloat_field(raw_art, key), dec)
    if (raw_tb := raw.get(k.TONAL_BALANCE)) is not None:
        from tonal_balance import TonalBalanceReport

        overrides[k.TONAL_BALANCE] = _decode_dc(TonalBalanceReport, raw_tb)
    return _decode_dc(
        AudioReport,
        raw,
        renames=_RUST_REPORT_RENAMES,
        overrides=overrides,
        localns=_TONAL_HINT_STUB,
    )


def resolve_backend(backend: AnalysisBackend | str | None = None) -> AnalysisBackend:
    """Resolves backend from explicit arg, `$TONA_ANALYZE_BACKEND`, or `auto`."""
    if backend is not None:
        return AnalysisBackend(backend)
    raw = os.environ.get(ANALYZE_BACKEND_ENV, "").strip()
    return AnalysisBackend(raw.lower()) if raw else AnalysisBackend.AUTO


def find_tona_measure_binary(repo_root: Path | None = None) -> Path | None:
    """Finds the newest executable `tona-measure` binary in repo target dirs or PATH."""
    root = Path(__file__).resolve().parent.parent if repo_root is None else repo_root
    local: list[tuple[int, int, Path]] = []
    for idx, rel in enumerate(REPO_LOCAL_BINARY_REL_PATHS):
        cand = root.joinpath(*rel)
        if cand.is_file() and os.access(cand, os.X_OK):
            try:
                pri = len(REPO_LOCAL_BINARY_REL_PATHS) - idx
                local.append((cand.stat().st_mtime_ns, pri, cand))
            except OSError as err:
                LOGGER.debug("Skipping %s after stat error: %s", cand, err)
    if local:
        return max(local, key=lambda item: (item[0], item[1]))[2]
    found = shutil.which(TONA_MEASURE_BIN_NAME)
    if found is not None:
        cand = Path(found)
        if cand.is_file() and os.access(cand, os.X_OK):
            return cand
    return None


def _run_rust_cli(
    cmd: list[str], ok_codes: tuple[ExitCode, ...]
) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if proc.returncode not in ok_codes:
        low = proc.stderr.lower()
        if _RustFlag.ANALYZE_AUDIO.value in low and any(
            m in low for m in RUST_UNSUPPORTED_FLAG_MARKERS
        ):
            raise _UnsupportedRustFlagError(proc.stderr.strip())
        msg = proc.stderr.strip() or f"{TONA_MEASURE_BIN_NAME} exited {proc.returncode}"
        raise OSError(msg)
    return proc


def _run_rust_simulate(
    path: str, *, binary: Path, device: Device, sim_out_path: str | None
) -> str:
    out = sim_out_path or f"{path.rsplit('.', 1)[0]}_{device}.wav"
    f = _RustFlag
    cmd = [str(binary), f.ANALYZE_AUDIO, path, f.SIMULATE_DEVICE, device.value]
    proc = _run_rust_cli([*cmd, f.OUTPUT, out], (ExitCode.OK,))
    LOGGER.debug("Rust simulated %s (rc=%d): %s", device, proc.returncode, out)
    return out


def analyze_audio_via_rust(
    path: str,
    *,
    binary: Path,
    device_check: bool = False,
    target: TranslationTarget = TranslationTarget.AUTO,
    simulate_device: Device | None = None,
    sim_out_path: str | None = None,
) -> AudioReport:
    """Runs `tona-measure --analyze-audio` and parses its JSON into `AudioReport`."""
    tgt = parse_delivery_target(target)
    if simulate_device is not None:
        out = _run_rust_simulate(
            path, binary=binary, device=simulate_device, sim_out_path=sim_out_path
        )
        LOGGER.debug("Simulated %s audio exported to %s", simulate_device, out)
    f = _RustFlag
    with tempfile.TemporaryDirectory() as tmp_dir:
        tmp_json = Path(tmp_dir) / RUST_JSON_FILENAME
        cmd = [str(binary), f.ANALYZE_AUDIO, path, f.TARGET, tgt.value]
        cmd.extend([f.JSON, str(tmp_json)])
        if device_check:
            cmd.append(f.DEVICE_CHECK)
        proc = _run_rust_cli(cmd, (ExitCode.OK, ExitCode.DEFECTS))
        if not tmp_json.is_file():
            raise OSError(
                f"{TONA_MEASURE_BIN_NAME} exited {proc.returncode} without JSON"
            )
        try:
            payload: object = json.loads(tmp_json.read_text(encoding="utf-8"))
        except json.JSONDecodeError as err:
            raise ValueError(f"invalid Rust analysis JSON: {err}") from err
    report = _parse_rust_report(payload)
    if (proc.returncode == ExitCode.OK) != report.ok:
        raise ValueError(
            f"{TONA_MEASURE_BIN_NAME} exit {proc.returncode} != ok={report.ok}"
        )
    return report


def _dispatch_backend(
    backend: AnalysisBackend | str | None,
    run_rust: Callable[[Path], _T],
    run_python: Callable[[], _T],
) -> _T:
    selected = resolve_backend(backend)
    if selected is AnalysisBackend.PYTHON:
        return run_python()
    binary = find_tona_measure_binary()
    if selected is AnalysisBackend.RUST:
        if binary is None:
            raise FileNotFoundError(f"'{TONA_MEASURE_BIN_NAME}' binary not found")
        return run_rust(binary)
    if binary is not None:
        try:
            return run_rust(binary)
        except _UnsupportedRustFlagError as err:
            LOGGER.debug("Falling back to Python backend: %s", err)
    return run_python()


def _analyze_python(
    path: str, check_devices: bool, translation_target: TranslationTarget
) -> AudioReport:
    channels_data, rate = _read_wav(path)
    mono = sig.compute_mono(channels_data)
    r = _measure_hygiene(channels_data, mono, rate)
    lufs_raw = sig.approx_lufs(mono, rate)
    lufs = (
        round(lufs_raw, sig.DB_DECIMALS)
        if math.isfinite(lufs_raw)
        else sig.NO_SIGNAL_DBFS
    )
    report = AudioReport(
        path=path,
        sample_rate=rate,
        channels=len(channels_data),
        duration_seconds=round(r.duration_seconds, SECONDS_DECIMALS),
        peak_dbfs=sig.report_dbfs(r.peak),
        rms_dbfs=sig.report_dbfs(r.rms),
        approx_lufs=lufs,
        crest_factor_db=round(r.crest_factor_db, sig.DB_DECIMALS),
        dc_offset=round(r.dc_offset, DC_OFFSET_DECIMALS),
        clipped_sample_ratio=round(r.clipped_sample_ratio, CLIP_RATIO_DECIMALS),
        discontinuities_per_second=round(
            r.discontinuities_per_second, sig.RATIO_DECIMALS
        ),
        phase_correlation=round(r.phase_correlation, sig.RATIO_DECIMALS),
        spectral_centroid_hz=round(_spectral_centroid(mono, rate), CENTROID_DECIMALS),
        silent_ratio=round(_silent_ratio(mono, rate), sig.RATIO_DECIMALS),
    )
    report.defects = _hygiene_defects(r, report)
    _apply_digital_artifact_checks(report, channels_data, mono)
    if check_devices:
        _add_advisories(report, channels_data, mono, translation_target)
    return report


def analyze(
    path: str,
    check_devices: bool = False,
    target: str | TranslationTarget = TranslationTarget.AUTO,
    *,
    backend: AnalysisBackend | str | None = None,
) -> AudioReport:
    """Measures an audio file via Rust SSOT (when available) or pure Python."""
    t = parse_delivery_target(target)
    return _dispatch_backend(
        backend,
        lambda b: analyze_audio_via_rust(
            path, binary=b, device_check=check_devices, target=t
        ),
        lambda: _analyze_python(path, check_devices, t),
    )


def analyze_wav(
    path: str,
    device_check: bool = False,
    target: str | TranslationTarget = TranslationTarget.AUTO,
    *,
    backend: AnalysisBackend | str | None = None,
) -> AudioReport:
    """Alias for `analyze` using `--device-check` naming and backend delegation."""
    return analyze(path, check_devices=device_check, target=target, backend=backend)


def _print_advisories(advisories: list[str]) -> None:
    if not advisories:
        print("ADVISORIES: none")
        return
    print(f"ADVISORIES ({len(advisories)}):")
    for advisory in advisories:
        print(f"  - {advisory}")


def _print_device_translation(dt: MultiDeviceReport) -> None:
    print(
        f"\n=== MULTI-DEVICE TRANSLATION (advisory, target {dt.target_profile.upper()}) ===\n"
        f"  Translation Score         : {dt.overall_translation_score}/{MAX_TRANSLATION_SCORE} (informational, not pass/fail)\n"
        f"  Missing Fundamental Ratio : {dt.missing_fundamental_ratio:.3f} [{dt.missing_fundamental_status}]\n"
        f"  Laptop Harshness Index    : {dt.laptop_harshness_index:.2f}\n"
        f"  Mono Compatibility Loss   : {dt.mono_compatibility_loss_db:.2f} dB\n"
        f"  Mid / Side Decomposition  : Mid {dt.mid_rms_dbfs:.1f} dBFS | Side {dt.side_rms_dbfs:.1f} dBFS | Width {dt.stereo_width:.2f} (S/M: {dt.side_to_mid_ratio_db:.1f} dB)\n\n"
        f"  Device Breakdown (crest on the loudest {TRANSLATION_WINDOW_SECONDS:.0f} s):"
    )
    for dev in dt.devices:
        print(
            f"    * {dev.display_name:<{DEVICE_NAME_COLUMN_WIDTH}}: {dev.approx_lufs:>6.1f} LUFS | Loss: {dev.level_loss_db:>4.1f} dB | Crest: {dev.crest_factor_db:>4.1f} dB -> [{dev.verdict}]"
        )
    print("\n  Recommendations:")
    for rec in dt.recommendations:
        print(f"    - {rec}")


def _print_tonal_balance(tb: TonalBalanceReport) -> None:
    bands = " ".join(f"{hz}:{db:+.1f}" for hz, db in tb.band_levels_rel_db.items())
    print(
        "\n=== TONAL BALANCE (advisory; octave bands vs 1 kHz on the loudest section; pink noise = 0) ===\n"
        f"  Bands       : {bands}\n"
        f"  HF slope {tb.hf_slope_db_per_oct:+.1f} dB/oct | low-mid excess {tb.low_mid_excess_db:+.1f} dB "
        f"| air {tb.air_rel_db:+.1f} dB | width {tb.stereo_width:.2f} | R-L {tb.lr_balance_db:+.2f} dB"
    )
    for issue in tb.issues or [f"balanced for target {tb.target}"]:
        print(f"    - {issue}")


def _print_summary(report: AudioReport) -> None:
    print("VERDICT:", "OK" if report.ok else "DEFECTS FOUND")
    _print_advisories(report.advisories)
    if report.device_translation:
        _print_device_translation(report.device_translation)
    if report.tonal_balance:
        _print_tonal_balance(report.tonal_balance)


def _target_arg(raw: str) -> TranslationTarget:
    """argparse adapter: surfaces the shared parser's message instead of a generic one."""
    try:
        return parse_delivery_target(raw)
    except ValueError as err:
        raise argparse.ArgumentTypeError(str(err)) from err


def _parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__)
    add = p.add_argument
    add("wav", help="WAV file to analyze")
    add("--json", action="store_true", help="emit JSON only")
    add("--out", help="also write the JSON report to this path")
    add("--device-check", action="store_true", help="add tonal and device advisories")
    add(
        "--target",
        type=_target_arg,
        default=TranslationTarget.AUTO,
        metavar="TARGET",
        help=(
            "delivery target: "
            + ", ".join(t.value for t in TranslationTarget)
            + ", or a genre alias (synthwave, vaporwave, chiptune, hip_hop, cinematic, pop, ...)"
        ),
    )
    add(
        "--simulate-device",
        type=Device,
        choices=list(Device),
        help="render device response",
    )
    add("--sim-out", help="output WAV path for simulated device audio")
    add(
        "--backend",
        type=AnalysisBackend,
        choices=list(AnalysisBackend),
        default=None,
        help=f"backend (default: ${ANALYZE_BACKEND_ENV} or {AnalysisBackend.AUTO.value})",
    )
    return p.parse_args()


def _export_device_simulation(
    wav_path: str,
    device: Device,
    sim_out: str | None,
    *,
    backend: AnalysisBackend | str | None = None,
) -> ExitCode:
    out = sim_out or f"{wav_path.rsplit('.', 1)[0]}_{device}.wav"

    def _run_py() -> str:
        ch, rate = _read_wav(wav_path)
        _write_wav(out, simulate_device_audio(ch, rate, device), rate)
        return out

    try:
        exported = _dispatch_backend(
            backend,
            lambda b: _run_rust_simulate(
                wav_path, binary=b, device=device, sim_out_path=out
            ),
            _run_py,
        )
    except READ_ERRORS as err:
        print(f"device simulation failed: {err}", file=sys.stderr)
        return ExitCode.IO_ERROR
    print(f"Simulated {device} audio exported to: {exported}")
    return ExitCode.OK


def main() -> int:
    args = _parse_args()
    try:
        backend = resolve_backend(args.backend)
    except ValueError as err:
        print(f"invalid backend configuration: {err}", file=sys.stderr)
        return ExitCode.IO_ERROR
    if args.simulate_device:
        return _export_device_simulation(
            args.wav, args.simulate_device, args.sim_out, backend=backend
        )
    try:
        report = analyze(
            args.wav,
            check_devices=args.device_check,
            target=args.target,
            backend=backend,
        )
    except READ_ERRORS as err:
        print(f"analysis failed: {err}", file=sys.stderr)
        return ExitCode.IO_ERROR
    payload = json.dumps(asdict(report), indent=2)
    print(payload)
    if not args.json:
        _print_summary(report)
    if args.out:
        try:
            Path(args.out).write_text(payload + "\n", encoding="utf-8")
        except OSError as err:
            print(f"could not write report to {args.out}: {err}", file=sys.stderr)
            return ExitCode.IO_ERROR
    return ExitCode.OK if report.ok else ExitCode.DEFECTS


if __name__ == "__main__":
    sys.exit(main())
