"""Adversarial DSP, loudness, hard-clip, staging, and CLI regression tests for `listen_critic`."""

from __future__ import annotations

import json
import subprocess
import wave
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Final

import listen_critic_dsp as dsp_mod
import listen_critic_schema as sc
import numpy as np
import pytest
from audio_signal import NO_SIGNAL_DBFS, approx_lufs, peak_magnitude, rms, to_dbfs
from listen_critic import CliBackend, Session, ab_command, build_parser, main
from listen_critic_dsp import (
    PcmAudio,
    collect_contradicted_breaks,
    decode_pcm,
    ground_issues_with_dsp,
    hard_clipped_copy,
    is_low_end_deficiency,
    loudness_match_pair,
    measure_dsp_grounding,
    read_wav_pcm,
    stage_clip,
    synthesize_hard_clip,
    write_wav_pcm,
)
from listen_critic_schema import (
    COMPACT_WAV_CHANNELS,
    COMPACT_WAV_ENCODE_ARGS,
    COMPACT_WAV_RATE_HZ,
    CONTROL_HARDCLIP_STEM,
    CONTROL_IDENTICAL_STEM,
    DEFAULT_MATCH_LUFS,
    FFMPEG_BASE_ARGV,
    MAX_MATCH_DELTA_DB,
    MP3_ENCODE_ARGS,
    PEAK_CEILING,
    WAV_ENCODE_ARGS,
    AbOptions,
    AnswerKey,
    Aspect,
    Choice,
    ClipWindow,
    Command,
    ControlMode,
    CriticError,
    DspGrounding,
    Element,
    ExitCode,
    GenreTrial,
    Issue,
    Rest,
    SchemaMode,
)

TEST_MODEL: Final = "models/synthetic-alpha"
CLI_BIN: Final = "/bin/fake-critic-cli"
SAMPLE_RATE: Final = 44100
DURATION_S: Final = 2.0


def _sine(
    freq_hz: float, amp: float, duration_s: float = DURATION_S, rate: int = SAMPLE_RATE
) -> np.ndarray:
    t = np.arange(int(rate * duration_s), dtype=np.float64) / rate
    return amp * np.sin(2.0 * np.pi * freq_hz * t)


def _amp_from_dbfs(dbfs: float) -> float:
    return float(10.0 ** (dbfs / 20.0))


def _write_stereo_wav(path: Path, mono: np.ndarray, rate: int = SAMPLE_RATE) -> Path:
    write_wav_pcm(path, PcmAudio((mono, mono * 0.98), rate))
    return path


def _encode_mp3(wav_path: Path, mp3_path: Path) -> Path:
    subprocess.run(
        [*FFMPEG_BASE_ARGV, "-i", str(wav_path), *MP3_ENCODE_ARGS, str(mp3_path)],
        check=True,
    )
    return mp3_path


def _pink_noise(samples: int, seed: int = 7) -> np.ndarray:
    rng = np.random.default_rng(seed)
    white = rng.standard_normal(samples)
    spec = np.fft.rfft(white)
    freqs = np.fft.rfftfreq(samples, d=1.0 / SAMPLE_RATE)
    scale = np.zeros_like(freqs)
    scale[1:] = 1.0 / np.sqrt(freqs[1:])
    pink = np.fft.irfft(spec * scale, n=samples)
    return np.asarray(pink / np.max(np.abs(pink)), dtype=np.float64)


def _harmonic_ratio_h3_h1(
    mono: np.ndarray, fundamental_hz: float, rate: int = SAMPLE_RATE
) -> float:
    windowed = mono * np.hanning(mono.size)
    spec = np.abs(np.fft.rfft(windowed))
    freqs = np.fft.rfftfreq(mono.size, d=1.0 / rate)
    bw_hz = max(4.0, 1.5 * rate / mono.size)
    h1 = float(np.max(spec[np.abs(freqs - fundamental_hz) <= bw_hz]))
    h3 = float(np.max(spec[np.abs(freqs - 3.0 * fundamental_hz) <= bw_hz]))
    return h3 / h1 if h1 > 0.0 else 0.0


def _envelope(payload: Mapping[str, object], *, fenced: bool = False) -> str:
    raw = json.dumps(payload)
    text = f"```json\n{raw}\n```" if fenced else raw
    return json.dumps(
        {
            Rest.MODEL_VERSION: TEST_MODEL,
            Rest.CANDIDATES: [
                {
                    Rest.FINISH_REASON: sc.FINISH_REASON_STOP,
                    Rest.CONTENT: {Rest.PARTS: [{Rest.TEXT: text}]},
                }
            ],
        }
    )


def _strong_low_dsp() -> DspGrounding:
    return DspGrounding(
        approx_lufs=-15.5,
        peak_dbfs=-2.0,
        low_end_energy_share=0.46,
        top_end_energy_share=0.11,
        sub_63hz_rel_1khz_db=4.8,
        bass_125hz_rel_1khz_db=3.1,
        high_8khz_rel_1khz_db=-3.5,
        strong_low_end=True,
        strong_top_end=True,
    )


# ── Blocker 1: Quantization-floor & sidelobe octave-band ratio false positives ──


