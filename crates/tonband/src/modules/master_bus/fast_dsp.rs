//! Register-resident stereo fast-paths for inner `MasterBusNode` stages.

use super::{MasterBusNode, fast_limiter::FastStereoLimiter};
use crate::{
    dsp::{ParameterSmoother, loudness_meter::LoudnessMeter, zdf_ladder::flush_denormal},
    fast_math::{
        FastMathExt, db_to_linear, fast_exp, fast_tan_for_filter_f64, trig::fast_tan_for_filter,
    },
    graph::{AudioBufferPool, DataBatch, DataValue},
    modules::{
        compressor::{CompressorNode, CytomicSvfDetector, SidechainFilterMode},
        exciter::ExciterNode,
        mono_maker::MonoMakerNode,
        spectral_balancer::{HIGH_SPLIT_HZ, LOW_SPLIT_HZ, MUD_SPLIT_HZ, SpectralBalancerNode},
    },
};

const BALANCER_SUBBLOCK_FRAMES: usize = 16;
const BALANCER_DETECTOR_TC_S: f32 = 0.3;
const BALANCER_GAIN_TC_S: f32 = 0.12;
const BALANCER_ENERGY_FLOOR: f32 = 1e-10;
const SVF_STATE_CLAMP: f32 = 64.0;
const BUTTERWORTH_K: f32 = core::f32::consts::SQRT_2;
const ALLPASS_TWO_K: f32 = 2.0 * core::f32::consts::SQRT_2;
const MAX_NYQUIST_RATIO: f32 = 0.49;

const EXCITER_CHUNK_FRAMES: usize = 256;
const EXCITER_DC_POLE: f32 = 0.990;
const UNITY_GAIN: f32 = 1.0;
const SWITCH_THRESHOLD: f32 = 0.5;

#[derive(Debug, Clone, Copy, Default)]
struct SvfCoeffs3 {
    a1: f32,
    a2: f32,
    a3: f32,
}

