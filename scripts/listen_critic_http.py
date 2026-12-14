"""Zero-dependency HTTPS Gemini & OpenAI multimodal audio backends for `listen_critic.py`."""

from __future__ import annotations

import base64
import dataclasses
import enum
import json
import os
import time
import urllib.error
import urllib.request
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Final, Protocol

import listen_critic_schema as sc
from listen_critic_dsp import has_hidden_path_segment, validate_staged_media_path
from listen_critic_schema import (
    AudioFormat,
    CriticError,
    JsonObject,
    MalformedOutputError,
    Rest,
    Schema,
    SchemaMode,
    TransientError,
    expect,
)

CRITIC_MODEL_ENV: Final = "TONA_CRITIC_MODEL"
GEMINI_API_KEY_ENV: Final = "GEMINI_API_KEY"
GOOGLE_API_KEY_ENV: Final = "GOOGLE_API_KEY"
GEMINI_BASE_URL_ENV: Final = "GEMINI_API_BASE_URL"
OPENAI_API_KEY_ENV: Final = "OPENAI_API_KEY"
OPENAI_BASE_URL_ENV: Final = "OPENAI_BASE_URL"

DEFAULT_GEMINI_BASE_URL: Final = "https://generativelanguage.googleapis.com"
DEFAULT_OPENAI_BASE_URL: Final = "https://api.openai.com/v1"
HTTP_URL_SCHEMES: Final[tuple[str, str]] = ("https://", "http://")
GEMINI_V1BETA_PREFIX: Final = "/v1beta"
GENERATE_CONTENT_METHOD: Final = "generateContent"

HTTP_TIMEOUT_S: Final = float(sc.CLI_TIMEOUT_S)
RETRYABLE_HTTP_STATUSES: Final[frozenset[int]] = frozenset(
    {408, 429, 500, 502, 503, 504}
)
HTTP_OK_MIN: Final = 200
HTTP_OK_MAX: Final = 299
MAX_ERR_BODY_PREVIEW_CHARS: Final = 200

HEADER_CONTENT_TYPE: Final = "Content-Type"
HEADER_ACCEPT: Final = "Accept"
HEADER_AUTHORIZATION: Final = "Authorization"
HEADER_GOOG_API_KEY: Final = "x-goog-api-key"
BEARER_PREFIX: Final = "Bearer "

OPENAI_CHAT_COMPLETIONS_PATH: Final = "/chat/completions"
OPENAI_MODELS_PATH: Final = "/models"
OPENAI_SCHEMA_NAME: Final = "listen_critic_response"
OPENAI_ROLE_USER: Final = "user"
OPENAI_FINISH_STOP: Final = "stop"
AUDIO_FORMAT_WAV_SHORT: Final = "wav"
AUDIO_FORMAT_MP3_SHORT: Final = "mp3"


class BackendKind(enum.StrEnum):
    AUTO = "auto"
    CLI = "cli"
    GEMINI = "gemini"
    OPENAI = "openai"


class OpenAiKey(enum.StrEnum):
    MODEL = "model"
    MESSAGES = "messages"
    ROLE = "role"
    CONTENT = "content"
    TYPE = "type"
    TEXT = "text"
    INPUT_AUDIO = "input_audio"
    DATA = "data"
    FORMAT = "format"
    MAX_COMPLETION_TOKENS = "max_completion_tokens"
    RESPONSE_FORMAT = "response_format"
    JSON_SCHEMA = "json_schema"
    NAME = "name"
    STRICT = "strict"
    SCHEMA = "schema"
    ADDITIONAL_PROPERTIES = "additionalProperties"
    CHOICES = "choices"
    MESSAGE = "message"
    FINISH_REASON = "finish_reason"
    ID = "id"


class GeminiModelKey(enum.StrEnum):
    MODELS = "models"
    NAME = "name"
    SUPPORTED_METHODS = "supportedGenerationMethods"


@dataclasses.dataclass(frozen=True, slots=True)
class HttpResponse:
    status: int
    body: str


HttpTransport = Callable[
    [str, str, bytes | None, Mapping[str, str], float], HttpResponse
]


class CriticBackend(Protocol):
    workdir: Path

    def resolve_model(self) -> str:
        ...

    def ask(
        self, parts: Sequence[sc.Part], schema: JsonObject, label: str
    ) -> JsonObject:
        ...


