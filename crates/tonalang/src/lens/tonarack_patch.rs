//! Rust Single Source of Truth for `TonaRack` sidecar patch paths, `.tona` lens queries/edits,
//! workspace-file preservation, and `CompiledGraph` patch resolution.
//!
//! Keeps `.tona` files concise and `SPEC.md` §18/§19 compliant (`patch: "patches/<track>.tonarack.json"`,
//! zero inline UUIDs or backslash-escaped JSON walls) while continuing to resolve inline JSON
//! strings (`{...}` inside `"..."` or `"""..."""`) when written explicitly by hand.

use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

use tona_studio_protocol::{
    params::is_tonarack_plugin_reference,
    tonarack_patch::{
        MAX_TONARACK_PATCH_JSON_BYTES, PARAM_PATCH, TONARACK_PATCH_DIR_PREFIX, TonaRackPatchSpec,
        default_tonarack_patch_rel_path, is_inline_json_patch, is_safe_workspace_patch_path,
    },
};

use super::device_args::{ArgValue, set_device_arg};
use crate::{
    formatter::format_script,
    lexer::Lexer,
    types::{CompiledGraph, Token, TokenType},
};

const MAX_DISCOVERABLE_CONSTRUCTOR_TOKENS: usize = 64;
const CONSTRUCTOR_CLAP: &str = "Clap";
const CONSTRUCTOR_VST3: &str = "Vst3";

/// Output of [`save_tonarack_patch_sidecar`]: canonical `.tona` text, sidecar path, and formatted JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedTonaRackPatch {
    /// Updated canonical `.tona` script referencing `patch_path`.
    pub updated_source: String,
    /// Workspace-relative sidecar JSON file path (for example `"patches/lead.tonarack.json"`).
    pub patch_path: String,
    /// Validated, pretty-printed [`TonaRackPatchSpec`] JSON string.
    pub pretty_json: String,
}

/// Returns `true` when `device_name`, `device_type`, `track_name`, or `track_name`'s constructor
/// in `source_code` references `TonaRack`.
#[must_use]
pub fn is_tonarack_plugin_declaration(
    device_name: &str,
    device_type: &str,
    track_name: Option<&str>,
    source_code: &str,
) -> bool {
    if is_tonarack_plugin_reference(device_name)
        || is_tonarack_plugin_reference(device_type)
        || track_name.is_some_and(is_tonarack_plugin_reference)
    {
        return true;
    }
    let Some(track) = track_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let tokens = match Lexer::new(source_code).tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, track, "Skipping TonaRack declaration check: lex error");
            return false;
        }
    };
    let Some((open_idx, close_idx)) = find_track_plugin_call_token_range(&tokens, track) else {
        return false;
    };
    tokens[open_idx..=close_idx]
        .iter()
        .any(|tok| tok.token_type == TokenType::String && is_tonarack_plugin_reference(&tok.value))
}

/// Extracts the raw `patch:` string value (sidecar path or inline JSON) from `track_name`'s
/// `Clap(...)` / `Vst3(...)` constructor in `source_code`.
#[must_use]
pub fn extract_tonarack_patch_ref(source_code: &str, track_name: &str) -> Option<String> {
    let track = track_name.trim();
    if track.is_empty() {
        return None;
    }
    let tokens = match Lexer::new(source_code).tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, track, "Failed tokenizing source in extract_tonarack_patch_ref");
            return None;
        }
    };
    let (open_idx, close_idx) = find_track_plugin_call_token_range(&tokens, track)?;
    let mut depth = 0usize;
    let mut idx = open_idx + 1;
    while idx < close_idx {
        match tokens[idx].token_type {
            TokenType::LParen | TokenType::LBracket | TokenType::LBrace => depth += 1,
            TokenType::RParen | TokenType::RBracket | TokenType::RBrace => {
                depth = depth.saturating_sub(1);
            }
            TokenType::Ident
                if depth == 0
                    && tokens[idx].value.as_str() == PARAM_PATCH
                    && idx + 2 < close_idx
                    && tokens[idx + 1].token_type == TokenType::Colon
                    && tokens[idx + 2].token_type == TokenType::String =>
            {
                let val = tokens[idx + 2].value.trim();
                return (!val.is_empty()).then(|| val.to_string());
            }
            _ => {}
        }
        idx += 1;
    }
    None
}

