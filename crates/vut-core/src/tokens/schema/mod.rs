//! External theme manifest schema, delta inheritance (`extends`), pluggable codec dispatch
//! (JSON, RON, W3C DTCG `.tokens.json`), strict validation, and `#![no_std]` [`ThemeRegistry`].

use alloc::{collections::BTreeMap, string::String, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    color::RgbaColor,
    motion::MotionTokens,
    responsive::DensityMode,
    tokens::{
        BorderMode, ButtonVariant, ColorScheme, ContrastLevel, ElevationSpec, FocusRingTokens,
        FontSourceSpec, InputVariant, RadiusScale, ScrollbarVariant, SemanticColors, SliderVariant,
        SpacingScale, StateLayerTokens, SurfaceSkin, TabVariant, ThemeSeed, ThemeSpec, ThemeValue,
        presets,
    },
};

const MAX_INHERITANCE_DEPTH: usize = 12;
const SUPPORTED_SCHEMA_VERSION: u32 = 2;

/// Supported external theme document formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeFormat {
    /// Standard JSON (`*.theme.json`).
    Json,
    /// Rusty Object Notation (`*.theme.ron`).
    Ron,
    /// W3C Design Tokens Community Group format (`*.tokens.json`).
    W3cDtcg,
}

impl ThemeFormat {
    /// Detects format from a filename or asset path suffix (no filesystem access).
    #[must_use]
    pub fn from_path_str(path: &str) -> Option<Self> {
        if path
            .as_bytes()
            .last_chunk::<12>()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b".tokens.json"))
        {
            return Some(Self::W3cDtcg);
        }
        let (_, ext) = path.rsplit_once('.')?;
        if ext.eq_ignore_ascii_case("ron") {
            Some(Self::Ron)
        } else if ext.eq_ignore_ascii_case("json") {
            Some(Self::Json)
        } else {
            None
        }
    }
}

/// Loud, structured theme parse/validation error (zero silent fallbacks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    /// Unsupported manifest schema version.
    UnsupportedSchemaVersion(u32),
    /// Parse error from RON/JSON/DTCG codec.
    Parse(String),
    /// Referenced base theme in `extends` was not found in [`ThemeRegistry`].
    MissingBaseTheme(String),
    /// Circular or overly deep `extends` chain detected.
    InheritanceCycle(String),
    /// Numeric field was `NaN`, infinite, or out of valid bounds.
    InvalidField {
        /// Dot-separated field path.
        field: String,
        /// Human-readable reason.
        reason: String,
    },
    /// Feature required for the requested format is disabled.
    FormatDisabled(&'static str),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSchemaVersion(v) => {
                write!(
                    f,
                    "unsupported theme schema_version {v} (expected {SUPPORTED_SCHEMA_VERSION})"
                )
            }
            Self::Parse(msg) => write!(f, "theme parse error: {msg}"),
            Self::MissingBaseTheme(id) => write!(f, "unknown base theme in extends: '{id}'"),
            Self::InheritanceCycle(id) => write!(f, "theme inheritance cycle involving '{id}'"),
            Self::InvalidField { field, reason } => {
                write!(f, "invalid theme field '{field}': {reason}")
            }
            Self::FormatDisabled(fmt_name) => {
                write!(
                    f,
                    "theme format '{fmt_name}' is not enabled in Cargo features"
                )
            }
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for ThemeError {}

