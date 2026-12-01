//! End-to-end `Tona` -> engine parameter hookup for every registered module.
//!
//! For every registered module and every declared `#[parameter]` / control port, a non-default
//! in-range value is authored in `Tona` with the unit the engine declares (`.ms`, `.s`,
//! `.hz`, `.db`, `.st`), compiled, translated to the engine's serialized graph exactly like
//! `AudioRuntime::load_graph` does, applied to a fresh node and read back with `get_parameter`.
//! Both the named form (`param: value`) and the positional form (SPEC §8.2) are checked.
//! Every failure is collected so one run reports the full list.

use audio_engine::graph::{DataValue, GraphNode, LeadingArgument, ParameterDefinition};
use tonalang::{
    audio_engine_bridge::{
        compile_to_serialized_graph, create_audio_module, is_control_or_utility_module,
        module_registry, normalize_parameter_value, resolve_parameter_name,
    },
    compile,
    types::constants::SEVERITY_ERROR,
};

/// Track name every probe script binds.
const TRACK: &str = "t";
/// Source that hosts effect devices in chain form.
const DEVICE_HOST: &str = "Saw()";
/// Track a modulator probe is cabled into, so the otherwise unused modulator is kept.
const MODULATION_TARGET: &str = "host";
/// Relative tolerance when comparing the authored value with the engine value.
const RELATIVE_TOLERANCE: f32 = 1e-3;
/// Absolute tolerance floor for values near zero.
const ABSOLUTE_TOLERANCE: f32 = 1e-4;
/// Probe position inside the declared range, away from typical defaults.
const PROBE_FRACTION: f32 = 0.37;
/// Fallback probe position when the first one lands next to the default.
const ALTERNATE_PROBE_FRACTION: f32 = 0.71;
/// Minimum distance from the default, as a fraction of the range.
const MIN_DEFAULT_DISTANCE: f32 = 0.05;
/// Decimal places kept in authored literals so they round-trip exactly.
const LITERAL_SCALE: f32 = 1000.0;

/// Engine-value error when the compiled graph holds no authored node.
const NODE_NOT_FOUND: &str = "authored node not found";
/// Tona string literal authored when probing string-typed parameters (e.g. `Tuning.scl_data`).
const STRING_PARAM_PROBE_LITERAL: &str = "\"! probe\\nprobe\\n1\\n2/1\\n\"";
/// Expected runtime string value after compiling and applying [`STRING_PARAM_PROBE_LITERAL`].
const STRING_PARAM_PROBE_EXPECTED: &str = "! probe\nprobe\n1\n2/1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArgumentForm {
    Named,
    Positional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// `t = Module(args)`.
    Constructor,
    /// `t = Module(args)` cabled into another track's cutoff (`t -> host.cutoff`).
    Modulator,
    /// `t = Saw().module(args)`.
    Device,
}

/// `Tona` unit suffix for an engine parameter unit; the evaluator converts the literal to
/// SI and the bridge must convert it back to the unit the engine declares.
fn unit_suffix(engine_unit: &str) -> &'static str {
    match engine_unit.trim() {
        "ms" => "ms",
        "s" => "s",
        "Hz" => "hz",
        "dB" => "db",
        "st" => "semitones",
        _ => "",
    }
}

fn symbolic_tag_probe(module: &str, param: &str) -> Option<(&'static str, f32)> {
    match (module, param) {
        ("Sampler", "rr_mode") => Some(("#random", 1.0)),
        ("VideoOut", "palette" | "target_scene") => Some(("#neon_tunnel", 3.0)),
        ("VideoOut", "transition_mode") => Some(("#portal", 1.0)),
        ("VideoOut", "spectrum_mode") => Some(("#horizon_bars", 2.0)),
        ("VideoOut", "scope_mode") => Some(("#split_hud", 2.0)),
        ("VideoOut", "color_theme") => Some((
            "#ultraviolet",
            tonalang::visual_vocabulary::VisualTheme::from_tag("ultraviolet")
                .expect("ultraviolet theme")
                .id() as f32,
        )),
        ("VideoOut", "mirror_mode") => Some(("#horizontal", 1.0)),
        _ => None,
    }
}

