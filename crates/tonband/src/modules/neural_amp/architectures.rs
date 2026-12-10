//! Unified `NamDspModel` runtime and implementations for `Linear`, `ConvNet`, `LSTM`,
//! `Sequential`, and `SlimmableContainer`.

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

use libm::{sqrtf, tanhf};

use super::{
    a2_planar::{A2_FULL_CHANNELS, A2_LITE_CHANNELS, A2PlanarWaveNet, detect_a2_channels},
    activations::{NamActivation, exact_sigmoid},
    layers::{Conv1dConfig, NamConv1d, NamConv1x1, PlanarRing, simd_mac_plane},
    schema::{
        ConvNetConfigJson, LinearConfigJson, LstmConfigJson, NAM_UNKNOWN_EXPECTED_SAMPLE_RATE,
        NamDocumentJson, NamError, NamMetadata, NamWeightCursor, SequentialConfigJson,
        SlimmableContainerConfigJson,
    },
    wavenet::{GenericWaveNet, SlimmableWaveNet},
};

const LSTM_PREWARM_SECONDS: f64 = 0.5;
const LSTM_GATE_MULTIPLIER: usize = 4;

/// Parsed, self-contained executable `.nam` DSP graph supporting all 6 official architectures.
#[derive(Debug, Clone)]
pub struct NamDspModel {
    expected_sample_rate: f64,
    metadata: NamMetadata,
    architecture: &'static str,
    inner: NamDspInner,
}

#[derive(Debug, Clone)]
enum NamDspInner {
    Linear(LinearModel),
    ConvNet(ConvNetModel),
    Lstm(LstmModel),
    WaveNetGeneric(Box<GenericWaveNet>),
    WaveNetA2Lite(Box<A2PlanarWaveNet<A2_LITE_CHANNELS>>),
    WaveNetA2Full(Box<A2PlanarWaveNet<A2_FULL_CHANNELS>>),
    WaveNetSlimmable(Box<SlimmableWaveNet>),
    SlimmableContainer(SlimmableContainerModel),
    Sequential(SequentialModel),
}

impl NamDspModel {
    /// Parses UTF-8 `.nam` JSON text into a compiled, prewarm-ready [`NamDspModel`].
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if JSON parsing, version validation, architecture validation,
    /// or weight deserialization fails.
    pub fn from_json_str(json_str: &str, max_block: usize) -> Result<Self, NamError> {
        let doc = NamDocumentJson::parse_str(json_str)?;
        Self::from_document(&doc, max_block)
    }

    /// Compiles an already-parsed [`NamDocumentJson`].
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if architecture configuration or weight counts are invalid.
    pub fn from_document(doc: &NamDocumentJson, max_block: usize) -> Result<Self, NamError> {
        let expected_sr = doc.expected_sample_rate();
        let architecture = doc.architecture_name();
        let block = max_block.max(1);
        let (metadata, inner) = match doc {
            NamDocumentJson::Linear {
                metadata,
                weights,
                config,
                ..
            } => (
                metadata
                    .clone()
                    .map_or_else(NamMetadata::default, |m| m.into_runtime()),
                NamDspInner::Linear(LinearModel::from_json(config, weights, expected_sr, block)?),
            ),
            NamDocumentJson::ConvNet {
                metadata,
                weights,
                config,
                ..
            } => (
                metadata
                    .clone()
                    .map_or_else(NamMetadata::default, |m| m.into_runtime()),
                NamDspInner::ConvNet(ConvNetModel::from_json(config, weights, block)?),
            ),
            NamDocumentJson::Lstm {
                metadata,
                weights,
                config,
                ..
            } => (
                metadata
                    .clone()
                    .map_or_else(NamMetadata::default, |m| m.into_runtime()),
                NamDspInner::Lstm(LstmModel::from_json(config, weights, expected_sr)?),
            ),
            NamDocumentJson::WaveNet {
                metadata,
                weights,
                config,
                ..
            } => {
                let meta = metadata
                    .clone()
                    .map_or_else(NamMetadata::default, |m| m.into_runtime());
                let inner = if SlimmableWaveNet::is_slimmable(config) {
                    NamDspInner::WaveNetSlimmable(Box::new(SlimmableWaveNet::from_json(
                        config,
                        weights,
                        expected_sr,
                        block,
                    )?))
                } else if let Some(a2_ch) = detect_a2_channels(config) {
                    if a2_ch == A2_LITE_CHANNELS {
                        NamDspInner::WaveNetA2Lite(Box::new(A2PlanarWaveNet::from_weights(
                            weights, block,
                        )?))
                    } else {
                        NamDspInner::WaveNetA2Full(Box::new(A2PlanarWaveNet::from_weights(
                            weights, block,
                        )?))
                    }
                } else {
                    NamDspInner::WaveNetGeneric(Box::new(GenericWaveNet::from_json(
                        config,
                        weights,
                        expected_sr,
                        block,
                    )?))
                };
                (meta, inner)
            }
            NamDocumentJson::SlimmableContainer {
                metadata,
                weights,
                config,
                ..
            } => (
                metadata
                    .clone()
                    .map_or_else(NamMetadata::default, |m| m.into_runtime()),
                NamDspInner::SlimmableContainer(SlimmableContainerModel::from_json(
                    config, weights, block,
                )?),
            ),
            NamDocumentJson::Sequential {
                metadata,
                weights,
                config,
                ..
            } => (
                metadata
                    .clone()
                    .map_or_else(NamMetadata::default, |m| m.into_runtime()),
                NamDspInner::Sequential(SequentialModel::from_json(
                    config,
                    weights,
                    expected_sr,
                    block,
                )?),
            ),
        };
        Ok(Self {
            expected_sample_rate: expected_sr,
            metadata,
            architecture,
            inner,
        })
    }

