use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::ext::{FastMathExt, MissingFloatExt},
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// Minimum delay time in seconds.
const MIN_TIME_SECONDS: f32 = 0.01;
/// Maximum delay time in seconds.
const MAX_TIME_SECONDS: f32 = 2.0;
/// Default delay time in seconds.
const DEFAULT_TIME_SECONDS: f32 = 0.3;
/// Pitch shift range in semitones (symmetric).
const MAX_PITCH_SEMITONES: f32 = 12.0;
/// Minimum grain size in seconds.
const MIN_GRAIN_SECONDS: f32 = 0.01;
/// Maximum grain size in seconds.
const MAX_GRAIN_SECONDS: f32 = 0.1;
/// Default grain size in seconds.
const DEFAULT_GRAIN_SECONDS: f32 = 0.05;
/// Default dry/wet mix.
const DEFAULT_MIX: f32 = 0.5;
/// Largest `|pitch_ratio - 1|` reachable within `±MAX_PITCH_SEMITONES` (an octave up).
const MAX_PITCH_RATIO_EXCURSION: f32 = 1.0;
/// Extra samples reserved past the longest read for interpolation.
const BUFFER_MARGIN_SAMPLES: usize = 4;
/// Time constant of the delay-time smoother in seconds.
const TIME_SMOOTH_SECONDS: f32 = 0.012;
/// Time constant of the dry/wet mix smoother in seconds.
const MIX_SMOOTH_SECONDS: f32 = 0.0025;
/// Pre-allocated multichannel capacity for zero-allocation stereo/surround granular delay.
const MAX_GRAIN_CHANNELS: usize = if cfg!(target_os = "none") { 2 } else { 8 };
/// Pitch-ratio threshold above which pre-grain anti-aliasing low-pass filtering engages.
const ANTI_ALIAS_MIN_RATIO: f32 = 1.001;
/// Fractional Nyquist cutoff (`0.42 * sr / pitch_ratio`) preventing upward-shifted harmonics from folding back.
const ANTI_ALIAS_NYQUIST_FRAC: f32 = 0.42;
/// Minimum clamped cutoff frequency (Hz) for the pre-grain anti-aliasing filter.
const MIN_ANTI_ALIAS_CUTOFF_HZ: f32 = 200.0;
/// Inverse Q (`1 / Q`) of each cascaded 2nd-order Butterworth SVF stage (`2 * cos(pi/8)` / `2 * cos(3*pi/8)`).
const BUTTERWORTH_STAGE1_K: f32 = 0.765_366_85;
const BUTTERWORTH_STAGE2_K: f32 = 1.847_759;

/// Pre-warped 4th-order Butterworth TPT SVF coefficients for upward pitch-shift anti-aliasing.
#[derive(Debug, Clone, Copy)]
pub(super) struct ButterworthAaCoeffs {
    pub g: f32,
    pub a1_s1: f32,
    pub a1_s2: f32,
}

/// Computes 4th-order Butterworth anti-aliasing low-pass coefficients at `0.42 * sr / pitch_ratio`.
#[inline]
#[must_use]
pub(super) fn butterworth_lp4_coeffs(sample_rate: f32, pitch_ratio: f32) -> ButterworthAaCoeffs {
    let sr = sample_rate.max(1.0);
    let fc = (ANTI_ALIAS_NYQUIST_FRAC * sr / pitch_ratio.max(1.0))
        .clamp(MIN_ANTI_ALIAS_CUTOFF_HZ, sr * 0.48);
    let g = crate::fast_math::trig::fast_tan_for_filter(fc, 1.0 / sr);
    ButterworthAaCoeffs {
        g,
        a1_s1: 1.0 / (1.0 + g * (g + BUTTERWORTH_STAGE1_K)),
        a1_s2: 1.0 / (1.0 + g * (g + BUTTERWORTH_STAGE2_K)),
    }
}

