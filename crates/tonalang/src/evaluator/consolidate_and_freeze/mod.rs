//! Sample-accurate pre-insert-FX / pre-strip 32-bit float consolidation & track freeze (`M40.2`).

extern crate alloc;

pub mod client_ot;
mod isolation;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::engine::input_capture::{
    SAMPLES_CAS_PREFIX, WavEncodingFormat, encode_wav_bytes,
};
use isolation::{build_pre_fx_audio_consolidate_source, render_pre_strip_window_stereo};
pub(crate) use isolation::{
    estimate_ast_song_end_beats, isolate_stem_target_in_graph, track_rows_have_custom_render_props,
};

use super::bounce::{
    compile_source_with_sample_keys, format_bounce_duration_canon, sample_key_matches_bank,
};
use crate::{
    ast::{SongClipContent, SongClipProp, SongRow, Statement},
    lens::{
        arrangement_and_fx::chain_mutations::{
            freeze_track_in_source, is_track_frozen_in_source,
            track_ergonomics::{
                FreezeTrackDurationSpec, SAMPLER_CENTER_PAN_COMP_GAIN_DB_LITERAL,
                compute_track_freeze_duration,
            },
        },
        extract_document_lens,
        mix::{
            TrackMixMutation, extract_track_mix_extensions, set_track_phase_invert_in_source,
            set_track_stereo_width_in_source, update_mix_row,
        },
        workspace::{LensMeterMap, extract_source_beats_per_bar, find_song_block_span},
    },
    runtime::SampleBuffer,
    types::constants::PARAM_PAN,
};

const FLOAT32_BIT_DEPTH: u16 = 32;
const DEFAULT_RENDER_SAMPLE_RATE: u32 = crate::types::constants::DEFAULT_RENDER_SAMPLE_RATE_HZ;
const MIN_SAMPLE_RATE: u32 = 8_000;
pub(super) const MIN_BPM: f64 = 20.0;
pub(super) const BEAT_MATCH_EPS: f64 = 1.0e-3;
pub(super) const PARAM_UNITY_EPS: f64 = 1.0e-4;
const CLIP_MATCH_EPS_BEATS: f64 = 0.05;
pub(super) const DEFAULT_FALLBACK_BARS: f64 = 4.0;
pub(super) const DEFAULT_METER_BPB: f64 = 4.0;
const SIXTEENTHS_PER_BEAT: f64 = 4.0;
/// Matches `ffi_clip_derivation::METADATA_BEATS_PER_BAR` for decoding `StudioArrangementClipState`.
const CLIP_METADATA_BEATS_PER_BAR: f64 = 4.0;
pub(super) const RENDER_BLOCK_FRAMES: usize = 256;
const CONSOLIDATED_DIR: &str = "audio/consolidated";
const FREEZE_DIR: &str = "audio/freeze";

/// Lossless 32-bit float IEEE WAV stem and mutated `.tona` script returned by [`freeze_track_with_rendered_stem`].
#[derive(Debug, Clone, PartialEq)]
pub struct FreezeTrackStemResult {
    /// Updated `.tona` source with `track_id` non-destructively swapped to `Audio()`.
    pub new_source: String,
    /// Relative WAV path referenced in `song { }` (default `audio/freeze/<track>.wav`).
    pub wav_path: String,
    /// Content-addressed storage path (`.tona/samples/sha256/<xx>/<sha256>.wav`).
    pub cas_path: String,
    /// Lowercase SHA-256 hex digest of `wav_bytes`.
    pub sha256_hex: String,
    /// Stereo 32-bit IEEE float WAV bytes (post-insert-FX, pre-channel-strip).
    pub wav_bytes: Vec<u8>,
    /// Rendered sample rate in Hz.
    pub sample_rate: u32,
    /// Rendered bit depth (`32` = IEEE float).
    pub bit_depth: u16,
    /// Arrangement + FX tail duration specification.
    pub duration: FreezeTrackDurationSpec,
}

