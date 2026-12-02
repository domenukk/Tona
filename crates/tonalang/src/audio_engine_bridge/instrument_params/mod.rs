//! Extended instrument parameter schema, symbol translations, and validation for Track F.6.

use alloc::string::{String, ToString};

use hashbrown::HashMap;

use crate::types::constants::{
    PARAM_ATTACK_CURVE, PARAM_CROSS_FADE, PARAM_DECAY_CURVE, PARAM_FEEDBACK_TENSION,
    PARAM_FILTER_ATTACK, PARAM_FILTER_ATTACK_CURVE, PARAM_FILTER_DECAY, PARAM_FILTER_DECAY_CURVE,
    PARAM_FILTER_ENV_AMOUNT, PARAM_FILTER_KEYTRACK, PARAM_FILTER_RELEASE,
    PARAM_FILTER_RELEASE_CURVE, PARAM_FILTER_SLOPE, PARAM_FILTER_SUSTAIN, PARAM_FILTER_TYPE,
    PARAM_GRAIN_DENSITY, PARAM_GRAIN_SIZE_MS, PARAM_KEYBOARD_PAN, PARAM_LEGATO, PARAM_LOOP_END,
    PARAM_LOOP_START, PARAM_PITCH_SPREAD, PARAM_POS_JITTER, PARAM_PWM_DEPTH, PARAM_PWM_RATE,
    PARAM_RELEASE_CURVE, PARAM_ROUND_ROBIN, PARAM_RR_MODE, PARAM_SAMPLE_OFFSET, PARAM_SUB_LEVEL,
    PARAM_SUB_OCTAVE, PARAM_VEL_CURVE, PARAM_VEL_TO_AMP, PARAM_VEL_TO_ATTACK, PARAM_VEL_TO_CUTOFF,
    PARAM_VEL_TO_FILTER_ENV,
};

/// Canonical extended instrument parameter names added in Track F.6.
pub const EXTENDED_INSTRUMENT_PARAMS: &[&str] = &[
    PARAM_FILTER_TYPE,
    PARAM_FILTER_SLOPE,
    PARAM_FILTER_ENV_AMOUNT,
    PARAM_FILTER_ATTACK,
    "hold",
    "filter_hold",
    PARAM_FILTER_DECAY,
    PARAM_FILTER_SUSTAIN,
    PARAM_FILTER_RELEASE,
    PARAM_FILTER_ATTACK_CURVE,
    PARAM_FILTER_DECAY_CURVE,
    PARAM_FILTER_RELEASE_CURVE,
    PARAM_FILTER_KEYTRACK,
    PARAM_KEYBOARD_PAN,
    PARAM_ATTACK_CURVE,
    PARAM_DECAY_CURVE,
    PARAM_RELEASE_CURVE,
    PARAM_VEL_TO_AMP,
    PARAM_VEL_TO_CUTOFF,
    PARAM_VEL_TO_FILTER_ENV,
    PARAM_VEL_TO_ATTACK,
    PARAM_VEL_CURVE,
    PARAM_SUB_LEVEL,
    PARAM_SUB_OCTAVE,
    PARAM_PWM_RATE,
    PARAM_PWM_DEPTH,
    PARAM_LEGATO,
    PARAM_LOOP_START,
    PARAM_LOOP_END,
    PARAM_CROSS_FADE,
    PARAM_GRAIN_SIZE_MS,
    PARAM_GRAIN_DENSITY,
    PARAM_POS_JITTER,
    PARAM_PITCH_SPREAD,
    PARAM_ROUND_ROBIN,
    PARAM_RR_MODE,
    PARAM_SAMPLE_OFFSET,
    PARAM_FEEDBACK_TENSION,
    "adsr",
    "env",
    "filter_adsr",
    "filter_env",
    "mpe_p_cutoff",
    "mpe_t_cutoff",
    "sc_filter_mode",
    "auto_release",
    "sc_listen",
    "window",
    "custom_table_size",
    "frame_size",
    "spectral_morph",
    "morph",
    "octave",
    "oct",
    "tine_mix",
    "tine",
    "bark",
    "tremolo_rate",
    "tremolo_depth",
    "slop",
    "analog_slop",
    "osc_sync",
    "hard_sync",
    "fm_amount",
    "cross_mod",
    "analog_drift",
    "drift",
    "er_level",
    "early_reflections",
    "rt60",
    "decay_time",
    "head_bump",
    "bump",
    "warmth",
    "bbd_warmth",
];

