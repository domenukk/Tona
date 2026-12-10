//! 8-voice polyphonic MIDI engine for [`super::WavetableNode`].

use super::{
    ENV_IDLE_GAIN_EPSILON, MORPH_CACHE_THRESHOLD, NUM_TABLES, OVERSAMPLE_FACTOR, TABLE_SIZE,
    WT_PARAM_SMOOTH_SECS, WaveSampleQuery, WavetableNode, WavetableSliceConfig,
    wrap_unit_phase_fast,
};
use crate::{
    dsp::{EnvelopeState, LiteEnvelope, ParameterSmoother, velocity_matrix::EvaluatedVelocityMod},
    fast_math::FastMathExt,
};

/// Supplemental polyphonic MIDI voices (plus primary voice = 8 total voices).
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
pub const MAX_WT_POLY_VOICES: usize = 1;
/// Supplemental polyphonic MIDI voices (plus primary voice = 8 total voices).
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
pub const MAX_WT_POLY_VOICES: usize = 7;

/// Initial decorrelated unison phase offsets preventing onset comb spikes.
pub(super) const INIT_UNISON_PHASES: [f32; 8] = [0.0, 0.13, 0.27, 0.41, 0.57, 0.71, 0.83, 0.94];
/// Polyphonic headroom smoothing time constant (`2.2 ms`).
const WT_POLY_SMOOTH_TAU_S: f32 = 0.0022;
/// Gentle polyphonic normalization exponent keeping 4-note chords lush without clipping.
const WT_POLY_HEADROOM_EXP: f32 = 0.38;

/// Raised-cosine crossfade duration (`2.5 ms`) eliminating clicks on polyphonic voice steal.
const WT_STEAL_XFADE_SECS: f32 = 0.0025;

/// Single supplemental polyphonic wavetable voice (stored in a heap `Box`, zero RT allocs).
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct WavetablePolyVoice {
    pub active: bool,
    pub held: bool,
    pub note: u8,
    pub channel: u8,
    pub freq: f32,
    pub phase: f32,
    pub voice_phases: [f32; 8],
    pub env: LiteEnvelope,
    pub vel_mod: EvaluatedVelocityMod,
    pub age: u64,
    pub steal_last_l: f32,
    pub steal_last_r: f32,
    pub steal_rem: u32,
    pub steal_total: u32,
    pub last_out_l: f32,
    pub last_out_r: f32,
}

impl Default for WavetablePolyVoice {
    fn default() -> Self {
        Self {
            active: false,
            held: false,
            note: 60,
            channel: 0,
            freq: 261.625_58,
            phase: 0.0,
            voice_phases: INIT_UNISON_PHASES,
            env: LiteEnvelope::default(),
            vel_mod: EvaluatedVelocityMod::default(),
            age: 0,
            steal_last_l: 0.0,
            steal_last_r: 0.0,
            steal_rem: 0,
            steal_total: 1,
            last_out_l: 0.0,
            last_out_r: 0.0,
        }
    }
}

impl WavetablePolyVoice {
    pub(super) const fn silence(&mut self) {
        self.active = false;
        self.held = false;
        self.env.state = EnvelopeState::Idle;
        self.env.current_level = 0.0;
        self.steal_rem = 0;
        self.last_out_l = 0.0;
        self.last_out_r = 0.0;
    }

    pub(super) fn trigger(
        &mut self,
        (note, channel, freq): (u8, u8, f32),
        vel_mod: EvaluatedVelocityMod,
        (attack, decay, sustain, release, proc_sr): (f32, f32, f32, f32, f32),
        age: u64,
    ) {
        let was_audible = self.active && !self.env.is_idle() && self.env.current_level > 1.0e-4;
        self.active = true;
        self.held = true;
        self.note = note;
        self.channel = channel;
        self.freq = freq;
        self.vel_mod = vel_mod;
        self.age = age;
        self.env.set_params(
            (attack * vel_mod.attack_mult).max(0.0005),
            decay,
            sustain,
            release,
            proc_sr,
        );
        if was_audible {
            let xfade = ((proc_sr * WT_STEAL_XFADE_SECS) as u32).clamp(16, 512);
            self.steal_last_l = self.last_out_l;
            self.steal_last_r = self.last_out_r;
            self.steal_rem = xfade;
            self.steal_total = xfade;
        } else {
            self.steal_rem = 0;
        }
        self.phase = 0.0;
        self.voice_phases = INIT_UNISON_PHASES;
        self.env.trigger();
    }

