//! Authoritative timeline evaluation for `song { }` blocks (`SPEC.md` §13, `ML.10`).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

mod meter_lane;
/// Pre-partitioned section event buckets and per-track lookup indices.
pub mod section_buckets;

use crate::{
    ast::{
        MacroDef, SongAutomationLaneRow, SongAutomationValue, SongBlock, SongClipContent, SongRow,
        SongTimePos,
    },
    evaluator::{
        Environment, Evaluator, Expression, RuntimeValue,
        audio_tracks::{
            AudioClipDurationQuery, EqualPowerFadeDirection, clamp_overlapping_fades,
            is_equal_power_fade_curve, schedule_equal_power_gain_fade,
        },
        events_scheduling::{self, AutomationCurve},
        transitions,
    },
    types::{ScheduledEvent, SourceLocation, constants::CURVE_STEP},
};

/// Internal representation of an audio/video clip on a track's timeline during arrangement.
#[derive(Debug, Clone)]
pub struct TrackClip {
    pub(crate) track: String,
    pub(crate) name: Option<String>,
    pub(crate) start_beat: f64,
    pub(crate) end_beat: f64,
    pub(crate) content: SongClipContent,
    pub(crate) from_offset: f64,
    pub(crate) loop_dur: Option<f64>,
    pub(crate) gain_db: f64,
    pub(crate) fade_in: Option<(f64, Option<String>)>,
    pub(crate) fade_out: Option<(f64, Option<String>)>,
    pub(crate) is_muted: bool,
    pub(crate) is_rest: bool,
    pub(crate) warp: Option<String>,
    pub(crate) bpm: Option<f64>,
    pub(crate) pitch: Option<String>,
    pub(crate) is_reversed: bool,
    pub(crate) warp_markers: Option<String>,
    pub(crate) crossfade_curve: Option<String>,
}

impl TrackClip {
    #[must_use]
    const fn rest(track: String, start_beat: f64, end_beat: f64) -> Self {
        Self {
            track,
            name: None,
            start_beat,
            end_beat,
            content: SongClipContent::Rest,
            from_offset: 0.0,
            loop_dur: None,
            gain_db: 0.0,
            fade_in: None,
            fade_out: None,
            is_muted: false,
            is_rest: true,
            warp: None,
            bpm: None,
            pitch: None,
            is_reversed: false,
            warp_markers: None,
            crossfade_curve: None,
        }
    }

    #[must_use]
    pub(crate) const fn is_active_audio_clip(&self) -> bool {
        !self.is_rest && !self.is_muted && matches!(self.content, SongClipContent::AudioFile(_))
    }
}

pub use super::song_param_query::canonical_param_name;
use super::{
    song_overlap::apply_clip_overlay,
    song_param_query::{
        automation_value_to_f64_for_param, duration_to_beats, explicit_db_automation_value,
        has_pitch_offset_unit, map_curve_tag,
    },
};

impl Evaluator {
    /// Evaluates an arrangement `jump` or `seek` command.
    pub(crate) fn eval_builtin_jump(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let target_section = args
            .first()
            .or_else(|| named_args.and_then(|n| n.get("to").or_else(|| n.get("section"))))
            .map_or_else(
                || "next".to_string(),
                |e| self.eval_expression(e, env).as_str(),
            );
        let delay_beats = named_args
            .and_then(|n| {
                n.get("in")
                    .or_else(|| n.get("after"))
                    .or_else(|| n.get("delay"))
            })
            .or_else(|| args.get(1))
            .map_or(0.0, |e| self.eval_expression(e, env).as_f64());
        if let Some(trans_expr) =
            named_args.and_then(|n| n.get("transition").or_else(|| n.get("trans")))
        {
            let style = self.eval_expression(trans_expr, env).as_str();
            let dur = delay_beats.max(2.0);
            transitions::schedule_section_transition(
                &style,
                transitions::TransitionTiming {
                    transition_dur_beats: dur,
                    section_start_beat: self.current_loop_offset,
                    section_dur_beats: dur,
                },
                &mut self.nodes,
                &mut self.connections,
                &mut self.events,
                &mut self.current_loop_duration,
            );
        }
        RuntimeValue::Str(format!("jump_to:{target_section}:in:{delay_beats}"))
    }

