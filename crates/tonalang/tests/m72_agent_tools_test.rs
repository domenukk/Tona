//! Integration tests for `M7.2` (`crates/tonalang/src/agent_tools.rs` live workspace tools)
//! and `M7.6` (`./prompts/*.tmpl.md` concise `md-tmpl` prompt templates).

use std::{collections::BTreeSet, sync::Mutex};

use serde_json::Value;
use tonalang::{
    agent_tools::{
        AgentRole, ArrangementAndMixSummary, ModuleRegistryQueryReport, ProposedAgentPatch,
        ProposedEditRejection, StudioWorkspaceState, ToolCategory, WorkspaceFileListReport,
        WorkspaceFileReadReport, create_workspace_tool_registry,
        exec_get_arrangement_and_mix_summary, exec_list_workspace_files,
        exec_propose_workspace_edit, exec_query_module_registry, exec_read_workspace_file,
        get_session_tool_trace, get_staged_workspace_patches, render_agent_system_prompt,
        render_inline_edit_prompt, render_root_coproducer_system_prompt, render_tools_prompt,
        reset_agent_session, set_active_workspace_state,
    },
    prompts::AgentTaskMode,
    types::constants::SEVERITY_ERROR,
};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn extract_backtick_tokens(text: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    for inside in text.split('`').skip(1).step_by(2) {
        let trimmed = inside.trim();
        if !trimmed.is_empty()
            && trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            tokens.insert(trimmed.to_string());
        }
    }
    tokens
}

fn sample_multi_track_workspace() -> StudioWorkspaceState {
    let main_vs = "\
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
    kick -1.5db pan: 0.0
    bass -3.0db pan: -0.1
}

live {
    #intro then #drop
    #drop x2 then #intro
}
";
    let kick_vs = "\
kick = Drum().lpf(cutoff: 3200hz).compress(ratio: 3.5) > out;
";
    let bass_vs = "\
bass = Saw().lpf(cutoff: 780hz, res: 0.42).reverb(room: 0.25, mix: 0.15) > out;
";

    StudioWorkspaceState::new(main_vs, 7)
        .with_file("tracks/kick.tona", kick_vs)
        .with_file("tracks/bass.tona", bass_vs)
}

#[test]
fn test_m72_workspace_tool_registry_prompt_contracts() {
    let registry = create_workspace_tool_registry();
    let defs = registry.definitions();
    let names: BTreeSet<&str> = defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        names,
        BTreeSet::from([
            "list_workspace_files",
            "read_workspace_file",
            "get_arrangement_and_mix_summary",
            "query_module_registry",
            "edit_workspace_file",
            "listen_workspace_audio",
            "propose_workspace_edit",
        ])
    );

    for def in defs {
        assert!(
            !def.description.trim().is_empty(),
            "Tool '{}' must have a non-empty description",
            def.name
        );
        assert!(
            !def.description.contains('\n'),
            "Tool '{}' description must be single-paragraph",
            def.name
        );
        assert!(
            def.description.len() <= 700,
            "Tool '{}' description exceeds 700 bytes ({})",
            def.name,
            def.description.len()
        );

        let props: BTreeSet<String> = match def
            .parameter_schema
            .get("properties")
            .and_then(Value::as_object)
        {
            Some(obj) => obj.keys().cloned().collect(),
            None => BTreeSet::new(),
        };
        let required: BTreeSet<String> = match def
            .parameter_schema
            .get("required")
            .and_then(Value::as_array)
        {
            Some(arr) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            None => BTreeSet::new(),
        };
        let mentioned = extract_backtick_tokens(&def.description);

        for req_param in &required {
            assert!(
                mentioned.contains(req_param),
                "Tool '{}' required param `{}` must be referenced in backticks in description: {}",
                def.name,
                req_param,
                def.description
            );
        }
        for token in &mentioned {
            assert!(
                props.contains(token),
                "Tool '{}' description backticked `{}` which is not in schema properties {:?}",
                def.name,
                token,
                props
            );
        }
    }
}

