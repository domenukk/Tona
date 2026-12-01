"""Bar-aligned multi-window reference-vs-candidate side-by-side (`sxs`) evaluator."""

from __future__ import annotations

import argparse
import dataclasses
import enum
import json
import math
import statistics
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Final

import audio_signal as sig
import listen_critic_dsp as dsp_mod
import listen_critic_schema as sc
import numpy as np
from listen_critic_schema import CriticError, JsonObject
from scipy import signal as scipy_signal

_SECS_PER_MIN: Final = 60.0
_EIGHTHS_PER_BEAT: Final = 2.0
_EPS_S: Final = 1.0e-6
_TIME_DEC: Final = 4
_TIME_SCALE: Final = 10_000.0
_SLOT_PFX: Final = "sxs_w"
_PAIR_TAGS: Final = ("_a", "_b")
_PROBE_TAGS: Final = ("sxs_probe_a", "sxs_probe_b")
_WORST_PFX: Final = "worst_bar_"
_NOTE_MAX: Final = 140
_WELCH_SEG: Final = 8192
_MIN_WELCH: Final = 16
_BAND_HALF_W: Final = 10.0**0.1
_POWER_DB: Final = 10.0
_BAND_FLOOR_DB: Final = -72.0
_BAND_PWR_FLOOR: Final = 10.0 ** (_BAND_FLOOR_DB / _POWER_DB)
_SILENCE_RMS: Final = 1.0e-7
_FLAT_CV: Final = 1.0e-3
_MIN_TAIL_FRAC: Final = 0.25
_FALLBACK_FRAMES: Final = 4
_MIN_CORR_FRAMES: Final = 2
_UNIT_CORR: Final = 1.0


class CompareKey(enum.StrEnum):
    BPM = "bpm"
    BEATS_PER_BAR = "beats_per_bar"
    REF_OFFSET = "applied_ref_offset_secs"
    GEN_OFFSET = "applied_gen_offset_secs"
    STEM_CMP = "stem_comparison"
    SUGGESTED = "suggested_sxs_windows"
    WORST_BARS = "worst_bars"
    START_BAR = "start_bar"
    END_BAR = "end_bar"
    BARS = "bars"
    REF_START = "ref_start_secs"
    GEN_START = "gen_start_secs"
    DURATION = "duration_secs"
    LABEL = "label"
    SCORE = "mean_score_100"
    BAR_NUM = "bar_number"
    BAR_SCORE = "bar_score"


@dataclasses.dataclass(frozen=True, slots=True)
class SuggestedWindowHint:
    start_bar: int
    end_bar: int | None = None
    bars: int | None = None
    ref_start_s: float | None = None
    cand_start_s: float | None = None
    duration_s: float | None = None
    label: str | None = None
    score: float | None = None


@dataclasses.dataclass(frozen=True, slots=True)
class WorstBarHint:
    bar_number: int
    bar_score: float | None = None


@dataclasses.dataclass(frozen=True, slots=True)
class CompareHints:
    bpm: float | None = None
    beats_per_bar: float | None = None
    ref_offset_s: float | None = None
    cand_offset_s: float | None = None
    suggested_windows: tuple[SuggestedWindowHint, ...] = ()
    worst_bars: tuple[WorstBarHint, ...] = ()


AbTrialFn = Callable[[Path, Path, sc.Question, int, str, bool], list[sc.AbTrial]]
ControlFn = Callable[[Path], sc.ControlResult]
SummarizeFn = Callable[[Sequence[sc.AbTrial], float], sc.AbSummary]
ControlLinesFn = Callable[[sc.ControlResult | None], list[str]]


@dataclasses.dataclass(frozen=True, slots=True)
class SxsHooks:
    backend: dsp_mod.SubprocessHost
    resolve_model: Callable[[], str]
    run_trials: AbTrialFn
    run_control: ControlFn
    summarize: SummarizeFn


def _num(
    v: object, what: str, lo: float | None = None, hi: float | None = None
) -> float:
    if isinstance(v, bool) or not isinstance(v, int | float) or not math.isfinite(v):
        raise CriticError(f"{what}: expected finite number, got {v!r}")
    out = float(v)
    if (lo is not None and out < lo) or (hi is not None and out > hi):
        spec = f"[{lo:g}, {hi:g}]" if hi is not None else f">= {lo:g}"
        raise CriticError(f"{what}: expected {spec}, got {out:g}")
    return out


def _pos_int(v: object, what: str, hi: int | None = None) -> int:
    bad = isinstance(v, bool) or not isinstance(v, int) or v < 1
    if bad or (hi is not None and v > hi):
        raise CriticError(f"{what}: expected int 1..={hi or 'inf'}, got {v!r}")
    return v


def _opt_num(
    d: JsonObject, k: CompareKey, ctx: str, lo: float | None = None
) -> float | None:
    return None if (v := d.get(k)) is None else _num(v, f"{ctx}.{k}", lo)


