//! Real WAV / Stem / MIDI / `.tona` Bundle SSOT Offline Audio Rendering (`SPEC.md`, `prefs_keymap.md` §3).

mod als_import;
mod compiled_entry;
mod stems_mastering;

use alloc::{format, string::String, vec::Vec};

#[cfg(feature = "server")]
pub(crate) use als_import::handle_import_als_xml;
pub use als_import::parse_ableton_als_to_source;
pub(crate) use als_import::sanitize_track_identifier;
use audio_engine::engine::input_capture::{WavEncodingFormat, encode_stereo_wav_bytes_raw};
pub use compiled_entry::{
    try_render_offline_audio_pcm_window_compiled, try_render_offline_audio_window_compiled,
    try_render_offline_stems_single_pass_compiled, try_stream_offline_stems_single_pass_compiled,
};
pub use stems_mastering::{
    MAX_SINGLE_PASS_PREBUS_STEM_BUFFER_BYTES, StemRenderMode, TempoMapWindowQuery,
    apply_tpdf_dither_for_bit_depth, build_tempo_map_with_fallback_bpm,
    compute_shared_master_normalization_gain, compute_tempo_map_song_duration_seconds,
    compute_total_song_beats, encode_mastered_stereo_audio_full,
    encode_stem_in_place_with_shared_gain, encode_stem_with_shared_gain, max_graph_event_end_beat,
    recompose_workspace_source_for_export, resolve_tempo_map_window_duration_seconds,
};

#[cfg(feature = "server")]
use crate::ffi::{StudioBridgeResponse, StudioInnerState};
use crate::{
    audio_engine_bridge::module_resolution::is_server_plugin_sandbox_active,
    lens::TonaDocumentLens, runtime::SampleBuffer, types::CompiledGraph,
};

/// Minimum offline audio render sample rate in Hz.
pub const MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ: u32 = 8_000;

/// Maximum offline audio render sample rate in Hz for local/desktop rendering.
pub const MAX_OFFLINE_RENDER_SAMPLE_RATE_HZ: u32 = 192_000;

/// Maximum offline audio render sample rate in Hz when the server sandbox is active.
pub const MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ: u32 = 96_000;

/// Maximum offline audio render duration in seconds when the server sandbox is active (`120.0`s).
pub const MAX_SERVER_OFFLINE_RENDER_DURATION_SECS: f64 = 120.0;

/// Maximum offline audio render duration in seconds for local/desktop rendering (`1_800.0`s).
pub const MAX_LOCAL_OFFLINE_RENDER_DURATION_SECS: f64 = 1_800.0;

/// Maximum offline render start position in beats (`16_384.0` beats) preventing unbounded event-tiling `OOM`s.
pub const MAX_OFFLINE_START_BEAT: f64 = 16_384.0;

const MIN_DERIVED_RENDER_DURATION_SECS: f64 = 0.05;
const MIN_EFFECTIVE_BPM: f64 = 20.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const DEFAULT_OFFLINE_BIT_DEPTH: u16 = 16;

/// Decodes raw WAV file bytes into an interleaved [`SampleBuffer`].
///
/// # Errors
///
/// Returns an error string if the WAV header is invalid or malformed.
pub fn decode_wav_bytes_to_sample_buffer(wav_bytes: &[u8]) -> Result<SampleBuffer, String> {
    let reader = audio_engine::io::WavReader::from_bytes(wav_bytes)
        .map_err(|e| format!("Failed to parse WAV header: {e}"))?;
    let channels = (reader.channels as usize).max(1);
    let sample_rate = (reader.sample_rate as f32).max(8_000.0);
    let data = reader.into_samples();
    Ok(SampleBuffer {
        data,
        sample_rate,
        channels,
        slices: Vec::new(),
    })
}

/// Offline audio render output shared between native FFI (`StudioBridgeResponse`) and WASM workers.
#[derive(Debug, Clone, PartialEq)]
pub struct OfflineAudioRenderPayload {
    pub wav_bytes: Vec<u8>,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub duration_seconds: f64,
    pub track_id: Option<String>,
}

/// Single-pass offline render payload containing planar stereo master PCM and one planar stereo
/// stem buffer per requested track identifier, without intermediate WAV encoding overhead.
#[derive(Debug, Clone, PartialEq)]
pub struct OfflineStemsRenderPayload {
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub duration_seconds: f64,
    pub master_left: Vec<f32>,
    pub master_right: Vec<f32>,
    pub stems: Vec<(String, Vec<f32>, Vec<f32>)>,
}

