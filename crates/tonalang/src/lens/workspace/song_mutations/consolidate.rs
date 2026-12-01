//! Single-pass multi-clip consolidation (`consolidate_track_clips_in_source`) for `song { }` (`M40.8`).
//!
//! Executes both heterogeneous/gapped MIDI section consolidation and homogeneous/contiguous clip
//! consolidation in a single AST parse, in-memory `SongRow` rewrite, and single canonical format
//! pass (`0` per-clip `extract_document_lens` or `apply_song_clip_mutation_to_source` loops).

use alloc::{format, string::String, vec, vec::Vec};

use super::{
    super::{
        batched_clip_ops::{
            BatchedClipMutationSpec, apply_batched_song_clip_mutations_to_source,
            format_prefix_cached, locate_song_block_cached,
        },
        song_track_overlap::resolve_window_overlaps_on_track,
    },
    LensMeterMap, SongClipMutation, TonaDocumentLens, bar_f64_to_song_time_pos,
    format_song_block_content,
    row_mutations::{
        METADATA_BEATS_PER_BAR, WHOLE_EPS, dur_entry, name_entry, unique_starter_section_name,
    },
};

const AUDIO_CONSOLIDATE_CONTINUITY_EPS_BEATS: f64 = 0.05;
const AUDIO_CONSOLIDATE_PARAM_EPS: f64 = 1.0e-4;

fn format_beats_or_bars_dur(beats: f64, bpb: f64) -> String {
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let bars = beats / safe_bpb;
    if (bars - bars.round()).abs() < WHOLE_EPS && bars.round() >= 1.0 {
        let w = bars.round() as usize;
        if w == 1 {
            String::from("1bar")
        } else {
            format!("{w}bars")
        }
    } else if (beats - 1.0).abs() < WHOLE_EPS {
        String::from("1beat")
    } else if (beats - beats.round()).abs() < WHOLE_EPS {
        format!("{}beats", beats.round() as i64)
    } else {
        format!("{beats}beats")
    }
}

fn extract_track_lines_from_section(
    source: &str,
    sec_name: &str,
    ident: &str,
    lens: &TonaDocumentLens,
) -> Vec<String> {
    let clean_sec = sec_name.trim_start_matches(['#', ':']);
    let Some(sec_lens) = lens.sections.iter().find(|s| {
        s.name
            .trim_start_matches('#')
            .eq_ignore_ascii_case(clean_sec)
    }) else {
        return Vec::new();
    };
    let Some(sec_text) =
        source.get(sec_lens.statement_span.start_byte..sec_lens.statement_span.end_byte)
    else {
        return Vec::new();
    };
    let (Some(open_b), Some(close_b)) = (sec_text.find('{'), sec_text.rfind('}')) else {
        return Vec::new();
    };
    if open_b >= close_b {
        return Vec::new();
    }
    sec_text[open_b + 1..close_b]
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with("//")
                && l.strip_prefix(ident).is_some_and(|rest| {
                    rest.chars()
                        .next()
                        .is_none_or(|c| c.is_whitespace() || matches!(c, '.' | '[' | '(' | '"'))
                })
        })
        .map(String::from)
        .collect()
}

#[must_use]
fn explicit_track_clip_ids(
    sb: &crate::ast::SongBlock,
    ident: &str,
    lens: &TonaDocumentLens,
    default_bpb: f64,
) -> Vec<String> {
    let meter_map = LensMeterMap::from_rows(&sb.rows, default_bpb);
    let track = super::clip_resolution::SongTrackRef {
        track_id: ident,
        ident,
    };
    super::clip_resolution::resolve_song_track_clips_with_meter(&sb.rows, track, lens, &meter_map)
        .into_iter()
        .filter(|c| {
            matches!(
                c.origin,
                super::clip_resolution::SongClipOrigin::TrackRow { .. }
            )
        })
        .map(|c| c.clip_id)
        .collect()
}

