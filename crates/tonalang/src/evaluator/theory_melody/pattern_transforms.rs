//! `SPEC.md` §6 pattern value transforms (`|`, `.fast`, `.slow`, `.invert`, `.quantize`,
//! `.voice_lead`, `.drunk`, `.mutate`, `.filter`, `.vel` scale & ramp).

use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use hashbrown::HashMap;

use super::{
    humanizer::{SWING_TRIPLET_RATIO, TrackGaussianRng},
    melody_scheduler::{optimize_voice_leading, quantize_to_scale},
    step_by_scale_degrees,
};
use crate::{
    evaluator::{
        constants::{DEFAULT_NOTE_GATE, PARAM_VELOCITY, glyph_velocity},
        values::{Rng, RuntimeValue},
        velocity_overshoot::{MAX_NOTE_VELOCITY, clamp_note_velocity},
    },
    parser::patterns::{
        DEFAULT_SIXTEENTH_STEP_BEATS, PARAM_STEP_SPAN, StepLengthSpec, runtime_step_length_spec,
    },
    theory::{is_chord_symbol, parse_note, resolve_chord_notes},
};

/// Internal `ParamLocked` marker key for parallel pattern layers (`p | q`, `stack(p, q)`).
pub const PARAM_PARALLEL_EXACT: &str = "parallel_exact";
/// Internal `ParamLocked` marker key for polyrhythm / parallel layer containers.
pub const PARAM_POLYRHYTHM_LAYERS: &str = "polyrhythm_layers";
/// Internal `ParamLocked` marker key indicating velocity came from an explicit `@v` lock scaled by `.vel(...)`.
pub const PARAM_VEL_EXPLICIT_SCALED: &str = "__vel_explicit_scaled";
/// Internal `ParamLocked` marker key for direct `.vel(...)` intended velocity (pre-clamp).
pub const PARAM_VEL_DIRECT: &str = "__vel_direct";
/// Internal `ParamLocked` key for per-step grid duration in beats.
pub const PARAM_STEP_DUR: &str = "step_dur";
const PARAM_DURATION: &str = "duration";
const PARAM_DUR: &str = "dur";
const PARAM_GATE: &str = "gate";
const PARAM_VEL: &str = "vel";
const PARAM_VOL: &str = "vol";
const PARAM_CHORD_CLUSTER: &str = "chord_cluster";
const PARAM_STRUM: &str = "strum";
const PARAM_SPREAD: &str = "spread";
const PARAM_POLYRHYTHM_BEATS: &str = "polyrhythm_beats";
const REST_GLYPH: &str = "_";
const MUTATE_DEGREE_OFFSETS: [i32; 4] = [-2, -1, 1, 2];
const MIN_DURATION_SCALE: f64 = 1.0e-6;
const FLOAT_TOL: f64 = 1.0e-9;

/// Canonical maximum swing delay in beats on a 16th-note step (`SPEC.md` §4: `2/3` of a 16th).
pub const SPEC_SWING_SIXTEENTH_MAX_BEATS: f64 = DEFAULT_SIXTEENTH_STEP_BEATS * SWING_TRIPLET_RATIO;

/// Returns `true` when `token` is a silent rest or tie symbol.
#[must_use]
pub fn is_rest_or_tie_str(token: &str) -> bool {
    let trimmed = token.trim();
    trimmed.is_empty()
        || matches!(trimmed, "_" | "." | "rest" | "~" | "-")
        || (trimmed.starts_with('_') && !trimmed.chars().any(char::is_alphabetic))
}

/// Returns `true` when `item` (unwrapping `ParamLocked`) represents a rest or tie step.
#[must_use]
pub fn is_rest_or_tie_item(item: &RuntimeValue) -> bool {
    match item {
        RuntimeValue::ParamLocked { base, .. } => is_rest_or_tie_item(base),
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => is_rest_or_tie_str(s),
        RuntimeValue::Bool(false) => true,
        RuntimeValue::Number(n) => *n == 0.0,
        _ => false,
    }
}

