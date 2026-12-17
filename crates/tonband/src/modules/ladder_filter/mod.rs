use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

#[cfg(feature = "simd")]
use crate::dsp::zdf_ladder::ZdfLadderSimd8;
use crate::{
    dsp::{
        ParameterSmoother,
        zdf_ladder::{
            DEFAULT_BASS_COMP, LADDER_INPUT_HEADROOM, LadderMode, ZdfLadderCoeffs, ZdfLadderKernel,
            flush_denormal,
        },
    },
    fast_math::FastMathExt,
    graph::{AudioBufferPool, DataValue, ProcessContext},
    resample::{Downsampler, OversampleMode, Upsampler},
};

const MIN_LADDER_CUTOFF_HZ: f32 = 10.0;
const MAX_LADDER_CUTOFF_HZ: f32 = 22_050.0;
const MAX_LADDER_RES: f32 = 4.0;
const MAX_LADDER_DRIVE: f32 = 10.0;
const MAX_FILTER_TYPE_INDEX: f32 = 5.0;
const DEFAULT_SAMPLE_RATE_HZ: f32 = 44_100.0;
const DEFAULT_STATE_CUTOFF_HZ: f32 = 1000.0;
const OVERSAMPLE_ON_THRESHOLD: f32 = 0.5;
const OVERSAMPLE_FACTOR: usize = 2;
const OVERSAMPLE_STEP_FRAC: f32 = 0.5;
const CV_MOD_NORMALIZED_THRESHOLD: f32 = 1.05;
const CV_MOD_OCTAVE_SPAN: f32 = 3.0;
const BYPASS_OPEN_CUTOFF_HZ: f32 = 19_950.0;
const BYPASS_PARAM_EPSILON: f32 = 1.0e-4;
const STATE_SETTLED_EPSILON: f32 = 1.0e-9;
const SETTLED_OVERSAMPLE_SILENCE_FRAMES: usize = 64;
const OPEN_ENTRY_XFADE_FRAMES: usize = 16;
const OPEN_PRIME_SAMPLE_CLAMP: f32 = 2.0;
const OPEN_NYQUIST_FRACTION: f32 = 0.45;
const MAX_CUTOFF_NYQUIST_RATIO: f32 = 0.49;
#[cfg(feature = "simd")]
const SIMD_LANES: usize = 8;
const STEREO_CHANNELS: usize = 2;
const PARAM_CUTOFF: &str = "cutoff";
const PARAM_FILTER_CUTOFF: &str = "filter_cutoff";
const PARAM_RES: &str = "res";
const PARAM_RESONANCE: &str = "resonance";
const PARAM_FILTER_RES: &str = "filter_res";
const PARAM_FILTER_RESONANCE: &str = "filter_resonance";
const PARAM_DRIVE: &str = "drive";
const PARAM_DRV: &str = "drv";
const PARAM_OVERSAMPLE: &str = "oversample";
const PARAM_FILTER_TYPE: &str = "filter_type";
const PARAM_TYPE: &str = "type";
const PARAM_BASS_COMP: &str = "bass_comp";
const PARAM_COMPENSATION: &str = "compensation";
const PARAM_BASS: &str = "bass";
const PARAM_IDX_CUTOFF: u32 = 0;
const PARAM_IDX_RESONANCE: u32 = 1;
const PARAM_IDX_DRIVE: u32 = 2;
const PARAM_IDX_OVERSAMPLE: u32 = 3;
const PARAM_IDX_FILTER_TYPE: u32 = 4;
const PARAM_IDX_BASS_COMP: u32 = 5;
const EMBEDDED_BUILD: bool = cfg!(any(target_os = "none", feature = "embedded-dsp"));
const DEFAULT_MAX_CHANNELS: usize = if EMBEDDED_BUILD { 2 } else { 8 };
const DEFAULT_SCRATCH_CAPACITY: usize = if EMBEDDED_BUILD { 0 } else { 8_192 };
const DEFAULT_OVERSAMPLE: f32 = if EMBEDDED_BUILD { 0.0 } else { 1.0 };
const LADDER_CUTOFF_SMOOTHING_SECS: f32 = 0.005;
const LADDER_PARAM_SMOOTHING_SECS: f32 = 0.012;
const OCTAVE_SETTLE_LN: f32 = 1.0e-4 * core::f32::consts::LN_2;
const LADDER_COEFF_UPDATE_FRAMES: usize = 8;

#[inline]
fn gather_mono_channel(interleaved: &[f32], ch: usize, channels: usize, dst: &mut [f32]) {
    for (i, sample) in dst.iter_mut().enumerate() {
        *sample = interleaved.get(i * channels + ch).copied().unwrap_or(0.0);
    }
}

#[inline]
fn scatter_mono_channel(src: &[f32], ch: usize, channels: usize, interleaved: &mut [f32]) {
    for (i, &sample) in src.iter().enumerate() {
        if let Some(dst) = interleaved.get_mut(i * channels + ch) {
            *dst = sample;
        }
    }
}