def test_measure_dsp_grounding_rejects_quantization_floor_counterexamples(
    tmp_path: Path,
) -> None:
    # (a) Pure 60 Hz sine (both float64 PCM and 16-bit quantized WAV): strong low, NO top.
    pure_60 = _sine(60.0, 0.30)
    wav_60 = _write_stereo_wav(tmp_path / "pure_60.wav", pure_60)
    for label, pcm in (
        ("f64", PcmAudio((pure_60,), SAMPLE_RATE)),
        ("s16", read_wav_pcm(wav_60)),
    ):
        dsp = measure_dsp_grounding(pcm)
        assert dsp.strong_low_end is True, label
        assert dsp.strong_top_end is False, label
        assert dsp.low_end_energy_share > 0.99, label
        assert dsp.top_end_energy_share < 1e-4, label
        assert dsp.sub_63hz_rel_1khz_db is None, label
        assert dsp.bass_125hz_rel_1khz_db is None, label
        assert dsp.high_8khz_rel_1khz_db is None, label

    # (b) Pure 220 Hz sine (both exact, off-bin 220.37 Hz, and 16-bit WAV): neither low nor top.
    for freq_hz in (220.0, 220.37):
        pure_220 = _sine(freq_hz, 0.30)
        wav_220 = _write_stereo_wav(tmp_path / f"pure_{freq_hz}.wav", pure_220)
        for pcm in (PcmAudio((pure_220,), SAMPLE_RATE), read_wav_pcm(wav_220)):
            dsp = measure_dsp_grounding(pcm)
            assert dsp.strong_low_end is False
            assert dsp.strong_top_end is False
            assert dsp.sub_63hz_rel_1khz_db is None
            assert dsp.bass_125hz_rel_1khz_db is None
            assert dsp.high_8khz_rel_1khz_db is None

    # (c) 3,000 Hz high-passed mix + -80 dBFS 63 Hz hum (broadband noise AND multi-tone):
    #     63 Hz hum is far below programme level even though 1 kHz is attenuated even lower.
    n = int(SAMPLE_RATE * DURATION_S)
    raw_pink = 0.35 * _pink_noise(n)
    hp_freqs = np.fft.rfftfreq(n, d=1.0 / SAMPLE_RATE)
    with np.errstate(divide="ignore", invalid="ignore"):
        hp_gain = np.where(
            hp_freqs > 0.0,
            1.0 / np.sqrt(1.0 + (3000.0 / np.maximum(hp_freqs, 1e-9)) ** 8),
            0.0,
        )
    hp_noise = np.asarray(
        np.fft.irfft(np.fft.rfft(raw_pink) * hp_gain, n=n), dtype=np.float64
    )
    hp_noise = hp_noise / max(float(np.max(np.abs(hp_noise))), 1e-9) * 0.45
    hum_63 = _sine(63.0, _amp_from_dbfs(-80.0))
    hp_mix = hp_noise + hum_63
    hp_tones = (
        _sine(3400.0, 0.20)
        + _sine(5200.0, 0.16)
        + _sine(8200.0, 0.14)
        + _sine(12000.0, 0.10)
        + hum_63
    )
    for idx, sig_c in enumerate((hp_mix, hp_tones)):
        wav_c = _write_stereo_wav(tmp_path / f"hp3k_{idx}.wav", sig_c)
        for pcm in (PcmAudio((sig_c,), SAMPLE_RATE), read_wav_pcm(wav_c)):
            dsp = measure_dsp_grounding(pcm)
            assert dsp.strong_low_end is False
            assert dsp.strong_top_end is True
            assert dsp.sub_63hz_rel_1khz_db is None

    # (d) 8 kHz hi-hat (both continuous and percussive 8th-note bursts) + -72 dBFS 60 Hz hum.
    hum_60 = _sine(60.0, _amp_from_dbfs(-72.0))
    hat_steady = _sine(8000.0, 0.22) + hum_60
    t = np.arange(n, dtype=np.float64) / SAMPLE_RATE
    step_phase = np.mod(t, 0.25)
    hat_env = np.exp(-step_phase / 0.018)
    rng = np.random.default_rng(19)
    with np.errstate(divide="ignore", invalid="ignore"):
        bp_hp = np.where(
            hp_freqs > 0.0,
            1.0 / np.sqrt(1.0 + (6500.0 / np.maximum(hp_freqs, 1e-9)) ** 8),
            0.0,
        )
        bp_lp = 1.0 / np.sqrt(1.0 + (hp_freqs / 12000.0) ** 8)
    hat_noise = np.asarray(
        np.fft.irfft(np.fft.rfft(rng.standard_normal(n)) * (bp_hp * bp_lp), n=n),
        dtype=np.float64,
    )
    hat_noise = hat_noise / max(float(np.max(np.abs(hat_noise))), 1e-9) * 0.45
    hat_bursts = hat_noise * hat_env + hum_60
    hat_quiet = _sine(8000.0, _amp_from_dbfs(-38.0)) + hum_60
    for idx, sig_d in enumerate((hat_steady, hat_bursts, hat_quiet)):
        wav_d = _write_stereo_wav(tmp_path / f"hat_{idx}.wav", sig_d)
        for pcm in (PcmAudio((sig_d,), SAMPLE_RATE), read_wav_pcm(wav_d)):
            dsp = measure_dsp_grounding(pcm)
            assert dsp.strong_low_end is False
            assert dsp.strong_top_end is True
            assert dsp.sub_63hz_rel_1khz_db is None


def test_measure_dsp_grounding_preserves_true_low_and_top_end_and_share_floor(
    tmp_path: Path,
) -> None:
    # Branch A: low_share >= 0.30 (125 Hz bass + 1 kHz mid, no 63 Hz tone -> b63=None, b125>0).
    share_wav = _write_stereo_wav(
        tmp_path / "share.wav", _sine(125.0, 0.30) + _sine(1000.0, 0.25)
    )
    dsp_share = measure_dsp_grounding(read_wav_pcm(share_wav))
    assert dsp_share.low_end_energy_share >= dsp_mod.STRONG_LOW_END_SHARE
    assert dsp_share.sub_63hz_rel_1khz_db is None
    assert (
        dsp_share.bass_125hz_rel_1khz_db is not None
        and dsp_share.bass_125hz_rel_1khz_db > 0.5
    )
    assert dsp_share.high_8khz_rel_1khz_db is None
    assert dsp_share.strong_low_end is True
    assert dsp_share.strong_top_end is False

    # Branch A with audible quiet 63 Hz sub (< 1 kHz): b63 reported (< 0 dB), still strong low.
    warm_bass = _sine(63.0, 0.06) + _sine(125.0, 0.30) + _sine(1000.0, 0.25)
    dsp_warm = measure_dsp_grounding(PcmAudio((warm_bass,), SAMPLE_RATE))
    assert (
        dsp_warm.sub_63hz_rel_1khz_db is not None
        and dsp_warm.sub_63hz_rel_1khz_db < -6.0
    )
    assert dsp_warm.strong_low_end is True
    assert dsp_warm.strong_top_end is False

    # Branch B: audible 63 Hz >= +2 dB re audible 1 kHz with 0.08 <= low_share < 0.30.
    oct_mix = (
        _sine(63.0, 0.16)
        + _sine(1000.0, 0.08)
        + _sine(2500.0, 0.32)
        + _sine(6500.0, 0.28)
    )
    dsp_oct = measure_dsp_grounding(
        read_wav_pcm(_write_stereo_wav(tmp_path / "oct.wav", oct_mix))
    )
    assert 0.08 <= dsp_oct.low_end_energy_share < dsp_mod.STRONG_LOW_END_SHARE
    assert (
        dsp_oct.sub_63hz_rel_1khz_db is not None and dsp_oct.sub_63hz_rel_1khz_db >= 2.0
    )
    assert dsp_oct.strong_low_end is True
    assert dsp_oct.strong_top_end is True

    # Broadband-share guard: 63 Hz & 1 kHz barely above -36 dB floor with b63=+4 dB, but
    # dominated by a 3.5 kHz lead (low_share ~ 0.002 << MIN_ACTIVE_LOW_SHARE) -> NOT strong low.
    micro_sub = _sine(63.0, 0.015) + _sine(1000.0, 0.009) + _sine(3500.0, 0.35)
    dsp_micro = measure_dsp_grounding(PcmAudio((micro_sub,), SAMPLE_RATE))
    assert dsp_micro.low_end_energy_share < dsp_mod.MIN_ACTIVE_LOW_SHARE
    assert dsp_micro.strong_low_end is False
    assert dsp_micro.strong_top_end is False

    # Same guard for top-end: 60 Hz sub + tiny 1 kHz & 8 kHz bleed (top_share << 0.005).
    micro_top = _sine(60.0, 0.35) + _sine(1000.0, 0.012) + _sine(8000.0, 0.010)
    dsp_micro_top = measure_dsp_grounding(PcmAudio((micro_top,), SAMPLE_RATE))
    assert dsp_micro_top.top_end_energy_share < dsp_mod.MIN_ACTIVE_TOP_SHARE
    assert dsp_micro_top.strong_low_end is True
    assert dsp_micro_top.strong_top_end is False

    # Sub-gate silence yields NO_SIGNAL_DBFS and None octave ratios.
    dsp_silent = measure_dsp_grounding(
        PcmAudio((np.zeros(4096, dtype=np.float64),), SAMPLE_RATE)
    )
    assert dsp_silent.approx_lufs == NO_SIGNAL_DBFS
    assert dsp_silent.sub_63hz_rel_1khz_db is None
    assert dsp_silent.strong_low_end is False and dsp_silent.strong_top_end is False


