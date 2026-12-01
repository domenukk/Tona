"""Schema definitions, prompt templates, enums, and parsed report types for `listen_critic.py`."""

from __future__ import annotations

import dataclasses
import enum
import logging
import math
import statistics
import subprocess
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Final, TypeAlias, TypeVar

LOG: Final = logging.getLogger("listen_critic")
LOG_FORMAT: Final = "listen_critic: %(levelname)s %(message)s"

CRITIC_CLI_ENV: Final = "TONA_CRITIC_CLI"
DEFAULT_CLI_NAME: Final = "generate"
CLI_TIMEOUT_S: Final = 180
CLI_TIMEOUT_FLAG: Final = f"-timeout={CLI_TIMEOUT_S}s"
CLI_REQUEST_FLAG: Final = "-request"
CLI_PROD_FLAG: Final = "-prod"
CLI_QUOTA_BUCKET_PREFIX: Final = "-quota-bucket="
# `-request` needs an explicit model, so the CLI default is read from a cheap `mix` probe.
CLI_PROBE_ARGS: Final = (
    "-json",
    CLI_TIMEOUT_FLAG,
    "mix",
    "-part=text:Reply with the word OK.",
)
SUBPROCESS_GRACE_S: Final = 30

DEFAULT_MAX_OUTPUT_TOKENS: Final = 8192
MIN_MAX_OUTPUT_TOKENS: Final = 64
MAX_OUTPUT_TOKENS_LIMIT: Final = 65536

FFMPEG_BASE_ARGV: Final = ("ffmpeg", "-hide_banner", "-loglevel", "error", "-y")
FFMPEG_START_FLAG: Final = "-ss"
FFMPEG_INPUT_FLAG: Final = "-i"
FFMPEG_DURATION_FLAG: Final = "-t"
MP3_ENCODE_ARGS: Final = ("-b:a", "192k")
WAV_ENCODE_ARGS: Final = ("-c:a", "pcm_s16le")
COMPACT_WAV_RATE_HZ: Final = 22050
COMPACT_WAV_CHANNELS: Final = 1
COMPACT_WAV_ENCODE_ARGS: Final = (
    "-ar",
    f"{COMPACT_WAV_RATE_HZ}",
    "-ac",
    f"{COMPACT_WAV_CHANNELS}",
    *WAV_ENCODE_ARGS,
)

MODEL_PREFIX: Final = "models/"
WAV_MIME: Final = "audio/wav"
MP3_MIME: Final = "audio/mpeg"
WAV_SUFFIX: Final = ".wav"
MP3_SUFFIX: Final = ".mp3"
JSON_MIME: Final = "application/json"
REQUEST_SUFFIX: Final = ".json"
WORKDIR_PREFIX: Final = "listen_critic_"
SAFE_FALLBACK_TMPDIR: Final = "/tmp"
HIDDEN_DIR_PREFIX: Final = "."
WINDOW_SEPARATOR: Final = ":"

STAGED_PREFIX: Final = "staged_"
MATCHED_PREFIX: Final = "matched_"
DECODED_PREFIX: Final = "decoded_"
VERIFY_TAG_PREFIX: Final = "verify_"
ENCODE_TMP_PREFIX: Final = "encode_src_"
CONTROL_IDENTICAL_STEM: Final = "control_identical"
CONTROL_HARDCLIP_STEM: Final = "control_hardclip"
CLIP_SLOT_SINGLE: Final = "clip"
CLIP_SLOT_A: Final = "clip_a"
CLIP_SLOT_B: Final = "clip_b"
MIN_STAGED_DURATION_S: Final = 0.05
MIN_WINDOW_DURATION_S: Final = 0.5

FINISH_REASON_STOP: Final = "STOP"
ENUM_FORMAT: Final = "enum"
FENCE_MARKER: Final = "```"

MAX_ATTEMPTS: Final = 4
BACKOFF_BASE_S: Final = 4.0
BACKOFF_FACTOR: Final = 2.0
# Lower-cased substrings of retryable server failures (queue overload, preemption, timeouts).
TRANSIENT_ERROR_MARKERS: Final = (
    "unavailable",
    "overloaded",
    "prefill_queue",
    "preempted",
    "deadline_exceeded",
    "deadline exceeded",
    "resource_exhausted",
)

MAX_PARALLEL_CALLS: Final = 3
DEFAULT_DESCRIBE_TRIALS: Final = 3
MAX_DESCRIBE_TRIALS: Final = 12
DEFAULT_TRIALS_PER_ORDER: Final = 2
MAX_TRIALS_PER_ORDER: Final = 6
MAX_AGREEMENT: Final = 1.0
DEFAULT_AGREEMENT: Final = MAX_AGREEMENT
MIN_AGREEMENT_EXCLUSIVE: Final = 0.5
RATING_MIN: Final = 1
RATING_MAX: Final = 10
ISSUE_TIME_TOLERANCE_S: Final = 1.5
MIN_RECURRING_TRIALS: Final = 2
TIME_RANGE_SLACK_S: Final = 1.0
CONTROL_TRIALS_PER_ORDER: Final = 1

