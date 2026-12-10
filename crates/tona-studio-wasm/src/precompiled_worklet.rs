//! Cached off-real-time `.tona` graph compiler for `AudioWorklet` handoff (`ML.106c`).

use alloc::{collections::VecDeque, format, string::String, vec::Vec};
use core::cell::RefCell;

use serde::{Deserialize, Serialize};
use tonalang::{
    CompileResult, compile,
    lens::compile_cached_arc,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
};

use crate::{opfs_store::normalize_project_id, worker::WasmStudioWorker};

/// Wire schema version (`1`) matching `tonband_wasm::PRECOMPILED_SCRIPT_SCHEMA_VERSION`.
pub const PRECOMPILED_SCRIPT_SCHEMA_VERSION: u32 = 1;

const MAX_CACHED_WORKLET_GRAPHS: usize = 4;
const MAX_CACHED_GRAPH_JSON_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_CACHE_PROJECT_ID: &str = "default_project";
const INTERNAL_SPAN_INDEX_ID_KEY: &str = "__span_index_id";
const FALLBACK_SERIALIZE_ERROR_JSON: &str =
    r#"{"ok":false,"error":"Failed to serialize WorkletCompileResponse","cache_hit":false}"#;

/// Precompiled graph envelope matching `tonband_wasm::PrecompiledScriptPayload`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrecompiledScriptPayload {
    /// Wire schema version (`1`).
    pub schema_version: u32,
    /// Evaluated DSP node topology, routing connections, and scheduled events.
    pub graph: CompiledGraph,
    /// Formatted non-fatal compiler diagnostic messages (`"<severity>: <message>"`).
    pub diagnostics: Vec<String>,
}

/// Strongly-typed response serialized by [`crate::tona_studio_wasm_compile_worklet_graph_json`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkletCompileResponse {
    /// Whether `.tona` compilation succeeded without error-severity diagnostics.
    pub ok: bool,
    /// Serialized [`PrecompiledScriptPayload`] JSON when `ok == true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compiled_graph_json: Option<String>,
    /// Formatted error string when `ok == false` (leaves `AudioWorklet` LKG graph untouched).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Whether the request was satisfied without running a fresh `tonalang::compile` pass.
    pub cache_hit: bool,
}

#[derive(Debug, Clone)]
struct CachedWorkletGraphEntry {
    project_id: String,
    source: String,
    compiled_graph_json: String,
}

std::thread_local! {
    static LAST_COMPILED_WORKLET_CACHE: RefCell<VecDeque<CachedWorkletGraphEntry>> =
        const { RefCell::new(VecDeque::new()) };
}

fn canonical_cache_project_id(raw_project_id: &str) -> String {
    let trimmed = raw_project_id.trim();
    if trimmed.is_empty() {
        String::from(DEFAULT_CACHE_PROJECT_ID)
    } else {
        normalize_project_id(trimmed)
    }
}

fn lookup_cached_graph_json(project_id: &str, source: &str) -> Option<String> {
    LAST_COMPILED_WORKLET_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let pos = cache
            .iter()
            .position(|entry| entry.project_id == project_id && entry.source == source)?;
        let entry = cache.remove(pos)?;
        let json = entry.compiled_graph_json.clone();
        cache.push_back(entry);
        Some(json)
    })
}

fn store_cached_graph_json(project_id: &str, source: &str, compiled_graph_json: &str) {
    if compiled_graph_json.len() > MAX_CACHED_GRAPH_JSON_BYTES {
        return;
    }
    LAST_COMPILED_WORKLET_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.retain(|entry| !(entry.project_id == project_id && entry.source == source));
        while cache.len() >= MAX_CACHED_WORKLET_GRAPHS {
            cache.pop_front();
        }
        cache.push_back(CachedWorkletGraphEntry {
            project_id: String::from(project_id),
            source: String::from(source),
            compiled_graph_json: String::from(compiled_graph_json),
        });
    });
}

fn worker_holds_matching_compiled_graph(
    worker: Option<&WasmStudioWorker>,
    raw_project_id: &str,
    norm_project_id: &str,
    source: &str,
) -> bool {
    let Some(w) = worker else {
        return false;
    };
    if source.trim().is_empty() {
        return false;
    }
    let project_matches = raw_project_id.trim().is_empty() || w.project_id == norm_project_id;
    let has_compiled_graph = w.active_span_index_dirty || !w.active_span_index.is_empty();
    project_matches && has_compiled_graph && w.core.state().code_text == source
}

/// Clears cached precompiled worklet payloads after a sidecar `patches/*.tonarack.json` update.
pub(crate) fn invalidate_worklet_compile_cache() {
    LAST_COMPILED_WORKLET_CACHE.with(|cell| cell.borrow_mut().clear());
}