# ── Blocker 2: Tight low-end absence matching + Element.FULL_MIX coverage ──


@pytest.mark.parametrize(
    ("element", "problem"),
    [
        # All non-level intermediate/head nouns that must NEVER be marked contradicted:
        (Element.BASS, "No sidechain ducking between kick and bass"),
        (Element.SUB, "No sub-bass sidechain or sub-bass separation"),
        (Element.KICK, "Lacks separation between kick and sub-bass"),
        (Element.BASS, "Bassline lacks melodic variation across the loop"),
        (Element.BASS, "Lacks variation in the bass pattern"),
        (Element.BASS, "No movement in the sub-bass"),
        (Element.BASS, "Bass lacks definition and articulation in fast notes"),
        (Element.SUB, "Missing low-end definition and clarity"),
        (Element.KICK, "Kick lacks top-end click and beater snap"),
        (Element.KICK, "Weak snap on the kick"),
        (Element.KICK, "Kick is missing snap and click"),
        (Element.KICK, "Missing attack transient on the kick"),
        (Element.KICK, "No kick click or transient attack"),
        (Element.BASS, "Bass is lacking melodic variation"),
        (Element.BASS, "Weak sub-bass translation in the upper harmonics"),
        (Element.BASS, "Bass feels weak due to no grit"),
        (Element.BASS, "Bass lacks upper-harmonic grit and buzz"),
        (Element.BASS, "Needs more grit on the bassline"),
        (Element.KICK, "No swing or groove in the kick and bass"),
        (Element.BASS, "Lacks groove in the bassline"),
        (Element.BASS, "No filtering or filter modulation on the bass"),
        (Element.BASS, "Weak melody over the bass"),
        (Element.BASS, "Missing high-end presence on the bass"),
        (Element.SUB, "Sub-bass lacks upper-harmonic translation on small speakers"),
        (Element.KICK, "No top-end punch on the kick"),
        (Element.BASS, "Bass is muddy and boomy"),
        (Element.SUB, "Without clarity, sub-bass dominates the mix"),
        (Element.BASS, "Overpowering bass buries the weak lead"),
        (Element.KICK, "Boomy bass makes the kick feel weak"),
        (Element.KICK, "Kick is buried under the muddy bass"),
        (Element.BASS, "Bass sounds thin in the upper mids"),
        (Element.KICK, "Kick is weak around 3 kHz"),
        # FULL_MIX non-low-end claims must stay untouched:
        (Element.FULL_MIX, "Weak melody over the bass"),
        (Element.FULL_MIX, "Lacks stereo separation"),
        (Element.FULL_MIX, "No sidechain pumping between kick and bass"),
        (Element.FULL_MIX, "Lacks separation between kick and sub-bass"),
        (Element.FULL_MIX, "Thin vocal and hollow snare body"),
        (Element.FULL_MIX, "Mix lacks punch in the snare and warmth in the pads"),
        (Element.FULL_MIX, "Muddy low-end dominates the full mix"),
        (Element.FULL_MIX, "Overpowering boomy sub-bass leaves no headroom"),
        (Element.FULL_MIX, "Track has no kick drum, only a sustained sub-bass drone"),
        # Non-low elements never trigger low-end contradiction:
        (Element.LEAD, "Thin lead, lacks sub-bass"),
        (Element.VOCALS, "Hollow vocal, missing body and weight"),
        (Element.SNARE_CLAP, "Weak snare, lacks body and punch"),
        (Element.ARRANGEMENT, "No bass in the opening 4 bars"),
    ],
)
def test_ground_issues_rejects_all_non_level_and_full_mix_false_positives(
    element: Element, problem: str
) -> None:
    dsp = _strong_low_dsp()
    assert is_low_end_deficiency(problem, element) is False
    grounded = ground_issues_with_dsp([Issue(1.0, element, problem)], dsp)
    assert grounded[0].dsp_contradicted is False
    assert grounded[0].dsp_note is None


@pytest.mark.parametrize(
    ("element", "problem"),
    [
        # Direct element low-end absence/weakness claims:
        (Element.SUB, "Missing sub-bass weight"),
        (Element.SUB, "Inaudible sub"),
        (Element.SUB, "Sub-bass is completely absent"),
        (Element.SUB, "Zero sub-bass presence"),
        (Element.SUB, "Sub is nonexistent and rolled off below 80 Hz"),
        (Element.SUB, "Sub-bass is buried in the mix"),
        (Element.SUB, "Sub-bass cannot be heard"),
        (Element.BASS, "Lacks low-end foundation"),
        (Element.BASS, "No bass weight or body"),
        (Element.BASS, "Weak, thin bass with no bottom end"),
        (Element.BASS, "Hollow bass lacking depth and energy"),
        (Element.BASS, "Bass level is too quiet"),
        (Element.BASS, "Bass is missing and barely audible"),
        (Element.KICK, "No kick low-end thump"),
        (Element.KICK, "Kick lacks weight and sub"),
        (Element.KICK, "Missing kick punch and body"),
        (Element.KICK, "Kick feels thin and hollow"),
        # FULL_MIX explicit low-end / sub-bass / bass-weight absence claims:
        (Element.FULL_MIX, "Mix has no sub-bass or low-end foundation"),
        (Element.FULL_MIX, "Missing sub-bass in the mix"),
        (Element.FULL_MIX, "Inaudible low-end and weak bottom end"),
        (Element.FULL_MIX, "Mix lacks low frequencies"),
        (Element.FULL_MIX, "Lacks bass weight and foundation"),
        (Element.FULL_MIX, "Low end is rolled off and absent"),
        (Element.FULL_MIX, "Sub-bass is inaudible and buried"),
        (Element.FULL_MIX, "Mix feels thin in the low-end"),
        (Element.FULL_MIX, "Complete lack of sub-bass energy"),
        (Element.FULL_MIX, "Mix doesn't have any low end"),
    ],
)
def test_ground_issues_flags_true_low_end_and_full_mix_deficiencies(
    element: Element, problem: str
) -> None:
    dsp = _strong_low_dsp()
    assert is_low_end_deficiency(problem, element) is True
    grounded = ground_issues_with_dsp([Issue(1.2, element, problem)], dsp)
    assert grounded[0].dsp_contradicted is True
    assert grounded[0].dsp_note is not None
    assert "contradicted by DSP" in grounded[0].dsp_note


