//! W3C Design Tokens Community Group (DTCG `.tokens.json`) importer & exporter (`#![no_std] + alloc`).
//!
//! Uses strongly-typed `serde` document, group, token, and value representations (zero untyped
//! JSON maps) supporting standard `$value`, `$type`, `$description`, `{group.token}` aliases,
//! `#RGB`/`#RRGGBB`/`#RRGGBBAA` hex colors, `{ "components": [r, g, b], "alpha": a }` W3C Color
//! Module objects, `px`/`rem` dimensions, and 4-point cubic-bezier curves.

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    color::RgbaColor,
    motion::{CubicBezier, MotionTokens},
    tokens::{
        ColorScheme, RadiusScale, SpacingScale, ThemeError, ThemeManifest, ThemePatch, ThemeSpec,
        schema::SemanticColorsPatch,
    },
};

/// Maximum `{group.token}` alias resolution depth before reporting a cycle error.
const MAX_ALIAS_DEPTH: usize = 16;

/// Standard CSS logical pixels per `1 rem`.
const PX_PER_REM: f32 = 16.0;

/// Luminance threshold distinguishing light vs. dark surface palettes when `$scheme` is omitted.
const LIGHT_SURFACE_LUMINANCE_THRESHOLD: f32 = 0.35;

/// Default theme ID assigned when a DTCG document omits both `$vutId` and `$name`.
const DEFAULT_DTCG_THEME_ID: &str = "dtcg_theme";

const fn default_alpha() -> f64 {
    1.0
}

fn default_px_unit() -> String {
    String::from("px")
}

/// Strongly-typed W3C Color Module `$value` object (`{ "components": [r, g, b], "alpha": 1.0 }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtcgColorObject {
    /// Optional W3C color-space identifier (e.g., `"srgb"`).
    #[serde(
        rename = "colorSpace",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub color_space: Option<String>,
    /// Normalized channel triplet `[r, g, b]`.
    pub components: [f64; 3],
    /// Optional normalized opacity (`0.0..=1.0`, defaults to `1.0`).
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

/// Strongly-typed W3C Dimension `$value` object (`{ "value": 12, "unit": "px" }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtcgDimensionObject {
    /// Numeric magnitude.
    pub value: f64,
    /// Unit identifier (`"px"` or `"rem"`).
    #[serde(default = "default_px_unit")]
    pub unit: String,
}

/// Strongly-typed W3C DTCG `$value` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DtcgValue {
    /// String literal: hex color, `"12px"`/`"0.75rem"` dimension, `"180ms"` duration, or `"{a.b}"` alias.
    Text(String),
    /// Structured W3C Color Module object.
    ColorObject(DtcgColorObject),
    /// Structured W3C Dimension object.
    DimensionObject(DtcgDimensionObject),
    /// 4-element `[x1, y1, x2, y2]` cubic-bezier control-point array.
    CubicBezier([f64; 4]),
    /// Scalar floating-point token value (font weight, opacity, scale ratio).
    Number(f64),
    /// Boolean flag token value.
    Bool(bool),
    /// Font-family fallback stack or string array.
    StringList(Vec<String>),
    /// Arbitrary numeric list (e.g., variable stroke dash arrays).
    NumberList(Vec<f64>),
}

/// Leaf W3C DTCG design token containing `$value` and optional `$type`/`$description`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtcgToken {
    /// Token value or `{group.token}` alias reference.
    #[serde(rename = "$value")]
    pub value: DtcgValue,
    /// Optional explicit DTCG type (`"color"`, `"dimension"`, `"cubicBezier"`, etc.).
    #[serde(rename = "$type", default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    /// Optional human-readable token description.
    #[serde(
        rename = "$description",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
}

/// Recursive W3C DTCG token group carrying optional inherited `$type` and child entries.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DtcgGroup {
    /// Optional group-level `$type` inherited by all descendant tokens.
    #[serde(rename = "$type", default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    /// Optional group description.
    #[serde(
        rename = "$description",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    /// Named child tokens or nested sub-groups.
    #[serde(flatten)]
    pub entries: BTreeMap<String, DtcgNode>,
}

/// Strongly-typed node inside a W3C DTCG token tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DtcgNode {
    /// Leaf design token (`{ "$value": ... }`).
    Token(DtcgToken),
    /// Nested token group (`{ "$type": ..., "child": ... }`).
    Group(DtcgGroup),
    /// Scalar metadata entry (e.g., custom `$schema` or version fields).
    Meta(DtcgValue),
}