fn authored_param_name<'a>(module: &str, engine_param: &'a str) -> &'a str {
    match (module, engine_param) {
        ("VideoOut", "palette") => "scene",
        ("PitchLock", "formant_shift") => "formant",
        ("PitchLock", "pitch_shift") => "transpose",
        (_, "resonance") => "res",
        (_, "volume") => "gain",
        (_, "length") => "dur",
        _ => engine_param,
    }
}

fn probe_value(def: &ParameterDefinition) -> Option<f32> {
    let span = def.max - def.min;
    if !(span.is_finite() && span > 0.0) {
        return None;
    }
    if def.is_integer || def.enum_labels.is_some() {
        let up = def.default.round() + 1.0;
        let candidate = if up <= def.max {
            up
        } else {
            def.default.round() - 1.0
        };
        return (candidate >= def.min).then_some(candidate);
    }
    let first = def.min + PROBE_FRACTION * span;
    let candidate = if (first - def.default).abs() > span * MIN_DEFAULT_DISTANCE {
        first
    } else {
        def.min + ALTERNATE_PROBE_FRACTION * span
    };
    Some((candidate * LITERAL_SCALE).round() / LITERAL_SCALE)
}

fn placement_for(module: &str) -> Placement {
    if module_registry().is_generator(module) || is_control_or_utility_module(module) {
        Placement::Constructor
    } else {
        Placement::Device
    }
}

fn callee_for(module: &str, placement: Placement) -> String {
    match placement {
        Placement::Constructor | Placement::Modulator => match module {
            "DrumMachine" => "Drum".to_string(),
            "Sampler" => "Sample".to_string(),
            "Oscillator" => "Osc".to_string(),
            "CvGate" => "HardwareCv".to_string(),
            other => other.to_string(),
        },
        Placement::Device => module_registry()
            .get_registered_modules()
            .iter()
            .find(|d| d.name == module)
            .map(audio_engine::modules::registry::ModuleDescriptor::snake_case_name)
            .expect("registered module"),
    }
}

fn script_for(placement: Placement, callee: &str, args: &str) -> String {
    match placement {
        Placement::Constructor => format!("{TRACK} = {callee}({args})\n"),
        Placement::Modulator => format!(
            "{TRACK} = {callee}({args})\n{MODULATION_TARGET} = {DEVICE_HOST}\n{TRACK} -> {MODULATION_TARGET}.cutoff\n"
        ),
        Placement::Device => format!("{TRACK} = {DEVICE_HOST}.{callee}({args})\n"),
    }
}

/// Graph name of the node the probe authored: the track itself, the first device wired from
/// it, or the modulator cabled into the modulation target.
fn authored_node_name(graph: &tonalang::types::CompiledGraph, module: &str) -> Option<String> {
    let is_module = |id: &String| graph.nodes.get(id).is_some_and(|n| n.module_type == module);
    if is_module(&TRACK.to_string()) {
        return Some(TRACK.to_string());
    }
    let device = graph
        .connections
        .iter()
        .filter(|c| c.source_id == TRACK && !c.is_modulation)
        .map(|c| c.target_id.clone())
        .find(is_module);
    device.or_else(|| {
        graph
            .connections
            .iter()
            .filter(|c| c.target_id == MODULATION_TARGET && c.is_modulation)
            .map(|c| c.source_id.clone())
            .find(is_module)
    })
}

