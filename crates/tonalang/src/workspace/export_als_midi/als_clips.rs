//! Live 12 `.als` arrangement clip positioning, `<SampleRef>`/warp markers, device mapping, and
//! automation envelope serialization (`M40.4`).

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use super::{
    MIN_MIDI_BPM, TonaWorkspace, als_schema::AlsIdAllocator, contains_ident_call,
    db_to_als_linear_volume, push_f64_fixed, push_u32_str, push_xml_escaped,
    strip_comments_and_strings,
};
use crate::{
    ast::{Expression, SongClipContent, SongClipProp, SongRow, SongTrackRow, Statement},
    evaluator::audio_clip_warp::{ClipWarpMarker, parse_clip_warp_markers},
};

const DEFAULT_SAMPLE_RATE_HZ: usize = 48_000;
pub(super) const DEFAULT_AUDIO_CLIP_BEATS: f64 = 4.0;
const MIN_CLIP_DURATION_BEATS: f64 = 0.25;
const SECONDS_PER_MINUTE: f64 = 60.0;
const ALS_WARP_MODE_BEATS: usize = 0;
const ALS_WARP_MODE_TONES: usize = 1;
const ALS_WARP_MODE_TEXTURE: usize = 2;
const ALS_WARP_MODE_REPITCH: usize = 3;
const ALS_WARP_MODE_COMPLEX: usize = 4;
const ALS_WARP_MODE_COMPLEX_PRO: usize = 6;
pub(super) const BEAT_EPSILON: f64 = 1.0e-6;

/// Positioned audio clip extracted from a track's `song {}` timeline or declaration.
#[derive(Debug, Clone)]
pub(super) struct AlsAudioClipSpec {
    pub name: String,
    pub sample_path: String,
    pub start_beat: f64,
    pub end_beat: f64,
    pub from_beat: f64,
    pub loop_len_beats: f64,
    pub loop_enabled: bool,
    pub is_warped: bool,
    pub warp_mode_id: usize,
    pub pitch_coarse: i32,
    pub pitch_fine: f64,
    pub gain_linear: f64,
    pub is_muted: bool,
    pub is_reversed: bool,
    pub warp_markers: Vec<(f64, f64)>,
}

/// Positioned MIDI arrangement clip containing clip-relative `(rel_beat, dur_beats, key, vel)`.
#[derive(Debug, Clone)]
pub(super) struct AlsMidiClipSpec {
    pub name: String,
    pub start_beat: f64,
    pub end_beat: f64,
    pub loop_len_beats: f64,
    pub loop_enabled: bool,
    pub is_muted: bool,
    pub notes: Vec<(f64, f64, u8, u8)>,
}

/// Extracted `song {}` section placement span `(section_name, start_beat, end_beat)`.
#[derive(Debug, Clone)]
pub(super) struct AlsSectionSpan {
    pub name: String,
    pub start_beat: f64,
    pub end_beat: f64,
}

/// Returns `true` when non-comment code in `track_source` declares an audio/warped clip track.
pub(super) fn is_audio_clip_track_source(track_source: &str) -> bool {
    let code = strip_comments_and_strings(track_source);
    contains_ident_call(&code, "Audio")
        || contains_ident_call(&code, "AudioIn")
        || contains_ident_call(&code, "AudioClip")
        || contains_ident_call(&code, "Warp")
        || code.contains(".clip(")
        || code.contains("warp_markers:")
        || code.contains("markers:")
}

fn convert_clip_warp_markers_to_als(
    parsed: &[ClipWarpMarker],
    from_beat: f64,
    dur_beats: f64,
    marker_bpm: f64,
) -> Option<Vec<(f64, f64)>> {
    if parsed.is_empty() {
        return None;
    }
    let safe_bpm = marker_bpm.max(MIN_MIDI_BPM);
    let safe_from = from_beat.max(0.0);
    let mut raw_pairs: Vec<(f64, f64)> = parsed
        .iter()
        .filter(|m| m.source_beat.is_finite() && m.target_beat.is_finite())
        .map(|m| {
            let sec =
                ((safe_from + m.source_beat.max(0.0)) * SECONDS_PER_MINUTE / safe_bpm).max(0.0);
            let beat = m.target_beat.max(0.0);
            (sec, beat)
        })
        .collect();
    if raw_pairs.is_empty() {
        return None;
    }
    raw_pairs.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.total_cmp(&b.0)));

    let mut ordered: Vec<(f64, f64)> = Vec::with_capacity(raw_pairs.len() + 2);
    for (sec, beat) in raw_pairs {
        if let Some(last) = ordered.last_mut() {
            if (beat - last.1).abs() <= BEAT_EPSILON {
                if sec > last.0 {
                    last.0 = sec;
                }
                continue;
            }
            if sec <= last.0 + BEAT_EPSILON {
                continue;
            }
        }
        ordered.push((sec, beat));
    }
    if ordered.len() == 1 {
        let only = ordered[0];
        let sec_start = safe_from * SECONDS_PER_MINUTE / safe_bpm;
        if only.1 > BEAT_EPSILON && sec_start + BEAT_EPSILON < only.0 {
            ordered.insert(0, (sec_start, 0.0));
        }
        if ordered.len() == 1 {
            let end_beat = dur_beats.max(only.1 + MIN_CLIP_DURATION_BEATS);
            let natural_end_sec = (safe_from + end_beat) * SECONDS_PER_MINUTE / safe_bpm;
            let min_next_sec = only.0 + (MIN_CLIP_DURATION_BEATS * SECONDS_PER_MINUTE / safe_bpm);
            ordered.push((natural_end_sec.max(min_next_sec), end_beat));
        }
    }
    (ordered.len() >= 2).then_some(ordered)
}