/// Optional partial color overrides inside an external [`ThemeManifest`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SemanticColorsPatch {
    /// Canvas override.
    pub canvas: Option<RgbaColor>,
    /// Surface override.
    pub surface: Option<RgbaColor>,
    /// Surface dim override.
    pub surface_dim: Option<RgbaColor>,
    /// Surface bright override.
    pub surface_bright: Option<RgbaColor>,
    /// Low container override.
    pub surface_container_low: Option<RgbaColor>,
    /// Base container override.
    pub surface_container: Option<RgbaColor>,
    /// High container override.
    pub surface_container_high: Option<RgbaColor>,
    /// Glass tint override.
    pub surface_glass: Option<RgbaColor>,
    /// Sunken well override.
    pub surface_sunken: Option<RgbaColor>,
    /// Inverse surface override.
    pub surface_inverse: Option<RgbaColor>,
    /// Modal scrim override.
    pub scrim: Option<RgbaColor>,
    /// Primary text ink override.
    pub on_surface: Option<RgbaColor>,
    /// Muted text ink override.
    pub on_surface_muted: Option<RgbaColor>,
    /// Subtle text ink override.
    pub on_surface_subtle: Option<RgbaColor>,
    /// Inverse text ink override.
    pub on_inverse: Option<RgbaColor>,
    /// Primary solid accent override.
    pub primary: Option<RgbaColor>,
    /// Primary on-solid ink override.
    pub on_primary: Option<RgbaColor>,
    /// Secondary solid accent override.
    pub secondary: Option<RgbaColor>,
    /// Tertiary solid accent override.
    pub tertiary: Option<RgbaColor>,
    /// Danger solid accent override.
    pub danger: Option<RgbaColor>,
    /// Success solid accent override.
    pub success: Option<RgbaColor>,
    /// Warning solid accent override.
    pub warning: Option<RgbaColor>,
    /// Outline color override.
    pub outline: Option<RgbaColor>,
    /// Subtle outline color override.
    pub outline_subtle: Option<RgbaColor>,
    /// Top-left glass rim highlight override.
    pub rim_highlight: Option<RgbaColor>,
    /// Bottom-right glass rim shadow override.
    pub rim_shadow: Option<RgbaColor>,
}

/// Optional font slot overrides inside an external [`ThemeManifest`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FontsPatch {
    /// Sans-serif slot.
    pub sans: Option<FontSourceSpec>,
    /// Display slot.
    pub display: Option<FontSourceSpec>,
    /// Serif slot.
    pub serif: Option<FontSourceSpec>,
    /// Monospace slot.
    pub mono: Option<FontSourceSpec>,
    /// Icon slot.
    pub icon: Option<FontSourceSpec>,
}

/// Optional component variant overrides inside an external [`ThemeManifest`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ComponentsPatch {
    /// Default button style.
    pub button_default: Option<ButtonVariant>,
    /// Tab strip variant.
    pub tabs: Option<TabVariant>,
    /// Text input variant.
    pub input: Option<InputVariant>,
    /// Slider variant.
    pub slider: Option<SliderVariant>,
    /// Scrollbar variant.
    pub scrollbar: Option<ScrollbarVariant>,
    /// Surface skin override.
    pub surface_skin: Option<SurfaceSkin>,
}

/// Complete partial patch block applied on top of a base [`ThemeSpec`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemePatch {
    /// Polarity override.
    pub scheme: Option<ColorScheme>,
    /// Contrast tier override.
    pub contrast: Option<ContrastLevel>,
    /// Border mode override.
    pub border_mode: Option<BorderMode>,
    /// Border stroke width override (`0.0` = borderless).
    pub outline_width: Option<f32>,
    /// Density preference override.
    pub density: Option<DensityMode>,
    /// Color overrides.
    pub colors: SemanticColorsPatch,
    /// Font slot overrides.
    pub fonts: FontsPatch,
    /// State-layer alpha overrides.
    pub state_layers: Option<StateLayerTokens>,
    /// Focus ring overrides.
    pub focus_ring: Option<FocusRingTokens>,
    /// Per-level elevation overrides (`0..=5`).
    pub elevations: BTreeMap<u8, ElevationSpec>,
    /// Spacing scale override.
    pub spacing: Option<SpacingScale>,
    /// Radius scale override.
    pub radius: Option<RadiusScale>,
    /// Motion tokens override.
    pub motion: Option<MotionTokens>,
    /// Component variant overrides.
    pub components: ComponentsPatch,
    /// Custom extension key-values merged onto base extensions.
    pub extensions: BTreeMap<String, ThemeValue>,
}

