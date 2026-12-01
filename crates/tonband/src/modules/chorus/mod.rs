//! Multi-mode stereo chorus (`Classic`, `Ensemble`, `Dimension`) with BBD `warmth`.

mod ensemble;
#[cfg(test)]
mod tests;

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
pub use ensemble::{
    BbdAuxiliaryState, BbdWarmthCoeffs, ChorusMode, DIMENSION_BASE_DELAY_SECONDS,
    DIMENSION_MOD_DEPTH_SECONDS, DIMENSION_RATE_RATIO, DIMENSION_STEREO_OFFSET_SECONDS,
    ENSEMBLE_BASE_DELAY_SECONDS, ENSEMBLE_FAST_LFO_RATIO, ENSEMBLE_FAST_MOD_SECONDS,
    ENSEMBLE_SLOW_MOD_SECONDS, MAX_CHORUS_CHANNELS, NUM_ENSEMBLE_PHASES, WARMTH_MAX_CUTOFF_HZ,
    WARMTH_MIN_CUTOFF_HZ, bbd_warmth_cutoff_hz, ensemble_fast_rate_hz, triangle_lfo_norm,
};

use self::ensemble::equal_power_mix_gains;
use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// Maximum chorus delay in seconds (20 ms base + 10 ms depth) plus safety margin.
const MAX_CHORUS_DELAY_SECONDS: f32 = 0.05;
/// Base delay time in seconds (8 ms) for [`ChorusMode::Classic`].
pub const BASE_DELAY_SECONDS: f32 = 0.008;
/// Maximum modulation excursion in seconds (3.0 ms at `depth = 1.0`) for [`ChorusMode::Classic`].
pub const MAX_MOD_DEPTH_SECONDS: f32 = 0.003;
/// Default LFO rate in Hz.
const DEFAULT_RATE_HZ: f32 = 1.0;
/// Minimum clamped LFO rate in Hz.
const MIN_RATE_HZ: f32 = 0.0;
/// Maximum clamped LFO rate in Hz.
const MAX_RATE_HZ: f32 = 20.0;
/// Default LFO depth (`0.0..=1.0`).
const DEFAULT_DEPTH: f32 = 0.5;
/// Default dry/wet mix (`0.0..=1.0`).
const DEFAULT_MIX: f32 = 0.5;
/// Default chorus mode (`0.0` = [`ChorusMode::Classic`]).
const DEFAULT_MODE: f32 = 0.0;
/// Maximum chorus mode discriminant (`2.0` = [`ChorusMode::Dimension`]).
const MAX_MODE: f32 = 2.0;
/// Default BBD warmth (`0.0` = `20 kHz` / transparent wet path).
const DEFAULT_WARMTH: f32 = 0.0;
/// Pre-allocated sample rate ceiling for zero-allocation activation up to `96 kHz`.
const INITIAL_BUFFER_SAMPLE_RATE: f32 = 96_000.0;
/// Default stereo channel count for pre-allocation.
pub(crate) const DEFAULT_STEREO_CHANNELS: usize = 2;
/// Extra safety frames for 4-point Cubic Hermite interpolation.
const INTERP_MARGIN_FRAMES: usize = 8;
/// Smoothing time constant in seconds for dry/wet mix and BBD warmth (`10 ms`).
const MIX_SMOOTH_TIME_SECONDS: f32 = 0.010;
/// Smoothing time constant in seconds for delay depth (`30 ms`) to avoid delay-jump clicks.
const DEPTH_SMOOTH_TIME_SECONDS: f32 = 0.030;
/// Crossfade duration in seconds when switching [`ChorusMode`] mid-stream (`10 ms`).
const MODE_CROSSFADE_SECONDS: f32 = 0.010;
/// Sample-rate change tolerance in Hz before refreshing smoother alphas.
const SAMPLE_RATE_CHANGE_TOLERANCE_HZ: f32 = 0.5;
/// Cache invalidation tolerance for recomputing BBD warmth filter coefficients.
const WARMTH_CACHE_EPSILON: f32 = 1.0e-5;
/// Primary stereo tap weight (`WET_PRIMARY_GAIN + WET_CROSS_GAIN == 1.0`).
const WET_PRIMARY_GAIN: f32 = 0.78;
/// Cross-channel coherent tap weight (`1.0 - WET_PRIMARY_GAIN`).
const WET_CROSS_GAIN: f32 = 0.22;
/// Half-cycle phase offset (`180°`) between odd/even multichannel taps.
const HALF_CYCLE_OFFSET: f32 = 0.5;
/// Cubic Hermite Catmull-Rom polynomial coefficients.
const HERMITE_HALF: f32 = 0.5;
const HERMITE_TWO: f32 = 2.0;
const HERMITE_TWO_HALF: f32 = 2.5;
const HERMITE_ONE_HALF: f32 = 1.5;

