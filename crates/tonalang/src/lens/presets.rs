//! AST lenses for per-device presets and save-as-preset updates (`SPEC.md` §9, `M4.8`).
//!
//! Provides surgical bi-directional AST/text lenses for track device presets:
//! - Applies device presets by updating constructor arguments or chained device call arguments in place.
//! - Extracts current device parameter states formatted as valid preset snippets or arguments.
//! - Preserves all code comments, multiline formatting, and surrounding declarations.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{
    ByteSpan, SurgicalEditResult, apply_surgical_replacement,
    devices::{DeviceTarget, TrackDeviceChainLens, extract_track_device_chain},
};

/// Target specifier for device preset operations: by slot index, device name, or base constructor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevicePresetTarget<'a> {
    /// 0-indexed position in the track's chained devices (or base constructor if no chained devices).
    Index(usize),
    /// Device identifier or method name (e.g. `"TinePiano"`, `"Reverb"`, `".reverb"`, `"lpf"`).
    Name(&'a str),
    /// Explicit target for the track's base instrument/constructor.
    Base,
}

impl From<usize> for DevicePresetTarget<'_> {
    fn from(idx: usize) -> Self {
        DevicePresetTarget::Index(idx)
    }
}

impl<'a> From<&'a str> for DevicePresetTarget<'a> {
    fn from(name: &'a str) -> Self {
        DevicePresetTarget::Name(name)
    }
}

impl<'a> From<DeviceTarget<'a>> for DevicePresetTarget<'a> {
    fn from(target: DeviceTarget<'a>) -> Self {
        match target {
            DeviceTarget::Base => DevicePresetTarget::Base,
            DeviceTarget::Index(idx) => DevicePresetTarget::Index(idx),
            DeviceTarget::Name(name) => DevicePresetTarget::Name(name),
        }
    }
}

/// Structured representation of a device parameter preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePreset {
    /// Human-readable preset name (e.g. `"Warm Velvet"`, `"Deep Space"`).
    pub name: String,
    /// Canonical device or module type name (e.g. `"TinePiano"`, `"Reverb"`).
    pub device_type: String,
    /// Raw parameter arguments string inside call parentheses (e.g. `"room: 0.9, damp: 0.3, mix: 0.45"`).
    pub args: String,
    /// Preset category (e.g. `"Factory"`, `"User"`).
    pub category: String,
    /// Optional descriptive subtitle.
    pub description: Option<String>,
    /// Whether this is a user-saved preset.
    pub is_user: bool,
}

