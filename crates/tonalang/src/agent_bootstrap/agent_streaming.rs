use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use agy_bridge::{ChatResponseHandle, ResponseEvent};
use llm_tool::{ToolContext, ToolDefinition, ToolRegistry};
use serde::{Deserialize, Serialize};
use tona_studio_protocol::server::ServerEnvelope as ProtocolServerEnvelope;

use crate::{
    agent_tools::{
        CoProducerConversationTurn, CoProducerRunConfig, ProposedAgentPatch, StudioWorkspaceState,
        WorkspaceToolSessionHandle, create_workspace_tool_registry_for_session,
        get_active_workspace_state, render_root_coproducer_system_prompt,
        sync_thread_workspace_session,
    },
    prompts::AgentTaskMode,
};

/// Default maximum number of multi-turn tool execution rounds per user prompt.
pub const DEFAULT_MAX_AGENT_ROUNDS: usize = 8;

/// Default per-turn timeout in seconds when streaming from a live `agy-bridge` backend.
pub const DEFAULT_LIVE_STREAM_TIMEOUT_SECS: u64 = 90;

/// Real-time streaming event emitted by the multi-turn `agy-bridge` Co-Producer session (`M7.3`).
///
/// Compatible with `ServerEnvelope::AgentStream` (`tona_studio_protocol::server::ServerEnvelope::AgentStream`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentStreamEvent {
    /// Incremental model reasoning / thought token delta.
    ThoughtDelta { text: String },
    /// Incremental user-facing response text delta.
    TextDelta { text: String },
    /// Emitted immediately before invoking a workspace `#[llm_tool]` in the tool registry.
    ToolCallStarted {
        call_id: String,
        tool_name: String,
        arguments_json: String,
    },
    /// Emitted immediately after a workspace `#[llm_tool]` completes or returns a diagnostic rejection.
    ToolCallCompleted {
        call_id: String,
        tool_name: String,
        result_json: String,
        is_error: bool,
    },
    /// Emitted when `propose_workspace_edit` succeeds with a formatted, compile-verified, and audio-verified patch.
    ProposedPatchReady { patch: ProposedAgentPatch },
    /// Emitted when the multi-turn tool loop finishes cleanly.
    TurnComplete {
        turn_id: String,
        tool_calls_count: usize,
        final_reply: String,
        proposed_patches: Vec<ProposedAgentPatch>,
    },
    /// Emitted when the multi-turn loop encounters an unrecoverable error or exceeds maximum rounds.
    TurnError { message: String },
}

/// Wire payload matching `ServerEnvelope::AgentStream` (`request_id`, `chunk`, `is_done`, `error`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStreamFrame {
    pub request_id: String,
    pub chunk: String,
    pub is_done: bool,
    pub error: Option<String>,
}

impl AgentStreamFrame {
    /// Converts this frame into the canonical `tona_studio_protocol::server::ServerEnvelope::AgentStream`.
    #[must_use]
    pub fn into_protocol_server_envelope(self) -> ProtocolServerEnvelope {
        ProtocolServerEnvelope::AgentStream {
            request_id: self.request_id,
            chunk: self.chunk,
            is_done: self.is_done,
            error: self.error,
        }
    }
}

impl AgentStreamEvent {
    /// Returns `true` if this event terminates the current streaming turn.
    #[must_use]
    pub const fn is_done(&self) -> bool {
        matches!(self, Self::TurnComplete { .. } | Self::TurnError { .. })
    }

    /// Returns the terminal error message if this event is [`Self::TurnError`].
    #[must_use]
    pub const fn error_message(&self) -> Option<&str> {
        match self {
            Self::TurnError { message } => Some(message.as_str()),
            _ => None,
        }
    }

    /// Serializes this event into a `ServerEnvelope::AgentStream`-compatible [`AgentStreamFrame`].
    ///
    /// # Errors
    ///
    /// Returns an error if JSON serialization of the event fails.
    pub fn to_server_envelope_frame(
        &self,
        request_id: impl Into<String>,
    ) -> Result<AgentStreamFrame, String> {
        let chunk = serde_json::to_string(self)
            .map_err(|e| format!("Failed to serialize AgentStreamEvent: {e}"))?;
        Ok(AgentStreamFrame {
            request_id: request_id.into(),
            chunk,
            is_done: self.is_done(),
            error: self.error_message().map(str::to_string),
        })
    }

    /// Converts this event into a canonical `tona_studio_protocol::server::ServerEnvelope::AgentStream`.
    ///
    /// # Errors
    ///
    /// Returns an error if JSON serialization of the event fails.
    pub fn to_protocol_server_envelope(
        &self,
        request_id: impl Into<String>,
    ) -> Result<ProtocolServerEnvelope, String> {
        Ok(self
            .to_server_envelope_frame(request_id)?
            .into_protocol_server_envelope())
    }

