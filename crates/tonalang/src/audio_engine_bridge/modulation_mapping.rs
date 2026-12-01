//! Relative modulation mapping for modulation cables (`lfo -> node.param`, SPEC §0.4 / §10).
//!
//! Most engine parameter ports treat a connected audio buffer as the parameter's *absolute*
//! value, so a raw `±depth` LFO wired straight into e.g. `Bitcrusher.bits` would replace the
//! parameter with the LFO signal. For every such target the bridge inserts a
//! [`MODULE_MOD_MAP`] node that re-centres the modulation on the parameter's user-set base value
//! and scales it to the parameter's declared range. Ports whose node already interprets the
//! buffer relative to its own base (see [`NATIVE_RELATIVE_MOD_TARGETS`]) keep a direct cable.

use alloc::string::{String, ToString};

use audio_engine::{
    graph::{NodeId, ParameterDefinition, generate_node_id},
    modules::{
        ModMapCurve,
        mod_map::{PARAM_CENTER, PARAM_CURVE, PARAM_LOWER, PARAM_SCALE, PARAM_UPPER},
        names::{
            MODULE_FORMANT, MODULE_LADDER_FILTER, MODULE_MOD_MAP, MODULE_POLY_SYNTH, MODULE_SYNTH,
            MODULE_ZDF_FILTER, PARAM_CUTOFF, PARAM_DRIVE, PARAM_RES, PARAM_RESONANCE, PARAM_VOWEL,
        },
    },
    persistence::SerializedNode,
};
use hashbrown::HashMap;

use super::create_audio_module;

/// `(module, port)` targets whose node natively treats a connected modulation buffer relative to
/// its own base value (bipolar `±1` = `±3` octaves for cutoffs, additive offsets for
/// resonance/drive). These keep a direct modulation cable without a [`MODULE_MOD_MAP`].
pub const NATIVE_RELATIVE_MOD_TARGETS: &[(&str, &str)] = &[
    (MODULE_FORMANT, PARAM_VOWEL),
    (MODULE_FORMANT, PARAM_RESONANCE),
    (MODULE_LADDER_FILTER, PARAM_CUTOFF),
    (MODULE_LADDER_FILTER, PARAM_RES),
    (MODULE_SYNTH, PARAM_CUTOFF),
    (MODULE_SYNTH, PARAM_RESONANCE),
    (MODULE_POLY_SYNTH, PARAM_CUTOFF),
    (MODULE_ZDF_FILTER, PARAM_CUTOFF),
    (MODULE_ZDF_FILTER, PARAM_RESONANCE),
    (MODULE_ZDF_FILTER, PARAM_DRIVE),
];

/// Octaves swept per unit of modulation on frequency parameters; matches the native `±1 = ±3`
/// octave convention of the filter cutoff handlers.
pub const MOD_OCTAVES_PER_UNIT: f32 = 3.0;
/// Attenuverter amounts above this magnitude are depths in the target's own units
/// (`wob * 350.hz -> lead.cutoff` sweeps ±350 Hz); smaller ones are normalized depths.
pub const ABSOLUTE_AMOUNT_THRESHOLD: f32 = 10.0;
/// Wide unclamped bound for intermediate zero-centered delta [`MODULE_MOD_MAP`] nodes in a multi-cable sum.
pub const ABSOLUTE_AMOUNT_THRESHOLD_WIDE: f32 = 1_000_000.0;
/// Serialized parameter key recording the un-clamped additive cable offset on [`MODULE_MOD_MAP`].
pub const PARAM_INTERNAL_CABLE_OFFSET: &str = "__cable_offset";
/// Serialized parameter key marking an intermediate zero-centered delta [`MODULE_MOD_MAP`] stage.
pub const PARAM_INTERNAL_DELTA_STAGE: &str = "__delta_stage";
/// Full-depth linear modulation spans half the parameter range either side of the base value.
const LINEAR_SPAN_FRACTION: f32 = 0.5;
/// Parameter unit that selects the exponential (octave) mapping curve.
const FREQUENCY_UNIT: &str = "Hz";
/// Unity outer scale applied after summing per-cable zero-centered modulation deltas.
const UNITY_OUTER_SCALE: f32 = 1.0;
/// Marker flag value stored under [`PARAM_INTERNAL_DELTA_STAGE`].
const DELTA_STAGE_MARKER_VALUE: f32 = 1.0;

