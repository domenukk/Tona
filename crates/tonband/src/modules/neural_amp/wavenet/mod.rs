//! Full generic `WaveNet` (A1 + A2 extended, `condition_dsp`, post-stack `Head`, 8 `FiLM` hooks,
//! gated/blended activations) and zero-RT-alloc `SlimmableWavenet` (`slice_channels_uniform`).

mod slimmable;
mod spec;

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

pub use self::slimmable::SlimmableWaveNet;
use self::spec::ResolvedLayerArraySpec;
use super::{
    activations::{GatingMode, LayerActivationSpec, NamActivation, apply_layer_activation},
    architectures::NamDspModel,
    layers::{Conv1dConfig, NamConv1d, NamConv1x1, NamFilm, PlanarSlice, PlanarSliceMut},
    schema::{
        NamError, NamWeightCursor, ResolvedFilmConfig, WaveNetConfigJson, WaveNetPostHeadJson,
    },
};

#[derive(Debug, Clone)]
struct WaveNetLayer {
    bottleneck: usize,
    gating_mode: GatingMode,
    primary_act: NamActivation,
    secondary_act: NamActivation,
    conv: NamConv1d,
    input_mixin: NamConv1x1,
    layer1x1: Option<NamConv1x1>,
    head1x1: Option<NamConv1x1>,
    conv_pre_film: Option<NamFilm>,
    conv_post_film: Option<NamFilm>,
    input_mixin_pre_film: Option<NamFilm>,
    input_mixin_post_film: Option<NamFilm>,
    activation_pre_film: Option<NamFilm>,
    activation_post_film: Option<NamFilm>,
    layer1x1_post_film: Option<NamFilm>,
    head1x1_post_film: Option<NamFilm>,
}

#[derive(Debug, Clone)]
struct WaveNetLayerArray {
    channels: usize,
    head_input_size: usize,
    head_size: usize,
    rechannel: NamConv1x1,
    layers: Vec<WaveNetLayer>,
    head_rechannel: NamConv1d,
    x_buf: Vec<f32>,
    x_film_buf: Vec<f32>,
    cond_film_buf: Vec<f32>,
    z_buf: Vec<f32>,
    m_buf: Vec<f32>,
    act_buf: Vec<f32>,
    res_buf: Vec<f32>,
    h1_buf: Vec<f32>,
    head_acc: Vec<f32>,
    head_out: Vec<f32>,
    stride: usize,
}