/// Compiles `script`, translates it like the runtime and returns the engine-side value of
/// `param` on the authored `module` node.
fn engine_value(script: &str, module: &str, param: &str) -> Result<f32, String> {
    let result = compile(script);
    let errors: Vec<String> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity.as_str() == SEVERITY_ERROR)
        .map(|d| d.message.to_string())
        .collect();
    if !errors.is_empty() {
        return Err(format!("compile errors: {errors:?}"));
    }
    let graph = result.graph.ok_or("no graph")?;
    let name = authored_node_name(&graph, module).ok_or(NODE_NOT_FOUND)?;
    let (serialized, name_to_id) = compile_to_serialized_graph(&graph);
    let s_node = name_to_id
        .get(&name)
        .and_then(|id| serialized.nodes.get(id))
        .ok_or("authored node missing from the serialized graph")?;
    let mut node = create_audio_module(module);
    for (name, value) in &s_node.parameters {
        let resolved = resolve_parameter_name(module, name);
        let normalized = normalize_parameter_value(module, &resolved, f64::from(*value)) as f32;
        node.set_parameter(&resolved, DataValue::Control(normalized));
    }
    read_back(node.as_ref(), param)
}

/// Compiles `script`, forwards string parameters like `AudioRuntime::forward_node_string_parameters`
/// and returns the engine-side string value of `param` on the authored `module` node.
fn engine_string_value(script: &str, module: &str, param: &str) -> Result<String, String> {
    let result = compile(script);
    let errors: Vec<String> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity.as_str() == SEVERITY_ERROR)
        .map(|d| d.message.to_string())
        .collect();
    if !errors.is_empty() {
        return Err(format!("compile errors: {errors:?}"));
    }
    let graph = result.graph.ok_or("no graph")?;
    let name = authored_node_name(&graph, module).ok_or(NODE_NOT_FOUND)?;
    let node_cfg = graph
        .nodes
        .get(&name)
        .ok_or("authored node missing from the compiled graph")?;
    let mut node = create_audio_module(module);
    for (param_key, param_val) in &node_cfg.params {
        if let Some(str_val) = param_val.as_str() {
            let resolved = resolve_parameter_name(module, param_key);
            node.set_string_parameter(&resolved, str_val);
        }
    }
    node.get_string_parameter(param)
        .ok_or_else(|| "get_string_parameter returned None".to_string())
}

fn check_string_parameter(
    module: &str,
    placement: Placement,
    callee: &str,
    def: &ParameterDefinition,
    form: ArgumentForm,
) -> Option<String> {
    let param_name = authored_param_name(module, &def.name);
    let args = match form {
        ArgumentForm::Named => format!("{param_name}: {STRING_PARAM_PROBE_LITERAL}"),
        ArgumentForm::Positional => STRING_PARAM_PROBE_LITERAL.to_string(),
    };
    let mut script = script_for(placement, callee, &args);
    let mut outcome = engine_string_value(&script, module, &def.name);
    if placement == Placement::Constructor && outcome == Err(NODE_NOT_FOUND.to_string()) {
        script = script_for(Placement::Modulator, callee, &args);
        outcome = engine_string_value(&script, module, &def.name);
    }
    let detail = match outcome {
        Ok(got) if got == STRING_PARAM_PROBE_EXPECTED => return None,
        Ok(got) => format!("expected {STRING_PARAM_PROBE_EXPECTED:?}, engine has {got:?}"),
        Err(err) => err,
    };
    Some(format!(
        "{}.{} [{form:?}]: {detail}  | {}",
        module,
        def.name,
        script.trim()
    ))
}

fn read_back(node: &dyn GraphNode, param: &str) -> Result<f32, String> {
    match node.get_parameter(param) {
        Some(DataValue::Control(v)) => Ok(v),
        Some(other) => Err(format!("non-control value {other:?}")),
        None => Err("get_parameter returned None".to_string()),
    }
}

fn matches_authored(got: f32, authored: f32) -> bool {
    (got - authored).abs() <= ABSOLUTE_TOLERANCE.max(authored.abs() * RELATIVE_TOLERANCE)
}

struct Probe<'a> {
    module: &'a str,
    placement: Placement,
    callee: &'a str,
    def: &'a ParameterDefinition,
    value: f32,
}