/// Seeks `runtime` to `target_beat` without modulo-wrapping against `loop_length_beats`.
///
/// Ensures `sorted_events` covers `target_beat + render_beats` so partial song ranges
/// (`[start_beat, end_beat]`) and `#section` exports render their exact timeline window.
pub fn prepare_offline_runtime_window(
    runtime: &mut crate::runtime::AudioRuntime,
    start_beat: f64,
    render_beats: f64,
) {
    let clamped_start = start_beat.max(0.0);
    let needed_end = clamped_start + render_beats.max(1.0);
    let max_event_end = runtime
        .sorted_events
        .iter()
        .map(|ev| {
            let dur = ev
                .params
                .get(crate::types::constants::PARAM_DURATION_BEATS)
                .or_else(|| ev.params.get("duration"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            ev.time_in_beats + dur
        })
        .fold(0.0_f64, f64::max);
    let covered_end = runtime
        .current_graph
        .as_ref()
        .map_or(0.0, |g| g.loop_length_beats)
        .max(max_event_end);
    if needed_end > covered_end + 1.0e-4 {
        runtime.ensure_events_cover_duration(needed_end + 4.0);
    }
    runtime.stop();
    runtime.seek_to_beat(0.0);
    if clamped_start > 1e-6 {
        let mut completed_beats: Vec<f64> = runtime
            .automations
            .iter()
            .filter_map(|auto| {
                (auto.end_beat <= clamped_start && auto.end_beat <= auto.superseded_at_beat)
                    .then_some(auto.end_beat)
            })
            .collect();
        completed_beats.sort_by(f64::total_cmp);
        completed_beats.dedup_by(|a, b| (*a - *b).abs() <= 1.0e-9);
        for end_beat in completed_beats {
            runtime.current_beat = end_beat;
            runtime.evaluate_automation_curves();
        }
        runtime.current_beat = clamped_start;
        runtime.next_event_idx = runtime
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < clamped_start - 1e-6);
        runtime.evaluate_automation_curves();
        runtime.retrigger_spanning_clips_at(clamped_start);
        let cmd_rx = runtime.context.command_sender().receiver();
        runtime.context.state.process_incoming_commands(&cmd_rx);
    }
}

/// What an offline render covers and how it is encoded; every field falls back to the
/// document (full song, master mix, project sample rate, 16-bit) when `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OfflineRenderRequest {
    /// Render length; derived from the window or the arrangement when `None`.
    pub duration_seconds: Option<f32>,
    /// Stem to isolate (`None`, `master` or `out` render the full mix).
    pub track_id: Option<String>,
    /// WAV bit depth (16, 24 or 32-bit float).
    pub bit_depth: Option<u16>,
    /// Output sample rate in Hz.
    pub sample_rate: Option<u32>,
    /// First beat of the window.
    pub start_beat: Option<f64>,
    /// Last beat of the window.
    pub end_beat: Option<f64>,
    /// `#section` whose span is the window.
    pub section_name: Option<String>,
}

/// Project defaults an [`OfflineRenderRequest`] falls back to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfflineRenderDefaults {
    /// Sample rate used when the request names none.
    pub sample_rate: f32,
    /// Tempo used when the document declares none.
    pub bpm: f64,
}

type ResolvedOfflineWindowSpec = (f64, f64, f32, f64, u32, u16, WavEncodingFormat);

fn validate_server_duration_secs_leaf(duration_secs: f64) -> Result<f32, String> {
    if !duration_secs.is_finite() {
        return Err(String::from("Invalid render duration: must be finite"));
    }
    if duration_secs <= 0.0 {
        return Err(String::from("Invalid render duration: must be > 0"));
    }
    if duration_secs > MAX_SERVER_OFFLINE_RENDER_DURATION_SECS {
        return Err(format!(
            "Render duration {duration_secs:.2}s exceeds maximum allowed server limit of {MAX_SERVER_OFFLINE_RENDER_DURATION_SECS:.0}s"
        ));
    }
    let as_f32 = duration_secs as f32;
    if !as_f32.is_finite() || as_f32 <= 0.0 {
        return Err(String::from("Invalid render duration"));
    }
    Ok(as_f32)
}

