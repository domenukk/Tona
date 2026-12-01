//! Registry-driven module parameter schema (`docs/design/tona_frontend_lane_workspace.md` §5).
//!
//! Every parameter a constructor or chain device accepts is derived from the `audio_engine`
//! module registry at runtime: the declared positional order
//! (`ModuleRegistry::get_positional_parameters`, SPEC §8.2), each parameter's
//! `ParameterDefinition` (range, default, unit, discrete flag, enum labels), asset input ports
//! and the module's registered parameter aliases. There are no per-module parameter tables here:
//! adding, renaming or reordering an engine parameter changes the schema everywhere at once.
//!
//! Where the engine declares a parameter name without metadata (a control port without a
//! `ParameterDefinition`, or a name that only appears as a registered parameter-alias target),
//! the schema reports a [`ModuleParamKind::Number`] whose range and default are `None` instead
//! of guessing.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

use audio_engine::{
    graph::{DataType, ParamFlags, ParamUnit, ParameterDefinition, PortDefinition},
    modules::registry::eq_ident_normalized,
};
use serde::{Deserialize, Serialize};
use tona_studio_protocol::ids::ParamId;

use crate::audio_engine_bridge::{module_registry, resolve_canonical_module};

/// Lower bound of an engine parameter that is an on/off switch.
const SWITCH_MIN: f32 = 0.0;
/// Upper bound of an engine parameter that is an on/off switch.
const SWITCH_MAX: f32 = 1.0;
/// Default values at or above this threshold mean "on" for an on/off switch.
const SWITCH_ON_THRESHOLD: f32 = 0.5;
/// Tolerance used when comparing declared switch bounds.
const SWITCH_BOUND_EPSILON: f32 = 1e-6;
/// First valid 1-based [`ParamId`] value.
const FIRST_PARAM_ID: u16 = 1;

/// Physical unit a numeric parameter value is expressed in (the engine's declared unit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParamValueUnit {
    /// Unitless value (ratios, amounts, counts and units `Tona` has no suffix for).
    Plain,
    /// Hertz (`.hz` / `.khz`).
    Hertz,
    /// Milliseconds (`.ms`, written as `.s` from one second up).
    Milliseconds,
    /// Seconds (`.s`, written as `.ms` below one second).
    Seconds,
    /// Decibels (`.db`).
    Decibels,
    /// Semitones (`.semitones`).
    Semitones,
}

impl From<ParamUnit> for ParamValueUnit {
    fn from(unit: ParamUnit) -> Self {
        match unit {
            ParamUnit::Hertz => Self::Hertz,
            ParamUnit::Milliseconds => Self::Milliseconds,
            ParamUnit::Seconds => Self::Seconds,
            ParamUnit::Decibels => Self::Decibels,
            ParamUnit::Semitones => Self::Semitones,
            ParamUnit::None | ParamUnit::Other => Self::Plain,
        }
    }
}

/// Perceptual scale a knob and a ramp move a numeric parameter in (SPEC §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParamScale {
    /// Linear in the declared unit (normalized amounts, decibels, pan, times).
    Linear,
    /// Logarithmic (per octave) — frequencies.
    Log,
}

impl ParamScale {
    /// The SPEC §11 perceptual scale for a parameter declared in `unit`.
    #[must_use]
    pub const fn for_unit(unit: ParamValueUnit) -> Self {
        match unit {
            ParamValueUnit::Hertz => Self::Log,
            ParamValueUnit::Plain
            | ParamValueUnit::Milliseconds
            | ParamValueUnit::Seconds
            | ParamValueUnit::Decibels
            | ParamValueUnit::Semitones => Self::Linear,
        }
    }
}

/// Whether a numeric parameter accepts any value or whole steps only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NumberResolution {
    /// Any real value inside the range.
    Continuous,
    /// Whole numbers only (indices and counts the engine declares `integer`).
    Discrete,
}

/// Declared inclusive range of a numeric parameter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NumberRange {
    /// Lowest accepted value in [`NumberParam::unit`].
    pub min: f64,
    /// Highest accepted value in [`NumberParam::unit`].
    pub max: f64,
}

/// Metadata of a numeric (knob) parameter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NumberParam {
    /// Declared range, or `None` when the engine declares no range for this name.
    pub range: Option<NumberRange>,
    /// Declared default, or `None` when the engine declares no definition for this name.
    pub default: Option<f64>,
    /// Unit the engine declares the value in.
    pub unit: ParamValueUnit,
    /// Perceptual scale derived from the unit (SPEC §11).
    pub scale: ParamScale,
    /// Continuous or whole-step values.
    pub resolution: NumberResolution,
}