/// Surgically updates or inserts `patch: "<patch_ref>"` on `track_name`'s constructor call (slot `0`)
/// using [`set_device_arg`] and returns canonical formatted `.tona` source.
///
/// # Errors
/// Returns a descriptive error string when the track/call is missing or the edit fails validation.
pub fn upsert_tonarack_patch_ref(
    source_code: &str,
    track_name: &str,
    patch_ref: &str,
) -> Result<String, String> {
    let track = track_name.trim();
    if track.is_empty() {
        return Err(String::from("Track name must not be empty"));
    }
    let trimmed_ref = patch_ref.trim();
    if trimmed_ref.is_empty() {
        return Err(String::from("Patch reference must not be empty"));
    }
    let edit = set_device_arg(
        source_code,
        track,
        0,
        PARAM_PATCH,
        &ArgValue::Path(trimmed_ref.to_string()),
    )
    .map_err(|err| format!("Failed updating patch argument on '{track}': {err}"))?;
    Ok(format_script(&edit.new_source))
}

/// Validates and formats `patch_json` into a workspace sidecar file for `track_name`.
///
/// Pretty-prints [`TonaRackPatchSpec`] for readable diffs, reuses any existing safe sidecar path
/// on `track_name` (or derives `patches/<track>.tonarack.json`), and updates `source_code`.
///
/// # Errors
/// Returns an error if `patch_json` exceeds [`MAX_TONARACK_PATCH_JSON_BYTES`], fails schema parsing,
/// or `track_name` cannot be updated in `source_code`.
pub fn save_tonarack_patch_sidecar(
    source_code: &str,
    track_name: &str,
    patch_json: &str,
) -> Result<SavedTonaRackPatch, String> {
    let trimmed = patch_json.trim();
    if trimmed.is_empty() {
        return Err(String::from("TonaRack patch JSON must not be empty"));
    }
    if trimmed.len() > MAX_TONARACK_PATCH_JSON_BYTES {
        return Err(format!(
            "TonaRack patch JSON exceeds {} byte limit (got {} bytes)",
            MAX_TONARACK_PATCH_JSON_BYTES,
            trimmed.len()
        ));
    }
    let parsed: TonaRackPatchSpec = serde_json::from_str(trimmed)
        .map_err(|err| format!("Invalid TonaRack patch JSON: {err}"))?;
    let mut pretty_json = serde_json::to_string_pretty(&parsed)
        .map_err(|err| format!("Failed serializing TonaRack patch JSON: {err}"))?;
    pretty_json.push('\n');

    let patch_path = extract_tonarack_patch_ref(source_code, track_name)
        .filter(|existing| {
            !is_inline_json_patch(existing) && is_safe_workspace_patch_path(existing)
        })
        .unwrap_or_else(|| default_tonarack_patch_rel_path(track_name));

    let updated_source = upsert_tonarack_patch_ref(source_code, track_name, &patch_path)?;
    Ok(SavedTonaRackPatch {
        updated_source,
        patch_path,
        pretty_json,
    })
}

/// Copies any `patches/*.json` sidecar entries from `prev` into `next` when not already overwritten,
/// so regenerating `.tona` lane files via `workspace_files_from_source` never drops patch assets.
pub fn preserve_workspace_patch_files(
    prev: &BTreeMap<String, String>,
    next: &mut BTreeMap<String, String>,
) {
    for (path, contents) in prev {
        if (is_workspace_patch_sidecar_key(path) || is_workspace_nam_model_key(path))
            && !next.contains_key(path)
        {
            next.insert(path.clone(), contents.clone());
        }
    }
}