fn resolve_offline_window_spec(
    lens: &TonaDocumentLens,
    defaults: OfflineRenderDefaults,
    request: &OfflineRenderRequest,
    compiled_graph: Option<&CompiledGraph>,
) -> Result<ResolvedOfflineWindowSpec, String> {
    let server_sandbox = is_server_plugin_sandbox_active();
    let max_sr = if server_sandbox {
        if let Some(sr) = request.sample_rate
            && !(MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ..=MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ)
                .contains(&sr)
        {
            return Err(format!(
                "Sample rate {sr} Hz exceeds maximum allowed server limit ({MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ}..={MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ} Hz)"
            ));
        }
        MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ
    } else {
        MAX_OFFLINE_RENDER_SAMPLE_RATE_HZ
    };
    let resolved_sr = request
        .sample_rate
        .unwrap_or(defaults.sample_rate as u32)
        .clamp(MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ, max_sr);

    if server_sandbox {
        if let Some(raw_dur) = request.duration_seconds {
            let _checked = validate_server_duration_secs_leaf(f64::from(raw_dur))?;
        }
        if request
            .start_beat
            .is_some_and(|sb| !sb.is_finite() || !(0.0..=MAX_OFFLINE_START_BEAT).contains(&sb))
        {
            return Err(String::from("Invalid render start_beat"));
        }
        if request.end_beat.is_some_and(|eb| !eb.is_finite()) {
            return Err(String::from("Invalid render end_beat"));
        }
        if let (Some(sb), Some(eb)) = (request.start_beat, request.end_beat)
            && eb <= sb
        {
            return Err(String::from(
                "Invalid render beat window: end_beat <= start_beat",
            ));
        }
    }

    let base_bpm = if let Some(g) = compiled_graph
        && g.bpm.is_finite()
        && g.bpm > 0.0
    {
        g.bpm
    } else if lens.bpm.is_finite() && lens.bpm > 0.0 {
        lens.bpm
    } else {
        defaults.bpm
    };
    let effective_bpm = base_bpm.max(MIN_EFFECTIVE_BPM);
    let upper_bpm = stems_mastering::max_possible_bpm_in_graph(compiled_graph, effective_bpm);

    if server_sandbox
        && request.duration_seconds.is_none()
        && let Some(eb) = request.end_beat
    {
        let sb = request.start_beat.unwrap_or(0.0).max(0.0);
        let lower_bound_secs = (eb - sb) * (SECONDS_PER_MINUTE / upper_bpm);
        let _checked = validate_server_duration_secs_leaf(lower_bound_secs)?;
    }

    let sanitized_start_beat = request
        .start_beat
        .filter(|b| b.is_finite())
        .map(|b| b.clamp(0.0, MAX_OFFLINE_START_BEAT));
    let max_window_secs = if server_sandbox {
        MAX_SERVER_OFFLINE_RENDER_DURATION_SECS
    } else {
        MAX_LOCAL_OFFLINE_RENDER_DURATION_SECS
    };
    let max_window_beats = max_window_secs * (upper_bpm / SECONDS_PER_MINUTE);
    let anchor_start = sanitized_start_beat.unwrap_or(0.0);
    let sanitized_end_beat = request
        .end_beat
        .filter(|b| b.is_finite())
        .map(|eb| eb.min(anchor_start + max_window_beats))
        .filter(|&eb| eb > anchor_start);

    let (resolved_start_beat_raw, _resolved_end_beat, dur_secs_f64) =
        resolve_tempo_map_window_duration_seconds(
            lens,
            compiled_graph,
            TempoMapWindowQuery {
                default_bpm: defaults.bpm,
                explicit_duration_secs: request.duration_seconds.map(f64::from),
                start_beat: sanitized_start_beat,
                end_beat: sanitized_end_beat,
                section_name: request.section_name.as_deref(),
            },
        );
    let resolved_start_beat = resolved_start_beat_raw.clamp(0.0, MAX_OFFLINE_START_BEAT);
    let clamped_dur_f64 = dur_secs_f64.max(MIN_DERIVED_RENDER_DURATION_SECS);
    let dur = if server_sandbox {
        validate_server_duration_secs_leaf(clamped_dur_f64)?
    } else {
        clamped_dur_f64.min(MAX_LOCAL_OFFLINE_RENDER_DURATION_SECS) as f32
    };

    let tempo_map = build_tempo_map_with_fallback_bpm(compiled_graph, effective_bpm);
    let end_beat_from_dur = tempo_map.beat_after_duration_secs(resolved_start_beat, f64::from(dur));
    let render_beats = (end_beat_from_dur - resolved_start_beat)
        .max(f64::from(dur) * (effective_bpm / SECONDS_PER_MINUTE))
        .max(1.0);

    let resolved_bits = request.bit_depth.unwrap_or(DEFAULT_OFFLINE_BIT_DEPTH);
    let wav_format = match resolved_bits {
        24 => WavEncodingFormat::Pcm24,
        32 => WavEncodingFormat::Float32,
        _ => WavEncodingFormat::Pcm16,
    };
    Ok((
        effective_bpm,
        resolved_start_beat,
        dur,
        render_beats,
        resolved_sr,
        resolved_bits,
        wav_format,
    ))
}

fn compile_for_offline_render(
    source: &str,
    sample_keys: &[String],
    #[cfg(feature = "std")] base_dir: Option<&std::path::Path>,
    #[cfg(not(feature = "std"))] _base_dir: Option<()>,
) -> crate::types::CompileResult {
    #[cfg(feature = "std")]
    {
        crate::evaluator::bounce::compile_source_with_sample_keys(source, base_dir, sample_keys)
    }
    #[cfg(not(feature = "std"))]
    {
        crate::evaluator::bounce::compile_source_with_sample_keys(source, None, sample_keys)
    }
}

fn ensure_compiled_without_errors(compiled: &crate::types::CompileResult) -> Result<(), String> {
    let summary: Vec<String> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity.as_str() == crate::types::constants::SEVERITY_ERROR)
        .take(3)
        .map(|d| format!("line {}: {}", d.line, d.message))
        .collect();
    if summary.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Script has compilation errors ({})",
        summary.join("; ")
    ))
}

/// Resolved audio metadata emitted with [`OfflineStemChunk::Master`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfflineStemsRenderMeta {
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub duration_seconds: f64,
}

/// Strongly-typed master or track PCM chunk streamed by [`try_stream_offline_stems_single_pass`].
#[derive(Debug)]
pub enum OfflineStemChunk<'a> {
    Master {
        meta: OfflineStemsRenderMeta,
        left: Vec<f32>,
        right: Vec<f32>,
    },
    Track {
        index: usize,
        track_id: &'a str,
        left: Vec<f32>,
        right: Vec<f32>,
    },
}

