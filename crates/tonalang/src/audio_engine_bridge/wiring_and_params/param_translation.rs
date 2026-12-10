//! Node parameter translation (`Tona` SI / `#tag` values -> `audio_engine` parameters).

use super::{
    ENV_MOD_SCALING, HashMap, LfoShape, MODE_OVERDRIVE, MODULE_LFO, MODULE_MASTER_BUS,
    MODULE_OSCILLATOR, MODULE_POLY_SYNTH, MODULE_REVERB, MODULE_SYNTH, PARAM_BRIGHTNESS, PARAM_CUT,
    PARAM_CUTOFF, PARAM_DAMP, PARAM_DAMPING, PARAM_DECAY, PARAM_ENV_MOD, PARAM_FREQ,
    PARAM_FREQUENCY, PARAM_GAIN, PARAM_MODE, PARAM_OSC, PARAM_OSC1, PARAM_OSC1_WAVEFORM,
    PARAM_OSC2, PARAM_OSC2_WAVEFORM, PARAM_OSC3, PARAM_OSC3_WAVEFORM, PARAM_PITCH, PARAM_RES,
    PARAM_RESONANCE, PARAM_ROOM, PARAM_SHAPE, PARAM_TONE, PARAM_TYPE, PARAM_VOL, PARAM_VOLUME,
    PARAM_WAVE, PARAM_WAVEFORM, PolySynthPatch, String, ToString, Vec, module_registry,
    resolve_video_out_tag_value,
};
use crate::types::constants::{MODULE_FM, PARAM_FILTER_TYPE};

/// Fm engine parameter carrying the modulation index (`index` / `mod_index` / `depth` aliases).
const FM_INDEX_PARAM: &str = "fm_depth";
/// Fm modulator operator levels; operator 2 is the modulator of the default 2-op stack.
const FM_MODULATOR_LEVEL_PARAMS: [&str; 3] = ["op2_level", "op3_level", "op4_level"];
/// Operator-2 level used when a patch only sets the index: the engine default (0) would leave
/// the modulator silent so the index had no audible effect.
const FM_INDEX_MODULATOR_LEVEL: f32 = 1.0;

const MODULE_LADDER_FILTER_NAME: &str = "LadderFilter";
const LADDER_NORMALIZED_RES_MAX: f32 = 1.0;
const LADDER_RES_SELF_OSC_SCALE: f32 = 4.0;
/// Maps SI portamento time $T$ (seconds) to `PolySynth`'s internal `glide` multiplier so
/// $\tau = \text{glide} \cdot (2000 / 44100) = 0.25 \cdot T$ (matching `SynthNode` `GLIDE_TIME_SCALE = 0.25`).
const POLY_SYNTH_GLIDE_TAU_RATIO: f32 = 0.25 * 44_100.0 / 2_000.0;

const VOICE_MODE_POLY: f32 = 0.0;
const VOICE_MODE_MONO: f32 = 1.0;
const VOICE_MODE_LEGATO: f32 = 2.0;
const MONO_VOICE_COUNT: f32 = 1.0;
const LEGATO_OFF: f32 = 0.0;
const LEGATO_ON: f32 = 1.0;

/// Translates `Tona` node parameters into audio engine parameter maps.
#[must_use]
pub fn translate_node_parameters(
    config: &crate::types::AudioNodeConfig,
    canonical_module: &str,
) -> HashMap<String, f32> {
    let mut parameters = HashMap::new();
    let mut sorted_params: Vec<_> = config.params.iter().collect();
    sorted_params.sort_by(|a, b| a.0.cmp(b.0));
    let registry = module_registry();
    let module_parameters = registry.get_valid_parameters(canonical_module);
    let formant_has_explicit_mix = canonical_module == audio_engine::modules::names::MODULE_FORMANT
        && (config.params.contains_key("mix") || config.params.contains_key("wet"));
    for (param_name, param_val) in sorted_params {
        if formant_has_explicit_mix
            && matches!(
                param_name.as_str(),
                PARAM_RES | PARAM_RESONANCE | "emphasis"
            )
        {
            if let Some(num) = param_val.as_f64() {
                let q_factor = 4.0 + 14.0 * (num as f32).clamp(0.0, 1.0);
                parameters.insert("q_factor".to_string(), q_factor);
            }
            continue;
        }
        let registry_resolved = registry.resolve_parameter_name(canonical_module, param_name);
        let owned_by_module = module_parameters
            .iter()
            .any(|parameter| parameter == param_name);
        let (p_key, is_alias) = if registry_resolved != param_name.as_str() {
            (registry_resolved.as_str(), true)
        } else if owned_by_module {
            (param_name.as_str(), false)
        } else {
            resolve_cross_module_alias(canonical_module, param_name.as_str(), &module_parameters)
        };
        if is_alias
            && config.params.contains_key(p_key)
            && !(formant_has_explicit_mix && p_key == PARAM_RESONANCE)
        {
            continue;
        }
        if let Some(num) = param_val.as_f64() {
            let scaled_raw = if canonical_module == "Waveguide" && param_name == PARAM_DECAY {
                scale_waveguide_decay_to_feedback(num)
            } else if canonical_module == "ModalSynth"
                && matches!(param_name.as_str(), PARAM_DECAY | "release")
            {
                super::super::instrument_params::scale_modal_decay_to_damping(num)
            } else if canonical_module == "Waveguide" && param_name == PARAM_BRIGHTNESS && num > 1.0
            {
                (num / 12_000.0).clamp(0.0, 1.0)
            } else {
                num
            };
            let val = scale_scalar_engine_parameter(canonical_module, p_key, scaled_raw);
            let is_plugin_mod = canonical_module == crate::types::constants::MODULE_VST3
                || canonical_module == crate::types::constants::MODULE_CLAP;
            let plugin_param_id = super::super::parse_plugin_param_id(p_key).or_else(|| {
                if is_plugin_mod {
                    audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(
                        p_key,
                    )
                } else {
                    None
                }
            });
            if let Some(id_num) = plugin_param_id {
                parameters.insert("param_mod_id".to_string(), id_num as f32);
                parameters.insert(alloc::format!("p{id_num}"), val);
            }
            parameters.insert(p_key.to_string(), val);
        } else if let Some(b) = param_val.as_bool() {
            parameters.insert(p_key.to_string(), if b { 1.0 } else { 0.0 });
        } else if let Some(s) = param_val.as_str() {
            apply_string_parameter(&mut parameters, p_key, param_name, s, canonical_module);
        }
    }
    if canonical_module == MODULE_FM {
        enable_fm_index_modulator(&mut parameters);
        enable_fm_envelope_aliases(&mut parameters);
    } else if canonical_module == MODULE_POLY_SYNTH {
        enable_poly_synth_detune_stack(&mut parameters);
    } else if canonical_module == crate::types::constants::MODULE_WAVETABLE {
        enable_wavetable_adsr_gate(&mut parameters);
    }
    parameters
}