/// Copies `patches/*.json` sidecars, `*.nam` neural amp captures, AND companion virtual `.tona`
/// module files (`lib/...`, `visuals/...`, `movements/...`) from `prev` into `next` when absent.
pub fn preserve_workspace_companion_files(
    prev: &BTreeMap<String, String>,
    next: &mut BTreeMap<String, String>,
) {
    for (path, contents) in prev {
        if (is_workspace_patch_sidecar_key(path)
            || is_workspace_nam_model_key(path)
            || crate::evaluator::modules::virtual_files::is_virtual_import_file_key(path))
            && !next.contains_key(path)
        {
            next.insert(path.clone(), contents.clone());
        }
    }
}

/// Returns `true` when `rel_path` is a safe sidecar JSON entry under `patches/`.
#[must_use]
pub fn is_workspace_patch_sidecar_key(rel_path: &str) -> bool {
    rel_path.starts_with(TONARACK_PATCH_DIR_PREFIX) && is_safe_workspace_patch_path(rel_path)
}

/// Returns `true` when `rel_path` is a safe workspace companion sidecar asset
/// (`patches/*.tonarack.json` or workspace-relative `*.nam` neural amp model).
#[must_use]
pub fn is_workspace_sidecar_asset_key(rel_path: &str) -> bool {
    is_workspace_patch_sidecar_key(rel_path) || is_workspace_nam_model_key(rel_path)
}

/// Returns `true` when `rel_path` is a safe workspace-relative `.nam` neural amp model file.
#[must_use]
pub fn is_workspace_nam_model_key(rel_path: &str) -> bool {
    const NAM_EXTENSION: &str = ".nam";
    if rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.contains('\\')
        || rel_path.contains('\0')
        || !rel_path.to_ascii_lowercase().ends_with(NAM_EXTENSION)
    {
        return false;
    }
    !rel_path
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

/// Resolves a `NeuralAmp` `model` / `model_path` string value into `(wire_key, payload)`.
#[must_use]
pub fn resolve_neural_amp_string_param(
    raw_value: &str,
    workspace_files: &BTreeMap<String, String>,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))] base_dir: Option<&std::path::Path>,
) -> (String, String) {
    let trimmed = raw_value.trim();
    if trimmed.starts_with('{') {
        return (
            String::from(audio_engine::modules::neural_amp::PARAM_NAM_JSON),
            String::from(trimmed),
        );
    }
    if let Some(in_mem_json) = workspace_files.get(trimmed) {
        return (
            String::from(audio_engine::modules::neural_amp::PARAM_NAM_JSON),
            in_mem_json.clone(),
        );
    }
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    let resolved = match crate::asset_resolver::resolve_relative_model_path(trimmed, base_dir) {
        Ok(path) => path,
        Err(searched) => {
            tracing::debug!(
                searched = ?searched,
                raw_path = trimmed,
                "NeuralAmp lens relative model path fallback to raw path"
            );
            String::from(trimmed)
        }
    };
    #[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
    let resolved = String::from(trimmed);
    (
        String::from(audio_engine::modules::neural_amp::PARAM_MODEL_PATH),
        resolved,
    )
}

