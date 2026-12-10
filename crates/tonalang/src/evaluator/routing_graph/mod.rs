//! Audio node provisioning, routing pipes, and modulation graph management.

mod plugin_and_params;

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::dsp::{role_default_gain, role_from_name};
use hashbrown::HashMap;
pub use plugin_and_params::{
    check_external_io_host_warning, check_headless_external_io_warning,
    check_headless_plugin_warning, check_plugin_binary_warning, insert_normalized_node_param,
    resolve_external_plugin_constructor, resolve_section_symbolic_enum_param,
    resolve_symbolic_enum_param,
};
pub(crate) use plugin_and_params::{module_aliases_dur_to_length, stamp_active_missing_policy};

use crate::{
    evaluator::{
        constants::{
            MODULE_ANALOG_MONO, MODULE_DELAY, MODULE_DISTORTION, MODULE_DRUM_MACHINE, MODULE_LFO,
            MODULE_POLY_SYNTH, MODULE_REVERB, MODULE_SAMPLER, MODULE_SINGING_LEAD, NODE_MASTER,
            PARAM_AMOUNT, PARAM_CHORUS, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE, PARAM_FEEDBACK,
            PARAM_GAIN, PARAM_LPF, PARAM_MIX, PARAM_OSC, PARAM_RES, PARAM_RESONANCE, PARAM_SAMPLE,
            PARAM_TIME, PARAM_VOL, PARAM_VOLUME, PORT_AUDIO_IN, PORT_AUDIO_OUT, PORT_CARRIER,
            PORT_CV_IN, PORT_CV_OUT, PORT_IN, PORT_LEFT, PORT_MODULATOR, PORT_OUT, PORT_RIGHT,
            PORT_SEND, PORT_SIDECHAIN, SAMPLE_ANALOG_KICK_909, SAMPLE_CLAP_ANALOG,
            SAMPLE_CRISP_SNARE_808, SAMPLE_HAT_CLOSED, SAMPLE_OPEN_HAT_909, SAMPLE_PERC,
            SAMPLE_TOM, WAVE_SAW, WAVE_SINE,
        },
        values::RuntimeValue,
    },
    types::{AudioConnection, AudioNodeConfig},
};

fn build_reverb_return_params() -> HashMap<String, serde_json::Value> {
    HashMap::from([
        (PARAM_DECAY.to_string(), serde_json::Value::from(0.85)),
        (PARAM_MIX.to_string(), serde_json::Value::from(1.0)),
    ])
}

fn build_delay_return_params() -> HashMap<String, serde_json::Value> {
    HashMap::from([
        (PARAM_TIME.to_string(), serde_json::Value::from(0.25)),
        (PARAM_FEEDBACK.to_string(), serde_json::Value::from(0.45)),
        (PARAM_MIX.to_string(), serde_json::Value::from(1.0)),
    ])
}

fn build_distortion_return_params() -> HashMap<String, serde_json::Value> {
    HashMap::from([
        (PARAM_DRIVE.to_string(), serde_json::Value::from(0.40)),
        (PARAM_MIX.to_string(), serde_json::Value::from(1.0)),
    ])
}

fn infer_return_send_bus_config(
    clean: &str,
    allow_return_aliases: bool,
    force_return_fx: bool,
) -> Option<(&'static str, HashMap<String, serde_json::Value>)> {
    let lower = clean.to_ascii_lowercase();
    if matches!(lower.as_str(), "send_0" | "send_a" | "reverb_send")
        || (allow_return_aliases && matches!(lower.as_str(), "space" | "reverb"))
    {
        return Some((MODULE_REVERB, build_reverb_return_params()));
    }
    if matches!(lower.as_str(), "send_1" | "send_b" | "delay_send")
        || (allow_return_aliases && matches!(lower.as_str(), "echo" | "delay"))
    {
        return Some((MODULE_DELAY, build_delay_return_params()));
    }
    if matches!(lower.as_str(), "dist_send" | "drive_send")
        || (allow_return_aliases && lower == "dist")
    {
        return Some((MODULE_DISTORTION, build_distortion_return_params()));
    }
    if let Some(rest) = lower.strip_prefix("send_")
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return match rest.parse::<usize>() {
            Ok(n) if n % 2 == 1 => Some((MODULE_DELAY, build_delay_return_params())),
            Ok(_) => Some((MODULE_REVERB, build_reverb_return_params())),
            Err(_parse_err) => Some((MODULE_REVERB, build_reverb_return_params())),
        };
    }
    if force_return_fx {
        if lower.contains("delay") || lower.contains("echo") {
            return Some((MODULE_DELAY, build_delay_return_params()));
        }
        if lower.contains("dist") || lower.contains("drive") {
            return Some((MODULE_DISTORTION, build_distortion_return_params()));
        }
        return Some((MODULE_REVERB, build_reverb_return_params()));
    }
    None
}

