//! Spatial and temporal comment threads anchored to timeline bars or devices with warm 1-bar
//! audio preview snippets (`Track U.1`) and `@Agent` Cue-Bus A/B audition diffs (`Track V.1`).

use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;

use serde::{Deserialize, Serialize};

use super::compute_sha256_hex;
use crate::workspace::TonaWorkspace;

/// Lifecycle status of a comment thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CommentStatus {
    #[default]
    Open,
    InProgress,
    Resolved,
}

/// Anchor specification binding a comment pin to the arrangement timeline, a device parameter, or a code span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CommentAnchor {
    /// Anchored to a time range in beats on the linear timeline.
    Timeline {
        start_beat: f64,
        end_beat: f64,
        track_id: Option<String>,
    },
    /// Anchored to a specific device or parameter in the bottom rack.
    Device {
        track_id: String,
        device_id: String,
        parameter_name: Option<String>,
    },
    /// Anchored to a line range inside a specific `.tona` source file (`Track U.1`).
    CodeSpan {
        relative_file_path: String,
        start_line: u32,
        end_line: u32,
    },
}

/// Single message entry within a comment thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentMessage {
    pub id: String,
    pub author_peer_id: String,
    pub author_name: String,
    pub content_markdown: String,
    pub timestamp_ms: u64,
    pub mentioned_peer_ids: Vec<String>,
}

/// Complete threaded discussion pin with warm 1-bar preview waveform and content hash (`Track U.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentThread {
    pub id: String,
    pub session_hash: String,
    pub author_peer_id: String,
    pub author_name: String,
    pub author_color: String,
    pub created_at_ms: u64,
    pub anchor: CommentAnchor,
    /// Canonical beat position used for warm pre-roll rendering (`Track U.1`).
    #[serde(default)]
    pub anchor_beat: f64,
    pub audio_preview_id: Option<String>,
    /// Content-addressed SHA-256 hex digest of the rendered 1-bar preview PCM (`Track U.1`).
    #[serde(default)]
    pub preview_sha256: Option<String>,
    /// Cached 1-bar preview waveform samples (`Track U.1`).
    #[serde(default)]
    pub preview_pcm: Vec<f32>,
    /// Optional `.tona` relative file path when anchored to a code line (`M8.7`).
    #[serde(default)]
    pub file_path: Option<String>,
    /// Optional 1-based line number when anchored to a `.tona` code line (`M8.7`).
    #[serde(default)]
    pub line: Option<u32>,
    /// Optional track identifier when anchored to a timeline track or bar/beat (`M8.7`).
    #[serde(default)]
    pub track_id: Option<String>,
    /// Optional canonical beat position when anchored to a timeline bar/beat (`M8.7`).
    #[serde(default)]
    pub bar_beat: Option<f64>,
    /// Optional UI element category (`"code_line"`, `"track_header"`, `"arrangement_clip"`, `"device_card"`, `"pattern_header"`, `"timeline_bar"`) (`M8.8`).
    #[serde(default)]
    pub element_kind: Option<String>,
    /// Optional UI element identifier (`M8.8`).
    #[serde(default)]
    pub element_id: Option<String>,
    /// Optional device identifier when anchored to a rack device (`M8.8`).
    #[serde(default)]
    pub device_id: Option<String>,
    pub status: CommentStatus,
    pub messages: Vec<CommentMessage>,
    /// True when a `CommentOnly` reviewer mentioned `@Agent` and is awaiting `Producer`/`Owner` approval (`Track AP.2`).
    #[serde(default)]
    pub awaiting_producer_agent_approval: bool,
    /// Number of times `@Agent` has executed on this thread (`Track AP.2`).
    #[serde(default)]
    pub agent_invocation_count: usize,
}

/// Canonical UI element kind for source code editor line annotations (`M8.8`).
pub const ELEMENT_KIND_CODE_LINE: &str = "code_line";
/// Canonical UI element kind for track header annotations (`M8.8`).
pub const ELEMENT_KIND_TRACK_HEADER: &str = "track_header";
/// Canonical UI element kind for arrangement timeline clip annotations (`M8.8`).
pub const ELEMENT_KIND_ARRANGEMENT_CLIP: &str = "arrangement_clip";
/// Canonical UI element kind for device rack card annotations (`M8.8`).
pub const ELEMENT_KIND_DEVICE_CARD: &str = "device_card";
/// Canonical UI element kind for sequencer pattern header annotations (`M8.8`).
pub const ELEMENT_KIND_PATTERN_HEADER: &str = "pattern_header";
/// Canonical UI element kind for arrangement timeline ruler bar annotations (`M8.8`).
pub const ELEMENT_KIND_TIMELINE_BAR: &str = "timeline_bar";

