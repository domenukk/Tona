//! Take recording (SPEC §13.2 / §14): punch-in bookkeeping, explicit captured input PCM buffering,
//! CAS + alias WAV persistence, and the recorded clip row for every armed track.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use audio_engine::{
    dsp::waveform_pyramid::comp_takes_with_equal_power_crossfade,
    engine::input_capture::{SAMPLES_CAS_PREFIX, WavEncodingFormat, encode_wav_bytes},
};
use serde::{Deserialize, Serialize};

use super::write_wav_to_cas_and_alias;
use crate::{
    ffi::{
        PendingTakeState, StudioBridgeRequest, StudioBridgeResponse, StudioInnerState,
        TonaNativeStudioInstance,
    },
    ffi_offline_render::decode_wav_bytes_to_sample_buffer,
    ffi_workspace_ext::resolve_script_track_ident,
    lens::{
        extract_document_lens,
        workspace::song_track_overlap::{audio_file_track_row, place_track_row_last_wins},
    },
    runtime::SampleBuffer,
    types::constants::params::DEFAULT_BPM,
};

/// Sentinel `sample_name` used to route little-endian stereo `(f32, f32)` take input PCM chunks
/// through [`StudioBridgeRequest::LoadCustomSampleWav`] without modifying shared FFI wire enums (`M22.1`).
pub const TAKE_INPUT_PCM_SENTINEL: &str = "__take_input_pcm";

/// Milliseconds per second, for take-length conversions.
const MS_PER_SECOND: f64 = 1_000.0;
/// Seconds per minute, for beats-per-second conversions.
const SECONDS_PER_MINUTE: f64 = 60.0;
/// Recorded takes are interleaved stereo.
const TAKE_CHANNELS: u16 = 2;
/// Hex characters of the SHA-256 used as the CAS shard directory (`sha256/<xx>/<hash>.wav`).
const CAS_SHARD_HEX_LEN: usize = 2;

/// Remembers where and when the pending take was punched in on [`StudioInnerState`] and clears
/// any stale captured input PCM frames.
pub(super) fn begin_take(state: &mut StudioInnerState, timestamp_ms: i64) {
    let punch_in_beat = state.runtime.current_beat.max(0.0);
    state.runtime.clear_take_input_pcm();
    state.pending_take = Some(PendingTakeState {
        punch_in_beat,
        punch_in_ms: timestamp_ms,
    });
}

/// Appends captured hardware/client stereo input PCM frames to the active pending take (`M22.1`).
///
/// # Errors
/// Returns an error if no take recording is currently active (`state.pending_take.is_none()`).
pub fn push_take_input_pcm(
    state: &mut StudioInnerState,
    samples: &[(f32, f32)],
) -> Result<usize, String> {
    if state.pending_take.is_none() {
        return Err(String::from(
            "No take is being recorded (missing punch-in state)",
        ));
    }
    state.runtime.push_take_input_pcm(samples);
    Ok(state.runtime.recorded_input_pcm.len())
}

/// Pushes stereo `(left, right)` input PCM samples into an in-progress take on `studio` (`M22.1`).
#[must_use]
pub fn push_take_input_pcm_to_studio(
    studio: &TonaNativeStudioInstance,
    samples: &[(f32, f32)],
) -> StudioBridgeResponse {
    let mut wav_bytes = Vec::with_capacity(samples.len() * 8);
    for &(l, r) in samples {
        wav_bytes.extend_from_slice(&l.to_le_bytes());
        wav_bytes.extend_from_slice(&r.to_le_bytes());
    }
    studio.execute_command(StudioBridgeRequest::LoadCustomSampleWav {
        sample_name: String::from(TAKE_INPUT_PCM_SENTINEL),
        wav_bytes,
    })
}

fn armed_track_idents(state: &StudioInnerState) -> Result<Vec<String>, String> {
    let armed: Vec<String> = state
        .metadata
        .track_mix_states
        .iter()
        .filter(|t| t.armed)
        .map(|t| resolve_script_track_ident(&t.track_id, &state.lens))
        .collect();
    if !armed.is_empty() {
        return Ok(armed);
    }
    state
        .active_track_id
        .as_deref()
        .map(|id| alloc::vec![resolve_script_track_ident(id, &state.lens)])
        .ok_or_else(|| String::from("No armed or active track to record the take into"))
}