    pub(super) fn release(
        &mut self,
        (attack, decay, sustain, release, proc_sr): (f32, f32, f32, f32, f32),
    ) {
        self.held = false;
        self.env.set_params(
            (attack * self.vel_mod.attack_mult).max(0.0005),
            decay,
            sustain,
            release.clamp(0.001, 20.0),
            proc_sr,
        );
        self.env.release();
    }
}

/// Selects the lowest-impact supplemental slot for a new polyphonic `NoteOn`.
#[must_use]
pub(super) fn select_wt_poly_slot(voices: &[WavetablePolyVoice], note: u8, channel: u8) -> usize {
    if let Some(idx) = voices
        .iter()
        .position(|v| v.active && v.note == note && v.channel == channel)
    {
        return idx;
    }
    if let Some(idx) = voices
        .iter()
        .position(|v| !v.active || (v.env.is_idle() && v.env.current_level <= 1.0e-6))
    {
        return idx;
    }
    voices
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.held || v.env.state == EnvelopeState::Release)
        .min_by(|(_, a), (_, b)| {
            a.env
                .current_level
                .total_cmp(&b.env.current_level)
                .then_with(|| a.age.cmp(&b.age))
        })
        .or_else(|| voices.iter().enumerate().min_by_key(|(_, v)| v.age))
        .map_or(0, |(idx, _)| idx)
}

