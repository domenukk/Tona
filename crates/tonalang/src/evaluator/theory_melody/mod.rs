//! Music theory, chord expansion, and melodic motif transformations.

use alloc::{string::ToString, vec::Vec};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        constants::{
            DEFAULT_NOTE_GATE, EVENT_NOTE_ON, METHOD_ALTERNATE, METHOD_CLAMP, METHOD_DEGRADE,
            METHOD_DEGRADE_BY, METHOD_DROP_RESTS, METHOD_EVERY, METHOD_HUMANIZE, METHOD_INTERLEAVE,
            METHOD_INVERT, METHOD_JUX, METHOD_LINGER, METHOD_MASK, METHOD_OFTEN, METHOD_PALINDROME,
            METHOD_PHRASE, METHOD_RARELY, METHOD_RATCHET, METHOD_REV, METHOD_REVERSE, METHOD_RIFF,
            METHOD_SOMETIMES, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY,
        },
        values::{Rng, RuntimeValue, parse_musical_division},
    },
    theory::{get_scale_notes, parse_note, resolve_chord_notes},
    types::{Expression, ScheduledEvent},
};

/// Resolves a scale-degree step item (number, unquoted/quoted degree token like `b3`/`#4`,
/// tie `-`, rest `_`, or `ParamLocked`/sub-array wrapper) into a MIDI-resolved `RuntimeValue`.
#[must_use]
pub fn resolve_degree_item(item: RuntimeValue, root: &str, scale: &str) -> RuntimeValue {
    match item {
        RuntimeValue::Number(num) => {
            if num == 0.0 {
                RuntimeValue::Str("_".to_string())
            } else if let Some(midi) = resolve_degree_to_midi(&num.to_string(), root, scale) {
                RuntimeValue::Number(midi)
            } else {
                RuntimeValue::Number(num)
            }
        }
        RuntimeValue::SliceTransform {
            index,
            duration,
            velocity,
            ..
        } => {
            let base = if index == 0 {
                RuntimeValue::Str("_".to_string())
            } else if let Some(midi) = resolve_degree_to_midi(&index.to_string(), root, scale) {
                RuntimeValue::Number(midi)
            } else {
                RuntimeValue::Number(index as f64)
            };
            let mut params = HashMap::new();
            if let Some(d) = duration {
                params.insert("duration".to_string(), RuntimeValue::Number(d));
                params.insert(
                    crate::parser::patterns::PARAM_STEP_SPAN.to_string(),
                    RuntimeValue::Number(d),
                );
            }
            if let Some(v) = velocity {
                params.insert("velocity".to_string(), RuntimeValue::Number(v));
            }
            if params.is_empty() {
                base
            } else {
                RuntimeValue::ParamLocked {
                    base: alloc::boxed::Box::new(base),
                    params,
                }
            }
        }
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            if matches!(trimmed, "~" | "-") {
                RuntimeValue::Str("~".to_string())
            } else if matches!(trimmed, "_" | "." | "rest") {
                RuntimeValue::Str("_".to_string())
            } else if let Some(midi) = resolve_degree_to_midi(trimmed, root, scale) {
                RuntimeValue::Number(midi)
            } else {
                RuntimeValue::Str(s)
            }
        }
        RuntimeValue::ParamLocked { base, params } => {
            let resolved_base = resolve_degree_item(*base, root, scale);
            if let RuntimeValue::ParamLocked {
                base: inner_base,
                params: mut inner_params,
            } = resolved_base
            {
                inner_params.extend(params);
                RuntimeValue::ParamLocked {
                    base: inner_base,
                    params: inner_params,
                }
            } else {
                RuntimeValue::ParamLocked {
                    base: alloc::boxed::Box::new(resolved_base),
                    params,
                }
            }
        }
        RuntimeValue::Array(sub) => RuntimeValue::Array(
            sub.into_iter()
                .map(|x| resolve_degree_item(x, root, scale))
                .collect(),
        ),
        other => other,
    }
}

