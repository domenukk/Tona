//! Indexed clip automation point extraction for `StudioArrangementClipState` (`Track AS.1`, `M40.8`).

use alloc::{format, string::String, vec, vec::Vec};

use crate::{
    lens::TonaDocumentLens,
    studio_preferences::StudioAutomationPoint,
    types::{CompiledGraph, ScheduledEvent},
};

pub(super) fn extract_named_symbol_arg(call_text: &str, key: &str) -> Option<String> {
    let needle = format!("{key}:");
    let pos = call_text.find(&needle)?;
    let after = call_text[pos + needle.len()..].trim_start();
    let stripped = after.strip_prefix('#').unwrap_or(after);
    let ident: String = stripped
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '/')
        .collect();
    (!ident.is_empty()).then_some(ident)
}

pub(super) fn extract_named_f64_arg(call_text: &str, key: &str) -> Option<f64> {
    let needle = format!("{key}:");
    let pos = call_text.find(&needle)?;
    let after = call_text[pos + needle.len()..].trim_start();
    let num_str: String = after
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    match num_str.parse::<f64>() {
        Ok(val) if val.is_finite() => Some(val),
        Ok(_) => None,
        Err(err) => {
            tracing::debug!(key, num_str = %num_str, error = %err, "Failed to parse clip f64 arg");
            None
        }
    }
}

pub(super) fn denormalize_curve_tag(tag: &str) -> String {
    match tag {
        "s_curve" | "scurve" | "smooth" => String::from("sCurve"),
        "step" | "holdstep" | "hold_step" => String::from("holdStep"),
        "sine" | "sinelfo" | "sine_lfo" => String::from("sineLfo"),
        "exp" | "exponential" => String::from("exponential"),
        "log" | "logarithmic" => String::from("logarithmic"),
        _ => String::from("linear"),
    }
}

fn parse_explicit_automate_call_points(
    source: &str,
    track_ident: &str,
    clip_id: &str,
) -> Option<Vec<StudioAutomationPoint>> {
    let mut explicit_pts: Vec<(usize, StudioAutomationPoint)> = Vec::new();
    let prefix = format!("{track_ident}.automate(");
    for raw_line in source.lines() {
        let trimmed = raw_line.trim();
        if !trimmed.starts_with(&prefix) {
            continue;
        }
        if let Some(target_clip) = extract_named_symbol_arg(trimmed, "clip")
            && target_clip != clip_id
            && !clip_id.starts_with(&target_clip)
        {
            continue;
        }
        let x = extract_named_f64_arg(trimmed, "x")
            .or_else(|| extract_named_f64_arg(trimmed, "at"))
            .map(|v| v.clamp(0.0, 1.0));
        let y = extract_named_f64_arg(trimmed, "y")
            .or_else(|| extract_named_f64_arg(trimmed, "val"))
            .or_else(|| extract_named_f64_arg(trimmed, "to"))
            .map(|v| v.clamp(0.0, 1.0));
        let curve = extract_named_symbol_arg(trimmed, "curve")
            .map_or_else(|| String::from("linear"), |c| denormalize_curve_tag(&c));
        let tension = extract_named_f64_arg(trimmed, "tension").map_or(0.0, |t| t.clamp(-1.0, 1.0));
        let pt_idx = extract_named_f64_arg(trimmed, "pt")
            .map_or(explicit_pts.len(), |idx| idx.max(0.0) as usize);

        if let (Some(beat_offset), Some(normalized_value)) = (x, y) {
            explicit_pts.push((
                pt_idx,
                StudioAutomationPoint {
                    beat_offset,
                    normalized_value,
                    curve_to_next: curve,
                    tension,
                },
            ));
        }
    }
    if explicit_pts.is_empty() {
        return None;
    }
    explicit_pts.sort_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| {
            a.1.beat_offset
                .partial_cmp(&b.1.beat_offset)
                .unwrap_or(core::cmp::Ordering::Equal)
        })
    });
    let mut pts: Vec<StudioAutomationPoint> = explicit_pts.into_iter().map(|(_, p)| p).collect();
    if pts.len() == 1 {
        let first = pts[0].clone();
        pts.push(StudioAutomationPoint {
            beat_offset: 1.0,
            normalized_value: first.normalized_value,
            curve_to_next: first.curve_to_next,
            tension: first.tension,
        });
    }
    Some(pts)
}