/// Returns the built-in factory presets for a given device type name.
#[must_use]
pub fn get_factory_device_presets(device_type: &str) -> Vec<DevicePreset> {
    static REVERB_PRESETS: std::sync::OnceLock<Vec<DevicePreset>> = std::sync::OnceLock::new();

    if device_type.eq_ignore_ascii_case("Reverb")
        || device_type.eq_ignore_ascii_case("SpaceReverb")
        || device_type.eq_ignore_ascii_case(".reverb")
    {
        return REVERB_PRESETS
            .get_or_init(|| {
                alloc::vec![
                    DevicePreset {
                        name: "Deep Space".to_string(),
                        device_type: "Reverb".to_string(),
                        args: "room: 0.9, damp: 0.3, mix: 0.45".to_string(),
                        category: "Factory".to_string(),
                        description: Some(
                            "Cavernous lush tail with gentle high damping".to_string()
                        ),
                        is_user: false,
                    },
                    DevicePreset {
                        name: "Tiled Room".to_string(),
                        device_type: "Reverb".to_string(),
                        args: "room: 0.25, damp: 0.8, mix: 0.2".to_string(),
                        category: "Factory".to_string(),
                        description: Some("Tight intimate drum ambience".to_string()),
                        is_user: false,
                    },
                    DevicePreset {
                        name: "Cathedral".to_string(),
                        device_type: "Reverb".to_string(),
                        args: "room: 0.95, damp: 0.15, mix: 0.5".to_string(),
                        category: "Factory".to_string(),
                        description: Some("Immense reflective sanctuary".to_string()),
                        is_user: false,
                    },
                    DevicePreset {
                        name: "Subtle Plate".to_string(),
                        device_type: "Reverb".to_string(),
                        args: "room: 0.4, damp: 0.5, mix: 0.18".to_string(),
                        category: "Factory".to_string(),
                        description: Some("Silky shimmer for vocals and leads".to_string()),
                        is_user: false,
                    },
                ]
            })
            .clone();
    }

    let clean = device_type
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    match clean.as_str() {
        "tinepiano" | "tine_piano" | "electricpiano" | "electric_piano" | "epiano"
        | "reedpiano" | "reed_piano" => {
            let canonical_type = if matches!(clean.as_str(), "reedpiano" | "reed_piano") {
                "ReedPiano"
            } else if matches!(clean.as_str(), "electricpiano" | "electric_piano") {
                "ElectricPiano"
            } else {
                "TinePiano"
            };
            alloc::vec![
                DevicePreset {
                    name: "Warm Velvet".to_string(),
                    device_type: canonical_type.to_string(),
                    args: "tine_mix: 0.4, tremolo_rate: 4.5hz, drive: 0.15".to_string(),
                    category: "Factory".to_string(),
                    description: Some(
                        "Soft bell attack, subtle tremolo & analog warmth".to_string()
                    ),
                    is_user: false,
                },
                DevicePreset {
                    name: "Classic Bell".to_string(),
                    device_type: canonical_type.to_string(),
                    args: "tine_mix: 0.7, cutoff: 3.2khz, drive: 0.05".to_string(),
                    category: "Factory".to_string(),
                    description: Some("Bright tine overtone with crisp electric bite".to_string()),
                    is_user: false,
                },
                DevicePreset {
                    name: "Vintage Tine Bark".to_string(),
                    device_type: canonical_type.to_string(),
                    args: "drive: 0.35, tremolo_rate: 6hz, tine_mix: 0.5".to_string(),
                    category: "Factory".to_string(),
                    description: Some("Overdriven funk bark with fast vibrato".to_string()),
                    is_user: false,
                },
                DevicePreset {
                    name: "Mellow Dream".to_string(),
                    device_type: canonical_type.to_string(),
                    args: "cutoff: 1.8khz, tine_mix: 0.2, drive: 0".to_string(),
                    category: "Factory".to_string(),
                    description: Some("Deep submerged lo-fi chillhop keys".to_string()),
                    is_user: false,
                },
            ]
        }
        "reverb" | "spacereverb" => get_factory_device_presets("Reverb"),
        "ladderfilter" | "ladder" | "lpf" => alloc::vec![
            DevicePreset {
                name: "Acid Bite".to_string(),
                device_type: "LadderFilter".to_string(),
                args: "cutoff: 1.2khz, res: 0.85, drive: 0.3".to_string(),
                category: "Factory".to_string(),
                description: Some("Resonant acid squelch with aggressive saturation".to_string()),
                is_user: false,
            },
            DevicePreset {
                name: "Sub Lows".to_string(),
                device_type: "LadderFilter".to_string(),
                args: "cutoff: 250hz, res: 0.1".to_string(),
                category: "Factory".to_string(),
                description: Some("Deep rumble low-pass sub filter".to_string()),
                is_user: false,
            },
            DevicePreset {
                name: "Liquid Sweep".to_string(),
                device_type: "LadderFilter".to_string(),
                args: "cutoff: 2.4khz, res: 0.7".to_string(),
                category: "Factory".to_string(),
                description: Some("Expressive resonant band sweep".to_string()),
                is_user: false,
            },
        ],
        "delay" => alloc::vec![
            DevicePreset {
                name: "Dub Echo".to_string(),
                device_type: "Delay".to_string(),
                args: "time: 3/16, feedback: 0.65, mix: 0.35".to_string(),
                category: "Factory".to_string(),
                description: Some("Dotted-eighth tape delay with warm feedback".to_string()),
                is_user: false,
            },
            DevicePreset {
                name: "Slapback".to_string(),
                device_type: "Delay".to_string(),
                args: "time: 40ms, feedback: 0.15, mix: 0.25".to_string(),
                category: "Factory".to_string(),
                description: Some("Vintage rockabilly flutter echo".to_string()),
                is_user: false,
            },
            DevicePreset {
                name: "Ping Pong Space".to_string(),
                device_type: "Delay".to_string(),
                args: "time: 1/8, feedback: 0.5, mix: 0.3".to_string(),
                category: "Factory".to_string(),
                description: Some("Wide rhythmic stereo bounce".to_string()),
                is_user: false,
            },
        ],
        "fm" | "fmsynth" | "fm_synth" => audio_engine::modules::fm::FM_FACTORY_PRESETS
            .iter()
            .map(|p| DevicePreset {
                name: p.name.to_string(),
                device_type: "Fm".to_string(),
                args: p.to_tonalang_args(),
                category: p.category.label().to_string(),
                description: Some(p.description.to_string()),
                is_user: false,
            })
            .collect(),
        "polysynth" | "saw" | "synth" => alloc::vec![
            DevicePreset {
                name: "Super Saw Lead".to_string(),
                device_type: "PolySynth".to_string(),
                args: "detune: 25cents, voices: 8, cutoff: 6khz".to_string(),
                category: "Factory".to_string(),
                description: Some("Huge euphoric unison supersaw trance lead".to_string()),
                is_user: false,
            },
            DevicePreset {
                name: "Pluck Attack".to_string(),
                device_type: "PolySynth".to_string(),
                args: "cutoff: 4khz, decay: 250ms, sustain: 0".to_string(),
                category: "Factory".to_string(),
                description: Some("Punchy melodic pluck".to_string()),
                is_user: false,
            },
            DevicePreset {
                name: "Warm Brass".to_string(),
                device_type: "PolySynth".to_string(),
                args: "cutoff: 2.2khz, attack: 45ms, decay: 600ms".to_string(),
                category: "Factory".to_string(),
                description: Some("Lush analog horn section".to_string()),
                is_user: false,
            },
        ],
        "chorus" => alloc::vec![
            DevicePreset {
                name: "Ensemble Lush".to_string(),
                device_type: "Chorus".to_string(),
                args: "rate: 0.6hz, depth: 0.5, mix: 0.4".to_string(),
                category: "Factory".to_string(),
                description: Some("Wide 80s multi-phase chorus spread".to_string()),
                is_user: false,
            },
            DevicePreset {
                name: "Subtle Stereo".to_string(),
                device_type: "Chorus".to_string(),
                args: "rate: 0.3hz, depth: 0.25, mix: 0.2".to_string(),
                category: "Factory".to_string(),
                description: Some("Gentle spatial width enhancer".to_string()),
                is_user: false,
            },
        ],
        _ => alloc::vec![DevicePreset {
            name: "Default Clean".to_string(),
            device_type: device_type.to_string(),
            args: String::new(),
            category: "Factory".to_string(),
            description: Some("Neutral baseline settings".to_string()),
            is_user: false,
        },],
    }
}

