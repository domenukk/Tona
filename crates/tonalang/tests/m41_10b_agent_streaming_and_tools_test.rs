//! `M41.10b` integration tests for Co-Producer `agy-bridge` stream error surfacing,
//! backup model fallback safety, and `#[serde(default)]` optional `#[llm_tool]` args
//! (`ReadWorkspaceFileArgs` & `QueryModuleRegistryArgs`).

use std::sync::{Arc, atomic::AtomicBool};

use agy_bridge::streaming::{self, StreamError};
use llm_tool::ToolContext;
use tonalang::{
    agent_bootstrap::{
        AgentStreamEvent, StreamingCoProducerSession, stream_agy_bridge_response_handle,
    },
    agent_tools::{
        ModuleRegistryQueryReport, QueryModuleRegistryArgs, ReadWorkspaceFileArgs,
        StudioWorkspaceState, WorkspaceFileReadReport, WorkspaceToolSessionHandle,
        create_workspace_tool_registry_for_session,
    },
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_m41_10b_stream_agy_bridge_response_handle_surfaces_stream_error_loudly() {
    let (writer, handle) = streaming::channel();
    let producer = tokio::spawn(async move {
        writer.emit_thought("Inspecting arrangement").await;
        writer.emit_text("Partial text before failure").await;
        writer
            .send_error(StreamError::new(
                "503 Service Unavailable: primary model overloaded",
            ))
            .await
            .expect("send_error must succeed");
    });

    let mut observed_events = Vec::new();
    let result = stream_agy_bridge_response_handle("turn-m41-10b-err", handle, |ev| {
        observed_events.push(ev.clone());
    })
    .await;
    producer.await.expect("producer task must complete");

    let err_msg = result.expect_err("stream error with 0 patches must return Err, never silent Ok");
    assert!(
        err_msg.contains("503 Service Unavailable"),
        "expected upstream error details in Err, got: {err_msg}"
    );
    assert!(
        observed_events.iter().any(
            |ev| matches!(ev, AgentStreamEvent::TurnError { message } if message.contains("503 Service Unavailable"))
        ),
        "standalone stream_agy_bridge_response_handle must emit TurnError event: {observed_events:?}"
    );
    assert!(
        !observed_events
            .iter()
            .any(|ev| matches!(ev, AgentStreamEvent::TurnComplete { .. })),
        "errored stream must NOT emit TurnComplete: {observed_events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_m41_10b_cancellable_stream_returns_err_for_rank1_fallback_without_premature_turn_error()
 {
    // Rank-0 model fails mid-stream via `StreamError`; `stream_handle_cancellable` must return
    // `Err(...)` without prematurely emitting `TurnError` so `live_registry` can seamlessly retry
    // the rank-1 backup model!
    let (writer_rank0, handle_rank0) = streaming::channel();
    tokio::spawn(async move {
        writer_rank0
            .send_error(StreamError::new("429 quota exhausted on rank-0 model"))
            .await
            .expect("rank-0 error send");
    });

    let cancel_flag = AtomicBool::new(false);
    let cancel_notify = tokio::sync::Notify::new();
    let mut emitted_events = Vec::new();

    let rank0_res = StreamingCoProducerSession::stream_handle_cancellable(
        "turn-fallback",
        handle_rank0,
        &cancel_flag,
        &cancel_notify,
        &mut |ev| emitted_events.push(ev.clone()),
    )
    .await;
    let rank0_err = rank0_res.expect_err("rank-0 model stream failure must return Err");
    assert!(
        rank0_err.contains("429 quota exhausted"),
        "unexpected rank-0 err: {rank0_err}"
    );
    assert!(
        !emitted_events
            .iter()
            .any(|ev| matches!(ev, AgentStreamEvent::TurnError { .. })),
        "rank-0 attempt must not emit terminal TurnError before rank-1 backup model runs: {emitted_events:?}"
    );

    // Simulate rank-1 backup model succeeding on the retry iteration.
    let (writer_rank1, handle_rank1) = streaming::channel();
    tokio::spawn(async move {
        writer_rank1
            .emit_text("Tightened sub bass at 55 Hz on backup model.")
            .await;
    });
    let rank1_summary = StreamingCoProducerSession::stream_handle_cancellable(
        "turn-fallback",
        handle_rank1,
        &cancel_flag,
        &cancel_notify,
        &mut |ev| emitted_events.push(ev.clone()),
    )
    .await
    .expect("rank-1 backup model stream must succeed");
    assert_eq!(
        rank1_summary.final_reply,
        "Tightened sub bass at 55 Hz on backup model."
    );
    assert!(
        emitted_events
            .iter()
            .any(|ev| matches!(ev, AgentStreamEvent::TurnComplete { .. })),
        "rank-1 recovery must emit TurnComplete"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_m41_10b_read_workspace_file_and_query_module_registry_default_args_deserialize_and_execute()
 {
    let empty_read: ReadWorkspaceFileArgs =
        serde_json::from_str("{}").expect("empty JSON must deserialize ReadWorkspaceFileArgs");
    assert_eq!(empty_read.path, None);
    assert_eq!(empty_read.start_line, None);
    assert_eq!(empty_read.end_line, None);

    let path_only_read: ReadWorkspaceFileArgs =
        serde_json::from_str(r#"{"path":"tracks/bass.tona"}"#)
            .expect("path-only JSON must deserialize ReadWorkspaceFileArgs");
    assert_eq!(path_only_read.path.as_deref(), Some("tracks/bass.tona"));
    assert_eq!(path_only_read.start_line, None);
    assert_eq!(path_only_read.end_line, None);

    let empty_query: QueryModuleRegistryArgs =
        serde_json::from_str("{}").expect("empty JSON must deserialize QueryModuleRegistryArgs");
    assert_eq!(empty_query.category, None);
    assert_eq!(empty_query.query, None);

    let category_only_query: QueryModuleRegistryArgs =
        serde_json::from_str(r#"{"category":"Synth"}"#)
            .expect("category-only JSON must deserialize QueryModuleRegistryArgs");
    assert_eq!(category_only_query.category.as_deref(), Some("Synth"));
    assert_eq!(category_only_query.query, None);

    let ws = StudioWorkspaceState::new(
        r#"bpm: 126
bass = PolySynth(waveform: #saw, cutoff: 420hz)
#a 1bar {
  bass [C2 _ G1 _]
}
song {
  #a
}
"#,
        3,
    )
    .with_file(
        "tracks/bass.tona",
        "bass = PolySynth(waveform: #saw, cutoff: 420hz)\n",
    );
    let session = WorkspaceToolSessionHandle::new(ws);
    let registry = Arc::new(create_workspace_tool_registry_for_session(session));
    let ctx = ToolContext::new();

    // Execute `read_workspace_file` via `ToolRegistry` omitting `path`, `start_line`, `end_line`!
    let read_out = registry
        .dispatch(
            "read_workspace_file",
            serde_json::from_str("{}").expect("json"),
            &ctx,
        )
        .await
        .expect("read_workspace_file({}) must succeed via #[serde(default)]");
    let read_report: WorkspaceFileReadReport =
        serde_json::from_str(&read_out.into_content()).expect("valid WorkspaceFileReadReport");
    assert_eq!(read_report.path, "main.tona");
    assert_eq!(read_report.start_line, 1);
    assert!(read_report.end_line >= 6);

    // Execute `query_module_registry` via `ToolRegistry` omitting `query`!
    let query_out = registry
        .dispatch(
            "query_module_registry",
            serde_json::from_str(r#"{"category":"Synth"}"#).expect("json"),
            &ctx,
        )
        .await
        .expect("query_module_registry({category:'Synth'}) without query must succeed");
    let query_report: ModuleRegistryQueryReport =
        serde_json::from_str(&query_out.into_content()).expect("valid ModuleRegistryQueryReport");
    assert!(
        !query_report.matches.is_empty(),
        "Synth category query with omitted keyword must return registered Synth modules"
    );
}

#[test]
fn test_m41_10b_spawn_instrument_ssot_drum_tags_and_drum_rack_zero_diagnostics() {
    use tonalang::lens::spawn_instrument_in_script;

    let base = r#"bpm: 126
kick = Drum(#kick)
#intro 2bars {
    kick [x _ _ _] * 4
}
song {
    #intro
}
"#;

    // 1. `DrumRack` ALWAYS spawns `DrumRack()`, even if `var_name` is `"snare"`, `"Studio Drum Kit"`, or `"Sub Drum Core"`.
    for (var_name, expected_lhs) in [
        ("snare", "snare = DrumRack()"),
        ("Studio Drum Kit", "studio_drum_kit = DrumRack()"),
        ("Sub Drum Core", "sub_drum_core = DrumRack()"),
    ] {
        let spawned =
            spawn_instrument_in_script(base, var_name, "DrumRack").expect("spawn DrumRack");
        assert!(
            spawned.diagnostics.is_empty(),
            "DrumRack spawn '{var_name}' must have 0 diagnostics: {:?}",
            spawned.diagnostics
        );
        assert!(
            spawned.new_source.contains(expected_lhs),
            "expected '{expected_lhs}' in:\n{}",
            spawned.new_source
        );
    }

    // 2. Canonical drum synthesizer module names & explicit `Drum(#tag)` specs resolve directly in Rust SSOT.
    for (var_name, mod_spec, expected_decl) in [
        ("clap", "ClapSynth", "clap = Drum(#clap)"),
        ("hat", "HiHatSynth", "hat = Drum(#hat_closed)"),
        ("open_hat", "OpenHatSynth", "open_hat = Drum(#hat_open)"),
        ("snare", "SnareSynth", "snare = Drum(#snare)"),
        ("tom", "TomSynth", "tom = Drum(#tom)"),
        ("rim", "RimSynth", "rim = Drum(#rim)"),
        ("cowbell", "CowbellSynth", "cowbell = Drum(#cowbell)"),
        ("cymbal", "CymbalSynth", "cymbal = Drum(#cymbal)"),
        ("kick_2", "KickSynth", "kick_2 = Drum(#kick)"),
        ("clap_tag", "Drum(#clap)", "clap_tag = Drum(#clap)"),
        (
            "tonarack_clap",
            "Clap",
            "tonarack_clap = Clap(\"TonaRack.clap\")",
        ),
    ] {
        let spawned =
            spawn_instrument_in_script(base, var_name, mod_spec).expect("spawn drum/plugin spec");
        assert!(
            spawned.diagnostics.is_empty(),
            "spawn({var_name}, {mod_spec}) must have 0 diagnostics: {:?}",
            spawned.diagnostics
        );
        assert!(
            spawned.new_source.contains(expected_decl),
            "expected '{expected_decl}' in:\n{}",
            spawned.new_source
        );
    }
}