#[must_use]
pub fn scale_waveguide_decay_to_feedback(decay: f64) -> f64 {
    let d = decay.max(0.0);
    if d <= 1.0 {
        0.50 + 0.47 * d
    } else {
        (0.97 + 0.028 * (1.0 - libm::exp(-0.5 * (d - 1.0)))).clamp(0.50, 0.998)
    }
}

fn resolve_cross_module_alias<'a>(
    canonical_module: &str,
    param_name: &'a str,
    module_parameters: &[String],
) -> (&'a str, bool) {
    if let Some(target) = super::super::instrument_params::resolve_granular_or_modal_alias(
        canonical_module,
        param_name,
    ) {
        return (target, true);
    }
    match param_name {
        "thresh" if canonical_module == audio_engine::modules::names::MODULE_DE_ESSER => {
            ("threshold", true)
        }
        PARAM_RES => (PARAM_RESONANCE, true),
        "position" if canonical_module == crate::types::constants::MODULE_WAVETABLE => {
            ("morph", true)
        }
        "harmonics" | "partials" if canonical_module == "Additive" => ("partials_count", true),
        "odd_even" if canonical_module == "Additive" => ("even_odd", true),
        "morph" if canonical_module == "PhaseDistortion" => ("dcw", true),
        PARAM_SHAPE | PARAM_WAVE if canonical_module == "PhaseDistortion" => (PARAM_WAVEFORM, true),
        PARAM_FREQ | PARAM_FREQUENCY if canonical_module == "Subharmonic" => ("freq1", true),
        PARAM_DECAY | "fb" if canonical_module == "Waveguide" => ("feedback", true),
        "feedback_tension" if canonical_module == "Waveguide" => ("tension", true),
        PARAM_BRIGHTNESS if canonical_module == "Waveguide" => (PARAM_TONE, true),
        PARAM_ROOM | "room_size"
            if canonical_module == MODULE_REVERB || canonical_module == "Spring" =>
        {
            (PARAM_DECAY, true)
        }
        PARAM_DAMP
            if canonical_module == MODULE_REVERB
                || canonical_module == "Spring"
                || canonical_module == "Delay"
                || canonical_module == "PingPongDelay"
                || canonical_module == "ModalSynth"
                || canonical_module == "Waveguide" =>
        {
            (PARAM_DAMPING, true)
        }
        PARAM_VOL | PARAM_VOLUME | "level" => (PARAM_GAIN, true),
        "cutoff" if canonical_module == "Vinyl" => ("rolloff", true),
        "filter_env" => (crate::types::constants::PARAM_FILTER_ENV_AMOUNT, true),
        "round_robin" => (crate::types::constants::PARAM_RR_MODE, true),
        "octave" | "oct" => (crate::types::constants::PARAM_SUB_OCTAVE, true),
        "osc1_type" => (PARAM_OSC1_WAVEFORM, true),
        "osc2_type" => (PARAM_OSC2_WAVEFORM, true),
        "osc3_type" => (PARAM_OSC3_WAVEFORM, true),
        "algorithm" if canonical_module == MODULE_FM => ("algo", true),
        "spread" if canonical_module == MODULE_FM => ("stereo_spread", true),
        "dur"
            if crate::evaluator::routing_graph::module_aliases_dur_to_length(canonical_module) =>
        {
            ("length", true)
        }
        "mat" if canonical_module == "ModalSynth" => ("material", true),
        "pw" | "pulse_width" | "width" | "pwm" if canonical_module == MODULE_POLY_SYNTH => {
            ("timbre", true)
        }
        "pw" | "pulse_width" | "width" if canonical_module == MODULE_SYNTH => ("pwm", true),
        "pulse_width" | "width" | "pwm" if canonical_module == MODULE_OSCILLATOR => ("pw", true),
        "wid" if module_parameters.iter().any(|p| p == "width") => ("width", true),
        "stereo" if canonical_module == "StereoImager" => ("width", true),
        PARAM_MODE | PARAM_TYPE
            if canonical_module == audio_engine::modules::names::MODULE_SATURATION =>
        {
            ("model", true)
        }
        "chord_type" | PARAM_TYPE
            if canonical_module == audio_engine::modules::names::MODULE_CHORDIFIER =>
        {
            ("scheme", true)
        }
        "cross_mod" if canonical_module == MODULE_POLY_SYNTH => ("fm_amount", true),
        "crossfader_curve" | PARAM_TYPE if canonical_module == "DjMixer" => ("curve", true),
        PARAM_TYPE
            if canonical_module == MODULE_REVERB
                || canonical_module == "Chorus"
                || canonical_module == "HiHatSynth"
                || canonical_module == "Delay"
                || canonical_module == audio_engine::modules::names::MODULE_MULTIBAND_COMP
                || canonical_module == audio_engine::modules::names::MODULE_CV_OUT
                || canonical_module == crate::types::constants::MODULE_DISTORTION =>
        {
            (PARAM_MODE, true)
        }
        other => (other, false),
    }
}

/// Normalizes `Tona` `drive` values onto `LadderFilter`'s `[1.0 ..= 10.0]` domain.
///
/// Uses a $C^0$-continuous strictly increasing piecewise-linear curve: `[0.0 ..= 1.0]` maps to
/// `[1.0 ..= 2.0]` (`1.0 + d`), `(1.0 .. 2.5)` bridges smoothly to `2.5` (`2.0 + (d - 1.0) / 3.0`),
/// and `[2.5 ..= 10.0]` passes through `1:1`.
#[must_use]
pub fn scale_ladder_filter_drive(drive: f64) -> f64 {
    const ZERO_DRIVE: f64 = 0.0;
    const MAX_NORMALIZED_DRIVE: f64 = 1.0;
    const HIGH_PASS_THROUGH_DRIVE: f64 = 2.5;
    const UNITY_LADDER_DRIVE: f64 = 1.0;
    const MAX_NORMALIZED_LADDER_DRIVE: f64 = 2.0;
    const KNEE_INV_SLOPE: f64 = 3.0;
    if drive <= ZERO_DRIVE {
        UNITY_LADDER_DRIVE
    } else if drive <= MAX_NORMALIZED_DRIVE {
        UNITY_LADDER_DRIVE + drive
    } else if drive < HIGH_PASS_THROUGH_DRIVE {
        MAX_NORMALIZED_LADDER_DRIVE + (drive - MAX_NORMALIZED_DRIVE) / KNEE_INV_SLOPE
    } else {
        drive
    }
}

