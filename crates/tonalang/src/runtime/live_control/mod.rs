//! Live performance transport seeking, section jumping, momentary punch-in FX,
//! and 60 FPS audio visual telemetry (`VS.2.1`).

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

#[cfg(feature = "super-nodes")]
use audio_engine::modules::master_bus::MasterBusNode;
use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    modules::{PolySynthNode, ReverbNode, drum_machine::DrumMachineNode},
};
use serde::{Deserialize, Serialize};

use super::{AudioRuntime, compute_spectrum, send_audio_command};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    theory::parse_note,
    types::constants::{
        EVENT_NOTE_OFF, EVENT_NOTE_ON, EVENT_SIDECHAIN, MODULE_DRUM_MACHINE, PARAM_DURATION_BEATS,
        PARAM_VELOCITY,
    },
};

mod punch_in_and_telemetry;
pub mod session_launcher;

pub mod live_control_collab;
pub use live_control_collab::record_touch_automation_release;
pub use session_launcher::{
    LaunchQuantization, LiveSessionLauncher, MasterPunchInFxProcessor, PUNCH_IN_FX_COUNT,
    PendingTrackTransition, PreResolvedClipEventKind, RtFollowAction, SessionClipEvent,
    SessionLauncherStatusDto, SessionRecordingSpan, SessionSectionDef, SessionTrackSlot,
    SessionTrackSlotState, SessionTrackStatusDto, bake_punch_in_to_source,
    commit_session_spans_to_source, format_song_bar_pos, format_song_duration_token,
    upsert_distinct_follow_action_in_source, upsert_distinct_follow_action_with_repeats_in_source,
};

pub use crate::types::ActiveEventSourceSpan;

/// Number of waveform samples emitted in each [`RuntimeTelemetryFrame`].
pub const TELEMETRY_SCOPE_SAMPLES: usize = 128;

/// Number of FFT magnitude bins emitted in each [`RuntimeTelemetryFrame`].
pub const TELEMETRY_SPECTRUM_BINS: usize = 64;

/// Default tail-window pre-roll duration in beats (`1 bar` at 4/4) for [`AudioRuntime::seek_to_beat_warm`].
pub const DEFAULT_WARM_SEEK_TAIL_BEATS: f64 = 4.0;

/// Compact wire size of a `TimingKeyframe` packet in bytes (~150 bytes).
pub const TIMING_KEYFRAME_WIRE_BYTES: usize = 150;

/// Number of samples in the $\sin^2 / \cos^2$ transport de-click ramp (`64` samples, `Track AH.3`).
pub const DECLICK_RAMP_SAMPLES: usize = 64;

/// Collaborative transport synchronization participation mode (`Track AE.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncParticipationMode {
    /// Playhead, section jumps, and transport state stay in strict lockstep with the room leader.
    #[default]
    GlobalLockstep,
    /// Local transport quantizes jumps and joins to the shared bar boundary while keeping local cue flexibility.
    QuantizedBarSync,
    /// Local playhead and solo/cue bus are isolated for private auditioning without affecting remote peers.
    FreeCueSolo,
}

/// Applies a 64-sample $\sin^2(\frac{\pi k}{128})$ (when `fade_in == true`) or
/// $\cos^2(\frac{\pi k}{128})$ (when `fade_in == false`) anti-click ramp in-place (`Track AH.3`).
pub fn apply_declick_cosine_envelope(left: &mut [f32], right: &mut [f32], fade_in: bool) {
    let n = left.len().min(right.len()).min(DECLICK_RAMP_SAMPLES);
    for k in 0..n {
        let angle = (core::f32::consts::FRAC_PI_2 * (k as f32)) / (DECLICK_RAMP_SAMPLES as f32);
        let gain = if fade_in {
            let s = audio_engine::fast_math::fast_sin(angle);
            s * s
        } else {
            let c = audio_engine::fast_math::fast_cos(angle);
            c * c
        };
        left[k] *= gain;
        right[k] *= gain;
    }
}

/// Schedule and warm-up parameters for a mobile/remote peer joining a live session
/// via a lightweight `TimingKeyframe` without transferring bulk DSP audio buffers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct QuantizedJoinPlan {
    /// Estimated current beat on the master clock after compensating for `network_one_way_ms`.
    pub estimated_current_beat: f64,
    /// Future quantized beat (e.g. next bar or half-bar boundary) where local audio unmutes.
    pub target_join_beat: f64,
    /// Wall-clock milliseconds available before the master clock reaches `target_join_beat`.
    pub wall_clock_wait_ms: f64,
    /// Bounded tail window in beats (`warm_start_beat .. target_join_beat`) to pre-roll locally
    /// in background CPU while waiting for `target_join_beat`.
    pub warm_preroll_beats: f64,
    /// Wire payload size in bytes required for this join (`~150` bytes).
    pub wire_payload_bytes: usize,
}

