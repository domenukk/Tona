use serde::{Deserialize, Serialize};

use crate::{ProcessContext, buffer_pool::AudioBufferPool};

/// Serialized state for the Timeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelineState {
    /// Whether the timeline is currently playing.
    pub playing: bool,
    /// Whether the timeline is currently recording.
    pub is_recording: bool,
    /// Current playback position in beats.
    pub current_position_beats: f64,
    /// Current tempo in Beats Per Minute (BPM).
    pub current_tempo: f32,
    /// Playback speed multiplier (1.0 is normal speed).
    pub playback_speed: f32,
}

impl Default for TimelineState {
    fn default() -> Self {
        Self {
            playing: false,
            is_recording: false,
            current_position_beats: 0.0,
            current_tempo: 120.0,
            playback_speed: 1.0,
        }
    }
}

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
pub struct LinkTransportSync {
    pub link_session: rusty_link::AblLink,
    pub enabled: bool,
    pub quantum: f64,
}

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
impl core::fmt::Debug for LinkTransportSync {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LinkTransportSync")
            .field("enabled", &self.enabled)
            .field("quantum", &self.quantum)
            .finish_non_exhaustive()
    }
}

/// Node that manages the global timeline, providing position and tempo information.
#[audio_engine_macros::audio_node]
#[node(
    name = "Timeline",
    doc = "docs/modules/timeline.md",
    source,
    manual_state
)]
#[inputs(
    play(Control, doc = "Play Trigger"),
    stop(Control, doc = "Stop Trigger"),
    record(Control, doc = "Record State")
)]
#[outputs(
    position_out(Audio, required, doc = "Current Position Ramp"),
    tempo_out(Control, required, doc = "Current Tempo"),
    recording_out(Control, required, doc = "Current Record State")
)]
#[derive(Debug)]
pub struct TimelineNode {
    /// The current state of the timeline.
    pub state: TimelineState,
    #[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
    /// Optional Link session synchronization constraints.
    pub link_sync: Option<LinkTransportSync>,

    #[parameter(label = "BPM", min = 20.0, max = 300.0, default = 120.0)]
    pub bpm: f32,
    #[parameter(label = "Playing", min = 0.0, max = 1.0, default = 0.0, integer)]
    pub playing: f32,
    #[parameter(label = "Recording", min = 0.0, max = 1.0, default = 0.0, integer)]
    pub recording: f32,
    #[parameter(label = "Speed", min = 0.1, max = 4.0, default = 1.0)]
    pub playback_speed: f32,
    #[parameter(label = "Scrub", min = 0.0, max = 1024.0, default = 0.0)]
    pub scrub_beats: f32,
    /// Sample position counter since start or last reset.
    pub current_sample: u64,
    pub triggered_playing: Option<bool>,
    pub triggered_recording: Option<bool>,
    pub last_applied_scrub_beats: f32,
    /// Exact Q63.64 fixed-point beat position synchronized with `state.current_position_beats`.
    #[doc(hidden)]
    pub position_q64: i128,
    /// Raw IEEE-754 bits of `state.current_position_beats` last written by `process`.
    #[doc(hidden)]
    pub last_synced_position_bits: u64,
}

impl Default for TimelineNode {
    fn default() -> Self {
        Self {
            state: TimelineState::default(),
            #[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
            link_sync: None,
            bpm: 120.0,
            playing: 0.0,
            recording: 0.0,
            playback_speed: 1.0,
            scrub_beats: 0.0,
            current_sample: 0,
            triggered_playing: None,
            triggered_recording: None,
            last_applied_scrub_beats: 0.0,
            position_q64: 0,
            last_synced_position_bits: 0.0_f64.to_bits(),
        }
    }
}

#[inline]
#[must_use]
const fn wrap_loop_position_q64(
    pos: i128,
    loop_enabled: bool,
    loop_start: i128,
    loop_end: i128,
    loop_span: i128,
) -> i128 {
    if loop_enabled && loop_span > 0 && pos >= loop_end {
        let mut wrapped = pos - loop_span;
        if wrapped >= loop_end {
            wrapped = loop_start + (pos - loop_end) % loop_span;
        }
        wrapped
    } else {
        pos
    }
}

