mod surgical_commands;

use alloc::collections::BTreeMap;

use audio_engine::{
    dsp::{
        spatial_binaural_ambisonics::{
            BinauralHrtfDecoder, FoaEncoder, Quaternion3D,
            rotate_ambisonic_field_by_head_quaternion,
        },
        waveform_pyramid::MipmapWaveformPyramid,
    },
    engine::rt_os::AudioRouteTransportState,
    remote_vst::{
        ActiveTier, RemoteHostCommand, RemoteHostSession,
        streamer::{AudioPayloadType, RemoteParamEvent},
    },
};

pub(crate) use self::surgical_commands::execute_surgical_lens_command;
use crate::{
    AgentBootstrapper, StyleMutation,
    collab::compute_sha256_hex,
    compile,
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    ffi_clip_derivation::derive_project_metadata_from_workspace,
    ffi_offline_render::decode_wav_bytes_to_sample_buffer,
    ffi_studio_state::{
        HybridSyncChannelKind, apply_ui_intent_source_and_persist, record_mutation_and_persist,
        snapshot_document_and_studio_response,
    },
    lens::extract_document_lens,
    runtime::AudioRuntime,
    workspace::{
        ProjectManifest, SeekableTonaBundle, TonaBundleCompression, TonaBundleReader,
        TonaWorkspace, compute_sha256_bytes_hex, export_workspace_to_ableton_als_bytes,
        export_workspace_to_ableton_als_xml, export_workspace_to_midi_smf,
    },
};

fn apply_unit_aware_harmonic_tension(
    mut source: String,
    tension_delta: f64,
) -> Result<String, String> {
    const KHZ_PER_HZ: f64 = 1_000.0;
    const MIN_CUTOFF_HZ: f64 = 40.0;
    const MAX_CUTOFF_HZ: f64 = 18_000.0;
    let lens = extract_document_lens(&source);
    let mut target_vals: Vec<_> = lens
        .in_code_values
        .into_iter()
        .filter(|v| {
            matches!(v.param_name.as_str(), "cutoff" | "res" | "drive") && v.numeric_value.is_some()
        })
        .collect();
    target_vals.sort_by_key(|v| core::cmp::Reverse(v.span.start_byte));

    for val in target_vals {
        let current = val.numeric_value.unwrap_or(val.default_value);
        let is_khz = val
            .unit
            .as_deref()
            .is_some_and(|u| u.trim_start_matches('.').eq_ignore_ascii_case("khz"));
        let new_val = match val.param_name.as_str() {
            "cutoff" => {
                let boost = 1.0 + tension_delta * 0.8;
                let cur_hz = if is_khz {
                    current * KHZ_PER_HZ
                } else {
                    current
                };
                let target_hz = (cur_hz * boost).round().clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ);
                if is_khz {
                    target_hz / KHZ_PER_HZ
                } else {
                    target_hz
                }
            }
            "res" => (current + tension_delta * 0.15).clamp(0.05, 0.95),
            "drive" => (current * (1.0 + tension_delta * 0.35)).clamp(0.05, 4.0),
            _ => current,
        };
        let edit = crate::lens::apply_value_scrub(
            &source,
            val.span.start_byte,
            val.span.end_byte,
            new_val,
            val.unit.as_deref(),
        )?;
        source = edit.new_source;
    }
    Ok(source)
}

fn mutate_source_style_unit_safe(
    bootstrapper: AgentBootstrapper,
    source: &str,
    mutation: &StyleMutation,
) -> Result<String, String> {
    let mut working = String::from(source);
    let tension_delta = f64::from(mutation.harmonic_tension_pct - 0.5);
    if tension_delta.abs() > 1e-4 {
        working = apply_unit_aware_harmonic_tension(working, tension_delta)?;
    }
    let neutral_tension_mutation = StyleMutation {
        harmonic_tension_pct: 0.5,
        ..*mutation
    };
    bootstrapper.mutate_track_style(&working, &neutral_tension_mutation)
}

