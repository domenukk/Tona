//! First-party pure-Rust Neural Amp Modeler (`.nam`) DSP module (`no_std + alloc`, SIMD planar).
//!
//! Supports all 6 official `.nam` v0.5.0–v0.7.0 architectures (`Linear`, `ConvNet`, `LSTM`,
//! `WaveNet` A1 + A2 + `condition_dsp` + post-stack `Head` + all 8 `FiLM` hooks + gated/blended
//! activations, `SlimmableWavenet`, `SlimmableContainer`, and `Sequential`), plus a dedicated
//! `wide::f32x8` planar fast path for A2-Lite (`C = 3`) and A2-Full (`C = 8`).
//!
//! Wraps the model in a zero-RT-allocation signal chain matching `tone3000-plugin`:
//! input gain (`±24 dB`) → stereo-linked noise gate → dBu input calibration → host/model
//! sample-rate boundary resampling (0-latency bypass at matched rate) → HIIR polyphase half-band
//! oversampling (`1x/2x/4x/8x`) with phase-interleaved convolutional voices → mono or dual-mono
//! inference → `-18 dBFS` loudness normalization → 5 Hz first-order DC blocker → 3-band tone
//! stack (`150 Hz` / `425 Hz` / `1800 Hz`) → output gain (`±24 dB`) → dry/wet mix.

pub mod a2_planar;
pub mod activations;
pub mod architectures;
pub mod layers;
pub mod oversampler;
pub mod schema;
pub mod signal_chain;
pub mod wavenet;

#[cfg(test)]
mod tests;

use alloc::{
    boxed::Box,
    string::{String, ToString},
    sync::Arc,
    vec,
    vec::Vec,
};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};
use spin::Mutex;

pub use self::{
    architectures::NamDspModel,
    oversampler::{HiirChannelOversampler, MAX_OVERSAMPLE_FACTOR, OversampleFactor},
    schema::{
        NAM_DEFAULT_FALLBACK_SAMPLE_RATE, NAM_UNKNOWN_EXPECTED_SAMPLE_RATE, NamDocumentJson,
        NamError, NamMetadata, validate_nam_version,
    },
    signal_chain::{
        DC_BLOCKER_CUTOFF_HZ, DEFAULT_INPUT_CALIBRATION_DBU, DEFAULT_TARGET_LOUDNESS_DB,
        compute_input_calibration_gain, compute_loudness_normalization_gain, db_to_linear,
    },
};
use self::{
    architectures::has_known_sample_rate,
    signal_chain::{FirstOrderDcBlocker, ModelRateBoundary, NamInputNoiseGate, NamToneStack},
};
use crate::graph::{AudioBufferPool, ProcessContext};

/// Canonical string parameter key for `.nam` file path (matches `TonaRack` `PATCH_ASSET_PARAM_KEYS`).
pub const PARAM_MODEL_PATH: &str = "model_path";
/// Short string parameter alias for `.nam` file path.
pub const PARAM_MODEL: &str = "model";
/// Direct UTF-8 `.nam` JSON string parameter key for WASM / offline / embedded graph hydration.
pub const PARAM_NAM_JSON: &str = "nam_json";
/// Read-only string query key returning the loaded architecture name.
pub const PARAM_ARCHITECTURE: &str = "architecture";
/// Read-only string query key returning the loaded model metadata name.
pub const PARAM_MODEL_NAME: &str = "model_name";

const MAX_INSTANCE_BLOCK_SIZE: usize = 256;
const MAX_STEREO_VOICES: usize = 2;
const RETAINED_BUNDLE_SLOTS: usize = 8;
const PARAM_SMOOTH_ALPHA: f32 = 0.012;
const GAIN_MIN_DB: f32 = -24.0;
const GAIN_MAX_DB: f32 = 24.0;
const GATE_MIN_DB: f32 = -100.0;
const GATE_MAX_DB: f32 = 0.0;
const BASS_MAX_DB: f32 = 20.0;
const MID_MAX_DB: f32 = 15.0;
const TREBLE_MAX_DB: f32 = 10.0;
const DBU_LIMIT: f32 = 60.0;
const LOUDNESS_MIN_DB: f32 = -60.0;
const LOUDNESS_MAX_DB: f32 = 0.0;
const DC_BLOCKER_TAIL_SECS: f64 = 2.0;
const MAX_MODEL_SCRATCH_FRAMES: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    512
} else {
    4_096
};
const MAX_PHASE_INSTANCES: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    1
} else {
    MAX_OVERSAMPLE_FACTOR
};

/// Lightweight summary of a loaded `.nam` capture for UI readouts and diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NamModelSummary {
    /// Source file path (if provided).
    pub path: Option<String>,
    /// Architecture name (`"WaveNet"`, `"LSTM"`, `"ConvNet"`, `"Linear"`, etc.).
    pub architecture: String,
    /// Declared training sample rate (`-1.0` if omitted by v0.5.0 files).
    pub expected_sample_rate: f64,
    /// Input channel count.
    pub in_channels: usize,
    /// Output channel count.
    pub out_channels: usize,
    /// Extracted `.nam` metadata.
    pub metadata: NamMetadata,
}