/// Computes the required delay buffer length for a given sample rate and channel count.
#[inline]
#[must_use]
fn required_chorus_buffer_len(sample_rate: f32, channels: usize) -> usize {
    ((MAX_CHORUS_DELAY_SECONDS * sample_rate) as usize + INTERP_MARGIN_FRAMES) * channels.max(1)
}

/// Reads a single channel from an interleaved circular buffer using 4-point
/// Cubic Hermite (Catmull-Rom) fractional-delay interpolation.
#[inline(always)]
#[must_use]
pub(crate) fn read_cubic_hermite(
    buffer: &[f32],
    buf_frames: usize,
    channels: usize,
    ch: usize,
    write_frame: usize,
    delay_samples: f32,
) -> f32 {
    let buf_frames_f = buf_frames as f32;
    let mut read_pos = write_frame as f32 - delay_samples;
    if read_pos < 0.0 {
        read_pos += buf_frames_f;
        if read_pos < 0.0 {
            read_pos = crate::dsp::rem_euclid_f32(read_pos, buf_frames_f);
        }
    } else if read_pos >= buf_frames_f {
        read_pos -= buf_frames_f;
        if read_pos >= buf_frames_f {
            read_pos = crate::dsp::rem_euclid_f32(read_pos, buf_frames_f);
        }
    }
    let floor_frame = (read_pos as usize).min(buf_frames.saturating_sub(1));
    let frac = read_pos - floor_frame as f32;

    let (y0, y1, y2, y3) = if channels == DEFAULT_STEREO_CHANNELS
        && floor_frame > 0
        && floor_frame + 2 < buf_frames
        && buffer.len() >= (floor_frame + 3) * DEFAULT_STEREO_CHANNELS
    {
        let w = &buffer[((floor_frame - 1) * 2 + ch)..=((floor_frame + 2) * 2 + ch)];
        (w[0], w[2], w[4], w[6])
    } else {
        let f0 = if floor_frame == 0 {
            buf_frames - 1
        } else {
            floor_frame - 1
        };
        let f1 = floor_frame;
        let f2 = if floor_frame + 1 >= buf_frames {
            0
        } else {
            floor_frame + 1
        };
        let f3 = if f2 + 1 >= buf_frames { 0 } else { f2 + 1 };
        (
            buffer[f0 * channels + ch],
            buffer[f1 * channels + ch],
            buffer[f2 * channels + ch],
            buffer[f3 * channels + ch],
        )
    };

    let c0 = y1;
    let c1 = HERMITE_HALF * (y2 - y0);
    let c2 = y0 - HERMITE_TWO_HALF * y1 + HERMITE_TWO * y2 - HERMITE_HALF * y3;
    let c3 = HERMITE_HALF * (y3 - y0) + HERMITE_ONE_HALF * (y1 - y2);
    ((c3 * frac + c2) * frac + c1) * frac + c0
}

/// Stereo chorus effect node.
#[audio_node]
#[node(name = "Chorus", doc = "docs/modules/chorus.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    rate(
        Control,
        Audio,
        min = 0.1,
        max = 10.0,
        default = 1.0,
        unit = "Hz",
        doc = "LFO Rate"
    ),
    depth(Control, Audio, min = 0.0, max = 1.0, default = 0.5, doc = "LFO Depth"),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Dry/Wet mix"
    ),
    mode(
        Control,
        enum_type = ChorusMode,
        default = 0.0,
        doc = "Chorus mode (0: Classic, 1: Ensemble, 2: Dimension)"
    ),
    warmth(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "BBD wet low-pass warmth (20 kHz down to 7.5 kHz)"
    )
)]
#[outputs(out(Audio, required, doc = "Chorus audio output"))]
#[derive(Debug)]
pub struct ChorusNode {
    /// Interleaved circular delay buffer pre-allocated up to `96 kHz` stereo.
    pub buffer: Vec<f32>,
    /// Current interleaved write index into `buffer`.
    pub write_cursor: usize,
    /// Public `f32` LFO phase in radians (`[0, TAU)`) synchronized with `phase_u64`.
    pub phase: f32,
    /// Fixed-point 0.64 unit phase preventing multi-minute drift without soft-float `f64` math.
    pub phase_u64: u64,
    /// Last `f32` phase synced from `phase_u64` for detecting external phase writes.
    pub last_synced_phase: f32,
    /// Active sample rate in Hz.
    pub sample_rate: f32,
    /// Base LFO rate in Hz.
    pub rate: f32,
    /// Base modulation depth (`0.0..=1.0`).
    pub depth: f32,
    /// Base dry/wet mix (`0.0..=1.0`).
    pub mix: f32,
    /// Active mode parameter (`0.0` = `Classic`, `1.0` = `Ensemble`, `2.0` = `Dimension`).
    pub mode: f32,
    /// Base BBD low-pass warmth (`0.0..=1.0`, `20 kHz` down to `7.5 kHz`).
    pub warmth: f32,
    /// Smoother preventing fractional delay jumps on abrupt `depth` edits.
    pub depth_smoother: crate::dsp::ParameterSmoother,
    /// Smoother preventing amplitude clicks on abrupt `mix` edits.
    pub mix_smoother: crate::dsp::ParameterSmoother,
    /// Smoother preventing spectral steps on abrupt `warmth` edits.
    pub warmth_smoother: crate::dsp::ParameterSmoother,
    /// Zero-allocation auxiliary state for `Ensemble`, `Dimension`, and BBD `warmth`.
    pub bbd_state: BbdAuxiliaryState,
    prev_mode: ChorusMode,
    active_mode: ChorusMode,
    mode_xfade: f32,
    first_process: bool,
}

