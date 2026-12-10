use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::{
    buffer_pool::AudioBufferPool,
    data_model::Waveform,
    dsp::oscillator::LiteOscillator,
    fast_math::FastMathExt,
    graph::{AudioBuffer, GraphParameterSmoother, ProcessContext, SendProducer},
    resample::{Downsampler, Upsampler},
};

const SMOOTHING_TIME_MS_NORMAL: f32 = 5.0;
const SMOOTHING_TIME_MS_OVERSAMPLE: f32 = 5.0;
/// Minimum frequency magnitude (Hz) treated as an active pitch rather than idle/DC.
const MIN_ACTIVE_FREQ_HZ: f32 = 1.0e-3;
/// Minimum oscillator frequency clamp (Hz).
const MIN_OSC_FREQ_HZ: f32 = 0.0;
/// Maximum oscillator frequency clamp (Hz).
const MAX_OSC_FREQ_HZ: f32 = 20_000.0;
/// Default bipolar FM input value (unmodulated).
const DEFAULT_FM_VALUE: f32 = 0.0;
/// Default exponential FM modulation depth in octaves (`1 V/Oct`).
const DEFAULT_FM_DEPTH_OCT: f32 = 1.0;
/// Minimum FM depth clamp in octaves.
const MIN_FM_DEPTH_OCT: f32 = 0.0;
/// Maximum FM depth clamp in octaves.
const MAX_FM_DEPTH_OCT: f32 = 4.0;
/// Safety exponent clamp (octaves) preventing `fast_exp2` overflow under stacked modulation.
const MAX_FM_EXPONENT_OCT: f32 = 12.0;
/// Pre-multiply clamp on raw FM input samples preventing `Inf * 0.0 = NaN` when `fm_depth == 0.0`.
const MAX_FM_INPUT_MAG: f32 = 128.0;
/// Maximum absolute sample magnitude identifying a bipolar audio/LFO modulation buffer on `freq`
/// (covering oversampled square/saw Gibbs ringing and hot `+12 dBFS` modulators) while staying
/// well below audible raw-Hz audio-rate pitch CV (e.g. `C0 = 16.35 Hz`, `A4 = 440.0 Hz`).
const BIPOLAR_AUDIO_MOD_CEILING: f32 = 4.0;
/// Threshold below which constant FM modulation is skipped on the hot path.
const FM_ACTIVE_EPSILON: f32 = 1.0e-6;

#[inline]
#[must_use]
const fn sanitize_clamped(val: f32, min: f32, max: f32, nan_fallback: f32) -> f32 {
    if val.is_nan() {
        nan_fallback
    } else {
        val.clamp(min, max)
    }
}
/// Raised-cosine gate ramp duration (seconds) preventing cold-start and `0 Hz` step clicks.
const FREQ_GATE_RAMP_SECS: f32 = 0.0015;
/// Consecutive near-zero frequency samples required before closing an active gate (preserves TZFM).
const ZERO_FREQ_HOLD_SAMPLES: u32 = 16;
const GATE_CLOSED: f32 = 0.0;
const GATE_OPEN: f32 = 1.0;
const HALF_SCALE: f32 = 0.5;
const MIN_RAMP_SAMPLES: f32 = 1.0;
const OVERSAMPLE_XFADE_FRAMES: u32 = 48;
/// Preallocated 2× upsampler slots: `[freq, pw, fm, fm_depth, direct_freq_mod]`.
const OSC_INPUT_UPSAMPLER_COUNT: usize = 5;
const UPSAMPLER_IDX_FREQ: usize = 0;
const UPSAMPLER_IDX_PW: usize = 1;
const UPSAMPLER_IDX_FM: usize = 2;
const UPSAMPLER_IDX_FM_DEPTH: usize = 3;
const UPSAMPLER_IDX_DIRECT_FM: usize = 4;
const OSC_OUTPUT_DOWNSAMPLER_COUNT: usize = 16;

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

