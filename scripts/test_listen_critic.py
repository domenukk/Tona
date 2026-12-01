"""Behavioral unit tests for `listen_critic.py`, `listen_critic_dsp.py`, and `listen_critic_schema.py`."""

from __future__ import annotations

import dataclasses
import json
import subprocess
import wave
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Final

import numpy as np
import pytest
from listen_critic import (
    GenerateBackend,
    Session,
    ab_command,
    answer_text,
    build_request,
    classify_failure,
    cluster_recurring,
    describe_command,
    format_report,
    genre_command,
    inventory_command,
    main,
    parse_answer,
    parse_cli_output,
    recurring_issues,
    resolve_generate_cli,
    strip_json_fences,
    summarize_ab,
    summarize_ratings,
    with_retries,
)
from listen_critic_dsp import (
    PcmAudio,
    ground_issues_with_dsp,
    measure_dsp_grounding,
    read_wav_pcm,
    safe_temp_root,
    stage_clip,
    write_wav_pcm,
)
from listen_critic_schema import (
    COMPACT_WAV_CHANNELS,
    COMPACT_WAV_RATE_HZ,
    CONTROL_HARDCLIP_STEM,
    CONTROL_IDENTICAL_STEM,
    CRITIC_CLI_ENV,
    DEFAULT_CLI_NAME,
    DEFAULT_MAX_OUTPUT_TOKENS,
    AbOptions,
    AbTrial,
    AnswerKey,
    Aspect,
    AudioFormat,
    BoringMoment,
    Choice,
    ClipWindow,
    Command,
    CommandRunner,
    ControlMode,
    CriticError,
    DescribeOptions,
    DescribeTrial,
    DspGrounding,
    Element,
    ExitCode,
    GenreOptions,
    GenreReport,
    InventoryOptions,
    InventoryTrial,
    Issue,
    MalformedOutputError,
    Order,
    Rest,
    Schema,
    SchemaMode,
    Status,
    TimedNote,
    TransientError,
    Verdict,
    ab_schema,
    describe_schema,
    genre_schema,
    inventory_schema,
    pick_for,
)

TEST_MODEL: Final = "models/synthetic-alpha"
PROBE_MODEL_ID: Final = "synthetic-beta"
CLI_BIN: Final = "/bin/fake-generate"
SAMPLE_RATE: Final = 44100
TEST_DURATION_S: Final = 2.0


def _completed(
    stdout: str = "", stderr: str = "", returncode: int = 0
) -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess(["cmd"], returncode, stdout, stderr)


def _envelope(
    answer: Mapping[str, object] | str,
    *,
    finish: str = "STOP",
    camel_case: bool = False,
) -> str:
    raw_text = answer if isinstance(answer, str) else json.dumps(answer)
    finish_key = Rest.FINISH_REASON_CAMEL if camel_case else Rest.FINISH_REASON
    model_key = Rest.MODEL_VERSION_CAMEL if camel_case else Rest.MODEL_VERSION
    return json.dumps(
        {
            model_key: PROBE_MODEL_ID,
            Rest.CANDIDATES: [
                {
                    finish_key: finish,
                    Rest.CONTENT: {
                        Rest.PARTS: [
                            {Rest.TEXT: "internal reasoning...", Rest.THOUGHT: True},
                            {Rest.TEXT: raw_text},
                        ]
                    },
                }
            ],
        }
    )


def _write_tone_wav(
    path: Path,
    tones: Sequence[tuple[float, float]],
    *,
    duration_s: float = TEST_DURATION_S,
    rate: int = SAMPLE_RATE,
    stereo: bool = True,
    dc_offset: float = 0.0,
) -> Path:
    t = np.arange(int(rate * duration_s), dtype=np.float64) / rate
    signal = np.full_like(t, dc_offset)
    for freq_hz, amp in tones:
        signal = signal + amp * np.sin(2.0 * np.pi * freq_hz * t)
    channels = (signal, signal * 0.98) if stereo else (signal,)
    write_wav_pcm(path, PcmAudio(channels, rate))
    return path


def _encode_mp3(wav_path: Path, mp3_path: Path) -> Path:
    subprocess.run(
        [
            "ffmpeg",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            str(wav_path),
            "-b:a",
            "192k",
            str(mp3_path),
        ],
        check=True,
    )
    return mp3_path


def _describe_payload(
    *,
    issues: Sequence[Mapping[str, object]] | None = None,
    instruments: Sequence[str] = ("punchy kick", "warm bass", "bright lead"),
    rating: int = 7,
) -> dict[str, object]:
    default_issues: list[Mapping[str, object]] = [
        {
            AnswerKey.TIME_S: 1.0,
            AnswerKey.ELEMENT: Element.LEAD.value,
            AnswerKey.PROBLEM: "Lead synth masks the vocal hook",
        }
    ]
    return {
        AnswerKey.INSTRUMENTS: list(instruments),
        AnswerKey.ISSUES: list(default_issues if issues is None else issues),
        AnswerKey.BORING: [
            {
                AnswerKey.START_S: 0.5,
                AnswerKey.END_S: 1.5,
                AnswerKey.REASON: "Static loop",
            }
        ],
        AnswerKey.STRONGEST: Element.BASS.value,
        AnswerKey.WEAKEST: Element.LEAD.value,
        AnswerKey.RATINGS: {aspect.value: rating for aspect in Aspect},
        AnswerKey.SUMMARY: "Solid groove with a slightly sharp lead.",
    }