/// Maps `Tona` `drive` (`[0.0 ..= 10.0]`) onto `PolySynth` `timbre` (`[0.0 ..= 1.0]`).
///
/// Uses a $C^0$-continuous strictly increasing curve (`0.70 * d` on `[0.0 ..= 1.0]`, hitting
/// `0.875` at `d = 2.5` and `1.0` at `d = 10.0`).
#[must_use]
pub fn scale_polysynth_drive_to_timbre(drive: f64) -> f64 {
    const ZERO_DRIVE: f64 = 0.0;
    const NORM_DRIVE_KNEE: f64 = 1.0;
    const MID_DRIVE_KNEE: f64 = 2.5;
    const NORM_TIMBRE_AT_UNITY: f64 = 0.70;
    const MID_TIMBRE_AT_25: f64 = 0.875;
    const MID_SPAN_DRIVE: f64 = 1.5;
    const MID_SPAN_TIMBRE: f64 = 0.175;
    const HIGH_SPAN_DRIVE: f64 = 7.5;
    const HIGH_SPAN_TIMBRE: f64 = 0.125;
    const MAX_TIMBRE: f64 = 1.0;
    if drive <= ZERO_DRIVE {
        ZERO_DRIVE
    } else if drive <= NORM_DRIVE_KNEE {
        NORM_TIMBRE_AT_UNITY * drive
    } else if drive <= MID_DRIVE_KNEE {
        NORM_TIMBRE_AT_UNITY + (drive - NORM_DRIVE_KNEE) * (MID_SPAN_TIMBRE / MID_SPAN_DRIVE)
    } else {
        (MID_TIMBRE_AT_25 + (drive - MID_DRIVE_KNEE) * (HIGH_SPAN_TIMBRE / HIGH_SPAN_DRIVE))
            .clamp(ZERO_DRIVE, MAX_TIMBRE)
    }
}

/// Scales a scalar parameter value from `Tona` SI units into native engine units.
///
/// Handles `env_mod` Hz scaling, `LadderFilter` normalized `0..1 -> 0..4` resonance and
/// `0..=1 -> 1..=2` drive, `PolySynth` SI-seconds `glide` conversion, and `ParamUnit::Milliseconds` conversion.
#[must_use]
pub fn scale_scalar_engine_parameter(canonical_module: &str, p_key: &str, value: f64) -> f32 {
    let effective_value = if canonical_module == MODULE_LADDER_FILTER_NAME
        && p_key == crate::evaluator::constants::PARAM_DRIVE
    {
        scale_ladder_filter_drive(value)
    } else {
        value
    };
    let mut val = effective_value as f32;
    if p_key == PARAM_ENV_MOD && val.abs() <= 1.0 && canonical_module == MODULE_SYNTH {
        val *= ENV_MOD_SCALING;
    }
    if canonical_module == MODULE_LADDER_FILTER_NAME
        && matches!(
            p_key,
            PARAM_RES | PARAM_RESONANCE | "filter_res" | "filter_resonance"
        )
        && val > 0.0
        && val <= LADDER_NORMALIZED_RES_MAX
    {
        val *= LADDER_RES_SELF_OSC_SCALE;
    }
    if canonical_module == MODULE_POLY_SYNTH && matches!(p_key, "glide" | "portamento") && val > 0.0
    {
        val *= POLY_SYNTH_GLIDE_TAU_RATIO;
    }
    if let Some(unit) = module_registry().get_parameter_unit_kind(canonical_module, p_key) {
        val = unit.from_si(val);
    }
    val
}

fn enable_fm_index_modulator(parameters: &mut HashMap<String, f32>) {
    const FM_ALGO_DUAL_PAIR: i32 = 3;
    const FM_ALGO_STACK_PLUS_SUB: i32 = 4;
    const FM_ALGO_PAIR_PLUS_TWO: i32 = 5;
    const FM_ALGO_ADDITIVE: i32 = 6;
    const FM_ALGO_FANOUT: i32 = 7;
    const ADDITIVE_INDEX_NORM: f32 = 0.25;
    const ADDITIVE_OP3_SCALE: f32 = 0.75;
    const ADDITIVE_OP4_SCALE: f32 = 0.50;

    if !parameters.contains_key(FM_INDEX_PARAM) {
        return;
    }
    let algo = libm::roundf(parameters.get("algo").copied().unwrap_or(0.0)) as i32;
    match algo {
        FM_ALGO_DUAL_PAIR => {
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[0].to_string())
                .or_insert(FM_INDEX_MODULATOR_LEVEL);
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[2].to_string())
                .or_insert(FM_INDEX_MODULATOR_LEVEL);
        }
        FM_ALGO_STACK_PLUS_SUB => {
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[1].to_string())
                .or_insert(FM_INDEX_MODULATOR_LEVEL);
        }
        FM_ALGO_PAIR_PLUS_TWO | FM_ALGO_FANOUT => {
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[2].to_string())
                .or_insert(FM_INDEX_MODULATOR_LEVEL);
        }
        FM_ALGO_ADDITIVE => {
            let idx = parameters.get(FM_INDEX_PARAM).copied().unwrap_or(0.0);
            let drawbar = (idx.abs() * ADDITIVE_INDEX_NORM).clamp(0.0, 1.0);
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[0].to_string())
                .or_insert(drawbar);
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[1].to_string())
                .or_insert(drawbar * ADDITIVE_OP3_SCALE);
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[2].to_string())
                .or_insert(drawbar * ADDITIVE_OP4_SCALE);
        }
        _ => {
            parameters
                .entry(FM_MODULATOR_LEVEL_PARAMS[0].to_string())
                .or_insert(FM_INDEX_MODULATOR_LEVEL);
        }
    }
}