    /// Declared training sample rate in Hz, or [`NAM_UNKNOWN_EXPECTED_SAMPLE_RATE`] (`-1.0`).
    #[inline]
    #[must_use]
    pub const fn expected_sample_rate(&self) -> f64 {
        self.expected_sample_rate
    }

    /// Parsed metadata block.
    #[inline]
    #[must_use]
    pub const fn metadata(&self) -> &NamMetadata {
        &self.metadata
    }

    /// Architecture identifier string (`"WaveNet"`, `"LSTM"`, `"ConvNet"`, `"Linear"`, etc.).
    #[inline]
    #[must_use]
    pub const fn architecture_name(&self) -> &'static str {
        self.architecture
    }

    /// Number of input audio channels expected by this model.
    #[must_use]
    pub fn in_channels(&self) -> usize {
        match &self.inner {
            NamDspInner::Linear(m) => m.in_channels,
            NamDspInner::ConvNet(m) => m.in_channels,
            NamDspInner::Lstm(m) => m.in_channels,
            NamDspInner::WaveNetGeneric(m) => m.in_channels(),
            NamDspInner::WaveNetA2Lite(_)
            | NamDspInner::WaveNetA2Full(_)
            | NamDspInner::SlimmableContainer(_) => 1,
            NamDspInner::WaveNetSlimmable(m) => m.in_channels(),
            NamDspInner::Sequential(m) => m.in_channels,
        }
    }

    /// Number of output audio channels produced by this model.
    #[must_use]
    pub fn out_channels(&self) -> usize {
        match &self.inner {
            NamDspInner::Linear(m) => m.out_channels,
            NamDspInner::ConvNet(m) => m.out_channels,
            NamDspInner::Lstm(m) => m.out_channels,
            NamDspInner::WaveNetGeneric(m) => m.out_channels(),
            NamDspInner::WaveNetA2Lite(_)
            | NamDspInner::WaveNetA2Full(_)
            | NamDspInner::SlimmableContainer(_) => 1,
            NamDspInner::WaveNetSlimmable(m) => m.out_channels(),
            NamDspInner::Sequential(m) => m.out_channels,
        }
    }

    /// Returns `true` for pure-convolutional architectures eligible for phase-interleaved oversampling.
    #[must_use]
    pub fn supports_phase_interleaved_oversampling(&self) -> bool {
        match &self.inner {
            NamDspInner::Linear(_)
            | NamDspInner::ConvNet(_)
            | NamDspInner::WaveNetGeneric(_)
            | NamDspInner::WaveNetA2Lite(_)
            | NamDspInner::WaveNetA2Full(_)
            | NamDspInner::WaveNetSlimmable(_) => true,
            NamDspInner::Lstm(_) => false,
            NamDspInner::SlimmableContainer(c) => c
                .submodels
                .iter()
                .all(|(_, m)| m.supports_phase_interleaved_oversampling()),
            NamDspInner::Sequential(s) => s
                .models
                .iter()
                .all(Self::supports_phase_interleaved_oversampling),
        }
    }

    /// Returns `true` when this model natively supports arbitrary host sample rates (`Linear`).
    #[must_use]
    pub fn supports_arbitrary_sample_rate(&self) -> bool {
        matches!(self.inner, NamDspInner::Linear(_)) && self.expected_sample_rate > 0.0
    }

    /// Number of silence prewarm samples required by this model.
    #[must_use]
    pub fn prewarm_samples(&self) -> usize {
        match &self.inner {
            NamDspInner::Linear(m) => m.active_receptive_field(),
            NamDspInner::ConvNet(m) => m.prewarm_samples(),
            NamDspInner::Lstm(m) => m.prewarm_samples(),
            NamDspInner::WaveNetGeneric(m) => m.prewarm_samples(),
            NamDspInner::WaveNetA2Lite(_) | NamDspInner::WaveNetA2Full(_) => {
                super::a2_planar::A2_PREWARM_SAMPLES
            }
            NamDspInner::WaveNetSlimmable(m) => m.prewarm_samples(),
            NamDspInner::SlimmableContainer(m) => m.prewarm_samples(),
            NamDspInner::Sequential(m) => m.prewarm_samples(),
        }
    }

    /// Prepares internal scratch/rings for `sample_rate` and `max_block`, then prewarms.
    pub fn prepare_and_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        match &mut self.inner {
            NamDspInner::Linear(m) => m.prepare(sample_rate, max_block),
            NamDspInner::ConvNet(m) => m.prepare_and_prewarm(max_block),
            NamDspInner::Lstm(m) => m.prewarm(),
            NamDspInner::WaveNetGeneric(m) => m.prepare_and_prewarm(sample_rate, max_block),
            NamDspInner::WaveNetA2Lite(m) => m.prepare_and_prewarm(max_block),
            NamDspInner::WaveNetA2Full(m) => m.prepare_and_prewarm(max_block),
            NamDspInner::WaveNetSlimmable(m) => m.prepare_and_prewarm(sample_rate, max_block),
            NamDspInner::SlimmableContainer(m) => m.prepare_and_prewarm(sample_rate, max_block),
            NamDspInner::Sequential(m) => m.prepare_and_prewarm(sample_rate, max_block),
        }
    }

    /// Prepares internal rings without running silence prewarm (used by parent `Sequential`/`WaveNet`).
    pub fn prepare_without_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        match &mut self.inner {
            NamDspInner::Linear(m) => m.prepare(sample_rate, max_block),
            NamDspInner::ConvNet(m) => m.prepare_only(max_block),
            NamDspInner::Lstm(_) => {}
            NamDspInner::WaveNetGeneric(m) => m.reset_only(sample_rate, max_block),
            NamDspInner::WaveNetA2Lite(m) => {
                m.prepare_and_prewarm(max_block);
            }
            NamDspInner::WaveNetA2Full(m) => {
                m.prepare_and_prewarm(max_block);
            }
            NamDspInner::WaveNetSlimmable(m) => m.reset_only(sample_rate, max_block),
            NamDspInner::SlimmableContainer(m) => m.prepare_without_prewarm(sample_rate, max_block),
            NamDspInner::Sequential(m) => m.prepare_without_prewarm(sample_rate, max_block),
        }
    }

    /// Updates slimmable quality parameter `size` in `[0.0, 1.0]` with zero RT heap allocation.
    pub fn set_slimmable_size(&mut self, size: f32) {
        match &mut self.inner {
            NamDspInner::WaveNetSlimmable(m) => m.set_slimmable_size(size),
            NamDspInner::SlimmableContainer(m) => m.set_slimmable_size(size),
            NamDspInner::Sequential(m) => {
                for child in &mut m.models {
                    child.set_slimmable_size(size);
                }
            }
            NamDspInner::Linear(_)
            | NamDspInner::ConvNet(_)
            | NamDspInner::Lstm(_)
            | NamDspInner::WaveNetGeneric(_)
            | NamDspInner::WaveNetA2Lite(_)
            | NamDspInner::WaveNetA2Full(_) => {}
        }
    }

    /// Processes a mono slice directly without caller planar staging (zero RT allocations).
    pub fn process_mono(&mut self, input: &[f32], output: &mut [f32]) {
        let frames = input.len().min(output.len());
        match &mut self.inner {
            NamDspInner::WaveNetA2Lite(m) => {
                m.process_mono(&input[..frames], &mut output[..frames]);
            }
            NamDspInner::WaveNetA2Full(m) => {
                m.process_mono(&input[..frames], &mut output[..frames]);
            }
            _ => self.process_planar(input, frames, output, frames, frames),
        }
    }

    /// Processes planar channel-major `input` (`in_ch × in_stride`) into `output` (`out_ch × out_stride`).
    pub fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        match &mut self.inner {
            NamDspInner::Linear(m) => {
                m.process_planar(input, in_stride, output, out_stride, frames);
            }
            NamDspInner::ConvNet(m) => {
                m.process_planar(input, in_stride, output, out_stride, frames);
            }
            NamDspInner::Lstm(m) => {
                m.process_planar(input, in_stride, output, out_stride, frames);
            }
            NamDspInner::WaveNetGeneric(m) => {
                m.process_planar(input, in_stride, output, out_stride, frames);
            }
            NamDspInner::WaveNetA2Lite(m) => {
                m.process_mono(&input[..frames], &mut output[..frames]);
            }
            NamDspInner::WaveNetA2Full(m) => {
                m.process_mono(&input[..frames], &mut output[..frames]);
            }
            NamDspInner::WaveNetSlimmable(m) => {
                m.process_planar(input, in_stride, output, out_stride, frames);
            }
            NamDspInner::SlimmableContainer(m) => {
                m.process_planar(input, in_stride, output, out_stride, frames);
            }
            NamDspInner::Sequential(m) => {
                m.process_planar(input, in_stride, output, out_stride, frames);
            }
        }
    }
}

