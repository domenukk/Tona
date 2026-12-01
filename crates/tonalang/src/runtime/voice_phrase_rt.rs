//! Pre-staged zero-RT-allocation `Voice(...)` phrase table and deterministic cold/warm/sliced
//! transport seek state synchronization (`AudioRuntime`).

use alloc::{string::String, sync::Arc, vec::Vec};

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    graph::{GraphMessage, NodeId},
    modules::sequencer::engine::SequencerEngine,
};

use super::{
    AudioRuntime, SAMPLER_SLICE_BASE_NOTE,
    control_slicing::{count_sliced_voice_notes_in_slice, reconstruct_pitched_legato_window},
    voice_and_pitch_lock::node_id_key,
};
use crate::types::{
    AudioNodeConfig, ScheduledEvent,
    constants::{EVENT_NOTE_ON, PARAM_SAMPLE, PARAM_SLICE_COUNT},
};

const MIN_EFFECTIVE_BPM: f64 = 20.0;
const MIN_PLL_RATIO: f64 = 0.25;
const SECONDS_PER_MINUTE: f64 = 60.0;
const MIN_REMAINING_PHRASE_SECS: f64 = 0.005;
const MAX_RESUME_START_RATIO: f64 = 0.9999;
const MIN_ACTIVE_PHRASE_BEATS: f64 = 0.25;
const DEFAULT_LEGATO_BAR_BEATS: f64 = 4.0;
const BEAT_MATCH_EPS: f64 = 1.0e-6;
const PREROLL_MATCH_EPS: f64 = 1.0e-4;
const PRE_PITCHED_SAMPLER_VEL: f32 = 0.85;
const PITCHED_RESUME_SAMPLER_VEL: f32 = 0.90;
const RT_VOICE_NODE_BATCH: usize = 32;
const MAX_PRECOMPUTED_VOICE_PHRASES: usize = 256;
/// End-of-phrase guard (`1e-3` beats, `< MIN_LYRIC_STEP_BEATS = 0.01`) preventing near-end syllable re-triggers.
pub const PHRASE_ACTIVE_END_EPS: f64 = 1.0e-3;
pub const PITCHED_LEGATO_RELEASE_TOL_BEATS: f64 = 0.65;
pub const EVENT_LOAD_VOICE_PHRASE: &str = "load_voice_phrase";
pub const PARAM_VOICE_DURATION_SECS: &str = "voice_duration_secs";
pub const PARAM_VOICE_PREROLL_SECS: &str = "voice_preroll_secs";
pub const PARAM_VOICE_START_OFFSET_SECS: &str = "voice_start_offset_secs";

#[inline]
#[must_use]
fn param_bool(params: &hashbrown::HashMap<String, serde_json::Value>, key: &str) -> bool {
    params
        .get(key)
        .and_then(serde_json::Value::as_bool)
        .is_some_and(|flag| flag)
}

#[inline]
#[must_use]
fn param_f64(
    params: &hashbrown::HashMap<String, serde_json::Value>,
    key: &str,
    default: f64,
) -> f64 {
    params
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(default)
}

#[inline]
#[must_use]
fn param_slice_count(params: &hashbrown::HashMap<String, serde_json::Value>) -> usize {
    params
        .get(PARAM_SLICE_COUNT)
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_f64().map(|f| libm::round(f).max(1.0) as u64))
        })
        .unwrap_or(1)
        .max(1) as usize
}

/// Converts an elapsed playback offset in seconds into a frame-quantized normalized
/// `CC_SAMPLE_START_OFFSET` ratio (`[0.0, 0.9999]`), or `None` when past the playable buffer tail.
#[inline]
#[must_use]
pub fn phrase_start_ratio_from_elapsed_secs(
    elapsed_secs: f64,
    buf_secs: f64,
    sample_rate: f32,
) -> Option<f32> {
    if buf_secs <= 1.0e-4 || elapsed_secs + MIN_REMAINING_PHRASE_SECS >= buf_secs {
        return None;
    }
    let sr = f64::from(sample_rate.max(1.0));
    let total_frames = libm::round(buf_secs * sr).max(1.0);
    let skip_frames = libm::round(elapsed_secs.max(0.0) * sr).clamp(0.0, total_frames - 1.0);
    Some((skip_frames / total_frames).clamp(0.0, MAX_RESUME_START_RATIO) as f32)
}

#[inline]
#[must_use]
pub fn compute_legato_phrase_beats(raw_beats: f64, is_pre_pitched: bool) -> f64 {
    if is_pre_pitched {
        raw_beats.max(MIN_ACTIVE_PHRASE_BEATS)
    } else {
        libm::ceil(raw_beats / DEFAULT_LEGATO_BAR_BEATS).max(1.0) * DEFAULT_LEGATO_BAR_BEATS
    }
}

/// Pre-allocated `"load_voice_phrase"` payload keyed by `sample_ref` (`String`) so
/// `dispatch_load_voice_phrase` inside live `process()` performs **0 heap allocations** and
/// remains valid across `ensure_events_cover_duration` beat tiling, quantized hot-reload, and morphs.
#[derive(Debug, Clone)]
pub struct PrecomputedVoicePhraseLoad {
    pub sample_key: Arc<str>,
    pub pcm_arc: Arc<Vec<f32>>,
    pub sample_rate: f32,
    pub channels: usize,
    pub base_midi: f32,
    pub duration_secs: f64,
    pub buf_duration_secs: f64,
    pub preroll_secs: f64,
    pub phrase_legato: bool,
    pub slice_count: usize,
}

