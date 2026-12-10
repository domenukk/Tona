//! Surgical FX chain and instrument mutation helpers for live arrangement lenses.

pub mod track_ergonomics;

use alloc::{
    format,
    string::{String, ToString},
};

pub use self::track_ergonomics::{
    FxPinMode, duplicate_track_in_source, freeze_track_in_source,
    group_tracks_into_folder_bus_in_source, is_track_frozen_in_source,
    normalize_instrument_constructor_expr, reorder_track_in_source,
    swap_track_instrument_in_source, swap_track_instrument_with_pin_in_source,
    unfreeze_track_in_source,
};
use super::{
    SurgicalEditResult, apply_surgical_replacement, classify_module_category,
    extract_sections_and_routing,
};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    lens::{dispatch_track_device_action, mix, module_params},
    lexer::Lexer,
    types::{Token, TokenType},
};

/// Computes the exclusive end byte for `FxPinMode::ReplaceFullChain`, stopping before any
/// top-level `;` statement terminator or `>` signal routing pipe (`TokenType::Pipe`).
#[must_use]
pub(super) fn find_full_chain_end_byte(
    tokens: &[Token],
    gen_start_byte: usize,
    gen_end_byte: usize,
    stmt_end_byte: usize,
) -> usize {
    let mut end = gen_end_byte;
    let mut depth = 0_usize;
    for tok in tokens
        .iter()
        .filter(|t| t.start.offset >= gen_start_byte && t.end.offset <= stmt_end_byte)
    {
        match tok.token_type {
            TokenType::LParen | TokenType::LBracket | TokenType::LBrace => depth += 1,
            TokenType::RParen | TokenType::RBracket | TokenType::RBrace => {
                depth = depth.saturating_sub(1);
            }
            TokenType::Semicolon | TokenType::Pipe if depth == 0 => break,
            _ => {}
        }
        end = tok.end.offset;
    }
    end
}

/// Surgically inserts an effect device call (`.effect_name(...)`) onto an instrument's device chain.
///
/// # Errors
///
/// Returns an error string if `instrument_id` is not found in the script.
pub fn insert_effect_into_chain(
    source: &str,
    instrument_id: &str,
    effect_module: &str,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (_, instruments) = extract_sections_and_routing(source, &tokens);
    let inst = instruments
        .iter()
        .find(|i| i.instrument_id == instrument_id)
        .ok_or_else(|| format!("Instrument '{instrument_id}' not found in script"))?;

    let mapped = crate::lens::devices::canonical_fx_chain_method(effect_module);
    let slug: String = mapped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let fx_method = match slug.as_str() {
        "" => "reverb",
        "ladder" | "filter" | "zdf" | "svf" => "lpf",
        other => other,
    };
    let insert_pos = inst.declaration_span.end_byte;
    apply_surgical_replacement(source, insert_pos, insert_pos, format!(".{fx_method}()"))
}

/// Surgically removes an effect hop (`> effect_id` or `.effect(...)`) from an instrument's routing chain.
///
/// # Errors
///
/// Returns an error string if `instrument_id` or `effect_id` is not found in the chain.
pub fn remove_effect_from_chain(
    source: &str,
    instrument_id: &str,
    effect_id: &str,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (_, instruments) = extract_sections_and_routing(source, &tokens);
    let inst = instruments
        .iter()
        .find(|i| i.instrument_id == instrument_id)
        .ok_or_else(|| format!("Instrument '{instrument_id}' not found in script"))?;
    let hop = inst
        .effects
        .iter()
        .find(|fx| fx.effect_id == effect_id)
        .ok_or_else(|| {
            format!("Effect '{effect_id}' not found in '{instrument_id}' routing chain")
        })?;
    let mut start = hop.hop_span.start_byte;
    if start > 0 && source.as_bytes()[start - 1] == b' ' {
        start -= 1;
    }
    apply_surgical_replacement(source, start, hop.hop_span.end_byte, String::new())
}

/// Normalizes a user-facing track name (`"New Bus / Group"`) into a lowercase identifier.
///
/// Non-alphanumeric runs collapse into a single `_` and leading/trailing `_` are trimmed,
/// mirroring Flutter `_sanitizeTrackIdentifier` so optimistic UI track ids match script ids.
#[must_use]
pub fn sanitize_instrument_identifier(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_separator = false;
    for c in raw.trim().chars() {
        if c.is_ascii_alphanumeric() {
            if pending_separator && !out.is_empty() {
                out.push('_');
            }
            pending_separator = false;
            out.push(c.to_ascii_lowercase());
        } else {
            pending_separator = true;
        }
    }
    out
}

