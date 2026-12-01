//! Canonical `.tona` script commit helpers for Session-to-Arrangement recording, live-beat
//! Punch-In FX baking, and distinct `live { }` follow-action upserts (`SPEC.md` §16.3, `M39.7`).

use alloc::{format, string::String, vec, vec::Vec};

use super::{CellFollowActionSpec, MIN_LOOP_BEATS, SessionRecordingSpan};
use crate::{
    ast::{
        SongAutomationLaneRow, SongAutomationPoint, SongAutomationValue, SongClipContent,
        SongClipProp, SongClipPropEntry, SongDuration, SongMarkerRow, SongRow, SongTrackRow,
        Statement,
    },
    evaluator::live::FollowAction,
    formatter::format_script,
    lens::{
        extract_document_lens,
        values::format_clean_number,
        workspace::{
            LensMeterMap, find_song_block_span, format_song_block_content,
            song_track_overlap::resolve_window_overlaps_on_track,
        },
    },
    runtime::live_control::PunchInFxKind,
    types::SourceLocation,
};

const BEAT_SNAP_TOL: f64 = 1.0e-4;

/// Formats a 0-based beat position into canonical 1-based `Tona` `song { }` bar/beat notation
/// preserving fractional beat offsets (e.g. `0.0 -> "1"`, `6.0 -> "2.3"`, `1.5 -> "1 + 1.5beats"`).
#[must_use]
pub fn format_song_bar_pos(beat: f64, beats_per_bar: f64) -> String {
    let bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let pos = LensMeterMap::constant(bpb).beats_to_song_time_pos(beat.max(0.0));
    if let Some(ref off) = pos.offset {
        let val = format_clean_number(off.value);
        let unit = off.unit.trim_start_matches('.');
        if let Some(b) = pos.beat {
            format!("{}.{b} + {val}{unit}", pos.bar)
        } else {
            format!("{} + {val}{unit}", pos.bar)
        }
    } else if let Some(b) = pos.beat {
        format!("{}.{b}", pos.bar)
    } else {
        format!("{}", pos.bar)
    }
}

fn build_song_duration(dur_beats: f64, beats_per_bar: f64) -> SongDuration {
    let bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let clamped = dur_beats.max(MIN_LOOP_BEATS);
    let bars = clamped / bpb;
    let nearest_bar = libm::round(bars);
    if nearest_bar >= 1.0 && (bars - nearest_bar).abs() < 0.01 {
        let unit = if (nearest_bar - 1.0).abs() < BEAT_SNAP_TOL {
            "bar"
        } else {
            "bars"
        };
        return SongDuration::new(nearest_bar, String::from(unit));
    }
    let rounded = libm::round(clamped * 100.0) / 100.0;
    let unit = if (rounded - 1.0).abs() < BEAT_SNAP_TOL {
        "beat"
    } else {
        "beats"
    };
    SongDuration::new(rounded, String::from(unit))
}

/// Formats a duration in beats into canonical dotless `Tona` duration (`1bar`, `2bars`, `2beats`).
#[must_use]
pub fn format_song_duration_token(dur_beats: f64, beats_per_bar: f64) -> String {
    let dur = build_song_duration(dur_beats, beats_per_bar);
    format!(
        "{}{}",
        format_clean_number(dur.value),
        dur.unit.trim_start_matches('.')
    )
}

fn parse_existing_song_block(source: &str) -> Option<(usize, usize, Vec<SongRow>)> {
    let (song_start, song_end) = find_song_block_span(source)?;
    let prog = crate::parser::parse_script_lenient(source);
    let sb = prog.body.into_iter().find_map(|stmt| match stmt {
        Statement::Song(block) => Some(block),
        _ => None,
    })?;
    Some((song_start, song_end, sb.rows))
}

fn append_fresh_song_block(source: &str, rows: &[SongRow]) -> String {
    let song_text = format_song_block_content(rows);
    let trimmed = source.trim_end();
    let combined = if trimmed.is_empty() {
        format!("{song_text}\n")
    } else {
        format!("{trimmed}\n\n{song_text}\n")
    };
    format_script(&combined)
}