struct FilterCoreParams<'a> {
    oversample: bool,
    proc_sr: f32,
    max_fc: f32,
    has_audio_rate: bool,
    cutoff: (Option<&'a [f32]>, usize),
    res: (Option<&'a [f32]>, usize),
    drive: (Option<&'a [f32]>, usize),
    drive_is_relative_slice: bool,
    base_drive: f32,
    coeffs: ZdfLadderCoeffs,
}

#[derive(Debug)]
#[audio_node]
#[node(
    name = "LadderFilter",
    doc = "docs/modules/ladder_filter.md",
    bypassable,
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    sidechain(Audio, doc = "Sidechain Key Input"),
    cutoff(
        Audio,
        Control,
        min = 10.0,
        max = 22050.0,
        default = 22050.0,
        unit = "Hz",
        doc = "Cutoff Frequency (Hz)"
    ),
    res(
        Audio,
        Control,
        min = 0.0,
        max = 4.0,
        default = 0.0,
        doc = "Resonance (0.0 - 4.0)"
    ),
    drive(
        Audio,
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.0,
        doc = "Drive (Input Saturation)"
    ),
    oversample(
        Control,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Oversampling (0=Off, 1=On)"
    ),
    filter_type(
        Control,
        min = 0.0,
        max = 5.0,
        default = 0.0,
        doc = "Filter Type (0=LP24, 1=HP24, 2=BP24, 3=Notch, 4=LP12, 5=LP18)"
    )
)]
#[outputs(out(Audio, required, doc = "Filtered Output"))]
/// A classic 4-pole transistor ladder filter with implicit Zero-Delay Feedback (ZDF).
///
/// Uses analytical Newton-Raphson saturation and polyphase half-band oversampling,
/// and supports audio-rate modulation of cutoff and resonance.
pub struct LadderFilterNode {
    #[parameter(
        label = "Cutoff",
        min = 10.0,
        max = 22050.0,
        default = 22050.0,
        unit = "Hz"
    )]
    pub cutoff: f32,
    #[parameter(label = "Resonance", min = 0.0, max = 4.0, default = 0.0)]
    pub res: f32,
    #[parameter(label = "Filter Type", min = 0.0, max = 5.0, default = 0.0)]
    pub filter_type: f32,
    pub drive: f32,
    pub oversample: f32,
    pub oversample_mode: OversampleMode,
    #[parameter(label = "Bass Compensation", min = 0.0, max = 1.0, default = 0.5)]
    pub bass_comp: f32,
    states: Vec<ZdfLadderKernel>,
    sample_rate: f32,
    input_upsamplers: Vec<Upsampler>,
    output_downsamplers: Vec<Downsampler>,
    scratch_1: Vec<f32>,
    scratch_2: Vec<f32>,
    pub cutoff_smoother: ParameterSmoother,
    pub res_smoother: ParameterSmoother,
    pub drive_smoother: ParameterSmoother,
    smoothing_rate: f32,
    pub base_cutoff_hz: f32,
    unmodulated_drive: f32,
    last_audio_drive: Option<f32>,
    silent_oversample_frames: usize,
    was_open_passthrough: bool,
}

impl Default for LadderFilterNode {
    fn default() -> Self {
        Self {
            cutoff: MAX_LADDER_CUTOFF_HZ,
            res: 0.0,
            filter_type: 0.0,
            drive: 0.0,
            oversample: DEFAULT_OVERSAMPLE,
            oversample_mode: OversampleMode::MinimumPhaseIir,
            bass_comp: DEFAULT_BASS_COMP,
            states: vec![ZdfLadderKernel::new(); DEFAULT_MAX_CHANNELS],
            sample_rate: DEFAULT_SAMPLE_RATE_HZ,
            input_upsamplers: vec![Upsampler::new(); DEFAULT_MAX_CHANNELS],
            output_downsamplers: vec![Downsampler::new(); DEFAULT_MAX_CHANNELS],
            scratch_1: vec![0.0; DEFAULT_SCRATCH_CAPACITY],
            scratch_2: vec![0.0; DEFAULT_SCRATCH_CAPACITY],
            cutoff_smoother: ParameterSmoother::new_with_time_constant_f32(
                MAX_LADDER_CUTOFF_HZ,
                LADDER_CUTOFF_SMOOTHING_SECS,
                DEFAULT_SAMPLE_RATE_HZ,
            ),
            res_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.0,
                LADDER_PARAM_SMOOTHING_SECS,
                DEFAULT_SAMPLE_RATE_HZ,
            ),
            drive_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.0,
                LADDER_PARAM_SMOOTHING_SECS,
                DEFAULT_SAMPLE_RATE_HZ,
            ),
            smoothing_rate: 0.0,
            base_cutoff_hz: MAX_LADDER_CUTOFF_HZ,
            unmodulated_drive: 0.0,
            last_audio_drive: None,
            silent_oversample_frames: SETTLED_OVERSAMPLE_SILENCE_FRAMES,
            was_open_passthrough: false,
        }
    }
}

impl LadderFilterNode {
    fn resize_channel_banks(&mut self, channels: usize) {
        let m = self.oversample_mode;
        self.states.resize(channels, ZdfLadderKernel::new());
        self.input_upsamplers
            .resize_with(channels, || Upsampler::new_with_mode(m));
        self.output_downsamplers
            .resize_with(channels, || Downsampler::new_with_mode(m));
    }

