//! Continuity findings: opening drum-only stretches, mid-section harmony dropouts, and abrupt filter jumps.

use alloc::{format, string::String, vec::Vec};

use super::{
    Finding, FindingInputs, FindingKind, SectionProfile, SectionSpan, Severity, section_name_at,
};
use crate::{
    analysis::listening::{meter::SongMeterGrid, notes::PartRole},
    types::{
        ScheduledEvent,
        constants::{
            EVENT_AUTOMATE, PARAM_CUTOFF, PARAM_DURATION_BEATS, PARAM_END_BEAT, PARAM_FREQUENCY,
            PARAM_FROM, PARAM_HPF_CUTOFF, PARAM_PARAMETER, PARAM_START_BEAT, PARAM_TO,
        },
    },
};

/// Consecutive opening bars of drums alone that trigger a harmony dropout warning.
const OPENING_DRUM_ONLY_BARS: usize = 4;
/// Minimum section length (in bars) inspected for continuity dropouts.
const MIN_CONTINUITY_SECTION_BARS: usize = 4;
/// Minimum bars with harmony inside a section before mid-section holes are judged.
const MIN_HARMONY_BARS_IN_SECTION: usize = 2;
/// Minimum consecutive bars where harmony vanishes while drums keep playing.
const MIN_HARMONY_DROPOUT_BARS: usize = 2;
/// Lowest valid filter cutoff frequency (Hz) considered for jump detection.
const MIN_FILTER_CUTOFF_HZ: f64 = 20.0;
/// Cutoff frequency ratio (1.0 octave) that triggers an abrupt filter jump warning.
const MIN_FILTER_JUMP_RATIO: f64 = 2.0;
/// Maximum duration (beats) of a single ramp that counts as an instantaneous step jump.
const MAX_INSTANT_JUMP_BEATS: f64 = 0.25;
/// Maximum gap (beats) between consecutive automation segments at a boundary.
const MAX_BOUNDARY_GAP_BEATS: f64 = 0.5;
const PARAM_LPF_CUTOFF: &str = "lpf_cutoff";
const FILTER_CUTOFF_PARAMS: [&str; 4] = [
    PARAM_CUTOFF,
    PARAM_FREQUENCY,
    PARAM_LPF_CUTOFF,
    PARAM_HPF_CUTOFF,
];
const BREAK_SECTION_KEYWORD: &str = "break";
const OUTRO_SECTION_KEYWORD: &str = "outro";

#[derive(Debug, Clone)]
struct FilterAutomationSegment<'a> {
    target_id: &'a str,
    param: &'a str,
    from_hz: f64,
    to_hz: f64,
    start_beat: f64,
    end_beat: f64,
}

pub(super) fn continuity_findings(
    inputs: &FindingInputs<'_>,
    grid: &SongMeterGrid,
    findings: &mut Vec<Finding>,
) {
    opening_drum_only_findings(inputs, findings);
    harmony_dropout_findings(inputs, findings);
    abrupt_filter_jump_findings(inputs, grid, findings);
}

fn part_plays_at(inputs: &FindingInputs<'_>, part_idx: usize, bar_offset: usize) -> bool {
    inputs
        .part_bars_playing
        .get(part_idx)
        .and_then(|bars| bars.get(bar_offset))
        == Some(&true)
}

fn opening_drum_only_findings(inputs: &FindingInputs<'_>, findings: &mut Vec<Finding>) {
    let Some(first_section) = inputs.sections.first() else {
        return;
    };
    let has_drums = inputs.parts.iter().any(|p| p.role == PartRole::Drums);
    let has_pitched = inputs.parts.iter().any(|p| p.role.is_pitched());
    if !has_drums || !has_pitched || first_section.span.bars() < OPENING_DRUM_ONLY_BARS {
        return;
    }
    let all_drums_only = (0..OPENING_DRUM_ONLY_BARS).all(|b| {
        let drums = inputs
            .parts
            .iter()
            .enumerate()
            .any(|(i, p)| p.role == PartRole::Drums && part_plays_at(inputs, i, b));
        let pitched = inputs
            .parts
            .iter()
            .enumerate()
            .any(|(i, p)| p.role.is_pitched() && part_plays_at(inputs, i, b));
        drums && !pitched
    });
    if all_drums_only {
        findings.push(Finding::new(
            FindingKind::HarmonyDropout,
            Severity::Warning,
            &first_section.span,
            String::from("bars 1-4 play drums only with no bass, harmony or melody"),
        ));
    }
}