    /// Serializes this event directly as a `ServerEnvelope::AgentStream` JSON envelope
    /// (`{"agent_stream": {"request_id": ..., "chunk": ..., "is_done": ..., "error": ...}}`).
    ///
    /// # Errors
    ///
    /// Returns an error if JSON serialization fails.
    pub fn to_server_envelope_json(&self, request_id: impl Into<String>) -> Result<String, String> {
        let envelope = self.to_protocol_server_envelope(request_id)?;
        serde_json::to_string(&envelope)
            .map_err(|e| format!("Failed to serialize ServerEnvelope::AgentStream JSON: {e}"))
    }

    /// Deserializes an [`AgentStreamEvent`] from the `chunk` string of a `ServerEnvelope::AgentStream`.
    ///
    /// # Errors
    ///
    /// Returns an error if `chunk` is not valid [`AgentStreamEvent`] JSON.
    pub fn from_server_envelope_chunk(chunk: &str) -> Result<Self, String> {
        serde_json::from_str(chunk)
            .map_err(|e| format!("Failed to deserialize AgentStreamEvent chunk: {e}"))
    }
}

/// Tool call requested by the model during a turn step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoProducerToolCall {
    pub call_id: String,
    pub tool_name: String,
    pub arguments: serde_json::Value,
}

impl CoProducerToolCall {
    #[must_use]
    pub fn new(
        call_id: impl Into<String>,
        tool_name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            tool_name: tool_name.into(),
            arguments,
        }
    }
}

/// Result or diagnostic rejection of a single tool call fed back into the next turn of the loop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallTurnFeedback {
    pub call_id: String,
    pub tool_name: String,
    pub arguments_json: String,
    pub result_json: String,
    pub is_error: bool,
}

/// Output of a single model generation step in a multi-turn tool loop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoProducerModelTurn {
    pub thought_deltas: Vec<String>,
    pub tool_calls: Vec<CoProducerToolCall>,
    pub text_deltas: Vec<String>,
}

impl CoProducerModelTurn {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_thought(mut self, text: impl Into<String>) -> Self {
        self.thought_deltas.push(text.into());
        self
    }

    #[must_use]
    pub fn with_tool_call(
        mut self,
        call_id: impl Into<String>,
        tool_name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Self {
        self.tool_calls
            .push(CoProducerToolCall::new(call_id, tool_name, arguments));
        self
    }

    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text_deltas.push(text.into());
        self
    }
}

/// Completed round record in the multi-turn conversation trajectory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoProducerRoundRecord {
    pub round_index: usize,
    pub thought_deltas: Vec<String>,
    pub tool_feedback: Vec<ToolCallTurnFeedback>,
    pub text_deltas: Vec<String>,
}

/// Context passed to [`CoProducerChatClient::next_turn_step`] on each round of the tool loop.
#[derive(Debug, Clone)]
pub struct CoProducerTurnRequest {
    pub turn_id: String,
    pub round_index: usize,
    pub system_prompt: String,
    pub user_prompt: String,
    pub workspace_rev: u64,
    pub tool_definitions: Vec<ToolDefinition>,
    pub history: Vec<CoProducerRoundRecord>,
    pub latest_tool_feedback: Vec<ToolCallTurnFeedback>,
    pub prior_turns: Vec<CoProducerConversationTurn>,
}

/// Multi-turn model client trait for [`StreamingCoProducerSession`].
///
/// Connects either a live `agy-bridge` endpoint or a deterministic multi-turn test provider
/// to real `#[llm_tool]` execution via [`create_workspace_tool_registry_for_session`].
pub trait CoProducerChatClient {
    /// Generates the next model step given the current conversation history and
    /// any tool call results or compiler diagnostic rejections from the previous round.
    ///
    /// # Errors
    ///
    /// Returns an error description if the model request fails.
    fn next_turn_step(
        &mut self,
        request: &CoProducerTurnRequest,
    ) -> Result<CoProducerModelTurn, String>;
}

impl<F> CoProducerChatClient for F
where
    F: FnMut(&CoProducerTurnRequest) -> Result<CoProducerModelTurn, String>,
{
    fn next_turn_step(
        &mut self,
        request: &CoProducerTurnRequest,
    ) -> Result<CoProducerModelTurn, String> {
        self(request)
    }
}

/// Summary returned when [`StreamingCoProducerSession`] completes a multi-turn prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamingTurnSummary {
    pub turn_id: String,
    pub rounds_executed: usize,
    pub tool_calls_count: usize,
    pub final_reply: String,
    pub proposed_patches: Vec<ProposedAgentPatch>,
    pub events: Vec<AgentStreamEvent>,
}