impl TimelineNode {
    /// Resets transport playback position, sample counter, and trigger latches while preserving parameters.
    pub fn reset_impl(&mut self) {
        self.current_sample = 0;
        self.triggered_playing = None;
        self.triggered_recording = None;
        self.last_applied_scrub_beats = 0.0;
        self.state.current_position_beats = 0.0;
        self.position_q64 = 0;
        self.last_synced_position_bits = 0.0_f64.to_bits();
        self.state.playing = self.playing > 0.5;
        self.state.is_recording = self.recording > 0.5;
        self.state.current_tempo = self.bpm;
        self.state.playback_speed = self.playback_speed;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            match name {
                "playing" => {
                    self.playing = v;
                    self.triggered_playing = None;
                }
                "recording" => {
                    self.recording = v;
                    self.triggered_recording = None;
                }
                "scrub_beats" | "scrub" => {
                    self.scrub_beats = v;
                    self.last_applied_scrub_beats = -1.0;
                }
                _ => {}
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: TimelineNodeInputs,
        outputs: &mut TimelineNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        // Sync parameters from fields to state
        self.state.current_tempo = self.bpm;
        self.state.playback_speed = self.playback_speed;
        if (self.scrub_beats - self.last_applied_scrub_beats).abs() > f32::EPSILON {
            let scrubbed_f64 = crate::fast_math::f32_to_f64_soft_free(self.scrub_beats);
            self.state.current_position_beats = scrubbed_f64;
            self.position_q64 = crate::fast_math::f64_to_i128_q64_soft_free(scrubbed_f64);
            self.last_synced_position_bits = scrubbed_f64.to_bits();
            self.last_applied_scrub_beats = self.scrub_beats;
        } else if self.state.current_position_beats.to_bits() != self.last_synced_position_bits {
            self.position_q64 =
                crate::fast_math::f64_to_i128_q64_soft_free(self.state.current_position_beats);
            self.last_synced_position_bits = self.state.current_position_beats.to_bits();
        }

        // Extract the trigger inputs for this block.
        let TimelineNodeInputs {
            play, stop, record, ..
        } = inputs;
        let play = play.unwrap_or(0.0);
        let stop = stop.unwrap_or(0.0);
        let record = record.unwrap_or(0.0);

        if play > 0.5 {
            self.triggered_playing = Some(true);
        }
        if stop > 0.5 {
            self.triggered_playing = Some(false);
            self.triggered_recording = Some(false);
            self.state.current_position_beats = 0.0;
            self.position_q64 = 0;
            self.last_synced_position_bits = 0.0_f64.to_bits();
            self.current_sample = 0;
        }
        if record > 0.5 {
            self.triggered_recording = Some(true);
        }

        self.state.playing = self.triggered_playing.unwrap_or(self.playing > 0.5);
        self.state.is_recording = self.triggered_recording.unwrap_or(self.recording > 0.5);

        let mut pos_out_buf = pool.get_audio_buffer(frames, 1);
        pos_out_buf.silent = false;

        let sample_rate_f32 = crate::fast_math::sample_rate_f32(context.sample_rate);
        let mut current_pos_q64 = self.position_q64;

        #[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
        if let Some(link_sync) = &self.link_sync
            && link_sync.enabled
            && self.state.playing
        {
            // Non-blocking capture of the global network state
            let mut session_state = rusty_link::SessionState::new();
            link_sync
                .link_session
                .capture_app_session_state(&mut session_state);
            let host_time_micros = link_sync.link_session.clock_micros();

            // Calculate network beat and tempo
            let network_beat = session_state.beat_at_time(host_time_micros, link_sync.quantum);
            let network_tempo = session_state.tempo();

            let current_pos = crate::fast_math::i128_q64_to_f64_soft_free(current_pos_q64);
            let phase_diff = network_beat - current_pos;
            self.state.current_tempo = network_tempo as f32;
            self.bpm = self.state.current_tempo;

            if phase_diff.abs() > 0.1 {
                // Hard snap on large drift
                current_pos_q64 = crate::fast_math::f64_to_i128_q64_soft_free(network_beat);
            } else {
                // Soft slew micro-adjustments
                self.state.playback_speed = (1.0 + (phase_diff * 0.05)) as f32;
                self.playback_speed = self.state.playback_speed;
            }
        }
        {
            let loop_enabled = context.transport.loop_enabled;
            let loop_start_q64 =
                crate::fast_math::f64_to_i128_q64_soft_free(context.transport.loop_start);
            let loop_end_q64 =
                crate::fast_math::f64_to_i128_q64_soft_free(context.transport.loop_end);
            let loop_span_q64 = loop_end_q64.saturating_sub(loop_start_q64);
            let step_q64 = if self.state.playing {
                crate::fast_math::beats_delta_q64(
                    1,
                    self.state.current_tempo,
                    self.state.playback_speed,
                    sample_rate_f32,
                )
            } else {
                0
            };
            let out_slice = pos_out_buf.as_raw_mut();
            for val in out_slice.iter_mut().take(frames) {
                current_pos_q64 = wrap_loop_position_q64(
                    current_pos_q64,
                    loop_enabled,
                    loop_start_q64,
                    loop_end_q64,
                    loop_span_q64,
                );
                *val =
                    crate::fast_math::i64_q32_32_to_f32_soft_free((current_pos_q64 >> 32) as i64);
                if self.state.playing {
                    current_pos_q64 = current_pos_q64.saturating_add(step_q64);
                    current_pos_q64 = wrap_loop_position_q64(
                        current_pos_q64,
                        loop_enabled,
                        loop_start_q64,
                        loop_end_q64,
                        loop_span_q64,
                    );
                }
            }
        }

        self.position_q64 = current_pos_q64;
        self.state.current_position_beats =
            crate::fast_math::i128_q64_to_f64_soft_free(current_pos_q64);
        self.last_synced_position_bits = self.state.current_position_beats.to_bits();
        if self.state.playing {
            self.current_sample = self.current_sample.saturating_add(frames as u64);
        }

        outputs.set_position_out(pos_out_buf, pool);
        outputs.set_tempo_out(self.state.current_tempo, pool);
        outputs.set_recording_out(if self.state.is_recording { 1.0 } else { 0.0 }, pool);
    }
}

crate::impl_node_state!(TimelineState, "Timeline", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "bpm" => Some(0),
            "playing" => Some(1),
            "recording" => Some(2),
            "playback_speed" | "speed" => Some(3),
            "scrub_beats" | "scrub" => Some(4),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.current_tempo = value,
            1 => {
                let new_playing = value > 0.5;
                if self.playing && !new_playing {
                    self.current_position_beats = 0.0;
                }
                self.playing = new_playing;
            }
            2 => self.is_recording = value > 0.5,
            3 => self.playback_speed = value,
            4 => self.current_position_beats = crate::fast_math::f32_to_f64_soft_free(value),
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.current_tempo),
            1 => Some(if self.playing { 1.0 } else { 0.0 }),
            2 => Some(if self.is_recording { 1.0 } else { 0.0 }),
            3 => Some(self.playback_speed),
            4 => Some(crate::fast_math::f64_to_f32_soft_free(
                self.current_position_beats,
            )),
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "bpm" => self.current_tempo = v,
                "playing" => {
                    let new_playing = v > 0.5;
                    if self.playing && !new_playing {
                        self.current_position_beats = 0.0;
                    }
                    self.playing = new_playing;
                }
                "recording" => {
                    self.is_recording = v > 0.5;
                }
                "playback_speed" | "speed" => {
                    self.playback_speed = v;
                }
                "scrub_beats" | "scrub" => {
                    self.current_position_beats = crate::fast_math::f32_to_f64_soft_free(v);
                }
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "bpm" => Some(crate::graph::DataValue::Control(self.current_tempo)),
            "playing" => Some(crate::graph::DataValue::Control(if self.playing {
                1.0
            } else {
                0.0
            })),
            "recording" => Some(crate::graph::DataValue::Control(if self.is_recording {
                1.0
            } else {
                0.0
            })),
            "playback_speed" | "speed" => {
                Some(crate::graph::DataValue::Control(self.playback_speed))
            }
            "scrub_beats" | "scrub" => Some(crate::graph::DataValue::Control(
                crate::fast_math::f64_to_f32_soft_free(self.current_position_beats),
            )),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::{
        GraphNode,
        graph::{DataBatch, DataValue},
    };

