use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::biquad::{BiquadCoeffs, Df2tBiquadState},
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext, buffers::AudioBufferExt},
};

/// Maximum number of frequency bands the vocoder supports.
const MAX_VOCODER_BANDS: usize = 32;

/// Lowest band center frequency (Hz).
const MIN_VOCODER_FREQ: f32 = 80.0;

/// Highest band center frequency ceiling (Hz).
const MAX_VOCODER_FREQ: f32 = 12_000.0;

/// Maximum vocoder band center frequency as a fraction of `sample_rate`, avoiding Nyquist pile-up
/// on low sample rates such as `8 kHz` and `16 kHz`.
const VOCODER_MAX_FREQ_SR_RATIO: f32 = 0.45;

/// Minimum frequency ratio above [`MIN_VOCODER_FREQ`] when `sample_rate` is extremely low.
const MIN_VOCODER_SPAN_RATIO: f32 = 1.25;

/// Reference sample rate (Hz) at which `ENVELOPE_ATTACK_COEFF` and `ENVELOPE_RELEASE_COEFF`
/// are calibrated (`~1.1 ms` fast attack and `~4.5 ms` slower release at `44.1 kHz`).
const VOCODER_REFERENCE_SAMPLE_RATE_HZ: f32 = 44_100.0;

/// Envelope follower attack coefficient (per-sample smoothing at `44.1 kHz`, fast attack).
const ENVELOPE_ATTACK_COEFF: f32 = 0.02;

/// Envelope follower release coefficient (per-sample smoothing at `44.1 kHz`, slower release).
const ENVELOPE_RELEASE_COEFF: f32 = 0.005;

/// Per-band constant-Q envelope-product makeup scale (`sqrt(bands) * VOCODER_BAND_MAKEUP_SCALE`),
/// compensating for the cascaded analysis + synthesis bandpass attenuation.
const VOCODER_BAND_MAKEUP_SCALE: f32 = 2.6;

/// Crossfade duration (seconds) when reconfiguring the active band count mid-stream.
const VOCODER_RECONFIG_XFADE_SECONDS: f32 = 0.010;

/// Sample-rate change tolerance (Hz) triggering an immediate filter-bank rebuild.
const SAMPLE_RATE_CHANGE_TOLERANCE_HZ: f32 = 1.0;

/// Per-sample dry/wet mix smoothing coefficient.
const MIX_SMOOTH_ALPHA: f32 = 0.025;

/// Neutral midpoint / raised-cosine scale factor.
const HALF_SCALE: f32 = 0.5;

/// Per-channel state for a single frequency band.
#[derive(Debug, Clone, Default)]
struct VocoderBandChannel {
    /// Analysis (modulator) filter state.
    analysis: Df2tBiquadState,
    /// Synthesis (carrier) filter state.
    synthesis: Df2tBiquadState,
    /// Tracked envelope amplitude for this band.
    envelope: f32,
}

impl VocoderBandChannel {
    /// Clears filter history and the tracked envelope.
    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Per-band state shared across channels, plus per-channel filter states.
#[derive(Debug, Clone)]
struct VocoderBand {
    /// Filter coefficients (shared across channels for the same band).
    coeffs: BiquadCoeffs,
    /// Per-channel filter and envelope state.
    channels: [VocoderBandChannel; crate::buffer_pool::MAX_CHANNELS],
}

impl Default for VocoderBand {
    fn default() -> Self {
        Self {
            coeffs: BiquadCoeffs::default(),
            channels: core::array::from_fn(|_i| VocoderBandChannel::default()),
        }
    }
}

/// An audio node that applies a multi-band channel vocoder effect.
///
/// The vocoder splits both modulator (input) and carrier signals into
/// frequency bands using bandpass filter banks, tracks the amplitude
/// envelope of each modulator band, and applies those envelopes to the
/// corresponding carrier bands. The result is the carrier signal shaped
/// by the spectral characteristics of the modulator.
#[audio_node]
#[node(name = "Vocoder", doc = "docs/modules/vocoder.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input (Modulator)"),
    carrier(Audio, doc = "Audio input (Carrier)"),
    bands(
        Control,
        Audio,
        min = 4.0,
        max = 32.0,
        default = 16.0,
        integer,
        doc = "Number of bands"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Dry/Wet mix"
    )
)]
#[outputs(out(Audio, required, doc = "Vocoded audio output"))]
#[derive(Debug, Clone)]
pub struct VocoderNode {
    /// Number of active frequency bands.
    pub bands: f32,
    /// Dry/wet mix.
    pub mix: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
    /// Active filter bank state for each band.
    band_states: Vec<VocoderBand>,
    /// Outgoing filter bank state drained during a band-count crossfade.
    prev_band_states: Vec<VocoderBand>,
    /// Last configured band count (to detect reconfiguration).
    last_band_count: usize,
    /// Band count of `prev_band_states` during an active crossfade.
    prev_band_count: usize,
    /// Total frames in the active band-count crossfade.
    xfade_total_frames: usize,
    /// Remaining frames in the active band-count crossfade.
    xfade_frames_remaining: usize,
    /// Last known sample rate.
    last_sample_rate: f32,
    /// Sample-rate-scaled per-sample envelope follower attack coefficient.
    attack_coeff: f32,
    /// Sample-rate-scaled per-sample envelope follower release coefficient.
    release_coeff: f32,
    /// Sample-rate-scaled per-sample dry/wet mix smoothing coefficient.
    mix_coeff: f32,
}