/// Applies optional cycling per-step `gates`, `vels`, and `cutoffs` (in Hz) onto a pattern array
/// by wrapping active steps in `RuntimeValue::ParamLocked` while preserving explicit per-note locks.
#[must_use]
pub fn apply_step_articulation(
    notes: &[RuntimeValue],
    gates: Option<&[f64]>,
    vels: Option<&[f64]>,
    cutoffs: Option<&[f64]>,
) -> Vec<RuntimeValue> {
    let has_gates = gates.is_some_and(|g| !g.is_empty());
    let has_vels = vels.is_some_and(|v| !v.is_empty());
    let has_cutoffs = cutoffs.is_some_and(|c| !c.is_empty());
    if !has_gates && !has_vels && !has_cutoffs {
        return notes.to_vec();
    }
    notes
        .iter()
        .enumerate()
        .map(|(i, item)| {
            if pattern_transforms::is_rest_or_tie_item(item) {
                return item.clone();
            }
            let (base_item, mut p_map) = match item {
                RuntimeValue::ParamLocked { base, params } => ((**base).clone(), params.clone()),
                other => (other.clone(), HashMap::new()),
            };
            if let Some(g_arr) = gates.filter(|g| !g.is_empty())
                && !p_map.contains_key("gate")
            {
                p_map.insert(
                    "gate".to_string(),
                    RuntimeValue::Number(g_arr[i % g_arr.len()]),
                );
            }
            if let Some(v_arr) = vels.filter(|v| !v.is_empty())
                && !p_map.contains_key("vel")
                && !p_map.contains_key("velocity")
                && !p_map.contains_key("vol")
            {
                p_map.insert(
                    "vel".to_string(),
                    RuntimeValue::Number(v_arr[i % v_arr.len()]),
                );
            }
            if let Some(c_arr) = cutoffs.filter(|c| !c.is_empty())
                && !p_map.contains_key("cutoff")
                && !p_map.contains_key("cut")
                && !p_map.contains_key("lpf")
            {
                p_map.insert(
                    "cutoff".to_string(),
                    RuntimeValue::Number(c_arr[i % c_arr.len()]),
                );
            }
            if p_map.is_empty() {
                base_item
            } else {
                RuntimeValue::ParamLocked {
                    base: alloc::boxed::Box::new(base_item),
                    params: p_map,
                }
            }
        })
        .collect()
}

/// Mutable render sink threaded through the melodic scheduling helpers: the
/// humanization RNG, the event buffer being built, and the running maximum
/// end-time across all scheduled events.
pub struct RenderSink<'a> {
    pub rng: &'a mut Rng,
    pub events: &'a mut Vec<ScheduledEvent>,
    pub max_duration: &'a mut f64,
}

impl core::fmt::Debug for RenderSink<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RenderSink")
            .field("max_duration", &self.max_duration)
            .finish_non_exhaustive()
    }
}

/// Timing/shape knobs for [`schedule_melody`].
#[derive(Debug, Clone, Copy)]
pub struct MelodyParams {
    pub raw_step: f64,
    /// When `Some`, the per-step duration (in beats) to use directly, overriding the
    /// `raw_step`-derived value. Set by the `dur:`-without-`step:` auto-spread (cleanup g).
    pub step_override: Option<f64>,
    pub default_gate: f64,
    pub swing: Option<f64>,
    pub humanize: f64,
    pub duration_beats: f64,
    pub velocity: f64,
    /// Whether `velocity` came from an explicit `vel:` / `vol:` (see `locked_step_velocity`).
    pub velocity_explicit: bool,
    pub loop_offset: f64,
    pub time_scale: f64,
}

/// Timing/shape knobs for [`schedule_chords`].
#[derive(Debug, Clone, Copy)]
pub struct ChordParams<'a> {
    pub raw_step: Option<f64>,
    pub gate: Option<f64>,
    pub gates: Option<&'a [f64]>,
    pub vels: Option<&'a [f64]>,
    pub groove: Option<&'a str>,
    pub swing: Option<f64>,
    pub humanize: f64,
    pub duration_beats: f64,
    pub velocity: f64,
    pub repeat_override: Option<usize>,
    pub loop_offset: f64,
    pub time_scale: f64,
}

/// Timing/shape knobs for [`schedule_arpeggiation`].
#[derive(Debug, Clone, Copy)]
pub struct ArpParams<'a> {
    pub raw_step: f64,
    pub octaves: usize,
    pub gate: f64,
    pub gates: Option<&'a [f64]>,
    pub vels: Option<&'a [f64]>,
    pub groove: Option<&'a str>,
    pub humanize: f64,
    pub swing: Option<f64>,
    pub chance: f64,
    pub ratchet_prob: f64,
    pub duration_beats: f64,
    pub base_velocity: f64,
    pub loop_offset: f64,
    pub time_scale: f64,
}