struct TurnStaticContext<'a> {
    turn_id: &'a str,
    system_prompt: &'a str,
    user_prompt: &'a str,
    tool_definitions: &'a [ToolDefinition],
}

/// Multi-turn streaming Co-Producer session connecting a [`CoProducerChatClient`] with
/// an isolated [`WorkspaceToolSessionHandle`] and [`create_workspace_tool_registry_for_session`] (`M7.2` / `M7.3`).
pub struct StreamingCoProducerSession {
    workspace: StudioWorkspaceState,
    session: WorkspaceToolSessionHandle,
    registry: Arc<ToolRegistry>,
    task_mode: AgentTaskMode,
    max_rounds: usize,
    conversation_turns: Vec<CoProducerConversationTurn>,
    cancel_token: Arc<AtomicBool>,
}

impl core::fmt::Debug for StreamingCoProducerSession {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StreamingCoProducerSession")
            .field("workspace_rev", &self.workspace.rev)
            .field("files_count", &self.workspace.files.len())
            .field("task_mode", &self.task_mode)
            .field("max_rounds", &self.max_rounds)
            .field("conversation_turns", &self.conversation_turns.len())
            .finish_non_exhaustive()
    }
}

impl StreamingCoProducerSession {
    /// Creates a new streaming Co-Producer session backed by `workspace` and
    /// an isolated [`WorkspaceToolSessionHandle`].
    #[must_use]
    pub fn new(workspace: StudioWorkspaceState) -> Self {
        let session = WorkspaceToolSessionHandle::new(workspace.clone());
        let registry = Arc::new(create_workspace_tool_registry_for_session(session.clone()));
        Self {
            workspace,
            session,
            registry,
            task_mode: AgentTaskMode::Compose,
            max_rounds: DEFAULT_MAX_AGENT_ROUNDS,
            conversation_turns: Vec::new(),
            cancel_token: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Creates a streaming Co-Producer session initialized from [`get_active_workspace_state`].
    #[must_use]
    pub fn from_active_workspace() -> Self {
        Self::new(get_active_workspace_state())
    }

    /// Sets the [`AgentTaskMode`] used to render `prompts/coproducer_system.tmpl.md`.
    #[must_use]
    pub const fn with_task_mode(mut self, task_mode: AgentTaskMode) -> Self {
        self.task_mode = task_mode;
        self
    }

    /// Sets the maximum number of multi-turn tool rounds before aborting with [`AgentStreamEvent::TurnError`].
    #[must_use]
    pub fn with_max_rounds(mut self, max_rounds: usize) -> Self {
        self.max_rounds = max_rounds.max(1);
        self
    }

    /// Attaches a shared cancellation flag for aborting an in-flight turn mid-stream.
    #[must_use]
    pub fn with_cancel_token(mut self, token: Arc<AtomicBool>) -> Self {
        self.cancel_token = token;
        self
    }

    /// Returns a clone of the session's shared cancellation flag.
    #[must_use]
    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel_token)
    }

    /// Signals cancellation of the active turn on this session.
    pub fn cancel(&self) {
        self.cancel_token.store(true, Ordering::SeqCst);
    }

    /// Returns all completed user/assistant turns accumulated across prompts in this session.
    #[must_use]
    pub fn conversation_turns(&self) -> &[CoProducerConversationTurn] {
        &self.conversation_turns
    }

    /// Clears accumulated conversation turn history on this session.
    pub fn clear_conversation_turns(&mut self) {
        self.conversation_turns.clear();
    }

    /// Returns a reference to the session's current [`StudioWorkspaceState`].
    #[must_use]
    pub const fn workspace(&self) -> &StudioWorkspaceState {
        &self.workspace
    }

    /// Returns the isolated [`WorkspaceToolSessionHandle`] bound to this session.
    #[must_use]
    pub fn session_handle(&self) -> WorkspaceToolSessionHandle {
        self.session.clone()
    }

    /// Consumes the session and returns its [`StudioWorkspaceState`].
    #[must_use]
    pub fn into_workspace(self) -> StudioWorkspaceState {
        self.workspace
    }

    fn render_system_prompt(&self) -> Result<String, String> {
        let arr_summary = self.workspace.get_arrangement_and_mix_summary();
        let main_code = self
            .workspace
            .files
            .get("main.tona")
            .map_or("", String::as_str);
        render_root_coproducer_system_prompt(
            arr_summary.bpm,
            &arr_summary.root,
            &arr_summary.scale,
            self.task_mode,
            main_code,
        )
    }

