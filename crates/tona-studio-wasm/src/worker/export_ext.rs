//! Offline WAV, stems, MIDI, Ableton `.als`, `.tona` v3, `.tona`, and video export handlers
//! for [`WasmStudioWorker`] (`M27.2`).

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use std::io::Write as _;

use serde::Serialize;
use tona_studio_protocol::server::{DiagnosticItem, DiagnosticSeverity, ServerEnvelope};
use tonalang::{
    ffi_offline_render::{
        OfflineRenderDefaults, OfflineRenderRequest, TempoMapWindowQuery,
        compute_shared_master_normalization_gain, encode_mastered_stereo_audio_full,
        encode_stem_with_shared_gain, render_offline_audio_pcm_window, render_offline_audio_window,
        resolve_tempo_map_window_duration_seconds, try_render_offline_stems_single_pass,
    },
    workspace::{
        SeekableTonaBundle,
        export_and_bundle::{
            AudioDitherMode, AudioExportFormat, AudioExportMasteringOptions, AudioNormalizationMode,
        },
        export_workspace_to_ableton_als_bytes, export_workspace_to_midi_smf,
    },
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{WasmStudioWorker, now_epoch_ms};
use crate::{
    bridge_commands::BridgeCommandRequest,
    bridge_events::{ev_bool, ev_str},
    export_slots::{BinaryExportSlotsDto, stash_bytes_or_inline, stash_f32_or_inline},
    idb_store::IdbRecord,
};

const WASM_DEFAULT_EXPORT_SAMPLE_RATE: f32 = 44_100.0;

#[derive(Debug, Serialize)]
struct MasteredOfflineAudioRenderedDto<'a> {
    status: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    wav_bytes: Vec<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    flac_bytes: Vec<u8>,
    format: &'a str,
    mime_type: &'a str,
    left: Vec<f32>,
    right: Vec<f32>,
    sample_rate: u32,
    bit_depth: u16,
    dither: &'a str,
    normalize: &'a str,
    duration_seconds: f64,
    track_id: Option<String>,
    #[serde(
        rename = "__binary_export_slots",
        skip_serializing_if = "Option::is_none"
    )]
    binary_export_slots: Option<BinaryExportSlotsDto>,
}

#[derive(Debug, Serialize)]
struct FlacAudioExportedDto<'a> {
    status: &'static str,
    flac_bytes: Vec<u8>,
    format: &'a str,
    mime_type: &'a str,
    sample_rate: u32,
    bit_depth: u16,
    dither: &'a str,
    normalize: &'a str,
    duration_seconds: f64,
    track_id: Option<String>,
    #[serde(
        rename = "__binary_export_slots",
        skip_serializing_if = "Option::is_none"
    )]
    binary_export_slots: Option<BinaryExportSlotsDto>,
}

fn sanitize_stem_zip_entry(raw_name: &str) -> String {
    let mut parts = Vec::new();
    for seg in raw_name.replace('\\', "/").split('/') {
        let clean: String = seg
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .collect();
        if !clean.is_empty() && clean != "." && clean != ".." {
            parts.push(clean);
        }
    }
    if parts.is_empty() {
        String::from("stem.wav")
    } else {
        parts.join("/")
    }
}

fn append_stem_to_zip_writer(
    writer: &mut ZipWriter<std::io::Cursor<Vec<u8>>>,
    used_names: &mut BTreeSet<String>,
    raw_name: &str,
    stem_bytes: Vec<u8>,
) -> Result<String, String> {
    let base = sanitize_stem_zip_entry(raw_name);
    let mut entry_name = base.clone();
    let mut suffix = 2usize;
    while used_names.contains(&entry_name) {
        entry_name = base.rsplit_once('.').map_or_else(
            || format!("{base}_{suffix}"),
            |(s, e)| format!("{s}_{suffix}.{e}"),
        );
        suffix += 1;
    }
    used_names.insert(entry_name.clone());
    let is_flac = std::path::Path::new(&entry_name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
    let method = if is_flac {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    };
    writer
        .start_file(
            &entry_name,
            SimpleFileOptions::default().compression_method(method),
        )
        .map_err(|e| format!("ZIP start '{entry_name}': {e}"))?;
    writer
        .write_all(&stem_bytes)
        .map_err(|e| format!("ZIP write '{entry_name}': {e}"))?;
    // Release the uncompressed stem allocation immediately before the next stem renders.
    drop(stem_bytes);
    Ok(entry_name)
}

#[derive(Debug, Serialize)]
struct StemsZipExportedDto<'a> {
    status: &'static str,
    zip_bytes: Vec<u8>,
    entry_names: Vec<String>,
    format: &'a str,
    mime_type: &'static str,
    sample_rate: u32,
    bit_depth: u16,
    dither: &'a str,
    normalize: &'a str,
    duration_seconds: f64,
    #[serde(
        rename = "__binary_export_slots",
        skip_serializing_if = "Option::is_none"
    )]
    binary_export_slots: Option<BinaryExportSlotsDto>,
}

