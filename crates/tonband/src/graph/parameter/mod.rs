use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    fast_math::ext::FastMathExt,
    graph::{DataValue, ProcessContext},
};

// ─── Parameter Flags (CLAP-aligned) ──────────────────────────────────────────

/// Capability flags for a parameter, aligned with the CLAP specification.
///
/// These flags communicate to hosts and UIs what behaviors a parameter supports.
/// Multiple flags can be combined with bitwise OR.
///
/// # CLAP Alignment
/// Each flag maps 1:1 to the corresponding `CLAP_PARAM_IS_*` constant from
/// `clap/ext/params.h`, making host integration straightforward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct ParamFlags(pub u32);

impl ParamFlags {
    /// Integer values only (cast via truncation). Maps to `CLAP_PARAM_IS_STEPPED`.
    pub const STEPPED: Self = Self(1 << 0);
    /// Useful for periodic parameters like phase (wraps around).
    pub const PERIODIC: Self = Self(1 << 1);
    /// Not shown to the user; automation processing is optional.
    pub const HIDDEN: Self = Self(1 << 2);
    /// Cannot be changed by the host.
    pub const READONLY: Self = Self(1 << 3);
    /// Merges plugin and host bypass buttons. Implies STEPPED, min=0 max=1.
    pub const BYPASS: Self = Self(1 << 4);
    /// Automation can be recorded and played back.
    pub const AUTOMATABLE: Self = Self(1 << 5);
    /// Supports per-note-id automation.
    pub const AUTOMATABLE_PER_NOTE_ID: Self = Self(1 << 6);
    /// Supports per-key automation.
    pub const AUTOMATABLE_PER_KEY: Self = Self(1 << 7);
    /// Supports per-channel automation.
    pub const AUTOMATABLE_PER_CHANNEL: Self = Self(1 << 8);
    /// Supports per-port automation.
    pub const AUTOMATABLE_PER_PORT: Self = Self(1 << 9);
    /// Accepts modulation signal (additive offset on top of base value).
    pub const MODULATABLE: Self = Self(1 << 10);
    /// Supports per-note-id modulation.
    pub const MODULATABLE_PER_NOTE_ID: Self = Self(1 << 11);
    /// Supports per-key modulation.
    pub const MODULATABLE_PER_KEY: Self = Self(1 << 12);
    /// Supports per-channel modulation.
    pub const MODULATABLE_PER_CHANNEL: Self = Self(1 << 13);
    /// Supports per-port modulation.
    pub const MODULATABLE_PER_PORT: Self = Self(1 << 14);
    /// Changes affect output; must be delivered via `process()` if active.
    pub const REQUIRES_PROCESS: Self = Self(1 << 15);
    /// Represents an enumerated value. Implies STEPPED.
    pub const IS_ENUM: Self = Self(1 << 16);

    /// No flags set.
    pub const NONE: Self = Self(0);

