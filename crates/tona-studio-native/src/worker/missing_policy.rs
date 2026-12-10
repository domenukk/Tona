//! Active [`MissingPolicy`] state and host-resolved compilation wrapper for the native
//! push-port worker and native offline exporter (`SPEC.md` §21.2).

use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
};

use tonalang::{
    CompileResult,
    capabilities::MissingPolicy,
    workspace::{
        AUDIO_SUBDIR_PREFIX, FROZEN_STEMS_SUBDIR_PREFIX, PROJECT_MANIFEST_FILENAME,
        ProjectManifest, ProjectTreeSnapshot, SAMPLES_SUBDIR_PREFIX, collect_asset_subdir_bytes,
        resolve_host_requirements,
    },
};

const POLICY_ERROR_TAG: u8 = 0;
const POLICY_IGNORE_TAG: u8 = 1;
const POLICY_REPLACE_TAG: u8 = 2;
const WORKSPACE_SUBDIR_NAME: &str = "workspace";

static ACTIVE_NATIVE_MISSING_POLICY: AtomicU8 = AtomicU8::new(POLICY_ERROR_TAG);

/// Returns the active [`MissingPolicy`] configured for the native studio worker.
#[must_use]
pub fn get_native_missing_policy() -> MissingPolicy {
    match ACTIVE_NATIVE_MISSING_POLICY.load(Ordering::Relaxed) {
        POLICY_IGNORE_TAG => MissingPolicy::Ignore,
        POLICY_REPLACE_TAG => MissingPolicy::Replace,
        _ => MissingPolicy::Error,
    }
}

/// Sets the active [`MissingPolicy`] for subsequent native audio driver graph syncs.
pub fn set_native_missing_policy(policy: MissingPolicy) {
    let code = match policy {
        MissingPolicy::Error => POLICY_ERROR_TAG,
        MissingPolicy::Ignore => POLICY_IGNORE_TAG,
        MissingPolicy::Replace => POLICY_REPLACE_TAG,
    };
    ACTIVE_NATIVE_MISSING_POLICY.store(code, Ordering::Relaxed);
}

fn candidate_asset_roots(base_dir: Option<&Path>) -> Vec<&Path> {
    let Some(dir) = base_dir else {
        return Vec::new();
    };
    let mut roots = Vec::with_capacity(2);
    if dir
        .file_name()
        .is_some_and(|name| name == WORKSPACE_SUBDIR_NAME)
        && let Some(parent) = dir.parent()
    {
        roots.push(parent);
    }
    roots.push(dir);
    roots
}

fn load_native_manifest_json(roots: &[&Path]) -> (Option<String>, bool) {
    for &root in roots.iter().rev() {
        let path = root.join(PROJECT_MANIFEST_FILENAME);
        match std::fs::read_to_string(&path) {
            Ok(raw) if !raw.trim().is_empty() => {
                match serde_json::from_str::<ProjectManifest>(&raw) {
                    Ok(parsed) => return (Some(raw), !parsed.audio_lock.is_empty()),
                    Err(err) => {
                        match serde_json::from_str::<tona_project_store::ProjectManifest>(&raw) {
                            Ok(_) => {
                                // `<proj>/project.json` written by `FsProjectStore` is the local WAL
                                // store metadata manifest, not a `tonalang` `audio_lock` manifest.
                            }
                            Err(store_err) => {
                                tracing::warn!(
                                    path = %path.display(),
                                    workspace_error = %err,
                                    store_error = %store_err,
                                    "Malformed project.json in native project root"
                                );
                                return (Some(raw), true);
                            }
                        }
                    }
                }
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "Failed reading native project.json");
            }
        }
    }
    (None, false)
}

