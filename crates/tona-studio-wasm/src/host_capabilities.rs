//! Shared host capability resolution, `MissingPolicy` switching, and frozen-stem substitution
//! for `WasmStudioWorker` and off-`AudioWorklet` graph compilation (`SPEC.md` §21.2).

use alloc::{collections::BTreeMap, string::String};

use serde::Serialize;
use tonalang::{
    CompileResult,
    capabilities::{MissingPolicy, RequiredCapabilities},
    workspace::{
        FROZEN_STEMS_SUBDIR_PREFIX, ProjectManifest, ProjectTreeSnapshot, resolve_host_requirements,
    },
};

use crate::worker::WasmStudioWorker;

#[derive(Debug, Serialize)]
pub struct CapabilitiesReportDto<'a> {
    pub status: &'static str,
    pub missing_policy: &'a str,
    pub capabilities: RequiredCapabilities,
    pub can_download_models: bool,
}

fn build_wasm_tree_snapshot(worker: &WasmStudioWorker, source: &str) -> ProjectTreeSnapshot {
    let mut track_files = BTreeMap::new();
    let mut patch_files = BTreeMap::new();
    for (rel_path, content) in &worker.core.state().workspace_files {
        if tonalang::lens::is_workspace_patch_sidecar_key(rel_path)
            || tonalang::lens::is_workspace_nam_model_key(rel_path)
        {
            patch_files.insert(rel_path.clone(), content.clone());
        } else if tonalang::evaluator::modules::virtual_files::is_virtual_import_file_key(rel_path)
        {
            track_files.insert(rel_path.clone(), content.clone());
        }
    }
    let manifest_json = worker.imported_manifest_json.clone().unwrap_or_else(|| {
        serde_json::to_string(&ProjectManifest::new_starter("Untitled", 120.0)).unwrap_or_else(
            |err| {
                tracing::warn!(error = %err, "Failed serializing default ProjectManifest");
                String::from("{}")
            },
        )
    });
    let mut samples = BTreeMap::new();
    for (rel_path, bytes) in &worker.sample_wav_blobs {
        if bytes.is_empty() {
            continue;
        }
        let clean = rel_path.trim().trim_start_matches("./");
        if !clean.is_empty() {
            samples.insert(String::from(clean), bytes.clone());
        }
    }
    ProjectTreeSnapshot {
        root_dir_name: worker.project_id.clone(),
        main_source: String::from(source),
        track_files,
        patch_files,
        manifest_json,
        samples,
    }
}

impl WasmStudioWorker {
    /// Returns `true` when this worker either has a non-default [`MissingPolicy`] or holds
    /// imported `audio_lock` / `frozen/*.flac` stem assets.
    #[must_use]
    pub fn has_custom_host_resolution(&self) -> bool {
        self.missing_policy != MissingPolicy::Error
            || self.imported_manifest_json.is_some()
            || self.sample_wav_blobs.keys().any(|k| {
                k.trim()
                    .trim_start_matches("./")
                    .starts_with(FROZEN_STEMS_SUBDIR_PREFIX)
            })
    }

    /// Compiles `source` against virtual companion files, fresh frozen stems, and `self.missing_policy`.
    #[must_use]
    pub fn compile_with_host_resolution(&self, source: &str) -> CompileResult {
        let ws = &self.core.state().workspace_files;
        if !self.has_custom_host_resolution() {
            return (*tonalang::lens::compile_cached_arc_with_virtual_files(source, ws)).clone();
        }
        let compile_once = || tonalang::compile_with_virtual_files(source, ws);
        let mut compile_res = compile_once();
        let tree = build_wasm_tree_snapshot(self, source);
        if let Err(err) =
            resolve_host_requirements(&mut compile_res, &tree, self.missing_policy, compile_once)
        {
            tracing::warn!(error = %err, "Failed resolving WASM studio frozen stems");
        }
        compile_res
    }