/// Finite impulse response (`Linear`) model matching `NeuralAmpModelerCore/NAM/linear.cpp`.
#[derive(Debug, Clone)]
struct LinearModel {
    in_channels: usize,
    out_channels: usize,
    training_sr: f64,
    active_sr: f64,
    original_kernels: Vec<Vec<f32>>,
    active_kernels: Vec<Vec<f32>>,
    biases: Vec<f32>,
    ring: PlanarRing,
}

impl LinearModel {
    fn from_json(
        cfg: &LinearConfigJson,
        weights: &[f32],
        expected_sr: f64,
        max_block: usize,
    ) -> Result<Self, NamError> {
        let ic = cfg.in_channels;
        let oc = cfg.out_channels;
        let rf = cfg.receptive_field;
        if ic == 0 || oc == 0 || rf == 0 {
            return Err(NamError::InvalidConfig(format!(
                "Linear: invalid dimensions in={ic} out={oc} rf={rf}"
            )));
        }
        if ic != oc && ic != 1 && oc != 1 {
            return Err(NamError::InvalidConfig(format!(
                "Linear: requires in==out or in==1 or out==1, got {ic}->{oc}"
            )));
        }
        let num_kernels = if ic == oc { 1 } else { ic.max(oc) };
        let num_biases = if ic == oc { 1 } else { oc };
        let mut cursor = NamWeightCursor::new(weights)?;
        let mut original_kernels = Vec::with_capacity(num_kernels);
        for _ in 0..num_kernels {
            original_kernels.push(cursor.take_slice(rf, "linear.kernel")?.to_vec());
        }
        let biases = if cfg.bias {
            cursor.take_slice(num_biases, "linear.bias")?.to_vec()
        } else {
            vec![0.0_f32; num_biases]
        };
        cursor.finish("linear")?;
        let active_kernels = original_kernels.clone();
        Ok(Self {
            in_channels: ic,
            out_channels: oc,
            training_sr: expected_sr,
            active_sr: expected_sr,
            original_kernels,
            active_kernels,
            biases,
            ring: PlanarRing::new(ic, rf - 1, max_block),
        })
    }