/// Timing/shape knobs for [`schedule_euclidean`].
#[derive(Debug, Clone, Copy)]
pub struct EuclidParams<'a> {
    pub hits: usize,
    pub steps: usize,
    pub rotation: usize,
    pub raw_step: f64,
    pub groove: Option<&'a str>,
    pub swing: Option<f64>,
    pub note: f64,
    pub velocity: f64,
    pub duration_beats: f64,
    pub loop_offset: f64,
    pub time_scale: f64,
}

/// Placement of a single step within a repeating melodic phrase.
#[derive(Debug, Clone, Copy)]
pub struct StepPlacement {
    note_index: usize,
    step_base: f64,
    grid_step_dur: f64,
    item_step_dur: f64,
    time_scale: f64,
    rep_offset: f64,
    duration_beats: f64,
    loop_offset: f64,
}

/// A single melody note descriptor emitted by `emit_note_event`.
#[derive(Debug, Clone, Copy)]
pub struct NoteEvent {
    midi: f64,
    note_dur: f64,
    custom_offset: Option<f64>,
    note_vel: f64,
    slide_tgt: Option<f64>,
}

/// Groove feel (swing + humanize + groove template + cycling gates/velocities) plus optional explicit hit times.
#[derive(Debug, Clone, Copy)]
pub struct Feel<'a> {
    pub swing: Option<f64>,
    pub humanize: f64,
    pub times: Option<&'a [f64]>,
    pub groove: Option<&'a str>,
    pub gates: Option<&'a [f64]>,
    pub vels: Option<&'a [f64]>,
}

/// Semitones in one octave.
const SEMITONES_PER_OCTAVE: f64 = 12.0;

/// Steps `start..end` of `arr`, clipped to its length. An empty or inverted range (`[6..2]`)
/// yields an empty pattern instead of panicking.
#[must_use]
fn half_open_slice(arr: &[RuntimeValue], start: usize, end: usize) -> Vec<RuntimeValue> {
    arr.get(start..end.min(arr.len()))
        .map_or_else(Vec::new, <[RuntimeValue]>::to_vec)
}

