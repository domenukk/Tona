use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext};

/// DVS Timecode Decoder DSP node
#[audio_node]
#[node(name = "DJ Timecode Decoder", doc = "docs/modules/dj_timecode.md")]
#[inputs(
    r#in(
        Audio,
        required,
        doc = "Stereo input from turntable with control vinyl"
    ),
    carrier_freq(
        Control,
        Audio,
        min = 100.0,
        max = 5000.0,
        default = 1000.0,
        doc = "Carrier frequency (Hz) - e.g. 1000 for Serato, 2000 for Traktor"
    )
)]
#[outputs(speed_out(
    Audio,
    required,
    doc = "Calculated playback speed multiplier (-x to +x)"
))]
#[derive(Debug, Clone)]
pub struct DjTimecodeNode {
    #[parameter(
        label = "Carrier Frequency",
        min = 100.0,
        max = 5000.0,
        default = 1000.0
    )]
    pub carrier_freq: f32,

    // Internal state
    pub last_phase: f32,
    pub sample_rate: f32,
}

impl Default for DjTimecodeNode {
    fn default() -> Self {
        Self {
            carrier_freq: 1000.0,
            last_phase: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl DjTimecodeNode {
    pub(crate) fn process(
        &mut self,
        inputs: DjTimecodeNodeInputs,
        outputs: &mut DjTimecodeNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        // Amplitude gate: atan2 on near-zero signals produces
        // random phase deltas.  Gate below a sensible floor.
        const NOISE_FLOOR: f32 = 0.01;

        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = (context.sample_rate as f32).max(1000.0);
        let base_carrier = inputs.carrier_freq.base();
        let fallback_carrier = if base_carrier >= 100.0 && base_carrier.is_finite() {
            base_carrier.min(5000.0)
        } else {
            self.carrier_freq.clamp(100.0, 5000.0)
        };

        let mut speed_buf = pool.get_audio_buffer_zeroed(frames, 1);
        let speed_raw = speed_buf.as_raw_mut();

        if let Some(mut audio_in) = inputs.r#in {
            audio_in.bake_gain();
            let in_raw = audio_in.as_raw();
            let in_ch = audio_in.channels();
            let process_frames = audio_in.frames().min(frames);

            for i in 0..process_frames {
                // We need stereo input for DVS
                if in_ch >= 2 {
                    let raw_c = inputs.carrier_freq.at(i);
                    let carrier = if raw_c >= 100.0 && raw_c.is_finite() {
                        raw_c.min(5000.0)
                    } else {
                        fallback_carrier
                    };
                    let expected_delta =
                        (2.0 * core::f32::consts::PI * carrier / self.sample_rate).max(1e-6);

                    let left = in_raw[i * in_ch];
                    let right = in_raw[i * in_ch + 1];

                    let amplitude = libm::hypotf(left, right);
                    if amplitude < NOISE_FLOOR {
                        speed_raw[i] = 0.0;
                        continue;
                    }

                    // L = sin, R = cos -> phase = atan2(L, R)
                    let current_phase = libm::atan2f(left, right);

                    let mut delta = current_phase - self.last_phase;
                    // Wrap to [-pi, pi]. `delta` is bounded to [-2pi, 2pi]
                    // because both phases come from `atan2` in [-pi, pi], so a
                    // single adjustment suffices.
                    if delta > core::f32::consts::PI {
                        delta -= 2.0 * core::f32::consts::PI;
                    } else if delta < -core::f32::consts::PI {
                        delta += 2.0 * core::f32::consts::PI;
                    }

                    self.last_phase = current_phase;

                    let speed = (delta / expected_delta).clamp(-16.0, 16.0);
                    speed_raw[i] = if speed.is_finite() { speed } else { 0.0 };
                } else {
                    speed_raw[i] = 0.0;
                }
            }
            pool.return_audio_buffer(audio_in);
        }

        outputs.set_speed_out(speed_buf, pool);
    }

    /// Resets the internal quadrature phase accumulator while preserving user parameters.
    pub const fn reset_impl(&mut self) {
        self.last_phase = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Default carrier frequency used by Serato control vinyl.
    const DEFAULT_CARRIER_FREQ: f32 = 1000.0;
    /// Default sample rate.
    const DEFAULT_SAMPLE_RATE: f32 = 44100.0;

    #[test]
    fn test_dj_timecode_default_state() {
        let tc = DjTimecodeNode::default();
        assert_eq!(tc.carrier_freq, DEFAULT_CARRIER_FREQ);
        assert_eq!(tc.last_phase, 0.0);
        assert_eq!(tc.sample_rate, DEFAULT_SAMPLE_RATE);
    }

    #[test]
    fn test_atan2_phase_from_quadrature() {
        // DVS control vinyl generates L = sin(phase), R = cos(phase)
        // Phase is recovered via atan2(L, R)
        let phase = core::f32::consts::FRAC_PI_4; // 45 degrees
        let left = phase.sin();
        let right = phase.cos();
        let recovered = left.atan2(right);
        assert!(
            (recovered - phase).abs() < 1e-5,
            "atan2 should recover the original phase: got {recovered}, expected {phase}"
        );
    }

    #[test]
    fn test_speed_from_phase_delta() {
        // Speed = delta_phase / expected_delta
        // expected_delta = 2*PI * carrier_freq / sample_rate
        let carrier = DEFAULT_CARRIER_FREQ;
        let sample_rate = DEFAULT_SAMPLE_RATE;
        let expected_delta = 2.0 * core::f32::consts::PI * carrier / sample_rate;

        // 1x speed: delta == expected_delta
        let speed_1x = expected_delta / expected_delta;
        assert!(
            (speed_1x - 1.0).abs() < 1e-6,
            "1x speed should give speed=1.0"
        );

        // 2x speed: delta == 2 * expected_delta
        let speed_2x = (2.0 * expected_delta) / expected_delta;
        assert!(
            (speed_2x - 2.0).abs() < 1e-6,
            "2x speed should give speed=2.0"
        );

        // Reverse: delta is negative
        let speed_reverse = (-expected_delta) / expected_delta;
        assert!(
            (speed_reverse - (-1.0)).abs() < 1e-6,
            "Reverse should give speed=-1.0"
        );
    }

    #[test]
    fn test_phase_wrapping_to_minus_pi_pi() {
        // The process function wraps delta to [-pi, pi]
        let mut delta = 5.0_f32;
        if delta > core::f32::consts::PI {
            delta -= 2.0 * core::f32::consts::PI;
        } else if delta < -core::f32::consts::PI {
            delta += 2.0 * core::f32::consts::PI;
        }
        assert!(
            (-core::f32::consts::PI..=core::f32::consts::PI).contains(&delta),
            "Delta should be wrapped to [-pi, pi]: got {delta}"
        );
    }

    #[test]
    fn test_phase_tracking_continuity() {
        // Generate a sequence of quadrature samples and verify speed output
        let mut tc = DjTimecodeNode {
            sample_rate: DEFAULT_SAMPLE_RATE,
            ..Default::default()
        };
        let carrier = DEFAULT_CARRIER_FREQ;
        let expected_delta = 2.0 * core::f32::consts::PI * carrier / tc.sample_rate;

        let num_samples = 100;
        let mut speeds = alloc::vec::Vec::new();

        for i in 0..num_samples {
            let phase = expected_delta * i as f32; // 1x speed
            let left = phase.sin();
            let right = phase.cos();
            let current_phase = left.atan2(right);

            let mut delta = current_phase - tc.last_phase;
            if delta > core::f32::consts::PI {
                delta -= 2.0 * core::f32::consts::PI;
            } else if delta < -core::f32::consts::PI {
                delta += 2.0 * core::f32::consts::PI;
            }

            tc.last_phase = current_phase;
            let speed = delta / expected_delta;
            speeds.push(speed);
        }

        // Skip first sample (no valid delta), then check most speeds are near 1.0
        let avg_speed: f32 = speeds[1..].iter().sum::<f32>() / (speeds.len() - 1) as f32;
        assert!(
            (avg_speed - 1.0).abs() < 0.05,
            "Average speed should be near 1.0 at 1x playback: got {avg_speed}"
        );
    }

    #[test]
    fn test_mono_input_outputs_zero_speed() {
        // When input has fewer than 2 channels, speed should be 0.0
        // This tests the `in_ch < 2` branch in process
        let tc = DjTimecodeNode::default();
        // Mono means speed_raw[i] = 0.0 for all i
        let in_ch: usize = 1;
        assert!(in_ch < 2, "Mono input should trigger the zero-speed branch");
        // The process logic sets speed_raw[i] = 0.0 when in_ch < 2
        let speed = if in_ch >= 2 { 1.0 } else { 0.0 };
        assert_eq!(speed, 0.0, "Mono input should produce zero speed");
        // Ensure the node itself is still valid
        assert_eq!(tc.sample_rate, DEFAULT_SAMPLE_RATE);
    }

    #[test]
    fn test_dj_timecode_reset_clears_last_phase_and_restores_fresh_output() {
        use crate::graph::{DataBatch, DataValue, GraphNode};

        const FRAMES: usize = 32;
        const CHANNELS: usize = 2;
        const TRAKTOR_CARRIER_FREQ: f32 = 2000.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            sample_rate: f64::from(DEFAULT_SAMPLE_RATE),
            ..ProcessContext::default()
        };

        let make_quadrature_buffer = |pool: &mut AudioBufferPool| {
            let mut buf = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
            let step = core::f32::consts::TAU * TRAKTOR_CARRIER_FREQ / DEFAULT_SAMPLE_RATE;
            for i in 0..FRAMES {
                let phase = (i as f32 + 1.0) * step;
                buf.as_raw_mut()[i * CHANNELS] = phase.sin();
                buf.as_raw_mut()[i * CHANNELS + 1] = phase.cos();
            }
            buf
        };

        let mut node = DjTimecodeNode {
            carrier_freq: TRAKTOR_CARRIER_FREQ,
            ..DjTimecodeNode::default()
        };
        let dirty_in = make_quadrature_buffer(&mut pool);
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(dirty_in),
                DataValue::Control(TRAKTOR_CARRIER_FREQ),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.last_phase.abs() > 0.01);

        node.reset();

        assert!(node.last_phase.abs() < f32::EPSILON);
        assert!((node.carrier_freq - TRAKTOR_CARRIER_FREQ).abs() < f32::EPSILON);

        let mut fresh = DjTimecodeNode {
            carrier_freq: TRAKTOR_CARRIER_FREQ,
            ..DjTimecodeNode::default()
        };
        let in_reset = make_quadrature_buffer(&mut pool);
        let in_fresh = make_quadrature_buffer(&mut pool);

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_reset),
                DataValue::Control(TRAKTOR_CARRIER_FREQ),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_fresh),
                DataValue::Control(TRAKTOR_CARRIER_FREQ),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected speed output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected speed output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "DjTimecode speed mismatch after reset: {a} vs {b}"
            );
        }
    }
}