fn harmony_dropout_findings(inputs: &FindingInputs<'_>, findings: &mut Vec<Finding>) {
    let role_indices = |role: PartRole| -> Vec<usize> {
        inputs
            .parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (p.role == role).then_some(i))
            .collect()
    };
    let (drum_indices, harmony_indices) = (
        role_indices(PartRole::Drums),
        role_indices(PartRole::Harmony),
    );
    if drum_indices.is_empty() || harmony_indices.is_empty() {
        return;
    }
    let has_drums = |bar: usize| {
        let idx = bar.saturating_sub(inputs.first_bar);
        drum_indices.iter().any(|&d| part_plays_at(inputs, d, idx))
    };
    let has_harmony = |bar: usize| {
        let idx = bar.saturating_sub(inputs.first_bar);
        harmony_indices
            .iter()
            .any(|&h| part_plays_at(inputs, h, idx))
    };

    for (sec_idx, sec) in inputs.sections.iter().enumerate() {
        let lower = sec.span.name.to_ascii_lowercase();
        if lower.contains(BREAK_SECTION_KEYWORD)
            || lower.contains(OUTRO_SECTION_KEYWORD)
            || sec.span.bars() < MIN_CONTINUITY_SECTION_BARS
        {
            continue;
        }
        let harmony_bars = (sec.span.start_bar..sec.span.end_bar)
            .filter(|&b| has_harmony(b))
            .count();
        if harmony_bars < MIN_HARMONY_BARS_IN_SECTION {
            continue;
        }
        let mut best_hole: Option<(usize, usize)> = None;
        let mut cur_start: Option<usize> = None;
        for bar in sec.span.start_bar..=sec.span.end_bar {
            if bar < sec.span.end_bar && has_drums(bar) && !has_harmony(bar) {
                cur_start.get_or_insert(bar);
            } else if let Some(hole_start) = cur_start.take() {
                let (hole_end, hole_len) = (bar, bar - hole_start);
                let mid_section = hole_start > sec.span.start_bar
                    && (sec.span.start_bar..hole_start).any(&has_harmony);
                let post_intro = sec_idx > 0
                    && sec.span.start_bar > inputs.first_bar
                    && has_harmony(sec.span.start_bar - 1)
                    && hole_end < sec.span.end_bar;
                if hole_len >= MIN_HARMONY_DROPOUT_BARS
                    && (mid_section || post_intro)
                    && best_hole.is_none_or(|(bs, be)| hole_len > be - bs)
                {
                    best_hole = Some((hole_start, hole_end));
                }
            }
        }
        if let Some((hole_start, hole_end)) = best_hole {
            let hole_len = hole_end - hole_start;
            let mut finding = Finding::new(
                FindingKind::HarmonyDropout,
                Severity::Warning,
                &sec.span,
                format!(
                    "harmony drops out for {hole_len} bars (bars {}-{hole_end}) while drums keep playing",
                    hole_start + 1
                ),
            );
            finding.bars = (hole_start + 1, hole_end);
            findings.push(finding);
        }
    }
}