/// Momentary performance punch-in FX pad types for live touch manipulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PunchInFxKind {
    Stutter16,
    Stutter32,
    TapeStop,
    SpinUp,
    DjFilterLp,
    DjFilterHp,
    SpaceWash,
    Freeze,
    BitCrush,
    RhythmicGate,
    SubDrop,
}

impl PunchInFxKind {
    /// All supported [`PunchInFxKind`] pads in canonical bitmask order.
    pub const ALL: [Self; PUNCH_IN_FX_COUNT] = [
        Self::Stutter16,
        Self::Stutter32,
        Self::TapeStop,
        Self::SpinUp,
        Self::DjFilterLp,
        Self::DjFilterHp,
        Self::SpaceWash,
        Self::Freeze,
        Self::BitCrush,
        Self::RhythmicGate,
        Self::SubDrop,
    ];

    /// Returns the deterministic 0-based index (`0..PUNCH_IN_FX_COUNT`) for bitmask tracking.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Stutter16 => 0,
            Self::Stutter32 => 1,
            Self::TapeStop => 2,
            Self::SpinUp => 3,
            Self::DjFilterLp => 4,
            Self::DjFilterHp => 5,
            Self::SpaceWash => 6,
            Self::Freeze => 7,
            Self::BitCrush => 8,
            Self::RhythmicGate => 9,
            Self::SubDrop => 10,
        }
    }

    /// Returns the bitmask bit for this pad (`1u16 << self.index()`).
    #[must_use]
    pub const fn bit(self) -> u16 {
        1_u16 << self.index()
    }

    /// Returns the canonical `snake_case` wire slug matching `tonband_wasm` and Flutter UI.
    #[must_use]
    pub const fn wire_slug(self) -> &'static str {
        match self {
            Self::Stutter16 => "stutter16",
            Self::Stutter32 => "stutter32",
            Self::TapeStop => "tape_stop",
            Self::SpinUp => "spin_up",
            Self::DjFilterLp => "dj_filter_lp",
            Self::DjFilterHp => "dj_filter_hp",
            Self::SpaceWash => "space_wash",
            Self::Freeze => "freeze",
            Self::BitCrush => "bit_crush",
            Self::RhythmicGate => "rhythmic_gate",
            Self::SubDrop => "sub_drop",
        }
    }

    /// Parses a wire slug (`"stutter16"`, `"tape_stop"`, `"bit_crush"`, etc.) into [`PunchInFxKind`].
    #[must_use]
    pub fn from_wire_slug(slug: &str) -> Option<Self> {
        let lower = slug.trim().to_ascii_lowercase();
        match lower.as_str() {
            "stutter16" | "stutter_16" | "stutter" | "beat_repeat_16" => Some(Self::Stutter16),
            "stutter32" | "stutter_32" | "beat_repeat_32" => Some(Self::Stutter32),
            "tape_stop" | "tapestop" => Some(Self::TapeStop),
            "spin_up" | "spinup" => Some(Self::SpinUp),
            "dj_filter_lp" | "filter_lp" | "lpf" => Some(Self::DjFilterLp),
            "dj_filter_hp" | "filter_hp" | "hpf" => Some(Self::DjFilterHp),
            "space_wash" | "spacewash" | "wash" => Some(Self::SpaceWash),
            "freeze" => Some(Self::Freeze),
            "bit_crush" | "bitcrush" | "crush" | "lofi" => Some(Self::BitCrush),
            "rhythmic_gate" | "trance_gate" | "gate" => Some(Self::RhythmicGate),
            "sub_drop" | "subdrop" => Some(Self::SubDrop),
            _ => None,
        }
    }

    /// Returns the canonical `Tona` method name used when baking this punch-in FX into code.
    #[must_use]
    pub const fn script_method_name(self) -> &'static str {
        match self {
            Self::Stutter16 | Self::Stutter32 => "stutter",
            Self::TapeStop => "tape_stop",
            Self::SpinUp => "spin_up",
            Self::DjFilterLp => "lpf",
            Self::DjFilterHp => "hpf",
            Self::SpaceWash => "wash",
            Self::Freeze => "freeze",
            Self::BitCrush => "crush",
            Self::RhythmicGate => "gate",
            Self::SubDrop => "sub_drop",
        }
    }

    /// Returns default `Tona` argument code for baking this punch-in FX into a section.
    #[must_use]
    pub const fn default_bake_args(self) -> &'static str {
        match self {
            Self::Stutter32 => "1/32, dur: 0.5.bars",
            Self::TapeStop | Self::SpinUp => "dur: 2.beats",
            Self::DjFilterLp => "from: 4200.hz, to: 280.hz, dur: 4.beats",
            Self::DjFilterHp => "from: 80.hz, to: 1800.hz, dur: 4.beats",
            Self::SpaceWash => "mix: 0.75, dur: 4.beats",
            Self::Freeze => "dur: 4.beats",
            Self::BitCrush => "bits: 6, dur: 2.beats",
            Self::Stutter16 | Self::RhythmicGate => "1/16, dur: 1.bars",
            Self::SubDrop => "from: 90.hz, to: 32.hz, dur: 2.beats",
        }
    }
}