def test_collect_contradicted_breaks_filters_precisely() -> None:
    breaks = (
        "no sidechain ducking between kick and bass",
        "lacks separation between kick and sub-bass",
        "bassline lacks melodic variation and swing",
        "kick lacks crisp top-end click and attack transient",
        "bass lacks upper-harmonic grit and filtering movement",
        "weak melody over the bass",
        "muddy boomy bass dominates the mix",
        "missing sub-bass weight",
        "the mix has no low-end foundation",
        "sub-bass is inaudible",
    )
    trial = GenreTrial("4/4 groove", False, "tech house", breaks, ("fix hats",), 5)
    flagged = collect_contradicted_breaks([trial], _strong_low_dsp())
    assert len(flagged) == 3
    assert any(item.startswith("missing sub-bass weight [") for item in flagged)
    assert any(
        item.startswith("the mix has no low-end foundation [") for item in flagged
    )
    assert any(item.startswith("sub-bass is inaudible [") for item in flagged)


def test_clause_negation_subject_noun_masking_and_freq_guards() -> None:
    """R2-B1: exhaustive false-positive and true-positive coverage across all categories."""
    dsp = _strong_low_dsp()
    negated_false = [
        "Not lacking bass",
        "Not lacking bass; the hats clip",
        "Doesn't lack bass weight, instead the groove is stiff",
        "Does not lack sub-bass or low-end foundation",
        "Not missing sub-bass, though the lead is dry",
        "Not weak in the low end, while the vocal clips",
        "Not thin in the low-end, whereas the snare sounds boxy",
        "Doesn't have weak bass",
        "Doesn't have thin low-end",
        "Doesn't have hollow bass",
        "Isn't missing bass weight",
        "Isn't lacking sub-bass",
        "Isn't weak in the low end",
        "Isn't thin in the low-end",
        "Bass isn't missing",
        "Sub-bass isn't lacking",
        "Low end isn't weak or thin",
        "No longer lacking sub-bass",
        "No longer missing bass weight",
        "Never lacks bass weight",
        "Neither the kick nor the bass is weak",
        "Neither thin bass nor missing sub-bass",
        "Not harsh, nor lacking bass weight",
        "Far from lacking bass weight",
        "Low end is anything but weak",
        "Needs clarity rather than more bass weight",
        "Rather than weak bass, the lead is piercing",
        "Instead of lacking sub-bass, the mix clips",
        "Without lacking bass weight",
        "Without weak low-end",
        "Not without sub-bass",
        "Hardly lacking bass weight",
        "Hardly weak bass",
        "Hardly thin in the low end",
        "Barely weak bass",
        "Barely thin low-end",
        "Barely lacking sub-bass",
        "Bass is hardly weak",
        "Stopped lacking low-end weight",
        "Avoids weak bass and thin low-end",
        "Avoid lacking sub-bass",
        "Free of weak bass",
        "Free from thin low-end",
        "No issue with bass weight",
        "No issues with lacking sub-bass",
        "No problem with low-end presence",
        "No problems about weak bass",
        "No complaint about sub-bass level",
        "No complaints with missing low end",
        "No lack of sub-bass",
        "Weak bass is not an issue",
        "Lack of sub-bass isn't the problem",
    ]
    for text in negated_false:
        for elem in (None, Element.FULL_MIX, Element.BASS, Element.SUB, Element.KICK):
            assert is_low_end_deficiency(text, elem) is False, (elem, text)

    instruments = (
        ("Snare", "Clap", "Rim", "Vocal", "Voice", "Pad", "Chords", "Keys"),
        ("Piano", "Rhodes", "Organ", "Lead", "Melody", "Guitar", "Strings"),
        ("Brass", "Horns", "Stab", "Hat", "Hi-hat", "Cymbal", "Ride", "Crash"),
        ("Arp", "Pluck", "Percussion", "Tom", "Shaker", "Riser", "FX"),
    )
    non_low_subjects = [
        *(f"{inst} has no low-end body" for row in instruments for inst in row),
        *(f"{inst} lacks low-end weight or sub" for row in instruments for inst in row),
        "Chords lack bass foundation",
        "Voice sounds thin in the low end",
        "No low-end body on the snare",
        "Missing low-end weight in the vocal",
        "Vocals - lacks low-end weight",
        "Pad — no sub-bass weight",
        "Chords; no low-end foundation",
        "Snare is bright; lacks low-end body",
    ]
    for text in non_low_subjects:
        assert is_low_end_deficiency(text, None) is False, text
        assert is_low_end_deficiency(text, Element.FULL_MIX) is False, text
        trial = GenreTrial("g", False, "x", (text,), (), 5)
        assert collect_contradicted_breaks([trial], dsp) == ()

    tail_rows = (
        ("riff", "lick", "ostinato", "motif", "phrase", "fill", "drop", "intro"),
        ("outro", "entry", "solo", "guitar solo", "glide", "slide", "portamento"),
        ("vibrato", "synth", "patch", "preset", "sound design", "drive", "saturation"),
        ("crunch", "pluck", "slap", "pop", "resonance", "squelch", "acid", "envelope"),
        ("cutoff", "layer", "snap", "transient", "click", "attack", "sidechain"),
        ("separation", "variation"),
    )
    tails = [t for row in tail_rows for t in row]
    non_level_masking_and_freq = [
        *(f"Missing bass {t}" for t in tails),
        *(f"Lacks sub-bass {t}" for t in tails),
        *(f"No kick {t}" for t in ("fill", "snap", "transient", "click", "attack")),
        *(
            f"Kick lacks punch and {t}"
            for t in ("transient", "snap", "click", "attack")
        ),
        "Kick lacks body, snap, and click",
        "No kick-to-bass separation",
        "Weak bass-to-kick glue",
        "Missing sub-to-mid balance",
        "Kick is drowned out by distorted sub-bass",
        "Kick is buried under massive 808 bass",
        "Sub-bass is masked by the loud kick",
        "Kick is hidden behind a wall of reverb",
        "Bass is swallowed by distorted guitars",
        "Sub-bass is overpowered by dense synths",
        "Kick is covered by wide pads",
        "Bass feels hollow around 250 Hz",
        "Bass sounds thin around 180 Hz",
        "Lacks bass weight at 150 Hz",
        "Weak kick around 400 Hz",
        "Bass feels thin in the low-mids",
        "Weak low mid body",
        "Hollow bass in the midrange",
        "Weak upper bass",
        "Thin high register on the bass",
        "Lacks sub presence at 2 kHz",
    ]
    for text in non_level_masking_and_freq:
        for elem in (None, Element.FULL_MIX, Element.BASS, Element.SUB, Element.KICK):
            assert is_low_end_deficiency(text, elem) is False, (elem, text)

    true_positives: tuple[tuple[Element | None, str], ...] = (
        (None, "Not bad overall, but lacking bass weight"),
        (Element.BASS, "Not bad overall, but lacking bass weight"),
        (Element.FULL_MIX, "Highs aren't harsh, though the sub-bass is missing"),
        (None, "Vocals sound clean; no sub-bass foundation"),
        (Element.FULL_MIX, "Snare hits hard, while the low end is completely absent"),
        (Element.FULL_MIX, "Chords are warm, whereas the bass lacks low-end weight"),
        (Element.FULL_MIX, "Mix isn't muddy. Sub-bass is inaudible."),
        (Element.FULL_MIX, "Doesn't clip, instead it lacks bass weight"),
        (Element.SUB, "Barely audible sub-bass"),
        (None, "Barely audible sub-bass"),
        (Element.BASS, "Barely any bass"),
        (None, "Barely any bass"),
        (Element.SUB, "Sub-bass is not audible"),
        (Element.FULL_MIX, "Not enough low end"),
        (Element.BASS, "Not enough bass weight"),
        (Element.FULL_MIX, "Does not have any sub-bass"),
        (Element.BASS, "Doesn't have enough bass weight"),
        (Element.FULL_MIX, "There isn't any low end"),
        (Element.SUB, "Cannot hear the sub-bass"),
        (Element.BASS, "Can't hear the bass"),
        (Element.FULL_MIX, "Can't hear the low end"),
        (Element.FULL_MIX, "No energy below 100 Hz"),
        (None, "No energy below 100 Hz"),
        (Element.SUB, "Missing 60 Hz sub"),
        (None, "Missing 60 Hz sub"),
        (Element.FULL_MIX, "Lacks 50 Hz sub-bass weight"),
        (Element.BASS, "Bass is weak around 60 Hz"),
        (Element.SUB, "Lacks sub frequencies"),
        (Element.KICK, "Kick lacks thump and rumble"),
        (Element.KICK, "No kick boom"),
        (Element.BASS, "Bass has no bottom"),
    )
    for elem, text in true_positives:
        assert is_low_end_deficiency(text, elem) is True, (elem, text)
        if elem is not None:
            tagged = ground_issues_with_dsp([Issue(1.0, elem, text)], dsp)[0]
            assert tagged.dsp_contradicted is True