/// Returns true if `(module, port)` natively handles relative modulation.
#[must_use]
pub fn is_native_relative_target(module: &str, port: &str) -> bool {
    NATIVE_RELATIVE_MOD_TARGETS
        .iter()
        .any(|&(m, p)| m == module && p.eq_ignore_ascii_case(port))
}

/// Parameters of one inserted [`MODULE_MOD_MAP`] node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModMapConfig {
    /// Unmodulated base value of the target parameter (plus any offset, clamped to `[lower, upper]`).
    pub center: f32,
    /// Modulation scale (value units for linear, octaves for the octave curve).
    pub scale: f32,
    /// Lower output clamp (parameter minimum).
    pub lower: f32,
    /// Upper output clamp (parameter maximum).
    pub upper: f32,
    /// Mapping curve.
    pub curve: ModMapCurve,
    /// Raw additive cable offset (`0.0` when none or on relative attenuverters).
    pub cable_offset: f32,
}

impl ModMapConfig {
    /// Builds the mapping for a target parameter set to `base`, attenuverted by `amount`.
    ///
    /// Frequency parameters (`unit = "Hz"` with a positive minimum) sweep exponentially by
    /// [`MOD_OCTAVES_PER_UNIT`] octaves per unit; all other parameters sweep linearly by half
    /// their declared range per unit. The output is always clamped to the declared range.
    #[must_use]
    pub fn for_parameter(
        definition: &ParameterDefinition,
        base: f32,
        amount: f32,
        offset: Option<f32>,
    ) -> Self {
        let lower = definition.min.min(definition.max);
        let upper = definition.min.max(definition.max);
        let cable_offset = offset.unwrap_or(ZERO_OFFSET);
        let center = (base + cable_offset).clamp(lower, upper);
        let is_frequency =
            definition.unit.eq_ignore_ascii_case(FREQUENCY_UNIT) && lower > 0.0 && center > 0.0;
        let is_ms = definition.unit_kind() == audio_engine::graph::ParamUnit::Milliseconds;
        let (curve, unit_scale) = if amount.abs() > ABSOLUTE_AMOUNT_THRESHOLD || is_ms {
            (ModMapCurve::Linear, UNITY_OUTER_SCALE)
        } else if is_frequency {
            (ModMapCurve::Octaves, MOD_OCTAVES_PER_UNIT)
        } else {
            (ModMapCurve::Linear, (upper - lower) * LINEAR_SPAN_FRACTION)
        };
        Self {
            center,
            scale: unit_scale * amount,
            lower,
            upper,
            curve,
            cable_offset,
        }
    }