    async fn dispatch_single_tool_call(
        &mut self,
        call: &CoProducerToolCall,
        call_id: &str,
        tool_ctx: &ToolContext,
        proposed_patches: &mut Vec<ProposedAgentPatch>,
        emit: &mut impl FnMut(AgentStreamEvent),
    ) -> Result<ToolCallTurnFeedback, String> {
        let arguments_json = serde_json::to_string(&call.arguments).map_err(|e| {
            format!(
                "Failed to serialize tool arguments for '{}': {e}",
                call.tool_name
            )
        })?;

        emit(AgentStreamEvent::ToolCallStarted {
            call_id: call_id.to_string(),
            tool_name: call.tool_name.clone(),
            arguments_json: arguments_json.clone(),
        });

        self.session.set_workspace(self.workspace.clone());
        let dispatch_res = self
            .registry
            .dispatch(&call.tool_name, call.arguments.clone(), tool_ctx)
            .await;
        self.workspace = self.session.workspace();

        match dispatch_res {
            Ok(output) => {
                let result_json = output.into_content();
                emit(AgentStreamEvent::ToolCallCompleted {
                    call_id: call_id.to_string(),
                    tool_name: call.tool_name.clone(),
                    result_json: result_json.clone(),
                    is_error: false,
                });

                if call.tool_name == "propose_workspace_edit" {
                    let patch: ProposedAgentPatch =
                        serde_json::from_str(&result_json).map_err(|e| {
                            format!(
                                "Failed to decode ProposedAgentPatch from propose_workspace_edit: {e}"
                            )
                        })?;
                    proposed_patches.push(patch.clone());
                    emit(AgentStreamEvent::ProposedPatchReady { patch });
                }

                Ok(ToolCallTurnFeedback {
                    call_id: call_id.to_string(),
                    tool_name: call.tool_name.clone(),
                    arguments_json,
                    result_json,
                    is_error: false,
                })
            }
            Err(tool_err) => {
                let result_json = tool_err.message;
                emit(AgentStreamEvent::ToolCallCompleted {
                    call_id: call_id.to_string(),
                    tool_name: call.tool_name.clone(),
                    result_json: result_json.clone(),
                    is_error: true,
                });
                Ok(ToolCallTurnFeedback {
                    call_id: call_id.to_string(),
                    tool_name: call.tool_name.clone(),
                    arguments_json,
                    result_json,
                    is_error: true,
                })
            }
        }
    }

    async fn execute_round_tool_calls(
        &mut self,
        turn_id: &str,
        round_index: usize,
        tool_calls: &[CoProducerToolCall],
        tool_ctx: &ToolContext,
        proposed_patches: &mut Vec<ProposedAgentPatch>,
        emit: &mut impl FnMut(AgentStreamEvent),
    ) -> Result<Vec<ToolCallTurnFeedback>, String> {
        let mut round_feedback = Vec::with_capacity(tool_calls.len());
        for (idx, call) in tool_calls.iter().enumerate() {
            let call_id = if call.call_id.trim().is_empty() {
                format!("{turn_id}-call-{round_index}-{idx}")
            } else {
                call.call_id.clone()
            };
            let feedback = self
                .dispatch_single_tool_call(call, &call_id, tool_ctx, proposed_patches, emit)
                .await?;
            round_feedback.push(feedback);
        }
        Ok(round_feedback)
    }

    fn append_text_deltas(
        deltas: &[String],
        final_reply: &mut String,
        emit: &mut impl FnMut(AgentStreamEvent),
    ) {
        for text in deltas {
            if !text.is_empty() {
                final_reply.push_str(text);
                emit(AgentStreamEvent::TextDelta { text: text.clone() });
            }
        }
    }

    fn initialize_turn(
        &self,
        turn_id: &str,
    ) -> Result<(String, Vec<ToolDefinition>, ToolContext), String> {
        self.session.reset_trace_and_submission();
        self.session.set_workspace(self.workspace.clone());
        let system_prompt = self.render_system_prompt()?;
        let tool_definitions = self.registry.definitions();
        let tool_ctx = ToolContext::new().with_conversation_id(turn_id.to_string());
        Ok((system_prompt, tool_definitions, tool_ctx))
    }

    fn finish_successful_turn(
        turn_id: String,
        rounds_executed: usize,
        tool_calls_count: usize,
        final_reply: String,
        proposed_patches: Vec<ProposedAgentPatch>,
        mut events: Vec<AgentStreamEvent>,
        on_event: &mut impl FnMut(&AgentStreamEvent),
    ) -> StreamingTurnSummary {
        let event = AgentStreamEvent::TurnComplete {
            turn_id: turn_id.clone(),
            tool_calls_count,
            final_reply: final_reply.clone(),
            proposed_patches: proposed_patches.clone(),
        };
        on_event(&event);
        events.push(event);
        StreamingTurnSummary {
            turn_id,
            rounds_executed,
            tool_calls_count,
            final_reply,
            proposed_patches,
            events,
        }
    }