# Shared loudness-matching, report-formatting & DSP grounding constants.
DEFAULT_MATCH_LUFS: Final = -18.0
PEAK_CEILING: Final = 0.96
MAX_MATCH_DELTA_DB: Final = 0.1
SHARE_DECIMALS: Final = 4
PERCENT_SCALE: Final = 100.0
LOW_END_CUTOFF_HZ: Final = 150.0
TOP_END_CUTOFF_HZ: Final = 6000.0

# Bar-aligned multi-window side-by-side (`sxs`) defaults and bounds.
DEFAULT_SXS_BPM: Final = 120.0
MIN_SXS_BPM: Final = 20.0
MAX_SXS_BPM: Final = 300.0
DEFAULT_SXS_BEATS_PER_BAR: Final = 4.0
MIN_SXS_BEATS_PER_BAR: Final = 1.0
MAX_SXS_BEATS_PER_BAR: Final = 16.0
DEFAULT_SXS_BARS_PER_WINDOW: Final = 8
MIN_SXS_BARS_PER_WINDOW: Final = 1
MAX_SXS_BARS_PER_WINDOW: Final = 32
DEFAULT_SXS_MAX_WINDOWS: Final = 4
MIN_SXS_MAX_WINDOWS: Final = 1
MAX_SXS_MAX_WINDOWS: Final = 12
DEFAULT_SXS_OFFSET_S: Final = 0.0

RATINGS_INFORMATIONAL_NOTE: Final = (
    "Informational only (unanchored 1-10 relative impression; never a pass/fail gate)."
)

DESCRIBE_PROMPT: Final = (
    "Act as a demanding music producer. Review this {duration_s:.1f} s clip and listen to all "
    "of it. First list every distinct audible instrument and its timbre in instruments_heard. "
    "Then list concrete audible problems, each at the time in seconds (between 0.0 and "
    "{duration_s:.1f}) where it is clearest, and any genuinely boring stretches (dead air or "
    "aimless repetition with no musical purpose; calm, quiet, or stripped-back verses, "
    "breakdowns, and dynamic contrast are normal musical structure, not boring stretches — "
    "leave boring_moments empty if none exist). Name the strongest and weakest element. "
    "Give relative informational 1-10 ratings (5 = average demo, 8 = release-ready, "
    "10 = standout in genre). Report only what you actually hear."
)
INVENTORY_PROMPT: Final = (
    "Listen carefully to this entire {duration_s:.1f} s audio clip. Report literally what you "
    "hear: list every distinct audible instrument and timbre in instruments_heard, describe "
    "the drum/bass/harmonic rhythm and feel in rhythm_and_groove, and list any concrete "
    "audible defects or arrangement issues with timestamps in seconds (between 0.0 and "
    "{duration_s:.1f}). Finish with a concise literal summary. Do not guess hidden parts."
)
CONTEXT_PROMPT: Final = "Composer's notes (may be wrong, trust your ears): {context}"
GENRE_CONTEXT_PROMPT: Final = (
    "Intended genre: {genre}. Judge impressions against the conventions of that genre, not "
    "against festival EDM: a hypnotic, restrained track fits a restrained genre. Flag as a "
    "problem anything that would break the {genre} style."
)
GENRE_PROMPT: Final = (
    "You are a veteran {genre} producer and DJ{reference}. Listen to this {duration_s:.1f} s "
    "clip completely. First report LITERALLY what you hear, with times in seconds where useful: "
    "every instrument and its timbre, the drum pattern (kick placement, hats, claps, percussion), "
    "the bass pattern, the chords or harmony, vocals, effects, the swing or feel and the apparent "
    "tempo. Only then give your impression: does this read as {genre}? If not, name the style it "
    "resembles. List concretely which sounds or patterns break the {genre} illusion (for example "
    "'the chord stab is a buzzy saw lead', 'the vocal sounds like a synth', 'the hats are rigidly "
    "quantized'). Give an informational 1-10 authenticity impression and up to five concrete "
    "changes that would move it closer to {genre}. Report only what you actually hear."
)
GENRE_REFERENCE_PROMPT: Final = " (in the school of {reference})"
AB_PREFACE: Final = (
    "Two loudness-matched audio clips follow. "
    "They may differ in fidelity, mix, arrangement, or be completely identical."
)
AB_PREFACE_UNMATCHED: Final = (
    "Two audio clips follow. "
    "They may differ in fidelity, mix, level, arrangement, or be completely identical."
)
AB_QUESTION_PROMPT: Final = (
    "Listen to both completely. Describe the main audible difference, then answer: "
    "{question} Answer {tie} if the clips sound identical or have no meaningful difference."
)
PROMPT_SCHEMA_PREFACE: Final = (
    "Respond with ONLY a single valid JSON object (no markdown commentary or extra keys) "
    "matching this exact typed specification:\n"
)

JsonObject: TypeAlias = dict[str, object]
Part: TypeAlias = str | Path  # text, or a staged audio file inlined by the CLI
CommandRunner: TypeAlias = Callable[[Sequence[str]], subprocess.CompletedProcess[str]]
Sleeper: TypeAlias = Callable[[float], None]
T = TypeVar("T")
R = TypeVar("R")
E = TypeVar("E", bound=enum.Enum)


