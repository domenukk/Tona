//! Pure-Rust `TechSinger` Stage-1 `s1.pitch_flownet` (`ReflowF0`) neural pitch contour predictor
//! and concert-pitch-anchored human singing prosody builder.
//!
//! Loads all 90 trained `s1.pitch_flownet.*` tensors from `techsinger_svs.safetensors`, runs the
//! dilated `WaveNet` Rectified Flow ODE (`dilation = 2^(i % 4)`, `x0 ~ N(0, 1)`, `f0_sample_clip`
//! dynamic endpoint projection within `±3` semitones of the score note), and preserves full
//! intra-note neural scoops, vocal-fold transitions, and natural vibrato while centering each
//! sustained vowel nucleus cleanly on concert pitch.

use alloc::{format, vec, vec::Vec};

use fast_rands::StdRand;
use hashbrown::HashMap;

use super::{
    ops::{
        Conv1dLayer, LinearLayer, SvsTensorView, mish_exact, sample_standard_normal,
        sinusoidal_step_embedding, wavenet_gated_act_tc,
    },
    vocoder_nsf::{SVS_HOP_SAMPLES, SVS_VOCODER_SR_HZ},
};

/// Channel width inside `s1.pitch_flownet` (`192`).
const PITCH_FLOW_CHANNELS: usize = 192;
/// Number of residual `WaveNet` layers in `s1.pitch_flownet` (`10`).
const PITCH_FLOW_LAYERS: usize = 10;
/// Dilation cycle length (`f0_dilation_cycle_length = 4` -> `1, 2, 4, 8`).
const PITCH_FLOW_DILATION_CYCLE: usize = 4;
/// Exact integer-timestep Euler ODE steps (`20` steps -> `0, 50, ..., 950` in `0..1000`).
const PITCH_FLOW_ODE_STEPS: usize = 20;
/// Low-variance Gaussian prior (`0.10`) for legacy detrended Euler mode.
const PITCH_FLOW_INIT_NOISE_STD: f32 = 0.10;
/// `TechSinger` `minmax_norm` minimum `log2(Hz)` (`6.0` -> `64.0 Hz`).
const F0_NORM_LOG2_MIN: f32 = 6.0;
/// `TechSinger` `minmax_norm` `log2(Hz)` span (`10.0 - 6.0 = 4.0` octaves -> `64..1024 Hz`).
const F0_NORM_LOG2_SPAN: f32 = 4.0;
/// `log2(440.0)` concert A4 reference in octaves.
const LOG2_CONCERT_A4_HZ: f32 = 8.781_36;
/// Exact `minmax_denorm` slope in semitones per normalized unit (`0.5 * 4.0 * 12.0 = 24.0`).
const REFLOW_SEMITONES_PER_UNIT: f32 = 24.0;
/// Exact `minmax_denorm` center MIDI at `y = 0` (`256 Hz` -> `69 + 12 * (8 - log2(440))`).
const REFLOW_CENTER_MIDI: f32 = 69.0 + 12.0 * (8.0 - LOG2_CONCERT_A4_HZ);
/// Dynamic endpoint projection bound around the score MIDI note (`±3.0` semitones in `techsinger.py`).
const DYN_CLIP_SEMITONE_RADIUS: f32 = 3.0;
/// Half-width (`8` frames -> `17`-frame ≈ `90 ms` window) for smooth intra-note detrending.
const DETREND_HALF_WINDOW_FRAMES: usize = 8;
/// Maximum zero-mean neural micro-prosody excursion (`±15` cents) keeping sustained harmonics pure.
const MAX_NEURAL_MICRO_PROSODY_ST: f32 = 0.15;
/// Share of neural micro-prosody retained on sustained vowels after onset settle.
const MICRO_PROSODY_SUSTAIN_SHARE: f32 = 0.26;
/// Decay window (`75 ms`) from initial vowel onset inflection into sustained prosody.
const ONSET_PROSODY_DECAY_SEC: f32 = 0.075;
/// Vocal-fold portamento duration across contiguous articulated syllables (`24 ms`).
const CONTIGUOUS_SYLLABLE_GLIDE_SEC: f32 = 0.024;
/// Largest share of voiced vowel time spent gliding across an articulated syllable boundary.
const CONTIGUOUS_SYLLABLE_GLIDE_SHARE: f32 = 0.20;
/// Expressive vocal-fold portamento duration across `_` melisma slurs (`45 ms`).
const MELISMA_SLUR_GLIDE_SEC: f32 = 0.045;
/// Largest share of a melisma note spent gliding from the previous note.
const MELISMA_SLUR_GLIDE_SHARE: f32 = 0.32;
/// Post-beat settle time (`16 ms`) when gliding across a pre-beat voiced onset consonant.
const VOICED_LEAD_IN_SETTLE_SEC: f32 = 0.016;
/// Delay (`65 ms`) before periodic vibrato begins blooming on sustained notes.
const VIBRATO_BLOOM_DELAY_SEC: f32 = 0.065;
/// Vibrato onset bloom ramp duration (`145 ms`) so short syllables stay agile and long notes bloom.
const VIBRATO_BLOOM_RAMP_SEC: f32 = 0.145;
/// Natural human vocal vibrato rate (`5.55 Hz`).
const VIBRATO_RATE_HZ: f32 = 5.55;
/// Secondary organic vibrato drift rate (`2.73 Hz`) preventing mechanical LFO periodicity.
const VIBRATO_SUB_DRIFT_HZ: f32 = 2.73;
/// Minimum onset length (`5` frames) granting `JH` a single `5.3 ms` unvoiced stop-release burst frame.
const JH_SINGLE_BURST_MIN_FRAMES: usize = 5;
/// Minimum onset length (`9` frames) granting `JH` a `2`-frame (`10.7 ms`) unvoiced burst before voicing.
const JH_DOUBLE_BURST_MIN_FRAMES: usize = 9;