/// Commits recorded live session `(track, beat, section_name, dur)` spans into `song { }` rows.
///
/// Punch-trims overlapping same-track rows so the result compiles with zero overlap diagnostics
/// (`SPEC.md` §16.3).
#[must_use]
pub fn commit_session_spans_to_source(
    source: &str,
    spans: &[SessionRecordingSpan],
    beats_per_bar: f64,
) -> String {
    if spans.is_empty() {
        return String::from(source);
    }
    let bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let lens = extract_document_lens(source);
    let existing = parse_existing_song_block(source);
    let mut rows = existing
        .as_ref()
        .map_or_else(Vec::new, |(_, _, r)| r.clone());
    let meter_map = LensMeterMap::from_rows(&rows, bpb);

    let mut inserted_any = false;
    for span in spans {
        let clean_track = span.track_name.trim();
        let clean_sec = span.section_name.trim().trim_start_matches('#');
        if clean_track.is_empty() || clean_sec.is_empty() {
            continue;
        }
        let start_beat = span.start_beat.max(0.0);
        let dur_beats = span.duration_beats.max(MIN_LOOP_BEATS);
        let local_bpb = meter_map.bpb_at_beat(start_beat).max(MIN_LOOP_BEATS);
        let window = (start_beat, start_beat + dur_beats);
        resolve_window_overlaps_on_track(&mut rows, clean_track, None, window, &lens, &meter_map);

        let dur_ast = build_song_duration(dur_beats, local_bpb);
        rows.push(SongRow::Track(SongTrackRow {
            track: String::from(clean_track),
            pos: meter_map.beats_to_song_time_pos(start_beat),
            content: SongClipContent::SectionRef(String::from(clean_sec)),
            props: vec![SongClipPropEntry {
                prop: SongClipProp::Dur(dur_ast),
                span: None,
            }],
            loc: SourceLocation::default(),
            span: None,
        }));
        inserted_any = true;
    }

    if !inserted_any {
        return String::from(source);
    }
    if let Some((song_start, song_end, _)) = existing {
        let mut working = String::from(source);
        working.replace_range(song_start..song_end, &format_song_block_content(&rows));
        format_script(&working)
    } else {
        append_fresh_song_block(source, &rows)
    }
}

fn make_auto_value(raw: String, is_db: bool) -> SongAutomationValue {
    let clean_num = raw.trim().trim_end_matches("db").trim();
    let num = clean_num
        .parse::<f64>()
        .map_or(None, |v| v.is_finite().then_some(v));
    SongAutomationValue {
        raw,
        num,
        unit: is_db.then(|| String::from("db")),
        fraction: None,
        span: None,
    }
}

fn format_pre_bake_scalar(val: f64, is_db: bool) -> String {
    let rounded = libm::round(val * 100.0) / 100.0;
    let num_str = format_clean_number(rounded);
    if is_db {
        format!("{num_str}db")
    } else {
        num_str
    }
}

