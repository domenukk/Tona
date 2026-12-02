//! Integration tests for `M7.3` (`crates/tonalang/src/agent_streaming.rs` multi-turn streaming session
//! and production wiring in `agent_tools_exec.rs`, `ffi_workspace_ext.rs`, and `tona_server.rs`).

use std::sync::Mutex;

use agy_bridge::{
    ResponseEvent,
    streaming::{ToolCallEvent, channel},
    types::ToolResult,
};
use serde_json::Value;
use tonalang::{
    agent_bootstrap::{
        AgentStreamEvent, AgentStreamFrame, CoProducerChatClient, CoProducerModelTurn,
        CoProducerToolCall, CoProducerTurnRequest, DEFAULT_LIVE_STREAM_TIMEOUT_SECS,
        DEFAULT_MAX_AGENT_ROUNDS, StreamingCoProducerSession, StreamingTurnSummary,
        ToolCallTurnFeedback, run_live_agy_bridge_streaming_session,
        run_streaming_coproducer_session, stream_agy_bridge_response_handle,
    },
    agent_tools::{
        ArrangementAndMixSummary, ModuleRegistryQueryReport, ProposedAgentPatch,
        ProposedEditRejection, StudioWorkspaceState, WorkspaceFileListReport,
        WorkspaceFileReadReport, execute_developer_agent_streaming, get_session_tool_trace,
        get_staged_workspace_patches, reset_agent_session, set_active_workspace_state,
    },
    collab::{
        CollabServerEvent, CollabSessionManager, ProtocolServerEnvelope, SessionStorageBackend,
    },
    prompts::AgentTaskMode,
    types::constants::SEVERITY_ERROR,
};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn sample_multi_track_workspace() -> StudioWorkspaceState {
    let main_vs = "\
use \"tracks/kick.tona\"
use \"tracks/bass.tona\"

bpm: 126
root: C2
scale: #minor

#intro 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
}

#drop 4bars {
    kick [X _ X _  X _ X _  X _ X _  X _ X _]
    bass [C2 G2 _ Bb1  C2 G2 _ Bb1]
}

song {
    #intro
    #drop x2
}

mix {
    kick -1.5db pan: 0
    bass -3db   pan: -0.1
}

live {
    #intro then #drop
    #drop x2 then #intro
}
";
    let kick_vs = "\
kick = Drum(#kick).lpf(cutoff: 3.2khz).compress(ratio: 3.5)
";
    let bass_vs = "\
bass = Saw().lpf(cutoff: 780hz, res: 0.42).reverb(room: 0.25, mix: 0.15)
";

    StudioWorkspaceState::new(main_vs, 7)
        .with_file("tracks/kick.tona", kick_vs)
        .with_file("tracks/bass.tona", bass_vs)
}

fn sample_proposed_patch() -> ProposedAgentPatch {
    ProposedAgentPatch {
        path: "tracks/bass.tona".to_string(),
        base_rev: 7,
        start_line: 1,
        end_line: 1,
        explanation: "Add warm low-pass filter".to_string(),
        original_source: "bass = Saw()\n".to_string(),
        formatted_source: "bass = Saw().lpf(cutoff: 350hz)\n".to_string(),
        unified_diff: r#"--- a/tracks/bass.tona
+++ b/tracks/bass.tona
@@ -1 +1 @@
-bass = Saw()
+bass = Saw().lpf(cutoff: 350hz)
"#
        .to_string(),
        peak_dbfs: -6.2,
        lufs: -14.1,
        event_count: 8,
        diagnostics: Vec::new(),
    }
}