class AudioFormat(enum.StrEnum):
    WAV = WAV_MIME
    MP3 = MP3_MIME

    @property
    def suffix(self) -> str:
        return WAV_SUFFIX if self is AudioFormat.WAV else MP3_SUFFIX

    @classmethod
    def from_path(cls, path: Path) -> AudioFormat:
        suffix = path.suffix.lower()
        if (fmt := AUDIO_FORMAT_BY_SUFFIX.get(suffix)) is not None:
            return fmt
        allowed = ", ".join(sorted(AUDIO_FORMAT_BY_SUFFIX))
        raise CriticError(f"unsupported audio suffix {suffix!r} for {path} ({allowed})")


AUDIO_FORMAT_BY_SUFFIX: Final[Mapping[str, AudioFormat]] = {
    WAV_SUFFIX: AudioFormat.WAV,
    MP3_SUFFIX: AudioFormat.MP3,
}


class SchemaMode(enum.StrEnum):
    STRICT = "strict"
    PROMPT = "prompt"


DEFAULT_SCHEMA_MODE: Final = SchemaMode.STRICT


class Rest(enum.StrEnum):
    MODEL = "model"
    CONTENTS = "contents"
    PARTS = "parts"
    TEXT = "text"
    INLINE_DATA = "inline_data"
    MIME_TYPE = "mime_type"
    DATA = "data"
    GENERATION_CONFIG = "generationConfig"
    MAX_OUTPUT_TOKENS = "maxOutputTokens"
    RESPONSE_MIME_TYPE = "responseMimeType"
    RESPONSE_SCHEMA = "responseSchema"
    CANDIDATES = "candidates"
    CONTENT = "content"
    THOUGHT = "thought"
    FINISH_REASON = "finish_reason"
    FINISH_REASON_CAMEL = "finishReason"
    MODEL_VERSION = "model_version"
    MODEL_VERSION_CAMEL = "modelVersion"
    ERROR = "error"


class Schema(enum.StrEnum):
    TYPE = "type"
    FORMAT = "format"
    ENUM = "enum"
    ITEMS = "items"
    PROPERTIES = "properties"
    REQUIRED = "required"
    ORDERING = "propertyOrdering"
    MINIMUM = "minimum"
    MAXIMUM = "maximum"
    OBJECT = "OBJECT"
    ARRAY = "ARRAY"
    STRING = "STRING"
    INTEGER = "INTEGER"
    NUMBER = "NUMBER"
    BOOLEAN = "BOOLEAN"


class AnswerKey(enum.StrEnum):
    INSTRUMENTS = "instruments_heard"
    RHYTHM_GROOVE = "rhythm_and_groove"
    ISSUES = "issues"
    BORING = "boring_moments"
    STRONGEST = "strongest_element"
    WEAKEST = "weakest_element"
    RATINGS = "ratings"
    SUMMARY = "summary"
    TIME_S = "time_s"
    ELEMENT = "element"
    PROBLEM = "problem"
    START_S = "start_s"
    END_S = "end_s"
    REASON = "reason"
    DIFFERENCE = "audible_difference"
    CHOICE = "preferred_clip"
    HEARD = "what_i_hear"
    IS_GENRE = "is_intended_genre"
    SOUNDS_LIKE = "sounds_like_genre"
    BREAKS = "what_breaks_the_genre"
    CHANGES = "top_changes"
    AUTHENTICITY = "authenticity"


class Aspect(enum.StrEnum):
    ENERGY = "energy"
    GROOVE = "groove"
    HOOK = "hook_melody"
    SOUND_QUALITY = "sound_quality"
    MIX_CLARITY = "mix_clarity"
    EXCITEMENT = "excitement"


class Element(enum.StrEnum):
    KICK = "kick"
    SUB = "sub"
    SNARE_CLAP = "snare_clap"
    HATS_CYMBALS = "hats_cymbals"
    PERCUSSION = "percussion"
    BASS = "bass"
    LEAD = "lead"
    PAD = "pad"
    CHORDS_KEYS = "chords_keys"
    ARP_PLUCK = "arp_pluck"
    VOCALS = "vocals"
    FX = "fx"
    ARRANGEMENT = "arrangement"
    FULL_MIX = "full_mix"


LOW_END_ELEMENTS: Final[frozenset[Element]] = frozenset(
    {Element.KICK, Element.BASS, Element.SUB}
)


class Choice(enum.StrEnum):
    CLIP_1 = "CLIP_1"
    CLIP_2 = "CLIP_2"
    NO_DIFFERENCE = "NO_DIFFERENCE"


class Order(enum.StrEnum):
    A_FIRST = "A_first"
    B_FIRST = "B_first"


class Verdict(enum.StrEnum):
    A = "A"
    B = "B"
    INCONCLUSIVE = "inconclusive"


class Status(enum.StrEnum):
    OK = "ok"
    INCONCLUSIVE = "inconclusive"
    UNRELIABLE = "unreliable"


class ControlMode(enum.StrEnum):
    OFF = "off"
    ON = "on"


class Command(enum.StrEnum):
    DESCRIBE = "describe"
    INVENTORY = "inventory"
    GENRE = "genre"
    AB = "ab"
    SXS = "sxs"