/// Per-frame phonetic voicing constraint applied alongside `UvPredictor` for voiced affricate `JH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameVoicingPolicy {
    /// Use `frame_unvoiced_cons` and `UvPredictor` (keeping vowels voiced and natural coda releases open).
    #[default]
    NeuralDefault,
    /// Force unvoiced (`f0 = 0 Hz`) for the initial `1..=2`-frame release burst of a `JH` onset.
    ForceUnvoiced,
    /// Force voiced (`f0 > 0 Hz`) for the post-burst release of a `JH` onset.
    ForceVoiced,
}

/// Syllable-position voicing class passed to [`phoneme_frame_voicing_policy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhonemeVoicingClass {
    /// Defer to `frame_unvoiced_cons`, `frame_vowel`, and neural `UvPredictor` (stops, sonorants, codas).
    #[default]
    Default,
    /// Syllable-initial voiced postalveolar affricate `JH` preceding a vowel nucleus.
    JhOnset,
}

/// Computes the per-frame voicing policy for frame `frame_idx_in_phone` (`0..phone_frame_count`).
///
/// Splits `JH` (`>= 5` frames) into a crisp `1..=2`-frame initial unvoiced burst (`ForceUnvoiced`,
/// preserving transient clarity on contiguous clusters like `su -> jan`) followed by a voiced
/// `/dʒ/` release (`ForceVoiced`), while leaving stops and sonorant codas to `UvPredictor`.
#[inline]
#[must_use]
pub const fn phoneme_frame_voicing_policy(
    class: PhonemeVoicingClass,
    frame_idx_in_phone: usize,
    phone_frame_count: usize,
) -> FrameVoicingPolicy {
    match class {
        PhonemeVoicingClass::Default => FrameVoicingPolicy::NeuralDefault,
        PhonemeVoicingClass::JhOnset => {
            let burst_frames = if phone_frame_count >= JH_DOUBLE_BURST_MIN_FRAMES {
                2
            } else if phone_frame_count >= JH_SINGLE_BURST_MIN_FRAMES {
                1
            } else {
                0
            };
            if frame_idx_in_phone < burst_frames {
                FrameVoicingPolicy::ForceUnvoiced
            } else {
                FrameVoicingPolicy::ForceVoiced
            }
        }
    }
}

struct PitchFlowScratch {
    x: Vec<f32>,
    skip_sum: Vec<f32>,
    y_in: Vec<f32>,
    act: Vec<f32>,
    dil_out: Vec<f32>,
    out_p: Vec<f32>,
    sk_h: Vec<f32>,
    t_h: Vec<f32>,
    t_emb: Vec<f32>,
    d_step: Vec<f32>,
}

impl PitchFlowScratch {
    fn new(t_len: usize) -> Self {
        Self {
            x: Vec::with_capacity(t_len * PITCH_FLOW_CHANNELS),
            skip_sum: vec![0.0_f32; t_len * PITCH_FLOW_CHANNELS],
            y_in: vec![0.0_f32; t_len * PITCH_FLOW_CHANNELS],
            act: vec![0.0_f32; t_len * PITCH_FLOW_CHANNELS],
            dil_out: Vec::with_capacity(t_len * 2 * PITCH_FLOW_CHANNELS),
            out_p: Vec::with_capacity(t_len * 2 * PITCH_FLOW_CHANNELS),
            sk_h: Vec::with_capacity(t_len * PITCH_FLOW_CHANNELS),
            t_h: vec![0.0_f32; 4 * PITCH_FLOW_CHANNELS],
            t_emb: vec![0.0_f32; PITCH_FLOW_CHANNELS],
            d_step: vec![0.0_f32; PITCH_FLOW_CHANNELS],
        }
    }
}

#[derive(Debug, Clone)]
struct PitchFlowResidualLayer {
    dilation: usize,
    diffusion_proj: LinearLayer,
    dilated_conv: Conv1dLayer,
    cond_proj: Conv1dLayer,
    output_proj: Conv1dLayer,
}