    fn build_turn_request(
        &self,
        static_ctx: &TurnStaticContext<'_>,
        round_index: usize,
        history: &[CoProducerRoundRecord],
        latest_tool_feedback: &[ToolCallTurnFeedback],
    ) -> CoProducerTurnRequest {
        CoProducerTurnRequest {
            turn_id: static_ctx.turn_id.to_string(),
            round_index,
            system_prompt: static_ctx.system_prompt.to_string(),
            user_prompt: static_ctx.user_prompt.to_string(),
            workspace_rev: self.workspace.rev,
            tool_definitions: static_ctx.tool_definitions.to_vec(),
            history: history.to_vec(),
            latest_tool_feedback: latest_tool_feedback.to_vec(),
            prior_turns: self.conversation_turns.clone(),
        }
    }

    /// Executes a multi-turn streaming session asynchronously, dispatching every tool call
    /// through the session's isolated [`ToolRegistry`] and streaming [`AgentStreamEvent`]s to `on_event`.
    ///
    /// # Errors
    ///
    /// Returns an error if system prompt rendering fails, the session is cancelled, the model client fails,
    /// or the session exceeds `max_rounds` without completing.
    pub async fn run_turn_async<C, F>(
        &mut self,
        turn_id: impl Into<String>,
        user_prompt: impl Into<String>,
        client: &mut C,
        mut on_event: F,
    ) -> Result<StreamingTurnSummary, String>
    where
        C: CoProducerChatClient,
        F: FnMut(&AgentStreamEvent),
    {
        let turn_id = turn_id.into();
        let user_prompt = user_prompt.into();
        let (system_prompt, tool_definitions, tool_ctx) = self.initialize_turn(&turn_id)?;
        let static_ctx = TurnStaticContext {
            turn_id: &turn_id,
            system_prompt: &system_prompt,
            user_prompt: &user_prompt,
            tool_definitions: &tool_definitions,
        };

        let mut events = Vec::new();
        let mut history = Vec::new();
        let mut latest_tool_feedback = Vec::new();
        let mut proposed_patches = Vec::new();
        let mut final_reply = String::new();
        let mut tool_calls_count: usize = 0;

        let mut emit = |ev: AgentStreamEvent| {
            on_event(&ev);
            events.push(ev);
        };

        for round_index in 0..self.max_rounds {
            if self.cancel_token.load(Ordering::SeqCst) {
                let msg = String::from("Cancelled by user");
                emit(AgentStreamEvent::TurnError {
                    message: msg.clone(),
                });
                sync_thread_workspace_session(&self.session);
                return Err(msg);
            }
            let req =
                self.build_turn_request(&static_ctx, round_index, &history, &latest_tool_feedback);

            let step = match client.next_turn_step(&req) {
                Ok(s) => s,
                Err(err) => {
                    emit(AgentStreamEvent::TurnError {
                        message: err.clone(),
                    });
                    sync_thread_workspace_session(&self.session);
                    return Err(err);
                }
            };
            if self.cancel_token.load(Ordering::SeqCst) {
                let msg = String::from("Cancelled by user");
                emit(AgentStreamEvent::TurnError {
                    message: msg.clone(),
                });
                sync_thread_workspace_session(&self.session);
                return Err(msg);
            }

            for thought in &step.thought_deltas {
                if !thought.is_empty() {
                    emit(AgentStreamEvent::ThoughtDelta {
                        text: thought.clone(),
                    });
                }
            }

            if !step.tool_calls.is_empty() {
                let round_feedback = self
                    .execute_round_tool_calls(
                        &turn_id,
                        round_index,
                        &step.tool_calls,
                        &tool_ctx,
                        &mut proposed_patches,
                        &mut emit,
                    )
                    .await?;
                tool_calls_count += step.tool_calls.len();
                Self::append_text_deltas(&step.text_deltas, &mut final_reply, &mut emit);

                history.push(CoProducerRoundRecord {
                    round_index,
                    thought_deltas: step.thought_deltas,
                    tool_feedback: round_feedback.clone(),
                    text_deltas: step.text_deltas,
                });
                latest_tool_feedback = round_feedback;
                continue;
            }

            Self::append_text_deltas(&step.text_deltas, &mut final_reply, &mut emit);
            sync_thread_workspace_session(&self.session);
            self.conversation_turns.push(CoProducerConversationTurn {
                turn_id: turn_id.clone(),
                user_prompt,
                assistant_reply: final_reply.clone(),
                context_clip_id: None,
            });

            return Ok(Self::finish_successful_turn(
                turn_id,
                round_index + 1,
                tool_calls_count,
                final_reply,
                proposed_patches,
                events,
                &mut on_event,
            ));
        }

        let err_msg = format!(
            "Multi-turn co-producer session exceeded max_rounds ({}) on turn '{turn_id}'",
            self.max_rounds
        );
        emit(AgentStreamEvent::TurnError {
            message: err_msg.clone(),
        });
        sync_thread_workspace_session(&self.session);
        Err(err_msg)
    }