/// Pre-insert-FX / pre-strip 32-bit float WAV and updated `.tona` from clip consolidation (`M40.2`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConsolidatedAudioClipResult {
    /// Updated `.tona` source replacing the selected rows with one consolidated audio clip.
    pub new_source: String,
    /// Canonical relative WAV path (`audio/consolidated/<track>_<start>b_<end>b.wav`).
    pub wav_path: String,
    /// Content-addressed storage path (`.tona/samples/sha256/<xx>/<sha256>.wav`).
    pub cas_path: String,
    /// Lowercase SHA-256 hex digest of `wav_bytes`.
    pub sha256_hex: String,
    /// Encoded stereo 32-bit IEEE float WAV bytes.
    pub wav_bytes: Vec<u8>,
    /// Left-channel rendered PCM samples across `[start_beat, end_beat)`.
    pub left: Vec<f32>,
    /// Right-channel rendered PCM samples across `[start_beat, end_beat)`.
    pub right: Vec<f32>,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Inclusive consolidation window start in quarter-note beats.
    pub start_beat: f64,
    /// Exclusive consolidation window end in quarter-note beats.
    pub end_beat: f64,
    /// Exact consolidated clip duration (`end_beat - start_beat`) in beats.
    pub duration_beats: f64,
    /// Target `Audio()` track identifier receiving the consolidated clip.
    pub track_id: String,
}

#[derive(Debug, Clone)]
pub(super) struct MatchedSongRow {
    row_index: usize,
    span: Option<(usize, usize)>,
    pub(super) start_beat: f64,
    pub(super) end_beat: f64,
    is_audio: bool,
    audio_path: Option<String>,
    pub(super) clip_pan: Option<f64>,
    pub(super) raw_line: String,
}

