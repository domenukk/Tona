use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext};

/// Ring buffer capacity in stereo frames (60 seconds at 48 kHz, 2 channels).
const RING_BUFFER_CAPACITY: usize = 48000 * 60 * 2;

/// Inertia smoothing factor for vinyl scratch physics.
///
/// Lower values model a heavier platter with more inertia.
const SCRATCH_INERTIA_FACTOR: f64 = 0.005;

/// Phase-sync adjustment gain per sample-delta.
const PHASE_SYNC_GAIN: f64 = 0.0005;

/// Maximum absolute phase-sync speed correction.
const PHASE_SYNC_CLAMP: f32 = 0.1;

/// A DJ Deck audio node designed for continuous audio streaming with vinyl physics and slip mode.
#[audio_node]
#[node(name = "DJ Deck", doc = "docs/modules/dj_deck.md")]
#[inputs(
    track_input(Audio, doc = "Optional continuous audio input for streaming into the ring buffer"),
    speed(Control, Audio, min = -2.0, max = 2.0, default = 1.0, doc = "Target playback speed multiplier"),
    play(Control, Audio, min = 0.0, max = 1.0, default = 0.0, doc = "Play (1.0) / Pause (0.0) toggle"),
    slip_mode(Control, Audio, min = 0.0, max = 1.0, default = 0.0, doc = "Slip Mode active (1.0)"),
    scratch_active(Control, Audio, min = 0.0, max = 1.0, default = 0.0, doc = "Scratch mode active (1.0)"),
    scratch_delta(Control, Audio, min = -10000.0, max = 10000.0, default = 0.0, doc = "Scratch phase delta in samples"),
    loop_active(Control, Audio, min = 0.0, max = 1.0, default = 0.0, doc = "Loop active (1.0)"),
    loop_start(Control, Audio, min = 0.0, max = 100000000.0, default = 0.0, doc = "Loop start in samples"),
    loop_length(Control, Audio, min = 1.0, max = 100000000.0, default = 44100.0, doc = "Loop length in samples"),
    spin_up_duration(Control, Audio, min = 0.0, max = 5.0, default = 0.5, doc = "Spin Up Duration (s)"),
    brake_duration(Control, Audio, min = 0.0, max = 5.0, default = 1.0, doc = "Brake Duration (s)"),
    sync_phase_active(Control, Audio, min = 0.0, max = 1.0, default = 0.0, doc = "Phase sync active (1.0)"),
    target_downbeat(Control, Audio, min = 0.0, max = 100000000.0, default = 0.0, doc = "Target downbeat sample index (e.g. from Deck B)"),
    current_downbeat(Control, Audio, min = 0.0, max = 100000000.0, default = 0.0, doc = "Current deck downbeat sample index"),
    time_stretch_ratio(Control, Audio, min = 0.1, max = 4.0, default = 1.0, doc = "Time stretch ratio for phase sync")
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
#[derive(Debug, Clone)]
pub struct DjDeckNode {
    #[parameter(label = "Target Speed", min = -2.0, max = 2.0, default = 1.0)]
    pub speed: f32,
    #[parameter(label = "Play/Pause", min = 0.0, max = 1.0, default = 0.0)]
    pub play: f32,
    #[parameter(label = "Slip Mode", min = 0.0, max = 1.0, default = 0.0)]
    pub slip_mode: f32,
    #[parameter(label = "Scratch Active", min = 0.0, max = 1.0, default = 0.0)]
    pub scratch_active: f32,
    #[parameter(label = "Scratch Delta", min = -10000.0, max = 10000.0, default = 0.0)]
    pub scratch_delta: f32,
    #[parameter(label = "Loop Active", min = 0.0, max = 1.0, default = 0.0)]
    pub loop_active: f32,
    #[parameter(label = "Loop Start", min = 0.0, max = 100000000.0, default = 0.0)]
    pub loop_start: f32,
    #[parameter(label = "Loop Length", min = 1.0, max = 100000000.0, default = 44100.0)]
    pub loop_length: f32,
    #[parameter(label = "Spin Up Duration", min = 0.0, max = 5.0, default = 0.5)]
    pub spin_up_duration: f32,
    #[parameter(label = "Brake Duration", min = 0.0, max = 5.0, default = 1.0)]
    pub brake_duration: f32,
    #[parameter(label = "Sync Phase Active", min = 0.0, max = 1.0, default = 0.0)]
    pub sync_phase_active: f32,
    #[parameter(label = "Target Downbeat", min = 0.0, max = 100000000.0, default = 0.0)]
    pub target_downbeat: f32,
    #[parameter(
        label = "Current Downbeat",
        min = 0.0,
        max = 100000000.0,
        default = 0.0
    )]
    pub current_downbeat: f32,
    #[parameter(label = "Time Stretch Ratio", min = 0.1, max = 4.0, default = 1.0)]
    pub time_stretch_ratio: f32,

    // Internal state
    pub absolute_playhead_samples: f64,
    pub visible_playhead_samples: f64,
    pub current_speed_multiplier: f32,
    pub current_scratch_velocity: f64, // Inertia state for vinyl turntable physics

    pub ring_buffer: Vec<f32>,
    pub ring_buffer_write_idx: usize,
    pub sample_rate: f32,
}

