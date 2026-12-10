//! Mastered FLAC & Stems ZIP audio exports (`M39.9`) and Rust SSOT IDE hover, Go-to-Definition,
//! and client-side OT rebasing (`M39.10`).

use super::{MIN_PROJECT_BPM, clean_opt_str, ev_bool, ev_str};
use crate::{
    audio_engine_bridge::module_resolution::is_server_plugin_sandbox_active,
    collab::span_ot_dag::{
        IncomingRemoteEdit, PendingLocalEdit, rebase_pending_local_edits_with_op_id,
    },
    completion::{find_definition_for_symbol, find_definition_span, get_hover_info},
    ffi::{StudioBridgeResponse, StudioInnerState},
    ffi_offline_render::{
        MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ, MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ,
        OfflineRenderDefaults, OfflineRenderRequest, compute_shared_master_normalization_gain,
        encode_mastered_stereo_audio_full, encode_stem_with_shared_gain,
        recompose_workspace_source_for_export, try_render_offline_audio_window_compiled,
    },
    ffi_studio_state::{
        ExportFlacAudioInput, ExportStemsZipInput, HoverOrDefinitionInput,
        RebaseClientPendingEditsInput,
    },
    workspace::export_and_bundle::{
        AudioDitherMode, AudioExportFormat, AudioExportMasteringOptions, AudioNormalizationMode,
        build_stems_zip_archive,
    },
};

const DEFAULT_OFFLINE_SR_HZ: u32 = 44_100;
const MIN_OFFLINE_SR_HZ: u32 = MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ;
const MAX_OFFLINE_SR_HZ: u32 = 192_000;
const MAX_SERVER_EXPORT_STEM_TRACKS: usize = 32;
const DEFAULT_OFFLINE_BIT_DEPTH: u16 = 16;
const DEFAULT_BYTE_OFFSET: usize = 0;

struct RawMasteringArgs<'a> {
    format: Option<&'a str>,
    sample_rate: Option<u32>,
    bit_depth: Option<u16>,
    dither: Option<&'a str>,
    dither_mode: Option<&'a str>,
    normalize: Option<&'a str>,
    normalize_mode: Option<&'a str>,
    mode: Option<&'a str>,
    event: Option<&'a serde_json::Value>,
}

fn validate_server_raw_sample_rate(sample_rate: Option<u32>) -> Result<(), String> {
    if is_server_plugin_sandbox_active()
        && let Some(sr) = sample_rate
        && !(MIN_OFFLINE_SR_HZ..=MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ).contains(&sr)
    {
        return Err(format!(
            "Sample rate {sr} Hz exceeds maximum allowed server limit ({MIN_OFFLINE_SR_HZ}..={MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ} Hz)"
        ));
    }
    Ok(())
}

fn parse_mastering_options(
    default_format: AudioExportFormat,
    raw: &RawMasteringArgs<'_>,
) -> AudioExportMasteringOptions {
    let fmt_raw = clean_opt_str(raw.format).or_else(|| ev_str(raw.event, "format"));
    let format = match fmt_raw {
        Some(slug) => AudioExportFormat::from_slug(Some(slug)),
        None => default_format,
    };
    let max_sr = if is_server_plugin_sandbox_active() {
        MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ
    } else {
        MAX_OFFLINE_SR_HZ
    };
    let sr = raw
        .sample_rate
        .unwrap_or(DEFAULT_OFFLINE_SR_HZ)
        .clamp(MIN_OFFLINE_SR_HZ, max_sr);
    let bits = raw.bit_depth.unwrap_or(DEFAULT_OFFLINE_BIT_DEPTH);
    let dither = match ev_bool(raw.event, "dither") {
        Some(true) => AudioDitherMode::Tpdf16Bit,
        Some(false) => AudioDitherMode::Off,
        None => AudioDitherMode::from_slug(
            clean_opt_str(raw.dither)
                .or_else(|| clean_opt_str(raw.dither_mode))
                .or_else(|| ev_str(raw.event, "dither"))
                .or_else(|| ev_str(raw.event, "dither_mode")),
        ),
    };
    let normalize = AudioNormalizationMode::from_slug(
        clean_opt_str(raw.normalize_mode)
            .or_else(|| clean_opt_str(raw.normalize))
            .or_else(|| ev_str(raw.event, "normalize"))
            .or_else(|| ev_str(raw.event, "normalize_mode"))
            .or_else(|| clean_opt_str(raw.mode)),
    );
    AudioExportMasteringOptions {
        format,
        sample_rate: sr,
        bit_depth: bits,
        dither,
        normalize,
    }
}

