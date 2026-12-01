use std::collections::HashMap;

use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
};
use bevy::{ecs::message::MessageReader, prelude::*};

/// Minimum dB change required before updating LUFS or True-Peak state parameters,
/// avoiding 60 Hz false-positive `TonaRackState::is_changed()` churn when idle or steady.
const METER_DB_CHANGE_THRESHOLD: f32 = 0.05;
/// Minimum scalar parameter change required before mutating `TonaRackState` or `AnimatedParameterValues`.
const PARAM_STATUS_EPSILON: f32 = 1e-4;
/// Minimum beat-position change required before mutating `Transport::position_beats`.
const POSITION_BEAT_EPSILON: f64 = 1e-6;
/// Minimum deviation between UI `Transport::position_beats` and last engine-reported beat
/// treated as an intentional user seek command.
const USER_SEEK_THRESHOLD_BEATS: f64 = 0.05;
/// Number of in-flight status packets ignored immediately after a UI seek or loop update
/// so stale ring-buffer telemetry never clobbers the freshly requested position.
const SEEK_SETTLE_PACKETS: u8 = 4;
/// Default step size in beats (`1/16`th note).
const DEFAULT_STEP_SIZE_BEATS: f64 = 0.25;
/// Default transport tempo in BPM.
const DEFAULT_TRANSPORT_BPM: f32 = 120.0;
/// Default 4-bar loop end in beats (`16.0` beats in 4/4).
const DEFAULT_LOOP_END_BEATS: f64 = 16.0;
/// Default SMPTE frame rate.
const DEFAULT_SMPTE_FPS: f32 = 24.0;
/// Minimum clip length in beats.
const MIN_CLIP_LENGTH_BEATS: f64 = 0.25;
/// Tolerance when matching an existing loop clip for overdubbing.
const CLIP_MATCH_TOLERANCE: f64 = 0.1;

/// Maximum wall-clock extrapolation window (`80 ms`) advancing `Transport::position_beats` smoothly
/// between audio-thread status packets without drifting if the audio driver pauses.
const MAX_PLAYHEAD_EXTRAPOLATION_SECS: f64 = 0.080;
/// Number of 16th-note sequencer steps per quarter-note beat.
const STEPS_PER_BEAT_F64: f64 = 4.0;
/// Seconds per minute for sample/beat rate conversions.
const SECONDS_PER_MINUTE_F64: f64 = 60.0;

#[derive(Resource, Default, Debug)]
pub struct EngineNodeCpuUsage(pub HashMap<audio_engine::graph::NodeId, u64>);

/// Tracks the last position reported by the audio thread, live latency-compensated audible anchor,
/// and any pending UI seek cooldown so UI seek/loop changes and 60/120 Hz visual playheads stay locked.
#[derive(Resource, Default, Debug)]
pub struct TransportSyncBridge {
    last_engine_beats: f64,
    last_engine_samples: i64,
    pending_seek_target: Option<f64>,
    ignore_status_packets: u8,
    explicit_seek_requested: bool,
    has_engine_anchor: bool,
    has_completed_first_loop: bool,
    anchor_audible_beats: f64,
    anchor_audible_samples: i64,
    anchor_elapsed_secs: f64,
}

impl TransportSyncBridge {
    /// Requests a deterministic seek/rewind on the audio engine even when already near `beat`.
    pub fn request_seek_to_beat(&mut self, transport: &mut Transport, beat: f64) {
        let clamped = beat.max(0.0);
        transport.position_beats = clamped;
        transport.position_samples = 0;
        transport.current_step = (clamped * STEPS_PER_BEAT_F64).floor() as usize;
        self.explicit_seek_requested = true;
        self.has_engine_anchor = false;
        self.has_completed_first_loop = clamped > 0.5;
        self.anchor_audible_beats = clamped;
        self.anchor_audible_samples = 0;
        self.anchor_elapsed_secs = 0.0;
    }
}

#[derive(Debug)]
/// Plugin for high-level music logic (`Transport`, recording, and telemetry polling).
pub struct MusicPlugin;

impl Plugin for MusicPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Transport>()
            .init_resource::<RecordingContext>()
            .init_resource::<StepRecordState>()
            .init_resource::<EngineNodeCpuUsage>()
            .init_resource::<TransportSyncBridge>()
            .add_systems(Update, (sync_transport, poll_audio_status).chain())
            .add_systems(Update, flush_recording)
            .add_systems(Update, handle_step_recording);
    }
}

#[derive(Clone, Debug)]
struct SyncedTransportControl {
    is_playing: bool,
    is_recording: bool,
    bpm: f32,
    playback_speed: f32,
    time_sig_map: Vec<(f64, u16, u16)>,
    loop_enabled: bool,
    loop_start: f64,
    loop_end: f64,
    smpte_frame_rate: f32,
    smpte_offset_seconds: f64,
}