impl ThemePatch {
    const fn apply_colors(&self, colors: &mut SemanticColors) {
        let cp = &self.colors;
        if let Some(v) = cp.canvas {
            colors.canvas = v;
        }
        if let Some(v) = cp.surface {
            colors.surface = v;
        }
        if let Some(v) = cp.surface_dim {
            colors.surface_dim = v;
        }
        if let Some(v) = cp.surface_bright {
            colors.surface_bright = v;
        }
        if let Some(v) = cp.surface_container_low {
            colors.surface_container_low = v;
        }
        if let Some(v) = cp.surface_container {
            colors.surface_container = v;
        }
        if let Some(v) = cp.surface_container_high {
            colors.surface_container_high = v;
        }
        if let Some(v) = cp.surface_glass {
            colors.surface_glass = v;
        }
        if let Some(v) = cp.surface_sunken {
            colors.surface_sunken = v;
        }
        if let Some(v) = cp.surface_inverse {
            colors.surface_inverse = v;
        }
        if let Some(v) = cp.scrim {
            colors.scrim = v;
        }
        if let Some(v) = cp.on_surface {
            colors.on_surface = v;
        }
        if let Some(v) = cp.on_surface_muted {
            colors.on_surface_muted = v;
        }
        if let Some(v) = cp.on_surface_subtle {
            colors.on_surface_subtle = v;
        }
        if let Some(v) = cp.on_inverse {
            colors.on_inverse = v;
        }
        if let Some(v) = cp.primary {
            colors.primary.solid = v;
        }
        if let Some(v) = cp.on_primary {
            colors.primary.on_solid = v;
        }
        if let Some(v) = cp.secondary {
            colors.secondary.solid = v;
        }
        if let Some(v) = cp.tertiary {
            colors.tertiary.solid = v;
        }
        if let Some(v) = cp.danger {
            colors.danger.solid = v;
        }
        if let Some(v) = cp.success {
            colors.success.solid = v;
        }
        if let Some(v) = cp.warning {
            colors.warning.solid = v;
        }
        if let Some(v) = cp.outline {
            colors.outline = v;
        }
        if let Some(v) = cp.outline_subtle {
            colors.outline_subtle = v;
        }
        if let Some(v) = cp.rim_highlight {
            colors.rim_highlight = v;
        }
        if let Some(v) = cp.rim_shadow {
            colors.rim_shadow = v;
        }
    }

    fn apply_fonts_and_components(&self, spec: &mut ThemeSpec) {
        if let Some(ref f) = self.fonts.sans {
            spec.typography.font_sans = f.clone();
        }
        if let Some(ref f) = self.fonts.display {
            spec.typography.font_display = f.clone();
        }
        if let Some(ref f) = self.fonts.serif {
            spec.typography.font_serif = f.clone();
        }
        if let Some(ref f) = self.fonts.mono {
            spec.typography.font_mono = f.clone();
        }
        if let Some(ref f) = self.fonts.icon {
            spec.typography.font_icon = f.clone();
        }
        if let Some(v) = self.components.button_default {
            spec.components.button_default = v;
        }
        if let Some(v) = self.components.tabs {
            spec.components.tabs = v;
        }
        if let Some(v) = self.components.input {
            spec.components.input = v;
        }
        if let Some(v) = self.components.slider {
            spec.components.slider = v;
        }
        if let Some(v) = self.components.scrollbar {
            spec.components.scrollbar = v;
        }
        if let Some(ref v) = self.components.surface_skin {
            spec.components.surface_skin = v.clone();
        }
    }

