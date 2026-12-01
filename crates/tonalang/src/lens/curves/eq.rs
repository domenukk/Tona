//! 4-band Parametric EQ AST lens extraction and surgical `.eq(...)` mutation (`M40.5`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::{graph::ParamEnum as _, modules::eq::EqBandShape};
use serde::{Deserialize, Serialize};

use super::{
    ByteSpan, ParsedArg, TrackDeclSite, format_frequency_hz, format_gain_db_value,
    locate_track_declaration, rebuild_call_arguments, resolve_freq_hz, resolve_gain_db,
    tokenize_for_curve_lens,
};
use crate::{
    lens::{SurgicalEditResult, apply_surgical_replacement, values::format_clean_number},
    lexer::Lexer,
};

/// 4-band Parametric EQ band identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqBandId {
    /// Low band (Band 1, defaults to `#low_shelf`).
    Low,
    /// First parametric mid band (Band 2, defaults to `#bell`).
    Mid1,
    /// Second parametric mid band (Band 3, defaults to `#bell`).
    Mid2,
    /// High band (Band 4, defaults to `#high_shelf`).
    High,
}

const DEFAULT_LOW_FREQ_HZ: f64 = 100.0;
const DEFAULT_MID1_FREQ_HZ: f64 = 500.0;
const DEFAULT_MID2_FREQ_HZ: f64 = 2_000.0;
const DEFAULT_HIGH_FREQ_HZ: f64 = 5_000.0;

impl EqBandId {
    /// Converts a 0-indexed band index (`0..=3`) to [`EqBandId`], matching [`Self::from_wire_slug`].
    #[must_use]
    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Low),
            1 => Some(Self::Mid1),
            2 => Some(Self::Mid2),
            3 => Some(Self::High),
            _ => None,
        }
    }

    /// Parses a wire band identifier (`"low"`, `"mid1"`/`"peak1"`, `"mid2"`/`"peak2"`, `"high"`, or `"0".."3"`).
    #[must_use]
    pub fn from_wire_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" | "band0" | "band_0" | "0" => Some(Self::Low),
            "mid1" | "mid" | "peak1" | "band1" | "band_1" | "1" => Some(Self::Mid1),
            "mid2" | "peak2" | "band2" | "band_2" | "2" => Some(Self::Mid2),
            "high" | "band3" | "band_3" | "3" => Some(Self::High),
            _ => None,
        }
    }

    /// Primary gain parameter name for this band (`"low"`, `"mid"`, `"peak2_gain"`, `"high"`).
    #[must_use]
    pub const fn gain_param_name(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Mid1 => "mid",
            Self::Mid2 => "peak2_gain",
            Self::High => "high",
        }
    }

    /// Frequency parameter name for this band (`"low_freq"`, `"mid_freq"`, `"peak2_freq"`, `"high_freq"`).
    #[must_use]
    pub const fn freq_param_name(&self) -> &'static str {
        match self {
            Self::Low => "low_freq",
            Self::Mid1 => "mid_freq",
            Self::Mid2 => "peak2_freq",
            Self::High => "high_freq",
        }
    }

    /// Q / bandwidth parameter name for this band (`"low_q"`, `"mid_q"`, `"peak2_q"`, `"high_q"`).
    #[must_use]
    pub const fn q_param_name_opt(&self) -> Option<&'static str> {
        Some(self.q_param_name())
    }

    /// Q / bandwidth parameter name for this band (`"low_q"`, `"mid_q"`, `"peak2_q"`, `"high_q"`).
    #[must_use]
    pub const fn q_param_name(&self) -> &'static str {
        match self {
            Self::Low => "low_q",
            Self::Mid1 => "mid_q",
            Self::Mid2 => "peak2_q",
            Self::High => "high_q",
        }
    }

    /// Shape parameter name on `EqNode` (`"low_shape"`, `"peak1_shape"`, `"peak2_shape"`, `"high_shape"`).
    #[must_use]
    pub const fn shape_param_name(&self) -> &'static str {
        match self {
            Self::Low => "low_shape",
            Self::Mid1 => "peak1_shape",
            Self::Mid2 => "peak2_shape",
            Self::High => "high_shape",
        }
    }

    /// Canonical default frequency in Hz for this band (matches `audio_engine::modules::eq::EqNode`).
    #[must_use]
    pub const fn default_freq_hz(&self) -> f64 {
        match self {
            Self::Low => DEFAULT_LOW_FREQ_HZ,
            Self::Mid1 => DEFAULT_MID1_FREQ_HZ,
            Self::Mid2 => DEFAULT_MID2_FREQ_HZ,
            Self::High => DEFAULT_HIGH_FREQ_HZ,
        }
    }

    /// Canonical default gain in dB for this band.
    #[must_use]
    pub const fn default_gain_db(&self) -> f64 {
        0.0
    }

    /// Canonical default Q factor for this band.
    #[must_use]
    pub const fn default_q(&self) -> f64 {
        match self {
            Self::Low | Self::High => 0.707,
            Self::Mid1 | Self::Mid2 => 1.0,
        }
    }

    /// Canonical default [`EqBandShape`] for this band.
    #[must_use]
    pub const fn default_shape(&self) -> EqBandShape {
        match self {
            Self::Low => EqBandShape::LowShelf,
            Self::Mid1 | Self::Mid2 => EqBandShape::Bell,
            Self::High => EqBandShape::HighShelf,
        }
    }
}