#[test]
fn test_m72_five_workspace_tools_end_to_end() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let ws = sample_multi_track_workspace();
    set_active_workspace_state(ws);

    // 1. list_workspace_files()
    let list_json = exec_list_workspace_files().expect("list_workspace_files should succeed");
    let list_report: WorkspaceFileListReport =
        serde_json::from_str(&list_json).expect("valid WorkspaceFileListReport JSON");
    assert_eq!(list_report.rev, 7);
    assert_eq!(list_report.files.len(), 3);
    assert_eq!(list_report.files[0].path, "main.tona");
    assert!(
        list_report
            .files
            .iter()
            .any(|f| f.path == "tracks/bass.tona")
    );
    assert!(
        list_report
            .files
            .iter()
            .any(|f| f.path == "tracks/kick.tona")
    );

    // 2. read_workspace_file(path, start_line, end_line)
    let read_json = exec_read_workspace_file("main.tona".to_string(), 1, 15)
        .expect("read_workspace_file should succeed on main.tona");
    let read_report: WorkspaceFileReadReport =
        serde_json::from_str(&read_json).expect("valid WorkspaceFileReadReport JSON");
    assert_eq!(read_report.path, "main.tona");
    assert_eq!(read_report.rev, 7);
    assert_eq!(read_report.start_line, 1);
    assert_eq!(read_report.end_line, 15);
    assert!(read_report.numbered_lines.contains("1: bpm: 126"));
    assert!(read_report.ast_summary.has_song_block);
    assert!(read_report.ast_summary.has_mix_block);
    assert!(read_report.ast_summary.has_live_block);
    assert!(
        read_report
            .ast_summary
            .sections
            .iter()
            .any(|s| s == "#intro")
    );
    assert!(
        read_report
            .ast_summary
            .sections
            .iter()
            .any(|s| s == "#drop")
    );

    // 3. get_arrangement_and_mix_summary()
    let summary_json = exec_get_arrangement_and_mix_summary()
        .expect("get_arrangement_and_mix_summary should succeed");
    let summary: ArrangementAndMixSummary =
        serde_json::from_str(&summary_json).expect("valid ArrangementAndMixSummary JSON");
    assert_eq!(summary.rev, 7);
    assert!((summary.bpm - 126.0).abs() < 1e-6);
    assert_eq!(summary.tracks.len(), 2);
    assert!(
        summary
            .tracks
            .iter()
            .any(|t| t.track_id == "kick" && t.file_path == "tracks/kick.tona")
    );
    assert!(
        summary
            .tracks
            .iter()
            .any(|t| t.track_id == "bass" && t.file_path == "tracks/bass.tona")
    );
    assert_eq!(summary.sections.len(), 2);
    assert_eq!(summary.song_rows.len(), 2);
    assert_eq!(summary.mix_rows.len(), 2);
    assert_eq!(summary.live_rows.len(), 2);
    let errors_count = summary
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .count();
    assert_eq!(
        errors_count, 0,
        "Expected zero compile errors on valid workspace"
    );

    // 4. query_module_registry(category, query)
    let query_json = exec_query_module_registry("Filter".to_string(), "ladder".to_string())
        .expect("query_module_registry should succeed");
    let query_report: ModuleRegistryQueryReport =
        serde_json::from_str(&query_json).expect("valid ModuleRegistryQueryReport JSON");
    assert!(query_report.total_registered >= 20);
    assert!(
        query_report
            .matches
            .iter()
            .any(|m| m.constructor.to_ascii_lowercase().contains("ladder")),
        "Expected LadderFilter in query_module_registry matches"
    );
    let ladder_entry = query_report
        .matches
        .iter()
        .find(|m| m.constructor.to_ascii_lowercase().contains("ladder"))
        .expect("LadderFilter entry");
    assert!(!ladder_entry.chain_methods.is_empty(), "expected non-empty");
    assert!(!ladder_entry.parameters.is_empty(), "expected non-empty");

    // 5a. propose_workspace_edit with invalid Tona (`kick.totally_fake_method()`)
    // MUST return exact line/column compiler diagnostics and MUST NOT stage a broken patch.
    let bad_replacement = "\
#intro 2bars {
    kick.totally_fake_method(\"x . . . x . . .\")
    bass.notes([C2, _, Eb2, G2])
}";
    let bad_edit_err = exec_propose_workspace_edit(
        "main.tona".to_string(),
        7,
        5,
        8,
        bad_replacement.to_string(),
        "Attempt invalid method call".to_string(),
    )
    .expect_err("propose_workspace_edit must reject unknown method kick.totally_fake_method()");
    let rejection: ProposedEditRejection = serde_json::from_str(&bad_edit_err.to_string())
        .expect("ToolError payload should deserialize as ProposedEditRejection");
    assert_eq!(rejection.path, "main.tona");
    assert_eq!(rejection.base_rev, 7);
    assert!(!rejection.diagnostics.is_empty(), "expected non-empty");
    assert!(
        rejection.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_ERROR
                && d.line == 6
                && d.column >= 1
                && d.message.contains("totally_fake_method")
        }),
        "Expected exact line=6 column>=1 error diagnostic for kick.totally_fake_method(), got: {:?}",
        rejection.diagnostics
    );
    assert!(
        get_staged_workspace_patches().is_empty(),
        "Invalid edit must never stage a broken ProposedAgentPatch"
    );

    // 5b. propose_workspace_edit with valid Tona
    // MUST format via tona_fmt, verify non-silent audio metrics, and stage ProposedAgentPatch.
    let good_replacement =
        "bass = Saw().lpf(cutoff: 920hz, res: 0.5).reverb(room: 0.3, mix: 0.18) > out;";
    let good_edit_json = exec_propose_workspace_edit(
        "tracks/bass.tona".to_string(),
        7,
        1,
        1,
        good_replacement.to_string(),
        "Open bass filter cutoff to 920 Hz for brighter harmonics".to_string(),
    )
    .expect("Valid propose_workspace_edit should succeed");
    let patch: ProposedAgentPatch =
        serde_json::from_str(&good_edit_json).expect("valid ProposedAgentPatch JSON");
    assert_eq!(patch.path, "tracks/bass.tona");
    assert_eq!(patch.base_rev, 7);
    assert!(patch.formatted_source.contains("920hz") || patch.formatted_source.contains("920.hz"));
    assert!(patch.unified_diff.contains("--- a/tracks/bass.tona"));
    assert!(patch.unified_diff.contains("+++ b/tracks/bass.tona"));
    assert!(
        patch.peak_dbfs > -80.0,
        "Expected audible dry-run peak_dbfs > -80.0 dBFS, got {}",
        patch.peak_dbfs
    );
    assert!(patch.lufs.is_finite(), "Expected finite LUFS metric");
    assert!(
        patch.event_count > 0,
        "Expected non-zero compiled event_count, got {}",
        patch.event_count
    );
    assert_eq!(get_staged_workspace_patches().len(), 1);
    assert_eq!(get_session_tool_trace().len(), 6);
}