impl WaveNetLayerArray {
    fn from_spec(
        spec: &ResolvedLayerArraySpec,
        max_block: usize,
        cursor: &mut NamWeightCursor<'_>,
        idx: usize,
    ) -> Result<Self, NamError> {
        let rechannel = NamConv1x1::from_cursor(
            spec.input_size,
            spec.channels,
            false,
            1,
            cursor,
            &format!("wavenet.array[{idx}].rechannel"),
        )?;
        let mut layers = Vec::with_capacity(spec.dilations.len());
        let mut max_bg = spec.bottleneck;

        for l in 0..spec.dilations.len() {
            let mode = spec.gating_modes[l];
            let bg = if mode.uses_double_channels() {
                spec.bottleneck * 2
            } else {
                spec.bottleneck
            };
            max_bg = max_bg.max(bg);

            let conv = NamConv1d::from_cursor(
                Conv1dConfig {
                    in_channels: spec.channels,
                    out_channels: bg,
                    kernel_size: spec.kernel_sizes[l],
                    has_bias: true,
                    dilation: spec.dilations[l],
                    groups: spec.groups_input,
                },
                max_block,
                cursor,
                &format!("wavenet.array[{idx}].layer[{l}].conv"),
            )?;
            let input_mixin = NamConv1x1::from_cursor(
                spec.condition_size,
                bg,
                false,
                spec.groups_input_mixin,
                cursor,
                &format!("wavenet.array[{idx}].layer[{l}].input_mixin"),
            )?;
            let layer1x1 = if spec.layer1x1_active {
                Some(NamConv1x1::from_cursor(
                    spec.bottleneck,
                    spec.channels,
                    true,
                    spec.layer1x1_groups,
                    cursor,
                    &format!("wavenet.array[{idx}].layer[{l}].layer1x1"),
                )?)
            } else {
                None
            };
            let head1x1 = if spec.head1x1_active {
                Some(NamConv1x1::from_cursor(
                    spec.bottleneck,
                    spec.head1x1_out_channels,
                    true,
                    spec.head1x1_groups,
                    cursor,
                    &format!("wavenet.array[{idx}].layer[{l}].head1x1"),
                )?)
            } else {
                None
            };

            let opt_film = |fc: ResolvedFilmConfig,
                            dim: usize,
                            cur: &mut NamWeightCursor<'_>,
                            name: &str|
             -> Result<Option<NamFilm>, NamError> {
                if fc.active {
                    Ok(Some(NamFilm::from_cursor(
                        spec.condition_size,
                        dim,
                        fc.shift,
                        fc.groups,
                        max_block,
                        cur,
                        name,
                    )?))
                } else {
                    Ok(None)
                }
            };

            let conv_pre_film =
                opt_film(spec.conv_pre_film, spec.channels, cursor, "conv_pre_film")?;
            let conv_post_film = opt_film(spec.conv_post_film, bg, cursor, "conv_post_film")?;
            let input_mixin_pre_film = opt_film(
                spec.input_mixin_pre_film,
                spec.condition_size,
                cursor,
                "input_mixin_pre_film",
            )?;
            let input_mixin_post_film = opt_film(
                spec.input_mixin_post_film,
                bg,
                cursor,
                "input_mixin_post_film",
            )?;
            let activation_pre_film =
                opt_film(spec.activation_pre_film, bg, cursor, "activation_pre_film")?;
            let activation_post_film = opt_film(
                spec.activation_post_film,
                spec.bottleneck,
                cursor,
                "activation_post_film",
            )?;
            let layer1x1_post_film = opt_film(
                spec.layer1x1_post_film,
                spec.channels,
                cursor,
                "layer1x1_post_film",
            )?;
            let head1x1_post_film = opt_film(
                spec.head1x1_post_film,
                spec.head1x1_out_channels,
                cursor,
                "head1x1_post_film",
            )?;

            layers.push(WaveNetLayer {
                bottleneck: spec.bottleneck,
                gating_mode: mode,
                primary_act: spec.activations[l].clone(),
                secondary_act: spec.secondary_activations[l].clone(),
                conv,
                input_mixin,
                layer1x1,
                head1x1,
                conv_pre_film,
                conv_post_film,
                input_mixin_pre_film,
                input_mixin_post_film,
                activation_pre_film,
                activation_post_film,
                layer1x1_post_film,
                head1x1_post_film,
            });
        }

        let head_input_size = spec.head_input_size();
        let head_rechannel = NamConv1d::from_cursor(
            Conv1dConfig {
                in_channels: head_input_size,
                out_channels: spec.head_size,
                kernel_size: spec.head_kernel_size,
                has_bias: spec.head_bias,
                dilation: spec.head_dilation,
                groups: 1,
            },
            max_block,
            cursor,
            &format!("wavenet.array[{idx}].head_rechannel"),
        )?;

        let stride = max_block.max(1);
        Ok(Self {
            channels: spec.channels,
            head_input_size,
            head_size: spec.head_size,
            rechannel,
            layers,
            head_rechannel,
            x_buf: vec![0.0_f32; spec.channels * stride],
            x_film_buf: vec![0.0_f32; spec.channels * stride],
            cond_film_buf: vec![0.0_f32; spec.condition_size * stride],
            z_buf: vec![0.0_f32; max_bg * stride],
            m_buf: vec![0.0_f32; max_bg * stride],
            act_buf: vec![0.0_f32; spec.bottleneck * stride],
            res_buf: vec![0.0_f32; spec.channels * stride],
            h1_buf: vec![0.0_f32; head_input_size * stride],
            head_acc: vec![0.0_f32; head_input_size * stride],
            head_out: vec![0.0_f32; spec.head_size * stride],
            stride,
        })
    }

    fn prewarm_samples(&self) -> usize {
        let mut sum = self.head_rechannel.lookback();
        for layer in &self.layers {
            sum += layer.conv.lookback();
        }
        sum
    }

