//! Numeric bounds lookup, allowed `#tag` enumeration, and surgical value/tag scrubbing (`VS.1.1`, `M0.6`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{SUPPORTED_SCALES, infer_parameter_bounds};
use crate::{
    audio_engine_bridge::{module_registry, resolve_canonical_module},
    lens::{SurgicalEditResult, apply_surgical_replacement},
    theory::parse_note,
};

const DB_MIN_LINEAR_GAIN_FLOOR: f64 = -48.0;
const DB_LOG10_SCALE: f64 = 20.0;
const DB_SCRUB_STEP: f64 = 0.5;
const DB_UNITY_DEFAULT: f64 = 0.0;
const CANONICAL_FILTER_TOPOLOGY_TAGS: &[&str] = &[
    "#svf",
    "#ladder",
    "#ladder12",
    "#ladder18",
    "#ladder24",
    "#diode",
    "#sallen_key",
    "#sallen_key_lp",
    "#sallen_key_hp",
    "#morph",
];

const VIBE_FILTER_DRIVE_MIN: f64 = 0.0;
const VIBE_FILTER_DRIVE_MAX: f64 = 10.0;
const VIBE_FILTER_DRIVE_STEP: f64 = 0.05;
const VIBE_FILTER_DRIVE_DEFAULT: f64 = 0.0;

const DRUM_PITCH_MIN_HZ: f64 = 30.0;
const DRUM_PITCH_MAX_HZ: f64 = 1200.0;
const DRUM_PITCH_STEP_HZ: f64 = 1.0;
const DRUM_PITCH_DEFAULT_HZ: f64 = 180.0;
const DRUM_DECAY_MIN_MS: f64 = 10.0;
const DRUM_DECAY_MAX_MS: f64 = 2000.0;
const DRUM_DECAY_STEP_MS: f64 = 5.0;
const DRUM_DECAY_DEFAULT_MS: f64 = 180.0;
const NORMALIZED_HZ_REGISTRY_CAP: f64 = 20.0;
const NORMALIZED_MS_REGISTRY_CAP: f64 = 2.0;