impl SyncedTransportControl {
    /// Zero-allocation comparison against `Transport` (no `time_sig_map` clone!).
    fn matches(&self, t: &Transport) -> bool {
        self.is_playing == t.is_playing
            && self.is_recording == t.is_recording
            && self.bpm == t.bpm
            && self.playback_speed == t.playback_speed
            && self.loop_enabled == t.loop_enabled
            && self.loop_start == t.loop_start
            && self.loop_end == t.loop_end
            && self.smpte_frame_rate == t.smpte_frame_rate
            && self.smpte_offset_seconds == t.smpte_offset_seconds
            && self.time_sig_map.as_slice() == t.time_sig_map.as_slice()
    }

    fn update_from(&mut self, t: &Transport) {
        self.is_playing = t.is_playing;
        self.is_recording = t.is_recording;
        self.bpm = t.bpm;
        self.playback_speed = t.playback_speed;
        self.loop_enabled = t.loop_enabled;
        self.loop_start = t.loop_start;
        self.loop_end = t.loop_end;
        self.smpte_frame_rate = t.smpte_frame_rate;
        self.smpte_offset_seconds = t.smpte_offset_seconds;
        if self.time_sig_map.as_slice() != t.time_sig_map.as_slice() {
            self.time_sig_map.clone_from(&t.time_sig_map);
        }
    }

    fn from_transport(t: &Transport) -> Self {
        Self {
            is_playing: t.is_playing,
            is_recording: t.is_recording,
            bpm: t.bpm,
            playback_speed: t.playback_speed,
            time_sig_map: t.time_sig_map.clone(),
            loop_enabled: t.loop_enabled,
            loop_start: t.loop_start,
            loop_end: t.loop_end,
            smpte_frame_rate: t.smpte_frame_rate,
            smpte_offset_seconds: t.smpte_offset_seconds,
        }
    }
}

fn sync_transport(
    transport: Res<Transport>,
    backend: Res<crate::audio::backend::AudioBackend>,
    mut bridge: ResMut<TransportSyncBridge>,
    mut last_synced: Local<Option<SyncedTransportControl>>,
) {
    let explicit_seek = bridge.explicit_seek_requested;
    if !transport.is_changed() && !explicit_seek && last_synced.is_some() {
        return;
    }

    let is_initial_sync = last_synced.is_none();
    let prev_snapshot = last_synced.clone();
    let control_changed = prev_snapshot
        .as_ref()
        .is_none_or(|prev| !prev.matches(&transport));
    let user_seeked = explicit_seek
        || (!is_initial_sync
            && ((transport.position_beats - bridge.last_engine_beats).abs()
                > USER_SEEK_THRESHOLD_BEATS
                || transport.position_samples != bridge.last_engine_samples));

    if !control_changed && !user_seeked {
        return;
    }

    if let Some(ref mut prev) = *last_synced {
        prev.update_from(&transport);
    } else {
        *last_synced = Some(SyncedTransportControl::from_transport(&transport));
    }

    if explicit_seek {
        bridge.explicit_seek_requested = false;
    }

    if is_initial_sync || user_seeked {
        if user_seeked {
            bridge.last_engine_beats = transport.position_beats;
            bridge.last_engine_samples = transport.position_samples;
            bridge.pending_seek_target = Some(transport.position_beats);
            bridge.ignore_status_packets = SEEK_SETTLE_PACKETS;
        }
        if let Err(e) =
            backend
                .command_sender
                .send(crate::audio::backend::AudioCommand::UpdateTransport(
                    audio_engine::graph::Transport {
                        playing: transport.is_playing,
                        recording: transport.is_recording,
                        bpm: transport.bpm,
                        tempo_map: None,
                        playback_speed: transport.playback_speed,
                        time_sig_map: transport.time_sig_map.clone().into(),
                        position: transport.position_beats,
                        position_samples: transport.position_samples,
                        bar_beat: transport.position_beats,
                        loop_enabled: transport.loop_enabled,
                        loop_start: transport.loop_start,
                        loop_end: transport.loop_end,
                        smpte_frame_rate: transport.smpte_frame_rate,
                        smpte_offset_seconds: transport.smpte_offset_seconds,
                    },
                ))
        {
            error!("Failed to send UpdateTransport command: {:?}", e);
        }
        return;
    }

    // Granular non-positional updates: preserve the audio thread's sample-accurate playhead
    // (`position` + `position_samples`) across BPM, Play/Pause, Loop, and meter edits!
    let Some(prev) = prev_snapshot else {
        return;
    };
    if (prev.bpm - transport.bpm).abs() > f32::EPSILON
        && let Err(e) =
            backend
                .command_sender
                .send(crate::audio::backend::AudioCommand::SetTransportTempo(
                    transport.bpm,
                ))
    {
        error!("Failed to send SetTransportTempo command: {:?}", e);
    }
    if prev.is_recording != transport.is_recording
        && let Err(e) =
            backend
                .command_sender
                .send(crate::audio::backend::AudioCommand::SetTransportRecording(
                    transport.is_recording,
                ))
    {
        error!("Failed to send SetTransportRecording command: {:?}", e);
    }
    let config_changed = prev.loop_enabled != transport.loop_enabled
        || (prev.loop_start - transport.loop_start).abs() > POSITION_BEAT_EPSILON
        || (prev.loop_end - transport.loop_end).abs() > POSITION_BEAT_EPSILON
        || (prev.playback_speed - transport.playback_speed).abs() > f32::EPSILON
        || (prev.smpte_frame_rate - transport.smpte_frame_rate).abs() > f32::EPSILON
        || (prev.smpte_offset_seconds - transport.smpte_offset_seconds).abs()
            > POSITION_BEAT_EPSILON
        || prev.time_sig_map.as_slice() != transport.time_sig_map.as_slice();
    if config_changed
        && let Err(e) = backend.command_sender.send(
            crate::audio::backend::AudioCommand::UpdateTransportConfig {
                playback_speed: transport.playback_speed,
                time_sig_map: transport.time_sig_map.clone().into(),
                loop_enabled: transport.loop_enabled,
                loop_start: transport.loop_start,
                loop_end: transport.loop_end,
                smpte_frame_rate: transport.smpte_frame_rate,
                smpte_offset_seconds: transport.smpte_offset_seconds,
            },
        )
    {
        error!("Failed to send UpdateTransportConfig command: {:?}", e);
    }
    if prev.is_playing != transport.is_playing
        && let Err(e) =
            backend
                .command_sender
                .send(crate::audio::backend::AudioCommand::SetTransportPlaying(
                    transport.is_playing,
                ))
    {
        error!("Failed to send SetTransportPlaying command: {:?}", e);
    }
}