/// Processes one sample through a 4th-order Butterworth TPT SVF low-pass filter.
#[inline]
pub(super) fn butterworth_lp4_step(st: &mut [f32; 4], x: f32, coeffs: ButterworthAaCoeffs) -> f32 {
    let a2_1 = coeffs.g * coeffs.a1_s1;
    let a3_1 = coeffs.g * a2_1;
    let v3_1 = x - st[1];
    let v1_1 = coeffs.a1_s1 * st[0] + a2_1 * v3_1;
    let v2_1 = st[1] + a2_1 * st[0] + a3_1 * v3_1;
    st[0] = 2.0 * v1_1 - st[0];
    st[1] = 2.0 * v2_1 - st[1];

    let a2_2 = coeffs.g * coeffs.a1_s2;
    let a3_2 = coeffs.g * a2_2;
    let v3_2 = v2_1 - st[3];
    let v1_2 = coeffs.a1_s2 * st[2] + a2_2 * v3_2;
    let v2_2 = st[3] + a2_2 * st[2] + a3_2 * v3_2;
    st[2] = 2.0 * v1_2 - st[2];
    st[3] = 2.0 * v2_2 - st[3];
    v2_2
}

/// Number of overlapping read heads in a [`DualGrainReader`].
const GRAIN_HEAD_COUNT: usize = 2;
/// Normalised phase offset between the two grain heads (half a grain).
const GRAIN_HEAD_PHASE_OFFSET: f32 = 0.5;
/// Minimum distance in samples a grain head keeps behind the write head, so linear
/// interpolation never touches the slot being written this sample.
pub const MIN_GRAIN_READ_DELAY_SAMPLES: f32 = 2.0;

/// Delay-buffer length (samples) covering the longest delay plus an octave-up grain sweep.
#[inline]
#[must_use]
fn required_buffer_len(sample_rate: f32) -> usize {
    ((MAX_TIME_SECONDS + MAX_GRAIN_SECONDS * MAX_PITCH_RATIO_EXCURSION) * sample_rate) as usize
        + BUFFER_MARGIN_SAMPLES
}

/// Geometry of one grain: where it reads, how fast it plays and how long it lasts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainGeometry {
    /// Distance in samples behind the write head the grain starts reading from.
    pub base_delay_samples: f32,
    /// Playback-rate ratio of the grain (`2.0` = one octave up).
    pub pitch_ratio: f32,
    /// Grain length in samples.
    pub grain_len_samples: f32,
}

impl GrainGeometry {
    /// Extra delay swept across one grain so the head plays at `pitch_ratio` while
    /// always staying behind the base delay (`delay = base + (1 - phase) * grain * (ratio - 1)`
    /// when pitching up, `base + phase * grain * (1 - ratio)` when pitching down).
    #[inline]
    fn sweep_samples(&self, phase: f32) -> f32 {
        let excursion = if self.pitch_ratio >= 1.0 {
            (1.0 - phase) * (self.pitch_ratio - 1.0)
        } else {
            phase * (1.0 - self.pitch_ratio)
        };
        excursion * self.grain_len_samples
    }

    /// Longest sweep the grain can add on top of its base delay.
    #[inline]
    fn max_sweep_samples(&self) -> f32 {
        (self.pitch_ratio - 1.0).abs() * self.grain_len_samples
    }

    /// Returns the geometry with its base delay clamped so every head read fits in a
    /// buffer of `buffer_len` samples.
    #[inline]
    #[must_use]
    pub fn fitted_to(self, buffer_len: usize) -> Self {
        let max_base =
            (buffer_len as f32 - MIN_GRAIN_READ_DELAY_SAMPLES - self.max_sweep_samples())
                .max(MIN_GRAIN_READ_DELAY_SAMPLES);
        Self {
            base_delay_samples: self
                .base_delay_samples
                .clamp(MIN_GRAIN_READ_DELAY_SAMPLES, max_base),
            ..self
        }
    }
}

/// Two overlapping Hann-windowed grain heads offset by half a grain, the shared granular
/// pitch-shift kernel of [`GrainDelayNode`], `DelayNode` granular mode, `ShimmerNode` and
/// the reverb shimmer layer.
///
/// Each head latches its [`GrainGeometry`] when its window is zero (grain start), so
/// changing time, pitch or size never moves a head while it is audible, and each head
/// reads strictly behind the write head. The two windows are exactly complementary, so
/// the summed envelope is constant at any pitch.
#[derive(Debug, Clone, Copy)]
pub struct DualGrainReader {
    latched: [GrainGeometry; GRAIN_HEAD_COUNT],
    last_phase: [f32; GRAIN_HEAD_COUNT],
    primed: bool,
}

impl Default for DualGrainReader {
    fn default() -> Self {
        Self::new()
    }
}

