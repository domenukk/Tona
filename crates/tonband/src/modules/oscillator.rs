use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::{
    buffer_pool::AudioBufferPool,
    data_model::Waveform,
    dsp::oscillator::LiteOscillator,
    graph::{AudioBuffer, GraphParameterSmoother, ProcessContext, SendProducer},
    resample::{Downsampler, Upsampler},
};

const SMOOTHING_TIME_MS_NORMAL: f32 = 5.0;
const SMOOTHING_TIME_MS_OVERSAMPLE: f32 = 5.0;
/// Minimum frequency magnitude (Hz) treated as an active pitch rather than idle/DC.
const MIN_ACTIVE_FREQ_HZ: f32 = 1.0e-3;
/// Raised-cosine gate ramp duration (seconds) preventing cold-start and `0 Hz` step clicks.
const FREQ_GATE_RAMP_SECS: f32 = 0.0015;
/// Consecutive near-zero frequency samples required before closing an active gate (preserves TZFM).
const ZERO_FREQ_HOLD_SAMPLES: u32 = 16;
const GATE_CLOSED: f32 = 0.0;
const GATE_OPEN: f32 = 1.0;
const HALF_SCALE: f32 = 0.5;
const MIN_RAMP_SAMPLES: f32 = 1.0;

#[inline]
#[must_use]
fn advance_freq_gate(
    env: &mut f32,
    idle_samples: &mut u32,
    freq_hz: f32,
    gate_step: f32,
    force_close: bool,
) -> f32 {
    if !force_close && freq_hz.abs() > MIN_ACTIVE_FREQ_HZ {
        *idle_samples = 0;
        if *env >= GATE_OPEN {
            return GATE_OPEN;
        }
        *env = (*env + gate_step).min(GATE_OPEN);
    } else {
        *idle_samples = idle_samples.saturating_add(1);
        if *env <= GATE_CLOSED {
            return GATE_CLOSED;
        }
        if !force_close && *idle_samples < ZERO_FREQ_HOLD_SAMPLES {
            if *env >= GATE_OPEN {
                return GATE_OPEN;
            }
        } else {
            *env = (*env - gate_step).max(GATE_CLOSED);
        }
    }
    HALF_SCALE * (GATE_OPEN - crate::fast_math::cos_exact_f32(core::f32::consts::PI * *env))
}

struct ExtractedParameters {
    freq_vals: AudioBuffer,
    pw_vals: AudioBuffer,
    wave_vals: AudioBuffer,
    force_gate_close: bool,
}

/// A high-quality oscillator node with audio-rate modulation and oversampling.
///
/// Uses `PolyBLEP` anti-aliasing via [`LiteOscillator`] for alias-free
/// sawtooth, square, and triangle waveforms. Supports optional 2× oversampling
/// and per-sample frequency/pulse-width modulation.
#[derive(Debug)]
#[audio_node]
#[node(name = "Oscillator", doc = "docs/modules/oscillator.md", source)]
#[inputs(
    freq(
        Audio,
        Control,
        default = 440.0,
        min = 0.0,
        max = 20000.0,
        unit = "Hz",
        doc = "Frequency (Hz)"
    ),
    pw(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Pulse Width (0-1)"
    ),
    waveform(
        Control,
        default = 0.0,
        min = 0.0,
        max = 3.0,
        labels = ["sine", "saw", "square", "triangle"],
        doc = "Waveform (0=Sine, 1=Saw, 2=Square, 3=Tri)"
    ),
    oversample(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        boolean,
        doc = "Oversampling (0=Off, 1=On)"
    )
)]
#[outputs(out(Audio, required, doc = "Oscillator Output"))]
pub struct OscillatorNode {
    /// Anti-aliased oscillator core (PolyBLEP/PolyBLAMP).
    pub osc: LiteOscillator,
    /// Cached sample rate (0.0 signals first run).
    pub sample_rate: f32,
    /// Last frequency value.
    pub freq: f32,
    /// Last pulse width value.
    pub pw: f32,
    /// Last waveform selector value.
    pub waveform: f32,
    /// Last oversample toggle.
    pub oversample: f32,
    /// Smoother for frequency parameter.
    pub freq_smoother: GraphParameterSmoother,
    /// Smoother for pulse-width parameter.
    pub pw_smoother: GraphParameterSmoother,
    /// Smoother for waveform parameter.
    pub wave_smoother: GraphParameterSmoother,
    /// Upsamplers for input modulation signals.
    pub input_upsamplers: Vec<Upsampler>,
    /// Downsamplers for output channels.
    pub output_downsamplers: Vec<Downsampler>,
    /// Optional producer for visualization ring-buffer.
    pub producer: Option<SendProducer<f32>>,
    /// Raised-cosine gate progress (`0.0..=1.0`) suppressing cold-start and `0 Hz` DC steps.
    pub freq_gate_env: f32,
    /// Consecutive near-zero frequency sample count for TZFM-safe zero-frequency hold.
    pub idle_freq_samples: u32,
    /// Previous block's oversample mode state.
    pub last_oversample_active: bool,
    /// Whether `last_oversample_active` has been initialized by at least one block.
    pub oversample_initialized: bool,
    /// Current progress (`0..=OVERSAMPLE_XFADE_FRAMES`) of an oversample toggle crossfade.
    pub oversample_xfade_pos: u32,
    /// Last pre-downsampler mono sample from the previous block for seamless `1 -> 0` crossfades.
    pub prev_raw_sample: f32,
}