class SxsWindowSource(enum.StrEnum):
    EVEN_GRID = "even_grid"
    SHORT_CLIP = "short_clip"
    SUGGESTED = "suggested"
    WORST_BAR = "worst_bar"


class SxsOutcome(enum.StrEnum):
    CANDIDATE = "candidate"
    REFERENCE = "reference"
    TIE = "tie"
    INCONCLUSIVE = "inconclusive"


class ExitCode(enum.IntEnum):
    OK = 0
    INCONCLUSIVE = 1
    ERROR = 2


class Question(enum.Enum):
    BETTER_OVERALL = (
        "better_overall",
        "Which clip is better overall, as finished music?",
    )
    MORE_EXCITING = ("more_exciting", "Which clip is more exciting and energetic?")
    CLEARER_MIX = (
        "clearer_mix",
        "Which clip has the clearer mix, with every part distinct?",
    )
    BETTER_SOUND_DESIGN = (
        "better_sound_design",
        "Which clip has the better sound design (richer, more polished synths and drums)?",
    )
    BETTER_SOUND_QUALITY = (
        "better_sound_quality",
        "Which clip has cleaner audio fidelity (free of clipping, distortion, muffling, or harsh artifacts)?",
    )
    PRODUCTION_PARITY = (
        "production_parity",
        "Which clip has more polished production, balanced frequency spectrum, and cohesive mix?",
    )

    def __init__(self, slug: str, prompt: str) -> None:
        self.slug = slug
        self.prompt = prompt


QUESTION_BY_SLUG: Final = {question.slug: question for question in Question}
CONTROL_QUESTION: Final = Question.BETTER_SOUND_QUALITY


class CriticError(Exception):
    pass


class TransientError(CriticError):
    pass


class MalformedOutputError(CriticError):
    pass


@dataclasses.dataclass(frozen=True, slots=True)
class ClipWindow:
    start_s: float
    duration_s: float

    @classmethod
    def parse(cls, spec: str) -> ClipWindow:
        pieces = spec.split(WINDOW_SEPARATOR)
        if len(pieces) != 2 or not pieces[0].strip() or not pieces[1].strip():
            raise ValueError(f"expected START_S:DURATION_S, got {spec!r}")
        start_s, duration_s = float(pieces[0]), float(pieces[1])
        if not (math.isfinite(start_s) and math.isfinite(duration_s)):
            raise ValueError(f"window bounds must be finite, got {spec!r}")
        if start_s < 0.0 or duration_s <= 0.0:
            raise ValueError(f"invalid window bounds {start_s:g}:{duration_s:g}")
        return cls(start_s=start_s, duration_s=duration_s)


def expect(value: object, kind: type[T], what: str) -> T:
    if isinstance(value, bool) or not isinstance(value, kind):
        raise MalformedOutputError(f"{what}: expected {kind.__name__}, got {value!r}")
    return value


def _expect_bool(value: object, what: str) -> bool:
    if not isinstance(value, bool):
        raise MalformedOutputError(f"{what}: expected bool, got {value!r}")
    return value


def _expect_raw_time_s(value: object, what: str, duration_s: float) -> float:
    """Validate `0.0 <= value <= duration_s + TIME_RANGE_SLACK_S` without clamping."""
    limit_s = max(0.0, duration_s) + TIME_RANGE_SLACK_S
    valid = (
        not isinstance(value, bool)
        and isinstance(value, int | float)
        and math.isfinite(value)
        and 0.0 <= float(value) <= limit_s
    )
    if not valid:
        raise MalformedOutputError(f"{what}: expected [0, {limit_s:g}], got {value!r}")
    return float(value)


def _expect_time_s(value: object, what: str, duration_s: float) -> float:
    return min(_expect_raw_time_s(value, what, duration_s), max(0.0, duration_s))


def _expect_rating(value: object, what: str) -> int:
    if isinstance(value, float) and math.isfinite(value) and value.is_integer():
        value = int(value)
    if (
        isinstance(value, bool)
        or not isinstance(value, int)
        or not RATING_MIN <= value <= RATING_MAX
    ):
        raise MalformedOutputError(
            f"{what}: expected {RATING_MIN}-{RATING_MAX}, got {value!r}"
        )
    return value


def _expect_enum(kind: type[E], value: object, what: str) -> E:
    try:
        return kind(value)
    except ValueError as err:
        allowed = [member.value for member in kind]
        raise MalformedOutputError(f"{what}: {value!r} not in {allowed}") from err


def _expect_objects(answer: JsonObject, key: AnswerKey) -> list[JsonObject]:
    return [expect(item, dict, key) for item in expect(answer.get(key), list, key)]


def _expect_strings(answer: JsonObject, key: AnswerKey) -> tuple[str, ...]:
    return tuple(expect(item, str, key) for item in expect(answer.get(key), list, key))


@dataclasses.dataclass(frozen=True, slots=True)
class DspGrounding:
    approx_lufs: float
    peak_dbfs: float
    low_end_energy_share: float
    top_end_energy_share: float
    sub_63hz_rel_1khz_db: float | None
    bass_125hz_rel_1khz_db: float | None
    high_8khz_rel_1khz_db: float | None
    strong_low_end: bool
    strong_top_end: bool