    /// Serializes the mapping into [`MODULE_MOD_MAP`] node parameters.
    fn to_parameters(self) -> HashMap<String, f32> {
        let mut params: HashMap<String, f32> = [
            (PARAM_CENTER, self.center),
            (PARAM_SCALE, self.scale),
            (PARAM_LOWER, self.lower),
            (PARAM_UPPER, self.upper),
            (PARAM_CURVE, self.curve.to_f32()),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
        if self.cable_offset != ZERO_OFFSET {
            params.insert(PARAM_INTERNAL_CABLE_OFFSET.to_string(), self.cable_offset);
        }
        params
    }
}

/// Tolerance for comparing normalized `ModMap` bounds and offsets.
const MOD_MAP_PARAM_EPS: f32 = 1.0e-6;
/// Zero additive offset when a cable carries no explicit offset.
const ZERO_OFFSET: f32 = 0.0;

#[must_use]
fn normalize_plugin_modulation_param(canonical_module: &str, trimmed: &str) -> Option<String> {
    if canonical_module != crate::types::constants::MODULE_VST3
        && canonical_module != crate::types::constants::MODULE_CLAP
    {
        return None;
    }
    let candidate = match trimmed.to_ascii_lowercase().as_str() {
        crate::types::constants::PARAM_VOL | crate::types::constants::PARAM_VOLUME | "level" => {
            crate::types::constants::PARAM_GAIN
        }
        crate::types::constants::PARAM_CUT | crate::types::constants::PARAM_LPF => PARAM_CUTOFF,
        PARAM_RES => PARAM_RESONANCE,
        "drv" => PARAM_DRIVE,
        _ => trimmed,
    };
    if super::is_plugin_param_key(candidate)
        || audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(candidate)
            .is_some()
    {
        Some(candidate.to_ascii_lowercase())
    } else {
        None
    }
}

/// Normalizes a `Tona` modulation parameter shorthand (`wid` -> `width`, `drv` -> `drive`,
/// `fb` -> `feedback`, `damp` -> `damping`, `room` -> `decay`, `thresh` -> `threshold`) to the
/// concrete modulatable input port name exposed on `canonical_module`.
#[must_use]
pub fn normalize_modulation_target_param<'a>(
    canonical_module: &str,
    raw_param: &'a str,
) -> alloc::borrow::Cow<'a, str> {
    let trimmed = raw_param.trim();
    if canonical_module.is_empty() || trimmed.is_empty() {
        return alloc::borrow::Cow::Borrowed(raw_param);
    }
    if canonical_module == MODULE_POLY_SYNTH
        && matches!(trimmed.to_ascii_lowercase().as_str(), "drive" | "drv")
    {
        return alloc::borrow::Cow::Borrowed(PARAM_DRIVE);
    }
    if let Some(plugin_param) = normalize_plugin_modulation_param(canonical_module, trimmed) {
        return alloc::borrow::Cow::Owned(plugin_param);
    }
    if let Some(port) = super::resolve_modulation_target_port(canonical_module, trimmed) {
        return alloc::borrow::Cow::Owned(port);
    }
    let resolved = super::resolve_parameter_name(canonical_module, trimmed);
    if resolved != trimmed
        && let Some(port) = super::resolve_modulation_target_port(canonical_module, &resolved)
    {
        return alloc::borrow::Cow::Owned(port);
    }
    let is_synth_pw_mod = matches!(
        canonical_module,
        MODULE_POLY_SYNTH | MODULE_SYNTH | crate::types::constants::MODULE_OSCILLATOR
    );
    let candidate_opt = match trimmed.to_ascii_lowercase().as_str() {
        "wid" | "stereo" if !is_synth_pw_mod => Some("width"),
        "drv" => Some(PARAM_DRIVE),
        "fb" => Some("feedback"),
        "damp" => Some("damping"),
        "room" | "room_size" => Some("decay"),
        "thresh" => Some("threshold"),
        "cut" | "lpf" => Some(PARAM_CUTOFF),
        "res" => Some(PARAM_RESONANCE),
        "vol" | "volume" | "level" => Some("gain"),
        _ => None,
    };
    if let Some(cand) = candidate_opt
        && let Some(port) = super::resolve_modulation_target_port(canonical_module, cand)
    {
        return alloc::borrow::Cow::Owned(port);
    }
    alloc::borrow::Cow::Borrowed(raw_param)
}

#[must_use]
fn resolve_mod_target_definition(
    target_module: &str,
    target_port: &str,
) -> Option<(Option<String>, ParameterDefinition)> {
    let norm_port = normalize_modulation_target_param(target_module, target_port);
    let params = create_audio_module(target_module).parameters();
    params
        .iter()
        .find(|def| {
            def.name.eq_ignore_ascii_case(target_port)
                || def.name.eq_ignore_ascii_case(norm_port.as_ref())
        })
        .cloned()
        .map(|def| (None, def))
        .or_else(|| {
            super::drum_params::drum_pad_port_parameter_definition(target_module, target_port)
                .map(|(pad_key, def)| (Some(pad_key), def))
        })
}

