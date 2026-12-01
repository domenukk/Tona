//! AI Co-Producer chat thread persistence and transcript journaling.
//!
//! Implements an append-only JSONL journal (`.tona/agent/threads.jsonl`) recording
//! user conversation turns, AI agent thought chains, tool call traces, and diff statuses.
//! Tolerates trailing corruptions and partial lines without failing startup recovery.

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};

/// Relative path to the AI Co-Producer threads log inside a project.
pub const AGENT_THREADS_RELATIVE_PATH: &str = ".tona/agent/threads.jsonl";

/// Conversational participant role in an AI Co-Producer session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    /// End-user producer or collaborator.
    User,
    /// Autonomous or interactive AI co-producer.
    Assistant,
    /// System prompt or guardrail rule context.
    System,
    /// Automated tool execution callback output.
    Tool,
}

impl fmt::Display for AgentRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User => write!(f, "user"),
            Self::Assistant => write!(f, "assistant"),
            Self::System => write!(f, "system"),
            Self::Tool => write!(f, "tool"),
        }
    }
}

/// Lifecycle status of code or arrangement diff proposed by the AI Co-Producer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentDiffStatus {
    /// No code or parameter diff associated with this turn.
    None,
    /// Diff has been generated and is awaiting user inspection.
    Proposed,
    /// User accepted and applied the diff to the live project.
    Applied,
    /// User rejected the diff.
    Rejected,
    /// Previously applied diff was subsequently undone or reverted.
    Reverted,
}

impl fmt::Display for AgentDiffStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => write!(f, "none"),
            Self::Proposed => write!(f, "proposed"),
            Self::Applied => write!(f, "applied"),
            Self::Rejected => write!(f, "rejected"),
            Self::Reverted => write!(f, "reverted"),
        }
    }
}

/// Execution status of an individual tool call executed by the AI Co-Producer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolExecutionStatus {
    /// Tool invoked and completed successfully.
    Success,
    /// Tool execution returned an error or was rejected.
    Error,
    /// Tool execution is currently in flight.
    Running,
}

impl fmt::Display for ToolExecutionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Success => write!(f, "success"),
            Self::Error => write!(f, "error"),
            Self::Running => write!(f, "running"),
        }
    }
}

/// Detailed telemetry trace for an individual tool invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentToolCall {
    /// Unique identifier for this tool call.
    pub id: String,
    /// Tool function name (e.g. `generate_drums`, `adjust_eq`).
    pub name: String,
    /// JSON string of arguments provided to the tool.
    pub input_json: String,
    /// Optional summary or payload returned by the tool.
    pub output_summary: Option<String>,
    /// Execution status.
    pub status: ToolExecutionStatus,
    /// Execution duration in milliseconds.
    pub duration_ms: Option<u64>,
}

impl AgentToolCall {
    /// Constructs a new [`AgentToolCall`].
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        input_json: impl Into<String>,
        output_summary: Option<String>,
        status: ToolExecutionStatus,
        duration_ms: Option<u64>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            input_json: input_json.into(),
            output_summary,
            status,
            duration_ms,
        }
    }
}

/// A single persistent chat message in an AI Co-Producer thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentMessage {
    /// Unique message identifier.
    pub message_id: String,
    /// Thread or conversation session identifier.
    pub thread_id: String,
    /// Speaker role.
    pub role: AgentRole,
    /// Text content of the message.
    pub content: String,
    /// Ordered list of tool calls performed during this turn.
    pub tool_calls: Vec<AgentToolCall>,
    /// Status of any code or project diffs associated with this turn.
    pub diff_status: AgentDiffStatus,
    /// Unix epoch timestamp in milliseconds.
    pub timestamp: u64,
}

impl AgentMessage {
    /// Creates a new [`AgentMessage`].
    #[must_use]
    pub fn new(
        message_id: impl Into<String>,
        thread_id: impl Into<String>,
        role: AgentRole,
        content: impl Into<String>,
        tool_calls: Vec<AgentToolCall>,
        diff_status: AgentDiffStatus,
        timestamp: u64,
    ) -> Self {
        Self {
            message_id: message_id.into(),
            thread_id: thread_id.into(),
            role,
            content: content.into(),
            tool_calls,
            diff_status,
            timestamp,
        }
    }

    /// Serializes this message to a single-line JSON string ending with a newline.
    ///
    /// # Errors
    /// Returns [`serde_json::Error`] if serialization fails.
    pub fn to_jsonl_line(&self) -> Result<String, serde_json::Error> {
        let mut line = serde_json::to_string(self)?;
        line.push('\n');
        Ok(line)
    }

