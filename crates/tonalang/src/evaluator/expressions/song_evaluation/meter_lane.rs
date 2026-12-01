//! Piecewise `meter` lane time-signature schedule and `song { }` automation lane evaluation
//! (`SPEC.md` §13.4).

use alloc::{format, string::ToString, vec, vec::Vec};

use super::{
    CURVE_STEP, Environment, Evaluator, MacroDef, RuntimeValue, SongAutomationLaneRow,
    SongAutomationValue, SongBlock, SongRow, SongTimePos, duration_to_beats,
    events_scheduling::AutomationCurve, explicit_db_automation_value, map_curve_tag,
};
use crate::ast::SongDuration;

const QUARTERS_PER_WHOLE: f64 = 4.0;
const MIN_METER_BEATS_PER_BAR: f64 = 0.25;
const BEAT_TOL: f64 = 1.0e-6;
const BPM_MATCH_TOL: f64 = 1.0e-4;
const PARAM_METER: &str = "meter";
const PARAM_BPM: &str = "bpm";
const PARAM_NUMERATOR: &str = "numerator";
const PARAM_DENOMINATOR: &str = "denominator";

/// Distinguishes an inherited bar-1 song meter from an explicit `song { meter ... }` change point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeterSegmentOrigin {
    InheritedBase,
    ExplicitLane,
}

/// A single time-signature change entry on the `song { }` `meter` lane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MeterSegment {
    /// 1-based bar index where this time signature takes effect.
    pub start_bar: u32,
    /// Cumulative quarter-note beat offset at `start_bar`.
    pub start_beat: f64,
    /// Time-signature numerator (e.g. `3` in `3/4`, `7` in `7/8`).
    pub numerator: u32,
    /// Time-signature denominator (e.g. `4` in `3/4`, `8` in `7/8`).
    pub denominator: u32,
    /// Quarter-note beats per bar (`4.0 * numerator / denominator`).
    pub beats_per_bar: f64,
    /// Whether this segment was synthesized from the base meter or written on the lane.
    origin: MeterSegmentOrigin,
}

#[must_use]
fn derive_meter_sig_from_bpb(bpb: f64) -> (u32, u32) {
    const EIGHTHS_PER_QUARTER: f64 = 2.0;
    const SIXTEENTHS_PER_QUARTER: f64 = 4.0;
    if (bpb - bpb.round()).abs() <= BEAT_TOL {
        (bpb.round().max(1.0) as u32, 4)
    } else if ((bpb * EIGHTHS_PER_QUARTER) - (bpb * EIGHTHS_PER_QUARTER).round()).abs() <= BEAT_TOL
    {
        ((bpb * EIGHTHS_PER_QUARTER).round().max(1.0) as u32, 8)
    } else {
        ((bpb * SIXTEENTHS_PER_QUARTER).round().max(1.0) as u32, 16)
    }
}

/// Piecewise-constant time-signature timeline derived from song `meter:` + `song { meter ... }`.
#[derive(Debug, Clone)]
pub(super) struct SongMeterMap {
    segments: Vec<MeterSegment>,
    has_meter_lane: bool,
}

impl SongMeterMap {
    /// Builds the meter schedule for `song` starting from `default_bpb`.
    #[must_use]
    pub(super) fn from_song(song: &SongBlock, default_bpb: f64) -> Self {
        let base_bpb = if default_bpb > 0.0 {
            default_bpb
        } else {
            QUARTERS_PER_WHOLE
        };
        let mut raw_changes: Vec<(u32, u32, u32, f64)> = Vec::new();
        for row in &song.rows {
            if let SongRow::Automation(lane) = row
                && lane.target.trim().eq_ignore_ascii_case(PARAM_METER)
            {
                for pt in &lane.points {
                    if let Some((num, den, bpb)) = parse_meter_lane_value(&pt.value) {
                        let bar = pt.pos.bar.max(1);
                        if let Some(existing) = raw_changes.iter_mut().find(|c| c.0 == bar) {
                            *existing = (bar, num, den, bpb);
                        } else {
                            raw_changes.push((bar, num, den, bpb));
                        }
                    }
                }
            }
        }
        let (base_num, base_den) = derive_meter_sig_from_bpb(base_bpb);
        if raw_changes.is_empty() {
            return Self {
                segments: vec![MeterSegment {
                    start_bar: 1,
                    start_beat: 0.0,
                    numerator: base_num,
                    denominator: base_den,
                    beats_per_bar: base_bpb,
                    origin: MeterSegmentOrigin::InheritedBase,
                }],
                has_meter_lane: false,
            };
        }

        raw_changes.sort_by_key(|c| c.0);
        let mut segments: Vec<MeterSegment> = Vec::with_capacity(raw_changes.len() + 1);
        // SPEC §13.4: before the first point the lane holds the first value (or song default if
        // the first point starts after bar 1).
        if raw_changes[0].0 > 1 {
            segments.push(MeterSegment {
                start_bar: 1,
                start_beat: 0.0,
                numerator: base_num,
                denominator: base_den,
                beats_per_bar: base_bpb,
                origin: MeterSegmentOrigin::InheritedBase,
            });
        }
        for (bar, num, den, bpb) in raw_changes {
            let start_beat = match segments.last() {
                None => 0.0,
                Some(prev) => {
                    prev.start_beat
                        + f64::from(bar.saturating_sub(prev.start_bar)) * prev.beats_per_bar
                }
            };
            segments.push(MeterSegment {
                start_bar: bar,
                start_beat,
                numerator: num,
                denominator: den,
                beats_per_bar: bpb,
                origin: MeterSegmentOrigin::ExplicitLane,
            });
        }
        Self {
            segments,
            has_meter_lane: true,
        }
    }