fn pack_compile_result(
    compiled: &CompileResult,
    norm_project_id: &str,
    source: &str,
    from_worker_cache: bool,
    workspace_files: Option<&alloc::collections::BTreeMap<String, String>>,
) -> WorkletCompileResponse {
    let diagnostics: Vec<String> = compiled
        .diagnostics
        .iter()
        .map(|d| format!("{}: {}", d.severity, d.message))
        .collect();
    let has_errors = compiled
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR);
    if has_errors {
        return WorkletCompileResponse {
            ok: false,
            compiled_graph_json: None,
            error: Some(format!(
                "Tona compilation failed: {}",
                diagnostics.join("; ")
            )),
            cache_hit: false,
        };
    }
    let Some(ref raw_graph) = compiled.graph else {
        return WorkletCompileResponse {
            ok: false,
            compiled_graph_json: None,
            error: Some(String::from("Tona produced no compiled graph")),
            cache_hit: false,
        };
    };
    let mut graph = raw_graph.clone();
    graph.section_time_scales.remove(INTERNAL_SPAN_INDEX_ID_KEY);
    if let Some(ws_files) = workspace_files {
        tonalang::lens::resolve_compiled_graph_patches_in_memory(&mut graph, ws_files);
    }
    let payload = PrecompiledScriptPayload {
        schema_version: PRECOMPILED_SCRIPT_SCHEMA_VERSION,
        graph,
        diagnostics,
    };
    match serde_json::to_string(&payload) {
        Ok(json) => {
            store_cached_graph_json(norm_project_id, source, &json);
            WorkletCompileResponse {
                ok: true,
                compiled_graph_json: Some(json),
                error: None,
                cache_hit: from_worker_cache,
            }
        }
        Err(err) => {
            tracing::error!("Failed to serialize PrecompiledScriptPayload: {err}");
            WorkletCompileResponse {
                ok: false,
                compiled_graph_json: None,
                error: Some(format!(
                    "Failed to serialize PrecompiledScriptPayload: {err}"
                )),
                cache_hit: false,
            }
        }
    }
}

/// Compiles `source` for `project_id` off the real-time thread, returning a cached payload in
/// $O(1)$ on repeated or active-worker-matching sources.
#[must_use]
pub(crate) fn compile_worklet_graph_with_worker(
    source: &str,
    project_id: &str,
    active_worker: Option<&WasmStudioWorker>,
) -> WorkletCompileResponse {
    let norm_pid = canonical_cache_project_id(project_id);
    let has_custom_resolution =
        active_worker.is_some_and(WasmStudioWorker::has_custom_host_resolution);
    if !has_custom_resolution && let Some(cached_json) = lookup_cached_graph_json(&norm_pid, source)
    {
        return WorkletCompileResponse {
            ok: true,
            compiled_graph_json: Some(cached_json),
            error: None,
            cache_hit: true,
        };
    }
    if has_custom_resolution && let Some(w) = active_worker {
        let resolved = w.compile_with_host_resolution(source);
        return pack_compile_result(
            &resolved,
            &norm_pid,
            source,
            false,
            Some(&w.core.state().workspace_files),
        );
    }
    let ws_files = active_worker.map(|w| &w.core.state().workspace_files);
    if let Some(ws) = ws_files {
        if worker_holds_matching_compiled_graph(active_worker, project_id, &norm_pid, source) {
            let cached_arc = tonalang::lens::compile_cached_arc_with_virtual_files(source, ws);
            return pack_compile_result(&cached_arc, &norm_pid, source, true, Some(ws));
        }
        let fresh = tonalang::compile_with_virtual_files(source, ws);
        return pack_compile_result(&fresh, &norm_pid, source, false, Some(ws));
    }
    if worker_holds_matching_compiled_graph(active_worker, project_id, &norm_pid, source) {
        let cached_arc = compile_cached_arc(source);
        return pack_compile_result(&cached_arc, &norm_pid, source, true, None);
    }
    let fresh = compile(source);
    pack_compile_result(&fresh, &norm_pid, source, false, None)
}

/// Serializes a [`WorkletCompileResponse`] to JSON with logged error handling.
#[must_use]
pub(crate) fn serialize_worklet_compile_response(resp: &WorkletCompileResponse) -> String {
    match serde_json::to_string(resp) {
        Ok(json) => json,
        Err(err) => {
            tracing::error!("serialize_worklet_compile_response failed: {err}");
            String::from(FALLBACK_SERIALIZE_ERROR_JSON)
        }
    }
}

#[cfg(test)]
mod tests {
    use tona_studio_protocol::{
        command::{ClientEnvelope, StudioCommand},
        ids::ClientSeq,
        intent::StudioIntent,
    };

    use super::*;
    use crate::{tona_studio_wasm_compile_worklet_graph_json, tona_studio_wasm_init_for_project};

    fn clear_thread_cache() {
        LAST_COMPILED_WORKLET_CACHE.with(|cell| cell.borrow_mut().clear());
    }

    fn parse_response(raw: &str) -> WorkletCompileResponse {
        serde_json::from_str(raw).expect("valid WorkletCompileResponse JSON")
    }

