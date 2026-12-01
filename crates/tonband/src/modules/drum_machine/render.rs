//! Sub-block synth/sample voice rendering, CV sampling, and pad mix routing for [`DrumMachineNode`].

use super::{
    DrumMachineNode, MAX_PAD_GAIN, MAX_PAN_CLAMP, MIN_PAN_CLAMP, NOMINAL_VEL_NORM, PAD_IDX_CLAP,
    PAD_IDX_KICK, SMOOTHER_ALPHA, SMOOTHER_EPS, UNITY_GAIN, UNITY_GAIN_EPS, ZERO_GAIN,
    pad_stereo_position, params, sample_articulation,
};
use crate::{
    constants::DRUM_PAD_COUNT,
    dsp::{DEFAULT_PADS, DrumModel, DrumVoice},
    graph::{AudioBuffer, AudioBufferPool},
};

const FINE_TUNE_CENTER: f32 = 0.5;
const FINE_TUNE_OCTAVE_SCALE: f32 = 1.0 / 6.0;
const MAX_VELOCITY_CLAMP: f32 = 1.5;
const VEL_SNAP_BASE: f32 = 0.32;
const VEL_SNAP_SCALE: f32 = 0.82;
const NOISE_MOD_SCALE: f32 = 0.35;
const COMP_ACTIVE_EPS: f32 = 0.001;
const COMP_DRIVE_SCALE: f32 = 1.85;
const COMP_GAIN_COMP_SCALE: f32 = 0.42;
const MAX_PAD_SAT_INPUT: f32 = 64.0;
const DRIVEN_LOW_DRUM_LP_HZ: f32 = 2_900.0;
const COMP_PARAM_SMOOTH_HZ: f32 = 30.0;
const COMP_LP_RAMP_SCALE: f32 = 20.0;

/// Analytic $C^\infty$ algebraic soft-knee pad saturator `x / sqrt(1 + x^2)`.
/// Avoids both `dsp::soft_clip`'s `|x| = 0.9` $f''$ discontinuity and `tanh`'s steep
/// exponential rail knee that folds driven kick punch zero-crossings above `6 kHz`.
#[inline]
#[must_use]
pub(super) fn smooth_pad_saturate(x: f32) -> f32 {
    if !x.is_finite() {
        return ZERO_GAIN;
    }
    let xc = x.clamp(-MAX_PAD_SAT_INPUT, MAX_PAD_SAT_INPUT);
    xc / libm::sqrtf(UNITY_GAIN + xc * xc)
}
const MIN_DECAY_CV_SCALE: f32 = 0.01;
const DEFAULT_PAD_PITCH_FALLBACK: f32 = 0.5;
const PAD_PITCH_SEMITONE_SPAN: f32 = 24.0;
const FINE_TUNE_SEMITONE_SPAN: f32 = 2.0;
const PITCH_SEMITONE_EPS: f32 = 1.0e-3;
const MIN_PITCH_RATE: f32 = 0.25;
const MAX_PITCH_RATE: f32 = 4.0;
const MIN_SR_RATIO: f32 = 0.1;
const MAX_SR_RATIO: f32 = 8.0;
const METALLIC_VEL_TONE_MULT_SLOPE: f32 = 0.50;
const METALLIC_VEL_TONE_ADD_SLOPE: f32 = 0.35;
const MEMBRANE_VEL_TONE_MULT_SLOPE: f32 = 0.55;
const MEMBRANE_VEL_TONE_ADD_SLOPE: f32 = 0.12;
const MIN_SCALED_TONE: f32 = 0.02;
const VEL_DECAY_SLOPE: f32 = 0.32;
const MIN_VEL_DECAY_MULT: f32 = 0.72;
const MAX_VEL_DECAY_MULT: f32 = 1.12;
const STEREO_CHANNELS: usize = 2;
const MIN_CHANNELS: usize = 1;
const CLAP_DIFFUSER_SLOTS: usize = 2;
const CLAP_AP1_DELAY_LEN: usize = 131;
const CLAP_AP2_DELAY_LEN: usize = 211;
const CLAP_AP_FEEDBACK: f32 = 0.62;
const CLAP_SIDE_HP_HZ: f32 = 620.0;
const CLAP_SIDE_SPREAD_SCALE: f32 = 0.44;
const CLAP_SIDE_MAX_GAIN: f32 = 0.62;
const SUBNORMAL_FLUSH_EPS: f32 = 1.0e-20;

pub(super) struct ClapStereoDiffuser {
    ap1_buf: [f32; CLAP_AP1_DELAY_LEN],
    ap2_buf: [f32; CLAP_AP2_DELAY_LEN],
    ap1_idx: usize,
    ap2_idx: usize,
    side_hp_lp: f32,
}

impl ClapStereoDiffuser {
    #[must_use]
    const fn new() -> Self {
        Self {
            ap1_buf: [0.0; CLAP_AP1_DELAY_LEN],
            ap2_buf: [0.0; CLAP_AP2_DELAY_LEN],
            ap1_idx: 0,
            ap2_idx: 0,
            side_hp_lp: 0.0,
        }
    }