fn format_beat_slug(beat: f64) -> String {
    let clamped = beat.max(0.0);
    let rounded = (clamped * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < PARAM_UNITY_EPS {
        format!("{}", rounded.round() as u64)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn format_song_pos_at_beat(beat: f64, bpb: f64) -> String {
    let safe_bpb = if bpb > 0.0 { bpb } else { DEFAULT_METER_BPB };
    let clamped = beat.max(0.0);
    let bar_zero = libm::floor((clamped + 1.0e-6) / safe_bpb);
    let bar_1 = (bar_zero as usize) + 1;
    let rem_beat = (clamped - bar_zero * safe_bpb).max(0.0);
    if rem_beat < PARAM_UNITY_EPS {
        format!("{bar_1}")
    } else {
        let beat_1 = 1.0 + rem_beat;
        if (beat_1 - beat_1.round()).abs() < PARAM_UNITY_EPS {
            format!("{bar_1}.{}", beat_1.round() as usize)
        } else {
            let sub = ((beat_1 - libm::floor(beat_1)) * SIXTEENTHS_PER_BEAT).round() as usize;
            let whole_beat = libm::floor(beat_1) as usize;
            if sub == 0 {
                format!("{bar_1}.{whole_beat}")
            } else {
                format!("{bar_1}.{whole_beat}.{}", sub + 1)
            }
        }
    }
}

fn is_audio_generator_track(source: &str, ident: &str) -> bool {
    let lens = extract_document_lens(source);
    lens.instruments.iter().any(|inst| {
        if !inst.instrument_id.eq_ignore_ascii_case(ident) {
            return false;
        }
        if matches!(
            inst.module_type.to_ascii_lowercase().as_str(),
            "audio" | "audioin" | "sample" | "sampler"
        ) {
            return true;
        }
        source
            .get(inst.declaration_span.start_byte..inst.declaration_span.end_byte)
            .and_then(|d| d.split_once('='))
            .is_some_and(|(_, rhs)| {
                let ctor = rhs.trim_start();
                ctor.starts_with("Audio(") || ctor.starts_with("AudioIn(")
            })
    })
}

fn sample_available_in_bank_or_disk(path: &str, sample_keys: &[String]) -> bool {
    #[cfg(feature = "std")]
    {
        sample_key_matches_bank(path, sample_keys)
            || crate::runtime::resolve_sample_file_path(path.trim()).is_some()
    }
    #[cfg(not(feature = "std"))]
    {
        sample_key_matches_bank(path, sample_keys)
    }
}

fn probe_sample_beats_in_bank(
    path: &str,
    samples: &[(String, SampleBuffer)],
    bpm: f64,
) -> Option<f64> {
    let clean = path.trim().to_ascii_lowercase();
    let short = clean.trim_start_matches("samples/").trim_start_matches('@');
    let base = short.rsplit(['/', '\\']).next().unwrap_or(short);
    let buf = samples.iter().find_map(|(k, v)| {
        let kl = k.trim().to_ascii_lowercase();
        let ks = kl.trim_start_matches("samples/").trim_start_matches('@');
        let kb = ks.rsplit(['/', '\\']).next().unwrap_or(ks);
        (kl == clean || ks == short || kb == base).then_some(v)
    })?;
    let frames = buf.data.len() / buf.channels.max(1);
    let secs = (frames as f64) / f64::from(buf.sample_rate.max(1.0));
    Some((secs * (bpm.max(MIN_BPM) / 60.0)).max(0.25))
}

fn extract_row_clip_pan(trk: &crate::ast::SongTrackRow) -> Option<f64> {
    for entry in &trk.props {
        if let SongClipProp::Custom { key, val } = &entry.prop
            && key.eq_ignore_ascii_case(PARAM_PAN)
        {
            let clean = val.trim().trim_matches('"').trim_matches('\'').trim();
            match clean.parse::<f64>() {
                Ok(parsed) if parsed.is_finite() => return Some(parsed.clamp(-1.0, 1.0)),
                Ok(_) => {}
                Err(err) => tracing::debug!(val = %clean, error = %err, "Ignoring non-numeric pan"),
            }
        }
    }
    None
}

fn collect_track_song_rows(
    source: &str,
    ident: &str,
    bpb: f64,
    bpm: f64,
    lens: &crate::lens::TonaDocumentLens,
    samples: &[(String, SampleBuffer)],
) -> Result<Vec<MatchedSongRow>, String> {
    let prog = crate::parse_script(source)
        .map_err(|diags| format!("Failed parsing script for consolidate: {diags:?}"))?;
    let Some(sb) = prog.body.iter().find_map(|s| match s {
        Statement::Song(b) => Some(b),
        _ => None,
    }) else {
        return Ok(Vec::new());
    };
    let meter = LensMeterMap::from_rows(&sb.rows, bpb);
    let mut all_track_rows = Vec::new();
    for (row_index, row) in sb.rows.iter().enumerate() {
        let SongRow::Track(trk) = row else {
            continue;
        };
        if !trk.track.eq_ignore_ascii_case(ident) || matches!(trk.content, SongClipContent::Rest) {
            continue;
        }
        let start_beat = meter.pos_to_beats(&trk.pos).max(0.0);
        let row_bpb = meter.bpb_at_beat(start_beat);
        let from_off = trk
            .from_offset()
            .map_or(0.0, |d| d.to_beats_with_bpm(row_bpb, bpm));
        let dur = if let Some(d) = trk.dur() {
            d.to_beats_with_bpm(row_bpb, bpm)
        } else {
            match &trk.content {
                SongClipContent::SectionRef(sec) => {
                    let clean = sec.trim_start_matches(['#', ':']);
                    lens.sections
                        .iter()
                        .find(|s| {
                            s.name
                                .trim_start_matches(['#', ':'])
                                .eq_ignore_ascii_case(clean)
                        })
                        .map_or(DEFAULT_FALLBACK_BARS * row_bpb, |s| s.duration_beats)
                }
                SongClipContent::AudioFile(path) => probe_sample_beats_in_bank(path, samples, bpm)
                    .map_or(DEFAULT_FALLBACK_BARS * row_bpb, |nat| {
                        (nat - from_off).max(0.25)
                    }),
                _ => DEFAULT_FALLBACK_BARS * row_bpb,
            }
        };
        let audio_path = match &trk.content {
            SongClipContent::AudioFile(path) => Some(path.clone()),
            _ => None,
        };
        let raw_line = trk
            .span
            .and_then(|(s, e)| source.get(s..e))
            .map_or_else(String::new, str::to_string);
        all_track_rows.push(MatchedSongRow {
            row_index,
            span: trk.span,
            start_beat,
            end_beat: start_beat + dur.max(0.0625),
            is_audio: audio_path.is_some(),
            audio_path,
            clip_pan: extract_row_clip_pan(trk),
            raw_line,
        });
    }
    Ok(all_track_rows)
}

fn filter_selected_rows(
    source: &str,
    ident: &str,
    all_rows: &[MatchedSongRow],
    clip_ids: &[String],
    explicit_start_beat: Option<f64>,
    explicit_end_beat: Option<f64>,
    lens: &crate::lens::TonaDocumentLens,
) -> Vec<MatchedSongRow> {
    if !clip_ids.is_empty() {
        let derived = crate::ffi_clip_derivation::extract_clips_from_source_for_track(
            ident, source, lens, None,
        );
        let matched_derived: Vec<_> = derived
            .iter()
            .filter(|c| {
                clip_ids.iter().any(|req| {
                    let clean = req.trim();
                    !clean.is_empty()
                        && (c.clip_id.eq_ignore_ascii_case(clean)
                            || c.label.eq_ignore_ascii_case(clean))
                })
            })
            .collect();
        let selected: Vec<MatchedSongRow> = all_rows
            .iter()
            .filter(|row| {
                clip_ids.iter().any(|req| {
                    let clean = req.trim();
                    !clean.is_empty()
                        && (row.raw_line.contains(&format!("name: \"{clean}\""))
                            || row.raw_line.contains(&format!("\"{clean}\""))
                            || clean == format!("song_row_{}", row.row_index))
                }) || matched_derived.iter().any(|dc| {
                    let dc_start = (dc.start_bar - 1.0).max(0.0) * CLIP_METADATA_BEATS_PER_BAR;
                    (dc_start - row.start_beat).abs() <= CLIP_MATCH_EPS_BEATS
                })
            })
            .cloned()
            .collect();
        if !selected.is_empty() {
            return selected;
        }
    }
    if let (Some(ws), Some(we)) = (explicit_start_beat, explicit_end_beat)
        && we > ws + BEAT_MATCH_EPS
    {
        let in_window: Vec<MatchedSongRow> = all_rows
            .iter()
            .filter(|r| r.end_beat > ws + BEAT_MATCH_EPS && r.start_beat < we - BEAT_MATCH_EPS)
            .cloned()
            .collect();
        if !in_window.is_empty() {
            return in_window;
        }
    }
    all_rows.to_vec()
}

fn erase_row_spans(source: &str, rows: &[&MatchedSongRow]) -> String {
    let mut spans: Vec<(usize, usize)> = rows.iter().filter_map(|r| r.span).collect();
    spans.sort_by_key(|span| core::cmp::Reverse(span.0));
    spans.dedup();
    let mut out = String::from(source);
    for (s, e) in spans {
        let mut line_s = s;
        while line_s > 0 && matches!(out.as_bytes()[line_s - 1], b' ' | b'\t') {
            line_s -= 1;
        }
        let mut line_e = e.min(out.len());
        while line_e < out.len() && matches!(out.as_bytes()[line_e], b' ' | b'\t' | b'\r') {
            line_e += 1;
        }
        if line_e < out.len() && out.as_bytes()[line_e] == b'\n' {
            line_e += 1;
        }
        if line_s <= line_e && out.is_char_boundary(line_s) && out.is_char_boundary(line_e) {
            out.replace_range(line_s..line_e, "");
        }
    }
    out
}

fn insert_row_into_song_block(source: &str, row_line: &str) -> Result<String, String> {
    let (song_start, song_end) = find_song_block_span(source)
        .ok_or_else(|| String::from("Missing song { } block for consolidated clip placement"))?;
    let block = &source[song_start..song_end];
    let close_rel = block
        .rfind('}')
        .ok_or_else(|| String::from("Malformed song { } block"))?;
    let insert_at = song_start + close_rel;
    let mut out = String::with_capacity(source.len() + row_line.len() + 8);
    out.push_str(&source[..insert_at]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("    ");
    out.push_str(row_line);
    out.push('\n');
    out.push_str(&source[insert_at..]);
    Ok(out)
}

fn encode_stereo_float32_wav(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
) -> Result<(Vec<u8>, String, String), String> {
    let frames = left.len().min(right.len());
    if frames == 0 {
        return Err(String::from("Rendered audio buffer was empty"));
    }
    let mut interleaved = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let l = left[i];
        let r = right[i];
        if !l.is_finite() || !r.is_finite() {
            return Err(String::from("Rendered audio contained non-finite samples"));
        }
        interleaved.push(l);
        interleaved.push(r);
    }
    let (wav_bytes, sha256_hex) =
        encode_wav_bytes(&interleaved, 2, sample_rate, WavEncodingFormat::Float32);
    if wav_bytes.is_empty() {
        return Err(String::from("Float32 WAV encoding returned empty bytes"));
    }
    let cas_path = format!("{SAMPLES_CAS_PREFIX}/{}/{sha256_hex}.wav", &sha256_hex[..2]);
    Ok((wav_bytes, sha256_hex, cas_path))
}

fn mirror_mix_strip_and_ext_to_companion(source: &str, origin: &str, companion: &str) -> String {
    let mut out = String::from(source);
    let parsed_prog = match crate::parse_script(&out) {
        Ok(prog) => Some(prog),
        Err(diags) => {
            tracing::debug!(
                ?diags,
                "Skipping companion mix copy due to parse diagnostics"
            );
            None
        }
    };
    if let Some(ref prog) = parsed_prog
        && let Some(row) = prog.body.iter().find_map(|stmt| match stmt {
            Statement::Mix(mb) => mb
                .rows
                .iter()
                .find(|r| r.target.eq_ignore_ascii_case(origin)),
            _ => None,
        })
    {
        let mutation = TrackMixMutation {
            volume_db: row.gain_db,
            pan: row.pan(),
            muted: row.is_muted().then_some(true),
            ..TrackMixMutation::default()
        };
        match update_mix_row(&out, companion, &mutation) {
            Ok(updated) => out = updated,
            Err(err) => tracing::debug!(companion, error = %err, "Companion mix row copy skipped"),
        }
    }
    let ext = extract_track_mix_extensions(&out, origin);
    if let Some(width) = ext.stereo_width {
        match set_track_stereo_width_in_source(&out, companion, width) {
            Ok(updated) => out = updated,
            Err(err) => tracing::debug!(companion, error = %err, "Companion width copy skipped"),
        }
    }
    if ext.phase_inverted {
        match set_track_phase_invert_in_source(&out, companion, true) {
            Ok(updated) => out = updated,
            Err(err) => tracing::debug!(companion, error = %err, "Companion phase copy skipped"),
        }
    }
    out
}

fn silence_section_lines_for_track(source: &str, ident: &str) -> String {
    let mut cleaned_lines = Vec::with_capacity(source.lines().count());
    let mut in_section = false;
    let mut brace_depth = 0isize;
    for line in source.lines() {
        let t = line.trim_start();
        if !in_section && t.starts_with('#') && t.contains('{') {
            in_section = true;
            brace_depth = 0;
        }
        if in_section {
            let starts_ident = t.strip_prefix(ident).is_some_and(|r| {
                r.chars()
                    .next()
                    .is_none_or(|c| c.is_whitespace() || matches!(c, '.' | '[' | '('))
            });
            brace_depth += line
                .chars()
                .map(|c| match c {
                    '{' => 1,
                    '}' => -1,
                    _ => 0,
                })
                .sum::<isize>();
            if brace_depth <= 0 {
                in_section = false;
            }
            if starts_ident {
                continue;
            }
        }
        cleaned_lines.push(line.to_string());
    }
    let mut updated = cleaned_lines.join("\n");
    if !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated
}

/// Consolidates audio, MIDI, or mixed clips on `track_id` into one stereo 32-bit float WAV (`M40.2`).
///
/// Captures clip DSP pre-insert-FX/pre-strip on `Audio()` tracks (and post-insert-FX/pre-strip on
/// synth tracks) with clean `<= 1.0` unity WAV peaks and `gain: +3.0103db warp: #off` compensation.
///
/// # Errors
/// Returns an error leaving `source` untouched on unknown tracks, missing samples, or render failure.
pub fn consolidate_audio_or_mixed_clips_with_samples<'a, I>(
    source: &str,
    track_id: &str,
    clip_ids: &[String],
    explicit_start_beat: Option<f64>,
    explicit_end_beat: Option<f64>,
    sample_rate: u32,
    sample_bank: I,
) -> Result<ConsolidatedAudioClipResult, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    let lens = extract_document_lens(source);
    let ident = crate::ffi_clip_derivation::resolve_script_track_ident(track_id, &lens);
    if ident.trim().is_empty()
        || !lens
            .instruments
            .iter()
            .any(|i| i.instrument_id.eq_ignore_ascii_case(&ident))
    {
        return Err(format!("Track '{track_id}' not found in script"));
    }
    let resolved_sr = if sample_rate >= MIN_SAMPLE_RATE {
        sample_rate
    } else {
        DEFAULT_RENDER_SAMPLE_RATE
    };
    let bpb = extract_source_beats_per_bar(source).max(0.25);
    let bpm = lens.bpm.max(MIN_BPM);
    let samples: Vec<(String, SampleBuffer)> = sample_bank
        .into_iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let sample_keys: Vec<String> = samples.iter().map(|(k, _)| k.clone()).collect();

    let working_base = if find_song_block_span(source).is_some() {
        String::from(source)
    } else {
        crate::lens::workspace::materialize_default_song_block(source, &lens)
    };
    let base_lens = extract_document_lens(&working_base);
    let all_rows = collect_track_song_rows(&working_base, &ident, bpb, bpm, &base_lens, &samples)?;
    let selected = filter_selected_rows(
        &working_base,
        &ident,
        &all_rows,
        clip_ids,
        explicit_start_beat,
        explicit_end_beat,
        &base_lens,
    );
    if selected.is_empty() && explicit_start_beat.is_none() && explicit_end_beat.is_none() {
        return Err(format!("No clips found to consolidate on track '{ident}'"));
    }
    for row in &selected {
        if let Some(ref path) = row.audio_path
            && !sample_available_in_bank_or_disk(path, &sample_keys)
        {
            return Err(format!(
                "Cannot consolidate track '{ident}': audio sample '{path}' not found"
            ));
        }
    }

    let derived_start = selected
        .iter()
        .map(|r| r.start_beat)
        .fold(f64::INFINITY, f64::min);
    let derived_end = selected
        .iter()
        .map(|r| r.end_beat)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_start = explicit_start_beat
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or_else(|| {
            if derived_start.is_finite() {
                derived_start
            } else {
                0.0
            }
        });
    let max_end = explicit_end_beat
        .filter(|v| v.is_finite() && *v > min_start + BEAT_MATCH_EPS)
        .unwrap_or_else(|| {
            if derived_end.is_finite() && derived_end > min_start {
                derived_end
            } else {
                min_start + DEFAULT_FALLBACK_BARS * bpb
            }
        });
    let duration_beats = (max_end - min_start).max(0.0625);
    let window = (min_start, duration_beats);

    let unselected: Vec<&MatchedSongRow> = all_rows
        .iter()
        .filter(|r| !selected.iter().any(|s| s.row_index == r.row_index))
        .collect();
    let has_audio = selected.iter().any(|r| r.is_audio);
    let has_midi = selected.iter().any(|r| !r.is_audio);
    let track_is_audio = is_audio_generator_track(&working_base, &ident);

    let (left, right) = if track_is_audio && !has_midi {
        let clip_only_src =
            build_pre_fx_audio_consolidate_source(&working_base, &ident, &selected, &sample_keys);
        let (l, r, _) = render_pre_strip_window_stereo(
            &clip_only_src,
            &ident,
            window,
            resolved_sr,
            &samples,
            &selected,
        )?;
        (l, r)
    } else if has_audio && has_midi && !track_is_audio {
        let audio_refs: Vec<&MatchedSongRow> = selected.iter().filter(|r| r.is_audio).collect();
        let mut midi_drop = unselected.clone();
        midi_drop.extend(audio_refs);
        let midi_src = erase_row_spans(&working_base, &midi_drop);
        let (mut l_sum, mut r_sum, _) =
            render_pre_strip_window_stereo(&midi_src, &ident, window, resolved_sr, &samples, &[])?;

        let aux_ident = format!("__cons_audio_{ident}");
        let audio_selected: Vec<MatchedSongRow> = selected
            .iter()
            .filter(|r| r.is_audio)
            .map(|r| {
                let mut cloned = r.clone();
                if let Some(rest) = r.raw_line.trim_start().strip_prefix(&ident) {
                    cloned.raw_line = format!("{aux_ident}{rest}");
                }
                cloned
            })
            .collect();
        let audio_src = build_pre_fx_audio_consolidate_source(
            &working_base,
            &aux_ident,
            &audio_selected,
            &sample_keys,
        );
        let (l_aud, r_aud, _) = render_pre_strip_window_stereo(
            &audio_src,
            &aux_ident,
            window,
            resolved_sr,
            &samples,
            &audio_selected,
        )?;
        for i in 0..l_sum.len().min(l_aud.len()) {
            l_sum[i] += l_aud[i];
            r_sum[i] += r_aud[i];
        }
        (l_sum, r_sum)
    } else {
        let isolated_src = erase_row_spans(&working_base, &unselected);
        let (l, r, _) = render_pre_strip_window_stereo(
            &isolated_src,
            &ident,
            window,
            resolved_sr,
            &samples,
            &selected,
        )?;
        (l, r)
    };

    let frames = left.len().min(right.len());
    let (out_left, out_right) = (left[..frames].to_vec(), right[..frames].to_vec());
    let (wav_bytes, sha256_hex, cas_path) =
        encode_stereo_float32_wav(&out_left, &out_right, resolved_sr)?;
    let wav_path = format!(
        "{CONSOLIDATED_DIR}/{ident}_{}b_{}b.wav",
        format_beat_slug(min_start),
        format_beat_slug(max_end)
    );

    let selected_refs: Vec<&MatchedSongRow> = selected.iter().collect();
    let mut updated = erase_row_spans(&working_base, &selected_refs);
    let pos_str = format_song_pos_at_beat(min_start, bpb);
    let dur_str = format_bounce_duration_canon(duration_beats, bpb);

    let out_track = if track_is_audio {
        ident.clone()
    } else if unselected.is_empty() {
        let cur_lens = extract_document_lens(&updated);
        if let Some(inst) = cur_lens
            .instruments
            .iter()
            .find(|i| i.instrument_id.eq_ignore_ascii_case(&ident))
        {
            updated.replace_range(
                inst.declaration_span.start_byte..inst.declaration_span.end_byte,
                &format!("{ident} = Audio()"),
            );
        }
        updated = silence_section_lines_for_track(&updated, &ident);
        ident.clone()
    } else {
        let companion = format!("{ident}_audio");
        let existed = extract_document_lens(&updated)
            .instruments
            .iter()
            .any(|i| i.instrument_id.eq_ignore_ascii_case(&companion));
        if !existed && let Some((song_s, _)) = find_song_block_span(&updated) {
            updated.insert_str(song_s, &format!("{companion} = Audio()\n\n"));
            updated = mirror_mix_strip_and_ext_to_companion(&updated, &ident, &companion);
        }
        updated =
            insert_row_into_song_block(&updated, &format!("{ident} {pos_str} _ dur: {dur_str}"))?;
        companion
    };

    let cons_row = format!(
        "{out_track} {pos_str} \"{wav_path}\" dur: {dur_str} gain: {SAMPLER_CENTER_PAN_COMP_GAIN_DB_LITERAL} warp: #off name: \"{ident}_consolidated\""
    );
    updated = insert_row_into_song_block(&updated, &cons_row)?;
    let formatted = crate::formatter::format_script(&updated);
    let final_source = if working_base.contains("// @mix ") && !formatted.contains("// @mix ") {
        updated
    } else {
        formatted
    };

    Ok(ConsolidatedAudioClipResult {
        new_source: final_source,
        wav_path,
        cas_path,
        sha256_hex,
        wav_bytes,
        left: out_left,
        right: out_right,
        sample_rate: resolved_sr,
        start_beat: min_start,
        end_beat: max_end,
        duration_beats,
        track_id: out_track,
    })
}

fn validate_track_samples_for_freeze(
    source: &str,
    ident: &str,
    graph: &crate::types::CompiledGraph,
    sample_keys: &[String],
) -> Result<(), String> {
    let root_id = crate::evaluator::routing_graph::find_root_generator(
        ident,
        &graph.nodes,
        &graph.connections,
    );
    for node_key in [ident, root_id.as_str()] {
        if let Some(cfg) = graph.nodes.get(node_key) {
            for pkey in ["sample", "file", "path"] {
                if let Some(raw) = cfg.params.get(pkey).and_then(serde_json::Value::as_str) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty()
                        && !sample_available_in_bank_or_disk(trimmed, sample_keys)
                    {
                        return Err(format!(
                            "Cannot freeze track '{ident}': sample file '{trimmed}' not found"
                        ));
                    }
                }
            }
        }
    }
    let prog = crate::parse_script(source)
        .map_err(|diags| format!("Cannot freeze track '{ident}': parse error: {diags:?}"))?;
    if let Some(sb) = prog.body.iter().find_map(|s| match s {
        Statement::Song(b) => Some(b),
        _ => None,
    }) {
        for row in &sb.rows {
            if let SongRow::Track(trk) = row
                && trk.track.eq_ignore_ascii_case(ident)
                && !trk.is_muted()
                && let SongClipContent::AudioFile(path) = &trk.content
                && !sample_available_in_bank_or_disk(path, sample_keys)
            {
                return Err(format!(
                    "Cannot freeze track '{ident}': sample file '{path}' not found"
                ));
            }
        }
    }
    Ok(())
}