fn is_audio_clip_capable_module(module_type: &str) -> bool {
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(module_type);
    matches!(
        canonical.as_str(),
        "AudioIn" | "Audio" | "Sampler" | "Sample" | "Looper" | "Granular" | "FrozenSampler"
    )
}

fn is_header_setting_or_import_line(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return true;
    }
    if trimmed.starts_with("use ")
        || trimmed.starts_with("harmony ")
        || trimmed.starts_with("harmony[")
    {
        return true;
    }
    [
        "bpm:",
        "tempo:",
        "meter:",
        "time_signature:",
        "time_sig:",
        "root:",
        "scale:",
        "mastering:",
        "swing:",
        "groove:",
        "automix:",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
}

fn insert_audio_track_declaration_after_headers(source: &str, track_ident: &str) -> String {
    let decl = format!("{track_ident} = Audio(in: 1)\n");
    let mut byte_offset = 0usize;
    for line in source.split_inclusive('\n') {
        if !is_header_setting_or_import_line(line.trim()) {
            let mut out = String::with_capacity(source.len() + decl.len());
            out.push_str(&source[..byte_offset]);
            out.push_str(&decl);
            out.push_str(&source[byte_offset..]);
            return out;
        }
        byte_offset += line.len();
    }
    if source.is_empty() || source.ends_with('\n') {
        format!("{source}{decl}")
    } else {
        format!("{source}\n{decl}")
    }
}

/// Time-range slice selecting audio from a recorded take during multi-take comping (`M39.4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompTakeSegmentSpec {
    pub take_path: String,
    pub start_beat: f64,
    pub end_beat: f64,
    #[serde(default)]
    pub source_offset_beats: f64,
}

/// Output produced by [`comp_takes_into_song`] (`M39.4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompTakesOutcome {
    pub comp_path: String,
    pub cas_rel_path: String,
    pub sha256_hex: String,
    pub updated_source: String,
    pub total_frames: usize,
    pub sample_rate: u32,
}

fn max_numbered_in_source(source: &str, prefix: &str, suffix: &str) -> usize {
    let mut best = 0usize;
    let mut rest = source;
    while let Some(pos) = rest.find(prefix) {
        let after = &rest[pos + prefix.len()..];
        if let Some(end) = after.find(suffix) {
            let digits = &after[..end];
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                match digits.parse::<usize>() {
                    Ok(n) if n > best => best = n,
                    Ok(_) => {}
                    Err(err) => {
                        tracing::trace!("Ignoring non-usize numbered suffix '{digits}': {err}");
                    }
                }
            }
        }
        rest = after;
    }
    best
}

const NO_EXISTING_REC_ASSETS: usize = 0;

fn next_numbered_rec_asset(
    sample_cas_refs: &BTreeMap<String, String>,
    source: &str,
    ident: &str,
    kind_suffix: &str,
) -> usize {
    let prefix = format!("audio/rec/{ident}_{kind_suffix}");
    let from_refs = sample_cas_refs
        .keys()
        .filter_map(|key| {
            let after_prefix = key.strip_prefix(&prefix)?;
            let num_str = after_prefix.strip_suffix(".wav")?;
            match num_str.parse::<usize>() {
                Ok(n) => Some(n),
                Err(err) => {
                    tracing::trace!(key = %key, error = %err, "Ignoring non-numeric take filename suffix");
                    None
                }
            }
        })
        .max()
        .unwrap_or(NO_EXISTING_REC_ASSETS);
    let from_source = max_numbered_in_source(source, &prefix, ".wav");
    from_refs.max(from_source).saturating_add(1)
}

/// Computes the next monotonically increasing `<N>` for `audio/rec/{ident}_take<N>.wav`.
#[must_use]
fn next_take_number(
    sample_cas_refs: &BTreeMap<String, String>,
    source: &str,
    ident: &str,
) -> usize {
    next_numbered_rec_asset(sample_cas_refs, source, ident, "take")
}

/// Computes the next monotonically increasing `<N>` for `audio/rec/{ident}_comp<N>.wav` (`M39.4`).
#[must_use]
fn next_comp_number(
    sample_cas_refs: &BTreeMap<String, String>,
    source: &str,
    ident: &str,
) -> usize {
    next_numbered_rec_asset(sample_cas_refs, source, ident, "comp")
}

