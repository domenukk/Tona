//! Pure-Rust `TechSinger` Stage-1 (`RelTransformerEncoder`, `NoteEncoder`, `DurationPredictor`,
//! `TechEncoder`, `UvPredictor`, and `ConvBlocks`) and Stage-2 (`RFPostnet` Rectified Flow
//! mel decoder) acoustic engine.

use alloc::{format, string::String, vec, vec::Vec};

use fast_rands::StdRand;
use hashbrown::HashMap;

pub use super::duration_plan::{CONTEXT_PAD_FRAMES, SUBPHRASE_PREROLL_FRAMES};
use super::{
    duration_plan::{PhoneClassifyContext, PhonemeRole, plan_snapped_phoneme_frames},
    ops::{
        Conv1dLayer, LinearLayer, SvsTensorView, dot_simd, gelu_approx, layer_norm_tc, mish_exact,
        sample_standard_normal, sinusoidal_step_embedding, wavenet_gated_act_tc,
    },
    phonemizer::{
        NOTE_TYPE_REST, PhoneVocabulary, SILENCE_PHONE, SyllablePhonemes,
        is_unvoiced_consonant_phone, is_vowel_phone,
    },
    reflow_f0::{
        ExpressiveF0Inputs, PhonemeVoicingClass, ReflowF0Predictor, phoneme_frame_voicing_policy,
        synthesize_expressive_f0_contour,
    },
    vocoder_nsf::{SVS_HOP_SAMPLES, SVS_VOCODER_SR_HZ},
};

/// Number of mel spectrogram bins (`80`).
pub const SVS_MEL_BINS: usize = 80;
/// Hidden feature width across encoder and decoder (`256`).
const HIDDEN_DIM: usize = 256;
/// `sqrt(256.0)` embedding scale factor.
const EMBED_SCALE_SQRT256: f32 = 16.0;
/// Number of attention heads in `RelTransformerEncoder` (`2`, head dim `128`).
const ATTN_HEADS: usize = 2;
/// Per-head dimension (`128`).
const HEAD_DIM: usize = 128;
/// Relative attention window radius (`4` -> `9` relative positions `-4..=4`).
const REL_WINDOW_RADIUS: isize = 4;
/// `LayerNorm` epsilon in `RelTransformerEncoder` (`1e-4`).
const ENCODER_LN_EPS: f32 = 1.0e-4;
/// `LayerNorm` epsilon in `DurationPredictor`, `UvPredictor`, and `ConvBlocks` (`1e-5`).
const DECODER_LN_EPS: f32 = 1.0e-5;
/// Number of residual `WaveNet` layers in `RFPostnet` (`20`).
const POSTFLOW_LAYERS: usize = 20;
/// Number of explicit 2nd-order Midpoint RK2 steps in `RFPostnet` (`10` steps = `20` NFE at exact
/// integer timesteps `0, 50, 100, ..., 950`).
const POSTFLOW_MIDPOINT_STEPS: usize = 10;
/// Normalized spectrogram clamp bound before `denorm_spec` matching `HifiGAN_NSF` training bounds.
const POSTFLOW_SPEC_NORM_CLAMP: f32 = 1.0;
/// Shortest note duration (`280 ms`) that activates the `TechEncoder` sustained-vibrato embedding.
const MIN_VIBRATO_TECH_NOTE_SEC: f32 = 0.28;
/// Number of vocal technique embeddings averaged in `TechEncoder` (`9`).
const NUM_TECHNIQUES: usize = 9;
/// Minimum/maximum mel-F0 quantization frequencies matching `f0_to_coarse` (`50..900 Hz`).
const COARSE_F0_MIN_HZ: f32 = 50.0;
const COARSE_F0_MAX_HZ: f32 = 900.0;
/// Maximum continuous vocoder F0 (`2,200 Hz`, `C#7`) supporting operatic soprano range cleanly.
const MAX_SVS_VOCODER_F0_HZ: f32 = 2_200.0;
const MEL_SCALE_COEFF: f32 = 1_127.0;
const MEL_SCALE_REF_HZ: f32 = 700.0;
/// Female head-voice register pivot (`G4 = 67.0`) blending warm head-mix smoothly across `Ab4–E5`
/// without `3 kHz` chest-belt pinch on high chorus lines.
const FEMALE_REGISTER_PIVOT_MIDI: f32 = 67.0;
const TENOR_REGISTER_PIVOT_MIDI: f32 = 66.0;
const BARITONE_REGISTER_PIVOT_MIDI: f32 = 63.0;

/// Empirically blind-profiled studio speaker IDs inside `s1.spk_id_proj.weight` (`GTSinger`/`TechSinger`).
/// Row `36` (`EN-Alto-2`) is the cleanest female studio lead across both alto (`#nova`) and
/// head-voice soprano (`#shimmer`, `falsetto = 0.22`); row `35` (`EN-Alto-1`) pairs with row `36`
/// for `#choir`; row `39` is the cleanest bright male tenor (`#echo`, `#robot`); row `37`
/// (`EN-Tenor-1`) is the warm deep male baritone-bass (`#fable`, `#onyx`).
pub const SPK_EN_SOPRANO_1: usize = 35;
pub const SPK_EN_ALTO_2: usize = 36;
pub const SPK_EN_BARITONE_1: usize = 37;
pub const SPK_EN_TENOR_1: usize = 39;

/// Vocal technique conditioning weights (`[0.0, 1.0]` continuous interpolation between off/on embeddings).
#[derive(Debug, Clone, Copy)]
pub struct TechniqueConditioning {
    pub spk_id: usize,
    pub mix: f32,
    pub falsetto: f32,
    pub breathy: f32,
    pub strong: f32,
    pub vibrato: f32,
    pub vibrato_depth_st: f32,
    pub hard_robotic_step: bool,
}

