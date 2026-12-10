//! Arrangement `song { ... }` block AST mutations, loop region, and automation lane surgical updates.

pub mod audio_clip_ops;
pub mod clip_resolution;
pub(in crate::lens::workspace) mod clip_targeting;
pub mod color_palette;
pub(in crate::lens::workspace) mod consolidate;
pub mod cross_track_section;
pub mod meter_map;
pub(in crate::lens::workspace) mod row_mutations;
pub mod top_level_materialize;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

#[cfg(feature = "server")]
pub use self::row_mutations::apply_timeline_clip_mutation_to_source;
use self::{
    audio_clip_ops::extract_clip_properties_patch,
    clip_resolution::SongTrackRef,
    clip_targeting::{detach_track_if_uncovered, ensure_target_track_row_ext},
    cross_track_section::materialize_cross_track_section_clip,
    row_mutations::mutate_song_track_row_by_spec,
    top_level_materialize::try_materialize_top_level_patterns_into_main_section,
};
pub use self::{
    audio_clip_ops::{
        AudioStemPlacement, CanonicalWarpMode, ClipPropertiesPatch, audio_sample_basename,
        is_audio_file_literal, place_audio_clip_on_timeline_in_source,
        place_multi_stem_audio_clips_in_source,
    },
    color_palette::{canonicalize_tona_color_name, color_tag_to_hex, escape_tona_quoted_str},
    consolidate::consolidate_track_clips_in_source,
    meter_map::{LensMeterMap, LensMeterSegment},
    row_mutations::{
        SILENCE_CLIP_WAV_REL_PATH, create_empty_lane_clip_in_source, encode_silent_clip_wav_bytes,
    },
};
use super::{super::TonaDocumentLens, song_track_overlap::resolve_overlaps};
pub use crate::evaluator::bounce::{
    ConsolidatedAudioClipResult, consolidate_audio_or_mixed_clips_with_samples,
};

pub(super) const DEFAULT_FADE_CURVE_TAG: &str = "#exp";
const VALID_METER_DENOMINATORS: [u8; 6] = [1, 2, 4, 8, 16, 32];
const SONG_LANE_METER: &str = "meter";

/// Locates the byte span `(start_byte, end_byte)` of the `song { ... }` block in `source`.
#[must_use]
pub fn find_song_block_span(source: &str) -> Option<(usize, usize)> {
    match crate::parse_script(source) {
        Ok(prog) => {
            if let Some(sb) = prog.body.iter().find_map(|s| match s {
                crate::types::ast::Statement::Song(b) => Some(b),
                _ => None,
            }) && let Some(span) = sb.span
            {
                return Some(span);
            }
        }
        Err(diags) => {
            tracing::debug!(
                error_count = diags.len(),
                "find_song_block_span fell back to brace scanner"
            );
        }
    }
    let p = source.find("song")?;
    let b = source[p..].find('{')?;
    let mut depth = 0;
    for (i, c) in source[p + b..].char_indices() {
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth -= 1;
            if depth == 0 {
                return Some((p, p + b + i + 1));
            }
        }
    }
    None
}

/// Materializes a default `song { #intro ... }` block from `lens.sections` when omitted.
#[must_use]
pub fn materialize_default_song_block(source: &str, lens: &TonaDocumentLens) -> String {
    let rows: Vec<String> = lens
        .sections
        .iter()
        .map(|s| format!("    #{}", s.name.trim_start_matches('#')))
        .collect();
    let song_block = format!(
        r#"song {{
{}
}}
"#,
        rows.join("\n")
    );
    let trimmed = source.trim_end();
    if trimmed.is_empty() {
        song_block
    } else {
        format!("{trimmed}\n\n{song_block}")
    }
}

/// Converts a 1-based bar floating-point value to a canonical [`crate::ast::SongTimePos`].
#[must_use]
pub fn bar_f64_to_song_time_pos(bar_f64: f64, beats_per_bar: f64) -> crate::ast::SongTimePos {
    let bpb = if beats_per_bar <= 0.0 {
        4.0
    } else {
        beats_per_bar
    };
    let total_beats = ((bar_f64 - 1.0).max(0.0)) * bpb;
    LensMeterMap::constant(bpb).beats_to_song_time_pos(total_beats)
}