/// Returns `true` if `key` is a recognized Track F.6 instrument parameter key.
#[must_use]
pub fn is_instrument_param_key(key: &str) -> bool {
    EXTENDED_INSTRUMENT_PARAMS.contains(&key)
}

mod bridge_param_tables;

use self::bridge_param_tables::{
    GRANULAR_BRIDGE_PARAMS, MASTER_BUS_BRIDGE_PARAMS, SAMPLER_BRIDGE_PARAMS,
    SAMPLER_SLICE_LOOP_PARAMS, is_valid_dirt_or_mod_bridge_param,
    is_valid_eq_or_dynamics_bridge_param, is_valid_per_generator_bridge_param, word_list_contains,
};

/// Returns `true` when `param` is a valid bridge/evaluator parameter for `canonical_module`
/// (excluding Appendix B removed spellings `cut`, `dec`, `att`, `sus`, `rel`, `vol`, `level`).
#[must_use]
pub fn is_valid_bridge_param_for_module(canonical_module: &str, param: &str) -> bool {
    let p_str = param.trim().to_ascii_lowercase();
    let p = p_str.as_str();
    if crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
        .iter()
        .any(|&(r, _)| r == p)
    {
        return false;
    }
    if canonical_module.eq_ignore_ascii_case("Convolution") && matches!(p, "ir" | "ir_path") {
        return true;
    }
    if matches!(
        p,
        "gain"
            | "gain_db"
            | "volume_db"
            | "pan"
            | "mix"
            | "mute"
            | "muted"
            | "solo"
            | "soloed"
            | "bypass"
            | "arm"
            | "armed"
            | "color"
            | "bus_members"
            | "send_level"
    ) {
        return true;
    }
    let m_str = canonical_module.to_ascii_lowercase();
    let m = m_str.as_str();
    if m == "sandboxedvst3" || m == "clap" {
        return super::is_plugin_param_key(p)
            || p == tona_studio_protocol::tonarack_patch::PARAM_PATCH
            || tona_studio_protocol::tonarack_patch::split_tonarack_node_param(p).is_some()
            || p.starts_with("macro_")
            || matches!(p, "plugin_path" | "param_mod_id" | "param_id")
            || audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(p)
                .is_some();
    }
    if m == "masterbus" {
        return word_list_contains(MASTER_BUS_BRIDGE_PARAMS, p);
    }
    if m == "videoout" {
        const VIDEO_OUT_PARAMS: &str = "scene palette preset style preset_id target_scene scene_b morph_target next_scene blend_scene scene_mix crossfade scene_blend morph_mix blend transition transition_mode morph_style blend_mode spectrum spectrum_mode scope scope_mode theme color_theme hue hue_shift mirror mirror_mode bloom bloom_intensity glow kaleidoscope kaleido reactivity shake camera_shake zoom rotation aberration vignette speed contrast strobe morph shape_morph geometry_morph width height fps shader sdf pixel_shader sdf_shader shader_wgsl custom_wgsl custom_hooks_tmpl custom_has_2d custom_has_sdf";
        return word_list_contains(VIDEO_OUT_PARAMS, p);
    }
    if matches!(m, "reverb" | "spring" | "shimmer" | "convolution") {
        return matches!(
            p,
            "room"
                | "room_size"
                | "damp"
                | "damping"
                | "predelay"
                | "pre_delay"
                | "mode"
                | "type"
                | "width"
                | "wid"
                | "size"
                | "decay"
                | "rt60"
                | "decay_time"
                | "er_level"
                | "early"
                | "early_reflections"
                | "mod_rate"
                | "mod_depth"
                | "low_rt60_mult"
                | "high_damping_hz"
                | "tension"
                | "shimmer"
                | "mix"
                | "tone"
                | "sample"
                | "path"
        );
    }
    if matches!(m, "tapeeffect" | "tapeloop") {
        const TAPE_PARAMS: &str = "time feedback fb damp damping mix width wid rate flutter flutter_rate flutter_depth wow wow_rate wow_depth drive drv sat warmth saturation tone bias head_bump bump oversample crackle mode type sync";
        return word_list_contains(TAPE_PARAMS, p);
    }
    if matches!(
        m,
        "delay" | "pingpongdelay" | "graindelay" | "multitapdelay"
    ) {
        const DELAY_PARAMS: &str = "time feedback fb damp damping mix width wid spread spray size density pitch jitter window mode type ping_pong sync rate drive drv tone saturation bias";
        return word_list_contains(DELAY_PARAMS, p);
    }
    if matches!(
        m,
        "ladderfilter"
            | "zdffilter"
            | "lowpass"
            | "highpass"
            | "filterselection"
            | "sallenkey"
            | "formant"
            | "comb"
            | "djfilter"
    ) {
        const FILTER_PARAMS: &str = "cutoff freq frequency res resonance q drive drv type filter_type mode slope morph oversample oversample_mode bass_comp vowel";
        return word_list_contains(FILTER_PARAMS, p);
    }
    if let Some(valid) = is_valid_eq_or_dynamics_bridge_param(m, p) {
        return valid;
    }
    if let Some(valid) = is_valid_dirt_or_mod_bridge_param(m, p) {
        return valid;
    }
    if matches!(m, "sampler" | "audioclip" | "warp") {
        return word_list_contains(SAMPLER_BRIDGE_PARAMS, p)
            || word_list_contains(SAMPLER_SLICE_LOOP_PARAMS, p);
    }
    if m == "granular" {
        return word_list_contains(GRANULAR_BRIDGE_PARAMS, p);
    }
    if matches!(m, "livelooper" | "looper") {
        const LOOPER_PARAMS: &str = "sample path file bars beats dur duration speed pitch transpose reverse loop loop_mode loop_start loop_end loop_len loop_length loop_bars layers quantize overdub record play feedback fb fade_in fade_out cross_fade start end volume in channel";
        return word_list_contains(LOOPER_PARAMS, p);
    }
    if m == "audioin" {
        const AUDIO_IN_PARAMS: &str = "in channel input device monitor latency volume";
        return word_list_contains(AUDIO_IN_PARAMS, p);
    }
    if m == "voice" || m == "vocal" {
        return matches!(
            p,
            "voice"
                | "model"
                | "vowel"
                | "phrase"
                | "text"
                | "lyrics"
                | "lines"
                | "pitch"
                | "legato"
                | "phrase_mode"
                | "slice"
                | "slices"
                | "bars"
                | "line_dur"
                | "line_duration"
                | "dur"
                | "formant"
                | "formant_scale"
                | "breath"
                | "breathiness"
                | "vibrato"
                | "vibrato_rate"
                | "vibrato_depth"
                | "vibrato_delay"
                | "timbre"
                | "attack"
                | "decay"
                | "sustain"
                | "release"
                | "cutoff"
                | "res"
                | "resonance"
                | "drive"
                | "drv"
                | "lpf"
                | "hpf"
                | "filter_type"
        );
    }
    if matches!(m, "pitchlock" | "pitchshifter" | "vocoder") {
        return matches!(
            p,
            "formant"
                | "formant_preserve"
                | "formant_scale"
                | "pitch"
                | "semitones"
                | "cents"
                | "speed"
                | "amount"
                | "spread"
                | "dry"
                | "chord"
                | "root"
                | "scale"
                | "transpose"
                | "mode"
                | "type"
                | "reference_pitch"
                | "base_pitch"
                | "window"
                | "mix"
                | "attack"
                | "decay"
                | "sustain"
                | "release"
                | "cutoff"
                | "res"
                | "bands"
        );
    }
    if is_valid_per_generator_bridge_param(m, p) {
        return true;
    }
    if super::is_control_or_utility_module(canonical_module) {
        return matches!(
            p,
            "rate"
                | "freq"
                | "frequency"
                | "depth"
                | "amount"
                | "shape"
                | "wave"
                | "waveform"
                | "phase"
                | "sync"
                | "offset"
                | "bipolar"
                | "attack"
                | "hold"
                | "decay"
                | "sustain"
                | "release"
                | "loop_mode"
                | "channel"
                | "cc"
                | "cc_number"
                | "mode"
                | "type"
                | "scheme"
                | "chord_type"
                | "curve"
                | "crossfader_curve"
                | "crossfader"
                | "master_volume"
                | "factor_param"
                | "oversample_mode"
                | "min_voltage"
                | "max_voltage"
                | "target"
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
                | "in"
        );
    }
    false
}