    #[must_use]
    pub(super) const fn has_meter_lane(&self) -> bool {
        self.has_meter_lane
    }

    #[must_use]
    pub(super) fn segments(&self) -> &[MeterSegment] {
        &self.segments
    }

    /// Converts a 1-based `SongTimePos` into cumulative quarter-note beats.
    #[must_use]
    pub(super) fn pos_to_beats(&self, pos: &SongTimePos) -> f64 {
        if !self.has_meter_lane {
            return pos.to_beats(self.segments[0].beats_per_bar);
        }
        let bar = pos.bar.max(1);
        let seg = self.segment_at_bar(bar);
        let bar_beats =
            seg.start_beat + f64::from(bar.saturating_sub(seg.start_bar)) * seg.beats_per_bar;
        let beat_off = f64::from(pos.beat.unwrap_or(1).saturating_sub(1));
        let rel_off = pos
            .offset
            .as_ref()
            .map_or(0.0, |off| off.to_beats(seg.beats_per_bar));
        (bar_beats + beat_off + rel_off).max(0.0)
    }

    /// Active `beats_per_bar` at cumulative beat position `beat`.
    #[must_use]
    pub(super) fn bpb_at_beat(&self, beat: f64) -> f64 {
        let mut active = &self.segments[0];
        for seg in &self.segments[1..] {
            if beat >= seg.start_beat - BEAT_TOL {
                active = seg;
            } else {
                break;
            }
        }
        active.beats_per_bar
    }

    /// Converts `bars` starting at `start_beat` into quarter-note beats across any meter changes.
    #[must_use]
    pub(super) fn bars_duration_at_beat(&self, bars: f64, start_beat: f64) -> f64 {
        let local_bpb = self.bpb_at_beat(start_beat);
        if !self.has_meter_lane || bars <= 0.0 {
            return bars * local_bpb;
        }
        let mut remaining_bars = bars;
        let mut cur_beat = start_beat.max(0.0);
        let mut total_beats = 0.0_f64;
        for _ in 0..self.segments.len() {
            if remaining_bars <= BEAT_TOL {
                break;
            }
            let idx = self.segment_index_at_beat(cur_beat);
            let seg = &self.segments[idx];
            if let Some(next_seg) = self.segments.get(idx + 1) {
                let avail_beats = (next_seg.start_beat - cur_beat).max(0.0);
                let avail_bars = avail_beats / seg.beats_per_bar.max(MIN_METER_BEATS_PER_BAR);
                if avail_bars > BEAT_TOL && remaining_bars > avail_bars {
                    total_beats += avail_beats;
                    cur_beat = next_seg.start_beat;
                    remaining_bars -= avail_bars;
                    continue;
                }
            }
            total_beats += remaining_bars * seg.beats_per_bar;
            break;
        }
        total_beats
    }