/// Bundled render request options for [`try_stream_offline_stems_single_pass`].
#[derive(Debug, Clone, Copy)]
pub struct OfflineStemsStreamSpec<'a> {
    pub defaults: OfflineRenderDefaults,
    pub request: &'a OfflineRenderRequest,
    pub track_ids: &'a [String],
    pub stem_mode: StemRenderMode,
    #[cfg(feature = "std")]
    pub base_dir: Option<&'a std::path::Path>,
    #[cfg(not(feature = "std"))]
    pub base_dir: Option<()>,
}

/// Renders master stereo PCM and streams every requested stem in order.
///
/// Drops the master runtime before rendering any sub-bus fallback stems one-by-one so peak RAM
/// stays bounded on long multi-track exports (critical under 2 GiB `wasm32` heaps).
///
/// # Errors
///
/// Returns a descriptive error string if sandbox validation fails, single-pass rendering fails,
/// or `on_chunk` returns `Err`.
pub fn try_stream_offline_stems_single_pass<'a, I, F>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    stream: OfflineStemsStreamSpec<'_>,
    on_chunk: F,
) -> Result<OfflineStemsRenderMeta, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
    F: FnMut(OfflineStemChunk<'_>) -> Result<(), String>,
{
    try_stream_offline_stems_single_pass_impl(source, lens, sample_bank, stream, None, on_chunk)
}

pub(super) fn try_stream_offline_stems_single_pass_impl<'a, I, F>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    stream: OfflineStemsStreamSpec<'_>,
    precompiled: Option<crate::types::CompileResult>,
    mut on_chunk: F,
) -> Result<OfflineStemsRenderMeta, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
    F: FnMut(OfflineStemChunk<'_>) -> Result<(), String>,
{
    let request = stream.request;
    let defaults = stream.defaults;
    let track_ids = stream.track_ids;
    let base_dir = stream.base_dir;
    if is_server_plugin_sandbox_active() {
        if let Some(sr) = request.sample_rate
            && !(MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ..=MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ)
                .contains(&sr)
        {
            return Err(format!(
                "Sample rate {sr} Hz exceeds maximum allowed server limit ({MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ}..={MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ} Hz)"
            ));
        }
        if let Some(raw_dur) = request.duration_seconds {
            let _checked = validate_server_duration_secs_leaf(f64::from(raw_dur))?;
        }
    }

    let provided_samples: Vec<(&'a String, &'a SampleBuffer)> = sample_bank.into_iter().collect();
    let compiled = precompiled.unwrap_or_else(|| {
        let sample_keys: Vec<String> = provided_samples.iter().map(|(k, _)| (*k).clone()).collect();
        compile_for_offline_render(source, &sample_keys, base_dir)
    });
    ensure_compiled_without_errors(&compiled)?;
    let spec = resolve_offline_window_spec(lens, defaults, request, compiled.graph.as_ref())?;
    let (
        effective_bpm,
        resolved_start_beat,
        dur,
        render_beats,
        resolved_sr,
        resolved_bits,
        _wav_format,
    ) = spec;

    let mut runtime = crate::runtime::AudioRuntime::new(resolved_sr as f32);
    runtime.bpm = effective_bpm;
    for &(k, v) in &provided_samples {
        crate::evaluator::bounce::insert_sample_with_aliases(
            &mut |alias, buf| {
                runtime.sample_bank.insert(alias, buf);
            },
            k,
            v,
        );
    }

    let raw_graph_for_fallback = if let Some(graph) = compiled.graph {
        let backup = (!track_ids.is_empty()).then(|| graph.clone());
        crate::runtime::mixer_ext::load_graph_with_source_mix_extensions(
            &mut runtime,
            graph,
            source,
            false,
        );
        backup
    } else {
        None
    };

    prepare_offline_runtime_window(&mut runtime, resolved_start_beat, render_beats);

    let estimated_frames = ((f64::from(dur) * f64::from(resolved_sr)).ceil() as usize).max(1);
    let (channels, is_fallback, any_fallback) = stems_mastering::classify_requested_stem_channels(
        &runtime,
        track_ids,
        estimated_frames,
        stream.stem_mode,
    );
    let mut master_left = Vec::with_capacity(estimated_frames);
    let mut master_right = Vec::with_capacity(estimated_frames);
    let mut stem_bufs: Vec<(Vec<f32>, Vec<f32>)> = (0..channels.len())
        .map(|idx| {
            if is_fallback[idx] {
                (Vec::new(), Vec::new())
            } else {
                (
                    Vec::with_capacity(estimated_frames),
                    Vec::with_capacity(estimated_frames),
                )
            }
        })
        .collect();

    let mut master_sink = |l: &[f32], r: &[f32]| -> Result<(), String> {
        master_left.extend_from_slice(l);
        master_right.extend_from_slice(r);
        Ok(())
    };
    let _rendered_frames = runtime.render_mixer_stems_single_pass(
        &channels,
        dur,
        None,
        |ch_idx, l, r| {
            if !is_fallback[ch_idx] {
                stem_bufs[ch_idx].0.extend_from_slice(l);
                stem_bufs[ch_idx].1.extend_from_slice(r);
            }
            Ok(())
        },
        Some(&mut master_sink),
    )?;
    drop(runtime);

    let meta = OfflineStemsRenderMeta {
        sample_rate: resolved_sr,
        bit_depth: resolved_bits,
        duration_seconds: f64::from(dur),
    };
    on_chunk(OfflineStemChunk::Master {
        meta,
        left: master_left,
        right: master_right,
    })?;

    let prepared_fallback_graph = if any_fallback {
        raw_graph_for_fallback.map(|mut g| {
            crate::runtime::mixer_ext::annotate_graph_with_source_mix_extensions(&mut g, source);
            let _mix_ext = crate::runtime::mixer_ext::prepare_compiled_graph_mix_extensions(&mut g);
            g
        })
    } else {
        None
    };

    for (idx, tid) in track_ids.iter().enumerate() {
        let (left, right) = if is_fallback[idx]
            && let Some(ref base_graph) = prepared_fallback_graph
        {
            render_isolated_prepared_stem(lens, &provided_samples, base_graph, tid, spec)
        } else {
            core::mem::take(&mut stem_bufs[idx])
        };
        on_chunk(OfflineStemChunk::Track {
            index: idx,
            track_id: tid,
            left,
            right,
        })?;
    }

    Ok(meta)
}

fn render_isolated_prepared_stem(
    lens: &TonaDocumentLens,
    provided_samples: &[(&String, &SampleBuffer)],
    prepared_graph: &CompiledGraph,
    track_id: &str,
    spec: ResolvedOfflineWindowSpec,
) -> (Vec<f32>, Vec<f32>) {
    let (effective_bpm, resolved_start_beat, dur, render_beats, resolved_sr, _, _) = spec;
    let clean = track_id.trim_start_matches('#').trim_start_matches(':');
    let lane_id = crate::lens::normalize_track_stem_key(clean);
    let stem_idents: Vec<String> = lens
        .instruments
        .iter()
        .filter(|i| {
            i.instrument_id.eq_ignore_ascii_case(clean)
                || i.instrument_id.eq_ignore_ascii_case(&lane_id)
        })
        .map(|i| i.instrument_id.to_ascii_lowercase())
        .collect();
    let mut target_graph = prepared_graph.clone();
    crate::evaluator::bounce::isolate_stem_target_in_graph(&mut target_graph, clean, &stem_idents);
    let mut target_runtime = crate::runtime::AudioRuntime::new(resolved_sr as f32);
    target_runtime.bpm = effective_bpm;
    for &(k, v) in provided_samples {
        crate::evaluator::bounce::insert_sample_with_aliases(
            &mut |alias, buf| {
                target_runtime.sample_bank.insert(alias, buf);
            },
            k,
            v,
        );
    }
    target_runtime.load_graph(target_graph, false);
    prepare_offline_runtime_window(&mut target_runtime, resolved_start_beat, render_beats);
    let (mut left, mut right) = target_runtime.render_offline(dur);
    let frame_count = left.len().min(right.len());
    left.truncate(frame_count);
    right.truncate(frame_count);
    (left, right)
}

/// Renders master stereo PCM and all requested `track_ids` stems in a single runtime pass.
///
/// # Errors
///
/// Returns a descriptive error string if the server sandbox rejects the resolved window/sample
/// rate or if single-pass rendering fails.
pub fn try_render_offline_stems_single_pass<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: &OfflineRenderRequest,
    track_ids: &[String],
    #[cfg(feature = "std")] base_dir: Option<&std::path::Path>,
    #[cfg(not(feature = "std"))] base_dir: Option<()>,
) -> Result<OfflineStemsRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    compiled_entry::collect_offline_stems_single_pass(
        source,
        lens,
        sample_bank,
        OfflineStemsStreamSpec {
            defaults,
            request,
            track_ids,
            stem_mode: StemRenderMode::PostBusIsolated,
            base_dir,
        },
        None,
    )
}

