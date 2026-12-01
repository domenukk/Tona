//! Chord-cluster, chord-symbol, parameter-locked, tuplet subdivision, leaf step, and glide
//! event scheduling helpers for [`Evaluator`].

use super::{
    DEFAULT_STEP_GATE, EVENT_NOTE_ON, Evaluator, HashMap, LEGATO_GATE, PARAM_DURATION_BEATS,
    PARAM_FROM, PARAM_NOTE, PARAM_TO, PARAM_VELOCITY, RuntimeValue, SLIDE_HANDOFF_FRACTION,
    SLIDE_PRIMARY_FRACTION, SLIDE_TAIL_FRACTION, SLIDE_TAIL_VELOCITY_SCALE, ScheduledEvent,
    StepTiming, ToString, glyph_velocity, parse_note,
};
use crate::{
    evaluator::{constants::locked_step_velocity, velocity_overshoot::clamp_note_velocity},
    types::constants::{
        EVENT_NOTE_GLIDE, PARAM_ATTACK, PARAM_BEND, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE,
        PARAM_FILTER_ENV_AMOUNT, PARAM_GLIDE, PARAM_PAN, PARAM_PITCH, PARAM_PRESSURE,
        PARAM_RELEASE, PARAM_RESONANCE, PARAM_SAMPLE_OFFSET, PARAM_SUSTAIN, PARAM_TIMBRE,
        PARAM_TONE,
    },
};

const STRUM_VEL_BASE: f64 = 0.88;
const STRUM_VEL_SLOPE: f64 = 0.03;
const STRUM_VEL_MAX_INDEX: f64 = 5.0;
const PROB_TIME_SEED_SCALE: f64 = 1_000.0;
const PROB_HASH_MULT: u64 = 6_364_136_223_846_793_005;
const PROB_HASH_ADD: u64 = 1_442_695_040_888_963_407;
const PROB_SEED_SALT: u64 = 0x9e37_79b9_7f4a_7c15;
const PROB_MIX_MULT_1: u64 = 0xbf58_476d_1ce4_e5b9;
const PROB_MIX_MULT_2: u64 = 0x94d0_49bb_1331_11eb;
const DEFAULT_PROB_SONG_SEED: u64 = 0;
const PARAM_PROB: &str = "prob";
const PARAM_PROBABILITY: &str = "probability";
const PARAM_CHANCE: &str = "chance";
const PARAM_VOICES: &str = "voices";
const MIN_POLYPHONIC_VOICES: f64 = 2.0;
const BAR_CHORD_DUR_EPSILON: f64 = 1.0e-6;
const MIN_SCALE_DEGREE_NUM: f64 = 1.0;
const MAX_SCALE_DEGREE_NUM: f64 = 11.0;
const SAMPLER_SLICE_BASE_MIDI: f64 = 36.0;
const AUDIBLE_MIDI_FLOOR: f64 = 12.0;
const SMALL_SEC_OFFSET_LIMIT: f64 = 0.1;
const GLIDE_DEFAULT_STEP_FRAC: f64 = 0.20;
const GLIDE_MAX_RAMP_BEATS: f64 = 0.25;