/// Resolves a `patch:` argument (either inline `{...}` JSON or a safe workspace-relative path such
/// as `"patches/lead.tonarack.json"`) into its raw JSON text.
#[must_use]
pub fn resolve_tonarack_patch_json(
    patch_arg: &str,
    workspace_files: &BTreeMap<String, String>,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))] base_dir: Option<&std::path::Path>,
) -> Option<String> {
    let trimmed = patch_arg.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_inline_json_patch(trimmed) {
        return (trimmed.len() <= MAX_TONARACK_PATCH_JSON_BYTES).then(|| trimmed.to_string());
    }
    if !is_safe_workspace_patch_path(trimmed) {
        tracing::warn!(
            path = %trimmed,
            "Rejected unsafe TonaRack sidecar patch path"
        );
        return None;
    }
    if let Some(in_mem) = workspace_files.get(trimmed) {
        let content = in_mem.trim();
        if !content.is_empty() && content.len() <= MAX_TONARACK_PATCH_JSON_BYTES {
            return Some(content.to_string());
        }
    }
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    if let Some(root) = base_dir {
        let canon_root = match std::fs::canonicalize(root) {
            Ok(p) => p,
            Err(err) => {
                tracing::debug!(root = %root.display(), error = %err, "Failed canonicalizing patch base_dir");
                return None;
            }
        };
        let candidate = canon_root.join(trimmed);
        let canon_candidate = match std::fs::canonicalize(&candidate) {
            Ok(p) => p,
            Err(err) => {
                tracing::debug!(path = %trimmed, error = %err, "Sidecar TonaRack patch not found on disk");
                return None;
            }
        };
        if !canon_candidate.starts_with(&canon_root) {
            tracing::warn!(
                path = %trimmed,
                "Blocked TonaRack sidecar patch symlink escaping workspace root"
            );
            return None;
        }
        match std::fs::read_to_string(&canon_candidate) {
            Ok(text) => {
                let content = text.trim();
                if !content.is_empty() && content.len() <= MAX_TONARACK_PATCH_JSON_BYTES {
                    return Some(content.to_string());
                }
            }
            Err(err) => {
                tracing::debug!(path = %trimmed, error = %err, "Failed reading sidecar TonaRack patch");
            }
        }
    }
    None
}

/// Resolves a `patch:` argument purely against in-memory `workspace_files` (no filesystem access).
#[must_use]
pub fn resolve_tonarack_patch_json_in_memory(
    patch_arg: &str,
    workspace_files: &BTreeMap<String, String>,
) -> Option<String> {
    resolve_tonarack_patch_json(
        patch_arg,
        workspace_files,
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        None,
    )
}

/// Resolves every sidecar `patch:` reference inside `graph.nodes` purely against `workspace_files`.
pub fn resolve_compiled_graph_patches_in_memory(
    graph: &mut CompiledGraph,
    workspace_files: &BTreeMap<String, String>,
) {
    resolve_compiled_graph_patches(
        graph,
        workspace_files,
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        None,
    );
}

/// Resolves every sidecar `patch:` reference inside `graph.nodes` to its serialized JSON payload so
/// zero-I/O execution contexts (such as the Web `AudioWorklet`) receive self-contained patch data.
pub fn resolve_compiled_graph_patches(
    graph: &mut CompiledGraph,
    workspace_files: &BTreeMap<String, String>,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))] base_dir: Option<&std::path::Path>,
) {
    let mut resolved_updates: Vec<(String, String)> = Vec::new();
    let mut resolved_nam_updates: Vec<(String, String)> = Vec::new();
    for (node_name, cfg) in &graph.nodes {
        if cfg
            .module_type
            .eq_ignore_ascii_case(audio_engine::modules::names::MODULE_NEURAL_AMP)
            && !cfg
                .params
                .contains_key(audio_engine::modules::neural_amp::PARAM_NAM_JSON)
            && let Some(raw_model) = cfg
                .params
                .get(audio_engine::modules::neural_amp::PARAM_MODEL_PATH)
                .or_else(|| {
                    cfg.params
                        .get(audio_engine::modules::neural_amp::PARAM_MODEL)
                })
                .and_then(serde_json::Value::as_str)
        {
            let trimmed = raw_model.trim();
            if trimmed.starts_with('{') {
                resolved_nam_updates.push((node_name.clone(), trimmed.to_string()));
            } else if let Some(json) = workspace_files.get(trimmed) {
                resolved_nam_updates.push((node_name.clone(), json.clone()));
            } else {
                #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
                match crate::asset_resolver::resolve_relative_model_path(trimmed, base_dir) {
                    Ok(resolved_path) => {
                        match std::fs::read_to_string(std::path::Path::new(&resolved_path)) {
                            Ok(text) => resolved_nam_updates.push((node_name.clone(), text)),
                            Err(err) => {
                                tracing::debug!(
                                    path = %resolved_path,
                                    error = %err,
                                    "Could not read resolved .nam model file"
                                );
                            }
                        }
                    }
                    Err(searched) => {
                        tracing::debug!(
                            raw_model = %trimmed,
                            searched_count = searched.len(),
                            "Could not resolve .nam model path during graph hydration"
                        );
                    }
                }
            }
        }
        let Some(raw_patch) = cfg
            .params
            .get(PARAM_PATCH)
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        if is_inline_json_patch(raw_patch) {
            continue;
        }
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let maybe_json = resolve_tonarack_patch_json(raw_patch, workspace_files, base_dir);
        #[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
        let maybe_json = resolve_tonarack_patch_json(raw_patch, workspace_files);
        if let Some(json) = maybe_json {
            resolved_updates.push((node_name.clone(), json));
        }
    }
    for (node_name, json) in resolved_updates {
        if let Some(cfg) = graph.nodes.get_mut(&node_name) {
            cfg.params
                .insert(String::from(PARAM_PATCH), serde_json::Value::String(json));
        }
    }
    for (node_name, json) in resolved_nam_updates {
        if let Some(cfg) = graph.nodes.get_mut(&node_name) {
            cfg.params.insert(
                String::from(audio_engine::modules::neural_amp::PARAM_NAM_JSON),
                serde_json::Value::String(json),
            );
        }
    }
}

