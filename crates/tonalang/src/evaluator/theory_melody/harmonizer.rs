//! Scale-aware diatonic harmonizer for melodies, chords, and pattern arrays.

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        constants::{EVENT_NOTE_ON, PARAM_NOTE},
        theory_melody::step_by_scale_degrees,
        values::{Environment, RuntimeValue},
    },
    theory::parse_note,
    types::{Expression, ScheduledEvent},
};

/// Maps standard interval names to diatonic scale steps.
#[must_use]
pub fn interval_name_to_steps(name: &str) -> Option<i32> {
    let clean = name
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .to_ascii_lowercase();
    match clean.as_str() {
        "unison" | "1st" | "prime" | "root" => Some(0),
        "second" | "2nd" => Some(1),
        "third" | "3rd" => Some(2),
        "fourth" | "4th" => Some(3),
        "fifth" | "5th" => Some(4),
        "sixth" | "6th" => Some(5),
        "seventh" | "7th" => Some(6),
        "octave" | "8ve" | "8th" | "oct" => Some(7),
        "ninth" | "9th" => Some(8),
        "tenth" | "10th" => Some(9),
        "eleventh" | "11th" => Some(10),
        "twelfth" | "12th" => Some(11),
        "thirteenth" | "13th" => Some(12),
        _ => None,
    }
}

/// Parses directional modifier (#above, #below, #up, #down, positive/negative numbers).
#[must_use]
pub fn parse_direction(val: &RuntimeValue) -> i32 {
    match val {
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let clean = s
                .trim()
                .trim_start_matches('#')
                .trim_start_matches(':')
                .to_ascii_lowercase();
            if clean.contains("below")
                || clean.contains("down")
                || clean.contains("sub")
                || clean.contains("under")
                || clean == "-"
            {
                -1
            } else {
                1
            }
        }
        RuntimeValue::Number(n) if *n < 0.0 => -1,
        _ => 1,
    }
}