/// Replaces a dropped step with a silent `_` rest while preserving its exact timing locks.
#[must_use]
pub fn make_rest_preserving_timing(item: &RuntimeValue) -> RuntimeValue {
    if is_rest_or_tie_item(item) {
        return item.clone();
    }
    let rest_base = RuntimeValue::Str(REST_GLYPH.to_string());
    if let RuntimeValue::ParamLocked { params, .. } = item {
        let mut timing_params = HashMap::new();
        for key in [
            PARAM_STEP_SPAN,
            PARAM_STEP_DUR,
            PARAM_DURATION,
            PARAM_DUR,
            PARAM_POLYRHYTHM_BEATS,
        ] {
            if let Some(val) = params.get(key) {
                timing_params.insert(key.to_string(), val.clone());
            }
        }
        if !timing_params.is_empty() {
            return RuntimeValue::ParamLocked {
                base: Box::new(rest_base),
                params: timing_params,
            };
        }
    }
    rest_base
}

/// Computes the single-cycle beat duration of a pattern item on `default_step_dur` (at `time_scale`).
#[must_use]
pub fn item_step_duration_beats(
    item: &RuntimeValue,
    default_step_dur: f64,
    time_scale: f64,
) -> f64 {
    let scale = time_scale.max(MIN_DURATION_SCALE);
    if let RuntimeValue::ParamLocked { params, .. } = item {
        if params.contains_key(PARAM_PARALLEL_EXACT)
            && let Some(sd) = params.get(PARAM_STEP_DUR)
        {
            return sd.as_f64() / scale;
        }
        if let Some(sd) = params.get(PARAM_STEP_DUR) {
            let item_grid = sd.as_f64() / scale;
            return runtime_step_length_spec(item).to_beats(item_grid, scale);
        }
    }
    runtime_step_length_spec(item).to_beats(default_step_dur, scale)
}

/// Builds a parallel layered pattern (`p | q`, `SPEC.md` §6) preserving each layer's exact timing.
#[must_use]
pub fn build_parallel_pattern(layers_in: Vec<RuntimeValue>) -> RuntimeValue {
    let mut flat_layers: Vec<RuntimeValue> = Vec::new();
    let mut max_span_beats = 0.0_f64;

    for val in layers_in {
        let as_arr = match val {
            RuntimeValue::Array(items) => items,
            other => vec![other],
        };
        if as_arr.is_empty() {
            continue;
        }
        if as_arr.len() == 1
            && let RuntimeValue::ParamLocked { base, params } = &as_arr[0]
            && params.contains_key(PARAM_PARALLEL_EXACT)
            && let RuntimeValue::Array(existing_layers) = base.as_ref()
        {
            let span = params
                .get(PARAM_STEP_DUR)
                .map_or(DEFAULT_SIXTEENTH_STEP_BEATS, RuntimeValue::as_f64);
            max_span_beats = max_span_beats.max(span);
            flat_layers.extend(existing_layers.iter().cloned());
            continue;
        }
        let layer_dur: f64 = as_arr
            .iter()
            .map(|it| item_step_duration_beats(it, DEFAULT_SIXTEENTH_STEP_BEATS, 1.0))
            .sum();
        max_span_beats = max_span_beats.max(layer_dur);
        flat_layers.push(RuntimeValue::Array(as_arr));
    }

    if flat_layers.is_empty() {
        return RuntimeValue::Array(Vec::new());
    }
    if flat_layers.len() == 1 {
        return flat_layers
            .pop()
            .unwrap_or_else(|| RuntimeValue::Array(Vec::new()));
    }

    let mut params = HashMap::new();
    params.insert(
        PARAM_POLYRHYTHM_LAYERS.to_string(),
        RuntimeValue::Number(1.0),
    );
    params.insert(PARAM_PARALLEL_EXACT.to_string(), RuntimeValue::Number(1.0));
    params.insert(
        PARAM_STEP_DUR.to_string(),
        RuntimeValue::Number(max_span_beats.max(MIN_DURATION_SCALE)),
    );
    RuntimeValue::Array(vec![RuntimeValue::ParamLocked {
        base: Box::new(RuntimeValue::Array(flat_layers)),
        params,
    }])
}

