//! Sample-exact control slicing for [`AudioRuntime::process`].
//!
//! Plain note events reach the engine as sample-timed MIDI, so they never split an engine pass.
//! Parameter changes (`AudioCommand::UpdateParam`) are applied at the start of a pass, so only
//! events that change node parameters need a pass boundary at their exact sample: per-step
//! parameter locks, `automate` events and pan-locked notes. Short automation curves are
//! additionally evaluated on a fixed control-rate grid aligned to the absolute sample clock, so
//! the rendered audio does not depend on the host's buffer size. Long curves are evaluated once
//! per block and interpolated by node-side parameter smoothers.
//!
//! The number of engine passes is therefore `O(blocks + parameter events)` instead of one pass
//! per sample whenever a lock or fast curve is active.

use alloc::{borrow::Cow, string::String, vec::Vec};

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
};
use hashbrown::HashMap;

use super::{AudioRuntime, mpe_allocator::MPE_DEFAULT_BEND_RANGE_SEMITONES};
use crate::{
    audio_engine_bridge::{resolve_canonical_module, translate_runtime_param_updates},
    types::{
        ScheduledEvent,
        constants::{
            EVENT_AUTOMATE, EVENT_NOTE_ON, EVENT_SIDECHAIN, PARAM_ATTACK, PARAM_BEND, PARAM_CUTOFF,
            PARAM_DECAY, PARAM_DEPTH, PARAM_DRIVE, PARAM_DURATION_BEATS, PARAM_END_BEAT,
            PARAM_FILTER_ENV_AMOUNT, PARAM_FROM, PARAM_GAIN, PARAM_GLIDE, PARAM_PAN,
            PARAM_PARAMETER, PARAM_PITCH, PARAM_PRESSURE, PARAM_RELEASE, PARAM_RESONANCE,
            PARAM_SAMPLE_OFFSET, PARAM_START_BEAT, PARAM_SUSTAIN, PARAM_TIMBRE, PARAM_TO,
            PARAM_TONE,
        },
    },
};

/// Control-rate period (frames) for automation curves no longer than
/// [`FAST_AUTOMATION_MAX_BEATS`]: 32 frames is a 1.5 kHz control rate at 48 kHz.
pub const FAST_AUTOMATION_CONTROL_FRAMES: usize = 32;
/// Minimum supported automation control-grid period (1 frame = sample-accurate automation).
pub const MIN_AUTOMATION_CONTROL_FRAMES: usize = 1;
/// Maximum supported automation control-grid period in frames.
pub const MAX_AUTOMATION_CONTROL_FRAMES: usize = 4_096;

/// Automation curves spanning at most this many beats run on the
/// [`FAST_AUTOMATION_CONTROL_FRAMES`] grid; longer curves are evaluated once per block.
pub const FAST_AUTOMATION_MAX_BEATS: f64 = 64.0;

/// Spacing (frames) of the sample-timed MPE pitch-bend points emitted for an active glide.
pub const GLIDE_BEND_INTERVAL_FRAMES: usize = 32;

/// Event parameters that are applied as node parameter changes and therefore need an engine
/// pass boundary at the event's exact sample.
const PARAMETER_LOCK_KEYS: &[&str] = &[
    PARAM_CUTOFF,
    PARAM_RESONANCE,
    PARAM_DRIVE,
    PARAM_DECAY,
    PARAM_ATTACK,
    PARAM_SUSTAIN,
    PARAM_RELEASE,
    PARAM_GAIN,
    PARAM_PAN,
    PARAM_PITCH,
    PARAM_TONE,
    PARAM_SAMPLE_OFFSET,
    PARAM_FILTER_ENV_AMOUNT,
    PARAM_GLIDE,
    PARAM_BEND,
    PARAM_TIMBRE,
    PARAM_PRESSURE,
    "pitch_shift",
    "slice_index",
    "reverse",
    "slide",
    "target_note",
];

/// True when `params` carries any per-step parameter lock.
pub(crate) fn event_has_parameter_locks(params: &HashMap<String, serde_json::Value>) -> bool {
    PARAMETER_LOCK_KEYS
        .iter()
        .any(|key| params.contains_key(*key))
}

/// Deterministic tie-breaker ordering releases before `load_voice_phrase`, automation, and triggers.
#[inline]
#[must_use]
pub(crate) fn runtime_event_phase_rank(event_type: &str) -> u8 {
    if event_type == crate::types::constants::EVENT_NOTE_OFF || event_type == "chord_off" {
        0
    } else if event_type == super::voice_phrase_rt::EVENT_LOAD_VOICE_PHRASE {
        1
    } else if event_type == EVENT_AUTOMATE {
        2
    } else {
        3
    }
}

/// End-of-window duration tolerance (beats) for upcoming in-phrase pitched-legato notes.
const LEGATO_UPCOMING_END_SLOP_BEATS: f64 = 0.05;