enum ResolvedTarget<'a> {
    BaseConstructor { name: &'a str, span: ByteSpan },
    ChainedDevice { slot_index: usize },
}

fn extract_base_constructor_name(base_constructor: &str) -> &str {
    let trimmed = base_constructor.trim();
    if let Some(idx) = trimmed.find(|c: char| c == '(' || c == '{' || c.is_whitespace()) {
        trimmed[..idx].trim()
    } else {
        trimmed
    }
}

fn resolve_target<'a>(
    lens: &'a TrackDeviceChainLens,
    target: DevicePresetTarget<'_>,
    track_name: &str,
) -> Result<ResolvedTarget<'a>, String> {
    let base_name = extract_base_constructor_name(&lens.base_constructor);

    match target {
        DevicePresetTarget::Base => Ok(ResolvedTarget::BaseConstructor {
            name: base_name,
            span: lens.base_span.clone(),
        }),
        DevicePresetTarget::Index(idx) => {
            if idx < lens.devices.len() {
                Ok(ResolvedTarget::ChainedDevice { slot_index: idx })
            } else if idx == 0 && lens.devices.is_empty() {
                Ok(ResolvedTarget::BaseConstructor {
                    name: base_name,
                    span: lens.base_span.clone(),
                })
            } else {
                Err(format!(
                    "Device slot index {idx} out of bounds (chain length {})",
                    lens.devices.len()
                ))
            }
        }
        DevicePresetTarget::Name(target_name) => {
            let raw_name = target_name.trim();
            let is_explicit_chained = raw_name.starts_with('.');
            let clean_name = raw_name.trim_start_matches('.');

            if clean_name.eq_ignore_ascii_case("base")
                || clean_name.eq_ignore_ascii_case("instrument")
                || clean_name.eq_ignore_ascii_case("constructor")
            {
                return Ok(ResolvedTarget::BaseConstructor {
                    name: base_name,
                    span: lens.base_span.clone(),
                });
            }

            let target_canon_method = crate::lens::devices::canonical_fx_chain_method(clean_name);
            let chained_slot = lens.devices.iter().position(|d| {
                d.method_name.eq_ignore_ascii_case(clean_name)
                    || (!target_canon_method.is_empty()
                        && crate::lens::devices::canonical_fx_chain_method(&d.method_name)
                            == target_canon_method)
            });

            let matches_base = base_name.eq_ignore_ascii_case(clean_name);

            if is_explicit_chained {
                if let Some(slot) = chained_slot {
                    return Ok(ResolvedTarget::ChainedDevice { slot_index: slot });
                }
                return Err(format!(
                    "Chained device '.{clean_name}' not found on track '{track_name}'"
                ));
            }

            if matches_base && chained_slot.is_none() {
                return Ok(ResolvedTarget::BaseConstructor {
                    name: base_name,
                    span: lens.base_span.clone(),
                });
            }

            if let Some(slot) = chained_slot {
                if !matches_base {
                    return Ok(ResolvedTarget::ChainedDevice { slot_index: slot });
                }
                return Ok(ResolvedTarget::BaseConstructor {
                    name: base_name,
                    span: lens.base_span.clone(),
                });
            }

            if matches_base {
                return Ok(ResolvedTarget::BaseConstructor {
                    name: base_name,
                    span: lens.base_span.clone(),
                });
            }

            Err(format!(
                "Device '{target_name}' not found on track '{track_name}'"
            ))
        }
    }
}