/// Provisions an undeclared return send bus as a 100%-wet return FX processor routed to `NODE_MASTER`.
pub fn ensure_return_send_bus_provisioned(
    name: &str,
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
) -> String {
    let clean = name.trim();
    if nodes.contains_key(clean) {
        return clean.to_string();
    }
    let (module_type, params) = infer_return_send_bus_config(clean, true, true)
        .unwrap_or_else(|| (MODULE_REVERB, build_reverb_return_params()));
    nodes.insert(
        clean.to_string(),
        AudioNodeConfig {
            id: clean.to_string(),
            module_type: module_type.to_string(),
            params,
        },
    );
    if !connections
        .iter()
        .any(|c| c.source_id == clean && !c.is_modulation)
    {
        connections.push(AudioConnection::audio(clean, NODE_MASTER));
    }
    clean.to_string()
}

/// Automatically provisions standard instrument sound design nodes if not explicitly declared.
///
/// `inject_role_gain` controls whether a brand-new instrument gets the role-aware default
/// fader gain. It is `true` in normal operation and `false` under the `automix: off` opt-out
/// (which suppresses ALL auto role-gain injection, falling back to pre-automix behaviour).
pub fn ensure_node_provisioned(
    name: &str,
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
    inject_role_gain: bool,
) -> String {
    const DEFAULT_SUB_CUTOFF_HZ: f64 = 120.0;
    const DEFAULT_PAD_CHORUS: f64 = 0.6;
    let clean = name.trim();
    if nodes.contains_key(clean) {
        return clean.to_string();
    }
    if let Some((module_type, params)) =
        infer_return_send_bus_config(clean, !inject_role_gain, false)
    {
        nodes.insert(
            clean.to_string(),
            AudioNodeConfig {
                id: clean.to_string(),
                module_type: module_type.to_string(),
                params,
            },
        );
        if !connections
            .iter()
            .any(|c| c.source_id == clean && !c.is_modulation)
        {
            connections.push(AudioConnection::audio(clean, NODE_MASTER));
        }
        return clean.to_string();
    }

    let drum = |s: &'static str| (MODULE_DRUM_MACHINE, Some(s), None, None, None);
    let (module_type, sample, osc, cutoff, chorus) = match clean.to_ascii_lowercase().as_str() {
        "kick" | "bd" => drum(SAMPLE_ANALOG_KICK_909),
        "snare" | "sd" => drum(SAMPLE_CRISP_SNARE_808),
        "hat" | "hats" | "hh" | "hihat" | "oh" | "ch" => drum(SAMPLE_OPEN_HAT_909),
        "shaker" => drum(SAMPLE_HAT_CLOSED),
        "clap" | "cp" => drum(SAMPLE_CLAP_ANALOG),
        "perc" | "rim" => drum(SAMPLE_PERC),
        "tom" => drum(SAMPLE_TOM),
        "brk" | "breaks" | "chop" | "sample" | "sampler" => {
            (MODULE_SAMPLER, Some("breaks/think.wav"), None, None, None)
        }
        "sub" | "bass" | "subbass" => (
            MODULE_ANALOG_MONO,
            None,
            Some(WAVE_SINE),
            Some(DEFAULT_SUB_CUTOFF_HZ),
            None,
        ),
        "acid" => (MODULE_ANALOG_MONO, None, Some(WAVE_SAW), None, None),
        "lead" | "arp" | "synth" => (MODULE_SINGING_LEAD, None, Some(WAVE_SAW), None, None),
        "pad" | "dub" | "chords" | "poly" => (
            MODULE_POLY_SYNTH,
            None,
            Some(WAVE_SAW),
            None,
            Some(DEFAULT_PAD_CHORUS),
        ),
        _ => (MODULE_POLY_SYNTH, None, Some(WAVE_SAW), None, None),
    };

    let mut params = HashMap::new();
    if let Some(s) = sample {
        params.insert(PARAM_SAMPLE.to_string(), serde_json::Value::from(s));
    }
    if let Some(o) = osc {
        params.insert(PARAM_OSC.to_string(), serde_json::Value::from(o));
    }
    if let Some(c) = cutoff {
        params.insert(PARAM_CUTOFF.to_string(), serde_json::Value::from(c));
    }
    if let Some(ch) = chorus {
        params.insert(PARAM_CHORUS.to_string(), serde_json::Value::from(ch));
    }

    // Role-aware default fader gain. This path only ever runs for a brand-new,
    // user-parameter-free instrument node (the early return above guarantees the node
    // does not already exist), so there is no explicit user level to preserve and the
    // injection is unconditional. All inferred module types here are generators.
    // Under `automix: off` (`inject_role_gain == false`) auto role-gain is suppressed
    // entirely, restoring pre-automix behaviour.
    if inject_role_gain {
        params
            .entry(PARAM_GAIN.to_string())
            .or_insert_with(|| serde_json::Value::from(role_default_gain(role_from_name(clean))));
    }

    nodes.insert(
        clean.to_string(),
        AudioNodeConfig {
            id: clean.to_string(),
            module_type: module_type.to_string(),
            params,
        },
    );

    if !connections.iter().any(|c| c.source_id == clean) {
        connections.push(AudioConnection::audio(clean, NODE_MASTER));
    }

    clean.to_string()
}