/// Serializable state snapshot for [`NeuralAmpNode`] (used by `TonaRack` & patch bundles).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NeuralAmpState {
    /// Path or asset URI to the `.nam` capture file.
    pub model_path: Option<String>,
    /// Pre-model input gain in dB (`-24..=24`).
    pub input_gain: f32,
    /// Post-model output gain in dB (`-24..=24`).
    pub output_gain: f32,
    /// Input noise gate threshold in dB (`-100` disables).
    pub gate: f32,
    /// Low-shelf bass gain at `150 Hz` (`-20..=20 dB`).
    pub bass: f32,
    /// Peaking mid gain at `425 Hz` (`-15..=15 dB`).
    pub mid: f32,
    /// High-shelf treble gain at `1800 Hz` (`-10..=10 dB`).
    pub treble: f32,
    /// Loudness normalization toggle (`0` off, `1` on).
    pub normalize: f32,
    /// Target loudness level in dB (`-60..=0`, default `-18`).
    pub target_loudness: f32,
    /// Input dBu calibration toggle (`0` off, `1` on).
    pub calibrate: f32,
    /// Interface 0 dBFS peak level in dBu (`-60..=60`, default `12`).
    pub input_dbu: f32,
    /// Oversampling step index (`0=1x, 1=2x, 2=4x, 3=8x`).
    pub oversample: f32,
    /// Stereo voice mode (`0=Mono, 1=Dual-Mono`).
    pub stereo_mode: f32,
    /// Slimmable quality tier (`0=Lite .. 1=Full`).
    pub quality: f32,
    /// First-order 5 Hz DC blocker toggle (`0` off, `1` on).
    pub dc_block: f32,
    /// Dry/wet mix (`0=Dry .. 1=Wet`).
    pub mix: f32,
}

impl Default for NeuralAmpState {
    fn default() -> Self {
        Self {
            model_path: None,
            input_gain: 0.0,
            output_gain: 0.0,
            gate: GATE_MIN_DB,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            normalize: 1.0,
            target_loudness: DEFAULT_TARGET_LOUDNESS_DB,
            calibrate: 0.0,
            input_dbu: DEFAULT_INPUT_CALIBRATION_DBU,
            oversample: 0.0,
            stereo_mode: 0.0,
            quality: 1.0,
            dc_block: 1.0,
            mix: 1.0,
        }
    }
}

/// Pre-compiled, pre-warmed `.nam` runtime bundle swapped onto the audio thread with zero RT alloc.
#[derive(Debug)]
pub struct PreparedNamBundle {
    summary: NamModelSummary,
    effective_model_sr: f64,
    phase_interleaved_capable: bool,
    /// Indexed as `[voice * phase_stride + phase]`.
    instances: Vec<NamDspModel>,
    phase_stride: usize,
    last_quality: f32,
    /// Pre-allocated sample-rate boundary for `host_sr <-> effective_model_sr`.
    rate_boundary: Box<ModelRateBoundary>,
    /// Deinterleave / reinterleave phase scratch (`<= MAX_INSTANCE_BLOCK_SIZE`).
    phase_in_scratch: Vec<f32>,
    phase_out_scratch: Vec<f32>,
    os_l_scratch: Vec<f32>,
    os_r_scratch: Vec<f32>,
    model_l_scratch: Vec<f32>,
    model_r_scratch: Vec<f32>,
}

impl PreparedNamBundle {
    /// Compiles and pre-warms a `.nam` JSON string off the audio thread.
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if JSON parsing, version validation, architecture checks,
    /// or weight parsing fails.
    pub fn compile(
        path: Option<String>,
        json_str: &str,
        host_sample_rate: f64,
        max_host_frames: usize,
    ) -> Result<Self, NamError> {
        let mut template = NamDspModel::from_json_str(json_str, MAX_INSTANCE_BLOCK_SIZE)?;
        let declared_sr = template.expected_sample_rate();
        let effective_model_sr = if template.supports_arbitrary_sample_rate() {
            host_sample_rate
        } else if has_known_sample_rate(declared_sr) {
            declared_sr
        } else {
            NAM_DEFAULT_FALLBACK_SAMPLE_RATE
        };

        template.prepare_and_prewarm(effective_model_sr, MAX_INSTANCE_BLOCK_SIZE);
        let phase_interleaved_capable = template.supports_phase_interleaved_oversampling();
        let phase_stride = if phase_interleaved_capable {
            MAX_PHASE_INSTANCES
        } else {
            1
        };
        let summary = NamModelSummary {
            path,
            architecture: template.architecture_name().to_string(),
            expected_sample_rate: declared_sr,
            in_channels: template.in_channels(),
            out_channels: template.out_channels(),
            metadata: template.metadata().clone(),
        };
        let total_instances = MAX_STEREO_VOICES * phase_stride;
        let mut instances = Vec::with_capacity(total_instances);
        for _ in 1..total_instances {
            instances.push(template.clone());
        }
        instances.push(template);
        let host_cap = max_host_frames.max(MAX_INSTANCE_BLOCK_SIZE);
        let model_cap = MAX_MODEL_SCRATCH_FRAMES.max(host_cap * 4);
        let os_cap = model_cap * MAX_OVERSAMPLE_FACTOR;
        Ok(Self {
            summary,
            effective_model_sr,
            phase_interleaved_capable,
            instances,
            phase_stride,
            last_quality: 1.0,
            rate_boundary: Box::new(ModelRateBoundary::new(
                host_sample_rate,
                effective_model_sr,
                host_cap,
            )),
            phase_in_scratch: vec![0.0_f32; MAX_INSTANCE_BLOCK_SIZE],
            phase_out_scratch: vec![0.0_f32; MAX_INSTANCE_BLOCK_SIZE],
            os_l_scratch: vec![0.0_f32; os_cap],
            os_r_scratch: vec![0.0_f32; os_cap],
            model_l_scratch: vec![0.0_f32; model_cap],
            model_r_scratch: vec![0.0_f32; model_cap],
        })
    }

