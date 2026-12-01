use core::f32::consts::PI;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::ProcessContext,
    resample::polyphase_iir::{PolyphaseIirDownsampler, PolyphaseIirUpsampler},
};

pub const MAX_CHANNELS: usize = 2;
pub const DC_CUTOFF_HZ: f32 = 5.0;
const WET_ONLY_MIX_THRESHOLD: f32 = 0.999_99;
const DRY_ONLY_MIX_THRESHOLD: f32 = 1.0e-5;
const STEREO_OS_CHUNK_FRAMES: usize = 64;
const SMOOTHER_SNAP_EPSILON: f32 = 1.0e-6;

/// Soft clipper operating mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SoftClipperMode {
    /// Cubic polynomial soft-knee saturation curve.
    SoftKnee = 0,
    /// Hard brickwall clamp at ceiling threshold.
    HardKnee = 1,
    /// Hyperbolic tangent tape saturation with subtle harmonic warmth.
    AnalogTape = 2,
    /// Asymmetric Germanium diode response with even harmonic coloration.
    GermaniumDiode = 3,
}

impl From<f32> for SoftClipperMode {
    #[inline]
    fn from(val: f32) -> Self {
        match MissingFloatExt::round(val) as i32 {
            1 => Self::HardKnee,
            2 => Self::AnalogTape,
            3 => Self::GermaniumDiode,
            _ => Self::SoftKnee,
        }
    }
}

/// Oversampling rate selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ClipperOversample {
    /// 1x (no oversampling).
    None = 0,
    /// 2x polyphase IIR oversampling.
    X2 = 1,
    /// 4x cascaded polyphase IIR oversampling (default).
    X4 = 2,
    /// 8x cascaded polyphase IIR oversampling.
    X8 = 3,
}

impl From<f32> for ClipperOversample {
    #[inline]
    fn from(val: f32) -> Self {
        match libm::roundf(val) as i32 {
            0 => Self::None,
            1 => Self::X2,
            3 => Self::X8,
            _ => Self::X4,
        }
    }
}

/// Zero-allocation per-channel polyphase IIR oversampler and DC blocker state.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChannelOversampler {
    pub up1: PolyphaseIirUpsampler,
    pub up2: PolyphaseIirUpsampler,
    pub up3: PolyphaseIirUpsampler,
    pub down3: PolyphaseIirDownsampler,
    pub down2: PolyphaseIirDownsampler,
    pub down1: PolyphaseIirDownsampler,
    pub dry_up1: PolyphaseIirUpsampler,
    pub dry_up2: PolyphaseIirUpsampler,
    pub dry_up3: PolyphaseIirUpsampler,
    pub dry_down3: PolyphaseIirDownsampler,
    pub dry_down2: PolyphaseIirDownsampler,
    pub dry_down1: PolyphaseIirDownsampler,
    pub dc_x1: f32,
    pub dc_y1: f32,
}

impl ChannelOversampler {
    #[inline(always)]
    pub fn filter_dc(&mut self, x: f32, r: f32) -> f32 {
        let y = x - self.dc_x1 + r * self.dc_y1;
        self.dc_x1 = x;
        self.dc_y1 = crate::dsp::zdf_ladder::flush_denormal(y);
        self.dc_y1
    }

