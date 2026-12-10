//! Strongly-typed `.nam` v0.5.0–v0.7.0 JSON schema, semver validation, and weight cursor.

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};

/// Sentinel sample rate used by `.nam` files that omit `"sample_rate"` (e.g. v0.5.0).
pub const NAM_UNKNOWN_EXPECTED_SAMPLE_RATE: f64 = -1.0;

/// Default base sample rate used when a `.nam` file omits `"sample_rate"`.
pub const NAM_DEFAULT_FALLBACK_SAMPLE_RATE: f64 = 48_000.0;

/// Earliest supported `.nam` specification version (`0.5.0`).
pub const EARLIEST_SUPPORTED_MAJOR: u32 = 0;
pub const EARLIEST_SUPPORTED_MINOR: u32 = 5;

/// Latest supported `.nam` specification minor version (`0.7.x`).
pub const LATEST_SUPPORTED_MINOR: u32 = 7;

/// Default `LeakyReLU` / `PReLU` negative slope.
pub const DEFAULT_LEAKY_SLOPE: f32 = 0.01;
/// Default `LeakyHardtanh` lower threshold.
pub const DEFAULT_HARDTANH_MIN_VAL: f32 = -1.0;
/// Default `LeakyHardtanh` upper threshold.
pub const DEFAULT_HARDTANH_MAX_VAL: f32 = 1.0;

/// Error returned while parsing, validating, or constructing a `.nam` model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamError {
    /// JSON syntax or schema deserialization failure.
    Json(String),
    /// Invalid or unsupported `.nam` file version.
    UnsupportedVersion(String),
    /// Invalid architecture configuration or invariant violation.
    InvalidConfig(String),
    /// Weight vector shorter or longer than required by the architecture.
    WeightCountMismatch {
        /// Human-readable component context.
        context: String,
        /// Minimum or exact expected float count.
        expected: usize,
        /// Actual available or consumed float count.
        actual: usize,
    },
    /// Non-finite (`NaN` or `Inf`) weight encountered in `.nam` payload.
    NonFiniteWeight {
        /// Zero-based index inside the flat weight stream.
        index: usize,
    },
}

impl fmt::Display for NamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(msg) => write!(f, "NAM JSON parse error: {msg}"),
            Self::UnsupportedVersion(msg) => write!(f, "Unsupported NAM version: {msg}"),
            Self::InvalidConfig(msg) => write!(f, "Invalid NAM config: {msg}"),
            Self::WeightCountMismatch {
                context,
                expected,
                actual,
            } => write!(
                f,
                "NAM weight count mismatch in {context}: expected {expected}, got {actual}"
            ),
            Self::NonFiniteWeight { index } => {
                write!(f, "NAM weight at index {index} is non-finite")
            }
        }
    }
}

/// Validates a `.nam` semver string (`major.minor.patch`) against `[0.5.0, 0.7.x]`.
///
/// # Errors
///
/// Returns [`NamError::UnsupportedVersion`] when `version` is malformed or outside `0.5.0..=0.7.x`.
pub fn validate_nam_version(version: &str) -> Result<(u32, u32, u32), NamError> {
    let mut parts = version.trim().split('.');
    let Some(maj_s) = parts.next() else {
        return Err(NamError::UnsupportedVersion(format!(
            "empty version string '{version}'"
        )));
    };
    let Some(min_s) = parts.next() else {
        return Err(NamError::UnsupportedVersion(format!(
            "invalid semver '{version}'"
        )));
    };
    let Some(pat_s) = parts.next() else {
        return Err(NamError::UnsupportedVersion(format!(
            "invalid semver '{version}'"
        )));
    };
    if parts.next().is_some() {
        return Err(NamError::UnsupportedVersion(format!(
            "invalid semver '{version}'"
        )));
    }
    let major = maj_s.parse::<u32>().map_err(|err| {
        NamError::UnsupportedVersion(format!("invalid major in '{version}': {err}"))
    })?;
    let minor = min_s.parse::<u32>().map_err(|err| {
        NamError::UnsupportedVersion(format!("invalid minor in '{version}': {err}"))
    })?;
    let patch = pat_s.parse::<u32>().map_err(|err| {
        NamError::UnsupportedVersion(format!("invalid patch in '{version}': {err}"))
    })?;
    if major != EARLIEST_SUPPORTED_MAJOR
        || !(EARLIEST_SUPPORTED_MINOR..=LATEST_SUPPORTED_MINOR).contains(&minor)
    {
        return Err(NamError::UnsupportedVersion(format!(
            "'{version}' is outside supported range 0.5.0..=0.7.x"
        )));
    }
    Ok((major, minor, patch))
}