def _inventory_payload(issues: Sequence[Mapping[str, object]]) -> dict[str, object]:
    return {
        AnswerKey.INSTRUMENTS: ["sub bass", "four-on-the-floor kick", "crisp open hat"],
        AnswerKey.RHYTHM_GROOVE: "Steady 4/4 kick with offbeat open hat and syncopated sub",
        AnswerKey.ISSUES: list(issues),
        AnswerKey.SUMMARY: "Driving club rhythm section.",
    }


def _genre_payload(
    is_genre: bool,
    authenticity: int,
    breaks: Sequence[str] = ("the chord stab is a buzzy saw lead",),
) -> dict[str, object]:
    return {
        AnswerKey.HEARD: "909 kick on every beat, swung hats, warm Fm9 chord pad",
        AnswerKey.IS_GENRE: is_genre,
        AnswerKey.SOUNDS_LIKE: "deep house" if is_genre else "tech house",
        AnswerKey.BREAKS: [] if is_genre else list(breaks),
        AnswerKey.AUTHENTICITY: authenticity,
        AnswerKey.CHANGES: ["soften the chord stab filter cutoff"],
    }


def _ab_answer(choice: Choice, diff: str = "clearer fidelity") -> str:
    return _envelope(
        {
            AnswerKey.DIFFERENCE: diff,
            AnswerKey.CHOICE: choice.value,
            AnswerKey.REASON: "audible",
        }
    )


def _calibrated_ab_choice(
    first_path: Path, second_path: Path, *, prefer_a: bool = True
) -> Choice:
    """Simulated calibrated listener: ties identical pairs, rejects hard-clip, prefers A or B."""
    names = {first_path.stem, second_path.stem}
    if CONTROL_IDENTICAL_STEM in names:
        return Choice.NO_DIFFERENCE
    if CONTROL_HARDCLIP_STEM in names:
        return (
            Choice.CLIP_2 if first_path.stem == CONTROL_HARDCLIP_STEM else Choice.CLIP_1
        )
    target_suffix = "clip_a" if prefer_a else "clip_b"
    return Choice.CLIP_1 if first_path.stem.endswith(target_suffix) else Choice.CLIP_2


def _collect_number_nodes(node: object) -> list[dict[str, object]]:
    found: list[dict[str, object]] = []
    if isinstance(node, dict):
        if node.get(Schema.TYPE) == Schema.NUMBER:
            found.append(node)
        for value in node.values():
            found.extend(_collect_number_nodes(value))
    elif isinstance(node, list):
        for item in node:
            found.extend(_collect_number_nodes(item))
    return found


def test_schemas_are_static_and_free_of_per_duration_float_bounds() -> None:
    for builder in (describe_schema, inventory_schema, genre_schema, ab_schema):
        first = builder()
        second = builder()
        assert first == second
        assert first[Schema.TYPE] == Schema.OBJECT
        for number_node in _collect_number_nodes(first):
            assert number_node.get(Schema.MINIMUM) == 0.0
            assert Schema.MAXIMUM not in number_node

    assert len(_collect_number_nodes(describe_schema())) == 3
    assert len(_collect_number_nodes(inventory_schema())) == 1


def test_python_timestamp_validation_clamps_slack_and_rejects_out_of_bounds() -> None:
    # Within TIME_RANGE_SLACK_S (10.0 + 0.7 <= 11.0): accepted and clamped to duration_s.
    clamped_issue = Issue.parse(
        {
            AnswerKey.TIME_S: 10.7,
            AnswerKey.ELEMENT: "lead",
            AnswerKey.PROBLEM: "tail click",
        },
        duration_s=10.0,
    )
    assert clamped_issue.time_s == pytest.approx(10.0)

    clamped_inv = InventoryTrial.parse(
        _inventory_payload(
            [
                {
                    AnswerKey.TIME_S: 8.6,
                    AnswerKey.ELEMENT: "fx",
                    AnswerKey.PROBLEM: "abrupt cut",
                }
            ]
        ),
        duration_s=8.0,
    )
    assert clamped_inv.issues[0].time_s == pytest.approx(8.0)

    # Outside slack, negative, NaN, Inf, and bool are strictly rejected.
    for bad_time in (-0.1, 11.2, float("nan"), float("inf"), True):
        with pytest.raises(MalformedOutputError):
            Issue.parse(
                {
                    AnswerKey.TIME_S: bad_time,
                    AnswerKey.ELEMENT: "lead",
                    AnswerKey.PROBLEM: "bad",
                },
                duration_s=10.0,
            )

    bad_boring = _describe_payload()
    bad_boring[AnswerKey.BORING] = [
        {AnswerKey.START_S: 1.8, AnswerKey.END_S: 0.4, AnswerKey.REASON: "inverted"}
    ]
    with pytest.raises(MalformedOutputError):
        DescribeTrial.parse(bad_boring, TEST_DURATION_S)

    missing_instruments = _describe_payload()
    del missing_instruments[AnswerKey.INSTRUMENTS]
    with pytest.raises(MalformedOutputError):
        DescribeTrial.parse(missing_instruments, TEST_DURATION_S)

    ok_moment = BoringMoment.parse(
        {AnswerKey.START_S: 1.0, AnswerKey.END_S: 2.0, AnswerKey.REASON: "ok"}, 10.0
    )
    assert ok_moment.reason == "ok"