/// Maps a drum voice member name (`kick`, `snare`, `hat_c`, etc.) to its multi-output port name.
#[must_use]
pub fn drum_voice_source_port(name: &str) -> Option<&'static str> {
    let lower = name.trim().trim_start_matches('#').to_ascii_lowercase();
    match lower.as_str() {
        "kick" | "bd" | "bass_drum" | "out_kick" => Some("out_kick"),
        "snare" | "sd" | "snare_drum" | "out_snare" => Some("out_snare"),
        "hat_c" | "hat" | "hats" | "ch" | "closed_hat" | "hat_closed" | "out_hat_closed" => {
            Some("out_hat_closed")
        }
        "hat_o" | "hats_o" | "oh" | "open_hat" | "hat_open" | "out_hat_open" => {
            Some("out_hat_open")
        }
        "clap" | "cp" | "handclap" | "out_clap" => Some("out_clap"),
        "tom" | "tom_1" | "tom1" | "tom_2" | "tom2" | "tom_3" | "tom3" | "out_tom" => {
            Some("out_tom")
        }
        "perc" | "conga" | "bongo" | "out_perc" => Some("out_perc"),
        "rim" | "cowbell" | "cb" | "out_rim" => Some("out_rim"),
        _ => None,
    }
}

/// Metadata key storing the active [`TuningSystem`] numeric code in `section_time_scales`.
pub(crate) const TUNING_SYSTEM_KEY: &str = "__tuning_system";
/// Metadata key storing the active A4 reference pitch (Hz) in `section_time_scales`.
pub(crate) const TUNING_A4_HZ_KEY: &str = "__tuning_a4_hz";
/// Prefix encoding custom interval arrays in `Evaluator::scale` / `CompiledGraph::scale`.
pub(crate) const CUSTOM_SCALE_PREFIX: &str = "custom:";

const TUNING_CODE_12EDO: f64 = 12.0;
const TUNING_CODE_19EDO: f64 = 19.0;
const TUNING_CODE_24EDO: f64 = 24.0;
const TUNING_CODE_31EDO: f64 = 31.0;
const TUNING_CODE_JUST: f64 = -1.0;
const TUNING_CODE_TOL: f64 = 0.25;
const CENTS_PER_OCTAVE_F64: f64 = 1200.0;
const MIDI_MIDDLE_C_U8: u8 = 60;
const MIDI_REF_A4_U8: u8 = 69;

/// Supported global temperament systems for the `tuning:` directive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TuningSystem {
    Edo12,
    Edo19,
    Edo24,
    Edo31,
    Just,
}