    /// Validates finite bounds and applies this patch onto `spec`.
    ///
    /// # Errors
    /// Returns [`ThemeError::InvalidField`] if any numeric parameter is non-finite or out of range.
    pub fn apply_to(&self, spec: &mut ThemeSpec) -> Result<(), ThemeError> {
        if let Some(s) = self.scheme {
            spec.scheme = s;
        }
        if let Some(c) = self.contrast {
            spec.contrast = c;
        }
        if let Some(bm) = self.border_mode {
            spec.border_mode = bm;
        }
        if let Some(w) = self.outline_width {
            if !w.is_finite() || w < 0.0 || w > 16.0 {
                return Err(ThemeError::InvalidField {
                    field: String::from("outline_width"),
                    reason: String::from("must be finite and in 0.0..=16.0"),
                });
            }
            spec.outline_width = w;
        }
        if let Some(d) = self.density {
            spec.density = d;
        }

        self.apply_colors(&mut spec.colors);
        self.apply_fonts_and_components(spec);

        if let Some(sl) = self.state_layers {
            spec.state_layers = sl;
        }
        if let Some(fr) = self.focus_ring {
            spec.focus_ring = fr;
        }
        if spec.is_borderless() {
            for elev in &mut spec.elevations {
                elev.rim = None;
            }
        }
        for (&lvl, elev) in &self.elevations {
            let Some(slot) = spec.elevations.get_mut(usize::from(lvl)) else {
                return Err(ThemeError::InvalidField {
                    field: alloc::format!("elevations.{lvl}"),
                    reason: String::from("elevation level must be in 0..=5"),
                });
            };
            if let Some(ref glass) = elev.glass
                && (!glass.blur_px.is_finite() || glass.blur_px < 0.0 || glass.blur_px > 128.0)
            {
                return Err(ThemeError::InvalidField {
                    field: alloc::format!("elevations.{lvl}.glass.blur_px"),
                    reason: String::from("must be finite and in 0.0..=128.0"),
                });
            }
            *slot = elev.clone();
        }
        if let Some(sp) = self.spacing {
            spec.spacing = sp;
        }
        if let Some(r) = self.radius {
            spec.radius = r;
        }
        if let Some(m) = self.motion {
            spec.motion = m;
        }
        for (k, v) in &self.extensions {
            spec.extensions.insert(k.clone(), v.clone());
        }
        Ok(())
    }
}

/// External theme manifest supporting seed generation, `extends` inheritance, and delta overrides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeManifest {
    /// Must equal `2`.
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Unique theme identifier.
    pub id: String,
    /// Display title shown in theme pickers.
    pub display_name: String,
    /// Optional base theme ID registered in [`ThemeRegistry`].
    #[serde(default)]
    pub extends: Option<String>,
    /// Optional algorithmic `OKLCH` seed used as base when `extends` is `None`.
    #[serde(default)]
    pub seed: Option<ThemeSeed>,
    /// Partial delta overrides applied on top of the resolved base.
    #[serde(default)]
    pub overrides: ThemePatch,
}

const fn default_schema_version() -> u32 {
    SUPPORTED_SCHEMA_VERSION
}

#[cfg(feature = "json")]
fn parse_json_manifest(input: &str) -> Result<ThemeManifest, ThemeError> {
    serde_json::from_str(input).map_err(|e| ThemeError::Parse(alloc::format!("{e}")))
}

#[cfg(not(feature = "json"))]
const fn parse_json_manifest(_: &str) -> Result<ThemeManifest, ThemeError> {
    Err(ThemeError::FormatDisabled("json"))
}

#[cfg(feature = "ron")]
fn parse_ron_manifest(input: &str) -> Result<ThemeManifest, ThemeError> {
    ron::from_str(input).map_err(|e| ThemeError::Parse(alloc::format!("{e}")))
}

#[cfg(not(feature = "ron"))]
const fn parse_ron_manifest(_: &str) -> Result<ThemeManifest, ThemeError> {
    Err(ThemeError::FormatDisabled("ron"))
}

#[cfg(feature = "dtcg")]
fn parse_dtcg_format_manifest(input: &str) -> Result<ThemeManifest, ThemeError> {
    crate::tokens::dtcg::parse_dtcg_manifest(input)
}

#[cfg(not(feature = "dtcg"))]
const fn parse_dtcg_format_manifest(_: &str) -> Result<ThemeManifest, ThemeError> {
    Err(ThemeError::FormatDisabled("dtcg"))
}

impl ThemeManifest {
    /// Parses a [`ThemeManifest`] from UTF-8 text in `format`.
    ///
    /// # Errors
    /// Returns [`ThemeError`] if syntax, schema version, or required fields fail validation.
    pub fn parse_str(input: &str, format: ThemeFormat) -> Result<Self, ThemeError> {
        let manifest: Self = match format {
            ThemeFormat::Json => parse_json_manifest(input)?,
            ThemeFormat::Ron => parse_ron_manifest(input)?,
            ThemeFormat::W3cDtcg => parse_dtcg_format_manifest(input)?,
        };
        if manifest.schema_version != SUPPORTED_SCHEMA_VERSION {
            return Err(ThemeError::UnsupportedSchemaVersion(
                manifest.schema_version,
            ));
        }
        if manifest.id.trim().is_empty() {
            return Err(ThemeError::InvalidField {
                field: String::from("id"),
                reason: String::from("theme id must not be empty"),
            });
        }
        Ok(manifest)
    }