def _as_dict(val: object, what: str) -> JsonObject:
    if not isinstance(val, dict):
        raise CriticError(f"{what}: expected JSON object, got {type(val).__name__}")
    return val


def _parse_list(
    d: JsonObject | None, k: CompareKey, ctx: str, fn: Callable[[object, str], sc.T]
) -> list[sc.T]:
    if d is None or (raw := d.get(k)) is None:
        return []
    if not isinstance(raw, list):
        raise CriticError(f"{ctx}.{k}: expected JSON array, got {type(raw).__name__}")
    return [fn(item, f"{ctx}.{k}[{i}]") for i, item in enumerate(raw)]


def _parse_suggested(raw: object, ctx: str) -> SuggestedWindowHint:
    d = _as_dict(raw, ctx)
    sb = _pos_int(d.get(CompareKey.START_BAR), f"{ctx}.{CompareKey.START_BAR}")
    eb_v, br_v = d.get(CompareKey.END_BAR), d.get(CompareKey.BARS)
    eb = None if eb_v is None else _pos_int(eb_v, f"{ctx}.{CompareKey.END_BAR}")
    br = None if br_v is None else _pos_int(br_v, f"{ctx}.{CompareKey.BARS}")
    if (eb is not None and eb < sb) or (
        eb is not None and br is not None and br != eb - sb + 1
    ):
        raise CriticError(f"{ctx}: invalid bar range start={sb} end={eb} bars={br}")
    rs = _opt_num(d, CompareKey.REF_START, ctx, 0.0)
    cs = _opt_num(d, CompareKey.GEN_START, ctx, 0.0)
    if (rs is None) != (cs is None):
        raise CriticError(f"{ctx}: ref_start_secs and gen_start_secs must be paired")
    dur = _opt_num(d, CompareKey.DURATION, ctx)
    if dur is not None and dur <= 0.0:
        raise CriticError(f"{ctx}.{CompareKey.DURATION}: expected > 0, got {dur:g}")
    lr = d.get(CompareKey.LABEL)
    if lr is not None and not isinstance(lr, str):
        raise CriticError(f"{ctx}.{CompareKey.LABEL}: expected string, got {lr!r}")
    lbl = (lr.strip() or None) if isinstance(lr, str) else None
    sc_v = _opt_num(d, CompareKey.SCORE, ctx)
    return SuggestedWindowHint(sb, eb, br, rs, cs, dur, lbl, sc_v)


def _parse_worst(raw: object, ctx: str) -> WorstBarHint:
    d = _as_dict(raw, ctx)
    return WorstBarHint(
        _pos_int(d.get(CompareKey.BAR_NUM), f"{ctx}.{CompareKey.BAR_NUM}"),
        _opt_num(d, CompareKey.BAR_SCORE, ctx),
    )


def load_compare_json(path: Path) -> CompareHints:
    """Load and validate a `tona-render` or `tona-measure` reference comparison JSON."""
    ctx = f"--compare-json {path}"
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as err:
        raise CriticError(f"cannot read {ctx}: {err}") from err
    try:
        root = _as_dict(json.loads(text), ctx)
    except json.JSONDecodeError as err:
        raise CriticError(f"malformed {ctx}: {err}") from err

    bpm_v, bpb_v = root.get(CompareKey.BPM), root.get(CompareKey.BEATS_PER_BAR)
    bpm = (
        None
        if bpm_v is None
        else _num(bpm_v, f"{ctx}.bpm", sc.MIN_SXS_BPM, sc.MAX_SXS_BPM)
    )
    bpb = (
        None
        if bpb_v is None
        else _num(
            bpb_v,
            f"{ctx}.beats_per_bar",
            sc.MIN_SXS_BEATS_PER_BAR,
            sc.MAX_SXS_BEATS_PER_BAR,
        )
    )
    ro = _opt_num(root, CompareKey.REF_OFFSET, ctx, 0.0)
    co = _opt_num(root, CompareKey.GEN_OFFSET, ctx, 0.0)
    sr, s_ctx = root.get(CompareKey.STEM_CMP), f"{ctx}.{CompareKey.STEM_CMP}"
    stem = None if sr is None else _as_dict(sr, s_ctx)
    sug = _parse_list(stem, CompareKey.SUGGESTED, s_ctx, _parse_suggested)
    t_sug = _parse_list(root, CompareKey.SUGGESTED, ctx, _parse_suggested)
    s_wb = _parse_list(stem, CompareKey.WORST_BARS, s_ctx, _parse_worst)
    t_wb = _parse_list(root, CompareKey.WORST_BARS, ctx, _parse_worst)
    wb = sorted(
        s_wb or t_wb, key=lambda w: math.inf if w.bar_score is None else w.bar_score
    )
    return CompareHints(bpm, bpb, ro, co, tuple(sug or t_sug), tuple(wb))


@dataclasses.dataclass(frozen=True, slots=True)
class _Grid:
    bar_s: float
    ref_off: float
    cand_off: float
    ref_dur: float
    cand_dur: float
    overlap_s: float
    total_bars: int
    min_bars: int
    win_bars: int


