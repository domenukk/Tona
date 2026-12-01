"""Tests for the BS.1770-gated programme level and the small-speaker crest window.

Quiet passages are legitimate musical dynamics. The gated programme level must
therefore reflect the loud material only, and the small-speaker crest must be
measured on the loudest section, so quiet intros and stray hits elsewhere in the
song do not change it.
"""

from __future__ import annotations

import math
import wave
from collections.abc import Iterable
from pathlib import Path

import analyze_audio
import numpy as np
import pytest
from analyze_audio import analyze, evaluate_device_translation
from audio_signal import LUFS_OFFSET_DB, approx_lufs, gated_programme_power
from device_translation import Device, TranslationTarget

SAMPLE_RATE = 44100
SECTION_SECONDS = 4.0
TONE_HZ = 440.0
LOUD_AMPLITUDE = 0.5
QUIET_ATTENUATION_DB = 20.0
POWER_TOLERANCE_DB = 0.1
CREST_TOLERANCE_DB = 0.5
SMALL_SPEAKERS = (Device.LAPTOP, Device.PHONE)

# Sections longer than the 8 s translation window, so the loudest window fits inside one.
LONG_SECTION_SECONDS = 10.0
INTRO_SECONDS = 8.0
# A -6 dB intro passes the BS.1770 relative gate (-10 LU), so a whole-song level counts it.
INTRO_ATTENUATION_DB = 6.0
BED_AMPLITUDE = 0.25
HIT_HZ = 2000.0
HIT_AMPLITUDE = 0.35
HIT_DECAY_SECONDS = 0.002
HIT_LENGTH_SECONDS = 0.02
HIT_PERIOD_SECONDS = 0.5
HIT_OFFSET_SECONDS = 0.25
STRAY_HIT_AMPLITUDE = 0.95


def _sine(amplitude: float, seconds: float) -> np.ndarray:
    time = np.arange(int(SAMPLE_RATE * seconds)) / SAMPLE_RATE
    return amplitude * np.sin(2.0 * math.pi * TONE_HZ * time)


def _attenuate(amplitude: float, attenuation_db: float) -> float:
    return amplitude * 10 ** (-attenuation_db / 20.0)


def _quiet_amplitude() -> float:
    return _attenuate(LOUD_AMPLITUDE, QUIET_ATTENUATION_DB)


def _power_db(power: float) -> float:
    return 10.0 * math.log10(power)


def _hit() -> np.ndarray:
    """One sharp transient: a 2 kHz burst with a 2 ms exponential decay."""
    time = np.arange(int(SAMPLE_RATE * HIT_LENGTH_SECONDS)) / SAMPLE_RATE
    return np.exp(-time / HIT_DECAY_SECONDS) * np.sin(2.0 * math.pi * HIT_HZ * time)


def _with_hits(
    section: np.ndarray, amplitude: float, starts_seconds: Iterable[float]
) -> np.ndarray:
    hit = amplitude * _hit()
    out = section.copy()
    for start_seconds in starts_seconds:
        start = int(SAMPLE_RATE * start_seconds)
        out[start : start + hit.size] += hit
    return out


def _loud_section_with_hits() -> np.ndarray:
    """A steady tone bed with a sharp hit every half second (a drum-like loud section)."""
    hit_starts = np.arange(HIT_OFFSET_SECONDS, LONG_SECTION_SECONDS, HIT_PERIOD_SECONDS)
    return _with_hits(
        _sine(BED_AMPLITUDE, LONG_SECTION_SECONDS), HIT_AMPLITUDE, hit_starts
    )


def _device_crest(mono: np.ndarray, device: Device) -> float:
    report = evaluate_device_translation(
        [mono, mono],
        SAMPLE_RATE,
        approx_lufs(mono, SAMPLE_RATE),
        TranslationTarget.AUTO,
    )
    return next(d for d in report.devices if d.device == device).crest_factor_db


def test_steady_tone_power_matches_sine_power() -> None:
    tone = _sine(LOUD_AMPLITUDE, SECTION_SECONDS).tolist()
    expected_db = _power_db(LOUD_AMPLITUDE**2 / 2.0)
    assert _power_db(gated_programme_power(tone, SAMPLE_RATE)) == pytest.approx(
        expected_db, abs=POWER_TOLERANCE_DB
    )


def test_quiet_section_is_excluded_by_relative_gate() -> None:
    loud = _sine(LOUD_AMPLITUDE, SECTION_SECONDS)
    quiet = _sine(_quiet_amplitude(), SECTION_SECONDS)
    loud_only = gated_programme_power(loud.tolist(), SAMPLE_RATE)
    with_hush = gated_programme_power(
        np.concatenate([loud, quiet]).tolist(), SAMPLE_RATE
    )
    assert _power_db(with_hush) == pytest.approx(
        _power_db(loud_only), abs=POWER_TOLERANCE_DB
    )