#[test]
fn test_m73_agent_stream_event_wire_format_and_server_envelope_parity() {
    let patch = sample_proposed_patch();
    let events = [
        AgentStreamEvent::ThoughtDelta {
            text: "Analyzing drop frequency topology...".to_string(),
        },
        AgentStreamEvent::TextDelta {
            text: "Sculpting warm sub bass patch.".to_string(),
        },
        AgentStreamEvent::ToolCallStarted {
            call_id: "call-001".to_string(),
            tool_name: "query_module_registry".to_string(),
            arguments_json: r#"{"category":"Filter","query":"ladder"}"#.to_string(),
        },
        AgentStreamEvent::ToolCallCompleted {
            call_id: "call-001".to_string(),
            tool_name: "query_module_registry".to_string(),
            result_json: r#"{"matches":[]}"#.to_string(),
            is_error: false,
        },
        AgentStreamEvent::ProposedPatchReady {
            patch: patch.clone(),
        },
        AgentStreamEvent::TurnComplete {
            turn_id: "turn-777".to_string(),
            tool_calls_count: 3,
            final_reply: "Warm sub bass patch ready.".to_string(),
            proposed_patches: vec![patch],
        },
        AgentStreamEvent::TurnError {
            message: "Exceeded max multi-turn rounds".to_string(),
        },
    ];

    for (idx, event) in events.iter().enumerate() {
        let req_id = format!("req-{idx}");
        let is_done = event.is_done();
        let expected_done = matches!(
            event,
            AgentStreamEvent::TurnComplete { .. } | AgentStreamEvent::TurnError { .. }
        );
        assert_eq!(is_done, expected_done);

        let err_opt = event.error_message();
        if let AgentStreamEvent::TurnError { message } = event {
            assert_eq!(err_opt, Some(message.as_str()));
        } else {
            assert!(err_opt.is_none());
        }

        let frame: AgentStreamFrame = event
            .to_server_envelope_frame(&req_id)
            .expect("serialization to AgentStreamFrame should succeed");
        assert_eq!(frame.request_id, req_id);
        assert_eq!(frame.is_done, expected_done);
        assert_eq!(frame.error.as_deref(), err_opt);

        let proto_env = event
            .to_protocol_server_envelope(&req_id)
            .expect("conversion to ProtocolServerEnvelope::AgentStream should succeed");
        assert!(matches!(
            proto_env,
            ProtocolServerEnvelope::AgentStream {
                ref request_id,
                is_done: done_flag,
                ..
            } if request_id == &req_id && done_flag == expected_done
        ));

        let roundtrip = AgentStreamEvent::from_server_envelope_chunk(&frame.chunk)
            .expect("deserialization from chunk should succeed");
        assert_eq!(&roundtrip, event);

        let json_envelope = event
            .to_server_envelope_json(&req_id)
            .expect("serialization to ServerEnvelope JSON should succeed");
        let val: Value = serde_json::from_str(&json_envelope).expect("valid JSON envelope");
        let stream_obj = val
            .get("agent_stream")
            .expect("envelope key 'agent_stream'");
        assert_eq!(
            stream_obj.get("request_id").and_then(Value::as_str),
            Some(req_id.as_str())
        );
        assert_eq!(
            stream_obj.get("is_done").and_then(Value::as_bool),
            Some(expected_done)
        );
    }

    assert!(AgentStreamEvent::from_server_envelope_chunk("not-json").is_err());
}

struct SequentialSubBassClient {
    step_count: usize,
}

impl SequentialSubBassClient {
    const fn new() -> Self {
        Self { step_count: 0 }
    }

    fn step_0(request: &CoProducerTurnRequest) -> CoProducerModelTurn {
        assert_eq!(request.round_index, 0);
        assert!(request.latest_tool_feedback.is_empty(), "expected empty");
        assert!(request.system_prompt.contains("126"));
        assert!(request.system_prompt.contains("minor"));
        assert_eq!(
            request.user_prompt,
            "Add a warm sub bass playing root notes in #drop and sidechain it to kick"
        );
        assert!(
            request
                .tool_definitions
                .iter()
                .any(|t| t.name == "get_arrangement_and_mix_summary")
        );

        CoProducerModelTurn::new()
            .with_thought("Inspecting arrangement and mix summary to identify existing tracks and drop section.")
            .with_tool_call(
                "call-step-0",
                "get_arrangement_and_mix_summary",
                serde_json::json!({}),
            )
    }