    fn prepare(&mut self, max_block: usize) {
        let s = max_block.max(1);
        if self.stride < s {
            let max_bg = self.z_buf.len() / self.stride.max(1);
            let cond_dim = self.cond_film_buf.len() / self.stride.max(1);
            let bn = self.act_buf.len() / self.stride.max(1);
            self.stride = s;
            self.x_buf.resize(self.channels * s, 0.0);
            self.x_film_buf.resize(self.channels * s, 0.0);
            self.cond_film_buf.resize(cond_dim * s, 0.0);
            self.z_buf.resize(max_bg * s, 0.0);
            self.m_buf.resize(max_bg * s, 0.0);
            self.act_buf.resize(bn * s, 0.0);
            self.res_buf.resize(self.channels * s, 0.0);
            self.h1_buf.resize(self.head_input_size * s, 0.0);
            self.head_acc.resize(self.head_input_size * s, 0.0);
            self.head_out.resize(self.head_size * s, 0.0);
        }
        for layer in &mut self.layers {
            layer.conv.prepare(s);
            for film in [
                &mut layer.conv_pre_film,
                &mut layer.conv_post_film,
                &mut layer.input_mixin_pre_film,
                &mut layer.input_mixin_post_film,
                &mut layer.activation_pre_film,
                &mut layer.activation_post_film,
                &mut layer.layer1x1_post_film,
                &mut layer.head1x1_post_film,
            ]
            .into_iter()
            .flatten()
            {
                film.prepare(s);
            }
        }
        self.head_rechannel.prepare(s);
    }

    fn reset(&mut self) {
        for layer in &mut self.layers {
            layer.conv.reset();
        }
        self.head_rechannel.reset();
    }

    fn cache_prewarm_state(&mut self) {
        for layer in &mut self.layers {
            layer.conv.cache_prewarm_state();
        }
        self.head_rechannel.cache_prewarm_state();
    }

    fn restore_prewarm_state(&mut self) -> bool {
        let mut ok = self.head_rechannel.restore_prewarm_state();
        for layer in &mut self.layers {
            ok &= layer.conv.restore_prewarm_state();
        }
        ok
    }

    fn process(
        &mut self,
        layer_in: &[f32],
        layer_in_stride: usize,
        cond: &[f32],
        cond_stride: usize,
        prev_head: Option<(&[f32], usize)>,
        frames: usize,
    ) {
        let s = self.stride;
        self.rechannel
            .process(layer_in, layer_in_stride, &mut self.x_buf, s, frames);
        if let Some((ph, ph_stride)) = prev_head {
            for ch in 0..self.head_input_size {
                self.head_acc[ch * s..ch * s + frames]
                    .copy_from_slice(&ph[ch * ph_stride..ch * ph_stride + frames]);
            }
        } else {
            for ch in 0..self.head_input_size {
                self.head_acc[ch * s..ch * s + frames].fill(0.0);
            }
        }

        for layer in &mut self.layers {
            let bg = layer.conv.out_channels();
            if let Some(film) = &mut layer.conv_pre_film {
                film.process_out_of_place(
                    PlanarSlice {
                        data: &self.x_buf,
                        stride: s,
                    },
                    PlanarSlice {
                        data: cond,
                        stride: cond_stride,
                    },
                    PlanarSliceMut {
                        data: &mut self.x_film_buf,
                        stride: s,
                    },
                    frames,
                );
                layer
                    .conv
                    .process(&self.x_film_buf, s, &mut self.z_buf, s, frames);
            } else {
                layer
                    .conv
                    .process(&self.x_buf, s, &mut self.z_buf, s, frames);
            }
            if let Some(film) = &mut layer.conv_post_film {
                film.process_in_place(&mut self.z_buf, s, cond, cond_stride, frames);
            }

            if let Some(film) = &mut layer.input_mixin_pre_film {
                film.process_out_of_place(
                    PlanarSlice {
                        data: cond,
                        stride: cond_stride,
                    },
                    PlanarSlice {
                        data: cond,
                        stride: cond_stride,
                    },
                    PlanarSliceMut {
                        data: &mut self.cond_film_buf,
                        stride: s,
                    },
                    frames,
                );
                layer
                    .input_mixin
                    .process(&self.cond_film_buf, s, &mut self.m_buf, s, frames);
            } else {
                layer
                    .input_mixin
                    .process(cond, cond_stride, &mut self.m_buf, s, frames);
            }
            if let Some(film) = &mut layer.input_mixin_post_film {
                film.process_in_place(&mut self.m_buf, s, cond, cond_stride, frames);
            }

            for ch in 0..bg {
                let zr = &mut self.z_buf[ch * s..ch * s + frames];
                let mr = &self.m_buf[ch * s..ch * s + frames];
                for t in 0..frames {
                    zr[t] += mr[t];
                }
            }
            if let Some(film) = &mut layer.activation_pre_film {
                film.process_in_place(&mut self.z_buf, s, cond, cond_stride, frames);
            }

            apply_layer_activation(
                LayerActivationSpec {
                    mode: layer.gating_mode,
                    primary: &layer.primary_act,
                    secondary: &layer.secondary_act,
                },
                PlanarSlice {
                    data: &self.z_buf,
                    stride: s,
                },
                PlanarSliceMut {
                    data: &mut self.act_buf,
                    stride: s,
                },
                layer.bottleneck,
                frames,
            );
            if let Some(film) = &mut layer.activation_post_film {
                film.process_in_place(&mut self.act_buf, s, cond, cond_stride, frames);
            }

            // Residual update — matches C++ NeuralAmpModelerCore (model.cpp:383-395):
            // when layer1x1 is inactive, x passes through unchanged (identity residual).
            if let Some(l1x1) = &layer.layer1x1 {
                l1x1.process(&self.act_buf, s, &mut self.res_buf, s, frames);
                if let Some(film) = &mut layer.layer1x1_post_film {
                    film.process_in_place(&mut self.res_buf, s, cond, cond_stride, frames);
                }
                for ch in 0..self.channels {
                    let xr = &mut self.x_buf[ch * s..ch * s + frames];
                    let rr = &self.res_buf[ch * s..ch * s + frames];
                    for t in 0..frames {
                        xr[t] += rr[t];
                    }
                }
            }

            // Skip connection update.
            if let Some(h1x1) = &layer.head1x1 {
                h1x1.process(&self.act_buf, s, &mut self.h1_buf, s, frames);
                if let Some(film) = &mut layer.head1x1_post_film {
                    film.process_in_place(&mut self.h1_buf, s, cond, cond_stride, frames);
                }
                for ch in 0..self.head_input_size {
                    let hr = &mut self.head_acc[ch * s..ch * s + frames];
                    let src = &self.h1_buf[ch * s..ch * s + frames];
                    for t in 0..frames {
                        hr[t] += src[t];
                    }
                }
            } else {
                for ch in 0..self.head_input_size {
                    let hr = &mut self.head_acc[ch * s..ch * s + frames];
                    let src = &self.act_buf[ch * s..ch * s + frames];
                    for t in 0..frames {
                        hr[t] += src[t];
                    }
                }
            }
        }

        self.head_rechannel
            .process(&self.head_acc, s, &mut self.head_out, s, frames);
    }
}

