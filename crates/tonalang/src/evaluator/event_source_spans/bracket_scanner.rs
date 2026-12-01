//! Bracket step-token scanner and beat-window mapper for `event_source_spans` (`M20.1`).

use alloc::vec::Vec;

use super::{TrackPatternSpec, find_matching_close_bracket, make_byte_span};
use crate::{
    lens::ByteSpan,
    parser::patterns::{DEFAULT_SIXTEENTH_STEP_BEATS, StepLengthSpec},
};

#[derive(Debug, Clone)]
pub(super) struct StepWindow {
    pub(super) start_beat: f64,
    pub(super) end_beat: f64,
    pub(super) span: ByteSpan,
}

#[derive(Debug, Clone)]
enum RawBracketItem {
    SubGroup {
        inner_open: usize,
        inner_close: usize,
        length_spec: StepLengthSpec,
    },
    Tie {
        steps: f64,
    },
    Rest {
        length_spec: StepLengthSpec,
    },
    Sounding {
        span: ByteSpan,
        length_spec: StepLengthSpec,
    },
}

pub(super) fn resolve_pattern_base_step_dur(
    source: &str,
    line_starts: &[usize],
    spec: &TrackPatternSpec,
    sec_dur: f64,
    beats_per_bar: f64,
    time_scale: f64,
) -> f64 {
    if let Some(explicit) = spec.explicit_step_beats {
        return (explicit / time_scale.max(1e-9)).max(0.01);
    }
    match spec.method.as_str() {
        "melody" | "notes" | "riff" | "line" => 2.0 / time_scale.max(1e-9),
        "degrees" => 0.5 / time_scale.max(1e-9),
        "chords" | "stab" | "progression" | "play_chords" | "harmony" => {
            let items = scan_bracket_items(
                source,
                line_starts,
                spec.open_bracket_byte + 1,
                spec.close_bracket_byte,
                beats_per_bar,
            );
            (sec_dur / (items.len().max(1) as f64)).max(0.25)
        }
        _ => DEFAULT_SIXTEENTH_STEP_BEATS / time_scale.max(1e-9),
    }
}

pub(super) fn parse_bracket_step_windows(
    source: &str,
    line_starts: &[usize],
    open_bracket: usize,
    close_bracket: usize,
    base_step_dur: f64,
    beats_per_bar: f64,
    time_scale: f64,
) -> (Vec<StepWindow>, f64) {
    if close_bracket <= open_bracket + 1 || close_bracket > source.len() {
        return (Vec::new(), 0.0);
    }
    let items = scan_bracket_items(
        source,
        line_starts,
        open_bracket + 1,
        close_bracket,
        beats_per_bar,
    );
    build_step_windows_from_items(
        source,
        line_starts,
        &items,
        0.0,
        base_step_dur,
        beats_per_bar,
        time_scale,
    )
}

fn build_step_windows_from_items(
    source: &str,
    line_starts: &[usize],
    items: &[RawBracketItem],
    slot_start_beats: f64,
    step_dur_beats: f64,
    beats_per_bar: f64,
    time_scale: f64,
) -> (Vec<StepWindow>, f64) {
    let mut windows: Vec<StepWindow> = Vec::new();
    let mut cursor = slot_start_beats;

    for item in items {
        match item {
            RawBracketItem::Rest { length_spec } => {
                cursor += length_spec.to_beats(step_dur_beats, time_scale);
            }
            RawBracketItem::Tie { steps } => {
                let dur = (*steps * step_dur_beats).max(0.001);
                if let Some(last) = windows.last_mut()
                    && (last.end_beat - cursor).abs() < 1e-5
                {
                    last.end_beat += dur;
                }
                cursor += dur;
            }
            RawBracketItem::Sounding { span, length_spec } => {
                let dur = length_spec.to_beats(step_dur_beats, time_scale);
                windows.push(StepWindow {
                    start_beat: cursor,
                    end_beat: cursor + dur,
                    span: span.clone(),
                });
                cursor += dur;
            }
            RawBracketItem::SubGroup {
                inner_open,
                inner_close,
                length_spec,
            } => {
                let group_dur = length_spec.to_beats(step_dur_beats, time_scale);
                let sub_items = scan_bracket_items(
                    source,
                    line_starts,
                    *inner_open + 1,
                    *inner_close,
                    beats_per_bar,
                );
                let total_sub_units: f64 = sub_items
                    .iter()
                    .map(|si| match si {
                        RawBracketItem::Tie { steps } => *steps,
                        RawBracketItem::Rest { length_spec: ls }
                        | RawBracketItem::Sounding {
                            length_spec: ls, ..
                        }
                        | RawBracketItem::SubGroup {
                            length_spec: ls, ..
                        } => match ls {
                            StepLengthSpec::Steps(s) => *s,
                            StepLengthSpec::Beats(_) => 1.0,
                        },
                    })
                    .sum::<f64>()
                    .max(1.0);
                let (sub_wins, _) = build_step_windows_from_items(
                    source,
                    line_starts,
                    &sub_items,
                    cursor,
                    group_dur / total_sub_units,
                    beats_per_bar,
                    time_scale,
                );
                windows.extend(sub_wins);
                cursor += group_dur;
            }
        }
    }

    (windows, (cursor - slot_start_beats).max(0.0))
}