fn parse_bridge_mastering_options(
    req: &BridgeCommandRequest,
    default_format: AudioExportFormat,
) -> AudioExportMasteringOptions {
    let ev = req.event.as_ref();
    let format_raw = req
        .format
        .as_deref()
        .or_else(|| ev.and_then(|e| ev_str(e, "format")));
    let format = match format_raw {
        Some(raw) => AudioExportFormat::from_slug(Some(raw)),
        None => default_format,
    };
    let sample_rate = req.sample_rate.unwrap_or(44_100).clamp(8_000, 192_000);
    let bit_depth = req.bit_depth.unwrap_or(16);
    let dither = match ev.and_then(|e| ev_bool(e, "dither")) {
        Some(true) => AudioDitherMode::Tpdf16Bit,
        Some(false) => AudioDitherMode::Off,
        None => AudioDitherMode::from_slug(
            ev.and_then(|e| ev_str(e, "dither"))
                .or_else(|| ev.and_then(|e| ev_str(e, "dither_mode"))),
        ),
    };
    let normalize = AudioNormalizationMode::from_slug(
        ev.and_then(|e| ev_str(e, "normalize"))
            .or_else(|| ev.and_then(|e| ev_str(e, "normalize_mode")))
            .or(req.mode.as_deref()),
    );
    AudioExportMasteringOptions {
        format,
        sample_rate,
        bit_depth,
        dither,
        normalize,
    }
}

const SUPPORTED_WASM_EXPORT_FORMATS: [&str; 22] = [
    "wav",
    "wav16",
    "wav24",
    "wav32",
    "wav32f",
    "flac",
    "flac16",
    "flac24",
    "stems",
    "stems_zip",
    "zip",
    "stem",
    "tona",
    "vs",
    "mid",
    "midi",
    "als",
    "vibe",
    "tona_v3",
    "tonav3",
    "mp4",
    "gif",
];

const STANDARD_WASM_SAMPLE_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];

fn normalize_export_format(format: &str) -> (String, Option<String>) {
    let trimmed = format.trim().trim_start_matches('.');
    if let Some((prefix, track_raw)) = trimmed.split_once(':') {
        let norm_prefix = prefix.trim().to_ascii_lowercase();
        let track = track_raw.trim();
        let track_opt = (!track.is_empty()).then(|| String::from(track));
        if norm_prefix == "video" {
            return (String::from("mp4"), track_opt);
        }
        return (norm_prefix, track_opt);
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered == "video" {
        (String::from("mp4"), None)
    } else {
        (lowered, None)
    }
}

fn sanitize_export_blob_path(raw_path: &str) -> Result<String, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(String::from("Export output path must not be empty"));
    }
    if trimmed.contains('\0') {
        return Err(String::from(
            "Export output path must not contain NUL bytes",
        ));
    }
    for bad_scheme in [
        "http://", "https://", "ftp://", "file://", "ws://", "wss://",
    ] {
        if trimmed.to_ascii_lowercase().starts_with(bad_scheme) {
            return Err(format!(
                "Unsupported remote scheme in WASM export output path '{trimmed}'"
            ));
        }
    }
    let normalized = trimmed
        .strip_prefix("opfs://")
        .unwrap_or(trimmed)
        .replace('\\', "/");
    if normalized
        .split('/')
        .any(|seg| seg == ".." || seg.trim() == "..")
    {
        return Err(format!(
            "Unsupported parent directory traversal in export output path '{trimmed}'"
        ));
    }
    let clean = normalized.trim_start_matches('/');
    if clean.is_empty() {
        return Err(String::from("Export output path must name a target file"));
    }
    Ok(String::from(clean))
}