#[must_use]
pub(super) fn resolve_track_base_automation_norm(
    lens: &TonaDocumentLens,
    track_ident: &str,
) -> f64 {
    lens.in_code_values
        .iter()
        .find_map(|v| {
            if v.owner_id != track_ident {
                return None;
            }
            let val = v.numeric_value?;
            if v.unit.as_deref() == Some("hz") || val > 20.0 {
                Some(((val - 40.0) / 4000.0).clamp(0.05, 0.95))
            } else {
                Some(val.clamp(0.05, 0.95))
            }
        })
        .unwrap_or(0.5)
}

fn collect_graph_auto_points<'a, I>(
    events: I,
    start_beat: f64,
    duration_beats: f64,
) -> Option<Vec<StudioAutomationPoint>>
where
    I: IntoIterator<Item = &'a ScheduledEvent>,
{
    let span = duration_beats.max(0.25);
    let mut graph_pts = Vec::new();
    for ev in events {
        if ev.time_in_beats >= start_beat
            && ev.time_in_beats <= start_beat + span
            && let Some(val) = ev.params.get("value").and_then(serde_json::Value::as_f64)
        {
            let norm = if val > 1.0 {
                ((val - 40.0) / 4000.0).clamp(0.0, 1.0)
            } else {
                val.clamp(0.0, 1.0)
            };
            let curve = ev
                .params
                .get("curve")
                .and_then(serde_json::Value::as_str)
                .map_or_else(|| String::from("linear"), denormalize_curve_tag);
            let tension = ev
                .params
                .get("tension")
                .and_then(serde_json::Value::as_f64)
                .map_or(0.0, |t| t.clamp(-1.0, 1.0));
            graph_pts.push(StudioAutomationPoint {
                beat_offset: ((ev.time_in_beats - start_beat) / span).clamp(0.0, 1.0),
                normalized_value: norm,
                curve_to_next: curve,
                tension,
            });
        }
    }
    (graph_pts.len() >= 2).then_some(graph_pts)
}

/// Extracts clip automation points directly from `<ident>.automate(...)` statements and AST parameters
/// in `source` rather than returning hardcoded placeholder breakpoints (`Track AS.1`).
#[must_use]
pub fn extract_automation_points_for_clip(
    source: &str,
    track_ident: &str,
    clip_id: &str,
    lens: &TonaDocumentLens,
    compiled_graph: Option<&CompiledGraph>,
    start_beat: f64,
    duration_beats: f64,
) -> Vec<StudioAutomationPoint> {
    if source.contains(".automate(")
        && let Some(pts) = parse_explicit_automate_call_points(source, track_ident, clip_id)
    {
        return pts;
    }
    if let Some(graph) = compiled_graph {
        let filtered = graph.events.iter().filter(|ev| {
            ev.target_id == track_ident && ev.event_type != "note_on" && ev.event_type != "note_off"
        });
        if let Some(graph_pts) = collect_graph_auto_points(filtered, start_beat, duration_beats) {
            return graph_pts;
        }
    }
    let base_norm = resolve_track_base_automation_norm(lens, track_ident);
    flat_automation_pair(base_norm)
}

#[must_use]
pub(super) fn extract_automation_points_from_indexed_events(
    source: &str,
    has_automate_calls: bool,
    track_ident: &str,
    clip_id: &str,
    track_auto_events: &[&ScheduledEvent],
    base_norm: f64,
    (start_beat, duration_beats): (f64, f64),
) -> Vec<StudioAutomationPoint> {
    if has_automate_calls
        && let Some(pts) = parse_explicit_automate_call_points(source, track_ident, clip_id)
    {
        return pts;
    }
    if !track_auto_events.is_empty()
        && let Some(graph_pts) = collect_graph_auto_points(
            track_auto_events.iter().copied(),
            start_beat,
            duration_beats,
        )
    {
        return graph_pts;
    }
    flat_automation_pair(base_norm)
}

#[must_use]
fn flat_automation_pair(base_norm: f64) -> Vec<StudioAutomationPoint> {
    vec![
        StudioAutomationPoint {
            beat_offset: 0.0,
            normalized_value: base_norm,
            curve_to_next: String::from("linear"),
            tension: 0.0,
        },
        StudioAutomationPoint {
            beat_offset: 1.0,
            normalized_value: base_norm,
            curve_to_next: String::from("linear"),
            tension: 0.0,
        },
    ]
}