    /// Converts a `SongDuration` starting at `start_beat` into beats across any meter changes.
    #[must_use]
    pub(super) fn duration_at_beat(&self, dur: &SongDuration, start_beat: f64, bpm: f64) -> f64 {
        let local_bpb = self.bpb_at_beat(start_beat);
        if !self.has_meter_lane {
            return duration_to_beats(dur, local_bpb, bpm);
        }
        let unit_lower = dur.unit.to_ascii_lowercase();
        if !matches!(unit_lower.as_str(), "bar" | "bars" | "m" | "measures" | "")
            || dur.value <= 0.0
        {
            return duration_to_beats(dur, local_bpb, bpm);
        }
        self.bars_duration_at_beat(dur.value, start_beat)
    }

    fn segment_at_bar(&self, bar: u32) -> &MeterSegment {
        let mut active = &self.segments[0];
        for seg in &self.segments[1..] {
            if seg.start_bar <= bar {
                active = seg;
            } else {
                break;
            }
        }
        active
    }

    fn segment_index_at_beat(&self, beat: f64) -> usize {
        let mut idx = 0usize;
        for (i, seg) in self.segments.iter().enumerate().skip(1) {
            if beat >= seg.start_beat - BEAT_TOL {
                idx = i;
            } else {
                break;
            }
        }
        idx
    }
}

#[must_use]
fn parse_meter_lane_value(val: &SongAutomationValue) -> Option<(u32, u32, f64)> {
    if let Some((num, den)) = val.fraction
        && num >= 1
        && den >= 1
    {
        let bpb =
            (QUARTERS_PER_WHOLE * f64::from(num) / f64::from(den)).max(MIN_METER_BEATS_PER_BAR);
        return Some((num, den, bpb));
    }
    if let Some((n_str, d_str)) = val.raw.trim().split_once('/')
        && let (Ok(num), Ok(den)) = (n_str.trim().parse::<u32>(), d_str.trim().parse::<u32>())
        && num >= 1
        && den >= 1
    {
        let bpb =
            (QUARTERS_PER_WHOLE * f64::from(num) / f64::from(den)).max(MIN_METER_BEATS_PER_BAR);
        return Some((num, den, bpb));
    }
    None
}

#[must_use]
fn resolve_lane_reverb_time_param(
    module_type: &str,
    param_name: &str,
    points: &[crate::ast::SongAutomationPoint],
    loc: &crate::types::SourceLocation,
) -> alloc::string::String {
    for pt in points {
        let synth_expr = crate::types::Expression::NumberLiteral {
            value: pt.value.num.unwrap_or(0.0),
            unit: pt.value.unit.clone(),
            loc: loc.clone(),
        };
        if crate::evaluator::positional_args::resolve_reverb_time_decay_key(
            module_type,
            param_name,
            &synth_expr,
        ) == "rt60"
        {
            return alloc::string::String::from("rt60");
        }
    }
    param_name.to_string()
}

impl Evaluator {
    /// Emits `meter` step-change events onto `master` for a `song { meter ... }` lane.
    fn eval_song_meter_lane(&mut self, meter_map: &SongMeterMap) {
        if !meter_map.has_meter_lane() {
            return;
        }
        let existing_base_sig = self
            .section_time_scales
            .get(crate::types::METER_NUM_KEY)
            .zip(self.section_time_scales.get(crate::types::METER_DEN_KEY))
            .map(|(&n, &d)| (n.round().max(1.0) as u32, d.round().max(1.0) as u32));
        let segments = meter_map.segments();
        if let Some(first) = segments.first()
            && first.start_bar == 1
        {
            let (first_num, first_den) = if first.origin == MeterSegmentOrigin::InheritedBase {
                existing_base_sig.unwrap_or((first.numerator, first.denominator))
            } else {
                (first.numerator, first.denominator)
            };
            self.beats_per_bar = first.beats_per_bar;
            self.section_time_scales
                .insert("__beats_per_bar".to_string(), first.beats_per_bar);
            self.section_time_scales.insert(
                crate::types::METER_NUM_KEY.to_string(),
                f64::from(first_num),
            );
            self.section_time_scales.insert(
                crate::types::METER_DEN_KEY.to_string(),
                f64::from(first_den),
            );
        }
        self.prune_meter_expanded_section_wrap_events(meter_map);
        let master_id = crate::evaluator::constants::NODE_MASTER;
        for seg in segments {
            let (eff_num, eff_den) = if seg.origin == MeterSegmentOrigin::InheritedBase {
                existing_base_sig.unwrap_or((seg.numerator, seg.denominator))
            } else {
                (seg.numerator, seg.denominator)
            };
            let saved_dur = self.current_loop_duration;
            self.schedule_lane_event(
                master_id,
                PARAM_METER,
                AutomationCurve {
                    from: seg.beats_per_bar,
                    to: seg.beats_per_bar,
                    duration_beats: 0.0,
                    curve: CURVE_STEP,
                },
                seg.start_beat,
            );
            self.current_loop_duration = saved_dur;
            if let Some(last_evt) = self.events.last_mut() {
                last_evt.params.insert(
                    PARAM_NUMERATOR.to_string(),
                    serde_json::Value::from(eff_num),
                );
                last_evt.params.insert(
                    PARAM_DENOMINATOR.to_string(),
                    serde_json::Value::from(eff_den),
                );
            }
        }
    }

