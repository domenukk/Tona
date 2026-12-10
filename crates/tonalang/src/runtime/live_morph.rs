//! Live section morphs: glides the running song into another section over N bars, using the
//! same planner as compile-time `morph:` so a live morph sounds like a rendered one.

use alloc::{string::String, vec::Vec};

use hashbrown::HashMap;

use super::{
    AudioRuntime,
    control_slicing::runtime_event_phase_rank,
    types::{expand_note_events, mark_superseded_automations, parse_automation_event},
    voice_phrase_rt::{
        EVENT_LOAD_VOICE_PHRASE, PARAM_VOICE_DURATION_SECS, PARAM_VOICE_PREROLL_SECS,
        PARAM_VOICE_START_OFFSET_SECS,
    },
};
use crate::{
    evaluator::constants::EVENT_PLAY_CHORD,
    morph::{
        LiveMorphRequest, LiveMorphTimeline, MorphCurve, MorphError, MorphPlan, MorphSpan,
        MorphSpec, MorphTempo, MorphWindow, clean_section_name, local_grid_at, splice_live_morph,
    },
    types::{CompiledGraph, ScheduledEvent, constants::EVENT_NOTE_ON},
};

/// Section beats per bar of live morph lengths (the live transport runs in 4/4).
pub const LIVE_BEATS_PER_BAR: f64 = 4.0;
/// Tight beat tolerance for live morph event window comparisons.
const MORPH_BEAT_EPS: f64 = 1.0e-6;
/// Tolerance for matching pre-rolled `load_voice_phrase` anchors to a target section start.
const MORPH_PREROLL_EPS: f64 = 1.0e-4;
/// Minimum positive beat step scheduling a clipped pre-roll after `last_dispatched_beat`.
const CLIPPED_PREROLL_STEP_BEATS: f64 = 1.0e-5;
/// Minimum active phrase duration (seconds) after trimming a skipped morph pre-roll/handoff.
const MIN_MORPH_VOICE_DUR_SECS: f64 = 0.1;

/// How a live morph is played.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveMorphOptions {
    /// Morph length in bars of the target section.
    pub morph_bars: f64,
    /// Progress shape of gains and tempo.
    pub curve: MorphCurve,
    /// Grid, in beats of the playing section, the morph waits for before it starts (`0` starts
    /// right away, `4` at the next bar line).
    pub quantize_beats: f64,
}

/// `(time bits, target, event type)` key of a note release.
type ReleaseKey<'a> = (u64, &'a str, &'a str);

impl AudioRuntime {
    /// Morphs from the playhead into `section` over `options.morph_bars`, starting at the next
    /// `options.quantize_beats` boundary of the playing section. Voices, effect tails and the
    /// playhead keep running while the tempo glides; the target section and everything after it
    /// continue from the end of the morph.
    ///
    /// # Errors
    ///
    /// Returns [`MorphError`] when no song is loaded, the section is unknown, the length is not
    /// positive or a section tempo is missing.
    pub fn morph_to_section(
        &mut self,
        section: &str,
        options: LiveMorphOptions,
    ) -> Result<MorphSpan, MorphError> {
        let graph = self
            .current_graph
            .as_ref()
            .ok_or(MorphError::NoGraphLoaded)?;
        // Never retime events that already played this block.
        let earliest = self
            .last_dispatched_beat()
            .map_or(self.current_beat, |beat| beat.max(self.current_beat));
        let outgoing_scale = local_grid_at(graph, earliest)?.time_scale;
        let start_beat =
            local_grid_at(graph, earliest)?.next_boundary(earliest, options.quantize_beats);
        let request = LiveMorphRequest {
            target_section: section,
            start_beat,
            length_beats: options.morph_bars * LIVE_BEATS_PER_BAR,
            curve: options.curve,
            bar_beats: LIVE_BEATS_PER_BAR,
        };
        let mut timeline = splice_live_morph(graph, &request)?;
        let beats_per_sec = self.effective_beats_per_sec();
        splice_target_voice_phrase_loads(
            graph,
            &mut timeline,
            &request,
            (earliest, outgoing_scale, beats_per_sec),
        );
        let span = timeline.span;
        self.install_morph_timeline(timeline, earliest);
        Ok(span)
    }