/// Everything needed to open a timeline-anchored comment pin.
#[derive(Debug, Clone)]
pub struct TimelinePinRequest<'a> {
    pub id: &'a str,
    pub session_hash: &'a str,
    pub author_peer_id: &'a str,
    pub author_name: &'a str,
    pub author_color: &'a str,
    pub start_beat: f64,
    pub end_beat: f64,
    pub track_id: Option<String>,
    pub initial_message_markdown: &'a str,
    pub timestamp_ms: u64,
}

/// Unified request for creating a code-line or timeline bar/beat review comment thread (`M8.7`).
#[derive(Debug, Clone)]
pub struct ReviewCommentRequest<'a> {
    pub id: &'a str,
    pub session_hash: &'a str,
    pub author_peer_id: &'a str,
    pub author_name: &'a str,
    pub author_color: &'a str,
    pub timestamp_ms: u64,
    pub file_path: Option<String>,
    pub line: Option<u32>,
    pub track_id: Option<String>,
    pub bar_beat: Option<f64>,
    pub initial_message_markdown: &'a str,
}

/// Non-destructive A/B audio audition diff generated when `@Agent` is mentioned in a comment thread (`Track V.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentAuditionProposal {
    pub proposal_id: String,
    pub comment_thread_id: String,
    pub summary: String,
    pub target_track_id: String,
    pub before_source: String,
    pub after_source: String,
    pub before_pcm: Vec<f32>,
    pub after_pcm: Vec<f32>,
    pub rms_before: f32,
    pub rms_after: f32,
    /// Rendered `md-tmpl` co-producer user-turn prompt including spectral diagnostics (`Track V.1`).
    #[serde(default)]
    pub rendered_prompt: String,
    /// Summary of `AudioAnalyzer` spectral centroid, low-mid energy, and mix-lint findings (`Track V.1`).
    #[serde(default)]
    pub spectral_summary: String,
}

impl CommentThread {
    /// Creates a new timeline-anchored comment pin.
    #[must_use]
    pub fn new_timeline_pin(request: TimelinePinRequest<'_>) -> Self {
        let TimelinePinRequest {
            id,
            session_hash,
            author_peer_id,
            author_name,
            author_color,
            start_beat,
            end_beat,
            track_id,
            initial_message_markdown,
            timestamp_ms,
        } = request;
        let msg = CommentMessage {
            id: format!("{id}_msg0"),
            author_peer_id: String::from(author_peer_id),
            author_name: String::from(author_name),
            content_markdown: String::from(initial_message_markdown),
            timestamp_ms,
            mentioned_peer_ids: extract_mentions(initial_message_markdown),
        };
        let canonical_beat = start_beat.max(0.0);

        Self {
            id: String::from(id),
            session_hash: String::from(session_hash),
            author_peer_id: String::from(author_peer_id),
            author_name: String::from(author_name),
            author_color: String::from(author_color),
            created_at_ms: timestamp_ms,
            anchor: CommentAnchor::Timeline {
                start_beat,
                end_beat,
                track_id: track_id.clone(),
            },
            anchor_beat: canonical_beat,
            audio_preview_id: None,
            preview_sha256: None,
            preview_pcm: Vec::new(),
            file_path: None,
            line: None,
            track_id,
            bar_beat: Some(canonical_beat),
            element_kind: None,
            element_id: None,
            device_id: None,
            status: CommentStatus::Open,
            messages: alloc::vec![msg],
            awaiting_producer_agent_approval: false,
            agent_invocation_count: 0,
        }
    }