fn build_native_tree_snapshot(
    code: &str,
    roots: &[&Path],
    workspace_files: &BTreeMap<String, String>,
    manifest_override: Option<String>,
) -> ProjectTreeSnapshot {
    let mut track_files = BTreeMap::new();
    let mut patch_files = BTreeMap::new();
    for (rel_path, content) in workspace_files {
        if tonalang::lens::is_workspace_sidecar_asset_key(rel_path) {
            patch_files.insert(rel_path.clone(), content.clone());
        } else if tonalang::evaluator::modules::virtual_files::is_virtual_import_file_key(rel_path)
        {
            track_files.insert(rel_path.clone(), content.clone());
        }
    }
    let mut samples = BTreeMap::new();
    for &root in roots {
        collect_asset_subdir_bytes(root, SAMPLES_SUBDIR_PREFIX, &mut samples);
        collect_asset_subdir_bytes(root, AUDIO_SUBDIR_PREFIX, &mut samples);
        collect_asset_subdir_bytes(root, FROZEN_STEMS_SUBDIR_PREFIX, &mut samples);
    }
    let manifest_json = manifest_override.unwrap_or_else(|| {
        serde_json::to_string(&ProjectManifest::new_starter("Untitled", 120.0)).unwrap_or_else(
            |err| {
                tracing::warn!(error = %err, "Failed serializing default native ProjectManifest");
                String::from("{}")
            },
        )
    });
    let root_dir_name = roots.last().and_then(|p| p.file_name()).map_or_else(
        || String::from("tona_project"),
        |n| n.to_string_lossy().into_owned(),
    );
    ProjectTreeSnapshot {
        root_dir_name,
        main_source: String::from(code),
        track_files,
        patch_files,
        manifest_json,
        samples,
    }
}

fn resolve_native_compile(
    code: &str,
    base_dir: Option<&Path>,
    workspace_files: &BTreeMap<String, String>,
    compile_once: impl Fn() -> CompileResult,
) -> CompileResult {
    let policy = get_native_missing_policy();
    let roots = candidate_asset_roots(base_dir);
    let (manifest_opt, has_lock) = load_native_manifest_json(&roots);
    let has_frozen_dir = roots.iter().any(|root| {
        root.join(FROZEN_STEMS_SUBDIR_PREFIX.trim_end_matches('/'))
            .is_dir()
    });

    let mut res = compile_once();
    if policy == MissingPolicy::Error && !has_lock && !has_frozen_dir {
        return res;
    }
    let tree = build_native_tree_snapshot(code, &roots, workspace_files, manifest_opt);
    if let Err(err) = resolve_host_requirements(&mut res, &tree, policy, compile_once) {
        tracing::warn!(error = %err, "Failed resolving native push-port frozen stems");
    }
    res
}

/// Compiles `code` with `base_dir`, `workspace_files`, fresh `frozen/*.flac` stems, and
/// [`get_native_missing_policy`].
#[must_use]
pub fn compile_native_driver_source(
    code: &str,
    base_dir: Option<&Path>,
    workspace_files: &BTreeMap<String, String>,
) -> CompileResult {
    resolve_native_compile(code, base_dir, workspace_files, || {
        tonalang::compile_with_base_dir_and_virtual_files(code, base_dir, workspace_files)
    })
}

/// Compiles `code` with `sample_keys`, `base_dir`, `workspace_files`, fresh `frozen/*.flac` stems,
/// and [`get_native_missing_policy`] (used by native offline WAV/FLAC/stems exports).
#[must_use]
pub fn compile_native_driver_source_with_samples(
    code: &str,
    base_dir: Option<&Path>,
    workspace_files: &BTreeMap<String, String>,
    sample_keys: &[String],
) -> CompileResult {
    resolve_native_compile(code, base_dir, workspace_files, || {
        tonalang::evaluator::bounce::compile_source_with_sample_keys_and_virtual_files(
            code,
            base_dir,
            workspace_files,
            sample_keys,
        )
    })
}

#[cfg(test)]
mod tests {
    use tonalang::workspace::{
        build_canonical_project_tree, compute_track_dependency_digest, freeze_tracks_into_tree,
        parse_tree_manifest, write_project_tree_to_dir,
    };

    use super::*;

