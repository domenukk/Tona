use crate::{AudioBufferPool, ProcessContext, fast_math::ext::MissingFloatExt};
extern crate alloc;

use audio_engine_macros::audio_node;

/// Declared `ducking_speed` default: envelope step per sample towards the ducking target.
const DEFAULT_DUCKING_SPEED: f32 = 0.01;
/// Default energy threshold above which ducking is engaged.
const DEFAULT_DUCKING_THRESHOLD: f32 = 0.1;
/// Default maximum ducking depth (0.0 = no ducking, 1.0 = full silence).
const DEFAULT_DUCKING_DEPTH: f32 = 0.8;

#[audio_node]
#[node(name = "DJ Stems Auto Duck", doc = "docs/modules/dj_stems_auto.md")]
#[inputs(
    deck_a_vocals(Audio, doc = "Deck A Vocals"),
    deck_a_bass(Audio, doc = "Deck A Bass"),
    deck_b_vocals(Audio, doc = "Deck B Vocals"),
    deck_b_bass(Audio, doc = "Deck B Bass"),
    ducking_speed(
        Control,
        default = 0.01,
        min = 0.001,
        max = 0.1,
        doc = "Ducking release/attack speed"
    ),
    ducking_threshold(
        Control,
        default = 0.1,
        min = 0.0,
        max = 1.0,
        doc = "Energy threshold above which ducking is engaged"
    ),
    ducking_depth(
        Control,
        default = 0.8,
        min = 0.0,
        max = 1.0,
        doc = "Maximum ducking depth (0.0 = no ducking, 1.0 = full silence)"
    )
)]
#[outputs(
    deck_b_vocals_out(Audio, required, doc = "Ducked Deck B Vocals"),
    deck_b_bass_out(Audio, required, doc = "Ducked Deck B Bass")
)]
#[derive(Debug)]
pub struct DjStemsAutoNode {
    pub ducking_speed: f32,
    pub ducking_threshold: f32,
    pub ducking_depth: f32,

    // Internal state
    vocal_duck_env: f32,
    bass_duck_env: f32,
}

impl Default for DjStemsAutoNode {
    fn default() -> Self {
        Self {
            ducking_speed: DEFAULT_DUCKING_SPEED,
            ducking_threshold: DEFAULT_DUCKING_THRESHOLD,
            ducking_depth: DEFAULT_DUCKING_DEPTH,
            vocal_duck_env: 0.0,
            bass_duck_env: 0.0,
        }
    }
}

impl DjStemsAutoNode {
    /// Returns the number of active voices (always 0 for auto-duck node).
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Polls for status updates (none for auto-duck node).
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    /// Handles incoming graph messages.
    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    /// Computes per-sample energy across all channels for a given input buffer.
    fn compute_energy(
        buf: Option<&crate::graph::AudioBuffer>,
        frame_idx: usize,
        channels: usize,
    ) -> f32 {
        let Some(b) = buf else {
            return 0.0;
        };
        let raw = b.as_raw();
        let in_ch = b.channels().max(1);
        let mut energy = 0.0;
        for ch in 0..channels {
            energy += raw
                .get(frame_idx * in_ch + ch.min(in_ch - 1))
                .copied()
                .unwrap_or(0.0)
                .abs();
        }
        energy
    }