/// Pre-loaded, pre-transposed `s1.pitch_flownet` (`ReflowF0`) neural F0 contour predictor.
#[derive(Debug, Clone)]
pub struct ReflowF0Predictor {
    in_proj: Conv1dLayer,
    mlp0: LinearLayer,
    mlp2: LinearLayer,
    layers: Vec<PitchFlowResidualLayer>,
    skip_proj: Conv1dLayer,
    out_proj: Conv1dLayer,
}

/// Frame-level score and voicing inputs for [`synthesize_expressive_f0_contour`].
#[derive(Debug)]
pub struct ExpressiveF0Inputs<'a> {
    /// Target MIDI note per mel frame (`0` on `<SP>` rests).
    pub frame_notes: &'a [usize],
    /// Whether each mel frame belongs to a vowel nucleus.
    pub frame_vowel: &'a [bool],
    /// Whether each mel frame belongs to a voiceless consonant (`/s/`, `/t/`, `/sh/`, `/hh/`, ...).
    pub frame_unvoiced_cons: &'a [bool],
    /// Phonetic VOT / affricate-burst voicing policy per mel frame.
    pub frame_voicing_policy: &'a [FrameVoicingPolicy],
    /// Whether each mel frame is an onset consonant leading in ahead of its scored note start.
    pub frame_lead_in: &'a [bool],
    /// Contiguous note-group index per mel frame.
    pub frame_note_id: &'a [usize],
    /// True when the note is a `_` melisma slur from the immediately preceding note.
    pub frame_melisma: &'a [bool],
    /// True when the note starts immediately after the previous voiced note (`gap <= 18 ms`).
    pub frame_contiguous: &'a [bool],
    /// Neural `UvPredictor` unvoiced mask.
    pub uv_mask: &'a [bool],
    /// User-configured vibrato depth in semitones (`0.0..=2.0`).
    pub vibrato_st: f32,
    /// When `true` (`VoicePreset::Robot`), disables neural micro-prosody, glides, and vibrato.
    pub hard_robotic_step: bool,
    /// Minimum allowed voiced F0 in Hz.
    pub min_f0_hz: f32,
    /// Maximum allowed voiced F0 in Hz.
    pub max_f0_hz: f32,
}

#[inline]
fn midi_to_reflow_norm(midi: f32) -> f32 {
    let log2_hz = LOG2_CONCERT_A4_HZ + (midi - 69.0) / 12.0;
    ((log2_hz - F0_NORM_LOG2_MIN) * (2.0 / F0_NORM_LOG2_SPAN) - 1.0).clamp(-1.0, 1.0)
}

impl ReflowF0Predictor {
    /// Loads all `s1.pitch_flownet.*` tensors from zero-copy `tensors`.
    #[must_use]
    pub fn load(tensors: &HashMap<String, SvsTensorView<'_>>) -> Option<Self> {
        let conv = |w_key: &str, b_key: &str| -> Option<Conv1dLayer> {
            Conv1dLayer::from_tensors(tensors.get(w_key)?, Some(tensors.get(b_key)?))
        };
        let lin = |w_key: &str, b_key: &str| -> Option<LinearLayer> {
            LinearLayer::from_tensors(tensors.get(w_key)?, tensors.get(b_key)?)
        };

        let mut layers = Vec::with_capacity(PITCH_FLOW_LAYERS);
        for i in 0..PITCH_FLOW_LAYERS {
            let lp = format!("s1.pitch_flownet.residual_layers.{i}");
            layers.push(PitchFlowResidualLayer {
                dilation: 1usize << (i % PITCH_FLOW_DILATION_CYCLE),
                diffusion_proj: lin(
                    &format!("{lp}.diffusion_projection.weight"),
                    &format!("{lp}.diffusion_projection.bias"),
                )?,
                dilated_conv: conv(
                    &format!("{lp}.dilated_conv.weight"),
                    &format!("{lp}.dilated_conv.bias"),
                )?,
                cond_proj: conv(
                    &format!("{lp}.conditioner_projection.weight"),
                    &format!("{lp}.conditioner_projection.bias"),
                )?,
                output_proj: conv(
                    &format!("{lp}.output_projection.weight"),
                    &format!("{lp}.output_projection.bias"),
                )?,
            });
        }

        let in_proj = conv(
            "s1.pitch_flownet.input_projection.weight",
            "s1.pitch_flownet.input_projection.bias",
        )?;
        let mlp0 = lin(
            "s1.pitch_flownet.mlp.0.weight",
            "s1.pitch_flownet.mlp.0.bias",
        )?;
        let mlp2 = lin(
            "s1.pitch_flownet.mlp.2.weight",
            "s1.pitch_flownet.mlp.2.bias",
        )?;
        let skip_proj = conv(
            "s1.pitch_flownet.skip_projection.weight",
            "s1.pitch_flownet.skip_projection.bias",
        )?;
        let out_proj = conv(
            "s1.pitch_flownet.output_projection.weight",
            "s1.pitch_flownet.output_projection.bias",
        )?;
        if in_proj.c_in != 1
            || in_proj.c_out != PITCH_FLOW_CHANNELS
            || mlp0.in_dim != PITCH_FLOW_CHANNELS
            || mlp0.out_dim != 4 * PITCH_FLOW_CHANNELS
            || mlp2.in_dim != 4 * PITCH_FLOW_CHANNELS
            || mlp2.out_dim != PITCH_FLOW_CHANNELS
            || skip_proj.c_in != PITCH_FLOW_CHANNELS
            || skip_proj.c_out != PITCH_FLOW_CHANNELS
            || out_proj.c_in != PITCH_FLOW_CHANNELS
            || out_proj.c_out != 1
            || layers.iter().any(|l| {
                l.diffusion_proj.in_dim != PITCH_FLOW_CHANNELS
                    || l.diffusion_proj.out_dim != PITCH_FLOW_CHANNELS
                    || l.dilated_conv.c_in != PITCH_FLOW_CHANNELS
                    || l.dilated_conv.c_out != 2 * PITCH_FLOW_CHANNELS
                    || l.cond_proj.c_out != 2 * PITCH_FLOW_CHANNELS
                    || l.output_proj.c_in != PITCH_FLOW_CHANNELS
                    || l.output_proj.c_out != 2 * PITCH_FLOW_CHANNELS
            })
        {
            return None;
        }
        Some(Self {
            in_proj,
            mlp0,
            mlp2,
            layers,
            skip_proj,
            out_proj,
        })
    }