fn collect_wasm_workspace_diagnostics(worker: &WasmStudioWorker) -> Vec<DiagnosticItem> {
    let code = worker.resolve_export_source_with_workspace_files(None, None);
    let mut diagnostics = Vec::new();
    if code.trim().is_empty() {
        return diagnostics;
    }
    let mut line_starts = alloc::vec![0usize];
    for (idx, ch) in code.char_indices() {
        if ch == '\n' {
            line_starts.push(idx + 1);
        }
    }
    let to_byte = |line: usize, col: usize| -> u32 {
        let l_idx = line.saturating_sub(1);
        let Some(&l_start) = line_starts.get(l_idx) else {
            return code.len() as u32;
        };
        let slice = &code[l_start..];
        let rel = slice
            .char_indices()
            .nth(col.saturating_sub(1))
            .map_or_else(|| slice.find('\n').unwrap_or(slice.len()), |(b, _)| b);
        (l_start + rel).min(code.len()) as u32
    };

    let compiled = tonalang::compile(&code);
    for diag in compiled.diagnostics {
        if diag.code == Some(tonalang::types::DiagnosticCode::MissingSampleFile) {
            let msg_low = diag.message.to_ascii_lowercase();
            let has_sample = worker
                .sample_bank
                .keys()
                .chain(worker.sample_wav_blobs.keys())
                .any(|k| msg_low.contains(&k.to_ascii_lowercase()));
            if has_sample {
                continue;
            }
        }
        let severity = match diag.severity.as_str() {
            "error" => DiagnosticSeverity::Error,
            "warning" => DiagnosticSeverity::Warning,
            _ => DiagnosticSeverity::Info,
        };
        let line = u32::try_from(diag.line.max(1)).unwrap_or(1);
        let col = u32::try_from(diag.column.max(1)).unwrap_or(1);
        let start_byte = to_byte(diag.line, diag.column);
        let end_byte = match (diag.end_line, diag.end_column) {
            (Some(el), Some(ec)) => to_byte(el, ec).max(start_byte + 1),
            _ => (start_byte + 1).min(code.len() as u32),
        };
        diagnostics.push(DiagnosticItem::new(
            severity,
            diag.message.as_str().into(),
            start_byte,
            end_byte,
            line,
            col,
        ));
    }
    diagnostics
}

type MasteredAudioExportOutput = (Vec<u8>, Vec<f32>, Vec<f32>, f64);

impl WasmStudioWorker {
    /// Renders offline WAV audio (`16`, `24`, or `32`-bit float) from the current
    /// [`tona_studio_core::StudioCore`] multi-file workspace state and loaded custom sample bank.
    ///
    /// # Errors
    /// Returns an error string if `sample_rate == 0` or rendering produces 0 WAV bytes.
    pub fn export_wav(
        &self,
        sample_rate: u32,
        bit_depth: u16,
        track_id: Option<String>,
    ) -> Result<Vec<u8>, String> {
        if sample_rate == 0 {
            return Err(String::from("Export sample rate must be greater than 0 Hz"));
        }
        let code = self.resolve_export_source_with_workspace_files(None, None);
        let lens = tonalang::lens::extract_document_lens(&code);
        let sample_bank = self.hydrated_sample_bank_for_render(sample_rate);
        let payload = render_offline_audio_window(
            &code,
            &lens,
            &sample_bank,
            OfflineRenderDefaults {
                sample_rate: sample_rate as f32,
                bpm: self.core.state().transport.bpm.max(20.0),
            },
            OfflineRenderRequest {
                duration_seconds: None,
                track_id,
                bit_depth: Some(bit_depth),
                sample_rate: Some(sample_rate),
                start_beat: None,
                end_beat: None,
                section_name: None,
            },
        );
        if payload.wav_bytes.is_empty() {
            return Err(String::from("Offline audio render produced 0 WAV bytes"));
        }
        Ok(payload.wav_bytes)
    }

    /// Renders offline mastered WAV or lossless FLAC audio with optional normalization & TPDF dither (`M39.9`, `M41.10`).
    ///
    /// # Errors
    /// Returns an error string if `sample_rate == 0` or rendering/encoding fails.
    fn export_mastered_audio(
        &self,
        options: AudioExportMasteringOptions,
        track_id: Option<String>,
        duration_seconds: Option<f32>,
        start_beat: Option<f64>,
        end_beat: Option<f64>,
        section_name: Option<String>,
    ) -> Result<MasteredAudioExportOutput, String> {
        if options.sample_rate == 0 {
            return Err(String::from("Export sample rate must be greater than 0 Hz"));
        }
        let code = self.resolve_export_source_with_workspace_files(None, None);
        let lens = tonalang::lens::extract_document_lens(&code);
        let sample_bank = self.hydrated_sample_bank_for_render(options.sample_rate);
        let payload = render_offline_audio_window(
            &code,
            &lens,
            &sample_bank,
            OfflineRenderDefaults {
                sample_rate: options.sample_rate as f32,
                bpm: self.core.state().transport.bpm.max(20.0),
            },
            OfflineRenderRequest {
                duration_seconds,
                track_id,
                bit_depth: Some(options.bit_depth),
                sample_rate: Some(options.sample_rate),
                start_beat,
                end_beat,
                section_name,
            },
        );
        let left = payload.left;
        let right = payload.right;
        let duration_seconds = payload.duration_seconds;
        drop(payload.wav_bytes);
        let (encoded, (proc_l, proc_r)) =
            encode_mastered_stereo_audio_full(&left, &right, options)?;
        Ok((encoded, proc_l, proc_r, duration_seconds))
    }