fn extract_warp_markers_from_expr(expr: &Expression, marker_bpm: f64) -> Vec<ClipWarpMarker> {
    match expr {
        Expression::StringLiteral { value, .. } => parse_clip_warp_markers(value, marker_bpm),
        Expression::ArrayLiteral { elements, .. } => {
            let mut joined = String::new();
            for elem in elements {
                match elem {
                    Expression::StringLiteral { value, .. } => {
                        if !joined.is_empty() {
                            joined.push_str(", ");
                        }
                        joined.push_str(value);
                    }
                    Expression::ArrayLiteral { elements: pair, .. } if pair.len() == 2 => {
                        let coord = |e: &Expression| -> Option<String> {
                            match e {
                                Expression::NumberLiteral { value, unit, .. } => match unit {
                                    Some(u) if !u.is_empty() => Some(format!("{value}{u}")),
                                    _ => Some(format!("{value}")),
                                },
                                Expression::StringLiteral { value, .. } => Some(value.clone()),
                                _ => None,
                            }
                        };
                        if let (Some(src), Some(tgt)) = (coord(&pair[0]), coord(&pair[1])) {
                            if !joined.is_empty() {
                                joined.push_str(", ");
                            }
                            joined.push_str(&src);
                            joined.push_str("->");
                            joined.push_str(&tgt);
                        }
                    }
                    _ => {}
                }
            }
            parse_clip_warp_markers(&joined, marker_bpm)
        }
        Expression::FunctionCall {
            args, named_args, ..
        } => {
            if let Some(map) = named_args {
                for (key, val) in map {
                    if key.eq_ignore_ascii_case("warp_markers")
                        || key.eq_ignore_ascii_case("markers")
                    {
                        let parsed = extract_warp_markers_from_expr(val, marker_bpm);
                        if !parsed.is_empty() {
                            return parsed;
                        }
                    }
                }
            }
            for arg in args {
                let parsed = extract_warp_markers_from_expr(arg, marker_bpm);
                if !parsed.is_empty() {
                    return parsed;
                }
            }
            Vec::new()
        }
        Expression::MethodCall {
            object, named_args, ..
        } => {
            if let Some(map) = named_args {
                for (key, val) in map {
                    if key.eq_ignore_ascii_case("warp_markers")
                        || key.eq_ignore_ascii_case("markers")
                    {
                        let parsed = extract_warp_markers_from_expr(val, marker_bpm);
                        if !parsed.is_empty() {
                            return parsed;
                        }
                    }
                }
            }
            extract_warp_markers_from_expr(object, marker_bpm)
        }
        Expression::BinaryExpression { left, right, .. } => {
            let right_m = extract_warp_markers_from_expr(right, marker_bpm);
            if right_m.is_empty() {
                extract_warp_markers_from_expr(left, marker_bpm)
            } else {
                right_m
            }
        }
        _ => Vec::new(),
    }
}