/// Top-level W3C DTCG `.tokens.json` document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DtcgDocument {
    /// Optional explicit theme identifier.
    #[serde(rename = "$vutId", default, skip_serializing_if = "Option::is_none")]
    pub vut_id: Option<String>,
    /// Optional fallback theme name.
    #[serde(rename = "$name", default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional human-readable theme title/description.
    #[serde(
        rename = "$description",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    /// Optional parent theme ID to inherit from.
    #[serde(rename = "$extends", default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// Optional document-wide default `$type`.
    #[serde(rename = "$type", default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    /// Root token groups and leaf tokens.
    #[serde(flatten)]
    pub entries: BTreeMap<String, DtcgNode>,
}

#[derive(Debug, Clone)]
struct DtcgLeaf {
    token_type: Option<String>,
    value: DtcgValue,
}

/// Parses a W3C DTCG `.tokens.json` document into a [`ThemeManifest`] ready for [`crate::ThemeRegistry`].
///
/// # Errors
/// Returns [`ThemeError`] if JSON syntax is invalid, an alias is broken/cyclic, or a value is malformed.
pub fn parse_dtcg_manifest(input: &str) -> Result<ThemeManifest, ThemeError> {
    let doc: DtcgDocument =
        serde_json::from_str(input).map_err(|e| ThemeError::Parse(alloc::format!("{e}")))?;

    let mut leaves = BTreeMap::new();
    flatten_entries(
        &doc.entries,
        &mut Vec::new(),
        doc.token_type.as_deref(),
        &mut leaves,
    );

    let id = doc
        .vut_id
        .or(doc.name)
        .unwrap_or_else(|| String::from(DEFAULT_DTCG_THEME_ID));
    let display_name = doc.description.unwrap_or_else(|| id.clone());
    let extends = doc.extends;

    let mut patch = ThemePatch::default();
    let mut colors = SemanticColorsPatch::default();
    let mut spacing = SpacingScale::default();
    let mut spacing_touched = false;
    let mut radius = RadiusScale::default();
    let mut radius_touched = false;

    for key in leaves.keys() {
        let resolved = resolve_leaf(key, &leaves, 0)?;
        let lower = key.to_ascii_lowercase();
        let t_kind = resolved.token_type.as_deref().unwrap_or("");

        if t_kind == "color" || lower.starts_with("color.") || lower.starts_with("colors.") {
            if let Some(c) = parse_dtcg_color(key, &resolved.value)? {
                assign_semantic_color(&lower, c, &mut colors);
            }
        } else if t_kind == "dimension"
            || lower.starts_with("spacing.")
            || lower.starts_with("radius.")
            || lower.contains("border.width")
        {
            if let Some(rem) = parse_dtcg_dimension_rem(key, &resolved.value)? {
                apply_dimension_token(
                    &lower,
                    rem,
                    &mut spacing,
                    &mut spacing_touched,
                    &mut radius,
                    &mut radius_touched,
                    &mut patch,
                );
            }
        } else if t_kind == "cubicBezier"
            && let DtcgValue::CubicBezier([x1, y1, x2, y2]) = resolved.value
        {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "CSS cubic-bezier control points are f32-precision coefficients"
            )]
            let pts = [x1 as f32, y1 as f32, x2 as f32, y2 as f32];
            if !pts.iter().all(|v| v.is_finite()) {
                return Err(ThemeError::InvalidField {
                    field: key.clone(),
                    reason: String::from("cubicBezier control points must be finite"),
                });
            }
            let m = patch.motion.get_or_insert_with(MotionTokens::default);
            m.ease_standard = CubicBezier {
                x1: pts[0],
                y1: pts[1],
                x2: pts[2],
                y2: pts[3],
            };
        }
    }

    if let Some(surface) = colors.surface {
        let lum = crate::color::relative_luminance(surface);
        patch.scheme = Some(if lum > LIGHT_SURFACE_LUMINANCE_THRESHOLD {
            ColorScheme::Light
        } else {
            ColorScheme::Dark
        });
    }
    patch.colors = colors;
    if spacing_touched {
        patch.spacing = Some(spacing);
    }
    if radius_touched {
        patch.radius = Some(radius);
    }

    Ok(ThemeManifest {
        schema_version: 2,
        id,
        display_name,
        extends,
        seed: None,
        overrides: patch,
    })
}