# ── Blocker 3: `synthesize_hard_clip` -30 dBFS dead-zone elimination ──


@pytest.mark.parametrize(
    ("level_dbfs", "is_rms"),
    [
        (-3.0, False),
        (-18.0, False),
        (-18.0, True),
        (-27.0, False),
        (-30.0, False),
        (-30.0, True),
        (-30.16, False),
        (-30.16, True),
        (-45.0, False),
        (-45.0, True),
        (-60.0, False),
    ],
)
def test_synthesize_hard_clip_saturates_all_levels_including_minus_30_dbfs(
    level_dbfs: float, is_rms: bool
) -> None:
    amp = _amp_from_dbfs(level_dbfs) * (np.sqrt(2.0) if is_rms else 1.0)
    sig_in = _sine(220.0, amp, duration_s=1.5)
    pcm = PcmAudio((sig_in, sig_in * 0.97), SAMPLE_RATE)

    clipped, sat, delta_db = synthesize_hard_clip(pcm)
    assert sat >= dsp_mod.MIN_HARD_CLIP_SATURATED_RATIO
    assert delta_db <= 0.02
    assert peak_magnitude(list(clipped.channels)) <= PEAK_CEILING
    assert to_dbfs(rms(clipped.mono())) == pytest.approx(
        to_dbfs(rms(pcm.mono())), abs=0.02
    )
    assert _harmonic_ratio_h3_h1(clipped.mono(), 220.0) >= 0.20


