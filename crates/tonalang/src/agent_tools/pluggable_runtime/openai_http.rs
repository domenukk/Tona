//! Strongly-typed pure-Rust `OpenAI` / `ferrisLM` (`flm serve`) `/v1/chat/completions` multi-turn
//! tool-calling [`CoProducerChatClient`](crate::agent_bootstrap::CoProducerChatClient).

use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpStream, ToSocketAddrs as _},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use llm_tool::ToolDefinition;
use serde::{Deserialize, Serialize};

use crate::{
    agent_bootstrap::{
        CoProducerChatClient, CoProducerModelTurn, CoProducerTurnRequest,
        DEFAULT_LIVE_STREAM_TIMEOUT_SECS,
    },
    server_hardening::is_forbidden_client_ssrf_ip,
};

const HTTP_HEADER_DELIMITER: &str = "\r\n\r\n";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(DEFAULT_LIVE_STREAM_TIMEOUT_SECS);
const DEFAULT_HTTP_PORT: u16 = 80;
const MAX_HTTP_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const ROLE_SYSTEM: &str = "system";
const ROLE_USER: &str = "user";
const ROLE_ASSISTANT: &str = "assistant";
const ROLE_TOOL: &str = "tool";
const TOOL_TYPE_FUNCTION: &str = "function";
const ENV_API_KEYS: &[&str] = &["FLM_API_KEY", "TONA_LLM_API_KEY", "OPENAI_API_KEY"];
const MODEL_PROBE_CONNECT_TIMEOUT: Duration = Duration::from_millis(120);
const MODEL_PROBE_READ_TIMEOUT: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LlmModelEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LlmModelsResponse {
    #[serde(default)]
    data: Vec<LlmModelEntry>,
    #[serde(default)]
    models: Vec<LlmModelEntry>,
}

fn resolve_probe_socket_addr(host_with_port: &str) -> Result<SocketAddr, String> {
    match host_with_port.parse::<SocketAddr>() {
        Ok(addr) => Ok(addr),
        Err(parse_err) => {
            tracing::trace!(
                host_with_port,
                error = %parse_err,
                "Falling back to DNS socket resolution for /v1/models probe"
            );
            let host_only = host_with_port
                .rsplit_once(':')
                .map_or(host_with_port, |(h, _)| h);
            let port = match host_with_port.rsplit_once(':') {
                Some((_, p)) => match p.parse::<u16>() {
                    Ok(parsed_port) => parsed_port,
                    Err(port_err) => {
                        tracing::debug!(port = p, error = %port_err, "Invalid port in probe host; using default");
                        DEFAULT_HTTP_PORT
                    }
                },
                None => DEFAULT_HTTP_PORT,
            };
            resolve_safe_socket_addr(host_only, port)
        }
    }
}