    #[inline(always)]
    pub fn process_dry_sample(&mut self, x: f32, oversample: ClipperOversample) -> f32 {
        match oversample {
            ClipperOversample::None => x,
            ClipperOversample::X2 => {
                let (s0, s1) = self.dry_up1.process_sample(x);
                self.dry_down1.process_pair(s0, s1)
            }
            ClipperOversample::X4 => {
                let (s2_0, s2_1) = self.dry_up1.process_sample(x);
                let (s4_0, s4_1) = self.dry_up2.process_sample(s2_0);
                let (s4_2, s4_3) = self.dry_up2.process_sample(s2_1);

                let y2_0 = self.dry_down2.process_pair(s4_0, s4_1);
                let y2_1 = self.dry_down2.process_pair(s4_2, s4_3);
                self.dry_down1.process_pair(y2_0, y2_1)
            }
            ClipperOversample::X8 => {
                let (s2_0, s2_1) = self.dry_up1.process_sample(x);
                let (s4_0, s4_1) = self.dry_up2.process_sample(s2_0);
                let (s4_2, s4_3) = self.dry_up2.process_sample(s2_1);

                let (s8_0, s8_1) = self.dry_up3.process_sample(s4_0);
                let (s8_2, s8_3) = self.dry_up3.process_sample(s4_1);
                let (s8_4, s8_5) = self.dry_up3.process_sample(s4_2);
                let (s8_6, s8_7) = self.dry_up3.process_sample(s4_3);

                let y4_0 = self.dry_down3.process_pair(s8_0, s8_1);
                let y4_1 = self.dry_down3.process_pair(s8_2, s8_3);
                let y4_2 = self.dry_down3.process_pair(s8_4, s8_5);
                let y4_3 = self.dry_down3.process_pair(s8_6, s8_7);

                let y2_0 = self.dry_down2.process_pair(y4_0, y4_1);
                let y2_1 = self.dry_down2.process_pair(y4_2, y4_3);
                self.dry_down1.process_pair(y2_0, y2_1)
            }
        }
    }

    #[inline(always)]
    pub fn process_sample(
        &mut self,
        x: f32,
        mode: SoftClipperMode,
        knee: f32,
        oversample: ClipperOversample,
        dc_r: f32,
    ) -> f32 {
        let y_clipped = match oversample {
            ClipperOversample::None => clip_sample(x, mode, knee),
            ClipperOversample::X2 => {
                let (s0, s1) = self.up1.process_sample(x);
                let y0 = clip_sample(s0, mode, knee);
                let y1 = clip_sample(s1, mode, knee);
                self.down1.process_pair(y0, y1)
            }
            ClipperOversample::X4 => {
                let (s2_0, s2_1) = self.up1.process_sample(x);
                let (s4_0, s4_1) = self.up2.process_sample(s2_0);
                let (s4_2, s4_3) = self.up2.process_sample(s2_1);

                let y4_0 = clip_sample(s4_0, mode, knee);
                let y4_1 = clip_sample(s4_1, mode, knee);
                let y4_2 = clip_sample(s4_2, mode, knee);
                let y4_3 = clip_sample(s4_3, mode, knee);

                let y2_0 = self.down2.process_pair(y4_0, y4_1);
                let y2_1 = self.down2.process_pair(y4_2, y4_3);
                self.down1.process_pair(y2_0, y2_1)
            }
            ClipperOversample::X8 => {
                let (s2_0, s2_1) = self.up1.process_sample(x);
                let (s4_0, s4_1) = self.up2.process_sample(s2_0);
                let (s4_2, s4_3) = self.up2.process_sample(s2_1);

                let (s8_0, s8_1) = self.up3.process_sample(s4_0);
                let (s8_2, s8_3) = self.up3.process_sample(s4_1);
                let (s8_4, s8_5) = self.up3.process_sample(s4_2);
                let (s8_6, s8_7) = self.up3.process_sample(s4_3);

                let y8_0 = clip_sample(s8_0, mode, knee);
                let y8_1 = clip_sample(s8_1, mode, knee);
                let y8_2 = clip_sample(s8_2, mode, knee);
                let y8_3 = clip_sample(s8_3, mode, knee);
                let y8_4 = clip_sample(s8_4, mode, knee);
                let y8_5 = clip_sample(s8_5, mode, knee);
                let y8_6 = clip_sample(s8_6, mode, knee);
                let y8_7 = clip_sample(s8_7, mode, knee);

                let y4_0 = self.down3.process_pair(y8_0, y8_1);
                let y4_1 = self.down3.process_pair(y8_2, y8_3);
                let y4_2 = self.down3.process_pair(y8_4, y8_5);
                let y4_3 = self.down3.process_pair(y8_6, y8_7);

                let y2_0 = self.down2.process_pair(y4_0, y4_1);
                let y2_1 = self.down2.process_pair(y4_2, y4_3);
                self.down1.process_pair(y2_0, y2_1)
            }
        };

        self.filter_dc(y_clipped, dc_r)
    }
}