    fn step_1(request: &CoProducerTurnRequest) -> CoProducerModelTurn {
        assert_eq!(request.round_index, 1);
        assert_eq!(request.latest_tool_feedback.len(), 1);
        let fb: &ToolCallTurnFeedback = &request.latest_tool_feedback[0];
        assert_eq!(fb.tool_name, "get_arrangement_and_mix_summary");
        assert!(!fb.is_error);

        let summary: ArrangementAndMixSummary =
            serde_json::from_str(&fb.result_json).expect("valid summary JSON");
        assert!((summary.bpm - 126.0).abs() < 1e-6);
        assert!(summary.tracks.iter().any(|t| t.track_id == "kick"));
        assert!(summary.tracks.iter().any(|t| t.track_id == "bass"));

        CoProducerModelTurn::new()
            .with_thought("Querying module registry for ladder filter and sidechain compressor.")
            .with_tool_call(
                "call-step-1",
                "query_module_registry",
                serde_json::json!({ "category": "Filter", "query": "ladder" }),
            )
    }

    fn step_2(request: &CoProducerTurnRequest) -> CoProducerModelTurn {
        assert_eq!(request.round_index, 2);
        assert_eq!(request.latest_tool_feedback.len(), 1);
        let fb: &ToolCallTurnFeedback = &request.latest_tool_feedback[0];
        assert_eq!(fb.tool_name, "query_module_registry");
        assert!(!fb.is_error);

        let report: ModuleRegistryQueryReport =
            serde_json::from_str(&fb.result_json).expect("valid query report JSON");
        assert!(
            report
                .matches
                .iter()
                .any(|m| m.constructor.to_ascii_lowercase().contains("ladder"))
        );

        let drop_with_sub = "\
sub = Sine().lpf(cutoff: 350hz, res: 0.35).sidechain(kick, ratio: 4.0)

#drop 4bars {
    kick [X _ X _  X _ X _  X _ X _  X _ X _]
    bass [C2 G2 _ Bb1  C2 G2 _ Bb1]
    sub  [C1 _ C1 _  C1 _ C1 _]
}";
        CoProducerModelTurn::new()
            .with_thought("Proposing workspace edit on main.tona to add warm sub bass in #drop sidechained to kick.")
            .with_tool_call(
                "call-step-2",
                "propose_workspace_edit",
                serde_json::json!({
                    "path": "main.tona",
                    "base_rev": request.workspace_rev,
                    "start_line": 13,
                    "end_line": 16,
                    "replacement": drop_with_sub,
                    "explanation": "Add warm sub bass playing root notes in #drop and sidechain it to kick"
                }),
            )
    }

    fn step_3(request: &CoProducerTurnRequest) -> CoProducerModelTurn {
        assert_eq!(request.round_index, 3);
        assert_eq!(request.latest_tool_feedback.len(), 1);
        let fb: &ToolCallTurnFeedback = &request.latest_tool_feedback[0];
        assert_eq!(fb.tool_name, "propose_workspace_edit");
        assert!(
            !fb.is_error,
            "propose_workspace_edit failed: {}",
            fb.result_json
        );

        let patch: ProposedAgentPatch =
            serde_json::from_str(&fb.result_json).expect("valid ProposedAgentPatch JSON");
        assert_eq!(patch.path, "main.tona");
        assert!(patch.formatted_source.contains("sub"));
        assert!(patch.formatted_source.contains("#drop"));
        assert!(patch.formatted_source.contains("sidechain(kick"));
        assert!(patch.formatted_source.contains("350hz"));

        CoProducerModelTurn::new().with_text(
            "I have added a warm sub bass with a Ladder filter at 350 Hz playing root notes in #drop and sidechained to kick.",
        )
    }
}

impl CoProducerChatClient for SequentialSubBassClient {
    fn next_turn_step(
        &mut self,
        request: &CoProducerTurnRequest,
    ) -> Result<CoProducerModelTurn, String> {
        let current_step = self.step_count;
        self.step_count += 1;

        match current_step {
            0 => Ok(Self::step_0(request)),
            1 => Ok(Self::step_1(request)),
            2 => Ok(Self::step_2(request)),
            3 => Ok(Self::step_3(request)),
            _ => Err(format!("Unexpected step index {current_step}")),
        }
    }
}