#[must_use]
pub(super) fn query_numeric_bounds(
    module_name: &str,
    param_name: &str,
    unit: Option<&str>,
    current_value: f64,
) -> (f64, f64, f64, f64) {
    const LFO_RATE_MIN_HZ: f64 = 0.05;
    const LFO_RATE_MAX_HZ: f64 = 20.0;
    const LFO_RATE_STEP_HZ: f64 = 0.5;
    const LFO_RATE_DEFAULT_HZ: f64 = 1.0;

    let p_lower = param_name.to_ascii_lowercase();
    if unit.is_some_and(|u| u.eq_ignore_ascii_case("hz"))
        && (p_lower == "rate" || p_lower.ends_with("_rate"))
    {
        return (
            LFO_RATE_MIN_HZ,
            LFO_RATE_MAX_HZ,
            LFO_RATE_STEP_HZ,
            LFO_RATE_DEFAULT_HZ,
        );
    }

    // 1. Check ModuleRegistry cached metadata in O(1) without heap-allocating a GraphNode
    if !module_name.is_empty() {
        let registry = module_registry();
        let canonical = resolve_canonical_module(module_name);
        if matches!(p_lower.as_str(), "drive" | "drv")
            && (canonical == crate::types::constants::MODULE_LADDER_FILTER
                || crate::evaluator::routing_graph::is_generator_module(&canonical)
                || registry.is_generator(&canonical)
                || (registry.is_registered(&canonical)
                    && registry
                        .get_parameter_definition(
                            &canonical,
                            crate::evaluator::constants::PARAM_DRIVE,
                        )
                        .is_none_or(|d| {
                            !d.name
                                .eq_ignore_ascii_case(crate::evaluator::constants::PARAM_DRIVE)
                        })))
        {
            return (
                VIBE_FILTER_DRIVE_MIN,
                VIBE_FILTER_DRIVE_MAX,
                VIBE_FILTER_DRIVE_STEP,
                VIBE_FILTER_DRIVE_DEFAULT,
            );
        }
        if registry.is_registered(&canonical) {
            let lookup_param = if p_lower == "drv" {
                crate::evaluator::constants::PARAM_DRIVE
            } else {
                param_name
            };
            let target_param =
                crate::audio_engine_bridge::resolve_parameter_name(&canonical, lookup_param);
            let matched_param_def = registry.get_parameter_definition(&canonical, &target_param);
            let matched_name = matched_param_def
                .as_ref()
                .map(|p| p.name.clone())
                .or_else(|| {
                    registry.get_node_definition(&canonical).and_then(|def| {
                        def.inputs
                            .iter()
                            .find(|i| i.name.eq_ignore_ascii_case(&target_param))
                            .map(|i| i.name.clone())
                    })
                });
            if let Some(matched) = matched_name {
                let (min_v, max_v, def_v) = if let Some(ref p) = matched_param_def
                    && (p.max - p.min).abs() > 1e-6
                {
                    (f64::from(p.min), f64::from(p.max), f64::from(p.default))
                } else {
                    let (mi, ma, de, _, _) = infer_parameter_bounds(&canonical, &matched, unit);
                    (mi, ma, de)
                };
                if unit.is_some_and(|u| u.eq_ignore_ascii_case("db"))
                    && min_v >= 0.0
                    && max_v > 0.0
                    && (crate::audio_engine_bridge::is_linear_amplitude_param(&canonical, &matched)
                        || crate::audio_engine_bridge::is_linear_amplitude_param(
                            &canonical, param_name,
                        ))
                {
                    let max_db = DB_LOG10_SCALE * max_v.log10();
                    let def_db = if def_v > 0.0 {
                        (DB_LOG10_SCALE * def_v.log10()).clamp(DB_MIN_LINEAR_GAIN_FLOOR, max_db)
                    } else {
                        DB_UNITY_DEFAULT
                    };
                    return (DB_MIN_LINEAR_GAIN_FLOOR, max_db, DB_SCRUB_STEP, def_db);
                }
                if unit.is_some_and(|u| u.eq_ignore_ascii_case("hz"))
                    && max_v <= NORMALIZED_HZ_REGISTRY_CAP
                {
                    if canonical == audio_engine::modules::names::MODULE_DRUM_MACHINE
                        && matches!(p_lower.as_str(), "pitch" | "tune")
                    {
                        let max_hz = (current_value * 1.5).max(DRUM_PITCH_MAX_HZ);
                        return (
                            DRUM_PITCH_MIN_HZ,
                            max_hz,
                            DRUM_PITCH_STEP_HZ,
                            DRUM_PITCH_DEFAULT_HZ,
                        );
                    }
                    // Fall through to physical Hz bounds below instead of clamping to normalized 0..1.5
                } else if unit.is_some_and(|u| u.eq_ignore_ascii_case("ms"))
                    && max_v <= NORMALIZED_MS_REGISTRY_CAP
                {
                    let max_ms = (current_value * 2.0).max(DRUM_DECAY_MAX_MS);
                    return (
                        DRUM_DECAY_MIN_MS,
                        max_ms,
                        DRUM_DECAY_STEP_MS,
                        DRUM_DECAY_DEFAULT_MS,
                    );
                } else if unit.is_some_and(|u| {
                    matches!(u.to_ascii_lowercase().as_str(), "s" | "sec" | "secs")
                }) && max_v <= 1.0
                    && current_value > 1.0
                {
                    // Fall through to physical seconds bounds below
                } else {
                    let span = (max_v - min_v).abs().max(1.0);
                    let step = if span <= 2.0 {
                        0.01
                    } else if span <= 100.0 {
                        0.5
                    } else {
                        1.0
                    };
                    if unit.is_some_and(|u| u.eq_ignore_ascii_case("khz")) && max_v >= 1000.0 {
                        return (min_v / 1000.0, max_v / 1000.0, 0.05, def_v / 1000.0);
                    }
                    return (min_v, max_v, step, def_v);
                }
            }
        }
    }

    // 2. Unit-based or canonical parameter bounds
    if p_lower == "rate" || p_lower.ends_with("_rate") {
        return (
            LFO_RATE_MIN_HZ,
            LFO_RATE_MAX_HZ,
            LFO_RATE_STEP_HZ,
            LFO_RATE_DEFAULT_HZ,
        );
    }
    match unit.unwrap_or("") {
        "hz" => (20.0, 18000.0, 10.0, 1000.0),
        "khz" => (0.05, 18.0, 0.05, 2.0),
        "ms" => (1.0, 2000.0, 5.0, 150.0),
        "s" | "sec" | "secs" => (0.05, 16.0, 0.05, 0.5),
        "bar" | "bars" => (1.0, 64.0, 1.0, 4.0),
        "beat" | "beats" => (0.25, 64.0, 0.25, 4.0),
        "db" => (-48.0, 12.0, 0.5, 0.0),
        "cent" | "cents" => (-100.0, 100.0, 1.0, 0.0),
        "st" | "semitone" | "semitones" => (-24.0, 24.0, 1.0, 0.0),
        _ => match p_lower.as_str() {
            "bpm" | "tempo" => (60.0, 220.0, 1.0, 128.0),
            "voices" => (1.0, 16.0, 1.0, 4.0),
            "cutoff" | "cut" | "freq" | "frequency" | "ladder" | "lpf" | "hpf" => {
                (20.0, 18000.0, 10.0, 1200.0)
            }
            "pan" => (-1.0, 1.0, 0.02, 0.0),
            "width" => (0.0, 2.0, 0.02, 1.0),
            "drive" | "drv" => (
                VIBE_FILTER_DRIVE_MIN,
                VIBE_FILTER_DRIVE_MAX,
                VIBE_FILTER_DRIVE_STEP,
                VIBE_FILTER_DRIVE_DEFAULT,
            ),
            _ if (0.0..=1.0).contains(&current_value) => (0.0, 1.0, 0.01, 0.5),
            _ => (
                (current_value * 0.1).min(0.0),
                (current_value.abs() * 4.0).max(10.0),
                0.1,
                current_value,
            ),
        },
    }
}

