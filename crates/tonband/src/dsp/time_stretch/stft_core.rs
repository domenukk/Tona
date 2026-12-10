//! Reusable zero-phase (`fftshift`-centered) multi-channel STFT frame engine (`no_std + alloc`).
//!
//! Shared as the Single Source of Truth across one-shot constant-speed stretching, variable-rate
//! speed ramps, single-band PGHI/IPL, 3-band multi-resolution HPSS, and stateful streaming
//! [`super::OfflineStretchSession`].

use alloc::{vec, vec::Vec};
use core::f32::consts::TAU;

use num_complex::Complex;

use super::{
    hpss::{HpssDelayLine, HpssFrameInput, noise_incoherent_ola_gain},
    multires::BandPassMask,
    offline::{OVERLAP_DIVISOR, OfflineStretchAlgorithm, OfflineStretchConfig},
    pghi::{FramePhaseInput, MAG_DOMINANCE_FLOOR, PhaseTrackerState, wrap_phase_tau},
    phase_vocoder::{DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR, extract_cepstral_envelope_with_divisor},
    rfft::{RealFftPlan, RealFftSpec},
};

/// Hop geometry and output-buffer destination coordinates for one STFT frame.
#[derive(Debug, Clone, Copy)]
pub(super) struct FrameCursor {
    pub(super) cur_ana_hop: usize,
    pub(super) cur_syn_hop: usize,
    pub(super) syn_pos: usize,
    pub(super) out_origin: usize,
}

/// Mutable overlap-add accumulator target passed to [`StftFrameCore`].
pub(super) struct OlaTarget<'a> {
    pub(super) accum: &'a mut [f32],
    pub(super) weights: &'a mut [f32],
}

const FORMANT_GAIN_MAX: f32 = 20.0;
const FORMANT_NOISE_FLOOR: f32 = 1.0e-6;
const FORMANT_RMS_NORM_MIN: f32 = 0.4;
const FORMANT_RMS_NORM_MAX: f32 = 2.5;
/// Hysteresis multiplier preventing unnecessary master-channel toggling on equal-amplitude stereo.
const MASTER_CH_HYSTERESIS: f32 = 1.05;

fn build_periodic_hann(n: usize) -> Vec<f32> {
    let mut window = vec![0.0_f32; n];
    let denom = n as f32;
    for (i, w) in window.iter_mut().enumerate() {
        *w = 0.5 * (1.0 - libm::cosf(TAU * (i as f32) / denom));
    }
    window
}

/// Shared zero-phase STFT analyzer/synthesizer with optional band mask and centered 3-way HPSS.
#[derive(Debug, Clone)]
pub(super) struct StftFrameCore<S: RealFftSpec> {
    window: Vec<f32>,
    rfft: RealFftPlan<S>,
    channels: usize,
    use_pghi: bool,
    pitch_ratio: f32,
    has_pitch_shift: bool,
    preserve_formants: bool,
    transient_sensitivity: f32,
    freq_per_bin: f32,
    /// Passband `[active_lo..=active_hi]` actually synthesized into the IFFT.
    active_lo: usize,
    active_hi: usize,
    /// Guarded context `[ctx_lo..=ctx_hi]` analyzed for HPSS/PGHI continuity across crossovers.
    ctx_lo: usize,
    ctx_hi: usize,
    /// Optional complementary band-pass gain curve (`len == half + 1`), `None` = full-band unity.
    band_gains: Option<Vec<f32>>,
    /// Precomputed `sqrt(band_gains)` for constant-power crossover on incoherent HPSS noise.
    band_sqrt_gains: Option<Vec<f32>>,
    time_scratch: Vec<f32>,
    spec_scratch: Vec<Complex<f32>>,
    ch_mag: Vec<Vec<f32>>,
    ch_phase: Vec<Vec<f32>>,
    ch_prev_phase: Vec<Vec<f32>>,
    ch_syn_mag: Vec<Vec<f32>>,
    ch_syn_phase: Vec<Vec<f32>>,
    joint_mag: Vec<f32>,
    prev_joint_mag: Vec<f32>,
    master_phase: Vec<f32>,
    master_prev_same_ch: Vec<f32>,
    master_prev_same_ch_syn: Vec<f32>,
    master_phase_accum: Vec<f32>,
    prev_best_ch: Vec<usize>,
    tracker: PhaseTrackerState,
    // Optional centered 3-way HPSS lookahead pipeline.
    hpss: Option<HpssDelayLine>,
    w_h: Vec<f32>,
    w_p: Vec<f32>,
    w_n: Vec<f32>,
    noise_phase: Vec<f32>,
    // Half-size scratch only allocated when pitch shifting with formant preservation.
    env_mag_scratch: Vec<f32>,
    env_out_scratch: Vec<f32>,
    env_log_scratch: Vec<f32>,
    env_cep_scratch: Vec<Complex<f32>>,
    first_frame: bool,
    last_emitted_syn_pos: Option<usize>,
}