const OVERSAMPLE_XFADE_FRAMES: u32 = 48;

// SAFETY: producer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for OscillatorNode {}

impl Default for OscillatorNode {
    fn default() -> Self {
        Self {
            freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            pw: 0.5,
            waveform: 0.0,
            oversample: 0.0,
            osc: LiteOscillator::default(),
            sample_rate: 0.0,
            freq_smoother: GraphParameterSmoother::new(
                crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            ),
            pw_smoother: GraphParameterSmoother::new(0.5),
            wave_smoother: GraphParameterSmoother::new(0.0),
            input_upsamplers: vec![Upsampler::default(); 2],
            output_downsamplers: vec![Downsampler::default(); 16],
            producer: None,
            freq_gate_env: GATE_CLOSED,
            idle_freq_samples: 0,
            last_oversample_active: false,
            oversample_initialized: false,
            oversample_xfade_pos: OVERSAMPLE_XFADE_FRAMES,
            prev_raw_sample: 0.0,
        }
    }
}

/// Convert the waveform selector float (0=Sine, 1=Saw, 2=Square, 3=Tri)
/// to the [`Waveform`] enum used by [`LiteOscillator`].
#[inline]
const fn waveform_from_selector(selector: f32) -> Waveform {
    match selector as i32 {
        1 => Waveform::Saw,
        2 => Waveform::Square,
        3 => Waveform::Triangle,
        _ => Waveform::Sine,
    }
}

fn fill_smoothed_or_modulated(
    param: crate::graph::param::Param<'_>,
    smoother: &mut GraphParameterSmoother,
    upsampler: &mut Upsampler,
    frames: usize,
    proc_frames: usize,
    out: &mut [f32],
) {
    if param.is_constant() {
        let target = param.base();
        let prev_cur = smoother.current_value;
        smoother.set_target(target);
        smoother.get_smoothed_buffer_from_mod(None, proc_frames, out);
        // Prevent IEEE-754 `f32` one-pole underflow stall near large targets (e.g. 440 Hz).
        if smoother.current_value != target
            && (smoother.current_value - prev_cur).abs() <= f32::EPSILON
            && (smoother.current_value - target).abs() <= 1.0e-2 * target.abs().max(1.0)
        {
            smoother.reset(target);
            let n = proc_frames.min(out.len());
            out[..n].fill(target);
        }
    } else {
        if proc_frames == frames * 2 && frames > 0 {
            for i in 0..frames {
                let (s0, s1) = upsampler.process_sample(param.at(i));
                out[i * 2] = s0;
                out[i * 2 + 1] = s1;
            }
        } else {
            for (i, slot) in out.iter_mut().enumerate().take(proc_frames) {
                *slot = param.at(i.min(frames.saturating_sub(1)));
            }
        }
        if frames > 0 {
            smoother.reset(param.at(frames - 1));
        }
    }
}