fn enable_fm_envelope_aliases(parameters: &mut HashMap<String, f32>) {
    const MIN_MOD_ENV: f32 = 0.0;
    const MAX_MOD_ENV: f32 = 1.0;
    const FM_OP_COUNT: usize = 4;
    const MAX_FM_ALGO_F32: f32 = 7.0;

    let algo_raw = libm::roundf(parameters.get("algo").copied().unwrap_or(0.0))
        .clamp(MIN_MOD_ENV, MAX_FM_ALGO_F32) as usize;
    let algo_idx = algo_raw.min(audio_engine::modules::fm::FM_CARRIERS.len() - 1);
    let carriers = audio_engine::modules::fm::FM_CARRIERS[algo_idx];
    let has_non_carrier = carriers.iter().any(|&is_c| !is_c);

    if let Some(&amt) = parameters
        .get(crate::types::constants::PARAM_FILTER_ENV_AMOUNT)
        .or_else(|| parameters.get(PARAM_ENV_MOD))
    {
        parameters
            .entry("mod_env_amount".to_string())
            .or_insert(amt.abs().clamp(MIN_MOD_ENV, MAX_MOD_ENV));
    }

    for (amp_key, flt_key, suffix) in [
        ("attack", "filter_attack", "attack"),
        ("decay", "filter_decay", "decay"),
        ("sustain", "filter_sustain", "sustain"),
        ("release", "filter_release", "release"),
    ] {
        if let Some(amp_v) = parameters.remove(amp_key) {
            for (op_idx, &is_carrier) in carriers.iter().enumerate().take(FM_OP_COUNT) {
                if is_carrier {
                    parameters
                        .entry(alloc::format!("op{}_{suffix}", op_idx + 1))
                        .or_insert(amp_v);
                }
            }
        }
        if let Some(flt_v) = parameters.remove(flt_key) {
            for (op_idx, &is_carrier) in carriers.iter().enumerate().take(FM_OP_COUNT) {
                if !is_carrier || (!has_non_carrier && op_idx > 0) {
                    parameters
                        .entry(alloc::format!("op{}_{suffix}", op_idx + 1))
                        .or_insert(flt_v);
                }
            }
        }
    }
}

#[must_use]
fn resolve_fm_runtime_algo_and_index(
    canonical_module: &str,
    node_params: &HashMap<String, serde_json::Value>,
    resolved_param: &str,
    scaled_value: f32,
) -> (i32, Option<f32>) {
    const FM_ALGO_CASCADE_DEFAULT: i32 = 0;
    const FM_INDEX_ALIASES: [&str; 4] = ["index", "mod_index", FM_INDEX_PARAM, "depth"];

    if resolved_param == "algo" {
        let found_idx = FM_INDEX_ALIASES
            .iter()
            .find_map(|k| node_params.get(*k).and_then(serde_json::Value::as_f64))
            .map(|v| v as f32);
        return (libm::roundf(scaled_value) as i32, found_idx);
    }
    let found_algo = node_params
        .get("algo")
        .or_else(|| node_params.get("algorithm"))
        .and_then(|v| {
            v.as_f64()
                .map(|n| libm::roundf(n as f32) as i32)
                .or_else(|| {
                    v.as_str()
                        .and_then(|s| {
                            super::super::instrument_params::resolve_registry_enum_tag(
                                canonical_module,
                                "algo",
                                s,
                            )
                        })
                        .map(|n| libm::roundf(n) as i32)
                })
        })
        .unwrap_or(FM_ALGO_CASCADE_DEFAULT);
    (found_algo, Some(scaled_value))
}

/// Appends companion engine parameter updates when a runtime macro parameter (`Fm.algo` / `Fm.index`) changes.
pub fn append_runtime_companion_updates(
    canonical_module: &str,
    node_params: &HashMap<String, serde_json::Value>,
    resolved_param: &str,
    scaled_value: f32,
    updates: &mut Vec<(String, f32)>,
) {
    const FM_ALGO_DUAL_PAIR: i32 = 3;
    const FM_ALGO_STACK_PLUS_SUB: i32 = 4;
    const FM_ALGO_PAIR_PLUS_TWO: i32 = 5;
    const FM_ALGO_ADDITIVE: i32 = 6;
    const FM_ALGO_FANOUT: i32 = 7;
    const ADDITIVE_INDEX_NORM: f32 = 0.25;
    const ADDITIVE_OP3_SCALE: f32 = 0.75;
    const ADDITIVE_OP4_SCALE: f32 = 0.50;
    const FM_DEFAULT_OP2_LEVEL: f32 = 0.42;
    const FM_DEFAULT_OP3_LEVEL: f32 = 0.18;
    const FM_DEFAULT_OP4_LEVEL: f32 = 0.0;
    const FM_DEFAULT_DEPTH: f32 = 1.0;

    if canonical_module != MODULE_FM
        || (resolved_param != "algo" && resolved_param != FM_INDEX_PARAM)
    {
        return;
    }
    let (algo, idx_opt) = resolve_fm_runtime_algo_and_index(
        canonical_module,
        node_params,
        resolved_param,
        scaled_value,
    );
    if idx_opt.is_none() && algo != FM_ALGO_ADDITIVE {
        return;
    }
    let idx = idx_opt.unwrap_or(FM_DEFAULT_DEPTH);
    let (op2, op3, op4) = match algo {
        FM_ALGO_DUAL_PAIR => (
            FM_INDEX_MODULATOR_LEVEL,
            FM_DEFAULT_OP3_LEVEL,
            FM_INDEX_MODULATOR_LEVEL,
        ),
        FM_ALGO_STACK_PLUS_SUB => (
            FM_DEFAULT_OP2_LEVEL,
            FM_INDEX_MODULATOR_LEVEL,
            FM_DEFAULT_OP4_LEVEL,
        ),
        FM_ALGO_PAIR_PLUS_TWO | FM_ALGO_FANOUT => (
            FM_DEFAULT_OP2_LEVEL,
            FM_DEFAULT_OP3_LEVEL,
            FM_INDEX_MODULATOR_LEVEL,
        ),
        FM_ALGO_ADDITIVE => {
            let drawbar = (idx.abs() * ADDITIVE_INDEX_NORM).clamp(0.0, 1.0);
            (
                drawbar,
                drawbar * ADDITIVE_OP3_SCALE,
                drawbar * ADDITIVE_OP4_SCALE,
            )
        }
        _ => (
            FM_INDEX_MODULATOR_LEVEL,
            FM_DEFAULT_OP3_LEVEL,
            FM_DEFAULT_OP4_LEVEL,
        ),
    };
    for (key, val) in [
        (FM_MODULATOR_LEVEL_PARAMS[0], op2),
        (FM_MODULATOR_LEVEL_PARAMS[1], op3),
        (FM_MODULATOR_LEVEL_PARAMS[2], op4),
    ] {
        if !node_params.contains_key(key) {
            updates.push((key.to_string(), val));
        }
    }
}