    fn last_dispatched_beat(&self) -> Option<f64> {
        self.next_event_idx
            .checked_sub(1)
            .and_then(|idx| self.sorted_events.get(idx))
            .map(|ev| ev.time_in_beats)
    }

    /// Swaps the event timeline without touching the audio graph. Events at or before the last
    /// dispatched beat already played and are skipped (preserving pre-rolled `load_voice_phrase`
    /// anchors entering at `timeline.span.start_beat` so immediate swaps sync cleanly); releases
    /// of notes from earlier timelines (hot reloads) are carried over so nothing hangs.
    fn install_morph_timeline(&mut self, timeline: LiveMorphTimeline, earliest: f64) {
        let last_dispatched = self.last_dispatched_beat();
        let morph_start = timeline.span.start_beat;
        let beats_per_sec = self.effective_beats_per_sec();
        let mut upcoming: Vec<ScheduledEvent> = expand_note_events(&timeline.events)
            .into_iter()
            .filter(|ev| {
                if last_dispatched.is_none_or(|beat| ev.time_in_beats > beat) {
                    return true;
                }
                is_prerolled_voice_load_for_swap(ev, morph_start, beats_per_sec)
            })
            .collect();
        upcoming.extend(self.orphan_pending_releases());
        upcoming.sort_by(|a, b| {
            a.time_in_beats.total_cmp(&b.time_in_beats).then_with(|| {
                runtime_event_phase_rank(&a.event_type)
                    .cmp(&runtime_event_phase_rank(&b.event_type))
            })
        });

        self.automations = timeline
            .events
            .iter()
            .filter_map(parse_automation_event)
            .collect();
        mark_superseded_automations(&mut self.automations);
        self.automation_epoch = self.automation_epoch.wrapping_add(1);
        self.automation_dispatch_cache.clear();
        let dispatch_cutoff = last_dispatched.map_or(self.current_beat - MORPH_BEAT_EPS, |b| {
            b.max(self.current_beat - MORPH_BEAT_EPS)
        });
        let initial_idx = upcoming.partition_point(|ev| {
            last_dispatched.is_some_and(|b| ev.time_in_beats <= b)
                || ev.time_in_beats < self.current_beat - MORPH_BEAT_EPS
        });
        self.sorted_events = upcoming;
        self.invalidate_sorted_events_cache();
        self.next_event_idx = initial_idx;
        let nodes_snapshot = if let Some(graph) = self.current_graph.as_mut() {
            graph.events = timeline.events;
            graph.sections = timeline.sections;
            graph.loop_length_beats = timeline.loop_length_beats;
            Some(graph.nodes.clone())
        } else {
            None
        };
        if let Some(nodes) = nodes_snapshot {
            let events_snapshot = self.sorted_events.clone();
            self.rebuild_precomputed_voice_phrases(&nodes, &events_snapshot, false, false);
        }
        if morph_start <= dispatch_cutoff.max(earliest) + MORPH_BEAT_EPS {
            self.sync_prerolled_voice_phrases_at_boundary(
                self.current_beat.max(morph_start),
                0,
                true,
            );
        }
    }

    /// Pending releases that the loaded song does not generate itself: the tails of notes
    /// started by an earlier timeline and carried over by a hot reload.
    fn orphan_pending_releases(&self) -> Vec<ScheduledEvent> {
        let generated = self
            .current_graph
            .as_ref()
            .map_or_else(Vec::new, |graph| expand_note_events(&graph.events));
        let mut known: HashMap<ReleaseKey<'_>, Vec<&ScheduledEvent>> = HashMap::new();
        for release in generated.iter().filter(|ev| ev.is_release()) {
            known.entry(release_key(release)).or_default().push(release);
        }
        self.sorted_events
            .iter()
            .skip(self.next_event_idx)
            .filter(|ev| ev.is_release())
            .filter(|ev| {
                known
                    .get(&release_key(ev))
                    .is_none_or(|twins| !twins.iter().any(|twin| twin.params == ev.params))
            })
            .cloned()
            .collect()
    }
}