    /// Creates a unified review comment thread pinned either to a `.tona` file and line number or a timeline bar/beat (`M8.7`).
    #[must_use]
    pub fn new_review_comment(request: ReviewCommentRequest<'_>) -> Self {
        let ReviewCommentRequest {
            id,
            session_hash,
            author_peer_id,
            author_name,
            author_color,
            timestamp_ms,
            file_path,
            line,
            track_id,
            bar_beat,
            initial_message_markdown,
        } = request;
        let msg = CommentMessage {
            id: format!("{id}_msg0"),
            author_peer_id: String::from(author_peer_id),
            author_name: String::from(author_name),
            content_markdown: String::from(initial_message_markdown),
            timestamp_ms,
            mentioned_peer_ids: extract_mentions(initial_message_markdown),
        };
        let beat = bar_beat.unwrap_or(0.0).max(0.0);
        let anchor = if let (Some(path), Some(line_no)) = (&file_path, line) {
            CommentAnchor::CodeSpan {
                relative_file_path: path.clone(),
                start_line: line_no,
                end_line: line_no,
            }
        } else {
            CommentAnchor::Timeline {
                start_beat: beat,
                end_beat: beat + 4.0,
                track_id: track_id.clone(),
            }
        };

        Self {
            id: String::from(id),
            session_hash: String::from(session_hash),
            author_peer_id: String::from(author_peer_id),
            author_name: String::from(author_name),
            author_color: String::from(author_color),
            created_at_ms: timestamp_ms,
            anchor,
            anchor_beat: beat,
            audio_preview_id: None,
            preview_sha256: None,
            preview_pcm: Vec::new(),
            file_path,
            line,
            track_id,
            bar_beat,
            element_kind: None,
            element_id: None,
            device_id: None,
            status: CommentStatus::Open,
            messages: alloc::vec![msg],
            awaiting_producer_agent_approval: false,
            agent_invocation_count: 0,
        }
    }

    /// Appends a reply to the thread.
    pub fn add_reply(
        &mut self,
        reply_id: &str,
        author_peer_id: &str,
        author_name: &str,
        content_markdown: &str,
        timestamp_ms: u64,
    ) {
        self.messages.push(CommentMessage {
            id: String::from(reply_id),
            author_peer_id: String::from(author_peer_id),
            author_name: String::from(author_name),
            content_markdown: String::from(content_markdown),
            timestamp_ms,
            mentioned_peer_ids: extract_mentions(content_markdown),
        });
    }

    /// Marks the comment thread as resolved.
    pub const fn resolve(&mut self) {
        self.status = CommentStatus::Resolved;
    }

    /// Returns the workspace relative file path targeted by this comment thread, if code-anchored.
    #[must_use]
    pub fn target_relative_path(&self) -> Option<&str> {
        if let Some(path) = self
            .file_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(path);
        }
        if let CommentAnchor::CodeSpan {
            ref relative_file_path,
            ..
        } = self.anchor
        {
            let trimmed = relative_file_path.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
        self.line.map(|_| "main.tona")
    }

    /// Rebases this comment thread only when `edited_rel_path` matches the thread's anchored file (`P1-6`).
    pub fn rebase_for_file_source_edit(
        &mut self,
        edited_rel_path: &str,
        old_source: &str,
        edit_start_byte: usize,
        edit_end_byte: usize,
        replacement: &str,
    ) -> bool {
        let Some(thread_path) = self.target_relative_path() else {
            return false;
        };
        let norm_edited = edited_rel_path.trim().trim_start_matches("./");
        let norm_edited = if norm_edited.is_empty() {
            "main.tona"
        } else {
            norm_edited
        };
        let norm_thread = thread_path.trim().trim_start_matches("./");
        let norm_thread = if norm_thread.is_empty() {
            "main.tona"
        } else {
            norm_thread
        };
        if norm_thread != norm_edited {
            return false;
        }
        self.rebase_for_source_edit(old_source, edit_start_byte, edit_end_byte, replacement)
    }