/// Encodes a filter topology symbol/string (`#svf_lp`, `#diode`, `#sallen_key_lp`, `#ladder24`, `#svf_morph`, etc.)
/// into its canonical `PolySynth` / `ZdfFilter` float selector ID.
#[must_use]
pub fn encode_filter_type_id(symbol: &str) -> Option<f32> {
    let lower = symbol.trim().trim_start_matches('#').to_ascii_lowercase();
    match lower.as_str() {
        "lp" | "lpf" | "lowpass" | "low_pass" | "svf" | "svf_lp" => Some(0.0),
        "hp" | "hpf" | "highpass" | "high_pass" | "svf_hp" => Some(1.0),
        "bp" | "bpf" | "bandpass" | "band_pass" | "svf_bp" => Some(2.0),
        "notch" | "band_reject" | "brf" | "svf_notch" => Some(3.0),
        "ladder12" | "ladder_12" | "ladder_2p" | "lp12" => Some(4.0),
        "ladder" | "ladder18" | "ladder_18" | "ladder_3p" | "lp18" | "ladder24" | "ladder_24"
        | "ladder_4p" | "lp24" => Some(5.0),
        "sallen_key" | "sallen_key_lp" => Some(6.0),
        "sallen_key_hp" => Some(7.0),
        "diode" | "diode_ladder" | "diode_lp" | "acid" => Some(8.0),
        "svf_morph" | "morph" => Some(9.0),
        _ => None,
    }
}