impl TuningSystem {
    #[must_use]
    pub(crate) const fn to_code(self) -> f64 {
        match self {
            Self::Edo12 => TUNING_CODE_12EDO,
            Self::Edo19 => TUNING_CODE_19EDO,
            Self::Edo24 => TUNING_CODE_24EDO,
            Self::Edo31 => TUNING_CODE_31EDO,
            Self::Just => TUNING_CODE_JUST,
        }
    }

    #[must_use]
    pub(crate) fn from_code(code: f64) -> Self {
        if (code - TUNING_CODE_19EDO).abs() < TUNING_CODE_TOL {
            Self::Edo19
        } else if (code - TUNING_CODE_24EDO).abs() < TUNING_CODE_TOL {
            Self::Edo24
        } else if (code - TUNING_CODE_31EDO).abs() < TUNING_CODE_TOL {
            Self::Edo31
        } else if (code - TUNING_CODE_JUST).abs() < TUNING_CODE_TOL {
            Self::Just
        } else {
            Self::Edo12
        }
    }

    #[must_use]
    const fn scale_size(self) -> usize {
        match self {
            Self::Edo12 | Self::Just => 12,
            Self::Edo19 => 19,
            Self::Edo24 => 24,
            Self::Edo31 => 31,
        }
    }
}

const DEFAULT_12TET_SCL_DATA: &str = "! 12-TET\n12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";

/// Builds canonical Scala (`.scl`) and keyboard-mapping (`.kbm`) definitions for `(system, a4_hz)`.
#[must_use]
pub(crate) fn build_scl_and_kbm(system: TuningSystem, a4_hz: f64) -> (String, String) {
    let scl = match system {
        TuningSystem::Edo12 => String::from(DEFAULT_12TET_SCL_DATA),
        TuningSystem::Edo19 | TuningSystem::Edo24 | TuningSystem::Edo31 => {
            let n = system.scale_size();
            let mut lines = Vec::with_capacity(n + 3);
            lines.push(alloc::format!("! {n}-EDO"));
            lines.push(alloc::format!("{n}-EDO"));
            lines.push(n.to_string());
            for step in 1..n {
                let cents = (step as f64) * CENTS_PER_OCTAVE_F64 / (n as f64);
                lines.push(alloc::format!("{cents:.6}"));
            }
            lines.push(String::from("2/1"));
            let mut out = lines.join("\n");
            out.push('\n');
            out
        }
        TuningSystem::Just => String::from(
            "! 5-limit Just Intonation\n5-limit Just Intonation\n12\n\
             16/15\n9/8\n6/5\n5/4\n4/3\n45/32\n3/2\n8/5\n5/3\n9/5\n15/8\n2/1\n",
        ),
    };
    let size = system.scale_size();
    let kbm = alloc::format!(
        "! Tona tuning map\n{size}\n0\n127\n{MIDI_MIDDLE_C_U8}\n{MIDI_REF_A4_U8}\n{a4_hz:.6}\n{size}\n"
    );
    (scl, kbm)
}

/// Additional multi-port audio, stem, MIDI, and CV routing port names accepted by [`is_audio_port`].
const EXTRA_ROUTABLE_PORTS: &[&str] = &[
    "main_in",
    "main_out",
    "vocals",
    "drums",
    "bass",
    "melody",
    "gate_out",
    "midi_in",
    "midi_out",
    "param_mod_in",
];