    #[test]
    fn test_timeline_position_ramp() {
        let mut timeline = TimelineNode::default();
        timeline.state.current_tempo = 120.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 100;
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0));

        // Start play via control parameter or audio
        // Using parameter for simplicity here
        timeline.set_parameter("playing", DataValue::Control(1.0));

        let outputs = timeline.process_buffer(inputs, frames, &mut pool, &ctx);
        let pos_out = outputs.get(0).and_then(|v| v.as_audio()).unwrap();
        let pos_slice = pos_out.as_raw();
        let expected_inc = 2.0 / 44100.0_f32;

        // Check if ramp is working
        assert!(pos_slice[1] > pos_slice[0]);
        assert!((pos_slice[1] - pos_slice[0] - expected_inc).abs() < 1e-6);

        assert!(timeline.state.playing);
    }

    #[test]
    fn test_timeline_triggers() {
        let mut timeline = TimelineNode::default();

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 100;
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Control(1.0)); // trigger play
        inputs.push(DataValue::Control(0.0)); // trigger stop

        timeline.process_buffer(inputs, frames, &mut pool, &ctx);
        assert!(timeline.state.playing);
        let current_pos = timeline.state.current_position_beats;
        assert!(current_pos > 0.0);

        let mut inputs_stop = DataBatch::new(Vec::default());
        inputs_stop.push(DataValue::Control(0.0)); // trigger play
        inputs_stop.push(DataValue::Control(1.0)); // trigger stop

        timeline.process_buffer(inputs_stop, frames, &mut pool, &ctx);
        assert!(!timeline.state.playing);
        // Stop currently also resets to 0 according to process_buffer implementation
        assert_eq!(timeline.state.current_position_beats, 0.0);
    }

    #[test]
    fn test_timeline_tempo_affects_position_increment() {
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };
        let frames = 1000;

        // Slow tempo (60 BPM = 1 beat/second)
        let mut timeline_slow = TimelineNode::default();
        timeline_slow.set_parameter("playing", DataValue::Control(1.0));
        timeline_slow.set_parameter("bpm", DataValue::Control(60.0));

        let inputs_slow = DataBatch::new(Vec::default());
        timeline_slow.process_buffer(inputs_slow, frames, &mut pool, &ctx);
        let pos_slow = timeline_slow.state.current_position_beats;

        // Fast tempo (240 BPM = 4 beats/second)
        let mut timeline_fast = TimelineNode::default();
        timeline_fast.set_parameter("playing", DataValue::Control(1.0));
        timeline_fast.set_parameter("bpm", DataValue::Control(240.0));

        let inputs_fast = DataBatch::new(Vec::default());
        timeline_fast.process_buffer(inputs_fast, frames, &mut pool, &ctx);
        let pos_fast = timeline_fast.state.current_position_beats;

        // 240 BPM should advance ~4× faster than 60 BPM
        let ratio = pos_fast / pos_slow;
        assert!(
            (ratio - 4.0).abs() < 0.01,
            "240 BPM should be 4× faster than 60 BPM, got ratio {ratio}"
        );
    }

    #[test]
    fn test_timeline_playback_speed_multiplier() {
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };
        let frames = 1000;

        // Normal speed
        let mut timeline_normal = TimelineNode::default();
        timeline_normal.set_parameter("playing", DataValue::Control(1.0));
        timeline_normal.set_parameter("playback_speed", DataValue::Control(1.0));

        let inputs_n = DataBatch::new(Vec::default());
        timeline_normal.process_buffer(inputs_n, frames, &mut pool, &ctx);
        let pos_normal = timeline_normal.state.current_position_beats;

        // Double speed
        let mut timeline_2x = TimelineNode::default();
        timeline_2x.set_parameter("playing", DataValue::Control(1.0));
        timeline_2x.set_parameter("playback_speed", DataValue::Control(2.0));

        let inputs_2x = DataBatch::new(Vec::default());
        timeline_2x.process_buffer(inputs_2x, frames, &mut pool, &ctx);
        let pos_2x = timeline_2x.state.current_position_beats;

        let ratio = pos_2x / pos_normal;
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "2× speed should advance 2× faster, got ratio {ratio}"
        );
    }

    #[test]
    fn test_timeline_recording_output() {
        let mut timeline = TimelineNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 64;
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Control(0.0)); // play
        inputs.push(DataValue::Control(0.0)); // stop
        inputs.push(DataValue::Control(1.0)); // record trigger

        let outputs = timeline.process_buffer(inputs, frames, &mut pool, &ctx);
        // Output 2 is recording_out
        let rec_out = outputs.get(2).and_then(|v| v.as_control());
        assert!(
            rec_out.is_some(),
            "Recording output should be a control value"
        );
        assert!(
            (rec_out.unwrap() - 1.0).abs() < f32::EPSILON,
            "Recording should be active"
        );
    }

    #[test]
    fn test_timeline_wraps_at_transport_loop_end_preserving_loop_start() {
        let mut timeline = TimelineNode::default();
        timeline.set_parameter("playing", DataValue::Control(1.0));
        timeline.set_parameter("bpm", DataValue::Control(120.0));
        timeline.set_parameter("scrub_beats", DataValue::Control(7.95));

        let mut pool = AudioBufferPool::new();
        let transport = crate::graph::Transport {
            playing: true,
            bpm: 120.0,
            loop_enabled: true,
            loop_start: 4.0,
            loop_end: 8.0,
            ..Default::default()
        };
        let ctx = ProcessContext {
            sample_rate: 44_100.0,
            transport: &transport,
            ..Default::default()
        };

        let outputs =
            timeline.process_buffer(DataBatch::new(Vec::default()), 4_410, &mut pool, &ctx);
        let pos_out = outputs.get(0).and_then(DataValue::as_audio).unwrap();
        let last_sample = *pos_out.as_raw().last().unwrap();
        assert!(
            (4.0..4.2).contains(&last_sample),
            "Position ramp must wrap back to loop_start=4.0 at loop_end=8.0, got {last_sample}"
        );
        assert!(
            (4.0..4.2).contains(&timeline.state.current_position_beats),
            "TimelineState.current_position_beats must wrap preserving loop_start=4.0, got {}",
            timeline.state.current_position_beats
        );
    }
}