impl NumberParam {
    /// A numeric parameter the engine names but declares no metadata for.
    #[must_use]
    pub const fn undeclared() -> Self {
        Self {
            range: None,
            default: None,
            unit: ParamValueUnit::Plain,
            scale: ParamScale::Linear,
            resolution: NumberResolution::Continuous,
        }
    }
}

/// What a file-path parameter points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PathKind {
    /// A shared asset input port (`DataType::Asset`): sample, wavetable or impulse response.
    Asset,
}

/// Kind of value a module parameter takes, and how a device card renders it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ModuleParamKind {
    /// Knob.
    Number(NumberParam),
    /// Tag pills (`#ladder`).
    Enum {
        /// Accepted tags, without `#`, in engine index order.
        tags: Vec<String>,
        /// Registered `(alias, variant_index)` pairs from `ParameterDefinition::enum_aliases`, without `#`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        aliases: Vec<(String, usize)>,
        /// Default tag, when the engine's default index names one.
        default: Option<String>,
    },
    /// Toggle (`true` / `false`).
    Bool {
        /// Default state.
        default: bool,
    },
    /// File picker (`"hall.wav"`).
    Path {
        /// What the path points at.
        kind: PathKind,
    },
}

/// One parameter of a module, in registry order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleParamSchema {
    /// Canonical engine parameter name (`cutoff`, `resonance`).
    pub name: String,
    /// Registered spellings that resolve to [`Self::name`] (`res`, `q`).
    pub aliases: Vec<String>,
    /// Value kind.
    pub kind: ModuleParamKind,
    /// Index in the module's positional order (SPEC §8.2), or `None` when the parameter can
    /// only be given by name.
    pub positional_index: Option<usize>,
}

/// Failure to build or query a module parameter schema.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModuleParamError {
    /// The module name resolves to no registered engine module.
    UnknownModule {
        /// Name as given.
        module: String,
    },
    /// The 1-based parameter id addresses no parameter of the module.
    UnknownParamId {
        /// Canonical module name.
        module: String,
        /// Requested id.
        param_id: u16,
        /// Number of parameters the module has.
        count: usize,
    },
}

impl fmt::Display for ModuleParamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownModule { module } => {
                write!(f, "'{module}' is not a registered audio_engine module")
            }
            Self::UnknownParamId {
                module,
                param_id,
                count,
            } => write!(
                f,
                "ParamId({param_id}) addresses no parameter of '{module}' (1-based, {count} parameters)"
            ),
        }
    }
}

/// Engine metadata of one registered module, gathered once per schema build.
struct ModuleMetadata {
    inputs: Vec<PortDefinition>,
    definitions: Vec<ParameterDefinition>,
    positional: Vec<String>,
    aliases: &'static [(&'static str, &'static str)],
}

impl ModuleMetadata {
    fn load(module: &str) -> Result<Self, ModuleParamError> {
        let canonical = canonical_module_name(module)?;
        let registry = module_registry();
        if let Some(node) = registry.create_node(&canonical) {
            return Ok(Self {
                inputs: node.definition().inputs,
                definitions: node.parameters(),
                positional: registry.get_positional_parameters(&canonical),
                aliases: registry.get_parameter_aliases(&canonical),
            });
        }
        if matches!(canonical.as_str(), "Clap" | "SandboxedVst3") {
            return Ok(Self {
                inputs: Vec::new(),
                definitions: Vec::new(),
                positional: alloc::vec![String::from("param_mod_id")],
                aliases: &[],
            });
        }
        Err(ModuleParamError::UnknownModule {
            module: module.to_string(),
        })
    }

    fn definition(&self, name: &str) -> Option<&ParameterDefinition> {
        self.definitions.iter().find(|def| def.name == name)
    }

    fn aliases_for(&self, name: &str) -> Vec<String> {
        aliases_for_param(self.aliases, name)
    }
}

fn aliases_for_param(aliases: &[(&'static str, &'static str)], name: &str) -> Vec<String> {
    aliases
        .iter()
        .filter(|&&(alias, target)| {
            eq_ident_normalized(target, name) && !eq_ident_normalized(alias, name)
        })
        .map(|&(alias, _)| alias.to_string())
        .collect()
}