impl Default for DjDeckNode {
    fn default() -> Self {
        Self {
            speed: 1.0,
            play: 0.0,
            slip_mode: 0.0,
            scratch_active: 0.0,
            scratch_delta: 0.0,
            loop_active: 0.0,
            loop_start: 0.0,
            loop_length: 44100.0,
            spin_up_duration: 0.5,
            brake_duration: 1.0,
            sync_phase_active: 0.0,
            target_downbeat: 0.0,
            current_downbeat: 0.0,
            time_stretch_ratio: 1.0,

            absolute_playhead_samples: 0.0,
            visible_playhead_samples: 0.0,
            current_speed_multiplier: 0.0,
            current_scratch_velocity: 0.0,

            ring_buffer: Vec::new(),
            ring_buffer_write_idx: 0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl DjDeckNode {
    fn ensure_ring_allocated(&mut self) {
        if self.ring_buffer.len() < RING_BUFFER_CAPACITY {
            self.ring_buffer.resize(RING_BUFFER_CAPACITY, 0.0);
        }
    }

    /// Pre-allocates the 60 s stereo platter ring buffer off the real-time audio thread.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sample_rate = crate::fast_math::sample_rate_f32(sample_rate);
        self.ensure_ring_allocated();
    }
    /// Returns the number of active voices (always 0 for a deck node).
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Polls for status updates (none for this node).
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    /// Handles incoming graph messages.
    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    /// Rewinds both playheads, stops platter motion and clears the streamed
    /// ring buffer; deck parameters are kept.
    pub fn reset_impl(&mut self) {
        self.absolute_playhead_samples = 0.0;
        self.visible_playhead_samples = 0.0;
        self.current_speed_multiplier = 0.0;
        self.current_scratch_velocity = 0.0;
        self.ring_buffer.fill(0.0);
        self.ring_buffer_write_idx = 0;
    }

    pub(crate) fn process(
        &mut self,
        inputs: DjDeckNodeInputs,
        outputs: &mut DjDeckNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.ensure_ring_allocated();

        self.sample_rate = context.sample_rate as f32;
        self.speed = inputs.speed.base();
        self.play = inputs.play.base();
        self.slip_mode = inputs.slip_mode.base();
        self.scratch_active = inputs.scratch_active.base();
        self.scratch_delta = inputs.scratch_delta.base();
        self.loop_active = inputs.loop_active.base();
        self.loop_start = inputs.loop_start.base();
        self.loop_length = inputs.loop_length.base();
        self.spin_up_duration = inputs.spin_up_duration.base();
        self.brake_duration = inputs.brake_duration.base();

        let channels = context.channels.min(2);

        // Continuous audio streaming into internal ring buffer
        if let Some(mut track_input) = inputs.track_input {
            track_input.bake_gain();
            let rb_len = self.ring_buffer.len();
            if rb_len >= 2 {
                let in_raw = track_input.as_raw();
                let in_frames = track_input.frames();
                let in_ch = track_input.channels().max(1);
                let process_frames = in_frames.min(frames);

                for i in 0..process_frames {
                    for ch in 0..channels {
                        let in_idx = i * in_ch + (ch % in_ch);
                        if in_idx < in_raw.len() {
                            let sample = in_raw[in_idx];
                            let write_pos = (self.ring_buffer_write_idx + ch) % rb_len;
                            self.ring_buffer[write_pos] =
                                if sample.is_finite() { sample } else { 0.0 };
                        }
                    }
                    self.ring_buffer_write_idx = (self.ring_buffer_write_idx + 2) % rb_len;
                }
                let zero_pad = frames.saturating_sub(in_frames);
                for _ in 0..zero_pad {
                    for ch in 0..channels {
                        let write_pos = (self.ring_buffer_write_idx + ch) % rb_len;
                        self.ring_buffer[write_pos] = 0.0;
                    }
                    self.ring_buffer_write_idx = (self.ring_buffer_write_idx + 2) % rb_len;
                }
            }
            pool.return_audio_buffer(track_input);
        }

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, context.channels);
        let out_raw = out_buf.as_raw_mut();

        for i in 0..frames {
            if !self.visible_playhead_samples.is_finite() {
                self.visible_playhead_samples = 0.0;
            }
            if !self.absolute_playhead_samples.is_finite() {
                self.absolute_playhead_samples = 0.0;
            }
            if !self.current_speed_multiplier.is_finite() {
                self.current_speed_multiplier = 0.0;
            }
            if !self.current_scratch_velocity.is_finite() {
                self.current_scratch_velocity = 0.0;
            }
            let raw_speed = inputs.speed.at(i);
            let target_speed = if raw_speed.is_finite() {
                raw_speed
            } else {
                0.0
            };
            let play = inputs.play.at(i) > 0.5;
            let slip_mode = inputs.slip_mode.at(i) > 0.5;
            let scratch_active = inputs.scratch_active.at(i) > 0.5;
            let raw_scratch_delta = f64::from(inputs.scratch_delta.at(i));
            let scratch_delta = if raw_scratch_delta.is_finite() {
                raw_scratch_delta
            } else {
                0.0
            };
            let loop_active = inputs.loop_active.at(i) > 0.5;
            let raw_loop_start = f64::from(inputs.loop_start.at(i));
            let loop_start = if raw_loop_start.is_finite() {
                raw_loop_start
            } else {
                0.0
            };
            let raw_loop_len = f64::from(inputs.loop_length.at(i));
            let loop_length = if raw_loop_len.is_finite() {
                raw_loop_len
            } else {
                0.0
            };
            let spin_up = inputs.spin_up_duration.at(i);
            let brake = inputs.brake_duration.at(i);

            let sync_active = inputs.sync_phase_active.at(i) > 0.5;
            let target_db = f64::from(inputs.target_downbeat.at(i));
            let current_db = f64::from(inputs.current_downbeat.at(i));
            let raw_ts_ratio = inputs.time_stretch_ratio.at(i);
            let mut time_stretch_ratio = if raw_ts_ratio.is_finite() {
                raw_ts_ratio
            } else {
                1.0
            };

            // Phase-Aware Deck Sync
            if sync_active && target_db.is_finite() && current_db.is_finite() {
                // Calculate the exact sample delta between Deck A's downbeat and Deck B's downbeat.
                let exact_sample_delta = target_db - current_db;

                // Dynamically adjust time_stretch_ratio momentarily to align phases, not just tempos.
                let adjustment = (exact_sample_delta * PHASE_SYNC_GAIN)
                    .clamp(f64::from(-PHASE_SYNC_CLAMP), f64::from(PHASE_SYNC_CLAMP))
                    as f32;
                time_stretch_ratio += adjustment;
            }

            // Vinyl Physics Engine - Slew-rate limiter on playback speed multiplier
            let desired_speed = if play { target_speed } else { 0.0 };

            if self.current_speed_multiplier < desired_speed {
                let is_accelerating = self.current_speed_multiplier >= 0.0;
                let duration = if is_accelerating { spin_up } else { brake };
                let slew = if duration > 0.0 {
                    let base_speed = if target_speed.abs() > 0.0 {
                        target_speed.abs()
                    } else {
                        1.0
                    };
                    base_speed / (duration * self.sample_rate)
                } else {
                    (desired_speed - self.current_speed_multiplier).abs()
                };
                self.current_speed_multiplier += slew;
                if self.current_speed_multiplier > desired_speed {
                    self.current_speed_multiplier = desired_speed;
                }
            } else if self.current_speed_multiplier > desired_speed {
                let is_accelerating = self.current_speed_multiplier <= 0.0;
                let duration = if is_accelerating { spin_up } else { brake };
                let slew = if duration > 0.0 {
                    let base_speed = if target_speed.abs() > 0.0 {
                        target_speed.abs()
                    } else {
                        1.0
                    };
                    base_speed / (duration * self.sample_rate)
                } else {
                    (self.current_speed_multiplier - desired_speed).abs()
                };
                self.current_speed_multiplier -= slew;
                if self.current_speed_multiplier < desired_speed {
                    self.current_speed_multiplier = desired_speed;
                }
            }

            let effective_speed = self.current_speed_multiplier * time_stretch_ratio;

            // Output audio from ring buffer at current visible_playhead_samples before advancing
            let rb_len = self.ring_buffer.len();
            if rb_len >= 2 {
                let read_idx_f = self.visible_playhead_samples;
                let read_idx_floor = libm::floor(read_idx_f) as isize;
                let frac = (read_idx_f - read_idx_floor as f64) as f32;

                let frame_capacity = (rb_len / 2) as isize;
                let wrapped_floor = read_idx_floor.rem_euclid(frame_capacity);

                let idx0 = ((wrapped_floor as usize) * 2) % rb_len;
                let idx1 = (idx0 + 2) % rb_len;

                for ch in 0..channels {
                    let out_idx = i * context.channels + ch;
                    if out_idx < out_raw.len() {
                        let ch_offset = ch % 2; // Stereo interleave offset
                        let s0 = self.ring_buffer[idx0 + ch_offset];
                        let s1 = self.ring_buffer[idx1 + ch_offset];
                        let out_sample = s0 + frac * (s1 - s0);
                        out_raw[out_idx] = if out_sample.is_finite() {
                            out_sample
                        } else {
                            0.0
                        };
                    }
                }
            }

            // Dual-Playhead Slip Mode
            // absolute increments synchronously
            self.absolute_playhead_samples += f64::from(effective_speed);

            if scratch_active {
                // Slew current_scratch_velocity towards target_scratch_delta to model heavy vinyl inertia
                // Tuning the inertia factor (e.g. 0.005) gives it the heavy turntable platter feel.
                self.current_scratch_velocity +=
                    (scratch_delta - self.current_scratch_velocity) * SCRATCH_INERTIA_FACTOR;

                // Decouple visible during scratch
                self.visible_playhead_samples += self.current_scratch_velocity;
            } else {
                // Reset scratch velocity when scratch mode ends
                self.current_scratch_velocity = 0.0;

                if loop_active && loop_length > 0.0 {
                    // Decouple visible during loop
                    self.visible_playhead_samples += f64::from(effective_speed);
                    self.visible_playhead_samples = loop_start
                        + crate::dsp::rem_euclid_f64(
                            self.visible_playhead_samples - loop_start,
                            loop_length,
                        );
                } else if loop_active {
                    // loop_length <= 0.0: cannot loop, fall through to normal playback
                    self.visible_playhead_samples += f64::from(effective_speed);
                } else if slip_mode {
                    // Snap back upon release
                    self.visible_playhead_samples = self.absolute_playhead_samples;
                } else {
                    self.visible_playhead_samples += f64::from(effective_speed);
                    // Keep absolute in sync with visible when not in slip mode to avoid huge jumps if slip mode activated later
                    self.absolute_playhead_samples = self.visible_playhead_samples;
                }
            }
        }

        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dj_deck_default_state() {
        let node = DjDeckNode::default();
        assert_eq!(node.speed, 1.0);
        assert_eq!(node.play, 0.0);
        assert_eq!(node.slip_mode, 0.0);
        assert_eq!(node.scratch_active, 0.0);
        assert_eq!(node.loop_length, 44100.0);
        assert_eq!(node.sample_rate, 44100.0);
        assert_eq!(node.absolute_playhead_samples, 0.0);
        assert_eq!(node.visible_playhead_samples, 0.0);
        assert_eq!(node.current_speed_multiplier, 0.0);
        assert_eq!(node.current_scratch_velocity, 0.0);
        assert_eq!(node.ring_buffer_write_idx, 0);
    }

    #[test]
    fn test_dj_deck_ring_buffer_capacity() {
        let mut node = DjDeckNode::default();
        assert_eq!(
            node.ring_buffer.len(),
            0,
            "default() defers 60 s ring allocation until activate_impl()"
        );
        node.activate_impl(48_000.0, 256);
        assert_eq!(node.ring_buffer.len(), RING_BUFFER_CAPACITY);
        // 60 seconds at 48kHz stereo
        assert_eq!(RING_BUFFER_CAPACITY, 48000 * 60 * 2);
    }

    #[test]
    fn test_dj_deck_active_voices_always_zero() {
        let node = DjDeckNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_dj_deck_poll_status_is_none() {
        let mut node = DjDeckNode::default();
        assert!(node.poll_status_impl().is_none());
    }

    #[test]
    fn test_dj_deck_handle_message_does_not_panic() {
        let mut node = DjDeckNode::default();
        node.handle_message_impl(crate::graph::GraphMessage::HardStop);
    }

    #[test]
    fn test_dj_deck_constants() {
        const { assert!(SCRATCH_INERTIA_FACTOR > 0.0) };
        const { assert!(SCRATCH_INERTIA_FACTOR < 1.0) };
        const { assert!(PHASE_SYNC_GAIN > 0.0) };
        const { assert!(PHASE_SYNC_CLAMP > 0.0) };
    }

    const RESET_TEST_FRAMES: usize = 256;
    const RESET_TEST_CHANNELS: usize = 2;
    const RESET_TEST_SAMPLE_RATE: f64 = 48000.0;
    const RESET_TEST_TONE_HZ: f32 = 220.0;
    const RESET_TEST_SPEED: f32 = 1.0;
    const RESET_TEST_PLAY_ON: f32 = 1.0;
    const RESET_TOLERANCE: f32 = 1e-6;

    /// Streams a stereo tone into the deck while playing and returns the output block.
    fn process_playing_block(
        node: &mut DjDeckNode,
        pool: &mut crate::graph::AudioBufferPool,
    ) -> Vec<f32> {
        use crate::graph::{DataBatch, DataValue, GraphNode};

        let ctx = ProcessContext {
            channels: RESET_TEST_CHANNELS,
            sample_rate: RESET_TEST_SAMPLE_RATE,
            ..Default::default()
        };
        let mut track = pool.get_audio_buffer(RESET_TEST_FRAMES, RESET_TEST_CHANNELS);
        for (frame, samples) in track
            .as_raw_mut()
            .as_chunks_mut::<RESET_TEST_CHANNELS>()
            .0
            .iter_mut()
            .enumerate()
        {
            let tone = (2.0 * core::f32::consts::PI * RESET_TEST_TONE_HZ * frame as f32
                / RESET_TEST_SAMPLE_RATE as f32)
                .sin();
            samples.fill(tone);
        }
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(track));
        batch.push(DataValue::Control(RESET_TEST_SPEED));
        batch.push(DataValue::Control(RESET_TEST_PLAY_ON));
        let out = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &ctx);
        let raw = out[0]
            .as_audio()
            .expect("DJ Deck must emit an audio buffer")
            .as_raw()
            .to_vec();
        out.return_to_pool(pool);
        raw
    }

    #[test]
    fn test_dj_deck_reset_rewinds_playheads_and_clears_ring_buffer() {
        use crate::graph::GraphNode;

        let mut pool = crate::graph::AudioBufferPool::new();

        let mut used = DjDeckNode::default();
        process_playing_block(&mut used, &mut pool);
        process_playing_block(&mut used, &mut pool);
        assert!(
            used.ring_buffer_write_idx > 0,
            "Streaming must advance the writer"
        );
        assert!(
            used.current_speed_multiplier > 0.0,
            "Playing must spin the platter up"
        );
        used.reset();
        assert!(
            used.ring_buffer.iter().all(|&s| s == 0.0),
            "Reset must clear streamed audio"
        );
        let after_reset = process_playing_block(&mut used, &mut pool);

        let mut fresh = DjDeckNode::default();
        let expected = process_playing_block(&mut fresh, &mut pool);

        for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
            assert!(
                (got - want).abs() <= RESET_TOLERANCE,
                "Sample {i} after reset ({got}) must match a fresh deck ({want})"
            );
        }
    }
}