@dataclasses.dataclass(frozen=True, slots=True)
class Issue:
    time_s: float
    element: Element
    problem: str
    dsp_contradicted: bool = False
    dsp_note: str | None = None

    @classmethod
    def parse(cls, raw: JsonObject, duration_s: float) -> Issue:
        ts_k, el_k, pr_k = AnswerKey.TIME_S, AnswerKey.ELEMENT, AnswerKey.PROBLEM
        return cls(
            time_s=_expect_time_s(raw.get(ts_k), ts_k, duration_s),
            element=_expect_enum(Element, raw.get(el_k), el_k),
            problem=expect(raw.get(pr_k), str, pr_k),
        )


@dataclasses.dataclass(frozen=True, slots=True)
class ContradictedIssue:
    trial: int
    time_s: float
    element: Element
    problem: str
    dsp_note: str


@dataclasses.dataclass(frozen=True, slots=True)
class BoringMoment:
    start_s: float
    end_s: float
    reason: str

    @classmethod
    def parse(cls, raw: JsonObject, duration_s: float) -> BoringMoment:
        start_raw = _expect_raw_time_s(
            raw.get(AnswerKey.START_S), AnswerKey.START_S, duration_s
        )
        end_raw = _expect_raw_time_s(
            raw.get(AnswerKey.END_S), AnswerKey.END_S, duration_s
        )
        if end_raw < start_raw:
            raise MalformedOutputError(f"boring moment ends before it starts: {raw!r}")
        cap = max(0.0, duration_s)
        reason = expect(raw.get(AnswerKey.REASON), str, AnswerKey.REASON)
        return cls(min(start_raw, cap), min(end_raw, cap), reason)


@dataclasses.dataclass(frozen=True, slots=True)
class DescribeTrial:
    instruments_heard: tuple[str, ...]
    ratings: Mapping[str, int]
    strongest: Element
    weakest: Element
    issues: tuple[Issue, ...]
    boring: tuple[BoringMoment, ...]
    summary: str

    @classmethod
    def parse(cls, answer: JsonObject, duration_s: float) -> DescribeTrial:
        rmap = expect(answer.get(AnswerKey.RATINGS), dict, AnswerKey.RATINGS)
        st_k, wk_k, sm_k = AnswerKey.STRONGEST, AnswerKey.WEAKEST, AnswerKey.SUMMARY
        return cls(
            instruments_heard=_expect_strings(answer, AnswerKey.INSTRUMENTS),
            ratings={a.value: _expect_rating(rmap.get(a), a) for a in Aspect},
            strongest=_expect_enum(Element, answer.get(st_k), st_k),
            weakest=_expect_enum(Element, answer.get(wk_k), wk_k),
            issues=tuple(
                Issue.parse(r, duration_s)
                for r in _expect_objects(answer, AnswerKey.ISSUES)
            ),
            boring=tuple(
                BoringMoment.parse(r, duration_s)
                for r in _expect_objects(answer, AnswerKey.BORING)
            ),
            summary=expect(answer.get(sm_k), str, sm_k),
        )


@dataclasses.dataclass(frozen=True, slots=True)
class InventoryTrial:
    instruments_heard: tuple[str, ...]
    rhythm_and_groove: str
    issues: tuple[Issue, ...]
    summary: str

    @classmethod
    def parse(cls, answer: JsonObject, duration_s: float) -> InventoryTrial:
        rg_k, sm_k = AnswerKey.RHYTHM_GROOVE, AnswerKey.SUMMARY
        issues = [
            Issue.parse(r, duration_s)
            for r in _expect_objects(answer, AnswerKey.ISSUES)
        ]
        return cls(
            instruments_heard=_expect_strings(answer, AnswerKey.INSTRUMENTS),
            rhythm_and_groove=expect(answer.get(rg_k), str, rg_k),
            issues=tuple(issues),
            summary=expect(answer.get(sm_k), str, sm_k),
        )


@dataclasses.dataclass(frozen=True, slots=True)
class AbTrial:
    order: Order
    choice: Choice
    pick: Verdict
    difference: str
    reason: str

    @classmethod
    def parse(cls, answer: JsonObject, order: Order) -> AbTrial:
        choice = _expect_enum(Choice, answer.get(AnswerKey.CHOICE), AnswerKey.CHOICE)
        return cls(
            order,
            choice,
            pick_for(order, choice),
            expect(answer.get(AnswerKey.DIFFERENCE), str, AnswerKey.DIFFERENCE),
            expect(answer.get(AnswerKey.REASON), str, AnswerKey.REASON),
        )