#[derive(Debug, Clone)]
struct PostStackHead {
    out_channels: usize,
    activation: NamActivation,
    convs: Vec<NamConv1d>,
    buf_a: Vec<f32>,
    buf_b: Vec<f32>,
    stride: usize,
}

impl PostStackHead {
    fn from_json(
        raw: &WaveNetPostHeadJson,
        last_head_size: usize,
        max_block: usize,
        cursor: &mut NamWeightCursor<'_>,
    ) -> Result<Self, NamError> {
        if raw.kernel_sizes.is_empty() {
            return Err(NamError::InvalidConfig(String::from(
                "WaveNet.head.kernel_sizes must be non-empty",
            )));
        }
        if let Some(ic) = raw.in_channels
            && ic != last_head_size
        {
            return Err(NamError::InvalidConfig(format!(
                "WaveNet.head.in_channels ({ic}) != last layer array head_size ({last_head_size})"
            )));
        }
        let activation = NamActivation::from_json(&raw.activation, 0)?;
        let mut convs = Vec::with_capacity(raw.kernel_sizes.len());
        let mut max_ch = last_head_size.max(raw.channels).max(raw.out_channels);
        let total = raw.kernel_sizes.len();
        for (i, &k) in raw.kernel_sizes.iter().enumerate() {
            let cin = if i == 0 { last_head_size } else { raw.channels };
            let cout = if i + 1 == total {
                raw.out_channels
            } else {
                raw.channels
            };
            max_ch = max_ch.max(cin).max(cout);
            convs.push(NamConv1d::from_cursor(
                Conv1dConfig {
                    in_channels: cin,
                    out_channels: cout,
                    kernel_size: k,
                    has_bias: true,
                    dilation: 1,
                    groups: 1,
                },
                max_block,
                cursor,
                &format!("wavenet.head.layer[{i}]"),
            )?);
        }
        let stride = max_block.max(1);
        Ok(Self {
            out_channels: raw.out_channels,
            activation,
            convs,
            buf_a: vec![0.0_f32; max_ch * stride],
            buf_b: vec![0.0_f32; max_ch * stride],
            stride,
        })
    }