impl<S: RealFftSpec> StftFrameCore<S> {
    #[must_use]
    pub(crate) fn new(
        channels: usize,
        config: OfflineStretchConfig,
        band_mask: Option<BandPassMask>,
        hpss_stride: Option<usize>,
    ) -> Self {
        let n = S::SIZE;
        let half = S::HALF;
        let bins = half + 1;
        let pitch_ratio = if config.pitch_ratio.is_finite() && config.pitch_ratio > 0.05 {
            config.pitch_ratio.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let has_pitch_shift = (pitch_ratio - 1.0).abs() > 1.0e-3;
        let use_pghi = !matches!(config.algorithm, OfflineStretchAlgorithm::PhaseVocoder);
        let need_formants = has_pitch_shift && config.preserve_formants;

        let (active_lo, active_hi, ctx_lo, ctx_hi, band_gains, band_sqrt_gains) = match band_mask {
            Some(mask) => (
                mask.active_lo,
                mask.active_hi,
                mask.ctx_lo,
                mask.ctx_hi,
                Some(mask.gains),
                Some(mask.sqrt_gains),
            ),
            None => (0, half, 0, half, None, None),
        };

        let hpss = hpss_stride.map(|stride| {
            HpssDelayLine::new(channels, ctx_lo, ctx_hi, active_lo, active_hi, stride)
        });
        let has_hpss = hpss.is_some();

        Self {
            window: build_periodic_hann(n),
            rfft: RealFftPlan::new(),
            channels,
            use_pghi,
            pitch_ratio,
            has_pitch_shift,
            preserve_formants: config.preserve_formants,
            transient_sensitivity: config.transient_sensitivity,
            freq_per_bin: TAU / (n as f32),
            active_lo,
            active_hi,
            ctx_lo,
            ctx_hi,
            band_gains,
            band_sqrt_gains,
            time_scratch: vec![0.0; n],
            spec_scratch: vec![Complex::new(0.0, 0.0); bins],
            ch_mag: vec![vec![0.0; bins]; channels],
            ch_phase: vec![vec![0.0; bins]; channels],
            ch_prev_phase: vec![vec![0.0; bins]; channels],
            ch_syn_mag: vec![vec![0.0; bins]; channels],
            ch_syn_phase: vec![vec![0.0; bins]; channels],
            joint_mag: vec![0.0; bins],
            prev_joint_mag: vec![0.0; bins],
            master_phase: vec![0.0; bins],
            master_prev_same_ch: vec![0.0; bins],
            master_prev_same_ch_syn: vec![0.0; bins],
            master_phase_accum: vec![0.0; bins],
            prev_best_ch: vec![0; bins],
            tracker: PhaseTrackerState::new(half),
            hpss,
            w_h: if has_hpss {
                vec![1.0; bins]
            } else {
                Vec::new()
            },
            w_p: if has_hpss {
                vec![0.0; bins]
            } else {
                Vec::new()
            },
            w_n: if has_hpss {
                vec![0.0; bins]
            } else {
                Vec::new()
            },
            noise_phase: if has_hpss {
                vec![0.0; bins]
            } else {
                Vec::new()
            },
            env_mag_scratch: if need_formants {
                vec![0.0; half]
            } else {
                Vec::new()
            },
            env_out_scratch: if need_formants {
                vec![0.0; half]
            } else {
                Vec::new()
            },
            env_log_scratch: if need_formants {
                vec![0.0; half]
            } else {
                Vec::new()
            },
            env_cep_scratch: if need_formants {
                vec![Complex::new(0.0, 0.0); half]
            } else {
                Vec::new()
            },
            first_frame: true,
            last_emitted_syn_pos: None,
        }
    }

    #[inline]
    #[must_use]
    pub(crate) const fn last_emitted_syn_pos(&self) -> usize {
        match self.last_emitted_syn_pos {
            Some(pos) => pos,
            None => 0,
        }
    }

    pub(crate) fn reset(&mut self) {
        for v in &mut self.ch_prev_phase {
            v.fill(0.0);
        }
        for v in &mut self.ch_syn_phase {
            v.fill(0.0);
        }
        self.prev_joint_mag.fill(0.0);
        self.master_phase_accum.fill(0.0);
        self.prev_best_ch.fill(0);
        self.tracker.reset();
        if let Some(hpss) = &mut self.hpss {
            hpss.reset();
        }
        self.first_frame = true;
        self.last_emitted_syn_pos = None;
    }

    /// Analyzes one `N`-frame zero-phase (`fftshift`-centered) block per channel and synthesizes
    /// any ready frames (immediately when HPSS is off; after centered lookahead when HPSS is on).
    pub(super) fn push_frame<F>(
        &mut self,
        cursor: FrameCursor,
        ola: &mut OlaTarget<'_>,
        mut sample_at: F,
    ) where
        F: FnMut(usize, usize) -> f32,
    {
        let half = S::HALF;
        let channels = self.channels;
        // Include ±4-bin margin so HPSS vertical frequency medians read genuine edge spectrum.
        let mag_lo = if self.hpss.is_some() {
            self.ctx_lo.saturating_sub(4)
        } else {
            self.ctx_lo
        };
        let mag_hi = if self.hpss.is_some() {
            (self.ctx_hi + 4).min(half)
        } else {
            self.ctx_hi
        };

        self.joint_mag[mag_lo..=mag_hi].fill(0.0);
        for ch in 0..channels {
            // Zero-phase fftshift: center `window[half] == 1.0` at index 0 to eliminate ±π
            // inter-bin phase alternation.
            for i in 0..half {
                let raw_hi = sample_at(ch, i + half);
                let clean_hi = if raw_hi.is_finite() { raw_hi } else { 0.0 };
                self.time_scratch[i] = clean_hi * self.window[i + half];

                let raw_lo = sample_at(ch, i);
                let clean_lo = if raw_lo.is_finite() { raw_lo } else { 0.0 };
                self.time_scratch[i + half] = clean_lo * self.window[i];
            }
            self.rfft
                .forward(&self.time_scratch, &mut self.spec_scratch);
            for k in mag_lo..=mag_hi {
                let c = self.spec_scratch[k];
                let m2 = c.re * c.re + c.im * c.im;
                self.ch_mag[ch][k] = libm::sqrtf(m2);
                if k >= self.ctx_lo && k <= self.ctx_hi {
                    self.ch_phase[ch][k] = libm::atan2f(c.im, c.re);
                }
                self.joint_mag[k] += m2;
            }
        }
        let inv_ch = 1.0 / (channels as f32);
        for jm in &mut self.joint_mag[mag_lo..=mag_hi] {
            *jm = libm::sqrtf(*jm * inv_ch);
        }

        if let Some(hpss) = &mut self.hpss {
            hpss.push_frame(&HpssFrameInput {
                cur_ana_hop: cursor.cur_ana_hop,
                cur_syn_hop: cursor.cur_syn_hop,
                syn_pos: cursor.syn_pos,
                half,
                full_joint_mag: &self.joint_mag,
                ch_mag: &self.ch_mag,
                ch_phase: &self.ch_phase,
            });
            self.drain_hpss(false, ola, cursor.out_origin);
        } else {
            self.process_ready_direct(cursor, ola, false, 1.0);
        }
    }

    /// Flushes all remaining edge-clamped frames held inside the centered HPSS lookahead queue.
    pub(super) fn flush_pending(&mut self, ola: &mut OlaTarget<'_>, out_origin: usize) {
        if self.hpss.is_some() {
            self.drain_hpss(true, ola, out_origin);
        }
    }

    fn drain_hpss(&mut self, flushing: bool, ola: &mut OlaTarget<'_>, out_origin: usize) {
        loop {
            let meta = {
                let Some(hpss) = self.hpss.as_ref() else {
                    return;
                };
                if !hpss.has_ready(flushing) {
                    return;
                }
                let buf_lo = hpss.buf_lo();
                let buf_len = hpss.buf_len();
                let (frame, perc_focus) =
                    hpss.compute_ready_masks(&mut self.w_h, &mut self.w_p, &mut self.w_n);
                self.joint_mag[buf_lo..buf_lo + buf_len].copy_from_slice(&frame.joint_mag);
                for ch in 0..self.channels {
                    let src = ch * buf_len;
                    self.ch_mag[ch][buf_lo..buf_lo + buf_len]
                        .copy_from_slice(&frame.ch_mag[src..src + buf_len]);
                    self.ch_phase[ch][buf_lo..buf_lo + buf_len]
                        .copy_from_slice(&frame.ch_phase[src..src + buf_len]);
                }
                (
                    FrameCursor {
                        cur_ana_hop: frame.cur_ana_hop,
                        cur_syn_hop: frame.cur_syn_hop,
                        syn_pos: frame.syn_pos,
                        out_origin,
                    },
                    perc_focus,
                )
            };
            if let Some(hpss) = self.hpss.as_mut() {
                hpss.advance();
            }
            self.process_ready_direct(meta.0, ola, true, meta.1);
        }
    }

    fn process_ready_direct(
        &mut self,
        cursor: FrameCursor,
        ola: &mut OlaTarget<'_>,
        use_hpss: bool,
        perc_focus: f32,
    ) {
        let cur_ana_hop = cursor.cur_ana_hop;
        let cur_syn_hop = cursor.cur_syn_hop;
        let syn_pos = cursor.syn_pos;
        let out_origin = cursor.out_origin;
        let out_accum = &mut *ola.accum;
        let out_weights = &mut *ola.weights;
        let half = S::HALF;
        let channels = self.channels;
        let ctx_lo = self.ctx_lo;
        let ctx_hi = self.ctx_hi;

        for k in ctx_lo..=ctx_hi {
            let mut best_ch = self.prev_best_ch[k].min(channels - 1);
            let mut best_m = self.ch_mag[best_ch][k];
            let switch_thresh = best_m * MASTER_CH_HYSTERESIS;
            for (ch, mags) in self.ch_mag.iter().enumerate() {
                if ch == best_ch {
                    continue;
                }
                let m = mags[k];
                if m > switch_thresh && m > best_m {
                    best_m = m;
                    best_ch = ch;
                }
            }
            self.prev_best_ch[k] = best_ch;
            self.master_phase[k] = self.ch_phase[best_ch][k];
            // Seed BOTH analysis and synthesis previous phase from the SAME dominant channel!
            self.master_prev_same_ch[k] = self.ch_prev_phase[best_ch][k];
            self.master_prev_same_ch_syn[k] = self.ch_syn_phase[best_ch][k];
        }

        let ana_f = cur_ana_hop.max(1) as f32;
        let syn_f = cur_syn_hop as f32;
        let inp = FramePhaseInput {
            bin_lo: ctx_lo,
            bin_hi: ctx_hi,
            freq_per_bin: self.freq_per_bin,
            ana_hop: ana_f,
            syn_hop: syn_f,
            transient_sensitivity: self.transient_sensitivity,
            joint_mag: &self.joint_mag,
            prev_joint_mag: &self.prev_joint_mag,
            master_phase: &self.master_phase,
            master_prev_same_ch_phase: &self.master_prev_same_ch,
            master_prev_same_ch_syn_phase: &self.master_prev_same_ch_syn,
            hpss_harmonic_weight: if use_hpss { Some(&self.w_h) } else { None },
        };
        if self.use_pghi {
            self.tracker
                .update_pghi(&inp, self.first_frame, &mut self.master_phase_accum);
        } else {
            self.tracker
                .update_ipl(&inp, self.first_frame, &mut self.master_phase_accum);
        }
        self.first_frame = false;
        self.prev_joint_mag[ctx_lo..=ctx_hi].copy_from_slice(&self.joint_mag[ctx_lo..=ctx_hi]);

        // Draw one shared random phase per active bin for HPSS residual noise so stereo phase
        // deltas `ch_phase - master_phase` remain locked (preserving pan and stereo width).
        let eff_syn_hop = if cur_syn_hop == 0 {
            (S::SIZE / OVERLAP_DIVISOR).max(1)
        } else {
            cur_syn_hop
        };
        let noise_gain = if use_hpss {
            for k in self.active_lo..=self.active_hi {
                if self.w_n[k] > 0.0 {
                    self.noise_phase[k] = self.tracker.next_random_phase();
                }
            }
            noise_incoherent_ola_gain(S::SIZE, eff_syn_hop)
        } else {
            1.0
        };

        let hop_ratio = syn_f / ana_f;
        let out_offset = syn_pos - out_origin;
        for ch in 0..channels {
            for k in ctx_lo..=ctx_hi {
                let locked = if self.joint_mag[k] > MAG_DOMINANCE_FLOOR {
                    wrap_phase_tau(
                        self.master_phase_accum[k] + (self.ch_phase[ch][k] - self.master_phase[k]),
                    )
                } else {
                    let expected = self.freq_per_bin * (k as f32) * ana_f;
                    let delta =
                        wrap_phase_tau(self.ch_phase[ch][k] - self.ch_prev_phase[ch][k] - expected);
                    wrap_phase_tau(self.ch_syn_phase[ch][k] + (expected + delta) * hop_ratio)
                };
                self.ch_syn_phase[ch][k] = locked;
                self.ch_syn_mag[ch][k] = self.ch_mag[ch][k];
            }

            if use_hpss && !self.has_pitch_shift {
                self.synthesize_channel_hpss(ch, perc_focus, noise_gain);
            } else {
                self.synthesize_channel_standard(ch);
            }
            self.ch_prev_phase[ch][ctx_lo..=ctx_hi]
                .copy_from_slice(&self.ch_phase[ch][ctx_lo..=ctx_hi]);

            self.rfft
                .inverse(&self.spec_scratch, &mut self.time_scratch);
            // Inverse zero-phase fftshift and synthesis Hann overlap-add.
            for i in 0..half {
                let w_lo = self.window[i];
                let s_lo = self.time_scratch[i + half] * w_lo;
                let dst_lo = out_offset + i;
                if s_lo.is_finite() {
                    out_accum[dst_lo * channels + ch] += s_lo;
                }
                let w_hi = self.window[i + half];
                let s_hi = self.time_scratch[i] * w_hi;
                let dst_hi = out_offset + i + half;
                if s_hi.is_finite() {
                    out_accum[dst_hi * channels + ch] += s_hi;
                }
                if ch == 0 {
                    out_weights[dst_lo] += w_lo * w_lo;
                    out_weights[dst_hi] += w_hi * w_hi;
                }
            }
        }
        self.last_emitted_syn_pos = Some(syn_pos);
    }

    fn synthesize_channel_hpss(&mut self, ch: usize, perc_focus: f32, noise_gain: f32) {
        let half = S::HALF;
        self.spec_scratch.fill(Complex::new(0.0, 0.0));
        let gains = self.band_gains.as_deref();
        let sqrt_gains = self.band_sqrt_gains.as_deref();

        for k in self.active_lo..=self.active_hi {
            let mag = self.ch_syn_mag[ch][k];
            if mag <= 0.0 {
                continue;
            }
            let bg = gains.map_or(1.0, |g| g[k]);
            if bg <= 0.0 {
                continue;
            }
            let inter_ch = self.ch_phase[ch][k] - self.master_phase[k];
            // Keep real-only DC and Nyquist bins strictly coherent.
            if k == 0 || k == half {
                let p = self.ch_syn_phase[ch][k];
                let re = mag * bg * crate::fast_math::fast_cos(p);
                self.spec_scratch[k] = Complex::new(re, 0.0);
                continue;
            }
            let wh = self.w_h[k];
            let wp = self.w_p[k];
            let wn = self.w_n[k];
            let mut re = 0.0_f32;
            let mut im = 0.0_f32;

            let w_coh = wh + wp;
            if w_coh > 0.0 {
                let (phi_coh, focus) = if wh >= wp {
                    (self.ch_syn_phase[ch][k], 1.0)
                } else {
                    (self.ch_phase[ch][k], 1.0 - wp + wp * perc_focus)
                };
                // Constant-power H/P vs N mixing + constant-amplitude crossover for coherent bands.
                let amp = mag * bg * libm::sqrtf(w_coh) * focus;
                re += amp * crate::fast_math::fast_cos(phi_coh);
                im += amp * crate::fast_math::fast_sin(phi_coh);
            }
            if wn > 0.0 {
                // Constant-power crossover (`sqrt(bg)`) + incoherent OLA gain yields 0 dB flat noise.
                let sbg = sqrt_gains.map_or(1.0, |g| g[k]);
                let phi_n = wrap_phase_tau(self.noise_phase[k] + inter_ch);
                let amp = mag * sbg * libm::sqrtf(wn) * noise_gain;
                re += amp * crate::fast_math::fast_cos(phi_n);
                im += amp * crate::fast_math::fast_sin(phi_n);
            }
            self.spec_scratch[k] = Complex::new(re, im);
        }
        self.spec_scratch[0].im = 0.0;
        self.spec_scratch[half].im = 0.0;
    }

    fn synthesize_channel_standard(&mut self, ch: usize) {
        let half = S::HALF;
        self.spec_scratch.fill(Complex::new(0.0, 0.0));
        if !self.has_pitch_shift {
            let gains = self.band_gains.as_deref();
            for k in self.active_lo..=self.active_hi {
                let bg = gains.map_or(1.0, |g| g[k]);
                if bg <= 0.0 {
                    continue;
                }
                let m = self.ch_syn_mag[ch][k] * bg;
                let p = self.ch_syn_phase[ch][k];
                self.spec_scratch[k] = Complex::new(
                    m * crate::fast_math::fast_cos(p),
                    m * crate::fast_math::fast_sin(p),
                );
            }
            self.spec_scratch[0].im = 0.0;
            self.spec_scratch[half].im = 0.0;
            return;
        }

        if self.preserve_formants && self.env_mag_scratch.len() == half {
            let env_n = half;
            let env_half = env_n / 2;
            for j in 0..=env_half {
                let src = (j * 2).min(half);
                let val = self.ch_mag[ch][src];
                self.env_mag_scratch[j] = val;
                if j > 0 && j < env_half {
                    self.env_mag_scratch[env_n - j] = val;
                }
            }
            extract_cepstral_envelope_with_divisor::<S::Half>(
                &self.env_mag_scratch,
                &mut self.env_out_scratch,
                &mut self.env_log_scratch,
                &mut self.env_cep_scratch,
                DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR,
            );
        }

        let env_at = |bin: f32, env: &[f32]| -> f32 {
            let env_half = (half / 2) as f32;
            let pos = (bin * 0.5).clamp(0.0, env_half);
            let i0 = pos as usize;
            let i1 = (i0 + 1).min(half / 2);
            let f = pos - (i0 as f32);
            env[i0] * (1.0 - f) + env[i1] * f
        };

        let min_g = 1.0 / FORMANT_GAIN_MAX;
        let mut raw_energy = 0.0_f32;
        let mut shaped_energy = 0.0_f32;
        for k in 0..=half {
            let src_f = (k as f32) / self.pitch_ratio;
            let sb = src_f as usize;
            let frac = src_f - (sb as f32);
            if sb < half {
                let raw_m =
                    self.ch_syn_mag[ch][sb] * (1.0 - frac) + self.ch_syn_mag[ch][sb + 1] * frac;
                let mut m = raw_m;
                if self.preserve_formants && !self.env_out_scratch.is_empty() {
                    let orig_e = env_at(src_f, &self.env_out_scratch);
                    if orig_e > FORMANT_NOISE_FLOOR {
                        let target_e =
                            env_at(k as f32, &self.env_out_scratch).max(FORMANT_NOISE_FLOOR);
                        let gain = (target_e / orig_e).clamp(min_g, FORMANT_GAIN_MAX);
                        m = raw_m * gain;
                    }
                }
                raw_energy += raw_m * raw_m;
                shaped_energy += m * m;
                let p0 = self.ch_syn_phase[ch][sb];
                let p1 = self.ch_syn_phase[ch][sb + 1];
                let p = wrap_phase_tau(p0 + wrap_phase_tau(p1 - p0) * frac);
                self.spec_scratch[k] = Complex::new(
                    m * crate::fast_math::fast_cos(p),
                    m * crate::fast_math::fast_sin(p),
                );
            }
        }
        if self.preserve_formants
            && shaped_energy > FORMANT_NOISE_FLOOR * FORMANT_NOISE_FLOOR
            && raw_energy > FORMANT_NOISE_FLOOR * FORMANT_NOISE_FLOOR
        {
            let norm = libm::sqrtf(raw_energy / shaped_energy)
                .clamp(FORMANT_RMS_NORM_MIN, FORMANT_RMS_NORM_MAX);
            for c in &mut self.spec_scratch {
                *c *= norm;
            }
        }
        self.spec_scratch[0].im = 0.0;
        self.spec_scratch[half].im = 0.0;
    }
}