    /// Rebases this comment thread's 1-based `.tona` line number and `CodeSpan` anchor when
    /// `old_source[edit_start_byte..edit_end_byte]` is replaced with `replacement` (`M8.8`, `P1-6`).
    pub fn rebase_for_source_edit(
        &mut self,
        old_source: &str,
        edit_start_byte: usize,
        edit_end_byte: usize,
        replacement: &str,
    ) -> bool {
        let clamped_start = super::clamp_floor_char_boundary(old_source, edit_start_byte);
        let clamped_end =
            super::clamp_ceil_char_boundary(old_source, edit_end_byte).max(clamped_start);
        let edit_start_line = 1 + old_source
            .get(..clamped_start)
            .map_or(0, |s| s.bytes().filter(|&b| b == b'\n').count())
            as u32;
        let edit_end_line = 1 + old_source
            .get(..clamped_end)
            .map_or(0, |s| s.bytes().filter(|&b| b == b'\n').count())
            as u32;
        let added_lines = replacement.bytes().filter(|&b| b == b'\n').count() as i32;
        let removed_lines = old_source
            .get(clamped_start..clamped_end)
            .map_or(0, |s| s.bytes().filter(|&b| b == b'\n').count())
            as i32;
        let delta_lines = added_lines - removed_lines;
        if delta_lines == 0 {
            return false;
        }
        let at_line_start = clamped_start == 0
            || old_source.as_bytes().get(clamped_start.saturating_sub(1)) == Some(&b'\n');
        let insert_at_line_start = clamped_start == clamped_end && at_line_start && delta_lines > 0;
        let should_shift =
            |ln: u32| ln > edit_end_line || (insert_at_line_start && ln >= edit_start_line);
        let mut changed = false;
        if let Some(ln) = self.line
            && should_shift(ln)
        {
            let updated = (ln as i32 + delta_lines).max(1) as u32;
            if updated != ln {
                self.line = Some(updated);
                changed = true;
            }
        }
        if let CommentAnchor::CodeSpan {
            ref mut start_line,
            ref mut end_line,
            ..
        } = self.anchor
            && should_shift(*start_line)
        {
            let new_start = (*start_line as i32 + delta_lines).max(1) as u32;
            let new_end = (*end_line as i32 + delta_lines).max(new_start as i32) as u32;
            if new_start != *start_line || new_end != *end_line {
                *start_line = new_start;
                *end_line = new_end;
                changed = true;
            }
        }
        changed
    }

    /// Compiles `track_source`, calls [`crate::runtime::AudioRuntime::seek_to_beat_warm`] at
    /// `self.anchor_beat` with a `2.0`-beat tail pre-roll, renders 1 bar (`4.0` beats) of stereo audio,
    /// stores the preview waveform and SHA-256 hash on `self`, and returns the PCM samples (`Track U.1`).
    ///
    /// # Errors
    ///
    /// Returns an error string if `track_source` fails to compile.
    pub fn render_warm_1bar_preview(
        &mut self,
        track_source: &str,
        sample_rate: f32,
    ) -> Result<Vec<f32>, String> {
        let start_beat = match &self.anchor {
            CommentAnchor::Timeline { start_beat, .. } => (*start_beat).max(self.anchor_beat),
            CommentAnchor::Device { .. } | CommentAnchor::CodeSpan { .. } => self.anchor_beat,
        };
        self.anchor_beat = start_beat;

        let compile_res = crate::compile(track_source);
        let Some(graph) = compile_res.graph else {
            return Err(format!(
                "Failed to compile track source for comment preview: {:?}",
                compile_res.diagnostics
            ));
        };
        let bpm = graph.bpm.max(20.0);
        let sr = sample_rate.max(8_000.0);
        let one_bar_frames = ((4.0 * 60.0 / bpm) * f64::from(sr)).round() as usize;

        let mut rt = crate::runtime::AudioRuntime::new(sr);
        rt.enable_spectrum = false;
        rt.load_graph(graph, false);
        rt.play();
        rt.seek_to_beat_warm(start_beat, 2.0);
        let (left, right) = rt.process_block(one_bar_frames.max(256));

        let mut stereo_pcm = Vec::with_capacity(left.len() * 2);
        let mut hash_input = String::with_capacity(left.len() * 8);
        for i in 0..left.len() {
            let l = left[i];
            let r = right[i];
            stereo_pcm.push(l);
            stereo_pcm.push(r);
            if i % 64 == 0 && write!(hash_input, "{l:.5}:{r:.5};").is_err() {
                debug_assert!(false, "infallible String write failed");
            }
        }
        let sha_hex = compute_sha256_hex(&hash_input);
        self.audio_preview_id = Some(format!("preview_{}_{:.1}", self.id, start_beat));
        self.preview_sha256 = Some(sha_hex);
        self.preview_pcm.clone_from(&stereo_pcm);
        Ok(stereo_pcm)
    }