/// Returns the canonical registry module name for `module`, or an error when it is not a
/// registered engine module.
///
/// # Errors
/// [`ModuleParamError::UnknownModule`] when no registered module matches.
pub fn canonical_module_name(module: &str) -> Result<String, ModuleParamError> {
    let norm: String = module
        .trim()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if matches!(
        norm.as_str(),
        "clap" | "clapplugin" | "claphost" | "tonarackclap"
    ) {
        return Ok(String::from("Clap"));
    }
    if matches!(
        norm.as_str(),
        "vst3"
            | "vst"
            | "vst3plugin"
            | "sandboxedvst3"
            | "tonarackvst3"
            | "plugin"
            | "externalplugin"
    ) {
        return Ok(String::from("SandboxedVst3"));
    }
    let canonical = resolve_canonical_module(module);
    if module_registry().is_registered(&canonical) {
        Ok(canonical)
    } else {
        Err(ModuleParamError::UnknownModule {
            module: module.to_string(),
        })
    }
}

/// Returns every parameter of `module` in registry order.
///
/// Accepts constructor or chain-device spellings (alias or canonical name): positional order
/// first, then asset inputs, then names only declared as registered parameter-alias targets.
///
/// # Errors
/// [`ModuleParamError::UnknownModule`] when `module` resolves to no registered module.
pub fn module_param_schema(module: &str) -> Result<Vec<ModuleParamSchema>, ModuleParamError> {
    let meta = ModuleMetadata::load(module)?;
    let mut schema = positional_params(&meta);
    append_asset_params(&meta, &mut schema);
    append_alias_only_params(&meta, &mut schema);
    Ok(schema)
}

/// Returns the parameter addressed by the 1-based `param_id` (index into
/// [`module_param_schema`]).
///
/// # Errors
/// [`ModuleParamError::UnknownModule`] for an unregistered module and
/// [`ModuleParamError::UnknownParamId`] when `param_id` is 0 or past the last parameter.
pub fn module_param_for_id(
    module: &str,
    param_id: ParamId,
) -> Result<ModuleParamSchema, ModuleParamError> {
    let schema = module_param_schema(module)?;
    let count = schema.len();
    let unknown = || ModuleParamError::UnknownParamId {
        module: resolve_canonical_module(module),
        param_id: param_id.0,
        count,
    };
    let index = usize::from(param_id.0.checked_sub(FIRST_PARAM_ID).ok_or_else(unknown)?);
    schema.into_iter().nth(index).ok_or_else(unknown)
}

/// Returns the canonical name of the parameter addressed by the 1-based `param_id`.
///
/// # Errors
/// Same as [`module_param_for_id`].
pub fn param_name_for_id(module: &str, param_id: ParamId) -> Result<String, ModuleParamError> {
    module_param_for_id(module, param_id).map(|param| param.name)
}

/// Returns the parameter of `module` that `name` (canonical or registered alias) addresses,
/// or `None` when the module has no such parameter.
///
/// # Errors
/// [`ModuleParamError::UnknownModule`] when `module` resolves to no registered module.
pub fn find_module_param(
    module: &str,
    name: &str,
) -> Result<Option<ModuleParamSchema>, ModuleParamError> {
    let canonical = canonical_module_name(module)?;
    let registry = module_registry();
    if let Some(definition) = registry.get_parameter_definition(&canonical, name) {
        if is_hidden(&definition) {
            return Ok(None);
        }
        let positional = registry.get_positional_parameters(&canonical);
        let positional_index = positional.iter().position(|p| p == &definition.name);
        let aliases =
            aliases_for_param(registry.get_parameter_aliases(&canonical), &definition.name);
        let kind = kind_from_definition(&definition);
        return Ok(Some(ModuleParamSchema {
            name: definition.name,
            aliases,
            kind,
            positional_index,
        }));
    }
    let resolved = registry.resolve_parameter_name(&canonical, name);
    Ok(module_param_schema(&canonical)?.into_iter().find(|param| {
        eq_ident_normalized(&param.name, &resolved)
            || eq_ident_normalized(&param.name, name)
            || param
                .aliases
                .iter()
                .any(|alias| eq_ident_normalized(alias, name))
    }))
}

fn positional_params(meta: &ModuleMetadata) -> Vec<ModuleParamSchema> {
    let mut schema = Vec::with_capacity(meta.positional.len());
    for (index, name) in meta.positional.iter().enumerate() {
        let kind = match meta.definition(name) {
            Some(definition) if is_hidden(definition) => continue,
            Some(definition) => kind_from_definition(definition),
            None => ModuleParamKind::Number(NumberParam::undeclared()),
        };
        schema.push(ModuleParamSchema {
            name: name.clone(),
            aliases: meta.aliases_for(name),
            kind,
            positional_index: Some(index),
        });
    }
    schema
}