/// Scales every step's grid and note duration by `dur_mult` (`.fast(n)` => `1/n`, `.slow(n)` => `n`).
#[must_use]
pub fn scale_pattern_durations(arr: &[RuntimeValue], dur_mult: f64) -> Vec<RuntimeValue> {
    if !dur_mult.is_finite() || dur_mult <= 0.0 || (dur_mult - 1.0).abs() < FLOAT_TOL {
        return arr.to_vec();
    }
    let total_beats: f64 = arr
        .iter()
        .map(|it| item_step_duration_beats(it, DEFAULT_SIXTEENTH_STEP_BEATS, 1.0) * dur_mult)
        .sum();
    arr.iter()
        .map(|item| scale_item_duration(item, dur_mult, total_beats))
        .collect()
}

fn scale_item_duration(item: &RuntimeValue, dur_mult: f64, total_beats: f64) -> RuntimeValue {
    if let RuntimeValue::ParamLocked { base, params } = item {
        if params.contains_key(PARAM_PARALLEL_EXACT)
            && let RuntimeValue::Array(layers) = base.as_ref()
        {
            let mut next_params = params.clone();
            let prev_sd = params
                .get(PARAM_STEP_DUR)
                .map_or(DEFAULT_SIXTEENTH_STEP_BEATS, RuntimeValue::as_f64);
            next_params.insert(
                PARAM_STEP_DUR.to_string(),
                RuntimeValue::Number((prev_sd * dur_mult).max(MIN_DURATION_SCALE)),
            );
            let scaled_layers: Vec<RuntimeValue> = layers
                .iter()
                .map(|layer| match layer {
                    RuntimeValue::Array(steps) => {
                        RuntimeValue::Array(scale_pattern_durations(steps, dur_mult))
                    }
                    other => scale_item_duration(other, dur_mult, total_beats),
                })
                .collect();
            return RuntimeValue::ParamLocked {
                base: Box::new(RuntimeValue::Array(scaled_layers)),
                params: next_params,
            };
        }

        let mut next_params = params.clone();
        let has_step_dur = next_params.contains_key(PARAM_STEP_DUR);
        let has_step_span = next_params.contains_key(PARAM_STEP_SPAN);
        if !has_step_dur
            && !has_step_span
            && let Some(explicit_beats) = next_params
                .get(PARAM_DURATION)
                .or_else(|| next_params.get(PARAM_DUR))
                .map(RuntimeValue::as_f64)
        {
            let new_dur = (explicit_beats * dur_mult).max(MIN_DURATION_SCALE);
            next_params.remove(PARAM_DUR);
            next_params.insert(PARAM_DURATION.to_string(), RuntimeValue::Number(new_dur));
            return RuntimeValue::ParamLocked {
                base: base.clone(),
                params: next_params,
            };
        }

        let base_sd = next_params
            .get(PARAM_STEP_DUR)
            .map_or(DEFAULT_SIXTEENTH_STEP_BEATS, RuntimeValue::as_f64);
        let new_sd = (base_sd * dur_mult).max(MIN_DURATION_SCALE);
        next_params.insert(PARAM_STEP_DUR.to_string(), RuntimeValue::Number(new_sd));
        next_params.insert(
            PARAM_POLYRHYTHM_BEATS.to_string(),
            RuntimeValue::Number(total_beats.max(MIN_DURATION_SCALE)),
        );
        if let Some(prev_dur) = next_params
            .get(PARAM_DURATION)
            .or_else(|| next_params.get(PARAM_DUR))
            .map(RuntimeValue::as_f64)
        {
            next_params.remove(PARAM_DUR);
            next_params.insert(
                PARAM_DURATION.to_string(),
                RuntimeValue::Number((prev_dur * dur_mult).max(MIN_DURATION_SCALE)),
            );
        } else if !has_step_span
            && !next_params.contains_key(PARAM_GATE)
            && !next_params.contains_key(PARAM_POLYRHYTHM_LAYERS)
            && !is_rest_or_tie_item(base)
        {
            next_params.insert(
                PARAM_DURATION.to_string(),
                RuntimeValue::Number(new_sd * DEFAULT_NOTE_GATE),
            );
        }
        return RuntimeValue::ParamLocked {
            base: base.clone(),
            params: next_params,
        };
    }

    let new_sd = (DEFAULT_SIXTEENTH_STEP_BEATS * dur_mult).max(MIN_DURATION_SCALE);
    let mut params = HashMap::new();
    params.insert(PARAM_STEP_DUR.to_string(), RuntimeValue::Number(new_sd));
    params.insert(
        PARAM_POLYRHYTHM_BEATS.to_string(),
        RuntimeValue::Number(total_beats.max(MIN_DURATION_SCALE)),
    );
    if !is_rest_or_tie_item(item) && !matches!(item, RuntimeValue::Array(_)) {
        params.insert(
            PARAM_DURATION.to_string(),
            RuntimeValue::Number(new_sd * DEFAULT_NOTE_GATE),
        );
    }
    RuntimeValue::ParamLocked {
        base: Box::new(item.clone()),
        params,
    }
}