/// Finalizes the pending take without additional latency compensation frames.
///
/// # Errors
/// Returns an error when no take was started, `timestamp_ms` is not after `punch_in_ms`, no track
/// can receive it, the WAV cannot be written, or the updated `song { }` block cannot be produced.
pub(super) fn finalize_take(
    state: &mut StudioInnerState,
    timestamp_ms: i64,
) -> Result<String, String> {
    finalize_take_with_latency_comp(state, timestamp_ms, 0)
}

/// Finalizes the pending take with optional leading round-trip latency compensation (`M22.1`, `M39.4`).
///
/// # Errors
/// Returns an error when no take was started, `timestamp_ms` is not after `punch_in_ms`, no track
/// can receive it, the WAV cannot be written, or the updated `song { }` block cannot be produced.
pub fn finalize_take_with_latency_comp(
    state: &mut StudioInnerState,
    timestamp_ms: i64,
    latency_comp_frames: usize,
) -> Result<String, String> {
    let pending = state
        .pending_take
        .ok_or_else(|| String::from("No take is being recorded (missing punch-in state)"))?;
    let take_seconds = ((timestamp_ms - pending.punch_in_ms) as f64) / MS_PER_SECOND;
    if take_seconds <= 0.0 {
        return Err(format!(
            "Take stopped at {timestamp_ms}ms before it started at {}ms",
            pending.punch_in_ms
        ));
    }
    let armed_tracks = armed_track_idents(state)?;
    state.pending_take = None;

    let source_lens = extract_document_lens(&state.source);
    let bpm = if source_lens.bpm > 0.0 {
        source_lens.bpm
    } else if state.lens.bpm > 0.0 {
        state.lens.bpm
    } else {
        DEFAULT_BPM
    };
    let take_beats = take_seconds * bpm / SECONDS_PER_MINUTE;
    let punch_in_beat = pending.punch_in_beat;

    let sample_rate = state.runtime.sample_rate;
    let frames = ((take_seconds * f64::from(sample_rate)).round() as usize).max(1);
    let captured_input = state.runtime.take_recorded_input_pcm();
    let trim = if captured_input.len() > 1 {
        latency_comp_frames.min(captured_input.len() - 1)
    } else {
        0
    };
    let aligned_input = &captured_input[trim..];
    let total_samples = frames * usize::from(TAKE_CHANNELS);
    let mut pcm = Vec::with_capacity(total_samples);
    for &(l, r) in aligned_input.iter().take(frames) {
        pcm.push(if l.is_finite() { l } else { 0.0 });
        pcm.push(if r.is_finite() { r } else { 0.0 });
    }
    if pcm.len() < total_samples {
        pcm.resize(total_samples, 0.0);
    }

    if state.runtime.current_beat < punch_in_beat + take_beats {
        state.runtime.seek_to_beat(punch_in_beat + take_beats);
    }

    let (wav_bytes, sha256_hex) = encode_wav_bytes(
        &pcm,
        TAKE_CHANNELS,
        sample_rate as u32,
        WavEncodingFormat::Pcm16,
    );
    let cas_rel = format!(
        "{SAMPLES_CAS_PREFIX}/{}/{sha256_hex}.wav",
        &sha256_hex[..CAS_SHARD_HEX_LEN]
    );

    let mut working = state.source.clone();
    for ident in &armed_tracks {
        let take_num = next_take_number(&state.metadata.sample_cas_refs, &working, ident);
        let alias_rel = format!("audio/rec/{ident}_take{take_num}.wav");
        write_wav_to_cas_and_alias(&state.storage_dir, &cas_rel, &alias_rel, &wav_bytes)
            .map_err(|e| format!("Failed to persist take WAV {alias_rel}: {e}"))?;
        state
            .metadata
            .sample_cas_refs
            .insert(alias_rel.clone(), cas_rel.clone());

        let current_lens = extract_document_lens(&working);
        let existing_inst = current_lens
            .instruments
            .iter()
            .find(|i| &i.instrument_id == ident);
        let target_track = match existing_inst {
            None => {
                working = insert_audio_track_declaration_after_headers(&working, ident);
                ident.clone()
            }
            Some(inst) if is_audio_clip_capable_module(&inst.module_type) => ident.clone(),
            Some(_) => {
                let rec_ident = format!("{ident}_rec");
                if !current_lens
                    .instruments
                    .iter()
                    .any(|i| i.instrument_id == rec_ident)
                {
                    working = insert_audio_track_declaration_after_headers(&working, &rec_ident);
                }
                rec_ident
            }
        };
        let row = audio_file_track_row(&target_track, &alias_rel, bpm);
        working = place_track_row_last_wins(
            &working,
            &extract_document_lens(&working),
            row,
            (punch_in_beat, take_beats),
        )?;
    }

    crate::ffi_workspace_ext::sync_arrangement_clips_from_source(
        &mut state.metadata,
        &working,
        &extract_document_lens(&working),
    );
    Ok(working)
}