const VIDEO_OUT_SCENE_TAGS: &[&str] = &[
    "#cyberpunk_spectrum",
    "#studio_meters",
    "#lissajous_oscilloscope",
    "#neon_tunnel",
    "#fractal_mandala",
    "#plasma_aurora",
    "#radial_harmonics",
    "#chladni_cymatics",
    "#synthwave_canyon",
    "#voronoi_caustics",
    "#quantum_attractor",
    "#blackhole_gravitational",
    "#cyber_city_rain",
    "#crystal_cavern",
    "#solar_eclipse",
    "#lotus_zen_garden",
    "#celestial_magnetosphere",
    "#minimal_spline",
];
const VIDEO_OUT_TRANSITION_TAGS: &[&str] = &[
    "#auto",
    "#portal",
    "#crossfade",
    "#vortex",
    "#shockwave",
    "#luma_burn",
];
const VIDEO_OUT_SPECTRUM_TAGS: &[&str] = &[
    "#auto",
    "#off",
    "#horizon_bars",
    "#studio_analyzer",
    "#top_hud",
    "#mirror_eq",
    "#bottom_flame",
];
const VIDEO_OUT_SCOPE_TAGS: &[&str] = &[
    "#auto",
    "#off",
    "#split_hud",
    "#full_lissajous",
    "#portal_octagon",
    "#circular_halo",
    "#ribbon_3d",
];
const VIDEO_OUT_MIRROR_TAGS: &[&str] = &["#off", "#horizontal", "#vertical", "#quad"];

#[must_use]
fn query_video_out_allowed_tags(
    module_hint: Option<&str>,
    lower_param: &str,
    current_tag: &str,
) -> Option<Vec<String>> {
    let is_video_out = module_hint.is_some_and(|h| {
        !h.is_empty()
            && resolve_canonical_module(h) == audio_engine::modules::names::MODULE_VIDEO_OUT
    }) || matches!(
        lower_param,
        "videoout"
            | "video_out"
            | "color_theme"
            | "target_scene"
            | "scene_b"
            | "morph_target"
            | "next_scene"
            | "blend_scene"
            | "transition_mode"
            | "morph_style"
            | "spectrum_mode"
            | "scope_mode"
            | "mirror_mode"
    );
    if !is_video_out {
        return None;
    }
    let (mut tags, validation_key): (Vec<String>, &str) = match lower_param {
        "theme" | "color_theme" => (
            crate::visual_vocabulary::VisualTheme::ALL
                .iter()
                .map(|t| format!("#{}", t.as_str()))
                .collect(),
            "theme",
        ),
        "transition" | "transition_mode" | "morph_style" | "blend_mode" => (
            VIDEO_OUT_TRANSITION_TAGS
                .iter()
                .map(|&t| String::from(t))
                .collect(),
            "transition",
        ),
        "spectrum" | "spectrum_mode" => (
            VIDEO_OUT_SPECTRUM_TAGS
                .iter()
                .map(|&t| String::from(t))
                .collect(),
            "spectrum",
        ),
        "scope" | "scope_mode" => (
            VIDEO_OUT_SCOPE_TAGS
                .iter()
                .map(|&t| String::from(t))
                .collect(),
            "scope",
        ),
        "mirror" | "mirror_mode" => (
            VIDEO_OUT_MIRROR_TAGS
                .iter()
                .map(|&t| String::from(t))
                .collect(),
            "mirror",
        ),
        "scene" | "palette" | "preset" | "style" | "preset_id" | "target_scene" | "scene_b"
        | "morph_target" | "next_scene" | "blend_scene" | "morph" | "value" | "videoout"
        | "video_out" => (
            VIDEO_OUT_SCENE_TAGS
                .iter()
                .map(|&t| String::from(t))
                .collect(),
            "scene",
        ),
        _ => return None,
    };
    let cur_clean = current_tag.trim().trim_start_matches(['#', ':']);
    if !cur_clean.is_empty()
        && crate::audio_engine_bridge::wiring_and_params::resolve_video_out_tag_value(
            validation_key,
            cur_clean,
        )
        .is_some()
    {
        let cur_hash = format!("#{cur_clean}");
        tags.retain(|t| !t.eq_ignore_ascii_case(&cur_hash));
        tags.insert(0, cur_hash);
    }
    Some(tags)
}