/// True when `tail` has an upcoming in-phrase `note_on` on `target_id` before `active_until`,
/// matching live `try_dispatch_voice_phrase_legato_note_off` (`0` RT allocs).
#[must_use]
pub(super) fn has_upcoming_in_phrase_legato_note_on(
    tail: &[ScheduledEvent],
    target_id: &str,
    active_until: f64,
) -> bool {
    let cutoff = active_until - super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS;
    for ev in tail {
        if ev.time_in_beats >= cutoff {
            break;
        }
        if ev.target_id != target_id {
            continue;
        }
        if ev.event_type == super::voice_phrase_rt::EVENT_LOAD_VOICE_PHRASE {
            return false;
        }
        if ev.event_type == EVENT_NOTE_ON {
            let dur = ev
                .params
                .get(PARAM_DURATION_BEATS)
                .or_else(|| ev.params.get("duration"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            if ev.time_in_beats + dur <= active_until + LEGATO_UPCOMING_END_SLOP_BEATS {
                return true;
            }
        }
    }
    false
}

/// Reconstructs the active legato phrase window `(start_beat, end_beat)` across
/// `full_events[..prefix_end]` with exact live `NoteOff` release parity (`0` RT allocs).
#[must_use]
pub(super) fn reconstruct_pitched_legato_window(
    full_events: &[ScheduledEvent],
    prefix_end: usize,
    node_name: &str,
    phrase_beats: f64,
    is_pre_pitched: bool,
) -> Option<(f64, f64)> {
    let end = prefix_end.min(full_events.len());
    let release_tol = if is_pre_pitched {
        super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS
    } else {
        super::voice_phrase_rt::PITCHED_LEGATO_RELEASE_TOL_BEATS
    };
    let mut win_start: Option<f64> = None;
    let mut win_end = -1.0_f64;
    for (idx, ev) in full_events[..end].iter().enumerate() {
        if ev.target_id != node_name {
            continue;
        }
        if ev.event_type == EVENT_NOTE_ON {
            if ev.time_in_beats >= win_end - super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS {
                win_start = Some(ev.time_in_beats);
                win_end = ev.time_in_beats + phrase_beats;
            }
        } else if ev.event_type == crate::types::constants::EVENT_NOTE_OFF
            && win_start.is_some()
            && ev.time_in_beats + release_tol >= win_end
        {
            let keep_alive = !is_pre_pitched
                && ev.time_in_beats + super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS < win_end
                && full_events.get(idx + 1..).is_some_and(|tail| {
                    has_upcoming_in_phrase_legato_note_on(tail, node_name, win_end)
                });
            if !keep_alive {
                win_start = None;
                win_end = -1.0;
            }
        }
    }
    win_start.map(|ps| (ps, win_end))
}

/// Counts completed syllable-stepping triggers on `node_name` across `events` (`0` RT allocs).
#[must_use]
pub(super) fn count_sliced_voice_notes_in_slice(
    events: &[ScheduledEvent],
    node_name: &str,
    target_beat: f64,
    spanning_eps: Option<f64>,
) -> usize {
    let mut note_count = 0usize;
    for ev in events {
        if ev.target_id != node_name {
            continue;
        }
        let is_note = ev.event_type == EVENT_NOTE_ON;
        let is_chord = ev.event_type == "play_chord" || ev.event_type == "chords";
        if !is_note && !is_chord {
            continue;
        }
        if let Some(eps) = spanning_eps {
            let def_dur = if is_chord { 1.0 } else { 0.5 };
            let dur = ev
                .params
                .get(PARAM_DURATION_BEATS)
                .or_else(|| ev.params.get("duration"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(def_dur);
            if ev.time_in_beats + dur > target_beat + eps {
                continue;
            }
        }
        note_count += 1;
    }
    note_count
}

impl AudioRuntime {
    /// Returns the active automation control-grid period in frames (default
    /// [`FAST_AUTOMATION_CONTROL_FRAMES`] = 32, i.e. 1.5 kHz at 48 kHz).
    #[must_use]
    pub const fn automation_control_frames(&self) -> usize {
        self.automation_control_frames
    }

    /// Sets the control-grid period (in frames, clamped to
    /// [`MIN_AUTOMATION_CONTROL_FRAMES`]..=[`MAX_AUTOMATION_CONTROL_FRAMES`]) used to sub-slice
    /// audio blocks while automation curves up to [`FAST_AUTOMATION_MAX_BEATS`] are active.
    ///
    /// Embedded game engines rendering 256-frame blocks of slow ambient/engine automation can set
    /// `256` to evaluate automation once per aligned block (1 engine pass instead of 8, ~187.5 Hz
    /// at 48 kHz). Outer [`Self::process`] and [`Self::render_interleaved_into`] calls still chunk
    /// at 256 frames (while larger streaming stem windows up to [`MAX_AUTOMATION_CONTROL_FRAMES`]
    /// honor the full grid). Sample-accurate event and parameter-lock boundaries are always
    /// preserved. Studio default is [`FAST_AUTOMATION_CONTROL_FRAMES`] (`32`).
    pub const fn set_automation_control_frames(&mut self, frames: usize) {
        self.automation_control_frames = if frames < MIN_AUTOMATION_CONTROL_FRAMES {
            MIN_AUTOMATION_CONTROL_FRAMES
        } else if frames > MAX_AUTOMATION_CONTROL_FRAMES {
            MAX_AUTOMATION_CONTROL_FRAMES
        } else {
            frames
        };
    }

    /// Beats advanced by rendering `frames` samples at `beats_per_sec`.
    #[must_use]
    pub(crate) fn frames_to_beats(&self, frames: usize, beats_per_sec: f64) -> f64 {
        (frames as f64 / f64::from(self.sample_rate)) * beats_per_sec
    }

    /// Rounded sample offset of `event_beat` relative to the current transport position.
    #[must_use]
    pub(crate) fn event_sample_offset(&self, event_beat: f64, beats_per_sec: f64) -> f64 {
        (((event_beat - self.current_beat).max(0.0) / beats_per_sec) * f64::from(self.sample_rate))
            .round()
    }

    /// Frames to render in the next engine pass (`1..=frames`).
    ///
    /// The pass ends at the first parameter-changing event after the pass start, or at the next
    /// control-grid point while a short automation curve is active, whichever comes first.
    #[must_use]
    pub(crate) fn next_control_pass_frames(&self, frames: usize, beats_per_sec: f64) -> usize {
        if frames <= 1 {
            return frames.max(1);
        }
        let block_end_beat = self.current_beat + self.frames_to_beats(frames, beats_per_sec);
        let grid = self.frames_until_control_grid();
        let mut limit = if grid < frames && self.has_fast_automation(block_end_beat) {
            grid
        } else {
            frames
        };

        if let Some((swap_beat, _, _)) = &self.pending_quantized_events
            && *swap_beat > self.current_beat + 1e-6
            && *swap_beat <= block_end_beat + 1e-6
        {
            let swap_offset = self.event_sample_offset(*swap_beat, beats_per_sec);
            if swap_offset >= 1.0 && (swap_offset as usize) < limit {
                limit = swap_offset as usize;
            }
        }

        for event in self.sorted_events.get(self.next_event_idx..).unwrap_or(&[]) {
            if event.time_in_beats > block_end_beat {
                break;
            }
            if !self.event_needs_pass_boundary(event) {
                continue;
            }
            let offset = self.event_sample_offset(event.time_in_beats, beats_per_sec);
            if offset >= limit as f64 {
                break;
            }
            if offset >= 1.0 {
                limit = offset as usize;
                break;
            }
        }
        limit
    }

    /// Frames from the absolute sample clock to the next fast-automation control-grid point.
    const fn frames_until_control_grid(&self) -> usize {
        let clamped = if self.automation_control_frames < MIN_AUTOMATION_CONTROL_FRAMES {
            MIN_AUTOMATION_CONTROL_FRAMES
        } else {
            self.automation_control_frames
        };
        let period = clamped as u64;
        (period - self.rendered_frames % period) as usize
    }

    /// True when a curve no longer than [`FAST_AUTOMATION_MAX_BEATS`] drives a parameter
    /// anywhere inside `[current_beat, block_end_beat]`.
    fn has_fast_automation(&self, block_end_beat: f64) -> bool {
        self.automations.iter().any(|curve| {
            block_end_beat >= curve.start_beat
                && self.current_beat <= curve.end_beat
                && self.current_beat < curve.superseded_at_beat
                && curve.end_beat - curve.start_beat <= FAST_AUTOMATION_MAX_BEATS
        })
    }

    /// True when dispatching `event` sends node parameter updates (`UpdateParam` / `SendMessage`)
    /// that must take effect at the event's exact sample rather than at the start of the outer block.
    fn event_needs_pass_boundary(&self, event: &ScheduledEvent) -> bool {
        if event.event_type == EVENT_AUTOMATE
            || event.event_type == EVENT_SIDECHAIN
            || event.event_type == "load_voice_phrase"
            || event_has_parameter_locks(&event.params)
        {
            return true;
        }
        if matches!(
            event.event_type.as_str(),
            EVENT_NOTE_ON | "play_chord" | "chords"
        ) {
            let target_has_active_step_locks = self
                .name_to_node_id
                .get(&event.target_id)
                .is_some_and(|&nid| {
                    self.active_step_locks
                        .iter()
                        .any(|(locked_nid, _)| *locked_nid == nid)
                });
            return target_has_active_step_locks
                || self.voice_node_slice_info(&event.target_id).is_some()
                || self
                    .voice_node_phrase_legato_info(&event.target_id)
                    .is_some();
        }
        false
    }

    /// Emits sample-timed MPE pitch-bend points for every active glide inside the next `frames`.
    ///
    /// Points are spaced [`GLIDE_BEND_INTERVAL_FRAMES`] apart on the absolute sample clock and
    /// delivered as timed MIDI, so glides never force extra engine passes.
    pub(crate) fn evaluate_active_glides(&mut self, frames: usize, beats_per_sec: f64) {
        if self.active_glides.is_empty() || frames == 0 {
            return;
        }
        let interval = GLIDE_BEND_INTERVAL_FRAMES as u64;
        let first_point = ((interval - self.rendered_frames % interval) % interval) as usize;
        let start_beat = self.current_beat;
        let beats_per_frame = self.frames_to_beats(1, beats_per_sec);
        let sender = self.context.command_sender();

        for glide in &mut self.active_glides {
            if glide.completed {
                continue;
            }
            let mut frame = first_point;
            while frame < frames && !glide.completed {
                let beat = start_beat + frame as f64 * beats_per_frame;
                if beat >= glide.start_beat {
                    let span = (glide.end_beat - glide.start_beat).max(f64::EPSILON);
                    let progress = ((beat - glide.start_beat) / span).clamp(0.0, 1.0) as f32;
                    let pitch = glide.from_midi + (glide.to_midi - glide.from_midi) * progress;
                    let bend = ((pitch - glide.base_midi) / MPE_DEFAULT_BEND_RANGE_SEMITONES)
                        .clamp(-1.0, 1.0);
                    send_audio_command!(
                        sender,
                        AudioCommand::InjectMidiEvent(
                            glide.node_id,
                            TimedMidiEvent {
                                timing: frame as u32,
                                event: MidiEvent::PitchBend {
                                    channel: glide.channel,
                                    value: bend,
                                },
                            },
                        ),
                        "process_block:NoteGlideStep"
                    );
                    glide.completed = beat >= glide.end_beat;
                }
                frame += GLIDE_BEND_INTERVAL_FRAMES;
            }
        }
    }

    /// Dispatches an automation event, applying parameter interpolation.
    pub(crate) fn dispatch_automate_event(&mut self, _sample_offset: u32) {
        let cached_match = self.sorted_events.get(self.next_event_idx).and_then(|ev| {
            if !self.name_to_node_id.contains_key(&ev.target_id) {
                return None;
            }
            let parameter = ev
                .params
                .get(PARAM_PARAMETER)
                .and_then(serde_json::Value::as_str)
                .unwrap_or(PARAM_CUTOFF);
            let start_beat = ev
                .params
                .get(PARAM_START_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ev.time_in_beats);
            let end_beat = ev
                .params
                .get(PARAM_END_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(start_beat + 16.0);
            let is_db_unit =
                ev.params.get("unit").and_then(serde_json::Value::as_str) == Some("db");
            let curve_idx = self.automations.iter().position(|auto| {
                auto.target_id == ev.target_id
                    && auto.parameter == parameter
                    && (auto.start_beat - start_beat).abs() < 1e-4
                    && (auto.end_beat - end_beat).abs() < 1e-4
            })?;
            Some((curve_idx, is_db_unit))
        });
        if let Some((curve_idx, is_db_unit)) = cached_match
            && self.try_dispatch_cached_automate_event(curve_idx, is_db_unit)
        {
            return;
        }

        let dispatched = {
            let Some(ev) = self.sorted_events.get(self.next_event_idx) else {
                return;
            };
            let parameter = ev
                .params
                .get(PARAM_PARAMETER)
                .and_then(serde_json::Value::as_str)
                .unwrap_or(PARAM_CUTOFF);
            let from = ev
                .params
                .get(PARAM_FROM)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(200.0) as f32;
            let to = ev
                .params
                .get(PARAM_TO)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(2000.0) as f32;
            let start_beat = ev
                .params
                .get(PARAM_START_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ev.time_in_beats);
            let end_beat = ev
                .params
                .get(PARAM_END_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(start_beat + 16.0);

            self.name_to_node_id.get(&ev.target_id).map(|&node_id| {
                let empty_params = HashMap::new();
                let (tgt_module, node_params) = self
                    .current_graph
                    .as_ref()
                    .and_then(|g| g.nodes.get(&ev.target_id))
                    .map_or(("", &empty_params), |n| (n.module_type.as_str(), &n.params));
                let canonical = resolve_canonical_module(tgt_module);
                let is_db_unit =
                    ev.params.get("unit").and_then(serde_json::Value::as_str) == Some("db");

                let raw_val = self
                    .automations
                    .iter()
                    .find(|auto| {
                        auto.target_id == ev.target_id
                            && auto.parameter == parameter
                            && (auto.start_beat - start_beat).abs() < 1e-4
                            && (auto.end_beat - end_beat).abs() < 1e-4
                    })
                    .map_or_else(
                        || {
                            super::types::parse_automation_event(ev).map_or_else(
                                || {
                                    let dur = (end_beat - start_beat).max(0.0001);
                                    let progress = ((self.current_beat - start_beat) / dur)
                                        .clamp(0.0, 1.0)
                                        as f32;
                                    from + (to - from) * progress
                                },
                                |curve| curve.value_at_beat(self.current_beat),
                            )
                        },
                        |auto| auto.value_at_beat(self.current_beat),
                    );
                let val = if is_db_unit {
                    crate::automation_shape::db_ramp_value_to_linear(raw_val)
                } else {
                    raw_val
                };
                let effective_params = self.effective_fm_node_params(
                    &ev.target_id,
                    &canonical,
                    parameter,
                    node_params,
                );
                let mut node_updates: Vec<(audio_engine::graph::NodeId, String, f32)> =
                    translate_runtime_param_updates(
                        &canonical,
                        effective_params.as_ref(),
                        parameter,
                        f64::from(val),
                    )
                    .into_iter()
                    .map(|(p, v)| (node_id, p, v))
                    .collect();
                if let Some((af_id, af_updates)) =
                    self.companion_auto_filter_updates(&ev.target_id, parameter, f64::from(val))
                {
                    node_updates.extend(af_updates.into_iter().map(|(p, v)| (af_id, p, v)));
                }
                node_updates
            })
        };

        if let Some(updates) = dispatched {
            for (target_nid, resolved_param, norm_val) in updates {
                self.locked_param_baselines
                    .insert((target_nid, resolved_param.clone()), norm_val);
                self.active_step_locks
                    .remove(&(target_nid, resolved_param.clone()));
                self.send_param_update_with_mod_maps(
                    target_nid,
                    resolved_param,
                    norm_val,
                    "process_block:UpdateParam",
                );
            }
        }
    }

    #[must_use]
    fn active_param_value_at_beat(&self, target_id: &str, names: &[&str]) -> Option<f32> {
        const BEAT_TOL: f64 = 1.0e-6;
        if let Some(auto) = self.automations.iter().rev().find(|a| {
            a.target_id == target_id
                && names.iter().any(|n| a.parameter.eq_ignore_ascii_case(n))
                && a.drives_at(self.current_beat)
        }) {
            return Some(auto.value_at_beat(self.current_beat));
        }
        let latest_ev = self.sorted_events.iter().rev().find(|ev| {
            if ev.event_type != EVENT_AUTOMATE || ev.target_id != target_id {
                return false;
            }
            let Some(p) = ev
                .params
                .get(PARAM_PARAMETER)
                .and_then(serde_json::Value::as_str)
            else {
                return false;
            };
            let s = ev
                .params
                .get(PARAM_START_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ev.time_in_beats);
            s <= self.current_beat + BEAT_TOL && names.iter().any(|n| p.eq_ignore_ascii_case(n))
        })?;
        if let Some(curve) = super::types::parse_automation_event(latest_ev) {
            Some(curve.value_at_beat(self.current_beat))
        } else {
            latest_ev
                .params
                .get(PARAM_TO)
                .and_then(serde_json::Value::as_f64)
                .map(|v| v as f32)
        }
    }

    #[must_use]
    pub(super) fn effective_fm_node_params<'a>(
        &self,
        target_id: &str,
        canonical: &str,
        parameter: &str,
        base_params: &'a HashMap<String, serde_json::Value>,
    ) -> Cow<'a, HashMap<String, serde_json::Value>> {
        if canonical != crate::types::constants::MODULE_FM
            || !matches!(
                parameter.trim().to_ascii_lowercase().as_str(),
                "algo" | "algorithm" | "index" | "mod_index" | "fm_depth" | "depth"
            )
        {
            return Cow::Borrowed(base_params);
        }
        let node_id_opt = self.name_to_node_id.get(target_id).copied().or_else(|| {
            self.name_to_node_id
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(target_id))
                .map(|(_, &id)| id)
        });

        let algo_val_opt = self
            .automations
            .iter()
            .rev()
            .find(|a| {
                a.target_id.eq_ignore_ascii_case(target_id)
                    && matches!(
                        a.parameter.to_ascii_lowercase().as_str(),
                        "algo" | "algorithm"
                    )
                    && a.drives_at(self.current_beat)
            })
            .map(|auto| auto.value_at_beat(self.current_beat))
            .or_else(|| {
                node_id_opt.and_then(|nid| {
                    self.locked_param_baselines
                        .get(&(nid, String::from("algo")))
                        .copied()
                })
            })
            .or_else(|| self.active_param_value_at_beat(target_id, &["algo", "algorithm"]));

        let idx_val_opt = self
            .automations
            .iter()
            .rev()
            .find(|a| {
                a.target_id.eq_ignore_ascii_case(target_id)
                    && matches!(
                        a.parameter.to_ascii_lowercase().as_str(),
                        "fm_depth" | "index" | "mod_index" | "depth"
                    )
                    && a.drives_at(self.current_beat)
            })
            .map(|auto| auto.value_at_beat(self.current_beat))
            .or_else(|| {
                node_id_opt.and_then(|nid| {
                    self.locked_param_baselines
                        .get(&(nid, String::from("fm_depth")))
                        .copied()
                })
            })
            .or_else(|| {
                self.active_param_value_at_beat(
                    target_id,
                    &["fm_depth", "index", "mod_index", "depth"],
                )
            });

        let mut merged = base_params.clone();
        if let Some(algo_val) = algo_val_opt {
            merged.remove("algorithm");
            merged.insert(
                String::from("algo"),
                serde_json::Value::from(f64::from(algo_val)),
            );
        }
        if let Some(idx_val) = idx_val_opt {
            merged.remove("index");
            merged.remove("mod_index");
            merged.remove("depth");
            merged.insert(
                String::from("fm_depth"),
                serde_json::Value::from(f64::from(idx_val)),
            );
        }
        Cow::Owned(merged)
    }

    /// Dispatches a sidechain event, setting the depth parameter.
    pub(crate) fn dispatch_sidechain_event(&self) {
        let Some(ev) = self.sorted_events.get(self.next_event_idx) else {
            return;
        };
        let depth = ev
            .params
            .get(PARAM_DEPTH)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.85) as f32;
        if let Some(&node_id) = self.name_to_node_id.get(&ev.target_id) {
            self.send_param_update_with_mod_maps(
                node_id,
                String::from(PARAM_DEPTH),
                depth,
                "process_block:Sidechain",
            );
        }
    }

    /// Evaluates active automation curves and applies interpolated parameter values.
    pub(crate) fn evaluate_automation_curves(&mut self) {
        if self.automations.is_empty() {
            self.sync_engine_transport();
            return;
        }
        if self.automation_dispatch_cache.len() != self.automations.len() {
            self.automation_dispatch_cache
                .resize_with(self.automations.len(), || None);
        }
        let mut next_bpm: Option<f64> = None;
        let mut dynamic_updates: Vec<(audio_engine::graph::NodeId, String, f32)> = Vec::new();
        let mut static_updates = core::mem::take(&mut self.automation_static_scratch);
        static_updates.clear();

        for idx in 0..self.automations.len() {
            if !self.automations[idx].drives_at(self.current_beat) {
                continue;
            }
            let raw_val = self.automations[idx].value_at_beat(self.current_beat);
            let val = if self.automations[idx].is_db {
                crate::automation_shape::db_ramp_value_to_linear(raw_val)
            } else {
                raw_val
            };
            let needs_build = match &self.automation_dispatch_cache[idx] {
                Some(entry) => !entry.matches(self.graph_epoch, &self.automations[idx]),
                None => true,
            };
            if needs_build {
                let built = self.build_cached_automation_dispatch(&self.automations[idx]);
                self.automation_dispatch_cache[idx] = Some(built);
            }
            let Some(entry) = self.automation_dispatch_cache[idx].as_ref() else {
                continue;
            };
            if entry.is_bpm_target && val > 1.0 {
                next_bpm = Some(f64::from(val));
            }
            if entry.use_dynamic_fallback {
                let auto = &self.automations[idx];
                if let Some(&node_id) = self.name_to_node_id.get(&auto.target_id) {
                    let empty_params = HashMap::new();
                    let (tgt_module, node_params) = self
                        .current_graph
                        .as_ref()
                        .and_then(|g| g.nodes.get(&auto.target_id))
                        .map_or(("", &empty_params), |n| (n.module_type.as_str(), &n.params));
                    let canonical = resolve_canonical_module(tgt_module);
                    let effective_params = self.effective_fm_node_params(
                        &auto.target_id,
                        &canonical,
                        &auto.parameter,
                        node_params,
                    );
                    let updates = translate_runtime_param_updates(
                        &canonical,
                        effective_params.as_ref(),
                        &auto.parameter,
                        f64::from(val),
                    );
                    for (resolved_param, norm_val) in updates {
                        dynamic_updates.push((node_id, resolved_param, norm_val));
                    }
                }
                if let Some((af_id, af_updates)) = self.companion_auto_filter_updates(
                    &auto.target_id,
                    &auto.parameter,
                    f64::from(val),
                ) {
                    for (resolved_param, norm_val) in af_updates {
                        dynamic_updates.push((af_id, resolved_param, norm_val));
                    }
                }
            } else {
                for (slot_idx, slot) in entry.static_targets.iter().enumerate() {
                    if let Some(target) = slot {
                        let norm_val = target.scale_value(f64::from(val));
                        static_updates.push((idx, slot_idx, norm_val));
                    }
                }
            }
        }

        for &(curve_idx, slot_idx, norm_val) in &static_updates {
            self.apply_static_automation_slot(
                curve_idx,
                slot_idx,
                norm_val,
                false,
                "process_block:Automation",
            );
        }
        self.automation_static_scratch = static_updates;

        for (node_id, resolved_param, norm_val) in dynamic_updates {
            self.locked_param_baselines
                .insert((node_id, resolved_param.clone()), norm_val);
            self.send_param_update_with_mod_maps(
                node_id,
                resolved_param,
                norm_val,
                "process_block:Automation",
            );
        }
        if let Some(bpm) = next_bpm {
            self.bpm = bpm;
        }
        self.sync_engine_transport();
    }

    #[must_use]
    pub(super) fn companion_auto_filter_updates(
        &self,
        target_name: &str,
        raw_param: &str,
        val: f64,
    ) -> Option<(audio_engine::graph::NodeId, Vec<(String, f32)>)> {
        let mapped_param = match raw_param.trim().to_ascii_lowercase().as_str() {
            "cutoff" | "cut" | "lpf" => PARAM_CUTOFF,
            "res" | "resonance" => PARAM_RESONANCE,
            "drive" | "drv" => PARAM_DRIVE,
            _ => return None,
        };
        if target_name.ends_with(crate::evaluator::AUTO_FILTER_SUFFIX) {
            return None;
        }
        let lookup_af = |stem: &str| -> Option<(String, audio_engine::graph::NodeId)> {
            let cand = alloc::format!("{stem}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
            let nid = self.name_to_node_id.get(&cand).copied().or_else(|| {
                self.name_to_node_id
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&cand))
                    .map(|(_, &id)| id)
            })?;
            Some((cand, nid))
        };
        let (auto_filter_name, auto_filter_id) = lookup_af(target_name).or_else(|| {
            let g = self.current_graph.as_ref()?;
            if let Some(target_cfg) = g.nodes.get(target_name) {
                let target_canon = resolve_canonical_module(&target_cfg.module_type);
                if !translate_runtime_param_updates(
                    &target_canon,
                    &target_cfg.params,
                    mapped_param,
                    val,
                )
                .is_empty()
                {
                    return None;
                }
            }
            let root = crate::evaluator::routing_graph::find_root_generator(
                target_name,
                &g.nodes,
                &g.connections,
            );
            (root != target_name).then(|| lookup_af(&root)).flatten()
        })?;
        let empty_params = HashMap::new();
        let filter_params = self
            .current_graph
            .as_ref()
            .and_then(|g| g.nodes.get(&auto_filter_name))
            .map_or(&empty_params, |n| &n.params);
        let updates = translate_runtime_param_updates(
            crate::types::constants::MODULE_LADDER_FILTER,
            filter_params,
            mapped_param,
            val,
        );
        (!updates.is_empty()).then_some((auto_filter_id, updates))
    }

    pub(crate) const fn invalidate_sorted_events_cache(&mut self) {
        self.sorted_events_cache_sig = (0, 0, u64::MAX);
    }

    pub(crate) fn sorted_events_has_automate_snapshot(&self) -> bool {
        let sig = (
            self.sorted_events.as_ptr() as usize,
            self.sorted_events.len(),
            self.graph_epoch,
        );
        if self.sorted_events_cache_sig == sig {
            self.sorted_events_has_automate
        } else {
            self.sorted_events
                .iter()
                .any(|ev| ev.event_type == crate::types::constants::EVENT_AUTOMATE)
        }
    }

    pub(crate) fn refresh_sorted_events_cache_if_needed(&mut self) {
        const LOOP_TILE_EPS: f64 = 1.0e-6;
        let sig = (
            self.sorted_events.as_ptr() as usize,
            self.sorted_events.len(),
            self.graph_epoch,
        );
        if self.sorted_events_cache_sig == sig {
            return;
        }
        let mut has_automate = false;
        let mut has_unexpanded_loops = false;
        for ev in &self.sorted_events {
            if !has_automate && ev.event_type == crate::types::constants::EVENT_AUTOMATE {
                has_automate = true;
            }
            if !has_unexpanded_loops
                && ev.event_type == EVENT_NOTE_ON
                && ev
                    .params
                    .get("loop")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|l| {
                        let d = ev
                            .params
                            .get(PARAM_DURATION_BEATS)
                            .and_then(serde_json::Value::as_f64)
                            .unwrap_or(0.0);
                        l > LOOP_TILE_EPS && d > l + LOOP_TILE_EPS
                    })
            {
                has_unexpanded_loops = true;
            }
            if has_automate && has_unexpanded_loops {
                break;
            }
        }
        self.sorted_events_has_automate = has_automate;
        self.sorted_events_has_unexpanded_loops = has_unexpanded_loops;
        self.sorted_events_cache_sig = sig;
    }

    pub(crate) fn has_automate_events(&mut self) -> bool {
        self.refresh_sorted_events_cache_if_needed();
        self.sorted_events_has_automate
    }

    /// Tiles `note_on` audio clip events carrying `"loop"` across their `[start .. start + duration_beats)` span.
    pub(super) fn expand_looped_audio_clip_events_if_needed(&mut self) {
        const LOOP_TILE_EPS: f64 = 1.0e-6;

        self.refresh_sorted_events_cache_if_needed();
        if !self.sorted_events_has_unexpanded_loops {
            return;
        }
        let prev = core::mem::take(&mut self.sorted_events);
        let mut rebuilt = Vec::with_capacity(prev.len() * 2);
        for ev in prev {
            let loop_opt = ev.params.get("loop").and_then(serde_json::Value::as_f64);
            if ev.event_type == crate::types::constants::EVENT_NOTE_OFF
                && loop_opt.is_some_and(|l| {
                    let d = ev
                        .params
                        .get("duration")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0);
                    l > LOOP_TILE_EPS && d > l + LOOP_TILE_EPS
                })
            {
                continue;
            }
            if ev.event_type == EVENT_NOTE_ON
                && let Some(loop_beats) = loop_opt
                && loop_beats > LOOP_TILE_EPS
            {
                let total_dur = ev
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                if total_dur > loop_beats + LOOP_TILE_EPS {
                    Self::push_tiled_loop_note_events(&ev, total_dur, loop_beats, &mut rebuilt);
                    continue;
                }
            }
            rebuilt.push(ev);
        }
        rebuilt.sort_by(|a, b| {
            a.time_in_beats.total_cmp(&b.time_in_beats).then_with(|| {
                runtime_event_phase_rank(&a.event_type)
                    .cmp(&runtime_event_phase_rank(&b.event_type))
            })
        });
        self.next_event_idx =
            rebuilt.partition_point(|e| e.time_in_beats < self.current_beat - LOOP_TILE_EPS);
        self.sorted_events = rebuilt;
        self.invalidate_sorted_events_cache();
    }

    fn push_tiled_loop_note_events(
        ev: &ScheduledEvent,
        total_dur: f64,
        loop_beats: f64,
        rebuilt: &mut Vec<ScheduledEvent>,
    ) {
        const LOOP_TILE_EPS: f64 = 1.0e-6;
        const MIN_TILE_COUNT: f64 = 1.0;

        let tile_count = libm::ceil((total_dur - LOOP_TILE_EPS).max(LOOP_TILE_EPS) / loop_beats)
            .max(MIN_TILE_COUNT) as usize;
        for tile_idx in 0..tile_count {
            let cursor = (tile_idx as f64) * loop_beats;
            if cursor >= total_dur - LOOP_TILE_EPS {
                break;
            }
            let tile_dur = (total_dur - cursor).min(loop_beats);
            let tile_start = ev.time_in_beats + cursor;
            let mut on_params = ev.params.clone();
            on_params.remove("loop");
            on_params.insert(String::from("duration"), serde_json::Value::from(tile_dur));
            on_params.insert(
                String::from(PARAM_DURATION_BEATS),
                serde_json::Value::from(tile_dur),
            );
            if tile_idx > 0 {
                on_params.remove("fade_in");
            }
            if tile_idx + 1 < tile_count {
                on_params.remove("fade_out");
            }
            let mut off_params = on_params.clone();
            off_params.remove(PARAM_DURATION_BEATS);
            rebuilt.push(ScheduledEvent {
                time_in_beats: tile_start,
                target_id: ev.target_id.clone(),
                event_type: String::from(EVENT_NOTE_ON),
                params: on_params,
                source_spans: ev.source_spans.clone(),
            });
            rebuilt.push(ScheduledEvent {
                time_in_beats: tile_start + tile_dur,
                target_id: ev.target_id.clone(),
                event_type: String::from(crate::types::constants::EVENT_NOTE_OFF),
                params: off_params,
                source_spans: Vec::new(),
            });
        }
    }

    /// Synchronizes the underlying `audio_engine` [`Transport`] with [`AudioRuntime`]'s
    /// authoritative tempo, play state, beat position, and sample counter (`F6.1`).
    pub(crate) const fn sync_engine_transport(&mut self) {
        self.context.state.transport.bpm = self.bpm as f32;
        self.context.state.transport.playing = self.is_running;
        self.context.state.transport.position = self.current_beat;
        self.context.state.transport.position_samples = self.rendered_frames as i64;
    }

    /// Checks in $O(\log N)$ time via binary search whether `sorted` already contains `ev`.
    #[must_use]
    pub(crate) fn contains_matching_event(sorted: &[ScheduledEvent], ev: &ScheduledEvent) -> bool {
        let start = sorted.partition_point(|c| c.time_in_beats < ev.time_in_beats - 1e-6);
        sorted[start..]
            .iter()
            .take_while(|c| c.time_in_beats <= ev.time_in_beats + 1e-6)
            .any(|c| {
                c.target_id == ev.target_id
                    && c.event_type == ev.event_type
                    && c.params == ev.params
            })
    }

    /// Promotes `pending_quantized_events` into `sorted_events` and `automations` once `current_beat`
    /// reaches `next_swap_beat` or when wrapping at a loop boundary (`force_on_loop_wrap == true`).
    pub fn commit_pending_quantized_events_if_due(&mut self, force_on_loop_wrap: bool) -> bool {
        const BOUNDARY_SYNC_EPS: f64 = 1.0e-6;

        if !force_on_loop_wrap
            && self.is_running
            && self.context.state.transport.position_samples > self.rendered_frames as i64
            && self.automations.iter().any(|lane| {
                (lane.superseded_at_beat - self.current_beat).abs() <= BOUNDARY_SYNC_EPS
                    && self.automations.iter().any(|resumed| {
                        !matches!(
                            resumed.shape,
                            crate::automation_shape::AutomationShape::Step
                        ) && (resumed.start_beat - self.current_beat).abs() <= BOUNDARY_SYNC_EPS
                            && resumed.drives_at(self.current_beat)
                    })
            })
        {
            self.evaluate_automation_curves();
            let cmd_rx = self.context.command_sender().receiver();
            let prev_rt = self.context.state.realtime_safety_checks;
            self.context.state.realtime_safety_checks = false;
            self.context.state.process_incoming_commands(&cmd_rx);
            self.context.state.realtime_safety_checks = prev_rt;
        }

        let due = self
            .pending_quantized_events
            .as_ref()
            .is_some_and(|(swap_beat, _, _)| {
                force_on_loop_wrap || self.current_beat >= *swap_beat - 1e-6
            });
        if !due {
            return false;
        }
        let Some((swap_beat, mut full_events, new_automations)) =
            self.pending_quantized_events.take()
        else {
            return false;
        };
        self.automations = new_automations;
        self.automation_epoch = self.automation_epoch.wrapping_add(1);
        self.automation_dispatch_cache.clear();
        if !force_on_loop_wrap {
            let mut appended_release = false;
            for ev in self.sorted_events.iter().skip(self.next_event_idx) {
                if ev.time_in_beats >= self.current_beat - 1e-6
                    && ev.is_release()
                    && !Self::contains_matching_event(&full_events, ev)
                {
                    full_events.push(ev.clone());
                    appended_release = true;
                }
            }
            if appended_release {
                full_events.sort_by(|a, b| {
                    a.time_in_beats.total_cmp(&b.time_in_beats).then_with(|| {
                        runtime_event_phase_rank(&a.event_type)
                            .cmp(&runtime_event_phase_rank(&b.event_type))
                    })
                });
            }
        }
        self.next_event_idx =
            full_events.partition_point(|ev| ev.time_in_beats < self.current_beat - 1e-6);
        self.sorted_events = full_events;
        self.invalidate_sorted_events_cache();
        self.expand_looped_audio_clip_events_if_needed();
        if !force_on_loop_wrap {
            let eff_swap_beat = self.current_beat.max(swap_beat);
            self.sync_prerolled_voice_phrases_at_boundary(eff_swap_beat, 0, false);
        }
        true
    }
}