/// Returns `true` when `canonical_module` is a standalone filter node whose `type:` / `filter_type:`
/// selects a filter topology (`LowPass`, `HighPass`, `LadderFilter`, `ZdfFilter`).
#[must_use]
pub fn is_filter_topology_module(canonical_module: &str) -> bool {
    matches!(
        canonical_module,
        "LowPass" | "HighPass" | "LadderFilter" | "ZdfFilter"
    )
}

/// Resolves a filter `type:` / `filter_type:` / `mode:` symbol on a standalone filter module
/// (`LowPass`, `HighPass`, `LadderFilter`, `ZdfFilter`) into the target `(canonical_module, filter_type_index)`.
///
/// - `#ladder` / `#ladder24` on `.lpf` / `LadderFilter` -> `("LadderFilter", 0.0)` (`LowPass24`)
/// - `#ladder12` / `#lp12` -> `("LadderFilter", 4.0)` (`LowPass12`)
/// - `#ladder18` / `#lp18` -> `("LadderFilter", 5.0)` (`LowPass18`)
/// - `#diode` / `#acid` -> `("ZdfFilter", 8.0)` (`DiodeLadder`)
/// - `#sallen_key` / `#sallen_key_lp` -> `("ZdfFilter", 6.0)` (LP, or `7.0` `#sallen_key_hp` on `HighPass`)
/// - `#svf` -> `("ZdfFilter", 0.0)` (`SvfLowpass`, or `1.0` `SvfHighpass` on `HighPass`)
#[must_use]
pub fn resolve_filter_topology_for_module(
    base_canonical_module: &str,
    symbol: &str,
) -> Option<(&'static str, f32)> {
    let family =
        super::module_resolution::FilterResponseFamily::from_stage_name(base_canonical_module);
    super::module_resolution::resolve_filter_topology_with_family(
        base_canonical_module,
        family,
        symbol,
    )
}

/// Encodes a round-robin mode symbol/string (`#cycle`, `#random`, `#no_repeat`) into its
/// canonical engine float selector ID.
#[must_use]
pub fn encode_round_robin_mode_id(symbol: &str) -> Option<f32> {
    let lower = symbol.trim().trim_start_matches('#').to_ascii_lowercase();
    match lower.as_str() {
        "sequential" | "seq" | "cycle" => Some(0.0),
        "random" | "rand" | "rng" => Some(1.0),
        "true_random" | "urn" | "no_repeat" => Some(2.0),
        _ => None,
    }
}

/// Encodes a `Warp` algorithm mode symbol (`#beats`, `#tones`, `#texture`, `#complex`) into its
/// canonical engine float selector ID.
#[must_use]
pub fn encode_warp_mode_id(symbol: &str) -> Option<f32> {
    let lower = symbol.trim().trim_start_matches('#').to_ascii_lowercase();
    match lower.as_str() {
        "beats" | "beat" | "drums" => Some(0.0),
        "tones" | "tone" | "melodic" => Some(1.0),
        "texture" | "complex_pro" | "ambient" | "grain" => Some(2.0),
        "complex" | "hermite" | "master" => Some(3.0),
        _ => None,
    }
}