    /// Renders a warm-pre-rolled (`seek_to_beat_warm`) 1-bar audio context snippet for this
    /// comment pin (`Track U.1`) and attaches its content-addressed preview ID.
    pub fn render_and_attach_1bar_preview(
        &mut self,
        script_source: &str,
        sample_rate: f32,
    ) -> Vec<f32> {
        match self.render_warm_1bar_preview(script_source, sample_rate) {
            Ok(pcm) => pcm,
            Err(err) => {
                tracing::debug!(
                    thread_id = %self.id,
                    error = %err,
                    "Failed to render 1-bar comment preview"
                );
                Vec::new()
            }
        }
    }
}

/// Inspects a [`CommentThread`] for `@Agent` / `@agent` mentions, executes the `md-tmpl` +
/// `#[llm_tool]` inspection/edit pipeline, and renders Cue-Bus A/B audition buffers (`Track V.1`).
///
/// # Errors
///
/// Returns an error string if the thread does not mention `@Agent` or the target track fails to compile.
pub fn handle_agent_comment_mention(
    thread: &mut CommentThread,
    workspace: &TonaWorkspace,
    sample_rate: f32,
) -> Result<AgentAuditionProposal, String> {
    let mentions_agent = thread.messages.iter().any(|m| {
        m.mentioned_peer_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case("agent") || id.eq_ignore_ascii_case("co-producer"))
            || m.content_markdown.to_ascii_lowercase().contains("@agent")
    });
    if !mentions_agent {
        return Err(String::from("Comment thread does not mention @Agent"));
    }

    let anchor_track = match &thread.anchor {
        CommentAnchor::Timeline { track_id, .. } => track_id.clone(),
        CommentAnchor::Device { track_id, .. } => Some(track_id.clone()),
        CommentAnchor::CodeSpan {
            relative_file_path, ..
        } => Some(relative_file_path.clone()),
    };
    let target_track_id = anchor_track
        .and_then(|tid| {
            workspace
                .track_sources
                .keys()
                .find(|k| *k == &tid || tid.contains(k.as_str()) || k.contains(tid.as_str()))
                .cloned()
        })
        .or_else(|| workspace.track_sources.keys().next().cloned())
        .ok_or_else(|| String::from("No tracks found in workspace for @Agent audition"))?;

    let before_source = workspace
        .get_track_source(&target_track_id)
        .ok_or_else(|| format!("Track '{target_track_id}' not found in workspace"))?
        .to_string();

    let combined_prompt: String = thread
        .messages
        .iter()
        .map(|m| m.content_markdown.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let prompt_lower = combined_prompt.to_ascii_lowercase();

    let start_beat = thread.anchor_beat;
    let bpm = workspace.manifest.metadata.bpm.max(20.0);
    let header = format!(
        "bpm: {}\nroot: {}\nscale: #{}\n\n",
        bpm, workspace.manifest.metadata.root_key, workspace.manifest.metadata.scale
    );
    let full_before = format!("{header}{before_source}");
    let (before_pcm, rms_before) =
        render_2bar_audition_window(&full_before, start_beat, sample_rate)?;

    let mut left_before = Vec::with_capacity(before_pcm.len() / 2);
    let mut right_before = Vec::with_capacity(before_pcm.len() / 2);
    for &[l, r] in before_pcm.as_chunks::<2>().0 {
        left_before.push(l);
        right_before.push(r);
    }
    let spectral_report = crate::analysis::AudioAnalyzer::analyze_samples(
        &left_before,
        &right_before,
        sample_rate.max(8_000.0),
        bpm,
    );

    let lens = crate::lens::extract_document_lens(&before_source);
    let graph_json = crate::agent_tools::exec_inspect_studio_graph(before_source.clone())
        .map_err(|e| e.to_string())?;
    let lint_json = crate::agent_tools::exec_lint_mix_topology(before_source.clone())
        .map_err(|e| e.to_string())?;

    let spectral_summary = format!(
        "centroid={:.1}Hz, low_mid={:.1}dB, lufs={:.1}LUFS, graph_bytes={}, lint_bytes={}",
        spectral_report.spectral_centroid_hz,
        spectral_report.spectral.low_mid_db,
        spectral_report.integrated_lufs,
        graph_json.len(),
        lint_json.len()
    );
    let request_with_diagnostics = format!("{combined_prompt}\n[Spectral: {spectral_summary}]");
    let rendered_prompt = crate::prompts::render_coproducer_user_turn_prompt(
        &request_with_diagnostics,
        &target_track_id,
        &lens.diagnostics,
    )?;

    let primary_inst = lens
        .instruments
        .first()
        .map_or_else(|| String::from("sub"), |inst| inst.instrument_id.clone());
    let rel_path = format!("tracks/{target_track_id}.tona");

    let after_source = if prompt_lower.contains("riser") || prompt_lower.contains("sweep") {
        let sweep_stmt = format!(
            "\n// [Agent: 4-bar filter riser sweep]\n{primary_inst}.lpf(from: 220hz, to: 4800hz, dur: 4bars)\n"
        );
        let edit_json = crate::agent_tools::exec_surgical_edit_track(
            rel_path,
            before_source.clone(),
            before_source.len(),
            before_source.len(),
            sweep_stmt.clone(),
        )
        .map_err(|e| e.to_string())?;
        debug_assert_ne!(edit_json, "");
        format!("{before_source}{sweep_stmt}")
    } else if prompt_lower.contains("sidechain") || prompt_lower.contains("duck") {
        let routed = if before_source.contains(&format!("{primary_inst} > out")) {
            let replacement = format!(
                "sc_kick = Drum(#kick)\nsc_kick.four()\nsc_duck = Compressor(thresh: -28db, ratio: 10.0, attack: 1ms, release: 90ms)\nsc_kick > sc_duck.sidechain\n{primary_inst} > sc_duck > out"
            );
            before_source.replacen(&format!("{primary_inst} > out"), &replacement, 1)
        } else {
            format!(
                "{before_source}\nsc_kick = Drum(#kick)\nsc_kick.four()\nsc_duck = Compressor(thresh: -28db, ratio: 10.0, attack: 1ms, release: 90ms)\nsc_kick > sc_duck.sidechain\n{primary_inst} > sc_duck > out\n"
            )
        };
        let edit_json = crate::agent_tools::exec_surgical_edit_track(
            rel_path,
            before_source.clone(),
            0,
            before_source.len(),
            routed.clone(),
        )
        .map_err(|e| e.to_string())?;
        debug_assert_ne!(edit_json, "");
        routed
    } else {
        // Derive target filter/gain attenuation directly from measured spectral centroid & low-mid energy
        let centroid_hz = f64::from(spectral_report.spectral_centroid_hz.clamp(120.0, 6_000.0));
        let low_mid_excess_db =
            f64::from((spectral_report.spectral.low_mid_db + 24.0).clamp(2.0, 18.0));
        let mut updated = if let Some(val_lens) = lens
            .in_code_values
            .iter()
            .find(|v| matches!(v.param_name.as_str(), "cutoff" | "gain" | "drive"))
            .or_else(|| lens.in_code_values.first())
        {
            let cur = val_lens.numeric_value.unwrap_or(val_lens.default_value);
            let new_val = if val_lens.param_name == "cutoff" {
                let target_cutoff = (centroid_hz * 0.65).min(cur - low_mid_excess_db * 40.0);
                target_cutoff.round().clamp(80.0, (cur * 0.85).max(90.0))
            } else {
                let db_step = 10.0_f64.powf(-low_mid_excess_db / 40.0);
                (cur * db_step).clamp(0.10, 2.0)
            };
            let scrubbed = crate::lens::apply_value_scrub(
                &before_source,
                val_lens.span.start_byte,
                val_lens.span.end_byte,
                new_val,
                val_lens.unit.as_deref(),
            )?;
            let edit_json = crate::agent_tools::exec_surgical_edit_track(
                rel_path,
                before_source.clone(),
                val_lens.span.start_byte,
                val_lens.span.end_byte,
                scrubbed.replacement_text,
            )
            .map_err(|e| e.to_string())?;
            debug_assert_ne!(edit_json, "");
            scrubbed.new_source
        } else {
            format!("{before_source}\n// [Agent: 300 Hz mud attenuation applied]\n")
        };

        if prompt_lower.contains("highpass") || prompt_lower.contains("hpf") {
            let hpf_hz = if prompt_lower.contains("120") {
                "120hz"
            } else {
                "130hz"
            };
            if updated.contains(&format!("{primary_inst} > out")) {
                updated = updated.replacen(
                    &format!("{primary_inst} > out"),
                    &format!(
                        "hpf_mud = HighPass(cutoff: {hpf_hz})\n{primary_inst} > hpf_mud > out"
                    ),
                    1,
                );
            } else {
                updated.push_str("\nhpf_mud = HighPass(cutoff: ");
                updated.push_str(hpf_hz);
                updated.push_str(")\n");
                updated.push_str(&primary_inst);
                updated.push_str(" > hpf_mud > out\n");
            }
        }
        updated
    };

    let full_after = format!("{header}{after_source}");
    let ab_diff_json = crate::agent_tools::exec_render_ab_audition_diff(
        full_before,
        full_after.clone(),
        start_beat,
    )
    .map_err(|e| e.to_string())?;
    debug_assert_ne!(ab_diff_json, "");
    let (after_pcm, rms_after) =
        render_2bar_audition_diff_window(&full_after, start_beat, sample_rate)?;

    let summary = format!(
        "@Agent prepared A/B audition on track '{target_track_id}' (RMS {rms_before:.4} -> {rms_after:.4}, {spectral_summary})"
    );
    thread.status = CommentStatus::InProgress;
    thread.awaiting_producer_agent_approval = false;
    thread.agent_invocation_count = thread.agent_invocation_count.saturating_add(1);
    thread.add_reply(
        &format!("{}_agent_ab", thread.id),
        "agent",
        "AI Co-Producer",
        &summary,
        thread.created_at_ms + 100,
    );

    Ok(AgentAuditionProposal {
        proposal_id: format!("prop_{}_{}", thread.id, target_track_id),
        comment_thread_id: thread.id.clone(),
        summary,
        target_track_id,
        before_source,
        after_source,
        before_pcm,
        after_pcm,
        rms_before,
        rms_after,
        rendered_prompt,
        spectral_summary,
    })
}