fn resolve_pre_bake_restore_value(
    source: &str,
    rows: &[SongRow],
    meter_map: &LensMeterMap,
    param_path: &str,
    end_beat: f64,
    is_db: bool,
    fallback: &str,
) -> String {
    // 1. Inspect existing `song { <param_path> ... }` automation lane at `end_beat`.
    if let Some(lane) = rows.iter().find_map(|r| match r {
        SongRow::Automation(l) if l.target.trim().eq_ignore_ascii_case(param_path) => Some(l),
        _ => None,
    }) && !lane.points.is_empty()
    {
        let mut timed: Vec<(f64, &SongAutomationPoint)> = lane
            .points
            .iter()
            .map(|pt| (meter_map.pos_to_beats(&pt.pos), pt))
            .collect();
        timed.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut prev_idx: Option<usize> = None;
        for (idx, (b, _)) in timed.iter().enumerate() {
            if *b <= end_beat + BEAT_SNAP_TOL {
                prev_idx = Some(idx);
            } else {
                break;
            }
        }
        if let Some(pi) = prev_idx {
            let (pb, prev_pt) = timed[pi];
            let is_step = prev_pt
                .curve
                .as_deref()
                .is_some_and(|c| c.trim_start_matches('#').eq_ignore_ascii_case("step"));
            if let Some((nb, next_pt)) = timed.get(pi + 1)
                && !is_step
                && *nb > pb + BEAT_SNAP_TOL
                && end_beat > pb + BEAT_SNAP_TOL
                && let (Some(v0), Some(v1)) = (prev_pt.value.num, next_pt.value.num)
            {
                let t = ((end_beat - pb) / (*nb - pb)).clamp(0.0, 1.0);
                let interp = v0 + (v1 - v0) * t;
                return format_pre_bake_scalar(interp, is_db || prev_pt.value.unit.is_some());
            }
            return prev_pt.value.raw.clone();
        }
        return timed[0].1.value.raw.clone();
    }

    // 2. Inspect explicit `master` parameter in document lens or compiled graph.
    let prop_name = param_path.split_once('.').map_or(param_path, |(_, p)| p);
    let lens = extract_document_lens(source);
    if let Some(icv) = lens.in_code_values.iter().find(|v| {
        v.owner_id.eq_ignore_ascii_case("master") && v.param_name.eq_ignore_ascii_case(prop_name)
    }) && let Some(num) = icv.numeric_value.filter(|v| v.is_finite())
    {
        return format_pre_bake_scalar(num, is_db);
    }
    if let Some(graph) = crate::compile(source).graph
        && let Some(master_node) = graph.nodes.get("master")
        && let Some(num) = master_node
            .params
            .get(prop_name)
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite())
    {
        return format_pre_bake_scalar(num, is_db);
    }

    String::from(fallback)
}