/// Checked variant of [`render_offline_audio_window`] enforcing server duration and sample-rate
/// bounds whenever `is_server_plugin_sandbox_active` is `true`.
///
/// # Errors
///
/// Returns a descriptive error string when the server sandbox is active and the explicit or
/// derived render window exceeds [`MAX_SERVER_OFFLINE_RENDER_DURATION_SECS`] or
/// [`MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ`].
pub fn try_render_offline_audio_window<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: OfflineRenderRequest,
) -> Result<OfflineAudioRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    try_render_offline_audio_window_impl(source, lens, sample_bank, defaults, request, true, None)
}

/// Checked variant of [`render_offline_audio_pcm_window`] that skips WAV and SHA-256 encoding.
///
/// Use when callers only consume planar stereo `left`/`right` buffers (FLAC, mastered WAV with
/// dither/normalization, or video muxing).
///
/// # Errors
///
/// Returns a descriptive error string when the server sandbox rejects the resolved window or
/// sample rate.
pub fn try_render_offline_audio_pcm_window<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: OfflineRenderRequest,
) -> Result<OfflineAudioRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    try_render_offline_audio_window_impl(source, lens, sample_bank, defaults, request, false, None)
}

pub(super) fn try_render_offline_audio_window_impl<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: OfflineRenderRequest,
    encode_wav: bool,
    precompiled: Option<crate::types::CompileResult>,
) -> Result<OfflineAudioRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    if is_server_plugin_sandbox_active() {
        if let Some(sr) = request.sample_rate
            && !(MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ..=MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ)
                .contains(&sr)
        {
            return Err(format!(
                "Sample rate {sr} Hz exceeds maximum allowed server limit ({MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ}..={MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ} Hz)"
            ));
        }
        if let Some(raw_dur) = request.duration_seconds {
            let _checked = validate_server_duration_secs_leaf(f64::from(raw_dur))?;
        }
    }
    let provided_samples: Vec<(String, SampleBuffer)> = sample_bank
        .into_iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let compiled = precompiled.unwrap_or_else(|| {
        let sample_keys: Vec<String> = provided_samples.iter().map(|(k, _)| k.clone()).collect();
        compile_for_offline_render(source, &sample_keys, None)
    });
    ensure_compiled_without_errors(&compiled)?;
    let spec = resolve_offline_window_spec(lens, defaults, &request, compiled.graph.as_ref())?;
    Ok(render_offline_audio_window_inner(
        source,
        lens,
        &provided_samples,
        compiled.graph,
        request,
        spec,
        encode_wav,
    ))
}