    /// Returns true if `flag` is set in this flags value.
    #[inline]
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Returns the raw bitwise value.
    #[inline]
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Returns the union of two flag sets.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl core::ops::BitOr for ParamFlags {
    type Output = Self;
    #[inline]
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl core::ops::BitOrAssign for ParamFlags {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl core::ops::BitAnd for ParamFlags {
    type Output = Self;
    #[inline]
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

// ─── Parameter Format ────────────────────────────────────────────────────────

/// Physical unit a parameter's value is expressed in, parsed from [`ParameterDefinition::unit`].
///
/// Script front-ends author physical values in SI base units (seconds, hertz) and use this to
/// convert them into the unit each parameter declares, without per-module tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamUnit {
    /// Unitless: counts, ratios, indices and normalized amounts.
    None,
    /// Milliseconds (`"ms"`).
    Milliseconds,
    /// Seconds (`"s"`).
    Seconds,
    /// Hertz (`"Hz"`).
    Hertz,
    /// Decibels (`"dB"`, `"dBTP"`, `"LUFS"`).
    Decibels,
    /// Semitones (`"st"`).
    Semitones,
    /// Any other declared unit (`"px"`, `"rad"`, `"bits"`, `"fps"`, `"samples"`).
    Other,
}

impl ParamUnit {
    /// Declared unit spelling for milliseconds.
    pub const MILLISECONDS: &'static str = "ms";
    /// Declared unit spelling for seconds.
    pub const SECONDS: &'static str = "s";
    /// Declared unit spelling for hertz.
    pub const HERTZ: &'static str = "Hz";
    /// Declared unit spelling for decibels.
    pub const DECIBELS: &'static str = "dB";
    /// Declared unit spelling for true-peak decibels.
    pub const DECIBELS_TRUE_PEAK: &'static str = "dBTP";
    /// Declared unit spelling for integrated loudness.
    pub const LUFS: &'static str = "LUFS";
    /// Declared unit spelling for semitones.
    pub const SEMITONES: &'static str = "st";
    /// Milliseconds per second.
    pub const MILLISECONDS_PER_SECOND: f32 = 1000.0;

    /// Parses a declared unit string.
    #[must_use]
    pub fn parse(unit: &str) -> Self {
        match unit {
            "" => Self::None,
            Self::MILLISECONDS => Self::Milliseconds,
            Self::SECONDS => Self::Seconds,
            Self::HERTZ => Self::Hertz,
            Self::DECIBELS | Self::DECIBELS_TRUE_PEAK | Self::LUFS => Self::Decibels,
            Self::SEMITONES => Self::Semitones,
            _ => Self::Other,
        }
    }

    /// Converts a value given in the SI base unit (seconds for time) into this unit.
    #[must_use]
    pub fn from_si(self, value: f32) -> f32 {
        match self {
            Self::Milliseconds => value * Self::MILLISECONDS_PER_SECOND,
            Self::None
            | Self::Seconds
            | Self::Hertz
            | Self::Decibels
            | Self::Semitones
            | Self::Other => value,
        }
    }
}

/// How to format a parameter's value for display in DAW UIs.
///
/// Provides automatic human-readable formatting so hosts can display meaningful
/// values (e.g., "1.2 kHz" instead of "1200.0") and accept typed input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ParamFormat {
    /// Raw float with the specified number of decimal places (e.g., "0.50").
    #[default]
    Plain,
    /// Frequency with auto kHz scaling (e.g., "440 Hz", "1.2 kHz").
    Frequency,
    /// Decibels (e.g., "-3.0 dB", "-inf dB").
    Decibels,
    /// Percentage 0–100 (e.g., "50%").
    Percentage,
    /// Time in milliseconds with auto seconds scaling (e.g., "150 ms", "1.2 s").
    TimeMs,
    /// Use `enum_labels` for display.
    Enum,
    /// Semitones (e.g., "+3 st", "-12 st").
    Semitones,
    /// Beats per minute (e.g., "120 BPM").
    Bpm,
    /// Ratio (e.g., "4:1" for compressor).
    Ratio,
}

impl ParamFormat {
    /// Formats `value` into a human-readable string using this format style.
    ///
    /// For `Enum` format, pass the `enum_labels` from the `ParameterDefinition`.
    #[must_use]
    pub fn format_value(self, value: f32, unit: &str, enum_labels: Option<&[String]>) -> String {
        match self {
            Self::Plain => {
                if unit.is_empty() {
                    format_f32_compact(value)
                } else {
                    let mut s = format_f32_compact(value);
                    s.push(' ');
                    s.push_str(unit);
                    s
                }
            }
            Self::Frequency => {
                if value >= 1000.0 {
                    let mut s = format_f32_compact(value / 1000.0);
                    s.push_str(" kHz");
                    s
                } else {
                    let mut s = format_f32_compact(value);
                    s.push_str(" Hz");
                    s
                }
            }
            Self::Decibels => {
                if value <= -96.0 {
                    String::from("-inf dB")
                } else {
                    let mut s = format_f32_compact(value);
                    s.push_str(" dB");
                    s
                }
            }
            Self::Percentage => {
                let mut s = format_f32_compact(value * 100.0);
                s.push('%');
                s
            }
            Self::TimeMs => {
                if value >= 1000.0 {
                    let mut s = format_f32_compact(value / 1000.0);
                    s.push_str(" s");
                    s
                } else {
                    let mut s = format_f32_compact(value);
                    s.push_str(" ms");
                    s
                }
            }
            Self::Enum => {
                let idx = value as usize;
                if let Some(labels) = enum_labels {
                    labels.get(idx).cloned().unwrap_or_else(|| format!("{idx}"))
                } else {
                    format!("{idx}")
                }
            }
            Self::Semitones => {
                let v = crate::fast_math::ext::FastMathExt::fast_round(value) as i32;
                if v > 0 {
                    format!("+{v} st")
                } else {
                    format!("{v} st")
                }
            }
            Self::Bpm => {
                let mut s = format_f32_compact(value);
                s.push_str(" BPM");
                s
            }
            Self::Ratio => {
                let mut s = format_f32_compact(value);
                s.push_str(":1");
                s
            }
        }
    }
}

/// Formats an f32 compactly: no trailing zeros, max 2 decimal places.
fn format_f32_compact(value: f32) -> String {
    let mut buf = format!("{value:.2}");
    // Strip trailing zeros after decimal point
    if buf.contains('.') {
        let trimmed = buf.trim_end_matches('0').trim_end_matches('.');
        buf.truncate(trimmed.len());
    }
    buf
}

// ─── Note Expression ─────────────────────────────────────────────────────────

/// Per-note expression types, aligned with the CLAP specification.
///
/// Note expressions are sample-accurate statements of value (not cumulative).
/// They target specific voices using (port, channel, key, `note_id`) addressing
/// with -1 wildcards.
///
/// # CLAP Alignment
/// Maps to `CLAP_NOTE_EXPRESSION_*` constants from `clap/events.h`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum NoteExpression {
    /// Per-note volume offset. Range: 0..4, plain = 20 * log(x).
    Volume(f64),
    /// Per-note pan. 0 = left, 0.5 = center, 1 = right.
    Pan(f64),
    /// Relative tuning in semitones, -120 to +120 (equal temperament).
    /// The resulting note is retuned by `100 * value` cents.
    Tuning(f64),
    /// Vibrato amount. 0..1.
    Vibrato(f64),
    /// Expression (CC11 equivalent). 0..1.
    Expression(f64),
    /// Brightness (CC74 / MPE Timbre). 0..1.
    Brightness(f64),
    /// Channel pressure per note. 0..1.
    Pressure(f64),
}

impl NoteExpression {
    /// Returns the CLAP expression ID for this expression type.
    #[inline]
    #[must_use]
    pub const fn clap_id(&self) -> i32 {
        match self {
            Self::Volume(_) => 0,
            Self::Pan(_) => 1,
            Self::Tuning(_) => 2,
            Self::Vibrato(_) => 3,
            Self::Expression(_) => 4,
            Self::Brightness(_) => 5,
            Self::Pressure(_) => 6,
        }
    }