@dataclasses.dataclass(frozen=True, slots=True)
class GenreTrial:
    what_is_heard: str
    is_genre: bool
    sounds_like: str
    breaks_illusion: tuple[str, ...]
    top_changes: tuple[str, ...]
    authenticity: int

    @classmethod
    def parse(cls, answer: JsonObject) -> GenreTrial:
        like_key, auth_key = AnswerKey.SOUNDS_LIKE, AnswerKey.AUTHENTICITY
        return cls(
            what_is_heard=expect(answer.get(AnswerKey.HEARD), str, AnswerKey.HEARD),
            is_genre=_expect_bool(answer.get(AnswerKey.IS_GENRE), AnswerKey.IS_GENRE),
            sounds_like=expect(answer.get(like_key), str, like_key),
            breaks_illusion=_expect_strings(answer, AnswerKey.BREAKS),
            top_changes=_expect_strings(answer, AnswerKey.CHANGES),
            authenticity=_expect_rating(answer.get(auth_key), auth_key),
        )


@dataclasses.dataclass(frozen=True, slots=True)
class TimedNote:
    trial: int
    time_s: float
    text: str


@dataclasses.dataclass(frozen=True, slots=True)
class Recurring:
    element: Element | None
    time_s: float
    trials: int
    texts: tuple[str, ...]


@dataclasses.dataclass(frozen=True, slots=True)
class ScoreSummary:
    median: float
    low: int
    high: int

    @classmethod
    def of(cls, scores: Sequence[int]) -> ScoreSummary:
        return cls(float(statistics.median(scores)), min(scores), max(scores))


@dataclasses.dataclass(frozen=True, slots=True)
class RatingSummary:
    aspect: Aspect
    median: float
    low: int
    high: int


@dataclasses.dataclass(frozen=True, slots=True)
class AbSummary:
    verdict: Verdict
    agreement: float
    picks_a: int
    picks_b: int
    ties: int
    first_position_rate: float | None


@dataclasses.dataclass(frozen=True, slots=True)
class ControlResult:
    status: Status
    negative_passed: bool
    positive_passed: bool
    negative_summary: AbSummary
    positive_summary: AbSummary
    negative_trials: tuple[AbTrial, ...]
    positive_trials: tuple[AbTrial, ...]
    hard_clip_saturated_ratio: float
    hard_clip_rms_delta_db: float
    diagnostics: tuple[str, ...]


@dataclasses.dataclass(frozen=True, slots=True)
class DescribeReport:
    status: Status
    model: str
    clip: str
    duration_s: float
    window: ClipWindow | None = None
    control: ControlResult | None = None
    dsp_grounding: DspGrounding | None = None
    instruments_heard: tuple[str, ...] = ()
    recurring_issues: tuple[Recurring, ...] = ()
    contradicted_issues: tuple[ContradictedIssue, ...] = ()
    recurring_boring: tuple[Recurring, ...] = ()
    strongest_votes: Mapping[str, int] = dataclasses.field(default_factory=dict)
    weakest_votes: Mapping[str, int] = dataclasses.field(default_factory=dict)
    ratings_note: str = RATINGS_INFORMATIONAL_NOTE
    ratings: tuple[RatingSummary, ...] = ()
    trials: tuple[DescribeTrial, ...] = ()


@dataclasses.dataclass(frozen=True, slots=True)
class InventoryReport:
    status: Status
    model: str
    clip: str
    duration_s: float
    window: ClipWindow | None = None
    control: ControlResult | None = None
    dsp_grounding: DspGrounding | None = None
    instruments_heard: tuple[str, ...] = ()
    recurring_issues: tuple[Recurring, ...] = ()
    contradicted_issues: tuple[ContradictedIssue, ...] = ()
    trials: tuple[InventoryTrial, ...] = ()


@dataclasses.dataclass(frozen=True, slots=True)
class AbReport:
    status: Status
    model: str
    clip_a: str
    clip_b: str
    question: str
    agreement_threshold: float
    window: ClipWindow | None = None
    loudness_matched: bool = True
    matched_lufs: float | None = None
    gain_applied_a_db: float = 0.0
    gain_applied_b_db: float = 0.0
    control: ControlResult | None = None
    summary: AbSummary | None = None
    winner: str | None = None
    trials: tuple[AbTrial, ...] = ()


@dataclasses.dataclass(frozen=True, slots=True)
class GenreReport:
    status: Status
    model: str
    clip: str
    duration_s: float
    genre: str
    window: ClipWindow | None = None
    control: ControlResult | None = None
    dsp_grounding: DspGrounding | None = None
    votes_yes: int = 0
    contradicted_breaks: tuple[str, ...] = ()
    authenticity_note: str = RATINGS_INFORMATIONAL_NOTE
    authenticity: ScoreSummary | None = None
    trials: tuple[GenreTrial, ...] = ()


@dataclasses.dataclass(frozen=True, slots=True)
class DescribeOptions:
    genre: str | None = None
    context: str | None = None
    trials: int = DEFAULT_DESCRIBE_TRIALS
    control: ControlMode = ControlMode.OFF
    window: ClipWindow | None = None
    compact_wav: bool = False


@dataclasses.dataclass(frozen=True, slots=True)
class InventoryOptions:
    context: str | None = None
    trials: int = DEFAULT_DESCRIBE_TRIALS
    control: ControlMode = ControlMode.OFF
    window: ClipWindow | None = None
    compact_wav: bool = False


@dataclasses.dataclass(frozen=True, slots=True)
class GenreOptions:
    genre: str
    reference: str | None = None
    trials: int = DEFAULT_DESCRIBE_TRIALS
    control: ControlMode = ControlMode.OFF
    window: ClipWindow | None = None
    compact_wav: bool = False