    /// Serializes this manifest to pretty JSON (`feature = "json"`).
    ///
    /// # Errors
    /// Returns [`ThemeError`] if serialization fails or `json` feature is disabled.
    pub fn to_json_pretty(&self) -> Result<String, ThemeError> {
        #[cfg(feature = "json")]
        {
            serde_json::to_string_pretty(self).map_err(|e| ThemeError::Parse(alloc::format!("{e}")))
        }
        #[cfg(not(feature = "json"))]
        {
            if self.id.trim().is_empty() {
                return Err(ThemeError::FormatDisabled("json"));
            }
            Err(ThemeError::FormatDisabled("json"))
        }
    }
}

/// Pluggable, `#![no_std]`-compatible theme registry resolving built-ins and external manifests.
#[derive(Debug, Clone)]
pub struct ThemeRegistry {
    #[cfg(feature = "std")]
    include_builtins: bool,
    resolved: BTreeMap<String, ThemeSpec>,
    manifests: BTreeMap<String, ThemeManifest>,
}

impl Default for ThemeRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl ThemeRegistry {
    /// Creates a registry pre-populated with all 11 brand-free built-in presets.
    #[must_use]
    pub fn with_builtins() -> Self {
        #[cfg(feature = "std")]
        {
            presets::warm_builtins_cache();
            Self {
                include_builtins: true,
                resolved: BTreeMap::new(),
                manifests: BTreeMap::new(),
            }
        }
        #[cfg(not(feature = "std"))]
        {
            let mut reg = Self {
                resolved: BTreeMap::new(),
                manifests: BTreeMap::new(),
            };
            for preset in presets::all_extended_builtin_presets() {
                reg.resolved.insert(preset.id.clone(), preset);
            }
            reg
        }
    }

    /// Registers a concrete [`ThemeSpec`] programmatically.
    pub fn register_spec(&mut self, spec: ThemeSpec) {
        self.resolved.insert(spec.id.clone(), spec);
    }

    /// Parses, validates, resolves inheritance, and registers an external theme document.
    ///
    /// # Errors
    /// Returns [`ThemeError`] on parse errors, unknown `extends` parent, cycles, or invalid fields.
    pub fn register_from_str(
        &mut self,
        input: &str,
        format: ThemeFormat,
    ) -> Result<&ThemeSpec, ThemeError> {
        let manifest = ThemeManifest::parse_str(input, format)?;
        let id = manifest.id.clone();
        let prev = self.manifests.insert(id.clone(), manifest);
        let spec = match self.resolve_manifest(&id, &mut Vec::new()) {
            Ok(s) => s,
            Err(err) => {
                if let Some(old) = prev {
                    self.manifests.insert(id, old);
                } else {
                    self.manifests.remove(&id);
                }
                return Err(err);
            }
        };
        self.resolved.insert(id.clone(), spec);
        self.resolved
            .get(&id)
            .ok_or(ThemeError::MissingBaseTheme(id))
    }

