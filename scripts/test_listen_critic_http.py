"""Behavioral unit tests for `listen_critic_http.py` and `--backend {gemini,openai}` CLI wiring."""

from __future__ import annotations

import base64
import json
import math
import struct
import wave
from collections.abc import Mapping
from pathlib import Path
from typing import Final

import pytest
from listen_critic import answer_text, main, parse_answer
from listen_critic_http import (
    CRITIC_MODEL_ENV,
    GEMINI_API_KEY_ENV,
    GEMINI_BASE_URL_ENV,
    OPENAI_API_KEY_ENV,
    OPENAI_BASE_URL_ENV,
    BackendKind,
    HttpGeminiBackend,
    HttpOpenAiBackend,
    HttpResponse,
    lower_openai_json_schema,
    select_auto_backend_kind,
)
from listen_critic_schema import (
    CRITIC_CLI_ENV,
    AnswerKey,
    Aspect,
    Command,
    CriticError,
    Element,
    ExitCode,
    MalformedOutputError,
    Rest,
    Schema,
    SchemaMode,
    describe_schema,
)

SAMPLE_RATE_HZ: Final = 44100
CLIP_DURATION_S: Final = 1.5
SYNTHETIC_MODEL_A: Final = "synthetic-audio-alpha"
SYNTHETIC_MODEL_B: Final = "models/synthetic-audio-beta"
TEST_GEMINI_KEY: Final = "test-gem-token-placeholder"
TEST_OPENAI_KEY: Final = "test-oai-token-placeholder"


def _write_test_wav(path: Path, freq_hz: float = 220.0, amp: float = 0.25) -> Path:
    n_frames = int(SAMPLE_RATE_HZ * CLIP_DURATION_S)
    pcm = bytearray()
    for idx in range(n_frames):
        sample = int(
            amp * 32767.0 * math.sin(2.0 * math.pi * freq_hz * idx / SAMPLE_RATE_HZ)
        )
        pcm.extend(struct.pack("<h", sample))
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(SAMPLE_RATE_HZ)
        wf.writeframes(bytes(pcm))
    return path


def _describe_answer() -> dict[str, object]:
    return {
        AnswerKey.INSTRUMENTS: ["warm analog bass", "crisp snare"],
        AnswerKey.ISSUES: [
            {
                AnswerKey.TIME_S: 0.5,
                AnswerKey.ELEMENT: Element.LEAD.value,
                AnswerKey.PROBLEM: "slightly bright attack",
            }
        ],
        AnswerKey.BORING: [],
        AnswerKey.STRONGEST: Element.BASS.value,
        AnswerKey.WEAKEST: Element.LEAD.value,
        AnswerKey.RATINGS: {a.value: 8 for a in Aspect},
        AnswerKey.SUMMARY: "Balanced groove with clean low end.",
    }


def _gemini_envelope(payload: Mapping[str, object]) -> str:
    return json.dumps(
        {
            Rest.CANDIDATES: [
                {
                    Rest.FINISH_REASON_CAMEL: "STOP",
                    Rest.CONTENT: {Rest.PARTS: [{Rest.TEXT: json.dumps(payload)}]},
                }
            ]
        }
    )


def _openai_envelope(payload: Mapping[str, object], *, finish: str = "stop") -> str:
    return json.dumps(
        {
            "choices": [
                {
                    "finish_reason": finish,
                    "message": {"role": "assistant", "content": json.dumps(payload)},
                }
            ]
        }
    )


def test_lower_openai_json_schema_converts_types_and_seals_objects() -> None:
    raw = describe_schema()
    lowered = lower_openai_json_schema(raw)
    assert lowered[Schema.TYPE] == "object"
    assert lowered["additionalProperties"] is False
    assert Schema.ORDERING not in lowered
    props = lowered[Schema.PROPERTIES]
    assert isinstance(props, dict)
    ratings = props[AnswerKey.RATINGS]
    assert isinstance(ratings, dict)
    assert ratings[Schema.TYPE] == "object"
    assert ratings["additionalProperties"] is False
    issues = props[AnswerKey.ISSUES]
    assert isinstance(issues, dict)
    items = issues[Schema.ITEMS]
    assert isinstance(items, dict)
    assert items[Schema.TYPE] == "object"
    assert items["additionalProperties"] is False