#[derive(Resource, Default, Debug)]
pub struct RecordingContext {
    pub pending_events: Vec<(audio_engine::graph::NodeId, f64, TimedMidiEvent)>,
}

#[derive(Resource, Debug)]
pub struct StepRecordState {
    pub active: bool,
    pub current_step: f64,
    pub step_size: f64,
    pub track_target: usize,
}

impl Default for StepRecordState {
    fn default() -> Self {
        Self {
            active: false,
            current_step: 0.0,
            step_size: DEFAULT_STEP_SIZE_BEATS,
            track_target: 0,
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct PollAudioStatusParams<'w, 's> {
    status_reader: MessageReader<'w, 's, crate::audio::backend::StatusUpdateEvent>,
    recording_context: ResMut<'w, RecordingContext>,
    transport: ResMut<'w, Transport>,
    bridge: ResMut<'w, TransportSyncBridge>,
    state: ResMut<'w, crate::core::state::TonaRackState>,
    animated_values: Option<ResMut<'w, crate::ui::sync::AnimatedParameterValues>>,
    node_cpu_usage: ResMut<'w, EngineNodeCpuUsage>,
    spectrum_bands: Option<ResMut<'w, crate::ui::widgets::spectrum::SpectrumBands>>,
    backend: Option<Res<'w, crate::audio::backend::AudioBackend>>,
    time: Option<Res<'w, Time>>,
}

impl std::fmt::Debug for PollAudioStatusParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PollAudioStatusParams")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
struct RawEngineTransportReading {
    current_step: usize,
    position_samples: i64,
    position_beats: f64,
    bpm: f32,
    playing: bool,
    loop_enabled: bool,
    loop_start: f64,
    loop_end: f64,
    sample_rate_hz: f32,
    output_latency_frames: u32,
}

/// Computes the audible `(step, samples, beats)` playhead at speaker output by subtracting
/// `output_latency_frames`, wrapping seamlessly across `[loop_start, loop_end)` after loop 1.
#[must_use]
fn compute_audible_transport_position(
    raw: RawEngineTransportReading,
    playback_speed: f32,
    has_completed_first_loop: bool,
) -> (usize, i64, f64) {
    let lat_frames = i64::from(raw.output_latency_frames);
    let speed = f64::from(playback_speed.max(0.0));
    if lat_frames <= 0
        || !raw.playing
        || raw.sample_rate_hz <= 0.0
        || raw.bpm <= 0.0
        || speed <= 0.0
    {
        return (raw.current_step, raw.position_samples, raw.position_beats);
    }
    let beats_per_sec = (f64::from(raw.bpm) * speed) / SECONDS_PER_MINUTE_F64;
    let lat_beats = (lat_frames as f64) * beats_per_sec / f64::from(raw.sample_rate_hz);
    let loop_span = raw.loop_end - raw.loop_start;
    let audible_beats = if raw.loop_enabled && loop_span > POSITION_BEAT_EPSILON {
        let shifted = raw.position_beats - lat_beats;
        if shifted >= raw.loop_start {
            shifted
        } else if has_completed_first_loop {
            raw.loop_start + (shifted - raw.loop_start).rem_euclid(loop_span)
        } else {
            shifted.max(raw.loop_start.max(0.0))
        }
    } else {
        (raw.position_beats - lat_beats).max(0.0)
    };
    let audible_samples = if raw.loop_enabled && has_completed_first_loop && loop_span > 0.0 {
        if beats_per_sec > 0.0 {
            ((audible_beats / beats_per_sec) * f64::from(raw.sample_rate_hz)).round() as i64
        } else {
            raw.position_samples
        }
    } else {
        (raw.position_samples - lat_frames).max(0)
    };
    let audible_step = ((audible_beats * STEPS_PER_BEAT_F64).floor().max(0.0)) as usize;
    (audible_step, audible_samples, audible_beats)
}

/// Compares two dB telemetry readings, returning `false` for steady or identical `-inf` silence.
fn meter_db_changed(old: f32, new: f32) -> bool {
    if !old.is_finite() || !new.is_finite() {
        return old.to_bits() != new.to_bits();
    }
    (new - old).abs() > METER_DB_CHANGE_THRESHOLD
}

/// Updates a control parameter on `node_id` strictly when it differs by more than `threshold`,
/// avoiding `ResMut<TonaRackState>::deref_mut` when the value is unchanged.
fn set_node_control_if_changed(
    state: &mut ResMut<'_, crate::core::state::TonaRackState>,
    node_id: uuid::Uuid,
    param_name: &str,
    new_val: f32,
    is_db_meter: bool,
) {
    let should_write = match state
        .nodes
        .get(&node_id)
        .and_then(|nd| nd.state.get_parameter(param_name))
    {
        Some(DataValue::Control(old)) => {
            if is_db_meter {
                meter_db_changed(old, new_val)
            } else if !old.is_finite() || !new_val.is_finite() {
                old.to_bits() != new_val.to_bits()
            } else {
                (new_val - old).abs() > PARAM_STATUS_EPSILON
            }
        }
        Some(_) => true,
        None => state.nodes.contains_key(&node_id),
    };
    if should_write && let Some(node_data) = state.nodes.get_mut(&node_id) {
        node_data
            .state
            .set_parameter(param_name, DataValue::Control(new_val));
    }
}

fn poll_audio_status(mut params: PollAudioStatusParams, mut last_position: Local<f64>) {
    let (sample_rate_hz, output_latency_frames) = params
        .backend
        .as_deref()
        .map_or((audio_engine::constants::DEFAULT_SAMPLE_RATE, 0), |b| {
            (b.live_sample_rate_hz(), b.live_output_latency_frames())
        });
    let mut saw_transport_packet = false;

    for event in params.status_reader.read() {
        match &event.0 {
            audio_engine::status::StatusUpdate::RecordedMidiEvent(id, beat, ev) => {
                params
                    .recording_context
                    .pending_events
                    .push((*id, *beat, *ev));
            }
            audio_engine::status::StatusUpdate::TransportPosition {
                current_step,
                position_samples,
                position_beats,
                bpm,
                playing,
                loop_enabled,
                loop_start,
                loop_end,
            } => {
                saw_transport_packet = true;
                handle_transport_position(
                    &mut params.recording_context,
                    &mut params.state,
                    &mut params.transport,
                    &mut params.bridge,
                    &mut last_position,
                    RawEngineTransportReading {
                        current_step: *current_step,
                        position_samples: *position_samples,
                        position_beats: *position_beats,
                        bpm: *bpm,
                        playing: *playing,
                        loop_enabled: *loop_enabled,
                        loop_start: *loop_start,
                        loop_end: *loop_end,
                        sample_rate_hz,
                        output_latency_frames,
                    },
                );
            }
            audio_engine::status::StatusUpdate::Lufs {
                node_id,
                integrated,
                momentary,
                short_term,
            } => {
                if let Some(ref mut anim_vals) = params.animated_values {
                    update_animated_meter(anim_vals, node_id.0, "lufs_integrated", *integrated);
                    update_animated_meter(anim_vals, node_id.0, "lufs_momentary", *momentary);
                    update_animated_meter(anim_vals, node_id.0, "lufs_short_term", *short_term);
                } else {
                    update_lufs_state(
                        &mut params.state,
                        node_id,
                        *integrated,
                        *momentary,
                        *short_term,
                    );
                }
            }
            audio_engine::status::StatusUpdate::TruePeak(node_id, peak) => {
                if let Some(ref mut anim_vals) = params.animated_values {
                    update_animated_meter(anim_vals, node_id.0, "true_peak", *peak);
                } else {
                    set_node_control_if_changed(
                        &mut params.state,
                        node_id.0,
                        "true_peak",
                        *peak,
                        true,
                    );
                }
            }
            audio_engine::status::StatusUpdate::ParameterUpdate {
                node_id,
                param_id,
                value,
            } => {
                set_node_control_if_changed(
                    &mut params.state,
                    node_id.0,
                    param_id.as_str(),
                    *value,
                    false,
                );
            }
            audio_engine::status::StatusUpdate::ParameterDisplayValue {
                node_id,
                param_id,
                value,
            } => {
                if let Some(ref mut anim_vals) = params.animated_values {
                    let unchanged = anim_vals
                        .get_value(node_id.0, param_id.as_str())
                        .is_some_and(|old| (old - *value).abs() <= PARAM_STATUS_EPSILON);
                    if !unchanged {
                        anim_vals.set_value(node_id.0, param_id.as_str(), *value);
                    }
                }
            }
            audio_engine::status::StatusUpdate::NodeCpuUsage {
                node_id,
                duration_us,
            } => {
                if params.node_cpu_usage.0.get(node_id).copied() != Some(*duration_us) {
                    params.node_cpu_usage.0.insert(*node_id, *duration_us);
                }
            }
            audio_engine::status::StatusUpdate::SpectrumData(_, bands) => {
                if let Some(ref mut spectrum_bands) = params.spectrum_bands
                    && spectrum_bands.bands != *bands
                {
                    spectrum_bands.bands = *bands;
                }
            }
            _ => {}
        }
    }

    if !params.transport.is_playing {
        params.bridge.has_engine_anchor = false;
    } else if !saw_transport_packet
        && params.bridge.has_engine_anchor
        && params.bridge.ignore_status_packets == 0
        && let Some(ref time) = params.time
    {
        advance_smooth_visual_playhead(
            &mut params.transport,
            &mut params.bridge,
            time.delta_secs_f64(),
            sample_rate_hz,
        );
    }
}

fn advance_smooth_visual_playhead(
    transport: &mut ResMut<'_, Transport>,
    bridge: &mut TransportSyncBridge,
    dt_secs: f64,
    sample_rate_hz: f32,
) {
    if !(dt_secs > 0.0 && dt_secs.is_finite())
        || bridge.anchor_elapsed_secs >= MAX_PLAYHEAD_EXTRAPOLATION_SECS
        || transport.bpm <= 0.0
    {
        return;
    }
    let speed = f64::from(transport.playback_speed.max(0.0));
    if speed <= 0.0 {
        return;
    }
    bridge.anchor_elapsed_secs =
        (bridge.anchor_elapsed_secs + dt_secs).min(MAX_PLAYHEAD_EXTRAPOLATION_SECS);
    let beats_per_sec = (f64::from(transport.bpm) * speed) / SECONDS_PER_MINUTE_F64;
    let delta_beats = bridge.anchor_elapsed_secs * beats_per_sec;
    let loop_span = transport.loop_end - transport.loop_start;
    let next_beats = if transport.loop_enabled && loop_span > POSITION_BEAT_EPSILON {
        transport.loop_start
            + (bridge.anchor_audible_beats + delta_beats - transport.loop_start)
                .rem_euclid(loop_span)
    } else {
        (bridge.anchor_audible_beats + delta_beats).max(0.0)
    };
    let sr = f64::from(sample_rate_hz.max(1.0));
    let next_samples = if transport.loop_enabled && loop_span > POSITION_BEAT_EPSILON {
        ((next_beats / beats_per_sec) * sr).round() as i64
    } else {
        let delta_samples = (bridge.anchor_elapsed_secs * sr).round() as i64;
        bridge.anchor_audible_samples.saturating_add(delta_samples)
    };
    let next_step = ((next_beats * STEPS_PER_BEAT_F64).floor().max(0.0)) as usize;
    bridge.last_engine_beats = next_beats;
    bridge.last_engine_samples = next_samples;
    if transport.current_step != next_step
        || transport.position_samples != next_samples
        || (transport.position_beats - next_beats).abs() > POSITION_BEAT_EPSILON
    {
        transport.current_step = next_step;
        transport.position_samples = next_samples;
        transport.position_beats = next_beats;
    }
}

fn handle_transport_position(
    recording_context: &mut RecordingContext,
    state: &mut ResMut<'_, crate::core::state::TonaRackState>,
    transport: &mut ResMut<'_, Transport>,
    bridge: &mut TransportSyncBridge,
    last_position: &mut f64,
    raw: RawEngineTransportReading,
) {
    if bridge.ignore_status_packets > 0 {
        let reached_seek = bridge
            .pending_seek_target
            .is_some_and(|target| (raw.position_beats - target).abs() <= USER_SEEK_THRESHOLD_BEATS);
        if reached_seek {
            bridge.ignore_status_packets = 0;
            bridge.pending_seek_target = None;
        } else {
            bridge.ignore_status_packets -= 1;
            if bridge.ignore_status_packets == 0 {
                bridge.pending_seek_target = None;
            }
            return;
        }
    }

    let loop_active = transport.loop_enabled || raw.loop_enabled;
    let eff_loop_start = if transport.loop_enabled {
        transport.loop_start
    } else {
        raw.loop_start
    };
    let eff_loop_end = if transport.loop_enabled && transport.loop_end > transport.loop_start {
        transport.loop_end
    } else {
        raw.loop_end
    };
    if loop_active {
        if raw.position_beats < *last_position
            || raw.position_beats > eff_loop_start + DEFAULT_STEP_SIZE_BEATS
        {
            bridge.has_completed_first_loop = true;
        }
        if raw.position_beats < *last_position && transport.is_recording {
            let close_beat = if eff_loop_end > eff_loop_start {
                eff_loop_end
            } else {
                *last_position
            };
            close_held_overdub_notes(recording_context, close_beat.max(*last_position));
            commit_recording_pass(recording_context, state, transport);
        }
    }
    *last_position = raw.position_beats;

    let (audible_step, audible_samples, audible_beats) = compute_audible_transport_position(
        RawEngineTransportReading {
            loop_enabled: loop_active,
            loop_start: eff_loop_start,
            loop_end: eff_loop_end,
            ..raw
        },
        transport.playback_speed,
        bridge.has_completed_first_loop,
    );

    bridge.last_engine_beats = audible_beats;
    bridge.last_engine_samples = audible_samples;
    bridge.anchor_audible_beats = audible_beats;
    bridge.anchor_audible_samples = audible_samples;
    bridge.anchor_elapsed_secs = 0.0;
    bridge.has_engine_anchor = raw.playing && transport.is_playing;

    // Strictly avoid `DerefMut` on `ResMut<Transport>` when paused/unchanged.
    if transport.current_step != audible_step
        || transport.position_samples != audible_samples
        || (transport.position_beats - audible_beats).abs() > POSITION_BEAT_EPSILON
    {
        transport.current_step = audible_step;
        transport.position_samples = audible_samples;
        transport.position_beats = audible_beats;
    }
}

/// Closes any open `NoteOn` events in `recording_context` at `loop_end_beat` when the
/// transport wraps back to `loop_start`, preventing stuck hanging notes in overdubbed clips.
fn close_held_overdub_notes(recording_context: &mut RecordingContext, loop_end_beat: f64) {
    if recording_context.pending_events.is_empty() {
        return;
    }
    let mut open_notes: HashMap<(audio_engine::graph::NodeId, u8, u8), usize> = HashMap::new();
    for &(node_id, _, ev) in &recording_context.pending_events {
        match ev.event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } if velocity > 0.0 => {
                *open_notes.entry((node_id, channel, note)).or_insert(0) += 1;
            }
            MidiEvent::NoteOff { channel, note, .. } | MidiEvent::NoteOn { channel, note, .. } => {
                if let Some(count) = open_notes.get_mut(&(node_id, channel, note)) {
                    *count = count.saturating_sub(1);
                }
            }
            _ => {}
        }
    }
    for ((node_id, channel, note), open_count) in open_notes {
        for _ in 0..open_count {
            recording_context.pending_events.push((
                node_id,
                loop_end_beat,
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel,
                        note,
                        velocity: 0.0,
                    },
                },
            ));
        }
    }
}