    /// Resolves an automation target dotted path (e.g. `lead.delay.mix` or `bpm`)
    /// to `(node_id, param_name)`.
    #[must_use]
    pub(crate) fn resolve_automation_target_path(
        &self,
        target_path: &str,
        env: &Environment,
    ) -> (String, String) {
        if target_path.eq_ignore_ascii_case("bpm") {
            return (
                crate::evaluator::constants::NODE_MASTER.to_string(),
                "bpm".to_string(),
            );
        }
        if target_path.eq_ignore_ascii_case("meter") {
            return (
                crate::evaluator::constants::NODE_MASTER.to_string(),
                "meter".to_string(),
            );
        }
        let parts: Vec<&str> = target_path.split('.').collect();
        if parts.len() == 1 {
            return (parts[0].to_string(), "gain".to_string());
        }
        let param_name = parts[parts.len() - 1].to_string();
        let base_node_id = match env.get(parts[0]) {
            Some(RuntimeValue::NodeRef(id)) => id.clone(),
            _ => parts[0].to_string(),
        };
        let mut cur_node_id = if self.nodes.contains_key(&base_node_id) {
            crate::evaluator::routing_graph::find_chain_tail(
                &base_node_id,
                &self.nodes,
                &self.connections,
            )
        } else {
            base_node_id
        };
        if parts.len() == 3
            && self.find_device_in_chain(&cur_node_id, parts[1]).is_none()
            && crate::audio_engine_bridge::drum_params::is_known_drum_voice(parts[1])
        {
            let root_id = crate::evaluator::routing_graph::find_root_generator(
                &cur_node_id,
                &self.nodes,
                &self.connections,
            );
            let is_drum_root = self.nodes.get(&root_id).is_some_and(|n| {
                crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                    == crate::types::constants::MODULE_DRUM_MACHINE
            });
            let is_pending_macro_target = self
                .nodes
                .get(&cur_node_id)
                .is_none_or(|n| n.module_type == "MacroTarget");
            if is_drum_root || is_pending_macro_target {
                let target_node = if is_drum_root { root_id } else { cur_node_id };
                let raw_voice_param = format!("{}.{param_name}", parts[1]);
                let voice_param = canonical_param_name(&raw_voice_param).into_owned();
                return (target_node, voice_param);
            }
        }
        for stage_name in &parts[1..parts.len() - 1] {
            if let Some(stage_id) = self.find_device_in_chain(&cur_node_id, stage_name) {
                cur_node_id = stage_id;
            }
        }
        let resolved_node = if parts.len() > 2 {
            cur_node_id
        } else {
            let lookup_param = match param_name.to_ascii_lowercase().as_str() {
                "lpf" | "cut" => crate::types::constants::PARAM_CUTOFF,
                "res" => crate::types::constants::PARAM_RESONANCE,
                "drv" => crate::evaluator::constants::PARAM_DRIVE,
                _ => param_name.as_str(),
            };
            let cand = self.resolve_chain_param_node(&cur_node_id, lookup_param);
            self.resolve_sampler_or_drive_companion_target(&cur_node_id, &cand, lookup_param)
        };
        let normalized_param = if param_name.eq_ignore_ascii_case("drv") {
            crate::evaluator::constants::PARAM_DRIVE.to_string()
        } else {
            param_name
        };
        (resolved_node, normalized_param)
    }

    #[must_use]
    fn normalize_lane_point_value(
        &self,
        node_id: &str,
        param_name: &str,
        val: &SongAutomationValue,
    ) -> (f64, bool) {
        let raw_num = automation_value_to_f64_for_param(val, param_name);
        let Some(node) = self
            .nodes
            .get(node_id)
            .filter(|n| n.module_type != "MacroTarget")
        else {
            return (raw_num, false);
        };
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
        let expr_unit = if has_pitch_offset_unit(val) {
            Some("st".to_string())
        } else {
            val.unit.clone()
        };
        let synth_expr = Expression::NumberLiteral {
            value: raw_num,
            unit: expr_unit,
            loc: SourceLocation::default(),
        };
        let norm = self.normalize_drum_ramp_endpoint(
            node_id,
            &canonical,
            param_name,
            &synth_expr,
            raw_num,
        );
        let is_poly_st = canonical == crate::types::constants::MODULE_POLY_SYNTH
            && matches!(
                param_name.rsplit('.').next().unwrap_or(param_name),
                crate::types::constants::PARAM_PITCH | crate::types::constants::PARAM_TUNE
            )
            && crate::evaluator::positional_args::classify_drum_pitch_expr_unit(&synth_expr)
                == crate::evaluator::positional_args::DrumPitchExprUnit::Semitones;
        (norm, is_poly_st)
    }