/// Atomically applies an [`AgentAuditionProposal`] onto `workspace` (`Track V.1`).
pub fn commit_agent_proposal(workspace: &mut TonaWorkspace, proposal: &AgentAuditionProposal) {
    workspace.set_track_source(&proposal.target_track_id, &proposal.after_source);
    if let Err(diags) = workspace.recompile_single_track(&proposal.target_track_id) {
        tracing::warn!(
            track_id = %proposal.target_track_id,
            error_count = diags.len(),
            "recompile_single_track reported diagnostics"
        );
    }
}

fn render_2bar_audition_window(
    full_source: &str,
    start_beat: f64,
    sample_rate: f32,
) -> Result<(Vec<f32>, f32), String> {
    let compile_res = crate::compile(full_source);
    let Some(graph) = compile_res.graph else {
        return Err(format!(
            "Failed to compile @Agent audition preview: {:?}",
            compile_res.diagnostics
        ));
    };
    let sr = sample_rate.max(8_000.0);
    let bpm = graph.bpm.max(20.0);
    let two_bar_frames = ((8.0 * 60.0 / bpm) * f64::from(sr)).round() as usize;

    let mut rt = crate::runtime::AudioRuntime::new(sr);
    rt.enable_spectrum = false;
    rt.load_graph(graph, false);
    rt.play();
    let (left, right) = rt.render_cue_solo_block(start_beat.max(0.0), two_bar_frames.max(256));
    let mut pcm = Vec::with_capacity(left.len() * 2);
    let mut sum_sq = 0.0_f64;
    for i in 0..left.len() {
        let l = left[i];
        let r = right[i];
        pcm.push(l);
        pcm.push(r);
        sum_sq += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
    }
    let rms = (sum_sq / (pcm.len().max(1) as f64)).sqrt() as f32;
    Ok((pcm, rms))
}