fn default_band_shape_tag() -> String {
    String::from("bell")
}

/// Parses a `#tag`, canonical name, alias, or numeric index (`0..=5`) into [`EqBandShape`] using
/// the [`audio_engine::graph::ParamEnum`] SSOT.
#[must_use]
pub fn parse_eq_band_shape_wire(raw: &str) -> Option<EqBandShape> {
    let clean = raw
        .trim()
        .trim_start_matches(['#', ':'])
        .replace('-', "_")
        .to_ascii_lowercase();
    if clean.is_empty() {
        return None;
    }
    if clean.bytes().all(|b| b.is_ascii_digit()) {
        return match clean.parse::<usize>() {
            Ok(idx) => EqBandShape::from_index(idx),
            Err(err) => {
                tracing::trace!(raw = clean, error = %err, "Invalid numeric EQ shape index");
                None
            }
        };
    }
    for (idx, &canon) in EqBandShape::CANONICAL_TAGS.iter().enumerate() {
        if canon.eq_ignore_ascii_case(&clean) {
            return EqBandShape::from_index(idx);
        }
    }
    for &(alias, idx) in EqBandShape::ALIASES {
        if alias.eq_ignore_ascii_case(&clean) {
            return EqBandShape::from_index(idx);
        }
    }
    None
}

fn resolve_shape_arg(arg: &ParsedArg) -> Option<EqBandShape> {
    if let Some(ref tag) = arg.symbol_tag
        && let Some(sh) = parse_eq_band_shape_wire(tag)
    {
        return Some(sh);
    }
    let num = arg.num_value?;
    if !num.is_finite() || num < 0.0 {
        return None;
    }
    EqBandShape::from_index(num.round() as usize)
}

/// Direct-AST projection of a single band in a 4-band Parametric EQ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqBandLens {
    /// Band identifier (`Low`, `Mid1`, `Mid2`, `High`).
    pub band: EqBandId,
    /// Center / cutoff frequency in Hz.
    pub freq_hz: f64,
    /// Boost or attenuation gain in dB.
    pub gain_db: f64,
    /// Bandwidth Q factor.
    pub q: f64,
    /// Canonical `ParamEnum` shape tag (`"hpf"`, `"low_shelf"`, `"bell"`, `"notch"`, `"high_shelf"`, `"lpf"`).
    #[serde(default = "default_band_shape_tag")]
    pub shape: String,
    /// Byte span of the frequency argument in `.tona` source code if explicitly present.
    pub freq_span: Option<ByteSpan>,
    /// Byte span of the gain argument in `.tona` source code if explicitly present.
    pub gain_span: Option<ByteSpan>,
    /// Byte span of the Q argument in `.tona` source code if explicitly present.
    pub q_span: Option<ByteSpan>,
    /// Byte span of the shape argument in `.tona` source code if explicitly present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape_span: Option<ByteSpan>,
}