/// Resolves `DrumRack()` or a canonical single-voice `Drum(#tag)` constructor from `module_type`,
/// returning `None` for non-drum modules or native CLAP plugin hosts (`M41.10b`).
#[must_use]
pub fn resolve_drum_or_rack_constructor(module_type: &str) -> Option<&'static str> {
    let trimmed = module_type.trim();
    if trimmed.is_empty() || trimmed == "Clap" {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "clapplugin"
            | "clap_plugin"
            | "clap_host"
            | "clap instrument"
            | "clap plugin"
            | "vibevy clap"
            | "vibevy_clap"
            | "vibevyclap"
            | "tonarack clap"
            | "tonarack_clap"
            | "tonarackclap"
    ) || lower.starts_with("clap(")
        || trimmed
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("clap"))
    {
        return None;
    }
    if lower == "drumrack"
        || lower == "drum_rack"
        || lower == "drum rack"
        || lower == "drumrack()"
        || lower.starts_with("drumrack(")
    {
        return Some("DrumRack()");
    }
    let unwrapped = trimmed
        .strip_prefix("Drum(")
        .or_else(|| trimmed.strip_prefix("drum("))
        .and_then(|s| s.strip_suffix(')'))
        .map_or(trimmed, str::trim);
    let norm_compact: String = unwrapped
        .trim_start_matches('#')
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match norm_compact.as_str() {
        "clapsynth" | "clap" | "handclap" => Some("Drum(#clap)"),
        "hihatsynth" | "closedhatsynth" | "hatclosed" | "closedhat" | "hihat" | "hat" | "ch" => {
            Some("Drum(#hat_closed)")
        }
        "openhatsynth" | "openhihatsynth" | "hatopen" | "openhat" | "oh" => Some("Drum(#hat_open)"),
        "snaresynth" | "snare" | "sd" => Some("Drum(#snare)"),
        "tomsynth" | "tom" | "lowtom" | "midtom" | "hightom" => Some("Drum(#tom)"),
        "rimsynth" | "rimshotsynth" | "rim" | "rimshot" => Some("Drum(#rim)"),
        "cowbellsynth" | "cowbell" => Some("Drum(#cowbell)"),
        "cymbalsynth" | "crashsynth" | "ridesynth" | "cymbal" | "crash" | "ride" => {
            Some("Drum(#cymbal)")
        }
        "kicksynth" | "kick" | "bd" => Some("Drum(#kick)"),
        _ => None,
    }
}