    #[test]
    fn native_driver_compile_substitutes_fresh_frozen_stem_under_error_policy() {
        set_native_missing_policy(MissingPolicy::Error);
        let donor_src = r#"bpm: 120
vox = Saw(cutoff: 1.4khz)
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;
        let plug_src = r#"bpm: 120
vox = Vst3("/nonexistent/MissingNativePushPort.vst3")
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;
        let donor_compiled = tonalang::compile(donor_src);
        let donor_caps = donor_compiled.required_capabilities();
        let donor_graph = donor_compiled.graph.expect("donor compiles");
        let mut donor_tree =
            build_canonical_project_tree(donor_src, &BTreeMap::new(), &BTreeMap::new(), Some("np"))
                .expect("donor tree");
        freeze_tracks_into_tree(
            &mut donor_tree,
            &donor_graph,
            &donor_caps,
            &[String::from("vox")],
            24_000.0,
            2.0,
        )
        .expect("freeze donor");

        let mut target_tree =
            build_canonical_project_tree(plug_src, &BTreeMap::new(), &BTreeMap::new(), Some("np"))
                .expect("target tree");
        let mut manifest = parse_tree_manifest(&target_tree).expect("target manifest");
        manifest.audio_lock = parse_tree_manifest(&donor_tree)
            .expect("donor manifest")
            .audio_lock;
        manifest
            .audio_lock
            .frozen_stems
            .get_mut("vox")
            .expect("vox stem")
            .source_sha256_hex = compute_track_dependency_digest(&target_tree, "vox");
        target_tree.manifest_json = serde_json::to_string_pretty(&manifest).expect("manifest json");
        target_tree.samples.insert(
            String::from("frozen/vox.flac"),
            donor_tree
                .samples
                .get("frozen/vox.flac")
                .expect("frozen flac")
                .clone(),
        );

        let dir = tempfile::tempdir().expect("tempdir");
        write_project_tree_to_dir(&target_tree, dir.path()).expect("write project tree");
        let ws_subdir = dir.path().join("workspace");
        std::fs::create_dir_all(&ws_subdir).expect("create workspace subdir");

        let res = compile_native_driver_source(plug_src, Some(&ws_subdir), &BTreeMap::new());
        let graph = res
            .graph
            .as_ref()
            .expect("native driver must resolve fresh frozen stem from parent project root");
        assert!(
            graph.nodes.contains_key("__frozen_stem_vox"),
            "expected __frozen_stem_vox, got: {:?}",
            graph.nodes.keys().collect::<Vec<_>>()
        );

        let lens = tonalang::lens::extract_document_lens(plug_src);
        let empty_bank = BTreeMap::new();
        let track_ids = vec![String::from("vox")];
        let req = tonalang::ffi_offline_render::OfflineRenderRequest {
            duration_seconds: Some(0.5),
            sample_rate: Some(24_000),
            bit_depth: Some(16),
            ..Default::default()
        };
        let compiled_export = compile_native_driver_source_with_samples(
            plug_src,
            Some(dir.path()),
            &BTreeMap::new(),
            &[],
        );
        let stems = tonalang::ffi_offline_render::try_render_offline_stems_single_pass_compiled(
            plug_src,
            &lens,
            &empty_bank,
            tonalang::ffi_offline_render::OfflineStemsStreamSpec {
                defaults: tonalang::ffi_offline_render::OfflineRenderDefaults {
                    sample_rate: 24_000.0,
                    bpm: 120.0,
                },
                request: &req,
                track_ids: &track_ids,
                stem_mode: tonalang::ffi_offline_render::StemRenderMode::PostBusIsolated,
                base_dir: Some(dir.path()),
            },
            compiled_export,
        )
        .expect("single-pass native export with frozen stem must succeed");
        let master_peak = stems
            .master_left
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        let vox_peak = stems
            .stems
            .first()
            .expect("vox stem")
            .1
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            master_peak > 0.01 && vox_peak > 0.01,
            "frozen native offline export must be audible (master={master_peak}, vox={vox_peak})"
        );
    }

    #[test]
    fn native_driver_compile_skips_store_manifest_but_rejects_malformed_manifest() {
        let store_dir = tempfile::tempdir().expect("store tempdir");
        let store_manifest = tona_project_store::ProjectManifest::new("proj-1", "Store Project");
        store_manifest
            .save(store_dir.path().join(PROJECT_MANIFEST_FILENAME))
            .expect("save store manifest");

        let src = r#"bpm: 124
lead = Saw(cutoff: 1800hz)
#intro 1bar {
    lead [C4 E4 G4 B4]
}
"#;
        for policy in [
            MissingPolicy::Error,
            MissingPolicy::Ignore,
            MissingPolicy::Replace,
        ] {
            set_native_missing_policy(policy);
            let res = compile_native_driver_source(src, Some(store_dir.path()), &BTreeMap::new());
            let has_err = res.diagnostics.iter().any(|d| d.severity == "error");
            assert!(
                !has_err && res.graph.is_some(),
                "store project.json must not fail tonalang compile under {policy:?}: {:?}",
                res.diagnostics
            );
        }

        let corrupt_dir = tempfile::tempdir().expect("corrupt tempdir");
        std::fs::write(
            corrupt_dir.path().join(PROJECT_MANIFEST_FILENAME),
            "{ not valid json",
        )
        .expect("write corrupt manifest");
        set_native_missing_policy(MissingPolicy::Error);
        let corrupt_res =
            compile_native_driver_source(src, Some(corrupt_dir.path()), &BTreeMap::new());
        let corrupt_has_err = corrupt_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error");
        assert!(
            corrupt_has_err,
            "genuinely malformed project.json must still surface an error"
        );
    }
}