fn fmt_dur(d: &crate::ast::SongDuration) -> String {
    let raw_unit = d.unit.trim_start_matches('.');
    let unit = if (d.value - 1.0).abs() < 1e-4 {
        match raw_unit {
            "bars" => "bar",
            "beats" => "beat",
            other => other,
        }
    } else {
        raw_unit
    };
    if (d.value - d.value.round()).abs() < 1e-6 {
        format!("{}{unit}", d.value.round() as i64)
    } else {
        format!("{}{unit}", d.value)
    }
}

fn fmt_pos(p: &crate::ast::SongTimePos) -> String {
    let base = p
        .beat
        .map_or_else(|| format!("{}", p.bar), |b| format!("{}.{b}", p.bar));
    p.offset.as_ref().map_or_else(
        || base.clone(),
        |o| {
            let raw_unit = o.unit.trim_start_matches('.');
            let unit = if (o.value - 1.0).abs() < 1e-4 {
                match raw_unit {
                    "bars" => "bar",
                    "beats" => "beat",
                    other => other,
                }
            } else {
                raw_unit
            };
            format!("{base} + {}{unit}", o.value)
        },
    )
}

fn format_section_row(sec: &crate::ast::SongSectionRow) -> String {
    let mut tokens = Vec::new();
    if let Some(pos) = &sec.pos {
        tokens.push(fmt_pos(pos));
    }
    tokens.push(format!("#{}", sec.section_name.trim_start_matches('#')));
    if sec.repeats > 1 {
        tokens.push(format!("x{}", sec.repeats));
    }
    if let Some(dur) = &sec.dur {
        tokens.push(format!("dur: {}", fmt_dur(dur)));
    }
    if let Some(from_d) = sec.from_offset() {
        tokens.push(format!("from: {}", fmt_dur(from_d)));
    }
    if let Some(loop_d) = sec.loop_dur() {
        tokens.push(format!("loop: {}", fmt_dur(loop_d)));
    }
    if let Some(g) = sec.gain_db() {
        tokens.push(if g.fract().abs() < 1e-4 {
            format!("gain: {}db", g as i32)
        } else {
            format!("gain: {g:.1}db")
        });
    }
    if let Some((d, curve)) = sec.fade_in() {
        let c_str = curve
            .filter(|c| !c.trim_start_matches('#').eq_ignore_ascii_case("smooth"))
            .map_or(String::new(), |c| {
                format!(" #{}", c.trim_start_matches('#'))
            });
        tokens.push(format!("fade_in: {}{c_str}", fmt_dur(d)));
    }
    if let Some((d, curve)) = sec.fade_out() {
        let c_str = curve
            .filter(|c| !c.trim_start_matches('#').eq_ignore_ascii_case("smooth"))
            .map_or(String::new(), |c| {
                format!(" #{}", c.trim_start_matches('#'))
            });
        tokens.push(format!("fade_out: {}{c_str}", fmt_dur(d)));
    }
    if sec.is_muted() {
        tokens.push(String::from("mute"));
    }
    if let Some(col) = sec.color() {
        tokens.push(format!("color: #{}", canonicalize_tona_color_name(col)));
    }
    if let Some(morph) = &sec.morph {
        tokens.push(format!("morph: {}", fmt_dur(morph)));
    }
    append_custom_clip_props(&mut tokens, &sec.props);
    format!("    {}", tokens.join(" "))
}

fn format_custom_clip_prop_value(val: &str) -> String {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return String::from("\"\"");
    }
    let is_bare_tag = trimmed.starts_with('#')
        && trimmed.len() > 1
        && trimmed[1..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let is_bare_ident = trimmed
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let dot_count = trimmed.bytes().filter(|&b| b == b'.').count();
    let is_bare_unsigned_num = trimmed.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && dot_count <= 1
        && !trimmed.ends_with('.')
        && trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if is_bare_tag || is_bare_ident || is_bare_unsigned_num {
        String::from(trimmed)
    } else {
        format!("\"{}\"", escape_tona_quoted_str(trimmed))
    }
}

const CANONICAL_CUSTOM_CLIP_PROP_KEYS: [&str; 5] = [
    "transition",
    "warp_markers",
    "markers",
    "crossfade",
    "xfade",
];