fn load_take_buffer_from_state(
    state: &StudioInnerState,
    take_path: &str,
) -> Result<SampleBuffer, String> {
    let clean = take_path.trim();
    if let Some(buf) = state.runtime.sample_bank.get(clean) {
        return Ok(buf.clone());
    }
    let lower = clean.to_ascii_lowercase();
    if let Some(buf) = state.runtime.sample_bank.get(&lower) {
        return Ok(buf.clone());
    }
    let candidate_paths = [
        state.storage_dir.join(clean),
        state.metadata.sample_cas_refs.get(clean).map_or_else(
            || state.storage_dir.join(clean),
            |p| state.storage_dir.join(p),
        ),
    ];
    for path in &candidate_paths {
        if path.is_file() {
            let bytes = std::fs::read(path)
                .map_err(|err| format!("Failed reading take WAV '{}': {err}", path.display()))?;
            return decode_wav_bytes_to_sample_buffer(&bytes);
        }
    }
    Err(format!(
        "Take '{clean}' was not found in sample_bank or storage_dir"
    ))
}

fn split_stereo_sample_buffer(buf: &SampleBuffer) -> (Vec<f32>, Vec<f32>) {
    let ch = buf.channels.max(1);
    let frames = buf.data.len() / ch;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for i in 0..frames {
        let base = i * ch;
        let l = buf.data.get(base).copied().unwrap_or(0.0);
        let r = if ch >= 2 {
            buf.data.get(base + 1).copied().unwrap_or(l)
        } else {
            l
        };
        left.push(if l.is_finite() { l } else { 0.0 });
        right.push(if r.is_finite() { r } else { 0.0 });
    }
    (left, right)
}