pub(crate) fn handle_mutate_track_style(
    state: &mut StudioInnerState,
    track_id: Option<String>,
    humanize_pct: f32,
    harmonic_tension_pct: f32,
    strum_ms: f32,
    euclidean_density: u32,
    syncopation_pct: f32,
) -> StudioBridgeResponse {
    let norm = |v: f32| -> f32 {
        let c = v.clamp(0.0, 100.0);
        if c > 1.0 {
            (c / 100.0).clamp(0.0, 1.0)
        } else {
            c
        }
    };
    let mutation = StyleMutation {
        humanize_pct: norm(humanize_pct),
        harmonic_tension_pct: norm(harmonic_tension_pct),
        strum_ms: strum_ms.clamp(0.0, 50.0),
        euclidean_density: euclidean_density.clamp(1, 16),
        syncopation_pct: norm(syncopation_pct),
    };
    let bootstrapper = AgentBootstrapper::new();

    if let Some(ref tid) = track_id {
        let clean_tid = tid
            .trim_start_matches("tracks/")
            .trim_end_matches(".tona")
            .to_string();
        if let Some(track_src) = state.workspace.track_sources.get(&clean_tid).cloned() {
            match mutate_source_style_unit_safe(bootstrapper, &track_src, &mutation) {
                Ok(mutated_track) => {
                    state
                        .workspace
                        .track_sources
                        .insert(clean_tid, mutated_track);
                }
                Err(message) => return StudioBridgeResponse::Error { message },
            }
        }
    }

    match mutate_source_style_unit_safe(bootstrapper, &state.source, &mutation) {
        Ok(mutated_source) => {
            apply_ui_intent_source_and_persist(state, mutated_source, true, "Mutate track style")
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_load_custom_sample_wav(
    state: &mut StudioInnerState,
    sample_name: String,
    wav_bytes: Vec<u8>,
) -> StudioBridgeResponse {
    if sample_name == crate::ffi_studio_events::TAKE_INPUT_PCM_SENTINEL {
        if !wav_bytes.len().is_multiple_of(8) {
            return StudioBridgeResponse::Error {
                message: format!(
                    "Invalid take input PCM byte payload length {} (must be a multiple of 8 bytes)",
                    wav_bytes.len()
                ),
            };
        }
        let mut samples = Vec::with_capacity(wav_bytes.len() / 8);
        for chunk in wav_bytes.as_chunks::<8>().0 {
            let l = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let r = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            samples.push((l, r));
        }
        return match crate::ffi_studio_events::push_take_input_pcm(state, &samples) {
            Ok(_) => StudioBridgeResponse::Ok,
            Err(message) => StudioBridgeResponse::Error { message },
        };
    }

    let decoded = match decode_wav_bytes_to_sample_buffer(&wav_bytes) {
        Ok(buf) => buf,
        Err(message) => return StudioBridgeResponse::Error { message },
    };

    let sha256_hex = compute_sha256_bytes_hex(&wav_bytes);
    let cas_dir = state.storage_dir.join("assets").join("cas");
    if let Err(err) = std::fs::create_dir_all(&cas_dir) {
        eprintln!("[LoadCustomSampleWav] create_dir_all warning: {err}");
    }
    if let Err(err) = std::fs::write(cas_dir.join(&sha256_hex), &wav_bytes) {
        eprintln!("[LoadCustomSampleWav] write CAS blob warning: {err}");
    }

    crate::evaluator::bounce::insert_sample_with_aliases(
        &mut |alias, buf| {
            state.runtime.sample_bank.insert(alias, buf);
        },
        &sample_name,
        &decoded,
    );
    state
        .metadata
        .sample_cas_refs
        .insert(sample_name.clone(), sha256_hex.clone());

    let channels = decoded.channels.max(1);
    let total_frames = decoded.data.len() / channels;
    let sample_rate = decoded.sample_rate;
    let pyramid =
        MipmapWaveformPyramid::build_from_interleaved(&decoded.data, channels, sample_rate);

    record_mutation_and_persist(
        state,
        &format!("Load custom WAV {sample_name}"),
        HybridSyncChannelKind::JjTreeAndCasKeyframe,
    );

    StudioBridgeResponse::WaveformPyramidReady {
        track_id: sample_name,
        sha256_hex: Some(sha256_hex),
        sample_rate,
        total_frames,
        pyramid: Box::new(pyramid),
    }
}

pub(crate) fn handle_get_mipmap_waveform_pyramid(
    state: &StudioInnerState,
    track_id: String,
    duration_beats: Option<f64>,
) -> StudioBridgeResponse {
    let lower_key = track_id.trim().to_lowercase();
    let short_key = lower_key.trim_start_matches("samples/");
    if let Some(buf) = state
        .runtime
        .sample_bank
        .get(&lower_key)
        .or_else(|| state.runtime.sample_bank.get(short_key))
    {
        let channels = buf.channels.max(1);
        let total_frames = buf.data.len() / channels;
        let sample_rate = buf.sample_rate;
        let pyramid =
            MipmapWaveformPyramid::build_from_interleaved(&buf.data, channels, sample_rate);
        return StudioBridgeResponse::WaveformPyramidReady {
            track_id,
            sha256_hex: state.metadata.sample_cas_refs.get(&lower_key).cloned(),
            sample_rate,
            total_frames,
            pyramid: Box::new(pyramid),
        };
    }

    let beats = duration_beats.unwrap_or(4.0).clamp(0.5, 32.0);
    let clean_tid = track_id
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    let src_to_render = state
        .workspace
        .track_sources
        .get(clean_tid)
        .map_or(state.source.as_str(), String::as_str);

    let sample_rate = state.runtime.sample_rate.max(8_000.0);
    let mut offline_rt = AudioRuntime::new(sample_rate);
    offline_rt.enable_spectrum = false;
    offline_rt
        .sample_bank
        .clone_from(&state.runtime.sample_bank);
    let bpm = if let Some(graph) = compile(src_to_render)
        .graph
        .or_else(|| compile(&state.source).graph)
    {
        let b = graph.bpm.max(20.0);
        offline_rt.load_graph(graph, false);
        b
    } else {
        120.0
    };
    offline_rt.ensure_events_cover_duration(beats + 4.0);
    offline_rt.play();
    let total_frames = (((beats * 60.0) / bpm) * f64::from(sample_rate))
        .round()
        .clamp(512.0, 262_144.0) as usize;
    let (left, right) = offline_rt.process_block(total_frames);
    let pyramid = MipmapWaveformPyramid::build_from_planar(&[&left, &right], sample_rate);

    StudioBridgeResponse::WaveformPyramidReady {
        track_id,
        sha256_hex: None,
        sample_rate,
        total_frames,
        pyramid: Box::new(pyramid),
    }
}

pub(crate) fn handle_set_video_subsystem_enabled(
    state: &mut StudioInnerState,
    enabled: bool,
) -> StudioBridgeResponse {
    state.video_subsystem_enabled = enabled;
    state.runtime.set_subsystem_enabled("video", enabled);
    if !enabled {
        state.video_dispatch_count = 0;
    }
    build_audio_route_status_response(state)
}

pub(crate) fn handle_set_calibration_test_tone(
    state: &mut StudioInnerState,
    enabled: bool,
) -> StudioBridgeResponse {
    handle_play_test_tone(state, Some(enabled), Some(440.0), Some(-12.0), None, None)
}

const DEFAULT_TEST_TONE_ACTIVE: bool = true;
const DEFAULT_VST_EVENT_ACTIVE: bool = true;
const DEFAULT_VST_PARAM_INDEX: u32 = 0;

pub(crate) fn handle_play_test_tone(
    state: &mut StudioInnerState,
    active: Option<bool>,
    frequency_hz: Option<f32>,
    level_db: Option<f32>,
    _driver: Option<String>,
    output_device: Option<String>,
) -> StudioBridgeResponse {
    let is_active = active.unwrap_or(DEFAULT_TEST_TONE_ACTIVE);
    let freq_hz = frequency_hz.unwrap_or(440.0).clamp(20.0, 20_000.0);
    let db = level_db.unwrap_or(-12.0).clamp(-60.0, 0.0);
    let amplitude = 10.0_f32.powf(db / 20.0);
    state.calibration_test_tone_enabled = is_active;
    if let Some(dev) = output_device.filter(|s| !s.trim().is_empty()) {
        state.route_manager.active_output_device = dev;
    }
    let sr = state.runtime.sample_rate.max(8_000.0);
    let frames = DEFAULT_STEP_FRAMES;
    let mut tone_l = vec![0.0_f32; frames];
    let mut tone_r = vec![0.0_f32; frames];
    if is_active {
        for i in 0..frames {
            let phase = 2.0 * core::f32::consts::PI * freq_hz * (i as f32) / sr;
            let sample = amplitude * phase.sin();
            tone_l[i] = sample;
            tone_r[i] = sample;
        }
    }
    state.last_left = tone_l;
    state.last_right = tone_r;
    build_audio_route_status_response(state)
}

pub(crate) fn handle_export_ableton_als(
    state: &mut StudioInnerState,
    bpm: Option<f64>,
) -> StudioBridgeResponse {
    let mut export_ws = crate::ffi_workspace_ext::prepare_workspace_for_export(state);
    let resolved_bpm = bpm.unwrap_or(state.lens.bpm).clamp(20.0, 300.0);
    export_ws.manifest.metadata.bpm = resolved_bpm;
    state.workspace.manifest.metadata.bpm = resolved_bpm;
    for trk in &mut export_ws.manifest.tracks {
        if let Some(ms) = state
            .metadata
            .track_mix_states
            .iter()
            .find(|s| s.track_id.eq_ignore_ascii_case(&trk.id))
        {
            trk.volume_db = ms.volume_db as f32;
            trk.pan = ms.pan as f32;
            trk.is_muted = ms.muted;
            trk.is_soloed = ms.soloed;
        }
    }
    let als_xml = export_workspace_to_ableton_als_xml(&export_ws);
    let als_bytes = export_workspace_to_ableton_als_bytes(&export_ws);
    StudioBridgeResponse::AbletonAlsExported {
        als_xml,
        als_bytes,
        track_count: export_ws.manifest.tracks.len(),
        bpm: resolved_bpm,
    }
}

pub(crate) fn handle_export_midi_smf(
    state: &mut StudioInnerState,
    bpm: Option<f64>,
) -> StudioBridgeResponse {
    let mut export_ws = crate::ffi_workspace_ext::prepare_workspace_for_export(state);
    let resolved_bpm = bpm.unwrap_or(state.lens.bpm).clamp(20.0, 300.0);
    export_ws.manifest.metadata.bpm = resolved_bpm;
    state.workspace.manifest.metadata.bpm = resolved_bpm;
    let midi_bytes = export_workspace_to_midi_smf(&export_ws);
    StudioBridgeResponse::MidiSmfExported {
        midi_bytes,
        track_count: export_ws.manifest.tracks.len() + 1,
        bpm: resolved_bpm,
    }
}

fn activate_imported_workspace(
    state: &mut StudioInnerState,
    mut ws: TonaWorkspace,
    desc: &str,
) -> StudioBridgeResponse {
    if !crate::workspace::discover_tracks_from_main_imports(&ws.master_source).is_empty()
        && !ws.track_sources.is_empty()
    {
        let lane_ws = crate::workspace::lanes::LaneWorkspace::from_tona_workspace(&ws);
        ws.master_source = crate::workspace::lanes::join_lane_files(&lane_ws);
    }
    let preserved_cas_refs = state.metadata.sample_cas_refs.clone();
    state.source.clone_from(&ws.master_source);
    state.workspace = ws;
    state.revision += 1;
    state.sha256_hex = compute_sha256_hex(&state.source);
    let compile_res = crate::ffi::compile_studio_source(state, &state.source);
    state.lens =
        crate::lens::extract_document_lens_with_compile_result(&state.source, &compile_res);
    state.holding_last_known_good = false;
    state.active_diagnostics.clear();
    state.metadata = derive_project_metadata_from_workspace(
        &state.source,
        &state.workspace,
        Some(&state.metadata),
    );
    for (k, v) in preserved_cas_refs {
        state.metadata.sample_cas_refs.entry(k).or_insert(v);
    }
    crate::ffi_workspace_ext::sync_workspace_track_stems_from_source(
        &mut state.workspace,
        &mut state.metadata,
        &state.source,
        &state.lens,
    );
    if let Some(graph) = compile_res
        .graph
        .or_else(|| state.workspace.compile_full_workspace().graph)
    {
        state.runtime.load_graph(graph, true);
        let (l, r) = state.runtime.render_live_block(DEFAULT_STEP_FRAMES);
        state.last_left = l;
        state.last_right = r;
    }
    state.last_known_good_source.clone_from(&state.source);
    state.last_known_good_rev = state.revision;
    state.last_known_good_lens_json =
        crate::ffi_studio_state::serialize_document_lens_json(&state.lens);
    state.holding_last_known_good = false;
    state.active_diagnostics.clear();
    record_mutation_and_persist(state, desc, HybridSyncChannelKind::JjTreeAndCasKeyframe);
    snapshot_document_and_studio_response(state)
}

pub(crate) fn handle_import_midi_bytes(
    state: &mut StudioInnerState,
    midi_bytes: &[u8],
    append: Option<bool>,
    mode: Option<&str>,
) -> StudioBridgeResponse {
    let import_mode = crate::workspace::MidiImportMode::resolve(append, mode);
    if import_mode == crate::workspace::MidiImportMode::AppendTracks {
        return match crate::workspace::append_midi_smf_to_source(&state.source, midi_bytes) {
            Ok(merged_src) => crate::ffi_studio_state::apply_ui_intent_source_and_persist(
                state,
                merged_src,
                true,
                "Append MIDI Tracks",
            ),
            Err(message) => StudioBridgeResponse::Error { message },
        };
    }
    match crate::workspace::import_midi_smf_to_workspace(midi_bytes) {
        Ok(mut ws) => {
            match crate::workspace::import_midi_smf_to_source(midi_bytes) {
                Ok(clean_src) => ws.master_source = clean_src,
                Err(err) => {
                    tracing::debug!(error = %err, "Falling back to lane join for imported MIDI");
                    let lane_ws = crate::workspace::lanes::LaneWorkspace::from_tona_workspace(&ws);
                    ws.master_source = crate::workspace::lanes::join_lane_files(&lane_ws);
                }
            }
            activate_imported_workspace(state, ws, "Import MIDI SMF")
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_set_spatial_head_tracking(
    state: &mut StudioInnerState,
    yaw_rad: f32,
    pitch_rad: f32,
    roll_rad: f32,
    output_mode: Option<String>,
) -> StudioBridgeResponse {
    let q = Quaternion3D::from_yaw_pitch_roll(yaw_rad, pitch_rad, roll_rad).normalized();
    state.spatial_head_quaternion = (q.w, q.x, q.y, q.z);
    if let Some(mode) = output_mode {
        state.spatial_output_mode = mode;
    }
    build_audio_route_status_response(state)
}

pub(crate) fn build_audio_route_status_response(state: &StudioInnerState) -> StudioBridgeResponse {
    let transport_state = match state.route_manager.transport_state {
        AudioRouteTransportState::Playing => String::from("playing"),
        AudioRouteTransportState::PausedByUser => String::from("paused"),
        AudioRouteTransportState::PausedByHeadphoneUnplug => {
            String::from("paused_by_headphone_unplug")
        }
    };
    let mask = state.runtime.subsystem_mask();
    let (qw, qx, qy, qz) = state.spatial_head_quaternion;
    let q_head = Quaternion3D {
        w: qw,
        x: qx,
        y: qy,
        z: qz,
    }
    .normalized();

    let sr = state.runtime.sample_rate.max(8_000.0);
    let mut decoder = BinauralHrtfDecoder::new(sr);
    let mut sum_l = 0.0_f32;
    let mut sum_r = 0.0_f32;
    let frames = 256usize;
    for i in 0..frames {
        let phase = 2.0 * core::f32::consts::PI * 440.0 * (i as f32) / sr;
        let mono = 0.5 * phase.sin();
        let foa = FoaEncoder::encode_mono(mono, 0.0, 0.0);
        let rotated = rotate_ambisonic_field_by_head_quaternion(foa, q_head);
        let (l, r) = decoder.decode_sample(rotated);
        sum_l += l * l;
        sum_r += r * r;
    }
    let rms_l = (sum_l / (frames as f32)).sqrt();
    let rms_r = (sum_r / (frames as f32)).sqrt();

    StudioBridgeResponse::AudioRouteStatus {
        active_output_device: state.route_manager.active_output_device.clone(),
        effective_input_device: state.route_manager.effective_input_device.clone(),
        is_bluetooth_a2dp_output: state.route_manager.is_bluetooth_a2dp_output,
        transport_state,
        sample_rate: state.route_manager.sample_rate,
        buffer_frames: state.route_manager.buffer_frames,
        hardware_channels: state.route_manager.hardware_channels,
        status_banner: state.route_manager.status_banner.clone(),
        video_subsystem_enabled: state.video_subsystem_enabled,
        video_dispatch_count: state.video_dispatch_count,
        subsystem_mask_bits: mask.0,
        calibration_test_tone_enabled: state.calibration_test_tone_enabled,
        spatial_head_quaternion: state.spatial_head_quaternion,
        spatial_output_mode: state.spatial_output_mode.clone(),
        spatial_left_right_rms: (rms_l, rms_r),
    }
}

fn decode_tona_v3_pcm_entry(
    raw_bytes: &[u8],
    default_sample_rate: f32,
) -> Result<crate::runtime::SampleBuffer, String> {
    match decode_wav_bytes_to_sample_buffer(raw_bytes) {
        Ok(wav_buf) => return Ok(wav_buf),
        Err(err) => {
            tracing::debug!(error = %err, "Payload is not a RIFF WAV container; probing raw PCM");
        }
    }
    let sr = default_sample_rate.max(8_000.0);
    if raw_bytes.len() >= 4 && raw_bytes.len().is_multiple_of(4) {
        let f32_samples: Vec<f32> = raw_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        if f32_samples.iter().all(|v| v.is_finite() && v.abs() <= 16.0) {
            return Ok(crate::runtime::SampleBuffer {
                data: f32_samples,
                sample_rate: sr,
                channels: 1,
                slices: Vec::new(),
            });
        }
    }
    if raw_bytes.len() >= 2 && raw_bytes.len().is_multiple_of(2) {
        let i16_samples: Vec<f32> = raw_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f32::from(i16::from_le_bytes(*c)) / 32_768.0)
            .collect();
        return Ok(crate::runtime::SampleBuffer {
            data: i16_samples,
            sample_rate: sr,
            channels: 1,
            slices: Vec::new(),
        });
    }
    Err(String::from(
        "Unable to decode .tona v3 UncompressedPcm payload",
    ))
}

fn collect_export_sample_blobs(state: &StudioInnerState) -> BTreeMap<String, Vec<u8>> {
    use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};

    let mut cas_blobs = BTreeMap::new();
    let cas_dir = state.storage_dir.join("assets").join("cas");
    for (logical_path, sha) in &state.metadata.sample_cas_refs {
        let candidates = [
            cas_dir.join(sha),
            state.storage_dir.join(sha),
            state.storage_dir.join(logical_path),
        ];
        if let Some(bytes) = candidates.iter().find_map(|p| match std::fs::read(p) {
            Ok(b) => Some(b),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                tracing::debug!(path = %p.display(), error = %err, "Failed reading CAS candidate");
                None
            }
        }) {
            cas_blobs.insert(logical_path.clone(), bytes);
        } else {
            let lower = logical_path.trim().to_lowercase();
            let short = lower.trim_start_matches("samples/");
            if let Some(buf) = state
                .runtime
                .sample_bank
                .get(&lower)
                .or_else(|| state.runtime.sample_bank.get(short))
            {
                let (wav_bytes, _) = encode_wav_bytes(
                    &buf.data,
                    buf.channels.max(1) as u16,
                    (buf.sample_rate as u32).max(8_000),
                    WavEncodingFormat::Pcm16,
                );
                cas_blobs.insert(logical_path.clone(), wav_bytes);
            }
        }
    }
    for (rel_path, flac_bytes) in &state.frozen_stem_blobs {
        if !flac_bytes.is_empty() {
            cas_blobs.insert(rel_path.clone(), flac_bytes.clone());
        }
    }
    cas_blobs
}

pub(crate) fn handle_export_seekable_tona_bundle_v3(
    state: &mut StudioInnerState,
) -> StudioBridgeResponse {
    let export_ws = crate::ffi_workspace_ext::prepare_workspace_for_export(state);
    let cas_blobs = collect_export_sample_blobs(state);

    match SeekableTonaBundle::package_v3(&export_ws, &cas_blobs) {
        Ok(bundle_bytes) => {
            let toc_entry_count =
                TonaBundleReader::open(&bundle_bytes).map_or(0, |r| r.index.entries.len());
            StudioBridgeResponse::TonaBundleV3Exported {
                bundle_bytes,
                toc_entry_count,
            }
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_get_project_tree_snapshot(
    state: &mut StudioInnerState,
    title_override: Option<&str>,
) -> StudioBridgeResponse {
    let export_ws = crate::ffi_workspace_ext::prepare_workspace_for_export(state);
    let cas_blobs = collect_export_sample_blobs(state);
    match crate::workspace::project_tree_from_workspace(&export_ws, &cas_blobs, title_override) {
        Ok(tree) => StudioBridgeResponse::ProjectTreeSnapshotReady {
            root_dir_name: tree.root_dir_name,
            main_source: tree.main_source,
            track_files: tree.track_files,
            manifest_json: tree.manifest_json,
            sample_paths: tree.samples.into_keys().collect(),
        },
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_export_project_tree_zip(
    state: &mut StudioInnerState,
    title_override: Option<&str>,
) -> StudioBridgeResponse {
    let export_ws = crate::ffi_workspace_ext::prepare_workspace_for_export(state);
    let cas_blobs = collect_export_sample_blobs(state);
    let mut tree =
        match crate::workspace::project_tree_from_workspace(&export_ws, &cas_blobs, title_override)
        {
            Ok(tree) => tree,
            Err(message) => return StudioBridgeResponse::Error { message },
        };
    crate::lens::preserve_workspace_patch_files(&state.workspace_files, &mut tree.patch_files);
    let entry_names = tree.rooted_zip_paths();
    let track_count = tree.track_files.len();
    let sample_count = tree.samples.len();
    match crate::workspace::package_project_tree_zip(&tree) {
        Ok(zip_bytes) => StudioBridgeResponse::ProjectTreeZipExported {
            zip_bytes,
            entry_names,
            root_dir_name: tree.root_dir_name,
            track_count,
            sample_count,
        },
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_import_project_tree_zip(
    state: &mut StudioInnerState,
    zip_bytes: &[u8],
) -> StudioBridgeResponse {
    let tree = match crate::workspace::unpack_project_tree_zip(zip_bytes) {
        Ok(tree) => tree,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    crate::ffi::clear_imported_frozen_stems(state);
    let default_sr = state.runtime.sample_rate;
    let cas_dir = state.storage_dir.join("assets").join("cas");
    for (rel_path, raw_bytes) in &tree.samples {
        crate::ffi::record_imported_frozen_stem_if_applicable(state, rel_path, raw_bytes);
        match decode_tona_v3_pcm_entry(raw_bytes, default_sr) {
            Ok(decoded_buf) => {
                crate::evaluator::bounce::insert_sample_with_aliases(
                    &mut |alias, buf| {
                        state.runtime.sample_bank.insert(alias, buf);
                    },
                    rel_path,
                    &decoded_buf,
                );
            }
            Err(err) => {
                tracing::warn!(
                    entry = %rel_path,
                    error = %err,
                    "Failed decoding sample entry from project tree ZIP"
                );
            }
        }
        let sha_hex = crate::workspace::compute_sha256_bytes_hex(raw_bytes);
        if let Err(err) = std::fs::create_dir_all(&cas_dir) {
            tracing::warn!(error = %err, "Failed creating CAS directory during project tree ZIP import");
        }
        if let Err(err) = std::fs::write(cas_dir.join(&sha_hex), raw_bytes) {
            tracing::warn!(entry = %rel_path, error = %err, "Failed persisting CAS blob during project tree ZIP import");
        }
        state
            .metadata
            .sample_cas_refs
            .insert(rel_path.clone(), sha_hex);
    }
    for (rel_path, json) in &tree.patch_files {
        state.workspace_files.insert(rel_path.clone(), json.clone());
        state
            .runtime
            .set_workspace_patch_file(rel_path.clone(), json.clone());
    }
    let ws = tree.to_tona_workspace();
    crate::ffi::mirror_imported_manifest_to_storage_dir(&state.storage_dir, &ws.manifest);
    activate_imported_workspace(state, ws, "Import project tree ZIP")
}

pub(crate) fn handle_import_seekable_tona_bundle_v3(
    state: &mut StudioInnerState,
    bundle_bytes: &[u8],
) -> StudioBridgeResponse {
    let parse_bundle = || -> Result<(TonaBundleReader<'_>, TonaWorkspace), String> {
        let reader = TonaBundleReader::open(bundle_bytes)?;
        let master_source = reader.read_text_entry("main.tona")?;
        let manifest_json = reader.read_text_entry("project.json")?;
        let manifest: ProjectManifest = serde_json::from_str(&manifest_json)
            .map_err(|e| format!("Failed to parse project.json in .tona v3 bundle: {e}"))?;
        let ws = TonaWorkspace {
            manifest,
            master_source,
            track_sources: BTreeMap::new(),
            scene_sources: BTreeMap::new(),
            track_cache: BTreeMap::new(),
        };
        Ok((reader, ws))
    };
    let (reader, mut ws) = match parse_bundle() {
        Ok(pair) => pair,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    crate::ffi::clear_imported_frozen_stems(state);
    let default_sr = state.runtime.sample_rate;
    for entry in &reader.index.entries {
        if entry.name == "main.tona" || entry.name == "project.json" {
            continue;
        }
        if entry.compression == TonaBundleCompression::ZstdText {
            match reader.read_text_entry(&entry.name) {
                Ok(track_src) => {
                    let track_id = ws
                        .manifest
                        .tracks
                        .iter()
                        .find(|t| t.source_file == entry.name)
                        .map_or_else(
                            || {
                                entry
                                    .name
                                    .trim_start_matches("tracks/")
                                    .trim_end_matches(".tona")
                                    .to_string()
                            },
                            |t| t.id.clone(),
                        );
                    ws.track_sources.insert(track_id, track_src);
                }
                Err(err) => {
                    tracing::warn!(
                        entry = %entry.name,
                        error = %err,
                        "Failed reading ZstdText entry from .tona v3 bundle"
                    );
                }
            }
        } else if matches!(
            entry.compression,
            TonaBundleCompression::UncompressedPcm | TonaBundleCompression::LosslessFlac24
        ) {
            match reader.read_sample_slice(&entry.name, 0, entry.byte_len as usize) {
                Ok(raw_bytes) => {
                    crate::ffi::record_imported_frozen_stem_if_applicable(
                        state,
                        &entry.name,
                        raw_bytes,
                    );
                    let decoded_res = if entry.compression == TonaBundleCompression::LosslessFlac24
                    {
                        audio_engine::io::AudioFileReader::from_bytes(raw_bytes, Some("flac"))
                            .map(|r| crate::runtime::SampleBuffer {
                                sample_rate: r.sample_rate as f32,
                                channels: usize::from(r.channels.max(1)),
                                data: r.data,
                                slices: Vec::new(),
                            })
                            .map_err(|e| format!("FLAC decode error: {e}"))
                    } else {
                        decode_tona_v3_pcm_entry(raw_bytes, default_sr)
                    };
                    match decoded_res {
                        Ok(decoded_buf) => {
                            crate::evaluator::bounce::insert_sample_with_aliases(
                                &mut |alias, buf| {
                                    state.runtime.sample_bank.insert(alias, buf);
                                },
                                &entry.name,
                                &decoded_buf,
                            );
                        }
                        Err(err) => {
                            tracing::warn!(
                                entry = %entry.name,
                                error = %err,
                                "Failed to decode v3 PCM entry"
                            );
                        }
                    }
                    let cas_dir = state.storage_dir.join("assets").join("cas");
                    if let Err(err) = std::fs::create_dir_all(&cas_dir) {
                        eprintln!("[ImportSeekableTonaBundleV3] create_dir_all warning: {err}");
                    }
                    if let Err(err) = std::fs::write(cas_dir.join(&entry.sha256_hex), raw_bytes) {
                        eprintln!("[ImportSeekableTonaBundleV3] write cas warning: {err}");
                    }
                    state
                        .metadata
                        .sample_cas_refs
                        .insert(entry.name.clone(), entry.sha256_hex.clone());
                }
                Err(err) => {
                    tracing::warn!(
                        entry = %entry.name,
                        error = %err,
                        "Failed reading UncompressedPcm slice from .tona v3 bundle"
                    );
                }
            }
        }
    }

    crate::ffi::mirror_imported_manifest_to_storage_dir(&state.storage_dir, &ws.manifest);
    activate_imported_workspace(state, ws, "Import seekable .tona v3 bundle")
}

fn ensure_remote_vst_session<'a>(
    state: &'a mut StudioInnerState,
    track_id: &str,
) -> &'a mut RemoteHostSession {
    let sr = (state.runtime.sample_rate as u32).max(8_000);
    let bpm = state.lens.bpm.max(20.0);
    state
        .remote_vst_sessions
        .entry(String::from(track_id))
        .or_insert_with(|| {
            RemoteHostSession::new(
                String::from(track_id),
                format!("VST3 · {track_id}"),
                101,
                (sr, bpm),
                (640, 480),
                AudioPayloadType::Opus,
                0,
            )
            .with_section_loop_frames(512)
        })
}

fn build_remote_vst_snapshot_response(session: &RemoteHostSession) -> StudioBridgeResponse {
    let active_tier = match session.active_tier {
        ActiveTier::Tier1LiveStream => String::from("tier1_live_stream"),
        ActiveTier::Tier2FrozenVstem => String::from("tier2_frozen_vstem"),
        ActiveTier::Tier3SemanticFallback => String::from("tier3_semantic_fallback"),
    };
    let frozen_vstem_hash = session
        .frozen_vstem
        .as_ref()
        .map(|v| v.metadata.audio_payload_hash.clone());
    StudioBridgeResponse::RemoteVstSnapshot {
        track_id: session.track_id.clone(),
        plugin_name: session.plugin_name.clone(),
        plugin_id: session.plugin_id,
        active_tier,
        is_frozen: session.active_tier == ActiveTier::Tier2FrozenVstem,
        frozen_vstem_hash,
        param_preview: session.param_values[..8].to_vec(),
    }
}

pub(crate) fn handle_get_remote_vst_session_snapshot(
    state: &mut StudioInnerState,
    track_id: &str,
) -> StudioBridgeResponse {
    let session = ensure_remote_vst_session(state, track_id);
    build_remote_vst_snapshot_response(session)
}

pub(crate) fn handle_dispatch_remote_vst_event(
    state: &mut StudioInnerState,
    track_id: &str,
    event_kind: &str,
    index_or_note: Option<u32>,
    value: Option<f32>,
    active: Option<bool>,
    advance_micros: Option<u64>,
) -> StudioBridgeResponse {
    let block_frames = 512usize;
    let mut host_left = vec![0.0_f32; block_frames];
    let mut host_right = vec![0.0_f32; block_frames];
    let avail = state
        .last_left
        .len()
        .min(state.last_right.len())
        .min(block_frames);
    if avail > 0 {
        host_left[..avail].copy_from_slice(&state.last_left[..avail]);
        host_right[..avail].copy_from_slice(&state.last_right[..avail]);
    }

    let session = ensure_remote_vst_session(state, track_id);
    let base_ts = session
        .idle_tracker
        .last_activity_micros
        .saturating_add(1_000);

    let cmd_opt = match event_kind {
        "midi_note" => Some(RemoteHostCommand::MidiNote {
            note: (index_or_note.unwrap_or(60) & 0x7F) as u8,
            velocity: value.unwrap_or(0.9).clamp(0.0, 1.0),
            is_note_on: active.unwrap_or(DEFAULT_VST_EVENT_ACTIVE),
            sample_offset: 0,
        }),
        "param_automation" => Some(RemoteHostCommand::ParamAutomation(RemoteParamEvent {
            track_index: 0,
            plugin_id: session.plugin_id,
            param_index: index_or_note.unwrap_or(DEFAULT_VST_PARAM_INDEX),
            normalized_value: value.unwrap_or(0.5).clamp(0.0, 1.0),
            timestamp_micros: base_ts,
        })),
        "pointer" => {
            let coord = value.unwrap_or(120.0);
            Some(RemoteHostCommand::PointerEvent {
                peer_id: 1,
                is_button_down: active.unwrap_or(DEFAULT_VST_EVENT_ACTIVE),
                local_x: coord,
                local_y: coord,
                widget_w: 640.0,
                widget_h: 480.0,
            })
        }
        "key" => Some(RemoteHostCommand::KeyEvent {
            peer_id: 1,
            key_code: (index_or_note.unwrap_or(65) & 0xFFFF) as u16,
            is_down: active.unwrap_or(DEFAULT_VST_EVENT_ACTIVE),
        }),
        "advance_idle" | "freeze" => {
            let delta_us = advance_micros.unwrap_or(600_000).max(550_000);
            let target_ts = session
                .idle_tracker
                .last_activity_micros
                .saturating_add(delta_us);
            let bundle = session.process_host_block(&host_left, &host_right, None, target_ts);
            session.active_tier = bundle.active_tier;
            None
        }
        _ => None,
    };
    if let Some(cmd) = cmd_opt
        && !session.handle_command(cmd, base_ts)
    {
        return StudioBridgeResponse::Error {
            message: format!(
                "Remote VST session '{track_id}' rejected '{event_kind}' (drag arbitration busy)"
            ),
        };
    }

    build_remote_vst_snapshot_response(session)
}