/// Bakes a performed Punch-In FX gesture at the real live playhead beat into `song { }` rows.
///
/// Emits a marker and `MasterBus` automation, restoring the real pre-bake value at gesture end
/// rather than a hardcoded default when an existing master lane or parameter is present.
#[must_use]
pub fn bake_punch_in_to_source(
    source: &str,
    fx: PunchInFxKind,
    live_beat: f64,
    beats_per_bar: f64,
    dur_beats: f64,
    intensity: f32,
) -> String {
    let bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let start_beat = live_beat.max(0.0);
    let span_beats = dur_beats.clamp(0.5, 32.0);
    let end_beat = start_beat + span_beats;
    let amt = intensity.clamp(0.05, 1.0);
    let pct = libm::roundf(amt * 100.0) as u32;
    let fx_slug = fx.wire_slug();

    let (param_path, peak_val, default_restore, is_db, curve) = match fx {
        PunchInFxKind::DjFilterLp | PunchInFxKind::TapeStop => {
            let cut_db = libm::roundf(-12.0 * amt) as i32;
            (
                "master.eq_high_gain",
                format!("{cut_db}db"),
                "0db",
                true,
                "#smooth",
            )
        }
        PunchInFxKind::DjFilterHp => {
            let cut_db = libm::roundf(-12.0 * amt) as i32;
            (
                "master.eq_low_gain",
                format!("{cut_db}db"),
                "0db",
                true,
                "#smooth",
            )
        }
        PunchInFxKind::BitCrush => (
            "master.exciter_drive",
            format_pre_bake_scalar(f64::from((0.35 + 0.65 * amt).clamp(0.2, 1.0)), false),
            "0.22",
            false,
            "#step",
        ),
        PunchInFxKind::Stutter16 | PunchInFxKind::Stutter32 => (
            "master.comp_ratio",
            format_pre_bake_scalar(f64::from((4.0 + 12.0 * amt).clamp(2.0, 20.0)), false),
            "2",
            false,
            "#step",
        ),
        PunchInFxKind::SpinUp => {
            let boost_db = libm::roundf(6.0 * amt).max(1.0) as i32;
            (
                "master.eq_high_gain",
                format!("{boost_db}db"),
                "0db",
                true,
                "#smooth",
            )
        }
        PunchInFxKind::SpaceWash | PunchInFxKind::Freeze => (
            "master.mono_width",
            format_pre_bake_scalar(f64::from((1.1 + 0.8 * amt).clamp(1.0, 2.0)), false),
            "1",
            false,
            "#smooth",
        ),
        PunchInFxKind::RhythmicGate => (
            "master.comp_ratio",
            format_pre_bake_scalar(f64::from((6.0 + 12.0 * amt).clamp(2.0, 20.0)), false),
            "2",
            false,
            "#step",
        ),
        PunchInFxKind::SubDrop => {
            let boost_db = libm::roundf(6.0 * amt).max(1.0) as i32;
            (
                "master.eq_low_gain",
                format!("{boost_db}db"),
                "0db",
                true,
                "#smooth",
            )
        }
    };

    let existing = parse_existing_song_block(source);
    let mut rows = existing
        .as_ref()
        .map_or_else(Vec::new, |(_, _, r)| r.clone());
    let meter_map = LensMeterMap::from_rows(&rows, bpb);
    let restore_val = resolve_pre_bake_restore_value(
        source,
        &rows,
        &meter_map,
        param_path,
        end_beat,
        is_db,
        default_restore,
    );

    let start_pos = meter_map.beats_to_song_time_pos(start_beat);
    let end_pos = meter_map.beats_to_song_time_pos(end_beat);
    rows.push(SongRow::Marker(SongMarkerRow {
        pos: start_pos.clone(),
        label: format!("Punch-In: {fx_slug} ({pct}%)"),
        loc: SourceLocation::default(),
        span: None,
    }));

    let peak_point = SongAutomationPoint {
        pos: start_pos,
        value: make_auto_value(peak_val, is_db),
        curve: Some(String::from(curve.trim_start_matches('#'))),
        span: None,
    };
    let restore_point = SongAutomationPoint {
        pos: end_pos,
        value: make_auto_value(restore_val, is_db),
        curve: None,
        span: None,
    };

    if let Some(SongRow::Automation(lane)) = rows.iter_mut().find(|r| match r {
        SongRow::Automation(l) => l.target.trim().eq_ignore_ascii_case(param_path),
        _ => false,
    }) {
        lane.points.retain(|pt| {
            let b = meter_map.pos_to_beats(&pt.pos);
            b < start_beat - BEAT_SNAP_TOL || b > end_beat + BEAT_SNAP_TOL
        });
        lane.points.push(peak_point);
        lane.points.push(restore_point);
        lane.points.sort_by(|a, b| {
            meter_map
                .pos_to_beats(&a.pos)
                .total_cmp(&meter_map.pos_to_beats(&b.pos))
        });
    } else {
        rows.push(SongRow::Automation(SongAutomationLaneRow {
            target: String::from(param_path),
            points: vec![peak_point, restore_point],
            loc: SourceLocation::default(),
            span: None,
        }));
    }

    if let Some((song_start, song_end, _)) = existing {
        let mut working = String::from(source);
        working.replace_range(song_start..song_end, &format_song_block_content(&rows));
        format_script(&working)
    } else {
        append_fresh_song_block(source, &rows)
    }
}

const CELL_FOLLOW_DIRECTIVE_PREFIX: &str = "// cell_follow:";

fn render_cell_follow_directive(spec: &CellFollowActionSpec) -> String {
    if spec.repeats > 1 {
        format!(
            "    {CELL_FOLLOW_DIRECTIVE_PREFIX} #{}.{} x{} then {}",
            spec.section_name, spec.track_id, spec.repeats, spec.action
        )
    } else {
        format!(
            "    {CELL_FOLLOW_DIRECTIVE_PREFIX} #{}.{} then {}",
            spec.section_name, spec.track_id, spec.action
        )
    }
}

