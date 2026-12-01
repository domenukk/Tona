"""Staging, BS.1770 loudness matching, hard-clip controls, and DSP grounding for `listen_critic`."""

from __future__ import annotations

import dataclasses
import math
import re
import shutil
import struct
import tempfile
import wave
from collections.abc import Sequence
from pathlib import Path
from typing import Final, Protocol

import audio_signal as sig
import listen_critic_schema as sc
import numpy as np
from analyze_audio import _read_wav, _write_wav
from listen_critic_schema import AudioFormat, CriticError
from tonal_balance import REFERENCE_CENTER_HZ, octave_band_levels_db

_WAV_READ_ERRORS: Final = (
    OSError,
    EOFError,
    ValueError,
    RuntimeError,
    struct.error,
    wave.Error,
)

# BS.1770 loudness-matching constants.
LOUDNESS_REFINE_TOL_DB: Final = 0.01
DB_PER_AMPLITUDE_DECADE: Final = 20.0
DB_PER_POWER_DECADE: Final = 10.0
PAIR_MIDPOINT_WEIGHT: Final = 0.5

# Positive hard-clip control constants (DC-centered AC RMS overdrive + shape verification).
HARD_CLIP_GAIN: Final = 8.0
HARD_CLIP_RAIL: Final = 0.35
HARD_CLIP_RMS_OVERDRIVE: Final = 4.0
HARD_CLIP_DRIVE_STEP: Final = 4.0
HARD_CLIP_MAX_STEPS: Final = 10
HARD_CLIP_RAIL_EPSILON: Final = 1e-6
MIN_HARD_CLIP_AC_RMS: Final = 1.0e-4
MAX_FINITE_SAMPLE_AMP: Final = 1.0e100
ACTIVE_SAMPLE_REL_FLOOR: Final = 0.02
ACTIVE_SAT_STOP_RATIO: Final = 0.90
MIN_HARD_CLIP_SATURATED_RATIO: Final = 0.15
MIN_HARD_CLIP_FLOOR_RATIO: Final = 1.0e-3
MIN_HARD_CLIP_SHAPE_DELTA: Final = 0.01
MAX_CONTROL_RMS_DELTA_DB: Final = 0.1

# DSP spectral grounding & audibility-floor constants.
DSP_ANALYSIS_WINDOW_S: Final = 30.0
MIN_WELCH_SAMPLES: Final = 16
DC_GUARD_HZ: Final = 15.0
SUB_OCTAVE_HZ: Final = 63
BASS_OCTAVE_HZ: Final = 125
HIGH_OCTAVE_HZ: Final = 8000
REPORTED_OCTAVES_HZ: Final = (SUB_OCTAVE_HZ, BASS_OCTAVE_HZ, HIGH_OCTAVE_HZ)
ACTIVE_OCTAVE_FLOOR_DB: Final = 36.0
STRONG_LOW_END_SHARE: Final = 0.30
MIN_ACTIVE_LOW_SHARE: Final = 0.05
STRONG_SUB_63HZ_REL_DB: Final = 2.0
STRONG_TOP_END_SHARE: Final = 0.08
MIN_ACTIVE_TOP_SHARE: Final = 0.005
STRONG_HIGH_8KHZ_REL_DB: Final = -6.0

# Closed-set clause-aware low-end (<150 Hz) level/presence deficiency grammar.
_SUB_HZ: Final = r"(?:2[5-9]|[3-9]\d|1[0-4]\d)(?:\.\d+)?\s*hz"
_LEVEL_NOUN: Final = (
    r"(?:weight|body|foundation|presence|depth|level|volume|energy|power"
    r"|thump|rumble|boom|bottom|fundamentals?|support|extension)"
)
_FILLER_TOKEN: Final = (
    r"(?:the|a|an|any|its|this|that|overall|real|true|actual|audible|noticeable"
    r"|discernible|meaningful|sufficient|enough|adequate|appreciable|substantial"
    r"|proper|solid|deep|heavy|strong|full|rich|much|distinct|genuine)"
)
_OPT_FILLERS: Final = rf"(?>{_FILLER_TOKEN}\s+){{0,3}}"
_CORE_LOW_NP: Final = (
    r"(?:"
    rf"{_SUB_HZ}\s+(?:(?:808\s+)?sub(?:[-\s]?bass)?(?:\s+{_LEVEL_NOUN})?"
    rf"|(?:low|bottom)[-\s]?end(?:\s+{_LEVEL_NOUN})?"
    rf"|bass(?:\s+{_LEVEL_NOUN})?|kick\s+{_LEVEL_NOUN}|{_LEVEL_NOUN})"
    rf"|{_LEVEL_NOUN}\s+(?:below|under|beneath)\s+{_SUB_HZ}"
    rf"|(?:808\s+)?sub(?:[-\s]?(?:bass|end|frequenc(?:y|ies)))(?:\s+{_LEVEL_NOUN})?"
    rf"|(?:808\s+)?sub(?:\s+{_LEVEL_NOUN})?"
    rf"|(?:low|bottom)[-\s]?end(?:\s+(?:{_LEVEL_NOUN}|sub(?:[-\s]?bass)?))?"
    rf"|low[-\s]?frequenc(?:y|ies)(?:\s+(?:{_LEVEL_NOUN}|content))?"
    rf"|bass\s+(?:guitar\s+)?(?:{_LEVEL_NOUN}|sub(?:[-\s]?bass)?"
    rf"|(?:low|bottom)[-\s]?end|frequenc(?:y|ies))"
    rf"|kick(?:\s+drum)?\s+(?:(?:sub(?:[-\s]?bass)?|(?:low|bottom)[-\s]?end"
    rf"|low[-\s]?frequenc(?:y|ies))(?:\s+{_LEVEL_NOUN})?|{_LEVEL_NOUN})"
    r")"
)
_BARE_LOW_NP: Final = rf"(?:{_CORE_LOW_NP}|bass)"
_DEG_ADV: Final = (
    r"(?>(?:very|quite|rather|almost|nearly|virtually|completely|totally|entirely"
    r"|practically|extremely|severely|noticeably|really|super|all\s+but|a\s+bit"
    r"|a\s+little|slightly|somewhat|too|so|way|far)\s+){0,2}"
)
_ABSENCE_DET: Final = (
    r"(?:no|zero|missing|lacks?|lacking"
    r"|(?:complete\s+|total\s+|utter\s+)?(?:lack|absence)\s+of"
    r"|absent|inaudible|unheard|non[-\s]?existent|weak|thin|anemic|hollow"
    r"|insufficient|(?<!a\s)little|minimal|scant|not\s+enough|needs?\s+more"
    r"|short\s+(?:on|of)|devoid\s+of|starved\s+of"
    r"|(?:does(?:n't|\s+not)|do(?:n't|\s+not))\s+have"
    r"|(?:there\s+)?(?:is|are)(?:n't|\s+not)\s+(?:any|enough|much|sufficient)"
    r"|(?:barely|hardly|scarcely)\s+(?:audible|any|heard|present)"
    r"|(?:can(?:not|'t)\s+hear|(?:barely|hardly|scarcely)\s+hears?))"
)
_COPULA: Final = (
    r"(?:is|are|was|were|feels?|sounds?|seems?|remains?|sits?"
    r"|comes?\s+(?:across|through)(?:\s+as)?)"
)
_ABSENCE_PRED: Final = (
    r"(?:missing|lacking|absent|inaudible|unheard|non[-\s]?existent|gone|empty"
    r"|weak|thin|anemic|hollow|buried|drowned\s+out|lost"
    r"|rolled[-\s]?off|cut[-\s]?off|high[-\s]?passed|filtered\s+out|scooped(?:\s+out)?"
    r"|(?:barely|hardly|scarcely)\s+(?:audible|there|present|heard)"
    r"|not\s+(?:audible|present|there|heard|enough)|nowhere\s+to\s+be\s+heard"
    r"|too\s+(?:quiet|weak|thin|light|soft|faint|subtle|recessed|buried"
    r"|low\s+in\s+(?:the\s+)?(?:mix|level|volume))|under[-\s]?powered)"
)
_AUDIBILITY_PRED: Final = (
    r"(?:inaudible|unheard|buried|drowned\s+out|lost"
    r"|(?:barely|hardly|scarcely)\s+(?:audible|there|present|heard)"
    r"|not\s+(?:audible|present|there|heard)|nowhere\s+to\s+be\s+heard"
    r"|too\s+(?:quiet|soft|faint|recessed|buried|low\s+in\s+(?:the\s+)?(?:mix|level|volume)))"
)
_NEGATED_HEARD: Final = (
    r"(?:can(?:not|'t)\s+be\s+heard"
    r"|(?:is|are|was|were)n't\s+(?:audible|present|there|heard)"
    r"|rolls?\s+off\s+(?:below|under|beneath)\s+" + _SUB_HZ + r")"
)
_LACK_VERB: Final = (
    r"(?:has\s+(?:no|zero|little|minimal|insufficient|(?:barely|hardly|scarcely)\s+any)"
    r"|is\s+(?:missing|lacking|without|devoid\s+of|starved\s+of|short\s+(?:on|of))"
    r"|(?:does(?:n't|\s+not)|do(?:n't|\s+not))\s+have"
    r"|lacks?|needs?\s+more)"
)

