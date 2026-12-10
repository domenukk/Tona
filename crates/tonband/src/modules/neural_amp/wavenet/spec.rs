//! Resolved per-`LayerArray` configuration descriptor for generic and slimmable `WaveNet`.

use alloc::{format, vec, vec::Vec};

use super::super::{
    activations::{GatingMode, NamActivation},
    schema::{
        ActivationConfigJson, FilmConfigJson, NamError, ResolvedFilmConfig, WaveNetLayerArrayJson,
    },
};

const SLIMMABLE_METHOD_SLICE_UNIFORM: &str = "slice_channels_uniform";

#[derive(Debug, Clone)]
pub(super) struct ResolvedLayerArraySpec {
    pub(super) input_size: usize,
    pub(super) condition_size: usize,
    pub(super) channels: usize,
    pub(super) bottleneck: usize,
    pub(super) kernel_sizes: Vec<usize>,
    pub(super) dilations: Vec<usize>,
    pub(super) activations: Vec<NamActivation>,
    pub(super) gating_modes: Vec<GatingMode>,
    pub(super) secondary_activations: Vec<NamActivation>,
    pub(super) groups_input: usize,
    pub(super) groups_input_mixin: usize,
    pub(super) layer1x1_active: bool,
    pub(super) layer1x1_groups: usize,
    pub(super) head1x1_active: bool,
    pub(super) head1x1_out_channels: usize,
    pub(super) head1x1_groups: usize,
    pub(super) head_size: usize,
    pub(super) head_kernel_size: usize,
    pub(super) head_dilation: usize,
    pub(super) head_bias: bool,
    pub(super) conv_pre_film: ResolvedFilmConfig,
    pub(super) conv_post_film: ResolvedFilmConfig,
    pub(super) input_mixin_pre_film: ResolvedFilmConfig,
    pub(super) input_mixin_post_film: ResolvedFilmConfig,
    pub(super) activation_pre_film: ResolvedFilmConfig,
    pub(super) activation_post_film: ResolvedFilmConfig,
    pub(super) layer1x1_post_film: ResolvedFilmConfig,
    pub(super) head1x1_post_film: ResolvedFilmConfig,
    pub(super) allowed_channels: Option<Vec<usize>>,
}

impl ResolvedLayerArraySpec {
    pub(super) const fn head_input_size(&self) -> usize {
        if self.head1x1_active {
            self.head1x1_out_channels
        } else {
            self.bottleneck
        }
    }