/// Self-oscillation resonance scale factor (`[0..1]` normalized -> `[0..4]` on `LadderFilter.res`).
const LADDER_RES_SELF_OSC_SCALE: f32 = 4.0;
/// Upper magnitude of normalized `[0..1]` modulation depths/offsets on `LadderFilter.res`.
const NORMALIZED_RES_MOD_LIMIT: f32 = 1.0;

#[must_use]
fn scale_ladder_res_mod_pair(
    target_module: &str,
    target_port: &str,
    amount: f32,
    offset: Option<f32>,
) -> (bool, f32, Option<f32>) {
    let is_ladder_res =
        target_module == MODULE_LADDER_FILTER && target_port.eq_ignore_ascii_case(PARAM_RES);
    if !is_ladder_res {
        return (false, amount, offset);
    }
    let eff_amount = if amount.abs() <= NORMALIZED_RES_MOD_LIMIT {
        amount * LADDER_RES_SELF_OSC_SCALE
    } else {
        amount
    };
    let eff_offset = offset.map(|o| {
        if o.abs() <= NORMALIZED_RES_MOD_LIMIT {
            o * LADDER_RES_SELF_OSC_SCALE
        } else {
            o
        }
    });
    (true, eff_amount, eff_offset)
}

/// Plans the [`MODULE_MOD_MAP`] needed in front of `target_port` on a `target_module` node whose
/// translated parameters are `target_params`, or `None` if the cable should stay direct (native
/// relative target driven by a normalized depth, or a port without a parameter definition such
/// as an audio input).
#[must_use]
pub fn plan_mod_map(
    target_module: &str,
    target_port: &str,
    target_params: &HashMap<String, f32>,
    amount: f32,
    offset: Option<f32>,
) -> Option<ModMapConfig> {
    let (is_ladder_res, eff_amount, eff_offset) =
        scale_ladder_res_mod_pair(target_module, target_port, amount, offset);
    // Native relative targets read a normalized cable directly (±1 = ±3 octaves) when at unity
    // with no offset; a non-unity normalized depth or relative offset gets a per-cable linear
    // attenuverter ModMap so shared modulator sources are never mutated in-place (F7.4).
    if is_native_relative_target(target_module, target_port)
        && eff_amount.abs() <= ABSOLUTE_AMOUNT_THRESHOLD
        && eff_offset.is_none_or(|o| o.abs() <= ABSOLUTE_AMOUNT_THRESHOLD)
    {
        if !is_ladder_res
            && eff_offset.is_none()
            && (eff_amount - UNITY_OUTER_SCALE).abs() <= MOD_MAP_PARAM_EPS
        {
            return None;
        }
        return Some(ModMapConfig {
            center: eff_offset.unwrap_or(ZERO_OFFSET),
            scale: eff_amount,
            lower: -ABSOLUTE_AMOUNT_THRESHOLD,
            upper: ABSOLUTE_AMOUNT_THRESHOLD,
            curve: ModMapCurve::Linear,
            cable_offset: ZERO_OFFSET,
        });
    }
    let (pad_param_alias, definition) = resolve_mod_target_definition(target_module, target_port)?;
    let base = target_params
        .get(&definition.name)
        .or_else(|| pad_param_alias.as_ref().and_then(|k| target_params.get(k)))
        .copied()
        .unwrap_or(definition.default);
    let unit_kind = definition.unit_kind();
    let scaled_amount = unit_kind.from_si(eff_amount);
    let scaled_offset = eff_offset.map(|o| unit_kind.from_si(o));
    let mut config = ModMapConfig::for_parameter(&definition, base, scaled_amount, scaled_offset);
    if target_module == MODULE_LADDER_FILTER && definition.name.eq_ignore_ascii_case(PARAM_DRIVE) {
        config.curve = ModMapCurve::Linear;
        config.scale = scaled_amount;
    } else if super::is_linear_amplitude_param(target_module, &definition.name)
        && scaled_amount.abs() <= ABSOLUTE_AMOUNT_THRESHOLD
        && scaled_offset.is_none()
    {
        config.curve = ModMapCurve::Amplitude;
        config.scale = scaled_amount;
    }
    Some(config)
}