def urllib_transport(
    method: str,
    url: str,
    body: bytes | None,
    headers: Mapping[str, str],
    timeout_s: float,
) -> HttpResponse:
    req = urllib.request.Request(url, data=body, headers=dict(headers), method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout_s) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return HttpResponse(status=int(resp.status), body=raw)
    except urllib.error.HTTPError as err:
        err_body = err.read().decode("utf-8", errors="replace") if err.fp else str(err)
        return HttpResponse(status=int(err.code), body=err_body)
    except (urllib.error.URLError, TimeoutError, OSError) as err:
        raise TransientError(f"HTTP {method} {url} failed: {err}") from err


def _validate_http_url(raw_url: str, label: str) -> str:
    clean = raw_url.strip().rstrip("/")
    if not clean.startswith(HTTP_URL_SCHEMES):
        raise CriticError(
            f"{label} must start with http:// or https://, got {raw_url!r}"
        )
    return clean


def _parse_http_json(resp: HttpResponse, context: str) -> JsonObject:
    if resp.status in RETRYABLE_HTTP_STATUSES:
        raise TransientError(f"{context} HTTP {resp.status}: {resp.body.strip()}")
    if not HTTP_OK_MIN <= resp.status <= HTTP_OK_MAX:
        raise CriticError(f"{context} HTTP {resp.status}: {resp.body.strip()}")
    try:
        parsed = json.loads(resp.body)
    except json.JSONDecodeError as err:
        preview = resp.body[:MAX_ERR_BODY_PREVIEW_CHARS]
        raise MalformedOutputError(
            f"{context} returned non-JSON body: {preview!r}"
        ) from err
    return expect(parsed, dict, context)


def _with_http_retries(
    action: Callable[[], sc.T], label: str, sleeper: sc.Sleeper
) -> sc.T:
    for attempt in range(1, sc.MAX_ATTEMPTS):
        try:
            return action()
        except TransientError as err:
            delay_s = sc.BACKOFF_BASE_S * sc.BACKOFF_FACTOR ** (attempt - 1)
            sc.LOG.warning(
                "%s: attempt %d/%d failed, retrying in %.0fs: %s",
                label,
                attempt,
                sc.MAX_ATTEMPTS,
                delay_s,
                err,
            )
            sleeper(delay_s)
    return action()


def lower_openai_json_schema(node: JsonObject) -> JsonObject:
    """Convert uppercase Gemini-style schema types into strict OpenAI JSON Schema."""
    out: JsonObject = {}
    for key, val in node.items():
        if key == Schema.ORDERING:
            continue
        if key == Schema.TYPE and isinstance(val, str):
            out[key] = val.lower()
        elif key == Schema.PROPERTIES and isinstance(val, dict):
            out[key] = {
                str(pk): lower_openai_json_schema(expect(pv, dict, str(pk)))
                for pk, pv in val.items()
            }
        elif key == Schema.ITEMS and isinstance(val, dict):
            out[key] = lower_openai_json_schema(val)
        else:
            out[key] = val
    if out.get(Schema.TYPE) == Schema.OBJECT.lower():
        out[OpenAiKey.ADDITIONAL_PROPERTIES] = False
    return out


def _validate_common_backend_fields(workdir: Path, max_output_tokens: int) -> None:
    if has_hidden_path_segment(workdir.resolve()):
        raise CriticError(f"workdir must not use a hidden dir: {workdir}")
    lo, hi = sc.MIN_MAX_OUTPUT_TOKENS, sc.MAX_OUTPUT_TOKENS_LIMIT
    if not lo <= max_output_tokens <= hi:
        raise CriticError(f"max_output_tokens out of range: {max_output_tokens}")


def _encode_audio_base64(path: Path) -> tuple[AudioFormat, str]:
    fmt = AudioFormat.from_path(path)
    encoded = base64.b64encode(path.read_bytes()).decode("ascii")
    return fmt, encoded


def _normalize_gemini_model_id(name: str) -> str:
    clean = name.strip()
    if not clean:
        raise CriticError("Gemini model identifier must not be empty")
    return clean if clean.startswith(sc.MODEL_PREFIX) else f"{sc.MODEL_PREFIX}{clean}"