impl OscillatorNode {
    /// Creates a new `OscillatorNode` with an optional visualization producer.
    #[must_use]
    pub fn new(producer: Option<Producer<f32>>) -> Self {
        Self {
            producer: producer.map(SendProducer),
            ..Default::default()
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if name == "frequency"
            && let Some(v) = value.as_control()
            && v.is_finite()
        {
            self.freq = v.clamp(0.0, 20_000.0);
        }
    }

    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        self.osc.reset();
        self.sample_rate = 0.0;
        self.freq_smoother.reset(self.freq);
        self.pw_smoother.reset(self.pw);
        self.wave_smoother.reset(self.waveform);
        self.freq_gate_env = GATE_CLOSED;
        self.idle_freq_samples = 0;
        self.last_oversample_active = false;
        self.oversample_initialized = false;
        self.oversample_xfade_pos = OVERSAMPLE_XFADE_FRAMES;
        self.prev_raw_sample = 0.0;
        for us in &mut self.input_upsamplers {
            us.reset();
        }
        for ds in &mut self.output_downsamplers {
            ds.reset();
        }
    }

    /// Generate waveform samples using the anti-aliased [`LiteOscillator`].
    fn generate_waveform(
        &mut self,
        params: &ExtractedParameters,
        output: &mut AudioBuffer,
        sr: f32,
    ) {
        self.osc.set_sample_rate(sr);
        let frames = output.frames();
        let channels = output.channels();
        let out_raw = output.as_raw_mut();
        let f_raw = params.freq_vals.as_raw();
        let pw_raw = params.pw_vals.as_raw();
        let w_raw = params.wave_vals.as_raw();

        let gate_step = GATE_OPEN / (FREQ_GATE_RAMP_SECS * sr).max(MIN_RAMP_SAMPLES);

        for i in 0..frames {
            let freq = f_raw[i];
            let pw = pw_raw[i];
            let waveform = waveform_from_selector(w_raw[i]);
            let gate_gain = advance_freq_gate(
                &mut self.freq_gate_env,
                &mut self.idle_freq_samples,
                freq,
                gate_step,
                params.force_gate_close,
            );
            let sample = self.osc.process_sample_hz_pw(freq, pw, waveform) * gate_gain;
            for ch in 0..channels {
                out_raw[i * channels + ch] = sample;
            }
        }
    }

    fn extract_and_smooth_parameters(
        &mut self,
        inputs: OscillatorNodeInputs,
        frames: usize,
        proc_frames: usize,
        pool: &mut AudioBufferPool,
    ) -> ExtractedParameters {
        let OscillatorNodeInputs {
            freq, pw, waveform, ..
        } = inputs;

        let force_gate_close = freq.is_constant() && freq.base().abs() <= MIN_ACTIVE_FREQ_HZ;
        if self.freq_gate_env <= GATE_CLOSED
            && freq.is_constant()
            && freq.base().abs() > MIN_ACTIVE_FREQ_HZ
        {
            self.freq_smoother.reset(freq.base());
        }

        let mut freq_vals = pool.get_audio_buffer(proc_frames, 1);
        let mut pw_vals = pool.get_audio_buffer(proc_frames, 1);
        let mut wave_vals = pool.get_audio_buffer(proc_frames, 1);

        fill_smoothed_or_modulated(
            freq,
            &mut self.freq_smoother,
            &mut self.input_upsamplers[0],
            frames,
            proc_frames,
            freq_vals.as_raw_mut(),
        );
        fill_smoothed_or_modulated(
            pw,
            &mut self.pw_smoother,
            &mut self.input_upsamplers[1],
            frames,
            proc_frames,
            pw_vals.as_raw_mut(),
        );

        for v in wave_vals.as_raw_mut() {
            *v = waveform.base();
        }

        ExtractedParameters {
            freq_vals,
            pw_vals,
            wave_vals,
            force_gate_close,
        }
    }

    fn push_visualization(&mut self, final_buffer: &AudioBuffer) {
        if let Some(producer) = self.producer.as_mut() {
            let data = final_buffer.as_raw();
            let count = data.len();
            if count > 0
                && let Ok(mut chunk) = producer.0.write_chunk(count)
            {
                let (a, b) = chunk.as_mut_slices();
                if a.len() >= count {
                    a[..count].copy_from_slice(data);
                } else {
                    a.copy_from_slice(&data[..a.len()]);
                    b[..count - a.len()].copy_from_slice(&data[a.len()..]);
                }
                chunk.commit_all();
            }
        }
    }