/// Applies non-linear clipping curves to a single audio sample.
#[inline(always)]
#[must_use]
pub fn clip_sample(x: f32, mode: SoftClipperMode, knee: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    match mode {
        SoftClipperMode::SoftKnee => {
            let k = knee.clamp(0.0, 0.99);
            let abs_x = x.abs();
            let sgn = if x < 0.0 { -1.0 } else { 1.0 };
            let w = 1.5 * (1.0 - k);
            if abs_x < k {
                x
            } else if abs_x < k + w {
                let delta = abs_x - k;
                let poly = k + delta - (delta * delta * delta) / (3.0 * w * w);
                sgn * poly
            } else {
                sgn
            }
        }
        SoftClipperMode::HardKnee => x.clamp(-1.0, 1.0),
        SoftClipperMode::AnalogTape => {
            let sat = (x + 0.05 * x * x).fast_tanh();
            sat * 0.95
        }
        SoftClipperMode::GermaniumDiode => {
            if x >= 0.0 {
                x / (1.0 + 1.2 * x)
            } else {
                let neg_x = -x;
                -(neg_x / (1.0 + 0.4 * neg_x))
            }
        }
    }
}

/// Oversampled Polynomial Soft Clipper Node.
/// Provides pristine, low-aliasing analog saturation, cubic soft-knee clipping,
/// and master bus peak limiting preparation with 4x polyphase HIIR filtering.
#[derive(Debug)]
#[audio_node]
#[node(name = "SoftClipper", doc = "docs/modules/soft_clipper.md", effect)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    drive(
        Audio,
        Control,
        default = 1.0,
        min = 0.1,
        max = 32.0,
        doc = "Input drive gain factor"
    ),
    knee(
        Audio,
        Control,
        default = 0.6,
        min = 0.0,
        max = 0.99,
        doc = "Soft-knee inflection threshold (0.0=soft, 1.0=hard)"
    ),
    threshold(
        Audio,
        Control,
        default = 1.0,
        min = 0.1,
        max = 1.0,
        doc = "Clipping ceiling threshold level"
    ),
    mode(
        Control,
        default = 0.0,
        min = 0.0,
        max = 3.0,
        doc = "Clipper mode: 0=SoftKnee, 1=HardKnee, 2=AnalogTape, 3=GermaniumDiode"
    ),
    oversample(
        Control,
        default = 2.0,
        min = 0.0,
        max = 3.0,
        doc = "Oversampling rate: 0=1x, 1=2x, 2=4x (default), 3=8x"
    ),
    post_gain(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 4.0,
        doc = "Output make-up gain"
    ),
    mix(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Dry / Wet mix ratio"
    )
)]
#[outputs(out(Audio, required, doc = "Soft-clipped stereo audio output"))]
pub struct SoftClipperNode {
    pub channels: [ChannelOversampler; MAX_CHANNELS],
    pub sample_rate: f32,
    pub smoothed_drive: f32,
    pub smoothed_thresh: f32,
    pub smoothed_post_gain: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
}

impl Default for SoftClipperNode {
    fn default() -> Self {
        Self {
            drive: 1.0,
            knee: 0.6,
            threshold: 1.0,
            mode: 0.0,
            oversample: 2.0,
            post_gain: 1.0,
            mix: 1.0,
            channels: [ChannelOversampler::default(); MAX_CHANNELS],
            sample_rate: DEFAULT_SAMPLE_RATE,
            smoothed_drive: 1.0,
            smoothed_thresh: 1.0,
            smoothed_post_gain: 1.0,
            smoothed_mix: 1.0,
            smoother_initialized: false,
        }
    }
}