/// Checks if an identifier corresponds to an audio, MIDI, or CV input/output port.
#[must_use]
pub fn is_audio_port(name: &str) -> bool {
    if name.eq_ignore_ascii_case(PORT_AUDIO_IN)
        || name.eq_ignore_ascii_case(PORT_AUDIO_OUT)
        || name.eq_ignore_ascii_case(PORT_SIDECHAIN)
        || name.eq_ignore_ascii_case("sc")
        || name.eq_ignore_ascii_case(PORT_CARRIER)
        || name.eq_ignore_ascii_case(PORT_MODULATOR)
        || name.eq_ignore_ascii_case(PORT_LEFT)
        || name.eq_ignore_ascii_case(PORT_RIGHT)
        || name.eq_ignore_ascii_case(PORT_SEND)
        || name.eq_ignore_ascii_case(PORT_CV_IN)
        || name.eq_ignore_ascii_case(PORT_CV_OUT)
        || name.eq_ignore_ascii_case(PORT_IN)
        || name.eq_ignore_ascii_case(PORT_OUT)
        || EXTRA_ROUTABLE_PORTS
            .iter()
            .any(|p| name.eq_ignore_ascii_case(p))
    {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("in")
        .or_else(|| lower.strip_prefix("out"))
    {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    }
    if let Some(rest) = lower.strip_prefix("aux") {
        return rest.ends_with("_in") || rest.ends_with("_out");
    }
    if lower.starts_with("stem_") {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("stem") {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    }
    false
}

/// Converts beat/bar time literals (`1beat`, `0.5beats`, `1bar`, `2bars`) on DSP time parameters
/// (`.delay`, `.ping_pong`, `.grain_delay`, ADSR `attack`/`decay`/`release`, etc.) into seconds
/// using `60.0 / active_bpm`.
#[must_use]
pub(crate) fn tempo_synced_beat_bar_time_literal(
    module_type: &str,
    param_name: &str,
    expr: &crate::types::Expression,
    bpm: f64,
    beats_per_bar: f64,
) -> Option<crate::evaluator::values::RuntimeValue> {
    const SECONDS_PER_MINUTE: f64 = 60.0;
    const FALLBACK_BPM: f64 = 120.0;
    const FALLBACK_BPB: f64 = 4.0;
    const NON_SECONDS_BEAT_PARAMS: &[&str] = &[
        "bars",
        "beats",
        "loop_bars",
        "loop_len",
        "loop_length",
        "dur",
        "duration",
        "len",
        "length",
        "step",
        "div",
        "repeat",
        "rep",
    ];
    const EXPLICIT_TIME_PARAMS: &[&str] = &[
        "attack",
        "decay",
        "release",
        "hold",
        "pre_delay",
        "predelay",
        "lookahead",
        "glide",
        "portamento",
        "size",
        "grain_size",
        "rt60",
        "vibrato_delay",
    ];
    const TIME_PARAM_SUFFIXES: &[&str] = &["_attack", "_decay", "_release", "_delay", "_time"];
    const DELAY_TIME_MODULES: &[&str] = &[
        "delay",
        "pingpongdelay",
        "ping_pong_delay",
        "graindelay",
        "grain_delay",
        "multitapdelay",
        "multitap_delay",
        "tapeeffect",
        "tape_effect",
        "chorus",
        "flanger",
    ];

    let (raw_val, raw_unit) = match expr {
        crate::types::Expression::NumberLiteral {
            value,
            unit: Some(u),
            ..
        } => (*value, u.as_str()),
        crate::types::Expression::MemberAccess {
            object, property, ..
        } => match object.as_ref() {
            crate::types::Expression::NumberLiteral {
                value, unit: None, ..
            } => (*value, property.as_str()),
            _ => return None,
        },
        _ => return None,
    };

    let unit_lower = raw_unit.to_ascii_lowercase();
    let is_bar = matches!(unit_lower.as_str(), "bar" | "bars" | "m" | "measures");
    let is_beat = matches!(unit_lower.as_str(), "beat" | "beats" | "bt" | "bts");
    if !is_bar && !is_beat {
        return None;
    }

    let param_lower = param_name.to_ascii_lowercase();
    if NON_SECONDS_BEAT_PARAMS.contains(&param_lower.as_str()) {
        return None;
    }

    let canonical = crate::audio_engine_bridge::resolve_canonical_module(module_type);
    let resolved_param = crate::audio_engine_bridge::resolve_parameter_name(&canonical, param_name);
    let is_registry_time = crate::audio_engine_bridge::module_registry()
        .get_parameter_definition(&canonical, &resolved_param)
        .is_some_and(|def| {
            matches!(
                def.unit_kind(),
                audio_engine::graph::ParamUnit::Seconds
                    | audio_engine::graph::ParamUnit::Milliseconds
            )
        });
    let mod_lower = canonical.to_ascii_lowercase();
    let is_delay_time = DELAY_TIME_MODULES.contains(&mod_lower.as_str())
        && matches!(param_lower.as_str(), "time" | "delay_time" | "delay");
    let is_known_time_name = EXPLICIT_TIME_PARAMS.contains(&param_lower.as_str())
        || TIME_PARAM_SUFFIXES
            .iter()
            .any(|suf| param_lower.ends_with(suf));

    if !(is_registry_time || is_delay_time || is_known_time_name) {
        return None;
    }

    let safe_bpm = if bpm > 0.0 { bpm } else { FALLBACK_BPM };
    let safe_bpb = if beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        FALLBACK_BPB
    };
    let beats = if is_bar { raw_val * safe_bpb } else { raw_val };
    let secs = beats * (SECONDS_PER_MINUTE / safe_bpm);
    Some(crate::evaluator::values::RuntimeValue::Number(secs))
}

/// Returns `true` if `module_type` is a non-audio sink or analysis tap.
///
/// Routing an instrument into one of these sinks (`VideoOut`, `OscOut`, `DmxOut`, `ShmOut`,
/// `MidiOutput`, `CvOut`, `NetDsp`, `EnvelopeFollower`, `Visualizer`, `LufsMeter`) acts as a
/// parallel tap rather than severing the instrument's default route to `out` (`MasterBus`).
#[must_use]
pub fn is_non_audio_sink_module(module_type: &str) -> bool {
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(module_type);
    matches!(
        canonical.as_str(),
        audio_engine::modules::names::MODULE_VIDEO_OUT
            | audio_engine::modules::names::MODULE_OSC_OUT
            | audio_engine::modules::names::MODULE_DMX_OUT
            | audio_engine::modules::names::MODULE_SHM_OUT
            | audio_engine::modules::names::MODULE_MIDI_OUTPUT
            | audio_engine::modules::names::MODULE_CV_OUT
            | audio_engine::modules::names::MODULE_CV_GATE
            | audio_engine::modules::names::MODULE_NET_DSP
            | audio_engine::modules::names::MODULE_ENVELOPE_FOLLOWER
            | audio_engine::modules::names::MODULE_VISUALIZER
            | audio_engine::modules::names::MODULE_LUFS_METER
            | audio_engine::modules::names::MODULE_TRUE_PEAK_METER
    )
}

/// Materializes a named `Lfo` or `Envelope` node when a `Lfo(...)` or `Adsr(...)` modulator
/// value is assigned to an identifier.
pub fn try_materialize_assigned_modulator(
    callee: &str,
    name: &str,
    val: &RuntimeValue,
    nodes: &mut HashMap<String, AudioNodeConfig>,
) -> bool {
    let mod_type = if callee.eq_ignore_ascii_case(MODULE_LFO) {
        MODULE_LFO
    } else if callee.eq_ignore_ascii_case("adsr") {
        crate::types::constants::MODULE_ENVELOPE
    } else {
        return false;
    };
    let RuntimeValue::Object(fields) = val else {
        return false;
    };
    let params: HashMap<String, serde_json::Value> = fields
        .iter()
        .map(|(k, v)| (k.clone(), v.to_json_val()))
        .collect();
    nodes.insert(
        name.to_string(),
        AudioNodeConfig {
            id: name.to_string(),
            module_type: mod_type.to_string(),
            params,
        },
    );
    true
}

/// Creates (or reuses) the modulator node (`Lfo` or `Envelope`) behind a modulator value used in a cable.
///
/// An `Lfo(...)` or `Adsr(...)` object carries its bound parameters, which become the node's
/// settings; a bare number is a constant `amount`. Identical modulators share one node.
pub fn create_inline_modulator(
    val: &RuntimeValue,
    nodes: &mut HashMap<String, AudioNodeConfig>,
    inline_counter: &mut usize,
) -> String {
    let (mod_type, params): (&str, HashMap<String, serde_json::Value>) = match val {
        RuntimeValue::Object(fields) => {
            let m_type = if fields.contains_key("attack") && !fields.contains_key("rate") {
                crate::types::constants::MODULE_ENVELOPE
            } else {
                MODULE_LFO
            };
            let mapped = fields
                .iter()
                .map(|(name, value)| (name.clone(), value.to_json_val()))
                .collect();
            (m_type, mapped)
        }
        other => (
            MODULE_LFO,
            HashMap::from([(
                PARAM_AMOUNT.to_string(),
                serde_json::Value::from(other.as_f64()),
            )]),
        ),
    };
    if let Some(existing) = nodes.values().find(|node| {
        node.module_type == mod_type
            && node.id.starts_with(INLINE_MODULATOR_PREFIX)
            && node.params == params
    }) {
        return existing.id.clone();
    }
    *inline_counter += 1;
    let mod_id = alloc::format!("{INLINE_MODULATOR_PREFIX}{inline_counter}");
    nodes.insert(
        mod_id.clone(),
        AudioNodeConfig {
            id: mod_id.clone(),
            module_type: mod_type.to_string(),
            params,
        },
    );
    mod_id
}

/// Graph id prefix of modulator nodes created for inline modulator values used in cables.
const INLINE_MODULATOR_PREFIX: &str = "mod_";

/// Returns true if the given (canonical) module type name is a sound generator /
/// instrument — i.e. a node that originates audio rather than merely processing it.
///
/// The comparison is case-insensitive so callers may pass either the canonical
/// (`"PolySynth"`) or lower-cased (`"polysynth"`) spelling.
#[must_use]
pub fn is_generator_module(module_type: &str) -> bool {
    let canonical = crate::audio_engine_bridge::resolve_canonical_module_cow(module_type);
    if matches!(
        canonical.as_ref(),
        crate::types::constants::MODULE_VST3
            | crate::types::constants::MODULE_CLAP
            | audio_engine::modules::names::MODULE_LOOPER
            | audio_engine::modules::names::MODULE_LIVE_LOOPER
            | audio_engine::modules::names::MODULE_AUDIO_CLIP
    ) {
        return true;
    }
    crate::audio_engine_bridge::module_registry().is_generator(canonical.as_ref())
}

/// Filter-shaping constructor arguments that a generator's own port receives when it has one;
/// only a generator lacking that port gets an auto-inserted `LadderFilter` for them.
const NATIVE_FILTER_ARGS: &[&str] = &[PARAM_CUTOFF, PARAM_RES, PARAM_RESONANCE, PARAM_DRIVE, "drv"];

/// Filter-envelope constructor arguments that request a companion `LadderFilter` + `Envelope`
/// when the generator lacks both native `cutoff` and native `filter_env_amount` (e.g. `Wavetable`).
const COMPANION_FILTER_ENV_ARGS: &[&str] = &[
    crate::types::constants::PARAM_FILTER_ENV_AMOUNT,
    "filter_env",
    "env_mod",
    "filter_adsr",
    "filter_attack",
    "filter_hold",
    crate::types::constants::PARAM_FILTER_DECAY,
    "filter_sustain",
    "filter_release",
];

/// Whether constructor argument `arg` asks for an auto-inserted `LadderFilter`.
///
/// `lpf` always does; `cutoff`/`res`/`resonance`/`drive` only when the `module_type` generator
/// has no native port for it, so an instrument's own filter (and its filter envelope) is never
/// clamped by a second, static ladder at the same cutoff.
#[must_use]
pub fn arg_requests_auto_filter(module_type: &str, arg: &str) -> bool {
    arg == PARAM_LPF
        || (NATIVE_FILTER_ARGS.contains(&arg) && !module_exposes_port(module_type, arg))
        || (COMPANION_FILTER_ENV_ARGS.contains(&arg)
            && !module_exposes_port(module_type, PARAM_CUTOFF)
            && !module_exposes_port(
                module_type,
                crate::types::constants::PARAM_FILTER_ENV_AMOUNT,
            ))
}

/// Whether a `module_type` node natively exposes the input port or parameter that `param` resolves to.
#[must_use]
pub fn module_exposes_port(module_type: &str, param: &str) -> bool {
    let port = crate::audio_engine_bridge::resolve_parameter_name(module_type, param);
    let registry = crate::audio_engine_bridge::module_registry();
    registry
        .get_node_definition(module_type)
        .is_some_and(|definition| definition.inputs.iter().any(|input| input.name == port))
        || crate::audio_engine_bridge::resolve_automatable_parameter(module_type, param).is_some()
}

/// Returns true if the user already declared an explicit output level for a node.
///
/// Considers any of the accepted spellings (`gain`, `vol`, `volume`, `level`). Used to avoid
/// overriding an explicit user level with a role-aware default.
#[must_use]
pub fn user_set_level(params: &HashMap<String, serde_json::Value>) -> bool {
    params.keys().any(|k| {
        matches!(
            k.to_ascii_lowercase().as_str(),
            PARAM_GAIN | PARAM_VOL | PARAM_VOLUME | "level"
        )
    })
}

/// Zero-allocation variant of [`find_root_generator`] returning a borrowed slice into `nodes` /
/// `connections` (or `target_id` when no upstream generator is found).
#[must_use]
pub fn find_root_generator_ref<'a>(
    target_id: &'a str,
    nodes: &'a HashMap<String, AudioNodeConfig>,
    connections: &'a [AudioConnection],
) -> &'a str {
    const MAX_STACK_VISITED: usize = 24;
    let mut current = target_id;
    let mut visited = [""; MAX_STACK_VISITED];
    let mut visited_len = 0usize;

    loop {
        if visited[..visited_len].contains(&current) || visited_len >= MAX_STACK_VISITED {
            break;
        }
        visited[visited_len] = current;
        visited_len += 1;

        let upstream = connections.iter().find(|c| {
            c.target_id == current
                && !c.is_modulation
                && c.target_param.is_none()
                && !c.source_id.contains("_send_")
                && !c.source_id.ends_with("_strip")
        });

        if let Some(cfg) = nodes.get(current)
            && (is_generator_module(&cfg.module_type) || cfg.params.contains_key("bus_members"))
        {
            let is_plugin_insert = matches!(
                cfg.module_type.as_str(),
                crate::types::constants::MODULE_VST3 | crate::types::constants::MODULE_CLAP
            ) && upstream.is_some();
            if !is_plugin_insert {
                return current;
            }
        }

        if let Some(conn) = upstream {
            current = conn.source_id.as_str();
        } else {
            break;
        }
    }

    target_id
}