/// Renders and encodes lossless FLAC audio (`fLaC`) with sample-rate, dither & normalization (`M39.9`).
pub fn handle_export_flac_audio(
    state: &StudioInnerState,
    input: &ExportFlacAudioInput,
) -> StudioBridgeResponse {
    if let Err(message) = validate_server_raw_sample_rate(input.sample_rate) {
        return StudioBridgeResponse::Error { message };
    }
    let raw_source = clean_opt_str(input.code.as_deref())
        .or_else(|| clean_opt_str(input.source.as_deref()))
        .unwrap_or(state.source.as_str());
    let recomposed = recompose_workspace_source_for_export(raw_source, &state.workspace_files);
    let source = recomposed.as_str();
    let lens = crate::lens::extract_document_lens(source);
    let default_bpm = state.runtime.bpm.max(MIN_PROJECT_BPM);
    let mut opts = parse_mastering_options(
        AudioExportFormat::Flac,
        &RawMasteringArgs {
            format: input.format.as_deref(),
            sample_rate: input.sample_rate,
            bit_depth: input.bit_depth,
            dither: input.dither.as_deref(),
            dither_mode: input.dither_mode.as_deref(),
            normalize: input.normalize.as_deref(),
            normalize_mode: input.normalize_mode.as_deref(),
            mode: input.mode.as_deref(),
            event: input.event.as_ref(),
        },
    );
    opts.format = AudioExportFormat::Flac;
    let compiled = crate::ffi::compile_studio_source(state, source);
    let payload = match try_render_offline_audio_window_compiled(
        source,
        &lens,
        &state.runtime.sample_bank,
        OfflineRenderDefaults {
            sample_rate: state.runtime.sample_rate.max(MIN_OFFLINE_SR_HZ as f32),
            bpm: default_bpm,
        },
        OfflineRenderRequest {
            duration_seconds: input.duration_seconds,
            track_id: input.track_id.clone(),
            bit_depth: Some(opts.bit_depth),
            sample_rate: Some(opts.sample_rate),
            start_beat: input.start_beat,
            end_beat: input.end_beat,
            section_name: input.section_name.clone(),
        },
        compiled,
    ) {
        Ok(rendered) => rendered,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    let eff = AudioExportMasteringOptions {
        sample_rate: payload.sample_rate,
        bit_depth: payload.bit_depth,
        ..opts
    };
    match encode_mastered_stereo_audio_full(&payload.left, &payload.right, eff) {
        Ok((flac_bytes, _)) => StudioBridgeResponse::FlacAudioExported {
            audio_bytes: flac_bytes.clone(),
            flac_bytes,
            format: String::from(AudioExportFormat::Flac.extension()),
            mime_type: String::from(AudioExportFormat::Flac.mime_type()),
            sample_rate: eff.sample_rate,
            bit_depth: eff.bit_depth,
            dither: String::from(eff.dither.as_slug()),
            normalize: String::from(eff.normalize.as_slug()),
            duration_seconds: payload.duration_seconds,
            track_id: payload.track_id,
        },
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

/// Renders master + all instrument stems into a single standard `.zip` archive (`M39.9`, `M41.10`).
pub fn handle_export_stems_zip(
    state: &StudioInnerState,
    input: &ExportStemsZipInput,
) -> StudioBridgeResponse {
    if let Err(message) = validate_server_raw_sample_rate(input.sample_rate) {
        return StudioBridgeResponse::Error { message };
    }
    let raw_source = clean_opt_str(input.code.as_deref())
        .or_else(|| clean_opt_str(input.source.as_deref()))
        .unwrap_or(state.source.as_str());
    let recomposed = recompose_workspace_source_for_export(raw_source, &state.workspace_files);
    let source = recomposed.as_str();
    let lens = crate::lens::extract_document_lens(source);
    let default_bpm = state.runtime.bpm.max(MIN_PROJECT_BPM);
    let opts = parse_mastering_options(
        AudioExportFormat::Wav,
        &RawMasteringArgs {
            format: input.format.as_deref(),
            sample_rate: input.sample_rate,
            bit_depth: input.bit_depth,
            dither: input.dither.as_deref(),
            dither_mode: input.dither_mode.as_deref(),
            normalize: input.normalize.as_deref(),
            normalize_mode: input.normalize_mode.as_deref(),
            mode: input.mode.as_deref(),
            event: input.event.as_ref(),
        },
    );
    let ext = opts.format.extension();
    let mut track_ids: Vec<String> = Vec::new();
    for inst in &lens.instruments {
        if !track_ids.iter().any(|t| t == &inst.instrument_id) {
            track_ids.push(inst.instrument_id.clone());
        }
    }
    if is_server_plugin_sandbox_active() && track_ids.len() > MAX_SERVER_EXPORT_STEM_TRACKS {
        return StudioBridgeResponse::Error {
            message: format!(
                "Stem export track count ({}) exceeds maximum allowed server limit of {MAX_SERVER_EXPORT_STEM_TRACKS}",
                track_ids.len()
            ),
        };
    }
    let mut rendered: Vec<(String, Vec<u8>)> = Vec::with_capacity(track_ids.len() + 1);
    let mut max_duration = 0.0_f64;

    let compiled = crate::ffi::compile_studio_source(state, source);
    let render_raw_payload = |tid: Option<String>| {
        try_render_offline_audio_window_compiled(
            source,
            &lens,
            &state.runtime.sample_bank,
            OfflineRenderDefaults {
                sample_rate: state.runtime.sample_rate.max(MIN_OFFLINE_SR_HZ as f32),
                bpm: default_bpm,
            },
            OfflineRenderRequest {
                duration_seconds: input.duration_seconds,
                track_id: tid,
                bit_depth: Some(opts.bit_depth),
                sample_rate: Some(opts.sample_rate),
                start_beat: input.start_beat,
                end_beat: input.end_beat,
                section_name: input.section_name.clone(),
            },
            compiled.clone(),
        )
    };

    let master_payload = match render_raw_payload(None) {
        Ok(payload) => payload,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    let (_gain_db, shared_linear_gain) = compute_shared_master_normalization_gain(
        &master_payload.left,
        &master_payload.right,
        master_payload.sample_rate,
        opts.normalize,
    );
    let master_eff = AudioExportMasteringOptions {
        sample_rate: master_payload.sample_rate,
        bit_depth: master_payload.bit_depth,
        ..opts
    };
    match encode_stem_with_shared_gain(
        &master_payload.left,
        &master_payload.right,
        shared_linear_gain,
        master_eff,
        0,
    ) {
        Ok((bytes, _)) => {
            max_duration = max_duration.max(master_payload.duration_seconds);
            rendered.push((format!("master.{ext}"), bytes));
        }
        Err(message) => return StudioBridgeResponse::Error { message },
    }
    drop(master_payload);

    for (idx, tid) in track_ids.iter().enumerate() {
        let stem_payload = match render_raw_payload(Some(tid.clone())) {
            Ok(payload) => payload,
            Err(message) => return StudioBridgeResponse::Error { message },
        };
        let stem_eff = AudioExportMasteringOptions {
            sample_rate: stem_payload.sample_rate,
            bit_depth: stem_payload.bit_depth,
            ..opts
        };
        match encode_stem_with_shared_gain(
            &stem_payload.left,
            &stem_payload.right,
            shared_linear_gain,
            stem_eff,
            (idx + 1) as u64,
        ) {
            Ok((bytes, _)) => {
                max_duration = max_duration.max(stem_payload.duration_seconds);
                rendered.push((format!("{tid}.{ext}"), bytes));
            }
            Err(message) => return StudioBridgeResponse::Error { message },
        }
    }

    let refs: Vec<(&str, &[u8])> = rendered
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    match build_stems_zip_archive(&refs) {
        Ok(zip_bytes) => {
            let entry_names: Vec<String> = rendered.into_iter().map(|(n, _)| n).collect();
            StudioBridgeResponse::StemsZipExported {
                zip_bytes,
                entry_names,
                format: String::from(ext),
                mime_type: String::from("application/zip"),
                sample_rate: opts.sample_rate,
                bit_depth: opts.bit_depth,
                dither: String::from(opts.dither.as_slug()),
                normalize: String::from(opts.normalize.as_slug()),
                duration_seconds: max_duration,
            }
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

/// Applies optional mastering (dither/normalization) to offline WAV rendering when requested (`M39.9`).
pub fn handle_render_offline_audio_with_mastering(
    state: &StudioInnerState,
    request: OfflineRenderRequest,
    code_override: Option<&str>,
    dither: Option<&str>,
    normalize_mode: Option<&str>,
    mode: Option<&str>,
    event: Option<&serde_json::Value>,
) -> StudioBridgeResponse {
    if let Err(message) = validate_server_raw_sample_rate(request.sample_rate) {
        return StudioBridgeResponse::Error { message };
    }
    let opts = parse_mastering_options(
        AudioExportFormat::Wav,
        &RawMasteringArgs {
            format: None,
            sample_rate: request.sample_rate,
            bit_depth: request.bit_depth,
            dither,
            dither_mode: None,
            normalize: None,
            normalize_mode,
            mode,
            event,
        },
    );
    let has_mastering =
        opts.dither != AudioDitherMode::Off || opts.normalize != AudioNormalizationMode::Off;
    if !has_mastering && clean_opt_str(code_override).is_none() {
        return crate::ffi_offline_render::handle_render_offline_audio(state, request);
    }
    let raw_source = clean_opt_str(code_override).unwrap_or(state.source.as_str());
    let recomposed = recompose_workspace_source_for_export(raw_source, &state.workspace_files);
    let source = recomposed.as_str();
    let lens = crate::lens::extract_document_lens(source);
    let compiled = crate::ffi::compile_studio_source(state, source);
    let payload = match try_render_offline_audio_window_compiled(
        source,
        &lens,
        &state.runtime.sample_bank,
        OfflineRenderDefaults {
            sample_rate: state.runtime.sample_rate.max(MIN_OFFLINE_SR_HZ as f32),
            bpm: state.runtime.bpm.max(MIN_PROJECT_BPM),
        },
        request,
        compiled,
    ) {
        Ok(rendered) => rendered,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    if !has_mastering {
        return StudioBridgeResponse::OfflineAudioRendered {
            wav_bytes: payload.wav_bytes,
            left: payload.left,
            right: payload.right,
            sample_rate: payload.sample_rate,
            bit_depth: payload.bit_depth,
            duration_seconds: payload.duration_seconds,
            track_id: payload.track_id,
        };
    }
    let eff = AudioExportMasteringOptions {
        format: AudioExportFormat::Wav,
        sample_rate: payload.sample_rate,
        bit_depth: payload.bit_depth,
        ..opts
    };
    match encode_mastered_stereo_audio_full(&payload.left, &payload.right, eff) {
        Ok((wav_bytes, (left, right))) => StudioBridgeResponse::OfflineAudioRendered {
            wav_bytes,
            left,
            right,
            sample_rate: eff.sample_rate,
            bit_depth: eff.bit_depth,
            duration_seconds: payload.duration_seconds,
            track_id: payload.track_id,
        },
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

/// Queries Rust SSOT hover documentation for `(line, column)` (`M39.10`).
pub fn handle_get_hover_info(
    state: &StudioInnerState,
    input: &HoverOrDefinitionInput,
) -> StudioBridgeResponse {
    let line = input.line.unwrap_or(1).max(1);
    let column = input.column.unwrap_or(1);
    let src = input.source.as_deref().unwrap_or(state.source.as_str());
    match get_hover_info(src, line, column) {
        Some(info) => StudioBridgeResponse::HoverInfo {
            found: true,
            line,
            column,
            title: info.title,
            contents: info.contents,
            detail: info.detail,
        },
        None => StudioBridgeResponse::HoverInfo {
            found: false,
            line,
            column,
            title: None,
            contents: String::new(),
            detail: None,
        },
    }
}

/// Queries Rust SSOT Go-to-Definition span for `symbol` or `(line, column)` (`M39.10`).
pub fn handle_get_definition_span(
    state: &StudioInnerState,
    input: &HoverOrDefinitionInput,
) -> StudioBridgeResponse {
    let src = input.source.as_deref().unwrap_or(state.source.as_str());
    let def = if let Some(sym) = clean_opt_str(input.symbol.as_deref()) {
        find_definition_for_symbol(src, sym)
    } else {
        let line = input.line.unwrap_or(1).max(1);
        let column = input.column.unwrap_or(1);
        find_definition_span(src, line, column)
    };
    StudioBridgeResponse::DefinitionSpan {
        found: def.is_some(),
        definition: def,
    }
}

/// Rebases client-side unacknowledged local edits against an incoming remote edit via Rust SSOT (`M39.10`).
pub fn handle_rebase_client_pending_edits(
    state: &StudioInnerState,
    input: &RebaseClientPendingEditsInput,
) -> StudioBridgeResponse {
    let remote_source = input
        .remote_source
        .as_deref()
        .unwrap_or(state.source.as_str());
    let rel_path = clean_opt_str(input.relative_path.as_deref()).unwrap_or("main.tona");
    let remote_rev = input.remote_revision.unwrap_or(1);
    let author = input.remote_author_peer_id.as_deref().unwrap_or("").trim();
    let remote_op_id = input.remote_op_id.as_deref().unwrap_or("").trim();
    let local_peer = input.local_peer_id.as_deref().unwrap_or("").trim();
    let r_start = input.remote_start_byte.unwrap_or(DEFAULT_BYTE_OFFSET);
    let r_end = input.remote_end_byte.unwrap_or(r_start);
    let r_len = input.remote_replacement_len.unwrap_or(DEFAULT_BYTE_OFFSET);
    let local_cursor = input.local_cursor_byte.unwrap_or(DEFAULT_BYTE_OFFSET);
    let pending: Vec<PendingLocalEdit> = input
        .pending_edits
        .iter()
        .map(|e| PendingLocalEdit {
            op_id: e.op_id.clone(),
            relative_path: e.relative_path.clone(),
            base_revision: e.base_revision,
            start_byte: e.start_byte,
            end_byte: e.end_byte,
            replacement_text: e.replacement_text.clone(),
        })
        .collect();
    let outcome = rebase_pending_local_edits_with_op_id(
        &IncomingRemoteEdit {
            remote_source,
            relative_path: rel_path,
            remote_revision: remote_rev,
            author_peer_id: author,
            local_peer_id: local_peer,
            start_byte: r_start,
            end_byte: r_end,
            replacement_len: r_len,
        },
        remote_op_id,
        local_cursor,
        &pending,
    );
    StudioBridgeResponse::RebasedClientEdits { outcome }
}