_CORE_DEFICIENCY_RE: Final[re.Pattern[str]] = re.compile(
    r"(?:"
    rf"\b(?:{_ABSENCE_DET}|without)\s+{_OPT_FILLERS}{_BARE_LOW_NP}\b"
    rf"|\blow\s+(?:sub(?:[-\s]?bass)?|bass|(?:low|bottom)[-\s]?end)\s+(?:level|volume|energy)\b"
    rf"|\b(?:nothing|empty|rolled[-\s]?off|cut[-\s]?off|no\s+signal)"
    rf"\s+(?:below|under|beneath)\s+{_SUB_HZ}\b"
    rf"|\b(?:{_BARE_LOW_NP}|bass\s+guitar)\s+"
    rf"(?:{_COPULA}\s+{_DEG_ADV}{_ABSENCE_PRED}|{_NEGATED_HEARD})"
    rf"|\bbassline\s+(?:{_COPULA}\s+{_DEG_ADV}{_AUDIBILITY_PRED}|{_NEGATED_HEARD})"
    rf"|\b(?:sub(?:[-\s]?bass)?|(?:low|bottom)[-\s]?end|bass(?:line|\s+guitar)?|kick(?:\s+drum)?)"
    rf"\s+{_LACK_VERB}\s+{_OPT_FILLERS}(?:{_CORE_LOW_NP}|{_LEVEL_NOUN})\b"
    rf"|\b(?:weak|thin|anemic|hollow|light|quiet|lacking|empty|deficient|shy|short)"
    rf"\s+(?:in|on)\s+(?:the\s+)?{_BARE_LOW_NP}\b"
    r")",
    re.IGNORECASE,
)
_ELEMENT_DEFICIENCY_RE: Final[re.Pattern[str]] = re.compile(
    r"(?:"
    rf"\b{_ABSENCE_DET}\s+{_OPT_FILLERS}"
    rf"(?:kick(?:\s+drum)?(?:\s+punch\s+and\s+{_LEVEL_NOUN})?|{_LEVEL_NOUN})\b"
    rf"|\bkick(?:\s+drum)?\s+(?:{_COPULA}\s+{_DEG_ADV}{_ABSENCE_PRED}|{_NEGATED_HEARD})"
    r")",
    re.IGNORECASE,
)

