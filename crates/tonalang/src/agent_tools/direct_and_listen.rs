//! Direct `Tona` workspace editing (`edit_workspace_file`) and audio listening
//! (`listen_workspace_audio`) tools for the `agy-bridge` / `flm-agent` Co-Producer.

use llm_tool::{ToolError, llm_tool};
use serde::{Deserialize, Serialize};

use super::{
    AudioAnalyzer, AudioRuntime, StudioWorkspaceState, active_workspace_session,
    compile_workspace_candidate, get_active_workspace_state, push_tool_trace, to_tool_json,
};
use crate::{
    analysis::listening::{
        BarEnergyTrack, BarMeter, Finding, ListeningInputs, build_listening_report, extract_parts,
    },
    stem_export::build_muted_track_graph,
    types::{CompiledGraph, Diagnostic},
};

/// Strongly-typed report returned by `edit_workspace_file` when an edit is committed directly
/// to the workspace without staging a manual approval diff card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectWorkspaceEditReport {
    pub path: String,
    pub base_rev: u64,
    pub committed_rev: u64,
    pub start_line: usize,
    pub end_line: usize,
    pub explanation: String,
    pub formatted_source: String,
    pub unified_diff: String,
    pub peak_dbfs: f32,
    pub lufs: f32,
    pub event_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

/// Per-section acoustic summary returned inside [`WorkspaceListenReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceListenSectionSummary {
    pub name: String,
    pub start_bar: usize,
    pub end_bar: usize,
    pub loudness_lufs: f64,
    pub stereo_width: f64,
    pub parts_playing: Vec<String>,
    pub part_audibility: Vec<String>,
}

/// Strongly-typed listening and mix analysis report returned by `listen_workspace_audio`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceListenReport {
    pub rev: u64,
    pub section_filter: String,
    pub bpm: f64,
    pub duration_secs: f64,
    pub integrated_lufs: f32,
    pub peak_dbfs: f32,
    pub phase_correlation: f32,
    pub findings_count: usize,
    pub findings: Vec<Finding>,
    pub sections: Vec<WorkspaceListenSectionSummary>,
}

impl StudioWorkspaceState {
    /// Directly edits `path` at `base_rev` by replacing 1-based `start_line..=end_line` with
    /// `replacement`, enforcing optimistic concurrency control (`base_rev == self.rev`), formatting
    /// via `tona_fmt`, verifying zero compile errors, and committing the new source immediately to
    /// the workspace (`self.rev += 1`) without leaving a staged diff card in `self.staged_patches`.
    ///
    /// # Errors
    /// Returns a [`super::ProposedEditRejection`] if `base_rev != self.rev`, `path` or line range
    /// is invalid, or compilation fails.
    pub fn edit_workspace_file(
        &mut self,
        path: &str,
        base_rev: u64,
        start_line: usize,
        end_line: usize,
        replacement: &str,
        explanation: &str,
    ) -> Result<DirectWorkspaceEditReport, super::ProposedEditRejection> {
        let patch = self.propose_workspace_edit(
            path,
            base_rev,
            start_line,
            end_line,
            replacement,
            explanation,
        )?;
        // Remove the temporary staged entry pushed by propose_workspace_edit so a direct edit
        // never triggers a duplicate "Apply / Reject" staging card in the UI.
        if self.staged_patches.pop().is_none() {
            tracing::debug!("propose_workspace_edit completed without pushing a staged patch");
        }
        let recomposed_opt = (patch.path != "main.tona").then(|| {
            super::recompose_main_vs_from_workspace_files(
                &self.files,
                Some((patch.path.as_str(), patch.formatted_source.as_str())),
            )
        });
        self.files
            .insert(patch.path.clone(), patch.formatted_source.clone());
        if let Some(recomposed) = recomposed_opt
            && let Some(cur_main) = self.files.get("main.tona")
            && crate::workspace::discover_tracks_from_main_imports(cur_main).is_empty()
            && !crate::lens::extract_document_lens(cur_main)
                .instruments
                .is_empty()
        {
            self.files.insert(String::from("main.tona"), recomposed);
        }
        self.rev += 1;
        Ok(DirectWorkspaceEditReport {
            path: patch.path,
            base_rev: patch.base_rev,
            committed_rev: self.rev,
            start_line: patch.start_line,
            end_line: patch.end_line,
            explanation: patch.explanation,
            formatted_source: patch.formatted_source,
            unified_diff: patch.unified_diff,
            peak_dbfs: patch.peak_dbfs,
            lufs: patch.lufs,
            event_count: patch.event_count,
            diagnostics: patch.diagnostics,
        })
    }
}