    fn prewarm_samples(&self) -> usize {
        self.convs.iter().map(NamConv1d::lookback).sum()
    }

    fn prepare(&mut self, max_block: usize) {
        let s = max_block.max(1);
        if self.stride < s {
            let max_ch = self.buf_a.len() / self.stride.max(1);
            self.stride = s;
            self.buf_a.resize(max_ch * s, 0.0);
            self.buf_b.resize(max_ch * s, 0.0);
        }
        for c in &mut self.convs {
            c.prepare(s);
        }
    }

    fn reset(&mut self) {
        for c in &mut self.convs {
            c.reset();
        }
    }

    fn cache_prewarm_state(&mut self) {
        for c in &mut self.convs {
            c.cache_prewarm_state();
        }
    }

    fn restore_prewarm_state(&mut self) -> bool {
        self.convs.iter_mut().all(NamConv1d::restore_prewarm_state)
    }

    fn process(
        &mut self,
        scaled_in: &[f32],
        in_stride: usize,
        in_ch: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        let s = self.stride;
        for ch in 0..in_ch {
            self.buf_a[ch * s..ch * s + frames]
                .copy_from_slice(&scaled_in[ch * in_stride..ch * in_stride + frames]);
        }
        let mut cur_ch = in_ch;
        for conv in &mut self.convs {
            for ch in 0..cur_ch {
                self.activation
                    .apply_plane_in_place(ch, &mut self.buf_a[ch * s..ch * s + frames]);
            }
            conv.process(&self.buf_a, s, &mut self.buf_b, s, frames);
            cur_ch = conv.out_channels();
            core::mem::swap(&mut self.buf_a, &mut self.buf_b);
        }
        for ch in 0..self.out_channels {
            output[ch * out_stride..ch * out_stride + frames]
                .copy_from_slice(&self.buf_a[ch * s..ch * s + frames]);
        }
    }
}

/// Generic `WaveNet` supporting A1 standard, A2 extended, `condition_dsp`, and post-stack `Head`.
#[derive(Debug, Clone)]
pub struct GenericWaveNet {
    in_channels: usize,
    out_channels: usize,
    condition_size: usize,
    head_scale: f32,
    condition_dsp: Option<Box<NamDspModel>>,
    arrays: Vec<WaveNetLayerArray>,
    post_head: Option<PostStackHead>,
    cond_buf: Vec<f32>,
    scaled_buf: Vec<f32>,
    stride: usize,
    prewarm_cached: bool,
}