pub fn probe_llm_models_over_tcp(host_port: &str, discovered: &mut Vec<String>) {
    let host_with_port = if host_port.starts_with('[') {
        if host_port.contains("]:") {
            host_port.to_string()
        } else {
            format!("{host_port}:{DEFAULT_HTTP_PORT}")
        }
    } else if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:{DEFAULT_HTTP_PORT}")
    };
    let addr = match resolve_probe_socket_addr(&host_with_port) {
        Ok(resolved) => resolved,
        Err(err) => {
            tracing::debug!(host_port, error = %err, "LLM /v1/models host did not resolve");
            return;
        }
    };
    let mut stream = match TcpStream::connect_timeout(&addr, MODEL_PROBE_CONNECT_TIMEOUT) {
        Ok(s) => s,
        Err(err) => {
            tracing::debug!(%addr, error = %err, "Timed out connecting to LLM endpoint /v1/models");
            return;
        }
    };
    if let Err(err) = stream.set_read_timeout(Some(MODEL_PROBE_READ_TIMEOUT)) {
        tracing::debug!(%addr, error = %err, "Failed setting read timeout on /v1/models socket");
    }
    if let Err(err) = stream.set_write_timeout(Some(MODEL_PROBE_CONNECT_TIMEOUT)) {
        tracing::debug!(%addr, error = %err, "Failed setting write timeout on /v1/models socket");
    }
    let req = format!("GET /v1/models HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    if let Err(err) = stream.write_all(req.as_bytes()) {
        tracing::debug!(%addr, error = %err, "Failed writing GET /v1/models request");
        return;
    }
    let mut resp = String::new();
    if let Err(err) = stream.read_to_string(&mut resp) {
        tracing::debug!(%addr, error = %err, "Partial or failed read on /v1/models response");
    }
    let Some(body_idx) = resp.find(HTTP_HEADER_DELIMITER) else {
        return;
    };
    match serde_json::from_str::<LlmModelsResponse>(&resp[body_idx + HTTP_HEADER_DELIMITER.len()..])
    {
        Ok(parsed) => {
            for entry in parsed.data.into_iter().chain(parsed.models) {
                let raw_id = if entry.id.trim().is_empty() {
                    entry.name.as_str()
                } else {
                    entry.id.as_str()
                };
                let clean = raw_id.trim().trim_start_matches("models/").to_string();
                if !clean.is_empty()
                    && !clean.eq_ignore_ascii_case("default")
                    && !clean.eq_ignore_ascii_case("auto")
                    && !discovered.contains(&clean)
                {
                    discovered.push(clean);
                }
            }
        }
        Err(err) => {
            tracing::debug!(%addr, error = %err, "Failed parsing /v1/models JSON payload");
        }
    }
}

/// Returns `true` when `endpoint_url` explicitly targets an `OpenAI` / `ferrisLM` `/v1` HTTP path.
#[must_use]
pub fn is_openai_v1_endpoint_url(endpoint_url: &str) -> bool {
    let trimmed = endpoint_url.trim().trim_end_matches('/');
    trimmed.ends_with("/v1") || trimmed.ends_with("/v1/chat/completions")
}