/// Real-time 60 FPS telemetry frame streamed from [`AudioRuntime`] to the Flutter UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeTelemetryFrame {
    pub current_beat: f64,
    pub bpm: f64,
    pub is_running: bool,
    pub loop_length_beats: f64,
    pub active_section: Option<String>,
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
    pub phase_correlation: f32,
    #[serde(default)]
    pub integrated_lufs: f32,
    #[serde(default)]
    pub short_term_lufs: f32,
    #[serde(default)]
    pub cpu_load_percent: f32,
    pub scope_samples: Vec<f32>,
    #[serde(default)]
    pub scope_samples_l: Vec<f32>,
    #[serde(default)]
    pub scope_samples_r: Vec<f32>,
    pub spectrum_bins: Vec<f32>,
    #[serde(default)]
    pub active_modulations: Vec<audio_engine::modulation::matrix::ModArcTelemetry>,
    #[serde(default)]
    pub track_peaks: hashbrown::HashMap<String, [f32; 2]>,
    #[serde(default)]
    pub active_source_spans: Vec<crate::types::ActiveEventSourceSpan>,
}

impl AudioRuntime {
    /// Immediately seeks the live playhead to `target_beat`, silencing in-flight MIDI voices
    /// cleanly and advancing `next_event_idx` to the first event at or after `target_beat`.
    pub fn seek_to_beat(&mut self, target_beat: f64) {
        self.seek_to_beat_inner(target_beat, true);
    }

    fn seek_to_beat_inner(&mut self, target_beat: f64, retrigger_frozen_stems: bool) {
        let clamped_beat = target_beat.max(0.0);
        let loop_len = self
            .current_graph
            .as_ref()
            .map_or(0.0, |g| g.loop_length_beats);
        let resolved_beat = if loop_len > 0.0 && clamped_beat >= loop_len {
            clamped_beat % loop_len
        } else {
            clamped_beat
        };

        // Send all-notes-off (CC 123) across all channels and hard-stop active sampler voices.
        let sender = self.context.command_sender();
        for (name, &node_id) in &self.name_to_node_id {
            let is_sampler = self
                .current_graph
                .as_ref()
                .and_then(|g| g.nodes.get(name))
                .is_some_and(|n| {
                    resolve_canonical_module(&n.module_type)
                        == crate::types::constants::MODULE_SAMPLER
                });
            if is_sampler {
                send_audio_command!(
                    sender,
                    AudioCommand::SendNodeMessage(
                        node_id,
                        audio_engine::graph::GraphMessage::HardStop,
                    ),
                    "seek_to_beat:HardStopSampler"
                );
            }
            for ch in 0..16u8 {
                send_audio_command!(
                    sender,
                    AudioCommand::InjectMidiEvent(
                        node_id,
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::ControlChange {
                                channel: ch,
                                controller: 123,
                                value: 0.0,
                            },
                        },
                    ),
                    "seek_to_beat:AllNotesOff"
                );
            }
        }