    /// Looks up a resolved theme by `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ThemeSpec> {
        if let Some(found) = self.resolved.get(id) {
            return Some(found);
        }
        #[cfg(feature = "std")]
        if self.include_builtins {
            return presets::get_builtin_ref(id);
        }
        None
    }

    /// Lists all registered theme `(id, display_name)` pairs in deterministic sorted order.
    #[must_use]
    pub fn list(&self) -> Vec<(&str, &str)> {
        #[cfg(feature = "std")]
        if self.include_builtins {
            let mut out: Vec<(&str, &str)> = self
                .resolved
                .values()
                .map(|t| (t.id.as_str(), t.display_name.as_str()))
                .collect();
            for b in presets::cached_builtins_slice() {
                if !self.resolved.contains_key(b.id.as_str()) {
                    out.push((b.id.as_str(), b.display_name.as_str()));
                }
            }
            out.sort_unstable_by(|a, b| a.0.cmp(b.0));
            return out;
        }
        self.resolved
            .values()
            .map(|t| (t.id.as_str(), t.display_name.as_str()))
            .collect()
    }

    fn resolve_manifest(&self, id: &str, stack: &mut Vec<String>) -> Result<ThemeSpec, ThemeError> {
        if stack.len() >= MAX_INHERITANCE_DEPTH || stack.iter().any(|s| s == id) {
            return Err(ThemeError::InheritanceCycle(String::from(id)));
        }
        let manifest = self
            .manifests
            .get(id)
            .ok_or_else(|| ThemeError::MissingBaseTheme(String::from(id)))?;
        stack.push(String::from(id));

        let mut base = if let Some(ref parent_id) = manifest.extends {
            if let Some(spec) = self.get(parent_id) {
                spec.clone()
            } else if self.manifests.contains_key(parent_id) {
                self.resolve_manifest(parent_id, stack)?
            } else {
                return Err(ThemeError::MissingBaseTheme(parent_id.clone()));
            }
        } else if let Some(seed) = manifest.seed {
            ThemeSpec::from_seed(manifest.id.clone(), manifest.display_name.clone(), seed)
        } else {
            presets::obsidian_dark()
        };

        base.id.clone_from(&manifest.id);
        base.display_name.clone_from(&manifest.display_name);
        manifest.overrides.apply_to(&mut base)?;
        stack.pop();
        Ok(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ron")]
    #[test]
    fn ron_manifests_inherit_from_builtin_presets() {
        let mut reg = ThemeRegistry::with_builtins();
        let ron_doc = r#"
            (
                schema_version: 2,
                id: "custom_glass",
                display_name: "Custom Glass",
                extends: Some("frosted_dark"),
                overrides: (
                    outline_width: Some(0.0),
                    colors: (
                        primary: Some((r: 0.95, g: 0.45, b: 0.25, a: 1.0)),
                    ),
                ),
            )
        "#;
        let spec = reg
            .register_from_str(ron_doc, ThemeFormat::Ron)
            .expect("valid ron manifest");
        assert_eq!(spec.id, "custom_glass");
        assert_eq!(spec.outline_width, 0.0);
        assert!((spec.colors.primary.solid.r - 0.95).abs() < 1e-4);
    }

    #[cfg(feature = "json")]
    #[test]
    fn json_manifests_reject_bad_schema_loudly() {
        let mut reg = ThemeRegistry::with_builtins();
        let bad = reg.register_from_str(
            r#"{"schema_version": 99, "id": "bad", "display_name": "Bad"}"#,
            ThemeFormat::Json,
        );
        assert!(matches!(bad, Err(ThemeError::UnsupportedSchemaVersion(99))));
    }

    #[test]
    fn programmatic_registry_and_disabled_format_guards_work() {
        let mut reg = ThemeRegistry::with_builtins();
        let mut base = presets::frosted_dark();
        let patch = ThemePatch {
            outline_width: Some(0.0),
            colors: SemanticColorsPatch {
                primary: Some(RgbaColor::new(0.95, 0.45, 0.25, 1.0)),
                ..SemanticColorsPatch::default()
            },
            ..ThemePatch::default()
        };
        patch.apply_to(&mut base).expect("valid programmatic patch");
        base.id = String::from("alloc_custom_glass");
        reg.register_spec(base);
        let registered = reg.get("alloc_custom_glass").expect("registered spec");
        assert_eq!(registered.outline_width, 0.0);
        assert!((registered.colors.primary.solid.r - 0.95).abs() < 1e-4);

        #[cfg(not(feature = "ron"))]
        assert!(matches!(
            reg.register_from_str("()", ThemeFormat::Ron),
            Err(ThemeError::FormatDisabled("ron"))
        ));
        #[cfg(not(feature = "json"))]
        assert!(matches!(
            reg.register_from_str("{}", ThemeFormat::Json),
            Err(ThemeError::FormatDisabled("json"))
        ));
        #[cfg(not(feature = "dtcg"))]
        assert!(matches!(
            reg.register_from_str("{}", ThemeFormat::W3cDtcg),
            Err(ThemeError::FormatDisabled("dtcg"))
        ));
    }
}