/// Builds symmetric zero-sum unison detune ratios, pitch-balanced stereo gains, and Mid norm.
#[must_use]
pub(super) fn compute_wt_unison_tables(
    unison_voices: usize,
    detune_amount: f32,
    spread_amount: f32,
) -> ([f32; 8], [(f32, f32); 8], f32, f32) {
    const CENTS_TO_ST: f32 = 0.01;
    const DUAL_LINEAR_CENTS: f32 = 0.40;
    const DUAL_CUBIC_CENTS: f32 = 14.0;
    const CHORUS_BASE_CENTS: f32 = 20.0;
    const CHORUS_DETUNE_CENTS: f32 = 22.0;

    let mut unison_ratios = [1.0_f32; 8];
    let mut unison_gains = [(1.0_f32, 1.0_f32); 8];
    let mut max_unison_ratio = 1.0_f32;
    if unison_voices <= 1 {
        return (unison_ratios, unison_gains, max_unison_ratio, 1.0);
    }
    let d = detune_amount.clamp(0.0, 1.0);
    let sp = spread_amount.clamp(0.0, 1.0);

    if unison_voices == 2 {
        let cents = DUAL_LINEAR_CENTS * d + DUAL_CUBIC_CENTS * d * d * d;
        unison_ratios[0] = crate::fast_math::semitone_ratio(-cents * CENTS_TO_ST);
        unison_ratios[1] = crate::fast_math::semitone_ratio(cents * CENTS_TO_ST);
        max_unison_ratio = unison_ratios[1];
        unison_gains[0] = crate::graph::buffers::audio_buffer::stereo_balance_gains(-sp);
        unison_gains[1] = crate::graph::buffers::audio_buffer::stereo_balance_gains(sp);
        let mid = f32::midpoint(unison_gains[0].0, unison_gains[0].1);
        return (
            unison_ratios,
            unison_gains,
            max_unison_ratio,
            0.5 / mid.max(0.25),
        );
    }

    let mut mid_energy_sq = 0.0_f32;
    if unison_voices.is_multiple_of(2) {
        let half = unison_voices / 2;
        let core_lo = half - 1;
        let core_hi = half;
        let core_cents = 0.25 * d;
        unison_ratios[core_lo] = crate::fast_math::semitone_ratio(-core_cents * CENTS_TO_ST);
        unison_ratios[core_hi] = crate::fast_math::semitone_ratio(core_cents * CENTS_TO_ST);
        max_unison_ratio = max_unison_ratio.max(unison_ratios[core_hi]);
        let (c_gl0, c_gr0) = crate::graph::buffers::audio_buffer::stereo_balance_gains(-0.22 * sp);
        let (c_gl1, c_gr1) = crate::graph::buffers::audio_buffer::stereo_balance_gains(0.22 * sp);
        unison_gains[core_lo] = (c_gl0 * 0.56, c_gr0 * 0.56);
        unison_gains[core_hi] = (c_gl1 * 0.56, c_gr1 * 0.56);
        let m_core = 2.0 * f32::midpoint(unison_gains[core_lo].0, unison_gains[core_lo].1);
        mid_energy_sq += m_core * m_core;

        let outer_pairs = (half - 1).max(1) as f32;
        let outer_w = 0.54 / outer_pairs.fast_sqrt();
        for p in 1..half {
            let frac = ((p as f32) / outer_pairs).max(0.75);
            let cents = if d > 1.0e-4 {
                (CHORUS_BASE_CENTS + CHORUS_DETUNE_CENTS * d) * frac
            } else {
                0.0
            };
            let lo = core_lo - p;
            let hi = core_hi + p;
            let r_lo = crate::fast_math::semitone_ratio(-cents * CENTS_TO_ST);
            let r_hi = crate::fast_math::semitone_ratio(cents * CENTS_TO_ST);
            unison_ratios[lo] = r_lo;
            unison_ratios[hi] = r_hi;
            max_unison_ratio = max_unison_ratio.max(r_hi);
            let sign = if p.is_multiple_of(2) { 1.0 } else { -1.0 };
            let (gl_lo, gr_lo) =
                crate::graph::buffers::audio_buffer::stereo_balance_gains(sign * sp * frac);
            let (gl_hi, gr_hi) =
                crate::graph::buffers::audio_buffer::stereo_balance_gains(-sign * sp * frac);
            unison_gains[lo] = (gl_lo * outer_w, gr_lo * outer_w);
            unison_gains[hi] = (gl_hi * outer_w, gr_hi * outer_w);
            let m_lo = f32::midpoint(unison_gains[lo].0, unison_gains[lo].1);
            mid_energy_sq += 2.0 * m_lo * m_lo;
        }
    } else {
        let mid_idx = unison_voices / 2;
        let pairs = mid_idx as f32;
        let outer_w = 0.56 / pairs.fast_sqrt();
        unison_ratios[mid_idx] = 1.0;
        unison_gains[mid_idx] = (1.0, 1.0);
        mid_energy_sq += 1.0;

        for p in 1..=mid_idx {
            let frac = ((p as f32) / pairs).max(0.75);
            let cents = if d > 1.0e-4 {
                (CHORUS_BASE_CENTS + CHORUS_DETUNE_CENTS * d) * frac
            } else {
                0.0
            };
            let lo = mid_idx - p;
            let hi = mid_idx + p;
            let r_lo = crate::fast_math::semitone_ratio(-cents * CENTS_TO_ST);
            let r_hi = crate::fast_math::semitone_ratio(cents * CENTS_TO_ST);
            unison_ratios[lo] = r_lo;
            unison_ratios[hi] = r_hi;
            max_unison_ratio = max_unison_ratio.max(r_hi);
            let sign = if p.is_multiple_of(2) { 1.0 } else { -1.0 };
            let (gl_lo, gr_lo) =
                crate::graph::buffers::audio_buffer::stereo_balance_gains(sign * sp * frac);
            let (gl_hi, gr_hi) =
                crate::graph::buffers::audio_buffer::stereo_balance_gains(-sign * sp * frac);
            unison_gains[lo] = (gl_lo * outer_w, gr_lo * outer_w);
            unison_gains[hi] = (gl_hi * outer_w, gr_hi * outer_w);
            let m_lo = f32::midpoint(unison_gains[lo].0, unison_gains[lo].1);
            mid_energy_sq += 2.0 * m_lo * m_lo;
        }
    }

    let norm_scale = 1.28 / mid_energy_sq.max(1.0e-6).fast_sqrt();
    (unison_ratios, unison_gains, max_unison_ratio, norm_scale)
}

