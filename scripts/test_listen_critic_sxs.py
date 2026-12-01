"""Behavioral tests for `listen_critic.py sxs` and `listen_critic_sxs.py`."""

from __future__ import annotations

import json
import subprocess
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Final

import audio_signal as sig
import listen_critic_schema as sc
import numpy as np
import pytest
from listen_critic import GenerateBackend, Session, format_report, main, sxs_command
from listen_critic_dsp import PcmAudio, read_wav_pcm, write_wav_pcm
from listen_critic_http import HttpResponse
from listen_critic_schema import (
    AB_PREFACE_UNMATCHED,
    CONTROL_HARDCLIP_STEM,
    CONTROL_IDENTICAL_STEM,
    AnswerKey,
    Choice,
    Command,
    ControlMode,
    CriticError,
    ExitCode,
    Question,
    Rest,
    Status,
    SxsOptions,
    SxsOutcome,
    SxsWindowSource,
    ab_schema,
)
from listen_critic_sxs import (
    CompareHints,
    SuggestedWindowHint,
    WorstBarHint,
    format_sxs_report,
    load_compare_json,
    measure_window_dsp,
    plan_sxs_windows,
)
from scipy import signal as scipy_signal

TEST_MODEL: Final = "models/synthetic-sxs"
CLI_BIN: Final = "/bin/fake-critic-cli"
SAMPLE_RATE: Final = 44100
DEFAULT_BPM: Final = 120.0
FOUR_FOUR: Final = 4.0
THREE_FOUR: Final = 3.0
SEVEN_EIGHT: Final = 3.5
SEVEN_EIGHT_BPM: Final = 140.0
FILTER_ORDER: Final = 6
LOWPASS_HZ: Final = 420.0
REF_SLOT: Final = "_a"
CAND_SLOT: Final = "_b"


def _done(
    out: str = "", err: str = "", rc: int = 0
) -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess(["cmd"], rc, out, err)


