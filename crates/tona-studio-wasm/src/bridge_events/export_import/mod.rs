//! Offline WAV/Stem rendering, `.tona` v3 bundle, Ableton `.als`, MIDI `.mid`, and custom sample
//! bridge command handlers for [`WasmStudioWorker`].

use alloc::{collections::BTreeMap, format, string::String};

use serde::{Deserialize, Serialize};
use tonalang::{
    ffi_clip_derivation::lookup_sample_buffer,
    ffi_offline_render::{
        TempoMapWindowQuery, parse_ableton_als_to_source, resolve_tempo_map_window_duration_seconds,
    },
    workspace::{
        MidiImportMode, ProjectManifest, SeekableTonaBundle, TonaBundleCompression,
        TonaBundleReader, TonaWorkspace, append_midi_smf_to_source, compute_sha256_bytes_hex,
        export_workspace_to_ableton_als_bytes, export_workspace_to_ableton_als_xml,
        export_workspace_to_midi_smf, import_midi_smf_to_source, import_midi_smf_to_workspace,
    },
};

use self::project_catalog::derive_project_title_from_vs_filename;
use crate::{
    bridge_commands::BridgeCommandRequest,
    bridge_events::{ev_bool, ev_str},
    worker::WasmStudioWorker,
};

const DEFAULT_OPEN_AS_NEW_PROJECT: bool = true;

mod project_catalog;
mod workspace_snapshot;

#[derive(Debug, Default, Deserialize)]
struct BinaryPayloadMetaDto {
    #[serde(default, alias = "requestId")]
    request_id: Option<String>,
    #[serde(default)]
    append_to_project: Option<bool>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    logical_path: Option<String>,
    #[serde(default)]
    sha256_hex: Option<String>,
    #[serde(default, alias = "binaryField")]
    binary_field: Option<String>,
    #[serde(flatten)]
    req: BridgeCommandRequest,
}

#[derive(Debug, Serialize)]
struct BinaryCasRegisteredDto<'a> {
    status: &'static str,
    logical_path: &'a str,
    sha256_hex: &'a str,
    byte_len: usize,
    sample_rate: u32,
    channels: u16,
}

#[derive(Debug, Serialize)]
struct PreparedWasmExportRequestDto {
    status: &'static str,
    code: String,
    start_beat: f64,
    end_beat: f64,
    duration_seconds: f64,
}