    /// Returns the expression value.
    #[inline]
    #[must_use]
    pub const fn value(&self) -> f64 {
        match self {
            Self::Volume(v)
            | Self::Pan(v)
            | Self::Tuning(v)
            | Self::Vibrato(v)
            | Self::Expression(v)
            | Self::Brightness(v)
            | Self::Pressure(v) => *v,
        }
    }
}

// ─── Modulation Scaling & Curve ──────────────────────────────────────────────

/// Scaling curve applied to modulation depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ScalingCurve {
    #[default]
    Linear,
    Exponential,
    Logarithmic,
}

impl ScalingCurve {
    /// Applies the scaling curve transformation to a gain / modulation value.
    #[inline]
    #[must_use]
    pub fn apply(self, gain: f32) -> f32 {
        match self {
            Self::Linear => gain,
            Self::Exponential => gain * gain.abs(),
            Self::Logarithmic => {
                let abs_gain = gain.abs();
                if abs_gain < 1e-10 {
                    0.0
                } else {
                    abs_gain.fast_sqrt() * if gain < 0.0 { -1.0 } else { 1.0 }
                }
            }
        }
    }
}

/// Polarity mode for modulation signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum PolarityMode {
    #[default]
    Bipolar,
    Unipolar,
}

// ─── Modulation Source ────────────────────────────────────────────────────────

/// The source of a modulation signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModulationSource {
    /// An internal automation curve (e.g. from the Arranger).
    Curve(usize),
    /// An output port from another node (e.g. Sequencer CV output).
    Port(crate::graph::DenseNodeId, usize),
    /// An output port from a voice-local node (for polyphonic graph stacking).
    VoicePort(crate::graph::DenseNodeId, usize),
}

/// Compiled runtime representation of a node parameter modulation binding.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CompiledNodeModulation {
    /// Target parameter local index within the node.
    pub target_param_idx: u32,
    /// Modulation source (Port, `VoicePort`, or Curve).
    pub source: ModulationSource,
    /// Depth scaling factor / amount (default 1.0).
    pub amount: f32,
    /// Scaling curve (Linear, Exponential, Logarithmic).
    pub curve: ScalingCurve,
    /// Signal polarity mode (Bipolar, Unipolar).
    pub polarity: PolarityMode,
}

// ─── Parameter Definition ────────────────────────────────────────────────────