impl WavetableNode {
    pub(super) fn resolve_table_dims_and_init_cache(
        &mut self,
        custom_table_size_usize: usize,
        morph_is_settled: bool,
        morph_param: &crate::graph::param::Param<'_>,
    ) -> (usize, usize) {
        let (table_size, num_tables) = if let Some(ref ct) = self.custom_table {
            let t_size = if custom_table_size_usize > 0 {
                custom_table_size_usize
            } else {
                TABLE_SIZE
            };
            (t_size, (ct.len() / t_size).max(1))
        } else {
            (TABLE_SIZE, NUM_TABLES)
        };
        if table_size == TABLE_SIZE {
            let morph_init = if morph_is_settled {
                self.morph_smoother.current
            } else {
                morph_param.at(0).clamp(0.0, 1.0)
            };
            self.refresh_spectral_cache_for_morph(
                morph_init,
                table_size,
                num_tables,
                self.spectral_morph > MORPH_CACHE_THRESHOLD,
            );
        }
        (table_size, num_tables)
    }

    #[inline]
    pub(super) fn write_primary_wave_frame(
        &mut self,
        f: f32,
        m: f32,
        env_gain: f32,
        cfg: &WavetableSliceConfig,
        out_frame: &mut [f32],
    ) {
        if cfg.unison_voices <= 1 {
            let query = WaveSampleQuery {
                nyquist: cfg.nyquist,
                morph: m,
                current_data: self.custom_table.as_deref().map(alloc::vec::Vec::as_slice),
                table_size: cfg.table_size,
                num_tables: cfg.num_tables,
                use_spectral: cfg.use_spectral,
                allow_settled_frame: cfg.allow_settled_frame,
            };
            let val = self.sample_wave_at_phase(self.phase, f, query) * env_gain;
            self.voice_phases[0] = self.phase;
            out_frame.fill(val);
            return;
        }
        let (mut sum_l, mut sum_r) = (0.0_f32, 0.0_f32);
        for v in 0..cfg.unison_voices {
            let f_v = f * cfg.unison_ratios[v];
            let inc_v = (f_v * cfg.inv_sr).clamp(-1.0, 1.0);
            let ph_v = wrap_unit_phase_fast(self.voice_phases[v] + inc_v);
            self.voice_phases[v] = ph_v;
            let query = WaveSampleQuery {
                nyquist: cfg.nyquist,
                morph: m,
                current_data: self.custom_table.as_deref().map(alloc::vec::Vec::as_slice),
                table_size: cfg.table_size,
                num_tables: cfg.num_tables,
                use_spectral: cfg.use_spectral,
                allow_settled_frame: cfg.allow_settled_frame,
            };
            let v_sample = self.sample_wave_at_phase(ph_v, f_v, query);
            let (gain_l, gain_r) = cfg.unison_gains[v];
            sum_l += v_sample * gain_l;
            sum_r += v_sample * gain_r;
        }
        self.phase = self.voice_phases[0];
        let scale = cfg.norm_scale * env_gain;
        sum_l *= scale;
        sum_r *= scale;
        if out_frame.len() >= 2 {
            out_frame[0] = sum_l;
            out_frame[1] = sum_r;
            let mid = f32::midpoint(sum_l, sum_r);
            out_frame[2..].fill(mid);
        } else if out_frame.len() == 1 {
            out_frame[0] = f32::midpoint(sum_l, sum_r);
        }
    }

    pub(super) fn sync_wavetable_smoothers(
        &mut self,
        proc_sr: f32,
        morph_is_settled: bool,
        was_silent: bool,
    ) {
        let clamped_morph = self.morph.clamp(0.0, 0.999);
        if !self.smoothers_initialized || was_silent {
            self.gain_smoother = ParameterSmoother::new_with_time_constant_f32(
                self.gain,
                WT_PARAM_SMOOTH_SECS,
                proc_sr,
            );
            self.morph_smoother = ParameterSmoother::new_with_time_constant_f32(
                clamped_morph,
                WT_PARAM_SMOOTH_SECS,
                proc_sr,
            );
            self.last_smoother_sr = proc_sr;
            self.smoothers_initialized = true;
        } else {
            if (proc_sr - self.last_smoother_sr).abs() > 0.5 {
                self.gain_smoother
                    .set_alpha_from_time_constant_f32(WT_PARAM_SMOOTH_SECS, proc_sr);
                self.morph_smoother
                    .set_alpha_from_time_constant_f32(WT_PARAM_SMOOTH_SECS, proc_sr);
                self.last_smoother_sr = proc_sr;
            }
            self.gain_smoother.set_target(self.gain);
            if morph_is_settled {
                self.morph_smoother.set_target(clamped_morph);
            }
        }
    }

