//! Module resolution, identifier sanitization, and surgical script helpers for track spawning
//! and full-fidelity duplication in [`StudioState`].

use alloc::{format, string::String};

use crate::{intents::Reject, state::StudioState};

const CLAP_PLUGIN_EXTENSION: &str = ".clap";

#[must_use]
pub fn has_parseable_script(code: &str) -> bool {
    if code.is_empty() {
        return false;
    }
    if tonalang::lens::compile_cached_arc(code).graph.is_some() {
        return true;
    }
    match tonalang::parse_script(code) {
        Ok(_) => true,
        Err(err) => {
            tracing::debug!(error = %err, "has_parseable_script returned false");
            false
        }
    }
}

#[must_use]
pub fn sanitize_script_identifier(raw: &str) -> String {
    let mut out: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        String::from("track")
    } else if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("inst_{out}")
    } else {
        String::from(out)
    }
}

#[must_use]
fn is_explicit_clap_plugin(name_low: &str, track_type_low: &str) -> bool {
    matches!(
        track_type_low,
        "clap_plugin" | "clap_host" | "clap instrument" | "clap plugin"
    ) || name_low.ends_with(CLAP_PLUGIN_EXTENSION)
        || track_type_low.ends_with(CLAP_PLUGIN_EXTENSION)
}

#[must_use]
fn is_drum_clap_name(name_low: &str) -> bool {
    name_low == "clap"
        || name_low == "handclap"
        || name_low == "hand_clap"
        || name_low == "claps"
        || name_low
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| matches!(tok, "clap" | "claps" | "handclap"))
}

#[must_use]
pub(super) fn module_type_for_track_and_name(name: &str, track_type: &str) -> String {
    use tonalang::lens::arrangement_and_fx::chain_mutations::resolve_drum_or_rack_constructor;

    let n_trim = name.trim();
    let t_trim = track_type.trim();
    let n_low = n_trim.to_ascii_lowercase();
    let t_low = t_trim.to_ascii_lowercase();
    if is_explicit_clap_plugin(&n_low, &t_low) || t_trim == "Clap" {
        return String::from("Clap");
    }
    if t_low.contains("vst") || n_low.contains("vst") {
        return String::from("SandboxedVst3");
    }
    if let Some(ctor) = resolve_drum_or_rack_constructor(t_trim) {
        if ctor == "DrumRack()" {
            return String::from("DrumRack");
        }
        let is_generic_drum_type = matches!(
            t_low.as_str(),
            "drum" | "drums" | "drummachine" | "drum_machine" | "drumsynth" | "drum_synth"
        );
        if !is_generic_drum_type {
            return String::from(ctor);
        }
        if let Some(by_name) = resolve_drum_or_rack_constructor(&n_low) {
            return String::from(if by_name == "DrumRack()" {
                "DrumRack"
            } else {
                by_name
            });
        }
        return String::from(ctor);
    }
    if matches!(t_low.as_str(), "drum kit" | "drum" | "drums") {
        if let Some(by_name) = resolve_drum_or_rack_constructor(&n_low) {
            return String::from(if by_name == "DrumRack()" {
                "DrumRack"
            } else {
                by_name
            });
        }
        return String::from("Drum(#kick)");
    }
    if is_drum_clap_name(&n_low) {
        return String::from("Drum(#clap)");
    }
    if n_low == "drumrack" || n_low == "drum_rack" {
        return String::from("DrumRack");
    }
    if !n_trim.is_empty()
        && !n_trim.eq_ignore_ascii_case("clap")
        && tonalang::is_known_audio_module(n_trim)
    {
        return tonalang::resolve_canonical_module(n_trim);
    }
    for token in n_trim.split_whitespace() {
        if !token.eq_ignore_ascii_case("clap") && tonalang::is_known_audio_module(token) {
            return tonalang::resolve_canonical_module(token);
        }
    }
    match t_low.as_str() {
        "instrument" | "synth" => return String::from("PolySynth"),
        "audio" | "sample" => return String::from("Sampler"),
        "bus / group" | "bus" | "group" => return String::from("Bus"),
        "return" => return String::from("Reverb"),
        "visual" | "video" => return String::from("VideoOut"),
        _ => {}
    }
    if !t_trim.is_empty()
        && !t_trim.eq_ignore_ascii_case("clap")
        && tonalang::is_known_audio_module(t_trim)
    {
        return tonalang::resolve_canonical_module(t_trim);
    }
    if t_low.contains("drum") || n_low.contains("drum") {
        String::from("DrumMachine")
    } else if t_low.contains("audio") || t_low.contains("sample") || n_low.contains("sample") {
        String::from("Sampler")
    } else if t_low.contains("bus") || t_low.contains("group") {
        String::from("Bus")
    } else if t_low.contains("visual") || t_low.contains("video") {
        String::from("VideoOut")
    } else {
        let fallback = if t_trim.is_empty() { n_trim } else { t_trim };
        if fallback.eq_ignore_ascii_case("clap") {
            String::from("Drum(#clap)")
        } else {
            tonalang::resolve_canonical_module(fallback)
        }
    }
}