    /// Runs 20-step Rectified Flow ODE integration on `pitch_inp` (`[t_mel, 256]`) with `TechSinger`
    /// `f0_sample_clip` endpoint bounds (`midi ± 3` semitones) and returns continuous MIDI `[t_mel]`.
    #[must_use]
    pub fn predict_midi_contour(
        &self,
        pitch_inp: &[f32],
        frame_notes: &[usize],
        t_mel: usize,
        rng: &mut StdRand,
    ) -> Vec<f32> {
        if t_mel == 0 {
            return Vec::new();
        }
        let cond_projs: Vec<Vec<f32>> = self
            .layers
            .iter()
            .map(|l| l.cond_proj.forward(pitch_inp, t_mel, 1, 0, 1).0)
            .collect();

        let clip_bounds: Vec<(f32, f32)> = (0..t_mel)
            .map(|t| {
                let n = if t < frame_notes.len() {
                    frame_notes[t]
                } else {
                    0
                };
                if n == 0 {
                    (-1.0, 1.0)
                } else {
                    let m = n as f32;
                    (
                        midi_to_reflow_norm(m - DYN_CLIP_SEMITONE_RADIUS),
                        midi_to_reflow_norm(m + DYN_CLIP_SEMITONE_RADIUS),
                    )
                }
            })
            .collect();

        let mut y_f0: Vec<f32> = (0..t_mel)
            .map(|_| sample_standard_normal(rng) * PITCH_FLOW_INIT_NOISE_STD)
            .collect();
        let mut v_buf = Vec::with_capacity(t_mel);
        let mut scratch = PitchFlowScratch::new(t_mel);
        let dt = 1.0 / (PITCH_FLOW_ODE_STEPS as f32);

        for step in 0..PITCH_FLOW_ODE_STEPS {
            let t0 = (step as f32) * dt;
            let step_int0 = libm::floorf(t0 * 1_000.0);
            let rem0 = (1.0 - t0).max(dt);
            let step_ratio = dt / rem0;
            self.forward_step_into(
                &y_f0,
                t_mel,
                step_int0,
                &cond_projs,
                &mut scratch,
                &mut v_buf,
            );
            for ((yv, &vp), &(lo, hi)) in y_f0.iter_mut().zip(&v_buf).zip(&clip_bounds) {
                let x_recon = rem0.mul_add(vp, *yv).clamp(lo, hi);
                *yv += (x_recon - *yv) * step_ratio;
            }
        }

        let raw_midi: Vec<f32> = y_f0
            .iter()
            .map(|&yv| yv.mul_add(REFLOW_SEMITONES_PER_UNIT, REFLOW_CENTER_MIDI))
            .collect();
        let mut smoothed = vec![0.0_f32; t_mel];
        for t in 0..t_mel {
            let m0 = raw_midi[t.saturating_sub(2)];
            let m1 = raw_midi[t.saturating_sub(1)];
            let m2 = raw_midi[t];
            let m3 = raw_midi[(t + 1).min(t_mel - 1)];
            let m4 = raw_midi[(t + 2).min(t_mel - 1)];
            smoothed[t] = (m0 + 4.0 * m1 + 6.0 * m2 + 4.0 * m3 + m4) * 0.0625;
        }
        smoothed
    }