    fn prune_meter_expanded_section_wrap_events(&mut self, meter_map: &SongMeterMap) {
        let base_bpb = self.beats_per_bar.max(MIN_METER_BEATS_PER_BAR);
        let mut sec_meta: hashbrown::HashMap<alloc::string::String, (f64, f64)> =
            hashbrown::HashMap::with_capacity(self.recorded_sections.len());
        for (name, &(_, orig_dur)) in &self.recorded_sections {
            let clean = name.trim_start_matches(['#', ':']).to_ascii_lowercase();
            let orig_bpb = self
                .lookup_section_beats_per_bar(&clean)
                .unwrap_or(base_bpb)
                .max(MIN_METER_BEATS_PER_BAR);
            sec_meta.insert(clean, (orig_dur, orig_bpb));
        }
        self.events.retain(|ev| {
            let Some(orig_sec) = ev
                .params
                .get(crate::evaluator::PARAM_SECTION_ORIGIN)
                .and_then(serde_json::Value::as_str)
            else {
                return true;
            };
            let clean_sec = orig_sec.trim_start_matches(['#', ':']).to_ascii_lowercase();
            let Some(&(orig_dur, orig_bpb)) = sec_meta.get(&clean_sec) else {
                return true;
            };
            if orig_dur <= BEAT_TOL {
                return true;
            }
            let seg = &meter_map.segments[meter_map.segment_index_at_beat(ev.time_in_beats)];
            if seg.beats_per_bar <= orig_bpb + BEAT_TOL {
                return true;
            }
            let sec_bars = (orig_dur / orig_bpb).round().max(1.0);
            let expanded_span = sec_bars * seg.beats_per_bar;
            if expanded_span <= orig_dur + BEAT_TOL {
                return true;
            }
            let rel_in_seg = (ev.time_in_beats - seg.start_beat).max(0.0);
            let pos_in_expanded = rel_in_seg.rem_euclid(expanded_span);
            pos_in_expanded < orig_dur - BEAT_TOL
        });
    }