    /// Returns the number of currently active supplemental polyphonic voices.
    #[must_use]
    pub(super) fn active_poly_count(&self) -> usize {
        self.poly_voices
            .iter()
            .filter(|v| v.active && (!v.env.is_idle() || v.env.current_level > 1.0e-6))
            .count()
    }

    /// Returns the highest fundamental frequency across primary and active poly voices.
    #[must_use]
    pub(super) fn highest_active_freq(&self) -> f32 {
        let mut top = self.freq;
        for pv in &*self.poly_voices {
            if pv.active && !pv.env.is_idle() && pv.freq > top {
                top = pv.freq;
            }
        }
        top
    }

    #[inline]
    fn step_single_poly_voice(
        &mut self,
        v_idx: usize,
        df: f32,
        m: f32,
        cur_gain: f32,
        norm: f32,
        cfg: &WavetableSliceConfig,
    ) -> (f32, f32) {
        if !self.poly_voices[v_idx].active {
            return (0.0, 0.0);
        }
        let env_val = self.poly_voices[v_idx].env.process();
        if self.poly_voices[v_idx].env.is_idle()
            && self.poly_voices[v_idx].env.current_level <= 1.0e-6
        {
            self.poly_voices[v_idx].active = false;
            self.poly_voices[v_idx].held = false;
            return (0.0, 0.0);
        }
        let v_gain = env_val * self.poly_voices[v_idx].vel_mod.amp_gain * cur_gain * norm;
        let f = self.poly_voices[v_idx].freq * cfg.pitch_ratio + df;
        if v_gain.abs() <= ENV_IDLE_GAIN_EPSILON {
            let inc = (f * cfg.inv_sr).clamp(-1.0, 1.0);
            self.poly_voices[v_idx].phase =
                wrap_unit_phase_fast(self.poly_voices[v_idx].phase + inc);
            if cfg.unison_voices > 1 {
                let u_count = cfg
                    .unison_voices
                    .min(self.poly_voices[v_idx].voice_phases.len());
                for ph in &mut self.poly_voices[v_idx].voice_phases[..u_count] {
                    *ph = wrap_unit_phase_fast(*ph + inc);
                }
            }
            return (0.0, 0.0);
        }
        if cfg.unison_voices <= 1 {
            let ph = wrap_unit_phase_fast(
                self.poly_voices[v_idx].phase + (f * cfg.inv_sr).clamp(-1.0, 1.0),
            );
            self.poly_voices[v_idx].phase = ph;
            let q = WaveSampleQuery {
                nyquist: cfg.nyquist,
                morph: m,
                current_data: self.custom_table.as_deref().map(alloc::vec::Vec::as_slice),
                table_size: cfg.table_size,
                num_tables: cfg.num_tables,
                use_spectral: cfg.use_spectral,
                allow_settled_frame: cfg.allow_settled_frame,
            };
            let s = self.sample_wave_at_phase(ph, f, q) * v_gain;
            self.poly_voices[v_idx].voice_phases[0] = ph;
            return self.finish_poly_voice_sample(v_idx, s, s);
        }
        let (mut ul, mut ur) = (0.0_f32, 0.0_f32);
        for u in 0..cfg.unison_voices {
            let fu = f * cfg.unison_ratios[u];
            let ph = wrap_unit_phase_fast(
                self.poly_voices[v_idx].voice_phases[u] + (fu * cfg.inv_sr).clamp(-1.0, 1.0),
            );
            self.poly_voices[v_idx].voice_phases[u] = ph;
            let q = WaveSampleQuery {
                nyquist: cfg.nyquist,
                morph: m,
                current_data: self.custom_table.as_deref().map(alloc::vec::Vec::as_slice),
                table_size: cfg.table_size,
                num_tables: cfg.num_tables,
                use_spectral: cfg.use_spectral,
                allow_settled_frame: cfg.allow_settled_frame,
            };
            let vs = self.sample_wave_at_phase(ph, fu, q);
            let (gl, gr) = cfg.unison_gains[u];
            ul += vs * gl;
            ur += vs * gr;
        }
        self.poly_voices[v_idx].phase = self.poly_voices[v_idx].voice_phases[0];
        let u_scale = cfg.norm_scale * v_gain;
        self.finish_poly_voice_sample(v_idx, ul * u_scale, ur * u_scale)
    }