impl WasmStudioWorker {
    /// Executes export, import, offline audio render, and custom sample bridge commands in WASM.
    pub(crate) fn execute_export_or_import_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> Option<(serde_json::Value, bool)> {
        match req.cmd.as_str() {
            "prepare_wasm_export_request" => {
                let code = self.resolve_export_source_with_workspace_files(
                    req.code.as_deref().or(req.source.as_deref()),
                    req.event.as_ref(),
                );
                let ws_files = &self.core.state().workspace_files;
                let lens =
                    tonalang::lens::extract_document_lens_arc_with_virtual_files(&code, ws_files);
                let compiled = self.compile_with_host_resolution(&code);
                let ev = req.event.as_ref();
                let explicit_dur = req
                    .video_duration_seconds
                    .or_else(|| req.duration_seconds.map(f64::from))
                    .or_else(|| {
                        ev.and_then(|e| crate::bridge_events::ev_f64(e, "duration_seconds"))
                    });
                let start_beat = req
                    .start_beat
                    .or_else(|| ev.and_then(|e| crate::bridge_events::ev_f64(e, "start_beat")));
                let end_beat = req
                    .end_beat
                    .or_else(|| ev.and_then(|e| crate::bridge_events::ev_f64(e, "end_beat")));
                let section_name = req
                    .section_name
                    .as_deref()
                    .or_else(|| ev.and_then(|e| ev_str(e, "section_name")));
                let (res_start, res_end, duration_seconds) =
                    resolve_tempo_map_window_duration_seconds(
                        &lens,
                        compiled.graph.as_ref(),
                        TempoMapWindowQuery {
                            default_bpm: self.core.state().transport.bpm.max(20.0),
                            explicit_duration_secs: explicit_dur,
                            start_beat,
                            end_beat,
                            section_name,
                        },
                    );
                Some((
                    crate::wasm_dtos::to_json_val(&PreparedWasmExportRequestDto {
                        status: "prepared_export_request",
                        code,
                        start_beat: res_start,
                        end_beat: res_end,
                        duration_seconds,
                    }),
                    false,
                ))
            }
            "render_offline_audio" | "render_mastered_offline_audio" => {
                Some(self.execute_render_offline_audio_bridge(req))
            }
            "export_flac_audio" => Some(self.execute_export_flac_audio_bridge(req)),
            "export_stems_zip" => Some(self.execute_export_stems_zip_bridge(req)),
            "list_projects" => Some((self.execute_list_projects_command(), false)),
            "create_project" => Some(self.execute_create_project_command(req)),
            "switch_project" | "open_saved_project" => {
                Some(self.execute_switch_project_command(req))
            }
            "save_project_as" => Some(self.execute_save_project_as_command(req)),
            "rename_project" => Some(self.execute_rename_project_command(req)),
            "delete_project" => Some(self.execute_delete_project_command(req)),
            "import_tona_file" => Some(self.execute_import_tona_file_command(req)),
            "load_custom_sample_wav" | "get_mipmap_waveform_pyramid" => {
                let sample_name = req
                    .sample_name
                    .as_deref()
                    .or(req.sample_path.as_deref())
                    .or(req.track_id.as_deref())
                    .unwrap_or("uploaded_sample.wav")
                    .trim()
                    .to_string();
                if req.cmd == "get_mipmap_waveform_pyramid"
                    && req.wav_bytes.is_none()
                    && let Some(existing) =
                        lookup_sample_buffer(&sample_name, |k| self.sample_bank.get(k)).cloned()
                {
                    let channels = existing.channels.max(1);
                    let total_frames = existing.data.len() / channels;
                    let pyramid =
                        audio_engine::dsp::waveform_pyramid::MipmapWaveformPyramid::build_from_interleaved(
                            &existing.data,
                            channels,
                            existing.sample_rate.max(1.0),
                        );
                    let sha256_hex = self
                        .sample_wav_blobs
                        .get(&sample_name)
                        .map_or_else(String::new, |b| compute_sha256_bytes_hex(b));
                    return Some((
                        crate::wasm_dtos::to_json_val(&crate::wasm_dtos::WaveformPyramidReadyDto {
                            status: "waveform_pyramid_ready",
                            track_id: sample_name,
                            sha256_hex,
                            sample_rate: existing.sample_rate,
                            total_frames,
                            pyramid,
                        }),
                        false,
                    ));
                }
                let wav_bytes = req.wav_bytes.as_deref().unwrap_or(&[]);
                match self.register_sample_wav_bytes(&sample_name, wav_bytes, true) {
                    Ok((decoded, canonical_wav)) => {
                        let sha256_hex = compute_sha256_bytes_hex(&canonical_wav);
                        let channels = decoded.channels.max(1);
                        let total_frames = decoded.data.len() / channels;
                        let sample_rate = decoded.sample_rate;
                        let pyramid =
                            audio_engine::dsp::waveform_pyramid::MipmapWaveformPyramid::build_from_interleaved(
                                &decoded.data,
                                channels,
                                sample_rate.max(1.0),
                            );
                        Some((
                            crate::wasm_dtos::to_json_val(
                                &crate::wasm_dtos::WaveformPyramidReadyDto {
                                    status: "waveform_pyramid_ready",
                                    track_id: sample_name,
                                    sha256_hex,
                                    sample_rate,
                                    total_frames,
                                    pyramid,
                                },
                            ),
                            false,
                        ))
                    }
                    Err(message) => Some((crate::wasm_dtos::error_response_val(message), false)),
                }
            }
            "export_project_tree_zip" | "export_project_tree" => {
                let ws = self.build_tona_workspace_snapshot_with_event(
                    req.code.as_deref().or(req.source.as_deref()),
                    req.bpm,
                    req.event.as_ref(),
                );
                let title = req
                    .title
                    .as_deref()
                    .or_else(|| req.event.as_ref().and_then(|ev| super::ev_str(ev, "title")));
                match tonalang::workspace::project_tree_from_workspace(
                    &ws,
                    &self.sample_wav_blobs,
                    title,
                ) {
                    Ok(tree) => {
                        let entry_names = tree.rooted_zip_paths();
                        let track_count = tree.track_files.len();
                        let sample_count = tree.samples.len();
                        match tonalang::workspace::package_project_tree_zip(&tree) {
                            Ok(zip_bytes) => {
                                let mut slots =
                                    crate::export_slots::BinaryExportSlotsDto::default();
                                let zip_bytes = crate::export_slots::stash_bytes_or_inline(
                                    &mut slots,
                                    "zip_bytes",
                                    zip_bytes,
                                );
                                Some((
                                    crate::wasm_dtos::to_json_val(
                                        &crate::wasm_dtos::ProjectTreeZipExportedDto {
                                            status: "project_tree_zip_exported",
                                            zip_bytes,
                                            entry_names,
                                            root_dir_name: tree.root_dir_name,
                                            track_count,
                                            sample_count,
                                            binary_export_slots: slots.into_option(),
                                        },
                                    ),
                                    false,
                                ))
                            }
                            Err(message) => {
                                Some((crate::wasm_dtos::error_response_val(message), false))
                            }
                        }
                    }
                    Err(message) => Some((crate::wasm_dtos::error_response_val(message), false)),
                }
            }
            "get_project_tree_snapshot" | "get_project_tree" => {
                let ws = self.build_tona_workspace_snapshot_with_event(
                    req.code.as_deref().or(req.source.as_deref()),
                    req.bpm,
                    req.event.as_ref(),
                );
                let title = req
                    .title
                    .as_deref()
                    .or_else(|| req.event.as_ref().and_then(|ev| super::ev_str(ev, "title")));
                match tonalang::workspace::project_tree_from_workspace(
                    &ws,
                    &self.sample_wav_blobs,
                    title,
                ) {
                    Ok(tree) => Some((
                        crate::wasm_dtos::to_json_val(
                            &crate::wasm_dtos::ProjectTreeSnapshotReadyDto {
                                status: "project_tree_snapshot_ready",
                                root_dir_name: tree.root_dir_name,
                                main_source: tree.main_source,
                                track_files: tree.track_files,
                                manifest_json: tree.manifest_json,
                                sample_paths: tree.samples.into_keys().collect(),
                            },
                        ),
                        false,
                    )),
                    Err(message) => Some((crate::wasm_dtos::error_response_val(message), false)),
                }
            }
            "import_project_tree_zip" | "import_project_tree" => {
                let zip_bytes = req
                    .zip_bytes
                    .as_deref()
                    .or(req.bundle_bytes.as_deref())
                    .unwrap_or(&[]);
                let tree = match tonalang::workspace::unpack_project_tree_zip(zip_bytes) {
                    Ok(tree) => tree,
                    Err(message) => {
                        return Some((crate::wasm_dtos::error_response_val(message), false));
                    }
                };
                self.imported_manifest_json = Some(tree.manifest_json.clone());
                self.sample_wav_blobs.retain(|k, _| {
                    !k.trim()
                        .trim_start_matches("./")
                        .starts_with(tonalang::workspace::FROZEN_STEMS_SUBDIR_PREFIX)
                });
                let mut registered_any_sample = false;
                for (rel_path, raw_bytes) in &tree.samples {
                    let clean_rel = rel_path.trim().trim_start_matches("./");
                    if clean_rel.starts_with(tonalang::workspace::FROZEN_STEMS_SUBDIR_PREFIX) {
                        self.sample_wav_blobs
                            .insert(String::from(clean_rel), raw_bytes.clone());
                        registered_any_sample = true;
                        continue;
                    }
                    match self.register_sample_wav_bytes(rel_path, raw_bytes, true) {
                        Ok(_) => registered_any_sample = true,
                        Err(err) => tracing::warn!(
                            "import_project_tree_zip sample '{}' decode warning: {err}",
                            rel_path
                        ),
                    }
                }
                crate::precompiled_worklet::invalidate_worklet_compile_cache();
                if registered_any_sample {
                    self.persist_samples_manifest_to_stores();
                    self.samples_manifest_dirty = true;
                }
                let combined_source = tree.to_joined_single_file_source();
                self.apply_mutated_code_state_only(combined_source);
                let mut inserted_extra = false;
                for (rel_path, track_src) in tree.track_files {
                    if !self.core.state().workspace_files.contains_key(&rel_path) {
                        self.core
                            .state_mut()
                            .workspace_files
                            .insert(rel_path.clone(), track_src);
                        if !self.core.state().last_changed_files.contains(&rel_path) {
                            self.core.state_mut().last_changed_files.push(rel_path);
                        }
                        inserted_extra = true;
                    }
                }
                if inserted_extra {
                    self.bump_workspace_cache_epoch();
                }
                self.sync_working_copy_to_jj_repo("Import project tree ZIP");
                Some(self.build_document_updated_response(true))
            }
            "export_seekable_tona_bundle_v3" | "export_vibe_bundle" | "export_tona_bundle_v3" => {
                let ws = self.build_tona_workspace_snapshot_with_event(
                    req.code.as_deref().or(req.source.as_deref()),
                    req.bpm,
                    req.event.as_ref(),
                );
                match SeekableTonaBundle::package_v3(&ws, &self.sample_wav_blobs) {
                    Ok(bundle_bytes) => {
                        let toc_entry_count = TonaBundleReader::open(&bundle_bytes)
                            .map_or(0, |r| r.index.entries.len());
                        let mut slots = crate::export_slots::BinaryExportSlotsDto::default();
                        let bundle_bytes = crate::export_slots::stash_bytes_or_inline(
                            &mut slots,
                            "bundle_bytes",
                            bundle_bytes,
                        );
                        Some((
                            crate::wasm_dtos::to_json_val(
                                &crate::wasm_dtos::TonaBundleExportedDto {
                                    status: "tona_bundle_v3_exported",
                                    bundle_bytes,
                                    toc_entry_count,
                                    binary_export_slots: slots.into_option(),
                                },
                            ),
                            false,
                        ))
                    }
                    Err(message) => Some((crate::wasm_dtos::error_response_val(message), false)),
                }
            }
            "import_seekable_tona_bundle_v3"
            | "import_project_bundle"
            | "import_tona_bundle"
            | "import_tona_bundle_v3" => {
                let bundle_bytes = req.bundle_bytes.as_deref().unwrap_or(&[]);
                let reader = match TonaBundleReader::open(bundle_bytes) {
                    Ok(r) => r,
                    Err(message) => {
                        return Some((crate::wasm_dtos::error_response_val(message), false));
                    }
                };
                let master_source = match reader.read_text_entry("main.tona") {
                    Ok(s) => s,
                    Err(message) => {
                        return Some((crate::wasm_dtos::error_response_val(message), false));
                    }
                };
                match reader.read_text_entry("project.json") {
                    Ok(manifest_json) => {
                        if let Err(err) = serde_json::from_str::<ProjectManifest>(&manifest_json) {
                            return Some((
                                crate::wasm_dtos::error_response_val(alloc::format!(
                                    "Failed to parse project.json in .tona v3 bundle: {err}"
                                )),
                                false,
                            ));
                        }
                        self.imported_manifest_json = Some(manifest_json);
                    }
                    Err(err) => {
                        self.imported_manifest_json = None;
                        tracing::debug!(
                            "import_seekable_tona_bundle_v3: optional project.json absent: {err}"
                        );
                    }
                }
                self.sample_wav_blobs.retain(|k, _| {
                    !k.trim()
                        .trim_start_matches("./")
                        .starts_with(tonalang::workspace::FROZEN_STEMS_SUBDIR_PREFIX)
                });
                let mut extra_track_files: alloc::vec::Vec<(String, String)> =
                    alloc::vec::Vec::new();
                let mut registered_any_sample = false;
                for entry in &reader.index.entries {
                    if entry.name == "main.tona" || entry.name == "project.json" {
                        continue;
                    }
                    if entry.compression == TonaBundleCompression::ZstdText {
                        match reader.read_text_entry(&entry.name) {
                            Ok(track_src) => {
                                extra_track_files.push((entry.name.clone(), track_src));
                            }
                            Err(err) => tracing::warn!(
                                "import_seekable_tona_bundle_v3 text entry '{}' read warning: {err}",
                                entry.name
                            ),
                        }
                    } else if entry.compression == TonaBundleCompression::LosslessFlac24 {
                        match reader.read_sample_slice(&entry.name, 0, entry.byte_len as usize) {
                            Ok(raw_bytes) => {
                                self.sample_wav_blobs
                                    .insert(entry.name.clone(), raw_bytes.to_vec());
                                registered_any_sample = true;
                            }
                            Err(err) => tracing::warn!(
                                "import_seekable_tona_bundle_v3 frozen FLAC '{}' slice warning: {err}",
                                entry.name
                            ),
                        }
                    } else if entry.compression == TonaBundleCompression::UncompressedPcm {
                        match reader.read_sample_slice(&entry.name, 0, entry.byte_len as usize) {
                            Ok(raw_bytes) => {
                                match self.register_sample_wav_bytes(&entry.name, raw_bytes, true) {
                                    Ok(_) => registered_any_sample = true,
                                    Err(err) => tracing::warn!(
                                        "import_seekable_tona_bundle_v3 sample '{}' decode warning: {err}",
                                        entry.name
                                    ),
                                }
                            }
                            Err(err) => tracing::warn!(
                                "import_seekable_tona_bundle_v3 sample '{}' slice warning: {err}",
                                entry.name
                            ),
                        }
                    }
                }
                if registered_any_sample {
                    self.persist_samples_manifest_to_stores();
                    self.samples_manifest_dirty = true;
                }
                let mut combined_source = master_source;
                if !tonalang::workspace::discover_tracks_from_main_imports(&combined_source)
                    .is_empty()
                    && !extra_track_files.is_empty()
                {
                    let track_map: BTreeMap<String, String> = extra_track_files
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    let ws = TonaWorkspace::from_bare_sources(combined_source, track_map);
                    let lws = tonalang::workspace::LaneWorkspace::from_tona_workspace(&ws);
                    combined_source = tonalang::workspace::join_lane_files(&lws);
                }
                self.apply_mutated_code_state_only(combined_source);
                let mut inserted_extra = false;
                for (rel_path, track_src) in extra_track_files {
                    if !self.core.state().workspace_files.contains_key(&rel_path) {
                        self.core
                            .state_mut()
                            .workspace_files
                            .insert(rel_path.clone(), track_src);
                        if !self.core.state().last_changed_files.contains(&rel_path) {
                            self.core.state_mut().last_changed_files.push(rel_path);
                        }
                        inserted_extra = true;
                    }
                }
                for (rel_path, _) in self.core.state().workspace_files.clone() {
                    if rel_path.starts_with("patches/") {
                        crate::precompiled_worklet::invalidate_worklet_compile_cache();
                    }
                }
                crate::precompiled_worklet::invalidate_worklet_compile_cache();
                if inserted_extra {
                    self.bump_workspace_cache_epoch();
                }
                self.sync_working_copy_to_jj_repo("Edit working copy");
                Some(self.build_document_updated_response(true))
            }
            "export_ableton_als" => {
                let ws = self.build_tona_workspace_snapshot_with_event(
                    req.code.as_deref().or(req.source.as_deref()),
                    req.bpm,
                    req.event.as_ref(),
                );
                let als_xml = export_workspace_to_ableton_als_xml(&ws);
                let als_bytes = export_workspace_to_ableton_als_bytes(&ws);
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::AbletonAlsExportedDto {
                        status: "ableton_als_exported",
                        als_xml,
                        als_bytes,
                        track_count: ws.manifest.tracks.len(),
                        bpm: ws.manifest.metadata.bpm,
                    }),
                    false,
                ))
            }
            "import_als_xml" | "import_als_bytes" | "import_ableton_als" => {
                match parse_ableton_als_to_source(req.als_xml.clone(), req.als_bytes.clone()) {
                    Ok(new_src) => Some(self.apply_mutated_code(new_src)),
                    Err(message) => Some((crate::wasm_dtos::error_response_val(message), false)),
                }
            }
            "export_midi_smf" => {
                let ws = self.build_tona_workspace_snapshot_with_event(
                    req.code.as_deref().or(req.source.as_deref()),
                    req.bpm,
                    req.event.as_ref(),
                );
                let midi_bytes = export_workspace_to_midi_smf(&ws);
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::MidiSmfExportedDto {
                        status: "midi_smf_exported",
                        midi_bytes,
                        track_count: ws.manifest.tracks.len() + 1,
                        bpm: ws.manifest.metadata.bpm,
                    }),
                    false,
                ))
            }
            "import_midi_bytes" | "import_midi" | "import_midi_smf" => {
                let midi_bytes = req.midi_bytes.as_deref().unwrap_or(&[]);
                let append_flag = req.append.or_else(|| {
                    req.event.as_ref().and_then(|e| {
                        ev_bool(e, "append").or_else(|| ev_bool(e, "append_to_project"))
                    })
                });
                let mode_slug = req
                    .mode
                    .as_deref()
                    .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "mode")));
                let import_mode = MidiImportMode::resolve(append_flag, mode_slug);
                if import_mode == MidiImportMode::AppendTracks {
                    let existing = self.core.state().code_text.clone();
                    return match append_midi_smf_to_source(&existing, midi_bytes) {
                        Ok(merged) => {
                            self.apply_mutated_code_state_only(merged);
                            let updated = self.core.state().code_text.clone();
                            let lens = tonalang::lens::extract_document_lens(&updated);
                            for inst in &lens.instruments {
                                let rel = format!("tracks/{}.tona", inst.instrument_id);
                                let stem =
                                    tonalang::lens::extract_lane_source_from_main(&rel, &updated);
                                self.core.state_mut().workspace_files.insert(rel, stem);
                            }
                            self.bump_workspace_cache_epoch();
                            self.sync_working_copy_to_jj_repo("Edit working copy");
                            Some(self.build_document_updated_response(true))
                        }
                        Err(message) => {
                            Some((crate::wasm_dtos::error_response_val(message), false))
                        }
                    };
                }
                let open_as_new = req
                    .open_as_new_project
                    .or_else(|| {
                        req.event
                            .as_ref()
                            .and_then(|e| ev_bool(e, "open_as_new_project"))
                    })
                    .is_some_and(|flag| flag);
                match import_midi_smf_to_workspace(midi_bytes) {
                    Ok(ws) => {
                        let combined = match import_midi_smf_to_source(midi_bytes) {
                            Ok(src) => src,
                            Err(err) => {
                                tracing::debug!(error = %err, "MIDI single-file format fallback");
                                let mut buf = ws.master_source.trim_end().to_owned();
                                for track in &ws.manifest.tracks {
                                    if let Some(track_src) = ws.track_sources.get(&track.id) {
                                        let trimmed = track_src.trim();
                                        if !trimmed.is_empty() {
                                            buf.push_str("\n\n");
                                            buf.push_str(trimmed);
                                        }
                                    }
                                }
                                buf.push('\n');
                                buf
                            }
                        };
                        let populate_track_files = |worker: &mut Self| {
                            for track in &ws.manifest.tracks {
                                if let Some(track_src) = ws.track_sources.get(&track.id) {
                                    worker
                                        .core
                                        .state_mut()
                                        .workspace_files
                                        .insert(track.source_file.clone(), track_src.clone());
                                    worker.core.state_mut().workspace_files.insert(
                                        format!("tracks/{}.tona", track.id),
                                        track_src.clone(),
                                    );
                                }
                            }
                        };
                        if open_as_new {
                            let file_name = req
                                .file_path
                                .as_deref()
                                .or(req.new_name.as_deref())
                                .or(req.label.as_deref())
                                .or_else(|| {
                                    req.event.as_ref().and_then(|e| {
                                        ev_str(e, "file_name").or_else(|| ev_str(e, "file_path"))
                                    })
                                })
                                .unwrap_or("Imported MIDI.mid");
                            let stem = file_name
                                .strip_suffix(".mid")
                                .or_else(|| file_name.strip_suffix(".midi"))
                                .or_else(|| file_name.strip_suffix(".MID"))
                                .or_else(|| file_name.strip_suffix(".MIDI"))
                                .unwrap_or(file_name);
                            let derived_title = derive_project_title_from_vs_filename(stem);
                            self.archive_outgoing_project("import_midi_prev");
                            let created = self
                                .create_project_record_inner(Some(&derived_title), Some(&combined));
                            populate_track_files(self);
                            self.bump_workspace_cache_epoch();
                            self.persist_current_project_logged("import_midi_new");
                            tracing::debug!(
                                project_id = %created.project_id,
                                "created single new project for imported MIDI file"
                            );
                            return Some((
                                self.build_project_manager_response(
                                    "midi_project_imported",
                                    Some(created),
                                    None,
                                ),
                                true,
                            ));
                        }
                        self.apply_mutated_code_state_only(combined);
                        populate_track_files(self);
                        self.bump_workspace_cache_epoch();
                        self.sync_working_copy_to_jj_repo("Edit working copy");
                        Some(self.build_document_updated_response(true))
                    }
                    Err(message) => Some((crate::wasm_dtos::error_response_val(message), false)),
                }
            }
            "place_audio_clip_on_timeline"
            | "place_multi_stem_audio_clips"
            | "update_audio_clip_properties"
            | "render_comp_takes"
            | "register_sample_cas_asset"
            | "find_missing_cas_manifest_entries" => self.execute_audio_timeline_or_cas_command(
                req.cmd.as_str(),
                req.event.as_ref(),
                req,
            ),
            _ => None,
        }
    }

    /// Executes a binary import or sample command directly from a zero-copy byte slice and
    /// stripped scalar metadata JSON, returning a full [`crate::WorkerDispatchOutcome`] (`M40.8g`).
    pub fn execute_import_binary_payload(
        &mut self,
        cmd: &str,
        bytes: &[u8],
        meta_json: &str,
        project_id: &str,
    ) -> crate::bridge_commands::WorkerDispatchOutcome {
        let trimmed_meta = meta_json.trim();
        let mut meta = if trimmed_meta.is_empty() {
            BinaryPayloadMetaDto::default()
        } else {
            match serde_json::from_str::<BinaryPayloadMetaDto>(trimmed_meta) {
                Ok(parsed) => parsed,
                Err(err) => {
                    tracing::warn!("execute_import_binary_payload invalid meta_json: {err}");
                    return crate::bridge_commands::WorkerDispatchOutcome {
                        response: Some(crate::wasm_dtos::to_json_val(
                            &crate::wasm_dtos::WorkerBridgeResponseDto {
                                msg_type: "bridge_response",
                                response: crate::wasm_dtos::error_response_val(format!(
                                    "Invalid binary import metadata JSON: {err}"
                                )),
                                request_id: None,
                            },
                        )),
                        ..crate::bridge_commands::WorkerDispatchOutcome::default()
                    };
                }
            }
        };
        let raw_cmd = if cmd.trim().is_empty() {
            meta.req.cmd.trim().to_owned()
        } else {
            String::from(cmd.trim())
        };
        let ev_kind = meta
            .req
            .event
            .as_ref()
            .and_then(|e| ev_str(e, "event_kind"))
            .map_or("", str::trim)
            .to_owned();
        if raw_cmd == "register_sample_cas_asset"
            || (raw_cmd == "dispatch_studio_event" && ev_kind == "register_sample_cas_asset")
        {
            self.bind_or_switch_project(project_id);
            let logical_path = meta
                .logical_path
                .as_deref()
                .or_else(|| {
                    meta.req
                        .event
                        .as_ref()
                        .and_then(|e| ev_str(e, "logical_path"))
                })
                .or(meta.req.sample_name.as_deref())
                .or(meta.req.sample_path.as_deref())
                .unwrap_or("")
                .trim()
                .to_owned();
            let explicit_sha = meta
                .sha256_hex
                .as_deref()
                .or_else(|| {
                    meta.req
                        .event
                        .as_ref()
                        .and_then(|e| ev_str(e, "sha256_hex"))
                })
                .unwrap_or("")
                .trim()
                .to_owned();
            let resolved_sha = if explicit_sha.is_empty() {
                compute_sha256_bytes_hex(bytes)
            } else {
                explicit_sha
            };
            let resp_val = match self.register_binary_cas_blob(&logical_path, &resolved_sha, bytes)
            {
                Ok(entry) => {
                    self.persist_samples_manifest_to_stores();
                    self.samples_manifest_dirty = true;
                    crate::wasm_dtos::to_json_val(&BinaryCasRegisteredDto {
                        status: "ok",
                        logical_path: &entry.name,
                        sha256_hex: &entry.sha256,
                        byte_len: entry.byte_len,
                        sample_rate: entry.sample_rate,
                        channels: entry.channels,
                    })
                }
                Err(message) => crate::wasm_dtos::error_response_val(message),
            };
            return crate::bridge_commands::WorkerDispatchOutcome {
                response: Some(crate::wasm_dtos::to_json_val(
                    &crate::wasm_dtos::WorkerBridgeResponseDto {
                        msg_type: "bridge_response",
                        response: resp_val,
                        request_id: meta.request_id,
                    },
                )),
                persisted_samples_json: self.take_dirty_samples_manifest_json(),
                ..crate::bridge_commands::WorkerDispatchOutcome::default()
            };
        }

        let effective_cmd = if raw_cmd == "dispatch_studio_event" && !ev_kind.is_empty() {
            ev_kind.as_str()
        } else {
            raw_cmd.as_str()
        };
        let mut mark_samples_dirty = false;
        match effective_cmd {
            "import_midi_bytes" | "import_midi" | "import_midi_smf" => {
                meta.req.cmd = String::from("import_midi_bytes");
                meta.req.midi_bytes = Some(bytes.to_vec());
                if meta.req.append.is_none() {
                    meta.req.append = meta.append_to_project;
                }
                if meta.req.file_path.is_none() {
                    meta.req.file_path = meta.file_name;
                }
            }
            "import_project_bundle"
            | "import_seekable_tona_bundle_v3"
            | "import_tona_bundle"
            | "import_tona_bundle_v3" => {
                meta.req.cmd = String::from("import_seekable_tona_bundle_v3");
                meta.req.bundle_bytes = Some(bytes.to_vec());
            }
            "import_project_tree_zip" | "import_project_tree" => {
                meta.req.cmd = String::from("import_project_tree_zip");
                meta.req.zip_bytes = Some(bytes.to_vec());
            }
            "import_als_bytes" | "import_als_xml" | "import_ableton_als" => {
                meta.req.cmd = String::from("import_als_xml");
                meta.req.als_bytes = Some(bytes.to_vec());
            }
            "get_mipmap_waveform_pyramid" => {
                meta.req.cmd = String::from("get_mipmap_waveform_pyramid");
                meta.req.wav_bytes = Some(bytes.to_vec());
                mark_samples_dirty = !bytes.is_empty();
            }
            "load_custom_sample_wav" | "load_custom_sample_flac" => {
                meta.req.cmd = String::from("load_custom_sample_wav");
                meta.req.wav_bytes = Some(bytes.to_vec());
                mark_samples_dirty = !bytes.is_empty();
            }
            _ => {
                meta.req.cmd = raw_cmd;
                match meta.binary_field.as_deref() {
                    Some("midi_bytes") => meta.req.midi_bytes = Some(bytes.to_vec()),
                    Some("zip_bytes") => meta.req.zip_bytes = Some(bytes.to_vec()),
                    Some("bundle_bytes") => meta.req.bundle_bytes = Some(bytes.to_vec()),
                    Some("als_bytes") => meta.req.als_bytes = Some(bytes.to_vec()),
                    _ => meta.req.wav_bytes = Some(bytes.to_vec()),
                }
            }
        }
        let mut outcome =
            self.dispatch_bridge_request_outcome(&meta.req, meta.request_id, project_id);
        if mark_samples_dirty
            && outcome.persisted_samples_json.is_none()
            && outcome
                .response
                .as_ref()
                .and_then(|r| r.get("response"))
                .and_then(|inner| inner.get("status"))
                .and_then(serde_json::Value::as_str)
                != Some("error")
        {
            self.persist_samples_manifest_to_stores();
            outcome.persisted_samples_json = Some(self.save_samples_manifest_json());
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wasm_import_midi_bytes_joins_all_tracks_and_populates_workspace_files() {
        let mut ws = TonaWorkspace::new_starter("Multi-Track MIDI Test", 128.0);
        ws.upsert_track(
            "lead",
            "Lead",
            "#00E5FF",
            r#"lead_syn = PolySynth(waveform: #saw)
#main 1bar {
    lead_syn [F3@0.9 Ab3@0.75 C4@1 Eb4@0.8]
}
"#,
        );
        ws.upsert_track(
            "bass",
            "Bass",
            "#7C4DFF",
            r#"bass_syn = Synth(waveform: #saw)
#main 1bar {
    bass_syn [F1@0.95 C2@0.85]
}
"#,
        );
        let smf_bytes = export_workspace_to_midi_smf(&ws);

        let mut worker = WasmStudioWorker::new();
        let req = BridgeCommandRequest {
            cmd: alloc::string::String::from("import_midi_bytes"),
            midi_bytes: Some(smf_bytes),
            ..BridgeCommandRequest::default()
        };
        let (resp, mutated) = worker
            .execute_export_or_import_command(&req)
            .expect("import_midi_bytes handled");
        assert!(mutated);
        let code = resp
            .get("code")
            .and_then(serde_json::Value::as_str)
            .expect("import_midi_bytes response must include code");
        assert!(
            (code.contains("F3:4@0.9") || code.contains("F3@0.9"))
                && (code.contains("Eb4:4@0.8") || code.contains("Eb4@0.8"))
                && (code.contains("F1:8@0.95") || code.contains("F1@0.95")),
            "Joined single-buffer code must contain notes from all imported MIDI tracks: {code}"
        );
        assert!(
            !worker.core.state().workspace_files.is_empty(),
            "workspace_files must persist imported track sources"
        );
    }
}