    /// Returns metadata summary for this compiled bundle.
    #[inline]
    #[must_use]
    pub const fn summary(&self) -> &NamModelSummary {
        &self.summary
    }

    fn set_quality(&mut self, quality: f32) {
        let clamped = quality.clamp(0.0, 1.0);
        if (clamped - self.last_quality).abs() > 1.0e-5 {
            self.last_quality = clamped;
            for inst in &mut self.instances {
                inst.set_slimmable_size(clamped);
            }
        }
    }

    fn reset(&mut self) {
        for inst in &mut self.instances {
            inst.prepare_and_prewarm(self.effective_model_sr, MAX_INSTANCE_BLOCK_SIZE);
            inst.set_slimmable_size(self.last_quality);
        }
        self.rate_boundary.reset();
    }

    fn process_stereo_block(
        &mut self,
        wet_l: &mut [f32],
        wet_r: &mut [f32],
        oversampler_l: &mut HiirChannelOversampler,
        oversampler_r: &mut HiirChannelOversampler,
        os_factor: OversampleFactor,
        dual_mono: bool,
    ) {
        let mut voice_ctx = VoiceInstanceContext {
            instances: &mut self.instances,
            phase_stride: self.phase_stride,
            phase_interleaved_capable: self.phase_interleaved_capable,
            phase_in_scratch: &mut self.phase_in_scratch,
            phase_out_scratch: &mut self.phase_out_scratch,
        };
        let os_l = &mut self.os_l_scratch;
        let os_r = &mut self.os_r_scratch;

        self.rate_boundary.process_stereo(
            wet_l,
            wet_r,
            &mut self.model_l_scratch,
            &mut self.model_r_scratch,
            |ml, mr| {
                let m_frames = ml.len();
                let os_len = m_frames * os_factor.as_usize();
                if os_factor == OversampleFactor::X1 {
                    voice_ctx.process_voice(0, os_factor, ml);
                    if dual_mono {
                        voice_ctx.process_voice(1, os_factor, mr);
                    } else {
                        mr.copy_from_slice(ml);
                    }
                } else if os_len <= os_l.len() {
                    oversampler_l.upsample(os_factor, ml, &mut os_l[..os_len]);
                    voice_ctx.process_voice(0, os_factor, &mut os_l[..os_len]);
                    oversampler_l.decimate(os_factor, &os_l[..os_len], ml);
                    if dual_mono {
                        oversampler_r.upsample(os_factor, mr, &mut os_r[..os_len]);
                        voice_ctx.process_voice(1, os_factor, &mut os_r[..os_len]);
                        oversampler_r.decimate(os_factor, &os_r[..os_len], mr);
                    } else {
                        mr.copy_from_slice(ml);
                    }
                } else {
                    voice_ctx.process_voice(0, OversampleFactor::X1, ml);
                    if dual_mono {
                        voice_ctx.process_voice(1, OversampleFactor::X1, mr);
                    } else {
                        mr.copy_from_slice(ml);
                    }
                }
            },
        );
    }
}

struct VoiceInstanceContext<'a> {
    instances: &'a mut [NamDspModel],
    phase_stride: usize,
    phase_interleaved_capable: bool,
    phase_in_scratch: &'a mut [f32],
    phase_out_scratch: &'a mut [f32],
}

impl VoiceInstanceContext<'_> {
    fn process_voice(&mut self, voice: usize, factor: OversampleFactor, buf: &mut [f32]) {
        let total = buf.len();
        let f = factor.as_usize();
        if self.phase_interleaved_capable && f > 1 && self.phase_stride >= f {
            let base_frames = total / f;
            for phase in 0..f {
                let inst = &mut self.instances[voice * self.phase_stride + phase];
                let mut offset = 0;
                while offset < base_frames {
                    let n = (base_frames - offset).min(MAX_INSTANCE_BLOCK_SIZE);
                    for k in 0..n {
                        self.phase_in_scratch[k] = buf[(offset + k) * f + phase];
                    }
                    inst.process_mono(
                        &self.phase_in_scratch[..n],
                        &mut self.phase_out_scratch[..n],
                    );
                    for k in 0..n {
                        buf[(offset + k) * f + phase] = self.phase_out_scratch[k];
                    }
                    offset += n;
                }
            }
        } else {
            let inst = &mut self.instances[voice * self.phase_stride];
            let mut offset = 0;
            while offset < total {
                let n = (total - offset).min(MAX_INSTANCE_BLOCK_SIZE);
                self.phase_in_scratch[..n].copy_from_slice(&buf[offset..offset + n]);
                inst.process_mono(
                    &self.phase_in_scratch[..n],
                    &mut self.phase_out_scratch[..n],
                );
                buf[offset..offset + n].copy_from_slice(&self.phase_out_scratch[..n]);
                offset += n;
            }
        }
    }
}