/// Trait implemented by `#[repr(u8)]` discrete parameter enums via `#[derive(ParamEnum)]`.
pub trait ParamEnum: Copy + Sized + 'static {
    /// Default variant (variant at index `0`).
    const DEFAULT: Self;
    /// Total number of enum variants (`0..COUNT`).
    const COUNT: usize;
    /// Canonical `#tag` name for each variant index `0..COUNT`.
    const CANONICAL_TAGS: &'static [&'static str];
    /// Additional accepted `(alias_tag, variant_index)` pairs.
    const ALIASES: &'static [(&'static str, usize)];

    /// Converts a 0-based variant index into `Some(Self)`.
    #[must_use]
    fn from_index(idx: usize) -> Option<Self>;

    /// Converts `self` into its 0-based variant index.
    #[must_use]
    fn to_index(self) -> usize;

    /// Clamps and rounds a floating-point parameter value to a valid variant.
    #[inline]
    #[must_use]
    fn from_param(val: f32) -> Self {
        let clamped = if val.is_finite() && val >= 0.0 {
            (val + 0.5) as usize
        } else {
            0
        };
        Self::from_index(clamped.min(Self::COUNT.saturating_sub(1))).unwrap_or(Self::DEFAULT)
    }

    /// Returns the canonical `#tag` string (without leading `#`) for `self`.
    #[inline]
    #[must_use]
    fn canonical_tag(self) -> &'static str {
        Self::CANONICAL_TAGS
            .get(self.to_index())
            .copied()
            .unwrap_or("")
    }

    /// Resolves a canonical tag or alias (with or without a leading `#`, ASCII case-insensitive)
    /// into its enum variant.
    #[inline]
    #[must_use]
    fn from_tag(tag: &str) -> Option<Self> {
        let normalized = tag.trim().strip_prefix('#').unwrap_or_else(|| tag.trim());
        for (idx, &canonical) in Self::CANONICAL_TAGS.iter().enumerate() {
            if canonical.eq_ignore_ascii_case(normalized) {
                return Self::from_index(idx);
            }
        }
        for &(alias, idx) in Self::ALIASES {
            if alias.eq_ignore_ascii_case(normalized) {
                return Self::from_index(idx);
            }
        }
        None
    }
}

/// Definition of a parameter for UI generation and host integration.
///
/// Contains all metadata needed for:
/// - DAW automation lanes (name, range, formatting)
/// - UI generation (label, unit, flags)
/// - Host parameter scanning (flags, module path)
/// - Delta serialization (stable ID for out-of-process UI)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct ParameterDefinition {
    /// Internal name of the parameter (must match `set_parameter`).
    pub name: String,
    /// Display name.
    pub label: String,
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// Default value.
    pub default: f32,
    /// Step size (if applicable).
    pub step: Option<f32>,
    /// Unit suffix (e.g. "Hz").
    pub unit: String,
    /// For enum/integer params.
    pub is_integer: bool,
    /// Labels for enum values (index = value).
    pub enum_labels: Option<Vec<String>>,
    /// Additional accepted `(alias_tag, variant_index)` pairs for enum parameters.
    #[serde(default)]
    pub enum_aliases: Vec<(String, usize)>,
    /// Documentation for the parameter.
    pub doc: String,
    /// CLAP-aligned capability flags.
    #[serde(default)]
    pub flags: ParamFlags,
    /// Module/group path for parameter hierarchy (e.g. "Oscillator/Filter").
    /// Uses '/' as separator, matching CLAP's `clap_param_info.module`.
    #[serde(default)]
    pub module: String,
    /// Display formatting style for this parameter's value.
    #[serde(default)]
    pub format: ParamFormat,
    /// The name of the group this parameter belongs to, if any.
    #[serde(default)]
    pub group: Option<String>,
    /// The index within the group, if this parameter belongs to a group.
    #[serde(default)]
    pub group_index: Option<usize>,
}