#[test]
fn test_m73_sequential_tool_calling_add_warm_sub_bass_sidechained() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let mut ws = sample_multi_track_workspace();

    let mut client = SequentialSubBassClient::new();
    let mut streamed_events = Vec::new();

    let prompt = "Add a warm sub bass playing root notes in #drop and sidechain it to kick";
    let summary: StreamingTurnSummary =
        run_streaming_coproducer_session(&mut ws, "turn-sub-bass-01", prompt, &mut client, |ev| {
            streamed_events.push(ev.clone());
        })
        .expect("streaming session should complete successfully");

    assert_eq!(summary.turn_id, "turn-sub-bass-01");
    assert_eq!(summary.rounds_executed, 4);
    assert_eq!(summary.tool_calls_count, 3);
    assert_eq!(summary.proposed_patches.len(), 1);
    assert!(summary.final_reply.contains("warm sub bass"));
    assert!(summary.final_reply.contains("350 Hz"));

    let patch = &summary.proposed_patches[0];
    assert_eq!(patch.path, "main.tona");
    assert_eq!(patch.base_rev, 7);
    assert!(patch.formatted_source.contains("sub"));
    assert!(patch.formatted_source.contains("#drop"));
    assert!(patch.formatted_source.contains("sidechain(kick"));
    assert!(patch.formatted_source.contains("350hz"));
    assert!(patch.unified_diff.contains("--- a/main.tona"));
    assert!(patch.unified_diff.contains("+++ b/main.tona"));
    assert!(patch.peak_dbfs > -80.0);
    assert!(patch.event_count > 0);

    assert_eq!(streamed_events.len(), 12);
    assert!(matches!(
        streamed_events[0],
        AgentStreamEvent::ThoughtDelta { .. }
    ));
    assert!(matches!(
        &streamed_events[1],
        AgentStreamEvent::ToolCallStarted { tool_name, .. } if tool_name == "get_arrangement_and_mix_summary"
    ));
    assert!(matches!(
        &streamed_events[2],
        AgentStreamEvent::ToolCallCompleted { tool_name, is_error: false, .. } if tool_name == "get_arrangement_and_mix_summary"
    ));
    assert!(matches!(
        streamed_events[3],
        AgentStreamEvent::ThoughtDelta { .. }
    ));
    assert!(matches!(
        &streamed_events[4],
        AgentStreamEvent::ToolCallStarted { tool_name, .. } if tool_name == "query_module_registry"
    ));
    assert!(matches!(
        &streamed_events[5],
        AgentStreamEvent::ToolCallCompleted { tool_name, is_error: false, .. } if tool_name == "query_module_registry"
    ));
    assert!(matches!(
        streamed_events[6],
        AgentStreamEvent::ThoughtDelta { .. }
    ));
    assert!(matches!(
        &streamed_events[7],
        AgentStreamEvent::ToolCallStarted { tool_name, .. } if tool_name == "propose_workspace_edit"
    ));
    assert!(matches!(
        &streamed_events[8],
        AgentStreamEvent::ToolCallCompleted { tool_name, is_error: false, .. } if tool_name == "propose_workspace_edit"
    ));
    assert!(matches!(
        streamed_events[9],
        AgentStreamEvent::ProposedPatchReady { .. }
    ));
    assert!(matches!(
        streamed_events[10],
        AgentStreamEvent::TextDelta { .. }
    ));
    assert!(matches!(
        streamed_events[11],
        AgentStreamEvent::TurnComplete {
            tool_calls_count: 3,
            ..
        }
    ));

    assert_eq!(get_staged_workspace_patches().len(), 1);
    assert!(get_session_tool_trace().len() >= 3);
}

struct SelfCorrectingClient {
    step_count: usize,
}

impl SelfCorrectingClient {
    const fn new() -> Self {
        Self { step_count: 0 }
    }
}