/// Pre-allocated per-node `Voice(...)` runtime metadata updated in-place without JSON/String allocs.
#[derive(Debug, Clone)]
pub struct VoiceNodeRuntimeState {
    pub node_name: String,
    pub phrase_legato: bool,
    pub voice_syllables: bool,
    pub duration_secs: f64,
    pub buf_duration_secs: f64,
    pub sample_rate: f32,
    pub base_midi: f32,
    pub slice_count: usize,
    /// Shared identity of the sample currently loaded on this `Sampler` node (`0` RT alloc swap).
    pub last_loaded_sample_key: Option<Arc<str>>,
    /// Shared identity of the node's initial graph sample for full-song loop wraps to beat `0`.
    pub initial_sample_key: Option<Arc<str>>,
    /// Start beat of the currently active legato phrase window (`-1.0` when idle).
    pub window_start_beat: f64,
    /// Set by cold `seek_to_beat` when landing inside `(phrase_start_beat, phrase_end_beat)` so the
    /// next in-phrase `NoteOn` starts at the exact elapsed sample offset and anchors `active_until`.
    pub pending_seek_phrase_anchor: Option<(f64, f64)>,
}

impl VoiceNodeRuntimeState {
    #[must_use]
    fn new(
        node_name: String,
        (phrase_legato, voice_syllables, slice_count): (bool, bool, usize),
        (duration_secs, buf_duration_secs, sample_rate, base_midi): (f64, f64, f32, f32),
        initial_key: Option<Arc<str>>,
        mark_loaded: bool,
    ) -> Self {
        let last_loaded_sample_key = if mark_loaded {
            initial_key.clone()
        } else {
            None
        };
        Self {
            node_name,
            phrase_legato,
            voice_syllables,
            duration_secs,
            buf_duration_secs,
            sample_rate,
            base_midi,
            slice_count,
            last_loaded_sample_key,
            initial_sample_key: initial_key,
            window_start_beat: -1.0,
            pending_seek_phrase_anchor: None,
        }
    }
    const fn apply_meta(
        &mut self,
        phrase_legato: bool,
        slice_count: usize,
        (duration_secs, buf_duration_secs, sample_rate, base_midi): (f64, f64, f32, f32),
    ) {
        self.phrase_legato = phrase_legato;
        self.duration_secs = duration_secs;
        self.buf_duration_secs = buf_duration_secs;
        self.sample_rate = sample_rate;
        self.base_midi = base_midi;
        self.slice_count = slice_count;
    }
}

struct ResolvedVoiceSample {
    sample_key: Arc<str>,
    pcm_arc: Arc<Vec<f32>>,
    sample_rate: f32,
    channels: usize,
    buf_duration_secs: f64,
    slices_empty: bool,
}

impl ResolvedVoiceSample {
    #[must_use]
    fn into_precomputed(
        self,
        (base_midi, duration_secs, preroll_secs): (f32, f64, f64),
        phrase_legato: bool,
        slice_count: usize,
    ) -> PrecomputedVoicePhraseLoad {
        PrecomputedVoicePhraseLoad {
            sample_key: self.sample_key,
            pcm_arc: self.pcm_arc,
            sample_rate: self.sample_rate,
            channels: self.channels,
            base_midi,
            duration_secs,
            buf_duration_secs: self.buf_duration_secs,
            preroll_secs,
            phrase_legato,
            slice_count,
        }
    }
}

#[derive(Clone, Copy)]
enum VoiceSyncMode {
    LoopWrap,
    ColdSeek,
    WarmSeek(f64),
    BoundarySwap {
        sample_offset: u32,
        force_reload: bool,
    },
}

impl VoiceSyncMode {
    #[inline]
    const fn allow_off_rt_fallback(self) -> bool {
        matches!(self, Self::ColdSeek | Self::WarmSeek(_))
    }

    #[inline]
    const fn spanning_eps(self) -> Option<f64> {
        match self {
            Self::WarmSeek(eps) => Some(eps),
            Self::LoopWrap | Self::ColdSeek | Self::BoundarySwap { .. } => None,
        }
    }

    #[inline]
    const fn sample_offset(self) -> u32 {
        match self {
            Self::BoundarySwap { sample_offset, .. } => sample_offset,
            Self::LoopWrap | Self::ColdSeek | Self::WarmSeek(_) => 0,
        }
    }
}

#[derive(Clone, Copy)]
struct PhraseLoadSnapshot {
    load_idx: usize,
    load_beat: f64,
    duration_secs: f64,
    buf_duration_secs: f64,
    sample_rate: f32,
    base_midi: f32,
    preroll_secs: f64,
    phrase_legato: bool,
    slice_count: usize,
    base_skip_secs: f64,
    already_loaded: bool,
    cur_win_start: f64,
    cur_active_until: f64,
}

impl PhraseLoadSnapshot {
    #[inline]
    fn bounds(self, beats_per_sec: f64) -> (bool, f64, bool, f64) {
        let is_pre_pitched = self.base_midi <= 0.0;
        let phrase_beats =
            compute_legato_phrase_beats(self.duration_secs * beats_per_sec, is_pre_pitched);
        let preroll_end = self.load_beat + self.preroll_secs * beats_per_sec;
        (
            is_pre_pitched,
            self.load_beat + phrase_beats,
            self.preroll_secs > 1.0e-5,
            preroll_end,
        )
    }
}

#[inline]
#[must_use]
fn has_voice_load(events: &[ScheduledEvent], target: &str) -> bool {
    events
        .iter()
        .any(|ev| ev.event_type == EVENT_LOAD_VOICE_PHRASE && ev.target_id == target)
}