#[test]
fn test_m72_workspace_tools_reject_missing_paths_stale_revs_and_invalid_line_ranges() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let mut ws = sample_multi_track_workspace();
    set_active_workspace_state(ws.clone());

    // 1. read_workspace_file edge cases: missing path, start_line: Some(0), start_line: Some(999), start_line: Some(5) > end_line: Some(2)
    let missing_read = ws
        .read_workspace_file("tracks/nonexistent.tona", None, None)
        .expect_err("read_workspace_file must fail on nonexistent file path");
    assert!(
        missing_read.contains("not found"),
        "Expected not found error, got: {missing_read}"
    );

    let zero_start_read = ws
        .read_workspace_file("main.tona", Some(0), None)
        .expect_err("read_workspace_file must reject start_line: Some(0)");
    assert!(
        zero_start_read.contains("Invalid line range"),
        "Got: {zero_start_read}"
    );

    let oob_start_read = ws
        .read_workspace_file("main.tona", Some(999), None)
        .expect_err("read_workspace_file must reject start_line: Some(999)");
    assert!(
        oob_start_read.contains("Invalid line range"),
        "Got: {oob_start_read}"
    );

    let inverted_range_read = ws
        .read_workspace_file("main.tona", Some(5), Some(2))
        .expect_err("read_workspace_file must reject start_line > end_line (5 > 2)");
    assert!(
        inverted_range_read.contains("Invalid line range 5..=2"),
        "Got: {inverted_range_read}"
    );

    assert!(exec_read_workspace_file("tracks/nonexistent.tona".to_string(), 1, 5).is_err());
    assert!(exec_read_workspace_file("main.tona".to_string(), 0, 5).is_err());
    assert!(exec_read_workspace_file("main.tona".to_string(), 999, 1000).is_err());
    assert!(exec_read_workspace_file("main.tona".to_string(), 5, 2).is_err());

    // 2. propose_workspace_edit edge cases: missing path, stale base_rev, and out-of-bounds line ranges (0, 999, start > end)
    let valid_line = "bass = Saw().lpf(cutoff: 820hz, res: 0.45) > out;";

    let missing_edit = ws
        .propose_workspace_edit(
            "tracks/nonexistent.tona",
            7,
            1,
            1,
            valid_line,
            "Missing file",
        )
        .expect_err("propose_workspace_edit must reject missing file path");
    assert!(
        missing_edit.message.contains("not found"),
        "Got: {}",
        missing_edit.message
    );

    let stale_rev_edit = ws
        .propose_workspace_edit("tracks/bass.tona", 6, 1, 1, valid_line, "Stale base_rev")
        .expect_err("propose_workspace_edit must reject stale base_rev (6 != 7)");
    assert_eq!(stale_rev_edit.base_rev, 6);
    assert_eq!(stale_rev_edit.current_rev, 7);
    assert!(stale_rev_edit.message.contains("Revision conflict"));

    let zero_line_edit = ws
        .propose_workspace_edit("tracks/bass.tona", 7, 0, 1, valid_line, "start_line 0")
        .expect_err("propose_workspace_edit must reject start_line = 0");
    assert!(
        zero_line_edit.message.contains("Invalid line range"),
        "Got: {}",
        zero_line_edit.message
    );

    let oob_line_edit = ws
        .propose_workspace_edit("tracks/bass.tona", 7, 999, 999, valid_line, "line 999")
        .expect_err("propose_workspace_edit must reject out-of-bounds line 999");
    assert!(
        oob_line_edit.message.contains("Invalid line range"),
        "Got: {}",
        oob_line_edit.message
    );

    let inverted_line_edit = ws
        .propose_workspace_edit("main.tona", 7, 5, 2, "bpm: 128", "start > end")
        .expect_err("propose_workspace_edit must reject start_line > end_line (5 > 2)");
    assert!(
        inverted_line_edit
            .message
            .contains("Invalid line range 5..=2"),
        "Got: {}",
        inverted_line_edit.message
    );

    exec_propose_workspace_edit(
        "tracks/nonexistent.tona".to_string(),
        7,
        1,
        1,
        valid_line.to_string(),
        "missing".to_string(),
    )
    .expect_err("nonexistent file edit must be rejected");
    exec_propose_workspace_edit(
        "tracks/bass.tona".to_string(),
        99,
        1,
        1,
        valid_line.to_string(),
        "stale".to_string(),
    )
    .expect_err("stale revision edit must be rejected");
    exec_propose_workspace_edit(
        "tracks/bass.tona".to_string(),
        7,
        0,
        1,
        valid_line.to_string(),
        "zero".to_string(),
    )
    .expect_err("0-indexed start line edit must be rejected");
    exec_propose_workspace_edit(
        "tracks/bass.tona".to_string(),
        7,
        999,
        999,
        valid_line.to_string(),
        "oob".to_string(),
    )
    .expect_err("out-of-bounds line edit must be rejected");
    exec_propose_workspace_edit(
        "main.tona".to_string(),
        7,
        5,
        2,
        "bpm: 128".to_string(),
        "inverted".to_string(),
    )
    .expect_err("inverted line span edit must be rejected");
    assert!(
        get_staged_workspace_patches().is_empty(),
        "No rejected edit should be staged"
    );
}

