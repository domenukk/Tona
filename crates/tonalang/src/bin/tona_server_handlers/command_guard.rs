//! Server-side `StudioBridgeRequest` sanitization, SSRF/hardware/cross-tenant isolation,
//! and offline audio/video/stems export `DoS` duration & sample-rate guards (`ML.89`, `M41.6`).

use tonalang::{
    agent_tools::sanitize_http_client_agent_endpoint,
    ffi::{StudioBridgeRequest, StudioBridgeResponse},
    ffi_offline_render::{MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ, MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ},
    ffi_studio_state::{ExportFlacAudioInput, ExportStemsZipInput, StudioDomainEvent},
    server_hardening::{
        STATUS_FORBIDDEN, ServerSessionSlot, validate_server_render_duration_secs,
        with_server_plugin_sandbox,
    },
};

use super::CustomAgentEndpointPolicy;

const STATUS_BAD_REQUEST: u16 = 400;
const MAX_SERVER_STEP_AUDIO_FRAMES: usize = 48_000 * 10;
const MIN_SERVER_BPM_FOR_DERIVED_CHECK: f64 = 20.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const SERVER_RENDER_LIMIT_MARKER: &str = "exceeds maximum allowed server limit";
const INVALID_RENDER_PREFIX: &str = "Invalid render ";

fn validate_server_sample_rate_opt(sample_rate: Option<u32>) -> Result<(), (u16, String)> {
    if let Some(sr) = sample_rate
        && !(MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ..=MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ).contains(&sr)
    {
        return Err((
            STATUS_BAD_REQUEST,
            format!(
                "Sample rate {sr} Hz exceeds maximum allowed server limit ({MIN_OFFLINE_RENDER_SAMPLE_RATE_HZ}..={MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ} Hz)"
            ),
        ));
    }
    Ok(())
}

fn validate_beat_window_bounds(
    start_beat: Option<f64>,
    end_beat: Option<f64>,
) -> Result<(), (u16, String)> {
    if let Some(sb) = start_beat
        && (!sb.is_finite() || sb < 0.0)
    {
        return Err((
            STATUS_BAD_REQUEST,
            String::from("Invalid render start_beat: must be a non-negative finite number"),
        ));
    }
    if let Some(eb) = end_beat
        && !eb.is_finite()
    {
        return Err((
            STATUS_BAD_REQUEST,
            String::from("Invalid render end_beat: must be a finite number"),
        ));
    }
    if let (Some(sb), Some(eb)) = (start_beat, end_beat)
        && eb <= sb
    {
        return Err((
            STATUS_BAD_REQUEST,
            String::from(
                "Invalid render beat window: end_beat must be strictly greater than start_beat",
            ),
        ));
    }
    Ok(())
}

fn validate_export_window_args(
    duration_seconds: Option<f32>,
    sample_rate: Option<u32>,
    start_beat: Option<f64>,
    end_beat: Option<f64>,
    effective_bpm: f64,
) -> Result<(), (u16, String)> {
    validate_server_sample_rate_opt(sample_rate)?;
    validate_beat_window_bounds(start_beat, end_beat)?;
    if let Some(dur) = duration_seconds {
        let _valid = validate_server_render_duration_secs(f64::from(dur))
            .map_err(|err| (STATUS_BAD_REQUEST, err))?;
    } else if let Some(eb) = end_beat {
        let sb = start_beat.unwrap_or(0.0).max(0.0);
        if eb > sb {
            let derived_secs = (eb - sb)
                * (SECONDS_PER_MINUTE / effective_bpm.max(MIN_SERVER_BPM_FOR_DERIVED_CHECK));
            let _valid = validate_server_render_duration_secs(derived_secs)
                .map_err(|err| (STATUS_BAD_REQUEST, err))?;
        }
    }
    Ok(())
}

fn resolve_active_session_source_and_fallback_beats(
    slot: &ServerSessionSlot,
    code_override: Option<&str>,
) -> (String, f64, f64) {
    if let Some(src) = code_override.map(str::trim).filter(|s| !s.is_empty()) {
        let lens = tonalang::lens::extract_document_lens(src);
        let bpm = if lens.bpm.is_finite() && lens.bpm > 0.0 {
            lens.bpm.max(MIN_SERVER_BPM_FOR_DERIVED_CHECK)
        } else {
            120.0
        };
        return (src.to_string(), bpm, 0.0);
    }
    if let StudioBridgeResponse::DocumentUpdated {
        code,
        lens,
        telemetry,
        ..
    } = slot
        .studio_instance
        .execute_command(StudioBridgeRequest::GetStudioState)
        && !code.trim().is_empty()
    {
        let bpm = if lens.bpm.is_finite() && lens.bpm > 0.0 {
            lens.bpm.max(MIN_SERVER_BPM_FOR_DERIVED_CHECK)
        } else if telemetry.bpm.is_finite() && telemetry.bpm > 0.0 {
            telemetry.bpm.max(MIN_SERVER_BPM_FOR_DERIVED_CHECK)
        } else {
            120.0
        };
        let loop_beats =
            if telemetry.loop_length_beats.is_finite() && telemetry.loop_length_beats > 0.0 {
                telemetry.loop_length_beats
            } else {
                0.0
            };
        return (code, bpm, loop_beats);
    }
    let ws = slot.tool_session.workspace();
    if let Some(main_src) = ws.files.get("main.tona") {
        let lens = tonalang::lens::extract_document_lens(main_src);
        let bpm = if lens.bpm.is_finite() && lens.bpm > 0.0 {
            lens.bpm.max(MIN_SERVER_BPM_FOR_DERIVED_CHECK)
        } else {
            120.0
        };
        return (main_src.clone(), bpm, 0.0);
    }
    (String::new(), 120.0, 0.0)
}