/// Extracts a MIDI pitch from a pitched step (unwrapping `ParamLocked`), or `None` for rests/ties/glyphs.
#[must_use]
pub fn extract_pitched_midi(item: &RuntimeValue) -> Option<f64> {
    match item {
        RuntimeValue::ParamLocked { base, params } => {
            if params.contains_key(PARAM_CHORD_CLUSTER)
                && let RuntimeValue::Array(notes) = base.as_ref()
            {
                return notes.iter().find_map(extract_pitched_midi);
            }
            extract_pitched_midi(base)
        }
        RuntimeValue::Number(m) if *m > 0.0 => Some(*m),
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            if is_rest_or_tie_str(trimmed) || glyph_velocity(trimmed).is_some() {
                None
            } else {
                parse_note(trimmed).map(|n| n.midi)
            }
        }
        _ => None,
    }
}

fn transform_pitches_preserving_locks(
    item: &RuntimeValue,
    f: &mut impl FnMut(f64) -> f64,
) -> RuntimeValue {
    match item {
        RuntimeValue::ParamLocked { base, params } => RuntimeValue::ParamLocked {
            base: Box::new(transform_pitches_preserving_locks(base, f)),
            params: params.clone(),
        },
        RuntimeValue::Array(items) => RuntimeValue::Array(
            items
                .iter()
                .map(|sub| transform_pitches_preserving_locks(sub, f))
                .collect(),
        ),
        RuntimeValue::Number(m) if *m > 0.0 => RuntimeValue::Number(f(*m)),
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            if is_rest_or_tie_str(trimmed) || glyph_velocity(trimmed).is_some() {
                item.clone()
            } else if let Some(info) = parse_note(trimmed) {
                let new_midi = f(info.midi);
                if let Some(slide_midi) = info.slide_target {
                    let from_name = midi_to_sharp_note_name(new_midi);
                    let to_name = midi_to_sharp_note_name(f(slide_midi));
                    RuntimeValue::Str(format!("{from_name}->{to_name}"))
                } else {
                    RuntimeValue::Number(new_midi)
                }
            } else {
                item.clone()
            }
        }
        RuntimeValue::Stochastic {
            options,
            weights,
            probability,
        } => RuntimeValue::Stochastic {
            options: options
                .iter()
                .map(|opt| transform_pitches_preserving_locks(opt, f))
                .collect(),
            weights: weights.clone(),
            probability: *probability,
        },
        other => other.clone(),
    }
}

#[must_use]
fn midi_to_sharp_note_name(midi: f64) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let rounded = midi.round() as i32;
    let pc = rounded.rem_euclid(12) as usize;
    let oct = rounded.div_euclid(12) - 1;
    format!("{}{oct}", NAMES[pc])
}

/// Melodic pivot inversion (`SPEC.md` §6 `.invert()`), preserving rests, ties, and step locks.
#[must_use]
pub fn invert_pattern(arr: &[RuntimeValue]) -> Vec<RuntimeValue> {
    let Some(pivot) = arr.iter().find_map(extract_pitched_midi) else {
        return arr.to_vec();
    };
    arr.iter()
        .map(|item| transform_pitches_preserving_locks(item, &mut |midi| 2.0 * pivot - midi))
        .collect()
}

/// Quantizes every pitched note/cluster in `arr` to `(root, scale)`, preserving rests, ties, and locks.
#[must_use]
pub fn quantize_pattern(arr: &[RuntimeValue], root: &str, scale: &str) -> Vec<RuntimeValue> {
    arr.iter()
        .map(|item| {
            transform_pitches_preserving_locks(item, &mut |midi| {
                quantize_to_scale(midi, root, scale)
            })
        })
        .collect()
}