    fn render_oversampled_block(
        &mut self,
        params: &ExtractedParameters,
        frames: usize,
        proc_frames: usize,
        channels: usize,
        proc_sr: f32,
        pool: &mut AudioBufferPool,
    ) -> AudioBuffer {
        let mut dsp_mono = pool.get_audio_buffer(proc_frames, 1);
        self.generate_waveform(params, &mut dsp_mono, proc_sr);
        let mut down_mono = pool.get_audio_buffer(frames, 1);
        let dsp_raw = dsp_mono.as_raw();
        let down_raw = down_mono.as_raw_mut();
        self.output_downsamplers[0].process_block(dsp_raw, down_raw);

        if self.oversample_xfade_pos < OVERSAMPLE_XFADE_FRAMES {
            for (j, slot) in down_raw.iter_mut().enumerate().take(frames) {
                if self.oversample_xfade_pos >= OVERSAMPLE_XFADE_FRAMES {
                    break;
                }
                let t = (self.oversample_xfade_pos as f32 + GATE_OPEN)
                    / (OVERSAMPLE_XFADE_FRAMES as f32 + GATE_OPEN);
                let w_new = HALF_SCALE
                    * (GATE_OPEN - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
                *slot = (GATE_OPEN - w_new) * dsp_raw[j * 2] + w_new * *slot;
                self.oversample_xfade_pos += 1;
            }
        }
        if proc_frames > 0 {
            self.prev_raw_sample = dsp_raw[proc_frames - 1];
        }
        pool.return_audio_buffer(dsp_mono);

        if channels <= 1 {
            down_mono
        } else {
            let mut down = pool.get_audio_buffer(frames, channels);
            let mono_raw = down_mono.as_raw();
            let out_raw = down.as_raw_mut();
            for (i, &s) in mono_raw.iter().enumerate().take(frames) {
                for ch in 0..channels {
                    out_raw[i * channels + ch] = s;
                }
            }
            pool.return_audio_buffer(down_mono);
            down
        }
    }

    fn blend_direct_oversample_off(&mut self, dsp_buffer: &mut AudioBuffer, frames: usize) {
        let channels = dsp_buffer.channels().max(1);
        let out_raw = dsp_buffer.as_raw_mut();
        if self.oversample_xfade_pos < OVERSAMPLE_XFADE_FRAMES {
            for j in 0..frames {
                if self.oversample_xfade_pos >= OVERSAMPLE_XFADE_FRAMES {
                    break;
                }
                let cur_1x = out_raw[j * channels];
                let next_mid = if j + 1 < frames {
                    HALF_SCALE * (cur_1x + out_raw[(j + 1) * channels])
                } else {
                    2.0 * cur_1x - self.prev_raw_sample
                };
                self.prev_raw_sample = cur_1x;
                let pair_in = [cur_1x, next_mid];
                let mut ds_out = [cur_1x];
                self.output_downsamplers[0].process_block(&pair_in, &mut ds_out);

                let t = (self.oversample_xfade_pos as f32 + GATE_OPEN)
                    / (OVERSAMPLE_XFADE_FRAMES as f32 + GATE_OPEN);
                let w_new = HALF_SCALE
                    * (GATE_OPEN - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
                let blended = (GATE_OPEN - w_new) * ds_out[0] + w_new * cur_1x;
                for ch in 0..channels {
                    out_raw[j * channels + ch] = blended;
                }
                self.oversample_xfade_pos += 1;
                if self.oversample_xfade_pos >= OVERSAMPLE_XFADE_FRAMES {
                    self.output_downsamplers[0].reset();
                }
            }
        }
        if frames > 0 {
            self.prev_raw_sample = out_raw[(frames - 1) * channels];
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: OscillatorNodeInputs,
        outputs: &mut OscillatorNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let oversample = inputs.oversample.base() > HALF_SCALE;
        if !self.oversample_initialized {
            self.oversample_initialized = true;
            self.last_oversample_active = oversample;
            self.oversample_xfade_pos = OVERSAMPLE_XFADE_FRAMES;
        } else if oversample != self.last_oversample_active {
            self.last_oversample_active = oversample;
            self.oversample_xfade_pos = 0;
            if oversample {
                self.output_downsamplers[0].reset();
                for us in &mut self.input_upsamplers {
                    us.reset();
                }
            }
        }

        let proc_frames = if oversample { frames * 2 } else { frames };
        let base_sr = crate::fast_math::sample_rate_f32(context.sample_rate);
        let proc_sr = if oversample { base_sr * 2.0 } else { base_sr };

        let smoothing_time = if oversample {
            SMOOTHING_TIME_MS_OVERSAMPLE
        } else {
            SMOOTHING_TIME_MS_NORMAL
        };
        self.freq_smoother
            .set_smoothing_time_ms(smoothing_time, proc_sr);
        self.pw_smoother
            .set_smoothing_time_ms(smoothing_time, proc_sr);

        if self.input_upsamplers.len() < 2 {
            self.input_upsamplers.resize(2, Upsampler::default());
        }
        if self.output_downsamplers.len() < channels.max(1) {
            self.output_downsamplers
                .resize(channels.max(1), Downsampler::default());
        }

        let is_first_run = self.sample_rate == 0.0;
        self.sample_rate = proc_sr;
        if is_first_run {
            self.freq_smoother.reset(inputs.freq.base());
            self.pw_smoother.reset(inputs.pw.base());
            self.wave_smoother.reset(inputs.waveform.base());
        }

        let params = self.extract_and_smooth_parameters(inputs, frames, proc_frames, pool);

        let final_buffer = if oversample {
            self.render_oversampled_block(&params, frames, proc_frames, channels, proc_sr, pool)
        } else {
            let mut dsp_buffer = pool.get_audio_buffer(proc_frames, channels);
            self.generate_waveform(&params, &mut dsp_buffer, proc_sr);
            self.blend_direct_oversample_off(&mut dsp_buffer, frames);
            dsp_buffer
        };

        self.push_visualization(&final_buffer);
        outputs.set_out(final_buffer, pool);

        pool.return_audio_buffer(params.freq_vals);
        pool.return_audio_buffer(params.pw_vals);
        pool.return_audio_buffer(params.wave_vals);
    }
}

#[cfg(test)]
mod tests {
    use rtrb::RingBuffer;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_oscillator_producer_receives_data() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let (producer, mut consumer) = RingBuffer::new(128);
        let mut node = OscillatorNode::new(Some(producer));
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            sample_rate: 44100.0,
            channels: 1,
            ..Default::default()
        };

        let inputs = DataBatch::default();
        let frames = 128;

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

        assert_eq!(outputs.len(), 1);
        if let DataValue::Audio(out_buf) = &outputs[0] {
            assert_eq!(out_buf.frames(), frames);

            let chunk = consumer
                .read_chunk(frames)
                .expect("Failed to read visualization chunk from consumer");
            let (a, b) = chunk.as_slices();
            let mut vis_buffer = Vec::new();
            vis_buffer.extend_from_slice(a);
            vis_buffer.extend_from_slice(b);
            assert_eq!(vis_buffer.len(), frames);

            let output_raw = out_buf.as_raw();
            assert_eq!(vis_buffer, output_raw);
            chunk.commit_all();
        } else {
            panic!("Expected audio output");
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    /// Verify that the `PolyBLEP` oscillator produces less aliasing energy
    /// above Nyquist/2 compared to a naive waveform generator.
    ///
    /// We generate a high-frequency saw wave (5kHz at 44.1kHz) and measure
    /// the energy above Nyquist/2 (~11kHz). The anti-aliased version should
    /// have substantially less energy in the upper frequency band.
    #[test]
    fn test_polyblep_reduces_aliasing_energy() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate: f32 = 44100.0;
        let freq: f32 = 5000.0;
        let num_frames = 1024;
        let phase_inc = freq / sample_rate;

        // Generate anti-aliased saw via LiteOscillator
        let mut osc = LiteOscillator::default();
        let mut antialiased = Vec::with_capacity(num_frames);
        for _ in 0..num_frames {
            antialiased.push(osc.process_sample(phase_inc, Waveform::Saw));
        }

        // Generate naive saw for comparison
        let mut naive = Vec::with_capacity(num_frames);
        let mut phase: f32 = 0.0;
        for _ in 0..num_frames {
            naive.push(phase * 2.0 - 1.0);
            phase += phase_inc;
            phase -= phase.floor();
        }

        // Measure energy in the upper half of the spectrum (above Nyquist/2)
        // using a simple DFT over the bins above N/4
        let n = num_frames;
        let upper_start = n / 4; // Nyquist/2

        let energy_upper = |signal: &[f32]| -> f64 {
            let mut total = 0.0f64;
            for k in upper_start..n / 2 {
                let mut re = 0.0f64;
                let mut im = 0.0f64;
                for (i, &s) in signal.iter().enumerate() {
                    let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
                    re += s as f64 * angle.cos();
                    im += s as f64 * angle.sin();
                }
                total += re * re + im * im;
            }
            total
        };

        let naive_energy = energy_upper(&naive);
        let antialiased_energy = energy_upper(&antialiased);

        // The anti-aliased version should have at least 6dB (4x power) less
        // energy in the upper spectral region
        assert!(
            antialiased_energy < naive_energy * 0.25,
            "PolyBLEP aliasing energy ({antialiased_energy:.2}) should be < 25% of naive ({naive_energy:.2})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_waveform_selector_mapping() {
        assert!(matches!(waveform_from_selector(0.0), Waveform::Sine));
        assert!(matches!(waveform_from_selector(1.0), Waveform::Saw));
        assert!(matches!(waveform_from_selector(2.0), Waveform::Square));
        assert!(matches!(waveform_from_selector(3.0), Waveform::Triangle));
        // Out-of-range defaults to Sine
        assert!(matches!(waveform_from_selector(-1.0), Waveform::Sine));
        assert!(matches!(waveform_from_selector(99.0), Waveform::Sine));
    }

    #[test]
    fn test_oscillator_sine_output_bounded() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = OscillatorNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            sample_rate: 44100.0,
            channels: 1,
            ..Default::default()
        };

        // Default is 440Hz sine
        let frames = 512;
        let inputs = DataBatch::default();
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

        let DataValue::Audio(out_buf) = &outputs[0] else {
            panic!("Expected audio output")
        };

        let raw = out_buf.as_raw();
        let max_abs = raw.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            max_abs <= 1.01,
            "Sine oscillator output should be bounded [-1,1], got max abs {max_abs}"
        );
        assert!(
            max_abs > 0.5,
            "440Hz sine should have significant amplitude, got max abs {max_abs}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_oscillator_default_frequency_produces_440hz() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = OscillatorNode::default();
        let mut pool = AudioBufferPool::new();
        let sample_rate = 44100.0;
        let context = ProcessContext {
            sample_rate,
            channels: 1,
            ..Default::default()
        };

        // Generate enough frames to contain at least a few cycles of 440Hz
        // One period = 44100/440 ≈ 100.2 samples
        let frames = 512;
        let inputs = DataBatch::default();
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

        let DataValue::Audio(out_buf) = &outputs[0] else {
            panic!("Expected audio output")
        };

        let raw = out_buf.as_raw();

        // Count zero crossings to estimate frequency
        let mut crossings = 0u32;
        for w in raw.windows(2) {
            if (w[0] >= 0.0 && w[1] < 0.0) || (w[0] < 0.0 && w[1] >= 0.0) {
                crossings += 1;
            }
        }

        // Each cycle of a sine has 2 zero crossings
        // Expected: 512 / (44100/440) ≈ 5.1 cycles → ~10 crossings
        let expected_cycles = (frames as f64) / (sample_rate / 440.0);
        let expected_crossings = (expected_cycles * 2.0) as u32;

        assert!(
            crossings >= expected_crossings.saturating_sub(2)
                && crossings <= expected_crossings + 2,
            "Expected ~{expected_crossings} zero crossings for 440Hz, got {crossings}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    /// Helper: compute DFT magnitude at a given bin index.
    fn dft_magnitude(signal: &[f32], bin: usize) -> f64 {
        let n = signal.len();
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, &s) in signal.iter().enumerate() {
            let angle = -2.0 * core::f64::consts::PI * (bin as f64) * (i as f64) / (n as f64);
            re += s as f64 * angle.cos();
            im += s as f64 * angle.sin();
        }
        re.hypot(im)
    }

    #[test]
    fn test_sine_fundamental_is_dominant_in_spectrum() {
        // The 440Hz fundamental bin should have the highest spectral magnitude.
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut osc = LiteOscillator::default();
        let sample_rate: f32 = 44100.0;
        let freq: f32 = 440.0;
        let phase_inc = freq / sample_rate;
        let n = 1024;

        let mut samples = Vec::with_capacity(n);
        for _ in 0..n {
            samples.push(osc.process_sample(phase_inc, Waveform::Sine));
        }

        let fund_bin = (n as f64 * freq as f64 / sample_rate as f64).round() as usize;
        let fund_mag = dft_magnitude(&samples, fund_bin);

        // Check that the fundamental is the strongest bin
        let mut max_other_mag = 0.0f64;
        for bin in 1..n / 2 {
            if bin == fund_bin {
                continue;
            }
            let mag = dft_magnitude(&samples, bin);
            if mag > max_other_mag {
                max_other_mag = mag;
            }
        }

        assert!(
            fund_mag > max_other_mag,
            "Sine fundamental magnitude ({fund_mag:.2}) should exceed any \
             other bin ({max_other_mag:.2})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_different_waveforms_produce_different_spectra() {
        // Different waveforms should produce measurably different output
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate: f32 = 44100.0;
        let freq: f32 = 440.0;
        let phase_inc = freq / sample_rate;
        let n = 512;

        let waveforms = [
            Waveform::Sine,
            Waveform::Saw,
            Waveform::Square,
            Waveform::Triangle,
        ];
        let mut outputs = Vec::new();

        for wf in waveforms {
            let mut osc = LiteOscillator::default();
            let mut samples = Vec::with_capacity(n);
            for _ in 0..n {
                samples.push(osc.process_sample(phase_inc, wf));
            }
            outputs.push(samples);
        }

        // Pairwise comparison: all waveform pairs should differ
        for i in 0..4 {
            for j in (i + 1)..4 {
                let diff_energy: f64 = outputs[i]
                    .iter()
                    .zip(outputs[j].iter())
                    .map(|(&a, &b)| ((a - b) as f64).powi(2))
                    .sum();
                assert!(
                    diff_energy > 0.01,
                    "Waveforms {:?} and {:?} should produce different output, \
                     diff_energy={diff_energy:.6}",
                    waveforms[i],
                    waveforms[j]
                );
            }
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_oscillator_near_nyquist_stability() {
        // An oscillator running near Nyquist should still produce finite,
        // bounded output (no NaN or explosions).
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate: f32 = 44100.0;
        let freq: f32 = 20000.0; // Very high, close to Nyquist
        let phase_inc = freq / sample_rate;
        let n = 256;

        for wf in [
            Waveform::Sine,
            Waveform::Saw,
            Waveform::Square,
            Waveform::Triangle,
        ] {
            let mut osc = LiteOscillator::default();
            for frame in 0..n {
                let s = osc.process_sample(phase_inc, wf);
                assert!(
                    s.is_finite(),
                    "{wf:?} near Nyquist: sample {frame} is not finite: {s}"
                );
                assert!(
                    s.abs() <= 1.1,
                    "{wf:?} near Nyquist: sample {frame} exceeds bounds: {s}"
                );
            }
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_oscillator_audio_rate_freq_input_does_not_double_with_and_without_oversampling() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate = 44100.0;
        let target_freq = 440.0f32;
        let frames = 1024;
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            sample_rate,
            channels: 1,
            ..Default::default()
        };

        for oversample in [0.0f32, 1.0f32] {
            let mut node = OscillatorNode::default();
            // Run a warmup block when oversampling so downsampler filter state settles, then measure.
            for pass in 0..2 {
                let mut freq_buf = pool.get_audio_buffer(frames, 1);
                freq_buf.as_raw_mut().fill(target_freq);
                let inputs = DataBatch::new(alloc::vec![
                    DataValue::Audio(freq_buf),
                    DataValue::Control(0.5),
                    DataValue::Control(0.0), // Sine
                    DataValue::Control(oversample),
                ]);
                let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
                if pass == 1 {
                    let DataValue::Audio(out_buf) = &outputs[0] else {
                        panic!("Expected audio output");
                    };
                    let raw = out_buf.as_raw();
                    let bin_440 =
                        (frames as f64 * f64::from(target_freq) / sample_rate).round() as usize;
                    let bin_880 = (frames as f64 * f64::from(target_freq * 2.0) / sample_rate)
                        .round() as usize;
                    let mag_440 = dft_magnitude(raw, bin_440);
                    let mag_880 = dft_magnitude(raw, bin_880);
                    assert!(
                        mag_440 > (frames as f64) * 0.25 && mag_440 > mag_880 * 20.0,
                        "Audio-rate 440Hz freq input (oversample={oversample}) must produce 440Hz (mag={mag_440:.2}), not 880Hz (mag={mag_880:.2})"
                    );
                }
                outputs.return_to_pool(&mut pool);
            }
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[cfg(feature = "all_modules")]
    #[test]
    fn test_note_to_freq_zero_to_c4_triangle_zero_dc_and_click_free_activation() {
        use crate::{
            events::{MidiEvent, TimedMidiEvent},
            modules::midi_utilities::NoteToFrequencyNode,
        };

        const SR: f64 = 44_100.0;
        const BLOCK_FRAMES: usize = 256;
        const MIDI_C4: u8 = 60;
        const MAX_ALLOWED_STEP: f32 = 0.05;
        const MIN_SUSTAIN_PEAK: f32 = 0.9;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            sample_rate: SR,
            channels: 1,
            ..Default::default()
        };

        let mut note_to_freq = NoteToFrequencyNode::default();
        let mut osc = OscillatorNode::default();

        // Phase 1: Idle NoteToFreq (gate == 0.0 -> 0.0 Hz gated pitch CV into Triangle Oscillator).
        let idle_cv =
            note_to_freq.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &context);
        let pitch_hz = idle_cv
            .get(0)
            .and_then(DataValue::as_control)
            .unwrap_or(0.0);
        let gate = idle_cv
            .get(1)
            .and_then(DataValue::as_control)
            .unwrap_or(0.0);
        let idle_freq = pitch_hz * gate;
        assert_eq!(idle_freq, 0.0);
        idle_cv.return_to_pool(&mut pool);

        let mut prev_sample = 0.0_f32;
        for _ in 0..2 {
            let inputs = DataBatch::new(alloc::vec![
                DataValue::Control(idle_freq),
                DataValue::Control(0.5),
                DataValue::Control(3.0), // Triangle
                DataValue::Control(0.0),
            ]);
            let out = osc.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &context);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected audio output");
            };
            let max_dc = buf.as_raw().iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
            assert_eq!(
                max_dc, 0.0,
                "Triangle oscillator at 0.0 Hz must emit 0.0 DC, got {max_dc}"
            );
            prev_sample = buf.as_raw().last().copied().unwrap_or(0.0);
            out.return_to_pool(&mut pool);
        }

        // Phase 2: Trigger MIDI NoteOn C4 (261.63 Hz) on NoteToFreq and verify click-free activation.
        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: MIDI_C4,
                velocity: 0.8,
            },
        });
        let active_cv = note_to_freq.process_buffer(
            DataBatch::new(alloc::vec![DataValue::Midi(midi_buf)]),
            BLOCK_FRAMES,
            &mut pool,
            &context,
        );
        let active_freq = active_cv
            .get(0)
            .and_then(DataValue::as_control)
            .unwrap_or(0.0)
            * active_cv
                .get(1)
                .and_then(DataValue::as_control)
                .unwrap_or(0.0);
        assert!((active_freq - 261.625_58).abs() < 0.05);
        active_cv.return_to_pool(&mut pool);

        let mut max_step = 0.0_f32;
        let mut sustain_peak = 0.0_f32;
        for block in 0..2 {
            let inputs = DataBatch::new(alloc::vec![
                DataValue::Control(active_freq),
                DataValue::Control(0.5),
                DataValue::Control(3.0), // Triangle
                DataValue::Control(0.0),
            ]);
            let out = osc.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &context);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected audio output");
            };
            for &s in buf.as_raw() {
                max_step = max_step.max((s - prev_sample).abs());
                if block == 1 {
                    sustain_peak = sustain_peak.max(s.abs());
                }
                prev_sample = s;
            }
            out.return_to_pool(&mut pool);
        }

        assert!(
            max_step < MAX_ALLOWED_STEP,
            "0.0 Hz -> 261.63 Hz Triangle activation exceeded max step: {max_step:.5} >= {MAX_ALLOWED_STEP}"
        );
        assert!(
            sustain_peak > MIN_SUSTAIN_PEAK,
            "Triangle oscillator failed to reach full sustain amplitude: {sustain_peak:.4}"
        );

        // Phase 3: Cold-start Triangle oscillator (e.g. emerging from PDC delay line) must also ramp smoothly from 0.0.
        let mut cold_osc = OscillatorNode::default();
        let cold_out = cold_osc.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Control(active_freq),
                DataValue::Control(0.5),
                DataValue::Control(3.0),
                DataValue::Control(0.0),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &context,
        );
        let Some(DataValue::Audio(cold_buf)) = cold_out.get(0) else {
            panic!("Expected audio output");
        };
        let mut cold_prev = 0.0_f32;
        let mut cold_max_step = 0.0_f32;
        for &s in cold_buf.as_raw() {
            cold_max_step = cold_max_step.max((s - cold_prev).abs());
            cold_prev = s;
        }
        assert!(
            cold_max_step < MAX_ALLOWED_STEP,
            "Cold-start Triangle oscillator step from 0.0 exceeded max step: {cold_max_step:.5} >= {MAX_ALLOWED_STEP}"
        );
        cold_out.return_to_pool(&mut pool);

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
