//! Comprehensive unit and integration tests for the `#[llm_tool]` studio co-producer tools
//! in `tonalang::agent_tools`.

#![cfg(feature = "server")]

use std::sync::Mutex;

use tonalang::agent_tools::{
    create_tonalang_tool_registry, exec_compile_tonalang, exec_get_scale_notes,
    exec_inspect_studio_graph, exec_lint_mix_topology, exec_search_dsp_modules,
    exec_submit_composition, get_session_submission, get_session_tool_trace,
    query_dsp_modules_dynamic, reset_agent_session,
};

/// Serialize tests that inspect global session state (`SESSION_TOOL_TRACE` / `CURRENT_SUBMISSION`).
static TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn test_dynamic_dsp_module_registry_has_all_engine_modules() {
    let all_modules = query_dsp_modules_dynamic("all");
    assert!(
        all_modules.len() >= 100,
        "Expected at least 100 dynamic DSP modules from ModuleRegistry, got {}",
        all_modules.len()
    );

    let ladder = query_dsp_modules_dynamic("LadderFilter");
    assert!(
        !ladder.is_empty(),
        "LadderFilter should be found dynamically"
    );
    let ladder_obj = &ladder[0];
    assert_eq!(ladder_obj["name"], "LadderFilter");
    let inputs = ladder_obj["inputs"]
        .as_array()
        .expect("inputs should be array");
    let input_names: Vec<&str> = inputs.iter().filter_map(|v| v.as_str()).collect();
    assert!(
        input_names.contains(&"cutoff") && input_names.contains(&"res"),
        "LadderFilter inputs should include cutoff and res: {input_names:?}"
    );
    let param_aliases = ladder_obj["parameter_aliases"]
        .as_array()
        .expect("parameter_aliases array");
    let alias_strs: Vec<&str> = param_aliases.iter().filter_map(|v| v.as_str()).collect();
    assert!(
        alias_strs.contains(&"resonance->res"),
        "LadderFilter parameter_aliases should include resonance->res: {alias_strs:?}"
    );
}

#[test]
fn test_llm_tool_search_and_trace_recording() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();

    assert!(get_session_tool_trace().is_empty(), "expected empty");

    let res =
        exec_search_dsp_modules("reverb".to_string()).expect("search_dsp_modules should succeed");
    let json: serde_json::Value = serde_json::from_str(&res).expect("valid JSON");
    assert!(
        json["matches_count"]
            .as_u64()
            .expect("matches_count must be u64")
            >= 1,
        "Should match at least Reverb module"
    );

    let trace = get_session_tool_trace();
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0].tool, "search_dsp_modules");
    assert_eq!(trace[0].status, "ok");
}

#[test]
fn test_llm_tool_inspect_studio_graph_ssot() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();

    let code = r"
        bpm: 128
        kick = Drum().lpf(cutoff: 3200hz) > out;
        bass = Saw().lpf(cutoff: 650hz) > out;
    ";

    let res =
        exec_inspect_studio_graph(code.to_string()).expect("inspect_studio_graph should succeed");
    let json: serde_json::Value = serde_json::from_str(&res).expect("valid JSON");

    assert!(
        json["nodes_count"].as_u64().expect("nodes_count u64") >= 2,
        "Expected >= 2 nodes, got {json}"
    );
    assert!(
        json["connections_count"]
            .as_u64()
            .expect("connections_count u64")
            >= 2,
        "Expected >= 2 connections, got {json}"
    );

    let trace = get_session_tool_trace();
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0].tool, "inspect_studio_graph");
}

#[test]
fn test_llm_tool_scale_notes_and_lint_mix_topology() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();

    let scale_res = exec_get_scale_notes("F#".to_string(), "minor".to_string(), 4)
        .expect("get_scale_notes should succeed");
    let scale_json: serde_json::Value = serde_json::from_str(&scale_res).expect("valid JSON");
    let notes = scale_json["notes"].as_array().expect("notes array");
    assert_eq!(notes[0].as_str(), Some("F#4"));

    let bad_mix_code = r"
        filt = LadderFilter(cutoff: 20hz);
        comp = Compressor(ratio: 4.0);
        kick > comp;
    ";
    let lint_res =
        exec_lint_mix_topology(bad_mix_code.to_string()).expect("lint_mix_topology should succeed");
    let lint_json: serde_json::Value = serde_json::from_str(&lint_res).expect("valid JSON");
    let findings = lint_json["findings"].as_array().expect("findings array");
    assert!(
        findings.len() >= 2,
        "Should detect both W001 (20Hz lowpass trap) and W002 (unkeyed sidechain)"
    );
}

#[test]
fn test_submit_composition_enforces_tool_trace_and_syntax_validity() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_agent_session();

    // 1. Attempt to submit WITHOUT calling any exploration tool first -> MUST BE REJECTED
    let premature = exec_submit_composition(
        "Premature Test".to_string(),
        "Skipping tools".to_string(),
        "Should fail".to_string(),
        "lead = Saw().lpf(cutoff: 1200hz) > out;".to_string(),
    );
    assert!(
        premature.is_err(),
        "submit_composition must reject submissions when SESSION_TOOL_TRACE is empty"
    );
    let err_msg = premature.unwrap_err().to_string();
    assert!(
        err_msg.contains("REJECTED"),
        "Error should state REJECTED: {err_msg}"
    );

    // 2. Execute a real exploration tool first
    let compile_out = exec_compile_tonalang("lead = Saw().lpf(cutoff: 1200hz) > out;".to_string())
        .expect("compile_tonalang succeeds");
    assert_ne!(compile_out, "");
    assert!(!get_session_tool_trace().is_empty(), "expected non-empty");

    // 3. Attempt to submit invalid Tona syntax -> MUST BE REJECTED
    let invalid_syntax = exec_submit_composition(
        "Broken Syntax".to_string(),
        "Testing compiler gate".to_string(),
        "Should fail syntax check".to_string(),
        "lead = PolySynth {{{{ invalid syntax @@@@".to_string(),
    );
    assert!(
        invalid_syntax.is_err(),
        "submit_composition must reject code with syntax errors"
    );

    // 4. Submit valid Tona code (with legacy `> master` to verify canonicalization to `> out`)
    let valid_submission = exec_submit_composition(
        "Acid 303 & Sidechain".to_string(),
        "Added resonant 303 bassline in C minor".to_string(),
        "Created an acid bassline routed to out".to_string(),
        "acid = Saw().lpf(cutoff: 800hz) > master;".to_string(),
    );
    assert!(
        valid_submission.is_ok(),
        "Valid composition after tool exploration should be accepted: {valid_submission:?}"
    );

    let sub = get_session_submission().expect("submission should be recorded");
    assert_eq!(sub.summary, "Acid 303 & Sidechain");
    assert!(
        sub.code.contains("> out;"),
        "Legacy > master must be canonicalized to > out: {}",
        sub.code
    );
    assert!(
        sub.tools_called.len() >= 2,
        "Submission should include full tool trace"
    );
}

#[test]
fn test_tool_registry_creation() {
    let _registry = create_tonalang_tool_registry();
}