/// Renders an equal-power crossfaded composite take (`audio/rec/<track>_comp<N>.wav`) from
/// selected time-range slices across `take1`, `take2`, `take3`, ... using
/// [`comp_takes_with_equal_power_crossfade`], persists it to CAS + alias, and wires it into
/// `song { }` (`M39.4`).
///
/// # Errors
/// Returns an error if `segments` is empty, any take cannot be resolved, beat ranges are invalid,
/// disk persistence fails, or `song { }` insertion fails.
pub fn comp_takes_into_song(
    state: &mut StudioInnerState,
    track_id: &str,
    segments: &[CompTakeSegmentSpec],
    crossfade_ms: f32,
) -> Result<CompTakesOutcome, String> {
    if segments.is_empty() {
        return Err(String::from(
            "Multi-take comping requires at least one segment",
        ));
    }
    let ident = resolve_script_track_ident(track_id, &state.lens);
    let source_lens = extract_document_lens(&state.source);
    let bpm = if source_lens.bpm > 0.0 {
        source_lens.bpm
    } else if state.lens.bpm > 0.0 {
        state.lens.bpm
    } else {
        DEFAULT_BPM
    };
    let mut take_indices: BTreeMap<String, usize> = BTreeMap::new();
    let mut left_takes: Vec<Vec<f32>> = Vec::new();
    let mut right_takes: Vec<Vec<f32>> = Vec::new();
    let mut resolved_sr: Option<f32> = None;

    for seg in segments {
        if !seg.start_beat.is_finite()
            || !seg.end_beat.is_finite()
            || seg.end_beat <= seg.start_beat
        {
            return Err(format!(
                "Invalid comp segment beat range: [{}..{}]",
                seg.start_beat, seg.end_beat
            ));
        }
        let key = seg.take_path.trim();
        if !take_indices.contains_key(key) {
            let buf = load_take_buffer_from_state(state, key)?;
            if resolved_sr.is_none() && buf.sample_rate > 0.0 {
                resolved_sr = Some(buf.sample_rate);
            }
            let (l, r) = split_stereo_sample_buffer(&buf);
            let idx = left_takes.len();
            left_takes.push(l);
            right_takes.push(r);
            take_indices.insert(String::from(key), idx);
        }
    }

    let sample_rate = resolved_sr
        .unwrap_or(state.runtime.sample_rate)
        .max(8_000.0);
    let frames_per_beat = f64::from(sample_rate) * SECONDS_PER_MINUTE / bpm;
    let xfade_frames =
        ((crossfade_ms.max(0.0) / (MS_PER_SECOND as f32)) * sample_rate).round() as usize;

    // Sort segments chronologically by `(start_beat, end_beat)` and group contiguous segments for
    // equal-power crossfading while zero-padding inter-segment timeline gaps to sample accuracy.
    let mut sorted_segments: Vec<&CompTakeSegmentSpec> = segments.iter().collect();
    sorted_segments.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then_with(|| a.end_beat.total_cmp(&b.end_beat))
    });

    let comp_start_beat = sorted_segments[0].start_beat.max(0.0);
    let mut cursor_beat = comp_start_beat;
    let mut comp_l: Vec<f32> = Vec::new();
    let mut comp_r: Vec<f32> = Vec::new();
    let mut contiguous_run: Vec<(usize, usize, usize)> = Vec::new();
    let left_refs: Vec<&[f32]> = left_takes.iter().map(Vec::as_slice).collect();
    let right_refs: Vec<&[f32]> = right_takes.iter().map(Vec::as_slice).collect();

    let flush_contiguous_run = |run: &mut Vec<(usize, usize, usize)>,
                                out_l: &mut Vec<f32>,
                                out_r: &mut Vec<f32>| {
        if run.is_empty() {
            return;
        }
        let mut run_l = comp_takes_with_equal_power_crossfade(&left_refs, run, xfade_frames);
        let mut run_r = comp_takes_with_equal_power_crossfade(&right_refs, run, xfade_frames);
        // Apply brief half-cosine edge de-click when transitioning to/from silence gaps.
        let edge_fade = xfade_frames.min(run_l.len().min(run_r.len()) / 4);
        for k in 0..edge_fade {
            let w = 0.5
                * (1.0 - libm::cosf(core::f32::consts::PI * ((k + 1) as f32) / (edge_fade as f32)));
            run_l[k] *= w;
            run_r[k] *= w;
            let tail_l = run_l.len() - 1 - k;
            let tail_r = run_r.len() - 1 - k;
            run_l[tail_l] *= w;
            run_r[tail_r] *= w;
        }
        out_l.extend_from_slice(&run_l);
        out_r.extend_from_slice(&run_r);
        run.clear();
    };

    for seg in sorted_segments {
        let key = seg.take_path.trim();
        let Some(&take_idx) = take_indices.get(key) else {
            return Err(format!("Missing resolved take index for '{key}'"));
        };
        let seg_start = seg.start_beat.max(0.0);
        let seg_end = seg.end_beat.max(seg_start);
        if seg_end <= cursor_beat + 1.0e-6 {
            continue;
        }
        let gap_beats = seg_start - cursor_beat;
        let gap_frames = if gap_beats > 1.0e-6 {
            (gap_beats * frames_per_beat).round() as usize
        } else {
            0
        };
        if gap_frames > 0 {
            flush_contiguous_run(&mut contiguous_run, &mut comp_l, &mut comp_r);
            comp_l.resize(comp_l.len() + gap_frames, 0.0);
            comp_r.resize(comp_r.len() + gap_frames, 0.0);
            cursor_beat = seg_start;
        }
        let overlap_trim_beats = (cursor_beat - seg_start).max(0.0);
        let eff_start_beat = seg_start + overlap_trim_beats;
        let dur_beats = seg_end - eff_start_beat;
        if dur_beats <= 1.0e-6 {
            continue;
        }
        let eff_src_offset = seg.source_offset_beats.max(0.0) + overlap_trim_beats;
        let start_frame = (eff_src_offset * frames_per_beat).round() as usize;
        let len_frames = ((dur_beats * frames_per_beat).round() as usize).max(1);
        contiguous_run.push((
            take_idx,
            start_frame,
            start_frame.saturating_add(len_frames),
        ));
        cursor_beat = seg_end;
    }
    flush_contiguous_run(&mut contiguous_run, &mut comp_l, &mut comp_r);
    let total_beats = (cursor_beat - comp_start_beat).max(0.0);

    let total_frames = comp_l.len().min(comp_r.len());
    if total_frames == 0 {
        return Err(String::from(
            "Equal-power take comping produced zero frames",
        ));
    }
    let mut interleaved = Vec::with_capacity(total_frames * usize::from(TAKE_CHANNELS));
    for i in 0..total_frames {
        interleaved.push(comp_l[i]);
        interleaved.push(comp_r[i]);
    }
    let sr_u32 = sample_rate.round() as u32;
    let (wav_bytes, sha256_hex) = encode_wav_bytes(
        &interleaved,
        TAKE_CHANNELS,
        sr_u32,
        WavEncodingFormat::Pcm16,
    );
    let cas_rel_path = format!(
        "{SAMPLES_CAS_PREFIX}/{}/{sha256_hex}.wav",
        &sha256_hex[..CAS_SHARD_HEX_LEN]
    );
    let mut working = state.source.clone();
    let comp_num = next_comp_number(&state.metadata.sample_cas_refs, &working, &ident);
    let comp_path = format!("audio/rec/{ident}_comp{comp_num}.wav");
    write_wav_to_cas_and_alias(&state.storage_dir, &cas_rel_path, &comp_path, &wav_bytes)
        .map_err(|e| format!("Failed to persist comp WAV {comp_path}: {e}"))?;
    state
        .metadata
        .sample_cas_refs
        .insert(comp_path.clone(), cas_rel_path.clone());
    let decoded_comp = SampleBuffer {
        data: interleaved,
        sample_rate,
        channels: usize::from(TAKE_CHANNELS),
        slices: Vec::new(),
    };
    crate::evaluator::bounce::insert_sample_with_aliases(
        &mut |k, b| {
            state.runtime.sample_bank.insert(k, b);
        },
        &comp_path,
        &decoded_comp,
    );

    let current_lens = extract_document_lens(&working);
    let existing_inst = current_lens
        .instruments
        .iter()
        .find(|i| i.instrument_id == ident);
    let target_track = match existing_inst {
        None => {
            working = insert_audio_track_declaration_after_headers(&working, &ident);
            ident
        }
        Some(inst) if is_audio_clip_capable_module(&inst.module_type) => ident,
        Some(_) => {
            let rec_ident = format!("{ident}_rec");
            if !current_lens
                .instruments
                .iter()
                .any(|i| i.instrument_id == rec_ident)
            {
                working = insert_audio_track_declaration_after_headers(&working, &rec_ident);
            }
            rec_ident
        }
    };
    let row = audio_file_track_row(&target_track, &comp_path, bpm);
    let updated_source = place_track_row_last_wins(
        &working,
        &extract_document_lens(&working),
        row,
        (comp_start_beat, total_beats.max(0.25)),
    )?;
    crate::ffi_workspace_ext::sync_arrangement_clips_from_source(
        &mut state.metadata,
        &updated_source,
        &extract_document_lens(&updated_source),
    );
    Ok(CompTakesOutcome {
        comp_path,
        cas_rel_path,
        sha256_hex,
        updated_source,
        total_frames,
        sample_rate: sr_u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi_studio_state::build_studio_inner_state;

    #[test]
    fn next_take_number_ignores_prefix_collisions_and_deleted_gaps() {
        let mut refs = BTreeMap::new();
        refs.insert(
            String::from("audio/rec/vox_harmony_take9.wav"),
            String::from("samples/cas/sha256/aa/hash1.wav"),
        );
        assert_eq!(next_take_number(&refs, "", "vox"), 1);

        refs.insert(
            String::from("audio/rec/vox_take2.wav"),
            String::from("samples/cas/sha256/bb/hash2.wav"),
        );
        assert_eq!(next_take_number(&refs, "", "vox"), 3);
        assert_eq!(
            next_take_number(&refs, "song { vox 5 \"audio/rec/vox_take4.wav\" }", "vox"),
            5
        );
    }

    #[test]
    fn comp_takes_into_song_crossfades_multi_take_slices_and_inserts_song_row() {
        let tmp = std::env::temp_dir().join(format!(
            "tona_comp_takes_test_{}",
            crate::collab::current_unix_ms()
        ));
        let mut state = build_studio_inner_state(48_000.0, tmp.clone());
        let src = "bpm: 120\nvox = Audio(in: 1)\n\nsong {\n    vox 1 \"audio/rec/vox_take1.wav\" dur: 4beats\n}\n";
        let init_resp = crate::ffi_studio_state::apply_new_source_and_persist(
            &mut state,
            String::from(src),
            false,
            "init",
        );
        assert!(!matches!(
            init_resp,
            crate::ffi::StudioBridgeResponse::Error { .. }
        ));
        let frames_per_take = 48_000usize;
        let make_take = |amp: f32| -> SampleBuffer {
            let mut data = Vec::with_capacity(frames_per_take * 2);
            for _ in 0..frames_per_take {
                data.push(amp);
                data.push(amp);
            }
            SampleBuffer {
                data,
                sample_rate: 48_000.0,
                channels: 2,
                slices: Vec::new(),
            }
        };
        state
            .runtime
            .sample_bank
            .insert(String::from("audio/rec/vox_take1.wav"), make_take(0.25));
        state
            .runtime
            .sample_bank
            .insert(String::from("audio/rec/vox_take2.wav"), make_take(0.75));
        state
            .runtime
            .sample_bank
            .insert(String::from("audio/rec/vox_take3.wav"), make_take(-0.5));

        let segments = [
            CompTakeSegmentSpec {
                take_path: String::from("audio/rec/vox_take1.wav"),
                start_beat: 0.0,
                end_beat: 1.0,
                source_offset_beats: 0.0,
            },
            CompTakeSegmentSpec {
                take_path: String::from("audio/rec/vox_take2.wav"),
                start_beat: 1.0,
                end_beat: 2.0,
                source_offset_beats: 0.0,
            },
            CompTakeSegmentSpec {
                take_path: String::from("audio/rec/vox_take3.wav"),
                start_beat: 2.0,
                end_beat: 3.0,
                source_offset_beats: 0.0,
            },
        ];
        let outcome = match comp_takes_into_song(&mut state, "vox", &segments, 4.0) {
            Ok(out) => out,
            Err(err) => panic!("comp_takes_into_song failed: {err}"),
        };
        assert_eq!(outcome.comp_path, "audio/rec/vox_comp1.wav");
        assert!(
            outcome
                .updated_source
                .contains("\"audio/rec/vox_comp1.wav\""),
            "Comp row missing:\n{}",
            outcome.updated_source
        );
        assert!(tmp.join("audio/rec/vox_comp1.wav").exists());
        assert_eq!(outcome.total_frames, 72_000);
        std::fs::remove_dir_all(&tmp).expect("cleanup comp_takes temp dir");
    }

    #[test]
    fn take_lifecycle_preserves_pending_state_on_invalid_stop_and_splits_overlaps() {
        let tmp = std::env::temp_dir().join(format!(
            "tona_take_rec_test_{}",
            crate::collab::current_unix_ms()
        ));
        let mut state = build_studio_inner_state(44_100.0, tmp.clone());
        let src = "bpm: 120\nvox = Audio(in: 1)\n\n#verse 4bars {\n    vox [C4 _ E4 _]\n}\n\nsong {\n    vox 1 #verse\n}\n";
        let init_resp = crate::ffi_studio_state::apply_new_source_and_persist(
            &mut state,
            String::from(src),
            false,
            "init",
        );
        assert!(!matches!(
            init_resp,
            crate::ffi::StudioBridgeResponse::Error { .. }
        ));
        state.active_track_id = Some(String::from("vox"));
        state.runtime.seek_to_beat(4.0);

        begin_take(&mut state, 1_000);
        assert!(
            !state
                .metadata
                .sample_cas_refs
                .keys()
                .any(|k| k.starts_with("__take_")),
            "begin_take must not pollute sample_cas_refs with internal markers"
        );
        assert_eq!(
            state.pending_take,
            Some(PendingTakeState {
                punch_in_beat: 4.0,
                punch_in_ms: 1_000,
            })
        );

        assert!(finalize_take(&mut state, 900).is_err());
        assert!(state.pending_take.is_some());

        let updated = match finalize_take(&mut state, 3_000) {
            Ok(s) => s,
            Err(e) => panic!("finalize_take failed: {e}"),
        };
        assert!(state.pending_take.is_none());
        let norm_updated: String = updated.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            norm_updated.contains("vox 1 #verse dur: 4beats"),
            "front remainder missing:\n{updated}"
        );
        assert!(
            norm_updated.contains("vox 3 #verse from: 8beats dur: 8beats"),
            "back remainder missing:\n{updated}"
        );
        assert!(
            norm_updated.contains("vox 2 \"audio/rec/vox_take1.wav\" dur: 4beats bpm: 120"),
            "recorded take row missing:\n{updated}"
        );
        assert!(tmp.join("audio/rec/vox_take1.wav").exists());
        std::fs::remove_dir_all(&tmp).expect("cleanup take_recording temp dir");
    }
}