/// Direct-AST projection of a track's 4-band Parametric EQ device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackEqLens {
    /// Owning track identifier (e.g. `"lead"`, `"bass"`).
    pub track_id: String,
    /// Exactly 4 bands in frequency order (`Low`, `Mid1`, `Mid2`, `High`).
    pub bands: Vec<EqBandLens>,
    /// Byte span of the `.eq(...)` call in source code if present.
    pub call_span: Option<ByteSpan>,
    /// Whether an explicit `.eq(...)` device call is declared on the track.
    pub exists: bool,
}

/// Extracts [`TrackEqLens`] from `.tona` source for `track_id`.
#[must_use]
pub fn extract_track_eq_lens(source: &str, track_id: &str) -> Option<TrackEqLens> {
    let tokens = tokenize_for_curve_lens(source)?;
    let decl = locate_track_declaration(source, &tokens, track_id)?;
    Some(build_track_eq_lens_from_decl(&decl, track_id))
}

pub(super) fn build_track_eq_lens_from_decl(decl: &TrackDeclSite, track_id: &str) -> TrackEqLens {
    let eq_call = decl
        .chained_calls
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("eq"));

    let bands_info = [
        EqBandId::Low,
        EqBandId::Mid1,
        EqBandId::Mid2,
        EqBandId::High,
    ];
    let mut bands = Vec::with_capacity(4);

    for band in bands_info {
        let mut freq_hz = band.default_freq_hz();
        let mut gain_db = band.default_gain_db();
        let mut q = band.default_q();
        let mut shape_enum = band.default_shape();
        let mut freq_span = None;
        let mut gain_span = None;
        let mut q_span = None;
        let mut shape_span = None;

        if let Some(call) = eq_call {
            for arg in &call.args {
                let name = arg.name.as_deref().unwrap_or("");
                if name.eq_ignore_ascii_case(band.gain_param_name())
                    || (band == EqBandId::Low && name.eq_ignore_ascii_case("low_gain"))
                    || (band == EqBandId::Mid1
                        && (name.eq_ignore_ascii_case("mid1")
                            || name.eq_ignore_ascii_case("mid_gain")
                            || name.eq_ignore_ascii_case("mid1_gain")
                            || name.eq_ignore_ascii_case("peak1")
                            || name.eq_ignore_ascii_case("peak1_gain")))
                    || (band == EqBandId::Mid2
                        && (name.eq_ignore_ascii_case("mid2")
                            || name.eq_ignore_ascii_case("mid2_gain")
                            || name.eq_ignore_ascii_case("peak2")
                            || name.eq_ignore_ascii_case("peak2_gain")))
                    || (band == EqBandId::High && name.eq_ignore_ascii_case("high_gain"))
                {
                    if let Some(g) = resolve_gain_db(arg) {
                        gain_db = g;
                        gain_span = Some(arg.value_span.clone());
                    }
                } else if name.eq_ignore_ascii_case(band.freq_param_name())
                    || (band == EqBandId::Mid1
                        && (name.eq_ignore_ascii_case("mid1_freq")
                            || name.eq_ignore_ascii_case("peak1_freq")))
                    || (band == EqBandId::Mid2
                        && (name.eq_ignore_ascii_case("mid2_freq")
                            || name.eq_ignore_ascii_case("peak2_freq")))
                {
                    if let Some(f) = resolve_freq_hz(arg) {
                        freq_hz = f;
                        freq_span = Some(arg.value_span.clone());
                    }
                } else if (name.eq_ignore_ascii_case(band.q_param_name())
                    || (band == EqBandId::Mid1
                        && (name.eq_ignore_ascii_case("mid1_q")
                            || name.eq_ignore_ascii_case("peak1_q")
                            || name.eq_ignore_ascii_case("q")))
                    || (band == EqBandId::Mid2
                        && (name.eq_ignore_ascii_case("mid2_q")
                            || name.eq_ignore_ascii_case("peak2_q"))))
                    && let Some(q_val) = arg.num_value
                {
                    q = q_val;
                    q_span = Some(arg.value_span.clone());
                } else if (name.eq_ignore_ascii_case(band.shape_param_name())
                    || (band == EqBandId::Mid1
                        && (name.eq_ignore_ascii_case("mid_shape")
                            || name.eq_ignore_ascii_case("mid1_shape")))
                    || (band == EqBandId::Mid2 && name.eq_ignore_ascii_case("mid2_shape")))
                    && let Some(sh) = resolve_shape_arg(arg)
                {
                    shape_enum = sh;
                    shape_span = Some(arg.value_span.clone());
                }
            }
        }

        let shape_tag = EqBandShape::CANONICAL_TAGS
            .get(shape_enum.to_index())
            .copied()
            .unwrap_or("bell")
            .to_string();

        bands.push(EqBandLens {
            band,
            freq_hz,
            gain_db,
            q,
            shape: shape_tag,
            freq_span,
            gain_span,
            q_span,
            shape_span,
        });
    }

    TrackEqLens {
        track_id: track_id.to_string(),
        bands,
        call_span: eq_call.map(|c| c.call_span.clone()),
        exists: eq_call.is_some(),
    }
}