#[derive(Debug, Clone, Serialize)]
struct OpenAiFunctionSpec {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
struct OpenAiToolSpec {
    #[serde(rename = "type")]
    tool_type: &'static str,
    function: OpenAiFunctionSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OpenAiFunctionCallWire {
    name: String,
    arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OpenAiToolCallWire {
    #[serde(default)]
    id: String,
    #[serde(rename = "type", default)]
    call_type: String,
    function: OpenAiFunctionCallWire,
}

#[derive(Debug, Clone, Serialize)]
struct OpenAiRequestMessage {
    role: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tool_calls: Vec<OpenAiToolCallWire>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct OpenAiChatRequest {
    model: String,
    stream: bool,
    messages: Vec<OpenAiRequestMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<OpenAiToolSpec>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct OpenAiResponseMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<OpenAiToolCallWire>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct OpenAiChoice {
    #[serde(default)]
    message: OpenAiResponseMessage,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct OpenAiErrorDetail {
    #[serde(default)]
    message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct OpenAiChatResponse {
    #[serde(default)]
    choices: Vec<OpenAiChoice>,
    #[serde(default)]
    error: Option<OpenAiErrorDetail>,
}

/// Pure-Rust HTTP `/v1/chat/completions` [`CoProducerChatClient`] compatible with `ferrisLM`
/// (`flm serve`), Ollama, vLLM, and OpenAI-compatible servers.
#[derive(Debug, Clone)]
pub struct OpenAiCompatibleToolClient {
    endpoint_url: String,
    model_name: String,
    cancel_flag: Option<Arc<AtomicBool>>,
}

impl OpenAiCompatibleToolClient {
    #[must_use]
    pub fn new(endpoint_url: impl Into<String>, model_name: impl Into<String>) -> Self {
        Self {
            endpoint_url: endpoint_url.into(),
            model_name: model_name.into(),
            cancel_flag: None,
        }
    }

    #[must_use]
    pub fn with_cancel_flag(mut self, cancel_flag: Arc<AtomicBool>) -> Self {
        self.cancel_flag = Some(cancel_flag);
        self
    }

    fn is_cancelled(&self) -> bool {
        self.cancel_flag
            .as_ref()
            .is_some_and(|f| f.load(Ordering::SeqCst))
    }

    fn build_messages(req: &CoProducerTurnRequest) -> Vec<OpenAiRequestMessage> {
        let mut msgs = Vec::with_capacity(2 + req.prior_turns.len() * 2 + req.history.len() * 2);
        msgs.push(OpenAiRequestMessage {
            role: ROLE_SYSTEM,
            content: Some(req.system_prompt.clone()),
            tool_calls: Vec::new(),
            tool_call_id: None,
        });
        for prev in &req.prior_turns {
            msgs.push(OpenAiRequestMessage {
                role: ROLE_USER,
                content: Some(prev.user_prompt.clone()),
                tool_calls: Vec::new(),
                tool_call_id: None,
            });
            msgs.push(OpenAiRequestMessage {
                role: ROLE_ASSISTANT,
                content: Some(prev.assistant_reply.clone()),
                tool_calls: Vec::new(),
                tool_call_id: None,
            });
        }
        msgs.push(OpenAiRequestMessage {
            role: ROLE_USER,
            content: Some(req.user_prompt.clone()),
            tool_calls: Vec::new(),
            tool_call_id: None,
        });
        for round in &req.history {
            let assistant_text = round.text_deltas.join("");
            let calls: Vec<OpenAiToolCallWire> = round
                .tool_feedback
                .iter()
                .map(|fb| OpenAiToolCallWire {
                    id: fb.call_id.clone(),
                    call_type: String::from(TOOL_TYPE_FUNCTION),
                    function: OpenAiFunctionCallWire {
                        name: fb.tool_name.clone(),
                        arguments: fb.arguments_json.clone(),
                    },
                })
                .collect();
            msgs.push(OpenAiRequestMessage {
                role: ROLE_ASSISTANT,
                content: (!assistant_text.is_empty()).then_some(assistant_text),
                tool_calls: calls,
                tool_call_id: None,
            });
            for fb in &round.tool_feedback {
                msgs.push(OpenAiRequestMessage {
                    role: ROLE_TOOL,
                    content: Some(fb.result_json.clone()),
                    tool_calls: Vec::new(),
                    tool_call_id: Some(fb.call_id.clone()),
                });
            }
        }
        msgs
    }

    fn build_tools(defs: &[ToolDefinition]) -> Vec<OpenAiToolSpec> {
        defs.iter()
            .map(|d| OpenAiToolSpec {
                tool_type: TOOL_TYPE_FUNCTION,
                function: OpenAiFunctionSpec {
                    name: d.name.clone(),
                    description: d.description.clone(),
                    parameters: d.parameter_schema.clone(),
                },
            })
            .collect()
    }
}

fn parse_http_target(endpoint_url: &str) -> Result<(String, u16, String), String> {
    let trimmed = endpoint_url.trim();
    let rest = trimmed.strip_prefix("http://").ok_or_else(|| {
        if trimmed.starts_with("https://") {
            String::from(
                "Direct pure-Rust /v1/chat/completions fallback supports http:// endpoints (or install flm-agy-bridge FlmRuntime for TLS providers)",
            )
        } else {
            format!("Unsupported endpoint scheme in '{trimmed}'")
        }
    })?;
    let (authority, raw_path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{}", p.trim_end_matches('/'))),
        None => (rest, String::new()),
    };
    let (host, port) = if let Some(v6_rest) = authority.strip_prefix('[') {
        let (v6, tail) = v6_rest
            .split_once(']')
            .ok_or_else(|| format!("Invalid IPv6 authority '{authority}'"))?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p
                .parse::<u16>()
                .map_err(|e| format!("Invalid port in '{authority}': {e}"))?,
            None => DEFAULT_HTTP_PORT,
        };
        (format!("[{v6}]"), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|e| format!("Invalid port in '{authority}': {e}"))?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), DEFAULT_HTTP_PORT)
    };
    let path = if raw_path.ends_with("/v1/chat/completions") {
        raw_path
    } else if raw_path.ends_with("/v1") {
        format!("{raw_path}/chat/completions")
    } else if raw_path.is_empty() || raw_path == "/" {
        String::from("/v1/chat/completions")
    } else {
        format!("{raw_path}/v1/chat/completions")
    };
    Ok((host, port, path))
}

fn resolve_safe_socket_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let unbracketed = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let is_explicit_loopback = crate::server_hardening::is_loopback_bind_host(unbracketed);
    let addrs: Vec<SocketAddr> = (unbracketed, port)
        .to_socket_addrs()
        .map_err(|e| format!("Failed resolving LLM host '{host}:{port}': {e}"))?
        .collect();
    for addr in addrs {
        if is_explicit_loopback && addr.ip().is_loopback() {
            return Ok(addr);
        }
        if !is_forbidden_client_ssrf_ip(addr.ip()) {
            return Ok(addr);
        }
    }
    Err(format!(
        "No permitted target address resolved for '{host}:{port}'"
    ))
}

fn decode_chunked_body(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut cursor = 0;
    while cursor < raw.len() {
        let rel_end = raw[cursor..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| {
                String::from("Malformed chunked HTTP response: missing chunk size CRLF")
            })?;
        let size_line = std::str::from_utf8(&raw[cursor..cursor + rel_end])
            .map_err(|e| format!("Invalid UTF-8 in chunk size header: {e}"))?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|e| format!("Invalid chunk hex size '{hex_part}': {e}"))?;
        cursor += rel_end + 2;
        if chunk_len == 0 {
            break;
        }
        if cursor + chunk_len > raw.len() {
            return Err(String::from("Truncated chunked HTTP response body"));
        }
        out.extend_from_slice(&raw[cursor..cursor + chunk_len]);
        cursor += chunk_len;
        if raw.get(cursor..cursor + 2) == Some(b"\r\n") {
            cursor += 2;
        }
    }
    Ok(out)
}

fn resolve_optional_api_key() -> Option<String> {
    for &key in ENV_API_KEYS {
        match std::env::var(key) {
            Ok(val) => {
                let trimmed = val.trim();
                if !trimmed.is_empty() && !trimmed.chars().any(char::is_control) {
                    return Some(trimmed.to_string());
                }
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => {
                tracing::warn!(
                    env_var = key,
                    "Ignoring non-UTF-8 API key environment variable"
                );
            }
        }
    }
    None
}

impl CoProducerChatClient for OpenAiCompatibleToolClient {
    fn next_turn_step(
        &mut self,
        request: &CoProducerTurnRequest,
    ) -> Result<CoProducerModelTurn, String> {
        if self.is_cancelled() {
            return Err(String::from("Cancelled by user"));
        }
        let (host, port, path) = parse_http_target(&self.endpoint_url)?;
        let addr = resolve_safe_socket_addr(&host, port)?;
        let payload = OpenAiChatRequest {
            model: self.model_name.clone(),
            stream: false,
            messages: Self::build_messages(request),
            tools: Self::build_tools(&request.tool_definitions),
        };
        let body_bytes = serde_json::to_vec(&payload)
            .map_err(|e| format!("Failed serializing /v1/chat/completions payload: {e}"))?;

        let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .map_err(|e| format!("Failed connecting to {} ({addr}): {e}", self.endpoint_url))?;
        stream
            .set_read_timeout(Some(READ_TIMEOUT))
            .map_err(|e| format!("Failed setting read timeout on {addr}: {e}"))?;
        stream
            .set_write_timeout(Some(CONNECT_TIMEOUT))
            .map_err(|e| format!("Failed setting write timeout on {addr}: {e}"))?;

        let auth_header = resolve_optional_api_key().map_or_else(String::new, |token| {
            format!("Authorization: Bearer {token}\r\n")
        });
        let http_head = format!(
            "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nAccept: application/json\r\n{auth_header}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body_bytes.len()
        );
        stream
            .write_all(http_head.as_bytes())
            .and_then(|()| stream.write_all(&body_bytes))
            .map_err(|e| format!("Failed sending HTTP request to {addr}: {e}"))?;

        let mut raw_resp = Vec::with_capacity(4096);
        let mut buf = [0_u8; 8192];
        loop {
            if self.is_cancelled() {
                return Err(String::from("Cancelled by user"));
            }
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if raw_resp.len().saturating_add(n) > MAX_HTTP_RESPONSE_BYTES {
                        return Err(String::from("LLM HTTP response exceeded 8 MiB safety cap"));
                    }
                    raw_resp.extend_from_slice(&buf[..n]);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(err) => {
                    return Err(format!("Failed reading HTTP response from {addr}: {err}"));
                }
            }
        }

        let split_pos = raw_resp
            .windows(HTTP_HEADER_DELIMITER.len())
            .position(|w| w == HTTP_HEADER_DELIMITER.as_bytes())
            .ok_or_else(|| format!("Invalid HTTP response headers from {addr}"))?;
        let head_str = std::str::from_utf8(&raw_resp[..split_pos])
            .map_err(|e| format!("Non-UTF-8 HTTP response header from {addr}: {e}"))?;
        let status_code = match head_str
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
        {
            Some(code_str) => match code_str.parse::<u16>() {
                Ok(parsed_code) => parsed_code,
                Err(parse_err) => {
                    tracing::warn!(status = code_str, error = %parse_err, "Malformed HTTP status code from LLM server");
                    500
                }
            },
            None => 500,
        };
        let is_chunked = head_str.lines().any(|line| {
            line.split_once(':').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("transfer-encoding")
                    && v.to_ascii_lowercase().contains("chunked")
            })
        });
        let raw_body = &raw_resp[split_pos + HTTP_HEADER_DELIMITER.len()..];
        let decoded_body = if is_chunked {
            decode_chunked_body(raw_body)?
        } else {
            raw_body.to_vec()
        };
        let body_text = std::str::from_utf8(&decoded_body)
            .map_err(|e| format!("Non-UTF-8 JSON body from {addr}: {e}"))?;