/// Renders offline audio into planar stereo PCM without intermediate WAV encoding or SHA-256
/// hashing (`wav_bytes` is returned empty).
#[must_use]
pub fn render_offline_audio_pcm_window<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: OfflineRenderRequest,
) -> OfflineAudioRenderPayload
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    let fallback_sr = request
        .sample_rate
        .unwrap_or(defaults.sample_rate as u32)
        .clamp(
            MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ,
            MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ,
        );
    let fallback_bits = request.bit_depth.unwrap_or(DEFAULT_OFFLINE_BIT_DEPTH);
    let fallback_track = request.track_id.clone();
    match try_render_offline_audio_pcm_window(source, lens, sample_bank, defaults, request) {
        Ok(payload) => payload,
        Err(err) => {
            tracing::warn!(error = %err, "Rejected offline PCM render window in server sandbox");
            OfflineAudioRenderPayload {
                wav_bytes: Vec::new(),
                left: Vec::new(),
                right: Vec::new(),
                sample_rate: fallback_sr,
                bit_depth: fallback_bits,
                duration_seconds: 0.0,
                track_id: fallback_track,
            }
        }
    }
}

/// Renders offline audio from `source` and `sample_bank` as described by `request`.
///
/// Renders the full master mix or an isolated stem, optionally bounded to
/// `[start_beat, end_beat]` or a `#section`. When `is_server_plugin_sandbox_active` is `true`,
/// requests exceeding [`MAX_SERVER_OFFLINE_RENDER_DURATION_SECS`] or
/// [`MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ`] return an empty 0-frame payload without allocating PCM.
#[must_use]
pub fn render_offline_audio_window<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: OfflineRenderRequest,
) -> OfflineAudioRenderPayload
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    let fallback_sr = request
        .sample_rate
        .unwrap_or(defaults.sample_rate as u32)
        .clamp(
            MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ,
            MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ,
        );
    let fallback_bits = request.bit_depth.unwrap_or(DEFAULT_OFFLINE_BIT_DEPTH);
    let fallback_track = request.track_id.clone();
    match try_render_offline_audio_window(source, lens, sample_bank, defaults, request) {
        Ok(payload) => payload,
        Err(err) => {
            tracing::warn!(error = %err, "Rejected offline audio render window in server sandbox");
            OfflineAudioRenderPayload {
                wav_bytes: Vec::new(),
                left: Vec::new(),
                right: Vec::new(),
                sample_rate: fallback_sr,
                bit_depth: fallback_bits,
                duration_seconds: 0.0,
                track_id: fallback_track,
            }
        }
    }
}

