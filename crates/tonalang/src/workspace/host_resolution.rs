//! Host requirement resolution for a loaded project (`SPEC.md` §21.2).
//!
//! Each neural vocal model or native plugin resolves in order:
//! 1. Live on this host.
//! 2. Fresh, intact frozen stem in the project (`frozen/<track>.flac`).
//! 3. Explicit `fallback:` declared in source (e.g. `Voice(model: #pocket_tts, fallback: #formant)`).
//! 4. Unresolved -> handled by [`MissingPolicy`] (`Error` by default, `Ignore`, or `Replace`).
//!
//! Shared as the Single Source of Truth across `tona-render`, native embedders, and WASM Studio.

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

use super::{
    FrozenStemStatus, ProjectTreeSnapshot,
    freeze::{apply_verified_frozen_stems_for_unavailable_tracks, audit_tree_audio_lock},
};
use crate::{
    capabilities::frozen_tracks::{FrozenTrackScope, MissingPolicy},
    types::{
        CompileResult, Diagnostic, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

fn fail_closed_compile_result(compile_result: &mut CompileResult, message: &str) {
    compile_result.graph = None;
    compile_result.diagnostics.push(
        Diagnostic::new(String::from(message), 1, 1, SEVERITY_ERROR)
            .with_code(DiagnosticCode::HostCapabilityUnavailable),
    );
}

fn push_capability_warning_if_absent(compile_result: &mut CompileResult, message: String) {
    if !compile_result
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_WARNING && d.message == message)
    {
        compile_result.diagnostics.push(
            Diagnostic::new(message, 1, 1, SEVERITY_WARNING)
                .with_code(DiagnosticCode::HostCapabilityUnavailable),
        );
    }
}

fn has_errors(result: &CompileResult) -> bool {
    result
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

fn has_resolvable_capability_error(result: &CompileResult) -> bool {
    result.diagnostics.iter().any(|d| {
        d.severity == SEVERITY_ERROR
            && matches!(
                d.code,
                Some(DiagnosticCode::ModelNotInstalled | DiagnosticCode::HostCapabilityUnavailable)
            )
    })
}

/// Resolves missing neural models and native plugins using fresh frozen stems and `policy`.
///
/// A fresh frozen stem always beats both an explicit `fallback:` and `policy`. Whenever the
/// initial compile reported `ModelNotInstalled` or `HostCapabilityUnavailable` errors — and
/// either fresh stems exist or `policy != MissingPolicy::Error` — `recompile` runs once inside a
/// [`FrozenTrackScope`] so covered or policy-handled tracks emit `W011` warnings instead of hard
/// errors. Returns the `(track_id, sample_path)` pairs playing frozen stems.
///
/// `recompile` must compile the same project `compile_result` came from.
///
/// # Errors
/// Returns an error string if `project.json` is malformed, a verified stem fails to decode, or
/// a track accepted on the strength of its frozen stem could not be substituted into the graph.
pub fn resolve_host_requirements(
    compile_result: &mut CompileResult,
    tree: &ProjectTreeSnapshot,
    policy: MissingPolicy,
    recompile: impl FnOnce() -> CompileResult,
) -> Result<Vec<(String, String)>, String> {
    let audit = match audit_tree_audio_lock(tree) {
        Ok(audit) => audit,
        Err(err) => {
            fail_closed_compile_result(compile_result, &err);
            return Err(err);
        }
    };
    let mut fresh_tracks = BTreeSet::new();
    let mut skipped_stem_warnings = Vec::new();
    for entry in audit.frozen_stems {
        if entry.status == FrozenStemStatus::Fresh {
            fresh_tracks.insert(entry.track_id);
        } else {
            skipped_stem_warnings.push(entry.message);
        }
    }

    let needs_policy_recompile = has_resolvable_capability_error(compile_result)
        && (!fresh_tracks.is_empty() || policy != MissingPolicy::Error);

    let mut accepted_tracks = BTreeSet::new();
    if needs_policy_recompile {
        let scope = FrozenTrackScope::enter(fresh_tracks.clone(), policy);
        let mut recompiled = recompile();
        let outcome = scope.finish();
        recompiled.diagnostics.extend(outcome.unbound_errors);
        if has_errors(&recompiled) {
            recompiled.graph = None;
        }
        accepted_tracks = outcome.accepted_tracks;
        *compile_result = recompiled;
    }

    for warning in skipped_stem_warnings {
        push_capability_warning_if_absent(compile_result, warning);
    }

    if fresh_tracks.is_empty() {
        return Ok(Vec::new());
    }

    let caps = compile_result.required_capabilities();
    let Some(graph) = compile_result.graph.as_mut() else {
        return Ok(Vec::new());
    };
    let frozen = match apply_verified_frozen_stems_for_unavailable_tracks(graph, tree, &caps) {
        Ok(list) => list,
        Err(err) => {
            fail_closed_compile_result(compile_result, &err);
            return Err(err);
        }
    };
    for track_id in &accepted_tracks {
        if !frozen.iter().any(|(frozen_id, _)| frozen_id == track_id) {
            let err = format!(
                "Track '{track_id}' compiled without its live plugin or neural model because a fresh frozen stem covers it, but the stem could not be played in its place"
            );
            fail_closed_compile_result(compile_result, &err);
            return Err(err);
        }
    }
    for (track_id, sample_path) in &frozen {
        let marker = format!("playing the frozen stem for '{track_id}'");
        if !compile_result
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_WARNING && d.message.contains(&marker))
        {
            push_capability_warning_if_absent(
                compile_result,
                format!(
                    "HostCapabilityUnavailable: Track '{track_id}' is unavailable on this host — {marker} ({sample_path})"
                ),
            );
        }
    }
    Ok(frozen)
}
