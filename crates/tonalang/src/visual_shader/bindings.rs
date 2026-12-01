//! Built-in identifier bindings of the `Tona` visual shader sub-language: time, audio
//! features, `VideoOut` controls, math constants, the `p0..p19` shader parameter bank, per-stem
//! audio features (`stem1.rms`, `kick_stem.env`), and `#theme` tags.
//!
//! Every name a shader can read without declaring it lives in one of the tables below, so the
//! SPEC drift test can enumerate them.

use alloc::{
    format,
    string::{String, ToString},
};

use super::WgslType;
use crate::visual_vocabulary::{VideoStemSlot, VisualTheme};

/// One read-only built-in shader binding.
pub(super) struct ShaderBinding {
    /// Accepted `Tona` spellings (canonical first).
    pub(super) names: &'static [&'static str],
    /// WGSL expression the binding lowers to.
    pub(super) wgsl: &'static str,
    /// WGSL type of the expression.
    pub(super) ty: WgslType,
}

/// WGSL expression holding the active `VideoOut` color theme ID (`shader_params[8]`).
pub(super) const THEME_PARAM_WGSL: &str = "u.shader_params[2][0]";
/// WGSL private global with the size of one output pixel in shader units.
pub(super) const PIXEL_SIZE_WGSL: &str = "vs_px";
/// WGSL private global with the scaled shader clock.
pub(super) const TIME_WGSL: &str = "vs_time";
/// WGSL private global with the master RMS level.
pub(super) const RMS_WGSL: &str = "vs_rms";

const fn f32_binding(names: &'static [&'static str], wgsl: &'static str) -> ShaderBinding {
    ShaderBinding {
        names,
        wgsl,
        ty: WgslType::F32,
    }
}

/// All named built-in bindings (excluding the `p0..p19` bank and stems, which are rule-based).
pub(super) const SHADER_BINDINGS: &[ShaderBinding] = &[
    ShaderBinding {
        names: &["true"],
        wgsl: "true",
        ty: WgslType::Bool,
    },
    ShaderBinding {
        names: &["false"],
        wgsl: "false",
        ty: WgslType::Bool,
    },
    ShaderBinding {
        names: &["uv", "screen_p", "coord"],
        wgsl: "vs_uv",
        ty: WgslType::Vec2,
    },
    f32_binding(&["t", "time"], TIME_WGSL),
    f32_binding(&["px", "pixel"], PIXEL_SIZE_WGSL),
    f32_binding(&["beat", "beats"], "u.beat_position"),
    f32_binding(&["bar", "bars"], "(u.beat_position / VS_BEATS_PER_BAR)"),
    f32_binding(&["bpm"], "u.bpm"),
    f32_binding(&["r", "radius"], "length(vs_uv)"),
    f32_binding(&["angle", "theta"], "atan2(vs_uv.y, vs_uv.x)"),
    f32_binding(&["pi", "PI"], "PI"),
    f32_binding(&["tau", "TAU"], "TAU"),
    f32_binding(&["phi", "PHI"], "PHI"),
    f32_binding(&["bass", "sub", "kick_env", "low"], "vs_bass"),
    f32_binding(&["mid", "mids"], "vs_mid"),
    f32_binding(&["high", "highs", "air", "treble"], "vs_high"),
    f32_binding(&["rms", "energy", "level"], RMS_WGSL),
    f32_binding(&["peak"], "vs_peak"),
    f32_binding(&["flux", "onset"], "vs_flux"),
    f32_binding(&["gate", "transient"], "vs_gate"),
    f32_binding(&["centroid", "brightness"], "vs_centroid"),
    f32_binding(&["corr", "correlation"], "u.stereo_correlation"),
    f32_binding(&["lufs"], "(6.0206 * log2(max(vs_rms, 0.0001)))"),
    f32_binding(&["morph"], "vs_morph"),
    f32_binding(&["zoom"], "vs_zoom"),
    f32_binding(&["rotation", "tilt"], "vs_rotation"),
    f32_binding(&["speed"], "vs_speed"),
    f32_binding(&["bloom", "glow_amt"], "u.shader_params[0][0]"),
    f32_binding(&["kaleidoscope"], "vs_kaleido_folds"),
    f32_binding(&["reactivity"], "vs_reactivity"),
];

/// Prefix of the generic shader parameter bank (`p0` .. `p19`).
const SHADER_PARAM_PREFIX: char = 'p';
/// Number of generic shader parameters (`5 x vec4<f32>`).
pub(super) const SHADER_PARAM_COUNT: usize = 20;
/// Lanes per `shader_params` vector.
const SHADER_PARAM_LANES: usize = 4;