fn sanitize_preset_args(args: &str) -> &str {
    let trimmed = args.trim();
    if (trimmed.starts_with('(') && trimmed.ends_with(')'))
        || (trimmed.starts_with('{') && trimmed.ends_with('}'))
    {
        trimmed[1..trimmed.len() - 1].trim()
    } else {
        trimmed
    }
}

fn extract_args_from_resolved(
    lens: &TrackDeviceChainLens,
    resolved: &ResolvedTarget<'_>,
) -> Result<String, String> {
    match resolved {
        ResolvedTarget::BaseConstructor { .. } => {
            let base_text = &lens.base_constructor;
            if let Some(open_p) = base_text.find('(')
                && let Some(close_p) = base_text.rfind(')')
                && open_p < close_p
            {
                return Ok(base_text[open_p + 1..close_p].trim().to_string());
            } else if let Some(open_b) = base_text.find('{')
                && let Some(close_b) = base_text.rfind('}')
                && open_b < close_b
            {
                return Ok(base_text[open_b + 1..close_b].trim().to_string());
            }
            Ok(String::new())
        }
        ResolvedTarget::ChainedDevice { slot_index } => {
            if let Some(dev) = lens.devices.get(*slot_index) {
                Ok(dev.args_text.trim().to_string())
            } else {
                Err(format!("Device slot index {slot_index} out of bounds"))
            }
        }
    }
}

fn preset_args_include_path(cleaned_args: &str) -> bool {
    let args =
        crate::lens::track_stems::params_sample_surgical::split_top_level_call_args(cleaned_args);
    for (idx, arg) in args.iter().enumerate() {
        let t = arg.trim();
        if idx == 0 && t.starts_with('"') && t.ends_with('"') {
            return true;
        }
        if let Some((k, v)) =
            crate::lens::track_stems::params_sample_surgical::split_named_call_arg(t)
            && matches!(k.to_ascii_lowercase().as_str(), "sample" | "path" | "file")
            && v.starts_with('"')
        {
            return true;
        }
    }
    false
}