/// Checked cursor over a flat `.nam` weight slice.
#[derive(Debug)]
pub struct NamWeightCursor<'a> {
    weights: &'a [f32],
    pos: usize,
}

impl<'a> NamWeightCursor<'a> {
    /// Validates all weights are finite and builds a cursor at offset 0.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::NonFiniteWeight`] if any element in `weights` is `NaN` or infinite.
    pub fn new(weights: &'a [f32]) -> Result<Self, NamError> {
        for (index, &w) in weights.iter().enumerate() {
            if !w.is_finite() {
                return Err(NamError::NonFiniteWeight { index });
            }
        }
        Ok(Self { weights, pos: 0 })
    }

    /// Reads one float from the weight stream.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::WeightCountMismatch`] if the stream has reached its end.
    pub fn next_f32(&mut self, context: &str) -> Result<f32, NamError> {
        let Some(&val) = self.weights.get(self.pos) else {
            return Err(NamError::WeightCountMismatch {
                context: String::from(context),
                expected: self.pos + 1,
                actual: self.weights.len(),
            });
        };
        self.pos += 1;
        Ok(val)
    }

    /// Reads an exact slice of `count` floats from the weight stream.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] on index overflow or [`NamError::WeightCountMismatch`]
    /// if fewer than `count` floats remain.
    pub fn take_slice(&mut self, count: usize, context: &str) -> Result<&'a [f32], NamError> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or_else(|| NamError::InvalidConfig(format!("weight size overflow in {context}")))?;
        let Some(slice) = self.weights.get(self.pos..end) else {
            return Err(NamError::WeightCountMismatch {
                context: String::from(context),
                expected: end,
                actual: self.weights.len(),
            });
        };
        self.pos = end;
        Ok(slice)
    }

    /// Asserts that every float in the stream has been consumed.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::WeightCountMismatch`] if unconsumed trailing weights remain.
    pub fn finish(self, context: &str) -> Result<(), NamError> {
        if self.pos != self.weights.len() {
            return Err(NamError::WeightCountMismatch {
                context: String::from(context),
                expected: self.pos,
                actual: self.weights.len(),
            });
        }
        Ok(())
    }
}

/// Extracted runtime-relevant metadata from a `.nam` file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NamMetadata {
    /// Human-readable model name, if present.
    pub name: Option<String>,
    /// Capture author, if present.
    pub modeled_by: Option<String>,
    /// Gear category (`amp`, `pedal`, `amp_cab`, etc.).
    pub gear_type: Option<String>,
    /// Gear manufacturer string from file metadata.
    pub gear_make: Option<String>,
    /// Gear model string from file metadata.
    pub gear_model: Option<String>,
    /// Tone descriptor (`clean`, `crunch`, `hi_gain`, etc.).
    pub tone_type: Option<String>,
    /// K-weighted reference loudness in dB (ITU-R BS.1770-4 bursts).
    pub loudness_db: Option<f32>,
    /// Trainer-estimated compression index in `[0, 1]`.
    pub gain_index: Option<f32>,
    /// Calibrated input level in dBu corresponding to 0 dBFS peak 1 kHz sine.
    pub input_level_dbu: Option<f32>,
    /// Calibrated output level in dBu corresponding to 0 dBFS peak 1 kHz sine.
    pub output_level_dbu: Option<f32>,
}