fn apply_dimension_token(
    lower_key: &str,
    rem: f32,
    spacing: &mut SpacingScale,
    spacing_touched: &mut bool,
    radius: &mut RadiusScale,
    radius_touched: &mut bool,
    patch: &mut ThemePatch,
) {
    if lower_key.starts_with("spacing.") {
        *spacing_touched = true;
        match lower_key.rsplit('.').next().unwrap_or("") {
            "xs" => spacing.xs = rem,
            "sm" => spacing.sm = rem,
            "md" => spacing.md = rem,
            "lg" => spacing.lg = rem,
            "xl" => spacing.xl = rem,
            "xxl" | "2xl" => spacing.xxl = rem,
            _ => {}
        }
    } else if lower_key.starts_with("radius.") {
        *radius_touched = true;
        match lower_key.rsplit('.').next().unwrap_or("") {
            "none" => radius.none = rem,
            "sm" => radius.sm = rem,
            "md" => radius.md = rem,
            "lg" => radius.lg = rem,
            "xl" => radius.xl = rem,
            "full" => radius.full = rem,
            _ => {}
        }
    } else if lower_key.contains("outline") || lower_key.contains("border.width") {
        patch.outline_width = Some(rem * PX_PER_REM);
    }
}

#[derive(Serialize)]
struct DtcgExportValueToken<'a> {
    #[serde(rename = "$value")]
    value: &'a str,
}

#[derive(Serialize)]
struct DtcgExportColors<'a> {
    #[serde(rename = "$type")]
    token_type: &'a str,
    canvas: DtcgExportValueToken<'a>,
    danger: DtcgExportValueToken<'a>,
    #[serde(rename = "on-primary")]
    on_primary: DtcgExportValueToken<'a>,
    #[serde(rename = "on-surface")]
    on_surface: DtcgExportValueToken<'a>,
    #[serde(rename = "on-surface-muted")]
    on_surface_muted: DtcgExportValueToken<'a>,
    outline: DtcgExportValueToken<'a>,
    primary: DtcgExportValueToken<'a>,
    secondary: DtcgExportValueToken<'a>,
    success: DtcgExportValueToken<'a>,
    surface: DtcgExportValueToken<'a>,
    #[serde(rename = "surface-container")]
    surface_container: DtcgExportValueToken<'a>,
    #[serde(rename = "surface-container-high")]
    surface_container_high: DtcgExportValueToken<'a>,
    #[serde(rename = "surface-glass")]
    surface_glass: DtcgExportValueToken<'a>,
    warning: DtcgExportValueToken<'a>,
}

#[derive(Serialize)]
struct DtcgExportRadius<'a> {
    #[serde(rename = "$type")]
    token_type: &'a str,
    lg: DtcgExportValueToken<'a>,
    md: DtcgExportValueToken<'a>,
    sm: DtcgExportValueToken<'a>,
    xl: DtcgExportValueToken<'a>,
}

#[derive(Serialize)]
struct DtcgExportDoc<'a> {
    #[serde(rename = "$description")]
    description: &'a str,
    #[serde(rename = "$vutId")]
    vut_id: &'a str,
    color: DtcgExportColors<'a>,
    radius: DtcgExportRadius<'a>,
}

#[inline]
const fn hex_nibble_byte(nibble: usize) -> u8 {
    match nibble & 0xF {
        0 => b'0',
        1 => b'1',
        2 => b'2',
        3 => b'3',
        4 => b'4',
        5 => b'5',
        6 => b'6',
        7 => b'7',
        8 => b'8',
        9 => b'9',
        10 => b'A',
        11 => b'B',
        12 => b'C',
        13 => b'D',
        14 => b'E',
        _ => b'F',
    }
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Channel is clamped to [0.0, 1.0], so (v * 255.0 + 0.5) is in [0, 255]"
)]
fn write_hex_buf(color: RgbaColor, out: &mut [u8; 9]) -> &str {
    let clamp = |val: f32| -> usize {
        if !val.is_finite() || val <= 0.0 {
            0
        } else if val >= 1.0 {
            255
        } else {
            (val * 255.0 + 0.5) as usize
        }
    };
    let red = clamp(color.r);
    let green = clamp(color.g);
    let blue = clamp(color.b);
    let alpha = clamp(color.a);
    *out = [
        b'#',
        hex_nibble_byte(red >> 4),
        hex_nibble_byte(red),
        hex_nibble_byte(green >> 4),
        hex_nibble_byte(green),
        hex_nibble_byte(blue >> 4),
        hex_nibble_byte(blue),
        hex_nibble_byte(alpha >> 4),
        hex_nibble_byte(alpha),
    ];
    let len = if alpha >= 255 { 7 } else { 9 };
    out.get(..len).map_or("#000000", |bytes| {
        core::str::from_utf8(bytes).unwrap_or("#000000")
    })
}