#[must_use]
fn normalize_lens_tag_param<'a>(canon_hint: Option<&str>, lower_param: &'a str) -> &'a str {
    match (canon_hint, lower_param) {
        (Some("Noise"), "type" | "mode" | "noise") => "color",
        (Some("Lfo"), "type" | "wave" | "waveform" | "lfo") => "shape",
        (
            Some("PolySynth" | "Synth" | "Oscillator"),
            "polysynth" | "synth" | "oscillator" | "wave",
        ) => "waveform",
        (Some("Fm"), "algorithm") => "algo",
        (Some("ModalSynth"), "mat") => "material",
        (Some("Saturation"), "mode" | "type") => "model",
        (Some("Chordifier"), "chord_type" | "type") => "scheme",
        (Some("DjMixer"), "crossfader_curve" | "type") => "curve",
        (Some("Formant"), "formant") => "vowel",
        (Some("PitchLock"), "type" | "pitch_lock" | "pitchlock" | "speed")
        | (Some("Arpeggiator"), "arp" | "arpeggiator" | "pattern")
        | (Some("Distortion"), "type" | "distortion")
        | (Some("Reverb" | "Delay" | "MultibandComp" | "ControlVoltageOut"), "type") => "mode",
        (Some(m), "mode" | "type")
            if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(m) =>
        {
            "filter_type"
        }
        (_, other) => other,
    }
}

fn promote_current_tag(tags: &mut Vec<String>, current_clean: &str) {
    if current_clean.is_empty() {
        return;
    }
    let cur_hash = format!("#{current_clean}");
    if tags.iter().any(|t| t.eq_ignore_ascii_case(&cur_hash)) {
        tags.retain(|t| !t.eq_ignore_ascii_case(&cur_hash));
    }
    tags.insert(0, cur_hash);
}

#[must_use]
fn build_canonical_tag_list(canonical_tags: &[&str], lower_tag: &str) -> Vec<String> {
    let mut out: Vec<String> = canonical_tags.iter().map(|&t| String::from(t)).collect();
    if !lower_tag.is_empty() && out.iter().any(|c| c[1..].eq_ignore_ascii_case(lower_tag)) {
        promote_current_tag(&mut out, lower_tag);
    }
    out
}

#[must_use]
fn query_curated_module_tags(
    canon_hint: Option<&str>,
    effective_param: &str,
    lower_tag: &str,
) -> Option<Vec<String>> {
    const CANONICAL_NOISE_COLOR_TAGS: &[&str] =
        &["#white", "#pink", "#brown", "#blue", "#violet", "#crackle"];
    const CANONICAL_RR_MODE_TAGS: &[&str] = &["#cycle", "#random", "#no_repeat"];
    const CANONICAL_WARP_MODE_TAGS: &[&str] = &["#beats", "#tones", "#texture", "#complex"];
    const CANONICAL_PITCH_LOCK_TAGS: &[&str] = &["#scale", "#chord", "#melody"];
    const CANONICAL_FORMANT_VOWEL_TAGS: &[&str] = &["#a", "#e", "#i", "#o", "#u"];
    const CANONICAL_ARP_MODE_TAGS: &[&str] = &[
        "#up",
        "#down",
        "#updown",
        "#converge",
        "#diverge",
        "#random",
    ];

    if canon_hint == Some("Noise") && effective_param == "color" {
        return Some(build_canonical_tag_list(
            CANONICAL_NOISE_COLOR_TAGS,
            lower_tag,
        ));
    }
    if canon_hint == Some("PitchLock") && effective_param == "mode" {
        return Some(build_canonical_tag_list(
            CANONICAL_PITCH_LOCK_TAGS,
            lower_tag,
        ));
    }
    if effective_param == "vowel" {
        return Some(build_canonical_tag_list(
            CANONICAL_FORMANT_VOWEL_TAGS,
            lower_tag,
        ));
    }
    if canon_hint == Some("Arpeggiator") && effective_param == "mode" {
        return Some(build_canonical_tag_list(CANONICAL_ARP_MODE_TAGS, lower_tag));
    }
    if matches!(effective_param, "rr_mode" | "round_robin") {
        let mut modes: Vec<String> = CANONICAL_RR_MODE_TAGS
            .iter()
            .map(|&t| String::from(t))
            .collect();
        if crate::audio_engine_bridge::instrument_params::encode_round_robin_mode_id(lower_tag)
            .is_some()
        {
            promote_current_tag(&mut modes, lower_tag);
        }
        return Some(modes);
    }
    if matches!(effective_param, "warp" | "warp_mode") {
        let mut modes: Vec<String> = CANONICAL_WARP_MODE_TAGS
            .iter()
            .map(|&t| String::from(t))
            .collect();
        if crate::audio_engine_bridge::instrument_params::encode_warp_mode_id(lower_tag).is_some() {
            promote_current_tag(&mut modes, lower_tag);
        }
        return Some(modes);
    }
    None
}