/// Encodes a `Warp` Beats transient loop mode symbol (`#off`, `#forward`, `#alternate`) into its
/// canonical engine float selector ID.
#[must_use]
pub fn encode_transient_loop_mode_id(symbol: &str) -> Option<f32> {
    let lower = symbol.trim().trim_start_matches('#').to_ascii_lowercase();
    match lower.as_str() {
        "off" | "none" | "oneshot" | "one_shot" => Some(0.0),
        "forward" | "fwd" | "loop" => Some(1.0),
        "alternate" | "pingpong" | "ping_pong" | "back_and_forth" => Some(2.0),
        _ => None,
    }
}

/// Resolves a symbolic `#tag` or alias for `(module_name, param_name)` via
/// [`audio_engine::graph::ParameterDefinition::resolve_enum_tag`] on the shared registry.
#[must_use]
pub fn resolve_registry_enum_tag(module_name: &str, param_name: &str, symbol: &str) -> Option<f32> {
    let reg = super::module_registry();
    let resolved = reg.resolve_parameter_name(module_name, param_name);
    reg.get_parameter_definition(module_name, param_name)
        .or_else(|| reg.get_parameter_definition(module_name, &resolved))?
        .resolve_enum_tag(symbol)
}

/// Encodes `SPEC.md` `Distortion` waveshaper mode aliases (`#fold`, `#clip`, `#warm`, `#bitcrusher`)
/// into `DistortionNode`'s canonical mode selector indices.
#[must_use]
pub fn encode_distortion_mode_alias(symbol: &str) -> Option<f32> {
    const DIST_MODE_FOLDBACK: f32 = 2.0;
    const DIST_MODE_BITCRUSH: f32 = 3.0;
    const DIST_MODE_HARD_CLIP: f32 = 5.0;
    const DIST_MODE_TUBE_WARM: f32 = 8.0;
    let lower = symbol
        .trim()
        .trim_start_matches(['#', ':'])
        .to_ascii_lowercase();
    match lower.as_str() {
        "fold" | "wavefolder" | "foldback" => Some(DIST_MODE_FOLDBACK),
        "bitcrusher" | "bitcrush" | "crush" | "gritty_12bit" | "12bit" => Some(DIST_MODE_BITCRUSH),
        "clip" | "hard_clip" => Some(DIST_MODE_HARD_CLIP),
        "warm" | "tape" => Some(DIST_MODE_TUBE_WARM),
        _ => None,
    }
}

#[cfg(any(not(feature = "all_modules"), test))]
const OVERSAMPLE_MODE_IIR: f32 = 0.0;
#[cfg(any(not(feature = "all_modules"), test))]
const OVERSAMPLE_MODE_FIR: f32 = 1.0;
#[cfg(any(not(feature = "all_modules"), test))]
const OVERSAMPLE_FACTOR_2X: f32 = 0.0;
#[cfg(any(not(feature = "all_modules"), test))]
const OVERSAMPLE_FACTOR_4X: f32 = 1.0;
#[cfg(any(not(feature = "all_modules"), test))]
const OVERSAMPLE_FACTOR_8X: f32 = 2.0;

#[cfg(any(not(feature = "all_modules"), test))]
fn matches_enum_tag_candidate(candidate: &str, cleaned: &str) -> bool {
    candidate.eq_ignore_ascii_case(cleaned)
        || audio_engine::modules::registry::eq_ident_normalized(candidate, cleaned)
}

#[cfg(any(not(feature = "all_modules"), test))]
fn encode_oversample_mode_id_fallback(symbol: &str) -> Option<f32> {
    let cleaned = symbol.trim().trim_start_matches(['#', ':']).trim();
    if cleaned.is_empty() {
        return None;
    }
    if ["iir", "min_phase", "minimum_phase", "hiir"]
        .iter()
        .any(|c| matches_enum_tag_candidate(c, cleaned))
    {
        Some(OVERSAMPLE_MODE_IIR)
    } else if ["fir", "linear_phase", "linear"]
        .iter()
        .any(|c| matches_enum_tag_candidate(c, cleaned))
    {
        Some(OVERSAMPLE_MODE_FIR)
    } else {
        None
    }
}