# Closed-set post-match NP/predicate boundary (rejects unknown nouns, `-to-`, and non-level tails).
_MIX_LOC_PP: Final = (
    r"(?:in|across|throughout|on|during|of)\s+(?:the\s+|this\s+|that\s+|its\s+)?"
    r"(?:(?:full|whole|entire|overall|main)\s+)?"
    r"(?:mix|track|song|clip|recording|master|production|audio|spectrum|drop"
    r"|(?:low|bottom)[-\s]?end|sub(?:[-\s]?bass)?|low[-\s]?frequenc(?:y|ies))\b(?![-\w])"
)
_SUB_FREQ_PP: Final = rf"(?:below|under|beneath|around|at|near|in)\s+{_SUB_HZ}\b"
_NON_LEVEL_LIST_GUARD: Final = (
    r"(?!\s*,\s*(?:(?:and|or)\s+)?(?:snap|click|attack|transient\w*|punch|clarity"
    r"|definition|grit|drive|saturation|crunch|separation|sidechain\w*|variation\w*"
    r"|groove|swing|resonance|squelch)\b)"
)
_SIMPLE_END: Final = (
    r"(?:\s*$"
    rf"|{_NON_LEVEL_LIST_GUARD}\s*[,;:.!?)\]" + "\"']"
    r"|\s+[\u2014\u2013-]\s"
    r"|\s+(?:at\s+all|whatsoever|either|too|overall|throughout|anywhere|here"
    r"|to\s+(?:speak\s+of|anchor|ground|support|fill|carry|drive)\b"
    rf"|{_MIX_LOC_PP}|{_SUB_FREQ_PP}))"
)
_COORD_LOW: Final = (
    rf"(?:(?:{_ABSENCE_DET}|without)\s+)?{_OPT_FILLERS}(?:{_BARE_LOW_NP}|{_LEVEL_NOUN})\b"
    rf"|{_DEG_ADV}{_ABSENCE_PRED}"
)
_VALID_TAIL_RE: Final[re.Pattern[str]] = re.compile(
    r"^(?:"
    rf"{_SIMPLE_END}"
    rf"|\s+(?:(?:and|or)\s+(?:{_COORD_LOW})"
    r"|with\s+(?:no|zero|little|minimal|insufficient|(?:barely|hardly)\s+any)"
    rf"\s+{_OPT_FILLERS}(?:{_BARE_LOW_NP}|{_LEVEL_NOUN})\b"
    rf"|(?:lacking|missing|without)\s+{_OPT_FILLERS}(?:{_BARE_LOW_NP}|{_LEVEL_NOUN})\b"
    rf"(?:\s+(?:and|or)\s+{_OPT_FILLERS}(?:{_BARE_LOW_NP}|{_LEVEL_NOUN})\b)?){_SIMPLE_END}"
    r")",
    re.IGNORECASE,
)

# Clause splitting & clause/match rejection guards (negation, non-low subject, masking, >=150 Hz).
_CLAUSE_SPLIT_RE: Final[re.Pattern[str]] = re.compile(
    r"(?:;|(?<=[.!?])\s+|\s+[\u2014\u2013-]\s+"
    r"|,\s*(?:but|though|although|even\s+though|whereas|while|yet|however"
    r"|instead(?!\s+of)|rather(?!\s+than))\b"
    r"|\s+(?<!\banything\s)(?<!\bnothing\s)(?<!\ball\s)"
    r"(?:but|although|even\s+though|whereas|however)\s+)",
    re.IGNORECASE,
)
_SUBORD_FRONT_RE: Final[re.Pattern[str]] = re.compile(
    r"^\s*(?:although|even\s+though|though|while|whereas|despite|in\s+spite\s+of"
    r"|instead\s+of|rather\s+than|unlike|aside\s+from|apart\s+from)\b",
    re.IGNORECASE,
)
_PREFIX_NEGATION_RE: Final[re.Pattern[str]] = re.compile(
    r"(?:"
    r"\bnot\b|n't\b|\bno\s+longer\b|\bnever\b|\bneither\b|\bnor\b"
    r"|\bfar\s+from\b|\bnowhere\s+near\b|\banything\s+but\b"
    r"|\brather\s+than\b|\binstead\s+of\b|\bas\s+opposed\s+to\b|\bcontrary\s+to\b"
    r"|\bopposite\s+of\b|\bunlike\b|\bwithout\b|\bfrom\s+(?:sounding|feeling|being|seeming)\b"
    r"|\b(?:hardly|barely|scarcely|rarely|seldom)\b"
    r"|\b(?:stop(?:s|ped|ping)?|avoid(?:s|ed|ing)?|prevent(?:s|ed|ing)?|fix(?:es|ed|ing)?"
    r"|solv(?:es?|ed|ing)|resolv(?:es?|ed|ing)|correct(?:s|ed|ing)?|eliminat(?:es?|ed|ing)"
    r"|overc(?:ame|omes?|oming))\b"
    r"|\bfree\s+(?:of|from)\b|\bdevoid\s+of\b|\bnone\s+of\b|\b(?:if|unless|whether)\b"
    r"|\b(?:no|zero)\s+(?:(?:\w+\s+)?(?:issue|problem|complaint|concern|trouble|fault|flaw"
    r"|sign|hint|trace|sense|risk|danger|fear|worr(?:y|ies)|shortage|dearth|scarcity|need)s?\b"
    r"|(?:real\s+|actual\s+|audible\s+|apparent\s+|noticeable\s+|obvious\s+)?$)"
    r"|\bnothing\s+(?:is\s+)?$"
    r")",
    re.IGNORECASE,
)
_SUFFIX_NEGATION_RE: Final[re.Pattern[str]] = re.compile(
    r"^(?:\s*(?:is|was|are|were)(?:n't|\s+(?:not|never|no\s+longer|hardly|barely|scarcely"
    r"|far\s+from))\b|\s*,\s*not\s+(?:at\s+all|really|in\s+the\s+slightest)\b)",
    re.IGNORECASE,
)
_PREFIX_BAD_MOD_RE: Final[re.Pattern[str]] = re.compile(
    r"(?:[-\w]|\b(?:upper|mid|middle|high|top|treble|stereo|reverb|room|vocal|acoustic"
    r"|electric|upright|fretless|slap|acid|reese|wobble|lead|rhythm)\s+)$",
    re.IGNORECASE,
)
_NON_LOW_INSTRUMENT_RE: Final[re.Pattern[str]] = re.compile(
    r"\b(?:snares?|claps?|rim(?:shot)?s?|sidesticks?|cowbells?|tambourines?|shakers?"
    r"|congas?|bongos?|toms?|timbales?|percussion|perc"
    r"|hi[-\s]?hats?|hats?|cymbals?|rides?|crash(?:es)?|splashes?|overheads?"
    r"|vocals?|voices?|vox|singers?|choirs?|chants?|ad[-\s]?libs?"
    r"|pads?|chords?|keys|keyboards?|pianos?|rhodes|wurlitzers?|organs?|clavinets?|harps?"
    r"|leads?|melod(?:y|ies)|toplines?|(?<!bass\s)guitars?|strings?|violins?|violas?|cellos?"
    r"|brass|horns?|trumpets?|trombones?|sax(?:ophone)?s?|flutes?|woodwinds?"
    r"|stabs?|arps?|arpeggios?|plucks?|bells?|mallets?|marimbas?|vibraphones?"
    r"|(?<!sub\s)(?<!sub-)synths?(?!\s+(?:bass|sub))"
    r"|risers?|sweeps?|impacts?|downlifters?|uplifters?|fx|effects?"
    r"|reverbs?|delays?|ambience)\b",
    re.IGNORECASE,
)
_BARE_NON_LOW_TOPIC_RE: Final[re.Pattern[str]] = re.compile(
    rf"^(?:(?:the|its|this|that)\s+)?{_NON_LOW_INSTRUMENT_RE.pattern}$",
    re.IGNORECASE,
)
_ELIDED_SUBJECT_VERB_RE: Final[re.Pattern[str]] = re.compile(
    rf"^(?:{_LACK_VERB}|{_COPULA})\b", re.IGNORECASE
)
_CLAUSE_MASKING_RE: Final[re.Pattern[str]] = re.compile(
    r"\b(?:drowned\s+out|buried|masked|hidden|swallowed|overpowered|overwhelmed"
    r"|covered|obscured|smothered|clouded|eclipsed)"
    r"\s+(?:by|under|underneath|behind|beneath)\b",
    re.IGNORECASE,
)
_NON_LOW_FREQ_RE: Final[re.Pattern[str]] = re.compile(
    r"(?:"
    r"\b(?:1[5-9]\d|[2-9]\d\d|[1-9]\d{3,}|1?\d|2[0-4])(?:\.\d+)?"
    r"(?:\s*(?:[-\u2013]|to)\s*\d+(?:\.\d+)?)?\s*hz\b"
    r"|\b\d+(?:\.\d+)?\s*k\s*hz\b"
    r"|\b(?:low[-\s]?mids?|mid[-\s]?range|mid[-\s]?bass|mids|middle|upper"
    r"|high(?![-\s]?pass(?:ed|ing)?)|highs|top[-\s]?end|treble|air|brilliance"
    r"|presence\s+(?:band|range|region|peak)|harmonic\w*|overtone\w*)\b"
    r")",
    re.IGNORECASE,
)
_LOW_END_EXCESS_RE: Final[re.Pattern[str]] = re.compile(
    r"(?:"
    r"\b(?:mudd(?:y|ier|iest|iness)|boom(?:y|ier|iest|iness)|bloated|woofy"
    r"|over[-\s]?powering|over[-\s]?whelming|dominating|excessive|too\s+much)\s+"
    r"(?:(?:\w+\s+){0,2})?(?:sub(?:[-\s]?bass)?|bass(?:line)?|808|kick"
    r"|(?:low|bottom)[-\s]?end|low[-\s]?frequenc\w*)\b"
    r"|\b(?:sub(?:[-\s]?bass)?|bass(?:line)?|808|kick|(?:low|bottom)[-\s]?end"
    r"|low[-\s]?frequenc\w*)\s+(?:(?:is|are|was|were|feels?|sounds?|seems?)\s+)?"
    r"(?:very\s+|too\s+|overly\s+)?(?:mudd(?:y|ier|iest|ies)|boom(?:y|ier|iest)"
    r"|bloated|woofy|over[-\s]?power(?:s|ed|ing)|over[-\s]?whelm(?:s|ed|ing)"
    r"|dominat(?:es?|ed|ing)|swamp(?:s|ed|ing)|drowns?\s+out|masks?|bur(?:y|ies)"
    r"|swallows?|too\s+(?:loud|heavy))\b"
    r"|\b(?:sub|bass|bottom)[-\s]heavy\b"
    r")",
    re.IGNORECASE,
)