@dataclasses.dataclass(slots=True)
class HttpGeminiBackend:
    workdir: Path
    api_key: str
    base_url: str = DEFAULT_GEMINI_BASE_URL
    transport: HttpTransport = urllib_transport
    sleeper: sc.Sleeper = time.sleep
    model: str | None = None
    max_output_tokens: int = sc.DEFAULT_MAX_OUTPUT_TOKENS
    schema_mode: SchemaMode = sc.DEFAULT_SCHEMA_MODE
    answer_parser: Callable[[JsonObject], JsonObject] | None = None

    def __post_init__(self) -> None:
        _validate_common_backend_fields(self.workdir, self.max_output_tokens)
        self.base_url = _validate_http_url(self.base_url, "Gemini base_url")
        if not self.api_key.strip() and self.base_url == DEFAULT_GEMINI_BASE_URL:
            raise CriticError(
                f"Gemini HTTP backend requires ${GEMINI_API_KEY_ENV} or ${GOOGLE_API_KEY_ENV}"
            )

    def _headers(self) -> dict[str, str]:
        headers = {
            HEADER_CONTENT_TYPE: sc.JSON_MIME,
            HEADER_ACCEPT: sc.JSON_MIME,
        }
        if self.api_key.strip():
            headers[HEADER_GOOG_API_KEY] = self.api_key.strip()
        return headers

    def _api_root(self) -> str:
        if self.base_url.endswith(GEMINI_V1BETA_PREFIX):
            return self.base_url
        return f"{self.base_url}{GEMINI_V1BETA_PREFIX}"

    def resolve_model(self) -> str:
        if self.model is not None:
            self.model = _normalize_gemini_model_id(self.model)
            return self.model
        env_model = os.environ.get(CRITIC_MODEL_ENV, "").strip()
        if env_model:
            self.model = _normalize_gemini_model_id(env_model)
            return self.model
        url = f"{self._api_root()}/{GeminiModelKey.MODELS}"
        body = _with_http_retries(
            lambda: _parse_http_json(
                self.transport("GET", url, None, self._headers(), HTTP_TIMEOUT_S),
                "Gemini list models",
            ),
            "gemini_models",
            self.sleeper,
        )
        entries = expect(body.get(GeminiModelKey.MODELS), list, GeminiModelKey.MODELS)
        for raw_entry in entries:
            entry = expect(raw_entry, dict, GeminiModelKey.MODELS)
            methods = entry.get(GeminiModelKey.SUPPORTED_METHODS)
            if isinstance(methods, list) and GENERATE_CONTENT_METHOD not in methods:
                continue
            name = entry.get(GeminiModelKey.NAME)
            if isinstance(name, str) and name.strip():
                self.model = _normalize_gemini_model_id(name)
                return self.model
        raise CriticError(f"no {GENERATE_CONTENT_METHOD} model discovered at {url}")

    def build_payload(self, parts: Sequence[sc.Part], schema: JsonObject) -> JsonObject:
        wire_parts: list[JsonObject] = []
        for part in parts:
            if isinstance(part, Path):
                staged = validate_staged_media_path(part, self.workdir)
                fmt, b64 = _encode_audio_base64(staged)
                wire_parts.append(
                    {Rest.INLINE_DATA: {Rest.MIME_TYPE: fmt.value, Rest.DATA: b64}}
                )
            else:
                wire_parts.append({Rest.TEXT: part})
        cfg: JsonObject = {Rest.MAX_OUTPUT_TOKENS: self.max_output_tokens}
        if self.schema_mode is SchemaMode.STRICT:
            cfg[Rest.RESPONSE_MIME_TYPE] = sc.JSON_MIME
            cfg[Rest.RESPONSE_SCHEMA] = schema
        else:
            wire_parts.append({Rest.TEXT: sc.format_prompt_schema(schema)})
        return {
            Rest.CONTENTS: [{Rest.PARTS: wire_parts}],
            Rest.GENERATION_CONFIG: cfg,
        }

    def ask(
        self, parts: Sequence[sc.Part], schema: JsonObject, label: str
    ) -> JsonObject:
        if self.answer_parser is None:
            raise CriticError("HttpGeminiBackend requires answer_parser")
        parser = self.answer_parser
        model_id = self.resolve_model()
        payload = json.dumps(self.build_payload(parts, schema)).encode("utf-8")
        url = f"{self._api_root()}/{model_id}:{GENERATE_CONTENT_METHOD}"
        headers = self._headers()

        def call() -> JsonObject:
            resp = self.transport("POST", url, payload, headers, HTTP_TIMEOUT_S)
            return parser(_parse_http_json(resp, "Gemini generateContent"))

        return _with_http_retries(call, label, self.sleeper)