/// Surgically spawns a new empty instrument declaration (and `mix { }` row when present)
/// into the script without auto-filling unsolicited starter notes or placeholder samples.
///
/// # Errors
///
/// Returns an error string if `var_name` is empty.
pub fn spawn_instrument_in_script(
    source: &str,
    var_name: &str,
    module_type: &str,
) -> Result<SurgicalEditResult, String> {
    let raw_trimmed = var_name.trim();
    if raw_trimmed.is_empty() {
        return Err("Instrument variable name must not be empty".to_string());
    }
    let sanitized = sanitize_instrument_identifier(raw_trimmed);
    let base_var = if sanitized.is_empty() {
        String::from(tona_studio_protocol::params::DEFAULT_INSTRUMENT_VAR_ID)
    } else if sanitized.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!(
            "{}_{sanitized}",
            tona_studio_protocol::params::DEFAULT_INSTRUMENT_VAR_ID
        )
    } else {
        sanitized
    };
    let explicit_sample_expr = {
        let trimmed = module_type.trim();
        trimmed
            .strip_prefix("Sample(\"")
            .and_then(|s| s.strip_suffix("\")"))
            .filter(|inner| {
                !inner.is_empty()
                    && !inner.contains('"')
                    && !inner.contains('\n')
                    && !inner.contains('\r')
            })
            .map(|_| trimmed)
    };
    let stdlib_instrument_name: Option<String> = if explicit_sample_expr.is_none() {
        crate::stdlib::catalog()
            .into_iter()
            .find(|entry| {
                entry.kind == crate::stdlib::StdlibEntryKind::Instrument
                    && entry.name.eq_ignore_ascii_case(module_type.trim())
            })
            .map(|entry| entry.name)
    } else {
        None
    };
    let is_stdlib_instrument = stdlib_instrument_name.is_some();
    let is_generic_drum_module = matches!(
        module_type
            .trim()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect::<String>()
            .as_str(),
        "drum" | "drummachine" | "drumsynth"
    );
    let drum_or_rack_ctor =
        if explicit_sample_expr.is_some() || is_stdlib_instrument || is_generic_drum_module {
            None
        } else {
            resolve_drum_or_rack_constructor(module_type)
        };
    let canonical = if let Some(name) = stdlib_instrument_name {
        name
    } else {
        module_params::canonical_module_name(module_type).unwrap_or_else(|err| {
            tracing::debug!(module_type = %module_type, error = %err, "Using resolve_canonical_module fallback");
            resolve_canonical_module(module_type)
        })
    };
    let category = classify_module_category(&canonical);
    let is_audio_track = explicit_sample_expr.is_none()
        && drum_or_rack_ctor.is_none()
        && (module_type
            .trim()
            .eq_ignore_ascii_case(SPAWN_AUDIO_MODULE_NAME)
            || canonical.eq_ignore_ascii_case(SPAWN_AUDIO_MODULE_NAME));
    let is_clap = explicit_sample_expr.is_none()
        && drum_or_rack_ctor.is_none()
        && canonical == crate::types::constants::MODULE_CLAP;
    let is_vst3 = explicit_sample_expr.is_none()
        && drum_or_rack_ctor.is_none()
        && canonical == SPAWN_SANDBOXED_VST3_CANONICAL;
    let is_generic_drum = matches!(
        module_type.trim().to_ascii_lowercase().as_str(),
        "drum" | "drummachine" | "drumsynth" | "drum_machine" | "drum_synth"
    );
    let is_drum = explicit_sample_expr.is_none()
        && !is_stdlib_instrument
        && (drum_or_rack_ctor.is_some()
            || is_generic_drum
            || (category == SPAWN_DRUM_CATEGORY && !is_clap && !is_vst3 && !is_audio_track));

    let tokens = Lexer::new(source).tokenize()?;
    let (sections, instruments) = extract_sections_and_routing(source, &tokens);

    let mut clean_var = base_var.clone();
    let mut suffix = 2usize;
    while instruments
        .iter()
        .any(|i| i.instrument_id.eq_ignore_ascii_case(&clean_var))
    {
        clean_var = format!("{base_var}_{suffix}");
        suffix += 1;
    }

    let drum_voice = if is_drum {
        Some(tona_studio_protocol::params::DrumVoiceKind::classify_pair(
            module_type,
            &base_var,
        ))
    } else {
        None
    };
    let synth_family = resolve_explicit_spawn_synth_family(module_type);

    let decl_line = if let Some(sample_expr) = explicit_sample_expr {
        format!("\n{clean_var} = {sample_expr}")
    } else if is_audio_track {
        format!("\n{clean_var} = {SPAWN_AUDIO_MODULE_NAME}()")
    } else if let Some(ctor) = drum_or_rack_ctor {
        format!("\n{clean_var} = {ctor}")
    } else if let Some(voice) = drum_voice {
        format_spawn_drum_declaration(&clean_var, voice)
    } else if synth_family == Some(tona_studio_protocol::params::SynthVoiceFamily::Acid) {
        format!(
            "\n{clean_var} = {}(cutoff: 640hz, res: 0.48, drive: 0.24, attack: 8ms, decay: 195ms, release: 95ms, gain: 0.72)",
            tona_studio_protocol::params::MODULE_CTOR_ACID_BASS
        )
    } else if synth_family == Some(tona_studio_protocol::params::SynthVoiceFamily::Tine) {
        format!(
            "\n{clean_var} = {}(cutoff: 3.4khz, drive: 0.1, keyboard_pan: 0.55, gain: 0.68)\n    .chorus(mode: #ensemble, rate: 0.44hz, depth: 0.44, mix: 0.38)",
            tona_studio_protocol::params::MODULE_CTOR_TINE_PIANO
        )
    } else if is_stdlib_instrument {
        format!("\n{clean_var} = {canonical}()")
    } else {
        match canonical.as_str() {
            _ if is_clap => format!("\n{clean_var} = Clap(\"{DEFAULT_CLAP_PLUGIN_FILE}\")"),
            _ if is_vst3 => format!("\n{clean_var} = Vst3(\"{DEFAULT_VST3_PLUGIN_FILE}\")"),
            crate::types::constants::MODULE_FM => {
                format!(
                    "\n{clean_var} = Fm(cutoff: 3.8khz, res: 0.14, op1_ratio: 2, op1_level: 0.6, attack: 8ms, decay: 240ms, sustain: 0.2, release: 260ms, gain: 0.54)"
                )
            }
            crate::types::constants::MODULE_DRUM_MACHINE | SPAWN_DRUM_SHORT_NAME => {
                format_spawn_drum_declaration(
                    &clean_var,
                    tona_studio_protocol::params::DrumVoiceKind::Kick,
                )
            }
            crate::types::constants::MODULE_SAMPLER | SPAWN_SAMPLE_SHORT_NAME => {
                format!("\n{clean_var} = Sample()")
            }
            crate::types::constants::MODULE_OSCILLATOR | SPAWN_OSC_SHORT_NAME => {
                format!("\n{clean_var} = Osc(#saw)")
            }
            crate::types::constants::MODULE_CV_GATE | crate::types::constants::MODULE_CV_OUT => {
                format!("\n{clean_var} = CvOut()")
            }
            crate::types::constants::MODULE_POLY_SYNTH => format!(
                "\n{clean_var} = PolySynth(waveform: #saw, unison: 0.62, detune: 0.12, spread: 0.84, cutoff: 2khz, res: 0.14, attack: 28ms, decay: 280ms, sustain: 0.58, release: 300ms, gain: 0.54)"
            ),
            crate::types::constants::MODULE_SYNTH => {
                format!(
                    "\n{clean_var} = Synth(waveform: #saw, cutoff: 2.1khz, res: 0.16, attack: 14ms, decay: 230ms, sustain: 0.54, release: 230ms, gain: 0.58)"
                )
            }
            SPAWN_DRUM_RACK_NAME => format!("\n{clean_var} = {SPAWN_DRUM_RACK_NAME}()"),
            _ => format!("\n{clean_var} = {canonical}()"),
        }
    };

    let insert_pos = mix::find_mix_block_span(source)
        .map(|(ms, _)| ms)
        .or_else(|| sections.first().map(|s| s.statement_span.start_byte))
        .or_else(|| {
            instruments
                .last()
                .and_then(|i| i.pipe_span.as_ref().map(|p| p.end_byte))
        })
        .unwrap_or(source.len());

    let mut res =
        apply_surgical_replacement(source, insert_pos, insert_pos, format!("{decl_line}\n\n"))?;

    if mix::find_mix_block_span(&res.new_source).is_some() {
        match mix::update_mix_row(
            &res.new_source,
            &clean_var,
            &mix::TrackMixMutation::volume(0.0),
        ) {
            Ok(with_mix) => {
                res.new_source = with_mix;
            }
            Err(err) => {
                tracing::debug!(
                    track_id = %clean_var,
                    error = %err,
                    "Skipped mix row insertion during instrument spawn"
                );
            }
        }
    }
    Ok(res)
}