class SubprocessHost(Protocol):
    workdir: Path

    def checked_run(self, argv: Sequence[str]) -> str:
        ...


@dataclasses.dataclass(frozen=True, slots=True)
class PcmAudio:
    channels: tuple[np.ndarray, ...]
    sample_rate: int

    @property
    def frame_count(self) -> int:
        return int(self.channels[0].size) if self.channels else 0

    @property
    def duration_s(self) -> float:
        return self.frame_count / self.sample_rate if self.sample_rate > 0 else 0.0

    def mono(self) -> np.ndarray:
        return np.asarray(sig.compute_mono(list(self.channels)), dtype=np.float64)

    def scaled(self, gain: float) -> PcmAudio:
        chs = tuple(np.asarray(ch * gain, dtype=np.float64) for ch in self.channels)
        return PcmAudio(chs, self.sample_rate)


@dataclasses.dataclass(frozen=True, slots=True)
class LoudnessMatchResult:
    clip_a: Path
    clip_b: Path
    matched_lufs: float
    gain_applied_a_db: float
    gain_applied_b_db: float


def has_hidden_path_segment(path: Path) -> bool:
    return any(
        seg.startswith(sc.HIDDEN_DIR_PREFIX) and seg not in {".", ".."}
        for seg in path.parts
    )


def safe_temp_root() -> Path:
    candidate = Path(tempfile.gettempdir()).resolve()
    if not has_hidden_path_segment(candidate):
        return candidate
    fallback = Path(sc.SAFE_FALLBACK_TMPDIR)
    if fallback.is_dir() and not has_hidden_path_segment(fallback.resolve()):
        return fallback.resolve()
    raise CriticError(f"no non-hidden temp directory available (tempdir={candidate})")


def validate_staged_media_path(path: Path, workdir: Path) -> Path:
    resolved, root = path.resolve(), workdir.resolve()
    if not resolved.is_relative_to(root):
        raise CriticError(f"refusing unstaged media path outside workdir: {resolved}")
    if has_hidden_path_segment(resolved):
        raise CriticError(f"refusing media path under hidden directory: {resolved}")
    return resolved


def read_wav_pcm(path: Path) -> PcmAudio:
    try:
        raw_channels, rate = _read_wav(str(path))
    except _WAV_READ_ERRORS as err:
        raise CriticError(f"cannot read WAV {path}: {err}") from err
    arrays = tuple(np.asarray(ch, dtype=np.float64) for ch in raw_channels)
    if not arrays or rate <= 0 or arrays[0].size == 0:
        raise CriticError(f"decoded audio is empty (check --window): {path}")
    return PcmAudio(arrays, int(rate))


def write_wav_pcm(path: Path, pcm: PcmAudio) -> None:
    if not pcm.channels or pcm.frame_count == 0 or pcm.sample_rate <= 0:
        raise CriticError(f"cannot write empty PCM audio to {path}")
    try:
        _write_wav(str(path), list(pcm.channels), pcm.sample_rate)
    except OSError as err:
        raise CriticError(f"cannot write WAV {path}: {err}") from err