/// Evaluates array transformations (reverse, invert, transpose, shift, etc.).
#[must_use]
pub fn eval_array_transform(
    arr: &[RuntimeValue],
    method: &str,
    args: &[Expression],
    rng: &mut Rng,
    eval_expr: &mut impl FnMut(&Expression) -> RuntimeValue,
) -> Option<RuntimeValue> {
    match method {
        METHOD_REVERSE | METHOD_REV => {
            let mut rev = arr.to_vec();
            rev.reverse();
            Some(RuntimeValue::Array(rev))
        }
        METHOD_INVERT => Some(RuntimeValue::Array(pattern_transforms::invert_pattern(arr))),
        "inv" => {
            // Chord inversion (SPEC §0.5, `Dm9.inv(1)`): raise the lowest `n` notes an octave.
            let inv_count = args
                .first()
                .map_or(1, |first| eval_expr(first).as_f64() as usize);
            if inv_count > 0 && !arr.is_empty() {
                let n = arr.len();
                let mut inverted = arr.to_vec();
                let full_octaves = (inv_count / n) as f64 * 12.0;
                let rem = inv_count % n;
                if full_octaves > 0.0 {
                    for val in &mut inverted {
                        *val = match val {
                            RuntimeValue::Number(num) => RuntimeValue::Number(*num + full_octaves),
                            RuntimeValue::Str(s) => {
                                let midi =
                                    parse_note(s).map_or(60.0, |note| note.midi) + full_octaves;
                                RuntimeValue::Number(midi)
                            }
                            _ => continue,
                        };
                    }
                }
                if rem > 0 {
                    inverted.rotate_left(rem);
                    for val in &mut inverted[n - rem..] {
                        *val = match val {
                            RuntimeValue::Number(num) => RuntimeValue::Number(*num + 12.0),
                            RuntimeValue::Str(s) => {
                                let midi = parse_note(s).map_or(60.0, |note| note.midi) + 12.0;
                                RuntimeValue::Number(midi)
                            }
                            _ => continue,
                        };
                    }
                }
                Some(RuntimeValue::Array(inverted))
            } else {
                Some(RuntimeValue::Array(arr.to_vec()))
            }
        }
        "drop2" => {
            if arr.len() >= 4 {
                let mut sorted = arr.to_vec();
                let idx = sorted.len() - 2;
                match &mut sorted[idx] {
                    RuntimeValue::Number(n) => *n -= 12.0,
                    RuntimeValue::Str(s) => {
                        let midi = parse_note(s).map_or(60.0, |n| n.midi) - 12.0;
                        sorted[idx] = RuntimeValue::Number(midi);
                    }
                    _ => {}
                }
                Some(RuntimeValue::Array(sorted))
            } else {
                Some(RuntimeValue::Array(arr.to_vec()))
            }
        }
        "voice_lead" => Some(RuntimeValue::Array(pattern_transforms::voice_lead_pattern(
            arr, "C3", "minor",
        ))),
        "octave" | "up" | "down" => {
            let amount = args.first().map_or(1.0, |first| eval_expr(first).as_f64());
            // `octave(n)` and `up(n)` raise by n octaves; `down(n)` lowers by n octaves.
            let shift = if method == "down" {
                -amount * SEMITONES_PER_OCTAVE
            } else {
                amount * SEMITONES_PER_OCTAVE
            };
            let transposed: Vec<RuntimeValue> = arr
                .iter()
                .map(|item| crate::evaluator::expressions::transpose_pattern_value(item, shift))
                .collect();
            Some(RuntimeValue::Array(transposed))
        }
        "rotate" => {
            let steps = if let Some(first) = args.first() {
                eval_expr(first).as_f64() as i32
            } else {
                1
            };
            let mut shifted = arr.to_vec();
            if !shifted.is_empty() {
                let len = shifted.len() as i32;
                let k = ((steps % len) + len) % len;
                shifted.rotate_left(k as usize);
            }
            Some(RuntimeValue::Array(shifted))
        }
        "slice" => {
            let start = if let Some(first) = args.first() {
                eval_expr(first).as_f64() as usize
            } else {
                0
            };
            let end = if let Some(second) = args.get(1) {
                eval_expr(second).as_f64() as usize
            } else {
                arr.len()
            };
            Some(RuntimeValue::Array(half_open_slice(arr, start, end)))
        }
        "drunk" => {
            let step_size = args
                .first()
                .map_or(2, |first| eval_expr(first).as_f64().round().max(0.0) as i32);
            Some(RuntimeValue::Array(pattern_transforms::drunk_pattern(
                arr, step_size, "C3", "minor", rng,
            )))
        }
        "transpose" => {
            let semitones = if let Some(first) = args.first() {
                eval_expr(first).as_f64()
            } else {
                0.0
            };
            let transposed: Vec<RuntimeValue> = arr
                .iter()
                .map(|item| crate::evaluator::expressions::transpose_pattern_value(item, semitones))
                .collect();
            Some(RuntimeValue::Array(transposed))
        }
        "fast" => {
            let factor = args.first().map_or(2.0, |first| eval_expr(first).as_f64());
            if factor.is_finite() && factor > 0.0 {
                Some(RuntimeValue::Array(
                    pattern_transforms::scale_pattern_durations(arr, 1.0 / factor),
                ))
            } else {
                Some(RuntimeValue::Array(arr.to_vec()))
            }
        }
        "repeat" | "rep" | "times" => {
            let factor = if let Some(first) = args.first() {
                eval_expr(first).as_f64().max(1.0) as usize
            } else {
                2
            };
            let mut repeated = Vec::with_capacity(arr.len() * factor);
            for _ in 0..factor {
                repeated.extend_from_slice(arr);
            }
            Some(RuntimeValue::Array(repeated))
        }
        "slow" => {
            let factor = args.first().map_or(2.0, |first| eval_expr(first).as_f64());
            if factor.is_finite() && factor > 0.0 {
                Some(RuntimeValue::Array(
                    pattern_transforms::scale_pattern_durations(arr, factor),
                ))
            } else {
                Some(RuntimeValue::Array(arr.to_vec()))
            }
        }
        "shuffle" => {
            let mut shuffled = arr.to_vec();
            let n = shuffled.len();
            if n > 1 {
                for i in (1..n).rev() {
                    let j = rng.gen_range(0, i + 1);
                    shuffled.swap(i, j);
                }
            }
            Some(RuntimeValue::Array(shuffled))
        }
        "mutate" => {
            let prob = args
                .first()
                .map_or(0.3, |first| eval_expr(first).as_f64().clamp(0.0, 1.0));
            Some(RuntimeValue::Array(pattern_transforms::mutate_pattern(
                arr, prob, "C3", "minor", rng,
            )))
        }
        "take" => {
            // First `n` elements; negative `n` takes the last `|n|` (SPEC §0.5, `solo.take(8)`).
            let n = args
                .first()
                .map_or(arr.len() as f64, |e| eval_expr(e).as_f64()) as isize;
            let taken: Vec<RuntimeValue> = if n >= 0 {
                arr.iter().take(n as usize).cloned().collect()
            } else {
                let k = (-n) as usize;
                arr.iter()
                    .skip(arr.len().saturating_sub(k))
                    .cloned()
                    .collect()
            };
            Some(RuntimeValue::Array(taken))
        }
        "drop" => {
            // Drop the first `n` elements; negative `n` drops the last `|n|` (SPEC §0.5).
            let n = args.first().map_or(0.0, |e| eval_expr(e).as_f64()) as isize;
            let dropped: Vec<RuntimeValue> = if n >= 0 {
                arr.iter().skip(n as usize).cloned().collect()
            } else {
                let k = (-n) as usize;
                arr.iter()
                    .take(arr.len().saturating_sub(k))
                    .cloned()
                    .collect()
            };
            Some(RuntimeValue::Array(dropped))
        }
        "slice_range" => {
            // `[a..b]` sugar (SPEC §4): half-open range `arr[a..b]`.
            let start = args.first().map_or(0.0, |e| eval_expr(e).as_f64()).max(0.0) as usize;
            let end = args
                .get(1)
                .map_or(arr.len() as f64, |e| eval_expr(e).as_f64())
                .max(0.0) as usize;
            Some(RuntimeValue::Array(half_open_slice(arr, start, end)))
        }
        "append" => {
            // `a + b` / `a.append(b)` concatenation (SPEC §4).
            let mut out = arr.to_vec();
            if let Some(first) = args.first() {
                match eval_expr(first) {
                    RuntimeValue::Array(other) => out.extend(other),
                    other => out.push(other),
                }
            }
            Some(RuntimeValue::Array(out))
        }
        "speed" => {
            // `.speed(f)` time-scales a pattern by resampling indices (SPEC §0.5). `f < 1`
            // stretches (repeats), `f > 1` compresses (skips); content and tuning are unchanged.
            let factor = args.first().map_or(1.0, |e| eval_expr(e).as_f64());
            if factor <= 0.0 || arr.is_empty() {
                return Some(RuntimeValue::Array(arr.to_vec()));
            }
            let new_len = ((arr.len() as f64) / factor).round().max(1.0) as usize;
            let resampled: Vec<RuntimeValue> = (0..new_len)
                .map(|i| {
                    let idx = (((i as f64) * factor).floor() as usize).min(arr.len() - 1);
                    arr[idx].clone()
                })
                .collect();
            Some(RuntimeValue::Array(resampled))
        }
        "intervals" => {
            // Successive semitone differences between notes (SPEC §0.6 relative walk source).
            let midis: Vec<f64> = arr
                .iter()
                .map(|item| match item {
                    RuntimeValue::Number(n) => *n,
                    RuntimeValue::Str(s) => parse_note(s).map_or(0.0, |n| n.midi),
                    _ => 0.0,
                })
                .collect();
            let diffs: Vec<RuntimeValue> = midis
                .windows(2)
                .map(|w| RuntimeValue::Number(w[1] - w[0]))
                .collect();
            Some(RuntimeValue::Array(diffs))
        }
        METHOD_PALINDROME => {
            let mut pal = arr.to_vec();
            let mut rev = arr.to_vec();
            rev.reverse();
            pal.extend(rev);
            Some(RuntimeValue::Array(pal))
        }
        METHOD_LINGER => {
            let ratio = if let Some(first) = args.first() {
                eval_expr(first).as_f64().clamp(0.0625, 1.0)
            } else {
                0.25
            };
            let take_len = ((arr.len() as f64 * ratio).ceil() as usize).max(1);
            let slice = &arr[..take_len.min(arr.len())];
            let mut lingered = Vec::with_capacity(arr.len());
            while lingered.len() < arr.len() {
                let remaining = arr.len() - lingered.len();
                lingered.extend_from_slice(&slice[..remaining.min(slice.len())]);
            }
            Some(RuntimeValue::Array(lingered))
        }
        METHOD_JUX => {
            let mut juxed = Vec::with_capacity(arr.len() * 2);
            let mut transformed = arr.to_vec();
            let name_str = match args.first() {
                Some(Expression::Identifier { name, .. }) => Some(name.as_str()),
                Some(Expression::SymbolTag { tag, .. }) => Some(tag.trim_start_matches('#')),
                _ => None,
            };
            if let Some(name) = name_str {
                if let Some(RuntimeValue::Array(t_arr)) =
                    eval_array_transform(arr, name, &[], rng, eval_expr)
                {
                    transformed = t_arr;
                } else {
                    transformed.reverse();
                }
            } else {
                transformed.reverse();
            }
            for i in 0..arr.len() {
                juxed.push(arr[i].clone());
                if i < transformed.len() {
                    juxed.push(transformed[i].clone());
                }
            }
            Some(RuntimeValue::Array(juxed))
        }
        METHOD_RATCHET | METHOD_SOMETIMES | METHOD_OFTEN | METHOD_RARELY | METHOD_DEGRADE_BY
        | METHOD_DEGRADE | METHOD_INTERLEAVE | METHOD_MASK | METHOD_ALTERNATE | METHOD_CLAMP
        | METHOD_DROP_RESTS | METHOD_EVERY | METHOD_HUMANIZE | METHOD_RIFF | METHOD_PHRASE => {
            eval_array_transform_extended(arr, method, args, rng, eval_expr)
        }
        _ => None,
    }
}