/// Recursively traverses backward through audio connections to find the root sound generator/instrument node.
#[must_use]
pub fn find_root_generator(
    target_id: &str,
    nodes: &HashMap<String, AudioNodeConfig>,
    connections: &[AudioConnection],
) -> String {
    String::from(find_root_generator_ref(target_id, nodes, connections))
}

#[must_use]
fn is_chain_owned_stage_id(start_root: &str, current: &str, target_id: &str) -> bool {
    if target_id.ends_with("_strip") {
        return false;
    }
    let auto_filter_root = alloc::format!("{start_root}{}", super::AUTO_FILTER_SUFFIX);
    let auto_filter_cur = alloc::format!("{current}{}", super::AUTO_FILTER_SUFFIX);
    if target_id == auto_filter_root
        || target_id == auto_filter_cur
        || target_id
            .contains(crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG)
    {
        return true;
    }
    let Some((prefix, digits)) = target_id.rsplit_once('_') else {
        return false;
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if target_id.starts_with(&alloc::format!("{current}_"))
        || target_id.starts_with(&alloc::format!("{start_root}_"))
    {
        return true;
    }
    prefix.rsplit_once('_').is_some_and(|(owner, _)| {
        owner
            .rsplit_once('_')
            .is_some_and(|(_, d)| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
    })
}

/// Traverses forward from `start_id` along its inline audio processing chain (auto-filters or
/// chained insert effects) up to—but not including—any terminal sink, send amplifier, or shared bus.
#[must_use]
pub fn find_chain_tail(
    start_id: &str,
    nodes: &HashMap<String, AudioNodeConfig>,
    connections: &[AudioConnection],
) -> String {
    let start_root = find_root_generator(start_id, nodes, connections);
    let mut current = start_id.to_string();
    let mut visited = hashbrown::HashSet::new();

    while visited.insert(current.clone()) {
        let next_opt = connections
            .iter()
            .find(|c| {
                c.source_id == current
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && !crate::types::constants::is_terminal_node(&c.target_id)
                    && !c.target_id.contains("_send_")
                    && is_chain_owned_stage_id(&start_root, &current, &c.target_id)
                    && !nodes.get(&c.target_id).is_some_and(|n| {
                        is_non_audio_sink_module(&n.module_type)
                            || is_generator_module(&n.module_type)
                            || n.params.contains_key("bus_members")
                            || super::Evaluator::is_anonymous_module_node_id(
                                &c.target_id,
                                &n.module_type,
                            )
                    })
                    && connections
                        .iter()
                        .filter(|inc| {
                            inc.target_id == c.target_id
                                && !inc.is_modulation
                                && inc.target_param.is_none()
                                && !inc.source_id.contains("_send_")
                                && !inc.source_id.ends_with("_strip")
                        })
                        .nth(1)
                        .is_none()
            })
            .map(|c| c.target_id.clone());

        if let Some(next_id) = next_opt {
            current = next_id;
        } else {
            break;
        }
    }

    current
}