def decode_pcm(backend: SubprocessHost, clip: Path, tag: str) -> PcmAudio:
    if AudioFormat.from_path(clip) is AudioFormat.WAV:
        try:
            raw_channels, rate = _read_wav(str(clip))
        except ValueError:
            raw_channels, rate = [], 0
        except _WAV_READ_ERRORS as err:
            raise CriticError(f"cannot read WAV {clip}: {err}") from err
        if raw_channels and rate > 0:
            arrays = tuple(np.asarray(ch, dtype=np.float64) for ch in raw_channels)
            if arrays[0].size == 0:
                raise CriticError(f"decoded audio is empty (check --window): {clip}")
            return PcmAudio(arrays, int(rate))
        if clip.is_file() and rate > 0:
            raise CriticError(f"decoded audio is empty (check --window): {clip}")
    out = backend.workdir.resolve() / f"{sc.DECODED_PREFIX}{tag}{sc.WAV_SUFFIX}"
    cmd = [
        *sc.FFMPEG_BASE_ARGV,
        sc.FFMPEG_INPUT_FLAG,
        str(clip),
        *sc.WAV_ENCODE_ARGS,
        str(out),
    ]
    try:
        backend.checked_run(cmd)
        return read_wav_pcm(out)
    finally:
        out.unlink(missing_ok=True)


def _encode_pcm(backend: SubprocessHost, pcm: PcmAudio, dst: Path, tag: str) -> Path:
    if AudioFormat.from_path(dst) is AudioFormat.WAV:
        write_wav_pcm(dst, pcm)
        return dst
    tmp = backend.workdir.resolve() / f"{sc.ENCODE_TMP_PREFIX}{tag}{sc.WAV_SUFFIX}"
    write_wav_pcm(tmp, pcm)
    try:
        cmd = [
            *sc.FFMPEG_BASE_ARGV,
            sc.FFMPEG_INPUT_FLAG,
            str(tmp),
            *sc.MP3_ENCODE_ARGS,
            str(dst),
        ]
        backend.checked_run(cmd)
    finally:
        tmp.unlink(missing_ok=True)
    return dst


def _verify_staged_audio(
    backend: SubprocessHost, target: Path, source: Path, slot: str
) -> None:
    preserve_target = source.resolve() == target
    if not target.is_file() or target.stat().st_size == 0:
        if not preserve_target:
            target.unlink(missing_ok=True)
        raise CriticError(f"staged audio clip is empty (check --window): {source}")
    tag = f"{sc.VERIFY_TAG_PREFIX}{slot}"
    tmp_wav = backend.workdir.resolve() / f"{sc.DECODED_PREFIX}{tag}{sc.WAV_SUFFIX}"
    try:
        pcm = decode_pcm(backend, target, tag)
    except CriticError:
        if not preserve_target:
            target.unlink(missing_ok=True)
        raise
    finally:
        tmp_wav.unlink(missing_ok=True)
    if pcm.frame_count <= 0 or pcm.duration_s < sc.MIN_STAGED_DURATION_S:
        if not preserve_target:
            target.unlink(missing_ok=True)
        raise CriticError(
            f"staged audio clip too short ({pcm.duration_s:.3f} s < "
            f"{sc.MIN_STAGED_DURATION_S:g} s; check --window): {source}"
        )


def stage_clip(
    backend: SubprocessHost,
    source: Path,
    slot: str,
    *,
    window: sc.ClipWindow | None = None,
    compact_wav: bool = False,
) -> Path:
    src_fmt = AudioFormat.from_path(source)
    if not source.is_file():
        raise CriticError(f"audio clip does not exist: {source}")
    dst_fmt = AudioFormat.WAV if compact_wav else src_fmt
    target = backend.workdir.resolve() / f"{sc.STAGED_PREFIX}{slot}{dst_fmt.suffix}"
    validate_staged_media_path(target, backend.workdir)
    if window is None and not compact_wav:
        if source.resolve() != target:
            shutil.copy2(source, target)
        _verify_staged_audio(backend, target, source, slot)
        return target
    argv: list[str] = list(sc.FFMPEG_BASE_ARGV)
    if window is not None:
        argv += [sc.FFMPEG_START_FLAG, f"{window.start_s:g}"]
    argv += [sc.FFMPEG_INPUT_FLAG, str(source)]
    if window is not None:
        argv += [sc.FFMPEG_DURATION_FLAG, f"{window.duration_s:g}"]
    codec = (
        sc.COMPACT_WAV_ENCODE_ARGS
        if compact_wav
        else (sc.WAV_ENCODE_ARGS if dst_fmt is AudioFormat.WAV else sc.MP3_ENCODE_ARGS)
    )
    try:
        backend.checked_run([*argv, *codec, str(target)])
    except CriticError:
        if source.resolve() != target:
            target.unlink(missing_ok=True)
        raise
    _verify_staged_audio(backend, target, source, slot)
    return target


def _gain_for_lufs(mono: np.ndarray, rate: int, target_lufs: float) -> float:
    if sig.gated_programme_power(mono, rate) <= 0.0:
        raise CriticError("cannot loudness-match silent clip (below -70 LUFS gate)")
    gain = 10.0 ** (
        (target_lufs - sig.approx_lufs(mono, rate)) / DB_PER_AMPLITUDE_DECADE
    )
    refined = sig.approx_lufs(mono * gain, rate)
    if math.isfinite(refined) and abs(refined - target_lufs) > LOUDNESS_REFINE_TOL_DB:
        gain *= 10.0 ** ((target_lufs - refined) / DB_PER_AMPLITUDE_DECADE)
    return gain