fn append_custom_clip_props(out: &mut Vec<String>, entries: &[crate::ast::SongClipPropEntry]) {
    for entry in entries {
        if let crate::ast::SongClipProp::Custom { key, val } = &entry.prop {
            let clean_key = key.trim();
            if CANONICAL_CUSTOM_CLIP_PROP_KEYS
                .iter()
                .any(|allowed| clean_key.eq_ignore_ascii_case(allowed))
            {
                out.push(format!(
                    "{clean_key}: {}",
                    format_custom_clip_prop_value(val)
                ));
            }
        }
    }
}

fn format_track_row(t: &crate::ast::SongTrackRow) -> String {
    let mut props = Vec::new();
    if let Some(f) = t.from_offset() {
        props.push(format!("from: {}", fmt_dur(f)));
    }
    if let Some(d) = t.dur() {
        props.push(format!("dur: {}", fmt_dur(d)));
    }
    if let Some(l) = t.loop_dur() {
        if l.value > 0.0 {
            props.push(format!("loop: {}", fmt_dur(l)));
        } else {
            props.push(String::from("loop: 1bar"));
        }
    }
    if let Some(g) = t.gain_db()
        && g.abs() >= 1e-4
    {
        props.push(if g.fract().abs() < 1e-4 {
            format!("gain: {}db", g as i32)
        } else {
            format!("gain: {g:.1}db")
        });
    }
    if let Some((d, curve)) = t.fade_in() {
        let c_str = curve
            .filter(|c| !c.trim_start_matches('#').eq_ignore_ascii_case("smooth"))
            .map_or(String::new(), |c| {
                format!(" #{}", c.trim_start_matches('#'))
            });
        props.push(format!("fade_in: {}{c_str}", fmt_dur(d)));
    }
    if let Some((d, curve)) = t.fade_out() {
        let c_str = curve
            .filter(|c| !c.trim_start_matches('#').eq_ignore_ascii_case("smooth"))
            .map_or(String::new(), |c| {
                format!(" #{}", c.trim_start_matches('#'))
            });
        props.push(format!("fade_out: {}{c_str}", fmt_dur(d)));
    }
    if t.is_muted() {
        props.push(String::from("mute"));
    }
    if let Some(w) = t.warp() {
        props.push(format!("warp: #{}", w.trim_start_matches('#')));
    }
    if let Some(b) = t.bpm() {
        props.push(if b.fract().abs() < 1e-4 {
            format!("bpm: {}", b as i32)
        } else {
            format!("bpm: {b:.1}")
        });
    }
    if let Some(p) = t.pitch() {
        props.push(format!("pitch: {p}"));
    }
    if t.is_reversed() {
        props.push(String::from("reverse"));
    }
    if let Some(n) = t.name() {
        let escaped = escape_tona_quoted_str(n);
        props.push(format!("name: \"{escaped}\""));
    }
    if let Some(c) = t.color() {
        props.push(format!("color: #{}", canonicalize_tona_color_name(c)));
    }
    append_custom_clip_props(&mut props, &t.props);
    let prop_suffix = if props.is_empty() {
        String::new()
    } else {
        format!(" {}", props.join(" "))
    };
    format!(
        "    {} {} {}{prop_suffix}",
        t.track,
        fmt_pos(&t.pos),
        t.content.display_str()
    )
}

/// Serializes rows inside `song { }` according to SPEC §13.4 layout.
#[must_use]
pub fn format_song_block_content(rows: &[crate::ast::SongRow]) -> String {
    let (mut sec, mut ml, mut trk, mut lns) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for row in rows {
        match row {
            crate::ast::SongRow::Section(s) => sec.push(format_section_row(s)),
            crate::ast::SongRow::Marker(m) => {
                let escaped = escape_tona_quoted_str(&m.label);
                ml.push(format!("    marker {} \"{escaped}\"", fmt_pos(&m.pos)));
            }
            crate::ast::SongRow::Loop(l) => ml.push(format!(
                "    loop {}..{}{}",
                fmt_pos(&l.start),
                fmt_pos(&l.end),
                if l.enabled { "" } else { " off" }
            )),
            crate::ast::SongRow::Track(t) => trk.push(format_track_row(t)),
            crate::ast::SongRow::Rest(r) => trk.push(format!(
                "    {} {} _{}",
                r.track,
                fmt_pos(&r.pos),
                r.dur
                    .as_ref()
                    .map_or(String::new(), |d| format!(" dur: {}", fmt_dur(d)))
            )),
            crate::ast::SongRow::Automation(a) => {
                let pts: Vec<String> = a
                    .points
                    .iter()
                    .map(|p| {
                        let c = p
                            .curve
                            .as_ref()
                            .filter(|c| !c.trim_start_matches('#').eq_ignore_ascii_case("smooth"))
                            .map_or(String::new(), |c| {
                                format!(" #{}", c.trim_start_matches('#'))
                            });
                        format!("{}: {}{c}", fmt_pos(&p.pos), p.value.raw)
                    })
                    .collect();
                lns.push(format!("    {} {}", a.target, pts.join("  ")));
            }
        }
    }
    let parts: Vec<String> = [
        sec.join("\n"),
        ml.join("\n"),
        trk.join("\n"),
        lns.join("\n"),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect();
    format!(
        r#"song {{
{}
}}"#,
        parts.join("\n")
    )
}