impl Probe<'_> {
    fn check(&self, form: ArgumentForm) -> Option<String> {
        let (literal, expected) = if let Some((tag_lit, expected_val)) =
            symbolic_tag_probe(self.module, &self.def.name)
        {
            (tag_lit.to_string(), expected_val)
        } else if self.module == "PolySynth" && self.def.name == "glide" {
            const POLY_SYNTH_GLIDE_TAU_RATIO: f32 = 0.25 * 44_100.0 / 2_000.0;
            let si_seconds = self.value / POLY_SYNTH_GLIDE_TAU_RATIO;
            (format!("{si_seconds:.6}s"), self.value)
        } else if self.module == "LadderFilter" && self.def.name == "resonance" {
            if self.value <= 4.0 {
                (format!("{:.6}", self.value / 4.0), self.value)
            } else {
                (format!("{}", self.value), self.value)
            }
        } else if self.module == "DrumMachine" && self.def.name == "decay" {
            let ms = self.value.clamp(0.0, 1.0) * 2000.0;
            (format!("{ms:.3}ms"), self.value.clamp(0.0, 1.0))
        } else if self.module == "DrumMachine" && self.def.name == "pitch" {
            ("0.37".to_string(), 0.37)
        } else {
            (
                format!("{}{}", self.value, unit_suffix(&self.def.unit)),
                self.value,
            )
        };
        let param_name = authored_param_name(self.module, &self.def.name);
        let args = match form {
            ArgumentForm::Named if self.callee == "Sample" => {
                format!("\"breaks/think.wav\", {param_name}: {literal}")
            }
            ArgumentForm::Named => format!("{param_name}: {literal}"),
            ArgumentForm::Positional => literal,
        };
        let mut script = script_for(self.placement, self.callee, &args);
        let mut outcome = engine_value(&script, self.module, &self.def.name);
        if self.placement == Placement::Constructor && outcome == Err(NODE_NOT_FOUND.to_string()) {
            // A modulator nothing listens to is pruned; cable it into a track instead.
            script = script_for(Placement::Modulator, self.callee, &args);
            outcome = engine_value(&script, self.module, &self.def.name);
        }
        let detail = match outcome {
            Ok(got) if matches_authored(got, expected) => return None,
            Ok(got) => format!("expected {expected}, engine has {got}"),
            Err(e) => e,
        };
        Some(format!(
            "{}.{} [{form:?}]: {detail}  | {}",
            self.module,
            self.def.name,
            script.trim()
        ))
    }
}

#[test]
fn every_module_parameter_reaches_the_engine_from_tona() {
    let registry = module_registry();
    let mut failures = Vec::new();
    let mut checked = 0usize;
    for descriptor in registry.get_registered_modules() {
        let module = descriptor.name;
        let placement = placement_for(module);
        let callee = callee_for(module, placement);
        let positional = registry.get_call_positional_parameters(module, &callee);
        // A leading variant, source or member list (`Drum(#kick)`, `Clap("x.clap")`,
        // `Layer(a, b)`) occupies the first positional slot.
        let takes_positional_parameter =
            registry.get_leading_argument(module) == LeadingArgument::None;
        for def in &create_audio_module(module).parameters() {
            if def.is_string() {
                checked += 1;
                failures.extend(check_string_parameter(
                    module,
                    placement,
                    &callee,
                    def,
                    ArgumentForm::Named,
                ));
                if takes_positional_parameter && positional.first() == Some(&def.name) {
                    failures.extend(check_string_parameter(
                        module,
                        placement,
                        &callee,
                        def,
                        ArgumentForm::Positional,
                    ));
                }
                continue;
            }
            let Some(value) = probe_value(def) else {
                continue;
            };
            checked += 1;
            let probe = Probe {
                module,
                placement,
                callee: &callee,
                def,
                value,
            };
            failures.extend(probe.check(ArgumentForm::Named));
            if takes_positional_parameter && positional.first() == Some(&def.name) {
                failures.extend(probe.check(ArgumentForm::Positional));
            }
        }
    }
    assert!(checked > 0, "no parameters were probed");
    assert!(
        failures.is_empty(),
        "{} of {checked} parameter hookups failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