const MIN_SMOOTH_TIME_SECONDS: f32 = 1.0e-6;

#[inline]
fn retune_smoother_f32(
    smoother: &mut crate::dsp::ParameterSmoother,
    tc_secs: f32,
    sample_rate: f32,
) {
    let alpha = (1.0
        - crate::fast_math::fast_exp(
            -1.0 / (tc_secs.max(MIN_SMOOTH_TIME_SECONDS) * sample_rate.max(1.0)),
        ))
    .clamp(0.0, 1.0);
    let cur = smoother.current;
    let tgt = smoother.target;
    *smoother = crate::dsp::ParameterSmoother::new(cur, alpha);
    smoother.target = tgt;
}

impl ChorusNode {
    /// Creates a new `ChorusNode` with zero-allocation delay buffers pre-allocated up to `96 kHz`.
    #[must_use]
    pub fn new() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let depth_alpha = (1.0
            - crate::fast_math::fast_exp(-1.0 / (DEPTH_SMOOTH_TIME_SECONDS * default_sr)))
        .clamp(0.0, 1.0);
        let mix_alpha = (1.0
            - crate::fast_math::fast_exp(-1.0 / (MIX_SMOOTH_TIME_SECONDS * default_sr)))
        .clamp(0.0, 1.0);
        Self {
            buffer: vec![
                0.0;
                required_chorus_buffer_len(
                    INITIAL_BUFFER_SAMPLE_RATE,
                    DEFAULT_STEREO_CHANNELS
                )
            ],
            write_cursor: 0,
            phase: 0.0,
            phase_u64: 0,
            last_synced_phase: 0.0,
            sample_rate: default_sr,
            rate: DEFAULT_RATE_HZ,
            depth: DEFAULT_DEPTH,
            mix: DEFAULT_MIX,
            mode: DEFAULT_MODE,
            warmth: DEFAULT_WARMTH,
            depth_smoother: crate::dsp::ParameterSmoother::new(DEFAULT_DEPTH, depth_alpha),
            mix_smoother: crate::dsp::ParameterSmoother::new(DEFAULT_MIX, mix_alpha),
            warmth_smoother: crate::dsp::ParameterSmoother::new(DEFAULT_WARMTH, mix_alpha),
            bbd_state: BbdAuxiliaryState::default(),
            prev_mode: ChorusMode::Classic,
            active_mode: ChorusMode::Classic,
            mode_xfade: 1.0,
            first_process: true,
        }
    }

    /// Configures smoothers and delay capacity for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = crate::fast_math::positive_f64_to_f32(sample_rate);
        if sr_f32 > 0.0 {
            self.sample_rate = sr_f32.max(1.0);
            retune_smoother_f32(
                &mut self.depth_smoother,
                DEPTH_SMOOTH_TIME_SECONDS,
                self.sample_rate,
            );
            retune_smoother_f32(
                &mut self.mix_smoother,
                MIX_SMOOTH_TIME_SECONDS,
                self.sample_rate,
            );
            retune_smoother_f32(
                &mut self.warmth_smoother,
                MIX_SMOOTH_TIME_SECONDS,
                self.sample_rate,
            );
        }
        self.ensure_buffer_size(DEFAULT_STEREO_CHANNELS);
    }

    fn ensure_buffer_size(&mut self, channels: usize) {
        let needed = required_chorus_buffer_len(self.sample_rate, channels);
        if self.buffer.len() < needed {
            self.buffer.resize(needed, 0.0);
        }
    }

    /// Returns the number of samples the chorus continues producing output after input stops.
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        let depth = if self.depth.is_finite() {
            self.depth.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let max_delay_seconds = match ChorusMode::from(self.mode) {
            ChorusMode::Classic => BASE_DELAY_SECONDS + MAX_MOD_DEPTH_SECONDS * depth,
            ChorusMode::Ensemble => {
                ENSEMBLE_BASE_DELAY_SECONDS
                    + (ENSEMBLE_SLOW_MOD_SECONDS + ENSEMBLE_FAST_MOD_SECONDS) * depth
            }
            ChorusMode::Dimension => {
                DIMENSION_BASE_DELAY_SECONDS
                    + DIMENSION_STEREO_OFFSET_SECONDS
                    + DIMENSION_MOD_DEPTH_SECONDS * depth
            }
        };
        (max_delay_seconds * self.sample_rate.max(1.0)) as u32
    }

    /// Resets all internal DSP state (delay buffer, cursors, dual LFOs, BBD/Dimension filters)
    /// without altering user parameter values.
    pub fn reset_impl(&mut self) {
        self.buffer.fill(0.0);
        self.write_cursor = 0;
        self.phase = 0.0;
        self.phase_u64 = 0;
        self.last_synced_phase = 0.0;
        self.bbd_state.reset();
        let cur_mode = ChorusMode::from(self.mode);
        self.prev_mode = cur_mode;
        self.active_mode = cur_mode;
        self.mode_xfade = 1.0;
        self.first_process = true;
    }

    #[inline(always)]
    fn sync_external_phase(&mut self) {
        const INV_TAU: f32 = 1.0 / core::f32::consts::TAU;
        if self.phase.to_bits() != self.last_synced_phase.to_bits() {
            let cyc = self.phase * INV_TAU;
            let frac = if cyc.is_finite() {
                cyc - crate::fast_math::ieee754::fast_floorf(cyc)
            } else {
                0.0
            };
            self.phase_u64 = crate::fast_math::unit_f32_to_phase_u64(frac);
            self.sync_f32_phase();
        }
    }

    #[inline(always)]
    fn sync_f32_phase(&mut self) {
        self.phase =
            crate::fast_math::phase_u64_to_unit_f32(self.phase_u64) * core::f32::consts::TAU;
        self.last_synced_phase = self.phase;
    }

    fn update_smoothers(&mut self, sample_rate: f32, target_mode: ChorusMode) {
        if (sample_rate - self.sample_rate).abs() > SAMPLE_RATE_CHANGE_TOLERANCE_HZ {
            self.sample_rate = sample_rate;
            retune_smoother_f32(
                &mut self.depth_smoother,
                DEPTH_SMOOTH_TIME_SECONDS,
                sample_rate,
            );
            retune_smoother_f32(&mut self.mix_smoother, MIX_SMOOTH_TIME_SECONDS, sample_rate);
            retune_smoother_f32(
                &mut self.warmth_smoother,
                MIX_SMOOTH_TIME_SECONDS,
                sample_rate,
            );
        }
        if self.first_process {
            self.depth_smoother.set_immediate(self.depth);
            self.mix_smoother.set_immediate(self.mix);
            self.warmth_smoother.set_immediate(self.warmth);
            self.prev_mode = target_mode;
            self.active_mode = target_mode;
            self.mode_xfade = 1.0;
            self.first_process = false;
        } else if target_mode != self.active_mode {
            if self.mode_xfade < 1.0 && target_mode == self.prev_mode {
                self.prev_mode = self.active_mode;
                self.active_mode = target_mode;
                self.mode_xfade = (1.0 - self.mode_xfade).clamp(0.0, 1.0);
            } else {
                self.prev_mode = self.active_mode;
                self.active_mode = target_mode;
                self.mode_xfade = 0.0;
                if target_mode == ChorusMode::Dimension {
                    self.bbd_state.dim_hp_prev_in = [0.0; DEFAULT_STEREO_CHANNELS];
                    self.bbd_state.dim_hp_prev_out = [0.0; DEFAULT_STEREO_CHANNELS];
                }
            }
        }
    }

    #[inline(always)]
    fn eval_mode_wet_stereo(
        buffer: &[f32],
        bbd: &mut BbdAuxiliaryState,
        mode: ChorusMode,
        ctx: StereoTapContext,
    ) -> (f32, f32) {
        let sr = ctx.sample_rate;
        match mode {
            ChorusMode::Classic => {
                let base = BASE_DELAY_SECONDS * sr;
                let mod_off = crate::fast_math::fast_sin_norm(ctx.norm_phase)
                    * (MAX_MOD_DEPTH_SECONDS * sr * ctx.depth);
                let d0 = read_cubic_hermite(
                    buffer,
                    ctx.buf_frames,
                    DEFAULT_STEREO_CHANNELS,
                    0,
                    ctx.write_frame,
                    base + mod_off,
                );
                let d1 = read_cubic_hermite(
                    buffer,
                    ctx.buf_frames,
                    DEFAULT_STEREO_CHANNELS,
                    1,
                    ctx.write_frame,
                    base - mod_off,
                );
                (
                    d0 * WET_PRIMARY_GAIN + d1 * WET_CROSS_GAIN,
                    d1 * WET_PRIMARY_GAIN + d0 * WET_CROSS_GAIN,
                )
            }
            ChorusMode::Ensemble => bbd.step_ensemble_stereo(
                buffer,
                ctx.buf_frames,
                ctx.write_frame,
                ctx.norm_phase,
                ctx.fast_inc_u64,
                (
                    ENSEMBLE_BASE_DELAY_SECONDS * sr,
                    ENSEMBLE_SLOW_MOD_SECONDS * sr * ctx.depth,
                    ENSEMBLE_FAST_MOD_SECONDS * sr * ctx.depth,
                ),
            ),
            ChorusMode::Dimension => bbd.step_dimension_stereo(
                buffer,
                ctx.buf_frames,
                ctx.write_frame,
                ctx.norm_phase,
                (
                    DIMENSION_BASE_DELAY_SECONDS * sr,
                    DIMENSION_STEREO_OFFSET_SECONDS * sr,
                    DIMENSION_MOD_DEPTH_SECONDS * sr * ctx.depth,
                ),
                ctx.dim_hp_pole,
            ),
        }
    }

    const fn prime_constant_smoothers(
        &mut self,
        inputs: &ChorusNodeInputs<'_>,
    ) -> (bool, bool, bool, bool) {
        let flags = (
            inputs.rate.is_constant(),
            inputs.depth.is_constant(),
            inputs.mix.is_constant(),
            inputs.warmth.is_constant(),
        );
        if flags.1 {
            self.depth_smoother.set_target(sanitize_clamped(
                inputs.depth.base(),
                DEFAULT_DEPTH,
                0.0,
                1.0,
            ));
        }
        if flags.2 {
            self.mix_smoother.set_target(sanitize_clamped(
                inputs.mix.base(),
                DEFAULT_MIX,
                0.0,
                1.0,
            ));
        }
        if flags.3 {
            self.warmth_smoother.set_target(sanitize_clamped(
                inputs.warmth.base(),
                DEFAULT_WARMTH,
                0.0,
                1.0,
            ));
        }
        flags
    }

    #[inline(always)]
    fn step_frame_smoothers(
        &mut self,
        inputs: &ChorusNodeInputs<'_>,
        frame: usize,
        (depth_const, mix_const, warmth_const): (bool, bool, bool),
    ) -> (f32, f32, f32) {
        if !depth_const {
            self.depth_smoother.set_target(sanitize_clamped(
                inputs.depth.at(frame),
                self.depth,
                0.0,
                1.0,
            ));
        }
        if !mix_const {
            self.mix_smoother.set_target(sanitize_clamped(
                inputs.mix.at(frame),
                self.mix,
                0.0,
                1.0,
            ));
        }
        if !warmth_const {
            self.warmth_smoother.set_target(sanitize_clamped(
                inputs.warmth.at(frame),
                self.warmth,
                0.0,
                1.0,
            ));
        }
        (
            self.depth_smoother.process(),
            self.mix_smoother.process(),
            self.warmth_smoother.process(),
        )
    }

    #[inline(always)]
    fn blend_mode_transition(
        &mut self,
        tap_ctx: StereoTapContext,
        xfade_step: f32,
        (mut wet_0, mut wet_1): (f32, f32),
    ) -> ((f32, f32), f32) {
        let xfade = self.mode_xfade;
        if xfade < 1.0 {
            let prev_ctx = if self.active_mode == ChorusMode::Ensemble {
                StereoTapContext {
                    fast_inc_u64: 0,
                    ..tap_ctx
                }
            } else {
                tap_ctx
            };
            let (p0, p1) = Self::eval_mode_wet_stereo(
                &self.buffer,
                &mut self.bbd_state,
                self.prev_mode,
                prev_ctx,
            );
            wet_0 = p0 + xfade * (wet_0 - p0);
            wet_1 = p1 + xfade * (wet_1 - p1);
            self.mode_xfade = (xfade + xfade_step).min(1.0);
        }
        ((wet_0, wet_1), xfade)
    }

    fn process_stereo_frames(
        &mut self,
        inputs: &ChorusNodeInputs<'_>,
        out_raw: &mut [f32],
        frames: usize,
    ) {
        let buf_frames = self.buffer.len() / DEFAULT_STEREO_CHANNELS;
        if buf_frames == 0 {
            return;
        }
        let sr = self.sample_rate.max(1.0);
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sr);
        let xfade_step = 1.0 / (MODE_CROSSFADE_SECONDS * sr).max(1.0);
        let dim_hp_pole = BbdAuxiliaryState::dimension_hp_pole(sr);
        let (rate_const, depth_const, mix_const, warmth_const) =
            self.prime_constant_smoothers(inputs);
        let base_rate = sanitize_clamped(
            inputs.rate.base(),
            DEFAULT_RATE_HZ,
            MIN_RATE_HZ,
            MAX_RATE_HZ,
        );
        self.sync_external_phase();
        let mut write_frame = (self.write_cursor / DEFAULT_STEREO_CHANNELS) % buf_frames;
        let mut cur_phase_u64 = self.phase_u64;
        let mut cached_warmth = -1.0_f32;
        let mut warmth_coeffs = BbdWarmthCoeffs::from_warmth(0.0, sr);

        for (i, pair) in out_raw[..frames * DEFAULT_STEREO_CHANNELS]
            .as_chunks_mut::<DEFAULT_STEREO_CHANNELS>()
            .0
            .iter_mut()
            .enumerate()
        {
            let rate_hz = if rate_const {
                base_rate
            } else {
                sanitize_clamped(inputs.rate.at(i), base_rate, MIN_RATE_HZ, MAX_RATE_HZ)
            };
            let (smoothed_depth, smoothed_mix, smoothed_warmth) =
                self.step_frame_smoothers(inputs, i, (depth_const, mix_const, warmth_const));
            if (smoothed_warmth - cached_warmth).abs() > WARMTH_CACHE_EPSILON {
                cached_warmth = smoothed_warmth;
                warmth_coeffs = BbdWarmthCoeffs::from_warmth(smoothed_warmth, sr);
            }
            let lfo_rate =
                blended_lfo_rate(self.prev_mode, self.active_mode, rate_hz, self.mode_xfade);
            let norm_p = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
            cur_phase_u64 = cur_phase_u64.wrapping_add(sr_scale.hz_to_inc_u64(lfo_rate));
            let tap_ctx = StereoTapContext {
                buf_frames,
                write_frame,
                sample_rate: sr,
                norm_phase: norm_p,
                fast_inc_u64: sr_scale.hz_to_inc_u64(ensemble_fast_rate_hz(rate_hz)),
                depth: smoothed_depth,
                dim_hp_pole,
            };
            let raw_wet = Self::eval_mode_wet_stereo(
                &self.buffer,
                &mut self.bbd_state,
                self.active_mode,
                tap_ctx,
            );
            let ((mut wet_0, mut wet_1), xfade) =
                self.blend_mode_transition(tap_ctx, xfade_step, raw_wet);
            wet_0 = warmth_coeffs.apply(wet_0, &mut self.bbd_state.warmth_lp[0]);
            wet_1 = warmth_coeffs.apply(wet_1, &mut self.bbd_state.warmth_lp[1]);

            let in_0 = if pair[0].is_finite() { pair[0] } else { 0.0 };
            let in_1 = if pair[1].is_finite() { pair[1] } else { 0.0 };
            let wp0 = write_frame * DEFAULT_STEREO_CHANNELS;
            self.buffer[wp0] = in_0;
            self.buffer[wp0 + 1] = in_1;
            let (dry_gain, wet_gain) =
                blended_mode_mix_gains(self.prev_mode, self.active_mode, smoothed_mix, xfade);
            pair[0] = in_0 * dry_gain + wet_0 * wet_gain;
            pair[1] = in_1 * dry_gain + wet_1 * wet_gain;
            write_frame = if write_frame + 1 >= buf_frames {
                0
            } else {
                write_frame + 1
            };
        }
        self.phase_u64 = cur_phase_u64;
        self.sync_f32_phase();
        self.write_cursor = write_frame * DEFAULT_STEREO_CHANNELS;
    }

    fn process_multichannel_frames(
        &mut self,
        inputs: &ChorusNodeInputs<'_>,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
    ) {
        let safe_channels = channels.max(1);
        let buf_len = self.buffer.len();
        let buf_frames = buf_len / safe_channels;
        if buf_frames == 0 {
            return;
        }
        let sr = self.sample_rate.max(1.0);
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sr);
        let xfade_step = 1.0 / (MODE_CROSSFADE_SECONDS * sr).max(1.0);
        let (rate_const, depth_const, mix_const, warmth_const) =
            self.prime_constant_smoothers(inputs);
        let base_rate = sanitize_clamped(
            inputs.rate.base(),
            DEFAULT_RATE_HZ,
            MIN_RATE_HZ,
            MAX_RATE_HZ,
        );
        let (prev_mode, mode) = (self.prev_mode, self.active_mode);
        self.sync_external_phase();
        let mut write_frame = (self.write_cursor / safe_channels) % buf_frames;
        let mut cur_phase_u64 = self.phase_u64;
        let mut cached_warmth = -1.0_f32;
        let mut warmth_coeffs = BbdWarmthCoeffs::from_warmth(0.0, sr);

        for i in 0..frames {
            let rate_hz = if rate_const {
                base_rate
            } else {
                sanitize_clamped(inputs.rate.at(i), base_rate, MIN_RATE_HZ, MAX_RATE_HZ)
            };
            let (smoothed_depth, smoothed_mix, smoothed_warmth) =
                self.step_frame_smoothers(inputs, i, (depth_const, mix_const, warmth_const));
            if (smoothed_warmth - cached_warmth).abs() > WARMTH_CACHE_EPSILON {
                cached_warmth = smoothed_warmth;
                warmth_coeffs = BbdWarmthCoeffs::from_warmth(smoothed_warmth, sr);
            }
            let xfade = self.mode_xfade;
            let lfo_rate = blended_lfo_rate(prev_mode, mode, rate_hz, xfade);
            let norm_p = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
            cur_phase_u64 = cur_phase_u64.wrapping_add(sr_scale.hz_to_inc_u64(lfo_rate));
            let need_fast =
                mode == ChorusMode::Ensemble || (xfade < 1.0 && prev_mode == ChorusMode::Ensemble);
            let fast_p = if need_fast {
                let p = crate::fast_math::phase_u64_to_unit_f32(self.bbd_state.fast_phase_u64);
                self.bbd_state.fast_phase_u64 = self
                    .bbd_state
                    .fast_phase_u64
                    .wrapping_add(sr_scale.hz_to_inc_u64(ensemble_fast_rate_hz(rate_hz)));
                p
            } else {
                0.0
            };
            let frame_base = write_frame * safe_channels;
            let (dry_gain, wet_gain) = blended_mode_mix_gains(prev_mode, mode, smoothed_mix, xfade);
            let tap_params = (sr, smoothed_depth, norm_p, fast_p);
            for ch in 0..channels {
                let idx = i * channels + ch;
                if idx >= out_raw.len() {
                    break;
                }
                let in_s = if out_raw[idx].is_finite() {
                    out_raw[idx]
                } else {
                    0.0
                };
                let geom = (buf_frames, safe_channels, ch, write_frame);
                let act_wet = eval_multichannel_tap(&self.buffer, geom, mode, tap_params);
                let raw_wet = if xfade < 1.0 {
                    let prev_wet = eval_multichannel_tap(&self.buffer, geom, prev_mode, tap_params);
                    prev_wet + xfade * (act_wet - prev_wet)
                } else {
                    act_wet
                };
                let wet = if ch < MAX_CHORUS_CHANNELS {
                    warmth_coeffs.apply(raw_wet, &mut self.bbd_state.warmth_lp[ch])
                } else {
                    raw_wet
                };
                self.buffer[frame_base + ch] = in_s;
                out_raw[idx] = in_s * dry_gain + wet * wet_gain;
            }
            if xfade < 1.0 {
                self.mode_xfade = (xfade + xfade_step).min(1.0);
            }
            write_frame = (write_frame + 1) % buf_frames;
        }
        self.write_cursor = write_frame * safe_channels;
        self.phase_u64 = cur_phase_u64;
        self.sync_f32_phase();
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: ChorusNodeInputs,
        outputs: &mut ChorusNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let sr_pos = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        let sample_rate = if sr_pos > 0.0 {
            sr_pos.max(1.0)
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let channels = context.channels;
        self.ensure_buffer_size(channels);

        let mut audio_buf = inputs.input.take().unwrap_or_zeroed(frames, channels, pool);
        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        self.rate = sanitize_clamped(
            inputs.rate.base(),
            DEFAULT_RATE_HZ,
            MIN_RATE_HZ,
            MAX_RATE_HZ,
        );
        self.depth = sanitize_clamped(inputs.depth.base(), DEFAULT_DEPTH, 0.0, 1.0);
        self.mix = sanitize_clamped(inputs.mix.base(), DEFAULT_MIX, 0.0, 1.0);
        let raw_mode = sanitize_clamped(inputs.mode.base(), DEFAULT_MODE, DEFAULT_MODE, MAX_MODE);
        let target_mode = ChorusMode::from(raw_mode);
        self.mode = raw_mode;
        self.warmth = sanitize_clamped(inputs.warmth.base(), DEFAULT_WARMTH, 0.0, 1.0);
        self.update_smoothers(sample_rate, target_mode);
        self.ensure_buffer_size(channels);

        let out_raw = audio_buf.as_raw_mut();
        if channels == DEFAULT_STEREO_CHANNELS {
            self.process_stereo_frames(&inputs, out_raw, frames);
        } else {
            self.process_multichannel_frames(&inputs, out_raw, frames, channels);
        }

        outputs.set_out(audio_buf, pool);
    }
}

