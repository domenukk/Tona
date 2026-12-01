mod dsp;

use alloc::vec::Vec;

use audio_engine_macros::audio_node;
pub use dsp::EqBandShape;
#[cfg(test)]
use dsp::MAX_FREQ_NYQUIST_FRACTION;
use dsp::{
    FLAT_GAIN_DB_EPSILON, SHELF_Q, calc_band_coeffs, is_biquad_state_settled, step_band_stereo,
};

#[cfg(feature = "std")]
use crate::graph::SendProducer;
use crate::{
    dsp::biquad::Df2tBiquadState,
    graph::{
        AudioBufferExt, AudioBufferPool, ParamEnum as _, ProcessContext,
        parameter::GraphParameterSmoother,
    },
};

/// Sub-block frame count for coefficient recomputation while parameters glide or modulate.
const GLIDE_SUBBLOCK_FRAMES: usize = 8;
/// Control-rate parameter smoothing time constant in milliseconds.
const EQ_SMOOTHING_TIME_MS: f32 = 12.0;
/// Pre-allocated channels (`4 channels × 4 bands = 16` DF2T sections, `0` RT allocations).
const PREALLOCATED_CHANNELS: usize = 4;
/// Number of parametric bands in [`EqNode`].
const NUM_EQ_BANDS: usize = 4;

/// A 4-band parametric equalizer node.
///
/// Each band supports smoothed frequency, gain, and Q controls plus all 6 2nd-order filter shapes
/// ([`EqBandShape`]: `#hpf`, `#low_shelf`, `#bell`, `#notch`, `#high_shelf`, `#lpf`) via
/// [`crate::dsp::biquad::BiquadCoeffs`] (`0` real-time allocations, `no_std` safe).
#[audio_node]
#[node(name = "Eq", doc = "docs/modules/eq.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    low_freq(Control, default = 100.0, min = 20.0, max = 1000.0, unit = "Hz", label = "Low Shelf Freq", doc = "Low Shelf Freq"),
    low_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", label = "Low Shelf Gain", doc = "Low Shelf Gain"),
    peak1_freq(Control, default = 500.0, min = 100.0, max = 5000.0, unit = "Hz", label = "Peak 1 Freq", doc = "Peak 1 Freq"),
    peak1_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", label = "Peak 1 Gain", doc = "Peak 1 Gain"),
    peak1_q(Control, default = 1.0, min = 0.1, max = 10.0, label = "Peak 1 Q", doc = "Peak 1 Q"),
    peak2_freq(Control, default = 2000.0, min = 500.0, max = 10000.0, unit = "Hz", label = "Peak 2 Freq", doc = "Peak 2 Freq"),
    peak2_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", label = "Peak 2 Gain", doc = "Peak 2 Gain"),
    peak2_q(Control, default = 1.0, min = 0.1, max = 10.0, label = "Peak 2 Q", doc = "Peak 2 Q"),
    high_freq(Control, default = 5000.0, min = 1000.0, max = 20000.0, unit = "Hz", label = "High Shelf Freq", doc = "High Shelf Freq"),
    high_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", label = "High Shelf Gain", doc = "High Shelf Gain"),
    bypass(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Bypass EQ (0=Active, 1=Bypassed)"),
    low_q(Control, default = 0.70710677, min = 0.1, max = 10.0, label = "Low Band Q", doc = "Low Band Q"),
    high_q(Control, default = 0.70710677, min = 0.1, max = 10.0, label = "High Band Q", doc = "High Band Q"),
    low_shape(Control, enum_type = EqBandShape, default = 1.0, label = "Low Band Shape", doc = "Low Band Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)"),
    peak1_shape(Control, enum_type = EqBandShape, default = 2.0, label = "Peak 1 Shape", doc = "Peak 1 Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)"),
    peak2_shape(Control, enum_type = EqBandShape, default = 2.0, label = "Peak 2 Shape", doc = "Peak 2 Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)"),
    high_shape(Control, enum_type = EqBandShape, default = 4.0, label = "High Band Shape", doc = "High Band Shape (0=HPF, 1=LowShelf, 2=Bell, 3=Notch, 4=HighShelf, 5=LPF)")
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
pub struct EqNode {
    pub low_freq: f32,
    pub low_gain: f32,
    pub low_q: f32,
    pub low_shape: f32,
    pub peak1_freq: f32,
    pub peak1_gain: f32,
    pub peak1_q: f32,
    pub peak1_shape: f32,
    pub peak2_freq: f32,
    pub peak2_gain: f32,
    pub peak2_q: f32,
    pub peak2_shape: f32,
    pub high_freq: f32,
    pub high_gain: f32,
    pub high_q: f32,
    pub high_shape: f32,
    pub bypass: f32,
    pub state: Vec<Df2tBiquadState>,
    pub sample_rate: f32,
    pub low_freq_smoother: GraphParameterSmoother,
    pub low_gain_smoother: GraphParameterSmoother,
    pub low_q_smoother: GraphParameterSmoother,
    pub peak1_freq_smoother: GraphParameterSmoother,
    pub peak1_gain_smoother: GraphParameterSmoother,
    pub peak1_q_smoother: GraphParameterSmoother,
    pub peak2_freq_smoother: GraphParameterSmoother,
    pub peak2_gain_smoother: GraphParameterSmoother,
    pub peak2_q_smoother: GraphParameterSmoother,
    pub high_freq_smoother: GraphParameterSmoother,
    pub high_gain_smoother: GraphParameterSmoother,
    pub high_q_smoother: GraphParameterSmoother,
    pub initialized: bool,
    /// Optional producer for visualizer or analysis.
    #[cfg(feature = "std")]
    pub producer: Option<SendProducer<f32>>,
}

// SAFETY: producer mutated only via &mut self in process(); no interior mutability exposed.
#[cfg(feature = "std")]
unsafe impl Sync for EqNode {}

impl core::fmt::Debug for EqNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EqNode")
            .field("low_freq", &self.low_freq)
            .field("low_gain", &self.low_gain)
            .field("low_q", &self.low_q)
            .field("low_shape", &self.low_shape_enum())
            .field("peak1_freq", &self.peak1_freq)
            .field("peak1_gain", &self.peak1_gain)
            .field("peak1_q", &self.peak1_q)
            .field("peak1_shape", &self.peak1_shape_enum())
            .field("peak2_freq", &self.peak2_freq)
            .field("peak2_gain", &self.peak2_gain)
            .field("peak2_q", &self.peak2_q)
            .field("peak2_shape", &self.peak2_shape_enum())
            .field("high_freq", &self.high_freq)
            .field("high_gain", &self.high_gain)
            .field("high_q", &self.high_q)
            .field("high_shape", &self.high_shape_enum())
            .finish_non_exhaustive()
    }
}