/// Extended array transformations: ratchet, probabilistic, pattern-based.
#[must_use]
pub(crate) fn eval_array_transform_extended(
    arr: &[RuntimeValue],
    method: &str,
    args: &[Expression],
    rng: &mut Rng,
    eval_expr: &mut impl FnMut(&Expression) -> RuntimeValue,
) -> Option<RuntimeValue> {
    match method {
        METHOD_RATCHET => {
            let div = if let Some(first) = args.first() {
                eval_expr(first).as_f64().max(2.0) as usize
            } else {
                2
            };
            let mut ratcheted = Vec::new();
            for item in arr {
                for _ in 0..div {
                    ratcheted.push(item.clone());
                }
            }
            Some(RuntimeValue::Array(ratcheted))
        }
        METHOD_SOMETIMES | METHOD_OFTEN | METHOD_RARELY => {
            let default_prob = match method {
                METHOD_OFTEN => 0.75,
                METHOD_RARELY => 0.25,
                _ => 0.5,
            };
            let (prob, trans_arg) = if let Some(first) = args.first() {
                let first_val = eval_expr(first);
                match first_val {
                    RuntimeValue::Number(n) => (n.clamp(0.0, 1.0), args.get(1)),
                    _ => (default_prob, Some(first)),
                }
            } else {
                (default_prob, None)
            };

            if rng.gen_bool(prob) {
                if let Some(second) = trans_arg {
                    let trans = eval_expr(second);
                    match trans {
                        RuntimeValue::Number(shift) => {
                            let shifted: Vec<RuntimeValue> = arr
                                .iter()
                                .map(|item| match item {
                                    RuntimeValue::Number(n) => RuntimeValue::Number(*n + shift),
                                    RuntimeValue::Str(s) => parse_note(s)
                                        .map_or(RuntimeValue::Number(60.0 + shift), |n| {
                                            RuntimeValue::Number(n.midi + shift)
                                        }),
                                    other => other.clone(),
                                })
                                .collect();
                            return Some(RuntimeValue::Array(shifted));
                        }
                        RuntimeValue::Array(new_arr) => return Some(RuntimeValue::Array(new_arr)),
                        _ => {}
                    }
                }
                let mut rev = arr.to_vec();
                rev.reverse();
                Some(RuntimeValue::Array(rev))
            } else {
                Some(RuntimeValue::Array(arr.to_vec()))
            }
        }
        METHOD_DEGRADE_BY | METHOD_DEGRADE => {
            let prob = if let Some(first) = args.first() {
                eval_expr(first).as_f64().clamp(0.0, 1.0)
            } else {
                0.5
            };
            let degraded: Vec<RuntimeValue> = arr
                .iter()
                .map(|item| {
                    if rng.gen_bool(prob) {
                        RuntimeValue::Number(0.0)
                    } else {
                        item.clone()
                    }
                })
                .collect();
            Some(RuntimeValue::Array(degraded))
        }
        METHOD_INTERLEAVE => {
            if let Some(first) = args.first() {
                let other = eval_expr(first);
                if let RuntimeValue::Array(other_arr) = other {
                    let mut interleaved = Vec::new();
                    let max_len = arr.len().max(other_arr.len());
                    for i in 0..max_len {
                        if i < arr.len() {
                            interleaved.push(arr[i].clone());
                        }
                        if i < other_arr.len() {
                            interleaved.push(other_arr[i].clone());
                        }
                    }
                    return Some(RuntimeValue::Array(interleaved));
                }
            }
            Some(RuntimeValue::Array(arr.to_vec()))
        }
        METHOD_MASK => {
            if let Some(first) = args.first() {
                let mask_val = eval_expr(first);
                if let RuntimeValue::Array(mask_arr) = mask_val
                    && !mask_arr.is_empty()
                {
                    let masked: Vec<RuntimeValue> = arr
                        .iter()
                        .enumerate()
                        .map(|(i, item)| {
                            let m = mask_arr
                                .get(i % mask_arr.len())
                                .map_or(1.0, RuntimeValue::as_f64);
                            if m > 0.0 {
                                item.clone()
                            } else if let RuntimeValue::SliceTransform {
                                duration: Some(d), ..
                            } = item
                            {
                                let mut timing_params = HashMap::new();
                                timing_params
                                    .insert("duration".to_string(), RuntimeValue::Number(*d));
                                timing_params.insert(
                                    crate::parser::patterns::PARAM_STEP_SPAN.to_string(),
                                    RuntimeValue::Number(*d),
                                );
                                RuntimeValue::ParamLocked {
                                    base: alloc::boxed::Box::new(RuntimeValue::Str(
                                        "_".to_string(),
                                    )),
                                    params: timing_params,
                                }
                            } else {
                                pattern_transforms::make_rest_preserving_timing(item)
                            }
                        })
                        .collect();
                    return Some(RuntimeValue::Array(masked));
                }
            }
            Some(RuntimeValue::Array(arr.to_vec()))
        }
        METHOD_ALTERNATE => {
            if let Some(first) = args.first() {
                let alt_val = eval_expr(first);
                if let RuntimeValue::Array(alt_arr) = alt_val
                    && !alt_arr.is_empty()
                {
                    let alternated: Vec<RuntimeValue> = arr
                        .iter()
                        .enumerate()
                        .map(|(i, item)| {
                            let shift = alt_arr.get(i % alt_arr.len()).map_or(0.0, |v| v.as_f64());
                            match item {
                                RuntimeValue::Number(n) => RuntimeValue::Number(*n + shift),
                                RuntimeValue::Str(s) => parse_note(s)
                                    .map_or(RuntimeValue::Number(60.0 + shift), |n| {
                                        RuntimeValue::Number(n.midi + shift)
                                    }),
                                other => other.clone(),
                            }
                        })
                        .collect();
                    return Some(RuntimeValue::Array(alternated));
                }
            }
            Some(RuntimeValue::Array(arr.to_vec()))
        }
        METHOD_CLAMP => {
            let min = args.first().map_or(24.0, |e| eval_expr(e).as_f64());
            let max = args.get(1).map_or(96.0, |e| eval_expr(e).as_f64());
            let clamped: Vec<RuntimeValue> = arr
                .iter()
                .map(|item| {
                    let midi = match item {
                        RuntimeValue::Number(n) => *n,
                        RuntimeValue::Str(s) => parse_note(s).map_or(60.0, |n| n.midi),
                        _ => 60.0,
                    };
                    RuntimeValue::Number(midi.max(min).min(max))
                })
                .collect();
            Some(RuntimeValue::Array(clamped))
        }
        METHOD_DROP_RESTS => {
            let non_rests: Vec<RuntimeValue> = arr
                .iter()
                .filter(|item| item.as_f64() > 0.0)
                .cloned()
                .collect();
            Some(RuntimeValue::Array(non_rests))
        }
        METHOD_EVERY => {
            let n = args
                .first()
                .map_or(2, |e| eval_expr(e).as_f64().round().max(1.0) as usize)
                .max(1);
            let mut passes = Vec::with_capacity(arr.len() * n);
            for _ in 0..n.saturating_sub(1) {
                passes.extend_from_slice(arr);
            }
            if let Some(second) = args.get(1) {
                match eval_expr(second) {
                    RuntimeValue::Array(alt) => passes.extend(alt),
                    RuntimeValue::Number(shift) => {
                        for item in arr {
                            passes.push(crate::evaluator::expressions::transpose_pattern_value(
                                item, shift,
                            ));
                        }
                    }
                    other => passes.push(other),
                }
            } else {
                passes.extend_from_slice(arr);
            }
            Some(RuntimeValue::Array(passes))
        }
        METHOD_HUMANIZE => {
            let _timing = args.first().map_or(0.005, |e| eval_expr(e).as_f64());
            let vel = args.get(1).map_or(0.05, |e| eval_expr(e).as_f64());
            let humanized: Vec<RuntimeValue> = arr
                .iter()
                .map(|item| {
                    let delta = (rng.next_f64() - 0.5) * 2.0 * vel;
                    match item {
                        RuntimeValue::Number(n) => RuntimeValue::Number(*n + delta),
                        other => other.clone(),
                    }
                })
                .collect();
            Some(RuntimeValue::Array(humanized))
        }
        METHOD_RIFF | METHOD_PHRASE => Some(RuntimeValue::Array(arr.to_vec())),
        _ => None,
    }
}