/// Extracts all per-cell `(section_name, track_id)` follow-action directives persisted inside
/// `live { ... }` (`// cell_follow: #<section>.<track> [x<repeats>] then <target>`) (`M40.5`).
#[must_use]
pub fn extract_cell_follow_actions_from_source(source: &str) -> Vec<CellFollowActionSpec> {
    let mut out: Vec<CellFollowActionSpec> = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(CELL_FOLLOW_DIRECTIVE_PREFIX) else {
            continue;
        };
        let rest = rest.trim();
        let Some((cell_tok, clause_tok)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        let clean_cell = cell_tok.trim().trim_start_matches('#');
        let Some((sec_part, track_part)) = clean_cell.split_once('.') else {
            continue;
        };
        let section_name = sec_part.trim();
        let track_id = track_part.trim();
        if section_name.is_empty() || track_id.is_empty() {
            continue;
        }
        let (repeats, parsed_action) = FollowAction::parse_clause(clause_tok.trim());
        let action = parsed_action.script_target();
        if let Some(existing) = out.iter_mut().find(|e| {
            e.section_name.eq_ignore_ascii_case(section_name)
                && e.track_id.eq_ignore_ascii_case(track_id)
        }) {
            existing.action = action;
            existing.repeats = repeats.max(1);
        } else {
            out.push(CellFollowActionSpec {
                section_name: String::from(section_name),
                track_id: String::from(track_id),
                action,
                repeats: repeats.max(1),
            });
        }
    }
    out
}

/// Inserts or updates a distinct scene follow-action row (`next`, `repeat`, `random`, `first`,
/// `stop`, `back`, or `#section`) inside `live { ... }` without collapsing actions to `next` (`M39.7`).
#[must_use]
pub fn upsert_distinct_follow_action_in_source(
    source: &str,
    section_name: &str,
    action_raw: &str,
) -> String {
    upsert_distinct_follow_action_with_repeats_in_source(source, section_name, action_raw, None)
}

/// Inserts or updates a distinct scene follow-action row in `live { ... }`.
///
/// Honors an explicit `repeats_override` (`Some(n)` with `n > 1` emits
/// `#<section> x<n> then <target>`) while preserving all per-cell follow actions.
#[must_use]
pub fn upsert_distinct_follow_action_with_repeats_in_source(
    source: &str,
    section_name: &str,
    action_raw: &str,
    repeats_override: Option<u32>,
) -> String {
    let clean_sec = section_name.trim().trim_start_matches('#');
    if clean_sec.is_empty() {
        return String::from(source);
    }
    let (parsed_repeats, action) = FollowAction::parse_clause(action_raw);
    let repeats = repeats_override
        .filter(|&r| r > 0)
        .unwrap_or(parsed_repeats)
        .max(1);
    let target = action.script_target();
    let row_text = if repeats > 1 {
        format!("    #{clean_sec} x{repeats} then {target}")
    } else {
        format!("    #{clean_sec} then {target}")
    };
    let cell_specs = extract_cell_follow_actions_from_source(source);

    let prog = crate::parser::parse_script_lenient(source);
    if let Some(live_block) = prog.body.into_iter().find_map(|stmt| match stmt {
        Statement::Live(lb) => Some(lb),
        _ => None,
    }) && let Some((start, end)) = live_block.span
        && start < end
        && end <= source.len()
    {
        let mut rendered_lines = vec![String::from("live {")];
        if let Some(ref q) = live_block.launch_quantization {
            rendered_lines.push(format!(
                "    launch: {}{}",
                format_clean_number(q.value),
                q.unit.trim_start_matches('.')
            ));
        }
        let mut replaced = false;
        for row in &live_block.rows {
            if row.section.eq_ignore_ascii_case(clean_sec) {
                if !replaced {
                    rendered_lines.push(row_text.clone());
                    replaced = true;
                }
            } else if row.repeats > 1 {
                rendered_lines.push(format!(
                    "    #{} x{} then {}",
                    row.section, row.repeats, row.then
                ));
            } else {
                rendered_lines.push(format!("    #{} then {}", row.section, row.then));
            }
        }
        if !replaced {
            rendered_lines.push(row_text);
        }
        for spec in &cell_specs {
            rendered_lines.push(render_cell_follow_directive(spec));
        }
        rendered_lines.push(String::from("}"));
        let mut working = String::from(source);
        working.replace_range(start..end, &rendered_lines.join("\n"));
        return format_script(&working);
    }

    let mut block_lines = vec![
        String::from("live {"),
        String::from("    launch: 1bar"),
        row_text,
    ];
    for spec in &cell_specs {
        block_lines.push(render_cell_follow_directive(spec));
    }
    block_lines.push(String::from("}"));
    let block_str = block_lines.join("\n");
    let trimmed = source.trim_end();
    let appended = if trimmed.is_empty() {
        format!("{block_str}\n")
    } else {
        format!("{trimmed}\n\n{block_str}\n")
    };
    format_script(&appended)
}