/// Plans per-cable zero-centered delta [`ModMapConfig`] stages plus a single outer clamping
/// [`ModMapConfig`] when `>= 2` modulation cables fan into the same `ModMap`-backed target port.
#[must_use]
pub fn plan_multi_mod_map(
    target_module: &str,
    target_port: &str,
    target_params: &HashMap<String, f32>,
    cables: &[(f32, Option<f32>)],
) -> Option<(alloc::vec::Vec<ModMapConfig>, ModMapConfig)> {
    if cables.len() < 2 {
        return None;
    }
    if is_native_relative_target(target_module, target_port)
        && cables.iter().all(|&(amt, off)| {
            let (_, eff_amt, eff_off) =
                scale_ladder_res_mod_pair(target_module, target_port, amt, off);
            eff_amt.abs() <= ABSOLUTE_AMOUNT_THRESHOLD
                && eff_off.is_none_or(|o| o.abs() <= ABSOLUTE_AMOUNT_THRESHOLD)
        })
    {
        return None;
    }
    let (pad_param_alias, definition) = resolve_mod_target_definition(target_module, target_port)?;
    let base = target_params
        .get(&definition.name)
        .or_else(|| pad_param_alias.as_ref().and_then(|k| target_params.get(k)))
        .copied()
        .unwrap_or(definition.default);
    let unit_kind = definition.unit_kind();
    let lower = definition.min.min(definition.max);
    let upper = definition.min.max(definition.max);
    let is_amp_param = super::is_linear_amplitude_param(target_module, &definition.name);
    let is_ladder_drive =
        target_module == MODULE_LADDER_FILTER && definition.name.eq_ignore_ascii_case(PARAM_DRIVE);

    let mut offset_sum = ZERO_OFFSET;
    let mut raw_specs = alloc::vec::Vec::with_capacity(cables.len());
    for &(amount, offset) in cables {
        let (_, eff_amount, eff_offset) =
            scale_ladder_res_mod_pair(target_module, target_port, amount, offset);
        let scaled_amount = unit_kind.from_si(eff_amount);
        if let Some(off) = eff_offset {
            offset_sum += unit_kind.from_si(off);
        }
        let mut single = ModMapConfig::for_parameter(&definition, base, scaled_amount, None);
        if is_ladder_drive {
            single.curve = ModMapCurve::Linear;
            single.scale = scaled_amount;
        } else if is_amp_param && scaled_amount.abs() <= ABSOLUTE_AMOUNT_THRESHOLD {
            single.curve = ModMapCurve::Amplitude;
            single.scale = scaled_amount;
        }
        raw_specs.push((single.curve, single.scale, scaled_amount));
    }

    let outer_center = (base + offset_sum).clamp(lower, upper);
    let outer_curve = if outer_center > ZERO_OFFSET
        && raw_specs.iter().all(|(c, _, _)| *c == ModMapCurve::Octaves)
    {
        ModMapCurve::Octaves
    } else if offset_sum.abs() <= MOD_MAP_PARAM_EPS
        && raw_specs
            .iter()
            .all(|(c, _, _)| *c == ModMapCurve::Amplitude)
    {
        ModMapCurve::Amplitude
    } else {
        ModMapCurve::Linear
    };

    let deltas = raw_specs
        .into_iter()
        .map(|(curve, scale, scaled_amount)| {
            let delta_scale = match (outer_curve, curve) {
                (ModMapCurve::Linear, ModMapCurve::Amplitude) => outer_center * scale,
                (ModMapCurve::Linear, ModMapCurve::Octaves) => {
                    (upper - lower) * LINEAR_SPAN_FRACTION * scaled_amount
                }
                _ => scale,
            };
            ModMapConfig {
                center: ZERO_OFFSET,
                scale: delta_scale,
                lower: -ABSOLUTE_AMOUNT_THRESHOLD_WIDE,
                upper: ABSOLUTE_AMOUNT_THRESHOLD_WIDE,
                curve: ModMapCurve::Linear,
                cable_offset: ZERO_OFFSET,
            }
        })
        .collect();

    let outer = ModMapConfig {
        center: outer_center,
        scale: UNITY_OUTER_SCALE,
        lower,
        upper,
        curve: outer_curve,
        cable_offset: offset_sum,
    };
    Some((deltas, outer))
}