/// Raw JSON metadata block inside a `.nam` file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NamMetadataJson {
    pub name: Option<String>,
    pub modeled_by: Option<String>,
    pub gear_type: Option<String>,
    pub gear_make: Option<String>,
    pub gear_model: Option<String>,
    pub tone_type: Option<String>,
    pub loudness: Option<f64>,
    pub gain: Option<f64>,
    pub input_level_dbu: Option<f64>,
    pub output_level_dbu: Option<f64>,
}

impl NamMetadataJson {
    /// Converts raw JSON metadata into sanitized runtime [`NamMetadata`].
    #[must_use]
    pub fn into_runtime(self) -> NamMetadata {
        NamMetadata {
            name: self.name.filter(|s| !s.trim().is_empty()),
            modeled_by: self.modeled_by.filter(|s| !s.trim().is_empty()),
            gear_type: self.gear_type.filter(|s| !s.trim().is_empty()),
            gear_make: self.gear_make.filter(|s| !s.trim().is_empty()),
            gear_model: self.gear_model.filter(|s| !s.trim().is_empty()),
            tone_type: self.tone_type.filter(|s| !s.trim().is_empty()),
            loudness_db: self.loudness.filter(|v| v.is_finite()).map(|v| v as f32),
            gain_index: self.gain.filter(|v| v.is_finite()).map(|v| v as f32),
            input_level_dbu: self
                .input_level_dbu
                .filter(|v| v.is_finite())
                .map(|v| v as f32),
            output_level_dbu: self
                .output_level_dbu
                .filter(|v| v.is_finite())
                .map(|v| v as f32),
        }
    }
}

/// Tagged root `.nam` document covering all 6 official architectures with strong serde types.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "architecture")]
pub enum NamDocumentJson {
    /// Finite impulse response / linear convolution model.
    Linear {
        version: String,
        #[serde(default)]
        sample_rate: Option<f64>,
        #[serde(default)]
        metadata: Option<NamMetadataJson>,
        weights: Vec<f32>,
        config: LinearConfigJson,
    },
    /// Dilated `ConvNet` with optional folded batch normalization.
    ConvNet {
        version: String,
        #[serde(default)]
        sample_rate: Option<f64>,
        #[serde(default)]
        metadata: Option<NamMetadataJson>,
        weights: Vec<f32>,
        config: ConvNetConfigJson,
    },
    /// Multi-layer recurrent LSTM model.
    #[serde(rename = "LSTM")]
    Lstm {
        version: String,
        #[serde(default)]
        sample_rate: Option<f64>,
        #[serde(default)]
        metadata: Option<NamMetadataJson>,
        weights: Vec<f32>,
        config: LstmConfigJson,
    },
    /// `WaveNet` (A1 standard, A2 extended, A2 fast/planar, and Slimmable `WaveNet`).
    WaveNet {
        version: String,
        #[serde(default)]
        sample_rate: Option<f64>,
        #[serde(default)]
        metadata: Option<NamMetadataJson>,
        weights: Vec<f32>,
        config: WaveNetConfigJson,
    },
    /// Container holding multiple quality-tiered `.nam` submodels selected by `max_value`.
    SlimmableContainer {
        version: String,
        #[serde(default)]
        sample_rate: Option<f64>,
        #[serde(default)]
        metadata: Option<NamMetadataJson>,
        weights: Vec<f32>,
        config: SlimmableContainerConfigJson,
    },
    /// Sequential chain of `.nam` submodels.
    Sequential {
        version: String,
        #[serde(default)]
        sample_rate: Option<f64>,
        #[serde(default)]
        metadata: Option<NamMetadataJson>,
        weights: Vec<f32>,
        config: SequentialConfigJson,
    },
}