impl GenericWaveNet {
    /// Builds a generic [`GenericWaveNet`] from a parsed [`WaveNetConfigJson`] and flat weights.
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if layer array configuration, `condition_dsp`, post-stack `Head`,
    /// or weight layout validation fails.
    pub fn from_json(
        cfg: &WaveNetConfigJson,
        weights: &[f32],
        expected_sr: f64,
        max_block: usize,
    ) -> Result<Self, NamError> {
        if cfg.layers.is_empty() {
            return Err(NamError::InvalidConfig(String::from(
                "WaveNet.layers must be non-empty",
            )));
        }
        let mut specs = Vec::with_capacity(cfg.layers.len());
        for (idx, raw) in cfg.layers.iter().enumerate() {
            specs.push(ResolvedLayerArraySpec::from_json(raw, idx)?);
        }
        let condition_dsp = if let Some(cond_doc) = &cfg.condition_dsp {
            let cond_model = NamDspModel::from_document(cond_doc, max_block)?;
            if expected_sr > 0.0
                && cond_model.expected_sample_rate() > 0.0
                && (cond_model.expected_sample_rate() - expected_sr).abs() > 1.0e-3
            {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet.condition_dsp sample_rate {} != parent {}",
                    cond_model.expected_sample_rate(),
                    expected_sr
                )));
            }
            if cond_model.in_channels() != cfg.in_channels {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet.condition_dsp in_channels {} != parent {}",
                    cond_model.in_channels(),
                    cfg.in_channels
                )));
            }
            Some(Box::new(cond_model))
        } else {
            None
        };

        Self::from_specs(
            cfg.in_channels,
            &specs,
            cfg.head.as_ref(),
            condition_dsp,
            weights,
            max_block,
        )
    }

    fn from_specs(
        in_channels: usize,
        specs: &[ResolvedLayerArraySpec],
        post_head_json: Option<&WaveNetPostHeadJson>,
        condition_dsp: Option<Box<NamDspModel>>,
        weights: &[f32],
        max_block: usize,
    ) -> Result<Self, NamError> {
        let expected_cond = condition_dsp
            .as_ref()
            .map_or(in_channels, |m| m.out_channels());
        for (idx, spec) in specs.iter().enumerate() {
            if spec.condition_size != expected_cond {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet layer array {idx}: condition_size {} != {expected_cond}",
                    spec.condition_size
                )));
            }
            if idx == 0 && spec.input_size != in_channels {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet layer array 0: input_size {} != in_channels {in_channels}",
                    spec.input_size
                )));
            }
            if idx > 0 {
                let prev = &specs[idx - 1];
                if spec.input_size != prev.channels {
                    return Err(NamError::InvalidConfig(format!(
                        "WaveNet layer array {idx}: input_size {} != prev channels {}",
                        spec.input_size, prev.channels
                    )));
                }
                if prev.head_size != spec.head_input_size() {
                    return Err(NamError::InvalidConfig(format!(
                        "WaveNet layer array {idx}: prev head_size {} != head_input_size {}",
                        prev.head_size,
                        spec.head_input_size()
                    )));
                }
            }
        }

        let mut cursor = NamWeightCursor::new(weights)?;
        let mut arrays = Vec::with_capacity(specs.len());
        for (idx, spec) in specs.iter().enumerate() {
            arrays.push(WaveNetLayerArray::from_spec(
                spec,
                max_block,
                &mut cursor,
                idx,
            )?);
        }
        let last_head_size = arrays.last().map_or(1, |a| a.head_size);
        let post_head = if let Some(h_json) = post_head_json {
            Some(PostStackHead::from_json(
                h_json,
                last_head_size,
                max_block,
                &mut cursor,
            )?)
        } else {
            None
        };
        let head_scale = cursor.next_f32("wavenet.head_scale")?;
        cursor.finish("wavenet")?;

        let out_channels = post_head
            .as_ref()
            .map_or(last_head_size, |h| h.out_channels);
        let stride = max_block.max(1);
        Ok(Self {
            in_channels,
            out_channels,
            condition_size: expected_cond,
            head_scale,
            condition_dsp,
            arrays,
            post_head,
            cond_buf: vec![0.0_f32; expected_cond * stride],
            scaled_buf: vec![0.0_f32; last_head_size * stride],
            stride,
            prewarm_cached: false,
        })
    }

    #[inline]
    #[must_use]
    pub const fn in_channels(&self) -> usize {
        self.in_channels
    }

    #[inline]
    #[must_use]
    pub const fn out_channels(&self) -> usize {
        self.out_channels
    }

    /// Exact silence prewarm frame count matching `NeuralAmpModelerCore/NAM/wavenet/model.cpp:657`.
    #[must_use]
    pub fn prewarm_samples(&self) -> usize {
        let base = self
            .condition_dsp
            .as_ref()
            .map_or(1, |c| c.prewarm_samples());
        let arrays_sum: usize = self
            .arrays
            .iter()
            .map(WaveNetLayerArray::prewarm_samples)
            .sum();
        let head_sum = self
            .post_head
            .as_ref()
            .map_or(0, PostStackHead::prewarm_samples);
        base + arrays_sum + head_sum
    }

    /// Prepares buffers for `max_block`, resets, and prewarms.
    pub fn prepare_and_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        let s = max_block.max(1);
        if self.stride < s {
            let last_head = self.arrays.last().map_or(1, |a| a.head_size);
            self.stride = s;
            self.cond_buf.resize(self.condition_size * s, 0.0);
            self.scaled_buf.resize(last_head * s, 0.0);
        }
        if let Some(cond) = &mut self.condition_dsp {
            cond.prepare_without_prewarm(sample_rate, s);
        }
        for arr in &mut self.arrays {
            arr.prepare(s);
        }
        if let Some(head) = &mut self.post_head {
            head.prepare(s);
        }
        self.prewarm();
    }

    /// Resets state without running silence prewarm (used by outer `Sequential`).
    pub fn reset_only(&mut self, sample_rate: f64, max_block: usize) {
        if let Some(cond) = &mut self.condition_dsp {
            cond.prepare_without_prewarm(sample_rate, max_block);
        }
        for arr in &mut self.arrays {
            arr.prepare(max_block);
        }
        if let Some(head) = &mut self.post_head {
            head.prepare(max_block);
        }
    }

    /// Runs initial silence prewarm (caching steady-state columns when `condition_dsp` is absent).
    pub fn prewarm(&mut self) {
        if self.condition_dsp.is_none() && self.prewarm_cached {
            let mut ok = true;
            for arr in &mut self.arrays {
                ok &= arr.restore_prewarm_state();
            }
            if let Some(head) = &mut self.post_head {
                ok &= head.restore_prewarm_state();
            }
            if ok {
                return;
            }
        }
        for arr in &mut self.arrays {
            arr.reset();
        }
        if let Some(head) = &mut self.post_head {
            head.reset();
        }
        let chunk_max = 64_usize.min(self.stride).max(1);
        let zeros = vec![0.0_f32; self.in_channels * chunk_max];
        let mut sink = vec![0.0_f32; self.out_channels * chunk_max];
        let mut remaining = self.prewarm_samples();
        while remaining > 0 {
            let n = remaining.min(chunk_max);
            self.process_planar(&zeros, chunk_max, &mut sink, chunk_max, n);
            remaining -= n;
        }
        if self.condition_dsp.is_none() {
            for arr in &mut self.arrays {
                arr.cache_prewarm_state();
            }
            if let Some(head) = &mut self.post_head {
                head.cache_prewarm_state();
            }
            self.prewarm_cached = true;
        }
    }

    /// Processes planar `input` (`in_channels × in_stride`) into `output` (`out_channels × out_stride`).
    pub fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        let s = self.stride;
        if frames > s {
            let mut offset = 0;
            while offset < frames {
                let n = (frames - offset).min(s);
                let mut sub_in = vec![0.0_f32; self.in_channels * n];
                let mut sub_out = vec![0.0_f32; self.out_channels * n];
                for ch in 0..self.in_channels {
                    sub_in[ch * n..(ch + 1) * n].copy_from_slice(
                        &input[ch * in_stride + offset..ch * in_stride + offset + n],
                    );
                }
                self.process_chunk(&sub_in, n, &mut sub_out, n, n);
                for ch in 0..self.out_channels {
                    output[ch * out_stride + offset..ch * out_stride + offset + n]
                        .copy_from_slice(&sub_out[ch * n..(ch + 1) * n]);
                }
                offset += n;
            }
            return;
        }
        self.process_chunk(input, in_stride, output, out_stride, frames);
    }

    fn process_chunk(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        let s = self.stride;
        let (cond_ptr_is_buf, cond_stride) = if let Some(cond_model) = &mut self.condition_dsp {
            cond_model.process_planar(input, in_stride, &mut self.cond_buf, s, frames);
            (true, s)
        } else {
            (false, in_stride)
        };
        let cond_slice: &[f32] = if cond_ptr_is_buf {
            &self.cond_buf
        } else {
            input
        };

        for idx in 0..self.arrays.len() {
            if idx == 0 {
                self.arrays[0].process(input, in_stride, cond_slice, cond_stride, None, frames);
            } else {
                let (before, after) = self.arrays.split_at_mut(idx);
                let prev = &before[idx - 1];
                let cur = &mut after[0];
                cur.process(
                    &prev.x_buf,
                    prev.stride,
                    cond_slice,
                    cond_stride,
                    Some((&prev.head_out, prev.stride)),
                    frames,
                );
            }
        }

        let Some(last) = self.arrays.last() else {
            return;
        };
        let last_hs = last.head_size;
        let last_stride = last.stride;
        let scale = self.head_scale;
        if let Some(post_head) = &mut self.post_head {
            for ch in 0..last_hs {
                let src = &last.head_out[ch * last_stride..ch * last_stride + frames];
                let dst = &mut self.scaled_buf[ch * s..ch * s + frames];
                for t in 0..frames {
                    dst[t] = src[t] * scale;
                }
            }
            post_head.process(&self.scaled_buf, s, last_hs, output, out_stride, frames);
        } else {
            for ch in 0..self.out_channels {
                let src = &last.head_out[ch * last_stride..ch * last_stride + frames];
                let dst = &mut output[ch * out_stride..ch * out_stride + frames];
                for t in 0..frames {
                    dst[t] = src[t] * scale;
                }
            }
        }
    }
}