fn update_animated_meter(
    anim_vals: &mut ResMut<'_, crate::ui::sync::AnimatedParameterValues>,
    node_id: uuid::Uuid,
    param_name: &str,
    new_val: f32,
) {
    let changed = anim_vals
        .get_value(node_id, param_name)
        .is_none_or(|old| meter_db_changed(old, new_val));
    if changed {
        anim_vals.set_value(node_id, param_name, new_val);
    }
}

fn update_lufs_state(
    state: &mut ResMut<'_, crate::core::state::TonaRackState>,
    node_id: &audio_engine::graph::NodeId,
    integrated: f32,
    momentary: f32,
    short_term: f32,
) {
    set_node_control_if_changed(state, node_id.0, "lufs_integrated", integrated, true);
    set_node_control_if_changed(state, node_id.0, "lufs_momentary", momentary, true);
    set_node_control_if_changed(state, node_id.0, "lufs_short_term", short_term, true);
}

pub fn flush_recording(
    transport: Res<Transport>,
    mut was_recording: Local<bool>,
    mut recording_context: ResMut<RecordingContext>,
    mut state: ResMut<crate::core::state::TonaRackState>,
) {
    if *was_recording && !transport.is_recording {
        let events = std::mem::take(&mut recording_context.pending_events);
        if !events.is_empty() {
            info!(
                "RECORDING FINISHED: Captured {} MIDI events. Compiling into Clips...",
                events.len()
            );
            compile_events_into_clips(events, &mut state);
        }
    }
    *was_recording = transport.is_recording;
}