fn extract_leading_positional_arg(base_constructor: &str) -> Option<String> {
    if crate::lens::devices::base_constructor_uses_braces(base_constructor) {
        return None;
    }
    let open = base_constructor.find('(')?;
    let close = base_constructor.rfind(')')?;
    if open >= close {
        return None;
    }
    let inner = base_constructor[open + 1..close].trim();
    let args = crate::lens::track_stems::params_sample_surgical::split_top_level_call_args(inner);
    let first = args.first()?.trim();
    if first.is_empty() {
        return None;
    }
    if crate::lens::track_stems::params_sample_surgical::split_named_call_arg(first).is_none() {
        return Some(first.to_string());
    }
    None
}

fn preset_args_start_with_positional(cleaned_args: &str) -> bool {
    let args =
        crate::lens::track_stems::params_sample_surgical::split_top_level_call_args(cleaned_args);
    let Some(first) = args.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return false;
    };
    crate::lens::track_stems::params_sample_surgical::split_named_call_arg(first).is_none()
}

fn preset_args_specify_bypass(args: &str) -> bool {
    let parts = crate::lens::track_stems::params_sample_surgical::split_top_level_call_args(args);
    parts.into_iter().any(|p| {
        crate::lens::track_stems::params_sample_surgical::split_named_call_arg(p.trim())
            .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("bypass"))
    })
}

/// Applies a device preset by updating the device's call arguments in `.tona` in place.
///
/// Preserves:
/// - Brace-body syntax (`ElectricPiano { ... }`) vs paren syntax (`PolySynth(...)`).
/// - Leading positional sample/audio/kit/model arguments (`Sample("...")`, `Drum(#kick, ...)`).
/// - Existing `bypass: true` state on bypassed generators or chained FX unless overridden.
///
/// # Errors
/// Returns an error string if `track_name` or the target device cannot be found.
pub fn apply_device_preset<'a, T: Into<DevicePresetTarget<'a>>>(
    source: &str,
    track_name: &str,
    device_index_or_name: T,
    preset_args: &str,
) -> Result<SurgicalEditResult, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    let target = resolve_target(&lens, device_index_or_name.into(), track_name)?;
    let cleaned_args = sanitize_preset_args(preset_args);

    match target {
        ResolvedTarget::BaseConstructor { name, span } => {
            let mut final_args = if !preset_args_start_with_positional(cleaned_args)
                && !preset_args_include_path(cleaned_args)
                && let Some(pos_arg) = extract_leading_positional_arg(&lens.base_constructor)
            {
                if cleaned_args.is_empty() {
                    pos_arg
                } else {
                    format!("{pos_arg}, {cleaned_args}")
                }
            } else {
                cleaned_args.to_string()
            };
            if crate::lens::devices::is_base_constructor_bypassed(&lens.base_constructor)
                && !preset_args_specify_bypass(&final_args)
            {
                if final_args.is_empty() {
                    final_args = String::from("bypass: true");
                } else {
                    final_args = format!("{final_args}, bypass: true");
                }
            }
            let uses_braces =
                crate::lens::devices::base_constructor_uses_braces(&lens.base_constructor);
            let replacement =
                crate::lens::devices::format_constructor_with_style(name, &final_args, uses_braces);
            apply_surgical_replacement(source, span.start_byte, span.end_byte, replacement)
        }
        ResolvedTarget::ChainedDevice { slot_index } => {
            let target_dev = &lens.devices[slot_index];
            let mut final_args = cleaned_args.to_string();
            if target_dev.is_bypassed && !preset_args_specify_bypass(&final_args) {
                if final_args.is_empty() {
                    final_args = String::from("bypass: true");
                } else {
                    final_args = format!("{final_args}, bypass: true");
                }
            }
            let uses_braces =
                crate::lens::devices::base_constructor_uses_braces(&target_dev.full_call);
            let replacement = format!(
                ".{}",
                crate::lens::devices::format_constructor_with_style(
                    &target_dev.method_name,
                    &final_args,
                    uses_braces,
                )
            );
            apply_surgical_replacement(
                source,
                target_dev.span.start_byte,
                target_dev.span.end_byte,
                replacement,
            )
        }
    }
}