@dataclasses.dataclass(frozen=True, slots=True)
class AbOptions:
    question: Question = Question.BETTER_OVERALL
    trials_per_order: int = DEFAULT_TRIALS_PER_ORDER
    agreement: float = DEFAULT_AGREEMENT
    control: ControlMode = ControlMode.ON
    loudness_match: bool = True
    match_lufs: float = DEFAULT_MATCH_LUFS
    window: ClipWindow | None = None
    compact_wav: bool = False


def _to_json_value(value: object) -> object:
    if isinstance(value, enum.StrEnum):
        return value.value
    if isinstance(value, dict):
        return {str(key): _to_json_value(val) for key, val in value.items()}
    if isinstance(value, list | tuple):
        return [_to_json_value(item) for item in value]
    return value


def _normalize_json_dict(mapping: Mapping[str, object]) -> JsonObject:
    return {str(key): _to_json_value(val) for key, val in mapping.items()}


@dataclasses.dataclass(frozen=True, slots=True)
class SxsWindowPlan:
    index: int
    start_bar: int
    end_bar: int
    bars: int
    ref_start_s: float
    cand_start_s: float
    duration_s: float
    source: SxsWindowSource
    label: str | None = None
    source_score: float | None = None


@dataclasses.dataclass(frozen=True, slots=True)
class SxsWindowDsp:
    ref_lufs: float
    cand_lufs: float
    rms_delta_db: float
    band_mae_db: float
    envelope_correlation: float


@dataclasses.dataclass(frozen=True, slots=True)
class SxsWindowResult:
    window: SxsWindowPlan
    outcome: SxsOutcome
    winner: str | None
    loudness_matched: bool
    matched_lufs: float | None
    gain_applied_ref_db: float
    gain_applied_cand_db: float
    dsp: SxsWindowDsp
    summary: AbSummary
    trials: tuple[AbTrial, ...] = ()

    def to_json_dict(self) -> JsonObject:
        return _normalize_json_dict(dataclasses.asdict(self))


@dataclasses.dataclass(frozen=True, slots=True)
class SxsReport:
    status: Status
    model: str
    ref_clip: str
    cand_clip: str
    question: str
    agreement_threshold: float
    bpm: float
    beats_per_bar: float
    bars_per_window: int
    max_windows: int
    ref_offset_s: float
    cand_offset_s: float
    ref_duration_s: float
    cand_duration_s: float
    overlap_duration_s: float
    compare_json: str | None = None
    loudness_matched: bool = True
    control: ControlResult | None = None
    candidate_wins: int = 0
    reference_wins: int = 0
    ties: int = 0
    inconclusive_windows: int = 0
    parity_rate: float = 0.0
    mean_band_mae_db: float | None = None
    mean_envelope_correlation: float | None = None
    planned_windows: tuple[SxsWindowPlan, ...] = ()
    windows: tuple[SxsWindowResult, ...] = ()

    def to_json_dict(self) -> JsonObject:
        return _normalize_json_dict(dataclasses.asdict(self))


@dataclasses.dataclass(frozen=True, slots=True)
class SxsOptions:
    bpm: float | None = None
    beats_per_bar: float | None = None
    bars_per_window: int = DEFAULT_SXS_BARS_PER_WINDOW
    max_windows: int = DEFAULT_SXS_MAX_WINDOWS
    ref_offset_s: float | None = None
    cand_offset_s: float | None = None
    compare_json: Path | None = None
    question: Question = Question.BETTER_OVERALL
    trials_per_order: int = DEFAULT_TRIALS_PER_ORDER
    agreement: float = DEFAULT_AGREEMENT
    control: ControlMode = ControlMode.ON
    loudness_match: bool = True
    match_lufs: float = DEFAULT_MATCH_LUFS
    compact_wav: bool = False


def _object_schema(properties: Mapping[str, JsonObject]) -> JsonObject:
    """Every property is required and generated in order (observations before scores)."""
    names = list(properties)
    return {
        Schema.TYPE: Schema.OBJECT,
        Schema.PROPERTIES: dict(properties),
        Schema.REQUIRED: names,
        Schema.ORDERING: names,
    }


def _enum_schema(kind: type[enum.StrEnum]) -> JsonObject:
    return {
        Schema.TYPE: Schema.STRING,
        Schema.FORMAT: ENUM_FORMAT,
        Schema.ENUM: list(kind),
    }


_TEXT_SCHEMA: Final[JsonObject] = {Schema.TYPE: Schema.STRING}
_TEXT_LIST_SCHEMA: Final[JsonObject] = {
    Schema.TYPE: Schema.ARRAY,
    Schema.ITEMS: _TEXT_SCHEMA,
}
_TIME_S_SCHEMA: Final[JsonObject] = {Schema.TYPE: Schema.NUMBER, Schema.MINIMUM: 0.0}
_RATING_SCHEMA: Final[JsonObject] = {
    Schema.TYPE: Schema.INTEGER,
    Schema.MINIMUM: RATING_MIN,
    Schema.MAXIMUM: RATING_MAX,
}