/// Target-agnostic arrangement clip mutation inside `song { ... }` (`wasm32` & native compatible).
#[derive(Debug, Clone, PartialEq)]
pub enum SongClipMutation {
    Move {
        new_start_bar: f64,
        target_track_id: Option<String>,
    },
    Trim {
        new_start_bar: f64,
        new_length_bars: f64,
    },
    Slip {
        new_slip_offset_beats: f64,
    },
    Fade {
        fade_in_beats: f64,
        fade_out_beats: f64,
    },
    Gain {
        gain_db: f64,
    },
    Mute {
        muted: bool,
    },
    Split {
        split_bar: f64,
    },
    Duplicate,
    Delete,
    Paste {
        new_start_bar: Option<f64>,
        target_track_id: Option<String>,
    },
    Rename {
        new_name: String,
    },
    Color {
        color_tag: String,
    },
    UpdateProperties {
        gain_db: Option<f64>,
        fade_in_beats: Option<f64>,
        fade_out_beats: Option<f64>,
        fade_curve: Option<String>,
        loop_enabled: Option<bool>,
        warp_enabled: Option<bool>,
        source_bpm: Option<f64>,
        start_beat: Option<f64>,
        clip_label: Option<String>,
    },
    UpdateAudioProperties {
        gain_db: Option<f64>,
        fade_in_beats: Option<f64>,
        fade_out_beats: Option<f64>,
        fade_curve: Option<String>,
        loop_enabled: Option<bool>,
        loop_length_beats: Option<f64>,
        warp_mode: Option<String>,
        source_bpm: Option<f64>,
        pitch_semitones: Option<f64>,
        reverse: Option<bool>,
        start_beat: Option<f64>,
        clip_label: Option<String>,
    },
    UpdateClipPropertiesExt(ClipPropertiesPatch),
}

/// Parses `meter:` / `time_sig:` / `time_signature:` from `source`, defaulting to `4.0` beats/bar.
#[must_use]
pub fn extract_source_beats_per_bar(source: &str) -> f64 {
    crate::lens::extract_meter_beats_per_bar(source)
}

pub(super) fn parse_and_locate_song_block(
    source: &str,
    lens: &TonaDocumentLens,
) -> Result<(String, usize, usize, crate::ast::SongBlock), String> {
    let mut working = String::from(source);
    if find_song_block_span(&working).is_none() {
        if let Some((mat_src, _)) =
            try_materialize_top_level_patterns_into_main_section(&working, lens)
        {
            working = mat_src;
        } else {
            working = materialize_default_song_block(&working, lens);
        }
    }
    let (song_start, song_end) = find_song_block_span(&working)
        .ok_or_else(|| String::from("Failed to locate song { } block"))?;
    let prog = crate::parse_script(&working).map_err(|e| format!("Failed to parse source: {e}"))?;
    let sb = prog
        .body
        .into_iter()
        .find_map(|s| match s {
            crate::types::ast::Statement::Song(b) => Some(b),
            _ => None,
        })
        .ok_or_else(|| String::from("Failed to find SongBlock in AST"))?;
    Ok((working, song_start, song_end, sb))
}

fn locate_song_block_logged(
    source: &str,
    lens: &TonaDocumentLens,
) -> Option<(String, usize, usize, crate::ast::SongBlock)> {
    match parse_and_locate_song_block(source, lens) {
        Ok(res) => Some(res),
        Err(err) => {
            tracing::warn!(error = %err, "Failed locating or parsing song block for mutation");
            None
        }
    }
}

