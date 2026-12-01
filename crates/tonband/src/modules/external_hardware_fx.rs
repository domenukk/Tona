use audio_engine_macros::audio_node;

use crate::{
    dsp::mtdm::{MtdmLockTracker, MtdmStatus},
    graph::{AudioBufferPool, ProcessContext},
};

/// Default reported latency in samples before any MTDM measurement has locked.
const NO_MEASURED_LATENCY_SAMPLES: u32 = 0;

/// External hardware insert loop with MTDM latency measurement and PDC reporting.
///
/// Transmits a phase-locked 13-tone MTDM probe while measuring and exposes the
/// resolved round-trip latency via `latency_samples` for automatic graph PDC.
#[audio_node]
#[node(
    name = "ExternalHardwareFx",
    doc = "docs/modules/external_hardware_fx.md"
)]
#[inputs(
    in_audio(Audio, required, doc = "Audio from track"),
    return_audio(Audio, required, doc = "Audio returned from hardware")
)]
#[outputs(out(Audio, required, doc = "Audio sent to hardware / return output"))]
#[derive(Debug, Default)]
pub struct ExternalHardwareFxNode {
    /// Whether an active MTDM round-trip latency measurement is running.
    pub ping_active: bool,
    /// Total elapsed frames in the current measurement cycle.
    pub ping_timer: usize,
    /// Rounded round-trip latency in samples from the most recent completed probe.
    pub measured_latency_samples: Option<usize>,
    /// Sub-sample round-trip latency in frames from the most recent completed probe.
    pub fractional_latency_frames: Option<f64>,
    /// Whether the measured external hardware path inverts signal polarity (`180 deg`).
    pub polarity_inverted: bool,
    /// Current MTDM measurement convergence status.
    pub measurement_status: MtdmStatus,
    tracker: MtdmLockTracker,
}