/// Custom [`crate::graph::GraphMessage::Custom`] payload carrying a pre-compiled `.nam` bundle.
#[derive(Debug)]
pub struct NamLoadedMessage {
    /// Display path stored back onto [`NeuralAmpNode::model_path`].
    pub path: Option<String>,
    bundle: Mutex<Option<PreparedNamBundle>>,
}

impl NamLoadedMessage {
    /// Compiles and wraps a `.nam` JSON string off the audio thread for RT-safe delivery.
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if `.nam` JSON parsing, version checking, or model compilation fails.
    pub fn compile_from_json(
        path: Option<String>,
        json_str: &str,
        host_sample_rate: f64,
        max_host_frames: usize,
    ) -> Result<Arc<Self>, NamError> {
        let compiled =
            PreparedNamBundle::compile(path.clone(), json_str, host_sample_rate, max_host_frames)?;
        Ok(Arc::new(Self {
            path,
            bundle: Mutex::new(Some(compiled)),
        }))
    }

    fn take_bundle(&self) -> Option<PreparedNamBundle> {
        self.bundle.try_lock().and_then(|mut guard| guard.take())
    }
}

/// Neural Amp Modeler (`.nam`) guitar/bass/studio amplifier and pedal modeling node.
#[audio_node]
#[node(
    name = "NeuralAmp",
    doc = "docs/modules/neural_amp.md",
    manual_state,
    leading = "source"
)]
#[inputs(
    r#in(Audio, required, doc = "Mono/Stereo Input"),
    model(Asset, doc = "Neural Amp Modeler (.nam) JSON file path"),
    input_gain(
        Control,
        Audio,
        label = "Input",
        default = 0.0,
        min = -24.0,
        max = 24.0,
        unit = "dB",
        doc = "Pre-model input gain in dB"
    ),
    output_gain(
        Control,
        Audio,
        label = "Output",
        default = 0.0,
        min = -24.0,
        max = 24.0,
        unit = "dB",
        doc = "Post-model output gain in dB"
    ),
    gate(
        Control,
        label = "Gate",
        default = -100.0,
        min = -100.0,
        max = 0.0,
        unit = "dB",
        doc = "Input noise gate threshold in dB (-100 disables)"
    ),
    bass(
        Control,
        Audio,
        label = "Bass",
        default = 0.0,
        min = -20.0,
        max = 20.0,
        unit = "dB",
        doc = "Tone stack low shelf gain at 150 Hz"
    ),
    mid(
        Control,
        Audio,
        label = "Mid",
        default = 0.0,
        min = -15.0,
        max = 15.0,
        unit = "dB",
        doc = "Tone stack peaking midrange gain at 425 Hz"
    ),
    treble(
        Control,
        Audio,
        label = "Treble",
        default = 0.0,
        min = -10.0,
        max = 10.0,
        unit = "dB",
        doc = "Tone stack high shelf gain at 1800 Hz"
    ),
    normalize(
        Control,
        label = "Normalize",
        default = 1.0,
        min = 0.0,
        max = 1.0,
        boolean,
        doc = "Normalize output loudness using .nam metadata"
    ),
    target_loudness(
        Control,
        label = "Target",
        default = -18.0,
        min = -60.0,
        max = 0.0,
        unit = "dB",
        doc = "Target loudness normalization level in dB"
    ),
    calibrate(
        Control,
        label = "Calibrate",
        default = 0.0,
        min = 0.0,
        max = 1.0,
        boolean,
        doc = "Enable dBu input calibration against .nam metadata"
    ),
    input_dbu(
        Control,
        label = "In dBu",
        default = 12.0,
        min = -60.0,
        max = 60.0,
        unit = "dBu",
        doc = "Interface 0 dBFS peak level in dBu when calibrate is enabled"
    ),
    oversample(
        Control,
        label = "Oversample",
        default = 0.0,
        min = 0.0,
        max = 3.0,
        labels = ["1x", "2x", "4x", "8x"],
        doc = "HIIR polyphase oversampling factor (0=1x, 1=2x, 2=4x, 3=8x)"
    ),
    stereo_mode(
        Control,
        label = "Stereo",
        default = 0.0,
        min = 0.0,
        max = 1.0,
        labels = ["mono", "dual_mono"],
        doc = "Voice mode (0=Mono shared model, 1=Dual-Mono stereo)"
    ),
    quality(
        Control,
        label = "Quality",
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Slimmable model quality tier (0=Lite, 1=Full)"
    ),
    dc_block(
        Control,
        label = "DC Block",
        default = 1.0,
        min = 0.0,
        max = 1.0,
        boolean,
        doc = "First-order 5 Hz DC blocker after model"
    ),
    mix(
        Control,
        Audio,
        label = "Mix",
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Dry/Wet mix (0=Dry, 1=Wet)"
    )
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
#[derive(Debug)]
pub struct NeuralAmpNode {
    /// Pre-model input gain in dB.
    pub input_gain: f32,
    /// Post-model output gain in dB.
    pub output_gain: f32,
    /// Input noise gate threshold in dB.
    pub gate: f32,
    /// Low-shelf tone gain in dB.
    pub bass: f32,
    /// Peaking mid tone gain in dB.
    pub mid: f32,
    /// High-shelf tone gain in dB.
    pub treble: f32,
    /// Loudness normalization toggle (`>= 0.5` enables).
    pub normalize: f32,
    /// Loudness normalization target in dB.
    pub target_loudness: f32,
    /// dBu input calibration toggle (`>= 0.5` enables).
    pub calibrate: f32,
    /// Interface 0 dBFS peak level in dBu.
    pub input_dbu: f32,
    /// Oversampling step (`0=1x, 1=2x, 2=4x, 3=8x`).
    pub oversample: f32,
    /// Stereo voice mode (`0=mono, 1=dual_mono`).
    pub stereo_mode: f32,
    /// Slimmable quality (`0..=1`).
    pub quality: f32,
    /// First-order 5 Hz DC blocker toggle (`>= 0.5` enables).
    pub dc_block: f32,
    /// Dry/wet mix (`0..=1`).
    pub mix: f32,
    /// Stored `.nam` asset path (if configured).
    pub model_path: Option<String>,
    /// Boxed DSP runtime state keeping inline `NeuralAmpNode` well under `MAX_INLINE_NODE_BYTES`.
    rt: Box<NeuralAmpRuntime>,
}