/// Updates or inserts a `loop <start>..<end> [off]` row inside `source`'s `song { ... }` block.
#[must_use]
pub fn update_song_loop_region_in_source(
    source: &str,
    lens: &TonaDocumentLens,
    start_beat: f64,
    end_beat: f64,
    enabled: bool,
) -> Option<String> {
    let (mut working, song_start, song_end, mut sb) = locate_song_block_logged(source, lens)?;
    let default_bpb = extract_source_beats_per_bar(&working);
    let meter_map = LensMeterMap::from_rows(&sb.rows, default_bpb);
    let safe_start = start_beat.max(0.0);
    let local_bpb = meter_map.bpb_at_beat(safe_start).max(0.25);
    let safe_end = end_beat.max(safe_start + local_bpb);
    let loop_row = crate::ast::SongLoopRow {
        start: meter_map.beats_to_song_time_pos(safe_start),
        end: meter_map.beats_to_song_time_pos(safe_end),
        enabled,
        loc: crate::types::SourceLocation::default(),
        span: None,
    };
    if let Some(crate::ast::SongRow::Loop(existing)) = sb
        .rows
        .iter_mut()
        .find(|r| matches!(r, crate::ast::SongRow::Loop(_)))
    {
        *existing = loop_row;
    } else {
        sb.rows.push(crate::ast::SongRow::Loop(loop_row));
    }
    working.replace_range(song_start..song_end, &format_song_block_content(&sb.rows));
    Some(crate::formatter::format_script(&working))
}

/// Updates or inserts a `song { ... }` automation lane point in `source`.
#[must_use]
pub fn update_song_automation_lane(
    source: &str,
    lens: &TonaDocumentLens,
    target: &str,
    bar: f64,
    _raw_value: String,
    num_value: f64,
    curve_tag: &str,
) -> Option<String> {
    update_song_automation_lane_at_index(
        source,
        lens,
        target,
        None,
        bar.max(1.0),
        num_value,
        Some(curve_tag),
    )
}

/// Updates or inserts a `song { ... }` automation lane point in `source`.
#[must_use]
pub fn update_song_automation_lane_at_index(
    source: &str,
    lens: &TonaDocumentLens,
    target: &str,
    point_index: Option<usize>,
    bar: f64,
    num_value: f64,
    curve_tag: Option<&str>,
) -> Option<String> {
    let (mut working, song_start, song_end, mut sb) = locate_song_block_logged(source, lens)?;
    let default_bpb = extract_source_beats_per_bar(&working).max(0.25);
    let meter_map = LensMeterMap::from_rows(&sb.rows, default_bpb);
    let curve_only = bar < 0.0;
    let pos = bar_f64_to_song_time_pos(bar.max(1.0), default_bpb);
    let pos_beats = meter_map.pos_to_beats(&pos);
    let raw_value = format!("{num_value:.2}");
    let normalized_curve = curve_tag.and_then(|c| {
        let clean = c.trim().trim_start_matches('#');
        match clean.to_ascii_lowercase().as_str() {
            "" | "smooth" | "scurve" | "s_curve" => None,
            "linear" => Some(String::from("lin")),
            "exponential" => Some(String::from("exp")),
            "holdstep" | "hold_step" => Some(String::from("step")),
            _ => Some(String::from(clean)),
        }
    });
    let mk_val = || crate::ast::SongAutomationValue {
        raw: raw_value.clone(),
        num: Some(num_value),
        unit: None,
        fraction: None,
        span: None,
    };
    let pt = crate::ast::SongAutomationPoint {
        pos: pos.clone(),
        value: mk_val(),
        curve: normalized_curve.clone(),
        span: None,
    };
    if let Some(crate::ast::SongRow::Automation(lane)) = sb.rows.iter_mut().find(
        |r| matches!(r, crate::ast::SongRow::Automation(a) if a.target.eq_ignore_ascii_case(target)),
    ) {
        if let Some(idx) = point_index
            && idx < lane.points.len()
        {
            if !curve_only {
                lane.points[idx].pos = pos;
                lane.points[idx].value = mk_val();
            }
            if curve_tag.is_some() {
                lane.points[idx].curve = normalized_curve;
            }
        } else if let Some(ex) = lane
            .points
            .iter_mut()
            .find(|p| (meter_map.pos_to_beats(&p.pos) - pos_beats).abs() < 0.05)
        {
            if !curve_only {
                ex.pos = pos;
                ex.value = pt.value;
            }
            if curve_tag.is_some() {
                ex.curve = normalized_curve;
            }
        } else {
            lane.points.push(pt);
        }
        lane.points.sort_by(|a, b| {
            meter_map
                .pos_to_beats(&a.pos)
                .total_cmp(&meter_map.pos_to_beats(&b.pos))
        });
    } else {
        sb.rows
            .push(crate::ast::SongRow::Automation(crate::ast::SongAutomationLaneRow {
                target: target.to_string(),
                points: vec![pt],
                loc: crate::types::SourceLocation::default(),
                span: None,
            }));
    }
    working.replace_range(song_start..song_end, &format_song_block_content(&sb.rows));
    Some(crate::formatter::format_script(&working))
}