/// Exports a [`ThemeSpec`] into a valid W3C DTCG `.tokens.json` document.
///
/// # Errors
/// Returns [`ThemeError`] if JSON serialization fails.
pub fn export_dtcg_tokens(spec: &ThemeSpec) -> Result<String, ThemeError> {
    let mut hex_canvas = [0u8; 9];
    let mut hex_surface = [0u8; 9];
    let mut hex_container = [0u8; 9];
    let mut hex_container_high = [0u8; 9];
    let mut hex_glass = [0u8; 9];
    let mut hex_on_surface = [0u8; 9];
    let mut hex_muted = [0u8; 9];
    let mut hex_primary = [0u8; 9];
    let mut hex_on_primary = [0u8; 9];
    let mut hex_secondary = [0u8; 9];
    let mut hex_danger = [0u8; 9];
    let mut hex_success = [0u8; 9];
    let mut hex_warning = [0u8; 9];
    let mut hex_outline = [0u8; 9];

    let r_sm = alloc::format!("{}rem", spec.radius.sm);
    let r_md = alloc::format!("{}rem", spec.radius.md);
    let r_lg = alloc::format!("{}rem", spec.radius.lg);
    let r_xl = alloc::format!("{}rem", spec.radius.xl);

    let doc = DtcgExportDoc {
        description: &spec.display_name,
        vut_id: &spec.id,
        color: DtcgExportColors {
            token_type: "color",
            canvas: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.canvas, &mut hex_canvas),
            },
            danger: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.danger.solid, &mut hex_danger),
            },
            on_primary: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.primary.on_solid, &mut hex_on_primary),
            },
            on_surface: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.on_surface, &mut hex_on_surface),
            },
            on_surface_muted: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.on_surface_muted, &mut hex_muted),
            },
            outline: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.outline, &mut hex_outline),
            },
            primary: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.primary.solid, &mut hex_primary),
            },
            secondary: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.secondary.solid, &mut hex_secondary),
            },
            success: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.success.solid, &mut hex_success),
            },
            surface: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.surface, &mut hex_surface),
            },
            surface_container: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.surface_container, &mut hex_container),
            },
            surface_container_high: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.surface_container_high, &mut hex_container_high),
            },
            surface_glass: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.surface_glass, &mut hex_glass),
            },
            warning: DtcgExportValueToken {
                value: write_hex_buf(spec.colors.warning.solid, &mut hex_warning),
            },
        },
        radius: DtcgExportRadius {
            token_type: "dimension",
            lg: DtcgExportValueToken { value: &r_lg },
            md: DtcgExportValueToken { value: &r_md },
            sm: DtcgExportValueToken { value: &r_sm },
            xl: DtcgExportValueToken { value: &r_xl },
        },
    };

    serde_json::to_string_pretty(&doc).map_err(|e| ThemeError::Parse(alloc::format!("{e}")))
}

fn flatten_entries(
    entries: &BTreeMap<String, DtcgNode>,
    prefix: &mut Vec<String>,
    inherited_type: Option<&str>,
    out: &mut BTreeMap<String, DtcgLeaf>,
) {
    for (k, node) in entries {
        if k.starts_with('$') {
            continue;
        }
        match node {
            DtcgNode::Token(tok) => {
                prefix.push(k.clone());
                let key = prefix.join(".");
                let eff_type = tok.token_type.as_deref().or(inherited_type);
                if !key.is_empty() {
                    out.insert(
                        key,
                        DtcgLeaf {
                            token_type: eff_type.map(String::from),
                            value: tok.value.clone(),
                        },
                    );
                }
                prefix.pop();
            }
            DtcgNode::Group(grp) => {
                let eff_type = grp.token_type.as_deref().or(inherited_type);
                prefix.push(k.clone());
                flatten_entries(&grp.entries, prefix, eff_type, out);
                prefix.pop();
            }
            DtcgNode::Meta(_) => {}
        }
    }
}