def test_synthesize_hard_clip_handles_sparse_drums_and_peak_ceiling(
    tmp_path: Path,
) -> None:
    # Sparse decaying drum impulses (4 hits across 2.0 s, 20 ms decay): stepped drive clips >= 15%.
    n = int(SAMPLE_RATE * DURATION_S)
    t = np.arange(n, dtype=np.float64) / SAMPLE_RATE
    beat_t = np.mod(t, 0.5)
    sparse_drum = 0.75 * np.sin(2.0 * np.pi * 110.0 * beat_t) * np.exp(-beat_t / 0.020)
    clipped_drum, drum_sat, drum_delta = synthesize_hard_clip(
        PcmAudio((sparse_drum,), SAMPLE_RATE)
    )
    assert drum_sat >= dsp_mod.MIN_HARD_CLIP_SATURATED_RATIO
    assert drum_delta <= 0.02
    assert peak_magnitude(list(clipped_drum.channels)) <= PEAK_CEILING

    # Quiet -30.16 dBFS RMS WAV round-trip via hard_clipped_copy preserves heavy h3/h1 >= 0.20.
    quiet_wav = _write_stereo_wav(
        tmp_path / "quiet30.wav",
        _sine(220.0, _amp_from_dbfs(-30.16) * float(np.sqrt(2.0)), duration_s=1.5),
    )
    work = tmp_path / "work_hc"
    work.mkdir()
    backend = CliBackend(CLI_BIN, work, model=TEST_MODEL)
    staged = stage_clip(backend, quiet_wav, "clip")
    degraded_path, file_sat, file_delta = hard_clipped_copy(backend, staged)
    assert file_sat >= dsp_mod.MIN_HARD_CLIP_SATURATED_RATIO
    assert file_delta <= 0.02
    reloaded = read_wav_pcm(degraded_path)
    assert _harmonic_ratio_h3_h1(reloaded.mono(), 220.0) >= 0.20

    # Hard-gated drum bursts (94% exact zeros) saturate active bursts and respect PEAK_CEILING.
    gated = np.zeros(n, dtype=np.float64)
    burst = _sine(180.0, 0.95, duration_s=0.03)
    for start in (0, SAMPLE_RATE // 2, SAMPLE_RATE, (3 * SAMPLE_RATE) // 2):
        gated[start : start + burst.size] = burst
    clipped_gated, gated_sat, gated_delta = synthesize_hard_clip(
        PcmAudio((gated,), SAMPLE_RATE)
    )
    assert gated_sat > 0.05 and gated_delta <= 0.02
    assert peak_magnitude(list(clipped_gated.channels)) <= PEAK_CEILING
    assert _harmonic_ratio_h3_h1(clipped_gated.mono()[: burst.size], 180.0) >= 0.20

    # High-RMS peak-capped clip (0.95 DC + 0.05 sine) clamps output peak strictly to PEAK_CEILING.
    high_dc_sine = 0.95 + _sine(220.0, 0.05)
    capped, cap_sat, cap_delta = synthesize_hard_clip(
        PcmAudio((high_dc_sine,), SAMPLE_RATE)
    )
    assert cap_sat >= dsp_mod.MIN_HARD_CLIP_SATURATED_RATIO and cap_delta < 0.0
    assert peak_magnitude(list(capped.channels)) == pytest.approx(PEAK_CEILING)
    assert abs(float(np.mean(capped.mono()))) < 1e-6
    assert _harmonic_ratio_h3_h1(capped.mono(), 220.0) >= 0.25

    # R2-B2: DC-offset sines produce strong symmetric AC clipping (zero DC wipeout).
    dc_cases: tuple[tuple[str, tuple[np.ndarray, ...]], ...] = (
        ("0.15+0.15sin", (0.15 + _sine(220.0, 0.15),)),
        ("0.25+0.05sin", (0.25 + _sine(220.0, 0.05),)),
        ("-0.20+0.08sin", (-0.20 + _sine(220.0, 0.08),)),
        ("0.01+-45dBFS", (0.01 + _sine(220.0, _amp_from_dbfs(-45.0)),)),
        (
            "stereo_pm_dc",
            (0.20 + _sine(220.0, 0.08), -0.20 + _sine(220.0, 0.08)),
        ),
        (
            "stereo_antiphase_pm_dc",
            (0.20 + _sine(220.0, 0.08), -0.20 - _sine(220.0, 0.08)),
        ),
    )
    for label, chs in dc_cases:
        out_pcm, dc_sat, dc_delta = synthesize_hard_clip(PcmAudio(chs, SAMPLE_RATE))
        assert dc_sat >= dsp_mod.MIN_HARD_CLIP_SATURATED_RATIO, label
        assert abs(dc_delta) <= 0.02, label
        assert peak_magnitude(list(out_pcm.channels)) <= PEAK_CEILING, label
        for ch in out_pcm.channels:
            assert bool(np.all(np.isfinite(ch))), label
            assert abs(float(np.mean(ch))) < 1e-6, label
            assert _harmonic_ratio_h3_h1(ch, 220.0) >= 0.25, label

    # WAV round-trip on DC-offset quiet sine stays symmetrically hard-clipped after 16-bit encode.
    dc_wav = _write_stereo_wav(
        tmp_path / "dc_quiet.wav", 0.01 + _sine(220.0, _amp_from_dbfs(-45.0))
    )
    dc_degraded, _, _ = hard_clipped_copy(backend, stage_clip(backend, dc_wav, "dc"))
    dc_reload = read_wav_pcm(dc_degraded).mono()
    assert abs(float(np.mean(dc_reload))) < 5e-5
    assert _harmonic_ratio_h3_h1(dc_reload, 220.0) >= 0.25

    # Pure DC, impulses, flat-top pulses/squares, subnormal/sub-80dBFS, and non-finite all raise.
    dirac_1 = np.zeros(n, dtype=np.float64)
    dirac_1[0] = 0.9
    pulse_10_uni = np.concatenate([np.full(10, 0.8), np.zeros(n - 10)])
    pulse_10_bi = np.concatenate([np.full(5, 0.8), np.full(5, -0.8), np.zeros(n - 10)])
    square_wave = np.where(np.sin(2.0 * np.pi * 100.0 * t) >= 0.0, 0.5, -0.5)
    nan_sig = np.where(np.arange(n) == 10, np.nan, 0.2)
    for bad_chs in (
        (np.zeros(1024, dtype=np.float64),),
        (np.full(4096, 0.20, dtype=np.float64),),
        (np.full(4096, 0.25), np.full(4096, -0.25)),
        (dirac_1,),
        (pulse_10_uni,),
        (pulse_10_bi,),
        (square_wave,),
        (0.2 + 0.3 * np.sign(square_wave),),
        (_sine(220.0, 1e-160),),
        (_sine(220.0, _amp_from_dbfs(-85.0)),),
        (_sine(220.0, 1e200),),
        (nan_sig,),
    ):
        with pytest.raises(CriticError):
            synthesize_hard_clip(PcmAudio(bad_chs, SAMPLE_RATE))


# ── Blocker 4: `--no-response-schema` CLI flag across all 4 subcommands ──


def test_no_response_schema_flag_works_on_all_four_subcommands(tmp_path: Path) -> None:
    clip_a = _write_stereo_wav(tmp_path / "a.wav", _sine(220.0, 0.22))
    clip_b = _write_stereo_wav(tmp_path / "b.wav", _sine(330.0, 0.20))

    parser = build_parser()
    assert parser.parse_args(["describe", str(clip_a)]).schema_mode is SchemaMode.STRICT
    assert (
        parser.parse_args(["describe", "--no-response-schema", str(clip_a)]).schema_mode
        is SchemaMode.PROMPT
    )
    assert (
        parser.parse_args(
            ["describe", "--schema-mode", "prompt", str(clip_a)]
        ).schema_mode
        is SchemaMode.PROMPT
    )
    with pytest.raises(SystemExit) as conflict:
        parser.parse_args(
            ["describe", "--schema-mode", "strict", "--no-response-schema", str(clip_a)]
        )
    assert conflict.value.code == ExitCode.ERROR

    desc_ans = {
        AnswerKey.INSTRUMENTS: ["synth bass"],
        AnswerKey.ISSUES: [],
        AnswerKey.BORING: [],
        AnswerKey.STRONGEST: Element.BASS.value,
        AnswerKey.WEAKEST: Element.FX.value,
        AnswerKey.RATINGS: {a.value: 7 for a in Aspect},
        AnswerKey.SUMMARY: "Clean synth loop.",
    }
    inv_ans = {
        AnswerKey.INSTRUMENTS: ["synth bass"],
        AnswerKey.RHYTHM_GROOVE: "Steady pulse",
        AnswerKey.ISSUES: [],
        AnswerKey.SUMMARY: "Clean loop.",
    }
    genre_ans = {
        AnswerKey.HEARD: "Warm bass tone",
        AnswerKey.IS_GENRE: True,
        AnswerKey.SOUNDS_LIKE: "house",
        AnswerKey.BREAKS: [],
        AnswerKey.AUTHENTICITY: 8,
        AnswerKey.CHANGES: [],
    }

    cases: list[tuple[list[str], Mapping[str, object] | None, int]] = [
        (
            [
                Command.DESCRIBE.value,
                "--no-response-schema",
                "--trials",
                "1",
                str(clip_a),
            ],
            desc_ans,
            1,
        ),
        (
            [
                Command.INVENTORY.value,
                "--no-response-schema",
                "--trials",
                "1",
                str(clip_a),
            ],
            inv_ans,
            1,
        ),
        (
            [
                Command.GENRE.value,
                "--no-response-schema",
                "--genre",
                "house",
                "--trials",
                "1",
                str(clip_a),
            ],
            genre_ans,
            1,
        ),
        (
            [
                Command.AB.value,
                "--no-response-schema",
                "--trials-per-order",
                "1",
                str(clip_a),
                str(clip_b),
            ],
            None,
            6,
        ),
    ]
    for sub_argv, fixed_payload, expected_calls in cases:
        seen_reqs: list[dict[str, object]] = []

        def runner(
            argv: Sequence[str],
            payload: Mapping[str, object] | None = fixed_payload,
            sink: list[dict[str, object]] = seen_reqs,
        ) -> subprocess.CompletedProcess[str]:
            req = json.loads(
                Path(argv[argv.index("-request") + 1]).read_text(encoding="utf-8")
            )
            sink.append(req)
            if payload is not None:
                return subprocess.CompletedProcess(
                    list(argv), 0, _envelope(payload, fenced=True), ""
                )
            parts = req[Rest.CONTENTS][0][Rest.PARTS]
            p1, p2 = (
                Path(p[Rest.INLINE_DATA][Rest.DATA])
                for p in parts
                if Rest.INLINE_DATA in p
            )
            stems = {p1.stem, p2.stem}
            if CONTROL_IDENTICAL_STEM in stems:
                choice = Choice.NO_DIFFERENCE
            elif CONTROL_HARDCLIP_STEM in stems:
                choice = (
                    Choice.CLIP_2 if p1.stem == CONTROL_HARDCLIP_STEM else Choice.CLIP_1
                )
            else:
                choice = Choice.CLIP_1 if p1.stem.endswith("clip_a") else Choice.CLIP_2
            ab_ans = {
                AnswerKey.DIFFERENCE: "d",
                AnswerKey.CHOICE: choice.value,
                AnswerKey.REASON: "r",
            }
            return subprocess.CompletedProcess(
                list(argv), 0, _envelope(ab_ans, fenced=True), ""
            )

        full_argv = [
            sub_argv[0],
            "--cli",
            CLI_BIN,
            "--model",
            TEST_MODEL,
            *sub_argv[1:],
        ]
        assert main(full_argv, runner=runner, sleeper=lambda _: None) == ExitCode.OK
        assert len(seen_reqs) == expected_calls
        for req in seen_reqs:
            gen_cfg = req[Rest.GENERATION_CONFIG]
            assert isinstance(gen_cfg, dict)
            assert Rest.RESPONSE_SCHEMA not in gen_cfg
            assert Rest.RESPONSE_MIME_TYPE not in gen_cfg
            last_text = req[Rest.CONTENTS][0][Rest.PARTS][-1][Rest.TEXT]
            assert "Respond with ONLY a single valid JSON object" in last_text


# ── Blocker 5: Past-EOF `--window` & zero/sub-50ms clip rejection ──


def test_stage_clip_and_ab_reject_past_eof_windows_for_wav_and_mp3(
    tmp_path: Path,
) -> None:
    wav_long = _write_stereo_wav(
        tmp_path / "long.wav", _sine(220.0, 0.25, duration_s=3.0)
    )
    wav_short = _write_stereo_wav(
        tmp_path / "short.wav", _sine(330.0, 0.25, duration_s=1.0)
    )
    mp3_long = _encode_mp3(wav_long, tmp_path / "long.mp3")
    mp3_short = _encode_mp3(wav_short, tmp_path / "short.mp3")

    generate_calls: list[list[str]] = []

    def tracking_runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        if argv[0] == FFMPEG_BASE_ARGV[0]:
            return subprocess.run(
                list(argv), capture_output=True, text=True, check=False
            )
        generate_calls.append(list(argv))
        raise AssertionError(f"generate must never be called on empty window: {argv}")

    bad_cli_invocations = [
        # Both clips past EOF under --no-loudness-match --no-control (WAV & MP3):
        [
            Command.AB.value,
            "--no-loudness-match",
            "--no-control",
            "--window",
            "99:1",
            str(wav_short),
            str(wav_long),
        ],
        [
            Command.AB.value,
            "--no-loudness-match",
            "--no-control",
            "--window",
            "99:1",
            str(mp3_short),
            str(mp3_long),
        ],
        # clip_a valid (3.0 s) while clip_b (1.0 s) is shorter than window.start_s (2.0 s),
        # tested with --control ON and OFF across WAV and MP3:
        [
            Command.AB.value,
            "--no-loudness-match",
            "--window",
            "2:0.8",
            str(wav_long),
            str(wav_short),
        ],
        [
            Command.AB.value,
            "--no-loudness-match",
            "--no-control",
            "--window",
            "2:0.8",
            str(mp3_long),
            str(mp3_short),
        ],
        # Tail window leaves < MIN_STAGED_DURATION_S (0.02 s < 0.05 s):
        [
            Command.AB.value,
            "--no-loudness-match",
            "--no-control",
            "--window",
            "0.98:1",
            str(wav_short),
            str(wav_long),
        ],
        # Single-clip past-EOF on WAV & MP3:
        [Command.INVENTORY.value, "--window", "99:1", str(wav_short)],
        [Command.DESCRIBE.value, "--window", "99:1", str(mp3_short)],
    ]
    for args in bad_cli_invocations:
        argv = [args[0], "--cli", CLI_BIN, "--model", TEST_MODEL, *args[1:]]
        assert (
            main(argv, runner=tracking_runner, sleeper=lambda _: None) == ExitCode.ERROR
        ), args
    assert generate_calls == []

    # R2-B3: 0-frame, sub-50ms, 0-byte, corrupt, and past-EOF clips leave zero staged/decoded files.
    zero_wav = tmp_path / "zero.wav"
    with wave.open(str(zero_wav), "wb") as handle:
        handle.setnchannels(1)
        handle.setsampwidth(2)
        handle.setframerate(SAMPLE_RATE)
        handle.writeframes(b"")
    tiny_wav = _write_stereo_wav(
        tmp_path / "tiny.wav", _sine(440.0, 0.2, duration_s=0.01)
    )
    empty_wav = tmp_path / "empty.wav"
    empty_wav.write_bytes(b"")
    corrupt_wav = tmp_path / "corrupt.wav"
    corrupt_wav.write_bytes(b"RIFF\x10\x00\x00\x00WAVEjunkdata1234")
    corrupt_mp3 = tmp_path / "corrupt.mp3"
    corrupt_mp3.write_bytes(b"ID3\x03\x00\x00\x00\x00\x00\x04not_valid_mpeg_frames")
    work = tmp_path / "work_empty"
    work.mkdir()
    backend = CliBackend(
        CLI_BIN, work, tracking_runner, lambda _: None, TEST_MODEL
    )
    for bad_src in (zero_wav, tiny_wav, empty_wav, corrupt_wav, corrupt_mp3):
        with pytest.raises(CriticError):
            stage_clip(backend, bad_src, "slot")
        assert list(work.iterdir()) == [], bad_src.name
    for short_src in (wav_short, mp3_short, corrupt_wav, corrupt_mp3):
        with pytest.raises(CriticError):
            stage_clip(backend, short_src, "slot", window=ClipWindow(99.0, 1.0))
        assert list(work.iterdir()) == [], short_src.name


# ── Blocker 6 & MP3/loudness round-trip: DRY constants + silent/MP3 behavior ──


def test_mp3_loudness_match_silent_rejection_and_dry_constants(tmp_path: Path) -> None:
    expected_compact = (
        "-ar",
        f"{COMPACT_WAV_RATE_HZ}",
        "-ac",
        f"{COMPACT_WAV_CHANNELS}",
        *WAV_ENCODE_ARGS,
    )
    assert expected_compact == COMPACT_WAV_ENCODE_ARGS
    assert not hasattr(sc, "FFPROBE_DURATION_ARGV")

    mp3_a = _encode_mp3(
        _write_stereo_wav(tmp_path / "sa.wav", _sine(220.0, 0.08, duration_s=2.4)),
        tmp_path / "a.mp3",
    )
    mp3_b = _encode_mp3(
        _write_stereo_wav(tmp_path / "sb.wav", _sine(440.0, 0.42, duration_s=2.4)),
        tmp_path / "b.mp3",
    )
    work = tmp_path / "mp3_work"
    work.mkdir()
    backend = CliBackend(CLI_BIN, work, model=TEST_MODEL)
    matched = loudness_match_pair(
        backend,
        stage_clip(backend, mp3_a, "clip_a"),
        stage_clip(backend, mp3_b, "clip_b"),
    )
    assert matched.matched_lufs == pytest.approx(DEFAULT_MATCH_LUFS, abs=0.08)
    assert matched.gain_applied_a_db > 5.0 and matched.gain_applied_b_db < -4.0
    dec_a = decode_pcm(backend, matched.clip_a, "check_a")
    dec_b = decode_pcm(backend, matched.clip_b, "check_b")
    assert abs(
        approx_lufs(dec_a.mono(), dec_a.sample_rate)
        - approx_lufs(dec_b.mono(), dec_b.sample_rate)
    ) <= (MAX_MATCH_DELTA_DB + 0.05)

    silent = _write_stereo_wav(
        tmp_path / "silent.wav", np.zeros(SAMPLE_RATE, dtype=np.float64)
    )
    valid = _write_stereo_wav(tmp_path / "valid.wav", _sine(220.0, 0.25))

    def reject_cli(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        raise AssertionError(f"silent clip must fail before CLI call: {argv}")

    assert (
        main(
            [
                Command.AB.value,
                "--cli",
                CLI_BIN,
                "--model",
                TEST_MODEL,
                str(silent),
                str(valid),
            ],
            runner=reject_cli,
            sleeper=lambda _: None,
        )
        == ExitCode.ERROR
    )


def test_wav_loudness_matching_peak_ceiling_stepdown_and_opt_out(
    tmp_path: Path,
) -> None:
    quiet_a = _write_stereo_wav(
        tmp_path / "qa.wav", _sine(110.0, 0.075, duration_s=2.4)
    )
    loud_b = _write_stereo_wav(tmp_path / "lb.wav", _sine(220.0, 0.48, duration_s=2.4))
    work = tmp_path / "work_std"
    work.mkdir()
    be = CliBackend(CLI_BIN, work, model=TEST_MODEL)
    m = loudness_match_pair(
        be, stage_clip(be, quiet_a, "clip_a"), stage_clip(be, loud_b, "clip_b")
    )
    pa, pb = read_wav_pcm(m.clip_a), read_wav_pcm(m.clip_b)
    la, lb = (
        approx_lufs(pa.mono(), pa.sample_rate),
        approx_lufs(pb.mono(), pb.sample_rate),
    )
    assert la == pytest.approx(DEFAULT_MATCH_LUFS, abs=0.05)
    assert lb == pytest.approx(DEFAULT_MATCH_LUFS, abs=0.05)
    assert abs(la - lb) <= MAX_MATCH_DELTA_DB
    assert m.gain_applied_a_db > 5.0 and m.gain_applied_b_db < -5.0

    # High-crest spike steps both clips down symmetrically so neither exceeds PEAK_CEILING.
    spiky = _sine(180.0, 0.09, duration_s=2.4)
    spiky[1000:1020] = 0.92
    crest_a = tmp_path / "crest_a.wav"
    write_wav_pcm(crest_a, PcmAudio((spiky, spiky), SAMPLE_RATE))
    work_ceil = tmp_path / "work_ceil"
    work_ceil.mkdir()
    be_c = CliBackend(CLI_BIN, work_ceil, model=TEST_MODEL)
    cm = loudness_match_pair(
        be_c, stage_clip(be_c, crest_a, "clip_a"), stage_clip(be_c, loud_b, "clip_b")
    )
    oa, ob = read_wav_pcm(cm.clip_a), read_wav_pcm(cm.clip_b)
    assert peak_magnitude(list(oa.channels)) == pytest.approx(PEAK_CEILING, abs=0.01)
    assert peak_magnitude(list(oa.channels)) <= PEAK_CEILING
    assert peak_magnitude(list(ob.channels)) <= PEAK_CEILING
    cla, clb = (
        approx_lufs(oa.mono(), oa.sample_rate),
        approx_lufs(ob.mono(), ob.sample_rate),
    )
    assert cla < DEFAULT_MATCH_LUFS - 2.0 and abs(cla - clb) <= MAX_MATCH_DELTA_DB

    def tie_runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        ans = {
            AnswerKey.DIFFERENCE: "none",
            AnswerKey.CHOICE: Choice.NO_DIFFERENCE.value,
            AnswerKey.REASON: "same",
        }
        return subprocess.CompletedProcess(list(argv), 0, _envelope(ans), "")

    work_opt = tmp_path / "work_opt"
    work_opt.mkdir()
    rep = ab_command(
        Session(CliBackend(CLI_BIN, work_opt, tie_runner, model=TEST_MODEL), 1),
        quiet_a,
        loud_b,
        AbOptions(trials_per_order=1, control=ControlMode.OFF, loudness_match=False),
    )
    assert rep.loudness_matched is False and rep.matched_lufs is None
    assert (rep.gain_applied_a_db, rep.gain_applied_b_db) == (0.0, 0.0)