def loudness_match_pair(
    backend: SubprocessHost,
    staged_a: Path,
    staged_b: Path,
    target_lufs: float = sc.DEFAULT_MATCH_LUFS,
) -> LoudnessMatchResult:
    """Normalize both clips to `target_lufs` with symmetric `PEAK_CEILING` guard."""
    pcm_a = decode_pcm(backend, staged_a, sc.CLIP_SLOT_A)
    pcm_b = decode_pcm(backend, staged_b, sc.CLIP_SLOT_B)
    ga = _gain_for_lufs(pcm_a.mono(), pcm_a.sample_rate, target_lufs)
    gb = _gain_for_lufs(pcm_b.mono(), pcm_b.sample_rate, target_lufs)

    pa, pb = (
        sig.peak_magnitude(list(pcm_a.channels)),
        sig.peak_magnitude(list(pcm_b.channels)),
    )
    max_proj = max(pa * ga, pb * gb)
    if max_proj > sc.PEAK_CEILING:
        headroom = sc.PEAK_CEILING / max_proj
        ga *= headroom
        gb *= headroom

    sa, sb = pcm_a.scaled(ga), pcm_b.scaled(gb)
    la, lb = (
        sig.approx_lufs(sa.mono(), sa.sample_rate),
        sig.approx_lufs(sb.mono(), sb.sample_rate),
    )
    if not (math.isfinite(la) and math.isfinite(lb)):
        raise CriticError("loudness matching produced non-finite LUFS")
    if abs(la - lb) > sc.MAX_MATCH_DELTA_DB:
        corr = 10.0 ** ((la - lb) / DB_PER_AMPLITUDE_DECADE)
        if pb * gb * corr <= sc.PEAK_CEILING:
            gb *= corr
            sb = pcm_b.scaled(gb)
            lb = sig.approx_lufs(sb.mono(), sb.sample_rate)
        else:
            ga /= corr
            sa = pcm_a.scaled(ga)
            la = sig.approx_lufs(sa.mono(), sa.sample_rate)
    if abs(la - lb) > sc.MAX_MATCH_DELTA_DB:
        raise CriticError(
            f"loudness delta {abs(la - lb):.3f} dB > {sc.MAX_MATCH_DELTA_DB}"
        )

    root = backend.workdir.resolve()
    ext_a, ext_b = (
        AudioFormat.from_path(staged_a).suffix,
        AudioFormat.from_path(staged_b).suffix,
    )
    out_a = root / f"{sc.MATCHED_PREFIX}{sc.CLIP_SLOT_A}{ext_a}"
    out_b = root / f"{sc.MATCHED_PREFIX}{sc.CLIP_SLOT_B}{ext_b}"
    _encode_pcm(backend, sa, out_a, sc.CLIP_SLOT_A)
    _encode_pcm(backend, sb, out_b, sc.CLIP_SLOT_B)
    mid = round(PAIR_MIDPOINT_WEIGHT * (la + lb), sig.DB_DECIMALS)
    da, db = (
        round(sig.to_dbfs(ga), sig.DB_DECIMALS),
        round(sig.to_dbfs(gb), sig.DB_DECIMALS),
    )
    return LoudnessMatchResult(out_a, out_b, mid, da, db)


def _pooled_rms(chs: Sequence[np.ndarray]) -> float:
    return math.sqrt(sum(sig.rms(c) ** 2 for c in chs) / len(chs)) if chs else 0.0


def _validate_hard_clip_input(
    pcm: PcmAudio,
) -> tuple[float, float, tuple[np.ndarray, ...]]:
    if pcm.sample_rate <= 0 or not pcm.channels:
        raise CriticError("cannot synthesize hard-clip control from empty clip")
    arrays = tuple(np.asarray(ch, dtype=np.float64) for ch in pcm.channels)
    frame_n = int(arrays[0].size)
    if frame_n == 0 or any(int(ch.size) != frame_n for ch in arrays):
        raise CriticError("cannot synthesize hard-clip control: invalid channel shape")
    if any(not bool(np.all(np.isfinite(ch))) for ch in arrays):
        raise CriticError("cannot synthesize hard-clip control from non-finite samples")
    peak = sig.peak_magnitude(list(arrays))
    if not math.isfinite(peak) or peak <= 0.0:
        raise CriticError("cannot synthesize hard-clip control from silent clip")
    if peak > MAX_FINITE_SAMPLE_AMP:
        raise CriticError("cannot synthesize hard-clip control: amplitude overflow")
    orig_rms = _pooled_rms(arrays)
    centered = tuple(ch - float(np.mean(ch)) for ch in arrays)
    ac_rms = _pooled_rms(centered)
    if not math.isfinite(orig_rms) or orig_rms <= 0.0 or not math.isfinite(ac_rms):
        raise CriticError("cannot synthesize hard-clip control: non-finite RMS")
    if ac_rms < MIN_HARD_CLIP_AC_RMS:
        raise CriticError(
            f"cannot synthesize hard-clip control: AC RMS {ac_rms:.3e} < "
            f"{MIN_HARD_CLIP_AC_RMS:.1e} (pure DC or below -80 dBFS floor)"
        )
    return orig_rms, ac_rms, centered


def _clip_rails(
    centered: Sequence[np.ndarray],
    active_masks: Sequence[np.ndarray],
    active_total: int,
    drive: float,
    rail: float,
) -> tuple[tuple[np.ndarray, ...], float, float]:
    clipped = tuple(np.clip(ch * drive, -rail, rail) for ch in centered)
    total = sum(int(ch.size) for ch in clipped)
    edge = rail - HARD_CLIP_RAIL_EPSILON
    hits = sum(int(np.count_nonzero(np.abs(ch) >= edge)) for ch in clipped)
    act_hits = sum(
        int(np.count_nonzero(np.abs(ch[mask]) >= edge))
        for ch, mask in zip(clipped, active_masks, strict=True)
    )
    sat = hits / total if total > 0 else 0.0
    act_sat = act_hits / active_total if active_total > 0 else 0.0
    return clipped, sat, act_sat


def _waveform_shape_delta(
    centered: Sequence[np.ndarray], out_ac: Sequence[np.ndarray]
) -> float:
    num = sum(
        float(np.dot(src, dst)) for src, dst in zip(centered, out_ac, strict=True)
    )
    den_src = math.sqrt(sum(float(np.dot(src, src)) for src in centered))
    den_dst = math.sqrt(sum(float(np.dot(dst, dst)) for dst in out_ac))
    if den_src <= 0.0 or den_dst <= 0.0 or not math.isfinite(num):
        return 0.0
    return 1.0 - min(1.0, abs(num) / (den_src * den_dst))