    /// Advances an envelope follower towards the target based on overlap detection.
    fn advance_envelope(env: &mut f32, overlap: bool, speed: f32) {
        if overlap {
            *env += speed;
        } else {
            *env -= speed;
        }
        *env = env.clamp(0.0, 1.0);
    }
    pub(crate) fn process(
        &mut self,
        inputs: DjStemsAutoNodeInputs,
        outputs: &mut DjStemsAutoNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let mut out_voc = pool.get_audio_buffer_zeroed(frames, channels);
        let mut out_bas = pool.get_audio_buffer_zeroed(frames, channels);

        let a_voc = inputs.deck_a_vocals.as_ref();
        let a_bas = inputs.deck_a_bass.as_ref();
        let b_voc = inputs.deck_b_vocals.as_ref();
        let b_bas = inputs.deck_b_bass.as_ref();
        let b_voc_ch = b_voc.map_or(1, |b| b.channels().max(1));
        let b_bas_ch = b_bas.map_or(1, |b| b.channels().max(1));
        let b_voc_raw = b_voc.map(crate::graph::AudioBuffer::as_raw);
        let b_bas_raw = b_bas.map(crate::graph::AudioBuffer::as_raw);

        for i in 0..frames {
            let speed = inputs.ducking_speed.at(i);
            let threshold = inputs.ducking_threshold.at(i);
            let depth = inputs.ducking_depth.at(i);

            let idx_base = i * channels;
            let a_voc_energy = Self::compute_energy(a_voc, i, channels);
            let a_bas_energy = Self::compute_energy(a_bas, i, channels);
            let b_voc_energy = Self::compute_energy(b_voc, i, channels);
            let b_bas_energy = Self::compute_energy(b_bas, i, channels);

            // Envelope followers: duck Deck B when both decks have energy
            let voc_overlap = a_voc_energy > threshold && b_voc_energy > threshold;
            let bas_overlap = a_bas_energy > threshold && b_bas_energy > threshold;
            Self::advance_envelope(&mut self.vocal_duck_env, voc_overlap, speed);
            Self::advance_envelope(&mut self.bass_duck_env, bas_overlap, speed);

            let voc_gain = 1.0 - (self.vocal_duck_env * depth);
            let bas_gain = 1.0 - (self.bass_duck_env * depth);

            for ch in 0..channels {
                let idx = idx_base + ch;
                let v_in = b_voc_raw.map_or(0.0, |raw| {
                    raw.get(i * b_voc_ch + ch.min(b_voc_ch - 1))
                        .copied()
                        .unwrap_or(0.0)
                });
                let b_in = b_bas_raw.map_or(0.0, |raw| {
                    raw.get(i * b_bas_ch + ch.min(b_bas_ch - 1))
                        .copied()
                        .unwrap_or(0.0)
                });
                out_voc.as_raw_mut()[idx] = v_in * voc_gain;
                out_bas.as_raw_mut()[idx] = b_in * bas_gain;
            }
        }

        if let Some(buf) = inputs.deck_a_vocals {
            pool.return_audio_buffer(buf);
        }
        if let Some(buf) = inputs.deck_a_bass {
            pool.return_audio_buffer(buf);
        }
        if let Some(buf) = inputs.deck_b_vocals {
            pool.return_audio_buffer(buf);
        }
        if let Some(buf) = inputs.deck_b_bass {
            pool.return_audio_buffer(buf);
        }

        outputs.set_deck_b_vocals_out(out_voc, pool);
        outputs.set_deck_b_bass_out(out_bas, pool);
    }

    /// Resets the vocal and bass ducking envelope followers while preserving user parameters.
    pub const fn reset_impl(&mut self) {
        self.vocal_duck_env = 0.0;
        self.bass_duck_env = 0.0;
    }