    /// Synchronous entry point for [`Self::run_turn_async`].
    ///
    /// # Errors
    ///
    /// Returns an error if the tokio runtime cannot be initialized or [`Self::run_turn_async`] fails.
    pub fn run_turn<C, F>(
        &mut self,
        turn_id: impl Into<String>,
        user_prompt: impl Into<String>,
        client: &mut C,
        on_event: F,
    ) -> Result<StreamingTurnSummary, String>
    where
        C: CoProducerChatClient,
        F: FnMut(&AgentStreamEvent),
    {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("Failed to build tokio runtime for streaming session: {e}"))?;
        rt.block_on(self.run_turn_async(turn_id, user_prompt, client, on_event))
    }
}

/// Runs a multi-turn streaming Co-Producer session against `workspace` using an isolated
/// [`WorkspaceToolSessionHandle`], streaming [`AgentStreamEvent`]s to `on_event`.
///
/// # Errors
///
/// Returns an error if the model client fails or the session exceeds maximum rounds.
pub fn run_streaming_coproducer_session<C, F>(
    workspace: &mut StudioWorkspaceState,
    turn_id: impl Into<String>,
    user_prompt: impl Into<String>,
    client: &mut C,
    on_event: F,
) -> Result<StreamingTurnSummary, String>
where
    C: CoProducerChatClient,
    F: FnMut(&AgentStreamEvent),
{
    let mut session = StreamingCoProducerSession::new(workspace.clone());
    let summary = session.run_turn(turn_id, user_prompt, client, on_event)?;
    *workspace = session.into_workspace();
    Ok(summary)
}

fn process_agy_bridge_event(
    resp_ev: ResponseEvent,
    turn_id: &str,
    tool_calls_count: &mut usize,
    final_reply: &mut String,
    proposed_patches: &mut Vec<ProposedAgentPatch>,
    unhandled_stream_error: &mut Option<String>,
    emit: &mut impl FnMut(AgentStreamEvent),
) {
    match resp_ev {
        ResponseEvent::ThoughtChunk(text) => {
            if !text.is_empty() {
                emit(AgentStreamEvent::ThoughtDelta { text });
            }
        }
        ResponseEvent::TextChunk(text) => {
            if !text.is_empty() {
                final_reply.push_str(&text);
                emit(AgentStreamEvent::TextDelta { text });
            }
        }
        ResponseEvent::ToolCall(tc) => {
            *tool_calls_count += 1;
            let call_id = tc
                .id
                .unwrap_or_else(|| format!("{turn_id}-call-{tool_calls_count}"));
            let arguments_json = serde_json::to_string(&tc.args)
                .unwrap_or_else(|e| format!("{{\"serialization_error\":\"{e}\"}}"));
            emit(AgentStreamEvent::ToolCallStarted {
                call_id,
                tool_name: tc.name,
                arguments_json,
            });
        }
        ResponseEvent::ToolResult(tr) => {
            let call_id = tr
                .id
                .unwrap_or_else(|| format!("{turn_id}-call-{tool_calls_count}"));
            let (result_json, is_error) = if let Some(err_msg) = tr.error {
                (err_msg, true)
            } else if let Some(s) = tr.result.as_str() {
                (s.to_string(), false)
            } else {
                (
                    serde_json::to_string(&tr.result)
                        .unwrap_or_else(|e| format!("{{\"serialization_error\":\"{e}\"}}")),
                    false,
                )
            };
            emit(AgentStreamEvent::ToolCallCompleted {
                call_id,
                tool_name: tr.name.clone(),
                result_json: result_json.clone(),
                is_error,
            });
            if !is_error && tr.name == "propose_workspace_edit" {
                match serde_json::from_str::<ProposedAgentPatch>(&result_json) {
                    Ok(patch) => {
                        proposed_patches.push(patch.clone());
                        emit(AgentStreamEvent::ProposedPatchReady { patch });
                    }
                    Err(err) => {
                        tracing::debug!(
                            error = %err,
                            "propose_workspace_edit result was not a ProposedAgentPatch"
                        );
                    }
                }
            }
        }
        other => {
            tracing::warn!(
                turn_id = %turn_id,
                event = ?other,
                "Unhandled or error ResponseEvent received in Co-Producer stream"
            );
            if unhandled_stream_error.is_none() {
                *unhandled_stream_error = Some(format!("Stream event error: {other:?}"));
            }
        }
    }
}