impl ExternalHardwareFxNode {
    /// Creates a new [`ExternalHardwareFxNode`] in passthrough mode.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures the internal MTDM demodulator for the active audio sample rate.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.tracker.set_sample_rate(sample_rate as f32);
    }

    /// Starts a fresh phase-locked 13-tone MTDM latency measurement cycle.
    pub const fn trigger_ping(&mut self) {
        self.ping_active = true;
        self.ping_timer = 0;
        self.measured_latency_samples = None;
        self.fractional_latency_frames = None;
        self.polarity_inverted = false;
        self.measurement_status = MtdmStatus::BelowThreshold;
        self.tracker.reset();
    }

    /// Resets measurement state and MTDM demodulator while preserving sample rate.
    pub const fn reset_impl(&mut self) {
        self.ping_active = false;
        self.ping_timer = 0;
        self.measured_latency_samples = None;
        self.fractional_latency_frames = None;
        self.polarity_inverted = false;
        self.measurement_status = MtdmStatus::BelowThreshold;
        self.tracker.reset();
    }

    /// Reports the measured outboard round-trip latency to `engine/latency.rs`
    /// so parallel tracks are automatically delay-compensated.
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        match self.measured_latency_samples {
            Some(samples) => samples as u32,
            None => NO_MEASURED_LATENCY_SAMPLES,
        }
    }

    /// Handles graph messages directed at this node (`TriggerLatencyPing`).
    pub fn handle_message_impl(&mut self, msg: crate::graph::GraphMessage) {
        if matches!(msg, crate::graph::GraphMessage::TriggerLatencyPing) {
            self.trigger_ping();
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ExternalHardwareFxNodeInputs,
        outputs: &mut ExternalHardwareFxNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        self.tracker.set_sample_rate(ctx.sample_rate as f32);

        if self.ping_active {
            if let Some(in_buf) = inputs.in_audio {
                pool.return_audio_buffer(in_buf);
            }

            let mut out_buffer = pool.get_audio_buffer_zeroed(frames, ctx.channels);
            if frames > 0 && ctx.channels > 0 {
                self.tracker
                    .synthesize_interleaved(out_buffer.as_raw_mut(), frames, ctx.channels);
            }

            if let Some(ret_buf) = inputs.return_audio {
                let locked_now = self.tracker.demodulate_interleaved(
                    ret_buf.as_raw(),
                    frames,
                    ret_buf.channels(),
                );
                pool.return_audio_buffer(ret_buf);
                self.measurement_status = self.tracker.status();

                if let Some(report) = locked_now {
                    let rounded = libm::round(report.delay_frames) as usize;
                    self.measured_latency_samples = Some(rounded);
                    self.fractional_latency_frames = Some(report.delay_frames);
                    self.polarity_inverted = report.inverted;
                    self.ping_active = false;

                    if let Some(q) = ctx.status_queue {
                        q.push(crate::status::StatusUpdate::HardwareLatency {
                            node_id: ctx.node_id,
                            latency_samples: rounded as u32,
                        });
                    }
                }
            } else {
                self.tracker.skip_disconnected_return();
                self.measurement_status = self.tracker.status();
            }

            if self.ping_active {
                self.ping_timer = self.ping_timer.saturating_add(frames);
            }

            outputs.set_out(out_buffer, pool);
        } else {
            match (inputs.return_audio, inputs.in_audio) {
                (Some(ret_buf), Some(in_buf)) => {
                    pool.return_audio_buffer(in_buf);
                    outputs.set_out(ret_buf, pool);
                }
                (Some(ret_buf), None) => {
                    outputs.set_out(ret_buf, pool);
                }
                (None, Some(in_buf)) => {
                    outputs.set_out(in_buf, pool);
                }
                (None, None) => {
                    outputs.set_out(pool.get_audio_buffer_zeroed(frames, ctx.channels), pool);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;
    use crate::{
        dsp::mtdm::synthesize_frame,
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    #[test]
    fn test_default_construction() {
        let node = ExternalHardwareFxNode::default();
        assert!(!node.ping_active);
        assert_eq!(node.ping_timer, 0);
        assert!(node.measured_latency_samples.is_none());
        assert!(node.fractional_latency_frames.is_none());
        assert!(!node.polarity_inverted);
        assert_eq!(node.measurement_status, MtdmStatus::BelowThreshold);
        assert_eq!(node.latency_samples(), 0);
    }

    #[test]
    fn test_new_matches_default() {
        let from_new = ExternalHardwareFxNode::new();
        let from_default = ExternalHardwareFxNode::default();
        assert_eq!(from_new.ping_active, from_default.ping_active);
        assert_eq!(from_new.ping_timer, from_default.ping_timer);
        assert_eq!(
            from_new.measured_latency_samples,
            from_default.measured_latency_samples
        );
        assert_eq!(from_new.latency_samples(), from_default.latency_samples());
    }

    #[test]
    fn test_trigger_ping_sets_state() {
        let mut node = ExternalHardwareFxNode::new();
        node.ping_active = false;
        node.ping_timer = 42;
        node.measured_latency_samples = Some(100);
        assert_eq!(node.latency_samples(), 100);

        node.trigger_ping();

        assert!(node.ping_active);
        assert_eq!(node.ping_timer, 0);
        assert!(node.measured_latency_samples.is_none());
        assert!(node.fractional_latency_frames.is_none());
        assert_eq!(node.latency_samples(), 0);
    }

    #[test]
    fn test_handle_message_impl_trigger_latency_ping() {
        let mut node = ExternalHardwareFxNode::new();
        node.ping_timer = 999;
        node.measured_latency_samples = Some(50);

        node.handle_message_impl(crate::graph::GraphMessage::TriggerLatencyPing);

        assert!(node.ping_active);
        assert_eq!(node.ping_timer, 0);
        assert!(node.measured_latency_samples.is_none());
    }

    #[test]
    fn test_handle_message_impl_ignores_other_messages() {
        let mut node = ExternalHardwareFxNode::new();
        node.ping_active = false;
        node.ping_timer = 10;
        node.measured_latency_samples = Some(200);

        node.handle_message_impl(crate::graph::GraphMessage::SetBypass(true));

        assert!(!node.ping_active);
        assert_eq!(node.ping_timer, 10);
        assert_eq!(node.measured_latency_samples, Some(200));
        assert_eq!(node.latency_samples(), 200);
    }

    #[test]
    fn test_passthrough_uses_return_audio() {
        let mut node = ExternalHardwareFxNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();
        let frames = 64;
        let channels = ctx.channels;

        let mut inputs = node.create_input_batch(&mut pool);
        let in_buf = pool.get_audio_buffer(frames, channels);
        let mut ret_buf = pool.get_audio_buffer(frames, channels);
        ret_buf.as_raw_mut()[0] = 0.42;
        inputs.set(0, DataValue::Audio(in_buf), &mut pool);
        inputs.set(1, DataValue::Audio(ret_buf), &mut pool);

        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);

        let out_buf = output
            .get(0)
            .expect("expected output")
            .as_audio()
            .expect("expected audio");
        assert!(
            (out_buf.as_raw()[0] - 0.42).abs() < 1e-6,
            "return_audio should pass through"
        );
        pool.return_data_batch(output);
    }

    #[test]
    fn test_passthrough_falls_back_to_in_audio() {
        let mut node = ExternalHardwareFxNode::new();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();
        let frames = 64;
        let channels = ctx.channels;

        let mut inputs = node.create_input_batch(&mut pool);
        let mut in_buf = pool.get_audio_buffer(frames, channels);
        in_buf.as_raw_mut()[0] = 0.77;
        inputs.set(0, DataValue::Audio(in_buf), &mut pool);

        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);

        let out_buf = output
            .get(0)
            .expect("expected output")
            .as_audio()
            .expect("expected audio");
        assert!(
            (out_buf.as_raw()[0] - 0.77).abs() < 1e-6,
            "in_audio should pass through when return_audio is absent"
        );
        pool.return_data_batch(output);
    }

    #[test]
    fn test_ping_sends_mtdm_stimulus() {
        let mut node = ExternalHardwareFxNode::new();
        node.trigger_ping();

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();
        let frames = 64;
        let channels = ctx.channels;

        let inputs = node.create_input_batch(&mut pool);
        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);

        let out_buf = output
            .get(0)
            .expect("expected output")
            .as_audio()
            .expect("expected audio");
        for frame in 0..frames {
            let expected = synthesize_frame(frame as u64);
            for ch in 0..channels {
                let sample = out_buf.as_raw()[frame * channels + ch];
                assert!(
                    (sample - expected).abs() < 1e-6,
                    "channel {ch} frame {frame} MTDM mismatch: got {sample}, expected {expected}"
                );
            }
        }
        pool.return_data_batch(output);
    }

    #[test]
    fn test_ping_timer_increments_when_no_return() {
        let mut node = ExternalHardwareFxNode::new();
        node.trigger_ping();

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();
        let frames = 32;

        let inputs = node.create_input_batch(&mut pool);
        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);
        pool.return_data_batch(output);
        assert_eq!(node.ping_timer, 32);
        assert!(node.ping_active, "should still be pinging");

        let inputs = node.create_input_batch(&mut pool);
        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);
        pool.return_data_batch(output);
        assert_eq!(node.ping_timer, 64);
        assert!(node.ping_active, "should still be pinging");
    }

    #[test]
    fn test_ping_resolves_attenuated_inverted_outboard_loop_and_reports_pdc() {
        const DELAY_SAMPLES: usize = 192;
        const FRAMES: usize = 128;

        let mut node = ExternalHardwareFxNode::new();
        node.activate(48_000.0, FRAMES);
        node.trigger_ping();

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            channels: 2,
            ..ProcessContext::default()
        };

        // Simulate -20 dB (0.1x) inverted external hardware loopback with 192-sample delay.
        let mut delay_line: Vec<f32> = vec![0.0; DELAY_SAMPLES];
        let mut cursor = 0usize;

        for _ in 0..300 {
            let mut inputs = node.create_input_batch(&mut pool);
            let mut ret_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
            for f in 0..FRAMES {
                let sample = -0.1 * delay_line[cursor];
                ret_buf.as_raw_mut()[f * 2] = sample;
                ret_buf.as_raw_mut()[f * 2 + 1] = sample;
                cursor = (cursor + 1) % DELAY_SAMPLES;
            }
            inputs.set(1, DataValue::Audio(ret_buf), &mut pool);

            let output = node.process_buffer(inputs, FRAMES, &mut pool, &ctx);
            let out_buf = output
                .get(0)
                .expect("expected output")
                .as_audio()
                .expect("expected audio");

            let mut write_cursor =
                (cursor + DELAY_SAMPLES - (FRAMES % DELAY_SAMPLES)) % DELAY_SAMPLES;
            for f in 0..FRAMES {
                delay_line[write_cursor] = out_buf.as_raw()[f * 2];
                write_cursor = (write_cursor + 1) % DELAY_SAMPLES;
            }
            pool.return_data_batch(output);

            if !node.ping_active {
                break;
            }
        }

        assert!(!node.ping_active, "MTDM measurement should have completed");
        assert_eq!(node.measurement_status, MtdmStatus::Resolved);
        assert_eq!(node.measured_latency_samples, Some(DELAY_SAMPLES));
        assert_eq!(node.latency_samples(), DELAY_SAMPLES as u32);
        assert!(
            node.polarity_inverted,
            "Polarity inversion must be detected"
        );
    }

    #[test]
    fn test_ping_silent_return_stays_below_threshold() {
        let mut node = ExternalHardwareFxNode::new();
        node.activate(48_000.0, 64);
        node.trigger_ping();

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            channels: 2,
            ..ProcessContext::default()
        };

        for _ in 0..8 {
            let mut inputs = node.create_input_batch(&mut pool);
            let ret_buf = pool.get_audio_buffer_zeroed(64, 2);
            inputs.set(1, DataValue::Audio(ret_buf), &mut pool);
            let output = node.process_buffer(inputs, 64, &mut pool, &ctx);
            pool.return_data_batch(output);
        }

        assert!(node.ping_active);
        assert_eq!(node.measurement_status, MtdmStatus::BelowThreshold);
        assert!(node.measured_latency_samples.is_none());
        assert_eq!(node.latency_samples(), 0);
    }

    #[test]
    fn test_handle_message_via_graph_node_trait() {
        let mut node = ExternalHardwareFxNode::new();
        GraphNode::handle_message(&mut node, crate::graph::GraphMessage::TriggerLatencyPing);

        assert!(node.ping_active);
        assert_eq!(node.ping_timer, 0);
        assert!(node.measured_latency_samples.is_none());
    }
}