impl NamDocumentJson {
    /// Parses raw `.nam` UTF-8 JSON bytes into a validated [`NamDocumentJson`].
    ///
    /// # Errors
    ///
    /// Returns [`NamError::Json`] on deserialization failure or [`NamError::UnsupportedVersion`]
    /// if the `.nam` version is outside `0.5.0..=0.7.x`.
    pub fn parse_str(json_str: &str) -> Result<Self, NamError> {
        let doc: Self =
            serde_json::from_str(json_str).map_err(|err| NamError::Json(format!("{err}")))?;
        let (_major, _minor, _patch) = validate_nam_version(doc.version())?;
        Ok(doc)
    }

    /// Returns the `.nam` semver string.
    #[must_use]
    pub fn version(&self) -> &str {
        match self {
            Self::Linear { version, .. }
            | Self::ConvNet { version, .. }
            | Self::Lstm { version, .. }
            | Self::WaveNet { version, .. }
            | Self::SlimmableContainer { version, .. }
            | Self::Sequential { version, .. } => version,
        }
    }

    /// Returns the architecture name string.
    #[must_use]
    pub const fn architecture_name(&self) -> &'static str {
        match self {
            Self::Linear { .. } => "Linear",
            Self::ConvNet { .. } => "ConvNet",
            Self::Lstm { .. } => "LSTM",
            Self::WaveNet { .. } => "WaveNet",
            Self::SlimmableContainer { .. } => "SlimmableContainer",
            Self::Sequential { .. } => "Sequential",
        }
    }

    /// Returns the declared training sample rate, or [`NAM_UNKNOWN_EXPECTED_SAMPLE_RATE`] if omitted.
    #[must_use]
    pub fn expected_sample_rate(&self) -> f64 {
        let sr = match self {
            Self::Linear { sample_rate, .. }
            | Self::ConvNet { sample_rate, .. }
            | Self::Lstm { sample_rate, .. }
            | Self::WaveNet { sample_rate, .. }
            | Self::SlimmableContainer { sample_rate, .. }
            | Self::Sequential { sample_rate, .. } => *sample_rate,
        };
        match sr {
            Some(rate) if rate.is_finite() && rate > 0.0 => rate,
            _ => NAM_UNKNOWN_EXPECTED_SAMPLE_RATE,
        }
    }
}

/// Scalar-or-array JSON helper used by `WaveNet` per-layer fields.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ScalarOrVec<T> {
    /// Single value broadcast across every layer in the array.
    Scalar(T),
    /// Explicit per-layer vector matching `dilations.len()`.
    Vec(Vec<T>),
}

impl<T: Clone> ScalarOrVec<T> {
    /// Expands to a `Vec<T>` of exact length `expected_len`.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] when a vector variant's length differs from
    /// `expected_len`.
    pub fn expand(self, expected_len: usize, field_name: &str) -> Result<Vec<T>, NamError> {
        match self {
            Self::Scalar(v) => Ok(vec![v; expected_len]),
            Self::Vec(items) => {
                if items.len() != expected_len {
                    return Err(NamError::InvalidConfig(format!(
                        "{field_name} length {} does not match dilations length {expected_len}",
                        items.len()
                    )));
                }
                Ok(items)
            }
        }
    }
}

/// Activation JSON entry (either `"Tanh"` string or `{"type": "...", ...}` object).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ActivationConfigJson {
    /// Shorthand string activation name (e.g. `"Tanh"`, `"ReLU"`, `""`).
    Name(String),
    /// Parameterized activation descriptor object.
    Object(ActivationObjectJson),
}

/// Detailed JSON activation object.
#[derive(Debug, Clone, Deserialize)]
pub struct ActivationObjectJson {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub negative_slope: Option<f32>,
    #[serde(default)]
    pub negative_slopes: Option<Vec<f32>>,
    #[serde(default)]
    pub min_val: Option<f32>,
    #[serde(default)]
    pub max_val: Option<f32>,
    #[serde(default)]
    pub min_slope: Option<f32>,
    #[serde(default)]
    pub max_slope: Option<f32>,
}