/// Surgically bakes a momentary punch-in FX call (e.g. `master.stutter(1/16, dur: 1.bars)`)
/// into the specified section (or the first section/end of script).
///
/// # Errors
///
/// Returns an error string if `section_idx` is out of bounds.
pub fn bake_punch_in_fx(
    source: &str,
    target_id: &str,
    fx_method: &str,
    args_code: &str,
    section_idx: Option<usize>,
) -> Result<SurgicalEditResult, String> {
    if section_idx.is_none()
        && let Some(res) = dispatch_track_device_action(source, target_id, fx_method, args_code)
    {
        return res;
    }
    let tokens = Lexer::new(source).tokenize()?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    let call_stmt = if args_code.trim().is_empty() {
        format!("    {target_id}.{fx_method}()\n")
    } else {
        format!("    {target_id}.{fx_method}({args_code})\n")
    };
    if let Some(idx) = section_idx.or_else(|| (!sections.is_empty()).then_some(0)) {
        let sec = sections
            .get(idx)
            .ok_or_else(|| format!("Section index {idx} out of bounds (len {})", sections.len()))?;
        let insert_byte = sec.statement_span.end_byte.saturating_sub(1);
        apply_surgical_replacement(source, insert_byte, insert_byte, call_stmt)
    } else {
        let appended = format!("\n{target_id}.{fx_method}({args_code})\n");
        apply_surgical_replacement(source, source.len(), source.len(), appended)
    }
}