const fn release_key(event: &ScheduledEvent) -> ReleaseKey<'_> {
    (
        event.time_in_beats.to_bits(),
        event.target_id.as_str(),
        event.event_type.as_str(),
    )
}

#[must_use]
fn is_morph_onset(ev: &ScheduledEvent) -> bool {
    ev.event_type == EVENT_NOTE_ON || ev.event_type == EVENT_PLAY_CHORD
}

#[must_use]
fn is_prerolled_voice_load_for_swap(
    ev: &ScheduledEvent,
    swap_beat: f64,
    beats_per_sec: f64,
) -> bool {
    if ev.event_type != EVENT_LOAD_VOICE_PHRASE || ev.time_in_beats > swap_beat + MORPH_BEAT_EPS {
        return false;
    }
    if (swap_beat - ev.time_in_beats).abs() <= MORPH_BEAT_EPS {
        return true;
    }
    let preroll_secs = ev
        .params
        .get(PARAM_VOICE_PREROLL_SECS)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0)
        .max(0.0);
    preroll_secs > 1.0e-5
        && ev.time_in_beats + preroll_secs * beats_per_sec >= swap_beat - MORPH_PREROLL_EPS
}

fn apply_voice_load_skip_offset(ev: &mut ScheduledEvent, new_beat: f64, skip_secs: f64) {
    ev.time_in_beats = new_beat;
    ev.params.insert(
        String::from(PARAM_VOICE_START_OFFSET_SECS),
        serde_json::Value::from(skip_secs),
    );
    if let Some(old_pre) = ev
        .params
        .get(PARAM_VOICE_PREROLL_SECS)
        .and_then(serde_json::Value::as_f64)
    {
        let rem = (old_pre - skip_secs).max(0.0);
        if rem > MORPH_BEAT_EPS {
            ev.params.insert(
                String::from(PARAM_VOICE_PREROLL_SECS),
                serde_json::Value::from(rem),
            );
        } else {
            ev.params.remove(PARAM_VOICE_PREROLL_SECS);
        }
    }
    if let Some(old_dur) = ev
        .params
        .get(PARAM_VOICE_DURATION_SECS)
        .and_then(serde_json::Value::as_f64)
    {
        ev.params.insert(
            String::from(PARAM_VOICE_DURATION_SECS),
            serde_json::Value::from((old_dur - skip_secs).max(MIN_MORPH_VOICE_DUR_SECS)),
        );
    }
}