/// Returns the build-time default cutoff frequency (Hz) for a spawned [`PolySynthPatch`].
///
/// Pure electronic waveforms (`Saw`, `Pulse`, `Triangle`, `Sine`) open to the `PolySynth`
/// `ModuleRegistry` ceiling (`20,000 Hz`), while acoustic/modeled patches (`TinePiano`, `Piano`,
/// `Strings`, etc.) use their physical body cutoff ([`PolySynthPatch::default_acoustic_cutoff`]).
#[must_use]
pub const fn poly_synth_patch_default_cutoff_hz(patch: PolySynthPatch) -> f32 {
    const OPEN_OSCILLATOR_CUTOFF_HZ: f32 = 20_000.0;
    match patch {
        PolySynthPatch::Saw
        | PolySynthPatch::Supersaw
        | PolySynthPatch::Pulse
        | PolySynthPatch::Triangle
        | PolySynthPatch::Sine => OPEN_OSCILLATOR_CUTOFF_HZ,
        _ => patch.default_acoustic_cutoff(),
    }
}

#[must_use]
fn resolve_poly_synth_patch_from_config(
    module_type: &str,
    node_params: &HashMap<String, serde_json::Value>,
) -> PolySynthPatch {
    for key in [
        PARAM_WAVEFORM,
        PARAM_OSC1_WAVEFORM,
        PARAM_OSC,
        PARAM_OSC1,
        PARAM_WAVE,
        PARAM_SHAPE,
    ] {
        if let Some(val) = node_params.get(key) {
            if let Some(num) = val.as_f64()
                && let Some(patch) = PolySynthPatch::from_f32(num as f32)
            {
                return patch;
            }
            if let Some(s) = val.as_str()
                && let Some(patch) = PolySynthPatch::from_name(s)
            {
                return patch;
            }
        }
    }
    if let Some(wf) = super::super::waveform_for_callee(module_type)
        && let Some(patch) = PolySynthPatch::from_name(wf)
    {
        return patch;
    }
    PolySynthPatch::from_name(module_type).unwrap_or(PolySynthPatch::Saw)
}

/// Returns the exact SI parameter value injected at build time by `create_dsp_nodes` when
/// `node_params` omits an explicit constructor argument for `resolved_param`.
#[must_use]
pub fn default_spawned_node_param_si(
    module_type: &str,
    node_params: &HashMap<String, serde_json::Value>,
    resolved_param: &str,
) -> Option<f64> {
    use crate::types::constants::{
        PARAM_ATTACK, PARAM_FILTER_ENV_AMOUNT, PARAM_RELEASE, PARAM_SUSTAIN,
    };

    let canonical = super::super::resolve_canonical_module(module_type);
    if canonical == MODULE_POLY_SYNTH || super::super::is_plugin_or_synth_alias(&canonical) {
        let patch = resolve_poly_synth_patch_from_config(module_type, node_params);
        let val = match resolved_param {
            PARAM_ATTACK => patch.default_attack(),
            PARAM_DECAY => patch.default_decay(),
            PARAM_SUSTAIN => patch.default_sustain(),
            PARAM_RELEASE => patch.default_release(),
            PARAM_CUTOFF => poly_synth_patch_default_cutoff_hz(patch),
            _ => return None,
        };
        return Some(f64::from(val));
    }
    if canonical == MODULE_SYNTH {
        return match resolved_param {
            PARAM_CUTOFF => Some(f64::from(super::super::DEFAULT_CUTOFF_HZ)),
            PARAM_ENV_MOD | PARAM_FILTER_ENV_AMOUNT => Some(0.0),
            _ => None,
        };
    }
    if canonical == super::super::MODULE_DRUM_MACHINE && resolved_param == PARAM_GAIN {
        return Some(f64::from(super::super::DEFAULT_RAW_DRUM_HEADROOM_GAIN));
    }
    None
}

fn enable_poly_synth_detune_stack(parameters: &mut HashMap<String, f32>) {
    const DEFAULT_DETUNE_OSC_MIX: f32 = 0.45;
    const DEFAULT_DETUNE_UNISON_NORM: f32 = 0.36;
    const MIN_AUTO_UNISON: f32 = 0.15;
    const DETUNE_EPSILON: f32 = 1.0e-6;

    let primary_wf = parameters
        .get(PARAM_WAVEFORM)
        .copied()
        .unwrap_or_else(|| PolySynthPatch::Saw.to_f32());
    let osc_mix = parameters.get("osc_mix").copied().unwrap_or(0.0);
    let detune_st = parameters
        .get("detune")
        .or_else(|| parameters.get("osc_detune"))
        .copied()
        .unwrap_or(0.0);
    if osc_mix > DETUNE_EPSILON {
        parameters
            .entry("waveform_secondary".to_string())
            .or_insert(primary_wf);
        if detune_st.abs() > DETUNE_EPSILON {
            parameters
                .entry("osc_detune".to_string())
                .or_insert(detune_st);
        }
    }
    if parameters.contains_key("unison") || parameters.contains_key("osc_mix") {
        return;
    }
    if detune_st.abs() > DETUNE_EPSILON {
        parameters
            .entry("waveform_secondary".to_string())
            .or_insert(primary_wf);
        parameters.insert("osc_mix".to_string(), DEFAULT_DETUNE_OSC_MIX);
        parameters.insert(
            "unison".to_string(),
            (detune_st.abs() / DEFAULT_DETUNE_UNISON_NORM).clamp(MIN_AUTO_UNISON, 1.0),
        );
    }
}

fn enable_wavetable_adsr_gate(parameters: &mut HashMap<String, f32>) {
    const MIDI_CONTROLLED_ON: f32 = 1.0;
    if parameters.contains_key("midi_controlled") {
        return;
    }
    if !parameters.contains_key(PARAM_FREQ) && !parameters.contains_key(PARAM_FREQUENCY) {
        parameters.insert("midi_controlled".to_string(), MIDI_CONTROLLED_ON);
    }
}