impl Default for EqNode {
    fn default() -> Self {
        Self {
            low_freq: 100.0,
            low_gain: 0.0,
            low_q: SHELF_Q,
            low_shape: EqBandShape::LowShelf.to_index() as f32,
            peak1_freq: 500.0,
            peak1_gain: 0.0,
            peak1_q: 1.0,
            peak1_shape: EqBandShape::Bell.to_index() as f32,
            peak2_freq: 2000.0,
            peak2_gain: 0.0,
            peak2_q: 1.0,
            peak2_shape: EqBandShape::Bell.to_index() as f32,
            high_freq: 5000.0,
            high_gain: 0.0,
            high_q: SHELF_Q,
            high_shape: EqBandShape::HighShelf.to_index() as f32,
            bypass: 0.0,
            state: alloc::vec![Df2tBiquadState::default(); PREALLOCATED_CHANNELS * NUM_EQ_BANDS],
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            low_freq_smoother: GraphParameterSmoother::new(100.0),
            low_gain_smoother: GraphParameterSmoother::new(0.0),
            low_q_smoother: GraphParameterSmoother::new(SHELF_Q),
            peak1_freq_smoother: GraphParameterSmoother::new(500.0),
            peak1_gain_smoother: GraphParameterSmoother::new(0.0),
            peak1_q_smoother: GraphParameterSmoother::new(1.0),
            peak2_freq_smoother: GraphParameterSmoother::new(2000.0),
            peak2_gain_smoother: GraphParameterSmoother::new(0.0),
            peak2_q_smoother: GraphParameterSmoother::new(1.0),
            high_freq_smoother: GraphParameterSmoother::new(5000.0),
            high_gain_smoother: GraphParameterSmoother::new(0.0),
            high_q_smoother: GraphParameterSmoother::new(SHELF_Q),
            initialized: false,
            #[cfg(feature = "std")]
            producer: None,
        }
    }
}