const SPAWN_AUDIO_MODULE_NAME: &str = "Audio";
const SPAWN_DRUM_CATEGORY: &str = "Drum";
const SPAWN_DRUM_SHORT_NAME: &str = "Drum";
const SPAWN_DRUM_RACK_NAME: &str = "DrumRack";
const SPAWN_SAMPLE_SHORT_NAME: &str = "Sample";
const SPAWN_OSC_SHORT_NAME: &str = "Osc";
const SPAWN_SANDBOXED_VST3_CANONICAL: &str = "SandboxedVst3";
const DEFAULT_CLAP_PLUGIN_FILE: &str = tona_studio_protocol::params::TONARACK_CLAP_FILENAME;
const DEFAULT_VST3_PLUGIN_FILE: &str = tona_studio_protocol::params::TONARACK_VST3_FILENAME;
const ACID_BASS_SNAKE_ALIAS: &str = "acid_bass";
const TINE_PIANO_SNAKE_ALIAS: &str = "tine_piano";

fn resolve_explicit_spawn_synth_family(
    module_type: &str,
) -> Option<tona_studio_protocol::params::SynthVoiceFamily> {
    use tona_studio_protocol::params::{
        MODULE_CTOR_ACID_BASS, MODULE_CTOR_TINE_PIANO, SynthVoiceFamily,
    };
    let trimmed = module_type.trim();
    if trimmed.eq_ignore_ascii_case(MODULE_CTOR_ACID_BASS)
        || trimmed.eq_ignore_ascii_case(ACID_BASS_SNAKE_ALIAS)
    {
        Some(SynthVoiceFamily::Acid)
    } else if trimmed.eq_ignore_ascii_case(MODULE_CTOR_TINE_PIANO)
        || trimmed.eq_ignore_ascii_case(TINE_PIANO_SNAKE_ALIAS)
    {
        Some(SynthVoiceFamily::Tine)
    } else {
        None
    }
}