#[inline]
#[must_use]
fn has_note_on(events: &[ScheduledEvent], target: &str) -> bool {
    events
        .iter()
        .any(|ev| ev.event_type == EVENT_NOTE_ON && ev.target_id == target)
}

#[inline]
#[must_use]
fn rfind_voice_load(events: &[ScheduledEvent], target: &str) -> Option<usize> {
    (0..events.len()).rev().find(|&idx| {
        let ev = &events[idx];
        ev.event_type == EVENT_LOAD_VOICE_PHRASE && ev.target_id == target
    })
}

impl AudioRuntime {
    /// Unified effective transport tempo in quarter-note beats per second, honoring `audio_pll`.
    #[inline]
    #[must_use]
    pub(crate) fn effective_beats_per_sec(&self) -> f64 {
        let eff_bpm =
            self.bpm.max(MIN_EFFECTIVE_BPM) * self.audio_pll.rate_ratio().max(MIN_PLL_RATIO);
        (eff_bpm / SECONDS_PER_MINUTE).max(0.001)
    }

    fn resolve_shared_voice_sample_off_rt(&self, sample_ref: &str) -> Option<ResolvedVoiceSample> {
        let sb = self.lookup_sample_in_bank(sample_ref)?;
        let slices_empty = sb.slices.is_empty();
        if let Some(ex) = self.precomputed_voice_phrases.get(sample_ref) {
            return Some(ResolvedVoiceSample {
                sample_key: Arc::clone(&ex.sample_key),
                pcm_arc: Arc::clone(&ex.pcm_arc),
                sample_rate: ex.sample_rate.max(1.0),
                channels: ex.channels.max(1),
                buf_duration_secs: ex.buf_duration_secs,
                slices_empty,
            });
        }
        if let Some(pre) = self
            .pre_resolved_samples
            .get(sample_ref)
            .or_else(|| self.pre_resolved_samples.get(&sample_ref.to_lowercase()))
        {
            return Some(ResolvedVoiceSample {
                sample_key: Arc::clone(&pre.sample_ref),
                pcm_arc: Arc::clone(&pre.data),
                sample_rate: pre.sample_rate.max(1.0),
                channels: pre.channels.max(1),
                buf_duration_secs: pre.duration_secs,
                slices_empty,
            });
        }
        let (channels, sample_rate) = (sb.channels.max(1), sb.sample_rate.max(1.0));
        let buf_duration_secs = ((sb.data.len() / channels) as f64) / f64::from(sample_rate);
        Some(ResolvedVoiceSample {
            sample_key: Arc::from(sample_ref),
            pcm_arc: Arc::new(sb.data.clone()),
            sample_rate,
            channels,
            buf_duration_secs,
            slices_empty,
        })
    }

    #[inline]
    fn prewarm_voice_node_rt_maps(&mut self, node_id: NodeId) {
        self.voice_syllable_cursors.entry(node_id).or_insert(0);
        self.voice_phrase_active_until_beat
            .entry(node_id)
            .or_insert(-1.0);
        let mpe_key = node_id_key(node_id);
        self.mpe_allocator
            .advance_for_skipped_note(mpe_key, SAMPLER_SLICE_BASE_NOTE, -1.0);
        self.mpe_allocator
            .release_for_skipped_note(mpe_key, SAMPLER_SLICE_BASE_NOTE);
    }