/// Diatonic random displacement (`SPEC.md` §6 `.drunk(step: n)`), preserving rests, ties, and locks.
#[must_use]
pub fn drunk_pattern(
    arr: &[RuntimeValue],
    max_step: i32,
    root: &str,
    scale: &str,
    rng: &mut Rng,
) -> Vec<RuntimeValue> {
    let clamped_step = max_step.max(0);
    if clamped_step == 0 {
        return arr.to_vec();
    }
    let span = (clamped_step as usize) * 2 + 1;
    arr.iter()
        .map(|item| {
            transform_pitches_preserving_locks(item, &mut |midi| {
                let delta = (rng.gen_range(0, span) as i32) - clamped_step;
                let snapped = quantize_to_scale(midi, root, scale);
                step_by_scale_degrees(snapped, delta, root, scale)
            })
        })
        .collect()
}

/// Probabilistic diatonic note mutation (`SPEC.md` §6 `.mutate(prob: p)`), preserving rests, ties, and locks.
#[must_use]
pub fn mutate_pattern(
    arr: &[RuntimeValue],
    prob: f64,
    root: &str,
    scale: &str,
    rng: &mut Rng,
) -> Vec<RuntimeValue> {
    let clamped_prob = prob.clamp(0.0, 1.0);
    if clamped_prob <= 0.0 {
        return arr.to_vec();
    }
    arr.iter()
        .map(|item| {
            transform_pitches_preserving_locks(item, &mut |midi| {
                if rng.gen_bool(clamped_prob) {
                    let delta =
                        MUTATE_DEGREE_OFFSETS[rng.gen_range(0, MUTATE_DEGREE_OFFSETS.len())];
                    let snapped = quantize_to_scale(midi, root, scale);
                    step_by_scale_degrees(snapped, delta, root, scale)
                } else {
                    midi
                }
            })
        })
        .collect()
}

fn unwrap_item_and_locks(item: &RuntimeValue) -> (&RuntimeValue, HashMap<String, RuntimeValue>) {
    let mut params = HashMap::new();
    let mut cur = item;
    while let RuntimeValue::ParamLocked {
        base,
        params: inner,
    } = cur
    {
        for (k, v) in inner {
            params.entry(k.clone()).or_insert_with(|| v.clone());
        }
        cur = base.as_ref();
    }
    (cur, params)
}

fn extract_chord_voicing(base: &RuntimeValue, root: &str, scale: &str) -> Option<Vec<f64>> {
    match base {
        RuntimeValue::Array(inner) => {
            let notes: Vec<f64> = inner.iter().filter_map(extract_pitched_midi).collect();
            (!notes.is_empty()).then_some(notes)
        }
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            if is_rest_or_tie_str(trimmed) || glyph_velocity(trimmed).is_some() {
                return None;
            }
            if let Some(note) = parse_note(trimmed) {
                return Some(vec![note.midi]);
            }
            let base_sym = trimmed.split('^').next().unwrap_or(trimmed);
            if is_chord_symbol(trimmed) || is_chord_symbol(base_sym) {
                let notes = resolve_chord_notes(trimmed, root, scale);
                return (!notes.is_empty()).then_some(notes);
            }
            None
        }
        RuntimeValue::Number(m) if *m > 0.0 => Some(vec![*m]),
        _ => None,
    }
}

/// Smooth minimal-movement chord voice leading (`SPEC.md` §6 `.voice_lead()`), preserving rests,
/// ties, and all per-step duration/velocity/parameter locks.
#[must_use]
pub fn voice_lead_pattern(arr: &[RuntimeValue], root: &str, scale: &str) -> Vec<RuntimeValue> {
    let mut chord_slots: Vec<(usize, HashMap<String, RuntimeValue>)> = Vec::new();
    let mut chord_lists: Vec<Vec<f64>> = Vec::new();

    for (idx, item) in arr.iter().enumerate() {
        if is_rest_or_tie_item(item) {
            continue;
        }
        let (base, params) = unwrap_item_and_locks(item);
        if params.contains_key(PARAM_POLYRHYTHM_LAYERS) {
            continue;
        }
        if let Some(notes) = extract_chord_voicing(base, root, scale) {
            chord_slots.push((idx, params));
            chord_lists.push(notes);
        }
    }

    if chord_lists.is_empty() {
        return arr.to_vec();
    }

    let optimized = optimize_voice_leading(&chord_lists);
    let mut out = arr.to_vec();
    for ((slot_idx, mut params), voiced_notes) in chord_slots.into_iter().zip(optimized) {
        params.insert(PARAM_CHORD_CLUSTER.to_string(), RuntimeValue::Number(1.0));
        out[slot_idx] = RuntimeValue::ParamLocked {
            base: Box::new(RuntimeValue::Array(
                voiced_notes.into_iter().map(RuntimeValue::Number).collect(),
            )),
            params,
        };
    }
    out
}

