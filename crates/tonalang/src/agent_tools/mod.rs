//! Agentic Music Co-Producer & Studio Graph Tools powered by `#[llm_tool]` and `agy-bridge`.

use std::collections::BTreeMap;

use llm_tool::{ToolError, ToolRegistry, llm_tool};
use serde::{Deserialize, Serialize};

use crate::{
    analysis::AudioAnalyzer,
    ast::Statement,
    compile,
    formatter::tona_fmt,
    lens::{devices::extract_track_device_chain, extract_document_lens},
    module_registry, parse_script,
    prompts::{AgentTaskMode, sanitize_untrusted_prompt_text},
    runtime::AudioRuntime,
    theory::get_scale_intervals,
    types::{Diagnostic, constants::SEVERITY_ERROR},
    workspace::TonaWorkspace,
};

/// Compile-time validated `md-tmpl` templates bundled in `prompts/root/` (`M7.6`).
pub mod root_prompts {
    use md_tmpl::include_template;
    include_template!("prompts/root/inline_edit.tmpl.md");
    include_template!("prompts/root/agent_system.tmpl.md");
    include_template!("prompts/root/tools.tmpl.md");
}

pub use root_prompts::{agent_system::AgentRole, tools::ToolCategory};

mod types;
pub use types::*;

/// Live workspace state backing the `M7.2` `#[llm_tool]` studio co-producer tools.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioWorkspaceState {
    pub rev: u64,
    pub files: BTreeMap<String, String>,
    pub staged_patches: Vec<ProposedAgentPatch>,
}

impl Default for StudioWorkspaceState {
    fn default() -> Self {
        Self::new(
            r#"bpm: 128
root: C2
scale: #minor
"#,
            1,
        )
    }
}

impl StudioWorkspaceState {
    #[must_use]
    pub fn new(main_source: impl Into<String>, rev: u64) -> Self {
        let mut files = BTreeMap::new();
        files.insert("main.tona".to_string(), main_source.into());
        Self {
            rev: rev.max(1),
            files,
            staged_patches: Vec::new(),
        }
    }

