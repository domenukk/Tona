//! Strongly-typed `md-tmpl` prompt templates and untrusted input sanitization
//! for the `Tona` AI Co-Producer Agent (`VS.3.1`).

use md_tmpl::include_template;

use crate::{agent_tools::compute_scale_notes_vec, types::Diagnostic};

include_template!("prompts/root/coproducer_system.tmpl.md");
include_template!("prompts/coproducer_user_turn.tmpl.md");
include_template!("prompts/coproducer_live_turn.tmpl.md");

pub use coproducer_system::AgentTaskMode;

/// Comma-separated XML boundary tag specification defended against tag/whitespace breakouts.
pub const TONA_QUARANTINE_TAG_SPEC: &str = "untrusted_code,untrusted_request,untrusted_history,untrusted_clip_id,untrusted_tool_output,tool_output_quarantine";

/// Control-token and quarantine breakout delimiters neutralized in untrusted code/requests.
const UNTRUSTED_DELIMITER_RULES: &[(&str, &str)] = &[
    ("<|im_start|>", "<|im_start_escaped|>"),
    ("<|im_end|>", "<|im_end_escaped|>"),
    ("<|endoftext|>", "<|endoftext_escaped|>"),
    ("<|eot_id|>", "<|eot_id_escaped|>"),
    ("<|start_header_id|>", "<|start_header_id_escaped|>"),
    ("<|end_header_id|>", "<|end_header_id_escaped|>"),
    ("<tool_call>", "<tool_call_escaped>"),
    ("</tool_call>", "</tool_call_escaped>"),
    ("<tool_response>", "<tool_response_escaped>"),
    ("</tool_response>", "</tool_response_escaped>"),
    ("<untrusted_code>", "&lt;untrusted_code&gt;"),
    ("</untrusted_code>", "&lt;/untrusted_code&gt;"),
    ("<untrusted_request>", "&lt;untrusted_request&gt;"),
    ("</untrusted_request>", "&lt;/untrusted_request&gt;"),
    ("<untrusted_history>", "&lt;untrusted_history&gt;"),
    ("</untrusted_history>", "&lt;/untrusted_history&gt;"),
    ("<untrusted_clip_id>", "&lt;untrusted_clip_id&gt;"),
    ("</untrusted_clip_id>", "&lt;/untrusted_clip_id&gt;"),
    ("<untrusted_tool_output>", "&lt;untrusted_tool_output&gt;"),
    ("</untrusted_tool_output>", "&lt;/untrusted_tool_output&gt;"),
    ("<tool_output_quarantine>", "&lt;tool_output_quarantine&gt;"),
    (
        "</tool_output_quarantine>",
        "&lt;/tool_output_quarantine&gt;",
    ),
];

fn replace_ascii_case_insensitive(haystack: &str, needle_lower: &str, replacement: &str) -> String {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if nb.is_empty() || hb.len() < nb.len() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    let mut i = 0usize;
    while i + nb.len() <= hb.len() {
        if hb[i..i + nb.len()].eq_ignore_ascii_case(nb) {
            out.push_str(&haystack[cursor..i]);
            out.push_str(replacement);
            i += nb.len();
            cursor = i;
        } else {
            i += 1;
        }
    }
    if cursor == 0 {
        return haystack.to_string();
    }
    out.push_str(&haystack[cursor..]);
    out
}

/// Neutralizes LLM control tokens and quarantine tag breakouts (case-insensitively) in
/// untrusted source code or user prompt text before rendering into `md-tmpl` templates.
#[must_use]
pub fn sanitize_untrusted_prompt_text(raw: &str) -> String {
    let no_nul = raw.replace('\0', "");
    let stripped = md_tmpl::strip_invisible_str(&no_nul);
    let mut out = md_tmpl::sanitize_untrusted_str(&stripped, TONA_QUARANTINE_TAG_SPEC).into_owned();
    for &(needle, replacement) in UNTRUSTED_DELIMITER_RULES {
        out = replace_ascii_case_insensitive(&out, needle, replacement);
    }
    out
}

const fn to_params_task_mode(mode: AgentTaskMode) -> coproducer_system::ParamsTaskMode {
    match mode {
        AgentTaskMode::Compose => coproducer_system::ParamsTaskMode::Compose,
        AgentTaskMode::SoundDesign => coproducer_system::ParamsTaskMode::SoundDesign,
        AgentTaskMode::MixMaster => coproducer_system::ParamsTaskMode::MixMaster,
        AgentTaskMode::Arrange => coproducer_system::ParamsTaskMode::Arrange,
        AgentTaskMode::FixErrors => coproducer_system::ParamsTaskMode::FixErrors,
    }
}