fn find_track_plugin_call_token_range(tokens: &[Token], track: &str) -> Option<(usize, usize)> {
    let mut i = 0usize;
    while i + 3 < tokens.len() {
        let matches_binding = tokens[i].token_type == TokenType::Ident
            && tokens[i].value.as_str() == track
            && tokens[i + 1].token_type == TokenType::Assign;
        if matches_binding {
            let mut j = i + 2;
            let limit = (i + MAX_DISCOVERABLE_CONSTRUCTOR_TOKENS).min(tokens.len());
            while j + 1 < limit {
                let is_plugin_ctor = tokens[j].token_type == TokenType::Ident
                    && (tokens[j].value.as_str() == CONSTRUCTOR_CLAP
                        || tokens[j].value.as_str() == CONSTRUCTOR_VST3);
                if is_plugin_ctor && tokens[j + 1].token_type == TokenType::LParen {
                    let open_idx = j + 1;
                    let mut depth = 0usize;
                    let mut k = open_idx;
                    while k < tokens.len() {
                        match tokens[k].token_type {
                            TokenType::LParen => depth += 1,
                            TokenType::RParen => {
                                depth = depth.saturating_sub(1);
                                if depth == 0 {
                                    return Some((open_idx, k));
                                }
                            }
                            _ => {}
                        }
                        k += 1;
                    }
                    return None;
                }
                if tokens[j].start.line != tokens[i].start.line {
                    break;
                }
                j += 1;
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use tona_studio_protocol::tonarack_patch::default_embedded_plugin_patch_spec;

    use super::*;

    #[test]
    fn saves_sidecar_patch_cleanly_within_100_chars_and_roundtrips() {
        let source = "\
bpm: 128

tona_rack_modular = Clap(\"TonaRack.clap\")

tona_rack_modular > out
";
        assert!(is_tonarack_plugin_declaration(
            "Clap",
            "Clap",
            Some("tona_rack_modular"),
            source
        ));
        assert_eq!(
            extract_tonarack_patch_ref(source, "tona_rack_modular"),
            None
        );

        let raw_json = serde_json::to_string(&default_embedded_plugin_patch_spec())
            .expect("serialize default spec");
        let saved = save_tonarack_patch_sidecar(source, "tona_rack_modular", &raw_json)
            .expect("save sidecar patch");
        assert_eq!(saved.patch_path, "patches/tona_rack_modular.tonarack.json");
        assert!(saved.pretty_json.contains('\n'));
        assert!(
            !saved.updated_source.contains("\\\""),
            "updated .tona must never contain backslash-escaped JSON: {}",
            saved.updated_source
        );
        let decl_line = saved
            .updated_source
            .lines()
            .find(|l| l.starts_with("tona_rack_modular"))
            .expect("declaration line");
        assert!(
            decl_line.len() <= 100,
            "declaration line exceeds SPEC 100-char limit ({}): {decl_line}",
            decl_line.len()
        );
        assert_eq!(
            format_script(&saved.updated_source),
            saved.updated_source,
            "updated .tona must be canonical/idempotent under tona-fmt"
        );
        assert_eq!(
            extract_tonarack_patch_ref(&saved.updated_source, "tona_rack_modular").as_deref(),
            Some("patches/tona_rack_modular.tonarack.json")
        );

        let mut ws = BTreeMap::new();
        ws.insert(saved.patch_path.clone(), saved.pretty_json.clone());
        let resolved = resolve_tonarack_patch_json(
            &saved.patch_path,
            &ws,
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            None,
        )
        .expect("resolve from workspace_files");
        let reparsed: TonaRackPatchSpec =
            serde_json::from_str(&resolved).expect("reparse resolved patch");
        assert_eq!(reparsed, default_embedded_plugin_patch_spec());
    }

    #[test]
    fn rejects_unsafe_traversal_paths_and_supports_triple_quoted_inline_json() {
        let ws = BTreeMap::new();
        for bad in [
            "../etc/passwd.json",
            "/etc/shadow.json",
            "patches/../../secret.json",
            "patches\\windows.json",
            "patches/bad.txt",
        ] {
            assert_eq!(
                resolve_tonarack_patch_json(
                    bad,
                    &ws,
                    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
                    None,
                ),
                None,
                "must reject unsafe path '{bad}'"
            );
        }

        let inline_triple = "\
bpm: 120
lead = Clap(\"TonaRack.clap\", patch: \"\"\"
{\"version\":1,\"nodes\":[],\"wires\":[]}
\"\"\")
lead > out
";
        let extracted = extract_tonarack_patch_ref(inline_triple, "lead")
            .expect("extract triple-quoted inline patch");
        assert!(is_inline_json_patch(&extracted));
        let resolved = resolve_tonarack_patch_json(
            &extracted,
            &ws,
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            None,
        )
        .expect("resolve inline JSON");
        assert_eq!(resolved, "{\"version\":1,\"nodes\":[],\"wires\":[]}");
    }

    #[cfg(feature = "pack-archive")]
    #[test]
    fn project_tree_zip_roundtrips_sidecar_tonarack_patches() {
        let source = "\
bpm: 128

rack = Clap(\"TonaRack.clap\", patch: \"patches/rack.tonarack.json\")

rack > out
";
        let raw_json = serde_json::to_string(&default_embedded_plugin_patch_spec())
            .expect("serialize default spec");
        let saved = save_tonarack_patch_sidecar(source, "rack", &raw_json).expect("save sidecar");
        let ws = crate::workspace::TonaWorkspace::from_bare_sources(
            saved.updated_source,
            BTreeMap::new(),
        );
        let mut tree = crate::workspace::project_tree_from_workspace(
            &ws,
            &BTreeMap::new(),
            Some("Patch Zip Demo"),
        )
        .expect("build tree");
        tree.patch_files
            .insert(saved.patch_path.clone(), saved.pretty_json.clone());
        let zip_bytes = crate::workspace::package_project_tree_zip(&tree).expect("package zip");
        let unpacked = crate::workspace::unpack_project_tree_zip(&zip_bytes).expect("unpack zip");
        assert_eq!(
            unpacked.patch_files.get(&saved.patch_path),
            Some(&saved.pretty_json)
        );
    }
}
