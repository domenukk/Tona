#!/usr/bin/env python3
"""Second pair of ears: calibrated, loudness-matched, DSP-grounded listening via `generate`.

Stages `.wav` or `.mp3` clips into a clean temporary directory (optional
`--window START_S:DURATION_S`, `--compact-wav`, and `--no-response-schema`) and aggregates trials:

  describe CLIP [--genre G] [--context TEXT] [--trials K]    inventory, DSP-verified issues, notes
  inventory CLIP [--context TEXT] [--trials K]               literal instruments, rhythm & issues
  genre CLIP --genre G [--reference ARTISTS] [--trials K]    literal inventory + advisory genre notes
  ab CLIP_A CLIP_B [--question Q] [--trials-per-order N]     loudness-matched counterbalanced A/B
  sxs REF_CLIP CAND_CLIP [--bpm B] [--compare-json PATH]     bar-aligned multi-window SxS scoreboard

Safeguards:
- `ab` normalizes both clips to `-18.0 LUFS` (BS.1770 gated, symmetric `0.96` peak ceiling) by
  default (`--no-loudness-match` to opt out), removing Fletcher-Munson loudness bias.
- `--control` (default on for `ab`; `--no-control` to disable) runs a two-sided known-answer gate:
  identical-pair negative control (`NO_DIFFERENCE` 2/2) + RMS-matched hard-clip positive control
  (clean clip wins 2/2); failing either yields `status: unreliable` (exit code 1).
- `describe`, `inventory`, and `genre` tag low-end presence/weight absence claims contradicted by
  audible `< 150 Hz` energy (`>= 30%` or active `63 Hz >= +2.0 dB` re `1 kHz`), separating them
  into `contradicted_issues`. Ratings and genre votes are informational only (never exit 1).

Exit codes: 0 ok, 1 inconclusive `ab` or unreliable `--control`, 2 usage or backend error.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import logging
import math
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from collections import Counter
from collections.abc import Callable, Iterable, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Final

import audio_signal as sig
import listen_critic_schema as sc
import listen_critic_sxs as sxs_mod
from listen_critic_dsp import (
    collect_contradicted_breaks,
    collect_contradicted_issues,
    decode_pcm,
    format_dsp_lines,
    ground_issues_with_dsp,
    hard_clipped_copy,
    has_hidden_path_segment,
    loudness_match_pair,
    measure_dsp_grounding,
    safe_temp_root,
    stage_clip,
    validate_staged_media_path,
)
from listen_critic_http import (
    DEFAULT_GEMINI_BASE_URL,
    DEFAULT_OPENAI_BASE_URL,
    GEMINI_API_KEY_ENV,
    GEMINI_BASE_URL_ENV,
    GOOGLE_API_KEY_ENV,
    OPENAI_API_KEY_ENV,
    OPENAI_BASE_URL_ENV,
    VIBE_PROXY_URL_ENV,
    BackendKind,
    CriticBackend,
    HttpGeminiBackend,
    HttpOpenAiBackend,
    HttpTransport,
    select_auto_backend_kind,
    urllib_transport,
)
from listen_critic_schema import (
    AudioFormat,
    Choice,
    ControlMode,
    CriticError,
    JsonObject,
    MalformedOutputError,
    Rest,
    SchemaMode,
    Status,
    TransientError,
    Verdict,
    expect,
)

_EMPTY_LIST_LINE: Final = "  none"
_SUMMARY_TEXT_LIMIT: Final = 160


def _run_subprocess(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
    timeout_s = sc.CLI_TIMEOUT_S + sc.SUBPROCESS_GRACE_S
    try:
        return subprocess.run(
            list(argv), capture_output=True, text=True, check=False, timeout=timeout_s
        )
    except subprocess.TimeoutExpired as err:
        raise TransientError(f"{argv[0]} timed out after {err.timeout}s") from err
    except OSError as err:
        raise CriticError(f"cannot run {argv[0]}: {err}") from err


def classify_failure(detail: str) -> CriticError:
    lowered = detail.lower()
    is_transient = any(marker in lowered for marker in sc.TRANSIENT_ERROR_MARKERS)
    return TransientError(detail) if is_transient else CriticError(detail)


def parse_cli_output(done: subprocess.CompletedProcess[str]) -> JsonObject:
    try:
        payload = json.loads(done.stdout)
    except json.JSONDecodeError as err:
        detail = done.stderr.strip() or done.stdout.strip()
        raise classify_failure(
            f"exit {done.returncode}, non-JSON output: {detail}"
        ) from err
    if not isinstance(payload, dict):
        raise CriticError(f"exit {done.returncode}, unexpected output: {payload!r}")
    if Rest.ERROR in payload or done.returncode != 0:
        detail = payload.get(Rest.ERROR) or done.stderr.strip()
        raise classify_failure(f"exit {done.returncode}: {detail}")
    return payload


def answer_text(response: JsonObject) -> str:
    candidates = expect(response.get(Rest.CANDIDATES), list, Rest.CANDIDATES)
    if not candidates:
        raise MalformedOutputError(f"response has no candidates: {response!r}")
    cand = expect(candidates[0], dict, Rest.CANDIDATES)
    finish = cand.get(Rest.FINISH_REASON) or cand.get(Rest.FINISH_REASON_CAMEL)
    if finish != sc.FINISH_REASON_STOP:
        raise MalformedOutputError(f"stopped with {Rest.FINISH_REASON}={finish!r}")
    content = expect(cand.get(Rest.CONTENT), dict, Rest.CONTENT)
    parts = [
        expect(item, dict, Rest.PARTS)
        for item in expect(content.get(Rest.PARTS), list, Rest.PARTS)
    ]
    texts = [
        expect(p.get(Rest.TEXT), str, Rest.TEXT)
        for p in parts
        if Rest.TEXT in p and not p.get(Rest.THOUGHT)
    ]
    if not texts:
        raise MalformedOutputError("response has no answer text")
    return "".join(texts)


def strip_json_fences(text: str) -> str:
    trimmed = text.strip()
    start = trimmed.find(sc.FENCE_MARKER)
    if start == -1 or (start > 0 and trimmed.startswith("{")):
        return trimmed
    fenced = trimmed[start:]
    newline = fenced.find("\n")
    if newline == -1:
        return trimmed
    header = fenced[len(sc.FENCE_MARKER) : newline].strip()
    if header and not header.isalpha():
        return trimmed
    body = fenced[newline + 1 :]
    close = body.rfind(sc.FENCE_MARKER)
    if close == -1:
        return body.strip()
    candidate = body[:close]
    on_fence_line = candidate.rsplit("\n", 1)[-1].strip() == ""
    return (
        candidate if on_fence_line or candidate.rstrip().endswith("}") else body
    ).strip()


def parse_answer(text: str) -> JsonObject:
    try:
        return expect(json.loads(strip_json_fences(text)), dict, "answer")
    except json.JSONDecodeError as err:
        raise MalformedOutputError(f"answer is not JSON: {text!r}") from err


def with_retries(action: Callable[[], sc.T], label: str, sleeper: sc.Sleeper) -> sc.T:
    for attempt in range(1, sc.MAX_ATTEMPTS):
        try:
            return action()
        except TransientError as err:
            delay_s = sc.BACKOFF_BASE_S * sc.BACKOFF_FACTOR ** (attempt - 1)
            msg = "%s: attempt %d/%d failed, retrying in %.0fs: %s"
            sc.LOG.warning(msg, label, attempt, sc.MAX_ATTEMPTS, delay_s, err)
            sleeper(delay_s)
    try:
        return action()
    except TransientError as err:
        sc.LOG.error("%s: giving up after %d attempts: %s", label, sc.MAX_ATTEMPTS, err)
        raise


def _model_name(name: str) -> str:
    return name if name.startswith(sc.MODEL_PREFIX) else f"{sc.MODEL_PREFIX}{name}"


def resolve_generate_cli(
    explicit: str | None = None, *, require_executable: bool = True
) -> str:
    """Resolve critic CLI from `--generate-cli`, `$TONA_CRITIC_CLI`, or `PATH`."""
    if explicit is not None:
        cli = explicit.strip()
        if not cli:
            raise CriticError("--generate-cli must not be empty")
        if not require_executable:
            return cli
        if (found := shutil.which(cli)) is not None:
            return found
        raise CriticError(f"--generate-cli is not an executable file or command: {cli}")
    env_cli = os.environ.get(sc.CRITIC_CLI_ENV, "").strip()
    if env_cli:
        if (found := shutil.which(env_cli)) is not None:
            return found
        raise CriticError(
            f"${sc.CRITIC_CLI_ENV}={env_cli!r} is not an executable file or command"
        )
    if (found := shutil.which(sc.DEFAULT_CLI_NAME)) is not None:
        return found
    raise CriticError(
        f"no critic CLI found: pass --generate-cli, set ${sc.CRITIC_CLI_ENV}, "
        f"or put {sc.DEFAULT_CLI_NAME!r} on PATH"
    )


def build_request(
    model: str,
    parts: Sequence[sc.Part],
    schema: JsonObject,
    *,
    max_output_tokens: int = sc.DEFAULT_MAX_OUTPUT_TOKENS,
    schema_mode: SchemaMode = sc.DEFAULT_SCHEMA_MODE,
) -> JsonObject:
    lo, hi = sc.MIN_MAX_OUTPUT_TOKENS, sc.MAX_OUTPUT_TOKENS_LIMIT
    if not lo <= max_output_tokens <= hi:
        raise CriticError(f"max_output_tokens must be in [{lo}, {hi}]")
    wire: list[JsonObject] = [
        _inline_audio_part(p) if isinstance(p, Path) else {Rest.TEXT: p} for p in parts
    ]
    cfg: JsonObject = {Rest.MAX_OUTPUT_TOKENS: max_output_tokens}
    if schema_mode is SchemaMode.STRICT:
        cfg[Rest.RESPONSE_MIME_TYPE] = sc.JSON_MIME
        cfg[Rest.RESPONSE_SCHEMA] = schema
    else:
        wire.append({Rest.TEXT: sc.format_prompt_schema(schema)})
    return {
        Rest.MODEL: model,
        Rest.CONTENTS: [{Rest.PARTS: wire}],
        Rest.GENERATION_CONFIG: cfg,
    }


def _inline_audio_part(path: Path) -> JsonObject:
    return {
        Rest.INLINE_DATA: {
            Rest.MIME_TYPE: AudioFormat.from_path(path).value,
            Rest.DATA: str(path),
        }
    }


@dataclasses.dataclass(slots=True)
class GenerateBackend:
    cli: str
    workdir: Path
    runner: sc.CommandRunner = _run_subprocess
    sleeper: sc.Sleeper = time.sleep
    model: str | None = None
    max_output_tokens: int = sc.DEFAULT_MAX_OUTPUT_TOKENS
    schema_mode: SchemaMode = sc.DEFAULT_SCHEMA_MODE
    prod: bool = False
    quota_bucket: str | None = None

    def __post_init__(self) -> None:
        if has_hidden_path_segment(self.workdir.resolve()):
            raise CriticError(f"workdir must not use a hidden dir: {self.workdir}")
        lo, hi = sc.MIN_MAX_OUTPUT_TOKENS, sc.MAX_OUTPUT_TOKENS_LIMIT
        if not lo <= self.max_output_tokens <= hi:
            raise CriticError(
                f"max_output_tokens out of range: {self.max_output_tokens}"
            )
        if self.quota_bucket is not None and not self.quota_bucket.strip():
            raise CriticError("quota_bucket must not be empty")

    def gateway_flags(self) -> list[str]:
        flags: list[str] = [sc.CLI_PROD_FLAG] if self.prod else []
        if self.quota_bucket is not None:
            flags.append(f"{sc.CLI_QUOTA_BUCKET_PREFIX}{self.quota_bucket}")
        return flags

    def resolve_model(self) -> str:
        if self.model is None:
            argv = [self.cli, *self.gateway_flags(), *sc.CLI_PROBE_ARGS]
            probe = with_retries(
                lambda: parse_cli_output(self.runner(argv)), "probe", self.sleeper
            )
            ver = probe.get(Rest.MODEL_VERSION) or probe.get(Rest.MODEL_VERSION_CAMEL)
            self.model = _model_name(expect(ver, str, Rest.MODEL_VERSION))
            sc.LOG.info("CLI default model: %s", self.model)
        return self.model

    def ask(
        self, parts: Sequence[sc.Part], schema: JsonObject, label: str
    ) -> JsonObject:
        safe: list[sc.Part] = [
            validate_staged_media_path(p, self.workdir) if isinstance(p, Path) else p
            for p in parts
        ]
        req = build_request(
            self.resolve_model(),
            safe,
            schema,
            max_output_tokens=self.max_output_tokens,
            schema_mode=self.schema_mode,
        )
        fd, req_path = tempfile.mkstemp(
            suffix=sc.REQUEST_SUFFIX, dir=self.workdir.resolve()
        )
        with open(fd, "w", encoding="utf-8") as stream:
            json.dump(req, stream)
        argv = [
            self.cli,
            sc.CLI_TIMEOUT_FLAG,
            *self.gateway_flags(),
            sc.CLI_REQUEST_FLAG,
            req_path,
        ]

        def call() -> JsonObject:
            return parse_answer(answer_text(parse_cli_output(self.runner(argv))))

        return with_retries(call, label, self.sleeper)

    def checked_run(self, argv: Sequence[str]) -> str:
        done = self.runner(argv)
        if done.returncode != 0:
            raise CriticError(
                f"{argv[0]} failed (exit {done.returncode}): {done.stderr.strip()}"
            )
        return done.stdout


def _aggregate_instruments(
    trials: Sequence[sc.DescribeTrial | sc.InventoryTrial],
) -> tuple[str, ...]:
    counts: Counter[str] = Counter()
    labels: dict[str, str] = {}
    for trial in trials:
        seen: set[str] = set()
        for raw in trial.instruments_heard:
            if name := raw.strip():
                key = name.casefold()
                labels.setdefault(key, name)
                seen.add(key)
        counts.update(seen)
    return tuple(labels[key] for key, _ in counts.most_common())


def summarize_ab(trials: Sequence[sc.AbTrial], threshold: float) -> sc.AbSummary:
    picks = Counter(t.pick for t in trials)
    pa, pb = picks[Verdict.A], picks[Verdict.B]
    decisive = pa + pb
    firsts = sum(1 for t in trials if t.choice is Choice.CLIP_1)
    agree = max(pa, pb) / len(trials) if trials else 0.0
    lead = Verdict.A if pa > pb else (Verdict.B if pb > pa else Verdict.INCONCLUSIVE)
    verdict = lead if agree >= threshold else Verdict.INCONCLUSIVE
    bias = firsts / decisive if decisive else None
    return sc.AbSummary(verdict, agree, pa, pb, picks[Verdict.INCONCLUSIVE], bias)


def cluster_recurring(
    notes: Iterable[sc.TimedNote], element: sc.Element | None = None
) -> list[sc.Recurring]:
    clusters: list[list[sc.TimedNote]] = []
    for n in sorted(notes, key=lambda item: item.time_s):
        if clusters and n.time_s - clusters[-1][0].time_s <= sc.ISSUE_TIME_TOLERANCE_S:
            clusters[-1].append(n)
        else:
            clusters.append([n])
    return [
        sc.Recurring(
            element,
            float(statistics.median(n.time_s for n in c)),
            k,
            tuple(n.text for n in c),
        )
        for c in clusters
        if (k := len({n.trial for n in c})) >= sc.MIN_RECURRING_TRIALS
    ]


def recurring_issues(
    trials: Sequence[sc.DescribeTrial | sc.InventoryTrial],
) -> list[sc.Recurring]:
    grouped: dict[sc.Element, list[sc.TimedNote]] = {}
    for idx, trial in enumerate(trials):
        for issue in trial.issues:
            if not issue.dsp_contradicted:
                grouped.setdefault(issue.element, []).append(
                    sc.TimedNote(idx, issue.time_s, issue.problem)
                )
    found = [r for el, notes in grouped.items() for r in cluster_recurring(notes, el)]
    return sorted(found, key=lambda r: r.time_s)


def _recurring_boring(trials: Sequence[sc.DescribeTrial]) -> list[sc.Recurring]:
    return cluster_recurring(
        sc.TimedNote(i, m.start_s, f"{m.start_s:.1f}-{m.end_s:.1f}s {m.reason}")
        for i, t in enumerate(trials)
        for m in t.boring
    )


def summarize_ratings(trials: Sequence[sc.DescribeTrial]) -> list[sc.RatingSummary]:
    return [
        sc.RatingSummary(a, float(statistics.median(vs)), min(vs), max(vs))
        for a in sc.Aspect
        if (vs := [t.ratings[a.value] for t in trials])
    ]


def _element_votes(elements: Iterable[sc.Element]) -> dict[str, int]:
    return {el.value: n for el, n in Counter(elements).most_common()}


@dataclasses.dataclass(frozen=True, slots=True)
class Session:
    backend: CriticBackend
    parallel: int

    def map(self, task: Callable[[sc.T], sc.R], items: Sequence[sc.T]) -> list[sc.R]:
        with ThreadPoolExecutor(max_workers=self.parallel) as pool:
            return list(pool.map(task, items))


def _run_ab_trials(
    session: Session,
    clip_a: Path,
    clip_b: Path,
    question: sc.Question,
    per_order: int,
    *,
    label_prefix: str = "ab",
    loudness_matched: bool = True,
) -> list[sc.AbTrial]:
    schema = sc.ab_schema()
    preface = sc.AB_PREFACE if loudness_matched else sc.AB_PREFACE_UNMATCHED
    ask = sc.AB_QUESTION_PROMPT.format(
        question=question.prompt, tie=Choice.NO_DIFFERENCE
    )

    def trial(order: sc.Order) -> sc.AbTrial:
        c1, c2 = (clip_a, clip_b) if order is sc.Order.A_FIRST else (clip_b, clip_a)
        parts: list[sc.Part] = [
            preface,
            f"{Choice.CLIP_1}:",
            c1,
            f"{Choice.CLIP_2}:",
            c2,
            ask,
        ]
        return sc.AbTrial.parse(
            session.backend.ask(
                parts, schema, f"{label_prefix} {question.slug} {order}"
            ),
            order,
        )

    return session.map(trial, list(sc.Order) * per_order)


def _negative_control_diagnostic(
    trials: Sequence[sc.AbTrial], summary: sc.AbSummary
) -> str | None:
    decisive = summary.picks_a + summary.picks_b
    if trials and decisive == 0 and summary.ties == len(trials):
        return None
    for ch, pos in ((Choice.CLIP_1, "first"), (Choice.CLIP_2, "second")):
        if trials and all(t.choice is ch for t in trials):
            return (
                f"negative identical-pair control failed: pure {pos}-position bias "
                f"(picked {ch} on {len(trials)}/{len(trials)} identical trials)"
            )
    return (
        f"negative identical-pair control failed: decisive pick on {decisive}/"
        f"{len(trials)} identical trials (expected all {Choice.NO_DIFFERENCE})"
    )


def _run_control(session: Session, staged: Path) -> sc.ControlResult:
    """Two-sided gate: identical pair must tie 2/2 and clean beat hard-clip 2/2."""
    ext = AudioFormat.from_path(staged).suffix
    twin = session.backend.workdir.resolve() / f"{sc.CONTROL_IDENTICAL_STEM}{ext}"
    shutil.copy2(staged, twin)
    degraded, sat, delta_db = hard_clipped_copy(session.backend, staged)
    q, n = sc.CONTROL_QUESTION, sc.CONTROL_TRIALS_PER_ORDER

    neg = _run_ab_trials(session, staged, twin, q, n, label_prefix="control_negative")
    neg_sum = summarize_ab(neg, sc.MAX_AGREEMENT)
    neg_diag = _negative_control_diagnostic(neg, neg_sum)
    neg_ok = neg_diag is None

    pos = _run_ab_trials(
        session, staged, degraded, q, n, label_prefix="control_positive"
    )
    pos_sum = summarize_ab(pos, sc.MAX_AGREEMENT)
    pos_ok = bool(pos) and pos_sum.verdict is Verdict.A and pos_sum.picks_a == len(pos)

    diags: list[str] = [neg_diag] if neg_diag is not None else []
    if not pos_ok:
        sat_pct = sat * sc.PERCENT_SCALE
        diags.append(
            f"positive hard-clip control failed: clean clip won {pos_sum.picks_a}/"
            f"{len(pos)} (expected {len(pos)}/{len(pos)};"
            f" sat={sat_pct:.1f}%, rms_delta {delta_db:+.2f} dB)"
        )
    status = Status.OK if (neg_ok and pos_ok) else Status.UNRELIABLE
    nt, pt, dt = tuple(neg), tuple(pos), tuple(diags)
    return sc.ControlResult(
        status, neg_ok, pos_ok, neg_sum, pos_sum, nt, pt, sat, delta_db, dt
    )


def _prepare_clip(
    session: Session,
    clip: Path,
    window: sc.ClipWindow | None,
    compact_wav: bool,
    control_mode: ControlMode,
) -> tuple[Path, str, float, sc.ControlResult | None, sc.DspGrounding]:
    slot = sc.CLIP_SLOT_SINGLE
    staged = stage_clip(
        session.backend, clip, slot, window=window, compact_wav=compact_wav
    )
    pcm = decode_pcm(session.backend, staged, slot)
    dsp = measure_dsp_grounding(pcm)
    model = session.backend.resolve_model()
    ctrl = _run_control(session, staged) if control_mode is ControlMode.ON else None
    return staged, model, round(pcm.duration_s, sig.DB_DECIMALS), ctrl, dsp


def describe_command(
    session: Session, clip: Path, options: sc.DescribeOptions
) -> sc.DescribeReport:
    staged, model, dur, ctrl, dsp = _prepare_clip(
        session, clip, options.window, options.compact_wav, options.control
    )
    if ctrl is not None and ctrl.status is Status.UNRELIABLE:
        return sc.DescribeReport(
            Status.UNRELIABLE, model, str(clip), dur, options.window, ctrl, dsp
        )
    parts: list[sc.Part] = [staged, sc.DESCRIBE_PROMPT.format(duration_s=dur)]
    if options.genre:
        parts.append(sc.GENRE_CONTEXT_PROMPT.format(genre=options.genre))
    if options.context:
        parts.append(sc.CONTEXT_PROMPT.format(context=options.context))
    schema = sc.describe_schema()

    def trial(i: int) -> sc.DescribeTrial:
        raw = session.backend.ask(parts, schema, f"describe {i + 1}/{options.trials}")
        t = sc.DescribeTrial.parse(raw, dur)
        return dataclasses.replace(t, issues=ground_issues_with_dsp(t.issues, dsp))

    res = session.map(trial, range(options.trials))
    base = sc.DescribeReport(
        Status.OK, model, str(clip), dur, options.window, ctrl, dsp
    )
    return dataclasses.replace(
        base,
        instruments_heard=_aggregate_instruments(res),
        recurring_issues=tuple(recurring_issues(res)),
        contradicted_issues=collect_contradicted_issues(res),
        recurring_boring=tuple(_recurring_boring(res)),
        strongest_votes=_element_votes(r.strongest for r in res),
        weakest_votes=_element_votes(r.weakest for r in res),
        ratings=tuple(summarize_ratings(res)),
        trials=tuple(res),
    )


def inventory_command(
    session: Session, clip: Path, options: sc.InventoryOptions
) -> sc.InventoryReport:
    staged, model, dur, ctrl, dsp = _prepare_clip(
        session, clip, options.window, options.compact_wav, options.control
    )
    if ctrl is not None and ctrl.status is Status.UNRELIABLE:
        return sc.InventoryReport(
            Status.UNRELIABLE, model, str(clip), dur, options.window, ctrl, dsp
        )
    parts: list[sc.Part] = [staged, sc.INVENTORY_PROMPT.format(duration_s=dur)]
    if options.context:
        parts.append(sc.CONTEXT_PROMPT.format(context=options.context))
    schema = sc.inventory_schema()

    def trial(i: int) -> sc.InventoryTrial:
        raw = session.backend.ask(parts, schema, f"inventory {i + 1}/{options.trials}")
        t = sc.InventoryTrial.parse(raw, dur)
        return dataclasses.replace(t, issues=ground_issues_with_dsp(t.issues, dsp))

    res = session.map(trial, range(options.trials))
    base = sc.InventoryReport(
        Status.OK, model, str(clip), dur, options.window, ctrl, dsp
    )
    return dataclasses.replace(
        base,
        instruments_heard=_aggregate_instruments(res),
        recurring_issues=tuple(recurring_issues(res)),
        contradicted_issues=collect_contradicted_issues(res),
        trials=tuple(res),
    )


def genre_command(
    session: Session, clip: Path, options: sc.GenreOptions
) -> sc.GenreReport:
    staged, model, dur, ctrl, dsp = _prepare_clip(
        session, clip, options.window, options.compact_wav, options.control
    )
    base = sc.GenreReport(
        Status.OK, model, str(clip), dur, options.genre, options.window, ctrl, dsp
    )
    if ctrl is not None and ctrl.status is Status.UNRELIABLE:
        return dataclasses.replace(base, status=Status.UNRELIABLE)
    ref = (
        sc.GENRE_REFERENCE_PROMPT.format(reference=options.reference)
        if options.reference
        else ""
    )
    prompt = sc.GENRE_PROMPT.format(genre=options.genre, reference=ref, duration_s=dur)
    schema = sc.genre_schema()
    res = session.map(
        lambda i: sc.GenreTrial.parse(
            session.backend.ask(
                [staged, prompt], schema, f"genre {i + 1}/{options.trials}"
            )
        ),
        range(options.trials),
    )
    return dataclasses.replace(
        base,
        votes_yes=sum(1 for r in res if r.is_genre),
        contradicted_breaks=collect_contradicted_breaks(res, dsp),
        authenticity=sc.ScoreSummary.of([r.authenticity for r in res]),
        trials=tuple(res),
    )


def ab_command(
    session: Session, clip_a: Path, clip_b: Path, options: sc.AbOptions
) -> sc.AbReport:
    be, win, compact = session.backend, options.window, options.compact_wav
    sa = stage_clip(be, clip_a, sc.CLIP_SLOT_A, window=win, compact_wav=compact)
    sb = stage_clip(be, clip_b, sc.CLIP_SLOT_B, window=win, compact_wav=compact)
    if options.loudness_match:
        m = loudness_match_pair(be, sa, sb, options.match_lufs)
        aa, ab, lufs = m.clip_a, m.clip_b, m.matched_lufs
        ga, gb = m.gain_applied_a_db, m.gain_applied_b_db
    else:
        aa, ab, lufs, ga, gb = sa, sb, None, 0.0, 0.0
    model = be.resolve_model()
    ctrl = _run_control(session, aa) if options.control is ControlMode.ON else None
    q, agree, lm = options.question, options.agreement, options.loudness_match
    rep = sc.AbReport(
        Status.UNRELIABLE,
        model,
        str(clip_a),
        str(clip_b),
        q.slug,
        agree,
        win,
        lm,
        lufs,
        ga,
        gb,
        ctrl,
    )
    if ctrl is not None and ctrl.status is Status.UNRELIABLE:
        return rep
    trials = _run_ab_trials(
        session, aa, ab, q, options.trials_per_order, loudness_matched=lm
    )
    summary = summarize_ab(trials, agree)
    winner = {Verdict.A: str(clip_a), Verdict.B: str(clip_b)}.get(summary.verdict)
    st = Status.INCONCLUSIVE if summary.verdict is Verdict.INCONCLUSIVE else Status.OK
    return dataclasses.replace(
        rep, status=st, summary=summary, winner=winner, trials=tuple(trials)
    )


@dataclasses.dataclass(frozen=True, slots=True)
class _StagedBackend:
    workdir: Path
    inner: CriticBackend

    def resolve_model(self) -> str:
        return self.inner.resolve_model()

    def ask(self, p: Sequence[sc.Part], s: JsonObject, lbl: str) -> JsonObject:
        return self.inner.ask(p, s, lbl)

    def checked_run(self, argv: Sequence[str]) -> str:
        done = _run_subprocess(argv)
        if done.returncode != 0:
            raise CriticError(f"{argv[0]} failed: {done.stderr.strip()}")
        return done.stdout


def sxs_command(
    session: Session, ref_clip: Path, cand_clip: Path, options: sc.SxsOptions
) -> sc.SxsReport:
    be = session.backend
    host = be if isinstance(be, GenerateBackend) else _StagedBackend(be.workdir, be)
    sx = Session(host, session.parallel)

    def trials(
        ca: Path, cb: Path, q: sc.Question, n: int, pfx: str, lm: bool
    ) -> list[sc.AbTrial]:
        return _run_ab_trials(sx, ca, cb, q, n, label_prefix=pfx, loudness_matched=lm)

    def ctrl_fn(staged: Path) -> sc.ControlResult:
        return _run_control(sx, staged)

    hooks = sxs_mod.SxsHooks(host, host.resolve_model, trials, ctrl_fn, summarize_ab)
    return sxs_mod.run_sxs_command(hooks, ref_clip, cand_clip, options)


def _shorten(text: str) -> str:
    limit = _SUMMARY_TEXT_LIMIT
    return text if len(text) <= limit else f"{text[:limit]}..."


def _control_lines(control: sc.ControlResult | None) -> list[str]:
    if control is None:
        return []
    neg = f"{control.negative_summary.ties}/{len(control.negative_trials)}"
    pos = f"{control.positive_summary.picks_a}/{len(control.positive_trials)}"
    sat = control.hard_clip_saturated_ratio * sc.PERCENT_SCALE
    delta = control.hard_clip_rms_delta_db
    header = (
        f"control ({sc.CONTROL_QUESTION.slug}): {control.status}"
        f"  negative_identical={control.negative_passed} (no-diff {neg})"
        f"  positive_hardclip={control.positive_passed}"
        f" (clean won {pos}, sat {sat:.1f}%, rms_delta {delta:+.2f} dB)"
    )
    return [header, *(f"  control diagnostic: {d}" for d in control.diagnostics)]


def _issue_lines(
    recurring: Sequence[sc.Recurring], contradicted: Sequence[sc.ContradictedIssue]
) -> list[str]:
    hdr = f"recurring issues (>= {sc.MIN_RECURRING_TRIALS} trials, {sc.ISSUE_TIME_TOLERANCE_S:g} s):"
    body = [
        f"  {i.time_s:5.1f}s {i.element} x{i.trials}: {_shorten(' | '.join(i.texts))}"
        for i in recurring
    ] or [_EMPTY_LIST_LINE]
    lines = [hdr, *body]
    if contradicted:
        lines.append("dsp-contradicted issues (excluded from recurring):")
        lines += [
            f"  {c.time_s:5.1f}s {c.element} (trial {c.trial}): {_shorten(c.problem)} [{c.dsp_note}]"
            for c in contradicted
        ]
    return lines


def _format_describe(r: sc.DescribeReport) -> str:
    hdr = f"status: {r.status}  model: {r.model}  trials: {len(r.trials)}"
    lines = [hdr, *_control_lines(r.control), *format_dsp_lines(r.dsp_grounding)]
    if not r.trials:
        return "\n".join(lines)
    lines.append(
        f"instruments heard: {_shorten(', '.join(r.instruments_heard) or 'none')}"
    )
    lines.append(
        f"strongest: {dict(r.strongest_votes)}  weakest: {dict(r.weakest_votes)}"
    )
    lines += _issue_lines(r.recurring_issues, r.contradicted_issues)
    lines.append("recurring boring moments:")
    lines += [
        f"  {m.time_s:5.1f}s x{m.trials}: {_shorten(' | '.join(m.texts))}"
        for m in r.recurring_boring
    ] or [_EMPTY_LIST_LINE]
    rated = ", ".join(f"{x.aspect} {x.median:g} [{x.low}-{x.high}]" for x in r.ratings)
    lines.append(
        f"ratings (informational only, never a gate) median [min-max]: {rated}"
    )
    lines += [f"summary {i + 1}: {_shorten(t.summary)}" for i, t in enumerate(r.trials)]
    return "\n".join(lines)


def _format_inventory(r: sc.InventoryReport) -> str:
    hdr = f"status: {r.status}  model: {r.model}  trials: {len(r.trials)}"
    lines = [hdr, *_control_lines(r.control), *format_dsp_lines(r.dsp_grounding)]
    if not r.trials:
        return "\n".join(lines)
    lines.append(
        f"instruments heard: {_shorten(', '.join(r.instruments_heard) or 'none')}"
    )
    lines += _issue_lines(r.recurring_issues, r.contradicted_issues)
    for idx, t in enumerate(r.trials, start=1):
        lines.append(f"rhythm {idx}: {_shorten(t.rhythm_and_groove)}")
        lines.append(f"summary {idx}: {_shorten(t.summary)}")
    return "\n".join(lines)


def _format_genre(report: sc.GenreReport) -> str:
    n = len(report.trials)
    hdr = f"status: {report.status}  model: {report.model}  genre: {report.genre}  trials: {n}"
    lines = [
        hdr,
        *_control_lines(report.control),
        *format_dsp_lines(report.dsp_grounding),
    ]
    if not report.trials or report.authenticity is None:
        return "\n".join(lines)
    s = report.authenticity
    lines.append(
        f"genre impression (informational, non-gating): {report.votes_yes}/{n}"
        f" trials hear {report.genre}; authenticity median {s.median:g} [{s.low}-{s.high}]"
    )
    if report.contradicted_breaks:
        lines.append("dsp-contradicted genre notes:")
        lines += [f"  {_shorten(note)}" for note in report.contradicted_breaks]
    for idx, trial in enumerate(report.trials, start=1):
        lines.append(
            f"trial {idx}: {'yes' if trial.is_genre else 'no'} ({trial.sounds_like}) {trial.authenticity}/10"
        )
        lines.append(f"  hears: {_shorten(trial.what_is_heard)}")
        lines += [f"  breaks: {_shorten(text)}" for text in trial.breaks_illusion]
        lines += [f"  change: {_shorten(text)}" for text in trial.top_changes]
    return "\n".join(lines)


def _format_ab(report: sc.AbReport) -> str:
    lines = [
        f"status: {report.status}  model: {report.model}  question: {report.question}"
    ]
    if report.loudness_matched and report.matched_lufs is not None:
        ga, gb = report.gain_applied_a_db, report.gain_applied_b_db
        lines.append(
            f"loudness match: {report.matched_lufs:.2f} LUFS  gain_a={ga:+.2f} dB  gain_b={gb:+.2f} dB"
        )
    lines += _control_lines(report.control)
    if report.summary is None:
        return "\n".join(lines)
    sm = report.summary
    bias = "n/a" if sm.first_position_rate is None else f"{sm.first_position_rate:.2f}"
    lines.append(
        f"verdict: {sm.verdict} ({report.winner})  agreement {sm.agreement:.2f}"
        f" (needs {report.agreement_threshold:g})"
    )
    lines.append(
        f"picks A={sm.picks_a} B={sm.picks_b} no-difference={sm.ties}  first-position pick rate {bias}"
    )
    lines += [
        f"  {t.order}: {t.choice} -> {t.pick}: {_shorten(t.difference)}"
        for t in report.trials
    ]
    return "\n".join(lines)


def format_report(report: sc.AnyReport) -> str:
    if isinstance(report, sc.DescribeReport):
        return _format_describe(report)
    if isinstance(report, sc.InventoryReport):
        return _format_inventory(report)
    if isinstance(report, sc.GenreReport):
        return _format_genre(report)
    if isinstance(report, sc.SxsReport):
        return sxs_mod.format_sxs_report(report, _control_lines)
    return _format_ab(report)


def _range_int_arg(low: int, high: int) -> Callable[[str], int]:
    def parse(text: str) -> int:
        try:
            val = int(text)
        except ValueError as err:
            raise argparse.ArgumentTypeError(f"expected integer, got {text!r}") from err
        if not low <= val <= high:
            raise argparse.ArgumentTypeError(f"expected {low}-{high}, got {val}")
        return val

    return parse


def _agreement_arg(text: str) -> float:
    try:
        val = float(text)
    except ValueError as err:
        raise argparse.ArgumentTypeError(f"expected float, got {text!r}") from err
    if (
        not math.isfinite(val)
        or not sc.MIN_AGREEMENT_EXCLUSIVE < val <= sc.MAX_AGREEMENT
    ):
        bounds = f"({sc.MIN_AGREEMENT_EXCLUSIVE:g}, {sc.MAX_AGREEMENT:g}]"
        raise argparse.ArgumentTypeError(f"expected {bounds}, got {text!r}")
    return val


def _audio_clip_arg(text: str) -> Path:
    path = Path(text)
    if path.suffix.lower() not in sc.AUDIO_FORMAT_BY_SUFFIX or not path.is_file():
        allowed = " or ".join(sc.AUDIO_FORMAT_BY_SUFFIX)
        raise argparse.ArgumentTypeError(f"expected existing {allowed}, got {text}")
    return path.resolve()


def _build_common_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(add_help=False)
    p.add_argument(
        "--backend",
        type=BackendKind,
        choices=list(BackendKind),
        default=BackendKind.AUTO,
        help="Model backend: auto, cli, gemini (HTTPS), or openai (HTTPS)",
    )
    p.add_argument(
        "--api-base-url",
        default=None,
        help="Optional HTTP(S) base URL override for gemini or openai backends",
    )
    p.add_argument(
        "--generate-cli",
        default=None,
        help=(
            f"Model gateway CLI executable (defaults to ${sc.CRITIC_CLI_ENV} "
            f"or {sc.DEFAULT_CLI_NAME!r} on PATH)"
        ),
    )
    p.add_argument("--model", help="Explicit model identifier override")
    tok_t = _range_int_arg(sc.MIN_MAX_OUTPUT_TOKENS, sc.MAX_OUTPUT_TOKENS_LIMIT)
    p.add_argument(
        "--max-output-tokens", type=tok_t, default=sc.DEFAULT_MAX_OUTPUT_TOKENS
    )
    p.add_argument(
        "--prod",
        action="store_true",
        help="Forward the production endpoint flag to the gateway CLI",
    )
    p.add_argument(
        "--quota-bucket",
        help="Optional rate-limit or billing bucket forwarded to the gateway CLI",
    )
    sg = p.add_mutually_exclusive_group()
    sg.add_argument(
        "--schema-mode",
        type=SchemaMode,
        choices=list(SchemaMode),
        default=sc.DEFAULT_SCHEMA_MODE,
    )
    sg.add_argument(
        "--no-response-schema",
        dest="schema_mode",
        action="store_const",
        const=SchemaMode.PROMPT,
    )
    p.add_argument("--compact-wav", action="store_true")
    p.add_argument(
        "--parallel",
        type=_range_int_arg(1, sc.MAX_PARALLEL_CALLS),
        default=sc.MAX_PARALLEL_CALLS,
    )
    p.add_argument("--out", type=Path)
    return p


def _add_single_clip_flags(
    sub: argparse.ArgumentParser, trials_t: Callable[[str], int]
) -> None:
    sub.add_argument("clip", type=_audio_clip_arg)
    sub.add_argument("--window", type=sc.ClipWindow.parse)
    sub.add_argument("--trials", type=trials_t, default=sc.DEFAULT_DESCRIBE_TRIALS)
    sub.add_argument("--control", action=argparse.BooleanOptionalAction, default=False)


def build_parser() -> argparse.ArgumentParser:
    common = _build_common_parser()
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    cmds = parser.add_subparsers(dest="command", required=True)
    trials_t = _range_int_arg(1, sc.MAX_DESCRIBE_TRIALS)
    bool_opt = argparse.BooleanOptionalAction

    desc = cmds.add_parser(sc.Command.DESCRIBE, parents=[common])
    _add_single_clip_flags(desc, trials_t)
    desc.add_argument("--genre")
    desc.add_argument("--context")

    inv = cmds.add_parser(sc.Command.INVENTORY, parents=[common])
    _add_single_clip_flags(inv, trials_t)
    inv.add_argument("--context")

    gen = cmds.add_parser(sc.Command.GENRE, parents=[common])
    _add_single_clip_flags(gen, trials_t)
    gen.add_argument("--genre", required=True)
    gen.add_argument("--reference")

    ab = cmds.add_parser(sc.Command.AB, parents=[common])
    ab.add_argument("clip_a", type=_audio_clip_arg)
    ab.add_argument("clip_b", type=_audio_clip_arg)
    ab.add_argument("--window", type=sc.ClipWindow.parse)
    q_default = sc.Question.BETTER_OVERALL.slug
    ab.add_argument("--question", choices=list(sc.QUESTION_BY_SLUG), default=q_default)
    per_t = _range_int_arg(1, sc.MAX_TRIALS_PER_ORDER)
    ab.add_argument(
        "--trials-per-order", type=per_t, default=sc.DEFAULT_TRIALS_PER_ORDER
    )
    ab.add_argument("--agreement", type=_agreement_arg, default=sc.DEFAULT_AGREEMENT)
    ab.add_argument("--loudness-match", action=bool_opt, default=True)
    ab.add_argument("--control", action=bool_opt, default=True)

    sxs = cmds.add_parser(sc.Command.SXS, parents=[common])
    sxs_mod.configure_sxs_parser(sxs, _audio_clip_arg, _range_int_arg, _agreement_arg)
    return parser


def _run_command(a: argparse.Namespace, session: Session) -> sc.AnyReport:
    ctrl = ControlMode.ON if a.control else ControlMode.OFF
    cmd = sc.Command(a.command)
    if cmd is sc.Command.DESCRIBE:
        o = sc.DescribeOptions(
            a.genre, a.context, a.trials, ctrl, a.window, a.compact_wav
        )
        return describe_command(session, a.clip, o)
    if cmd is sc.Command.INVENTORY:
        io = sc.InventoryOptions(a.context, a.trials, ctrl, a.window, a.compact_wav)
        return inventory_command(session, a.clip, io)
    if cmd is sc.Command.GENRE:
        go = sc.GenreOptions(
            a.genre, a.reference, a.trials, ctrl, a.window, a.compact_wav
        )
        return genre_command(session, a.clip, go)
    if cmd is sc.Command.SXS:
        return sxs_command(
            session, a.ref_clip, a.cand_clip, sxs_mod.sxs_options_from_args(a)
        )
    q, n, lufs = (
        sc.QUESTION_BY_SLUG[a.question],
        a.trials_per_order,
        sc.DEFAULT_MATCH_LUFS,
    )
    ao = sc.AbOptions(
        q, n, a.agreement, ctrl, a.loudness_match, lufs, a.window, a.compact_wav
    )
    return ab_command(session, a.clip_a, a.clip_b, ao)


def _build_session_backend(
    a: argparse.Namespace,
    workdir: Path,
    runner: sc.CommandRunner,
    sleeper: sc.Sleeper,
    http_transport: HttpTransport,
) -> CriticBackend:
    has_custom_cli_runner = runner is not _run_subprocess
    kind = (
        select_auto_backend_kind(
            a.generate_cli, a.api_base_url, has_custom_runner=has_custom_cli_runner
        )
        if a.backend is BackendKind.AUTO
        else a.backend
    )
    if kind is BackendKind.CLI:
        model = _model_name(a.model) if a.model else None
        cli = resolve_generate_cli(
            a.generate_cli, require_executable=not has_custom_cli_runner
        )
        return GenerateBackend(
            cli,
            workdir,
            runner,
            sleeper,
            model,
            a.max_output_tokens,
            a.schema_mode,
            a.prod,
            a.quota_bucket,
        )
    if kind is BackendKind.GEMINI:
        gem_key = (
            os.environ.get(GEMINI_API_KEY_ENV, "").strip()
            or os.environ.get(GOOGLE_API_KEY_ENV, "").strip()
        )
        gem_url = (
            a.api_base_url
            or os.environ.get(GEMINI_BASE_URL_ENV, "").strip()
            or DEFAULT_GEMINI_BASE_URL
        )
        return HttpGeminiBackend(
            workdir=workdir,
            api_key=gem_key,
            base_url=gem_url,
            transport=http_transport,
            sleeper=sleeper,
            model=a.model,
            max_output_tokens=a.max_output_tokens,
            schema_mode=a.schema_mode,
            answer_parser=lambda raw: parse_answer(answer_text(raw)),
        )
    oai_key = os.environ.get(OPENAI_API_KEY_ENV, "").strip()
    oai_url = (
        a.api_base_url
        or os.environ.get(VIBE_PROXY_URL_ENV, "").strip()
        or os.environ.get(OPENAI_BASE_URL_ENV, "").strip()
        or DEFAULT_OPENAI_BASE_URL
    )
    return HttpOpenAiBackend(
        workdir=workdir,
        api_key=oai_key,
        base_url=oai_url,
        transport=http_transport,
        sleeper=sleeper,
        model=a.model,
        max_output_tokens=a.max_output_tokens,
        schema_mode=a.schema_mode,
        text_parser=parse_answer,
    )


def main(
    argv: Sequence[str] | None = None,
    runner: sc.CommandRunner = _run_subprocess,
    sleeper: sc.Sleeper = time.sleep,
    http_transport: HttpTransport = urllib_transport,
) -> int:
    logging.basicConfig(level=logging.INFO, format=sc.LOG_FORMAT, stream=sys.stderr)
    a = build_parser().parse_args(argv)
    try:
        with tempfile.TemporaryDirectory(
            prefix=sc.WORKDIR_PREFIX, dir=safe_temp_root()
        ) as tmp:
            be = _build_session_backend(a, Path(tmp), runner, sleeper, http_transport)
            report = _run_command(a, Session(be, a.parallel))
        print(format_report(report))
        if a.out is not None:
            out_obj = (
                report.to_json_dict()
                if isinstance(report, sc.SxsReport)
                else dataclasses.asdict(report)
            )
            a.out.write_text(
                f"{json.dumps(out_obj, indent=2, allow_nan=False)}\n",
                encoding="utf-8",
            )
        return (
            sc.ExitCode.OK if report.status is Status.OK else sc.ExitCode.INCONCLUSIVE
        )
    except (CriticError, OSError) as err:
        sc.LOG.error("%s", err)
        return sc.ExitCode.ERROR


if __name__ == "__main__":
    sys.exit(main())
