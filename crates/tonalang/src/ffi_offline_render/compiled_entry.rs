//! Host-resolved offline render entry points accepting a pre-compiled [`CompileResult`].
//!
//! Callers with active [`crate::capabilities::MissingPolicy`] or embedded `frozen/*.flac` stems
//! (Native FFI, `tona-studio-native`, and `tona-studio-wasm`) compile once through their canonical
//! `resolve_host_requirements` wrapper and pass the resolved [`CompileResult`] here so offline
//! WAV, FLAC, and stems exports stay 100% consistent with live playback (`SPEC.md` §21.2).

use alloc::{string::String, vec::Vec};

use super::{
    OfflineAudioRenderPayload, OfflineRenderDefaults, OfflineRenderRequest, OfflineStemChunk,
    OfflineStemsRenderMeta, OfflineStemsRenderPayload, OfflineStemsStreamSpec,
    try_render_offline_audio_window_impl, try_stream_offline_stems_single_pass_impl,
};
use crate::{lens::TonaDocumentLens, runtime::SampleBuffer, types::CompileResult};

/// Streams master stereo PCM and requested track stems using a caller-resolved [`CompileResult`].
///
/// # Errors
/// Returns an error string if `compiled` contains error diagnostics, server sandbox bounds fail,
/// rendering fails, or `on_chunk` returns `Err`.
pub fn try_stream_offline_stems_single_pass_compiled<'a, I, F>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    stream: OfflineStemsStreamSpec<'_>,
    compiled: CompileResult,
    on_chunk: F,
) -> Result<OfflineStemsRenderMeta, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
    F: FnMut(OfflineStemChunk<'_>) -> Result<(), String>,
{
    try_stream_offline_stems_single_pass_impl(
        source,
        lens,
        sample_bank,
        stream,
        Some(compiled),
        on_chunk,
    )
}

pub(super) fn collect_offline_stems_single_pass<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    stream: OfflineStemsStreamSpec<'_>,
    precompiled: Option<CompileResult>,
) -> Result<OfflineStemsRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    let mut master_left = Vec::new();
    let mut master_right = Vec::new();
    let mut stems = Vec::with_capacity(stream.track_ids.len());
    let meta = try_stream_offline_stems_single_pass_impl(
        source,
        lens,
        sample_bank,
        stream,
        precompiled,
        |chunk| {
            match chunk {
                OfflineStemChunk::Master { left, right, .. } => {
                    master_left = left;
                    master_right = right;
                }
                OfflineStemChunk::Track {
                    track_id,
                    left,
                    right,
                    ..
                } => {
                    stems.push((String::from(track_id), left, right));
                }
            }
            Ok(())
        },
    )?;
    Ok(OfflineStemsRenderPayload {
        sample_rate: meta.sample_rate,
        bit_depth: meta.bit_depth,
        duration_seconds: meta.duration_seconds,
        master_left,
        master_right,
        stems,
    })
}

/// Renders master stereo PCM and all requested `track_ids` stems using a caller-resolved
/// [`CompileResult`].
///
/// # Errors
/// Returns an error string if `compiled` contains error diagnostics, server sandbox bounds fail,
/// or single-pass rendering fails.
pub fn try_render_offline_stems_single_pass_compiled<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    stream: OfflineStemsStreamSpec<'_>,
    compiled: CompileResult,
) -> Result<OfflineStemsRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    collect_offline_stems_single_pass(source, lens, sample_bank, stream, Some(compiled))
}

/// Renders offline WAV + planar stereo PCM using a caller-resolved [`CompileResult`].
///
/// # Errors
/// Returns an error string if `compiled` contains error diagnostics or server sandbox bounds fail.
pub fn try_render_offline_audio_window_compiled<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: OfflineRenderRequest,
    compiled: CompileResult,
) -> Result<OfflineAudioRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    try_render_offline_audio_window_impl(
        source,
        lens,
        sample_bank,
        defaults,
        request,
        true,
        Some(compiled),
    )
}

/// Renders offline planar stereo PCM (skipping WAV encoding) using a caller-resolved
/// [`CompileResult`].
///
/// # Errors
/// Returns an error string if `compiled` contains error diagnostics or server sandbox bounds fail.
pub fn try_render_offline_audio_pcm_window_compiled<'a, I>(
    source: &str,
    lens: &TonaDocumentLens,
    sample_bank: I,
    defaults: OfflineRenderDefaults,
    request: OfflineRenderRequest,
    compiled: CompileResult,
) -> Result<OfflineAudioRenderPayload, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    try_render_offline_audio_window_impl(
        source,
        lens,
        sample_bank,
        defaults,
        request,
        false,
        Some(compiled),
    )
}