fn append_asset_params(meta: &ModuleMetadata, schema: &mut Vec<ModuleParamSchema>) {
    for port in &meta.inputs {
        let is_asset = port.data_types.contains(&DataType::Asset);
        if !is_asset || contains_param(schema, &port.name) {
            continue;
        }
        schema.push(ModuleParamSchema {
            name: port.name.clone(),
            aliases: meta.aliases_for(&port.name),
            kind: ModuleParamKind::Path {
                kind: PathKind::Asset,
            },
            positional_index: None,
        });
    }
}

fn append_alias_only_params(meta: &ModuleMetadata, schema: &mut Vec<ModuleParamSchema>) {
    for &(_, target) in meta.aliases {
        let declared_elsewhere = meta
            .definitions
            .iter()
            .any(|definition| eq_ident_normalized(&definition.name, target))
            || meta
                .inputs
                .iter()
                .any(|port| eq_ident_normalized(&port.name, target));
        if declared_elsewhere || contains_param(schema, target) {
            continue;
        }
        schema.push(ModuleParamSchema {
            name: target.to_string(),
            aliases: meta.aliases_for(target),
            kind: ModuleParamKind::Number(NumberParam::undeclared()),
            positional_index: None,
        });
    }
}

fn contains_param(schema: &[ModuleParamSchema], name: &str) -> bool {
    schema
        .iter()
        .any(|param| eq_ident_normalized(&param.name, name))
}

const fn is_hidden(definition: &ParameterDefinition) -> bool {
    definition.flags.contains(ParamFlags::HIDDEN) || definition.flags.contains(ParamFlags::READONLY)
}

fn is_switch(definition: &ParameterDefinition) -> bool {
    if definition.flags.contains(ParamFlags::BYPASS) {
        return true;
    }
    definition.is_integer
        && (definition.min - SWITCH_MIN).abs() < SWITCH_BOUND_EPSILON
        && (definition.max - SWITCH_MAX).abs() < SWITCH_BOUND_EPSILON
}

fn kind_from_definition(definition: &ParameterDefinition) -> ModuleParamKind {
    if let Some(labels) = definition
        .enum_labels
        .as_ref()
        .filter(|labels| !labels.is_empty())
    {
        return enum_kind(labels, &definition.enum_aliases, definition.default);
    }
    if is_switch(definition) {
        return ModuleParamKind::Bool {
            default: definition.default >= SWITCH_ON_THRESHOLD,
        };
    }
    let unit = ParamValueUnit::from(definition.unit_kind());
    ModuleParamKind::Number(NumberParam {
        range: (definition.min < definition.max).then(|| NumberRange {
            min: f64::from(definition.min),
            max: f64::from(definition.max),
        }),
        default: Some(f64::from(definition.default)),
        unit,
        scale: ParamScale::for_unit(unit),
        resolution: if definition.is_integer {
            NumberResolution::Discrete
        } else {
            NumberResolution::Continuous
        },
    })
}

fn enum_kind(
    labels: &[String],
    enum_aliases: &[(String, usize)],
    default_value: f32,
) -> ModuleParamKind {
    let tags: Vec<String> = labels
        .iter()
        .map(|label| label.trim_start_matches('#').to_string())
        .collect();
    let aliases: Vec<(String, usize)> = enum_aliases
        .iter()
        .map(|(alias, idx)| (alias.trim_start_matches('#').to_string(), *idx))
        .collect();
    let default = enum_index(default_value).and_then(|index| tags.get(index).cloned());
    ModuleParamKind::Enum {
        tags,
        aliases,
        default,
    }
}

/// Index named by an enum parameter's stored value, or `None` for a negative/non-finite value.
fn enum_index(value: f32) -> Option<usize> {
    (value.is_finite() && value >= 0.0).then_some(value as usize)
}

impl ModuleParamKind {
    /// The tag an enum parameter's stored engine value (`0.0`, `1.0`, ...) selects, or `None`
    /// when this is not an enum or the value names no tag.
    #[must_use]
    pub fn enum_tag_at(&self, value: f32) -> Option<&str> {
        match self {
            Self::Enum { tags, .. } => enum_index(value)
                .and_then(|index| tags.get(index))
                .map(String::as_str),
            Self::Number(_) | Self::Bool { .. } | Self::Path { .. } => None,
        }
    }