fn resolve_leaf(
    key: &str,
    leaves: &BTreeMap<String, DtcgLeaf>,
    depth: usize,
) -> Result<DtcgLeaf, ThemeError> {
    if depth >= MAX_ALIAS_DEPTH {
        return Err(ThemeError::InheritanceCycle(String::from(key)));
    }
    let leaf = leaves.get(key).ok_or_else(|| ThemeError::InvalidField {
        field: String::from(key),
        reason: String::from("unresolved DTCG token alias"),
    })?;
    if let DtcgValue::Text(ref s) = leaf.value
        && let Some(inner) = s.strip_prefix('{').and_then(|x| x.strip_suffix('}'))
    {
        let mut target = resolve_leaf(inner.trim(), leaves, depth + 1)?;
        if target.token_type.is_none() {
            target.token_type.clone_from(&leaf.token_type);
        }
        return Ok(target);
    }
    Ok(leaf.clone())
}

fn parse_dtcg_color(key: &str, val: &DtcgValue) -> Result<Option<RgbaColor>, ThemeError> {
    match val {
        DtcgValue::Text(hex) => {
            let trimmed = hex.trim();
            RgbaColor::from_hex(trimmed)
                .map(Some)
                .ok_or_else(|| ThemeError::InvalidField {
                    field: String::from(key),
                    reason: alloc::format!("invalid hex color '{trimmed}'"),
                })
        }
        DtcgValue::ColorObject(obj) => {
            let [r, g, b] = obj.components;
            #[expect(
                clippy::cast_possible_truncation,
                reason = "DTCG color channels are normalized f32 values serialized via JSON f64"
            )]
            let rgba = [r as f32, g as f32, b as f32, obj.alpha as f32];
            if !rgba.iter().all(|v| v.is_finite()) {
                return Err(ThemeError::InvalidField {
                    field: String::from(key),
                    reason: String::from("color components and alpha must be finite"),
                });
            }
            Ok(Some(RgbaColor::new(rgba[0], rgba[1], rgba[2], rgba[3])))
        }
        _ => Ok(None),
    }
}

fn parse_dtcg_dimension_rem(key: &str, val: &DtcgValue) -> Result<Option<f32>, ThemeError> {
    match val {
        DtcgValue::Text(raw) => {
            let s = raw.trim();
            if let Some(raw_px) = s.strip_suffix("px") {
                let px = raw_px
                    .trim()
                    .parse::<f32>()
                    .map_err(|err| ThemeError::InvalidField {
                        field: String::from(key),
                        reason: alloc::format!("invalid px dimension '{s}': {err}"),
                    })?;
                if !px.is_finite() || px < 0.0 {
                    return Err(ThemeError::InvalidField {
                        field: String::from(key),
                        reason: alloc::format!("px dimension '{s}' must be finite and >= 0"),
                    });
                }
                return Ok(Some(px / PX_PER_REM));
            }
            if let Some(raw_rem) = s.strip_suffix("rem") {
                let rem =
                    raw_rem
                        .trim()
                        .parse::<f32>()
                        .map_err(|err| ThemeError::InvalidField {
                            field: String::from(key),
                            reason: alloc::format!("invalid rem dimension '{s}': {err}"),
                        })?;
                if !rem.is_finite() || rem < 0.0 {
                    return Err(ThemeError::InvalidField {
                        field: String::from(key),
                        reason: alloc::format!("rem dimension '{s}' must be finite and >= 0"),
                    });
                }
                return Ok(Some(rem));
            }
            Ok(None)
        }
        DtcgValue::DimensionObject(obj) => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "DTCG dimension tokens map to f32 UI layout units"
            )]
            let f = obj.value as f32;
            if !obj.value.is_finite() || !f.is_finite() || f < 0.0 {
                return Err(ThemeError::InvalidField {
                    field: String::from(key),
                    reason: String::from("dimension object value must be finite and >= 0"),
                });
            }
            match obj.unit.as_str() {
                "rem" => Ok(Some(f)),
                "px" => Ok(Some(f / PX_PER_REM)),
                other => Err(ThemeError::InvalidField {
                    field: String::from(key),
                    reason: alloc::format!(
                        "unsupported dimension unit '{other}' (expected 'px' or 'rem')"
                    ),
                }),
            }
        }
        _ => Ok(None),
    }
}