/// Drains an `agy_bridge::ChatResponseHandle` event stream and translates every
/// [`ResponseEvent`] (`ThoughtChunk`, `TextChunk`, `ToolCall`, `ToolResult`) into
/// [`AgentStreamEvent`]s in real time.
///
/// # Errors
///
/// Returns an error if the response event stream is already taken, the upstream stream
/// reports an error without committed patches, or a patch payload cannot be decoded.
pub async fn stream_agy_bridge_response_handle<F>(
    turn_id: impl Into<String>,
    mut handle: ChatResponseHandle,
    mut on_event: F,
) -> Result<StreamingTurnSummary, String>
where
    F: FnMut(&AgentStreamEvent),
{
    let turn_id = turn_id.into();
    let Some(mut event_rx) = handle.take_event_stream() else {
        let msg = "ChatResponseHandle event stream was already taken".to_string();
        let err_ev = AgentStreamEvent::TurnError {
            message: msg.clone(),
        };
        on_event(&err_ev);
        return Err(msg);
    };

    let mut events = Vec::new();
    let mut final_reply = String::new();
    let mut proposed_patches = Vec::new();
    let mut tool_calls_count: usize = 0;
    let mut unhandled_stream_error: Option<String> = None;

    let mut emit = |ev: AgentStreamEvent| {
        on_event(&ev);
        events.push(ev);
    };

    let shared_state = handle.shared_state();
    while let Some(resp_ev) = event_rx.recv().await {
        process_agy_bridge_event(
            resp_ev,
            &turn_id,
            &mut tool_calls_count,
            &mut final_reply,
            &mut proposed_patches,
            &mut unhandled_stream_error,
            &mut emit,
        );
    }

    let stream_err_opt = match drain_agy_bridge_handle_error(handle, &shared_state).await {
        Ok(()) => unhandled_stream_error,
        Err(stream_err) => Some(stream_err),
    };
    if let Some(err_msg) = stream_err_opt
        && proposed_patches.is_empty()
    {
        tracing::warn!(
            turn_id = %turn_id,
            error = %err_msg,
            "Co-Producer agy_bridge response stream terminated with error"
        );
        emit(AgentStreamEvent::TurnError {
            message: err_msg.clone(),
        });
        return Err(err_msg);
    }
    emit(AgentStreamEvent::TurnComplete {
        turn_id: turn_id.clone(),
        tool_calls_count,
        final_reply: final_reply.clone(),
        proposed_patches: proposed_patches.clone(),
    });

    Ok(StreamingTurnSummary {
        turn_id,
        rounds_executed: tool_calls_count + 1,
        tool_calls_count,
        final_reply,
        proposed_patches,
        events,
    })
}

async fn drain_agy_bridge_handle_error(
    handle: ChatResponseHandle,
    shared_state: &std::sync::Arc<std::sync::Mutex<agy_bridge::streaming::ChatResponseSharedState>>,
) -> Result<(), String> {
    if let Err(stream_err) = handle.resolve().await {
        return Err(format!("agy-bridge stream error: {stream_err}"));
    }
    let state_err = match shared_state.lock() {
        Ok(state) => state
            .last_stream_error
            .as_ref()
            .map(|e| format!("agy-bridge stream error: {e}"))
            .or_else(|| {
                state
                    .turn_failed
                    .then(|| String::from("agy-bridge stream turn failed"))
            }),
        Err(poisoned) => {
            let state = poisoned.into_inner();
            state
                .last_stream_error
                .as_ref()
                .map(|e| format!("agy-bridge stream error: {e}"))
                .or_else(|| {
                    state
                        .turn_failed
                        .then(|| String::from("agy-bridge stream turn failed"))
                })
        }
    };
    if let Some(err) = state_err {
        return Err(err);
    }
    Ok(())
}