/// Surgically updates the 4-band Parametric EQ on `track_id` in place.
///
/// Mutates frequency, gain, and/or Q for the given [`EqBandId`] directly in the track's
/// `.eq(...)` call, or inserts `.eq(...)` on the track chain if not present.
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn update_track_eq_band(
    source: &str,
    track_id: &str,
    band: EqBandId,
    freq_hz: Option<f64>,
    gain_db: Option<f64>,
    q: Option<f64>,
) -> Result<SurgicalEditResult, String> {
    update_track_eq_band_with_shape(source, track_id, band, freq_hz, gain_db, q, None)
}

/// Surgically updates frequency, gain, Q, and/or [`EqBandShape`] (`#hpf`, `#low_shelf`, `#bell`,
/// `#notch`, `#high_shelf`, `#lpf`) for `band` on `track_id` in `.tona` source (`M40.5`).
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn update_track_eq_band_with_shape(
    source: &str,
    track_id: &str,
    band: EqBandId,
    freq_hz: Option<f64>,
    gain_db: Option<f64>,
    q: Option<f64>,
    shape: Option<EqBandShape>,
) -> Result<SurgicalEditResult, String> {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;
    let decl = locate_track_declaration(source, &tokens, track_id)
        .ok_or_else(|| format!("Track '{track_id}' not declared in script"))?;

    let mut updates = Vec::new();
    if let Some(f) = freq_hz {
        updates.push((band.freq_param_name(), format_frequency_hz(f)));
    }
    if let Some(g) = gain_db {
        updates.push((band.gain_param_name(), format_gain_db_value(g)));
    }
    if let (Some(q_val), Some(q_name)) = (q, band.q_param_name_opt()) {
        updates.push((q_name, format_clean_number(q_val)));
    }
    if let Some(sh) = shape {
        let tag = EqBandShape::CANONICAL_TAGS
            .get(sh.to_index())
            .copied()
            .unwrap_or("bell");
        updates.push((band.shape_param_name(), format!("#{tag}")));
    }

    if let Some(eq_call) = decl
        .chained_calls
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("eq"))
    {
        let (start, end, replacement) = rebuild_call_arguments(eq_call, &updates);
        apply_surgical_replacement(source, start, end, replacement)
    } else {
        let mut call_str = String::from(".eq(");
        let mut first = true;
        for (k, val) in updates {
            if !first {
                call_str.push_str(", ");
            }
            call_str.push_str(k);
            call_str.push_str(": ");
            call_str.push_str(&val);
            first = false;
        }
        call_str.push(')');

        let insert_pos = decl.decl_end_offset;
        apply_surgical_replacement(source, insert_pos, insert_pos, call_str)
    }
}