fn parse_filter_segment(ev: &ScheduledEvent) -> Option<FilterAutomationSegment<'_>> {
    if ev.event_type != EVENT_AUTOMATE {
        return None;
    }
    let param = ev.params.get(PARAM_PARAMETER)?.as_str()?;
    if !FILTER_CUTOFF_PARAMS.contains(&param) {
        return None;
    }
    let from_hz = ev.params.get(PARAM_FROM)?.as_f64()?;
    let to_hz = ev.params.get(PARAM_TO)?.as_f64()?;
    if from_hz < MIN_FILTER_CUTOFF_HZ || to_hz < MIN_FILTER_CUTOFF_HZ {
        return None;
    }
    let start_beat = ev
        .params
        .get(PARAM_START_BEAT)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(ev.time_in_beats);
    let end_beat = ev
        .params
        .get(PARAM_END_BEAT)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| {
            start_beat
                + ev.params
                    .get(PARAM_DURATION_BEATS)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0)
        });
    Some(FilterAutomationSegment {
        target_id: ev.target_id.as_str(),
        param,
        from_hz,
        to_hz,
        start_beat,
        end_beat,
    })
}

struct FilterJumpSpec<'a> {
    target_id: &'a str,
    param: &'a str,
    f_before: f64,
    f_after: f64,
    jump_beat: f64,
}

fn abrupt_filter_jump_findings(
    inputs: &FindingInputs<'_>,
    grid: &SongMeterGrid,
    findings: &mut Vec<Finding>,
) {
    let segments: Vec<FilterAutomationSegment<'_>> = inputs
        .events
        .iter()
        .filter_map(parse_filter_segment)
        .collect();
    let mut keys: Vec<(&str, &str)> = Vec::new();
    for seg in &segments {
        let key = (seg.target_id, seg.param);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    for (target_id, param) in keys {
        let mut group: Vec<&FilterAutomationSegment<'_>> = segments
            .iter()
            .filter(|s| s.target_id == target_id && s.param == param)
            .collect();
        group.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then(a.end_beat.total_cmp(&b.end_beat))
        });
        for seg in &group {
            let ratio = (seg.to_hz / seg.from_hz).max(seg.from_hz / seg.to_hz);
            if seg.start_beat > 0.0
                && seg.end_beat - seg.start_beat <= MAX_INSTANT_JUMP_BEATS
                && ratio >= MIN_FILTER_JUMP_RATIO
            {
                push_filter_jump_finding(
                    inputs.sections,
                    grid,
                    findings,
                    FilterJumpSpec {
                        target_id,
                        param,
                        f_before: seg.from_hz,
                        f_after: seg.to_hz,
                        jump_beat: seg.start_beat,
                    },
                );
            }
        }
        for pair in group.windows(2) {
            let (prev, curr) = (pair[0], pair[1]);
            let ratio = (curr.from_hz / prev.to_hz).max(prev.to_hz / curr.from_hz);
            if (curr.start_beat - prev.end_beat).abs() <= MAX_BOUNDARY_GAP_BEATS
                && ratio >= MIN_FILTER_JUMP_RATIO
            {
                push_filter_jump_finding(
                    inputs.sections,
                    grid,
                    findings,
                    FilterJumpSpec {
                        target_id,
                        param,
                        f_before: prev.to_hz,
                        f_after: curr.from_hz,
                        jump_beat: curr.start_beat,
                    },
                );
            }
        }
    }
}

fn push_filter_jump_finding(
    sections: &[SectionProfile],
    grid: &SongMeterGrid,
    findings: &mut Vec<Finding>,
    jump: FilterJumpSpec<'_>,
) {
    let FilterJumpSpec {
        target_id,
        param,
        f_before,
        f_after,
        jump_beat,
    } = jump;
    let bar = grid.beat_to_bar_floor(jump_beat);
    let detail = format!(
        "{target_id} {param} jumps from {f_before:.0} Hz to {f_after:.0} Hz at bar {}",
        bar + 1
    );
    let fallback_span = SectionSpan {
        name: section_name_at(sections, bar),
        start_bar: bar,
        end_bar: bar + 1,
    };
    let span = sections
        .iter()
        .find(|s| s.span.start_bar <= bar && bar < s.span.end_bar)
        .map_or(&fallback_span, |s| &s.span);
    findings.push(
        Finding::new(
            FindingKind::AbruptFilterJump,
            Severity::Warning,
            span,
            detail,
        )
        .with_parts(alloc::vec![String::from(target_id)]),
    );
}