    fn active_receptive_field(&self) -> usize {
        self.active_kernels.first().map_or(1, Vec::len)
    }

    fn prepare(&mut self, sample_rate: f64, max_block: usize) {
        if self.training_sr > 0.0
            && sample_rate.is_finite()
            && sample_rate > 0.0
            && (sample_rate - self.active_sr).abs() > 1.0e-3
        {
            if (sample_rate - self.training_sr).abs() <= 1.0e-3 {
                self.active_kernels = self.original_kernels.clone();
            } else {
                self.active_kernels = self
                    .original_kernels
                    .iter()
                    .map(|ir| resample_ir_catmull_rom(ir, self.training_sr, sample_rate))
                    .collect();
            }
            self.active_sr = sample_rate;
            let lookback = self.active_receptive_field().saturating_sub(1);
            self.ring = PlanarRing::new(self.in_channels, lookback, max_block);
        } else {
            self.ring.prepare(max_block);
        }
    }

    fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        self.ring.push_planar(input, in_stride, frames);
        let rf = self.active_receptive_field();
        if self.in_channels == self.out_channels {
            let kernel = &self.active_kernels[0];
            let bias = self.biases[0];
            for ch in 0..self.out_channels {
                let dst = &mut output[ch * out_stride..ch * out_stride + frames];
                dst.fill(bias);
                for (lag, &h) in kernel.iter().enumerate().take(rf) {
                    let src = self.ring.read_lagged_plane(ch, lag, frames);
                    simd_mac_plane(dst, src, h);
                }
            }
        } else if self.in_channels == 1 {
            for ch in 0..self.out_channels {
                let kernel = &self.active_kernels[ch];
                let dst = &mut output[ch * out_stride..ch * out_stride + frames];
                dst.fill(self.biases[ch]);
                for (lag, &h) in kernel.iter().enumerate().take(rf) {
                    let src = self.ring.read_lagged_plane(0, lag, frames);
                    simd_mac_plane(dst, src, h);
                }
            }
        } else {
            let dst = &mut output[..frames];
            dst.fill(self.biases[0]);
            for ci in 0..self.in_channels {
                let kernel = &self.active_kernels[ci];
                for (lag, &h) in kernel.iter().enumerate().take(rf) {
                    let src = self.ring.read_lagged_plane(ci, lag, frames);
                    simd_mac_plane(dst, src, h);
                }
            }
        }
        self.ring.advance(frames);
    }
}