/// Returns true when `mod_map_node` is a relative attenuverter or intermediate zero-centered delta
/// stage (its `center` is a relative offset/delta, not the target parameter's base value).
#[must_use]
pub fn is_relative_attenuverter_mod_map(
    mod_map_node: &SerializedNode,
    target_module: &str,
    target_port: &str,
) -> bool {
    if mod_map_node
        .parameters
        .contains_key(PARAM_INTERNAL_DELTA_STAGE)
    {
        return true;
    }
    let canonical = super::resolve_canonical_module(target_module);
    if canonical == audio_engine::modules::names::MODULE_MIXER && target_port.starts_with("in") {
        return true;
    }
    if !is_native_relative_target(&canonical, target_port) {
        return false;
    }
    let lower = mod_map_node.parameters.get(PARAM_LOWER).copied();
    let upper = mod_map_node.parameters.get(PARAM_UPPER).copied();
    lower.is_some_and(|lo| (lo + ABSOLUTE_AMOUNT_THRESHOLD).abs() <= MOD_MAP_PARAM_EPS)
        && upper.is_some_and(|hi| (hi - ABSOLUTE_AMOUNT_THRESHOLD).abs() <= MOD_MAP_PARAM_EPS)
}

/// Returns the `(lower, upper)` output clamp bounds configured on `mod_map_node`.
#[must_use]
pub fn mod_map_bounds(mod_map_node: &SerializedNode) -> (f32, f32) {
    let lower = mod_map_node
        .parameters
        .get(PARAM_LOWER)
        .copied()
        .unwrap_or(f32::NEG_INFINITY);
    let upper = mod_map_node
        .parameters
        .get(PARAM_UPPER)
        .copied()
        .unwrap_or(f32::INFINITY);
    (lower.min(upper), lower.max(upper))
}

/// Returns the explicit additive cable offset for an absolute [`MODULE_MOD_MAP`] node feeding
/// `(target_module, target_port)`, reading [`PARAM_INTERNAL_CABLE_OFFSET`] directly so boundary
/// clamping at build time never corrupts or erases the offset (`R17-F03`).
#[must_use]
pub fn mod_map_cable_offset(
    mod_map_node: &SerializedNode,
    target_module: &str,
    target_port: &str,
    target_params: &HashMap<String, f32>,
) -> f32 {
    if let Some(&explicit) = mod_map_node.parameters.get(PARAM_INTERNAL_CABLE_OFFSET) {
        return explicit;
    }
    let Some(mm_center) = mod_map_node.parameters.get(PARAM_CENTER).copied() else {
        return ZERO_OFFSET;
    };
    let canonical = super::resolve_canonical_module(target_module);
    let (pad_param_alias, definition) = resolve_mod_target_definition(&canonical, target_port)
        .map_or((None, None), |(alias, def)| (alias, Some(def)));
    let target_base = definition
        .as_ref()
        .and_then(|def| {
            target_params
                .get(&def.name)
                .or_else(|| pad_param_alias.as_ref().and_then(|k| target_params.get(k)))
                .copied()
                .or(Some(def.default))
        })
        .or_else(|| target_params.get(target_port).copied());
    match target_base {
        Some(base) if (mm_center - base).abs() > MOD_MAP_PARAM_EPS => mm_center - base,
        _ => ZERO_OFFSET,
    }
}