def test_build_request_token_budget_audio_format_and_schema_modes(
    tmp_path: Path,
) -> None:
    wav_clip = tmp_path / "excerpt.wav"
    mp3_clip = tmp_path / "excerpt.mp3"
    wav_clip.write_bytes(b"RIFF")
    mp3_clip.write_bytes(b"ID3")

    assert AudioFormat.from_path(wav_clip) is AudioFormat.WAV
    assert AudioFormat.WAV.value == "audio/wav"
    assert AudioFormat.from_path(mp3_clip) is AudioFormat.MP3
    assert AudioFormat.MP3.value == "audio/mpeg"
    with pytest.raises(CriticError):
        AudioFormat.from_path(tmp_path / "bad.ogg")

    strict_req = build_request(
        TEST_MODEL, ["Compare:", wav_clip, mp3_clip], ab_schema()
    )
    assert strict_req[Rest.MODEL] == TEST_MODEL
    strict_contents = strict_req[Rest.CONTENTS]
    assert isinstance(strict_contents, list)
    strict_parts = strict_contents[0][Rest.PARTS]
    assert strict_parts[1] == {
        Rest.INLINE_DATA: {Rest.MIME_TYPE: "audio/wav", Rest.DATA: str(wav_clip)}
    }
    assert strict_parts[2] == {
        Rest.INLINE_DATA: {Rest.MIME_TYPE: "audio/mpeg", Rest.DATA: str(mp3_clip)}
    }
    strict_cfg = strict_req[Rest.GENERATION_CONFIG]
    assert strict_cfg == {
        Rest.MAX_OUTPUT_TOKENS: DEFAULT_MAX_OUTPUT_TOKENS,
        Rest.RESPONSE_MIME_TYPE: "application/json",
        Rest.RESPONSE_SCHEMA: ab_schema(),
    }

    prompt_req = build_request(
        TEST_MODEL,
        ["Review:", wav_clip],
        describe_schema(),
        max_output_tokens=4096,
        schema_mode=SchemaMode.PROMPT,
    )
    prompt_cfg = prompt_req[Rest.GENERATION_CONFIG]
    assert isinstance(prompt_cfg, dict)
    assert prompt_cfg == {Rest.MAX_OUTPUT_TOKENS: 4096}
    assert Rest.RESPONSE_SCHEMA not in prompt_cfg
    assert Rest.RESPONSE_MIME_TYPE not in prompt_cfg
    prompt_contents = prompt_req[Rest.CONTENTS]
    assert isinstance(prompt_contents, list)
    spec_text = prompt_contents[0][Rest.PARTS][-1][Rest.TEXT]
    for required_token in (
        "instruments_heard",
        "issues",
        "sub",
        "ratings",
        "integer(1..10)",
    ):
        assert required_token in spec_text

    with pytest.raises(CriticError):
        build_request(TEST_MODEL, ["x"], ab_schema(), max_output_tokens=16)


def test_prod_quota_bucket_max_tokens_and_prompt_mode_fence_parsing(
    tmp_path: Path,
) -> None:
    clip = _write_tone_wav(tmp_path / "song.wav", [(220.0, 0.2), (1000.0, 0.2)])
    out_json = tmp_path / "report.json"
    recorded_argvs: list[list[str]] = []
    recorded_requests: list[dict[str, object]] = []

    def runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        cmd = list(argv)
        recorded_argvs.append(cmd)
        if cmd[0] == CLI_BIN and "mix" in cmd:
            return _completed(stdout=_envelope({"ok": True}, camel_case=True))
        req_idx = cmd.index("-request")
        req = json.loads(Path(cmd[req_idx + 1]).read_text(encoding="utf-8"))
        recorded_requests.append(req)
        fenced = f"```json\n{json.dumps(_describe_payload())}\n```\n"
        return _completed(stdout=_envelope(fenced, camel_case=True))

    code = main(
        [
            Command.DESCRIBE.value,
            "--generate-cli",
            CLI_BIN,
            "--prod",
            "--quota-bucket",
            "team/audio-eval",
            "--max-output-tokens",
            "12288",
            "--schema-mode",
            "prompt",
            "--trials",
            "2",
            "--out",
            str(out_json),
            str(clip),
        ],
        runner=runner,
        sleeper=lambda _: None,
    )
    assert code == ExitCode.OK
    # Probe command carries -prod and -quota-bucket before `mix`.
    probe_cmd = recorded_argvs[0]
    assert probe_cmd.index("-prod") < probe_cmd.index("mix")
    assert probe_cmd.index("-quota-bucket=team/audio-eval") < probe_cmd.index("mix")

    # Every generate -request call carries -prod and -quota-bucket strictly before -request.
    request_cmds = [cmd for cmd in recorded_argvs if "-request" in cmd]
    assert len(request_cmds) == 2
    for cmd in request_cmds:
        req_pos = cmd.index("-request")
        assert cmd.index("-prod") < req_pos
        assert cmd.index("-quota-bucket=team/audio-eval") < req_pos

    for req in recorded_requests:
        assert req[Rest.MODEL] == f"models/{PROBE_MODEL_ID}"
        gen_cfg = req[Rest.GENERATION_CONFIG]
        assert gen_cfg == {Rest.MAX_OUTPUT_TOKENS: 12288}
        assert Rest.RESPONSE_SCHEMA not in gen_cfg

    saved = json.loads(out_json.read_text(encoding="utf-8"))
    assert saved["status"] == "ok"
    assert saved["model"] == f"models/{PROBE_MODEL_ID}"
    assert strip_json_fences('```\n{"a": 1}\n```') == '{"a": 1}'
    nested_fenced = 'Here is the JSON:\n```json\n{"a": "code ``` inside"}\n```'
    assert strip_json_fences(nested_fenced) == '{"a": "code ``` inside"}'
    assert parse_answer(nested_fenced) == {"a": "code ``` inside"}
    assert parse_answer(
        '```json\n{"a": "first ``` and ``` second"}\n```\nTrailing note.'
    ) == {"a": "first ``` and ``` second"}
    assert parse_answer('{"a": "raw ``` inside"}') == {"a": "raw ``` inside"}
    assert parse_answer('```json\n{"a": "unclosed ``` inside"}') == {
        "a": "unclosed ``` inside"
    }