impl CoProducerChatClient for SelfCorrectingClient {
    fn next_turn_step(
        &mut self,
        request: &CoProducerTurnRequest,
    ) -> Result<CoProducerModelTurn, String> {
        let step = self.step_count;
        self.step_count += 1;

        match step {
            0 => {
                let bad_replacement = "\
#intro 2bars {
    kick.totally_fake_method(\"x _ _ _ x _ _ _\")
    bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
}";
                Ok(CoProducerModelTurn::new()
                    .with_thought("Attempting edit with invalid method call.")
                    .with_tool_call(
                        "call-err-0",
                        "propose_workspace_edit",
                        serde_json::json!({
                            "path": "main.tona",
                            "base_rev": request.workspace_rev,
                            "start_line": 8,
                            "end_line": 11,
                            "replacement": bad_replacement,
                            "explanation": "Initial invalid edit"
                        }),
                    ))
            }
            1 => {
                assert_eq!(request.latest_tool_feedback.len(), 1);
                let fb = &request.latest_tool_feedback[0];
                assert_eq!(fb.tool_name, "propose_workspace_edit");
                assert!(fb.is_error, "Feedback must report is_error == true");

                let rejection: ProposedEditRejection = serde_json::from_str(&fb.result_json)
                    .expect("valid ProposedEditRejection JSON");
                assert_eq!(rejection.path, "main.tona");
                assert!(
                    rejection.diagnostics.iter().any(|d| {
                        d.severity == SEVERITY_ERROR
                            && d.line >= 1
                            && d.column >= 1
                            && d.message.contains("totally_fake_method")
                    }),
                    "Diagnostics must pinpoint totally_fake_method with line/column, got: {:?}",
                    rejection.diagnostics
                );

                let good_replacement = "\
#intro 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ X _]
    bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
}";
                Ok(CoProducerModelTurn::new()
                    .with_thought("Received compiler error diagnostic; correcting syntax to canonical pattern grammar.")
                    .with_tool_call(
                        "call-ok-1",
                        "propose_workspace_edit",
                        serde_json::json!({
                            "path": "main.tona",
                            "base_rev": request.workspace_rev,
                            "start_line": 8,
                            "end_line": 11,
                            "replacement": good_replacement,
                            "explanation": "Self-corrected pattern edit"
                        }),
                    ))
            }
            2 => {
                assert_eq!(request.latest_tool_feedback.len(), 1);
                let fb = &request.latest_tool_feedback[0];
                assert!(
                    !fb.is_error,
                    "Self-corrected edit must succeed: {}",
                    fb.result_json
                );

                Ok(CoProducerModelTurn::new()
                    .with_text("Corrected syntax error and successfully staged patch."))
            }
            _ => Err(format!("Unexpected step index {step}")),
        }
    }
}

#[test]
fn test_m73_diagnostic_self_correction_loop() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let ws = sample_multi_track_workspace();

    let mut session = StreamingCoProducerSession::new(ws);
    let mut client = SelfCorrectingClient::new();
    let mut events = Vec::new();

    let summary = session
        .run_turn(
            "turn-self-correct",
            "Fix the intro beat pattern",
            &mut client,
            |ev| events.push(ev.clone()),
        )
        .expect("self-correction session should succeed");

    assert_eq!(summary.rounds_executed, 3);
    assert_eq!(summary.tool_calls_count, 2);
    assert_eq!(summary.proposed_patches.len(), 1);

    let err_completed = events.iter().find(|e| {
        matches!(
            e,
            AgentStreamEvent::ToolCallCompleted {
                tool_name,
                is_error: true,
                ..
            } if tool_name == "propose_workspace_edit"
        )
    });
    assert!(
        err_completed.is_some(),
        "Expected ToolCallCompleted with is_error=true"
    );

    let ok_completed = events.iter().find(|e| {
        matches!(
            e,
            AgentStreamEvent::ToolCallCompleted {
                tool_name,
                is_error: false,
                ..
            } if tool_name == "propose_workspace_edit"
        )
    });
    assert!(
        ok_completed.is_some(),
        "Expected ToolCallCompleted with is_error=false"
    );

    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentStreamEvent::ProposedPatchReady { .. })),
        "Expected ProposedPatchReady after self-correction"
    );
    assert!(matches!(
        events.last(),
        Some(AgentStreamEvent::TurnComplete { .. })
    ));
}

#[test]
fn test_m73_max_rounds_safety_cutoff() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let ws = sample_multi_track_workspace();

    let mut session = StreamingCoProducerSession::new(ws).with_max_rounds(3);
    let mut events = Vec::new();

    let mut infinite_client =
        |_req: &CoProducerTurnRequest| -> Result<CoProducerModelTurn, String> {
            Ok(CoProducerModelTurn::new()
                .with_thought("Looping endlessly...")
                .with_tool_call(
                    "loop-call",
                    "get_arrangement_and_mix_summary",
                    serde_json::json!({}),
                ))
        };

    let err = session
        .run_turn(
            "turn-infinite",
            "Keep querying",
            &mut infinite_client,
            |ev| events.push(ev.clone()),
        )
        .expect_err("infinite loop must abort with error");

    assert!(err.contains("exceeded max_rounds (3)"));
    assert!(
        events.iter().any(|e| matches!(e, AgentStreamEvent::TurnError { message } if message.contains("exceeded max_rounds"))),
        "Expected TurnError event emitted"
    );
}