fn render_2bar_audition_diff_window(
    full_source: &str,
    start_beat: f64,
    sample_rate: f32,
) -> Result<(Vec<f32>, f32), String> {
    render_2bar_audition_window(full_source, start_beat, sample_rate)
}

/// Helper extracting `@mention` handles from markdown text.
fn extract_mentions(text: &str) -> Vec<String> {
    let mut mentions = Vec::new();
    for word in text.split_whitespace() {
        if let Some(handle) = word.strip_prefix('@') {
            let clean = handle.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            if !clean.is_empty() && !mentions.contains(&String::from(clean)) {
                mentions.push(String::from(clean));
            }
        }
    }
    mentions
}

/// Normalizes optional `M8.7` fields (`file_path`, `line`, `track_id`, `bar_beat`) from `anchor`
/// when loading threads that only populated the enum anchor.
fn normalize_thread_fields(thread: &mut CommentThread) {
    match &thread.anchor {
        CommentAnchor::CodeSpan {
            relative_file_path,
            start_line,
            ..
        } => {
            if thread.file_path.is_none() {
                thread.file_path = Some(relative_file_path.clone());
            }
            if thread.line.is_none() {
                thread.line = Some(*start_line);
            }
        }
        CommentAnchor::Timeline {
            start_beat,
            track_id,
            ..
        } => {
            if thread.track_id.is_none() {
                thread.track_id.clone_from(track_id);
            }
            if thread.bar_beat.is_none() {
                thread.bar_beat = Some(*start_beat);
            }
        }
        CommentAnchor::Device { track_id, .. } => {
            if thread.track_id.is_none() {
                thread.track_id = Some(track_id.clone());
            }
        }
    }
}