    /// Deserializes an [`AgentMessage`] from a single JSON line.
    ///
    /// # Errors
    /// Returns [`serde_json::Error`] if the line cannot be parsed.
    pub fn from_jsonl_line(line: &str) -> Result<Self, serde_json::Error> {
        let trimmed = line.trim();
        serde_json::from_str(trimmed)
    }
}

/// Diagnostic information about a corrupted line detected during JSONL recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonlCorruptionRecord {
    /// 1-indexed line number in the JSONL stream where corruption occurred.
    pub line_number: usize,
    /// Raw unparsed line content.
    pub raw_line: String,
    /// Error description.
    pub reason: String,
}

/// Report summarizing the outcome of parsing a JSONL stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonlParseReport {
    /// Successfully recovered messages in order.
    pub valid_messages: Vec<AgentMessage>,
    /// Count of corrupted or truncated lines bypassed.
    pub corrupted_lines_count: usize,
    /// Detailed diagnostic records for bypassed lines.
    pub corruptions: Vec<JsonlCorruptionRecord>,
}

/// In-memory AI Co-Producer thread journal with multi-thread indexing and corruption handling.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentThreadJournal {
    /// Chronological list of all messages across all threads.
    messages: Vec<AgentMessage>,
}

impl AgentThreadJournal {
    /// Creates an empty journal.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            messages: Vec::new(),
        }
    }

    /// Appends a new message to the journal.
    pub fn append(&mut self, message: AgentMessage) {
        self.messages.push(message);
    }

    /// Returns a slice of all recorded messages.
    #[must_use]
    pub fn all_messages(&self) -> &[AgentMessage] {
        &self.messages
    }

    /// Returns all messages belonging to a given thread, preserving chronological order.
    #[must_use]
    pub fn messages_for_thread(&self, thread_id: &str) -> Vec<&AgentMessage> {
        self.messages
            .iter()
            .filter(|m| m.thread_id == thread_id)
            .collect()
    }

    /// Returns all distinct thread IDs present in the journal.
    #[must_use]
    pub fn thread_ids(&self) -> Vec<String> {
        let mut unique: BTreeSet<String> = BTreeSet::new();
        for msg in &self.messages {
            unique.insert(msg.thread_id.clone());
        }
        unique.into_iter().collect()
    }

    /// Updates the diff status of a message by `message_id`.
    ///
    /// Returns `true` if a matching message was found and updated.
    pub fn update_diff_status(&mut self, message_id: &str, new_status: AgentDiffStatus) -> bool {
        for msg in &mut self.messages {
            if msg.message_id == message_id {
                msg.diff_status = new_status;
                return true;
            }
        }
        false
    }

    /// Parses a raw JSONL text stream into an [`AgentThreadJournal`], cleanly skipping
    /// and reporting any corrupted, truncated, or malformed lines.
    #[must_use]
    pub fn parse_jsonl(input: &str) -> (Self, JsonlParseReport) {
        let mut valid_messages = Vec::new();
        let mut corruptions = Vec::new();

        for (idx, line) in input.lines().enumerate() {
            let line_number = idx + 1;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            match serde_json::from_str::<AgentMessage>(trimmed) {
                Ok(msg) => valid_messages.push(msg),
                Err(err) => {
                    corruptions.push(JsonlCorruptionRecord {
                        line_number,
                        raw_line: String::from(trimmed),
                        reason: format!("{err}"),
                    });
                }
            }
        }

        let corrupted_lines_count = corruptions.len();
        let report = JsonlParseReport {
            valid_messages: valid_messages.clone(),
            corrupted_lines_count,
            corruptions,
        };

        let journal = Self {
            messages: valid_messages,
        };

        (journal, report)
    }

    /// Formats all journal messages into a clean JSONL string.
    ///
    /// # Errors
    /// Returns [`serde_json::Error`] if serialization of any message fails.
    pub fn to_jsonl(&self) -> Result<String, serde_json::Error> {
        let mut output = String::new();
        for msg in &self.messages {
            let line = msg.to_jsonl_line()?;
            output.push_str(&line);
        }
        Ok(output)
    }
}