fn resolve_effective_bpm_for_source(slot: &ServerSessionSlot, code_override: Option<&str>) -> f64 {
    resolve_active_session_source_and_fallback_beats(slot, code_override).1
}

fn resolve_server_video_export_duration_secs(
    slot: &ServerSessionSlot,
    start_beat: Option<f64>,
    end_beat: Option<f64>,
    section_name: Option<&str>,
) -> f64 {
    let (source, fallback_bpm, fallback_loop_beats) =
        resolve_active_session_source_and_fallback_beats(slot, None);
    let compiled = with_server_plugin_sandbox(|| {
        tonalang::compile_with_base_dir(&source, &slot.session_studio_dir)
    });
    if let Some(ref graph) = compiled.graph {
        let (_start, dur_secs) = tonalang::ffi_video::resolve_scoped_video_export_window(
            &source,
            graph,
            None,
            start_beat,
            end_beat,
            section_name,
        );
        return dur_secs;
    }
    let lens = tonalang::lens::extract_document_lens(&source);
    let sec_per_beat = SECONDS_PER_MINUTE / fallback_bpm;
    if let Some(sec_query) = section_name
        .map(|s| s.trim().trim_start_matches('#'))
        .filter(|s| !s.is_empty())
        && let Some(sec) = lens.sections.iter().find(|s| {
            s.name
                .trim_start_matches('#')
                .eq_ignore_ascii_case(sec_query)
        })
    {
        return sec.duration_beats.max(0.05) * sec_per_beat;
    }
    let sb = start_beat
        .filter(|b| b.is_finite() && *b >= 0.0)
        .unwrap_or(0.0);
    if let Some(eb) = end_beat.filter(|b| b.is_finite() && *b > sb) {
        return (eb - sb) * sec_per_beat;
    }
    let lens_end = lens
        .sections
        .iter()
        .map(|s| s.start_beat.max(0.0) + s.duration_beats.max(0.0))
        .fold(0.0_f64, f64::max);
    let total_beats = fallback_loop_beats.max(lens_end).max(16.0);
    (total_beats - sb).max(0.05) * sec_per_beat
}

fn validate_flac_or_mastered_input(
    slot: &ServerSessionSlot,
    input: &ExportFlacAudioInput,
) -> Result<(), (u16, String)> {
    let src_override = input.code.as_deref().or(input.source.as_deref());
    let bpm = resolve_effective_bpm_for_source(slot, src_override);
    validate_export_window_args(
        input.duration_seconds,
        input.sample_rate,
        input.start_beat,
        input.end_beat,
        bpm,
    )
}

fn validate_stems_zip_input(
    slot: &ServerSessionSlot,
    input: &ExportStemsZipInput,
) -> Result<(), (u16, String)> {
    let src_override = input.code.as_deref().or(input.source.as_deref());
    let bpm = resolve_effective_bpm_for_source(slot, src_override);
    validate_export_window_args(
        input.duration_seconds,
        input.sample_rate,
        input.start_beat,
        input.end_beat,
        bpm,
    )
}