PlanMeta = tuple[sc.SxsWindowSource, str | None, float | None]


def _clamp_plan(
    g: _Grid, span: tuple[int, int], bds: tuple[float, float, float], meta: PlanMeta
) -> sc.SxsWindowPlan | None:
    sb, bars = span
    ref_s, cand_s, dur_s = bds
    if ref_s < -_EPS_S or cand_s < -_EPS_S:
        return None
    r0, c0 = max(0.0, ref_s), max(0.0, cand_s)
    max_fit = min(g.ref_dur - r0, g.cand_dur - c0)
    if dur_s > max_fit + _EPS_S:
        return None
    rs, cs = round(r0, _TIME_DEC) + 0.0, round(c0, _TIME_DEC) + 0.0
    fit = min(g.ref_dur - rs, g.cand_dur - cs)
    dur = round(min(dur_s, max_fit, fit), _TIME_DEC)
    if dur > fit + _EPS_S:
        dur = math.floor(fit * _TIME_SCALE) / _TIME_SCALE
    if dur + _EPS_S < sc.MIN_WINDOW_DURATION_S:
        return None
    sv = None if meta[2] is None else round(meta[2], sig.DB_DECIMALS) + 0.0
    return sc.SxsWindowPlan(
        0, sb, sb + bars - 1, bars, rs, cs, dur + 0.0, meta[0], meta[1], sv
    )


def _bar_plan(g: _Grid, sb: int, bars: int, meta: PlanMeta) -> sc.SxsWindowPlan | None:
    off = (sb - 1) * g.bar_s
    return _clamp_plan(
        g, (sb, bars), (g.ref_off + off, g.cand_off + off, bars * g.bar_s), meta
    )