/// Applies `preset_args` to `track_name` using UI studio `slot_index` conventions
/// (`slot 0` = base generator on instrument/drum/sampler tracks; `slot > 0` = chained FX `slot - 1`,
/// or `slot` on `Bus` tracks).
///
/// # Errors
/// Returns an error string if `track_name` or the target device slot cannot be found.
pub fn apply_device_preset_at_studio_slot(
    source: &str,
    track_name: &str,
    slot_index: usize,
    device_type: &str,
    preset_args: &str,
) -> Result<SurgicalEditResult, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    let base_name = extract_base_constructor_name(&lens.base_constructor);
    let has_leading_gen = !base_name.eq_ignore_ascii_case("bus");

    if slot_index == 0 && (has_leading_gen || lens.devices.is_empty()) {
        return apply_device_preset(source, track_name, DevicePresetTarget::Base, preset_args);
    }

    let fx_slot = if has_leading_gen {
        slot_index.saturating_sub(1)
    } else {
        slot_index
    };
    if fx_slot < lens.devices.len() {
        return apply_device_preset(
            source,
            track_name,
            DevicePresetTarget::Index(fx_slot),
            preset_args,
        );
    }
    let trimmed_type = device_type.trim();
    if !trimmed_type.is_empty() {
        return apply_device_preset(
            source,
            track_name,
            DevicePresetTarget::Name(trimmed_type),
            preset_args,
        );
    }
    Err(format!(
        "Device slot {slot_index} out of bounds on track '{track_name}' (FX count {})",
        lens.devices.len()
    ))
}

/// Extracts the current parameter values string for a device on a track.
///
/// # Errors
/// Returns an error string if `track_name` or the target device cannot be found.
pub fn extract_device_preset_args<'a, T: Into<DevicePresetTarget<'a>>>(
    source: &str,
    track_name: &str,
    device_index_or_name: T,
) -> Result<String, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    extract_device_preset_args_from_chain(&lens, track_name, device_index_or_name)
}

/// Extracts the current parameter values string for a device from an already-extracted [`TrackDeviceChainLens`].
///
/// # Errors
/// Returns an error string if the target device cannot be found in `chain`.
pub fn extract_device_preset_args_from_chain<'a, T: Into<DevicePresetTarget<'a>>>(
    chain: &TrackDeviceChainLens,
    track_name: &str,
    device_index_or_name: T,
) -> Result<String, String> {
    let target = resolve_target(chain, device_index_or_name.into(), track_name)?;
    extract_args_from_resolved(chain, &target)
}

/// Formats the current state of a device as a saveable `.tona` preset snippet.
///
/// If `preset_name` is non-empty, emits: `preset <Name> = <Device>(<args>)`.
/// If `preset_name` is empty, emits: `<Device>(<args>)`.
///
/// # Errors
/// Returns an error string if `track_name` or the target device cannot be found.
pub fn save_device_as_preset_snippet<'a, T: Into<DevicePresetTarget<'a>>>(
    source: &str,
    track_name: &str,
    device_index_or_name: T,
    preset_name: &str,
) -> Result<String, String> {
    let lens = extract_track_device_chain(source, track_name)?;
    let target = resolve_target(&lens, device_index_or_name.into(), track_name)?;
    let args = extract_args_from_resolved(&lens, &target)?;

    let device_display_name = match target {
        ResolvedTarget::BaseConstructor { name, .. } => name.to_string(),
        ResolvedTarget::ChainedDevice { slot_index } => {
            let m = &lens.devices[slot_index].method_name;
            crate::lens::devices::canonical_fx_constructor_name(m)
        }
    };

    let trimmed_preset = preset_name.trim();
    if trimmed_preset.is_empty() {
        if args.is_empty() {
            Ok(format!("{device_display_name}()"))
        } else {
            Ok(format!("{device_display_name}({args})"))
        }
    } else if args.is_empty() {
        Ok(format!("preset {trimmed_preset} = {device_display_name}()"))
    } else {
        Ok(format!(
            "preset {trimmed_preset} = {device_display_name}({args})"
        ))
    }
}