#[test]
fn test_m73_chat_client_error_propagation() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let ws = sample_multi_track_workspace();

    let mut session = StreamingCoProducerSession::new(ws);
    let mut events = Vec::new();

    let mut failing_client = |_req: &CoProducerTurnRequest| -> Result<CoProducerModelTurn, String> {
        Err("Upstream Beyond/Gemini proxy rate-limited (HTTP 429)".to_string())
    };

    let err = session
        .run_turn("turn-failing", "Hello", &mut failing_client, |ev| {
            events.push(ev.clone());
        })
        .expect_err("client error must propagate");

    assert!(err.contains("HTTP 429"));
    assert!(
        events.iter().any(
            |e| matches!(e, AgentStreamEvent::TurnError { message } if message.contains("HTTP 429"))
        ),
        "Expected TurnError event emitted with failure message"
    );
}

#[test]
fn test_m73_session_builders_and_active_workspace() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let ws = sample_multi_track_workspace();
    set_active_workspace_state(ws);

    let session = StreamingCoProducerSession::from_active_workspace()
        .with_task_mode(AgentTaskMode::MixMaster)
        .with_max_rounds(5);

    assert_eq!(session.workspace().rev, 7);
    assert_eq!(session.workspace().files.len(), 3);
    assert_eq!(session.session_handle().workspace().rev, 7);

    let extracted_ws = session.into_workspace();
    assert_eq!(extracted_ws.rev, 7);

    let manual_call = CoProducerToolCall::new(
        "call-x",
        "get_arrangement_and_mix_summary",
        serde_json::json!({}),
    );
    assert_eq!(manual_call.call_id, "call-x");
    assert_eq!(manual_call.tool_name, "get_arrangement_and_mix_summary");
    assert_eq!(DEFAULT_MAX_AGENT_ROUNDS, 8);
    assert_eq!(DEFAULT_LIVE_STREAM_TIMEOUT_SECS, 90);
}

#[test]
fn test_m73_list_and_read_workspace_files_in_streaming_session() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let ws = sample_multi_track_workspace();
    let mut session = StreamingCoProducerSession::new(ws);
    let mut events = Vec::new();
    let mut step_idx = 0usize;

    let mut file_inspector_client =
        |req: &CoProducerTurnRequest| -> Result<CoProducerModelTurn, String> {
            let cur = step_idx;
            step_idx += 1;
            match cur {
                0 => Ok(CoProducerModelTurn::new()
                    .with_thought("Listing workspace files before reading main.tona.")
                    .with_tool_call("call-list", "list_workspace_files", serde_json::json!({}))),
                1 => {
                    assert_eq!(req.latest_tool_feedback.len(), 1);
                    let list_report: WorkspaceFileListReport =
                        serde_json::from_str(&req.latest_tool_feedback[0].result_json)
                            .expect("valid WorkspaceFileListReport JSON");
                    assert_eq!(list_report.rev, 7);
                    assert_eq!(list_report.files.len(), 3);
                    Ok(CoProducerModelTurn::new()
                        .with_thought("Reading lines 1..10 of main.tona.")
                        .with_tool_call(
                            "call-read",
                            "read_workspace_file",
                            serde_json::json!({
                                "path": "main.tona",
                                "start_line": 1,
                                "end_line": 10
                            }),
                        ))
                }
                2 => {
                    assert_eq!(req.latest_tool_feedback.len(), 1);
                    let read_report: WorkspaceFileReadReport =
                        serde_json::from_str(&req.latest_tool_feedback[0].result_json)
                            .expect("valid WorkspaceFileReadReport JSON");
                    assert_eq!(read_report.path, "main.tona");
                    assert!(read_report.numbered_lines.contains("bpm: 126"));
                    Ok(CoProducerModelTurn::new().with_text("Inspected main.tona header lines."))
                }
                _ => Err(format!("Unexpected step {cur}")),
            }
        };

    let summary = session
        .run_turn(
            "turn-files-01",
            "Inspect workspace files",
            &mut file_inspector_client,
            |ev| events.push(ev.clone()),
        )
        .expect("file inspection turn should succeed");

    assert_eq!(summary.tool_calls_count, 2);
    assert!(summary.final_reply.contains("Inspected main.tona"));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentStreamEvent::ToolCallCompleted { tool_name, is_error: false, .. }
            if tool_name == "list_workspace_files"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentStreamEvent::ToolCallCompleted { tool_name, is_error: false, .. }
            if tool_name == "read_workspace_file"
    )));
}