impl ParameterDefinition {
    pub fn new(
        name: impl Into<String>,
        label: impl Into<String>,
        min: f32,
        max: f32,
        default: f32,
    ) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            min,
            max,
            default,
            step: None,
            unit: String::new(),
            is_integer: false,
            enum_labels: None,
            enum_aliases: Vec::new(),
            doc: String::new(),
            flags: ParamFlags(ParamFlags::AUTOMATABLE.0),
            module: String::new(),
            format: ParamFormat::Plain,
            group: None,
            group_index: None,
        }
    }

    #[must_use]
    pub fn with_group(mut self, group: impl Into<String>, index: usize) -> Self {
        self.group = Some(group.into());
        self.group_index = Some(index);
        self
    }

    #[must_use]
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        // Auto-detect format from unit if not explicitly set
        if self.format == ParamFormat::Plain {
            self.format = match self.unit.as_str() {
                "Hz" | "kHz" => ParamFormat::Frequency,
                "dB" => ParamFormat::Decibels,
                "%" => ParamFormat::Percentage,
                "ms" | "s" => ParamFormat::TimeMs,
                "st" => ParamFormat::Semitones,
                "BPM" | "bpm" => ParamFormat::Bpm,
                _ => ParamFormat::Plain,
            };
        }
        self
    }

    #[must_use]
    pub const fn with_step(mut self, step: f32) -> Self {
        self.step = Some(step);
        self
    }

    #[must_use]
    pub fn with_doc(mut self, doc: impl Into<String>) -> Self {
        self.doc = doc.into();
        self
    }

    /// Sets CLAP-aligned parameter flags.
    #[must_use]
    pub const fn with_flags(mut self, flags: ParamFlags) -> Self {
        self.flags = flags;
        self
    }

    /// Sets the module/group path (e.g. "Oscillator/Filter").
    #[must_use]
    pub fn with_module(mut self, module: impl Into<String>) -> Self {
        self.module = module.into();
        self
    }

    /// Sets the display format style.
    #[must_use]
    pub const fn with_format(mut self, format: ParamFormat) -> Self {
        self.format = format;
        self
    }

    #[must_use]
    pub fn as_enum(mut self, labels: Vec<String>) -> Self {
        self.enum_labels = Some(labels);
        self.is_integer = true;
        self.flags |= ParamFlags::STEPPED | ParamFlags::IS_ENUM;
        self.format = ParamFormat::Enum;
        self
    }

    /// Attaches additional `(alias_tag, variant_index)` pairs accepted by [`Self::resolve_enum_tag`].
    #[must_use]
    pub fn with_enum_aliases(mut self, aliases: &[(&'static str, usize)]) -> Self {
        self.enum_aliases = aliases.iter().map(|&(a, i)| (String::from(a), i)).collect();
        self
    }

    /// Configures this parameter from a [`ParamEnum`] type.
    #[must_use]
    pub fn with_param_enum<E: ParamEnum>(self) -> Self {
        let labels = E::CANONICAL_TAGS.iter().map(|&s| String::from(s)).collect();
        self.as_enum(labels).with_enum_aliases(E::ALIASES)
    }

    /// Resolves a symbolic `#tag` or alias string to its 0-based enum variant index as `f32`.
    #[must_use]
    pub fn resolve_enum_tag(&self, tag: &str) -> Option<f32> {
        let cleaned = tag.trim().trim_start_matches(['#', ':']).trim();
        if cleaned.is_empty() {
            return None;
        }
        let matches_tag = |candidate: &str| {
            candidate.eq_ignore_ascii_case(cleaned)
                || crate::modules::registry::eq_ident_normalized(candidate, cleaned)
        };
        if let Some(labels) = &self.enum_labels
            && let Some(idx) = labels.iter().position(|l| matches_tag(l))
        {
            return Some(idx as f32);
        }
        self.enum_aliases
            .iter()
            .find(|(alias, _)| matches_tag(alias))
            .map(|&(_, idx)| idx as f32)
    }

    pub fn new_int(
        name: impl Into<String>,
        label: impl Into<String>,
        min: f32,
        max: f32,
        default: f32,
    ) -> Self {
        Self::new(name, label, min, max, default).as_integer()
    }

    /// Declared unit tag for string-valued parameters (e.g. `Tuning.scl_data`).
    pub const UNIT_STRING: &'static str = "string";

    /// The physical unit of [`Self::unit`].
    #[must_use]
    pub fn unit_kind(&self) -> ParamUnit {
        ParamUnit::parse(&self.unit)
    }

    /// Returns `true` when this parameter carries a string value (`set_string_parameter` /
    /// `get_string_parameter`) rather than a numeric `DataValue::Control` scalar.
    #[must_use]
    pub fn is_string(&self) -> bool {
        self.unit.eq_ignore_ascii_case(Self::UNIT_STRING)
    }

    /// Marks the parameter as discrete (an index, count or on/off switch): hosts and UIs step
    /// it in whole numbers.
    #[must_use]
    pub const fn as_integer(mut self) -> Self {
        self.is_integer = true;
        self.flags = self.flags.union(ParamFlags::STEPPED);
        self
    }

    pub fn new_enum(
        name: impl Into<String>,
        label: impl Into<String>,
        labels: Vec<String>,
        default_index: usize,
    ) -> Self {
        if labels.is_empty() {
            crate::logging::error!("ParameterDefinition::new_enum called with empty labels!");
        }
        let max = if labels.is_empty() {
            0.0
        } else {
            (labels.len() - 1) as f32
        };
        Self {
            name: name.into(),
            label: label.into(),
            min: 0.0,
            max,
            default: default_index as f32,
            step: Some(1.0),
            unit: String::new(),
            is_integer: true,
            enum_labels: Some(labels),
            enum_aliases: Vec::new(),
            doc: String::new(),
            flags: ParamFlags::AUTOMATABLE
                .union(ParamFlags::STEPPED)
                .union(ParamFlags::IS_ENUM),
            module: String::new(),
            format: ParamFormat::Enum,
            group: None,
            group_index: None,
        }
    }

    /// Formats the given value for display using this parameter's format style.
    ///
    /// # Examples
    /// ```rust
    /// # use tonband::graph::parameter::ParameterDefinition;
    /// let p = ParameterDefinition::new("freq", "Frequency", 20.0, 20000.0, 440.0).with_unit("Hz");
    /// assert_eq!(p.value_to_text(1200.0), "1.2 kHz");
    /// assert_eq!(p.value_to_text(440.0), "440 Hz");
    /// ```
    #[must_use]
    pub fn value_to_text(&self, value: f32) -> String {
        self.format
            .format_value(value, &self.unit, self.enum_labels.as_deref())
    }

    /// Attempts to parse a display string back to a parameter value.
    ///
    /// Supports common suffixes: "kHz" (×1000), "%" (÷100), "ms", "s" (×1000).
    /// Returns `None` if the string cannot be parsed.
    #[must_use]
    pub fn text_to_value(&self, text: &str) -> Option<f32> {
        let text = text.trim();

        // Handle enum: look up label index
        if let Some(labels) = &self.enum_labels
            && let Some(idx) = labels.iter().position(|l| l.eq_ignore_ascii_case(text))
        {
            return Some(idx as f32);
        }

        // Strip known suffixes and apply multipliers
        let (numeric_str, multiplier) = if let Some(s) = text.strip_suffix("kHz") {
            (s.trim(), 1000.0)
        } else if let Some(s) = text.strip_suffix("Hz") {
            (s.trim(), 1.0)
        } else if let Some(s) = text.strip_suffix("dB") {
            (s.trim(), 1.0)
        } else if let Some(s) = text.strip_suffix('%') {
            (s.trim(), 0.01)
        } else if let Some(s) = text.strip_suffix("ms") {
            (s.trim(), 1.0)
        } else if let Some(s) = text.strip_suffix('s') {
            (s.trim(), 1000.0) // "s" → convert to ms
        } else if let Some(s) = text.strip_suffix("st") {
            (s.trim(), 1.0)
        } else if let Some(s) = text.strip_suffix("BPM") {
            (s.trim(), 1.0)
        } else if let Some(s) = text.strip_suffix(":1") {
            (s.trim(), 1.0)
        } else {
            (text, 1.0)
        };

        // Handle "-inf" for decibels
        if numeric_str == "-inf" && self.format == ParamFormat::Decibels {
            return Some(self.min);
        }

        // Strip leading '+' for semitones
        let numeric_str = numeric_str.strip_prefix('+').unwrap_or(numeric_str);

        let Ok(parsed) = numeric_str.parse::<f32>() else {
            return None;
        };
        if !parsed.is_finite() {
            return None;
        }
        let scaled = parsed * multiplier;
        scaled.is_finite().then(|| scaled.clamp(self.min, self.max))
    }
}

/// Smoothes parameter changes to avoid clicks.
///
/// The smoothing coefficient is derived from a time constant and the sample rate,
/// ensuring consistent smoothing speed at any sample rate. Use [`Self::set_sample_rate`]
/// to configure.
#[derive(Debug, Clone)]
pub struct GraphParameterSmoother {
    /// Current smoothed value.
    pub current_value: f32,
    /// Target value to smooth towards.
    pub target_value: f32,
    /// Smoothing coefficient (per-sample). Derived from `smoothing_time_ms` and sample rate.
    pub coefficient: f32,
    /// Smoothing time constant in milliseconds. Controls how fast the smoother
    /// converges (≈63% of the way to target in this many ms).
    pub smoothing_time_ms: f32,
    /// Sample rate for which `coefficient` was last computed.
    last_sample_rate: f32,
}

/// Default smoothing time in milliseconds (~5ms gives responsive, click-free transitions).
const DEFAULT_SMOOTHING_TIME_MS: f32 = 5.0;
/// Default sample rate in Hz used when constructing a smoother.
const DEFAULT_SMOOTHER_SAMPLE_RATE_HZ: f32 = 44_100.0;

/// Compute the one-pole smoothing coefficient from a time constant and sample rate.
///
/// `alpha = 1 - exp(-1 / (time_ms * 0.001 * sample_rate))`
///
/// Returns a value in (0, 1). Higher sample rates produce smaller alpha,
/// keeping the smoothing duration constant in wall-clock time.
#[inline]
fn smoothing_coefficient(time_ms: f32, sample_rate: f32) -> f32 {
    if time_ms <= 0.0 || sample_rate <= 0.0 {
        return 1.0; // instant snap
    }
    let tau_samples = time_ms * 0.001 * sample_rate;
    1.0 - (-1.0 / tau_samples).fast_exp()
}

impl Default for GraphParameterSmoother {
    fn default() -> Self {
        Self {
            current_value: 0.0,
            target_value: 0.0,
            // Sensible default at 44.1kHz; will be recalculated on set_sample_rate.
            coefficient: smoothing_coefficient(
                DEFAULT_SMOOTHING_TIME_MS,
                DEFAULT_SMOOTHER_SAMPLE_RATE_HZ,
            ),
            smoothing_time_ms: DEFAULT_SMOOTHING_TIME_MS,
            last_sample_rate: DEFAULT_SMOOTHER_SAMPLE_RATE_HZ,
        }
    }
}

impl GraphParameterSmoother {
    #[must_use]
    pub fn new(initial_value: f32) -> Self {
        let safe = if initial_value.is_finite() {
            initial_value
        } else {
            0.0
        };
        Self {
            current_value: safe,
            target_value: safe,
            coefficient: smoothing_coefficient(
                DEFAULT_SMOOTHING_TIME_MS,
                DEFAULT_SMOOTHER_SAMPLE_RATE_HZ,
            ),
            smoothing_time_ms: DEFAULT_SMOOTHING_TIME_MS,
            last_sample_rate: DEFAULT_SMOOTHER_SAMPLE_RATE_HZ,
        }
    }

    /// Creates a smoother with a specific smoothing time in milliseconds.
    #[must_use]
    pub fn with_time_ms(initial_value: f32, time_ms: f32) -> Self {
        let safe = if initial_value.is_finite() {
            initial_value
        } else {
            0.0
        };
        let safe_ms = if time_ms.is_finite() {
            time_ms
        } else {
            DEFAULT_SMOOTHING_TIME_MS
        };
        Self {
            current_value: safe,
            target_value: safe,
            coefficient: smoothing_coefficient(safe_ms, DEFAULT_SMOOTHER_SAMPLE_RATE_HZ),
            smoothing_time_ms: safe_ms,
            last_sample_rate: DEFAULT_SMOOTHER_SAMPLE_RATE_HZ,
        }
    }

    /// Recalculates the smoothing coefficient for the given sample rate.
    ///
    /// Call this whenever the sample rate changes (e.g. at the start of each
    /// process block when `context.sample_rate` may have changed).
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate.is_finite() && (self.last_sample_rate - sample_rate).abs() > 0.5 {
            self.last_sample_rate = sample_rate;
            self.coefficient = smoothing_coefficient(self.smoothing_time_ms, sample_rate);
        }
    }

    /// Sets the smoothing time in milliseconds and recalculates the coefficient.
    #[inline]
    pub fn set_smoothing_time_ms(&mut self, time_ms: f32, sample_rate: f32) {
        if !time_ms.is_finite() || !sample_rate.is_finite() {
            return;
        }
        if (self.smoothing_time_ms - time_ms).abs() > 1e-6
            || (self.last_sample_rate - sample_rate).abs() > 0.5
        {
            self.smoothing_time_ms = time_ms;
            self.last_sample_rate = sample_rate;
            self.coefficient = smoothing_coefficient(time_ms, sample_rate);
        }
    }

    pub const fn reset(&mut self, value: f32) {
        if value.is_finite() {
            self.current_value = value;
            self.target_value = value;
        }
    }

    pub const fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target_value = target;
        }
    }

    #[must_use]
    #[inline]
    pub const fn current(&self) -> f32 {
        self.current_value
    }

    #[must_use]
    #[inline]
    pub const fn target(&self) -> f32 {
        self.target_value
    }

    #[must_use]
    #[inline]
    pub fn next_value(&mut self) -> f32 {
        if !self.current_value.is_finite() {
            self.current_value = if self.target_value.is_finite() {
                self.target_value
            } else {
                0.0
            };
        }
        if !self.target_value.is_finite() {
            self.target_value = self.current_value;
        }
        if self.current_value == self.target_value {
            return self.current_value;
        }
        self.current_value += (self.target_value - self.current_value) * self.coefficient;
        if (self.current_value - self.target_value).abs() < 1e-6 {
            self.current_value = self.target_value;
        }
        // Snap to zero if value is extremely small to avoid denormals.
        if self.current_value.abs() < 1e-30 {
            self.current_value = 0.0;
        }
        self.current_value
    }

    #[must_use]
    pub fn is_stable(&self) -> bool {
        (self.current_value - self.target_value).abs() < 1e-4
    }

    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.current_value == self.target_value
    }

    /// Advances the smoother by `n` samples in O(1) using the closed-form
    /// exponential decay: `current = target + (current - target) * (1 - α)^n`.
    ///
    /// This is equivalent to calling [`Self::next_value`] `n` times but without
    /// the per-sample loop overhead. Useful when only the final smoothed value
    /// is needed (e.g. per-block coefficient updates).
    pub fn advance_n(&mut self, n: usize) {
        if !self.current_value.is_finite() {
            self.current_value = if self.target_value.is_finite() {
                self.target_value
            } else {
                0.0
            };
        }
        if !self.target_value.is_finite() {
            self.target_value = self.current_value;
        }
        if n == 0 || self.current_value == self.target_value {
            return;
        }
        // (1 - coefficient) is the per-sample decay factor.
        // Raising it to the n-th power gives the total decay over n samples.
        let decay = (1.0_f32 - self.coefficient).fast_powf(n as f32);
        self.current_value = self.target_value + (self.current_value - self.target_value) * decay;
        // Snap to target when close enough (matches next_value threshold).
        if (self.current_value - self.target_value).abs() < 1e-6 {
            self.current_value = self.target_value;
        }
        // Snap to zero to avoid denormals (matches next_value threshold).
        if self.current_value.abs() < 1e-30 {
            self.current_value = 0.0;
        }
    }

    pub fn get_smoothed_buffer_from_mod(
        &mut self,
        mod_buf: Option<&[f32]>,
        frames: usize,
        output: &mut [f32],
    ) {
        if let Some(b) = mod_buf {
            let len = b.len().min(output.len());
            self.fill_ramp(len, &mut output[..len]);
            for i in 0..len {
                let m = if b[i].is_finite() { b[i] } else { 0.0 };
                output[i] += m;
            }
            if len < output.len() {
                let last_mod = b.last().copied().filter(|m| m.is_finite()).unwrap_or(0.0);
                let last_val = self.current_value + last_mod;
                output[len..].fill(last_val);
                self.current_value = last_val;
                // Don't accumulate last_mod into target_value — that causes
                // unbounded drift over repeated calls with modulation.
            } else if len > 0 {
                self.current_value = output[len - 1];
            }
        } else {
            self.fill_ramp(frames, output);
        }
    }

    pub fn get_smoothed_parameter_buffer(
        &mut self,
        context: &ProcessContext,
        param_idx: Option<usize>,
        mod_val_opt: Option<&DataValue>,
        frames: usize,
        output: &mut [f32],
    ) {
        if let Some(val) = mod_val_opt {
            // Audio-rate or port modulation overrides arranger automation
            self.get_smoothed_buffer(Some(val), frames, output);
        } else if let Some(idx) = param_idx {
            if idx < context.param_slices.len()
                && let Some(auto_slice) = context.param_slices[idx]
            {
                self.copy_and_backfill_slice(auto_slice, output.len(), output);
            } else {
                self.get_smoothed_buffer(None, frames, output);
            }
        } else {
            // Standard smoother fallback
            self.get_smoothed_buffer(None, frames, output);
        }
    }

    pub fn get_smoothed_buffer(
        &mut self,
        input: Option<&DataValue>,
        frames: usize,
        output: &mut [f32],
    ) {
        match input {
            Some(DataValue::Audio(auto_vec)) => {
                self.copy_and_backfill_slice(auto_vec.buffer.as_vec(), frames, output);
            }
            Some(DataValue::Automation(auto_buf)) => {
                self.copy_and_backfill_slice(auto_buf.audio.buffer.as_vec(), frames, output);
            }
            Some(DataValue::Control(v)) => {
                if v.is_finite() {
                    self.target_value = *v;
                }
                self.fill_ramp(frames, output);
            }
            None | Some(_) => {
                self.fill_ramp(frames, output);
            }
        }
    }

    fn copy_and_backfill_slice(&mut self, slice: &[f32], frames: usize, output: &mut [f32]) {
        let fallback = if self.target_value.is_finite() {
            self.target_value
        } else if self.current_value.is_finite() {
            self.current_value
        } else {
            0.0
        };
        let len = slice.len().min(output.len()).min(frames);
        for (dst, &src) in output[..len].iter_mut().zip(&slice[..len]) {
            *dst = if src.is_finite() { src } else { fallback };
        }
        if len < output.len() {
            let last = slice
                .last()
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(fallback);
            output[len..].fill(last);
            self.current_value = last;
            self.target_value = last;
        } else if len > 0 {
            self.current_value = output[len - 1];
            self.target_value = self.current_value;
        }
    }

    fn fill_ramp(&mut self, frames: usize, output: &mut [f32]) {
        if self.current_value == self.target_value {
            let n = frames.min(output.len());
            output[..n].fill(self.current_value);
            return;
        }
        let alpha = self.coefficient;
        for out in output.iter_mut().take(frames) {
            self.current_value =
                self.current_value + (self.target_value - self.current_value) * alpha;
            *out = self.current_value;
        }
        if (self.current_value - self.target_value).abs() < 1e-6 {
            self.current_value = self.target_value;
        }
        // Snap to zero if value is extremely small to avoid denormals.
        if self.current_value.abs() < 1e-30 {
            self.current_value = 0.0;
        }
    }

    #[inline]
    pub fn next_smoothed(&mut self) -> f32 {
        self.next_value()
    }

    /// Advances the smoother by `frames` samples without returning intermediate values.
    ///
    /// Use this when you only need the final `current_value` after the block
    /// (e.g. per-block coefficient calculation). More efficient than calling
    /// `next_value()` in a loop and avoids discarding return values.
    #[inline]
    pub fn advance_by(&mut self, frames: usize) {
        if frames == 0 || self.current_value == self.target_value {
            return;
        }
        let alpha = self.coefficient;
        for _ in 0..frames {
            self.current_value += (self.target_value - self.current_value) * alpha;
        }
        if (self.current_value - self.target_value).abs() < 1e-6 {
            self.current_value = self.target_value;
        }
        if self.current_value.abs() < 1e-30 {
            self.current_value = 0.0;
        }
    }
}

#[cfg(test)]
mod tests;