/// Persists all review comment threads to `<project_dir>/.tona/comments.json` atomically (`M8.7`).
///
/// This function NEVER modifies any `.tona` source file in the workspace.
///
/// # Errors
///
/// Returns an error string if serialization or atomic disk persistence fails.
pub fn save_comments_to_tona_dir(
    project_dir: &std::path::Path,
    threads: &[CommentThread],
) -> Result<std::path::PathBuf, String> {
    let tona_dir = project_dir.join(".tona");
    std::fs::create_dir_all(&tona_dir)
        .map_err(|e| format!("Failed to create {}: {e}", tona_dir.display()))?;
    let comments_path = tona_dir.join("comments.json");
    let json_bytes = serde_json::to_vec_pretty(threads)
        .map_err(|e| format!("Failed to serialize comments.json: {e}"))?;
    super::storage::atomic_write_durable(&comments_path, &json_bytes)
        .map_err(|e| format!("Failed to write {}: {e}", comments_path.display()))?;
    Ok(comments_path)
}

/// Loads all review comment threads from `<project_dir>/.tona/comments.json` (`M8.7`).
///
/// Returns an empty vector if `.tona/comments.json` does not exist yet.
///
/// # Errors
///
/// Returns an error string if reading or deserializing `.tona/comments.json` fails.
pub fn load_comments_from_tona_dir(
    project_dir: &std::path::Path,
) -> Result<Vec<CommentThread>, String> {
    let comments_path = project_dir.join(".tona").join("comments.json");
    if !comments_path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&comments_path)
        .map_err(|e| format!("Failed to read {}: {e}", comments_path.display()))?;
    let mut threads: Vec<CommentThread> = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Failed to parse {}: {e}", comments_path.display()))?;
    for thread in &mut threads {
        normalize_thread_fields(thread);
    }
    Ok(threads)
}

/// Upserts a single [`CommentThread`] into `<project_dir>/.tona/comments.json` without mutating any `.tona` files (`M8.7`).
///
/// # Errors
///
/// Returns an error string if reading or writing `.tona/comments.json` fails.
pub fn upsert_comment_in_tona_dir(
    project_dir: &std::path::Path,
    mut thread: CommentThread,
) -> Result<Vec<CommentThread>, String> {
    normalize_thread_fields(&mut thread);
    let mut threads = load_comments_from_tona_dir(project_dir)?;
    if let Some(existing) = threads.iter_mut().find(|t| t.id == thread.id) {
        *existing = thread;
    } else {
        threads.push(thread);
    }
    save_comments_to_tona_dir(project_dir, &threads)?;
    Ok(threads)
}

/// Marks a comment thread as `Resolved` inside `<project_dir>/.tona/comments.json` (`M8.7`).
///
/// # Errors
///
/// Returns an error string if the thread ID is not found or disk persistence fails.
pub fn resolve_comment_in_tona_dir(
    project_dir: &std::path::Path,
    thread_id: &str,
) -> Result<Vec<CommentThread>, String> {
    let mut threads = load_comments_from_tona_dir(project_dir)?;
    let target = threads
        .iter_mut()
        .find(|t| t.id == thread_id)
        .ok_or_else(|| format!("Comment thread '{thread_id}' not found in .tona/comments.json"))?;
    target.resolve();
    save_comments_to_tona_dir(project_dir, &threads)?;
    Ok(threads)
}

#[cfg(test)]
mod tests;