fn compile_events_into_clips(
    events: Vec<(audio_engine::graph::NodeId, f64, TimedMidiEvent)>,
    state: &mut crate::core::state::TonaRackState,
) {
    let mut node_events: HashMap<audio_engine::graph::NodeId, Vec<(f64, TimedMidiEvent)>> =
        HashMap::new();
    for (node_id, beat, event) in events {
        node_events.entry(node_id).or_default().push((beat, event));
    }

    let Some(arranger) =
        state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
    else {
        warn!("ArrangerState not found in TonaRackState! Clips were NOT saved.");
        return;
    };

    for (node_id, mut evs) in node_events {
        evs.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(clip) = create_clip_from_events(node_id, evs) {
            arranger.clips.push(clip);
        }
    }
}

fn create_clip_from_events(
    node_id: audio_engine::graph::NodeId,
    evs: Vec<(f64, TimedMidiEvent)>,
) -> Option<audio_engine::data_model::arranger::Clip> {
    let first_beat = evs.first()?.0;
    let last_beat = evs.last().map_or(first_beat, |e| e.0);

    let midi_events: Vec<audio_engine::data_model::arranger::ClipMidiEvent> = evs
        .into_iter()
        .map(|(b, e)| audio_engine::data_model::arranger::ClipMidiEvent {
            beat_offset: (b - first_beat).max(0.0),
            event: e.event,
        })
        .collect();

    info!(
        "Created Unquantized MIDI Clip for Node {:?}: {} events, start={:.2}, length={:.2}",
        node_id,
        midi_events.len(),
        first_beat,
        last_beat - first_beat
    );

    Some(audio_engine::data_model::arranger::Clip {
        start_beat: first_beat,
        length_beats: (last_beat - first_beat).max(MIN_CLIP_LENGTH_BEATS),
        start_bar: 0,
        length_bars: 0,
        track_target: 0,
        data: audio_engine::data_model::arranger::ClipData::Midi(midi_events),
        preset_override: None,
        detected_bpm: None,
        target_duration_beats: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        warp_mode: audio_engine::data_model::arranger::WarpMode::None,
        warp_markers: Vec::new(),
        pitch_curve: None,
        length_override: None,
        dynamic_length_variations: Vec::new(),
    })
}