    #[inline]
    fn finish_poly_voice_sample(&mut self, v_idx: usize, new_l: f32, new_r: f32) -> (f32, f32) {
        let pv = &mut self.poly_voices[v_idx];
        let (out_l, out_r) = if pv.steal_rem > 0 {
            let u = (pv.steal_rem as f32) / (pv.steal_total.max(1) as f32);
            let w_old = 0.5 * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * u));
            pv.steal_rem -= 1;
            (
                new_l + pv.steal_last_l * w_old,
                new_r + pv.steal_last_r * w_old,
            )
        } else {
            (new_l, new_r)
        };
        pv.last_out_l = out_l;
        pv.last_out_r = out_r;
        (out_l, out_r)
    }

    /// Mixes all active supplemental polyphonic voices into `out_raw[proc_range]` and applies
    /// smooth click-free polyphonic headroom normalization.
    pub(super) fn mix_poly_wavetable_slice(
        &mut self,
        proc_range: core::ops::Range<usize>,
        (mut gain_sm, mut morph_sm): (ParameterSmoother, ParameterSmoother),
        freq_param: &crate::graph::param::Param<'_>,
        morph_param: &crate::graph::param::Param<'_>,
        cfg: &WavetableSliceConfig,
        out_raw: &mut [f32],
    ) {
        let primary_on = usize::from(self.active_note.is_some() || !self.env.is_idle());
        let poly_on = self.active_poly_count();
        let total_voices = primary_on + poly_on;
        let target_norm = if total_voices > 1 {
            1.0 / libm::powf(total_voices as f32, WT_POLY_HEADROOM_EXP)
        } else {
            1.0
        };
        if poly_on == 0 && (self.smoothed_poly_norm - 1.0).abs() <= 1.0e-5 {
            self.smoothed_poly_norm = 1.0;
            return;
        }
        let smooth_alpha =
            (1.0 - libm::expf(-cfg.inv_sr / WT_POLY_SMOOTH_TAU_S)).clamp(1.0e-4, 0.5);
        let freq_const = freq_param.is_constant();
        let morph_const = morph_param.is_constant();
        let channels = cfg.channels;
        for i in proc_range {
            let cur_gain = gain_sm.process();
            let sm_m = morph_sm.process().clamp(0.0, 0.999);
            self.smoothed_poly_norm += smooth_alpha * (target_norm - self.smoothed_poly_norm);
            let norm = self.smoothed_poly_norm;
            let base = i * channels;
            for ch in 0..channels {
                out_raw[base + ch] *= norm;
            }
            if poly_on == 0 {
                continue;
            }
            let mod_idx = if cfg.oversample_bool {
                i / OVERSAMPLE_FACTOR
            } else {
                i
            };
            let df = if freq_const {
                0.0
            } else {
                freq_param.at(mod_idx)
            };
            let m = if morph_const {
                sm_m
            } else {
                morph_param.at(mod_idx).clamp(0.0, 0.999)
            };
            let (mut add_l, mut add_r) = (0.0_f32, 0.0_f32);
            for v_idx in 0..MAX_WT_POLY_VOICES {
                let (vl, vr) = self.step_single_poly_voice(v_idx, df, m, cur_gain, norm, cfg);
                add_l += vl;
                add_r += vr;
            }
            if channels >= 2 {
                out_raw[base] += add_l;
                out_raw[base + 1] += add_r;
                for ch in 2..channels {
                    out_raw[base + ch] += f32::midpoint(add_l, add_r);
                }
            } else if channels == 1 {
                out_raw[base] += f32::midpoint(add_l, add_r);
            }
        }
    }
}