/// Returns `true` when `freq` carries a bipolar audio/LFO modulation buffer (`|s| <= 4.0`)
/// rather than a constant `Control` Hz value or raw-Hz audio-rate pitch CV (e.g. `440.0 Hz`).
///
/// An all-zero `Audio` buffer (e.g. an LFO with `depth = 0.0` or block 0 of a self-feedback wire)
/// is also treated as zero-offset modulation around `self.freq` rather than silencing the carrier;
/// gated silence (`0.0 Hz`) uses `DataValue::Control(0.0)` (`is_constant() == true`).
#[inline]
#[must_use]
fn is_normalized_bipolar_audio_mod(freq: crate::graph::param::Param<'_>, frames: usize) -> bool {
    if freq.is_constant() || freq.is_modulated() || frames == 0 {
        return false;
    }
    for i in 0..frames {
        let s = freq.at(i);
        if s.is_finite() && s.abs() > BIPOLAR_AUDIO_MOD_CEILING {
            return false;
        }
    }
    true
}

struct ExtractedParameters {
    freq_vals: AudioBuffer,
    pw_vals: AudioBuffer,
    waveform: Waveform,
    force_gate_close: bool,
}

/// A high-quality oscillator node with audio-rate modulation and oversampling.
///
/// Uses `PolyBLEP` anti-aliasing via [`LiteOscillator`] for alias-free
/// sawtooth, square, and triangle waveforms. Supports optional 2× oversampling,
/// per-sample pulse-width modulation, dedicated 1 V/Oct exponential `fm` / `fm_depth`
/// inputs, and direct bipolar audio/LFO modulation patched straight into `freq`.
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
        doc = "Frequency (Hz) or direct bipolar audio/LFO modulation (-1..1)"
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
    ),
    fm(
        Audio,
        Control,
        default = 0.0,
        min = -1.0,
        max = 1.0,
        doc = "Frequency Modulation (bipolar -1..1 audio or LFO)"
    ),
    fm_depth(
        Control,
        Audio,
        default = 1.0,
        min = 0.0,
        max = 4.0,
        unit = "oct",
        doc = "FM Depth (octaves, 1V/Oct exponential)"
    )
)]
#[outputs(out(Audio, required, doc = "Oscillator Output"))]
pub struct OscillatorNode {
    /// Anti-aliased oscillator core (PolyBLEP/PolyBLAMP).
    pub osc: LiteOscillator,
    /// Cached sample rate (0.0 signals first run).
    pub sample_rate: f32,
    /// Last frequency value (Hz).
    pub freq: f32,
    /// Last pulse width value.
    pub pw: f32,
    /// Last waveform selector value.
    pub waveform: f32,
    /// Last oversample toggle.
    pub oversample: f32,
    /// Base bipolar frequency modulation value.
    pub fm: f32,
    /// Exponential FM depth in octaves (`1 V/Oct`).
    pub fm_depth: f32,
    /// Smoother for frequency parameter.
    pub freq_smoother: GraphParameterSmoother,
    /// Smoother for pulse-width parameter.
    pub pw_smoother: GraphParameterSmoother,
    /// Smoother for waveform parameter.
    pub wave_smoother: GraphParameterSmoother,
    /// Smoother for constant FM modulation input.
    pub fm_smoother: GraphParameterSmoother,
    /// Smoother for FM depth parameter.
    pub fm_depth_smoother: GraphParameterSmoother,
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

// SAFETY: producer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for OscillatorNode {}

impl Default for OscillatorNode {
    fn default() -> Self {
        Self {
            freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            pw: 0.5,
            waveform: 0.0,
            oversample: 0.0,
            fm: DEFAULT_FM_VALUE,
            fm_depth: DEFAULT_FM_DEPTH_OCT,
            osc: LiteOscillator::default(),
            sample_rate: 0.0,
            freq_smoother: GraphParameterSmoother::new(
                crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            ),
            pw_smoother: GraphParameterSmoother::new(0.5),
            wave_smoother: GraphParameterSmoother::new(0.0),
            fm_smoother: GraphParameterSmoother::new(DEFAULT_FM_VALUE),
            fm_depth_smoother: GraphParameterSmoother::new(DEFAULT_FM_DEPTH_OCT),
            input_upsamplers: alloc::vec![Upsampler::default(); OSC_INPUT_UPSAMPLER_COUNT],
            output_downsamplers: alloc::vec![Downsampler::default(); OSC_OUTPUT_DOWNSAMPLER_COUNT],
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

fn fill_constant_smoothed(
    target: f32,
    smoother: &mut GraphParameterSmoother,
    proc_frames: usize,
    out: &mut [f32],
) {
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
}

fn fill_varying_samples(
    param: crate::graph::param::Param<'_>,
    upsampler: &mut Upsampler,
    frames: usize,
    proc_frames: usize,
    out: &mut [f32],
) {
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
        fill_constant_smoothed(param.base(), smoother, proc_frames, out);
    } else {
        fill_varying_samples(param, upsampler, frames, proc_frames, out);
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
            self.freq = v.clamp(MIN_OSC_FREQ_HZ, MAX_OSC_FREQ_HZ);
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
        self.fm_smoother.reset(self.fm);
        self.fm_depth_smoother.reset(self.fm_depth);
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
        let waveform = params.waveform;

        let gate_step = GATE_OPEN / (FREQ_GATE_RAMP_SECS * sr).max(MIN_RAMP_SAMPLES);

        for i in 0..frames {
            let raw_freq = f_raw[i];
            let freq = if raw_freq.is_finite() { raw_freq } else { 0.0 };
            let pw = pw_raw[i];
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
            freq,
            pw,
            waveform,
            fm,
            fm_depth,
            ..
        } = inputs;

        let direct_freq_mod = is_normalized_bipolar_audio_mod(freq, frames);
        let base_freq_hz = if self.freq.is_finite() {
            self.freq.clamp(MIN_OSC_FREQ_HZ, MAX_OSC_FREQ_HZ)
        } else {
            MIN_OSC_FREQ_HZ
        };

        let force_gate_close = if direct_freq_mod {
            base_freq_hz <= MIN_ACTIVE_FREQ_HZ
        } else {
            freq.is_constant() && freq.base().abs() <= MIN_ACTIVE_FREQ_HZ
        };
        if self.freq_gate_env <= GATE_CLOSED {
            if direct_freq_mod && base_freq_hz > MIN_ACTIVE_FREQ_HZ {
                self.freq_smoother.reset(base_freq_hz);
            } else if freq.is_constant() && freq.base().abs() > MIN_ACTIVE_FREQ_HZ {
                self.freq_smoother.reset(freq.base());
            }
        }

        let mut freq_vals = pool.get_audio_buffer(proc_frames, 1);
        let mut pw_vals = pool.get_audio_buffer(proc_frames, 1);

        if direct_freq_mod {
            fill_constant_smoothed(
                base_freq_hz,
                &mut self.freq_smoother,
                proc_frames,
                freq_vals.as_raw_mut(),
            );
        } else {
            fill_smoothed_or_modulated(
                freq,
                &mut self.freq_smoother,
                &mut self.input_upsamplers[UPSAMPLER_IDX_FREQ],
                frames,
                proc_frames,
                freq_vals.as_raw_mut(),
            );
        }

        let has_dedicated_fm = !fm.is_constant()
            || fm.base().abs() > FM_ACTIVE_EPSILON
            || self.fm_smoother.current_value.abs() > FM_ACTIVE_EPSILON;
        if direct_freq_mod || has_dedicated_fm {
            let mut depth_vals = pool.get_audio_buffer(proc_frames, 1);
            fill_smoothed_or_modulated(
                fm_depth,
                &mut self.fm_depth_smoother,
                &mut self.input_upsamplers[UPSAMPLER_IDX_FM_DEPTH],
                frames,
                proc_frames,
                depth_vals.as_raw_mut(),
            );
            let mut fm_vals = pool.get_audio_buffer(proc_frames, 1);
            if has_dedicated_fm {
                fill_smoothed_or_modulated(
                    fm,
                    &mut self.fm_smoother,
                    &mut self.input_upsamplers[UPSAMPLER_IDX_FM],
                    frames,
                    proc_frames,
                    fm_vals.as_raw_mut(),
                );
                if direct_freq_mod {
                    let mut direct_vals = pool.get_audio_buffer(proc_frames, 1);
                    fill_varying_samples(
                        freq,
                        &mut self.input_upsamplers[UPSAMPLER_IDX_DIRECT_FM],
                        frames,
                        proc_frames,
                        direct_vals.as_raw_mut(),
                    );
                    let fm_raw = fm_vals.as_raw_mut();
                    let direct_raw = direct_vals.as_raw();
                    for i in 0..proc_frames {
                        let a = sanitize_clamped(
                            fm_raw[i],
                            -MAX_FM_INPUT_MAG,
                            MAX_FM_INPUT_MAG,
                            DEFAULT_FM_VALUE,
                        );
                        let b = sanitize_clamped(
                            direct_raw[i],
                            -MAX_FM_INPUT_MAG,
                            MAX_FM_INPUT_MAG,
                            DEFAULT_FM_VALUE,
                        );
                        fm_raw[i] = a + b;
                    }
                    pool.return_audio_buffer(direct_vals);
                }
            } else {
                // Fast path for direct `Osc/LFO -> freq` without dedicated `fm`: avoids an extra
                // pooled scratch buffer, zero-fill pass, and elementwise addition pass per block.
                fill_varying_samples(
                    freq,
                    &mut self.input_upsamplers[UPSAMPLER_IDX_DIRECT_FM],
                    frames,
                    proc_frames,
                    fm_vals.as_raw_mut(),
                );
            }
            let f_raw = freq_vals.as_raw_mut();
            let fm_raw = fm_vals.as_raw();
            let d_raw = depth_vals.as_raw();
            for i in 0..proc_frames {
                let base_f =
                    sanitize_clamped(f_raw[i], MIN_OSC_FREQ_HZ, MAX_OSC_FREQ_HZ, base_freq_hz);
                let depth_oct = sanitize_clamped(
                    d_raw[i],
                    MIN_FM_DEPTH_OCT,
                    MAX_FM_DEPTH_OCT,
                    DEFAULT_FM_DEPTH_OCT,
                );
                let fm_sample = sanitize_clamped(
                    fm_raw[i],
                    -MAX_FM_INPUT_MAG,
                    MAX_FM_INPUT_MAG,
                    DEFAULT_FM_VALUE,
                );
                let oct_offset =
                    (fm_sample * depth_oct).clamp(-MAX_FM_EXPONENT_OCT, MAX_FM_EXPONENT_OCT);
                let modulated = if oct_offset == 0.0 {
                    base_f
                } else {
                    base_f * oct_offset.fast_exp2()
                };
                f_raw[i] = sanitize_clamped(modulated, MIN_OSC_FREQ_HZ, MAX_OSC_FREQ_HZ, base_f);
            }
            pool.return_audio_buffer(fm_vals);
            pool.return_audio_buffer(depth_vals);
        }

        fill_smoothed_or_modulated(
            pw,
            &mut self.pw_smoother,
            &mut self.input_upsamplers[UPSAMPLER_IDX_PW],
            frames,
            proc_frames,
            pw_vals.as_raw_mut(),
        );

        ExtractedParameters {
            freq_vals,
            pw_vals,
            waveform: waveform_from_selector(waveform.base()),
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
        self.fm_smoother
            .set_smoothing_time_ms(smoothing_time, proc_sr);
        self.fm_depth_smoother
            .set_smoothing_time_ms(smoothing_time, proc_sr);

        if self.input_upsamplers.len() < OSC_INPUT_UPSAMPLER_COUNT {
            self.input_upsamplers
                .resize(OSC_INPUT_UPSAMPLER_COUNT, Upsampler::default());
        }
        if self.output_downsamplers.len() < channels.max(1) {
            self.output_downsamplers
                .resize(channels.max(1), Downsampler::default());
        }

        let is_first_run = self.sample_rate == 0.0;
        self.sample_rate = proc_sr;
        if is_first_run {
            let init_freq = if is_normalized_bipolar_audio_mod(inputs.freq, frames) {
                self.freq
            } else {
                inputs.freq.base()
            };
            self.freq_smoother.reset(init_freq);
            self.pw_smoother.reset(inputs.pw.base());
            self.wave_smoother.reset(inputs.waveform.base());
            self.fm_smoother.reset(inputs.fm.base());
            self.fm_depth_smoother.reset(inputs.fm_depth.base());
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
    }
}

#[cfg(test)]
mod feedback_tests;
#[cfg(test)]
mod tests;