    /// Builds or extends `precomputed_voice_phrases` and `voice_node_runtime_state` off the
    /// real-time thread (`load_graph`, `hot_reload_quantized`, `install_morph_timeline`).
    pub(crate) fn rebuild_precomputed_voice_phrases(
        &mut self,
        nodes: &hashbrown::HashMap<String, AudioNodeConfig>,
        events: &[ScheduledEvent],
        clear_existing: bool,
        emit_immediate_clear_slices: bool,
    ) {
        if clear_existing {
            self.precomputed_voice_phrases.clear();
            self.voice_node_runtime_state.clear();
        } else if self.precomputed_voice_phrases.len() > MAX_PRECOMPUTED_VOICE_PHRASES {
            let live = &self.voice_node_runtime_state;
            self.precomputed_voice_phrases.retain(|key, _| {
                live.values().any(|st| {
                    st.last_loaded_sample_key.as_deref() == Some(key.as_str())
                        || st.initial_sample_key.as_deref() == Some(key.as_str())
                })
            });
        }

        let mut unsliced_phrase_nodes: Vec<NodeId> = Vec::new();

        for (node_name, cfg) in nodes {
            let Some(&node_id) = self.name_to_node_id.get(node_name) else {
                continue;
            };
            let phrase_legato = param_bool(&cfg.params, "voice_phrase_legato");
            let voice_syllables = param_bool(&cfg.params, "voice_syllables");
            if !phrase_legato && !voice_syllables {
                continue;
            }
            let duration_secs = param_f64(&cfg.params, PARAM_VOICE_DURATION_SECS, 2.0).max(0.1);
            let raw_bm = param_f64(&cfg.params, "voice_base_midi", 60.0);
            let base_midi = if raw_bm <= 0.0 { -1.0 } else { raw_bm as f32 };
            let slice_count = param_slice_count(&cfg.params);
            let initial_sample = cfg
                .params
                .get(PARAM_SAMPLE)
                .and_then(serde_json::Value::as_str);
            let (initial_key, buf_duration_secs, init_sr) = if let Some(s_ref) = initial_sample
                && let Some(res) = self.resolve_shared_voice_sample_off_rt(s_ref)
            {
                let (k, bd, sr) = (
                    Arc::clone(&res.sample_key),
                    res.buf_duration_secs,
                    res.sample_rate,
                );
                self.precomputed_voice_phrases
                    .entry(String::from(s_ref))
                    .or_insert_with(|| {
                        res.into_precomputed(
                            (base_midi, duration_secs, 0.0),
                            phrase_legato,
                            slice_count,
                        )
                    });
                (Some(k), bd, sr)
            } else {
                (None, duration_secs, self.sample_rate.max(1.0))
            };
            match self.voice_node_runtime_state.get_mut(&node_id) {
                Some(existing) if !clear_existing => {
                    existing.node_name.clone_from(node_name);
                    existing.voice_syllables = voice_syllables;
                    existing.apply_meta(
                        phrase_legato,
                        slice_count,
                        (duration_secs, buf_duration_secs, init_sr, base_midi),
                    );
                    existing.initial_sample_key.clone_from(&initial_key);
                    if existing.last_loaded_sample_key.is_none() {
                        existing.last_loaded_sample_key = initial_key;
                    }
                }
                _ => {
                    self.voice_node_runtime_state.insert(
                        node_id,
                        VoiceNodeRuntimeState::new(
                            node_name.clone(),
                            (phrase_legato, voice_syllables, slice_count),
                            (duration_secs, buf_duration_secs, init_sr, base_midi),
                            initial_key,
                            true,
                        ),
                    );
                }
            }
            self.prewarm_voice_node_rt_maps(node_id);
            if phrase_legato && slice_count == 1 && !unsliced_phrase_nodes.contains(&node_id) {
                unsliced_phrase_nodes.push(node_id);
            }
        }

        for ev in events {
            if ev.event_type != EVENT_LOAD_VOICE_PHRASE {
                continue;
            }
            let (Some(&node_id), Some(sample_ref)) = (
                self.name_to_node_id.get(&ev.target_id),
                ev.params
                    .get(PARAM_SAMPLE)
                    .and_then(serde_json::Value::as_str),
            ) else {
                continue;
            };
            let Some(res) = self.resolve_shared_voice_sample_off_rt(sample_ref) else {
                continue;
            };
            let slice_count = param_slice_count(&ev.params);
            let raw_bm = param_f64(&ev.params, "voice_base_midi", 60.0);
            let base_midi = if raw_bm <= 0.0 {
                -1.0
            } else {
                libm::round(raw_bm).clamp(24.0, 96.0) as f32
            };
            let duration_secs =
                param_f64(&ev.params, PARAM_VOICE_DURATION_SECS, res.buf_duration_secs).max(0.1);
            let preroll_secs = param_f64(&ev.params, PARAM_VOICE_PREROLL_SECS, 0.0).max(0.0);
            let phrase_legato = param_bool(&ev.params, "voice_phrase_legato");
            let (buf_secs, sr, slices_empty) =
                (res.buf_duration_secs, res.sample_rate, res.slices_empty);
            let payload = res.into_precomputed(
                (base_midi, duration_secs, preroll_secs),
                phrase_legato,
                slice_count,
            );
            self.precomputed_voice_phrases
                .insert(String::from(sample_ref), payload);
            self.voice_node_runtime_state
                .entry(node_id)
                .or_insert_with(|| {
                    VoiceNodeRuntimeState::new(
                        ev.target_id.clone(),
                        (phrase_legato, !phrase_legato, slice_count),
                        (duration_secs, buf_secs, sr, base_midi),
                        None,
                        false,
                    )
                });
            self.prewarm_voice_node_rt_maps(node_id);
            if slice_count == 1 && slices_empty && !unsliced_phrase_nodes.contains(&node_id) {
                unsliced_phrase_nodes.push(node_id);
            }
        }

        if emit_immediate_clear_slices {
            let mut queued_cmds = false;
            if !unsliced_phrase_nodes.is_empty() {
                let sender = self.context.command_sender();
                for node_id in unsliced_phrase_nodes {
                    send_audio_command!(
                        sender,
                        AudioCommand::SendNodeMessage(node_id, GraphMessage::ClearSlices),
                        "rebuild_precomputed_voice_phrases:ClearSlices"
                    );
                }
                queued_cmds = true;
            }
            if self.current_beat > BEAT_MATCH_EPS {
                self.sync_prerolled_voice_phrases_at_boundary(self.current_beat, 0, false);
                queued_cmds = true;
            }
            if queued_cmds {
                let rx = self.context.command_sender().receiver();
                let prev_rt = self.context.state.realtime_safety_checks;
                self.context.state.realtime_safety_checks = false;
                self.context.state.process_incoming_commands(&rx);
                self.context.state.realtime_safety_checks = prev_rt;
            }
        }
    }

    /// Dispatches a precomputed `"load_voice_phrase"` event at `event_idx` with **0 RT heap allocations**.
    ///
    /// `allow_off_rt_fallback` is `false` on the live `process()` callback and `true` during off-RT seeks.
    pub(crate) fn dispatch_load_voice_phrase_at(
        &mut self,
        event_idx: usize,
        sample_offset: u32,
        allow_off_rt_fallback: bool,
    ) {
        self.dispatch_load_voice_phrase_inner(
            event_idx,
            sample_offset,
            allow_off_rt_fallback,
            !allow_off_rt_fallback,
        );
    }