    fn reset(&mut self) {
        self.ap1_buf.fill(0.0);
        self.ap2_buf.fill(0.0);
        self.ap1_idx = 0;
        self.ap2_idx = 0;
        self.side_hp_lp = 0.0;
    }

    #[inline]
    fn widen_stereo_buffer(&mut self, buf: &mut AudioBuffer, spread: f32, sample_rate: f32) {
        let side_gain = (spread * CLAP_SIDE_SPREAD_SCALE).clamp(ZERO_GAIN, CLAP_SIDE_MAX_GAIN);
        if side_gain <= COMP_ACTIVE_EPS || buf.channels() != STEREO_CHANNELS {
            return;
        }
        let sr = sample_rate.max(8_000.0);
        let hp_a = (1.0
            - crate::fast_math::fast_exp(-core::f32::consts::TAU * CLAP_SIDE_HP_HZ / sr))
        .clamp(0.001, 0.5);
        for [l, r] in buf.as_raw_mut().as_chunks_mut::<STEREO_CHANNELS>().0 {
            let m = f32::midpoint(*l, *r);
            let d1 = self.ap1_buf[self.ap1_idx];
            let y1 = -CLAP_AP_FEEDBACK * m + d1;
            let w1 = m + CLAP_AP_FEEDBACK * y1;
            self.ap1_buf[self.ap1_idx] = if w1.abs() < SUBNORMAL_FLUSH_EPS {
                0.0
            } else {
                w1
            };
            self.ap1_idx += 1;
            if self.ap1_idx >= CLAP_AP1_DELAY_LEN {
                self.ap1_idx = 0;
            }

            let d2 = self.ap2_buf[self.ap2_idx];
            let y2 = -CLAP_AP_FEEDBACK * y1 + d2;
            let w2 = y1 + CLAP_AP_FEEDBACK * y2;
            self.ap2_buf[self.ap2_idx] = if w2.abs() < SUBNORMAL_FLUSH_EPS {
                0.0
            } else {
                w2
            };
            self.ap2_idx += 1;
            if self.ap2_idx >= CLAP_AP2_DELAY_LEN {
                self.ap2_idx = 0;
            }

            self.side_hp_lp += hp_a * (y2 - self.side_hp_lp);
            if self.side_hp_lp.abs() < SUBNORMAL_FLUSH_EPS {
                self.side_hp_lp = 0.0;
            }
            let side = (y2 - self.side_hp_lp) * side_gain;
            *l = m + side;
            *r = m - side;
        }
    }
}

#[inline]
#[must_use]
const fn clap_diffuser_slot(pad_idx: usize) -> Option<usize> {
    match pad_idx {
        PAD_IDX_KICK => Some(0),
        PAD_IDX_CLAP => Some(1),
        _ => None,
    }
}

pub(super) struct DrumSliceRenderCtx<'a> {
    pub slice_start: usize,
    pub slice_end: usize,
    pub frames: usize,
    pub channels: usize,
    pub max_voices: usize,
    pub master_factor: f32,
    pub sample_rate: f32,
    pub pad_cv: &'a PadCvBuffers,
}

pub(super) struct DrumMixRouteCtx<'a, 'p> {
    pub gain_param: crate::graph::Param<'p>,
    pub pad_cv: &'a PadCvBuffers,
    pub frames: usize,
    pub channels: usize,
    pub sample_rate: f32,
}

pub(super) struct PadCvBuffers {
    pub gain: [Option<AudioBuffer>; DRUM_PAD_COUNT],
    pub pan: [Option<AudioBuffer>; DRUM_PAD_COUNT],
    pub pitch: [Option<AudioBuffer>; DRUM_PAD_COUNT],
    pub decay: [Option<AudioBuffer>; DRUM_PAD_COUNT],
    pub tone: [Option<AudioBuffer>; DRUM_PAD_COUNT],
}

pub(super) struct DrumRenderScratch {
    pub block_midi: alloc::vec::Vec<crate::events::TimedMidiEvent>,
    pub pad_cv: PadCvBuffers,
    pub pad_bufs: [Option<AudioBuffer>; DRUM_PAD_COUNT],
    pub clap_diffusers: [ClapStereoDiffuser; CLAP_DIFFUSER_SLOTS],
}

impl DrumRenderScratch {
    #[must_use]
    pub(super) fn new() -> Self {
        Self {
            block_midi: alloc::vec::Vec::with_capacity(
                crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK,
            ),
            pad_cv: PadCvBuffers::empty(),
            pad_bufs: core::array::from_fn(|_| None),
            clap_diffusers: [ClapStereoDiffuser::new(), ClapStereoDiffuser::new()],
        }
    }

    pub(super) fn reset_clap_diffusers(&mut self) {
        for d in &mut self.clap_diffusers {
            d.reset();
        }
    }
}