impl Default for ChorusNode {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
struct StereoTapContext {
    buf_frames: usize,
    write_frame: usize,
    sample_rate: f32,
    norm_phase: f32,
    fast_inc_u64: u64,
    depth: f32,
    dim_hp_pole: f32,
}

#[inline(always)]
#[must_use]
fn mode_mix_gains(mode: ChorusMode, mix: f32) -> (f32, f32) {
    if mode == ChorusMode::Classic {
        (1.0 - mix, mix)
    } else {
        equal_power_mix_gains(mix)
    }
}

#[inline(always)]
#[must_use]
fn blended_mode_mix_gains(
    prev_mode: ChorusMode,
    active_mode: ChorusMode,
    mix: f32,
    xfade: f32,
) -> (f32, f32) {
    let (act_dry, act_wet) = mode_mix_gains(active_mode, mix);
    if xfade >= 1.0 || prev_mode == active_mode {
        (act_dry, act_wet)
    } else {
        let (prev_dry, prev_wet) = mode_mix_gains(prev_mode, mix);
        (
            prev_dry + xfade * (act_dry - prev_dry),
            prev_wet + xfade * (act_wet - prev_wet),
        )
    }
}

#[inline(always)]
#[must_use]
fn mode_lfo_rate(mode: ChorusMode, rate_hz: f32) -> f32 {
    if mode == ChorusMode::Dimension {
        rate_hz * DIMENSION_RATE_RATIO
    } else {
        rate_hz
    }
}

#[inline(always)]
#[must_use]
fn blended_lfo_rate(
    prev_mode: ChorusMode,
    active_mode: ChorusMode,
    rate_hz: f32,
    xfade: f32,
) -> f32 {
    let act_rate = mode_lfo_rate(active_mode, rate_hz);
    if xfade >= 1.0 || prev_mode == active_mode {
        act_rate
    } else {
        let prev_rate = mode_lfo_rate(prev_mode, rate_hz);
        prev_rate + xfade * (act_rate - prev_rate)
    }
}

#[inline(always)]
#[must_use]
fn eval_multichannel_tap(
    buffer: &[f32],
    (buf_frames, safe_channels, ch, write_frame): (usize, usize, usize, usize),
    mode: ChorusMode,
    (sr, depth, norm_p, fast_p): (f32, f32, f32, f32),
) -> f32 {
    match mode {
        ChorusMode::Classic => {
            let ch_norm = norm_p + ((ch & 1) as f32) * HALF_CYCLE_OFFSET;
            let delay = BASE_DELAY_SECONDS * sr
                + crate::fast_math::fast_sin_norm(ch_norm) * (MAX_MOD_DEPTH_SECONDS * sr * depth);
            read_cubic_hermite(buffer, buf_frames, safe_channels, ch, write_frame, delay)
        }
        ChorusMode::Ensemble => BbdAuxiliaryState::step_ensemble_channel(
            buffer,
            buf_frames,
            safe_channels,
            ch,
            write_frame,
            (norm_p, fast_p),
            (
                ENSEMBLE_BASE_DELAY_SECONDS * sr,
                ENSEMBLE_SLOW_MOD_SECONDS * sr * depth,
                ENSEMBLE_FAST_MOD_SECONDS * sr * depth,
            ),
        ),
        ChorusMode::Dimension => {
            let sign = if (ch & 1) == 0 { 1.0 } else { -1.0 };
            let delay = DIMENSION_BASE_DELAY_SECONDS * sr
                + sign * triangle_lfo_norm(norm_p) * (DIMENSION_MOD_DEPTH_SECONDS * sr * depth);
            read_cubic_hermite(
                buffer,
                buf_frames,
                safe_channels,
                ch,
                write_frame,
                delay.max(1.0),
            )
        }
    }
}

#[inline(always)]
#[must_use]
const fn sanitize_clamped(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    let finite = if value.is_finite() { value } else { fallback };
    finite.clamp(min, max)
}