#[test]
fn test_m73_stream_agy_bridge_response_handle_and_live_session() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio current_thread runtime");

    let patch = sample_proposed_patch();
    let patch_json = serde_json::to_string(&patch).expect("serialize sample patch");

    let (writer, handle) = channel();
    let send_fut = async move {
        writer
            .send_event(ResponseEvent::ThoughtChunk(
                "Auditing sub-bass phase alignment...".to_string(),
            ))
            .await
            .expect("send thought chunk");
        writer
            .send_event(ResponseEvent::ToolCall(ToolCallEvent {
                name: "propose_workspace_edit".to_string(),
                args: serde_json::json!({ "path": "tracks/bass.tona" }),
                id: Some("agy-call-1".to_string()),
                canonical_path: None,
            }))
            .await
            .expect("send tool call");
        writer
            .send_event(ResponseEvent::ToolResult(ToolResult {
                name: "propose_workspace_edit".to_string(),
                id: Some("agy-call-1".to_string()),
                result: Value::String(patch_json),
                error: None,
            }))
            .await
            .expect("send tool result");
        writer
            .send_event(ResponseEvent::TextChunk(
                "Staged bass LPF patch.".to_string(),
            ))
            .await
            .expect("send text chunk");
        drop(writer);
    };

    let mut handle_events = Vec::new();
    let summary = rt.block_on(async {
        let ((), res) = tokio::join!(
            send_fut,
            stream_agy_bridge_response_handle("turn-agy-handle", handle, |ev| {
                handle_events.push(ev.clone());
            })
        );
        res.expect("stream_agy_bridge_response_handle should succeed")
    });

    assert_eq!(summary.turn_id, "turn-agy-handle");
    assert_eq!(summary.tool_calls_count, 1);
    assert_eq!(summary.proposed_patches.len(), 1);
    assert_eq!(summary.final_reply, "Staged bass LPF patch.");
    assert!(
        handle_events
            .iter()
            .any(|e| matches!(e, AgentStreamEvent::ProposedPatchReady { .. }))
    );

    let mut ws = sample_multi_track_workspace();
    let mut live_events = Vec::new();
    let live_res = run_live_agy_bridge_streaming_session(
        &mut ws,
        "turn-live-probe",
        "Inspect workspace",
        AgentTaskMode::Compose,
        |ev| live_events.push(ev.clone()),
    );
    if live_res.is_err() {
        assert!(
            live_events
                .iter()
                .any(|e| matches!(e, AgentStreamEvent::TurnError { .. }))
        );
    }
}

#[test]
fn test_m73_execute_developer_agent_streaming_and_collab_ws_broadcast() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp_dir = std::env::temp_dir().join(format!("tona_m73_ws_stream_{}", std::process::id()));
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("init storage");
    let manager = CollabSessionManager::new(storage);
    let (_, rx) = manager
        .subscribe_session("m73session01")
        .expect("subscribe session");

    let resp = execute_developer_agent_streaming(
        "Add warm sub bass",
        r#"bpm: 126
root: C2
scale: #minor
"#,
        126.0,
        "C",
        "minor",
        |ev| {
            let env = manager
                .broadcast_agent_stream("m73session01", "req-m73-stream", ev)
                .expect("broadcast agent stream");
            assert!(matches!(env, ProtocolServerEnvelope::AgentStream { .. }));
        },
    );

    assert!(!resp.stream_events.is_empty(), "expected non-empty");
    assert_eq!(resp.stream_events.len(), resp.stream_frames.len());
    let ws_event = rx
        .try_recv()
        .expect("subscriber received AgentStream event");
    assert!(matches!(
        ws_event,
        CollabServerEvent::AgentStream {
            ref request_id,
            ..
        } if request_id == "req-m73-stream"
    ));

    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}