impl PadCvBuffers {
    #[must_use]
    pub(super) fn empty() -> Self {
        Self {
            gain: core::array::from_fn(|_| None),
            pan: core::array::from_fn(|_| None),
            pitch: core::array::from_fn(|_| None),
            decay: core::array::from_fn(|_| None),
            tone: core::array::from_fn(|_| None),
        }
    }

    pub(super) fn populate_from_batch(
        &mut self,
        inputs: &mut crate::graph::DataBatch,
        pool: &mut AudioBufferPool,
    ) {
        const CV_GROUP_GAIN: usize = 0;
        const CV_GROUP_PAN: usize = 1;
        const CV_GROUP_PITCH: usize = 2;
        const CV_GROUP_DECAY: usize = 3;
        const CV_GROUP_TONE: usize = 4;

        fn replace_cv_slot(
            dst: &mut Option<AudioBuffer>,
            inputs: &mut crate::graph::DataBatch,
            pool: &mut AudioBufferPool,
            group_idx: usize,
            pad_idx: usize,
        ) {
            let slot = DrumMachineNode::STATIC_INPUT_COUNT + group_idx * DRUM_PAD_COUNT + pad_idx;
            let next = match inputs.take(slot) {
                Some(crate::graph::DataValue::Audio(buf)) => Some(buf),
                Some(other) => {
                    other.recycle(pool);
                    None
                }
                None => None,
            };
            if let Some(old) = core::mem::replace(dst, next) {
                pool.return_audio_buffer(old);
            }
        }

        for i in 0..DRUM_PAD_COUNT {
            replace_cv_slot(&mut self.gain[i], inputs, pool, CV_GROUP_GAIN, i);
            replace_cv_slot(&mut self.pan[i], inputs, pool, CV_GROUP_PAN, i);
            replace_cv_slot(&mut self.pitch[i], inputs, pool, CV_GROUP_PITCH, i);
            replace_cv_slot(&mut self.decay[i], inputs, pool, CV_GROUP_DECAY, i);
            replace_cv_slot(&mut self.tone[i], inputs, pool, CV_GROUP_TONE, i);
        }
    }

    #[inline]
    #[must_use]
    pub(super) fn sample_at(
        buf_opt: Option<&AudioBuffer>,
        frame: usize,
        fallback: f32,
        min: f32,
        max: f32,
    ) -> f32 {
        let Some(buf) = buf_opt else {
            return fallback;
        };
        let ch = buf.channels().max(MIN_CHANNELS);
        let raw = buf.as_raw();
        let idx = frame * ch;
        if idx < raw.len() {
            let val = raw[idx];
            if val.is_finite() {
                return val.clamp(min, max);
            }
        }
        fallback
    }

    pub(super) fn recycle_all(&mut self, pool: &mut AudioBufferPool) {
        for arr in [
            &mut self.gain,
            &mut self.pan,
            &mut self.pitch,
            &mut self.decay,
            &mut self.tone,
        ] {
            for slot in arr.iter_mut() {
                if let Some(buf) = slot.take() {
                    pool.return_audio_buffer(buf);
                }
            }
        }
    }
}

impl DrumMachineNode {
    pub(super) fn render_synth_slice(
        &mut self,
        ctx: &DrumSliceRenderCtx<'_>,
        pad_bufs: &mut [Option<AudioBuffer>; DRUM_PAD_COUNT],
        pool: &mut AudioBufferPool,
    ) {
        self.finished_indices_scratch.clear();
        let mut active_count = 0usize;
        let sample_rate = self.sample_rate;
        let bank = &mut *self.pad_bank;

        for (i, entry) in self.voices.iter_mut().enumerate() {
            if !entry.0.amp_env().is_fade_out {
                if active_count >= ctx.max_voices {
                    entry.0.choke(sample_rate);
                } else {
                    active_count += 1;
                }
            }
            let Some(pad_idx) = Self::pad_for_note(entry.2) else {
                self.finished_indices_scratch.push(i);
                continue;
            };
            let buf = pad_bufs[pad_idx]
                .get_or_insert_with(|| pool.get_audio_buffer_zeroed(ctx.frames, ctx.channels));
            render_synth_voice_slice(entry, pad_idx, i, bank, ctx, buf.as_raw_mut());
            if entry.0.is_idle() {
                self.finished_indices_scratch.push(i);
            }
        }

        self.prune_finished_synth_voices();
    }

    fn prune_finished_synth_voices(&mut self) {
        for &rm_idx in self.finished_indices_scratch.iter().rev() {
            let prev_len = self.voices.len();
            self.voices.remove(rm_idx);
            self.pad_bank
                .voice_drifts
                .copy_within((rm_idx + 1)..prev_len, rm_idx);
            self.pad_bank
                .voice_vel_norms
                .copy_within((rm_idx + 1)..prev_len, rm_idx);
            self.pad_bank
                .voice_comp_lp
                .copy_within((rm_idx + 1)..prev_len, rm_idx);
            self.pad_bank
                .voice_comp_smooth
                .copy_within((rm_idx + 1)..prev_len, rm_idx);
        }
    }