def test_select_auto_backend_kind_precedence(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    empty_bin = tmp_path / "empty_bin"
    empty_bin.mkdir()
    monkeypatch.setenv("PATH", str(empty_bin))
    for var in (
        CRITIC_CLI_ENV,
        GEMINI_API_KEY_ENV,
        OPENAI_API_KEY_ENV,
        OPENAI_BASE_URL_ENV,
    ):
        monkeypatch.delenv(var, raising=False)

    assert (
        select_auto_backend_kind(None, None, has_custom_runner=True) is BackendKind.CLI
    )
    assert (
        select_auto_backend_kind("/bin/sh", None, has_custom_runner=False)
        is BackendKind.CLI
    )
    assert (
        select_auto_backend_kind(None, None, has_custom_runner=False) is BackendKind.CLI
    )

    monkeypatch.setenv(OPENAI_API_KEY_ENV, TEST_OPENAI_KEY)
    assert (
        select_auto_backend_kind(None, None, has_custom_runner=False)
        is BackendKind.OPENAI
    )

    monkeypatch.setenv(GEMINI_API_KEY_ENV, TEST_GEMINI_KEY)
    assert (
        select_auto_backend_kind(None, None, has_custom_runner=False)
        is BackendKind.GEMINI
    )

    monkeypatch.setenv(CRITIC_CLI_ENV, "/custom/cli")
    assert (
        select_auto_backend_kind(None, None, has_custom_runner=False) is BackendKind.CLI
    )


def test_http_gemini_backend_discovers_model_inlines_base64_and_retries_429(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv(CRITIC_MODEL_ENV, raising=False)
    workdir = tmp_path / "work_gem"
    workdir.mkdir()
    clip = _write_test_wav(workdir / "staged_clip.wav")
    expected_b64 = base64.b64encode(clip.read_bytes()).decode("ascii")

    calls: list[tuple[str, str, Mapping[str, str], bytes | None]] = []
    post_attempts = 0

    def transport(
        method: str,
        url: str,
        body: bytes | None,
        headers: Mapping[str, str],
        timeout_s: float,
    ) -> HttpResponse:
        nonlocal post_attempts
        assert timeout_s > 0
        calls.append((method, url, dict(headers), body))
        if method == "GET":
            return HttpResponse(
                200,
                json.dumps(
                    {
                        "models": [
                            {
                                "name": "models/embed-only",
                                "supportedGenerationMethods": ["embedContent"],
                            },
                            {
                                "name": SYNTHETIC_MODEL_B,
                                "supportedGenerationMethods": ["generateContent"],
                            },
                        ]
                    }
                ),
            )
        post_attempts += 1
        if post_attempts == 1:
            return HttpResponse(429, '{"error": "rate limit"}')
        return HttpResponse(200, _gemini_envelope(_describe_answer()))

    sleeps: list[float] = []
    backend = HttpGeminiBackend(
        workdir=workdir,
        api_key=TEST_GEMINI_KEY,
        base_url="https://gemini-gateway.example.test",
        transport=transport,
        sleeper=sleeps.append,
        answer_parser=lambda raw: parse_answer(answer_text(raw)),
    )
    ans = backend.ask(["Listen:", clip], describe_schema(), "desc_1")
    assert ans[AnswerKey.STRONGEST] == Element.BASS.value
    assert post_attempts == 2 and len(sleeps) == 1
    assert calls[0][0] == "GET" and calls[0][1].endswith("/v1beta/models")
    assert calls[1][1].endswith(f"/v1beta/{SYNTHETIC_MODEL_B}:generateContent")
    assert calls[1][2]["x-goog-api-key"] == TEST_GEMINI_KEY
    sent = json.loads((calls[1][3] or b"{}").decode("utf-8"))
    parts = sent["contents"][0]["parts"]
    assert parts[1]["inline_data"] == {"mime_type": "audio/wav", "data": expected_b64}
    assert sent["generationConfig"]["responseMimeType"] == "application/json"


def test_http_openai_backend_discovers_model_and_runs_end_to_end_cli(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    empty_bin = tmp_path / "empty_bin"
    empty_bin.mkdir()
    monkeypatch.delenv(CRITIC_CLI_ENV, raising=False)
    monkeypatch.delenv(GEMINI_API_KEY_ENV, raising=False)
    monkeypatch.delenv(CRITIC_MODEL_ENV, raising=False)
    monkeypatch.setenv(OPENAI_API_KEY_ENV, TEST_OPENAI_KEY)
    monkeypatch.setenv(OPENAI_BASE_URL_ENV, "https://openai-gateway.example.test/v1")

    clip = _write_test_wav(tmp_path / "input.wav", freq_hz=65.0, amp=0.35)
    seen_urls: list[str] = []
    seen_bodies: list[dict[str, object]] = []

    def transport(
        method: str,
        url: str,
        body: bytes | None,
        headers: Mapping[str, str],
        _timeout_s: float,
    ) -> HttpResponse:
        seen_urls.append(f"{method} {url}")
        assert headers.get("Authorization") == f"Bearer {TEST_OPENAI_KEY}"
        if method == "GET":
            return HttpResponse(200, json.dumps({"data": [{"id": SYNTHETIC_MODEL_A}]}))
        assert body is not None
        seen_bodies.append(json.loads(body.decode("utf-8")))
        return HttpResponse(200, _openai_envelope(_describe_answer()))

    out_json = tmp_path / "report.json"
    rc = main(
        [
            Command.DESCRIBE.value,
            "--backend",
            "openai",
            "--trials",
            "2",
            "--out",
            str(out_json),
            str(clip),
        ],
        sleeper=lambda _: None,
        http_transport=transport,
    )
    assert rc == ExitCode.OK
    assert seen_urls[0] == "GET https://openai-gateway.example.test/v1/models"
    assert all(
        u == "POST https://openai-gateway.example.test/v1/chat/completions"
        for u in seen_urls[1:]
    )
    first_req = seen_bodies[0]
    assert first_req["model"] == SYNTHETIC_MODEL_A
    resp_fmt = first_req.get("response_format")
    assert isinstance(resp_fmt, dict) and resp_fmt.get("type") == "json_schema"
    saved = json.loads(out_json.read_text(encoding="utf-8"))
    assert saved["model"] == SYNTHETIC_MODEL_A
    assert saved["status"] == "ok"


def test_http_backends_reject_missing_keys_bad_urls_and_non_stop_finishes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    workdir = tmp_path / "work_err"
    workdir.mkdir()
    clip = _write_test_wav(workdir / "staged_err.wav")
    monkeypatch.delenv(GEMINI_API_KEY_ENV, raising=False)
    monkeypatch.delenv(GEMINI_BASE_URL_ENV, raising=False)

    with pytest.raises(CriticError, match=GEMINI_API_KEY_ENV):
        HttpGeminiBackend(workdir=workdir, api_key="")
    with pytest.raises(CriticError, match=OPENAI_API_KEY_ENV):
        HttpOpenAiBackend(workdir=workdir, api_key="")
    with pytest.raises(CriticError, match="http:// or https://"):
        HttpOpenAiBackend(workdir=workdir, api_key="k", base_url="ftp://bad.example")

    def bad_finish_transport(
        _method: str,
        _url: str,
        _body: bytes | None,
        _headers: Mapping[str, str],
        _timeout_s: float,
    ) -> HttpResponse:
        return HttpResponse(200, _openai_envelope(_describe_answer(), finish="length"))

    oai = HttpOpenAiBackend(
        workdir=workdir,
        api_key="local-key",
        base_url="http://127.0.0.1:11434/v1",
        transport=bad_finish_transport,
        sleeper=lambda _: None,
        model=SYNTHETIC_MODEL_A,
        schema_mode=SchemaMode.PROMPT,
        text_parser=parse_answer,
    )
    with pytest.raises(MalformedOutputError, match="finish_reason"):
        oai.ask(["Prompt:", clip], describe_schema(), "err_trial")