/// Applies a [`SongClipMutation`] directly to `source`'s `song { }` block in place.
///
/// # Errors
/// Returns an error message if parsing fails or invalid bounds are provided.
pub fn apply_song_clip_mutation_to_source(
    source: &str,
    track_id: &str,
    clip_id: &str,
    mutation: &SongClipMutation,
    lens: &TonaDocumentLens,
) -> Result<(String, String), String> {
    let (mut working_source, mut song_start, mut song_end, mut song_block) =
        parse_and_locate_song_block(source, lens)?;
    let refreshed_lens = if lens.sections.is_empty() && working_source != source {
        Some(crate::lens::extract_document_lens(&working_source))
    } else {
        None
    };
    let active_lens = refreshed_lens.as_ref().unwrap_or(lens);

    let default_bpb = extract_source_beats_per_bar(&working_source);
    let meter_map = LensMeterMap::from_rows(&song_block.rows, default_bpb);
    let ident = crate::ffi_clip_derivation::resolve_script_track_ident(track_id, active_lens);
    let track = SongTrackRef {
        track_id,
        ident: &ident,
    };

    let prop_patch = extract_clip_properties_patch(mutation);
    let fallback_start = prop_patch.as_ref().and_then(|p| p.start_beat);
    let allow_fuzzy = prop_patch.is_some()
        || matches!(
            mutation,
            SongClipMutation::Gain { .. } | SongClipMutation::Fade { .. }
        );

    let (mut target_idx, effective_clip_id, keep_auto_name) = ensure_target_track_row_ext(
        &mut song_block.rows,
        track,
        clip_id,
        fallback_start,
        allow_fuzzy,
        active_lens,
        &meter_map,
    )?;

    // Cross-track Move / Paste (`[P0-2]`): detach destination track AND rewrite SectionRef!
    let cross_dest_raw = match mutation {
        SongClipMutation::Move {
            target_track_id: Some(d),
            ..
        }
        | SongClipMutation::Paste {
            target_track_id: Some(d),
            ..
        } if !d.trim().is_empty() && !track.matches(d.trim()) => Some(d.trim()),
        _ => None,
    };
    let mut effective_mutation = mutation.clone();
    let mut rewritten_sec_ref: Option<String> = None;

    if let Some(dest_raw) = cross_dest_raw {
        let dest_ident =
            crate::ffi_clip_derivation::resolve_script_track_ident(dest_raw, active_lens);
        if !track.matches(&dest_ident) {
            let dest_ref = SongTrackRef {
                track_id: dest_raw,
                ident: &dest_ident,
            };
            detach_track_if_uncovered(&mut song_block.rows, dest_ref, active_lens, &meter_map);
            target_idx = song_block
                .rows
                .iter()
                .position(|r| {
                    matches!(
                        r,
                        crate::ast::SongRow::Track(t)
                            if track.matches(&t.track)
                                && t.name() == Some(effective_clip_id.as_str())
                    )
                })
                .unwrap_or(target_idx);

            if let Some(crate::ast::SongRow::Track(src_row)) = song_block.rows.get(target_idx)
                && let crate::ast::SongClipContent::SectionRef(ref sec_name) = src_row.content
                && let Some((new_sec, (ns_start, ns_end))) = materialize_cross_track_section_clip(
                    &mut working_source,
                    sec_name,
                    &ident,
                    &dest_ident,
                    active_lens,
                )
            {
                song_start = ns_start;
                song_end = ns_end;
                rewritten_sec_ref = Some(format!("#{new_sec}"));
            }

            match &mut effective_mutation {
                SongClipMutation::Move {
                    target_track_id, ..
                }
                | SongClipMutation::Paste {
                    target_track_id, ..
                } => {
                    *target_track_id = Some(dest_ident);
                }
                _ => {}
            }
        }
    }

    let description = mutate_song_track_row_by_spec(
        &mut song_block.rows,
        target_idx,
        &effective_clip_id,
        &effective_mutation,
        active_lens,
        &meter_map,
        keep_auto_name,
    )?;

    if let Some(ref new_sec_tag) = rewritten_sec_ref {
        let mutated_row_idx = match effective_mutation {
            SongClipMutation::Paste { .. } => target_idx + 1,
            _ => target_idx,
        };
        if let Some(crate::ast::SongRow::Track(trk)) = song_block.rows.get_mut(mutated_row_idx) {
            trk.content = crate::ast::SongClipContent::SectionRef(new_sec_tag.clone());
        }
    }

    let overlap_lens_owned = rewritten_sec_ref
        .as_ref()
        .map(|_| crate::lens::extract_document_lens(&working_source));
    let overlap_lens = overlap_lens_owned.as_ref().unwrap_or(active_lens);

    resolve_overlaps(
        &mut song_block.rows,
        &effective_mutation,
        target_idx,
        overlap_lens,
        &working_source,
    );
    working_source.replace_range(
        song_start..song_end,
        &format_song_block_content(&song_block.rows),
    );
    Ok((
        crate::formatter::format_script(&working_source),
        description,
    ))
}