#[must_use]
fn poly_synth_macro_defaults(lower: &str) -> Option<(PolySynthPatch, f32, f32, Option<f32>, f32)> {
    match lower {
        "acid" => Some((PolySynthPatch::Pulse, 0.44, 0.05, None, 8.0)),
        "stab" | "chord" | "synth_brass" | "analog_brass" | "poly_brass" => {
            Some((PolySynthPatch::Pulse, 0.42, 0.14, Some(0.68), 5.0))
        }
        "synthwave_lead" | "analog_lead" => {
            Some((PolySynthPatch::Pulse, 0.45, 0.15, Some(0.70), 5.0))
        }
        "lead" | "rave" => Some((PolySynthPatch::Pulse, 0.40, 0.16, Some(0.72), 6.0)),
        "supersaw" | "hypersaw" => Some((PolySynthPatch::Saw, 0.24, 0.16, Some(0.88), 0.0)),
        "reese" | "bass" => Some((PolySynthPatch::Pulse, 0.48, 0.22, Some(0.65), 5.0)),
        _ => None,
    }
}

fn apply_poly_synth_patch_macro(
    parameters: &mut HashMap<String, f32>,
    p_key: &str,
    param_name: &str,
    lower: &str,
    patch: PolySynthPatch,
    canonical_module: &str,
) {
    let w = patch.to_f32();
    if canonical_module == MODULE_POLY_SYNTH {
        if matches!(param_name, "waveform_secondary" | "patch_b" | PARAM_OSC2)
            || matches!(p_key, "waveform_secondary" | "patch_b")
        {
            parameters.insert("waveform_secondary".to_string(), w);
        } else {
            parameters.insert(PARAM_WAVEFORM.to_string(), w);
            if let Some((sec, mix, det, uni, ftype)) = poly_synth_macro_defaults(lower) {
                parameters
                    .entry("waveform_secondary".to_string())
                    .or_insert(sec.to_f32());
                parameters.entry("osc_mix".to_string()).or_insert(mix);
                parameters.entry("osc_detune".to_string()).or_insert(det);
                if let Some(u) = uni {
                    parameters.entry("unison".to_string()).or_insert(u);
                }
                parameters.entry("filter_type".to_string()).or_insert(ftype);
            }
        }
    } else if canonical_module == MODULE_OSCILLATOR {
        let osc_wave = match patch {
            PolySynthPatch::Sine => 0.0_f32,
            PolySynthPatch::Saw | PolySynthPatch::Supersaw => 1.0_f32,
            PolySynthPatch::Pulse => 2.0_f32,
            PolySynthPatch::Triangle => 3.0_f32,
            _ => w,
        };
        parameters.insert(PARAM_WAVEFORM.to_string(), osc_wave);
    } else if canonical_module == MODULE_SYNTH {
        let synth_wave = match patch {
            PolySynthPatch::Pulse => 1.0_f32,
            PolySynthPatch::Triangle => 2.0_f32,
            PolySynthPatch::Sine => 3.0_f32,
            _ => 0.0_f32,
        };
        let key = if param_name == PARAM_OSC2 || p_key == PARAM_OSC2_WAVEFORM {
            PARAM_OSC2_WAVEFORM
        } else if param_name == PARAM_OSC3 || p_key == PARAM_OSC3_WAVEFORM {
            PARAM_OSC3_WAVEFORM
        } else {
            PARAM_OSC1_WAVEFORM
        };
        parameters.insert(key.to_string(), synth_wave);
    } else if matches!(
        param_name,
        PARAM_OSC
            | PARAM_OSC1
            | PARAM_WAVEFORM
            | PARAM_SHAPE
            | PARAM_WAVE
            | "preset"
            | "sound"
            | PARAM_TYPE
    ) {
        parameters.insert(PARAM_OSC1_WAVEFORM.to_string(), w);
    } else if param_name == PARAM_OSC2 {
        parameters.insert(PARAM_OSC2_WAVEFORM.to_string(), w);
    } else if param_name == PARAM_OSC3 {
        parameters.insert(PARAM_OSC3_WAVEFORM.to_string(), w);
    } else {
        parameters.insert(PARAM_WAVEFORM.to_string(), w);
    }
}

fn try_apply_synth_voice_mode(
    parameters: &mut HashMap<String, f32>,
    p_key: &str,
    param_name: &str,
    lower: &str,
    canonical_module: &str,
) -> bool {
    if !matches!(
        canonical_module,
        MODULE_POLY_SYNTH
            | MODULE_SYNTH
            | MODULE_FM
            | crate::types::constants::MODULE_WAVETABLE
            | crate::types::constants::MODULE_SAMPLER
    ) {
        return false;
    }
    if !matches!(p_key, PARAM_MODE | "voice_mode")
        && !matches!(param_name, PARAM_MODE | "voice_mode")
    {
        return false;
    }
    match lower {
        "poly" | "polyphonic" => {
            if canonical_module == MODULE_POLY_SYNTH {
                parameters.insert("voice_mode".to_string(), VOICE_MODE_POLY);
            }
            parameters.entry("legato".to_string()).or_insert(LEGATO_OFF);
            true
        }
        "mono" | "monophonic" => {
            if canonical_module == MODULE_POLY_SYNTH {
                parameters.insert("voice_mode".to_string(), VOICE_MODE_MONO);
            }
            if canonical_module != crate::types::constants::MODULE_WAVETABLE {
                parameters.insert("voices".to_string(), MONO_VOICE_COUNT);
            }
            parameters.insert("legato".to_string(), LEGATO_OFF);
            true
        }
        "legato" => {
            if canonical_module == MODULE_POLY_SYNTH {
                parameters.insert("voice_mode".to_string(), VOICE_MODE_LEGATO);
            }
            if canonical_module != crate::types::constants::MODULE_WAVETABLE {
                parameters.insert("voices".to_string(), MONO_VOICE_COUNT);
            }
            parameters.insert("legato".to_string(), LEGATO_ON);
            true
        }
        _ => false,
    }
}