/// Catmull-Rom cubic IR resampler matching `NeuralAmpModelerCore/NAM/linear.cpp:46-72`.
fn resample_ir_catmull_rom(ir: &[f32], orig_sr: f64, target_sr: f64) -> Vec<f32> {
    if ir.is_empty() {
        return Vec::new();
    }
    let ratio = orig_sr / target_sr;
    let out_len = (libm::ceil((ir.len() as f64) * (target_sr / orig_sr)) as usize).max(1);
    let gain = ratio as f32;
    let sample_at = |idx: isize| -> f32 {
        if idx < 0 || idx >= ir.len() as isize {
            0.0
        } else {
            ir[idx as usize]
        }
    };
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = (i as f64) * ratio;
        let idx = libm::floor(pos) as isize;
        let t = (pos - idx as f64) as f32;
        let p0 = sample_at(idx - 1);
        let p1 = sample_at(idx);
        let p2 = sample_at(idx + 1);
        let p3 = sample_at(idx + 2);
        let t2 = t * t;
        let t3 = t2 * t;
        let interp = 0.5
            * ((2.0 * p1)
                + (-p0 + p2) * t
                + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
        out.push(interp * gain);
    }
    out
}

#[derive(Debug, Clone)]
struct ConvNetBlock {
    conv: NamConv1d,
    bn_scale_loc: Option<(Vec<f32>, Vec<f32>)>,
}

/// Dilated `ConvNet` matching `NeuralAmpModelerCore/NAM/convnet.cpp`.
#[derive(Debug, Clone)]
struct ConvNetModel {
    in_channels: usize,
    out_channels: usize,
    channels: usize,
    activation: NamActivation,
    blocks: Vec<ConvNetBlock>,
    head: NamConv1x1,
    buf_a: Vec<f32>,
    buf_b: Vec<f32>,
    stride: usize,
}

impl ConvNetModel {
    fn from_json(
        cfg: &ConvNetConfigJson,
        weights: &[f32],
        max_block: usize,
    ) -> Result<Self, NamError> {
        if cfg.channels == 0 || cfg.in_channels == 0 || cfg.out_channels == 0 {
            return Err(NamError::InvalidConfig(String::from(
                "ConvNet: channels, in_channels, and out_channels must be >= 1",
            )));
        }
        let activation = NamActivation::from_json(&cfg.activation, cfg.channels)?;
        let mut cursor = NamWeightCursor::new(weights)?;
        let mut blocks = Vec::with_capacity(cfg.dilations.len());

        for (i, &dilation) in cfg.dilations.iter().enumerate() {
            let cin = if i == 0 {
                cfg.in_channels
            } else {
                cfg.channels
            };
            let conv = NamConv1d::from_cursor(
                Conv1dConfig {
                    in_channels: cin,
                    out_channels: cfg.channels,
                    kernel_size: 2,
                    has_bias: !cfg.batchnorm,
                    dilation,
                    groups: cfg.groups,
                },
                max_block,
                &mut cursor,
                &format!("convnet.block[{i}].conv"),
            )?;
            let bn_scale_loc = if cfg.batchnorm {
                let c = cfg.channels;
                let mean = cursor.take_slice(c, "convnet.bn.mean")?;
                let var = cursor.take_slice(c, "convnet.bn.var")?;
                let gamma = cursor.take_slice(c, "convnet.bn.weight")?;
                let beta = cursor.take_slice(c, "convnet.bn.bias")?;
                let eps = cursor.next_f32("convnet.bn.eps")?;
                let mut scale = Vec::with_capacity(c);
                let mut loc = Vec::with_capacity(c);
                for ch in 0..c {
                    let s = gamma[ch] / sqrtf(eps + var[ch]);
                    scale.push(s);
                    loc.push(beta[ch] - s * mean[ch]);
                }
                Some((scale, loc))
            } else {
                None
            };
            blocks.push(ConvNetBlock { conv, bn_scale_loc });
        }

        let head = NamConv1x1::from_cursor(
            cfg.channels,
            cfg.out_channels,
            true,
            1,
            &mut cursor,
            "convnet.head",
        )?;
        cursor.finish("convnet")?;

        let stride = max_block.max(1);
        Ok(Self {
            in_channels: cfg.in_channels,
            out_channels: cfg.out_channels,
            channels: cfg.channels,
            activation,
            blocks,
            head,
            buf_a: vec![0.0_f32; cfg.channels * stride],
            buf_b: vec![0.0_f32; cfg.channels * stride],
            stride,
        })
    }

    fn prewarm_samples(&self) -> usize {
        1 + self.blocks.iter().map(|b| b.conv.lookback()).sum::<usize>()
    }

    fn prepare_only(&mut self, max_block: usize) {
        let s = max_block.max(1);
        if self.stride < s {
            self.stride = s;
            self.buf_a.resize(self.channels * s, 0.0);
            self.buf_b.resize(self.channels * s, 0.0);
        }
        for b in &mut self.blocks {
            b.conv.prepare(s);
        }
    }

    fn prepare_and_prewarm(&mut self, max_block: usize) {
        self.prepare_only(max_block);
        let chunk = 64_usize.min(self.stride).max(1);
        let zeros = vec![0.0_f32; self.in_channels * chunk];
        let mut sink = vec![0.0_f32; self.out_channels * chunk];
        let mut remaining = self.prewarm_samples();
        while remaining > 0 {
            let n = remaining.min(chunk);
            self.process_planar(&zeros, chunk, &mut sink, chunk, n);
            remaining -= n;
        }
    }

    fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        let s = self.stride;
        for (i, block) in self.blocks.iter_mut().enumerate() {
            if i == 0 {
                block
                    .conv
                    .process(input, in_stride, &mut self.buf_a, s, frames);
            } else {
                block
                    .conv
                    .process(&self.buf_b, s, &mut self.buf_a, s, frames);
            }
            if let Some((scale, loc)) = &block.bn_scale_loc {
                for ch in 0..self.channels {
                    let row = &mut self.buf_a[ch * s..ch * s + frames];
                    let sc = scale[ch];
                    let lc = loc[ch];
                    for v in row {
                        *v = sc * *v + lc;
                    }
                }
            }
            for ch in 0..self.channels {
                self.activation
                    .apply_plane_in_place(ch, &mut self.buf_a[ch * s..ch * s + frames]);
            }
            core::mem::swap(&mut self.buf_a, &mut self.buf_b);
        }
        self.head
            .process(&self.buf_b, s, output, out_stride, frames);
    }
}

#[derive(Debug, Clone)]
struct LstmCell {
    input_size: usize,
    hidden_size: usize,
    w: Vec<f32>,
    b: Vec<f32>,
    xh: Vec<f32>,
    c: Vec<f32>,
    ifgo: Vec<f32>,
}

impl LstmCell {
    fn from_cursor(
        input_size: usize,
        hidden_size: usize,
        cursor: &mut NamWeightCursor<'_>,
        idx: usize,
    ) -> Result<Self, NamError> {
        let cols = input_size + hidden_size;
        let gates = LSTM_GATE_MULTIPLIER * hidden_size;
        let w = cursor
            .take_slice(gates * cols, &format!("lstm.layer[{idx}].w"))?
            .to_vec();
        let b = cursor
            .take_slice(gates, &format!("lstm.layer[{idx}].b"))?
            .to_vec();
        let h0 = cursor.take_slice(hidden_size, &format!("lstm.layer[{idx}].h0"))?;
        let c0 = cursor
            .take_slice(hidden_size, &format!("lstm.layer[{idx}].c0"))?
            .to_vec();
        let mut xh = vec![0.0_f32; cols];
        xh[input_size..cols].copy_from_slice(h0);
        Ok(Self {
            input_size,
            hidden_size,
            w,
            b,
            xh,
            c: c0,
            ifgo: vec![0.0_f32; gates],
        })
    }

    #[inline]
    fn step(&mut self, x: &[f32]) -> &[f32] {
        let d_in = self.input_size;
        let h = self.hidden_size;
        let cols = d_in + h;
        let gates = LSTM_GATE_MULTIPLIER * h;
        self.xh[..d_in].copy_from_slice(x);
        for row in 0..gates {
            let w_row = &self.w[row * cols..(row + 1) * cols];
            let mut acc = self.b[row];
            for (wv, xv) in w_row.iter().zip(&self.xh) {
                acc += *wv * *xv;
            }
            self.ifgo[row] = acc;
        }
        for k in 0..h {
            let i_g = exact_sigmoid(self.ifgo[k]);
            let f_g = exact_sigmoid(self.ifgo[h + k]);
            let g_g = tanhf(self.ifgo[2 * h + k]);
            let o_g = exact_sigmoid(self.ifgo[3 * h + k]);
            let c_new = f_g * self.c[k] + i_g * g_g;
            self.c[k] = c_new;
            self.xh[d_in + k] = o_g * tanhf(c_new);
        }
        &self.xh[d_in..cols]
    }
}

/// Multi-layer recurrent `LSTM` matching `NeuralAmpModelerCore/NAM/lstm.cpp`.
#[derive(Debug, Clone)]
struct LstmModel {
    in_channels: usize,
    out_channels: usize,
    expected_sr: f64,
    layers: Vec<LstmCell>,
    head_weight: Vec<f32>,
    head_bias: Vec<f32>,
    in_scratch: Vec<f32>,
    hidden_scratch: Vec<f32>,
}

impl LstmModel {
    fn from_json(
        cfg: &LstmConfigJson,
        weights: &[f32],
        expected_sr: f64,
    ) -> Result<Self, NamError> {
        if cfg.in_channels == 0 || cfg.out_channels == 0 {
            return Err(NamError::InvalidConfig(String::from(
                "LSTM: in_channels and out_channels must be >= 1",
            )));
        }
        let mut cursor = NamWeightCursor::new(weights)?;
        let mut layers = Vec::with_capacity(cfg.num_layers);
        for l in 0..cfg.num_layers {
            let d_in = if l == 0 {
                cfg.input_size
            } else {
                cfg.hidden_size
            };
            layers.push(LstmCell::from_cursor(
                d_in,
                cfg.hidden_size,
                &mut cursor,
                l,
            )?);
        }
        let head_weight = cursor
            .take_slice(cfg.out_channels * cfg.hidden_size, "lstm.head_weight")?
            .to_vec();
        let head_bias = cursor
            .take_slice(cfg.out_channels, "lstm.head_bias")?
            .to_vec();
        cursor.finish("lstm")?;
        Ok(Self {
            in_channels: cfg.in_channels,
            out_channels: cfg.out_channels,
            expected_sr,
            layers,
            head_weight,
            head_bias,
            in_scratch: vec![0.0_f32; cfg.input_size.max(cfg.in_channels)],
            hidden_scratch: vec![0.0_f32; cfg.hidden_size],
        })
    }