impl SoftClipperNode {
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.oversample < 0.5 {
            0
        } else if self.oversample < 1.5 {
            2
        } else if self.oversample < 2.5 {
            3
        } else {
            4
        }
    }

    pub fn reset_impl(&mut self) {
        for ch in &mut self.channels {
            *ch = ChannelOversampler::default();
        }
        self.smoother_initialized = false;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    #[inline]
    fn clip_4x_buffer(buf: &mut [f32], mode: SoftClipperMode, knee: f32) {
        match mode {
            SoftClipperMode::HardKnee => {
                let lo = wide::f32x8::splat(-1.0);
                let hi = wide::f32x8::splat(1.0);
                let (chunks, rem) = buf.as_chunks_mut::<8>();
                for ch in chunks {
                    let x = wide::f32x8::from(*ch);
                    let finite = x.abs().simd_lt(wide::f32x8::INFINITY);
                    let clamped = (finite & x).max(lo).min(hi);
                    *ch = clamped.into();
                }
                for s in rem {
                    *s = clip_sample(*s, mode, knee);
                }
            }
            SoftClipperMode::SoftKnee => {
                let k = knee.clamp(0.0, 0.99);
                let w = 1.5 * (1.0 - k);
                let inv_3w2 = 1.0 / (3.0 * w * w);
                let k_vec = wide::f32x8::splat(k);
                let kw_vec = wide::f32x8::splat(k + w);
                let inv_vec = wide::f32x8::splat(inv_3w2);
                let one = wide::f32x8::ONE;
                let (chunks, rem) = buf.as_chunks_mut::<8>();
                for ch in chunks {
                    let raw_x = wide::f32x8::from(*ch);
                    let x = raw_x.abs().simd_lt(wide::f32x8::INFINITY) & raw_x;
                    let abs_x = x.abs();
                    let sgn = x.simd_lt(wide::f32x8::ZERO).select(-one, one);
                    let delta = (abs_x - k_vec).max(wide::f32x8::ZERO);
                    let poly = sgn * (k_vec + delta - delta * delta * delta * inv_vec);
                    let saturated = abs_x.simd_lt(kw_vec).select(poly, sgn);
                    let out = abs_x.simd_lt(k_vec).select(x, saturated);
                    *ch = out.into();
                }
                for s in rem {
                    *s = clip_sample(*s, mode, knee);
                }
            }
            SoftClipperMode::AnalogTape | SoftClipperMode::GermaniumDiode => {
                for s in buf {
                    *s = clip_sample(*s, mode, knee);
                }
            }
        }
    }

    fn process_stereo_4x_blocks(
        &mut self,
        raw_in: &[f32],
        raw_out: &mut [f32],
        frames: usize,
        targets: (f32, f32, f32, f32),
        mode: SoftClipperMode,
        coeffs: (f32, f32, f32),
    ) {
        let (drive_val, thresh_val, post_gain_val, mix_val) = targets;
        let (smooth_alpha, knee_val, dc_r) = coeffs;
        let mut scaled_1x = [0.0_f32; STEREO_OS_CHUNK_FRAMES * 2];
        let mut dry_1x = [0.0_f32; STEREO_OS_CHUNK_FRAMES * 2];
        let mut buf_2x = [0.0_f32; STEREO_OS_CHUNK_FRAMES * 4];
        let mut buf_4x = [0.0_f32; STEREO_OS_CHUNK_FRAMES * 8];
        let mut post_scale = [0.0_f32; STEREO_OS_CHUNK_FRAMES];
        let mut mix_ramp = [0.0_f32; STEREO_OS_CHUNK_FRAMES];

        let mut offset = 0;
        while offset < frames {
            let chunk = (frames - offset).min(STEREO_OS_CHUNK_FRAMES);
            let mut needs_dry = false;
            let mut needs_wet = false;

            for j in 0..chunk {
                self.smoothed_drive += smooth_alpha * (drive_val - self.smoothed_drive);
                if (drive_val - self.smoothed_drive).abs() < SMOOTHER_SNAP_EPSILON {
                    self.smoothed_drive = drive_val;
                }
                self.smoothed_thresh += smooth_alpha * (thresh_val - self.smoothed_thresh);
                if (thresh_val - self.smoothed_thresh).abs() < SMOOTHER_SNAP_EPSILON {
                    self.smoothed_thresh = thresh_val;
                }
                self.smoothed_post_gain += smooth_alpha * (post_gain_val - self.smoothed_post_gain);
                if (post_gain_val - self.smoothed_post_gain).abs() < SMOOTHER_SNAP_EPSILON {
                    self.smoothed_post_gain = post_gain_val;
                }
                self.smoothed_mix += smooth_alpha * (mix_val - self.smoothed_mix);
                if (mix_val - self.smoothed_mix).abs() < SMOOTHER_SNAP_EPSILON {
                    self.smoothed_mix = mix_val;
                }

                let cur_thresh = self.smoothed_thresh.max(0.01);
                let in_scale = self.smoothed_drive / cur_thresh;
                post_scale[j] = cur_thresh * self.smoothed_post_gain;
                let cur_mix = self.smoothed_mix;
                mix_ramp[j] = cur_mix;
                if cur_mix < WET_ONLY_MIX_THRESHOLD {
                    needs_dry = true;
                }
                if cur_mix > DRY_ONLY_MIX_THRESHOLD {
                    needs_wet = true;
                }

                let src_idx = (offset + j) * 2;
                let dl = raw_in[src_idx];
                let dr = raw_in[src_idx + 1];
                dry_1x[j * 2] = dl;
                dry_1x[j * 2 + 1] = dr;
                scaled_1x[j * 2] = dl * in_scale;
                scaled_1x[j * 2 + 1] = dr * in_scale;
            }

            let [ch_l, ch_r] = &mut self.channels;
            if needs_wet {
                PolyphaseIirUpsampler::process_stereo_interleaved(
                    &mut ch_l.up1,
                    &mut ch_r.up1,
                    &scaled_1x[..chunk * 2],
                    &mut buf_2x[..chunk * 4],
                    chunk,
                );
                PolyphaseIirUpsampler::process_stereo_interleaved(
                    &mut ch_l.up2,
                    &mut ch_r.up2,
                    &buf_2x[..chunk * 4],
                    &mut buf_4x[..chunk * 8],
                    chunk * 2,
                );
                Self::clip_4x_buffer(&mut buf_4x[..chunk * 8], mode, knee_val);
                PolyphaseIirDownsampler::process_stereo_interleaved(
                    &mut ch_l.down2,
                    &mut ch_r.down2,
                    &buf_4x[..chunk * 8],
                    &mut buf_2x[..chunk * 4],
                    chunk * 2,
                );
                PolyphaseIirDownsampler::process_stereo_interleaved(
                    &mut ch_l.down1,
                    &mut ch_r.down1,
                    &buf_2x[..chunk * 4],
                    &mut scaled_1x[..chunk * 2],
                    chunk,
                );
            }

            if needs_dry {
                PolyphaseIirUpsampler::process_stereo_interleaved(
                    &mut ch_l.dry_up1,
                    &mut ch_r.dry_up1,
                    &dry_1x[..chunk * 2],
                    &mut buf_2x[..chunk * 4],
                    chunk,
                );
                PolyphaseIirUpsampler::process_stereo_interleaved(
                    &mut ch_l.dry_up2,
                    &mut ch_r.dry_up2,
                    &buf_2x[..chunk * 4],
                    &mut buf_4x[..chunk * 8],
                    chunk * 2,
                );
                PolyphaseIirDownsampler::process_stereo_interleaved(
                    &mut ch_l.dry_down2,
                    &mut ch_r.dry_down2,
                    &buf_4x[..chunk * 8],
                    &mut buf_2x[..chunk * 4],
                    chunk * 2,
                );
                PolyphaseIirDownsampler::process_stereo_interleaved(
                    &mut ch_l.dry_down1,
                    &mut ch_r.dry_down1,
                    &buf_2x[..chunk * 4],
                    &mut dry_1x[..chunk * 2],
                    chunk,
                );
            }

            let mut dcx_l = ch_l.dc_x1;
            let mut dcy_l = ch_l.dc_y1;
            let mut dcx_r = ch_r.dc_x1;
            let mut dcy_r = ch_r.dc_y1;

            for j in 0..chunk {
                let dst_idx = (offset + j) * 2;
                let cur_mix = mix_ramp[j];
                if cur_mix <= DRY_ONLY_MIX_THRESHOLD {
                    raw_out[dst_idx] = dry_1x[j * 2];
                    raw_out[dst_idx + 1] = dry_1x[j * 2 + 1];
                    continue;
                }
                let ps = post_scale[j];
                let xl = scaled_1x[j * 2];
                let yl = xl - dcx_l + dc_r * dcy_l;
                dcx_l = xl;
                dcy_l = yl;

                let xr = scaled_1x[j * 2 + 1];
                let yr = xr - dcx_r + dc_r * dcy_r;
                dcx_r = xr;
                dcy_r = yr;

                let wet_l = yl * ps;
                let wet_r = yr * ps;
                if cur_mix >= WET_ONLY_MIX_THRESHOLD {
                    raw_out[dst_idx] = wet_l;
                    raw_out[dst_idx + 1] = wet_r;
                } else {
                    let dl = dry_1x[j * 2];
                    let dr = dry_1x[j * 2 + 1];
                    raw_out[dst_idx] = dl + cur_mix * (wet_l - dl);
                    raw_out[dst_idx + 1] = dr + cur_mix * (wet_r - dr);
                }
            }
            ch_l.dc_x1 = dcx_l;
            ch_l.dc_y1 = crate::dsp::zdf_ladder::flush_denormal(dcy_l);
            ch_r.dc_x1 = dcx_r;
            ch_r.dc_y1 = crate::dsp::zdf_ladder::flush_denormal(dcy_r);

            offset += chunk;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: SoftClipperNodeInputs,
        outputs: &mut SoftClipperNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let in_buf = inputs.r#in;
        let channels = in_buf
            .as_ref()
            .map_or_else(|| context.channels.max(2), |b| b.channels().max(2))
            .min(MAX_CHANNELS);
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > 0.1 {
            self.sample_rate = ctx_sr;
        }
        let sr = self.sample_rate.max(1000.0);

        let drive_val = inputs.drive.base().clamp(0.01, 64.0);
        let knee_val = inputs.knee.base().clamp(0.0, 0.99);
        let thresh_val = inputs.threshold.base().clamp(0.01, 1.0);
        let mode_val = inputs.mode.base();
        let os_val = inputs.oversample.base();
        self.oversample = os_val;
        let post_gain_val = inputs.post_gain.base().clamp(0.0, 16.0);
        let mix_val = inputs.mix.base().clamp(0.0, 1.0);

        let mode = SoftClipperMode::from(mode_val);
        let oversample = ClipperOversample::from(os_val);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.0025 * sr))).clamp(0.0, 1.0);

        if !self.smoother_initialized {
            self.smoothed_drive = drive_val;
            self.smoothed_thresh = thresh_val;
            self.smoothed_post_gain = post_gain_val;
            self.smoothed_mix = mix_val;
            self.smoother_initialized = true;
        }

        let dc_r = 1.0 - (2.0 * PI * DC_CUTOFF_HZ / sr.max(1000.0));

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        if let Some(mut in_audio) = in_buf {
            in_audio.bake_gain();
            let raw_in = in_audio.as_raw();
            let in_chans = in_audio.channels();

            if channels == 2
                && in_chans == 2
                && oversample == ClipperOversample::X4
                && raw_in.len() >= frames * 2
                && raw_out.len() >= frames * 2
            {
                self.process_stereo_4x_blocks(
                    raw_in,
                    raw_out,
                    frames,
                    (drive_val, thresh_val, post_gain_val, mix_val),
                    mode,
                    (smooth_alpha, knee_val, dc_r),
                );
                pool.return_audio_buffer(in_audio);
                outputs.set_out(out_buffer, pool);
                return;
            }

            for i in 0..frames {
                self.smoothed_drive += smooth_alpha * (drive_val - self.smoothed_drive);
                self.smoothed_thresh += smooth_alpha * (thresh_val - self.smoothed_thresh);
                self.smoothed_post_gain += smooth_alpha * (post_gain_val - self.smoothed_post_gain);
                self.smoothed_mix += smooth_alpha * (mix_val - self.smoothed_mix);

                let cur_drive = self.smoothed_drive;
                let cur_thresh = self.smoothed_thresh.max(0.01);
                let inv_thresh = 1.0 / cur_thresh;
                let cur_post = self.smoothed_post_gain;
                let cur_mix = self.smoothed_mix;

                for ch in 0..channels {
                    let state = &mut self.channels[ch];
                    let in_ch = ch.min(in_chans.saturating_sub(1));
                    let dry_in = raw_in[i * in_chans + in_ch];
                    if cur_mix >= WET_ONLY_MIX_THRESHOLD {
                        let x_scaled = dry_in * cur_drive * inv_thresh;
                        let clipped =
                            state.process_sample(x_scaled, mode, knee_val, oversample, dc_r);
                        raw_out[i * channels + ch] = clipped * cur_thresh * cur_post;
                    } else if cur_mix <= DRY_ONLY_MIX_THRESHOLD {
                        raw_out[i * channels + ch] = state.process_dry_sample(dry_in, oversample);
                    } else {
                        let x_scaled = dry_in * cur_drive * inv_thresh;
                        let clipped =
                            state.process_sample(x_scaled, mode, knee_val, oversample, dc_r);
                        let dry = state.process_dry_sample(dry_in, oversample);
                        let wet = clipped * cur_thresh * cur_post;
                        raw_out[i * channels + ch] = dry + cur_mix * (wet - dry);
                    }
                }
            }
            pool.return_audio_buffer(in_audio);
        }

        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