/// Validates and sanitizes an incoming [`StudioBridgeRequest`] on `tona-server` before execution.
///
/// # Errors
///
/// Returns `(http_status, message)` when hardware commands, cross-session tampering, SSRF URLs,
/// or excessive offline render/export parameters are detected.
pub fn sanitize_server_bridge_command(
    cmd: &mut StudioBridgeRequest,
    slot: &ServerSessionSlot,
    endpoint_policy: CustomAgentEndpointPolicy,
) -> Result<(), (u16, String)> {
    if cmd.is_host_hardware_command() {
        return Err((
            STATUS_FORBIDDEN,
            String::from("Host audio hardware commands are disabled on tona-server"),
        ));
    }
    if let Err(cross_err) = cmd.enforce_server_session_isolation(&slot.session_id) {
        return Err((STATUS_FORBIDDEN, cross_err));
    }
    match cmd {
        StudioBridgeRequest::RunCoProducerAgent { endpoint_url, .. } => {
            let allow_remote = endpoint_policy == CustomAgentEndpointPolicy::AllowRemote;
            let sanitized =
                sanitize_http_client_agent_endpoint(endpoint_url.as_deref(), allow_remote)
                    .map_err(|err| (STATUS_BAD_REQUEST, err))?;
            *endpoint_url = sanitized;
        }
        StudioBridgeRequest::RenderOfflineAudio {
            duration_seconds,
            sample_rate,
            start_beat,
            end_beat,
            ..
        } => {
            let bpm = resolve_effective_bpm_for_source(slot, None);
            validate_export_window_args(
                *duration_seconds,
                *sample_rate,
                *start_beat,
                *end_beat,
                bpm,
            )?;
        }
        StudioBridgeRequest::ExportVideo {
            duration_seconds,
            start_beat,
            end_beat,
            section_name,
            ..
        } => {
            validate_beat_window_bounds(*start_beat, *end_beat)?;
            if let Some(dur) = duration_seconds {
                let _valid = validate_server_render_duration_secs(*dur)
                    .map_err(|err| (STATUS_BAD_REQUEST, err))?;
            } else {
                let derived_secs = resolve_server_video_export_duration_secs(
                    slot,
                    *start_beat,
                    *end_beat,
                    section_name.as_deref(),
                );
                let _valid = validate_server_render_duration_secs(derived_secs)
                    .map_err(|err| (STATUS_BAD_REQUEST, err))?;
            }
        }
        StudioBridgeRequest::ExportFlacAudio(input)
        | StudioBridgeRequest::RenderMasteredOfflineAudio(input) => {
            validate_flac_or_mastered_input(slot, input)?;
        }
        StudioBridgeRequest::ExportStemsZip(input) => {
            validate_stems_zip_input(slot, input)?;
        }
        StudioBridgeRequest::GetMipmapWaveformPyramid {
            duration_beats: Some(beats),
            ..
        } => {
            if !beats.is_finite() || *beats <= 0.0 {
                return Err((
                    STATUS_BAD_REQUEST,
                    String::from("Invalid duration_beats: must be finite and > 0"),
                ));
            }
            let bpm = resolve_effective_bpm_for_source(slot, None);
            let secs = *beats * (SECONDS_PER_MINUTE / bpm.max(MIN_SERVER_BPM_FOR_DERIVED_CHECK));
            let _valid = validate_server_render_duration_secs(secs)
                .map_err(|err| (STATUS_BAD_REQUEST, err))?;
        }
        StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames }
            if *frames > MAX_SERVER_STEP_AUDIO_FRAMES =>
        {
            return Err((
                STATUS_BAD_REQUEST,
                format!(
                    "Requested audio step frames {frames} exceeds maximum allowed server limit of {MAX_SERVER_STEP_AUDIO_FRAMES}"
                ),
            ));
        }
        StudioBridgeRequest::DispatchStudioEvent { event } => match event {
            StudioDomainEvent::ExportFlacAudio(input) => {
                validate_flac_or_mastered_input(slot, input)?;
            }
            StudioDomainEvent::ExportStemsZip(input) => {
                validate_stems_zip_input(slot, input)?;
            }
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

/// Returns `true` when `cmd` is a read-only inspection or offline export command that does not
/// mutate the session's `.tona` workspace files.
#[must_use]
pub const fn is_read_only_bridge_command(cmd: &StudioBridgeRequest) -> bool {
    matches!(
        cmd,
        StudioBridgeRequest::GetStudioState
            | StudioBridgeRequest::GetLens
            | StudioBridgeRequest::GetWorkspaceLens
            | StudioBridgeRequest::GetTouchCompletions { .. }
            | StudioBridgeRequest::GetModuleCatalog
            | StudioBridgeRequest::RenderOfflineAudio { .. }
            | StudioBridgeRequest::RenderMasteredOfflineAudio(_)
            | StudioBridgeRequest::ExportFlacAudio(_)
            | StudioBridgeRequest::ExportStemsZip(_)
            | StudioBridgeRequest::ExportVideo { .. }
            | StudioBridgeRequest::ExportSeekableTonaBundleV3 { .. }
            | StudioBridgeRequest::ExportMidiSmf { .. }
            | StudioBridgeRequest::ExportAbletonAls { .. }
            | StudioBridgeRequest::GetHoverInfo(_)
            | StudioBridgeRequest::GetDefinitionSpan(_)
            | StudioBridgeRequest::RebaseClientPendingEdits(_)
            | StudioBridgeRequest::GetTonaRackPatch { .. }
            | StudioBridgeRequest::GetLinkStatus
            | StudioBridgeRequest::DispatchStudioEvent {
                event: StudioDomainEvent::ExportFlacAudio(_)
                    | StudioDomainEvent::ExportStemsZip(_)
                    | StudioDomainEvent::GetHoverInfo(_)
                    | StudioDomainEvent::GetDefinitionSpan(_)
                    | StudioDomainEvent::RebaseClientPendingEdits(_)
                    | StudioDomainEvent::UnrecognizedEvent
            }
    )
}

/// Returns `true` when an error message originated from a server render/export `DoS` guard.
#[must_use]
pub fn is_server_render_guard_rejection(message: &str) -> bool {
    message.contains(SERVER_RENDER_LIMIT_MARKER) || message.starts_with(INVALID_RENDER_PREFIX)
}