#[must_use]
fn merge_outer_and_inner_locks(
    outer: Option<&HashMap<alloc::string::String, RuntimeValue>>,
    inner: Option<&HashMap<alloc::string::String, RuntimeValue>>,
) -> HashMap<alloc::string::String, RuntimeValue> {
    let mut merged = HashMap::new();
    if let Some(out_map) = outer {
        for (k, v) in out_map {
            if !matches!(
                k.as_str(),
                "chord_cluster"
                    | "polyrhythm_layers"
                    | "step_span"
                    | "duration"
                    | "dur"
                    | "swing_override"
                    | "condition"
                    | "cond"
            ) {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    if let Some(in_map) = inner {
        for (k, v) in in_map {
            merged.insert(k.clone(), v.clone());
        }
    }
    merged
}

impl Evaluator {
    /// Normalizes a per-step parameter lock key and value to canonical engine names and units.
    #[must_use]
    pub(crate) fn normalize_param_lock_entry(
        k: &str,
        v: &RuntimeValue,
    ) -> (alloc::string::String, serde_json::Value) {
        let lower = k.trim().to_ascii_lowercase();
        let canonical = match lower.as_str() {
            "cutoff" | "cut" | "lpf" | "freq" | "frequency" => PARAM_CUTOFF,
            "res" | "resonance" | "q" => PARAM_RESONANCE,
            "drive" | "drv" | "dist" | "distortion" => PARAM_DRIVE,
            "decay" | "dec" => PARAM_DECAY,
            "attack" | "att" => PARAM_ATTACK,
            "sustain" | "sus" => PARAM_SUSTAIN,
            "release" | "rel" => PARAM_RELEASE,
            "pan" => PARAM_PAN,
            "timbre" | "morph" => PARAM_TIMBRE,
            "pressure" | "aftertouch" => PARAM_PRESSURE,
            "bend" | "pitch_bend" => PARAM_BEND,
            "slide" | "glide" | "portamento" => PARAM_GLIDE,
            "pitch" | "tune" => PARAM_PITCH,
            "tone" | "brightness" => PARAM_TONE,
            "sample_offset" | "start" | "offset_pos" => PARAM_SAMPLE_OFFSET,
            "filter_env" | "filter_env_amount" | "env_mod" => PARAM_FILTER_ENV_AMOUNT,
            _ => k,
        };
        let json_val = if matches!(lower.as_str(), "gain" | "vol" | "volume" | "level" | "amp")
            && let Some(db_val) = v.db_unit_value()
        {
            let lin = f64::from(crate::automation_shape::db_ramp_value_to_linear(
                db_val as f32,
            ));
            return (
                crate::types::constants::PARAM_GAIN.to_string(),
                serde_json::Value::from(lin),
            );
        } else if canonical == PARAM_CUTOFF {
            if let RuntimeValue::Str(s) = v
                && let Some(info) = parse_note(s.trim())
            {
                let hz = f64::from(audio_engine::fast_math::midi_note_to_freq(
                    info.midi.clamp(0.0, 127.0) as u8,
                ));
                serde_json::Value::from(hz)
            } else {
                v.to_json_val()
            }
        } else if canonical.eq_ignore_ascii_case("reverse") {
            match v {
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    let trimmed = s.trim();
                    if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
                        serde_json::Value::Bool(true)
                    } else if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
                        serde_json::Value::Bool(false)
                    } else {
                        v.to_json_val()
                    }
                }
                _ => v.to_json_val(),
            }
        } else {
            v.to_json_val()
        };
        (canonical.to_string(), json_val)
    }

    /// Returns `true` when `target_id` is a polyphonic instrument track (`voices >= 2`, or a
    /// polyphonic module without an explicit `voices: 1` override).
    #[must_use]
    fn is_polyphonic_chord_track(&self, target_id: &str) -> bool {
        let Some(cfg) = self.nodes.get(target_id) else {
            return false;
        };
        if let Some(voices) = cfg
            .params
            .get(PARAM_VOICES)
            .and_then(serde_json::Value::as_f64)
        {
            return voices >= MIN_POLYPHONIC_VOICES;
        }
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
        matches!(
            canonical.as_str(),
            "PolySynth"
                | "Piano"
                | "GrandPiano"
                | "AcousticPiano"
                | "ElectricPiano"
                | "Rhodes"
                | "Organ"
                | "Pad"
                | "Strings"
                | "FmSynth"
                | "Wavetable"
                | "ModalSynth"
                | "Brass"
                | "Pluck"
                | "Choir"
                | "Voice"
                | "Layer"
        )
    }

    /// Resolves chord-symbol steps (`Cm9`, `Fm9`, `Cm9^1`, `Abmaj7/C`, `C11`, `C13`, `Db9`,
    /// `C6/9`, `Cmaj`, `C2m7`, `C3maj7`, Roman numerals, or bar-held `Eb6`/`G7`/`Bb7` on
    /// polyphonic tracks) into MIDI note numbers.
    #[must_use]
    pub(crate) fn resolve_step_chord_midis(
        &self,
        target_id: &str,
        item: &RuntimeValue,
        p_locks: &HashMap<alloc::string::String, RuntimeValue>,
    ) -> Option<alloc::vec::Vec<f64>> {
        let (RuntimeValue::Str(s) | RuntimeValue::NodeRef(s)) = item else {
            return None;
        };
        let raw = s.trim();
        if raw.is_empty()
            || matches!(raw, "_" | "." | "~" | "-" | "1")
            || raw.eq_ignore_ascii_case("rest")
            || raw.eq_ignore_ascii_case("hit")
            || raw.eq_ignore_ascii_case("true")
            || glyph_velocity(raw).is_some()
        {
            return None;
        }
        if self.is_drum_target(target_id) || self.is_sampler_target(target_id) {
            return None;
        }
        let base_sym = raw.split('^').next().unwrap_or(raw);
        if !(crate::theory::is_chord_symbol(raw) || crate::theory::is_chord_symbol(base_sym)) {
            return None;
        }
        let is_unambiguous_chord = !crate::theory::is_valid_unquoted_note_ident(raw)
            || crate::theory::is_high_extension_chord_symbol(base_sym);
        let has_bar_chord_duration = !p_locks
            .contains_key(crate::parser::patterns::PARAM_STEP_SPAN)
            && p_locks
                .get("duration")
                .or_else(|| p_locks.get("dur"))
                .is_some_and(|v| v.as_f64() >= self.beats_per_bar - BAR_CHORD_DUR_EPSILON);
        let is_poly_bar_chord = has_bar_chord_duration && self.is_polyphonic_chord_track(target_id);
        if !(is_unambiguous_chord || is_poly_bar_chord) {
            return None;
        }
        let notes = crate::theory::resolve_chord_notes(raw, &self.root, &self.scale);
        (!notes.is_empty()).then_some(notes)
    }

    /// Schedules a simultaneous chord cluster `<C4 E4->G4>` in `.play` / `.step` without subdividing time.
    pub(crate) fn schedule_chord_cluster_step(
        &mut self,
        target_id: &str,
        sub_items: &[RuntimeValue],
        outer_locks: &HashMap<alloc::string::String, RuntimeValue>,
        timing: StepTiming,
    ) {
        let materialized_outer_locks;
        let outer_locks = if outer_locks.values().any(RuntimeValue::is_per_trigger_lock) {
            materialized_outer_locks =
                RuntimeValue::materialize_step_lock_map(outer_locks, &mut self.rng);
            &materialized_outer_locks
        } else {
            outer_locks
        };
        let strum_beats = outer_locks
            .get("strum")
            .or_else(|| outer_locks.get("spread"))
            .map_or(0.0, RuntimeValue::as_f64)
            .max(0.0);
        let strum_octaves = outer_locks
            .get("strum_octaves")
            .map_or(1_u8, |v| (v.as_f64().round() as i32).clamp(1, 3) as u8);
        let strum_dir = outer_locks
            .get("strum_direction")
            .map_or(audio_engine::modules::chordifier::StrumDirection::Up, |v| {
                super::super::chord_performance::parse_strum_direction(&v.as_str())
            });
        let voicing_opt = outer_locks.get("voicing").map(RuntimeValue::as_f64);
        let slop_beats = outer_locks
            .get("slop")
            .map_or(0.0, RuntimeValue::as_f64)
            .max(0.0);
        let transformed_items: Option<alloc::vec::Vec<RuntimeValue>> = if voicing_opt.is_some()
            || strum_octaves > 1
            || strum_dir != audio_engine::modules::chordifier::StrumDirection::Up
        {
            let mut ints: alloc::vec::Vec<i32> = sub_items
                .iter()
                .filter_map(|it| {
                    let mut cur = it;
                    while let RuntimeValue::ParamLocked { base, .. } = cur {
                        cur = base.as_ref();
                    }
                    match cur {
                        RuntimeValue::Number(n) if n.is_finite() => Some(n.round() as i32),
                        RuntimeValue::Str(s) => parse_note(s).map(|n| n.midi.round() as i32),
                        _ => None,
                    }
                })
                .collect();
            if ints.len() == sub_items.len() && !ints.is_empty() {
                if let Some(v) = voicing_opt {
                    audio_engine::modules::chordifier::apply_continuous_chord_voicing(
                        &mut ints,
                        v as f32,
                        audio_engine::modules::chordifier::DEFAULT_VOICING_OCTAVE_SPAN,
                    );
                }
                let mut exp = [0_i32; audio_engine::modules::chordifier::MAX_CHORD_NOTES];
                let exp_len = audio_engine::modules::chordifier::expand_multi_octave_notes(
                    &ints,
                    strum_octaves,
                    strum_dir,
                    &mut exp,
                );
                Some(
                    exp[..exp_len]
                        .iter()
                        .map(|&m| RuntimeValue::Number(f64::from(m)))
                        .collect(),
                )
            } else {
                None
            }
        } else {
            None
        };
        let active_items = transformed_items.as_deref().unwrap_or(sub_items);
        let mut slop_offsets = alloc::vec![0.0_f64; active_items.len()];
        let mut slop_vels = alloc::vec![1.0_f64; active_items.len()];
        if slop_beats > 0.0 && active_items.len() > 1 {
            let mut order: alloc::vec::Vec<usize> = (0..active_items.len()).collect();
            for i in (1..active_items.len()).rev() {
                let j = self.rng.gen_range(0, i + 1);
                order.swap(i, j);
            }
            for (pos, &idx) in order.iter().enumerate() {
                if pos > 0 {
                    slop_offsets[idx] = (self.rng.gen_range(1, 1001) as f64 / 1000.0) * slop_beats;
                }
                let rnd = (self.rng.gen_range(0, 201) as f64 / 100.0) - 1.0;
                slop_vels[idx] = 1.0 + rnd * 0.08;
            }
        }
        for (n_idx, sub_item) in active_items.iter().enumerate() {
            let mut note_timing = timing;
            if strum_beats > 0.0 {
                note_timing.base_offset += (n_idx as f64) * strum_beats;
                note_timing.velocity *=
                    STRUM_VEL_BASE + STRUM_VEL_SLOPE * (n_idx as f64).min(STRUM_VEL_MAX_INDEX);
            }
            if slop_beats > 0.0 {
                note_timing.base_offset += slop_offsets[n_idx];
                note_timing.velocity = clamp_note_velocity(note_timing.velocity * slop_vels[n_idx]);
            }
            let mut merged_locks = HashMap::new();
            for (k, v) in outer_locks {
                if !matches!(
                    k.as_str(),
                    "chord_cluster"
                        | "strum"
                        | "spread"
                        | "strum_octaves"
                        | "strum_direction"
                        | "voicing"
                        | "slop"
                ) {
                    merged_locks.insert(k.clone(), v.clone());
                }
            }
            let mut inner_locks = HashMap::new();
            let mut inner_base = sub_item;
            let mut inner_span_opt: Option<f64> = None;
            while let RuntimeValue::ParamLocked { base, params } = inner_base {
                for (k, v) in params {
                    if k == crate::parser::patterns::PARAM_STEP_SPAN {
                        let span_val = v.as_f64();
                        if span_val.is_finite() && span_val > 0.0 {
                            inner_span_opt.get_or_insert(span_val);
                        }
                    }
                    if !matches!(
                        k.as_str(),
                        "chord_cluster"
                            | "strum"
                            | "spread"
                            | "strum_octaves"
                            | "strum_direction"
                            | "voicing"
                            | "slop"
                    ) {
                        inner_locks.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                inner_base = base.as_ref();
            }
            for (k, v) in inner_locks {
                merged_locks.insert(k, v);
            }
            if let Some(inner_mult) = inner_span_opt {
                let outer_mult = outer_locks
                    .get(crate::parser::patterns::PARAM_STEP_SPAN)
                    .map(RuntimeValue::as_f64)
                    .filter(|m| m.is_finite() && *m > 0.0)
                    .unwrap_or(1.0);
                note_timing.step_dur = (note_timing.step_dur / outer_mult) * inner_mult;
            }
            self.schedule_param_locked_step(target_id, inner_base, &merged_locks, note_timing);
        }
    }

    fn compute_locked_step_event_time(
        &self,
        p_locks: &HashMap<alloc::string::String, RuntimeValue>,
        rep_offset: f64,
        base_offset: f64,
    ) -> f64 {
        let offset = if let Some(nudge) = p_locks.get("nudge") {
            nudge.as_f64()
        } else if let Some(off_val) = p_locks
            .get("offset")
            .or_else(|| p_locks.get("time"))
            .or_else(|| p_locks.get("arg0"))
        {
            let raw_off = off_val.as_f64();
            if raw_off.abs() < SMALL_SEC_OFFSET_LIMIT && raw_off != 0.0 {
                raw_off * (self.bpm / 60.0)
            } else {
                raw_off
            }
        } else {
            0.0
        };
        let raw_event_time = rep_offset + base_offset + offset;
        if offset < 0.0 {
            super::super::theory_melody::clamp_humanized_event_time(
                raw_event_time,
                self.current_loop_offset,
            )
        } else {
            raw_event_time.max(0.0)
        }
    }

    fn populate_locked_event_params(
        &self,
        target_id: &str,
        base: &RuntimeValue,
        p_locks: &HashMap<alloc::string::String, RuntimeValue>,
        p: &mut HashMap<alloc::string::String, serde_json::Value>,
    ) {
        if self.is_sampler_target(target_id) {
            match base {
                RuntimeValue::Number(n) if *n >= 0.0 => {
                    let slice_index = n.round().max(0.0) as usize;
                    p.insert("slice_index".to_string(), serde_json::json!(slice_index));
                }
                RuntimeValue::SliceTransform {
                    index,
                    pitch_shift,
                    reverse,
                    ..
                } => {
                    p.insert("slice_index".to_string(), serde_json::json!(*index));
                    p.insert("reverse".to_string(), serde_json::json!(*reverse));
                    if let Some(ps) = pitch_shift {
                        p.insert("pitch_shift".to_string(), serde_json::json!(*ps));
                    }
                }
                _ => {}
            }
        }
        for (k, v) in p_locks {
            if k == crate::evaluator::values::PARAM_DB_UNIT_TAG
                || super::super::theory_melody::pattern_transforms::is_internal_step_param_key(k)
            {
                continue;
            }
            let (norm_k, norm_v) = Self::normalize_param_lock_entry(k, v);
            let preserve_raw_key = norm_k != *k;
            p.insert(norm_k, norm_v);
            if preserve_raw_key {
                p.insert(k.clone(), v.to_json_val());
            }
        }
    }

    #[must_use]
    fn passes_step_probability_lock(
        &self,
        target_id: &str,
        p_locks: &HashMap<alloc::string::String, RuntimeValue>,
        rep_offset: f64,
        base_offset: f64,
    ) -> bool {
        let Some(prob_lock) = p_locks
            .get(PARAM_PROB)
            .or_else(|| p_locks.get(PARAM_PROBABILITY))
            .or_else(|| p_locks.get(PARAM_CHANCE))
        else {
            return true;
        };
        let p = prob_lock.as_f64().clamp(0.0, 1.0);
        if p <= 0.0 {
            return false;
        }
        if p >= 1.0 {
            return true;
        }
        let song_seed = match self.song_seed {
            Some(seed) => seed,
            None => DEFAULT_PROB_SONG_SEED,
        };
        let song_seed_mix = song_seed.wrapping_mul(PROB_SEED_SALT);
        let base_seed = ((rep_offset + base_offset) * PROB_TIME_SEED_SCALE) as u64
            ^ target_id.bytes().fold(0u64, |acc, b| {
                acc.wrapping_mul(31).wrapping_add(u64::from(b))
            })
            ^ song_seed_mix;
        let mut mixed = base_seed
            .wrapping_mul(PROB_HASH_MULT)
            .wrapping_add(PROB_HASH_ADD);
        mixed ^= mixed >> 30;
        mixed = mixed.wrapping_mul(PROB_MIX_MULT_1);
        mixed ^= mixed >> 27;
        mixed = mixed.wrapping_mul(PROB_MIX_MULT_2);
        mixed ^= mixed >> 31;
        let roll = ((mixed >> 32) as f64) / f64::from(u32::MAX);
        roll <= p
    }

    #[must_use]
    fn locked_step_gate_duration(
        p_locks: &HashMap<alloc::string::String, RuntimeValue>,
        step_dur: f64,
        has_slide: bool,
    ) -> f64 {
        if let Some(gate_lock) = p_locks.get("gate") {
            let base_dur = if p_locks.contains_key(crate::parser::patterns::PARAM_STEP_SPAN) {
                step_dur
            } else if let Some(dur_lock) = p_locks.get("duration").or_else(|| p_locks.get("dur")) {
                dur_lock.as_f64()
            } else {
                step_dur
            };
            base_dur * gate_lock.as_f64()
        } else if p_locks.contains_key(crate::parser::patterns::PARAM_STEP_SPAN) {
            step_dur
                * if has_slide {
                    LEGATO_GATE
                } else {
                    DEFAULT_STEP_GATE
                }
        } else if let Some(dur_lock) = p_locks.get("duration").or_else(|| p_locks.get("dur")) {
            dur_lock.as_f64()
        } else if has_slide {
            step_dur * LEGATO_GATE
        } else {
            step_dur * DEFAULT_STEP_GATE
        }
    }

    /// Schedules a param-locked step (note, glyph, or chord symbol with per-step parameter overrides).
    pub(crate) fn schedule_param_locked_step(
        &mut self,
        target_id: &str,
        base: &RuntimeValue,
        p_locks: &HashMap<alloc::string::String, RuntimeValue>,
        timing: StepTiming,
    ) {
        if let RuntimeValue::ParamLocked {
            base: inner_base,
            params: inner_params,
        } = base
        {
            let merged = merge_outer_and_inner_locks(Some(p_locks), Some(inner_params));
            self.schedule_param_locked_step(target_id, inner_base, &merged, timing);
            return;
        }
        if let RuntimeValue::Array(sub_items) = base
            && p_locks.contains_key("chord_cluster")
        {
            let materialized_cluster_locks;
            let cluster_locks = if p_locks.values().any(RuntimeValue::is_per_trigger_lock) {
                materialized_cluster_locks =
                    RuntimeValue::materialize_step_lock_map(p_locks, &mut self.rng);
                &materialized_cluster_locks
            } else {
                p_locks
            };
            self.schedule_chord_cluster_step(target_id, sub_items, cluster_locks, timing);
            return;
        }
        let materialized_locks;
        let p_locks = if p_locks.values().any(RuntimeValue::is_per_trigger_lock) {
            materialized_locks = RuntimeValue::materialize_step_lock_map(p_locks, &mut self.rng);
            &materialized_locks
        } else {
            p_locks
        };
        let StepTiming {
            velocity,
            step_dur,
            rep_offset,
            base_offset,
        } = timing;
        if !self.passes_step_probability_lock(target_id, p_locks, rep_offset, base_offset) {
            return;
        }
        if let Some(chord_notes) = self.resolve_step_chord_midis(target_id, base, p_locks) {
            let note_items: alloc::vec::Vec<RuntimeValue> =
                chord_notes.into_iter().map(RuntimeValue::Number).collect();
            self.schedule_chord_cluster_step(target_id, &note_items, p_locks, timing);
            return;
        }
        let is_direct_vel =
            p_locks.contains_key(super::super::theory_melody::pattern_transforms::PARAM_VEL_DIRECT);
        let locked_vel = p_locks
            .get("velocity")
            .or_else(|| p_locks.get("vel"))
            .or_else(|| p_locks.get("vol"))
            .map(|v_lock| {
                if is_direct_vel && !self.call_velocity_explicit {
                    v_lock.as_f64()
                } else {
                    locked_step_velocity(v_lock.as_f64(), velocity, self.call_velocity_explicit)
                }
            });
        let (active, midi, leaf_vel) = self.resolve_leaf_step(target_id, base, velocity);
        if !active {
            return;
        }
        let vel = locked_vel.unwrap_or(leaf_vel);
        let slide_target = Self::leaf_slide_target(base);
        let raw_gate_dur =
            Self::locked_step_gate_duration(p_locks, step_dur, slide_target.is_some());
        let event_time = self.compute_locked_step_event_time(p_locks, rep_offset, base_offset);
        let grid_end = rep_offset + base_offset + step_dur;
        let sec_end_opt = self
            .current_section_duration
            .map(|sec_dur| self.current_loop_offset + sec_dur);
        let base_gate_dur = if let Some(sec_end) = sec_end_opt
            && event_time > rep_offset + base_offset + 1.0e-9
            && raw_gate_dur <= step_dur + 1.0e-9
            && event_time < sec_end
            && event_time + raw_gate_dur > sec_end
        {
            (sec_end - event_time).max(1.0e-4)
        } else {
            raw_gate_dur
        };
        let mut p = HashMap::from([
            (PARAM_NOTE.to_string(), serde_json::json!(midi)),
            (
                PARAM_DURATION_BEATS.to_string(),
                serde_json::json!(base_gate_dur),
            ),
            (
                PARAM_VELOCITY.to_string(),
                serde_json::json!(clamp_note_velocity(vel)),
            ),
        ]);
        if let Some(target_midi) = slide_target {
            p.insert("slide".to_string(), serde_json::json!(true));
            p.insert("target_note".to_string(), serde_json::json!(target_midi));
        }
        self.populate_locked_event_params(target_id, base, p_locks, &mut p);
        if p.contains_key(crate::evaluator::constants::PARAM_DRIVE) {
            self.promote_target_chain_lowpass_for_drive_lock(target_id);
        }
        self.events.push(ScheduledEvent {
            time_in_beats: event_time,
            target_id: target_id.to_string(),
            event_type: EVENT_NOTE_ON.to_string(),
            params: p,
            source_spans: alloc::vec::Vec::new(),
        });
        self.current_loop_duration = self.current_loop_duration.max(grid_end);
        if let Some(target_midi) = slide_target {
            let custom_glide = p_locks
                .get("slide")
                .or_else(|| p_locks.get("glide"))
                .map(RuntimeValue::as_f64)
                .filter(|&g| g > 0.0 && g != 1.0);
            let glide_step_dur = custom_glide.unwrap_or(step_dur);
            self.push_glide_target(
                target_id,
                midi,
                target_midi,
                vel,
                glide_step_dur,
                event_time,
            );
        }
    }

    /// Resolves a leaf pattern step — a glyph (`X`/`x`/`o`), note name, or number — to
    /// `(active, midi, velocity)`.
    pub(crate) fn resolve_leaf_step(
        &self,
        target_id: &str,
        item: &RuntimeValue,
        velocity: f64,
    ) -> (bool, f64, f64) {
        match item {
            RuntimeValue::Number(n) => {
                if self.is_sampler_target(target_id) {
                    let slice_index = n.round().max(0.0) as usize;
                    (
                        *n >= 0.0 && !n.is_sign_negative(),
                        SAMPLER_SLICE_BASE_MIDI + slice_index as f64,
                        velocity,
                    )
                } else if !self.is_drum_target(target_id) && *n >= AUDIBLE_MIDI_FLOOR {
                    (true, *n, velocity)
                } else if !self.is_drum_target(target_id)
                    && (MIN_SCALE_DEGREE_NUM..=MAX_SCALE_DEGREE_NUM).contains(n)
                    && n.fract() == 0.0
                {
                    let deg_str = (*n as usize).to_string();
                    let midi = crate::evaluator::theory_melody::resolve_degree_to_midi(
                        &deg_str,
                        &self.root,
                        &self.scale,
                    )
                    .unwrap_or_else(|| self.resolve_target_default_midi(target_id));
                    (true, midi, velocity)
                } else {
                    let default_root = self.resolve_target_default_midi(target_id);
                    (*n > 0.0, default_root, velocity * (*n))
                }
            }
            RuntimeValue::SliceTransform {
                index,
                velocity: item_vel,
                ..
            } => {
                let note = if self.is_sampler_target(target_id) {
                    SAMPLER_SLICE_BASE_MIDI + *index as f64
                } else if !self.is_drum_target(target_id) && *index >= 1 {
                    crate::evaluator::theory_melody::resolve_degree_to_midi(
                        &index.to_string(),
                        &self.root,
                        &self.scale,
                    )
                    .unwrap_or(*index as f64)
                } else {
                    *index as f64
                };
                let eff_vel = item_vel.map_or(velocity, |v| velocity * v);
                (true, note, eff_vel)
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                let raw = s.trim();
                if raw.is_empty()
                    || matches!(raw, "_" | "." | "~" | "-")
                    || raw.eq_ignore_ascii_case("rest")
                {
                    (false, 0.0, 0.0)
                } else if let Some(factor) = glyph_velocity(raw) {
                    let default_root = self.resolve_target_default_midi(target_id);
                    (true, default_root, velocity * factor)
                } else if raw == "1"
                    || raw.eq_ignore_ascii_case("hit")
                    || raw.eq_ignore_ascii_case("true")
                {
                    let default_root = self.resolve_target_default_midi(target_id);
                    (true, default_root, velocity)
                } else if !raw.contains(crate::theory::PITCH_BEND_DOWN)
                    && let Some(n) = parse_note(raw)
                {
                    (true, n.midi, velocity)
                } else if let Some(midi) = crate::theory::drum_voice_note(raw)
                    && self.is_drum_target(target_id)
                {
                    (true, f64::from(midi), velocity)
                } else {
                    (false, 0.0, 0.0)
                }
            }
            _ => (false, 0.0, 0.0),
        }
    }

    /// Returns the pitch-glide target MIDI for a leaf step that carries a `->`/`~>`/`~` glide.
    pub(crate) fn leaf_slide_target(item: &RuntimeValue) -> Option<f64> {
        if let RuntimeValue::Str(s) = item {
            parse_note(s.trim()).and_then(|n| n.slide_target)
        } else {
            None
        }
    }

    /// Emits an `EVENT_NOTE_GLIDE` event for a `->` pitch glide without retriggering a second voice.
    pub(crate) fn push_glide_target(
        &mut self,
        target_id: &str,
        from_midi: f64,
        target_midi: f64,
        velocity: f64,
        step_dur: f64,
        note_start: f64,
    ) {
        let slide_time = note_start + step_dur * SLIDE_HANDOFF_FRACTION;
        let slide_dur = step_dur * (SLIDE_PRIMARY_FRACTION + SLIDE_TAIL_FRACTION) * 0.5;
        let node_glide_beats = self
            .nodes
            .get(target_id)
            .and_then(|n| n.params.get(PARAM_GLIDE))
            .and_then(serde_json::Value::as_f64)
            .filter(|&g| g > 0.0)
            .map(|g_secs| g_secs * (self.bpm / 60.0));
        let ramp_beats = node_glide_beats
            .unwrap_or_else(|| (step_dur * GLIDE_DEFAULT_STEP_FRAC).min(GLIDE_MAX_RAMP_BEATS));
        let params = HashMap::from([
            (PARAM_FROM.to_string(), serde_json::json!(from_midi)),
            ("from_note".to_string(), serde_json::json!(from_midi)),
            (PARAM_TO.to_string(), serde_json::json!(target_midi)),
            ("target_note".to_string(), serde_json::json!(target_midi)),
            (PARAM_NOTE.to_string(), serde_json::json!(target_midi)),
            (
                PARAM_DURATION_BEATS.to_string(),
                serde_json::json!(slide_dur),
            ),
            (
                PARAM_VELOCITY.to_string(),
                serde_json::json!(velocity * SLIDE_TAIL_VELOCITY_SCALE),
            ),
            (
                "glide_start_beat".to_string(),
                serde_json::json!(note_start),
            ),
            ("start_beat".to_string(), serde_json::json!(slide_time)),
            (
                "end_beat".to_string(),
                serde_json::json!(slide_time + ramp_beats),
            ),
        ]);
        self.events.push(ScheduledEvent {
            time_in_beats: slide_time,
            target_id: target_id.to_string(),
            event_type: EVENT_NOTE_GLIDE.to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        });
        self.current_loop_duration = self.current_loop_duration.max(slide_time + slide_dur);
    }

    /// Schedules a nested sub-group while propagating optional outer parameter locks onto leaves,
    /// weighting each element proportionally by [`crate::parser::patterns::runtime_step_length_spec`]
    /// and sustaining `last_event_range` across `~` / `~/N` ties.
    pub(crate) fn schedule_tuplet_subdivision_with_locks(
        &mut self,
        target_id: &str,
        sub_items: &[RuntimeValue],
        outer_locks: Option<&HashMap<alloc::string::String, RuntimeValue>>,
        timing: StepTiming,
        last_event_range: &mut Option<(usize, usize)>,
    ) {
        const MIN_SUB_WEIGHT: f64 = 1.0e-6;
        if sub_items.is_empty() {
            return;
        }
        let StepTiming {
            velocity,
            step_dur,
            rep_offset,
            base_offset,
        } = timing;
        let unit_grid = step_dur.max(MIN_SUB_WEIGHT);
        let scale_factor = self.current_time_scale.max(MIN_SUB_WEIGHT);
        let weights: alloc::vec::Vec<f64> = sub_items
            .iter()
            .map(|it| {
                crate::parser::patterns::runtime_step_length_spec(it)
                    .to_beats(unit_grid, scale_factor)
                    .max(MIN_SUB_WEIGHT)
            })
            .collect();
        let sum_w = weights.iter().sum::<f64>().max(MIN_SUB_WEIGHT);
        let mut sub_offset = 0.0_f64;

        for (sub_i, sub_item) in sub_items.iter().enumerate() {
            let sub_step_dur = (weights[sub_i] / sum_w) * step_dur;
            let cur_offset = sub_offset;
            sub_offset += sub_step_dur;

            let mut tie_inner = sub_item;
            while let RuntimeValue::ParamLocked { base, .. } = tie_inner {
                tie_inner = base.as_ref();
            }
            if let RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) = tie_inner
                && matches!(s.trim(), "~" | "-")
            {
                if let Some((start_idx, end_idx)) = *last_event_range {
                    for ev in &mut self.events[start_idx..end_idx] {
                        if ev.event_type == EVENT_NOTE_ON
                            && let Some(dur) = ev.params.get_mut(PARAM_DURATION_BEATS)
                        {
                            *dur =
                                serde_json::Value::from(dur.as_f64().unwrap_or(0.0) + sub_step_dur);
                        }
                    }
                }
                continue;
            }

            let sub_timing = StepTiming {
                velocity,
                step_dur: sub_step_dur,
                rep_offset,
                base_offset: base_offset + cur_offset,
            };
            self.schedule_single_tuplet_sub_item(
                target_id,
                sub_item,
                outer_locks,
                sub_timing,
                last_event_range,
            );
        }
    }

    fn schedule_single_tuplet_sub_item(
        &mut self,
        target_id: &str,
        sub_item: &RuntimeValue,
        outer_locks: Option<&HashMap<alloc::string::String, RuntimeValue>>,
        sub_timing: StepTiming,
        last_event_range: &mut Option<(usize, usize)>,
    ) {
        let sub_before = self.events.len();
        match sub_item {
            RuntimeValue::Array(inner) => {
                self.schedule_tuplet_subdivision_with_locks(
                    target_id,
                    inner,
                    outer_locks,
                    sub_timing,
                    last_event_range,
                );
                return;
            }
            RuntimeValue::ParamLocked { base, params }
                if matches!(&**base, RuntimeValue::Array(_))
                    && params.contains_key("chord_cluster") =>
            {
                if let RuntimeValue::Array(inner) = &**base {
                    let mut merged = merge_outer_and_inner_locks(outer_locks, Some(params));
                    merged.insert("chord_cluster".to_string(), RuntimeValue::Bool(true));
                    self.schedule_chord_cluster_step(target_id, inner, &merged, sub_timing);
                }
            }
            RuntimeValue::ParamLocked { base, params }
                if matches!(&**base, RuntimeValue::Array(_)) =>
            {
                if let RuntimeValue::Array(inner) = &**base {
                    let merged = merge_outer_and_inner_locks(outer_locks, Some(params));
                    let next_locks = (!merged.is_empty()).then_some(&merged);
                    if params.contains_key("polyrhythm_layers") {
                        for layer in inner {
                            if let RuntimeValue::Array(layer_steps) = layer {
                                let mut layer_tie = *last_event_range;
                                self.schedule_tuplet_subdivision_with_locks(
                                    target_id,
                                    layer_steps,
                                    next_locks,
                                    sub_timing,
                                    &mut layer_tie,
                                );
                            }
                        }
                    } else {
                        self.schedule_tuplet_subdivision_with_locks(
                            target_id,
                            inner,
                            next_locks,
                            sub_timing,
                            last_event_range,
                        );
                        return;
                    }
                }
            }
            RuntimeValue::ParamLocked { base, params } => {
                let merged = merge_outer_and_inner_locks(outer_locks, Some(params));
                self.schedule_param_locked_step(target_id, base, &merged, sub_timing);
            }
            _ => {
                let merged = merge_outer_and_inner_locks(outer_locks, None);
                if merged.is_empty() {
                    self.schedule_plain_step_item(
                        target_id,
                        sub_item,
                        sub_timing.velocity,
                        sub_timing.step_dur,
                        sub_timing.rep_offset,
                        sub_timing.base_offset,
                    );
                } else {
                    self.schedule_param_locked_step(target_id, sub_item, &merged, sub_timing);
                }
            }
        }
        *last_event_range =
            (self.events.len() > sub_before).then_some((sub_before, self.events.len()));
    }

    /// Fast parameter bundle describing a pre-resolved sequencing target node so repeated steps
    /// avoid redundant graph-walk queries (`M40.8`).
    pub(crate) fn schedule_plain_step_item_cached(
        &mut self,
        target_id: &str,
        item: &RuntimeValue,
        timing: StepTiming,
        is_sampler: bool,
        is_drum: bool,
        default_midi: f64,
    ) {
        let StepTiming {
            velocity,
            step_dur,
            rep_offset,
            base_offset,
        } = timing;
        let (midi, vel, slide_target) = match item {
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                let raw = s.trim();
                if raw.is_empty()
                    || matches!(raw, "_" | "." | "~" | "-")
                    || raw.eq_ignore_ascii_case("rest")
                {
                    return;
                } else if let Some(factor) = glyph_velocity(raw) {
                    (default_midi, velocity * factor, None)
                } else if raw == "1"
                    || raw.eq_ignore_ascii_case("hit")
                    || raw.eq_ignore_ascii_case("true")
                {
                    (default_midi, velocity, None)
                } else if !is_drum
                    && !is_sampler
                    && crate::theory::is_high_extension_chord_symbol(
                        raw.split('^').next().unwrap_or(raw),
                    )
                {
                    let chord_notes =
                        crate::theory::resolve_chord_notes(raw, &self.root, &self.scale);
                    if !chord_notes.is_empty() {
                        let note_items: alloc::vec::Vec<RuntimeValue> =
                            chord_notes.into_iter().map(RuntimeValue::Number).collect();
                        self.schedule_chord_cluster_step(
                            target_id,
                            &note_items,
                            &HashMap::new(),
                            timing,
                        );
                        return;
                    }
                    return;
                } else if !raw.contains(crate::theory::PITCH_BEND_DOWN)
                    && let Some(n) = parse_note(raw)
                {
                    let st = matches!(item, RuntimeValue::Str(_))
                        .then_some(n.slide_target)
                        .flatten();
                    (n.midi, velocity, st)
                } else {
                    if !is_drum && !is_sampler {
                        let base_sym = raw.split('^').next().unwrap_or(raw);
                        if crate::theory::is_chord_symbol(raw)
                            || crate::theory::is_chord_symbol(base_sym)
                        {
                            let chord_notes =
                                crate::theory::resolve_chord_notes(raw, &self.root, &self.scale);
                            if !chord_notes.is_empty() {
                                let note_items: alloc::vec::Vec<RuntimeValue> =
                                    chord_notes.into_iter().map(RuntimeValue::Number).collect();
                                self.schedule_chord_cluster_step(
                                    target_id,
                                    &note_items,
                                    &HashMap::new(),
                                    timing,
                                );
                                return;
                            }
                        }
                    }
                    if is_drum && let Some(dm) = crate::theory::drum_voice_note(raw) {
                        (f64::from(dm), velocity, None)
                    } else {
                        return;
                    }
                }
            }
            _ => {
                let (active, m, v) = self.resolve_leaf_step(target_id, item, velocity);
                if !active {
                    return;
                }
                (m, v, None)
            }
        };

        let event_time = rep_offset + base_offset;
        let note_dur = if slide_target.is_some() {
            step_dur * LEGATO_GATE
        } else {
            step_dur * DEFAULT_STEP_GATE
        };
        let cap = if slide_target.is_some() || is_sampler {
            6
        } else {
            3
        };
        let mut params = HashMap::with_capacity(cap);
        params.insert(PARAM_NOTE.to_string(), serde_json::Value::from(midi));
        params.insert(
            PARAM_DURATION_BEATS.to_string(),
            serde_json::Value::from(note_dur),
        );
        params.insert(
            PARAM_VELOCITY.to_string(),
            serde_json::Value::from(clamp_note_velocity(vel)),
        );
        if let Some(target_midi) = slide_target {
            params.insert("slide".to_string(), serde_json::Value::Bool(true));
            params.insert(
                "target_note".to_string(),
                serde_json::Value::from(target_midi),
            );
        }
        if is_sampler {
            match item {
                RuntimeValue::Number(n) if *n >= 0.0 => {
                    let slice_index = n.round().max(0.0) as usize;
                    params.insert(
                        "slice_index".to_string(),
                        serde_json::Value::from(slice_index),
                    );
                }
                RuntimeValue::SliceTransform {
                    index,
                    pitch_shift,
                    reverse,
                    ..
                } => {
                    params.insert("slice_index".to_string(), serde_json::Value::from(*index));
                    params.insert("reverse".to_string(), serde_json::Value::Bool(*reverse));
                    if let Some(ps) = pitch_shift {
                        params.insert("pitch_shift".to_string(), serde_json::Value::from(*ps));
                    }
                }
                _ => {}
            }
        }

        self.events.push(ScheduledEvent {
            time_in_beats: event_time,
            target_id: target_id.to_string(),
            event_type: EVENT_NOTE_ON.to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        });
        self.current_loop_duration = self.current_loop_duration.max(event_time + step_dur);
        if let Some(target_midi) = slide_target {
            self.push_glide_target(target_id, midi, target_midi, vel, step_dur, event_time);
        }
    }

    /// Schedules a plain step item (number, string note, chord symbol, or glyph).
    pub(crate) fn schedule_plain_step_item(
        &mut self,
        target_id: &str,
        item: &RuntimeValue,
        velocity: f64,
        step_dur: f64,
        rep_offset: f64,
        base_offset: f64,
    ) {
        let is_sampler = self.is_sampler_target(target_id);
        let is_drum = self.is_drum_target(target_id);
        let default_midi = if matches!(item, RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) if {
            let r = s.trim();
            glyph_velocity(r).is_some() || r == "1" || r.eq_ignore_ascii_case("hit") || r.eq_ignore_ascii_case("true")
        }) {
            self.resolve_target_default_midi(target_id)
        } else {
            60.0
        };
        self.schedule_plain_step_item_cached(
            target_id,
            item,
            StepTiming {
                velocity,
                step_dur,
                rep_offset,
                base_offset,
            },
            is_sampler,
            is_drum,
            default_midi,
        );
    }
}