def _ffmpeg_pass(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(list(argv), capture_output=True, text=True, check=False)


def _ab_env(choice: Choice, diff: str = "clearer transient balance") -> str:
    ans = {
        AnswerKey.DIFFERENCE: diff,
        AnswerKey.CHOICE: choice.value,
        AnswerKey.REASON: "heard",
    }
    cand = {
        Rest.FINISH_REASON: sc.FINISH_REASON_STOP,
        Rest.CONTENT: {Rest.PARTS: [{Rest.TEXT: json.dumps(ans)}]},
    }
    return json.dumps({Rest.MODEL_VERSION: "synthetic-probe", Rest.CANDIDATES: [cand]})


def _write_tones(
    path: Path,
    tones: Sequence[tuple[float, float]],
    *,
    duration_s: float,
    rate: int = SAMPLE_RATE,
) -> Path:
    t = np.arange(int(round(rate * duration_s)), dtype=np.float64) / rate
    mix = sum((amp * np.sin(2.0 * np.pi * f * t) for f, amp in tones), np.zeros_like(t))
    write_wav_pcm(path, PcmAudio((mix, mix * 0.97), rate))
    return path


def _pulsed_multiband(
    duration_s: float,
    *,
    bpm: float = DEFAULT_BPM,
    shift_eighths: int = 0,
    gain: float = 1.0,
) -> PcmAudio:
    t = np.arange(int(round(SAMPLE_RATE * duration_s)), dtype=np.float64) / SAMPLE_RATE
    spec = (
        (63.0, 0.24),
        (250.0, 0.20),
        (1000.0, 0.16),
        (4000.0, 0.14),
        (10000.0, 0.10),
    )
    carrier = sum((a * np.sin(2.0 * np.pi * f * t) for f, a in spec), np.zeros_like(t))
    step_idx = np.floor(t / (60.0 / (bpm * 2.0))).astype(np.int64) + shift_eighths
    out = carrier * np.where((step_idx % 2) == 0, 1.0, 0.08) * gain
    return PcmAudio((out, out * 0.96), SAMPLE_RATE)


def _req_parts(argv: Sequence[str]) -> tuple[Path, Path, list[str]]:
    req = json.loads(
        Path(argv[argv.index(sc.CLI_REQUEST_FLAG) + 1]).read_text(encoding="utf-8")
    )
    parts = req[Rest.CONTENTS][0][Rest.PARTS]
    clips = [
        Path(p[Rest.INLINE_DATA][Rest.DATA]) for p in parts if Rest.INLINE_DATA in p
    ]
    texts = [str(p[Rest.TEXT]) for p in parts if Rest.TEXT in p]
    return clips[0], clips[1], texts


def _win_idx(stem: str) -> int:
    return int(stem[stem.index("sxs_w") + len("sxs_w") :].split("_", 1)[0])


def _ctrl_choice(p1: Path, p2: Path) -> tuple[str, Choice] | None:
    stems = {p1.stem, p2.stem}
    if CONTROL_IDENTICAL_STEM in stems:
        return "neg", Choice.NO_DIFFERENCE
    if CONTROL_HARDCLIP_STEM in stems:
        return "pos", (
            Choice.CLIP_2 if p1.stem == CONTROL_HARDCLIP_STEM else Choice.CLIP_1
        )
    return None


def _assert_disjoint(plans: Sequence[sc.SxsWindowPlan]) -> None:
    for idx, p in enumerate(plans):
        assert (p.index, p.end_bar) == (idx, p.start_bar + p.bars - 1)
        assert (
            p.start_bar >= 1
            and p.bars >= 1
            and p.duration_s >= sc.MIN_WINDOW_DURATION_S - 1e-6
        )
    for a, b in zip(plans, plans[1:], strict=False):
        assert a.end_bar < b.start_bar
        assert a.ref_start_s + a.duration_s <= b.ref_start_s + 1e-4
        assert a.cand_start_s + a.duration_s <= b.cand_start_s + 1e-4


def test_plan_sxs_windows_bar_alignment_across_4_4_3_4_and_7_8() -> None:
    exact_44 = plan_sxs_windows(64.0, 64.0, DEFAULT_BPM, FOUR_FOUR, 8, 4)
    _assert_disjoint(exact_44)
    assert [(w.start_bar, w.end_bar) for w in exact_44] == [
        (1, 8),
        (9, 16),
        (17, 24),
        (25, 32),
    ]
    assert [w.ref_start_s for w in exact_44] == [0.0, 16.0, 32.0, 48.0]
    assert all(
        w.duration_s == pytest.approx(16.0) and w.source is SxsWindowSource.EVEN_GRID
        for w in exact_44
    )

    spread_44 = plan_sxs_windows(128.0, 130.0, DEFAULT_BPM, FOUR_FOUR, 8, 4)
    assert (
        len(spread_44) == 4
        and spread_44[0].start_bar == 1
        and spread_44[-1].end_bar == 64
    )
    _assert_disjoint(spread_44)
    assert all(
        w.ref_start_s == pytest.approx((w.start_bar - 1) * 2.0) for w in spread_44
    )
    assert spread_44 == plan_sxs_windows(128.0, 130.0, DEFAULT_BPM, FOUR_FOUR, 8, 4)

    waltz_34 = plan_sxs_windows(24.0, 24.0, DEFAULT_BPM, THREE_FOUR, 4, 4)
    _assert_disjoint(waltz_34)
    assert [w.ref_start_s for w in waltz_34] == [0.0, 6.0, 12.0, 18.0]
    assert all(w.duration_s == pytest.approx(6.0) for w in waltz_34)

    odd_78 = plan_sxs_windows(22.5, 22.5, SEVEN_EIGHT_BPM, SEVEN_EIGHT, 4, 3)
    assert len(odd_78) == 3 and odd_78[0].start_bar == 1 and odd_78[-1].end_bar == 15
    _assert_disjoint(odd_78)
    assert all(
        w.ref_start_s == pytest.approx((w.start_bar - 1) * 1.5)
        and w.duration_s == pytest.approx(6.0)
        for w in odd_78
    )


def test_plan_sxs_windows_short_clips_offsets_and_invalid_inputs() -> None:
    three_bar = plan_sxs_windows(6.4, 6.1, DEFAULT_BPM, FOUR_FOUR, 8, 4)
    assert len(three_bar) == 1 and three_bar[0].source is SxsWindowSource.SHORT_CLIP
    assert (three_bar[0].start_bar, three_bar[0].end_bar, three_bar[0].bars) == (
        1,
        3,
        3,
    )
    assert three_bar[0].duration_s == pytest.approx(6.0)

    sub_bar = plan_sxs_windows(1.5, 1.25, DEFAULT_BPM, FOUR_FOUR)
    assert len(sub_bar) == 1 and sub_bar[0].source is SxsWindowSource.SHORT_CLIP
    assert sub_bar[0].duration_s == pytest.approx(1.25)

    aligned = plan_sxs_windows(20.5, 18.5, DEFAULT_BPM, FOUR_FOUR, 4, 2, 2.5, 0.5)
    assert len(aligned) == 2
    _assert_disjoint(aligned)
    assert (aligned[0].ref_start_s, aligned[0].cand_start_s) == (
        pytest.approx(2.5),
        pytest.approx(0.5),
    )
    assert (aligned[1].ref_start_s, aligned[1].cand_start_s) == (
        pytest.approx(12.5),
        pytest.approx(10.5),
    )
    for w in aligned:
        assert w.duration_s == pytest.approx(8.0)
        assert (
            w.ref_start_s + w.duration_s <= 20.5
            and w.cand_start_s + w.duration_s <= 18.5
        )

    bad_calls: Sequence[Mapping[str, float | int]] = (
        {"ref_offset_s": 4.0},
        {"cand_offset_s": 3.7},
        {"bpm": 15.0},
        {"bpm": float("nan")},
        {"beats_per_bar": 0.5},
        {"bars_per_window": 0},
        {"max_windows": 13},
        {"ref_offset_s": -0.1},
    )
    for bad_kw in bad_calls:
        with pytest.raises(CriticError):
            plan_sxs_windows(4.0, 4.0, **bad_kw)  # type-checked via runtime validation


def _sug_dict(
    lbl: str, sb: int, eb: int, rs: float, gs: float, dur: float, score: float
) -> dict[str, object]:
    return {
        "label": lbl,
        "start_bar": sb,
        "end_bar": eb,
        "ref_start_secs": rs,
        "gen_start_secs": gs,
        "duration_secs": dur,
        "mean_score_100": score,
    }


def test_compare_json_suggested_windows_worst_bars_and_overrides(
    tmp_path: Path,
) -> None:
    cmp_path = tmp_path / "compare.json"
    sug = [
        _sug_dict("anchor_2", 13, 16, 23.5, 22.75, 7.5, 82.4),
        _sug_dict("anchor_1", 1, 4, 1.0, 0.25, 7.5, 90.1),
        _sug_dict("dup_1", 1, 4, 1.0, 0.25, 7.5, 50.0),
        _sug_dict("past_end", 25, 28, 46.0, 45.25, 7.5, 40.0),
    ]
    worst = [
        {"bar_number": 2, "bar_score": 0.12},
        {"bar_number": 8, "bar_score": 0.25},
        {"bar_number": 14, "bar_score": 0.30},
    ]
    payload = {
        "bpm": 96.0,
        "beats_per_bar": 3.0,
        "applied_ref_offset_secs": 1.0,
        "applied_gen_offset_secs": 0.25,
        "stem_comparison": {"suggested_sxs_windows": sug, "worst_bars": worst},
    }
    cmp_path.write_text(json.dumps(payload), encoding="utf-8")
    hints = load_compare_json(cmp_path)
    assert (hints.bpm, hints.beats_per_bar) == (pytest.approx(96.0), pytest.approx(3.0))
    assert (hints.ref_offset_s, hints.cand_offset_s) == (
        pytest.approx(1.0),
        pytest.approx(0.25),
    )

    plans = plan_sxs_windows(31.5, 30.5, 96.0, 3.0, 4, 4, 1.0, 0.25, hints)
    _assert_disjoint(plans)
    assert [(w.start_bar, w.end_bar, w.source, w.label) for w in plans] == [
        (1, 4, SxsWindowSource.SUGGESTED, "anchor_1"),
        (7, 10, SxsWindowSource.WORST_BAR, "worst_bar_8"),
        (13, 16, SxsWindowSource.SUGGESTED, "anchor_2"),
    ]
    assert plans[1].source_score == pytest.approx(0.25)

    capped = plan_sxs_windows(31.5, 30.5, 96.0, 3.0, 4, 2, 1.0, 0.25, hints)
    assert [(w.start_bar, w.end_bar) for w in capped] == [(1, 4), (13, 16)]

    top_path = tmp_path / "top_level.json"
    top_path.write_text(
        json.dumps(
            {"suggested_sxs_windows": [{"start_bar": 5, "bars": 4, "label": "sec_b"}]}
        ),
        encoding="utf-8",
    )
    top_plans = plan_sxs_windows(
        20.0, 20.0, bars_per_window=4, max_windows=2, hints=load_compare_json(top_path)
    )
    assert [(w.start_bar, w.end_bar, w.label) for w in top_plans] == [(5, 8, "sec_b")]

    dur_hints = CompareHints(
        suggested_windows=(SuggestedWindowHint(start_bar=2, duration_s=4.0),)
    )
    dur_plans = plan_sxs_windows(
        20.0, 20.0, bars_per_window=4, max_windows=2, hints=dur_hints
    )
    assert [
        (w.start_bar, w.end_bar, w.ref_start_s, w.duration_s) for w in dur_plans
    ] == [(2, 3, 2.0, 4.0)]

    # Uncovered worst bar (bar 10 of 32) inserts a WORST_BAR window alongside even anchors.
    wb_uncov = CompareHints(worst_bars=(WorstBarHint(10, 0.18),))
    wb_plans = plan_sxs_windows(
        64.0, 64.0, bars_per_window=4, max_windows=3, hints=wb_uncov
    )
    assert len(wb_plans) == 3
    _assert_disjoint(wb_plans)
    assert [(w.start_bar, w.end_bar, w.source) for w in wb_plans] == [
        (1, 4, SxsWindowSource.EVEN_GRID),
        (9, 12, SxsWindowSource.WORST_BAR),
        (29, 32, SxsWindowSource.EVEN_GRID),
    ]
    # Already-covered worst bar (bar 16 in 15..18) preserves the 3 even grid windows.
    wb_cov = plan_sxs_windows(
        64.0,
        64.0,
        bars_per_window=4,
        max_windows=3,
        hints=CompareHints(worst_bars=(WorstBarHint(16, 0.2),)),
    )
    assert any(w.start_bar <= 16 <= w.end_bar for w in wb_cov)
    # max_windows=1 centers directly on the single worst bar.
    wb_one = plan_sxs_windows(
        64.0, 64.0, bars_per_window=4, max_windows=1, hints=wb_uncov
    )
    assert len(wb_one) == 1 and wb_one[0].source is SxsWindowSource.WORST_BAR
    assert wb_one[0].start_bar <= 10 <= wb_one[0].end_bar


def test_compare_json_rejects_unreadable_and_malformed_payloads(tmp_path: Path) -> None:
    ref = _write_tones(tmp_path / "ref.wav", [(220.0, 0.2)], duration_s=4.0)
    cand = _write_tones(tmp_path / "cand.wav", [(220.0, 0.2)], duration_s=4.0)
    missing = tmp_path / "missing.json"
    with pytest.raises(CriticError, match="cannot read"):
        load_compare_json(missing)
    assert (
        main([Command.SXS.value, "--compare-json", str(missing), str(ref), str(cand)])
        == ExitCode.ERROR
    )

    bad_utf8 = tmp_path / "bad_utf8.json"
    bad_utf8.write_bytes(b"\xff\xfe\x00")
    with pytest.raises(CriticError, match="cannot read"):
        load_compare_json(bad_utf8)

    broken = tmp_path / "broken.json"
    broken.write_text("{not json", encoding="utf-8")
    with pytest.raises(CriticError, match="malformed"):
        load_compare_json(broken)
    cli_args = [
        Command.SXS.value,
        "--generate-cli",
        CLI_BIN,
        "--model",
        TEST_MODEL,
        "--compare-json",
        str(broken),
        str(ref),
        str(cand),
    ]
    assert (
        main(cli_args, runner=lambda _: _done(), sleeper=lambda _: None)
        == ExitCode.ERROR
    )

    bad_payloads: Sequence[object] = (
        [1, 2],
        {"bpm": True},
        {"bpm": 500.0},
        {"beats_per_bar": 0.0},
        {"applied_ref_offset_secs": -1.0},
        {"stem_comparison": "bad"},
        {"suggested_sxs_windows": "bad"},
        {"suggested_sxs_windows": [{"start_bar": 0}]},
        {"suggested_sxs_windows": [{"start_bar": 6, "end_bar": 4}]},
        {"suggested_sxs_windows": [{"start_bar": 1, "end_bar": 4, "bars": 2}]},
        {"suggested_sxs_windows": [{"start_bar": 1, "ref_start_secs": 0.0}]},
        {"suggested_sxs_windows": [{"start_bar": 1, "duration_secs": 0.0}]},
        {"suggested_sxs_windows": [{"start_bar": 1, "label": 42}]},
        {"stem_comparison": {"worst_bars": [{"bar_number": 0}]}},
        {"stem_comparison": {"worst_bars": [{"bar_number": 1, "bar_score": "low"}]}},
    )
    for idx, bad_obj in enumerate(bad_payloads):
        p = tmp_path / f"bad_{idx}.json"
        p.write_text(json.dumps(bad_obj), encoding="utf-8")
        with pytest.raises(CriticError):
            load_compare_json(p)


def test_objective_window_dsp_identical_vs_filtered_attenuated_and_shifted(
    tmp_path: Path,
) -> None:
    ref_wav = tmp_path / "ref_pulse.wav"
    write_wav_pcm(ref_wav, _pulsed_multiband(4.0))
    ref_pcm = read_wav_pcm(ref_wav)

    same = measure_window_dsp(ref_pcm, ref_pcm, DEFAULT_BPM)
    assert (same.band_mae_db, same.envelope_correlation, same.rms_delta_db) == (
        0.0,
        1.0,
        0.0,
    )
    assert same.ref_lufs == same.cand_lufs

    steady_pcm = read_wav_pcm(
        _write_tones(tmp_path / "st.wav", [(110.0, 0.2), (880.0, 0.1)], duration_s=2.0)
    )
    st_dsp = measure_window_dsp(steady_pcm, steady_pcm, DEFAULT_BPM)
    assert (st_dsp.band_mae_db, st_dsp.envelope_correlation) == (0.0, 1.0)

    drone_pcm = read_wav_pcm(
        _write_tones(tmp_path / "dr.wav", [(250.0, 0.2)], duration_s=4.0)
    )
    assert (
        measure_window_dsp(ref_pcm, drone_pcm, DEFAULT_BPM).envelope_correlation == 0.0
    )

    quiet_wav = tmp_path / "quiet.wav"
    write_wav_pcm(quiet_wav, _pulsed_multiband(4.0, gain=0.5))
    q_dsp = measure_window_dsp(ref_pcm, read_wav_pcm(quiet_wav), DEFAULT_BPM)
    assert q_dsp.rms_delta_db == pytest.approx(-6.02, abs=0.05)
    assert q_dsp.cand_lufs == pytest.approx(q_dsp.ref_lufs - 6.02, abs=0.05)
    assert q_dsp.band_mae_db < 0.05 and q_dsp.envelope_correlation == pytest.approx(
        1.0, abs=0.002
    )

    sos = scipy_signal.butter(
        FILTER_ORDER, LOWPASS_HZ / (0.5 * SAMPLE_RATE), btype="lowpass", output="sos"
    )
    lp_chs = tuple(
        np.asarray(scipy_signal.sosfilt(sos, ch), dtype=np.float64)
        for ch in ref_pcm.channels
    )
    lp_wav = tmp_path / "muffled.wav"
    write_wav_pcm(lp_wav, PcmAudio(lp_chs, SAMPLE_RATE))
    lp_dsp = measure_window_dsp(ref_pcm, read_wav_pcm(lp_wav), DEFAULT_BPM)
    assert lp_dsp.band_mae_db > 10.0 and lp_dsp.envelope_correlation > 0.95

    shifted_wav = tmp_path / "shifted.wav"
    write_wav_pcm(shifted_wav, _pulsed_multiband(4.0, shift_eighths=1))
    sh_dsp = measure_window_dsp(ref_pcm, read_wav_pcm(shifted_wav), DEFAULT_BPM)
    assert sh_dsp.envelope_correlation < -0.9 and sh_dsp.band_mae_db < 0.5


def test_sxs_multi_window_loudness_match_single_control_and_scoreboard(
    tmp_path: Path,
) -> None:
    ref_wav, cand_wav = tmp_path / "ref.wav", tmp_path / "cand.wav"
    write_wav_pcm(ref_wav, _pulsed_multiband(16.0, gain=0.85))
    write_wav_pcm(cand_wav, _pulsed_multiband(16.0, gain=0.34))
    plan_outcomes = (
        SxsOutcome.CANDIDATE,
        SxsOutcome.TIE,
        SxsOutcome.REFERENCE,
        SxsOutcome.CANDIDATE,
    )
    calls: list[str] = []
    lufs_gaps: list[float] = []

    def runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        if argv[0] == "ffmpeg":
            return _ffmpeg_pass(argv)
        p1, p2, _ = _req_parts(argv)
        if (ctrl := _ctrl_choice(p1, p2)) is not None:
            calls.append(ctrl[0])
            return _done(_ab_env(ctrl[1]))
        l1 = sig.approx_lufs(read_wav_pcm(p1).mono(), SAMPLE_RATE)
        l2 = sig.approx_lufs(read_wav_pcm(p2).mono(), SAMPLE_RATE)
        lufs_gaps.append(abs(l1 - l2))
        idx = _win_idx(p1.stem)
        calls.append(f"w{idx}")
        target = plan_outcomes[idx]
        if target is SxsOutcome.TIE:
            pick = Choice.NO_DIFFERENCE
        else:
            suf = CAND_SLOT if target is SxsOutcome.CANDIDATE else REF_SLOT
            pick = Choice.CLIP_1 if p1.stem.endswith(suf) else Choice.CLIP_2
        return _done(_ab_env(pick, f"window {idx} detail"))

    out_json = tmp_path / "sxs.json"
    argv = [
        Command.SXS.value,
        "--generate-cli",
        CLI_BIN,
        "--model",
        TEST_MODEL,
        "--bpm",
        "120",
        "--beats-per-bar",
        "4",
        "--bars-per-window",
        "2",
        "--max-windows",
        "4",
        "--trials-per-order",
        "1",
        "--out",
        str(out_json),
        str(ref_wav),
        str(cand_wav),
    ]
    assert main(argv, runner=runner, sleeper=lambda _: None) == ExitCode.OK
    assert (calls.count("neg"), calls.count("pos")) == (2, 2)
    assert [calls.count(f"w{i}") for i in range(4)] == [2, 2, 2, 2]
    assert len(lufs_gaps) == 8 and all(
        gap <= sc.MAX_MATCH_DELTA_DB for gap in lufs_gaps
    )

    data = json.loads(out_json.read_text(encoding="utf-8"))
    assert (
        data["status"] == Status.OK.value
        and data["control"]["status"] == Status.OK.value
    )
    assert (
        data["candidate_wins"],
        data["reference_wins"],
        data["ties"],
        data["inconclusive_windows"],
    ) == (2, 1, 1, 0)
    assert data["parity_rate"] == pytest.approx(0.75)
    assert data["mean_band_mae_db"] < 0.05
    assert data["mean_envelope_correlation"] == pytest.approx(1.0, abs=0.002)
    for w in data["windows"]:
        assert w["matched_lufs"] == pytest.approx(sc.DEFAULT_MATCH_LUFS, abs=0.2)
        assert w["gain_applied_cand_db"] - w["gain_applied_ref_db"] == pytest.approx(
            7.96, abs=0.15
        )
        assert w["dsp"]["rms_delta_db"] == pytest.approx(-7.96, abs=0.1)

    def ref_wins_runner(cmd: Sequence[str]) -> subprocess.CompletedProcess[str]:
        if cmd[0] == "ffmpeg":
            return _ffmpeg_pass(cmd)
        p1, _, _ = _req_parts(cmd)
        return _done(
            _ab_env(Choice.CLIP_1 if p1.stem.endswith(REF_SLOT) else Choice.CLIP_2)
        )

    ref_out = tmp_path / "ref_wins.json"
    ref_argv = [
        Command.SXS.value,
        "--generate-cli",
        CLI_BIN,
        "--model",
        TEST_MODEL,
        "--no-control",
        "--bars-per-window",
        "4",
        "--max-windows",
        "2",
        "--trials-per-order",
        "1",
        "--out",
        str(ref_out),
        str(ref_wav),
        str(cand_wav),
    ]
    assert main(ref_argv, runner=ref_wins_runner, sleeper=lambda _: None) == ExitCode.OK
    ref_data = json.loads(ref_out.read_text(encoding="utf-8"))
    assert ref_data["reference_wins"] == 2 and ref_data["parity_rate"] == 0.0


@pytest.mark.parametrize(
    ("mode", "exp_neg", "exp_pos"),
    [("neg_bias", False, True), ("pos_deaf", True, False)],
)
def test_sxs_control_failure_returns_unreliable_exit_one(
    tmp_path: Path, mode: str, exp_neg: bool, exp_pos: bool
) -> None:
    ref = _write_tones(
        tmp_path / "r.wav", [(110.0, 0.22), (880.0, 0.14)], duration_s=8.0
    )
    cand = _write_tones(
        tmp_path / "c.wav", [(110.0, 0.20), (660.0, 0.14)], duration_s=8.0
    )
    win_calls = 0

    def bad_runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        nonlocal win_calls
        if argv[0] == "ffmpeg":
            return _ffmpeg_pass(argv)
        p1, p2, _ = _req_parts(argv)
        stems = {p1.stem, p2.stem}
        if CONTROL_IDENTICAL_STEM in stems:
            return _done(
                _ab_env(Choice.CLIP_1 if mode == "neg_bias" else Choice.NO_DIFFERENCE)
            )
        if CONTROL_HARDCLIP_STEM in stems:
            if mode == "pos_deaf":
                return _done(_ab_env(Choice.NO_DIFFERENCE))
            return _done(
                _ab_env(
                    Choice.CLIP_2 if p1.stem == CONTROL_HARDCLIP_STEM else Choice.CLIP_1
                )
            )
        win_calls += 1
        return _done(_ab_env(Choice.CLIP_1))

    out = tmp_path / f"fail_{mode}.json"
    argv = [
        Command.SXS.value,
        "--generate-cli",
        CLI_BIN,
        "--model",
        TEST_MODEL,
        "--bars-per-window",
        "2",
        "--max-windows",
        "2",
        "--trials-per-order",
        "1",
        "--out",
        str(out),
        str(ref),
        str(cand),
    ]
    assert (
        main(argv, runner=bad_runner, sleeper=lambda _: None) == ExitCode.INCONCLUSIVE
    )
    assert win_calls == 0
    saved = json.loads(out.read_text(encoding="utf-8"))
    assert saved["status"] == Status.UNRELIABLE.value and saved["windows"] == []
    assert (
        saved["control"]["negative_passed"],
        saved["control"]["positive_passed"],
    ) == (exp_neg, exp_pos)
    assert (
        len(saved["control"]["diagnostics"]) == 1 and len(saved["planned_windows"]) == 2
    )
    assert (
        saved["mean_band_mae_db"] is None and saved["mean_envelope_correlation"] is None
    )


@pytest.mark.parametrize(
    ("bias", "first_rate"), [(Choice.CLIP_1, 1.0), (Choice.CLIP_2, 0.0)]
)
def test_sxs_counterbalanced_order_bias_cancels_to_inconclusive(
    tmp_path: Path, bias: Choice, first_rate: float
) -> None:
    ref = _write_tones(tmp_path / "r.wav", [(220.0, 0.25)], duration_s=8.0)
    cand = _write_tones(tmp_path / "c.wav", [(330.0, 0.12)], duration_s=8.0)
    work = tmp_path / f"work_{bias.value}"
    work.mkdir()
    prefaces: list[str] = []

    def runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        if argv[0] == "ffmpeg":
            return _ffmpeg_pass(argv)
        prefaces.append(_req_parts(argv)[2][0])
        return _done(_ab_env(bias, "position bias"))

    opts = SxsOptions(
        bars_per_window=2,
        max_windows=2,
        trials_per_order=2,
        control=ControlMode.OFF,
        loudness_match=False,
    )
    rep = sxs_command(
        Session(GenerateBackend(CLI_BIN, work, runner, lambda _: None, TEST_MODEL), 2),
        ref,
        cand,
        opts,
    )
    assert rep.status is Status.OK and rep.parity_rate == 0.0
    assert (
        rep.candidate_wins,
        rep.reference_wins,
        rep.ties,
        rep.inconclusive_windows,
    ) == (0, 0, 0, 2)
    assert all(p == AB_PREFACE_UNMATCHED for p in prefaces)
    for w in rep.windows:
        assert (
            w.outcome is SxsOutcome.INCONCLUSIVE
            and w.winner is None
            and w.matched_lufs is None
        )
        assert (w.gain_applied_ref_db, w.gain_applied_cand_db) == (0.0, 0.0)
        assert (w.summary.picks_a, w.summary.picks_b, w.summary.ties) == (2, 2, 0)
        assert w.summary.first_position_rate == pytest.approx(first_rate)


def test_sxs_cli_compare_json_production_parity_roundtrip_and_http_backend(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    assert Question.PRODUCTION_PARITY.slug in sc.QUESTION_BY_SLUG
    assert ab_schema() == ab_schema()

    ref_wav, cand_wav = tmp_path / "ref_full.wav", tmp_path / "cand_full.wav"
    write_wav_pcm(ref_wav, _pulsed_multiband(10.0))
    write_wav_pcm(cand_wav, _pulsed_multiband(9.0))
    # Prepend 1.0 s tone on ref_wav so ref[1..9s] matches cand[0..8s] exactly!
    lead = np.full(SAMPLE_RATE, 0.05, dtype=np.float64)
    cand_pcm = read_wav_pcm(cand_wav)
    aligned_ref = tuple(np.concatenate([lead, ch]) for ch in cand_pcm.channels)
    write_wav_pcm(ref_wav, PcmAudio(aligned_ref, SAMPLE_RATE))

    cmp_file = tmp_path / "ref_cmp.json"
    cmp_data = {
        "bpm": 120.0,
        "beats_per_bar": 4.0,
        "applied_ref_offset_secs": 1.0,
        "applied_gen_offset_secs": 0.0,
        "stem_comparison": {
            "suggested_sxs_windows": [
                _sug_dict("anchor_1", 1, 2, 1.0, 0.0, 4.0, 95.0),
                _sug_dict("lowest_scoring", 3, 4, 5.0, 4.0, 4.0, 71.5),
            ]
        },
    }
    cmp_file.write_text(json.dumps(cmp_data), encoding="utf-8")
    seen_prompts: list[str] = []

    def tie_http(
        _m: str, _u: str, body: bytes | None, _h: Mapping[str, str], _t: float
    ) -> HttpResponse:
        assert body is not None
        parts = json.loads(body.decode("utf-8"))[Rest.CONTENTS][0][Rest.PARTS]
        seen_prompts.extend(str(p[Rest.TEXT]) for p in parts if Rest.TEXT in p)
        return HttpResponse(200, _ab_env(Choice.NO_DIFFERENCE, "matched balance"))

    monkeypatch.setenv("GEMINI_API_KEY", "unit-test-token")
    out_json = tmp_path / "parity.json"
    argv = [
        Command.SXS.value,
        "--backend",
        "gemini",
        "--model",
        TEST_MODEL,
        "--compare-json",
        str(cmp_file),
        "--question",
        Question.PRODUCTION_PARITY.slug,
        "--no-control",
        "--compact-wav",
        "--no-response-schema",
        "--trials-per-order",
        "1",
        "--out",
        str(out_json),
        str(ref_wav),
        str(cand_wav),
    ]
    assert main(argv, sleeper=lambda _: None, http_transport=tie_http) == ExitCode.OK
    stdout = capsys.readouterr().out
    assert (
        "scoreboard (2 windows): candidate=0 reference=0 tie=2 inconclusive=0" in stdout
    )
    assert "parity_rate=100.00%" in stdout
    assert "suggested:anchor_1" in stdout and "suggested:lowest_scoring" in stdout
    assert any(Question.PRODUCTION_PARITY.prompt in t for t in seen_prompts)

    saved = json.loads(out_json.read_text(encoding="utf-8"))
    assert saved["question"] == Question.PRODUCTION_PARITY.slug
    assert (saved["ref_offset_s"], saved["cand_offset_s"]) == (
        pytest.approx(1.0),
        pytest.approx(0.0),
    )
    assert saved["ties"] == 2 and saved["parity_rate"] == pytest.approx(1.0)
    assert (
        saved["mean_band_mae_db"] == 0.0 and saved["mean_envelope_correlation"] == 1.0
    )

    work = tmp_path / "work_override"
    work.mkdir()

    def tie_cli(cmd: Sequence[str]) -> subprocess.CompletedProcess[str]:
        return (
            _ffmpeg_pass(cmd)
            if cmd[0] == "ffmpeg"
            else _done(_ab_env(Choice.NO_DIFFERENCE))
        )

    opts = SxsOptions(
        bpm=100.0,
        ref_offset_s=1.5,
        compare_json=cmp_file,
        trials_per_order=1,
        control=ControlMode.OFF,
    )
    rep = sxs_command(
        Session(GenerateBackend(CLI_BIN, work, tie_cli, lambda _: None, TEST_MODEL), 1),
        ref_wav,
        cand_wav,
        opts,
    )
    assert (rep.bpm, rep.ref_offset_s) == (pytest.approx(100.0), pytest.approx(1.5))
    assert rep.windows[0].window.ref_start_s == pytest.approx(1.5)
    as_json = rep.to_json_dict()
    assert json.loads(json.dumps(as_json, allow_nan=False)) == as_json
    assert rep.windows[0].to_json_dict()["outcome"] == SxsOutcome.TIE.value
    assert format_sxs_report(rep) == format_report(rep)


def test_sxs_leaves_zero_leftover_temp_files_on_error(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    clean_tmp = tmp_path / "isolated_tmp"
    clean_tmp.mkdir()
    monkeypatch.setenv("TMPDIR", str(clean_tmp))
    monkeypatch.setattr("tempfile.tempdir", None)

    ref = _write_tones(tmp_path / "ref.wav", [(220.0, 0.25)], duration_s=8.0)
    cand = _write_tones(tmp_path / "cand.wav", [(220.0, 0.25)], duration_s=8.0)
    silent = tmp_path / "silent.wav"
    write_wav_pcm(
        silent, PcmAudio((np.zeros(SAMPLE_RATE * 4, dtype=np.float64),), SAMPLE_RATE)
    )

    def fail_w1(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        if argv[0] == "ffmpeg":
            return _ffmpeg_pass(argv)
        if _win_idx(_req_parts(argv)[0].stem) >= 1:
            return _done(err="backend failure", rc=1)
        return _done(_ab_env(Choice.NO_DIFFERENCE))

    err_argv = [
        Command.SXS.value,
        "--generate-cli",
        CLI_BIN,
        "--model",
        TEST_MODEL,
        "--no-control",
        "--bars-per-window",
        "2",
        "--max-windows",
        "2",
        "--trials-per-order",
        "1",
        str(ref),
        str(cand),
    ]
    assert main(err_argv, runner=fail_w1, sleeper=lambda _: None) == ExitCode.ERROR
    assert list(clean_tmp.iterdir()) == []

    off_argv = [
        Command.SXS.value,
        "--generate-cli",
        CLI_BIN,
        "--model",
        TEST_MODEL,
        "--ref-offset",
        "99",
        str(ref),
        str(cand),
    ]
    assert main(off_argv, runner=fail_w1, sleeper=lambda _: None) == ExitCode.ERROR
    assert list(clean_tmp.iterdir()) == []

    work = tmp_path / "work_silent"
    work.mkdir()
    be = GenerateBackend(CLI_BIN, work, _ffmpeg_pass, lambda _: None, TEST_MODEL)
    with pytest.raises(CriticError, match="silent"):
        sxs_command(
            Session(be, 1), ref, silent, SxsOptions(bars_per_window=1, max_windows=1)
        )
    assert list(work.iterdir()) == []