impl DualGrainReader {
    /// Creates a reader that latches the geometry passed to its first [`Self::read`].
    #[must_use]
    pub const fn new() -> Self {
        let idle = GrainGeometry {
            base_delay_samples: MIN_GRAIN_READ_DELAY_SAMPLES,
            pitch_ratio: 1.0,
            grain_len_samples: 1.0,
        };
        Self {
            latched: [idle; GRAIN_HEAD_COUNT],
            last_phase: [0.0; GRAIN_HEAD_COUNT],
            primed: false,
        }
    }

    /// Forgets the latched geometry; the next read latches afresh.
    pub const fn reset(&mut self) {
        self.primed = false;
    }

    /// Reads one wet sample at normalised grain `phase` (`[0, 1)`) from the circular
    /// `buffer`, whose slot `write_cursor` holds (or is about to receive) the current
    /// input sample.
    pub fn read(
        &mut self,
        buffer: &[f32],
        write_cursor: usize,
        phase: f32,
        geometry: GrainGeometry,
    ) -> f32 {
        let buf_len = buffer.len();
        if buf_len == 0 {
            return 0.0;
        }
        let geometry = geometry.fitted_to(buf_len);
        let window_a = {
            let s = crate::fast_math::fast_sin(core::f32::consts::PI * phase);
            s * s
        };
        let windows = [window_a, 1.0 - window_a];
        let max_delay =
            (buf_len as f32 - MIN_GRAIN_READ_DELAY_SAMPLES).max(MIN_GRAIN_READ_DELAY_SAMPLES);
        let mut wet = 0.0_f32;
        for (head, &window) in windows.iter().enumerate() {
            let head_phase = (phase + head as f32 * GRAIN_HEAD_PHASE_OFFSET).fract();
            if !self.primed || head_phase < self.last_phase[head] {
                self.latched[head] = geometry;
            }
            self.last_phase[head] = head_phase;
            let latched = self.latched[head];
            let delay = (latched.base_delay_samples + latched.sweep_samples(head_phase))
                .clamp(MIN_GRAIN_READ_DELAY_SAMPLES, max_delay);
            let pos = crate::dsp::rem_euclid_f32(write_cursor as f32 - delay, buf_len as f32);
            wet += read_linear(buffer, pos) * window;
        }
        self.primed = true;
        wet
    }
}

/// Advances a normalised grain phase by one sample of a grain `grain_len_samples` long.
#[inline]
#[must_use]
pub fn advance_grain_phase(phase: f32, grain_len_samples: f32) -> f32 {
    MissingFloatExt::fract(phase + 1.0 / grain_len_samples.max(1.0))
}

/// Linear-interpolated read of a circular buffer at fractional position `pos` in `[0, len)`.
#[inline]
fn read_linear(buffer: &[f32], pos: f32) -> f32 {
    let buf_len = buffer.len();
    let floor = pos.fast_floor();
    let idx_a = (floor as usize) % buf_len;
    let idx_b = (idx_a + 1) % buf_len;
    let frac = pos - floor;
    buffer[idx_a] + frac * (buffer[idx_b] - buffer[idx_a])
}

/// Granular delay with pitch shifting via two overlapping grain heads.
#[audio_node]
#[node(name = "Grain Delay", doc = "docs/modules/grain_delay.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    time(
        Control,
        Audio,
        min = 0.01,
        max = 2.0,
        default = 0.3,
        unit = "s",
        doc = "Delay time (seconds)"
    ),
    pitch(
        Control,
        Audio,
        min = -12.0,
        max = 12.0,
        default = 0.0,
        unit = "st",
        doc = "Pitch shift (semitones)"
    ),
    size(
        Control,
        Audio,
        min = 0.01,
        max = 0.1,
        default = 0.05,
        unit = "s",
        doc = "Grain size (seconds)"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Dry/Wet mix"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug)]
pub struct GrainDelayNode {
    pub sample_rate: f32,
    pub buffer: Vec<f32>,
    pub write_cursor: usize,
    /// Normalised grain phase of the first head (`[0, 1)`).
    pub grain_phase: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
    /// Smoothed delay time in seconds.
    pub time_smoother: crate::dsp::ParameterSmoother,
    /// The two overlapping grain heads (channel 0).
    pub grains: DualGrainReader,
    /// Pre-allocated per-channel delay buffers for channels `1..MAX_GRAIN_CHANNELS`.
    extra_buffers: Vec<Vec<f32>>,
    /// Per-channel grain readers for channels `1..MAX_GRAIN_CHANNELS`.
    extra_grains: Vec<DualGrainReader>,
    /// Per-channel 4th-order Butterworth TPT SVF state (`[ic1_a, ic2_a, ic1_b, ic2_b]`) for upward pitch anti-aliasing.
    aa_svf_state: [[f32; 4]; MAX_GRAIN_CHANNELS],
    /// Last pitch (semitones) whose ratio is cached in `pitch_ratio`.
    cached_pitch: f32,
    /// Playback ratio for `cached_pitch`.
    pitch_ratio: f32,
}

impl Default for GrainDelayNode {
    fn default() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        Self {
            sample_rate: default_sr,
            buffer: Vec::new(),
            write_cursor: 0,
            grain_phase: 0.0,
            time: DEFAULT_TIME_SECONDS,
            pitch: 0.0,
            size: DEFAULT_GRAIN_SECONDS,
            mix: DEFAULT_MIX,
            smoothed_mix: DEFAULT_MIX,
            smoother_initialized: false,
            time_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_TIME_SECONDS,
                TIME_SMOOTH_SECONDS,
                default_sr,
            ),
            grains: DualGrainReader::new(),
            extra_buffers: vec![Vec::new(); MAX_GRAIN_CHANNELS.saturating_sub(1)],
            extra_grains: vec![DualGrainReader::new(); MAX_GRAIN_CHANNELS.saturating_sub(1)],
            aa_svf_state: [[0.0; 4]; MAX_GRAIN_CHANNELS],
            cached_pitch: 0.0,
            pitch_ratio: 1.0,
        }
    }
}