    pub(super) fn schedule_lane_event_with_unit(
        &mut self,
        target_id: &str,
        param_name: &str,
        curve: AutomationCurve,
        beat: f64,
        unit_tag: Option<&str>,
    ) {
        events_scheduling::schedule_automation(
            target_id,
            param_name,
            curve,
            beat,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        if let Some(last_evt) = self.events.last_mut() {
            last_evt
                .params
                .insert("source".to_string(), serde_json::Value::from("lane"));
            if let Some(u) = unit_tag {
                last_evt
                    .params
                    .insert("unit".to_string(), serde_json::Value::from(u));
            }
        }
    }

    pub(super) fn schedule_lane_event(
        &mut self,
        target_id: &str,
        param_name: &str,
        curve: AutomationCurve,
        beat: f64,
    ) {
        self.schedule_lane_event_with_unit(target_id, param_name, curve, beat, None);
    }

    fn schedule_looped_clip_events(
        &mut self,
        clip: &TrackClip,
        evts: &[ScheduledEvent],
        source_track: &str,
        drum_midi: Option<f64>,
        orig_dur: f64,
        gain_lin: f64,
    ) {
        const MIN_CLIP_LOOP_LEN_BEATS: f64 = 0.25;
        let dur_beats = clip.end_beat - clip.start_beat;
        let source_len = orig_dur.max(MIN_CLIP_LOOP_LEN_BEATS);
        let loop_len = clip
            .loop_dur
            .unwrap_or(orig_dur)
            .max(MIN_CLIP_LOOP_LEN_BEATS);
        let loop_reps = ((dur_beats / loop_len).ceil() as usize).max(1);
        for rep_idx in 0..loop_reps {
            let loop_offset = rep_idx as f64 * loop_len;
            if loop_offset >= dur_beats {
                break;
            }
            for base_evt in evts {
                if !source_track.is_empty()
                    && !base_evt.target_id.eq_ignore_ascii_case(source_track)
                {
                    continue;
                }
                let base_t = base_evt.time_in_beats;
                let ev_time = if base_t < 0.0 {
                    if clip.from_offset.abs() <= 1.0e-9 {
                        let cand = loop_offset + base_t;
                        if rep_idx > 0 && cand < 0.0 {
                            continue;
                        }
                        cand
                    } else {
                        let wrapped_zero = (-clip.from_offset).rem_euclid(source_len);
                        if wrapped_zero >= loop_len - 1e-6 {
                            continue;
                        }
                        let nominal_zero_time = loop_offset + wrapped_zero;
                        if nominal_zero_time >= dur_beats - 1e-6 {
                            continue;
                        }
                        let cand = nominal_zero_time + base_t;
                        if cand < 0.0 {
                            continue;
                        }
                        cand
                    }
                } else {
                    let rel = if clip.from_offset.abs() <= 1.0e-9 {
                        base_t
                    } else {
                        (base_t - clip.from_offset).rem_euclid(source_len)
                    };
                    if rel >= loop_len - 1e-6 {
                        continue;
                    }
                    loop_offset + rel
                };
                if ev_time < -section_buckets::MAX_PICKUP_NUDGE_BEATS || ev_time >= dur_beats - 1e-6
                {
                    continue;
                }
                let sched_t = (clip.start_beat + ev_time).max(0.0);
                let max_evt_dur = (clip.end_beat - sched_t).max(0.0);
                if max_evt_dur <= 1e-6 {
                    continue;
                }
                let mut evt = base_evt.clone();
                evt.target_id.clone_from(&clip.track);
                if let Some(midi_val) = drum_midi
                    && evt.event_type == crate::types::constants::EVENT_NOTE_ON
                {
                    evt.params.insert(
                        crate::types::constants::PARAM_NOTE.to_string(),
                        serde_json::Value::from(midi_val),
                    );
                }
                evt.time_in_beats = sched_t;
                if evt.event_type == crate::types::constants::EVENT_AUTOMATE {
                    const RAMP_TRUNC_EPS: f64 = 1.0e-6;
                    let orig_s = base_evt
                        .params
                        .get("start_beat")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    let orig_e = base_evt
                        .params
                        .get("end_beat")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(orig_s);
                    let orig_span = (orig_e - orig_s).max(0.0);
                    let clamped_end = (sched_t + orig_span).min(clip.start_beat + dur_beats);
                    let clamped_span = (clamped_end - sched_t).max(0.0);
                    if orig_span > RAMP_TRUNC_EPS
                        && clamped_span < orig_span - RAMP_TRUNC_EPS
                        && let Some(seg) =
                            crate::automation_shape::AutomationSegment::from_event(base_evt)
                    {
                        let orig_to = base_evt
                            .params
                            .get(crate::automation_shape::PARAM_ORIG_TO)
                            .and_then(serde_json::Value::as_f64)
                            .unwrap_or_else(|| f64::from(seg.to));
                        let orig_full_span = base_evt
                            .params
                            .get(crate::automation_shape::PARAM_ORIG_END_BEAT)
                            .and_then(serde_json::Value::as_f64)
                            .map_or(orig_span, |oe| (oe - orig_s).max(orig_span));
                        let is_db_unit = base_evt
                            .params
                            .get("unit")
                            .and_then(serde_json::Value::as_str)
                            == Some("db");
                        let trunc_progress = crate::automation_shape::span_progress(
                            0.0,
                            orig_full_span,
                            clamped_span,
                        );
                        let interp_to = if is_db_unit {
                            f64::from(seg.shape.db_value_at(
                                seg.from,
                                orig_to as f32,
                                trunc_progress,
                            ))
                        } else {
                            f64::from(seg.shape.value_at_with_log_hz(
                                seg.from,
                                orig_to as f32,
                                trunc_progress,
                                &seg.parameter,
                                seg.is_log_hz(),
                            ))
                        };
                        evt.params.insert(
                            crate::automation_shape::PARAM_ORIG_TO.to_string(),
                            serde_json::Value::from(orig_to),
                        );
                        evt.params.insert(
                            crate::automation_shape::PARAM_ORIG_END_BEAT.to_string(),
                            serde_json::Value::from(sched_t + orig_full_span),
                        );
                        evt.params.insert(
                            crate::types::constants::PARAM_TO.to_string(),
                            serde_json::Value::from(interp_to),
                        );
                    }
                    for dur_key in [crate::types::constants::PARAM_DURATION_BEATS, "duration"] {
                        if evt.params.contains_key(dur_key) {
                            evt.params
                                .insert(dur_key.to_string(), serde_json::Value::from(clamped_span));
                        }
                    }
                    evt.params
                        .insert("start_beat".to_string(), serde_json::Value::from(sched_t));
                    evt.params
                        .insert("end_beat".to_string(), serde_json::Value::from(clamped_end));
                    evt.params
                        .insert("source".to_string(), serde_json::Value::from("section"));
                } else {
                    for dur_key in [crate::types::constants::PARAM_DURATION_BEATS, "duration"] {
                        if let Some(d_slot) = evt.params.get_mut(dur_key)
                            && let Some(d) = d_slot.as_f64()
                            && d > max_evt_dur
                        {
                            *d_slot = serde_json::Value::from(max_evt_dur);
                        }
                    }
                }
                if clip.gain_db.abs() > 1e-4
                    && let Some(vel) = evt.params.get_mut("velocity")
                    && let Some(v_num) = vel.as_f64()
                {
                    *vel = serde_json::Value::from(v_num * gain_lin);
                }
                self.events.push(evt);
            }
        }
    }

    /// Resolves a `#section` tag to its canonical lowercased section key, checking `env` bindings
    /// and symbol aliases when `raw` was imported from a `module` via `use`.
    #[must_use]
    pub(crate) fn resolve_imported_section_key<F>(
        raw: &str,
        mut is_known_lower: F,
        env: &Environment,
    ) -> String
    where
        F: FnMut(&str) -> bool,
    {
        let trimmed = raw.trim().trim_start_matches(['#', ':']);
        let clean = trimmed.to_ascii_lowercase();
        if clean.is_empty() || is_known_lower(&clean) {
            return clean;
        }
        for key in [trimmed, clean.as_str(), env.resolve_symbol(trimmed)] {
            if let Some(RuntimeValue::Str(mapped)) =
                env.get(key).or_else(|| env.get_case_insensitive(key))
            {
                let cand = mapped.trim_start_matches(['#', ':']).to_ascii_lowercase();
                if is_known_lower(&cand) {
                    return cand;
                }
            }
            let sym_lower = env.resolve_symbol(key).to_ascii_lowercase();
            if is_known_lower(&sym_lower) {
                return sym_lower;
            }
        }
        if trimmed.contains('.') {
            let mut cur_env: Option<&Environment> = Some(env);
            let mut parts = trimmed.split('.').peekable();
            while let (Some(part), Some(scope)) = (parts.next(), cur_env) {
                if parts.peek().is_none() {
                    if let Some(RuntimeValue::Str(mapped)) =
                        scope.get(part).or_else(|| scope.get_case_insensitive(part))
                    {
                        let cand = mapped.trim_start_matches(['#', ':']).to_ascii_lowercase();
                        if is_known_lower(&cand) {
                            return cand;
                        }
                    }
                    break;
                }
                cur_env = match scope.get(part).or_else(|| scope.get_case_insensitive(part)) {
                    Some(RuntimeValue::Module(sub)) => Some(sub.as_ref()),
                    _ => None,
                };
            }
        }
        clean
    }

    /// Resolves a `song {}` track identifier to its root generator node ID when imported via `use`.
    #[must_use]
    pub(crate) fn resolve_imported_song_track(&self, raw_track: &str, env: &Environment) -> String {
        if self.nodes.contains_key(raw_track) {
            return raw_track.to_string();
        }
        if let Some(RuntimeValue::NodeRef(id)) = env
            .get(raw_track)
            .or_else(|| env.get_case_insensitive(raw_track))
        {
            return crate::evaluator::routing_graph::find_root_generator(
                id,
                &self.nodes,
                &self.connections,
            );
        }
        raw_track.to_string()
    }

    /// Evaluates the authoritative `song { }` timeline block (`SPEC.md` §13, `ML.10`).
    pub(crate) fn eval_song_block(&mut self, song: &SongBlock, env: &mut Environment) {
        let bpb = if self.beats_per_bar <= 0.0 {
            4.0
        } else {
            self.beats_per_bar
        };
        let meter_map = meter_lane::SongMeterMap::from_song(song, bpb);

        // 1. Partition initial events into per-section buckets and top-level events in one pass
        //    (or borrow the zero-clone `Arc<PrePartitionedSongSections>` from `PreSongCoreSnapshot`).
        let shared_pre = self.cached_pre_partitioned_sections.take();
        let (mut owned_base_events, owned_by_track, top_level_events) =
            if let Some(ref arc_pre) = shared_pre {
                self.events.clear();
                (
                    HashMap::new(),
                    HashMap::new(),
                    arc_pre.top_level_events.clone(),
                )
            } else {
                section_buckets::partition_recorded_section_events(
                    &self.recorded_sections,
                    core::mem::take(&mut self.events),
                )
            };
        let base_section_by_track: &HashMap<String, section_buckets::SectionTrackIndex> =
            shared_pre
                .as_deref()
                .map_or(&owned_by_track, |p| &p.by_section_track);

        // 2. Walk section rows in order (or fall back to recorded sections when `song {}` has 0 placements)
        let mut cursor_beat = 0.0_f64;
        let mut prev_sec_dur_known = false;
        let mut clips_by_track: alloc::collections::BTreeMap<String, Vec<TrackClip>> =
            alloc::collections::BTreeMap::new();
        let mut new_sections: HashMap<String, (f64, f64)> = HashMap::new();
        let mut section_morphs: Vec<(f64, f64, String, f64)> = Vec::new();

        if !section_buckets::song_has_timeline_placements(song) {
            section_buckets::populate_unscheduled_song_section_fallback(
                &self.recorded_sections,
                base_section_by_track,
                &mut clips_by_track,
                &mut new_sections,
                &mut cursor_beat,
            );
        }

        for row in &song.rows {
            if let SongRow::Section(sec) = row {
                let start_beat = sec
                    .pos
                    .as_ref()
                    .map_or(cursor_beat, |p| meter_map.pos_to_beats(p));
                let sec_bpb = meter_map.bpb_at_beat(start_beat);
                if sec.pos.is_some()
                    && sec.morph.is_none()
                    && prev_sec_dur_known
                    && start_beat < cursor_beat - 1e-6
                {
                    self.diagnostics.push(crate::types::Diagnostic::new(
                        format!(
                            "Overlapping section row '{}' at beat {start_beat:.1} starts before previous section row ends at beat {cursor_beat:.1} (SPEC §13.1)",
                            sec.section_name
                        ),
                        sec.loc.line,
                        sec.loc.column,
                        crate::types::constants::SEVERITY_ERROR,
                    ));
                }
                let base_ev_map = shared_pre
                    .as_deref()
                    .map_or(&owned_base_events, |p| &p.base_section_events);
                let clean_name = Self::resolve_imported_section_key(
                    &sec.section_name,
                    |k| base_ev_map.contains_key(k),
                    env,
                );
                prev_sec_dur_known = sec.dur.is_some() || base_ev_map.contains_key(&clean_name);
                let recorded_dur_opt = base_ev_map.get(&clean_name).map(|&(d, _)| d);
                let orig_sec_bpb = self
                    .lookup_section_beats_per_bar(&clean_name)
                    .unwrap_or(bpb)
                    .max(0.25);
                let base_dur = sec
                    .dur
                    .as_ref()
                    .map(|d| meter_map.duration_at_beat(d, start_beat, self.bpm))
                    .or_else(|| {
                        recorded_dur_opt.map(|rec_beats| {
                            if meter_map.has_meter_lane() {
                                meter_map
                                    .bars_duration_at_beat(rec_beats / orig_sec_bpb, start_beat)
                            } else {
                                rec_beats
                            }
                        })
                    })
                    .unwrap_or(4.0 * sec_bpb);
                let repeats = sec.repeats.max(1) as usize;
                if let Some(ref morph_dur) = sec.morph {
                    let m_beats = duration_to_beats(morph_dur, sec_bpb, self.bpm).min(base_dur);
                    let m_start = if sec.pos.is_some() && start_beat < cursor_beat - 1e-6 {
                        start_beat
                    } else {
                        (start_beat - m_beats).max(0.0)
                    };
                    if m_beats > 1e-6 && start_beat > 1e-6 {
                        section_morphs.push((m_start, m_beats, clean_name.clone(), start_beat));
                    }
                }
                let (mut sec_from, mut sec_loop, mut sec_gain) = (0.0, None, 0.0);
                let (mut sec_fade_in, mut sec_fade_out, mut sec_muted) = (None, None, false);
                for p in &sec.props {
                    match &p.prop {
                        crate::ast::SongClipProp::From(d) => {
                            sec_from = duration_to_beats(d, sec_bpb, self.bpm);
                        }
                        crate::ast::SongClipProp::Loop(d) => {
                            sec_loop = Some(duration_to_beats(d, sec_bpb, self.bpm));
                        }
                        crate::ast::SongClipProp::GainDb(g) => sec_gain = *g,
                        crate::ast::SongClipProp::FadeIn { dur, curve } => {
                            sec_fade_in =
                                Some((duration_to_beats(dur, sec_bpb, self.bpm), curve.clone()));
                        }
                        crate::ast::SongClipProp::FadeOut { dur, curve } => {
                            sec_fade_out =
                                Some((duration_to_beats(dur, sec_bpb, self.bpm), curve.clone()));
                        }
                        crate::ast::SongClipProp::Mute => sec_muted = true,
                        _ => {}
                    }
                }

                let mut rep_cursor = start_beat;
                for _ in 0..repeats {
                    let rep_start = rep_cursor;
                    let rep_dur = if meter_map.has_meter_lane() {
                        if let Some(d) = sec.dur.as_ref() {
                            meter_map.duration_at_beat(d, rep_start, self.bpm)
                        } else if let Some(rec_beats) = recorded_dur_opt {
                            meter_map.bars_duration_at_beat(rec_beats / orig_sec_bpb, rep_start)
                        } else {
                            4.0 * meter_map.bpb_at_beat(rep_start)
                        }
                    } else {
                        base_dur
                    };
                    let rep_end = rep_start + rep_dur;
                    if let Some(sec_idx) = base_section_by_track.get(&clean_name) {
                        for trk_id in &sec_idx.tracks {
                            clips_by_track
                                .entry(trk_id.clone())
                                .or_default()
                                .push(TrackClip {
                                    track: trk_id.clone(),
                                    name: None,
                                    start_beat: rep_start,
                                    end_beat: rep_end,
                                    content: SongClipContent::SectionRef(clean_name.clone()),
                                    from_offset: sec_from,
                                    loop_dur: sec_loop,
                                    gain_db: sec_gain,
                                    fade_in: sec_fade_in.clone(),
                                    fade_out: sec_fade_out.clone(),
                                    is_muted: sec_muted,
                                    is_rest: false,
                                    warp: None,
                                    bpm: None,
                                    pitch: None,
                                    is_reversed: false,
                                    warp_markers: None,
                                    crossfade_curve: None,
                                });
                        }
                    }
                    rep_cursor = rep_end;
                }

                cursor_beat = rep_cursor;
                new_sections.insert(clean_name, (start_beat, rep_cursor - start_beat));
            } else if let SongRow::Loop(loop_row) = row {
                let start_b = meter_map.pos_to_beats(&loop_row.start).max(0.0);
                let loop_bpb = meter_map.bpb_at_beat(start_b);
                let end_b = meter_map
                    .pos_to_beats(&loop_row.end)
                    .max(start_b + loop_bpb);
                self.loop_region_beats = Some((start_b, end_b));
                self.loop_enabled = loop_row.enabled;
            } else if let SongRow::Marker(marker_row) = row {
                let beat = meter_map.pos_to_beats(&marker_row.pos).max(0.0);
                self.markers.push((beat, marker_row.label.clone()));
                if matches!(
                    marker_row.label.to_ascii_lowercase().as_str(),
                    "entry" | "start"
                ) {
                    self.entry_beat = beat;
                }
            }
        }

        // 3. Overlay track rows and rest rows using precedence rules (SPEC.md §13.2)
        let mut explicit_track_spans: HashMap<String, Vec<(f64, f64)>> = HashMap::new();
        for row in &song.rows {
            match row {
                SongRow::Track(trk) => {
                    let track = self.resolve_imported_song_track(&trk.track, env);
                    let start_beat = meter_map.pos_to_beats(&trk.pos);
                    let row_bpb = meter_map.bpb_at_beat(start_beat);
                    let dur_beats = if let Some(d) = trk.dur() {
                        meter_map.duration_at_beat(d, start_beat, self.bpm)
                    } else if let SongClipContent::SectionRef(ref sname) = trk.content {
                        let base_ev_map = shared_pre
                            .as_deref()
                            .map_or(&owned_base_events, |p| &p.base_section_events);
                        let clean_s = Self::resolve_imported_section_key(
                            sname,
                            |k| base_ev_map.contains_key(k),
                            env,
                        );
                        base_ev_map.get(&clean_s).map_or(4.0 * row_bpb, |(d, _)| *d)
                    } else if let SongClipContent::PatternOrFn(ref ident) = trk.content {
                        self.resolve_song_pattern_natural_beats(&track, ident, row_bpb, env)
                            .map_or(4.0 * row_bpb, |d| d.max(row_bpb))
                    } else if let SongClipContent::AudioFile(ref file_path) = trk.content {
                        self.resolve_audio_clip_natural_beats(&AudioClipDurationQuery {
                            track: &track,
                            file_path,
                            from_offset_beats: trk
                                .from_offset()
                                .map_or(0.0, |f| duration_to_beats(f, row_bpb, self.bpm)),
                            clip_warp: trk.warp(),
                            clip_bpm: trk.bpm(),
                            bpb: row_bpb,
                            env: Some(env),
                        })
                    } else {
                        4.0 * row_bpb
                    };
                    let end_beat = start_beat + dur_beats;
                    let is_video_row = matches!(trk.content, SongClipContent::SceneTag(_))
                        || self.nodes.get(&track).is_some_and(|n| {
                            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                                == audio_engine::modules::names::MODULE_VIDEO_OUT
                        });
                    let is_audio_crossfade_capable =
                        matches!(trk.content, SongClipContent::AudioFile(_))
                            && !trk.is_muted()
                            && self.nodes.get(&track).is_some_and(|n| {
                                crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                                    == crate::types::constants::MODULE_SAMPLER
                            });
                    if (!is_video_row || trk.dur().is_some()) && !is_audio_crossfade_capable {
                        let spans = explicit_track_spans.entry(track.clone()).or_default();
                        if let Some(&(ps, pe)) = spans
                            .iter()
                            .find(|&&(ps, pe)| start_beat < pe - 1e-6 && end_beat > ps + 1e-6)
                        {
                            self.diagnostics.push(crate::types::Diagnostic::new(
                                format!(
                                    "Overlapping track rows on '{}': [{start_beat:.1}, {end_beat:.1}) overlaps earlier track row [{ps:.1}, {pe:.1}) (SPEC §13.2)",
                                    trk.track
                                ),
                                trk.loc.line,
                                trk.loc.column,
                                crate::types::constants::SEVERITY_ERROR,
                            ));
                        }
                        spans.push((start_beat, end_beat));
                    }
                    let mut clip_warp_markers: Option<String> = None;
                    let mut clip_xfade_curve: Option<String> = None;
                    for entry in &trk.props {
                        if let crate::ast::SongClipProp::Custom { key, val } = &entry.prop {
                            if key.eq_ignore_ascii_case("warp_markers")
                                || key.eq_ignore_ascii_case("markers")
                            {
                                clip_warp_markers = Some(val.clone());
                            } else if key.eq_ignore_ascii_case("crossfade")
                                || key.eq_ignore_ascii_case("xfade")
                            {
                                clip_xfade_curve = Some(val.clone());
                            }
                        }
                    }
                    let clip = TrackClip {
                        track: track.clone(),
                        name: trk.name().map(ToString::to_string),
                        start_beat,
                        end_beat,
                        content: trk.content.clone(),
                        from_offset: trk
                            .from_offset()
                            .map_or(0.0, |f| duration_to_beats(f, bpb, self.bpm)),
                        loop_dur: trk.loop_dur().map(|l| duration_to_beats(l, bpb, self.bpm)),
                        gain_db: trk.gain_db().unwrap_or(0.0),
                        fade_in: trk.fade_in().map(|(d, c)| {
                            (
                                duration_to_beats(d, bpb, self.bpm),
                                c.map(ToString::to_string),
                            )
                        }),
                        fade_out: trk.fade_out().map(|(d, c)| {
                            (
                                duration_to_beats(d, bpb, self.bpm),
                                c.map(ToString::to_string),
                            )
                        }),
                        is_muted: trk.is_muted(),
                        is_rest: matches!(trk.content, SongClipContent::Rest),
                        warp: trk.warp().map(ToString::to_string),
                        bpm: trk.bpm(),
                        pitch: trk.pitch().map(ToString::to_string),
                        is_reversed: trk.is_reversed(),
                        warp_markers: clip_warp_markers,
                        crossfade_curve: clip_xfade_curve,
                    };
                    apply_clip_overlay(clips_by_track.entry(track).or_default(), clip);
                }
                SongRow::Rest(rst) => {
                    let track = self.resolve_imported_song_track(&rst.track, env);
                    let start_beat = meter_map.pos_to_beats(&rst.pos);
                    let rest_bpb = meter_map.bpb_at_beat(start_beat);
                    let dur_beats = if let Some(d) = &rst.dur {
                        meter_map.duration_at_beat(d, start_beat, self.bpm)
                    } else if let Some(c) = clips_by_track.get(&track).and_then(|ex| {
                        ex.iter().find(|c| {
                            start_beat >= c.start_beat - 1e-6 && start_beat < c.end_beat - 1e-6
                        })
                    }) {
                        c.end_beat - start_beat
                    } else {
                        4.0 * rest_bpb
                    };
                    let clip = TrackClip::rest(track.clone(), start_beat, start_beat + dur_beats);
                    apply_clip_overlay(clips_by_track.entry(track).or_default(), clip);
                }
                _ => {}
            }
        }

        // 4. Schedule authoritative audio events and envelopes from the resolved clips
        let clip_use_summary = if shared_pre.is_none() {
            Some(section_buckets::count_section_clip_uses(
                &clips_by_track,
                &owned_base_events,
                !section_morphs.is_empty(),
                env,
            ))
        } else {
            None
        };
        for clips in clips_by_track.values() {
            for (clip_idx, clip) in clips.iter().enumerate() {
                if clip.is_rest || clip.is_muted {
                    continue;
                }
                let dur_beats = clip.end_beat - clip.start_beat;
                if dur_beats <= 1e-6 {
                    continue;
                }
                let gain_lin =
                    f64::from(audio_engine::fast_math::db_to_linear(clip.gain_db as f32));

                match &clip.content {
                    SongClipContent::SectionRef(sec_name) => {
                        if let Some(ref arc_pre) = shared_pre {
                            let clean_sec = Self::resolve_imported_section_key(
                                sec_name,
                                |k| arc_pre.base_section_events.contains_key(k),
                                env,
                            );
                            self.emit_section_ref_clip_events_shared(
                                clip,
                                &clean_sec,
                                gain_lin,
                                &arc_pre.base_section_events,
                                base_section_by_track,
                            );
                        } else if let Some(ref summary) = clip_use_summary {
                            let clean_sec = Self::resolve_imported_section_key(
                                sec_name,
                                |k| owned_base_events.contains_key(k),
                                env,
                            );
                            self.emit_section_ref_clip_events(
                                clip,
                                &mut owned_base_events,
                                &section_buckets::SectionClipEmitCtx {
                                    clean_sec: &clean_sec,
                                    gain_lin,
                                    has_section_morphs: !section_morphs.is_empty(),
                                    by_section_track: base_section_by_track,
                                    use_summary: summary,
                                },
                            );
                        }
                    }
                    SongClipContent::PatternOrFn(ident) => {
                        let is_shader_fn = matches!(
                            env.get(ident),
                            Some(RuntimeValue::Function { .. } | RuntimeValue::Lambda { .. })
                        );
                        if !is_shader_fn && env.get(ident).is_some() {
                            const MIN_SONG_PATTERN_NATURAL_BEATS: f64 = 0.0625;
                            let pattern_nat_opt = self.resolve_song_pattern_natural_beats(
                                &clip.track,
                                ident,
                                bpb,
                                env,
                            );
                            let saved = (
                                self.current_loop_offset,
                                self.current_section_duration,
                                self.current_loop_duration,
                            );
                            (
                                self.current_loop_offset,
                                self.current_section_duration,
                                self.current_loop_duration,
                            ) = (0.0, None, 0.0);
                            let pat_start = self.events.len();
                            self.eval_seq_play(
                                "play",
                                &clip.track,
                                crate::evaluator::constants::DEFAULT_VELOCITY,
                                &[Expression::Identifier {
                                    name: ident.as_str().into(),
                                    loc: crate::types::SourceLocation::default(),
                                }],
                                None,
                                env,
                            );
                            let pat_evts = self.events.split_off(pat_start);
                            let has_explicit_len = env
                                .get(ident)
                                .is_some_and(section_buckets::pattern_has_explicit_step_length);
                            let min_nat = if has_explicit_len {
                                MIN_SONG_PATTERN_NATURAL_BEATS
                            } else {
                                bpb
                            };
                            let nat_dur = pattern_nat_opt
                                .unwrap_or(self.current_loop_duration)
                                .max(min_nat);
                            (
                                self.current_loop_offset,
                                self.current_section_duration,
                                self.current_loop_duration,
                            ) = saved;
                            self.schedule_looped_clip_events(
                                clip, &pat_evts, "", None, nat_dur, gain_lin,
                            );
                        }
                    }
                    SongClipContent::AudioFile(file_path) => {
                        let (has_overlap, voice_env) = Self::resolve_song_audio_clip_voice_env(
                            clips, clip_idx, clip, dur_beats,
                        );
                        self.schedule_audio_file_clip(
                            clip, file_path, dur_beats, gain_lin, voice_env,
                        );
                        if has_overlap {
                            continue;
                        }
                    }
                    _ => {}
                }

                // Envelope automations: gain, fade_in, fade_out
                if clip.fade_in.is_none() && clip.fade_out.is_none() && clip.gain_db.abs() <= 1e-4 {
                    continue;
                }
                let gain_target = self.resolve_chain_param_node(&clip.track, "gain");
                let base_gain = self
                    .nodes
                    .get(&gain_target)
                    .and_then(|n| n.params.get("volume").or_else(|| n.params.get("gain")))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                let target_gain = base_gain * gain_lin;
                let mut sched_gain = |ep: Option<EqualPowerFadeDirection>,
                                      from: f64,
                                      to: f64,
                                      dur: f64,
                                      curve: &'static str,
                                      at: f64| {
                    if let Some(dir) = ep {
                        schedule_equal_power_gain_fade(
                            &gain_target,
                            from.max(to),
                            dur,
                            at,
                            dir,
                            &mut self.events,
                            &mut self.current_loop_duration,
                        );
                    } else {
                        events_scheduling::schedule_automation(
                            &gain_target,
                            "gain",
                            AutomationCurve {
                                from,
                                to,
                                duration_beats: dur,
                                curve,
                            },
                            at,
                            &mut self.events,
                            &mut self.current_loop_duration,
                        );
                    }
                };
                let (eff_fade_in, eff_fade_out) = clamp_overlapping_fades(
                    dur_beats,
                    clip.fade_in.as_ref().map(|(d, _)| *d),
                    clip.fade_out.as_ref().map(|(d, _)| *d),
                );
                let touching_prev_fade_out = clips.iter().enumerate().any(|(j, other)| {
                    j != clip_idx
                        && !other.is_rest
                        && !other.is_muted
                        && other.fade_out.as_ref().is_some_and(|(d, _)| *d > 1.0e-6)
                        && (other.end_beat - clip.start_beat).abs() <= 1.0e-4
                });
                let touching_next_fade_in = clips.iter().enumerate().any(|(j, other)| {
                    j != clip_idx
                        && !other.is_rest
                        && !other.is_muted
                        && other.fade_in.as_ref().is_some_and(|(d, _)| *d > 1.0e-6)
                        && (other.start_beat - clip.end_beat).abs() <= 1.0e-4
                });
                if let Some(fi_beats) = eff_fade_in {
                    let curve_opt = clip.fade_in.as_ref().and_then(|(_, c)| c.as_deref());
                    let ep = is_equal_power_fade_curve(curve_opt, touching_prev_fade_out)
                        .then_some(EqualPowerFadeDirection::FadeIn);
                    sched_gain(
                        ep,
                        0.0,
                        target_gain,
                        fi_beats,
                        map_curve_tag(curve_opt),
                        clip.start_beat,
                    );
                    if eff_fade_out.is_none()
                        && !touching_next_fade_in
                        && (target_gain - base_gain).abs() > 1.0e-6
                    {
                        sched_gain(None, base_gain, base_gain, 0.0, CURVE_STEP, clip.end_beat);
                    }
                } else if clip.gain_db.abs() > 1e-4 {
                    sched_gain(
                        None,
                        target_gain,
                        target_gain,
                        dur_beats,
                        CURVE_STEP,
                        clip.start_beat,
                    );
                    if !touching_next_fade_in {
                        sched_gain(None, base_gain, base_gain, 0.0, CURVE_STEP, clip.end_beat);
                    }
                }
                if let Some(fo_beats) = eff_fade_out {
                    let curve_opt = clip.fade_out.as_ref().and_then(|(_, c)| c.as_deref());
                    let ep = is_equal_power_fade_curve(curve_opt, touching_next_fade_in)
                        .then_some(EqualPowerFadeDirection::FadeOut);
                    sched_gain(
                        ep,
                        target_gain,
                        0.0,
                        fo_beats,
                        map_curve_tag(curve_opt),
                        clip.end_beat - fo_beats,
                    );
                    if !touching_next_fade_in {
                        sched_gain(None, base_gain, base_gain, 0.0, CURVE_STEP, clip.end_beat);
                    }
                }
            }
        }

        // 4b. Apply section-row morphs & finalize timeline duration
        let morph_ev_map = shared_pre
            .as_deref()
            .map_or(&owned_base_events, |p| &p.base_section_events);
        self.apply_section_morphs(&section_morphs, morph_ev_map, bpb);
        self.resolve_song_implicit_ramp_starts(&top_level_events, false);
        for row in &song.rows {
            if let SongRow::Automation(lane) = row {
                self.eval_song_automation_lane_with_meter(lane, &meter_map, env);
            }
        }
        self.resolve_song_implicit_ramp_starts(&top_level_events, true);
        self.finalize_song_timeline(cursor_beat, top_level_events, new_sections);
    }
}