    /// Pre-allocates internal state and retunes smoothers for `sample_rate` and `max_frames`.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let base_sr = super::filter_selection::sample_rate_f32(sample_rate, DEFAULT_SAMPLE_RATE_HZ);
        self.sample_rate = base_sr;
        let os_mult = if self.oversample > OVERSAMPLE_ON_THRESHOLD {
            OVERSAMPLE_FACTOR as f32
        } else {
            1.0
        };
        let proc_sr = (base_sr * os_mult).max(1.0);
        self.cutoff_smoother
            .set_alpha_from_time_constant_f32(LADDER_CUTOFF_SMOOTHING_SECS, proc_sr);
        self.res_smoother
            .set_alpha_from_time_constant_f32(LADDER_PARAM_SMOOTHING_SECS, proc_sr);
        self.drive_smoother
            .set_alpha_from_time_constant_f32(LADDER_PARAM_SMOOTHING_SECS, proc_sr);
        // Keep `smoothing_rate = 0.0` so the first processed audio block snaps initial targets.
        self.smoothing_rate = 0.0;
        if self.states.len() < DEFAULT_MAX_CHANNELS {
            self.resize_channel_banks(DEFAULT_MAX_CHANNELS);
        }
        let max_req = max_frames * OVERSAMPLE_FACTOR;
        if (!EMBEDDED_BUILD || self.oversample > OVERSAMPLE_ON_THRESHOLD)
            && self.scratch_1.len() < max_req
        {
            self.scratch_1.resize(max_req, 0.0);
            self.scratch_2.resize(max_req, 0.0);
        }
    }
    pub fn reset_impl(&mut self) {
        self.states.fill(ZdfLadderKernel::new());
        self.input_upsamplers.iter_mut().for_each(Upsampler::reset);
        self.output_downsamplers
            .iter_mut()
            .for_each(Downsampler::reset);
        if let Some(prev) = self.last_audio_drive
            && self.drive.to_bits() == prev.to_bits()
        {
            self.drive = self.unmodulated_drive;
        }
        self.last_audio_drive = None;
        self.cutoff_smoother.set_immediate(self.cutoff);
        self.res_smoother.set_immediate(self.res);
        self.drive_smoother.set_immediate(self.drive);
        (self.smoothing_rate, self.was_open_passthrough) = (0.0, false);
        self.silent_oversample_frames = SETTLED_OVERSAMPLE_SILENCE_FRAMES;
    }
    /// Returns the first two stage integrator states `(s1, s2)` for `channel`.
    #[must_use]
    pub fn integrator_states(&self, channel: usize) -> (f32, f32) {
        self.states
            .get(channel)
            .map_or((0.0, 0.0), |st| (st.s1, st.s2))
    }
    /// Returns the Plugin Delay Compensation (PDC) latency in base-rate samples.
    #[must_use]
    pub const fn get_latency(&self) -> u32 {
        self.latency_samples_impl()
    }
    /// Returns the oversampling group-delay latency in base-rate samples.
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.oversample > OVERSAMPLE_ON_THRESHOLD {
            self.oversample_mode.latency_samples(OVERSAMPLE_FACTOR)
        } else {
            0
        }
    }
    /// Updates the oversampling filter topology (`MinimumPhaseIir` or `LinearPhaseFir`).
    pub fn set_oversample_mode(&mut self, mode: OversampleMode) {
        self.oversample_mode = mode;
        self.input_upsamplers
            .iter_mut()
            .for_each(|u| u.set_mode(mode));
        self.output_downsamplers
            .iter_mut()
            .for_each(|d| d.set_mode(mode));
    }
    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        match name {
            PARAM_CUTOFF | PARAM_FILTER_CUTOFF => {
                let c = v.clamp(MIN_LADDER_CUTOFF_HZ, MAX_LADDER_CUTOFF_HZ);
                (self.cutoff, self.base_cutoff_hz) = (c, c);
            }
            PARAM_RES | PARAM_RESONANCE | PARAM_FILTER_RES | PARAM_FILTER_RESONANCE => {
                self.res = v.clamp(0.0, MAX_LADDER_RES);
            }
            PARAM_DRIVE | PARAM_DRV => {
                let c = v.clamp(0.0, MAX_LADDER_DRIVE);
                (self.drive, self.unmodulated_drive, self.last_audio_drive) = (c, c, None);
            }
            PARAM_OVERSAMPLE => self.oversample = v.clamp(0.0, 1.0),
            PARAM_TYPE | PARAM_FILTER_TYPE => {
                self.filter_type = v.clamp(0.0, MAX_FILTER_TYPE_INDEX);
            }
            PARAM_BASS_COMP | PARAM_COMPENSATION | PARAM_BASS => {
                self.bass_comp = v.clamp(0.0, 1.0);
            }
            _ => {}
        }
    }
    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let val = match name {
            PARAM_CUTOFF | PARAM_FILTER_CUTOFF => self.cutoff,
            PARAM_RES | PARAM_RESONANCE | PARAM_FILTER_RES | PARAM_FILTER_RESONANCE => self.res,
            PARAM_DRIVE | PARAM_DRV => self.drive,
            PARAM_OVERSAMPLE => self.oversample,
            PARAM_FILTER_TYPE | PARAM_TYPE => self.filter_type,
            PARAM_BASS_COMP | PARAM_COMPENSATION | PARAM_BASS => self.bass_comp,
            _ => return None,
        };
        Some(DataValue::Control(val))
    }
    #[inline(always)]
    fn sample_mod_buffer(
        (buf_opt, channels): (Option<&[f32]>, usize),
        frame_idx: usize,
        os: bool,
    ) -> f32 {
        let Some(b) = buf_opt else { return 0.0 };
        let stride = channels.max(1);
        let in_frames = b.len() / stride;
        if in_frames == 0 {
            return 0.0;
        }
        let max_f = in_frames - 1;
        if os {
            let t = frame_idx as f32 * OVERSAMPLE_STEP_FRAC;
            let i0 = (t as usize).min(max_f);
            let i1 = (i0 + 1).min(max_f);
            let v0 = b.get(i0 * stride).copied().unwrap_or(0.0);
            let v1 = b.get(i1 * stride).copied().unwrap_or(0.0);
            v0 + (v1 - v0) * (t - (t as usize) as f32)
        } else {
            b.get(frame_idx.min(max_f) * stride).copied().unwrap_or(0.0)
        }
    }
    #[inline(always)]
    fn resolve_drive_at(
        drive: (Option<&[f32]>, usize),
        frame_idx: usize,
        oversample: bool,
        is_relative: bool,
        base_drive: f32,
    ) -> f32 {
        let raw = Self::sample_mod_buffer(drive, frame_idx, oversample);
        let drv = if !raw.is_finite() {
            base_drive
        } else if is_relative {
            base_drive + raw * MAX_LADDER_DRIVE
        } else {
            raw
        };
        drv.clamp(0.0, MAX_LADDER_DRIVE)
    }
    #[inline(always)]
    fn compute_audio_rate_coeffs(
        &self,
        frame_idx: usize,
        p: &FilterCoreParams<'_>,
        (base_cutoff, base_res): (f32, f32),
        input_gain_sqrt: f32,
    ) -> ZdfLadderCoeffs {
        let fc_mod = Self::sample_mod_buffer(p.cutoff, frame_idx, p.oversample);
        let res_mod = Self::sample_mod_buffer(p.res, frame_idx, p.oversample);
        let fc = if p.max_fc < MIN_LADDER_CUTOFF_HZ {
            p.max_fc
        } else if fc_mod.abs() <= CV_MOD_NORMALIZED_THRESHOLD {
            let scaled = base_cutoff * (fc_mod * CV_MOD_OCTAVE_SPAN).fast_exp2();
            (if scaled.is_nan() { base_cutoff } else { scaled })
                .clamp(MIN_LADDER_CUTOFF_HZ, p.max_fc)
        } else {
            fc_mod.clamp(MIN_LADDER_CUTOFF_HZ, p.max_fc)
        };
        let res = if (base_res + res_mod).is_nan() {
            base_res
        } else {
            base_res + res_mod
        };
        let eff_gain_sqrt = p.drive.0.map_or(input_gain_sqrt, |buf| {
            let drv = Self::resolve_drive_at(
                (Some(buf), p.drive.1),
                frame_idx,
                p.oversample,
                p.drive_is_relative_slice,
                p.base_drive,
            );
            (1.0 + drv).fast_sqrt()
        });
        let g = crate::fast_math::fast_tan_for_filter(fc, 1.0 / p.proc_sr);
        ZdfLadderCoeffs::from_g_and_k(
            g,
            res.clamp(0.0, MAX_LADDER_RES),
            eff_gain_sqrt,
            self.bass_comp,
        )
    }
    fn process_filter_core(
        &mut self,
        raw: &mut [f32],
        proc_frames: usize,
        channels: usize,
        mut params: FilterCoreParams<'_>,
    ) {
        let input_gain_sqrt = if params.has_audio_rate {
            let drive = self.drive_smoother.advance_n(proc_frames).max(0.0);
            (1.0 + drive).fast_sqrt()
        } else {
            params.coeffs.drive
        };
        let mode = LadderMode::from_index(self.filter_type.fast_round() as usize);

        #[cfg(feature = "simd")]
        if channels == SIMD_LANES && raw.len() >= proc_frames * SIMD_LANES {
            self.process_filter_core_simd8(raw, proc_frames, &mut params, input_gain_sqrt, mode);
            return;
        }

        if !params.has_audio_rate
            && channels == STEREO_CHANNELS
            && raw.len() >= proc_frames * STEREO_CHANNELS
        {
            let coeffs = params.coeffs;
            let [mut k0, mut k1] = [self.states[0], self.states[1]];
            k0.sanitize();
            k1.sanitize();
            for frame in raw[..proc_frames * STEREO_CHANNELS]
                .as_chunks_mut::<STEREO_CHANNELS>()
                .0
            {
                frame[0] = k0.process_sample_fast(frame[0], &coeffs, mode);
                frame[1] = k1.process_sample_fast(frame[1], &coeffs, mode);
            }
            k0.flush_states();
            k1.flush_states();
            (self.states[0], self.states[1]) = (k0, k1);
            return;
        }

        if !params.has_audio_rate && channels == 1 && raw.len() >= proc_frames {
            let coeffs = params.coeffs;
            let mut k0 = self.states[0];
            k0.sanitize();
            for sample in &mut raw[..proc_frames] {
                *sample = k0.process_sample_fast(*sample, &coeffs, mode);
            }
            k0.flush_states();
            self.states[0] = k0;
            return;
        }

        for i in 0..proc_frames {
            if params.has_audio_rate {
                let base_fc = self.advance_cutoff_log(1);
                let base_res = self.res_smoother.advance_n(1);
                params.coeffs = self.compute_audio_rate_coeffs(
                    i,
                    &params,
                    (base_fc, base_res),
                    input_gain_sqrt,
                );
            }
            for (ch, state) in self.states.iter_mut().enumerate().take(channels) {
                let idx = i * channels + ch;
                if idx < raw.len() {
                    raw[idx] = state.process_sample(raw[idx], &params.coeffs, mode);
                }
            }
        }
    }

    #[cfg(feature = "simd")]
    fn process_filter_core_simd8(
        &mut self,
        raw: &mut [f32],
        proc_frames: usize,
        params: &mut FilterCoreParams<'_>,
        input_gain_sqrt: f32,
        mode: LadderMode,
    ) {
        use wide::f32x8;

        for state in self.states.iter_mut().take(SIMD_LANES) {
            state.sanitize();
        }
        let kernels_arr: [ZdfLadderKernel; SIMD_LANES] = core::array::from_fn(|i| self.states[i]);
        let mut simd_kernel = ZdfLadderSimd8::from_kernels(&kernels_arr);

        for i in 0..proc_frames {
            if params.has_audio_rate {
                let base_fc = self.advance_cutoff_log(1);
                let base_res = self.res_smoother.advance_n(1);
                params.coeffs =
                    self.compute_audio_rate_coeffs(i, params, (base_fc, base_res), input_gain_sqrt);
            }
            let base = i * SIMD_LANES;
            let in_arr: [f32; SIMD_LANES] = core::array::from_fn(|lane| {
                let v = raw[base + lane];
                if v.is_finite() { v } else { 0.0 }
            });
            let out_arr: [f32; SIMD_LANES] = simd_kernel
                .process_sample(f32x8::from_array(in_arr), &params.coeffs, mode)
                .into();
            raw[base..base + SIMD_LANES].copy_from_slice(&out_arr);
        }
        simd_kernel.store_to_kernels(&mut self.states[..SIMD_LANES]);
    }

    /// Re-derives smoother coefficients when `proc_sr` changes, snapping on the first block.
    fn update_smoothing_rate(&mut self, proc_sr: f32) {
        if (self.smoothing_rate - proc_sr).abs() <= f32::EPSILON {
            return;
        }
        let first_block = self.smoothing_rate == 0.0;
        let sr = if proc_sr.is_finite() {
            proc_sr.max(1.0)
        } else {
            DEFAULT_SAMPLE_RATE_HZ
        };
        for (sm, tc_secs) in [
            (&mut self.cutoff_smoother, LADDER_CUTOFF_SMOOTHING_SECS),
            (&mut self.res_smoother, LADDER_PARAM_SMOOTHING_SECS),
            (&mut self.drive_smoother, LADDER_PARAM_SMOOTHING_SECS),
        ] {
            sm.set_alpha_from_time_constant_f32(tc_secs, sr);
            if first_block {
                sm.set_immediate(sm.target);
            }
        }
        self.smoothing_rate = proc_sr;
    }
    /// Advances `cutoff_smoother` geometrically in log-octave space while keeping `current`/`target` in Hz.
    fn advance_cutoff_log(&mut self, frames: usize) -> f32 {
        if !self.cutoff_smoother.target.is_finite() {
            self.cutoff_smoother.target = MIN_LADDER_CUTOFF_HZ;
        }
        if !self.cutoff_smoother.current.is_finite() {
            self.cutoff_smoother
                .set_immediate(self.cutoff_smoother.target);
            return self.cutoff_smoother.current;
        }
        if frames == 0 || self.cutoff_smoother.is_settled() {
            return self.cutoff_smoother.current;
        }
        let clamp_hz = |hz: f32| hz.clamp(MIN_LADDER_CUTOFF_HZ, MAX_LADDER_CUTOFF_HZ);
        let (cur, tgt) = (
            clamp_hz(self.cutoff_smoother.current),
            clamp_hz(self.cutoff_smoother.target),
        );
        let (mut base, mut exp, mut rem) = (1.0 - self.cutoff_smoother.alpha, frames, 1.0_f32);
        while exp > 0 {
            if exp & 1 == 1 {
                rem *= base;
            }
            base *= base;
            exp >>= 1;
        }
        let tgt_ln = libm::logf(tgt);
        let next_ln = tgt_ln + (libm::logf(cur) - tgt_ln) * rem;
        let next_hz = if (next_ln - tgt_ln).abs() < OCTAVE_SETTLE_LN {
            self.cutoff_smoother.target
        } else {
            clamp_hz(libm::expf(next_ln))
        };
        self.cutoff_smoother.current = if rem < 1.0 && next_hz == cur {
            self.cutoff_smoother.target
        } else {
            next_hz
        };
        self.cutoff_smoother.current
    }
    /// Computes smoothed ZDF coefficients after advancing smoothers by `frames` samples.
    fn smoothed_coeffs(&mut self, frames: usize, proc_sr: f32, max_fc: f32) -> ZdfLadderCoeffs {
        let smoothed_cutoff = self.advance_cutoff_log(frames);
        let smoothed_res = self.res_smoother.advance_n(frames);
        let drive = self.drive_smoother.advance_n(frames).max(0.0);
        let input_gain_sqrt = (1.0 + drive).fast_sqrt();
        let fc = smoothed_cutoff.clamp(MIN_LADDER_CUTOFF_HZ.min(max_fc), max_fc);
        let k = smoothed_res.clamp(0.0, MAX_LADDER_RES);
        let g = crate::fast_math::fast_tan_for_filter(fc, 1.0 / proc_sr);
        ZdfLadderCoeffs::from_g_and_k(g, k, input_gain_sqrt, self.bass_comp)
    }
    /// Filters `raw` with control-rate parameters, refreshing coefficients every `LADDER_COEFF_UPDATE_FRAMES` while gliding.
    fn process_smoothed(
        &mut self,
        raw: &mut [f32],
        proc_frames: usize,
        channels: usize,
        params: FilterCoreParams<'_>,
    ) {
        let gliding = self.cutoff_smoother.current != self.cutoff_smoother.target
            || self.res_smoother.current != self.res_smoother.target
            || self.drive_smoother.current != self.drive_smoother.target;
        let step = if gliding {
            LADDER_COEFF_UPDATE_FRAMES
        } else {
            proc_frames.max(1)
        };
        let mut start = 0;
        while start < proc_frames {
            let frames = step.min(proc_frames - start);
            let coeffs = self.smoothed_coeffs(frames, params.proc_sr, params.max_fc);
            let chunk = &mut raw[start * channels..(start + frames) * channels];
            let p = FilterCoreParams { coeffs, ..params };
            self.process_filter_core(chunk, frames, channels, p);
            start += frames;
        }
    }
    /// Updates control-rate parameters and smoother targets from `inputs`.
    fn update_control_parameters(&mut self, inputs: &LadderFilterNodeInputs) {
        let clamp_or =
            |v: f32, d: f32, lo: f32, hi: f32| if v.is_nan() { d } else { v.clamp(lo, hi) };
        if inputs.cutoff.is_constant() {
            let base = inputs.cutoff.base();
            self.cutoff = if base.is_nan() {
                MAX_LADDER_CUTOFF_HZ
            } else if base.abs() <= CV_MOD_NORMALIZED_THRESHOLD {
                (self.base_cutoff_hz * (base * CV_MOD_OCTAVE_SPAN).fast_exp2())
                    .clamp(MIN_LADDER_CUTOFF_HZ, MAX_LADDER_CUTOFF_HZ)
            } else {
                let clamped = base.clamp(MIN_LADDER_CUTOFF_HZ, MAX_LADDER_CUTOFF_HZ);
                self.base_cutoff_hz = clamped;
                clamped
            };
        }
        if inputs.res.is_constant() {
            self.res = clamp_or(inputs.res.base(), 0.0, 0.0, MAX_LADDER_RES);
        }
        if inputs.filter_type.is_constant() {
            self.filter_type = clamp_or(inputs.filter_type.base(), 0.0, 0.0, MAX_FILTER_TYPE_INDEX);
        }
        let d_bits = self.drive.to_bits();
        if inputs.drive.is_constant() {
            let next_drv = clamp_or(inputs.drive.base(), 0.0, 0.0, MAX_LADDER_DRIVE);
            let same =
                |p: f32| d_bits == p.to_bits() && inputs.drive.base().to_bits() == p.to_bits();
            if self.last_audio_drive.is_some_and(same) {
                self.drive = self.unmodulated_drive;
            } else {
                (self.drive, self.unmodulated_drive) = (next_drv, next_drv);
            }
            self.last_audio_drive = None;
        } else if self.last_audio_drive.is_none_or(|p| d_bits != p.to_bits()) {
            self.unmodulated_drive = clamp_or(self.drive, 0.0, 0.0, MAX_LADDER_DRIVE);
        }
        if inputs.oversample.is_constant() {
            self.oversample = clamp_or(inputs.oversample.base(), 1.0, 0.0, 1.0);
        }
        let sm_drive = if inputs.drive.is_constant() {
            self.drive
        } else {
            self.unmodulated_drive
        };
        self.cutoff_smoother.set_target(self.cutoff);
        self.res_smoother.set_target(self.res);
        self.drive_smoother.set_target(sm_drive);
    }
    /// Returns `true` when oversampling is enabled and backed by preallocated scratch (or stereo IIR in-place).
    #[inline]
    #[must_use]
    fn effective_oversample(&self, channels: usize, frames: usize) -> bool {
        if self.oversample <= OVERSAMPLE_ON_THRESHOLD {
            return false;
        }
        if !EMBEDDED_BUILD {
            return true;
        }
        let stereo_iir =
            channels == STEREO_CHANNELS && self.oversample_mode == OversampleMode::MinimumPhaseIir;
        let req = frames.saturating_mul(OVERSAMPLE_FACTOR);
        stereo_iir || (self.scratch_1.capacity() >= req && self.scratch_2.capacity() >= req)
    }
    /// Returns `true` when all 4 integrator stages across `channels` and any oversampler history are settled silent.
    #[inline]
    #[must_use]
    pub(crate) fn is_silent_settled(&self, channels: usize) -> bool {
        let oversample_settled = self.oversample <= OVERSAMPLE_ON_THRESHOLD
            || self.silent_oversample_frames >= SETTLED_OVERSAMPLE_SILENCE_FRAMES;
        oversample_settled
            && self.states.iter().take(channels).all(|st| {
                [st.s1, st.s2, st.s3, st.s4]
                    .into_iter()
                    .all(|s| s.abs() < STATE_SETTLED_EPSILON)
            })
    }
    /// Primes the 4 TPT ladder integrator stages to passband equilibrium (`0.5 * last_sample`).
    fn prime_open_equilibrium(
        &mut self,
        audio_in: &crate::graph::AudioBuffer,
        frames: usize,
        channels: usize,
    ) {
        if self.states.len() < channels {
            self.states.resize(channels, ZdfLadderKernel::new());
        }
        if frames == 0 || audio_in.is_silent() {
            self.states[..channels].fill(ZdfLadderKernel::new());
            return;
        }
        let (raw, last_base) = (audio_in.as_raw(), (frames - 1) * channels);
        for (ch, state) in self.states.iter_mut().take(channels).enumerate() {
            let s = raw.get(last_base + ch).copied().unwrap_or(0.0);
            let c = s.clamp(-OPEN_PRIME_SAMPLE_CLAMP, OPEN_PRIME_SAMPLE_CLAMP);
            let eq = if s.is_finite() {
                flush_denormal(c * LADDER_INPUT_HEADROOM)
            } else {
                0.0
            };
            (*state) = ZdfLadderKernel {
                s1: eq,
                s2: eq,
                s3: eq,
                s4: eq,
            };
        }
    }
    /// Smoothly crossfades the first [`OPEN_ENTRY_XFADE_FRAMES`] frames from active ZDF filtering into unity passthrough.
    fn crossfade_into_open_passthrough(
        &mut self,
        raw: &mut [f32],
        frames: usize,
        channels: usize,
        mode: LadderMode,
    ) {
        let xfade_frames = OPEN_ENTRY_XFADE_FRAMES.min(frames);
        if xfade_frames == 0 || channels == 0 {
            return;
        }
        let max_fc = (self.sample_rate * MAX_CUTOFF_NYQUIST_RATIO).max(MIN_LADDER_CUTOFF_HZ);
        let fc = self.cutoff.clamp(MIN_LADDER_CUTOFF_HZ, max_fc);
        let g = crate::fast_math::fast_tan_for_filter(fc, 1.0 / self.sample_rate.max(1.0));
        let coeffs = ZdfLadderCoeffs::from_g_and_k(g, 0.0, 1.0, self.bass_comp);
        let inv_xfade = 1.0 / (xfade_frames as f32);
        for f in 0..xfade_frames {
            let alpha = ((f + 1) as f32) * inv_xfade;
            for (ch, state) in self.states.iter_mut().take(channels).enumerate() {
                if let Some(slot) = raw.get_mut(f * channels + ch) {
                    let dry = if slot.is_finite() { *slot } else { 0.0 };
                    let wet = state.process_sample(dry, &coeffs, mode);
                    *slot = wet + (dry - wet) * alpha;
                }
            }
        }
    }
    /// Fast-path for unmodulated silent or wide-open (`>= 19.95 kHz` LP24/LP18) blocks (preserves `2x` PDC latency).
    pub(crate) fn try_fast_passthrough(
        &mut self,
        audio_in: &mut crate::graph::AudioBuffer,
        frames: usize,
        channels: usize,
        sample_rate: f32,
    ) -> bool {
        self.sample_rate = sample_rate.max(1.0);
        let oversample = self.effective_oversample(channels, frames);
        let factor = if oversample { OVERSAMPLE_FACTOR } else { 1 };
        let (proc_frames, proc_sr) = (frames * factor, self.sample_rate * (factor as f32));
        self.cutoff_smoother.set_target(self.cutoff);
        self.res_smoother.set_target(self.res);
        self.drive_smoother.set_target(self.drive);
        self.update_smoothing_rate(proc_sr);

        if (audio_in.is_silent() || audio_in.gain() == 0.0) && self.is_silent_settled(channels) {
            let clear_ch = channels.min(self.states.len());
            self.states[..clear_ch].fill(ZdfLadderKernel::new());
            self.advance_cutoff_log(proc_frames);
            self.res_smoother.advance_n(proc_frames);
            self.drive_smoother.advance_n(proc_frames);
            if !audio_in.is_silent() {
                audio_in.make_silent();
            }
            audio_in.ensure_size(frames, channels);
            self.was_open_passthrough = false;
            return true;
        }

        let mode = LadderMode::from_index(self.filter_type.fast_round() as usize);
        let open_fc = BYPASS_OPEN_CUTOFF_HZ.min(OPEN_NYQUIST_FRACTION * self.sample_rate);
        if matches!(mode, LadderMode::LowPass24 | LadderMode::LowPass18)
            && self.cutoff >= BYPASS_OPEN_CUTOFF_HZ
            && self.cutoff_smoother.current >= open_fc
            && self.res.max(self.res_smoother.current) <= BYPASS_PARAM_EPSILON
            && self.drive.max(self.drive_smoother.current) <= BYPASS_PARAM_EPSILON
            && self.res_smoother.is_settled()
            && self.drive_smoother.is_settled()
        {
            audio_in.bake_gain();
            audio_in.ensure_size(frames, channels);
            let prior_settled = self.is_silent_settled(channels);
            if self.states.len() < channels {
                self.resize_channel_banks(channels);
            }
            if oversample {
                let input_was_silent = audio_in.is_silent();
                let next = self.silent_oversample_frames.saturating_add(frames);
                self.silent_oversample_frames = if input_was_silent { next } else { 0 };
                self.passthrough_oversampled_unity(audio_in, frames, proc_frames, channels);
            } else if !self.was_open_passthrough && !prior_settled && !audio_in.is_silent() {
                self.crossfade_into_open_passthrough(audio_in.as_raw_mut(), frames, channels, mode);
            }
            self.advance_cutoff_log(proc_frames);
            self.prime_open_equilibrium(audio_in, frames, channels);
            self.was_open_passthrough = true;
            return true;
        }
        false
    }
    fn passthrough_oversampled_unity(
        &mut self,
        audio_in: &mut crate::graph::AudioBuffer,
        frames: usize,
        proc_frames: usize,
        channels: usize,
    ) {
        let stereo_iir =
            channels == STEREO_CHANNELS && self.oversample_mode == OversampleMode::MinimumPhaseIir;
        self.ensure_capacity(channels, proc_frames.max(frames), !stereo_iir);
        let raw = audio_in.as_raw_mut();
        if stereo_iir
            && raw.len() >= frames * STEREO_CHANNELS
            && let ([ul, ur, ..], [dl, dr, ..]) = (
                self.input_upsamplers.as_mut_slice(),
                self.output_downsamplers.as_mut_slice(),
            )
            && Downsampler::try_process_stereo_interleaved_fused_in_place(
                (ul, ur),
                (dl, dr),
                &mut raw[..frames * STEREO_CHANNELS],
                frames,
                |l, r| (l, r),
            )
        {
            return;
        }
        for ch in 0..channels {
            let (s1, s2) = (
                &mut self.scratch_1[..frames],
                &mut self.scratch_2[..proc_frames],
            );
            gather_mono_channel(raw, ch, channels, s1);
            self.input_upsamplers[ch].process_block(s1, s2);
            self.output_downsamplers[ch].process_block(s2, s1);
            scatter_mono_channel(s1, ch, channels, raw);
        }
    }
    fn ensure_capacity(&mut self, channels: usize, max_req_frames: usize, needs_mono: bool) {
        if self.states.len() < channels {
            crate::logging::warn!("[LadderFilter] lazy channel resize -> {channels}");
            self.resize_channel_banks(channels);
        }
        if needs_mono && self.scratch_1.len() < max_req_frames {
            if EMBEDDED_BUILD && self.scratch_1.capacity() < max_req_frames {
                return;
            }
            if self.scratch_1.capacity() < max_req_frames {
                crate::logging::warn!("[LadderFilter] lazy scratch resize -> {max_req_frames}");
            }
            self.scratch_1.resize(max_req_frames, 0.0);
            self.scratch_2.resize(max_req_frames, 0.0);
        }
    }

    fn upsample_input_block(
        &mut self,
        audio_in: crate::graph::AudioBuffer,
        (frames, proc_frames, channels): (usize, usize, usize),
        pool: &mut AudioBufferPool,
    ) -> crate::graph::AudioBuffer {
        let mut up = pool.get_audio_buffer(proc_frames, channels);
        let (in_raw, up_raw) = (audio_in.as_raw(), up.as_raw_mut());
        if channels == STEREO_CHANNELS
            && proc_frames == frames * 2
            && let [ul, ur, ..] = self.input_upsamplers.as_mut_slice()
            && Upsampler::try_process_stereo_interleaved(ul, ur, in_raw, up_raw, frames)
        {
            pool.return_audio_buffer(audio_in);
            return up;
        }
        for ch in 0..channels {
            let (s1, s2) = (
                &mut self.scratch_1[..frames],
                &mut self.scratch_2[..proc_frames],
            );
            gather_mono_channel(in_raw, ch, channels, s1);
            self.input_upsamplers[ch].process_block(s1, s2);
            scatter_mono_channel(s2, ch, channels, up_raw);
        }
        pool.return_audio_buffer(audio_in);
        up
    }
    fn downsample_output_block(
        &mut self,
        work_buffer: crate::graph::AudioBuffer,
        (frames, proc_frames, channels): (usize, usize, usize),
        pool: &mut AudioBufferPool,
    ) -> crate::graph::AudioBuffer {
        let mut down = pool.get_audio_buffer(frames, channels);
        let (work_raw, down_raw) = (work_buffer.as_raw(), down.as_raw_mut());
        if channels == STEREO_CHANNELS
            && proc_frames == frames * 2
            && let [dl, dr, ..] = self.output_downsamplers.as_mut_slice()
            && Downsampler::try_process_stereo_interleaved(dl, dr, work_raw, down_raw, frames)
        {
            pool.return_audio_buffer(work_buffer);
            return down;
        }
        for ch in 0..channels {
            let (s1, s2) = (
                &mut self.scratch_1[..proc_frames],
                &mut self.scratch_2[..frames],
            );
            gather_mono_channel(work_raw, ch, channels, s1);
            self.output_downsamplers[ch].process_block(s1, s2);
            scatter_mono_channel(s2, ch, channels, down_raw);
        }
        pool.return_audio_buffer(work_buffer);
        down
    }
    fn process_stereo_oversampled_in_place(
        &mut self,
        audio_in: &mut crate::graph::AudioBuffer,
        (frames, proc_frames): (usize, usize),
        (proc_sr, max_fc): (f32, f32),
        mode: LadderMode,
        gliding: bool,
    ) {
        let [mut k0, mut k1] = [self.states[0], self.states[1]];
        k0.sanitize();
        k1.sanitize();
        let glide_step = LADDER_COEFF_UPDATE_FRAMES / OVERSAMPLE_FACTOR;
        let step = if gliding { glide_step } else { frames.max(1) };
        let mut start = 0;
        while start < frames {
            let cf = step.min(frames - start);
            let cp = if gliding {
                cf * OVERSAMPLE_FACTOR
            } else {
                proc_frames
            };
            let coeffs = self.smoothed_coeffs(cp, proc_sr, max_fc);
            let slice =
                &mut audio_in.as_raw_mut()[start * STEREO_CHANNELS..(start + cf) * STEREO_CHANNELS];
            if let ([ul, ur, ..], [dl, dr, ..]) = (
                self.input_upsamplers.as_mut_slice(),
                self.output_downsamplers.as_mut_slice(),
            ) {
                Downsampler::try_process_stereo_interleaved_fused_in_place(
                    (ul, ur),
                    (dl, dr),
                    slice,
                    cf,
                    |l, r| {
                        (
                            k0.process_sample_fast(l, &coeffs, mode),
                            k1.process_sample_fast(r, &coeffs, mode),
                        )
                    },
                );
            }
            start += cf;
        }
        k0.flush_states();
        k1.flush_states();
        (self.states[0], self.states[1]) = (k0, k1);
    }
    pub(crate) fn process(
        &mut self,
        inputs: LadderFilterNodeInputs,
        outputs: &mut LadderFilterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        self.sample_rate =
            super::filter_selection::sample_rate_f32(context.sample_rate, DEFAULT_SAMPLE_RATE_HZ);
        self.update_control_parameters(&inputs);
        let mut audio_in = inputs
            .r#in
            .unwrap_or_else(|| pool.get_audio_buffer_zeroed(frames, channels));

        let cutoff = (inputs.cutoff.as_option_slice(), inputs.cutoff.channels());
        let res = (inputs.res.as_option_slice(), inputs.res.channels());
        let drive = (inputs.drive.as_option_slice(), inputs.drive.channels());
        let (drive_is_relative_slice, base_drive) =
            (inputs.drive.is_modulated(), self.unmodulated_drive);
        let live_drive_opt = drive.0.filter(|s| frames > 0 && !s.is_empty()).map(|s| {
            Self::resolve_drive_at(
                (Some(s), drive.1),
                frames - 1,
                false,
                drive_is_relative_slice,
                base_drive,
            )
        });
        if let Some(sc) = inputs.sidechain {
            pool.return_audio_buffer(sc);
        }
        let has_audio_rate = cutoff.0.is_some() || res.0.is_some() || drive.0.is_some();
        if !has_audio_rate
            && self.try_fast_passthrough(&mut audio_in, frames, channels, self.sample_rate)
        {
            outputs.set_out(audio_in, pool);
            return;
        }
        self.was_open_passthrough = false;
        let input_was_silent = audio_in.is_silent() || audio_in.gain() == 0.0;
        audio_in.bake_gain();
        audio_in.ensure_size(frames, channels);

        let mode = LadderMode::from_index(self.filter_type.fast_round() as usize);
        let oversample = self.effective_oversample(channels, frames);
        if oversample {
            let next = self.silent_oversample_frames.saturating_add(frames);
            self.silent_oversample_frames = if input_was_silent { next } else { 0 };
        }
        let factor = if oversample { OVERSAMPLE_FACTOR } else { 1 };
        let (proc_frames, proc_sr) = (frames * factor, self.sample_rate * (factor as f32));
        let stereo_iir_os = oversample
            && channels == STEREO_CHANNELS
            && self.oversample_mode == OversampleMode::MinimumPhaseIir;
        let stereo_in_place_os = stereo_iir_os && !has_audio_rate;
        let max_req = frames.max(proc_frames);
        self.ensure_capacity(channels, max_req, oversample && !stereo_iir_os);

        let max_fc = proc_sr * MAX_CUTOFF_NYQUIST_RATIO;
        self.update_smoothing_rate(proc_sr);
        let gliding = !self.cutoff_smoother.is_settled()
            || !self.res_smoother.is_settled()
            || !self.drive_smoother.is_settled();
        let dims = (frames, proc_frames, channels);
        let out_buf = if stereo_in_place_os
            && audio_in.as_raw().len() >= frames * STEREO_CHANNELS
            && self.input_upsamplers.len() >= STEREO_CHANNELS
            && self.output_downsamplers.len() >= STEREO_CHANNELS
        {
            let (f_pair, sr_pair) = ((frames, proc_frames), (proc_sr, max_fc));
            self.process_stereo_oversampled_in_place(&mut audio_in, f_pair, sr_pair, mode, gliding);
            audio_in
        } else {
            let mut work = if oversample {
                self.upsample_input_block(audio_in, dims, pool)
            } else {
                audio_in
            };
            let params = FilterCoreParams {
                oversample,
                proc_sr,
                max_fc,
                has_audio_rate,
                cutoff,
                res,
                drive,
                drive_is_relative_slice,
                base_drive,
                coeffs: ZdfLadderCoeffs::default(),
            };
            if has_audio_rate {
                self.process_filter_core(work.as_raw_mut(), proc_frames, channels, params);
            } else {
                self.process_smoothed(work.as_raw_mut(), proc_frames, channels, params);
            }
            if let Some(live_drive) = live_drive_opt {
                (self.drive, self.last_audio_drive) = (live_drive, Some(live_drive));
            }
            if oversample {
                self.downsample_output_block(work, dims, pool)
            } else {
                work
            }
        };
        outputs.set_out(out_buf, pool);
    }
}

mod state;
pub use state::LadderFilterState;

#[cfg(test)]
mod tests;