/// Resolves a built-in binding (named table, then the `p0..p19` bank).
pub(super) fn resolve_builtin_binding(name: &str) -> Option<(String, WgslType)> {
    if let Some(binding) = SHADER_BINDINGS
        .iter()
        .find(|binding| binding.names.contains(&name))
    {
        return Some((binding.wgsl.to_string(), binding.ty));
    }
    shader_param_binding(name).map(|wgsl| (wgsl, WgslType::F32))
}

fn shader_param_binding(name: &str) -> Option<String> {
    let digits = name.strip_prefix(SHADER_PARAM_PREFIX)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index: usize = match digits.parse() {
        Ok(idx) => idx,
        Err(_overflow) => return None,
    };
    (index < SHADER_PARAM_COUNT).then(|| {
        format!(
            "u.shader_params[{}][{}]",
            index / SHADER_PARAM_LANES,
            index % SHADER_PARAM_LANES
        )
    })
}

/// Per-stem audio feature (`GpuStemFeatures` field) readable as `stemN.<feature>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StemFeature {
    Rms,
    Peak,
    Envelope,
    Flux,
    Centroid,
    Low,
    Mid,
    High,
}

impl StemFeature {
    pub(super) const ALL: [Self; 8] = [
        Self::Rms,
        Self::Peak,
        Self::Envelope,
        Self::Flux,
        Self::Centroid,
        Self::Low,
        Self::Mid,
        Self::High,
    ];

    /// Accepted property spellings (canonical first).
    pub(super) const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Rms => &["rms", "energy", "level"],
            Self::Peak => &["peak"],
            Self::Envelope => &["env", "envelope", "gate", "transient", "hit"],
            Self::Flux => &["flux", "onset", "attack"],
            Self::Centroid => &["centroid", "bright", "brightness"],
            Self::Low => &["low", "bass", "sub"],
            Self::Mid => &["mid", "body"],
            Self::High => &["high", "air", "treble"],
        }
    }

    /// `GpuStemFeatures` struct field.
    const fn wgsl_field(self) -> &'static str {
        match self {
            Self::Rms => "rms",
            Self::Peak => "peak",
            Self::Envelope => "envelope",
            Self::Flux => "spectral_flux",
            Self::Centroid => "spectral_centroid_norm",
            Self::Low => "sub_energy",
            Self::Mid => "mid_energy",
            Self::High => "high_energy",
        }
    }

    pub(super) fn from_property(property: &str) -> Option<Self> {
        let lower = property.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|feature| feature.aliases().contains(&lower.as_str()))
    }
}

/// Formats the unknown stem audio property diagnostic.
pub(super) fn stem_property_error(stem_ident: &str, property: &str) -> String {
    let expected: alloc::vec::Vec<&str> = StemFeature::ALL.iter().map(|f| f.aliases()[0]).collect();
    format!(
        "Unknown stem audio property `.{property}` on `{stem_ident}` (expected: {})",
        expected.join(", ")
    )
}

/// Lowers `stem.<property>` for an explicit `VideoStemSlot`.
pub(super) fn resolve_stem_feature_with_slot(
    slot: VideoStemSlot,
    stem_ident: &str,
    property: &str,
) -> Result<(String, WgslType), String> {
    StemFeature::from_property(property)
        .map(|feature| {
            (
                format!("u.stems[{}].{}", slot.index(), feature.wgsl_field()),
                WgslType::F32,
            )
        })
        .ok_or_else(|| stem_property_error(stem_ident, property))
}

/// Lowers a `#theme` tag to its GPU theme ID literal. Unknown themes are an error.
pub(super) fn resolve_theme_tag(tag: &str) -> Result<(String, WgslType), String> {
    let theme = VisualTheme::from_tag(tag).ok_or_else(|| {
        let expected: alloc::vec::Vec<&str> = VisualTheme::ALL.iter().map(|t| t.as_str()).collect();
        format!(
            "Unknown color theme `{tag}` in visual shader (expected: {})",
            expected.join(", ")
        )
    })?;
    Ok((format!("{}.0", theme.id()), WgslType::F32))
}

/// Every built-in identifier spelling (for SPEC drift tests and completions).
#[must_use]
pub fn shader_binding_names() -> alloc::vec::Vec<&'static str> {
    SHADER_BINDINGS
        .iter()
        .flat_map(|binding| binding.names.iter().copied())
        .collect()
}