def _issues_array_schema() -> JsonObject:
    item = _object_schema(
        {
            AnswerKey.TIME_S: _TIME_S_SCHEMA,
            AnswerKey.ELEMENT: _enum_schema(Element),
            AnswerKey.PROBLEM: _TEXT_SCHEMA,
        }
    )
    return {Schema.TYPE: Schema.ARRAY, Schema.ITEMS: item}


def describe_schema() -> JsonObject:
    """Constant FST-safe schema for `describe` (no per-duration float bounds)."""
    boring = _object_schema(
        {
            AnswerKey.START_S: _TIME_S_SCHEMA,
            AnswerKey.END_S: _TIME_S_SCHEMA,
            AnswerKey.REASON: _TEXT_SCHEMA,
        }
    )
    elem = _enum_schema(Element)
    ratings = _object_schema({a.value: dict(_RATING_SCHEMA) for a in Aspect})
    return _object_schema(
        {
            AnswerKey.INSTRUMENTS: dict(_TEXT_LIST_SCHEMA),
            AnswerKey.ISSUES: _issues_array_schema(),
            AnswerKey.BORING: {Schema.TYPE: Schema.ARRAY, Schema.ITEMS: boring},
            AnswerKey.STRONGEST: elem,
            AnswerKey.WEAKEST: dict(elem),
            AnswerKey.RATINGS: ratings,
            AnswerKey.SUMMARY: dict(_TEXT_SCHEMA),
        }
    )


def inventory_schema() -> JsonObject:
    """Constant FST-safe schema for `inventory` (literal observations + issues only)."""
    return _object_schema(
        {
            AnswerKey.INSTRUMENTS: dict(_TEXT_LIST_SCHEMA),
            AnswerKey.RHYTHM_GROOVE: dict(_TEXT_SCHEMA),
            AnswerKey.ISSUES: _issues_array_schema(),
            AnswerKey.SUMMARY: dict(_TEXT_SCHEMA),
        }
    )


def ab_schema() -> JsonObject:
    """Constant FST-safe schema for counterbalanced `ab` and `--control` trials."""
    return _object_schema(
        {
            AnswerKey.DIFFERENCE: dict(_TEXT_SCHEMA),
            AnswerKey.CHOICE: _enum_schema(Choice),
            AnswerKey.REASON: dict(_TEXT_SCHEMA),
        }
    )


def genre_schema() -> JsonObject:
    """Constant FST-safe schema for `genre`: literal observations first, notes second."""
    return _object_schema(
        {
            AnswerKey.HEARD: dict(_TEXT_SCHEMA),
            AnswerKey.IS_GENRE: {Schema.TYPE: Schema.BOOLEAN},
            AnswerKey.SOUNDS_LIKE: dict(_TEXT_SCHEMA),
            AnswerKey.BREAKS: dict(_TEXT_LIST_SCHEMA),
            AnswerKey.AUTHENTICITY: dict(_RATING_SCHEMA),
            AnswerKey.CHANGES: dict(_TEXT_LIST_SCHEMA),
        }
    )


def _render_schema_node(node: JsonObject) -> str:
    kind = node.get(Schema.TYPE)
    if kind == Schema.OBJECT:
        props = expect(node.get(Schema.PROPERTIES), dict, Schema.PROPERTIES)
        order = node.get(Schema.ORDERING)
        keys = list(order) if isinstance(order, list) else list(props)
        entries = [
            f'"{key}": {_render_schema_node(expect(props[key], dict, str(key)))}'
            for key in keys
        ]
        return "{" + ", ".join(entries) + "}"
    if kind == Schema.ARRAY:
        item = expect(node.get(Schema.ITEMS), dict, Schema.ITEMS)
        return f"[{_render_schema_node(item)}]"
    if kind == Schema.STRING:
        enum_vals = node.get(Schema.ENUM)
        if isinstance(enum_vals, list):
            return " | ".join(f'"{val}"' for val in enum_vals)
        return "string"
    if kind == Schema.INTEGER:
        low, high = node.get(Schema.MINIMUM), node.get(Schema.MAXIMUM)
        if low is not None and high is not None:
            return f"integer({low}..{high})"
        return "integer"
    if kind == Schema.NUMBER:
        low = node.get(Schema.MINIMUM)
        return f"number(>={low:g})" if isinstance(low, int | float) else "number"
    if kind == Schema.BOOLEAN:
        return "boolean"
    raise CriticError(f"unsupported schema node type: {kind!r}")


def format_prompt_schema(schema: JsonObject) -> str:
    """Render a compact typed JSON specification for `--schema-mode prompt`."""
    return f"{PROMPT_SCHEMA_PREFACE}{_render_schema_node(schema)}"


def pick_for(order: Order, choice: Choice) -> Verdict:
    """Map a positional answer back to the file it names."""
    if choice is Choice.NO_DIFFERENCE:
        return Verdict.INCONCLUSIVE
    return (
        Verdict.A
        if (choice is Choice.CLIP_1) == (order is Order.A_FIRST)
        else Verdict.B
    )


AnyReport: TypeAlias = (
    DescribeReport | InventoryReport | GenreReport | AbReport | SxsReport
)