/// Inserts a [`MODULE_MOD_MAP`] node configured by `config` and returns its id.
pub fn insert_mod_map(nodes: &mut HashMap<NodeId, SerializedNode>, config: ModMapConfig) -> NodeId {
    let node_id = generate_node_id();
    nodes.insert(
        node_id,
        SerializedNode {
            module_type: MODULE_MOD_MAP.to_string(),
            parameters: config.to_parameters(),
        },
    );
    node_id
}

/// Inserts an intermediate zero-centered delta [`MODULE_MOD_MAP`] node for multi-cable summing.
pub fn insert_delta_mod_map(
    nodes: &mut HashMap<NodeId, SerializedNode>,
    config: ModMapConfig,
) -> NodeId {
    let node_id = generate_node_id();
    let mut parameters = config.to_parameters();
    parameters.insert(
        PARAM_INTERNAL_DELTA_STAGE.to_string(),
        DELTA_STAGE_MARKER_VALUE,
    );
    nodes.insert(
        node_id,
        SerializedNode {
            module_type: MODULE_MOD_MAP.to_string(),
            parameters,
        },
    );
    node_id
}

#[cfg(test)]
mod tests {
    use audio_engine::modules::names::{
        MODULE_AMPLIFIER, MODULE_BITCRUSHER, MODULE_RING_MODULATOR,
    };

    use super::*;

    const BITS_PORT: &str = "bits";
    const FREQUENCY_PORT: &str = "frequency";
    const GAIN_PORT: &str = "gain";
    const TOLERANCE: f32 = 1e-4;

    #[test]
    fn native_relative_targets_keep_direct_cable() {
        let params = HashMap::new();
        assert_eq!(
            plan_mod_map(MODULE_LADDER_FILTER, PARAM_CUTOFF, &params, 1.0, None),
            None
        );
        assert_eq!(
            plan_mod_map(MODULE_SYNTH, PARAM_CUTOFF, &params, 1.0, None),
            None
        );
        assert_eq!(
            plan_mod_map(MODULE_POLY_SYNTH, PARAM_CUTOFF, &params, 1.0, None),
            None
        );
        assert_eq!(
            plan_mod_map(MODULE_FORMANT, PARAM_VOWEL, &params, 1.0, None),
            None
        );
        assert_eq!(
            plan_mod_map(MODULE_FORMANT, PARAM_RESONANCE, &params, 1.0, None),
            None
        );
    }

    #[test]
    fn bitcrusher_bits_modulate_linearly_around_user_value() {
        const USER_BITS: f32 = 6.0;
        const AMOUNT: f32 = 0.5;
        let params = HashMap::from([(BITS_PORT.to_string(), USER_BITS)]);
        let config = plan_mod_map(MODULE_BITCRUSHER, BITS_PORT, &params, AMOUNT, None)
            .expect("Bitcrusher.bits needs a ModMap");
        let definition = create_audio_module(MODULE_BITCRUSHER)
            .parameters()
            .into_iter()
            .find(|def| def.name == BITS_PORT)
            .expect("bits parameter definition");
        assert_eq!(config.curve, ModMapCurve::Linear);
        assert!((config.center - USER_BITS).abs() < TOLERANCE);
        let expected_scale = (definition.max - definition.min) * LINEAR_SPAN_FRACTION * AMOUNT;
        assert!((config.scale - expected_scale).abs() < TOLERANCE);
        assert!((config.lower - definition.min).abs() < TOLERANCE);
        assert!((config.upper - definition.max).abs() < TOLERANCE);
    }