/// Extracts all mid-song `meter` lane changes `(bar, numerator, denominator)` from `song { }`.
#[must_use]
pub fn extract_song_meter_changes(source: &str) -> Vec<(u32, u8, u8)> {
    let prog = match crate::parse_script(source) {
        Ok(p) => p,
        Err(err) => {
            tracing::debug!(error = %err, "extract_song_meter_changes skipped unparseable source");
            return Vec::new();
        }
    };
    let mut changes: Vec<(u32, u8, u8)> = Vec::new();
    for stmt in prog.body {
        let crate::types::ast::Statement::Song(sb) = stmt else {
            continue;
        };
        for row in sb.rows {
            let crate::ast::SongRow::Automation(lane) = row else {
                continue;
            };
            if !lane.target.trim().eq_ignore_ascii_case(SONG_LANE_METER) {
                continue;
            }
            for pt in lane.points {
                let parsed = pt.value.fraction.or_else(|| {
                    let (n_s, d_s) = pt.value.raw.trim().split_once('/')?;
                    match (n_s.trim().parse::<u32>(), d_s.trim().parse::<u32>()) {
                        (Ok(n), Ok(d)) if n >= 1 && d >= 1 => Some((n, d)),
                        _ => None,
                    }
                });
                if let Some((num, den)) = parsed {
                    let bar = pt.pos.bar.max(1);
                    let entry = (bar, num.min(32) as u8, den.min(32) as u8);
                    if let Some(ex) = changes.iter_mut().find(|c| c.0 == bar) {
                        *ex = entry;
                    } else {
                        changes.push(entry);
                    }
                }
            }
        }
    }
    changes.sort_by_key(|c| c.0);
    changes
}