    pub(super) fn from_json(raw: &WaveNetLayerArrayJson, idx: usize) -> Result<Self, NamError> {
        let num_layers = raw.dilations.len();
        if num_layers == 0 {
            return Err(NamError::InvalidConfig(format!(
                "WaveNet layer array {idx}: dilations must be non-empty"
            )));
        }
        let channels = raw.channels;
        let bottleneck = raw.bottleneck.unwrap_or(channels);
        if raw.input_size == 0 || raw.condition_size == 0 || channels == 0 || bottleneck == 0 {
            return Err(NamError::InvalidConfig(format!(
                "WaveNet layer array {idx}: channel dimensions must be >= 1"
            )));
        }
        let kernel_sizes = match (raw.kernel_size, &raw.kernel_sizes) {
            (Some(_), Some(_)) => {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet layer array {idx}: kernel_size and kernel_sizes are mutually exclusive"
                )));
            }
            (Some(k), None) => vec![k; num_layers],
            (None, Some(ks)) => {
                if ks.len() != num_layers {
                    return Err(NamError::InvalidConfig(format!(
                        "WaveNet layer array {idx}: kernel_sizes length {} != dilations length {num_layers}",
                        ks.len()
                    )));
                }
                ks.clone()
            }
            (None, None) => {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet layer array {idx}: missing kernel_size / kernel_sizes"
                )));
            }
        };

        let raw_acts = raw
            .activation
            .clone()
            .expand(num_layers, "WaveNet.activation")?;
        let mut activations = Vec::with_capacity(num_layers);
        for act in &raw_acts {
            activations.push(NamActivation::from_json(act, bottleneck)?);
        }

        let gating_modes = if let Some(gm) = &raw.gating_mode {
            let expanded = gm.clone().expand(num_layers, "WaveNet.gating_mode")?;
            let mut modes = Vec::with_capacity(num_layers);
            for s in &expanded {
                modes.push(GatingMode::parse(s)?);
            }
            modes
        } else if raw.gated == Some(true) {
            vec![GatingMode::Gated; num_layers]
        } else {
            vec![GatingMode::None; num_layers]
        };

        let raw_sec = match &raw.secondary_activation {
            Some(sec) => sec
                .clone()
                .expand(num_layers, "WaveNet.secondary_activation")?,
            None => vec![None; num_layers],
        };
        let mut secondary_activations = Vec::with_capacity(num_layers);
        for (l, mode) in gating_modes.iter().enumerate() {
            if mode.uses_double_channels() {
                match &raw_sec[l] {
                    None => secondary_activations.push(NamActivation::Sigmoid),
                    Some(ActivationConfigJson::Name(s)) if s.trim().is_empty() => {
                        secondary_activations.push(NamActivation::Sigmoid);
                    }
                    Some(cfg) => {
                        secondary_activations.push(NamActivation::from_json(cfg, bottleneck)?);
                    }
                }
            } else {
                secondary_activations.push(NamActivation::Identity);
            }
        }

        let l1 = match &raw.layer1x1 {
            Some(cfg) => cfg.clone(),
            None => super::super::schema::Layer1x1ConfigJson::default(),
        };
        let (h1_active, h1_out, h1_groups) = match &raw.head1x1 {
            Some(h1) => (h1.active, h1.out_channels.unwrap_or(channels), h1.groups),
            None => (false, channels, 1),
        };

        let (head_size, head_kernel_size, head_dilation, head_bias) = if let Some(h) = &raw.head {
            (h.out_channels, h.kernel_size, h.head_dilation, h.bias)
        } else {
            let hs = raw.head_size.ok_or_else(|| {
                NamError::InvalidConfig(format!(
                    "WaveNet layer array {idx}: missing head or head_size"
                ))
            })?;
            let hb = matches!(raw.head_bias, Some(true));
            (hs, 1, 1, hb)
        };

        let conv_pre_film = FilmConfigJson::resolve(raw.conv_pre_film.clone(), "conv_pre_film")?;
        let conv_post_film = FilmConfigJson::resolve(raw.conv_post_film.clone(), "conv_post_film")?;
        let input_mixin_pre_film =
            FilmConfigJson::resolve(raw.input_mixin_pre_film.clone(), "input_mixin_pre_film")?;
        let input_mixin_post_film =
            FilmConfigJson::resolve(raw.input_mixin_post_film.clone(), "input_mixin_post_film")?;
        let activation_pre_film =
            FilmConfigJson::resolve(raw.activation_pre_film.clone(), "activation_pre_film")?;
        let activation_post_film =
            FilmConfigJson::resolve(raw.activation_post_film.clone(), "activation_post_film")?;
        let layer1x1_post_film =
            FilmConfigJson::resolve(raw.layer1x1_post_film.clone(), "layer1x1_post_film")?;
        let head1x1_post_film =
            FilmConfigJson::resolve(raw.head1x1_post_film.clone(), "head1x1_post_film")?;

        if !l1.active && (bottleneck != channels || layer1x1_post_film.active) {
            return Err(NamError::InvalidConfig(format!(
                "WaveNet layer array {idx}: inactive layer1x1 requires bottleneck == channels and inactive layer1x1_post_film"
            )));
        }
        if !h1_active && head1x1_post_film.active {
            return Err(NamError::InvalidConfig(format!(
                "WaveNet layer array {idx}: inactive head1x1 requires inactive head1x1_post_film"
            )));
        }

        let allowed_channels = if let Some(slim) = &raw.slimmable {
            if slim.method != SLIMMABLE_METHOD_SLICE_UNIFORM {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet layer array {idx}: unsupported slimmable method '{}'",
                    slim.method
                )));
            }
            let list = match &slim.kwargs.allowed_channels {
                Some(v) if !v.is_empty() => v.clone(),
                Some(_) => {
                    return Err(NamError::InvalidConfig(format!(
                        "WaveNet layer array {idx}: slimmable allowed_channels cannot be empty"
                    )));
                }
                None => (1..=channels).collect(),
            };
            if list.windows(2).any(|w| w[0] >= w[1]) || list.first() == Some(&0) {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet layer array {idx}: slimmable allowed_channels must be strictly ascending >= 1"
                )));
            }
            if list.last().copied() != Some(channels) {
                return Err(NamError::InvalidConfig(format!(
                    "WaveNet layer array {idx}: last allowed_channels must equal channels ({channels})"
                )));
            }
            Some(list)
        } else {
            None
        };

        Ok(Self {
            input_size: raw.input_size,
            condition_size: raw.condition_size,
            channels,
            bottleneck,
            kernel_sizes,
            dilations: raw.dilations.clone(),
            activations,
            gating_modes,
            secondary_activations,
            groups_input: raw.groups_input,
            groups_input_mixin: raw.groups_input_mixin,
            layer1x1_active: l1.active,
            layer1x1_groups: l1.groups,
            head1x1_active: h1_active,
            head1x1_out_channels: h1_out,
            head1x1_groups: h1_groups,
            head_size,
            head_kernel_size,
            head_dilation,
            head_bias,
            conv_pre_film,
            conv_post_film,
            input_mixin_pre_film,
            input_mixin_post_film,
            activation_pre_film,
            activation_post_film,
            layer1x1_post_film,
            head1x1_post_film,
            allowed_channels,
        })
    }
}