def test_parse_cli_output_failures_and_retry_backoff() -> None:
    with pytest.raises(CriticError):
        parse_cli_output(
            _completed(stdout="not-json", stderr="fatal error", returncode=1)
        )
    with pytest.raises(TransientError):
        parse_cli_output(
            _completed(
                stdout="", stderr="UNAVAILABLE: PREFILL_QUEUE_PREEMPTED", returncode=1
            )
        )
    with pytest.raises(MalformedOutputError):
        answer_text(
            parse_cli_output(_completed(stdout=_envelope({}, finish="MAX_TOKENS")))
        )
    with pytest.raises(MalformedOutputError):
        parse_answer("```json\nnot-json\n```")

    assert isinstance(classify_failure("DEADLINE_EXCEEDED"), TransientError)
    assert not isinstance(classify_failure("Invalid argument"), TransientError)

    delays: list[float] = []
    calls = 0

    def flaky() -> str:
        nonlocal calls
        calls += 1
        if calls < 3:
            raise TransientError("resource_exhausted")
        return "ok"

    assert with_retries(flaky, "unit", delays.append) == "ok"
    assert calls == 3 and len(delays) == 2 and delays[1] > delays[0]


def test_staging_prevents_hidden_dot_gemini_path_leakage_for_wav_and_mp3(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    hidden_dir = tmp_path / ".gemini" / "scratch"
    hidden_dir.mkdir(parents=True)
    wav_in = _write_tone_wav(hidden_dir / "render_a.wav", [(110.0, 0.2), (880.0, 0.15)])
    mp3_in = _encode_mp3(
        _write_tone_wav(hidden_dir / "src_b.wav", [(110.0, 0.2), (1320.0, 0.15)]),
        hidden_dir / "render_b.mp3",
    )

    inlined_paths: list[tuple[str, str]] = []

    def runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        if argv[0] == "ffmpeg":
            return subprocess.run(
                list(argv), capture_output=True, text=True, check=False
            )
        req = json.loads(
            Path(argv[argv.index("-request") + 1]).read_text(encoding="utf-8")
        )
        parts = req[Rest.CONTENTS][0][Rest.PARTS]
        audio_parts = [p[Rest.INLINE_DATA] for p in parts if Rest.INLINE_DATA in p]
        inlined_paths.extend(
            (inline[Rest.MIME_TYPE], inline[Rest.DATA]) for inline in audio_parts
        )
        p1, p2 = Path(audio_parts[0][Rest.DATA]), Path(audio_parts[1][Rest.DATA])
        return _completed(
            stdout=_ab_answer(_calibrated_ab_choice(p1, p2, prefer_a=True))
        )

    # Even if TMPDIR points inside ~/.gemini, safe_temp_root falls back to /tmp.
    monkeypatch.setenv("TMPDIR", str(hidden_dir))
    monkeypatch.setattr("tempfile.tempdir", None)
    root = safe_temp_root()
    assert ".gemini" not in root.parts

    out_json = tmp_path / "ab_mixed.json"
    code = main(
        [
            Command.AB.value,
            "--generate-cli",
            CLI_BIN,
            "--model",
            TEST_MODEL,
            "--trials-per-order",
            "1",
            "--out",
            str(out_json),
            str(wav_in),
            str(mp3_in),
        ],
        runner=runner,
        sleeper=lambda _: None,
    )
    assert code == ExitCode.OK
    assert inlined_paths
    for mime, path_str in inlined_paths:
        assert ".gemini" not in Path(path_str).parts
        assert mime in {"audio/wav", "audio/mpeg"}
    seen_mimes = {mime for mime, _ in inlined_paths}
    assert seen_mimes == {"audio/wav", "audio/mpeg"}

    # Direct backend guards reject hidden workdirs and unstaged media paths.
    with pytest.raises(CriticError):
        GenerateBackend(CLI_BIN, hidden_dir, runner, lambda _: None, TEST_MODEL)
    clean_work = tmp_path / "clean_work"
    clean_work.mkdir()
    backend = GenerateBackend(CLI_BIN, clean_work, runner, lambda _: None, TEST_MODEL)
    with pytest.raises(CriticError):
        backend.ask([wav_in, "describe"], ab_schema(), "leak_attempt")


def test_window_slicing_and_compact_wav_conversion(tmp_path: Path) -> None:
    # Build a 4.0 s stereo 44.1 kHz clip: 220 Hz in [0..1.5s), 4000 Hz in [1.5..3.0s), 220 Hz in [3..4s).
    rate = SAMPLE_RATE
    t_a = np.arange(int(rate * 1.5), dtype=np.float64) / rate
    t_b = np.arange(int(rate * 1.5), dtype=np.float64) / rate
    t_c = np.arange(int(rate * 1.0), dtype=np.float64) / rate
    full = np.concatenate(
        [
            0.3 * np.sin(2.0 * np.pi * 220.0 * t_a),
            0.3 * np.sin(2.0 * np.pi * 7000.0 * t_b),
            0.3 * np.sin(2.0 * np.pi * 220.0 * t_c),
        ]
    )
    source = tmp_path / "arrangement.wav"
    write_wav_pcm(source, PcmAudio((full, full), rate))

    workdir = tmp_path / "work"
    workdir.mkdir()
    backend = GenerateBackend(CLI_BIN, workdir, model=TEST_MODEL)
    window = ClipWindow.parse("1.6:1.2")
    assert (window.start_s, window.duration_s) == (
        pytest.approx(1.6),
        pytest.approx(1.2),
    )

    sliced = stage_clip(backend, source, "hook", window=window, compact_wav=True)
    assert sliced.parent == workdir.resolve()
    assert AudioFormat.from_path(sliced) is AudioFormat.WAV
    with wave.open(str(sliced), "rb") as wav:
        assert wav.getframerate() == COMPACT_WAV_RATE_HZ
        assert wav.getnchannels() == COMPACT_WAV_CHANNELS
        assert wav.getsampwidth() == 2
        assert wav.getnframes() / wav.getframerate() == pytest.approx(1.2, abs=0.03)

    sliced_pcm = read_wav_pcm(sliced)
    dsp = measure_dsp_grounding(sliced_pcm)
    # The extracted [1.6s, 2.8s] window holds the 7 kHz passage, not the 220 Hz outer sections.
    assert dsp.top_end_energy_share > 0.90
    assert dsp.low_end_energy_share < 0.01

    for bad_spec in ("12", "-1:5", "2:0", "2:-3", "nan:4", "1:inf", ":5"):
        with pytest.raises(ValueError):
            ClipWindow.parse(bad_spec)


def _make_control_runner(mode: str) -> tuple[list[str], CommandRunner]:
    calls: list[str] = []

    def runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        req = json.loads(
            Path(argv[argv.index("-request") + 1]).read_text(encoding="utf-8")
        )
        parts = req[Rest.CONTENTS][0][Rest.PARTS]
        p1, p2 = (
            Path(p[Rest.INLINE_DATA][Rest.DATA]) for p in parts if Rest.INLINE_DATA in p
        )
        stems = {p1.stem, p2.stem}
        if CONTROL_IDENTICAL_STEM in stems:
            calls.append("neg")
            if mode == "first_bias":
                choice = Choice.CLIP_1
            elif mode == "second_bias":
                choice = Choice.CLIP_2
            elif mode == "neg_single_hallucination":
                choice = (
                    Choice.CLIP_1 if calls.count("neg") == 1 else Choice.NO_DIFFERENCE
                )
            else:
                choice = Choice.NO_DIFFERENCE
        elif CONTROL_HARDCLIP_STEM in stems:
            calls.append("pos")
            if mode == "deaf":
                choice = Choice.NO_DIFFERENCE
            elif mode == "inverted_pos":
                choice = (
                    Choice.CLIP_1 if p1.stem == CONTROL_HARDCLIP_STEM else Choice.CLIP_2
                )
            else:
                choice = (
                    Choice.CLIP_2 if p1.stem == CONTROL_HARDCLIP_STEM else Choice.CLIP_1
                )
        else:
            calls.append("ab")
            choice = _calibrated_ab_choice(p1, p2, prefer_a=True)
        return _completed(stdout=_ab_answer(choice))

    return calls, runner


def test_two_sided_control_gate_default_pass_and_no_control_flag(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    clip_a = _write_tone_wav(tmp_path / "a.wav", [(110.0, 0.2), (880.0, 0.12)])
    clip_b = _write_tone_wav(tmp_path / "b.wav", [(110.0, 0.1), (660.0, 0.08)])
    out_ok = tmp_path / "ok.json"
    ok_calls, ok_runner = _make_control_runner("calibrated")
    code = main(
        [
            Command.AB.value,
            "--generate-cli",
            CLI_BIN,
            "--model",
            TEST_MODEL,
            "--trials-per-order",
            "1",
            "--out",
            str(out_ok),
            str(clip_a),
            str(clip_b),
        ],
        runner=ok_runner,
        sleeper=lambda _: None,
    )
    assert code == ExitCode.OK
    rendered_ok = capsys.readouterr().out
    assert (ok_calls.count("neg"), ok_calls.count("pos"), ok_calls.count("ab")) == (
        2,
        2,
        2,
    )
    ok_data = json.loads(out_ok.read_text(encoding="utf-8"))
    assert ok_data["control"]["status"] == "ok"
    assert ok_data["control"]["negative_passed"] is True
    assert ok_data["control"]["positive_passed"] is True
    delta_db = ok_data["control"]["hard_clip_rms_delta_db"]
    assert abs(delta_db) <= 0.02
    assert f"rms_delta {delta_db:+.2f} dB)" in rendered_ok
    assert ok_data["control"]["diagnostics"] == []
    assert ok_data["winner"] == str(clip_a.resolve())
    assert ok_data["gain_applied_a_db"] != ok_data["gain_applied_b_db"]

    skip_calls, skip_runner = _make_control_runner("calibrated")
    skip_code = main(
        [
            Command.AB.value,
            "--generate-cli",
            CLI_BIN,
            "--model",
            TEST_MODEL,
            "--no-control",
            "--trials-per-order",
            "1",
            str(clip_a),
            str(clip_b),
        ],
        runner=skip_runner,
        sleeper=lambda _: None,
    )
    assert skip_code == ExitCode.OK and skip_calls == ["ab", "ab"]


def test_two_sided_control_gate_rejects_negative_and_positive_failures(
    tmp_path: Path,
) -> None:
    clip_a = _write_tone_wav(tmp_path / "a.wav", [(110.0, 0.2), (880.0, 0.12)])
    clip_b = _write_tone_wav(tmp_path / "b.wav", [(110.0, 0.1), (660.0, 0.08)])
    for fail_mode, exp_neg, exp_pos, snippet in (
        ("first_bias", False, True, "first-position bias"),
        ("second_bias", False, True, "second-position bias"),
        ("neg_single_hallucination", False, True, "decisive pick on 1/2"),
        ("deaf", True, False, "positive hard-clip control failed"),
        ("inverted_pos", True, False, "clean clip won 0/2"),
    ):
        work = tmp_path / f"work_{fail_mode}"
        work.mkdir()
        calls, fail_runner = _make_control_runner(fail_mode)
        backend = GenerateBackend(
            CLI_BIN, work, fail_runner, lambda _: None, TEST_MODEL
        )
        rep = ab_command(
            Session(backend, 1), clip_a, clip_b, AbOptions(trials_per_order=1)
        )
        assert rep.status is Status.UNRELIABLE, fail_mode
        assert rep.winner is None and rep.summary is None and "ab" not in calls
        assert rep.control is not None
        assert (rep.control.negative_passed, rep.control.positive_passed) == (
            exp_neg,
            exp_pos,
        )
        assert len(rep.control.diagnostics) == 1
        assert snippet in rep.control.diagnostics[0]
        rendered_fail = format_report(rep)
        assert "control diagnostic:" in rendered_fail
        assert (
            f"rms_delta {rep.control.hard_clip_rms_delta_db:+.2f} dB)" in rendered_fail
        )


def test_dsp_grounding_filters_low_end_hallucinations_but_keeps_real_issues(
    tmp_path: Path,
) -> None:
    # Strong low-end clip: 55 Hz sub + 110 Hz bass dominate, light 1 kHz + 8 kHz top.
    bass_heavy = _write_tone_wav(
        tmp_path / "bass_heavy.wav",
        [(55.0, 0.35), (110.0, 0.25), (1000.0, 0.08), (8000.0, 0.05)],
    )
    dsp_heavy = measure_dsp_grounding(read_wav_pcm(bass_heavy))
    assert dsp_heavy.strong_low_end is True
    assert dsp_heavy.low_end_energy_share >= 0.30
    assert (
        dsp_heavy.sub_63hz_rel_1khz_db is not None
        and dsp_heavy.sub_63hz_rel_1khz_db >= 2.0
    )
    assert dsp_heavy.high_8khz_rel_1khz_db is not None

    trial_issues = [
        {
            AnswerKey.TIME_S: 0.6,
            AnswerKey.ELEMENT: "sub",
            AnswerKey.PROBLEM: "Missing sub-bass weight",
        },
        {
            AnswerKey.TIME_S: 0.8,
            AnswerKey.ELEMENT: "kick",
            AnswerKey.PROBLEM: "No kick low-end thump",
        },
        {
            AnswerKey.TIME_S: 1.1,
            AnswerKey.ELEMENT: "bass",
            AnswerKey.PROBLEM: "Bass is muddy and boomy",
        },
        {
            AnswerKey.TIME_S: 1.4,
            AnswerKey.ELEMENT: "lead",
            AnswerKey.PROBLEM: "Harsh 3 kHz resonance",
        },
    ]

    def runner(_argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        return _completed(
            stdout=_envelope(_describe_payload(issues=trial_issues, rating=2))
        )

    work = tmp_path / "work_dsp"
    work.mkdir()
    backend = GenerateBackend(CLI_BIN, work, runner, lambda _: None, TEST_MODEL)
    report = describe_command(
        Session(backend, 2),
        bass_heavy,
        DescribeOptions(genre="deep house", context="club mix", trials=2),
    )
    assert report.status is Status.OK
    # Hallucinated missing sub/kick excluded from recurring; muddy bass & harsh lead preserved!
    rec_elements = [item.element for item in report.recurring_issues]
    assert rec_elements == [Element.BASS, Element.LEAD]
    assert len(report.contradicted_issues) == 4  # 2 hallucinated issues x 2 trials
    assert {c.element for c in report.contradicted_issues} == {
        Element.SUB,
        Element.KICK,
    }
    assert all("contradicted by DSP" in c.dsp_note for c in report.contradicted_issues)
    assert "punchy kick" in report.instruments_heard
    assert "informational" in report.ratings_note.lower()
    rendered = format_report(report)
    assert "dsp-contradicted issues (excluded from recurring):" in rendered
    assert "ratings (informational only, never a gate)" in rendered
    assert (
        json.loads(json.dumps(dataclasses.asdict(report), allow_nan=False))["status"]
        == "ok"
    )

    # Octave-only trigger: <150 Hz share < 0.30, yet 63 Hz octave >= +2.0 dB re 1 kHz.
    octave_only_dsp = DspGrounding(
        approx_lufs=-16.0,
        peak_dbfs=-3.0,
        low_end_energy_share=0.18,
        top_end_energy_share=0.22,
        sub_63hz_rel_1khz_db=3.5,
        bass_125hz_rel_1khz_db=1.0,
        high_8khz_rel_1khz_db=-2.0,
        strong_low_end=True,
        strong_top_end=True,
    )
    tagged = ground_issues_with_dsp(
        [Issue(1.0, Element.BASS, "lacks low-end foundation")], octave_only_dsp
    )
    assert tagged[0].dsp_contradicted is True and tagged[0].dsp_note is not None

    # Thin clip (plus DC offset): DC must NOT count as sub-bass, genuine low-end issue stays!
    thin_clip = _write_tone_wav(
        tmp_path / "thin.wav", [(2000.0, 0.2), (8000.0, 0.15)], dc_offset=0.25
    )
    dsp_thin = measure_dsp_grounding(read_wav_pcm(thin_clip))
    assert dsp_thin.strong_low_end is False
    assert dsp_thin.low_end_energy_share < 0.01
    assert dsp_thin.strong_top_end is True

    work_thin = tmp_path / "work_thin"
    work_thin.mkdir()

    def inv_runner(_argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        issue = {
            AnswerKey.TIME_S: 0.8,
            AnswerKey.ELEMENT: "bass",
            AnswerKey.PROBLEM: "No sub-bass weight",
        }
        return _completed(stdout=_envelope(_inventory_payload([issue])))

    inv_report = inventory_command(
        Session(
            GenerateBackend(CLI_BIN, work_thin, inv_runner, lambda _: None, TEST_MODEL),
            1,
        ),
        thin_clip,
        InventoryOptions(context="intro check", trials=2),
    )
    assert inv_report.status is Status.OK
    assert inv_report.contradicted_issues == ()
    assert len(inv_report.recurring_issues) == 1
    assert inv_report.recurring_issues[0].element is Element.BASS
    assert "instruments heard:" in format_report(inv_report)


def test_genre_command_returns_ok_exit_zero_regardless_of_subjective_vote(
    tmp_path: Path,
) -> None:
    clip = _write_tone_wav(
        tmp_path / "groove.wav", [(60.0, 0.35), (120.0, 0.2), (1000.0, 0.08)]
    )

    # Even with 0/3 or 1/3 subjective yes votes, genre exits 0 (Status.OK) and captures full inventory.
    votes = iter([(False, 3), (True, 7), (False, 4)])
    seen_prompts: list[str] = []

    def minority_runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        req = json.loads(
            Path(argv[argv.index("-request") + 1]).read_text(encoding="utf-8")
        )
        seen_prompts.append(req[Rest.CONTENTS][0][Rest.PARTS][1][Rest.TEXT])
        is_genre, score = next(votes)
        return _completed(
            stdout=_envelope(
                _genre_payload(
                    is_genre,
                    score,
                    breaks=(
                        "the chord stab is a buzzy saw lead",
                        "missing sub-bass weight",
                    ),
                )
            )
        )

    out_json = tmp_path / "genre.json"
    code = main(
        [
            Command.GENRE.value,
            "--generate-cli",
            CLI_BIN,
            "--model",
            TEST_MODEL,
            "--genre",
            "deep house",
            "--reference",
            "Kerri Chandler",
            "--trials",
            "3",
            "--out",
            str(out_json),
            str(clip),
        ],
        runner=minority_runner,
        sleeper=lambda _: None,
    )
    assert code == ExitCode.OK
    assert all("deep house" in p and "Kerri Chandler" in p for p in seen_prompts)
    saved = json.loads(out_json.read_text(encoding="utf-8"))
    assert saved["status"] == "ok"
    assert saved["votes_yes"] == 1
    assert saved["authenticity"] == {"median": 4.0, "low": 3, "high": 7}
    assert len(saved["contradicted_breaks"]) == 1
    assert "missing sub-bass weight" in saved["contradicted_breaks"][0]

    # 0/2 votes via programmatic API is also Status.OK; failed `--control` is Status.UNRELIABLE (exit 1).
    work = tmp_path / "work_genre"
    work.mkdir()

    def zero_runner(_argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        return _completed(stdout=_envelope(_genre_payload(False, 2)))

    rep = genre_command(
        Session(
            GenerateBackend(CLI_BIN, work, zero_runner, lambda _: None, TEST_MODEL), 1
        ),
        clip,
        GenreOptions(genre="dub techno", trials=2, control=ControlMode.OFF),
    )
    assert isinstance(rep, GenreReport)
    assert rep.status is Status.OK and rep.votes_yes == 0
    assert "informational, non-gating" in format_report(rep)

    def biased_control(_argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        return _completed(stdout=_ab_answer(Choice.CLIP_1, "bias"))

    assert (
        main(
            [
                Command.GENRE.value,
                "--generate-cli",
                CLI_BIN,
                "--model",
                TEST_MODEL,
                "--genre",
                "dub techno",
                "--control",
                str(clip),
            ],
            runner=biased_control,
            sleeper=lambda _: None,
        )
        == ExitCode.INCONCLUSIVE
    )


def test_cluster_recurring_ratings_and_ab_position_bias_math() -> None:
    assert pick_for(Order.A_FIRST, Choice.CLIP_1) is Verdict.A
    assert pick_for(Order.A_FIRST, Choice.CLIP_2) is Verdict.B
    assert pick_for(Order.B_FIRST, Choice.CLIP_1) is Verdict.B
    assert pick_for(Order.B_FIRST, Choice.CLIP_2) is Verdict.A
    assert pick_for(Order.B_FIRST, Choice.NO_DIFFERENCE) is Verdict.INCONCLUSIVE

    biased = summarize_ab(
        [
            AbTrial(Order.A_FIRST, Choice.CLIP_1, Verdict.A, "first", "bias"),
            AbTrial(Order.B_FIRST, Choice.CLIP_1, Verdict.B, "first", "bias"),
        ],
        threshold=1.0,
    )
    assert biased.verdict is Verdict.INCONCLUSIVE
    assert biased.first_position_rate == pytest.approx(1.0)
    assert (
        cluster_recurring(
            [TimedNote(0, 1.0, "a"), TimedNote(0, 1.3, "b")], Element.LEAD
        )
        == []
    )

    t1 = DescribeTrial.parse(_describe_payload(rating=6), TEST_DURATION_S)
    t2 = DescribeTrial.parse(_describe_payload(rating=8), TEST_DURATION_S)
    assert len(recurring_issues([t1, t2])) == 1
    ratings = {r.aspect: r for r in summarize_ratings([t1, t2])}
    energy = ratings[Aspect.ENERGY]
    assert (energy.median, energy.low, energy.high) == (7.0, 6, 8)
    assert parse_answer('Answer:\n```json\n{"k": 1}\n```') == {"k": 1}


def test_resolve_generate_cli_env_path_fallback_and_missing_error(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    empty_bin = tmp_path / "empty_bin"
    empty_bin.mkdir()
    monkeypatch.delenv(CRITIC_CLI_ENV, raising=False)
    monkeypatch.setenv("PATH", str(empty_bin))

    # Neither --generate-cli, $TONA_CRITIC_CLI, nor `generate` on PATH -> CriticError / exit 2.
    with pytest.raises(CriticError, match=CRITIC_CLI_ENV):
        resolve_generate_cli(None)
    clip = _write_tone_wav(tmp_path / "c.wav", [(220.0, 0.2)])
    assert main([Command.DESCRIBE.value, "--trials", "1", str(clip)]) == ExitCode.ERROR
    assert (
        main(
            [
                Command.DESCRIBE.value,
                "--generate-cli",
                str(tmp_path / "missing-cli"),
                str(clip),
            ]
        )
        == ExitCode.ERROR
    )
    with pytest.raises(CriticError):
        resolve_generate_cli("   ", require_executable=False)

    # PATH fallback discovers executable `DEFAULT_CLI_NAME`.
    path_bin = tmp_path / "path_bin"
    path_bin.mkdir()
    path_cli = path_bin / DEFAULT_CLI_NAME
    path_cli.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    path_cli.chmod(0o755)
    monkeypatch.setenv("PATH", str(path_bin))
    assert resolve_generate_cli(None) == str(path_cli)

    # $TONA_CRITIC_CLI overrides PATH, and fails loudly if set to a non-executable path.
    env_cli = tmp_path / "custom-critic-cli"
    env_cli.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    env_cli.chmod(0o755)
    monkeypatch.setenv(CRITIC_CLI_ENV, str(env_cli))
    assert resolve_generate_cli(None) == str(env_cli)

    seen_cli: list[str] = []

    def env_runner(argv: Sequence[str]) -> subprocess.CompletedProcess[str]:
        seen_cli.append(argv[0])
        return _completed(stdout=_envelope(_describe_payload()))

    code = main(
        [Command.DESCRIBE.value, "--model", TEST_MODEL, "--trials", "1", str(clip)],
        runner=env_runner,
        sleeper=lambda _: None,
    )
    assert code == ExitCode.OK and seen_cli == [str(env_cli)]

    # Explicit --generate-cli takes precedence over $TONA_CRITIC_CLI.
    assert resolve_generate_cli(str(path_cli)) == str(path_cli)

    # Misconfigured $TONA_CRITIC_CLI fails loudly even when PATH has `generate`.
    monkeypatch.setenv(CRITIC_CLI_ENV, str(tmp_path / "bogus-cli"))
    with pytest.raises(CriticError, match=CRITIC_CLI_ENV):
        resolve_generate_cli(None)
    assert (
        main(
            [Command.DESCRIBE.value, "--model", TEST_MODEL, str(clip)],
            runner=env_runner,
            sleeper=lambda _: None,
        )
        == ExitCode.ERROR
    )