impl SvfCoeffs3 {
    #[inline]
    fn butterworth(cutoff: f32, sample_rate: f32) -> Self {
        let valid_sr = if sample_rate.is_finite() && sample_rate > 1.0 {
            sample_rate
        } else {
            1.0
        };
        let max_fc = valid_sr * MAX_NYQUIST_RATIO;
        let fc = if cutoff.is_finite() {
            cutoff.clamp(0.0, max_fc)
        } else {
            max_fc
        };
        let g = fast_tan_for_filter(fc, 1.0 / valid_sr);
        let a1 = 1.0 / (1.0 + g * (g + BUTTERWORTH_K));
        let a2 = g * a1;
        let a3 = g * a2;
        Self {
            a1: if a1.is_finite() { a1 } else { 0.0 },
            a2: if a2.is_finite() { a2 } else { 0.0 },
            a3: if a3.is_finite() { a3 } else { 0.0 },
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct StereoSvfState {
    ic1_l: f32,
    ic2_l: f32,
    ic1_r: f32,
    ic2_r: f32,
}

impl StereoSvfState {
    #[inline]
    const fn reset(&mut self) {
        self.ic1_l = 0.0;
        self.ic2_l = 0.0;
        self.ic1_r = 0.0;
        self.ic2_r = 0.0;
    }

    #[inline(always)]
    fn step_v1_v2(&mut self, xl: f32, xr: f32, c: SvfCoeffs3) -> (f32, f32, f32, f32) {
        let v3_l = xl - self.ic2_l;
        let v3_r = xr - self.ic2_r;
        let v1_l = c.a1 * self.ic1_l + c.a2 * v3_l;
        let v1_r = c.a1 * self.ic1_r + c.a2 * v3_r;
        let v2_l = self.ic2_l + c.a2 * self.ic1_l + c.a3 * v3_l;
        let v2_r = self.ic2_r + c.a2 * self.ic1_r + c.a3 * v3_r;
        self.ic1_l = 2.0 * v1_l - self.ic1_l;
        self.ic1_r = 2.0 * v1_r - self.ic1_r;
        self.ic2_l = 2.0 * v2_l - self.ic2_l;
        self.ic2_r = 2.0 * v2_r - self.ic2_r;
        (v1_l, v2_l, v1_r, v2_r)
    }

    #[inline(always)]
    fn step_lp(&mut self, xl: f32, xr: f32, c: SvfCoeffs3) -> (f32, f32) {
        let (_, v2_l, _, v2_r) = self.step_v1_v2(xl, xr, c);
        (v2_l, v2_r)
    }

    #[inline(always)]
    fn step_hp(&mut self, xl: f32, xr: f32, c: SvfCoeffs3) -> (f32, f32) {
        let (v1_l, v2_l, v1_r, v2_r) = self.step_v1_v2(xl, xr, c);
        (
            xl - BUTTERWORTH_K * v1_l - v2_l,
            xr - BUTTERWORTH_K * v1_r - v2_r,
        )
    }

    #[inline(always)]
    fn step_ap(&mut self, xl: f32, xr: f32, c: SvfCoeffs3) -> (f32, f32) {
        let (v1_l, _, v1_r, _) = self.step_v1_v2(xl, xr, c);
        (xl - ALLPASS_TWO_K * v1_l, xr - ALLPASS_TWO_K * v1_r)
    }

    #[inline]
    fn sanitize_and_flush(&mut self) {
        for s in [
            &mut self.ic1_l,
            &mut self.ic2_l,
            &mut self.ic1_r,
            &mut self.ic2_r,
        ] {
            *s = if s.is_finite() {
                flush_denormal(s.clamp(-SVF_STATE_CLAMP, SVF_STATE_CLAMP))
            } else {
                0.0
            };
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct StereoLr4State {
    lp1: StereoSvfState,
    lp2: StereoSvfState,
    hp1: StereoSvfState,
    hp2: StereoSvfState,
}

impl StereoLr4State {
    #[inline]
    const fn reset(&mut self) {
        self.lp1.reset();
        self.lp2.reset();
        self.hp1.reset();
        self.hp2.reset();
    }

    #[inline(always)]
    fn step(&mut self, xl: f32, xr: f32, c: SvfCoeffs3) -> ((f32, f32), (f32, f32)) {
        let (l1_l, l1_r) = self.lp1.step_lp(xl, xr, c);
        let low = self.lp2.step_lp(l1_l, l1_r, c);
        let (h1_l, h1_r) = self.hp1.step_hp(xl, xr, c);
        let high = self.hp2.step_hp(h1_l, h1_r, c);
        (low, high)
    }

    #[inline(always)]
    fn step_hp_only(&mut self, xl: f32, xr: f32, c: SvfCoeffs3) -> (f32, f32) {
        let (h1_l, h1_r) = self.hp1.step_hp(xl, xr, c);
        self.hp2.step_hp(h1_l, h1_r, c)
    }

    #[inline]
    fn sanitize_and_flush(&mut self) {
        self.lp1.sanitize_and_flush();
        self.lp2.sanitize_and_flush();
        self.hp1.sanitize_and_flush();
        self.hp2.sanitize_and_flush();
    }
}

#[derive(Debug)]
struct FastStereoBalancer {
    sample_rate: f32,
    c_low: SvfCoeffs3,
    c_mud: SvfCoeffs3,
    c_high: SvfCoeffs3,
    stage_low: StereoLr4State,
    stage_high: StereoLr4State,
    low_ap_high: StereoSvfState,
    mud_split: StereoLr4State,
    low_mud_ap: StereoSvfState,
    high_mud_ap: StereoSvfState,
    high_meter: StereoLr4State,
    e_low: f32,
    e_mud: f32,
    e_upper_mid: f32,
    e_high: f32,
    e_total: f32,
    detector_alpha: f32,
    low_gain_db: ParameterSmoother,
    mud_gain_db: ParameterSmoother,
    upper_mid_gain_db: ParameterSmoother,
    high_gain_db: ParameterSmoother,
    cur_gains: [f32; 4],
}

impl FastStereoBalancer {
    fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        let sr_f64 = f64::from(sr);
        let detector_alpha = 1.0 - libm::expf(-1.0 / (BALANCER_DETECTOR_TC_S * sr));
        Self {
            sample_rate: sr,
            c_low: SvfCoeffs3::butterworth(LOW_SPLIT_HZ, sr),
            c_mud: SvfCoeffs3::butterworth(MUD_SPLIT_HZ, sr),
            c_high: SvfCoeffs3::butterworth(HIGH_SPLIT_HZ, sr),
            stage_low: StereoLr4State::default(),
            stage_high: StereoLr4State::default(),
            low_ap_high: StereoSvfState::default(),
            mud_split: StereoLr4State::default(),
            low_mud_ap: StereoSvfState::default(),
            high_mud_ap: StereoSvfState::default(),
            high_meter: StereoLr4State::default(),
            e_low: BALANCER_ENERGY_FLOOR,
            e_mud: BALANCER_ENERGY_FLOOR,
            e_upper_mid: BALANCER_ENERGY_FLOOR,
            e_high: BALANCER_ENERGY_FLOOR,
            e_total: BALANCER_ENERGY_FLOOR,
            detector_alpha,
            low_gain_db: ParameterSmoother::new_with_time_constant(0.0, BALANCER_GAIN_TC_S, sr_f64),
            mud_gain_db: ParameterSmoother::new_with_time_constant(0.0, BALANCER_GAIN_TC_S, sr_f64),
            upper_mid_gain_db: ParameterSmoother::new_with_time_constant(
                0.0,
                BALANCER_GAIN_TC_S,
                sr_f64,
            ),
            high_gain_db: ParameterSmoother::new_with_time_constant(
                0.0,
                BALANCER_GAIN_TC_S,
                sr_f64,
            ),
            cur_gains: [UNITY_GAIN; 4],
        }
    }

    fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        if (sr - self.sample_rate).abs() < f32::EPSILON {
            return;
        }
        self.sample_rate = sr;
        let sr_f64 = f64::from(sr);
        self.detector_alpha = 1.0 - libm::expf(-1.0 / (BALANCER_DETECTOR_TC_S * sr));
        self.c_low = SvfCoeffs3::butterworth(LOW_SPLIT_HZ, sr);
        self.c_mud = SvfCoeffs3::butterworth(MUD_SPLIT_HZ, sr);
        self.c_high = SvfCoeffs3::butterworth(HIGH_SPLIT_HZ, sr);
        self.low_gain_db
            .set_alpha_from_time_constant(BALANCER_GAIN_TC_S, sr_f64);
        self.mud_gain_db
            .set_alpha_from_time_constant(BALANCER_GAIN_TC_S, sr_f64);
        self.upper_mid_gain_db
            .set_alpha_from_time_constant(BALANCER_GAIN_TC_S, sr_f64);
        self.high_gain_db
            .set_alpha_from_time_constant(BALANCER_GAIN_TC_S, sr_f64);
    }

    const fn reset(&mut self) {
        self.stage_low.reset();
        self.stage_high.reset();
        self.low_ap_high.reset();
        self.mud_split.reset();
        self.low_mud_ap.reset();
        self.high_mud_ap.reset();
        self.high_meter.reset();
        self.e_low = BALANCER_ENERGY_FLOOR;
        self.e_mud = BALANCER_ENERGY_FLOOR;
        self.e_upper_mid = BALANCER_ENERGY_FLOOR;
        self.e_high = BALANCER_ENERGY_FLOOR;
        self.e_total = BALANCER_ENERGY_FLOOR;
        self.low_gain_db.set_immediate(0.0);
        self.mud_gain_db.set_immediate(0.0);
        self.upper_mid_gain_db.set_immediate(0.0);
        self.high_gain_db.set_immediate(0.0);
        self.cur_gains = [UNITY_GAIN; 4];
    }

    fn advance_skipped_frames(&mut self, skipped_frames: usize) {
        if skipped_frames == 0 {
            return;
        }
        let db_low = self.low_gain_db.advance_n(skipped_frames);
        let db_mud = self.mud_gain_db.advance_n(skipped_frames);
        let db_um = self.upper_mid_gain_db.advance_n(skipped_frames);
        let db_high = self.high_gain_db.advance_n(skipped_frames);
        self.cur_gains = self.linear_gains_from_db([db_low, db_mud, db_um, db_high]);
    }

    #[inline]
    fn band_gain_db(band_e: f32, rest_e: f32, target: f32, boost: bool, max_db: f32) -> f32 {
        if band_e <= BALANCER_ENERGY_FLOOR || target <= 0.0 || target >= 1.0 {
            return 0.0;
        }
        let g_sq = (target / (1.0 - target)) * (rest_e / band_e);
        let gain_db = 3.010_3 * g_sq.max(BALANCER_ENERGY_FLOOR).fast_log2();
        if boost {
            gain_db.clamp(0.0, max_db)
        } else {
            gain_db.clamp(-max_db, 0.0)
        }
    }

    #[inline]
    fn linear_gains_from_db(&self, [db_low, db_mud, db_um, db_high]: [f32; 4]) -> [f32; 4] {
        let g_low = if db_low == 0.0 {
            1.0
        } else {
            db_to_linear(db_low)
        };
        let g_mud = if db_mud == 0.0 {
            1.0
        } else {
            db_to_linear(db_mud)
        };
        let g_um = if db_um == 0.0 {
            1.0
        } else {
            db_to_linear(db_um)
        };
        let g_high = if db_high == 0.0 {
            1.0
        } else {
            db_to_linear(db_high)
        };
        let total = self.e_total;
        let norm = if total > BALANCER_ENERGY_FLOOR && (g_low < 1.0 || g_mud < 1.0) {
            let out_power = self.e_low * g_low * g_low
                + self.e_mud * g_mud * g_mud
                + self.e_upper_mid * g_um * g_um
                + self.e_high * g_high * g_high;
            let ratio = (out_power / total).max(0.25);
            if ratio < 1.0 {
                (ratio.fast_log2() * -0.30).fast_exp2().clamp(1.0, 1.50)
            } else {
                1.0
            }
        } else {
            1.0
        };
        [g_low * norm, g_mud * norm, g_um * norm, g_high * norm]
    }

    #[inline]
    fn step_subblock_gains(&mut self, cfg: &SpectralBalancerNode, sub_frames: usize) -> [f32; 4] {
        let total = self.e_total;
        if total > BALANCER_ENERGY_FLOOR {
            let inv_total = 1.0 / total;
            let f_low = self.e_low * inv_total;
            let f_mud = self.e_mud * inv_total;
            let f_mid = (self.e_mud + self.e_upper_mid) * inv_total;
            let f_high = self.e_high * inv_total;

            let low_target = if f_low > cfg.low_max_fraction {
                Self::band_gain_db(
                    self.e_low,
                    (total - self.e_low).max(0.0),
                    cfg.low_max_fraction,
                    false,
                    cfg.max_low_cut_db,
                )
            } else {
                0.0
            };
            let mud_target = if f_mud > cfg.mud_max_fraction {
                Self::band_gain_db(
                    self.e_mud,
                    (total - self.e_mud).max(0.0),
                    cfg.mud_max_fraction,
                    false,
                    cfg.max_mud_cut_db,
                )
            } else {
                0.0
            };
            let um_target = if f_mid < cfg.mid_min_fraction {
                Self::band_gain_db(
                    self.e_upper_mid.max(BALANCER_ENERGY_FLOOR),
                    (total - self.e_upper_mid).max(0.0),
                    cfg.mid_min_fraction,
                    true,
                    cfg.max_mid_boost_db,
                )
            } else {
                0.0
            };
            let high_target = if f_high < cfg.high_min_fraction {
                Self::band_gain_db(
                    self.e_high,
                    (total - self.e_high).max(0.0),
                    cfg.high_min_fraction,
                    true,
                    cfg.max_high_boost_db,
                )
            } else if f_high > cfg.high_max_fraction {
                Self::band_gain_db(
                    self.e_high,
                    (total - self.e_high).max(0.0),
                    cfg.high_max_fraction,
                    false,
                    cfg.max_high_cut_db,
                )
            } else {
                0.0
            };
            self.low_gain_db.set_target(low_target);
            self.mud_gain_db.set_target(mud_target);
            self.upper_mid_gain_db.set_target(um_target);
            self.high_gain_db.set_target(high_target);
        }
        let db_low = self.low_gain_db.advance_n(sub_frames);
        let db_mud = self.mud_gain_db.advance_n(sub_frames);
        let db_um = self.upper_mid_gain_db.advance_n(sub_frames);
        let db_high = self.high_gain_db.advance_n(sub_frames);
        self.linear_gains_from_db([db_low, db_mud, db_um, db_high])
    }

    fn process_stereo_in_place(
        &mut self,
        cfg: &SpectralBalancerNode,
        raw: &mut [f32],
        frames: usize,
        sample_rate: f32,
    ) {
        if !cfg.enabled || frames == 0 || raw.len() < frames * 2 {
            return;
        }
        self.set_sample_rate(sample_rate);
        let alpha = self.detector_alpha;
        let keep = 1.0 - alpha;
        let c_low = self.c_low;
        let c_mud = self.c_mud;
        let c_high = self.c_high;

        let mut bands_l = [[0.0_f32; 4]; BALANCER_SUBBLOCK_FRAMES];
        let mut bands_r = [[0.0_f32; 4]; BALANCER_SUBBLOCK_FRAMES];
        let mut offset = 0;
        while offset < frames {
            let sub = (frames - offset).min(BALANCER_SUBBLOCK_FRAMES);
            let slice = &mut raw[offset * 2..(offset + sub) * 2];
            for (j, pair) in slice.as_chunks::<2>().0.iter().enumerate() {
                let xl = if pair[0].is_finite() { pair[0] } else { 0.0 };
                let xr = if pair[1].is_finite() { pair[1] } else { 0.0 };

                let ((low250_l, low250_r), (up250_l, up250_r)) = self.stage_low.step(xl, xr, c_low);
                let (low_raw_l, low_raw_r) = self.low_ap_high.step_ap(low250_l, low250_r, c_high);
                let ((mid_raw_l, mid_raw_r), (high_raw_l, high_raw_r)) =
                    self.stage_high.step(up250_l, up250_r, c_high);

                let ((m0, m1), (um0, um1)) = self.mud_split.step(mid_raw_l, mid_raw_r, c_mud);
                let (l0, l1) = self.low_mud_ap.step_ap(low_raw_l, low_raw_r, c_mud);
                let (h0, h1) = self.high_mud_ap.step_ap(high_raw_l, high_raw_r, c_mud);
                let (hp0, hp1) = self.high_meter.step_hp_only(xl, xr, c_high);

                bands_l[j] = [l0, m0, um0, h0];
                bands_r[j] = [l1, m1, um1, h1];

                self.e_low = alpha * (l0 * l0 + l1 * l1) + keep * self.e_low;
                self.e_mud = alpha * (m0 * m0 + m1 * m1) + keep * self.e_mud;
                self.e_upper_mid = alpha * (um0 * um0 + um1 * um1) + keep * self.e_upper_mid;
                self.e_high = alpha * (hp0 * hp0 + hp1 * hp1) + keep * self.e_high;
                self.e_total = alpha * (xl * xl + xr * xr) + keep * self.e_total;
            }

            let end_gains = self.step_subblock_gains(cfg, sub);
            let inv_sub = 1.0 / sub as f32;
            let [mut g0, mut g1, mut g2, mut g3] = self.cur_gains;
            let dg0 = (end_gains[0] - g0) * inv_sub;
            let dg1 = (end_gains[1] - g1) * inv_sub;
            let dg2 = (end_gains[2] - g2) * inv_sub;
            let dg3 = (end_gains[3] - g3) * inv_sub;

            for (j, pair) in slice.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                g0 += dg0;
                g1 += dg1;
                g2 += dg2;
                g3 += dg3;
                let [l0, m0, um0, h0] = bands_l[j];
                let [l1, m1, um1, h1] = bands_r[j];
                *pair = [
                    g0 * l0 + g1 * m0 + g2 * um0 + g3 * h0,
                    g0 * l1 + g1 * m1 + g2 * um1 + g3 * h1,
                ];
            }
            self.cur_gains = end_gains;
            offset += sub;
        }

        self.stage_low.sanitize_and_flush();
        self.stage_high.sanitize_and_flush();
        self.low_ap_high.sanitize_and_flush();
        self.mud_split.sanitize_and_flush();
        self.low_mud_ap.sanitize_and_flush();
        self.high_mud_ap.sanitize_and_flush();
        self.high_meter.sanitize_and_flush();
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct FastExciterChannel {
    ic1eq: f32,
    ic2eq: f32,
    dc_prev_in: f32,
    dc_prev_out: f32,
    dry_d0: f32,
    dry_d1: f32,
}

impl FastExciterChannel {
    #[inline]
    const fn reset(&mut self) {
        *self = Self {
            ic1eq: 0.0,
            ic2eq: 0.0,
            dc_prev_in: 0.0,
            dc_prev_out: 0.0,
            dry_d0: 0.0,
            dry_d1: 0.0,
        };
    }

    #[inline(always)]
    fn step_split(&mut self, input: f32, c: SvfCoeffs3) -> (f32, f32) {
        let x = if input.is_finite() { input } else { 0.0 };
        let v3 = x - self.ic2eq;
        let v1 = c.a1 * self.ic1eq + c.a2 * v3;
        let v2 = self.ic2eq + c.a2 * self.ic1eq + c.a3 * v3;
        let next_ic1 = 2.0 * v1 - self.ic1eq;
        let next_ic2 = 2.0 * v2 - self.ic2eq;
        if !next_ic1.is_finite() || !next_ic2.is_finite() {
            self.ic1eq = 0.0;
            self.ic2eq = 0.0;
            self.dry_d0 = 0.0;
            self.dry_d1 = 0.0;
            return (0.0, 0.0);
        }
        self.ic1eq = next_ic1;
        self.ic2eq = next_ic2;
        let hp = x - BUTTERWORTH_K * v1 - v2;
        let hf_dry = x - v2;
        let dry_aligned = v2 + self.dry_d0;
        self.dry_d0 = self.dry_d1;
        self.dry_d1 = if hf_dry.is_finite() { hf_dry } else { 0.0 };
        (
            if hp.is_finite() { hp } else { 0.0 },
            if dry_aligned.is_finite() {
                dry_aligned
            } else {
                0.0
            },
        )
    }

    #[inline(always)]
    fn step_dc_block(&mut self, shaped: f32) -> f32 {
        let s = if shaped.is_finite() { shaped } else { 0.0 };
        let dc_out = s - self.dc_prev_in + EXCITER_DC_POLE * self.dc_prev_out;
        if !dc_out.is_finite() {
            self.dc_prev_in = 0.0;
            self.dc_prev_out = 0.0;
            return 0.0;
        }
        self.dc_prev_in = s;
        self.dc_prev_out = dc_out;
        dc_out
    }

    #[inline]
    const fn flush(&mut self) {
        self.ic1eq = flush_denormal(self.ic1eq);
        self.ic2eq = flush_denormal(self.ic2eq);
        self.dc_prev_out = flush_denormal(self.dc_prev_out);
    }
}

/// Boxed register-friendly stereo DSP state for `MasterBusNode` (`size_of::<Box<Self>>() == 8 B`).
#[derive(Debug)]
pub(super) struct MasterBusFastState {
    balancer: FastStereoBalancer,
    exciter_ch: [FastExciterChannel; 2],
    pub(super) limiter: FastStereoLimiter,
    pub(super) lufs_meter: LoudnessMeter,
}

impl MasterBusFastState {
    pub(super) fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            balancer: FastStereoBalancer::new(sr),
            exciter_ch: [FastExciterChannel::default(); 2],
            limiter: FastStereoLimiter::new(),
            lufs_meter: LoudnessMeter::new(sr, 2),
        }
    }

    pub(super) fn activate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        self.balancer.set_sample_rate(sr);
        self.lufs_meter.set_sample_rate(sr);
        self.reset();
    }

    pub(super) fn reset(&mut self) {
        self.balancer.reset();
        self.exciter_ch[0].reset();
        self.exciter_ch[1].reset();
        self.limiter.reset();
        self.lufs_meter.reset();
    }

    pub(super) fn advance_skipped_frames(&mut self, balancer_enabled: bool, skipped_frames: usize) {
        if balancer_enabled {
            self.balancer.advance_skipped_frames(skipped_frames);
        }
    }
}

impl MasterBusNode {
    pub(super) fn process_balancer_fast(
        balancer_cfg: &mut SpectralBalancerNode,
        fast: &mut MasterBusFastState,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        if channels == 2 && raw.len() >= frames * 2 {
            fast.balancer
                .process_stereo_in_place(balancer_cfg, raw, frames, sample_rate);
        } else {
            balancer_cfg.process_in_place(raw, channels, frames, sample_rate);
        }
    }

    pub(super) fn process_mono_maker_fast(
        mono: &mut MonoMakerNode,
        last_fc: &mut f32,
        last_sr: &mut f32,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        if !mono.enabled || channels < 2 || frames == 0 || raw.is_empty() {
            return;
        }
        if channels != 2 || raw.len() < frames * 2 {
            mono.process_interleaved_in_place(raw, channels, frames, sample_rate);
            return;
        }
        let sr = sample_rate.max(1.0);
        let nyquist = sr * 0.45;
        let fc = if nyquist < 20.0 {
            nyquist
        } else {
            mono.crossover.clamp(20.0, nyquist)
        };
        if (fc - *last_fc).abs() > 0.01 || (sr - *last_sr).abs() > 0.5 {
            mono.sample_rate = sr;
            mono.lr_state[0].set_freq(fc, sr);
            mono.lr_state[1].set_freq(fc, sr);
            *last_fc = fc;
            *last_sr = sr;
        }
        let c = SvfCoeffs3 {
            a1: mono.lr_state[0].lp1.a1,
            a2: mono.lr_state[0].lp1.a2,
            a3: mono.lr_state[0].lp1.a3,
        };
        let mut st = StereoLr4State {
            lp1: StereoSvfState {
                ic1_l: mono.lr_state[0].lp1.ic1eq,
                ic2_l: mono.lr_state[0].lp1.ic2eq,
                ic1_r: mono.lr_state[1].lp1.ic1eq,
                ic2_r: mono.lr_state[1].lp1.ic2eq,
            },
            lp2: StereoSvfState {
                ic1_l: mono.lr_state[0].lp2.ic1eq,
                ic2_l: mono.lr_state[0].lp2.ic2eq,
                ic1_r: mono.lr_state[1].lp2.ic1eq,
                ic2_r: mono.lr_state[1].lp2.ic2eq,
            },
            hp1: StereoSvfState {
                ic1_l: mono.lr_state[0].hp1.ic1eq,
                ic2_l: mono.lr_state[0].hp1.ic2eq,
                ic1_r: mono.lr_state[1].hp1.ic1eq,
                ic2_r: mono.lr_state[1].hp1.ic2eq,
            },
            hp2: StereoSvfState {
                ic1_l: mono.lr_state[0].hp2.ic1eq,
                ic2_l: mono.lr_state[0].hp2.ic2eq,
                ic1_r: mono.lr_state[1].hp2.ic1eq,
                ic2_r: mono.lr_state[1].hp2.ic2eq,
            },
        };
        let mono_amt = mono.mono_amount;
        let half_width = 0.5 * mono.stereo_width;
        for pair in raw[..frames * 2].as_chunks_mut::<2>().0 {
            let [l, r] = *pair;
            if !l.is_finite() || !r.is_finite() {
                *pair = [0.0, 0.0];
                continue;
            }
            let ((low_l, low_r), (high_l, high_r)) = st.step(l, r, c);
            let low_mono = f32::midpoint(low_l, low_r);
            let out_low_l = low_l + mono_amt * (low_mono - low_l);
            let out_low_r = low_r + mono_amt * (low_mono - low_r);
            let high_mid = f32::midpoint(high_l, high_r);
            let scaled_side = (high_l - high_r) * half_width;
            *pair = [
                out_low_l + high_mid + scaled_side,
                out_low_r + high_mid - scaled_side,
            ];
        }
        st.sanitize_and_flush();
        (mono.lr_state[0].lp1.ic1eq, mono.lr_state[0].lp1.ic2eq) = (st.lp1.ic1_l, st.lp1.ic2_l);
        (mono.lr_state[1].lp1.ic1eq, mono.lr_state[1].lp1.ic2eq) = (st.lp1.ic1_r, st.lp1.ic2_r);
        (mono.lr_state[0].lp2.ic1eq, mono.lr_state[0].lp2.ic2eq) = (st.lp2.ic1_l, st.lp2.ic2_l);
        (mono.lr_state[1].lp2.ic1eq, mono.lr_state[1].lp2.ic2eq) = (st.lp2.ic1_r, st.lp2.ic2_r);
        (mono.lr_state[0].hp1.ic1eq, mono.lr_state[0].hp1.ic2eq) = (st.hp1.ic1_l, st.hp1.ic2_l);
        (mono.lr_state[1].hp1.ic1eq, mono.lr_state[1].hp1.ic2eq) = (st.hp1.ic1_r, st.hp1.ic2_r);
        (mono.lr_state[0].hp2.ic1eq, mono.lr_state[0].hp2.ic2eq) = (st.hp2.ic1_l, st.hp2.ic2_l);
        (mono.lr_state[1].hp2.ic1eq, mono.lr_state[1].hp2.ic2eq) = (st.hp2.ic1_r, st.hp2.ic2_r);
    }

    pub(super) fn try_process_comp_in_place(
        comp: &mut CompressorNode,
        batch: &mut DataBatch,
        sc_in: &mut Option<DataValue>,
        frames: usize,
        pool: &mut AudioBufferPool,
        sample_rate: f32,
    ) -> bool {
        if comp.lookahead > 0.0
            || comp.sc_listen
            || comp.detection_mode > 0.0
            || comp.auto_release
            || comp.auto_makeup > 0.5
        {
            return false;
        }
        let Some(DataValue::Audio(buf)) = batch.get_mut(0) else {
            return false;
        };
        if buf.channels != 2 || frames == 0 {
            return false;
        }
        buf.bake_gain();
        let raw = buf.as_raw_mut();
        if raw.len() < frames * 2 {
            return false;
        }
        if let Some(DataValue::Audio(sc_buf)) = sc_in.as_mut() {
            sc_buf.bake_gain();
        }
        let sr = sample_rate.max(8000.0);
        if (sr - comp.sample_rate).abs() > 1.0 {
            comp.sample_rate = sr;
            comp.makeup_smoother
                .set_alpha_from_time_constant(0.005, f64::from(sr));
        } else {
            comp.sample_rate = sr;
        }
        comp.makeup_smoother.set_target(comp.makeup);

        let effective_hpf = comp.effective_sc_hpf_hz();
        let filter_active =
            effective_hpf > 20.0 || comp.sc_filter_mode == SidechainFilterMode::BandPass;
        let filter_mode = comp.sc_filter_mode;
        let (sc_a1, sc_a2, sc_a3) = if filter_active {
            CytomicSvfDetector::compute_coeffs(effective_hpf, sr)
        } else {
            (0.0, 0.0, 0.0)
        };
        let attack_coeff = if comp.attack > 0.001 {
            fast_exp(-1.0 / (comp.attack * 0.001 * sr))
        } else {
            0.0
        };
        let release_coeff = if comp.release > 0.001 {
            fast_exp(-1.0 / (comp.release * 0.001 * sr))
        } else {
            0.0
        };
        let slope = 1.0 - 1.0 / comp.ratio.max(1.0);
        let knee = comp.knee;
        let thresh = comp.thresh;
        let thresh_lin = db_to_linear(if knee > 0.001 {
            thresh - knee * 0.5
        } else {
            thresh
        });
        let settled_makeup_lin = if comp.makeup_smoother.is_settled() {
            let m = comp.makeup_smoother.current;
            Some(if m.abs() <= 1e-6 {
                1.0
            } else {
                db_to_linear(m)
            })
        } else {
            None
        };

        let sc_opt = sc_in
            .as_ref()
            .and_then(DataValue::as_audio)
            .map(|b| (b.as_raw(), b.channels));
        let mut env = comp.envelope.max(0.0);
        let [svf_l, svf_r, ..] = &mut comp.sc_svf_channels;
        for (i, pair) in raw[..frames * 2]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            let (mut sc_l, mut sc_r) = if let Some((sc_raw, sc_ch)) = sc_opt {
                let base = i * sc_ch;
                let sl = sc_raw.get(base).copied().unwrap_or(0.0);
                let sr_v = if sc_ch > 1 {
                    sc_raw.get(base + 1).copied().unwrap_or(0.0)
                } else {
                    sl
                };
                (sl, sr_v)
            } else {
                (*pair).into()
            };
            if filter_active {
                sc_l = svf_l.process_with_coeffs(sc_l, sc_a1, sc_a2, sc_a3, filter_mode);
                sc_r = svf_r.process_with_coeffs(sc_r, sc_a1, sc_a2, sc_a3, filter_mode);
            }
            let det = sc_l.abs().max(sc_r.abs());
            let makeup = comp.makeup_smoother.process();
            let gain = if det <= thresh_lin && env <= 1e-6 {
                env = 0.0;
                settled_makeup_lin.unwrap_or_else(|| {
                    if makeup.abs() <= 1e-6 {
                        1.0
                    } else {
                        db_to_linear(makeup)
                    }
                })
            } else {
                let mut target_gr = 0.0_f32;
                if det > thresh_lin {
                    let over = (if det > 1e-6 {
                        20.0 * det.fast_log10()
                    } else {
                        -120.0
                    }) - thresh;
                    if knee > 0.001 {
                        let hk = knee * 0.5;
                        if over > hk {
                            target_gr = over * slope;
                        } else if over > -hk {
                            let d = over + hk;
                            target_gr = slope * ((d * d) / (2.0 * knee));
                        }
                    } else if over > 0.0 {
                        target_gr = over * slope;
                    }
                }
                let coeff = if target_gr > env {
                    attack_coeff
                } else {
                    release_coeff
                };
                env = coeff * env + (1.0 - coeff) * target_gr;
                if !env.is_finite() {
                    env = 0.0;
                }
                let g_db = makeup - env;
                if g_db.abs() <= 1e-6 {
                    1.0
                } else {
                    db_to_linear(g_db)
                }
            };
            pair[0] *= gain;
            pair[1] *= gain;
        }
        comp.envelope = env;
        comp.slow_envelope = env;
        comp.sc_svf = comp.sc_svf_channels[0];
        if let Some(sc_val) = sc_in.take() {
            sc_val.recycle(pool);
        }
        true
    }

    pub(super) fn process_exciter_chunked(
        exciter: &mut ExciterNode,
        fast: &mut MasterBusFastState,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        let mix = exciter.mix.clamp(0.0, 1.0);
        if mix <= 0.0 || exciter.bypass > SWITCH_THRESHOLD || channels == 0 || frames == 0 {
            return;
        }
        if channels != 2 || raw.len() < frames * 2 {
            exciter.process_interleaved_in_place(raw, channels, frames, sample_rate);
            return;
        }
        exciter.oversampler.ensure(2, EXCITER_CHUNK_FRAMES);
        let sr = sample_rate.max(8000.0);
        let cutoff = exciter.freq.clamp(800.0, (sr * 0.45).min(12000.0));
        let g = fast_tan_for_filter_f64(f64::from(cutoff), 1.0 / f64::from(sr)) as f32;
        let a1 = 1.0 / (1.0 + g * (g + BUTTERWORTH_K));
        let coeffs = SvfCoeffs3 {
            a1,
            a2: g * a1,
            a3: g * g * a1,
        };
        let d = exciter.drive.clamp(0.0, 1.0);
        let gain = 1.0 + d * 6.0;
        let inv_gain = 1.0 / gain;
        let asym_scale = 0.25 * d * gain;

        let mut hp_l = [0.0_f32; EXCITER_CHUNK_FRAMES];
        let mut hp_r = [0.0_f32; EXCITER_CHUNK_FRAMES];
        let mut dry_l = [0.0_f32; EXCITER_CHUNK_FRAMES];
        let mut dry_r = [0.0_f32; EXCITER_CHUNK_FRAMES];
        let [mut ch_l, mut ch_r] = fast.exciter_ch;

        let mut offset = 0;
        while offset < frames {
            let chunk = (frames - offset).min(EXCITER_CHUNK_FRAMES);
            let slice = &mut raw[offset * 2..(offset + chunk) * 2];
            for (j, pair) in slice.as_chunks::<2>().0.iter().enumerate() {
                let (hl, dl) = ch_l.step_split(pair[0], coeffs);
                let (hr, dr) = ch_r.step_split(pair[1], coeffs);
                hp_l[j] = hl;
                dry_l[j] = dl;
                hp_r[j] = hr;
                dry_r[j] = dr;
            }
            let shaper = |x: f32| {
                let asym = asym_scale * x * x;
                ((x * gain + asym).fast_tanh() - asym.fast_tanh()) * inv_gain
            };
            if !exciter.oversampler.try_process_stereo_planar(
                &mut hp_l[..chunk],
                &mut hp_r[..chunk],
                shaper,
            ) {
                exciter
                    .oversampler
                    .process_channel(0, &mut hp_l[..chunk], shaper);
                exciter
                    .oversampler
                    .process_channel(1, &mut hp_r[..chunk], shaper);
            }
            for (j, pair) in slice.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let exc_l = ch_l.step_dc_block(hp_l[j]);
                let exc_r = ch_r.step_dc_block(hp_r[j]);
                let out_l = dry_l[j] + exc_l * mix;
                let out_r = dry_r[j] + exc_r * mix;
                *pair = [
                    if out_l.is_finite() { out_l } else { 0.0 },
                    if out_r.is_finite() { out_r } else { 0.0 },
                ];
            }
            offset += chunk;
        }
        ch_l.flush();
        ch_r.flush();
        fast.exciter_ch = [ch_l, ch_r];
    }
}