#[test]
fn test_m76_root_md_tmpl_prompts_render_and_reference_canonical_grammar() {
    let coproducer = render_root_coproducer_system_prompt(
        128.0,
        "C",
        "minor",
        AgentTaskMode::Compose,
        r#"bpm: 128
root: C2
scale: #minor
"#,
    )
    .expect("coproducer_system.tmpl.md should render cleanly");
    assert!(coproducer.contains("list_workspace_files"));
    assert!(coproducer.contains("read_workspace_file"));
    assert!(coproducer.contains("get_arrangement_and_mix_summary"));
    assert!(coproducer.contains("query_module_registry"));
    assert!(coproducer.contains("propose_workspace_edit"));
    assert!(coproducer.contains("`_`"));
    assert!(coproducer.contains("song {"));
    assert!(coproducer.contains("mix {"));
    assert!(coproducer.contains("live {"));
    assert!(!coproducer.contains("420.hz"));
    assert!(!coproducer.contains("1680.hz"));

    let inline = render_inline_edit_prompt(
        "tracks/bass.tona",
        4,
        1,
        3,
        "bass",
        "#drop",
        "bass.notes([C2, _, G2, _])",
        "Add octave jumps on beat 2 and 4",
    )
    .expect("inline_edit.tmpl.md should render cleanly");
    assert!(inline.contains("tracks/bass.tona"));
    assert!(inline.contains("propose_workspace_edit"));
    assert!(inline.contains("`_`"));
    assert!(inline.contains("song { }"));
    assert!(inline.contains("mix { }"));
    assert!(inline.contains("live { }"));

    for role in [
        AgentRole::CoProducer,
        AgentRole::MixEngineer,
        AgentRole::LivePerformer,
    ] {
        let rendered = render_agent_system_prompt(
            role,
            126.0,
            "F",
            "dorian",
            "#drop",
            &["kick", "bass", "lead"],
            "bpm: 126\n",
        )
        .expect("agent_system.tmpl.md should render for every role");
        assert!(rendered.contains("propose_workspace_edit"));
        assert!(rendered.contains("`_`"));
        assert!(rendered.contains("song { }"));
        assert!(rendered.contains("mix { }"));
        assert!(rendered.contains("live { }"));
    }

    for cat in [
        ToolCategory::Workspace,
        ToolCategory::Inspect,
        ToolCategory::Theory,
        ToolCategory::Patch,
        ToolCategory::LiveFx,
        ToolCategory::Verify,
    ] {
        let rendered =
            render_tools_prompt(cat).expect("tools.tmpl.md should render for every category");
        assert!(!rendered.trim().is_empty(), "expected non-empty");
    }
}