#[derive(Debug)]
struct NeuralAmpRuntime {
    sample_rate: f64,
    max_frames: usize,
    active_bundle: Option<PreparedNamBundle>,
    /// Retained replaced bundles so `handle_message_impl` never drops heap buffers on the RT thread.
    retained_bundles: [Option<PreparedNamBundle>; RETAINED_BUNDLE_SLOTS],
    retained_messages: [Option<Arc<dyn crate::graph::CustomGraphMessage>>; RETAINED_BUNDLE_SLOTS],
    retained_cursor: usize,
    retained_msg_cursor: usize,
    oversampler_l: HiirChannelOversampler,
    oversampler_r: HiirChannelOversampler,
    dc_blocker_l: FirstOrderDcBlocker,
    dc_blocker_r: FirstOrderDcBlocker,
    tone_stack_l: NamToneStack,
    tone_stack_r: NamToneStack,
    noise_gate: NamInputNoiseGate,
    dry_l: Vec<f32>,
    dry_r: Vec<f32>,
    wet_l: Vec<f32>,
    wet_r: Vec<f32>,
    smoothed_in_gain: f32,
    smoothed_out_gain: f32,
    smoothed_mix: f32,
    smoothers_initialized: bool,
    last_oversample_step: usize,
}

impl Default for NeuralAmpNode {
    fn default() -> Self {
        let sr = NAM_DEFAULT_FALLBACK_SAMPLE_RATE as f32;
        Self {
            input_gain: 0.0,
            output_gain: 0.0,
            gate: GATE_MIN_DB,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            normalize: 1.0,
            target_loudness: DEFAULT_TARGET_LOUDNESS_DB,
            calibrate: 0.0,
            input_dbu: DEFAULT_INPUT_CALIBRATION_DBU,
            oversample: 0.0,
            stereo_mode: 0.0,
            quality: 1.0,
            dc_block: 1.0,
            mix: 1.0,
            model_path: None,
            rt: Box::new(NeuralAmpRuntime {
                sample_rate: NAM_DEFAULT_FALLBACK_SAMPLE_RATE,
                max_frames: MAX_INSTANCE_BLOCK_SIZE,
                active_bundle: None,
                retained_bundles: core::array::from_fn(|_| None),
                retained_messages: core::array::from_fn(|_| None),
                retained_cursor: 0,
                retained_msg_cursor: 0,
                oversampler_l: HiirChannelOversampler::new(MAX_INSTANCE_BLOCK_SIZE),
                oversampler_r: HiirChannelOversampler::new(MAX_INSTANCE_BLOCK_SIZE),
                dc_blocker_l: FirstOrderDcBlocker::new(sr, DC_BLOCKER_CUTOFF_HZ),
                dc_blocker_r: FirstOrderDcBlocker::new(sr, DC_BLOCKER_CUTOFF_HZ),
                tone_stack_l: NamToneStack::new(sr),
                tone_stack_r: NamToneStack::new(sr),
                noise_gate: NamInputNoiseGate::new(sr),
                dry_l: vec![0.0_f32; MAX_INSTANCE_BLOCK_SIZE],
                dry_r: vec![0.0_f32; MAX_INSTANCE_BLOCK_SIZE],
                wet_l: vec![0.0_f32; MAX_INSTANCE_BLOCK_SIZE],
                wet_r: vec![0.0_f32; MAX_INSTANCE_BLOCK_SIZE],
                smoothed_in_gain: 1.0,
                smoothed_out_gain: 1.0,
                smoothed_mix: 1.0,
                smoothers_initialized: false,
                last_oversample_step: 0,
            }),
        }
    }
}

impl NeuralAmpNode {
    /// Creates a [`NeuralAmpNode`] pre-loaded with a parsed `.nam` JSON string.
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if `json_str` cannot be parsed or compiled.
    pub fn new_from_json_str(json_str: &str) -> Result<Self, NamError> {
        let mut node = Self::default();
        node.load_nam_json(None, json_str)?;
        Ok(node)
    }

    /// Loads and pre-warms a `.nam` JSON capture (call off the real-time audio thread).
    ///
    /// # Errors
    ///
    /// Returns [`NamError`] if `json_str` fails `.nam` parsing, version validation,
    /// or weight compilation.
    pub fn load_nam_json(&mut self, path: Option<String>, json_str: &str) -> Result<(), NamError> {
        let compiled = PreparedNamBundle::compile(
            path.clone().or_else(|| self.model_path.clone()),
            json_str,
            self.rt.sample_rate,
            self.rt.max_frames,
        )?;
        if let Some(p) = path {
            self.model_path = Some(p);
        }
        self.install_bundle(compiled);
        Ok(())
    }