#[must_use]
pub(super) fn default_constructor_call_for_module(module_type: &str) -> String {
    if let Some(ctor) =
        tonalang::lens::arrangement_and_fx::chain_mutations::resolve_drum_or_rack_constructor(
            module_type,
        )
    {
        return String::from(ctor);
    }
    let canonical = tonalang::resolve_canonical_module(module_type);
    match canonical.as_str() {
        "Clap" => format!(
            "Clap(\"{}\")",
            tona_studio_protocol::params::TONARACK_CLAP_FILENAME
        ),
        "SandboxedVst3" => format!(
            "Vst3(\"{}\")",
            tona_studio_protocol::params::TONARACK_VST3_FILENAME
        ),
        "Fm" => String::from("Fm(cutoff: 3.2khz, res: 0.25, op1_ratio: 2, op1_level: 0.85)"),
        "DrumRack" => String::from("DrumRack()"),
        "DrumMachine" | "Drum" => String::from("Drum(#kick)"),
        "Sampler" | "Sample" => String::from("Sample(\"sample.wav\")"),
        "Oscillator" | "Osc" => String::from("Osc(#saw)"),
        "CvGate" | "CvOut" => String::from("CvOut()"),
        "PolySynth" => String::from("PolySynth(waveform: #saw)"),
        "Synth" => String::from("Synth()"),
        _ => format!("{canonical}()"),
    }
}

pub(super) fn sync_add_track_in_code(
    state: &StudioState,
    name: &str,
    track_type: &str,
) -> Result<Option<String>, Reject> {
    if !has_parseable_script(&state.code_text) {
        return Ok(None);
    }
    let var_name = sanitize_script_identifier(name);
    let module_type = module_type_for_track_and_name(name, track_type);
    let ctor = default_constructor_call_for_module(&module_type);
    let next_code =
        match tonalang::lens::spawn_instrument_in_script(&state.code_text, &var_name, &module_type)
        {
            Ok(res) => tonalang::format_script(&res.new_source),
            Err(spawn_err) => {
                match tonalang::workspace::lanes::explode_into_lane_files(&state.code_text)
                    .and_then(|ws| tonalang::workspace::lanes::add_lane(&ws, &var_name, &ctor))
                {
                    Ok(updated_ws) => tonalang::workspace::lanes::join_lane_files(&updated_ws),
                    Err(lane_err) => {
                        return Err(Reject::new(
                            422,
                            format!(
                                "Failed to spawn track '{name}' in script ({spawn_err}; {lane_err})"
                            ),
                        ));
                    }
                }
            }
        };
    crate::intents::validate_ui_intent_candidate_source_against(&state.code_text, &next_code)?;
    Ok(Some(next_code))
}

fn extract_duplicated_decl_ident(replacement_text: &str) -> Option<String> {
    let lhs = replacement_text.split('=').next()?.trim();
    let ident = lhs.lines().last()?.trim();
    if !ident.is_empty() && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Some(String::from(ident))
    } else {
        None
    }
}

pub(super) fn duplicate_track_in_script_with_fallback(
    code: &str,
    source_track_name: &str,
    source_track_type: &str,
    fallback_copy_name: &str,
) -> Result<(String, Option<String>), Reject> {
    let sanitized_src = sanitize_script_identifier(source_track_name);
    let full_dup = tonalang::lens::arrangement_and_fx::chain_mutations::duplicate_track_in_source(
        code,
        source_track_name.trim(),
    )
    .or_else(|primary_err| {
        if sanitized_src.eq_ignore_ascii_case(source_track_name.trim()) {
            Err(primary_err)
        } else {
            tonalang::lens::arrangement_and_fx::chain_mutations::duplicate_track_in_source(
                code,
                &sanitized_src,
            )
        }
    });
    match full_dup {
        Ok(edit) => Ok((
            edit.new_source,
            extract_duplicated_decl_ident(&edit.replacement_text),
        )),
        Err(dup_err) => {
            let var_name = sanitize_script_identifier(fallback_copy_name);
            let module_type = module_type_for_track_and_name(source_track_name, source_track_type);
            let ctor = default_constructor_call_for_module(&module_type);
            let lane_added = tonalang::workspace::lanes::explode_into_lane_files(code)
                .and_then(|ws| tonalang::workspace::lanes::add_lane(&ws, &var_name, &ctor));
            match lane_added {
                Ok(updated_ws) => Ok((
                    tonalang::workspace::lanes::join_lane_files(&updated_ws),
                    None,
                )),
                Err(lane_err) => {
                    match tonalang::lens::spawn_instrument_in_script(code, &var_name, &module_type)
                    {
                        Ok(res) => Ok((res.new_source, None)),
                        Err(spawn_err) => Err(Reject::new(
                            422,
                            format!(
                                "Failed to duplicate track '{source_track_name}' in script ({dup_err}; {lane_err}; {spawn_err})"
                            ),
                        )),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tona_studio_protocol::intent::StudioIntent;

    use super::*;
    use crate::StudioCore;

    #[test]
    fn add_track_spawns_drum_rack_and_canonical_drum_tags_with_single_step_undo() {
        let mut core = StudioCore::new();
        core.open_project_baseline(String::from(
            "bpm: 126\nkick = Drum(#kick)\n#intro 2bars {\n    kick [x _ _ _] * 4\n}\nsong {\n    #intro\n}\n",
        ))
        .expect("seed baseline");

        core.apply_intent(StudioIntent::AddTrack {
            name: String::from("clap"),
            track_type: String::from("ClapSynth"),
        })
        .expect("add ClapSynth");
        assert!(core.state().code_text.contains("clap = Drum(#clap)"));
        let _undone = core.undo().expect("1-step undo removes ClapSynth");
        assert!(!core.state().code_text.contains("clap = Drum("));

        core.apply_intent(StudioIntent::AddTrack {
            name: String::from("hat"),
            track_type: String::from("HiHatSynth"),
        })
        .expect("add HiHatSynth");
        assert!(core.state().code_text.contains("hat = Drum(#hat_closed)"));

        core.apply_intent(StudioIntent::AddTrack {
            name: String::from("Studio Drum Kit"),
            track_type: String::from("DrumRack"),
        })
        .expect("add Studio Drum Kit");
        assert!(
            core.state()
                .code_text
                .contains("studio_drum_kit = DrumRack()")
        );
    }
}