fn try_apply_pitch_lock_string_param(
    parameters: &mut HashMap<String, f32>,
    p_key: &str,
    param_name: &str,
    lower: &str,
) -> bool {
    const PITCH_LOCK_MELODY_MODE: f32 = 1.0;
    const PITCH_LOCK_CHORD_MODE: f32 = 2.0;
    const PITCH_LOCK_DEFAULT_MODE: f32 = 0.0;

    if p_key == PARAM_MODE || param_name == PARAM_MODE || param_name == PARAM_TYPE {
        let at_mode = match lower {
            "melody" | "mono" | "lead" | "midi" => PITCH_LOCK_MELODY_MODE,
            "chord" | "chords" | "harmony" | "poly" | "choir" | "harmonizer" => {
                PITCH_LOCK_CHORD_MODE
            }
            _ => PITCH_LOCK_DEFAULT_MODE,
        };
        parameters.insert(PARAM_MODE.to_string(), at_mode);
        return true;
    }
    if (p_key == "root" || param_name == "root" || param_name == "key")
        && let Some(pc) = crate::evaluator::Evaluator::parse_pitch_class(lower)
    {
        parameters.insert("root".to_string(), f32::from(pc));
        return true;
    }
    if (p_key == "scale" || param_name == "scale")
        && let Some(sc) = crate::evaluator::Evaluator::parse_pitch_lock_scale_index(lower)
    {
        parameters.insert("scale".to_string(), f32::from(sc));
        return true;
    }
    false
}

fn try_apply_master_bus_preset_string_param(
    parameters: &mut HashMap<String, f32>,
    s: &str,
    lower: &str,
) {
    const MASTER_PRESET_DEFAULT: f32 = 0.0;
    const MASTER_PRESET_CLUB: f32 = 1.0;
    const MASTER_PRESET_WARM: f32 = 2.0;
    const MASTER_PRESET_DYNAMIC: f32 = 3.0;
    const MASTER_PRESET_CINEMATIC: f32 = 4.0;
    const MASTER_PRESET_TRANSPARENT: f32 = 5.0;

    let preset_val =
        super::super::instrument_params::resolve_registry_enum_tag(MODULE_MASTER_BUS, "preset", s)
            .unwrap_or(match lower {
                "club" | "edm" | "dance" | "electronic" => MASTER_PRESET_CLUB,
                "warm" | "analog" | "vintage" | "retro" => MASTER_PRESET_WARM,
                "dynamic" | "acoustic" | "classical" | "jazz" | "folk" => MASTER_PRESET_DYNAMIC,
                "cinematic" | "wide" | "ambient" | "soundtrack" => MASTER_PRESET_CINEMATIC,
                "transparent" | "flat" | "clean" | "reference" | "neutral" => {
                    MASTER_PRESET_TRANSPARENT
                }
                _ => MASTER_PRESET_DEFAULT,
            });
    parameters.insert("preset".to_string(), preset_val);
}

fn try_apply_module_specific_string_param(
    parameters: &mut HashMap<String, f32>,
    p_key: &str,
    param_name: &str,
    s: &str,
    lower: &str,
    canonical_module: &str,
) -> bool {
    const CV_BIPOLAR_MIN_V: f32 = -5.0;
    const CV_BIPOLAR_MAX_V: f32 = 5.0;
    const HIHAT_OPEN_MODE: f32 = 1.0;
    const HIHAT_CLOSED_MODE: f32 = 0.0;

    if canonical_module == "PitchLock"
        && try_apply_pitch_lock_string_param(parameters, p_key, param_name, lower)
    {
        return true;
    }
    if canonical_module == MODULE_MASTER_BUS && (p_key == "preset" || p_key == "style") {
        try_apply_master_bus_preset_string_param(parameters, s, lower);
        return true;
    }
    if canonical_module == "HiHatSynth"
        && (p_key == PARAM_MODE || param_name == PARAM_MODE || param_name == PARAM_TYPE)
    {
        let hh_mode = match lower {
            "open" | "hat_open" | "open_hat" | "oh" => HIHAT_OPEN_MODE,
            _ => HIHAT_CLOSED_MODE,
        };
        parameters.insert(PARAM_MODE.to_string(), hh_mode);
        return true;
    }
    if canonical_module == audio_engine::modules::names::MODULE_VIDEO_OUT
        && let Some((canon_key, num_val)) = resolve_video_out_tag_value(p_key, lower)
    {
        parameters.insert(canon_key.to_string(), num_val);
        return true;
    }
    if canonical_module == audio_engine::modules::names::MODULE_CV_OUT
        && (p_key == PARAM_MODE || param_name == PARAM_MODE || param_name == PARAM_TYPE)
        && (lower == "bipolar" || lower == "bipolar_5v")
    {
        parameters
            .entry("min_voltage".to_string())
            .or_insert(CV_BIPOLAR_MIN_V);
        parameters
            .entry("max_voltage".to_string())
            .or_insert(CV_BIPOLAR_MAX_V);
        if lower == "bipolar_5v" {
            parameters.insert(PARAM_MODE.to_string(), 0.0_f32);
            return true;
        }
    }
    if canonical_module == MODULE_LFO
        && matches!(
            p_key,
            PARAM_SHAPE | PARAM_WAVE | PARAM_WAVEFORM | PARAM_TYPE
        )
        && let Some(lfo_shape) = LfoShape::from_name(lower)
    {
        parameters.insert(PARAM_SHAPE.to_string(), lfo_shape.to_f32());
        return true;
    }
    false
}

#[must_use]
fn is_osc_patch_param_name(p_key: &str, param_name: &str) -> bool {
    matches!(
        p_key,
        PARAM_WAVEFORM
            | "waveform_secondary"
            | "patch"
            | "patch_b"
            | PARAM_OSC1_WAVEFORM
            | PARAM_OSC2_WAVEFORM
            | PARAM_OSC3_WAVEFORM
    ) || matches!(
        param_name,
        PARAM_OSC
            | PARAM_OSC1
            | PARAM_OSC2
            | PARAM_OSC3
            | PARAM_WAVEFORM
            | "waveform_secondary"
            | "patch"
            | "patch_b"
            | PARAM_SHAPE
            | PARAM_WAVE
            | "preset"
            | "sound"
            | PARAM_TYPE
    )
}