#[must_use]
fn resolve_named_clip_section_ref(
    maybe_sb: Option<&crate::ast::SongBlock>,
    ident: &str,
    clip: &crate::studio_preferences::StudioArrangementClipState,
    clip_start_beat: f64,
    default_bpb: f64,
) -> Option<String> {
    let sb = maybe_sb?;
    let meter_map = LensMeterMap::from_rows(&sb.rows, default_bpb);
    for row in &sb.rows {
        let crate::ast::SongRow::Track(trk) = row else {
            continue;
        };
        if !trk.track.eq_ignore_ascii_case(ident) {
            continue;
        }
        let by_name = trk
            .name()
            .is_some_and(|n| n.eq_ignore_ascii_case(&clip.clip_id));
        let by_pos = trk.name().is_none()
            && (meter_map.pos_to_beats(&trk.pos) - clip_start_beat).abs()
                <= AUDIO_CONSOLIDATE_CONTINUITY_EPS_BEATS;
        if (by_name || by_pos)
            && let crate::ast::SongClipContent::SectionRef(ref sec_ref) = trk.content
        {
            let clean = sec_ref.trim_start_matches(['#', ':']).trim();
            if !clean.is_empty() {
                return Some(String::from(clean));
            }
        }
    }
    None
}

#[must_use]
fn consolidated_dur_prop(total_beats: f64, bpb: f64) -> crate::ast::SongClipPropEntry {
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let bars = total_beats / safe_bpb;
    if (bars - bars.round()).abs() < WHOLE_EPS && bars.round() >= 1.0 {
        dur_entry(bars.round(), "bar", "bars")
    } else {
        dur_entry(total_beats, "beat", "beats")
    }
}

fn consolidate_heterogeneous_midi_single_pass(
    source: &str,
    ident: &str,
    ordered_midi: &[&crate::studio_preferences::StudioArrangementClipState],
    sub_blocks: &[String],
    (min_start_beat, total_beats): (f64, f64),
    bpb: f64,
    lens: &TonaDocumentLens,
) -> Result<String, String> {
    let (mut working_source, song_start, song_end, mut song_block) =
        locate_song_block_cached(source, lens)?;
    let refreshed_lens = if lens.sections.is_empty() && working_source != source {
        Some(crate::lens::extract_document_lens(&working_source))
    } else {
        None
    };
    let active_lens = refreshed_lens.as_ref().unwrap_or(lens);
    let meter_map = LensMeterMap::from_rows(&song_block.rows, bpb);
    let track_ref = super::clip_resolution::SongTrackRef {
        track_id: ident,
        ident,
    };

    // Materialize explicit named track rows on `ident` once, then remove all consolidated source
    // rows in a single in-memory pass (`0` per-clip `resolve_song_track_clips_with_meter` loops).
    if let Some(first_clip) = ordered_midi.first()
        && let Err(err) = super::clip_targeting::ensure_target_track_row_ext(
            &mut song_block.rows,
            track_ref,
            &first_clip.clip_id,
            None,
            false,
            active_lens,
            &meter_map,
        )
    {
        tracing::debug!(
            clip_id = %first_clip.clip_id,
            error = %err,
            "Consolidate initial detach step skipped"
        );
    }
    song_block.rows.retain(|r| match r {
        crate::ast::SongRow::Track(t) if track_ref.matches(&t.track) => {
            !t.name().is_some_and(|nm| {
                ordered_midi
                    .iter()
                    .any(|c| c.clip_id.eq_ignore_ascii_case(nm))
            })
        }
        _ => true,
    });

    let cons_sec = unique_starter_section_name(active_lens, ident, "consolidated");
    let total_dur_str = format_beats_or_bars_dur(total_beats, bpb);
    let sec_block = format!(
        "#{cons_sec} {total_dur_str} {{\n{}\n}}",
        sub_blocks.join("\n")
    );
    let post_meter_map = LensMeterMap::from_rows(&song_block.rows, bpb);
    let safe_dur = ((total_beats * 10_000.0).round() / 10_000.0).max(1.0e-4);
    let window = (min_start_beat, min_start_beat + safe_dur);
    resolve_window_overlaps_on_track(
        &mut song_block.rows,
        ident,
        None,
        window,
        active_lens,
        &post_meter_map,
    );
    let row = crate::ast::SongTrackRow {
        track: String::from(ident),
        pos: bar_f64_to_song_time_pos(1.0 + min_start_beat / bpb, bpb),
        content: crate::ast::SongClipContent::SectionRef(format!("#{cons_sec}")),
        props: vec![
            consolidated_dur_prop(total_beats, bpb),
            name_entry(cons_sec),
        ],
        loc: crate::types::SourceLocation::default(),
        span: None,
    };
    song_block.rows.push(crate::ast::SongRow::Track(row));
    let new_song_text = format_song_block_content(&song_block.rows);

    let prefix_unchanged = song_start > 0
        && song_start <= source.len()
        && working_source.as_bytes().get(..song_start) == source.as_bytes().get(..song_start);
    let tail_only_song =
        song_end <= working_source.len() && working_source[song_end..].trim().is_empty();
    if prefix_unchanged && tail_only_song {
        let formatted_prefix = format_prefix_cached(&working_source[..song_start]);
        let formatted_tail =
            crate::formatter::format_script(&format!("{sec_block}\n\n{new_song_text}"));
        let mut out = String::with_capacity(formatted_prefix.len() + formatted_tail.len() + 4);
        out.push_str(formatted_prefix.trim_end_matches('\n'));
        out.push_str("\n\n");
        out.push_str(formatted_tail.trim_matches('\n'));
        out.push('\n');
        return Ok(out);
    }

    working_source.replace_range(
        song_start..song_end,
        &format!("{sec_block}\n\n{new_song_text}"),
    );
    Ok(crate::formatter::format_script(&working_source))
}