    fn parse_payload(resp: &WorkletCompileResponse) -> PrecompiledScriptPayload {
        let json = resp.compiled_graph_json.as_deref().expect("payload JSON");
        serde_json::from_str(json).expect("valid PrecompiledScriptPayload JSON")
    }

    #[test]
    fn test_compile_worklet_graph_cold_compile_and_repeat_cache_hit() {
        let _guard = crate::TEST_GLOBAL_WORKER_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_thread_cache();
        tona_studio_wasm_init_for_project("ml106c_alpha");
        let src = r#"bpm: 132
kick = Drum(#kick)
lead = PolySynth(cutoff: 1.4khz)
#main 2bars {
  kick [X _ _ _  X _ _ _]
  lead [C4 E4 G4 B4]
}
"#;

        let cold = parse_response(&tona_studio_wasm_compile_worklet_graph_json(
            src,
            "ml106c_alpha",
        ));
        assert!(cold.ok, "unexpected error: {:?}", cold.error);
        assert!(!cold.cache_hit && cold.error.is_none());
        let payload = parse_payload(&cold);
        assert_eq!(payload.schema_version, PRECOMPILED_SCRIPT_SCHEMA_VERSION);
        assert_eq!(payload.graph.bpm, 132.0);
        assert!(!payload.graph.nodes.is_empty() && !payload.graph.events.is_empty());
        assert!(
            !payload
                .graph
                .section_time_scales
                .contains_key(INTERNAL_SPAN_INDEX_ID_KEY)
        );

        let warm = parse_response(&tona_studio_wasm_compile_worklet_graph_json(
            src,
            "ml106c_alpha",
        ));
        assert!(warm.ok && warm.cache_hit);
        assert_eq!(warm.compiled_graph_json, cold.compiled_graph_json);
    }

    #[test]
    fn test_compile_worklet_graph_reuses_active_studio_worker_compiled_graph() {
        clear_thread_cache();
        let mut worker = WasmStudioWorker::for_project("ml106c_worker_reuse");
        let src = r#"bpm: 124
bass = PolySynth()
#groove 1bars {
  bass [C2 G2]
}
"#;
        let env = ClientEnvelope {
            client_seq: ClientSeq(1),
            base_rev: worker.core.state().revision,
            command: StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
                new_text: String::from(src),
            }),
        };
        let _resp = worker.process_envelope(&env);

        let reused = compile_worklet_graph_with_worker(src, "ml106c_worker_reuse", Some(&worker));
        assert!(reused.ok, "unexpected error: {:?}", reused.error);
        assert!(reused.cache_hit);
        let payload = parse_payload(&reused);
        assert_eq!(payload.schema_version, PRECOMPILED_SCRIPT_SCHEMA_VERSION);
        assert_eq!(payload.graph.bpm, 124.0);
    }

    #[test]
    fn test_compile_worklet_graph_error_preserves_cached_last_known_good_and_bounds_lru() {
        let _guard = crate::TEST_GLOBAL_WORKER_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_thread_cache();
        tona_studio_wasm_init_for_project("ml106c_err_proj");
        let good_src = r#"bpm: 128
kick = Drum(#kick)
kick [X _ _ _]
"#;
        let first = parse_response(&tona_studio_wasm_compile_worklet_graph_json(
            good_src,
            "ml106c_err_proj",
        ));
        assert!(first.ok, "unexpected error: {:?}", first.error);
        assert!(!first.cache_hit);

        let broken = r#"bpm: 128
kick = ((( @@@ unclosed syntax error
"#;
        let err_resp = parse_response(&tona_studio_wasm_compile_worklet_graph_json(
            broken,
            "ml106c_err_proj",
        ));
        assert!(!err_resp.ok && !err_resp.cache_hit && err_resp.compiled_graph_json.is_none());
        let err_msg = err_resp.error.as_deref().expect("error text present");
        assert!(
            err_msg.starts_with("Tona compilation failed:"),
            "got: {err_msg}"
        );

        let cached_lkg = parse_response(&tona_studio_wasm_compile_worklet_graph_json(
            good_src,
            "ml106c_err_proj",
        ));
        assert!(cached_lkg.ok && cached_lkg.cache_hit);

        for idx in 0..=MAX_CACHED_WORKLET_GRAPHS {
            let s = format!(
                r#"bpm: {}
kick = Drum(#kick)
kick [X _ _ _]
"#,
                100 + idx
            );
            let r = parse_response(&tona_studio_wasm_compile_worklet_graph_json(
                &s,
                "ml106c_err_proj",
            ));
            assert!(r.ok && !r.cache_hit);
        }
        LAST_COMPILED_WORKLET_CACHE
            .with(|cell| assert_eq!(cell.borrow().len(), MAX_CACHED_WORKLET_GRAPHS));
        let evicted = parse_response(&tona_studio_wasm_compile_worklet_graph_json(
            good_src,
            "ml106c_err_proj",
        ));
        assert!(evicted.ok && !evicted.cache_hit);
    }
}