def _extract_openai_answer_text(response: JsonObject) -> str:
    choices = expect(response.get(OpenAiKey.CHOICES), list, OpenAiKey.CHOICES)
    if not choices:
        raise MalformedOutputError(f"OpenAI response has no choices: {response!r}")
    first = expect(choices[0], dict, OpenAiKey.CHOICES)
    finish = first.get(OpenAiKey.FINISH_REASON)
    if finish is not None and str(finish).lower() != OPENAI_FINISH_STOP:
        raise MalformedOutputError(f"OpenAI stopped with finish_reason={finish!r}")
    msg = expect(first.get(OpenAiKey.MESSAGE), dict, OpenAiKey.MESSAGE)
    content = msg.get(OpenAiKey.CONTENT)
    if isinstance(content, str) and content.strip():
        return content
    if isinstance(content, list):
        chunks = [
            str(item.get(OpenAiKey.TEXT))
            for item in content
            if isinstance(item, dict) and isinstance(item.get(OpenAiKey.TEXT), str)
        ]
        joined = "".join(chunks).strip()
        if joined:
            return joined
    raise MalformedOutputError("OpenAI response message has no text content")


@dataclasses.dataclass(slots=True)
class HttpOpenAiBackend:
    workdir: Path
    api_key: str = ""
    base_url: str = DEFAULT_OPENAI_BASE_URL
    transport: HttpTransport = urllib_transport
    sleeper: sc.Sleeper = time.sleep
    model: str | None = None
    max_output_tokens: int = sc.DEFAULT_MAX_OUTPUT_TOKENS
    schema_mode: SchemaMode = sc.DEFAULT_SCHEMA_MODE
    text_parser: Callable[[str], JsonObject] | None = None

    def __post_init__(self) -> None:
        _validate_common_backend_fields(self.workdir, self.max_output_tokens)
        self.base_url = _validate_http_url(self.base_url, "OpenAI base_url")
        if not self.api_key.strip() and self.base_url == DEFAULT_OPENAI_BASE_URL:
            raise CriticError(
                f"OpenAI HTTP backend requires ${OPENAI_API_KEY_ENV} (or a custom --api-base-url)"
            )

    def _headers(self) -> dict[str, str]:
        headers = {
            HEADER_CONTENT_TYPE: sc.JSON_MIME,
            HEADER_ACCEPT: sc.JSON_MIME,
        }
        if self.api_key.strip():
            headers[HEADER_AUTHORIZATION] = f"{BEARER_PREFIX}{self.api_key.strip()}"
        return headers

    def _v1_root(self) -> str:
        if self.base_url.endswith("/v1") or self.base_url.endswith("/openai"):
            return self.base_url
        return f"{self.base_url}/v1"

    def resolve_model(self) -> str:
        if self.model is not None:
            clean = self.model.removeprefix(sc.MODEL_PREFIX).strip()
            if not clean:
                raise CriticError("OpenAI model identifier must not be empty")
            self.model = clean
            return self.model
        env_model = os.environ.get(CRITIC_MODEL_ENV, "").strip()
        if env_model:
            self.model = env_model.removeprefix(sc.MODEL_PREFIX)
            return self.model
        url = f"{self._v1_root()}{OPENAI_MODELS_PATH}"
        body = _with_http_retries(
            lambda: _parse_http_json(
                self.transport("GET", url, None, self._headers(), HTTP_TIMEOUT_S),
                "OpenAI list models",
            ),
            "openai_models",
            self.sleeper,
        )
        entries = expect(body.get(OpenAiKey.DATA), list, OpenAiKey.DATA)
        for raw_entry in entries:
            entry = expect(raw_entry, dict, OpenAiKey.DATA)
            model_id = entry.get(OpenAiKey.ID)
            if isinstance(model_id, str) and model_id.strip():
                self.model = model_id.strip()
                return self.model
        raise CriticError(f"no models discovered at {url}")

    def build_payload(self, parts: Sequence[sc.Part], schema: JsonObject) -> JsonObject:
        content: list[JsonObject] = []
        for part in parts:
            if isinstance(part, Path):
                staged = validate_staged_media_path(part, self.workdir)
                fmt, b64 = _encode_audio_base64(staged)
                short_fmt = (
                    AUDIO_FORMAT_WAV_SHORT
                    if fmt is AudioFormat.WAV
                    else AUDIO_FORMAT_MP3_SHORT
                )
                content.append(
                    {
                        OpenAiKey.TYPE: OpenAiKey.INPUT_AUDIO,
                        OpenAiKey.INPUT_AUDIO: {
                            OpenAiKey.DATA: b64,
                            OpenAiKey.FORMAT: short_fmt,
                        },
                    }
                )
            else:
                content.append({OpenAiKey.TYPE: OpenAiKey.TEXT, OpenAiKey.TEXT: part})
        if self.schema_mode is SchemaMode.PROMPT:
            content.append(
                {
                    OpenAiKey.TYPE: OpenAiKey.TEXT,
                    OpenAiKey.TEXT: sc.format_prompt_schema(schema),
                }
            )
        payload: JsonObject = {
            OpenAiKey.MODEL: self.resolve_model(),
            OpenAiKey.MESSAGES: [
                {OpenAiKey.ROLE: OPENAI_ROLE_USER, OpenAiKey.CONTENT: content}
            ],
            OpenAiKey.MAX_COMPLETION_TOKENS: self.max_output_tokens,
        }
        if self.schema_mode is SchemaMode.STRICT:
            payload[OpenAiKey.RESPONSE_FORMAT] = {
                OpenAiKey.TYPE: OpenAiKey.JSON_SCHEMA,
                OpenAiKey.JSON_SCHEMA: {
                    OpenAiKey.NAME: OPENAI_SCHEMA_NAME,
                    OpenAiKey.STRICT: True,
                    OpenAiKey.SCHEMA: lower_openai_json_schema(schema),
                },
            }
        return payload

    def ask(
        self, parts: Sequence[sc.Part], schema: JsonObject, label: str
    ) -> JsonObject:
        if self.text_parser is None:
            raise CriticError("HttpOpenAiBackend requires text_parser")
        parser = self.text_parser
        payload = json.dumps(self.build_payload(parts, schema)).encode("utf-8")
        url = f"{self._v1_root()}{OPENAI_CHAT_COMPLETIONS_PATH}"
        headers = self._headers()

        def call() -> JsonObject:
            resp = self.transport("POST", url, payload, headers, HTTP_TIMEOUT_S)
            raw_json = _parse_http_json(resp, "OpenAI chat.completions")
            return parser(_extract_openai_answer_text(raw_json))

        return _with_http_retries(call, label, self.sleeper)


def select_auto_backend_kind(
    explicit_cli: str | None,
    explicit_api_base_url: str | None,
    *,
    has_custom_runner: bool,
) -> BackendKind:
    """Resolve `BackendKind.AUTO` deterministically from CLI flags and environment."""
    if has_custom_runner or explicit_cli is not None:
        return BackendKind.CLI
    if os.environ.get(sc.CRITIC_CLI_ENV, "").strip():
        return BackendKind.CLI
    gemini_key = (
        os.environ.get(GEMINI_API_KEY_ENV, "").strip()
        or os.environ.get(GOOGLE_API_KEY_ENV, "").strip()
    )
    if gemini_key:
        return BackendKind.GEMINI
    openai_configured = any(
        os.environ.get(env_key, "").strip()
        for env_key in (OPENAI_API_KEY_ENV, OPENAI_BASE_URL_ENV)
    )
    if openai_configured or explicit_api_base_url is not None:
        return BackendKind.OPENAI
    raise CriticError(
        "no audio critic backend configured: set GEMINI_API_KEY (or GOOGLE_API_KEY), "
        "set OPENAI_API_KEY / OPENAI_BASE_URL (or pass --api-base-url), "
        f"or pass --cli / set ${sc.CRITIC_CLI_ENV}"
    )