/// Inserts or updates a mid-song time-signature change (`meter <bar>: <num>/<den>`) in `song { }`.
///
/// # Errors
/// Returns an error if `bar == 0`, `numerator` is outside `1..=32`, `denominator` is invalid,
/// or `source` cannot be parsed.
pub fn upsert_song_meter_change_in_source(
    source: &str,
    bar: u32,
    numerator: u8,
    denominator: u8,
    lens: &TonaDocumentLens,
) -> Result<String, String> {
    if bar == 0 {
        return Err(String::from("Meter change bar must be >= 1"));
    }
    if numerator == 0 || numerator > 32 {
        return Err(format!(
            "Invalid meter numerator {numerator}; expected 1..=32"
        ));
    }
    if !VALID_METER_DENOMINATORS.contains(&denominator) {
        return Err(format!(
            "Invalid meter denominator {denominator}; expected one of 1, 2, 4, 8, 16, 32"
        ));
    }
    let (mut working, song_start, song_end, mut sb) = parse_and_locate_song_block(source, lens)?;
    let pt = crate::ast::SongAutomationPoint {
        pos: crate::ast::SongTimePos::bar(bar),
        value: crate::ast::SongAutomationValue {
            raw: format!("{numerator}/{denominator}"),
            num: Some(f64::from(numerator) / f64::from(denominator)),
            unit: None,
            fraction: Some((u32::from(numerator), u32::from(denominator))),
            span: None,
        },
        curve: None,
        span: None,
    };
    if let Some(crate::ast::SongRow::Automation(lane)) = sb.rows.iter_mut().find(|r| {
        matches!(
            r,
            crate::ast::SongRow::Automation(a) if a.target.trim().eq_ignore_ascii_case(SONG_LANE_METER)
        )
    }) {
        if let Some(existing) = lane.points.iter_mut().find(|p| p.pos.bar == bar) {
            *existing = pt;
        } else {
            lane.points.push(pt);
        }
        lane.points.sort_by_key(|p| p.pos.bar);
    } else {
        sb.rows.push(crate::ast::SongRow::Automation(
            crate::ast::SongAutomationLaneRow {
                target: String::from(SONG_LANE_METER),
                points: vec![pt],
                loc: crate::types::SourceLocation::default(),
                span: None,
            },
        ));
    }
    working.replace_range(song_start..song_end, &format_song_block_content(&sb.rows));
    Ok(crate::formatter::format_script(&working))
}

/// Removes a mid-song time-signature change at 1-based `bar` from `source`'s `song { }` `meter` lane.
///
/// # Errors
/// Returns an error if `bar == 0` or `source` cannot be parsed.
pub fn delete_song_meter_change_in_source(
    source: &str,
    bar: u32,
    lens: &TonaDocumentLens,
) -> Result<String, String> {
    if bar == 0 {
        return Err(String::from("Meter change bar must be >= 1"));
    }
    let Some((song_start, song_end)) = find_song_block_span(source) else {
        return Ok(String::from(source));
    };
    let (mut working, _, _, mut sb) = parse_and_locate_song_block(source, lens)?;
    let mut changed = false;
    sb.rows.retain_mut(|row| match row {
        crate::ast::SongRow::Automation(lane)
            if lane.target.trim().eq_ignore_ascii_case(SONG_LANE_METER) =>
        {
            let before = lane.points.len();
            lane.points.retain(|p| p.pos.bar != bar);
            if lane.points.len() != before {
                changed = true;
            }
            !lane.points.is_empty()
        }
        _ => true,
    });
    if !changed {
        return Ok(String::from(source));
    }
    working.replace_range(song_start..song_end, &format_song_block_content(&sb.rows));
    Ok(crate::formatter::format_script(&working))
}

#[cfg(test)]
mod tests {
    use super::format_custom_clip_prop_value;
    use crate::{lexer::Lexer, types::TokenType};

    #[test]
    fn format_custom_clip_prop_value_round_trips_single_token() {
        for (raw, expected) in [
            ("#equal_power", "#equal_power"),
            ("equal_power", "equal_power"),
            ("12", "12"),
            ("0.5", "0.5"),
            ("equal-power", "\"equal-power\""),
            ("fade-in", "\"fade-in\""),
            ("#cut-in", "\"#cut-in\""),
            ("-3", "\"-3\""),
            ("+2", "\"+2\""),
            ("1.2.3", "\"1.2.3\""),
            ("0.5b", "\"0.5b\""),
            ("", "\"\""),
            ("a b", "\"a b\""),
        ] {
            let formatted = format_custom_clip_prop_value(raw);
            assert_eq!(formatted, expected, "raw={raw:?}");
            let mut lexer = Lexer::new(&formatted);
            let tokens = lexer.tokenize().expect("formatted custom prop must lex");
            assert!(
                lexer.diagnostics.is_empty(),
                "unexpected lexer diagnostics for {formatted}: {:?}",
                lexer.diagnostics
            );
            let non_eof: Vec<_> = tokens
                .into_iter()
                .filter(|t| t.token_type != TokenType::Eof)
                .collect();
            assert_eq!(non_eof.len(), 1, "expected 1 token for {formatted}");
            assert_eq!(non_eof[0].value.as_str(), raw, "raw={raw:?}");
            assert!(non_eof[0].unit.is_none(), "unexpected unit for {formatted}");
        }
    }
}