/// # Errors
/// Returns a [`ToolError`] if `base_rev` mismatches, `path` or line range is invalid, or compilation fails.
pub fn run_edit_workspace_file(
    path: String,
    base_rev: u64,
    start_line: usize,
    end_line: usize,
    replacement: String,
    explanation: String,
) -> Result<DirectWorkspaceEditReport, ToolError> {
    let edit_result = active_workspace_session().with_workspace_mut(|ws| {
        ws.edit_workspace_file(
            &path,
            base_rev,
            start_line,
            end_line,
            &replacement,
            &explanation,
        )
    });
    match edit_result {
        Ok(r) => {
            let detail = format!(
                "{} rev={}->{} peak={:.1}dBFS lufs={:.1} events={}",
                r.path, r.base_rev, r.committed_rev, r.peak_dbfs, r.lufs, r.event_count
            );
            push_tool_trace("edit_workspace_file", "ok", detail);
            Ok(r)
        }
        Err(rejection) => {
            push_tool_trace("edit_workspace_file", "error", rejection.message.clone());
            Err(ToolError::new(
                serde_json::to_string(&rejection).unwrap_or_else(|err| {
                    tracing::warn!(error = %err, "Failed to serialize ProposedEditRejection");
                    rejection.message.clone()
                }),
            ))
        }
    }
}

/// # Errors
/// Returns a [`ToolError`] if `base_rev` mismatches, `path` or line range is invalid, or compilation fails.
pub fn exec_edit_workspace_file(
    path: String,
    base_rev: u64,
    start_line: usize,
    end_line: usize,
    replacement: String,
    explanation: String,
) -> Result<String, ToolError> {
    run_edit_workspace_file(
        path,
        base_rev,
        start_line,
        end_line,
        replacement,
        explanation,
    )
    .and_then(|r| to_tool_json(&r))
}

/// Directly edit `path` at `base_rev` by replacing 1-based `start_line` through `end_line` with `replacement` and `explanation`, formatting with `tona-fmt`, verifying zero compile errors, and committing the new Tona source into the workspace.
#[llm_tool(effect = "mutating", provenance = "workspace_local", sanitize)]
pub async fn edit_workspace_file(
    /// Target workspace file path (e.g. "main.tona" or "tracks/bass.tona")
    path: String,
    /// Expected active workspace revision number for optimistic concurrency control
    base_rev: u64,
    /// 1-based inclusive start line number to replace
    start_line: usize,
    /// 1-based inclusive end line number to replace
    end_line: usize,
    /// Replacement Tona lines
    replacement: String,
    /// Concise musical and DSP engineering summary of the change
    explanation: String,
) -> Result<DirectWorkspaceEditReport, ToolError> {
    let session = active_workspace_session();
    tokio::task::spawn_blocking(move || {
        super::TASK_WORKSPACE_SESSION.sync_scope(session, || {
            run_edit_workspace_file(
                path,
                base_rev,
                start_line,
                end_line,
                replacement,
                explanation,
            )
        })
    })
    .await
    .map_err(|join_err| ToolError::new(format!("Workspace edit worker join error: {join_err}")))?
}

type StereoBufferPair = (Vec<f32>, Vec<f32>);

fn render_bar_track_with_audio(
    graph: CompiledGraph,
    sample_rate: f32,
    duration_secs: f32,
) -> (BarEnergyTrack, StereoBufferPair) {
    let bpm = graph.bpm.max(20.0);
    let start_beat = graph.entry_beat.max(0.0);
    let mut rt = AudioRuntime::new(sample_rate);
    rt.enable_spectrum = false;
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(duration_secs.max(0.5));
    let mut meter = BarMeter::new(sample_rate, bpm, start_beat);
    meter.push(&left, &right);
    (meter.finish(), (left, right))
}

fn render_bar_track_only(
    graph: CompiledGraph,
    sample_rate: f32,
    duration_secs: f32,
) -> BarEnergyTrack {
    render_bar_track_with_audio(graph, sample_rate, duration_secs).0
}