    /// Compiles `source` against `sample_keys`, virtual companion files, fresh frozen stems, and
    /// `self.missing_policy` (used by offline WAV/FLAC/stems exports).
    #[must_use]
    pub fn compile_with_host_resolution_for_samples(
        &self,
        source: &str,
        sample_keys: &[String],
    ) -> CompileResult {
        let ws = &self.core.state().workspace_files;
        let compile_once = || {
            tonalang::evaluator::bounce::compile_source_with_sample_keys_and_virtual_files(
                source,
                None,
                ws,
                sample_keys,
            )
        };
        let mut compile_res = compile_once();
        if self.has_custom_host_resolution() {
            let tree = build_wasm_tree_snapshot(self, source);
            if let Err(err) = resolve_host_requirements(
                &mut compile_res,
                &tree,
                self.missing_policy,
                compile_once,
            ) {
                tracing::warn!(error = %err, "Failed resolving WASM studio offline export frozen stems");
            }
        }
        compile_res
    }

    /// Updates `self.missing_policy`, invalidates cached worklet graphs, and refreshes document lens & audio.
    pub fn handle_set_missing_policy(&mut self, raw_policy: &str) -> (serde_json::Value, bool) {
        let policy = match MissingPolicy::parse(raw_policy) {
            Ok(p) => p,
            Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
        };
        self.missing_policy = policy;
        crate::precompiled_worklet::invalidate_worklet_compile_cache();
        self.bump_workspace_cache_epoch();
        self.build_document_updated_response(false)
    }

    /// Returns the structured [`CapabilitiesReportDto`] for `code_override` or the active document.
    #[must_use]
    pub fn handle_get_missing_capabilities(
        &self,
        code_override: Option<&str>,
    ) -> (serde_json::Value, bool) {
        let src = code_override.unwrap_or_else(|| self.core.state().code_text.as_str());
        let ws = &self.core.state().workspace_files;
        let capabilities = tonalang::compile_with_virtual_files(src, ws).required_capabilities();
        let dto = CapabilitiesReportDto {
            status: "capabilities_report",
            missing_policy: self.missing_policy.as_str(),
            capabilities,
            can_download_models: true,
        };
        (crate::wasm_dtos::to_json_val(&dto), false)
    }
}

#[cfg(test)]
mod tests {
    use tonalang::workspace::{
        build_canonical_project_tree, compute_track_dependency_digest, freeze_tracks_into_tree,
        package_project_tree_bundle_v3, parse_tree_manifest,
    };

    use super::*;
    use crate::{
        precompiled_worklet::{PrecompiledScriptPayload, WorkletCompileResponse},
        tona_studio_wasm_compile_worklet_graph_json, tona_studio_wasm_execute_bridge_command_json,
        tona_studio_wasm_init_for_project,
    };