pub(super) fn query_allowed_tags(
    module_hint: Option<&str>,
    param_name: &str,
    current_tag: &str,
) -> Vec<String> {
    const CANONICAL_DISTORTION_MODE_TAGS: &[&str] = &[
        "#tube",
        "#overdrive",
        "#fuzz",
        "#tape",
        "#soft",
        "#hard",
        "#fold",
        "#bitcrush",
    ];

    let lower_param = param_name.to_ascii_lowercase();
    let lower_tag = current_tag.trim_start_matches('#').to_ascii_lowercase();

    if let Some(video_tags) = query_video_out_allowed_tags(module_hint, &lower_param, current_tag) {
        return video_tags;
    }

    let canon_hint = module_hint
        .filter(|h| !h.is_empty())
        .map(resolve_canonical_module);
    let effective_param = normalize_lens_tag_param(canon_hint.as_deref(), &lower_param);

    if let Some(curated) =
        query_curated_module_tags(canon_hint.as_deref(), effective_param, &lower_tag)
    {
        return curated;
    }

    // 1. Consult registered ModuleParamKind::Enum SSOT first whenever module_hint resolves an enum parameter.
    if let Some(hint) = module_hint.filter(|h| !h.is_empty())
        && !(hint.eq_ignore_ascii_case("DrumMachine") && effective_param == "kit")
    {
        match crate::lens::module_params::find_module_param(hint, effective_param) {
            Ok(Some(schema)) => {
                if let Some(mut hash_tags) = schema.kind.canonical_hash_tags()
                    && !hash_tags.is_empty()
                {
                    if let Some(ref ch) = canon_hint
                        && crate::audio_engine_bridge::instrument_params::is_filter_topology_module(
                            ch,
                        )
                        && matches!(effective_param, "type" | "filter_type" | "mode")
                    {
                        for &topo in CANONICAL_FILTER_TOPOLOGY_TAGS {
                            if !hash_tags.iter().any(|t| t.eq_ignore_ascii_case(topo)) {
                                hash_tags.push(topo.to_string());
                            }
                        }
                    }
                    return hash_tags;
                }
            }
            Ok(None) => {}
            Err(err) => {
                tracing::debug!(
                    module_hint = hint,
                    param_name = effective_param,
                    error = %err,
                    "Module hint did not resolve in ModuleParamSchema; falling back to tag heuristics"
                );
            }
        }
    }

    if let Some(voice_modes) = query_synth_voice_mode_tags(module_hint, effective_param, &lower_tag)
    {
        return voice_modes;
    }

    if effective_param == "scale"
        || SUPPORTED_SCALES
            .iter()
            .any(|&s| s.eq_ignore_ascii_case(&lower_tag))
    {
        return SUPPORTED_SCALES.iter().map(|s| format!("#{s}")).collect();
    }

    if matches!(
        effective_param,
        "waveform" | "wave" | "osc" | "osc1" | "osc2" | "waveform_secondary" | "patch_b"
    ) || crate::evaluator::constants::CANONICAL_WAVEFORMS
        .iter()
        .any(|&(w, _)| w.trim_start_matches('#').eq_ignore_ascii_case(&lower_tag))
    {
        let mut list: Vec<String> = crate::evaluator::constants::CANONICAL_WAVEFORMS
            .iter()
            .map(|&(w, _)| format!("#{}", w.trim_start_matches('#')))
            .collect();
        for extra in ["#supersaw", "#pluck", "#pad", "#acid"] {
            if !list.iter().any(|s| s == extra) {
                list.push(extra.to_string());
            }
        }
        if matches!(
            canon_hint.as_deref(),
            Some("PolySynth" | "Synth" | "Oscillator")
        ) {
            list.retain(|t| {
                audio_engine::modules::poly_synth::patch::PolySynthPatch::from_name(t).is_some()
            });
        }
        return list;
    }

    let filter_tags = "svf ladder svf_lp svf_hp svf_bp svf_notch ladder12 ladder18 ladder24 sallen_key sallen_key_lp sallen_key_hp diode morph";
    if matches!(effective_param, "filter_type" | "filter_mode")
        || filter_tags.split_whitespace().any(|t| t == lower_tag)
    {
        let mut list: Vec<String> = filter_tags
            .split_whitespace()
            .map(|t| format!("#{t}"))
            .collect();
        if crate::audio_engine_bridge::instrument_params::encode_filter_type_id(&lower_tag)
            .is_some()
        {
            promote_current_tag(&mut list, &lower_tag);
        }
        return list;
    }

    let groove_tags = "straight vintage_swing swing62 shuffle funk dilla cumbia french_touch outrun arp16 laidback";
    if effective_param == "groove" || groove_tags.split_whitespace().any(|t| t == lower_tag) {
        return groove_tags
            .split_whitespace()
            .map(|t| format!("#{t}"))
            .collect();
    }

    if effective_param == "kit"
        || matches!(
            lower_tag.as_str(),
            "default" | "acoustic" | "boom_bap" | "punchy_dance" | "sub_boom"
        )
    {
        return "#default #acoustic #boom_bap #punchy_dance #sub_boom"
            .split_whitespace()
            .map(String::from)
            .chain(
                crate::evaluator::kits::presets::KIT_ALIASES
                    .iter()
                    .filter_map(|&(aliases, _)| aliases.first().map(|a| format!("#{a}"))),
            )
            .chain(["#lofi", "#ambient"].map(String::from))
            .collect();
    }

    let is_drum_context = matches!(canon_hint.as_deref(), Some("DrumMachine") | None);
    if (is_drum_context && (effective_param == "type" || effective_param == "drum"))
        || crate::theory::drum_voice_note(&lower_tag).is_some()
    {
        return "#kick #snare #clap #hat_closed #hat_open #ride #crash #perc #tom #cowbell #rim #shaker #clave"
            .split_whitespace()
            .map(String::from)
            .collect();
    }

    if canon_hint.as_deref() == Some("Distortion") {
        let mut modes: Vec<String> = CANONICAL_DISTORTION_MODE_TAGS
            .iter()
            .map(|&t| String::from(t))
            .collect();
        if !lower_tag.is_empty() {
            promote_current_tag(&mut modes, &lower_tag);
        }
        return modes;
    }

    [
        current_tag,
        "#overdrive",
        "#fuzz",
        "#tube",
        "#tape",
        "#poly",
        "#mono",
        "#legato",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

#[must_use]
fn query_synth_voice_mode_tags(
    module_hint: Option<&str>,
    lower_param: &str,
    lower_tag: &str,
) -> Option<Vec<String>> {
    const SYNTH_VOICE_MODE_TAGS: &[&str] = &["#poly", "#mono", "#legato"];

    let is_voice_mode = lower_param == "voice_mode"
        || (lower_param == "mode"
            && module_hint.is_some_and(|h| {
                !h.is_empty()
                    && matches!(
                        resolve_canonical_module(h).as_str(),
                        "PolySynth" | "Synth" | "Fm" | "Wavetable" | "Sampler"
                    )
            }))
        || matches!(lower_tag, "poly" | "mono" | "legato");
    if !is_voice_mode {
        return None;
    }
    let mut modes: Vec<String> = SYNTH_VOICE_MODE_TAGS
        .iter()
        .map(|&t| String::from(t))
        .collect();
    let cur_hash = format!("#{lower_tag}");
    if modes.iter().any(|m| m == &cur_hash) {
        modes.retain(|m| m != &cur_hash);
        modes.insert(0, cur_hash);
    }
    Some(modes)
}

/// Formats a numeric value cleanly for `.tona` source code without trailing `.00000001` float noise.
#[must_use]
pub fn format_clean_number(value: f64) -> String {
    let rounded = (value * 1000.0).round() / 1000.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Error returned when an in-code value scrub is rejected due to an invalid or stale byte span (`M0.6`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueScrubError {
    /// The byte span `[span_start..span_end]` is out of bounds or does not align to UTF-8 boundaries.
    InvalidSpan {
        span_start: usize,
        span_end: usize,
        source_len: usize,
    },
    /// The text at `[span_start..span_end]` no longer matches the expected literal or cuts across an identifier.
    StaleSpan {
        span_start: usize,
        span_end: usize,
        expected: String,
        actual: String,
    },
    /// The replacement literal is empty.
    EmptyReplacement,
}

impl core::fmt::Display for ValueScrubError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidSpan {
                span_start,
                span_end,
                source_len,
            } => write!(
                f,
                "Invalid byte span [{span_start}..{span_end}] for source of length {source_len}"
            ),
            Self::StaleSpan {
                span_start,
                span_end,
                expected,
                actual,
            } => write!(
                f,
                "Stale byte span [{span_start}..{span_end}]: expected '{expected}', found '{actual}' (source changed)"
            ),
            Self::EmptyReplacement => write!(f, "Replacement literal must not be empty"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for ValueScrubError {}

/// Checks whether `slice` at `source[span_start..span_end]` is a valid standalone numeric/unit
/// token that does not slice mid-identifier or mid-number.
#[must_use]
fn is_valid_numeric_unit_slice(
    source: &str,
    span_start: usize,
    span_end: usize,
    slice: &str,
) -> bool {
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return false;
    }
    let body = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'))
        .unwrap_or(trimmed);
    if !body.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return false;
    }
    if !body
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/' | b'%' | b'_'))
    {
        return false;
    }
    let bytes = source.as_bytes();
    if span_start > 0 {
        let prev = bytes[span_start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return false;
        }
    }
    if span_end < bytes.len() {
        let next = bytes[span_end];
        if next.is_ascii_alphanumeric() || next == b'_' {
            return false;
        }
    }
    true
}

/// Surgically updates an in-code numeric/unit literal at `[span_start..span_end]`.
///
/// Verifies that `&source[span_start..span_end] == expected_old_text` and that the span lies on clean
/// token boundaries (`M0.6`).
///
/// # Errors
///
/// Returns [`ValueScrubError::InvalidSpan`] if `[span_start..span_end]` is out of bounds or not on
/// UTF-8 character boundaries, [`ValueScrubError::StaleSpan`] if the current text at the span does
/// not match `expected_old_text` or slices mid-identifier, or [`ValueScrubError::EmptyReplacement`]
/// if `new_literal` is empty.
pub fn apply_value_scrub_checked(
    source: &str,
    span_start: usize,
    span_end: usize,
    expected_old_text: &str,
    new_literal: &str,
) -> Result<String, ValueScrubError> {
    if span_start > span_end
        || span_end > source.len()
        || !source.is_char_boundary(span_start)
        || !source.is_char_boundary(span_end)
    {
        return Err(ValueScrubError::InvalidSpan {
            span_start,
            span_end,
            source_len: source.len(),
        });
    }
    if new_literal.trim().is_empty() {
        return Err(ValueScrubError::EmptyReplacement);
    }
    let actual = &source[span_start..span_end];
    if (!expected_old_text.is_empty() && actual != expected_old_text)
        || !is_valid_numeric_unit_slice(source, span_start, span_end, actual)
    {
        return Err(ValueScrubError::StaleSpan {
            span_start,
            span_end,
            expected: expected_old_text.to_string(),
            actual: actual.to_string(),
        });
    }

    let mut new_source =
        String::with_capacity(source.len() - (span_end - span_start) + new_literal.len());
    new_source.push_str(&source[..span_start]);
    new_source.push_str(new_literal);
    new_source.push_str(&source[span_end..]);
    Ok(new_source)
}

/// Resolves the actual end byte of a numeric/unit literal starting at `start_byte` when
/// continuous slider scrubbing changes the digit length of the number at `start_byte`,
/// while still rejecting spans that land inside an identifier (`M0.6`).
fn resolve_active_numeric_span_end(source: &str, start_byte: usize, end_byte: usize) -> usize {
    if start_byte >= source.len() || !source.is_char_boundary(start_byte) {
        return end_byte;
    }
    let bytes = source.as_bytes();
    if start_byte > 0
        && (bytes[start_byte - 1].is_ascii_alphanumeric() || bytes[start_byte - 1] == b'_')
    {
        return end_byte;
    }
    let first = bytes[start_byte];
    let starts_number = first.is_ascii_digit()
        || (matches!(first, b'+' | b'-')
            && bytes.get(start_byte + 1).is_some_and(u8::is_ascii_digit));
    if !starts_number {
        return end_byte;
    }
    let mut scan = start_byte;
    if matches!(bytes[scan], b'+' | b'-') {
        scan += 1;
    }
    while scan < bytes.len()
        && (bytes[scan].is_ascii_alphanumeric() || matches!(bytes[scan], b'.' | b'/' | b'%' | b'_'))
    {
        scan += 1;
    }
    if scan > start_byte && source.is_char_boundary(scan) {
        scan
    } else {
        end_byte
    }
}

/// Surgically updates an in-code numeric literal (and optional unit) at `[start_byte..end_byte]`.
///
/// # Errors
///
/// Returns an error string if the byte range is invalid or stale (does not point to a valid numeric/unit token).
pub fn apply_value_scrub(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    new_value: f64,
    unit: Option<&str>,
) -> Result<SurgicalEditResult, String> {
    let resolved_end = resolve_active_numeric_span_end(source, start_byte, end_byte);
    let original_slice = source
        .get(start_byte..resolved_end)
        .ok_or_else(|| format!("Invalid byte span [{start_byte}..{resolved_end}]"))?;

    let formatted_num = format_clean_number(new_value);
    let replacement = match unit.filter(|u| !u.is_empty()) {
        Some(u) => {
            let clean_u = u.trim_start_matches('.');
            format!("{formatted_num}{clean_u}")
        }
        None => formatted_num,
    };

    apply_value_scrub_checked(
        source,
        start_byte,
        resolved_end,
        original_slice,
        &replacement,
    )
    .map_err(|err| err.to_string())?;

    apply_surgical_replacement(source, start_byte, resolved_end, replacement)
}

/// Surgically replaces a `#tag` or note literal at `[start_byte..end_byte]`.
///
/// # Errors
///
/// Returns an error string if the byte range is invalid or `new_tag` is empty.
pub fn apply_tag_selection(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    new_tag: &str,
) -> Result<SurgicalEditResult, String> {
    let original_slice = source
        .get(start_byte..end_byte)
        .ok_or_else(|| format!("Invalid byte span [{start_byte}..{end_byte}]"))?;
    let clean = new_tag.trim().trim_start_matches('#');
    if clean.is_empty() {
        return Err("Tag or note name must not be empty".to_string());
    }
    // Preserve unquoted note syntax when replacing a root note (`root: C3` -> `root: F#1`),
    // and `#tag` syntax when replacing a symbol tag (`#saw` -> `#supersaw`).
    let replacement =
        if !original_slice.trim_start().starts_with('#') && parse_note(clean).is_some() {
            clean.to_string()
        } else {
            format!("#{clean}")
        };
    apply_surgical_replacement(source, start_byte, end_byte, replacement)
}

#[cfg(test)]
mod tests {
    use super::query_numeric_bounds;
    use crate::lens::extract_document_lens;

    #[test]
    fn test_drum_hz_and_ms_parameters_keep_physical_unit_bounds() {
        let script = r#"
bpm: 76
snare = Drum(#snare, pitch: 172hz, decay: 255ms, snap: 0.46)
rim = Drum(#rim, pitch: 540hz, decay: 85ms)
snare > out
rim > out
"#;
        let lens = extract_document_lens(script);
        assert!(
            lens.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            lens.diagnostics
        );

        let snare_pitch = lens
            .in_code_values
            .iter()
            .find(|v| v.owner_id == "snare" && v.param_name == "pitch")
            .expect("snare.pitch in-code value");
        assert_eq!(snare_pitch.numeric_value, Some(172.0));
        assert!(
            snare_pitch.min_value >= 20.0 && snare_pitch.max_value >= 1200.0,
            "snare.pitch in Hz must NOT clamp to normalized [0, 1.5], got [{}, {}]",
            snare_pitch.min_value,
            snare_pitch.max_value
        );

        let snare_decay = lens
            .in_code_values
            .iter()
            .find(|v| v.owner_id == "snare" && v.param_name == "decay")
            .expect("snare.decay in-code value");
        assert_eq!(snare_decay.numeric_value, Some(255.0));
        assert!(
            snare_decay.min_value >= 5.0 && snare_decay.max_value >= 2000.0,
            "snare.decay in ms must NOT clamp to normalized [0, 1], got [{}, {}]",
            snare_decay.min_value,
            snare_decay.max_value
        );

        let (min_hz, max_hz, _, _) = query_numeric_bounds("Drum", "pitch", Some("hz"), 540.0);
        assert!(min_hz >= 20.0 && max_hz >= 1200.0);
    }
}