/// Renders `track_id` post-insert-FX / pre-strip into a 32-bit float WAV and freezes it (`M40.2`).
///
/// Covers the full compiled `song { }` arrangement plus `2 bars` FX tail while keeping live
/// `mix {}` fader/pan/mute/solo, `invert_phase`, `width`, and sends active with `0.0 dB` parity.
///
/// # Errors
/// Returns an error leaving `source` untouched on missing track/samples, compile error, or empty stem.
pub fn freeze_track_with_rendered_stem<'a, I>(
    source: &str,
    track_id: &str,
    freeze_wav_path: Option<&str>,
    sample_rate: u32,
    sample_bank: I,
) -> Result<FreezeTrackStemResult, String>
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    let lens = extract_document_lens(source);
    let ident = crate::ffi_clip_derivation::resolve_script_track_ident(track_id, &lens);
    if ident.trim().is_empty()
        || !lens
            .instruments
            .iter()
            .any(|i| i.instrument_id.eq_ignore_ascii_case(&ident))
    {
        return Err(format!("Track '{track_id}' not found in script"));
    }
    if is_track_frozen_in_source(source, &ident) {
        return Err(format!("Track '{ident}' is already frozen"));
    }
    let samples: Vec<(String, SampleBuffer)> = sample_bank
        .into_iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let sample_keys: Vec<String> = samples.iter().map(|(k, _)| k.clone()).collect();
    let compiled = compile_source_with_sample_keys(source, None, &sample_keys);
    if let Some(err_diag) = compiled
        .diagnostics
        .iter()
        .find(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
    {
        return Err(format!(
            "Cannot freeze track '{ident}': compile error at {}:{}: {}",
            err_diag.line, err_diag.column, err_diag.message
        ));
    }
    let Some(ref graph) = compiled.graph else {
        return Err(format!(
            "Cannot freeze track '{ident}': script failed to produce an audio graph"
        ));
    };
    validate_track_samples_for_freeze(source, &ident, graph, &sample_keys)?;

    let resolved_sr = if sample_rate >= MIN_SAMPLE_RATE {
        sample_rate
    } else {
        DEFAULT_RENDER_SAMPLE_RATE
    };
    let duration = compute_track_freeze_duration(source, &ident);
    let (left, right, _) = render_pre_strip_window_stereo(
        source,
        &ident,
        (0.0, duration.total_beats),
        resolved_sr,
        &samples,
        &[],
    )
    .map_err(|err| format!("Cannot freeze track '{ident}': {err}"))?;
    let (wav_bytes, sha256_hex, cas_path) =
        encode_stereo_float32_wav(&left, &right, resolved_sr)
            .map_err(|err| format!("Cannot freeze track '{ident}': {err}"))?;

    let wav_path = freeze_wav_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("{FREEZE_DIR}/{ident}.wav"), String::from);
    let edit = freeze_track_in_source(source, &ident, Some(&wav_path))?;
    Ok(FreezeTrackStemResult {
        new_source: edit.new_source,
        wav_path,
        cas_path,
        sha256_hex,
        wav_bytes,
        sample_rate: resolved_sr,
        bit_depth: FLOAT32_BIT_DEPTH,
        duration,
    })
}