fn scan_bracket_items(
    source: &str,
    line_starts: &[usize],
    inner_start: usize,
    inner_end: usize,
    beats_per_bar: f64,
) -> Vec<RawBracketItem> {
    let bytes = source.as_bytes();
    let end = inner_end.min(bytes.len());
    let mut items: Vec<RawBracketItem> = Vec::new();
    let mut i = inner_start.min(end);

    while i < end {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' || b == b'|' {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < end && bytes[i + 1] == b'/' {
            while i < end && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'['
            && let Some(sub_close) = find_matching_close_bracket(source, i, end)
        {
            let mut suffix_end = sub_close + 1;
            while suffix_end < end {
                let sb = bytes[suffix_end];
                if sb.is_ascii_whitespace()
                    || matches!(sb, b',' | b'|' | b'[' | b']')
                    || (sb == b'/' && suffix_end + 1 < end && bytes[suffix_end + 1] == b'/')
                {
                    break;
                }
                suffix_end += 1;
            }
            let suffix_str = &source[sub_close + 1..suffix_end];
            items.push(RawBracketItem::SubGroup {
                inner_open: i,
                inner_close: sub_close,
                length_spec: parse_token_step_length_spec(suffix_str, beats_per_bar),
            });
            i = suffix_end;
            continue;
        }

        let tok_start = i;
        let (mut paren_depth, mut angle_depth) = (0usize, 0usize);
        while i < end {
            let cb = bytes[i];
            if paren_depth == 0
                && angle_depth == 0
                && (cb.is_ascii_whitespace()
                    || matches!(cb, b',' | b'|' | b'[' | b']')
                    || (cb == b'/' && i + 1 < end && bytes[i + 1] == b'/'))
            {
                break;
            }
            match cb {
                b'(' => paren_depth += 1,
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b'<' => angle_depth += 1,
                b'>' => angle_depth = angle_depth.saturating_sub(1),
                _ => {}
            }
            i += 1;
        }
        let tok_end = i;
        if tok_end <= tok_start {
            i += 1;
            continue;
        }
        let tok_str = &source[tok_start..tok_end];

        let mut spaced_mult = 1.0_f64;
        if matches!(tok_str, "~" | "_" | ".") {
            let mut look = i;
            while look < end && matches!(bytes[look], b' ' | b'\t') {
                look += 1;
            }
            if look < end && bytes[look] == b'*' {
                look += 1;
                while look < end && matches!(bytes[look], b' ' | b'\t') {
                    look += 1;
                }
                let num_start = look;
                while look < end && (bytes[look].is_ascii_digit() || bytes[look] == b'.') {
                    look += 1;
                }
                if look > num_start
                    && let Ok(m) = source[num_start..look].parse::<f64>()
                    && m > 0.0
                {
                    spaced_mult = m;
                    i = look;
                }
            }
        }

        if tok_str.len() > 1
            && tok_str
                .bytes()
                .all(|ch| matches!(ch, b'x' | b'X' | b'o' | b'_'))
        {
            for (offset, &byte_val) in bytes.iter().enumerate().take(tok_end).skip(tok_start) {
                if byte_val == b'_' {
                    items.push(RawBracketItem::Rest {
                        length_spec: StepLengthSpec::Steps(1.0),
                    });
                } else {
                    items.push(RawBracketItem::Sounding {
                        span: make_byte_span(line_starts, offset, offset + 1),
                        length_spec: StepLengthSpec::Steps(1.0),
                    });
                }
            }
            continue;
        }
        if tok_str == ".." {
            items.push(RawBracketItem::Rest {
                length_spec: StepLengthSpec::Steps(2.0),
            });
            continue;
        }
        if tok_str == "~" || tok_str.starts_with("~*") {
            let mult = match tok_str.strip_prefix("~*") {
                Some(s) => s.parse::<f64>().unwrap_or(spaced_mult),
                None => spaced_mult,
            }
            .max(1.0);
            items.push(RawBracketItem::Tie { steps: mult });
            continue;
        }
        if is_rest_token_str(tok_str) {
            let spec = match parse_token_step_length_spec(tok_str, beats_per_bar) {
                StepLengthSpec::Steps(s) => StepLengthSpec::Steps(s * spaced_mult),
                StepLengthSpec::Beats(b) => StepLengthSpec::Beats(b * spaced_mult),
            };
            items.push(RawBracketItem::Rest { length_spec: spec });
            continue;
        }
        items.push(RawBracketItem::Sounding {
            span: make_byte_span(line_starts, tok_start, tok_end),
            length_spec: parse_token_step_length_spec(tok_str, beats_per_bar),
        });
    }
    items
}