#[derive(Debug, Deserialize)]
struct StagedPatchCandidate {
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    formatted_source: Option<String>,
    #[serde(default)]
    proposed_code: Option<String>,
    #[serde(default)]
    new_text: Option<String>,
    #[serde(default)]
    unified_diff: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StagedPatchBatch {
    #[serde(default, alias = "patches")]
    proposed_patches: Vec<StagedPatchCandidate>,
}

/// Resolves a staged Co-Producer `agent_pending_diff` into the updated canonical `main.tona` text.
///
/// Accepts `ProposedAgentPatch` JSON, multi-patch JSON arrays, unified diffs with `@@` hunks,
/// or direct `Tona` source text.
///
/// # Errors
///
/// Returns an error string if a staged JSON payload is malformed or a unified diff hunk cannot
/// be applied cleanly to `current_code`.
pub fn resolve_accepted_diff_source(
    current_code: &str,
    pending_diff: Option<&str>,
    request_id: &str,
) -> Result<Option<String>, String> {
    let raw = if let Some(diff) = pending_diff.map(str::trim).filter(|s| !s.is_empty()) {
        diff
    } else {
        let trimmed_req = request_id.trim();
        if trimmed_req.starts_with('{') || trimmed_req.contains("@@ ") {
            trimmed_req
        } else {
            return Ok(None);
        }
    };

    if raw.starts_with('{') {
        match serde_json::from_str::<StagedPatchBatch>(raw) {
            Ok(batch) if !batch.proposed_patches.is_empty() => {
                return apply_patch_candidates(current_code, &batch.proposed_patches, request_id)
                    .map(Some);
            }
            Ok(_empty_batch) => match serde_json::from_str::<StagedPatchCandidate>(raw) {
                Ok(single) => return apply_single_patch_candidate(current_code, &single).map(Some),
                Err(err) => {
                    return Err(format!("Invalid staged agent patch JSON object: {err}"));
                }
            },
            Err(err) => {
                return Err(format!("Invalid staged agent patch JSON object: {err}"));
            }
        }
    } else if raw.starts_with('[') {
        return match serde_json::from_str::<Vec<StagedPatchCandidate>>(raw) {
            Ok(list) if !list.is_empty() => {
                apply_patch_candidates(current_code, &list, request_id).map(Some)
            }
            Ok(_empty) => Err(String::from("Staged agent patch JSON array is empty")),
            Err(err) => Err(format!("Invalid staged agent patch JSON array: {err}")),
        };
    }

    if raw.lines().any(|line| line.starts_with("@@ ")) {
        return apply_unified_diff_to_source(current_code, raw).map(Some);
    }

    Ok(Some(String::from(raw)))
}

fn apply_patch_candidates(
    current_code: &str,
    candidates: &[StagedPatchCandidate],
    request_id: &str,
) -> Result<String, String> {
    let req = request_id.trim();
    if !req.is_empty()
        && let Some(matched) = candidates
            .iter()
            .find(|c| c.request_id.as_deref() == Some(req) || c.path.as_deref() == Some(req))
    {
        return apply_single_patch_candidate(current_code, matched);
    }
    let mut working = String::from(current_code);
    for candidate in candidates {
        working = apply_single_patch_candidate(&working, candidate)?;
    }
    Ok(working)
}

fn apply_single_patch_candidate(
    current_code: &str,
    candidate: &StagedPatchCandidate,
) -> Result<String, String> {
    if let Some(new_src) = candidate
        .formatted_source
        .as_deref()
        .or(candidate.proposed_code.as_deref())
        .or(candidate.new_text.as_deref())
    {
        let target_path = candidate.path.as_deref().unwrap_or("main.tona").trim();
        if target_path.is_empty() || target_path == "main.tona" {
            return Ok(String::from(new_src));
        }
        #[cfg(feature = "tonalang")]
        {
            use tonalang::workspace::lanes::{
                LaneFile, explode_into_lane_files, join_lane_files, lane_file_path,
            };
            match explode_into_lane_files(current_code) {
                Ok(mut lane_ws) => {
                    let track_name = target_path
                        .trim_start_matches("tracks/")
                        .trim_end_matches(".tona");
                    if let Some(existing) = lane_ws
                        .lanes
                        .iter_mut()
                        .find(|l| l.path == target_path || l.track == track_name)
                    {
                        existing.source = String::from(new_src);
                    } else {
                        lane_ws.lanes.push(LaneFile {
                            track: String::from(track_name),
                            path: lane_file_path(track_name),
                            source: String::from(new_src),
                        });
                    }
                    return Ok(join_lane_files(&lane_ws));
                }
                Err(_unparseable_ws_err) => {
                    return Ok(String::from(new_src));
                }
            }
        }
        #[cfg(not(feature = "tonalang"))]
        {
            _ = current_code;
            return Ok(String::from(new_src));
        }
    }

    if let Some(diff) = candidate.unified_diff.as_deref() {
        return apply_unified_diff_to_source(current_code, diff);
    }

    Err(String::from(
        "Staged agent patch JSON contained neither formatted_source nor unified_diff",
    ))
}

/// Applies standard unified diff hunks (`@@ -old_start,old_count +new_start,new_count @@`) to `source`.
///
/// # Errors
///
/// Returns an error string if a hunk header is malformed or line bounds are out of range.
pub fn apply_unified_diff_to_source(source: &str, diff_text: &str) -> Result<String, String> {
    let orig_lines: Vec<&str> = source.split('\n').collect();
    let had_trailing_newline = source.ends_with('\n');
    let effective_orig = if had_trailing_newline && orig_lines.last() == Some(&"") {
        &orig_lines[..orig_lines.len() - 1]
    } else {
        &orig_lines[..]
    };

    let mut out_lines: Vec<String> = Vec::with_capacity(effective_orig.len() + 16);
    let mut orig_idx = 0usize;
    let mut diff_lines = diff_text.lines().peekable();
    let mut saw_hunk = false;

    while let Some(line) = diff_lines.next() {
        if !line.starts_with("@@ ") {
            continue;
        }
        saw_hunk = true;
        let old_start = parse_unified_hunk_old_start(line)?;
        let target_idx = old_start.saturating_sub(1);
        if target_idx > effective_orig.len() || target_idx < orig_idx {
            return Err(format!(
                "Unified diff hunk start line {old_start} out of bounds (cursor={orig_idx}, len={})",
                effective_orig.len()
            ));
        }
        while orig_idx < target_idx {
            out_lines.push(String::from(effective_orig[orig_idx]));
            orig_idx += 1;
        }

        while let Some(hunk_line) = diff_lines.next_if(|candidate| {
            !candidate.starts_with("@@ ")
                && !candidate.starts_with("--- ")
                && !candidate.starts_with("+++ ")
        }) {
            if hunk_line.starts_with('\\') {
                continue;
            }
            if let Some(added) = hunk_line.strip_prefix('+') {
                out_lines.push(String::from(added));
            } else if let Some(removed) = hunk_line.strip_prefix('-') {
                let Some(&actual) = effective_orig.get(orig_idx) else {
                    return Err(format!(
                        "Unified diff deletion '-{removed}' exceeded original line count"
                    ));
                };
                if actual != removed {
                    return Err(format!(
                        "Unified diff context mismatch at line {}: expected '{removed}', found '{actual}'",
                        orig_idx + 1
                    ));
                }
                orig_idx += 1;
            } else {
                let ctx = hunk_line.strip_prefix(' ').unwrap_or(hunk_line);
                let Some(&actual) = effective_orig.get(orig_idx) else {
                    return Err(format!(
                        "Unified diff context '{ctx}' exceeded original line count"
                    ));
                };
                if actual != ctx {
                    return Err(format!(
                        "Unified diff context mismatch at line {}: expected '{ctx}', found '{actual}'",
                        orig_idx + 1
                    ));
                }
                out_lines.push(String::from(actual));
                orig_idx += 1;
            }
        }
    }

    if !saw_hunk {
        return Err(String::from("No unified diff '@@' hunks found"));
    }

    while orig_idx < effective_orig.len() {
        out_lines.push(String::from(effective_orig[orig_idx]));
        orig_idx += 1;
    }

    let mut joined = out_lines.join("\n");
    if (had_trailing_newline || !joined.is_empty()) && !joined.ends_with('\n') {
        joined.push('\n');
    }
    Ok(joined)
}

fn parse_unified_hunk_old_start(header: &str) -> Result<usize, String> {
    let body = header
        .strip_prefix("@@ ")
        .and_then(|rest| rest.split_once(" @@"))
        .map(|(coords, _)| coords)
        .ok_or_else(|| format!("Invalid unified diff hunk header: '{header}'"))?;
    let old_part = body
        .split_whitespace()
        .next()
        .and_then(|s| s.strip_prefix('-'))
        .ok_or_else(|| format!("Missing '-start' in unified diff hunk header: '{header}'"))?;
    let start_str = old_part.split(',').next().unwrap_or(old_part);
    start_str
        .parse::<usize>()
        .map_err(|err| format!("Invalid line number '{start_str}' in hunk header: {err}"))
}