#[cfg(any(not(feature = "all_modules"), test))]
fn encode_oversample_factor_id_fallback(symbol: &str) -> Option<f32> {
    let cleaned = symbol.trim().trim_start_matches(['#', ':']).trim();
    if cleaned.is_empty() {
        return None;
    }
    if ["2x", "x2"]
        .iter()
        .any(|c| matches_enum_tag_candidate(c, cleaned))
    {
        Some(OVERSAMPLE_FACTOR_2X)
    } else if ["4x", "x4"]
        .iter()
        .any(|c| matches_enum_tag_candidate(c, cleaned))
    {
        Some(OVERSAMPLE_FACTOR_4X)
    } else if ["8x", "x8"]
        .iter()
        .any(|c| matches_enum_tag_candidate(c, cleaned))
    {
        Some(OVERSAMPLE_FACTOR_8X)
    } else {
        None
    }
}

/// Encodes an oversampling phase mode symbol (`#iir`, `#fir`) via
/// [`audio_engine::graph::ParameterDefinition::resolve_enum_tag`].
#[must_use]
pub fn encode_oversample_mode_id(symbol: &str) -> Option<f32> {
    #[cfg(all(feature = "std", feature = "all_modules"))]
    {
        use std::sync::OnceLock;
        static DEF: OnceLock<audio_engine::graph::ParameterDefinition> = OnceLock::new();
        DEF.get_or_init(|| {
            audio_engine::graph::ParameterDefinition::new(
                "oversample_mode",
                "Oversample Mode",
                0.0,
                1.0,
                0.0,
            )
            .with_param_enum::<audio_engine::modules::oversample::OversampleMode>()
        })
        .resolve_enum_tag(symbol)
    }
    #[cfg(all(not(feature = "std"), feature = "all_modules"))]
    {
        audio_engine::graph::ParameterDefinition::new(
            "oversample_mode",
            "Oversample Mode",
            0.0,
            1.0,
            0.0,
        )
        .with_param_enum::<audio_engine::modules::oversample::OversampleMode>()
        .resolve_enum_tag(symbol)
    }
    #[cfg(not(feature = "all_modules"))]
    {
        encode_oversample_mode_id_fallback(symbol)
    }
}

/// Encodes an oversampling factor symbol (`#2x`, `#4x`, `#8x`) via
/// [`audio_engine::graph::ParameterDefinition::resolve_enum_tag`].
#[must_use]
pub fn encode_oversample_factor_id(symbol: &str) -> Option<f32> {
    #[cfg(all(feature = "std", feature = "all_modules"))]
    {
        use std::sync::OnceLock;
        static DEF: OnceLock<audio_engine::graph::ParameterDefinition> = OnceLock::new();
        DEF.get_or_init(|| {
            audio_engine::graph::ParameterDefinition::new("factor_param", "Factor", 0.0, 2.0, 0.0)
                .with_param_enum::<audio_engine::modules::oversample::OversampleFactor>()
        })
        .resolve_enum_tag(symbol)
    }
    #[cfg(all(not(feature = "std"), feature = "all_modules"))]
    {
        audio_engine::graph::ParameterDefinition::new("factor_param", "Factor", 0.0, 2.0, 0.0)
            .with_param_enum::<audio_engine::modules::oversample::OversampleFactor>()
            .resolve_enum_tag(symbol)
    }
    #[cfg(not(feature = "all_modules"))]
    {
        encode_oversample_factor_id_fallback(symbol)
    }
}

/// Encodes a sidechain detector filter mode symbol (`#hp`, `#bp`) into its canonical engine float ID.
#[must_use]
pub fn encode_sc_filter_mode_id(symbol: &str) -> Option<f32> {
    let lower = symbol.trim().trim_start_matches('#').to_ascii_lowercase();
    match lower.as_str() {
        "hp" | "hpf" | "highpass" | "high_pass" => Some(0.0),
        "bp" | "bpf" | "bandpass" | "band_pass" => Some(1.0),
        _ => None,
    }
}

/// Encodes an envelope loop mode symbol (`#oneshot`, `#ad`, `#ahd`) via
/// [`audio_engine::graph::ParameterDefinition::resolve_enum_tag`].
#[must_use]
pub fn encode_envelope_loop_mode_id(symbol: &str) -> Option<f32> {
    resolve_registry_enum_tag(
        audio_engine::modules::names::MODULE_ENVELOPE,
        "loop_mode",
        symbol,
    )
}