    fn dispatch_load_voice_phrase_inner(
        &mut self,
        event_idx: usize,
        sample_offset: u32,
        allow_off_rt_fallback: bool,
        auto_trigger_preroll: bool,
    ) {
        let Some((node_id, pre, load_beat, start_offset_secs, eff_dur_secs)) =
            self.sorted_events.get(event_idx).and_then(|ev| {
                let nid = *self.name_to_node_id.get(&ev.target_id)?;
                let sample_ref = ev
                    .params
                    .get(PARAM_SAMPLE)
                    .and_then(serde_json::Value::as_str)?;
                let payload = self.precomputed_voice_phrases.get(sample_ref)?.clone();
                let skip_s = param_f64(&ev.params, PARAM_VOICE_START_OFFSET_SECS, 0.0).max(0.0);
                let dur_s = param_f64(&ev.params, PARAM_VOICE_DURATION_SECS, payload.duration_secs)
                    .max(0.1);
                Some((nid, payload, ev.time_in_beats, skip_s, dur_s))
            })
        else {
            if allow_off_rt_fallback {
                self.dispatch_load_voice_phrase_fallback_off_rt(event_idx);
            }
            return;
        };

        self.emit_precomputed_voice_load_cmd(node_id, &pre, eff_dur_secs, Some(event_idx));

        if auto_trigger_preroll
            && pre.phrase_legato
            && pre.base_midi <= 0.0
            && (pre.preroll_secs > 1.0e-5 || start_offset_secs > 1.0e-5)
        {
            let phrase_beats =
                (eff_dur_secs * self.effective_beats_per_sec()).max(MIN_ACTIVE_PHRASE_BEATS);
            let phrase_end = load_beat + phrase_beats;
            if start_offset_secs > 1.0e-5 {
                self.anchor_and_trigger_phrase_rt(
                    node_id,
                    (load_beat, phrase_end, load_beat),
                    (start_offset_secs, pre.buf_duration_secs, pre.sample_rate),
                    sample_offset,
                    true,
                );
            } else {
                if let Some(st) = self.voice_node_runtime_state.get_mut(&node_id) {
                    st.window_start_beat = load_beat;
                }
                if let Some(slot) = self.voice_phrase_active_until_beat.get_mut(&node_id) {
                    *slot = phrase_end;
                } else if allow_off_rt_fallback {
                    self.voice_phrase_active_until_beat
                        .insert(node_id, phrase_end);
                }
                self.set_voice_sampler_pitch_offset(node_id, 0.0);
                self.emit_voice_phrase_note_on_with_offset(
                    node_id,
                    load_beat,
                    sample_offset,
                    PRE_PITCHED_SAMPLER_VEL,
                    None,
                );
            }
        }
    }