fn render_offline_audio_window_inner(
    source: &str,
    lens: &TonaDocumentLens,
    provided_samples: &[(String, SampleBuffer)],
    compiled_graph: Option<CompiledGraph>,
    request: OfflineRenderRequest,
    spec: ResolvedOfflineWindowSpec,
    encode_wav: bool,
) -> OfflineAudioRenderPayload {
    let (
        effective_bpm,
        resolved_start_beat,
        dur,
        render_beats,
        resolved_sr,
        resolved_bits,
        wav_format,
    ) = spec;
    let track_id = request.track_id;

    let populate_samples = |rt: &mut crate::runtime::AudioRuntime| {
        for (k, v) in provided_samples {
            crate::evaluator::bounce::insert_sample_with_aliases(
                &mut |alias, buf| {
                    rt.sample_bank.insert(alias, buf);
                },
                k,
                v,
            );
        }
    };

    let render_master = |graph_opt: Option<CompiledGraph>| {
        let mut master_runtime = crate::runtime::AudioRuntime::new(resolved_sr as f32);
        master_runtime.bpm = effective_bpm;
        populate_samples(&mut master_runtime);
        if let Some(graph) = graph_opt {
            crate::runtime::mixer_ext::load_graph_with_source_mix_extensions(
                &mut master_runtime,
                graph,
                source,
                false,
            );
        }
        prepare_offline_runtime_window(&mut master_runtime, resolved_start_beat, render_beats);
        master_runtime.render_offline(dur)
    };

    let (mut left, mut right) = if let Some(ref target) = track_id {
        let clean = target.trim_start_matches('#').trim_start_matches(':');
        if clean.eq_ignore_ascii_case("master") || clean.eq_ignore_ascii_case("out") {
            render_master(compiled_graph)
        } else {
            let lane_id = crate::lens::normalize_track_stem_key(clean);
            let stem_idents: Vec<String> = lens
                .instruments
                .iter()
                .filter(|i| {
                    i.instrument_id.eq_ignore_ascii_case(clean)
                        || i.instrument_id.eq_ignore_ascii_case(&lane_id)
                })
                .map(|i| i.instrument_id.to_ascii_lowercase())
                .collect();
            let mut target_runtime = crate::runtime::AudioRuntime::new(resolved_sr as f32);
            target_runtime.bpm = effective_bpm;
            populate_samples(&mut target_runtime);
            if let Some(mut target_graph) = compiled_graph {
                crate::runtime::mixer_ext::annotate_graph_with_source_mix_extensions(
                    &mut target_graph,
                    source,
                );
                let _mix_ext = crate::runtime::mixer_ext::prepare_compiled_graph_mix_extensions(
                    &mut target_graph,
                );
                crate::evaluator::bounce::isolate_stem_target_in_graph(
                    &mut target_graph,
                    clean,
                    &stem_idents,
                );
                target_runtime.load_graph(target_graph, false);
            }
            prepare_offline_runtime_window(&mut target_runtime, resolved_start_beat, render_beats);
            target_runtime.render_offline(dur)
        }
    } else {
        render_master(compiled_graph)
    };

    let frame_count = left.len().min(right.len());
    left.truncate(frame_count);
    right.truncate(frame_count);

    let wav_bytes = if encode_wav {
        encode_stereo_wav_bytes_raw(&left, &right, resolved_sr, wav_format)
    } else {
        Vec::new()
    };

    OfflineAudioRenderPayload {
        wav_bytes,
        left,
        right,
        sample_rate: resolved_sr,
        bit_depth: resolved_bits,
        duration_seconds: f64::from(dur),
        track_id,
    }
}