/// Generates drunk random walk over scale notes.
#[must_use]
pub fn eval_drunk_walk(
    root: &str,
    scale: &str,
    start_val: f64,
    count: usize,
    step_size: i32,
    rng: &mut Rng,
) -> RuntimeValue {
    let scale_notes = get_scale_notes(root, scale, 2, 28);
    let mut current_idx = 0;
    let mut min_diff = 100_000.0_f64;
    for (idx, &m) in scale_notes.iter().enumerate() {
        let diff = (m - start_val).abs();
        if diff < min_diff {
            min_diff = diff;
            current_idx = idx;
        }
    }
    let mut result = Vec::new();
    for _ in 0..count {
        result.push(RuntimeValue::Number(scale_notes[current_idx]));
        let delta = (rng.gen_range(0, 3) as i32 - 1) * step_size;
        let next_idx =
            (current_idx as i32 + delta).clamp(0, (scale_notes.len() - 1) as i32) as usize;
        current_idx = next_idx;
    }
    RuntimeValue::Array(result)
}

/// Moves a MIDI pitch by `steps` diatonic scale degrees (SPEC §0.6 relative walk).
///
/// Snaps `base` to the nearest tone of `root`/`scale`, then indexes forward/backward by `steps`,
/// clamping to the generated range. Positive steps ascend, negative descend.
#[must_use]
pub fn step_by_scale_degrees(base: f64, steps: i32, root: &str, scale: &str) -> f64 {
    let scale_notes = get_scale_notes(root, scale, 0, 88);
    if scale_notes.is_empty() {
        return base + f64::from(steps);
    }
    let mut nearest_idx = 0;
    let mut min_diff = f64::MAX;
    for (idx, &m) in scale_notes.iter().enumerate() {
        let diff = (m - base).abs();
        if diff < min_diff {
            min_diff = diff;
            nearest_idx = idx;
        }
    }
    let target_idx = (nearest_idx as i32 + steps).clamp(0, (scale_notes.len() - 1) as i32) as usize;
    scale_notes[target_idx]
}

pub(crate) mod chord_and_arp_scheduler;
pub(crate) mod harmonizer;
pub(crate) mod humanizer;
pub(crate) mod melody_scheduler;
pub mod pattern_transforms;

pub(crate) use self::humanizer::{
    SWING_TRIPLET_RATIO, clamp_humanized_event_time, compute_groove_and_swing_at_offset,
    humanize_scheduled_events_with_floor,
};
pub use self::{
    chord_and_arp_scheduler::{schedule_arpeggiation, schedule_chords, schedule_euclidean},
    harmonizer::{
        harmonize_array, harmonize_pitch, harmonize_scheduled_events, interval_name_to_steps,
        parse_direction, parse_harmonize_intervals,
    },
    humanizer::{
        TrackGaussianRng, accent_scheduled_events, compress_dynamics_scheduled_events,
        humanize_array, humanize_scheduled_events, nudge_scheduled_events,
        ramp_velocity_scheduled_events, scale_velocity_scheduled_events, track_seed,
    },
    melody_scheduler::{
        eval_random_scale_notes, matches_step_condition, optimize_voice_leading, quantize_to_scale,
        resolve_degree_to_midi, schedule_melody,
    },
};