    fn prewarm_samples(&self) -> usize {
        if self.expected_sr <= 0.0 || !self.expected_sr.is_finite() {
            return 1;
        }
        let r = (LSTM_PREWARM_SECONDS * self.expected_sr) as isize;
        if r <= 0 { 1 } else { r as usize }
    }

    fn prewarm(&mut self) {
        let chunk = 64_usize;
        let zeros = vec![0.0_f32; self.in_channels * chunk];
        let mut sink = vec![0.0_f32; self.out_channels * chunk];
        let mut remaining = self.prewarm_samples();
        while remaining > 0 {
            let n = remaining.min(chunk);
            self.process_planar(&zeros, chunk, &mut sink, chunk, n);
            remaining -= n;
        }
    }

    fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        if self.layers.is_empty() {
            let shared = self.in_channels.min(self.out_channels);
            for ch in 0..shared {
                output[ch * out_stride..ch * out_stride + frames]
                    .copy_from_slice(&input[ch * in_stride..ch * in_stride + frames]);
            }
            for ch in shared..self.out_channels {
                output[ch * out_stride..ch * out_stride + frames].fill(0.0);
            }
            return;
        }
        let h_size = self.hidden_scratch.len();
        let d_in0 = self.layers[0].input_size;
        for t in 0..frames {
            for ch in 0..d_in0.min(self.in_channels) {
                self.in_scratch[ch] = input[ch * in_stride + t];
            }
            for (l_idx, layer) in self.layers.iter_mut().enumerate() {
                let h_out = if l_idx == 0 {
                    layer.step(&self.in_scratch[..d_in0])
                } else {
                    layer.step(&self.hidden_scratch)
                };
                self.hidden_scratch.copy_from_slice(h_out);
            }
            for co in 0..self.out_channels {
                let w_row = &self.head_weight[co * h_size..(co + 1) * h_size];
                let mut acc = self.head_bias[co];
                for (w, h) in w_row.iter().zip(&self.hidden_scratch) {
                    acc += *w * *h;
                }
                output[co * out_stride + t] = acc;
            }
        }
    }
}

/// Quality-tiered `SlimmableContainer` matching `NeuralAmpModelerCore/NAM/container.cpp`.
#[derive(Debug, Clone)]
struct SlimmableContainerModel {
    submodels: Vec<(f64, NamDspModel)>,
    active_index: usize,
}

impl SlimmableContainerModel {
    fn from_json(
        cfg: &SlimmableContainerConfigJson,
        weights: &[f32],
        max_block: usize,
    ) -> Result<Self, NamError> {
        if !weights.is_empty() {
            return Err(NamError::WeightCountMismatch {
                context: String::from("SlimmableContainer"),
                expected: 0,
                actual: weights.len(),
            });
        }
        if cfg.submodels.is_empty() {
            return Err(NamError::InvalidConfig(String::from(
                "SlimmableContainer.submodels must be non-empty",
            )));
        }
        let mut submodels = Vec::with_capacity(cfg.submodels.len());
        let mut prev_max = f64::NEG_INFINITY;
        for entry in &cfg.submodels {
            if !entry.max_value.is_finite() || entry.max_value <= prev_max {
                return Err(NamError::InvalidConfig(String::from(
                    "SlimmableContainer.submodels max_value must be strictly ascending",
                )));
            }
            prev_max = entry.max_value;
            let model = NamDspModel::from_document(&entry.model, max_block)?;
            submodels.push((entry.max_value, model));
        }
        if prev_max < 1.0 {
            return Err(NamError::InvalidConfig(format!(
                "SlimmableContainer last max_value ({prev_max}) must be >= 1.0"
            )));
        }
        let active_index = submodels.len() - 1;
        Ok(Self {
            submodels,
            active_index,
        })
    }

    fn set_slimmable_size(&mut self, val: f32) {
        let v = f64::from(val);
        for (idx, (max_val, _)) in self.submodels.iter().enumerate() {
            if v < *max_val {
                self.active_index = idx;
                return;
            }
        }
        self.active_index = self.submodels.len().saturating_sub(1);
    }

    fn prewarm_samples(&self) -> usize {
        self.submodels[self.active_index].1.prewarm_samples()
    }