const fn default_one() -> usize {
    1
}

const fn default_true() -> bool {
    true
}

/// `Linear` architecture config JSON.
#[derive(Debug, Clone, Deserialize)]
pub struct LinearConfigJson {
    pub receptive_field: usize,
    pub bias: bool,
    #[serde(default = "default_one")]
    pub in_channels: usize,
    #[serde(default = "default_one")]
    pub out_channels: usize,
    #[serde(default)]
    pub implementation: Option<String>,
}

/// `ConvNet` architecture config JSON.
#[derive(Debug, Clone, Deserialize)]
pub struct ConvNetConfigJson {
    pub channels: usize,
    pub dilations: Vec<usize>,
    pub batchnorm: bool,
    pub activation: ActivationConfigJson,
    #[serde(default = "default_one")]
    pub groups: usize,
    #[serde(default = "default_one")]
    pub in_channels: usize,
    #[serde(default = "default_one")]
    pub out_channels: usize,
}

/// `LSTM` architecture config JSON.
#[derive(Debug, Clone, Deserialize)]
pub struct LstmConfigJson {
    pub num_layers: usize,
    pub input_size: usize,
    pub hidden_size: usize,
    #[serde(default = "default_one")]
    pub in_channels: usize,
    #[serde(default = "default_one")]
    pub out_channels: usize,
}

/// Optional `FiLM` JSON entry (`false`, `true`, `null`, or object).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum FilmConfigJson {
    /// Legacy boolean flag (`true` => active with `shift = true, groups = 1`).
    Flag(bool),
    /// Structured `FiLM` configuration.
    Object(FilmObjectJson),
}

/// Structured `FiLM` configuration object.
#[derive(Debug, Clone, Deserialize)]
pub struct FilmObjectJson {
    #[serde(default = "default_true")]
    pub active: bool,
    #[serde(default = "default_true")]
    pub shift: bool,
    #[serde(default = "default_one")]
    pub groups: usize,
}

/// Normalized resolved `FiLM` configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedFilmConfig {
    pub active: bool,
    pub shift: bool,
    pub groups: usize,
}

impl Default for ResolvedFilmConfig {
    fn default() -> Self {
        Self {
            active: false,
            shift: true,
            groups: 1,
        }
    }
}

impl FilmConfigJson {
    /// Normalizes a JSON `FiLM` entry into [`ResolvedFilmConfig`].
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] when an active `FiLM` entry specifies `groups == 0`.
    pub fn resolve(opt: Option<Self>, field_name: &str) -> Result<ResolvedFilmConfig, NamError> {
        let resolved = match opt {
            None | Some(Self::Flag(false)) => ResolvedFilmConfig::default(),
            Some(Self::Flag(true)) => ResolvedFilmConfig {
                active: true,
                shift: true,
                groups: 1,
            },
            Some(Self::Object(obj)) => ResolvedFilmConfig {
                active: obj.active,
                shift: obj.shift,
                groups: obj.groups,
            },
        };
        if resolved.active && resolved.groups == 0 {
            return Err(NamError::InvalidConfig(format!(
                "{field_name}.groups must be >= 1"
            )));
        }
        Ok(resolved)
    }
}

/// `layer1x1` configuration on a `WaveNet` `LayerArray`.
#[derive(Debug, Clone, Deserialize)]
pub struct Layer1x1ConfigJson {
    #[serde(default = "default_true")]
    pub active: bool,
    #[serde(default = "default_one")]
    pub groups: usize,
}

impl Default for Layer1x1ConfigJson {
    fn default() -> Self {
        Self {
            active: true,
            groups: 1,
        }
    }
}

/// `head1x1` configuration on a `WaveNet` `LayerArray`.
#[derive(Debug, Clone, Deserialize)]
pub struct Head1x1ConfigJson {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub out_channels: Option<usize>,
    #[serde(default = "default_one")]
    pub groups: usize,
}