    /// Returns the summary of the currently loaded `.nam` capture, if any.
    #[inline]
    #[must_use]
    pub fn loaded_summary(&self) -> Option<&NamModelSummary> {
        self.rt
            .active_bundle
            .as_ref()
            .map(PreparedNamBundle::summary)
    }

    /// Swaps in a pre-compiled bundle without dropping the previous bundle on the audio thread.
    fn install_bundle(&mut self, mut bundle: PreparedNamBundle) {
        bundle.set_quality(self.quality);
        let rt = &mut *self.rt;
        let prev = rt.active_bundle.replace(bundle);
        if let Some(old) = prev {
            rt.retained_bundles[rt.retained_cursor] = Some(old);
            rt.retained_cursor = (rt.retained_cursor + 1) % RETAINED_BUNDLE_SLOTS;
        }
        rt.oversampler_l.reset();
        rt.oversampler_r.reset();
    }

    /// Handles off-RT pre-compiled [`NamLoadedMessage`] payloads delivered via `GraphMessage::Custom`.
    ///
    /// Performs zero heap allocations and zero deallocations on the audio thread by retaining both
    /// the replaced bundle and the incoming `Arc<dyn CustomGraphMessage>` until off-RT drop.
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(payload) = message
            && let Some(loaded) = payload.as_any().downcast_ref::<NamLoadedMessage>()
            && let Some(bundle) = loaded.take_bundle()
        {
            self.install_bundle(bundle);
            let msg_slot = self.rt.retained_msg_cursor;
            self.rt.retained_msg_cursor = (self.rt.retained_msg_cursor + 1) % RETAINED_BUNDLE_SLOTS;
            self.rt.retained_messages[msg_slot] = Some(payload);
        }
    }

    /// Sets cold string parameters (`model_path`, `model`, `path`, or inline `nam_json`).
    pub fn set_string_parameter_impl(&mut self, name: &str, value: &str) {
        match name {
            PARAM_NAM_JSON => {
                if !value.trim().is_empty()
                    && let Err(err) = self.load_nam_json(self.model_path.clone(), value)
                {
                    crate::logging::warn!("NeuralAmp failed to parse nam_json: {err}");
                }
            }
            PARAM_MODEL_PATH | PARAM_MODEL | "path" => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    self.model_path = None;
                    return;
                }
                if trimmed.starts_with('{') {
                    if let Err(err) = self.load_nam_json(None, trimmed) {
                        crate::logging::warn!("NeuralAmp failed to parse inline JSON model: {err}");
                    }
                    return;
                }
                self.model_path = Some(trimmed.to_string());
                #[cfg(feature = "std")]
                {
                    let disk_path = std::path::Path::new(trimmed);
                    if disk_path.is_file() {
                        match std::fs::read_to_string(disk_path) {
                            Ok(contents) => {
                                if let Err(err) =
                                    self.load_nam_json(Some(trimmed.to_string()), &contents)
                                {
                                    crate::logging::warn!(
                                        "NeuralAmp failed to load '{}': {err}",
                                        disk_path.display()
                                    );
                                }
                            }
                            Err(err) => {
                                crate::logging::warn!(
                                    "NeuralAmp failed to read '{}': {err}",
                                    disk_path.display()
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Reads string parameters (`model_path`, `model`, `path`, `architecture`, `model_name`).
    #[must_use]
    pub fn get_string_parameter_impl(&self, name: &str) -> Option<String> {
        match name {
            PARAM_MODEL_PATH | PARAM_MODEL | "path" => self
                .rt
                .active_bundle
                .as_ref()
                .and_then(|b| b.summary.path.clone())
                .or_else(|| self.model_path.clone()),
            PARAM_ARCHITECTURE => self
                .rt
                .active_bundle
                .as_ref()
                .map(|b| b.summary.architecture.clone()),
            PARAM_MODEL_NAME => self
                .rt
                .active_bundle
                .as_ref()
                .and_then(|b| b.summary.metadata.name.clone()),
            _ => None,
        }
    }

    /// Pre-allocates scratch buffers and updates filters for `(sample_rate, max_frames)`.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            NAM_DEFAULT_FALLBACK_SAMPLE_RATE
        };
        let cap = max_frames.max(MAX_INSTANCE_BLOCK_SIZE);
        let rt = &mut *self.rt;
        rt.sample_rate = sr;
        rt.max_frames = cap;
        let sr_f = sr as f32;
        rt.dc_blocker_l.set_sample_rate(sr_f, DC_BLOCKER_CUTOFF_HZ);
        rt.dc_blocker_r.set_sample_rate(sr_f, DC_BLOCKER_CUTOFF_HZ);
        rt.tone_stack_l.set_sample_rate(sr_f);
        rt.tone_stack_r.set_sample_rate(sr_f);
        rt.noise_gate.set_sample_rate(sr_f);
        let model_cap = MAX_MODEL_SCRATCH_FRAMES.max(cap * 4);
        rt.oversampler_l.prepare(model_cap);
        rt.oversampler_r.prepare(model_cap);
        if rt.dry_l.len() < cap {
            rt.dry_l.resize(cap, 0.0);
            rt.dry_r.resize(cap, 0.0);
            rt.wet_l.resize(cap, 0.0);
            rt.wet_r.resize(cap, 0.0);
        }
        if let Some(bundle) = &mut rt.active_bundle {
            if bundle
                .instances
                .first()
                .is_some_and(NamDspModel::supports_arbitrary_sample_rate)
            {
                bundle.effective_model_sr = sr;
            }
            bundle
                .rate_boundary
                .prepare(sr, bundle.effective_model_sr, cap);
            bundle.reset();
        }
        rt.smoothers_initialized = false;
    }

    /// Resets filter states and restores pre-warmed model rings.
    pub fn reset_impl(&mut self) {
        let rt = &mut *self.rt;
        rt.oversampler_l.reset();
        rt.oversampler_r.reset();
        rt.dc_blocker_l.reset();
        rt.dc_blocker_r.reset();
        rt.tone_stack_l.reset();
        rt.tone_stack_r.reset();
        rt.noise_gate.reset();
        if let Some(bundle) = &mut rt.active_bundle {
            bundle.reset();
        }
        rt.smoothers_initialized = false;
    }

    /// Reports boundary resampling latency (`0` at matched host/model sample rate).
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        self.rt
            .active_bundle
            .as_ref()
            .map_or(0, |b| b.rate_boundary.latency_frames() as u32)
    }

    /// Reports post-model tail length (`~2.0 s` when DC blocker is active).
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.rt.active_bundle.is_none() {
            return 0;
        }
        (self.rt.sample_rate * DC_BLOCKER_TAIL_SECS) as u32
    }

    pub(crate) fn process(
        &mut self,
        inputs: NeuralAmpNodeInputs,
        outputs: &mut NeuralAmpNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut audio_in = if let Some(mut inp) = inputs.r#in {
            inp.bake_gain();
            inp
        } else {
            pool.get_audio_buffer_zeroed(frames, 2)
        };
        if frames == 0 {
            outputs.set_out(audio_in, pool);
            return;
        }

        self.input_gain = inputs.input_gain.base().clamp(GAIN_MIN_DB, GAIN_MAX_DB);
        self.output_gain = inputs.output_gain.base().clamp(GAIN_MIN_DB, GAIN_MAX_DB);
        self.gate = inputs.gate.base().clamp(GATE_MIN_DB, GATE_MAX_DB);
        self.bass = inputs.bass.base().clamp(-BASS_MAX_DB, BASS_MAX_DB);
        self.mid = inputs.mid.base().clamp(-MID_MAX_DB, MID_MAX_DB);
        self.treble = inputs.treble.base().clamp(-TREBLE_MAX_DB, TREBLE_MAX_DB);
        self.normalize = inputs.normalize.base().clamp(0.0, 1.0);
        self.target_loudness = inputs
            .target_loudness
            .base()
            .clamp(LOUDNESS_MIN_DB, LOUDNESS_MAX_DB);
        self.calibrate = inputs.calibrate.base().clamp(0.0, 1.0);
        self.input_dbu = inputs.input_dbu.base().clamp(-DBU_LIMIT, DBU_LIMIT);
        self.oversample = inputs.oversample.base().clamp(0.0, 3.0);
        self.stereo_mode = inputs.stereo_mode.base().clamp(0.0, 1.0);
        self.quality = inputs.quality.base().clamp(0.0, 1.0);
        self.dc_block = inputs.dc_block.base().clamp(0.0, 1.0);
        self.mix = inputs.mix.base().clamp(0.0, 1.0);

        let dual_mono = self.stereo_mode >= 0.5;
        let dc_enabled = self.dc_block >= 0.5;
        let normalize_enabled = self.normalize >= 0.5;
        let calibrate_enabled = self.calibrate >= 0.5;
        let os_step = (libm::roundf(self.oversample) as usize).min(3);
        let os_factor = if MAX_PHASE_INSTANCES == 1 {
            OversampleFactor::X1
        } else {
            OversampleFactor::from_step_index(os_step)
        };
        let rt = &mut *self.rt;
        if os_step != rt.last_oversample_step {
            rt.last_oversample_step = os_step;
            rt.oversampler_l.reset();
            rt.oversampler_r.reset();
        }

        rt.tone_stack_l
            .update_gains(self.bass, self.mid, self.treble);
        rt.tone_stack_r
            .update_gains(self.bass, self.mid, self.treble);
        let tone_flat = rt.tone_stack_l.is_flat();

        let (cal_gain, norm_gain) = if let Some(bundle) = &rt.active_bundle {
            let meta = &bundle.summary.metadata;
            (
                compute_input_calibration_gain(calibrate_enabled, self.input_dbu, meta),
                compute_loudness_normalization_gain(normalize_enabled, self.target_loudness, meta),
            )
        } else {
            (1.0, 1.0)
        };

        let target_in_gain = db_to_linear(self.input_gain) * cal_gain;
        let target_out_gain = db_to_linear(self.output_gain) * norm_gain;
        let target_mix = self.mix;
        if !rt.smoothers_initialized {
            rt.smoothed_in_gain = target_in_gain;
            rt.smoothed_out_gain = target_out_gain;
            rt.smoothed_mix = target_mix;
            rt.smoothers_initialized = true;
        }

        let chan_count = audio_in.channels;
        let chunk_cap = rt.dry_l.len().clamp(1, MAX_INSTANCE_BLOCK_SIZE);
        let raw = audio_in.as_raw_mut();

        let mut offset = 0;
        while offset < frames {
            let n = (frames - offset).min(chunk_cap);
            for i in 0..n {
                let base = (offset + i) * chan_count;
                let l = raw.get(base).copied().unwrap_or(0.0);
                let r = if chan_count >= 2 {
                    raw.get(base + 1).copied().unwrap_or(l)
                } else {
                    l
                };
                rt.dry_l[i] = l;
                rt.dry_r[i] = r;

                rt.smoothed_in_gain += PARAM_SMOOTH_ALPHA * (target_in_gain - rt.smoothed_in_gain);
                let det = libm::fabsf(l).max(libm::fabsf(r));
                let g = rt.noise_gate.next_gain(det, self.gate) * rt.smoothed_in_gain;
                if dual_mono {
                    rt.wet_l[i] = l * g;
                    rt.wet_r[i] = r * g;
                } else {
                    let mono = if chan_count >= 2 {
                        f32::midpoint(l, r)
                    } else {
                        l
                    };
                    rt.wet_l[i] = mono * g;
                    rt.wet_r[i] = mono * g;
                }
            }

            if let Some(bundle) = &mut rt.active_bundle {
                bundle.set_quality(self.quality);
                bundle.process_stereo_block(
                    &mut rt.wet_l[..n],
                    &mut rt.wet_r[..n],
                    &mut rt.oversampler_l,
                    &mut rt.oversampler_r,
                    os_factor,
                    dual_mono,
                );
            }

            for i in 0..n {
                rt.smoothed_out_gain +=
                    PARAM_SMOOTH_ALPHA * (target_out_gain - rt.smoothed_out_gain);
                rt.smoothed_mix += PARAM_SMOOTH_ALPHA * (target_mix - rt.smoothed_mix);

                let mut wl = rt.wet_l[i] * rt.smoothed_out_gain;
                let mut wr = rt.wet_r[i] * rt.smoothed_out_gain;
                if dc_enabled && rt.active_bundle.is_some() {
                    wl = rt.dc_blocker_l.process_sample(wl);
                    wr = rt.dc_blocker_r.process_sample(wr);
                }
                if !tone_flat {
                    wl = rt.tone_stack_l.process_sample(wl);
                    wr = rt.tone_stack_r.process_sample(wr);
                }
                let dry_w = 1.0 - rt.smoothed_mix;
                let out_l = rt.dry_l[i] * dry_w + wl * rt.smoothed_mix;
                let out_r = rt.dry_r[i] * dry_w + wr * rt.smoothed_mix;
                let base = (offset + i) * chan_count;
                if base < raw.len() {
                    raw[base] = out_l;
                }
                if chan_count >= 2 && base + 1 < raw.len() {
                    raw[base + 1] = out_r;
                }
            }
            offset += n;
        }

        outputs.set_out(audio_in, pool);
    }
}