    /// Emits `HardStop`, zero-allocation `GraphMessage::LoadSample`, and downstream `PitchLock`
    /// `reference_pitch` synchronization from a precomputed phrase entry (`0` RT heap allocs).
    fn emit_precomputed_voice_load_cmd(
        &mut self,
        node_id: NodeId,
        pre: &PrecomputedVoicePhraseLoad,
        eff_dur_secs: f64,
        event_idx_for_pitch_lock: Option<usize>,
    ) {
        if let Some(st) = self.voice_node_runtime_state.get_mut(&node_id) {
            st.apply_meta(
                pre.phrase_legato,
                pre.slice_count,
                (
                    eff_dur_secs,
                    pre.buf_duration_secs,
                    pre.sample_rate,
                    pre.base_midi,
                ),
            );
            st.last_loaded_sample_key = Some(Arc::clone(&pre.sample_key));
            st.window_start_beat = -1.0;
            st.pending_seek_phrase_anchor = None;
        }
        if let Some(cur) = self.voice_syllable_cursors.get_mut(&node_id) {
            *cur = 0;
        }
        if let Some(until) = self.voice_phrase_active_until_beat.get_mut(&node_id) {
            *until = -1.0;
        }

        self.release_held_phrase_mpe_channel(node_id, 0);
        let sender = self.context.command_sender();
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(node_id, GraphMessage::HardStop),
            "dispatch_load_voice_phrase:HardStop"
        );
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                GraphMessage::LoadSample {
                    note: SAMPLER_SLICE_BASE_NOTE,
                    data: Arc::clone(&pre.pcm_arc),
                    sample_rate: Some(pre.sample_rate),
                    channels: Some(pre.channels),
                    note_range: Some((0, 127)),
                    velocity_range: None,
                    base_bpm: None,
                    layer: 0,
                },
            ),
            "dispatch_load_voice_phrase:LoadSampleZeroAlloc"
        );

        if self.has_any_pitch_lock_node {
            let chain_opt = event_idx_for_pitch_lock
                .and_then(|idx| self.sorted_events.get(idx))
                .and_then(|ev| self.downstream_pitch_lock_cache.get(&ev.target_id))
                .or_else(|| {
                    let st = self.voice_node_runtime_state.get(&node_id)?;
                    self.downstream_pitch_lock_cache.get(&st.node_name)
                });
            if let Some(chain) = chain_opt {
                let ref_hz = if pre.base_midi <= 0.0 {
                    -1.0
                } else {
                    audio_engine::theory::midi_to_freq(f64::from(pre.base_midi)) as f32
                };
                for &(_, pl_id, _) in chain {
                    send_audio_command!(
                        sender,
                        AudioCommand::UpdateParam(
                            pl_id,
                            alloc::borrow::Cow::Borrowed("reference_pitch"),
                            ref_hz,
                        ),
                        "dispatch_load_voice_phrase:SyncReferencePitch"
                    );
                }
            }
        }
    }

    /// Iterates every tracked `Voice` node in fixed stack batches (`0` RT heap allocations).
    fn for_each_voice_node_rt<F>(&mut self, mut visit: F)
    where
        F: FnMut(&mut Self, NodeId),
    {
        let total_nodes = self.voice_node_runtime_state.len();
        let mut batch_offset = 0usize;
        while batch_offset < total_nodes {
            let mut batch = [NodeId::default(); RT_VOICE_NODE_BATCH];
            let mut batch_len = 0usize;
            for (&nid, slot) in self
                .voice_node_runtime_state
                .keys()
                .skip(batch_offset)
                .zip(batch.iter_mut())
            {
                *slot = nid;
                batch_len += 1;
            }
            if batch_len == 0 {
                break;
            }
            for &node_id in &batch[..batch_len] {
                visit(self, node_id);
            }
            batch_offset += batch_len;
        }
    }

    #[must_use]
    fn snapshot_phrase_load(&self, node_id: NodeId, load_idx: usize) -> Option<PhraseLoadSnapshot> {
        let st = self.voice_node_runtime_state.get(&node_id)?;
        let ev = self.sorted_events.get(load_idx)?;
        let s_ref = ev
            .params
            .get(PARAM_SAMPLE)
            .and_then(serde_json::Value::as_str)?;
        let pre = self.precomputed_voice_phrases.get(s_ref)?;
        let base_skip_secs = param_f64(&ev.params, PARAM_VOICE_START_OFFSET_SECS, 0.0).max(0.0);
        let duration_secs =
            param_f64(&ev.params, PARAM_VOICE_DURATION_SECS, pre.duration_secs).max(0.1);
        let cur_active_until = self
            .voice_phrase_active_until_beat
            .get(&node_id)
            .copied()
            .unwrap_or(-1.0);
        Some(PhraseLoadSnapshot {
            load_idx,
            load_beat: ev.time_in_beats,
            duration_secs,
            buf_duration_secs: pre.buf_duration_secs,
            sample_rate: pre.sample_rate,
            base_midi: pre.base_midi,
            preroll_secs: pre.preroll_secs,
            phrase_legato: pre.phrase_legato,
            slice_count: pre.slice_count,
            base_skip_secs,
            already_loaded: st.last_loaded_sample_key.as_deref() == Some(s_ref),
            cur_win_start: st.window_start_beat,
            cur_active_until,
        })
    }

    fn sync_sliced_cursor_rt(
        &mut self,
        node_id: NodeId,
        (scan_start, scan_end): (usize, usize),
        target_beat: f64,
        slice_count: usize,
        spanning_eps: Option<f64>,
    ) {
        let count = self.voice_node_runtime_state.get(&node_id).map_or(0, |st| {
            count_sliced_voice_notes_in_slice(
                &self.sorted_events[scan_start..scan_end],
                &st.node_name,
                target_beat,
                spanning_eps,
            )
        });
        if let Some(cur) = self.voice_syllable_cursors.get_mut(&node_id) {
            *cur = count % slice_count.max(1);
        }
    }

    fn anchor_and_trigger_phrase_rt(
        &mut self,
        node_id: NodeId,
        (phrase_start, phrase_end, target_beat): (f64, f64, f64),
        (elapsed_secs, buf_secs, buf_sr): (f64, f64, f32),
        sample_offset: u32,
        is_pre_pitched: bool,
    ) {
        if let Some(st) = self.voice_node_runtime_state.get_mut(&node_id) {
            st.window_start_beat = phrase_start;
        }
        if let Some(slot) = self.voice_phrase_active_until_beat.get_mut(&node_id) {
            *slot = phrase_end;
        }
        if let Some(start_ratio) =
            phrase_start_ratio_from_elapsed_secs(elapsed_secs, buf_secs, buf_sr)
        {
            let vel = if is_pre_pitched {
                PRE_PITCHED_SAMPLER_VEL
            } else {
                PITCHED_RESUME_SAMPLER_VEL
            };
            self.set_voice_sampler_pitch_offset(node_id, 0.0);
            self.emit_voice_phrase_note_on_with_offset(
                node_id,
                target_beat,
                sample_offset,
                vel,
                Some(start_ratio),
            );
        }
    }

    fn ensure_snapshot_loaded_rt(
        &mut self,
        node_id: NodeId,
        snap: &PhraseLoadSnapshot,
        sample_offset: u32,
        off_rt: bool,
        force_reload: bool,
    ) {
        if !snap.already_loaded || force_reload {
            self.dispatch_load_voice_phrase_inner(snap.load_idx, sample_offset, off_rt, false);
        } else if let Some(st) = self.voice_node_runtime_state.get_mut(&node_id) {
            st.apply_meta(
                snap.phrase_legato,
                snap.slice_count,
                (
                    snap.duration_secs,
                    snap.buf_duration_secs,
                    snap.sample_rate,
                    snap.base_midi,
                ),
            );
            st.window_start_beat = -1.0;
            st.pending_seek_phrase_anchor = None;
        }
    }

    /// Zero-RT-allocation `Voice(...)` synchronization when wrapping live playback to `loop_start`.
    pub(crate) fn sync_voice_state_for_loop_wrap(&mut self, loop_start: f64) {
        self.sync_voice_state_with_mode(loop_start, VoiceSyncMode::LoopWrap);
    }

    /// Synchronizes all `Voice(...)` tracks in `O(1)` sampler loads per node when seeking to `seek_beat`.
    pub(crate) fn sync_voice_state_for_seek(&mut self, seek_beat: f64, spanning_eps: Option<f64>) {
        let mode = spanning_eps.map_or(VoiceSyncMode::ColdSeek, VoiceSyncMode::WarmSeek);
        self.sync_voice_state_with_mode(seek_beat, mode);
        let cmd_rx = self.context.command_sender().receiver();
        self.context.state.process_incoming_commands(&cmd_rx);
    }

    fn sync_voice_state_with_mode(&mut self, target_beat: f64, mode: VoiceSyncMode) {
        self.voice_syllable_cursors
            .values_mut()
            .for_each(|c| *c = 0);
        self.voice_phrase_active_until_beat
            .values_mut()
            .for_each(|u| *u = -1.0);
        for st in self.voice_node_runtime_state.values_mut() {
            st.window_start_beat = -1.0;
            st.pending_seek_phrase_anchor = None;
        }
        if self.voice_node_runtime_state.is_empty() {
            return;
        }
        let p_end = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < target_beat - BEAT_MATCH_EPS);
        let at_end = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats <= target_beat + BEAT_MATCH_EPS);
        let bps = self.effective_beats_per_sec();
        self.for_each_voice_node_rt(|rt, nid| {
            rt.sync_single_voice_node_for_transport(nid, (target_beat, bps), (p_end, at_end), mode);
        });
    }

    /// Zero-RT-allocation synchronization for quantized hot-reload and live-morph boundary swaps.
    pub(crate) fn sync_prerolled_voice_phrases_at_boundary(
        &mut self,
        swap_beat: f64,
        sample_offset: u32,
        force_reload: bool,
    ) {
        if self.voice_node_runtime_state.is_empty() || self.sorted_events.is_empty() {
            return;
        }
        let bps = self.effective_beats_per_sec();
        let s_end = self.next_event_idx.min(self.sorted_events.len());
        let at_end = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats <= swap_beat + BEAT_MATCH_EPS);
        let mode = VoiceSyncMode::BoundarySwap {
            sample_offset,
            force_reload,
        };
        self.for_each_voice_node_rt(|rt, nid| {
            rt.sync_single_voice_node_for_transport(nid, (swap_beat, bps), (s_end, at_end), mode);
        });
    }

    fn sync_loaded_phrase_snapshot(
        &mut self,
        node_id: NodeId,
        snap: PhraseLoadSnapshot,
        (target_beat, bps): (f64, f64),
        (prefix_end, at_target_end): (usize, usize),
        mode: VoiceSyncMode,
    ) {
        let off_rt = mode.allow_off_rt_fallback();
        let sample_off = mode.sample_offset();
        let (is_swap, force_reload) = match mode {
            VoiceSyncMode::BoundarySwap { force_reload, .. } => (true, force_reload),
            _ => (false, false),
        };
        if !snap.phrase_legato {
            if !is_swap || !snap.already_loaded {
                self.ensure_snapshot_loaded_rt(node_id, &snap, sample_off, off_rt, false);
                self.sync_sliced_cursor_rt(
                    node_id,
                    (snap.load_idx + 1, prefix_end),
                    target_beat,
                    snap.slice_count,
                    mode.spanning_eps(),
                );
            }
            return;
        }
        let (is_pre_pitched, phrase_end, has_pre, pre_end) = snap.bounds(bps);
        let active_now = target_beat < phrase_end - PHRASE_ACTIVE_END_EPS;
        let in_pre = if is_swap {
            (has_pre && pre_end >= target_beat - PREROLL_MATCH_EPS)
                || (target_beat - snap.load_beat).abs() <= BEAT_MATCH_EPS
        } else {
            has_pre && target_beat <= pre_end + PREROLL_MATCH_EPS
        };
        if is_swap {
            let changed = (!snap.already_loaded || force_reload) && active_now;
            let same_running = snap.already_loaded
                && !force_reload
                && (snap.cur_win_start - snap.load_beat).abs() <= PREROLL_MATCH_EPS
                && snap.cur_active_until > target_beat + PHRASE_ACTIVE_END_EPS;
            if (!in_pre && !changed) || same_running {
                return;
            }
        } else if !in_pre && !active_now {
            if (!is_pre_pitched || off_rt) && !snap.already_loaded {
                self.dispatch_load_voice_phrase_inner(snap.load_idx, 0, off_rt, false);
            }
            return;
        }
        self.ensure_snapshot_loaded_rt(node_id, &snap, sample_off, off_rt, force_reload);
        if is_swap && !active_now {
            return;
        }
        if !is_pre_pitched && matches!(mode, VoiceSyncMode::ColdSeek) {
            if let Some(s) = self.voice_node_runtime_state.get_mut(&node_id) {
                s.pending_seek_phrase_anchor = Some((snap.load_beat, phrase_end));
            }
            return;
        }
        let elapsed = snap.base_skip_secs + (target_beat - snap.load_beat).max(0.0) / bps;
        if is_swap && elapsed <= BEAT_MATCH_EPS && !has_pre {
            let p0 = prefix_end.max(self.next_event_idx);
            let pending = p0 < at_target_end
                && self
                    .voice_node_runtime_state
                    .get(&node_id)
                    .is_some_and(|s| {
                        has_note_on(&self.sorted_events[p0..at_target_end], &s.node_name)
                    });
            if pending {
                return;
            }
        }
        self.anchor_and_trigger_phrase_rt(
            node_id,
            (snap.load_beat, phrase_end, target_beat),
            (elapsed, snap.buf_duration_secs, snap.sample_rate),
            sample_off,
            is_pre_pitched,
        );
    }

    fn sync_single_voice_node_for_transport(
        &mut self,
        node_id: NodeId,
        (target_beat, bps): (f64, f64),
        (prefix_end, at_target_end): (usize, usize),
        mode: VoiceSyncMode,
    ) {
        let off_rt = mode.allow_off_rt_fallback();
        let is_swap = matches!(mode, VoiceSyncMode::BoundarySwap { .. });
        if off_rt {
            self.prewarm_voice_node_rt_maps(node_id);
        }
        let Some(st) = self.voice_node_runtime_state.get(&node_id) else {
            return;
        };
        if prefix_end < at_target_end
            && has_voice_load(
                &self.sorted_events[prefix_end..at_target_end],
                &st.node_name,
            )
        {
            return;
        }
        let load_cap = if is_swap {
            self.sorted_events[..prefix_end]
                .partition_point(|ev| ev.time_in_beats <= target_beat + BEAT_MATCH_EPS)
        } else {
            prefix_end
        };
        if let Some(load_idx) = rfind_voice_load(&self.sorted_events[..load_cap], &st.node_name) {
            if let Some(snap) = self.snapshot_phrase_load(node_id, load_idx) {
                self.sync_loaded_phrase_snapshot(
                    node_id,
                    snap,
                    (target_beat, bps),
                    (prefix_end, at_target_end),
                    mode,
                );
            } else if off_rt {
                self.dispatch_load_voice_phrase_fallback_off_rt(load_idx);
            }
            return;
        }
        if is_swap {
            return;
        }
        let (voice_syllables, phrase_legato, slice_count, base_midi, dur_secs, buf_secs, buf_sr) = (
            st.voice_syllables,
            st.phrase_legato,
            st.slice_count,
            st.base_midi,
            st.duration_secs,
            st.buf_duration_secs,
            st.sample_rate,
        );
        if let Some(init_pre) = st
            .initial_sample_key
            .as_deref()
            .filter(|&k| st.last_loaded_sample_key.as_deref() != Some(k))
            .and_then(|k| self.precomputed_voice_phrases.get(k).cloned())
        {
            self.emit_precomputed_voice_load_cmd(node_id, &init_pre, init_pre.duration_secs, None);
        }
        if voice_syllables && !phrase_legato {
            self.sync_sliced_cursor_rt(
                node_id,
                (0, prefix_end),
                target_beat,
                slice_count,
                mode.spanning_eps(),
            );
            return;
        }
        if !phrase_legato || prefix_end == 0 {
            return;
        }
        let is_pre_pitched = base_midi <= 0.0;
        let phrase_beats = compute_legato_phrase_beats(dur_secs * bps, is_pre_pitched);
        let Some((Some((phrase_start, phrase_end)), has_note_now)) =
            self.voice_node_runtime_state.get(&node_id).map(|s| {
                let win = reconstruct_pitched_legato_window(
                    &self.sorted_events,
                    prefix_end,
                    &s.node_name,
                    phrase_beats,
                    is_pre_pitched,
                );
                let now = has_note_on(&self.sorted_events[prefix_end..at_target_end], &s.node_name);
                (win, now)
            })
        else {
            return;
        };
        if target_beat >= phrase_end - PHRASE_ACTIVE_END_EPS {
            return;
        }
        if !is_pre_pitched
            && (matches!(mode, VoiceSyncMode::ColdSeek)
                || (matches!(mode, VoiceSyncMode::LoopWrap) && has_note_now))
        {
            if let Some(s) = self.voice_node_runtime_state.get_mut(&node_id) {
                s.pending_seek_phrase_anchor = Some((phrase_start, phrase_end));
            }
            return;
        }
        let elapsed = (target_beat - phrase_start).max(0.0) / bps;
        self.anchor_and_trigger_phrase_rt(
            node_id,
            (phrase_start, phrase_end, target_beat),
            (elapsed, buf_secs, buf_sr),
            0,
            is_pre_pitched,
        );
    }

    fn emit_voice_midi_rt(&self, node_id: NodeId, timing: u32, event: MidiEvent) {
        send_audio_command!(
            self.context.command_sender(),
            AudioCommand::InjectMidiEvent(node_id, TimedMidiEvent { timing, event }),
            "voice_phrase:Midi"
        );
    }

    fn release_held_phrase_mpe_channel(&mut self, node_id: NodeId, timing: u32) {
        if let Some((old_ch, _)) = self
            .mpe_allocator
            .release_channel(node_id_key(node_id), SAMPLER_SLICE_BASE_NOTE)
        {
            self.emit_voice_midi_rt(
                node_id,
                timing,
                MidiEvent::NoteOff {
                    channel: old_ch,
                    note: SAMPLER_SLICE_BASE_NOTE,
                    velocity: 0.0,
                },
            );
        }
    }

    /// Releases any held MPE channel for `(node_id, SAMPLER_SLICE_BASE_NOTE)` (`M7`), allocates a
    /// fresh channel, optionally sends `CC_SAMPLE_START_OFFSET`, and sends `NoteOn` with **0 heap allocs**.
    pub(crate) fn emit_voice_phrase_note_on_with_offset(
        &mut self,
        node_id: NodeId,
        beat: f64,
        sample_offset: u32,
        velocity: f32,
        start_offset_norm: Option<f32>,
    ) {
        self.release_held_phrase_mpe_channel(node_id, sample_offset);
        let channel = self.mpe_allocator.allocate_channel(
            node_id_key(node_id),
            SAMPLER_SLICE_BASE_NOTE,
            beat,
        );
        if let Some(norm_off) = start_offset_norm
            && norm_off > 1.0e-6
        {
            self.emit_voice_midi_rt(
                node_id,
                sample_offset,
                MidiEvent::ControlChange {
                    channel,
                    controller: SequencerEngine::CC_SAMPLE_START_OFFSET,
                    value: norm_off.clamp(0.0, 1.0),
                },
            );
        }
        self.emit_voice_midi_rt(
            node_id,
            sample_offset,
            MidiEvent::NoteOn {
                channel,
                note: SAMPLER_SLICE_BASE_NOTE,
                velocity,
            },
        );
    }
}