    #[must_use]
    pub fn from_workspace(workspace: &TonaWorkspace, rev: u64) -> Self {
        let mut state = Self::new(workspace.master_source.clone(), rev);
        for t in &workspace.manifest.tracks {
            if let Some(src) = workspace.track_sources.get(&t.id) {
                let p = if t.source_file.trim().is_empty() {
                    format!("tracks/{}.tona", t.id)
                } else {
                    t.source_file.clone()
                };
                state.files.insert(p, src.clone());
            }
        }
        for (id, src) in &workspace.track_sources {
            if !state
                .files
                .keys()
                .any(|k| k == id || k.ends_with(&format!("/{id}.tona")))
            {
                let is_vs = std::path::Path::new(id).extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
                });
                let p = if is_vs {
                    id.clone()
                } else {
                    format!("tracks/{id}.tona")
                };
                state.files.insert(p, src.clone());
            }
        }
        state
    }

    #[must_use]
    pub fn with_file(mut self, path: impl Into<String>, content: impl Into<String>) -> Self {
        self.files.insert(path.into(), content.into());
        self
    }

    pub fn upsert_file(&mut self, path: impl Into<String>, content: impl Into<String>) {
        self.files.insert(path.into(), content.into());
        self.rev += 1;
    }

    #[must_use]
    pub fn list_workspace_files(&self) -> WorkspaceFileListReport {
        let mut files: Vec<WorkspaceFileEntry> = self
            .files
            .iter()
            .map(|(p, s)| WorkspaceFileEntry {
                path: p.clone(),
                line_count: s.lines().count().max(usize::from(!s.is_empty())),
                byte_len: s.len(),
            })
            .collect();
        files.sort_by(|a, b| {
            (b.path == "main.tona")
                .cmp(&(a.path == "main.tona"))
                .then_with(|| a.path.cmp(&b.path))
        });
        WorkspaceFileListReport {
            rev: self.rev,
            files,
        }
    }

    /// # Errors
    /// Returns an error if `path` does not exist or the line range is out of bounds.
    pub fn read_workspace_file(
        &self,
        path: &str,
        start_line: Option<usize>,
        end_line: Option<usize>,
    ) -> Result<WorkspaceFileReadReport, String> {
        let (resolved_path, source) = self.resolve_file(path)?;
        let raw_lines: Vec<&str> = source.lines().collect();
        let total_lines = raw_lines.len();
        let max_line = total_lines.max(1);
        let start = start_line.unwrap_or(1);
        let end = end_line.unwrap_or(max_line);
        if start < 1 || end < start || start > max_line || end > max_line {
            return Err(format!(
                "Invalid line range {start}..={end} for '{path}' ({total_lines} lines)"
            ));
        }
        let (mut lines, mut numbered_buf) = (Vec::new(), Vec::new());
        if total_lines > 0 {
            for (idx, &line_str) in raw_lines
                .iter()
                .enumerate()
                .skip(start - 1)
                .take(end - start + 1)
            {
                let line_number = idx + 1;
                numbered_buf.push(format!("{line_number}: {line_str}"));
                lines.push(NumberedLineEntry {
                    line_number,
                    text: line_str.to_string(),
                });
            }
        }
        Ok(WorkspaceFileReadReport {
            path: resolved_path,
            rev: self.rev,
            start_line: start,
            end_line: end,
            total_lines,
            numbered_lines: numbered_buf.join("\n"),
            lines,
            ast_summary: summarize_file_ast(source),
        })
    }

    #[must_use]
    pub fn get_arrangement_and_mix_summary(&self) -> ArrangementAndMixSummary {
        let main_src = self.files.get("main.tona").map_or("", String::as_str);
        let main_lens = extract_document_lens(main_src);
        let (mut tracks, mut sections, mut song_rows, mut mix_rows, mut live_rows) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut ordered_paths: Vec<String> = self.files.keys().cloned().collect();
        ordered_paths.sort_by(|a, b| {
            (b == "main.tona")
                .cmp(&(a == "main.tona"))
                .then_with(|| a.cmp(b))
        });

        for file_path in &ordered_paths {
            let Some(src) = self.files.get(file_path) else {
                continue;
            };
            let lens = extract_document_lens(src);
            for inst in &lens.instruments {
                if tracks
                    .iter()
                    .any(|t: &WorkspaceTrackSummary| t.track_id == inst.instrument_id)
                {
                    continue;
                }
                let (constructor, device_chain) =
                    match extract_track_device_chain(src, &inst.instrument_id) {
                        Ok(chain) => {
                            let mut devs: Vec<String> =
                                chain.devices.iter().map(|d| d.full_call.clone()).collect();
                            for fx in &inst.effects {
                                if !devs.iter().any(|d| d.contains(&fx.effect_id)) {
                                    devs.push(format!(".{}", fx.effect_id));
                                }
                            }
                            (chain.base_constructor, devs)
                        }
                        Err(err) => {
                            tracing::debug!(
                                track_id = %inst.instrument_id,
                                error = %err,
                                "Device chain extraction fell back to lens instrument summary"
                            );
                            (
                                inst.module_type.clone(),
                                inst.effects
                                    .iter()
                                    .map(|e| format!(".{}", e.effect_id))
                                    .collect(),
                            )
                        }
                    };
                tracks.push(WorkspaceTrackSummary {
                    track_id: inst.instrument_id.clone(),
                    file_path: file_path.clone(),
                    constructor,
                    device_chain,
                });
            }
            for sec in &lens.sections {
                let head = src
                    .get(sec.statement_span.start_byte..)
                    .unwrap_or("")
                    .trim_start();
                if head.starts_with("song")
                    || head.starts_with("mix")
                    || head.starts_with("live")
                    || sec.name.starts_with("Section ")
                {
                    continue;
                }
                let norm = format!(
                    "#{}",
                    sec.name
                        .trim_start_matches('#')
                        .split_whitespace()
                        .next()
                        .unwrap_or(&sec.name)
                );
                if !sections
                    .iter()
                    .any(|s: &WorkspaceSectionSummary| s.name == norm)
                {
                    sections.push(WorkspaceSectionSummary {
                        name: norm,
                        start_beat: sec.start_beat,
                        duration_beats: sec.duration_beats,
                        active_instruments: sec.active_instruments.clone(),
                    });
                }
            }
            match parse_script(src) {
                Ok(program) => {
                    for stmt in &program.body {
                        match stmt {
                            Statement::Song(b) => {
                                song_rows.extend(b.rows.iter().map(|r| format_song_row(src, r)));
                            }
                            Statement::Mix(b) => {
                                mix_rows.extend(b.rows.iter().map(|row| WorkspaceMixRowSummary {
                                    target: row.target.clone(),
                                    gain_db: row.gain_db,
                                    pan: row.pan(),
                                    muted: row.is_muted(),
                                    sends:
                                        row.sends().map(|s| (s.bus.clone(), s.gain_db)).collect(),
                                    color: row.color().map(str::to_string),
                                }));
                            }
                            Statement::Live(b) => {
                                for row in &b.rows {
                                    let rep = if row.repeats > 1 {
                                        format!(" x{}", row.repeats)
                                    } else {
                                        String::new()
                                    };
                                    live_rows
                                        .push(format!("#{}{rep} then {}", row.section, row.then));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(diags) => {
                    tracing::debug!(
                        file = %file_path,
                        diagnostic_count = diags.len(),
                        "Skipping top-level block summary for unparseable workspace file"
                    );
                }
            }
        }
        let compile_res = compile_workspace_candidate(&self.files);
        ArrangementAndMixSummary {
            rev: self.rev,
            bpm: main_lens.bpm,
            root: main_lens.root,
            scale: main_lens.scale,
            tracks,
            sections,
            song_rows,
            mix_rows,
            live_rows,
            diagnostics: compile_res.diagnostics,
        }
    }

    #[must_use]
    pub fn query_module_registry(&self, category: &str, query: &str) -> ModuleRegistryQueryReport {
        query_module_registry_catalog(category, query)
    }

    /// # Errors
    /// Returns a [`ProposedEditRejection`] if revision mismatches, `path` or line range is invalid, or compilation fails.
    pub fn propose_workspace_edit(
        &mut self,
        path: &str,
        base_rev: u64,
        start_line: usize,
        end_line: usize,
        replacement: &str,
        explanation: &str,
    ) -> Result<ProposedAgentPatch, ProposedEditRejection> {
        if base_rev != self.rev {
            return Err(single_diag_rejection(
                path.to_string(),
                base_rev,
                self.rev,
                1,
                format!(
                    "Revision conflict on '{path}': base_rev={base_rev} != current rev={}",
                    self.rev
                ),
            ));
        }
        let (resolved_path, original_source) = match self.resolve_file(path) {
            Ok((p, s)) => (p, s.to_string()),
            Err(msg) => {
                return Err(single_diag_rejection(
                    path.to_string(),
                    base_rev,
                    self.rev,
                    1,
                    msg,
                ));
            }
        };

        let raw_candidate = match apply_line_range_replacement(
            &original_source,
            start_line,
            end_line,
            replacement,
        ) {
            Ok(c) => c,
            Err(reason) => {
                return Err(single_diag_rejection(
                    resolved_path.clone(),
                    base_rev,
                    self.rev,
                    start_line.max(1),
                    format!(
                        "Invalid line range {start_line}..={end_line} on '{resolved_path}': {reason}"
                    ),
                ));
            }
        };
        let mut candidate_files = self.files.clone();
        candidate_files.insert(resolved_path.clone(), raw_candidate.clone());

        let has_in_memory_imports = candidate_files.len() > 1
            && !crate::workspace::discover_tracks_from_main_imports(&raw_candidate).is_empty();
        let raw_file_diags = if has_in_memory_imports {
            Vec::new()
        } else {
            compile(&raw_candidate).diagnostics
        };
        let raw_errors = merge_error_diagnostics(
            &raw_file_diags,
            &compile_workspace_candidate(&candidate_files).diagnostics,
        );
        if !raw_errors.is_empty() {
            return Err(build_rejection(
                &resolved_path,
                base_rev,
                self.rev,
                raw_errors,
            ));
        }

        let formatted_source = tona_fmt(&raw_candidate);
        candidate_files.insert(resolved_path.clone(), formatted_source.clone());

        let fmt_ws_compile = compile_workspace_candidate(&candidate_files);
        let fmt_file_compile = if has_in_memory_imports {
            None
        } else {
            Some(compile(&formatted_source))
        };
        let fmt_file_diags = fmt_file_compile
            .as_ref()
            .map_or(&[][..], |r| r.diagnostics.as_slice());
        let fmt_errors = merge_error_diagnostics(fmt_file_diags, &fmt_ws_compile.diagnostics);
        if !fmt_errors.is_empty() {
            return Err(build_rejection(
                &resolved_path,
                base_rev,
                self.rev,
                fmt_errors,
            ));
        }

        let graph = fmt_ws_compile
            .graph
            .or_else(|| fmt_file_compile.and_then(|r| r.graph))
            .ok_or_else(|| ProposedEditRejection {
                path: resolved_path.clone(),
                base_rev,
                current_rev: self.rev,
                message: "Compiled graph was None despite zero error diagnostics".to_string(),
                diagnostics: Vec::new(),
            })?;

        let (event_count, bpm, sr) = (graph.events.len(), graph.bpm.max(20.0), 22_050.0_f32);
        let mut rt = AudioRuntime::new(sr);
        rt.enable_spectrum = false;
        rt.load_graph(graph, false);
        let (left, right) = rt.render_offline(2.0);
        let analysis = AudioAnalyzer::analyze_samples(&left, &right, sr, bpm);

        let patch = ProposedAgentPatch {
            path: resolved_path.clone(),
            base_rev,
            start_line,
            end_line,
            explanation: explanation.to_string(),
            unified_diff: build_unified_diff(&resolved_path, &original_source, &formatted_source),
            original_source,
            formatted_source,
            peak_dbfs: analysis.peak_db_l.max(analysis.peak_db_r),
            lufs: analysis.integrated_lufs,
            event_count,
            diagnostics: fmt_ws_compile.diagnostics,
        };
        self.staged_patches.push(patch.clone());
        Ok(patch)
    }

    /// Recomposes a single canonical `main.tona` across `self.files` via
    /// [`crate::workspace::lanes::join_lane_files`].
    #[must_use]
    pub fn recompose_main_vs(&self) -> String {
        recompose_main_vs_from_workspace_files(&self.files, None)
    }

    /// Recomposes a single canonical `main.tona` previewing `patch` via
    /// [`crate::workspace::lanes::join_lane_files`].
    #[must_use]
    pub fn recompose_main_vs_with_patch(&self, patch: &ProposedAgentPatch) -> String {
        recompose_main_vs_from_workspace_files(
            &self.files,
            Some((patch.path.as_str(), patch.formatted_source.as_str())),
        )
    }

    /// # Errors
    /// Returns an error if `patch_index` is out of bounds.
    pub fn apply_staged_patch(&mut self, patch_index: usize) -> Result<u64, String> {
        let patch = self
            .staged_patches
            .get(patch_index)
            .cloned()
            .ok_or_else(|| format!("Staged patch index {patch_index} out of bounds"))?;
        let recomposed_opt = (patch.path != "main.tona").then(|| {
            recompose_main_vs_from_workspace_files(
                &self.files,
                Some((patch.path.as_str(), patch.formatted_source.as_str())),
            )
        });
        self.files.insert(patch.path, patch.formatted_source);
        if let Some(recomposed) = recomposed_opt
            && let Some(cur_main) = self.files.get("main.tona")
            && crate::workspace::discover_tracks_from_main_imports(cur_main).is_empty()
            && !extract_document_lens(cur_main).instruments.is_empty()
        {
            self.files.insert(String::from("main.tona"), recomposed);
        }
        self.rev += 1;
        Ok(self.rev)
    }

    fn resolve_file<'a>(&'a self, requested: &str) -> Result<(String, &'a str), String> {
        let clean = requested.trim();
        if let Some((k, v)) = self.files.get_key_value(clean) {
            return Ok((k.clone(), v.as_str()));
        }
        let stem = clean
            .trim_start_matches("tracks/")
            .trim_end_matches(".tona");
        for (k, v) in &self.files {
            if k.ends_with(clean)
                || k.trim_start_matches("tracks/")
                    .trim_end_matches(".tona")
                    .eq_ignore_ascii_case(stem)
            {
                return Ok((k.clone(), v.as_str()));
            }
        }
        Err(format!("Workspace file '{requested}' not found"))
    }
}

mod catalog_and_lint;
mod direct_and_listen;
mod exec;
mod legacy_tools;
mod live_registry;
mod pluggable_runtime;
mod session;
mod workspace_helpers;
pub use catalog_and_lint::*;
pub use direct_and_listen::*;
pub use exec::*;
pub use legacy_tools::*;
pub use live_registry::{
    MAX_LIVE_AGENT_SESSIONS, contains_coproducer_live_session, touch_coproducer_session_bounded,
};
pub(crate) use live_registry::{
    cancel_live_session_inner, clear_live_session_inner, live_session_history_inner,
    run_live_session_with_config_inner,
};
pub use pluggable_runtime::{
    ErasedAgyAgent, ErasedAgyBridge, OpenAiCompatibleToolClient, has_custom_coproducer_agy_bridge,
    install_coproducer_agy_bridge, install_coproducer_agy_runtime, is_openai_v1_endpoint_url,
    reset_coproducer_agy_bridge,
};
pub use session::{
    SessionBoundTool, WorkspaceToolSession, WorkspaceToolSessionHandle, active_workspace_session,
    get_active_workspace_state, get_session_submission, get_session_tool_trace,
    get_staged_workspace_patches, query_module_registry_catalog, reset_agent_session,
    set_active_workspace_state, sync_thread_workspace_session,
};
use session::{TASK_WORKSPACE_SESSION, push_tool_trace, to_tool_json};
pub use workspace_helpers::recompose_main_vs_from_workspace_files;
use workspace_helpers::{
    apply_line_range_replacement, build_rejection, build_unified_diff, compile_workspace_candidate,
    format_song_row, merge_error_diagnostics, summarize_file_ast,
};

fn single_diag_rejection(
    path: String,
    base_rev: u64,
    current_rev: u64,
    line: usize,
    message: String,
) -> ProposedEditRejection {
    ProposedEditRejection {
        path,
        base_rev,
        current_rev,
        diagnostics: vec![Diagnostic::new(message.clone(), line, 1, SEVERITY_ERROR)],
        message,
    }
}