    /// Resolves a canonical `#tag` or registered enum alias to its 0-based variant index (`ML.67`).
    #[must_use]
    pub fn resolve_enum_tag_index(&self, tag: &str) -> Option<usize> {
        let Self::Enum { tags, aliases, .. } = self else {
            return None;
        };
        let cleaned = tag.trim().trim_start_matches(['#', ':']).trim();
        if cleaned.is_empty() {
            return None;
        }
        if let Some(idx) = tags
            .iter()
            .position(|t| t.eq_ignore_ascii_case(cleaned) || eq_ident_normalized(t, cleaned))
        {
            return Some(idx);
        }
        aliases
            .iter()
            .find(|(alias, _)| {
                alias.eq_ignore_ascii_case(cleaned) || eq_ident_normalized(alias, cleaned)
            })
            .map(|&(_, idx)| idx)
    }

    /// Returns the canonical `#`-prefixed tag list when this parameter is a [`Self::Enum`] (`ML.67`).
    #[must_use]
    pub fn canonical_hash_tags(&self) -> Option<Vec<String>> {
        match self {
            Self::Enum { tags, .. } => Some(
                tags.iter()
                    .map(|t| alloc::format!("#{}", t.trim_start_matches('#')))
                    .collect(),
            ),
            Self::Number(_) | Self::Bool { .. } | Self::Path { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema(module: &str) -> Vec<ModuleParamSchema> {
        module_param_schema(module).expect("registered module")
    }

    fn param<'s>(schema: &'s [ModuleParamSchema], name: &str) -> &'s ModuleParamSchema {
        schema
            .iter()
            .find(|param| param.name == name)
            .unwrap_or_else(|| panic!("parameter '{name}' missing from {schema:?}"))
    }

    #[test]
    fn positional_order_matches_registry() {
        let lpf = schema("lpf");
        let registry = module_registry();
        let order = registry.get_positional_parameters(&resolve_canonical_module("lpf"));
        for entry in lpf.iter().filter(|entry| entry.positional_index.is_some()) {
            let index = entry.positional_index.expect("positional");
            assert_eq!(order.get(index), Some(&entry.name));
        }
        assert_eq!(
            lpf.first().map(|entry| entry.name.as_str()),
            order.first().map(String::as_str)
        );
    }

    #[test]
    fn frequency_parameter_is_log_number_with_engine_range() {
        let lpf = schema("lpf");
        let cutoff = param(&lpf, "cutoff");
        let definition = module_registry()
            .get_parameter_definition(&resolve_canonical_module("lpf"), "cutoff")
            .expect("cutoff definition");
        let ModuleParamKind::Number(number) = cutoff.kind else {
            panic!("cutoff must be a number: {cutoff:?}");
        };
        assert_eq!(number.unit, ParamValueUnit::Hertz);
        assert_eq!(number.scale, ParamScale::Log);
        assert_eq!(
            number.range,
            Some(NumberRange {
                min: f64::from(definition.min),
                max: f64::from(definition.max),
            })
        );
        assert_eq!(number.default, Some(f64::from(definition.default)));
        assert_eq!(cutoff.positional_index, Some(0));
    }

    #[test]
    fn aliases_come_from_registry() {
        let lpf = schema("lpf");
        let canonical = resolve_canonical_module("lpf");
        for &(alias, target) in module_registry().get_parameter_aliases(&canonical) {
            if let Some(entry) = lpf.iter().find(|entry| entry.name == target)
                && alias != target
            {
                assert!(
                    entry.aliases.iter().any(|a| a == alias),
                    "{alias} -> {target}"
                );
            }
        }
    }

    #[test]
    fn discrete_switch_is_bool_and_asset_port_is_path() {
        let synth = schema("Synth");
        let switches: Vec<_> = synth
            .iter()
            .filter(|entry| matches!(entry.kind, ModuleParamKind::Bool { .. }))
            .collect();
        assert!(
            !switches.is_empty(),
            "Synth declares integer 0..1 switches: {synth:?}"
        );
        for switch in switches {
            let definition = module_registry()
                .get_parameter_definition("Synth", &switch.name)
                .expect("switch definition");
            assert!(definition.is_integer || definition.flags.contains(ParamFlags::BYPASS));
        }
        let wavetable = schema("Wavetable");
        assert!(wavetable.iter().any(|entry| matches!(
            entry.kind,
            ModuleParamKind::Path {
                kind: PathKind::Asset
            }
        )));
    }

    #[test]
    fn alias_only_names_are_undeclared_numbers() {
        let meta = ModuleMetadata {
            inputs: Vec::new(),
            definitions: Vec::new(),
            positional: alloc::vec![String::from("raw_port")],
            aliases: &[("uni", "unison_voices")],
        };
        let mut synthetic = positional_params(&meta);
        append_alias_only_params(&meta, &mut synthetic);
        let raw_port = param(&synthetic, "raw_port");
        assert_eq!(
            raw_port.kind,
            ModuleParamKind::Number(NumberParam::undeclared())
        );
        assert_eq!(raw_port.positional_index, Some(0));

        let alias_only = param(&synthetic, "unison_voices");
        assert_eq!(
            alias_only.kind,
            ModuleParamKind::Number(NumberParam::undeclared())
        );
        assert_eq!(alias_only.positional_index, None);
        assert_eq!(alias_only.aliases, alloc::vec![String::from("uni")]);

        let poly = schema("PolySynth");
        let unison = param(&poly, "unison");
        assert_eq!(
            unison.kind,
            ModuleParamKind::Number(NumberParam {
                range: Some(NumberRange { min: 0.0, max: 1.0 }),
                default: Some(0.0),
                unit: ParamValueUnit::Plain,
                scale: ParamScale::Linear,
                resolution: NumberResolution::Continuous,
            })
        );
        let drum = schema("Drum");
        assert!(drum.iter().any(|entry| entry.name == "decay"));
        assert!(drum.iter().any(|entry| entry.name == "punch"));
    }

    #[test]
    fn param_ids_are_one_based() {
        let lpf = schema("lpf");
        assert_eq!(
            param_name_for_id("lpf", ParamId(1)),
            Ok(lpf[0].name.clone())
        );
        let count = lpf.len();
        let last = u16::try_from(count).expect("small schema");
        assert_eq!(
            param_name_for_id("lpf", ParamId(last)),
            Ok(lpf[count - 1].name.clone())
        );
        assert!(matches!(
            param_name_for_id("lpf", ParamId(0)),
            Err(ModuleParamError::UnknownParamId { param_id: 0, .. })
        ));
        assert!(matches!(
            param_name_for_id("lpf", ParamId(last + 1)),
            Err(ModuleParamError::UnknownParamId { .. })
        ));
    }

    #[test]
    fn unknown_module_is_an_error() {
        assert!(matches!(
            module_param_schema("NoSuchModuleXyz"),
            Err(ModuleParamError::UnknownModule { .. })
        ));
    }

    #[test]
    fn find_resolves_aliases() {
        let res = find_module_param("lpf", "freq").expect("module");
        assert_eq!(res.map(|entry| entry.name), Some(String::from("cutoff")));
        assert_eq!(find_module_param("lpf", "nonexistent_param"), Ok(None));
    }

    #[test]
    fn enum_tag_lookup() {
        let kind = ModuleParamKind::Enum {
            tags: alloc::vec![String::from("svf"), String::from("ladder")],
            aliases: alloc::vec![(String::from("ladder24"), 1)],
            default: None,
        };
        assert_eq!(kind.enum_tag_at(1.0), Some("ladder"));
        assert_eq!(kind.enum_tag_at(2.0), None);
        assert_eq!(kind.enum_tag_at(-1.0), None);
        assert_eq!(kind.resolve_enum_tag_index("#ladder24"), Some(1));
        assert_eq!(kind.resolve_enum_tag_index("#svf"), Some(0));
        let labels = alloc::vec![String::from("#svf"), String::from("ladder")];
        let aliases = alloc::vec![(String::from("#ladder24"), 1)];
        assert_eq!(
            enum_kind(&labels, &aliases, 1.0),
            ModuleParamKind::Enum {
                tags: alloc::vec![String::from("svf"), String::from("ladder")],
                aliases: alloc::vec![(String::from("ladder24"), 1)],
                default: Some(String::from("ladder")),
            }
        );
    }

    #[test]
    fn plugin_modules_expose_only_param_mod_id() {
        for plugin in ["Clap", "SandboxedVst3", "TonaRack CLAP", "TonaRack VST3"] {
            let schema = module_param_schema(plugin).expect("schema");
            assert_eq!(schema.len(), 1);
            assert_eq!(schema[0].name, "param_mod_id");
        }
    }
}