def synthesize_hard_clip(pcm: PcmAudio) -> tuple[PcmAudio, float, float]:
    """Synthesize a DC-free, rail-saturated hard-clipped copy matched to original RMS."""
    orig_rms, ac_rms, centered = _validate_hard_clip_input(pcm)
    rail = HARD_CLIP_RAIL
    drive = max(HARD_CLIP_GAIN, (HARD_CLIP_RMS_OVERDRIVE * rail) / ac_rms)
    if not math.isfinite(drive):
        raise CriticError("hard-clip overdrive overflowed on subnormal input")
    masks = tuple(
        np.abs(ch) > float(np.max(np.abs(ch))) * ACTIVE_SAMPLE_REL_FLOOR
        for ch in centered
    )
    act_total = sum(int(np.count_nonzero(m)) for m in masks)
    clipped, sat, act_sat = _clip_rails(centered, masks, act_total, drive, rail)
    for _ in range(HARD_CLIP_MAX_STEPS):
        if sat >= MIN_HARD_CLIP_SATURATED_RATIO or act_sat >= ACTIVE_SAT_STOP_RATIO:
            break
        next_drive = drive * HARD_CLIP_DRIVE_STEP
        if not math.isfinite(next_drive):
            break
        drive = next_drive
        clipped, sat, act_sat = _clip_rails(centered, masks, act_total, drive, rail)
    if sat < MIN_HARD_CLIP_FLOOR_RATIO:
        raise CriticError("positive hard-clip control failed to saturate rails")
    out_ac = tuple(ch - float(np.mean(ch)) for ch in clipped)
    if _waveform_shape_delta(centered, out_ac) < MIN_HARD_CLIP_SHAPE_DELTA:
        raise CriticError(
            "cannot synthesize hard-clip control: degenerate flat-top or impulse input"
        )
    clipped_rms = _pooled_rms(out_ac)
    if clipped_rms <= 0.0 or not math.isfinite(clipped_rms):
        raise CriticError("positive hard-clip control produced silent AC output")
    target_rms = min(orig_rms, sc.PEAK_CEILING)
    scale = target_rms / clipped_rms
    clipped_peak = sig.peak_magnitude(list(out_ac))
    peak_capped = orig_rms > sc.PEAK_CEILING or clipped_peak * scale > sc.PEAK_CEILING
    if clipped_peak * scale > sc.PEAK_CEILING and clipped_peak > 0.0:
        scale = sc.PEAK_CEILING / clipped_peak
    restored_chs = tuple(
        np.clip(c * scale, -sc.PEAK_CEILING, sc.PEAK_CEILING) for c in out_ac
    )
    restored = PcmAudio(restored_chs, pcm.sample_rate)
    delta_db = sig.to_dbfs(_pooled_rms(restored.channels)) - sig.to_dbfs(orig_rms)
    if not math.isfinite(delta_db) or (
        not peak_capped and abs(delta_db) > MAX_CONTROL_RMS_DELTA_DB
    ):
        raise CriticError(f"hard-clip control RMS delta {delta_db:+.3f} dB invalid")
    clean_delta = round(delta_db, sig.DB_DECIMALS) + 0.0
    return restored, round(sat, sc.SHARE_DECIMALS), clean_delta


def hard_clipped_copy(
    backend: SubprocessHost, staged: Path
) -> tuple[Path, float, float]:
    pcm = decode_pcm(backend, staged, sc.CONTROL_HARDCLIP_STEM)
    degraded, sat, delta_db = synthesize_hard_clip(pcm)
    dst = (
        backend.workdir.resolve()
        / f"{sc.CONTROL_HARDCLIP_STEM}{AudioFormat.from_path(staged).suffix}"
    )
    _encode_pcm(backend, degraded, dst, sc.CONTROL_HARDCLIP_STEM)
    return dst, sat, delta_db


def _active_octave_rel_db(
    centered: np.ndarray, sample_rate: int, raw_lufs: float
) -> dict[int, float]:
    """Octave-band levels relative to `1 kHz`, omitting bands below the audibility floor."""
    if not math.isfinite(raw_lufs) or centered.size < MIN_WELCH_SAMPLES:
        return {}
    bands = octave_band_levels_db(centered, sample_rate)
    mean_power = float(np.mean(centered * centered))
    sec_db = (
        DB_PER_POWER_DECADE * math.log10(mean_power) if mean_power > 0.0 else -math.inf
    )
    floor_db = max(
        sig.LOUDNESS_ABSOLUTE_GATE_LUFS,
        raw_lufs - ACTIVE_OCTAVE_FLOOR_DB,
        sec_db - ACTIVE_OCTAVE_FLOOR_DB,
    )
    ref = bands.get(REFERENCE_CENTER_HZ)
    if ref is None or ref < floor_db:
        return {}
    return {
        hz: round(float(bands[hz] - ref), sig.DB_DECIMALS)
        for hz in REPORTED_OCTAVES_HZ
        if hz in bands and bands[hz] >= floor_db
    }


def measure_dsp_grounding(pcm: PcmAudio) -> sc.DspGrounding:
    """Measure gated loudness, `< 150 Hz` & `>= 6 kHz` energy shares, and active octave balance."""
    mono = pcm.mono()
    raw_lufs = sig.approx_lufs(mono, pcm.sample_rate)
    audible = math.isfinite(raw_lufs)
    start, end = sig.loudest_window_bounds(mono, pcm.sample_rate, DSP_ANALYSIS_WINDOW_S)
    sec = np.asarray(mono[start:end], dtype=np.float64)
    centered = sec - (float(np.mean(sec)) if sec.size > 0 else 0.0)

    low_share = top_share = 0.0
    if centered.size > 1 and pcm.sample_rate > 0:
        power = np.abs(np.fft.rfft(centered)) ** 2
        freqs = np.fft.rfftfreq(centered.size, d=1.0 / pcm.sample_rate)
        total = float(np.sum(power[freqs >= DC_GUARD_HZ]))
        if total > 0.0:
            low_mask = (freqs >= DC_GUARD_HZ) & (freqs < sc.LOW_END_CUTOFF_HZ)
            low_share = float(np.sum(power[low_mask])) / total
            top_share = float(np.sum(power[freqs >= sc.TOP_END_CUTOFF_HZ])) / total

    rel = _active_octave_rel_db(centered, pcm.sample_rate, raw_lufs)
    b63, b125, b8k = (
        rel.get(SUB_OCTAVE_HZ),
        rel.get(BASS_OCTAVE_HZ),
        rel.get(HIGH_OCTAVE_HZ),
    )
    strong_low = audible and (
        low_share >= STRONG_LOW_END_SHARE
        or (
            low_share >= MIN_ACTIVE_LOW_SHARE
            and b63 is not None
            and b63 >= STRONG_SUB_63HZ_REL_DB
        )
    )
    strong_top = audible and (
        top_share >= STRONG_TOP_END_SHARE
        or (
            top_share >= MIN_ACTIVE_TOP_SHARE
            and b8k is not None
            and b8k >= STRONG_HIGH_8KHZ_REL_DB
        )
    )
    lufs = round(raw_lufs, sig.DB_DECIMALS) if audible else sig.NO_SIGNAL_DBFS
    peak = sig.report_dbfs(sig.peak_magnitude(list(pcm.channels)))
    ls, ts = round(low_share, sc.SHARE_DECIMALS), round(top_share, sc.SHARE_DECIMALS)
    return sc.DspGrounding(
        lufs, peak, ls, ts, b63, b125, b8k, bool(strong_low), bool(strong_top)
    )