    #[derive(Serialize)]
    struct ImportBundleReq<'a> {
        cmd: &'static str,
        bundle_bytes: &'a [u8],
    }

    #[derive(Serialize)]
    struct ImportZipReq<'a> {
        cmd: &'static str,
        zip_bytes: &'a [u8],
    }

    #[test]
    fn wasm_worker_missing_policy_and_lossless_flac_frozen_bundle_resolution() {
        let _guard = crate::TEST_GLOBAL_WORKER_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pid = "wasm_ml107_host_res";
        tona_studio_wasm_init_for_project(pid);

        let plug_src = r#"bpm: 120
vox = Vst3("/nonexistent/MissingSynth.vst3")
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;
        let load_req = serde_json::to_string(&serde_json::Map::from_iter([
            (String::from("cmd"), serde_json::Value::from("load_script")),
            (String::from("code"), serde_json::Value::from(plug_src)),
        ]))
        .expect("json");
        let _loaded = tona_studio_wasm_execute_bridge_command_json(&load_req, pid);

        // 1. Default `error` policy rejects missing plugin in off-worklet compile.
        let err_compile: WorkletCompileResponse =
            serde_json::from_str(&tona_studio_wasm_compile_worklet_graph_json(plug_src, pid))
                .expect("parse compile resp");
        assert!(!err_compile.ok, "default policy must reject missing plugin");

        // 2. `set_missing_policy: "ignore"` allows compilation and stamps `missing_policy`.
        let set_ign = r#"{"cmd":"set_missing_policy","policy":"ignore"}"#;
        let _ign_resp = tona_studio_wasm_execute_bridge_command_json(set_ign, pid);
        let ign_compile: WorkletCompileResponse =
            serde_json::from_str(&tona_studio_wasm_compile_worklet_graph_json(plug_src, pid))
                .expect("parse ignore compile");
        assert!(
            ign_compile.ok,
            "ignore policy must compile: {:?}",
            ign_compile.error
        );

        let caps_resp: serde_json::Value =
            serde_json::from_str(&tona_studio_wasm_execute_bridge_command_json(
                r#"{"cmd":"get_missing_capabilities"}"#,
                pid,
            ))
            .expect("caps json");
        let caps_inner = caps_resp.get("response").unwrap_or(&caps_resp);
        assert_eq!(caps_inner["missing_policy"], "ignore");

        // 3. Reset to strict `error` policy, import a `.tona` v3 bundle carrying a fresh
        //    `LosslessFlac24` frozen stem, and verify off-worklet compile substitutes `__frozen_stem_vox`!
        let _set_err = tona_studio_wasm_execute_bridge_command_json(
            r#"{"cmd":"set_missing_policy","policy":"error"}"#,
            pid,
        );
        let donor_src = r#"bpm: 120
vox = Saw(cutoff: 1.4khz)
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;
        let donor_compiled = tonalang::compile(donor_src);
        let donor_caps = donor_compiled.required_capabilities();
        let donor_graph = donor_compiled.graph.expect("donor compiles");
        let mut donor_tree =
            build_canonical_project_tree(donor_src, &BTreeMap::new(), &BTreeMap::new(), Some("w"))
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
            build_canonical_project_tree(plug_src, &BTreeMap::new(), &BTreeMap::new(), Some("w"))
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
        target_tree.manifest_json = serde_json::to_string_pretty(&manifest).expect("json");
        target_tree.samples.insert(
            String::from("frozen/vox.flac"),
            donor_tree
                .samples
                .get("frozen/vox.flac")
                .expect("flac")
                .clone(),
        );
        let bundle_bytes = package_project_tree_bundle_v3(&target_tree).expect("bundle v3");

        let imp_json = serde_json::to_string(&ImportBundleReq {
            cmd: "import_seekable_tona_bundle_v3",
            bundle_bytes: &bundle_bytes,
        })
        .expect("serialize import");
        let imp_resp: serde_json::Value = serde_json::from_str(
            &tona_studio_wasm_execute_bridge_command_json(&imp_json, pid),
        )
        .expect("import resp");
        let imp_inner = imp_resp.get("response").unwrap_or(&imp_resp);
        let imported_code = imp_inner["code"].as_str().expect("imported code");

        let froz_compile: WorkletCompileResponse = serde_json::from_str(
            &tona_studio_wasm_compile_worklet_graph_json(imported_code, pid),
        )
        .expect("compile imported bundle");
        assert!(
            froz_compile.ok,
            "v3 bundle with fresh frozen stem must compile under Error policy: {:?}",
            froz_compile.error
        );
        let payload: PrecompiledScriptPayload = serde_json::from_str(
            froz_compile
                .compiled_graph_json
                .as_deref()
                .expect("payload"),
        )
        .expect("parse payload");
        assert!(
            payload.graph.nodes.contains_key("__frozen_stem_vox"),
            "expected __frozen_stem_vox in worklet graph, got: {:?}",
            payload.graph.nodes.keys().collect::<alloc::vec::Vec<_>>()
        );

        // 4. Offline WAV export (master + isolated `vox` stem) must succeed via the frozen stem!
        let export_master = crate::with_worker(|w| w.export_wav(24_000, 16, None))
            .expect("WASM export_wav master must resolve fresh frozen stem");
        let master_buf =
            tonalang::ffi_offline_render::decode_wav_bytes_to_sample_buffer(&export_master)
                .expect("decode master wav");
        let master_peak = master_buf
            .data
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(master_peak > 0.01, "frozen master WAV must be audible");

        let export_vox =
            crate::with_worker(|w| w.export_wav(24_000, 16, Some(String::from("vox"))))
                .expect("WASM export_wav isolated `vox` stem must resolve fresh frozen stem");
        let vox_buf = tonalang::ffi_offline_render::decode_wav_bytes_to_sample_buffer(&export_vox)
            .expect("decode vox stem wav");
        let vox_peak = vox_buf
            .data
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(vox_peak > 0.01, "isolated frozen `vox` WAV must be audible");

        // 5. Re-exporting a `.tona` v3 bundle from WASM Studio must preserve `audio_lock` + FLAC!
        let re_resp: serde_json::Value =
            serde_json::from_str(&tona_studio_wasm_execute_bridge_command_json(
                r#"{"cmd":"export_seekable_tona_bundle_v3"}"#,
                pid,
            ))
            .expect("re-export json");
        let re_inner = re_resp.get("response").unwrap_or(&re_resp);
        let re_bytes: alloc::vec::Vec<u8> = re_inner["bundle_bytes"]
            .as_array()
            .expect("bundle_bytes array")
            .iter()
            .map(|v| u8::try_from(v.as_u64().expect("byte u64")).expect("u8"))
            .collect();
        let re_tree = tonalang::workspace::unpack_tona_bundle_v3_to_tree(&re_bytes)
            .expect("unpack re-exported WASM v3 bundle");
        let re_manifest = parse_tree_manifest(&re_tree).expect("re-exported WASM manifest");
        assert!(
            re_manifest.audio_lock.frozen_stems.contains_key("vox"),
            "WASM re-export must preserve audio_lock.frozen_stems"
        );
        assert_eq!(
            re_tree.samples.get("frozen/vox.flac"),
            target_tree.samples.get("frozen/vox.flac"),
            "WASM re-export must preserve lossless 24-bit frozen FLAC bytes"
        );

        // 6. Importing a project tree `.zip` preserves exact raw 24-bit FLAC bytes (never overwritten
        //    with re-encoded WAV bytes), and importing a second ZIP without frozen stems purges old ones!
        let zip_bytes =
            tonalang::workspace::package_project_tree_zip(&target_tree).expect("package zip");
        let zip_req = serde_json::to_string(&ImportZipReq {
            cmd: "import_project_tree_zip",
            zip_bytes: &zip_bytes,
        })
        .expect("serialize zip import");
        let zip_resp: serde_json::Value =
            serde_json::from_str(&tona_studio_wasm_execute_bridge_command_json(&zip_req, pid))
                .expect("zip import resp");
        let zip_code = zip_resp
            .get("response")
            .unwrap_or(&zip_resp)
            .get("code")
            .and_then(serde_json::Value::as_str)
            .expect("zip imported code");
        let zip_compile: WorkletCompileResponse =
            serde_json::from_str(&tona_studio_wasm_compile_worklet_graph_json(zip_code, pid))
                .expect("compile zip worklet");
        assert!(
            zip_compile.ok,
            "ZIP import with fresh frozen FLAC must compile under Error policy: {:?}",
            zip_compile.error
        );
        let zip_payload: PrecompiledScriptPayload =
            serde_json::from_str(zip_compile.compiled_graph_json.as_deref().expect("payload"))
                .expect("parse zip payload");
        assert!(zip_payload.graph.nodes.contains_key("__frozen_stem_vox"));

        let clean_tree =
            build_canonical_project_tree(donor_src, &BTreeMap::new(), &BTreeMap::new(), Some("w2"))
                .expect("clean tree");
        let clean_zip =
            tonalang::workspace::package_project_tree_zip(&clean_tree).expect("clean zip");
        let clean_req = serde_json::to_string(&ImportZipReq {
            cmd: "import_project_tree_zip",
            zip_bytes: &clean_zip,
        })
        .expect("serialize clean zip");
        let _clean_resp = tona_studio_wasm_execute_bridge_command_json(&clean_req, pid);
        let leaked = crate::with_worker(|w| w.sample_wav_blobs.contains_key("frozen/vox.flac"));
        assert!(!leaked, "importing a new ZIP must purge prior frozen stems");
    }
}