/// # Errors
/// Returns a [`ToolError`] if the active workspace fails to compile.
pub fn run_listen_workspace_audio(
    section_filter: String,
) -> Result<WorkspaceListenReport, ToolError> {
    let ws = get_active_workspace_state();
    let compile_res = compile_workspace_candidate(&ws.files);
    let Some(graph) = compile_res.graph else {
        let msg = format!(
            "Workspace failed compilation ({} diagnostics)",
            compile_res.diagnostics.len()
        );
        push_tool_trace("listen_workspace_audio", "error", msg.clone());
        return Err(ToolError::new(msg));
    };

    let sample_rate = 22_050.0_f32;
    let bpm = graph.bpm.max(20.0);
    let start_beat = graph.entry_beat.max(0.0);
    let end_beat = graph.loop_length_beats.max(start_beat + 4.0);
    let duration_secs = (((end_beat - start_beat) * 60.0 / bpm) as f32).clamp(1.0, 60.0);

    let parts = extract_parts(&graph);
    let (mix_track, (left, right)) =
        render_bar_track_with_audio(graph.clone(), sample_rate, duration_secs);
    let analysis = AudioAnalyzer::analyze_samples(&left, &right, sample_rate, bpm);

    let rests: Vec<Option<BarEnergyTrack>> = parts
        .iter()
        .map(|part| {
            if part.sounds_in(start_beat, end_beat) {
                let muted = build_muted_track_graph(&graph, &part.id);
                Some(render_bar_track_only(muted, sample_rate, duration_secs))
            } else {
                None
            }
        })
        .collect();
    let solos: Vec<Option<BarEnergyTrack>> = vec![None; parts.len()];

    let listening = build_listening_report(&ListeningInputs {
        graph: &graph,
        parts: &parts,
        mix: &mix_track,
        rests: &rests,
        solos: &solos,
    });

    let filter_trimmed = section_filter.trim().to_ascii_lowercase();
    let filter_all = filter_trimmed.is_empty() || filter_trimmed == "all" || filter_trimmed == "*";

    let sections: Vec<WorkspaceListenSectionSummary> = listening
        .sections
        .iter()
        .filter(|s| {
            filter_all
                || s.span
                    .name
                    .to_ascii_lowercase()
                    .contains(filter_trimmed.trim_start_matches('#'))
        })
        .map(|s| WorkspaceListenSectionSummary {
            name: s.span.name.clone(),
            start_bar: s.span.start_bar + 1,
            end_bar: s.span.end_bar,
            loudness_lufs: s.loudness_lufs,
            stereo_width: s.stereo_width,
            parts_playing: s.parts_playing.clone(),
            part_audibility: s
                .levels
                .iter()
                .map(|l| {
                    format!(
                        "{}: {} ({:+.1} dB)",
                        l.part,
                        l.audibility.label(),
                        l.main_ratio_db.unwrap_or(0.0)
                    )
                })
                .collect(),
        })
        .collect();

    let findings: Vec<Finding> = listening
        .findings
        .into_iter()
        .filter(|f| {
            filter_all
                || f.section.as_ref().is_some_and(|sec| {
                    sec.to_ascii_lowercase()
                        .contains(filter_trimmed.trim_start_matches('#'))
                })
        })
        .collect();

    let report = WorkspaceListenReport {
        rev: ws.rev,
        section_filter,
        bpm: listening.bpm,
        duration_secs: listening.duration_secs,
        integrated_lufs: analysis.integrated_lufs,
        peak_dbfs: analysis.peak_db_l.max(analysis.peak_db_r),
        phase_correlation: analysis.phase_correlation,
        findings_count: findings.len(),
        findings,
        sections,
    };

    push_tool_trace(
        "listen_workspace_audio",
        "ok",
        format!(
            "rev={} lufs={:.1} peak={:.1}dBFS findings={}",
            report.rev, report.integrated_lufs, report.peak_dbfs, report.findings_count
        ),
    );
    Ok(report)
}

/// # Errors
/// Returns a [`ToolError`] if the active workspace fails to compile.
pub fn exec_listen_workspace_audio(section_filter: String) -> Result<String, ToolError> {
    run_listen_workspace_audio(section_filter).and_then(|report| to_tool_json(&report))
}

/// Render the active workspace audio and run the structural and acoustic listening report for `section_filter`, returning LUFS, peak dBFS, phase correlation, per-section part audibility, and advisory mix or arrangement findings.
#[llm_tool(effect = "read_only", provenance = "workspace_local", sanitize)]
pub async fn listen_workspace_audio(
    /// Section name filter or "all" to analyze the full arrangement
    section_filter: String,
) -> Result<WorkspaceListenReport, ToolError> {
    let session = active_workspace_session();
    tokio::task::spawn_blocking(move || {
        super::TASK_WORKSPACE_SESSION
            .sync_scope(session, || run_listen_workspace_audio(section_filter))
    })
    .await
    .map_err(|join_err| ToolError::new(format!("Audio render worker join error: {join_err}")))?
}
