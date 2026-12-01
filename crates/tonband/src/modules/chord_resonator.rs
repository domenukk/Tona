use core::f32::consts::PI;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::{FastMathExt, ext::MissingFloatExt, semitone_ratio},
    graph::{AudioBufferExt, ProcessContext},
};

pub const NUM_VOICES: usize = 6;
pub const COMB_BUFFER_SIZE: usize = 8192; // 2^13 samples (~170ms at 48kHz, covers down to 6 Hz)
pub const COMB_BUFFER_MASK: usize = COMB_BUFFER_SIZE - 1;

/// Relative semitone intervals for chord voicings.
pub const CHORD_INTERVALS: [[f32; NUM_VOICES]; 8] = [
    [0.0, 3.0, 7.0, 10.0, 14.0, 19.0], // 0: Min7 (Root, m3, P5, m7, 9th, 12th)
    [0.0, 4.0, 7.0, 11.0, 14.0, 19.0], // 1: Maj7 (Root, M3, P5, M7, 9th, 12th)
    [0.0, 3.0, 7.0, 10.0, 14.0, 17.0], // 2: Min9 (Root, m3, P5, m7, 9th, 11th)
    [0.0, 4.0, 7.0, 11.0, 14.0, 21.0], // 3: Maj9 (Root, M3, P5, M7, 9th, 13th)
    [0.0, 5.0, 7.0, 12.0, 17.0, 19.0], // 4: Sus4 (Root, P4, P5, Oct, 11th, 12th)
    [0.0, 3.0, 6.0, 9.0, 12.0, 15.0],  // 5: Dim7 (Root, m3, dim5, dim7, Oct, m10)
    [0.0, 7.0, 14.0, 21.0, 28.0, 35.0], // 6: FifthStack (Stacked 5ths)
    [0.0, 12.0, 24.0, 36.0, 48.0, 60.0], // 7: Octaves
];

/// Tuned Resonant Comb Chord Bank.
/// Polyphonic resonant comb filter bank with 6 tuned delay lines creating lush
/// chord voicings, modal drones, and harmonic excitation from percussive or noisy inputs.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "ChordResonator",
    doc = "docs/modules/chord_resonator.md",
    effect
)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    root(
        Audio,
        Control,
        default = 48.0,
        min = 12.0,
        max = 96.0,
        doc = "Root MIDI note (48.0 = C3 = 130.81 Hz)"
    ),
    chord(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 7.0,
        doc = "Chord quality preset (0: Min7, 1: Maj7, 2: Min9, 3: Maj9, 4: Sus4, 5: Dim7, 6: `FifthStack`, 7: Octaves)"
    ),
    decay(
        Audio,
        Control,
        default = 2.0,
        min = 0.05,
        max = 10.0,
        doc = "Resonance RT60 decay time in seconds"
    ),
    damping(
        Audio,
        Control,
        default = 0.2,
        min = 0.0,
        max = 1.0,
        doc = "High frequency feedback damping"
    ),
    spread(
        Audio,
        Control,
        default = 0.6,
        min = 0.0,
        max = 1.0,
        doc = "Stereo pan spread across resonant voices"
    ),
    mix(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Dry / Wet mix balance"
    )
)]
#[outputs(out(Audio, required, doc = "Resonated stereo chord output"))]
pub struct ChordResonatorNode {
    pub buffers: [alloc::vec::Vec<f32>; NUM_VOICES],
    pub damping_states: [f32; NUM_VOICES],
    pub write_pos: usize,
    pub sample_rate: f32,
    pub smoothed_root: f32,
    pub smoothed_decay: f32,
    pub smoothed_damping: f32,
    pub smoothed_spread: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
}

impl Default for ChordResonatorNode {
    fn default() -> Self {
        Self {
            root: 48.0,
            chord: 0.0,
            decay: 2.0,
            damping: 0.2,
            spread: 0.6,
            mix: 0.5,
            buffers: core::array::from_fn(|_| alloc::vec![0.0; COMB_BUFFER_SIZE]),
            damping_states: [0.0; NUM_VOICES],
            write_pos: 0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            smoothed_root: 48.0,
            smoothed_decay: 2.0,
            smoothed_damping: 0.2,
            smoothed_spread: 0.6,
            smoothed_mix: 0.5,
            smoother_initialized: false,
        }
    }
}