impl EqNode {
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sample_rate = crate::fast_math::sample_rate_f32(sample_rate);
        self.reset_impl();
    }

    pub fn reset_impl(&mut self) {
        for s in &mut self.state {
            *s = Df2tBiquadState::default();
        }
        self.initialized = false;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::SetBypass(b) = message {
            self.bypass = if b { 1.0 } else { 0.0 };
        }
    }

    /// Returns `true` when all biquad delay registers across `channels` have decayed to silence.
    #[inline]
    #[must_use]
    pub(crate) fn is_silent_settled(&self, channels: usize) -> bool {
        self.state
            .iter()
            .take(channels.saturating_mul(NUM_EQ_BANDS))
            .all(is_biquad_state_settled)
    }

    #[cfg(feature = "std")]
    fn emit_visualizer_samples(&mut self, audio_in: &crate::graph::AudioBuffer) {
        if let Some(producer) = self.producer.as_mut() {
            let raw_res = audio_in.as_raw();
            let count = raw_res.len();
            if count > 0
                && let Ok(mut chunk) = producer.0.write_chunk(count)
            {
                let (first, second) = chunk.as_mut_slices();
                let first_len = first.len();
                if first_len >= count {
                    first[..count].copy_from_slice(raw_res);
                } else {
                    first.copy_from_slice(&raw_res[..first_len]);
                    second[..(count - first_len)].copy_from_slice(&raw_res[first_len..]);
                }
                chunk.commit_all();
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: EqNodeInputs,
        outputs: &mut EqNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        let required_sections = channels.saturating_mul(NUM_EQ_BANDS);
        if self.state.len() < required_sections {
            self.state
                .resize(required_sections, Df2tBiquadState::default());
        }

        self.low_freq = inputs.low_freq.base();
        self.low_gain = inputs.low_gain.base();
        self.low_q = inputs.low_q.base();
        self.low_shape = inputs.low_shape.base();
        self.peak1_freq = inputs.peak1_freq.base();
        self.peak1_gain = inputs.peak1_gain.base();
        self.peak1_q = inputs.peak1_q.base();
        self.peak1_shape = inputs.peak1_shape.base();
        self.peak2_freq = inputs.peak2_freq.base();
        self.peak2_gain = inputs.peak2_gain.base();
        self.peak2_q = inputs.peak2_q.base();
        self.peak2_shape = inputs.peak2_shape.base();
        self.high_freq = inputs.high_freq.base();
        self.high_gain = inputs.high_gain.base();
        self.high_q = inputs.high_q.base();
        self.high_shape = inputs.high_shape.base();
        self.bypass = inputs.bypass.base();

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        if self.bypass > 0.5 {
            outputs.set_out(audio_in, pool);
            return;
        }

        let sr = self.sample_rate.max(1.0);
        let initialized = self.initialized;
        self.initialized = true;
        for (smoother, val) in [
            (&mut self.low_freq_smoother, self.low_freq),
            (&mut self.low_gain_smoother, self.low_gain),
            (&mut self.low_q_smoother, self.low_q),
            (&mut self.peak1_freq_smoother, self.peak1_freq),
            (&mut self.peak1_gain_smoother, self.peak1_gain),
            (&mut self.peak1_q_smoother, self.peak1_q),
            (&mut self.peak2_freq_smoother, self.peak2_freq),
            (&mut self.peak2_gain_smoother, self.peak2_gain),
            (&mut self.peak2_q_smoother, self.peak2_q),
            (&mut self.high_freq_smoother, self.high_freq),
            (&mut self.high_gain_smoother, self.high_gain),
            (&mut self.high_q_smoother, self.high_q),
        ] {
            smoother.set_smoothing_time_ms(EQ_SMOOTHING_TIME_MS, sr);
            if initialized {
                smoother.set_target(val);
            } else {
                smoother.reset(val);
            }
        }

        let low_shape = self.low_shape_enum();
        let peak1_shape = self.peak1_shape_enum();
        let peak2_shape = self.peak2_shape_enum();
        let high_shape = self.high_shape_enum();

        let b0_settled = self.low_freq_smoother.is_settled()
            && self.low_gain_smoother.is_settled()
            && self.low_q_smoother.is_settled();
        let b1_settled = self.peak1_freq_smoother.is_settled()
            && self.peak1_gain_smoother.is_settled()
            && self.peak1_q_smoother.is_settled();
        let b2_settled = self.peak2_freq_smoother.is_settled()
            && self.peak2_gain_smoother.is_settled()
            && self.peak2_q_smoother.is_settled();
        let b3_settled = self.high_freq_smoother.is_settled()
            && self.high_gain_smoother.is_settled()
            && self.high_q_smoother.is_settled();
        let all_settled = b0_settled && b1_settled && b2_settled && b3_settled;

        let b0_const = inputs.low_freq.is_constant()
            && inputs.low_gain.is_constant()
            && inputs.low_q.is_constant()
            && inputs.low_shape.is_constant();
        let b1_const = inputs.peak1_freq.is_constant()
            && inputs.peak1_gain.is_constant()
            && inputs.peak1_q.is_constant()
            && inputs.peak1_shape.is_constant();
        let b2_const = inputs.peak2_freq.is_constant()
            && inputs.peak2_gain.is_constant()
            && inputs.peak2_q.is_constant()
            && inputs.peak2_shape.is_constant();
        let b3_const = inputs.high_freq.is_constant()
            && inputs.high_gain.is_constant()
            && inputs.high_q.is_constant()
            && inputs.high_shape.is_constant();
        let is_constant = b0_const && b1_const && b2_const && b3_const;

        let all_flat = is_constant
            && all_settled
            && low_shape.is_gain_dependent()
            && peak1_shape.is_gain_dependent()
            && peak2_shape.is_gain_dependent()
            && high_shape.is_gain_dependent()
            && self.low_gain_smoother.current_value.abs() <= FLAT_GAIN_DB_EPSILON
            && self.peak1_gain_smoother.current_value.abs() <= FLAT_GAIN_DB_EPSILON
            && self.peak2_gain_smoother.current_value.abs() <= FLAT_GAIN_DB_EPSILON
            && self.high_gain_smoother.current_value.abs() <= FLAT_GAIN_DB_EPSILON;
        if all_flat {
            self.state[..required_sections].fill(Df2tBiquadState::default());
            #[cfg(feature = "std")]
            self.emit_visualizer_samples(&audio_in);
            outputs.set_out(audio_in, pool);
            return;
        }

        let avail_frames = frames.min(audio_in.as_raw().len() / channels.max(1));
        if audio_in.is_silent() && self.is_silent_settled(channels) {
            self.state[..required_sections].fill(Df2tBiquadState::default());
            if !all_settled {
                for (is_c, sm) in [
                    (inputs.low_freq.is_constant(), &mut self.low_freq_smoother),
                    (inputs.low_gain.is_constant(), &mut self.low_gain_smoother),
                    (inputs.low_q.is_constant(), &mut self.low_q_smoother),
                    (
                        inputs.peak1_freq.is_constant(),
                        &mut self.peak1_freq_smoother,
                    ),
                    (
                        inputs.peak1_gain.is_constant(),
                        &mut self.peak1_gain_smoother,
                    ),
                    (inputs.peak1_q.is_constant(), &mut self.peak1_q_smoother),
                    (
                        inputs.peak2_freq.is_constant(),
                        &mut self.peak2_freq_smoother,
                    ),
                    (
                        inputs.peak2_gain.is_constant(),
                        &mut self.peak2_gain_smoother,
                    ),
                    (inputs.peak2_q.is_constant(), &mut self.peak2_q_smoother),
                    (inputs.high_freq.is_constant(), &mut self.high_freq_smoother),
                    (inputs.high_gain.is_constant(), &mut self.high_gain_smoother),
                    (inputs.high_q.is_constant(), &mut self.high_q_smoother),
                ] {
                    if is_c && !sm.is_settled() {
                        let mut cur = sm.current_value;
                        for _ in 0..avail_frames {
                            cur = sm.next_value();
                        }
                        sm.current_value = cur;
                    }
                }
            }
            #[cfg(feature = "std")]
            self.emit_visualizer_samples(&audio_in);
            outputs.set_out(audio_in, pool);
            return;
        }

        let raw = audio_in.as_raw_mut();

        macro_rules! process_biquad_channels {
            ($i:expr, $c0:expr, $c1:expr, $c2:expr, $c3:expr) => {
                for ch in 0..channels {
                    let idx = $i * channels + ch;
                    let base = ch * NUM_EQ_BANDS;
                    let mut s = raw[idx];
                    if $c0.active {
                        s = self.state[base].process(s, &$c0.coeffs);
                    }
                    if $c1.active {
                        s = self.state[base + 1].process(s, &$c1.coeffs);
                    }
                    if $c2.active {
                        s = self.state[base + 2].process(s, &$c2.coeffs);
                    }
                    if $c3.active {
                        s = self.state[base + 3].process(s, &$c3.coeffs);
                    }
                    raw[idx] = s;
                }
            };
        }

        let c0_init = calc_band_coeffs(
            self.low_freq_smoother.current_value,
            self.low_gain_smoother.current_value,
            self.low_q_smoother.current_value,
            low_shape,
            sr,
        );
        let c1_init = calc_band_coeffs(
            self.peak1_freq_smoother.current_value,
            self.peak1_gain_smoother.current_value,
            self.peak1_q_smoother.current_value,
            peak1_shape,
            sr,
        );
        let c2_init = calc_band_coeffs(
            self.peak2_freq_smoother.current_value,
            self.peak2_gain_smoother.current_value,
            self.peak2_q_smoother.current_value,
            peak2_shape,
            sr,
        );
        let c3_init = calc_band_coeffs(
            self.high_freq_smoother.current_value,
            self.high_gain_smoother.current_value,
            self.high_q_smoother.current_value,
            high_shape,
            sr,
        );

        let safe_frames = avail_frames;
        if is_constant && all_settled {
            let (c0, c1, c2, c3) = (c0_init, c1_init, c2_init, c3_init);
            if c0.active || c1.active || c2.active || c3.active {
                if channels == 2
                    && let [s0_l, s1_l, s2_l, s3_l, s0_r, s1_r, s2_r, s3_r, ..] =
                        self.state.as_mut_slice()
                {
                    let (mut st0_l, mut st1_l, mut st2_l, mut st3_l) = (*s0_l, *s1_l, *s2_l, *s3_l);
                    let (mut st0_r, mut st1_r, mut st2_r, mut st3_r) = (*s0_r, *s1_r, *s2_r, *s3_r);
                    let max_samples = (safe_frames * 2).min(raw.len());
                    for pair in raw[..max_samples].as_chunks_mut::<2>().0 {
                        let mut l = if pair[0].is_finite() { pair[0] } else { 0.0 };
                        let mut r = if pair[1].is_finite() { pair[1] } else { 0.0 };
                        if c0.active {
                            (l, r) = step_band_stereo(l, r, &mut st0_l, &mut st0_r, &c0);
                        }
                        if c1.active {
                            (l, r) = step_band_stereo(l, r, &mut st1_l, &mut st1_r, &c1);
                        }
                        if c2.active {
                            (l, r) = step_band_stereo(l, r, &mut st2_l, &mut st2_r, &c2);
                        }
                        if c3.active {
                            (l, r) = step_band_stereo(l, r, &mut st3_l, &mut st3_r, &c3);
                        }
                        pair[0] = if l.is_finite() { l } else { 0.0 };
                        pair[1] = if r.is_finite() { r } else { 0.0 };
                    }
                    (*s0_l, *s1_l, *s2_l, *s3_l) = (st0_l, st1_l, st2_l, st3_l);
                    (*s0_r, *s1_r, *s2_r, *s3_r) = (st0_r, st1_r, st2_r, st3_r);
                } else {
                    for i in 0..safe_frames {
                        process_biquad_channels!(i, c0, c1, c2, c3);
                    }
                }
            }
        } else {
            macro_rules! step_subblock_val {
                ($inp:expr, $sm:expr, $start:expr, $sub_len:expr) => {
                    if $inp.is_constant() {
                        let first = $sm.next_value();
                        let mut last = first;
                        for _ in 1..$sub_len {
                            last = $sm.next_value();
                        }
                        0.5 * (first + last)
                    } else {
                        $inp.at($start)
                    }
                };
            }
            let mut start = 0usize;
            while start < safe_frames {
                let sub_len = GLIDE_SUBBLOCK_FRAMES.min(safe_frames - start);
                let c0 = if b0_const && b0_settled {
                    c0_init
                } else {
                    let f =
                        step_subblock_val!(inputs.low_freq, self.low_freq_smoother, start, sub_len);
                    let g =
                        step_subblock_val!(inputs.low_gain, self.low_gain_smoother, start, sub_len);
                    let q = step_subblock_val!(inputs.low_q, self.low_q_smoother, start, sub_len);
                    let sh = if inputs.low_shape.is_constant() {
                        low_shape
                    } else {
                        EqBandShape::from_param(inputs.low_shape.at(start))
                    };
                    calc_band_coeffs(f, g, q, sh, sr)
                };
                let c1 = if b1_const && b1_settled {
                    c1_init
                } else {
                    let f = step_subblock_val!(
                        inputs.peak1_freq,
                        self.peak1_freq_smoother,
                        start,
                        sub_len
                    );
                    let g = step_subblock_val!(
                        inputs.peak1_gain,
                        self.peak1_gain_smoother,
                        start,
                        sub_len
                    );
                    let q =
                        step_subblock_val!(inputs.peak1_q, self.peak1_q_smoother, start, sub_len);
                    let sh = if inputs.peak1_shape.is_constant() {
                        peak1_shape
                    } else {
                        EqBandShape::from_param(inputs.peak1_shape.at(start))
                    };
                    calc_band_coeffs(f, g, q, sh, sr)
                };
                let c2 = if b2_const && b2_settled {
                    c2_init
                } else {
                    let f = step_subblock_val!(
                        inputs.peak2_freq,
                        self.peak2_freq_smoother,
                        start,
                        sub_len
                    );
                    let g = step_subblock_val!(
                        inputs.peak2_gain,
                        self.peak2_gain_smoother,
                        start,
                        sub_len
                    );
                    let q =
                        step_subblock_val!(inputs.peak2_q, self.peak2_q_smoother, start, sub_len);
                    let sh = if inputs.peak2_shape.is_constant() {
                        peak2_shape
                    } else {
                        EqBandShape::from_param(inputs.peak2_shape.at(start))
                    };
                    calc_band_coeffs(f, g, q, sh, sr)
                };
                let c3 = if b3_const && b3_settled {
                    c3_init
                } else {
                    let f = step_subblock_val!(
                        inputs.high_freq,
                        self.high_freq_smoother,
                        start,
                        sub_len
                    );
                    let g = step_subblock_val!(
                        inputs.high_gain,
                        self.high_gain_smoother,
                        start,
                        sub_len
                    );
                    let q = step_subblock_val!(inputs.high_q, self.high_q_smoother, start, sub_len);
                    let sh = if inputs.high_shape.is_constant() {
                        high_shape
                    } else {
                        EqBandShape::from_param(inputs.high_shape.at(start))
                    };
                    calc_band_coeffs(f, g, q, sh, sr)
                };
                for i in start..start + sub_len {
                    process_biquad_channels!(i, c0, c1, c2, c3);
                }
                start += sub_len;
            }
        }
        #[cfg(feature = "std")]
        self.emit_visualizer_samples(&audio_in);
        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests;