#[test]
fn test_m72_session_isolated_tool_registries_and_typed_tool_outputs() {
    use llm_tool::ToolContext;
    use tonalang::agent_tools::{
        CompileTonalangReport, InspectStudioGraphReport, LintMixTopologyReport, ScaleNotesReport,
        SearchDspModulesReport, WorkspaceToolSessionHandle,
        create_workspace_tool_registry_for_session, exec_compile_tonalang, exec_get_scale_notes,
        exec_inspect_studio_graph, exec_lint_mix_topology, exec_search_dsp_modules,
    };

    let ws_a = StudioWorkspaceState::new(
        r#"bpm: 120
root: C2
scale: #minor
"#,
        10,
    );
    let ws_b = StudioWorkspaceState::new(
        r#"bpm: 140
root: F2
scale: #dorian
"#,
        20,
    );
    let session_a = WorkspaceToolSessionHandle::new(ws_a);
    let session_b = WorkspaceToolSessionHandle::new(ws_b);

    let reg_a = create_workspace_tool_registry_for_session(session_a.clone());
    let reg_b = create_workspace_tool_registry_for_session(session_b.clone());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let (sum_a, sum_b) = rt.block_on(async {
        let ctx_a = ToolContext::new().with_conversation_id("sess-a".to_string());
        let ctx_b = ToolContext::new().with_conversation_id("sess-b".to_string());
        let (out_a, out_b) = tokio::join!(
            reg_a.dispatch(
                "get_arrangement_and_mix_summary",
                serde_json::json!({}),
                &ctx_a
            ),
            reg_b.dispatch(
                "get_arrangement_and_mix_summary",
                serde_json::json!({}),
                &ctx_b
            ),
        );
        let a: ArrangementAndMixSummary =
            serde_json::from_str(&out_a.expect("dispatch a").into_content()).expect("parse a");
        let b: ArrangementAndMixSummary =
            serde_json::from_str(&out_b.expect("dispatch b").into_content()).expect("parse b");
        (a, b)
    });

    assert_eq!(sum_a.rev, 10);
    assert!((sum_a.bpm - 120.0).abs() < 1e-6);
    assert_eq!(sum_b.rev, 20);
    assert!((sum_b.bpm - 140.0).abs() < 1e-6);
    assert_eq!(session_a.tool_trace().len(), 1);
    assert_eq!(session_b.tool_trace().len(), 1);

    let search: SearchDspModulesReport = serde_json::from_str(
        &exec_search_dsp_modules("ladder".to_string()).expect("search_dsp_modules"),
    )
    .expect("SearchDspModulesReport");
    assert!(search.matches_count >= 1);

    let graph: InspectStudioGraphReport = serde_json::from_str(
        &exec_inspect_studio_graph(
            r#"bpm: 128
s = Saw() > out;
"#
            .to_string(),
        )
        .expect("inspect_studio_graph"),
    )
    .expect("InspectStudioGraphReport");
    assert!(graph.nodes_count >= 1);

    let scale: ScaleNotesReport = serde_json::from_str(
        &exec_get_scale_notes("C".to_string(), "minor".to_string(), 4).expect("get_scale_notes"),
    )
    .expect("ScaleNotesReport");
    assert!(!scale.notes.is_empty(), "expected non-empty");

    let lint: LintMixTopologyReport = serde_json::from_str(
        &exec_lint_mix_topology("f = LadderFilter(cutoff: 20hz)\n".to_string())
            .expect("lint_mix_topology"),
    )
    .expect("LintMixTopologyReport");
    assert!(lint.findings_count >= 1);

    let comp: CompileTonalangReport = serde_json::from_str(
        &exec_compile_tonalang(
            r#"bpm: 128
s = Saw() > out;
"#
            .to_string(),
        )
        .expect("compile_tonalang"),
    )
    .expect("CompileTonalangReport");
    assert_eq!(comp.status, "valid");
    assert_eq!(comp.errors_count, 0);
}