def _even_plans(g: _Grid, budget: int) -> list[sc.SxsWindowPlan]:
    if g.total_bars < g.win_bars:
        short_m: PlanMeta = (sc.SxsWindowSource.SHORT_CLIP, None, None)
        short = _bar_plan(g, 1, g.total_bars, short_m)
        if g.total_bars >= g.min_bars and short is not None:
            return [short]
        bds = (g.ref_off, g.cand_off, g.overlap_s)
        if (full := _clamp_plan(g, (1, max(1, g.total_bars)), bds, short_m)) is None:
            raise CriticError("clip overlap cannot fit a valid SxS window")
        return [full]
    n = min(budget, g.total_bars // g.win_bars)
    sl = g.total_bars - n * g.win_bars
    st = (
        [1]
        if n == 1
        else [1 + i * g.win_bars + round(i * sl / (n - 1)) for i in range(n)]
    )
    even_m: PlanMeta = (sc.SxsWindowSource.EVEN_GRID, None, None)
    return [w for s in st if (w := _bar_plan(g, s, g.win_bars, even_m)) is not None]


def _worst_plan(
    g: _Grid, h: WorstBarHint, existing: Sequence[sc.SxsWindowPlan]
) -> sc.SxsWindowPlan | None:
    b = h.bar_number
    if (
        b < 1
        or b > g.total_bars
        or any(w.start_bar <= b <= w.end_bar for w in existing)
    ):
        return None
    lo = max([1, *(w.end_bar + 1 for w in existing if w.end_bar < b)])
    hi = min([g.total_bars, *(w.start_bar - 1 for w in existing if w.start_bar > b)])
    gap, tgt = hi - lo + 1, min(g.win_bars, g.total_bars)
    half = (tgt - 1) // 2
    if gap >= tgt:
        span, sb = tgt, min(max(b - half, lo), hi - tgt + 1)
    elif gap >= g.min_bars:
        span, sb = gap, lo
    elif tgt >= g.min_bars:
        span, sb = tgt, min(max(b - half, 1), g.total_bars - tgt + 1)
    else:
        return None
    if sb in {w.start_bar for w in existing}:
        return None
    return _bar_plan(
        g, sb, span, (sc.SxsWindowSource.WORST_BAR, f"{_WORST_PFX}{b}", h.bar_score)
    )


def _suggested_plans(
    g: _Grid, hints: CompareHints, bpw: int, cap: int, r_sh: float, c_sh: float
) -> list[sc.SxsWindowPlan]:
    seen: dict[int, sc.SxsWindowPlan] = {}
    for e in hints.suggested_windows:
        if e.start_bar in seen:
            continue
        if e.bars is not None:
            bars = e.bars
        elif e.end_bar is not None:
            bars = e.end_bar - e.start_bar + 1
        else:
            bars = (
                bpw if e.duration_s is None else max(1, round(e.duration_s / g.bar_s))
            )
        off = (e.start_bar - 1) * g.bar_s
        rs = g.ref_off + off if e.ref_start_s is None else e.ref_start_s + r_sh
        cs = g.cand_off + off if e.cand_start_s is None else e.cand_start_s + c_sh
        bds = (rs, cs, bars * g.bar_s if e.duration_s is None else e.duration_s)
        meta: PlanMeta = (sc.SxsWindowSource.SUGGESTED, e.label, e.score)
        if (w := _clamp_plan(g, (e.start_bar, bars), bds, meta)) is not None:
            seen[e.start_bar] = w
    return sorted(seen.values(), key=lambda w: (w.start_bar, w.ref_start_s))[:cap]


def _finalize(
    g: _Grid, wins: list[sc.SxsWindowPlan], worst: Sequence[WorstBarHint], cap: int
) -> tuple[sc.SxsWindowPlan, ...]:
    for wb in worst:
        if len(wins) >= cap:
            break
        if (extra := _worst_plan(g, wb, wins)) is not None:
            wins.append(extra)
    ordered = sorted(wins, key=lambda w: (w.start_bar, w.ref_start_s))
    return tuple(dataclasses.replace(w, index=i) for i, w in enumerate(ordered))


def plan_sxs_windows(
    ref_duration_s: float,
    cand_duration_s: float,
    bpm: float = sc.DEFAULT_SXS_BPM,
    beats_per_bar: float = sc.DEFAULT_SXS_BEATS_PER_BAR,
    bars_per_window: int = sc.DEFAULT_SXS_BARS_PER_WINDOW,
    max_windows: int = sc.DEFAULT_SXS_MAX_WINDOWS,
    ref_offset_s: float = sc.DEFAULT_SXS_OFFSET_S,
    cand_offset_s: float = sc.DEFAULT_SXS_OFFSET_S,
    hints: CompareHints | None = None,
    explicit_ref_offset: bool = False,
    explicit_cand_offset: bool = False,
) -> tuple[sc.SxsWindowPlan, ...]:
    """Plan deterministic bar-aligned comparison windows within the shared clip overlap."""
    rd = _num(ref_duration_s, "ref_duration_s")
    cd = _num(cand_duration_s, "cand_duration_s")
    if rd <= 0.0 or cd <= 0.0:
        raise CriticError(f"clip durations must be > 0 (ref={rd:g}s, cand={cd:g}s)")
    v_bpm = _num(bpm, "bpm", sc.MIN_SXS_BPM, sc.MAX_SXS_BPM)
    v_bpb = _num(
        beats_per_bar,
        "beats_per_bar",
        sc.MIN_SXS_BEATS_PER_BAR,
        sc.MAX_SXS_BEATS_PER_BAR,
    )
    v_bpw = _pos_int(bars_per_window, "bars_per_window", sc.MAX_SXS_BARS_PER_WINDOW)
    v_max = _pos_int(max_windows, "max_windows", sc.MAX_SXS_MAX_WINDOWS)
    ro = _num(ref_offset_s, "ref_offset_s", 0.0)
    co = _num(cand_offset_s, "cand_offset_s", 0.0)
    ov, min_d = min(rd - ro, cd - co), sc.MIN_WINDOW_DURATION_S
    if ov <= 0.0 or ov + _EPS_S < min_d:
        raise CriticError(f"overlap {ov:.3f} s < {min_d:g} s minimum")

    bar_s = (_SECS_PER_MIN / v_bpm) * v_bpb
    total = int(math.floor((ov + _EPS_S) / bar_s))
    min_b = max(1, math.ceil((min_d - _EPS_S) / bar_s))
    g = _Grid(bar_s, ro, co, rd, cd, ov, total, min_b, max(v_bpw, min_b))
    if hints is not None and hints.suggested_windows:
        r_sh = ro - (hints.ref_offset_s or 0.0) if explicit_ref_offset else 0.0
        c_sh = co - (hints.cand_offset_s or 0.0) if explicit_cand_offset else 0.0
        if sug := _suggested_plans(g, hints, v_bpw, v_max, r_sh, c_sh):
            return _finalize(g, sug, hints.worst_bars, v_max)

    even = _even_plans(g, v_max)
    raw_wb = hints.worst_bars if hints and total >= min_b else ()
    wb = [w for w in raw_wb if 1 <= w.bar_number <= total]
    if not wb or len(even) < v_max:
        return _finalize(g, even, wb, v_max)
    if any(w.start_bar <= wb[0].bar_number <= w.end_bar for w in even):
        return _finalize(g, even, (), v_max)
    if v_max == 1:
        return _finalize(g, [], wb, 1) or _finalize(g, even, (), 1)
    return _finalize(g, _even_plans(g, v_max - 1), wb, v_max)


def _band_levels_db(ac: np.ndarray, rate: int, nyq: float) -> dict[int, float]:
    bands = [f for f in sig.PROBE_BANDS_HZ if f / _BAND_HALF_W < nyq]
    ac_rms = float(np.sqrt(np.mean(ac * ac))) if ac.size > 0 else 0.0
    if ac_rms <= _SILENCE_RMS or ac.size == 0:
        return {f: _BAND_FLOOR_DB for f in bands}
    norm = ac / ac_rms
    if norm.size >= _MIN_WELCH:
        freqs, psd = scipy_signal.welch(
            norm, rate, nperseg=min(_WELCH_SEG, int(norm.size))
        )
        df = float(freqs[1] - freqs[0]) if freqs.size > 1 else 1.0
    else:
        freqs, psd, df = np.empty(0), np.empty(0), 1.0
    inv_n2, out = 1.0 / float(norm.size * norm.size), {}
    for fc in bands:
        mask = (freqs >= fc / _BAND_HALF_W) & (freqs < min(fc * _BAND_HALF_W, nyq))
        hits = int(np.count_nonzero(mask))
        if hits >= 2:
            pwr = float(np.trapezoid(psd[mask], freqs[mask]))
        elif hits == 1:
            pwr = float(psd[mask][0]) * df
        elif fc < nyq:
            pwr = sig.goertzel_power(norm, float(fc), rate) * inv_n2
        else:
            continue
        out[fc] = max(_BAND_FLOOR_DB, _POWER_DB * math.log10(max(pwr, _BAND_PWR_FLOOR)))
    return out


def _band_mae_db(rm: np.ndarray, r_sr: int, cm: np.ndarray, c_sr: int) -> float:
    nyq = 0.5 * float(min(r_sr, c_sr))
    rl = _band_levels_db(rm - float(np.mean(rm)), r_sr, nyq)
    cl = _band_levels_db(cm - float(np.mean(cm)), c_sr, nyq)
    sh = [f for f in sig.PROBE_BANDS_HZ if f in rl and f in cl]
    return (
        round(sum(abs(cl[f] - rl[f]) for f in sh) / len(sh), sig.DB_DECIMALS) + 0.0
        if sh
        else 0.0
    )


def _env_rms(
    mono: np.ndarray, sr: int, spans: Sequence[tuple[float, float]]
) -> np.ndarray:
    n, out = int(mono.size), []
    for a, b in spans:
        i = min(max(0, round(a * sr)), max(0, n - 1))
        seg = mono[i : min(n, max(i + 1, round(b * sr)))]
        out.append(float(np.sqrt(np.mean(seg * seg))))
    return np.asarray(out, dtype=np.float64)


def _envelope_corr(
    rm: np.ndarray, r_sr: int, cm: np.ndarray, c_sr: int, bpm: float
) -> float:
    dur = min(rm.size / r_sr, cm.size / c_sr)
    if dur <= 0.0:
        return 0.0
    st = _SECS_PER_MIN / (bpm * _EIGHTHS_PER_BEAT)
    full = int(math.floor((dur + _EPS_S) / st))
    sp = [(i * st, min(dur, (i + 1) * st)) for i in range(full)]
    if dur - full * st >= st * _MIN_TAIL_FRAC:
        sp.append((full * st, dur))
    if len(sp) < _MIN_CORR_FRAMES:
        sub = dur / _FALLBACK_FRAMES
        sp = [(i * sub, (i + 1) * sub) for i in range(_FALLBACK_FRAMES)]
    re, ce = _env_rms(rm, r_sr, sp), _env_rms(cm, c_sr, sp)
    r_pk, c_pk = float(np.max(re)), float(np.max(ce))
    if min(r_pk, c_pk) <= _SILENCE_RMS:
        return _UNIT_CORR if max(r_pk, c_pk) <= _SILENCE_RMS else 0.0
    r_mu, c_mu = float(np.mean(re)), float(np.mean(ce))
    rf, cf = float(np.std(re)) < r_mu * _FLAT_CV, float(np.std(ce)) < c_mu * _FLAT_CV
    if rf or cf:
        return _UNIT_CORR if (rf and cf) else 0.0
    dr, dc = re - r_mu, ce - c_mu
    den = float(np.linalg.norm(dr) * np.linalg.norm(dc))
    if den <= 0.0 or not math.isfinite(den):
        return 0.0
    raw = min(_UNIT_CORR, max(-_UNIT_CORR, float(np.dot(dr, dc)) / den))
    return round(raw, sc.SHARE_DECIMALS) + 0.0


def measure_window_dsp(
    ref_pcm: dsp_mod.PcmAudio, cand_pcm: dsp_mod.PcmAudio, bpm: float
) -> sc.SxsWindowDsp:
    """Compute objective LUFS, RMS delta, `PROBE_BANDS_HZ` MAE, and 8th-note correlation."""
    v_bpm = _num(bpm, "bpm", sc.MIN_SXS_BPM, sc.MAX_SXS_BPM)
    r_sr, c_sr = ref_pcm.sample_rate, cand_pcm.sample_rate
    if min(r_sr, c_sr, ref_pcm.frame_count, cand_pcm.frame_count) <= 0:
        raise CriticError("cannot compute SxS DSP metrics on empty audio window")
    rm, cm = ref_pcm.mono(), cand_pcm.mono()
    rl_r, cl_r = sig.approx_lufs(rm, r_sr), sig.approx_lufs(cm, c_sr)
    d_dec, s_dec = sig.DB_DECIMALS, sc.SHARE_DECIMALS
    rl = round(rl_r, d_dec) + 0.0 if math.isfinite(rl_r) else sig.NO_SIGNAL_DBFS
    cl = round(cl_r, d_dec) + 0.0 if math.isfinite(cl_r) else sig.NO_SIGNAL_DBFS
    rr, cr = sig.rms(rm), sig.rms(cm)
    if rr <= 0.0 and cr <= 0.0:
        dl = 0.0
    elif min(rr, cr) > 0.0:
        dl = round(sig.to_dbfs(cr) - sig.to_dbfs(rr), d_dec) + 0.0
    else:
        dl = round(sig.report_dbfs(cr) - sig.report_dbfs(rr), d_dec) + 0.0
    ec = round(_envelope_corr(rm, r_sr, cm, c_sr, v_bpm), s_dec) + 0.0
    return sc.SxsWindowDsp(rl, cl, dl, _band_mae_db(rm, r_sr, cm, c_sr), ec)


@dataclasses.dataclass(frozen=True, slots=True)
class _PreparedPair:
    plan: sc.SxsWindowPlan
    eval_ref: Path
    eval_cand: Path
    matched_lufs: float | None
    gain_ref_db: float
    gain_cand_db: float
    dsp: sc.SxsWindowDsp
    temp_files: tuple[Path, ...]


def _prepare_pair(
    be: dsp_mod.SubprocessHost,
    clips: tuple[Path, Path],
    pl: sc.SxsWindowPlan,
    bpm: float,
    o: sc.SxsOptions,
) -> _PreparedPair:
    r_sl, c_sl = (f"{_SLOT_PFX}{pl.index}{tag}" for tag in _PAIR_TAGS)
    rw = sc.ClipWindow(pl.ref_start_s, pl.duration_s)
    cw = sc.ClipWindow(pl.cand_start_s, pl.duration_s)
    sr = dsp_mod.stage_clip(be, clips[0], r_sl, window=rw, compact_wav=o.compact_wav)
    files, ok = [sr], False
    try:
        sp = dsp_mod.stage_clip(
            be, clips[1], c_sl, window=cw, compact_wav=o.compact_wav
        )
        files.append(sp)
        rp, cp = dsp_mod.decode_pcm(be, sr, r_sl), dsp_mod.decode_pcm(be, sp, c_sl)
        dsp = measure_window_dsp(rp, cp, bpm)
        if not o.loudness_match:
            ok = True
            return _PreparedPair(pl, sr, sp, None, 0.0, 0.0, dsp, tuple(files))
        m = dsp_mod.loudness_match_pair(be, sr, sp, o.match_lufs)
        root = be.workdir.resolve()
        r_ext = sc.AudioFormat.from_path(m.clip_a).suffix
        c_ext = sc.AudioFormat.from_path(m.clip_b).suffix
        er = m.clip_a.replace(root / f"{sc.MATCHED_PREFIX}{r_sl}{r_ext}")
        ec = m.clip_b.replace(root / f"{sc.MATCHED_PREFIX}{c_sl}{c_ext}")
        files += [er, ec]
        ok, gains = True, (m.matched_lufs, m.gain_applied_a_db, m.gain_applied_b_db)
        return _PreparedPair(pl, er, ec, *gains, dsp, tuple(files))
    finally:
        if not ok:
            for f in files:
                f.unlink(missing_ok=True)


def _eval_pair(
    hooks: SxsHooks, p: _PreparedPair, ref: Path, cand: Path, o: sc.SxsOptions
) -> sc.SxsWindowResult:
    lbl, lm = f"{_SLOT_PFX}{p.plan.index}", o.loudness_match
    ts = hooks.run_trials(
        p.eval_ref, p.eval_cand, o.question, o.trials_per_order, lbl, lm
    )
    sm = hooks.summarize(ts, o.agreement)
    if sm.verdict is sc.Verdict.B:
        out, win = sc.SxsOutcome.CANDIDATE, str(cand)
    elif sm.verdict is sc.Verdict.A:
        out, win = sc.SxsOutcome.REFERENCE, str(ref)
    elif ts and (sm.ties / len(ts)) >= o.agreement:
        out, win = sc.SxsOutcome.TIE, None
    else:
        out, win = sc.SxsOutcome.INCONCLUSIVE, None
    gains = (lm, p.matched_lufs, p.gain_ref_db, p.gain_cand_db)
    return sc.SxsWindowResult(p.plan, out, win, *gains, p.dsp, sm, tuple(ts))


def _pick(cli: float | None, hint: float | None, default: float) -> float:
    return cli if cli is not None else (default if hint is None else hint)


def run_sxs_command(
    hooks: SxsHooks, ref: Path, cand: Path, o: sc.SxsOptions
) -> sc.SxsReport:
    """Execute a bar-aligned multi-window side-by-side comparison."""
    h = None if o.compare_json is None else load_compare_json(o.compare_json)
    bpm = _pick(o.bpm, h.bpm if h else None, sc.DEFAULT_SXS_BPM)
    bpb = _pick(
        o.beats_per_bar, h.beats_per_bar if h else None, sc.DEFAULT_SXS_BEATS_PER_BAR
    )
    ro = _pick(o.ref_offset_s, h.ref_offset_s if h else None, sc.DEFAULT_SXS_OFFSET_S)
    co = _pick(o.cand_offset_s, h.cand_offset_s if h else None, sc.DEFAULT_SXS_OFFSET_S)
    rd = dsp_mod.decode_pcm(hooks.backend, ref, _PROBE_TAGS[0]).duration_s
    cd = dsp_mod.decode_pcm(hooks.backend, cand, _PROBE_TAGS[1]).duration_s
    exp = (o.ref_offset_s is not None, o.cand_offset_s is not None)
    kw = (bpm, bpb, o.bars_per_window, o.max_windows, ro, co, h, *exp)
    plans = plan_sxs_windows(rd, cd, *kw)
    d_dec, s_dec = sig.DB_DECIMALS, sc.SHARE_DECIMALS
    tv = tuple(
        round(x, _TIME_DEC) + 0.0 for x in (ro, co, rd, cd, min(rd - ro, cd - co))
    )
    r_bpm, r_bpb = round(bpm, d_dec) + 0.0, round(bpb, d_dec) + 0.0
    gv = (r_bpm, r_bpb, o.bars_per_window, o.max_windows)
    hd = (hooks.resolve_model(), str(ref), str(cand), o.question.slug, o.agreement)
    cp = None if o.compare_json is None else str(o.compare_json)
    base = sc.SxsReport(
        sc.Status.UNRELIABLE, *hd, *gv, *tv, cp, o.loudness_match, planned_windows=plans
    )

    ctrl: sc.ControlResult | None = None
    res: list[sc.SxsWindowResult] = []
    for idx, plan in enumerate(plans):
        pair = _prepare_pair(hooks.backend, (ref, cand), plan, bpm, o)
        try:
            if idx == 0 and o.control is sc.ControlMode.ON:
                ctrl = hooks.run_control(pair.eval_ref)
                if ctrl.status is sc.Status.UNRELIABLE:
                    return dataclasses.replace(base, control=ctrl)
            res.append(_eval_pair(hooks, pair, ref, cand, o))
        finally:
            for f in pair.temp_files:
                f.unlink(missing_ok=True)

    cts = tuple(sum(1 for r in res if r.outcome is k) for k in sc.SxsOutcome)
    pr = round((cts[0] + cts[2]) / len(res), s_dec) + 0.0
    mae = round(statistics.fmean(r.dsp.band_mae_db for r in res), d_dec) + 0.0
    ec = round(statistics.fmean(r.dsp.envelope_correlation for r in res), s_dec) + 0.0
    agg = (cp, o.loudness_match, ctrl, *cts, pr, mae, ec, plans, tuple(res))
    return sc.SxsReport(sc.Status.OK, *hd, *gv, *tv, *agg)


def _default_control_lines(c: sc.ControlResult | None) -> list[str]:
    if c is None:
        return []
    ns, ps = (
        f"{c.negative_summary.ties}/{len(c.negative_trials)}",
        f"{c.positive_summary.picks_a}/{len(c.positive_trials)}",
    )
    st = f"sat {c.hard_clip_saturated_ratio * sc.PERCENT_SCALE:.1f}%, rms_delta {c.hard_clip_rms_delta_db:+.2f} dB"
    hdr = f"control ({sc.CONTROL_QUESTION.slug}): {c.status}  negative_identical={c.negative_passed} (no-diff {ns})  positive_hardclip={c.positive_passed} (clean won {ps}, {st})"
    return [hdr, *(f"  control diagnostic: {d}" for d in c.diagnostics)]


def format_sxs_report(
    r: sc.SxsReport, control_formatter: ControlLinesFn = _default_control_lines
) -> str:
    """Format an `SxsReport` into a multi-window diagnostic scoreboard."""
    hdr = (
        f"status: {r.status}  model: {r.model}  question: {r.question}  grid: {r.bpm:g} BPM"
        f" ({r.beats_per_bar:g} beats/bar)  offsets: ref={r.ref_offset_s:g}s cand={r.cand_offset_s:g}s"
    )
    lines = [hdr, *control_formatter(r.control)]
    if not r.windows:
        return "\n".join(lines)
    mae = "n/a" if r.mean_band_mae_db is None else f"{r.mean_band_mae_db:.2f} dB"
    ec = (
        "n/a"
        if r.mean_envelope_correlation is None
        else f"{r.mean_envelope_correlation:.4f}"
    )
    cw, rw, tw, iw = r.candidate_wins, r.reference_wins, r.ties, r.inconclusive_windows
    sb = f"scoreboard ({len(r.windows)} windows): candidate={cw} reference={rw} tie={tw} inconclusive={iw}  parity_rate={r.parity_rate:.2%}"
    lines += [sb, f"dsp aggregate: mean_band_mae={mae}  mean_envelope_corr={ec}"]
    for res in r.windows:
        w, d, sm = res.window, res.dsp, res.summary
        role = f"{w.source}:{w.label}" if w.label else w.source.value
        gr, gc, ml = res.gain_applied_ref_db, res.gain_applied_cand_db, res.matched_lufs
        lm = (
            f"  matched={ml:.2f} LUFS (gain_ref={gr:+.2f} dB, gain_cand={gc:+.2f} dB)"
            if res.loudness_matched and ml is not None
            else ""
        )
        span = f"bars {w.start_bar}-{w.end_bar}, {role}, ref {w.ref_start_s:.2f}s, cand {w.cand_start_s:.2f}s, dur {w.duration_s:.2f}s"
        votes = (
            f"{res.outcome} (ref={sm.picks_a} cand={sm.picks_b} no-diff={sm.ties}){lm}"
        )
        dsp_s = f"  dsp: ref={d.ref_lufs:.2f} LUFS  cand={d.cand_lufs:.2f} LUFS  rms_delta={d.rms_delta_db:+.2f} dB  band_mae={d.band_mae_db:.2f} dB  env_corr={d.envelope_correlation:.4f}"
        lines += [f"window {w.index + 1} [{span}]: {votes}", dsp_s]
        if res.trials:
            t = res.trials[0].difference
            lines.append(
                f"  note: {t if len(t) <= _NOTE_MAX else f'{t[:_NOTE_MAX]}...'}"
            )
    return "\n".join(lines)


def _float_arg(lo: float, hi: float | None = None) -> Callable[[str], float]:
    def parse(text: str) -> float:
        try:
            val = float(text)
        except ValueError as err:
            raise argparse.ArgumentTypeError(f"expected float, got {text!r}") from err
        if not math.isfinite(val) or val < lo or (hi is not None and val > hi):
            spec = f"[{lo:g}, {hi:g}]" if hi is not None else f">= {lo:g}"
            raise argparse.ArgumentTypeError(f"expected {spec}, got {text!r}")
        return val

    return parse


def configure_sxs_parser(
    sxs: argparse.ArgumentParser,
    clip_t: Callable[[str], Path],
    int_r: Callable[[int, int], Callable[[str], int]],
    agree_t: Callable[[str], float],
) -> None:
    """Configure CLI flags on the `sxs` subcommand parser."""
    b_opt, off_t = argparse.BooleanOptionalAction, _float_arg(0.0)
    add, q_slugs = sxs.add_argument, list(sc.QUESTION_BY_SLUG)
    add("ref_clip", type=clip_t)
    add("cand_clip", type=clip_t)
    add("--bpm", type=_float_arg(sc.MIN_SXS_BPM, sc.MAX_SXS_BPM))
    bpb_t = _float_arg(sc.MIN_SXS_BEATS_PER_BAR, sc.MAX_SXS_BEATS_PER_BAR)
    add("--beats-per-bar", type=bpb_t)
    bpw_t = int_r(sc.MIN_SXS_BARS_PER_WINDOW, sc.MAX_SXS_BARS_PER_WINDOW)
    add("--bars-per-window", type=bpw_t, default=sc.DEFAULT_SXS_BARS_PER_WINDOW)
    mw_t = int_r(sc.MIN_SXS_MAX_WINDOWS, sc.MAX_SXS_MAX_WINDOWS)
    add("--max-windows", type=mw_t, default=sc.DEFAULT_SXS_MAX_WINDOWS)
    add("--ref-offset", type=off_t)
    add("--cand-offset", type=off_t)
    add("--compare-json", type=Path)
    add("--question", choices=q_slugs, default=sc.Question.BETTER_OVERALL.slug)
    tpo_t, tpo_d = int_r(1, sc.MAX_TRIALS_PER_ORDER), sc.DEFAULT_TRIALS_PER_ORDER
    add("--trials-per-order", type=tpo_t, default=tpo_d)
    add("--agreement", type=agree_t, default=sc.DEFAULT_AGREEMENT)
    add("--loudness-match", action=b_opt, default=True)
    add("--control", action=b_opt, default=True)


def sxs_options_from_args(a: argparse.Namespace) -> sc.SxsOptions:
    """Construct `sc.SxsOptions` from parsed CLI arguments."""
    ctrl = sc.ControlMode.ON if a.control else sc.ControlMode.OFF
    g1 = (a.bpm, a.beats_per_bar, a.bars_per_window, a.max_windows)
    g2 = (a.ref_offset, a.cand_offset, a.compare_json, sc.QUESTION_BY_SLUG[a.question])
    r1 = (a.trials_per_order, a.agreement, ctrl, a.loudness_match)
    return sc.SxsOptions(*g1, *g2, *r1, sc.DEFAULT_MATCH_LUFS, a.compact_wav)