    #[test]
    fn frequency_parameters_use_octave_curve_and_default_base() {
        let config = plan_mod_map(
            MODULE_RING_MODULATOR,
            FREQUENCY_PORT,
            &HashMap::new(),
            -1.0,
            None,
        )
        .expect("RingModulator.frequency needs a ModMap");
        let definition = create_audio_module(MODULE_RING_MODULATOR)
            .parameters()
            .into_iter()
            .find(|def| def.name == FREQUENCY_PORT)
            .expect("frequency parameter definition");
        assert_eq!(config.curve, ModMapCurve::Octaves);
        assert!((config.center - definition.default).abs() < TOLERANCE);
        assert!(
            (config.scale + MOD_OCTAVES_PER_UNIT).abs() < TOLERANCE,
            "sign must attenuvert"
        );
    }

    #[test]
    fn amplifier_and_synth_gain_use_multiplicative_amplitude_curve() {
        const HALF_GAIN: f32 = 0.5;
        const HALF_DEPTH: f32 = 0.5;
        let params = HashMap::from([(GAIN_PORT.to_string(), HALF_GAIN)]);
        for module in [MODULE_AMPLIFIER, MODULE_SYNTH, MODULE_POLY_SYNTH] {
            let config = plan_mod_map(module, GAIN_PORT, &params, HALF_DEPTH, None)
                .expect("gain port needs a ModMap");
            assert_eq!(config.curve, ModMapCurve::Amplitude);
            assert!((config.center - HALF_GAIN).abs() < TOLERANCE);
            assert!((config.scale - HALF_DEPTH).abs() < TOLERANCE);
            assert_eq!(config.curve.apply(0.0, config.scale, 1.0), 0.0);
        }
    }

    #[test]
    fn ports_without_parameter_definition_stay_direct() {
        const AUDIO_INPUT_PORT: &str = "input";
        assert_eq!(
            plan_mod_map(
                MODULE_BITCRUSHER,
                AUDIO_INPUT_PORT,
                &HashMap::new(),
                1.0,
                None
            ),
            None
        );
    }

    #[test]
    fn wid_shorthand_resolves_to_width_mod_map_on_spatial_modules() {
        const BASE_WIDTH: f32 = 1.0;
        const MOD_DEPTH: f32 = 0.95;
        let params = HashMap::from([("width".to_string(), BASE_WIDTH)]);
        for module in ["Reverb", "StereoImager", "MidSide"] {
            assert_eq!(
                normalize_modulation_target_param(module, "wid").as_ref(),
                "width"
            );
            let cfg = plan_mod_map(module, "wid", &params, MOD_DEPTH, None)
                .expect("spatial module wid port must resolve to width ModMap");
            assert!((cfg.center - BASE_WIDTH).abs() < TOLERANCE);
            assert!(cfg.scale > 0.0);
        }
    }

    #[test]
    fn polysynth_drive_and_drv_preserve_drive_port_for_companion_filter() {
        assert_eq!(
            normalize_modulation_target_param(MODULE_POLY_SYNTH, "drive").as_ref(),
            PARAM_DRIVE
        );
        assert_eq!(
            normalize_modulation_target_param(MODULE_POLY_SYNTH, "drv").as_ref(),
            PARAM_DRIVE
        );
        assert_eq!(
            normalize_modulation_target_param(MODULE_POLY_SYNTH, "timbre").as_ref(),
            "timbre"
        );
    }

    #[test]
    fn vst3_and_clap_preserve_plugin_param_targets_for_modulation() {
        for module in [
            crate::types::constants::MODULE_VST3,
            crate::types::constants::MODULE_CLAP,
        ] {
            assert_eq!(
                normalize_modulation_target_param(module, "p12").as_ref(),
                "p12"
            );
            assert_eq!(
                normalize_modulation_target_param(module, "gain").as_ref(),
                crate::types::constants::PARAM_GAIN
            );
            assert_eq!(
                normalize_modulation_target_param(module, "vol").as_ref(),
                crate::types::constants::PARAM_GAIN
            );
            assert_eq!(
                normalize_modulation_target_param(module, "cut").as_ref(),
                PARAM_CUTOFF
            );
            assert_eq!(
                normalize_modulation_target_param(module, "res").as_ref(),
                PARAM_RESONANCE
            );
        }
    }
}