#[test]
fn test_m72_direct_edit_workspace_file_and_listen_workspace_audio() {
    use tonalang::agent_tools::{
        DirectWorkspaceEditReport, WorkspaceListenReport, exec_edit_workspace_file,
        exec_listen_workspace_audio, get_active_workspace_state, get_staged_workspace_patches,
    };

    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();
    let ws = sample_multi_track_workspace();
    set_active_workspace_state(ws);

    // 1a. Stale base_rev must be rejected by optimistic concurrency control
    let stale_err = exec_edit_workspace_file(
        "tracks/bass.tona".to_string(),
        6,
        1,
        1,
        "bass = Saw().lpf(cutoff: 960hz, res: 0.48) > out;".to_string(),
        "Stale revision check".to_string(),
    )
    .expect_err("edit_workspace_file must reject stale base_rev (6 != 7)");
    assert!(stale_err.to_string().contains("Revision conflict"));
    assert!(get_staged_workspace_patches().is_empty(), "expected empty");

    // 1b. Directly edit tracks/bass.tona at base_rev=7 without staging a diff card
    let edit_json = exec_edit_workspace_file(
        "tracks/bass.tona".to_string(),
        7,
        1,
        1,
        "bass = Saw().lpf(cutoff: 960hz, res: 0.48).reverb(room: 0.30, mix: 0.16) > out;"
            .to_string(),
        "Brighten bass cutoff to 960 Hz".to_string(),
    )
    .expect("edit_workspace_file should succeed and apply directly");
    let report: DirectWorkspaceEditReport =
        serde_json::from_str(&edit_json).expect("valid DirectWorkspaceEditReport JSON");
    assert_eq!(report.path, "tracks/bass.tona");
    assert_eq!(report.base_rev, 7);
    assert_eq!(report.committed_rev, 8);
    assert!(
        report.formatted_source.contains("960hz") || report.formatted_source.contains("960.hz")
    );
    assert!(
        get_staged_workspace_patches().is_empty(),
        "edit_workspace_file must not leave a staged patch in staged_patches"
    );

    let updated_ws = get_active_workspace_state();
    assert_eq!(
        updated_ws.rev, 8,
        "edit_workspace_file must increment workspace revision directly"
    );
    assert!(
        updated_ws
            .files
            .get("tracks/bass.tona")
            .is_some_and(|src| src.contains("960hz") || src.contains("960.hz"))
    );

    // 2. Listen to the rendered workspace audio and inspect the ListeningReport
    let listen_json = exec_listen_workspace_audio("all".to_string())
        .expect("listen_workspace_audio should succeed");
    let listen_report: WorkspaceListenReport =
        serde_json::from_str(&listen_json).expect("valid WorkspaceListenReport JSON");
    assert_eq!(listen_report.rev, 8);
    assert!((listen_report.bpm - 126.0).abs() < 1e-6);
    assert!(listen_report.peak_dbfs > -80.0);
    assert!(listen_report.integrated_lufs.is_finite());
    assert!(!listen_report.sections.is_empty(), "expected non-empty");
}