    fn forward_step_into(
        &self,
        y_f0: &[f32],
        t_len: usize,
        step_int: f32,
        cond_projs: &[Vec<f32>],
        sc: &mut PitchFlowScratch,
        out_vel: &mut Vec<f32>,
    ) {
        let t_in = self.in_proj.forward_into(y_f0, t_len, 1, 0, 1, &mut sc.x);
        debug_assert_eq!(t_in, t_len);
        for v in &mut sc.x {
            *v = v.max(0.0);
        }
        let t_sin = sinusoidal_step_embedding(step_int, PITCH_FLOW_CHANNELS);
        self.mlp0.forward_into(&t_sin, &mut sc.t_h);
        for v in &mut sc.t_h {
            *v = mish_exact(*v);
        }
        self.mlp2.forward_into(&sc.t_h, &mut sc.t_emb);

        sc.skip_sum.fill(0.0);
        let inv_sqrt2 = core::f32::consts::FRAC_1_SQRT_2;

        for (layer, c_proj) in self.layers.iter().zip(cond_projs) {
            layer.diffusion_proj.forward_into(&sc.t_emb, &mut sc.d_step);
            for t in 0..t_len {
                let xr = &sc.x[t * PITCH_FLOW_CHANNELS..(t + 1) * PITCH_FLOW_CHANNELS];
                let yr = &mut sc.y_in[t * PITCH_FLOW_CHANNELS..(t + 1) * PITCH_FLOW_CHANNELS];
                for c in 0..PITCH_FLOW_CHANNELS {
                    yr[c] = xr[c] + sc.d_step[c];
                }
            }
            let t_dil = layer.dilated_conv.forward_into(
                &sc.y_in,
                t_len,
                1,
                layer.dilation,
                layer.dilation,
                &mut sc.dil_out,
            );
            debug_assert_eq!(t_dil, t_len);
            wavenet_gated_act_tc(&sc.dil_out, c_proj, &mut sc.act, t_len, PITCH_FLOW_CHANNELS);
            let t_op = layer
                .output_proj
                .forward_into(&sc.act, t_len, 1, 0, 1, &mut sc.out_p);
            debug_assert_eq!(t_op, t_len);
            for t in 0..t_len {
                let op = &sc.out_p[t * 2 * PITCH_FLOW_CHANNELS..(t + 1) * 2 * PITCH_FLOW_CHANNELS];
                let xr = &mut sc.x[t * PITCH_FLOW_CHANNELS..(t + 1) * PITCH_FLOW_CHANNELS];
                let sr = &mut sc.skip_sum[t * PITCH_FLOW_CHANNELS..(t + 1) * PITCH_FLOW_CHANNELS];
                for c in 0..PITCH_FLOW_CHANNELS {
                    xr[c] = (xr[c] + op[c]) * inv_sqrt2;
                    sr[c] += op[PITCH_FLOW_CHANNELS + c];
                }
            }
        }
        let scale_sk = 1.0 / libm::sqrtf(PITCH_FLOW_LAYERS as f32);
        for v in &mut sc.skip_sum {
            *v *= scale_sk;
        }
        let t_sk = self
            .skip_proj
            .forward_into(&sc.skip_sum, t_len, 1, 0, 1, &mut sc.sk_h);
        debug_assert_eq!(t_sk, t_len);
        for v in &mut sc.sk_h {
            *v = v.max(0.0);
        }
        let t_out = self
            .out_proj
            .forward_into(&sc.sk_h, t_len, 1, 0, 1, out_vel);
        debug_assert_eq!(t_out, t_len);
    }
}