/// Controls whether a scaled step velocity stays unclamped (for call-site overshoot reporting) or
/// clamps immediately into the normalized note range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VelocityScaleClamp {
    /// Preserve intended velocity above `1.0` so `VelocityOvershoot` can report clamped hits.
    Unclamped,
    /// Clamp active hits directly into `[MIN_NOTE_VELOCITY, MAX_NOTE_VELOCITY]`.
    Normalized,
}

/// Scales a single step item's velocity multiplicatively by `factor` (`SPEC.md` §5.2 & §6).
///
/// Leaves rests and ties untouched and stores pre-clamp intended velocity when requested so
/// `velocity_overshoot` reports notes exceeding `1.0` before the scheduler clamps to `[MIN, MAX]`.
#[must_use]
pub fn scale_item_velocity(
    item: &RuntimeValue,
    factor: f64,
    clamp_mode: VelocityScaleClamp,
) -> RuntimeValue {
    let safe_factor = if factor.is_finite() {
        factor.max(0.0)
    } else {
        0.0
    };
    let finish = |v: f64| match clamp_mode {
        VelocityScaleClamp::Normalized => {
            if v <= 0.0 {
                0.0
            } else {
                clamp_note_velocity(v)
            }
        }
        VelocityScaleClamp::Unclamped => v.max(0.0),
    };
    if is_rest_or_tie_item(item) {
        return item.clone();
    }

    match item {
        RuntimeValue::ParamLocked { base, params } => {
            if params.contains_key(PARAM_CHORD_CLUSTER)
                && let RuntimeValue::Array(members) = base.as_ref()
            {
                let mut next_params = params.clone();
                let outer_vel = next_params
                    .remove(PARAM_VELOCITY)
                    .or_else(|| next_params.remove(PARAM_VEL))
                    .or_else(|| next_params.remove(PARAM_VOL))
                    .map(|v| v.as_f64());
                next_params.remove(PARAM_VEL_DIRECT);
                let scaled_members: Vec<RuntimeValue> = members
                    .iter()
                    .map(|m| {
                        let has_own_vel = matches!(
                            m,
                            RuntimeValue::ParamLocked { params: mp, .. }
                                if mp.contains_key(PARAM_VELOCITY)
                                    || mp.contains_key(PARAM_VEL)
                                    || mp.contains_key(PARAM_VOL)
                        );
                        let eff_factor = match (outer_vel, has_own_vel) {
                            (Some(ov), false) => ov * safe_factor,
                            _ => safe_factor,
                        };
                        scale_item_velocity(m, eff_factor, clamp_mode)
                    })
                    .collect();
                return RuntimeValue::ParamLocked {
                    base: Box::new(RuntimeValue::Array(scaled_members)),
                    params: next_params,
                };
            }
            if params.contains_key(PARAM_POLYRHYTHM_LAYERS)
                && let RuntimeValue::Array(layers) = base.as_ref()
            {
                let scaled_layers: Vec<RuntimeValue> = layers
                    .iter()
                    .map(|layer| match layer {
                        RuntimeValue::Array(steps) => RuntimeValue::Array(
                            steps
                                .iter()
                                .map(|st| scale_item_velocity(st, safe_factor, clamp_mode))
                                .collect(),
                        ),
                        other => scale_item_velocity(other, safe_factor, clamp_mode),
                    })
                    .collect();
                return RuntimeValue::ParamLocked {
                    base: Box::new(RuntimeValue::Array(scaled_layers)),
                    params: params.clone(),
                };
            }
            if let RuntimeValue::Array(sub_items) = base.as_ref() {
                let scaled_sub: Vec<RuntimeValue> = sub_items
                    .iter()
                    .map(|st| scale_item_velocity(st, safe_factor, clamp_mode))
                    .collect();
                let mut next_params = params.clone();
                next_params.remove(PARAM_VELOCITY);
                next_params.remove(PARAM_VEL);
                next_params.remove(PARAM_VOL);
                next_params.remove(PARAM_VEL_DIRECT);
                return RuntimeValue::ParamLocked {
                    base: Box::new(RuntimeValue::Array(scaled_sub)),
                    params: next_params,
                };
            }
            if let RuntimeValue::ParamLocked {
                base: inner_base,
                params: inner_params,
            } = base.as_ref()
            {
                let mut merged = inner_params.clone();
                for (k, v) in params {
                    merged.insert(k.clone(), v.clone());
                }
                let flat = RuntimeValue::ParamLocked {
                    base: inner_base.clone(),
                    params: merged,
                };
                return scale_item_velocity(&flat, safe_factor, clamp_mode);
            }

            let mut next_params = params.clone();
            let explicit_lock = next_params
                .get(PARAM_VELOCITY)
                .or_else(|| next_params.get(PARAM_VEL))
                .or_else(|| next_params.get(PARAM_VOL))
                .map(RuntimeValue::as_f64);
            let base_vel = explicit_lock.unwrap_or_else(|| unscaled_leaf_velocity(base));
            next_params.remove(PARAM_VEL);
            next_params.remove(PARAM_VOL);
            next_params.insert(
                PARAM_VELOCITY.to_string(),
                RuntimeValue::Number(finish(base_vel * safe_factor)),
            );
            next_params.insert(PARAM_VEL_DIRECT.to_string(), RuntimeValue::Number(1.0));
            if explicit_lock.is_some() {
                next_params.insert(
                    PARAM_VEL_EXPLICIT_SCALED.to_string(),
                    RuntimeValue::Number(1.0),
                );
            }
            RuntimeValue::ParamLocked {
                base: base.clone(),
                params: next_params,
            }
        }
        RuntimeValue::SliceTransform {
            index,
            pitch_shift,
            reverse,
            duration,
            velocity,
        } => {
            let base_vel = velocity.unwrap_or(MAX_NOTE_VELOCITY);
            RuntimeValue::SliceTransform {
                index: *index,
                pitch_shift: *pitch_shift,
                reverse: *reverse,
                duration: *duration,
                velocity: Some(finish(base_vel * safe_factor)),
            }
        }
        RuntimeValue::Array(sub_items) => RuntimeValue::Array(
            sub_items
                .iter()
                .map(|st| scale_item_velocity(st, safe_factor, clamp_mode))
                .collect(),
        ),
        RuntimeValue::Stochastic {
            options,
            weights,
            probability,
        } => RuntimeValue::Stochastic {
            options: options
                .iter()
                .map(|opt| scale_item_velocity(opt, safe_factor, clamp_mode))
                .collect(),
            weights: weights.clone(),
            probability: *probability,
        },
        other => {
            let base_vel = unscaled_leaf_velocity(other);
            let mut params = HashMap::new();
            params.insert(
                PARAM_VELOCITY.to_string(),
                RuntimeValue::Number(finish(base_vel * safe_factor)),
            );
            params.insert(PARAM_VEL_DIRECT.to_string(), RuntimeValue::Number(1.0));
            RuntimeValue::ParamLocked {
                base: Box::new(other.clone()),
                params,
            }
        }
    }
}