impl Default for VocoderNode {
    fn default() -> Self {
        Self {
            bands: 16.0,
            mix: 1.0,
            smoothed_mix: 1.0,
            smoother_initialized: false,
            band_states: vec![VocoderBand::default(); MAX_VOCODER_BANDS],
            prev_band_states: vec![VocoderBand::default(); MAX_VOCODER_BANDS],
            last_band_count: 0,
            prev_band_count: 0,
            xfade_total_frames: 0,
            xfade_frames_remaining: 0,
            last_sample_rate: 0.0,
            attack_coeff: ENVELOPE_ATTACK_COEFF,
            release_coeff: ENVELOPE_RELEASE_COEFF,
            mix_coeff: MIX_SMOOTH_ALPHA,
        }
    }
}

impl VocoderNode {
    /// Scales a `44.1 kHz` per-sample one-pole smoothing coefficient `coeff_44k1` to `sample_rate`
    /// so the physical envelope time constant remains invariant across sample rates while preserving
    /// bit-identical coefficients at `44.1 kHz`.
    #[inline]
    #[must_use]
    pub fn sample_rate_envelope_coeff(coeff_44k1: f32, sample_rate: f32) -> f32 {
        let sr = sample_rate.max(1000.0);
        if (sr - VOCODER_REFERENCE_SAMPLE_RATE_HZ).abs() <= SAMPLE_RATE_CHANGE_TOLERANCE_HZ {
            coeff_44k1
        } else {
            (1.0 - libm::powf(1.0 - coeff_44k1, VOCODER_REFERENCE_SAMPLE_RATE_HZ / sr))
                .clamp(1e-6, 1.0)
        }
    }