/// Combines `ReflowF0` neural micro-prosody (`neural_midi_opt`), voiced-anchored inter-syllable
/// glides, and organic vibrato bloom while keeping each note's vowel core smooth on concert pitch.
#[must_use]
pub fn synthesize_expressive_f0_contour(
    inp: &ExpressiveF0Inputs<'_>,
    neural_midi_opt: Option<&[f32]>,
) -> Vec<f32> {
    let t_mel = inp.frame_notes.len();
    let frame_sec = (SVS_HOP_SAMPLES as f32) / SVS_VOCODER_SR_HZ;
    let mut f0_hz = vec![0.0_f32; t_mel];
    let mut prev_midi: Option<f32> = None;
    let mut vib_phase_sec = 0.0_f32;

    let policy_at = |fm: usize| {
        inp.frame_voicing_policy
            .get(fm)
            .copied()
            .unwrap_or(FrameVoicingPolicy::NeuralDefault)
    };
    let is_forced_unvoiced = |fm: usize| {
        inp.frame_unvoiced_cons[fm] || policy_at(fm) == FrameVoicingPolicy::ForceUnvoiced
    };

    let detrended_micro: Option<Vec<f32>> = neural_midi_opt.map(|nm| {
        let mut hp = vec![0.0_f32; t_mel];
        for t in 0..t_mel {
            let w0 = t.saturating_sub(DETREND_HALF_WINDOW_FRAMES);
            let w1 = (t + DETREND_HALF_WINDOW_FRAMES + 1).min(t_mel);
            let nid = inp.frame_note_id[t];
            let mut sum = 0.0_f32;
            let mut cnt = 0usize;
            for (k, &nm_k) in nm.iter().enumerate().take(w1).skip(w0) {
                if inp.frame_note_id[k] == nid && !is_forced_unvoiced(k) {
                    sum += nm_k;
                    cnt += 1;
                }
            }
            let local_mean = if cnt > 0 { sum / (cnt as f32) } else { nm[t] };
            hp[t] = ((nm[t] - local_mean) * 0.62)
                .clamp(-MAX_NEURAL_MICRO_PROSODY_ST, MAX_NEURAL_MICRO_PROSODY_ST);
        }
        hp
    });

    let is_voiced = |fm: usize| {
        !is_forced_unvoiced(fm)
            && (!inp.uv_mask[fm]
                || inp.frame_vowel[fm]
                || policy_at(fm) == FrameVoicingPolicy::ForceVoiced)
    };

    let mut fm_start = 0usize;
    while fm_start < t_mel {
        let nid = inp.frame_note_id[fm_start];
        let mut fm_end = fm_start + 1;
        while fm_end < t_mel && inp.frame_note_id[fm_end] == nid {
            fm_end += 1;
        }
        let midi = inp.frame_notes[fm_start];
        if midi > 0 {
            let target_midi = midi as f32;
            let first_voiced = (fm_start..fm_end).find(|&fm| is_voiced(fm));
            let first_vowel = (fm_start..fm_end)
                .find(|&fm| inp.frame_vowel[fm] && is_voiced(fm))
                .or(first_voiced);

            let is_melisma =
                !inp.hard_robotic_step && inp.frame_melisma[fm_start] && prev_midi.is_some();
            let is_contig =
                !inp.hard_robotic_step && inp.frame_contiguous[fm_start] && prev_midi.is_some();
            if !is_melisma {
                vib_phase_sec = 0.0;
            }
            let start_midi = if is_melisma || is_contig {
                prev_midi.unwrap_or(target_midi)
            } else {
                target_midi
            };

            let voiced_anchor = first_voiced.unwrap_or(fm_start);
            let vowel_anchor = first_vowel.unwrap_or(voiced_anchor);
            let voiced_dur_sec = (fm_end.saturating_sub(voiced_anchor) as f32) * frame_sec;
            let has_voiced_lead_in =
                voiced_anchor < vowel_anchor && inp.frame_lead_in[voiced_anchor];

            let glide_sec = if (target_midi - start_midi).abs() > 0.05 {
                if is_melisma {
                    MELISMA_SLUR_GLIDE_SEC.min(voiced_dur_sec * MELISMA_SLUR_GLIDE_SHARE)
                } else if has_voiced_lead_in {
                    ((vowel_anchor - voiced_anchor) as f32) * frame_sec + VOICED_LEAD_IN_SETTLE_SEC
                } else if is_contig {
                    CONTIGUOUS_SYLLABLE_GLIDE_SEC
                        .min(voiced_dur_sec * CONTIGUOUS_SYLLABLE_GLIDE_SHARE)
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let sustain_scale = (inp.vibrato_st / 0.14).clamp(0.10, 1.0);

            for (fm, slot) in f0_hz.iter_mut().enumerate().take(fm_end).skip(fm_start) {
                if !is_voiced(fm) {
                    continue;
                }
                let voiced_sec = (fm.saturating_sub(voiced_anchor) as f32) * frame_sec;
                let vowel_sec = (fm.saturating_sub(vowel_anchor) as f32) * frame_sec;
                let base_midi = if glide_sec > 1.0e-4 && voiced_sec < glide_sec {
                    let u = (voiced_sec / glide_sec).clamp(0.0, 1.0);
                    let w = 0.5 * (1.0 - libm::cosf(core::f32::consts::PI * u));
                    start_midi + w * (target_midi - start_midi)
                } else {
                    target_midi
                };

                let micro_st = if inp.hard_robotic_step {
                    0.0
                } else if let Some(ref hp) = detrended_micro {
                    let onset_w = (1.0 - (vowel_sec / ONSET_PROSODY_DECAY_SEC)).clamp(0.0, 1.0);
                    let env_w = sustain_scale
                        * (MICRO_PROSODY_SUSTAIN_SHARE
                            + (1.0 - MICRO_PROSODY_SUSTAIN_SHARE) * onset_w);
                    hp[fm] * env_w
                } else {
                    0.0
                };

                let vib_st = if !inp.hard_robotic_step && inp.vibrato_st > 1.0e-4 {
                    let t_tot = vib_phase_sec + vowel_sec;
                    let env = ((t_tot - VIBRATO_BLOOM_DELAY_SEC).max(0.0) / VIBRATO_BLOOM_RAMP_SEC)
                        .clamp(0.0, 1.0);
                    let primary = libm::sinf(core::f32::consts::TAU * VIBRATO_RATE_HZ * t_tot);
                    let drift =
                        0.18 * libm::sinf(core::f32::consts::TAU * VIBRATO_SUB_DRIFT_HZ * t_tot);
                    (0.76 * inp.vibrato_st) * env * env * (primary + drift)
                } else {
                    0.0
                };

                let inst_midi = base_midi + micro_st + vib_st;
                let hz = 440.0 * libm::exp2f((inst_midi - 69.0) / 12.0);
                *slot = hz.clamp(inp.min_f0_hz, inp.max_f0_hz);
            }
            vib_phase_sec += (fm_end.saturating_sub(vowel_anchor) as f32) * frame_sec;
            prev_midi = Some(target_midi);
        } else {
            prev_midi = None;
            vib_phase_sec = 0.0;
        }
        fm_start = fm_end;
    }
    f0_hz
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_expressive_f0_preserves_glide_after_unvoiced_consonant_and_on_voiced_lead_in() {
        // Note 1: MIDI 60 (261.63 Hz), frames 0..20 (all vowel).
        // Note 2: MIDI 67 (392.00 Hz), frames 20..50, with frames 20..28 unvoiced `SH`!
        // Note 3: MIDI 62 (293.66 Hz), frames 50..80, with frames 50..56 voiced `N` leading in!
        let mut frame_notes = vec![60usize; 20];
        frame_notes.extend(core::iter::repeat_n(67, 30));
        frame_notes.extend(core::iter::repeat_n(62, 30));

        let mut frame_vowel = vec![true; 80];
        let mut frame_unvoiced = vec![false; 80];
        let mut frame_lead_in = vec![false; 80];
        for f in 20..28 {
            frame_vowel[f] = false;
            frame_unvoiced[f] = true;
            frame_lead_in[f] = true;
        }
        for f in 50..56 {
            frame_vowel[f] = false;
            frame_lead_in[f] = true;
        }

        let mut frame_note_id = vec![1usize; 20];
        frame_note_id.extend(core::iter::repeat_n(2, 30));
        frame_note_id.extend(core::iter::repeat_n(3, 30));
        let frame_melisma = vec![false; 80];
        let mut frame_contiguous = vec![false; 20];
        frame_contiguous.extend(core::iter::repeat_n(true, 60));
        let uv_mask = frame_unvoiced.clone();

        let f0 = synthesize_expressive_f0_contour(
            &ExpressiveF0Inputs {
                frame_notes: &frame_notes,
                frame_vowel: &frame_vowel,
                frame_unvoiced_cons: &frame_unvoiced,
                frame_voicing_policy: &[],
                frame_lead_in: &frame_lead_in,
                frame_note_id: &frame_note_id,
                frame_melisma: &frame_melisma,
                frame_contiguous: &frame_contiguous,
                uv_mask: &uv_mask,
                vibrato_st: 0.0,
                hard_robotic_step: false,
                min_f0_hz: 50.0,
                max_f0_hz: 2_200.0,
            },
            None,
        );

        // Unvoiced frames 20..28 are 0 Hz, and frame 30 (2 frames into vowel) MUST still be gliding
        // between C4 (261.6 Hz) and G4 (392.0 Hz) rather than snapping immediately to 392 Hz!
        assert_eq!(f0[24], 0.0);
        assert!(
            f0[30] > 280.0 && f0[30] < 375.0,
            "vowel onset after unvoiced consonant must retain portamento glide, got {} Hz",
            f0[30]
        );
        assert!((f0[42] - 392.0).abs() < 0.5);

        // Pre-beat voiced consonant frames 50..56 must glide smoothly down from G4 (392 Hz)
        // toward D4 (293.66 Hz) rather than jumping to 293.66 Hz 6 frames before the beat!
        assert!(
            f0[52] > 325.0 && f0[52] < 388.0,
            "pre-beat voiced consonant must glide from previous pitch, got {} Hz",
            f0[52]
        );
        assert!((f0[70] - 293.66).abs() < 0.5);
    }

    #[test]
    fn test_reflow_norm_denorm_roundtrip_is_exact() {
        for midi in [48.0_f32, 60.0, 65.0, 72.0] {
            let y = midi_to_reflow_norm(midi);
            let recovered = y.mul_add(REFLOW_SEMITONES_PER_UNIT, REFLOW_CENTER_MIDI);
            assert!(
                (recovered - midi).abs() < 1.0e-3,
                "expected exact norm/denorm roundtrip for MIDI {midi}, got {recovered}"
            );
        }
    }

    #[test]
    fn test_melisma_vibrato_phase_is_continuous_after_voiced_onset_consonant() {
        // Note 1: MIDI 64, frames 0..60 with frames 0..10 voiced onset consonant `N` and 10..60 vowel.
        // Note 2: `_` melisma on same MIDI 64, frames 60..110 (all vowel) — vibrato phase must not jump!
        let n = 110usize;
        let frame_notes = vec![64usize; n];
        let mut frame_vowel = vec![true; n];
        let mut frame_lead_in = vec![false; n];
        for f in 0..10 {
            frame_vowel[f] = false;
            frame_lead_in[f] = true;
        }
        let frame_unvoiced = vec![false; n];
        let mut frame_note_id = vec![1usize; 60];
        frame_note_id.extend(core::iter::repeat_n(2, 50));
        let mut frame_melisma = vec![false; 60];
        frame_melisma.extend(core::iter::repeat_n(true, 50));
        let mut frame_contiguous = vec![false; 60];
        frame_contiguous.extend(core::iter::repeat_n(true, 50));
        let uv_mask = vec![false; n];

        let f0 = synthesize_expressive_f0_contour(
            &ExpressiveF0Inputs {
                frame_notes: &frame_notes,
                frame_vowel: &frame_vowel,
                frame_unvoiced_cons: &frame_unvoiced,
                frame_voicing_policy: &[],
                frame_lead_in: &frame_lead_in,
                frame_note_id: &frame_note_id,
                frame_melisma: &frame_melisma,
                frame_contiguous: &frame_contiguous,
                uv_mask: &uv_mask,
                vibrato_st: 0.35,
                hard_robotic_step: false,
                min_f0_hz: 50.0,
                max_f0_hz: 2_200.0,
            },
            None,
        );

        let boundary_jump = (f0[60] - f0[59]).abs();
        let interior_step = (f0[59] - f0[58]).abs();
        assert!(
            boundary_jump < interior_step * 2.2 + 0.35,
            "melisma boundary vibrato jump too large: f0[58..=61]={:?}",
            &f0[58..=61]
        );
    }

    #[test]
    fn test_contiguous_and_post_rest_jh_voicing_plus_voiced_sonorant_codas() {
        // Note 1 (0..17): 7f `D` stop onset + 10f vowel (`uv_mask=true`) -> `D` follows `UvPredictor` (`0.0`).
        // Note 2 (17..31): 4f short `JH` + 10f vowel (`uv_mask=true`) -> ALL 4f voiced!
        // Note 3 (31..48): 7f `JH` (`su -> jan`) + 10f vowel -> `f0[31] == 0.0`, `f0[32..38] > 0`!
        // Note 4 (48..73): 9f `JH` + 10f vowel + 6f coda `N` (`uv_mask=true`)
        //                  -> `f0[48..50] == 0.0`, `f0[50..57] > 0`, and coda `N` defers to `UvPredictor`!
        const N: usize = 73;
        let frame_notes = [60usize; N];
        let mut frame_vowel = [true; N];
        let mut policy = [FrameVoicingPolicy::NeuralDefault; N];
        let mut note_id = Vec::with_capacity(N);
        note_id.extend(core::iter::repeat_n(1usize, 17));
        note_id.extend(core::iter::repeat_n(2, 14));
        note_id.extend(core::iter::repeat_n(3, 17));
        note_id.extend(core::iter::repeat_n(4, 25));
        for i in 0..7 {
            frame_vowel[i] = false;
            policy[i] = phoneme_frame_voicing_policy(PhonemeVoicingClass::Default, i, 7);
        }
        for i in 0..4 {
            frame_vowel[17 + i] = false;
            policy[17 + i] = phoneme_frame_voicing_policy(PhonemeVoicingClass::JhOnset, i, 4);
        }
        for i in 0..7 {
            frame_vowel[31 + i] = false;
            policy[31 + i] = phoneme_frame_voicing_policy(PhonemeVoicingClass::JhOnset, i, 7);
        }
        for i in 0..9 {
            frame_vowel[48 + i] = false;
            policy[48 + i] = phoneme_frame_voicing_policy(PhonemeVoicingClass::JhOnset, i, 9);
        }
        for i in 0..6 {
            frame_vowel[67 + i] = false;
            policy[67 + i] = phoneme_frame_voicing_policy(PhonemeVoicingClass::Default, i, 6);
        }
        let uv_mask = [true; N];
        let all_false = [false; N];

        let f0 = synthesize_expressive_f0_contour(
            &ExpressiveF0Inputs {
                frame_notes: &frame_notes,
                frame_vowel: &frame_vowel,
                frame_unvoiced_cons: &all_false,
                frame_voicing_policy: &policy,
                frame_lead_in: &all_false,
                frame_note_id: &note_id,
                frame_melisma: &all_false,
                frame_contiguous: &all_false,
                uv_mask: &uv_mask,
                vibrato_st: 0.0,
                hard_robotic_step: false,
                min_f0_hz: 50.0,
                max_f0_hz: 2_200.0,
            },
            None,
        );

        assert!(f0[0..7].iter().all(|&hz| hz == 0.0));
        assert!(f0[7..17].iter().all(|&hz| hz > 250.0));
        assert!(f0[17..31].iter().all(|&hz| hz > 250.0));
        assert_eq!(f0[31], 0.0);
        assert!(f0[32..48].iter().all(|&hz| hz > 250.0));
        assert_eq!(f0[48], 0.0);
        assert_eq!(f0[49], 0.0);
        assert!(f0[50..67].iter().all(|&hz| hz > 250.0));
        assert!(f0[67..73].iter().all(|&hz| hz == 0.0));
    }
}