/// Nested `head` rechannel descriptor on a `WaveNet` `LayerArray`.
#[derive(Debug, Clone, Deserialize)]
pub struct LayerArrayHeadJson {
    pub out_channels: usize,
    pub kernel_size: usize,
    pub bias: bool,
    #[serde(default = "default_one")]
    pub head_dilation: usize,
}

/// Slimmable `WaveNet` descriptor on a `LayerArray`.
#[derive(Debug, Clone, Deserialize)]
pub struct SlimmableConfigJson {
    pub method: String,
    #[serde(default)]
    pub kwargs: SlimmableKwargsJson,
}

/// Kwargs for `slice_channels_uniform`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SlimmableKwargsJson {
    #[serde(default)]
    pub allowed_channels: Option<Vec<usize>>,
}

/// One `LayerArray` inside a `WaveNet` config.
#[derive(Debug, Clone, Deserialize)]
pub struct WaveNetLayerArrayJson {
    pub input_size: usize,
    pub condition_size: usize,
    pub channels: usize,
    #[serde(default)]
    pub bottleneck: Option<usize>,
    #[serde(default)]
    pub kernel_size: Option<usize>,
    #[serde(default)]
    pub kernel_sizes: Option<Vec<usize>>,
    pub dilations: Vec<usize>,
    pub activation: ScalarOrVec<ActivationConfigJson>,
    #[serde(default)]
    pub gated: Option<bool>,
    #[serde(default)]
    pub gating_mode: Option<ScalarOrVec<String>>,
    #[serde(default)]
    pub secondary_activation: Option<ScalarOrVec<Option<ActivationConfigJson>>>,
    #[serde(default = "default_one")]
    pub groups_input: usize,
    #[serde(default = "default_one")]
    pub groups_input_mixin: usize,
    #[serde(default)]
    pub layer1x1: Option<Layer1x1ConfigJson>,
    #[serde(default)]
    pub head1x1: Option<Head1x1ConfigJson>,
    #[serde(default)]
    pub head: Option<LayerArrayHeadJson>,
    #[serde(default)]
    pub head_size: Option<usize>,
    #[serde(default)]
    pub head_bias: Option<bool>,
    #[serde(default)]
    pub conv_pre_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub conv_post_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub input_mixin_pre_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub input_mixin_post_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub activation_pre_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub activation_post_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub layer1x1_post_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub head1x1_post_film: Option<FilmConfigJson>,
    #[serde(default)]
    pub slimmable: Option<SlimmableConfigJson>,
}

/// Optional post-stack `Head` inside a `WaveNet` config.
#[derive(Debug, Clone, Deserialize)]
pub struct WaveNetPostHeadJson {
    #[serde(default)]
    pub in_channels: Option<usize>,
    pub channels: usize,
    pub out_channels: usize,
    pub kernel_sizes: Vec<usize>,
    pub activation: ActivationConfigJson,
}

/// Top-level `WaveNet` config JSON.
#[derive(Debug, Clone, Deserialize)]
pub struct WaveNetConfigJson {
    pub layers: Vec<WaveNetLayerArrayJson>,
    pub head_scale: f32,
    #[serde(default = "default_one")]
    pub in_channels: usize,
    #[serde(default)]
    pub condition_dsp: Option<Box<NamDocumentJson>>,
    #[serde(default)]
    pub head: Option<WaveNetPostHeadJson>,
}

/// Entry in `SlimmableContainer.config.submodels`.
#[derive(Debug, Clone, Deserialize)]
pub struct SlimmableSubmodelJson {
    pub max_value: f64,
    pub model: NamDocumentJson,
}

/// `SlimmableContainer` config JSON.
#[derive(Debug, Clone, Deserialize)]
pub struct SlimmableContainerConfigJson {
    pub submodels: Vec<SlimmableSubmodelJson>,
}

/// `Sequential` config JSON.
#[derive(Debug, Clone, Deserialize)]
pub struct SequentialConfigJson {
    pub models: Vec<NamDocumentJson>,
}