        self.mpe_allocator.reset();
        self.active_glides.clear();
        self.commit_pending_quantized_events_if_due(true);
        self.sync_voice_state_for_seek(resolved_beat, None);
        let mut completed_beats: Vec<f64> = self
            .automations
            .iter()
            .filter_map(|auto| {
                (auto.end_beat <= resolved_beat && auto.end_beat <= auto.superseded_at_beat)
                    .then_some(auto.end_beat)
            })
            .collect();
        completed_beats.sort_by(f64::total_cmp);
        completed_beats.dedup_by(|a, b| (*a - *b).abs() <= 1.0e-9);
        for end_beat in completed_beats {
            self.current_beat = end_beat;
            self.evaluate_automation_curves();
        }
        self.current_beat = resolved_beat;
        self.evaluate_automation_curves();
        self.next_event_idx = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < resolved_beat - 1e-6);
        self.metronome_sample_pos = super::beat_to_metronome_sample_pos(
            resolved_beat,
            self.sample_rate,
            self.bpm.max(20.0) * self.audio_pll.rate_ratio(),
        );
        self.metronome.seek_sample(self.metronome_sample_pos);

        if retrigger_frozen_stems && resolved_beat > 1.0e-6 {
            self.retrigger_spanning_frozen_stems_at(resolved_beat);
        }
        let cmd_rx = sender.receiver();
        self.context.state.process_incoming_commands(&cmd_rx);
    }

    /// Re-triggers spanning `__frozen_stem_*` clips at `target_beat` so cold `seek_to_beat`
    /// resumes frozen tracks mid-song with sample-accurate `sample_start` offset.
    fn retrigger_spanning_frozen_stems_at(&mut self, target_beat: f64) {
        let prefix_end = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < target_beat - 1.0e-6);
        let saved_idx = self.next_event_idx;
        let saved_beat = self.current_beat;
        for idx in 0..prefix_end {
            if !self.sorted_events[idx]
                .target_id
                .starts_with(crate::workspace::freeze::FROZEN_NODE_PREFIX)
                || self.sorted_events[idx].event_type != EVENT_NOTE_ON
            {
                continue;
            }
            let ev_time = self.sorted_events[idx].time_in_beats;
            let dur = self.sorted_events[idx]
                .params
                .get(PARAM_DURATION_BEATS)
                .or_else(|| self.sorted_events[idx].params.get("duration"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.5);
            if ev_time + dur > target_beat + 1.0e-6 {
                self.current_beat = target_beat;
                self.next_event_idx = idx;
                self.dispatch_note_on_with_seek_offset(idx, target_beat);
            }
        }
        self.current_beat = saved_beat;
        self.next_event_idx = saved_idx;
    }

    /// Re-triggers active audio clips and sustained notes spanning `target_beat`
    /// (`ev.time_in_beats < target_beat && ev.time_in_beats + dur > target_beat`) with their
    /// `sample_start` offset advanced by `(target_beat - ev.time_in_beats)`.
    pub fn retrigger_spanning_clips_at(&mut self, target_beat: f64) {
        if target_beat <= 1.0e-6 {
            return;
        }
        // Ensures the latest phrase `<= target_beat` is loaded (`0` double-load when `seek_to_beat`
        // already loaded it; loads cleanly when called directly after `seek_to_beat(0.0)` in FFI export).
        self.sync_voice_state_for_seek(target_beat, Some(1.0e-6));
        let prefix_end = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < target_beat - 1.0e-6);
        let saved_idx = self.next_event_idx;
        let saved_beat = self.current_beat;
        for idx in 0..prefix_end {
            let ev_time = self.sorted_events[idx].time_in_beats;
            let ev_type = self.sorted_events[idx].event_type.as_str();
            if ev_type == EVENT_NOTE_ON {
                let dur = self.sorted_events[idx]
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .or_else(|| self.sorted_events[idx].params.get("duration"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.5);
                if ev_time + dur > target_beat + 1.0e-6 {
                    self.current_beat = target_beat;
                    self.next_event_idx = idx;
                    self.dispatch_note_on_with_seek_offset(idx, target_beat);
                }
            } else if ev_type == "play_chord" || ev_type == "chords" {
                let dur = self.sorted_events[idx]
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .or_else(|| self.sorted_events[idx].params.get("duration"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                if ev_time + dur > target_beat + 1.0e-6 {
                    self.current_beat = target_beat;
                    self.next_event_idx = idx;
                    self.dispatch_chord_on(0);
                }
            }
        }
        self.current_beat = saved_beat;
        self.next_event_idx = saved_idx;
    }

    /// Renders `total_preroll` silent warm-seek frames, advancing slow [`MasterBusNode`]
    /// adaptation smoothers just before the final lookahead window so downstream limiter,
    /// maximizer, compressor, and DC-blocker buffers contain converged-gain audio at join.
    fn run_preroll_with_master_lookahead_prime(
        &mut self,
        total_preroll: usize,
        warm_start_frame: usize,
    ) -> bool {
        const PREROLL_BLOCK_FRAMES: usize = 256;
        const MASTER_LOOKAHEAD_PRIME_FRAMES: usize = 1024;
        const MIN_PREROLL_FOR_EARLY_PRIME: usize = 20_480;
        let mut scratch = [0.0_f32; PREROLL_BLOCK_FRAMES * super::STEREO_CHANNELS];
        let prime_tail = if warm_start_frame > 0 && total_preroll >= MIN_PREROLL_FOR_EARLY_PRIME {
            MASTER_LOOKAHEAD_PRIME_FRAMES
        } else {
            0
        };
        let mut head_left = total_preroll.saturating_sub(prime_tail);
        while head_left > 0 {
            let chunk = head_left.min(PREROLL_BLOCK_FRAMES);
            self.render_preroll_chunk(chunk, &mut scratch);
            head_left -= chunk;
        }
        if prime_tail == 0 {
            return false;
        }
        #[cfg(feature = "super-nodes")]
        for node in self.context.state.nodes.iter_mut().flatten() {
            if let Some(mb) = node.as_any_mut().downcast_mut::<MasterBusNode>() {
                mb.advance_skipped_frames(warm_start_frame);
            }
        }
        let mut tail_left = prime_tail;
        while tail_left > 0 {
            let chunk = tail_left.min(PREROLL_BLOCK_FRAMES);
            self.render_preroll_chunk(chunk, &mut scratch);
            tail_left -= chunk;
        }
        true
    }

    /// Renders a single discarded warm-seek preroll chunk using direct interleaved stereo output
    /// whenever visualization telemetry and post-mix overlays are inactive.
    pub(super) fn render_preroll_chunk(&mut self, frames: usize, scratch: &mut [f32]) {
        if self.can_use_direct_interleaved() {
            self.process_interleaved_direct(&mut scratch[..frames * super::STEREO_CHANNELS]);
        } else {
            let (left, right) = scratch.split_at_mut(frames);
            self.process(left, &mut right[..frames]);
        }
    }

    /// Seeks the playhead to `target_beat` with a bounded **Tail-Window Warm Pre-Roll** of `tail_beats`.
    pub fn seek_to_beat_warm(&mut self, target_beat: f64, tail_beats: f64) {
        let clamped_beat = target_beat.max(0.0);
        let loop_len = self
            .current_graph
            .as_ref()
            .map_or(0.0, |g| g.loop_length_beats);
        let resolved_beat = if loop_len > 0.0 && clamped_beat >= loop_len {
            clamped_beat % loop_len
        } else {
            clamped_beat
        };
        if tail_beats <= 0.0 || resolved_beat <= 1e-6 {
            self.seek_to_beat_inner(resolved_beat, false);
            if resolved_beat > 1e-6 {
                self.retrigger_spanning_clips_at(resolved_beat);
                let cmd_rx = self.context.command_sender().receiver();
                self.context.state.process_incoming_commands(&cmd_rx);
            }
            return;
        }

        let nominal_warm_beat = (resolved_beat - tail_beats).max(0.0);
        let beats_per_sec = self.effective_beats_per_sec();
        let target_frame =
            ((resolved_beat / beats_per_sec) * f64::from(self.sample_rate)).round() as usize;
        let raw_warm_frame =
            ((nominal_warm_beat / beats_per_sec) * f64::from(self.sample_rate)).round() as usize;
        let warm_start_frame = (raw_warm_frame / 256) * 256;
        let delta_per_256 = (256.0 / f64::from(self.sample_rate)) * beats_per_sec;
        let warm_start_beat = (warm_start_frame / 256) as f64 * delta_per_256;

        let (prev_running, prev_spectrum, prev_scope, prev_rt, prev_bypass) = (
            self.is_running,
            self.enable_spectrum,
            self.enable_scope,
            self.context.state.realtime_safety_checks,
            self.context.state.auto_bypass_active,
        );
        for node in self.context.state.nodes.iter_mut().flatten() {
            let was_bypassed = node.is_bypassed();
            node.reset();
            if was_bypassed {
                node.set_bypass(true);
            }
        }
        self.mpe_allocator.reset();
        self.active_glides.clear();
        self.commit_pending_quantized_events_if_due(true);

        if !self.automations.is_empty() {
            let mut end_beats: Vec<f64> = self
                .automations
                .iter()
                .filter_map(|auto| {
                    let end = auto.end_beat;
                    (end <= warm_start_beat && end <= auto.superseded_at_beat).then_some(end)
                })
                .collect();
            end_beats.sort_by(f64::total_cmp);
            end_beats.dedup_by(|a, b| (*a - *b).abs() <= 1.0e-9);
            for end_beat in end_beats {
                self.current_beat = end_beat;
                self.evaluate_automation_curves();
            }
        }

        // Pre-synchronize `Voice` phrase loads, phrase-legato active windows, and sliced syllable
        // cursors up to `warm_start_beat` in `O(1)` sampler loads per node before replaying spanning notes.
        self.sync_voice_state_for_seek(warm_start_beat, Some(1.0e-3));

        let warm_start_idx = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < warm_start_beat - 1e-6);

        for idx in 0..warm_start_idx {
            let ev_time = self.sorted_events[idx].time_in_beats;
            self.current_beat = ev_time;
            self.next_event_idx = idx;

            let ev_kind = self.sorted_events[idx].event_type.as_str();
            if ev_kind == EVENT_SIDECHAIN {
                self.dispatch_sidechain_event();
            } else if ev_kind == EVENT_NOTE_ON {
                let dur = self.sorted_events[idx]
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .or_else(|| self.sorted_events[idx].params.get("duration"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.5);
                if ev_time + dur > warm_start_beat + 1e-3 {
                    self.dispatch_note_on_with_seek_offset(idx, warm_start_beat);
                } else {
                    self.with_sorted_event_zero_alloc(idx, |rt, ev| {
                        let target_id = ev.target_id.as_str();
                        if let Some(&node_id) = rt.name_to_node_id.get(target_id) {
                            let canonical = rt
                                .current_graph
                                .as_ref()
                                .and_then(|g| g.nodes.get(target_id))
                                .map_or_else(String::new, |n| {
                                    resolve_canonical_module(&n.module_type)
                                });
                            let (midi_num, _) = rt.resolve_event_midi_note(target_id, &ev.params);
                            rt.apply_step_parameter_locks(
                                target_id, node_id, &canonical, midi_num, &ev.params,
                            );
                            if canonical == MODULE_DRUM_MACHINE {
                                let vel =
                                    ev.params
                                        .get(PARAM_VELOCITY)
                                        .and_then(serde_json::Value::as_f64)
                                        .unwrap_or(0.8) as f32;
                                if let Some(&dense_id) =
                                    rt.context.state.node_id_to_dense.get(&node_id)
                                    && let Some(Some(node)) =
                                        rt.context.state.nodes.get_mut(dense_id)
                                    && let Some(drum) =
                                        node.as_any_mut().downcast_mut::<DrumMachineNode>()
                                {
                                    drum.advance_rng_for_skipped_note(midi_num, vel);
                                }
                            } else if !rt
                                .voice_node_runtime_state
                                .get(&node_id)
                                .is_some_and(|st| st.phrase_legato)
                            {
                                rt.mpe_allocator.advance_for_skipped_note(
                                    super::voice_and_pitch_lock::node_id_key(node_id),
                                    midi_num,
                                    ev_time,
                                );
                                if let Some(&dense_id) =
                                    rt.context.state.node_id_to_dense.get(&node_id)
                                    && let Some(Some(node)) =
                                        rt.context.state.nodes.get_mut(dense_id)
                                    && let Some(poly) =
                                        node.as_any_mut().downcast_mut::<PolySynthNode>()
                                {
                                    poly.note_trigger_counter =
                                        poly.note_trigger_counter.wrapping_add(1);
                                }
                            }
                        }
                    });
                }
            } else if ev_kind == EVENT_NOTE_OFF {
                self.with_sorted_event_zero_alloc(idx, |rt, ev| {
                    let target_id = ev.target_id.as_str();
                    if let Some(&node_id) = rt.name_to_node_id.get(target_id)
                        && !rt
                            .voice_node_runtime_state
                            .get(&node_id)
                            .is_some_and(|st| st.phrase_legato)
                    {
                        let (midi_num, _) = rt.resolve_event_midi_note(target_id, &ev.params);
                        rt.mpe_allocator.release_for_skipped_note(
                            super::voice_and_pitch_lock::node_id_key(node_id),
                            midi_num,
                        );
                    }
                });
            } else if ev_kind == "play_chord" || ev_kind == "chords" {
                let dur = self.sorted_events[idx]
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .or_else(|| self.sorted_events[idx].params.get("duration"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                if ev_time + dur > warm_start_beat + 1e-3 {
                    self.dispatch_chord_on(0);
                } else {
                    self.with_sorted_event_zero_alloc(idx, |rt, ev| {
                        let target_id = ev.target_id.as_str();
                        if let Some(&node_id) = rt.name_to_node_id.get(target_id)
                            && let Some(serde_json::Value::Array(notes)) = ev.params.get("notes")
                        {
                            for n_val in notes {
                                let midi_num = n_val
                                    .as_str()
                                    .and_then(|s| parse_note(s).map(|n| n.midi.round() as u8))
                                    .or_else(|| n_val.as_f64().map(|num| num.round() as u8))
                                    .unwrap_or(60);
                                rt.mpe_allocator.advance_for_skipped_note(
                                    super::voice_and_pitch_lock::node_id_key(node_id),
                                    midi_num,
                                    ev_time,
                                );
                                if let Some(&dense_id) =
                                    rt.context.state.node_id_to_dense.get(&node_id)
                                    && let Some(Some(node)) =
                                        rt.context.state.nodes.get_mut(dense_id)
                                    && let Some(poly) =
                                        node.as_any_mut().downcast_mut::<PolySynthNode>()
                                {
                                    poly.note_trigger_counter =
                                        poly.note_trigger_counter.wrapping_add(1);
                                }
                            }
                        }
                    });
                }
            } else if ev_kind == "chord_off" {
                self.with_sorted_event_zero_alloc(idx, |rt, ev| {
                    let target_id = ev.target_id.as_str();
                    if let Some(&node_id) = rt.name_to_node_id.get(target_id)
                        && let Some(serde_json::Value::Array(notes)) = ev.params.get("notes")
                    {
                        for n_val in notes {
                            let midi_num = n_val
                                .as_str()
                                .and_then(|s| parse_note(s).map(|n| n.midi.round() as u8))
                                .or_else(|| n_val.as_f64().map(|num| num.round() as u8))
                                .unwrap_or(60);
                            rt.mpe_allocator.release_for_skipped_note(
                                super::voice_and_pitch_lock::node_id_key(node_id),
                                midi_num,
                            );
                        }
                    }
                });
            }
        }

        self.current_beat = warm_start_beat;
        self.evaluate_automation_curves();
        let cmd_rx = self.context.command_sender().receiver();
        self.context.state.process_incoming_commands(&cmd_rx);

        for node in self.context.state.nodes.iter_mut().flatten() {
            if let Some(poly) = node.as_any_mut().downcast_mut::<PolySynthNode>() {
                poly.abs_sample_counter = warm_start_frame as i64;
                if poly.lfo_rate > 0.0 {
                    poly.lfo_phase = ((warm_start_frame as f64 * f64::from(poly.lfo_rate)
                        / f64::from(self.sample_rate))
                    .fract()) as f32;
                }
                if poly.state.tremolo_rate > 0.0 {
                    poly.tremolo_phase = ((warm_start_frame as f64
                        * f64::from(poly.state.tremolo_rate)
                        / f64::from(self.sample_rate))
                    .fract()) as f32;
                }
            } else if let Some(rev) = node.as_any_mut().downcast_mut::<ReverbNode>() {
                rev.set_sample_position(warm_start_frame);
            } else if let Some(warp_node) = node
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::warp::WarpNode>()
            {
                warp_node.seek_and_prime((warm_start_beat - warp_node.start_beat).max(0.0));
            }
        }

        self.current_beat = warm_start_beat;
        self.next_event_idx = warm_start_idx.min(self.sorted_events.len());
        self.is_running = true;
        self.enable_spectrum = false;
        self.enable_scope = false;
        self.context.state.realtime_safety_checks = false;
        self.context.state.auto_bypass_active = false;

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let preroll_start_instant = self.enable_render_timing.then(std::time::Instant::now);
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let preroll_beats_rendered = (resolved_beat - warm_start_beat).max(0.0);

        let total_preroll = target_frame.saturating_sub(warm_start_frame);
        #[cfg(feature = "super-nodes")]
        let master_advanced_early =
            self.run_preroll_with_master_lookahead_prime(total_preroll, warm_start_frame);
        #[cfg(not(feature = "super-nodes"))]
        {
            self.run_preroll_with_master_lookahead_prime(total_preroll, warm_start_frame);
        }
        if !self.automations.is_empty() {
            let mut end_beats: Vec<f64> = self
                .automations
                .iter()
                .filter_map(|auto| {
                    let end = auto.end_beat;
                    (end > warm_start_beat
                        && end <= resolved_beat
                        && end <= auto.superseded_at_beat)
                        .then_some(end)
                })
                .collect();
            end_beats.sort_by(f64::total_cmp);
            end_beats.dedup_by(|a, b| (*a - *b).abs() <= 1.0e-9);
            for end_beat in end_beats {
                self.current_beat = end_beat;
                self.evaluate_automation_curves();
            }
        }
        self.current_beat = resolved_beat;
        self.evaluate_automation_curves();
        let cmd_rx = self.context.command_sender().receiver();
        self.context.state.process_incoming_commands(&cmd_rx);

        for node in self.context.state.nodes.iter_mut().flatten() {
            #[cfg(feature = "super-nodes")]
            if let Some(mb) = node.as_any_mut().downcast_mut::<MasterBusNode>() {
                if warm_start_frame > 0 && !master_advanced_early {
                    mb.advance_skipped_frames(warm_start_frame);
                }
                continue;
            }
            if let Some(warp_node) = node
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::warp::WarpNode>()
            {
                warp_node.seek_and_prime((resolved_beat - warp_node.start_beat).max(0.0));
            }
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        if let Some(t0) = preroll_start_instant
            && preroll_beats_rendered > 1e-6
        {
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            self.record_beat_render_cost_ms(elapsed_ms, preroll_beats_rendered);
        }

        if (self.current_beat - resolved_beat).abs() > 1e-4 {
            self.current_beat = resolved_beat;
        }

        self.is_running = prev_running;
        self.enable_spectrum = prev_spectrum;
        self.enable_scope = prev_scope;
        self.context.state.realtime_safety_checks = prev_rt;
        self.context.state.auto_bypass_active = prev_bypass;
        self.metronome_sample_pos = super::beat_to_metronome_sample_pos(
            resolved_beat,
            self.sample_rate,
            self.bpm.max(20.0) * self.audio_pll.rate_ratio(),
        );
        self.metronome.seek_sample(self.metronome_sample_pos);
    }

    /// Computes a quantized look-ahead join plan for a peer receiving a lightweight
    /// `TimingKeyframe` (`~150` bytes) over a network with `network_one_way_ms` one-way latency.
    #[must_use]
    pub fn plan_quantized_peer_join(
        &self,
        master_beat: f64,
        network_one_way_ms: f64,
        quantize_beats: f64,
        min_headroom_ms: f64,
        max_tail_beats: f64,
    ) -> QuantizedJoinPlan {
        let beats_per_sec = (self.bpm / 60.0).max(0.001);
        let ms_per_beat = 1000.0 / beats_per_sec;
        let latency_beats = (network_one_way_ms.max(0.0) / 1000.0) * beats_per_sec;
        let estimated_current_beat = (master_beat + latency_beats).max(0.0);

        let q = quantize_beats.max(0.25);
        let mut target_join_beat = ((estimated_current_beat / q).ceil() * q).max(q);
        let mut wall_clock_wait_ms = (target_join_beat - estimated_current_beat) * ms_per_beat;

        let required_wait_ms = min_headroom_ms.max(0.0);
        if wall_clock_wait_ms < required_wait_ms {
            let min_required_beat = estimated_current_beat + (required_wait_ms / ms_per_beat);
            let extra_quantize_steps = ((min_required_beat - target_join_beat) / q).ceil().max(1.0);
            target_join_beat += extra_quantize_steps * q;
            wall_clock_wait_ms = (target_join_beat - estimated_current_beat) * ms_per_beat;
        }

        let adaptive_tail_beats = if self.ewma_ms_per_beat_render > 1e-3 {
            let b = (0.70 * wall_clock_wait_ms) / self.ewma_ms_per_beat_render;
            let q_safe = if b >= 4.0 {
                4.0
            } else if b >= 2.0 {
                2.0
            } else if b >= 1.0 {
                1.0
            } else {
                0.5
            };
            max_tail_beats.min(q_safe)
        } else {
            max_tail_beats
        };
        QuantizedJoinPlan {
            estimated_current_beat,
            target_join_beat,
            wall_clock_wait_ms,
            warm_preroll_beats: adaptive_tail_beats.clamp(0.5, target_join_beat),
            wire_payload_bytes: TIMING_KEYFRAME_WIRE_BYTES,
        }
    }

    /// Records measured CPU wall-clock milliseconds spent rendering `beats_rendered` (`Track P.4`).
    pub fn record_beat_render_cost_ms(&mut self, wall_ms: f64, beats_rendered: f64) {
        if beats_rendered <= 1e-6 || wall_ms <= 0.0 {
            return;
        }
        let s = wall_ms / beats_rendered;
        self.ewma_ms_per_beat_render = if self.ewma_ms_per_beat_render <= 1e-6 {
            s
        } else {
            0.75 * self.ewma_ms_per_beat_render + 0.25 * s
        };
    }

    /// Ingests a 4-timestamp NTP `TimingSync` exchange into [`Self::clock_sync`] (`Track P.3`).
    pub fn ingest_timing_sync_sample(
        &mut self,
        client_send_ms: f64,
        server_recv_ms: f64,
        server_send_ms: f64,
        client_recv_ms: f64,
    ) -> (f64, f64) {
        self.clock_sync.push_sample(super::ClockSyncSample {
            client_tx_ms: client_send_ms,
            server_rx_ms: server_recv_ms,
            server_tx_ms: server_send_ms,
            client_rx_ms: client_recv_ms,
        })
    }

    /// Updates [`Self::audio_pll`] against the remote master playhead (`master_beat` plus
    /// `network_one_way_ms` time-of-flight compensation) over elapsed interval `dt_sec`,
    /// returning the updated sub-sample playback rate ratio in `[0.9995, 1.0005]` (`Track P.3`).
    pub fn sync_pll_to_master_beat(
        &mut self,
        master_beat: f64,
        network_one_way_ms: f64,
        dt_sec: f64,
    ) -> f64 {
        let beats_per_sec = (self.bpm / 60.0).max(0.001);
        let expected_beat = master_beat + (network_one_way_ms.max(0.0) / 1000.0) * beats_per_sec;
        let beat_error = expected_beat - self.current_beat;
        let phase_error_ms = (beat_error / beats_per_sec) * 1000.0;
        self.audio_pll.update(phase_error_ms, dt_sec)
    }

    /// Jumps playback to the start of `section_name`.
    ///
    /// # Errors
    ///
    /// Returns an error string if no compiled graph is loaded or if `section_name` is not found.
    pub fn jump_to_section(
        &mut self,
        section_name: &str,
        _quantized_beats: f64,
    ) -> Result<f64, String> {
        let clean = section_name
            .trim()
            .trim_start_matches('#')
            .trim_start_matches(':')
            .trim_matches('"');

        let graph = self
            .current_graph
            .as_ref()
            .ok_or_else(|| "No compiled graph loaded in AudioRuntime".to_string())?;

        let start_beat = graph
            .sections
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(clean))
            .map(|(_, (start, _dur))| *start)
            .ok_or_else(|| {
                let mut available: Vec<&str> = graph.sections.keys().map(String::as_str).collect();
                available.sort_unstable();
                format!("Section '{clean}' not found in compiled graph (available: {available:?})")
            })?;

        self.seek_to_beat(start_beat);
        Ok(start_beat)
    }

    /// Creates a pre-indexed independent per-track [`LiveSessionLauncher`] bound to this runtime.
    #[must_use]
    pub fn create_session_launcher(&self) -> LiveSessionLauncher {
        LiveSessionLauncher::from_runtime(self)
    }

    /// Creates a zero-allocation post-mix [`MasterPunchInFxProcessor`] sized for `self.sample_rate`.
    #[must_use]
    pub fn create_master_punch_in_fx(&self) -> MasterPunchInFxProcessor {
        MasterPunchInFxProcessor::new(self.sample_rate)
    }

    /// Bakes a performed [`PunchInFxKind`] gesture at `self.current_beat` into canonical `song { }`
    /// automation/marker rows (never hardcoded bar 1).
    #[must_use]
    pub fn bake_punch_in_at_current_beat(
        &self,
        source: &str,
        fx: PunchInFxKind,
        dur_beats: f64,
        intensity: f32,
    ) -> String {
        bake_punch_in_to_source(
            source,
            fx,
            self.current_beat,
            self.beats_per_bar,
            dur_beats,
            intensity,
        )
    }
}