fn commit_recording_pass(
    recording_context: &mut RecordingContext,
    state: &mut crate::core::state::TonaRackState,
    transport: &Transport,
) {
    let events = std::mem::take(&mut recording_context.pending_events);
    if events.is_empty() {
        return;
    }

    let mut node_events: HashMap<audio_engine::graph::NodeId, Vec<(f64, TimedMidiEvent)>> =
        HashMap::new();
    for (node_id, beat, event) in events {
        node_events.entry(node_id).or_default().push((beat, event));
    }

    let Some(arranger) =
        state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
    else {
        return;
    };

    for (node_id, mut evs) in node_events {
        evs.sort_by(|a, b| a.0.total_cmp(&b.0));
        if evs.is_empty() {
            continue;
        }

        debug!(
            "Committing {} recording events for node {:?}",
            evs.len(),
            node_id
        );

        let track_target = 0;
        let clip_found = overdub_into_existing_clip(arranger, &evs, transport, track_target);
        if !clip_found {
            create_new_recording_clip(arranger, evs, transport, track_target);
        }
    }
}

fn overdub_into_existing_clip(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    evs: &[(f64, TimedMidiEvent)],
    transport: &Transport,
    track_target: usize,
) -> bool {
    let loop_len = (transport.loop_end - transport.loop_start).max(MIN_CLIP_LENGTH_BEATS);
    for clip in &mut arranger.clips {
        if clip.track_target == track_target
            && let audio_engine::data_model::arranger::ClipData::Midi(existing_events) =
                &mut clip.data
            && (clip.start_beat - transport.loop_start).abs() < CLIP_MATCH_TOLERANCE
            && (clip.length_beats - loop_len).abs() < CLIP_MATCH_TOLERANCE
        {
            for (b, e) in evs {
                existing_events.push(audio_engine::data_model::arranger::ClipMidiEvent {
                    beat_offset: (*b - clip.start_beat).clamp(0.0, loop_len),
                    event: e.event,
                });
            }
            existing_events.sort_by(|a, b| a.beat_offset.total_cmp(&b.beat_offset));
            info!("Overdubbed events into existing clip");
            return true;
        }
    }
    false
}