#[must_use]
fn unscaled_leaf_velocity(item: &RuntimeValue) -> f64 {
    match item {
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            glyph_velocity(s.trim()).unwrap_or(MAX_NOTE_VELOCITY)
        }
        RuntimeValue::SliceTransform { velocity, .. } => velocity.unwrap_or(MAX_NOTE_VELOCITY),
        _ => MAX_NOTE_VELOCITY,
    }
}

/// Applies cycling multiplicative `.vel(...)` scaling across `arr` (`SPEC.md` §5.2 & §6).
#[must_use]
pub fn scale_pattern_velocities(arr: &[RuntimeValue], scales: &[f64]) -> Vec<RuntimeValue> {
    if scales.is_empty() {
        return arr.to_vec();
    }
    arr.iter()
        .enumerate()
        .map(|(idx, item)| {
            scale_item_velocity(
                item,
                scales[idx % scales.len()],
                VelocityScaleClamp::Unclamped,
            )
        })
        .collect()
}

/// Applies a `.vel(from -> to)` ramp multiplicatively across active steps of `arr` (`SPEC.md` §6).
#[must_use]
pub fn ramp_pattern_velocities(
    arr: &[RuntimeValue],
    from_vel: f64,
    to_vel: f64,
    curve_tag: Option<&str>,
) -> Vec<RuntimeValue> {
    if arr.is_empty() {
        return Vec::new();
    }
    let mut step_starts = Vec::with_capacity(arr.len());
    let mut cursor = 0.0_f64;
    let mut min_active = f64::MAX;
    let mut max_active = f64::MIN;
    for item in arr {
        let start = cursor;
        let step_beats = match runtime_step_length_spec(item) {
            StepLengthSpec::Steps(s) => s * DEFAULT_SIXTEENTH_STEP_BEATS,
            StepLengthSpec::Beats(b) => b,
        };
        cursor += step_beats.max(MIN_DURATION_SCALE);
        step_starts.push(start);
        if !is_rest_or_tie_item(item) {
            min_active = min_active.min(start);
            max_active = max_active.max(start);
        }
    }
    if min_active > max_active {
        return arr.to_vec();
    }
    let span = max_active - min_active;
    let clamp_mode =
        if from_vel <= MAX_NOTE_VELOCITY + FLOAT_TOL && to_vel <= MAX_NOTE_VELOCITY + FLOAT_TOL {
            VelocityScaleClamp::Normalized
        } else {
            VelocityScaleClamp::Unclamped
        };
    arr.iter()
        .enumerate()
        .map(|(idx, item)| {
            if is_rest_or_tie_item(item) {
                return item.clone();
            }
            let alpha = if span <= FLOAT_TOL {
                0.0
            } else {
                ((step_starts[idx] - min_active) / span).clamp(0.0, 1.0)
            };
            let shaped = match curve_tag.map(|s| s.trim().trim_start_matches(['#', ':'])) {
                Some("exp" | "exponential") => alpha * alpha,
                Some("smooth" | "scurve" | "s_curve") => alpha * alpha * (3.0 - 2.0 * alpha),
                Some("step") => {
                    if alpha < 1.0 - FLOAT_TOL {
                        0.0
                    } else {
                        1.0
                    }
                }
                _ => alpha,
            };
            let factor = from_vel + shaped * (to_vel - from_vel);
            scale_item_velocity(item, factor, clamp_mode)
        })
        .collect()
}