def test_silence_has_no_programme_level() -> None:
    silence = [0.0] * int(SAMPLE_RATE * SECTION_SECONDS)
    assert gated_programme_power(silence, SAMPLE_RATE) == 0.0
    assert approx_lufs(silence, SAMPLE_RATE) == -math.inf


def test_lufs_uses_gated_power_with_offset() -> None:
    tone = _sine(LOUD_AMPLITUDE, SECTION_SECONDS).tolist()
    expected = LUFS_OFFSET_DB + _power_db(gated_programme_power(tone, SAMPLE_RATE))
    assert approx_lufs(tone, SAMPLE_RATE) == pytest.approx(expected)


def test_quiet_section_does_not_inflate_small_speaker_crest() -> None:
    loud = _sine(LOUD_AMPLITUDE, SECTION_SECONDS)
    quiet = _sine(_quiet_amplitude(), SECTION_SECONDS)
    loud_crest = _device_crest(loud, Device.LAPTOP)
    dynamic_crest = _device_crest(np.concatenate([loud, quiet]), Device.LAPTOP)
    assert dynamic_crest == pytest.approx(loud_crest, abs=CREST_TOLERANCE_DB)


@pytest.mark.parametrize("device", SMALL_SPEAKERS)
def test_quiet_intro_keeps_crest_of_loud_section(device: Device) -> None:
    loud = _loud_section_with_hits()
    intro = _sine(_attenuate(BED_AMPLITUDE, INTRO_ATTENUATION_DB), INTRO_SECONDS)
    song_crest = _device_crest(np.concatenate([intro, loud]), device)
    assert song_crest == pytest.approx(
        _device_crest(loud, device), abs=CREST_TOLERANCE_DB
    )


@pytest.mark.parametrize("device", SMALL_SPEAKERS)
def test_hit_outside_loudest_window_does_not_raise_crest(device: Device) -> None:
    quiet = _sine(_attenuate(BED_AMPLITUDE, QUIET_ATTENUATION_DB), LONG_SECTION_SECONDS)
    stray = _with_hits(quiet, STRAY_HIT_AMPLITUDE, [LONG_SECTION_SECONDS / 2.0])
    loud = _loud_section_with_hits()
    clean_crest = _device_crest(np.concatenate([quiet, loud]), device)
    stray_crest = _device_crest(np.concatenate([stray, loud]), device)
    assert stray_crest == pytest.approx(clean_crest, abs=CREST_TOLERANCE_DB)


PCM24_SAMPLE_RATE = 48_000
PCM24_FULL_SCALE = 8_388_607.0
PCM24_AMPLITUDE = 0.5
PCM24_DURATION_SECONDS = 1.0
PCM24_WIDTH_BYTES = 3
PCM24_PEAK_DBFS_EXPECTED = 20.0 * math.log10(PCM24_AMPLITUDE)


def _write_stereo_pcm24_wav(path: Path) -> None:
    frames = int(PCM24_SAMPLE_RATE * PCM24_DURATION_SECONDS)
    payload = bytearray()
    for idx in range(frames):
        sample = PCM24_AMPLITUDE * math.sin(
            2.0 * math.pi * TONE_HZ * idx / PCM24_SAMPLE_RATE
        )
        quantized = int(round(sample * PCM24_FULL_SCALE))
        packed = quantized.to_bytes(4, byteorder="little", signed=True)[:3]
        payload.extend(packed)
        payload.extend(packed)
    with wave.open(str(path), "wb") as wav_out:
        wav_out.setnchannels(2)
        wav_out.setsampwidth(PCM24_WIDTH_BYTES)
        wav_out.setframerate(PCM24_SAMPLE_RATE)
        wav_out.writeframes(bytes(payload))


@pytest.mark.parametrize("use_scipy", [True, False])
def test_analyze_wav_decodes_24bit_pcm_stereo(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, use_scipy: bool
) -> None:
    wav_path = tmp_path / "hidef_24bit.wav"
    _write_stereo_pcm24_wav(wav_path)
    monkeypatch.setattr(analyze_audio, "HAS_SCIPY", use_scipy)
    report = analyze(str(wav_path))
    assert report.ok, f"Expected clean 24-bit report, got defects={report.defects}"
    assert report.sample_rate == PCM24_SAMPLE_RATE
    assert report.channels == 2
    assert report.peak_dbfs == pytest.approx(PCM24_PEAK_DBFS_EXPECTED, abs=0.05)