fn create_new_recording_clip(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    evs: Vec<(f64, TimedMidiEvent)>,
    transport: &Transport,
    track_target: usize,
) {
    let loop_len = (transport.loop_end - transport.loop_start).max(MIN_CLIP_LENGTH_BEATS);
    let midi_events: Vec<audio_engine::data_model::arranger::ClipMidiEvent> = evs
        .into_iter()
        .map(|(b, e)| audio_engine::data_model::arranger::ClipMidiEvent {
            beat_offset: (b - transport.loop_start).clamp(0.0, loop_len),
            event: e.event,
        })
        .collect();

    arranger
        .clips
        .push(audio_engine::data_model::arranger::Clip {
            start_beat: transport.loop_start,
            length_beats: loop_len,
            start_bar: 0,
            length_bars: 0,
            track_target,
            data: audio_engine::data_model::arranger::ClipData::Midi(midi_events),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: audio_engine::data_model::arranger::WarpMode::None,
            warp_markers: Vec::new(),
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: Vec::new(),
        });
    info!("Created new clip for overdub pass");
}

pub fn handle_step_recording(
    mut step_record_state: ResMut<StepRecordState>,
    midi_note_reader: Option<MessageReader<crate::audio::midi_mapping::MidiNoteMessage>>,
    mut state: ResMut<crate::core::state::TonaRackState>,
) {
    if !step_record_state.active {
        return;
    }

    let Some(mut reader) = midi_note_reader else {
        return;
    };

    for event in reader.read() {
        if event.is_on {
            let current_step = step_record_state.current_step;
            let step_size = step_record_state.step_size;
            let track_target = step_record_state.track_target;

            if let Some(arranger) =
                state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
            {
                let note_data = (step_size, event.channel, event.note, event.velocity);
                let inserted =
                    try_insert_into_existing_clip(arranger, current_step, track_target, note_data);
                if !inserted {
                    create_step_note_clip(arranger, current_step, track_target, note_data);
                }
            }

            step_record_state.current_step += step_size;
        }
    }
}