    /// Computes an SNR-like quality metric for stem isolation.
    ///
    /// Compares the energy of the isolated stem against the residual
    /// (original mix minus the stem). Higher values (in dB) indicate
    /// cleaner separation.
    ///
    /// # Arguments
    /// * `stem` — The isolated stem audio (e.g. vocals-only).
    /// * `mix` — The original full mix audio.
    ///
    /// # Returns
    /// Quality score in dB. Returns `f32::NEG_INFINITY` if the
    /// stem is silent, and `f32::INFINITY` if the residual is silent
    /// (perfect isolation).
    #[must_use]
    pub fn compute_isolation_quality_snr(stem: &[f32], mix: &[f32]) -> f32 {
        /// Minimum energy floor to avoid log(0).
        const ENERGY_FLOOR: f64 = 1e-12;

        let len = stem.len().min(mix.len());
        if len == 0 {
            return f32::NEG_INFINITY;
        }

        let mut stem_energy = 0.0_f64;
        let mut residual_energy = 0.0_f64;

        for i in 0..len {
            let s = f64::from(stem[i]);
            let r = f64::from(mix[i] - stem[i]); // residual = mix - stem
            stem_energy += s * s;
            residual_energy += r * r;
        }

        stem_energy = stem_energy.max(ENERGY_FLOOR);
        residual_energy = residual_energy.max(ENERGY_FLOOR);

        (10.0 * MissingFloatExt::log10(stem_energy / residual_energy)) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const TEST_SAMPLE_RATE: f64 = 44100.0;
    const TEST_FRAMES: usize = 128;

    fn constant_buffer(
        pool: &mut AudioBufferPool,
        value: f32,
        frames: usize,
    ) -> crate::graph::AudioBuffer {
        let mut buf = pool.get_audio_buffer(frames, 1);
        buf.as_raw_mut().fill(value);
        buf
    }

    #[test]
    fn test_dj_stems_auto_duck_default() {
        let node = DjStemsAutoNode::default();
        assert_eq!(node.ducking_speed, DEFAULT_DUCKING_SPEED);
        assert_eq!(node.ducking_threshold, DEFAULT_DUCKING_THRESHOLD);
        assert_eq!(node.ducking_depth, DEFAULT_DUCKING_DEPTH);
        assert_eq!(node.vocal_duck_env, 0.0);
        assert_eq!(node.bass_duck_env, 0.0);
    }

    #[test]
    fn test_dj_stems_auto_active_voices_is_zero() {
        let node = DjStemsAutoNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_dj_stems_auto_poll_status_is_none() {
        let mut node = DjStemsAutoNode::default();
        assert!(node.poll_status_impl().is_none());
    }

    #[test]
    fn test_dj_stems_auto_handle_message_no_panic() {
        let mut node = DjStemsAutoNode::default();
        node.handle_message_impl(crate::graph::GraphMessage::KillLowestPriorityVoice);
    }

    #[test]
    fn test_ducking_engages_when_both_decks_overlap() {
        let mut node = DjStemsAutoNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, TEST_SAMPLE_RATE);

        // Both decks have loud vocals
        for _ in 0..50 {
            let a_voc = constant_buffer(&mut pool, 0.5, TEST_FRAMES);
            let a_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);
            let b_voc = constant_buffer(&mut pool, 0.5, TEST_FRAMES);
            let b_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);

            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(a_voc),
                DataValue::Audio(a_bas),
                DataValue::Audio(b_voc),
                DataValue::Audio(b_bas),
                DataValue::Control(0.05), // fast ducking speed
                DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
                DataValue::Control(DEFAULT_DUCKING_DEPTH),
            ]);
            node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        }

        // Vocal envelope should have risen due to overlap
        assert!(
            node.vocal_duck_env > 0.5,
            "Vocal ducking should engage with overlap: env={}",
            node.vocal_duck_env
        );
    }

    #[test]
    fn test_no_ducking_without_overlap() {
        let mut node = DjStemsAutoNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, TEST_SAMPLE_RATE);

        // Only Deck A has vocals, Deck B is silent
        for _ in 0..20 {
            let a_voc = constant_buffer(&mut pool, 0.5, TEST_FRAMES);
            let a_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);
            let b_voc = constant_buffer(&mut pool, 0.0, TEST_FRAMES); // silent
            let b_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);

            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(a_voc),
                DataValue::Audio(a_bas),
                DataValue::Audio(b_voc),
                DataValue::Audio(b_bas),
                DataValue::Control(0.05),
                DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
                DataValue::Control(DEFAULT_DUCKING_DEPTH),
            ]);
            node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        }

        assert!(
            node.vocal_duck_env < 0.01,
            "No ducking without overlap: env={}",
            node.vocal_duck_env
        );
    }

    #[test]
    fn test_ducking_output_is_finite() {
        let mut node = DjStemsAutoNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, TEST_SAMPLE_RATE);

        let a_voc = constant_buffer(&mut pool, 0.8, TEST_FRAMES);
        let a_bas = constant_buffer(&mut pool, 0.3, TEST_FRAMES);
        let b_voc = constant_buffer(&mut pool, 0.6, TEST_FRAMES);
        let b_bas = constant_buffer(&mut pool, 0.5, TEST_FRAMES);

        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(a_voc),
            DataValue::Audio(a_bas),
            DataValue::Audio(b_voc),
            DataValue::Audio(b_bas),
            DataValue::Control(0.01),
            DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
            DataValue::Control(DEFAULT_DUCKING_DEPTH),
        ]);
        let out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);

        for (i, val) in out.iter().enumerate() {
            if let DataValue::Audio(buf) = val {
                assert!(
                    buf.as_raw().iter().all(|s| s.is_finite()),
                    "Output {i} must be finite"
                );
            }
        }
    }

    #[test]
    fn test_defaults_valid() {
        let ducking_threshold = core::hint::black_box(DEFAULT_DUCKING_THRESHOLD);
        let ducking_depth = core::hint::black_box(DEFAULT_DUCKING_DEPTH);

        assert!(ducking_threshold > 0.0);
        assert!(ducking_depth > 0.0 && ducking_depth <= 1.0);
    }

    #[test]
    fn test_high_threshold_prevents_ducking() {
        let mut node = DjStemsAutoNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, TEST_SAMPLE_RATE);

        // Both decks have moderate energy (0.5), but threshold is set very high
        for _ in 0..50 {
            let a_voc = constant_buffer(&mut pool, 0.5, TEST_FRAMES);
            let a_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);
            let b_voc = constant_buffer(&mut pool, 0.5, TEST_FRAMES);
            let b_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);

            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(a_voc),
                DataValue::Audio(a_bas),
                DataValue::Audio(b_voc),
                DataValue::Audio(b_bas),
                DataValue::Control(0.05),
                DataValue::Control(10.0), // threshold so high it never triggers
                DataValue::Control(DEFAULT_DUCKING_DEPTH),
            ]);
            node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        }

        assert!(
            node.vocal_duck_env < 0.01,
            "High threshold should prevent ducking: env={}",
            node.vocal_duck_env
        );
    }

    #[test]
    fn test_zero_depth_no_attenuation() {
        let mut node = DjStemsAutoNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, TEST_SAMPLE_RATE);

        // Drive envelope up with many overlapping frames
        for _ in 0..100 {
            let a_voc = constant_buffer(&mut pool, 0.5, TEST_FRAMES);
            let a_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);
            let b_voc = constant_buffer(&mut pool, 0.5, TEST_FRAMES);
            let b_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);

            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(a_voc),
                DataValue::Audio(a_bas),
                DataValue::Audio(b_voc),
                DataValue::Audio(b_bas),
                DataValue::Control(0.05),
                DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
                DataValue::Control(0.0), // zero depth = no attenuation
            ]);
            let out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);

            // With depth=0, output should equal input even with overlap
            if let Some(DataValue::Audio(voc_out)) = out.get(0) {
                for &s in voc_out.as_raw() {
                    assert!(
                        (s - 0.5).abs() < 1e-6,
                        "Zero depth should preserve signal, got {s}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_isolation_quality_perfect() {
        // If stem == mix (perfect isolation, no residual), SNR should be very high
        let mix = alloc::vec![0.5_f32; 1024];
        let stem = mix.clone();
        let snr = DjStemsAutoNode::compute_isolation_quality_snr(&stem, &mix);
        assert!(
            snr > 100.0,
            "Perfect isolation should give very high SNR, got {snr}"
        );
    }

    #[test]
    fn test_isolation_quality_half_bleed() {
        // stem = 0.5 * mix: half the energy leaks
        let mix: alloc::vec::Vec<f32> = (0..1024)
            .map(|i| (i as f32 / 1024.0 * core::f32::consts::TAU).sin())
            .collect();
        let stem: alloc::vec::Vec<f32> = mix.iter().map(|&s| s * 0.5).collect();
        let snr = DjStemsAutoNode::compute_isolation_quality_snr(&stem, &mix);
        // stem_energy = 0.25 * mix_energy, residual = 0.5 * mix, residual_energy = 0.25 * mix_energy
        // SNR ≈ 0 dB
        assert!(
            snr.abs() < 1.0,
            "50% bleed should give SNR near 0 dB, got {snr}"
        );
    }

    #[test]
    fn test_isolation_quality_silent_stem() {
        let mix = alloc::vec![0.5_f32; 1024];
        let stem = alloc::vec![0.0_f32; 1024];
        let snr = DjStemsAutoNode::compute_isolation_quality_snr(&stem, &mix);
        assert!(
            snr < -100.0,
            "Silent stem should give very negative SNR, got {snr}"
        );
    }

    #[test]
    fn test_isolation_quality_empty() {
        let snr = DjStemsAutoNode::compute_isolation_quality_snr(&[], &[]);
        assert!(
            snr == f32::NEG_INFINITY,
            "Empty input should return NEG_INFINITY"
        );
    }

    #[test]
    fn test_dj_stems_auto_reset_clears_duck_envelopes_and_restores_fresh_output() {
        const LEVEL: f32 = 0.7;
        const FAST_SPEED: f32 = 0.05;

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, TEST_SAMPLE_RATE);

        let mut node = DjStemsAutoNode::default();
        node.ducking_speed = FAST_SPEED;
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Control(FAST_SPEED),
                DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
                DataValue::Control(DEFAULT_DUCKING_DEPTH),
            ]),
            TEST_FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.vocal_duck_env > 0.0);
        assert!(node.bass_duck_env > 0.0);

        node.reset();

        assert!(node.vocal_duck_env.abs() < f32::EPSILON);
        assert!(node.bass_duck_env.abs() < f32::EPSILON);
        assert!((node.ducking_speed - FAST_SPEED).abs() < f32::EPSILON);

        let mut fresh = DjStemsAutoNode::default();
        fresh.ducking_speed = FAST_SPEED;

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Control(FAST_SPEED),
                DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
                DataValue::Control(DEFAULT_DUCKING_DEPTH),
            ]),
            TEST_FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Audio(constant_buffer(&mut pool, LEVEL, TEST_FRAMES)),
                DataValue::Control(FAST_SPEED),
                DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
                DataValue::Control(DEFAULT_DUCKING_DEPTH),
            ]),
            TEST_FRAMES,
            &mut pool,
            &ctx,
        );

        for port in 0..2 {
            let Some(DataValue::Audio(buf_reset)) = out_reset.get(port) else {
                panic!("Expected audio output on port {port} after reset");
            };
            let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(port) else {
                panic!("Expected audio output on port {port} from fresh node");
            };
            for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
                assert!(
                    (a - b).abs() < 1e-6,
                    "DjStemsAuto port {port} mismatch after reset: {a} vs {b}"
                );
            }
        }
    }

    #[test]
    fn test_dj_stems_auto_mono_inputs_in_stereo_graph_no_panic() {
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, TEST_SAMPLE_RATE);
        let mut node = DjStemsAutoNode::default();

        let a_voc = constant_buffer(&mut pool, 0.8, TEST_FRAMES);
        let a_bas = constant_buffer(&mut pool, 0.0, TEST_FRAMES);
        let b_voc = constant_buffer(&mut pool, 0.6, TEST_FRAMES);
        let b_bas = constant_buffer(&mut pool, 0.4, TEST_FRAMES);

        let out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(a_voc),
                DataValue::Audio(a_bas),
                DataValue::Audio(b_voc),
                DataValue::Audio(b_bas),
                DataValue::Control(0.05),
                DataValue::Control(DEFAULT_DUCKING_THRESHOLD),
                DataValue::Control(0.0),
            ]),
            TEST_FRAMES,
            &mut pool,
            &ctx,
        );
        let voc_out = out[0].as_audio().unwrap();
        assert!(
            (voc_out.get(TEST_FRAMES - 1, 1).unwrap_or(0.0) - 0.6).abs() < 1e-5,
            "Mono deck_b_vocals in stereo DjStemsAuto must populate last frame right channel without panic"
        );
    }
}
