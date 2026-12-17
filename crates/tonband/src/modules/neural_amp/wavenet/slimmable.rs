//! Pre-sliced zero-RT-alloc `SlimmableWavenet` (`slice_channels_uniform`).

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

use super::{
    super::{
        architectures::NamDspModel,
        schema::{NamError, NamWeightCursor, ResolvedFilmConfig, WaveNetConfigJson},
    },
    GenericWaveNet,
    spec::ResolvedLayerArraySpec,
};

/// Pre-sliced zero-RT-alloc `SlimmableWavenet` (`slice_channels_uniform`).
#[derive(Debug, Clone)]
pub struct SlimmableWaveNet {
    in_channels: usize,
    out_channels: usize,
    tiers: Vec<GenericWaveNet>,
    active_tier: usize,
    num_allowed_per_array: Vec<usize>,
    tier_keys: Vec<Vec<usize>>,
}

impl SlimmableWaveNet {
    /// Returns `true` when any layer array declares `slimmable`.
    #[must_use]
    pub fn is_slimmable(cfg: &WaveNetConfigJson) -> bool {
        cfg.layers.iter().any(|l| l.slimmable.is_some())
    }

    /// Pre-slices and validates all allowed uniform channel tiers at load time (zero RT alloc).
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if the slimmable configuration is unsupported or weight slicing fails.
    pub fn from_json(
        cfg: &WaveNetConfigJson,
        weights: &[f32],
        _expected_sr: f64,
        max_block: usize,
    ) -> Result<Self, NamError> {
        if cfg.head.is_some() {
            return Err(NamError::InvalidConfig(String::from(
                "SlimmableWavenet does not support post-stack head",
            )));
        }
        let mut specs = Vec::with_capacity(cfg.layers.len());
        for (idx, raw) in cfg.layers.iter().enumerate() {
            let spec = ResolvedLayerArraySpec::from_json(raw, idx)?;
            if spec.groups_input != 1
                || spec.groups_input_mixin != 1
                || spec.layer1x1_groups != 1
                || spec.head1x1_groups != 1
                || spec.head_kernel_size != 1
            {
                return Err(NamError::InvalidConfig(format!(
                    "SlimmableWavenet layer array {idx}: requires groups=1 and head_kernel_size=1"
                )));
            }
            specs.push(spec);
        }

        let allowed_lists: Vec<Vec<usize>> = specs
            .iter()
            .map(|s| {
                s.allowed_channels
                    .clone()
                    .unwrap_or_else(|| vec![s.channels])
            })
            .collect();
        let num_allowed_per_array: Vec<usize> = allowed_lists.iter().map(Vec::len).collect();

        // Collect all distinct index tuples reached across `[0.0, 1.0]`.
        let mut sample_points = vec![0.0_f64, 1.0_f64];
        for &len in &num_allowed_per_array {
            for i in 0..len {
                sample_points.push((i as f64 + 0.5) / (len as f64));
            }
        }
        sample_points.sort_unstable_by(f64::total_cmp);

        let mut tier_keys: Vec<Vec<usize>> = Vec::new();
        for val in sample_points {
            let key: Vec<usize> = num_allowed_per_array
                .iter()
                .map(|&len| {
                    let raw_idx = libm::floor(val.clamp(0.0, 1.0) * len as f64) as usize;
                    raw_idx.min(len.saturating_sub(1))
                })
                .collect();
            if !tier_keys.contains(&key) {
                tier_keys.push(key);
            }
        }

        let mut tiers = Vec::with_capacity(tier_keys.len());
        for key in &tier_keys {
            let slim_channels: Vec<usize> = key
                .iter()
                .enumerate()
                .map(|(a, &idx)| allowed_lists[a][idx])
                .collect();
            let (slim_specs, slim_weights) =
                slice_wavenet_specs_and_weights(&specs, weights, &slim_channels)?;
            let cond_dsp = if let Some(cond_doc) = &cfg.condition_dsp {
                Some(Box::new(NamDspModel::from_document(cond_doc, max_block)?))
            } else {
                None
            };
            let wn = GenericWaveNet::from_specs(
                cfg.in_channels,
                &slim_specs,
                None,
                cond_dsp,
                &slim_weights,
                max_block,
            )?;
            tiers.push(wn);
        }

        let active_tier = tiers.len().saturating_sub(1);
        let in_channels = tiers[active_tier].in_channels();
        let out_channels = tiers[active_tier].out_channels();
        Ok(Self {
            in_channels,
            out_channels,
            tiers,
            active_tier,
            num_allowed_per_array,
            tier_keys,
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

    /// Selects the pre-built slimmed tier for normalized quality `val` in `[0.0, 1.0]`.
    pub fn set_slimmable_size(&mut self, val: f32) {
        let clamped = f64::from(val.clamp(0.0, 1.0));
        for (tier_idx, key) in self.tier_keys.iter().enumerate() {
            let matches = key
                .iter()
                .zip(&self.num_allowed_per_array)
                .all(|(&k, &len)| {
                    let target = (libm::floor(clamped * len as f64) as usize).min(len - 1);
                    k == target
                });
            if matches {
                self.active_tier = tier_idx;
                return;
            }
        }
    }

    #[must_use]
    pub fn prewarm_samples(&self) -> usize {
        self.tiers[self.active_tier].prewarm_samples()
    }

    pub fn prepare_and_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        for tier in &mut self.tiers {
            tier.prepare_and_prewarm(sample_rate, max_block);
        }
    }

    pub fn reset_only(&mut self, sample_rate: f64, max_block: usize) {
        for tier in &mut self.tiers {
            tier.reset_only(sample_rate, max_block);
        }
    }

    pub fn prewarm(&mut self) {
        for tier in &mut self.tiers {
            tier.prewarm();
        }
    }

    pub fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        self.tiers[self.active_tier].process_planar(input, in_stride, output, out_stride, frames);
    }
}

#[derive(Debug, Clone, Copy)]
struct ConvWeightSliceSpec {
    full_out: usize,
    full_in: usize,
    kernel_size: usize,
    has_bias: bool,
    slim_out: usize,
    slim_in: usize,
    gated_split: bool,
}

fn slice_conv_weights(
    cursor: &mut NamWeightCursor<'_>,
    spec: ConvWeightSliceSpec,
    dst: &mut Vec<f32>,
    context: &str,
) -> Result<(), NamError> {
    let ConvWeightSliceSpec {
        full_out,
        full_in,
        kernel_size,
        has_bias,
        slim_out,
        slim_in,
        gated_split,
    } = spec;
    let raw_w = cursor.take_slice(full_out * full_in * kernel_size, context)?;
    let row_stride = full_in * kernel_size;
    if gated_split {
        let half_full = full_out / 2;
        let half_slim = slim_out / 2;
        for half_base in [0, half_full] {
            for co in 0..half_slim {
                let row = half_base + co;
                for ci in 0..slim_in {
                    let start = row * row_stride + ci * kernel_size;
                    dst.extend_from_slice(&raw_w[start..start + kernel_size]);
                }
            }
        }
    } else {
        for co in 0..slim_out {
            for ci in 0..slim_in {
                let start = co * row_stride + ci * kernel_size;
                dst.extend_from_slice(&raw_w[start..start + kernel_size]);
            }
        }
    }
    if has_bias {
        let raw_b = cursor.take_slice(full_out, context)?;
        if gated_split {
            let half_full = full_out / 2;
            let half_slim = slim_out / 2;
            dst.extend_from_slice(&raw_b[..half_slim]);
            dst.extend_from_slice(&raw_b[half_full..half_full + half_slim]);
        } else {
            dst.extend_from_slice(&raw_b[..slim_out]);
        }
    }
    Ok(())
}

fn slice_film_weights(
    cursor: &mut NamWeightCursor<'_>,
    fc: ResolvedFilmConfig,
    cond_dim: usize,
    full_dim: usize,
    slim_dim: usize,
    dst: &mut Vec<f32>,
    context: &str,
) -> Result<(), NamError> {
    if !fc.active {
        return Ok(());
    }
    let full_out = if fc.shift { full_dim * 2 } else { full_dim };
    let slim_out = if fc.shift { slim_dim * 2 } else { slim_dim };
    slice_conv_weights(
        cursor,
        ConvWeightSliceSpec {
            full_out,
            full_in: cond_dim,
            kernel_size: 1,
            has_bias: true,
            slim_out,
            slim_in: cond_dim,
            gated_split: fc.shift,
        },
        dst,
        context,
    )
}

fn slice_wavenet_specs_and_weights(
    specs: &[ResolvedLayerArraySpec],
    weights: &[f32],
    slim_channels: &[usize],
) -> Result<(Vec<ResolvedLayerArraySpec>, Vec<f32>), NamError> {
    let mut cursor = NamWeightCursor::new(weights)?;
    let mut out_specs = Vec::with_capacity(specs.len());
    let mut out_weights = Vec::with_capacity(weights.len());
    let num_arrays = specs.len();

    let slim_bns: Vec<usize> = specs
        .iter()
        .enumerate()
        .map(|(a, s)| {
            if s.layer1x1_active {
                ((s.bottleneck * slim_channels[a]) / s.channels).max(1)
            } else {
                slim_channels[a]
            }
        })
        .collect();

    for (a, spec) in specs.iter().enumerate() {
        let sc = slim_channels[a];
        let sbn = slim_bns[a];
        let s_in = if a == 0 {
            spec.input_size
        } else {
            slim_channels[a - 1]
        };
        let s_head_in = if spec.head1x1_active {
            ((spec.head1x1_out_channels * sc) / spec.channels).max(1)
        } else {
            sbn
        };
        let s_head_size = if a + 1 < num_arrays {
            let next_spec = &specs[a + 1];
            if next_spec.head1x1_active {
                ((next_spec.head1x1_out_channels * slim_channels[a + 1]) / next_spec.channels)
                    .max(1)
            } else {
                slim_bns[a + 1]
            }
        } else {
            spec.head_size
        };

        slice_conv_weights(
            &mut cursor,
            ConvWeightSliceSpec {
                full_out: spec.channels,
                full_in: spec.input_size,
                kernel_size: 1,
                has_bias: false,
                slim_out: sc,
                slim_in: s_in,
                gated_split: false,
            },
            &mut out_weights,
            "slim.rechannel",
        )?;

        for l in 0..spec.dilations.len() {
            let gated = spec.gating_modes[l].uses_double_channels();
            let full_bg = if gated {
                spec.bottleneck * 2
            } else {
                spec.bottleneck
            };
            let slim_bg = if gated { sbn * 2 } else { sbn };
            slice_conv_weights(
                &mut cursor,
                ConvWeightSliceSpec {
                    full_out: full_bg,
                    full_in: spec.channels,
                    kernel_size: spec.kernel_sizes[l],
                    has_bias: true,
                    slim_out: slim_bg,
                    slim_in: sc,
                    gated_split: gated,
                },
                &mut out_weights,
                "slim.conv",
            )?;
            slice_conv_weights(
                &mut cursor,
                ConvWeightSliceSpec {
                    full_out: full_bg,
                    full_in: spec.condition_size,
                    kernel_size: 1,
                    has_bias: false,
                    slim_out: slim_bg,
                    slim_in: spec.condition_size,
                    gated_split: gated,
                },
                &mut out_weights,
                "slim.input_mixin",
            )?;
            if spec.layer1x1_active {
                slice_conv_weights(
                    &mut cursor,
                    ConvWeightSliceSpec {
                        full_out: spec.channels,
                        full_in: spec.bottleneck,
                        kernel_size: 1,
                        has_bias: true,
                        slim_out: sc,
                        slim_in: sbn,
                        gated_split: false,
                    },
                    &mut out_weights,
                    "slim.layer1x1",
                )?;
            }
            if spec.head1x1_active {
                slice_conv_weights(
                    &mut cursor,
                    ConvWeightSliceSpec {
                        full_out: spec.head1x1_out_channels,
                        full_in: spec.bottleneck,
                        kernel_size: 1,
                        has_bias: true,
                        slim_out: s_head_in,
                        slim_in: sbn,
                        gated_split: false,
                    },
                    &mut out_weights,
                    "slim.head1x1",
                )?;
            }
            slice_film_weights(
                &mut cursor,
                spec.conv_pre_film,
                spec.condition_size,
                spec.channels,
                sc,
                &mut out_weights,
                "slim.conv_pre_film",
            )?;
            slice_film_weights(
                &mut cursor,
                spec.conv_post_film,
                spec.condition_size,
                full_bg,
                slim_bg,
                &mut out_weights,
                "slim.conv_post_film",
            )?;
            slice_film_weights(
                &mut cursor,
                spec.input_mixin_pre_film,
                spec.condition_size,
                spec.condition_size,
                spec.condition_size,
                &mut out_weights,
                "slim.input_mixin_pre_film",
            )?;
            slice_film_weights(
                &mut cursor,
                spec.input_mixin_post_film,
                spec.condition_size,
                full_bg,
                slim_bg,
                &mut out_weights,
                "slim.input_mixin_post_film",
            )?;
            slice_film_weights(
                &mut cursor,
                spec.activation_pre_film,
                spec.condition_size,
                full_bg,
                slim_bg,
                &mut out_weights,
                "slim.activation_pre_film",
            )?;
            slice_film_weights(
                &mut cursor,
                spec.activation_post_film,
                spec.condition_size,
                spec.bottleneck,
                sbn,
                &mut out_weights,
                "slim.activation_post_film",
            )?;
            slice_film_weights(
                &mut cursor,
                spec.layer1x1_post_film,
                spec.condition_size,
                spec.channels,
                sc,
                &mut out_weights,
                "slim.layer1x1_post_film",
            )?;
            slice_film_weights(
                &mut cursor,
                spec.head1x1_post_film,
                spec.condition_size,
                spec.head1x1_out_channels,
                s_head_in,
                &mut out_weights,
                "slim.head1x1_post_film",
            )?;
        }

        slice_conv_weights(
            &mut cursor,
            ConvWeightSliceSpec {
                full_out: spec.head_size,
                full_in: spec.head_input_size(),
                kernel_size: spec.head_kernel_size,
                has_bias: spec.head_bias,
                slim_out: s_head_size,
                slim_in: s_head_in,
                gated_split: false,
            },
            &mut out_weights,
            "slim.head_rechannel",
        )?;

        let mut next_spec = spec.clone();
        next_spec.input_size = s_in;
        next_spec.channels = sc;
        next_spec.bottleneck = sbn;
        next_spec.head1x1_out_channels = s_head_in;
        next_spec.head_size = s_head_size;
        next_spec.activations = spec
            .activations
            .iter()
            .map(|act| act.slice_channels(sbn))
            .collect();
        next_spec.secondary_activations = spec
            .secondary_activations
            .iter()
            .map(|act| act.slice_channels(sbn))
            .collect();
        next_spec.allowed_channels = None;
        out_specs.push(next_spec);
    }

    let head_scale = cursor.next_f32("slim.head_scale")?;
    cursor.finish("slim_wavenet")?;
    out_weights.push(head_scale);
    Ok((out_specs, out_weights))
}