pub mod tests {
    use alloc::{vec, vec::Vec};
    use core::f32::consts::PI;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_soft_clipper_intermodulation_aliasing_suppressed_below_75db() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);
        let sr = 48000.0f32;

        let mut node = SoftClipperNode {
            sample_rate: sr,
            ..Default::default()
        };

        let block_size = 256;
        let num_blocks = 32; // 8192 samples total
        let mut out_samples = Vec::new();

        for block_idx in 0..num_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            let raw = in_buf.as_raw_mut();
            for (i, s) in raw.iter_mut().enumerate().take(block_size) {
                let sample_idx = block_idx * block_size + i;
                let t = sample_idx as f32 / sr;
                // Dual high-amplitude sinusoids at 18 kHz and 19 kHz (amplitude 0.5 each = 1.0 peak)
                let s_18k = (2.0 * PI * 18000.0 * t).sin() * 0.5;
                let s_19k = (2.0 * PI * 19000.0 * t).sin() * 0.5;
                *s = s_18k + s_19k;
            }

            // Push +6.02 dB into clip (drive = 2.0), oversample = 2.0 (4x)
            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(2.0), // drive = 2.0 (+6 dB)
                DataValue::Control(0.6), // knee = 0.6
                DataValue::Control(1.0), // threshold = 1.0
                DataValue::Control(0.0), // mode = 0 (SoftKnee)
                DataValue::Control(2.0), // oversample = 2 (4x)
                DataValue::Control(1.0), // post_gain = 1.0
                DataValue::Control(1.0), // mix = 1.0
            ]);

            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("Expected audio output");
            };

            out_samples.extend_from_slice(out_buf.as_raw());
        }

        // Measure steady-state foldback aliasing in [20 Hz .. 10 kHz]
        let warmup = 1024;
        let steady_state = &out_samples[warmup..];
        let n_samples = steady_state.len() as f32;

        let mut win_sum = 0.0f32;
        let mut window = Vec::with_capacity(steady_state.len());
        for i in 0..steady_state.len() {
            // Blackman-Harris 4-term window to eliminate spectral sidelobe leakage (-92 dB)
            let a0 = 0.35875;
            let a1 = 0.48829;
            let a2 = 0.14128;
            let a3 = 0.01168;
            let phi = 2.0 * PI * (i as f32) / n_samples;
            let w = a0 - a1 * phi.cos() + a2 * (2.0 * phi).cos() - a3 * (3.0 * phi).cos();
            window.push(w);
            win_sum += w;
        }

        // Measure foldback aliasing across [20 Hz .. 10 kHz] using probe frequencies between IMD harmonic lines
        let mut max_aliased_power = 0.0f32;
        for &freq in &[
            150.0f32, 350.0, 750.0, 1450.0, 2350.0, 3650.0, 5450.0, 7250.0, 8850.0,
        ] {
            let mut cos_acc = 0.0f32;
            let mut sin_acc = 0.0f32;
            let w = 2.0 * PI * freq / sr;
            for (i, &s) in steady_state.iter().enumerate() {
                let win = window[i];
                cos_acc += s * win * (w * i as f32).cos();
                sin_acc += s * win * (w * i as f32).sin();
            }
            let mag = cos_acc.hypot(sin_acc) / win_sum;
            if mag > max_aliased_power {
                max_aliased_power = mag;
            }
        }

        let max_aliased_db = 20.0 * max_aliased_power.max(1e-12).log10();
        assert!(
            max_aliased_db <= -75.0,
            "Aliased foldback in [20 Hz .. 10 kHz] must be <= -75 dBFS, got {max_aliased_db:.2} dBFS"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