/// Inserts or updates a per-cell `(section_name, track_id)` follow-action directive inside
/// `live { ... }` without clobbering scene-level rows or sibling track cells (`M40.5`).
#[must_use]
pub fn upsert_cell_follow_action_in_source(
    source: &str,
    section_name: &str,
    track_id: &str,
    action_raw: &str,
    repeats_override: Option<u32>,
) -> String {
    let clean_sec = section_name.trim().trim_start_matches('#');
    let clean_track = track_id.trim();
    if clean_sec.is_empty() || clean_track.is_empty() {
        return String::from(source);
    }
    let (parsed_repeats, action) = FollowAction::parse_clause(action_raw);
    let repeats = repeats_override
        .filter(|&r| r > 0)
        .unwrap_or(parsed_repeats)
        .max(1);
    let target = action.script_target();

    let mut cell_specs = extract_cell_follow_actions_from_source(source);
    if let Some(existing) = cell_specs.iter_mut().find(|e| {
        e.section_name.eq_ignore_ascii_case(clean_sec)
            && e.track_id.eq_ignore_ascii_case(clean_track)
    }) {
        existing.action = target;
        existing.repeats = repeats;
    } else {
        cell_specs.push(CellFollowActionSpec {
            section_name: String::from(clean_sec),
            track_id: String::from(clean_track),
            action: target,
            repeats,
        });
    }

    let prog = crate::parser::parse_script_lenient(source);
    if let Some(live_block) = prog.body.into_iter().find_map(|stmt| match stmt {
        Statement::Live(lb) => Some(lb),
        _ => None,
    }) && let Some((start, end)) = live_block.span
        && start < end
        && end <= source.len()
    {
        let mut rendered_lines = vec![String::from("live {")];
        if let Some(ref q) = live_block.launch_quantization {
            rendered_lines.push(format!(
                "    launch: {}{}",
                format_clean_number(q.value),
                q.unit.trim_start_matches('.')
            ));
        }
        for row in &live_block.rows {
            if row.repeats > 1 {
                rendered_lines.push(format!(
                    "    #{} x{} then {}",
                    row.section, row.repeats, row.then
                ));
            } else {
                rendered_lines.push(format!("    #{} then {}", row.section, row.then));
            }
        }
        for spec in &cell_specs {
            rendered_lines.push(render_cell_follow_directive(spec));
        }
        rendered_lines.push(String::from("}"));
        let mut working = String::from(source);
        working.replace_range(start..end, &rendered_lines.join("\n"));
        return format_script(&working);
    }

    let mut block_lines = vec![String::from("live {"), String::from("    launch: 1bar")];
    for spec in &cell_specs {
        block_lines.push(render_cell_follow_directive(spec));
    }
    block_lines.push(String::from("}"));
    let block_str = block_lines.join("\n");
    let trimmed = source.trim_end();
    let appended = if trimmed.is_empty() {
        format!("{block_str}\n")
    } else {
        format!("{trimmed}\n\n{block_str}\n")
    };
    format_script(&appended)
}