/// Consolidates selected clips strictly on `track_id` into a single clip spanning
/// `[min_start, max_end)` without modifying any sibling track (`[P0-9]`, `M40.8`).
///
/// # Errors
/// Returns an error if `track_id` is empty/unknown or consolidation fails.
pub fn consolidate_track_clips_in_source(
    source: &str,
    track_id: &str,
    clip_ids: &[String],
    explicit_start_beat: Option<f64>,
    explicit_end_beat: Option<f64>,
    lens: &TonaDocumentLens,
) -> Result<String, String> {
    let ident = crate::ffi_clip_derivation::resolve_script_track_ident(track_id, lens);
    if ident.trim().is_empty() {
        return Err(String::from("Consolidate requires a valid track_id"));
    }
    let bpb = super::extract_source_beats_per_bar(source).max(0.25);
    let compile_res = crate::lens::compile_cached_arc(source);
    let maybe_song_block = compile_res.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|s| match s {
            crate::types::ast::Statement::Song(sb) => Some(sb),
            _ => None,
        })
    });
    let derived_clips =
        crate::ffi_clip_derivation::extract_clips_from_source_for_track_with_song_block(
            &ident,
            source,
            lens,
            compile_res.graph.as_ref(),
            maybe_song_block,
        );
    let matched: Vec<_> = if clip_ids.is_empty() {
        if explicit_start_beat.is_none()
            && explicit_end_beat.is_none()
            && let Some(sb) = maybe_song_block
        {
            let explicit_ids = explicit_track_clip_ids(sb, &ident, lens, bpb);
            let only_explicit: Vec<_> = if explicit_ids.len() > 1 {
                derived_clips
                    .iter()
                    .filter(|c| {
                        explicit_ids
                            .iter()
                            .any(|eid| c.clip_id.eq_ignore_ascii_case(eid.trim()))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if only_explicit.is_empty() {
                derived_clips.iter().collect()
            } else {
                only_explicit
            }
        } else {
            derived_clips.iter().collect()
        }
    } else {
        let by_id: Vec<_> = derived_clips
            .iter()
            .filter(|c| {
                clip_ids.iter().any(|req_id| {
                    let clean_req = req_id.trim();
                    !clean_req.is_empty()
                        && (c.clip_id.eq_ignore_ascii_case(clean_req)
                            || c.label.eq_ignore_ascii_case(clean_req))
                })
            })
            .collect();
        if by_id.is_empty() {
            derived_clips.iter().collect()
        } else {
            by_id
        }
    };
    if matched.is_empty() {
        return Err(format!("No clips found to consolidate on track '{ident}'"));
    }

    let derived_min_start = matched
        .iter()
        .map(|c| (c.start_bar - 1.0).max(0.0) * METADATA_BEATS_PER_BAR)
        .fold(f64::INFINITY, f64::min);
    let derived_max_end = matched
        .iter()
        .map(|c| ((c.start_bar - 1.0).max(0.0) + c.length_bars) * METADATA_BEATS_PER_BAR)
        .fold(f64::NEG_INFINITY, f64::max);

    let min_start_beat = explicit_start_beat.unwrap_or_else(|| {
        if derived_min_start.is_finite() {
            derived_min_start
        } else {
            0.0
        }
    });
    let max_end_beat = explicit_end_beat.unwrap_or_else(|| {
        if derived_max_end.is_finite() && derived_max_end > min_start_beat {
            derived_max_end
        } else {
            min_start_beat + (4.0 * bpb)
        }
    });
    let total_beats = (max_end_beat - min_start_beat).max(0.25);

    if matched.len() > 1 && matched.iter().all(|c| c.sample_path.is_none()) {
        let pattern_map =
            super::audio_clip_ops::extract_song_clip_pattern_idents(maybe_song_block, &ident, bpb);
        let mut ordered_midi = matched.clone();
        ordered_midi.sort_by(|a, b| a.start_bar.total_cmp(&b.start_bar));
        let mut sub_blocks: Vec<String> = Vec::new();
        let mut distinct_sources: Vec<String> = Vec::new();
        let mut has_gap = false;
        let mut prev_end: Option<f64> = None;
        for c in &ordered_midi {
            let c_start = (c.start_bar - 1.0).max(0.0) * METADATA_BEATS_PER_BAR;
            let c_len = (c.length_bars * METADATA_BEATS_PER_BAR).max(0.25);
            if let Some(pe) = prev_end
                && (c_start - pe).abs() > AUDIO_CONSOLIDATE_CONTINUITY_EPS_BEATS
            {
                has_gap = true;
            }
            prev_end = Some(c_start + c_len);
            let sec_opt = c
                .label
                .strip_prefix('#')
                .and_then(|s| s.split_whitespace().next())
                .map(String::from)
                .or_else(|| {
                    resolve_named_clip_section_ref(maybe_song_block, &ident, c, c_start, bpb)
                });
            let pat_opt = if sec_opt.is_none() {
                super::audio_clip_ops::resolve_clip_pattern_ident(source, c, c_start, &pattern_map)
            } else {
                None
            };
            let (src_key, lines) = if let Some(sec_name) = sec_opt {
                let l = extract_track_lines_from_section(source, &sec_name, &ident, lens);
                (format!("#{sec_name}"), l)
            } else if let Some(pat_name) = pat_opt {
                (
                    format!("pat:{pat_name}"),
                    vec![format!("{ident} {pat_name}")],
                )
            } else {
                (String::new(), Vec::new())
            };
            if !lines.is_empty() {
                if !distinct_sources
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(&src_key))
                {
                    distinct_sources.push(src_key);
                }
                let rel_off = (c_start - min_start_beat).max(0.0);
                let off_str = if rel_off < WHOLE_EPS {
                    String::from("0beats")
                } else {
                    format_beats_or_bars_dur(rel_off, bpb)
                };
                let len_str = format_beats_or_bars_dur(c_len, bpb);
                let indented = lines
                    .into_iter()
                    .map(|l| format!("        {l}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                sub_blocks.push(format!(
                    "    at({off_str}, dur: {len_str}) {{\n{indented}\n    }}"
                ));
            }
        }
        if (distinct_sources.len() > 1 || has_gap) && sub_blocks.len() == ordered_midi.len() {
            return consolidate_heterogeneous_midi_single_pass(
                source,
                &ident,
                &ordered_midi,
                &sub_blocks,
                (min_start_beat, total_beats),
                bpb,
                lens,
            );
        }
    }

    if matched.len() > 1
        && matched.iter().any(|c| c.sample_path.is_some())
        && !can_losslessly_consolidate_audio_clips(source, &ident, bpb, &matched)
    {
        return Err(format!(
            "Cannot consolidate distinct or non-contiguous audio clips (or clips with fades/crossfades/pan/warp_markers) on track '{ident}' without rendering audio."
        ));
    }

    let primary_cid = matched[0].clip_id.as_str();
    let new_start_bar = 1.0 + (min_start_beat.max(0.0) / bpb);
    let new_length_bars = (total_beats / bpb).max(0.25);

    let mut specs = Vec::with_capacity(matched.len());
    specs.push(BatchedClipMutationSpec::new(
        &ident,
        primary_cid,
        SongClipMutation::Trim {
            new_start_bar,
            new_length_bars,
        },
    ));
    for extra in matched.iter().skip(1) {
        if !extra.clip_id.eq_ignore_ascii_case(primary_cid) {
            specs.push(BatchedClipMutationSpec::new(
                &ident,
                extra.clip_id.clone(),
                SongClipMutation::Delete,
            ));
        }
    }

    let outcome = apply_batched_song_clip_mutations_to_source(source, &specs, lens, true)?;
    if outcome.applied_count == 0 {
        return Err(format!(
            "Failed to consolidate clips on track '{ident}' in song block"
        ));
    }
    Ok(outcome.new_source)
}

fn has_non_flat_clip_automation(
    points: &[crate::studio_preferences::StudioAutomationPoint],
) -> bool {
    let Some(first) = points.first() else {
        return false;
    };
    points.iter().any(|p| {
        (p.normalized_value - first.normalized_value).abs() > AUDIO_CONSOLIDATE_PARAM_EPS
            || p.tension.abs() > AUDIO_CONSOLIDATE_PARAM_EPS
    })
}

fn has_clip_dsp_requiring_render(
    c: &crate::studio_preferences::StudioArrangementClipState,
) -> bool {
    c.is_reversed
        || c.loop_enabled == Some(true)
        || c.fade_in_beats.abs() > AUDIO_CONSOLIDATE_PARAM_EPS
        || c.fade_out_beats.abs() > AUDIO_CONSOLIDATE_PARAM_EPS
        || c.fade_in_curve.is_some()
        || c.fade_out_curve.is_some()
        || has_non_flat_clip_automation(&c.automation_points)
}

fn can_losslessly_consolidate_audio_clips(
    source: &str,
    ident: &str,
    bpb: f64,
    matched: &[&crate::studio_preferences::StudioArrangementClipState],
) -> bool {
    if matched.len() <= 1 {
        return true;
    }
    let mut ordered = matched.to_vec();
    ordered.sort_by(|a, b| a.start_bar.total_cmp(&b.start_bar));
    let first = ordered[0];
    let Some(first_path) = first.sample_path.as_deref() else {
        return false;
    };
    if has_clip_dsp_requiring_render(first) {
        return false;
    }
    let first_auto_base = first.automation_points.first().map(|p| p.normalized_value);
    let beat_at = |c: &crate::studio_preferences::StudioArrangementClipState| {
        (c.start_bar - 1.0).max(0.0) * METADATA_BEATS_PER_BAR
    };
    let first_start = beat_at(first);
    let first_pitch = first.pitch_semitones.unwrap_or(0.0);
    let mut prev_end = first_start + first.length_bars.max(0.0) * METADATA_BEATS_PER_BAR;
    for clip in ordered.iter().skip(1) {
        let clip_start = beat_at(clip);
        let expected_slip = first.slip_offset_beats + (clip_start - first_start);
        let clip_auto_base = clip.automation_points.first().map(|p| p.normalized_value);
        let auto_base_differs = match (first_auto_base, clip_auto_base) {
            (Some(a), Some(b)) => (a - b).abs() > AUDIO_CONSOLIDATE_PARAM_EPS,
            (None, None) => false,
            _ => true,
        };
        if clip.sample_path.as_deref() != Some(first_path)
            || has_clip_dsp_requiring_render(clip)
            || auto_base_differs
            || (clip.pitch_semitones.unwrap_or(0.0) - first_pitch).abs()
                > AUDIO_CONSOLIDATE_PARAM_EPS
            || (clip.gain_db - first.gain_db).abs() > AUDIO_CONSOLIDATE_PARAM_EPS
            || clip.warp_mode != first.warp_mode
            || (clip_start - prev_end).abs() > AUDIO_CONSOLIDATE_CONTINUITY_EPS_BEATS
            || (clip.slip_offset_beats - expected_slip).abs()
                > AUDIO_CONSOLIDATE_CONTINUITY_EPS_BEATS
        {
            return false;
        }
        prev_end = clip_start + clip.length_bars.max(0.0) * METADATA_BEATS_PER_BAR;
    }
    !crate::evaluator::consolidate_and_freeze::track_rows_have_custom_render_props(
        source,
        ident,
        bpb,
        (first_start, prev_end),
    )
}