/// Renders offline audio of the studio document as described by `request`, returning a
/// strongly-typed `OfflineAudioRendered` response.
#[cfg(feature = "server")]
pub(crate) fn handle_render_offline_audio(
    state: &StudioInnerState,
    request: OfflineRenderRequest,
) -> StudioBridgeResponse {
    if is_server_plugin_sandbox_active() {
        if let Some(sr) = request.sample_rate
            && !(MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ..=MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ)
                .contains(&sr)
        {
            return StudioBridgeResponse::Error {
                message: format!(
                    "Sample rate {sr} Hz exceeds maximum allowed server limit ({MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ}..={MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ} Hz)"
                ),
            };
        }
        if let Some(raw_dur) = request.duration_seconds
            && let Err(message) = validate_server_duration_secs_leaf(f64::from(raw_dur))
        {
            return StudioBridgeResponse::Error { message };
        }
    }

    let recomposed = recompose_workspace_source_for_export(&state.source, &state.workspace_files);
    let effective_lens = if recomposed == state.source {
        state.lens.clone()
    } else {
        crate::lens::extract_document_lens(&recomposed)
    };
    let defaults = OfflineRenderDefaults {
        sample_rate: state.runtime.sample_rate,
        bpm: state.runtime.bpm,
    };
    let provided_samples: Vec<(String, SampleBuffer)> = state
        .runtime
        .sample_bank
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let compiled = crate::ffi::compile_studio_source(state, &recomposed);
    if let Err(message) = ensure_compiled_without_errors(&compiled) {
        return StudioBridgeResponse::Error { message };
    }
    let resolved_graph = compiled.graph;

    let spec = match resolve_offline_window_spec(
        &effective_lens,
        defaults,
        &request,
        resolved_graph.as_ref(),
    ) {
        Ok(valid) => valid,
        Err(message) => return StudioBridgeResponse::Error { message },
    };

    let payload = render_offline_audio_window_inner(
        &recomposed,
        &effective_lens,
        &provided_samples,
        resolved_graph,
        request,
        spec,
        true,
    );
    StudioBridgeResponse::OfflineAudioRendered {
        wav_bytes: payload.wav_bytes,
        left: payload.left,
        right: payload.right,
        sample_rate: payload.sample_rate,
        bit_depth: payload.bit_depth,
        duration_seconds: payload.duration_seconds,
        track_id: payload.track_id,
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;

    use super::*;

    #[cfg(feature = "server")]
    fn new_test_studio() -> (tempfile::TempDir, crate::ffi::TonaNativeStudioInstance) {
        let dir = tempfile::tempdir().expect("tempdir");
        let inst = crate::ffi::TonaNativeStudioInstance::new(44_100.0, dir.path().to_path_buf())
            .expect("studio instance");
        (dir, inst)
    }

    #[cfg(feature = "server")]
    fn assert_als_import_err(als_xml: Option<String>, als_bytes: Option<Vec<u8>>) {
        let (_dir, instance) = new_test_studio();
        let resp = instance
            .execute_command(crate::ffi::StudioBridgeRequest::ImportAlsXml { als_xml, als_bytes });
        let StudioBridgeResponse::Error { message } = resp else {
            panic!("Expected Error response, got: {resp:?}");
        };
        assert!(
            message.contains("Failed to parse Ableton Live Set"),
            "Message was: {message}"
        );
    }

    #[test]
    fn test_sanitize_track_identifier() {
        assert_eq!(sanitize_track_identifier("lead"), "lead");
        assert_eq!(sanitize_track_identifier("intro"), "trk_intro");
        assert_eq!(sanitize_track_identifier("drop"), "trk_drop");
        assert_eq!(sanitize_track_identifier("12_drums"), "trk_12_drums");
        assert_eq!(sanitize_track_identifier("Synth Lead 1"), "synth_lead_1");
        assert_eq!(sanitize_track_identifier(""), "inst");
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_generates_valid_source() {
        let als_xml = "<Ableton><LiveSet><Tracks><MidiTrack><Name><EffectiveName Value=\"Lead\" /></Name></MidiTrack></Tracks></LiveSet></Ableton>".to_string();
        let sample_source =
            parse_ableton_als_to_source(Some(als_xml), None).expect("ALS XML must parse");
        let validation =
            crate::ffi_workspace_ext::validate_ui_intent_candidate_source(&sample_source);
        assert!(
            validation.is_ok(),
            "Validation failed: {:?}\nSource:\n{sample_source}",
            validation.err()
        );
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_corrupt_fails_with_error() {
        assert_als_import_err(None, Some(alloc::vec![0x1f, 0x8b, 0x00, 0x12, 0x34]));
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_empty_tracks_fails_with_error() {
        let empty_als =
            r#"<?xml version="1.0"?><Ableton><LiveSet><Tracks></Tracks></LiveSet></Ableton>"#;
        assert_als_import_err(Some(empty_als.to_string()), None);
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_als_import_effective_name_tracks() {
        let (_dir, instance) = new_test_studio();
        let als_xml = r#"<?xml version="1.0"?><Ableton><LiveSet><Tracks><MidiTrack><Name><EffectiveName Value="ImportedSynth"/></Name></MidiTrack></Tracks></LiveSet></Ableton>"#;
        let resp = instance.execute_command(crate::ffi::StudioBridgeRequest::ImportAlsXml {
            als_xml: Some(als_xml.to_string()),
            als_bytes: None,
        });
        let StudioBridgeResponse::DocumentUpdated { code, .. } = resp else {
            panic!("Expected DocumentUpdated, got: {resp:?}");
        };
        assert!(
            code.contains("importedsynth = PolySynth"),
            "Code was: {code}"
        );
    }

    #[test]
    fn test_render_offline_audio_window_section_and_beat_range() {
        let src = r#"bpm: 120
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.6, gain: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, gain: 0.25)

kick > master
lead > master

#intro 2bars {
    kick [x _ x _ x _ x _].vel(0.5)
}

#drop 2bars {
    kick [x x x x x x x x].vel(0.5)
    lead [C3 Eb3 G3 Bb3 C4 Bb3 G3 Eb3].vel(0.5)
}
"#;
        let lens = crate::lens::extract_document_lens(src);
        let sample_bank = alloc::collections::BTreeMap::new();
        let drop_lead = render_offline_audio_window(
            src,
            &lens,
            &sample_bank,
            OfflineRenderDefaults {
                sample_rate: 44_100.0,
                bpm: 120.0,
            },
            OfflineRenderRequest {
                track_id: Some(String::from("lead")),
                bit_depth: Some(16),
                sample_rate: Some(22_050),
                section_name: Some(String::from("drop")),
                ..OfflineRenderRequest::default()
            },
        );
        assert_eq!(drop_lead.sample_rate, 22_050);
        assert_eq!(drop_lead.left.len(), 22_050 * 4);
        let peak = drop_lead
            .left
            .iter()
            .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
        assert!(
            peak > 0.01,
            "Expected non-silent #drop lead stem, peak={peak}"
        );
    }

    #[test]
    fn test_try_render_offline_audio_rejects_script_with_compile_errors() {
        let broken_src = "\
bpm: 124
chords = PolySynth(waveform: #tine)
#loop 4bars {
    chords [<A3 C4 E4> _ _ _  _ _ _ _  <G3 B3 D4> _ _ _  _ _ _ _]
}
song { #loop }
";
        let lens = crate::lens::extract_document_lens(broken_src);
        let sample_bank = alloc::collections::BTreeMap::new();
        let err = try_render_offline_audio_window(
            broken_src,
            &lens,
            &sample_bank,
            OfflineRenderDefaults {
                sample_rate: 48_000.0,
                bpm: 124.0,
            },
            OfflineRenderRequest::default(),
        )
        .expect_err("script with ProgressionLoopsInSection must fail offline audio export loudly");
        assert!(
            err.contains("ProgressionLoopsInSection"),
            "Expected diagnostic details in error, got: {err}"
        );
    }
}