    pub(super) fn render_sample_slice(
        &mut self,
        ctx: &DrumSliceRenderCtx<'_>,
        pad_bufs: &mut [Option<AudioBuffer>; DRUM_PAD_COUNT],
        pool: &mut AudioBufferPool,
    ) {
        self.finished_samples_scratch.clear();
        let mut active_sample_count = 0usize;
        let env = SampleSliceEnv {
            articulations: &self.pad_articulations,
            samples: &self.samples,
            sample_channels: &self.sample_channels,
            bank: &self.pad_bank,
            sample_rate: self.sample_rate,
            master_tune: self.master_tune,
        };

        for (idx, sample) in self.active_samples.iter_mut().enumerate() {
            if !sample.fading {
                if active_sample_count >= ctx.max_voices {
                    sample.begin_fade_out(env.sample_rate);
                } else {
                    active_sample_count += 1;
                }
            }
            if step_active_sample(sample, idx, &env, ctx, pad_bufs, pool) == SampleStepOutcome::Done
            {
                self.finished_samples_scratch.push(idx);
            }
        }

        self.prune_finished_samples();
    }

    fn prune_finished_samples(&mut self) {
        for &rm_idx in self.finished_samples_scratch.iter().rev() {
            if rm_idx < self.active_samples.len() {
                let prev_len = self.active_samples.len();
                self.active_samples.remove(rm_idx);
                self.pad_bank
                    .sample_drifts
                    .copy_within((rm_idx + 1)..prev_len, rm_idx);
            }
        }
    }

    pub(super) fn mix_and_route_pad_outputs(
        &mut self,
        ctx: &DrumMixRouteCtx<'_, '_>,
        pad_bufs: &mut [Option<AudioBuffer>; DRUM_PAD_COUNT],
        clap_diffusers: &mut [ClapStereoDiffuser; CLAP_DIFFUSER_SLOTS],
        output_batch: &mut crate::graph::DataBatch,
        pool: &mut AudioBufferPool,
    ) {
        if ctx.gain_param.is_constant() {
            let g_in = ctx.gain_param.base();
            if g_in.is_finite() {
                self.gain = g_in.clamp(ZERO_GAIN, MAX_PAD_GAIN);
            }
        }
        let any_pad_active = pad_bufs.iter().any(Option::is_some);
        if !self.smoother_initialized
            || !self.smoothed_gain.is_finite()
            || !self.smoothed_pan.is_finite()
            || !any_pad_active
        {
            self.smoothed_gain = self.gain;
            self.smoothed_pan = self.pan;
            self.smoother_initialized = true;
        }
        let has_gain_cable = ctx.gain_param.as_option_slice().is_some();
        let target_gain = self.gain;
        let target_pan = self.pan;
        let gain_ramping =
            !has_gain_cable && (target_gain - self.smoothed_gain).abs() > SMOOTHER_EPS;
        let pan_ramping = (target_pan - self.smoothed_pan).abs() > SMOOTHER_EPS;
        let per_frame_post = has_gain_cable || gain_ramping || pan_ramping;
        let mut master_buf = pool.get_audio_buffer_zeroed(ctx.frames, ctx.channels);
        for (i, p_buf_opt) in pad_bufs.iter_mut().enumerate().take(DRUM_PAD_COUNT) {
            if let Some(mut p_buf) = p_buf_opt.take() {
                if let Some(slot) = clap_diffuser_slot(i)
                    && DrumModel::from_f32(self.pad_bank.pad_models[i]) == DrumModel::Clap
                    && self.pad_articulations[i].layers.is_empty()
                    && !self
                        .samples
                        .keys()
                        .any(|&n| Self::pad_for_note(n) == Some(i))
                {
                    clap_diffusers[slot].widen_stereo_buffer(
                        &mut p_buf,
                        self.spread,
                        ctx.sample_rate,
                    );
                    if !self
                        .voices
                        .iter()
                        .any(|(_, _, n, _)| Self::pad_for_note(*n) == Some(i))
                    {
                        clap_diffusers[slot].reset();
                    }
                }
                let base_pad_g = self.pad_bank.pad_gains[i].clamp(ZERO_GAIN, MAX_PAD_GAIN);
                apply_pad_gain_cv(
                    &mut p_buf,
                    base_pad_g,
                    ctx.pad_cv.gain[i].as_ref(),
                    ctx.frames,
                );
                let eff_pad_pan = PadCvBuffers::sample_at(
                    ctx.pad_cv.pan[i].as_ref(),
                    0,
                    self.pad_bank.pad_pans[i],
                    MIN_PAN_CLAMP,
                    MAX_PAN_CLAMP,
                );
                p_buf.pan = (pad_stereo_position(i, self.smoothed_pan, self.spread) + eff_pad_pan)
                    .clamp(MIN_PAN_CLAMP, MAX_PAN_CLAMP);
                let mix_g = if per_frame_post {
                    UNITY_GAIN
                } else {
                    self.smoothed_gain
                };
                if let Err(e) = master_buf.mix_from(&p_buf, mix_g) {
                    crate::logging::error!("DrumMachine mix_from failed: {e:?}");
                }
                output_batch.set(
                    Self::OUTPUT_PAD + i,
                    crate::graph::DataValue::Audio(p_buf),
                    pool,
                );
            } else {
                if let Some(slot) = clap_diffuser_slot(i)
                    && self.voices.is_empty()
                {
                    clap_diffusers[slot].reset();
                }
                output_batch.set(Self::OUTPUT_PAD + i, crate::graph::DataValue::None, pool);
            }
        }
        if per_frame_post {
            self.apply_per_frame_post_gain_and_pan(
                &mut master_buf,
                ctx,
                has_gain_cable,
                pan_ramping,
            );
        }
        output_batch.set(
            Self::OUTPUT_OUT,
            crate::graph::DataValue::Audio(master_buf),
            pool,
        );
    }