fn try_insert_into_existing_clip(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    current_step: f64,
    track_target: usize,
    note: (f64, u8, u8, f32),
) -> bool {
    let (step_size, channel, note_val, velocity) = note;
    for clip in &mut arranger.clips {
        if clip.track_target == track_target
            && let audio_engine::data_model::arranger::ClipData::Midi(events) = &mut clip.data
            && current_step >= clip.start_beat
            && current_step < clip.start_beat + clip.length_beats
        {
            let beat_offset = current_step - clip.start_beat;
            events.push(audio_engine::data_model::arranger::ClipMidiEvent {
                beat_offset,
                event: MidiEvent::NoteOn {
                    channel,
                    note: note_val,
                    velocity,
                },
            });
            events.push(audio_engine::data_model::arranger::ClipMidiEvent {
                beat_offset: beat_offset + step_size,
                event: MidiEvent::NoteOff {
                    channel,
                    note: note_val,
                    velocity: 0.0,
                },
            });
            clip.length_beats = clip.length_beats.max(beat_offset + step_size);
            return true;
        }
    }
    false
}

fn create_step_note_clip(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    current_step: f64,
    track_target: usize,
    note: (f64, u8, u8, f32),
) {
    let (step_size, channel, note_val, velocity) = note;
    let events = vec![
        audio_engine::data_model::arranger::ClipMidiEvent {
            beat_offset: 0.0,
            event: MidiEvent::NoteOn {
                channel,
                note: note_val,
                velocity,
            },
        },
        audio_engine::data_model::arranger::ClipMidiEvent {
            beat_offset: step_size,
            event: MidiEvent::NoteOff {
                channel,
                note: note_val,
                velocity: 0.0,
            },
        },
    ];

    arranger
        .clips
        .push(audio_engine::data_model::arranger::Clip {
            start_beat: current_step,
            length_beats: step_size,
            start_bar: 0,
            length_bars: 0,
            track_target,
            data: audio_engine::data_model::arranger::ClipData::Midi(events),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: audio_engine::data_model::arranger::WarpMode::None,
            warp_markers: Vec::new(),
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: Vec::new(),
        });
}

#[derive(Resource, Debug, Clone)]
/// Transport state (Play/Stop, BPM, Time Signatures, and Loop points).
pub struct Transport {
    /// Is the transport playing?
    pub is_playing: bool,
    /// Is recording enabled?
    pub is_recording: bool,
    /// Beats per minute.
    pub bpm: f32,
    /// Playback speed multiplier (tape speed).
    pub playback_speed: f32,
    /// Current beat step.
    pub current_step: usize,
    /// Exact position in samples.
    pub position_samples: i64,
    /// Position in beats.
    pub position_beats: f64,
    /// Time signature map: (`beat_position`, numerator, denominator).
    pub time_sig_map: Vec<(f64, u16, u16)>,
    /// Is looping enabled?
    pub loop_enabled: bool,
    /// Loop start position in beats.
    pub loop_start: f64,
    /// Loop end position in beats.
    pub loop_end: f64,
    /// SMPTE frame rate (e.g., 24.0, 25.0, 29.97, 30.0).
    pub smpte_frame_rate: f32,
    /// SMPTE offset in seconds (where the timeline starts relative to absolute timecode).
    pub smpte_offset_seconds: f64,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            is_playing: false,
            is_recording: false,
            bpm: DEFAULT_TRANSPORT_BPM,
            playback_speed: 1.0,
            current_step: 0,
            position_samples: 0,
            position_beats: 0.0,
            time_sig_map: vec![(0.0, 4, 4)],
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: DEFAULT_LOOP_END_BEATS,
            smpte_frame_rate: DEFAULT_SMPTE_FPS,
            smpte_offset_seconds: 0.0,
        }
    }
}