    /// Renders all project tracks + master incrementally into a single standard `.zip` stems
    /// archive using a shared master-derived unity normalization gain scalar, dropping each
    /// rendered stem's PCM and WAV buffers immediately after streaming into [`ZipWriter`] (`M41.10`).
    ///
    /// # Errors
    /// Returns an error string if rendering or ZIP archive writing fails.
    fn export_stems_zip(
        &self,
        options: AudioExportMasteringOptions,
        duration_seconds: Option<f32>,
        start_beat: Option<f64>,
        end_beat: Option<f64>,
        section_name: Option<String>,
    ) -> Result<(Vec<u8>, Vec<String>, f64), String> {
        if options.sample_rate == 0 {
            return Err(String::from("Export sample rate must be greater than 0 Hz"));
        }
        let code = self.resolve_export_source_with_workspace_files(None, None);
        let lens = tonalang::lens::extract_document_lens(&code);
        let sample_bank = self.hydrated_sample_bank_for_render(options.sample_rate);
        let default_bpm = self.core.state().transport.bpm.max(20.0);
        let mut track_ids: Vec<String> = Vec::new();
        for inst in &lens.instruments {
            if !track_ids.iter().any(|t| t == &inst.instrument_id) {
                track_ids.push(inst.instrument_id.clone());
            }
        }
        let ext = options.format.extension();
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut used_names = BTreeSet::new();
        let mut entry_names: Vec<String> = Vec::with_capacity(track_ids.len() + 1);
        let mut resolved_duration = 0.0_f64;

        let render_raw = |tid: Option<String>| {
            render_offline_audio_window(
                &code,
                &lens,
                &sample_bank,
                OfflineRenderDefaults {
                    sample_rate: options.sample_rate as f32,
                    bpm: default_bpm,
                },
                OfflineRenderRequest {
                    duration_seconds,
                    track_id: tid,
                    bit_depth: Some(options.bit_depth),
                    sample_rate: Some(options.sample_rate),
                    start_beat,
                    end_beat,
                    section_name: section_name.clone(),
                },
            )
        };

        let master_payload = render_raw(None);
        let (_gain_db, shared_linear_gain) = compute_shared_master_normalization_gain(
            &master_payload.left,
            &master_payload.right,
            master_payload.sample_rate,
            options.normalize,
        );
        let master_eff = AudioExportMasteringOptions {
            sample_rate: master_payload.sample_rate,
            bit_depth: master_payload.bit_depth,
            ..options
        };
        resolved_duration = resolved_duration.max(master_payload.duration_seconds);
        let master_bytes = {
            let left = master_payload.left;
            let right = master_payload.right;
            drop(master_payload.wav_bytes);
            let (encoded, processed) =
                encode_stem_with_shared_gain(&left, &right, shared_linear_gain, master_eff, 0)?;
            drop(left);
            drop(right);
            drop(processed);
            encoded
        };
        entry_names.push(append_stem_to_zip_writer(
            &mut writer,
            &mut used_names,
            &format!("master.{ext}"),
            master_bytes,
        )?);

        for (idx, tid) in track_ids.iter().enumerate() {
            let stem_payload = render_raw(Some(tid.clone()));
            let stem_eff = AudioExportMasteringOptions {
                sample_rate: stem_payload.sample_rate,
                bit_depth: stem_payload.bit_depth,
                ..options
            };
            resolved_duration = resolved_duration.max(stem_payload.duration_seconds);
            let stem_bytes = {
                let left = stem_payload.left;
                let right = stem_payload.right;
                drop(stem_payload.wav_bytes);
                let (encoded, processed) = encode_stem_with_shared_gain(
                    &left,
                    &right,
                    shared_linear_gain,
                    stem_eff,
                    (idx + 1) as u64,
                )?;
                drop(left);
                drop(right);
                drop(processed);
                encoded
            };
            entry_names.push(append_stem_to_zip_writer(
                &mut writer,
                &mut used_names,
                &format!("{tid}.{ext}"),
                stem_bytes,
            )?);
        }

        let zip_bytes = writer
            .finish()
            .map_err(|e| format!("ZIP finish: {e}"))?
            .into_inner();
        Ok((zip_bytes, entry_names, resolved_duration))
    }