/// Maps a string parameter value (waveform name, LFO shape, enum `#tag`, note name) to
/// the appropriate numeric audio engine parameter.
pub fn apply_string_parameter(
    parameters: &mut HashMap<String, f32>,
    p_key: &str,
    param_name: &str,
    s: &str,
    canonical_module: &str,
) {
    if canonical_module == audio_engine::modules::names::MODULE_NEURAL_AMP
        && matches!(
            p_key,
            audio_engine::modules::neural_amp::PARAM_MODEL
                | audio_engine::modules::neural_amp::PARAM_MODEL_PATH
                | audio_engine::modules::neural_amp::PARAM_NAM_JSON
                | "path"
        )
    {
        return;
    }
    if super::super::instrument_params::is_filter_topology_module(canonical_module)
        && (p_key == PARAM_FILTER_TYPE || param_name == PARAM_TYPE || param_name == PARAM_MODE)
    {
        if let Some((_, fid)) =
            super::super::instrument_params::resolve_filter_topology_for_module(canonical_module, s)
        {
            parameters.insert(PARAM_FILTER_TYPE.to_string(), fid);
            if param_name == PARAM_MODE {
                parameters.insert(PARAM_MODE.to_string(), fid);
            }
        }
        return;
    }
    let lower = s.trim().trim_start_matches('#').to_ascii_lowercase();
    if try_apply_synth_voice_mode(parameters, p_key, param_name, &lower, canonical_module)
        || super::super::instrument_params::apply_extended_instrument_string_param(
            parameters, p_key, s,
        )
        || try_apply_module_specific_string_param(
            parameters,
            p_key,
            param_name,
            s,
            &lower,
            canonical_module,
        )
    {
        return;
    }
    if matches!(
        canonical_module,
        MODULE_POLY_SYNTH | MODULE_OSCILLATOR | MODULE_SYNTH
    ) && is_osc_patch_param_name(p_key, param_name)
        && let Some(patch) = PolySynthPatch::from_name(&lower)
    {
        apply_poly_synth_patch_macro(
            parameters,
            p_key,
            param_name,
            &lower,
            patch,
            canonical_module,
        );
        return;
    }
    if !canonical_module.is_empty() {
        let registry = super::super::module_registry();
        if let Some(p_def) = registry
            .get_parameter_definition(canonical_module, p_key)
            .or_else(|| registry.get_parameter_definition(canonical_module, param_name))
            && let Some(val) = p_def.resolve_enum_tag(s)
        {
            parameters.insert(p_def.name, val);
            return;
        }
    }
    if let Some(patch) = PolySynthPatch::from_name(&lower) {
        apply_poly_synth_patch_macro(
            parameters,
            p_key,
            param_name,
            &lower,
            patch,
            canonical_module,
        );
        return;
    }
    if let Some(lfo_shape) = LfoShape::from_name(&lower) {
        parameters.insert(PARAM_SHAPE.to_string(), lfo_shape.to_f32());
        return;
    }
    apply_fallback_string_parameter(parameters, p_key, param_name, s, &lower, canonical_module);
}

#[must_use]
fn is_string_passthrough_param_key(p_key: &str) -> bool {
    matches!(
        p_key,
        "target"
            | "target_addr"
            | "host"
            | "dest"
            | "path"
            | "address"
            | "addr"
            | "pattern"
            | "address_pattern"
            | "port"
            | "device"
            | "name"
            | "shm_path"
            | "segment"
            | "server"
            | "server_addr"
            | "plugin_path"
            | audio_engine::modules::neural_amp::PARAM_MODEL_PATH
            | audio_engine::modules::neural_amp::PARAM_NAM_JSON
            | crate::types::constants::PARAM_MISSING_POLICY
            | tona_studio_protocol::tonarack_patch::PARAM_PATCH
            | "sample"
            | "voice_text"
            | "voice_preset"
            | "voice_model"
            | "shader"
            | "sdf"
            | "pixel_shader"
            | "sdf_shader"
            | "shader_wgsl"
            | "custom_wgsl"
            | "custom_hooks_tmpl"
    )
}

const GRITTY_12BIT_BITS: f32 = 12.0;
const GRITTY_12BIT_DOWNSAMPLE: f32 = 1.7;

fn apply_fallback_string_parameter(
    parameters: &mut HashMap<String, f32>,
    p_key: &str,
    param_name: &str,
    s: &str,
    lower: &str,
    canonical_module: &str,
) {
    if canonical_module.eq_ignore_ascii_case("bitcrusher")
        && matches!(lower, "gritty_12bit" | "12bit")
    {
        parameters.insert("bits".to_string(), GRITTY_12BIT_BITS);
        parameters
            .entry("downsample".to_string())
            .or_insert(GRITTY_12BIT_DOWNSAMPLE);
        return;
    }
    if p_key == PARAM_MODE || param_name == PARAM_MODE || param_name == PARAM_TYPE {
        if canonical_module == "Warp"
            && let Some(wid) = super::super::instrument_params::encode_warp_mode_id(lower)
        {
            parameters.insert("warp_mode".to_string(), wid);
        } else if let Some(fid) = super::super::instrument_params::encode_filter_type_id(lower) {
            parameters.insert(PARAM_MODE.to_string(), fid);
            parameters.insert(PARAM_FILTER_TYPE.to_string(), fid);
        } else {
            let mode_val = match lower {
                MODE_OVERDRIVE => 1.0_f32,
                "wavefolder" => 2.0_f32,
                "bitcrush" | "bitcrusher" | "gritty_12bit" | "12bit" => {
                    if matches!(lower, "gritty_12bit" | "12bit") {
                        parameters
                            .entry("bits".to_string())
                            .or_insert(GRITTY_12BIT_BITS);
                        parameters
                            .entry("downsample".to_string())
                            .or_insert(GRITTY_12BIT_DOWNSAMPLE);
                    }
                    3.0_f32
                }
                _ => 0.0_f32,
            };
            parameters.insert(PARAM_MODE.to_string(), mode_val);
        }
    } else if (canonical_module.eq_ignore_ascii_case("noise")
        || p_key == "color"
        || param_name == "color")
        && (p_key == "color"
            || param_name == "color"
            || param_name == PARAM_MODE
            || param_name == PARAM_TYPE)
    {
        let color_val = match lower {
            "brown" | "brownian" | "red" => 0.0_f32,
            "pink" | "kellet" => 0.25_f32,
            "blue" | "azure" => 0.75_f32,
            "violet" | "purple" => 1.0_f32,
            "crackle" | "vinyl" | "dust" => 2.0_f32,
            _ => 0.5_f32,
        };
        parameters.insert("color".to_string(), color_val);
    } else if is_string_passthrough_param_key(p_key) {
        // Handled via AudioCommand::SetStringParameter or node construction
    } else if let Some(note) = crate::theory::parse_note(lower) {
        if matches!(
            p_key,
            PARAM_CUTOFF
                | PARAM_CUT
                | PARAM_FREQ
                | PARAM_FREQUENCY
                | PARAM_PITCH
                | PARAM_TONE
                | PARAM_BRIGHTNESS
        ) {
            parameters.insert(p_key.to_string(), note.freq as f32);
        }
    } else {
        audio_engine::logging::warn!("Unknown string parameter value for key '{p_key}': '{s}'");
    }
}