/// Seeds a [`TrackGaussianRng`] deterministically from the evaluator's `seed:`-driven [`Rng`].
#[must_use]
pub fn gaussian_rng_from_eval_rng(rng: &mut Rng) -> TrackGaussianRng {
    let hi = (rng.next_f64().to_bits()) ^ 0x9E37_79B9_7F4A_7C15;
    let lo = rng.next_f64().to_bits().rotate_left(29);
    TrackGaussianRng::new((hi ^ lo).max(1))
}

/// Returns `true` when `param_key` is an internal pattern scheduling marker (never forwarded to DSP).
#[must_use]
pub fn is_internal_step_param_key(key: &str) -> bool {
    matches!(
        key,
        PARAM_CHORD_CLUSTER
            | PARAM_POLYRHYTHM_LAYERS
            | PARAM_PARALLEL_EXACT
            | PARAM_VEL_DIRECT
            | PARAM_VEL_EXPLICIT_SCALED
            | PARAM_STEP_DUR
            | PARAM_POLYRHYTHM_BEATS
            | PARAM_VELOCITY
            | PARAM_VEL
            | PARAM_VOL
            | PARAM_DURATION
            | PARAM_DUR
            | PARAM_GATE
            | PARAM_STEP_SPAN
            | PARAM_STRUM
            | PARAM_SPREAD
            | "strum_octaves"
            | "strum_direction"
            | "voicing"
            | "slop"
            | "swing_override"
            | "condition"
            | "cond"
            | "prob"
            | "probability"
            | "chance"
            | "nudge"
            | crate::evaluator::expressions::PARAM_TIME_UNIT_TAG
    )
}