/// Extracts diatonic interval steps and optional scale/root overrides from method call arguments.
pub fn parse_harmonize_intervals(
    args: &[Expression],
    named_args: Option<&HashMap<String, Expression>>,
    env: &mut Environment,
    eval_expr: &mut impl FnMut(&Expression, &mut Environment) -> RuntimeValue,
) -> (Vec<i32>, Option<String>, Option<String>) {
    let mut steps_vec = Vec::new();
    let mut root_override = None;
    let mut scale_override = None;

    if let Some(named) = named_args {
        for (k, expr) in named {
            let k_lower = k.to_ascii_lowercase();
            if k_lower == "root" {
                let v = eval_expr(expr, env);
                root_override = Some(v.as_str());
                continue;
            }
            if k_lower == "scale" {
                let v = eval_expr(expr, env);
                scale_override = Some(v.as_str());
                continue;
            }
            if let Some(base_steps) = interval_name_to_steps(&k_lower) {
                let v = eval_expr(expr, env);
                let dir = parse_direction(&v);
                let s = if dir < 0 { -base_steps } else { base_steps };
                if !steps_vec.contains(&s) {
                    steps_vec.push(s);
                }
            } else if matches!(
                k_lower.as_str(),
                "steps" | "step" | "interval" | "intervals"
            ) {
                let v = eval_expr(expr, env);
                extract_steps_from_value(&v, &mut steps_vec);
            } else if matches!(k_lower.as_str(), "above" | "up") {
                let v = eval_expr(expr, env);
                match v {
                    RuntimeValue::Number(n) => steps_vec.push(n as i32),
                    RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                        if let Some(step) = interval_name_to_steps(&s) {
                            steps_vec.push(step);
                        }
                    }
                    _ => {}
                }
            } else if matches!(k_lower.as_str(), "below" | "down") {
                let v = eval_expr(expr, env);
                match v {
                    RuntimeValue::Number(n) => steps_vec.push(-(n as i32)),
                    RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                        if let Some(step) = interval_name_to_steps(&s) {
                            steps_vec.push(-step);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    for arg in args {
        let v = eval_expr(arg, env);
        extract_steps_from_value(&v, &mut steps_vec);
    }

    if steps_vec.is_empty() {
        // Default diatonic 3rd above (+2 steps)
        steps_vec.push(2);
    }

    (steps_vec, root_override, scale_override)
}

fn extract_steps_from_value(val: &RuntimeValue, out: &mut Vec<i32>) {
    match val {
        RuntimeValue::Number(n) => {
            let s = *n as i32;
            if !out.contains(&s) {
                out.push(s);
            }
        }
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let clean = s
                .trim()
                .trim_start_matches('#')
                .trim_start_matches(':')
                .to_ascii_lowercase();
            let is_below =
                clean.contains("below") || clean.contains("down") || clean.contains("sub");
            let base_name = clean
                .replace("_below", "")
                .replace("_above", "")
                .replace("_down", "")
                .replace("_up", "")
                .replace("below", "")
                .replace("above", "");
            if let Some(steps) = interval_name_to_steps(&base_name) {
                let s = if is_below { -steps } else { steps };
                if !out.contains(&s) {
                    out.push(s);
                }
            } else {
                match clean.parse::<i32>() {
                    Ok(n) if !out.contains(&n) => out.push(n),
                    Ok(_) => {}
                    Err(err) => {
                        tracing::trace!(interval = %clean, error = %err, "Ignoring unrecognized harmony interval token");
                    }
                }
            }
        }
        RuntimeValue::Array(items) => {
            for it in items {
                extract_steps_from_value(it, out);
            }
        }
        _ => {}
    }
}

/// Generates a chord of MIDI pitches by diatonic scale-step harmonization.
#[must_use]
pub fn harmonize_pitch(base_midi: f64, intervals: &[i32], root: &str, scale: &str) -> Vec<f64> {
    let mut voices = Vec::with_capacity(intervals.len() + 1);
    voices.push(base_midi);
    for &steps in intervals {
        let harmonized = step_by_scale_degrees(base_midi, steps, root, scale);
        if !voices.contains(&harmonized) {
            voices.push(harmonized);
        }
    }
    voices
}

/// Applies diatonic harmonization to an array of pattern steps.
#[must_use]
pub fn harmonize_array(
    arr: &[RuntimeValue],
    intervals: &[i32],
    root: &str,
    scale: &str,
) -> Vec<RuntimeValue> {
    arr.iter()
        .map(|item| match item {
            RuntimeValue::Number(base_m) => {
                if *base_m <= 0.0 {
                    return item.clone();
                }
                let chord = harmonize_pitch(*base_m, intervals, root, scale);
                let mut params = HashMap::new();
                params.insert("chord_cluster".to_string(), RuntimeValue::Number(1.0));
                RuntimeValue::ParamLocked {
                    base: Box::new(RuntimeValue::Array(
                        chord.into_iter().map(RuntimeValue::Number).collect(),
                    )),
                    params,
                }
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                let trimmed = s.trim();
                if trimmed == "_"
                    || trimmed == "~"
                    || trimmed == "rest"
                    || trimmed == "-"
                    || trimmed == "."
                {
                    return item.clone();
                }
                if let Some(info) = parse_note(s) {
                    let chord = harmonize_pitch(info.midi, intervals, root, scale);
                    let mut params = HashMap::new();
                    params.insert("chord_cluster".to_string(), RuntimeValue::Number(1.0));
                    RuntimeValue::ParamLocked {
                        base: Box::new(RuntimeValue::Array(
                            chord.into_iter().map(RuntimeValue::Number).collect(),
                        )),
                        params,
                    }
                } else {
                    item.clone()
                }
            }
            RuntimeValue::ParamLocked { base, params } => match &**base {
                RuntimeValue::Number(base_m) => {
                    let chord = harmonize_pitch(*base_m, intervals, root, scale);
                    let mut p = params.clone();
                    p.insert("chord_cluster".to_string(), RuntimeValue::Number(1.0));
                    RuntimeValue::ParamLocked {
                        base: Box::new(RuntimeValue::Array(
                            chord.into_iter().map(RuntimeValue::Number).collect(),
                        )),
                        params: p,
                    }
                }
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    if let Some(info) = parse_note(s) {
                        let chord = harmonize_pitch(info.midi, intervals, root, scale);
                        let mut p = params.clone();
                        p.insert("chord_cluster".to_string(), RuntimeValue::Number(1.0));
                        RuntimeValue::ParamLocked {
                            base: Box::new(RuntimeValue::Array(
                                chord.into_iter().map(RuntimeValue::Number).collect(),
                            )),
                            params: p,
                        }
                    } else {
                        item.clone()
                    }
                }
                _ => item.clone(),
            },
            RuntimeValue::Array(sub_items) => {
                let mut harmonized_sub = Vec::new();
                for sub in sub_items {
                    if let RuntimeValue::Number(m) = sub {
                        let chord = harmonize_pitch(*m, intervals, root, scale);
                        harmonized_sub.extend(chord.into_iter().map(RuntimeValue::Number));
                    } else if let RuntimeValue::Str(s) = sub
                        && let Some(info) = parse_note(s)
                    {
                        let chord = harmonize_pitch(info.midi, intervals, root, scale);
                        harmonized_sub.extend(chord.into_iter().map(RuntimeValue::Number));
                    } else {
                        harmonized_sub.push(sub.clone());
                    }
                }
                let mut p = HashMap::new();
                p.insert("chord_cluster".to_string(), RuntimeValue::Number(1.0));
                RuntimeValue::ParamLocked {
                    base: Box::new(RuntimeValue::Array(harmonized_sub)),
                    params: p,
                }
            }
            other => other.clone(),
        })
        .collect()
}

/// Harmonizes scheduled events on an audio node by spawning companion harmonized note events.
pub fn harmonize_scheduled_events(
    target_id: &str,
    intervals: &[i32],
    root: &str,
    scale: &str,
    events: &mut Vec<ScheduledEvent>,
) {
    let mut new_events = Vec::new();
    for ev in events.iter() {
        if ev.target_id == target_id && ev.event_type == EVENT_NOTE_ON {
            if let Some(note_val) = ev
                .params
                .get(PARAM_NOTE)
                .and_then(serde_json::Value::as_f64)
            {
                for &steps in intervals {
                    let harm_midi = step_by_scale_degrees(note_val, steps, root, scale);
                    let mut harm_params = ev.params.clone();
                    harm_params.insert(PARAM_NOTE.to_string(), serde_json::json!(harm_midi));
                    new_events.push(ScheduledEvent {
                        time_in_beats: ev.time_in_beats,
                        target_id: ev.target_id.clone(),
                        event_type: EVENT_NOTE_ON.to_string(),
                        params: harm_params,
                        source_spans: alloc::vec::Vec::new(),
                    });
                }
            } else if let Some(notes_arr) =
                ev.params.get("notes").and_then(serde_json::Value::as_array)
            {
                let mut chord_notes: Vec<f64> = notes_arr
                    .iter()
                    .filter_map(serde_json::Value::as_f64)
                    .collect();
                let orig_len = chord_notes.len();
                for i in 0..orig_len {
                    for &steps in intervals {
                        let harm_midi = step_by_scale_degrees(chord_notes[i], steps, root, scale);
                        if !chord_notes.contains(&harm_midi) {
                            chord_notes.push(harm_midi);
                        }
                    }
                }
                let mut harm_params = ev.params.clone();
                harm_params.insert("notes".to_string(), serde_json::json!(chord_notes));
                new_events.push(ScheduledEvent {
                    time_in_beats: ev.time_in_beats,
                    target_id: ev.target_id.clone(),
                    event_type: ev.event_type.clone(),
                    params: harm_params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }
    }
    events.extend(new_events);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_harmonize_intervals_parsing() {
        let steps = interval_name_to_steps("third").expect("third");
        assert_eq!(steps, 2);
        let steps5 = interval_name_to_steps("fifth").expect("fifth");
        assert_eq!(steps5, 4);
        let steps8 = interval_name_to_steps("octave").expect("octave");
        assert_eq!(steps8, 7);
    }

    #[test]
    fn test_harmonize_c_major_scale_degrees() {
        // [C4 (60), D4 (62), E4 (64), F4 (65)] + third: #above (+2 steps) in C Major
        // C4 -> C4 (60) + E4 (64) [Maj 3rd: 4st]
        // D4 -> D4 (62) + F4 (65) [Min 3rd: 3st]
        // E4 -> E4 (64) + G4 (67) [Min 3rd: 3st]
        // F4 -> F4 (65) + A4 (69) [Maj 3rd: 4st]
        let input = vec![
            RuntimeValue::Number(60.0),
            RuntimeValue::Number(62.0),
            RuntimeValue::Number(64.0),
            RuntimeValue::Number(65.0),
        ];
        let harmonized = harmonize_array(&input, &[2], "C4", "major");
        assert_eq!(harmonized.len(), 4);

        for (idx, (expected_root, expected_third)) in
            [(60.0, 64.0), (62.0, 65.0), (64.0, 67.0), (65.0, 69.0)]
                .into_iter()
                .enumerate()
        {
            if let RuntimeValue::ParamLocked { base, .. } = &harmonized[idx] {
                if let RuntimeValue::Array(chord) = &**base {
                    assert_eq!(chord.len(), 2);
                    assert_eq!(chord[0].as_f64(), expected_root);
                    assert_eq!(chord[1].as_f64(), expected_third);
                } else {
                    panic!("Expected array base in chord");
                }
            } else {
                panic!("Expected ParamLocked chord cluster");
            }
        }
    }
}