    fn apply_per_frame_post_gain_and_pan(
        &mut self,
        master_buf: &mut AudioBuffer,
        ctx: &DrumMixRouteCtx<'_, '_>,
        has_gain_cable: bool,
        pan_ramping: bool,
    ) {
        let target_gain = self.gain;
        let target_pan = self.pan;
        let ch_count = master_buf.channels().max(MIN_CHANNELS);
        let raw = master_buf.as_raw_mut();
        let base_pan = self.smoothed_pan;
        for f in 0..ctx.frames {
            let frame_gain = if has_gain_cable {
                let g = ctx.gain_param.at(f);
                let clamped = if g.is_finite() {
                    g.clamp(ZERO_GAIN, MAX_PAD_GAIN)
                } else {
                    self.smoothed_gain
                };
                self.smoothed_gain = clamped;
                clamped
            } else {
                self.smoothed_gain += SMOOTHER_ALPHA * (target_gain - self.smoothed_gain);
                self.smoothed_gain
            };
            let (gl, gr) = if pan_ramping {
                self.smoothed_pan += SMOOTHER_ALPHA * (target_pan - self.smoothed_pan);
                let delta_pan = (self.smoothed_pan - base_pan).clamp(MIN_PAN_CLAMP, MAX_PAN_CLAMP);
                crate::graph::buffers::audio_buffer::stereo_balance_gains(delta_pan)
            } else {
                (UNITY_GAIN, UNITY_GAIN)
            };
            if ch_count >= STEREO_CHANNELS && (f + MIN_CHANNELS) * ch_count <= raw.len() {
                raw[f * ch_count] *= frame_gain * gl;
                raw[f * ch_count + MIN_CHANNELS] *= frame_gain * gr;
            } else if f * ch_count < raw.len() {
                raw[f * ch_count] *= frame_gain;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VoiceTimbreKind {
    Metallic,
    Membrane,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SampleStepOutcome {
    Keep,
    Done,
}

struct SampleSliceEnv<'a> {
    articulations: &'a [super::DrumPadArticulation; DRUM_PAD_COUNT],
    samples: &'a hashbrown::HashMap<u8, alloc::sync::Arc<alloc::vec::Vec<f32>>>,
    sample_channels: &'a hashbrown::HashMap<u8, core::num::NonZeroU8>,
    bank: &'a super::DrumPadBank,
    sample_rate: f32,
    master_tune: f32,
}

#[derive(Clone, Copy)]
struct SampleRateTuneCtx {
    master_tune: f32,
    pad_sr: f32,
    engine_sr: f32,
}

#[inline]
#[must_use]
const fn classify_voice_timbre(voice: &DrumVoice) -> VoiceTimbreKind {
    if matches!(
        voice,
        DrumVoice::Hat(_)
            | DrumVoice::Clap(_)
            | DrumVoice::Crash(_)
            | DrumVoice::Ride(_)
            | DrumVoice::Cowbell(_)
            | DrumVoice::ShakerGuiro(_)
            | DrumVoice::Tambourine(_)
    ) {
        VoiceTimbreKind::Metallic
    } else {
        VoiceTimbreKind::Membrane
    }
}

fn render_synth_voice_slice(
    entry: &mut super::ActiveDrumVoice,
    pad_idx: usize,
    voice_idx: usize,
    bank: &mut super::DrumPadBank,
    ctx: &DrumSliceRenderCtx<'_>,
    raw_out: &mut [f32],
) {
    let (voice, delay, _note, velocity) = entry;
    let base_pitch = bank.pad_pitches[pad_idx];
    let base_decay = bank.pad_decays[pad_idx];
    let snap = bank.pad_snaps[pad_idx];
    let base_tone = bank.pad_tones[pad_idx];
    let fine_factor = sample_articulation::exp2_exact_f32(
        (bank.pad_fines[pad_idx] - FINE_TUNE_CENTER) * FINE_TUNE_OCTAVE_SCALE,
    );
    let drift = bank.voice_drifts[voice_idx];
    let vel_norm = bank.voice_vel_norms[voice_idx];
    let vel_decay_mult = compute_vel_decay_mult(vel_norm);
    let v = velocity.clamp(ZERO_GAIN, MAX_VELOCITY_CLAMP);
    let v_sq = v * v;
    let vel_snap = (snap * (VEL_SNAP_BASE + VEL_SNAP_SCALE * v_sq)).clamp(ZERO_GAIN, UNITY_GAIN);
    let timbre = classify_voice_timbre(voice);
    let is_low_drum = matches!(voice, DrumVoice::Kick(_) | DrumVoice::Tom(_));
    let base_vel_tone = scale_voice_tone(base_tone, vel_norm, timbre);
    let pitch_cv = ctx.pad_cv.pitch[pad_idx].as_ref();
    let decay_cv = ctx.pad_cv.decay[pad_idx].as_ref();
    let tone_cv = ctx.pad_cv.tone[pad_idx].as_ref();
    let target_comp = bank.pad_comps[pad_idx].clamp(ZERO_GAIN, UNITY_GAIN);
    let comp_smooth_a = crate::dsp::drums::one_pole_lp_coeff(COMP_PARAM_SMOOTH_HZ, ctx.sample_rate);
    let comp_lp_a = if is_low_drum {
        crate::dsp::drums::one_pole_lp_coeff(DRIVEN_LOW_DRUM_LP_HZ, ctx.sample_rate)
    } else {
        UNITY_GAIN
    };
    let noise_amt = (bank.pad_noises[pad_idx] - FINE_TUNE_CENTER) * NOISE_MOD_SCALE;
    let drifted_master = ctx.master_factor * drift.pitch_mult;
    let comp_lp = &mut bank.voice_comp_lp[voice_idx];
    let comp_state = &mut bank.voice_comp_smooth[voice_idx];

    for frame in ctx.slice_start..ctx.slice_end {
        if *delay > 0 {
            *delay -= 1;
            continue;
        }
        if voice.is_idle() {
            break;
        }
        let pitch = PadCvBuffers::sample_at(
            pitch_cv,
            frame,
            base_pitch,
            ZERO_GAIN,
            params::MAX_PITCH_CLAMP,
        );
        let decay = (PadCvBuffers::sample_at(decay_cv, frame, base_decay, ZERO_GAIN, UNITY_GAIN)
            * vel_decay_mult
            * drift.decay_mult)
            .clamp(ZERO_GAIN, UNITY_GAIN);
        let vel_tone = if tone_cv.is_some() {
            let t = PadCvBuffers::sample_at(tone_cv, frame, base_tone, ZERO_GAIN, UNITY_GAIN);
            scale_voice_tone(t, vel_norm, timbre)
        } else {
            base_vel_tone
        };
        let drifted_tone = (vel_tone * drift.tone_mult).clamp(ZERO_GAIN, UNITY_GAIN);
        let raw_v = voice.process(
            pitch,
            decay,
            drifted_master,
            fine_factor,
            (vel_snap + noise_amt).clamp(ZERO_GAIN, UNITY_GAIN),
            drifted_tone,
        ) * v;
        *comp_state += comp_smooth_a * (target_comp - *comp_state);
        let comp = *comp_state;
        let val = if comp > COMP_ACTIVE_EPS {
            let comp_gain_inv = UNITY_GAIN / (UNITY_GAIN + comp * COMP_GAIN_COMP_SCALE);
            let shaped =
                smooth_pad_saturate(raw_v * (UNITY_GAIN + comp * COMP_DRIVE_SCALE)) * comp_gain_inv;
            if is_low_drum {
                comp_lp[0] += comp_lp_a * (shaped - comp_lp[0]);
                comp_lp[1] += comp_lp_a * (comp_lp[0] - comp_lp[1]);
                comp_lp[2] += comp_lp_a * (comp_lp[1] - comp_lp[2]);
                let wet = (comp * COMP_LP_RAMP_SCALE).min(UNITY_GAIN);
                shaped + wet * (comp_lp[2] - shaped)
            } else {
                shaped
            }
        } else {
            if is_low_drum {
                comp_lp[0] = raw_v;
                comp_lp[1] = raw_v;
                comp_lp[2] = raw_v;
            }
            raw_v
        };
        accumulate_pad_frame(raw_out, frame, ctx.channels, val);
    }
}

#[must_use]
fn step_active_sample(
    sample: &mut super::ActiveDrumSample,
    sample_idx: usize,
    env: &SampleSliceEnv<'_>,
    ctx: &DrumSliceRenderCtx<'_>,
    pad_bufs: &mut [Option<AudioBuffer>; DRUM_PAD_COUNT],
    pool: &mut AudioBufferPool,
) -> SampleStepOutcome {
    let pad_idx = sample.pad_idx;
    let Some((sample_data, src_channels)) =
        resolve_sample_source(sample, env.articulations, env.samples, env.sample_channels)
    else {
        return SampleStepOutcome::Done;
    };
    let total_sample_frames = sample_data.len() / src_channels.max(MIN_CHANNELS);
    let slice_frames = ctx.slice_end - ctx.slice_start;
    let Some(start_frame) = advance_sample_delay(sample, ctx.slice_start, slice_frames) else {
        return SampleStepOutcome::Keep;
    };
    let end_pos = compute_sample_end_pos(
        env.bank,
        pad_idx,
        sample.decay_mult,
        ctx.pad_cv.decay[pad_idx].as_ref(),
        start_frame,
        total_sample_frames,
    );
    let out_frames = ctx.slice_end.saturating_sub(start_frame);
    if sample.start_pos < end_pos && out_frames > 0 {
        let buf = pad_bufs[pad_idx]
            .get_or_insert_with(|| pool.get_audio_buffer_zeroed(ctx.frames, ctx.channels));
        let rate = compute_sample_playback_rate(
            env.bank,
            pad_idx,
            sample_idx,
            ctx.pad_cv.pitch[pad_idx].as_ref(),
            start_frame,
            SampleRateTuneCtx {
                master_tune: env.master_tune,
                pad_sr: env.articulations[pad_idx].sample_rate,
                engine_sr: env.sample_rate,
            },
        );
        sample_articulation::render_drum_sample_frames(
            sample,
            &sample_articulation::DrumSampleRenderParams {
                sample_data,
                src_channels,
                end_pos,
                rate,
                engine_sr: env.sample_rate,
                comp: env.bank.pad_comps[pad_idx].clamp(ZERO_GAIN, UNITY_GAIN),
                start_frame,
                out_frames,
                channels: ctx.channels,
            },
            buf.as_raw_mut(),
        );
    }
    if sample.start_pos >= end_pos || (sample.fading && sample.fade_gain <= ZERO_GAIN) {
        SampleStepOutcome::Done
    } else {
        SampleStepOutcome::Keep
    }
}

#[must_use]
fn resolve_sample_source<'a>(
    sample: &super::ActiveDrumSample,
    articulations: &'a [super::DrumPadArticulation; DRUM_PAD_COUNT],
    samples: &'a hashbrown::HashMap<u8, alloc::sync::Arc<alloc::vec::Vec<f32>>>,
    sample_channels: &hashbrown::HashMap<u8, core::num::NonZeroU8>,
) -> Option<(&'a [f32], usize)> {
    if let Some(layer_idx) = sample.layer_idx {
        let layer = articulations[sample.pad_idx].layers.get(layer_idx)?;
        Some((&layer.samples, MIN_CHANNELS))
    } else {
        let s = samples.get(&sample.note)?;
        let ch_count = sample_channels
            .get(&sample.note)
            .map_or(MIN_CHANNELS, |c| usize::from(c.get()));
        Some((s, ch_count))
    }
}

#[must_use]
const fn advance_sample_delay(
    sample: &mut super::ActiveDrumSample,
    slice_start: usize,
    slice_frames: usize,
) -> Option<usize> {
    if sample.delay_frames == 0 {
        return Some(slice_start);
    }
    if sample.delay_frames >= slice_frames {
        sample.delay_frames -= slice_frames;
        return None;
    }
    let d = sample.delay_frames;
    sample.delay_frames = 0;
    Some(slice_start + d)
}

#[must_use]
fn compute_sample_end_pos(
    bank: &super::DrumPadBank,
    pad_idx: usize,
    decay_mult: f32,
    decay_cv: Option<&AudioBuffer>,
    start_frame: usize,
    total_sample_frames: usize,
) -> usize {
    let decay_scale = if let Some(d_cv) = decay_cv {
        PadCvBuffers::sample_at(
            Some(d_cv),
            start_frame,
            UNITY_GAIN,
            MIN_DECAY_CV_SCALE,
            UNITY_GAIN,
        )
    } else {
        UNITY_GAIN
    };
    let raw_start = bank.pad_slice_starts[pad_idx];
    let s_start = if raw_start.is_finite() {
        raw_start.clamp(ZERO_GAIN, UNITY_GAIN)
    } else {
        ZERO_GAIN
    };
    let raw_len = bank.pad_slice_lens[pad_idx] * decay_mult * decay_scale;
    let s_len = if raw_len.is_finite() {
        raw_len.clamp(MIN_DECAY_CV_SCALE, UNITY_GAIN)
    } else {
        UNITY_GAIN
    };
    let end = (((s_start + s_len).min(UNITY_GAIN)) * total_sample_frames as f32) as usize;
    end.min(total_sample_frames)
}

#[must_use]
fn compute_sample_playback_rate(
    bank: &super::DrumPadBank,
    pad_idx: usize,
    sample_idx: usize,
    pitch_cv: Option<&AudioBuffer>,
    start_frame: usize,
    tune: SampleRateTuneCtx,
) -> f32 {
    let default_pad_pitch = DEFAULT_PADS
        .get(pad_idx)
        .map_or(DEFAULT_PAD_PITCH_FALLBACK, |p| p.pitch);
    let eff_pitch = PadCvBuffers::sample_at(
        pitch_cv,
        start_frame,
        bank.pad_pitches[pad_idx],
        ZERO_GAIN,
        params::MAX_PITCH_CLAMP,
    );
    let safe_eff_pitch = if eff_pitch.is_finite() {
        eff_pitch.clamp(ZERO_GAIN, params::MAX_PITCH_CLAMP)
    } else {
        default_pad_pitch
    };
    let safe_pad_fine = if bank.pad_fines[pad_idx].is_finite() {
        bank.pad_fines[pad_idx].clamp(ZERO_GAIN, UNITY_GAIN)
    } else {
        FINE_TUNE_CENTER
    };
    let safe_master_tune = if tune.master_tune.is_finite() {
        tune.master_tune.clamp(ZERO_GAIN, UNITY_GAIN)
    } else {
        FINE_TUNE_CENTER
    };
    let pitch_semitones = (safe_eff_pitch - default_pad_pitch) * PAD_PITCH_SEMITONE_SPAN
        + (safe_pad_fine - FINE_TUNE_CENTER) * FINE_TUNE_SEMITONE_SPAN
        + (safe_master_tune - FINE_TUNE_CENTER) * PAD_PITCH_SEMITONE_SPAN;
    let pitch_rate = if pitch_semitones.abs() > PITCH_SEMITONE_EPS {
        sample_articulation::exact_semitone_ratio_f32(pitch_semitones)
            .clamp(MIN_PITCH_RATE, MAX_PITCH_RATE)
    } else {
        UNITY_GAIN
    };
    let sample_sr = if tune.pad_sr.is_finite() && tune.pad_sr > ZERO_GAIN {
        tune.pad_sr
    } else {
        tune.engine_sr
    };
    let sr_ratio = (sample_sr / tune.engine_sr.max(UNITY_GAIN)).clamp(MIN_SR_RATIO, MAX_SR_RATIO);
    (pitch_rate * sr_ratio * bank.sample_drifts[sample_idx].pitch_mult)
        .clamp(MIN_SR_RATIO, MAX_SR_RATIO)
}

#[inline]
#[must_use]
fn compute_vel_decay_mult(vel_norm: f32) -> f32 {
    let vel_delta = vel_norm.clamp(ZERO_GAIN, UNITY_GAIN) - NOMINAL_VEL_NORM;
    (UNITY_GAIN + VEL_DECAY_SLOPE * vel_delta).clamp(MIN_VEL_DECAY_MULT, MAX_VEL_DECAY_MULT)
}

#[inline]
#[must_use]
fn scale_voice_tone(tone: f32, vel_norm: f32, timbre: VoiceTimbreKind) -> f32 {
    let vel_delta = vel_norm.clamp(ZERO_GAIN, UNITY_GAIN) - NOMINAL_VEL_NORM;
    match timbre {
        VoiceTimbreKind::Metallic => (tone
            * (UNITY_GAIN + METALLIC_VEL_TONE_MULT_SLOPE * vel_delta)
            + METALLIC_VEL_TONE_ADD_SLOPE * vel_delta)
            .clamp(MIN_SCALED_TONE, UNITY_GAIN),
        VoiceTimbreKind::Membrane => (tone
            * (UNITY_GAIN + MEMBRANE_VEL_TONE_MULT_SLOPE * vel_delta)
            + MEMBRANE_VEL_TONE_ADD_SLOPE * vel_delta)
            .clamp(MIN_SCALED_TONE, UNITY_GAIN),
    }
}

#[inline]
fn accumulate_pad_frame(raw_out: &mut [f32], frame: usize, channels: usize, val: f32) {
    if channels == STEREO_CHANNELS && raw_out.len() >= (frame + MIN_CHANNELS) * STEREO_CHANNELS {
        raw_out[frame * STEREO_CHANNELS] += val;
        raw_out[frame * STEREO_CHANNELS + MIN_CHANNELS] += val;
    } else if frame < raw_out.len() {
        raw_out[frame] += val;
    } else {
        for c in 0..channels {
            let idx = frame * channels + c;
            if idx < raw_out.len() {
                raw_out[idx] += val;
            }
        }
    }
}

fn apply_pad_gain_cv(
    p_buf: &mut AudioBuffer,
    base_pad_g: f32,
    gain_cv: Option<&AudioBuffer>,
    frames: usize,
) {
    if let Some(cv) = gain_cv {
        let ch = p_buf.channels().max(MIN_CHANNELS);
        let raw = p_buf.as_raw_mut();
        for f in 0..frames {
            let fg = PadCvBuffers::sample_at(Some(cv), f, base_pad_g, ZERO_GAIN, MAX_PAD_GAIN);
            let row = f * ch;
            for c in 0..ch {
                if row + c < raw.len() {
                    raw[row + c] *= fg;
                }
            }
        }
    } else if (base_pad_g - UNITY_GAIN).abs() > UNITY_GAIN_EPS {
        for s in p_buf.as_raw_mut() {
            *s *= base_pad_g;
        }
    }
}