fn is_rest_token_str(tok_str: &str) -> bool {
    if matches!(tok_str, "_" | "." | "rest")
        || tok_str.starts_with("_:")
        || tok_str.starts_with(".:")
        || tok_str.starts_with("_*")
    {
        return true;
    }
    tok_str
        .strip_prefix('_')
        .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_token_step_length_spec(tok_str: &str, beats_per_bar: f64) -> StepLengthSpec {
    if let Some(tail) = tok_str.strip_prefix('_')
        && !tail.is_empty()
        && let Ok(steps) = tail.parse::<f64>()
        && steps > 0.0
    {
        return StepLengthSpec::Steps(steps);
    }
    if let Some(tail) = tok_str.strip_prefix("_*")
        && let Ok(steps) = tail.parse::<f64>()
        && steps > 0.0
    {
        return StepLengthSpec::Steps(steps);
    }
    if let Some(open_p) = tok_str.find('(')
        && let Some(close_p) = tok_str.rfind(')')
        && close_p > open_p + 1
    {
        let inside = &tok_str[open_p + 1..close_p];
        if !inside.contains(':') {
            let parts: Vec<&str> = inside.split(',').map(str::trim).collect();
            if parts.len() >= 2
                && parts[0].parse::<usize>().is_ok()
                && let Ok(euclid_steps) = parts[1].parse::<usize>()
                && euclid_steps > 0
            {
                return StepLengthSpec::Steps(euclid_steps as f64);
            }
        }
    }

    let head = tok_str.split('(').next().unwrap_or(tok_str);
    let Some(colon_idx) = head.rfind(':') else {
        return StepLengthSpec::Steps(1.0);
    };
    let after_colon = &head[colon_idx + 1..];
    let dur_end = after_colon
        .find(['@', '?', '*', '^'])
        .unwrap_or(after_colon.len());
    let dur_spec = after_colon[..dur_end].trim().to_ascii_lowercase();
    if dur_spec.is_empty() {
        return StepLengthSpec::Steps(1.0);
    }
    if let Some(num_s) = dur_spec
        .strip_suffix("bars")
        .or_else(|| dur_spec.strip_suffix("bar"))
        && let Ok(bars) = num_s.trim_end_matches('.').parse::<f64>()
        && bars > 0.0
    {
        return StepLengthSpec::Beats(bars * beats_per_bar);
    }
    if let Some(num_s) = dur_spec
        .strip_suffix("beats")
        .or_else(|| dur_spec.strip_suffix("beat"))
        && let Ok(beats) = num_s.trim_end_matches('.').parse::<f64>()
        && beats > 0.0
    {
        return StepLengthSpec::Beats(beats);
    }
    if let Some((num_s, den_s)) = dur_spec.split_once('/')
        && let (Ok(num), Ok(den)) = (num_s.parse::<f64>(), den_s.parse::<f64>())
        && num > 0.0
        && den > 0.0
    {
        return StepLengthSpec::Beats((num / den) * beats_per_bar);
    }
    match dur_spec.parse::<f64>() {
        Ok(steps) if steps > 0.0 => StepLengthSpec::Steps(steps),
        Ok(_) => StepLengthSpec::Steps(1.0),
        Err(err) => {
            tracing::trace!(dur_spec = %dur_spec, error = %err, "Unrecognized step duration spec; defaulting to 1.0 step");
            StepLengthSpec::Steps(1.0)
        }
    }
}

pub(super) fn match_step_window(windows: &[StepWindow], cycle_beat: f64) -> Option<&StepWindow> {
    if let Some(exact) = windows
        .iter()
        .find(|w| cycle_beat >= w.start_beat - 1e-4 && cycle_beat < w.end_beat - 1e-4)
    {
        return Some(exact);
    }
    windows
        .iter()
        .min_by(|a, b| {
            (a.start_beat - cycle_beat)
                .abs()
                .partial_cmp(&(b.start_beat - cycle_beat).abs())
                .unwrap_or(core::cmp::Ordering::Equal)
        })
        .filter(|w| (w.start_beat - cycle_beat).abs() < 0.06)
}