crate::impl_node_state!(NeuralAmpState, "NeuralAmp", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "input_gain" => Some(0),
            "output_gain" => Some(1),
            "gate" => Some(2),
            "bass" => Some(3),
            "mid" => Some(4),
            "treble" => Some(5),
            "normalize" => Some(6),
            "target_loudness" => Some(7),
            "calibrate" => Some(8),
            "input_dbu" => Some(9),
            "oversample" => Some(10),
            "stereo_mode" => Some(11),
            "quality" => Some(12),
            "dc_block" => Some(13),
            "mix" => Some(14),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.input_gain = value,
            1 => self.output_gain = value,
            2 => self.gate = value,
            3 => self.bass = value,
            4 => self.mid = value,
            5 => self.treble = value,
            6 => self.normalize = value,
            7 => self.target_loudness = value,
            8 => self.calibrate = value,
            9 => self.input_dbu = value,
            10 => self.oversample = value,
            11 => self.stereo_mode = value,
            12 => self.quality = value,
            13 => self.dc_block = value,
            14 => self.mix = value,
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.input_gain),
            1 => Some(self.output_gain),
            2 => Some(self.gate),
            3 => Some(self.bass),
            4 => Some(self.mid),
            5 => Some(self.treble),
            6 => Some(self.normalize),
            7 => Some(self.target_loudness),
            8 => Some(self.calibrate),
            9 => Some(self.input_dbu),
            10 => Some(self.oversample),
            11 => Some(self.stereo_mode),
            12 => Some(self.quality),
            13 => Some(self.dc_block),
            14 => Some(self.mix),
            _ => None,
        }
    }
    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if matches!(name, PARAM_MODEL_PATH | PARAM_MODEL | "path") {
            self.model_path = if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            };
        }
    }
    fn get_string_parameter(&self, name: &str) -> Option<String> {
        if matches!(name, PARAM_MODEL_PATH | PARAM_MODEL | "path") {
            self.model_path.clone()
        } else {
            None
        }
    }
    fn get_external_assets(&self) -> Vec<String> {
        let mut assets = Vec::new();
        if let Some(path) = &self.model_path
            && !path.is_empty()
        {
            assets.push(path.clone());
        }
        assets
    }
    fn set_external_asset(&mut self, old_path: &str, new_path: &str) {
        if let Some(path) = &mut self.model_path
            && path == old_path
        {
            *path = new_path.to_string();
        }
    }
});