/// Carries over pre-rolled `load_voice_phrase` events sitting in `[target_start - preroll, target_start)`
/// that `splice_live_morph`'s `>= target_start` cutoff excludes, and adjusts sample start offsets
/// whenever the live swap clips a pre-roll or hands over a shared `Voice` track mid-morph.
fn splice_target_voice_phrase_loads(
    graph: &CompiledGraph,
    timeline: &mut LiveMorphTimeline,
    request: &LiveMorphRequest<'_>,
    (earliest, outgoing_scale, beats_per_sec): (f64, f64, f64),
) {
    let clean = clean_section_name(request.target_section);
    let Some((target_name, &(target_start, target_dur))) = graph
        .sections
        .iter()
        .find(|(sec, _)| sec.eq_ignore_ascii_case(clean))
    else {
        return;
    };
    let incoming_scale = graph
        .section_time_scales
        .get(target_name)
        .copied()
        .unwrap_or(1.0)
        .max(1.0e-4);
    let eff_length_beats = request.length_beats.min(target_dur * incoming_scale);
    let Ok(plan) = MorphPlan::new(MorphSpec {
        window: MorphWindow {
            start_beat: request.start_beat,
            length_beats: eff_length_beats,
            bar_beats: request.bar_beats,
        },
        curve: request.curve,
        tempo: MorphTempo {
            outgoing: outgoing_scale.max(1.0e-4),
            incoming: incoming_scale,
        },
    }) else {
        return;
    };
    let out_win_end = plan.outgoing_window_end();
    let in_win_end = target_start + eff_length_beats / incoming_scale;
    let handoff_local = plan.spec().window.handoff_position();
    let handoff_in_beats = handoff_local / incoming_scale;
    let handoff_warped_beat = plan.warp_incoming(request.start_beat + handoff_in_beats);
    let shift = request.start_beat - target_start;

    let mut injected: Vec<ScheduledEvent> = Vec::new();
    for ev in &graph.events {
        if ev.event_type != EVENT_LOAD_VOICE_PHRASE {
            continue;
        }
        let preroll_secs = ev
            .params
            .get(PARAM_VOICE_PREROLL_SECS)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let preroll_beats = preroll_secs * beats_per_sec;
        let is_dropped_preroll = ev.time_in_beats < target_start - MORPH_BEAT_EPS
            && preroll_secs > 1.0e-5
            && ev.time_in_beats + preroll_beats >= target_start - MORPH_PREROLL_EPS;
        let is_exact_target_load = (ev.time_in_beats - target_start).abs() <= MORPH_BEAT_EPS;
        if !is_dropped_preroll && !is_exact_target_load {
            continue;
        }

        let target_is_shared = graph.events.iter().any(|o| {
            o.target_id == ev.target_id
                && is_morph_onset(o)
                && o.time_in_beats >= request.start_beat - MORPH_BEAT_EPS
                && o.time_in_beats < out_win_end - MORPH_BEAT_EPS
        }) && graph.events.iter().any(|i| {
            i.target_id == ev.target_id
                && is_morph_onset(i)
                && i.time_in_beats >= target_start - MORPH_BEAT_EPS
                && i.time_in_beats < in_win_end - MORPH_BEAT_EPS
        });

        if target_is_shared {
            if is_exact_target_load {
                timeline.events.retain(|cur| {
                    !(cur.event_type == EVENT_LOAD_VOICE_PHRASE
                        && cur.target_id == ev.target_id
                        && (cur.time_in_beats - request.start_beat).abs() <= MORPH_PREROLL_EPS)
                });
            }
            let has_post_handoff_onset = timeline.events.iter().any(|m| {
                m.target_id == ev.target_id
                    && is_morph_onset(m)
                    && m.time_in_beats >= handoff_warped_beat - MORPH_PREROLL_EPS
            });
            if !has_post_handoff_onset {
                continue;
            }
            let handoff_src_beat = target_start + handoff_in_beats;
            let skip_secs = (handoff_src_beat - ev.time_in_beats).max(0.0) / beats_per_sec;
            let mut moved = ev.clone();
            apply_voice_load_skip_offset(&mut moved, handoff_warped_beat, skip_secs);
            injected.push(moved);
            continue;
        }

        if !is_dropped_preroll {
            continue;
        }
        let mut moved = ev.clone();
        let raw_shifted = (ev.time_in_beats + shift).max(0.0);
        let missing_preroll_secs =
            ((ev.time_in_beats + shift) - raw_shifted).min(0.0).abs() / beats_per_sec;
        let is_immediate = request.start_beat <= earliest + MORPH_BEAT_EPS;
        if !is_immediate && raw_shifted <= earliest + MORPH_BEAT_EPS {
            let attach_beat = (earliest + CLIPPED_PREROLL_STEP_BEATS).min(request.start_beat);
            let skip_secs =
                missing_preroll_secs + (attach_beat - raw_shifted).max(0.0) / beats_per_sec;
            apply_voice_load_skip_offset(&mut moved, attach_beat, skip_secs);
        } else if missing_preroll_secs > MORPH_BEAT_EPS {
            apply_voice_load_skip_offset(&mut moved, raw_shifted, missing_preroll_secs);
        } else {
            moved.time_in_beats = raw_shifted;
        }
        injected.push(moved);
    }

    if !injected.is_empty() {
        timeline.events.extend(injected);
        timeline.events.sort_by(|a, b| {
            a.time_in_beats.total_cmp(&b.time_in_beats).then_with(|| {
                runtime_event_phase_rank(&a.event_type)
                    .cmp(&runtime_event_phase_rank(&b.event_type))
            })
        });
    }
}