    fn prepare_and_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        for (_, m) in &mut self.submodels {
            m.prepare_and_prewarm(sample_rate, max_block);
        }
    }

    fn prepare_without_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        for (_, m) in &mut self.submodels {
            m.prepare_without_prewarm(sample_rate, max_block);
        }
    }

    fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        self.submodels[self.active_index]
            .1
            .process_planar(input, in_stride, output, out_stride, frames);
    }
}

/// Chained `Sequential` container matching `NeuralAmpModelerCore/NAM/sequential.cpp`.
#[derive(Debug, Clone)]
struct SequentialModel {
    in_channels: usize,
    out_channels: usize,
    models: Vec<NamDspModel>,
    buf_a: Vec<f32>,
    buf_b: Vec<f32>,
    stride: usize,
}

impl SequentialModel {
    fn from_json(
        cfg: &SequentialConfigJson,
        weights: &[f32],
        expected_sr: f64,
        max_block: usize,
    ) -> Result<Self, NamError> {
        if !weights.is_empty() {
            return Err(NamError::WeightCountMismatch {
                context: String::from("Sequential"),
                expected: 0,
                actual: weights.len(),
            });
        }
        if cfg.models.is_empty() {
            return Err(NamError::InvalidConfig(String::from(
                "Sequential.models must be non-empty",
            )));
        }
        let mut models: Vec<NamDspModel> = Vec::with_capacity(cfg.models.len());
        let mut max_ch = 1_usize;
        let mut ref_sr = expected_sr;
        for (i, doc) in cfg.models.iter().enumerate() {
            let m = NamDspModel::from_document(doc, max_block)?;
            if i > 0 {
                let prev_out = models[i - 1].out_channels();
                if prev_out != m.in_channels() {
                    return Err(NamError::InvalidConfig(format!(
                        "Sequential stage {i}: in_channels {} != prev out_channels {prev_out}",
                        m.in_channels()
                    )));
                }
            }
            if m.expected_sample_rate() > 0.0 {
                if ref_sr > 0.0 && (ref_sr - m.expected_sample_rate()).abs() > 1.0e-3 {
                    return Err(NamError::InvalidConfig(format!(
                        "Sequential stage {i}: sample_rate {} != {ref_sr}",
                        m.expected_sample_rate()
                    )));
                }
                ref_sr = m.expected_sample_rate();
            }
            max_ch = max_ch.max(m.in_channels()).max(m.out_channels());
            models.push(m);
        }
        let in_channels = models[0].in_channels();
        let out_channels = models.last().map_or(in_channels, NamDspModel::out_channels);
        let stride = max_block.max(1);
        Ok(Self {
            in_channels,
            out_channels,
            models,
            buf_a: vec![0.0_f32; max_ch * stride],
            buf_b: vec![0.0_f32; max_ch * stride],
            stride,
        })
    }

    fn prewarm_samples(&self) -> usize {
        self.models.iter().map(NamDspModel::prewarm_samples).sum()
    }

    fn prepare_without_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        let s = max_block.max(1);
        if self.stride < s {
            let max_ch = self.buf_a.len() / self.stride.max(1);
            self.stride = s;
            self.buf_a.resize(max_ch * s, 0.0);
            self.buf_b.resize(max_ch * s, 0.0);
        }
        for m in &mut self.models {
            m.prepare_without_prewarm(sample_rate, s);
        }
    }

    fn prepare_and_prewarm(&mut self, sample_rate: f64, max_block: usize) {
        self.prepare_without_prewarm(sample_rate, max_block);
        let chunk = 64_usize.min(self.stride).max(1);
        let zeros = vec![0.0_f32; self.in_channels * chunk];
        let mut sink = vec![0.0_f32; self.out_channels * chunk];
        let mut remaining = self.prewarm_samples();
        while remaining > 0 {
            let n = remaining.min(chunk);
            self.process_planar(&zeros, chunk, &mut sink, chunk, n);
            remaining -= n;
        }
    }

    fn process_planar(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        let total = self.models.len();
        if total == 1 {
            self.models[0].process_planar(input, in_stride, output, out_stride, frames);
            return;
        }
        let s = self.stride;
        for (i, m) in self.models.iter_mut().enumerate() {
            if i == 0 {
                m.process_planar(input, in_stride, &mut self.buf_a, s, frames);
            } else if i + 1 == total {
                m.process_planar(&self.buf_a, s, output, out_stride, frames);
            } else {
                m.process_planar(&self.buf_a, s, &mut self.buf_b, s, frames);
                core::mem::swap(&mut self.buf_a, &mut self.buf_b);
            }
        }
    }
}

/// Checks if a `.nam` expected sample rate is known (`> 0`).
#[inline]
#[must_use]
pub fn has_known_sample_rate(rate: f64) -> bool {
    rate.is_finite() && rate > 0.0 && (rate - NAM_UNKNOWN_EXPECTED_SAMPLE_RATE).abs() > 0.5
}