struct PostflowScratch {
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

impl PostflowScratch {
    fn new(t_len: usize) -> Self {
        Self {
            x: Vec::with_capacity(t_len * HIDDEN_DIM),
            skip_sum: vec![0.0_f32; t_len * HIDDEN_DIM],
            y_in: vec![0.0_f32; t_len * HIDDEN_DIM],
            act: vec![0.0_f32; t_len * HIDDEN_DIM],
            dil_out: Vec::with_capacity(t_len * 2 * HIDDEN_DIM),
            out_p: Vec::with_capacity(t_len * 2 * HIDDEN_DIM),
            sk_h: Vec::with_capacity(t_len * HIDDEN_DIM),
            t_h: vec![0.0_f32; 4 * HIDDEN_DIM],
            t_emb: vec![0.0_f32; HIDDEN_DIM],
            d_step: vec![0.0_f32; HIDDEN_DIM],
        }
    }
}

/// Note score item passed into [`TechSingerAcousticModel::infer_mel_and_f0`].
#[derive(Debug, Clone)]
pub struct ScoreNoteSpec {
    pub phonemes: SyllablePhonemes,
    pub midi_note: u8,
    pub raw_midi: u8,
    pub duration_sec: f32,
    pub velocity: f32,
    pub is_legato_from_prev: bool,
    pub is_contiguous_from_prev: bool,
}

#[derive(Debug, Clone)]
struct RelAttnBlock {
    norm1_gamma: Vec<f32>,
    norm1_beta: Vec<f32>,
    conv_q: Conv1dLayer,
    conv_k: Conv1dLayer,
    conv_v: Conv1dLayer,
    emb_rel_k: Vec<f32>,
    emb_rel_v: Vec<f32>,
    conv_o: Conv1dLayer,
    norm2_gamma: Vec<f32>,
    norm2_beta: Vec<f32>,
    ffn_conv1: Conv1dLayer,
    ffn_conv2: Conv1dLayer,
}

#[derive(Debug, Clone)]
struct DecoderSubBlock {
    ln_w: Vec<f32>,
    ln_b: Vec<f32>,
    conv1: Conv1dLayer,
    conv2: Conv1dLayer,
}

#[derive(Debug, Clone)]
struct PostflowResidualLayer {
    dilation: usize,
    diffusion_proj: LinearLayer,
    dilated_conv: Conv1dLayer,
    cond_proj: Conv1dLayer,
    output_proj: Conv1dLayer,
}

/// Pre-loaded, pre-transposed `TechSinger` Stage-1 + Stage-2 neural acoustic model.
#[derive(Debug, Clone)]
pub struct TechSingerAcousticModel {
    phone_emb: Vec<f32>,
    pre_convs: [(Conv1dLayer, Vec<f32>, Vec<f32>); 3],
    pre_proj: Conv1dLayer,
    attn_blocks: [RelAttnBlock; 4],
    enc_last_gamma: Vec<f32>,
    enc_last_beta: Vec<f32>,
    note_emb: Vec<f32>,
    note_type_emb: Vec<f32>,
    dur_ln_w: Vec<f32>,
    dur_ln_b: Vec<f32>,
    spk_emb_table: Vec<f32>,
    dur_convs: [(Conv1dLayer, Vec<f32>, Vec<f32>); 2],
    dur_linear_w: Vec<f32>,
    dur_linear_b: f32,
    tech_embeddings: [[Vec<f32>; 3]; NUM_TECHNIQUES],
    uv_convs: [(Conv1dLayer, Vec<f32>, Vec<f32>); 5],
    uv_linear_w0: Vec<f32>,
    uv_linear_b0: f32,
    reflow_f0: ReflowF0Predictor,
    pitch_embed: Vec<f32>,
    dec_blocks: [DecoderSubBlock; 8],
    dec_last_w: Vec<f32>,
    dec_last_b: Vec<f32>,
    dec_post_net1: Conv1dLayer,
    mel_out: LinearLayer,
    s2_ln_proj: LinearLayer,
    pf_in_proj: Conv1dLayer,
    pf_mlp0: LinearLayer,
    pf_mlp2: LinearLayer,
    pf_layers: Vec<PostflowResidualLayer>,
    pf_skip_proj: Conv1dLayer,
    pf_out_proj: Conv1dLayer,
    spec_min: Vec<f32>,
    spec_max: Vec<f32>,
}

impl TechSingerAcousticModel {
    /// Loads and pre-transposes all Stage-1 and Stage-2 `TechSinger` tensors directly from zero-copy views.
    #[must_use]
    pub fn load(tensors: &HashMap<String, SvsTensorView<'_>>) -> Option<Self> {
        let conv = |w_key: &str, b_key: &str| -> Option<Conv1dLayer> {
            Conv1dLayer::from_tensors(tensors.get(w_key)?, Some(tensors.get(b_key)?))
        };
        let lin = |w_key: &str, b_key: &str| -> Option<LinearLayer> {
            LinearLayer::from_tensors(tensors.get(w_key)?, tensors.get(b_key)?)
        };
        let vec_t = |key: &str| -> Option<Vec<f32>> { Some(tensors.get(key)?.to_vec()) };

        let load_pre = |i: usize| -> Option<(Conv1dLayer, Vec<f32>, Vec<f32>)> {
            Some((
                conv(
                    &format!("s1.encoder.pre.conv_layers.{i}.weight"),
                    &format!("s1.encoder.pre.conv_layers.{i}.bias"),
                )?,
                vec_t(&format!("s1.encoder.pre.norm_layers.{i}.gamma"))?,
                vec_t(&format!("s1.encoder.pre.norm_layers.{i}.beta"))?,
            ))
        };
        let pre_convs = [load_pre(0)?, load_pre(1)?, load_pre(2)?];
        let pre_proj = conv("s1.encoder.pre.proj.weight", "s1.encoder.pre.proj.bias")?;

        let load_attn = |i: usize| -> Option<RelAttnBlock> {
            let ap = format!("s1.encoder.encoder.attn_layers.{i}");
            let fp = format!("s1.encoder.encoder.ffn_layers.{i}");
            Some(RelAttnBlock {
                norm1_gamma: vec_t(&format!("s1.encoder.encoder.norm_layers_1.{i}.gamma"))?,
                norm1_beta: vec_t(&format!("s1.encoder.encoder.norm_layers_1.{i}.beta"))?,
                conv_q: conv(&format!("{ap}.conv_q.weight"), &format!("{ap}.conv_q.bias"))?,
                conv_k: conv(&format!("{ap}.conv_k.weight"), &format!("{ap}.conv_k.bias"))?,
                conv_v: conv(&format!("{ap}.conv_v.weight"), &format!("{ap}.conv_v.bias"))?,
                emb_rel_k: vec_t(&format!("{ap}.emb_rel_k"))?,
                emb_rel_v: vec_t(&format!("{ap}.emb_rel_v"))?,
                conv_o: conv(&format!("{ap}.conv_o.weight"), &format!("{ap}.conv_o.bias"))?,
                norm2_gamma: vec_t(&format!("s1.encoder.encoder.norm_layers_2.{i}.gamma"))?,
                norm2_beta: vec_t(&format!("s1.encoder.encoder.norm_layers_2.{i}.beta"))?,
                ffn_conv1: conv(&format!("{fp}.conv_1.weight"), &format!("{fp}.conv_1.bias"))?,
                ffn_conv2: conv(&format!("{fp}.conv_2.weight"), &format!("{fp}.conv_2.bias"))?,
            })
        };
        let attn_blocks = [load_attn(0)?, load_attn(1)?, load_attn(2)?, load_attn(3)?];

        let load_dur = |i: usize| -> Option<(Conv1dLayer, Vec<f32>, Vec<f32>)> {
            Some((
                conv(
                    &format!("s1.dur_predictor.conv.{i}.0.weight"),
                    &format!("s1.dur_predictor.conv.{i}.0.bias"),
                )?,
                vec_t(&format!("s1.dur_predictor.conv.{i}.2.weight"))?,
                vec_t(&format!("s1.dur_predictor.conv.{i}.2.bias"))?,
            ))
        };
        let dur_convs = [load_dur(0)?, load_dur(1)?];

        let tech_names = [
            "mix",
            "falsetto",
            "breathy",
            "bubble",
            "strong",
            "weak",
            "pharyngeal",
            "vibrato",
            "glissando",
        ];
        let mut tech_vec = Vec::with_capacity(NUM_TECHNIQUES);
        for tn in tech_names {
            let raw = tensors.get(&format!("s1.tech_encoder.{tn}_emb.weight"))?;
            tech_vec.push([
                raw.slice_to_vec(0, HIDDEN_DIM)?,
                raw.slice_to_vec(HIDDEN_DIM, 2 * HIDDEN_DIM)?,
                raw.slice_to_vec(2 * HIDDEN_DIM, 3 * HIDDEN_DIM)?,
            ]);
        }
        let tech_embeddings: [[Vec<f32>; 3]; NUM_TECHNIQUES] = match tech_vec.try_into() {
            Ok(arr) => arr,
            Err(rem) => {
                crate::logging::debug!("Unexpected tech_embeddings count: {}", rem.len());
                return None;
            }
        };

        let load_uv = |i: usize| -> Option<(Conv1dLayer, Vec<f32>, Vec<f32>)> {
            Some((
                conv(
                    &format!("s1.uv_predictor.conv.{i}.0.weight"),
                    &format!("s1.uv_predictor.conv.{i}.0.bias"),
                )?,
                vec_t(&format!("s1.uv_predictor.conv.{i}.2.weight"))?,
                vec_t(&format!("s1.uv_predictor.conv.{i}.2.bias"))?,
            ))
        };
        let uv_convs = [
            load_uv(0)?,
            load_uv(1)?,
            load_uv(2)?,
            load_uv(3)?,
            load_uv(4)?,
        ];
        let uv_lin_w = tensors.get("s1.uv_predictor.linear.weight")?;
        let uv_lin_b = tensors.get("s1.uv_predictor.linear.bias")?;
        let uv_linear_w0 = uv_lin_w.slice_to_vec(0, 128)?;
        if uv_lin_b.is_empty() {
            return None;
        }
        let uv_linear_b0 = uv_lin_b.read_f32(0);

        let mut dec_vec = Vec::with_capacity(8);
        for b_i in 0..4 {
            for sub_i in 0..2 {
                let bp = format!("s1.decoder.res_blocks.{b_i}.blocks.{sub_i}");
                dec_vec.push(DecoderSubBlock {
                    ln_w: vec_t(&format!("{bp}.0.weight"))?,
                    ln_b: vec_t(&format!("{bp}.0.bias"))?,
                    conv1: conv(&format!("{bp}.1.weight"), &format!("{bp}.1.bias"))?,
                    conv2: conv(&format!("{bp}.4.weight"), &format!("{bp}.4.bias"))?,
                });
            }
        }
        let dec_blocks: [DecoderSubBlock; 8] = match dec_vec.try_into() {
            Ok(arr) => arr,
            Err(rem) => {
                crate::logging::debug!("Unexpected dec_blocks count: {}", rem.len());
                return None;
            }
        };

        let mut pf_layers = Vec::with_capacity(POSTFLOW_LAYERS);
        for i in 0..POSTFLOW_LAYERS {
            let lp = format!("s2.postflow.denoise_fn.residual_layers.{i}");
            pf_layers.push(PostflowResidualLayer {
                dilation: 1usize << (i % 4),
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

        let dur_b_view = tensors.get("s1.dur_predictor.linear.0.bias")?;
        if dur_b_view.is_empty() {
            return None;
        }
        let model = Self {
            phone_emb: vec_t("s1.encoder.emb.weight")?,
            pre_convs,
            pre_proj,
            attn_blocks,
            enc_last_gamma: vec_t("s1.encoder.encoder.last_ln.gamma")?,
            enc_last_beta: vec_t("s1.encoder.encoder.last_ln.beta")?,
            note_emb: vec_t("s1.note_encoder.emb.weight")?,
            note_type_emb: vec_t("s1.note_encoder.type_emb.weight")?,
            dur_ln_w: vec_t("s1.note_encoder.dur_ln.weight")?,
            dur_ln_b: vec_t("s1.note_encoder.dur_ln.bias")?,
            spk_emb_table: vec_t("s1.spk_id_proj.weight")?,
            dur_convs,
            dur_linear_w: vec_t("s1.dur_predictor.linear.0.weight")?,
            dur_linear_b: dur_b_view.read_f32(0),
            tech_embeddings,
            uv_convs,
            uv_linear_w0,
            uv_linear_b0,
            reflow_f0: ReflowF0Predictor::load(tensors)?,
            pitch_embed: vec_t("s1.pitch_embed.weight")?,
            dec_blocks,
            dec_last_w: vec_t("s1.decoder.last_norm.weight")?,
            dec_last_b: vec_t("s1.decoder.last_norm.bias")?,
            dec_post_net1: conv("s1.decoder.post_net1.weight", "s1.decoder.post_net1.bias")?,
            mel_out: lin("s1.mel_out.weight", "s1.mel_out.bias")?,
            s2_ln_proj: lin("s2.ln_proj.weight", "s2.ln_proj.bias")?,
            pf_in_proj: conv(
                "s2.postflow.denoise_fn.input_projection.weight",
                "s2.postflow.denoise_fn.input_projection.bias",
            )?,
            pf_mlp0: lin(
                "s2.postflow.denoise_fn.mlp.0.weight",
                "s2.postflow.denoise_fn.mlp.0.bias",
            )?,
            pf_mlp2: lin(
                "s2.postflow.denoise_fn.mlp.2.weight",
                "s2.postflow.denoise_fn.mlp.2.bias",
            )?,
            pf_layers,
            pf_skip_proj: conv(
                "s2.postflow.denoise_fn.skip_projection.weight",
                "s2.postflow.denoise_fn.skip_projection.bias",
            )?,
            pf_out_proj: conv(
                "s2.postflow.denoise_fn.output_projection.weight",
                "s2.postflow.denoise_fn.output_projection.bias",
            )?,
            spec_min: vec_t("s2.postflow.spec_min")?,
            spec_max: vec_t("s2.postflow.spec_max")?,
        };
        model.validate_shapes().then_some(model)
    }

    fn validate_shapes(&self) -> bool {
        const UV_DIM: usize = 128;
        const REL_EMB_MIN_LEN: usize = (2 * REL_WINDOW_RADIUS as usize + 1) * HEAD_DIM;
        let is_emb = |v: &[f32]| v.len() >= HIDDEN_DIM && v.len().is_multiple_of(HIDDEN_DIM);
        let is_conv = |c: &Conv1dLayer, ci: usize, co: usize, k: usize| {
            c.c_in == ci && c.c_out == co && c.k_size == k
        };
        let is_lin = |l: &LinearLayer, i: usize, o: usize| l.in_dim == i && l.out_dim == o;

        is_emb(&self.phone_emb)
            && is_emb(&self.note_emb)
            && is_emb(&self.note_type_emb)
            && is_emb(&self.spk_emb_table)
            && is_emb(&self.pitch_embed)
            && self.enc_last_gamma.len() == HIDDEN_DIM
            && self.enc_last_beta.len() == HIDDEN_DIM
            && self.dur_ln_w.len() == HIDDEN_DIM
            && self.dur_ln_b.len() == HIDDEN_DIM
            && self.dur_linear_w.len() == HIDDEN_DIM
            && self.dec_last_w.len() == HIDDEN_DIM
            && self.dec_last_b.len() == HIDDEN_DIM
            && self.spec_min.len() == SVS_MEL_BINS
            && self.spec_max.len() == SVS_MEL_BINS
            && self.pre_convs.iter().all(|(c, g, b)| {
                is_conv(c, HIDDEN_DIM, HIDDEN_DIM, 5)
                    && g.len() == HIDDEN_DIM
                    && b.len() == HIDDEN_DIM
            })
            && is_conv(&self.pre_proj, HIDDEN_DIM, HIDDEN_DIM, 1)
            && self.attn_blocks.iter().all(|a| {
                a.norm1_gamma.len() == HIDDEN_DIM
                    && a.norm1_beta.len() == HIDDEN_DIM
                    && a.norm2_gamma.len() == HIDDEN_DIM
                    && a.norm2_beta.len() == HIDDEN_DIM
                    && is_conv(&a.conv_q, HIDDEN_DIM, HIDDEN_DIM, 1)
                    && is_conv(&a.conv_k, HIDDEN_DIM, HIDDEN_DIM, 1)
                    && is_conv(&a.conv_v, HIDDEN_DIM, HIDDEN_DIM, 1)
                    && is_conv(&a.conv_o, HIDDEN_DIM, HIDDEN_DIM, 1)
                    && a.emb_rel_k.len() >= REL_EMB_MIN_LEN
                    && a.emb_rel_v.len() >= REL_EMB_MIN_LEN
                    && a.ffn_conv1.c_in == HIDDEN_DIM
                    && a.ffn_conv1.k_size == 9
                    && is_conv(&a.ffn_conv2, a.ffn_conv1.c_out, HIDDEN_DIM, 1)
            })
            && self.dur_convs.iter().all(|(c, w, b)| {
                is_conv(c, HIDDEN_DIM, HIDDEN_DIM, 3)
                    && w.len() == HIDDEN_DIM
                    && b.len() == HIDDEN_DIM
            })
            && self.uv_convs.iter().enumerate().all(|(i, (c, w, b))| {
                let ci = if i == 0 { HIDDEN_DIM } else { UV_DIM };
                is_conv(c, ci, UV_DIM, 5) && w.len() == UV_DIM && b.len() == UV_DIM
            })
            && self.dec_blocks.iter().all(|d| {
                d.ln_w.len() == HIDDEN_DIM
                    && d.ln_b.len() == HIDDEN_DIM
                    && d.conv1.c_in == HIDDEN_DIM
                    && d.conv1.k_size == 5
                    && is_conv(&d.conv2, d.conv1.c_out, HIDDEN_DIM, 1)
            })
            && is_conv(&self.dec_post_net1, HIDDEN_DIM, HIDDEN_DIM, 3)
            && is_lin(&self.mel_out, HIDDEN_DIM, SVS_MEL_BINS)
            && is_lin(&self.s2_ln_proj, SVS_MEL_BINS + HIDDEN_DIM, HIDDEN_DIM)
            && is_conv(&self.pf_in_proj, SVS_MEL_BINS, HIDDEN_DIM, 1)
            && is_lin(&self.pf_mlp0, HIDDEN_DIM, 4 * HIDDEN_DIM)
            && is_lin(&self.pf_mlp2, 4 * HIDDEN_DIM, HIDDEN_DIM)
            && self.pf_layers.iter().all(|l| {
                is_lin(&l.diffusion_proj, HIDDEN_DIM, HIDDEN_DIM)
                    && is_conv(&l.dilated_conv, HIDDEN_DIM, 2 * HIDDEN_DIM, 3)
                    && is_conv(&l.cond_proj, HIDDEN_DIM, 2 * HIDDEN_DIM, 1)
                    && is_conv(&l.output_proj, HIDDEN_DIM, 2 * HIDDEN_DIM, 1)
            })
            && is_conv(&self.pf_skip_proj, HIDDEN_DIM, HIDDEN_DIM, 1)
            && is_conv(&self.pf_out_proj, HIDDEN_DIM, SVS_MEL_BINS, 1)
    }

    /// Runs full phoneme-and-note acoustic inference, returning `(mel_tc [t_mel, 80], f0_hz [t_mel], frame_raw_midi [t_mel], t_mel)`
    /// including `CONTEXT_PAD_FRAMES` leading and trailing `<SP>` context frames.
    #[must_use]
    pub fn infer_mel_and_f0(
        &self,
        score: &[ScoreNoteSpec],
        vocab: &PhoneVocabulary,
        tech: &TechniqueConditioning,
        lead_in_frames: usize,
        rng: &mut StdRand,
    ) -> (Vec<f32>, Vec<f32>, Vec<u8>, usize) {
        let sp_id = vocab.id_of(SILENCE_PHONE);
        let pad_sec = (CONTEXT_PAD_FRAMES * SVS_HOP_SAMPLES) as f32 / SVS_VOCODER_SR_HZ;

        let mut ph_ids = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_roles = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_unvoiced_cons = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_voicing_class = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_notes = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_raw_midi = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_durs = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_ntypes = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_legato = Vec::with_capacity(score.len() * 3 + 2);
        let mut ph_contiguous = Vec::with_capacity(score.len() * 3 + 2);
        let mut groups: Vec<(usize, usize, f32, bool)> = Vec::with_capacity(score.len() + 2);

        // Leading `<SP>` context pad
        ph_ids.push(sp_id);
        ph_roles.push(PhonemeRole::OtherConsonant);
        ph_unvoiced_cons.push(true);
        ph_voicing_class.push(PhonemeVoicingClass::Default);
        ph_notes.push(0usize);
        ph_raw_midi.push(0u8);
        ph_durs.push(pad_sec);
        ph_ntypes.push(NOTE_TYPE_REST);
        ph_legato.push(false);
        ph_contiguous.push(false);
        groups.push((0, 1, pad_sec, true));

        for item in score {
            let g0 = ph_ids.len();
            let phones = &item.phonemes.phones;
            let first_v = phones.iter().position(|&p| is_vowel_phone(p));
            for (p_pos, &ph) in phones.iter().enumerate() {
                let is_v = is_vowel_phone(ph);
                ph_ids.push(vocab.id_of(ph));
                ph_roles.push(PhonemeRole::classify(
                    ph,
                    PhoneClassifyContext {
                        p_pos,
                        first_vowel: first_v,
                        is_vowel: is_v,
                        tap_onset: item.phonemes.tap_onset,
                    },
                ));
                ph_unvoiced_cons.push(is_unvoiced_consonant_phone(ph));
                let voicing_class = if p_pos == 0 && ph == "JH" && first_v.is_some_and(|fv| fv > 0)
                {
                    PhonemeVoicingClass::JhOnset
                } else {
                    PhonemeVoicingClass::Default
                };
                ph_voicing_class.push(voicing_class);
                ph_notes.push(usize::from(item.midi_note));
                ph_raw_midi.push(item.raw_midi);
                ph_durs.push(item.duration_sec);
                ph_ntypes.push(item.phonemes.note_type);
                ph_legato.push(item.is_legato_from_prev);
                ph_contiguous.push(item.is_contiguous_from_prev);
            }
            groups.push((g0, ph_ids.len(), item.duration_sec, false));
        }

        // Trailing `<SP>` context pad
        let tail_idx = ph_ids.len();
        ph_ids.push(sp_id);
        ph_roles.push(PhonemeRole::OtherConsonant);
        ph_unvoiced_cons.push(true);
        ph_voicing_class.push(PhonemeVoicingClass::Default);
        ph_notes.push(0usize);
        ph_raw_midi.push(0u8);
        ph_durs.push(pad_sec);
        ph_ntypes.push(NOTE_TYPE_REST);
        ph_legato.push(false);
        ph_contiguous.push(false);
        groups.push((tail_idx, tail_idx + 1, pad_sec, true));

        let mut x = self.encode_phonemes_and_notes(&ph_ids, &ph_notes, &ph_durs, &ph_ntypes);
        let max_spk_id = (self.spk_emb_table.len() / HIDDEN_DIM).saturating_sub(1);
        let spk_row = tech.spk_id.min(max_spk_id);
        let spk_emb = &self.spk_emb_table[spk_row * HIDDEN_DIM..(spk_row + 1) * HIDDEN_DIM];

        let (ph_counts, lead_frames) =
            self.predict_snapped_durations(&x, spk_emb, &ph_roles, &groups, lead_in_frames);
        let t_mel: usize = ph_counts.iter().sum();

        let mut dec_inp = vec![0.0_f32; t_mel * HIDDEN_DIM];
        let mut frame_notes = Vec::with_capacity(t_mel);
        let mut frame_raw_midi = Vec::with_capacity(t_mel);
        let mut frame_vowel = Vec::with_capacity(t_mel);
        let mut frame_unvoiced_cons = Vec::with_capacity(t_mel);
        let mut frame_voicing_policy = Vec::with_capacity(t_mel);
        let mut frame_lead_in = Vec::with_capacity(t_mel);
        let mut frame_note_id = Vec::with_capacity(t_mel);
        let mut frame_legato = Vec::with_capacity(t_mel);
        let mut frame_contiguous = Vec::with_capacity(t_mel);

        for (g_idx, &(g0, g1, _, is_pad)) in groups.iter().enumerate() {
            let group_lead = if is_pad { 0 } else { lead_frames[g_idx] };
            let mut emitted_in_group = 0usize;
            for t in g0..g1 {
                let src_row = &x[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM];
                let count = ph_counts[t];
                let role = ph_roles[t];
                let voicing_class = ph_voicing_class[t];
                for pf_idx in 0..count {
                    let cur = frame_notes.len();
                    dec_inp[cur * HIDDEN_DIM..(cur + 1) * HIDDEN_DIM].copy_from_slice(src_row);
                    frame_notes.push(ph_notes[t]);
                    frame_raw_midi.push(ph_raw_midi[t]);
                    frame_vowel.push(role.is_vowel());
                    frame_unvoiced_cons.push(ph_unvoiced_cons[t]);
                    frame_voicing_policy.push(phoneme_frame_voicing_policy(
                        voicing_class,
                        pf_idx,
                        count,
                    ));
                    frame_lead_in.push(emitted_in_group < group_lead);
                    frame_note_id.push(g_idx);
                    frame_legato.push(ph_legato[t]);
                    frame_contiguous.push(ph_contiguous[t]);
                    emitted_in_group += 1;
                }
            }
        }
        x.clear();

        let pad_tech = self.unconditional_technique_vector();
        let mut note_tech_sustain = Vec::with_capacity(groups.len());
        for (gi, &(.., is_pad)) in groups.iter().enumerate() {
            if is_pad || gi == 0 || gi > score.len() {
                note_tech_sustain.push(pad_tech);
            } else {
                note_tech_sustain.push(self.build_note_technique_vector(tech, &score[gi - 1]));
            }
        }

        let mut pitch_inp = vec![0.0_f32; t_mel * HIDDEN_DIM];
        for fm in 0..t_mel {
            let tv = &note_tech_sustain[frame_note_id[fm]];
            let dst = &mut pitch_inp[fm * HIDDEN_DIM..(fm + 1) * HIDDEN_DIM];
            let src = &dec_inp[fm * HIDDEN_DIM..(fm + 1) * HIDDEN_DIM];
            for c in 0..HIDDEN_DIM {
                dst[c] = src[c] + spk_emb[c] + tv[c];
            }
        }

        let uv_mask = self.predict_uv_mask(&pitch_inp, &frame_notes, t_mel);
        let neural_midi_opt =
            (!tech.hard_robotic_step && tech.vibrato_depth_st > 1.0e-4).then(|| {
                self.reflow_f0
                    .predict_midi_contour(&pitch_inp, &frame_notes, t_mel, rng)
            });
        let f0_hz = synthesize_expressive_f0_contour(
            &ExpressiveF0Inputs {
                frame_notes: &frame_notes,
                frame_vowel: &frame_vowel,
                frame_unvoiced_cons: &frame_unvoiced_cons,
                frame_voicing_policy: &frame_voicing_policy,
                frame_lead_in: &frame_lead_in,
                frame_note_id: &frame_note_id,
                frame_melisma: &frame_legato,
                frame_contiguous: &frame_contiguous,
                uv_mask: &uv_mask,
                vibrato_st: tech.vibrato_depth_st,
                hard_robotic_step: tech.hard_robotic_step,
                min_f0_hz: COARSE_F0_MIN_HZ,
                max_f0_hz: MAX_SVS_VOCODER_F0_HZ,
            },
            neural_midi_opt.as_deref(),
        );

        let max_pitch_bin = (self.pitch_embed.len() / HIDDEN_DIM).saturating_sub(1);
        let mut dec_full = vec![0.0_f32; t_mel * HIDDEN_DIM];
        for fm in 0..t_mel {
            let pc = f0_to_coarse_bin(f0_hz[fm]).min(max_pitch_bin);
            let pe = &self.pitch_embed[pc * HIDDEN_DIM..(pc + 1) * HIDDEN_DIM];
            let dst = &mut dec_full[fm * HIDDEN_DIM..(fm + 1) * HIDDEN_DIM];
            let src = &pitch_inp[fm * HIDDEN_DIM..(fm + 1) * HIDDEN_DIM];
            for c in 0..HIDDEN_DIM {
                dst[c] = src[c] + pe[c];
            }
        }

        let mel_tc = self.decode_mel_postflow(&dec_full, t_mel, rng);
        (mel_tc, f0_hz, frame_raw_midi, t_mel)
    }

    fn encode_phonemes_and_notes(
        &self,
        ph_ids: &[usize],
        ph_notes: &[usize],
        ph_durs: &[f32],
        ph_ntypes: &[usize],
    ) -> Vec<f32> {
        let t_txt = ph_ids.len();
        let max_phone_id = (self.phone_emb.len() / HIDDEN_DIM).saturating_sub(1);
        let mut x = vec![0.0_f32; t_txt * HIDDEN_DIM];
        for (t, &pid) in ph_ids.iter().enumerate() {
            let safe_pid = pid.min(max_phone_id);
            let emb = &self.phone_emb[safe_pid * HIDDEN_DIM..(safe_pid + 1) * HIDDEN_DIM];
            let row = &mut x[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM];
            for c in 0..HIDDEN_DIM {
                row[c] = emb[c] * EMBED_SCALE_SQRT256;
            }
        }
        let x_org = x.clone();
        for (conv_l, gamma, beta) in &self.pre_convs {
            x = conv_l.forward(&x, t_txt, 1, 2, 1).0;
            layer_norm_tc(&mut x, HIDDEN_DIM, gamma, beta, ENCODER_LN_EPS);
            for v in &mut x {
                *v = v.max(0.0);
            }
        }
        let proj = self.pre_proj.forward(&x, t_txt, 1, 0, 1).0;
        for ((dst, &o), &p) in x.iter_mut().zip(&x_org).zip(&proj) {
            *dst = o + p;
        }

        for blk in &self.attn_blocks {
            let mut xn = x.clone();
            layer_norm_tc(
                &mut xn,
                HIDDEN_DIM,
                &blk.norm1_gamma,
                &blk.norm1_beta,
                ENCODER_LN_EPS,
            );
            let attn = forward_rel_self_attn(&xn, t_txt, blk);
            for (dst, &a) in x.iter_mut().zip(&attn) {
                *dst += a;
            }

            let mut xn2 = x.clone();
            layer_norm_tc(
                &mut xn2,
                HIDDEN_DIM,
                &blk.norm2_gamma,
                &blk.norm2_beta,
                ENCODER_LN_EPS,
            );
            let (mut ffn, _) = blk.ffn_conv1.forward(&xn2, t_txt, 1, 4, 1);
            for v in &mut ffn {
                *v = v.max(0.0);
            }
            let (ffn2, _) = blk.ffn_conv2.forward(&ffn, t_txt, 1, 0, 1);
            for (dst, &f) in x.iter_mut().zip(&ffn2) {
                *dst += f;
            }
        }
        layer_norm_tc(
            &mut x,
            HIDDEN_DIM,
            &self.enc_last_gamma,
            &self.enc_last_beta,
            ENCODER_LN_EPS,
        );

        let max_note_id = (self.note_emb.len() / HIDDEN_DIM).saturating_sub(1);
        let max_ntype_id = (self.note_type_emb.len() / HIDDEN_DIM).saturating_sub(1);
        for t in 0..t_txt {
            let n_row = ph_notes[t].min(max_note_id);
            let t_row = ph_ntypes[t].min(max_ntype_id);
            let n_emb = &self.note_emb[n_row * HIDDEN_DIM..(n_row + 1) * HIDDEN_DIM];
            let t_emb = &self.note_type_emb[t_row * HIDDEN_DIM..(t_row + 1) * HIDDEN_DIM];
            let d_val = ph_durs[t];
            let row = &mut x[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM];
            for c in 0..HIDDEN_DIM {
                row[c] += (n_emb[c] + t_emb[c]) * EMBED_SCALE_SQRT256
                    + d_val.mul_add(self.dur_ln_w[c], self.dur_ln_b[c]);
            }
        }
        x
    }

    fn predict_snapped_durations(
        &self,
        x: &[f32],
        spk_emb: &[f32],
        ph_roles: &[PhonemeRole],
        groups: &[(usize, usize, f32, bool)],
        lead_in_frames: usize,
    ) -> (Vec<usize>, Vec<usize>) {
        let t_txt = ph_roles.len();
        let mut dx = x.to_vec();
        for row in dx.as_chunks_mut::<HIDDEN_DIM>().0 {
            for c in 0..HIDDEN_DIM {
                row[c] += spk_emb[c];
            }
        }
        for (conv_l, w, b) in &self.dur_convs {
            dx = conv_l.forward(&dx, t_txt, 1, 1, 1).0;
            for v in &mut dx {
                *v = v.max(0.0);
            }
            layer_norm_tc(&mut dx, HIDDEN_DIM, w, b, DECODER_LN_EPS);
        }
        let mut pred_f = vec![1.0_f32; t_txt];
        for (t, pf) in pred_f.iter_mut().enumerate() {
            let raw = dot_simd(
                &dx[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM],
                &self.dur_linear_w,
            ) + self.dur_linear_b;
            let sp = if raw > 20.0 {
                raw
            } else {
                libm::logf(1.0 + libm::expf(raw.clamp(-40.0, 20.0)))
            };
            *pf = (libm::expf(sp) - 1.0).max(1.0);
        }

        plan_snapped_phoneme_frames(&pred_f, ph_roles, groups, lead_in_frames)
    }

    fn unconditional_technique_vector(&self) -> [f32; HIDDEN_DIM] {
        let mut out = [0.0_f32; HIDDEN_DIM];
        let scale = EMBED_SCALE_SQRT256 / (NUM_TECHNIQUES as f32);
        for [_, _, uncond_emb] in &self.tech_embeddings {
            for c in 0..HIDDEN_DIM {
                out[c] += uncond_emb[c] * scale;
            }
        }
        out
    }

    fn interpolate_technique_vector(&self, weights: [f32; NUM_TECHNIQUES]) -> [f32; HIDDEN_DIM] {
        let mut out = [0.0_f32; HIDDEN_DIM];
        let scale = EMBED_SCALE_SQRT256 / (NUM_TECHNIQUES as f32);
        for (t_idx, [off_emb, on_emb, _]) in self.tech_embeddings.iter().enumerate() {
            let w = weights[t_idx].clamp(0.0, 1.0);
            for c in 0..HIDDEN_DIM {
                let v0 = off_emb[c];
                let v1 = on_emb[c];
                out[c] += (v0 + w * (v1 - v0)) * scale;
            }
        }
        out
    }

    fn build_note_technique_vector(
        &self,
        tech: &TechniqueConditioning,
        item: &ScoreNoteSpec,
    ) -> [f32; HIDDEN_DIM] {
        if tech.hard_robotic_step {
            return self.interpolate_technique_vector([
                tech.mix,
                tech.falsetto,
                tech.breathy,
                0.0,
                tech.strong,
                0.0,
                0.0,
                0.0,
                0.0,
            ]);
        }
        let register_pivot = match tech.spk_id {
            SPK_EN_SOPRANO_1 | SPK_EN_ALTO_2 => FEMALE_REGISTER_PIVOT_MIDI,
            SPK_EN_TENOR_1 => TENOR_REGISTER_PIVOT_MIDI,
            _ => BARITONE_REGISTER_PIVOT_MIDI,
        };
        let raw_m = f32::from(item.raw_midi);
        let head_blend = if raw_m > register_pivot {
            ((raw_m - register_pivot) * 0.075).clamp(0.0, 0.50)
        } else {
            0.0
        };
        // Keep `mix` and `falsetto` balanced so `Ab4–E5` blends warm head resonance without
        // hollowing out midrange vocal body or introducing `3 kHz` chest-belt pinch.
        let eff_falsetto = tech.falsetto.max(head_blend).clamp(0.0, 0.55);
        let eff_mix = (tech.mix * (1.0 - 0.55 * eff_falsetto)).clamp(0.0, 1.0);
        let vel_norm = if item.velocity.is_finite() {
            item.velocity.clamp(0.15, 1.0)
        } else {
            0.88
        };
        let vel_delta = vel_norm - 0.88;
        let eff_strong = (tech.strong + 0.28 * vel_delta).clamp(tech.strong * 0.25, 0.65);
        let eff_breathy = (tech.breathy - 0.16 * vel_delta).clamp(0.0, 1.0);
        let eff_vibrato = if item.duration_sec >= MIN_VIBRATO_TECH_NOTE_SEC {
            tech.vibrato.clamp(0.0, 1.0)
        } else {
            (tech.vibrato * 0.35).clamp(0.0, 1.0)
        };
        self.interpolate_technique_vector([
            eff_mix,
            eff_falsetto,
            eff_breathy,
            0.0,
            eff_strong,
            0.0,
            0.0,
            eff_vibrato,
            0.0,
        ])
    }

    fn predict_uv_mask(&self, pitch_inp: &[f32], frame_notes: &[usize], t_mel: usize) -> Vec<bool> {
        let mut uv_x = pitch_inp.to_vec();
        for (conv_l, w, b) in &self.uv_convs {
            uv_x = conv_l.forward(&uv_x, t_mel, 1, 2, 1).0;
            for v in &mut uv_x {
                *v = v.max(0.0);
            }
            layer_norm_tc(&mut uv_x, 128, w, b, DECODER_LN_EPS);
        }
        let mut uv_mask = vec![false; t_mel];
        for (fm, slot) in uv_mask.iter_mut().enumerate() {
            let u0 =
                dot_simd(&uv_x[fm * 128..(fm + 1) * 128], &self.uv_linear_w0) + self.uv_linear_b0;
            *slot = u0 > 0.0 || frame_notes[fm] == 0;
        }
        uv_mask
    }

    fn decode_stage1_to_s2_cond(&self, dec_full: &[f32], t_mel: usize) -> Vec<Vec<f32>> {
        let mut d_cur = dec_full.to_vec();
        let inv_sqrt5 = 1.0 / libm::sqrtf(5.0);
        let mut h = Vec::with_capacity(t_mel * HIDDEN_DIM);
        let mut h_mid = Vec::with_capacity(t_mel * 2 * HIDDEN_DIM);
        for blk in &self.dec_blocks {
            h.clear();
            h.extend_from_slice(&d_cur);
            layer_norm_tc(&mut h, HIDDEN_DIM, &blk.ln_w, &blk.ln_b, DECODER_LN_EPS);
            let t1 = blk.conv1.forward_into(&h, t_mel, 1, 2, 1, &mut h_mid);
            debug_assert_eq!(t1, t_mel);
            for v in &mut h_mid {
                *v = gelu_approx(*v * inv_sqrt5);
            }
            let t2 = blk
                .conv2
                .forward_accumulate_into(&h_mid, t_mel, 1, 0, 1, &mut d_cur);
            debug_assert_eq!(t2, t_mel);
        }
        layer_norm_tc(
            &mut d_cur,
            HIDDEN_DIM,
            &self.dec_last_w,
            &self.dec_last_b,
            DECODER_LN_EPS,
        );
        let t_pn = self
            .dec_post_net1
            .forward_into(&d_cur, t_mel, 1, 1, 1, &mut h);
        debug_assert_eq!(t_pn, t_mel);

        let mut g_cond = vec![0.0_f32; t_mel * HIDDEN_DIM];
        let mut cat336 = [0.0_f32; SVS_MEL_BINS + HIDDEN_DIM];
        for fm in 0..t_mel {
            self.mel_out.forward_into(
                &h[fm * HIDDEN_DIM..(fm + 1) * HIDDEN_DIM],
                &mut cat336[..SVS_MEL_BINS],
            );
            cat336[SVS_MEL_BINS..]
                .copy_from_slice(&dec_full[fm * HIDDEN_DIM..(fm + 1) * HIDDEN_DIM]);
            self.s2_ln_proj
                .forward_into(&cat336, &mut g_cond[fm * HIDDEN_DIM..(fm + 1) * HIDDEN_DIM]);
        }

        self.pf_layers
            .iter()
            .map(|l| l.cond_proj.forward(&g_cond, t_mel, 1, 0, 1).0)
            .collect()
    }

    fn decode_mel_postflow(&self, dec_full: &[f32], t_mel: usize, rng: &mut StdRand) -> Vec<f32> {
        const FLOW_TIMESTEP_SCALE: f32 = 1_000.0;
        let cond_projs = self.decode_stage1_to_s2_cond(dec_full, t_mel);

        let mel_len = t_mel * SVS_MEL_BINS;
        let mut x_mel: Vec<f32> = (0..mel_len).map(|_| sample_standard_normal(rng)).collect();
        let mut x_mid = vec![0.0_f32; mel_len];
        let dt = 1.0 / (POSTFLOW_MIDPOINT_STEPS as f32);
        let half_dt = 0.5 * dt;
        let mut scratch = PostflowScratch::new(t_mel);
        let mut v_buf = Vec::with_capacity(mel_len);

        for step in 0..POSTFLOW_MIDPOINT_STEPS {
            let t0 = (step as f32) * dt;
            self.forward_postflow_step_into(
                &x_mel,
                t_mel,
                libm::floorf(t0 * FLOW_TIMESTEP_SCALE),
                &cond_projs,
                &mut scratch,
                &mut v_buf,
            );
            for ((xm_mid, &xm), &v0) in x_mid.iter_mut().zip(&x_mel).zip(&v_buf) {
                *xm_mid = half_dt.mul_add(v0, xm);
            }
            self.forward_postflow_step_into(
                &x_mid,
                t_mel,
                libm::floorf((t0 + half_dt) * FLOW_TIMESTEP_SCALE),
                &cond_projs,
                &mut scratch,
                &mut v_buf,
            );
            for (xm, &vm) in x_mel.iter_mut().zip(&v_buf) {
                *xm = dt.mul_add(vm, *xm);
            }
        }
        for row in x_mel.as_chunks_mut::<SVS_MEL_BINS>().0 {
            for (m, val) in row.iter_mut().enumerate() {
                let clamped = val.clamp(-POSTFLOW_SPEC_NORM_CLAMP, POSTFLOW_SPEC_NORM_CLAMP);
                *val = f32::midpoint(clamped, 1.0) * (self.spec_max[m] - self.spec_min[m])
                    + self.spec_min[m];
            }
        }
        x_mel
    }

    fn forward_postflow_step_into(
        &self,
        x_spec: &[f32],
        t_len: usize,
        step_int: f32,
        cond_projs: &[Vec<f32>],
        sc: &mut PostflowScratch,
        out_vel: &mut Vec<f32>,
    ) {
        let t_in = self
            .pf_in_proj
            .forward_into(x_spec, t_len, 1, 0, 1, &mut sc.x);
        debug_assert_eq!(t_in, t_len);
        for v in &mut sc.x {
            *v = v.max(0.0);
        }
        let t_sin = sinusoidal_step_embedding(step_int, HIDDEN_DIM);
        self.pf_mlp0.forward_into(&t_sin, &mut sc.t_h);
        for v in &mut sc.t_h {
            *v = mish_exact(*v);
        }
        self.pf_mlp2.forward_into(&sc.t_h, &mut sc.t_emb);

        sc.skip_sum.fill(0.0);
        let inv_sqrt2 = core::f32::consts::FRAC_1_SQRT_2;

        for (layer, c_proj) in self.pf_layers.iter().zip(cond_projs) {
            layer.diffusion_proj.forward_into(&sc.t_emb, &mut sc.d_step);
            for t in 0..t_len {
                let xr = &sc.x[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM];
                let yr = &mut sc.y_in[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM];
                for c in 0..HIDDEN_DIM {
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
            wavenet_gated_act_tc(&sc.dil_out, c_proj, &mut sc.act, t_len, HIDDEN_DIM);
            let t_op = layer
                .output_proj
                .forward_into(&sc.act, t_len, 1, 0, 1, &mut sc.out_p);
            debug_assert_eq!(t_op, t_len);
            for t in 0..t_len {
                let op = &sc.out_p[t * 2 * HIDDEN_DIM..(t + 1) * 2 * HIDDEN_DIM];
                let xr = &mut sc.x[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM];
                let sr = &mut sc.skip_sum[t * HIDDEN_DIM..(t + 1) * HIDDEN_DIM];
                for c in 0..HIDDEN_DIM {
                    xr[c] = (xr[c] + op[c]) * inv_sqrt2;
                    sr[c] += op[HIDDEN_DIM + c];
                }
            }
        }
        let scale_sk = 1.0 / libm::sqrtf(POSTFLOW_LAYERS as f32);
        for v in &mut sc.skip_sum {
            *v *= scale_sk;
        }
        let t_sk = self
            .pf_skip_proj
            .forward_into(&sc.skip_sum, t_len, 1, 0, 1, &mut sc.sk_h);
        debug_assert_eq!(t_sk, t_len);
        for v in &mut sc.sk_h {
            *v = v.max(0.0);
        }
        let t_out = self
            .pf_out_proj
            .forward_into(&sc.sk_h, t_len, 1, 0, 1, out_vel);
        debug_assert_eq!(t_out, t_len);
    }
}

fn forward_rel_self_attn(x: &[f32], t_len: usize, blk: &RelAttnBlock) -> Vec<f32> {
    let (q, _) = blk.conv_q.forward(x, t_len, 1, 0, 1);
    let (k, _) = blk.conv_k.forward(x, t_len, 1, 0, 1);
    let (v, _) = blk.conv_v.forward(x, t_len, 1, 0, 1);
    let scale = 1.0 / libm::sqrtf(HEAD_DIM as f32);
    let mut attn_out = vec![0.0_f32; t_len * HIDDEN_DIM];
    let mut scores = vec![0.0_f32; t_len];

    for h in 0..ATTN_HEADS {
        let h_off = h * HEAD_DIM;
        for ti in 0..t_len {
            let q_i = &q[ti * HIDDEN_DIM + h_off..ti * HIDDEN_DIM + h_off + HEAD_DIM];
            let mut max_s = f32::NEG_INFINITY;
            for (tj, score_slot) in scores.iter_mut().enumerate() {
                let k_j = &k[tj * HIDDEN_DIM + h_off..tj * HIDDEN_DIM + h_off + HEAD_DIM];
                let mut s = dot_simd(q_i, k_j) * scale;
                let diff = (tj as isize) - (ti as isize);
                if (-REL_WINDOW_RADIUS..=REL_WINDOW_RADIUS).contains(&diff) {
                    let r_idx = (diff + REL_WINDOW_RADIUS) as usize;
                    let rk = &blk.emb_rel_k[r_idx * HEAD_DIM..(r_idx + 1) * HEAD_DIM];
                    s += dot_simd(q_i, rk) * scale;
                }
                *score_slot = s;
                if s > max_s {
                    max_s = s;
                }
            }
            let mut sum_e = 0.0_f32;
            for s in &mut scores {
                *s = libm::expf(*s - max_s);
                sum_e += *s;
            }
            let inv_s = 1.0 / sum_e.max(1.0e-9);
            let dst = &mut attn_out[ti * HIDDEN_DIM + h_off..ti * HIDDEN_DIM + h_off + HEAD_DIM];
            for (tj, &sc) in scores.iter().enumerate() {
                let prob = sc * inv_s;
                let v_j = &v[tj * HIDDEN_DIM + h_off..tj * HIDDEN_DIM + h_off + HEAD_DIM];
                for d in 0..HEAD_DIM {
                    dst[d] = prob.mul_add(v_j[d], dst[d]);
                }
                let diff = (tj as isize) - (ti as isize);
                if (-REL_WINDOW_RADIUS..=REL_WINDOW_RADIUS).contains(&diff) {
                    let r_idx = (diff + REL_WINDOW_RADIUS) as usize;
                    let rv = &blk.emb_rel_v[r_idx * HEAD_DIM..(r_idx + 1) * HEAD_DIM];
                    for d in 0..HEAD_DIM {
                        dst[d] = prob.mul_add(rv[d], dst[d]);
                    }
                }
            }
        }
    }
    blk.conv_o.forward(&attn_out, t_len, 1, 0, 1).0
}

#[inline]
fn f0_to_coarse_bin(f0_hz: f32) -> usize {
    if f0_hz <= 0.0 {
        return 1;
    }
    let mel_min = MEL_SCALE_COEFF * libm::logf(1.0 + COARSE_F0_MIN_HZ / MEL_SCALE_REF_HZ);
    let mel_max = MEL_SCALE_COEFF * libm::logf(1.0 + COARSE_F0_MAX_HZ / MEL_SCALE_REF_HZ);
    let f0_mel = MEL_SCALE_COEFF * libm::logf(1.0 + f0_hz / MEL_SCALE_REF_HZ);
    let bin = (f0_mel - mel_min) * 254.0 / (mel_max - mel_min) + 1.0;
    (libm::roundf(bin.clamp(1.0, 255.0)) as usize).min(255)
}