impl StreamingCoProducerSession {
    /// Streams an [`agy_bridge::ChatResponseHandle`] with cancellation support, returning `Err`
    /// on upstream stream failures when zero patches succeeded so backup models can retry cleanly.
    ///
    /// # Errors
    ///
    /// Returns an error if cancelled, the stream was already taken, or an upstream stream error occurs.
    pub async fn stream_handle_cancellable<F>(
        turn_id: &str,
        mut handle: ChatResponseHandle,
        cancel_flag: &AtomicBool,
        cancel_notify: &tokio::sync::Notify,
        on_event: &mut F,
    ) -> Result<StreamingTurnSummary, String>
    where
        F: FnMut(&AgentStreamEvent),
    {
        let Some(mut event_rx) = handle.take_event_stream() else {
            let msg = String::from("ChatResponseHandle event stream was already taken");
            on_event(&AgentStreamEvent::TurnError {
                message: msg.clone(),
            });
            return Err(msg);
        };
        let (mut events, mut final_reply, mut proposed_patches, mut tool_calls_count) =
            (Vec::new(), String::new(), Vec::new(), 0usize);
        let mut unhandled_stream_error: Option<String> = None;
        let mut emit = |ev: AgentStreamEvent| {
            on_event(&ev);
            events.push(ev);
        };
        let shared_state = handle.shared_state();
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                return Err(String::from("Cancelled by user"));
            }
            let next_ev = tokio::select! {
                biased;
                () = cancel_notify.notified() => return Err(String::from("Cancelled by user")),
                maybe_ev = event_rx.recv() => maybe_ev,
            };
            let Some(resp_ev) = next_ev else {
                break;
            };
            process_agy_bridge_event(
                resp_ev,
                turn_id,
                &mut tool_calls_count,
                &mut final_reply,
                &mut proposed_patches,
                &mut unhandled_stream_error,
                &mut emit,
            );
        }
        let stream_err_opt = match drain_agy_bridge_handle_error(handle, &shared_state).await {
            Ok(()) => unhandled_stream_error,
            Err(stream_err) => Some(stream_err),
        };
        if let Some(err_msg) = stream_err_opt
            && proposed_patches.is_empty()
        {
            tracing::warn!(
                turn_id = %turn_id,
                error = %err_msg,
                "Co-Producer live stream failed; returning Err for backup model fallback"
            );
            return Err(err_msg);
        }
        emit(AgentStreamEvent::TurnComplete {
            turn_id: turn_id.to_string(),
            tool_calls_count,
            final_reply: final_reply.clone(),
            proposed_patches: proposed_patches.clone(),
        });
        Ok(StreamingTurnSummary {
            turn_id: turn_id.to_string(),
            rounds_executed: tool_calls_count + 1,
            tool_calls_count,
            final_reply,
            proposed_patches,
            events,
        })
    }

    /// Cancels an active live Co-Producer turn matching `session_id` and/or `request_id`.
    #[must_use]
    pub fn cancel_live_session(session_id: Option<&str>, request_id: Option<&str>) -> bool {
        crate::agent_tools::cancel_live_session_inner(session_id, request_id)
    }

    /// Returns persisted multi-turn conversation history for `session_id`.
    #[must_use]
    pub fn live_session_history(session_id: &str) -> Vec<CoProducerConversationTurn> {
        crate::agent_tools::live_session_history_inner(session_id)
    }

    /// Clears persisted conversation history and drops any cached `Agent` for `session_id`.
    pub fn clear_live_session(session_id: &str) {
        crate::agent_tools::clear_live_session_inner(session_id);
    }

    /// Runs a live `agy-bridge` Co-Producer turn honoring `endpoint_url`, `model`,
    /// `context_clip_id`, persistent `session_id` conversation history, and cancellation (`M37.1b`).
    ///
    /// # Errors
    /// Returns an error if no endpoint/model is configured, the session is cancelled, or the turn fails.
    pub fn run_live_with_config<F>(
        workspace: &mut StudioWorkspaceState,
        turn_id: impl Into<String>,
        user_prompt: &str,
        config: &CoProducerRunConfig,
        on_event: F,
    ) -> Result<StreamingTurnSummary, String>
    where
        F: FnMut(&AgentStreamEvent),
    {
        crate::agent_tools::run_live_session_with_config_inner(
            workspace,
            turn_id.into(),
            user_prompt,
            config,
            on_event,
        )
    }
}

/// Connects a live `agy-bridge` HTTP endpoint to [`create_workspace_tool_registry_for_session`] against
/// `workspace` and streams [`AgentStreamEvent`]s over `on_event`.
///
/// # Errors
///
/// Returns an error if no `agy-bridge` models are reachable or the live session fails.
pub fn run_live_agy_bridge_streaming_session<F>(
    workspace: &mut StudioWorkspaceState,
    turn_id: impl Into<String>,
    user_prompt: &str,
    task_mode: AgentTaskMode,
    on_event: F,
) -> Result<StreamingTurnSummary, String>
where
    F: FnMut(&AgentStreamEvent),
{
    let cfg = CoProducerRunConfig {
        task_mode: Some(task_mode),
        ..Default::default()
    };
    StreamingCoProducerSession::run_live_with_config(
        workspace,
        turn_id,
        user_prompt,
        &cfg,
        on_event,
    )
}