/// Renders the strongly-typed [`coproducer_system`] `md-tmpl` prompt template.
///
/// # Errors
/// Returns an error string if template validation or rendering fails.
pub fn render_coproducer_system_prompt(
    bpm: f64,
    root: &str,
    scale: &str,
    task_mode: AgentTaskMode,
    current_code: &str,
) -> Result<String, String> {
    let scale_notes_oct4 = compute_scale_notes_vec(root, scale, 4).join(" ");
    let scale_notes_oct2 = compute_scale_notes_vec(root, scale, 2).join(" ");
    let safe_root = sanitize_untrusted_prompt_text(root);
    let safe_scale = sanitize_untrusted_prompt_text(scale);
    let safe_code = sanitize_untrusted_prompt_text(current_code);

    let params = coproducer_system::Params::builder()
        .bpm(bpm)
        .root(safe_root)
        .scale(safe_scale)
        .scale_notes_oct4(scale_notes_oct4)
        .scale_notes_oct2(scale_notes_oct2)
        .task_mode(to_params_task_mode(task_mode))
        .current_code(safe_code)
        .build();

    params
        .render()
        .map_err(|e| format!("Failed to render coproducer_system.tmpl.md: {e}"))
}

/// Renders the strongly-typed [`coproducer_user_turn`] `md-tmpl` prompt template.
///
/// # Errors
/// Returns an error string if template validation or rendering fails.
pub fn render_coproducer_user_turn_prompt(
    user_request: &str,
    active_section: &str,
    diagnostics: &[Diagnostic],
) -> Result<String, String> {
    let safe_request = sanitize_untrusted_prompt_text(user_request);
    let safe_section = if active_section.trim().is_empty() {
        "Global".to_string()
    } else {
        sanitize_untrusted_prompt_text(active_section.trim())
    };
    let diag_items: Vec<coproducer_user_turn::ParamsDiagnosticsItem> = diagnostics
        .iter()
        .map(|d| {
            coproducer_user_turn::ParamsDiagnosticsItem::builder()
                .line(d.line as i64)
                .severity(sanitize_untrusted_prompt_text(&d.severity))
                .message(sanitize_untrusted_prompt_text(&d.message))
                .build()
        })
        .collect();

    let params = coproducer_user_turn::Params::builder()
        .user_request(safe_request)
        .active_section(safe_section)
        .diagnostics(diag_items)
        .build();

    params
        .render()
        .map_err(|e| format!("Failed to render coproducer_user_turn.tmpl.md: {e}"))
}

/// Renders the strongly-typed [`coproducer_live_turn`] `md-tmpl` prompt template,
/// sanitizing and quarantining prior conversation turns, `context_clip_id`, and `user_request`.
///
/// # Errors
/// Returns an error string if template validation or rendering fails.
pub fn render_coproducer_live_turn_prompt(
    user_request: &str,
    context_clip_id: Option<&str>,
    rehydrated_turns: &[(String, String)],
) -> Result<String, String> {
    let safe_request = sanitize_untrusted_prompt_text(user_request);
    let safe_clip_id = context_clip_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_untrusted_prompt_text);
    let turn_items: Vec<coproducer_live_turn::ParamsRehydratedTurnsItem> = rehydrated_turns
        .iter()
        .enumerate()
        .map(|(idx, (user_prompt, assistant_reply))| {
            let turn_num =
                i64::try_from(idx + 1).map_err(|e| format!("Turn index overflow: {e}"))?;
            Ok(coproducer_live_turn::ParamsRehydratedTurnsItem::builder()
                .turn_num(turn_num)
                .user_prompt(sanitize_untrusted_prompt_text(user_prompt))
                .assistant_reply(sanitize_untrusted_prompt_text(assistant_reply))
                .build())
        })
        .collect::<Result<Vec<_>, String>>()?;

    let params = coproducer_live_turn::Params::builder()
        .user_request(safe_request)
        .context_clip_id(safe_clip_id)
        .rehydrated_turns(turn_items)
        .build();

    params
        .render()
        .map_err(|e| format!("Failed to render coproducer_live_turn.tmpl.md: {e}"))
}