    pub(crate) fn execute_render_offline_audio_bridge(
        &self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let recomposed = self.resolve_export_source_with_workspace_files(
            req.code.as_deref().or(req.source.as_deref()),
            req.event.as_ref(),
        );
        let source = recomposed.as_str();
        let lens = tonalang::lens::extract_document_lens(source);
        let default_bpm = self.core.state().transport.bpm.max(20.0);
        let opts = parse_bridge_mastering_options(req, AudioExportFormat::Wav);
        let sample_bank = self.hydrated_sample_bank_for_render(opts.sample_rate);
        let include_wav = req
            .include_wav
            .or_else(|| req.event.as_ref().and_then(|ev| ev_bool(ev, "include_wav")))
            != Some(false);
        let include_pcm = req
            .include_pcm
            .or_else(|| req.event.as_ref().and_then(|ev| ev_bool(ev, "include_pcm")))
            != Some(false);
        let is_unmastered_wav = opts.format == AudioExportFormat::Wav
            && opts.dither == AudioDitherMode::Off
            && opts.normalize == AudioNormalizationMode::Off;
        let render_defaults = OfflineRenderDefaults {
            sample_rate: WASM_DEFAULT_EXPORT_SAMPLE_RATE,
            bpm: default_bpm,
        };
        let render_req = OfflineRenderRequest {
            duration_seconds: req.duration_seconds,
            track_id: req.track_id.clone(),
            bit_depth: Some(opts.bit_depth),
            sample_rate: Some(opts.sample_rate),
            start_beat: req.start_beat,
            end_beat: req.end_beat,
            section_name: req.section_name.clone(),
        };
        let payload = if include_wav && is_unmastered_wav {
            render_offline_audio_window(source, &lens, &sample_bank, render_defaults, render_req)
        } else {
            render_offline_audio_pcm_window(
                source,
                &lens,
                &sample_bank,
                render_defaults,
                render_req,
            )
        };
        let eff = AudioExportMasteringOptions {
            sample_rate: payload.sample_rate,
            bit_depth: payload.bit_depth,
            ..opts
        };
        if is_unmastered_wav {
            let mut slots = BinaryExportSlotsDto::default();
            let wav_bytes = if include_wav {
                stash_bytes_or_inline(&mut slots, "wav_bytes", payload.wav_bytes)
            } else {
                drop(payload.wav_bytes);
                Vec::new()
            };
            let (left, right) = if include_pcm {
                (
                    stash_f32_or_inline(&mut slots, "left", payload.left),
                    stash_f32_or_inline(&mut slots, "right", payload.right),
                )
            } else {
                drop(payload.left);
                drop(payload.right);
                (Vec::new(), Vec::new())
            };
            return (
                crate::wasm_dtos::to_json_val(&crate::wasm_dtos::OfflineAudioRenderedDto {
                    status: "offline_audio_rendered",
                    wav_bytes,
                    left,
                    right,
                    sample_rate: payload.sample_rate,
                    bit_depth: payload.bit_depth,
                    duration_seconds: payload.duration_seconds,
                    track_id: payload.track_id,
                    binary_export_slots: slots.into_option(),
                }),
                false,
            );
        }
        let raw_left = payload.left;
        let raw_right = payload.right;
        let duration_seconds = payload.duration_seconds;
        let track_id = payload.track_id;
        drop(payload.wav_bytes);
        match encode_mastered_stereo_audio_full(&raw_left, &raw_right, eff) {
            Ok((encoded, (proc_l, proc_r))) => {
                drop(raw_left);
                drop(raw_right);
                let mut slots = BinaryExportSlotsDto::default();
                let (wav_bytes, flac_bytes) = if include_wav {
                    match eff.format {
                        AudioExportFormat::Flac => (
                            Vec::new(),
                            stash_bytes_or_inline(&mut slots, "flac_bytes", encoded),
                        ),
                        AudioExportFormat::Wav => (
                            stash_bytes_or_inline(&mut slots, "wav_bytes", encoded),
                            Vec::new(),
                        ),
                    }
                } else {
                    drop(encoded);
                    (Vec::new(), Vec::new())
                };
                let (left, right) = if include_pcm {
                    (
                        stash_f32_or_inline(&mut slots, "left", proc_l),
                        stash_f32_or_inline(&mut slots, "right", proc_r),
                    )
                } else {
                    drop(proc_l);
                    drop(proc_r);
                    (Vec::new(), Vec::new())
                };
                (
                    crate::wasm_dtos::to_json_val(&MasteredOfflineAudioRenderedDto {
                        status: "offline_audio_rendered",
                        wav_bytes,
                        flac_bytes,
                        format: eff.format.extension(),
                        mime_type: eff.format.mime_type(),
                        left,
                        right,
                        sample_rate: eff.sample_rate,
                        bit_depth: eff.bit_depth,
                        dither: eff.dither.as_slug(),
                        normalize: eff.normalize.as_slug(),
                        duration_seconds,
                        track_id,
                        binary_export_slots: slots.into_option(),
                    }),
                    false,
                )
            }
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    pub(crate) fn execute_export_flac_audio_bridge(
        &self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let recomposed = self.resolve_export_source_with_workspace_files(
            req.code.as_deref().or(req.source.as_deref()),
            req.event.as_ref(),
        );
        let source = recomposed.as_str();
        let lens = tonalang::lens::extract_document_lens(source);
        let default_bpm = self.core.state().transport.bpm.max(20.0);
        let opts = AudioExportMasteringOptions {
            format: AudioExportFormat::Flac,
            ..parse_bridge_mastering_options(req, AudioExportFormat::Flac)
        };
        let sample_bank = self.hydrated_sample_bank_for_render(opts.sample_rate);
        let payload = render_offline_audio_pcm_window(
            source,
            &lens,
            &sample_bank,
            OfflineRenderDefaults {
                sample_rate: WASM_DEFAULT_EXPORT_SAMPLE_RATE,
                bpm: default_bpm,
            },
            OfflineRenderRequest {
                duration_seconds: req.duration_seconds,
                track_id: req.track_id.clone(),
                bit_depth: Some(opts.bit_depth),
                sample_rate: Some(opts.sample_rate),
                start_beat: req.start_beat,
                end_beat: req.end_beat,
                section_name: req.section_name.clone(),
            },
        );
        let eff = AudioExportMasteringOptions {
            sample_rate: payload.sample_rate,
            bit_depth: payload.bit_depth,
            ..opts
        };
        let raw_left = payload.left;
        let raw_right = payload.right;
        let duration_seconds = payload.duration_seconds;
        let track_id = payload.track_id;
        drop(payload.wav_bytes);
        match encode_mastered_stereo_audio_full(&raw_left, &raw_right, eff) {
            Ok((flac_bytes, processed_pcm)) => {
                drop(raw_left);
                drop(raw_right);
                drop(processed_pcm);
                let mut slots = BinaryExportSlotsDto::default();
                let flac_bytes = stash_bytes_or_inline(&mut slots, "flac_bytes", flac_bytes);
                (
                    crate::wasm_dtos::to_json_val(&FlacAudioExportedDto {
                        status: "flac_audio_exported",
                        flac_bytes,
                        format: AudioExportFormat::Flac.extension(),
                        mime_type: AudioExportFormat::Flac.mime_type(),
                        sample_rate: eff.sample_rate,
                        bit_depth: eff.bit_depth,
                        dither: eff.dither.as_slug(),
                        normalize: eff.normalize.as_slug(),
                        duration_seconds,
                        track_id,
                        binary_export_slots: slots.into_option(),
                    }),
                    false,
                )
            }
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    pub(crate) fn execute_export_stems_zip_bridge(
        &self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let recomposed = self.resolve_export_source_with_workspace_files(
            req.code.as_deref().or(req.source.as_deref()),
            req.event.as_ref(),
        );
        let source = recomposed.as_str();
        let lens = tonalang::lens::extract_document_lens(source);
        let default_bpm = self.core.state().transport.bpm.max(20.0);
        let opts = parse_bridge_mastering_options(req, AudioExportFormat::Wav);
        let sample_bank = self.hydrated_sample_bank_for_render(opts.sample_rate);
        let ext = opts.format.extension();
        let mut track_ids: Vec<String> = Vec::new();
        for inst in &lens.instruments {
            if !track_ids.iter().any(|t| t == &inst.instrument_id) {
                track_ids.push(inst.instrument_id.clone());
            }
        }
        let rendered = match try_render_offline_stems_single_pass(
            source,
            &lens,
            &sample_bank,
            OfflineRenderDefaults {
                sample_rate: WASM_DEFAULT_EXPORT_SAMPLE_RATE,
                bpm: default_bpm,
            },
            &OfflineRenderRequest {
                duration_seconds: req.duration_seconds,
                track_id: None,
                bit_depth: Some(opts.bit_depth),
                sample_rate: Some(opts.sample_rate),
                start_beat: req.start_beat,
                end_beat: req.end_beat,
                section_name: req.section_name.clone(),
            },
            &track_ids,
            None,
        ) {
            Ok(payload) => payload,
            Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
        };
        let final_opts = AudioExportMasteringOptions {
            sample_rate: rendered.sample_rate,
            bit_depth: rendered.bit_depth,
            ..opts
        };
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut used_names = BTreeSet::new();
        let mut entry_names: Vec<String> = Vec::with_capacity(rendered.stems.len() + 1);
        let (_gain_db, shared_linear_gain) = compute_shared_master_normalization_gain(
            &rendered.master_left,
            &rendered.master_right,
            rendered.sample_rate,
            final_opts.normalize,
        );
        let encode_and_write = |left: Vec<f32>,
                                right: Vec<f32>,
                                dither_seed_offset: u64,
                                raw_name: &str,
                                writer: &mut ZipWriter<std::io::Cursor<Vec<u8>>>,
                                used_names: &mut BTreeSet<String>|
         -> Result<String, String> {
            let (encoded, processed_pcm) = encode_stem_with_shared_gain(
                &left,
                &right,
                shared_linear_gain,
                final_opts,
                dither_seed_offset,
            )?;
            drop(left);
            drop(right);
            drop(processed_pcm);
            append_stem_to_zip_writer(writer, used_names, raw_name, encoded)
        };
        match encode_and_write(
            rendered.master_left,
            rendered.master_right,
            0,
            &format!("master.{ext}"),
            &mut writer,
            &mut used_names,
        ) {
            Ok(name) => entry_names.push(name),
            Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
        }
        for (idx, (tid, left, right)) in rendered.stems.into_iter().enumerate() {
            match encode_and_write(
                left,
                right,
                (idx + 1) as u64,
                &format!("{tid}.{ext}"),
                &mut writer,
                &mut used_names,
            ) {
                Ok(name) => entry_names.push(name),
                Err(message) => return (crate::wasm_dtos::error_response_val(message), false),
            }
        }
        let max_duration = rendered.duration_seconds;
        let opts = final_opts;
        match writer.finish() {
            Ok(cursor) => {
                let mut slots = BinaryExportSlotsDto::default();
                let zip_bytes = stash_bytes_or_inline(&mut slots, "zip_bytes", cursor.into_inner());
                (
                    crate::wasm_dtos::to_json_val(&StemsZipExportedDto {
                        status: "stems_zip_exported",
                        zip_bytes,
                        entry_names,
                        format: ext,
                        mime_type: "application/zip",
                        sample_rate: opts.sample_rate,
                        bit_depth: opts.bit_depth,
                        dither: opts.dither.as_slug(),
                        normalize: opts.normalize.as_slug(),
                        duration_seconds: max_duration,
                        binary_export_slots: slots.into_option(),
                    }),
                    false,
                )
            }
            Err(err) => (
                crate::wasm_dtos::error_response_val(format!("ZIP finish: {err}")),
                false,
            ),
        }
    }

    pub(super) fn handle_export_file(
        &mut self,
        format: &str,
        output_path: &str,
        sample_rate: u32,
    ) -> ServerEnvelope {
        let mut diagnostics = collect_wasm_workspace_diagnostics(self);
        let (norm_fmt, explicit_track_id) = normalize_export_format(format);

        if !SUPPORTED_WASM_EXPORT_FORMATS.contains(&norm_fmt.as_str()) {
            diagnostics.push(DiagnosticItem::new(
                DiagnosticSeverity::Error,
                format!("Unsupported export format '{format}'"),
                0,
                0,
                1,
                1,
            ));
        }

        let clean_path = match sanitize_export_blob_path(output_path) {
            Ok(p) => Some(p),
            Err(reason) => {
                diagnostics.push(DiagnosticItem::new(
                    DiagnosticSeverity::Error,
                    reason,
                    0,
                    0,
                    1,
                    1,
                ));
                None
            }
        };

        if sample_rate == 0 {
            diagnostics.push(DiagnosticItem::new(
                DiagnosticSeverity::Error,
                String::from("Export sample rate must be greater than 0 Hz"),
                0,
                0,
                1,
                1,
            ));
        } else if !STANDARD_WASM_SAMPLE_RATES.contains(&sample_rate) {
            diagnostics.push(DiagnosticItem::new(
                DiagnosticSeverity::Warning,
                format!("Non-standard export sample rate {sample_rate} Hz"),
                0,
                0,
                1,
                1,
            ));
        }

        let has_error = diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error);
        if has_error {
            return ServerEnvelope::CompileDiagnostics {
                rev: self.core.state().revision,
                diagnostics,
            };
        }

        let artifact_res: Result<Vec<u8>, String> = match norm_fmt.as_str() {
            "tona" | "vs" => Ok(self.core.state().code_text.as_bytes().to_vec()),
            "wav" | "wav16" | "wav24" | "wav32" | "wav32f" => {
                let bit_depth = match norm_fmt.as_str() {
                    "wav24" => 24,
                    "wav32" | "wav32f" => 32,
                    _ => 16,
                };
                self.export_wav(sample_rate, bit_depth, explicit_track_id)
            }
            "flac" | "flac16" | "flac24" => {
                let bit_depth = if norm_fmt == "flac24" { 24 } else { 16 };
                self.export_mastered_audio(
                    AudioExportMasteringOptions {
                        format: AudioExportFormat::Flac,
                        sample_rate,
                        bit_depth,
                        dither: AudioDitherMode::Off,
                        normalize: AudioNormalizationMode::Off,
                    },
                    explicit_track_id,
                    None,
                    None,
                    None,
                    None,
                )
                .map(|(bytes, _, _, _)| bytes)
            }
            "stems" | "stems_zip" | "zip" => {
                if explicit_track_id.is_some() {
                    self.export_wav(sample_rate, 16, explicit_track_id)
                } else {
                    self.export_stems_zip(
                        AudioExportMasteringOptions {
                            format: AudioExportFormat::Wav,
                            sample_rate,
                            bit_depth: 16,
                            dither: AudioDitherMode::Off,
                            normalize: AudioNormalizationMode::Off,
                        },
                        None,
                        None,
                        None,
                        None,
                    )
                    .map(|(zip_bytes, _, _)| zip_bytes)
                }
            }
            "stem" => self.export_wav(sample_rate, 16, explicit_track_id),
            "mid" | "midi" => {
                let ws = self.build_tona_workspace_snapshot(None, None);
                Ok(export_workspace_to_midi_smf(&ws))
            }
            "als" => {
                let ws = self.build_tona_workspace_snapshot(None, None);
                Ok(export_workspace_to_ableton_als_bytes(&ws))
            }
            "vibe" | "tona_v3" | "tonav3" => {
                let ws = self.build_tona_workspace_snapshot(None, None);
                let sample_blobs = self.collect_project_sample_wav_blobs();
                SeekableTonaBundle::package_v3(&ws, &sample_blobs)
            }
            "mp4" | "gif" => {
                #[derive(serde::Deserialize)]
                struct VideoExportBytesExtract {
                    #[serde(default)]
                    video_bytes: Vec<u8>,
                    #[serde(default)]
                    message: Option<String>,
                }
                let recomposed = self.resolve_export_source_with_workspace_files(None, None);
                let lens = tonalang::lens::extract_document_lens(&recomposed);
                let compiled = tonalang::compile(&recomposed);
                let (_, _, dur_secs) = resolve_tempo_map_window_duration_seconds(
                    &lens,
                    compiled.graph.as_ref(),
                    TempoMapWindowQuery {
                        default_bpm: self.core.state().transport.bpm.max(20.0),
                        ..TempoMapWindowQuery::default()
                    },
                );
                let req = BridgeCommandRequest {
                    cmd: String::from("export_video"),
                    code: Some(recomposed),
                    format: Some(norm_fmt),
                    video_duration_seconds: Some(dur_secs),
                    duration_seconds: Some(dur_secs as f32),
                    ..BridgeCommandRequest::default()
                };
                let (resp_val, _) = self.execute_export_video(&req);
                match serde_json::from_value::<VideoExportBytesExtract>(resp_val) {
                    Ok(extracted) if !extracted.video_bytes.is_empty() => Ok(extracted.video_bytes),
                    Ok(extracted) => Err(extracted
                        .message
                        .unwrap_or_else(|| String::from("Offline video export produced 0 bytes"))),
                    Err(err) => Err(format!("Failed to decode video export payload: {err}")),
                }
            }
            other => Err(format!("Unsupported export format '{other}'")),
        };

        match (artifact_res, clean_path) {
            (Ok(bytes), Some(rel_path)) => {
                let blob_key = format!("export:{rel_path}");
                if let Err(err) = self.opfs.save_named_blob(&blob_key, &bytes) {
                    diagnostics.push(DiagnosticItem::new(
                        DiagnosticSeverity::Error,
                        format!("Failed to persist exported artifact to OPFS: {err}"),
                        0,
                        0,
                        1,
                        1,
                    ));
                } else {
                    let scoped = self.idb.scoped_key(&blob_key);
                    self.idb.put(IdbRecord::new(
                        scoped,
                        self.core.state().revision.0,
                        bytes,
                        now_epoch_ms() as f64,
                    ));
                }
            }
            (Err(err), _) => {
                diagnostics.push(DiagnosticItem::new(
                    DiagnosticSeverity::Error,
                    err,
                    0,
                    0,
                    1,
                    1,
                ));
            }
            (Ok(_), None) => {}
        }

        ServerEnvelope::CompileDiagnostics {
            rev: self.core.state().revision,
            diagnostics,
        }
    }
}