/// Encodes a wavetable windowing function symbol (`#rect`, `#hann`, `#blackman`, `#hamming`) via
/// [`audio_engine::graph::ParameterDefinition::resolve_enum_tag`].
#[must_use]
pub fn encode_wavetable_window_id(symbol: &str) -> Option<f32> {
    resolve_registry_enum_tag(
        audio_engine::modules::names::MODULE_WAVETABLE,
        "window",
        symbol,
    )
}

/// Translates string/symbol values for extended instrument and DSP module parameters.
///
/// Supports `filter_type`, `rr_mode`, `warp_mode`, `transient_loop_mode`, `oversample_mode`,
/// `sc_filter_mode`, `loop_mode`, `window`, `spectral_morph`, etc. Returns `true` if handled.
pub fn apply_extended_instrument_string_param(
    parameters: &mut HashMap<String, f32>,
    p_key: &str,
    s: &str,
) -> bool {
    let lower = s.trim().trim_start_matches('#').to_ascii_lowercase();
    match p_key {
        PARAM_FILTER_TYPE => {
            let Some(mode_val) = encode_filter_type_id(&lower) else {
                return false;
            };
            parameters.insert(PARAM_FILTER_TYPE.to_string(), mode_val);
            parameters.insert("mode".to_string(), mode_val);
            true
        }
        PARAM_RR_MODE | PARAM_ROUND_ROBIN => {
            let Some(rr_val) = encode_round_robin_mode_id(&lower) else {
                return false;
            };
            parameters.insert(p_key.to_string(), rr_val);
            true
        }
        "warp_mode" => {
            let Some(w_val) = encode_warp_mode_id(&lower) else {
                return false;
            };
            parameters.insert("warp_mode".to_string(), w_val);
            true
        }
        "transient_loop_mode" => {
            let Some(t_val) = encode_transient_loop_mode_id(&lower) else {
                return false;
            };
            parameters.insert("transient_loop_mode".to_string(), t_val);
            true
        }
        "oversample_mode" => {
            let Some(os_val) = encode_oversample_mode_id(s) else {
                return false;
            };
            parameters.insert("oversample_mode".to_string(), os_val);
            true
        }
        "factor_param" => {
            let Some(f_val) = encode_oversample_factor_id(s) else {
                return false;
            };
            parameters.insert("factor_param".to_string(), f_val);
            true
        }
        "sc_filter_mode" => {
            let Some(sc_val) = encode_sc_filter_mode_id(&lower) else {
                return false;
            };
            parameters.insert("sc_filter_mode".to_string(), sc_val);
            true
        }
        "loop_mode" => {
            let Some(l_val) = encode_envelope_loop_mode_id(s) else {
                return false;
            };
            parameters.insert("loop_mode".to_string(), l_val);
            true
        }
        "window" => {
            let Some(win_val) = encode_wavetable_window_id(s) else {
                return false;
            };
            parameters.insert("window".to_string(), win_val);
            true
        }
        "spectral_morph" | "morph" => {
            if lower == "spectral" || lower == "true" || lower == "on" {
                parameters.insert("spectral_morph".to_string(), 1.0);
                true
            } else if lower == "linear" || lower == "false" || lower == "off" {
                parameters.insert("spectral_morph".to_string(), 0.0);
                true
            } else {
                false
            }
        }
        PARAM_LEGATO | "sc_listen" | "auto_release" => {
            let b = matches!(
                lower.as_str(),
                "true" | "on" | "yes" | "1" | "legato" | "auto"
            );
            parameters.insert(p_key.to_string(), if b { 1.0 } else { 0.0 });
            true
        }
        "vowel" => {
            let vowel_pos = match lower.as_str() {
                "a" | "ah" | "aah" => Some(0.0_f32),
                "e" | "eh" => Some(0.25_f32),
                "i" | "ee" | "iy" => Some(0.50_f32),
                "o" | "oh" => Some(0.75_f32),
                "u" | "oo" | "ooh" | "uw" => Some(1.0_f32),
                _ => None,
            };
            let Some(v_val) = vowel_pos else {
                return false;
            };
            parameters.insert("vowel".to_string(), v_val);
            true
        }
        "detection_mode" | "det_mode" => {
            let mode_val = match lower.as_str() {
                "peak" => Some(0.0_f32),
                "rms" => Some(1.0_f32),
                _ => None,
            };
            let Some(m_val) = mode_val else {
                return false;
            };
            parameters.insert("detection_mode".to_string(), m_val);
            true
        }
        "material" | "mat" => {
            let Some(m_val) = resolve_registry_enum_tag("ModalSynth", "material", s) else {
                return false;
            };
            parameters.insert("material".to_string(), m_val);
            true
        }
        _ => false,
    }
}