impl ChordResonatorNode {
    pub fn reset_impl(&mut self) {
        for b in &mut self.buffers {
            b.fill(0.0);
        }
        self.damping_states = [0.0; NUM_VOICES];
        self.write_pos = 0;
        self.smoother_initialized = false;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    #[inline]
    fn read_comb(buffer: &[f32], delay_samples: f32, write_pos: usize) -> f32 {
        let read_pos = write_pos as f32 - delay_samples;
        let read_idx = read_pos.fast_floor() as isize;
        let frac = read_pos - read_idx as f32;

        let idx0 = ((read_idx % COMB_BUFFER_SIZE as isize + COMB_BUFFER_SIZE as isize) as usize)
            & COMB_BUFFER_MASK;
        let idx1 = (idx0 + 1) & COMB_BUFFER_MASK;

        buffer[idx0] * (1.0 - frac) + buffer[idx1] * frac
    }

    pub(crate) fn process(
        &mut self,
        inputs: ChordResonatorNodeInputs,
        outputs: &mut ChordResonatorNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let in_buf = inputs.r#in;
        let channels = in_buf
            .as_ref()
            .map_or_else(|| context.channels.max(2), |b| b.channels().max(2));
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > 0.1 {
            self.sample_rate = ctx_sr;
        }
        let sr = self.sample_rate.max(1000.0);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.0025 * sr))).clamp(0.0, 1.0);

        let target_root = inputs.root.base().clamp(12.0, 96.0);
        let chord_preset = (inputs.chord.base().clamp(0.0, 7.0) as usize).min(7);
        let target_decay = inputs.decay.base().clamp(0.05, 10.0);
        let target_damping = inputs.damping.base().clamp(0.0, 1.0);
        let target_spread = inputs.spread.base().clamp(0.0, 1.0);
        let target_mix = inputs.mix.base().clamp(0.0, 1.0);

        if !self.smoother_initialized {
            self.smoothed_root = target_root;
            self.smoothed_decay = target_decay;
            self.smoothed_damping = target_damping;
            self.smoothed_spread = target_spread;
            self.smoothed_mix = target_mix;
            self.smoother_initialized = true;
        }

        let intervals = CHORD_INTERVALS[chord_preset];
        let voice_scale = 1.0 / libm::sqrtf(NUM_VOICES as f32);

        let in_audio = in_buf.unwrap_or_zeroed(frames, channels, pool);
        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        let raw_in = in_audio.as_raw();
        let in_chans = in_audio.channels().max(1);

        let mut delays = [0.0f32; NUM_VOICES];
        let mut feedbacks = [0.0f32; NUM_VOICES];
        let mut pan_l = [0.0f32; NUM_VOICES];
        let mut pan_r = [0.0f32; NUM_VOICES];
        let mut last_root = -1.0_f32;
        let mut last_decay = -1.0_f32;
        let mut last_spread = -1.0_f32;

        for i in 0..frames {
            self.smoothed_root += smooth_alpha * (target_root - self.smoothed_root);
            self.smoothed_decay += smooth_alpha * (target_decay - self.smoothed_decay);
            self.smoothed_damping += smooth_alpha * (target_damping - self.smoothed_damping);
            self.smoothed_spread += smooth_alpha * (target_spread - self.smoothed_spread);
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);

            if (self.smoothed_root - last_root).abs() > 1e-4
                || (self.smoothed_decay - last_decay).abs() > 1e-4
                || (self.smoothed_spread - last_spread).abs() > 1e-4
            {
                last_root = self.smoothed_root;
                last_decay = self.smoothed_decay;
                last_spread = self.smoothed_spread;
                let root_freq = 440.0 * semitone_ratio(self.smoothed_root - 69.0);
                for v in 0..NUM_VOICES {
                    let v_freq = (root_freq * semitone_ratio(intervals[v])).clamp(20.0, sr * 0.48);
                    let d_samples = (sr / v_freq).clamp(2.0, (COMB_BUFFER_SIZE - 4) as f32);
                    delays[v] = d_samples;

                    let log_fb = -6.907_755 / (v_freq * self.smoothed_decay);
                    feedbacks[v] = MissingFloatExt::exp(log_fb).clamp(0.0, 0.9995);

                    let pan_bipolar =
                        (-1.0 + (v as f32 / (NUM_VOICES - 1) as f32) * 2.0) * self.smoothed_spread;
                    let angle = (pan_bipolar + 1.0) * (PI * 0.25);
                    let (sin_a, cos_a) = crate::fast_math::sincos_exact_f32(angle);
                    pan_l[v] = cos_a;
                    pan_r[v] = sin_a;
                }
            }

            let damp_alpha = 1.0 - self.smoothed_damping * 0.75;
            let mix_val = self.smoothed_mix;

            let raw_l = raw_in[i * in_chans];
            let in_l = if raw_l.is_finite() { raw_l } else { 0.0 };
            let in_r = if in_chans > 1 {
                let raw_r = raw_in[i * in_chans + 1];
                if raw_r.is_finite() { raw_r } else { 0.0 }
            } else {
                in_l
            };
            let in_sample = if in_chans > 1 {
                f32::midpoint(in_l, in_r)
            } else {
                in_l
            };

            let mut res_sum_l = 0.0f32;
            let mut res_sum_r = 0.0f32;

            for v in 0..NUM_VOICES {
                let raw_delayed = Self::read_comb(&self.buffers[v], delays[v], self.write_pos);
                let delayed = if raw_delayed.is_finite() {
                    raw_delayed
                } else {
                    0.0
                };

                // Lowpass feedback damping
                let fb_sig = delayed * feedbacks[v];
                let next_damp =
                    self.damping_states[v] + damp_alpha * (fb_sig - self.damping_states[v]);
                self.damping_states[v] = if next_damp.is_finite() {
                    next_damp
                } else {
                    0.0
                };

                // Write into circular comb buffer
                let comb_in = in_sample + self.damping_states[v];
                self.buffers[v][self.write_pos] = if comb_in.is_finite() { comb_in } else { 0.0 };

                res_sum_l += delayed * pan_l[v] * voice_scale;
                res_sum_r += delayed * pan_r[v] * voice_scale;
            }

            let dry_gain = 1.0 - mix_val;
            let wet_gain = mix_val;

            let out_l = in_l * dry_gain + res_sum_l * wet_gain;
            raw_out[i * channels] = if out_l.is_finite() {
                out_l.clamp(-2.0, 2.0)
            } else {
                0.0
            };
            if channels > 1 {
                let out_r = in_r * dry_gain + res_sum_r * wet_gain;
                raw_out[i * channels + 1] = if out_r.is_finite() {
                    out_r.clamp(-2.0, 2.0)
                } else {
                    0.0
                };
            }

            self.write_pos = (self.write_pos + 1) & COMB_BUFFER_MASK;
        }

        pool.return_audio_buffer(in_audio);
        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_chord_resonator_impulse_produces_harmonic_triad() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = ChordResonatorNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0f32;
        let context = ProcessContext {
            sample_rate: sr as f64,
            channels: 2,
            ..Default::default()
        };

        // Trigger with single unit impulse
        let block_size = 512;
        let total_blocks = 30; // ~348 ms of ringing
        let total_samples = block_size * total_blocks;

        let mut out_mono = Vec::with_capacity(total_samples);

        for block_idx in 0..total_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 2);
            let raw = in_buf.as_raw_mut();
            raw[..(block_size * 2)].fill(0.0);
            if block_idx == 0 {
                raw[0] = 1.0;
                raw[1] = 1.0;
            }

            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(48.0), // Root C3 = 130.81 Hz
                DataValue::Control(0.0),  // Min7: C3(130.8), Eb3(155.6), G3(196.0), Bb3(233.1)
                DataValue::Control(2.0),  // decay = 2.0s
                DataValue::Control(0.0),  // damping = 0.0
                DataValue::Control(0.0),  // spread = 0.0 (mono)
                DataValue::Control(1.0),  // 100% wet
            ]);

            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("Expected audio output");
            };

            let out_raw = out_buf.as_raw();
            for i in 0..block_size {
                out_mono.push(f32::midpoint(out_raw[i * 2], out_raw[i * 2 + 1]));
            }
        }

        // Measure Fourier peak amplitudes at C3 (130.81 Hz), Eb3 (155.56 Hz), G3 (196.00 Hz), Bb3 (233.08 Hz)
        let ringing_window = &out_mono[512..]; // skip initial impulse transient
        let n_samples = ringing_window.len() as f32;

        let test_freqs = [
            130.81f32, // C3
            155.56f32, // Eb3
            196.00f32, // G3
            233.08f32, // Bb3
        ];

        for &freq in &test_freqs {
            let mut cos_sum = 0.0f32;
            let mut sin_sum = 0.0f32;

            for (i, &s) in ringing_window.iter().enumerate() {
                let t = i as f32 / sr;
                let w = 2.0 * PI * freq * t;
                cos_sum += s * w.cos();
                sin_sum += s * w.sin();
            }

            let peak_amp = (cos_sum.hypot(sin_sum) * 2.0) / n_samples;

            assert!(
                peak_amp > 0.0005,
                "Prominent resonance peak expected at {freq:.1} Hz, got {peak_amp}"
            );
        }

        // Verify off-resonance frequency (142 Hz) is attenuated relative to resonant peaks
        let off_freq = 142.0f32;
        let mut cos_off = 0.0f32;
        let mut sin_off = 0.0f32;
        for (i, &s) in ringing_window.iter().enumerate() {
            let t = i as f32 / sr;
            let w = 2.0 * PI * off_freq * t;
            cos_off += s * w.cos();
            sin_off += s * w.sin();
        }
        let off_amp = (cos_off.hypot(sin_off) * 2.0) / n_samples;
        assert!(
            off_amp < 0.0002,
            "Off-resonance at 142 Hz should be suppressed, got {off_amp}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