fn format_spawn_drum_declaration(
    var_name: &str,
    voice: tona_studio_protocol::params::DrumVoiceKind,
) -> String {
    use tona_studio_protocol::params::DrumVoiceKind;
    let tag = voice.tag();
    match voice {
        DrumVoiceKind::Kick => {
            format!("\n{var_name} = Drum(#{tag}, punch: 0.9, decay: 225ms, gain: 0.82)")
        }
        DrumVoiceKind::Snare => {
            format!(
                r#"
{var_name} = Drum(#{tag}, snap: 0.84, tone: 0.58, decay: 185ms, gain: 0.88)
    .reverb(mode: #plate, decay: 0.95s, damp: 0.36, mix: 0.24)"#
            )
        }
        DrumVoiceKind::Clap => {
            format!(
                r#"
{var_name} = Drum(#{tag}, tone: 0.56, decay: 190ms, spread: 0.9, gain: 0.82)
    .reverb(mode: #plate, decay: 1.1s, damp: 0.38, mix: 0.26)"#
            )
        }
        DrumVoiceKind::HatClosed => {
            format!(
                "\n{var_name} = Drum(#{tag}, brightness: 11.5khz, decay: 68ms, spread: 0.9, gain: 0.86)"
            )
        }
        DrumVoiceKind::HatOpen => {
            format!(
                "\n{var_name} = Drum(#{tag}, brightness: 10.5khz, decay: 240ms, spread: 0.88, gain: 0.72)"
            )
        }
        DrumVoiceKind::Tom | DrumVoiceKind::Rim | DrumVoiceKind::Ride | DrumVoiceKind::Crash => {
            format!("\n{var_name} = Drum(#{tag}, gain: 0.74)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_sections_ignores_song_mix_perform_blocks_and_loop_ranges() {
        let src = r#"bpm: 174
loop: 4.bars
reese = PolySynth(cutoff: 240.hz)
#intro 4.bars {
    reese[F1 _ _ _ C1 _ Eb1 _]
}
mix {
    reese: -2.db
}
perform {
    reese.cutoff = 400.hz
}
song {
    loop 1..5
    1..5 #intro
}
"#;
        let tokens = Lexer::new(src).tokenize().expect("tokenize");
        let (sections, _) = extract_sections_and_routing(src, &tokens);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].name, "intro");
    }

    #[test]
    fn sanitize_instrument_identifier_collapses_separators_like_flutter() {
        assert_eq!(
            sanitize_instrument_identifier("New Bus / Group"),
            "new_bus_group"
        );
        assert_eq!(
            sanitize_instrument_identifier("  New Instrument  "),
            "new_instrument"
        );
        assert_eq!(sanitize_instrument_identifier("__lead__2__"), "lead_2");
        assert_eq!(sanitize_instrument_identifier("///"), "");
    }

    #[test]
    fn spawn_instrument_uniquifies_with_suffix_two_and_collapsed_separators() {
        let src = r#"bpm: 120
new_instrument = PolySynth()
"#;
        let spawned =
            spawn_instrument_in_script(src, "New Instrument", "PolySynth").expect("spawn");
        assert!(
            spawned.new_source.contains("new_instrument_2 = "),
            "{}",
            spawned.new_source
        );
        let bus = spawn_instrument_in_script(src, "New Bus / Group", "PolySynth").expect("bus");
        assert!(
            bus.new_source.contains("new_bus_group = "),
            "{}",
            bus.new_source
        );
    }

    #[test]
    fn spawn_instrument_maps_distinct_drums_synths_and_populates_empty_song() {
        let src = r#"bpm: 124
#intro 4bars {
}
song {
}
"#;
        let clap = spawn_instrument_in_script(src, "clap", "ClapSynth").expect("spawn clap");
        assert!(
            clap.new_source.contains("clap = Drum(#clap"),
            "{}",
            clap.new_source
        );
        assert!(
            !clap.new_source.contains("clap ["),
            "spawned drum must start with an empty lane: {}",
            clap.new_source
        );

        let hat =
            spawn_instrument_in_script(&clap.new_source, "hat", "HiHatSynth").expect("spawn hat");
        assert!(
            hat.new_source.contains("hat = Drum(#hat_closed"),
            "{}",
            hat.new_source
        );

        let acid =
            spawn_instrument_in_script(&hat.new_source, "acid", "AcidBass").expect("spawn acid");
        assert!(
            acid.new_source.contains("acid = AcidBass("),
            "{}",
            acid.new_source
        );

        let tine =
            spawn_instrument_in_script(&acid.new_source, "keys", "TinePiano").expect("spawn tine");
        assert!(
            tine.new_source.contains("keys = TinePiano("),
            "{}",
            tine.new_source
        );

        let compiled = crate::compile(&tine.new_source);
        let errors: Vec<_> = compiled
            .diagnostics
            .iter()
            .filter(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
            .collect();
        assert!(
            errors.is_empty(),
            "compiled errors: {errors:?}\nsrc:\n{}",
            tine.new_source
        );
    }

    #[test]
    fn spawns_clean_empty_lanes_for_synths_stdlib_presets_and_sampler() {
        let base = "\
bpm: 124
root: A2
scale: #minor
#loop 4bars {
}
song { #loop }
";
        let synth =
            spawn_instrument_in_script(base, "new_instrument", "PolySynth").expect("spawn synth");
        assert!(synth.new_source.contains("new_instrument = PolySynth("));
        assert!(
            !synth.new_source.contains("new_instrument ["),
            "expected empty lane without starter notes:\n{}",
            synth.new_source
        );
        assert_eq!(
            crate::lens::extract_document_lens(&synth.new_source).melodic_sequences,
            []
        );

        let sampler =
            spawn_instrument_in_script(base, "smpl", "Sampler").expect("spawn empty sampler");
        assert!(
            sampler.new_source.contains("smpl = Sample()"),
            "expected unloaded Sample():\n{}",
            sampler.new_source
        );
        assert!(!sampler.new_source.contains("drum_break_120bpm.wav"));
        assert!(!sampler.new_source.contains("smpl ["));
        assert_eq!(crate::compile(&sampler.new_source).diagnostics, []);

        let std_inst =
            spawn_instrument_in_script(base, "organ", "CathedralOrgan").expect("spawn stdlib");
        assert!(
            std_inst.new_source.contains("organ = CathedralOrgan()"),
            "expected stdlib preset call:\n{}",
            std_inst.new_source
        );
        assert!(!std_inst.new_source.contains("organ ["));
        assert_eq!(crate::compile(&std_inst.new_source).diagnostics, []);

        let chosen_sample =
            spawn_instrument_in_script(base, "brk", "Sample(\"drum_break_120bpm.wav\")")
                .expect("spawn explicit sample");
        assert!(
            chosen_sample
                .new_source
                .contains("brk = Sample(\"drum_break_120bpm.wav\")"),
            "expected explicit Sample literal without drum reclassification:\n{}",
            chosen_sample.new_source
        );
        assert!(!chosen_sample.new_source.contains("brk ["));
    }
}