    /// Computes the effective upper vocoder band frequency (Hz) clamped safely below Nyquist.
    #[inline]
    #[must_use]
    fn effective_max_vocoder_freq(sample_rate: f32) -> f32 {
        let clean_sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            VOCODER_REFERENCE_SAMPLE_RATE_HZ
        };
        (clean_sr * VOCODER_MAX_FREQ_SR_RATIO)
            .clamp(MIN_VOCODER_FREQ * MIN_VOCODER_SPAN_RATIO, MAX_VOCODER_FREQ)
    }

    /// Pre-configures envelope/mix coefficients and the active filter bank for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate);
        let target_bands = (self.bands.fast_round() as usize).clamp(4, MAX_VOCODER_BANDS);
        self.reconfigure_bands(target_bands, sr);
    }

    /// Recalculates filter coefficients when band count or sample rate changes.
    fn reconfigure_bands(&mut self, band_count: usize, sample_rate: f32) {
        let band_count = band_count.clamp(4, MAX_VOCODER_BANDS);
        let clean_sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            VOCODER_REFERENCE_SAMPLE_RATE_HZ
        };
        self.attack_coeff = Self::sample_rate_envelope_coeff(ENVELOPE_ATTACK_COEFF, clean_sr);
        self.release_coeff = Self::sample_rate_envelope_coeff(ENVELOPE_RELEASE_COEFF, clean_sr);
        self.mix_coeff = Self::sample_rate_envelope_coeff(MIX_SMOOTH_ALPHA, clean_sr);

        let max_freq = Self::effective_max_vocoder_freq(clean_sr);
        let min_freq = MIN_VOCODER_FREQ.min(max_freq / MIN_VOCODER_SPAN_RATIO);
        let log_min = libm::logf(min_freq);
        let log_max = libm::logf(max_freq);
        let bandwidth_octaves = libm::log2f(max_freq / min_freq) / (band_count as f32);
        let bw_factor = crate::fast_math::fast_exp2(bandwidth_octaves);
        let q = libm::sqrtf(bw_factor) / (bw_factor - 1.0).max(0.01);

        for (i, band_state) in self.band_states.iter_mut().enumerate().take(band_count) {
            // Logarithmically distribute band center frequencies below Nyquist.
            let t = i as f32 / (band_count as f32 - 1.0).max(1.0);
            let center_freq = libm::expf(log_min + t * (log_max - log_min));
            let coeffs = BiquadCoeffs::bandpass(clean_sr, center_freq, q);
            band_state.coeffs = coeffs;

            // Reset filter states when reconfiguring to avoid transients
            for ch_state in &mut band_state.channels {
                ch_state.reset();
            }
        }

        self.last_band_count = band_count;
        self.last_sample_rate = clean_sr;
    }

    /// Clears every band's per-channel filter and envelope state; coefficients
    /// and parameters are kept.
    pub fn reset_impl(&mut self) {
        for band in &mut self.band_states {
            for ch_state in &mut band.channels {
                ch_state.reset();
            }
        }
        for band in &mut self.prev_band_states {
            for ch_state in &mut band.channels {
                ch_state.reset();
            }
        }
        self.last_band_count = 0;
        self.prev_band_count = 0;
        self.xfade_total_frames = 0;
        self.xfade_frames_remaining = 0;
        self.smoother_initialized = false;
    }

    /// Starts a smooth dual-bank crossfade to `target_band_count` once any prior fade completes.
    fn maybe_begin_band_crossfade(&mut self, target_band_count: usize, sample_rate: f32) {
        if target_band_count != self.last_band_count && self.xfade_frames_remaining == 0 {
            core::mem::swap(&mut self.prev_band_states, &mut self.band_states);
            self.prev_band_count = self.last_band_count;
            self.reconfigure_bands(target_band_count, sample_rate);
            let xfade_frames = ((VOCODER_RECONFIG_XFADE_SECONDS * sample_rate) as usize).max(1);
            self.xfade_total_frames = xfade_frames;
            self.xfade_frames_remaining = xfade_frames;
        }
    }

    /// Processes a single sample through the vocoder for one channel.
    #[inline]
    fn process_vocoder_sample(
        band_states: &mut [VocoderBand],
        band_count: usize,
        modulator_sample: f32,
        carrier_sample: f32,
        ch: usize,
        attack_coeff: f32,
        release_coeff: f32,
    ) -> f32 {
        let mut output = 0.0;

        for band in band_states.iter_mut().take(band_count) {
            let ch_state = &mut band.channels[ch];
            let coeffs = &band.coeffs;

            // Filter modulator through analysis bandpass
            let modulator_band = ch_state.analysis.process(modulator_sample, coeffs);

            // Track envelope (asymmetric: fast attack, slow release)
            let abs_mod = modulator_band.abs();
            if abs_mod > ch_state.envelope {
                ch_state.envelope += attack_coeff * (abs_mod - ch_state.envelope);
            } else {
                ch_state.envelope += release_coeff * (abs_mod - ch_state.envelope);
            }

            // Filter carrier through synthesis bandpass
            let carrier_band = ch_state.synthesis.process(carrier_sample, coeffs);

            // Apply modulator envelope to carrier band
            output += carrier_band * ch_state.envelope;
        }

        let makeup = libm::sqrtf(band_count as f32) * VOCODER_BAND_MAKEUP_SCALE;
        crate::dsp::drums::soft_clip_cubic(output * makeup)
    }

    pub(crate) fn process(
        &mut self,
        inputs: VocoderNodeInputs,
        outputs: &mut VocoderNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        let mut carrier_buf = inputs.carrier;
        if let Some(ref mut cb) = carrier_buf {
            cb.bake_gain();
        }

        self.bands = inputs.bands.base();
        self.mix = inputs.mix.base().clamp(0.0, 1.0);
        let target_mix = self.mix;
        if !self.smoother_initialized {
            self.smoothed_mix = target_mix;
            self.smoother_initialized = true;
        }
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        let target_band_count = (self.bands.fast_round() as usize).clamp(4, MAX_VOCODER_BANDS);

        if self.last_band_count == 0
            || (sample_rate - self.last_sample_rate).abs() > SAMPLE_RATE_CHANGE_TOLERANCE_HZ
        {
            self.reconfigure_bands(target_band_count, sample_rate);
            self.xfade_total_frames = 0;
            self.xfade_frames_remaining = 0;
        } else {
            self.maybe_begin_band_crossfade(target_band_count, sample_rate);
        }

        let carrier_raw = carrier_buf
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let carrier_ch = carrier_buf.as_ref().map_or(1, |b| b.channels().max(1));

        for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
            if self.xfade_frames_remaining == 0 && target_band_count != self.last_band_count {
                self.maybe_begin_band_crossfade(target_band_count, sample_rate);
            }
            self.smoothed_mix += self.mix_coeff * (target_mix - self.smoothed_mix);
            let mix = self.smoothed_mix;
            let xfade_new_weight = if self.xfade_frames_remaining > 0 && self.xfade_total_frames > 0
            {
                let elapsed = (self.xfade_total_frames - self.xfade_frames_remaining) as f32;
                let progress = elapsed / (self.xfade_total_frames as f32);
                Some(
                    HALF_SCALE
                        * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * progress)),
                )
            } else {
                None
            };
            let active_band_count = self.last_band_count;
            let prev_band_count = self.prev_band_count;

            for (ch, frame_ch) in frame.iter_mut().enumerate().take(channels) {
                let modulator_sample = *frame_ch;

                let carrier_sample = if let Some(c_raw) = carrier_raw {
                    c_raw
                        .get(i * carrier_ch + ch.min(carrier_ch - 1))
                        .copied()
                        .unwrap_or(0.0)
                } else {
                    // Fallback: use modulator as carrier (self-vocoding)
                    modulator_sample
                };

                let attack_coeff = self.attack_coeff;
                let release_coeff = self.release_coeff;
                let new_vocoded = Self::process_vocoder_sample(
                    &mut self.band_states,
                    active_band_count,
                    modulator_sample,
                    carrier_sample,
                    ch,
                    attack_coeff,
                    release_coeff,
                );
                let vocoded = if let Some(w_new) = xfade_new_weight {
                    let prev_vocoded = Self::process_vocoder_sample(
                        &mut self.prev_band_states,
                        prev_band_count,
                        modulator_sample,
                        carrier_sample,
                        ch,
                        attack_coeff,
                        release_coeff,
                    );
                    prev_vocoded * (1.0 - w_new) + new_vocoded * w_new
                } else {
                    new_vocoded
                };

                *frame_ch = modulator_sample * (1.0 - mix) + vocoded * mix;
            }

            if self.xfade_frames_remaining > 0 {
                self.xfade_frames_remaining -= 1;
            }
        }

        if let Some(c_buf) = carrier_buf {
            pool.return_audio_buffer(c_buf);
        }
        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_vocoder_output_differs_from_input() {
        let mut node = VocoderNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::<'_> {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // Create modulator: 440 Hz sine
        let mut batch = pool.get_data_batch(2);
        let mut audio_in = pool.get_audio_buffer(256, 1);
        for i in 0..256 {
            audio_in.as_raw_mut()[i] =
                (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
        }
        let input_copy: Vec<f32> = audio_in.as_raw().to_vec();
        batch.push(DataValue::Audio(audio_in));

        // Create carrier: 1000 Hz sine
        let mut carrier = pool.get_audio_buffer(256, 1);
        for i in 0..256 {
            carrier.as_raw_mut()[i] =
                (i as f32 * 1000.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
        }
        batch.push(DataValue::Audio(carrier));

        let outputs = node.process_buffer(batch, 256, &mut pool, &context);
        assert_eq!(outputs.len(), 1);

        let out_audio = outputs[0].as_audio().unwrap();
        assert_eq!(out_audio.frames(), 256);

        // Verify the vocoder actually processes (output ≠ input)
        let out_raw = out_audio.as_raw();
        let mut any_different = false;
        for i in 0..256 {
            if (out_raw[i] - input_copy[i]).abs() > 1e-6 {
                any_different = true;
                break;
            }
        }
        assert!(any_different, "Vocoder output should differ from raw input");
    }

    #[test]
    fn test_vocoder_band_count_affects_output() {
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::<'_> {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        let make_batch = |pool: &mut AudioBufferPool| {
            let mut batch = pool.get_data_batch(2);
            let mut audio_in = pool.get_audio_buffer(256, 1);
            for i in 0..256 {
                audio_in.as_raw_mut()[i] =
                    (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
            }
            batch.push(DataValue::Audio(audio_in));
            let mut carrier = pool.get_audio_buffer(256, 1);
            for i in 0..256 {
                carrier.as_raw_mut()[i] =
                    (i as f32 * 1000.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
            }
            batch.push(DataValue::Audio(carrier));
            batch
        };

        // Process with 8 bands
        let mut node_8 = VocoderNode {
            bands: 8.0,
            ..Default::default()
        };
        let batch_8 = make_batch(&mut pool);
        let out_8 = node_8.process_buffer(batch_8, 256, &mut pool, &context);
        let out_8_raw: Vec<f32> = out_8[0].as_audio().unwrap().as_raw().to_vec();

        // Process with 24 bands
        let mut node_24 = VocoderNode {
            bands: 24.0,
            ..Default::default()
        };
        let batch_24 = make_batch(&mut pool);
        let out_24 = node_24.process_buffer(batch_24, 256, &mut pool, &context);
        let out_24_raw: Vec<f32> = out_24[0].as_audio().unwrap().as_raw().to_vec();

        // Different band counts should produce different output
        let mut any_different = false;
        for i in 0..256 {
            if (out_8_raw[i] - out_24_raw[i]).abs() > 1e-6 {
                any_different = true;
                break;
            }
        }
        assert!(
            any_different,
            "Different band counts should produce different vocoder output"
        );
    }

    #[test]
    fn test_vocoder_dry_wet_mix() {
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::<'_> {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // With mix = 0.0, output should equal input
        let mut node = VocoderNode {
            mix: 0.0,
            ..Default::default()
        };
        let mut batch = pool.get_data_batch(2);
        let mut audio_in = pool.get_audio_buffer(128, 1);
        for i in 0..128 {
            audio_in.as_raw_mut()[i] =
                (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
        }
        let input_copy: Vec<f32> = audio_in.as_raw().to_vec();
        batch.push(DataValue::Audio(audio_in));

        let mut carrier = pool.get_audio_buffer(128, 1);
        for i in 0..128 {
            carrier.as_raw_mut()[i] =
                (i as f32 * 1000.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
        }
        batch.push(DataValue::Audio(carrier));

        let outputs = node.process_buffer(batch, 128, &mut pool, &context);
        let out_raw = outputs[0].as_audio().unwrap().as_raw();

        for i in 0..128 {
            assert!(
                (out_raw[i] - input_copy[i]).abs() < 1e-6,
                "With mix=0.0, output[{}] should equal input: got {} vs {}",
                i,
                out_raw[i],
                input_copy[i]
            );
        }
    }

    #[test]
    fn test_vocoder_stereo() {
        let mut node = VocoderNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::<'_> {
            channels: 2,
            sample_rate: 44100.0,
            ..Default::default()
        };

        let mut batch = pool.get_data_batch(2);
        let mut audio_in = pool.get_audio_buffer(64, 2);
        for i in 0..128 {
            audio_in.as_raw_mut()[i] =
                (i as f32 * 300.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
        }
        batch.push(DataValue::Audio(audio_in));

        let mut carrier = pool.get_audio_buffer(64, 2);
        for i in 0..128 {
            carrier.as_raw_mut()[i] =
                (i as f32 * 800.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
        }
        batch.push(DataValue::Audio(carrier));

        let outputs = node.process_buffer(batch, 64, &mut pool, &context);
        assert_eq!(outputs.len(), 1);
        let out_audio = outputs[0].as_audio().unwrap();
        assert_eq!(out_audio.frames(), 64);
        assert_eq!(out_audio.channels(), 2);
    }

    #[test]
    fn test_vocoder_self_vocoding_without_carrier() {
        let mut node = VocoderNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::<'_> {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // Only modulator input, no carrier — should use self-vocoding fallback
        let mut batch = pool.get_data_batch(1);
        let mut audio_in = pool.get_audio_buffer(256, 1);
        for i in 0..256 {
            audio_in.as_raw_mut()[i] =
                (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
        }
        batch.push(DataValue::Audio(audio_in));
        // No carrier pushed — it will be None

        let outputs = node.process_buffer(batch, 256, &mut pool, &context);
        assert_eq!(outputs.len(), 1);
        let out_audio = outputs[0].as_audio().unwrap();
        assert_eq!(out_audio.frames(), 256);

        // Output should have some non-zero content (self-vocoding)
        let any_nonzero = out_audio.as_raw().iter().any(|&s| s.abs() > 1e-6);
        assert!(any_nonzero, "Self-vocoding should produce non-zero output");
    }

    const RESET_TEST_FRAMES: usize = 256;
    const RESET_TEST_SAMPLE_RATE: f64 = 44100.0;
    const RESET_TEST_MODULATOR_HZ: f32 = 440.0;
    const RESET_TEST_CARRIER_HZ: f32 = 1000.0;
    const RESET_TOLERANCE: f32 = 1e-6;

    fn sine_buffer(pool: &mut AudioBufferPool, freq_hz: f32) -> crate::graph::AudioBuffer {
        let mut buf = pool.get_audio_buffer(RESET_TEST_FRAMES, 1);
        for (i, sample) in buf.as_raw_mut().iter_mut().enumerate() {
            *sample = (2.0 * core::f32::consts::PI * freq_hz * i as f32
                / RESET_TEST_SAMPLE_RATE as f32)
                .sin();
        }
        buf
    }

    fn process_reset_block(node: &mut VocoderNode, pool: &mut AudioBufferPool) -> Vec<f32> {
        let context = ProcessContext::<'_> {
            channels: 1,
            sample_rate: RESET_TEST_SAMPLE_RATE,
            ..Default::default()
        };
        let mut batch = pool.get_data_batch(2);
        let modulator = sine_buffer(pool, RESET_TEST_MODULATOR_HZ);
        batch.push(DataValue::Audio(modulator));
        let carrier = sine_buffer(pool, RESET_TEST_CARRIER_HZ);
        batch.push(DataValue::Audio(carrier));
        let outputs = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &context);
        let raw = outputs[0]
            .as_audio()
            .expect("Vocoder must emit an audio buffer")
            .as_raw()
            .to_vec();
        outputs.return_to_pool(pool);
        raw
    }

    #[test]
    fn test_vocoder_reset_clears_band_state() {
        let mut pool = AudioBufferPool::new();

        let mut used = VocoderNode::default();
        process_reset_block(&mut used, &mut pool);
        used.reset();
        let after_reset = process_reset_block(&mut used, &mut pool);

        let mut fresh = VocoderNode::default();
        let expected = process_reset_block(&mut fresh, &mut pool);

        for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
            assert!(
                (got - want).abs() <= RESET_TOLERANCE,
                "Sample {i} after reset ({got}) must match a fresh vocoder ({want})"
            );
        }
    }

    #[test]
    fn test_vocoder_mono_carrier_in_stereo_graph_and_carrier_recycled() {
        let mut pool = AudioBufferPool::new();
        let mut node = VocoderNode::default();
        let frames = 256;
        let ctx = ProcessContext::<'_> {
            channels: 2,
            sample_rate: RESET_TEST_SAMPLE_RATE,
            ..Default::default()
        };

        let mut modulator = pool.get_audio_buffer(frames, 2);
        let mut carrier_mono = pool.get_audio_buffer_zeroed(frames, 1);
        for i in 0..frames {
            let m = (core::f32::consts::TAU * 440.0 * i as f32 / 44_100.0).sin();
            modulator.set(i, 0, m).expect("modulator ch0 set in bounds");
            modulator.set(i, 1, m).expect("modulator ch1 set in bounds");
            if i >= frames / 2 {
                carrier_mono
                    .set(i, 0, m)
                    .expect("carrier_mono ch0 set in bounds");
            }
        }
        let free_before =
            pool.audio_buckets.iter().map(Vec::len).sum::<usize>() + pool.emergency_scratch.len();
        let mut batch = pool.get_data_batch(4);
        batch.push(DataValue::Audio(modulator));
        batch.push(DataValue::Audio(carrier_mono));
        batch.push(DataValue::Control(16.0));
        batch.push(DataValue::Control(1.0));

        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = out[0].as_audio().unwrap();
        let tail_energy_r: f32 = (frames / 2..frames)
            .map(|f| out_buf.get(f, 1).unwrap_or(0.0).powi(2))
            .sum();
        assert!(
            tail_energy_r > 1e-5,
            "Mono carrier in stereo vocoder must drive right channel in second half of block, got {tail_energy_r}"
        );
        out.return_to_pool(&mut pool);
        let free_after =
            pool.audio_buckets.iter().map(Vec::len).sum::<usize>() + pool.emergency_scratch.len();
        assert_eq!(free_after, free_before + 2);
    }

    #[test]
    fn test_vocoder_wet_gain_preserves_usable_signal_level() {
        let mut pool = AudioBufferPool::new();
        let mut node = VocoderNode {
            bands: 24.0,
            mix: 1.0,
            ..Default::default()
        };
        let frames = 4096;
        let ctx = ProcessContext::<'_> {
            channels: 1,
            sample_rate: RESET_TEST_SAMPLE_RATE,
            ..Default::default()
        };
        let mut modulator = pool.get_audio_buffer(frames, 1);
        let mut carrier = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let m_phase = (i as f32 * 220.0 / 44_100.0).fract();
            let c_phase = (i as f32 * 110.0 / 44_100.0).fract();
            modulator.as_raw_mut()[i] = (m_phase * 2.0 - 1.0) * 0.25;
            carrier.as_raw_mut()[i] = (c_phase * 2.0 - 1.0) * 0.25;
        }
        let mut batch = pool.get_data_batch(4);
        batch.push(DataValue::Audio(modulator));
        batch.push(DataValue::Audio(carrier));
        batch.push(DataValue::Control(24.0));
        batch.push(DataValue::Control(1.0));

        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let raw = out[0].as_audio().expect("audio output").as_raw();
        let tail = &raw[frames / 2..];
        let rms = (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt();
        let peak = raw.iter().fold(0.0_f32, |acc, s| acc.max(s.abs()));
        assert!(
            rms >= 0.035,
            "24-band wet Vocoder must apply band makeup gain instead of dropping >28 dB, got RMS={rms}"
        );
        assert!(
            peak <= 1.0,
            "Vocoder output must remain bounded <= 1.0, got peak={peak}"
        );
        out.return_to_pool(&mut pool);
    }

    #[test]
    fn test_vocoder_sample_rate_envelope_coeff_scaling() {
        let atk_44k = VocoderNode::sample_rate_envelope_coeff(ENVELOPE_ATTACK_COEFF, 44_100.0);
        let rel_44k = VocoderNode::sample_rate_envelope_coeff(ENVELOPE_RELEASE_COEFF, 44_100.0);
        assert!((atk_44k - ENVELOPE_ATTACK_COEFF).abs() < 1e-6);
        assert!((rel_44k - ENVELOPE_RELEASE_COEFF).abs() < 1e-6);

        let atk_88k = VocoderNode::sample_rate_envelope_coeff(ENVELOPE_ATTACK_COEFF, 88_200.0);
        let two_steps_88k = 1.0 - (1.0 - atk_88k) * (1.0 - atk_88k);
        assert!(
            (two_steps_88k - atk_44k).abs() < 1e-5,
            "Two envelope steps at 88.2 kHz ({two_steps_88k}) must match one step at 44.1 kHz ({atk_44k})"
        );
    }
}