    /// Evaluates a single `SongAutomationLaneRow` into parameter automation events under `meter_map`.
    pub(super) fn eval_song_automation_lane_with_meter(
        &mut self,
        lane: &SongAutomationLaneRow,
        meter_map: &SongMeterMap,
        env: &mut Environment,
    ) {
        if lane.target.trim().eq_ignore_ascii_case(PARAM_METER) {
            self.eval_song_meter_lane(meter_map);
            return;
        }
        if let Some(macro_def) = Self::find_macro_def(&lane.target, env) {
            self.eval_song_macro_automation_lane_with_pos(
                &macro_def,
                lane,
                |pos| meter_map.pos_to_beats(pos),
                env,
            );
            return;
        }
        let (node_id, raw_param_name) = self.resolve_automation_target_path(&lane.target, env);
        let param_name = self.nodes.get(&node_id).map_or_else(
            || raw_param_name.clone(),
            |node| {
                resolve_lane_reverb_time_param(
                    &node.module_type,
                    &raw_param_name,
                    &lane.points,
                    &lane.loc,
                )
            },
        );
        if param_name == crate::evaluator::constants::PARAM_DRIVE {
            self.promote_lowpass_node_to_ladder(&node_id);
        }
        if lane.points.is_empty() {
            return;
        }
        let mut sorted_points: Vec<_> = lane.points.clone();
        sorted_points.sort_by(|a, b| {
            meter_map
                .pos_to_beats(&a.pos)
                .total_cmp(&meter_map.pos_to_beats(&b.pos))
        });

        let lane_start = sorted_points
            .first()
            .map_or(0.0, |p| meter_map.pos_to_beats(&p.pos));
        let lane_end = sorted_points
            .last()
            .map_or(lane_start, |p| meter_map.pos_to_beats(&p.pos));
        let (first_val, _) =
            self.normalize_lane_point_value(&node_id, &param_name, &sorted_points[0].value);

        if param_name.eq_ignore_ascii_case(PARAM_BPM)
            && lane_start.abs() < BEAT_TOL
            && (first_val - self.bpm).abs() > BPM_MATCH_TOL
        {
            self.diagnostics.push(crate::types::Diagnostic::new(
                format!(
                    "bpm lane value at bar 1 ({first_val}) must match the song bpm setting ({}) or start after bar 1 (SPEC §13.4)",
                    self.bpm
                ),
                lane.loc.line,
                lane.loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
        }

        self.resolve_lane_section_overlap(
            &node_id,
            &param_name,
            &lane.target,
            lane_start,
            lane_end,
            &lane.loc,
        );

        let has_pre_sec_auto = self.has_pre_section_automation(&node_id, &param_name, lane_start);
        if lane_start > BEAT_TOL && !param_name.eq_ignore_ascii_case(PARAM_BPM) && !has_pre_sec_auto
        {
            self.schedule_lane_pre_hold(&node_id, &param_name, first_val, lane_start, None);
        }

        if sorted_points.len() == 1 {
            self.schedule_lane_event(
                &node_id,
                &param_name,
                AutomationCurve {
                    from: first_val,
                    to: first_val,
                    duration_beats: 0.0,
                    curve: CURVE_STEP,
                },
                lane_start,
            );
            return;
        }
        self.schedule_lane_point_segments(&node_id, &param_name, &sorted_points, meter_map);
    }

    fn schedule_lane_point_segments(
        &mut self,
        node_id: &str,
        param_name: &str,
        sorted_points: &[crate::ast::SongAutomationPoint],
        meter_map: &SongMeterMap,
    ) {
        let is_lin_amp = self
            .nodes
            .get(node_id)
            .filter(|n| n.module_type != "MacroTarget")
            .is_some_and(|n| {
                crate::audio_engine_bridge::is_linear_amplitude_param(&n.module_type, param_name)
            });
        for i in 0..sorted_points.len() - 1 {
            let (p1, p2) = (&sorted_points[i], &sorted_points[i + 1]);
            let (t1, t2) = (
                meter_map.pos_to_beats(&p1.pos),
                meter_map.pos_to_beats(&p2.pos),
            );
            let db1_opt = explicit_db_automation_value(&p1.value);
            let db2_opt = explicit_db_automation_value(&p2.value);
            let (v1, v2, unit_tag) = if is_lin_amp && (db1_opt.is_some() || db2_opt.is_some()) {
                let db1 = db1_opt.unwrap_or_else(|| {
                    let (n1, _) = self.normalize_lane_point_value(node_id, param_name, &p1.value);
                    crate::evaluator::methods::automation::linear_amplitude_to_db(n1)
                });
                let db2 = db2_opt.unwrap_or_else(|| {
                    let (n2, _) = self.normalize_lane_point_value(node_id, param_name, &p2.value);
                    crate::evaluator::methods::automation::linear_amplitude_to_db(n2)
                });
                (db1, db2, Some("db"))
            } else {
                let (n1, st1) = self.normalize_lane_point_value(node_id, param_name, &p1.value);
                let (n2, st2) = self.normalize_lane_point_value(node_id, param_name, &p2.value);
                (
                    n1,
                    n2,
                    ((st1 || st2) && n1 > 0.0 && n2 > 0.0).then_some("hz"),
                )
            };
            self.schedule_lane_event_with_unit(
                node_id,
                param_name,
                AutomationCurve {
                    from: v1,
                    to: v2,
                    duration_beats: (t2 - t1).max(0.0),
                    curve: map_curve_tag(p2.curve.as_deref()),
                },
                t1,
                unit_tag,
            );
        }
    }

    /// Looks up a registered macro definition from the environment.
    #[must_use]
    pub(crate) fn find_macro_def(target_name: &str, env: &Environment) -> Option<MacroDef> {
        if let Some(RuntimeValue::Str(json)) =
            env.get(&format!("__macro_def_{}", target_name.trim()))
        {
            match serde_json::from_str(json) {
                Ok(def) => Some(def),
                Err(err) => {
                    tracing::warn!(
                        macro_name = %target_name,
                        error = %err,
                        "Failed to deserialize stored MacroDef"
                    );
                    None
                }
            }
        } else {
            None
        }
    }
}