fn extract_constructor_warp_markers(
    source: &str,
    track_id: &str,
    from_beat: f64,
    dur_beats: f64,
    marker_bpm: f64,
) -> Option<Vec<(f64, f64)>> {
    if !source.contains("warp_markers") && !source.contains("markers") {
        return None;
    }
    let prog = crate::parser::parse_script_lenient(source);
    for stmt in &prog.body {
        let parsed = match stmt {
            Statement::Declaration {
                name, init, config, ..
            } if name.eq_ignore_ascii_case(track_id) => {
                let from_cfg = config.as_ref().and_then(|cfg| {
                    cfg.iter().find_map(|(k, v)| {
                        if k.eq_ignore_ascii_case("warp_markers")
                            || k.eq_ignore_ascii_case("markers")
                        {
                            let m = extract_warp_markers_from_expr(v, marker_bpm);
                            (!m.is_empty()).then_some(m)
                        } else {
                            None
                        }
                    })
                });
                from_cfg.or_else(|| {
                    init.as_ref()
                        .map(|e| extract_warp_markers_from_expr(e, marker_bpm))
                        .filter(|m| !m.is_empty())
                })
            }
            Statement::Assignment { target, value, .. } => match target {
                Expression::Identifier { name, .. } if name.eq_ignore_ascii_case(track_id) => {
                    let m = extract_warp_markers_from_expr(value, marker_bpm);
                    (!m.is_empty()).then_some(m)
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(markers) = parsed
            && let Some(als_pairs) =
                convert_clip_warp_markers_to_als(&markers, from_beat, dur_beats, marker_bpm)
        {
            return Some(als_pairs);
        }
    }
    None
}

fn extract_song_row_warp_markers(
    tr: &SongTrackRow,
    from_beat: f64,
    dur_beats: f64,
    marker_bpm: f64,
) -> Option<Vec<(f64, f64)>> {
    let raw_val = tr.props.iter().find_map(|entry| match &entry.prop {
        SongClipProp::Custom { key, val }
            if key.eq_ignore_ascii_case("warp_markers") || key.eq_ignore_ascii_case("markers") =>
        {
            Some(val.as_str())
        }
        _ => None,
    })?;
    let parsed = parse_clip_warp_markers(raw_val, marker_bpm);
    convert_clip_warp_markers_to_als(&parsed, from_beat, dur_beats, marker_bpm)
}

/// Extracts `(sec_time, beat_time)` warp marker pairs from a track's source code.
pub(super) fn extract_track_warp_markers(
    track_source: &str,
    bpm: f64,
    default_beats: f64,
) -> Vec<(f64, f64)> {
    let mut markers = Vec::new();
    if let Some(m_idx) = track_source.find("markers:") {
        let after = &track_source[m_idx + "markers:".len()..];
        if let Some(open_b) = after.find('[')
            && let Some(close_b) = after[open_b..].find(']')
        {
            let inner = &after[open_b + 1..open_b + close_b];
            for item in inner.split(',') {
                let clean = item.trim();
                if let Some((sec_s, beat_s)) = clean
                    .strip_prefix('(')
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| s.split_once(':'))
                    .or_else(|| clean.split_once("->"))
                    .or_else(|| clean.split_once(':'))
                {
                    let sec_num = sec_s
                        .trim()
                        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.')
                        .parse::<f64>();
                    let beat_num = beat_s
                        .trim()
                        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.')
                        .parse::<f64>();
                    if let (Ok(sec), Ok(beat)) = (sec_num, beat_num)
                        && sec.is_finite()
                        && beat.is_finite()
                    {
                        markers.push((sec.max(0.0), beat.max(0.0)));
                    }
                }
            }
        }
    }
    if markers.is_empty() {
        let end_beat = default_beats.max(MIN_CLIP_DURATION_BEATS);
        let sec_end = end_beat * SECONDS_PER_MINUTE / bpm.max(MIN_MIDI_BPM);
        markers.push((0.0, 0.0));
        markers.push((sec_end, end_beat));
    }
    markers
}

fn map_warp_mode_tag(raw: Option<&str>) -> (bool, usize) {
    let Some(text) = raw else {
        return (true, ALS_WARP_MODE_BEATS);
    };
    let clean = text.trim().trim_start_matches('#').to_ascii_lowercase();
    match clean.as_str() {
        "off" | "false" | "none" => (false, ALS_WARP_MODE_BEATS),
        "tones" | "tone" => (true, ALS_WARP_MODE_TONES),
        "texture" | "grain" => (true, ALS_WARP_MODE_TEXTURE),
        "repitch" => (true, ALS_WARP_MODE_REPITCH),
        "complex" => (true, ALS_WARP_MODE_COMPLEX),
        "complex_pro" | "complexpro" | "pro" => (true, ALS_WARP_MODE_COMPLEX_PRO),
        _ => (true, ALS_WARP_MODE_BEATS),
    }
}

fn extract_constructor_warp_mode(source: &str) -> Option<String> {
    let idx = source.find("warp:")?;
    let after = source[idx + "warp:".len()..].trim_start();
    let token: String = after
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '#')
        .collect();
    if token.is_empty() { None } else { Some(token) }
}

fn parse_pitch_semitones(raw: Option<&str>) -> (i32, f64) {
    let Some(text) = raw else {
        return (0, 0.0);
    };
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let is_cents = lower.ends_with("cents") || lower.ends_with("cent") || lower.ends_with("ct");
    let num_part = trimmed.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.');
    let Ok(val) = num_part.trim().parse::<f64>() else {
        return (0, 0.0);
    };
    if !val.is_finite() {
        return (0, 0.0);
    }
    let total_st = if is_cents { val / 100.0 } else { val };
    let coarse = total_st.round().clamp(-48.0, 48.0) as i32;
    let fine_cents = ((total_st - f64::from(coarse)) * 100.0).clamp(-50.0, 50.0);
    (coarse, fine_cents)
}

pub(super) fn find_constructor_sample_path(source: &str, track_id: &str) -> Option<String> {
    let chain = match crate::lens::devices::extract_track_device_chain(source, track_id) {
        Ok(chain) => chain,
        Err(err) => {
            tracing::trace!(track_id, error = %err, "No device chain during SampleRef lookup");
            return None;
        }
    };
    match crate::lexer::Lexer::new(&chain.base_constructor).tokenize() {
        Ok(tokens) => tokens
            .into_iter()
            .find(|t| t.token_type == crate::types::TokenType::String)
            .map(|t| t.value.trim_matches('"').trim().to_string())
            .filter(|s| !s.is_empty()),
        Err(err) => {
            tracing::trace!(track_id, error = %err, "Non-tokenizable constructor in SampleRef lookup");
            None
        }
    }
}

pub(super) fn has_audio_clip_rows_in_source(source: &str, track_id: &str) -> bool {
    let prog = crate::parser::parse_script_lenient(source);
    for stmt in &prog.body {
        if let Statement::Song(sb) = stmt {
            for row in &sb.rows {
                if let SongRow::Track(tr) = row
                    && tr.track.eq_ignore_ascii_case(track_id)
                    && let SongClipContent::AudioFile(ref path) = tr.content
                    && !path.trim().is_empty()
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Collects positioned [`AlsAudioClipSpec`] clips for `track_id` from `song {}` rows and stem source.
pub(super) fn collect_track_audio_clips(
    workspace: &TonaWorkspace,
    track_id: &str,
    track_src: &str,
    bpm: f64,
    beats_per_bar: f64,
    loop_length_beats: f64,
) -> Vec<AlsAudioClipSpec> {
    let safe_bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let ctor_warp = extract_constructor_warp_mode(track_src)
        .or_else(|| extract_constructor_warp_mode(&workspace.master_source));
    let custom_markers_present = track_src.contains("markers:");
    let mut clips: Vec<AlsAudioClipSpec> = Vec::new();

    for source in [track_src, workspace.master_source.as_str()] {
        if source.trim().is_empty() {
            continue;
        }
        let prog = crate::parser::parse_script_lenient(source);
        for stmt in &prog.body {
            let Statement::Song(sb) = stmt else { continue };
            for row in &sb.rows {
                let SongRow::Track(tr) = row else { continue };
                if !tr.track.eq_ignore_ascii_case(track_id) {
                    continue;
                }
                let SongClipContent::AudioFile(ref raw_path) = tr.content else {
                    continue;
                };
                let sample_path = raw_path.trim();
                if sample_path.is_empty() {
                    continue;
                }
                let start_beat = tr.pos.to_beats(safe_bpb).max(0.0);
                let dur_beats = tr
                    .dur()
                    .map_or(safe_bpb, |d| d.to_beats_with_bpm(safe_bpb, bpm))
                    .max(MIN_CLIP_DURATION_BEATS);
                let end_beat = start_beat + dur_beats;
                if clips.iter().any(|c| {
                    c.sample_path == sample_path && (c.start_beat - start_beat).abs() < BEAT_EPSILON
                }) {
                    continue;
                }
                let from_beat = tr
                    .from_offset()
                    .map_or(0.0, |d| d.to_beats_with_bpm(safe_bpb, bpm))
                    .max(0.0);
                let loop_opt = tr.loop_dur().map(|d| {
                    d.to_beats_with_bpm(safe_bpb, bpm)
                        .max(MIN_CLIP_DURATION_BEATS)
                });
                let clip_bpm = tr.bpm().filter(|b| b.is_finite() && *b >= MIN_MIDI_BPM);
                let marker_bpm = clip_bpm.unwrap_or(bpm).max(MIN_MIDI_BPM);
                let warp_markers =
                    extract_song_row_warp_markers(tr, from_beat, dur_beats, marker_bpm)
                        .or_else(|| {
                            extract_constructor_warp_markers(
                                track_src, track_id, from_beat, dur_beats, marker_bpm,
                            )
                        })
                        .or_else(|| {
                            extract_constructor_warp_markers(
                                &workspace.master_source,
                                track_id,
                                from_beat,
                                dur_beats,
                                marker_bpm,
                            )
                        })
                        .unwrap_or_else(|| {
                            if custom_markers_present {
                                extract_track_warp_markers(track_src, marker_bpm, dur_beats)
                            } else {
                                let sec_start = from_beat * SECONDS_PER_MINUTE / marker_bpm;
                                let sec_end =
                                    (from_beat + dur_beats) * SECONDS_PER_MINUTE / marker_bpm;
                                alloc::vec![(sec_start, 0.0), (sec_end, dur_beats)]
                            }
                        });
                let (is_warped, warp_mode_id) =
                    map_warp_mode_tag(tr.warp().or(ctor_warp.as_deref()));
                let (pitch_coarse, pitch_fine) = parse_pitch_semitones(tr.pitch());
                let gain_linear = tr
                    .gain_db()
                    .map_or(1.0, |db| db_to_als_linear_volume(db as f32));
                let default_name = sample_path
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(sample_path);
                clips.push(AlsAudioClipSpec {
                    name: tr
                        .name()
                        .map_or_else(|| String::from(default_name), String::from),
                    sample_path: String::from(sample_path),
                    start_beat,
                    end_beat,
                    from_beat,
                    loop_len_beats: loop_opt.unwrap_or(dur_beats),
                    loop_enabled: loop_opt.is_some(),
                    is_warped,
                    warp_mode_id,
                    pitch_coarse,
                    pitch_fine,
                    gain_linear,
                    is_muted: tr.is_muted(),
                    is_reversed: tr.is_reversed(),
                    warp_markers,
                });
            }
        }
    }

    if clips.is_empty() {
        let fallback_path = find_constructor_sample_path(track_src, track_id)
            .or_else(|| find_constructor_sample_path(&workspace.master_source, track_id))
            .unwrap_or_else(|| format!("samples/{track_id}.wav"));
        let default_dur = loop_length_beats.max(DEFAULT_AUDIO_CLIP_BEATS);
        let safe_bpm = bpm.max(MIN_MIDI_BPM);
        let markers =
            extract_constructor_warp_markers(track_src, track_id, 0.0, default_dur, safe_bpm)
                .or_else(|| {
                    extract_constructor_warp_markers(
                        &workspace.master_source,
                        track_id,
                        0.0,
                        default_dur,
                        safe_bpm,
                    )
                })
                .unwrap_or_else(|| extract_track_warp_markers(track_src, safe_bpm, default_dur));
        let clip_end = markers
            .iter()
            .map(|&(_, b)| b)
            .fold(loop_length_beats, f64::max)
            .max(DEFAULT_AUDIO_CLIP_BEATS);
        let (is_warped, warp_mode_id) = map_warp_mode_tag(ctor_warp.as_deref());
        let name = fallback_path
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(track_id)
            .to_string();
        clips.push(AlsAudioClipSpec {
            name,
            sample_path: fallback_path,
            start_beat: 0.0,
            end_beat: clip_end,
            from_beat: 0.0,
            loop_len_beats: clip_end,
            loop_enabled: true,
            is_warped,
            warp_mode_id,
            pitch_coarse: 0,
            pitch_fine: 0.0,
            gain_linear: 1.0,
            is_muted: false,
            is_reversed: false,
            warp_markers: markers,
        });
    }

    clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    clips
}

/// Extracts ordered `song {}` section placement spans across the arrangement timeline.
pub(super) fn extract_arrangement_section_spans(
    master_source: &str,
    beats_per_bar: f64,
    bpm: f64,
) -> Vec<AlsSectionSpan> {
    let safe_bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let lens = crate::lens::extract_document_lens(master_source);
    let mut sec_durs: BTreeMap<String, f64> = BTreeMap::new();
    for sec in &lens.sections {
        let clean = sec.name.trim_start_matches('#').to_string();
        if sec.duration_beats.is_finite() && sec.duration_beats > 0.0 {
            sec_durs.insert(clean, sec.duration_beats);
        }
    }
    let prog = crate::parser::parse_script_lenient(master_source);
    let mut spans: Vec<AlsSectionSpan> = Vec::new();
    let mut cursor_beat = 0.0_f64;

    for stmt in &prog.body {
        let Statement::Song(sb) = stmt else { continue };
        for row in &sb.rows {
            let SongRow::Section(sr) = row else { continue };
            let clean_name = sr.section_name.trim_start_matches('#').to_string();
            let start = sr
                .pos
                .as_ref()
                .map_or(cursor_beat, |p| p.to_beats(safe_bpb))
                .max(0.0);
            let unit_dur = sr
                .dur
                .as_ref()
                .map(|d| d.to_beats_with_bpm(safe_bpb, bpm))
                .or_else(|| sec_durs.get(&clean_name).copied())
                .unwrap_or(safe_bpb * 4.0)
                .max(MIN_CLIP_DURATION_BEATS);
            let repeats = sr.repeats.max(1);
            for rep in 0..repeats {
                let rep_start = start + f64::from(rep) * unit_dur;
                let rep_end = rep_start + unit_dur;
                spans.push(AlsSectionSpan {
                    name: clean_name.clone(),
                    start_beat: rep_start,
                    end_beat: rep_end,
                });
                cursor_beat = cursor_beat.max(rep_end);
            }
        }
    }

    if spans.is_empty() && !lens.sections.is_empty() {
        let mut beat = 0.0_f64;
        for sec in &lens.sections {
            let dur = sec.duration_beats.max(MIN_CLIP_DURATION_BEATS);
            spans.push(AlsSectionSpan {
                name: sec.name.trim_start_matches('#').to_string(),
                start_beat: beat,
                end_beat: beat + dur,
            });
            beat += dur;
        }
    }

    spans.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    spans
}

/// Partitions scheduled MIDI notes into accurate arrangement-positioned [`AlsMidiClipSpec`] clips.
pub(super) fn build_track_midi_clips(
    master_source: &str,
    track_id: &str,
    section_spans: &[AlsSectionSpan],
    scheduled: &[(f64, f64, u8, u8)],
    beats_per_bar: f64,
    bpm: f64,
    loop_length_beats: f64,
) -> Vec<AlsMidiClipSpec> {
    if scheduled.is_empty() {
        return Vec::new();
    }
    let safe_bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };

    // Collect explicit per-track `song { <track> <pos> #sec ... }` windows first.
    let mut windows: Vec<(String, f64, f64, Option<f64>, bool)> = Vec::new();
    let prog = crate::parser::parse_script_lenient(master_source);
    let mut sec_durs: BTreeMap<String, f64> = BTreeMap::new();
    for sp in section_spans {
        sec_durs
            .entry(sp.name.clone())
            .or_insert_with(|| (sp.end_beat - sp.start_beat).max(MIN_CLIP_DURATION_BEATS));
    }
    for stmt in &prog.body {
        let Statement::Song(sb) = stmt else { continue };
        for row in &sb.rows {
            let SongRow::Track(tr) = row else { continue };
            if !tr.track.eq_ignore_ascii_case(track_id) {
                continue;
            }
            let label = match &tr.content {
                SongClipContent::SectionRef(s) => s.trim_start_matches('#').to_string(),
                SongClipContent::PatternOrFn(s) => s.clone(),
                _ => continue,
            };
            let start = tr.pos.to_beats(safe_bpb).max(0.0);
            let dur = tr
                .dur()
                .map(|d| d.to_beats_with_bpm(safe_bpb, bpm))
                .or_else(|| sec_durs.get(&label).copied())
                .unwrap_or(safe_bpb * 4.0)
                .max(MIN_CLIP_DURATION_BEATS);
            let loop_len = tr.loop_dur().map(|d| {
                d.to_beats_with_bpm(safe_bpb, bpm)
                    .max(MIN_CLIP_DURATION_BEATS)
            });
            let clip_name = tr.name().map_or(label, String::from);
            windows.push((clip_name, start, start + dur, loop_len, tr.is_muted()));
        }
    }

    if windows.is_empty() && section_spans.len() >= 2 {
        for sp in section_spans {
            windows.push((sp.name.clone(), sp.start_beat, sp.end_beat, None, false));
        }
    }

    if windows.is_empty()
        && let Some(sp) = section_spans.first()
        && sp.start_beat > BEAT_EPSILON
    {
        windows.push((sp.name.clone(), sp.start_beat, sp.end_beat, None, false));
    }

    if windows.is_empty() {
        let clip_end = scheduled
            .iter()
            .map(|&(t, d, _, _)| t + d)
            .fold(loop_length_beats, f64::max)
            .max(DEFAULT_AUDIO_CLIP_BEATS);
        let clip_name = section_spans
            .first()
            .map_or_else(|| String::from(track_id), |s| s.name.clone());
        return alloc::vec![AlsMidiClipSpec {
            name: clip_name,
            start_beat: 0.0,
            end_beat: clip_end,
            loop_len_beats: clip_end,
            loop_enabled: true,
            is_muted: false,
            notes: scheduled.to_vec(),
        }];
    }

    windows.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut consumed = alloc::vec![false; scheduled.len()];
    let mut clips: Vec<AlsMidiClipSpec> = Vec::new();
    for (name, start, end, loop_opt, is_muted) in windows {
        let mut rel_notes = Vec::new();
        for (idx, &(beat_time, dur_beats, midi_key, vel_u8)) in scheduled.iter().enumerate() {
            if !consumed[idx] && beat_time + BEAT_EPSILON >= start && beat_time < end - BEAT_EPSILON
            {
                consumed[idx] = true;
                let rel_start = (beat_time - start).max(0.0);
                let clamped_dur = dur_beats.min((end - beat_time).max(0.0625));
                rel_notes.push((rel_start, clamped_dur, midi_key, vel_u8));
            }
        }
        if !rel_notes.is_empty() {
            let clip_dur = (end - start).max(MIN_CLIP_DURATION_BEATS);
            clips.push(AlsMidiClipSpec {
                name,
                start_beat: start,
                end_beat: end,
                loop_len_beats: loop_opt.unwrap_or(clip_dur),
                loop_enabled: loop_opt.is_some(),
                is_muted,
                notes: rel_notes,
            });
        }
    }

    // Preserve any trailing notes that fell outside declared windows in a trailing clip.
    let leftover: Vec<(f64, f64, u8, u8)> = scheduled
        .iter()
        .enumerate()
        .filter_map(|(i, n)| (!consumed[i]).then_some(*n))
        .collect();
    if !leftover.is_empty() {
        let first_beat = leftover
            .iter()
            .map(|n| n.0)
            .fold(f64::INFINITY, f64::min)
            .max(0.0);
        let clip_start = (first_beat / safe_bpb).floor() * safe_bpb;
        let clip_end = leftover
            .iter()
            .map(|&(t, d, _, _)| t + d)
            .fold(clip_start + safe_bpb, f64::max);
        let rel_notes = leftover
            .into_iter()
            .map(|(t, d, k, v)| ((t - clip_start).max(0.0), d, k, v))
            .collect();
        clips.push(AlsMidiClipSpec {
            name: String::from(track_id),
            start_beat: clip_start,
            end_beat: clip_end,
            loop_len_beats: (clip_end - clip_start).max(MIN_CLIP_DURATION_BEATS),
            loop_enabled: false,
            is_muted: false,
            notes: rel_notes,
        });
    }

    clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    clips
}

/// Serializes a Live 12 `<SampleRef><FileRef>` block with valid relative/name/duration metadata.
pub(super) fn push_als_sample_ref_xml(
    xml: &mut String,
    sample_path: &str,
    duration_beats: f64,
    bpm: f64,
    indent: &str,
) {
    let trimmed = sample_path.trim();
    let rel_path = if trimmed.is_empty() {
        "samples/clip.wav"
    } else {
        trimmed
    };
    let file_name = rel_path
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(rel_path);
    let dur_secs =
        duration_beats.max(MIN_CLIP_DURATION_BEATS) * SECONDS_PER_MINUTE / bpm.max(MIN_MIDI_BPM);
    let default_frames = ((dur_secs * (DEFAULT_SAMPLE_RATE_HZ as f64)).round() as usize).max(1);

    xml.push_str(indent);
    xml.push_str("<SampleRef>\n");
    xml.push_str(indent);
    xml.push_str("  <FileRef>\n");
    xml.push_str(indent);
    xml.push_str("    <RelativePathType Value=\"3\" />\n");
    xml.push_str(indent);
    xml.push_str("    <RelativePath Value=\"");
    push_xml_escaped(xml, rel_path);
    xml.push_str("\" />\n");
    xml.push_str(indent);
    xml.push_str("    <Path Value=\"");
    push_xml_escaped(xml, rel_path);
    xml.push_str("\" />\n");
    xml.push_str(indent);
    xml.push_str("    <Name Value=\"");
    push_xml_escaped(xml, file_name);
    xml.push_str("\" />\n");
    xml.push_str(indent);
    xml.push_str("    <Type Value=\"1\" />\n");
    xml.push_str(indent);
    xml.push_str("    <OriginalFileSize Value=\"0\" />\n");
    xml.push_str(indent);
    xml.push_str("    <OriginalCrc Value=\"0\" />\n");
    xml.push_str(indent);
    xml.push_str("  </FileRef>\n");
    xml.push_str(indent);
    xml.push_str("  <SourceContext />\n");
    xml.push_str(indent);
    xml.push_str("  <SampleUsageHint Value=\"0\" />\n");
    xml.push_str(indent);
    xml.push_str("  <DefaultDuration Value=\"");
    push_u32_str(xml, default_frames);
    xml.push_str("\" />\n");
    xml.push_str(indent);
    xml.push_str("  <DefaultSampleRate Value=\"");
    push_u32_str(xml, DEFAULT_SAMPLE_RATE_HZ);
    xml.push_str("\" />\n");
    xml.push_str(indent);
    xml.push_str("</SampleRef>\n");
}

fn push_als_beat_attr(xml: &mut String, beat: f64) {
    if beat.fract().abs() < BEAT_EPSILON && beat >= 0.0 {
        push_u32_str(xml, beat.round() as usize);
    } else {
        push_f64_fixed(xml, beat, 3);
    }
}

/// Serializes an `<AudioClip>` element with unique monotonic IDs, `<SampleRef>`, and `<WarpMarkers>`.
pub(super) fn push_als_audio_clip_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    clip: &AlsAudioClipSpec,
    bpm: f64,
) {
    let clip_id = ids.alloc();
    let clip_dur = (clip.end_beat - clip.start_beat).max(MIN_CLIP_DURATION_BEATS);
    xml.push_str("                  <AudioClip Id=\"");
    push_u32_str(xml, clip_id);
    xml.push_str("\" Time=\"");
    push_als_beat_attr(xml, clip.start_beat);
    xml.push_str("\">\n                    <LomId Value=\"0\" />\n                    <CurrentStart Value=\"");
    push_f64_fixed(xml, clip.start_beat, 3);
    xml.push_str("\" />\n                    <CurrentEnd Value=\"");
    push_f64_fixed(xml, clip.end_beat, 3);
    xml.push_str("\" />\n                    <Loop>\n                      <LoopStart Value=\"");
    push_f64_fixed(xml, clip.from_beat, 3);
    xml.push_str("\" />\n                      <LoopEnd Value=\"");
    push_f64_fixed(xml, clip.from_beat + clip.loop_len_beats, 3);
    xml.push_str("\" />\n                      <StartRelative Value=\"0\" />\n                      <LoopOn Value=\"");
    xml.push_str(if clip.loop_enabled { "true" } else { "false" });
    xml.push_str("\" />\n                    </Loop>\n                    <Name Value=\"");
    push_xml_escaped(xml, &clip.name);
    xml.push_str("\" />\n                    <Disabled Value=\"");
    xml.push_str(if clip.is_muted { "true" } else { "false" });
    xml.push_str("\" />\n                    <IsWarped Value=\"");
    xml.push_str(if clip.is_warped { "true" } else { "false" });
    xml.push_str("\" />\n                    <WarpMode Value=\"");
    push_u32_str(xml, clip.warp_mode_id);
    xml.push_str("\" />\n                    <PitchCoarse Value=\"");
    super::push_fmt(xml, format_args!("{}", clip.pitch_coarse));
    xml.push_str("\" />\n                    <PitchFine Value=\"");
    push_f64_fixed(xml, clip.pitch_fine, 2);
    xml.push_str("\" />\n                    <SampleVolume Value=\"");
    push_f64_fixed(xml, clip.gain_linear, 6);
    xml.push_str("\" />\n                    <Reverse Value=\"");
    xml.push_str(if clip.is_reversed { "true" } else { "false" });
    xml.push_str("\" />\n");
    push_als_sample_ref_xml(
        xml,
        &clip.sample_path,
        clip_dur,
        bpm,
        "                    ",
    );
    xml.push_str("                    <WarpMarkers>\n");
    for &(sec_t, beat_t) in &clip.warp_markers {
        let marker_id = ids.alloc();
        xml.push_str("                      <WarpMarker Id=\"");
        push_u32_str(xml, marker_id);
        xml.push_str("\" SecTime=\"");
        push_f64_fixed(xml, sec_t, 3);
        xml.push_str("\" BeatTime=\"");
        push_f64_fixed(xml, beat_t, 3);
        xml.push_str("\" />\n");
    }
    xml.push_str("                    </WarpMarkers>\n                  </AudioClip>\n");
}

/// Serializes a `<MidiClip>` element with unique monotonic IDs and grouped `<KeyTrack>` notes.
pub(super) fn push_als_midi_clip_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    clip: &AlsMidiClipSpec,
) {
    let clip_id = ids.alloc();
    let mut by_key: BTreeMap<u8, Vec<(f64, f64, u8)>> = BTreeMap::new();
    for &(rel_beat, dur_beats, midi_note, vel_u8) in &clip.notes {
        by_key
            .entry(midi_note)
            .or_default()
            .push((rel_beat, dur_beats, vel_u8));
    }
    xml.push_str("                  <MidiClip Id=\"");
    push_u32_str(xml, clip_id);
    xml.push_str("\" Time=\"");
    push_als_beat_attr(xml, clip.start_beat);
    xml.push_str("\">\n                    <LomId Value=\"0\" />\n                    <CurrentStart Value=\"");
    push_f64_fixed(xml, clip.start_beat, 3);
    xml.push_str("\" />\n                    <CurrentEnd Value=\"");
    push_f64_fixed(xml, clip.end_beat, 3);
    xml.push_str("\" />\n                    <Loop>\n                      <LoopStart Value=\"0\" />\n                      <LoopEnd Value=\"");
    push_f64_fixed(xml, clip.loop_len_beats, 3);
    xml.push_str("\" />\n                      <StartRelative Value=\"0\" />\n                      <LoopOn Value=\"");
    xml.push_str(if clip.loop_enabled { "true" } else { "false" });
    xml.push_str("\" />\n                    </Loop>\n                    <Name Value=\"");
    push_xml_escaped(xml, &clip.name);
    xml.push_str("\" />\n                    <Disabled Value=\"");
    xml.push_str(if clip.is_muted { "true" } else { "false" });
    xml.push_str("\" />\n                    <Notes>\n                      <KeyTracks>\n");
    let mut next_note_id = 0usize;
    for (midi_key, key_notes) in by_key {
        let kt_id = ids.alloc();
        xml.push_str("                        <KeyTrack Id=\"");
        push_u32_str(xml, kt_id);
        xml.push_str("\">\n                          <Notes>\n");
        for (rel_beat, dur_beats, vel_u8) in key_notes {
            next_note_id = next_note_id.saturating_add(1);
            xml.push_str("                            <MidiNoteEvent Time=\"");
            push_f64_fixed(xml, rel_beat, 3);
            xml.push_str("\" Duration=\"");
            push_f64_fixed(xml, dur_beats, 3);
            xml.push_str("\" Velocity=\"");
            push_u32_str(xml, usize::from(vel_u8));
            xml.push_str("\" MidiKey=\"");
            push_u32_str(xml, usize::from(midi_key));
            xml.push_str("\" NoteId=\"");
            push_u32_str(xml, next_note_id);
            xml.push_str("\" />\n");
        }
        xml.push_str(
            "                          </Notes>\n                          <MidiKey Value=\"",
        );
        push_u32_str(xml, usize::from(midi_key));
        xml.push_str("\" />\n                        </KeyTrack>\n");
    }
    xml.push_str(
        "                      </KeyTracks>\n                    </Notes>\n                  </MidiClip>\n",
    );
}