        if !(200..300).contains(&status_code) {
            match serde_json::from_str::<OpenAiChatResponse>(body_text) {
                Ok(parsed_err) => {
                    if let Some(detail) = parsed_err.error
                        && !detail.message.trim().is_empty()
                    {
                        return Err(format!(
                            "HTTP {status_code} from {}: {}",
                            self.endpoint_url, detail.message
                        ));
                    }
                }
                Err(json_err) => {
                    tracing::debug!(
                        status_code,
                        error = %json_err,
                        "Non-JSON HTTP error payload returned by LLM endpoint"
                    );
                }
            }
            return Err(format!(
                "HTTP {status_code} from {}: {}",
                self.endpoint_url,
                body_text.trim()
            ));
        }

        let parsed: OpenAiChatResponse = serde_json::from_str(body_text).map_err(|e| {
            format!(
                "Failed decoding /v1/chat/completions JSON from {}: {e}",
                self.endpoint_url
            )
        })?;
        let choice = parsed.choices.into_iter().next().ok_or_else(|| {
            format!(
                "Empty choices array returned by {}/v1/chat/completions",
                self.endpoint_url
            )
        })?;

        let mut turn = CoProducerModelTurn::new();
        if let Some(thought) = choice.message.reasoning_content
            && !thought.trim().is_empty()
        {
            turn = turn.with_thought(thought);
        }
        for (idx, tc) in choice.message.tool_calls.into_iter().enumerate() {
            let call_id = if tc.id.trim().is_empty() {
                format!("{}-tc-{}-{idx}", request.turn_id, request.round_index)
            } else {
                tc.id
            };
            let args_raw = tc.function.arguments.trim();
            let args_val = if args_raw.is_empty() {
                serde_json::from_str::<serde_json::Value>("{}")
                    .map_err(|e| format!("Empty tool args parse error: {e}"))?
            } else {
                serde_json::from_str::<serde_json::Value>(args_raw).map_err(|e| {
                    format!(
                        "Tool '{}' returned invalid JSON arguments '{}': {e}",
                        tc.function.name, args_raw
                    )
                })?
            };
            turn = turn.with_tool_call(call_id, tc.function.name, args_val);
        }
        if let Some(content) = choice.message.content
            && !content.is_empty()
        {
            turn = turn.with_text(content);
        }
        Ok(turn)
    }
}