impl GrainDelayNode {
    /// Grows the delay buffer for `sample_rate` (allocation happens here, never in `process`).
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::positive_f64_to_f32(sample_rate);
        self.activate_f32(sr);
    }

    #[cold]
    #[inline(never)]
    fn activate_f32(&mut self, sr: f32) {
        if sr > 0.0 {
            self.sample_rate = sr;
        }
        let needed = required_buffer_len(self.sample_rate);
        if self.buffer.len() < needed {
            self.buffer.resize(needed, 0.0);
        }
        for buf in &mut self.extra_buffers {
            if buf.len() != self.buffer.len() {
                buf.resize(self.buffer.len(), 0.0);
            }
        }
        self.time_smoother
            .set_alpha_from_time_constant_f32(TIME_SMOOTH_SECONDS, self.sample_rate);
    }

    /// Resets all internal DSP state without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.buffer.fill(0.0);
        for buf in &mut self.extra_buffers {
            buf.fill(0.0);
        }
        self.write_cursor = 0;
        self.grain_phase = 0.0;
        self.grains.reset();
        for g in &mut self.extra_grains {
            g.reset();
        }
        self.aa_svf_state = [[0.0; 4]; MAX_GRAIN_CHANNELS];
        self.smoother_initialized = false;
    }

    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.mix <= 0.0 {
            return 0;
        }
        let sr = self.sample_rate.max(1.0);
        let longest_seconds = self.time.clamp(MIN_TIME_SECONDS, MAX_TIME_SECONDS)
            + self.size.clamp(MIN_GRAIN_SECONDS, MAX_GRAIN_SECONDS)
                * (1.0 + MAX_PITCH_RATIO_EXCURSION);
        (longest_seconds * sr) as u32
    }

    /// Playback ratio for `pitch` semitones, recomputed only when the pitch changes.
    #[inline]
    fn ratio_for(&mut self, pitch: f32) -> f32 {
        if pitch != self.cached_pitch {
            self.cached_pitch = pitch;
            self.pitch_ratio = crate::fast_math::semitone_ratio(pitch);
        }
        self.pitch_ratio
    }

    pub(crate) fn process(
        &mut self,
        inputs: GrainDelayNodeInputs,
        outputs: &mut GrainDelayNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        if self.buffer.is_empty() || (sample_rate - self.sample_rate).abs() > f32::EPSILON {
            self.activate_f32(sample_rate);
        }

        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        self.time = inputs.time.base().clamp(MIN_TIME_SECONDS, MAX_TIME_SECONDS);
        self.pitch = inputs
            .pitch
            .base()
            .clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES);
        self.size = inputs
            .size
            .base()
            .clamp(MIN_GRAIN_SECONDS, MAX_GRAIN_SECONDS);
        self.mix = inputs.mix.base().clamp(0.0, 1.0);
        if !self.smoother_initialized {
            self.smoothed_mix = self.mix;
            self.time_smoother.set_immediate(self.time);
            self.grains.reset();
            for g in &mut self.extra_grains {
                g.reset();
            }
            self.smoother_initialized = true;
        }
        let mix_alpha = (1.0
            - crate::fast_math::fast_exp(-1.0 / (MIX_SMOOTH_SECONDS * self.sample_rate)))
        .clamp(0.0, 1.0);

        let channels = context.channels;
        let buf_len = self.buffer.len();
        for buf in &mut self.extra_buffers {
            if buf.len() != buf_len {
                buf.resize(buf_len, 0.0);
            }
        }
        let out_raw = audio_buf.as_raw_mut();

        for i in 0..frames {
            let target_mix = inputs.mix.at(i).clamp(0.0, 1.0);
            self.smoothed_mix += mix_alpha * (target_mix - self.smoothed_mix);
            let mix = self.smoothed_mix;
            self.time_smoother
                .set_target(inputs.time.at(i).clamp(MIN_TIME_SECONDS, MAX_TIME_SECONDS));
            let time = self.time_smoother.process();
            let pitch = inputs
                .pitch
                .at(i)
                .clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES);
            let grain_seconds = inputs
                .size
                .at(i)
                .clamp(MIN_GRAIN_SECONDS, MAX_GRAIN_SECONDS);
            let pitch_ratio = self.ratio_for(pitch);
            let geometry = GrainGeometry {
                base_delay_samples: time * self.sample_rate,
                pitch_ratio,
                grain_len_samples: grain_seconds * self.sample_rate,
            };
            let aa_coeffs = (pitch_ratio > ANTI_ALIAS_MIN_RATIO)
                .then(|| butterworth_lp4_coeffs(self.sample_rate, pitch_ratio));

            if let Some(frame) = out_raw.get_mut(i * channels..(i + 1) * channels) {
                let mut ch0_wet = 0.0_f32;
                for (ch, sample) in frame.iter_mut().enumerate() {
                    let dry = if sample.is_finite() { *sample } else { 0.0 };
                    let grain_in = if let Some(coeffs) = aa_coeffs
                        && ch < MAX_GRAIN_CHANNELS
                    {
                        butterworth_lp4_step(&mut self.aa_svf_state[ch], dry, coeffs)
                    } else {
                        if ch < MAX_GRAIN_CHANNELS {
                            self.aa_svf_state[ch] = [0.0; 4];
                        }
                        dry
                    };

                    let wet = if ch == 0 {
                        self.buffer[self.write_cursor] = grain_in;
                        let w = self.grains.read(
                            &self.buffer,
                            self.write_cursor,
                            self.grain_phase,
                            geometry,
                        );
                        ch0_wet = w;
                        w
                    } else if let (Some(buf), Some(reader)) = (
                        self.extra_buffers.get_mut(ch - 1),
                        self.extra_grains.get_mut(ch - 1),
                    ) {
                        buf[self.write_cursor] = grain_in;
                        reader.read(buf, self.write_cursor, self.grain_phase, geometry)
                    } else {
                        ch0_wet
                    };
                    *sample = dry * (1.0 - mix) + wet * mix;
                }
            }

            self.grain_phase = advance_grain_phase(self.grain_phase, geometry.grain_len_samples);
            self.write_cursor = (self.write_cursor + 1) % buf_len;
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;

    #[test]
    fn test_grain_delay_transforms_audio() {
        let mut node = GrainDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Warm up so the delay buffer is populated
        for _ in 0..10 {
            let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.01),
                DataValue::Control(4.0), // pitch shift 4 semitones
                DataValue::Control(0.05),
                DataValue::Control(0.5),
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.01),
            DataValue::Control(4.0),
            DataValue::Control(0.05),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let diff_energy: f64 = dry_copy
            .iter()
            .zip(out_buf.as_raw().iter())
            .map(|(d, w)| (*d as f64 - *w as f64).powi(2))
            .sum();

        assert!(
            diff_energy > 0.001,
            "Grain delay should modify the signal, diff_energy={diff_energy}"
        );
    }

    #[test]
    fn test_grain_delay_silence_passthrough() {
        let mut node = GrainDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.3),
            DataValue::Control(0.0),
            DataValue::Control(0.05),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 1e-6,
            "Silence input should produce near-silence, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_grain_delay_zero_frames() {
        let mut node = GrainDelayNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.3),
            DataValue::Control(0.0),
            DataValue::Control(0.05),
            DataValue::Control(0.5),
        ]);
        // Must not panic
        node.process_buffer(batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_grain_delay_reset_clears_state() {
        let mut node = GrainDelayNode::default();
        node.buffer.fill(0.42);
        node.write_cursor = 500;
        node.grain_phase = 42.0;

        node.reset_impl();

        assert!(node.buffer.iter().all(|&s| s == 0.0));
        assert_eq!(node.write_cursor, 0);
        assert_eq!(node.grain_phase, 0.0);
    }

    #[test]
    fn test_sq_fx_grain_delay_preserves_stereo_separation_and_suppresses_octave_foldback() {
        const SR_HZ: f64 = 48_000.0;
        const BLOCK: usize = 256;
        const OCTAVE_UP_ST: f32 = 12.0;
        const SHORT_DELAY_S: f32 = 0.02;
        const GRAIN_S: f32 = 0.04;
        const L_HZ: f32 = 440.0;
        const R_HZ: f32 = 660.0;
        const SUPERNYQUIST_SRC_HZ: f32 = 15_500.0;
        const MIN_STEREO_DIFF_RMS: f32 = 0.25;
        const MAX_ALIASED_RMS_RATIO: f32 = 0.25;

        let mut pool = AudioBufferPool::new();
        let ctx_st = crate::test_utils::make_context(2, SR_HZ);
        let mut st_node = GrainDelayNode::default();
        st_node.activate_impl(SR_HZ, BLOCK);

        let mut diff_sq = 0.0_f32;
        let mut count = 0usize;
        for blk in 0..24 {
            let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK, 2);
            for (i, pair) in in_buf
                .as_raw_mut()
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .enumerate()
            {
                let t = ((blk * BLOCK + i) as f32) / (SR_HZ as f32);
                pair[0] = 0.6 * libm::sinf(core::f32::consts::TAU * L_HZ * t);
                pair[1] = 0.6 * libm::sinf(core::f32::consts::TAU * R_HZ * t);
            }
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(SHORT_DELAY_S),
                DataValue::Control(OCTAVE_UP_ST),
                DataValue::Control(GRAIN_S),
                DataValue::Control(1.0),
            ]);
            let out = st_node.process_buffer(batch, BLOCK, &mut pool, &ctx_st);
            if blk >= 10
                && let Some(DataValue::Audio(ob)) = out.get(0)
            {
                for pair in ob.as_raw().as_chunks::<2>().0 {
                    let d = pair[0] - pair[1];
                    diff_sq += d * d;
                    count += 1;
                }
            }
            out.return_to_pool(&mut pool);
        }
        let lr_diff_rms = libm::sqrtf(diff_sq / (count.max(1) as f32));
        assert!(
            lr_diff_rms >= MIN_STEREO_DIFF_RMS,
            "GrainDelayNode collapsed stereo input to mono: lr_diff_rms={lr_diff_rms:.5}"
        );

        let ctx_mono = crate::test_utils::make_context(1, SR_HZ);
        let mut aa_node = GrainDelayNode::default();
        aa_node.activate_impl(SR_HZ, BLOCK);
        let mut alias_sq = 0.0_f32;
        let mut aa_cnt = 0usize;
        for blk in 0..24 {
            let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK, 1);
            for (i, slot) in in_buf.as_raw_mut().iter_mut().enumerate() {
                let t = ((blk * BLOCK + i) as f32) / (SR_HZ as f32);
                *slot = 0.5 * libm::sinf(core::f32::consts::TAU * SUPERNYQUIST_SRC_HZ * t);
            }
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(SHORT_DELAY_S),
                DataValue::Control(OCTAVE_UP_ST),
                DataValue::Control(GRAIN_S),
                DataValue::Control(1.0),
            ]);
            let out = aa_node.process_buffer(batch, BLOCK, &mut pool, &ctx_mono);
            if blk >= 10
                && let Some(DataValue::Audio(ob)) = out.get(0)
            {
                for &s in ob.as_raw() {
                    alias_sq += s * s;
                    aa_cnt += 1;
                }
            }
            out.return_to_pool(&mut pool);
        }
        let in_rms = 0.5 * core::f32::consts::FRAC_1_SQRT_2;
        let alias_rms = libm::sqrtf(alias_sq / (aa_cnt.max(1) as f32));
        assert!(
            alias_rms <= in_rms * MAX_ALIASED_RMS_RATIO,
            "GrainDelayNode +12st failed to suppress >Nyquist/2 foldback aliasing: alias_rms={alias_rms:.4}, in_rms={in_rms:.4}"
        );
    }
}