def _split_clauses(text: str) -> list[str]:
    clauses: list[str] = []
    for raw in _CLAUSE_SPLIT_RE.split(text):
        part = raw.strip()
        if not part:
            continue
        if _SUBORD_FRONT_RE.match(part) and ", " in part:
            head, tail = part.split(", ", 1)
            clauses.extend(seg for seg in (head.strip(), tail.strip()) if seg)
        else:
            clauses.append(part)
    return clauses


def _has_unnegated_low_end_match(pattern: re.Pattern[str], clause: str) -> bool:
    for match in pattern.finditer(clause):
        prefix, suffix = clause[: match.start()], clause[match.end() :]
        if _PREFIX_BAD_MOD_RE.search(prefix):
            continue
        if _PREFIX_NEGATION_RE.search(prefix) or _SUFFIX_NEGATION_RE.search(suffix):
            continue
        if _NON_LOW_INSTRUMENT_RE.search(prefix):
            continue
        if _VALID_TAIL_RE.match(suffix):
            return True
    return False


def is_low_end_deficiency(text: str, element: sc.Element | None = None) -> bool:
    """Return True iff a clause asserts missing/inaudible/weak `< 150 Hz` level or weight."""
    if (
        element is not None
        and element not in sc.LOW_END_ELEMENTS
        and element is not sc.Element.FULL_MIX
    ):
        return False
    if _LOW_END_EXCESS_RE.search(text):
        return False
    allow_element_np = element in sc.LOW_END_ELEMENTS
    prev_bare_non_low = False
    prev_had_non_low = False
    for clause in _split_clauses(text):
        bare_non_low = bool(_BARE_NON_LOW_TOPIC_RE.match(clause))
        has_non_low = bool(_NON_LOW_INSTRUMENT_RE.search(clause))
        inherits_non_low = prev_bare_non_low or (
            prev_had_non_low and bool(_ELIDED_SUBJECT_VERB_RE.match(clause))
        )
        prev_bare_non_low, prev_had_non_low = bare_non_low, has_non_low
        if (
            inherits_non_low
            or clause.endswith("?")
            or _CLAUSE_MASKING_RE.search(clause)
            or _NON_LOW_FREQ_RE.search(clause)
        ):
            continue
        if _has_unnegated_low_end_match(_CORE_DEFICIENCY_RE, clause):
            return True
        if allow_element_np and _has_unnegated_low_end_match(
            _ELEMENT_DEFICIENCY_RE, clause
        ):
            return True
    return False


def _low_end_contradiction_note(dsp: sc.DspGrounding) -> str:
    pct = dsp.low_end_energy_share * sc.PERCENT_SCALE
    b63 = (
        "n/a"
        if dsp.sub_63hz_rel_1khz_db is None
        else f"{dsp.sub_63hz_rel_1khz_db:+.2f} dB"
    )
    return (
        f"contradicted by DSP: <{sc.LOW_END_CUTOFF_HZ:g} Hz share={pct:.1f}% "
        f"(strong >={STRONG_LOW_END_SHARE * sc.PERCENT_SCALE:.0f}%), "
        f"{SUB_OCTAVE_HZ} Hz vs 1 kHz={b63} (strong >={STRONG_SUB_63HZ_REL_DB:+.1f} dB)"
    )


def ground_issues_with_dsp(
    issues: Sequence[sc.Issue], dsp: sc.DspGrounding
) -> tuple[sc.Issue, ...]:
    """Tag low-end absence/weakness issues contradicted by measured `< 150 Hz` / `63 Hz` energy."""
    if not dsp.strong_low_end:
        return tuple(issues)
    note = _low_end_contradiction_note(dsp)
    return tuple(
        (
            dataclasses.replace(i, dsp_contradicted=True, dsp_note=note)
            if is_low_end_deficiency(i.problem, i.element)
            else i
        )
        for i in issues
    )


def collect_contradicted_issues(
    trials: Sequence[sc.DescribeTrial | sc.InventoryTrial],
) -> tuple[sc.ContradictedIssue, ...]:
    items = [
        sc.ContradictedIssue(idx, i.time_s, i.element, i.problem, i.dsp_note or "")
        for idx, trial in enumerate(trials, start=1)
        for i in trial.issues
        if i.dsp_contradicted
    ]
    return tuple(sorted(items, key=lambda c: (c.time_s, c.trial)))


def format_dsp_lines(dsp: sc.DspGrounding | None) -> list[str]:
    if dsp is None:
        return []
    low = dsp.low_end_energy_share * sc.PERCENT_SCALE
    top = dsp.top_end_energy_share * sc.PERCENT_SCALE
    b63 = (
        "n/a"
        if dsp.sub_63hz_rel_1khz_db is None
        else f"{dsp.sub_63hz_rel_1khz_db:+.1f}dB"
    )
    b8k = (
        "n/a"
        if dsp.high_8khz_rel_1khz_db is None
        else f"{dsp.high_8khz_rel_1khz_db:+.1f}dB"
    )
    line = (
        f"dsp: lufs={dsp.approx_lufs:.1f} peak={dsp.peak_dbfs:.1f}dBFS"
        f" <{sc.LOW_END_CUTOFF_HZ:g}Hz={low:.1f}% >={sc.TOP_END_CUTOFF_HZ:g}Hz={top:.1f}%"
        f" 63Hz_re_1k={b63} 8kHz_re_1k={b8k} strong_low_end={dsp.strong_low_end}"
    )
    return [line]


def collect_contradicted_breaks(
    trials: Sequence[sc.GenreTrial], dsp: sc.DspGrounding
) -> tuple[str, ...]:
    if not dsp.strong_low_end:
        return ()
    note = _low_end_contradiction_note(dsp)
    return tuple(
        dict.fromkeys(
            f"{text} [{note}]"
            for t in trials
            for text in t.breaks_illusion
            if is_low_end_deficiency(text)
        )
    )