/// Maps `ModalSynth` / `Granular` bridge shorthand parameter names onto canonical engine ports,
/// and scales `ModalSynth` `decay` / `release` SI durations onto `[0.0, 0.995]` `damping`.
#[must_use]
pub(crate) fn resolve_granular_or_modal_alias(
    canonical_module: &str,
    param_name: &str,
) -> Option<&'static str> {
    match (canonical_module, param_name) {
        ("ModalSynth", "decay" | "release") => Some("damping"),
        ("ModalSynth", "mat") => Some("material"),
        ("Granular", "grain_size" | "grain_size_ms") => Some("size"),
        ("Granular", "grain_density" | "grain_rate") => Some("density"),
        ("Granular", "pos_jitter" | "jitter" | "grain_jitter") => Some("spray"),
        ("Granular", "pitch_spread") => Some("pitch_spray"),
        ("Granular", "grain_pos") => Some("position"),
        ("Granular", "grain_pitch" | "pitch_shift" | "pitch_offset" | "transpose") => Some("pitch"),
        ("Granular", "grain_spread") => Some("pan_spray"),
        ("Granular", "window" | "grain_window") => Some("envelope"),
        ("Granular", "reverse") => Some("reverse_prob"),
        ("Granular", "grains") => Some("max_grains"),
        _ => None,
    }
}

#[must_use]
pub(crate) fn scale_modal_decay_to_damping(decay: f64) -> f64 {
    const MODAL_DECAY_KNEE: f64 = 0.6;
    const MODAL_DECAY_SPAN: f64 = 0.395;
    const MODAL_DECAY_RATE: f64 = 1.2;
    const MAX_MODAL_DAMPING: f64 = 0.995;
    let d = decay.max(0.0);
    if d <= MODAL_DECAY_KNEE {
        d
    } else {
        (MODAL_DECAY_KNEE
            + MODAL_DECAY_SPAN * (1.0 - libm::exp(-MODAL_DECAY_RATE * (d - MODAL_DECAY_KNEE))))
        .clamp(0.0, MAX_MODAL_DAMPING)
    }
}

#[cfg(all(test, feature = "all_modules"))]
mod tests {
    use super::{
        encode_oversample_factor_id, encode_oversample_factor_id_fallback,
        encode_oversample_mode_id, encode_oversample_mode_id_fallback,
    };

    #[test]
    fn oversample_fallback_matches_param_enum_ssot() {
        for tag in [
            "#iir",
            "iir",
            ":IIR",
            "#min_phase",
            "min-phase",
            "minimum_phase",
            "#hiir",
            "#fir",
            "fir",
            "#linear_phase",
            "linear-phase",
            "linear",
            "",
            "#",
            "#unknown",
        ] {
            assert_eq!(
                encode_oversample_mode_id_fallback(tag),
                encode_oversample_mode_id(tag),
                "oversample mode parity mismatch for '{tag}'"
            );
        }
        assert_eq!(encode_oversample_mode_id("#iir"), Some(0.0));
        assert_eq!(encode_oversample_mode_id("#fir"), Some(1.0));

        for tag in [
            "#2x", "2x", "#x2", "X2", "#4x", "4x", "#x4", "#8x", "8x", "#x8", "", "#", "#16x",
        ] {
            assert_eq!(
                encode_oversample_factor_id_fallback(tag),
                encode_oversample_factor_id(tag),
                "oversample factor parity mismatch for '{tag}'"
            );
        }
        assert_eq!(encode_oversample_factor_id("#2x"), Some(0.0));
        assert_eq!(encode_oversample_factor_id("#4x"), Some(1.0));
        assert_eq!(encode_oversample_factor_id("#8x"), Some(2.0));
    }
}