fn assign_semantic_color(path: &str, c: RgbaColor, out: &mut SemanticColorsPatch) {
    let tail = path.rsplit('.').next().unwrap_or(path);
    match tail {
        "canvas" | "background" => out.canvas = Some(c),
        "surface" => out.surface = Some(c),
        "surface-dim" | "surface_dim" => out.surface_dim = Some(c),
        "surface-bright" | "surface_bright" => out.surface_bright = Some(c),
        "surface-container-low" | "surface_container_low" => out.surface_container_low = Some(c),
        "surface-container" | "surface_container" | "card" => out.surface_container = Some(c),
        "surface-container-high" | "surface_container_high" => out.surface_container_high = Some(c),
        "surface-glass" | "surface_glass" | "glass" => out.surface_glass = Some(c),
        "surface-sunken" | "surface_sunken" => out.surface_sunken = Some(c),
        "surface-inverse" | "surface_inverse" => out.surface_inverse = Some(c),
        "scrim" => out.scrim = Some(c),
        "on-surface" | "on_surface" | "foreground" | "text" => out.on_surface = Some(c),
        "on-surface-muted" | "on_surface_muted" | "muted" => out.on_surface_muted = Some(c),
        "on-surface-subtle" | "on_surface_subtle" => out.on_surface_subtle = Some(c),
        "on-inverse" | "on_inverse" => out.on_inverse = Some(c),
        "primary" | "accent" => out.primary = Some(c),
        "on-primary" | "on_primary" => out.on_primary = Some(c),
        "secondary" => out.secondary = Some(c),
        "tertiary" => out.tertiary = Some(c),
        "danger" | "error" => out.danger = Some(c),
        "success" => out.success = Some(c),
        "warning" => out.warning = Some(c),
        "outline" | "border" => out.outline = Some(c),
        "outline-subtle" | "outline_subtle" => out.outline_subtle = Some(c),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{ThemeFormat, ThemeRegistry, presets};

    #[test]
    fn dtcg_alias_structured_objects_and_export_roundtrip() {
        let doc = r##"{
            "$vutId": "studio_export",
            "$description": "Design Token Studio Export",
            "$extends": "frosted_dark",
            "palette": {
                "$type": "color",
                "coral": { "$value": "#FF5A36" },
                "glass_tint": {
                    "$value": {
                        "colorSpace": "srgb",
                        "components": [0.07, 0.09, 0.13],
                        "alpha": 0.67
                    }
                }
            },
            "color": {
                "$type": "color",
                "primary": { "$value": "{palette.coral}" },
                "surface-glass": { "$value": "{palette.glass_tint}" }
            },
            "radius": {
                "$type": "dimension",
                "md": { "$value": "12px" },
                "lg": { "$value": { "value": 1.25, "unit": "rem" } }
            },
            "motion": {
                "standard": {
                    "$type": "cubicBezier",
                    "$value": [0.2, 0.0, 0.0, 1.0]
                }
            }
        }"##;

        let mut reg = ThemeRegistry::with_builtins();
        let spec = reg
            .register_from_str(doc, ThemeFormat::W3cDtcg)
            .expect("valid dtcg");
        assert_eq!(spec.id, "studio_export");
        assert!((spec.colors.primary.solid.r - 1.0).abs() < 0.01);
        assert!((spec.colors.surface_glass.a - 0.67).abs() < 0.01);
        assert!((spec.radius.md - 0.75).abs() < 1e-4);
        assert!((spec.radius.lg - 1.25).abs() < 1e-4);

        let exported = export_dtcg_tokens(&presets::frosted_dark()).expect("export");
        assert!(exported.contains("\"surface-glass\""));
        let reparsed = parse_dtcg_manifest(&exported).expect("reparse");
        assert_eq!(reparsed.id, "frosted_dark");
    }

    #[test]
    fn dtcg_rejects_malformed_dimensions_colors_and_alias_cycles_loudly() {
        let bad_px = r#"{ "radius": { "$type": "dimension", "md": { "$value": "abcpx" } } }"#;
        assert!(parse_dtcg_manifest(bad_px).is_err());

        let neg_dim = r#"{ "radius": { "$type": "dimension", "md": { "$value": "-4px" } } }"#;
        assert!(parse_dtcg_manifest(neg_dim).is_err());

        let bad_unit = r#"{ "radius": { "$type": "dimension", "md": { "$value": { "value": 8, "unit": "pt" } } } }"#;
        assert!(parse_dtcg_manifest(bad_unit).is_err());

        let bad_hex = r##"{ "color": { "$type": "color", "primary": { "$value": "#ZZZZZZ" } } }"##;
        assert!(parse_dtcg_manifest(bad_hex).is_err());

        let cycle = r#"{ "a": { "$value": "{b}" }, "b": { "$value": "{a}" } }"#;
        assert!(matches!(
            parse_dtcg_manifest(cycle),
            Err(ThemeError::InheritanceCycle(_))
        ));
    }
}
